//! `EXECUTION_SHADOW` fill-model goldens (S8 G, ladder 80).
//!
//! Every expected number below is hand-computable from the fixture. The fixture
//! is one KR name on the 100 KRW tick band (`stock_data::tick`, 50,000–200,000
//! KRW), quoted 71,400 / 71,600 — a two-tick spread whose mid, 71,500, sits on
//! the grid, so the ideal arm's mid needs no rounding argument.
//!
//! # The arithmetic, once
//!
//! Costs (`STRATEGY.md` §10, `stock_data::cost::KrCostModel::default_2026`):
//! commission `0.015%` both sides, 증권거래세 `0.20%` on the sell. The KR rate
//! scale is 5 and the price scale is 0, so every fee below is money at scale 5:
//! a BUY of 100 at 71,700 costs `7,170,000 x 15 = 107,550,000` (1,075.50 KRW).
//!
//! Impact (`RealisticFillModel`, integer ppm):
//!
//! ```text
//! volume_hint = 1,000,000 shares   volatility_hint = 20,000 ppm (2%)
//! qty  100 -> participation   100 ppm -> sqrt 10,000 ppm -> 100 + 100 = 200 ppm
//! qty  200 -> participation   200 ppm -> sqrt 14,142 ppm -> 100 + 142 = 242 ppm
//! qty  300 -> participation   300 ppm -> sqrt 17,320 ppm -> 100 + 174 = 274 ppm
//! qty  400 -> participation   400 ppm -> sqrt 20,000 ppm -> 100 + 200 = 300 ppm
//! qty  600 -> participation   600 ppm -> sqrt 24,494 ppm -> 100 + 245 = 345 ppm
//! ```
//!
//! A BUY of 100 therefore pays `71,600 + ceil(71,600 x 200 / 1e6) = 71,615`,
//! snapped **up** to the 100 KRW grid: **71,700**.
//!
//! # What is asserted
//!
//! Three arms x MARKET/LIMIT; the conservation equation on every outcome; the
//! partial-fill carry; all four TIF/deadline rules; the auction refusal; zero
//! fills through a halt and a fill after it resumes; the close auction against
//! the daily close; the quote-less degradation (ideal only); the three-arm cost
//! ordering; determinism; and the impact/queue constants themselves, so that
//! changing one fails a golden instead of quietly repricing a year of Shadow.

use stock_data::cost::KrCostModel;
use stock_domain::instrument::InstrumentId;
use stock_domain::numeric::{Price, Qty};
use stock_domain::quality::Quality;
use stock_execution::fill_model::{
    Arm, BOUCHAUD_Y_PPM, CancelCause, FeeSchedule, FillContext, FillIntent, FillKind, FillModel,
    FillModelError, FillOutcome, IdealFillModel, MAX_CARRY_POINTS, MarketPath, MarketPoint, PPM,
    Ppm, PrecisionTier, QUEUE_SHARE_PPM, QuoteSnapshot, RealisticFillModel, Reason, Remainder,
    SessionPhase, StressProfile, StressedFillModel, TAKER_IMPACT_PPM, Trade, TradeOrigin,
    impact_ppm,
};
use stock_execution::idempotency::IdempotencyKey;
use stock_execution::order::{OrderIntent, OrderKind, PackagePin, ScenarioPin, TimeInForce};
use stock_position::Side;

// ────────────────────────────────────────────────────────────── fixture

const NOW_NS: i64 = 1_700_000_000_000_000_000;
const MS: i64 = 1_000_000;
const SEC: i64 = 1_000_000_000;
/// Strategy decision -> order leaves the runtime.
const DECISION_LATENCY_NS: i64 = 100 * MS;
/// Order leaves the runtime -> the venue acts on it.
const SUBMIT_LATENCY_NS: i64 = 50 * MS;
/// Far enough away that only the goldens that mean to hit it do.
const SESSION_END_NS: i64 = NOW_NS + 3_600 * SEC;
const VOLUME_HINT: i64 = 1_000_000;
/// 2% per reference window.
const VOLATILITY_PPM: i64 = 20_000;
const PACKAGE_HASH: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

/// `NOW + n` seconds — the instant of the `n`-th market point.
fn t(n: i64) -> i64 {
    NOW_NS + n * SEC
}

fn won(raw: i64) -> Price {
    Price::new(raw, 0).expect("price")
}

fn shares(raw: i64) -> Qty {
    Qty::new(raw, 0).expect("qty")
}

