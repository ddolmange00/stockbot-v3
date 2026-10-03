//! `composition::derive_grade`: the daily screen and the KR RS cross-section
//! behind the §3-3 grade of an S04 candidate, read from a [`BarStore`] at a
//! decision instant — knowable completed daily bars only.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use chrono::{Datelike, FixedOffset, NaiveDate, TimeZone};
use stock_data::calendar::{MarketCalendar, TradingDaySet};
use stock_data::quant::candidate_grade::Grade;
use stock_data::screen::trend_template::TrendTemplateGrade;
use stock_domain::market::MarketId;
use stock_domain::numeric::Fixed;
use stock_domain::quality::Quality;
use stock_host::composition::BarStore;
use stock_host::composition::derive_grade::GradeBook;
use stock_provider::orchestrator::registry::ProviderId;
use stock_strategy::candidate_grade::{FactorReading, RsReading, ZoneReading, grade_candidate};
use stock_strategy::registry::capability::{CapabilityId, builtin};
use stock_strategy::swing_ladder::StarterGrade;
use stock_stream::facts::NormalizedFact;

const NS: i64 = 1_000_000_000;
const LEADER: &str = "KRX:000001";
const MEMBERS: usize = 24;

fn date(text: &str) -> NaiveDate {
    text.parse().expect("date")
}

fn close_of(day: NaiveDate) -> i64 {
    FixedOffset::east_opt(9 * 3600)
        .expect("KST")
        .from_local_datetime(&day.and_hms_opt(15, 30, 0).expect("15:30"))
        .single()
        .expect("instant")
        .timestamp_nanos_opt()
        .expect("range")
}

fn calendar() -> Arc<dyn MarketCalendar + Send + Sync> {
    let (first, last) = (date("2025-01-02"), date("2026-03-31"));
    let mut open = BTreeSet::new();
    let mut day = first;
    while day <= last {
        if day.weekday().num_days_from_monday() < 5 {
            open.insert(day);
        }
        day = day.succ_opt().expect("next");
    }
    Arc::new(TradingDaySet::kr(open, (first, last), "grade-test-v1").expect("calendar"))
}

fn fact(instrument: &str, end_ns: i64, close: i64, volume: i64) -> NormalizedFact {
    let p = |raw: i64| Fixed::new(raw, 0).expect("price");
    NormalizedFact {
        provider: ProviderId::new("KIS_WS").expect("provider"),
        route: "kr-daily".into(),
        instrument: instrument.into(),
        market: MarketId::Kr,
        occurred_at_ns: end_ns,
        available_at_ns: end_ns,
        ingested_at_ns: end_ns + NS,
        revision: 0,
        quality: Quality::Healthy,
        values: BTreeMap::from([
            ("open".into(), p(close)),
            ("high".into(), p(close + close / 100)),
            ("low".into(), p(close - close / 100)),
            ("close".into(), p(close)),
            ("volume".into(), Fixed::new(volume, 0).expect("count")),
        ]),
        codes: BTreeMap::new(),
        flags: BTreeMap::new(),
    }
}

fn member(index: usize) -> String {
    format!("KRX:{index:06}")
}

/// `MEMBERS` instruments over 270 sessions: the leader climbs steadily with a
/// shallow late dip, the others drift from −20 to +25 won a session.
fn store() -> (BarStore, Vec<i64>) {
    let mut store = BarStore::from_capabilities(&builtin())
        .with_calendar(calendar())
        .expect("calendar");
    let d1 = CapabilityId("OHLCV.D1".into());
    let mut closes = Vec::new();
    let mut day = date("2025-01-02");
    while closes.len() < 270 {
        let end = close_of(day);
        if store
            .admit(&d1, &fact(LEADER, end, 10_000, 1), end + NS)
            .is_ok()
        {
            closes.push(end);
        }
        day = day.succ_opt().expect("next");
    }
    // Start over with the real series on the accepted sessions.
    let mut store = BarStore::from_capabilities(&builtin())
        .with_calendar(calendar())
        .expect("calendar");
    for index in 1..=MEMBERS {
        let id = member(index);
        for (i, end) in closes.iter().enumerate() {
            let i = i as i64;
            let close = if id == LEADER {
                10_000 + 60 * i - if i > 260 { 40 * (i - 260) } else { 0 }
            } else {
                10_000 + (index as i64 % 10 - 4) * 5 * i + (i % 3) * 7
            };
            let volume = 2_000_000 + 100 * index as i64 + if i == 269 { 3_000_000 } else { 0 };
            store
                .admit(&d1, &fact(&id, *end, close, volume), end + NS)
                .expect("admitted");
        }
    }
    (store, closes)
}

