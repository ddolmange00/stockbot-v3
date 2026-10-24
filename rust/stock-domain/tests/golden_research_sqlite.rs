//! Golden: durable research evidence — the IMP-70 §1 trial registry, its lake
//! pins and the §12 reproducibility capsules (`runtime.sqlite` generation 8).
//!
//! What these tests defend is one sentence: **the input to `lake_pins.v1` is a
//! ledger, not a file someone typed.** Everything below follows from that — an
//! append-only table whose rows cannot be edited or dropped, a re-registration
//! that adds nothing, a pin that cannot exceed what the trial declared, a
//! capsule that cannot exist without its specification, and an export that is
//! complete and ordered by content address rather than by insertion.
//!
//! Rows are written through `WriterConnection::write_transaction`, so every
//! case here also runs under the writer lease that fences them.

use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use stock_domain::error::DomainError;
use stock_domain::sqlite::research::{self, CapsuleRow, LakePinRow, Recorded, TrialRow};
use stock_domain::sqlite::{self, WriterConnection, WriterId};

const RECORDED_AT_NS: i64 = 1_700_000_000_000_000_000;

/// Session-scoped scratch file; removed on drop (including -wal/-shm siblings).
struct Scratch(PathBuf);

impl Scratch {
    fn new(tag: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock after epoch")
            .as_nanos();
        Scratch(std::env::temp_dir().join(format!(
            "stock-domain-research-{tag}-{}-{nanos}.sqlite",
            std::process::id()
        )))
    }

    fn path(&self) -> &std::path::Path {
        &self.0
    }

    fn open(&self) -> WriterConnection {
        sqlite::open_with_wal(
            self.path(),
            WriterId::StockRuntime,
            sqlite::RUNTIME_DDL,
            sqlite::RUNTIME_SCHEMA_VERSION,
            sqlite::durability_for(WriterId::StockRuntime),
        )
        .expect("runtime ddl applies")
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        for suffix in ["", "-wal", "-shm"] {
            let mut name = self.0.clone().into_os_string();
            name.push(suffix);
            let _ = std::fs::remove_file(PathBuf::from(name));
        }
    }
}

/// A distinct 64 lower-case hex digest per seed — the shape every identity in
/// these tables is stored in.
fn digest(seed: &str) -> String {
    let body: String = seed.bytes().map(|byte| format!("{byte:02x}")).collect();
    format!("{body:0<64.64}")
}

/// The canonical `lake_generation.v1` id, spelled here exactly as
/// `stock_runtime::lake_pins::LakeGenerationRef::generation_id` writes it.
fn generation_id(dataset: &str, partition: &str, generation: u64) -> String {
    format!(
        "{{\"schema_version\":\"lake_generation.v1\",\"dataset\":\"{dataset}\",\
         \"partition\":\"{partition}\",\"generation\":{generation}}}"
    )
}

fn pin(dataset: &str, partition: &str, generation: u64) -> LakePinRow {
    LakePinRow {
        generation_id: generation_id(dataset, partition, generation),
        dataset: dataset.to_string(),
        partition_key: partition.to_string(),
        generation,
    }
}

/// A trial row whose `spec_json` carries the mirrored axes the DDL CHECKs.
fn trial(trial_id: &str, execution: &str, pins: Vec<LakePinRow>) -> TrialRow {
    let generations = pins
        .iter()
        .map(|pin| format!("{:?}", pin.generation_id))
        .collect::<Vec<String>>()
        .join(",");
    TrialRow {
        trial_spec_hash: digest(trial_id),
        execution_spec_hash: digest(execution),
        trial_id: trial_id.to_string(),
        holdout_id: None,
        label_generator_version: "label-pins.v1".to_string(),
        label_price_basis: "ADJUSTED".to_string(),
        recorded_at_ns: RECORDED_AT_NS,
        spec_json: format!(
            "{{\"trial_id\":\"{trial_id}\",\"holdout_id\":null,\
             \"label_generator_version\":\"label-pins.v1\",\
             \"label_price_basis\":\"ADJUSTED\",\
             \"data_generations\":[{generations}]}}"
        ),
        pins,
    }
}

