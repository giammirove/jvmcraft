pub(crate) mod dispatcher;
pub mod ioutil;
pub mod net;
mod pollselectorimpl;

/// IOStatus
pub(crate) const IOS_EOF: i32 = -1;
pub(crate) const IOS_UNAVAILABLE: i32 = -2;
pub(crate) const IOS_INTERRUPTED: i32 = -3;
pub(crate) const IOS_UNSUPPORTED_CASE: i32 = -6;
