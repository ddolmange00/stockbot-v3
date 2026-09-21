//! Shadow result schema and divergence goldens (`IMP-80-SHADOW.md` §12–§13,
//! S8 G, ladder 80).
//!
//! # The fixture
//!
//! The same KR name the fill-model goldens use: price scale 0, the 100 KRW
//! tick band (50,000–200,000 KRW), quoted 71,400 / 71,600 so the mid, 71,500,
//! sits on the grid. Costs are `KrCostModel::default_2026` — commission
//! `0.015%` both sides, 증권거래세 `0.20%` on the sell — stated at rate scale 5,
//! so a fee on a scale-0 price is money at **scale 5** and every money field
//! below is therefore scale 5 as well (the module takes
//! `max(price_scale, fee_scale)`).
//!
//! ```text
//! commission only (BUY):  notional x 15   at scale 5
//! commission + tax (SELL): notional x 215 at scale 5
//! ```
//!
//! # The three arms on one intent
//!
//! A MARKET BUY of 100 against the one-point book, reusing the arithmetic the
//! fill-model goldens already pin:
//!
//! | arm | fill price | fee (scale 5) |
//! |---|---|---|
//! | IDEAL | 71,500 (mid) | 107,250,000 |
//! | REALISTIC | 71,700 (offer + 200 ppm impact, up a tick) | 107,550,000 |
//! | STRESSED | 71,800 (spread x2, then impact) | 107,700,000 |
//!
//! With no tape point after the fill there is no mark, so `mfe = mae = 0` and
//! `pnl = -fees`: what is known at the fill and nothing more.
//!
//! # What is asserted
//!
//! Every §13 field on all three arms; the zero-fill contract; MFE/MAE by hand
//! on both sides; the mark precedence (quote mid, print, auction); that `fees`
//! and `avg_fill` reproduce the outcome they came from; the against-the-side
//! average rounding; `promotion_eligible` being false on IDEAL; each of the
//! four §12 divergence axes on its own and all four together; the three
//! refusals that stop two incomparable sides being called parity; and the
//! ledger rule the S8 §G acceptance rests on — a divergence is unexplained
//! until somebody registers a reason for it.
//!
//! The last section is that ledger's **durable document**: it round-trips
//! through `record_document` / `restore`, the restore replays the same two
//! registrations the live book uses (so an orphan reason, a reason on an
//! identical entry, two contradictory entries, another `rule_id` and an
//! unknown field are each refused), a refused document restores nothing, and
//! `shadow_acceptance` — not `promotion_eligible` — is the §G gate.

use stock_data::cost::KrCostModel;
use stock_domain::numeric::{Money, Price, Qty};
use stock_domain::package::PositionPin;
use stock_domain::quality::Quality;
use stock_execution::fill_model::{
    Arm, FeeSchedule, FillContext, FillIntent, FillKind, FillModel, FillOutcome, IdealFillModel,
    MarketPath, MarketPoint, PrecisionTier, QuoteSnapshot, RealisticFillModel, Remainder,
    SessionPhase, SimFill, StressProfile, StressedFillModel, Trade, TradeOrigin,
};
use stock_execution::order::TimeInForce;
use stock_execution::shadow::{
    AxisDetail, DIVERGENCE_LEDGER_RULE_ID, DecisionSide, DivergenceAxis, DivergenceLedger,
    DivergenceLedgerRecord, DivergenceReason, DivergenceVerdict, Engine, ExplanationRow,
    ModelVersions, ShadowDivergence, ShadowError, ShadowTradeResult, classify_divergence,
    shadow_acceptance,
};
use stock_position::Side;

// ────────────────────────────────────────────────────────────── fixture

const NOW_NS: i64 = 1_700_000_000_000_000_000;
const MS: i64 = 1_000_000;
const SEC: i64 = 1_000_000_000;
const DECISION_LATENCY_NS: i64 = 100 * MS;
const SUBMIT_LATENCY_NS: i64 = 50 * MS;
const SESSION_END_NS: i64 = NOW_NS + 3_600 * SEC;
const VOLUME_HINT: i64 = 1_000_000;
/// 2% per reference window, in ppm.
const VOLATILITY_PPM: i64 = 20_000;
const PACKAGE_HASH: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const OTHER_HASH: &str = "fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210";
const TAPE: &str = "tape-2026-09-21-kr";
const DECISION: &str = "dec-0001";
const INTENT: &str = "int-0001";

fn t(n: i64) -> i64 {
    NOW_NS + n * SEC
}

fn won(raw: i64) -> Price {
    Price::new(raw, 0).expect("price")
}

fn shares(raw: i64) -> Qty {
    Qty::new(raw, 0).expect("qty")
}

fn money(raw: i64, scale: u8) -> Money {
    Money::new(raw, scale).expect("money")
}

fn ppm(raw: i64) -> stock_execution::fill_model::Ppm {
    stock_execution::fill_model::Ppm::new(raw).expect("ppm")
}

fn quote(bid: i64, ask: i64, bid_size: i64, ask_size: i64) -> QuoteSnapshot {
    QuoteSnapshot::new(
        won(bid),
        won(ask),
        shares(bid_size),
        shares(ask_size),
        Quality::Healthy,
    )
    .expect("quote")
}

/// A continuous point with a book and both liquidity hints.
fn regular(at_ns: i64, quote_snapshot: QuoteSnapshot) -> MarketPoint {
    MarketPoint::new(
        at_ns,
        Some(quote_snapshot),
        None,
        SessionPhase::Regular,
        None,
        Some(shares(VOLUME_HINT)),
        Some(ppm(VOLATILITY_PPM)),
    )
    .expect("point")
}

/// A continuous point that printed a trade and shows no book.
fn print_only(at_ns: i64, price: i64, size: i64) -> MarketPoint {
    MarketPoint::new(
        at_ns,
        None,
        Some(Trade::new(won(price), shares(size), TradeOrigin::Tick).expect("trade")),
        SessionPhase::Regular,
        None,
        None,
        None,
    )
    .expect("point")
}

/// A closing auction that printed its single price.
fn closing_auction(at_ns: i64, price: i64) -> MarketPoint {
    MarketPoint::new(
        at_ns,
        None,
        None,
        SessionPhase::ClosingAuction,
        Some(won(price)),
        None,
        None,
    )
    .expect("point")
}

fn path(points: Vec<MarketPoint>) -> MarketPath {
    MarketPath::new(points).expect("path")
}

/// The one-point book the three arm goldens are priced against.
fn deep_book() -> MarketPath {
    path(vec![regular(t(1), quote(71_400, 71_600, 500, 500))])
}

fn fees() -> FeeSchedule {
    FeeSchedule::Kr(KrCostModel::default_2026().expect("kr cost model"))
}

fn ctx() -> FillContext {
    FillContext::new(
        DECISION_LATENCY_NS,
        SUBMIT_LATENCY_NS,
        fees(),
        SESSION_END_NS,
        None,
    )
    .expect("context")
}

fn stress() -> StressProfile {
    StressProfile::new(ppm(2_000_000), ppm(2_000_000), ppm(2_000_000), ppm(50_000))
        .expect("profile")
}

fn market_buy(qty: i64) -> FillIntent {
    FillIntent::new(
        Side::Buy,
        FillKind::Market,
        shares(qty),
        TimeInForce::Day,
        NOW_NS,
    )
    .expect("intent")
}

fn versions() -> ModelVersions {
    ModelVersions::new("fill-model-0.1.0", "kr-cost-2026").expect("versions")
}

fn evidence() -> Vec<String> {
    vec![TAPE.to_string(), "fixture:golden_shadow".to_string()]
}

/// A simulated fill charged at the fixture's KR schedule.
fn sim_fill(at_ns: i64, side: Side, price: i64, qty: i64) -> SimFill {
    let fee = fees().fill_fee(side, won(price), shares(qty)).expect("fee");
    SimFill::new(at_ns, shares(qty), won(price), fee).expect("fill")
}

/// An outcome assembled by hand, so a golden can state fills the models would
/// need a longer tape to produce.
fn outcome_of(ordered: i64, fills: Vec<SimFill>, remainder: Remainder, arm: Arm) -> FillOutcome {
    FillOutcome::new(
        shares(ordered),
        fills,
        remainder,
        PrecisionTier::Quote,
        arm,
        Vec::new(),
    )
    .expect("outcome")
}