fn capsule(trial: &TrialRow, mode: &str) -> CapsuleRow {
    let generations = trial
        .pins
        .iter()
        .map(|pin| format!("{:?}", pin.generation_id))
        .collect::<Vec<String>>()
        .join(",");
    let hash = &trial.trial_spec_hash;
    CapsuleRow {
        trial_spec_hash: hash.clone(),
        replay_mode: mode.to_string(),
        release_bundle_id: "release-1".to_string(),
        input_snapshot: "FIXED".to_string(),
        decision_tape_hash: digest("tape"),
        terminal_accounting_hash: digest("terminal"),
        recorded_at_ns: RECORDED_AT_NS,
        capsule_json: format!(
            "{{\"trial_spec_hash\":\"{hash}\",\"replay_mode\":\"{mode}\",\
             \"release_bundle_id\":\"release-1\",\"input_snapshot\":\"FIXED\",\
             \"decision_tape_hash\":\"{tape}\",\"terminal_accounting_hash\":\"{terminal}\",\
             \"dataset_generation_ids\":[{generations}]}}",
            tape = digest("tape"),
            terminal = digest("terminal"),
        ),
    }
}

fn record(writer: &mut WriterConnection, trial: &TrialRow) -> Result<Recorded, DomainError> {
    writer.write_transaction(|tx| research::record_trial(tx, trial))
}

fn count(writer: &WriterConnection, table: &str) -> i64 {
    writer
        .read(|conn| {
            Ok(
                conn.query_row(&format!("SELECT count(*) FROM {table}"), [], |row| {
                    row.get(0)
                })?,
            )
        })
        .expect("count")
}

