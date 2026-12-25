//! logOutput.cpp, logFileStreamOutput.cpp, logFileOutput.cpp and logDecorations.cpp: where messages
//! go, and what stands in front of them.

use super::tags::TagSet;
use super::Level;
use std::io::Write;
use std::path::Path;

/// DECORATOR_LIST, in the order of the output.
const DECORATORS: [(&str, &str); 12] = [
    ("time", "t"), ("utctime", "utc"), ("uptime", "u"), ("timemillis", "tm"), ("uptimemillis", "um"), ("timenanos", "tn"),
    ("uptimenanos", "un"), ("hostname", "hn"), ("pid", "p"), ("tid", "ti"), ("level", "l"), ("tags", "tg"),
];

/// LogDecorators: one bit for each.
#[derive(Clone, Copy, PartialEq)]
pub(super) struct Decorators(u16);

impl Decorators {
    pub(super) const NONE: Decorators = Decorators(0);
    /// uptime, level, tags
    pub(super) const DEFAULT: Decorators = Decorators(1 << 2 | 1 << 10 | 1 << 11);

    /// Without a text, `default`.
    pub(super) fn parse(text: &str, default: Decorators, errors: &mut Vec<String>) -> Option<Decorators> {
        if text.is_empty() { return Some(default); }
        if text.eq_ignore_ascii_case("none") { return Some(Self::NONE); }
        let mut bits = 0;
        for word in text.split(',') {
            let Some(i) = DECORATORS.iter().position(|(name, short)| word.eq_ignore_ascii_case(name) || word.eq_ignore_ascii_case(short)) else {
                errors.push(format!("Invalid decorator '{word}'."));
                return None;
            };
            bits |= 1 << i;
        }
        Some(Decorators(bits))
    }

    pub(super) fn describe_all() -> String {
        DECORATORS.map(|(name, short)| format!(" {name} ({short})")).join(",")
    }
}

/// When a message was written, the same for all outputs.
pub(super) struct Moment { since_epoch: std::time::Duration, uptime: std::time::Duration }

impl Moment {
    pub(super) fn now() -> Moment { Moment { since_epoch: crate::runtime::time::since_epoch(), uptime: crate::runtime::time::uptime() } }

    fn decoration(&self, decorator: usize, level: Level, set: TagSet) -> String {
        let millis = self.since_epoch.as_millis();
        match DECORATORS[decorator].0 {
            "time" => iso8601(millis as i64, false),
            "utctime" => iso8601(millis as i64, true),
            "uptime" => format!("{:.3}s", self.uptime.as_secs_f64()),
            "timemillis" => format!("{millis}ms"),
            "uptimemillis" => format!("{}ms", self.uptime.as_millis()),
            "timenanos" => format!("{}ns", crate::runtime::time::nano_time()),
            "uptimenanos" => format!("{}ns", self.uptime.as_nanos()),
            "hostname" => host_name(),
            "pid" => std::process::id().to_string(),
            "tid" => thread_id().to_string(),
            "level" => level.name().to_owned(),
            _ => set.tags().collect::<Vec<_>>().join(","),
        }
    }
}

enum Target { Stdout, Stderr, File(LogFile) }

pub(super) struct Output {
    pub(super) name: String,
    target: Target,
    pub(super) decorators: Decorators,
    /// _decorator_padding: the widest of each so far.
    widths: [usize; DECORATORS.len()],
    fold_multilines: bool,
    write_error_is_shown: bool,
    /// The options of stdout and stderr can be given once.
    pub(super) is_configured: bool,
}

impl Output {
    fn new(name: String, target: Target) -> Output {
        Output {
            name, target, decorators: Decorators::DEFAULT, widths: [0; DECORATORS.len()], fold_multilines: false, write_error_is_shown: false,
            is_configured: false,
        }
    }
    pub(super) fn stdout() -> Output { Self::new("stdout".into(), Target::Stdout) }
    pub(super) fn stderr() -> Output { Self::new("stderr".into(), Target::Stderr) }

