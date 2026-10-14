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
//! snapped **up** to the 100 KRW grid: **71,700**. A SELL fill pays
//! `notional x 215` (commission 15 + tax 200 at scale 5).
//!
//! # Resting limits (`realistic_fill.v3`)
//!
//! A limit meets the book at the first continuous point: its queue is the
//! displayed size on its own side when the limit *is* that side's best price,
//! `0` when it improves on it, unobservable when it sits deeper or the point has
//! no usable (`HEALTHY`) quote. Every later print through the limit fills it up
//! to the print's size; every later tick print at the limit goes to the queue
//! first; after each point's print, the size that point shows at the limit
//! caps the queue (a queue never shown takes the first size shown). With
//! latency `150 ms` every order below meets the book at `t(1)`.
//!
//! # What is asserted
//!
//! Three arms x MARKET/LIMIT; the conservation equation on every outcome; the
//! partial-fill carry; all four TIF/deadline rules; an auction without its
//! price (no fill, order kept) and one with it; zero
//! fills through a halt and a fill after it resumes; a KRX VI call — nothing
//! continuous inside it, one whole match at its first print, a protective
//! sell no exception, an order arriving after the match, a call ended before
//! its match printed, an IOC against it; the close auction against
//! the daily close; the resting-limit queue rule at each boundary, buy and
//! sell, including how a later size shortens it and never lengthens it; a
//! LIMIT with no usable quote; a MARKET order with no usable quote against the
//! next print, and one with no impact hints; the quote-less degradation; the
//! three-arm cost ordering with and without a quote; determinism; and the
//! impact constants and the rule id themselves, so that changing one fails a
//! golden instead of quietly repricing a year of Shadow.

