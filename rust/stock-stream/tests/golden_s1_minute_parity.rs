//! Golden: one tick tape, two roll-ups — `tick → M1` and `tick → S1 → M1` —
//! agree bar for bar (`plan/S8.md` §B IN-0055 "같은 tick tape 에서 live 집계 ↔
//! replay resample 동일 finalized bar"; the `S1 → M1` residue of the same
//! section).
//!
//! The live stream aggregates prints into 1-second bars only; every wider bar
//! comes out of those through `stock_data::resample`, which now takes an `S1`
//! source. This file proves that path reaches the same minute a minute
//! aggregator fed the same prints reaches — both handed the same
//! `SessionRules` — and marks exactly where the two may part: a correction the
//! 1-second aggregator has to refuse because its own grace window already
//! closed, while the minute it belongs to is still forming. That case is
//! reported (`LateBeyondGrace`), never silently lost.
//!
//! # The tape (KR, 2026-09-21, KST, regular session)
//!
//! | print | local time | price | size |
//! |---|---|---|---|
//! | P1 | 09:00:05.0 | 70 000 | 10 |
//! | P2 | 09:00:05.5 | 70 200 | 4 |
//! | P3 | 09:00:20.0 | 69 900 | 6 |
//! | P4 | 09:00:59.9 | 70 100 | 8 |
//! | P5 | 09:01:02.0 | 70 300 | 3 |
//! | P6 | 09:01:40.0 | 70 250 | 5 |
//! | P7 | 09:02:10.0 | 70 400 | 2 |
//! | P8 | 09:03:00.0 | 70 350 | 1 |
//!
//! Hand-computed minutes: `[09:00)` = P1..P4 → open 70 000, high 70 200, low
//! 69 900, close 70 100, volume 28; `[09:01)` = P5, P6 → 70 300 / 70 300 /
//! 70 250 / 70 250, volume 8; `[09:02)` = P7 → 70 400 flat, volume 2.

use std::collections::BTreeMap;

use stock_data::bar::Bar;
use stock_data::calendar::session::KR_CONTINUOUS_OPEN;
use stock_data::resample::{
    BarLabel, IntervalClosed, ResampleSpec, SessionContext, SessionPolicy, resample,
};
use stock_domain::arrow_schema::Timeframe;
use stock_domain::instrument::InstrumentId;
use stock_domain::market::MarketId;
use stock_domain::numeric::Fixed;
use stock_provider::aggregate::{
    BarEvent, BarStatus, LiveBar, SessionRules, TickAggregator, Trade,
};
use stock_provider::kis::frame::KRX_PRICE_SCALE;

const NS: i64 = 1_000_000_000;
const MS: i64 = 1_000_000;
const NS_PER_MINUTE: i64 = 60 * NS;
const NS_PER_HOUR: i64 = 3_600 * NS;
/// `2026-09-21 00:00:00 +09:00`.
const SESSION_MIDNIGHT_NS: i64 = 1_789_916_400_000_000_000;
const KST_OFFSET_NS: i64 = 9 * NS_PER_HOUR;
/// Long enough that liveness never manufactures an outage: the NO_TRADE /
/// MISSING axis has its own goldens, and only traded bars are compared here.
const FEED_SLA_NS: i64 = NS_PER_HOUR;
/// The stream's own grace for a late print (`pipeline::DEFAULT_LATE_GRACE_NS`).
const GRACE_NS: i64 = stock_stream::pipeline::DEFAULT_LATE_GRACE_NS;

fn at(hour: i64, minute: i64, second: i64, millis: i64) -> i64 {
    SESSION_MIDNIGHT_NS + hour * NS_PER_HOUR + minute * NS_PER_MINUTE + second * NS + millis * MS
}

fn won(raw: i64) -> Fixed {
    Fixed::new(raw, KRX_PRICE_SCALE).expect("scale 0")
}

fn rules() -> SessionRules {
    SessionRules {
        policy: SessionPolicy::RegularOnly,
        session: SessionContext {
            hours: None,
            market: MarketId::Kr,
            is_trading_day: true,
            early_close: false,
        },
    }
}

fn aggregator(tf: Timeframe) -> TickAggregator {
    TickAggregator::new(tf, GRACE_NS, FEED_SLA_NS, KRX_PRICE_SCALE, rules()).expect("S1/M1")
}

fn trade(price: i64, size: i64, occurred_at_ns: i64) -> Trade {
    Trade::new(
        InstrumentId::new("005930").expect("id"),
        MarketId::Kr,
        won(price),
        won(size),
        occurred_at_ns,
    )
    .expect("positive price and size")
}

