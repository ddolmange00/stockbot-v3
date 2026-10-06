//! `STRATEGY.md` §7-1 ③.42 / ⑥ / ⑥.5 goldens: the exit forecast, the pyramid
//! decision and the reducer's `PyramidRequested`.
//!
//! * **parity** — `fixtures/manage_grid_parity.json` is an observation of the
//!   Python originals at revision `db8a9920` (`exit_forecast.compute_exit_forecast`,
//!   `PositionManager._maybe_pyramid`, `PositionManager.manage`), written by
//!   `scripts/parity/gen_manage_grid_parity.py`. Floats cross as `repr` text and
//!   are compared bit for bit; prices are whole KRW. The lattice cases carry
//!   the runner's forecast inputs too (regime, ① streak, sector strength): a
//!   bear market or a lagging sector takes a ⑥.5 add's `ADD` lean away, a
//!   bear market or a streak turns a ③.42 edge into an exit.
//! * **reducer** — the add's own books: validation, the claim, the mandatory
//!   raise on every fill, the order-id attribution across a restart.
//!
//! Intended differences, asserted here rather than hidden:
//!
//! * the halving that floors to zero: the Python added `max(1, 0) = 1` share;
//!   `STRATEGY.md` §7-1 names it a contract violation (`pyramid_add_qty_below_one`),
//!   so the port refuses;
//! * the raised stop: the Python's float `new_avg − 1R/new_qty` is the port's
//!   exact `ceil((cost' − 1R) / qty')` — the same level rounded up to the KRW grid.

use serde_json::Value;
use stock_domain::instrument::InstrumentId;
use stock_domain::numeric::{Money, Price, Qty};
use stock_domain::package::PositionPin;
use stock_domain::quality::Quality;
use stock_domain::time::{Deadline, DeadlineClass, MissPolicy, OrderingKey};
use stock_position::policies::forecast::{
    ExitForecastParams, ForecastInputs, ForecastRegime, compute_exit_forecast,
};
use stock_position::policies::pyramid::{
    PyramidInputs, PyramidParams, PyramidRefusal, PyramidVerdict, propose_pyramid,
};
use stock_position::{
    EntryOpen, FillId, ForecastLean, HoldPolicy, Invariant, LadderStage, ManageFacts,
    ManageFactsInput, OrderId, PlannedLadder, PolicyContext, PositionError, PositionEvent,
    PositionIntent, PositionPhase, PositionState, PromotionGate, Proposal, Purpose, PyramidFacts,
    RESCENARIO_NOT_READY, ReasonCode, Reservation, ReservationClass, Rule, RungId, RungKind,
    RungStatus, Side, Sleeve, StrategyParams, StrategyPolicy, Transition, reduce_position,
};

const PARITY: &str = include_str!("fixtures/manage_grid_parity.json");
const PACKAGE_HASH: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

// ── small constructors ───────────────────────────────────────────────────────

fn price(raw: i64) -> Price {
    Price::new(raw, 0).expect("price")
}

fn shares(raw: i64) -> Qty {
    Qty::new(raw, 0).expect("qty")
}

fn money(raw: i64) -> Money {
    Money::new(raw, 0).expect("money")
}

fn key(seq: u64) -> OrderingKey {
    OrderingKey {
        engine_delivery_seq: seq,
        priority_class: 0,
        source_seq: seq,
        stable_id: format!("evt-{seq:04}"),
    }
}

fn order(id: &str) -> OrderId {
    OrderId::new(id).expect("order id")
}

fn rung_id(id: &str) -> RungId {
    RungId::new(id).expect("rung id")
}

fn pin() -> PositionPin {
    PositionPin::new(
        "S04_SWING_BREAKOUT".to_string(),
        PACKAGE_HASH.to_string(),
        "1.1.0".to_string(),
        "scn-1".to_string(),
        1,
        "1.0.0".to_string(),
        "entry:cand@1".to_string(),
        "S04_SWING_BREAKOUT".to_string(),
    )
    .expect("pin")
}

fn ctx() -> PolicyContext {
    PolicyContext::new(
        Quality::Healthy,
        Deadline::new(
            500,
            DeadlineClass::PmProtection,
            MissPolicy::FallbackProtection,
        )
        .expect("deadline"),
        PromotionGate::blocked(),
    )
    .expect("context")
}

fn step(
    state: &PositionState,
    event: PositionEvent,
) -> Result<Transition<PositionState, PositionIntent>, PositionError> {
    reduce_position(state, &event, &ctx(), &HoldPolicy)
}

