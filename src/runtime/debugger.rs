use std::io::{self, BufRead, Write};
use std::os::unix::net::UnixListener;

use crate::runtime::{frame, heap, types};

#[derive(Debug, Clone)]
pub enum Breakpoint {
    Counter(u64),
    ClassMethod(String, Option<String>, Option<usize>),
}

#[derive(Debug)]
enum DebugMode {
    Cli,
    Socket(UnixListener),
}

#[derive(Debug)]
pub struct Debugger {
    breakpoints: Vec<Breakpoint>,
    enabled: bool,
    stepping: bool,
    step_count: u64,
    continue_until: Option<u64>,
    mode: DebugMode,
}

impl Debugger {
    pub fn from_env() -> Option<Self> {
        let brk = std::env::var("JVMCRAFT_BREAK").ok()?;
        let mut breakpoints = Vec::new();

        for part in brk.split(',') {
            let part = part.trim();
            if part.is_empty() { continue; }
            if let Ok(n) = part.parse::<u64>() {
                breakpoints.push(Breakpoint::Counter(n));
            } else if part.starts_with("counter:") {
                if let Ok(n) = part[8..].parse::<u64>() {
                    breakpoints.push(Breakpoint::Counter(n));
                }
            } else {
                let (rest, pc) = if let Some(idx) = part.rfind(':') {
                    if let Ok(pc) = part[idx+1..].parse::<usize>() {
                        (&part[..idx], Some(pc))
                    } else {
                        (part, None)
                    }
                } else {
                    (part, None)
                };
                let (class, method) = if let Some(idx) = rest.rfind('.') {
                    let m = &rest[idx+1..];
                    if m.chars().next().map_or(false, |c| c.is_lowercase() || c == '<') {
                        (rest[..idx].to_string(), Some(m.to_string()))
                    } else {
                        (rest.to_string(), None)
                    }
                } else {
                    (rest.to_string(), None)
                };
                breakpoints.push(Breakpoint::ClassMethod(class, method, pc));
            }
        }

        if breakpoints.is_empty() { return None; }

        let mode = if let Ok(sock_path) = std::env::var("JVMCRAFT_DBG_SOCK") {
            let _ = std::fs::remove_file(&sock_path);
            match UnixListener::bind(&sock_path) {
                Ok(listener) => {
                    eprintln!("[DBG] Socket mode: listening on {}", sock_path);
                    DebugMode::Socket(listener)
                }
                Err(e) => {
                    eprintln!("[DBG] Failed to bind socket {}: {}, falling back to CLI", sock_path, e);
                    DebugMode::Cli
                }
            }
        } else {
            DebugMode::Cli
        };

        eprintln!("[DBG] Debugger active with {} breakpoint(s)", breakpoints.len());
        for bp in &breakpoints {
            eprintln!("[DBG]   {:?}", bp);
        }
        eprintln!("[DBG] Commands: stack, locals, heap <ref>, fields <ref>, frames, step [N], continue, break <spec>, delete <idx>, list, quit");

        Some(Debugger {
            breakpoints,
            enabled: true,
            stepping: false,
            step_count: 0,
            continue_until: None,
            mode,
        })
    }

    pub fn should_break(&mut self, counter: u64, frame: &frame::Frame) -> bool {
        if !self.enabled { return false; }

        if let Some(until) = self.continue_until {
            if counter < until { return false; }
            self.continue_until = None;
        }

        if self.stepping {
            if self.step_count > 0 {
                self.step_count -= 1;
                return false;
            }
            return true;
        }

        let classname = frame.get_classname();
        let method_name = frame.get_method_name();
        let pc = frame.get_pc();

        for bp in &self.breakpoints {
            match bp {
                Breakpoint::Counter(n) => {
                    if counter == *n { return true; }
                }
                Breakpoint::ClassMethod(class, method, bp_pc) => {
                    if !classname.contains(class.as_str()) { continue; }
                    if let Some(m) = method {
                        if method_name != m { continue; }
                    }
                    if let Some(p) = bp_pc {
                        if pc != *p { continue; }
                    }
                    return true;
                }
            }
        }
        false
    }

