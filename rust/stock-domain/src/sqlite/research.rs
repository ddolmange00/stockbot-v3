//! Durable research evidence: the IMP-70 §1 trial registry, the lake
//! generations each trial read, the §12 reproducibility capsules, and (runtime
//! generation 18) the research attempts — each execution of a registered trial,
//! started before the run and closed by its outcome (`plan/MEA.md` MEA-15 §1).
//!
//! This module is the storage half of `lake_pins.v1`. The semantics live in
//! `stock_runtime::lake_pins::produce_lake_pins`, which turns a complete
//! registry and its capsules into the pin document lake GC refuses to run
//! without; until these tables existed that producer's only input was a file an
//! operator wrote by hand, because the registry was an in-memory
//! `TrialRegistry` that no process outlived.
//!
//! **Storage layer only.** `stock-domain` cannot name `TrialSpec` or
//! `ReproCapsule` — they live above it — so it does not pretend to re-derive a
//! hash or to decide whether a capsule's axes agree with its trial. A row is
//! built by `stock_runtime::lake_pins::{trial_row, capsule_row}` from a
//! validated kernel value, this module stores it verbatim, and
//! [`export_lake_pin_evidence`] hands the stored JSON back to the kernel, which
//! re-validates every document through the same `TrialSpecDraft` /
//! `ReproCapsuleDraft` conversion a fresh value goes through. A row that no
//! longer parses is therefore a refusal, never a skipped trial — and a skipped
//! trial is exactly how a pinned lake generation would be deleted.
//!
//! Every function takes a `&Transaction` (write) or a `&Connection` (read),
//! both reachable only inside
//! [`WriterConnection::write_transaction`](super::WriterConnection::write_transaction)
//! and [`WriterConnection::read`](super::WriterConnection::read), so a write is
//! fenced by the writer lease without this module doing anything. The one
//! exception is [`with_retention_lock`], which opens a *second* connection for
//! the retention job — not to write, but to hold the same write lock a
//! registration would need, so the snapshot it reads cannot grow a trial while
//! the deletion it justifies is being carried out.

use std::path::Path;
use std::time::Duration;

use rusqlite::{
    Connection, OpenFlags, OptionalExtension, Transaction, TransactionBehavior, params,
};

use crate::error::DomainError;

/// `repro_capsules.replay_mode` codes (IMP-70 §9).
///
/// Mirrors the `code()` strings of `stock_runtime::replay::ReplayMode`; the
/// enum stays in the crate that owns the vocabulary, and the DDL `CHECK` plus
/// this array are how the storage layer refuses a typo without redefining it.
pub const REPLAY_MODE_CODES: [&str; 3] = ["IDEAL_PIT_REPLAY", "DELIVERY_REPLAY", "SHADOW_REPLAY"];

/// `repro_capsules.input_snapshot` codes (IN-0098).
///
/// Mirrors `stock_runtime::replay::InputSnapshot` for the same reason as
/// [`REPLAY_MODE_CODES`]. `LIVE_PROVIDER` is the value that makes a run
/// non-reproducible; it is stored rather than dropped.
pub const INPUT_SNAPSHOT_CODES: [&str; 2] = ["FIXED", "LIVE_PROVIDER"];

/// `trial_registry.label_price_basis` codes (IN-0087).
///
/// Mirrors `stock_runtime::trial::LabelPriceBasis`.
pub const LABEL_PRICE_BASIS_CODES: [&str; 2] = ["RAW", "ADJUSTED"];

/// One lake address a trial read, already decomposed from its canonical
/// `lake_generation.v1` id.
///
/// The id is the authority — the producer parses it out of the stored spec —
/// and these three columns are the queryable form of it. They are supplied by
/// the caller that parsed the id, because only `stock-runtime` owns that
/// grammar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LakePinRow {
    /// Canonical `lake_generation.v1` id, exactly as the trial recorded it.
    pub generation_id: String,
    /// Dataset the id names.
    pub dataset: String,
    /// Partition the id names.
    pub partition_key: String,
    /// Generation number the id names; always positive.
    pub generation: u64,
}

