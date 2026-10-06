//! `STRATEGY.md` §7-1 policy goldens (S8 D ③ W5).
//!
//! Two halves:
//!
//! * **parity** — every case in `fixtures/policy_parity.json` is an observation
//!   of the Python original (`stockbot/position/{stop_manager,
//!   take_profit_manager,time_stop,trail_defer,dynamic_manage,
//!   conviction_modulate}.py`), produced by
//!   `scratchpad/gen_policy_parity.py` under `.venv/Scripts/python.exe`. Prices
//!   are whole KRW (scale 0) inside the 1 KRW KRX tick band, and the comparison
//!   is integer after tick alignment. Nothing in that file was hand-computed:
//!   the parity memo for S8 B records that hand-computed fixtures pass and then
//!   diverge.
//! * **lattice** — the §7-1 branch order, the fallback gate on the break-even
//!   arm, "unknown never fires", and one end-to-end pass through
//!   [`reduce_position`] proving the reducer refuses a policy that lowers a stop.

use serde_json::Value;
use stock_domain::instrument::InstrumentId;
use stock_domain::market::MarketId;
use stock_domain::numeric::{Money, Price, Qty};
use stock_domain::package::PositionPin;
use stock_domain::quality::Quality;
use stock_domain::time::{Deadline, DeadlineClass, MissPolicy, OrderingKey};
use stock_position::policies::{breakeven, giveback, protective, take_profit, time_stop, trail};
use stock_position::{
    ForecastLean, Invariant, LadderStage, ManageFacts, ManageFactsInput, PlannedLadder,
    PolicyContext, PositionError, PositionEvent, PositionIntent, PositionOpen, PositionPhase,
    PositionPolicy, PositionState, PromotionGate, Proposal, Purpose, Ratio, ReasonCode,
    Reservation, ReservationClass, Rule, Side, Sleeve, StrategyParams, StrategyPolicy, Tp1Anchor,
    Transition, align_limit, align_stop, reduce_position,
};

const PARITY: &str = include_str!("fixtures/policy_parity.json");

/// Whole KRW, so the fixture's integers are the raw values.
const SCALE: u8 = 0;
const ENTRY: i64 = 1_500;
const RISK: i64 = 100;

// ── small constructors ───────────────────────────────────────────────────────

fn price(raw: i64) -> Price {
    Price::new(raw, SCALE).expect("price")
}

fn shares(raw: i64) -> Qty {
    Qty::new(raw, 0).expect("qty")
}

fn money(raw: i64) -> Money {
    Money::new(raw, SCALE).expect("money")
}

fn key(seq: u64) -> OrderingKey {
    OrderingKey {
        engine_delivery_seq: seq,
        priority_class: 0,
        source_seq: seq,
        stable_id: format!("evt-{seq:04}"),
    }
}

/// A package hash has the one shape `PositionPin::new` accepts: 64
/// lower-case hex characters, the output of `stock_domain::package::package_hash`.
const PACKAGE_HASH: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

fn pin() -> PositionPin {
    PositionPin::new(
        "S04_SWING_BREAKOUT".to_string(),
        PACKAGE_HASH.to_string(),
        "1.0.0".to_string(),
        "scn-1".to_string(),
        1,
        "pm-1.0".to_string(),
        "dec-1".to_string(),
        "S04_SWING_BREAKOUT".to_string(),
    )
    .expect("pin")
}

