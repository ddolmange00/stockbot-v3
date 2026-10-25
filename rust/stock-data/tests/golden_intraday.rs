//! Golden (S-4b, `WAVE4_CONTRACT` C3, C7, C12): regular-session accumulation,
//! session time and the RVOL pace — `stock_data::intraday`.
//!
//! Three tiers:
//!
//! 1. **Python parity** — `fixtures/intraday_parity.json` holds the answers of
//!    `session_elapsed_frac` / `compute_rvol_pace` (`intraday_signals.py`), of
//!    the X-1 `tick_rvol` source `KisIndicatorFeed.get_rvol` (the two agree —
//!    the generator asserts it) and of the cold-start `RvolBandClassifier`,
//!    written by `fixtures/gen_intraday_parity.py` (repository venv,
//!    2026-09-24). Legacy floats are rounded as CPython `round(x, 4)` rounds.
//! 2. **Boundaries** — continuous matching's first and last admitted second
//!    and the first refused one, a new session's reset, the 0.05 floor, the
//!    rounding ties, the band edges; session time across nights, a weekend,
//!    Chuseok, a US early close and both 2026 DST changes, all hand-computed.
//! 3. **Malformed / refused** — out-of-order bars, an unknown date, a mixed
//!    scale, another market's calendar, overflow; each an `Err` (accumulator
//!    left untouched) or `None`, never a substituted zero.
//!
//! Calendars: the KR table is the XKRX answer measured on 2026-09-20 for
//! 2026-09-14..=2026-09-30 (`golden_calendar.rs::kr_september_2026`: weekends
//! and Chuseok 09-24/25 closed); the US calendar is the NYSE rule calendar.

use std::collections::BTreeSet;

use chrono::{NaiveDate, NaiveDateTime, TimeZone};
use chrono_tz::Tz;
use serde::Deserialize;
use stock_data::bar::Bar;
use stock_data::calendar::{MarketCalendar, TradingDaySet, UsRuleCalendar, market_tz};
use stock_data::error::KernelError;
use stock_data::intraday::SessionAdmission::{Admitted, Excluded};
use stock_data::intraday::{
    ELAPSED_FRACTION_FLOOR_BP, RVOL_BANDS_COLD_START, RVOL_SCALE, RvolBand, RvolBands,
    SessionAccumulator, SessionFraction, profile_at, regular_session_totals, rvol_band, rvol_pace,
    session_budget_end_ns, session_elapsed_fraction, session_elapsed_ns,
};
use stock_data::resample::{
    SessionInterval, SessionPolicy, SessionResampleSpec, resample_sessions,
};
use stock_domain::arrow_schema::Timeframe;
use stock_domain::market::MarketId;
use stock_domain::numeric::Fixed;

const FIXTURE: &str = include_str!("fixtures/intraday_parity.json");

const NS_PER_SEC: i64 = 1_000_000_000;
const NS_PER_MIN: i64 = 60 * NS_PER_SEC;
/// A full KR or US regular session.
const SESSION_NS: i64 = 390 * NS_PER_MIN;

// ── fixture helpers ─────────────────────────────────────────────────────────

fn date(day: &str) -> NaiveDate {
    NaiveDate::parse_from_str(day, "%Y-%m-%d").expect("fixture date")
}

/// Exchange-local wall clock → UTC ns, through the zone table (DST included).
fn local(tz: Tz, day: &str, hour: u32, minute: u32, second: u32) -> i64 {
    let naive = date(day)
        .and_hms_opt(hour, minute, second)
        .expect("fixture time");
    tz.from_local_datetime(&naive)
        .single()
        .expect("unambiguous local time")
        .timestamp_nanos_opt()
        .expect("representable")
}

fn kst(day: &str, hour: u32, minute: u32, second: u32) -> i64 {
    local(market_tz(MarketId::Kr), day, hour, minute, second)
}

fn et(day: &str, hour: u32, minute: u32, second: u32) -> i64 {
    local(market_tz(MarketId::Us), day, hour, minute, second)
}

/// `"2026-09-22T10:00:00"` in KST → UTC ns.
fn kst_stamp(stamp: &str) -> i64 {
    let naive = NaiveDateTime::parse_from_str(stamp, "%Y-%m-%dT%H:%M:%S").expect("fixture stamp");
    market_tz(MarketId::Kr)
        .from_local_datetime(&naive)
        .single()
        .expect("KST has no DST")
        .timestamp_nanos_opt()
        .expect("representable")
}

/// XKRX, 2026-09-14..=2026-09-30: weekends and Chuseok (09-24, 09-25) closed.
fn kr() -> TradingDaySet {
    let open = [
        "2026-09-14",
        "2026-09-15",
        "2026-09-16",
        "2026-09-17",
        "2026-09-18",
        "2026-09-21",
        "2026-09-22",
        "2026-09-23",
        "2026-09-28",
        "2026-09-29",
        "2026-09-30",
    ]
    .map(date);
    TradingDaySet::kr(
        open.into_iter().collect::<BTreeSet<_>>(),
        (date("2026-09-14"), date("2026-09-30")),
        "xkrx@2026-09-20",
    )
    .expect("fixture table")
}

fn nyse() -> UsRuleCalendar {
    UsRuleCalendar::nyse("nyse-golden-v1").expect("NYSE rules")
}

fn fx(raw: i64, scale: u8) -> Fixed {
    Fixed::new(raw, scale).expect("in-contract scale")
}

/// A flat bar at `price` (scale 0) with `volume` and optional turnover.
fn bar(ts_ns: i64, price: i64, volume: i64, turnover: Option<i64>) -> Bar {
    let px = fx(price, 0);
    Bar::with_turnover(ts_ns, px, px, px, px, volume, turnover).expect("valid bar")
}

/// A bar whose turnover is exactly `price × volume`.
fn traded(ts_ns: i64, price: i64, volume: i64) -> Bar {
    bar(ts_ns, price, volume, Some(price * volume))
}

fn kr_s1() -> SessionAccumulator {
    SessionAccumulator::new(MarketId::Kr, Timeframe::S1).expect("S1 accumulates")
}

fn fraction_at(at_ns: i64) -> SessionFraction {
    session_elapsed_fraction(&kr(), MarketId::Kr, at_ns).expect("a KR trading day")
}

fn minutes(fraction: SessionFraction) -> (i64, i64) {
    (fraction.elapsed_ns(), fraction.length_ns())
}

#[test]
fn delayed_open_uses_shorter_session_in_volume_pace_and_excludes_pre_open() {
    use stock_data::calendar::{LocalMinute, SessionHours};
    let mut hours = SessionHours::standard(MarketId::Kr, false);
    hours.open_auction = LocalMinute::new(9, 50).unwrap();
    hours.regular_open = LocalMinute::new(10, 0).unwrap();
    let cal = kr()
        .with_session_hours(std::collections::BTreeMap::from([(
            date("2026-09-22"),
            hours,
        )]))
        .unwrap();
    let mut acc = kr_s1();
    assert_eq!(
        acc.push(&traded(kst("2026-09-22", 9, 59, 0), 10_000, 999), &cal)
            .unwrap(),
        Excluded
    );
    assert_eq!(
        acc.push(&traded(kst("2026-09-22", 10, 0, 0), 10_000, 100), &cal)
            .unwrap(),
        Admitted
    );
    let fraction =
        session_elapsed_fraction(&cal, MarketId::Kr, kst("2026-09-22", 12, 45, 0)).unwrap();
    assert_eq!(minutes(fraction), (165 * NS_PER_MIN, 330 * NS_PER_MIN));
    assert_eq!(fraction.session_start_ns(), kst("2026-09-22", 10, 0, 0));
}

// ── 1. Python parity ────────────────────────────────────────────────────────

#[derive(Deserialize)]
struct Parity {
    session_minutes: i64,
    elapsed_fraction: Vec<FractionCase>,
    rvol_pace: Vec<PaceCase>,
    rvol_band: Vec<BandCase>,
}

