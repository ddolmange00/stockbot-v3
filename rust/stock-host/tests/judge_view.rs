//! The judgment layer in `runtime.sqlite` (judgment-layer design §12-1 C, §14-2 G13; generation
//! 26):
//!
//! * a lot's sidecar in the judgment layer's shape — a document from before it reads exactly as
//!   it did, is written once in the new shape with the old document kept as `legacy`, and the
//!   fields management keeps beside the machines (a person's cancel mark, the lot's origin, the
//!   answers to protective commands) come through untouched; the install's conversion
//!   (`convert_sidecar`, `stockctl lots migrate-memory`) is that same write, checked both ways and
//!   idempotent; a memory the machines cannot carry refuses rather than being dropped;
//! * `judge_view`: a tick replaces an entity's rows in its own transaction — written, replaced,
//!   deleted — and a row outside the table's contract refuses the whole tick before anything is
//!   written; a restarted runner reads back what the commits stated.

#[path = "support/world.rs"]
mod world;

use serde_json::{Value, json};
use stock_domain::candidate::CandidateId;
use stock_domain::exec_mode::ExecutionMode;
use stock_domain::market::MarketId;
use stock_domain::scenario::Horizon;
use stock_execution::LotId;
use stock_host::composition::manage::{
    LotOrigin, ManageMemory, SIDECAR_ALREADY_CONVERTED, SIDECAR_CONVERTED, SIDECAR_JUDGE,
    SIDECAR_LEGACY, convert_sidecar,
};
use stock_host::execution::{
    CrashPoint, JudgeEntityKind, JudgeViewRow, JudgeViewSubject, PositionCommit, TickCommit,
};
use stock_host::service::HostError;
use stock_position::{
    LadderStage, PlannedLadder, PositionOpen, PositionState, Reservation, ReservationClass, Sleeve,
};
use stock_runtime::lifecycle::ServiceKind as K;
use world::*;

fn candidate() -> CandidateId {
    CandidateId::new("KR:005930", "W01", "1.0.0", "SWING", Horizon::Weeks, 1).unwrap()
}

/// A V4 lot's sidecar as the runner wrote it before the judgment layer's shape (the four open
/// Shadow lots' shape).
fn older_sidecar() -> Value {
    manage_sidecar(
        MarketId::Kr,
        &candidate(),
        "i-entry",
        LadderStage::InitialRisk,
        ("2026-10-13", "2026-10-14", 2),
    )
}

/// The same, with what §9-3 U8 and the protective commands keep beside the machines: a person's
/// cancel mark on an order, the lot opened by a person, a protective command's answer.
fn older_sidecar_with_a_persons_marks() -> Value {
    let mut old = older_sidecar();
    old["origin"] = json!("HUMAN");
    old["protect_commands"] = json!({ "cmd-protect": "sell-1" });
    old["buys"] = json!({
        "i-entry": {
            "state": "FILLED",
            "broker_order_id": null,
            "cancel_wanted": null,
            "cancel_sent": false,
            "reconciled_fills": [],
            "human": { "command_id": "cmd-cancel", "modify": true, "refused": false }
        }
    });
    old
}

#[test]
fn an_older_sidecar_reads_as_it_did_and_is_written_once_in_the_judgment_layers_shape() {
    let old = older_sidecar_with_a_persons_marks();
    let memory: ManageMemory = serde_json::from_value(old.clone()).expect("an older sidecar reads");
    assert_eq!(memory.origin(), LotOrigin::Human);
    let written = serde_json::to_value(&memory).expect("written");
    assert_eq!(
        written[SIDECAR_LEGACY], old,
        "the older document is kept as it was"
    );
    let machines: Vec<&str> = written[SIDECAR_JUDGE]["machines"]
        .as_object()
        .expect("the machines")
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(machines, ["exit", "pm"], "a V4 lot's machines");
    assert_eq!(
        written[SIDECAR_JUDGE]["machines"]["exit"]["state"],
        "Holding"
    );
    assert_eq!(
        written[SIDECAR_JUDGE]["machines"]["pm"]["values"]["sessions_seen"],
        2
    );
    for owned in ["stage", "sessions_seen", "entry_date", "last_session"] {
        assert!(written.get(owned).is_none(), "{owned} is the machines'");
    }
    // What management keeps beside the machines comes through as it is.
    assert_eq!(written["origin"], "HUMAN");
    assert_eq!(
        written["protect_commands"],
        json!({ "cmd-protect": "sell-1" })
    );
    assert_eq!(written["buys"], old["buys"]);
    assert_eq!(written["entry"], old["entry"]);
    assert_eq!(written["candidate_id"], old["candidate_id"]);

    let back: ManageMemory = serde_json::from_value(written.clone()).expect("reads back");
    assert_eq!(back, memory);
    assert_eq!(
        serde_json::to_value(&back).expect("again"),
        written,
        "the same memory is the same document"
    );
}

