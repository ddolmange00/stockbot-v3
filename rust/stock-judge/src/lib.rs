//! `stock-judge` — the judgment layer: decisions as **tables**, one interpreter
//! (`docs/research/2026-10-14-judgment-layer-design.md`, de 2026-10-14; contract
//! `plan/impl/STAGE-BOUNDARIES.md`).
//!
//! A machine (`zone.resist`, `pm`, `exit` …) is a state enum and one table. A row is
//! `state × event × condition → next state + actions + reason code`. Rows are ordered, and
//! for each subject the first true row decides. A condition is a boolean expression over
//! **predicate names** in the package guard language (`stock_strategy::eval`): every
//! comparison lives once, in the [`catalogue::Catalogue`]'s predicate definitions, and every
//! number lives in a parameter, never in a row.
//!
//! # One tick
//!
//! ```text
//! MatrixInput — one column per feature, parameter and judgment-state value (and per directly
//!               supplied predicate), with the producers' causes of undecidable cells
//!   → AtomMatrix::build: every predicate a table reads, evaluated over all subjects at once
//!     (the guard language's column width), then its U meaning applied — skip and skip+note
//!     read U as false (skip+note keeps the cause), hold leaves it undecidable
//!   → decide_batch: each row's condition over the atom columns; per subject the first true
//!     row of the chain — or UNJUDGED at the first undecidable row — and, apart from the
//!     chain, every independent (protective) row that is true
//!   → Decisions { chain: Decided(Decision) | Unjudged, independent: [Decision] }
//! ```
//!
//! A lot's machines are then composed ([`compose`]): one sell by the compose order (protective
//! triggers first), the highest raise, at most one add after it, the scenario revisions derived
//! from the zone transitions.
//!
//! A lot's machine states and memory ([`migrate::JudgeMemory`]) come, once, from its old
//! management sidecar ([`migrate::from_manage_memory`], preservation map §L) and round-trip
//! back ([`migrate::to_manage_memory`]) for the install rehearsal.
//!
//! # What is not here
//!
//! No I/O, no clock, no import of stock-host or stock-stream (STAGE-BOUNDARIES §1). The
//! effector that turns a lot's plan into reducer events, tape links and records is the host's.
#![forbid(unsafe_code)]
#![deny(missing_docs)]

pub mod action;
pub mod catalogue;
pub mod columns;
pub mod compose;
pub mod decide;
pub mod error;
pub mod machines;
pub mod matrix;
pub mod migrate;
pub mod property;
mod reasons;
pub mod table;
pub mod tableset;

pub use action::{Action, Verb};
pub use catalogue::{Catalogue, CatalogueBuilder, CodeCatalogue, NameKind, UnknownMeaning};
pub use columns::{Cell, MatrixInputBuilder};
pub use compose::{
    ComposeOrder, Decided, LotPlan, MachineDecisions, PlannedAdd, PlannedRaise, PlannedSell,
    RaiseContext, RevisionKind, RowRef, Settled, check_sets, compose_add, machine_states, settle,
};
pub use decide::{
    AtomTruth, Decision, Decisions, Explanation, Outcome, Subject, Waiting, decide_batch, waiting,
};
pub use error::JudgeError;
pub use matrix::{AtomMatrix, MatrixInput};
pub use property::{Finding, Severity};
pub use table::{Machine, Row, Table, TableHash};
pub use tableset::TableSet;