/// One registered `TrialSpec`, keyed by its `TrialSpecHash`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrialRow {
    /// `trial_spec_hash.v2` digest — the registry key.
    pub trial_spec_hash: String,
    /// Digest of the execution axes alone; the `N` of the overfitting gate is
    /// the number of distinct values of this column.
    pub execution_spec_hash: String,
    /// Stable id of the trial, mirrored from `spec_json`.
    pub trial_id: String,
    /// Holdout this trial opens; `None` when it opens none.
    pub holdout_id: Option<String>,
    /// Label generator that produced the outcomes (IN-0087).
    pub label_generator_version: String,
    /// One of [`LABEL_PRICE_BASIS_CODES`].
    pub label_price_basis: String,
    /// When the row was recorded (ns since unix epoch), supplied by the caller:
    /// this crate never reads a clock.
    pub recorded_at_ns: i64,
    /// The whole `TrialSpec` as JSON.
    pub spec_json: String,
    /// Every lake address `spec_json.data_generations` names, in the order the
    /// spec names them. A pin the spec does not declare is refused by the
    /// table's own trigger.
    pub pins: Vec<LakePinRow>,
}

/// One `ReproCapsule`, keyed by `(trial_spec_hash, replay_mode)`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CapsuleRow {
    /// Trial this capsule replays; must already be registered.
    pub trial_spec_hash: String,
    /// One of [`REPLAY_MODE_CODES`].
    pub replay_mode: String,
    /// Release bundle the run used.
    pub release_bundle_id: String,
    /// One of [`INPUT_SNAPSHOT_CODES`].
    pub input_snapshot: String,
    /// `DecisionTape::causal_hash` of the run.
    pub decision_tape_hash: String,
    /// `TerminalAccounting::accounting_hash` of the run.
    pub terminal_accounting_hash: String,
    /// When the row was recorded (ns since unix epoch), supplied by the caller.
    pub recorded_at_ns: i64,
    /// The whole `ReproCapsule` as JSON.
    pub capsule_json: String,
}

/// What a record call did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Recorded {
    /// The row was appended by this call.
    Inserted,
    /// The identical row was already on record; nothing was written
    /// (IMP-CODE-RULES §7: a replayed registration must not fail and must not
    /// rewrite).
    AlreadyRecorded,
}

/// The stored evidence, as the JSON documents the kernel validates.
///
/// Two `Vec<String>` rather than a finished `lake_pin_evidence.v1` document,
/// because the schema string and the document shape belong to
/// `stock_runtime::lake_pins` — the crate that also refuses an unknown one.
/// Order is deterministic and content-addressed: trials by `trial_spec_hash`,
/// capsules by `(trial_spec_hash, replay_mode)`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EvidenceRows {
    /// Every registered `TrialSpec` document; never a selected subset.
    pub trials: Vec<String>,
    /// Every stored `ReproCapsule` document.
    pub capsules: Vec<String>,
    /// The newest `runner_journal` entry — the runner's carry, which names the
    /// lake generations its open runs have read but not yet registered as a
    /// trial (they register at the run's seal). `None` when no runner has
    /// committed. Read in the same transaction as the registry, so a read the
    /// runner committed before the retention lock was taken is in the snapshot;
    /// `stock_runtime::lake_pins` pins what it names.
    pub runner_carry: Option<String>,
}

