//! Throwable backtraces, after HotSpot's java_lang_Throwable (BacktraceBuilder,
//! fill_in_stack_trace, get_stack_trace_elements).
//!
//! A throw records only a method and a bci per frame, in chunks of
//! TRACE_CHUNK_SIZE frames. The StackTraceElements, with their strings and line
//! numbers, are made when Java asks for them.
//!
//! A chunk is an Object[]: { short[] method idnums, int[] bcis, Object[]
//! mirrors of the methods' classes, next chunk, an object if the top frame was
//! left out as a hidden one }. HotSpot also keeps the
//! method names and the class version, for classes redefined after the throw,
//! which we don't support.

use super::*;
use crate::class_loader::class_file::ClassFile;
use crate::class_loader::methods::MethodInfo;
use crate::runtime::oopmap::bytecodes::instruction_starts;
use crate::runtime::types::{ElemType, Slot};
use crate::runtime::vframe::VFrame;

const TRACE_METHODS: usize = 0;
const TRACE_BCIS: usize = 1;
const TRACE_MIRRORS: usize = 2;
const TRACE_NEXT: usize = 3;
const TRACE_HIDDEN: usize = 4;
const TRACE_SIZE: usize = 5;
const TRACE_CHUNK_SIZE: usize = 32;

/// -XX:MaxJavaStackTraceDepth, of which 0 is no limit.
fn max_stack_trace_depth() -> usize {
    match crate::runtime::arguments::flags().MaxJavaStackTraceDepth {
        0 => usize::MAX,
        depth => depth as usize,
    }
}

/// The chunk being filled; written to the heap when full or at the end.
struct Chunk {
    methods: [u16; TRACE_CHUNK_SIZE],
    bcis: [i32; TRACE_CHUNK_SIZE],
    mirrors: [ju4; TRACE_CHUNK_SIZE],
    len: usize,
}

/// Backtrace::get_line_number. -1: not known, -2: a native method.
fn line_number(method: &MethodInfo, bci: usize) -> i32 {
    if method.is_native() { return -2; }
    method.get_code().and_then(|code| code.get_line_number(bci as u16)).map_or(-1, |line| line as i32)
}

/// print_stack_element_to_stream
fn stack_element_text(method: &MethodInfo, bci: usize) -> String {
    // SAFETY: classes stay as long as the VM.
    let holder = unsafe { &*method.holder() };
    let module = holder.module().and_then(|module| Some((module.name.as_deref()?, module.version())));
    let module = module.map_or(String::new(), |(name, version)| version.map_or(format!("{name}/"), |version| format!("{name}@{version}/")));
    let place = match (line_number(method, bci), holder.get_source_file_name()) {
        (-2, _) => "Native Method".to_owned(),
        (-1, Some(file)) => file.to_string(),
        (line, Some(file)) => format!("{file}:{line}"),
        (_, None) => "Unknown Source".to_owned(),
    };
    format!("{}.{}({module}{place})", holder.external_name(), method.get_name())
}

impl JavaThread {
    /// java_lang_Throwable::fill_in_stack_trace. Allocates without a
    /// safepoint, so raw references stay valid throughout.
    pub(crate) fn populate_backtrace(&mut self, throwable: ju4) {
        if throwable == 0 { return; }
        if let Err(e) = self.fill_in_stack_trace(throwable) {
            log::warn!("[BACKTRACE] {}", e);
        }
    }

