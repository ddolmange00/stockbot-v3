//! Golden: tick -> bar aggregation (S8 E-3 spec §3,
//! `plan/impl/IMP-50-DATA.md` §8·§9).
//!
//! Hand-computed expectations from the five `H0STCNT0` fixture prints:
//!
//! | instrument | 09:30:00 | :01 | :02 | :03 | :04 |
//! |---|---|---|---|---|---|
//! | 005930 price/size | 70000/12 | 70010/8 | 69990/20 | — | — |
//! | 000660 price/size | — | — | — | 210500/5 | 210400/9 |
//!
//! So the 005930 `M1` bar over `09:30:00` is
//! `o 70000 h 70010 l 69990 c 69990 v 40`, turnover
//! `70000*12 + 70010*8 + 69990*20 = 2_799_880`.
//!
//! The four `review_*` cases at the end are the counterexamples from the
//! adversarial review: each one used to pass with the wrong answer.

use stock_data::calendar::session::SessionState;
use stock_data::resample::{SessionContext, SessionPolicy};
use stock_domain::arrow_schema::Timeframe;
use stock_domain::instrument::InstrumentId;
use stock_domain::market::MarketId;
use stock_domain::numeric::Fixed;
use stock_provider::aggregate::{
    AggregationCheckpoint, BarEvent, BarStatus, LiveBar, SessionRules, TickAggregator, Trade,
};
use stock_provider::error::ProviderError;
use stock_provider::kis::frame::{KRX_PRICE_SCALE, KisRecord, SessionClock, parse_frame};

const SESSION_MIDNIGHT_NS: i64 = 1_789_916_400_000_000_000;
const NS: i64 = 1_000_000_000;
const OPEN_NS: i64 = SESSION_MIDNIGHT_NS + 34_200 * NS; // 09:30:00 KST
const INGEST_NS: i64 = SESSION_MIDNIGHT_NS + 34_220 * NS;
const GRACE_NS: i64 = 2 * NS;
/// Heartbeat period the transport promises; a longer silence is an outage.
const FEED_SLA_NS: i64 = NS;

fn won(raw: i64) -> Fixed {
    Fixed::new(raw, 0).expect("scale 0")
}

/// The whole fixture tape sits at 09:30 KST, inside KR continuous matching, so
/// every test below runs under the strictest policy without special-casing.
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

#[test]
fn live_aggregation_uses_dated_hours_and_refuses_the_standard_open() {
    use stock_data::calendar::{LocalMinute, SessionHours};
    let mut hours = SessionHours::standard(MarketId::Kr, false);
    hours.open_auction = LocalMinute::new(9, 50).unwrap();
    hours.regular_open = LocalMinute::new(10, 0).unwrap();
    let mut rules = rules();
    rules.session.hours = Some(hours);
    let mut aggregator =
        TickAggregator::new(Timeframe::S1, GRACE_NS, FEED_SLA_NS, 0, rules).unwrap();
    let early = aggregator
        .push(&synthetic(70_000, 10, OPEN_NS), OPEN_NS)
        .unwrap();
    assert!(
        early
            .iter()
            .any(|event| matches!(event, BarEvent::OutsideSession { .. }))
    );
    let actual = SESSION_MIDNIGHT_NS + 36_000 * NS;
    let admitted = aggregator
        .push(&synthetic(70_010, 5, actual), actual)
        .unwrap();
    assert!(
        !admitted
            .iter()
            .any(|event| matches!(event, BarEvent::OutsideSession { .. }))
    );
    assert_eq!(
        aggregator.rules().session_state_at_ns(actual),
        SessionState::Regular
    );
}

#[test]
fn live_aggregation_refuses_invalid_dated_hours_before_any_print() {
    use stock_data::calendar::{LocalMinute, SessionHours};
    let mut hours = SessionHours::standard(MarketId::Kr, false);
    hours.regular_open = LocalMinute::new(16, 0).unwrap();
    let mut rules = rules();
    rules.session.hours = Some(hours);
    assert!(matches!(
        TickAggregator::new(Timeframe::S1, GRACE_NS, FEED_SLA_NS, 0, rules),
        Err(ProviderError::InvalidSessionHours { .. })
    ));
}

fn s1() -> TickAggregator {
    TickAggregator::new(
        Timeframe::S1,
        GRACE_NS,
        FEED_SLA_NS,
        KRX_PRICE_SCALE,
        rules(),
    )
    .expect("S1")
}

fn m1() -> TickAggregator {
    TickAggregator::new(Timeframe::M1, GRACE_NS, 60 * NS, KRX_PRICE_SCALE, rules()).expect("M1")
}

/// The five fixture prints, lifted into aggregator input.
fn fixture_trades() -> Vec<Trade> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/feed/kis_h0stcnt0_5.txt");
    let text = std::fs::read_to_string(&path).unwrap_or_else(|err| panic!("read {path:?}: {err}"));
    let clock = SessionClock::new(SESSION_MIDNIGHT_NS, INGEST_NS).expect("ordered clock");
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(
            |line| match parse_frame(line, clock).expect("parses").pop() {
                Some(KisRecord::Trade(frame)) => {
                    Trade::try_from(frame.as_ref()).expect("positive price and size")
                }
                other => panic!("expected a trade record, got {other:?}"),
            },
        )
        .collect()
}

fn samsung_trades() -> Vec<Trade> {
    fixture_trades()
        .into_iter()
        .filter(|trade| trade.instrument_id().as_str() == "005930")
        .collect()
}

fn synthetic(price: i64, size: i64, occurred_at_ns: i64) -> Trade {
    Trade::new(
        InstrumentId::new("005930").expect("id"),
        MarketId::Kr,
        won(price),
        won(size),
        occurred_at_ns,
    )
    .expect("positive price and size")
}

fn resume_aggregator(
    saved: &AggregationCheckpoint,
    tf: Timeframe,
    feed_sla: i64,
    at: i64,
) -> TickAggregator {
    TickAggregator::restore_checkpoint(saved, tf, GRACE_NS, feed_sla, KRX_PRICE_SCALE, rules(), at)
        .unwrap()
}

