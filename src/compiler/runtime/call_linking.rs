//! Calls between compiled methods (HotSpot's CompiledDirectCall and CompiledIC): the call
//! instruction itself has the address of the code. The first call links it.
//!
//! - A direct call enters the verified entry of its method.
//! - A call by the class of the receiver has an `InlineCache` with the first class it has
//!   seen, and enters the unverified entry, which compares that. With a second class it goes
//!   to a stub that looks in the vtable or itable, for good (megamorphic).
//! - Without code for the method both go to `c2i_entry`, and try again once there is some.
//! - Code that nothing may enter any more has a jump at its entry, by which its callers
//!   link their calls anew.

use super::adapters::{c2i_entry, ArgumentRegisters, INT_ARGS, METHOD, THREAD};
use super::dispatch::{interface_call, InterfaceMethods, Selector, INTERFACE, INTERFACE_INDEX, ITABLE_OFFSET, VTABLE_OFFSET};
use super::exceptions::throw_incompatible_class_change;
use crate::class_loader::{class_file::{CachedMethodCode, CallSiteLink, ClassFile, ResolvedCallSite}, methods::MethodInfo};
use crate::compiler::asm::x86_64::{Alu, Assembler, Cc, Label, Mem, Reg};
use crate::compiler::ci::call_site::{CallTarget, Linker};
use crate::compiler::code::{cache::CodeCache, nmethod::Nmethod};
use crate::compiler::FROM_COMPILED_ENTRY_OFFSET;
use crate::runtime::{jvm::JavaThread, types::{FieldRef, Oop}};
use crate::vm;
use fxhash::FxHashMap as HashMap;
use std::mem::offset_of;
use std::sync::atomic::{AtomicPtr, Ordering};

const RECEIVER: Reg = INT_ARGS[0];
/// Has the address of the InlineCache, if the call has one.
const INLINE_CACHE: Reg = Reg::Rax;
/// Has the MemberName of a linker (`CallTarget::LinkTo`), or the CallSiteLink of an adapter. No
/// argument is there.
pub(crate) const LINK_TO_MEMBER: Reg = Reg::Rax;
const TEMP: Reg = Reg::R10;
const KLASS_OFFSET: i32 = offset_of!(Oop, klass) as i32;

const _: () = assert!(matches!((RECEIVER, INLINE_CACHE, TEMP, METHOD, THREAD), (Reg::Rsi, Reg::Rax, Reg::R10, Reg::Rbx, Reg::R15)));

/// Of a call by the class of its receiver (CompiledICData), behind the code. The class and
/// its method are set once, with the lock of the CallStubs.
#[repr(C)]
struct InlineCache {
    class: AtomicPtr<ClassFile>,
    method: AtomicPtr<MethodInfo>,
    /// Null: `index` is one in the vtable.
    interface: *const ClassFile,
    index: usize,
}

const CLASS_OFFSET: i32 = offset_of!(InlineCache, class) as i32;

impl InlineCache {
    /// The words of a new one.
    fn words(selector: Selector) -> [u64; size_of::<InlineCache>() / 8] {
        match selector {
            Selector::Virtual { index, .. } => [0, 0, 0, index as u64],
            Selector::Interface { interface, index } => [0, 0, interface as u64, index as u64],
        }
    }
    fn selector(&self) -> Selector {
        match self.interface {
            i if i.is_null() => Selector::Virtual { class: i, index: self.index },
            interface => Selector::Interface { interface, index: self.index },
        }
    }
}

/// Where calls enter a compiled method: bytes from the start of its code.
#[derive(Copy, Clone, Debug, Default)]
pub(crate) struct Entries {
    pub(crate) verified: usize,
    /// Compares the class of the receiver with the InlineCache before. None for a static method.
    unverified: Option<usize>,
    /// What a jump at the verified entry goes to once the code is invalid. None: compiled
    /// code doesn't call it directly.
    invalid: Option<usize>,
}

/// A call instruction that is linked.
#[derive(Copy, Clone, Debug)]
pub(crate) struct CallSite {
    /// The return address, from the start of the code.
    return_offset: usize,
    kind: CallKind<usize>,
}

/// With the places of stubs in the same code.
#[derive(Copy, Clone, Debug)]
enum CallKind<Place> {
    /// `interpreted`: for a method without code.
    Direct { method: *const MethodInfo, interpreted: Place },
    Cached { cache: Place, interpreted: Place },
}