use stock_data::cost::KrCostModel;
use stock_domain::instrument::InstrumentId;
use stock_domain::numeric::{Price, Qty};
use stock_domain::quality::Quality;
use stock_execution::OrderSession;
use stock_execution::fill_model::{
    Arm, BOUCHAUD_Y_PPM, CancelCause, FeeSchedule, FillContext, FillIntent, FillKind, FillModel,
    FillModelError, FillOutcome, IdealFillModel, MAX_CARRY_POINTS, MarketPath, MarketPoint, PPM,
    Ppm, PrecisionTier, QuoteSnapshot, REALISTIC_FILL_RULE_ID, RealisticFillModel, Reason,
    Remainder, SessionPhase, StressProfile, StressedFillModel, TAKER_IMPACT_PPM, Trade,
    TradeOrigin, impact_ppm,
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

fn limit_sell(qty: i64, limit: i64, tif: TimeInForce) -> FillIntent {
    FillIntent::new(
        Side::Sell,
        FillKind::Limit { limit: won(limit) },
        shares(qty),
        tif,
        NOW_NS,
    )
    .expect("intent")
}

fn market_sell(qty: i64, tif: TimeInForce) -> FillIntent {
    FillIntent::new(Side::Sell, FillKind::Market, shares(qty), tif, NOW_NS).expect("intent")
}

/// A single printed trade.
fn tick(price: i64, size: i64) -> Trade {
    Trade::new(won(price), shares(size), TradeOrigin::Tick).expect("trade")
}

/// A bar close standing in for a print.
fn bar(price: i64, size: i64) -> Trade {
    Trade::new(won(price), shares(size), TradeOrigin::BarClose).expect("trade")
}

/// A quote whose quality is stated, for the usable-quote goldens.
fn graded_quote(bid: i64, ask: i64, size: i64, quality: Quality) -> QuoteSnapshot {
    QuoteSnapshot::new(won(bid), won(ask), shares(size), shares(size), quality).expect("quote")
}

/// A continuous point whose quote feed is down: no book, the impact hints, and
/// a print when one is given.
fn quoteless(at_ns: i64, trade: Option<Trade>) -> MarketPoint {
    MarketPoint::new(
        at_ns,
        None,
        trade,
        SessionPhase::Regular,
        None,
        Some(shares(VOLUME_HINT)),
        Some(ppm(VOLATILITY_PPM)),
    )
    .expect("point")
}

/// A continuous point with a book, the hints and an optional print.
fn book_point(at_ns: i64, quote_snapshot: QuoteSnapshot, trade: Option<Trade>) -> MarketPoint {
    MarketPoint::new(
        at_ns,
        Some(quote_snapshot),
        trade,
        SessionPhase::Regular,
        None,
        Some(shares(VOLUME_HINT)),
        Some(ppm(VOLATILITY_PPM)),
    )
    .expect("point")
}

/// A resting-limit tape: the order joins behind `join` at `t(1)`, then each
/// later point shows `join` again with the print given, at `t(2)`, `t(3)`, …
fn resting_tape(join: QuoteSnapshot, prints: &[Trade]) -> MarketPath {
    let mut points = vec![regular(t(1), join)];
    for (offset, trade) in (2..).zip(prints) {
        points.push(regular_with_print(t(offset), join, *trade));
    }
    path(points)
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

/// REALISTIC LIMIT, resting: the order joins at `t(1)` and fills only from a
/// print that comes after it. 71,500 improves on the 71,400 bid, so nothing is
/// queued ahead and the whole 150 printed at `t(2)` is available.
#[test]
fn realistic_limit_buy_rests_then_fills_from_a_later_print() {
    let tape = resting_tape(quote(71_400, 71_600, 500, 500), &[tick(71_500, 150)]);
    let intent = limit_buy(100, 71_500, TimeInForce::Day);
    let outcome = evaluate(&RealisticFillModel::new(), &intent, &tape);

    // 100 x 71,500 = 7,150,000; x 0.00015 = 1,072.50 KRW.
    assert_eq!(fill_rows(&outcome), vec![(t(2), 100, 71_500, 107_250_000)]);
    assert_eq!(outcome.remainder(), Remainder::Filled);
    assert_eq!(
        outcome.notes(),
        [Reason::PriceMovedAway, Reason::QueueAheadConsumed]
    );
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

/// STRESSED LIMIT: the same print, halved — the queue ahead is a market fact
/// and is not stressed, what reaches the order is — and the adverse-selection
/// assumption is reported rather than baked into the price.
#[test]
fn stressed_limit_buy_takes_half_of_the_print_and_reports_adverse_selection() {
    let tape = resting_tape(quote(71_400, 71_600, 500, 500), &[tick(71_500, 150)]);
    let intent = limit_buy(100, 71_500, TimeInForce::Day);
    let model = StressedFillModel::new(stress());
    let outcome = evaluate(&model, &intent, &tape);

    // 150 / 2 = 75. 75 x 71,500 = 5,362,500; x 0.00015 = 804.375 KRW.
    assert_eq!(fill_rows(&outcome), vec![(t(2), 75, 71_500, 80_437_500)]);
    assert_eq!(outcome.remainder(), Remainder::Open);
    assert_eq!(
        outcome.notes(),
        [
            Reason::SpreadWidened,
            Reason::LiquidityReduced,
            Reason::PriceMovedAway,
            Reason::QueueAheadConsumed,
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

// ───────────────────────────────────── resting limits (realistic_fill.v3)

/// A print through the limit empties the order's price level first: the order
/// fills at its own limit up to the print's size, whatever was queued ahead.
/// The same size printed *at* the limit goes to the 500 ahead instead.
#[test]
fn a_print_through_the_limit_fills_up_to_its_size_whatever_is_queued_ahead() {
    // 71,400 is the bid, 500 displayed: 500 ahead of the order.
    let join = quote(71_400, 71_600, 500, 500);
    let intent = limit_buy(100, 71_400, TimeInForce::Day);
    let model = RealisticFillModel::new();

    // Exactly the remainder: filled, at 71,400 and not at the 71,300 print.
    // 100 x 71,400 = 7,140,000; x 0.00015 = 1,071.00 KRW.
    let full = evaluate(&model, &intent, &resting_tape(join, &[tick(71_300, 100)]));
    assert_eq!(fill_rows(&full), vec![(t(2), 100, 71_400, 107_100_000)]);
    assert_eq!(full.remainder(), Remainder::Filled);
    assert_eq!(
        full.notes(),
        [Reason::PriceMovedAway, Reason::LimitTradedThrough]
    );

    // One share short: the print's size is the bound. 99 x 71,400 x 0.00015.
    let short = evaluate(&model, &intent, &resting_tape(join, &[tick(71_300, 99)]));
    assert_eq!(fill_rows(&short), vec![(t(2), 99, 71_400, 106_029_000)]);
    assert_eq!(short.remainder(), Remainder::Open);

    // The same 100 at the limit rather than through it: the queue takes it.
    let at = evaluate(&model, &intent, &resting_tape(join, &[tick(71_400, 100)]));
    assert_eq!(at.filled(), shares(0));
    assert_eq!(
        at.notes(),
        [
            Reason::PriceMovedAway,
            Reason::QueueAheadConsumed,
            Reason::PathEndsBeforeDeadline
        ]
    );
}

/// A print at the limit goes to the queue ahead first. With 100 displayed at
/// the bid when the order joined, the order's share of a print is
/// `print - 100`, never less than nothing.
#[test]
fn a_print_at_the_limit_fills_only_what_the_queue_ahead_leaves() {
    let join = quote(71_400, 71_600, 100, 100);
    let intent = limit_buy(100, 71_400, TimeInForce::Day);

    for (printed, expected) in [
        (60, vec![]),
        // The boundary: a print exactly the size of the queue clears it and
        // reaches nobody behind it; one share more reaches the order.
        (100, vec![]),
        (101, vec![(t(2), 1, 71_400, 1_071_000)]),
        // 160 - 100 = 60. 60 x 71,400 = 4,284,000; x 0.00015 = 642.60 KRW.
        (160, vec![(t(2), 60, 71_400, 64_260_000)]),
    ] {
        let outcome = evaluate(
            &RealisticFillModel::new(),
            &intent,
            &resting_tape(join, &[tick(71_400, printed)]),
        );
        assert_eq!(fill_rows(&outcome), expected, "print of {printed}");
        assert_eq!(outcome.remainder(), Remainder::Open, "print of {printed}");
        assert_eq!(
            outcome.notes(),
            [
                Reason::PriceMovedAway,
                Reason::QueueAheadConsumed,
                Reason::PathEndsBeforeDeadline
            ],
            "print of {printed}"
        );
    }
}

/// 71,500 improves on the 71,400 bid: nobody was displayed at that price, so
/// the order is first in line. The same 40 printed at the bid, behind the 40
/// displayed there, never reaches it.
#[test]
fn a_limit_that_improves_on_the_best_has_nothing_ahead_of_it() {
    let improved = evaluate(
        &RealisticFillModel::new(),
        &limit_buy(100, 71_500, TimeInForce::Day),
        &resting_tape(quote(71_400, 71_600, 500, 500), &[tick(71_500, 40)]),
    );
    // 40 x 71,500 = 2,860,000; x 0.00015 = 429.00 KRW.
    assert_eq!(fill_rows(&improved), vec![(t(2), 40, 71_500, 42_900_000)]);

    let behind = evaluate(
        &RealisticFillModel::new(),
        &limit_buy(100, 71_400, TimeInForce::Day),
        &resting_tape(quote(71_400, 71_600, 40, 500), &[tick(71_400, 40)]),
    );
    assert_eq!(behind.filled(), shares(0));
}

/// 71,300 sits below the 71,400 bid, where an L1 tape shows no size: a print
/// at 71,300 cannot be shown to reach the order. Once a quote shows 71,300 at
/// the best, all 20 shown there are taken to be ahead of the order, and the
/// next print at 71,300 fills what they leave. A best that falls below the
/// limit shows nobody resting at it, so the queue is empty; and a print through
/// the limit fills it whatever was known.
#[test]
fn a_limit_deeper_than_the_best_takes_the_first_size_shown_as_its_queue() {
    let intent = limit_buy(100, 71_300, TimeInForce::Day);
    let model = RealisticFillModel::new();

    let shown_later = path(vec![
        regular(t(1), quote(71_400, 71_600, 500, 500)),
        regular_with_print(t(2), quote(71_400, 71_600, 500, 500), tick(71_300, 1_000)),
        regular(t(3), quote(71_300, 71_500, 20, 500)),
        regular_with_print(t(4), quote(71_300, 71_500, 20, 500), tick(71_300, 50)),
    ]);
    let outcome = evaluate(&model, &intent, &shown_later);
    // 50 printed, 20 ahead: 30 x 71,300 = 2,139,000; x 0.00015 = 320.85 KRW.
    assert_eq!(fill_rows(&outcome), vec![(t(4), 30, 71_300, 32_085_000)]);
    assert_eq!(outcome.remainder(), Remainder::Open);
    assert_eq!(
        outcome.notes(),
        [
            Reason::PriceMovedAway,
            Reason::QueueUnobservable,
            Reason::QueueAheadConsumed,
            Reason::PathEndsBeforeDeadline
        ]
    );

    // The bid falls to 71,200: nobody rests at 71,300, so the 40 printed there
    // next are all the order's. 40 x 71,300 = 2,852,000.
    let emptied = path(vec![
        regular(t(1), quote(71_400, 71_600, 500, 500)),
        regular(t(2), quote(71_200, 71_400, 500, 500)),
        regular_with_print(t(3), quote(71_200, 71_400, 500, 500), tick(71_300, 40)),
    ]);
    let outcome = evaluate(&model, &intent, &emptied);
    assert_eq!(fill_rows(&outcome), vec![(t(3), 40, 71_300, 42_780_000)]);

    // Never shown, then traded through: the whole order at 71,300.
    let through = path(vec![
        regular(t(1), quote(71_400, 71_600, 500, 500)),
        regular_with_print(t(2), quote(71_100, 71_400, 500, 500), tick(71_200, 1_000)),
    ]);
    let outcome = evaluate(&model, &intent, &through);
    // 100 x 71,300 = 7,130,000; x 0.00015 = 1,069.50 KRW.
    assert_eq!(fill_rows(&outcome), vec![(t(2), 100, 71_300, 106_950_000)]);
    assert_eq!(outcome.remainder(), Remainder::Filled);
}

/// The risk-averse queue: every later sight of the limit's price at the best
/// caps the queue at the size shown, and a size that grows never lengthens it
/// — whoever arrived after the order stands behind it. A point's print is
/// applied before the size that point shows, so one print never shortens the
/// queue twice.
#[test]
fn the_queue_ahead_shrinks_with_the_size_shown_and_never_grows() {
    let intent = limit_buy(100, 71_400, TimeInForce::Day);
    let model = RealisticFillModel::new();

    // 100 ahead; the bid then shows 30, so at most 30 are: 50 printed leaves
    // 20 for the order. 20 x 71,400 = 1,428,000; x 0.00015 = 214.20 KRW.
    let shrunk = evaluate(
        &model,
        &intent,
        &path(vec![
            regular(t(1), quote(71_400, 71_600, 100, 100)),
            regular(t(2), quote(71_400, 71_600, 30, 100)),
            regular_with_print(t(3), quote(71_400, 71_600, 30, 100), tick(71_400, 50)),
        ]),
    );
    assert_eq!(fill_rows(&shrunk), vec![(t(3), 20, 71_400, 21_420_000)]);

    // 30 ahead; the bid then shows 500. The same 50 still leaves 20.
    let grown = evaluate(
        &model,
        &intent,
        &path(vec![
            regular(t(1), quote(71_400, 71_600, 30, 100)),
            regular(t(2), quote(71_400, 71_600, 500, 100)),
            regular_with_print(t(3), quote(71_400, 71_600, 500, 100), tick(71_400, 50)),
        ]),
    );
    assert_eq!(fill_rows(&grown), vec![(t(3), 20, 71_400, 21_420_000)]);

    // 100 ahead; one point prints 40 and shows 30. The print goes first
    // (100 -> 60, nothing for the order), then the size caps the queue at 30,
    // so the next 40 leaves 10. Reading the size first would have filled 10
    // at t(2) and 40 at t(3) off the same depletion.
    let ordered = evaluate(
        &model,
        &intent,
        &path(vec![
            regular(t(1), quote(71_400, 71_600, 100, 100)),
            regular_with_print(t(2), quote(71_400, 71_600, 30, 100), tick(71_400, 40)),
            regular_with_print(t(3), quote(71_400, 71_600, 30, 100), tick(71_400, 40)),
        ]),
    );
    assert_eq!(fill_rows(&ordered), vec![(t(3), 10, 71_400, 10_710_000)]);

    // 30 ahead, then a point with no usable quote: nothing there re-reads the
    // queue, and a tick at the limit still works it off — 50 printed leave 20,
    // on the print alone. 20 x 71,400 = 1,428,000; x 0.00015 = 214.20 KRW.
    let unquoted = evaluate(
        &model,
        &intent,
        &path(vec![
            regular(t(1), quote(71_400, 71_600, 30, 100)),
            quoteless(t(2), Some(tick(71_400, 50))),
        ]),
    );
    assert_eq!(fill_rows(&unquoted), vec![(t(2), 20, 71_400, 21_420_000)]);
    assert_eq!(unquoted.precision(), PrecisionTier::TradeOnly);
    assert_eq!(
        unquoted.notes(),
        [
            Reason::PrecisionTradeOnly,
            Reason::PriceMovedAway,
            Reason::LimitWithoutQuote,
            Reason::QueueAheadConsumed,
            Reason::PathEndsBeforeDeadline
        ]
    );
}

/// A limit that crosses for part of its size is in the book from that point:
/// its remainder rests at the limit, better than the 71,400 bid, with nobody
/// ahead, so a print at the limit on the very next point is its own.
#[test]
fn a_limit_that_crosses_in_part_rests_its_remainder_from_that_point() {
    let outcome = evaluate(
        &RealisticFillModel::new(),
        &limit_buy(300, 71_600, TimeInForce::Day),
        &path(vec![
            regular(t(1), quote(71_400, 71_600, 500, 100)),
            regular_with_print(t(2), quote(71_400, 71_700, 500, 100), tick(71_600, 50)),
        ]),
    );

    // 100 taken at the offer, then 50 of the print at the limit.
    // 100 x 71,600 = 7,160,000 and 50 x 71,600 = 3,580,000; x 0.00015 each.
    assert_eq!(
        fill_rows(&outcome),
        vec![
            (t(1), 100, 71_600, 107_400_000),
            (t(2), 50, 71_600, 53_700_000),
        ]
    );
    assert_eq!(outcome.remainder(), Remainder::Open);
    assert_eq!(
        outcome.notes(),
        [
            Reason::LimitCrossedSpread,
            Reason::QueueAheadConsumed,
            Reason::PathEndsBeforeDeadline
        ]
    );
}

/// A limit that meets no usable quote — a replay of bars alone, or a book that
/// is not `HEALTHY` — cannot be judged marketable and is never refused: it
/// rests with its queue unobservable, a print at the limit fills nothing, and
/// a print through it fills it at that print's tier.
#[test]
fn a_limit_without_a_usable_quote_rests_and_fills_only_through() {
    let intent = limit_buy(100, 71_500, TimeInForce::Day);
    let model = RealisticFillModel::new();

    // Bars only: a bar at the limit fills nothing; a bar below it is a trade
    // through it — the whole order at 71,500, on bar evidence.
    let bars = path(vec![
        quoteless(t(1), Some(bar(71_600, 1_000))),
        quoteless(t(2), Some(bar(71_500, 1_000))),
        quoteless(t(3), Some(bar(71_400, 1_000))),
    ]);
    let filled = evaluate(&model, &intent, &bars);
    assert_eq!(fill_rows(&filled), vec![(t(3), 100, 71_500, 107_250_000)]);
    assert_eq!(filled.precision(), PrecisionTier::BarOnly);
    assert_eq!(
        filled.notes(),
        [
            Reason::PrecisionBarOnly,
            Reason::LimitWithoutQuote,
            Reason::PriceMovedAway,
            Reason::BarPrintAtLimit,
            Reason::LimitTradedThrough
        ]
    );
    let at_limit = evaluate(
        &model,
        &intent,
        &path(vec![
            quoteless(t(1), Some(bar(71_600, 1_000))),
            quoteless(t(2), Some(bar(71_500, 1_000))),
        ]),
    );
    assert_eq!(at_limit.filled(), shares(0));
    assert_eq!(at_limit.remainder(), Remainder::Open);

    // Ticks and no book: at the limit the queue was never shown; through it
    // the fill stands at trade precision. 60 x 71,500 = 4,290,000.
    let ticks = evaluate(
        &model,
        &intent,
        &path(vec![
            quoteless(t(1), None),
            quoteless(t(2), Some(tick(71_500, 1_000))),
            quoteless(t(3), Some(tick(71_400, 60))),
        ]),
    );
    assert_eq!(fill_rows(&ticks), vec![(t(3), 60, 71_500, 64_350_000)]);
    assert_eq!(ticks.precision(), PrecisionTier::TradeOnly);
    assert!(ticks.notes().contains(&Reason::QueueUnobservable));

    // A STALE book whose offer would make a 71,600 limit marketable is not
    // read: no cross, and the next print through the limit fills it at the
    // limit, on the print alone. 100 x 71,600 = 7,160,000.
    let stale = evaluate(
        &model,
        &limit_buy(100, 71_600, TimeInForce::Day),
        &path(vec![
            book_point(
                t(1),
                graded_quote(71_400, 71_600, 500, Quality::Stale),
                None,
            ),
            book_point(
                t(2),
                graded_quote(71_400, 71_600, 500, Quality::Stale),
                Some(tick(71_500, 1_000)),
            ),
        ]),
    );
    assert_eq!(fill_rows(&stale), vec![(t(2), 100, 71_600, 107_400_000)]);
    assert_eq!(stale.precision(), PrecisionTier::TradeOnly);
    assert_eq!(
        stale.notes(),
        [
            Reason::LimitWithoutQuote,
            Reason::PriceMovedAway,
            Reason::LimitTradedThrough,
            Reason::PrecisionTradeOnly
        ]
    );

    for model in arms() {
        assert!(
            model.evaluate(&intent, &bars, &ctx()).is_ok(),
            "arm {} must not refuse a quote-less limit",
            model.arm()
        );
    }
}

/// A bar close is not a print the queue can be worked against: at the limit it
/// fills nothing where a tick of the same size fills in full. Through the
/// limit it is still a trade that happened, so it fills — and the outcome says
/// it rests on a bar.
#[test]
fn a_bar_close_at_the_limit_is_not_counted_and_one_through_it_is_bar_grade() {
    let join = quote(71_400, 71_600, 500, 500);
    // Improves on the bid: nothing ahead, so only the print's origin decides.
    let intent = limit_buy(100, 71_500, TimeInForce::Day);
    let model = RealisticFillModel::new();

    let at_bar = evaluate(&model, &intent, &resting_tape(join, &[bar(71_500, 1_000)]));
    assert_eq!(at_bar.filled(), shares(0));
    assert_eq!(
        at_bar.notes(),
        [
            Reason::PriceMovedAway,
            Reason::BarPrintAtLimit,
            Reason::PathEndsBeforeDeadline
        ]
    );

    let at_tick = evaluate(&model, &intent, &resting_tape(join, &[tick(71_500, 1_000)]));
    assert_eq!(fill_rows(&at_tick), vec![(t(2), 100, 71_500, 107_250_000)]);
    assert_eq!(at_tick.precision(), PrecisionTier::Quote);

    let through_bar = evaluate(&model, &intent, &resting_tape(join, &[bar(71_400, 1_000)]));
    assert_eq!(
        fill_rows(&through_bar),
        vec![(t(2), 100, 71_500, 107_250_000)]
    );
    assert_eq!(through_bar.precision(), PrecisionTier::BarOnly);
    assert_eq!(
        through_bar.notes(),
        [
            Reason::PriceMovedAway,
            Reason::LimitTradedThrough,
            Reason::PrecisionBarOnly
        ]
    );
}

/// The sell side, mirrored: the queue is the displayed offer, a print *above*
/// a sell limit is through it, and a sell below the offer improves on it.
/// A sell pays commission and tax: `notional x 215` at scale 5.
#[test]
fn a_resting_sell_mirrors_the_buy() {
    let join = quote(71_400, 71_600, 100, 100);
    let model = RealisticFillModel::new();

    // At the offer, 100 ahead: 160 - 100 = 60. 60 x 71,600 = 4,296,000.
    let queued = evaluate(
        &model,
        &limit_sell(100, 71_600, TimeInForce::Day),
        &resting_tape(join, &[tick(71_600, 160)]),
    );
    assert_eq!(fill_rows(&queued), vec![(t(2), 60, 71_600, 923_640_000)]);

    // Through: 100 printed at 71,700 fills the whole order at 71,600.
    let through = evaluate(
        &model,
        &limit_sell(100, 71_600, TimeInForce::Day),
        &resting_tape(join, &[tick(71_700, 100)]),
    );
    assert_eq!(
        fill_rows(&through),
        vec![(t(2), 100, 71_600, 1_539_400_000)]
    );

    // Improves on the offer: nothing ahead. 40 x 71,500 = 2,860,000.
    let improved = evaluate(
        &model,
        &limit_sell(100, 71_500, TimeInForce::Day),
        &resting_tape(join, &[tick(71_500, 40)]),
    );
    assert_eq!(fill_rows(&improved), vec![(t(2), 40, 71_500, 614_900_000)]);

    // Deeper than the offer: the size ahead was never shown.
    let deeper = evaluate(
        &model,
        &limit_sell(100, 71_700, TimeInForce::Day),
        &resting_tape(join, &[tick(71_700, 1_000)]),
    );
    assert_eq!(deeper.filled(), shares(0));
    assert!(deeper.notes().contains(&Reason::QueueUnobservable));
}

/// The queue ahead is worked off across prints, and the order fills behind it:
/// 100 ahead; 60 leaves 40; 70 clears it and leaves 30 for the order; then 50,
/// then the last 20 of a 50.
#[test]
fn the_queue_ahead_is_worked_off_across_prints() {
    let outcome = evaluate(
        &RealisticFillModel::new(),
        &limit_buy(100, 71_400, TimeInForce::Day),
        &resting_tape(
            quote(71_400, 71_600, 100, 100),
            &[
                tick(71_400, 60),
                tick(71_400, 70),
                tick(71_400, 50),
                tick(71_400, 50),
            ],
        ),
    );

    assert_eq!(
        fill_rows(&outcome),
        vec![
            (t(3), 30, 71_400, 32_130_000),
            (t(4), 50, 71_400, 53_550_000),
            (t(5), 20, 71_400, 21_420_000),
        ]
    );
    assert_eq!(outcome.remainder(), Remainder::Filled);
    assert_eq!(
        outcome.notes(),
        [Reason::PriceMovedAway, Reason::QueueAheadConsumed]
    );
}

/// The point a limit joins at cannot say whether its print came before the
/// order arrived, so the tie goes against the order — at the limit or through
/// it. One point later the same print is evidence.
#[test]
fn a_print_on_the_point_a_limit_joins_at_is_not_counted() {
    let join = quote(71_400, 71_600, 500, 500);
    let intent = limit_buy(100, 71_500, TimeInForce::Day);

    for print in [tick(71_500, 400), tick(71_300, 400)] {
        let outcome = evaluate(
            &RealisticFillModel::new(),
            &intent,
            &path(vec![regular_with_print(t(1), join, print)]),
        );
        assert_eq!(outcome.filled(), shares(0), "print at {:?}", print.price());
        assert_eq!(outcome.remainder(), Remainder::Open);
        assert_eq!(
            outcome.notes(),
            [
                Reason::PrintAtArrivalIgnored,
                Reason::PathEndsBeforeDeadline
            ]
        );
    }

    let later = evaluate(
        &RealisticFillModel::new(),
        &intent,
        &resting_tape(join, &[tick(71_500, 400)]),
    );
    assert_eq!(fill_rows(&later), vec![(t(2), 100, 71_500, 107_250_000)]);
}

/// `IMP-80` §7: IOC and FOK take what is immediately executable. A limit that
/// cannot cross is not; the print beside it on the same point is not liquidity
/// it met.
#[test]
fn a_limit_ioc_or_fok_that_cannot_cross_fills_nothing() {
    let tape = path(vec![regular_with_print(
        t(1),
        quote(71_400, 71_600, 500, 500),
        tick(71_500, 400),
    )]);
    for (tif, cause) in [
        (TimeInForce::Ioc, CancelCause::Ioc),
        (TimeInForce::Fok, CancelCause::Fok),
    ] {
        let outcome = evaluate(
            &RealisticFillModel::new(),
            &limit_buy(100, 71_500, tif),
            &tape,
        );
        assert!(outcome.fills().is_empty(), "{cause}");
        assert_eq!(outcome.remainder(), Remainder::Cancelled(cause));
    }
}

/// The stressed arm divides what reaches the order and never the queue ahead,
/// so on every resting tape it takes no more than the realistic arm, at the
/// same limit price.
#[test]
fn the_stressed_arm_never_takes_more_from_a_print_than_the_realistic_arm() {
    let join = quote(71_400, 71_600, 100, 100);
    let cases = [
        // At the limit, 100 ahead: 60 vs 30.
        (
            limit_buy(100, 71_400, TimeInForce::Day),
            vec![tick(71_400, 160)],
            vec![(t(2), 60, 71_400, 64_260_000)],
            vec![(t(2), 30, 71_400, 32_130_000)],
        ),
        // Through: 100 vs 50.
        (
            limit_buy(100, 71_400, TimeInForce::Day),
            vec![tick(71_300, 100)],
            vec![(t(2), 100, 71_400, 107_100_000)],
            vec![(t(2), 50, 71_400, 53_550_000)],
        ),
        // Nothing ahead, two prints: 40 + 40 vs 20 + 20.
        (
            limit_buy(100, 71_500, TimeInForce::Day),
            vec![tick(71_500, 40), tick(71_500, 40)],
            vec![
                (t(2), 40, 71_500, 42_900_000),
                (t(3), 40, 71_500, 42_900_000),
            ],
            vec![
                (t(2), 20, 71_500, 21_450_000),
                (t(3), 20, 71_500, 21_450_000),
            ],
        ),
        // The sell at the offer: 60 vs 30.
        (
            limit_sell(100, 71_600, TimeInForce::Day),
            vec![tick(71_600, 160)],
            vec![(t(2), 60, 71_600, 923_640_000)],
            vec![(t(2), 30, 71_600, 461_820_000)],
        ),
    ];
    for (intent, prints, realistic_rows, stressed_rows) in cases {
        let tape = resting_tape(join, &prints);
        let realistic = evaluate(&RealisticFillModel::new(), &intent, &tape);
        let stressed = evaluate(&StressedFillModel::new(stress()), &intent, &tape);

        assert_eq!(fill_rows(&realistic), realistic_rows);
        assert_eq!(fill_rows(&stressed), stressed_rows);
        assert!(
            stressed.filled().raw() <= realistic.filled().raw(),
            "stressed {} > realistic {}",
            stressed.filled().raw(),
            realistic.filled().raw()
        );
        assert!(stressed.notes().contains(&Reason::AdverseSelectionAssumed));
    }
}

// ───────────────────────────────────── MARKET without a usable quote

/// A protective market sell that preflight passed with the quote feed down:
/// it executes against the next print, at the print price less the impact
/// term, and never refuses for want of a book.
#[test]
fn a_market_sell_without_a_quote_takes_the_next_print() {
    let tape = path(vec![
        quoteless(t(1), None),
        quoteless(t(2), Some(tick(71_500, 1_000))),
    ]);
    let intent = market_sell(100, TimeInForce::Day);

    // 71,500 - ceil(71,500 x 200 / 1e6) = 71,485 -> down to 71,400.
    // 100 x 71,400 = 7,140,000; x 215 = 1,535,100,000.
    let realistic = evaluate(&RealisticFillModel::new(), &intent, &tape);
    assert_eq!(
        fill_rows(&realistic),
        vec![(t(2), 100, 71_400, 1_535_100_000)]
    );
    assert_eq!(realistic.remainder(), Remainder::Filled);
    assert_eq!(realistic.precision(), PrecisionTier::TradeOnly);
    assert_eq!(
        realistic.notes(),
        [
            Reason::PrecisionTradeOnly,
            Reason::MarketWithoutQuote,
            Reason::MarketImpactApplied
        ]
    );

    let ideal = evaluate(&IdealFillModel::new(), &intent, &tape);
    assert_eq!(fill_rows(&ideal), vec![(t(2), 100, 71_500, 1_537_250_000)]);
    assert_eq!(
        ideal.notes(),
        [Reason::PrecisionTradeOnly, Reason::MarketWithoutQuote]
    );

    // No spread to widen; the print's 1,000 halves to 500, still enough.
    let stressed = evaluate(&StressedFillModel::new(stress()), &intent, &tape);
    assert_eq!(
        fill_rows(&stressed),
        vec![(t(2), 100, 71_400, 1_535_100_000)]
    );
    assert_eq!(
        stressed.notes(),
        [
            Reason::PrecisionTradeOnly,
            Reason::MarketWithoutQuote,
            Reason::LiquidityReduced,
            Reason::MarketImpactApplied
        ]
    );
}

/// No print after the order, no fill: the order stays open, and once the tape
/// covers the session end it dies there. Nothing is priced off thin air.
#[test]
fn a_market_order_with_no_print_after_it_stays_unfilled() {
    let tape = path(vec![quoteless(t(1), None), quoteless(t(2), None)]);
    let intent = market_sell(100, TimeInForce::Day);

    for model in arms() {
        let outcome = evaluate(model.as_ref(), &intent, &tape);
        assert!(outcome.fills().is_empty(), "arm {}", model.arm());
        assert_eq!(outcome.remainder(), Remainder::Open, "arm {}", model.arm());
        // No priced point at all: the most conservative label.
        assert_eq!(outcome.precision(), PrecisionTier::BarOnly);
        assert!(outcome.notes().contains(&Reason::MarketWithoutQuote));
    }
    let realistic = evaluate(&RealisticFillModel::new(), &intent, &tape);
    assert_eq!(
        realistic.notes(),
        [
            Reason::PrecisionBarOnly,
            Reason::MarketWithoutQuote,
            Reason::PathEndsBeforeDeadline
        ]
    );

    let at_session_end = RealisticFillModel::new()
        .evaluate(&intent, &tape, &ctx_with(t(2), None))
        .expect("outcome");
    assert_conserved(&at_session_end, 100);
    assert_eq!(
        at_session_end.remainder(),
        Remainder::Cancelled(CancelCause::SessionEnd)
    );
}

/// A quote that is not `HEALTHY` is not a price: the MARKET order takes the
/// print instead, and the outcome drops to print precision. A `HEALTHY` quote
/// on the same point keeps the book rule exactly as before.
#[test]
fn a_market_order_prices_off_the_print_when_the_quote_is_not_healthy() {
    let intent = market_buy(100, TimeInForce::Day);
    for quality in Quality::ALL {
        let tape = path(vec![book_point(
            t(1),
            graded_quote(71_400, 71_600, 500, quality),
            Some(tick(71_500, 1_000)),
        )]);
        let realistic = evaluate(&RealisticFillModel::new(), &intent, &tape);
        let ideal = evaluate(&IdealFillModel::new(), &intent, &tape);

        if quality == Quality::Healthy {
            // The offer plus impact, and the mid.
            assert_eq!(
                fill_rows(&realistic),
                vec![(t(1), 100, 71_700, 107_550_000)]
            );
            assert_eq!(realistic.precision(), PrecisionTier::Quote);
            assert_eq!(realistic.notes(), [Reason::MarketImpactApplied]);
            assert_eq!(fill_rows(&ideal), vec![(t(1), 100, 71_500, 107_250_000)]);
            assert_eq!(ideal.precision(), PrecisionTier::Quote);
        } else {
            // 71,500 + ceil(71,500 x 200 / 1e6) = 71,515 -> up to 71,600.
            assert_eq!(
                fill_rows(&realistic),
                vec![(t(1), 100, 71_600, 107_400_000)],
                "{quality}"
            );
            assert_eq!(realistic.precision(), PrecisionTier::TradeOnly, "{quality}");
            assert_eq!(
                realistic.notes(),
                [
                    Reason::MarketWithoutQuote,
                    Reason::PrecisionTradeOnly,
                    Reason::MarketImpactApplied
                ],
                "{quality}"
            );
            assert_eq!(
                fill_rows(&ideal),
                vec![(t(1), 100, 71_500, 107_250_000)],
                "{quality}"
            );
            assert_eq!(ideal.precision(), PrecisionTier::TradeOnly, "{quality}");
        }
    }
}

/// Each point's print is one slice: the remainder carries to the next print
/// and pays impact on its own size, and the carry budget still stops the walk.
/// IOC takes the first print's size and no more; FOK takes nothing short.
#[test]
fn a_quote_less_market_order_carries_across_prints_within_the_budget() {
    let tape = path(vec![
        quoteless(t(1), Some(tick(71_500, 100))),
        quoteless(t(2), Some(tick(71_600, 100))),
        quoteless(t(3), Some(tick(71_700, 100))),
    ]);
    let outcome = evaluate(
        &RealisticFillModel::new(),
        &market_buy(300, TimeInForce::Day),
        &tape,
    );
    // 300 -> 274 ppm on 71,500 = +20 -> 71,520 -> 71,600
    // 200 -> 242 ppm on 71,600 = +18 -> 71,618 -> 71,700
    // 100 -> 200 ppm on 71,700 = +15 -> 71,715 -> 71,800
    assert_eq!(
        fill_rows(&outcome),
        vec![
            (t(1), 100, 71_600, 107_400_000),
            (t(2), 100, 71_700, 107_550_000),
            (t(3), 100, 71_800, 107_700_000),
        ]
    );
    assert_eq!(outcome.remainder(), Remainder::Filled);

    let long = path(
        (1..=6)
            .map(|n| quoteless(t(n), Some(tick(71_500, 100))))
            .collect(),
    );
    let outcome = evaluate(
        &RealisticFillModel::new(),
        &market_buy(600, TimeInForce::Day),
        &long,
    );
    assert_eq!(outcome.fills().len(), MAX_CARRY_POINTS);
    assert_eq!(
        outcome.remainder(),
        Remainder::Cancelled(CancelCause::CarryExhausted)
    );

    let short_print = path(vec![
        quoteless(t(1), Some(tick(71_500, 60))),
        quoteless(t(2), Some(tick(71_500, 1_000))),
    ]);
    // 100 -> 200 ppm -> 71,515 -> 71,600; only the 60 printed.
    let ioc = evaluate(
        &RealisticFillModel::new(),
        &market_buy(100, TimeInForce::Ioc),
        &short_print,
    );
    assert_eq!(fill_rows(&ioc), vec![(t(1), 60, 71_600, 64_440_000)]);
    assert_eq!(ioc.remainder(), Remainder::Cancelled(CancelCause::Ioc));
    let fok = evaluate(
        &RealisticFillModel::new(),
        &market_buy(100, TimeInForce::Fok),
        &short_print,
    );
    assert!(fok.fills().is_empty());
    assert_eq!(fok.remainder(), Remainder::Cancelled(CancelCause::Fok));
}

/// Without a quote the arms still order by cost: the ideal print, the print
/// plus impact, and the stressed arm — which has no spread to widen — at the
/// realistic price, never better.
#[test]
fn the_three_arms_stay_cost_ordered_without_a_quote() {
    let tape = path(vec![quoteless(t(1), Some(tick(71_500, 1_000)))]);
    for intent in [
        market_buy(100, TimeInForce::Day),
        market_sell(100, TimeInForce::Day),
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
        let ordered = match intent.side() {
            Side::Buy => notionals[0] <= notionals[1] && notionals[1] <= notionals[2],
            Side::Sell => notionals[0] >= notionals[1] && notionals[1] >= notionals[2],
        };
        assert!(
            ordered,
            "{:?}: ideal {} / realistic {} / stressed {}",
            intent.side(),
            notionals[0],
            notionals[1],
            notionals[2]
        );
    }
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

/// No auction price, no auction fill, and no falling back to the book beside
/// it — but no lost order either. The point fills nothing and says why; the
/// order stays live and fills at the next continuous point, or, when the tape
/// covers the session end (a closing call with no price on the tape), is
/// cancelled there like any `DAY` remainder. Every arm alike.
#[test]
fn an_auction_without_a_price_fills_nothing_and_keeps_the_order_live() {
    let unpriced = |at_ns: i64, session: SessionPhase| {
        MarketPoint::new(
            at_ns,
            Some(quote(71_400, 71_600, 500, 500)),
            None,
            session,
            None,
            Some(shares(VOLUME_HINT)),
            Some(ppm(VOLATILITY_PPM)),
        )
        .expect("point")
    };
    let intent = market_buy(100, TimeInForce::Day);

    // The opening call has no price; the order fills at the first regular
    // point, each arm at its own price.
    let then_regular = path(vec![
        unpriced(t(1), SessionPhase::OpeningAuction),
        regular(t(2), quote(71_400, 71_600, 500, 500)),
    ]);
    let expected = [
        (Arm::Ideal, 71_500, 107_250_000),
        (Arm::Realistic, 71_700, 107_550_000),
        (Arm::Stressed, 71_800, 107_700_000),
    ];
    for (model, (arm, price, fee)) in arms().into_iter().zip(expected) {
        let outcome = evaluate(model.as_ref(), &intent, &then_regular);
        assert_eq!(outcome.arm(), arm);
        assert_eq!(
            fill_rows(&outcome),
            vec![(t(2), 100, price, fee)],
            "arm {arm}"
        );
        assert_eq!(
            outcome.notes().first(),
            Some(&Reason::AuctionUnobserved),
            "arm {arm}"
        );
    }

    // The closing call has no price and the tape covers the session end: the
    // remainder dies there, and no arm invents the match.
    let closing = path(vec![
        unpriced(t(1), SessionPhase::ClosingAuction),
        bare(t(2), SessionPhase::Closed),
    ]);
    for model in arms() {
        let outcome = model
            .evaluate(&intent, &closing, &ctx_with(t(2), None))
            .expect("outcome");
        assert_conserved(&outcome, 100);
        assert!(outcome.fills().is_empty(), "arm {}", model.arm());
        assert_eq!(
            outcome.remainder(),
            Remainder::Cancelled(CancelCause::SessionEnd),
            "arm {}",
            model.arm()
        );
        assert_eq!(
            outcome.notes(),
            [Reason::AuctionUnobserved, Reason::ClosedSessionIgnored],
            "arm {}",
            model.arm()
        );
    }
}

/// With a price, the auction fills at that one price and says that the size was
/// an assumption — in every arm.
#[test]
fn an_auction_fills_at_the_auction_price_and_flags_the_unknown_size() {
    let tape = path(vec![auction(
        t(1),
        SessionPhase::OpeningAuction,
        Some(71_000),
    )]);
    let intent = market_buy(100, TimeInForce::Day);

    for model in arms() {
        let outcome = evaluate(model.as_ref(), &intent, &tape);
        assert_eq!(
            fill_rows(&outcome),
            vec![(t(1), 100, 71_000, 106_500_000)],
            "arm {}",
            model.arm()
        );
        assert_eq!(outcome.precision(), PrecisionTier::TradeOnly);
        assert_eq!(
            outcome.notes(),
            [
                Reason::PrecisionTradeOnly,
                Reason::AuctionFill,
                Reason::AuctionSizeUnknown
            ],
            "arm {}",
            model.arm()
        );
    }
}

/// Halt and price lock suppress matching; the order survives and fills at the
/// first regular point after the suspension. A VI is not a suspension: it is
/// a single-price call ([`a_vi_call_fills_nothing_continuously_and_matches_once_at_its_first_print`]).
#[test]
fn nothing_fills_during_a_suspension_and_the_order_resumes_after_it() {
    assert!(
        !SessionPhase::Vi.is_suspended(),
        "a VI is a call, not a halt"
    );
    assert!(SessionPhase::Vi.is_vi_call());
    for suspended in [SessionPhase::Halt, SessionPhase::PriceLock] {
        assert!(
            suspended.is_suspended(),
            "{suspended} must suspend matching"
        );
        assert!(!suspended.is_vi_call());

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

// ───────────────────────────────────────────────── a KRX VI call

/// A point the VI source called a single-price call, with the hints, and a
/// book and a print when given.
fn vi_point(
    at_ns: i64,
    quote_snapshot: Option<QuoteSnapshot>,
    trade: Option<Trade>,
) -> MarketPoint {
    MarketPoint::new(
        at_ns,
        quote_snapshot,
        trade,
        SessionPhase::Vi,
        None,
        Some(shares(VOLUME_HINT)),
        Some(ppm(VOLATILITY_PPM)),
    )
    .expect("point")
}

/// A call from `t(1)`: a marketable book at `t(1)` and none at `t(2)`, then
/// the first print — a bar at 72,000, the call's stand-in single price — at
/// `t(3)` while the poll still calls a call, another print at `t(4)` still
/// called a call, and the continuous book at `t(5)`, 71,800 / 71,900.
fn vi_call_tape() -> MarketPath {
    path(vec![
        vi_point(t(1), Some(quote(71_400, 71_600, 500, 500)), None),
        vi_point(t(2), None, None),
        vi_point(
            t(3),
            Some(quote(71_900, 72_100, 500, 500)),
            Some(bar(72_000, 40)),
        ),
        vi_point(
            t(4),
            Some(quote(71_700, 71_900, 500, 500)),
            Some(bar(71_800, 40)),
        ),
        regular(t(5), quote(71_800, 71_900, 500, 500)),
    ])
}

/// A KRX VI call matches nothing continuously — not the marketable book at
/// `t(1)`, not the print at `t(4)` the poll still called a call — and the
/// order meets the call's match once, at the first print at or after the call
/// began (`t(3)`, 72,000, `[U]` stand-in): every arm fills the whole MARKET
/// order there, the realistic and stressed arms at the print plus the impact
/// of 100 shares (`72,000 + ceil(72,000 x 200 / 1e6) = 72,015`, up to the grid:
/// 72,100), the ideal arm at the print; a LIMIT at 72,000 fills there at
/// 72,000 in every arm; the fill rests on the bar's precision.
#[test]
fn a_vi_call_fills_nothing_continuously_and_matches_once_at_its_first_print() {
    let tape = vi_call_tape();
    for model in arms() {
        let arm = model.arm();
        let outcome = evaluate(model.as_ref(), &market_buy(100, TimeInForce::Day), &tape);
        let (price, fee, notes) = match arm {
            Arm::Ideal => (
                72_000,
                108_000_000,
                vec![
                    Reason::ViSinglePriceCall,
                    Reason::ViUncrossApproximated,
                    Reason::PrecisionBarOnly,
                    Reason::AuctionSizeUnknown,
                ],
            ),
            Arm::Realistic | Arm::Stressed => (
                72_100,
                108_150_000,
                vec![
                    Reason::ViSinglePriceCall,
                    Reason::ViUncrossApproximated,
                    Reason::MarketImpactApplied,
                    Reason::PrecisionBarOnly,
                    Reason::AuctionSizeUnknown,
                ],
            ),
        };
        assert_eq!(fill_rows(&outcome), vec![(t(3), 100, price, fee)], "{arm}");
        assert_eq!(outcome.notes(), notes.as_slice(), "{arm}");
        assert_eq!(outcome.precision(), PrecisionTier::BarOnly, "{arm}");
        assert_eq!(outcome.remainder(), Remainder::Filled, "{arm}");

        let limit = evaluate(
            model.as_ref(),
            &limit_buy(100, 72_000, TimeInForce::Day),
            &tape,
        );
        assert_eq!(
            fill_rows(&limit),
            vec![(t(3), 100, 72_000, 108_000_000)],
            "{arm}: a limit the single price satisfies fills there, whole"
        );
        assert_eq!(limit.precision(), PrecisionTier::BarOnly, "{arm}");
    }
}

/// A LIMIT the call's single price does not satisfy does not fill in the
/// call, nor on a later print the poll still called a call; it goes on to the
/// continuous book at `t(5)`, where the realistic and ideal arms cross the
/// 71,900 offer and the stressed arm's doubled spread keeps it resting.
#[test]
fn a_limit_the_vi_price_misses_waits_out_the_call_for_the_continuous_book() {
    let tape = vi_call_tape();
    let intent = limit_buy(100, 71_900, TimeInForce::Day);
    for model in arms() {
        let arm = model.arm();
        let outcome = evaluate(model.as_ref(), &intent, &tape);
        assert!(
            outcome.fills().iter().all(|fill| fill.at_ns() == t(5)),
            "{arm}: nothing fills inside the call: {:?}",
            fill_rows(&outcome)
        );
        assert_eq!(
            &outcome.notes()[..2],
            [Reason::ViSinglePriceCall, Reason::ViUncrossApproximated],
            "{arm}"
        );
        match arm {
            Arm::Ideal | Arm::Realistic => {
                assert_eq!(
                    fill_rows(&outcome),
                    vec![(t(5), 100, 71_900, 107_850_000)],
                    "{arm}"
                );
                assert_eq!(outcome.precision(), PrecisionTier::Quote, "{arm}");
            }
            Arm::Stressed => assert_eq!(outcome.remainder(), Remainder::Open),
        }
    }
}

/// A protective MARKET SELL sent inside a call — a stop-loss — is no
/// exception: a healthy book in the call does not fill it, and it fills whole
/// at the call's stand-in print, 69,000 less the impact of 100 shares
/// (`69,000 − ceil(69,000 x 200 / 1e6) = 68,986`, down to the grid: 68,900), at
/// `t(3)` and not before.
#[test]
fn a_stop_loss_sent_inside_a_vi_call_fills_at_the_calls_match_and_not_before() {
    let tape = path(vec![
        vi_point(t(1), None, None),
        vi_point(t(2), Some(quote(69_400, 69_600, 500, 500)), None),
        vi_point(t(3), None, Some(bar(69_000, 40))),
        regular(t(4), quote(68_800, 69_000, 500, 500)),
    ]);
    let intent = market_sell(100, TimeInForce::Day);
    for model in arms() {
        let arm = model.arm();
        let outcome = evaluate(model.as_ref(), &intent, &tape);
        let price = match arm {
            Arm::Ideal => 69_000,
            Arm::Realistic | Arm::Stressed => 68_900,
        };
        assert_eq!(
            fill_rows(&outcome),
            vec![(t(3), 100, price, price * 100 * 215)],
            "{arm}"
        );
    }
}

/// The poll may call the book continuous before any print showed the call's
/// match: that point fills nothing — its book is not the single price — and
/// the first print, on a continuous point, is the match: the whole order at
/// the print plus impact (`71,500 + 15`, up to 71,600), on the tick's
/// precision, though the print showed only 10 shares.
#[test]
fn a_call_that_ends_before_its_match_printed_waits_for_the_first_print() {
    let tape = path(vec![
        vi_point(t(1), None, None),
        regular(t(2), quote(71_400, 71_600, 500, 500)),
        regular_with_print(t(3), quote(71_400, 71_600, 500, 500), tick(71_500, 10)),
    ]);
    let outcome = evaluate(
        &RealisticFillModel::new(),
        &market_buy(100, TimeInForce::Day),
        &tape,
    );
    assert_eq!(fill_rows(&outcome), vec![(t(3), 100, 71_600, 107_400_000)]);
    assert_eq!(
        outcome.notes(),
        [
            Reason::ViSinglePriceCall,
            Reason::ViUncrossUnobserved,
            Reason::ViUncrossApproximated,
            Reason::MarketImpactApplied,
            Reason::PrecisionTradeOnly,
            Reason::AuctionSizeUnknown,
        ]
    );
    assert_eq!(outcome.precision(), PrecisionTier::TradeOnly);
}

/// An order that arrives after the call's stand-in print — the last point
/// before it was a call point with a print — missed the match: the points
/// the poll still calls a call fill nothing, and it trades on the continuous
/// book at `t(2)` as any order would.
#[test]
fn an_order_that_arrives_after_the_calls_match_waits_for_the_continuous_book() {
    let tape = path(vec![
        vi_point(
            NOW_NS - SEC,
            Some(quote(71_400, 71_600, 500, 500)),
            Some(bar(72_000, 40)),
        ),
        vi_point(
            t(1),
            Some(quote(71_400, 71_600, 500, 500)),
            Some(bar(71_600, 40)),
        ),
        regular(t(2), quote(71_400, 71_600, 500, 500)),
    ]);
    let intent = market_buy(100, TimeInForce::Day);
    let realistic = evaluate(&RealisticFillModel::new(), &intent, &tape);
    assert_eq!(
        fill_rows(&realistic),
        vec![(t(2), 100, 71_700, 107_550_000)]
    );
    assert_eq!(
        realistic.notes(),
        [Reason::ViSinglePriceCall, Reason::MarketImpactApplied]
    );
    let ideal = evaluate(&IdealFillModel::new(), &intent, &tape);
    assert_eq!(fill_rows(&ideal), vec![(t(2), 100, 71_500, 107_250_000)]);
}

/// An IOC meeting a call resolves there, as at any point: nothing matched
/// immediately, so it is cancelled whole.
#[test]
fn an_ioc_meeting_a_vi_call_is_cancelled() {
    let intent = market_buy(100, TimeInForce::Ioc);
    for model in arms() {
        let outcome = evaluate(model.as_ref(), &intent, &vi_call_tape());
        assert!(outcome.fills().is_empty(), "{}", model.arm());
        assert_eq!(
            outcome.remainder(),
            Remainder::Cancelled(CancelCause::Ioc),
            "{}",
            model.arm()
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

/// A quote-less, hint-less tape degrades the label and is refused by no arm.
/// The ideal arm fills a MARKET order at the print; the size-aware arms cannot
/// put the impact term on it and leave the order live; a LIMIT order rests
/// with its queue unobservable, and the print beside its arrival is not
/// counted.
#[test]
fn a_quote_less_hint_less_tape_degrades_precision_and_never_refuses() {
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
    assert_eq!(
        ideal.notes(),
        [Reason::PrecisionTradeOnly, Reason::MarketWithoutQuote]
    );

    let limit = limit_buy(100, 71_500, TimeInForce::Day);
    for model in [
        Box::new(RealisticFillModel::new()) as Box<dyn FillModel>,
        Box::new(StressedFillModel::new(stress())),
    ] {
        let market = evaluate(model.as_ref(), &intent, &tape);
        assert!(market.fills().is_empty(), "arm {}", model.arm());
        assert_eq!(market.remainder(), Remainder::Open);
        assert_eq!(
            market.notes(),
            [
                Reason::PrecisionTradeOnly,
                Reason::MarketWithoutQuote,
                Reason::LiquidityHintMissing,
                Reason::PathEndsBeforeDeadline
            ],
            "arm {}",
            model.arm()
        );

        let resting = evaluate(model.as_ref(), &limit, &tape);
        assert!(resting.fills().is_empty(), "arm {}", model.arm());
        assert_eq!(resting.remainder(), Remainder::Open);
        assert_eq!(
            resting.notes(),
            [
                Reason::PrecisionTradeOnly,
                Reason::LimitWithoutQuote,
                Reason::PrintAtArrivalIgnored,
                Reason::PathEndsBeforeDeadline
            ],
            "arm {}",
            model.arm()
        );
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
    assert_eq!(
        outcome.notes(),
        [Reason::PrecisionBarOnly, Reason::MarketWithoutQuote]
    );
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

/// The same inputs give the same outcome, byte for byte — including a resting
/// limit whose queue state is carried from point to point, and a quote-less
/// MARKET order walking prints.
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
    let resting = resting_tape(
        quote(71_400, 71_600, 100, 100),
        &[tick(71_400, 60), tick(71_400, 160), tick(71_300, 30)],
    );
    let quote_less = path(vec![
        quoteless(t(1), None),
        quoteless(t(2), Some(tick(71_500, 120))),
        quoteless(t(3), Some(tick(71_400, 120))),
    ]);
    let shrinking = path(vec![
        regular(t(1), quote(71_400, 71_600, 100, 100)),
        regular_with_print(t(2), quote(71_400, 71_600, 30, 100), tick(71_400, 40)),
        quoteless(t(3), Some(tick(71_400, 40))),
        regular_with_print(t(4), quote(71_300, 71_500, 500, 500), tick(71_300, 80)),
    ]);

    for (intent, tape) in [
        (market_buy(300, TimeInForce::Day), &tape),
        (limit_buy(100, 71_400, TimeInForce::Day), &resting),
        (market_sell(200, TimeInForce::Day), &quote_less),
        (limit_buy(100, 71_400, TimeInForce::Day), &shrinking),
        (limit_buy(100, 71_500, TimeInForce::Day), &quote_less),
    ] {
        for model in arms() {
            let first = model.evaluate(&intent, tape, &ctx()).expect("first");
            let second = model.evaluate(&intent, tape, &ctx()).expect("second");
            assert_eq!(first, second, "arm {} must be deterministic", model.arm());
        }
    }
}

// ───────────────────────────────────────────────── the constants

/// The impact constants and the rule id are pinned. Changing a constant, or
/// the rule the goldens above describe, is a repricing of every Shadow result,
/// so it fails here first — and a new rule is a new id, never the old one.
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
    assert_eq!(MAX_CARRY_POINTS, 5, "modelling budget, declared prior [U]");
    assert_eq!(PPM, 1_000_000);
    assert_eq!(
        REALISTIC_FILL_RULE_ID, "realistic_fill.v3",
        "risk-averse price-time queue for limits; prints for quote-less MARKET; no refusal for a missing quote or hint"
    );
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

/// A missing liquidity hint is never a zero, and never a reason to lose the
/// order either: the point cannot be priced, fills nothing and says why, and
/// the first point that has the hints prices the order. A tape that never has
/// them leaves it open, then cancelled at the session end once the tape covers
/// it.
#[test]
fn a_market_order_without_impact_hints_waits_for_a_point_that_has_them() {
    let hint_less = |at_ns: i64| {
        MarketPoint::new(
            at_ns,
            Some(quote(71_400, 71_600, 500, 500)),
            None,
            SessionPhase::Regular,
            None,
            None,
            None,
        )
        .expect("point")
    };
    let intent = market_buy(100, TimeInForce::Day);

    let later = path(vec![
        hint_less(t(1)),
        regular(t(2), quote(71_400, 71_600, 500, 500)),
    ]);
    let realistic = evaluate(&RealisticFillModel::new(), &intent, &later);
    assert_eq!(
        fill_rows(&realistic),
        vec![(t(2), 100, 71_700, 107_550_000)]
    );
    assert_eq!(
        realistic.notes(),
        [Reason::LiquidityHintMissing, Reason::MarketImpactApplied]
    );
    let stressed = evaluate(&StressedFillModel::new(stress()), &intent, &later);
    assert_eq!(fill_rows(&stressed), vec![(t(2), 100, 71_800, 107_700_000)]);
    // The ideal arm has no impact term: the first point is a price to it.
    let ideal = evaluate(&IdealFillModel::new(), &intent, &later);
    assert_eq!(fill_rows(&ideal), vec![(t(1), 100, 71_500, 107_250_000)]);

    let never = path(vec![hint_less(t(1)), hint_less(t(2))]);
    let open = evaluate(&RealisticFillModel::new(), &intent, &never);
    assert!(open.fills().is_empty());
    assert_eq!(open.remainder(), Remainder::Open);
    assert_eq!(
        open.notes(),
        [Reason::LiquidityHintMissing, Reason::PathEndsBeforeDeadline]
    );
    let expired = RealisticFillModel::new()
        .evaluate(&intent, &never, &ctx_with(t(2), None))
        .expect("outcome");
    assert_conserved(&expired, 100);
    assert!(expired.fills().is_empty());
    assert_eq!(
        expired.remainder(),
        Remainder::Cancelled(CancelCause::SessionEnd)
    );
    assert!(expired.notes().contains(&Reason::LiquidityHintMissing));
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

// ───────────────────────────────────────────────── 정민님 결정 ⑦ sessions

/// An `AFTER_MARKET` point fills only an order for an extended session, and a
/// `REGULAR` point only a regular one: each skips the other's point and says
/// so (`OTHER_SESSION_IGNORED`).
#[test]
fn an_after_market_point_fills_only_an_extended_session_order() {
    let book = quote(71_400, 71_600, 10_000, 10_000);
    let after = |at_ns| {
        MarketPoint::new(
            at_ns,
            Some(book),
            None,
            SessionPhase::AfterMarket,
            None,
            Some(shares(VOLUME_HINT)),
            Some(ppm(VOLATILITY_PPM)),
        )
        .expect("point")
    };
    let after_market = path(vec![after(t(1)), after(t(2))]);

    let regular_sell = market_sell(100, TimeInForce::Day);
    let outcome = evaluate(&RealisticFillModel::new(), &regular_sell, &after_market);
    assert!(fill_rows(&outcome).is_empty(), "{:?}", fill_rows(&outcome));
    assert!(outcome.notes().contains(&Reason::OtherSessionIgnored));

    let extended = market_sell(100, TimeInForce::Day).for_session(OrderSession::KrxAfterMarket);
    for model in [
        &IdealFillModel::new() as &dyn FillModel,
        &RealisticFillModel::new(),
    ] {
        let outcome = evaluate(model, &extended, &after_market);
        let filled: i64 = fill_rows(&outcome).iter().map(|row| row.1).sum();
        assert_eq!(filled, 100, "{:?}", outcome.arm());
        assert!(!outcome.notes().contains(&Reason::OtherSessionIgnored));
    }

    let outcome = evaluate(&RealisticFillModel::new(), &extended, &deep_book());
    assert!(fill_rows(&outcome).is_empty());
    assert!(outcome.notes().contains(&Reason::OtherSessionIgnored));
}

/// `OPG` (KR opening auction) and `CLS` (US limit on close) are auction-only
/// orders (`plan/impl/STAGE-BOUNDARIES.md` §9-3): no arm simulates one, so the
/// intent is refused — never priced as a `DAY` order would be. Their contract
/// strings round-trip.
#[test]
fn auction_only_time_in_force_is_refused_by_the_fill_model() {
    for tif in [TimeInForce::Opg, TimeInForce::Cls] {
        assert!(tif.is_auction_only());
        let refused = FillIntent::new(Side::Buy, FillKind::Market, shares(1), tif, NOW_NS)
            .expect_err("auction-only");
        assert!(
            matches!(&refused, FillModelError::InvalidField { field, .. } if field == "fill_intent.tif"),
            "{refused:?}"
        );
        let text = serde_json::to_string(&tif).expect("serializes");
        assert_eq!(text, format!("\"{}\"", tif.code()));
        assert_eq!(
            serde_json::from_str::<TimeInForce>(&text).expect("parses"),
            tif
        );
    }
    for tif in [TimeInForce::Day, TimeInForce::Ioc, TimeInForce::Fok] {
        assert!(!tif.is_auction_only());
    }
    assert_eq!(TimeInForce::ALL.len(), 5);
}