/// Registers a trial and its lake pins, idempotently.
///
/// * the same `trial_spec_hash` with identical content (pins included) is a
///   no-op — re-registering one specification must not add a row, because
///   `STRATEGY.md` §11 counts registered specifications;
/// * the same hash with different content is [`DomainError::InvalidField`]: a
///   content-addressed key that names two different specifications means the
///   hash was not derived from the document it claims to identify;
/// * a pin the spec does not declare aborts the whole insert through
///   `trial_lake_pin_must_be_declared`, so retention can never widen behind the
///   registry's back.
///
/// # Errors
///
/// [`DomainError::InvalidField`] for a blank or non-digest identity, a pin with
/// generation zero, or a conflicting re-registration;
/// [`DomainError::ImmutableRecord`] if a trigger refuses a rewrite;
/// [`DomainError::Sqlite`] for any other SQLite failure.
pub fn record_trial(tx: &Transaction<'_>, row: &TrialRow) -> Result<Recorded, DomainError> {
    require_digest(&row.trial_spec_hash, "trial_registry.trial_spec_hash")?;
    require_digest(
        &row.execution_spec_hash,
        "trial_registry.execution_spec_hash",
    )?;
    require_non_blank(&row.trial_id, "trial_registry.trial_id")?;
    require_non_blank(
        &row.label_generator_version,
        "trial_registry.label_generator_version",
    )?;
    require_code(
        &row.label_price_basis,
        &LABEL_PRICE_BASIS_CODES,
        "trial_registry.label_price_basis",
    )?;
    if let Some(holdout) = &row.holdout_id {
        require_non_blank(holdout, "trial_registry.holdout_id")?;
    }
    if row.pins.is_empty() {
        return Err(invalid(
            "trial_lake_pin.generation_id",
            "a trial reads at least one dataset generation; an unpinned trial \
             would let retention delete the data it ran on",
        ));
    }
    for pin in &row.pins {
        require_non_blank(&pin.generation_id, "trial_lake_pin.generation_id")?;
        require_non_blank(&pin.dataset, "trial_lake_pin.dataset")?;
        require_non_blank(&pin.partition_key, "trial_lake_pin.partition_key")?;
        if pin.generation == 0 {
            return Err(invalid(
                "trial_lake_pin.generation",
                "generation must be positive",
            ));
        }
    }

    if let Some(existing) = trial(tx, &row.trial_spec_hash)? {
        return if existing == normalized(row) {
            Ok(Recorded::AlreadyRecorded)
        } else {
            Err(invalid(
                "trial_registry.trial_spec_hash",
                "this hash already records a different specification",
            ))
        };
    }

    tx.execute(
        "INSERT INTO trial_registry
           (trial_spec_hash, execution_spec_hash, trial_id, holdout_id,
            label_generator_version, label_price_basis, recorded_at_ns, spec_json)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![
            row.trial_spec_hash,
            row.execution_spec_hash,
            row.trial_id,
            row.holdout_id,
            row.label_generator_version,
            row.label_price_basis,
            row.recorded_at_ns,
            row.spec_json,
        ],
    )?;
    for pin in &row.pins {
        tx.execute(
            "INSERT INTO trial_lake_pin
               (trial_spec_hash, generation_id, dataset, partition_key, generation)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                row.trial_spec_hash,
                pin.generation_id,
                pin.dataset,
                pin.partition_key,
                as_sql_generation(pin.generation)?,
            ],
        )?;
    }
    Ok(Recorded::Inserted)
}

/// Stores a reproducibility capsule, idempotently by
/// `(trial_spec_hash, replay_mode)`.
///
/// The identical capsule is a no-op; a different capsule under the same trial
/// and mode is refused, because §9 engraves the mode in the manifest and two
/// different manifests for one replay mean one of them is not what ran. An
/// unregistered trial is refused by the foreign key: a capsule without its
/// specification pins generations nobody can account for.
///
/// # Errors
///
/// [`DomainError::InvalidField`] for a blank or non-digest axis, an unknown
/// code or a conflicting re-record; [`DomainError::ImmutableRecord`] if a
/// trigger refuses a rewrite; [`DomainError::Sqlite`] for any other SQLite
/// failure, including the foreign key and the declared-generation trigger.
pub fn record_capsule(tx: &Transaction<'_>, row: &CapsuleRow) -> Result<Recorded, DomainError> {
    require_digest(&row.trial_spec_hash, "repro_capsules.trial_spec_hash")?;
    require_code(
        &row.replay_mode,
        &REPLAY_MODE_CODES,
        "repro_capsules.replay_mode",
    )?;
    require_code(
        &row.input_snapshot,
        &INPUT_SNAPSHOT_CODES,
        "repro_capsules.input_snapshot",
    )?;
    require_non_blank(&row.release_bundle_id, "repro_capsules.release_bundle_id")?;
    require_digest(&row.decision_tape_hash, "repro_capsules.decision_tape_hash")?;
    require_digest(
        &row.terminal_accounting_hash,
        "repro_capsules.terminal_accounting_hash",
    )?;

    if let Some(existing) = capsule(tx, &row.trial_spec_hash, &row.replay_mode)? {
        return if existing == *row {
            Ok(Recorded::AlreadyRecorded)
        } else {
            Err(invalid(
                "repro_capsules.replay_mode",
                "this trial and replay mode already record a different capsule",
            ))
        };
    }

    tx.execute(
        "INSERT INTO repro_capsules
           (trial_spec_hash, replay_mode, release_bundle_id, input_snapshot,
            decision_tape_hash, terminal_accounting_hash, recorded_at_ns, capsule_json)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![
            row.trial_spec_hash,
            row.replay_mode,
            row.release_bundle_id,
            row.input_snapshot,
            row.decision_tape_hash,
            row.terminal_accounting_hash,
            row.recorded_at_ns,
            row.capsule_json,
        ],
    )?;
    Ok(Recorded::Inserted)
}