#[test]
fn immutable_live_bar_decoding_keeps_traded_no_trade_missing_and_revision_contracts() {
    let mut aggregator = s1();
    aggregator
        .push(&synthetic(70_000, 5, OPEN_NS), OPEN_NS)
        .unwrap();
    for second in 1..=2 {
        aggregator
            .heartbeat(OPEN_NS + second * NS, OPEN_NS + second * NS)
            .unwrap();
    }
    let mut events = aggregator.close_until(OPEN_NS + 2 * NS).unwrap();
    events.extend(aggregator.close_until(OPEN_NS + 3 * NS).unwrap());
    events.extend(
        aggregator
            .push(
                &synthetic(70_010, 2, OPEN_NS + 100),
                OPEN_NS + 2 * NS + NS / 2,
            )
            .unwrap(),
    );
    assert_eq!(
        events
            .iter()
            .map(|event| match event {
                BarEvent::Finalized(bar) | BarEvent::Revised(bar) => bar.status(),
                _ => panic!("emitted bar"),
            })
            .collect::<Vec<_>>(),
        vec![
            BarStatus::Traded,
            BarStatus::NoTrade,
            BarStatus::Missing,
            BarStatus::Traded
        ]
    );
    for event in events {
        let bar = match event {
            BarEvent::Finalized(bar) | BarEvent::Revised(bar) => *bar,
            _ => panic!("emitted bar"),
        };
        let decoded: LiveBar = serde_json::from_slice(&serde_json::to_vec(&bar).unwrap()).unwrap();
        assert_eq!(decoded, bar);
        let mut bad = serde_json::to_value(&bar).unwrap();
        bad["interval_end_ns"] = serde_json::json!(bar.interval_end_ns() + 1);
        assert!(serde_json::from_value::<LiveBar>(bad).is_err());
        let mut bad = serde_json::to_value(&bar).unwrap();
        match bar.status() {
            BarStatus::Traded => bad["high"]["raw"] = serde_json::json!(1),
            BarStatus::NoTrade => bad["coverage_gap"] = serde_json::json!(true),
            BarStatus::Missing => bad["volume"] = serde_json::json!({"raw":0,"scale":0}),
        }
        assert!(serde_json::from_value::<LiveBar>(bad).is_err());
    }
}

#[test]
fn checkpointed_tick_aggregation_keeps_forming_late_and_expired_intervals() {
    for (tf, width, feed_sla) in [
        (Timeframe::S1, NS, FEED_SLA_NS),
        (Timeframe::M1, 60 * NS, 60 * NS),
    ] {
        let mut original =
            TickAggregator::new(tf, GRACE_NS, feed_sla, KRX_PRICE_SCALE, rules()).unwrap();
        original
            .push(&synthetic(70_000, 10, OPEN_NS + NS / 5), OPEN_NS + NS / 4)
            .unwrap();
        let capture = OPEN_NS + NS / 3;
        let saved = original.checkpoint(capture).unwrap();
        let saved: AggregationCheckpoint =
            serde_json::from_slice(&serde_json::to_vec(&saved).unwrap()).unwrap();
        let mut restored = resume_aggregator(&saved, tf, feed_sla, capture);
        let next = synthetic(70_010, 5, OPEN_NS + width + NS / 5);
        let now = OPEN_NS + width + NS / 4;
        assert_eq!(restored.push(&next, now), original.push(&next, now));
        let saved = original.checkpoint(now).unwrap();
        restored = resume_aggregator(&saved, tf, feed_sla, now);
        let late = synthetic(69_990, 3, OPEN_NS + NS / 2);
        let now = OPEN_NS + width + NS / 2;
        let expected = original.push(&late, now).unwrap();
        assert!(
            expected
                .iter()
                .any(|event| matches!(event, BarEvent::Revised(bar) if bar.revision() == 1))
        );
        assert_eq!(restored.push(&late, now).unwrap(), expected);
        let saved = original.checkpoint(now).unwrap();
        restored = resume_aggregator(&saved, tf, feed_sla, now);
        let expired = OPEN_NS + width + GRACE_NS + NS;
        assert_eq!(restored.push(&late, expired), original.push(&late, expired));
        assert_eq!(
            restored.checkpoint(expired).unwrap(),
            original.checkpoint(expired).unwrap()
        );
    }
}

#[test]
fn checkpointed_coverage_distinguishes_no_trade_missing_and_outage() {
    for phase in 0..5 {
        let mut original = s1();
        if phase > 0 {
            original
                .start_session(InstrumentId::new("005930").unwrap(), MarketId::Kr, OPEN_NS)
                .unwrap();
        }
        if phase > 1 {
            original.heartbeat(OPEN_NS, OPEN_NS).unwrap();
        }
        let capture = OPEN_NS + 3 * NS;
        if phase == 2 {
            original.heartbeat(OPEN_NS + NS, OPEN_NS + NS).unwrap();
            let bars = original.close_until(OPEN_NS + NS).unwrap();
            assert_eq!(statuses(&bars), vec![BarStatus::NoTrade]);
        }
        if phase == 3 {
            let bars = original.close_until(capture).unwrap();
            assert!(
                statuses(&bars)
                    .iter()
                    .all(|status| *status == BarStatus::Missing)
            );
        }
        if phase == 4 {
            let bars = original
                .push(&synthetic(70_000, 10, capture), capture)
                .unwrap();
            assert!(
                bars.iter()
                    .any(|event| matches!(event, BarEvent::Finalized(bar) if bar.coverage_gap()))
            );
        }
        let saved = original.checkpoint(capture).unwrap();
        let mut restored = resume_aggregator(&saved, Timeframe::S1, FEED_SLA_NS, capture);
        assert_eq!(
            restored.push(&synthetic(70_010, 5, capture + NS / 2), capture + NS / 2),
            original.push(&synthetic(70_010, 5, capture + NS / 2), capture + NS / 2)
        );
        restored.heartbeat(capture + NS, capture + NS).unwrap();
        original.heartbeat(capture + NS, capture + NS).unwrap();
        assert_eq!(
            restored.close_until(capture + NS),
            original.close_until(capture + NS)
        );
        assert_eq!(
            restored.checkpoint(capture + NS).unwrap(),
            original.checkpoint(capture + NS).unwrap()
        );
    }
}