    fn fill_in_stack_trace(&mut self, throwable: ju4) -> Result<()> {
        {
            let t = vm!(self, heap).get_obj_view(throwable)?;
            types::THROWABLE_BACKTRACE.write(&t, Slot::NULL)?;
            types::THROWABLE_STACKTRACE.write(&t, Slot::NULL)?;
        }
        // SAFETY: ClassFiles are Box-pinned for the VM's lifetime.
        let thrown = unsafe { &*self.klass_with_supers(throwable)? };
        // A superclass of `thrown` has its supers built, as `thrown` has.
        let is_a = |holder: *const ClassFile| {
            !holder.is_null()
                && unsafe { &*holder }.super_depth_if_built().is_some_and(|d| thrown.is_subtype_of(holder, d))
        };

        let mut chunk = Chunk { methods: [0; 32], bcis: [0; 32], mirrors: [0; 32], len: 0 };
        let (mut head, mut last, mut total) = (0, 0, 0);
        // The format of the stack trace is:
        // - 1 or more fillInStackTrace frames for the exception class (skipped)
        // - 0 or more <init> methods for the exception class (skipped)
        // - rest of the stack
        let (mut past_fill, mut past_init) = (false, false);
        let mut hides_top_frame = false;
        let shows_hidden = crate::runtime::arguments::flags().ShowHiddenFrames;
        // SAFETY: filling in the trace allocates but runs no Java code, so the
        // thread's activations stay as they are.
        let vframes = unsafe { &*(self as *const Self) }.vframes();
        for vframe in vframes {
            if total == max_stack_trace_depth() { break; }
            if !past_fill && matches!(vframe, VFrame::Native { method: [_, "fillInStackTrace", _], .. }) { continue; }
            let (method, bci) = self.method_and_bci(&vframe);
            if method.is_null() { continue; }
            // SAFETY: MethodInfos are Box-pinned for the VM's lifetime.
            let m = unsafe { &*method };
            if !past_fill {
                if m.get_name() == "fillInStackTrace" && is_a(m.holder()) { continue; }
                past_fill = true;
            }
            if !past_init {
                if m.get_name() == "<init>" && is_a(m.holder()) { continue; }
                past_init = true;
            }
            if (m.is_hidden() && !shows_hidden) || m.holder().is_null() {
                hides_top_frame |= total == 0;
                continue;
            }

            if chunk.len == TRACE_CHUNK_SIZE {
                last = self.push_backtrace_chunk(&mut chunk, last)?;
                if head == 0 { head = last; }
            }
            chunk.methods[chunk.len] = m.idnum;
            chunk.bcis[chunk.len] = bci as i32;
            chunk.mirrors[chunk.len] = self.mirror_of(unsafe { &*m.holder() })?;
            chunk.len += 1;
            total += 1;
        }
        last = self.push_backtrace_chunk(&mut chunk, last)?;
        if head == 0 { head = last; }
        if hides_top_frame { vm!(self, heap).get_array_view(head)?.set(TRACE_HIDDEN, Slot::obj_ref(head))?; }

        let t = vm!(self, heap).get_obj_view(throwable)?;
        types::THROWABLE_BACKTRACE.write(&t, Slot::obj_ref(head))?;
        types::THROWABLE_DEPTH.write(&t, Slot::int(total as i32))
    }

    /// The method may be null. The bytecode is the call or throw in progress.
    pub(crate) fn method_and_bci(&mut self, frame: &VFrame) -> (*const MethodInfo, usize) {
        match *frame {
            VFrame::Native { method: [class, name, desc], .. } => (vm!(self, class_loader).resolve_method_ptr(class, name, desc, true).unwrap_or(std::ptr::null()), 0),
            // pc is past its opcode, but not past the instruction.
            VFrame::Interpreted(f) => (f.method_ptr(), f.pc.saturating_sub(1)),
            #[cfg(jit)]
            VFrame::Compiled { method, bci, .. } => (method, bci),
        }
    }

    pub(crate) fn mirror_of(&mut self, class: &ClassFile) -> Result<ju4> {
        match class.java_mirror() {
            0 => vm!(self, heap).alloc_class_obj(vm_mut!(self, class_loader), class.get_name()),
            m => Ok(m),
        }
    }

    /// BacktraceBuilder::expand: write `chunk` to the heap and link it after `prev`.
    fn push_backtrace_chunk(&mut self, chunk: &mut Chunk, prev: ju4) -> Result<ju4> {
        let objects = vm!(self, heap).object_array_klass();
        let shorts = vm!(self, heap).resolve_array_klass_pub("short");
        let ints = vm!(self, heap).resolve_array_klass_pub("int");
        let methods = self.new_trace_array(shorts, TRACE_CHUNK_SIZE)?;
        let bcis = self.new_trace_array(ints, TRACE_CHUNK_SIZE)?;
        let mirrors = self.new_trace_array(objects, TRACE_CHUNK_SIZE)?;
        let head = self.new_trace_array(objects, TRACE_SIZE)?;
        // SAFETY: fresh arrays of the lengths and element types written here.
        unsafe {
            let base = |a: ju4| types::Oop::elements(a, ElemType::Ref);
            std::ptr::copy_nonoverlapping(chunk.methods.as_ptr(), types::Oop::elements(methods, ElemType::Short) as *mut u16, chunk.len);
            std::ptr::copy_nonoverlapping(chunk.bcis.as_ptr(), types::Oop::elements(bcis, ElemType::Int) as *mut i32, chunk.len);
            for (i, &m) in chunk.mirrors[..chunk.len].iter().enumerate() {
                ElemType::Ref.store(base(mirrors), i, Slot::obj_ref(m));
            }
            for (i, a) in [(TRACE_METHODS, methods), (TRACE_BCIS, bcis), (TRACE_MIRRORS, mirrors)] {
                ElemType::Ref.store(base(head), i, Slot::obj_ref(a));
            }
            crate::runtime::cardtable::mark_range(base(mirrors) as *const crate::runtime::compressed_oops::NarrowOop, TRACE_CHUNK_SIZE);
            crate::runtime::cardtable::mark_range(base(head) as *const crate::runtime::compressed_oops::NarrowOop, TRACE_SIZE);
        }
        if prev != 0 {
            vm!(self, heap).get_array_view(prev)?.set(TRACE_NEXT, Slot::obj_ref(head))?;
        }
        chunk.len = 0;
        Ok(head)
    }