/// The complete stored evidence, in a deterministic order.
///
/// Complete is the contract: the producer's pin semantics are "every generation
/// every registered trial read", so a filtered export would produce a pin
/// document that permits deleting data a real trial depends on. There is no
/// `since` argument for that reason.
///
/// # Errors
///
/// [`DomainError::Sqlite`] when the tables cannot be read.
pub fn export_lake_pin_evidence(conn: &Connection) -> Result<EvidenceRows, DomainError> {
    let mut trials =
        conn.prepare("SELECT spec_json FROM trial_registry ORDER BY trial_spec_hash")?;
    let trials: Vec<String> = trials
        .query_map([], |row| row.get(0))?
        .collect::<Result<Vec<String>, rusqlite::Error>>()?;
    let mut capsules = conn
        .prepare("SELECT capsule_json FROM repro_capsules ORDER BY trial_spec_hash, replay_mode")?;
    let capsules: Vec<String> = capsules
        .query_map([], |row| row.get(0))?
        .collect::<Result<Vec<String>, rusqlite::Error>>()?;
    // The newest entry only: every runner commit leaves its carry as the newest
    // entry, and the carry holds every generation its open runs have read.
    let runner_carry = conn
        .query_row(
            "SELECT recorded_json FROM runner_journal ORDER BY journal_seq DESC LIMIT 1",
            [],
            |row| row.get(0),
        )
        .optional()?;
    Ok(EvidenceRows {
        trials,
        capsules,
        runner_carry,
    })
}

/// Holds the authority's write lock while a retention decision is made on it.
///
/// This is the whole answer to "a trial registered between the snapshot and the
/// deletion". Reading the evidence and deciding what to delete used to be two
/// calls with nothing between them but an instruction to the operator to stop
/// registering trials; `plan/OPS.md` OPS-17 (hidden manual step 0) does not
/// allow a manual step to be the mechanism. So the read and the decision share
/// one `BEGIN IMMEDIATE` on `runtime.sqlite`:
///
/// * `decide` sees rows that no concurrent writer can add to, because
///   [`WriterConnection::write_transaction`](super::WriterConnection::write_transaction)
///   opens its transaction the same way and SQLite grants that lock to one
///   connection at a time;
/// * a [`record_trial`] running in the runtime waits on `busy_timeout` and
///   commits after this call releases — never inside the window it was not
///   counted in. Registration first ⇒ the trial is in the snapshot; decision
///   first ⇒ the registration waits. There is no third interleaving.
///
/// It deliberately does **not** claim the writer lease. A retention job is not
/// the runtime, and claiming would either be refused while the runtime is alive
/// ([`DomainError::LeaseHeld`]) or, after a TTL lapse, bump the fencing token
/// and cut off a writer that is merely slow. The lock above is exclusion for the
/// duration of one decision; the lease is ownership of the file, and only the
/// runtime holds it. Nothing here writes to the database.
///
/// A file of another generation is refused rather than read: generation 7 has no
/// `trial_registry` at all, and reading "no trials" out of a file that cannot
/// hold one would be produced as "nothing is pinned". The file must exist —
/// `SQLITE_OPEN_READ_WRITE` without `CREATE`, because an empty database created
/// by the retention job is exactly that same empty authority.
///
/// The decision's own verdict (`E`) is returned as-is; `Err` from `decide`
/// rolls the transaction back and `Ok` commits it. Both release the lock.
///
/// # Errors
///
/// [`DomainError::Sqlite`] when the file cannot be opened or the lock cannot be
/// taken within `busy_timeout`; [`DomainError::SchemaVersionMismatch`] when the
/// file is not [`super::RUNTIME_SCHEMA_VERSION`].
pub fn with_retention_lock<T, E>(
    path: &Path,
    busy_timeout: Duration,
    decide: impl FnOnce(&EvidenceRows) -> Result<T, E>,
) -> Result<Result<T, E>, DomainError> {
    retention_lock(path, busy_timeout, exact_generation, decide)
}

