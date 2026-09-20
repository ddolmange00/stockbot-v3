//! Golden (S8 B, PLAN ladder 20 PURE KERNEL): KR and US data-quality gate parity.
//!
//! Three layers of evidence, per `IMP-20-KERNEL.md` §11:
//!
//! 1. **Hand calculation.** The ADV arithmetic, the calendar-day gap ceiling
//!    (`max_stale_sessions_gap + 4`) and the legacy "more than one calendar day
//!    behind" rule are written out with their numbers.
//! 2. **Python parity.** Every verdict, symbol list and reason string below was
//!    measured by running `stockbot/market_data/gates/data_quality_gate.py` and
//!    `stockbot/market_data/us_gates.py` in the repository venv
//!    (`.venv/Scripts/python.exe`); the probe output is recorded in the S8 B
//!    worker report.
//! 3. **Boundary / malformed / unknown.** Thresholds to ±1 tick, an unreadable
//!    bar date, an empty scan, a mixed-scale refusal and a non-finite
//!    threshold.
//!
//! KR fixtures use scale-0 prices (KRX quotes in whole won); US fixtures use
//! scale-2 prices (USD cents). `math.isfinite` on a price and Python's
//! `isinstance` guards have no Rust counterpart — integer ticks make them
//! structural — so the cases that remain are positivity, ordering and the four
//! `f64` statistics, which keep their full non-finite check.

use std::collections::BTreeMap;

use chrono::NaiveDate;
use stock_data::error::KernelError;
use stock_data::quality::{
    ADV_WINDOW, DEFAULT_MAX_STALE_SESSIONS_GAP, DEFAULT_PROVIDER, HISTORY_HOLE_SLACK_DAYS, Ohlc,
    QualityBar, QualityBarStats, QualityStatus, UsBarsSpec, UsDailyBar, UsLiquidityParams,
    UsLiquidityReason, UsQualityReason, bar_is_sane, check_quality, check_us_bars_quality,
    check_us_liquidity, is_corrupt, is_stale, py_float_repr,
};
use stock_domain::numeric::Price;

// ── fixture helpers ─────────────────────────────────────────────────────────

fn day(year: i32, month: u32, date: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(year, month, date).expect("fixture date is civil")
}

fn price(raw: i64, scale: u8) -> Price {
    Price::new(raw, scale).expect("fixture scale is in range")
}

fn ohlc(open: i64, high: i64, low: i64, close: i64, scale: u8) -> Ohlc {
    Ohlc::new(
        price(open, scale),
        price(high, scale),
        price(low, scale),
        price(close, scale),
    )
    .expect("fixture prices share one scale")
}

/// The statistics of a healthy Samsung Electronics bar.
fn healthy_stats() -> QualityBarStats {
    QualityBarStats {
        market_cap_krw: 4.2e14,
        avg_volume_20: 900_000.0,
        atr_14: 1_500.0,
        rvol: 1.11,
    }
}

/// KRX bar at whole-won scale: open 70000, high 71000, low 69500, close 70500.
fn kr_bar() -> QualityBar {
    QualityBar::new(
        Some(day(2026, 9, 18)),
        ohlc(70_000, 71_000, 69_500, 70_500, 0),
        1_000_000,
        healthy_stats(),
    )
}

fn kr_bar_with(prices: (i64, i64, i64, i64), volume: i64, stats: QualityBarStats) -> QualityBar {
    QualityBar::new(
        Some(day(2026, 9, 18)),
        ohlc(prices.0, prices.1, prices.2, prices.3, 0),
        volume,
        stats,
    )
}

fn kr_bar_dated(trading_date: Option<NaiveDate>) -> QualityBar {
    QualityBar::new(
        trading_date,
        ohlc(70_000, 71_000, 69_500, 70_500, 0),
        1_000_000,
        healthy_stats(),
    )
}

fn scan(pairs: Vec<(&str, QualityBar)>) -> BTreeMap<String, QualityBar> {
    pairs
        .into_iter()
        .map(|(symbol, bar)| (symbol.to_string(), bar))
        .collect()
}

