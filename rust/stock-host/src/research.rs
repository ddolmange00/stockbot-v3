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

use rusqlite::{Connection, OptionalExtension};
use stock_domain::error::DomainError;
use stock_domain::sqlite::research::{self, Recorded};
use stock_domain::sqlite::{WriterConnection, WriterId};
use stock_runtime::event::EventId;
use stock_runtime::lake_pins::{self, LakePinsError};
use stock_runtime::tape::{CapitalOpening, DecisionTape, StepItem, TapeLink, TerminalAccounting};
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

/// The sealed decision tape of `run_id`, rebuilt from `runtime.sqlite` on any
/// connection (a read-only one included): its links in `OrderingKey` order —
/// the order `HostService::seal_run` replays them in — sealed under the
/// terminal accounting and the opening its seal recorded. What `IMP-70` §11's
/// determinism check and §12's `ReproCapsule::matches` compare.
///
/// # Errors
///
/// [`ResearchError::Storage`] when the run is not sealed, a stored row does
/// not parse, or the stored tape does not replay or balance.
pub fn sealed_tape(conn: &Connection, run_id: &str) -> Result<DecisionTape, ResearchError> {
    let invalid = |reason: String| {
        ResearchError::Storage(DomainError::InvalidField {
            field: "decision_tape".into(),
            reason: format!("{run_id}: {reason}"),
        })
    };
    let seal: Option<(String, String)> = conn
        .query_row(
            "SELECT opening_json, terminal_json FROM decision_tape_seal WHERE run_id = ?1",
            [run_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()
        .map_err(DomainError::from)?;
    let Some((opening, terminal)) = seal else {
        return Err(invalid("the run is not sealed".to_owned()));
    };
    let opening: CapitalOpening =
        serde_json::from_str(&opening).map_err(|error| invalid(error.to_string()))?;
    let terminal: TerminalAccounting =
        serde_json::from_str(&terminal).map_err(|error| invalid(error.to_string()))?;
    let mut statement = conn
        .prepare(
            "SELECT link_id, parent_link_id, after_link_id, item_json, market_fact_ids_json \
             FROM decision_tape_link WHERE run_id = ?1 \
             ORDER BY engine_delivery_seq, priority_class, source_seq, stable_id",
        )
        .map_err(DomainError::from)?;
    let rows = statement
        .query_map([run_id], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, Option<String>>(1)?,
                row.get::<_, Option<String>>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
            ))
        })
        .map_err(DomainError::from)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(DomainError::from)?;
    let mut links = Vec::with_capacity(rows.len());
    for (link_id, parent, after, item, facts) in rows {
        links.push(TapeLink {
            link_id,
            parent,
            after,
            market_fact_ids: serde_json::from_str::<Vec<EventId>>(&facts)
                .map_err(|error| invalid(error.to_string()))?,
            item: serde_json::from_str::<StepItem>(&item)
                .map_err(|error| invalid(error.to_string()))?,
        });
    }
    let mut tape = DecisionTape::from_links(links).map_err(|error| invalid(error.to_string()))?;
    tape.seal(terminal, &opening)
        .map_err(|error| invalid(error.to_string()))?;
    Ok(tape)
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