#[test]
fn an_older_sidecar_without_a_persons_marks_reads_as_before() {
    let old = older_sidecar();
    let memory: ManageMemory = serde_json::from_value(old.clone()).expect("reads");
    assert_eq!(memory.origin(), LotOrigin::Auto);
    let written = serde_json::to_value(&memory).expect("written");
    assert!(
        written.get("origin").is_none(),
        "AUTO is written by absence"
    );
    assert!(
        written.get("protect_commands").is_none(),
        "no command, no key"
    );
    assert_eq!(written[SIDECAR_LEGACY], old);
}

/// The install's conversion (`stockctl lots migrate-memory`): the older document splits and
/// rebuilds to exactly itself, the new one reads back to the same memory; the document it stores
/// is the runtime's own write; converting the stored result again is `ALREADY_CONVERTED`.
#[test]
fn the_install_conversion_is_the_runtimes_write_checked_both_ways_and_idempotent() {
    let old = older_sidecar_with_a_persons_marks();
    let conversion = convert_sidecar(&old).expect("converts");
    assert_eq!(conversion.outcome, SIDECAR_CONVERTED);
    assert_eq!(conversion.machines, ["exit", "pm"]);
    let memory: ManageMemory = serde_json::from_value(old).expect("reads");
    let document = conversion.document.expect("a document to store");
    assert_eq!(document, serde_json::to_value(&memory).expect("written"));

    let again = convert_sidecar(&document).expect("idempotent");
    assert_eq!(again.outcome, SIDECAR_ALREADY_CONVERTED);
    assert!(again.document.is_none(), "nothing to write");
    assert_eq!(again.machines, ["exit", "pm"]);
}

/// A memory the machines cannot carry (a take-profit stage the retired lattice left, K3) still
/// reads as the older document, and nothing drops it: the runtime's write keeps it in the older
/// document as it is (the containment, 6b15bc51c — no write, snapshot or tick refuses for one
/// lot's display shape; management escalates it once), and the install's conversion refuses
/// with the code the installer stops on.
#[test]
fn a_memory_the_machines_cannot_carry_refuses_and_is_never_dropped() {
    let old = manage_sidecar(
        MarketId::Kr,
        &candidate(),
        "i-entry",
        LadderStage::Tp1Locked,
        ("2026-10-13", "2026-10-14", 2),
    );
    let memory: ManageMemory = serde_json::from_value(old.clone()).expect("reads as before");
    let written = serde_json::to_value(&memory).expect("the write is contained, not refused");
    assert!(
        written.get(SIDECAR_JUDGE).is_none(),
        "the older document: {written}"
    );
    assert_eq!(written["stage"], "TP1_LOCKED", "its stage as it was");
    let again: ManageMemory = serde_json::from_value(written).expect("the write reads back");
    assert_eq!(again.stage(), LadderStage::Tp1Locked, "never dropped");
    let refused = convert_sidecar(&old).expect_err("the conversion refuses");
    assert_eq!(refused.code, "SIDECAR_UNREPRESENTABLE");
    let mystery = {
        let mut doc = serde_json::to_value(
            serde_json::from_value::<ManageMemory>(older_sidecar()).expect("reads"),
        )
        .expect("written");
        doc["mystery"] = json!(1);
        doc
    };
    assert!(
        serde_json::from_value::<ManageMemory>(mystery.clone()).is_err(),
        "an unknown field is refused, not dropped"
    );
    assert!(convert_sidecar(&mystery).is_err());
}

