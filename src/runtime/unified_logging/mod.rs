//! Unified logging, as in HotSpot (logConfiguration.cpp): -Xlog, and the messages of the VM.

mod output;
mod selection;
mod tags;

use output::{Decorators, Moment, Output};
use selection::{Selection, SelectionList};
use std::sync::atomic::{AtomicU8, Ordering::Relaxed};
use std::sync::{LazyLock, Mutex};
use tags::{TagSet, TAGS, TAG_SETS};

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[repr(u8)]
pub(crate) enum Level { Trace = 1, Debug, Info, Warning, Error, Off }

impl Level {
    const NAMES: [&str; 6] = ["off", "trace", "debug", "info", "warning", "error"];
    const ALL: [Level; 6] = [Level::Off, Level::Trace, Level::Debug, Level::Info, Level::Warning, Level::Error];

    fn name(self) -> &'static str { Self::NAMES[self as usize % Self::NAMES.len()] }
    fn from_name(name: &str) -> Option<Level> { Self::NAMES.iter().position(|n| n.eq_ignore_ascii_case(name)).map(|i| Self::ALL[i]) }
}

pub(crate) const METASPACE: TagSet = TagSet::new("metaspace");
pub(crate) const PAGESIZE: TagSet = TagSet::new("pagesize");
pub(crate) const CLASS_LOAD: TagSet = TagSet::new("class+load");
pub(crate) const GC: TagSet = TagSet::new("gc");
pub(crate) const GC_CPU: TagSet = TagSet::new("gc+cpu");
pub(crate) const GC_HEAP: TagSet = TagSet::new("gc+heap");
pub(crate) const GC_START: TagSet = TagSet::new("gc+start");
const CLASS_UNLOAD: TagSet = TagSet::new("class+unload");
const JNI_RESOLVE: TagSet = TagSet::new("jni+resolve");
const LOGGING: TagSet = TagSet::new("logging");
const MODULE_LOAD: TagSet = TagSet::new("module+load");
const MODULE_UNLOAD: TagSet = TagSet::new("module+unload");

/// The least level that any output wants of each tag set: warnings go to stdout by default.
static ENABLED: [AtomicU8; TAG_SETS.len()] = [const { AtomicU8::new(Level::Warning as u8) }; TAG_SETS.len()];

static CONFIGURATION: LazyLock<Mutex<Configuration>> = LazyLock::new(|| Mutex::new(Configuration {
    outputs: vec![(Output::stdout(), [Level::Warning; TAG_SETS.len()]), (Output::stderr(), [Level::Off; TAG_SETS.len()])],
}));

/// log_is_enabled
#[inline]
pub(crate) fn is_enabled(level: Level, set: TagSet) -> bool { level as u8 >= ENABLED[set.0].load(Relaxed) }

pub(crate) fn log(level: Level, set: TagSet, message: &str) {
    if is_enabled(level, set) { configuration().log(level, set, message); }
}

/// log_info(gc)(...): the text is only made if it is wanted.
macro_rules! log_info {
    ($set:expr, $($message:tt)*) => {
        if $crate::runtime::unified_logging::is_enabled($crate::runtime::unified_logging::Level::Info, $set) {
            $crate::runtime::unified_logging::log($crate::runtime::unified_logging::Level::Info, $set, &format!($($message)*));
        }
    };
}
pub(crate) use log_info;

fn configuration() -> std::sync::MutexGuard<'static, Configuration> { CONFIGURATION.lock().unwrap_or_else(|e| e.into_inner()) }

struct Configuration {
    /// stdout, stderr and the files, each with its level for each tag set.
    outputs: Vec<(Output, [Level; TAG_SETS.len()])>,
}

impl Configuration {
    fn log(&mut self, level: Level, set: TagSet, message: &str) {
        let moment = Moment::now();
        for (output, levels) in &mut self.outputs {
            if level >= levels[set.0] { output.write(&moment, level, set, message); }
        }
    }

