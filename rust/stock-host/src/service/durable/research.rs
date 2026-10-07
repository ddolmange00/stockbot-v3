//! Research evidence on the runtime writer's own connection (`STRATEGY.md` §11
//! trial registry, `IN-0098` reproducibility capsule).
//!
//! [`crate::research`] owns the composition — kernel projection into rows, then
//! the append-only storage functions. This only lends it the writer
//! `runtime.sqlite` already has, so a registration commits under the same lease
//! check and fencing token as the runtime's trading state and a fenced process
//! cannot register anything. Execd's file has no research tables and is refused
//! by name.
//!
//! That writer is also the trading writer, so what the stored rows would refuse
//! — a hash already naming another specification (or the same one under
//! another instant), a capsule whose trial was never registered, another
//! capsule for the same trial and mode — is judged by a read before the write
//! and returned as [`HostError::Contract`]: a refused registration writes
//! nothing and is no reason to fence the writer. Only a failure of the write
//! itself is.

use stock_domain::sqlite::research::{self as rows, AttemptRow, Recorded, TrialRow};
use stock_runtime::lake_pins;
use stock_runtime::lifecycle::ServiceKind;
use stock_runtime::{ReproCapsule, TrialSpec};

use super::DurableExecution;
use crate::research::{self as store, ResearchError};
use crate::service::{HostError, Result};

impl DurableExecution {
    /// [`store::record_trial`] on the runtime writer.
    pub fn record_trial(&mut self, spec: &TrialSpec, recorded_at_ns: i64) -> Result<Recorded> {
        self.research_writer()?;
        let row = lake_pins::trial_row(spec, recorded_at_ns)
            .map_err(|error| research_error(error.into()))?;
        let stored = self
            .writer
            .read(|conn| rows::trial(conn, &row.trial_spec_hash))?;
        if stored.is_some_and(|stored| stored != normalized(&row)) {
            return Err(HostError::Contract(
                "this hash already records a different specification",
            ));
        }
        store::record_trial(&mut self.writer, spec, recorded_at_ns).map_err(research_error)
    }

    /// [`store::record_capsule`] on the runtime writer.
    pub fn record_capsule(
        &mut self,
        capsule: &ReproCapsule,
        recorded_at_ns: i64,
    ) -> Result<Recorded> {
        self.research_writer()?;
        let row = lake_pins::capsule_row(capsule, recorded_at_ns)
            .map_err(|error| research_error(error.into()))?;
        let (trial, stored) = self.writer.read(|conn| {
            Ok((
                rows::trial(conn, &row.trial_spec_hash)?,
                rows::capsule(conn, &row.trial_spec_hash, &row.replay_mode)?,
            ))
        })?;
        let Some(trial) = trial else {
            return Err(HostError::Contract(
                "a capsule needs its trial registered first",
            ));
        };
        let spec: TrialSpec = serde_json::from_str(&trial.spec_json)
            .map_err(|_| HostError::Contract("the capsule's registered trial no longer parses"))?;
        if !lake_pins::capsule_rng_pairs(&spec, capsule) {
            return Err(HostError::Contract(
                "the capsule's randomness axes do not pair with its trial",
            ));
        }
        if stored.is_some_and(|stored| stored != row) {
            return Err(HostError::Contract(
                "this trial and replay mode already record a different capsule",
            ));
        }
        store::record_capsule(&mut self.writer, capsule, recorded_at_ns).map_err(research_error)
    }

    /// [`store::record_attempt`] on the runtime writer. What the table would
    /// refuse — an unregistered trial, an outcome without its earlier start, a
    /// success without its capsule, a second outcome — is read first and
    /// returned as [`HostError::Contract`], never a reason to fence the writer.
    pub fn record_attempt(&mut self, row: &AttemptRow) -> Result<Recorded> {
        self.research_writer()?;
        let (registered, start, slot, capsule) = self.writer.read(|conn| {
            let attempts = rows::attempts(conn, &row.trial_spec_hash)?;
            let mine = |seq: u8| {
                attempts
                    .iter()
                    .find(|a| a.attempt_id == row.attempt_id && a.seq == seq)
                    .cloned()
            };
            let capsule = match &row.replay_mode {
                Some(mode) => rows::capsule(conn, &row.trial_spec_hash, mode)?.is_some(),
                None => false,
            };
            Ok((
                rows::trial(conn, &row.trial_spec_hash)?.is_some(),
                mine(0),
                mine(row.seq),
                capsule,
            ))
        })?;
        if !registered {
            return Err(HostError::Contract(
                "a research attempt needs its trial registered first",
            ));
        }
        if let Some(slot) = slot {
            return if slot == *row {
                Ok(Recorded::AlreadyRecorded)
            } else {
                Err(HostError::Contract(
                    "this research attempt already records a different row in this slot",
                ))
            };
        }
        if row.seq == 1 && start.is_none_or(|start| start.at_ns > row.at_ns) {
            return Err(HostError::Contract(
                "a research outcome needs its own earlier RUNNING start",
            ));
        }
        if row.status == "SUCCEEDED" && !capsule {
            return Err(HostError::Contract(
                "a SUCCEEDED research attempt names a capsule that is not recorded",
            ));
        }
        store::record_attempt(&mut self.writer, row).map_err(research_error)
    }

    fn research_writer(&self) -> Result<()> {
        if self.kind != ServiceKind::Runtime {
            return Err(HostError::Contract(
                "research evidence is owned by the runtime writer",
            ));
        }
        Ok(())
    }
}

/// A trial row as `research::trial` reads one back — pins in
/// `(generation_id, dataset)` order, the order the storage layer compares a
/// re-registration in.
fn normalized(row: &TrialRow) -> TrialRow {
    let mut row = row.clone();
    row.pins.sort_by(|left, right| {
        left.generation_id
            .cmp(&right.generation_id)
            .then_with(|| left.dataset.cmp(&right.dataset))
    });
    row
}

/// A projection refusal happened before any write and leaves the writer alone;
/// a storage failure happened inside the writer's transaction (the lease moved,
/// the file failed, or a row the checks above let through was refused) and is
/// a durable-layer failure like any other.
fn research_error(error: ResearchError) -> HostError {
    match error {
        ResearchError::Storage(error) => HostError::Domain(error),
        ResearchError::Projection(error) => HostError::Composition(error.to_string()),
        ResearchError::ForeignWriter(_) => {
            HostError::Contract("research evidence is owned by the runtime writer")
        }
    }
}