    pub fn repl(&mut self, counter: u64, frames: &[frame::Frame], heap: &heap::Heap, arena_buf: &[types::Slot]) {
        let frame = frames.last().unwrap();
        let pc = frame.get_pc();
        let banner = format!(
            "\n[DBG] Break at #{} {}.{} pc={} | stack_depth={}",
            counter, frame.get_classname(), frame.get_method_name(), pc, frame.stack_len()
        );

        match &self.mode {
            DebugMode::Cli => {
                eprintln!("{}", banner);
                self.repl_cli(counter, frames, heap, arena_buf);
            }
            DebugMode::Socket(_) => {
                eprintln!("{}", banner);
                self.repl_socket(counter, frames, heap, arena_buf);
            }
        }
    }

    fn repl_cli(&mut self, counter: u64, frames: &[frame::Frame], heap: &heap::Heap, arena_buf: &[types::Slot]) {
        let stdin = io::stdin();
        loop {
            eprint!("(jvmdb) ");
            io::stderr().flush().ok();

            let mut line = String::new();
            if stdin.lock().read_line(&mut line).unwrap_or(0) == 0 {
                self.enabled = false;
                return;
            }
            let line = line.trim();
            if line.is_empty() { continue; }

            let mut output = String::new();
            let action = self.handle_command(line, counter, frames, heap, arena_buf, &mut output);
            if !output.is_empty() {
                eprint!("{}", output);
            }
            match action {
                Action::Continue | Action::Step => return,
                Action::Quit => { self.enabled = false; return; }
                Action::None => {}
            }
        }
    }

    fn repl_socket(&mut self, counter: u64, frames: &[frame::Frame], heap: &heap::Heap, arena_buf: &[types::Slot]) {
        // Take the listener out to avoid borrow conflict with self.handle_command
        let mut mode_tmp = DebugMode::Cli;
        std::mem::swap(&mut self.mode, &mut mode_tmp);
        let listener = match &mode_tmp {
            DebugMode::Socket(l) => l,
            _ => { self.mode = mode_tmp; return; }
        };

        loop {
            let stream = match listener.accept() {
                Ok((stream, _)) => stream,
                Err(_) => { self.enabled = false; self.mode = mode_tmp; return; }
            };

            let mut reader = io::BufReader::new(&stream);

            let mut line = String::new();
            if reader.read_line(&mut line).unwrap_or(0) == 0 {
                continue;
            }
            let line = line.trim();
            if line.is_empty() { continue; }

            let mut output = String::new();
            let action = self.handle_command(line, counter, frames, heap, arena_buf, &mut output);

            let writer = reader.get_mut();
            let _ = writer.write_all(output.as_bytes());
            let _ = writer.flush();

            match action {
                Action::Continue | Action::Step => { self.mode = mode_tmp; return; }
                Action::Quit => { self.enabled = false; self.mode = mode_tmp; return; }
                Action::None => {}
            }
        }
    }