fn apply(state: &PositionState, event: PositionEvent) -> PositionState {
    step(state, event).expect("transition").next
}

/// A lot whose entry of `qty` at `entry` (stop `stop`, 1R `qty × (entry −
/// stop)`) has filled whole — the entry order is the lot's base.
fn bought(qty: i64, entry: i64, stop: i64) -> (PositionState, u64) {
    let state = PositionState::open_entry(EntryOpen {
        pin: pin(),
        instrument_id: InstrumentId::new("KRX:000000").expect("instrument"),
        order_id: order("entry"),
        qty: shares(qty),
        limit_price: price(entry),
        initial_stop: Some(price(stop)),
        initial_risk_1r: money(qty * (entry - stop)),
        ladder: PlannedLadder::empty(),
        sleeve: Sleeve::Swing,
        reservation: Reservation::new(ReservationClass::HardReserved, shares(qty), price(entry))
            .expect("claim"),
        opened_at_seq: key(1),
        clock_ns: 1_000,
    })
    .expect("open");
    let state = apply(
        &state,
        PositionEvent::Fill {
            ordering: key(2),
            fill_id: FillId::new("f-entry").expect("fill"),
            order_id: order("entry"),
            side: Side::Buy,
            qty: shares(qty),
            price: price(entry),
        },
    );
    (state, 3)
}

/// Sells `qty` through a registered reduce order at `at`.
fn sold(state: &PositionState, seq: u64, qty: i64, at: i64) -> PositionState {
    let state = apply(
        state,
        PositionEvent::ExitOrderSubmitted {
            ordering: key(seq),
            order_id: order(&format!("tp-{seq}")),
            qty: shares(qty),
            purpose: Purpose::Reduce,
        },
    );
    apply(
        &state,
        PositionEvent::Fill {
            ordering: key(seq + 1),
            fill_id: FillId::new(format!("f-tp-{seq}")).expect("fill"),
            order_id: order(&format!("tp-{seq}")),
            side: Side::Sell,
            qty: shares(qty),
            price: price(at),
        },
    )
}

fn raised(state: &PositionState, seq: u64, to: i64) -> PositionState {
    if state.stop() == Some(price(to)) {
        return state.clone();
    }
    apply(
        state,
        PositionEvent::StopUpdateRequested {
            ordering: key(seq),
            new_stop: price(to),
        },
    )
}

fn marked(state: &PositionState, seq: u64, at: i64) -> PositionState {
    apply(
        state,
        PositionEvent::MarketData {
            ordering: key(seq),
            last: price(at),
            structure_low: None,
        },
    )
}

// ── fixture reading ──────────────────────────────────────────────────────────

fn fixture() -> Value {
    serde_json::from_str(PARITY).expect("fixture json")
}

fn float(value: &Value) -> Option<f64> {
    value
        .as_str()
        .map(|text| text.parse::<f64>().expect("repr float"))
}

fn whole(value: &Value) -> i64 {
    let x = float(value).expect("a price");
    assert!(x.fract() == 0.0, "{x} is not whole KRW");
    #[allow(clippy::cast_possible_truncation)]
    let raw = x as i64;
    raw
}

fn int(value: &Value) -> Option<i64> {
    value.as_i64()
}

fn lean(code: &str) -> ForecastLean {
    ForecastLean::from_code(code).expect("lean code")
}

fn bits(case: usize, name: &str, got: f64, want: &Value) {
    let want = float(want).expect("a float");
    assert_eq!(
        got.to_bits(),
        want.to_bits(),
        "case {case} {name}: rust {got:?} python {want:?}"
    );
}

/// The Python's raised stop on the KRW grid: the exact level is a rational
/// with the new quantity as denominator, so the float's ceiling after a tiny
/// guard below is the exact ceiling.
fn ceil_krw(python: f64) -> i64 {
    #[allow(clippy::cast_possible_truncation)]
    let raw = (python - 1e-6).ceil() as i64;
    raw
}

// ── forecast parity ──────────────────────────────────────────────────────────

