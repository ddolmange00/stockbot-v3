//! Ports of the legacy daily pattern detectors
//! (`stockbot/strategies/signals/specialists/*.py`), each returning the facts
//! its adapter (`specialists/adapters/*.py`) reads. Defaults only — the legacy
//! params dataclasses are never overridden on the scan path.
//!
//! Two lints are allowed on purpose: a negated float comparison
//! (`!(x > y)`) is the legacy's `not x > y`, which differs from `x <= y` on a
//! NaN — written so that the port keeps the legacy's answer on every input;
//! and index loops mirror the legacy's `for i in range(...)` over parallel
//! sequences one for one.
#![allow(clippy::neg_cmp_op_on_partial_ord, clippy::needless_range_loop)]

pub mod bases;
pub mod bases_v2;
pub mod daily;
pub mod flags;
pub mod lines;
pub mod reversals;