fn ctx_with(quality: Quality) -> PolicyContext {
    PolicyContext::new(
        quality,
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

fn ctx() -> PolicyContext {
    ctx_with(Quality::Healthy)
}

/// 100 shares at 1,500 KRW, initial stop 1,400 (R = 100), 1R budget = 10,000.
fn lot(current_stop: Option<i64>, sleeve: Sleeve) -> PositionState {
    let state = PositionState::open(PositionOpen {
        pin: pin(),
        instrument_id: InstrumentId::new("KRX:005930").expect("instrument"),
        qty: shares(100),
        avg_price: price(ENTRY),
        initial_stop: Some(price(ENTRY - RISK)),
        initial_risk_1r: money(100 * RISK),
        ladder: PlannedLadder::empty(),
        sleeve,
        reservation: Reservation::new(ReservationClass::HardReserved, shares(100), price(ENTRY))
            .expect("reservation"),
        opened_at_seq: key(1),
        clock_ns: 1_000,
    })
    .expect("open");
    match current_stop {
        Some(raw) => state.with_stop(price(raw)),
        None => state,
    }
}

fn swing() -> PositionState {
    lot(None, Sleeve::Swing)
}

#[derive(Clone, Copy)]
struct Facts {
    stage: LadderStage,
    high_water: Option<i64>,
    atr_at_entry: Option<i64>,
    bars_held: Option<u32>,
    trading_days_held: Option<u32>,
    entry_structure_lo: Option<i64>,
    target_at_entry: Option<i64>,
    lean: Option<ForecastLean>,
    forecast_axes: u8,
}

impl Facts {
    /// Every optional fact unknown — the shape that must never fire a rung.
    const fn unknown(stage: LadderStage) -> Facts {
        Facts {
            stage,
            high_water: None,
            atr_at_entry: None,
            bars_held: None,
            trading_days_held: None,
            entry_structure_lo: None,
            target_at_entry: None,
            lean: None,
            forecast_axes: 0,
        }
    }

    fn build(self) -> ManageFacts {
        ManageFacts::new(ManageFactsInput {
            market: MarketId::Kr,
            stage: self.stage,
            high_water: self.high_water.map(price),
            atr_at_entry: self.atr_at_entry.map(price),
            bars_held: self.bars_held,
            trading_days_held: self.trading_days_held,
            entry_structure_lo: self.entry_structure_lo.map(price),
            target_at_entry: self.target_at_entry.map(price),
            lean: self.lean,
            forecast_axes: self.forecast_axes,
            risk_anchor_stop: None,
            pyramid: None,
            ladder: None,
        })
        .expect("facts")
    }
}

fn params() -> StrategyParams {
    StrategyParams::canonical().expect("params")
}

fn policy(facts: Facts) -> StrategyPolicy {
    StrategyPolicy::with_facts(params(), facts.build())
}

fn tick(seq: u64, last: i64, structure_low: Option<i64>) -> PositionEvent {
    PositionEvent::MarketData {
        ordering: key(seq),
        last: price(last),
        structure_low: structure_low.map(price),
    }
}

fn fired(state: &PositionState, facts: Facts, last: i64, swing_low: Option<i64>) -> Option<Rule> {
    policy(facts)
        .evaluate(state, &tick(10, last, swing_low))
        .expect("evaluate")
        .map(|f| f.rule)
}

// ── fixture plumbing ─────────────────────────────────────────────────────────

fn doc() -> Value {
    serde_json::from_str(PARITY).expect("policy_parity.json")
}

fn cases(doc: &Value, rule: &str) -> Vec<Value> {
    doc["cases"]
        .as_array()
        .expect("cases array")
        .iter()
        .filter(|c| c["rule"] == rule)
        .cloned()
        .collect()
}

fn id(case: &Value) -> String {
    case["id"].as_str().expect("id").to_string()
}

fn int(case: &Value, section: &str, field: &str) -> i64 {
    case[section][field]
        .as_i64()
        .unwrap_or_else(|| panic!("{}.{section}.{field} is not an integer", id(case)))
}

fn opt_int(case: &Value, section: &str, field: &str) -> Option<i64> {
    case[section][field].as_i64()
}

fn flag(case: &Value, section: &str, field: &str) -> bool {
    case[section][field]
        .as_bool()
        .unwrap_or_else(|| panic!("{}.{section}.{field} is not a bool", id(case)))
}

fn text(case: &Value, section: &str, field: &str) -> String {
    case[section][field]
        .as_str()
        .unwrap_or_else(|| panic!("{}.{section}.{field} is not a string", id(case)))
        .to_string()
}

/// The fixture states its thresholds as the decimals `STRATEGY.md` §7-1 uses;
/// the port holds them as exact fractions. This is the only translation, and it
/// refuses anything outside the canonical table rather than approximating.
fn ratio_of(case: &Value, section: &str, field: &str) -> Ratio {
    let value = case[section][field]
        .as_f64()
        .unwrap_or_else(|| panic!("{}.{section}.{field} is not a number", id(case)));
    let (num, den) = if value == 0.0 {
        (0, 1)
    } else if value == 0.001 {
        (1, 1_000)
    } else if value == 0.3 {
        (3, 10)
    } else if value == 0.35 {
        (7, 20)
    } else if value == 0.4 {
        (2, 5)
    } else if value == 0.5 {
        (1, 2)
    } else if value == 0.75 {
        (3, 4)
    } else if value == 1.0 {
        (1, 1)
    } else if value == 2.0 {
        (2, 1)
    } else if value == 3.0 {
        (3, 1)
    } else {
        panic!("{}: no exact ratio declared for {value}", id(case))
    };
    Ratio::new(num, den).expect("ratio")
}

fn lean_of(case: &Value, section: &str, field: &str) -> Option<ForecastLean> {
    Some(ForecastLean::from_code(&text(case, section, field)).expect("lean"))
}

// ─────────────────────────────────────────────────────────────────────────────
// parity
// ─────────────────────────────────────────────────────────────────────────────

#[test]
fn parity_fixture_covers_every_rule() {
    let doc = doc();
    let all = doc["cases"].as_array().expect("cases");
    assert_eq!(all.len(), 54, "case count changed — regenerate and re-read");
    for rule in [
        "protective",
        "giveback",
        "reverse_signal",
        "structure_raise",
        "breakeven",
        "tp1",
        "tp2",
        "trail",
        "trail_defer",
        "time_stop",
    ] {
        assert!(
            cases(&doc, rule).len() >= 2,
            "{rule} needs at least a fire and a no-fire case"
        );
    }
    assert_eq!(doc["price_scale"], 0);
    assert_eq!(doc["market"], "KR");
}

#[test]
fn parity_protective_stop_hit() {
    let doc = doc();
    for case in cases(&doc, "protective") {
        let got = protective::stop_breached(
            price(int(&case, "inputs", "mark")),
            price(int(&case, "inputs", "current_stop")),
        );
        assert_eq!(got, flag(&case, "python", "fires"), "{}", id(&case));
    }
}

#[test]
fn parity_giveback() {
    let doc = doc();
    for case in cases(&doc, "giveback") {
        let got = giveback::should_giveback_exit(&giveback::GivebackInputs {
            entry: price(int(&case, "inputs", "entry")),
            per_share_risk: price(int(&case, "inputs", "per_share_risk")),
            high_water: price(int(&case, "inputs", "high_water")),
            mark: price(int(&case, "inputs", "mark")),
            arm_r: ratio_of(&case, "inputs", "giveback_arm_r"),
            frac: ratio_of(&case, "inputs", "giveback_frac"),
        })
        .expect("giveback");
        assert_eq!(got, flag(&case, "python", "fires"), "{}", id(&case));
    }
}

#[test]
fn parity_reverse_signal() {
    let doc = doc();
    for case in cases(&doc, "reverse_signal") {
        let entry = int(&case, "inputs", "entry");
        let high_water = int(&case, "inputs", "high_water");
        let mark = int(&case, "inputs", "mark");
        let structure = opt_int(&case, "inputs", "entry_structure_lo");
        let broken = structure.is_some_and(|level| mark < level);
        assert_eq!(
            broken,
            flag(&case, "python", "structure_broken"),
            "{} structure_broken",
            id(&case)
        );
        let got = giveback::should_reverse_signal_exit(&giveback::ReverseSignalInputs {
            lean: lean_of(&case, "inputs", "lean"),
            mfe_numerator: (high_water - entry).max(0),
            per_share_risk: price(int(&case, "inputs", "per_share_risk")),
            structure_broken: broken,
            forecast_axes: u8::try_from(int(&case, "inputs", "forecast_axes")).expect("axes"),
            min_mfe_r: ratio_of(&case, "inputs", "min_mfe_r"),
            min_axes: 2,
        })
        .expect("reverse signal");
        assert_eq!(got, flag(&case, "python", "fires"), "{}", id(&case));
    }
}

#[test]
fn parity_structure_raise() {
    let doc = doc();
    let stop_below = Ratio::new(1, 1_000).expect("ratio");
    for case in cases(&doc, "structure_raise") {
        let mark = price(int(&case, "inputs", "mark"));
        let current = price(int(&case, "inputs", "current_stop"));
        let consumed =
            trail::structure_trail_lo(opt_int(&case, "inputs", "swing_low").map(price), Some(mark));
        assert_eq!(
            consumed.map(|p| p.raw()),
            opt_int(&case, "python", "consumed_swing_low"),
            "{} consumed_swing_low",
            id(&case)
        );
        let candidate = trail::structure_lo_raise_candidate(current, consumed, mark, stop_below)
            .expect("structure raise");
        let aligned = candidate.map(|c| align_stop(MarketId::Kr, c).expect("align").raw());
        assert_eq!(
            aligned,
            opt_int(&case, "python", "candidate_tick_down"),
            "{} candidate",
            id(&case)
        );
        assert_eq!(
            aligned.is_some_and(|raw| raw > current.raw()),
            flag(&case, "python", "fires"),
            "{} fires",
            id(&case)
        );
    }
}

#[test]
fn parity_breakeven_arm() {
    let doc = doc();
    for case in cases(&doc, "breakeven") {
        let entry = int(&case, "inputs", "entry");
        let high_water = int(&case, "inputs", "high_water");
        let current = price(int(&case, "inputs", "current_stop"));
        let armed = breakeven::arm_breakeven_stop(&breakeven::ArmInputs {
            current_stop: current,
            entry: price(entry),
            per_share_risk: price(int(&case, "inputs", "per_share_risk")),
            mfe_numerator: Some((high_water - entry).max(0)),
            arm_r: ratio_of(&case, "inputs", "arm_r"),
            lock_r: ratio_of(&case, "inputs", "lock_r"),
            mark: price(int(&case, "inputs", "mark")),
        })
        .expect("arm");
        let aligned = align_stop(MarketId::Kr, armed).expect("align");
        assert_eq!(
            aligned.raw(),
            int(&case, "python", "armed_tick_down"),
            "{} armed",
            id(&case)
        );
        assert_eq!(
            aligned.raw() > current.raw(),
            flag(&case, "python", "fires"),
            "{} fires",
            id(&case)
        );
    }
}

#[test]
fn parity_tp1() {
    let doc = doc();
    for case in cases(&doc, "tp1") {
        let entry = price(int(&case, "inputs", "entry"));
        let current = price(int(&case, "inputs", "current_stop"));
        let anchor = Tp1Anchor::from_code(&text(&case, "inputs", "anchor")).expect("anchor");
        let level = take_profit::tp1_target_price(&take_profit::Tp1Inputs {
            entry,
            per_share_risk: price(int(&case, "inputs", "per_share_risk")),
            tp1_r: ratio_of(&case, "inputs", "tp1_r"),
            anchor,
            target_at_entry: opt_int(&case, "inputs", "target_at_entry").map(price),
        })
        .expect("tp1 target");
        assert_eq!(
            align_limit(MarketId::Kr, level).expect("align").raw(),
            int(&case, "python", "target_tick_up"),
            "{} target",
            id(&case)
        );
        let qty = take_profit::scale_out_qty(
            shares(int(&case, "inputs", "qty_open")),
            ratio_of(&case, "inputs", "tp1_fraction"),
        )
        .expect("scale out");
        assert_eq!(
            qty.raw(),
            int(&case, "python", "scale_out_qty"),
            "{} qty",
            id(&case)
        );
        let new_stop = breakeven::breakeven_stop(current, entry);
        assert_eq!(
            align_stop(MarketId::Kr, new_stop).expect("align").raw(),
            int(&case, "python", "new_stop_tick_down"),
            "{} new_stop",
            id(&case)
        );
        let fires = int(&case, "inputs", "mark") >= level.raw() && qty.raw() >= 1;
        assert_eq!(fires, flag(&case, "python", "fires"), "{} fires", id(&case));
    }
}

#[test]
fn parity_tp2() {
    let doc = doc();
    for case in cases(&doc, "tp2") {
        let entry = price(int(&case, "inputs", "entry"));
        let risk = price(int(&case, "inputs", "per_share_risk"));
        let current = price(int(&case, "inputs", "current_stop"));
        let level = take_profit::tp_target(entry, risk, ratio_of(&case, "inputs", "tp2_r"))
            .expect("tp2 target");
        assert_eq!(
            align_limit(MarketId::Kr, level).expect("align").raw(),
            int(&case, "python", "target_tick_up"),
            "{} target",
            id(&case)
        );
        let qty = take_profit::scale_out_qty(
            shares(int(&case, "inputs", "qty_open")),
            ratio_of(&case, "inputs", "tp2_fraction"),
        )
        .expect("scale out");
        assert_eq!(
            qty.raw(),
            int(&case, "python", "scale_out_qty"),
            "{} qty",
            id(&case)
        );
        let new_stop = trail::trail_stop(&trail::TrailInputs {
            current_stop: current,
            high_water: price(int(&case, "inputs", "high_water")),
            per_share_risk: risk,
            trail_r: ratio_of(&case, "inputs", "trail_r"),
            atr_at_entry: opt_int(&case, "inputs", "atr_entry").map(price),
            chandelier_mult: Some(ratio_of(&case, "inputs", "chandelier_mult")),
            structure_lo: None,
            structure_buffer_atr_mult: None,
        })
        .expect("trail");
        assert_eq!(
            align_stop(MarketId::Kr, new_stop).expect("align").raw(),
            int(&case, "python", "new_stop_tick_down"),
            "{} new_stop",
            id(&case)
        );
        let fires = int(&case, "inputs", "mark") >= level.raw() && qty.raw() >= 1;
        assert_eq!(fires, flag(&case, "python", "fires"), "{} fires", id(&case));
    }
}

#[test]
fn parity_trail() {
    let doc = doc();
    for case in cases(&doc, "trail") {
        let current = price(int(&case, "inputs", "current_stop"));
        let mark = price(int(&case, "inputs", "mark"));
        let candidate = trail::trail_stop(&trail::TrailInputs {
            current_stop: current,
            high_water: price(int(&case, "inputs", "high_water")),
            per_share_risk: price(int(&case, "inputs", "per_share_risk")),
            trail_r: ratio_of(&case, "inputs", "trail_r"),
            atr_at_entry: opt_int(&case, "inputs", "atr_entry").map(price),
            chandelier_mult: Some(ratio_of(&case, "inputs", "chandelier_mult")),
            structure_lo: trail::structure_trail_lo(
                opt_int(&case, "inputs", "swing_low").map(price),
                Some(mark),
            ),
            structure_buffer_atr_mult: Some(ratio_of(&case, "inputs", "structure_buffer_atr_mult")),
        })
        .expect("trail");
        let aligned = align_stop(MarketId::Kr, candidate).expect("align");
        assert_eq!(
            aligned.raw(),
            int(&case, "python", "candidate_tick_down"),
            "{} candidate",
            id(&case)
        );
        assert_eq!(
            aligned.raw() > current.raw(),
            flag(&case, "python", "fires"),
            "{} fires",
            id(&case)
        );
    }
}

#[test]
fn parity_trail_defer() {
    let doc = doc();
    for case in cases(&doc, "trail_defer") {
        let got = trail::should_defer_trail_raise(&trail::DeferInputs {
            lean: lean_of(&case, "inputs", "lean"),
            candidate_stop: price(int(&case, "inputs", "candidate")),
            current_stop: price(int(&case, "inputs", "current_stop")),
            mark: price(int(&case, "inputs", "mark")),
            per_share_risk: price(int(&case, "inputs", "per_share_risk")),
            danger_r: ratio_of(&case, "inputs", "danger_r"),
        })
        .expect("defer");
        assert_eq!(got, flag(&case, "python", "deferred"), "{}", id(&case));
    }
}

#[test]
fn parity_time_stop() {
    let doc = doc();
    for case in cases(&doc, "time_stop") {
        let entry = int(&case, "inputs", "entry");
        let high_water = int(&case, "inputs", "high_water");
        let stage = match text(&case, "inputs", "stage").as_str() {
            "initial_risk" => LadderStage::InitialRisk,
            "tp1_locked" => LadderStage::Tp1Locked,
            "runner" => LadderStage::Runner,
            other => panic!("unmapped python stage {other}"),
        };
        let got = time_stop::should_time_stop(&time_stop::TimeStopInputs {
            stage,
            bars_held: opt_int(&case, "inputs", "bars_held")
                .map(|b| u32::try_from(b).expect("bars")),
            mfe_numerator: (high_water - entry).max(0),
            per_share_risk: price(int(&case, "inputs", "per_share_risk")),
            stall_bars: u32::try_from(int(&case, "inputs", "stall_bars")).expect("stall"),
            min_mfe_r: ratio_of(&case, "inputs", "min_mfe_r"),
        })
        .expect("time stop");
        assert_eq!(got, flag(&case, "python", "fires"), "{}", id(&case));
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// lattice — branch order
// ─────────────────────────────────────────────────────────────────────────────

#[test]
fn protective_stop_preempts_giveback() {
    // Mark at the stop AND a 1R winner that handed back everything: ③ wins.
    let state = swing();
    let facts = Facts {
        high_water: Some(1_600),
        ..Facts::unknown(LadderStage::InitialRisk)
    };
    assert!(
        giveback::should_giveback_exit(&giveback::GivebackInputs {
            entry: price(ENTRY),
            per_share_risk: price(RISK),
            high_water: price(1_600),
            mark: price(1_400),
            arm_r: params().giveback_arm_r,
            frac: params().giveback_frac,
        })
        .expect("giveback"),
        "the lower rung must really be armed, or this proves nothing"
    );
    assert_eq!(
        fired(&state, facts, 1_400, None),
        Some(Rule::ProtectiveStop)
    );
}

#[test]
fn giveback_preempts_structure_breakeven() {
    // 1R excursion, 40% handed back, and a confirmed swing low that would raise
    // the stop. `P1 EXIT` preempts `P3 TIGHTEN` (the M-L1 inversion fix).
    let state = swing();
    let facts = Facts {
        high_water: Some(1_600),
        ..Facts::unknown(LadderStage::InitialRisk)
    };
    assert_eq!(
        fired(&state, facts, 1_560, Some(1_550)),
        Some(Rule::Giveback)
    );
    // Same tick without the giveback: the structure rung is what fires.
    let calm = Facts {
        high_water: Some(1_565),
        ..Facts::unknown(LadderStage::InitialRisk)
    };
    assert_eq!(
        fired(&state, calm, 1_560, Some(1_550)),
        Some(Rule::StructureBreakeven)
    );
}

#[test]
fn reverse_signal_preempts_time_stop() {
    // Both are loser exits and both are armed on this tick; ③.42 is above ⑧.
    let state = swing();
    let facts = Facts {
        high_water: Some(1_540),
        bars_held: Some(9),
        entry_structure_lo: Some(1_450),
        lean: Some(ForecastLean::Exit),
        forecast_axes: 2,
        ..Facts::unknown(LadderStage::InitialRisk)
    };
    assert_eq!(fired(&state, facts, 1_440, None), Some(Rule::ReverseSignal));
    // Drop the lean to unknown and the same tick falls through to ⑧.
    let no_lean = Facts {
        lean: None,
        ..facts
    };
    assert_eq!(fired(&state, no_lean, 1_440, None), Some(Rule::TimeStop));
}

#[test]
fn holding_limit_preempts_time_stop() {
    let state = swing();
    let facts = Facts {
        high_water: Some(1_540),
        bars_held: Some(9),
        trading_days_held: Some(60),
        ..Facts::unknown(LadderStage::InitialRisk)
    };
    assert_eq!(fired(&state, facts, 1_460, None), Some(Rule::HoldingLimit));
    let inside = Facts {
        trading_days_held: Some(59),
        ..facts
    };
    assert_eq!(fired(&state, inside, 1_460, None), Some(Rule::TimeStop));
}

#[test]
fn holding_limit_never_fires_on_accumulate() {
    // §7-2 gives ACCUMULATE a twelve-month review, not the SWING horizon.
    let state = lot(None, Sleeve::Accumulate);
    let facts = Facts {
        high_water: Some(1_540),
        trading_days_held: Some(600),
        ..Facts::unknown(LadderStage::InitialRisk)
    };
    assert_eq!(fired(&state, facts, 1_460, None), None);
}

#[test]
fn structure_breakeven_preempts_the_fallback_arm() {
    // MFE 0.9R clears both arms. With a usable swing low, ③.43 wins.
    let state = swing();
    let facts = Facts {
        high_water: Some(1_590),
        ..Facts::unknown(LadderStage::InitialRisk)
    };
    assert_eq!(
        fired(&state, facts, 1_580, Some(1_550)),
        Some(Rule::StructureBreakeven)
    );
}

#[test]
fn fallback_arm_is_refused_while_any_structure_is_usable() {
    // §7-1: the 0.75R fallback is reachable only when there are zero usable
    // structures. Here a swing low exists and is consumable, but its candidate
    // (1,550 x 0.999 = 1,548) does not clear the stop already at 1,560 — so
    // ③.43 does not fire, and ③.5 must NOT step in behind it.
    let state = lot(Some(1_560), Sleeve::Swing);
    let facts = Facts {
        high_water: Some(1_590),
        ..Facts::unknown(LadderStage::InitialRisk)
    };
    assert_eq!(fired(&state, facts, 1_580, Some(1_550)), None);
    // Remove the structure and the fallback arm becomes reachable again — with
    // a stop below entry so the raise is real.
    let bare = lot(Some(1_450), Sleeve::Swing);
    assert_eq!(fired(&bare, facts, 1_580, None), Some(Rule::BreakevenArm));
}

#[test]
fn fallback_arm_fires_at_exactly_075r_and_not_below() {
    let state = swing();
    let at = Facts {
        high_water: Some(ENTRY + 75),
        ..Facts::unknown(LadderStage::InitialRisk)
    };
    assert_eq!(fired(&state, at, 1_570, None), Some(Rule::BreakevenArm));
    let below = Facts {
        high_water: Some(ENTRY + 74),
        ..Facts::unknown(LadderStage::InitialRisk)
    };
    assert_eq!(fired(&state, below, 1_570, None), None);
}

#[test]
fn fallback_arm_defers_while_the_lock_is_not_below_the_mark() {
    // MFE past the arm but the mark is at entry: arming there guarantees an exit
    // at a worse price than the lock level, so the rung holds.
    let state = swing();
    let facts = Facts {
        high_water: Some(ENTRY + 90),
        ..Facts::unknown(LadderStage::InitialRisk)
    };
    assert_eq!(fired(&state, facts, ENTRY, None), None);
}

#[test]
fn tp1_takes_forty_percent_and_moves_the_stop_to_breakeven() {
    let state = swing();
    let facts = Facts {
        high_water: Some(1_600),
        ..Facts::unknown(LadderStage::InitialRisk)
    };
    let got = policy(facts)
        .evaluate(&state, &tick(10, 1_600, None))
        .expect("evaluate")
        .expect("fired");
    assert_eq!(got.rule, Rule::TakeProfit1);
    assert_eq!(
        got.proposal,
        Proposal::Reduce {
            qty: shares(40),
            limit: price(1_600),
            stop_to: Some(price(ENTRY)),
        }
    );
}

#[test]
fn tp1_holds_when_the_fraction_floors_to_zero_shares() {
    // Two shares x 40% floors to zero: never a sub-one-share order, and the
    // lattice falls through instead of inventing one.
    let tiny = PositionState::open(PositionOpen {
        pin: pin(),
        instrument_id: InstrumentId::new("KRX:005930").expect("instrument"),
        qty: shares(2),
        avg_price: price(ENTRY),
        initial_stop: Some(price(ENTRY - RISK)),
        initial_risk_1r: money(2 * RISK),
        ladder: PlannedLadder::empty(),
        sleeve: Sleeve::Swing,
        reservation: Reservation::new(ReservationClass::HardReserved, shares(2), price(ENTRY))
            .expect("reservation"),
        opened_at_seq: key(1),
        clock_ns: 1_000,
    })
    .expect("open");
    let facts = Facts {
        high_water: Some(1_600),
        ..Facts::unknown(LadderStage::InitialRisk)
    };
    assert_eq!(fired(&tiny, facts, 1_600, None), None);
}

#[test]
fn tp2_takes_half_and_starts_the_trail() {
    let state = lot(Some(ENTRY), Sleeve::Swing);
    let facts = Facts {
        high_water: Some(1_700),
        atr_at_entry: Some(20),
        ..Facts::unknown(LadderStage::Tp1Locked)
    };
    let got = policy(facts)
        .evaluate(&state, &tick(10, 1_700, None))
        .expect("evaluate")
        .expect("fired");
    assert_eq!(got.rule, Rule::TakeProfit2);
    assert_eq!(
        got.proposal,
        Proposal::Reduce {
            qty: shares(50),
            limit: price(1_700),
            // max(1700-100, 1700-60) = 1,640.
            stop_to: Some(price(1_640)),
        }
    );
}

#[test]
fn runner_trail_raises_and_defers() {
    let state = lot(Some(1_500), Sleeve::Swing);
    let facts = Facts {
        high_water: Some(1_800),
        atr_at_entry: Some(20),
        ..Facts::unknown(LadderStage::Runner)
    };
    let got = policy(facts)
        .evaluate(&state, &tick(10, 1_790, None))
        .expect("evaluate")
        .expect("fired");
    assert_eq!(got.rule, Rule::RunnerTrail);
    assert_eq!(got.proposal, Proposal::RaiseStop { to: price(1_740) });

    // ADD lean, mark far above the danger band -> the raise is deferred and the
    // stop stays where it is. Deferring is not lowering.
    let add_lean = Facts {
        lean: Some(ForecastLean::Add),
        ..facts
    };
    assert_eq!(fired(&state, add_lean, 1_790, None), None);

    // Same lean, but inside the danger band just above the stop -> tighten anyway.
    let danger = lot(Some(1_770), Sleeve::Swing);
    let deep = Facts {
        lean: Some(ForecastLean::Add),
        high_water: Some(1_880),
        atr_at_entry: Some(20),
        ..Facts::unknown(LadderStage::Runner)
    };
    assert_eq!(fired(&danger, deep, 1_790, None), Some(Rule::RunnerTrail));
}

// ─────────────────────────────────────────────────────────────────────────────
// lattice — the shapes that must stay quiet
// ─────────────────────────────────────────────────────────────────────────────

#[test]
fn every_fact_unknown_fires_nothing() {
    // A calm mark above the stop and below TP1. Every rung that needs a fact —
    // the excursion, the bar count, the lean, the entry ATR, the trading-day
    // count — has none, so none of them fires.
    let state = swing();
    assert_eq!(
        fired(
            &state,
            Facts::unknown(LadderStage::InitialRisk),
            1_520,
            None
        ),
        None
    );
    assert_eq!(
        fired(&state, Facts::unknown(LadderStage::Tp1Locked), 1_520, None),
        None
    );
    // The runner's fixed-R leg is ledger-only (`high_water − 1.0R`), so with no
    // high-water fact it reads the mark and is simply too low to raise 1,400.
    assert_eq!(
        fired(&state, Facts::unknown(LadderStage::Runner), 1_450, None),
        None
    );
    // The chandelier and structure legs stay unevaluated without an entry ATR,
    // which is what keeps that rung byte-identical to the fixed-R trail.
    assert_eq!(
        fired(&state, Facts::unknown(LadderStage::Runner), 1_800, None),
        Some(Rule::RunnerTrail)
    );
    let with_atr = Facts {
        atr_at_entry: Some(20),
        ..Facts::unknown(LadderStage::Runner)
    };
    let bare = policy(Facts::unknown(LadderStage::Runner))
        .evaluate(&state, &tick(10, 1_800, None))
        .expect("evaluate")
        .expect("fired");
    let stamped = policy(with_atr)
        .evaluate(&state, &tick(10, 1_800, None))
        .expect("evaluate")
        .expect("fired");
    assert_eq!(bare.proposal, Proposal::RaiseStop { to: price(1_700) });
    assert_eq!(stamped.proposal, Proposal::RaiseStop { to: price(1_740) });
}

#[test]
fn a_non_market_event_is_quiet() {
    let state = swing();
    let facts = Facts {
        high_water: Some(1_600),
        ..Facts::unknown(LadderStage::InitialRisk)
    };
    let transition = policy(facts)
        .reduce(
            &state,
            &PositionEvent::Clock {
                ordering: key(10),
                now_ns: 2_000,
            },
            &ctx(),
        )
        .expect("reduce");
    assert_eq!(transition.reason, ReasonCode::NoChange);
    assert!(transition.intents.is_empty());
}

#[test]
fn an_untrustworthy_mark_is_never_decided_on() {
    let state = swing();
    let facts = Facts {
        high_water: Some(1_600),
        ..Facts::unknown(LadderStage::InitialRisk)
    };
    // Mark at the stop: the protective rung would fire on a good tick.
    for quality in [
        Quality::Stale,
        Quality::Missing,
        Quality::Unsupported,
        Quality::Conflicted,
    ] {
        let transition = policy(facts)
            .reduce(&state, &tick(10, 1_400, None), &ctx_with(quality))
            .expect("reduce");
        assert!(
            transition.intents.is_empty(),
            "{quality} must not produce an order"
        );
        assert_eq!(transition.next.stop(), state.stop());
    }
    // DEGRADED is usable-but-below-contract and still acts (Python `data_ok`).
    let transition = policy(facts)
        .reduce(&state, &tick(10, 1_400, None), &ctx_with(Quality::Degraded))
        .expect("reduce");
    assert_eq!(transition.reason, ReasonCode::ProtectiveExit);
}

#[test]
fn a_lot_without_a_stop_is_left_to_section_seven_two() {
    // ACCUMULATE opens with no hard stop; the §7-1 lattice has no R to work in.
    let accumulate = PositionState::open(PositionOpen {
        pin: pin(),
        instrument_id: InstrumentId::new("KRX:005930").expect("instrument"),
        qty: shares(100),
        avg_price: price(ENTRY),
        initial_stop: None,
        initial_risk_1r: money(100 * RISK),
        ladder: PlannedLadder::empty(),
        sleeve: Sleeve::Accumulate,
        reservation: Reservation::new(ReservationClass::HardReserved, shares(100), price(ENTRY))
            .expect("reservation"),
        opened_at_seq: key(1),
        clock_ns: 1_000,
    })
    .expect("open");
    let facts = Facts {
        high_water: Some(1_600),
        bars_held: Some(50),
        ..Facts::unknown(LadderStage::InitialRisk)
    };
    assert_eq!(fired(&accumulate, facts, 1_000, None), None);
}

#[test]
fn a_working_exit_is_not_stacked_on() {
    let state = swing().with_phase(PositionPhase::Exiting);
    let facts = Facts {
        high_water: Some(1_600),
        ..Facts::unknown(LadderStage::InitialRisk)
    };
    assert_eq!(fired(&state, facts, 1_400, None), None);
}

#[test]
fn facts_on_another_scale_are_refused_not_rescaled() {
    let state = swing();
    let facts = ManageFacts::new(ManageFactsInput {
        market: MarketId::Kr,
        stage: LadderStage::InitialRisk,
        high_water: Some(Price::new(160_000, 2).expect("price")),
        atr_at_entry: None,
        bars_held: None,
        trading_days_held: None,
        entry_structure_lo: None,
        target_at_entry: None,
        lean: None,
        forecast_axes: 0,
        risk_anchor_stop: None,
        pyramid: None,
        ladder: None,
    })
    .expect("facts");
    let err = StrategyPolicy::with_facts(params(), facts)
        .evaluate(&state, &tick(10, 1_600, None))
        .expect_err("scale mismatch");
    assert!(matches!(err, PositionError::ScaleMismatch(_)), "{err:?}");
}

#[test]
fn a_non_positive_fact_is_a_wiring_bug_not_an_absence() {
    let err = ManageFacts::new(ManageFactsInput {
        market: MarketId::Kr,
        stage: LadderStage::InitialRisk,
        high_water: Some(Price::new(0, SCALE).expect("price")),
        atr_at_entry: None,
        bars_held: None,
        trading_days_held: None,
        entry_structure_lo: None,
        target_at_entry: None,
        lean: None,
        forecast_axes: 0,
        risk_anchor_stop: None,
        pyramid: None,
        ladder: None,
    })
    .expect_err("non-positive high water");
    assert!(matches!(err, PositionError::InvalidField { .. }), "{err:?}");
}

// ─────────────────────────────────────────────────────────────────────────────
// tick grid
// ─────────────────────────────────────────────────────────────────────────────

#[test]
fn the_tick_grid_floors_a_stop_and_ceils_a_limit() {
    // 71,500 KRW sits in the 100 KRW band, so the direction is visible.
    let raw = Price::new(71_549, 0).expect("price");
    assert_eq!(align_stop(MarketId::Kr, raw).expect("stop").raw(), 71_500);
    assert_eq!(align_limit(MarketId::Kr, raw).expect("limit").raw(), 71_600);
}

// ─────────────────────────────────────────────────────────────────────────────
// policy -> reducer
// ─────────────────────────────────────────────────────────────────────────────

#[test]
fn tp1_transition_survives_the_reducer() {
    let state = swing();
    let facts = Facts {
        high_water: Some(1_600),
        ..Facts::unknown(LadderStage::InitialRisk)
    };
    let transition =
        reduce_position(&state, &tick(10, 1_600, None), &ctx(), &policy(facts)).expect("reduce");
    assert_eq!(transition.reason, ReasonCode::ExitEmitted);
    assert_eq!(transition.next.stop(), Some(price(ENTRY)));
    assert_eq!(transition.next.phase(), PositionPhase::Reducing);
    assert_eq!(
        transition.intents,
        vec![
            PositionIntent::order(
                Side::Sell,
                shares(40),
                Some(price(1_600)),
                Purpose::Reduce,
                None,
            )
            .expect("intent"),
            PositionIntent::StopMoved {
                from: Some(price(ENTRY - RISK)),
                to: price(ENTRY),
            },
        ]
    );
}

#[test]
fn a_protective_exit_passes_the_kill_gate() {
    // §8: 청산·보호 SELL 은 kill 게이트 밖. The kill blocks new risk only.
    let state = swing();
    let killed = reduce_position(
        &state,
        &PositionEvent::Kill {
            ordering: key(5),
            engaged: true,
        },
        &ctx(),
        &policy(Facts::unknown(LadderStage::InitialRisk)),
    )
    .expect("kill")
    .next;
    let facts = Facts {
        high_water: Some(1_600),
        ..Facts::unknown(LadderStage::InitialRisk)
    };
    let transition =
        reduce_position(&killed, &tick(10, 1_400, None), &ctx(), &policy(facts)).expect("reduce");
    assert_eq!(transition.reason, ReasonCode::ProtectiveExit);
    assert_eq!(
        transition.intents,
        vec![
            PositionIntent::order(Side::Sell, shares(100), None, Purpose::ProtectiveExit, None,)
                .expect("intent")
        ]
    );
}

/// A policy that proposes the one thing §7-1 forbids: a stop below the
/// break-even level a realised TP1 already locked in.
struct LowerTheStop {
    to: Price,
}

impl PositionPolicy for LowerTheStop {
    fn reduce(
        &self,
        state: &PositionState,
        _event: &PositionEvent,
        _ctx: &PolicyContext,
    ) -> Result<Transition<PositionState, PositionIntent>, PositionError> {
        Ok(Transition {
            next: state.with_stop(self.to),
            intents: vec![PositionIntent::StopMoved {
                from: state.stop(),
                to: self.to,
            }],
            reason: ReasonCode::StopRaised,
        })
    }
}

#[test]
fn a_stop_below_breakeven_after_tp1_is_refused_by_the_reducer() {
    // Post-TP1 shape: the stop is at break-even. A policy that tries to walk it
    // back is refused, and the caller keeps the state it had.
    let locked = lot(Some(ENTRY), Sleeve::Swing);
    let err = reduce_position(
        &locked,
        &tick(10, 1_620, None),
        &ctx(),
        &LowerTheStop {
            to: price(ENTRY - 50),
        },
    )
    .expect_err("a lowered stop must be refused");
    assert_eq!(
        err,
        PositionError::InvariantViolated(Invariant::StopRaiseOnly)
    );
    assert_eq!(locked.stop(), Some(price(ENTRY)));
}