fn forecast_inputs(input: &Value) -> ForecastInputs {
    ForecastInputs {
        last_price: float(&input["last_price"]).expect("last"),
        vwap: float(&input["vwap"]),
        structure_lo: float(&input["structure_lo"]),
        day_high: float(&input["day_high"]),
        day_low: float(&input["day_low"]),
        rsi: float(&input["rsi"]),
        rvol: float(&input["rvol"]),
        // The Python reads any other string ("panic", absent) as no bias.
        regime: input["regime"]
            .as_str()
            .and_then(|code| ForecastRegime::from_code(code).ok()),
        anticipatory_below_streak: int(&input["anticipatory_below_streak"])
            .map(|v| u32::try_from(v).expect("streak")),
        anticipatory_confirm_polls: u32::try_from(
            int(&input["anticipatory_confirm_polls"]).expect("confirm"),
        )
        .expect("confirm"),
        bars_held: int(&input["bars_held"]).map(|v| u32::try_from(v).expect("bars")),
        entry_price: float(&input["entry_price"]).expect("entry"),
        per_share_risk: float(&input["per_share_risk"]).expect("risk"),
        high_water: float(&input["high_water"]).expect("high water"),
        positive_catalyst_severity: float(&input["positive_catalyst_severity"]),
        news_velocity_surge: input["news_velocity_surge"].as_bool().expect("surge"),
        news_catalyst_age_sec: float(&input["news_catalyst_age_sec"]),
        sector_strength: float(&input["sector_strength"]),
    }
}

#[test]
fn the_forecast_matches_the_python_bit_for_bit() {
    let fixture = fixture();
    let cases = fixture["forecast"].as_array().expect("cases");
    assert!(cases.len() >= 400, "the seeded grid is all there");
    let params = ExitForecastParams::canonical();
    let mut leans = [0_usize; 3];
    for (i, case) in cases.iter().enumerate() {
        let got = compute_exit_forecast(&forecast_inputs(&case["input"]), &params);
        let py = &case["python"];
        assert_eq!(
            got.lean,
            lean(py["lean"].as_str().expect("lean")),
            "case {i} lean"
        );
        assert_eq!(
            i64::from(got.n_axes_present),
            py["n_axes_present"].as_i64().expect("axes"),
            "case {i} axes"
        );
        bits(i, "score", got.score, &py["score"]);
        bits(i, "raw_score", got.raw_score, &py["raw_score"]);
        bits(i, "structure", got.structure, &py["structure"]);
        bits(i, "momentum", got.momentum, &py["momentum"]);
        bits(i, "volume", got.volume, &py["volume"]);
        bits(i, "regime_bias", got.regime_bias, &py["regime_bias"]);
        bits(i, "thesis_bias", got.thesis_bias, &py["thesis_bias"]);
        bits(i, "catalyst_bias", got.catalyst_bias, &py["catalyst_bias"]);
        bits(i, "sector_bias", got.sector_bias, &py["sector_bias"]);
        leans[match got.lean {
            ForecastLean::Add => 0,
            ForecastLean::Hold => 1,
            ForecastLean::Exit => 2,
        }] += 1;
    }
    assert!(
        leans.iter().all(|n| *n > 10),
        "every lean is exercised: {leans:?}"
    );
}

// ── pyramid parity ───────────────────────────────────────────────────────────

fn refusal(code: &str) -> PyramidRefusal {
    PyramidRefusal::from_code(code).expect("refusal code")
}