/// Makes the entries of a method and its calls.
pub(crate) struct CallAssembler {
    method: Option<*const MethodInfo>,
    entries: Entries,
    invalid: Label,
    /// Of the stubs, which go to `call_interpreted`, `call_interpreted_by_cache` and `link_call`.
    direct: Label,
    cached: Label,
    link: Label,
    sites: Vec<(usize, CallKind<Label>)>,
    caches: Vec<(Label, Selector)>,
}

impl CallAssembler {
    /// Start the code. None for on-stack replacement: calls don't enter it.
    pub(crate) fn new(a: &mut Assembler, method: Option<&MethodInfo>) -> Self {
        let [invalid, direct, cached, link] = std::array::from_fn(|_| a.new_label());
        let mut entries = Entries::default();
        if let Some(method) = method {
            if !method.is_static() {
                // MacroAssembler::ic_check
                entries.unverified = Some(a.position());
                a.mov(false, TEMP, Mem::new(RECEIVER, KLASS_OFFSET));
                a.alu(true, Alu::Cmp, TEMP, Mem::new(INLINE_CACHE, CLASS_OFFSET));
                a.jcc(Cc::NotEqual, link);
                a.align(16);
            }
            entries.verified = a.position();
            // One instruction, so that no thread is in the middle of what `invalidate` replaces.
            a.nop_for_jump();
        }
        CallAssembler { method: method.map(|m| m as *const _), entries, invalid, direct, cached, link, sites: vec![], caches: vec![] }
    }

    /// Call a method.
    pub(crate) fn call(&mut self, a: &mut Assembler, method: *const MethodInfo) {
        a.mov_imm(METHOD, method as i64);
        a.call_patchable(self.direct);
        self.sites.push((a.position(), CallKind::Direct { method, interpreted: self.direct }));
    }

    /// Call what the class of the receiver selects. It isn't null.
    pub(crate) fn call_selected(&mut self, a: &mut Assembler, selector: Selector) {
        let cache = a.new_label();
        a.lea(INLINE_CACHE, cache);
        a.call_patchable(self.link);
        self.sites.push((a.position(), CallKind::Cached { cache, interpreted: self.cached }));
        self.caches.push((cache, selector));
    }

    /// Call a method, with its arguments where the convention has them.
    pub(crate) fn call_target(&mut self, a: &mut Assembler, target: CallTarget) {
        const ENTRY: Mem = Mem::new(METHOD, FROM_COMPILED_ENTRY_OFFSET);
        match target {
            CallTarget::Method(m) => self.call(a, m),
            CallTarget::Selected(selector) => self.call_selected(a, selector),
            // MethodHandles::generate_method_handle_dispatch
            CallTarget::InvokeBasic { form, vmentry, vmtarget } => {
                a.load_heap_oop(METHOD, Mem::new(RECEIVER, form.offset() as i32));
                a.load_heap_oop(METHOD, Mem::new(METHOD, vmentry.offset() as i32));
                a.mov(true, METHOD, Mem::new(METHOD, vmtarget.offset() as i32));
                a.call(ENTRY);
            }
            CallTarget::Adapter => {
                const METHOD_OFFSET: usize = CallSiteLink::LINKED_OFFSET + offset_of!(ResolvedCallSite, code) + offset_of!(CachedMethodCode, method_ptr);
                a.mov(true, METHOD, Mem::new(LINK_TO_MEMBER, METHOD_OFFSET as i32));
                a.call(ENTRY);
            }
            CallTarget::LinkTo { linker, vmtarget, vmindex } => {
                let member = |field: FieldRef| Mem::new(LINK_TO_MEMBER, field.offset() as i32);
                match linker {
                    Linker::Static | Linker::Special => {
                        a.mov(true, METHOD, member(vmtarget));
                        a.call(ENTRY);
                    }
                    Linker::Virtual => {
                        a.mov(true, INTERFACE_INDEX, member(vmindex));
                        a.mov(false, METHOD, Mem::new(RECEIVER, KLASS_OFFSET));
                        a.mov(true, METHOD, Mem::new(METHOD, VTABLE_OFFSET));
                        a.mov(true, METHOD, Mem::indexed(METHOD, INTERFACE_INDEX, 3, 0));
                        a.call(ENTRY);
                    }
                    Linker::Interface => {
                        a.mov(true, INTERFACE_INDEX, member(vmindex));
                        a.mov(true, INTERFACE, member(vmtarget));
                        a.mov(true, INTERFACE, Mem::new(INTERFACE, MethodInfo::HOLDER_OFFSET as i32));
                        a.mov_imm(METHOD, interface_call as usize as i64);
                        a.call(METHOD);
                    }
                }
            }
        }
    }