#[derive(Deserialize)]
struct FractionCase {
    kst: String,
    kind: String,
    legacy: Option<f64>,
}

#[derive(Deserialize)]
struct PaceCase {
    kst: String,
    volume: i64,
    avg_volume_20: Fixed,
    legacy: f64,
    expected: Fixed,
    note: String,
}

#[derive(Deserialize)]
struct BandCase {
    raw_rvol: Option<f64>,
    rvol: Option<Fixed>,
    legacy: String,
}

fn parity() -> Parity {
    serde_json::from_str(FIXTURE).expect("fixture parses")
}

/// Per instant kind, what the exact fraction owes the legacy one:
/// * `in_session` — the same value (the legacy numerator is whole minutes);
/// * `open_minute` / `sub_minute` — the exact elapsed time, which the legacy
///   truncates to its minute (and lifts to one minute at 09:00);
/// * `pre_open` / `post_close` — legacy `None` ("do not normalize"); here `0`
///   before the open and the whole session after the close;
/// * `closed_day` — no session either way.
#[test]
fn elapsed_fraction_matches_the_legacy_clock() {
    let parity = parity();
    assert_eq!(parity.session_minutes * NS_PER_MIN, SESSION_NS);
    let open_of = |stamp: &str| kst_stamp(&format!("{}T09:00:00", &stamp[..10]));
    assert_eq!(parity.elapsed_fraction.len(), 19);
    for case in &parity.elapsed_fraction {
        let at = kst_stamp(&case.kst);
        let rust = session_elapsed_fraction(&kr(), MarketId::Kr, at);
        match case.kind.as_str() {
            "in_session" => {
                let rust = rust.expect("in session");
                let legacy = case.legacy.expect("legacy fraction");
                assert_eq!(rust.length_ns(), SESSION_NS, "{}", case.kst);
                let exact = rust.elapsed_ns() as f64 / rust.length_ns() as f64;
                assert!((exact - legacy).abs() < 1e-12, "{}", case.kst);
            }
            "open_minute" | "sub_minute" => {
                let rust = rust.expect("in session");
                let legacy_minutes = (case.legacy.expect("legacy") * 390.0).round() as i64;
                assert_eq!(rust.elapsed_ns(), at - open_of(&case.kst), "{}", case.kst);
                let truncated = (rust.elapsed_ns() / NS_PER_MIN).max(1);
                assert_eq!(legacy_minutes, truncated, "{}", case.kst);
            }
            "pre_open" => {
                assert_eq!(case.legacy, None);
                assert_eq!(minutes(rust.expect("a trading day")), (0, SESSION_NS));
            }
            "post_close" => {
                assert_eq!(case.legacy, None);
                assert_eq!(
                    minutes(rust.expect("a trading day")),
                    (SESSION_NS, SESSION_NS)
                );
            }
            "closed_day" => {
                assert_eq!(case.legacy, None);
                assert_eq!(rust, None, "{}", case.kst);
            }
            other => panic!("unknown fixture kind {other}"),
        }
    }
}

#[test]
fn rvol_pace_matches_the_legacy_float_rounded_half_even() {
    let cases = parity().rvol_pace;
    assert_eq!(cases.len(), 14);
    for case in &cases {
        let fraction = session_elapsed_fraction(&kr(), MarketId::Kr, kst_stamp(&case.kst));
        let pace = rvol_pace(Some(fx(case.volume, 0)), Some(case.avg_volume_20), fraction)
            .expect("well formed")
            .expect("every input present");
        assert_eq!(pace, case.expected, "{}: {}", case.kst, case.note);
        // The legacy float is within half a unit of the fourth decimal (exactly
        // half at a tie), give or take the float's own representation error.
        let rust = pace.raw() as f64 / 10_000.0;
        assert!(
            (rust - case.legacy).abs() <= 0.000_05 + 1e-12,
            "{}",
            case.note
        );
    }
}

#[test]
fn rvol_band_matches_the_cold_start_classifier() {
    let cases = parity().rvol_band;
    assert_eq!(cases.len(), 9);
    for case in &cases {
        let band = case
            .rvol
            .and_then(|rvol| rvol_band(rvol, &RVOL_BANDS_COLD_START));
        let code = band.map_or("UNKNOWN", RvolBand::code);
        assert_eq!(code, case.legacy, "raw rvol {:?}", case.raw_rvol);
    }
}

// ── 2. session accumulation ─────────────────────────────────────────────────

/// KR 2026-09-22 (Tue). 08:59:59 is the call auction's last second (excluded,
/// but it opens the day's session); 09:00:00 is continuous matching's first
/// second and 15:19:59 its last (admitted); 15:20:00 starts the closing
/// auction, 15:30:00 is its print, 16:00:00 NXT after-market (excluded).
#[test]
fn continuous_matching_is_admitted_and_everything_else_counted() {
    let cal = kr();
    let day = "2026-09-22";
    let mut acc = kr_s1();
    let tape = [
        (kst(day, 8, 59, 59), 100, Excluded),
        (kst(day, 9, 0, 0), 1_000, Admitted),
        (kst(day, 12, 0, 0), 2_000, Admitted),
        (kst(day, 15, 19, 59), 3_000, Admitted),
        (kst(day, 15, 20, 0), 4_000, Excluded),
        (kst(day, 15, 30, 0), 5_000, Excluded),
        (kst(day, 16, 0, 0), 6_000, Excluded),
    ];
    for (ts, volume, expected) in tape {
        assert_eq!(acc.push(&traded(ts, 10_000, volume), &cal), Ok(expected));
    }
    assert_eq!(
        acc.session(),
        Some(SessionInterval {
            start_ns: kst(day, 9, 0, 0),
            end_ns: kst(day, 15, 30, 0),
            first_day: date(day),
            last_day: date(day),
        })
    );
    assert_eq!(acc.session_start_ns(), Some(kst(day, 9, 0, 0)));
    assert_eq!(acc.session_volume(), Some(fx(6_000, 0)));
    assert_eq!(acc.session_turnover(), Some(fx(60_000_000, 0)));
    assert_eq!((acc.admitted(), acc.excluded()), (3, 4));
}

/// The accumulator admits exactly what `resample_sessions` builds a `D1` bar
/// from, so the finished session's totals are that bar's.
#[test]
fn a_finished_session_equals_the_resampled_daily_bar() {
    let cal = kr();
    let day = "2026-09-22";
    let tape: Vec<Bar> = [
        (kst(day, 8, 30, 0), 10_000, 7),
        (kst(day, 9, 0, 0), 10_050, 1_200),
        (kst(day, 9, 0, 1), 10_100, 300),
        (kst(day, 11, 45, 10), 9_990, 4_500),
        (kst(day, 15, 19, 59), 10_020, 800),
        (kst(day, 15, 30, 0), 10_030, 9_000),
        (kst(day, 17, 0, 0), 10_040, 55),
    ]
    .into_iter()
    .map(|(ts, price, volume)| traded(ts, price, volume))
    .collect();
    let mut acc = kr_s1();
    for b in &tape {
        acc.push(b, &cal).expect("in order");
    }
    let spec = SessionResampleSpec {
        source_tf: Timeframe::S1,
        target_tf: Timeframe::D1,
        session_policy: SessionPolicy::RegularOnly,
    };
    let daily = resample_sessions(&tape, &spec, &cal, kst(day, 17, 0, 0)).expect("resamples");
    let [d1] = daily.bars() else {
        panic!("one daily bar, got {}", daily.bars().len());
    };
    assert_eq!(acc.session_volume(), Some(fx(d1.volume(), 0)));
    assert_eq!(
        acc.session_turnover(),
        d1.bar().turnover().map(|t| fx(t, 0))
    );
    assert_eq!(acc.admitted(), d1.source_bar_count());
    // 1 200 + 300 + 4 500 + 800 — the call auction, the closing print and the
    // after-market bar are outside continuous matching.
    assert_eq!(acc.session_volume(), Some(fx(6_800, 0)));
}

