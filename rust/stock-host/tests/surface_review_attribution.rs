//! `plan/UI.md` §18.1 — `ui.runtime_review_attribution.v1` over a state
//! directory the production writers filled (`support/world.rs`).
//!
//! The ledger: four KR lots of `S04_SWING_BREAKOUT` on one instrument, bought
//! and sold through the whole execution path under pins whose entry decision
//! is the runner's `entry:<candidate_id>@<ns>` and whose sells carry the
//! runner's exit ids `pm:<lot>:<cause>:<ns>` — an initial stop, TP1 then the
//! break-even stop, a time stop and a manual protective sell — their position
//! states, their candidates (discovered on three breakout days of the bars
//! below) and two candidates that never filled, two refusals (one labelled
//! with a forward outcome), and a US account left flat.
//!
//! Bars come from a test [`BarSource`]: a quiet base, three 52-week breakouts
//! (2023-11-08 · 11-10 · 11-14), the fill day 11-15 and ten sessions after —
//! the detector of each candidate is recomputed from them with the runner's
//! own breakout derivation. The goldens (`runtime_review_attribution_{kr,us,all}`)
//! feed the desk's FIXTURE mode; `STOCK_HOST_UPDATE_GOLDEN=1` rewrites them.

#[path = "support/world.rs"]
mod world;

#[path = "support/legacy_repo.rs"]
mod legacy_repo;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use chrono::{Datelike, NaiveDate};
use serde_json::{Value, json};
use stock_data::bar::Bar;
use stock_data::calendar::{MarketCalendar, TradingDaySet};
use stock_domain::candidate::{CandidateId, CandidateState, CandidateTerminalReason};
use stock_domain::discovery::DiscoveryAxis;
use stock_domain::entry::EntryState;
use stock_domain::exec_mode::ExecutionMode;
use stock_domain::human::{ActionActor, ActionProvenance, EconomicBook};
use stock_domain::instrument::InstrumentId;
use stock_domain::market::MarketId;
use stock_domain::numeric::{Money, Price};
use stock_domain::package::PositionPin;
use stock_domain::quality::Quality;
use stock_domain::scenario::{
    Horizon, Invalidation, InvalidationKind, ScenarioCoordinates, ScenarioEnvelope,
};
use stock_domain::time::Pit4;
use stock_execution::{IntentId, LotId, StrategyId, StrategyIntent, TimeInForce};
use stock_host::execution::{
    CandidateCommit, CrashPoint, ExecutionPlan, PositionCommit, TickCommit,
};
use stock_host::legacy_import::Importer;
use stock_host::surface_http::briefing::NameIndex;
use stock_host::surface_http::runtime::RuntimeConfig;
use stock_host::surface_http::runtime::attribution::{self, BarSource, MarketBars};
use stock_position::{
    PlannedLadder, PositionOpen, PositionState, Purpose, Reservation, ReservationClass, Side,
    Sleeve,
};
use stock_runtime::no_trade::{Counterfactual, NoTradeReason, NoTradeRecord, NoTradeRecordDraft};
use stock_runtime::trial::PackagePin;
use stock_strategy::ir::RawIdentity;
use stock_strategy::lifecycle::{
    CandidateRecordWire, CandidateRegistry, DiscoverySignal, OrderMark,
};
use world::*;

const HOUR: i64 = 3_600_000_000_000;
const S04: &str = "S04_SWING_BREAKOUT";
const SCOPE: &str = "D1_BREAKOUT";
const INSTRUMENT: &str = "KR:005930";

fn date(y: i32, m: u32, d: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(y, m, d).unwrap()
}

fn utc(d: NaiveDate, hour: u32, minute: u32) -> i64 {
    d.and_hms_opt(hour, minute, 0)
        .unwrap()
        .and_utc()
        .timestamp_nanos_opt()
        .unwrap()
}

/// A breakout day's session end (KR 15:30 KST = 06:30 UTC): the detection
/// instant the runner's candidate carries as its `occurred_at_ns`.
fn session_end(d: NaiveDate) -> i64 {
    utc(d, 6, 30)
}

