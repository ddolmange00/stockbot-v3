//! `composition::liquidity_floor`: the inputs of the `STRATEGY.md` §2 KR
//! liquidity floor as the runner reads them — the anchor (the first session
//! of the latest completed session's month), the cross-section of a session
//! (the `D1` bar's own traded value, the cap as of the session with the KRX
//! daily board before the KIS value master) and the cutoff. The estimator is
//! `stock_strategy::universe`'s (its golden holds it to the legacy Python);
//! the expected floors here are that estimator over the cross-sections this
//! file builds, so what is tested is what reaches it.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use chrono::{Datelike, FixedOffset, NaiveDate, TimeZone};
use stock_data::calendar::{MarketCalendar, TradingDaySet};
use stock_data::resample::session_interval;
use stock_domain::arrow_schema::Timeframe;
use stock_domain::market::MarketId;
use stock_domain::numeric::Fixed;
use stock_domain::quality::Quality;
use stock_host::composition::BarStore;
use stock_host::composition::derive_reference::{
    REFERENCE_ADMISSION_DELAY_NS, ReferenceBook, ReferenceFact, ReferenceSource,
};
use stock_host::composition::liquidity_floor::{
    kr_floor, month_anchor, previous_session, session_cutoff,
};
use stock_provider::orchestrator::registry::ProviderId;
use stock_strategy::registry::capability::{CapabilityId, builtin};
use stock_strategy::universe::{
    CrossRow, FIXED_FLOOR_KRW, FloorBasis, LiquidityFloor, collect_samples, compute_liquidity_floor,
};
use stock_stream::facts::NormalizedFact;

const NS: i64 = 1_000_000_000;
/// Instruments: 600, so a session's cross-section clears the 500-row floor.
const WIDE: usize = 600;

fn date(text: &str) -> NaiveDate {
    text.parse().expect("date")
}

fn kst(day: NaiveDate, hour: u32, minute: u32) -> i64 {
    FixedOffset::east_opt(9 * 3600)
        .expect("KST")
        .from_local_datetime(&day.and_hms_opt(hour, minute, 0).expect("time"))
        .single()
        .expect("instant")
        .timestamp_nanos_opt()
        .expect("range")
}

fn calendar() -> Arc<dyn MarketCalendar + Send + Sync> {
    let (first, last) = (date("2026-06-01"), date("2026-12-31"));
    let mut open = BTreeSet::new();
    let mut day = first;
    while day <= last {
        if day.weekday().num_days_from_monday() < 5 {
            open.insert(day);
        }
        day = day.succ_opt().expect("next");
    }
    Arc::new(TradingDaySet::kr(open, (first, last), "floor-test-v1").expect("calendar"))
}

/// The sessions 2026-07-01 … 2026-10-02 the calendar holds, oldest first,
/// with their regular close (a special day's hours are the calendar's).
fn sessions_with_close() -> Vec<(NaiveDate, i64)> {
    let calendar = calendar();
    let mut out = Vec::new();
    let mut day = date("2026-07-01");
    while day <= date("2026-10-02") {
        if let Some(interval) =
            session_interval(Timeframe::D1, calendar.as_ref(), day).expect("calendar")
        {
            out.push((day, interval.end_ns));
        }
        day = day.succ_opt().expect("next");
    }
    out
}

/// [`sessions_with_close`]'s days.
fn sessions() -> Vec<NaiveDate> {
    sessions_with_close()
        .into_iter()
        .map(|(day, _)| day)
        .collect()
}

fn member(j: usize) -> String {
    format!("KRX:{j:06}")
}

/// Instrument `j`'s traded value on session `i`: (j + 1) × 1,000만 won,
/// 0.1 % more each session — the cap-eligible cohort's 0.6513 quantile sits
/// near 39억, inside the clamp.
fn turnover(j: usize, i: usize) -> i64 {
    (j as i64 + 1) * 10_000_000 * (1_000 + i as i64) / 1_000
}

/// The KRX daily board's cap: 500억 (under the 1,000억 floor) for `j % 3 ==
/// 0`, 2,000억 otherwise.
fn board_cap(j: usize) -> f64 {
    if j.is_multiple_of(3) { 5e10 } else { 2e11 }
}

/// A completed `D1` bar of `instrument` on `day`, its traded value
/// `turnover` (none = the provider reported none).
fn bar(instrument: &str, end: i64, turnover: Option<i64>) -> NormalizedFact {
    let p = |raw: i64| Fixed::new(raw, 0).expect("price");
    let mut values = BTreeMap::from([
        ("open".into(), p(10_000)),
        ("high".into(), p(10_100)),
        ("low".into(), p(9_900)),
        ("close".into(), p(10_000)),
        ("volume".into(), p(1_000)),
    ]);
    if let Some(turnover) = turnover {
        values.insert("turnover".into(), p(turnover));
    }
    NormalizedFact {
        provider: ProviderId::new("KRX_DAILY").expect("provider"),
        route: "kr-daily".into(),
        instrument: instrument.into(),
        market: MarketId::Kr,
        occurred_at_ns: end,
        available_at_ns: end,
        ingested_at_ns: end + NS,
        revision: 0,
        quality: Quality::Healthy,
        values,
        codes: BTreeMap::new(),
        flags: BTreeMap::new(),
    }
}