/// A finished session's totals from its minute bars count what the live
/// accumulation counts: the KR closing auction's print and the after-market
/// left out, the US 16:00:00 closing-cross minute left out (the AAPL
/// 2026-10-02 probe's volumes). An admitted minute without turnover leaves
/// the turnover unknown; a bar of another date is refused; a closed date and
/// no bar are no totals.
#[test]
fn a_finished_sessions_totals_count_what_the_live_accumulation_counts() {
    let kr_cal = kr();
    let day = "2026-09-22";
    let minutes: Vec<Bar> = [
        (kst(day, 8, 59, 0), 7),
        (kst(day, 9, 0, 0), 1_200),
        (kst(day, 12, 0, 0), 300),
        (kst(day, 15, 19, 0), 800),
        (kst(day, 15, 30, 0), 9_000),
        (kst(day, 18, 0, 0), 55),
    ]
    .into_iter()
    .map(|(ts, volume)| traded(ts, 10_000, volume))
    .collect();
    let totals = regular_session_totals(MarketId::Kr, Timeframe::M1, &kr_cal, date(day), &minutes)
        .expect("totals")
        .expect("a session");
    assert_eq!(totals.session_start_ns, kst(day, 9, 0, 0));
    assert_eq!(totals.volume, fx(2_300, 0));
    assert_eq!(totals.turnover, Some(fx(23_000_000, 0)));
    assert_eq!((totals.admitted, totals.excluded), (3, 3));
    // The 30-minute cumulative profile over 09:00–15:30: 09:00 in the first
    // step, 12:00 in the seventh, 15:19 in the last.
    assert_eq!(
        totals.profile,
        [
            1_200, 1_200, 1_200, 1_200, 1_200, 1_200, 1_500, 1_500, 1_500, 1_500, 1_500, 1_500,
            2_300
        ]
    );
    let minute = 60_000_000_000_i64;
    assert_eq!(
        profile_at(&totals.profile, 15 * minute),
        Some(600),
        "half the first step"
    );
    assert_eq!(profile_at(&totals.profile, 195 * minute), Some(1_350));
    assert_eq!(profile_at(&totals.profile, 400 * minute), Some(2_300));
    let mut live = SessionAccumulator::new(MarketId::Kr, Timeframe::M1).expect("M1");
    for minute in &minutes {
        live.push(minute, &kr_cal).expect("in order");
    }
    assert_eq!(Some(totals.volume), live.session_volume());
    assert_eq!(totals.turnover, live.session_turnover());

    let us_cal = nyse();
    let us: Vec<Bar> = [
        (et(day, 9, 29, 0), 10),
        (et(day, 9, 30, 0), 4_000),
        (et(day, 15, 59, 0), 501_129),
        (et(day, 16, 0, 0), 7_981_514),
        (et(day, 16, 1, 0), 1_313),
    ]
    .into_iter()
    .map(|(ts, volume)| traded(ts, 250, volume))
    .collect();
    let totals = regular_session_totals(MarketId::Us, Timeframe::M1, &us_cal, date(day), &us)
        .expect("totals")
        .expect("a session");
    assert_eq!(totals.session_start_ns, et(day, 9, 30, 0));
    assert_eq!(totals.volume, fx(505_129, 0));
    assert_eq!((totals.admitted, totals.excluded), (2, 3));

    let mut unreported = minutes.clone();
    unreported[2] = bar(kst(day, 12, 0, 0), 10_000, 300, None);
    let totals =
        regular_session_totals(MarketId::Kr, Timeframe::M1, &kr_cal, date(day), &unreported)
            .expect("totals")
            .expect("a session");
    assert_eq!(totals.volume, fx(2_300, 0));
    assert_eq!(totals.turnover, None);

    let mut stray = minutes.clone();
    stray.push(traded(kst("2026-09-23", 9, 0, 0), 10_000, 1));
    assert!(matches!(
        regular_session_totals(MarketId::Kr, Timeframe::M1, &kr_cal, date(day), &stray),
        Err(KernelError::InvalidParameter { name: "bars", .. })
    ));
    let chuseok = [traded(kst("2026-09-24", 10, 0, 0), 10_000, 5)];
    assert_eq!(
        regular_session_totals(
            MarketId::Kr,
            Timeframe::M1,
            &kr_cal,
            date("2026-09-24"),
            &chuseok
        ),
        Ok(None)
    );
    assert_eq!(
        regular_session_totals(MarketId::Kr, Timeframe::M1, &kr_cal, date(day), &[]),
        Ok(None)
    );
}

/// The first bar of the next trading day — here a pre-market print — opens
/// that day's session with empty totals; its first continuous print is then
/// admitted into it.
#[test]
fn a_later_trading_day_opens_a_fresh_session() {
    let cal = kr();
    let mut acc = kr_s1();
    acc.push(&traded(kst("2026-09-22", 10, 0, 0), 10_000, 500), &cal)
        .unwrap();
    assert_eq!(acc.session_volume(), Some(fx(500, 0)));

    let pre = bar(kst("2026-09-23", 8, 30, 0), 10_000, 9, None);
    assert_eq!(acc.push(&pre, &cal), Ok(Excluded));
    assert_eq!(acc.session_start_ns(), Some(kst("2026-09-23", 9, 0, 0)));
    assert_eq!(acc.session_volume(), Some(fx(0, 0)));
    assert_eq!(acc.session_turnover(), Some(fx(0, 0)));
    assert_eq!((acc.admitted(), acc.excluded()), (0, 1));

    let first = traded(kst("2026-09-23", 9, 0, 5), 10_000, 70);
    assert_eq!(acc.push(&first, &cal), Ok(Admitted));
    assert_eq!(acc.session_volume(), Some(fx(70, 0)));
    assert_eq!((acc.admitted(), acc.excluded()), (1, 1));
}

/// Chuseok is a known closed day: a print on it belongs to no session, is
/// counted, and leaves the held session alone; the next trading day resets.
#[test]
fn a_closed_day_print_is_counted_without_touching_the_session() {
    let cal = kr();
    let mut acc = kr_s1();
    acc.push(&traded(kst("2026-09-23", 14, 0, 0), 10_000, 40), &cal)
        .unwrap();
    let holiday = traded(kst("2026-09-24", 10, 0, 0), 10_000, 999);
    assert_eq!(acc.push(&holiday, &cal), Ok(Excluded));
    assert_eq!(acc.session_start_ns(), Some(kst("2026-09-23", 9, 0, 0)));
    assert_eq!(acc.session_volume(), Some(fx(40, 0)));
    assert_eq!((acc.admitted(), acc.excluded()), (1, 1));

    let monday = traded(kst("2026-09-28", 9, 30, 0), 10_000, 60);
    assert_eq!(acc.push(&monday, &cal), Ok(Admitted));
    assert_eq!(acc.session_start_ns(), Some(kst("2026-09-28", 9, 0, 0)));
    assert_eq!((acc.admitted(), acc.excluded()), (1, 0));
}

#[test]
fn a_bar_that_does_not_strictly_follow_is_refused_and_changes_nothing() {
    let cal = kr();
    let mut acc = kr_s1();
    let t = kst("2026-09-22", 10, 0, 0);
    acc.push(&traded(t, 10_000, 10), &cal).unwrap();
    let before = acc.clone();
    assert_eq!(
        acc.push(&traded(t, 10_000, 10), &cal),
        Err(KernelError::UnorderedBars(1))
    );
    assert_eq!(
        acc.push(&traded(t - NS_PER_SEC, 10_000, 10), &cal),
        Err(KernelError::UnorderedBars(1))
    );
    assert_eq!(acc, before);
    // One nanosecond later is in order.
    assert_eq!(acc.push(&traded(t + 1, 10_000, 10), &cal), Ok(Admitted));
}