fn calendar() -> TradingDaySet {
    let (first, last) = (date(2022, 1, 1), date(2024, 12, 31));
    let open: BTreeSet<NaiveDate> = first
        .iter_days()
        .take_while(|d| *d <= last)
        .filter(|d| d.weekday().num_days_from_monday() < 5)
        .collect();
    TradingDaySet::kr(open, (first, last), "attribution-golden").unwrap()
}

/// Weekday bars of `KR:005930` labelled 09:00 KST: a quiet base under 1 000,
/// three breakouts to new 52-week highs, the fill day and what followed.
fn bars() -> Vec<Bar> {
    let p = |raw| Price::new(raw, 0).unwrap();
    let special: BTreeMap<NaiveDate, (i64, i64, i64, i64, i64)> = BTreeMap::from([
        (date(2023, 11, 8), (996, 1_008, 995, 1_005, 300_000)),
        (date(2023, 11, 9), (1_000, 1_006, 998, 1_002, 1_000)),
        (date(2023, 11, 10), (1_003, 1_015, 1_001, 1_012, 300_000)),
        (date(2023, 11, 13), (1_010, 1_014, 1_006, 1_011, 1_000)),
        (date(2023, 11, 14), (1_012, 1_025, 1_010, 1_022, 300_000)),
        (date(2023, 11, 15), (1_000, 1_030, 940, 960, 1_000)),
        (date(2023, 11, 16), (960, 1_008, 955, 1_000, 1_000)),
    ]);
    let mut out = Vec::new();
    let mut i = 0_i64;
    for d in date(2022, 9, 1)
        .iter_days()
        .take_while(|d| *d <= date(2023, 11, 29))
    {
        if d.weekday().num_days_from_monday() >= 5 {
            continue;
        }
        let (o, h, l, c, v) = special.get(&d).copied().unwrap_or_else(|| {
            if d < date(2023, 11, 8) {
                let w = i % 5;
                (995 + w, 1_000, 990, 996 + w, 1_000)
            } else {
                (1_000, 1_020, 995, 1_010, 1_000)
            }
        });
        out.push(Bar::new(utc(d, 0, 0), p(o), p(h), p(l), p(c), v).unwrap());
        i += 1;
    }
    out
}

/// The test's bars: `KR:005930` only — every other instrument has none.
struct Fixed_;

impl BarSource for Fixed_ {
    fn load(&self, market: MarketId, instruments: &BTreeSet<String>, _now: i64) -> MarketBars {
        let calendar: Arc<dyn MarketCalendar + Send + Sync> = Arc::new(calendar());
        let mut out = MarketBars {
            calendar: (market == MarketId::Kr).then_some(calendar),
            ..MarketBars::default()
        };
        if market == MarketId::Kr && instruments.contains(INSTRUMENT) {
            out.bars.insert(INSTRUMENT.into(), bars());
        }
        out
    }
}

fn identity() -> RawIdentity {
    RawIdentity {
        strategy_id: S04.into(),
        version: "1.0.0".into(),
    }
}

fn pit(occurred: i64, decided: i64) -> Pit4 {
    Pit4::new(occurred, occurred, occurred, decided).unwrap()
}

fn scenario(id: &CandidateId, tag: &str, expiry: i64) -> ScenarioEnvelope {
    ScenarioEnvelope::new(
        format!("scn-{tag}"),
        1,
        id.clone(),
        Horizon::Days,
        "돌파 트리거".into(),
        vec!["BREAKOUT_TRIGGER".into()],
        ScenarioCoordinates::new(
            Price::new(1_000, 0).unwrap(),
            Some(Price::new(950, 0).unwrap()),
            None,
            "M15 종가 돌파".into(),
            expiry,
        )
        .unwrap(),
        vec![Invalidation {
            kind: InvalidationKind::PriceStop,
            spec: "close < 950".into(),
        }],
        "S04.pm.v1".into(),
        vec![],
    )
    .unwrap()
}