    fn handle_command(
        &mut self,
        line: &str,
        counter: u64,
        frames: &[frame::Frame],
        heap: &heap::Heap,
        arena_buf: &[types::Slot],
        out: &mut String,
    ) -> Action {
        use std::fmt::Write as FmtWrite;

        let parts: Vec<&str> = line.splitn(3, ' ').collect();
        match parts[0] {
            "s" | "step" => {
                let n: u64 = parts.get(1).and_then(|s| s.parse().ok()).unwrap_or(1);
                self.stepping = true;
                self.step_count = n.saturating_sub(1);
                return Action::Step;
            }
            "c" | "continue" => {
                self.stepping = false;
                return Action::Continue;
            }
            "n" | "next" => {
                let n: u64 = parts.get(1).and_then(|s| s.parse().ok()).unwrap_or(1);
                self.continue_until = Some(counter + n);
                self.stepping = false;
                return Action::Continue;
            }
            "stack" => {
                if let Some(idx) = parts.get(1).and_then(|s| s.parse::<usize>().ok()) {
                    // stack N — show full detail of frame #N
                    if let Some(f) = frames.get(frames.len().saturating_sub(1 + idx)) {
                        let _ = writeln!(out, "  #{} {}.{} pc={}", idx, f.get_classname(), f.get_method_name(), f.get_pc());
                        let stack = f.get_stack_slice(arena_buf);
                        let _ = writeln!(out, "  Stack ({} entries):", stack.len());
                        for (i, v) in stack.iter().rev().enumerate() {
                            let extra = Self::type_extra_info(v, heap);
                            let _ = writeln!(out, "    [{}] {}{}", i, v, extra);
                        }
                    }
                } else {
                    // stack — full summary of all frames
                    for (i, f) in frames.iter().rev().enumerate() {
                        let stack = f.get_stack_slice(arena_buf);
                        let summary: String = stack.iter().rev().take(4)
                            .map(|v| {
                                let s = format!("{}", v);
                                if s.len() > 25 { format!("{}...", &s[..22]) } else { s }
                            })
                            .collect::<Vec<_>>().join(", ");
                        let ellipsis = if stack.len() > 4 { " ..." } else { "" };
                        let _ = writeln!(out, "  #{:<2} {}.{} pc={:<3} stack({}): [{}{}]",
                            i, f.get_classname(), f.get_method_name(), f.get_pc(),
                            stack.len(), summary, ellipsis);
                    }
                }
            }
            "locals" | "local" => {
                let f = if let Some(idx) = parts.get(1).and_then(|s| s.parse::<usize>().ok()) {
                    frames.get(frames.len().saturating_sub(1 + idx))
                } else {
                    frames.last()
                };
                if let Some(f) = f {
                    let locals = f.get_locals_slice(arena_buf);
                    let _ = writeln!(out, "  Locals ({}):", locals.len());
                    for (i, v) in locals.iter().enumerate() {
                        let extra = Self::type_extra_info(v, heap);
                        let _ = writeln!(out, "    [{}] {}{}", i, v, extra);
                    }
                }
            }
            "heap" | "obj" => {
                if let Some(ref_str) = parts.get(1) {
                    if let Ok(obj_ref) = ref_str.parse::<u32>() {
                        Self::fmt_heap_obj(obj_ref, heap, out);
                    } else {
                        let _ = writeln!(out, "  Usage: heap <obj_ref>");
                    }
                } else {
                    let _ = writeln!(out, "  Usage: heap <obj_ref>");
                }
            }
            "fields" => {
                if let Some(ref_str) = parts.get(1) {
                    if let Ok(obj_ref) = ref_str.parse::<u32>() {
                        if let Ok(obj) = heap.get_obj_view(obj_ref) {
                            Self::fmt_obj_fields(obj, heap, out);
                        } else {
                            let _ = writeln!(out, "  Not an object: ref={}", obj_ref);
                        }
                    }
                }
            }
            "str" => {
                if let Some(ref_str) = parts.get(1) {
                    if let Ok(obj_ref) = ref_str.parse::<u32>() {
                        match heap.get_string(obj_ref) {
                            Ok(s) => { let _ = writeln!(out, "  \"{}\"", s); }
                            Err(e) => { let _ = writeln!(out, "  Error: {}", e); }
                        }
                    }
                }
            }
            "arr" | "array" => {
                if let Some(ref_str) = parts.get(1) {
                    if let Ok(arr_ref) = ref_str.parse::<u32>() {
                        Self::fmt_array(arr_ref, heap, out);
                    }
                }
            }
            "frames" | "bt" => {
                let limit = parts.get(1).and_then(|s| s.parse::<usize>().ok()).unwrap_or(frames.len());
                let _ = writeln!(out, "  Call stack ({} frames):", frames.len());
                for (i, f) in frames.iter().rev().take(limit).enumerate() {
                    let _ = writeln!(out, "    #{} {}.{} pc={}", i, f.get_classname(), f.get_method_name(), f.get_pc());
                }
            }
            "b" | "break" => {
                if let Some(spec) = parts.get(1) {
                    let bp = if let Ok(n) = spec.parse::<u64>() {
                        Breakpoint::Counter(n)
                    } else {
                        let (rest, pc) = if let Some(idx) = spec.rfind(':') {
                            if let Ok(p) = spec[idx+1..].parse::<usize>() {
                                (&spec[..idx], Some(p))
                            } else {
                                (*spec, None)
                            }
                        } else {
                            (*spec, None)
                        };
                        let (class, method) = if let Some(idx) = rest.rfind('.') {
                            let m = &rest[idx+1..];
                            if m.chars().next().map_or(false, |c| c.is_lowercase() || c == '<') {
                                (rest[..idx].to_string(), Some(m.to_string()))
                            } else {
                                (rest.to_string(), None)
                            }
                        } else {
                            (rest.to_string(), None)
                        };
                        Breakpoint::ClassMethod(class, method, pc)
                    };
                    let _ = writeln!(out, "  Added breakpoint: {:?}", bp);
                    self.breakpoints.push(bp);
                }
            }
            "delete" | "del" => {
                if let Some(idx_str) = parts.get(1) {
                    if let Ok(idx) = idx_str.parse::<usize>() {
                        if idx < self.breakpoints.len() {
                            let removed = self.breakpoints.remove(idx);
                            let _ = writeln!(out, "  Removed: {:?}", removed);
                        }
                    }
                }
            }
            "list" | "info" => {
                let _ = writeln!(out, "  Breakpoints:");
                for (i, bp) in self.breakpoints.iter().enumerate() {
                    let _ = writeln!(out, "    [{}] {:?}", i, bp);
                }
            }
            "where" | "pos" => {
                let f = frames.last().unwrap();
                let _ = writeln!(out, "  #{} {}.{} pc={} type={}", counter, f.get_classname(), f.get_method_name(), f.get_pc(), f.get_method_type());
            }
            "q" | "quit" | "exit" => {
                let _ = writeln!(out, "[DBG] Debugger disabled.");
                return Action::Quit;
            }
            "help" | "?" => {
                let _ = writeln!(out, "  Commands:");
                let _ = writeln!(out, "    stack [frame_idx]    - show operand stack");
                let _ = writeln!(out, "    locals [frame_idx]   - show local variables");
                let _ = writeln!(out, "    heap <ref>           - inspect object");
                let _ = writeln!(out, "    fields <ref>         - list all fields");
                let _ = writeln!(out, "    str <ref>            - print string value");
                let _ = writeln!(out, "    arr <ref>            - print array contents");
                let _ = writeln!(out, "    frames / bt [N]      - show call stack");
                let _ = writeln!(out, "    where                - current position");
                let _ = writeln!(out, "    step [N]             - step N instructions");
                let _ = writeln!(out, "    next [N]             - skip N instructions");
                let _ = writeln!(out, "    continue             - run until next breakpoint");
                let _ = writeln!(out, "    break <spec>         - add breakpoint (counter, class.method:pc)");
                let _ = writeln!(out, "    delete <idx>         - remove breakpoint");
                let _ = writeln!(out, "    list                 - show breakpoints");
                let _ = writeln!(out, "    quit                 - disable debugger");
            }
            _ => {
                let _ = writeln!(out, "  Unknown command: '{}'. Type 'help' for commands.", parts[0]);
            }
        }
        Action::None
    }