/// US daily bar in cents: `open = close`, `high = close + 1.00`,
/// `low = close - 1.00`, matching the Python probe's helper.
fn us_bar(date: (i32, u32, u32), close_cents: i64, volume: i64) -> UsDailyBar {
    UsDailyBar::new(
        day(date.0, date.1, date.2),
        ohlc(
            close_cents,
            close_cents + 100,
            close_cents - 100,
            close_cents,
            2,
        ),
        volume,
    )
}

fn us_series(dates: &[(i32, u32, u32)]) -> Vec<UsDailyBar> {
    dates
        .iter()
        .map(|date| us_bar(*date, 1_000, 1_000))
        .collect()
}

const SEPT_WEEK: [(i32, u32, u32); 5] = [
    (2026, 9, 14),
    (2026, 9, 15),
    (2026, 9, 16),
    (2026, 9, 17),
    (2026, 9, 18),
];

fn spec(min_bars: usize) -> UsBarsSpec {
    UsBarsSpec::new(day(2026, 9, 18), min_bars)
}

fn liquidity(min_price_usd: f64, min_adv_usd: f64) -> UsLiquidityParams {
    UsLiquidityParams::new(min_price_usd, min_adv_usd).expect("fixture thresholds are finite")
}

// ── 1. KR corrupt classification ────────────────────────────────────────────

#[test]
fn corrupt_classification_matches_python() {
    assert!(!is_corrupt(&kr_bar()), "healthy");

    // Non-positive prices.
    assert!(is_corrupt(&kr_bar_with(
        (0, 71_000, 69_500, 70_500),
        1_000_000,
        healthy_stats()
    )));
    assert!(is_corrupt(&kr_bar_with(
        (70_000, 71_000, 69_500, -1),
        1_000_000,
        healthy_stats()
    )));
    // Negative volume.
    assert!(is_corrupt(&kr_bar_with(
        (70_000, 71_000, 69_500, 70_500),
        -1,
        healthy_stats()
    )));
    // Impossible OHLC orderings: high < low, high < close, low > open.
    assert!(is_corrupt(&kr_bar_with(
        (70_000, 69_000, 69_500, 69_200),
        1_000_000,
        healthy_stats()
    )));
    assert!(is_corrupt(&kr_bar_with(
        (70_000, 70_000, 69_500, 70_500),
        1_000_000,
        healthy_stats()
    )));
    assert!(is_corrupt(&kr_bar_with(
        (70_000, 71_000, 70_600, 70_500),
        1_000_000,
        healthy_stats()
    )));

    // Negative statistics.
    let mut stats = healthy_stats();
    stats.atr_14 = -0.5;
    assert!(is_corrupt(&kr_bar_with(
        (70_000, 71_000, 69_500, 70_500),
        1_000_000,
        stats
    )));
    let mut stats = healthy_stats();
    stats.avg_volume_20 = -1.0;
    assert!(is_corrupt(&kr_bar_with(
        (70_000, 71_000, 69_500, 70_500),
        1_000_000,
        stats
    )));
}

#[test]
fn non_finite_statistics_are_corrupt_not_silently_healthy() {
    // NaN compares `false` against every inequality, so without the explicit
    // finiteness check these bars would be stamped OK.
    for mutate in [
        |stats: &mut QualityBarStats| stats.rvol = f64::NAN,
        |stats: &mut QualityBarStats| stats.atr_14 = f64::NAN,
        |stats: &mut QualityBarStats| stats.market_cap_krw = f64::INFINITY,
        |stats: &mut QualityBarStats| stats.avg_volume_20 = f64::NEG_INFINITY,
    ] {
        let mut stats = healthy_stats();
        mutate(&mut stats);
        assert!(is_corrupt(&kr_bar_with(
            (70_000, 71_000, 69_500, 70_500),
            1_000_000,
            stats
        )));
    }
}

// ── 2. KR stale classification ──────────────────────────────────────────────

