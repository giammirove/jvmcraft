//! HotSpot's `OopMapCache` (interpreter/oopMapCache.cpp): each class remembers the
//! maps of the places where its interpreted frames last stopped for a collection.

use super::cp_adapter::{analyze_method, ClassFileCp};
use super::interp::OopMapAtBci;
use crate::class_loader::class_file::ClassFile;
use crate::class_loader::methods::MethodInfo;
use parking_lot::Mutex;
use std::sync::Arc;

const SIZE: usize = 32;
const PROBE_DEPTH: usize = 3;

/// Where an interpreted frame stopped. HotSpot's bcp always points at the
/// instruction; the pc of our frames is past it once the instruction began.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum StoppedAt {
    /// At a poll, before the instruction at this pc.
    Before(usize),
    /// In the middle of the instruction that ends at this pc, or has it in its operands.
    Within(usize),
}

#[derive(Debug)]
struct Entry {
    method: *const MethodInfo,
    at: StoppedAt,
    /// None: the place can't be reached, so nothing there is a live reference.
    map: Option<Arc<OopMapAtBci>>,
}

#[derive(Debug)]
pub struct OopMapCache { entries: Mutex<[Option<Entry>; SIZE]> }

// SAFETY: the address of a method is only compared.
unsafe impl Send for OopMapCache {}
unsafe impl Sync for OopMapCache {}

impl OopMapCache {
    pub fn new() -> Self { OopMapCache { entries: Mutex::new([const { None }; SIZE]) } }

    /// The references of a frame of `method`, a method of `class` with code.
    pub fn lookup(&self, class: &ClassFile, method: &MethodInfo, at: StoppedAt) -> Option<Arc<OopMapAtBci>> {
        let code = method.get_code().expect("a frame's method has code");
        let (StoppedAt::Before(pc) | StoppedAt::Within(pc)) = at;
        // hash_value_for
        let hash = pc ^ (code.get_max_locals() as usize) << 2 ^ code.get_code_vec().len() << 4;
        let probes = || (0..PROBE_DEPTH).map(|i| (hash + i) % SIZE);

        let mut entries = self.entries.lock();
        for i in probes() {
            match &entries[i] {
                Some(e) if std::ptr::eq(e.method, method) && e.at == at => return e.map.clone(),
                _ => {}
            }
        }
        let map = compute(class, method, at).map(Arc::new);
        // Without an empty slot, the first one is replaced.
        let slot = probes().find(|&i| entries[i].is_none()).unwrap_or(hash % SIZE);
        entries[slot] = Some(Entry { method, at, map: map.clone() });
        map
    }
}

/// OopMapCache::compute_one_oop_map
fn compute(class: &ClassFile, method: &MethodInfo, at: StoppedAt) -> Option<OopMapAtBci> {
    let analysis = analyze_method(class, method)?;
    let code = method.get_code()?.get_code_vec();
    let bci = match at {
        StoppedAt::Before(pc) => pc,
        StoppedAt::Within(pc) => analysis.executing_bci(code, pc),
    };
    analysis.oop_map_at(code, bci, &ClassFileCp { class })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::oopmap::bytecodes::instruction_starts;

    /// More places than the cache holds, twice, so that entries are found and replaced.
    #[test]
    fn a_remembered_map_is_the_computed_one() {
        let class = ClassFile::parse("tests/classes/TestGcConcurrency.class".to_string()).expect("the class");
        let cache = OopMapCache::new();
        let mut places = 0;
        for method in class.get_methods().iter().filter(|m| m.get_code().is_some()) {
            for pc in instruction_starts(method.get_code().unwrap().get_code_vec()) {
                for at in [StoppedAt::Before(pc), StoppedAt::Within(pc + 1), StoppedAt::Before(pc)] {
                    assert_eq!(cache.lookup(&class, method, at).as_deref(), compute(&class, method, at).as_ref(), "{} {at:?}", method.get_name());
                }
                places += 1;
            }
        }
        assert!(places > SIZE);
    }
}