/// An admitted bar without turnover makes the session's turnover unknown for
/// the rest of the session; an excluded one does not, and a new session
/// starts known again. The volume is summed either way.
#[test]
fn missing_turnover_makes_only_the_session_turnover_absent() {
    let cal = kr();
    let mut acc = kr_s1();
    acc.push(&bar(kst("2026-09-22", 8, 55, 0), 10_000, 5, None), &cal)
        .unwrap();
    acc.push(&traded(kst("2026-09-22", 9, 10, 0), 10_000, 10), &cal)
        .unwrap();
    assert_eq!(acc.session_turnover(), Some(fx(100_000, 0)));

    acc.push(&bar(kst("2026-09-22", 9, 11, 0), 10_000, 20, None), &cal)
        .unwrap();
    assert_eq!(acc.session_turnover(), None);
    acc.push(&traded(kst("2026-09-22", 9, 12, 0), 10_000, 30), &cal)
        .unwrap();
    assert_eq!(acc.session_turnover(), None, "absent stays absent");
    assert_eq!(acc.session_volume(), Some(fx(60, 0)));

    acc.push(&traded(kst("2026-09-23", 9, 0, 0), 10_000, 1), &cal)
        .unwrap();
    assert_eq!(acc.session_turnover(), Some(fx(10_000, 0)));
}

#[test]
fn a_date_the_calendar_does_not_know_is_refused() {
    let cal = kr();
    let mut acc = kr_s1();
    acc.push(&traded(kst("2026-09-30", 10, 0, 0), 10_000, 10), &cal)
        .unwrap();
    let before = acc.clone();
    assert_eq!(
        acc.push(&traded(kst("2026-10-01", 10, 0, 0), 10_000, 10), &cal),
        Err(KernelError::CalendarUnknown("2026-10-01".to_string()))
    );
    assert_eq!(acc, before);
}

#[test]
fn one_session_has_one_price_scale() {
    let cal = kr();
    let mut acc = kr_s1();
    acc.push(&traded(kst("2026-09-22", 10, 0, 0), 10_000, 10), &cal)
        .unwrap();
    let px = fx(1_000_000, 2);
    let cents = |ts| Bar::with_turnover(ts, px, px, px, px, 5, Some(5_000_000)).expect("bar");
    assert_eq!(
        acc.push(&cents(kst("2026-09-22", 10, 0, 1)), &cal),
        Err(KernelError::MixedScale { left: 0, right: 2 })
    );
    // The next session may carry another scale; its turnover is at that scale.
    assert_eq!(
        acc.push(&cents(kst("2026-09-23", 10, 0, 0)), &cal),
        Ok(Admitted)
    );
    assert_eq!(acc.session_turnover(), Some(fx(5_000_000, 2)));
}

#[test]
fn another_markets_calendar_and_a_wide_grid_are_refused() {
    let mut acc = kr_s1();
    assert!(matches!(
        acc.push(&traded(kst("2026-09-22", 10, 0, 0), 10_000, 1), &nyse()),
        Err(KernelError::InvalidParameter {
            name: "calendar",
            ..
        })
    ));
    assert_eq!(acc.session(), None);
    for tf in [Timeframe::S1, Timeframe::M1] {
        assert_eq!(
            SessionAccumulator::new(MarketId::Us, tf).map(|a| a.source_tf()),
            Ok(tf)
        );
    }
    for tf in [Timeframe::M5, Timeframe::M15, Timeframe::H1, Timeframe::D1] {
        assert!(matches!(
            SessionAccumulator::new(MarketId::Kr, tf),
            Err(KernelError::InvalidParameter {
                name: "source_tf",
                ..
            })
        ));
    }
}

/// M1 bars are classified by their minute exactly like S1 bars.
#[test]
fn m1_bars_accumulate_like_s1_bars() {
    let cal = kr();
    let mut acc = SessionAccumulator::new(MarketId::Kr, Timeframe::M1).unwrap();
    let day = "2026-09-22";
    assert_eq!(
        acc.push(&traded(kst(day, 8, 59, 0), 10_000, 1), &cal),
        Ok(Excluded)
    );
    assert_eq!(
        acc.push(&traded(kst(day, 9, 0, 0), 10_000, 2), &cal),
        Ok(Admitted)
    );
    assert_eq!(
        acc.push(&traded(kst(day, 15, 19, 0), 10_000, 3), &cal),
        Ok(Admitted)
    );
    assert_eq!(
        acc.push(&traded(kst(day, 15, 20, 0), 10_000, 4), &cal),
        Ok(Excluded)
    );
    assert_eq!(acc.session_volume(), Some(fx(5, 0)));
}

/// 2026-11-27, the day after Thanksgiving, closes at 13:00 ET: 12:59:59 is
/// continuous matching, 13:00:00 is after-hours. On a full day 15:59:59 is in
/// and 16:00:00 is out.
#[test]
fn a_us_early_close_ends_continuous_matching_at_13_00() {
    let cal = nyse();
    let mut acc = SessionAccumulator::new(MarketId::Us, Timeframe::S1).unwrap();
    let full = "2026-11-25";
    assert_eq!(
        acc.push(&traded(et(full, 15, 59, 59), 100, 1), &cal),
        Ok(Admitted)
    );
    assert_eq!(
        acc.push(&traded(et(full, 16, 0, 0), 100, 1), &cal),
        Ok(Excluded)
    );
    let early = "2026-11-27";
    assert_eq!(
        acc.push(&traded(et(early, 9, 29, 59), 100, 1), &cal),
        Ok(Excluded)
    );
    assert_eq!(
        acc.push(&traded(et(early, 9, 30, 0), 100, 2), &cal),
        Ok(Admitted)
    );
    assert_eq!(
        acc.push(&traded(et(early, 12, 59, 59), 100, 3), &cal),
        Ok(Admitted)
    );
    assert_eq!(
        acc.push(&traded(et(early, 13, 0, 0), 100, 4), &cal),
        Ok(Excluded)
    );
    assert_eq!(
        acc.session().map(|s| (s.start_ns, s.end_ns)),
        Some((et(early, 9, 30, 0), et(early, 13, 0, 0)))
    );
    assert_eq!(acc.session_volume(), Some(fx(5, 0)));
    assert_eq!((acc.admitted(), acc.excluded()), (2, 2));
}

#[test]
fn an_overflowing_total_is_refused_and_changes_nothing() {
    let cal = kr();
    let mut acc = kr_s1();
    acc.push(
        &bar(kst("2026-09-22", 10, 0, 0), 1, i64::MAX, Some(1)),
        &cal,
    )
    .unwrap();
    let before = acc.clone();
    assert_eq!(
        acc.push(&bar(kst("2026-09-22", 10, 0, 1), 1, 1, Some(1)), &cal),
        Err(KernelError::Overflow)
    );
    assert_eq!(acc, before);

    let mut acc = kr_s1();
    acc.push(
        &bar(kst("2026-09-22", 10, 0, 0), 1, 1, Some(i64::MAX)),
        &cal,
    )
    .unwrap();
    assert_eq!(
        acc.push(&bar(kst("2026-09-22", 10, 0, 1), 1, 1, Some(1)), &cal),
        Err(KernelError::Overflow)
    );
}

// ── 2. session time ─────────────────────────────────────────────────────────

fn kr_elapsed(from_ns: i64, to_ns: i64) -> Option<i64> {
    session_elapsed_ns(&kr(), MarketId::Kr, from_ns, to_ns)
}

fn us_elapsed(from_ns: i64, to_ns: i64) -> Option<i64> {
    session_elapsed_ns(&nyse(), MarketId::Us, from_ns, to_ns)
}

#[test]
fn session_time_inside_one_session_is_wall_time() {
    let day = "2026-09-22";
    assert_eq!(
        kr_elapsed(kst(day, 10, 0, 0), kst(day, 11, 30, 0)),
        Some(90 * NS_PER_MIN)
    );
    assert_eq!(kr_elapsed(kst(day, 10, 0, 0), kst(day, 10, 0, 0)), Some(0));
    assert_eq!(
        kr_elapsed(kst(day, 9, 0, 0), kst(day, 15, 30, 0)),
        Some(SESSION_NS)
    );
    // The session's last nanosecond counts; its completion instant does not.
    let close = kst(day, 15, 30, 0);
    assert_eq!(kr_elapsed(close - 1, close), Some(1));
    assert_eq!(kr_elapsed(close, kst(day, 16, 0, 0)), Some(0));
    // The closing-auction window 15:20-15:30 is session time.
    assert_eq!(
        kr_elapsed(kst(day, 15, 20, 0), close),
        Some(10 * NS_PER_MIN)
    );
}

