use fxhash::FxHashMap as HashMap;
use std::sync::Mutex;

use color_eyre::eyre::{eyre, OptionExt, Result};
use log::debug;

/// Off-heap allocation registry for `Unsafe.allocateMemory`/`freeMemory` and
/// friends. Lives in `SharedJVM` and is reached through the raw-`&mut` `vm!`
/// macro, so it is touched CONCURRENTLY by every worker thread — a plain
/// `HashMap` here races (a concurrent `insert` mid-resize corrupts the bucket
/// pointer → `free()` on garbage → "pointer being freed was not allocated"
/// SIGABRT). It carries no cross-field invariant, so an internal `Mutex` is the
/// correct, minimal fix (matching how the other shared tables — monitor_table,
/// thread_registry — are each internally synchronized rather than relying on the
/// unsynchronized `vm!` path).
#[derive(Debug)]
pub struct NativeMemory {
  allocations: Mutex<HashMap<u64, u64>>,
}

impl NativeMemory {
  pub fn new() -> Self {
    NativeMemory {
      allocations: Mutex::new(Default::default()),
    }
  }

  fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<u64, u64>> {
    // Poison-tolerant: the payload is a plain address→size map with no invariant
    // to corrupt, so recovering after another thread panicked is safe and avoids
    // a poison cascade.
    self.allocations.lock().unwrap_or_else(|e| e.into_inner())
  }

  // must be freed
  pub fn alloc(&self, size: u64) -> Result<u64> {
    let ptr = unsafe { libc::malloc(size as usize) as *mut u8 };

    if ptr.is_null() {
      return Err(eyre!("OutOfMemoryError"));
    }

    let addr = ptr as u64;

    debug!("{} {}", addr, size);

    self.lock().insert(addr, size);

    Ok(addr)
  }

  pub fn register(&self, addr: u64, size: u64) {
    self.lock().insert(addr, size);
  }

  pub(crate) fn is_valid(&self, addr: u64) -> bool {
    for (k, v) in self.lock().iter() {
      if addr >= *k && addr < *k + *v {
        return true;
      }
    }
    log::warn!("nativememory: invalid address 0x{:x} ({}) — returning false", addr, addr);
    false
  }

  pub(crate) fn _get(&self, addr: u64) -> Result<u64> {
    self
      .lock()
      .get(&addr)
      .copied()
      .ok_or_eyre(eyre!("off-heap not found"))
  }

  pub(crate) fn read_string(&self, addr: u64) -> Result<String> {
    let mut bytes = vec![];

    let mut offset = 0;

    let addr = addr as *const u8;

    loop {
      let b = unsafe { *(addr.wrapping_add(offset)) };

      if b == 0 {
        break;
      }

      bytes.push(b);

      offset += 1;
    }

    Ok(String::from_utf8(bytes)?)
  }
}
