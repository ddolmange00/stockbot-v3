//! Golden: live aggregation and replay resampling agree on the same tape
//! (GPT-AUTO-CHECK-0003 P0-2, `plan/S8.md` §B IN-0055 "같은 tick tape 에서 live
//! 집계 ↔ replay resample 동일 finalized bar/revision").
//!
//! Both paths are handed the **same** `stock_data::resample::SessionPolicy` and
//! `SessionContext` values. The live aggregator classifies a print with
//! `stock_data::calendar::session::session_state_at`, and
//! `stock_data::resample::resample` classifies a bar with the same function, so
//! there is one definition of "in session" and these tests prove the two paths
//! read it the same way.
//!
//! # The hand-calculable tape (KR, 2026-09-21, KST)
//!
//! | # | local time | session state | price | size |
//! |---|---|---|---|---|
//! | 1 | 08:55:10 | `OPEN_AUCTION` | 69 000 | 5 |
//! | 2 | 09:00:10 | `REGULAR` | 70 000 | 10 |
//! | 3 | 09:00:40 | `REGULAR` | 70 200 | 4 |
//! | 4 | 09:01:20 | `REGULAR` | 69 900 | 6 |
//! | 5 | 09:03:30 | `REGULAR` | 70 100 | 8 |
//! | 6 | 09:05:10 | `REGULAR` | 70 050 | 2 |
//!
//! The `M5` bucket `[09:00, 09:05)` therefore holds prints 2..5:
//! `open 70 000`, `high 70 200`, `low 69 900`, `close 70 100`, `volume 28`,
//! and print 6 at 09:05:10 is what witnesses the bucket as finalized.
//!
//! # What this file cannot assert, and why
//!
//! `stock_data::resample::resample` accepts `source_tf = M1` only, so an
//! `S1 -> M1` replay comparison is not expressible against that kernel today.
//! The live `M1 -> resample M5` chain below is the closest true parity the two
//! crates support, and it exercises the same policy filter on the same tape.
//! `ResampledBar::revision()` is always `0` by that kernel's own contract
//! ("re-aggregation after a late correction is the live aggregator's
//! contract"), so the revision case asserts that a **corrected** live bar set
//! resamples to the corrected aggregate.

use stock_data::bar::Bar;
use stock_data::calendar::session::{KR_CONTINUOUS_OPEN, SessionState};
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
const NS_PER_MINUTE: i64 = 60 * NS;
const NS_PER_HOUR: i64 = 3_600 * NS;
/// `2026-09-21 00:00:00 +09:00`.
const SESSION_MIDNIGHT_NS: i64 = 1_789_916_400_000_000_000;
const KST_OFFSET_NS: i64 = 9 * NS_PER_HOUR;
/// Long enough that liveness never manufactures an outage: these cases are
/// about the session policy, and the NO_TRADE/MISSING axis has its own goldens.
const FEED_SLA_NS: i64 = NS_PER_HOUR;
const GRACE_NS: i64 = 30 * NS;

fn at(hour: i64, minute: i64, second: i64) -> i64 {
    SESSION_MIDNIGHT_NS + hour * NS_PER_HOUR + minute * NS_PER_MINUTE + second * NS
}

fn won(raw: i64) -> Fixed {
    Fixed::new(raw, KRX_PRICE_SCALE).expect("scale 0")
}

fn context() -> SessionContext {
    SessionContext {
        hours: None,
        market: MarketId::Kr,
        is_trading_day: true,
        early_close: false,
    }
}

fn rules(policy: SessionPolicy) -> SessionRules {
    SessionRules {
        policy,
        session: context(),
    }
}

