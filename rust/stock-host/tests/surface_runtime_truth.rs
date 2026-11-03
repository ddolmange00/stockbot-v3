//! Stage-1 readiness §4.4 — the risk budget in use, today's realized P&L and
//! an open position's management state, read by the runner-source models from
//! ledgers the production writers filled.
//!
//! The fixture is `support/world.rs`'s two in-process services over one state
//! directory: a KR account opened with 100 000 KRW and a US account left flat.
//! On KR one 10-share entry fills in two parts (4 @ 1 000 fee 20, then 6 @
//! 1 000 fee 30), a protective exit sells 6 @ 960 fee 15, and the runner's
//! position state is committed for the 4 shares left with its frozen 1R of 500
//! (10 shares × (1 000 − 950)). Both processes then restart.
//!
//! By hand:
//!
//! ```text
//! realized   = 6×960 − 6×1 000 − 50×6/10 − 15          = −285
//! cash       = 100 000 − 10 050 + 5 760 − 15           = 95 695
//! deployed   = 4 000, open fee basis 20, reserved 0
//! capital    = cash + reserved + deployed              = 99 695
//! used       = 500 → floor(500×10 000 / 99 695)        = 50 bp
//! at stop    = 4 000 − 4×950 = 200 → floor(…)          = 20 bp
//! ```
//!
//! No valuation was published, so the account's mark-to-market NAV is
//! unknown (`MISSING`), never 0.

#[path = "support/world.rs"]
mod world;

use serde_json::{Value, json};
use stock_domain::candidate::CandidateId;
use stock_domain::exec_mode::ExecutionMode;
use stock_domain::human::EconomicBook;
use stock_domain::market::MarketId;
use stock_domain::numeric::Money;
use stock_domain::scenario::Horizon;
use stock_execution::{LotId, OrderEvent};
use stock_host::execution::{CrashPoint, PositionCommit, TickCommit};
use stock_host::surface_http::briefing::NameIndex;
use stock_host::surface_http::runtime::{self, RuntimeConfig, RuntimeRead};
use stock_position::{
    FillId, LadderStage, PlannedLadder, PositionOpen, PositionState, Purpose, Reservation,
    ReservationClass, Side, Sleeve,
};
use stock_runtime::event::EventId;
use stock_runtime::tape::{StepItem, StepKind};
use world::*;

const OPEN_KR: i64 = 100_000;
/// The poll's clock (µs): one second after the world's instants, the same
/// KST date (2023-11-15) as every fill.
const NOW_US: i64 = BASE_NS / 1_000 + 1_000_000;
/// The next KST day.
const NEXT_DAY_US: i64 = NOW_US + 24 * 3_600 * 1_000_000;

fn shadow_config(dir: &std::path::Path) -> std::path::PathBuf {
    let instrument = |id: &str, market: &str, symbol: &str| json!({"instrument_id": id, "venue_symbol": {"market": market, "symbol": symbol, "valid_from_ns": 0, "valid_to_ns": null}});
    let document = json!({
        "schema": "shadow_config.v1",
        "instruments": [instrument("KR:005930", "KR", "005930"), instrument("US:AAPL", "US", "AAPL")],
    });
    let path = dir.join("shadow_config.json");
    std::fs::write(&path, serde_json::to_vec_pretty(&document).unwrap()).unwrap();
    path
}

fn candidate_id() -> CandidateId {
    CandidateId::new("KR:005930", "W01", "1.0.0", "SWING", Horizon::Weeks, 1).unwrap()
}