#[test]
fn nights_weekends_and_holidays_add_nothing() {
    // Tue 15:00 → Wed 09:30: 30 + 30 minutes.
    assert_eq!(
        kr_elapsed(kst("2026-09-22", 15, 0, 0), kst("2026-09-23", 9, 30, 0)),
        Some(60 * NS_PER_MIN)
    );
    // Fri 15:00 → Mon 09:10: 30 + 10 minutes.
    assert_eq!(
        kr_elapsed(kst("2026-09-18", 15, 0, 0), kst("2026-09-21", 9, 10, 0)),
        Some(40 * NS_PER_MIN)
    );
    // Wed 15:00 → Mon 10:00 across Chuseok (Thu, Fri) and the weekend: 30 + 60.
    assert_eq!(
        kr_elapsed(kst("2026-09-23", 15, 0, 0), kst("2026-09-28", 10, 0, 0)),
        Some(90 * NS_PER_MIN)
    );
    // Between a completion and the next open the clock stands still.
    assert_eq!(
        kr_elapsed(kst("2026-09-22", 16, 0, 0), kst("2026-09-23", 8, 59, 59)),
        Some(0)
    );
}

/// C12 rule (S) for `D1`: 1.5 × 390 min = 35 100 000 ms of session time. A
/// daily fact completed Fri 2026-09-18 15:30 is 0 minutes old through Monday's
/// open and exactly 585 minutes old at Tue 12:15 (390 on Monday + 195).
#[test]
fn a_daily_fact_ages_in_session_time() {
    let completed = kst("2026-09-18", 15, 30, 0);
    assert_eq!(kr_elapsed(completed, kst("2026-09-21", 9, 0, 0)), Some(0));
    let budget_ns = 35_100_000 * 1_000_000;
    let at_budget = kst("2026-09-22", 12, 15, 0);
    assert_eq!(kr_elapsed(completed, at_budget), Some(budget_ns));
    assert_eq!(kr_elapsed(completed, at_budget + 1), Some(budget_ns + 1));
}

/// Wed 2026-11-25 15:00 ET → Mon 11-30 10:00 ET: 60 (Wed) + 0 (Thanksgiving)
/// + 210 (Fri, closed 13:00) + 30 (Mon) minutes.
#[test]
fn a_us_early_close_adds_its_short_session() {
    assert_eq!(
        us_elapsed(et("2026-11-25", 15, 0, 0), et("2026-11-30", 10, 0, 0)),
        Some(300 * NS_PER_MIN)
    );
    let early = "2026-11-27";
    assert_eq!(
        us_elapsed(et(early, 9, 30, 0), et(early, 16, 0, 0)),
        Some(210 * NS_PER_MIN)
    );
}

/// DST moves the UTC instants of 09:30 and 16:00 ET, not the session length:
/// Fri 15:00 → Mon 10:00 is 60 + 30 minutes across both 2026 changes
/// (03-08 spring forward, 11-01 fall back), and a full day on either side is
/// 390 minutes.
#[test]
fn dst_changes_move_only_the_utc_boundaries() {
    assert_eq!(
        us_elapsed(et("2026-03-06", 15, 0, 0), et("2026-03-09", 10, 0, 0)),
        Some(90 * NS_PER_MIN)
    );
    assert_eq!(
        us_elapsed(et("2026-10-30", 15, 0, 0), et("2026-11-02", 10, 0, 0)),
        Some(90 * NS_PER_MIN)
    );
    for day in ["2026-03-06", "2026-03-09", "2026-10-30", "2026-11-02"] {
        assert_eq!(
            us_elapsed(et(day, 9, 30, 0), et(day, 16, 0, 0)),
            Some(SESSION_NS)
        );
    }
    // The wall-clock span Fri 15:00 EST → Mon 10:00 EDT is 66 hours, not 67.
    assert_eq!(
        et("2026-03-09", 10, 0, 0) - et("2026-03-06", 15, 0, 0),
        66 * 60 * NS_PER_MIN
    );
}

#[test]
fn an_age_that_cannot_be_measured_is_none() {
    let t = kst("2026-09-22", 10, 0, 0);
    assert_eq!(kr_elapsed(t, t - 1), None, "from > to");
    // 2026-09-13 and 2026-10-01 lie outside the KR table.
    assert_eq!(kr_elapsed(kst("2026-09-13", 10, 0, 0), t), None);
    assert_eq!(kr_elapsed(t, kst("2026-10-01", 10, 0, 0)), None);
    let unknown = kst("2026-10-01", 10, 0, 0);
    assert_eq!(kr_elapsed(unknown, unknown), None);
    // A calendar of another market does not know this market's days.
    assert_eq!(session_elapsed_ns(&kr(), MarketId::Us, t, t), None);
    assert_eq!(session_elapsed_ns(&nyse(), MarketId::Kr, t, t), None);
}

// ── 2. elapsed fraction ─────────────────────────────────────────────────────

#[test]
fn the_fraction_runs_from_zero_at_the_open_to_one_at_the_completion() {
    let day = "2026-09-22";
    let open = kst(day, 9, 0, 0);
    assert_eq!(minutes(fraction_at(kst(day, 8, 59, 59))), (0, SESSION_NS));
    assert_eq!(minutes(fraction_at(open)), (0, SESSION_NS));
    assert_eq!(minutes(fraction_at(open + 1)), (1, SESSION_NS));
    assert_eq!(
        minutes(fraction_at(kst(day, 12, 15, 0))),
        (195 * NS_PER_MIN, SESSION_NS)
    );
    let close = kst(day, 15, 30, 0);
    assert_eq!(
        minutes(fraction_at(close - 1)),
        (SESSION_NS - 1, SESSION_NS)
    );
    assert_eq!(minutes(fraction_at(close)), (SESSION_NS, SESSION_NS));
    assert_eq!(
        minutes(fraction_at(kst(day, 23, 0, 0))),
        (SESSION_NS, SESSION_NS)
    );
    assert_eq!(fraction_at(close).session_start_ns(), open);
}

#[test]
fn a_closed_or_unknown_day_has_no_fraction() {
    let kr = kr();
    for at in [
        kst("2026-09-19", 12, 0, 0), // Saturday
        kst("2026-09-24", 12, 0, 0), // Chuseok
        kst("2026-10-01", 12, 0, 0), // outside the table
    ] {
        assert_eq!(session_elapsed_fraction(&kr, MarketId::Kr, at), None);
    }
    let t = kst("2026-09-22", 12, 0, 0);
    assert_eq!(session_elapsed_fraction(&kr, MarketId::Us, t), None);
}

#[test]
fn a_us_early_close_is_a_210_minute_session() {
    let fraction = session_elapsed_fraction(&nyse(), MarketId::Us, et("2026-11-27", 11, 15, 0))
        .expect("a trading day");
    assert_eq!(minutes(fraction), (105 * NS_PER_MIN, 210 * NS_PER_MIN));
    let fraction = session_elapsed_fraction(&nyse(), MarketId::Us, et("2026-03-09", 12, 45, 0))
        .expect("a trading day");
    assert_eq!(minutes(fraction), (195 * NS_PER_MIN, SESSION_NS));
    assert_eq!(fraction.session_start_ns(), et("2026-03-09", 9, 30, 0));
}

// ── 2. RVOL pace ────────────────────────────────────────────────────────────

fn pace(volume: i64, average: Fixed, at_ns: i64) -> Fixed {
    rvol_pace(Some(fx(volume, 0)), Some(average), Some(fraction_at(at_ns)))
        .expect("well formed")
        .expect("every input present")
}