fn ppm(raw: i64) -> Ppm {
    Ppm::new(raw).expect("ppm")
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

/// A continuous point with a book **and** a print, for the resting-limit rule.
fn regular_with_print(at_ns: i64, quote_snapshot: QuoteSnapshot, trade: Trade) -> MarketPoint {
    MarketPoint::new(
        at_ns,
        Some(quote_snapshot),
        Some(trade),
        SessionPhase::Regular,
        None,
        Some(shares(VOLUME_HINT)),
        Some(ppm(VOLATILITY_PPM)),
    )
    .expect("point")
}

/// A point that carries a phase and nothing else.
fn bare(at_ns: i64, session: SessionPhase) -> MarketPoint {
    MarketPoint::new(at_ns, None, None, session, None, None, None).expect("point")
}

fn print_only(
    at_ns: i64,
    session: SessionPhase,
    price: i64,
    size: i64,
    origin: TradeOrigin,
) -> MarketPoint {
    MarketPoint::new(
        at_ns,
        None,
        Some(Trade::new(won(price), shares(size), origin).expect("trade")),
        session,
        None,
        None,
        None,
    )
    .expect("point")
}

fn auction(at_ns: i64, session: SessionPhase, auction_price: Option<i64>) -> MarketPoint {
    MarketPoint::new(
        at_ns,
        None,
        None,
        session,
        auction_price.map(won),
        None,
        None,
    )
    .expect("point")
}

fn path(points: Vec<MarketPoint>) -> MarketPath {
    MarketPath::new(points).expect("path")
}

/// The one-point book every price golden is written against.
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

fn ctx_with(session_end_ns: i64, strategy_expiry_ns: Option<i64>) -> FillContext {
    FillContext::new(
        DECISION_LATENCY_NS,
        SUBMIT_LATENCY_NS,
        fees(),
        session_end_ns,
        strategy_expiry_ns,
    )
    .expect("context")
}

fn market_buy(qty: i64, tif: TimeInForce) -> FillIntent {
    FillIntent::new(Side::Buy, FillKind::Market, shares(qty), tif, NOW_NS).expect("intent")
}

fn limit_buy(qty: i64, limit: i64, tif: TimeInForce) -> FillIntent {
    FillIntent::new(
        Side::Buy,
        FillKind::Limit { limit: won(limit) },
        shares(qty),
        tif,
        NOW_NS,
    )
    .expect("intent")
}

/// The stress level these goldens are written against. Stated here, never
/// compiled into the arm (`STRATEGY.md` §15: no unverified default).
fn stress() -> StressProfile {
    StressProfile::new(
        ppm(2 * PPM), // spread x2
        ppm(2 * PPM), // displayed liquidity / 2
        ppm(2 * PPM), // latency x2
        ppm(50_000),  // 5% assumed adverse move, reported only
    )
    .expect("profile")
}

/// `sum(fills.qty) == filled <= ordered`, asserted on every outcome a golden
/// produces (`IMP-80` §3 conservation).
fn assert_conserved(outcome: &FillOutcome, ordered: i64) {
    let summed: i64 = outcome.fills().iter().map(|fill| fill.qty().raw()).sum();
    assert_eq!(
        summed,
        outcome.filled().raw(),
        "sum(fills.qty) must equal filled"
    );
    assert!(
        outcome.filled().raw() <= ordered,
        "filled {} exceeds ordered {ordered}",
        outcome.filled().raw()
    );
    let complete = outcome.filled().raw() == ordered;
    assert_eq!(
        complete,
        outcome.remainder() == Remainder::Filled,
        "remainder {} disagrees with the quantities",
        outcome.remainder().code()
    );
}

/// `(at_ns, qty, price_raw, fee_raw)` of each fill — the shape every price
/// golden asserts against.
fn fill_rows(outcome: &FillOutcome) -> Vec<(i64, i64, i64, i64)> {
    outcome
        .fills()
        .iter()
        .map(|fill| {
            (
                fill.at_ns(),
                fill.qty().raw(),
                fill.price().raw(),
                fill.fee().raw(),
            )
        })
        .collect()
}

fn evaluate(model: &dyn FillModel, intent: &FillIntent, path: &MarketPath) -> FillOutcome {
    let outcome = model.evaluate(intent, path, &ctx()).expect("outcome");
    assert_conserved(&outcome, intent.qty().raw());
    outcome
}

// ───────────────────────────────────────────────── 3 arms x MARKET

/// IDEAL MARKET: mid of 71,400/71,600, whole size, no latency, no impact.
#[test]
fn ideal_market_buy_fills_at_the_mid() {
    let intent = market_buy(100, TimeInForce::Day);
    let outcome = evaluate(&IdealFillModel::new(), &intent, &deep_book());

    assert_eq!(outcome.arm(), Arm::Ideal);
    assert_eq!(outcome.precision(), PrecisionTier::Quote);
    assert_eq!(outcome.remainder(), Remainder::Filled);
    // 100 x 71,500 = 7,150,000; x 0.00015 = 1,072.50 KRW at scale 5.
    assert_eq!(fill_rows(&outcome), vec![(t(1), 100, 71_500, 107_250_000)]);
    assert!(outcome.notes().is_empty(), "notes {:?}", outcome.notes());
}

/// REALISTIC MARKET: the offer, plus 200 ppm impact, snapped up one tick.
#[test]
fn realistic_market_buy_pays_the_offer_plus_impact() {
    let intent = market_buy(100, TimeInForce::Day);
    let outcome = evaluate(&RealisticFillModel::new(), &intent, &deep_book());

    assert_eq!(outcome.arm(), Arm::Realistic);
    // 71,600 + ceil(71,600 x 200 / 1e6) = 71,615 -> up to 71,700.
    // 100 x 71,700 = 7,170,000; x 0.00015 = 1,075.50 KRW.
    assert_eq!(fill_rows(&outcome), vec![(t(1), 100, 71_700, 107_550_000)]);
    assert_eq!(outcome.notes(), [Reason::MarketImpactApplied]);
}

/// STRESSED MARKET: the paid half-spread doubles (+100), then the same impact.
#[test]
fn stressed_market_buy_pays_the_widened_spread() {
    let intent = market_buy(100, TimeInForce::Day);
    let outcome = evaluate(&StressedFillModel::new(stress()), &intent, &deep_book());

    assert_eq!(outcome.arm(), Arm::Stressed);
    // spread 200, k=2 -> extra = ceil(200 x 1e6 / 2e6) = 100 -> base 71,700.
    // 71,700 + ceil(71,700 x 200 / 1e6) = 71,715 -> up to 71,800.
    assert_eq!(fill_rows(&outcome), vec![(t(1), 100, 71_800, 107_700_000)]);
    assert_eq!(
        outcome.notes(),
        [
            Reason::SpreadWidened,
            Reason::LiquidityReduced,
            Reason::MarketImpactApplied
        ]
    );
}

/// A SELL pays commission **and** 증권거래세, and rounds **down** off the grid.
#[test]
fn realistic_market_sell_rounds_down_and_pays_the_transfer_tax() {
    let intent = FillIntent::new(
        Side::Sell,
        FillKind::Market,
        shares(100),
        TimeInForce::Day,
        NOW_NS,
    )
    .expect("intent");
    let outcome = evaluate(&RealisticFillModel::new(), &intent, &deep_book());

    // 71,400 - ceil(71,400 x 200 / 1e6) = 71,385 -> down to 71,300.
    // notional 7,130,000: commission 7,130,000 x 15 = 106,950,000,
    // tax 7,130,000 x 2 x 100 = 1,426,000,000 -> 1,532,950,000 (15,329.50 KRW).
    assert_eq!(
        fill_rows(&outcome),
        vec![(t(1), 100, 71_300, 1_532_950_000)]
    );
}

// ───────────────────────────────────────────────── 3 arms x LIMIT

/// IDEAL LIMIT: the limit sits inside the band, so the arm assumes the fill —
/// the `low <= limit <= high` reading `IMP-80` §5 allows only here.
#[test]
fn ideal_limit_buy_inside_the_band_fills_at_the_limit() {
    let intent = limit_buy(100, 71_500, TimeInForce::Day);
    let outcome = evaluate(&IdealFillModel::new(), &intent, &deep_book());

    assert_eq!(fill_rows(&outcome), vec![(t(1), 100, 71_500, 107_250_000)]);
    assert!(outcome.notes().is_empty(), "notes {:?}", outcome.notes());
}

/// REALISTIC LIMIT, resting: no print at the limit would mean no fill, so the
/// fill comes from a print, and only [`QUEUE_SHARE_PPM`] of it is ours.
#[test]
fn realistic_limit_buy_takes_only_its_queue_share_of_a_print() {
    let tape = path(vec![regular_with_print(
        t(1),
        quote(71_400, 71_600, 500, 500),
        Trade::new(won(71_500), shares(400), TradeOrigin::Tick).expect("trade"),
    )]);
    let intent = limit_buy(100, 71_500, TimeInForce::Day);
    let outcome = evaluate(&RealisticFillModel::new(), &intent, &tape);

    // 400 printed x 25% = 100 ours; the order wanted exactly 100.
    assert_eq!(fill_rows(&outcome), vec![(t(1), 100, 71_500, 107_250_000)]);
    assert_eq!(outcome.notes(), [Reason::QueueShareApplied]);
}

/// REALISTIC LIMIT, marketable: it crosses and takes the offer, capped by the
/// displayed size — no impact term is stacked on top of a size cap.
#[test]
fn realistic_limit_buy_above_the_offer_crosses_the_spread() {
    let intent = limit_buy(100, 71_700, TimeInForce::Day);
    let outcome = evaluate(&RealisticFillModel::new(), &intent, &deep_book());

    assert_eq!(fill_rows(&outcome), vec![(t(1), 100, 71_600, 107_400_000)]);
    assert_eq!(outcome.notes(), [Reason::LimitCrossedSpread]);
}

/// STRESSED LIMIT: the queue share is halved and the adverse-selection
/// assumption is reported rather than baked into the price.
#[test]
fn stressed_limit_buy_halves_the_queue_share_and_reports_adverse_selection() {
    let tape = path(vec![regular_with_print(
        t(1),
        quote(71_400, 71_600, 500, 500),
        Trade::new(won(71_500), shares(400), TradeOrigin::Tick).expect("trade"),
    )]);
    let intent = limit_buy(100, 71_500, TimeInForce::Day);
    let model = StressedFillModel::new(stress());
    let outcome = evaluate(&model, &intent, &tape);

    // 400 x 25% / 2 = 50. 50 x 71,500 = 3,575,000; x 0.00015 = 536.25 KRW.
    assert_eq!(fill_rows(&outcome), vec![(t(1), 50, 71_500, 53_625_000)]);
    assert_eq!(outcome.remainder(), Remainder::Open);
    assert_eq!(
        outcome.notes(),
        [
            Reason::SpreadWidened,
            Reason::LiquidityReduced,
            Reason::QueueShareApplied,
            Reason::AdverseSelectionAssumed,
            Reason::PathEndsBeforeDeadline
        ]
    );
    // The magnitude stays on the profile; it never becomes a price.
    assert_eq!(model.profile().adverse_move(), ppm(50_000));
}

/// A limit the market never comes back to fills nothing, and says why.
#[test]
fn a_limit_the_price_moved_away_from_never_fills() {
    let tape = path(vec![regular_with_print(
        t(1),
        quote(71_400, 71_600, 500, 500),
        Trade::new(won(71_500), shares(400), TradeOrigin::Tick).expect("trade"),
    )]);
    let intent = limit_buy(100, 71_000, TimeInForce::Day);
    let outcome = evaluate(&RealisticFillModel::new(), &intent, &tape);

    assert_eq!(outcome.filled(), shares(0));
    assert_eq!(outcome.remainder(), Remainder::Open);
    assert_eq!(
        outcome.notes(),
        [Reason::PriceMovedAway, Reason::PathEndsBeforeDeadline]
    );
}

// ───────────────────────────────────────────────── partial fill / carry

/// Displayed size is the per-point cap; the rest carries, and the price the
/// remainder pays is recomputed from *its own* size at each point.
#[test]
fn a_market_remainder_carries_to_the_next_point() {
    let tape = path(vec![
        regular(t(1), quote(71_400, 71_600, 100, 100)),
        regular(t(2), quote(71_500, 71_700, 100, 100)),
        regular(t(3), quote(71_600, 71_800, 100, 100)),
    ]);
    let intent = market_buy(300, TimeInForce::Day);
    let outcome = evaluate(&RealisticFillModel::new(), &intent, &tape);

    // 300 -> 274 ppm on 71,600 = +20 -> 71,620 -> 71,700
    // 200 -> 242 ppm on 71,700 = +18 -> 71,718 -> 71,800
    // 100 -> 200 ppm on 71,800 = +15 -> 71,815 -> 71,900
    assert_eq!(
        fill_rows(&outcome),
        vec![
            (t(1), 100, 71_700, 107_550_000),
            (t(2), 100, 71_800, 107_700_000),
            (t(3), 100, 71_900, 107_850_000),
        ]
    );
    assert_eq!(outcome.remainder(), Remainder::Filled);
}

/// The carry budget is a modelling boundary and is reported as one, not filled
/// through.
#[test]
fn a_market_remainder_past_the_carry_budget_is_not_invented() {
    let tape = path(
        (1..=6)
            .map(|n| regular(t(n), quote(71_400, 71_600, 100, 100)))
            .collect(),
    );
    let intent = market_buy(600, TimeInForce::Day);
    let outcome = evaluate(&RealisticFillModel::new(), &intent, &tape);

    // Five fills of 100; the impact term falls as the remainder shrinks but
    // never by a whole tick, so every fill lands on 71,700.
    assert_eq!(outcome.fills().len(), MAX_CARRY_POINTS);
    assert_eq!(outcome.filled(), shares(500));
    assert!(
        outcome
            .fills()
            .iter()
            .all(|fill| fill.price() == won(71_700)),
        "rows {:?}",
        fill_rows(&outcome)
    );
    assert_eq!(
        outcome.remainder(),
        Remainder::Cancelled(CancelCause::CarryExhausted)
    );
    assert!(outcome.notes().contains(&Reason::MarketCarryExhausted));
}

// ───────────────────────────────────────────────── TIF and deadlines

/// IOC takes what is immediately there and cancels the rest.
#[test]
fn ioc_fills_the_immediately_available_size_and_cancels_the_remainder() {
    let tape = path(vec![
        regular(t(1), quote(71_400, 71_600, 100, 100)),
        regular(t(2), quote(71_400, 71_600, 100, 100)),
    ]);
    let intent = market_buy(300, TimeInForce::Ioc);
    let outcome = evaluate(&RealisticFillModel::new(), &intent, &tape);

    assert_eq!(fill_rows(&outcome), vec![(t(1), 100, 71_700, 107_550_000)]);
    assert_eq!(outcome.remainder(), Remainder::Cancelled(CancelCause::Ioc));
}

/// FOK fills in full or not at all — the whole point of the negative control.
#[test]
fn fok_fills_nothing_when_the_full_size_is_not_immediately_available() {
    let tape = path(vec![
        regular(t(1), quote(71_400, 71_600, 100, 100)),
        regular(t(2), quote(71_400, 71_600, 500, 500)),
    ]);
    let intent = market_buy(300, TimeInForce::Fok);
    let outcome = evaluate(&RealisticFillModel::new(), &intent, &tape);

    assert_eq!(outcome.filled(), shares(0));
    assert!(outcome.fills().is_empty());
    assert_eq!(outcome.remainder(), Remainder::Cancelled(CancelCause::Fok));
}

/// The same FOK against enough displayed size fills whole.
#[test]
fn fok_fills_in_full_when_the_whole_size_is_displayed() {
    let tape = path(vec![regular(t(1), quote(71_400, 71_600, 300, 300))]);
    let intent = market_buy(300, TimeInForce::Fok);
    let outcome = evaluate(&RealisticFillModel::new(), &intent, &tape);

    // 300 -> 274 ppm on 71,600 = +20 -> 71,620 -> 71,700; 300 x 71,700 x 0.00015.
    assert_eq!(fill_rows(&outcome), vec![(t(1), 300, 71_700, 322_650_000)]);
    assert_eq!(outcome.remainder(), Remainder::Filled);
}

/// A DAY remainder dies at the session end once the tape covers it.
#[test]
fn a_day_remainder_is_cancelled_at_the_session_end() {
    let tape = path(vec![
        regular(t(1), quote(71_400, 71_600, 100, 100)),
        print_only(t(2), SessionPhase::Closed, 72_000, 10, TradeOrigin::Tick),
    ]);
    let intent = market_buy(300, TimeInForce::Day);
    let outcome = RealisticFillModel::new()
        .evaluate(&intent, &tape, &ctx_with(t(2), None))
        .expect("outcome");
    assert_conserved(&outcome, 300);

    assert_eq!(outcome.filled(), shares(100));
    assert_eq!(
        outcome.remainder(),
        Remainder::Cancelled(CancelCause::SessionEnd)
    );
    assert!(outcome.notes().contains(&Reason::ClosedSessionIgnored));
}

/// A strategy deadline that lands on the session end still reads as an expiry
/// (`IMP-80` §7: strategy expiry overrides).
#[test]
fn a_strategy_expiry_outranks_the_session_end() {
    let tape = path(vec![
        regular(t(1), quote(71_400, 71_600, 100, 100)),
        regular(t(2), quote(71_400, 71_600, 100, 100)),
    ]);
    let intent = market_buy(300, TimeInForce::Day);
    let outcome = RealisticFillModel::new()
        .evaluate(&intent, &tape, &ctx_with(t(2), Some(t(1))))
        .expect("outcome");
    assert_conserved(&outcome, 300);

    assert_eq!(outcome.filled(), shares(100));
    assert_eq!(
        outcome.remainder(),
        Remainder::Cancelled(CancelCause::StrategyExpiry)
    );
}

/// A tape that never reaches the order refuses to call it a no-fill *result*.
#[test]
fn a_tape_that_ends_before_the_order_reports_no_evidence() {
    let tape = path(vec![regular(t(1), quote(71_400, 71_600, 500, 500))]);
    let intent = FillIntent::new(
        Side::Buy,
        FillKind::Market,
        shares(100),
        TimeInForce::Day,
        t(2),
    )
    .expect("intent");
    let outcome = evaluate(&RealisticFillModel::new(), &intent, &tape);

    assert_eq!(outcome.filled(), shares(0));
    assert_eq!(outcome.remainder(), Remainder::NoFill);
    assert!(outcome.notes().contains(&Reason::NoExecutablePoint));
}

// ───────────────────────────────────────────────── session structure

/// No auction price, no auction fill, and no falling back to the book.
#[test]
fn an_auction_without_a_price_is_refused_by_every_arm() {
    let tape = path(vec![
        MarketPoint::new(
            t(1),
            Some(quote(71_400, 71_600, 500, 500)),
            None,
            SessionPhase::OpeningAuction,
            None,
            Some(shares(VOLUME_HINT)),
            Some(ppm(VOLATILITY_PPM)),
        )
        .expect("point"),
    ]);
    let intent = market_buy(100, TimeInForce::Day);

    for model in arms() {
        let err = model
            .evaluate(&intent, &tape, &ctx())
            .expect_err("auction with no price");
        assert_eq!(err, FillModelError::NoAuctionData { at_ns: t(1) });
    }
}

/// With a price, the auction fills at that one price and says that the size was
/// an assumption.
#[test]
fn an_auction_fills_at_the_auction_price_and_flags_the_unknown_size() {
    let tape = path(vec![auction(
        t(1),
        SessionPhase::OpeningAuction,
        Some(71_000),
    )]);
    let intent = market_buy(100, TimeInForce::Day);
    let outcome = evaluate(&RealisticFillModel::new(), &intent, &tape);

    assert_eq!(fill_rows(&outcome), vec![(t(1), 100, 71_000, 106_500_000)]);
    assert_eq!(outcome.precision(), PrecisionTier::TradeOnly);
    assert_eq!(
        outcome.notes(),
        [
            Reason::PrecisionTradeOnly,
            Reason::AuctionFill,
            Reason::AuctionSizeUnknown
        ]
    );
}

/// Halt, VI and price lock all suppress matching; the order survives and fills
/// at the first regular point after the suspension.
#[test]
fn nothing_fills_during_a_suspension_and_the_order_resumes_after_it() {
    for suspended in [
        SessionPhase::Halt,
        SessionPhase::Vi,
        SessionPhase::PriceLock,
    ] {
        assert!(
            suspended.is_suspended(),
            "{suspended} must suspend matching"
        );

        let tape = path(vec![
            bare(t(1), suspended),
            regular(t(2), quote(71_400, 71_600, 500, 500)),
        ]);
        let intent = market_buy(100, TimeInForce::Day);
        let outcome = evaluate(&RealisticFillModel::new(), &intent, &tape);

        assert_eq!(
            fill_rows(&outcome),
            vec![(t(2), 100, 71_700, 107_550_000)],
            "{suspended}"
        );
        assert_eq!(
            outcome.notes(),
            [Reason::TradingSuspended, Reason::MarketImpactApplied],
            "{suspended}"
        );
    }
}

/// `IMP-80` §6: the same 72,000 is a fill in the closing auction and is not a
/// fill as the daily close print.
#[test]
fn a_closing_auction_price_fills_and_a_daily_close_print_does_not() {
    let intent = market_buy(100, TimeInForce::Day);

    let closed = evaluate(
        &RealisticFillModel::new(),
        &intent,
        &path(vec![print_only(
            t(1),
            SessionPhase::Closed,
            72_000,
            10,
            TradeOrigin::Tick,
        )]),
    );
    assert_eq!(closed.filled(), shares(0));
    assert_eq!(closed.remainder(), Remainder::Open);
    assert!(closed.notes().contains(&Reason::ClosedSessionIgnored));

    let auctioned = evaluate(
        &RealisticFillModel::new(),
        &intent,
        &path(vec![auction(
            t(1),
            SessionPhase::ClosingAuction,
            Some(72_000),
        )]),
    );
    assert_eq!(auctioned.filled(), shares(100));
    assert_eq!(auctioned.fills()[0].price(), won(72_000));
}

/// Pre-open rests the order; it does not match it.
#[test]
fn a_pre_open_point_rests_the_order() {
    let tape = path(vec![
        MarketPoint::new(
            t(1),
            Some(quote(71_400, 71_600, 500, 500)),
            None,
            SessionPhase::PreOpen,
            None,
            Some(shares(VOLUME_HINT)),
            Some(ppm(VOLATILITY_PPM)),
        )
        .expect("point"),
        regular(t(2), quote(71_400, 71_600, 500, 500)),
    ]);
    let intent = market_buy(100, TimeInForce::Day);
    let outcome = evaluate(&RealisticFillModel::new(), &intent, &tape);

    assert_eq!(fill_rows(&outcome), vec![(t(2), 100, 71_700, 107_550_000)]);
    assert_eq!(
        outcome.notes(),
        [Reason::PreOpenNotExecutable, Reason::MarketImpactApplied]
    );
}

/// The latency window is not an additive term: the order meets a later point,
/// and the note records that the price it met had moved.
#[test]
fn latency_makes_the_order_meet_a_later_and_worse_quote() {
    let tape = path(vec![
        // Before `submitted_at + 150ms`: seen, never traded against.
        MarketPoint::new(
            NOW_NS,
            Some(quote(71_400, 71_600, 500, 500)),
            None,
            SessionPhase::Regular,
            None,
            Some(shares(VOLUME_HINT)),
            Some(ppm(VOLATILITY_PPM)),
        )
        .expect("point"),
        regular(t(1), quote(71_500, 71_700, 500, 500)),
    ]);
    let intent = market_buy(100, TimeInForce::Day);
    let outcome = evaluate(&RealisticFillModel::new(), &intent, &tape);

    // 71,700 + ceil(71,700 x 200 / 1e6) = 71,715 -> up to 71,800.
    assert_eq!(fill_rows(&outcome), vec![(t(1), 100, 71_800, 107_700_000)]);
    assert_eq!(
        outcome.notes(),
        [Reason::LatencyMove, Reason::MarketImpactApplied]
    );
}

// ───────────────────────────────────────────────── precision tiers

/// A quote-less tape degrades the ideal arm's label and stops the other two
/// outright: displayed size is their whole size model.
#[test]
fn a_quote_less_tape_is_ideal_only_and_degrades_to_trade_precision() {
    let tape = path(vec![print_only(
        t(1),
        SessionPhase::Regular,
        71_500,
        1_000,
        TradeOrigin::Tick,
    )]);
    let intent = market_buy(100, TimeInForce::Day);

    let ideal = evaluate(&IdealFillModel::new(), &intent, &tape);
    assert_eq!(ideal.precision(), PrecisionTier::TradeOnly);
    assert_eq!(fill_rows(&ideal), vec![(t(1), 100, 71_500, 107_250_000)]);
    assert_eq!(ideal.notes(), [Reason::PrecisionTradeOnly]);

    for (model, arm) in [
        (
            Box::new(RealisticFillModel::new()) as Box<dyn FillModel>,
            Arm::Realistic,
        ),
        (Box::new(StressedFillModel::new(stress())), Arm::Stressed),
    ] {
        let err = model
            .evaluate(&intent, &tape, &ctx())
            .expect_err("no quote");
        assert_eq!(err, FillModelError::QuoteRequired { at_ns: t(1), arm });
    }
}

/// A bar-derived price is labelled as one, and `EXACT` is not a label at all.
#[test]
fn a_bar_only_tape_degrades_further_still() {
    let tape = path(vec![print_only(
        t(1),
        SessionPhase::Regular,
        71_500,
        1_000,
        TradeOrigin::BarClose,
    )]);
    let intent = market_buy(100, TimeInForce::Day);
    let outcome = evaluate(&IdealFillModel::new(), &intent, &tape);

    assert_eq!(outcome.precision(), PrecisionTier::BarOnly);
    assert_eq!(outcome.notes(), [Reason::PrecisionBarOnly]);
    assert!(
        !PrecisionTier::ALL
            .iter()
            .any(|tier| tier.code().contains("EXACT")),
        "no tier may claim exactness"
    );
}

/// Worst-of across the tape: one bar anywhere makes the whole path bar-grade.
#[test]
fn path_precision_is_the_worst_point_not_the_best() {
    let tape = path(vec![
        regular(t(1), quote(71_400, 71_600, 500, 500)),
        print_only(
            t(2),
            SessionPhase::Regular,
            71_500,
            10,
            TradeOrigin::BarClose,
        ),
    ]);
    assert_eq!(tape.precision_tier(), PrecisionTier::BarOnly);
}

// ───────────────────────────────────────────────── 3-arm ordering

/// `STRATEGY.md` §11: cost is monotone across the arms, so a promotion read
/// from the pessimistic two can never be flattered by the optimistic one.
#[test]
fn the_three_arms_are_cost_monotone() {
    let tape = deep_book();
    for intent in [
        market_buy(100, TimeInForce::Day),
        limit_buy(100, 71_700, TimeInForce::Day),
    ] {
        let outcomes: Vec<FillOutcome> = arms()
            .into_iter()
            .map(|model| evaluate(model.as_ref(), &intent, &tape))
            .collect();

        for outcome in &outcomes {
            assert_eq!(outcome.filled(), shares(100), "all three must fill whole");
        }
        let notionals: Vec<i128> = outcomes
            .iter()
            .map(|outcome| outcome.notional_raw().expect("notional"))
            .collect();
        assert!(
            notionals[0] <= notionals[1] && notionals[1] <= notionals[2],
            "ideal {} <= realistic {} <= stressed {} must hold",
            notionals[0],
            notionals[1],
            notionals[2]
        );
    }
}

/// The same inputs give the same outcome, byte for byte.
#[test]
fn the_same_inputs_give_the_same_outcome() {
    let tape = path(vec![
        regular(t(1), quote(71_400, 71_600, 100, 100)),
        bare(t(2), SessionPhase::Vi),
        regular_with_print(
            t(3),
            quote(71_500, 71_700, 100, 100),
            Trade::new(won(71_600), shares(400), TradeOrigin::Tick).expect("trade"),
        ),
    ]);
    let intent = market_buy(300, TimeInForce::Day);

    for model in arms() {
        let first = model.evaluate(&intent, &tape, &ctx()).expect("first");
        let second = model.evaluate(&intent, &tape, &ctx()).expect("second");
        assert_eq!(first, second, "arm {} must be deterministic", model.arm());
    }
}

// ───────────────────────────────────────────────── the constants

/// The impact and queue constants are pinned. Changing one is a repricing of
/// every Shadow result, so it fails here first.
#[test]
fn the_model_constants_are_pinned() {
    assert_eq!(
        TAKER_IMPACT_PPM, 100,
        "1.0 bp, from slippage::DEFAULT_TAKER_IMPACT_BPS"
    );
    assert_eq!(
        BOUCHAUD_Y_PPM, 500_000,
        "0.5, from slippage::DEFAULT_BOUCHAUD_Y"
    );
    assert_eq!(
        QUEUE_SHARE_PPM, 250_000,
        "25% of a print, declared prior [U]"
    );
    assert_eq!(MAX_CARRY_POINTS, 5, "modelling budget, declared prior [U]");
    assert_eq!(PPM, 1_000_000);
}

/// The square-root law, at the five sizes the goldens above rely on.
#[test]
fn the_impact_law_is_square_root_in_size() {
    let volume = shares(VOLUME_HINT);
    let volatility = ppm(VOLATILITY_PPM);
    for (qty, expected) in [(100, 200), (200, 242), (300, 274), (400, 300), (600, 345)] {
        assert_eq!(
            impact_ppm(shares(qty), volume, volatility).expect("impact"),
            ppm(expected),
            "qty {qty}"
        );
    }
    // Quadrupling the size doubles the size-dependent term (200 -> 400 ppm over
    // the 100 ppm taker floor), which is the square-root law and not a linear one.
    let one = impact_ppm(shares(100), volume, volatility)
        .expect("impact")
        .get()
        - TAKER_IMPACT_PPM;
    let four = impact_ppm(shares(400), volume, volatility)
        .expect("impact")
        .get()
        - TAKER_IMPACT_PPM;
    assert_eq!(four, 2 * one);
}

/// A missing liquidity hint is a refusal, never a zero.
#[test]
fn a_market_order_without_liquidity_hints_is_refused() {
    let tape = path(vec![
        MarketPoint::new(
            t(1),
            Some(quote(71_400, 71_600, 500, 500)),
            None,
            SessionPhase::Regular,
            None,
            None,
            None,
        )
        .expect("point"),
    ]);
    let err = RealisticFillModel::new()
        .evaluate(&market_buy(100, TimeInForce::Day), &tape, &ctx())
        .expect_err("no hints");
    assert_eq!(err, FillModelError::MissingLiquidityHint { at_ns: t(1) });
}

// ───────────────────────────────────────────────── malformed input

#[test]
fn a_crossed_book_is_refused_rather_than_repaired() {
    let err = QuoteSnapshot::new(
        won(71_700),
        won(71_600),
        shares(1),
        shares(1),
        Quality::Healthy,
    )
    .expect_err("crossed");
    assert!(err.to_string().contains("crossed book"), "got {err}");
}

#[test]
fn a_path_must_be_strictly_ascending() {
    let err = MarketPath::new(vec![
        regular(t(2), quote(71_400, 71_600, 1, 1)),
        regular(t(1), quote(71_400, 71_600, 1, 1)),
    ])
    .expect_err("descending");
    assert_eq!(err, FillModelError::NonMonotonicPath { index: 1 });

    let err = MarketPath::new(vec![
        regular(t(1), quote(71_400, 71_600, 1, 1)),
        regular(t(1), quote(71_400, 71_600, 1, 1)),
    ])
    .expect_err("duplicate instant");
    assert_eq!(err, FillModelError::NonMonotonicPath { index: 1 });
}

#[test]
fn an_empty_path_is_refused() {
    let err = MarketPath::new(Vec::new()).expect_err("empty");
    assert!(err.to_string().contains("at least one point"), "got {err}");
}

#[test]
fn a_stress_profile_may_not_be_gentler_than_realistic() {
    let err =
        StressProfile::new(ppm(999_999), ppm(PPM), ppm(PPM), ppm(0)).expect_err("below neutral");
    assert!(err.to_string().contains("spread_mult"), "got {err}");
}

/// The conservation equation is enforced at construction, not merely asserted
/// by the arms.
#[test]
fn an_outcome_that_breaks_conservation_cannot_be_built() {
    let err = FillOutcome::new(
        shares(100),
        Vec::new(),
        Remainder::Filled,
        PrecisionTier::Quote,
        Arm::Ideal,
        Vec::new(),
    )
    .expect_err("empty fills cannot be FILLED");
    assert!(matches!(err, FillModelError::Conservation(_)), "got {err}");
}

// ───────────────────────────────────────────────── the order bridge

/// A `LIMIT` `OrderIntent` converts without losing its limit price, and the
/// submission instant comes from the caller — never from a clock.
#[test]
fn an_order_intent_converts_into_a_fill_intent() {
    let order = OrderIntent::new(
        "INT-0001",
        IdempotencyKey::derive(
            "KR-ACCT-1",
            &InstrumentId::new("KRX:005930").expect("instrument"),
            "INT-0001",
            7,
        )
        .expect("key"),
        "KR-ACCT-1",
        InstrumentId::new("KRX:005930").expect("instrument"),
        Side::Buy,
        OrderKind::Limit,
        TimeInForce::Ioc,
        shares(100),
        Some(won(71_500)),
        3,
        ScenarioPin::new("SC-1", 2).expect("scenario pin"),
        PackagePin::new("PKG-1", PACKAGE_HASH).expect("package pin"),
        "DEC-1",
    )
    .expect("order intent");

    let fill_intent = FillIntent::from((&order, NOW_NS));
    assert_eq!(fill_intent.side(), Side::Buy);
    assert_eq!(fill_intent.kind(), FillKind::Limit { limit: won(71_500) });
    assert_eq!(fill_intent.qty(), shares(100));
    assert_eq!(fill_intent.tif(), TimeInForce::Ioc);
    assert_eq!(fill_intent.submitted_at_ns(), NOW_NS);
}

// ───────────────────────────────────────────────── helpers

/// The three arms, in `IDEAL -> REALISTIC -> STRESSED` order.
fn arms() -> Vec<Box<dyn FillModel>> {
    vec![
        Box::new(IdealFillModel::new()),
        Box::new(RealisticFillModel::new()),
        Box::new(StressedFillModel::new(stress())),
    ]
}