/// One candidate: discovered on `detected` (decided an hour later), a
/// scenario attached, and — when `entered` — the entry carried to `ACTIVE`
/// under `intent`; closed at `closed` with `reason` when given.
fn candidate(
    registry: &mut CandidateRegistry,
    instrument: &str,
    detected: NaiveDate,
    decided: i64,
    ready: bool,
    entered: Option<&str>,
    closed: Option<(CandidateTerminalReason, i64)>,
) -> CandidateRecordWire {
    let signal = DiscoverySignal::new(
        InstrumentId::new(instrument).unwrap(),
        SCOPE,
        Horizon::Days,
        pit(session_end(detected), decided),
    )
    .unwrap();
    let id = registry
        .discover(&signal, &identity(), DiscoveryAxis::Structural)
        .unwrap()
        .candidate_id;
    if ready {
        registry
            .advance(&id, CandidateState::Observing, decided + 10)
            .unwrap();
        registry
            .attach_scenario(
                &id,
                scenario(
                    &id,
                    &format!("{instrument}-{decided}"),
                    decided + 200 * HOUR,
                ),
                decided + 20,
            )
            .unwrap();
    }
    let mut wire = registry.records().into_iter().find(|r| r.id == id).unwrap();
    if let Some(intent) = entered {
        // WATCH → ARMED → TRIGGERED → ORDER_PENDING → ACTIVE, as the runner's
        // entry steps and capital would carry it.
        wire.entry = Some(EntryState::Active);
        wire.order = Some(OrderMark {
            intent_id: intent.into(),
            at_ns: decided + 40,
        });
        wire.revision += 4;
        wire.last_step_at_ns = Some(decided + 50);
    }
    let mut restored = CandidateRegistry::restore(
        registry
            .records()
            .into_iter()
            .map(|r| if r.id == id { wire.clone() } else { r })
            .collect(),
    )
    .unwrap();
    if let Some((reason, at)) = closed {
        restored.close(&id, reason, at).unwrap();
    }
    *registry = restored;
    registry.records().into_iter().find(|r| r.id == id).unwrap()
}

fn pin(candidate: &CandidateRecordWire, decided: i64) -> PositionPin {
    PositionPin::new(
        S04.to_string(),
        "b".repeat(64),
        "1.0.0".to_string(),
        format!("scn-{}", candidate.id.as_str()),
        1,
        "pm.v1".to_string(),
        format!("entry:{}@{decided}", candidate.id.as_str()),
        S04.to_string(),
    )
    .unwrap()
}

/// One order through the whole path (world `buy`/`sell`, under `pin`).
#[allow(clippy::too_many_arguments)]
fn order(
    world: &mut World,
    pin: &PositionPin,
    intent: &str,
    lot: &str,
    side: Side,
    shares: i64,
    purpose: Purpose,
    adapter: &mut ScriptAdapter,
    seq: u64,
) {
    let held = world.local_qty();
    let orders = world.mirror();
    world.reconcile(ACCOUNT_KR, held, orders);
    let revision = world.account_revision(ACCOUNT_KR);
    let intent = StrategyIntent::new(
        IntentId::new(intent).unwrap(),
        StrategyId::new(S04).unwrap(),
        pin.clone(),
        Some(LotId::new(lot).unwrap()),
        kr(),
        instrument(),
        side,
        qty(shares),
        None,
        ordering(seq),
    )
    .unwrap()
    .with_provenance(ActionProvenance {
        book: EconomicBook::Shadow,
        actor: ActionActor::Auto,
    });
    let plan = ExecutionPlan {
        intents: vec![intent],
        intent_revision: 1,
        expected_account_revision: revision,
        expected_position_revision: adapter.position_revision,
        purpose,
        tif: TimeInForce::Day,
        reservation_price: price(PRICE),
        fee_budget: money(FEE),
        decision: decision(&format!("d-{seq}")),
        price_band: None,
        session: Default::default(),
    };
    let id = world.submit(plan).unwrap();
    world.pump();
    world.drive(&id, adapter).unwrap();
    world.pump();
}

fn state(pin: &PositionPin) -> PositionState {
    PositionState::open(PositionOpen {
        pin: pin.clone(),
        instrument_id: instrument(),
        qty: qty(10),
        avg_price: price(1_000),
        initial_stop: Some(price(950)),
        initial_risk_1r: money(500),
        ladder: PlannedLadder::empty(),
        sleeve: Sleeve::Swing,
        reservation: Reservation::new(ReservationClass::HardReserved, qty(10), price(1_000))
            .unwrap(),
        opened_at_seq: ordering(1),
        clock_ns: 1_000,
    })
    .unwrap()
}