/// `WIDE` instruments over [`sessions`]; instruments in `untraded` report no
/// traded value.
fn store(untraded: &BTreeSet<usize>) -> BarStore {
    let mut store = BarStore::from_capabilities(&builtin())
        .with_calendar(calendar())
        .expect("calendar");
    let d1 = CapabilityId("OHLCV.D1".into());
    let all = sessions_with_close();
    for j in 0..WIDE {
        let id = member(j);
        for (i, (_, end)) in all.iter().enumerate() {
            let value = (!untraded.contains(&j)).then(|| turnover(j, i));
            let fact = bar(&id, *end, value);
            let at = fact.ingested_at_ns;
            store.admit(&d1, &fact, at).expect("admitted");
        }
    }
    store
}

/// The KRX daily board's cap of every instrument on every session (knowable
/// at its close plus the admission delay), and one KIS value master snapshot
/// that says 2,000억 for everyone — read only where the board has no row.
fn references() -> ReferenceBook {
    let closes: BTreeMap<NaiveDate, i64> = sessions_with_close().into_iter().collect();
    let fact = |source, as_of: NaiveDate, cap: f64| ReferenceFact {
        source,
        as_of,
        revision: 0,
        knowable_ns: closes[&as_of] + REFERENCE_ADMISSION_DELAY_NS,
        sector: None,
        market_cap: Some(cap),
    };
    let mut rows = Vec::new();
    let all = sessions();
    for j in 0..WIDE {
        rows.push((
            MarketId::Kr,
            member(j),
            fact(ReferenceSource::KisValueMaster, all[0], 2e11),
        ));
        for day in &all {
            rows.push((
                MarketId::Kr,
                member(j),
                fact(ReferenceSource::KrxOpenapiDaily, *day, board_cap(j)),
            ));
        }
    }
    ReferenceBook::from_rows(rows)
}

/// The estimator over the cross-sections this file builds, sessions newest
/// first from `anchor`, of the instruments in `universe` (`untraded` without
/// a traded value), each session's rows present when `present(day)`.
fn expected(
    anchor: NaiveDate,
    universe: usize,
    untraded: &BTreeSet<usize>,
    present: impl Fn(NaiveDate) -> bool,
) -> LiquidityFloor {
    let all = sessions();
    let calendar = calendar();
    let mut newest_first = Vec::new();
    let mut day = Some(anchor);
    while let Some(current) = day {
        if newest_first.len() == 60 {
            break;
        }
        let rows: Vec<CrossRow> = match all.iter().position(|d| *d == current) {
            Some(i) if present(current) => (0..universe)
                .map(|j| CrossRow {
                    turnover: (!untraded.contains(&j)).then(|| turnover(j, i) as f64),
                    market_cap: Some(board_cap(j)),
                })
                .collect(),
            _ => Vec::new(),
        };
        newest_first.push((current, rows));
        day = previous_session(calendar.as_ref(), current);
    }
    let (samples, skipped) = collect_samples(newest_first);
    compute_liquidity_floor(&samples, skipped)
}

fn ids(n: usize) -> Vec<String> {
    (0..n).map(member).collect()
}

#[test]
fn the_anchor_is_the_first_session_of_the_latest_sessions_month() {
    let calendar = calendar();
    let calendar = calendar.as_ref();
    assert_eq!(
        month_anchor(calendar, date("2026-10-02")),
        Some(date("2026-10-01"))
    );
    assert_eq!(
        month_anchor(calendar, date("2026-10-01")),
        Some(date("2026-10-01"))
    );
    assert_eq!(
        month_anchor(calendar, date("2026-09-30")),
        Some(date("2026-09-01"))
    );
    // 2026-11-01 is a Sunday: the month's first session is Monday the 2nd.
    assert_eq!(
        month_anchor(calendar, date("2026-11-03")),
        Some(date("2026-11-02"))
    );
    // A day the calendar does not know.
    assert_eq!(month_anchor(calendar, date("2027-01-05")), None);
    assert_eq!(
        previous_session(calendar, date("2026-10-05")),
        Some(date("2026-10-02"))
    );
    assert_eq!(
        session_cutoff(calendar, date("2026-10-05")),
        Some(kst(date("2026-10-05"), 9, 0))
    );
    assert_eq!(session_cutoff(calendar, date("2026-10-03")), None);
}

