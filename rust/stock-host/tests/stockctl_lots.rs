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
use stock_domain::sqlite::migrate::{self as migrations, DbKind};
use stock_domain::sqlite::{self, LeaseClock, LeasePolicy, WriterConnection, WriterId};
use stock_host::composition::manage::ManageMemory;
use stock_host::lots::{LotsError, MIGRATE_MEMORY_VERB, migrate_memory, render};
use stock_position::LadderStage;

const STOCKCTL: &str = env!("CARGO_BIN_EXE_stockctl");
const T0: i64 = 1_758_400_000_000_000_000;

/// `runtime.sqlite` and its lease as generation 1 committed them (`stock-domain`'s goldens' own
/// fixtures): the chain the live file came up.
const LEASE_V1: &str = include_str!("../../stock-domain/tests/fixtures/lease_v1.sql");
const RUNTIME_V1: &str = include_str!("../../stock-domain/tests/fixtures/runtime_v1.sql");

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
        let state = State::empty(tag);
        state
            .runtime(T0)
            .release_lease()
            .expect("a clean stop releases");
        state
    }

    /// An empty state directory.
    fn empty(tag: &str) -> State {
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
        State(path)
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

/// The rehearsal on a live-shaped file (the runtime.sqlite migration rules: the chain path and a
/// live-shaped copy): a file that came up the chain to generation 25 — the live file's — holding
/// the open Shadow lots' shape (V4 lots, a person's among them) is opened by this build's runtime, which
/// migrates it 25 → 26 → 27 in one migration (`judge_view` added, empty), and then its lots
/// convert: `--check`, the write, a second run that writes nothing — and each converted sidecar
/// reads back to the memory its older one read as.
#[test]
fn a_live_shaped_generation_25_file_migrates_and_its_lots_convert_once() {
    let state = State::empty("live-shaped");
    {
        let mut conn = Connection::open(state.db()).expect("create");
        let mode: String = conn
            .query_row("PRAGMA journal_mode = WAL", [], |r| r.get(0))
            .expect("wal");
        assert_eq!(mode.to_lowercase(), "wal");
        conn.execute_batch(LEASE_V1)
            .expect("generation-1 lease DDL");
        conn.execute_batch(RUNTIME_V1).expect("generation-1 DDL");
        conn.execute(
            "INSERT INTO writer_lease \
               (lease_id, writer, pid, lease_token, acquired_at_unix_s, heartbeat_unix_s) \
             VALUES ('singleton', 'STOCK_RUNTIME', ?1, 1, 1700000000, 1700000000)",
            [i64::from(std::process::id())],
        )
        .expect("a long-expired generation-1 lease");
        conn.execute_batch("PRAGMA user_version = 1")
            .expect("generation 1");
        migrations::migrate(&mut conn, DbKind::Runtime, 1, 25).expect("up the chain to 25");
    }
    let lots = [
        (
            "KR-SHADOW-1:000815-lot",
            older("i-000815", LadderStage::InitialRisk),
        ),
        (
            "KR-SHADOW-1:005830-lot",
            older("i-005830", LadderStage::InitialRisk),
        ),
        ("KR-SHADOW-1:030000-lot", persons("i-030000")),
        (
            "KR-SHADOW-1:090430-lot",
            older("i-090430", LadderStage::InitialRisk),
        ),
    ];
    for (id, sidecar) in &lots {
        state.lot(id, sidecar);
    }

    // The runtime's own open migrates the file to this build's generation.
    state
        .runtime(T0)
        .release_lease()
        .expect("the runtime migrates and stops");
    let (generation, judge_rows): (i64, i64) = state
        .raw()
        .query_row(
            "SELECT (SELECT user_version FROM pragma_user_version), \
                    (SELECT count(*) FROM judge_view)",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .expect("read");
    assert_eq!(
        (generation, judge_rows),
        (sqlite::RUNTIME_SCHEMA_VERSION, 0)
    );

    let checked = migrate_memory(&state.db(), true, Some(T0 + 1), &At(T0 + 2)).expect("check");
    assert_eq!(checked.lots.len(), 4);
    assert!(checked.lots.iter().all(|lot| lot.outcome == "CONVERTED"));
    let written = migrate_memory(&state.db(), false, Some(T0 + 1), &At(T0 + 2)).expect("write");
    assert_eq!(written.written, 4);
    for ((id, version, _, sidecar), (_, old)) in state.rows().into_iter().zip(&lots) {
        assert_eq!(version, 2, "{id}");
        let before: ManageMemory = serde_json::from_value(old.clone()).expect("the older reads");
        let after: ManageMemory = serde_json::from_value(sidecar).expect("the converted reads");
        assert_eq!(
            after, before,
            "{id}: the same memory, the older document kept as legacy"
        );
    }
    let again = migrate_memory(&state.db(), false, None, &At(T0 + 3)).expect("again");
    assert_eq!(again.written, 0);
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

// ── rollback-memory (safety audit 2 HIGH 1, lead decision 10-18 (a)) ─────────────────────────

fn price(raw: i64) -> Value {
    json!({ "raw": raw, "scale": 0 })
}

/// `flat` (an older document, the profile unit's fields at its top level) as the profile build
/// stores it: the judgment layer's shape, `legacy` = what the install kept.
fn stored_by_the_profile_build(flat: &Value, legacy: &Value) -> Value {
    let (judge, rest) = stock_judge::migrate::from_manage_memory(flat).expect("splits");
    let mut doc = rest;
    doc["judge"] = serde_json::to_value(&judge).expect("judge");
    doc["legacy"] = legacy.clone();
    doc
}

/// Lead int75 B (safety recheck MEDIUM, 10-19): a lot keeping a person's stop line above its
/// stop is refused by the rollback (`SIDECAR_ROLLBACK_STOP_LINES`, the lines named) — the build
/// before keeps one stop, so the line's shares would fall back to the lot's; once the lot's stop
/// is raised to the highest line, the ticket goes and the lot rolls back.
#[test]
fn rollback_refuses_a_stop_line_above_the_lots_stop() {
    use stock_domain::numeric::Price;
    use stock_host::composition::manage::{SIDECAR_ROLLBACK_STOP_LINES, rollback_sidecar};

    let old = older("i-t", LadderStage::InitialRisk);
    let memory: ManageMemory = serde_json::from_value(old).expect("reads");
    let mut lined = serde_json::to_value(&memory).expect("writes");
    let qty = |raw: i64| json!({ "raw": raw, "scale": 0 });
    lined["ticket"] = json!({
        "stops": [
            { "price": price(68_000), "qty": qty(20) },
            { "price": price(65_000), "qty": qty(20) },
        ]
    });
    let stop = |raw: i64| Ok(Some(Price::new(raw, 0).expect("price")));
    let refused = rollback_sidecar(&lined, stop(65_000)).expect_err("a line above the stop");
    assert_eq!(
        refused.code, SIDECAR_ROLLBACK_STOP_LINES,
        "{}",
        refused.detail
    );
    assert!(refused.detail.contains("68000x20"), "{}", refused.detail);
    let raised = rollback_sidecar(&lined, stop(68_000)).expect("the stop raised: rolls back");
    assert_eq!(raised.outcome, "ROLLED_BACK");
    assert!(
        raised
            .document
            .as_ref()
            .is_some_and(|document| document.get("ticket").is_none()),
        "{:?}",
        raised.document
    );
}

/// `rollback-memory`: a lot the profile build left with its profile, band episode, surge, rebuy
/// watch and a band rejection's decided take-profit rolls back to exactly the document the build
/// before it wrote for that lot (the old fixture through today's conversion) — the decided
/// take-profit named as lost; a day lot's `Lined` TP1 becomes `Waived`; a lot without the unit's
/// state is `NOTHING_TO_ROLL_BACK`; `--check` writes nothing, the write commits once, a second
/// run writes nothing; a profile code left where no rule takes it out refuses the lot.
#[test]
fn rollback_takes_the_profile_units_state_out_to_the_build_before() {
    use stock_host::composition::manage::{SIDECAR_ROLLBACK_LEFTOVER, rollback_sidecar};
    use stock_host::lots::{Conversion, ROLLBACK_MEMORY_VERB, render_as, rollback_memory};

    let old = older("i-r", LadderStage::InitialRisk);
    // The build before the profile unit: the old fixture read and written by today's binary.
    let memory: ManageMemory = serde_json::from_value(old.clone()).expect("reads");
    let before = serde_json::to_value(&memory).expect("writes");
    assert!(before.get("judge").is_some() && before["legacy"] == old);

    let mut flat = old.clone();
    flat["x_exit"] = json!("EXIT_BAND_REJECT_TAKE_PROFIT");
    flat["profile"] = json!({
        "profile": "SWING", "family": "BREAKOUT", "grade": "A", "story_ppm": 612_000,
        "story_session": 20_261_016, "source": "FIRST_BAR", "set_at_ns": 200
    });
    flat["band"] =
        json!({ "last_judged_end_ns": 900, "passed": [price(10_400)], "reject_due": true });
    flat["day_surge"] = json!({
        "at_ns": 300, "close": price(11_000), "prior_close": price(10_000), "atr": price(400)
    });
    // G2 safety audit 2 LOW ⑤: the raise guard's episode mark goes too.
    flat["unjudged"] = json!({ "RAISE:AT_OR_OVER_PRICE": 300 });
    // G2 strategy audit L2: a day lot's intraday climax latch goes with the unit's state too.
    flat["day_climax"] = json!({
        "bar_end_ns": 800, "low": price(10_700), "atr": price(60), "volume": 9_000,
        "expected": 2_500, "basis": "TOD_RVOL", "at_ns": 800
    });
    flat["rebuy"] = json!({
        "exit_price": price(10_900), "exit_day": 20_261_016, "until_day": 20_261_023,
        "grade": "A", "band_lo": price(11_000), "band_hi": price(11_200), "armed_at_ns": 900
    });
    let profiled = stored_by_the_profile_build(&flat, &old);
    assert_eq!(
        profiled["judge"]["machines"]["exit"]["state"],
        "BandRejected"
    );

    let rolled = rollback_sidecar(&profiled, Ok(None)).expect("rolls back");
    assert_eq!(rolled.outcome, "ROLLED_BACK");
    assert_eq!(
        rolled.document.as_ref(),
        Some(&before),
        "exactly the build before's document of the lot"
    );
    assert!(
        rolled
            .changes
            .iter()
            .any(|change| change.contains("decided whole-lot take-profit is lost")),
        "{:?}",
        rolled.changes
    );
    assert!(
        rolled
            .changes
            .iter()
            .any(|change| change.starts_with("day_climax dropped")),
        "{:?}",
        rolled.changes
    );

    let mut lined = old.clone();
    // LOW ⑥: with its line sale's retry latch.
    lined["tp"] = json!({
        "state": "Lined", "tp1": price(11_000), "tp2": price(12_000), "line_sale": true
    });
    let lined = stored_by_the_profile_build(&lined, &old);
    assert_eq!(lined["judge"]["machines"]["pm.tp1"]["state"], "Lined");
    let waived = rollback_sidecar(&lined, Ok(None)).expect("rolls back");
    let document = waived.document.expect("a document");
    assert_eq!(document["judge"]["machines"]["pm.tp1"]["state"], "Waived");
    assert!(
        document["judge"]["machines"]["pm.tp1"]["frozen"]["tp"]
            .get("line_sale")
            .is_none(),
        "{document}"
    );
    serde_json::from_value::<ManageMemory>(document).expect("reads back");

    assert_eq!(
        rollback_sidecar(&before, Ok(None)).expect("reads").outcome,
        "NOTHING_TO_ROLL_BACK"
    );

    let mut stray = profiled.clone();
    stray["last_mutation_link"] = json!("PM_PROFILE_SET");
    let refused = rollback_sidecar(&stray, Ok(None)).expect_err("a leftover");
    assert_eq!(
        refused.code, SIDECAR_ROLLBACK_LEFTOVER,
        "{}",
        refused.detail
    );

    let state = State::booted("rollback");
    state.lot("KR-1:lot-a", &profiled);
    state.lot("KR-1:lot-b", &before);
    let rows = state.rows();
    let checked = rollback_memory(&state.db(), true, Some(T0 + 5), &At(T0 + 9)).expect("check");
    let outcomes: Vec<&str> = checked
        .lots
        .iter()
        .map(|lot| lot.outcome.as_str())
        .collect();
    assert_eq!(outcomes, ["ROLLED_BACK", "NOTHING_TO_ROLL_BACK"]);
    assert_eq!(state.rows(), rows, "--check writes nothing");
    let written = rollback_memory(&state.db(), false, Some(T0 + 5), &At(T0 + 9)).expect("write");
    assert_eq!(written.written, 1);
    assert_eq!(state.lease_pid(), 0, "the lease is released again");
    let after = state.rows();
    assert_eq!((after[0].1, after[0].2, &after[0].3), (2, T0 + 5, &before));
    let line: Value =
        serde_json::from_str(&render_as(Conversion::Rollback, &Ok(written)).expect("line"))
            .expect("one JSON line");
    assert_eq!(line["verb"], ROLLBACK_MEMORY_VERB);
    let again = rollback_memory(&state.db(), false, None, &At(T0 + 20)).expect("again");
    assert_eq!(again.written, 0, "idempotent");
}