#[test]
fn the_pyramid_decision_matches_the_python_with_its_one_named_difference() {
    let fixture = fixture();
    let cases = fixture["pyramid"].as_array().expect("cases");
    let params = PyramidParams::canonical().expect("params");
    let (mut adds, mut refusals, mut floored) = (0, 0, 0);
    for (i, case) in cases.iter().enumerate() {
        let input = &case["input"];
        let py = &case["python"];
        let entry = whole(&input["entry"]);
        let qty_open = int(&input["qty_open"]).expect("qty_open");
        let count = int(&input["pyramid_count"]).expect("count");
        let last_add = int(&input["last_add_qty"]).expect("last add");
        let inputs = PyramidInputs {
            market: stock_domain::market::MarketId::Kr,
            mark: price(whole(&input["price"])),
            prior_high_water: price(whole(&input["high_water"])),
            entry: price(entry),
            per_share_risk: price(whole(&input["per_share_risk"])),
            current_stop: price(whole(&input["current_stop"])),
            qty_open: shares(qty_open),
            cost_basis: money(entry * qty_open),
            risk_1r: money(whole(&input["total_1r"])),
            base_qty: shares(int(&input["qty_initial"]).expect("base")),
            last_add_qty: (count > 0).then(|| shares(last_add)),
            adds_taken: u32::try_from(count).expect("count"),
            lean: Some(lean(input["lean"].as_str().expect("lean"))),
        };
        let got = propose_pyramid(&inputs, &params).expect("decision");
        let previous = if count > 0 {
            last_add
        } else {
            int(&input["qty_initial"]).expect("base")
        };
        let added = py["add"].as_bool().expect("add");
        let reason = py["reason"].as_str().unwrap_or("pyramid_add");
        // Past the conviction gate the Python sized `max(1, floor(prev × 0.5))`:
        // a halving that floors to zero went on as one share — to an add or to
        // the stop checks — where the port refuses (module doc).
        let sized_one = matches!(
            reason,
            "pyramid_add" | "new_average_not_above_stop" | "new_stop_not_below_average"
        ) && previous / 2 < 1;
        if sized_one {
            if added {
                assert_eq!(
                    int(&py["add_qty"]),
                    Some(1),
                    "case {i}: the Python's max(1, 0)"
                );
            }
            assert_eq!(
                got,
                PyramidVerdict::Refused(PyramidRefusal::AddQtyBelowOne),
                "case {i}"
            );
            floored += 1;
        } else if added {
            let want_stop = ceil_krw(float(&py["new_stop"]).expect("stop"));
            assert_eq!(
                got,
                PyramidVerdict::Add {
                    qty: shares(int(&py["add_qty"]).expect("qty")),
                    limit: price(whole(&input["price"])),
                    projected_stop: price(want_stop),
                },
                "case {i}"
            );
            adds += 1;
        } else {
            assert_eq!(
                got,
                PyramidVerdict::Refused(refusal(reason)),
                "case {i} ({reason})"
            );
            refusals += 1;
        }
    }
    assert!(
        adds > 10 && refusals > 10 && floored >= 2,
        "{adds} {refusals} {floored}"
    );
}

// ── lattice parity ───────────────────────────────────────────────────────────

/// The Rust lot the Python `Position` describes: `qty_initial` bought at
/// entry, the difference to `qty_open` sold, the stop raised to the Python's.
fn lot_of(input: &Value) -> (PositionState, LadderStage) {
    let entry = whole(&input["entry"]);
    let initial = whole(&input["initial_stop"]);
    let qty_initial = int(&input["qty_initial"]).expect("initial");
    let qty_open = int(&input["qty_open"]).expect("open");
    let (mut state, seq) = bought(qty_initial, entry, initial);
    if qty_open < qty_initial {
        state = sold(&state, seq, qty_initial - qty_open, entry + 100);
    }
    state = raised(&state, seq + 2, whole(&input["current_stop"]));
    let stage = match input["state"].as_str().expect("state") {
        "initial_risk" => LadderStage::InitialRisk,
        "tp1_locked" => LadderStage::Tp1Locked,
        "runner" => LadderStage::Runner,
        other => panic!("state {other}"),
    };
    (state, stage)
}

