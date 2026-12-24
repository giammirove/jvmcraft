//! The stubs of x86-64. Both kinds move the values by way of `Registers`.

use std::arch::naked_asm;
use std::sync::Mutex;

use color_eyre::eyre::Result;

use super::{DowncallStub, Storage, Type, UpcallStub, CAPTURES_ERRNO};
use crate::runtime::jni;
use crate::runtime::jvm::JavaThread;
use crate::runtime::types::Slot;
use crate::utils::errno;

/// The registers of a call by their numbers, as VMStorage has them. Of a vector there is only what a
/// float or double needs.
#[repr(C)]
#[derive(Default)]
struct Registers {
    integer: [u64; 16],
    vector: [u64; 16],
}

/// Calls `function` with these registers and `stack_words` words at `stack`. Its results are in the
/// registers then.
#[unsafe(naked)]
unsafe extern "C" fn call_with_registers(function: u64, registers: *mut Registers, stack: *const u64, stack_words: usize) {
    naked_asm!(
        "push rbp",
        "mov rbp, rsp",
        "push rbx",
        "push r12",
        "mov rbx, rsi",
        "mov r11, rdi",
        // The arguments on the stack, which stays aligned to 16 bytes.
        "lea rax, [rcx + 1]",
        "and rax, -2",
        "shl rax, 3",
        "sub rsp, rax",
        "mov rsi, rdx",
        "mov rdi, rsp",
        "rep movsq",
        "movsd xmm0, [rbx + 128]",
        "movsd xmm1, [rbx + 136]",
        "movsd xmm2, [rbx + 144]",
        "movsd xmm3, [rbx + 152]",
        "movsd xmm4, [rbx + 160]",
        "movsd xmm5, [rbx + 168]",
        "movsd xmm6, [rbx + 176]",
        "movsd xmm7, [rbx + 184]",
        "mov rax, [rbx]",
        "mov rcx, [rbx + 8]",
        "mov rdx, [rbx + 16]",
        "mov rsi, [rbx + 48]",
        "mov rdi, [rbx + 56]",
        "mov r8, [rbx + 64]",
        "mov r9, [rbx + 72]",
        "call r11",
        "mov [rbx], rax",
        "mov [rbx + 16], rdx",
        "movsd [rbx + 128], xmm0",
        "movsd [rbx + 136], xmm1",
        "lea rsp, [rbp - 16]",
        "pop r12",
        "pop rbx",
        "pop rbp",
        "ret",
    )
}

impl DowncallStub {
    /// SAFETY: the values are those of the leaf's parameters.
    pub(super) unsafe fn call(&self, jt: &mut JavaThread, types: &[Type], values: &[u64], result: Type) -> Result<Slot> {
        let mut registers = Registers::default();
        let mut few = [0u64; 32];
        let mut many = vec![];
        let stack = if self.stack_words <= few.len() { &mut few[..] } else { many.resize(self.stack_words, 0); &mut many[..] };
        let (mut target, mut return_buffer, mut captured_state) = (0, 0, 0);
        for (i, storage) in self.arguments.iter().enumerate() {
            let Some(storage) = *storage else { continue };
            // pd_add_offset_to_oop: only critical calls have objects, which don't move meanwhile.
            let value = if types[i] == Type::Object { values[i].wrapping_add(values[i + 1]) } else { values[i] };
            match storage {
                Storage::Integer(i) => registers.integer[i as usize] = value,
                Storage::Vector(i) => registers.vector[i as usize] = value,
                Storage::Stack(i) => stack[i as usize] = value,
                Storage::TargetAddress => target = value,
                Storage::ReturnBuffer => return_buffer = value,
                Storage::CapturedState => captured_state = value,
            }
        }
        let (at, stack) = (&raw mut registers, stack.as_ptr());
        // SAFETY: that the function has these parameters is up to who made its handle, a restricted method.
        let call = || unsafe {
            call_with_registers(target, at, stack, self.stack_words);
            errno()
        };
        let errno = if self.needs_transition { jni::call_native(jt, |_| Ok(()), |()| call(), |errno| errno)? } else { call() };
        // SAFETY: the class library has allocated both buffers.
        unsafe {
            if self.captured_state & CAPTURES_ERRNO != 0 { (captured_state as *mut i32).write_unaligned(errno); }
            if self.needs_return_buffer {
                let mut at = return_buffer as *mut u8;
                for &storage in &self.results {
                    let (value, size) = match storage {
                        Storage::Integer(i) => (registers.integer[i as usize], 8),
                        Storage::Vector(i) => (registers.vector[i as usize], 16),
                        _ => unreachable!("results are in registers"),
                    };
                    at.cast::<u64>().write_unaligned(value);
                    at = at.add(size);
                }
            }
        }
        Ok(match self.results.first() {
            Some(Storage::Vector(i)) if !self.needs_return_buffer => result.slot(registers.vector[*i as usize]),
            Some(Storage::Integer(i)) if !self.needs_return_buffer => result.slot(registers.integer[*i as usize]),
            _ => Slot::NONE,
        })
    }
}