fn no_trade(id: &CandidateId, instrument: &str, at: i64, reason: NoTradeReason) -> NoTradeRecord {
    NoTradeRecord::new(NoTradeRecordDraft {
        candidate_id: id.clone(),
        instrument_id: InstrumentId::new(instrument).unwrap(),
        decided_at: pit(at, at),
        counterfactual: Counterfactual::Policy,
        reasons: vec![reason],
        evidence_refs: vec![format!("read_set:{at}")],
        data_quality: Quality::Healthy,
        strategy_package: PackagePin::new(S04, "b".repeat(64), "1.0.0").unwrap(),
        missing_condition: Some("can_trigger".into()),
        capital_denial: None,
        competing_opportunity: None,
        order_ref: None,
    })
    .unwrap()
}

fn shadow_config(dir: &Path) -> PathBuf {
    let instrument = |id: &str, market: &str, symbol: &str| json!({"instrument_id": id, "venue_symbol": {"market": market, "symbol": symbol, "valid_from_ns": 0, "valid_to_ns": null}});
    let document = json!({
        "schema": "shadow_config.v1",
        "instruments": [
            instrument("KR:005930", "KR", "005930"),
            instrument("KR:000660", "KR", "000660"),
            instrument("KR:035720", "KR", "035720"),
            instrument("US:AAPL", "US", "AAPL"),
        ],
    });
    let path = dir.join("shadow_config.json");
    std::fs::write(&path, serde_json::to_vec_pretty(&document).unwrap()).unwrap();
    path
}