    fn new_trace_array(&mut self, klass: types::KlassPtr, len: usize) -> Result<ju4> {
        let class = klass.get().ok_or_else(|| eyre!("array classes not set up yet"))?;
        {
            let _ = class;
            Ok(self.tlab_alloc_array(klass, len))
        }
}

    /// BacktraceIterator: the (method, bci) pairs of a backtrace, top frame first.
    pub(crate) fn backtrace_frames(&self, backtrace: ju4) -> Result<Vec<(*const MethodInfo, usize)>> {
        let heap = vm!(self, heap);
        let mut out = Vec::new();
        let mut chunk = backtrace;
        while chunk != 0 {
            let c = heap.get_array_view(chunk)?;
            let part = |i: usize| -> Result<_> { heap.get_array_view(c.get(i)?.as_ref()) };
            let (methods, bcis, mirrors) = (part(TRACE_METHODS)?, part(TRACE_BCIS)?, part(TRACE_MIRRORS)?);
            for i in 0..TRACE_CHUNK_SIZE {
                let mirror = mirrors.get(i)?.as_ref();
                if mirror == 0 { return Ok(out); }
                // SAFETY: ClassFiles are Box-pinned for the VM's lifetime.
                let class = unsafe { &*heap.mirror_klass(mirror)? };
                out.push((class.method_with_idnum(methods.get(i)?.as_int() as u16), bcis.get(i)?.as_int() as usize));
            }
            chunk = c.get(TRACE_NEXT)?.as_ref();
        }
        Ok(out)
    }

    /// java_lang_Throwable::get_top_method_and_bci: None if that frame isn't in the backtrace.
    fn top_method_and_bci(&self, throwable: ju4) -> Result<Option<(&'static MethodInfo, usize)>> {
        let heap = vm!(self, heap);
        let backtrace = heap.get_obj_view(throwable)?.get(&types::THROWABLE_BACKTRACE)?.as_ref();
        if backtrace == 0 || !heap.get_array_view(backtrace)?.get(TRACE_HIDDEN)?.is_null() { return Ok(None); }
        let Some(&(method, pc)) = self.backtrace_frames(backtrace)?.first() else { return Ok(None) };
        // SAFETY: methods stay as long as the VM.
        let Some(method) = (unsafe { method.as_ref() }) else { return Ok(None) };
        // The interpreter can have been past some operands of the instruction.
        let code = method.get_code().map_or(&[][..], |code| code.get_code_vec());
        Ok(instruction_starts(code).into_iter().take_while(|&start| start <= pc).last().map(|bci| (method, bci)))
    }

    /// JVM_GetExtendedNPEMessage
    pub(crate) fn extended_null_pointer_message(&mut self, exception: ju4) -> Result<Slot> {
        if !crate::runtime::arguments::flags().ShowCodeDetailsInExceptionMessages { return Ok(Slot::NULL); }
        let message = self.top_method_and_bci(exception)?.and_then(|(method, bci)| crate::runtime::bytecode_utils::null_pointer_message(method, bci));
        let Some(message) = message else { return Ok(Slot::NULL) };
        Ok(Slot::obj_ref(vm!(self, heap).alloc_string(vm_mut!(self, class_loader), &message)?))
    }