/// The entry of all upcalls, with the stub in r10.
#[unsafe(naked)]
unsafe extern "C" fn upcall_entry() {
    naked_asm!(
        "push rbp",
        "mov rbp, rsp",
        "sub rsp, 256",
        "mov [rsp], rax",
        "mov [rsp + 8], rcx",
        "mov [rsp + 16], rdx",
        "mov [rsp + 48], rsi",
        "mov [rsp + 56], rdi",
        "mov [rsp + 64], r8",
        "mov [rsp + 72], r9",
        "movsd [rsp + 128], xmm0",
        "movsd [rsp + 136], xmm1",
        "movsd [rsp + 144], xmm2",
        "movsd [rsp + 152], xmm3",
        "movsd [rsp + 160], xmm4",
        "movsd [rsp + 168], xmm5",
        "movsd [rsp + 176], xmm6",
        "movsd [rsp + 184], xmm7",
        "mov rdi, r10",
        "mov rsi, rsp",
        // Behind the saved rbp and the return address.
        "lea rdx, [rbp + 16]",
        "call {upcall}",
        "mov rax, [rsp]",
        "mov rdx, [rsp + 16]",
        "movsd xmm0, [rsp + 128]",
        "movsd xmm1, [rsp + 136]",
        "leave",
        "ret",
        upcall = sym upcall,
    )
}

unsafe extern "C" fn upcall(stub: &UpcallStub, registers: &mut Registers, stack: *const u64) {
    let mut buffer = vec![0u64; stub.return_buffer.unwrap_or(0).div_ceil(8)];
    let buffer_address = buffer.as_mut_ptr() as u64;
    let value = |registers: &Registers, storage: Storage| match storage {
        Storage::ReturnBuffer => buffer_address,
        Storage::Integer(i) => registers.integer[i as usize],
        Storage::Vector(i) => registers.vector[i as usize],
        // SAFETY: C calls the stub as the function that it was made for.
        Storage::Stack(i) => unsafe { stack.add(i as usize).read() },
        Storage::TargetAddress | Storage::CapturedState => unreachable!("only for calls from Java"),
    };
    // SAFETY: the VM that made the stub.
    let result = unsafe { stub.call(|i| value(registers, stub.arguments[i])) };
    if stub.return_buffer.is_some() {
        let mut at = 0;
        for &storage in &stub.results {
            match storage {
                Storage::Integer(i) => { registers.integer[i as usize] = buffer[at]; at += 1; }
                Storage::Vector(i) => { registers.vector[i as usize] = buffer[at]; at += 2; }
                _ => unreachable!("results are in registers"),
            }
        }
    } else {
        match stub.results.first() {
            Some(Storage::Vector(i)) => registers.vector[*i as usize] = result.0,
            Some(Storage::Integer(i)) => registers.integer[*i as usize] = result.0,
            _ => {}
        }
    }
}

/// The code of the upcall stubs: each loads its `UpcallStub`, and jumps to `upcall_entry`.
struct UpcallCode { page: usize, used: usize, free: Vec<usize> }

const STUB_SIZE: usize = 32;
const CODE_SIZE: usize = 64 << 10;

static UPCALL_CODE: Mutex<UpcallCode> = Mutex::new(UpcallCode { page: 0, used: CODE_SIZE, free: vec![] });

impl UpcallCode {
    /// None: no memory.
    fn add(&mut self, stub: Box<UpcallStub>) -> Option<usize> {
        let at = match self.free.pop() {
            Some(at) => at,
            None => {
                if self.used + STUB_SIZE > CODE_SIZE {
                    // SAFETY: a new anonymous mapping.
                    let page = unsafe {
                        libc::mmap(std::ptr::null_mut(), CODE_SIZE, libc::PROT_READ | libc::PROT_WRITE | libc::PROT_EXEC,
                            libc::MAP_PRIVATE | libc::MAP_ANONYMOUS, -1, 0)
                    };
                    if page == libc::MAP_FAILED { return None; }
                    (self.page, self.used) = (page as usize, 0);
                }
                self.used += STUB_SIZE;
                self.page + self.used - STUB_SIZE
            }
        };
        let mut code = Vec::with_capacity(STUB_SIZE);
        // mov r10, stub; mov r11, upcall_entry; jmp r11
        code.extend([0x49, 0xba]);
        code.extend((Box::into_raw(stub) as u64).to_le_bytes());
        code.extend([0x49, 0xbb]);
        code.extend((upcall_entry as unsafe extern "C" fn() as usize as u64).to_le_bytes());
        code.extend([0x41, 0xff, 0xe3]);
        // SAFETY: nobody has the address of this part of the mapping.
        unsafe { std::ptr::copy_nonoverlapping(code.as_ptr(), at as *mut u8, code.len()); }
        Some(at)
    }

    /// SAFETY: from `add`, and C doesn't call it any more.
    unsafe fn remove(&mut self, at: usize) -> Box<UpcallStub> {
        self.free.push(at);
        unsafe { Box::from_raw(((at + 2) as *const u64).read_unaligned() as *mut UpcallStub) }
    }
}

/// The address of a function that calls `stub`. None: no memory.
pub(super) fn add_upcall(stub: Box<UpcallStub>) -> Option<usize> { UPCALL_CODE.lock().unwrap().add(stub) }

/// SAFETY: from `add_upcall`, and C doesn't call it any more.
pub(super) unsafe fn remove_upcall(at: usize) -> Box<UpcallStub> { unsafe { UPCALL_CODE.lock().unwrap().remove(at) } }