#[test]
fn corrupt_aggregation_checkpoint_cannot_construct_false_coverage_or_a_future_bar() {
    let mut original = s1();
    original
        .push(&synthetic(70_000, 10, OPEN_NS + NS / 5), OPEN_NS + NS / 4)
        .unwrap();
    let capture = OPEN_NS + NS + NS / 4;
    original
        .push(&synthetic(70_010, 5, OPEN_NS + NS + NS / 5), capture)
        .unwrap();
    let saved = original.checkpoint(capture).unwrap();
    let value = serde_json::to_value(&saved).unwrap();
    let mut cases = Vec::new();
    let mut bad = value.clone();
    bad["current"]["high"]["raw"] = serde_json::json!(1);
    cases.push(bad);
    let mut bad = value.clone();
    bad["closed"][0]["observed"] = serde_json::json!(false);
    cases.push(bad);
    let mut bad = value.clone();
    bad["closed"][0]["start_ns"] = serde_json::json!(OPEN_NS + 1);
    cases.push(bad);
    let mut bad = value.clone();
    let row = bad["closed"][0].clone();
    bad["closed"].as_array_mut().unwrap().push(row);
    cases.push(bad);
    let mut bad = value.clone();
    bad["ingest_watermark_ns"] = serde_json::json!(capture + NS);
    cases.push(bad);
    let mut bad = value.clone();
    bad["outages"] = serde_json::json!([[OPEN_NS, capture + NS]]);
    cases.push(bad);
    let mut bad = value.clone();
    bad["instrument"] = serde_json::json!(["005930", "US"]);
    cases.push(bad);
    for value in cases {
        let bad: AggregationCheckpoint = serde_json::from_value(value).unwrap();
        assert!(matches!(
            TickAggregator::restore_checkpoint(
                &bad,
                Timeframe::S1,
                GRACE_NS,
                FEED_SLA_NS,
                KRX_PRICE_SCALE,
                rules(),
                capture
            ),
            Err(ProviderError::InvalidAggregationCheckpoint { .. })
        ));
    }
    assert!(
        TickAggregator::restore_checkpoint(
            &saved,
            Timeframe::M1,
            GRACE_NS,
            FEED_SLA_NS,
            KRX_PRICE_SCALE,
            rules(),
            capture
        )
        .is_err()
    );
    assert!(
        TickAggregator::restore_checkpoint(
            &saved,
            Timeframe::S1,
            GRACE_NS,
            FEED_SLA_NS + 1,
            KRX_PRICE_SCALE,
            rules(),
            capture
        )
        .is_err()
    );
    assert!(
        TickAggregator::restore_checkpoint(
            &saved,
            Timeframe::S1,
            GRACE_NS,
            FEED_SLA_NS,
            KRX_PRICE_SCALE,
            rules(),
            capture - 1
        )
        .is_err()
    );
    assert_eq!(original.checkpoint(capture).unwrap(), saved);
}

#[test]
fn a_wrong_market_print_never_binds_or_advances_aggregation() {
    for initially_bound in [false, true] {
        let mut original = s1();
        if initially_bound {
            original
                .push(&synthetic(70_000, 10, OPEN_NS), OPEN_NS)
                .unwrap();
        }
        let before = original.checkpoint(OPEN_NS).unwrap();
        let wrong = Trade::new(
            InstrumentId::new("005930").unwrap(),
            MarketId::Us,
            won(70_010),
            won(5),
            OPEN_NS + NS,
        )
        .unwrap();
        assert!(matches!(
            original.push(&wrong, OPEN_NS + NS),
            Err(ProviderError::InstrumentMismatch { .. })
        ));
        assert_eq!(original.checkpoint(OPEN_NS).unwrap(), before);
    }
}

#[test]
fn aggregation_checkpoint_cannot_promote_unobserved_intervals_to_no_trade() {
    let mut original = s1();
    original
        .start_session(InstrumentId::new("005930").unwrap(), MarketId::Kr, OPEN_NS)
        .unwrap();
    original.heartbeat(OPEN_NS, OPEN_NS).unwrap();
    let capture = OPEN_NS + NS;
    assert_eq!(
        statuses(&original.close_until(capture).unwrap()),
        vec![BarStatus::Missing]
    );
    let saved = original.checkpoint(capture).unwrap();
    let mut bad = serde_json::to_value(&saved).unwrap();
    bad["closed"][0]["observed"] = serde_json::json!(true);
    let bad: AggregationCheckpoint = serde_json::from_value(bad).unwrap();
    assert!(matches!(
        TickAggregator::restore_checkpoint(
            &bad,
            Timeframe::S1,
            GRACE_NS,
            FEED_SLA_NS,
            KRX_PRICE_SCALE,
            rules(),
            capture
        ),
        Err(ProviderError::InvalidAggregationCheckpoint { .. })
    ));
    let restored = resume_aggregator(&saved, Timeframe::S1, FEED_SLA_NS, capture);
    assert_eq!(restored.checkpoint(capture).unwrap(), saved);
}

#[test]
fn aggregation_checkpoint_pins_us_session_and_distinct_price_and_size_units() {
    let mut us_rules = rules();
    us_rules.session.market = MarketId::Us;
    // 09:30 EDT on the fixture date, from the fixture's KST midnight.
    let open = SESSION_MIDNIGHT_NS + 81_000 * NS;
    let print = |raw, shares, at| {
        Trade::new(
            InstrumentId::new("AAPL").unwrap(),
            MarketId::Us,
            Fixed::new(raw, 2).unwrap(),
            Fixed::new(shares, 0).unwrap(),
            at,
        )
        .unwrap()
    };
    let mut original =
        TickAggregator::new(Timeframe::S1, GRACE_NS, FEED_SLA_NS, 2, us_rules).unwrap();
    original.push(&print(15_000, 10, open), open).unwrap();
    original
        .push(&print(15_010, 5, open + NS), open + NS)
        .unwrap();
    let saved = original.checkpoint(open + NS).unwrap();
    let mut restored = TickAggregator::restore_checkpoint(
        &saved,
        Timeframe::S1,
        GRACE_NS,
        FEED_SLA_NS,
        2,
        us_rules,
        open + NS,
    )
    .unwrap();
    let late = print(14_990, 3, open + NS / 2);
    let expected = original.push(&late, open + NS + NS / 2).unwrap();
    let actual = restored.push(&late, open + NS + NS / 2).unwrap();
    assert_eq!(actual, expected);
    let revised = match &actual[0] {
        BarEvent::Revised(bar) => bar,
        _ => panic!("revised"),
    };
    assert_eq!(revised.volume().unwrap().scale(), 0);
    assert_eq!(revised.turnover().unwrap().scale(), 2);
    let mut different = us_rules;
    different.session.early_close = true;
    assert!(matches!(
        TickAggregator::restore_checkpoint(
            &saved,
            Timeframe::S1,
            GRACE_NS,
            FEED_SLA_NS,
            2,
            different,
            open + NS
        ),
        Err(ProviderError::InvalidAggregationCheckpoint { .. })
    ));
}

