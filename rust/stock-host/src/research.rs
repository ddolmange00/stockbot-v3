//! Durable registration of research evidence on the runtime's fenced writer
//! (`STRATEGY.md` §11 trial registry, `IN-0098` reproducibility capsule).
//!
//! `STRATEGY.md` §11 is the reason this composition exists: *불변 trial
//! registry(append-only, 해시 키)에 등록되지 않은 실행은 존재하지 않는 것으로
//! 본다*. The kernel owns the value (`stock_runtime::trial::TrialSpec`,
//! `stock_runtime::replay::ReproCapsule`), the kernel owns the projection into
//! rows (`stock_runtime::lake_pins::{trial_row, capsule_row}`), and the storage
//! layer owns the append-only tables
//! (`stock_domain::sqlite::research::{record_trial, record_capsule}`). Nothing
//! composed the three, so the generation-8 tables a lake GC reads its pins from
//! stayed empty no matter what a runtime did. This module is that composition,
//! and it is here rather than in `stock-runtime` because writing to SQLite is a
//! process concern: the kernel crate has no I/O.
//!
//! The write goes through the same [`WriterConnection`] the host's durable
//! execution holds, so it is inside `BEGIN IMMEDIATE` and fenced by the writer
//! lease — a superseded writer gets [`DomainError::LeaseLost`] and persists
//! nothing. Only `runtime.sqlite` carries the research tables, so a writer of
//! another role is refused rather than given a table it does not own.

use stock_domain::error::DomainError;
use stock_domain::sqlite::research::{self, Recorded};
use stock_domain::sqlite::{WriterConnection, WriterId};
use stock_runtime::lake_pins::{self, LakePinsError};
use stock_runtime::{ReproCapsule, TrialSpec};

/// Why a registration did not happen. Each variant is a refusal to record, and
/// none of them is a reason to run lake GC on a partially recorded registry.
#[derive(Debug, thiserror::Error)]
pub enum ResearchError {
    /// The connection owns a database that has no research tables.
    #[error("research evidence lives in runtime.sqlite, not the {0} database")]
    ForeignWriter(&'static str),
    /// The value could not be projected into rows — an unmapped legacy
    /// generation id, or a `recorded_at_ns` that is not a unix instant.
    #[error(transparent)]
    Projection(#[from] LakePinsError),
    /// The storage layer refused the row, or the lease moved.
    #[error(transparent)]
    Storage(#[from] DomainError),
}

/// Registers one trial and the lake generations it read.
///
/// Idempotent by `TrialSpecHash`: re-registering the identical specification is
/// [`Recorded::AlreadyRecorded`] and adds no row, because §11 counts registered
/// specifications and a retry is not a second experiment.
///
/// # Errors
///
/// [`ResearchError::ForeignWriter`] when the connection does not own
/// `runtime.sqlite`; [`ResearchError::Projection`] when the spec names a
/// generation id this build cannot decode; [`ResearchError::Storage`] when the
/// lease moved or the hash already names a different specification.
pub fn record_trial(
    writer: &mut WriterConnection,
    spec: &TrialSpec,
    recorded_at_ns: i64,
) -> Result<Recorded, ResearchError> {
    runtime_writer(writer)?;
    let row = lake_pins::trial_row(spec, recorded_at_ns)?;
    Ok(writer.write_transaction(|tx| research::record_trial(tx, &row))?)
}

/// Stores one reproducibility capsule against its already registered trial.
///
/// Idempotent by `(trial_spec_hash, replay_mode)`. A capsule whose trial is not
/// registered is refused by the foreign key: a capsule without its
/// specification pins generations nobody can account for.
///
/// # Errors
///
/// [`ResearchError::ForeignWriter`] when the connection does not own
/// `runtime.sqlite`; [`ResearchError::Projection`] when `recorded_at_ns` is not
/// a unix instant; [`ResearchError::Storage`] when the lease moved, the trial is
/// unregistered, or the same trial and mode already record a different capsule.
pub fn record_capsule(
    writer: &mut WriterConnection,
    capsule: &ReproCapsule,
    recorded_at_ns: i64,
) -> Result<Recorded, ResearchError> {
    runtime_writer(writer)?;
    let row = lake_pins::capsule_row(capsule, recorded_at_ns)?;
    Ok(writer.write_transaction(|tx| research::record_capsule(tx, &row))?)
}

/// Records one research attempt row (runtime generation 18, `plan/MEA.md`
/// MEA-15 §1): the `RUNNING` start before the run, or its single outcome.
/// Idempotent for the identical row.
///
/// # Errors
///
/// [`ResearchError::ForeignWriter`] when the connection does not own
/// `runtime.sqlite`; [`ResearchError::Storage`] when the lease moved, the row
/// is malformed, the trial is unregistered, the outcome has no earlier start,
/// a success names an unrecorded capsule, or the slot already holds another row.
pub fn record_attempt(
    writer: &mut WriterConnection,
    row: &research::AttemptRow,
) -> Result<Recorded, ResearchError> {
    runtime_writer(writer)?;
    Ok(writer.write_transaction(|tx| research::record_attempt(tx, row))?)
}

/// Refuses a writer that owns a database without the research tables. Checked
/// before the projection so the error names the composition mistake, not the
/// row.
fn runtime_writer(writer: &WriterConnection) -> Result<(), ResearchError> {
    if writer.writer() == WriterId::StockRuntime {
        return Ok(());
    }
    Err(ResearchError::ForeignWriter(writer.writer().code()))
}