    /// LogConfiguration::new_output. `name`: with the prefix file=
    pub(super) fn open(name: &str, options: &str, errors: &mut Vec<String>) -> Option<Output> {
        let Some(path) = name.strip_prefix("file=") else {
            errors.push(format!("Unsupported log output type: {name}"));
            return None;
        };
        let mut output = Self::new(name.to_owned(), Target::File(LogFile::new(path)));
        let is_open = output.set_options(options, errors)
            && match &mut output.target { Target::File(file) => file.open(errors), _ => true };
        let options = if options.is_empty() { "(null)" } else { options };
        if !is_open { errors.push(format!("Initialization of output '{name}' using options '{options}' failed.")); }
        is_open.then_some(output)
    }

    /// LogOutput::parse_options
    pub(super) fn set_options(&mut self, options: &str, errors: &mut Vec<String>) -> bool {
        if options.is_empty() { return true; }
        for option in options.split(',') {
            let Some((key, value)) = option.split_once('=') else {
                errors.push(format!("Invalid option '{option}' for log output ({}).", self.name));
                return false;
            };
            let known = errors.len();
            if !self.set_option(key, value, errors) {
                if errors.len() == known { errors.push(format!("Invalid option '{key}' for log output ({}).", self.name)); }
                return false;
            }
        }
        true
    }

    fn set_option(&mut self, key: &str, value: &str, errors: &mut Vec<String>) -> bool {
        match (key, &mut self.target) {
            ("foldmultilines", _) => match value.parse() {
                Ok(fold) => self.fold_multilines = fold,
                Err(_) => { errors.push(format!("Invalid option: {key} must be 'true' or 'false'.")); return false }
            },
            ("filecount", Target::File(file)) => match value.parse::<usize>() {
                Ok(count) if count <= LogFile::MAX_COUNT && !value.starts_with('+') => { file.count = count; file.is_default_count = false; }
                _ => { errors.push(format!("Invalid option: {key} must be in range [0, {}]", LogFile::MAX_COUNT)); return false }
            },
            ("filesize", Target::File(file)) => match crate::runtime::arguments::parse_memory_size(value) {
                Some(size) => file.rotate_size = size,
                None => { errors.push(format!("Invalid option: {key} must be in range [0, {}]", usize::MAX)); return false }
            },
            _ => return false,
        }
        true
    }

    /// LogFileStreamOutput::write_internal
    pub(super) fn write(&mut self, moment: &Moment, level: Level, set: TagSet, message: &str) {
        let mut text = String::new();
        for i in (0..DECORATORS.len()).filter(|i| self.decorators.0 & 1 << i != 0) {
            let decoration = moment.decoration(i, level, set);
            self.widths[i] = self.widths[i].max(decoration.len());
            text += &format!("[{decoration:<width$}]", width = self.widths[i]);
        }
        let width = text.len();
        if width > 0 { text.push(' '); }
        if self.fold_multilines {
            text += &message.replace('\\', "\\\\").replace('\n', "\\n");
        } else {
            for (i, line) in message.split('\n').enumerate() {
                if i > 0 {
                    text.push('\n');
                    if width > 0 { text += &format!("[{:width$}] ", "", width = width - 2); }
                }
                text += line;
            }
        }
        text.push('\n');
        let written = match &mut self.target {
            Target::Stdout => { let mut out = std::io::stdout().lock(); out.write_all(text.as_bytes()).and_then(|()| out.flush()) }
            Target::Stderr => std::io::stderr().lock().write_all(text.as_bytes()),
            Target::File(file) => file.write(text.as_bytes()),
        };
        if written.is_err() && !std::mem::replace(&mut self.write_error_is_shown, true) {
            let _ = writeln!(std::io::stderr(), "Could not write log: {}", self.name);
        }
    }
}

