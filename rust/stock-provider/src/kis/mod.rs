//! KIS realtime wire decoding.
//!
//! Only the physical shape lives here: split the line, check the contract,
//! lift the fields this engine actually consumes into typed values and keep
//! every remaining column verbatim. Session management, subscription and
//! reconnect backoff are S8 E-4.

pub mod fields;
pub mod frame;
pub mod symbols;