/// [`with_retention_lock`] on a file of an **earlier** runtime generation
/// whose lake pin evidence is laid out exactly as this build's
/// ([`check_lake_pin_evidence_schema`]).
///
/// The runtime migrates `runtime.sqlite` when it opens it, and only then. A
/// file the runtime has not opened since a release raised
/// [`super::RUNTIME_SCHEMA_VERSION`] stays at its old generation, and
/// [`with_retention_lock`] refuses it — so every retention decision of another
/// process (the collector's lake gc) is refused until the runner next starts,
/// although the evidence tables it reads have not changed since generation 9.
/// This reads them there, under the same `BEGIN IMMEDIATE` and with the same
/// exclusion against [`record_trial`]; it writes nothing and migrates nothing.
/// A file of a generation this build does not know (newer), or one whose
/// evidence tables differ from this build's, is refused as before.
///
/// # Errors
///
/// As [`with_retention_lock`].
pub fn with_retention_lock_compatible<T, E>(
    path: &Path,
    busy_timeout: Duration,
    decide: impl FnOnce(&EvidenceRows) -> Result<T, E>,
) -> Result<Result<T, E>, DomainError> {
    retention_lock(path, busy_timeout, check_lake_pin_evidence_schema, decide)
}

fn retention_lock<T, E>(
    path: &Path,
    busy_timeout: Duration,
    check: fn(&Connection) -> Result<(), DomainError>,
    decide: impl FnOnce(&EvidenceRows) -> Result<T, E>,
) -> Result<Result<T, E>, DomainError> {
    let mut conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    conn.busy_timeout(busy_timeout)?;
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    check(&tx)?;
    let outcome = decide(&export_lake_pin_evidence(&tx)?);
    if outcome.is_ok() {
        tx.commit()?;
    } else {
        tx.rollback()?;
    }
    Ok(outcome)
}

fn exact_generation(conn: &Connection) -> Result<(), DomainError> {
    let found: i64 = conn.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    if found != super::RUNTIME_SCHEMA_VERSION {
        return Err(DomainError::SchemaVersionMismatch {
            found,
            expected: super::RUNTIME_SCHEMA_VERSION,
        });
    }
    Ok(())
}

/// The tables [`export_lake_pin_evidence`] reads, and `trial_lake_pin` beside
/// them.
pub const LAKE_PIN_EVIDENCE_TABLES: [&str; 4] = [
    "trial_registry",
    "trial_lake_pin",
    "repro_capsules",
    "runner_journal",
];

/// Whether `conn`'s file holds the lake pin evidence as this build lays it
/// out: its generation is [`super::RUNTIME_SCHEMA_VERSION`], or an earlier one
/// whose [`LAKE_PIN_EVIDENCE_TABLES`] have exactly the columns (name, declared
/// type, `NOT NULL`, primary-key position, in order) that
/// [`super::RUNTIME_DDL`] creates. The comparison is against the DDL itself,
/// applied to an in-memory database, so a later generation that changes one of
/// these tables makes every earlier file incompatible without anyone having
/// to remember a version number. A generation newer than this build, or a
/// table that is missing (generation 7 has no `trial_registry`), is refused.
///
/// # Errors
///
/// [`DomainError::SchemaVersionMismatch`] when the file is not compatible;
/// [`DomainError::Sqlite`] when it cannot be read.
pub fn check_lake_pin_evidence_schema(conn: &Connection) -> Result<(), DomainError> {
    let found: i64 = conn.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    let expected = super::RUNTIME_SCHEMA_VERSION;
    if found == expected {
        return Ok(());
    }
    let mismatch = DomainError::SchemaVersionMismatch { found, expected };
    if found <= 0 || found > expected {
        return Err(mismatch);
    }
    let reference = Connection::open_in_memory()?;
    reference.execute_batch(super::RUNTIME_DDL)?;
    for table in LAKE_PIN_EVIDENCE_TABLES {
        let shape = table_shape(conn, table)?;
        if shape.is_empty() || shape != table_shape(&reference, table)? {
            return Err(mismatch);
        }
    }
    Ok(())
}

