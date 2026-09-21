//! Two different things are called a registry here, so the split is named once:
//!
//! * [`capability`], [`inputs`] and [`policy`] are **compiler-side symbol
//!   tables** — what a package is allowed to name. They are pure inputs to
//!   [`crate::compile`] and carried in [`crate::ir::CompileContext`].
//! * [`store`] is the **deployment ledger** — which compiled packages exist and
//!   which revision the runtime is running. It is the only module in this crate
//!   that touches a database.
//!
//! Provider binding belongs to S8 E.

pub mod capability;
pub mod inputs;
pub mod policy;
pub mod store;