/// LogFileOutput: a file, and older ones with a number behind the name.
struct LogFile {
    name: String,
    file: Option<std::fs::File>,
    count: usize,
    is_default_count: bool,
    rotate_size: usize,
    /// The number that the present file gets.
    current: usize,
    size: usize,
}

impl LogFile {
    const MAX_COUNT: usize = 1000;

    fn new(name: &str) -> LogFile {
        // make_file_name: each once
        let name = name.replacen("%p", &std::process::id().to_string(), 1).replacen("%t", &start_time(), 1);
        let name = if name.contains("%hn") { name.replacen("%hn", &host_name(), 1) } else { name };
        LogFile { name, file: None, count: 5, is_default_count: true, rotate_size: 20 << 20, current: 0, size: 0 }
    }

    fn archive_name(&self, number: usize) -> String {
        let digits = (self.count - 1).to_string().len();
        format!("{}.{number:0digits$}", self.name)
    }

    /// LogFileOutput::initialize
    fn open(&mut self, errors: &mut Vec<String>) -> bool {
        let known = std::fs::metadata(&self.name).ok();
        #[cfg(unix)]
        if self.is_default_count && known.as_ref().is_some_and(|m| std::os::unix::fs::FileTypeExt::is_fifo(&m.file_type())) { self.count = 0; }
        if let Some(known) = known.as_ref().filter(|_| self.count > 0) {
            if !known.is_file() {
                errors.push(format!("Unable to log to file {0} with log file rotation: {0} is not a regular file", self.name));
                return false;
            }
            let Some(number) = self.next_number(errors) else { return false };
            self.current = number;
            self.archive();
        }
        let file = std::fs::OpenOptions::new().append(true).create(true).open(&self.name);
        match file {
            Ok(file) => {
                if self.count == 0 && file.metadata().is_ok_and(|m| m.is_file()) { let _ = file.set_len(0); }
                self.file = Some(file);
                true
            }
            Err(e) => { errors.push(format!("Error opening log file '{}': {}", self.name, strerror(&e))); false }
        }
    }

    /// next_file_number: the first that is free, or else the oldest.
    fn next_number(&self, errors: &mut Vec<String>) -> Option<usize> {
        let mut oldest: Option<(std::time::SystemTime, usize)> = None;
        for number in 0..self.count {
            let name = self.archive_name(number);
            let Ok(known) = Path::new(&name).metadata() else { return Some(number) };
            if !known.is_file() {
                errors.push(format!("Possible rotation target file '{name}' already exists but is not a regular file."));
                return None;
            }
            let modified = known.modified().unwrap_or(std::time::UNIX_EPOCH);
            if oldest.is_none_or(|(time, _)| time > modified) { oldest = Some((modified, number)); }
        }
        oldest.map(|(_, number)| number)
    }

    fn archive(&mut self) {
        let archive = self.archive_name(self.current);
        if let Err(e) = std::fs::rename(&self.name, &archive) {
            let _ = writeln!(std::io::stderr(), "Could not rename log file '{}' to '{archive}' ({}).", self.name, strerror(&e));
        }
        self.current = (self.current + 1) % self.count;
    }

    fn write(&mut self, text: &[u8]) -> std::io::Result<()> {
        let Some(file) = &mut self.file else { return Ok(()) };
        file.write_all(text)?;
        self.size += text.len();
        if self.count > 0 && self.rotate_size > 0 && self.size >= self.rotate_size { self.rotate(); }
        Ok(())
    }

    fn rotate(&mut self) {
        self.file = None;
        self.archive();
        match std::fs::OpenOptions::new().append(true).create(true).open(&self.name) {
            Ok(file) => { self.file = Some(file); self.size = 0; }
            Err(e) => { let _ = writeln!(std::io::stderr(), "Could not reopen file '{}' during log rotation ({}).", self.name, strerror(&e)); }
        }
    }
}

/// os::strerror: without the number that Rust adds.
fn strerror(e: &std::io::Error) -> String {
    let text = e.to_string();
    text.split(" (os error").next().unwrap_or_default().to_owned()
}