fn result_of(
    outcome: &FillOutcome,
    intent: &FillIntent,
    mark_path: &MarketPath,
) -> ShadowTradeResult {
    ShadowTradeResult::from_outcome(
        outcome,
        intent,
        DECISION,
        INTENT,
        &versions(),
        mark_path,
        evidence(),
    )
    .expect("shadow result")
}

/// `(filled, avg_fill_raw, fees_raw, pnl_raw, mfe_raw, mae_raw)` — the money
/// half of the §13 schema, which every arithmetic golden asserts as one tuple.
fn money_row(result: &ShadowTradeResult) -> (i64, Option<i64>, i64, i64, i64, i64) {
    (
        result.filled_qty().raw(),
        result.avg_fill().map(Price::raw),
        result.fees().raw(),
        result.pnl().raw(),
        result.mfe().raw(),
        result.mae().raw(),
    )
}

fn pin(package_hash: &str, scenario_revision: u32) -> PositionPin {
    PositionPin::new(
        "pkg.kr.swing".to_string(),
        package_hash.to_string(),
        "1.4.0".to_string(),
        "scn-0007".to_string(),
        scenario_revision,
        "pm-2026.09".to_string(),
        DECISION.to_string(),
        "kr.swing".to_string(),
    )
    .expect("pin")
}

fn side_of(
    engine: Engine,
    decision_hash: &str,
    intent_hash: &str,
    why_not: &[&str],
) -> DecisionSide {
    DecisionSide::new(
        engine,
        TAPE,
        DECISION,
        decision_hash,
        intent_hash,
        why_not.iter().map(|code| (*code).to_string()).collect(),
        pin(PACKAGE_HASH, 3),
    )
    .expect("side")
}

/// The same side on another decision of the same tape.
fn side_for(engine: Engine, decision_id: &str, decision_hash: &str) -> DecisionSide {
    DecisionSide::new(
        engine,
        TAPE,
        decision_id,
        decision_hash,
        "i-hash-a",
        Vec::new(),
        pin(PACKAGE_HASH, 3),
    )
    .expect("side")
}

/// One detail that differs on `axis`, for goldens about ordering alone.
fn detail(axis: DivergenceAxis) -> AxisDetail {
    match axis {
        DivergenceAxis::DecisionHash => AxisDetail::DecisionHash {
            legacy: "d-hash-a".to_string(),
            rust: "d-hash-b".to_string(),
        },
        DivergenceAxis::IntentHash => AxisDetail::IntentHash {
            legacy: "i-hash-a".to_string(),
            rust: "i-hash-b".to_string(),
        },
        DivergenceAxis::WhyNot => AxisDetail::WhyNot {
            legacy: vec!["WAIT_TRIGGER".to_string()],
            rust: Vec::new(),
        },
        DivergenceAxis::PackagePin => AxisDetail::PackagePin {
            fields: vec!["package_hash".to_string()],
        },
    }
}

fn legacy() -> DecisionSide {
    side_of(Engine::Legacy, "d-hash-a", "i-hash-a", &["WAIT_TRIGGER"])
}

fn rust() -> DecisionSide {
    side_of(Engine::Rust, "d-hash-a", "i-hash-a", &["WAIT_TRIGGER"])
}

// ───────────────────────────────────────────── §13 the three arms

/// IDEAL: the mid, the mid's fee, no mark after the fill, so `pnl = -fees`.
#[test]
fn ideal_arm_result_carries_the_twelve_schema_fields() {
    let intent = market_buy(100);
    let book = deep_book();
    let outcome = IdealFillModel::new()
        .evaluate(&intent, &book, &ctx())
        .expect("outcome");
    let result = result_of(&outcome, &intent, &book);

    assert_eq!(result.decision_id(), DECISION);
    assert_eq!(result.intent_id(), INTENT);
    assert_eq!(result.arm(), Arm::Ideal);
    assert_eq!(result.fill_model_version(), "fill-model-0.1.0");
    assert_eq!(result.cost_model_version(), "kr-cost-2026");
    assert_eq!(result.precision_tier(), PrecisionTier::Quote);
    assert_eq!(result.evidence_refs(), evidence().as_slice());
    // 100 x 71,500 = 7,150,000; x 15 = 107,250,000 at scale 5.
    assert_eq!(
        money_row(&result),
        (100, Some(71_500), 107_250_000, -107_250_000, 0, 0)
    );
    assert_eq!(result.fees().scale(), 5);
    assert_eq!(result.pnl().scale(), 5);
}

/// REALISTIC: the offer plus impact, snapped up a tick.
#[test]
fn realistic_arm_result_prices_the_same_intent_higher() {
    let intent = market_buy(100);
    let book = deep_book();
    let outcome = RealisticFillModel::new()
        .evaluate(&intent, &book, &ctx())
        .expect("outcome");
    let result = result_of(&outcome, &intent, &book);

    assert_eq!(result.arm(), Arm::Realistic);
    // 100 x 71,700 = 7,170,000; x 15 = 107,550,000.
    assert_eq!(
        money_row(&result),
        (100, Some(71_700), 107_550_000, -107_550_000, 0, 0)
    );
}

/// STRESSED: the widened spread, then the same impact.
#[test]
fn stressed_arm_result_prices_it_higher_still() {
    let intent = market_buy(100);
    let book = deep_book();
    let outcome = StressedFillModel::new(stress())
        .evaluate(&intent, &book, &ctx())
        .expect("outcome");
    let result = result_of(&outcome, &intent, &book);

    assert_eq!(result.arm(), Arm::Stressed);
    // 100 x 71,800 = 7,180,000; x 15 = 107,700,000.
    assert_eq!(
        money_row(&result),
        (100, Some(71_800), 107_700_000, -107_700_000, 0, 0)
    );
}

/// `IMP-80` §금지: ideal P&L is not live-promotion evidence. The ban is a
/// method, so a consumer can be written against it.
#[test]
fn ideal_is_not_promotion_evidence_realistic_and_stressed_are() {
    let intent = market_buy(100);
    let book = deep_book();

    let models: [(&dyn FillModel, bool); 3] = [
        (&IdealFillModel::new(), false),
        (&RealisticFillModel::new(), true),
        (&StressedFillModel::new(stress()), true),
    ];
    for (model, eligible) in models {
        let outcome = model.evaluate(&intent, &book, &ctx()).expect("outcome");
        let result = result_of(&outcome, &intent, &book);
        assert_eq!(
            result.promotion_eligible(),
            eligible,
            "arm {} promotion_eligible",
            result.arm()
        );
    }
}

// ───────────────────────────────────────────── §13 the zero fill

/// Nothing filled: no price, no fee, no P&L, no excursion. The scale is the
/// tape's, because a zero fill has none of its own.
#[test]
fn zero_fill_result_has_no_price_no_fee_no_pnl() {
    let intent = market_buy(100);
    let book = deep_book();
    let outcome = outcome_of(100, Vec::new(), Remainder::NoFill, Arm::Realistic);
    let result = result_of(&outcome, &intent, &book);

    assert_eq!(money_row(&result), (0, None, 0, 0, 0, 0));
    assert_eq!(result.fees().scale(), 0, "the tape's price scale");
    assert!(
        result.promotion_eligible(),
        "the arm, not the fill, decides"
    );
}

// ───────────────────────────────────────────── §13 MFE / MAE

/// BUY 100 at 71,700 (notional 7,170,000), then three marks:
///
/// ```text
/// t2 mid 72,500 -> 7,250,000 - 7,170,000 = +80,000   (best)
/// t3 mid 70,500 -> 7,050,000 - 7,170,000 = -120,000  (worst)
/// t4 mid 72,000 -> 7,200,000 - 7,170,000 = +30,000   (last)
/// ```
///
/// Widened to scale 5: mfe 8,000,000,000, mae -12,000,000,000,
/// pnl `3,000,000,000 - 107,550,000 = 2,892,450,000`.
#[test]
fn mfe_and_mae_are_the_post_fill_excursions() {
    let intent = market_buy(100);
    let tape = path(vec![
        regular(t(1), quote(71_400, 71_600, 500, 500)),
        regular(t(2), quote(72_400, 72_600, 500, 500)),
        regular(t(3), quote(70_400, 70_600, 500, 500)),
        regular(t(4), quote(71_900, 72_100, 500, 500)),
    ]);
    let outcome = RealisticFillModel::new()
        .evaluate(&intent, &tape, &ctx())
        .expect("outcome");
    let result = result_of(&outcome, &intent, &tape);

    assert_eq!(
        money_row(&result),
        (
            100,
            Some(71_700),
            107_550_000,
            2_892_450_000,
            8_000_000_000,
            -12_000_000_000
        )
    );
    assert!(result.mfe().raw() >= 0 && result.mae().raw() <= 0);
}

