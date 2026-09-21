//! `stock-runtime` — runtime kernel library (S8 D ④, ladder 40).
//!
//! The pure half of `stock-runtime.exe`: the engine event envelope
//! (`plan/impl/IMP-40-LIFECYCLE.md` §2), the bounded priority queues with their
//! overload policy (§3, `plan/OPS.md` OPS-15 bounded backpressure IN-0014 P0-4),
//! the deterministic scheduling order (IN-0021) and the resource-pressure
//! ladder (IN-0042). No I/O, no clock, no async runtime here; the executable
//! that owns tokio, SQLite and IPC composes these types in a later slice.
//!
//! Vocabulary is not redeclared: `Pit4`, `OrderingKey`, `RevisionId`-like ids
//! and `Quality` come from `stock-domain`. Domain payloads (`stock-position`,
//! `stock-execution`) are not imported — the envelope carries an opaque
//! payload kind so this crate stays at the bottom of the runtime stack.
//!
//! Module map:
//! - [`event`]    — `EngineEvent` envelope, `EngineEventKind`, `EventPayloadKind`
//! - [`queue`]    — `BoundedQueue`, `PriorityClass` P0..P5, overload policy, coalesce
//! - [`schedule`] — deterministic drain order across classes, starvation budget
//! - [`pressure`] — NORMAL → PRESSURE → CRITICAL ladder and what each level permits
//! - [`error`]    — the one refusal type for malformed configuration and envelopes
//!
//! Queue admission failures are not in [`error`]: they carry the refused
//! envelope with them ([`queue::Overload`]), because the one thing this crate
//! must never do is lose a P0/P1/P2 event.

#![forbid(unsafe_code)]
#![deny(missing_docs)]

pub mod error;
pub mod event;
pub mod pressure;
pub mod queue;
pub mod schedule;