/// The floor of a session read after its month's first session is the
/// estimator over the twenty usable sessions ending there; its cohort is the
/// board's cap-eligible instruments — the value master's 2,000억 for the
/// others is not read while the board states a cap.
#[test]
fn the_floor_reads_the_month_anchors_window_and_the_boards_caps_first() {
    let bars = store(&BTreeSet::new());
    let refs = references();
    let calendar = calendar();
    let universe = ids(WIDE);
    let universe: Vec<&str> = universe.iter().map(String::as_str).collect();
    let late = kst(date("2026-12-01"), 9, 0);

    let october = kr_floor(
        &bars,
        &refs,
        calendar.as_ref(),
        &universe,
        date("2026-10-02"),
        late,
    );
    let want = expected(date("2026-10-01"), WIDE, &BTreeSet::new(), |_| true);
    assert_eq!(october.anchor, Some(date("2026-10-01")));
    assert_eq!(october.latest, date("2026-10-02"));
    assert_eq!(october.cutoff_ns, late);
    assert_eq!(october.instruments, WIDE);
    assert_eq!(october.rule, "kr_liquidity_floor.legacy.2026-09-06");
    assert_eq!(october.floor, want);
    assert_eq!(october.floor.basis, FloorBasis::QuantileRecalibrated);
    assert_eq!(october.floor.sample_sessions, 20);
    assert_eq!(october.floor.sample_last, Some(date("2026-10-01")));
    // 400 of the 600: the board's cap-eligible ones.
    assert_eq!(october.floor.cohort_median, Some(400.0));
    assert!(october.floor.value_krw > 1e9 && october.floor.value_krw < FIXED_FLOOR_KRW);

    // The last session of September reads September's anchor.
    let september = kr_floor(
        &bars,
        &refs,
        calendar.as_ref(),
        &universe,
        date("2026-09-30"),
        late,
    );
    assert_eq!(september.anchor, Some(date("2026-09-01")));
    assert_eq!(
        september.floor,
        expected(date("2026-09-01"), WIDE, &BTreeSet::new(), |_| true)
    );
    assert_eq!(september.floor.sample_last, Some(date("2026-09-01")));
    assert_ne!(september.floor.value_krw, october.floor.value_krw);
}

/// A bar without its own traded value is out of the cohort — never
/// `close × volume`.
#[test]
fn a_bar_without_its_traded_value_is_not_in_the_cohort() {
    let untraded: BTreeSet<usize> = (500..WIDE).collect();
    let bars = store(&untraded);
    let refs = references();
    let calendar = calendar();
    let universe = ids(WIDE);
    let universe: Vec<&str> = universe.iter().map(String::as_str).collect();
    let reading = kr_floor(
        &bars,
        &refs,
        calendar.as_ref(),
        &universe,
        date("2026-10-02"),
        kst(date("2026-12-01"), 9, 0),
    );
    assert_eq!(
        reading.floor,
        expected(date("2026-10-01"), WIDE, &untraded, |_| true)
    );
    // 400 eligible less the 67 of 500..600 (j % 3 != 0).
    assert_eq!(reading.floor.cohort_median, Some(333.0));
}

/// Only what is knowable at the cutoff: read before the anchor session's
/// bars, the anchor session has no cross-section and is skipped — the window
/// ends the session before.
#[test]
fn the_cutoff_keeps_what_was_knowable() {
    let bars = store(&BTreeSet::new());
    let refs = references();
    let calendar = calendar();
    let universe = ids(WIDE);
    let universe: Vec<&str> = universe.iter().map(String::as_str).collect();
    let before_close = kst(date("2026-10-01"), 15, 0);
    let reading = kr_floor(
        &bars,
        &refs,
        calendar.as_ref(),
        &universe,
        date("2026-10-02"),
        before_close,
    );
    let want = expected(date("2026-10-01"), WIDE, &BTreeSet::new(), |day| {
        day != date("2026-10-01")
    });
    assert_eq!(reading.floor, want);
    assert_eq!(reading.floor.skipped_sessions, 1);
    assert_eq!(reading.floor.sample_last, Some(date("2026-09-30")));
}

/// Fewer than 500 instruments a session: every session is skipped, and the
/// floor is the fixed 50억, saying so.
#[test]
fn a_narrow_universe_is_the_fixed_fallback() {
    let bars = store(&BTreeSet::new());
    let refs = references();
    let calendar = calendar();
    let universe = ids(400);
    let universe: Vec<&str> = universe.iter().map(String::as_str).collect();
    let reading = kr_floor(
        &bars,
        &refs,
        calendar.as_ref(),
        &universe,
        date("2026-10-02"),
        kst(date("2026-12-01"), 9, 0),
    );
    assert_eq!(reading.instruments, 400);
    assert_eq!(reading.floor.basis, FloorBasis::FixedFallback);
    assert_eq!(reading.floor.value_krw, FIXED_FLOOR_KRW);
    assert_eq!(reading.floor.sample_sessions, 0);
    assert_eq!(reading.floor.skipped_sessions, 60);
    assert_eq!(reading.floor.raw_quantile_krw, None);
}