/// Registering the same specification twice adds nothing, and a hash that
/// claims a different specification is refused: a content-addressed key that
/// names two documents is not an identity. Neither row can then be edited or
/// dropped — `STRATEGY.md` §11 counts registered specifications, and a pinned
/// generation that could be un-pinned after the fact is deletable data a
/// capsule still needs.
#[test]
fn trial_and_capsule_rows_are_append_only_and_idempotent() {
    let scratch = Scratch::new("append-only");
    let mut writer = scratch.open();
    let row = trial(
        "trial-1",
        "exec-1",
        vec![pin("bars", "market=KR/tf=D1/period=2026-09", 1)],
    );

    assert_eq!(record(&mut writer, &row).unwrap(), Recorded::Inserted);
    assert_eq!(
        record(&mut writer, &row).unwrap(),
        Recorded::AlreadyRecorded
    );
    // Declaration order is not identity: the same pins in another order are the
    // same registration.
    let mut reordered = trial(
        "trial-2",
        "exec-1",
        vec![
            pin("bars", "market=KR/tf=D1/period=2026-09", 1),
            pin("events", "period=2026-09", 4),
        ],
    );
    assert_eq!(record(&mut writer, &reordered).unwrap(), Recorded::Inserted);
    reordered.pins.reverse();
    assert_eq!(
        record(&mut writer, &reordered).unwrap(),
        Recorded::AlreadyRecorded
    );
    assert_eq!(count(&writer, "trial_registry"), 2);
    assert_eq!(count(&writer, "trial_lake_pin"), 3);

    let mut forged = row.clone();
    forged.label_generator_version = "label-pins.v2".to_string();
    forged.spec_json = forged.spec_json.replace("label-pins.v1", "label-pins.v2");
    match record(&mut writer, &forged) {
        Err(DomainError::InvalidField { field, reason }) => {
            assert_eq!(field, "trial_registry.trial_spec_hash");
            assert!(reason.contains("different specification"), "{reason}");
        }
        other => panic!("expected a refused re-registration, got {other:?}"),
    }
    // A second specification wearing the first one's trial id is refused here,
    // not later: it is exactly the snapshot `produce_lake_pins` cannot read, so
    // accepting it would stop every future GC instead of this registration.
    let mut renamed = forged.clone();
    renamed.trial_spec_hash = digest("trial-1-renamed");
    let refused = record(&mut writer, &renamed).expect_err("one id, one specification");
    assert!(
        format!("{refused}").contains("trial_registry.trial_id"),
        "{refused}"
    );
    assert_eq!(count(&writer, "trial_registry"), 2);

    let capsule_row = capsule(&row, "SHADOW_REPLAY");
    assert_eq!(
        writer
            .write_transaction(|tx| research::record_capsule(tx, &capsule_row))
            .unwrap(),
        Recorded::Inserted
    );
    assert_eq!(
        writer
            .write_transaction(|tx| research::record_capsule(tx, &capsule_row))
            .unwrap(),
        Recorded::AlreadyRecorded
    );
    // A second mode of the same trial is a second capsule, not a replacement.
    let ideal = capsule(&row, "IDEAL_PIT_REPLAY");
    assert_eq!(
        writer
            .write_transaction(|tx| research::record_capsule(tx, &ideal))
            .unwrap(),
        Recorded::Inserted
    );
    let mut conflicting = capsule_row.clone();
    conflicting.release_bundle_id = "release-2".to_string();
    conflicting.capsule_json = conflicting.capsule_json.replace("release-1", "release-2");
    match writer.write_transaction(|tx| research::record_capsule(tx, &conflicting)) {
        Err(DomainError::InvalidField { field, .. }) => {
            assert_eq!(field, "repro_capsules.replay_mode");
        }
        other => panic!("expected a refused re-record, got {other:?}"),
    }
    assert_eq!(count(&writer, "repro_capsules"), 2);

    for (table, statement) in [
        ("trial_registry", "UPDATE trial_registry SET trial_id = 'x'"),
        ("trial_registry", "DELETE FROM trial_registry"),
        ("trial_lake_pin", "UPDATE trial_lake_pin SET generation = 9"),
        ("trial_lake_pin", "DELETE FROM trial_lake_pin"),
        (
            "repro_capsules",
            "UPDATE repro_capsules SET input_snapshot = 'LIVE_PROVIDER'",
        ),
        ("repro_capsules", "DELETE FROM repro_capsules"),
    ] {
        match writer.write_transaction(|tx| Ok(tx.execute(statement, [])?)) {
            Err(DomainError::ImmutableRecord { table: refused }) => {
                assert_eq!(refused, table, "{statement}");
            }
            other => panic!("{statement} must be refused, got {other:?}"),
        }
    }
    assert_eq!(count(&writer, "trial_registry"), 2);
    assert_eq!(count(&writer, "trial_lake_pin"), 3);
    assert_eq!(count(&writer, "repro_capsules"), 2);
}