/// The divisor is `max(0.05, fraction)`: 19.5 of 390 minutes is exactly the
/// floor, so 09:19 and 09:19:30 give the floored pace `0.1 / 0.05 = 2` and
/// 09:20 the first unfloored one, `0.1 × 390 / 20 = 1.95`.
#[test]
fn the_elapsed_fraction_is_floored_at_five_percent() {
    let day = "2026-09-22";
    let avg = fx(1_000_000, 0);
    assert_eq!(pace(100_000, avg, kst(day, 9, 0, 0)), fx(20_000, 4));
    assert_eq!(pace(100_000, avg, kst(day, 9, 19, 0)), fx(20_000, 4));
    assert_eq!(pace(100_000, avg, kst(day, 9, 19, 30)), fx(20_000, 4));
    assert_eq!(pace(100_000, avg, kst(day, 9, 20, 0)), fx(19_500, 4));
}

/// From the completion on the fraction is 1: the pace is the raw ratio.
#[test]
fn after_the_close_the_pace_is_the_raw_ratio() {
    let avg = fx(1_000_000, 0);
    for at in [kst("2026-09-22", 15, 30, 0), kst("2026-09-22", 20, 0, 0)] {
        assert_eq!(pace(1_234_567, avg, at), fx(12_346, 4));
    }
}

/// Exact halves go to the even neighbour (CPython `round`): 33/32 = 1.03125 →
/// 1.0312, 35/32 = 1.09375 → 1.0938, 1/20 000 = 0.00005 → 0.0000 and
/// 3/20 000 = 0.00015 → 0.0002. Repeating fractions round to nearest.
#[test]
fn the_pace_rounds_half_to_even_at_scale_4() {
    let after = kst("2026-09-22", 16, 0, 0);
    assert_eq!(pace(33, fx(32, 0), after), fx(10_312, 4));
    assert_eq!(pace(35, fx(32, 0), after), fx(10_938, 4));
    assert_eq!(pace(1, fx(20_000, 0), after), fx(0, 4));
    assert_eq!(pace(3, fx(20_000, 0), after), fx(2, 4));
    assert_eq!(pace(1, fx(3, 0), after), fx(3_333, 4));
    assert_eq!(pace(2, fx(3, 0), after), fx(6_667, 4));
    assert_eq!(RVOL_SCALE, 4);
}

/// Both volumes enter at their own scales: 1 000.5 shares (scale 1) over an
/// average of 2 001 (scale 0) after the close is exactly 0.5.
#[test]
fn volumes_of_different_scales_are_compared_exactly() {
    let after = kst("2026-09-22", 16, 0, 0);
    let rvol = rvol_pace(
        Some(fx(10_005, 1)),
        Some(fx(2_001, 0)),
        Some(fraction_at(after)),
    );
    assert_eq!(rvol, Ok(Some(fx(5_000, 4))));
    let rvol = rvol_pace(
        Some(fx(2_001, 0)),
        Some(fx(10_005, 1)),
        Some(fraction_at(after)),
    );
    assert_eq!(rvol, Ok(Some(fx(20_000, 4))));
}

#[test]
fn a_missing_input_or_no_baseline_is_no_pace() {
    let fraction = Some(fraction_at(kst("2026-09-22", 12, 0, 0)));
    let (volume, avg) = (Some(fx(10, 0)), Some(fx(10, 0)));
    assert_eq!(rvol_pace(None, avg, fraction), Ok(None));
    assert_eq!(rvol_pace(volume, None, fraction), Ok(None));
    assert_eq!(rvol_pace(volume, avg, None), Ok(None));
    assert_eq!(rvol_pace(volume, Some(fx(0, 0)), fraction), Ok(None));
    assert_eq!(rvol_pace(volume, Some(fx(-5, 2)), fraction), Ok(None));
    // A zero volume is a real zero pace…
    assert_eq!(rvol_pace(Some(fx(0, 0)), avg, fraction), Ok(Some(fx(0, 4))));
    // …and a negative one is malformed.
    assert!(matches!(
        rvol_pace(Some(fx(-1, 0)), avg, fraction),
        Err(KernelError::InvalidParameter {
            name: "session_volume",
            ..
        })
    ));
}

/// `i64::MAX` shares over an average of 10^-18 is ≈ 9.2e36 — far outside an
/// `i64` at scale 4.
#[test]
fn a_pace_outside_i64_is_refused() {
    let after = Some(fraction_at(kst("2026-09-22", 16, 0, 0)));
    assert_eq!(
        rvol_pace(Some(fx(i64::MAX, 0)), Some(fx(1, 18)), after),
        Err(KernelError::Overflow)
    );
}

/// Composition under the pairing rule: the S1 tape, the fraction at the
/// decision instant of the same session, the pace, the band.
#[test]
fn tape_to_band_under_the_pairing_rule() {
    let cal = kr();
    let day = "2026-09-22";
    let mut acc = kr_s1();
    for (h, m, volume) in [(9, 0, 200_000), (9, 30, 250_000), (9, 59, 150_000)] {
        acc.push(&traded(kst(day, h, m, 0), 10_000, volume), &cal)
            .unwrap();
    }
    let decision = kst(day, 10, 0, 0);
    let fraction = session_elapsed_fraction(&cal, MarketId::Kr, decision).unwrap();
    assert_eq!(acc.session_start_ns(), Some(fraction.session_start_ns()));
    // 600 000 / 1 000 000 / (60 / 390) = 3.9.
    let rvol = rvol_pace(acc.session_volume(), Some(fx(1_000_000, 0)), Some(fraction))
        .unwrap()
        .unwrap();
    assert_eq!(rvol, fx(39_000, 4));
    assert_eq!(
        rvol_band(rvol, &RVOL_BANDS_COLD_START),
        Some(RvolBand::Confirmed)
    );

    // The next morning before any print the accumulator still holds this
    // session: the identities differ, and the caller must not pair them.
    let next = kst("2026-09-23", 8, 0, 0);
    let fraction = session_elapsed_fraction(&cal, MarketId::Kr, next).unwrap();
    assert_ne!(acc.session_start_ns(), Some(fraction.session_start_ns()));
    // Once a print of the new trading day arrives, they pair — with no volume.
    acc.push(&traded(kst("2026-09-23", 8, 0, 1), 10_000, 3), &cal)
        .unwrap();
    assert_eq!(acc.session_start_ns(), Some(fraction.session_start_ns()));
    let rvol = rvol_pace(acc.session_volume(), Some(fx(1_000_000, 0)), Some(fraction))
        .unwrap()
        .unwrap();
    assert_eq!(rvol, fx(0, 4));
    assert_eq!(
        rvol_band(rvol, &RVOL_BANDS_COLD_START),
        None,
        "unmeasured, not weak"
    );
}

// ── 2. RVOL bands ───────────────────────────────────────────────────────────

#[test]
fn cold_start_constants_are_the_legacy_fallbacks() {
    assert_eq!(RVOL_BANDS_COLD_START.high(), fx(15, 1));
    assert_eq!(RVOL_BANDS_COLD_START.low(), fx(12, 1));
    assert_eq!(
        RvolBands::new(fx(15, 1), fx(12, 1)),
        Ok(RVOL_BANDS_COLD_START)
    );
    assert_eq!(ELAPSED_FRACTION_FLOOR_BP, 500);
}

/// CONFIRMED at 1.5 and SOFT_ZONE one unit (scale 4) below; SOFT_ZONE at 1.2
/// and WEAK one unit below; the smallest positive reading is WEAK; zero and
/// below are not measurable.
#[test]
fn band_edges_are_inclusive_at_the_threshold() {
    let band = |raw| rvol_band(fx(raw, 4), &RVOL_BANDS_COLD_START);
    assert_eq!(band(15_000), Some(RvolBand::Confirmed));
    assert_eq!(band(14_999), Some(RvolBand::SoftZone));
    assert_eq!(band(12_000), Some(RvolBand::SoftZone));
    assert_eq!(band(11_999), Some(RvolBand::Weak));
    assert_eq!(band(1), Some(RvolBand::Weak));
    assert_eq!(band(0), None);
    assert_eq!(band(-1), None);
    // Across scales: 1.49999 is below 1.5, 1.5 at scale 1 is on it.
    assert_eq!(
        rvol_band(fx(149_999, 5), &RVOL_BANDS_COLD_START),
        Some(RvolBand::SoftZone)
    );
    assert_eq!(
        rvol_band(fx(15, 1), &RVOL_BANDS_COLD_START),
        Some(RvolBand::Confirmed)
    );
}