    fn type_extra_info(val: &types::Slot, heap: &heap::Heap) -> String {
        let r = val.as_ref();
        if r == 0 { return String::new(); }
        if let Ok(obj) = heap.get_obj_view(r) {
            let cn = obj.get_classname();
            if cn == "java/lang/String" {
                if let Ok(s) = heap.get_string(r) {
                    return format!(" <{} \"{}\">", cn, &s[..s.len().min(60)]);
                }
            }
            return format!(" <{}>", cn);
        }
        if let Ok(arr) = heap.get_array_view(r) {
            return format!(" <{}[{}]>", arr.get_classname(), arr.len());
        }
        String::new()
    }

    fn type_extra_info_typed(val: &types::Slot, heap: &heap::Heap) -> String {
        let r = val.as_ref();
        if r == 0 {
            return String::new();
        }
        if let Ok(obj) = heap.get_obj_view(r) {
            let cn = obj.get_classname();
            if cn == "java/lang/String" {
                if let Ok(s) = heap.get_string(r) {
                    return format!(" <{} \"{}\">", cn, &s[..s.len().min(60)]);
                }
            }
            return format!(" <{}>", cn);
        }
        if let Ok(arr) = heap.get_array_view(r) {
            return format!(" <{}[{}]>", arr.get_classname(), arr.len());
        }
        String::new()
    }