/// A pin nobody declared, and a capsule that reads a generation its trial never
/// did, are both refused — the two ways a stored row could pin more data than
/// the evidence supports, or claim a run that never had a specification.
#[test]
fn stored_pins_may_not_exceed_what_the_trial_declared() {
    let scratch = Scratch::new("declared");
    let mut writer = scratch.open();
    let row = trial(
        "trial-1",
        "exec-1",
        vec![pin("bars", "market=KR/tf=D1/period=2026-09", 1)],
    );
    record(&mut writer, &row).unwrap();

    let mut undeclared = row.clone();
    undeclared.trial_spec_hash = digest("trial-2");
    undeclared.trial_id = "trial-2".to_string();
    undeclared.spec_json = undeclared.spec_json.replace("trial-1", "trial-2");
    undeclared
        .pins
        .push(pin("bars", "market=US/tf=D1/period=2026-09", 7));
    let refused = record(&mut writer, &undeclared).expect_err("an undeclared pin aborts");
    assert!(
        format!("{refused}").contains("must name a generation the trial declared"),
        "{refused}"
    );
    // The whole registration rolled back: no half-registered trial is left.
    assert_eq!(count(&writer, "trial_registry"), 1);
    assert_eq!(count(&writer, "trial_lake_pin"), 1);

    let mut wider = capsule(&row, "SHADOW_REPLAY");
    wider.capsule_json = wider.capsule_json.replace(
        "\"dataset_generation_ids\":[",
        &format!(
            "\"dataset_generation_ids\":[{:?},",
            generation_id("bars", "market=US/tf=D1/period=2026-09", 7)
        ),
    );
    let refused = writer
        .write_transaction(|tx| research::record_capsule(tx, &wider))
        .expect_err("a capsule cannot read an undeclared generation");
    assert!(format!("{refused}").contains("never declared"), "{refused}");

    let orphan = capsule(
        &trial("trial-9", "exec-9", vec![pin("bars", "period=2026-09", 1)]),
        "SHADOW_REPLAY",
    );
    let refused = writer
        .write_transaction(|tx| research::record_capsule(tx, &orphan))
        .expect_err("a capsule without its specification is refused");
    assert!(
        format!("{refused}").to_lowercase().contains("foreign key")
            || format!("{refused}").contains("never declared"),
        "{refused}"
    );
    assert_eq!(count(&writer, "repro_capsules"), 0);

    // Malformed identities never reach SQLite.
    let mut short = row.clone();
    short.trial_spec_hash = "abc".to_string();
    assert!(matches!(
        record(&mut writer, &short),
        Err(DomainError::InvalidField { .. })
    ));
    let mut unpinned = row.clone();
    unpinned.trial_spec_hash = digest("trial-3");
    unpinned.pins.clear();
    assert!(matches!(
        record(&mut writer, &unpinned),
        Err(DomainError::InvalidField { .. })
    ));
    let mut unknown_mode = capsule(&row, "SHADOW_REPLAY");
    unknown_mode.replay_mode = "LIVE".to_string();
    assert!(matches!(
        writer.write_transaction(|tx| research::record_capsule(tx, &unknown_mode)),
        Err(DomainError::InvalidField { .. })
    ));
}

/// The export is the whole ledger, ordered by content address: insertion order,
/// pin order and capsule order cannot change the bytes a producer reads. An
/// empty ledger exports as empty — which the producer refuses, rather than
/// reading as "nothing is pinned".
#[test]
fn exported_evidence_is_complete_and_deterministic() {
    let first = Scratch::new("export-a");
    let second = Scratch::new("export-b");
    let rows = [
        trial(
            "trial-b",
            "exec-1",
            vec![pin("bars", "market=KR/tf=D1/period=2026-09", 2)],
        ),
        trial(
            "trial-a",
            "exec-1",
            vec![
                pin("events", "period=2026-09", 4),
                pin("bars", "market=KR/tf=D1/period=2026-09", 2),
            ],
        ),
    ];

    let mut writer = first.open();
    assert_eq!(
        writer
            .read(research::export_lake_pin_evidence)
            .unwrap()
            .trials,
        Vec::<String>::new()
    );
    for row in &rows {
        record(&mut writer, row).unwrap();
        writer
            .write_transaction(|tx| research::record_capsule(tx, &capsule(row, "SHADOW_REPLAY")))
            .unwrap();
        writer
            .write_transaction(|tx| research::record_capsule(tx, &capsule(row, "DELIVERY_REPLAY")))
            .unwrap();
    }
    let forward = writer.read(research::export_lake_pin_evidence).unwrap();

    let mut writer = second.open();
    for row in rows.iter().rev() {
        writer
            .write_transaction(|tx| research::record_capsule(tx, &capsule(row, "DELIVERY_REPLAY")))
            .expect_err("the capsule cannot precede its trial");
        record(&mut writer, row).unwrap();
        writer
            .write_transaction(|tx| research::record_capsule(tx, &capsule(row, "DELIVERY_REPLAY")))
            .unwrap();
        writer
            .write_transaction(|tx| research::record_capsule(tx, &capsule(row, "SHADOW_REPLAY")))
            .unwrap();
    }
    let reversed = writer.read(research::export_lake_pin_evidence).unwrap();
    assert_eq!(forward, reversed);

    // Ordered by trial_spec_hash, then replay mode — not by when a row arrived.
    let mut expected: Vec<(String, String)> = rows
        .iter()
        .map(|row| (row.trial_spec_hash.clone(), row.spec_json.clone()))
        .collect();
    expected.sort();
    assert_eq!(
        forward.trials,
        expected
            .into_iter()
            .map(|(_, json)| json)
            .collect::<Vec<String>>()
    );
    assert_eq!(forward.capsules.len(), 4);
    assert!(forward.capsules[0].contains("DELIVERY_REPLAY"));
    assert!(forward.capsules[1].contains("SHADOW_REPLAY"));
    assert_eq!(
        writer.read(research::distinct_trials).unwrap(),
        1,
        "two rows of one execution identity are one trial"
    );
}