#[test]
fn stale_classification_matches_python() {
    let reference = day(2026, 9, 18);
    let stale_at = |bar_date: (i32, u32, u32), exact: bool| {
        is_stale(
            &kr_bar_dated(Some(day(bar_date.0, bar_date.1, bar_date.2))),
            reference,
            exact,
        )
    };
    // exact: only the reference session itself is fresh, in either direction.
    assert!(!stale_at((2026, 9, 18), true));
    assert!(stale_at((2026, 9, 17), true));
    assert!(stale_at((2026, 9, 21), true)); // future-dated / partial leak
    // legacy: stale iff more than one calendar day behind. A newer bar passes.
    assert!(!stale_at((2026, 9, 18), false));
    assert!(!stale_at((2026, 9, 17), false));
    assert!(stale_at((2026, 9, 16), false));
    assert!(stale_at((2026, 9, 15), false));
    assert!(!stale_at((2026, 9, 21), false));
    // An unreadable bar date is stale, never "probably today" (Python's
    // `strptime` ValueError branch).
    assert!(is_stale(&kr_bar_dated(None), reference, false));
    assert!(is_stale(&kr_bar_dated(None), reference, true));
}

// ── 3. KR scan verdict ──────────────────────────────────────────────────────

#[test]
fn an_empty_scan_is_stale_not_ok() {
    let result = check_quality(&BTreeMap::new(), day(2026, 9, 18), DEFAULT_PROVIDER, None);
    assert_eq!(result.status(), QualityStatus::Stale);
    assert_eq!(result.provider(), "pykrx");
    assert!(result.corrupt_symbols().is_empty());
    assert!(result.stale_symbols().is_empty());
    assert!(result.dirty_symbols().is_empty());
}

#[test]
fn a_clean_scan_is_ok() {
    let bars = scan(vec![("005930", kr_bar()), ("000660", kr_bar())]);
    let result = check_quality(&bars, day(2026, 9, 18), DEFAULT_PROVIDER, None);
    assert_eq!(result.status(), QualityStatus::Ok);
    assert_eq!(result.to_data_quality().status.code(), "OK");
    assert!(result.to_data_quality().stale_symbols.is_empty());
    // The provider name is carried through untouched.
    let named = check_quality(&bars, day(2026, 9, 18), "kis", None);
    assert_eq!(named.provider(), "kis");
}

#[test]
fn corrupt_never_masks_stale() {
    // The legacy single-status return dropped the stale list whenever any
    // corrupt symbol existed; both lists survive now, disjoint and sorted.
    let mut nan_stats = healthy_stats();
    nan_stats.rvol = f64::NAN;
    let bars = scan(vec![
        (
            "005930",
            kr_bar_with((0, 71_000, 69_500, 70_500), 1_000_000, healthy_stats()),
        ),
        ("000660", kr_bar_dated(Some(day(2026, 9, 15)))),
        ("035720", kr_bar()),
        (
            "005380",
            kr_bar_with((70_000, 71_000, 69_500, 70_500), 1_000_000, nan_stats),
        ),
    ]);
    let result = check_quality(&bars, day(2026, 9, 18), DEFAULT_PROVIDER, None);
    assert_eq!(result.status(), QualityStatus::Corrupt);
    assert_eq!(result.corrupt_symbols(), ["005380", "005930"]);
    assert_eq!(result.stale_symbols(), ["000660"]);
    assert_eq!(result.dirty_symbols(), ["000660", "005380", "005930"]);
    // The file stamp carries the winning-status list, byte-identical to the
    // legacy single-status stamp.
    let stamp = result.to_data_quality();
    assert_eq!(stamp.status.code(), "CORRUPT");
    assert_eq!(stamp.stale_symbols, ["005380", "005930"]);
}

