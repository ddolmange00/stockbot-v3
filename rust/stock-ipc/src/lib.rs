//! IN-0052 transport and opt-in local Windows Named Pipe I/O.
//! Pure consumers can disable default features to avoid OS/async dependencies.

#![deny(missing_docs, unsafe_op_in_unsafe_fn)]

/// Pure transport refusal vocabulary.
#[forbid(unsafe_code)]
pub mod error;
#[forbid(unsafe_code)]
mod ipc;

pub use error::IpcError;
pub use ipc::*;

#[cfg(feature = "named-pipe")]
#[forbid(unsafe_code)]
pub mod write;

#[cfg(all(windows, feature = "named-pipe"))]
pub mod windows;