/// A retention job reads the authority beside the live writer, under the write
/// lock it will need again to register anything — and without taking the lease,
/// which stays with the runtime. A missing file or a file of another generation
/// is refused rather than read as an empty registry: generation 7 has no
/// `trial_registry`, and "no trials" would be produced as "nothing is pinned".
#[test]
fn evidence_is_readable_beside_the_live_writer_and_only_at_this_generation() {
    let scratch = Scratch::new("retention-lock");
    let mut writer = scratch.open();
    let row = trial(
        "trial-1",
        "exec-1",
        vec![pin("bars", "market=KR/tf=D1/period=2026-09", 1)],
    );
    record(&mut writer, &row).unwrap();

    let evidence = research::with_retention_lock(
        scratch.path(),
        Duration::from_millis(sqlite::BUSY_TIMEOUT_MS),
        |rows| Ok::<_, DomainError>(rows.clone()),
    )
    .expect("the lock is granted beside the live writer")
    .expect("the decision");
    assert_eq!(evidence.trials, vec![row.spec_json.clone()]);
    assert!(evidence.capsules.is_empty());
    // The lease did not move: the runtime's writer still owns the file, and the
    // retention job never claimed it.
    let token = writer.token();
    assert_eq!(
        record(&mut writer, &row).unwrap(),
        Recorded::AlreadyRecorded
    );
    assert_eq!(writer.token(), token, "the retention job took no lease");

    // A decision that refuses rolls back and still releases the lock.
    let refused = research::with_retention_lock(
        scratch.path(),
        Duration::from_millis(sqlite::BUSY_TIMEOUT_MS),
        |_| Err::<(), &str>("no"),
    )
    .expect("the lock is granted");
    assert_eq!(refused, Err("no"));
    assert_eq!(count(&writer, "trial_registry"), 1);

    let stale = Scratch::new("stale-generation");
    let conn = rusqlite::Connection::open(stale.path()).expect("create");
    conn.execute_batch("PRAGMA user_version = 7")
        .expect("stamp");
    drop(conn);
    match research::with_retention_lock(
        stale.path(),
        Duration::from_millis(sqlite::BUSY_TIMEOUT_MS),
        |_| Ok::<(), DomainError>(()),
    ) {
        Err(DomainError::SchemaVersionMismatch { found, expected }) => {
            assert_eq!((found, expected), (7, sqlite::RUNTIME_SCHEMA_VERSION));
        }
        other => panic!("expected a refused generation, got {other:?}"),
    }

    // A file the retention job would have to create is not an authority.
    let absent = Scratch::new("absent-authority");
    assert!(
        research::with_retention_lock(
            absent.path(),
            Duration::from_millis(sqlite::BUSY_TIMEOUT_MS),
            |_| Ok::<(), DomainError>(()),
        )
        .is_err()
    );
    assert!(!absent.path().exists());
}

