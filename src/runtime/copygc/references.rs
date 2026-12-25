//! java.lang.ref.Reference in a collection (HotSpot's ReferenceProcessor, as the Serial
//! collector uses it).
//!
//! While the collector follows references it leaves out the referent of a Reference that
//! nothing else has reached yet, and puts the Reference on a list (`Discovery::discover`).
//! At the end `Discovery::process` goes through the lists: a referent that something has
//! reached by then stays. The others are cleared, or for a finalizer kept once more, and
//! their References go to the pending list, from where the ReferenceHandler takes them.
//!
//! The lists are linked through `Reference.discovered`; the last one refers to itself.

use super::generations::RefSlot;
use crate::class_loader::class_file::{ReferenceFields, ReferenceKind};
use crate::runtime::compressed_oops::NarrowOop;

/// What the collector does for the reference processing.
pub trait Tracer {
    /// Whether the object at the old address has been reached.
    fn is_alive(&self, addr: usize) -> bool;
    /// Reach it, and get its new address.
    fn keep_alive(&mut self, addr: usize) -> usize;
    /// Reach all that the objects reached so far refer to.
    fn evacuate_followers(&mut self);
}

/// When soft references are cleared (ReferencePolicy).
#[derive(Copy, Clone, Debug)]
pub enum SoftReferencePolicy {
    /// AlwaysClearPolicy
    Always,
    /// Those not used for longer than so many milliseconds before `clock`.
    NotUsedFor { max_interval: i64, clock: i64 },
}

impl SoftReferencePolicy {
    /// LRUMaxHeapPolicy::setup. `clock`: SoftReference.clock.
    pub fn lru_max_heap(max_heap: usize, used_at_last_gc: usize, clock: i64) -> Self {
        let free_mb = max_heap.saturating_sub(used_at_last_gc) / (1024 * 1024);
        SoftReferencePolicy::NotUsedFor { max_interval: (free_mb as i64).saturating_mul(crate::runtime::arguments::flags().SoftRefLRUPolicyMSPerMB.into()), clock }
    }
    fn should_clear(self, timestamp: i64) -> bool {
        match self {
            SoftReferencePolicy::Always => true,
            SoftReferencePolicy::NotUsedFor { max_interval, clock } => clock - timestamp > max_interval,
        }
    }
}

/// A Reference at its new address.
#[derive(Copy, Clone)]
struct Reference<'a> { addr: usize, fields: &'a ReferenceFields }

impl Reference<'_> {
    fn slot(self, offset: u32) -> RefSlot { RefSlot::at((self.addr + offset as usize) as *mut NarrowOop) }
    fn referent(self) -> RefSlot { self.slot(self.fields.referent) }
    fn discovered(self) -> RefSlot { self.slot(self.fields.discovered) }
    fn next(self) -> RefSlot { self.slot(self.fields.next) }
}

#[derive(Default)]
struct DiscoveredList { head: usize, fields: Option<ReferenceFields> }

impl DiscoveredList {
    /// Go through the list. `f` says whether a Reference stays in it.
    /// SAFETY: the References are live objects.
    unsafe fn retain(&mut self, mut f: impl FnMut(Reference<'_>) -> bool) {
        let Some(fields) = self.fields else { return };
        let mut at = std::mem::take(&mut self.head);
        let mut last: Option<Reference<'_>> = None;
        while at != 0 {
            let r = Reference { addr: at, fields: &fields };
            // SAFETY: see above.
            unsafe {
                let next = r.discovered().load();
                let is_kept = f(r);
                r.discovered().store(if is_kept { at } else { 0 });
                if is_kept {
                    match last { Some(last) => last.discovered().store(at), None => self.head = at }
                    last = Some(r);
                }
                at = if next == at { 0 } else { next };
            }
        }
    }

    /// DiscoveredListIterator::complete_enqueue: put all before those that are pending.
    /// SAFETY: as `retain`.
    unsafe fn move_to(&mut self, pending: &mut usize) {
        let Some(fields) = self.fields else { return };
        let head = std::mem::take(&mut self.head);
        if head == 0 { return; }
        // SAFETY: see above.
        unsafe {
            let mut last = Reference { addr: head, fields: &fields };
            loop {
                let next = last.discovered().load();
                if next == last.addr { break; }
                last.addr = next;
            }
            // It is in the generation that is collected, so it needs no card mark.
            last.discovered().store(*pending);
        }
        *pending = head;
    }
}

/// The References of one collection whose referents weren't reached when it came by.
pub struct Discovery { policy: SoftReferencePolicy, lists: [DiscoveredList; 4] }

impl Discovery {
    pub fn new(policy: SoftReferencePolicy) -> Self { Discovery { policy, lists: Default::default() } }

    /// ReferenceProcessor::discover_reference and InstanceRefKlass::try_discover, for a
    /// Reference in the generation that is collected. False: its referent and `discovered`
    /// are references like any other.
    ///
    /// SAFETY: `addr` is the new address of a Reference with these fields.
    #[inline]
    pub unsafe fn discover(&mut self, addr: usize, fields: &ReferenceFields, is_alive: impl FnOnce(usize) -> bool) -> bool {
        let r = Reference { addr, fields };
        // SAFETY: see above.
        unsafe {
            let referent = r.referent().load();
            if referent == 0 || is_alive(referent) { return false; }
            match fields.kind {
                // It isn't active any more: the ReferenceHandler or the Finalizer has it.
                ReferenceKind::Final if r.next().load() != 0 => return false,
                ReferenceKind::Soft => {
                    let timestamp = fields.timestamp.expect("a SoftReference has a timestamp");
                    if !self.policy.should_clear(*((addr + timestamp as usize) as *const i64)) { return false; }
                }
                _ => {}
            }
            debug_assert_eq!(r.discovered().load(), 0, "discovered twice");
            let list = &mut self.lists[fields.kind as usize];
            r.discovered().store(if list.head == 0 { addr } else { list.head });
            list.head = addr;
            // The four classes have their fields from Reference and SoftReference: all of a
            // kind have the same.
            list.fields.get_or_insert(*fields);
        }
        true
    }