#[test]
fn pyramiding_sits_where_the_python_branch_order_put_it() {
    let fixture = fixture();
    let cases = fixture["lattice"].as_array().expect("cases");
    let params = StrategyParams::canonical().expect("params");
    for case in cases {
        let name = case["name"].as_str().expect("name");
        let input = &case["input"];
        let py = &case["python"];
        let (state, stage) = lot_of(input);
        let last = whole(&input["last_price"]);
        let hw = whole(&input["high_water"]);
        let forecast = compute_exit_forecast(
            &ForecastInputs {
                last_price: float(&input["last_price"]).expect("last"),
                vwap: float(&input["vwap"]),
                structure_lo: float(&input["structure_lo"]),
                day_high: None,
                day_low: None,
                rsi: float(&input["rsi"]),
                rvol: float(&input["rvol"]),
                // The runner's forecast inputs (`stock-host`
                // `composition/forecast_inputs.rs`, the manage streak).
                regime: input["regime"]
                    .as_str()
                    .and_then(|code| ForecastRegime::from_code(code).ok()),
                anticipatory_below_streak: int(&input["anticipatory_below_streak"])
                    .map(|v| u32::try_from(v).expect("streak")),
                anticipatory_confirm_polls: 3,
                bars_held: int(&input["bars_held"]).map(|v| u32::try_from(v).expect("bars")),
                entry_price: float(&input["entry"]).expect("entry"),
                per_share_risk: float(&input["entry"]).expect("entry")
                    - float(&input["initial_stop"]).expect("stop"),
                high_water: float(&input["high_water"]).expect("hw"),
                positive_catalyst_severity: None,
                news_velocity_surge: false,
                news_catalyst_age_sec: None,
                sector_strength: float(&input["sector_strength"]),
            },
            &ExitForecastParams::canonical(),
        );
        assert_eq!(
            forecast.lean,
            lean(py["lean"].as_str().expect("lean")),
            "{name} lean"
        );
        let facts = ManageFacts::new(ManageFactsInput {
            market: stock_domain::market::MarketId::Kr,
            stage,
            high_water: Some(price(hw.max(last))),
            atr_at_entry: None,
            bars_held: int(&input["bars_held"]).map(|v| u32::try_from(v).expect("bars")),
            trading_days_held: None,
            entry_structure_lo: float(&input["structure_lo"]).map(|lo| {
                #[allow(clippy::cast_possible_truncation)]
                let raw = lo as i64;
                price(raw)
            }),
            target_at_entry: None,
            lean: Some(forecast.lean),
            forecast_axes: forecast.n_axes_present,
            risk_anchor_stop: None,
            pyramid: Some(PyramidFacts {
                prior_high_water: Some(price(hw)),
            }),
            ladder: None,
        })
        .expect("facts");
        let fired = StrategyPolicy::with_facts(params, facts)
            .evaluate(
                &state,
                &PositionEvent::MarketData {
                    ordering: key(99),
                    last: price(last),
                    structure_low: None,
                },
            )
            .expect("evaluate");
        let action = py["action"].as_str().expect("action");
        let reason = py["reason"].as_str().expect("reason");
        match (action, reason) {
            ("add", "pyramid_add") => {
                let fired = fired.expect("an add");
                assert_eq!(fired.rule, Rule::Pyramid, "{name}");
                assert_eq!(
                    fired.proposal,
                    Proposal::Pyramid {
                        qty: shares(int(&py["add_qty"]).expect("qty")),
                        limit: price(last),
                        projected_stop: price(ceil_krw(float(&py["new_stop"]).expect("stop"))),
                    },
                    "{name}"
                );
            }
            ("hold", "hold") => assert_eq!(fired, None, "{name}"),
            ("trail", "trail_raise") => {
                let fired = fired.expect("a raise");
                assert_eq!(fired.rule, Rule::RunnerTrail, "{name}");
                assert_eq!(
                    fired.proposal,
                    Proposal::RaiseStop {
                        to: price(whole(&py["new_stop"]))
                    },
                    "{name}"
                );
            }
            ("partial_exit", "tp1_partial_breakeven_stop" | "tp2_partial_start_trail") => {
                let fired = fired.expect("a take-profit");
                let want = if reason.starts_with("tp1") {
                    Rule::TakeProfit1
                } else {
                    Rule::TakeProfit2
                };
                assert_eq!(fired.rule, want, "{name}");
                let Proposal::Reduce { qty, .. } = fired.proposal else {
                    panic!("{name}: not a reduce");
                };
                assert_eq!(qty, shares(int(&py["exit_qty"]).expect("qty")), "{name}");
            }
            ("full_exit", "reverse_signal") => {
                assert_eq!(fired.expect("exit").rule, Rule::ReverseSignal, "{name}");
            }
            ("full_exit", "giveback") => {
                assert_eq!(fired.expect("exit").rule, Rule::Giveback, "{name}");
            }
            other => panic!("{name}: unmapped python result {other:?}"),
        }
    }
}

#[test]
fn rescenario_is_not_ready_with_its_reason() {
    assert!(RESCENARIO_NOT_READY.contains("NOT_READY"));
    assert!(RESCENARIO_NOT_READY.contains("⑥.6"));
}

// ── the reducer's add ────────────────────────────────────────────────────────

/// 100 bought at 1,500, stop 1,400 (1R 10,000), 40 sold at TP1, the stop at
/// break-even, marked at 1,650.
fn tp1_locked() -> PositionState {
    let (state, seq) = bought(100, 1_500, 1_400);
    let state = sold(&state, seq, 40, 1_600);
    let state = raised(&state, seq + 2, 1_500);
    marked(&state, seq + 3, 1_650)
}

fn pyramid(seq: u64, id: &str, at: i64, qty: i64) -> PositionEvent {
    PositionEvent::PyramidRequested {
        ordering: key(seq),
        rung_id: rung_id(id),
        limit: price(at),
        qty: shares(qty),
        order_id: order(&format!("o-{id}")),
    }
}