fn finalized(event: &BarEvent) -> &LiveBar {
    match event {
        BarEvent::Finalized(bar) => bar,
        other => panic!("expected a finalized bar, got {other:?}"),
    }
}

fn statuses(events: &[BarEvent]) -> Vec<BarStatus> {
    events
        .iter()
        .map(|event| finalized(event).status())
        .collect()
}

#[test]
fn one_minute_bar_folds_every_print_in_the_interval() {
    let mut aggregator = m1();
    let mut events = Vec::new();
    for trade in samsung_trades() {
        events.extend(
            aggregator
                .push(&trade, trade.occurred_at_ns())
                .expect("push"),
        );
    }
    assert!(events.is_empty(), "the minute has not closed yet");

    let closed = aggregator
        .close_until(OPEN_NS + 60 * NS)
        .expect("close the minute");
    assert_eq!(closed.len(), 1);
    let bar = finalized(&closed[0]);
    assert_eq!(bar.status(), BarStatus::Traded);
    assert!(!bar.coverage_gap(), "no outage touched this minute");
    assert_eq!(bar.tf(), Timeframe::M1);
    assert_eq!(
        bar.interval_start_ns(),
        OPEN_NS,
        "label is the interval start"
    );
    assert_eq!(bar.interval_end_ns(), OPEN_NS + 60 * NS);
    assert_eq!(bar.open(), Some(won(70_000)));
    assert_eq!(bar.high(), Some(won(70_010)));
    assert_eq!(bar.low(), Some(won(69_990)));
    assert_eq!(bar.close(), Some(won(69_990)));
    assert_eq!(bar.volume(), Some(won(40)));
    assert_eq!(bar.turnover(), Some(won(2_799_880)));
    assert_eq!(bar.revision(), 0);
    assert_eq!(bar.market(), MarketId::Kr);
}

#[test]
fn one_second_bars_split_the_same_tape() {
    let mut aggregator = s1();
    let mut events = Vec::new();
    for trade in samsung_trades() {
        events.extend(
            aggregator
                .push(&trade, trade.occurred_at_ns())
                .expect("push"),
        );
    }
    events.extend(aggregator.close_until(OPEN_NS + 3 * NS).expect("close"));

    let bars: Vec<&LiveBar> = events.iter().map(finalized).collect();
    assert_eq!(bars.len(), 3);
    let expected = [
        (OPEN_NS, 70_000_i64, 12_i64),
        (OPEN_NS + NS, 70_010, 8),
        (OPEN_NS + 2 * NS, 69_990, 20),
    ];
    for (bar, (start, price, size)) in bars.iter().zip(expected) {
        assert_eq!(bar.interval_start_ns(), start);
        assert_eq!(bar.interval_end_ns(), start + NS);
        assert_eq!(bar.status(), BarStatus::Traded);
        assert!(!bar.coverage_gap());
        assert_eq!(bar.open(), Some(won(price)));
        assert_eq!(bar.close(), Some(won(price)));
        assert_eq!(bar.volume(), Some(won(size)));
        assert_eq!(bar.turnover(), Some(won(price * size)));
    }
}

#[test]
fn no_trade_and_missing_are_different_facts() {
    // Heartbeats prove the feed was alive in market time: NO_TRADE.
    let mut alive = s1();
    alive
        .push(&synthetic(70_000, 10, OPEN_NS), OPEN_NS)
        .expect("push");
    for second in 1..=4 {
        let at = OPEN_NS + second * NS;
        alive.heartbeat(at, at).expect("heartbeat");
    }
    let events = alive.close_until(OPEN_NS + 4 * NS).expect("close");
    assert_eq!(
        statuses(&events),
        vec![
            BarStatus::Traded,
            BarStatus::NoTrade,
            BarStatus::NoTrade,
            BarStatus::NoTrade
        ]
    );
    let quiet = finalized(&events[1]);
    assert_eq!(quiet.volume(), Some(won(0)), "a quiet market traded zero");
    assert_eq!(quiet.turnover(), Some(won(0)));
    assert_eq!(quiet.open(), None, "no print means no price");
    assert!(!quiet.coverage_gap());

    // No heartbeats: the same seconds are MISSING, and their volume is
    // unknown rather than zero.
    let mut dark = s1();
    dark.push(&synthetic(70_000, 10, OPEN_NS), OPEN_NS)
        .expect("push");
    let events = dark.close_until(OPEN_NS + 4 * NS).expect("close");
    assert_eq!(
        statuses(&events),
        vec![
            BarStatus::Traded,
            BarStatus::Missing,
            BarStatus::Missing,
            BarStatus::Missing
        ]
    );
    let dark_bar = finalized(&events[1]);
    assert_eq!(
        dark_bar.volume(),
        None,
        "an unobserved interval has unknown volume"
    );
    assert_eq!(dark_bar.turnover(), None);
}