// ── judge_view ───────────────────────────────────────────────────────────────

const LOT: &str = "lot-jv";

fn position_id() -> String {
    format!("{ACCOUNT_KR}:{LOT}")
}

fn held_state() -> PositionState {
    PositionState::open(PositionOpen {
        pin: pin("W01"),
        instrument_id: instrument(),
        qty: qty(4),
        avg_price: price(PRICE),
        initial_stop: Some(price(950)),
        initial_risk_1r: money(500),
        ladder: PlannedLadder::empty(),
        sleeve: Sleeve::Swing,
        reservation: Reservation::new(ReservationClass::HardReserved, qty(4), price(PRICE))
            .unwrap(),
        opened_at_seq: ordering(1),
        clock_ns: 1_000,
    })
    .unwrap()
}

fn hash(digit: char) -> String {
    std::iter::repeat_n(digit, 64).collect()
}

fn row(machine: &str, state: &str, args: Value, at: i64) -> JudgeViewRow {
    JudgeViewRow {
        entity_kind: JudgeEntityKind::Lot,
        entity_id: position_id(),
        account_id: ACCOUNT_KR.to_owned(),
        instrument_id: instrument().as_str().to_owned(),
        machine: machine.to_owned(),
        state: state.to_owned(),
        state_args: args,
        memory: json!({ "values": { "sessions_seen": 2, "high_water": null }, "frozen": {}, "recorded": {} }),
        last: None,
        waiting: json!([]),
        table_hash: hash('a'),
        decided_at_ns: at,
    }
}

fn subject(rows: Vec<JudgeViewRow>) -> JudgeViewSubject {
    JudgeViewSubject {
        entity_kind: JudgeEntityKind::Lot,
        entity_id: position_id(),
        rows,
    }
}

/// One tick that commits `subjects`, with the lot itself when `with_position`.
fn commit(
    world: &mut World,
    with_position: bool,
    subjects: Vec<JudgeViewSubject>,
) -> Result<(), HostError> {
    let issued_seq = world.runtime().runner_state().unwrap().issued_seq;
    let now = world.tick();
    let positions = if with_position {
        vec![PositionCommit {
            position_id: position_id(),
            account_id: ACCOUNT_KR.into(),
            lot_id: LotId::new(LOT).unwrap(),
            state: held_state(),
            sidecar: older_sidecar(),
            applied_cursor: 0,
            expected_row_version: None,
        }]
    } else {
        Vec::new()
    };
    let tick = TickCommit {
        tick_seq: u64::try_from(now.monotonic_ns).unwrap(),
        issued_seq,
        journal: vec![json!({ "tick": "judge_view" })],
        positions,
        judge_view: subjects,
        ..TickCommit::default()
    };
    world
        .runtime()
        .commit_tick(tick, ExecutionMode::Shadow, now, CrashPoint::None)
        .map(|_| ())
}

fn stored(world: &mut World) -> Vec<JudgeViewRow> {
    world.runtime().runner_state().unwrap().judge_view
}

#[test]
fn a_tick_writes_replaces_and_deletes_an_entitys_judge_view_rows_in_its_own_transaction() {
    let mut world = World::new();
    let at = BASE_NS;
    let pm = row("pm", "Live", json!({}), at);
    let freeze = row(
        "gate.freeze",
        "Frozen",
        json!({ "source": "dart_list_poll", "filing": "20261014000123", "receipt_date": "2026-10-14" }),
        at,
    );
    commit(
        &mut world,
        true,
        vec![subject(vec![pm.clone(), freeze.clone()])],
    )
    .expect("the lot and its rows commit together");
    assert_eq!(
        stored(&mut world),
        vec![freeze.clone(), pm.clone()],
        "read back in machine order"
    );
    // The JSON columns are written with their keys sorted: one statement, one byte string.
    let args: String = world
        .db(K::Runtime)
        .query_row(
            "SELECT state_args_json FROM judge_view WHERE machine = 'gate.freeze'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(
        args,
        r#"{"filing":"20261014000123","receipt_date":"2026-10-14","source":"dart_list_poll"}"#
    );

    // A later tick restates the lot: its rows are replaced, a machine it no longer states goes.
    let cleared = row("gate.freeze", "Clear", json!({}), at + 10);
    commit(&mut world, false, vec![subject(vec![cleared.clone()])]).expect("restated");
    assert_eq!(stored(&mut world), vec![cleared]);

    // The tick that closes it deletes them.
    commit(&mut world, false, vec![subject(Vec::new())]).expect("deleted");
    assert!(stored(&mut world).is_empty());
}