/// The same tape read from the other side: for a SELL a falling mark is the
/// favourable excursion.
///
/// Sold 100 at 71,500 (notional 7,150,000), fee `7,150,000 x 215 =
/// 1,537,250,000`; marks 70,500 (+100,000) then 72,500 (-100,000, last).
#[test]
fn a_sell_reads_a_falling_mark_as_favourable() {
    let intent = FillIntent::new(
        Side::Sell,
        FillKind::Market,
        shares(100),
        TimeInForce::Day,
        NOW_NS,
    )
    .expect("intent");
    let outcome = outcome_of(
        100,
        vec![sim_fill(t(1), Side::Sell, 71_500, 100)],
        Remainder::Filled,
        Arm::Realistic,
    );
    let tape = path(vec![
        regular(t(1), quote(71_400, 71_600, 500, 500)),
        regular(t(2), quote(70_400, 70_600, 500, 500)),
        regular(t(3), quote(72_400, 72_600, 500, 500)),
    ]);
    let result = result_of(&outcome, &intent, &tape);

    assert_eq!(
        money_row(&result),
        (
            100,
            Some(71_500),
            1_537_250_000,
            -11_537_250_000,
            10_000_000_000,
            -10_000_000_000
        )
    );
}

/// A point with no book still marks: the print first, then the auction price.
/// An excursion is a measurement, not a fill, so `IMP-80` §6 (which forbids
/// *filling* off a close) does not silence it.
///
/// BUY 100 at 71,700; print 72,000 -> +30,000, auction 70,000 -> -170,000.
#[test]
fn marks_fall_back_from_quote_to_print_to_auction() {
    let intent = market_buy(100);
    let tape = path(vec![
        regular(t(1), quote(71_400, 71_600, 500, 500)),
        print_only(t(2), 72_000, 10),
        closing_auction(t(3), 70_000),
    ]);
    let outcome = RealisticFillModel::new()
        .evaluate(&intent, &tape, &ctx())
        .expect("outcome");
    let result = result_of(&outcome, &intent, &tape);

    assert_eq!(
        money_row(&result),
        (
            100,
            Some(71_700),
            107_550_000,
            -17_107_550_000,
            3_000_000_000,
            -17_000_000_000
        )
    );
}

// ───────────────────────────────────────────── §13 conservation

/// `fees` is the sum of the outcome's fees and `avg_fill x filled` is the
/// outcome's notional — the result restates the outcome, it does not reprice
/// it.
#[test]
fn fees_and_avg_fill_reproduce_the_outcome() {
    let intent = market_buy(3);
    let outcome = outcome_of(
        3,
        vec![
            sim_fill(t(1), Side::Buy, 71_600, 1),
            sim_fill(t(2), Side::Buy, 71_600, 2),
        ],
        Remainder::Filled,
        Arm::Realistic,
    );
    let tape = path(vec![regular(t(1), quote(71_400, 71_600, 500, 500))]);
    let result = result_of(&outcome, &intent, &tape);

    let summed_fee: i64 = outcome.fills().iter().map(|fill| fill.fee().raw()).sum();
    assert_eq!(result.fees().raw(), summed_fee);
    assert_eq!(
        i128::from(result.avg_fill().expect("avg").raw()) * 3,
        outcome.notional_raw().expect("notional")
    );
    assert_eq!(result.filled_qty().raw(), outcome.filled().raw());
}

/// An average that does not divide evenly rounds **against** the side: a buy up,
/// a sell down. `(71,600 + 2 x 71,700) / 3 = 215,000 / 3 = 71,666.67`.
#[test]
fn avg_fill_rounds_against_the_side() {
    let tape = path(vec![regular(t(1), quote(71_400, 71_600, 500, 500))]);

    for (side, expected) in [(Side::Buy, 71_667), (Side::Sell, 71_666)] {
        let intent = FillIntent::new(side, FillKind::Market, shares(3), TimeInForce::Day, NOW_NS)
            .expect("intent");
        let outcome = outcome_of(
            3,
            vec![
                sim_fill(t(1), side, 71_600, 1),
                sim_fill(t(2), side, 71_700, 2),
            ],
            Remainder::Filled,
            Arm::Realistic,
        );
        let result = result_of(&outcome, &intent, &tape);
        assert_eq!(
            result.avg_fill().map(Price::raw),
            Some(expected),
            "side {side}"
        );
    }
}

// ───────────────────────────────────────────── §13 refusals

#[test]
fn a_result_with_a_blank_evidence_ref_is_refused() {
    for refs in [Vec::new(), vec!["  ".to_string()]] {
        let error = ShadowTradeResult::new(
            DECISION,
            INTENT,
            Arm::Realistic,
            &versions(),
            shares(0),
            None,
            money(0, 5),
            money(0, 5),
            money(0, 5),
            money(0, 5),
            PrecisionTier::Quote,
            refs.clone(),
        )
        .expect_err("evidence_refs must be refused");
        assert!(
            matches!(error, ShadowError::InvalidField { ref field, .. } if field.starts_with("shadow_result.evidence_refs")),
            "unexpected error {error}"
        );
    }
}

#[test]
fn a_zero_fill_that_carries_a_price_or_a_fee_is_refused() {
    let cases: [(Option<Price>, Money, Money); 3] = [
        (Some(won(71_500)), money(0, 5), money(0, 5)),
        (None, money(1, 5), money(0, 5)),
        (None, money(0, 5), money(-1, 5)),
    ];
    for (avg_fill, fees_value, pnl) in cases {
        let error = ShadowTradeResult::new(
            DECISION,
            INTENT,
            Arm::Realistic,
            &versions(),
            shares(0),
            avg_fill,
            fees_value,
            pnl,
            money(0, 5),
            money(0, 5),
            PrecisionTier::Quote,
            evidence(),
        )
        .expect_err("a zero fill carries nothing");
        assert!(
            matches!(error, ShadowError::Conservation(_)),
            "unexpected error {error}"
        );
    }
}

#[test]
fn a_negative_mfe_and_a_positive_mae_are_refused() {
    for (mfe, mae) in [(money(-1, 5), money(0, 5)), (money(0, 5), money(1, 5))] {
        let error = ShadowTradeResult::new(
            DECISION,
            INTENT,
            Arm::Realistic,
            &versions(),
            shares(100),
            Some(won(71_500)),
            money(0, 5),
            money(0, 5),
            mfe,
            mae,
            PrecisionTier::Quote,
            evidence(),
        )
        .expect_err("the excursion signs are fixed");
        assert!(
            matches!(error, ShadowError::Conservation(_)),
            "unexpected error {error}"
        );
    }
}

/// Astra(codex) 2026-09-21: fills at scale 0 and a mark at scale 2 — the same
/// number, `100` and `100.00` — must not read as a 9,900 gain.
#[test]
fn a_mark_at_another_scale_than_the_fills_is_refused() {
    let intent = market_buy(1);
    let outcome = outcome_of(
        1,
        vec![sim_fill(t(1), Side::Buy, 100, 1)],
        Remainder::Filled,
        Arm::Realistic,
    );
    let scaled_mark = MarketPoint::new(
        t(2),
        None,
        Some(
            Trade::new(
                Price::new(10_000, 2).expect("price"),
                shares(1),
                TradeOrigin::Tick,
            )
            .expect("trade"),
        ),
        SessionPhase::Regular,
        None,
        None,
        None,
    )
    .expect("point");
    let error = ShadowTradeResult::from_outcome(
        &outcome,
        &intent,
        DECISION,
        INTENT,
        &versions(),
        &path(vec![scaled_mark]),
        evidence(),
    )
    .expect_err("a mark at another scale is refused, not rescaled");
    assert!(
        matches!(
            error,
            ShadowError::MixedScale("shadow_result.mark_path.price")
        ),
        "unexpected error {error}"
    );

    // The same mark at the fills' scale is the honest zero it looks like.
    let result = result_of(&outcome, &intent, &path(vec![print_only(t(2), 100, 1)]));
    let fee = sim_fill(t(1), Side::Buy, 100, 1).fee().raw();
    assert_eq!(money_row(&result), (1, Some(100), fee, -fee, 0, 0));
}