#[cfg(unix)]
fn local_time(seconds: i64) -> libc::tm {
    // SAFETY: both are ours.
    unsafe { let mut tm = std::mem::zeroed(); libc::localtime_r(&seconds, &mut tm); tm }
}

/// os::iso8601_time
#[cfg(unix)]
fn iso8601(millis: i64, utc: bool) -> String {
    let seconds = millis.div_euclid(1000);
    let tm = if utc {
        // SAFETY: both are ours.
        unsafe { let mut tm = std::mem::zeroed(); libc::gmtime_r(&seconds, &mut tm); tm }
    } else { local_time(seconds) };
    let offset = if utc { 0 } else { tm.tm_gmtoff / 60 };
    format!("{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}{}{:02}{:02}", tm.tm_year + 1900, tm.tm_mon + 1, tm.tm_mday, tm.tm_hour, tm.tm_min, tm.tm_sec,
        millis.rem_euclid(1000), if offset < 0 { '-' } else { '+' }, offset.abs() / 60, offset.abs() % 60)
}

/// set_file_name_parameters: when the VM started, for %t.
#[cfg(unix)]
fn start_time() -> String {
    let start = crate::runtime::time::since_epoch().saturating_sub(crate::runtime::time::uptime());
    let tm = local_time(start.as_secs() as i64);
    format!("{:04}-{:02}-{:02}_{:02}-{:02}-{:02}", tm.tm_year + 1900, tm.tm_mon + 1, tm.tm_mday, tm.tm_hour, tm.tm_min, tm.tm_sec)
}

#[cfg(unix)]
fn host_name() -> String {
    let mut name = [0u8; 256];
    // SAFETY: the buffer is ours; its last byte stays 0.
    let result = unsafe { libc::gethostname(name.as_mut_ptr().cast(), name.len() - 1) };
    if result != 0 { return "unknown-host".into(); }
    String::from_utf8_lossy(&name[..name.iter().position(|&b| b == 0).unwrap_or(0)]).into_owned()
}

/// os::current_thread_id
#[cfg(target_os = "linux")]
fn thread_id() -> i64 {
    // SAFETY: no arguments.
    unsafe { libc::gettid() as i64 }
}
#[cfg(all(unix, not(target_os = "linux")))]
fn thread_id() -> i64 {
    // SAFETY: no arguments.
    unsafe { libc::pthread_self() as i64 }
}

// The browser: no zone, no host, no ids of the system's threads.
#[cfg(not(unix))]
fn iso8601(millis: i64, _utc: bool) -> String {
    let (days, millis_of_day) = (millis.div_euclid(86_400_000), millis.rem_euclid(86_400_000));
    // Days since 0000-03-01 in cycles of 400 years.
    let z = days + 719_468;
    let (era, day) = (z.div_euclid(146_097), z.rem_euclid(146_097));
    let year = (day - day / 1460 + day / 36_524 - day / 146_096) / 365;
    let of_year = day - (365 * year + year / 4 - year / 100);
    let month = (5 * of_year + 2) / 153;
    let (d, m) = (of_year - (153 * month + 2) / 5 + 1, if month < 10 { month + 3 } else { month - 9 });
    let seconds = millis_of_day / 1000;
    format!("{:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}.{:03}+0000", year + era * 400 + i64::from(m <= 2), seconds / 3600, seconds / 60 % 60, seconds % 60, millis % 1000)
}
#[cfg(not(unix))]
fn start_time() -> String {
    let start = crate::runtime::time::since_epoch().saturating_sub(crate::runtime::time::uptime());
    iso8601(start.as_millis() as i64, true)[..19].replace(':', "-").replace('T', "_")
}
#[cfg(not(unix))]
fn host_name() -> String { "unknown-host".into() }
#[cfg(not(unix))]
fn thread_id() -> i64 { 0 }