#[test]
fn an_add_joins_the_lot_as_a_working_pyramid_rung_with_its_claim() {
    let state = tp1_locked();
    let before = state.reservation().clone();
    let t = step(&state, pyramid(20, "pyramid1", 1_650, 50)).expect("add");
    assert_eq!(t.reason, ReasonCode::TrancheAdded);
    assert_eq!(
        t.intents,
        vec![
            PositionIntent::order(
                Side::Buy,
                shares(50),
                Some(price(1_650)),
                Purpose::Add,
                Some(rung_id("pyramid1")),
            )
            .expect("intent")
        ]
    );
    let (_, rung) = t
        .next
        .ladder()
        .by_order(&order("o-pyramid1"))
        .expect("attributed by its order id");
    assert_eq!(rung.kind(), RungKind::Pyramid);
    assert_eq!(rung.status(), RungStatus::Working);
    assert_eq!(rung.open_qty(), 50);
    assert_ne!(t.next.reservation(), &before, "the claim takes the order");
    let book = t.next.pyramid_book().expect("book");
    assert_eq!(
        (book.base_qty, book.adds_taken, book.add_live),
        (100, 1, true)
    );
}

#[test]
fn every_fill_of_an_add_raises_the_stop_to_hold_the_frozen_1r() {
    let state = tp1_locked();
    let state = apply(&state, pyramid(20, "pyramid1", 1_650, 50));
    // A part fill of 30: cost 60·1500 + 30·1650 = 139,500 over 90 shares:
    // ceil((139,500 − 10,000) / 90) = 1,439 < 1,500 — no raise.
    let part = step(
        &state,
        PositionEvent::PartialFill {
            ordering: key(21),
            fill_id: FillId::new("f-p1").expect("fill"),
            order_id: order("o-pyramid1"),
            side: Side::Buy,
            filled_qty: shares(30),
            remaining_qty: shares(20),
            price: price(1_650),
        },
    )
    .expect("part fill");
    assert_eq!(part.next.stop(), Some(price(1_500)));
    // The rest at a higher price would not happen at a buy limit; at the limit:
    // 172,500 over 110 → ceil(162,500/110) = 1,478 < 1,500.
    let full = apply(
        &part.next,
        PositionEvent::Fill {
            ordering: key(22),
            fill_id: FillId::new("f-p2").expect("fill"),
            order_id: order("o-pyramid1"),
            side: Side::Buy,
            qty: shares(20),
            price: price(1_650),
        },
    );
    assert_eq!(full.qty(), shares(110));
    assert!(full.planned_risk().expect("risk").raw() <= 10_000);
    // A lot whose stop is still the initial one: the add's fill raises it.
    let (state, seq) = bought(100, 1_500, 1_400);
    let state = marked(&state, seq, 1_700);
    let state = apply(&state, pyramid(seq + 1, "pyramid1", 1_700, 50));
    let filled = step(
        &state,
        PositionEvent::Fill {
            ordering: key(seq + 2),
            fill_id: FillId::new("f-up").expect("fill"),
            order_id: order("o-pyramid1"),
            side: Side::Buy,
            qty: shares(50),
            price: price(1_700),
        },
    )
    .expect("fill");
    // cost 150,000 + 85,000 = 235,000 over 150: ceil(225,000 / 150) = 1,500.
    assert_eq!(filled.next.stop(), Some(price(1_500)));
    assert!(filled.intents.contains(&PositionIntent::StopMoved {
        from: Some(price(1_400)),
        to: price(1_500),
    }));
    // 150 × (1,566.67 avg − 1,500 stop) = 10,000: the whole lot is back at 1R.
    assert_eq!(filled.next.planned_risk().expect("risk"), money(10_000));
}

#[test]
fn the_reducer_refuses_every_add_the_rule_forbids() {
    let state = tp1_locked();
    let refused = |state: &PositionState, event: PositionEvent| step(state, event).is_err();

    // Losing: the mark at or below the average.
    let losing = marked(&state, 30, 1_500);
    assert!(matches!(
        step(&losing, pyramid(31, "pyramid1", 1_650, 50)),
        Err(PositionError::InvariantViolated(
            Invariant::PyramidWhileLosing
        ))
    ));
    // A limit at or below the average.
    assert!(refused(&state, pyramid(31, "pyramid1", 1_500, 50)));
    // Over half the previous leg (the base, 100).
    assert!(refused(&state, pyramid(31, "pyramid1", 1_650, 51)));
    // Under a kill.
    let killed = apply(
        &state,
        PositionEvent::Kill {
            ordering: key(31),
            engaged: true,
        },
    );
    assert!(matches!(
        step(&killed, pyramid(32, "pyramid1", 1_650, 50)),
        Err(PositionError::InvariantViolated(
            Invariant::KillNewRiskBlocked
        ))
    ));
    // One at a time: a second while the first works.
    let one = apply(&state, pyramid(31, "pyramid1", 1_650, 50));
    assert!(refused(&one, pyramid(32, "pyramid2", 1_700, 25)));
    // The order id is the attribution key: never reused.
    assert!(refused(
        &state,
        PositionEvent::PyramidRequested {
            ordering: key(31),
            rung_id: rung_id("pyramid1"),
            limit: price(1_650),
            qty: shares(50),
            order_id: order("entry"),
        }
    ));
}