/// One sell of a lot: shares, price, fee, the runner's cause, the order's purpose.
type Sell = (i64, i64, i64, &'static str, Purpose);

struct Fixture {
    world: World,
    config: RuntimeConfig,
    names: NameIndex,
    _repo: legacy_repo::LegacyRepo,
}

fn fixture() -> Fixture {
    let mut world = World::new();
    world.initialize(&kr());
    let now = world.tick();
    world
        .runtime()
        .initialize_execution_account(&us(), Money::new(1_500_000, 2).unwrap(), now)
        .unwrap();

    // Candidates: one per lot (three breakout days), and two that never filled.
    let mut registry = CandidateRegistry::new();
    let d8 = utc(date(2023, 11, 8), 7, 0);
    let d10 = utc(date(2023, 11, 10), 7, 0);
    let d14 = utc(date(2023, 11, 14), 7, 0);
    let e1 = candidate(
        &mut registry,
        INSTRUMENT,
        date(2023, 11, 8),
        d8,
        true,
        Some("i-in-1"),
        Some((CandidateTerminalReason::HorizonExpired, d10 - HOUR)),
    );
    let e2 = candidate(
        &mut registry,
        INSTRUMENT,
        date(2023, 11, 10),
        d10,
        true,
        Some("i-in-2"),
        Some((CandidateTerminalReason::Superseded, d14 - HOUR)),
    );
    let e3 = candidate(
        &mut registry,
        INSTRUMENT,
        date(2023, 11, 14),
        d14,
        true,
        Some("i-in-3"),
        Some((CandidateTerminalReason::Superseded, d14 + HOUR)),
    );
    let e4 = candidate(
        &mut registry,
        INSTRUMENT,
        date(2023, 11, 14),
        d14 + 2 * HOUR,
        true,
        Some("i-in-4"),
        None,
    );
    let waiting = candidate(
        &mut registry,
        "KR:000660",
        date(2023, 11, 14),
        d14,
        true,
        None,
        None,
    );
    let lost = candidate(
        &mut registry,
        "KR:035720",
        date(2023, 11, 13),
        d14 - 20 * HOUR,
        false,
        None,
        Some((CandidateTerminalReason::StructureLost, d14 - 19 * HOUR)),
    );

    // Four lots, each bought 10 @ 1 000 (stop 950 → 1R 500) and sold by its cause.
    let lots: [(&CandidateRecordWire, i64, &str); 4] = [
        (&e1, d8 + HOUR, "lot-1"),
        (&e2, d10 + HOUR, "lot-2"),
        (&e3, d14 + HOUR / 2, "lot-3"),
        (&e4, d14 + 3 * HOUR, "lot-4"),
    ];
    let sells: [&[Sell]; 4] = [
        &[(10, 950, 10, "PROTECTIVE_STOP", Purpose::ProtectiveExit)],
        &[
            (4, 1_050, 3, "TAKE_PROFIT_1", Purpose::Reduce),
            (6, 1_000, 4, "PROTECTIVE_STOP", Purpose::ProtectiveExit),
        ],
        &[(10, 1_010, 8, "TIME_STOP", Purpose::Exit)],
        &[(10, 990, 6, "HUMAN_PROTECT", Purpose::ProtectiveExit)],
    ];
    let mut seq = 1;
    let mut positions = Vec::new();
    for (k, ((cand, decided, lot), exits)) in lots.iter().zip(sells).enumerate() {
        let pin = pin(cand, *decided);
        let mut buy = ScriptAdapter::filling_at(&format!("fill-in-{k}"), 1_000, 5);
        order(
            &mut world,
            &pin,
            &format!("i-in-{}", k + 1),
            lot,
            Side::Buy,
            10,
            Purpose::Add,
            &mut buy,
            seq,
        );
        seq += 1;
        for (n, (shares, px, fee, cause, purpose)) in exits.iter().enumerate() {
            let intent = format!("pm:{lot}:{cause}:{}", BASE_NS + i64::try_from(seq).unwrap());
            let mut sell = ScriptAdapter::filling_at(&format!("fill-out-{k}-{n}"), *px, *fee);
            order(
                &mut world,
                &pin,
                &intent,
                lot,
                Side::Sell,
                *shares,
                *purpose,
                &mut sell,
                seq,
            );
            seq += 1;
        }
        positions.push(PositionCommit {
            position_id: format!("{ACCOUNT_KR}:{lot}"),
            account_id: ACCOUNT_KR.into(),
            lot_id: LotId::new(*lot).unwrap(),
            state: state(&pin),
            sidecar: json!({"fixture": true}),
            applied_cursor: 0,
            expected_row_version: None,
        });
    }

    let candidates = [&e1, &e2, &e3, &e4, &waiting, &lost]
        .into_iter()
        .map(|record| CandidateCommit {
            record: record.clone(),
            expected_row_version: None,
        })
        .collect();
    let refused_at = d14 + 30 * 60 * 1_000_000_000;
    let tick_now = world.tick();
    let tick = TickCommit {
        tick_seq: u64::try_from(tick_now.monotonic_ns).unwrap(),
        issued_seq: world.runtime().runner_state().unwrap().issued_seq,
        journal: vec![json!({"tick": "attribution-fixture"})],
        candidates,
        no_trades: vec![
            no_trade(
                &waiting.id,
                "KR:000660",
                refused_at,
                NoTradeReason::EntryNotTriggered,
            ),
            no_trade(
                &e3.id,
                INSTRUMENT,
                refused_at + 1,
                NoTradeReason::CapitalDeny,
            ),
        ],
        positions,
        ..TickCommit::default()
    };
    world
        .runtime()
        .commit_tick(tick, ExecutionMode::Shadow, tick_now, CrashPoint::None)
        .unwrap();
    use stock_host::composition::valuation::{NoTradeLabel, OUTCOME_GENERATOR_VERSION};
    let labeled_at = world.tick().unix_ns;
    world
        .runtime()
        .record_no_trade_outcomes(&[NoTradeLabel {
            candidate_id: waiting.id.as_str().to_owned(),
            decided_at_ns: refused_at,
            generator_version: OUTCOME_GENERATOR_VERSION.to_owned(),
            labeled_at_ns: labeled_at,
            outcome: stock_runtime::no_trade::ForwardOutcome::new(
                refused_at + HOUR,
                20_000,
                "no_trade_forward_d1.v1 outcome=WIN fill=2023-11-15 exit=2023-11-16@1050 sessions=2 horizon=10 basis=GROSS_NO_FEES",
            )
            .unwrap(),
        }])
        .unwrap();

    let repo = legacy_repo::LegacyRepo::full("attribution-names");
    let mut importer = Importer::new(repo.root());
    importer.poll_at(legacy_repo::now_a());
    let names = NameIndex::build(
        &importer.sources.kr_master.outcome,
        &importer.sources.us_master.outcome,
    );
    let config = RuntimeConfig {
        state_dirs: vec![world.dir.0.clone()],
        shadow_configs: vec![shadow_config(&world.dir.0)],
    };
    Fixture {
        world,
        config,
        names,
        _repo: repo,
    }
}

// ── goldens ─────────────────────────────────────────────────────────────────

fn normalized(value: &Value, state: &Path) -> Value {
    let text = state.display().to_string();
    let escaped = text.replace('\\', "\\\\");
    let raw = serde_json::to_string(value).unwrap();
    let raw = raw.replace(&escaped, "<state>").replace(&text, "<state>");
    let mut value: Value = serde_json::from_str(&raw).unwrap();
    slash(&mut value);
    value
}

fn slash(value: &mut Value) {
    match value {
        Value::String(s) if s.starts_with("<state>") => *s = s.replace('\\', "/"),
        Value::Array(items) => items.iter_mut().for_each(slash),
        Value::Object(map) => map.values_mut().for_each(slash),
        _ => {}
    }
}

fn golden(name: &str, actual: &Value) {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/runtime/golden")
        .join(format!("{name}.json"));
    let text = serde_json::to_string_pretty(actual).unwrap() + "\n";
    if std::env::var_os("STOCK_HOST_UPDATE_GOLDEN").is_some() || !path.exists() {
        std::fs::write(&path, &text).unwrap();
    }
    let expected: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(
        &expected, actual,
        "golden {name} differs — STOCK_HOST_UPDATE_GOLDEN=1 rewrites"
    );
}

fn read(fx: &Fixture, market: &str, period: Option<&str>) -> Value {
    let now_us = fx.world.now().unix_ns / 1_000;
    let (data, files) =
        attribution::attribution_with(&fx.config, &fx.names, Some(market), period, now_us, &Fixed_)
            .unwrap();
    let files: Vec<Value> = files
        .iter()
        .map(|f| json!({"name": f.name, "path": f.path, "status": f.status.code(), "blank_reason": f.blank_reason}))
        .collect();
    normalized(&json!({"data": data, "files": files}), &fx.world.dir.0)
}

fn row<'v>(rows: &'v Value, key: &str, value: &str) -> &'v Value {
    rows.as_array()
        .unwrap()
        .iter()
        .find(|r| r[key] == value)
        .unwrap_or_else(|| panic!("no row {key}={value} in {rows:#}"))
}