#[test]
fn a_feed_gap_between_prints_marks_the_skipped_intervals_missing() {
    let mut aggregator = s1();
    aggregator
        .push(&synthetic(70_000, 10, OPEN_NS), OPEN_NS)
        .expect("push");
    // Five seconds of silence, then a print: the gap exceeds the feed SLA.
    let events = aggregator
        .push(&synthetic(70_100, 4, OPEN_NS + 5 * NS), OPEN_NS + 5 * NS)
        .expect("push");
    assert_eq!(
        statuses(&events),
        vec![
            BarStatus::Traded,
            BarStatus::Missing,
            BarStatus::Missing,
            BarStatus::Missing,
            BarStatus::Missing
        ]
    );
}

#[test]
fn a_late_tick_inside_the_grace_window_revises_its_bar() {
    let mut aggregator = s1();
    aggregator
        .push(&synthetic(70_000, 10, OPEN_NS), OPEN_NS)
        .expect("push");
    let closed = aggregator
        .push(&synthetic(70_020, 6, OPEN_NS + NS), OPEN_NS + NS)
        .expect("push");
    assert_eq!(closed.len(), 1);
    assert_eq!(finalized(&closed[0]).volume(), Some(won(10)));
    assert_eq!(
        aggregator.revisable_intervals(),
        vec![OPEN_NS],
        "only the just-closed bar is still inside its grace window"
    );

    // A print for the first second, delivered 1s after that bar closed.
    let events = aggregator
        .push(
            &synthetic(70_050, 3, OPEN_NS + 400_000_000),
            OPEN_NS + 2 * NS,
        )
        .expect("push");
    assert_eq!(events.len(), 1);
    match &events[0] {
        BarEvent::Revised(bar) => {
            assert_eq!(bar.interval_start_ns(), OPEN_NS);
            assert_eq!(bar.revision(), 1);
            assert_eq!(bar.volume(), Some(won(13)));
            assert_eq!(bar.high(), Some(won(70_050)));
            assert_eq!(
                bar.close(),
                Some(won(70_050)),
                "it is the latest print in the bar"
            );
            assert_eq!(
                bar.open(),
                Some(won(70_000)),
                "the first print still opens it"
            );
            assert_eq!(bar.turnover(), Some(won(70_000 * 10 + 70_050 * 3)));
        }
        other => panic!("expected a revision, got {other:?}"),
    }
}

#[test]
fn a_late_tick_past_the_grace_window_is_reported_not_applied() {
    let mut aggregator = s1();
    aggregator
        .push(&synthetic(70_000, 10, OPEN_NS), OPEN_NS)
        .expect("push");
    aggregator
        .push(&synthetic(70_020, 6, OPEN_NS + NS), OPEN_NS + NS)
        .expect("push");

    let events = aggregator
        .push(
            &synthetic(70_050, 3, OPEN_NS + 400_000_000),
            OPEN_NS + 10 * NS,
        )
        .expect("push");
    assert!(
        aggregator.revisable_intervals().is_empty(),
        "expired bars are dropped, so memory is bounded by the grace window"
    );
    assert_eq!(events.len(), 1);
    match &events[0] {
        BarEvent::LateBeyondGrace {
            instrument_id,
            tf,
            interval_start_ns,
            trade_occurred_at_ns,
            arrived_at_ns,
        } => {
            assert_eq!(instrument_id.as_str(), "005930");
            assert_eq!(*tf, Timeframe::S1);
            assert_eq!(*interval_start_ns, OPEN_NS);
            assert_eq!(*trade_occurred_at_ns, OPEN_NS + 400_000_000);
            assert_eq!(*arrived_at_ns, OPEN_NS + 10 * NS);
        }
        other => panic!("expected LateBeyondGrace, got {other:?}"),
    }
}

#[test]
fn the_same_tape_produces_the_same_events_twice() {
    let run = || -> Vec<BarEvent> {
        let mut aggregator = s1();
        let mut events = Vec::new();
        for trade in samsung_trades() {
            events.extend(
                aggregator
                    .push(&trade, trade.occurred_at_ns())
                    .expect("push"),
            );
        }
        // A late correction and a heartbeat, so revisions are in the trace too.
        events.extend(
            aggregator
                .push(
                    &synthetic(70_005, 2, OPEN_NS),
                    OPEN_NS + 2 * NS + 500_000_000,
                )
                .expect("push"),
        );
        aggregator
            .heartbeat(OPEN_NS + 3 * NS, OPEN_NS + 3 * NS)
            .expect("heartbeat");
        events.extend(aggregator.close_until(OPEN_NS + 3 * NS).expect("close"));
        events
    };
    assert_eq!(run(), run(), "aggregation must be deterministic");
}

#[test]
fn out_of_order_prints_inside_one_interval_place_by_event_time() {
    let mut aggregator = m1();
    // Arrival order: middle, earliest, latest.
    aggregator
        .push(&synthetic(70_000, 1, OPEN_NS + 30 * NS), OPEN_NS + 30 * NS)
        .expect("push");
    aggregator
        .push(&synthetic(69_000, 1, OPEN_NS + 10 * NS), OPEN_NS + 31 * NS)
        .expect("push");
    aggregator
        .push(&synthetic(71_000, 1, OPEN_NS + 50 * NS), OPEN_NS + 51 * NS)
        .expect("push");
    let events = aggregator.close_until(OPEN_NS + 60 * NS).expect("close");
    let bar = finalized(&events[0]);
    assert_eq!(bar.open(), Some(won(69_000)), "earliest event time opens");
    assert_eq!(bar.close(), Some(won(71_000)), "latest event time closes");
    assert_eq!(bar.high(), Some(won(71_000)));
    assert_eq!(bar.low(), Some(won(69_000)));
}

#[test]
fn close_until_only_closes_completed_intervals() {
    let mut aggregator = s1();
    aggregator
        .push(&synthetic(70_000, 10, OPEN_NS), OPEN_NS)
        .expect("push");
    // Halfway through the second interval: nothing new has completed.
    let events = aggregator
        .close_until(OPEN_NS + NS / 2)
        .expect("partial close");
    assert!(events.is_empty(), "an incomplete interval must not close");
    let events = aggregator.close_until(OPEN_NS + NS).expect("close");
    assert_eq!(events.len(), 1);
    assert_eq!(finalized(&events[0]).interval_start_ns(), OPEN_NS);
}