#[test]
fn an_add_waits_until_the_plan_is_withdrawn() {
    let leg = stock_position::LadderRung::new(
        rung_id("leg2"),
        RungKind::Ladder,
        price(1_450),
        shares(50),
    )
    .expect("leg");
    let state = PositionState::open_entry(EntryOpen {
        pin: pin(),
        instrument_id: InstrumentId::new("KRX:000000").expect("instrument"),
        order_id: order("entry"),
        qty: shares(50),
        limit_price: price(1_500),
        initial_stop: Some(price(1_400)),
        initial_risk_1r: money(10_000),
        ladder: PlannedLadder::new(vec![leg]).expect("plan"),
        sleeve: Sleeve::Swing,
        reservation: Reservation::new(ReservationClass::HardReserved, shares(50), price(1_500))
            .expect("claim"),
        opened_at_seq: key(1),
        clock_ns: 1_000,
    })
    .expect("open");
    let state = apply(
        &state,
        PositionEvent::Fill {
            ordering: key(2),
            fill_id: FillId::new("f-entry").expect("fill"),
            order_id: order("entry"),
            side: Side::Buy,
            qty: shares(50),
            price: price(1_500),
        },
    );
    let state = marked(&state, 3, 1_650);
    assert!(matches!(
        step(&state, pyramid(4, "pyramid1", 1_650, 25)),
        Err(PositionError::UnplannedAdd(_))
    ));
    let state = apply(
        &state,
        PositionEvent::RungDiscarded {
            ordering: key(4),
            tranche_idx: 0,
        },
    );
    assert!(step(&state, pyramid(5, "pyramid1", 1_650, 25)).is_ok());
}

#[test]
fn three_adds_each_half_the_last_then_no_more() {
    let mut state = tp1_locked();
    let mut seq = 40;
    for (n, (at, qty)) in [(1_650, 50), (1_700, 25), (1_750, 12)]
        .into_iter()
        .enumerate()
    {
        let id = format!("pyramid{}", n + 1);
        state = marked(&state, seq, at);
        state = apply(&state, pyramid(seq + 1, &id, at, qty));
        state = apply(
            &state,
            PositionEvent::Fill {
                ordering: key(seq + 2),
                fill_id: FillId::new(format!("f-{id}")).expect("fill"),
                order_id: order(&format!("o-{id}")),
                side: Side::Buy,
                qty: shares(qty),
                price: price(at),
            },
        );
        assert!(
            state.planned_risk().expect("risk").raw() <= 10_000,
            "add {n}"
        );
        seq += 3;
    }
    let book = state.pyramid_book().expect("book");
    assert_eq!((book.adds_taken, book.last_add_qty), (3, Some(12)));
    state = marked(&state, seq, 1_800);
    assert!(step(&state, pyramid(seq + 1, "pyramid4", 1_800, 6)).is_err());
}

#[test]
fn an_add_that_bought_nothing_is_not_one_of_the_three() {
    let state = tp1_locked();
    let state = apply(&state, pyramid(50, "pyramid1", 1_650, 50));
    let state = apply(
        &state,
        PositionEvent::CancelRequested {
            ordering: key(51),
            order_id: order("o-pyramid1"),
        },
    );
    let state = apply(
        &state,
        PositionEvent::CancelAck {
            ordering: key(52),
            order_id: order("o-pyramid1"),
            released_qty: shares(50),
        },
    );
    let book = state.pyramid_book().expect("book");
    assert_eq!(
        (book.adds_taken, book.last_add_qty, book.add_live),
        (0, None, false)
    );
    // The next is again half the base, and the plan still validates.
    let state = marked(&state, 53, 1_700);
    let next = step(&state, pyramid(54, "pyramid2", 1_700, 50)).expect("again");
    assert!(PlannedLadder::new(next.next.ladder().rungs().to_vec()).is_ok());
}