    /// Behind the rest of the code.
    pub(crate) fn finish(mut self, a: &mut Assembler) -> (Entries, Vec<CallSite>) {
        if let Some(method) = self.method {
            a.bind(self.invalid);
            self.entries.invalid = Some(a.position());
            a.mov_imm(METHOD, method as i64);
        }
        for (label, target) in [(self.link, link_call as *const u8), (self.direct, call_interpreted as *const u8), (self.cached, call_interpreted_by_cache as *const u8)] {
            a.bind(label);
            let target = a.constant(target as u64);
            a.jmp_to(target);
        }
        if !self.caches.is_empty() { a.align_data(CACHE_LINE); }
        for &(label, selector) in &self.caches {
            a.bind(label);
            a.data(&InlineCache::words(selector));
        }
        let at = |l| a.position_of(l);
        let sites = self.sites.iter().map(|&(return_offset, kind)| CallSite { return_offset, kind: match kind {
            CallKind::Direct { method, interpreted } => CallKind::Direct { method, interpreted: at(interpreted) },
            CallKind::Cached { cache, interpreted } => CallKind::Cached { cache: at(cache), interpreted: at(interpreted) },
        } }).collect();
        (self.entries, sites)
    }
}

/// What is written isn't in the instruction cache too.
const CACHE_LINE: usize = 64;

impl Nmethod {
    /// Where calls that have compared the class, or don't need to, enter it.
    pub(crate) fn verified_entry(&self) -> *const u8 { (self.code_begin() + self.entries.verified) as *const u8 }

    fn call_site(&self, return_address: usize) -> Option<&CallSite> {
        let offset = return_address - self.code_begin();
        self.call_sites.binary_search_by_key(&offset, |s| s.return_offset).ok().map(|i| &self.call_sites[i])
    }

    /// The displacement of the call instruction (NativeCall).
    fn displacement(&self, site: &CallSite) -> &std::sync::atomic::AtomicI32 {
        // SAFETY: before the return address, aligned by `call_patchable`, and written
        // only through this.
        unsafe { std::sync::atomic::AtomicI32::from_ptr((self.code_begin() + site.return_offset - 4) as *mut i32) }
    }
    fn destination(&self, site: &CallSite) -> usize {
        (self.code_begin() + site.return_offset).wrapping_add_signed(self.displacement(site).load(Ordering::Relaxed) as isize)
    }
    /// NativeCall::set_destination_mt_safe
    fn set_destination(&self, site: &CallSite, to: usize) {
        let from = self.code_begin() + site.return_offset;
        let displacement = i32::try_from(to as isize - from as isize).expect("in the code cache");
        self.displacement(site).store(displacement, Ordering::Release);
    }

    /// NativeJump::patch_verified_entry: calls that are linked to it link themselves anew.
    pub(crate) fn invalidate_entry(&self) {
        let Some(invalid) = self.entries.invalid else { return };
        let displacement = (invalid as i32 - (self.entries.verified as i32 + 5)).to_le_bytes();
        // SAFETY: `CallAssembler::new` has aligned it, with an instruction as long as the jump.
        let entry = unsafe { std::sync::atomic::AtomicU64::from_ptr(self.verified_entry() as *mut u64) };
        let mut bytes = entry.load(Ordering::Relaxed).to_le_bytes();
        bytes[0] = 0xe9;
        bytes[1..5].copy_from_slice(&displacement);
        entry.store(u64::from_le_bytes(bytes), Ordering::Release);
    }
}

/// The code of a method that calls can be linked to, and the entry.
fn compiled_entry(method: *const MethodInfo, entry: impl Fn(&Entries) -> Option<usize>) -> Option<usize> {
    // SAFETY: methods stay as long as the VM, and their code too.
    let code = unsafe { (*method).compilation.code().as_ref() }.filter(|c| c.is_entrant())?;
    code.entries.invalid?;
    Some(code.code_begin() + entry(&code.entries)?)
}