#[test]
fn a_session_with_no_prints_still_produces_bars() {
    let mut aggregator = s1();
    aggregator
        .start_session(
            InstrumentId::new("005930").expect("id"),
            MarketId::Kr,
            OPEN_NS,
        )
        .expect("session opens");
    // Liveness is confirmed *as of* each heartbeat instant, so covering three
    // whole seconds needs a beat at the end of the third one.
    for second in 0..=3 {
        let at = OPEN_NS + second * NS;
        aggregator.heartbeat(at, at).expect("heartbeat");
    }
    let events = aggregator.close_until(OPEN_NS + 3 * NS).expect("close");
    assert_eq!(
        statuses(&events),
        vec![BarStatus::NoTrade, BarStatus::NoTrade, BarStatus::NoTrade],
        "a silent but live session is three NO_TRADE bars, not nothing"
    );
    // The NO_TRADE zero is quoted at the venue scale given to the constructor.
    assert_eq!(
        finalized(&events[0]).volume(),
        Some(Fixed::new(0, KRX_PRICE_SCALE).expect("scale"))
    );
    assert!(matches!(
        aggregator.start_session(
            InstrumentId::new("005930").expect("id"),
            MarketId::Kr,
            OPEN_NS
        ),
        Err(ProviderError::SessionAlreadyOpen { .. })
    ));
}

#[test]
fn higher_timeframes_are_not_aggregated_here() {
    for tf in [Timeframe::M5, Timeframe::M15, Timeframe::H1, Timeframe::D1] {
        assert!(
            matches!(
                TickAggregator::new(tf, GRACE_NS, FEED_SLA_NS, KRX_PRICE_SCALE, rules()),
                Err(ProviderError::UnsupportedTimeframe(_))
            ),
            "{tf} must be refused; resample owns it"
        );
    }
}

#[test]
fn a_negative_grace_or_non_positive_feed_sla_is_refused() {
    assert!(matches!(
        TickAggregator::new(Timeframe::S1, -1, FEED_SLA_NS, KRX_PRICE_SCALE, rules()),
        Err(ProviderError::NegativeWindow {
            what: "late_grace_ns",
            ..
        })
    ));
    assert!(matches!(
        TickAggregator::new(Timeframe::S1, GRACE_NS, 0, KRX_PRICE_SCALE, rules()),
        Err(ProviderError::NegativeWindow { .. })
    ));
}

#[test]
fn a_backwards_ingest_clock_is_refused() {
    let mut aggregator = s1();
    aggregator
        .push(&synthetic(70_000, 10, OPEN_NS), OPEN_NS + NS)
        .expect("push");
    assert!(
        matches!(
            aggregator.push(&synthetic(70_000, 10, OPEN_NS), OPEN_NS),
            Err(ProviderError::ClockWentBackward { .. })
        ),
        "a receiver clock that moves backwards is a real fault"
    );
}

#[test]
fn a_second_instrument_cannot_share_an_aggregator() {
    let mut aggregator = s1();
    let trades = fixture_trades();
    aggregator
        .push(&trades[0], trades[0].occurred_at_ns())
        .expect("005930");
    let other = trades
        .iter()
        .find(|trade| trade.instrument_id().as_str() == "000660")
        .expect("fixture has 000660");
    assert!(matches!(
        aggregator.push(other, other.occurred_at_ns()),
        Err(ProviderError::InstrumentMismatch { .. })
    ));
}

#[test]
fn a_trade_lifted_from_a_frame_keeps_its_typed_fields() {
    let trade = &fixture_trades()[0];
    assert_eq!(trade.instrument_id().as_str(), "005930");
    assert_eq!(trade.market(), MarketId::Kr);
    assert_eq!(trade.price(), won(70_000));
    assert_eq!(trade.size(), won(12));
    assert_eq!(trade.occurred_at_ns(), OPEN_NS);
}

#[test]
fn a_zero_size_print_is_not_a_trade() {
    assert!(matches!(
        Trade::new(
            InstrumentId::new("005930").expect("id"),
            MarketId::Kr,
            won(70_000),
            won(0),
            OPEN_NS,
        ),
        Err(ProviderError::NonPositive {
            what: "trade size",
            ..
        })
    ));
}

// --- turnover across venue scales ------------------------------------------

/// KRX: whole won against integer shares. `70 000 x 12 + 70 010 x 8 +
/// 69 990 x 20 = 2 799 880`, at price scale 0.
#[test]
fn turnover_on_a_whole_won_venue_stays_at_scale_zero() {
    let mut aggregator = m1();
    for trade in samsung_trades() {
        aggregator
            .push(&trade, trade.occurred_at_ns())
            .expect("push");
    }
    let events = aggregator.close_until(OPEN_NS + 60 * NS).expect("close");
    let bar = finalized(&events[0]);
    let turnover = bar.turnover().expect("traded");
    assert_eq!(turnover, won(2_799_880));
    assert_eq!(
        turnover.scale(),
        KRX_PRICE_SCALE,
        "turnover is at the price scale"
    );
    assert_eq!(bar.volume().expect("traded").scale(), 0, "sizes are counts");
}