/// GPT-AUTO-CHECK-8c-0012 P1-3: BUY 100 as 50 @ t1 and 50 @ t3 at 100; the
/// mid drops to 80 at t2 while the first 50 are already held, and recovers to
/// 100 at t4. The adverse move the partial fill sat through is `mae`, not 0.
#[test]
fn a_partial_fill_is_exposed_to_marks_before_the_last_fill() {
    let intent = market_buy(100);
    let outcome = outcome_of(
        100,
        vec![
            sim_fill(t(1), Side::Buy, 100, 50),
            sim_fill(t(3), Side::Buy, 100, 50),
        ],
        Remainder::Filled,
        Arm::Realistic,
    );
    let tape = path(vec![
        print_only(t(0), 100, 1),
        regular(t(2), quote(79, 81, 500, 500)),
        regular(t(4), quote(99, 101, 500, 500)),
    ]);
    let result = result_of(&outcome, &intent, &tape);
    let fee = 2 * sim_fill(t(1), Side::Buy, 100, 50).fee().raw();
    assert_eq!(
        money_row(&result),
        (100, Some(100), fee, -fee, 0, -100_000_000),
        "t0 has no inventory; t2 marks 50 held at 80 = -1,000 (money scale 5); t4 marks 100 at 100 = 0"
    );

    // A point at the first fill's own instant is the quote that fill executed
    // against, not a mark on it: no inventory exists at that instant yet.
    let tape = path(vec![regular(t(1), quote(89, 91, 500, 500))]);
    let result = result_of(&outcome, &intent, &tape);
    assert_eq!(money_row(&result), (100, Some(100), fee, -fee, 0, 0));

    // For a sell the same path is favourable while it is short 50 at 80.
    let intent = FillIntent::new(
        Side::Sell,
        FillKind::Market,
        shares(100),
        TimeInForce::Day,
        NOW_NS,
    )
    .expect("intent");
    let outcome = outcome_of(
        100,
        vec![
            sim_fill(t(1), Side::Sell, 100, 50),
            sim_fill(t(3), Side::Sell, 100, 50),
        ],
        Remainder::Filled,
        Arm::Realistic,
    );
    let tape = path(vec![
        regular(t(2), quote(79, 81, 500, 500)),
        regular(t(4), quote(99, 101, 500, 500)),
    ]);
    let result = result_of(&outcome, &intent, &tape);
    let fee = 2 * sim_fill(t(1), Side::Sell, 100, 50).fee().raw();
    assert_eq!(
        money_row(&result),
        (100, Some(100), fee, -fee, 100_000_000, 0)
    );
}

/// Astra(codex) 2026-09-21: `pnl = last mark − fees` and that mark lies between
/// the excursions, so `pnl + fees ∉ [mae, mfe]` was not produced by
/// `from_outcome` and is refused by the constructor (and so by the wire).
#[test]
fn a_result_whose_pnl_plus_fees_leaves_the_excursion_band_is_refused() {
    for (fees, pnl, mfe, mae) in [
        (money(1, 0), money(100, 0), money(0, 0), money(0, 0)),
        (money(0, 0), money(-5, 0), money(10, 0), money(-4, 0)),
        (money(0, 0), money(11, 0), money(10, 0), money(-4, 0)),
    ] {
        let error = ShadowTradeResult::new(
            DECISION,
            INTENT,
            Arm::Realistic,
            &versions(),
            shares(1),
            Some(won(100)),
            fees,
            pnl,
            mfe,
            mae,
            PrecisionTier::Quote,
            evidence(),
        )
        .expect_err("pnl + fees outside [mae, mfe]");
        assert!(
            matches!(error, ShadowError::Conservation(_)),
            "unexpected error {error}"
        );
    }
    // The band's edges are legal: the last mark may be the best or the worst.
    for (pnl, mfe, mae) in [
        (money(9, 0), money(10, 0), money(-4, 0)),
        (money(-5, 0), money(10, 0), money(-4, 0)),
    ] {
        ShadowTradeResult::new(
            DECISION,
            INTENT,
            Arm::Realistic,
            &versions(),
            shares(1),
            Some(won(100)),
            money(1, 0),
            pnl,
            mfe,
            mae,
            PrecisionTier::Quote,
            evidence(),
        )
        .expect("on the band edge");
    }
}

#[test]
fn money_fields_at_different_scales_are_refused() {
    let error = ShadowTradeResult::new(
        DECISION,
        INTENT,
        Arm::Realistic,
        &versions(),
        shares(100),
        Some(won(71_500)),
        money(0, 5),
        money(0, 4),
        money(0, 5),
        money(0, 5),
        PrecisionTier::Quote,
        evidence(),
    )
    .expect_err("one money scale per result");
    assert!(
        matches!(error, ShadowError::MixedScale("shadow_result.pnl")),
        "unexpected error {error}"
    );
}

#[test]
fn a_blank_id_or_version_is_refused() {
    assert!(ModelVersions::new(" ", "kr-cost-2026").is_err());
    assert!(ModelVersions::new("fill-model-0.1.0", "").is_err());

    let error = ShadowTradeResult::new(
        " ",
        INTENT,
        Arm::Realistic,
        &versions(),
        shares(0),
        None,
        money(0, 5),
        money(0, 5),
        money(0, 5),
        money(0, 5),
        PrecisionTier::Quote,
        evidence(),
    )
    .expect_err("a blank decision id is refused");
    assert!(
        matches!(error, ShadowError::InvalidField { ref field, .. } if field == "shadow_result.decision_id"),
        "unexpected error {error}"
    );
}

// ───────────────────────────────────────────── §13 wire

#[test]
fn result_wire_round_trips_and_refuses_an_unknown_field() {
    let intent = market_buy(100);
    let book = deep_book();
    let outcome = RealisticFillModel::new()
        .evaluate(&intent, &book, &ctx())
        .expect("outcome");
    let result = result_of(&outcome, &intent, &book);

    let text = serde_json::to_string(&result).expect("serialize");
    assert!(text.contains("\"arm\":\"REALISTIC\""), "wire {text}");
    assert!(text.contains("\"precision_tier\":\"QUOTE\""), "wire {text}");
    let back: ShadowTradeResult = serde_json::from_str(&text).expect("deserialize");
    assert_eq!(back, result);

    // A zero fill round-trips too: `avg_fill` travels as null.
    let empty = result_of(
        &outcome_of(100, Vec::new(), Remainder::NoFill, Arm::Ideal),
        &intent,
        &book,
    );
    let empty_text = serde_json::to_string(&empty).expect("serialize");
    assert_eq!(
        serde_json::from_str::<ShadowTradeResult>(&empty_text).expect("deserialize"),
        empty
    );

    let mut value: serde_json::Value = serde_json::from_str(&text).expect("value");
    value
        .as_object_mut()
        .expect("object")
        .insert("surprise".to_string(), serde_json::Value::from(1));
    assert!(
        serde_json::from_value::<ShadowTradeResult>(value).is_err(),
        "an unknown field must be refused"
    );
}

#[test]
fn an_unknown_arm_code_is_refused_on_the_wire() {
    let intent = market_buy(100);
    let book = deep_book();
    let outcome = RealisticFillModel::new()
        .evaluate(&intent, &book, &ctx())
        .expect("outcome");
    let text = serde_json::to_string(&result_of(&outcome, &intent, &book)).expect("serialize");
    let forged = text.replace("\"REALISTIC\"", "\"EXACT\"");

    assert!(
        serde_json::from_str::<ShadowTradeResult>(&forged).is_err(),
        "there is no EXACT arm"
    );
}

// ───────────────────────────────────────────── §12 divergence axes

#[test]
fn identical_sides_are_identical() {
    let divergence = classify_divergence(&legacy(), &rust()).expect("classified");

    assert_eq!(divergence.verdict(), DivergenceVerdict::Identical);
    assert!(divergence.axes().is_empty());
    assert_eq!(divergence.tape_id(), TAPE);
    assert_eq!(divergence.decision_id(), DECISION);
}