/// `(name, declared type, NOT NULL, pk position)` of every column of `table`,
/// in column order; empty when there is no such table.
fn table_shape(
    conn: &Connection,
    table: &str,
) -> Result<Vec<(String, String, bool, i64)>, DomainError> {
    let mut statement =
        conn.prepare("SELECT name, type, \"notnull\", pk FROM pragma_table_info(?1) ORDER BY cid")?;
    let rows = statement
        .query_map(params![table], |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get::<_, i64>(2)? != 0,
                row.get(3)?,
            ))
        })?
        .collect::<Result<Vec<_>, rusqlite::Error>>()?;
    Ok(rows)
}

/// The registered trial with this hash, its pins ordered by `generation_id`.
///
/// # Errors
///
/// [`DomainError::Sqlite`] when the row cannot be read;
/// [`DomainError::NumericOverflow`] for a stored generation outside `u64`.
pub fn trial(conn: &Connection, trial_spec_hash: &str) -> Result<Option<TrialRow>, DomainError> {
    let row = conn
        .query_row(
            "SELECT execution_spec_hash, trial_id, holdout_id, label_generator_version,
                    label_price_basis, recorded_at_ns, spec_json
               FROM trial_registry WHERE trial_spec_hash = ?1",
            params![trial_spec_hash],
            |sql_row| {
                Ok(TrialRow {
                    trial_spec_hash: trial_spec_hash.to_string(),
                    execution_spec_hash: sql_row.get(0)?,
                    trial_id: sql_row.get(1)?,
                    holdout_id: sql_row.get(2)?,
                    label_generator_version: sql_row.get(3)?,
                    label_price_basis: sql_row.get(4)?,
                    recorded_at_ns: sql_row.get(5)?,
                    spec_json: sql_row.get(6)?,
                    pins: Vec::new(),
                })
            },
        )
        .optional()?;
    let Some(mut row) = row else {
        return Ok(None);
    };
    let mut pins = conn.prepare(
        "SELECT generation_id, dataset, partition_key, generation
           FROM trial_lake_pin WHERE trial_spec_hash = ?1 ORDER BY generation_id",
    )?;
    let stored = pins
        .query_map(params![trial_spec_hash], |sql_row| {
            Ok((
                sql_row.get::<_, String>(0)?,
                sql_row.get::<_, String>(1)?,
                sql_row.get::<_, String>(2)?,
                sql_row.get::<_, i64>(3)?,
            ))
        })?
        .collect::<Result<Vec<(String, String, String, i64)>, rusqlite::Error>>()?;
    for (generation_id, dataset, partition_key, generation) in stored {
        row.pins.push(LakePinRow {
            generation_id,
            dataset,
            partition_key,
            // The column is CHECKed `> 0`; a value outside `u64` is a damaged
            // file and is reported as one rather than folded to a number.
            generation: u64::try_from(generation).map_err(|_| DomainError::NumericOverflow)?,
        });
    }
    Ok(Some(row))
}

/// The stored capsule for one trial and replay mode.
///
/// # Errors
///
/// [`DomainError::Sqlite`] when the row cannot be read.
pub fn capsule(
    conn: &Connection,
    trial_spec_hash: &str,
    replay_mode: &str,
) -> Result<Option<CapsuleRow>, DomainError> {
    Ok(conn
        .query_row(
            "SELECT release_bundle_id, input_snapshot, decision_tape_hash,
                    terminal_accounting_hash, recorded_at_ns, capsule_json
               FROM repro_capsules WHERE trial_spec_hash = ?1 AND replay_mode = ?2",
            params![trial_spec_hash, replay_mode],
            |sql_row| {
                Ok(CapsuleRow {
                    trial_spec_hash: trial_spec_hash.to_string(),
                    replay_mode: replay_mode.to_string(),
                    release_bundle_id: sql_row.get(0)?,
                    input_snapshot: sql_row.get(1)?,
                    decision_tape_hash: sql_row.get(2)?,
                    terminal_accounting_hash: sql_row.get(3)?,
                    recorded_at_ns: sql_row.get(4)?,
                    capsule_json: sql_row.get(5)?,
                })
            },
        )
        .optional()?)
}