#[test]
fn a_premarket_scan_uses_the_expected_session_not_the_calendar_gap() {
    // Monday premarket: `trading_date` is 09-21, the freshest completed session
    // is Friday 09-18. Without `expected_bar_date` the legacy rule marks the
    // whole universe stale across the weekend gap.
    let fresh = scan(vec![("005930", kr_bar_dated(Some(day(2026, 9, 18))))]);
    let legacy = check_quality(&fresh, day(2026, 9, 21), DEFAULT_PROVIDER, None);
    assert_eq!(legacy.status(), QualityStatus::Stale);
    assert_eq!(legacy.stale_symbols(), ["005930"]);

    let exact = check_quality(
        &fresh,
        day(2026, 9, 21),
        DEFAULT_PROVIDER,
        Some(day(2026, 9, 18)),
    );
    assert_eq!(exact.status(), QualityStatus::Ok);

    // With the expected session supplied, a lagging symbol is still caught.
    let mixed = scan(vec![
        ("005930", kr_bar_dated(Some(day(2026, 9, 18)))),
        ("000660", kr_bar_dated(Some(day(2026, 9, 17)))),
    ]);
    let result = check_quality(
        &mixed,
        day(2026, 9, 21),
        DEFAULT_PROVIDER,
        Some(day(2026, 9, 18)),
    );
    assert_eq!(result.status(), QualityStatus::Stale);
    assert_eq!(result.stale_symbols(), ["000660"]);
}

#[test]
fn mixed_price_scales_are_refused_at_the_boundary() {
    let refused = Ohlc::new(
        price(70_000, 0),
        price(71_000, 2),
        price(69_500, 0),
        price(70_500, 0),
    );
    assert!(matches!(
        refused,
        Err(KernelError::MixedScale { left: 0, right: 2 })
    ));
}

// ── 4. US bar integrity ─────────────────────────────────────────────────────

#[test]
fn us_bar_sanity_matches_python() {
    assert!(bar_is_sane(&us_bar((2026, 9, 18), 1_000, 1_000)));
    // open <= 0 (the helper sets open = close).
    assert!(!bar_is_sane(&us_bar((2026, 9, 18), 0, 1_000)));
    // close < 0.
    assert!(!bar_is_sane(&UsDailyBar::new(
        day(2026, 9, 18),
        ohlc(1_000, 1_100, 950, -100, 2),
        1_000
    )));
    // high < low.
    assert!(!bar_is_sane(&UsDailyBar::new(
        day(2026, 9, 18),
        ohlc(1_000, 900, 950, 920, 2),
        1_000
    )));
    // negative volume fails; zero volume is sane (a no-trade session).
    assert!(!bar_is_sane(&us_bar((2026, 9, 18), 1_000, -1)));
    assert!(bar_is_sane(&us_bar((2026, 9, 18), 1_000, 0)));
    // Python's `math.isfinite` case has no Rust counterpart: an integer-tick
    // price cannot be NaN, and an `i64` volume cannot be inf.
}

#[test]
fn us_history_happy_path_and_look_ahead_cut() {
    let verdict = check_us_bars_quality(&us_series(&SEPT_WEEK), &spec(3));
    assert!(verdict.ok);
    assert_eq!(verdict.reason, None);
    assert_eq!(verdict.bars.len(), 5);

    // A bar dated after the latest completed session is dropped, never fed to
    // momentum/RVOL math.
    let with_partial: Vec<UsDailyBar> = us_series(&SEPT_WEEK)
        .into_iter()
        .chain(std::iter::once(us_bar((2026, 9, 21), 1_000, 1_000)))
        .collect();
    let verdict = check_us_bars_quality(&with_partial, &spec(3));
    assert!(verdict.ok);
    assert_eq!(verdict.bars.len(), 5);
    assert_eq!(verdict.bars[4].date(), day(2026, 9, 18));
}