/// The documented tape, each print delivered at its own event instant.
fn tape() -> Vec<(Trade, i64)> {
    [
        (70_000, 10, at(9, 0, 5, 0)),
        (70_200, 4, at(9, 0, 5, 500)),
        (69_900, 6, at(9, 0, 20, 0)),
        (70_100, 8, at(9, 0, 59, 900)),
        (70_300, 3, at(9, 1, 2, 0)),
        (70_250, 5, at(9, 1, 40, 0)),
        (70_400, 2, at(9, 2, 10, 0)),
        (70_350, 1, at(9, 3, 0, 0)),
    ]
    .into_iter()
    .map(|(price, size, t)| (trade(price, size, t), t))
    .collect()
}

/// `tape()` with `late` inserted after the print delivered at or before its
/// arrival instant.
fn with_late(late: (Trade, i64)) -> Vec<(Trade, i64)> {
    let mut deliveries = tape();
    let slot = deliveries
        .iter()
        .position(|(_, arrived)| *arrived > late.1)
        .unwrap_or(deliveries.len());
    deliveries.insert(slot, late);
    deliveries
}

/// What one aggregator made of a delivery sequence: the latest revision of
/// every traded bar, by interval start, and every event it emitted.
struct Run {
    bars: BTreeMap<i64, LiveBar>,
    events: Vec<BarEvent>,
}

fn run(tf: Timeframe, deliveries: &[(Trade, i64)], close_at_ns: i64) -> Run {
    let mut live = aggregator(tf);
    let mut events = Vec::new();
    for (print, arrived) in deliveries {
        events.extend(live.push(print, *arrived).expect("push"));
    }
    events.extend(live.close_until(close_at_ns).expect("close"));
    let mut bars = BTreeMap::new();
    for event in &events {
        if let BarEvent::Finalized(bar) | BarEvent::Revised(bar) = event
            && bar.status() == BarStatus::Traded
        {
            bars.insert(bar.interval_start_ns(), (**bar).clone());
        }
    }
    Run { bars, events }
}

/// A traded live bar as the `Bar` the lake stores for it.
fn as_bar(live: &LiveBar) -> Bar {
    Bar::with_turnover(
        live.interval_start_ns(),
        live.open().expect("traded"),
        live.high().expect("traded"),
        live.low().expect("traded"),
        live.close().expect("traded"),
        live.volume().expect("traded").raw(),
        live.turnover().map(|value| value.raw()),
    )
    .expect("a traded bar is a valid Bar")
}

fn s1_to_m1() -> ResampleSpec {
    ResampleSpec {
        source_tf: Timeframe::S1,
        target_tf: Timeframe::M1,
        session_policy: SessionPolicy::RegularOnly,
        session: rules().session,
        session_anchor_offset_ns: i64::from(KR_CONTINUOUS_OPEN.minutes_since_midnight())
            * NS_PER_MINUTE,
        tz_offset_ns: KST_OFFSET_NS,
        interval_closed: IntervalClosed::Left,
        label: BarLabel::Start,
        late_tick_grace_ns: 0,
    }
}

/// The minutes the `S1` path finalizes: the second tape the 1-second
/// aggregator produced, resampled. P8's second closes it, so the tape itself
/// witnesses `[09:02)` final.
fn minutes_via_seconds(seconds: &Run) -> BTreeMap<i64, Bar> {
    let tape: Vec<Bar> = seconds.bars.values().map(as_bar).collect();
    resample(&tape, &s1_to_m1())
        .expect("resamples")
        .into_bars()
        .into_iter()
        .map(|minute| (minute.ts_ns(), minute.bar()))
        .collect()
}

fn direct_minutes(minutes: &Run) -> BTreeMap<i64, Bar> {
    minutes
        .bars
        .iter()
        .filter(|(start, _)| **start < at(9, 3, 0, 0))
        .map(|(start, bar)| (*start, as_bar(bar)))
        .collect()
}

fn late_beyond_grace(events: &[BarEvent]) -> Vec<i64> {
    events
        .iter()
        .filter_map(|event| match event {
            BarEvent::LateBeyondGrace {
                trade_occurred_at_ns,
                ..
            } => Some(*trade_occurred_at_ns),
            _ => None,
        })
        .collect()
}

