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

use super::DurableExecution;
use crate::observability::store;
use crate::service::{HostError, Result};

// Called from the runtime tick in `local.rs` through `HostService` delegations.
impl DurableExecution {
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