    /// LogConfiguration::configure_output
    fn configure(&mut self, output: usize, selections: &SelectionList, decorators: Decorators) {
        let (out, levels) = &mut self.outputs[output];
        out.decorators = decorators;
        for set in TagSet::all() {
            if let Some(level) = selections.level_for(set) { levels[set.0] = level; }
        }
        // A file that nothing goes to is closed.
        if output > 1 && levels.iter().all(|&level| level == Level::Off) { self.outputs.remove(output); }
        self.update_enabled();
    }

    fn update_enabled(&self) {
        for set in TagSet::all() {
            let least = self.outputs.iter().map(|(_, levels)| levels[set.0]).min().unwrap_or(Level::Off);
            // Nothing is logged at the level Off.
            ENABLED[set.0].store(if least == Level::Off { u8::MAX } else { least as u8 }, Relaxed);
        }
    }

    /// LogConfiguration::parse_log_arguments
    fn parse(&mut self, output: &str, selections: &str, decorators: &str, options: &str, errors: &mut Vec<String>) -> bool {
        let output = if output.is_empty() { "stdout" } else { output };
        let Some(selections) = SelectionList::parse(selections, errors) else { return false };
        let default = if selections.is_undecorated() { Decorators::NONE } else { Decorators::DEFAULT };
        let Some(decorators) = Decorators::parse(decorators, default, errors) else { return false };
        let mut is_new = false;
        let index = if let Some(number) = output.strip_prefix('#') {
            match number.parse::<usize>() {
                Ok(index) if index < self.outputs.len() => index,
                _ => { errors.push(format!("Invalid output index '{output}'")); return false }
            }
        } else {
            let Some(name) = normalize_output_name(output, errors) else { return false };
            match self.outputs.iter().position(|(o, _)| o.name == name) {
                Some(index) => index,
                None => {
                    let Some(output) = Output::open(&name, options, errors) else { return false };
                    is_new = true;
                    self.outputs.push((output, [Level::Off; TAG_SETS.len()]));
                    self.outputs.len() - 1
                }
            }
        };
        if !is_new && !options.is_empty() { errors.push("Output options for existing outputs are ignored.".to_owned()); }
        self.configure(index, &selections, decorators);
        selections.report_unmatched(errors);
        true
    }
}

/// normalize_output_name: a name without a type is that of a file.
fn normalize_output_name(name: &str, errors: &mut Vec<String>) -> Option<String> {
    let quote = name.find('"');
    let equals = name.find('=').filter(|&e| quote.is_none_or(|q| e < q));
    let (prefix, rest) = match equals {
        Some(at) => name.split_at(at + 1),
        None if name == "stdout" || name == "stderr" => ("", name),
        None => ("file=", name),
    };
    if quote.is_none() { return Some(format!("{prefix}{rest}")); }
    if name.matches('"').count() < 2 {
        errors.push("Output name has opening quote but is missing a terminating quote.".to_owned());
        return None;
    }
    match rest.strip_prefix('"').and_then(|rest| rest.strip_suffix('"')).filter(|inner| !inner.contains('"')) {
        Some(inner) => Some(format!("{prefix}{inner}")),
        None => {
            errors.push("Output name can not be partially quoted. Either surround the whole name with quotation marks, \
                or do not use quotation marks at all.".to_owned());
            None
        }
    }
}

/// LogConfiguration::parse_command_line_arguments: what follows "-Xlog:". False if it is wrong;
/// why is in the log.
pub(crate) fn parse_command_line(text: &str) -> bool {
    // selections:output:decorators:options, where colons in quotes don't count
    let mut parts = vec![String::new()];
    let mut is_quoted = false;
    let mut excess = None;
    for (i, c) in text.char_indices() {
        if c == '"' { is_quoted = !is_quoted; }
        if c == ':' && !is_quoted {
            if parts.len() == 4 { excess = Some(&text[i + 1..]); break; }
            parts.push(String::new());
        } else { parts.last_mut().expect("there is one").push(c); }
    }
    if is_quoted {
        log(Level::Error, LOGGING, &format!("Missing terminating quote in -Xlog option '{text}'"));
        return false;
    }
    if let Some(excess) = excess { log(Level::Warning, LOGGING, &format!("Ignoring excess -Xlog options: \"{excess}\"")); }
    parts.resize(4, String::new());
    let [selections, output, decorators, options] = [0, 1, 2, 3].map(|i| parts[i].as_str());

    let mut errors = vec![];
    let is_valid = {
        let mut configuration = configuration();
        let standard = match output { "" | "stdout" | "#0" => Some(0), "stderr" | "#1" => Some(1), _ => None };
        let mut options = options;
        let mut is_valid = true;
        if let Some(index) = standard {
            let output = &mut configuration.outputs[index].0;
            if !std::mem::replace(&mut output.is_configured, true) {
                is_valid = output.set_options(options, &mut errors);
                options = "";
            }
        }
        is_valid && configuration.parse(output, selections, decorators, options, &mut errors)
    };
    let level = if is_valid { Level::Warning } else { Level::Error };
    for error in &errors { log(level, LOGGING, error); }
    is_valid
}

