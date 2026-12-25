//! VM_Version (vm_version_x86.cpp): what processor this is.

use std::arch::is_x86_feature_detected;
use std::arch::x86_64::{CpuidResult, __cpuid_count, __get_cpuid_max};

/// Where cpuid has a feature: leaf, subleaf, register, bit.
type Place = (u32, u32, Register, u32);
#[derive(Copy, Clone)]
enum Register { A, B, C, D }
use Register::*;

const EXTENDED: u32 = 0x8000_0000;

/// CPU_FEATURE_FLAGS, in its order; without tscinv, AVX10 and APX, which this VM knows nothing of.
const FEATURES: [(&str, Place); 61] = [
  ("cx8", (1, 0, D, 8)), ("cmov", (1, 0, D, 15)), ("fxsr", (1, 0, D, 24)), ("ht", (1, 0, D, 28)), ("mmx", (1, 0, D, 23)),
  ("3dnowpref", (EXTENDED + 1, 0, C, 8)), ("sse", (1, 0, D, 25)), ("sse2", (1, 0, D, 26)), ("sse3", (1, 0, C, 0)), ("ssse3", (1, 0, C, 9)),
  ("sse4a", (EXTENDED + 1, 0, C, 6)), ("sse4.1", (1, 0, C, 19)), ("sse4.2", (1, 0, C, 20)), ("popcnt", (1, 0, C, 23)),
  ("lzcnt", (EXTENDED + 1, 0, C, 5)), ("tsc", (1, 0, D, 4)), ("tscinvbit", (EXTENDED + 7, 0, D, 8)), ("avx", (1, 0, C, 28)), ("avx2", (7, 0, B, 5)),
  ("aes", (1, 0, C, 25)), ("erms", (7, 0, B, 9)), ("clmul", (1, 0, C, 1)), ("bmi1", (7, 0, B, 3)), ("bmi2", (7, 0, B, 8)), ("rtm", (7, 0, B, 11)),
  ("adx", (7, 0, B, 19)), ("avx512f", (7, 0, B, 16)), ("avx512dq", (7, 0, B, 17)), ("avx512pf", (7, 0, B, 26)), ("avx512er", (7, 0, B, 27)),
  ("avx512cd", (7, 0, B, 28)), ("avx512bw", (7, 0, B, 30)), ("avx512vl", (7, 0, B, 31)), ("sha", (7, 0, B, 29)), ("fma", (1, 0, C, 12)),
  // Of every processor with AVX that is supported.
  ("vzeroupper", (1, 0, C, 28)),
  ("avx512_vpopcntdq", (7, 0, C, 14)), ("avx512_vpclmulqdq", (7, 0, C, 10)), ("avx512_vaes", (7, 0, C, 9)), ("avx512_vnni", (7, 0, C, 11)),
  ("clflush", (1, 0, D, 19)), ("clflushopt", (7, 0, B, 23)), ("clwb", (7, 0, B, 24)), ("avx512_vbmi2", (7, 0, C, 6)), ("avx512_vbmi", (7, 0, C, 1)),
  ("hv", (1, 0, C, 31)), ("serialize", (7, 0, D, 14)), ("rdtscp", (EXTENDED + 1, 0, D, 27)), ("rdpid", (7, 0, C, 22)), ("fsrm", (7, 0, D, 4)),
  ("gfni", (7, 0, C, 8)), ("avx512_bitalg", (7, 0, C, 12)), ("f16c", (1, 0, C, 29)), ("pku", (7, 0, C, 3)), ("ospke", (7, 0, C, 4)),
  ("cet_ibt", (7, 0, D, 20)), ("cet_ss", (7, 0, C, 7)), ("avx512_ifma", (7, 0, B, 21)), ("avx_ifma", (7, 1, A, 23)),
  ("sha512", (7, 1, A, 0)), ("avx512_fp16", (7, 0, D, 23)),
];

fn cpuid(leaf: u32, subleaf: u32) -> CpuidResult {
  // SAFETY: every x86-64 processor has the instruction.
  unsafe {
    if leaf > __get_cpuid_max(leaf & EXTENDED).0 { return CpuidResult { eax: 0, ebx: 0, ecx: 0, edx: 0 }; }
    __cpuid_count(leaf, subleaf)
  }
}

fn has((leaf, subleaf, register, bit): Place) -> bool {
  let CpuidResult { eax, ebx, ecx, edx } = cpuid(leaf, subleaf);
  let value = match register { A => eax, B => ebx, C => ecx, D => edx };
  value >> bit & 1 != 0
}

/// Cores of the processor and threads of a core.
fn topology() -> (u32, u32) {
  // The topology leaf counts the threads of a core, then those of the processor.
  let (threads, all) = (cpuid(0xb, 0).ebx & 0xffff, cpuid(0xb, 1).ebx & 0xffff);
  if threads > 0 && all > 0 { return (all / threads, threads); }
  ((cpuid(EXTENDED + 8, 0).ecx & 0xff) + 1, 1)
}

/// VM_Version::cpu_info_string
pub(crate) fn cpu_info() -> String {
  let (cores, threads) = topology();
  let signature = cpuid(1, 0).eax;
  let part = |low: u32, bits: u32| signature >> low & ((1 << bits) - 1);
  let family = part(8, 4) + if part(8, 4) == 0xf { part(20, 8) } else { 0 };
  let model = part(4, 4) | part(16, 4) << 4;
  // os::cpu_microcode_revision
  let microcode = std::fs::read_to_string("/proc/cpuinfo").unwrap_or_default().lines()
    .find_map(|line| u32::from_str_radix(line.strip_prefix("microcode")?.split_once("0x")?.1.trim(), 16).ok()).unwrap_or(0);
  let mut text = format!("({cores} cores per cpu, {threads} threads per core) family {family} model {model} stepping {} microcode 0x{microcode:x}", part(0, 4));
  for (name, place) in FEATURES {
    let is_usable = match name {
      "ht" => threads > 1,
      // The system has to save its registers, too.
      "avx" | "avx2" | "fma" | "f16c" | "vzeroupper" | "avx_ifma" => is_x86_feature_detected!("avx"),
      _ if name.starts_with("avx512") => is_x86_feature_detected!("avx512f"),
      _ => true,
    };
    if is_usable && has(place) { text.push_str(", "); text.push_str(name); }
  }
  text
}
