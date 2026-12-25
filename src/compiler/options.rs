//! What the compilers make of the command line's flags.

use super::CompLevel;
use crate::class_loader::methods::MethodInfo;
use crate::runtime::arguments::{self, Mode};
use std::sync::OnceLock;

pub(crate) struct Options {
    /// -Xcomp: compile a method when it is first called.
    pub(crate) comp: bool,
    /// -XX:-BackgroundCompilation: wait for a method to be compiled.
    pub(crate) batch: bool,
    pub(crate) backedge_threshold: u32,
    /// CompileThresholdScaling
    pub(crate) threshold_scaling: f64,
    pub(crate) stop_at_level: CompLevel,
    pub(crate) tiered: bool,
    #[cfg_attr(target_family = "wasm", allow(dead_code))]
    pub(crate) reserved_code_cache_size: usize,
    pub(crate) inline: bool,
    pub(crate) optimize: bool,
    /// The interval, if they are to.
    pub(crate) deoptimize_a_lot: Option<u32>,
    pub(crate) trace_deoptimization: bool,
    only: Vec<MethodPattern>,
    exclude: Vec<MethodPattern>,
    dont_inline: Vec<MethodPattern>,
    pub(crate) print: bool,
    pub(crate) print_inlining: bool,
    pub(crate) print_eliminate_allocations: bool,
    #[cfg_attr(target_family = "wasm", allow(dead_code))]
    pub(crate) print_lir: bool,
    #[cfg_attr(target_family = "wasm", allow(dead_code))]
    pub(crate) print_assembly: bool,
    #[cfg_attr(target_family = "wasm", allow(dead_code))]
    pub(crate) perf_map: bool,
}

/// CompilerConfig::is_interpreter_only is the opposite.
pub(crate) fn is_enabled() -> bool {
    let flags = arguments::flags();
    flags.UseCompiler && !(flags.TieredCompilation && flags.TieredStopAtLevel == 0)
}

impl Options {
    pub(crate) fn get() -> &'static Options {
        static OPTIONS: OnceLock<Options> = OnceLock::new();
        OPTIONS.get_or_init(|| {
            let flags = arguments::flags();
            let mut only: Vec<_> = flags.CompileOnly.iter().flat_map(|list| list.split([',', ' ', '\n'])).map(MethodPattern::new).collect();
            let (mut exclude, mut dont_inline) = (vec![], vec![]);
            for command in &flags.CompileCommand {
                match command.split_once([',', ' ']) {
                    Some(("exclude", method)) => exclude.push(MethodPattern::new(method)),
                    Some(("dontinline", method)) => dont_inline.push(MethodPattern::new(method)),
                    Some(("compileonly", method)) => only.push(MethodPattern::new(method)),
                    _ => {}
                }
            }
            Options {
                comp: arguments::arguments().mode == Mode::Compiled,
                batch: !flags.BackgroundCompilation,
                backedge_threshold: flags.Tier3BackEdgeThreshold,
                threshold_scaling: flags.CompileThresholdScaling,
                stop_at_level: match flags.TieredStopAtLevel {
                    _ if !flags.TieredCompilation => CompLevel::FullOptimization,
                    0 => CompLevel::None,
                    1 => CompLevel::Simple,
                    2 => CompLevel::LimitedProfile,
                    3 => CompLevel::FullProfile,
                    _ => CompLevel::FullOptimization,
                },
                tiered: flags.TieredCompilation,
                // CompilerConfig::set_compilation_policy_flags: tiered compiles a lot more.
                reserved_code_cache_size: flags.ReservedCodeCacheSize
                    .unwrap_or(if flags.TieredCompilation && flags.TieredStopAtLevel == 4 { 240 << 20 } else { 48 << 20 })
                    .next_multiple_of(4096),
                inline: flags.Inline,
                optimize: flags.UseC1Optimizations,
                deoptimize_a_lot: flags.DeoptimizeALot.then_some(flags.DeoptimizeALotInterval.max(1)),
                trace_deoptimization: flags.TraceDeoptimization,
                only,
                exclude,
                dont_inline,
                print: flags.PrintCompilation,
                print_inlining: flags.PrintInlining,
                print_eliminate_allocations: flags.PrintEliminateAllocations,
                print_lir: flags.PrintLIR,
                print_assembly: flags.PrintAssembly,
                perf_map: flags.DumpPerfMapAtExit,
            }
        })
    }

    /// ciMethod::dont_inline and CompilerOracle::should_not_inline
    pub(crate) fn forbids_inlining(&self, class: &str, method: &MethodInfo) -> bool {
        method.is_dont_inline() || self.dont_inline.iter().any(|p| p.matches(class, method.get_name()))
    }

    /// CompilerOracle::should_exclude
    pub(crate) fn excludes(&self, class: &str, method: &str) -> bool {
        let matches = |patterns: &[MethodPattern]| patterns.iter().any(|p| p.matches(class, method));
        (!self.only.is_empty() && !matches(&self.only)) || matches(&self.exclude)
    }
}

/// MethodMatcher: `package/Class.method` or `package.Class::method`, where `*` can be at the
/// start and the end of each; or a class, for all its methods.
struct MethodPattern { class: String, method: String }

impl MethodPattern {
    fn new(text: &str) -> Self {
        let (class, method) = match text.split_once("::") {
            Some(parts) => parts,
            // Without a '/' the last part of a.b.C can't be told from a method: as HotSpot, it is one.
            None => text.rsplit_once('.').unwrap_or((text, "*")),
        };
        MethodPattern { class: class.replace('.', "/"), method: method.to_owned() }
    }

    fn matches(&self, class: &str, method: &str) -> bool {
        let is_like = |pattern: &str, name: &str| {
            let (any_start, middle) = pattern.strip_prefix('*').map_or((false, pattern), |rest| (true, rest));
            let (any_end, middle) = middle.strip_suffix('*').map_or((false, middle), |rest| (true, rest));
            match (any_start, any_end) {
                (false, false) => name == middle,
                (true, false) => name.ends_with(middle),
                (false, true) => name.starts_with(middle),
                (true, true) => name.contains(middle),
            }
        };
        is_like(&self.class, class) && is_like(&self.method, method)
    }
}