#[test]
fn a_different_decision_hash_is_one_axis() {
    let other = side_of(Engine::Rust, "d-hash-b", "i-hash-a", &["WAIT_TRIGGER"]);
    let divergence = classify_divergence(&legacy(), &other).expect("classified");

    assert_eq!(divergence.axes(), [DivergenceAxis::DecisionHash]);
}

#[test]
fn a_different_intent_hash_is_one_axis() {
    let other = side_of(Engine::Rust, "d-hash-a", "i-hash-b", &["WAIT_TRIGGER"]);
    let divergence = classify_divergence(&legacy(), &other).expect("classified");

    assert_eq!(divergence.axes(), [DivergenceAxis::IntentHash]);
}

/// `why_not` is a **sequence**: a different code and a different order are both
/// divergences, because the code list is deterministic (`STRATEGY.md` §11).
#[test]
fn a_different_why_not_sequence_is_one_axis() {
    for codes in [
        vec!["CAPITAL_DENIED"],
        vec!["WAIT_TRIGGER", "DATA_STALE"],
        vec![],
    ] {
        let other = side_of(Engine::Rust, "d-hash-a", "i-hash-a", &codes);
        let divergence = classify_divergence(&legacy(), &other).expect("classified");
        assert_eq!(
            divergence.axes(),
            [DivergenceAxis::WhyNot],
            "codes {codes:?}"
        );
    }

    let reordered = DecisionSide::new(
        Engine::Legacy,
        TAPE,
        DECISION,
        "d-hash-a",
        "i-hash-a",
        vec!["DATA_STALE".to_string(), "WAIT_TRIGGER".to_string()],
        pin(PACKAGE_HASH, 3),
    )
    .expect("side");
    let swapped = DecisionSide::new(
        Engine::Rust,
        TAPE,
        DECISION,
        "d-hash-a",
        "i-hash-a",
        vec!["WAIT_TRIGGER".to_string(), "DATA_STALE".to_string()],
        pin(PACKAGE_HASH, 3),
    )
    .expect("side");
    assert_eq!(
        classify_divergence(&reordered, &swapped)
            .expect("classified")
            .axes(),
        [DivergenceAxis::WhyNot]
    );
}

#[test]
fn a_different_package_pin_is_one_axis() {
    for other_pin in [pin(OTHER_HASH, 3), pin(PACKAGE_HASH, 4)] {
        let other = DecisionSide::new(
            Engine::Rust,
            TAPE,
            DECISION,
            "d-hash-a",
            "i-hash-a",
            vec!["WAIT_TRIGGER".to_string()],
            other_pin,
        )
        .expect("side");
        let divergence = classify_divergence(&legacy(), &other).expect("classified");
        assert_eq!(divergence.axes(), [DivergenceAxis::PackagePin]);
    }
}

#[test]
fn all_four_axes_report_in_declaration_order() {
    let other = DecisionSide::new(
        Engine::Rust,
        TAPE,
        DECISION,
        "d-hash-b",
        "i-hash-b",
        Vec::new(),
        pin(OTHER_HASH, 9),
    )
    .expect("side");
    let divergence = classify_divergence(&legacy(), &other).expect("classified");

    assert_eq!(divergence.axes(), DivergenceAxis::ALL);
    let verdict = divergence.verdict();
    assert!(verdict.is_divergent());
    assert_eq!(verdict.axes(), DivergenceAxis::ALL);
    assert_eq!(verdict.reason(), None);
    // The record says what differed, not only where.
    assert_eq!(
        divergence.details(),
        [
            AxisDetail::DecisionHash {
                legacy: "d-hash-a".to_string(),
                rust: "d-hash-b".to_string()
            },
            AxisDetail::IntentHash {
                legacy: "i-hash-a".to_string(),
                rust: "i-hash-b".to_string()
            },
            AxisDetail::WhyNot {
                legacy: vec!["WAIT_TRIGGER".to_string()],
                rust: Vec::new()
            },
            AxisDetail::PackagePin {
                fields: vec!["package_hash".to_string(), "scenario_revision".to_string()]
            },
        ]
    );
}

// ───────────────────────────────────────────── §12 refusals

#[test]
fn comparing_two_tapes_is_refused() {
    let other = DecisionSide::new(
        Engine::Rust,
        "tape-2026-09-20-kr",
        DECISION,
        "d-hash-a",
        "i-hash-a",
        vec!["WAIT_TRIGGER".to_string()],
        pin(PACKAGE_HASH, 3),
    )
    .expect("side");

    assert!(matches!(
        classify_divergence(&legacy(), &other),
        Err(ShadowError::TapeMismatch { .. })
    ));
}

#[test]
fn comparing_two_decisions_is_refused() {
    let other = DecisionSide::new(
        Engine::Rust,
        TAPE,
        "dec-0002",
        "d-hash-a",
        "i-hash-a",
        vec!["WAIT_TRIGGER".to_string()],
        pin(PACKAGE_HASH, 3),
    )
    .expect("side");

    assert!(matches!(
        classify_divergence(&legacy(), &other),
        Err(ShadowError::DecisionMismatch { .. })
    ));
}

/// Two Rust runs are not parity evidence, however identical they are.
#[test]
fn comparing_two_sides_from_one_engine_is_refused() {
    assert!(matches!(
        classify_divergence(&rust(), &rust()),
        Err(ShadowError::EngineMismatch {
            expected: Engine::Legacy,
            found: Engine::Rust,
        })
    ));
    assert!(matches!(
        classify_divergence(&legacy(), &legacy()),
        Err(ShadowError::EngineMismatch {
            expected: Engine::Rust,
            found: Engine::Legacy,
        })
    ));
}

#[test]
fn a_blank_side_field_is_refused() {
    assert!(
        DecisionSide::new(
            Engine::Rust,
            "  ",
            DECISION,
            "d",
            "i",
            Vec::new(),
            pin(PACKAGE_HASH, 3)
        )
        .is_err()
    );
    assert!(
        DecisionSide::new(
            Engine::Rust,
            TAPE,
            DECISION,
            "d",
            "i",
            vec![String::new()],
            pin(PACKAGE_HASH, 3)
        )
        .is_err()
    );
}

#[test]
fn out_of_order_or_repeated_axes_are_refused() {
    for details in [
        vec![
            detail(DivergenceAxis::IntentHash),
            detail(DivergenceAxis::DecisionHash),
        ],
        vec![
            detail(DivergenceAxis::WhyNot),
            detail(DivergenceAxis::WhyNot),
        ],
    ] {
        assert!(
            ShadowDivergence::new(TAPE, DECISION, details.clone()).is_err(),
            "details {details:?}"
        );
    }
}

/// A detail that describes no difference is not a divergence and cannot be
/// filed as one — through the constructor or the wire.
#[test]
fn a_detail_whose_two_sides_are_equal_is_refused() {
    for detail in [
        AxisDetail::DecisionHash {
            legacy: "same".to_string(),
            rust: "same".to_string(),
        },
        AxisDetail::IntentHash {
            legacy: "same".to_string(),
            rust: "same".to_string(),
        },
        AxisDetail::WhyNot {
            legacy: vec!["WAIT_TRIGGER".to_string()],
            rust: vec!["WAIT_TRIGGER".to_string()],
        },
        AxisDetail::PackagePin { fields: Vec::new() },
        AxisDetail::PackagePin {
            fields: vec![" ".to_string()],
        },
        AxisDetail::DecisionHash {
            legacy: " ".to_string(),
            rust: "b".to_string(),
        },
    ] {
        assert!(
            matches!(
                ShadowDivergence::new(TAPE, DECISION, vec![detail.clone()]),
                Err(ShadowError::InvalidField { .. })
            ),
            "detail {detail:?}"
        );
    }
    assert!(
        serde_json::from_str::<ShadowDivergence>(
            "{\"tape_id\":\"t\",\"decision_id\":\"d\",\"details\":[{\"DECISION_HASH\":{\"legacy\":\"x\",\"rust\":\"x\"}}]}"
        )
        .is_err()
    );
}