/// A file the runtime has not migrated since a release raised the generation
/// (2026-10-07: generation 10 on disk, 17 in the build) keeps its evidence
/// tables as they were; the compatible lock reads them there, under the same
/// write lock, and migrates nothing. The exact lock still refuses it, and the
/// compatible one refuses a newer generation, a missing table and a changed
/// evidence table.
#[test]
fn an_unmigrated_file_with_unchanged_evidence_tables_is_read_by_the_compatible_lock() {
    let scratch = Scratch::new("compatible-lock");
    let mut writer = scratch.open();
    let row = trial(
        "trial-1",
        "exec-1",
        vec![pin("bars", "market=KR/tf=S1/date=2026-09-28/bucket=00", 57)],
    );
    record(&mut writer, &row).unwrap();
    drop(writer);
    let stamp = |version: i64| {
        let conn = rusqlite::Connection::open(scratch.path()).expect("open");
        conn.execute_batch(&format!("PRAGMA user_version = {version}"))
            .expect("stamp");
    };
    let busy = Duration::from_millis(sqlite::BUSY_TIMEOUT_MS);
    stamp(10);

    match research::with_retention_lock(scratch.path(), busy, |_| Ok::<(), DomainError>(())) {
        Err(DomainError::SchemaVersionMismatch { found, .. }) => assert_eq!(found, 10),
        other => panic!("the exact lock refuses generation 10, got {other:?}"),
    }
    let evidence = research::with_retention_lock_compatible(scratch.path(), busy, |rows| {
        Ok::<_, DomainError>(rows.clone())
    })
    .expect("generation 10 holds this build's evidence tables")
    .expect("the decision");
    assert_eq!(evidence.trials, vec![row.spec_json.clone()]);
    let version: i64 = rusqlite::Connection::open(scratch.path())
        .expect("open")
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .expect("version");
    assert_eq!(version, 10, "nothing was migrated");

    let refused = |label: &str| {
        assert!(
            matches!(
                research::with_retention_lock_compatible(scratch.path(), busy, |_| {
                    Ok::<(), DomainError>(())
                }),
                Err(DomainError::SchemaVersionMismatch { .. })
            ),
            "{label}"
        );
    };
    stamp(sqlite::RUNTIME_SCHEMA_VERSION + 1);
    refused("a generation newer than this build");
    stamp(10);
    rusqlite::Connection::open(scratch.path())
        .expect("open")
        .execute_batch("ALTER TABLE repro_capsules ADD COLUMN extra TEXT")
        .expect("alter");
    refused("an evidence table laid out differently");

    let old = Scratch::new("compatible-lock-gen7");
    let conn = rusqlite::Connection::open(old.path()).expect("create");
    conn.execute_batch("PRAGMA user_version = 7")
        .expect("stamp");
    drop(conn);
    assert!(matches!(
        research::with_retention_lock_compatible(old.path(), busy, |_| {
            Ok::<(), DomainError>(())
        }),
        Err(DomainError::SchemaVersionMismatch { found: 7, .. })
    ));
}

fn attempt(id: &str, seq: u8, trial: &TrialRow, status: &str, at_ns: i64) -> research::AttemptRow {
    research::AttemptRow {
        attempt_id: id.to_string(),
        seq,
        trial_spec_hash: trial.trial_spec_hash.clone(),
        status: status.to_string(),
        reason: match status {
            "FAILED" | "CANCELLED" | "INSUFFICIENT_DATA" => Some(format!("{status} fixture")),
            _ => None,
        },
        replay_mode: (status == "SUCCEEDED").then(|| "IDEAL_PIT_REPLAY".to_string()),
        at_ns,
    }
}

fn record_attempt(
    writer: &mut WriterConnection,
    row: &research::AttemptRow,
) -> Result<Recorded, DomainError> {
    writer.write_transaction(|tx| research::record_attempt(tx, row))
}