/// LogConfiguration::configure_stdout. `is_exact`: not the sets with more tags.
fn configure_stdout(level: Level, is_exact: bool, set: TagSet) {
    let mut configuration = configuration();
    let decorators = configuration.outputs[0].0.decorators;
    configuration.configure(0, &SelectionList(vec![Selection::new(set, !is_exact, level)]), decorators);
}

/// LogConfiguration::disable_logging
pub(crate) fn disable() {
    let mut configuration = configuration();
    configuration.outputs.truncate(2);
    for (_, levels) in &mut configuration.outputs { levels.fill(Level::Off); }
    configuration.update_enabled();
}

/// -verbose:WHAT. False if there is no such.
pub(crate) fn set_verbose(what: &str) -> bool {
    match what {
        "class" => for set in [CLASS_LOAD, CLASS_UNLOAD] { configure_stdout(Level::Info, true, set); },
        "module" => for set in [MODULE_LOAD, MODULE_UNLOAD] { configure_stdout(Level::Info, true, set); },
        "jni" => configure_stdout(Level::Debug, true, JNI_RESOLVE),
        _ => return false,
    }
    true
}

/// Arguments::handle_deprecated_print_gc_flags. `file`: of -Xloggc.
pub(crate) fn enable_gc_logging(file: Option<&str>, details: bool) -> bool {
    let Some(file) = file else { configure_stdout(Level::Info, !details, GC); return true };
    let mut errors = vec![];
    let is_valid = configuration().parse(file, if details { "gc*" } else { "gc" }, "", "", &mut errors);
    for error in &errors { log(Level::Error, LOGGING, error); }
    is_valid
}

fn stdout_shows(set: TagSet) -> bool { configuration().outputs[0].1[set.0] <= Level::Info }
fn on_or_off(verbose: bool) -> Level { if verbose { Level::Info } else { Level::Off } }

/// MemoryService::get_verbose and set_verbose
pub(crate) fn is_gc_verbose() -> bool { stdout_shows(GC) }
pub(crate) fn set_gc_verbose(verbose: bool) { configure_stdout(on_or_off(verbose), true, GC); update_class_unloading(); }

/// ClassLoadingService::get_verbose and set_verbose
pub(crate) fn is_class_verbose() -> bool {
    let selection = Selection::new(CLASS_LOAD, true, Level::Info);
    TagSet::all().filter(|&set| selection.selects(set)).all(stdout_shows)
}
pub(crate) fn set_class_verbose(verbose: bool) { configure_stdout(on_or_off(verbose), false, CLASS_LOAD); update_class_unloading(); }

/// ClassLoadingService::reset_trace_class_unloading
fn update_class_unloading() { configure_stdout(on_or_off(is_gc_verbose() || is_class_verbose()), false, CLASS_UNLOAD); }

/// LogConfiguration::print_command_line_help
pub(crate) fn print_help() {
    let levels: Vec<_> = Level::NAMES.iter().map(|name| format!(" {name}")).collect();
    let tags: Vec<_> = TAGS.iter().map(|name| format!(" {name}")).collect();
    print!(include_str!("help.txt"), levels = levels.join(","), decorators = Decorators::describe_all(), tags = tags.join(","));
}