/// A `DIVERGENT` verdict with no axes is a contradiction; the enum cannot be
/// built with one outside the crate and the wire refuses it too.
#[test]
fn a_divergent_verdict_with_no_axes_is_refused_on_the_wire() {
    assert!(
        serde_json::from_str::<DivergenceVerdict>("{\"DIVERGENT\":{\"axes\":[],\"reason\":null}}")
            .is_err()
    );
    assert!(
        serde_json::from_str::<DivergenceVerdict>(
            "{\"DIVERGENT\":{\"axes\":[\"INTENT_HASH\",\"DECISION_HASH\"],\"reason\":null}}"
        )
        .is_err(),
        "axes out of declaration order"
    );
    assert_eq!(
        serde_json::from_str::<DivergenceVerdict>("\"IDENTICAL\"").expect("identical"),
        DivergenceVerdict::Identical
    );
    let verdict = serde_json::from_str::<DivergenceVerdict>(
        "{\"DIVERGENT\":{\"axes\":[\"WHY_NOT\"],\"reason\":\"RUST_BUG\"}}",
    )
    .expect("divergent");
    assert_eq!(verdict.axes(), [DivergenceAxis::WhyNot]);
    assert_eq!(verdict.reason(), Some(DivergenceReason::RustBug));
    assert_eq!(
        serde_json::from_str::<DivergenceVerdict>(
            &serde_json::to_string(&verdict).expect("serialize")
        )
        .expect("round trip"),
        verdict
    );
}

// ───────────────────────────────────────────── §12 the ledger

/// The S8 §G acceptance: a divergence counts as unexplained until a caller
/// registers one of the four reasons for it.
#[test]
fn a_divergence_is_unexplained_until_a_reason_is_registered() {
    let other = side_of(Engine::Rust, "d-hash-b", "i-hash-a", &["WAIT_TRIGGER"]);
    let mut ledger = DivergenceLedger::new();
    // dec-0003 agrees; dec-0001 and dec-0002 do not.
    ledger
        .record(
            classify_divergence(
                &side_for(Engine::Legacy, "dec-0003", "d-hash-a"),
                &side_for(Engine::Rust, "dec-0003", "d-hash-a"),
            )
            .expect("identical"),
        )
        .expect("record");
    ledger
        .record(
            classify_divergence(
                &side_for(Engine::Legacy, "dec-0002", "d-hash-a"),
                &side_for(Engine::Rust, "dec-0002", "d-hash-b"),
            )
            .expect("divergent"),
        )
        .expect("record");
    ledger
        .record(classify_divergence(&legacy(), &other).expect("divergent"))
        .expect("record");

    // Two divergent comparisons, neither explained; the identical one never
    // counts.
    let unexplained: Vec<&str> = ledger
        .unexplained()
        .iter()
        .map(|entry| entry.decision_id())
        .collect();
    assert_eq!(unexplained, [DECISION, "dec-0002"]);

    ledger
        .explain(
            TAPE,
            DECISION,
            DivergenceReason::ExpectedAdapterDiff,
            "legacy rounds the KRX tick at the adapter",
        )
        .expect("explain");
    assert_eq!(
        ledger
            .unexplained()
            .iter()
            .map(|entry| entry.decision_id())
            .collect::<Vec<_>>(),
        ["dec-0002"]
    );

    ledger
        .explain(
            TAPE,
            "dec-0002",
            DivergenceReason::KnownLegacyBug,
            "legacy skips the stale check on the first bar",
        )
        .expect("explain");
    assert!(
        ledger.unexplained().is_empty(),
        "사유 없는 divergence 0 (IMP-80 §12)"
    );

    let verdict = ledger.verdict_for(TAPE, DECISION).expect("recorded");
    assert_eq!(verdict.axes(), [DivergenceAxis::DecisionHash]);
    assert_eq!(
        verdict.reason(),
        Some(DivergenceReason::ExpectedAdapterDiff)
    );
    assert_eq!(
        ledger.verdict_for(TAPE, "dec-0003"),
        Some(DivergenceVerdict::Identical)
    );
    assert_eq!(
        ledger.verdict_for(TAPE, "dec-0009"),
        None,
        "no record is not agreement"
    );
    assert_eq!(ledger.records().count(), 3);
}

#[test]
fn explaining_an_identical_or_unrecorded_comparison_is_refused() {
    let mut ledger = DivergenceLedger::new();
    ledger
        .record(classify_divergence(&legacy(), &rust()).expect("identical"))
        .expect("record");

    assert!(matches!(
        ledger.explain(TAPE, DECISION, DivergenceReason::RustBug, "note"),
        Err(ShadowError::NotDivergent { .. })
    ));
    assert!(matches!(
        ledger.explain(TAPE, "dec-0099", DivergenceReason::RustBug, "note"),
        Err(ShadowError::UnknownDivergence { .. })
    ));
    assert!(ledger.explanation(TAPE, DECISION).is_none());
}

#[test]
fn a_second_reason_is_refused_and_the_same_one_is_idempotent() {
    let other = side_of(Engine::Rust, "d-hash-b", "i-hash-a", &["WAIT_TRIGGER"]);
    let mut ledger = DivergenceLedger::new();
    ledger
        .record(classify_divergence(&legacy(), &other).expect("divergent"))
        .expect("record");

    ledger
        .explain(TAPE, DECISION, DivergenceReason::RustBug, "off-by-one tick")
        .expect("explain");
    ledger
        .explain(TAPE, DECISION, DivergenceReason::RustBug, "off-by-one tick")
        .expect("re-registering the same fact is idempotent");
    assert!(matches!(
        ledger.explain(TAPE, DECISION, DivergenceReason::SpecConflict, "other"),
        Err(ShadowError::AlreadyExplained {
            existing: DivergenceReason::RustBug,
            ..
        })
    ));
    assert!(matches!(
        ledger.explain(TAPE, DECISION, DivergenceReason::RustBug, "   "),
        Err(ShadowError::InvalidField { .. })
    ));

    let explanation = ledger.explanation(TAPE, DECISION).expect("explanation");
    assert_eq!(explanation.reason(), DivergenceReason::RustBug);
    assert_eq!(explanation.note(), "off-by-one tick");
}

#[test]
fn recording_the_same_comparison_twice_is_idempotent_and_contradiction_is_refused() {
    let other = side_of(Engine::Rust, "d-hash-b", "i-hash-a", &["WAIT_TRIGGER"]);
    let mut ledger = DivergenceLedger::new();
    let divergence = classify_divergence(&legacy(), &other).expect("divergent");

    ledger.record(divergence.clone()).expect("record");
    ledger
        .record(divergence)
        .expect("the same axes twice is one fact");
    assert_eq!(ledger.records().count(), 1);

    assert!(matches!(
        ledger.record(classify_divergence(&legacy(), &rust()).expect("identical")),
        Err(ShadowError::ContradictoryRecord { .. })
    ));
}

/// Astra(codex) 2026-09-21: the pins differ on `package_version`, the caller
/// explains that, and a later comparison of the same decision finds the pins
/// differ on `management_owner_strategy` instead. Same axis, another fact — it
/// must not inherit the first explanation.
#[test]
fn a_same_axis_divergence_with_other_content_is_another_fact() {
    let version_pin = PositionPin::new(
        "pkg.kr.swing".to_string(),
        PACKAGE_HASH.to_string(),
        "1.5.0".to_string(),
        "scn-0007".to_string(),
        3,
        "pm-2026.09".to_string(),
        DECISION.to_string(),
        "kr.swing".to_string(),
    )
    .expect("pin");
    let owner_pin = PositionPin::new(
        "pkg.kr.swing".to_string(),
        PACKAGE_HASH.to_string(),
        "1.4.0".to_string(),
        "scn-0007".to_string(),
        3,
        "pm-2026.09".to_string(),
        DECISION.to_string(),
        "kr.momentum".to_string(),
    )
    .expect("pin");
    let rust_with = |pin: PositionPin| {
        DecisionSide::new(
            Engine::Rust,
            TAPE,
            DECISION,
            "d-hash-a",
            "i-hash-a",
            vec!["WAIT_TRIGGER".to_string()],
            pin,
        )
        .expect("side")
    };

    let first = classify_divergence(&legacy(), &rust_with(version_pin)).expect("classified");
    let second = classify_divergence(&legacy(), &rust_with(owner_pin)).expect("classified");
    assert_eq!(first.axes(), second.axes(), "same axis");
    assert_eq!(
        first.details(),
        [AxisDetail::PackagePin {
            fields: vec!["package_version".to_string()]
        }]
    );
    assert_eq!(
        second.details(),
        [AxisDetail::PackagePin {
            fields: vec!["management_owner_strategy".to_string()]
        }]
    );

    let mut ledger = DivergenceLedger::new();
    ledger.record(first.clone()).expect("record");
    ledger
        .explain(
            TAPE,
            DECISION,
            DivergenceReason::ExpectedAdapterDiff,
            "legacy prints the version without the patch level",
        )
        .expect("explain");
    ledger
        .record(first)
        .expect("the same fact again is idempotent");

    assert!(matches!(
        ledger.record(second),
        Err(ShadowError::ContradictoryRecord { .. })
    ));
    assert_eq!(ledger.records().count(), 1);
    assert_eq!(
        ledger
            .verdict_for(TAPE, DECISION)
            .expect("recorded")
            .reason(),
        Some(DivergenceReason::ExpectedAdapterDiff),
        "the first fact keeps its reason; the second was never filed"
    );
}