/// The overseas feed: a `ZDIV` price scale against integer share counts. This
/// is the case that used to fail outright with `InconsistentScale`, so the
/// first overseas print could never build a bar.
#[test]
fn turnover_on_a_decimal_priced_venue_uses_the_price_scale() {
    // 2026-09-21 14:00:00Z = 10:00 ET, inside US continuous matching.
    const US_REGULAR_NS: i64 = 1_789_999_200 * NS;
    let us_rules = SessionRules {
        policy: SessionPolicy::RegularOnly,
        session: SessionContext {
            hours: None,
            market: MarketId::Us,
            is_trading_day: true,
            early_close: false,
        },
    };

    for (price_scale, price_raw, size, expected_turnover) in [
        // 193.45 x 100 = 19_345.00 -> raw 1_934_500 at scale 2
        (2u8, 19_345i64, 100i64, 1_934_500i64),
        // 1.2345 x 7 = 8.6415 -> raw 86_415 at scale 4
        (4, 12_345, 7, 86_415),
    ] {
        let mut aggregator =
            TickAggregator::new(Timeframe::M1, GRACE_NS, 60 * NS, price_scale, us_rules)
                .expect("M1");
        let trade = Trade::new(
            InstrumentId::new("DNASAAPL").expect("id"),
            MarketId::Us,
            Fixed::new(price_raw, price_scale).expect("price scale"),
            Fixed::new(size, 0).expect("integer share count"),
            US_REGULAR_NS,
        )
        .expect("a decimal price against an integer size is a normal trade");
        aggregator
            .push(&trade, US_REGULAR_NS)
            .expect("an overseas print must build a bar");
        let events = aggregator
            .close_until(US_REGULAR_NS + 60 * NS)
            .expect("close");
        let bar = finalized(&events[0]);
        assert_eq!(bar.status(), BarStatus::Traded);
        assert_eq!(
            bar.turnover(),
            Some(Fixed::new(expected_turnover, price_scale).expect("turnover scale")),
            "turnover is priced at ZDIV {price_scale}, not at the size scale"
        );
        assert_eq!(
            bar.volume(),
            Some(Fixed::new(size, 0).expect("count")),
            "volume stays an integer count"
        );
    }
}

#[test]
fn a_turnover_that_leaves_i64_is_refused_rather_than_wrapped() {
    let mut aggregator = m1();
    let huge = Trade::new(
        InstrumentId::new("005930").expect("id"),
        MarketId::Kr,
        won(i64::MAX),
        won(2),
        OPEN_NS,
    )
    .expect("both are positive");
    assert!(
        matches!(
            aggregator.push(&huge, OPEN_NS),
            Err(ProviderError::Overflow("turnover"))
        ),
        "a wrapped turnover would look like a plausible number"
    );
}

// --- adversarial review counterexamples ------------------------------------

/// Review case 1: a batch of delayed frames arrives at once. The ingest clock
/// jumps, but the market was silent — liveness must not be forged from the
/// arrival instant.
#[test]
fn review_delayed_delivery_does_not_forge_no_trade() {
    let mut aggregator = s1();
    let mut events = Vec::new();
    // One print at 09:30:00, received on time.
    events.extend(
        aggregator
            .push(&synthetic(70_000, 10, OPEN_NS), OPEN_NS)
            .expect("push"),
    );
    // Ten seconds later the transport delivers a single frame whose event time
    // is 09:30:01. Nothing proves the market was alive for 09:30:02..09:30:09.
    events.extend(
        aggregator
            .push(&synthetic(70_010, 5, OPEN_NS + NS), OPEN_NS + 10 * NS)
            .expect("push"),
    );
    events.extend(aggregator.close_until(OPEN_NS + 10 * NS).expect("close"));
    let statuses = statuses(&events);
    assert_eq!(statuses.len(), 10);
    assert_eq!(statuses[0], BarStatus::Traded);
    assert_eq!(statuses[1], BarStatus::Traded);
    assert!(
        statuses[2..].iter().all(|s| *s == BarStatus::Missing),
        "a late delivery must not turn an unobserved market into NO_TRADE: {statuses:?}"
    );
}

/// Review case 2: thirty seconds of silence inside a one-minute bar. The
/// minute is `MISSING`, not a quiet `NO_TRADE`.
#[test]
fn review_thirty_seconds_of_silence_makes_the_minute_missing() {
    // Heartbeat period 5s: a 30s silence is six periods of nothing.
    let mut aggregator =
        TickAggregator::new(Timeframe::M1, GRACE_NS, 5 * NS, KRX_PRICE_SCALE, rules()).expect("M1");
    aggregator
        .start_session(
            InstrumentId::new("005930").expect("id"),
            MarketId::Kr,
            OPEN_NS,
        )
        .expect("session opens");
    // Alive for the first 25 seconds of the minute...
    for step in 0..=5 {
        let at = OPEN_NS + step * 5 * NS;
        aggregator.heartbeat(at, at).expect("heartbeat");
    }
    // ...then 30 seconds of nothing, and a heartbeat in the next minute.
    let resume = OPEN_NS + 60 * NS;
    aggregator.heartbeat(resume, resume).expect("heartbeat");
    let events = aggregator.close_until(OPEN_NS + 60 * NS).expect("close");
    assert_eq!(statuses(&events), vec![BarStatus::Missing]);
    assert!(finalized(&events[0]).coverage_gap());
}

/// Review case 3: the market traded, but part of the interval was not
/// observed. The bar is `TRADED` **and** flagged, because its OHLCV is only
/// what we saw.
#[test]
fn review_a_traded_bar_that_overlapped_an_outage_is_flagged() {
    let mut aggregator =
        TickAggregator::new(Timeframe::M1, GRACE_NS, 5 * NS, KRX_PRICE_SCALE, rules()).expect("M1");
    aggregator
        .push(&synthetic(70_000, 10, OPEN_NS), OPEN_NS)
        .expect("push");
    // 40 seconds of silence inside the same minute, then another print.
    aggregator
        .push(&synthetic(70_500, 4, OPEN_NS + 40 * NS), OPEN_NS + 40 * NS)
        .expect("push");
    let events = aggregator.close_until(OPEN_NS + 60 * NS).expect("close");
    let bar = finalized(&events[0]);
    assert_eq!(bar.status(), BarStatus::Traded, "prints did land");
    assert!(
        bar.coverage_gap(),
        "but 40s of the minute were never observed"
    );
    assert_eq!(bar.volume(), Some(won(14)), "volume is what we saw");
}

/// Review case 4: a frame for the wrong instrument must not advance liveness
/// before it is rejected.
#[test]
fn review_a_rejected_frame_moves_no_clock() {
    let mut aggregator = s1();
    aggregator
        .push(&synthetic(70_000, 10, OPEN_NS), OPEN_NS)
        .expect("push");
    let before = aggregator.last_event_ns();
    assert_eq!(before, Some(OPEN_NS));

    let intruder = Trade::new(
        InstrumentId::new("000660").expect("id"),
        MarketId::Kr,
        won(210_000),
        won(3),
        OPEN_NS + 30 * NS,
    )
    .expect("trade");
    assert!(matches!(
        aggregator.push(&intruder, OPEN_NS + 30 * NS),
        Err(ProviderError::InstrumentMismatch { .. })
    ));
    assert_eq!(
        aggregator.last_event_ns(),
        before,
        "a rejected frame must not extend liveness"
    );

    // And the intervals it would have covered are still MISSING.
    let events = aggregator.close_until(OPEN_NS + 3 * NS).expect("close");
    assert_eq!(
        statuses(&events),
        vec![BarStatus::Traded, BarStatus::Missing, BarStatus::Missing]
    );
}