/// The runner's `ManageMemory` sidecar of the held lot, built from the
/// owners' own serialized types.
fn sidecar() -> Value {
    let item = |kind: StepKind, seq: u64| {
        serde_json::to_value(
            StepItem::new(
                kind,
                format!("entry-{}", kind.code()),
                "c".repeat(64),
                ordering(seq),
                Vec::new(),
            )
            .unwrap(),
        )
        .unwrap()
    };
    json!({
        "market": serde_json::to_value(MarketId::Kr).unwrap(),
        "book": serde_json::to_value(EconomicBook::Shadow).unwrap(),
        "candidate_id": serde_json::to_value(candidate_id()).unwrap(),
        "entry": {
            "intent_id": "i-in",
            "candidate_item": item(StepKind::CandidateTransition, 1),
            "scenario_item": item(StepKind::ScenarioRevision, 2),
            "scenario_link": "link-entry",
            "root_facts": [serde_json::to_value(EventId::new("fact-entry").unwrap()).unwrap()],
            "filled": true,
        },
        "buys": {},
        "exits": {},
        "stage": serde_json::to_value(LadderStage::InitialRisk).unwrap(),
        "high_water": serde_json::to_value(price(1_010)).unwrap(),
        "first_fill_ns": BASE_NS,
        "sessions_seen": 1,
        "last_session": "2023-11-15",
        "entry_date": "2023-11-15",
        "atr_at_entry": null,
        "target_at_entry": null,
        "entry_structure_lo": serde_json::to_value(price(960)).unwrap(),
        "below_streak": 1,
        "last_bar_end_ns": null,
        "last_mutation_link": null,
        "breach_facts": [],
        "last_hold": null,
        "protect_commands": {},
        "deferred": [],
        "backoff": null,
        "ledger_behind": false,
        "reconcile_stuck": false,
        "contradicted": false,
        "closed": false,
    })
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

/// One tick that commits `state` and `sidecar` as the held position.
fn commit_position_with(world: &mut World, state: PositionState, sidecar: Value) {
    let seq = world.runtime().runner_state().unwrap().issued_seq;
    let now = world.tick();
    let tick = TickCommit {
        tick_seq: u64::try_from(now.monotonic_ns).unwrap(),
        issued_seq: seq,
        positions: vec![PositionCommit {
            position_id: format!("{ACCOUNT_KR}:lot-1"),
            account_id: ACCOUNT_KR.into(),
            lot_id: LotId::new("lot-1").unwrap(),
            state,
            sidecar,
            applied_cursor: 0,
            expected_row_version: None,
        }],
        ..TickCommit::default()
    };
    world
        .runtime()
        .commit_tick(tick, ExecutionMode::Shadow, now, CrashPoint::None)
        .unwrap();
}

fn fixture() -> World {
    fixture_with(held_state(), sidecar())
}

/// [`fixture`], committing `state` and `sidecar` as the runner's position.
fn fixture_with(state: PositionState, sidecar: Value) -> World {
    fixture_exiting_at(state, sidecar, 960)
}

/// [`fixture_with`], its protective exit of 6 filled at `exit` (fee 15).
fn fixture_exiting_at(state: PositionState, sidecar: Value, exit: i64) -> World {
    let mut world = World::new();
    let now = world.tick();
    world
        .runtime()
        .initialize_execution_account(&kr(), money(OPEN_KR), now)
        .unwrap();
    let now = world.tick();
    world
        .runtime()
        .initialize_execution_account(&us(), Money::new(1_500_000, 2).unwrap(), now)
        .unwrap();

    // Entry: 10 shares, filled in two parts.
    world.reconcile(ACCOUNT_KR, 0, Vec::new());
    let revision = world.account_revision(ACCOUNT_KR);
    let id = world
        .submit(plan(
            "W01",
            "i-in",
            "lot-1",
            &kr(),
            Side::Buy,
            10,
            Purpose::Add,
            revision,
            0,
            10,
        ))
        .unwrap();
    world.pump();
    let mut adapter = ScriptAdapter::new(vec![Ok(vec![
        OrderEvent::Ack,
        OrderEvent::Fill {
            fill_id: FillId::new("F-1").unwrap(),
            qty: qty(4),
            price: price(PRICE),
            fee: money(20),
        },
    ])]);
    world.drive(&id, &mut adapter).unwrap();
    world.pump();
    world.intake(
        &id,
        "second-fill",
        OrderEvent::Fill {
            fill_id: FillId::new("F-2").unwrap(),
            qty: qty(6),
            price: price(PRICE),
            fee: money(30),
        },
    );
    assert_eq!(world.local_qty(), 10);

    // Protective exit of 6 at `exit`.
    let mut exit = ScriptAdapter::filling_at("F-3", exit, 15);
    world.sell(
        "W01",
        "i-protect",
        "lot-1",
        6,
        Purpose::ProtectiveExit,
        &mut exit,
        20,
    );
    assert_eq!(world.local_qty(), 4);
    commit_position_with(&mut world, state, sidecar);
    world
}

fn config(world: &World) -> RuntimeConfig {
    RuntimeConfig {
        state_dirs: vec![world.dir.0.clone()],
        shadow_configs: vec![shadow_config(&world.dir.0)],
    }
}

fn auto(config: &RuntimeConfig, market: &str, now_us: i64) -> Value {
    let read = RuntimeRead::poll(config, now_us);
    runtime::auto(&read, market, &NameIndex::default()).data
}

/// The first lot `market`'s list names, as its drawer reads it (`ui.runtime_position.v1`): the
/// list row says who it is; its thesis, valuation, zone and capital actions are the drawer's
/// (DESK-1101-RUN P0-9).
fn lot(config: &RuntimeConfig, market: &str, now_us: i64) -> Value {
    let listed = auto(config, market, now_us);
    let id = listed["positions"][0]["position_id"]
        .as_str()
        .expect("a listed lot")
        .to_string();
    runtime::position(config, &NameIndex::default(), Some(&id), now_us, None)
        .unwrap()
        .0["position"]
        .clone()
}

fn gap_fields(data: &Value) -> Vec<String> {
    data["gaps"]
        .as_array()
        .unwrap()
        .iter()
        .map(|g| g["field"].as_str().unwrap().to_string())
        .collect()
}

#[test]
fn entry_partial_fill_protective_exit_and_restart_read_back_from_the_ledgers() {
    let mut world = fixture();
    let account = world.account(ACCOUNT_KR);
    assert!(account.conserved(), "{account:?}");
    assert_eq!(account.realized_pnl, -285);
    assert_eq!(account.cash, 95_695);
    assert_eq!(account.deployed, 4_000);
    assert_eq!(account.reserved, 0);

    let config = config(&world);
    let before = auto(&config, "KR", NOW_US);

    // The producer gaps are gone; the figures stand in their place.
    let gaps = gap_fields(&before);
    assert!(!gaps.contains(&"risk_budget_used".to_string()), "{gaps:?}");
    assert!(
        !gaps.contains(&"today_realized_pnl".to_string()),
        "{gaps:?}"
    );

    let risk = &before["risk_budget"];
    assert_eq!(risk["currency"], "KRW");
    assert_eq!(risk["basis"], "FROZEN_INITIAL_1R");
    assert_eq!(risk["positions"], 1);
    assert_eq!(risk["used"], "500");
    assert_eq!(risk["capital_base"], "99695");
    assert_eq!(risk["used_bp"], 50);
    assert_eq!(risk["at_stop_risk"], "200");
    assert_eq!(risk["at_stop_risk_bp"], 20);
    assert_eq!(risk["reference"]["per_name_1r_bp"], 50);
    // The account-level line is the flat policy's rate; both policies the runner knows are named
    // (a setup-type package's entry 1R is its frozen 1R, per position).
    assert_eq!(risk["reference"]["per_name_1r_basis"], "FLAT_POLICY_RATE");
    assert_eq!(
        risk["reference"]["per_name_1r_policies"],
        json!(["NAV_RISK_0P5PCT_V1", "SETUP_TYPE_RISK_TIERS_V1"])
    );
    assert_eq!(risk["reference"]["heat_warning_bp"], 600);
    assert_eq!(risk["reference"]["heat_warning_use"], "DISPLAY_ONLY");
    assert_eq!(risk["by_position"][0]["frozen_1r"], "500");
    // No runner valuation since generation 29: the ledger's figure at cost, said so.
    assert_eq!(risk["capital_base_basis"], "CASH_RESERVED_DEPLOYED_AT_COST");
    assert!(risk.get("capital_base_at_cost").is_none());
    assert_eq!(
        risk["blank_reason"],
        "러너가 사이징에 쓰는 자본 기준(증권사 주문 가능 현금(응답 뒤 매수분 차감) + 예약 + 종목별 증권사 평가액)은 틱마다 세우고 저장하지 않음 — 원장 원가 기준(현금+예약+투입)으로 표시"
    );

    // Today (KST 2023-11-15): the protective exit's realized P&L, net of the
    // released entry fee and the exit fee — the same figure the account row
    // carries, because it is the only SELL ever.
    // 2026-10-28: the account's `pnl` block (the P&L page's set) carries it.
    let today = &before["pnl"]["realized_today"];
    assert_eq!(today["session"], "2023-11-15", "{today}");
    assert_eq!(before["pnl"]["currency"], "KRW");
    assert_eq!(today["amount"], "-285");
    assert_eq!(today["sells"], 1);
    assert_eq!(today["blank_reason"], Value::Null);
    assert!(
        before.get("today_realized").is_none(),
        "the old producer is gone"
    );

    // The held position's management memory and its scenario link (its drawer's).
    let before_lot = lot(&config, "KR", NOW_US);
    let position = &before_lot;
    assert_eq!(position["initial_risk_1r"], "500");
    let thesis = &position["thesis"];
    assert_eq!(thesis["blank_reason"], Value::Null, "{thesis}");
    assert_eq!(thesis["memory"]["stage"], "INITIAL_RISK");
    assert_eq!(thesis["memory"]["entry_structure_lo"], "960");
    assert_eq!(thesis["memory"]["below_streak"], 1);
    assert_eq!(thesis["scenario"]["candidate_id"], candidate_id().as_str());
    assert_eq!(thesis["scenario"]["pinned_revision"], 3);
    // The candidate itself was never registered in this fixture: said so.
    assert_eq!(thesis["scenario"]["state"], Value::Null);
    assert!(thesis["scenario"]["blank_reason"].is_string());

    // No valuation was ever published: the NAV is unknown, not 0.
    assert_eq!(before["valuation"]["nav_mark"], Value::Null);
    assert_eq!(before["valuation"]["status"], "MISSING");
    assert_eq!(position["valuation"]["market_value"], Value::Null);

    // The next KST day: a real zero, not a blank.
    let next = auto(&config, "KR", NEXT_DAY_US);
    let next_today = &next["pnl"]["realized_today"];
    assert_eq!(next_today["session"], "2023-11-16");
    assert_eq!(next_today["amount"], "0");
    assert_eq!(next_today["sells"], 0);
    assert_eq!(next_today["blank_reason"], Value::Null);

    // Restart both processes: every figure is read back the same.
    world.restart_runtime();
    world.restart_execd();
    let after = auto(&config, "KR", NOW_US);
    assert_eq!(
        before["risk_budget"], after["risk_budget"],
        "risk_budget changed across a restart"
    );
    assert_eq!(
        before["pnl"]["realized_today"], after["pnl"]["realized_today"],
        "realized_today changed across a restart"
    );
    assert_eq!(
        before_lot["thesis"],
        lot(&config, "KR", NOW_US)["thesis"],
        "the thesis changed across a restart"
    );

    // The portfolio carries the same risk budget and thesis.
    let (portfolio, _) =
        runtime::portfolio::portfolio(&config, &NameIndex::default(), Some("KR"), NOW_US).unwrap();
    assert_eq!(portfolio["risk_budget"], before["risk_budget"]);
    assert_eq!(
        portfolio["holdings"][0]["thesis"]["memory"],
        before_lot["thesis"]["memory"]
    );
    // FIX-1025 E8: the portfolio no longer carries a contract-gap list.
    assert!(portfolio.get("gaps").is_none(), "{portfolio}");
}

/// 정민님 2026-10-27 ("체결 기록이 매도했으면 얼마 수익인지 아니면 손실인지 금액이랑 손익률"): the
/// account answer's SELL fill carries the realized P&L the ledger booked for it and its rate of
/// what the closed shares cost (6 × 1 000 + the 30 of entry fee released with them = 6 030) —
/// the fixture's exit at 960, a loss (5 760 − 6 000 − 30 − 15 = −285, −4.73 %), and the same
/// exit at 1 100, a gain (6 600 − 6 000 − 30 − 15 = 555, 9.20 %). A BUY carries none; a sell the
/// ledger never applied — execd's unattributed fill, a fill with no broker id — is blank with
/// why, never 0. 정민님 2026-11-03 ("tp1근처면 익절 평단 근처면 본절"): the sell's `outcome` is what it
/// came to under KR's ±0.50 % band — the loss 손절, the gain 익절 — and a sell without a realized
/// figure has none, with the same reason (never 손절 by default).
#[test]
fn a_sell_fill_carries_the_ledgers_realized_pnl_and_its_rate() {
    for (exit, realized, pct, outcome) in [
        (960, "-285", "-4.73", "STOP_LOSS"),
        (1_100, "555", "9.20", "TAKE_PROFIT"),
    ] {
        let world = fixture_exiting_at(held_state(), sidecar(), exit);
        let read = RuntimeRead::poll(&config(&world), NOW_US);
        let account = runtime::account(&read, "KR", &NameIndex::default()).data;
        let fills = account["fills"].as_array().unwrap();
        let sell = fills.iter().find(|f| f["side"] == "SELL").unwrap();
        assert_eq!(sell["realized"], realized, "{sell}");
        assert_eq!(sell["realized_basis"], "6030", "{sell}");
        assert_eq!(sell["realized_pct"], pct, "{sell}");
        assert_eq!(sell["outcome"], outcome, "{sell}");
        assert_eq!(sell["outcome_band_pct"], "0.50", "{sell}");
        assert_eq!(sell["price"], exit.to_string());
        assert_eq!(sell["restated"], Value::Null);
        assert_eq!(sell["restated_blank_reason"]["code"], "NOT_APPLICABLE");
        let buys: Vec<&Value> = fills.iter().filter(|f| f["side"] == "BUY").collect();
        assert_eq!(buys.len(), 2);
        for buy in buys {
            for cell in [
                "realized",
                "realized_pct",
                "realized_basis",
                "outcome",
                "outcome_band_pct",
            ] {
                assert_eq!(buy[cell], Value::Null, "{buy}");
                assert_eq!(
                    buy[format!("{cell}_blank_reason")]["code"],
                    "NOT_APPLICABLE"
                );
            }
        }
    }

    // Two sells execd holds that the ledger never applied: one it could not attribute, one the
    // broker gave no id.
    let world = fixture();
    let execution = rusqlite::Connection::open(world.dir.0.join("execution.sqlite")).unwrap();
    for (fill, broker, attribution) in [
        ("x-unattributed", Some("F-9"), "UNKNOWN_RECONCILED"),
        ("x-no-broker-id", None, "ORDER_ID"),
    ] {
        execution
            .execute(
                "INSERT INTO fills (fill_id, order_id, broker_fill_id, account_id, instrument_id,                  side, qty_raw, qty_scale, price_raw, price_scale, fee_raw, fee_scale,                  attribution, occurred_at_ns, ingested_at_ns)                  SELECT ?1, order_id, ?2, account_id, instrument_id, 'SELL', 1, 0, 990, 0, 3, 0,                  ?3, occurred_at_ns + 1, ingested_at_ns + 1 FROM fills WHERE broker_fill_id = 'F-3'",
                rusqlite::params![fill, broker, attribution],
            )
            .unwrap();
    }
    drop(execution);
    let read = RuntimeRead::poll(&config(&world), NOW_US);
    let account = runtime::account(&read, "KR", &NameIndex::default()).data;
    let fills = account["fills"].as_array().unwrap();
    let row = |id: &str| fills.iter().find(|f| f["fill_id"] == id).unwrap();
    for (id, words) in [
        ("x-unattributed", "주문에 귀속되지 않은 체결"),
        ("x-no-broker-id", "증권사 체결 번호가 없는 체결"),
    ] {
        let sell = row(id);
        for cell in [
            "realized",
            "realized_pct",
            "realized_basis",
            "outcome",
            "outcome_band_pct",
        ] {
            assert_eq!(sell[cell], Value::Null, "{sell}");
            let why = &sell[format!("{cell}_blank_reason")];
            assert_eq!(why["code"], "UNJUDGEABLE", "{sell}");
            assert!(why["text"].as_str().unwrap().contains(words), "{why}");
        }
    }
    // The applied sell still answers beside them.
    let applied = fills
        .iter()
        .find(|f| f["side"] == "SELL" && f["realized"].is_string())
        .unwrap();
    assert_eq!(applied["realized"], "-285");
}

#[test]
fn an_empty_book_is_no_positions_and_a_real_zero_not_a_gap() {
    let world = fixture();
    let config = config(&world);
    let us = auto(&config, "US", NOW_US);
    let risk = &us["risk_budget"];
    assert_eq!(risk["currency"], "USD");
    assert_eq!(risk["positions"], 0);
    assert_eq!(risk["used"], "0.00");
    assert_eq!(risk["used_bp"], 0);
    assert_eq!(risk["capital_base"], "15000.00");
    assert!(
        risk["blank_reason"]
            .as_str()
            .unwrap()
            .contains("열린 포지션 없음")
    );
    let today = &us["pnl"]["realized_today"];
    assert_eq!(us["pnl"]["currency"], "USD");
    assert_eq!(today["amount"], "0.00", "{today}");
    assert_eq!(today["sells"], 0);
    assert_eq!(us["positions"], json!([]));
    let gaps = gap_fields(&us);
    assert!(!gaps.contains(&"risk_budget_used".to_string()), "{gaps:?}");
}

#[test]
fn without_execds_fills_today_is_unknown_never_zero() {
    let mut world = fixture();
    let config = config(&world);
    // execd's file gone (its process stopped first, so the file is free).
    drop(world.execd.take());
    let path = world.dir.0.join("execution.sqlite");
    std::fs::remove_file(&path).unwrap();
    for suffix in ["-wal", "-shm"] {
        let _ = std::fs::remove_file(world.dir.0.join(format!("execution.sqlite{suffix}")));
    }
    let kr = auto(&config, "KR", NOW_US);
    let today = &kr["pnl"]["realized_today"];
    // Without execd's fill notices the day of a named SELL is not known: blank, with why (the
    // P&L page's own code).
    assert_eq!(today["amount"], Value::Null, "{today}");
    assert_eq!(today["sells"], Value::Null, "{today}");
    assert_eq!(
        today["blank_reason"]["reason_code"]
            .as_str()
            .map(|code| code.starts_with("DESK_PNL_REALIZED_UNDATED")),
        Some(true),
        "{today}"
    );
    // The risk budget needs no execution file.
    assert_eq!(kr["risk_budget"]["used"], "500");
}

/// Desk <-> runner parity (2026-10-11, item 3): a held lot's management view
/// carries what the runner keeps beside the reducer — the §4-1 re-arm ledger
/// (each leg's sent day, the cancelled end of one, the Horizon, why re-arming
/// is over) and the LIVE-12 capital-action flags — and the position row the
/// reducer's applied rebase (a 2-for-1 split, provisional until the broker
/// shows 8 shares). All as the runner's own serialized types state them; a lot
/// none of it reached states none.
#[test]
fn a_lot_states_its_re_arm_ledger_capital_action_flags_and_rebase() {
    use stock_domain::quality::Quality;
    use stock_domain::time::{Deadline, DeadlineClass, MissPolicy};
    use stock_position::{
        HoldPolicy, PolicyContext, PositionEvent, PromotionGate, reduce_position,
    };

    let ctx = PolicyContext::new(
        Quality::Healthy,
        Deadline::new(
            500,
            DeadlineClass::PmProtection,
            MissPolicy::FallbackProtection,
        )
        .unwrap(),
        PromotionGate::blocked(),
    )
    .unwrap();
    let split = PositionEvent::CorporateAction {
        ordering: ordering(5),
        action_id: "massive_ca:split:005930:e0".to_string(),
        revision: 0,
        ex_date: 19_677, // 2023-11-16
        qty_num: 2,
        qty_den: 1,
    };
    let rebased = reduce_position(&held_state(), &split, &ctx, &HoldPolicy)
        .unwrap()
        .next;
    let mut memory = sidecar();
    memory["ladder"] = json!({
        "main_intent": "i-main",
        "main_filled": false,
        "main_settled": false,
        "exit_wanted": false,
        "horizon_ns": BASE_NS + 10 * 86_400_000_000_000,
        "leg_sent_on": {"i-leg2": "2023-11-15", "i-leg3": "2023-11-15"},
        "leg_ended_at": {"i-leg2": BASE_NS + 3_600_000_000_000},
        "rearm_off": "KILL",
    });
    memory["ca_refused"] = json!(true);
    memory["ca_suspect_since"] = json!(BASE_NS + 1_800_000_000_000);

    let world = fixture_with(rebased, memory);
    let data = lot(&config(&world), "KR", NOW_US);
    let position = &data;
    let m = &position["thesis"]["memory"];
    assert_eq!(
        position["thesis"]["blank_reason"],
        Value::Null,
        "{position}"
    );
    let legs = m["ladder_legs"].as_array().unwrap();
    assert_eq!(legs.len(), 2, "{m}");
    assert_eq!(legs[0]["intent_id"], "i-leg2");
    assert_eq!(legs[0]["sent_on"], "2023-11-15");
    assert!(legs[0]["ended_at"].is_string(), "{m}");
    assert_eq!(legs[1]["intent_id"], "i-leg3");
    assert_eq!(legs[1]["ended_at"], Value::Null);
    assert!(m["ladder_horizon"].is_string());
    assert_eq!(m["rearm_off"], "KILL");
    assert_eq!(m["ca_refused"], true);
    assert!(m["ca_suspect_since"].is_string());
    let actions = position["capital_actions"].as_array().unwrap();
    assert_eq!(actions.len(), 1, "{position}");
    assert_eq!(actions[0]["action_id"], "massive_ca:split:005930:e0");
    assert_eq!(actions[0]["ex_date"], "2023-11-16");
    assert_eq!(actions[0]["qty_factor"], "2/1");
    assert_eq!(actions[0]["status"], "PROVISIONAL");
    assert_eq!(actions[0]["corrections"], 0);

    // The plain fixture's lot: no ladder, no flag, no rebase.
    let world = fixture();
    let data = lot(&config(&world), "KR", NOW_US);
    let position = &data;
    let m = &position["thesis"]["memory"];
    assert_eq!(m["ladder_legs"], json!([]));
    assert_eq!(m["ladder_horizon"], Value::Null);
    assert_eq!(m["rearm_off"], Value::Null);
    assert_eq!(m["ca_refused"], false);
    assert_eq!(m["ca_suspect_since"], Value::Null);
    assert_eq!(position["capital_actions"], json!([]));
}

/// §15 (TRADING-PIPELINE §12-D 9): a held lot's row states its scenario now — the zone
/// machine's revision with its X, H and bands — or the entry's revision and why no zone record
/// exists yet; the thesis states the runner's record; every blank of both says why (SB-52).
#[test]
fn a_lot_states_its_scenario_now_and_its_zone_machine() {
    let band = |at_ns: i64| {
        json!({
            "lo": serde_json::to_value(price(1_000)).unwrap(),
            "hi": serde_json::to_value(price(1_020)).unwrap(),
            "id": "res-1",
            "at_ns": at_ns,
        })
    };
    let mut memory = sidecar();
    // Entry X 960 / H 950 (cushion 10); the band [1000, 1020] broke: X' 995, H' 985.
    memory["entry_structure_lo"] = serde_json::to_value(price(995)).unwrap();
    memory["zone"] = json!({
        "rev": 2,
        "cushion": 10,
        "broken": band(BASE_NS + 3_600_000_000_000),
        "last": band(BASE_NS + 3_600_000_000_000),
        "pending_add": "PM_ADD_ZONE_BREAKOUT",
        "m5_close_over_hi": true,
    });
    let world = fixture_with(held_state(), memory);
    let data = lot(&config(&world), "KR", NOW_US);
    let position = &data;
    assert_eq!(position["scenario_revision_now"], 2, "{position}");
    assert_eq!(position["scenario_revision_now_basis"], "ZONE_MACHINE");
    let zone = &position["zone"];
    assert_eq!(zone["rev"], 2);
    assert_eq!(zone["x"], "995");
    assert_eq!(zone["h"], "985");
    assert_eq!(zone["support"]["id"], "res-1");
    assert_eq!(zone["support"]["lo"], "1000");
    assert!(zone["support"]["broke_at"].is_string(), "{zone}");
    assert_eq!(
        zone["support"]["strength_milli_blank_reason"]["code"],
        "NOT_APPLICABLE"
    );
    assert_eq!(zone["watch"], Value::Null);
    assert_eq!(zone["watch_blank_reason"]["code"], "NOT_APPLICABLE");
    assert_eq!(zone["pending_add"], "PM_ADD_ZONE_BREAKOUT");
    assert_eq!(zone["m5_close_over_hi"], true);
    for (name, block) in [("zone", zone), ("thesis", &position["thesis"])] {
        let unreasoned = stock_host::surface_http::blank::reasonless_nulls(block);
        assert!(
            unreasoned.is_empty(),
            "{name}: null without a reason at {unreasoned:?}"
        );
    }
    // The fixture's record leaves the entry ATR and target blank: the thesis says why.
    let thesis = &position["thesis"]["memory"];
    assert_eq!(thesis["atr_at_entry"], Value::Null);
    assert_eq!(
        thesis["atr_at_entry_blank_reason"]["code"],
        "NOT_APPLICABLE"
    );

    // The plain lot: the machine has made no decision of it yet — the entry's revision,
    // and why there is no zone record (held, with X and H).
    let world = fixture();
    let data = lot(&config(&world), "KR", NOW_US);
    let position = &data;
    assert_eq!(position["scenario_revision_now_basis"], "ENTRY_PIN");
    assert_eq!(
        position["scenario_revision_now"],
        position["scenario_revision"]
    );
    assert_eq!(position["zone"], Value::Null);
    assert_eq!(
        position["zone_blank_reason"]["code"], "NOT_READY",
        "{position}"
    );
}