    /// java_lang_Throwable::get_stack_trace_elements
    /// (StackTraceElement.initStackTraceElements).
    pub(crate) fn get_stack_trace_elements(&mut self, elements: ju4, backtrace: ju4, depth: i32) -> Result<()> {
        if backtrace == 0 || elements == 0 {
            self.pending_exception = Some(self.alloc_exception("java/lang/NullPointerException").0);
            return Ok(());
        }
        if vm!(self, heap).get_array_view(elements)?.len() as i32 != depth {
            self.pending_exception = Some(self.alloc_exception("java/lang/IndexOutOfBoundsException").0);
            return Ok(());
        }
        for (i, (method, bci)) in self.backtrace_frames(backtrace)?.into_iter().enumerate() {
            let element = vm!(self, heap).get_array_view(elements)?.get(i)?.as_ref();
            if element == 0 {
                self.pending_exception = Some(self.alloc_exception("java/lang/NullPointerException").0);
                return Ok(());
            }
            // SAFETY: MethodInfos and ClassFiles are Box-pinned for the VM's lifetime.
            self.fill_in_stack_trace_element(element, unsafe { &*method }, bci)?;
        }
        Ok(())
    }

    /// java_lang_StackTraceElement::fill_in
    pub(crate) fn fill_in_stack_trace_element(&mut self, element: ju4, method: &MethodInfo, bci: usize) -> Result<()> {
        // SAFETY: as above.
        let holder = unsafe { &*method.holder() };
        let mirror = self.mirror_of(holder)?;
        let mut fields = vec![
            ("declaringClass", self.intern_string(&holder.external_name())?),
            ("declaringClassObject", mirror),
            ("methodName", self.intern_string(method.get_name())?),
        ];
        let loader = vm!(self, heap).get_obj_view(mirror)?.get_field("classLoader")?.as_ref();
        if loader != 0 {
            fields.push(("classLoaderName", vm!(self, heap).get_obj_view(loader)?.get(&types::LOADER_NAME)?.as_ref()));
        }
        if let Some((name, module)) = holder.module().and_then(|m| Some((m.name.as_deref()?, m))) {
            fields.push(("moduleName", self.intern_string(name)?));
            if let Some(v) = module.version() { fields.push(("moduleVersion", self.intern_string(&v)?)); }
        }
        if let Some(file) = holder.get_source_file_name() {
            fields.push(("fileName", self.intern_string(&file)?));
        }
        let e = vm!(self, heap).get_obj_view(element)?;
        for (name, value) in fields { e.put_field(name, Slot::obj_ref(value))?; }
        e.put_field("lineNumber", Slot::int(line_number(method, bci)))
    }

    /// java_lang_Throwable::print: the class and the message
    fn throwable_text(&self, throwable: ju4) -> Result<String> {
        let heap = vm!(self, heap);
        let object = heap.get_obj_view(throwable)?;
        // SAFETY: classes stay as long as the VM.
        let class = unsafe { &*heap.obj_klass(throwable) }.external_name();
        Ok(match object.get(&types::THROWABLE_MESSAGE)?.as_ref() {
            0 => class,
            message => format!("{class}: {}", heap.get_string(message)?),
        })
    }

    /// java_lang_Throwable::print_stack_trace, with the causes
    fn print_stack_trace(&mut self, throwable: ju4) -> Result<()> {
        println!("{}", self.throwable_text(throwable)?);
        let mut throwable = throwable;
        loop {
            let object = vm!(self, heap).get_obj_view(throwable)?;
            let (class, backtrace) = (object.get_classname().to_owned(), object.get(&types::THROWABLE_BACKTRACE)?.as_ref());
            if backtrace == 0 {
                println!("\t<<no stack trace available>>");
                return Ok(());
            }
            for (method, bci) in self.backtrace_frames(backtrace)? {
                // SAFETY: as in `get_stack_trace_elements`.
                println!("\tat {}", unsafe { stack_element_text(&*method, bci) });
            }
            throwable = self.call_and_resolve_method(&class, "getCause", "()Ljava/lang/Throwable;", &[Slot::obj_ref(throwable)])?.as_ref();
            // As in HotSpot, what getCause throws is ignored.
            if self.pending_exception.take().is_some() || throwable == 0 { return Ok(()); }
            println!("Caused by: {}", self.throwable_text(throwable)?);
        }
    }

    /// vm_exit_during_initialization, for what Java code threw. Other errors are returned.
    pub(super) fn exit_during_initialization(&mut self, error: color_eyre::Report) -> Result<()> {
        let Some(&errors::PendingException(thrown)) = error.downcast_ref() else { return Err(error) };
        self.pending_exception = None;
        println!("Error occurred during initialization of VM");
        self.print_stack_trace(thrown)?;
        println!();
        std::process::exit(1)
    }