#[test]
fn the_leader_screens_rated_in_its_market_cross_section() {
    let (bars, closes) = store();
    let ids: Vec<String> = (1..=MEMBERS).map(member).collect();
    let universe = || ids.iter().map(String::as_str).collect::<Vec<_>>();
    let now = closes[269] + 2 * NS;
    let mut book = GradeBook::default();
    let screen = book
        .screen(&bars, LEADER, MarketId::Kr, &universe, None, now)
        .expect("a knowable daily bar");
    assert_eq!(screen.close, (10_000 + 60 * 269 - 40 * 9) as f64);
    assert!(screen.screener_layer);
    assert_eq!(
        screen.trend_template.map(|t| t.grade),
        Some(TrendTemplateGrade::Pass)
    );
    let RsReading::Rated { rating, pool } = screen.rs else {
        panic!("rated: {:?}", screen.rs)
    };
    assert_eq!(pool, MEMBERS);
    assert!(rating.is_leader && rating.rating == 99, "{rating:?}");
    // The scan bar: the as-of bar's volume against the 20 before it.
    let base = 2_000_000.0 + 100.0;
    assert_eq!(
        screen.scan.map(|s| s.rvol),
        Some((base + 3_000_000.0) / base)
    );
    // 270 sessions: the engine layer ran; the residual momentum needs ~401
    // sessions and no benchmark was named, so its map is open, not "unrated".
    let engines = screen.engines.as_ref().expect("engines");
    assert!(
        matches!(engines.support_zone, ZoneReading::Decided { .. }),
        "{engines:?}"
    );
    assert!(matches!(screen.residual, FactorReading::NoMap { .. }));

    // SEPA_STAGE2 (template PASS ∧ RS leader) with a strong playbook: A, and
    // a §5-2 source.
    let report = grade_candidate(&screen, Some(screen.close * 1.01), None);
    assert_eq!(report.grade, Grade::A, "{report:#?}");
    assert_eq!(report.starter_grade(), Some(StarterGrade::A));
    assert_eq!(report.source_eligible, Some(true));
    assert!(
        report
            .source_tags
            .contains(&"SCREENER_SEPA_STAGE2".to_owned())
    );

    // The same instant again is the cached answer.
    assert_eq!(
        book.screen(&bars, LEADER, MarketId::Kr, &universe, None, now),
        Some(screen)
    );
}

#[test]
fn a_bar_not_yet_knowable_is_not_read() {
    let (bars, closes) = store();
    let ids: Vec<String> = (1..=MEMBERS).map(member).collect();
    let universe = || ids.iter().map(String::as_str).collect::<Vec<_>>();
    let mut book = GradeBook::default();
    // Before the last session's bar is available: the screen is as of the
    // session before it, and every member's latest knowable bar is that one.
    let before = closes[269] - NS;
    let screen = book
        .screen(&bars, LEADER, MarketId::Kr, &universe, None, before)
        .expect("earlier bars");
    let last = bars
        .completed(LEADER, stock_domain::arrow_schema::Timeframe::D1)
        .map(|b| b.bar.ts_ns())
        .collect::<Vec<_>>();
    assert_eq!(screen.as_of_bar_ns, last[last.len() - 2]);
    // The members' latest bar is the unknowable one, so no member shares the
    // as-of session: no cross-section, never a fabricated rating.
    assert!(
        matches!(screen.rs, RsReading::NoMap { .. }),
        "{:?}",
        screen.rs
    );
    // Nothing knowable at all: no screen.
    assert_eq!(
        book.screen(&bars, LEADER, MarketId::Kr, &universe, None, closes[0] - NS),
        None
    );
}

#[test]
fn a_thin_market_has_no_map_and_us_has_the_same_layer() {
    let (bars, closes) = store();
    let few: Vec<String> = (1..=5).map(member).collect();
    let universe = || few.iter().map(String::as_str).collect::<Vec<_>>();
    let now = closes[269] + 2 * NS;
    let mut book = GradeBook::default();
    let screen = book
        .screen(&bars, LEADER, MarketId::Kr, &universe, None, now)
        .expect("screen");
    assert!(matches!(screen.rs, RsReading::NoMap { .. }));
    let report = grade_candidate(&screen, Some(screen.close), None);
    assert_ne!(report.grade, Grade::A);
    assert_eq!(
        report.starter_grade(),
        None,
        "the missing axes could lift it"
    );

    // US runs the same RS and screener layer (대표님 2026-09-26 "US 동일
    // 깊이"); its pool rule is the legacy US liquidity panel (close ≥ $1,
    // 20-session mean close × volume ≥ $10M), here every member.
    let ids: Vec<String> = (1..=MEMBERS).map(member).collect();
    let all = || ids.iter().map(String::as_str).collect::<Vec<_>>();
    let us = GradeBook::default()
        .screen(&bars, LEADER, MarketId::Us, &all, None, now)
        .expect("screen");
    assert!(us.screener_layer);
    let RsReading::Rated { rating, pool } = us.rs else {
        panic!("rated: {:?}", us.rs)
    };
    assert_eq!(pool, MEMBERS);
    assert!(rating.is_leader);
    // No KRX price limit: the limit-up tags are undecided, never absent.
    let engines = us.engines.as_ref().expect("engines");
    assert!(engines.undecided.iter().any(|t| t == "LIMIT_UP_FAR"));
    let report = grade_candidate(&us, Some(us.close * 1.01), None);
    assert!(
        report
            .source_tags
            .contains(&"SCREENER_SEPA_STAGE2".to_owned())
    );
}