#[test]
fn us_history_failures_carry_the_python_reasons() {
    let reason = |bars: &[UsDailyBar], min_bars: usize| {
        let verdict = check_us_bars_quality(bars, &spec(min_bars));
        assert!(!verdict.ok);
        (
            verdict.reason.clone().expect("a failure names itself"),
            verdict.bars.len(),
        )
    };

    // Everything after the cutoff, and the empty input: nothing to judge.
    assert_eq!(
        reason(&[us_bar((2026, 9, 21), 1_000, 1_000)], 1),
        (UsQualityReason::NoCompletedBars, 0)
    );
    assert_eq!(reason(&[], 1), (UsQualityReason::NoCompletedBars, 0));

    // A broken row fails the whole symbol, and the series is withheld.
    let mut corrupt = us_series(&SEPT_WEEK[..4]);
    corrupt.push(us_bar((2026, 9, 18), 0, 1_000));
    assert_eq!(
        reason(&corrupt, 3),
        (UsQualityReason::CorruptBar(day(2026, 9, 18)), 0)
    );

    // Duplicates and disorder are the same defect.
    assert_eq!(
        reason(
            &us_series(&[(2026, 9, 14), (2026, 9, 14), (2026, 9, 15), (2026, 9, 18)]),
            2
        ),
        (UsQualityReason::UnsortedOrDuplicateDates, 0)
    );
    assert_eq!(
        reason(
            &us_series(&[(2026, 9, 15), (2026, 9, 14), (2026, 9, 18)]),
            2
        ),
        (UsQualityReason::UnsortedOrDuplicateDates, 0)
    );

    // A lagging tail and a short history keep the bars they saw.
    assert_eq!(
        reason(&us_series(&SEPT_WEEK[..4]), 2),
        (UsQualityReason::StaleTail(day(2026, 9, 17)), 4)
    );
    assert_eq!(
        reason(&us_series(&SEPT_WEEK), 10),
        (UsQualityReason::ShortHistory(5), 5)
    );

    // Reason strings, byte for byte.
    assert_eq!(
        UsQualityReason::CorruptBar(day(2026, 9, 18)).message(),
        "corrupt_bar:20260918"
    );
    assert_eq!(
        UsQualityReason::StaleTail(day(2026, 9, 17)).message(),
        "stale_tail:20260917"
    );
    assert_eq!(
        UsQualityReason::ShortHistory(5).message(),
        "short_history:5"
    );
    assert_eq!(
        UsQualityReason::NoCompletedBars.message(),
        "no_completed_bars"
    );
    assert_eq!(
        UsQualityReason::UnsortedOrDuplicateDates.message(),
        "unsorted_or_duplicate_dates"
    );
}

#[test]
fn us_history_hole_ceiling_is_the_gap_plus_weekend_slack() {
    // Ceiling = max_stale_sessions_gap + 4 = 9 calendar days by default.
    assert_eq!(DEFAULT_MAX_STALE_SESSIONS_GAP + HISTORY_HOLE_SLACK_DAYS, 9);
    // 09-09 → 09-18 is exactly 9 days: allowed.
    let at_limit = us_series(&[(2026, 9, 9), (2026, 9, 18)]);
    assert!(check_us_bars_quality(&at_limit, &spec(2)).ok);

    // 09-08 → 09-18 is 10 days: refused, and the verdict keeps the series.
    let past_limit = us_series(&[(2026, 9, 8), (2026, 9, 18)]);
    let verdict = check_us_bars_quality(&past_limit, &spec(2));
    assert!(!verdict.ok);
    assert_eq!(
        verdict.reason,
        Some(UsQualityReason::HistoryHole {
            previous: day(2026, 9, 8),
            current: day(2026, 9, 18),
        })
    );
    assert_eq!(verdict.bars.len(), 2);
    assert_eq!(
        verdict.reason.expect("named").message(),
        "history_hole:20260908->20260918"
    );

    // A tighter ceiling turns the allowed gap into a refusal.
    let tighter = UsBarsSpec {
        max_stale_sessions_gap: 4,
        ..spec(2)
    };
    let verdict = check_us_bars_quality(&at_limit, &tighter);
    assert!(!verdict.ok);
    assert_eq!(
        verdict.reason.expect("named").message(),
        "history_hole:20260909->20260918"
    );
}

// ── 5. US liquidity ─────────────────────────────────────────────────────────

/// 20 sessions of $10.00 × 1,000 shares = $10,000 ADV (hand calculation).
fn flat_twenty() -> Vec<UsDailyBar> {
    (1..=20)
        .map(|d| us_bar((2026, 9, d), 1_000, 1_000))
        .collect()
}