/// `research_attempt.status` codes (`plan/MEA.md` MEA-15 §1): the start, then
/// at most one outcome.
pub const ATTEMPT_STATUS_CODES: [&str; 5] = [
    "RUNNING",
    "SUCCEEDED",
    "FAILED",
    "CANCELLED",
    "INSUFFICIENT_DATA",
];

/// One `research_attempt` row: the `RUNNING` start (`seq` 0) or the outcome
/// (`seq` 1) of one execution of a registered trial.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AttemptRow {
    pub attempt_id: String,
    /// 0 = the start, 1 = the outcome.
    pub seq: u8,
    pub trial_spec_hash: String,
    /// One of [`ATTEMPT_STATUS_CODES`].
    pub status: String,
    /// Why the run did not succeed; required for `FAILED`, `CANCELLED` and
    /// `INSUFFICIENT_DATA`.
    pub reason: Option<String>,
    /// The capsule a `SUCCEEDED` attempt produced (with `trial_spec_hash`).
    pub replay_mode: Option<String>,
    pub at_ns: i64,
}

/// Records one attempt row. The start must precede the run (a crash then
/// leaves it, with the trial's pins); the outcome needs its own earlier start
/// and, when `SUCCEEDED`, a recorded capsule. Writing the identical row again is
/// [`Recorded::AlreadyRecorded`]; a different row in the same slot — a second
/// outcome — is refused.
///
/// # Errors
///
/// [`DomainError::InvalidField`] for a malformed row or a conflicting
/// re-record; [`DomainError::Sqlite`] for any other SQLite failure, including
/// the foreign key and the order / capsule triggers.
pub fn record_attempt(tx: &Transaction<'_>, row: &AttemptRow) -> Result<Recorded, DomainError> {
    require_non_blank(&row.attempt_id, "research_attempt.attempt_id")?;
    require_digest(&row.trial_spec_hash, "research_attempt.trial_spec_hash")?;
    require_code(
        &row.status,
        &ATTEMPT_STATUS_CODES,
        "research_attempt.status",
    )?;
    if (row.seq == 0) != (row.status == "RUNNING") || row.seq > 1 {
        return Err(invalid(
            "research_attempt.seq",
            "the start is seq 0 with RUNNING; the outcome is seq 1 with a terminal status",
        ));
    }
    match (row.status.as_str(), &row.replay_mode) {
        ("SUCCEEDED", Some(mode)) => {
            require_code(mode, &REPLAY_MODE_CODES, "research_attempt.replay_mode")?;
        }
        ("SUCCEEDED", None) => {
            return Err(invalid(
                "research_attempt.replay_mode",
                "a SUCCEEDED attempt names the capsule it produced",
            ));
        }
        (_, Some(_)) => {
            return Err(invalid(
                "research_attempt.replay_mode",
                "only a SUCCEEDED attempt names a capsule",
            ));
        }
        (_, None) => {}
    }
    match (row.status.as_str(), &row.reason) {
        ("RUNNING" | "SUCCEEDED", _) => {}
        (_, Some(reason)) => require_non_blank(reason, "research_attempt.reason")?,
        (_, None) => {
            return Err(invalid(
                "research_attempt.reason",
                "a run that did not succeed says why",
            ));
        }
    }
    if let Some(existing) = attempt_row(tx, &row.attempt_id, row.seq)? {
        return if existing == *row {
            Ok(Recorded::AlreadyRecorded)
        } else {
            Err(invalid(
                "research_attempt.seq",
                "this attempt already records a different row in this slot",
            ))
        };
    }
    tx.execute(
        "INSERT INTO research_attempt
           (attempt_id, seq, trial_spec_hash, status, reason, replay_mode, at_ns)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            row.attempt_id,
            i64::from(row.seq),
            row.trial_spec_hash,
            row.status,
            row.reason,
            row.replay_mode,
            row.at_ns
        ],
    )?;
    Ok(Recorded::Inserted)
}