/// Runtime generation 18 (`plan/MEA.md` MEA-15 §1): an attempt is a `RUNNING`
/// start committed before the run and at most one outcome after it. A crash
/// leaves the start; a failure, a cancellation or too little data is an outcome
/// with its reason, never an absence; a success names a recorded capsule; the
/// same spec run again is a second attempt of the same trial, not a new trial;
/// nothing is rewritten.
#[test]
fn research_attempts_start_before_the_run_and_end_once() {
    let scratch = Scratch::new("attempts");
    let mut writer = scratch.open();
    let row = trial(
        "trial-a",
        "exec-a",
        vec![pin("bars", "market=KR/tf=D1/period=2026-09", 1)],
    );
    record(&mut writer, &row).unwrap();

    // An outcome without its start is refused (the trigger, not just the API).
    assert!(record_attempt(&mut writer, &attempt("a1", 1, &row, "FAILED", 20)).is_err());

    let start = attempt("a1", 0, &row, "RUNNING", 10);
    assert_eq!(
        record_attempt(&mut writer, &start).unwrap(),
        Recorded::Inserted
    );
    assert_eq!(
        record_attempt(&mut writer, &start).unwrap(),
        Recorded::AlreadyRecorded
    );
    // A success needs its capsule on record.
    assert!(record_attempt(&mut writer, &attempt("a1", 1, &row, "SUCCEEDED", 20)).is_err());
    writer
        .write_transaction(|tx| research::record_capsule(tx, &capsule(&row, "IDEAL_PIT_REPLAY")))
        .unwrap();
    let done = attempt("a1", 1, &row, "SUCCEEDED", 20);
    assert_eq!(
        record_attempt(&mut writer, &done).unwrap(),
        Recorded::Inserted
    );
    // One outcome per attempt.
    assert!(record_attempt(&mut writer, &attempt("a1", 1, &row, "FAILED", 30)).is_err());

    // The same spec again: a second attempt, the trial count unchanged.
    record_attempt(&mut writer, &attempt("a2", 0, &row, "RUNNING", 40)).unwrap();
    record_attempt(
        &mut writer,
        &attempt("a2", 1, &row, "INSUFFICIENT_DATA", 50),
    )
    .unwrap();
    // A crashed attempt: the start alone.
    record_attempt(&mut writer, &attempt("a3", 0, &row, "RUNNING", 60)).unwrap();
    assert_eq!(count(&writer, "trial_registry"), 1);
    let stored = writer
        .read(|conn| research::attempts(conn, &row.trial_spec_hash))
        .unwrap();
    let shape: Vec<(String, u8, String)> = stored
        .iter()
        .map(|a| (a.attempt_id.clone(), a.seq, a.status.clone()))
        .collect();
    assert_eq!(
        shape,
        vec![
            ("a1".into(), 0, "RUNNING".into()),
            ("a1".into(), 1, "SUCCEEDED".into()),
            ("a2".into(), 0, "RUNNING".into()),
            ("a2".into(), 1, "INSUFFICIENT_DATA".into()),
            ("a3".into(), 0, "RUNNING".into()),
        ]
    );

    // Malformed rows never reach SQLite: a failure without its reason, a
    // terminal status at seq 0, a capsule on a failure, an unregistered trial.
    let mut silent = attempt("a4", 1, &row, "FAILED", 70);
    silent.reason = None;
    assert!(record_attempt(&mut writer, &silent).is_err());
    assert!(record_attempt(&mut writer, &attempt("a4", 0, &row, "FAILED", 70)).is_err());
    let mut named = attempt("a2", 1, &row, "FAILED", 50);
    named.replay_mode = Some("IDEAL_PIT_REPLAY".into());
    assert!(record_attempt(&mut writer, &named).is_err());
    let mut stranger = attempt("a5", 0, &row, "RUNNING", 80);
    stranger.trial_spec_hash = digest("unregistered");
    assert!(record_attempt(&mut writer, &stranger).is_err());

    // Nothing is rewritten or dropped.
    let rewrite = writer.write_transaction(|tx| {
        Ok(tx.execute(
            "UPDATE research_attempt SET status = 'FAILED' WHERE attempt_id = 'a3'",
            [],
        )?)
    });
    assert!(rewrite.is_err());
    let drop = writer.write_transaction(|tx| {
        Ok(tx.execute("DELETE FROM research_attempt WHERE attempt_id = 'a3'", [])?)
    });
    assert!(drop.is_err());
}