#[test]
fn liquidity_thresholds_are_exclusive_at_the_floor() {
    let bars = flat_twenty();
    assert_eq!(bars.len(), ADV_WINDOW);

    // ADV exactly at the floor passes (`adv < min` is strict).
    let pass = check_us_liquidity(&bars, &liquidity(5.0, 10_000.0));
    assert!(pass.ok);
    assert_eq!(pass.adv20_usd, Some(10_000.0));
    assert_eq!(pass.reason, None);

    // One ε above the floor fails, and the ADV is still reported.
    let fail = check_us_liquidity(&bars, &liquidity(5.0, 10_000.000_001));
    assert!(!fail.ok);
    assert_eq!(fail.adv20_usd, Some(10_000.0));
    assert_eq!(fail.reason.expect("named").message(), "adv_below_min:10000");

    // The price floor behaves the same way, and ADV is not computed when the
    // price cut already fired.
    assert!(check_us_liquidity(&bars, &liquidity(10.0, 1.0)).ok);
    let below = check_us_liquidity(&bars, &liquidity(10.000_001, 1.0));
    assert!(!below.ok);
    assert_eq!(below.adv20_usd, None);
    assert_eq!(
        below.reason.expect("named").message(),
        "price_below_min:10.0"
    );
}

#[test]
fn liquidity_window_is_the_last_twenty_sessions() {
    // One enormous session before the window must not lift the average.
    let mut bars = vec![us_bar((2026, 8, 1), 1_000, 1_000_000)];
    bars.extend(flat_twenty());
    let verdict = check_us_liquidity(&bars, &liquidity(5.0, 10_001.0));
    assert!(!verdict.ok);
    assert_eq!(verdict.adv20_usd, Some(10_000.0));

    // Hand calculation with varying bars: sum((10+d) * 100d) / 20 = 24_850.
    let mixed: Vec<UsDailyBar> = (1..=20)
        .map(|d| us_bar((2026, 9, d), (10 + i64::from(d)) * 100, i64::from(d) * 100))
        .collect();
    let verdict = check_us_liquidity(&mixed, &liquidity(5.0, 1.0));
    assert!(verdict.ok);
    assert_eq!(verdict.adv20_usd, Some(24_850.0));

    // A shorter series averages over what it has, not over 20.
    let single = [us_bar((2026, 9, 18), 700, 3)];
    let verdict = check_us_liquidity(&single, &liquidity(5.0, 1.0));
    assert!(verdict.ok);
    assert_eq!(verdict.adv20_usd, Some(21.0));
}

#[test]
fn liquidity_refuses_an_empty_series_and_a_non_finite_threshold() {
    let verdict = check_us_liquidity(&[], &liquidity(5.0, 1.0));
    assert!(!verdict.ok);
    assert_eq!(verdict.adv20_usd, None);
    assert_eq!(verdict.reason, Some(UsLiquidityReason::NoBars));
    assert_eq!(UsLiquidityReason::NoBars.message(), "no_bars");

    // Python would compare every symbol against NaN and pass them all; the
    // port fails closed at the parameter boundary instead.
    assert!(matches!(
        UsLiquidityParams::new(f64::NAN, 1.0),
        Err(KernelError::NonFinite("min_price_usd"))
    ));
    assert!(matches!(
        UsLiquidityParams::new(5.0, f64::INFINITY),
        Err(KernelError::NonFinite("min_adv_usd"))
    ));
}

#[test]
fn price_reason_renders_the_python_float_repr() {
    // Python interpolates `str(float)`: an integral value keeps its `.0`.
    assert_eq!(py_float_repr(3.0), "3.0");
    assert_eq!(py_float_repr(3.5), "3.5");
    assert_eq!(py_float_repr(10.0), "10.0");
    assert_eq!(py_float_repr(-0.25), "-0.25");
    assert_eq!(py_float_repr(f64::NAN), "nan");
    assert_eq!(py_float_repr(f64::INFINITY), "inf");

    let cheap = [us_bar((2026, 9, 18), 350, 100)];
    assert_eq!(
        check_us_liquidity(&cheap, &liquidity(5.0, 1.0))
            .reason
            .expect("named")
            .message(),
        "price_below_min:3.5"
    );
    let round = [us_bar((2026, 9, 18), 300, 100)];
    assert_eq!(
        check_us_liquidity(&round, &liquidity(5.0, 1.0))
            .reason
            .expect("named")
            .message(),
        "price_below_min:3.0"
    );
}
