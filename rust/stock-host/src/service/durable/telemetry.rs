//! Observability persistence on the runtime's existing single writer
//! (`plan/OPS.md` OPS-15, OPS-17 "observability retention/alert routing").
//!
//! No connection is opened here. `ARCHITECTURE.md` §2-b makes mutable
//! operational state a SQLite WAL single-writer, and `runtime.sqlite` already
//! has exactly one writer — [`DurableExecution`]. Telemetry therefore rides that
//! writer's `write_transaction`, which means a sample and the runtime state it
//! describes commit under the same lease check and the same fencing token, and a
//! fenced process cannot keep writing samples after losing the lease.
//!
//! The SQL itself lives in [`crate::observability::store`], so the same
//! statements a test drives directly are the statements the runtime executes.
//!
//! **Runtime only.** `stock_domain::sqlite::OBSERVABILITY_DDL` is part of
//! `RUNTIME_DDL` and of no other file, so `execution.sqlite` has no
//! `soak_samples` and no `alerts`. An execd caller is refused by name rather
//! than meeting `no such table` at the first write. The execd-side collector is
//! a separate open item (see the slice report), not an accident of this code.

use stock_runtime::alert::AlertRecord;
use stock_runtime::lifecycle::ServiceKind;
use stock_runtime::soak::SoakSample;

use super::DurableExecution;
use crate::observability::store;
use crate::service::{HostError, Result};

// The tick that calls these lives in `local.rs`, which another slice owns; this
// slice may not edit it. `expect` rather than `allow` so the suppression removes
// itself: the moment the wiring lands, the expectation is unfulfilled and the
// build says so instead of leaving a stale directive behind.
#[expect(
    dead_code,
    reason = "OPS-15 sampler tick is wired in local.rs after this slice merges"
)]
impl DurableExecution {
    /// Appends one measurement row inside the writer's own transaction.
    ///
    /// # Errors
    ///
    /// [`HostError::Contract`] when the caller is not the runtime writer;
    /// [`HostError::Domain`] when the lease has moved, when the sample cannot be
    /// serialized, or when `(run_id, sequence)` is already on record — a second
    /// sample under one sequence number is a collector fault and is refused
    /// rather than overwritten.
    pub fn record_sample(&mut self, sample: &SoakSample) -> Result<()> {
        self.runtime_only()?;
        self.writer
            .write_transaction(|tx| store::record_sample(tx, sample))?;
        Ok(())
    }

    /// Every sample of `run_id` at or after `from_ns` wall time, in sequence
    /// order — the order `stock_runtime::soak::SoakReport::reduce` and
    /// `stock_runtime::sla::evaluate` require.
    ///
    /// # Errors
    ///
    /// [`HostError::Contract`] for a non-runtime caller; [`HostError::Domain`]
    /// when a stored row cannot be parsed back into a sample, which is state
    /// corruption reported as such instead of a short window.
    pub fn samples_since(&self, run_id: &str, from_ns: i64) -> Result<Vec<SoakSample>> {
        self.runtime_only()?;
        Ok(self
            .writer
            .read(|conn| store::samples_since(conn, run_id, from_ns))?)
    }

    /// The highest-sequence sample of `run_id`, for resuming a run after a
    /// restart without restarting its sequence.
    ///
    /// # Errors
    ///
    /// As [`DurableExecution::samples_since`].
    pub fn latest_sample(&self, run_id: &str) -> Result<Option<SoakSample>> {
        self.runtime_only()?;
        Ok(self
            .writer
            .read(|conn| store::latest_sample(conn, run_id))?)
    }

    /// Deletes samples older than `before_ns` wall time; reports how many.
    ///
    /// The retention path of `OPS-17`. `UPDATE` is refused by the table's own
    /// trigger, so pruning cannot become rewriting.
    ///
    /// # Errors
    ///
    /// [`HostError::Contract`] for a non-runtime caller; [`HostError::Domain`]
    /// when the lease has moved or SQLite refuses the delete.
    pub fn prune_samples_before(&mut self, before_ns: i64) -> Result<usize> {
        self.runtime_only()?;
        Ok(self
            .writer
            .write_transaction(|tx| store::prune_before(tx, before_ns))?)
    }

    /// Commits one alert row before anything tries to deliver it
    /// (durable-before-notify).
    ///
    /// Repeating a fingerprint advances `count` and `last_seen_ns` on the row
    /// that exists; it never inserts a second row and never replaces the first
    /// sighting. A delivery failure has no path back here, because there is no
    /// delete.
    ///
    /// # Errors
    ///
    /// [`HostError::Contract`] for a non-runtime caller; [`HostError::Domain`]
    /// when the lease has moved, or when the table's trigger refuses a rewrite
    /// that would move `first_seen_ns` or lower `count`.
    pub fn record_alert(&mut self, record: &AlertRecord) -> Result<()> {
        self.runtime_only()?;
        self.writer
            .write_transaction(|tx| store::record_alert(tx, record))?;
        Ok(())
    }

    /// Every alert row, in id order, so a restart resumes the dedup count
    /// instead of starting it over.
    ///
    /// # Errors
    ///
    /// [`HostError::Contract`] for a non-runtime caller; [`HostError::Domain`]
    /// when a stored row is not one the alert kernel will re-admit.
    pub fn alerts(&self) -> Result<Vec<AlertRecord>> {
        self.runtime_only()?;
        Ok(self.writer.read(store::alerts)?)
    }

    fn runtime_only(&self) -> Result<()> {
        if self.kind != ServiceKind::Runtime {
            return Err(HostError::Contract(
                "observability persistence is owned by the runtime writer",
            ));
        }
        Ok(())
    }
}