#[test]
fn a_restarted_lot_attributes_its_add_fill_by_order_id() {
    let state = apply(&tp1_locked(), pyramid(60, "pyramid1", 1_650, 50));
    let wire = serde_json::to_string(&state).expect("serialize");
    let restored: PositionState = serde_json::from_str(&wire).expect("restore");
    assert_eq!(restored, state);
    let filled = apply(
        &restored,
        PositionEvent::Fill {
            ordering: key(61),
            fill_id: FillId::new("f-restart").expect("fill"),
            order_id: order("o-pyramid1"),
            side: Side::Buy,
            qty: shares(50),
            price: price(1_650),
        },
    );
    let (_, rung) = filled
        .ladder()
        .by_order(&order("o-pyramid1"))
        .expect("rung");
    assert_eq!(rung.status(), RungStatus::Filled);
    assert_eq!(filled.qty(), shares(110));
    assert_eq!(filled.phase(), PositionPhase::Open);
}

#[test]
fn an_add_waits_for_the_plan_and_needs_an_entry_order_lot() {
    // A lot opened by its fill has no base its orders record.
    let opened = PositionState::open(stock_position::PositionOpen {
        pin: pin(),
        instrument_id: InstrumentId::new("KRX:000000").expect("instrument"),
        qty: shares(100),
        avg_price: price(1_500),
        initial_stop: Some(price(1_400)),
        initial_risk_1r: money(10_000),
        ladder: PlannedLadder::empty(),
        sleeve: Sleeve::Swing,
        reservation: Reservation::new(ReservationClass::HardReserved, shares(100), price(1_500))
            .expect("claim"),
        opened_at_seq: key(1),
        clock_ns: 1_000,
    })
    .expect("open");
    let opened = marked(&opened, 2, 1_650);
    assert!(opened.pyramid_book().is_none());
    assert!(step(&opened, pyramid(3, "pyramid1", 1_650, 50)).is_err());
}

/// MUST-FIX (2026-10-04 audit): the stop an add's fill raises lands on the
/// tick grid **above** the exact `new_avg − 1R/new_qty` — a breach is a grid
/// price, so a stop between ticks would fire a tick below the 1R level — and
/// the add's "stop below the new average" gate judges that grid level.
#[test]
fn the_1r_raise_lands_on_the_tick_grid_above_the_exact_level() {
    let gridded = ctx().with_tick_market(stock_domain::market::MarketId::Kr);
    // 100 at 10,000, stop 9,000 (1R 100,000), marked 11,500; add 50 at 11,500.
    let (state, seq) = bought(100, 10_000, 9_000);
    let state = marked(&state, seq, 11_500);
    let state = reduce_position(
        &state,
        &pyramid(seq + 1, "pyramid1", 11_500, 50),
        &gridded,
        &HoldPolicy,
    )
    .expect("add")
    .next;
    let fill = PositionEvent::Fill {
        ordering: key(seq + 2),
        fill_id: FillId::new("f-grid").expect("fill"),
        order_id: order("o-pyramid1"),
        side: Side::Buy,
        qty: shares(50),
        price: price(11_500),
    };
    // 1,575,000 for 150: exact ceil(1,475,000 / 150) = 9,834; the 10-won grid
    // of the 5,000–20,000 band puts it at 9,840.
    let exact = reduce_position(&state, &fill, &ctx(), &HoldPolicy).expect("fill");
    assert_eq!(exact.next.stop(), Some(price(9_834)));
    let on_grid = reduce_position(&state, &fill, &gridded, &HoldPolicy).expect("fill");
    assert_eq!(on_grid.next.stop(), Some(price(9_840)));
    assert!(on_grid.next.planned_risk().expect("risk").raw() <= 100_000);

    // The policy promises the same grid level.
    let verdict = propose_pyramid(
        &PyramidInputs {
            market: stock_domain::market::MarketId::Kr,
            mark: price(11_500),
            prior_high_water: price(11_400),
            entry: price(10_000),
            per_share_risk: price(1_000),
            current_stop: price(9_000),
            qty_open: shares(100),
            cost_basis: money(1_000_000),
            risk_1r: money(100_000),
            base_qty: shares(100),
            last_add_qty: None,
            adds_taken: 0,
            lean: Some(ForecastLean::Add),
        },
        &PyramidParams::canonical().expect("params"),
    )
    .expect("decision");
    assert_eq!(
        verdict,
        PyramidVerdict::Add {
            qty: shares(50),
            limit: price(11_500),
            projected_stop: price(9_840),
        }
    );
}