    /// ReferenceProcessor::process_discovered_references, once all that is strongly
    /// reachable has been reached. `pending` is the head of the pending list.
    ///
    /// SAFETY: all that was discovered is still there.
    pub unsafe fn process(mut self, tracer: &mut impl Tracer, pending: &mut usize) {
        use ReferenceKind::*;
        // SAFETY: see above.
        unsafe {
            // process_soft_weak_final_refs
            for kind in [Soft, Weak, Final] { self.drop_reached(kind, tracer, pending); }
            // process_final_keep_alive
            let finals = &mut self.lists[Final as usize];
            finals.retain(|r| {
                r.referent().store(tracer.keep_alive(r.referent().load()));
                // It is inactive from now on.
                r.next().store(r.addr);
                true
            });
            finals.move_to(pending);
            tracer.evacuate_followers();
            // process_phantom_refs
            self.drop_reached(Phantom, tracer, pending);
        }
    }

    /// process_discovered_list_work: those whose referents were reached after all are no
    /// longer in the list. The others are cleared and pending, except for finalizers.
    unsafe fn drop_reached(&mut self, kind: ReferenceKind, tracer: &mut impl Tracer, pending: &mut usize) {
        let list = &mut self.lists[kind as usize];
        // SAFETY: see `process`.
        unsafe {
            list.retain(|r| {
                let referent = r.referent().load();
                if tracer.is_alive(referent) {
                    r.referent().store(tracer.keep_alive(referent));
                    return false;
                }
                if kind != ReferenceKind::Final { r.referent().store(0); }
                true
            });
            if kind != ReferenceKind::Final { list.move_to(pending); }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Objects of 64 bytes that don't move and don't refer to anything but by a Reference.
    /// Its fields: referent, discovered, next, and a timestamp.
    struct Objects { base: usize, reached: Vec<usize> }

    impl Tracer for Objects {
        fn is_alive(&self, addr: usize) -> bool { self.reached.contains(&addr) }
        fn keep_alive(&mut self, addr: usize) -> usize { self.reached.push(addr); addr }
        fn evacuate_followers(&mut self) {}
    }

    /// Two References: to an object that nothing else refers to, and to one that is reached
    /// after the Reference. The third and the fourth object.
    struct References { objects: Objects, fields: ReferenceFields }

    impl References {
        fn new(kind: ReferenceKind) -> Self {
            let base = crate::runtime::compressed_oops::reserve_heap(4096, crate::os_memory::Access::ReadWrite);
            let fields = ReferenceFields { kind, referent: 16, discovered: 20, next: 24, timestamp: Some(32) };
            let r = References { objects: Objects { base, reached: vec![] }, fields };
            for i in 0..2 { unsafe { r.slot(i, 16).store(r.object(i + 2)); } }
            r
        }
        fn object(&self, i: usize) -> usize { self.objects.base + 64 * i }
        fn slot(&self, i: usize, offset: usize) -> RefSlot { RefSlot::at((self.object(i) + offset) as *mut NarrowOop) }
        fn field(&self, i: usize, offset: usize) -> usize { unsafe { self.slot(i, offset).load() } }
        /// The head of the pending list.
        fn collect(&mut self, policy: SoftReferencePolicy) -> usize {
            let (mut discovery, mut pending) = (Discovery::new(policy), 0);
            for i in 0..2 {
                self.objects.reached.push(self.object(i));
                if !unsafe { discovery.discover(self.object(i), &self.fields, |r| self.objects.is_alive(r)) } {
                    self.objects.reached.push(self.object(i + 2));
                }
            }
            self.objects.reached.push(self.object(3));
            unsafe { discovery.process(&mut self.objects, &mut pending); }
            pending
        }
    }

    #[test]
    fn test_references() {
        for kind in [ReferenceKind::Weak, ReferenceKind::Phantom] {
            let mut r = References::new(kind);
            assert_eq!(r.collect(SoftReferencePolicy::Always), r.object(0));
            assert_eq!((r.field(0, 16), r.field(0, 20)), (0, 0), "cleared, and the last one pending");
            assert_eq!((r.field(1, 16), r.field(1, 20)), (r.object(3), 0));
            assert!(!r.objects.is_alive(r.object(2)));
        }
    }

    #[test]
    fn test_final_reference_keeps_its_referent() {
        let mut r = References::new(ReferenceKind::Final);
        assert_eq!(r.collect(SoftReferencePolicy::Always), r.object(0));
        assert_eq!(r.field(0, 16), r.object(2));
        assert!(r.objects.is_alive(r.object(2)));
        assert_eq!((r.field(0, 24), r.field(1, 24)), (r.object(0), 0), "inactive, and still active");
    }

    #[test]
    fn test_soft_reference_policy() {
        // Used 5000 ms ago; a free MB is worth 1000 ms.
        for (max_heap, is_cleared) in [(6 << 20, false), (5 << 20, false), (4 << 20, true)] {
            let mut r = References::new(ReferenceKind::Soft);
            for i in 0..2 { unsafe { *((r.object(i) + 32) as *mut i64) = 1000; } }
            let pending = r.collect(SoftReferencePolicy::lru_max_heap(max_heap, 0, 6000));
            assert_eq!((pending != 0, r.field(0, 16) == 0), (is_cleared, is_cleared));
            assert_eq!(r.field(1, 16), r.object(3));
        }
    }
}