fn attempt_row(
    conn: &Connection,
    attempt_id: &str,
    seq: u8,
) -> Result<Option<AttemptRow>, DomainError> {
    Ok(conn
        .query_row(
            "SELECT trial_spec_hash, status, reason, replay_mode, at_ns
               FROM research_attempt WHERE attempt_id = ?1 AND seq = ?2",
            params![attempt_id, i64::from(seq)],
            |sql_row| {
                Ok(AttemptRow {
                    attempt_id: attempt_id.to_string(),
                    seq,
                    trial_spec_hash: sql_row.get(0)?,
                    status: sql_row.get(1)?,
                    reason: sql_row.get(2)?,
                    replay_mode: sql_row.get(3)?,
                    at_ns: sql_row.get(4)?,
                })
            },
        )
        .optional()?)
}

/// Every attempt row of one trial, by attempt then seq — a start without an
/// outcome is an attempt that has not ended (or never will: a crash).
///
/// # Errors
///
/// [`DomainError::Sqlite`] when the rows cannot be read.
pub fn attempts(conn: &Connection, trial_spec_hash: &str) -> Result<Vec<AttemptRow>, DomainError> {
    let mut statement = conn.prepare(
        "SELECT attempt_id, seq, status, reason, replay_mode, at_ns
           FROM research_attempt WHERE trial_spec_hash = ?1
          ORDER BY attempt_id, seq",
    )?;
    let rows = statement
        .query_map(params![trial_spec_hash], |sql_row| {
            let seq: i64 = sql_row.get(1)?;
            Ok(AttemptRow {
                attempt_id: sql_row.get(0)?,
                seq: u8::try_from(seq).unwrap_or(u8::MAX),
                trial_spec_hash: trial_spec_hash.to_string(),
                status: sql_row.get(2)?,
                reason: sql_row.get(3)?,
                replay_mode: sql_row.get(4)?,
                at_ns: sql_row.get(5)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

/// How many distinct execution specifications are registered — the `N` the
/// overfitting gate deflates by, read back from disk.
///
/// # Errors
///
/// [`DomainError::Sqlite`] when the count cannot be read.
pub fn distinct_trials(conn: &Connection) -> Result<u64, DomainError> {
    let count: i64 = conn.query_row(
        "SELECT count(DISTINCT execution_spec_hash) FROM trial_registry",
        [],
        |row| row.get(0),
    )?;
    u64::try_from(count).map_err(|_| DomainError::NumericOverflow)
}

/// Puts a supplied row on the same footing as a stored one: [`trial`] returns
/// pins ordered by `generation_id`, so a caller's declaration order cannot make
/// an identical re-registration look like a conflicting one.
fn normalized(row: &TrialRow) -> TrialRow {
    let mut row = row.clone();
    row.pins.sort_by(|left, right| {
        left.generation_id
            .cmp(&right.generation_id)
            .then_with(|| left.dataset.cmp(&right.dataset))
    });
    row
}

fn invalid(field: &str, reason: &str) -> DomainError {
    DomainError::InvalidField {
        field: field.to_string(),
        reason: reason.to_string(),
    }
}

fn require_non_blank(value: &str, field: &str) -> Result<(), DomainError> {
    if value.trim().is_empty() {
        return Err(invalid(field, "must not be blank"));
    }
    Ok(())
}

/// 64 lower-case hex, the shape every digest in this file is stored in.
fn require_digest(value: &str, field: &str) -> Result<(), DomainError> {
    if value.len() != 64
        || !value
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
    {
        return Err(invalid(field, "must be 64 lower-case hex characters"));
    }
    Ok(())
}

fn require_code(value: &str, codes: &[&str], field: &str) -> Result<(), DomainError> {
    if !codes.contains(&value) {
        return Err(invalid(field, &format!("unknown code: {value}")));
    }
    Ok(())
}

/// SQLite INTEGER is signed; a generation past `i64::MAX` is refused rather
/// than wrapped into a negative one the `> 0` CHECK would reject anyway.
fn as_sql_generation(generation: u64) -> Result<i64, DomainError> {
    i64::try_from(generation).map_err(|_| DomainError::NumericOverflow)
}