/// The stubs for megamorphic calls by selector (VtableStubs), without its class. The lock
/// is also that for linking (CompiledIC_lock).
#[derive(Default)]
pub(crate) struct CallStubs(HashMap<(bool, usize), usize>);

impl CallStubs {
    fn key(selector: Selector) -> (bool, usize) {
        match selector {
            Selector::Virtual { index, .. } => (false, index),
            Selector::Interface { index, .. } => (true, index),
        }
    }
    /// VtableStubs::find_stub. None: the code cache is full.
    fn find(&mut self, cache: &CodeCache, selector: Selector) -> Option<usize> {
        let key = Self::key(selector);
        if let Some(&stub) = self.0.get(&key) { return Some(stub); }
        let stub = cache.add(&gen_stub(selector)).ok()? as usize;
        self.0.insert(key, stub);
        Some(stub)
    }
}

/// VtableStubs::create_vtable_stub, create_itable_stub
fn gen_stub(selector: Selector) -> Vec<u8> {
    let mut a = Assembler::default();
    a.mov(false, METHOD, Mem::new(RECEIVER, KLASS_OFFSET));
    let index = match selector {
        Selector::Virtual { index, .. } => {
            a.mov(true, METHOD, Mem::new(METHOD, VTABLE_OFFSET));
            index
        }
        Selector::Interface { index, .. } => {
            let interface = INLINE_CACHE;
            a.mov(true, METHOD, Mem::new(METHOD, ITABLE_OFFSET));
            a.mov(true, interface, Mem::new(INLINE_CACHE, offset_of!(InlineCache, interface) as i32));
            let (next, found) = (a.new_label(), a.new_label());
            a.bind(next);
            a.mov(true, TEMP, Mem::new(METHOD, offset_of!(InterfaceMethods, interface) as i32));
            a.alu(true, Alu::Cmp, TEMP, interface);
            a.jcc(Cc::Equal, found);
            a.alu_imm(true, Alu::Add, METHOD, size_of::<InterfaceMethods>() as i32);
            a.test(true, TEMP, TEMP);
            a.jcc(Cc::NotEqual, next);
            let missing = a.constant(throw_incompatible_class_change as *const u8 as u64);
            a.jmp_to(missing);
            a.bind(found);
            a.mov(true, METHOD, Mem::new(METHOD, offset_of!(InterfaceMethods, methods) as i32));
            index
        }
    };
    a.mov(true, METHOD, Mem::new(METHOD, 8 * index as i32));
    a.jmp_to(Mem::new(METHOD, FROM_COMPILED_ENTRY_OFFSET));
    a.finish()
}

impl CodeCache {
    /// SharedRuntime::resolve_helper and handle_ic_miss_helper: link the call that returns to
    /// `return_address`, if it is one that can be. Returns what it calls, null if the class of
    /// the receiver doesn't implement the interface. `method`: what any other call calls.
    ///
    /// # Safety
    /// The call is in progress, with the receiver as its first argument, if there is one.
    unsafe fn link_call(&self, return_address: usize, receiver: *const Oop, method: *const MethodInfo) -> *const MethodInfo {
        let Some(caller) = self.find(return_address) else { return method };
        let Some(site) = caller.call_site(return_address) else { return method };
        let mut stubs = self.call_stubs.lock();
        match site.kind {
            CallKind::Direct { method, interpreted } => {
                let to = compiled_entry(method, |e| Some(e.verified)).unwrap_or(caller.code_begin() + interpreted);
                caller.set_destination(site, to);
                method
            }
            CallKind::Cached { cache, interpreted } => {
                // SAFETY: that is where `CallAssembler::finish` put it. The receiver is alive.
                let (cache, class) = unsafe { (&*((caller.code_begin() + cache) as *const InlineCache), (*receiver).klass.get().expect("the class of an object")) };
                let selector = cache.selector();
                let Some(method) = selector.method(class) else { return std::ptr::null() };
                // Terminal, whatever class comes.
                if stubs.0.get(&CallStubs::key(selector)) == Some(&caller.destination(site)) { return method; }
                let class = class as *const ClassFile as *mut ClassFile;
                if cache.class.load(Ordering::Relaxed).is_null() {
                    cache.method.store(method as *mut MethodInfo, Ordering::Release);
                    cache.class.store(class, Ordering::Release);
                }
                let to = if cache.class.load(Ordering::Relaxed) == class {
                    Some(compiled_entry(method, |e| e.unverified).unwrap_or(caller.code_begin() + interpreted))
                } else {
                    stubs.find(self, selector)
                };
                if let Some(to) = to { caller.set_destination(site, to); }
                method
            }
        }
    }
}

