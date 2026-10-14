//! `stockctl lots migrate-memory` (`stock_host::lots`, judgment-layer design §12-1 C): the
//! install's one conversion of every lot's management sidecar into the judgment layer's shape.
//!
//! * `--check` converts every row in memory and reports, writing nothing;
//! * the write converts every row in one transaction under a released writer lease — the
//!   runtime's own document, the old one kept as `legacy`, `row_version` + 1, `updated_at_ns` the
//!   conversion instant (`--at-ns`) — and releases the lease;
//! * a second run is `ALREADY_CONVERTED` throughout and writes nothing;
//! * one row that does not convert refuses the whole command, nothing written;
//! * a missing file, a file of another generation and a held lease are refused before anything
//!   is read for writing; the binary prints one JSON line and exits 1 unless `ok`.

#[path = "support/world.rs"]
mod world;

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, params};
use serde_json::{Value, json};
use stock_domain::candidate::CandidateId;
use stock_domain::error::DomainError;
use stock_domain::market::MarketId;
use stock_domain::scenario::Horizon;
use stock_domain::sqlite::{self, LeaseClock, LeasePolicy, WriterConnection, WriterId};
use stock_host::composition::manage::ManageMemory;
use stock_host::lots::{LotsError, MIGRATE_MEMORY_VERB, migrate_memory, render};
use stock_position::LadderStage;

const STOCKCTL: &str = env!("CARGO_BIN_EXE_stockctl");
const T0: i64 = 1_758_400_000_000_000_000;

/// A clock that always reads one instant.
struct At(i64);

impl LeaseClock for At {
    fn now_ns(&self) -> Result<i64, DomainError> {
        Ok(self.0)
    }
}

/// A temporary state directory, removed on drop.
struct State(PathBuf);

impl State {
    /// What a clean stop leaves: the schema at this build's generation, the lease released.
    fn booted(tag: &str) -> State {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock after epoch")
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "stockctl-lots-{tag}-{}-{}-{nanos}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&path).expect("temporary state directory");
        let state = State(path);
        state
            .runtime(T0)
            .release_lease()
            .expect("a clean stop releases");
        state
    }

    fn db(&self) -> PathBuf {
        self.0.join("runtime.sqlite")
    }

    /// The runtime holding its writer lease (this process stands in for it).
    fn runtime(&self, now: i64) -> WriterConnection {
        sqlite::open_with_wal_at(
            &self.db(),
            WriterId::StockRuntime,
            sqlite::RUNTIME_DDL,
            sqlite::RUNTIME_SCHEMA_VERSION,
            sqlite::durability_for(WriterId::StockRuntime),
            now,
            LeasePolicy::DEFAULT,
        )
        .expect("the runtime opens")
    }

    fn raw(&self) -> Connection {
        Connection::open(self.db()).expect("open")
    }

    /// A lot's `position_state` row as the runner wrote it before the judgment layer's shape.
    fn lot(&self, position_id: &str, sidecar: &Value) {
        let state = json!({
            "instrument_id": "KR:005930",
            "pin": { "management_owner_strategy": "W01" },
            "phase": "OPEN",
        });
        self.raw()
            .execute(
                "INSERT INTO position_state (position_id, account_id, instrument_id, lot_id, \
                   applied_cursor, row_version, updated_at_ns, state_json, sidecar_json) \
                 VALUES (?1, 'KR-1', 'KR:005930', ?1, 3, 1, ?2, ?3, ?4)",
                params![position_id, T0, state.to_string(), sidecar.to_string()],
            )
            .expect("a lot arranged");
    }

    /// Every row: position id, row version, `updated_at_ns`, sidecar.
    fn rows(&self) -> Vec<(String, i64, i64, Value)> {
        let conn = self.raw();
        let mut stmt = conn
            .prepare(
                "SELECT position_id, row_version, updated_at_ns, sidecar_json FROM position_state \
                 ORDER BY position_id",
            )
            .expect("prepare");
        stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, i64>(2)?,
                r.get::<_, String>(3)?,
            ))
        })
        .expect("query")
        .map(|row| {
            let (id, version, at, sidecar) = row.expect("row");
            (
                id,
                version,
                at,
                serde_json::from_str(&sidecar).expect("json"),
            )
        })
        .collect()
    }

    /// The writer lease row's pid: 0 = released.
    fn lease_pid(&self) -> i64 {
        self.raw()
            .query_row("SELECT pid FROM writer_lease", [], |r| r.get(0))
            .expect("the lease row")
    }
}