/// In-order tape: the two roll-ups agree on every finalized minute, and the
/// minutes are the hand-computed ones.
#[test]
fn tick_to_minute_equals_tick_to_second_to_minute() {
    let seconds = run(Timeframe::S1, &tape(), at(9, 3, 1, 0));
    let minutes = run(Timeframe::M1, &tape(), at(9, 4, 0, 0));
    let via_seconds = minutes_via_seconds(&seconds);
    let direct = direct_minutes(&minutes);
    assert_eq!(
        via_seconds.keys().copied().collect::<Vec<_>>(),
        vec![at(9, 0, 0, 0), at(9, 1, 0, 0), at(9, 2, 0, 0)]
    );
    assert_eq!(via_seconds, direct, "same minutes, bar for bar");

    let first = via_seconds[&at(9, 0, 0, 0)];
    assert_eq!(
        (first.open(), first.high(), first.low(), first.close()),
        (won(70_000), won(70_200), won(69_900), won(70_100))
    );
    assert_eq!(first.volume(), 28);
    // Turnover is summed the same way on both paths: Σ price × size.
    let turnover = 70_000 * 10 + 70_200 * 4 + 69_900 * 6 + 70_100 * 8;
    assert_eq!(first.turnover(), Some(turnover));
    let second = via_seconds[&at(9, 1, 0, 0)];
    assert_eq!(
        (
            second.open(),
            second.high(),
            second.low(),
            second.close(),
            second.volume()
        ),
        (won(70_300), won(70_300), won(70_250), won(70_250), 8)
    );
}

/// A late print inside both grace windows: P6's second was finalized when P7
/// arrived (09:02:10.0), and so was the `[09:01)` minute. Delivered 0.5 s
/// later, it revises both, and the corrected minutes still agree.
#[test]
fn a_correction_inside_both_grace_windows_keeps_them_equal() {
    let late = (trade(70_500, 2, at(9, 1, 40, 300)), at(9, 2, 10, 500));
    let deliveries = with_late(late);
    let seconds = run(Timeframe::S1, &deliveries, at(9, 3, 1, 0));
    let minutes = run(Timeframe::M1, &deliveries, at(9, 4, 0, 0));
    assert!(late_beyond_grace(&seconds.events).is_empty());
    assert!(late_beyond_grace(&minutes.events).is_empty());
    // Both aggregators record the correction as a revision of what they had
    // already finalized.
    assert_eq!(seconds.bars[&at(9, 1, 40, 0)].revision(), 1);
    assert_eq!(minutes.bars[&at(9, 1, 0, 0)].revision(), 1);

    let via_seconds = minutes_via_seconds(&seconds);
    assert_eq!(via_seconds, direct_minutes(&minutes));
    let corrected = via_seconds[&at(9, 1, 0, 0)];
    assert_eq!(
        corrected.high(),
        won(70_500),
        "the late print is the new high"
    );
    assert_eq!(
        corrected.close(),
        won(70_500),
        "and the latest print of the minute"
    );
    assert_eq!(corrected.volume(), 10);
}

/// The next boundary: a print for 09:00:05 delivered at 09:00:59.95. Its second
/// was finalized when P3 arrived (09:00:20.0) — 39.95 s earlier, far past the
/// 1-second aggregator's grace — while the `[09:00)` minute is still forming.
/// The minute aggregator folds it in; the second aggregator must refuse it and
/// says so. The two minutes then differ by exactly that print, and nothing
/// else.
#[test]
fn a_correction_past_the_second_grace_is_reported_not_lost() {
    let late = (trade(70_600, 1, at(9, 0, 5, 200)), at(9, 0, 59, 950));
    let deliveries = with_late(late);
    let seconds = run(Timeframe::S1, &deliveries, at(9, 3, 1, 0));
    let minutes = run(Timeframe::M1, &deliveries, at(9, 4, 0, 0));
    assert_eq!(
        late_beyond_grace(&seconds.events),
        vec![at(9, 0, 5, 200)],
        "the second tape refuses the print and reports it"
    );
    assert!(late_beyond_grace(&minutes.events).is_empty());

    let via_seconds = minutes_via_seconds(&seconds);
    let direct = direct_minutes(&minutes);
    let (without, with) = (via_seconds[&at(9, 0, 0, 0)], direct[&at(9, 0, 0, 0)]);
    assert_eq!(without.high(), won(70_200));
    assert_eq!(with.high(), won(70_600));
    assert_eq!(with.volume() - without.volume(), 1);
    assert_eq!(
        with.turnover().zip(without.turnover()).map(|(w, o)| w - o),
        Some(70_600)
    );
    // Every other minute is untouched.
    assert_eq!(via_seconds[&at(9, 1, 0, 0)], direct[&at(9, 1, 0, 0)]);
    assert_eq!(via_seconds[&at(9, 2, 0, 0)], direct[&at(9, 2, 0, 0)]);
}