/// GPT-AUTO-CHECK-0003 P0-3: coverage is not retroactive. A session declared
/// at `t0` whose first signal only arrives at `t0 + 3s` has three unobserved
/// seconds, and they are `MISSING` — not a quiet, live market.
#[test]
fn a_delayed_first_signal_leaves_the_opening_intervals_missing() {
    let mut aggregator = s1();
    aggregator
        .start_session(
            InstrumentId::new("005930").expect("id"),
            MarketId::Kr,
            OPEN_NS,
        )
        .expect("session opens");
    // Nothing at all for three seconds, then a live feed.
    for second in 3..=6 {
        let at = OPEN_NS + second * NS;
        aggregator.heartbeat(at, at).expect("heartbeat");
    }
    let events = aggregator.close_until(OPEN_NS + 6 * NS).expect("close");
    assert_eq!(
        statuses(&events),
        vec![
            BarStatus::Missing,
            BarStatus::Missing,
            BarStatus::Missing,
            BarStatus::NoTrade,
            BarStatus::NoTrade,
            BarStatus::NoTrade
        ],
        "the three seconds before the first signal were never observed"
    );
    assert!(
        finalized(&events[0]).coverage_gap(),
        "and they are flagged as a coverage gap, not merely empty"
    );
    assert!(!finalized(&events[3]).coverage_gap());
}

/// A print in a session state the policy refuses never enters a bar.
#[test]
fn an_out_of_session_print_is_reported_and_never_aggregated() {
    let mut aggregator = m1();
    // 08:55 KST = KR opening auction; the aggregator runs RegularOnly.
    let auction_ns = SESSION_MIDNIGHT_NS + (8 * 3600 + 55 * 60 + 10) * NS;
    let events = aggregator
        .push(&synthetic(70_000, 10, auction_ns), auction_ns)
        .expect("push");
    assert_eq!(events.len(), 1);
    match &events[0] {
        BarEvent::OutsideSession {
            instrument_id,
            tf,
            occurred_at_ns,
            state,
            arrived_at_ns,
        } => {
            assert_eq!(instrument_id.as_str(), "005930");
            assert_eq!(*tf, Timeframe::M1);
            assert_eq!(*occurred_at_ns, auction_ns);
            assert_eq!(*state, SessionState::OpenAuction);
            assert_eq!(*arrived_at_ns, auction_ns);
        }
        other => panic!("expected OutsideSession, got {other:?}"),
    }
    assert_eq!(aggregator.excluded_by_policy(), 1);

    // The regular session then aggregates normally, and the auction print is
    // in no bar.
    let regular = SESSION_MIDNIGHT_NS + (9 * 3600 + 1) * NS;
    aggregator
        .push(&synthetic(71_000, 4, regular), regular)
        .expect("push");
    let closed = aggregator
        .close_until(SESSION_MIDNIGHT_NS + (9 * 3600 + 60) * NS)
        .expect("close");
    assert_eq!(closed.len(), 1);
    let bar = finalized(&closed[0]);
    assert_eq!(
        bar.volume(),
        Some(won(4)),
        "only the regular print is in it"
    );
    assert_eq!(bar.open(), Some(won(71_000)));
}

/// An interval whose label falls outside the policy emits no bar at all, and
/// is counted the way `stock_data::resample` counts an excluded source bar.
#[test]
fn out_of_session_intervals_emit_no_bar_and_are_counted() {
    let mut aggregator = m1();
    // First print at 15:19 (still continuous), then close past 15:25.
    let last_regular = SESSION_MIDNIGHT_NS + (15 * 3600 + 19 * 60 + 30) * NS;
    aggregator
        .push(&synthetic(70_000, 10, last_regular), last_regular)
        .expect("push");
    let events = aggregator
        .close_until(SESSION_MIDNIGHT_NS + (15 * 3600 + 25 * 60) * NS)
        .expect("close");
    // 15:19 is the only admitted minute; 15:20..15:24 are the closing auction.
    assert_eq!(statuses(&events), vec![BarStatus::Traded]);
    assert_eq!(
        aggregator.excluded_by_policy(),
        5,
        "15:20, 15:21, 15:22, 15:23 and 15:24 are CLOSE_AUCTION under RegularOnly"
    );
    assert_eq!(
        aggregator
            .rules()
            .session_state_at_ns(SESSION_MIDNIGHT_NS + (15 * 3600 + 22 * 60) * NS),
        SessionState::CloseAuction
    );
}

/// Review case 5: `close_until` carries market time. A frame delivered
/// afterwards with a smaller `now_ns` is late, not a backwards clock.
#[test]
fn review_a_late_push_after_close_until_is_late_not_a_clock_error() {
    let mut aggregator = s1();
    aggregator
        .push(&synthetic(70_000, 10, OPEN_NS), OPEN_NS)
        .expect("push");
    // Close using market time far ahead of anything we have ingested.
    let closed = aggregator.close_until(OPEN_NS + 5 * NS).expect("close");
    assert_eq!(closed.len(), 5);

    // Now a frame for the first second arrives; its ingest instant is only
    // 1s after the first push, way below the market time just used to close.
    let events = aggregator
        .push(&synthetic(70_030, 2, OPEN_NS + 100), OPEN_NS + NS)
        .expect("a late frame is not a clock fault");
    assert_eq!(events.len(), 1);
    match &events[0] {
        BarEvent::Revised(bar) => {
            assert_eq!(bar.interval_start_ns(), OPEN_NS);
            assert_eq!(bar.revision(), 1);
            assert_eq!(bar.volume(), Some(won(12)));
        }
        other => panic!("expected an in-grace revision, got {other:?}"),
    }
}