#[test]
fn the_ledger_is_attributed_by_strategy_detector_and_exit() {
    let fx = fixture();
    let kr = read(&fx, "KR", None);
    let d = &kr["data"];
    assert_eq!(d["market"], "KR");
    assert_eq!(d["period"]["code"], "ALL");
    assert_eq!(d["trades_total_count"], 4);

    // Each lot's exit class comes from the runner's exit id and its stops.
    let classes: BTreeMap<String, String> = d["trades"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| {
            (
                t["position_id"].as_str().unwrap().to_string(),
                t["exit_class"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    assert_eq!(classes["KR-ACCT-1:lot-1"], "INITIAL_STOP");
    assert_eq!(classes["KR-ACCT-1:lot-2"], "BREAKEVEN_STOP");
    assert_eq!(classes["KR-ACCT-1:lot-3"], "TIME_STOP");
    assert_eq!(classes["KR-ACCT-1:lot-4"], "HUMAN");

    // lot-1: −50/share on 10 less fees 5 + 10 → −515 → −1.03R; MFE 30/50, MAE −60/50 on the fill day.
    let lot1 = row(&d["trades"], "position_id", "KR-ACCT-1:lot-1");
    assert_eq!(lot1["realized_pnl"], "-515");
    assert_eq!(lot1["net_r_bp"], -10_300);
    assert_eq!(lot1["path_metrics"]["mfe_bp"], 6_000);
    assert_eq!(lot1["path_metrics"]["mae_bp"], -12_000);
    assert_eq!(lot1["exits"][0]["post"]["reclaimed_entry"], true);
    assert_eq!(lot1["exits"][0]["post"]["reclaim_session"], 1);
    // The candidate the pin names, and the detector recomputed on its day.
    assert_eq!(
        lot1["candidate_id"],
        "KR:005930:S04_SWING_BREAKOUT@1.0.0:D1_BREAKOUT:DAYS:1"
    );
    assert_eq!(lot1["path"]["kind"], "DETECTOR", "{:#}", lot1["path"]);
    assert_eq!(lot1["path"]["basis"], "RECOMPUTED_D1");

    // The instruments without bars say so instead of guessing a detector.
    let groups = d["groups"].as_array().unwrap();
    let unknown = groups
        .iter()
        .find(|g| g["path"]["code"] == "UNKNOWN")
        .expect("the no-bar candidates' group");
    assert_eq!(unknown["funnel"]["candidates"], 2);
    assert!(unknown["path"]["blank_reason"].as_str().is_some());
    assert_eq!(unknown["no_trade"]["missed"]["r_sum_bp"], 20_000);

    // Totals: 4 closed, 3 strategy exits (the manual one excluded), every verdict gated.
    let total = row(&d["totals"], "key", "KR||");
    assert_eq!(total["performance"]["closed"], 4);
    assert_eq!(total["performance"]["eligible"], 3);
    assert_eq!(total["performance"]["excluded"]["HUMAN"], 1);
    assert_eq!(total["funnel"]["candidates"], 6);
    assert_eq!(total["funnel"]["filled"], 4);
    assert!(
        total["verdicts"]
            .as_array()
            .unwrap()
            .iter()
            .all(|v| v["status"] == "INSUFFICIENT_SAMPLE")
    );
    assert_eq!(d["bars"][0]["status"], "PARTIAL");

    // SB-52: every blank cell says why — the market-only request has no combined roll-up, the
    // period ALL no first date, a market order's fills no slippage, a gated verdict no value.
    assert_eq!(d["combined_blank_reason"]["code"], "NOT_APPLICABLE");
    assert_eq!(
        d["period"]["dates"][0]["from_blank_reason"]["code"],
        "NOT_APPLICABLE"
    );
    assert_eq!(lot1["slippage_blank_reason"]["code"], "UNJUDGEABLE");
    let gated = &total["verdicts"][0]["value_bp_blank_reason"];
    assert_eq!(
        (&gated["code"], &gated["have"], &gated["need"]),
        (&json!("NOT_READY"), &json!(3), &json!(30)),
        "{gated}"
    );
    reasoned("runtime_review_attribution_kr", d);

    golden("runtime_review_attribution_kr", &kr);
    let us = read(&fx, "US", None);
    assert_eq!(us["data"]["trades_total_count"], 0);
    assert_eq!(
        row(&us["data"]["totals"], "key", "US||")["performance"]["closed"],
        0
    );
    reasoned("runtime_review_attribution_us", &us["data"]);
    golden("runtime_review_attribution_us", &us);
    let all = read(&fx, "ALL", None);
    assert!(all["data"]["combined"].is_array());
    assert_eq!(
        row(&all["data"]["totals"], "key", "ALL||")["performance"]["closed"],
        4
    );
    reasoned("runtime_review_attribution_all", &all["data"]);
    golden("runtime_review_attribution_all", &all);
}

/// SB-52: no `null` of the model without its reason beside it.
fn reasoned(model: &str, data: &Value) {
    let unreasoned = stock_host::surface_http::blank::reasonless_nulls(data);
    assert!(
        unreasoned.is_empty(),
        "{model}: null without a reason at {unreasoned:?}"
    );
}

#[test]
fn a_request_outside_the_vocabulary_is_refused_and_an_empty_window_is_zero() {
    let fx = fixture();
    let now_us = fx.world.now().unix_ns / 1_000;
    for (market, period) in [(Some("JP"), None), (None, None), (Some("KR"), Some("YEAR"))] {
        assert!(
            attribution::attribution_with(&fx.config, &fx.names, market, period, now_us, &Fixed_)
                .is_err()
        );
    }
    // A day with nothing closed: zero trades, the market's total row still there.
    let later = now_us + 3 * 24 * 3_600 * 1_000_000;
    let (data, _) = attribution::attribution_with(
        &fx.config,
        &fx.names,
        Some("KR"),
        Some("TODAY"),
        later,
        &Fixed_,
    )
    .unwrap();
    assert_eq!(data["trades_total_count"], 0);
    assert_eq!(
        row(&data["totals"], "key", "KR||")["performance"]["closed"],
        0
    );
    assert_eq!(
        row(&data["totals"], "key", "KR||")["performance"]["r_blank_reason"],
        "청산된 거래 없음 — 표본 0 은 집계하지 않음"
    );
}