#[test]
fn a_judge_view_row_outside_the_contract_refuses_the_whole_tick_and_writes_nothing() {
    let mut world = World::new();
    let at = BASE_NS;
    let pm = row("pm", "Live", json!({}), at);
    commit(&mut world, true, vec![subject(vec![pm.clone()])]).expect("the lot");
    let before = stored(&mut world);
    let contract = |result: Result<(), HostError>, label: &str| {
        assert!(
            matches!(result, Err(HostError::Contract(_))),
            "{label}: {result:?}"
        );
    };

    let mut unknown = subject(vec![pm.clone()]);
    unknown.entity_id = format!("{ACCOUNT_KR}:no-such-lot");
    unknown.rows[0].entity_id = unknown.entity_id.clone();
    contract(
        commit(&mut world, false, vec![unknown]),
        "a lot no position names",
    );
    contract(
        commit(
            &mut world,
            false,
            vec![subject(vec![pm.clone(), pm.clone()])],
        ),
        "two rows of one machine",
    );
    let mut upper = pm.clone();
    upper.table_hash = hash('A');
    contract(
        commit(&mut world, false, vec![subject(vec![upper])]),
        "an upper-case table hash",
    );
    let mut list_args = pm.clone();
    list_args.state_args = json!([]);
    contract(
        commit(&mut world, false, vec![subject(vec![list_args])]),
        "arguments that are no object",
    );
    let mut other = pm.clone();
    other.account_id = ACCOUNT_US.to_owned();
    contract(
        commit(&mut world, false, vec![subject(vec![other])]),
        "a row of another account",
    );
    let mut spelt = pm.clone();
    spelt.machine = "Zone Resist".to_owned();
    contract(
        commit(&mut world, false, vec![subject(vec![spelt])]),
        "a machine that is no table id",
    );
    contract(
        commit(
            &mut world,
            false,
            vec![subject(vec![pm.clone()]), subject(vec![pm.clone()])],
        ),
        "one entity twice",
    );
    assert_eq!(stored(&mut world), before, "nothing was written");
}

/// The `.rs` files under `dir`, recursively.
fn sources_under(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
    for entry in std::fs::read_dir(dir).expect("a source folder") {
        let path = entry.expect("an entry").path();
        if path.is_dir() {
            sources_under(&path, out);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            out.push(path);
        }
    }
}

/// FLOW-1018 §0-3 / §1-8: no decision reads `judge_view` — the judgment layer's display (a held
/// lot's setup signal reaches the decisions as catalogue atoms, never through the table). The
/// decision code — stock-judge and the host's `composition/manage/judge` — names neither the
/// table nor its rows, and keeps its traces write-only (`traces.record`): the rows the runner
/// reads back at a restart seed the display's traces (`ManageRuntime::seed_traces`), which no
/// decision reads.
#[test]
fn held_setup_signal_never_reads_judge_view() {
    let host = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut files = Vec::new();
    sources_under(&host.join("src/composition/manage/judge"), &mut files);
    sources_under(&host.join("../stock-judge/src"), &mut files);
    assert!(
        files.len() > 20,
        "the decision code was found: {}",
        files.len()
    );
    for file in &files {
        let text = std::fs::read_to_string(file).expect("a source file");
        for (n, line) in text.lines().enumerate() {
            let code = line.split("//").next().unwrap_or_default();
            let at = || format!("{}:{}: {line}", file.display(), n + 1);
            assert!(
                !code.to_ascii_lowercase().contains("judge_view") && !code.contains("JudgeViewRow"),
                "a decision names the display: {}",
                at()
            );
            assert!(
                !code.contains("traces.") || code.contains("traces.record("),
                "a decision reads its traces: {}",
                at()
            );
        }
    }
}