    fn fmt_heap_obj(obj_ref: u32, heap: &heap::Heap, out: &mut String) {
        use std::fmt::Write as FmtWrite;
        if let Ok(obj) = heap.get_obj_view(obj_ref) {
            let _ = writeln!(out, "  Object ref={} class={}", obj_ref, obj.get_classname());
            if obj.get_classname() == "java/lang/String" {
                if let Ok(s) = heap.get_string(obj_ref) {
                    let _ = writeln!(out, "  value: \"{}\"", s);
                    return;
                }
            }
            Self::fmt_obj_fields(obj, heap, out);
        } else if let Ok(arr) = heap.get_array_view(obj_ref) {
            let _ = writeln!(out, "  Array ref={} type={} len={}", obj_ref, arr.get_classname(), arr.len());
            for i in 0..arr.len().min(20) {
                if let Ok(v) = arr.get(i) {
                    let extra = Self::slot_extra_info(v, heap);
                    let _ = writeln!(out, "    [{}] {}{}", i, v, extra);
                }
            }
            if arr.len() > 20 { let _ = writeln!(out, "    ... ({} more)", arr.len() - 20); }
        } else {
            let _ = writeln!(out, "  Not found: ref={}", obj_ref);
        }
    }

    fn fmt_obj_fields(obj: types::ObjectView, heap: &heap::Heap, out: &mut String) {
        use std::fmt::Write as FmtWrite;
        let fields = obj.get_all_fields();
        let _ = writeln!(out, "  Fields ({}):", fields.len());
        for (name, val) in &fields {
            let extra = Self::type_extra_info_typed(val, heap);
            let _ = writeln!(out, "    .{} = {}{}", name, val, extra);
        }
    }

    fn slot_extra_info(val: types::Slot, heap: &heap::Heap) -> String {
        let r = val.as_ref();
        if r == 0 { return String::new(); }
        if let Ok(obj) = heap.get_obj_view(r) {
            let cn = obj.get_classname();
            if cn == "java/lang/String" {
                if let Ok(s) = heap.get_string(r) {
                    return format!(" <{} \"{}\">", cn, &s[..s.len().min(60)]);
                }
            }
            return format!(" <{}>", cn);
        }
        if let Ok(arr) = heap.get_array_view(r) {
            return format!(" <{}[{}]>", arr.get_classname(), arr.len());
        }
        String::new()
    }

    fn fmt_array(arr_ref: u32, heap: &heap::Heap, out: &mut String) {
        use std::fmt::Write as FmtWrite;
        if let Ok(arr) = heap.get_array_view(arr_ref) {
            let _ = writeln!(out, "  Array ref={} type={} len={}", arr_ref, arr.get_classname(), arr.len());
            for i in 0..arr.len().min(50) {
                if let Ok(v) = arr.get(i) {
                    let extra = Self::slot_extra_info(v, heap);
                    let _ = writeln!(out, "    [{}] {}{}", i, v, extra);
                }
            }
            if arr.len() > 50 { let _ = writeln!(out, "    ... ({} more)", arr.len() - 50); }
        } else {
            let _ = writeln!(out, "  Not an array: ref={}", arr_ref);
        }
    }
}

enum Action {
    None,
    Continue,
    Step,
    Quit,
}