impl Drop for State {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn candidate() -> CandidateId {
    CandidateId::new("KR:005930", "W01", "1.0.0", "SWING", Horizon::Weeks, 1).unwrap()
}

/// A V4 lot's older sidecar.
fn older(intent: &str, stage: LadderStage) -> Value {
    world::manage_sidecar(
        MarketId::Kr,
        &candidate(),
        intent,
        stage,
        ("2026-10-13", "2026-10-14", 2),
    )
}

/// A person's lot: the fields management keeps beside the machines must come through.
fn persons(intent: &str) -> Value {
    let mut old = older(intent, LadderStage::InitialRisk);
    old["origin"] = json!("HUMAN");
    old["protect_commands"] = json!({ "cmd-protect": "sell-1" });
    old
}

#[test]
fn check_writes_nothing_the_write_converts_every_lot_once_and_a_second_run_writes_nothing() {
    let state = State::booted("convert");
    let a = older("i-a", LadderStage::InitialRisk);
    let b = persons("i-b");
    state.lot("KR-1:lot-a", &a);
    state.lot("KR-1:lot-b", &b);
    let before = state.rows();

    let checked = migrate_memory(&state.db(), true, Some(T0 + 5), &At(T0 + 9)).expect("check");
    assert!(checked.check);
    assert_eq!((checked.written, checked.at_ns), (0, T0 + 5));
    assert_eq!(checked.generation, sqlite::RUNTIME_SCHEMA_VERSION);
    let outcomes: Vec<(&str, &str)> = checked
        .lots
        .iter()
        .map(|lot| (lot.position_id.as_str(), lot.outcome.as_str()))
        .collect();
    assert_eq!(
        outcomes,
        [("KR-1:lot-a", "CONVERTED"), ("KR-1:lot-b", "CONVERTED")]
    );
    assert_eq!(checked.lots[0].machines, ["exit", "pm"]);
    assert_eq!(state.rows(), before, "--check writes nothing");

    let written = migrate_memory(&state.db(), false, Some(T0 + 5), &At(T0 + 9)).expect("write");
    assert!(!written.check);
    assert_eq!(written.written, 2);
    assert_eq!(state.lease_pid(), 0, "the lease is released again");
    for ((id, version, at, sidecar), old) in state.rows().into_iter().zip([&a, &b]) {
        assert_eq!((version, at), (2, T0 + 5), "{id}");
        assert_eq!(&sidecar["legacy"], old, "{id}: the old document is kept");
        let memory: ManageMemory = serde_json::from_value(old.clone()).expect("reads");
        assert_eq!(
            sidecar,
            serde_json::to_value(&memory).expect("written"),
            "{id}: the runtime's own write"
        );
    }
    let person = &state.rows()[1].3;
    assert_eq!(person["origin"], "HUMAN");
    assert_eq!(
        person["protect_commands"],
        json!({ "cmd-protect": "sell-1" })
    );

    let line: Value =
        serde_json::from_str(&render(&Ok(written)).expect("line")).expect("one JSON line");
    assert_eq!(line["verb"], MIGRATE_MEMORY_VERB);
    assert_eq!(line["ok"], true);
    assert_eq!(line["written"], 2);

    let converted = state.rows();
    let again = migrate_memory(&state.db(), false, None, &At(T0 + 20)).expect("again");
    assert_eq!(again.written, 0, "idempotent");
    assert!(
        again
            .lots
            .iter()
            .all(|lot| lot.outcome == "ALREADY_CONVERTED")
    );
    assert_eq!(again.at_ns, T0 + 20, "the claim's instant by default");
    assert_eq!(state.rows(), converted, "nothing rewritten");
}

#[test]
fn one_lot_that_does_not_convert_refuses_the_whole_command_and_writes_nothing() {
    let state = State::booted("refuse");
    state.lot("KR-1:lot-a", &older("i-a", LadderStage::InitialRisk));
    state.lot("KR-1:lot-c", &older("i-c", LadderStage::Tp1Locked));
    let before = state.rows();
    for check in [true, false] {
        let outcome = migrate_memory(&state.db(), check, Some(T0), &At(T0 + 9));
        let Err(LotsError::Unconvertible { refused, report }) = &outcome else {
            panic!("refused: {outcome:?}");
        };
        assert_eq!(*refused, 1);
        assert_eq!(report.lots[0].outcome, "CONVERTED");
        assert_eq!(report.lots[1].outcome, "SIDECAR_UNREPRESENTABLE");
        assert!(report.lots[1].detail.is_some());
        let line: Value = serde_json::from_str(
            &render(&Err(LotsError::Unconvertible {
                refused: *refused,
                report: report.clone(),
            }))
            .expect("line"),
        )
        .expect("one JSON line");
        assert_eq!(line["ok"], false);
        assert_eq!(line["reason"], "SIDECAR_UNCONVERTIBLE");
        assert_eq!(line["lots"][1]["outcome"], "SIDECAR_UNREPRESENTABLE");
    }
    assert_eq!(state.rows(), before, "nothing was written");
    assert_eq!(
        state.lease_pid(),
        0,
        "the lease is released after a refusal"
    );
}

#[test]
fn a_missing_file_another_generation_a_held_lease_and_a_negative_instant_are_refused() {
    let code = |outcome: Result<stock_host::lots::MigrateMemoryReport, LotsError>| {
        outcome.expect_err("refused").code()
    };
    let missing = Path::new("C:/definitely/not/here/runtime.sqlite");
    assert_eq!(
        code(migrate_memory(missing, true, None, &At(T0))),
        "RUNTIME_DB_MISSING"
    );

    let state = State::booted("refusals");
    state.lot("KR-1:lot-a", &older("i-a", LadderStage::InitialRisk));
    assert_eq!(
        code(migrate_memory(&state.db(), false, Some(-1), &At(T0))),
        "USAGE"
    );
    state
        .raw()
        .pragma_update(None, "user_version", sqlite::RUNTIME_SCHEMA_VERSION - 1)
        .expect("stamped one generation back");
    for check in [true, false] {
        assert_eq!(
            code(migrate_memory(&state.db(), check, None, &At(T0))),
            "SCHEMA_GENERATION"
        );
    }
    state
        .raw()
        .pragma_update(None, "user_version", sqlite::RUNTIME_SCHEMA_VERSION)
        .expect("this build's generation again");
    let _held = state.runtime(T0 + 1);
    assert_eq!(
        code(migrate_memory(&state.db(), false, None, &At(T0 + 2))),
        "LEASE_HELD"
    );
}

#[test]
fn the_binary_prints_one_json_line_and_exits_one_unless_ok() {
    let run = |args: &[&str]| -> (i32, Vec<Value>) {
        let output = Command::new(STOCKCTL)
            .args(args)
            .output()
            .expect("stockctl runs");
        let stdout = String::from_utf8(output.stdout).expect("utf-8 stdout");
        let lines = stdout
            .lines()
            .map(|line| serde_json::from_str(line).unwrap_or_else(|_| panic!("not json: {line}")))
            .collect();
        (output.status.code().expect("exit code"), lines)
    };
    let state = State::booted("binary");
    state.lot("KR-1:lot-a", &older("i-a", LadderStage::InitialRisk));
    let db = state.db();
    let db = db.to_str().expect("a UTF-8 path");

    let (code, lines) = run(&["lots", "migrate-memory", "--runtime", db, "--check"]);
    assert_eq!((code, lines.len()), (0, 1), "{lines:?}");
    assert_eq!(lines[0]["verb"], MIGRATE_MEMORY_VERB);
    assert_eq!(lines[0]["ok"], true);
    assert_eq!(lines[0]["check"], true);
    assert_eq!(lines[0]["lots"][0]["outcome"], "CONVERTED");

    for args in [
        &["lots", "nope"][..],
        &["lots", "migrate-memory"][..],
        &[
            "lots",
            "migrate-memory",
            "--runtime",
            db,
            "--check",
            "--check",
        ][..],
        &["lots", "migrate-memory", "--runtime", db, "--at-ns", "soon"][..],
    ] {
        let (code, lines) = run(args);
        assert_eq!((code, lines.len()), (1, 1), "{args:?}: {lines:?}");
        assert_eq!(lines[0]["ok"], false);
        assert_eq!(lines[0]["reason"], "USAGE", "{args:?}");
    }
}
