//! The names of the VM (HotSpot SymbolTable): there is only one of each, so
//! interned names are equal when their addresses are.

use std::sync::{Arc, LazyLock};

use dashmap::DashSet;
use fxhash::FxBuildHasher;

static TABLE: LazyLock<DashSet<Arc<str>, FxBuildHasher>> =
  LazyLock::new(|| DashSet::with_capacity_and_hasher(32768, FxBuildHasher::default()));

pub(crate) fn intern(name: &str) -> Arc<str> {
  loop {
    if let Some(symbol) = TABLE.get(name) {
      return symbol.clone();
    }
    // Another thread may be first.
    let new: Arc<str> = Arc::from(name);
    if TABLE.insert(new.clone()) {
      return new;
    }
  }
}