    /// What each of `threads` (a java.lang.Thread) runs, at one moment. None for one that
    /// doesn't run. VM_ThreadDump, and the handshake of java_lang_Thread::async_get_stack_trace.
    fn stacks_of(&mut self, threads: &[ju4], with_hidden: bool) -> Vec<Option<Vec<(*const MethodInfo, usize)>>> {
        let first = self.scratch_roots.len();
        let _scope = self.scratch_scope();
        self.scratch_roots.extend_from_slice(threads);
        let mut stacks = vec![None; threads.len()];
        let mut dump = |jt: &mut JavaThread, threads: &[ju4]| {
            let thread = jt.thread_obj.as_ref();
            if thread == 0 { return; }
            for i in (0..threads.len()).filter(|&i| threads[i] == thread) { stacks[i] = Some(jt.java_stack(with_hidden)); }
        };
        self.at_safepoint(|jvm| {
            // No collection moves them now.
            let threads = jvm.scratch_roots[first..].to_vec();
            dump(jvm, &threads);
            vm_direct!(jvm, thread_registry).for_each_other_thread(jvm.vm_id, |jt| dump(jt, &threads));
        });
        stacks
    }

    /// The methods that this thread runs, which waits meanwhile.
    pub(crate) fn java_stack(&mut self, with_hidden: bool) -> Vec<(*const MethodInfo, usize)> {
        // Stopped at a poll, it is before the instruction at its pc, and not in it.
        let next = self.is_at_poll.then(|| self.frames.last().map(|f| f as *const frame::Frame)).flatten();
        let with_hidden = with_hidden || crate::runtime::arguments::flags().ShowHiddenFrames;
        // SAFETY: nothing here changes the frames.
        let vframes = unsafe { &*(self as *const Self) }.vframes();
        vframes.map(|vframe| match vframe {
            VFrame::Interpreted(f) if next == Some(f as *const _) => (f.method_ptr(), f.pc),
            vframe => self.method_and_bci(&vframe),
        // SAFETY: methods stay as long as the VM.
        }).filter(|(method, _)| unsafe { method.as_ref() }.is_some_and(|m| (with_hidden || !m.is_hidden()) && !m.holder().is_null()))
            .collect()
    }

    /// ThreadStackTrace::allocate_fill_stack_trace_element_array
    pub(crate) fn new_stack_trace(&mut self, stack: &[(*const MethodInfo, usize)]) -> Result<ju4> {
        let mut elements = Vec::with_capacity(stack.len());
        for &(method, bci) in stack {
            let element = vm!(self, heap).alloc_obj(vm_mut!(self, class_loader), "java/lang/StackTraceElement")?;
            // SAFETY: as above.
            self.fill_in_stack_trace_element(element, unsafe { &*method }, bci)?;
            elements.push(Slot::obj_ref(element));
        }
        vm!(self, heap).alloc_array("java/lang/StackTraceElement", elements, stack.len())
    }

    /// Thread.getStackTrace0 (java_lang_Thread::async_get_stack_trace)
    pub(crate) fn async_get_stack_trace(&mut self, thread: ju4) -> Result<Slot> {
        self.init_class("java/lang/StackTraceElement")?;
        match self.stacks_of(&[thread], false).pop().flatten() {
            Some(mut stack) if !stack.is_empty() => {
                stack.truncate(max_stack_trace_depth());
                Ok(Slot::obj_ref(self.new_stack_trace(&stack)?))
            }
            _ => Ok(Slot::NULL),
        }
    }

    /// Thread.dumpThreads (JVM_DumpThreads)
    pub(crate) fn dump_threads(&mut self, threads: ju4) -> Result<Slot> {
        if threads == 0 { return Err(self.alloc_exception("java/lang/NullPointerException").into()); }
        let array = vm!(self, heap).get_array_view(threads)?;
        let threads = (0..array.len()).map(|i| Ok(array.get(i)?.as_ref())).collect::<Result<Vec<_>>>()?;
        if threads.is_empty() { return Err(self.alloc_exception("java/lang/IllegalArgumentException").into()); }
        self.init_class("java/lang/StackTraceElement")?;
        let mut traces = Vec::with_capacity(threads.len());
        for stack in self.stacks_of(&threads, true) {
            traces.push(match stack { Some(stack) => Slot::obj_ref(self.new_stack_trace(&stack)?), None => Slot::NULL });
        }
        vm!(self, heap).alloc_array("[Ljava/lang/StackTraceElement;", traces, threads.len()).map(Slot::obj_ref)
    }

    fn intern_string(&mut self, s: &str) -> Result<ju4> {
        vm!(self, heap).alloc_string(vm_mut!(self, class_loader), s)
    }
}