// ───────────────────────────────────────────── §12 wire

#[test]
fn divergence_and_side_wire_round_trip_and_refuse_unknown_fields() {
    let divergence = classify_divergence(
        &legacy(),
        &side_of(Engine::Rust, "d-hash-b", "i-hash-b", &["WAIT_TRIGGER"]),
    )
    .expect("divergent");

    let text = serde_json::to_string(&divergence).expect("serialize");
    assert!(text.contains("\"DECISION_HASH\""), "wire {text}");
    assert_eq!(
        serde_json::from_str::<ShadowDivergence>(&text).expect("deserialize"),
        divergence
    );

    let side_text = serde_json::to_string(&legacy()).expect("serialize");
    assert!(side_text.contains("\"LEGACY_PYTHON\""), "wire {side_text}");
    assert_eq!(
        serde_json::from_str::<DecisionSide>(&side_text).expect("deserialize"),
        legacy()
    );

    for (text, label) in [(text, "divergence"), (side_text, "side")] {
        let mut value: serde_json::Value = serde_json::from_str(&text).expect("value");
        value
            .as_object_mut()
            .expect("object")
            .insert("surprise".to_string(), serde_json::Value::from(1));
        let refused = match label {
            "divergence" => serde_json::from_value::<ShadowDivergence>(value).is_err(),
            _ => serde_json::from_value::<DecisionSide>(value).is_err(),
        };
        assert!(refused, "{label} must refuse an unknown field");
    }

    // A blank id cannot arrive through the wire either.
    assert!(
        serde_json::from_str::<ShadowDivergence>(
            "{\"tape_id\":\" \",\"decision_id\":\"d\",\"details\":[]}"
        )
        .is_err()
    );
}

// ────────────────────────────────── §12 the ledger document (persistence)

const ADAPTER_NOTE: &str = "legacy rounds the KRX tick at the adapter";

/// The Rust side that disagrees with [`legacy`] on the decision hash.
fn diverging_rust() -> DecisionSide {
    side_of(Engine::Rust, "d-hash-b", "i-hash-a", &["WAIT_TRIGGER"])
}

/// The ledger the document goldens are written against: `dec-0001` and
/// `dec-0002` diverge and carry a reason each, `dec-0003` agrees.
fn explained_ledger() -> DivergenceLedger {
    let mut ledger = DivergenceLedger::new();
    ledger
        .record(classify_divergence(&legacy(), &diverging_rust()).expect("divergent"))
        .expect("record");
    ledger
        .record(
            classify_divergence(
                &side_for(Engine::Legacy, "dec-0002", "d-hash-a"),
                &side_for(Engine::Rust, "dec-0002", "d-hash-b"),
            )
            .expect("divergent"),
        )
        .expect("record");
    ledger
        .record(
            classify_divergence(
                &side_for(Engine::Legacy, "dec-0003", "d-hash-a"),
                &side_for(Engine::Rust, "dec-0003", "d-hash-a"),
            )
            .expect("identical"),
        )
        .expect("record");
    ledger
        .explain(
            TAPE,
            DECISION,
            DivergenceReason::ExpectedAdapterDiff,
            ADAPTER_NOTE,
        )
        .expect("explain");
    ledger
        .explain(
            TAPE,
            "dec-0002",
            DivergenceReason::KnownLegacyBug,
            "legacy skips the stale check on the first bar",
        )
        .expect("explain");
    ledger
}

/// A document as JSON, for goldens that must state something
/// `record_document` would never write.
fn document_value(ledger: &DivergenceLedger) -> serde_json::Value {
    serde_json::to_value(ledger.record_document()).expect("document value")
}

/// Parses a document this build must still accept as *well-formed*, then
/// replays it. The restore refusals below are about content, not syntax.
fn restored_from(value: serde_json::Value) -> Result<DivergenceLedger, ShadowError> {
    let record =
        serde_json::from_value::<DivergenceLedgerRecord>(value).expect("a parseable document");
    DivergenceLedger::restore(&record)
}

/// The §12 persistence contract: a ledger survives a restart as a document and
/// comes back through `record` + `explain`, with the same acceptance.
#[test]
fn ledger_document_round_trips_through_restore() {
    let ledger = explained_ledger();
    let document = ledger.record_document();

    assert_eq!(document.rule_id(), DIVERGENCE_LEDGER_RULE_ID);
    assert_eq!(
        document
            .entries()
            .iter()
            .map(ShadowDivergence::decision_id)
            .collect::<Vec<_>>(),
        [DECISION, "dec-0002", "dec-0003"],
        "entries are emitted in key order"
    );
    assert_eq!(
        document
            .explanations()
            .iter()
            .map(ExplanationRow::decision_id)
            .collect::<Vec<_>>(),
        [DECISION, "dec-0002"],
        "explanations are emitted in key order"
    );
    let row = document.explanations().first().expect("row");
    assert_eq!(row.tape_id(), TAPE);
    assert_eq!(row.reason(), DivergenceReason::ExpectedAdapterDiff);
    assert_eq!(row.note(), ADAPTER_NOTE);

    let text = serde_json::to_string(&document).expect("serialize");
    assert!(text.contains("\"divergence_ledger.v1\""), "wire {text}");
    assert!(text.contains("\"EXPECTED_ADAPTER_DIFF\""), "wire {text}");
    let parsed = serde_json::from_str::<DivergenceLedgerRecord>(&text).expect("deserialize");
    assert_eq!(parsed, document);

    let restored = DivergenceLedger::restore(&parsed).expect("restore");
    assert_eq!(restored, ledger, "the book itself, not a lookalike");
    assert_eq!(restored.records().count(), 3);
    assert_eq!(
        restored.verdict_for(TAPE, DECISION),
        ledger.verdict_for(TAPE, DECISION)
    );
    assert_eq!(
        restored.verdict_for(TAPE, "dec-0003"),
        Some(DivergenceVerdict::Identical)
    );
    assert!(restored.unexplained().is_empty());
    assert_eq!(shadow_acceptance(&restored), Ok(()));
    assert_eq!(
        restored.record_document(),
        document,
        "restore then write is the identity"
    );
}

/// A reason for a comparison the document never files is an orphan: there is
/// no fact in the restored book to attach it to.
#[test]
fn a_document_whose_reason_names_an_unfiled_comparison_is_refused() {
    let mut value = document_value(&explained_ledger());
    value["explanations"]
        .as_array_mut()
        .expect("rows")
        .push(serde_json::json!({
            "tape_id": TAPE,
            "decision_id": "dec-0099",
            "reason": "RUST_BUG",
            "note": "a reason for a comparison nothing recorded",
        }));

    assert_eq!(
        restored_from(value),
        Err(ShadowError::UnknownDivergence {
            tape_id: TAPE.to_string(),
            decision_id: "dec-0099".to_string(),
        })
    );
}

/// `dec-0003` found no difference. A document that explains it anyway claims a
/// divergence its own entries do not carry.
#[test]
fn a_document_that_explains_an_identical_entry_is_refused() {
    let mut value = document_value(&explained_ledger());
    value["explanations"]
        .as_array_mut()
        .expect("rows")
        .push(serde_json::json!({
            "tape_id": TAPE,
            "decision_id": "dec-0003",
            "reason": "SPEC_CONFLICT",
            "note": "nothing to explain",
        }));

    assert_eq!(
        restored_from(value),
        Err(ShadowError::NotDivergent {
            tape_id: TAPE.to_string(),
            decision_id: "dec-0003".to_string(),
        })
    );
}