fn aggregator(policy: SessionPolicy) -> TickAggregator {
    TickAggregator::new(
        Timeframe::M1,
        GRACE_NS,
        FEED_SLA_NS,
        KRX_PRICE_SCALE,
        rules(policy),
    )
    .expect("M1")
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

/// The documented tape, in wire order.
fn tape() -> Vec<Trade> {
    vec![
        trade(69_000, 5, at(8, 55, 10)),
        trade(70_000, 10, at(9, 0, 10)),
        trade(70_200, 4, at(9, 0, 40)),
        trade(69_900, 6, at(9, 1, 20)),
        trade(70_100, 8, at(9, 3, 30)),
        trade(70_050, 2, at(9, 5, 10)),
    ]
}

/// Runs the live path and returns `(events, finalized traded bars)`.
fn run_live(policy: SessionPolicy, close_at_ns: i64) -> (Vec<BarEvent>, Vec<LiveBar>) {
    let mut aggregator = aggregator(policy);
    let mut events = Vec::new();
    for print in tape() {
        events.extend(
            aggregator
                .push(&print, print.occurred_at_ns())
                .expect("push"),
        );
    }
    events.extend(aggregator.close_until(close_at_ns).expect("close"));
    let bars = events
        .iter()
        .filter_map(|event| match event {
            BarEvent::Finalized(bar) | BarEvent::Revised(bar)
                if bar.status() == BarStatus::Traded =>
            {
                Some((**bar).clone())
            }
            _ => None,
        })
        .collect();
    (events, bars)
}

/// A finalized `LiveBar` as the `Bar` a replay store would have persisted.
/// Only traded bars have OHLCV, which is exactly what a minute store holds.
fn as_bar(live: &LiveBar) -> Bar {
    Bar::with_turnover(
        live.interval_start_ns(),
        live.open().expect("traded bar has an open"),
        live.high().expect("traded bar has a high"),
        live.low().expect("traded bar has a low"),
        live.close().expect("traded bar has a close"),
        live.volume().expect("traded bar has a volume").raw(),
        live.turnover().map(|value| value.raw()),
    )
    .expect("a finalized traded bar is a valid Bar")
}

fn spec(policy: SessionPolicy) -> ResampleSpec {
    ResampleSpec {
        source_tf: Timeframe::M1,
        target_tf: Timeframe::M5,
        session_policy: policy,
        session: context(),
        session_anchor_offset_ns: i64::from(KR_CONTINUOUS_OPEN.minutes_since_midnight())
            * NS_PER_MINUTE,
        tz_offset_ns: KST_OFFSET_NS,
        interval_closed: IntervalClosed::Left,
        label: BarLabel::Start,
        late_tick_grace_ns: 0,
    }
}

fn outside_session(events: &[BarEvent]) -> Vec<(i64, SessionState)> {
    events
        .iter()
        .filter_map(|event| match event {
            BarEvent::OutsideSession {
                occurred_at_ns,
                state,
                ..
            } => Some((*occurred_at_ns, *state)),
            _ => None,
        })
        .collect()
}

// --- case 1: regular only, live M1 -> replay M5 --------------------------

#[test]
fn regular_only_live_bars_resample_to_the_hand_computed_bucket() {
    let (events, bars) = run_live(SessionPolicy::RegularOnly, at(9, 6, 0));

    // The 08:55 auction print never became a bar.
    assert_eq!(
        outside_session(&events),
        vec![(at(8, 55, 10), SessionState::OpenAuction)]
    );
    let starts: Vec<i64> = bars.iter().map(LiveBar::interval_start_ns).collect();
    assert_eq!(
        starts,
        vec![at(9, 0, 0), at(9, 1, 0), at(9, 3, 0), at(9, 5, 0)],
        "four traded minutes"
    );
    assert_eq!(bars[0].open(), Some(won(70_000)));
    assert_eq!(bars[0].high(), Some(won(70_200)));
    assert_eq!(bars[0].close(), Some(won(70_200)));
    assert_eq!(bars[0].volume(), Some(won(14)));

    let source: Vec<Bar> = bars.iter().map(as_bar).collect();
    let resampled = resample(&source, &spec(SessionPolicy::RegularOnly)).expect("resamples");
    assert_eq!(
        resampled.excluded_by_policy(),
        0,
        "the live path already refused everything the policy refuses"
    );
    assert_eq!(
        resampled.bars().len(),
        1,
        "only [09:00, 09:05) is finalized"
    );
    let bucket = resampled.bars()[0];
    assert_eq!(bucket.ts_ns(), at(9, 0, 0), "label is the bucket start");
    assert_eq!(bucket.open(), won(70_000));
    assert_eq!(bucket.high(), won(70_200));
    assert_eq!(bucket.low(), won(69_900));
    assert_eq!(bucket.close(), won(70_100));
    assert_eq!(bucket.volume(), 28);
    assert_eq!(bucket.source_bar_count(), 3, "09:00, 09:01 and 09:03");
    assert_eq!(bucket.excluded_by_policy(), 0);
    assert_eq!(bucket.period_minutes(), 5);
}

// --- case 2: the auction print, both paths -------------------------------

#[test]
fn both_paths_refuse_exactly_the_same_auction_minute() {
    // Live: RegularOnly reports the 08:55 print as out of session.
    let (regular_only_events, regular_only_bars) =
        run_live(SessionPolicy::RegularOnly, at(9, 6, 0));
    assert_eq!(outside_session(&regular_only_events).len(), 1);

    // Live: RegularWithAuctions admits it, so it becomes a bar.
    let (with_auctions_events, with_auctions_bars) =
        run_live(SessionPolicy::RegularWithAuctions, at(9, 6, 0));
    assert!(
        outside_session(&with_auctions_events).is_empty(),
        "the opening auction is in session under this policy"
    );
    assert_eq!(
        with_auctions_bars.len(),
        regular_only_bars.len() + 1,
        "one extra traded minute: 08:55"
    );
    let auction_bar = with_auctions_bars
        .iter()
        .find(|bar| bar.interval_start_ns() == at(8, 55, 0))
        .expect("the auction minute is a bar");
    assert_eq!(auction_bar.volume(), Some(won(5)));
    assert_eq!(auction_bar.open(), Some(won(69_000)));

    // Replay: handed the auction bar, `resample` refuses exactly one source bar
    // under RegularOnly and none under RegularWithAuctions. Same tape, same
    // policy value, same verdict.
    let unfiltered: Vec<Bar> = with_auctions_bars.iter().map(as_bar).collect();
    let strict = resample(&unfiltered, &spec(SessionPolicy::RegularOnly)).expect("resamples");
    assert_eq!(
        strict.excluded_by_policy(),
        1,
        "the replay kernel cuts the same minute the live aggregator refused"
    );
    let permissive =
        resample(&unfiltered, &spec(SessionPolicy::RegularWithAuctions)).expect("resamples");
    assert_eq!(permissive.excluded_by_policy(), 0);
}

// --- case 3: after-hours -------------------------------------------------

#[test]
fn after_hours_is_out_of_session_for_both_regular_policies() {
    let after_hours_ns = at(15, 45, 0);
    for policy in [
        SessionPolicy::RegularOnly,
        SessionPolicy::RegularWithAuctions,
    ] {
        let mut live = aggregator(policy);
        let events = live
            .push(&trade(70_500, 3, after_hours_ns), after_hours_ns)
            .expect("push");
        assert_eq!(
            outside_session(&events),
            vec![(after_hours_ns, SessionState::AfterHours)],
            "{policy:?} must refuse an after-hours print"
        );
        assert_eq!(live.excluded_by_policy(), 1);
    }

    // `Extended` admits it, and both crates agree on that too.
    let mut extended = aggregator(SessionPolicy::Extended);
    let events = extended
        .push(&trade(70_500, 3, after_hours_ns), after_hours_ns)
        .expect("push");
    assert!(outside_session(&events).is_empty());
    let closed = extended.close_until(at(15, 46, 0)).expect("close");
    let bar = match &closed[0] {
        BarEvent::Finalized(bar) => (**bar).clone(),
        other => panic!("expected a finalized bar, got {other:?}"),
    };
    assert_eq!(bar.interval_start_ns(), at(15, 45, 0));
    let strict = resample(&[as_bar(&bar)], &spec(SessionPolicy::RegularOnly)).expect("resamples");
    assert_eq!(
        strict.excluded_by_policy(),
        1,
        "the replay kernel refuses the same after-hours minute"
    );
}

// --- case 4: a late correction flows through to the replay aggregate -----

#[test]
fn a_late_revision_reaches_the_resampled_bucket() {
    // The grace window runs from the instant a bar was *finalized*, and the
    // 09:00 bar finalizes as soon as the 09:01 print lands. A ten-minute
    // window is what makes the correction below land inside it.
    let mut live = TickAggregator::new(
        Timeframe::M1,
        10 * NS_PER_MINUTE,
        FEED_SLA_NS,
        KRX_PRICE_SCALE,
        rules(SessionPolicy::RegularOnly),
    )
    .expect("M1");
    let mut events = Vec::new();
    for print in tape() {
        events.extend(live.push(&print, print.occurred_at_ns()).expect("push"));
    }
    // A print for 09:00:50 delivered 20s after the 09:05 frame — still inside
    // the grace window of the 09:00 bar.
    let late = trade(70_400, 3, at(9, 0, 50));
    let corrections = live
        .push(&late, at(9, 5, 30))
        .expect("a late frame is not an error");
    assert_eq!(corrections.len(), 1);
    let revised = match &corrections[0] {
        BarEvent::Revised(bar) => (**bar).clone(),
        other => panic!("expected a revision, got {other:?}"),
    };
    assert_eq!(revised.interval_start_ns(), at(9, 0, 0));
    assert_eq!(revised.revision(), 1);
    assert_eq!(revised.high(), Some(won(70_400)));
    assert_eq!(revised.close(), Some(won(70_400)), "it is the latest print");
    assert_eq!(revised.volume(), Some(won(17)));
    events.extend(corrections);
    events.extend(live.close_until(at(9, 6, 0)).expect("close"));

    // Replay the corrected minute set: the latest revision of each interval
    // wins, exactly as a minute store would hold it.
    let mut latest: std::collections::BTreeMap<i64, LiveBar> = std::collections::BTreeMap::new();
    for event in &events {
        if let BarEvent::Finalized(bar) | BarEvent::Revised(bar) = event
            && bar.status() == BarStatus::Traded
        {
            latest.insert(bar.interval_start_ns(), (**bar).clone());
        }
    }
    let source: Vec<Bar> = latest.values().map(as_bar).collect();
    let resampled = resample(&source, &spec(SessionPolicy::RegularOnly)).expect("resamples");
    let bucket = resampled.bars()[0];
    assert_eq!(bucket.ts_ns(), at(9, 0, 0));
    assert_eq!(bucket.open(), won(70_000));
    assert_eq!(
        bucket.high(),
        won(70_400),
        "the correction raised the bucket high"
    );
    assert_eq!(bucket.low(), won(69_900));
    assert_eq!(bucket.close(), won(70_100));
    assert_eq!(bucket.volume(), 31, "28 + the 3 late shares");
    assert_eq!(
        bucket.revision(),
        0,
        "the replay kernel finalizes once; revisions are the live aggregator's"
    );
}