#[test]
fn band_codes_are_the_contract_strings() {
    assert_eq!(
        RvolBand::ALL.map(RvolBand::code),
        ["CONFIRMED", "SOFT_ZONE", "WEAK"]
    );
}

#[test]
fn band_pairs_must_be_positive_and_ordered() {
    assert!(
        RvolBands::new(fx(12, 1), fx(12, 1)).is_ok(),
        "equal is allowed"
    );
    for (high, low) in [
        (fx(12, 1), fx(15, 1)),
        (fx(15, 1), fx(0, 0)),
        (fx(15, 1), fx(-1, 1)),
    ] {
        assert!(matches!(
            RvolBands::new(high, low),
            Err(KernelError::InvalidParameter { name: "low", .. })
        ));
    }
    // With equal thresholds there is no soft zone.
    let flat = RvolBands::new(fx(12, 1), fx(12, 1)).unwrap();
    assert_eq!(rvol_band(fx(12_000, 4), &flat), Some(RvolBand::Confirmed));
    assert_eq!(rvol_band(fx(11_999, 4), &flat), Some(RvolBand::Weak));
}

// ── durable session accumulation ────────────────────────────────────────────

fn checkpoint_tape(
    market: MarketId,
    tf: Timeframe,
    calendar: &dyn stock_data::calendar::MarketCalendar,
    bars: &[Bar],
) {
    use stock_data::intraday::SessionAccumulatorCheckpoint;
    for cut in 0..=bars.len() {
        let mut original = SessionAccumulator::new(market, tf).unwrap();
        for row in &bars[..cut] {
            original.push(row, calendar).unwrap();
        }
        let capture = if cut == 0 {
            bars[0].ts_ns() - NS_PER_SEC
        } else {
            bars[cut - 1].ts_ns() + NS_PER_SEC
        };
        let before = original.clone();
        let saved = original.checkpoint(capture, calendar).unwrap();
        assert_eq!(original, before, "capture changed the owner at cut {cut}");
        assert_eq!(saved.captured_at_ns(), capture);
        assert_eq!(saved.last_ts_ns(), bars[..cut].last().map(Bar::ts_ns));
        let wire = serde_json::to_vec(&saved).unwrap();
        let decoded: SessionAccumulatorCheckpoint = serde_json::from_slice(&wire).unwrap();
        assert_eq!(decoded, saved);
        let mut restored = SessionAccumulator::restore_checkpoint(
            &decoded,
            market,
            tf,
            calendar,
            capture + NS_PER_MIN,
        )
        .unwrap();
        assert_eq!(original, restored, "state at cut {cut}");
        for row in &bars[cut..] {
            assert_eq!(
                original.push(row, calendar),
                restored.push(row, calendar),
                "next admission at cut {cut}"
            );
            assert_eq!(original, restored, "next state at cut {cut}");
        }
    }
}

#[test]
fn session_checkpoint_replays_all_cuts_across_closed_days_and_missing_turnover() {
    let rows = [
        traded(kst("2026-09-20", 12, 0, 0), 100, 900), // initially closed
        traded(kst("2026-09-21", 8, 50, 0), 100, 800), // empty new session
        traded(kst("2026-09-21", 9, 0, 0), 100, 10),
        bar(kst("2026-09-21", 9, 1, 0), 100, 20, None),
        traded(kst("2026-09-21", 15, 19, 0), 100, 30),
        traded(kst("2026-09-21", 15, 20, 0), 100, 700), // closing auction
        traded(kst("2026-09-24", 12, 0, 0), 100, 600),  // held old session
        traded(kst("2026-09-25", 12, 0, 0), 100, 500),
        traded(kst("2026-09-28", 8, 0, 0), 100, 400),
        traded(kst("2026-09-28", 9, 0, 0), 100, 40),
    ];
    for tf in [Timeframe::S1, Timeframe::M1] {
        checkpoint_tape(MarketId::Kr, tf, &kr(), &rows);
    }
    let mut held = kr_s1();
    for row in &rows[..8] {
        held.push(row, &kr()).unwrap();
    }
    assert_eq!(held.session_volume(), Some(fx(60, 0)));
    assert_eq!(held.session_turnover(), None);
    assert_eq!(held.admitted(), 3);
    assert_eq!(held.excluded(), 4); // opening/closing auctions and 2 holidays
}

#[test]
fn session_checkpoint_pins_delayed_open_and_early_close_dst_sessions() {
    use stock_data::calendar::{LocalMinute, SessionHours};
    let mut hours = SessionHours::standard(MarketId::Kr, false);
    hours.open_auction = LocalMinute::new(9, 50).unwrap();
    hours.regular_open = LocalMinute::new(10, 0).unwrap();
    let delayed = kr()
        .with_session_hours(std::collections::BTreeMap::from([(
            date("2026-09-22"),
            hours,
        )]))
        .unwrap();
    checkpoint_tape(
        MarketId::Kr,
        Timeframe::M1,
        &delayed,
        &[
            traded(kst("2026-09-22", 9, 59, 0), 100, 900),
            traded(kst("2026-09-22", 10, 0, 0), 100, 10),
            traded(kst("2026-09-22", 15, 20, 0), 100, 800),
        ],
    );
    checkpoint_tape(
        MarketId::Us,
        Timeframe::S1,
        &nyse(),
        &[
            traded(et("2026-03-06", 9, 30, 0), 100, 10),
            traded(et("2026-03-09", 9, 29, 0), 100, 900),
            traded(et("2026-03-09", 9, 30, 0), 100, 20),
            traded(et("2026-11-27", 9, 30, 0), 100, 30),
            traded(et("2026-11-27", 12, 59, 59), 100, 40),
            traded(et("2026-11-27", 13, 0, 0), 100, 800),
            traded(et("2026-11-30", 9, 30, 0), 100, 50),
        ],
    );
}

#[test]
fn session_checkpoint_rejects_same_revision_changed_phase_table_even_on_closed_day() {
    use stock_data::calendar::{LocalMinute, SessionHours};
    let original = kr();
    let mut owner = kr_s1();
    owner
        .push(&traded(kst("2026-09-23", 15, 15, 0), 100, 10), &original)
        .unwrap();
    // Moving the cached day must not discard the held session's phase pin.
    owner
        .push(&traded(kst("2026-09-24", 12, 0, 0), 100, 900), &original)
        .unwrap();
    let capture = kst("2026-09-24", 12, 1, 0);
    let saved = owner.checkpoint(capture, &original).unwrap();
    let mut hours = SessionHours::standard(MarketId::Kr, false);
    hours.close_auction = LocalMinute::new(15, 10).unwrap();
    let changed = kr()
        .with_session_hours(std::collections::BTreeMap::from([(
            date("2026-09-23"),
            hours,
        )]))
        .unwrap();
    // Open and daily completion are identical; the changed admission policy
    // is detectable only if actual phase hours, not just the interval, survive.
    assert!(owner.checkpoint(capture, &changed).is_err());
    assert!(
        SessionAccumulator::restore_checkpoint(
            &saved,
            MarketId::Kr,
            Timeframe::S1,
            &changed,
            capture,
        )
        .is_err()
    );
    assert_eq!(owner.session_volume(), Some(fx(10, 0)));
    assert_eq!(
        SessionAccumulator::restore_checkpoint(
            &saved,
            MarketId::Kr,
            Timeframe::S1,
            &original,
            capture,
        )
        .unwrap(),
        owner
    );
}