/// Two entries for one `(tape, decision)`: the same fact twice is one fact,
/// two different facts are a book that cannot be restored, because the reason
/// filed for the first must not cover the second.
#[test]
fn a_document_that_files_one_comparison_twice_is_idempotent_or_refused() {
    let base = document_value(&explained_ledger());

    let mut duplicate = base.clone();
    let repeated = duplicate["entries"][0].clone();
    duplicate["entries"]
        .as_array_mut()
        .expect("entries")
        .push(repeated);
    let restored = restored_from(duplicate).expect("the same fact twice is one fact");
    assert_eq!(restored, explained_ledger());

    let mut contradiction = base;
    let other = classify_divergence(
        &legacy(),
        &side_of(Engine::Rust, "d-hash-a", "i-hash-b", &["WAIT_TRIGGER"]),
    )
    .expect("divergent");
    contradiction["entries"]
        .as_array_mut()
        .expect("entries")
        .push(serde_json::to_value(&other).expect("entry"));
    assert_eq!(
        restored_from(contradiction),
        Err(ShadowError::ContradictoryRecord {
            tape_id: TAPE.to_string(),
            decision_id: DECISION.to_string(),
        })
    );
}

/// A document written under another rule is not read as this one
/// (`GPT-AUTO-CHECK-8c-0013`: no implicit version reading).
#[test]
fn a_document_under_another_rule_id_is_refused() {
    let mut value = document_value(&explained_ledger());
    value["rule_id"] = serde_json::Value::from("divergence_ledger.v2");

    let refused = restored_from(value).expect_err("another rule");
    assert!(
        matches!(&refused, ShadowError::InvalidField { field, .. }
            if field == "divergence_ledger.rule_id"),
        "{refused:?}"
    );
}

/// Every level of the document refuses a field this build does not know: a
/// silently dropped fact is the one way a restored acceptance could be weaker
/// than the live one.
#[test]
fn a_document_with_an_unknown_field_is_refused() {
    let base = document_value(&explained_ledger());

    for pointer in ["", "/entries/0", "/explanations/0"] {
        let mut value = base.clone();
        let target = if pointer.is_empty() {
            &mut value
        } else {
            value.pointer_mut(pointer).expect("node")
        };
        target
            .as_object_mut()
            .expect("object")
            .insert("surprise".to_string(), serde_json::Value::from(1));
        assert!(
            serde_json::from_value::<DivergenceLedgerRecord>(value).is_err(),
            "an unknown field at {pointer:?} must be refused"
        );
    }
}

/// A restored ledger is a ledger: the registration rules that guard the live
/// book guard it too, and a refusal leaves it exactly as it was.
#[test]
fn a_restored_ledger_keeps_the_live_registration_rules() {
    let document = explained_ledger().record_document();
    let mut restored = DivergenceLedger::restore(&document).expect("restore");

    restored
        .explain(
            TAPE,
            DECISION,
            DivergenceReason::ExpectedAdapterDiff,
            ADAPTER_NOTE,
        )
        .expect("re-registering the same fact is idempotent");
    assert!(matches!(
        restored.explain(TAPE, DECISION, DivergenceReason::RustBug, "another story"),
        Err(ShadowError::AlreadyExplained {
            existing: DivergenceReason::ExpectedAdapterDiff,
            ..
        })
    ));
    assert!(matches!(
        restored.explain(TAPE, "dec-0003", DivergenceReason::RustBug, "note"),
        Err(ShadowError::NotDivergent { .. })
    ));
    assert!(matches!(
        restored.explain(TAPE, "dec-0099", DivergenceReason::RustBug, "note"),
        Err(ShadowError::UnknownDivergence { .. })
    ));

    restored
        .record(classify_divergence(&legacy(), &diverging_rust()).expect("divergent"))
        .expect("the same fact again is idempotent");
    assert!(matches!(
        restored.record(classify_divergence(&legacy(), &rust()).expect("identical")),
        Err(ShadowError::ContradictoryRecord { .. })
    ));

    assert_eq!(
        restored.record_document(),
        document,
        "the refusals changed nothing"
    );
}

/// Restore is all-or-nothing: a document with one bad row yields an error and
/// no ledger at all, not the prefix that had already replayed.
#[test]
fn a_refused_document_restores_nothing() {
    let good = explained_ledger().record_document();
    let mut value = serde_json::to_value(&good).expect("value");
    value["explanations"]
        .as_array_mut()
        .expect("rows")
        .push(serde_json::json!({
            "tape_id": TAPE,
            "decision_id": "dec-0002",
            "reason": "KNOWN_LEGACY_BUG",
            "note": "   ",
        }));
    let bad = serde_json::from_value::<DivergenceLedgerRecord>(value).expect("parseable");

    let refused = DivergenceLedger::restore(&bad).expect_err("blank note");
    assert!(
        matches!(&refused, ShadowError::InvalidField { field, .. } if field == "explain.note"),
        "{refused:?}"
    );
    assert_eq!(
        DivergenceLedger::restore(&bad).expect_err("still refused"),
        refused,
        "a refused replay accumulates nothing"
    );

    // The rows that did replay left nothing behind: the good document still
    // restores to exactly the book it came from.
    assert_eq!(
        DivergenceLedger::restore(&good).expect("restore"),
        explained_ledger()
    );
}

/// `plan/S8.md` §G — *divergence 0 또는 사유 설명 100%* — as one call, across a
/// restart.
#[test]
fn shadow_acceptance_is_the_s8_g_gate() {
    let mut ledger = DivergenceLedger::new();
    assert_eq!(shadow_acceptance(&ledger), Ok(()), "no comparison, no gap");

    ledger
        .record(
            classify_divergence(
                &side_for(Engine::Legacy, "dec-0003", "d-hash-a"),
                &side_for(Engine::Rust, "dec-0003", "d-hash-a"),
            )
            .expect("identical"),
        )
        .expect("record");
    assert_eq!(
        shadow_acceptance(&ledger),
        Ok(()),
        "divergence 0 passes on its own"
    );

    ledger
        .record(classify_divergence(&legacy(), &diverging_rust()).expect("divergent"))
        .expect("record");
    let failing = shadow_acceptance(&ledger).expect_err("사유 없는 divergence");
    assert_eq!(
        failing
            .iter()
            .map(|entry| entry.decision_id())
            .collect::<Vec<_>>(),
        [DECISION],
        "the gate names the divergences, not a count"
    );

    ledger
        .explain(
            TAPE,
            DECISION,
            DivergenceReason::ExpectedAdapterDiff,
            ADAPTER_NOTE,
        )
        .expect("explain");
    assert_eq!(shadow_acceptance(&ledger), Ok(()), "사유 설명 100%");
    assert_eq!(
        shadow_acceptance(&DivergenceLedger::restore(&ledger.record_document()).expect("restore")),
        Ok(()),
        "the acceptance survives the document"
    );
}

/// `GPT-AUTO-CHECK-0017`: `promotion_eligible` is a necessary condition. A
/// realistic-arm result can answer `true` while the run it belongs to fails the
/// §G gate, so a consumer that checks the arm alone is checking the wrong
/// thing.
#[test]
fn promotion_eligible_is_necessary_not_sufficient() {
    let intent = market_buy(100);
    let book = deep_book();
    let outcome = RealisticFillModel::new()
        .evaluate(&intent, &book, &ctx())
        .expect("outcome");
    let result = result_of(&outcome, &intent, &book);
    assert!(result.promotion_eligible(), "the arm is not IDEAL");

    let mut ledger = DivergenceLedger::new();
    ledger
        .record(classify_divergence(&legacy(), &diverging_rust()).expect("divergent"))
        .expect("record");

    // Necessary, not sufficient: the arm still says yes, the run still fails.
    assert!(result.promotion_eligible());
    assert_eq!(
        shadow_acceptance(&ledger)
            .expect_err("§G fails")
            .iter()
            .map(|entry| entry.decision_id())
            .collect::<Vec<_>>(),
        [DECISION]
    );

    ledger
        .explain(
            TAPE,
            DECISION,
            DivergenceReason::ExpectedAdapterDiff,
            ADAPTER_NOTE,
        )
        .expect("explain");
    assert_eq!(shadow_acceptance(&ledger), Ok(()));
    assert!(result.promotion_eligible());

    // And the ban on the ideal arm holds whatever the ledger says.
    let ideal = result_of(
        &IdealFillModel::new()
            .evaluate(&intent, &book, &ctx())
            .expect("outcome"),
        &intent,
        &book,
    );
    assert!(!ideal.promotion_eligible());
}
