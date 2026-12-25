use thiserror::Error;

use crate::utils::ju4;

/// A pending Java exception — always a heap-allocated Throwable.
/// This is the only exception type that enters the exception handler lookup.
/// Matches HotSpot's THREAD->pending_exception() model.
#[derive(Debug, Clone, Copy)]
pub struct PendingException(pub ju4);

impl std::fmt::Display for PendingException {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "PendingException(ref={})", self.0)
    }
}

impl std::error::Error for PendingException {}

#[derive(Error, Debug)]
pub enum InternalError {
  #[error["Current Frame not found"]]
  FrameNotFound,

  #[error["GeneralError ({0})"]]
  General(String),

  #[error["NativeNotImplement {0} {1} {2}"]]
  NativeNotImplemented(String, String, String),

  #[error["CodeNotFound ({0} {1} {2})"]]
  CodeNotFound(String, String, String),
}

/// An exception of Java that isn't made yet, from code that can't: the name of its class with `/`.
#[derive(Debug)]
pub struct JavaError { pub class: &'static str, pub message: String }

impl std::fmt::Display for JavaError {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { write!(f, "{}: {}", self.class, self.message) }
}
impl std::error::Error for JavaError {}