#[test]
fn session_checkpoint_refuses_corrupt_units_clocks_calendar_and_counters() {
    use serde_json::json;
    use stock_data::intraday::SessionAccumulatorCheckpoint;
    let cal = kr();
    let mut owner = kr_s1();
    for row in [
        traded(kst("2026-09-21", 8, 50, 0), 100, 900),
        traded(kst("2026-09-21", 9, 0, 0), 100, 10),
        traded(kst("2026-09-21", 15, 20, 0), 100, 800),
    ] {
        owner.push(&row, &cal).unwrap();
    }
    let capture = kst("2026-09-21", 15, 20, 1);
    let saved = owner.checkpoint(capture, &cal).unwrap();
    let original = serde_json::to_value(&saved).unwrap();
    for (path, replacement) in [
        ("/schema", json!("session_accumulator.v9")),
        ("/calendar_revision", json!("changed")),
        ("/admitted_states", json!([])),
        ("/captured_at_ns", json!(capture + 1)),
        ("/last_ts_ns", json!(capture + 1)),
        ("/last_ts_ns", json!(null)),
        ("/offered", json!(0)),
        ("/offered", json!(1)),
        ("/day/date", json!("2026-09-22")),
        ("/day/session/end_ns", json!(capture)),
        ("/session/day/session", json!(null)),
        ("/session/price_scale", json!(19)),
        ("/session/volume/raw", json!(-1)),
        ("/session/volume/scale", json!(1)),
        ("/session/turnover/raw", json!(-1)),
        ("/session/turnover/scale", json!(1)),
        ("/session/admitted", json!(0)),
        ("/session/admitted", json!(4)),
        ("/excluded", json!(0)),
    ] {
        let mut malformed = original.clone();
        *malformed.pointer_mut(path).unwrap() = replacement;
        let decoded: SessionAccumulatorCheckpoint = serde_json::from_value(malformed).unwrap();
        assert!(
            SessionAccumulator::restore_checkpoint(
                &decoded,
                MarketId::Kr,
                Timeframe::S1,
                &cal,
                capture,
            )
            .is_err(),
            "accepted mutation {path}"
        );
    }
    assert!(
        SessionAccumulator::restore_checkpoint(&saved, MarketId::Us, Timeframe::S1, &cal, capture)
            .is_err()
    );
    assert!(
        SessionAccumulator::restore_checkpoint(&saved, MarketId::Kr, Timeframe::M1, &cal, capture)
            .is_err()
    );
    assert!(
        SessionAccumulator::restore_checkpoint(
            &saved,
            MarketId::Kr,
            Timeframe::S1,
            &nyse(),
            capture
        )
        .is_err()
    );
    assert!(owner.checkpoint(capture - 2 * NS_PER_SEC, &cal).is_err());
    assert_eq!(owner.checkpoint(capture, &cal).unwrap(), saved);
    for path in [
        "",
        "/day",
        "/session",
        "/session/day",
        "/session/day/session",
    ] {
        let mut malformed = original.clone();
        malformed
            .pointer_mut(path)
            .unwrap()
            .as_object_mut()
            .unwrap()
            .insert("extra".into(), json!(0));
        assert!(serde_json::from_value::<SessionAccumulatorCheckpoint>(malformed).is_err());
    }
}

#[test]
fn session_checkpoint_preserves_order_and_overflow_refusals_without_repair() {
    let cal = kr();
    let mut original = kr_s1();
    let first = bar(kst("2026-09-21", 9, 0, 0), 1, i64::MAX, None);
    original.push(&first, &cal).unwrap();
    let capture = first.ts_ns() + NS_PER_SEC;
    let saved = original.checkpoint(capture, &cal).unwrap();
    let mut restored =
        SessionAccumulator::restore_checkpoint(&saved, MarketId::Kr, Timeframe::S1, &cal, capture)
            .unwrap();
    for bad in [
        first,
        traded(capture, 1, 1),
        traded(kst("2026-10-01", 9, 0, 0), 1, 1),
    ] {
        assert_eq!(original.push(&bad, &cal), restored.push(&bad, &cal));
        assert_eq!(original, restored);
        assert_eq!(restored.checkpoint(capture, &cal).unwrap(), saved);
    }
    assert_eq!(restored.session_turnover(), None);
}

#[test]
fn session_checkpoint_preserves_actual_input_api_without_inventing_grid_alignment() {
    // push accepts increasing starts, including non-grid research inputs.
    // A checkpoint must not reject a state the original API can produce.
    let rows = [
        traded(kst("2026-09-21", 9, 0, 0) + 42, 100, 10),
        traded(kst("2026-09-21", 9, 0, 1) + 13, 100, 20),
    ];
    checkpoint_tape(MarketId::Kr, Timeframe::M1, &kr(), &rows);
}

// ── session-time deadline ──────────────────────────────────────────────────

/// [`session_budget_end_ns`] answers what [`session_elapsed_ns`] does: for every observation
/// instant and budget, `elapsed(from, to) <= budget` exactly when `to <= deadline` — across
/// nights, weekends, Chuseok (KR fixture), the US fall-back DST switch and the Thanksgiving week's
/// early close, at the deadline itself and one nanosecond past it.
#[test]
fn the_session_budget_deadline_is_exactly_where_the_elapsed_time_passes_the_budget() {
    let budgets = [
        0,
        NS_PER_MIN,
        60 * NS_PER_MIN,
        SESSION_NS,
        35_100 * NS_PER_SEC,
        3 * SESSION_NS + 7 * NS_PER_MIN,
    ];
    let (kr_calendar, us_calendar) = (kr(), nyse());
    let cases: [(&dyn MarketCalendar, MarketId, i64, i64, i64); 2] = [
        // KR fixture knows 09-14..=09-30: observations through 09-26, checks through 09-30.
        (
            &kr_calendar,
            MarketId::Kr,
            kst("2026-09-14", 0, 0, 0),
            kst("2026-09-26", 0, 0, 0),
            kst("2026-09-30", 23, 0, 0),
        ),
        (
            &us_calendar,
            MarketId::Us,
            et("2026-10-28", 0, 0, 0),
            et("2026-11-25", 0, 0, 0),
            et("2026-12-04", 23, 0, 0),
        ),
    ];
    let mut checked = 0usize;
    for (calendar, market, first, last_from, last_to) in cases {
        let mut from = first;
        while from <= last_from {
            for budget in budgets {
                let deadline = session_budget_end_ns(calendar, market, from, budget, 400);
                let mut to = from;
                while to <= last_to {
                    let fresh = session_elapsed_ns(calendar, market, from, to)
                        .is_some_and(|age| age <= budget);
                    if let Some(deadline) = deadline {
                        assert_eq!(
                            fresh,
                            to <= deadline,
                            "{market:?} from {from} budget {budget} to {to}"
                        );
                        checked += 1;
                    } else {
                        // No deadline inside the calendar's known days: the elapsed time never
                        // passed the budget where it can be measured.
                        assert!(
                            !fresh || to < last_to,
                            "{market:?} from {from} budget {budget}"
                        );
                    }
                    to += 331 * NS_PER_MIN;
                }
                if let Some(deadline) = deadline
                    && deadline <= last_to
                {
                    let at = session_elapsed_ns(calendar, market, from, deadline);
                    assert_eq!(
                        at,
                        Some(budget),
                        "{market:?} from {from} budget {budget}: elapsed at the deadline"
                    );
                    let past = session_elapsed_ns(calendar, market, from, deadline + 1);
                    assert!(
                        past.is_some_and(|age| age > budget),
                        "{market:?} from {from} budget {budget}: one past"
                    );
                }
            }
            from += 293 * NS_PER_MIN;
        }
    }
    assert!(checked > 5_000, "checked {checked}");
    // Another market's calendar has no deadline (the caller measures the age itself).
    let t = kst("2026-09-22", 10, 0, 0);
    assert_eq!(
        session_budget_end_ns(&kr(), MarketId::Us, t, NS_PER_MIN, 400),
        None
    );
}