/// For a call whose method is in rbx, unless it has an InlineCache, and that isn't linked, is
/// linked to invalid code, or has another class: link it, and enter the method.
#[unsafe(naked)]
unsafe extern "C" fn link_call() {
    unsafe extern "C" fn run(thread: *mut JavaThread, return_address: usize, receiver: *const Oop, method: *const MethodInfo) -> *const MethodInfo {
        // SAFETY: called by the code below, on this thread.
        unsafe {
            let thread = &*thread;
            vm!(thread, compile_broker).as_ref().expect("a compiler").code_cache().link_call(return_address, receiver, method)
        }
    }
    std::arch::naked_asm!(
        "push rbp",
        "mov rbp, rsp",
        "sub rsp, 128",
        "mov [rsp], rsi",
        "mov [rsp + 8], rdx",
        "mov [rsp + 16], rcx",
        "mov [rsp + 24], r8",
        "mov [rsp + 32], r9",
        "mov [rsp + 40], rdi",
        "movsd [rsp + 48], xmm0",
        "movsd [rsp + 56], xmm1",
        "movsd [rsp + 64], xmm2",
        "movsd [rsp + 72], xmm3",
        "movsd [rsp + 80], xmm4",
        "movsd [rsp + 88], xmm5",
        "movsd [rsp + 96], xmm6",
        "movsd [rsp + 104], xmm7",
        "mov [rsp + 112], rax",
        "mov rdi, r15",
        "mov rdx, rsi",
        "mov rsi, [rbp + 8]",
        "mov rcx, rbx",
        "call {run}",
        "mov rbx, rax",
        "mov rsi, [rsp]",
        "mov rdx, [rsp + 8]",
        "mov rcx, [rsp + 16]",
        "mov r8, [rsp + 24]",
        "mov r9, [rsp + 32]",
        "mov rdi, [rsp + 40]",
        "movsd xmm0, [rsp + 48]",
        "movsd xmm1, [rsp + 56]",
        "movsd xmm2, [rsp + 64]",
        "movsd xmm3, [rsp + 72]",
        "movsd xmm4, [rsp + 80]",
        "movsd xmm5, [rsp + 88]",
        "movsd xmm6, [rsp + 96]",
        "movsd xmm7, [rsp + 104]",
        "mov rax, [rsp + 112]",
        "leave",
        "test rbx, rbx",
        "jz 2f",
        "jmp [rbx + {entry}]",
        "2:",
        "mov rax, [rax + {interface}]",
        "jmp {missing}",
        run = sym run,
        entry = const FROM_COMPILED_ENTRY_OFFSET,
        interface = const offset_of!(InlineCache, interface),
        missing = sym throw_incompatible_class_change,
    )
}

const _: () = assert!(size_of::<ArgumentRegisters>() == 112);

/// Of a direct call, with the method in rbx: it has no code, as far as the call knows.
#[unsafe(naked)]
unsafe extern "C" fn call_interpreted() {
    std::arch::naked_asm!(
        "lea r10, [rip + {c2i}]",
        "cmp r10, [rbx + {entry}]",
        "je {c2i}",
        "jmp {link}",
        c2i = sym c2i_entry,
        entry = const FROM_COMPILED_ENTRY_OFFSET,
        link = sym link_call,
    )
}

/// The same with an InlineCache (c2i_unverified_entry).
#[unsafe(naked)]
unsafe extern "C" fn call_interpreted_by_cache() {
    std::arch::naked_asm!(
        "mov r10d, [rsi + {klass}]",
        "cmp r10, [rax + {class}]",
        "jne {link}",
        "mov rbx, [rax + {method}]",
        "jmp {interpreted}",
        klass = const KLASS_OFFSET,
        class = const CLASS_OFFSET,
        method = const offset_of!(InlineCache, method),
        link = sym link_call,
        interpreted = sym call_interpreted,
    )
}
