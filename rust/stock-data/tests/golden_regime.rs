//! Golden (S8 B, PLAN ladder 20 PURE KERNEL): market-regime parity with
//! `stockbot/market_data/market_regime.py`.
//!
//! Three tiers, per `plan/impl/IMP-20-KERNEL.md` §11:
//!
//! 1. **hand calculation** — the ADX, Donchian, realized-vol, percentile and
//!    z-score expectations below are each derived in a comment from the formula;
//! 2. **Python parity** — every fixture in this file was run through the Python
//!    original with `.venv/Scripts/python.exe` (2026-09-20) and produced these
//!    exact values, including the float reprs;
//! 3. **adversarial** — warmup, a non-positive bar, a degenerate channel, a
//!    constant series, a zero-dispersion z-score, mixed scales and unordered
//!    bars, each asserting `Ok(None)` (honest-None) or `Err`, never a `0`.
//!
//! Exact `assert_eq!` is used for everything reachable with `+ - * /` only;
//! anything downstream of `ln()` uses [`REL_EPS`], because Rust's and CPython's
//! logarithms are allowed to differ in the last place.

use stock_data::bar::Bar;
use stock_data::error::KernelError;
use stock_data::indicators::wilder_atr;
use stock_data::regime::{
    Board, DemoteAxis, FlowState, KrFlowParams, Posture, ShortState, TrendState, VolatilityState,
    adx, classify_vol, compute_composite_regime, compute_kr_flow_state, compute_market_posture,
    compute_trend_state, compute_volatility_state, donchian_pos, effective_demote_axes,
    effective_manage_regime, percentile_rank, realized_vol, vote_one, zscore_last,
};
use stock_domain::numeric::{Fixed, Price};

/// Relative tolerance for a statistic that passed through `ln()`.
const REL_EPS: f64 = 1e-12;
/// One day in nanoseconds, so fixtures get strictly ascending timestamps.
const DAY_NS: i64 = 86_400_000_000_000;

fn p(raw: i64) -> Price {
    Fixed::new(raw, 0).expect("scale 0 is in contract")
}

fn p2(raw: i64) -> Price {
    Fixed::new(raw, 2).expect("scale 2 is in contract")
}

fn bar(i: i64, open: i64, high: i64, low: i64, close: i64) -> Bar {
    Bar::new(i * DAY_NS, p(open), p(high), p(low), p(close), 1_000).expect("valid fixture bar")
}

fn close_approx(actual: f64, expected: f64) {
    let scale = expected.abs().max(1.0);
    assert!(
        (actual - expected).abs() <= REL_EPS * scale,
        "expected {expected}, got {actual}"
    );
}

fn some_close(actual: Option<f64>, expected: f64) {
    close_approx(actual.expect("value expected, got None"), expected);
}

// ───────────────────────────────── fixtures ──────────────────────────────────

/// 264 bars rising 5 a day: `close = 1000 + 5i`, `high = close + 5`,
/// `low = close - 5`. Every trend axis fires up and the ADX is saturated.
fn rising_264() -> Vec<Bar> {
    (0..264)
        .map(|i| {
            let c = 1000 + 5 * i;
            bar(i, c, c + 5, c - 5, c)
        })
        .collect()
}

/// The mirror image: `close = 2500 - 5i`.
fn falling_264() -> Vec<Bar> {
    (0..264)
        .map(|i| {
            let c = 2500 - 5 * i;
            bar(i, c, c + 5, c - 5, c)
        })
        .collect()
}

/// 264 identical bars — every ratio is exactly 1, so every vote abstains.
fn flat_264() -> Vec<Bar> {
    (0..264).map(|i| bar(i, 1000, 1005, 995, 1000)).collect()
}

/// Closes rise exactly as in [`rising_264`] but every bar shares one wide
/// channel (`high = 3000`, `low = 500`), so +DM and -DM are zero on every bar
/// and the ADX collapses to 0 while the vote stays at +5.
fn rising_flat_channel_264() -> Vec<Bar> {
    (0..264)
        .map(|i| {
            let c = 1000 + 5 * i;
            bar(i, c, 3000, 500, c)
        })
        .collect()
}

/// Seven bars small enough to run the whole ADX recursion by hand.
///
/// | i | O | H | L | C | TR | +DM | -DM |
/// |---|---|---|---|---|----|-----|-----|
/// | 0 | 100 | 102 | 98 | 100 | — | — | — |
/// | 1 | 100 | 106 | 99 | 105 | max(7, 6, 1) = **7** | up 4 > down -1 → **4** | 0 |
/// | 2 | 105 | 110 | 104 | 109 | max(6, 5, 1) = **6** | up 4 > down -5 → **4** | 0 |
/// | 3 | 109 | 112 | 100 | 101 | max(12, 3, 9) = **12** | up 2 < down 4 → 0 | **4** |
/// | 4 | 101 | 104 | 99 | 103 | max(5, 3, 2) = **5** | up -8 → 0 | **1** |
/// | 5 | 103 | 108 | 102 | 107 | max(6, 5, 1) = **6** | up 4 > down -3 → **4** | 0 |
/// | 6 | 107 | 111 | 106 | 110 | max(5, 4, 1) = **5** | up 3 > down -4 → **3** | 0 |
fn adx_seven() -> Vec<Bar> {
    vec![
        bar(0, 100, 102, 98, 100),
        bar(1, 100, 106, 99, 105),
        bar(2, 105, 110, 104, 109),
        bar(3, 109, 112, 100, 101),
        bar(4, 101, 104, 99, 103),
        bar(5, 103, 108, 102, 107),
        bar(6, 107, 111, 106, 110),
    ]
}

/// 61 bars, flat until bar 40, then `close` moves `step` per bar.
fn posture_series(step: i64) -> Vec<Bar> {
    (0..61)
        .map(|i| {
            let d = step * (i - 40).max(0);
            bar(i, 1000 + d, 1005 + d, 995 + d, 1000 + d)
        })
        .collect()
}

/// `n` bars whose closes alternate `1000` and `1000 + amp`, with a ±1 wick.
fn alternating(amp: i64, n: i64) -> Vec<Bar> {
    (0..n)
        .map(|i| {
            let c = if i % 2 == 0 { 1000 } else { 1000 + amp };
            bar(i, c, c + 1, c - 1, c)
        })
        .collect()
}

/// 300 bars: `calm_amp` for the first 250, then `late_amp`.
fn regime_shift_300(calm_amp: i64, late_amp: i64) -> Vec<Bar> {
    (0..300)
        .map(|i| {
            let amp = if i < 250 { calm_amp } else { late_amp };
            let c = if i % 2 == 0 { 1000 } else { 1000 + amp };
            bar(i, c, c + 1, c - 1, c)
        })
        .collect()
}

// ──────────────────────────────── enum contract ──────────────────────────────

/// The Python string literals survive byte for byte, and serde uses the same
/// spelling — so a serialized regime stays readable on the Python side.
#[test]
fn enum_codes_match_the_python_literals_and_serde() {
    let trend: Vec<&str> = TrendState::ALL.iter().map(|v| v.code()).collect();
    assert_eq!(trend, ["bull", "sideways", "bear"]);
    let short: Vec<&str> = ShortState::ALL.iter().map(|v| v.code()).collect();
    assert_eq!(short, ["up", "down", "flat"]);
    let posture: Vec<&str> = Posture::ALL.iter().map(|v| v.code()).collect();
    assert_eq!(
        posture,
        [
            "correction_in_uptrend",
            "uptrend_run",
            "uptrend_pause",
            "downtrend",
            "bear_rally",
            "basing_watch",
            "range_break_down_watch",
            "range_break_up_watch",
            "range",
        ]
    );
    let vol: Vec<&str> = VolatilityState::ALL.iter().map(|v| v.code()).collect();
    assert_eq!(vol, ["calm", "normal", "elevated", "panic"]);
    let flow: Vec<&str> = FlowState::ALL.iter().map(|v| v.code()).collect();
    assert_eq!(flow, ["foreign_accum", "foreign_distrib", "neutral"]);
    assert_eq!(Board::Kospi.code(), "KOSPI");
    assert_eq!(Board::Kosdaq.code(), "KOSDAQ");
    assert_eq!(DemoteAxis::Vol.code(), "vol");
    assert_eq!(DemoteAxis::Flow.code(), "flow");

    // serde must agree with `code()`, or a persisted label would drift.
    for v in TrendState::ALL {
        assert_eq!(
            serde_json::to_string(&v).expect("serializable"),
            format!("\"{}\"", v.code())
        );
        assert_eq!(TrendState::from_code(v.code()).expect("round-trip"), v);
    }
    for v in Posture::ALL {
        assert_eq!(
            serde_json::to_string(&v).expect("serializable"),
            format!("\"{}\"", v.code())
        );
        assert_eq!(Posture::from_code(v.code()).expect("round-trip"), v);
    }
    for v in VolatilityState::ALL {
        assert_eq!(
            serde_json::to_string(&v).expect("serializable"),
            format!("\"{}\"", v.code())
        );
        assert_eq!(VolatilityState::from_code(v.code()).expect("round-trip"), v);
    }
    for v in FlowState::ALL {
        assert_eq!(
            serde_json::to_string(&v).expect("serializable"),
            format!("\"{}\"", v.code())
        );
        assert_eq!(FlowState::from_code(v.code()).expect("round-trip"), v);
    }
    for v in ShortState::ALL {
        assert_eq!(ShortState::from_code(v.code()).expect("round-trip"), v);
    }
    for v in Board::ALL {
        assert_eq!(Board::from_code(v.code()).expect("round-trip"), v);
    }
    for v in DemoteAxis::ALL {
        assert_eq!(DemoteAxis::from_code(v.code()).expect("round-trip"), v);
    }
}

/// An unknown label is an error, never a silently defaulted state.
#[test]
fn unknown_codes_are_refused_not_defaulted() {
    assert!(TrendState::from_code("BULL").is_err());
    assert!(VolatilityState::from_code("").is_err());
    assert!(Board::from_code("NASDAQ").is_err());
    assert!(Posture::from_code("uptrend").is_err());
}

// ───────────────────────────────── vote_one ──────────────────────────────────

/// Strictly above `hi` / strictly below `lo`; the bounds themselves abstain, and
/// a missing axis contributes `0` rather than voting against.
#[test]
fn vote_one_is_strict_on_both_bounds_and_abstains_on_none() {
    assert_eq!(vote_one(Some(1.0000001), 1.0, -1.0), 1);
    assert_eq!(vote_one(Some(1.0), 1.0, -1.0), 0, "hi bound abstains");
    assert_eq!(vote_one(Some(-1.0), 1.0, -1.0), 0, "lo bound abstains");
    assert_eq!(vote_one(Some(-1.0000001), 1.0, -1.0), -1);
    assert_eq!(vote_one(None, 1.0, -1.0), 0);
    // Donchian passes an asymmetric band, not a mirrored one.
    assert_eq!(vote_one(Some(0.67), 0.66, 0.34), 1);
    assert_eq!(vote_one(Some(0.50), 0.66, 0.34), 0);
    assert_eq!(vote_one(Some(0.33), 0.66, 0.34), -1);
    assert_eq!(vote_one(Some(0.34), 0.66, 0.34), 0);
}

// ─────────────────────────────── donchian_pos ────────────────────────────────

/// Hand calculation: over the last 3 bars of [`adx_seven`] the channel is
/// `high = 111`, `low = 99`, so `(110 - 99) / 12 = 11/12`. Over all 7 it is
/// `high = 112`, `low = 98`, so `(110 - 98) / 14 = 12/14`.
/// Python parity: `0.9166666666666666` and `0.8571428571428571`.
#[test]
fn donchian_position_is_the_close_inside_the_channel() {
    let bars = adx_seven();
    assert_eq!(
        donchian_pos(&bars, 3).expect("valid"),
        Some(11.0 / 12.0),
        "11/12 = 0.9166666666666666"
    );
    assert_eq!(
        donchian_pos(&bars, 7).expect("valid"),
        Some(12.0 / 14.0),
        "12/14 = 0.8571428571428571"
    );
}

/// Short history and a degenerate (zero-width) channel are both honest `None` —
/// a flat channel has no position, and `0.5` would fabricate a neutral vote.
#[test]
fn donchian_position_is_none_on_warmup_and_on_a_degenerate_channel() {
    let bars = adx_seven();
    assert_eq!(donchian_pos(&bars, 8).expect("valid"), None);
    let flat: Vec<Bar> = (0..5).map(|i| bar(i, 100, 100, 100, 100)).collect();
    assert_eq!(donchian_pos(&flat, 5).expect("valid"), None);
}

/// `n == 0` is refused. Python's `bars[-0:]` silently widened to the whole
/// series there; the sole call site passes 60, so nothing depended on it.
#[test]
fn donchian_position_refuses_a_zero_window() {
    assert!(matches!(
        donchian_pos(&adx_seven(), 0),
        Err(KernelError::InvalidWindow)
    ));
}

// ────────────────────────────────── adx ──────────────────────────────────────

/// Full hand calculation on [`adx_seven`] with `period = 2`.
///
/// Wilder-smoothed (seed = sum of the first 2, then `prior - prior/2 + cur`):
/// * TR   `[7, 6, 12, 5, 6, 5]` → `[13, 18.5, 14.25, 13.125, 11.5625]`
/// * +DM  `[4, 4, 0, 0, 4, 3]`  → `[8, 4, 2, 5, 5.5]`
/// * -DM  `[0, 0, 4, 1, 0, 0]`  → `[0, 4, 3, 1.5, 0.75]`
///
/// `DX = 100·|+DI − −DI| / (+DI + −DI)`:
/// * `(13, 8, 0)`        → +DI 61.538, −DI 0      → **100**
/// * `(18.5, 4, 4)`      → equal DIs              → **0**
/// * `(14.25, 2, 3)`     → 14.035 vs 21.053       → **20**
/// * `(13.125, 5, 1.5)`  → 38.095 vs 11.429       → **53.846153846…**
/// * `(11.5625, 5.5, .75)` → 47.568 vs 6.486      → **76**
///
/// ADX = mean of the first 2 DX, then Wilder RMA:
/// `(100+0)/2 = 50` → `(50+20)/2 = 35` → `(35+53.846…)/2 = 44.423…`
/// → `(44.423…+76)/2 = ` **60.21153846153847**, which is what Python printed.
#[test]
fn adx_matches_the_hand_computed_wilder_recursion() {
    let got = adx(&adx_seven(), 2).expect("valid").expect("enough bars");
    assert_eq!(got, 60.21153846153847);
    // period 3 on the same bars, Python parity.
    let got3 = adx(&adx_seven(), 3).expect("valid").expect("enough bars");
    assert_eq!(got3, 44.97516673761885);
}

/// Fewer than `2·period + 1` bars, and `period == 0`, are honest `None`.
///
/// This deliberately differs from `indicators::wilder_atr`, which refuses a zero
/// period with `InvalidWindow`: the Python `_adx` returns `None` for `period < 1`
/// and the port keeps that.
#[test]
fn adx_is_none_on_warmup_and_on_a_zero_period() {
    assert_eq!(adx(&adx_seven(), 14).expect("valid"), None);
    assert_eq!(adx(&adx_seven(), 0).expect("valid"), None);
}

/// A perfectly ordered advance saturates the DX at 100; a channel that never
/// moves produces zero directional movement and an ADX of exactly 0 — reported,
/// not skipped.
#[test]
fn adx_saturates_on_a_pure_trend_and_is_zero_without_directional_movement() {
    assert_eq!(adx(&rising_264(), 14).expect("valid"), Some(100.0));
    assert_eq!(adx(&falling_264(), 14).expect("valid"), Some(100.0));
    assert_eq!(adx(&flat_264(), 14).expect("valid"), Some(0.0));
    assert_eq!(
        adx(&rising_flat_channel_264(), 14).expect("valid"),
        Some(0.0)
    );
}

// ───────────────────────────── compute_trend_state ───────────────────────────

/// Python parity, `rising_264`: vote +5 with a saturated ADX → `bull`, and every
/// raw metric preserved.
#[test]
fn trend_state_is_bull_on_a_clean_advance() {
    let (state, m) = compute_trend_state(&rising_264())
        .expect("valid")
        .expect("enough bars");
    assert_eq!(state, TrendState::Bull);
    assert_eq!(m.vote, 5);
    assert_eq!(m.ma200_dist_pct, Some(27.372764786795045));
    assert_eq!(m.ma50_200_spread_pct, Some(20.632737276478675));
    assert_eq!(m.ma200_slope_20d_pct, Some(5.822416302765654));
    assert_eq!(m.ret_63d_pct, Some(15.749999999999996));
    assert_eq!(m.donchian_60_pos, Some(0.9836065573770492));
    assert_eq!(m.adx_14, Some(100.0));
}

/// Python parity, `falling_264`: vote -5 with a saturated ADX → `bear`.
#[test]
fn trend_state_is_bear_on_a_clean_decline() {
    let (state, m) = compute_trend_state(&falling_264())
        .expect("valid")
        .expect("enough bars");
    assert_eq!(state, TrendState::Bear);
    assert_eq!(m.vote, -5);
    assert_eq!(m.ma200_dist_pct, Some(-29.56909361069836));
    assert_eq!(m.ma50_200_spread_pct, Some(-22.288261515601782));
    assert_eq!(m.ma200_slope_20d_pct, Some(-5.610098176718092));
    assert_eq!(m.ret_63d_pct, Some(-20.999999999999996));
    assert_eq!(m.donchian_60_pos, Some(0.01639344262295082));
    assert_eq!(m.adx_14, Some(100.0));
}

/// A flat tape abstains on every axis (`vote = 0`) and lands on `sideways` with
/// the Donchian position exactly mid-channel.
#[test]
fn trend_state_is_sideways_when_every_axis_abstains() {
    let (state, m) = compute_trend_state(&flat_264())
        .expect("valid")
        .expect("enough bars");
    assert_eq!(state, TrendState::Sideways);
    assert_eq!(m.vote, 0);
    assert_eq!(m.ma200_dist_pct, Some(0.0));
    assert_eq!(m.ma50_200_spread_pct, Some(0.0));
    assert_eq!(m.ma200_slope_20d_pct, Some(0.0));
    assert_eq!(m.ret_63d_pct, Some(0.0));
    assert_eq!(m.donchian_60_pos, Some(0.5));
    assert_eq!(m.adx_14, Some(0.0));
}

/// **The ADX gate.** Same closes as the `bull` fixture — vote is still +5 — but
/// the channel never moves, so ADX(14) is 0 and the label must fall back to
/// `sideways`. This is the branch a "vote only" port would silently get wrong.
#[test]
fn trend_state_falls_back_to_sideways_when_the_adx_is_weak() {
    let (state, m) = compute_trend_state(&rising_flat_channel_264())
        .expect("valid")
        .expect("enough bars");
    assert_eq!(state, TrendState::Sideways);
    assert_eq!(m.vote, 5, "the vote itself is unchanged");
    assert_eq!(m.adx_14, Some(0.0));
    assert_eq!(m.donchian_60_pos, Some(0.726));
}

/// 263 bars is one short of the 264-bar requirement → honest `None`.
#[test]
fn trend_state_is_none_one_bar_below_the_warmup_boundary() {
    let bars = rising_264();
    assert!(compute_trend_state(&bars[..263]).expect("valid").is_none());
    assert!(compute_trend_state(&bars[..264]).expect("valid").is_some());
    assert!(compute_trend_state(&[]).expect("valid").is_none());
}

/// A non-positive low anywhere in the history makes the classification `None` —
/// a corrupt bar must never be quietly relabelled `sideways`.
#[test]
fn trend_state_refuses_a_non_positive_bar_instead_of_calling_it_sideways() {
    let mut bars = rising_264();
    bars[0] = Bar::new(0, p(1000), p(1005), p(0), p(1000), 1_000).expect("legal bar");
    assert!(compute_trend_state(&bars).expect("valid").is_none());
}

/// Malformed series are errors, not values: two price grids in one series is a
/// merge bug upstream, and a non-ascending timestamp means the history is not a
/// history.
#[test]
fn trend_state_refuses_mixed_scales_and_unordered_bars() {
    let mut bars = rising_264();
    bars[10] = Bar::new(
        10 * DAY_NS,
        p2(100_000),
        p2(100_500),
        p2(99_500),
        p2(100_000),
        1,
    )
    .expect("legal bar");
    assert!(matches!(
        compute_trend_state(&bars),
        Err(KernelError::MixedScale { .. })
    ));

    let mut swapped = rising_264();
    swapped.swap(5, 6);
    assert!(matches!(
        compute_trend_state(&swapped),
        Err(KernelError::UnorderedBars(_))
    ));
}

// ────────────────────────── compute_market_posture ───────────────────────────

/// One posture row: the bar series, the short direction it produces, and the
/// three (long trend -> posture) pairs it must map to.
type PostureCase<'a> = (&'a [Bar], ShortState, [(TrendState, Posture); 3]);

/// The full `_POSTURE_MATRIX`: three short directions x three long trends, each
/// against the Python label and the Python metrics.
#[test]
fn posture_matrix_is_exhaustive_and_matches_python() {
    let down = posture_series(-10);
    let up = posture_series(10);
    let flat = posture_series(0);

    let cases: [PostureCase; 3] = [
        (
            down.as_slice(),
            ShortState::Down,
            [
                (TrendState::Bull, Posture::CorrectionInUptrend),
                (TrendState::Sideways, Posture::RangeBreakDownWatch),
                (TrendState::Bear, Posture::Downtrend),
            ],
        ),
        (
            up.as_slice(),
            ShortState::Up,
            [
                (TrendState::Bull, Posture::UptrendRun),
                (TrendState::Sideways, Posture::RangeBreakUpWatch),
                (TrendState::Bear, Posture::BearRally),
            ],
        ),
        (
            flat.as_slice(),
            ShortState::Flat,
            [
                (TrendState::Bull, Posture::UptrendPause),
                (TrendState::Sideways, Posture::Range),
                (TrendState::Bear, Posture::BasingWatch),
            ],
        ),
    ];

    for (bars, short, expected) in cases {
        for (trend, posture) in expected {
            let (got, m) = compute_market_posture(bars, Some(trend))
                .expect("valid")
                .expect("enough bars");
            assert_eq!(got, posture, "{trend:?} x {short:?}");
            assert_eq!(m.short_state, short);
        }
    }

    // Python metrics, exactly.
    let (_, m) = compute_market_posture(&down, Some(TrendState::Bull))
        .expect("valid")
        .expect("enough bars");
    assert_eq!(m.ret_20d_pct, Some(-19.999999999999996));
    assert_eq!(m.dd_from_high_60d_pct, Some(-20.398009950248753));
    assert_eq!(m.ma20_dist_pct, Some(-10.61452513966481));
    assert_eq!(m.ma50_dist_pct, Some(-16.49269311064718));

    let (_, m) = compute_market_posture(&up, Some(TrendState::Bull))
        .expect("valid")
        .expect("enough bars");
    assert_eq!(m.ret_20d_pct, Some(19.999999999999996));
    assert_eq!(m.dd_from_high_60d_pct, Some(-0.4149377593360981));
    assert_eq!(m.ma20_dist_pct, Some(8.597285067873294));
    assert_eq!(m.ma50_dist_pct, Some(15.163147792706333));

    let (_, m) = compute_market_posture(&flat, Some(TrendState::Bull))
        .expect("valid")
        .expect("enough bars");
    assert_eq!(m.ret_20d_pct, Some(0.0));
    assert_eq!(m.dd_from_high_60d_pct, Some(-0.497512437810943));
    assert_eq!(m.ma20_dist_pct, Some(0.0));
    assert_eq!(m.ma50_dist_pct, Some(0.0));
}

/// The two gates: no long label → no posture (half a label is a fabrication),
/// and one bar below 61 → `None`.
#[test]
fn posture_is_none_without_a_trend_label_or_below_the_warmup() {
    let flat = posture_series(0);
    assert!(
        compute_market_posture(&flat, None)
            .expect("valid")
            .is_none()
    );
    assert!(
        compute_market_posture(&flat[..60], Some(TrendState::Bull))
            .expect("valid")
            .is_none()
    );
    assert!(
        compute_market_posture(&flat, Some(TrendState::Bull))
            .expect("valid")
            .is_some()
    );
}

/// A non-positive low refuses the posture too, and a bad series is an error.
#[test]
fn posture_refuses_corrupt_and_malformed_input() {
    let mut bars = posture_series(0);
    bars[3] = Bar::new(3 * DAY_NS, p(1000), p(1005), p(0), p(1000), 1).expect("legal bar");
    assert!(
        compute_market_posture(&bars, Some(TrendState::Bull))
            .expect("valid")
            .is_none()
    );

    let mut swapped = posture_series(0);
    swapped.swap(1, 2);
    assert!(matches!(
        compute_market_posture(&swapped, Some(TrendState::Bull)),
        Err(KernelError::UnorderedBars(_))
    ));
    // Without a trend label the bars are never read, so a bad series is still
    // `Ok(None)` — the Python short-circuit is preserved.
    assert!(
        compute_market_posture(&swapped, None)
            .expect("short-circuits before the series check")
            .is_none()
    );
}

// ────────────────────── effective regime / demote axes ───────────────────────

/// The whole 4x5x4 table (`trend` x `vol` x `flow`), against Python.
///
/// Only `bull` demotes; `bear` keeps its direction whatever the volatility
/// (risk-reducing labels are never softened), and a missing axis is fail-open.
#[test]
fn effective_manage_regime_demotes_only_bull_and_only_on_a_firing_axis() {
    let trends = [
        Some(TrendState::Bull),
        Some(TrendState::Sideways),
        Some(TrendState::Bear),
        None,
    ];
    let vols = [
        Some(VolatilityState::Calm),
        Some(VolatilityState::Normal),
        Some(VolatilityState::Elevated),
        Some(VolatilityState::Panic),
        None,
    ];
    let flows = [
        Some(FlowState::ForeignAccum),
        Some(FlowState::ForeignDistrib),
        Some(FlowState::Neutral),
        None,
    ];

    for t in trends {
        for v in vols {
            for f in flows {
                let axes = effective_demote_axes(t, v, f);
                let eff = effective_manage_regime(t, v, f);

                let mut expected_axes: Vec<DemoteAxis> = Vec::new();
                if t == Some(TrendState::Bull) {
                    if matches!(
                        v,
                        Some(VolatilityState::Elevated) | Some(VolatilityState::Panic)
                    ) {
                        expected_axes.push(DemoteAxis::Vol);
                    }
                    if f == Some(FlowState::ForeignDistrib) {
                        expected_axes.push(DemoteAxis::Flow);
                    }
                }
                assert_eq!(axes, expected_axes, "axes for {t:?}/{v:?}/{f:?}");

                let expected_eff = match t {
                    None => None,
                    Some(_) if !expected_axes.is_empty() => Some(TrendState::Sideways),
                    Some(other) => Some(other),
                };
                assert_eq!(eff, expected_eff, "regime for {t:?}/{v:?}/{f:?}");
            }
        }
    }

    // Spot checks against the printed Python rows, including axis ORDER.
    assert_eq!(
        effective_demote_axes(
            Some(TrendState::Bull),
            Some(VolatilityState::Elevated),
            Some(FlowState::ForeignDistrib)
        ),
        vec![DemoteAxis::Vol, DemoteAxis::Flow]
    );
    assert_eq!(
        effective_demote_axes(
            Some(TrendState::Bull),
            Some(VolatilityState::Calm),
            Some(FlowState::ForeignDistrib)
        ),
        vec![DemoteAxis::Flow]
    );
    assert_eq!(
        effective_manage_regime(
            Some(TrendState::Bear),
            Some(VolatilityState::Panic),
            Some(FlowState::ForeignDistrib)
        ),
        Some(TrendState::Bear)
    );
    assert_eq!(
        effective_manage_regime(Some(TrendState::Bull), None, None),
        Some(TrendState::Bull),
        "an unobserved axis is fail-open, never a penalty"
    );
}

// ───────────────────────── compute_composite_regime ──────────────────────────

/// The full 3x4 cohort label table, plus the two "half a pair" cases.
#[test]
fn composite_regime_covers_the_whole_table() {
    let expected = [
        ("bull_calm", TrendState::Bull, VolatilityState::Calm),
        ("bull_normal", TrendState::Bull, VolatilityState::Normal),
        ("bull_elevated", TrendState::Bull, VolatilityState::Elevated),
        ("bull_panic", TrendState::Bull, VolatilityState::Panic),
        ("sideways_calm", TrendState::Sideways, VolatilityState::Calm),
        (
            "sideways_normal",
            TrendState::Sideways,
            VolatilityState::Normal,
        ),
        (
            "sideways_elevated",
            TrendState::Sideways,
            VolatilityState::Elevated,
        ),
        (
            "sideways_panic",
            TrendState::Sideways,
            VolatilityState::Panic,
        ),
        ("bear_calm", TrendState::Bear, VolatilityState::Calm),
        ("bear_normal", TrendState::Bear, VolatilityState::Normal),
        ("bear_elevated", TrendState::Bear, VolatilityState::Elevated),
        ("bear_panic", TrendState::Bear, VolatilityState::Panic),
    ];
    for (label, t, v) in expected {
        assert_eq!(
            compute_composite_regime(Some(t), Some(v)).as_deref(),
            Some(label)
        );
    }
    assert_eq!(
        compute_composite_regime(None, Some(VolatilityState::Calm)),
        None
    );
    assert_eq!(compute_composite_regime(Some(TrendState::Bull), None), None);
    assert_eq!(compute_composite_regime(None, None), None);
}

// ──────────────────────────── realized volatility ────────────────────────────

/// Hand calculation on `[100, 110, 100, 110, 100, 110]` with `window = 5`.
///
/// The five log-returns are `+r, -r, +r, -r, +r` with `r = ln(1.1)`, so the mean
/// is `r/5` and the sample variance (`ddof = 1`) is
/// `(3·(0.8r)² + 2·(1.2r)²)/4 = 1.2·r²`. The annualized percentage is therefore
/// `sqrt(1.2)·r·sqrt(252)·100 ≈ 165.741`; Python printed
/// `165.74108679498337`.
#[test]
fn realized_vol_matches_the_hand_computed_sample_deviation() {
    let closes = [p(100), p(110), p(100), p(110), p(100), p(110)];
    let got = realized_vol(&closes, 5)
        .expect("valid")
        .expect("enough data");
    close_approx(got, 165.74108679498337);

    let r: f64 = 1.1f64.ln();
    close_approx(got, (1.2f64 * r * r).sqrt() * 252.0f64.sqrt() * 100.0);
}

/// Too small a window, too little history, and a non-positive close are all
/// honest `None` — a log-return has no defined value there.
#[test]
fn realized_vol_is_none_on_a_degenerate_window_or_a_non_positive_close() {
    assert_eq!(realized_vol(&[p(100), p(110)], 1).expect("valid"), None);
    assert_eq!(realized_vol(&[p(100), p(110)], 2).expect("valid"), None);
    assert_eq!(
        realized_vol(&[p(100), p(0), p(110), p(105)], 3).expect("valid"),
        None
    );
    // A perfectly flat series has zero dispersion — that is a real 0, not a gap.
    let flat = [p(100); 10];
    assert_eq!(realized_vol(&flat, 5).expect("valid"), Some(0.0));
}

/// Two price grids in one close series is a merge bug, not something to
/// normalize behind the caller's back.
#[test]
fn realized_vol_refuses_mixed_scales() {
    assert!(matches!(
        realized_vol(&[p(100), p2(11_000), p(100)], 2),
        Err(KernelError::MixedScale { .. })
    ));
}

// ────────────────────────────── percentile rank ──────────────────────────────

/// Mid-rank: `(#(x < v) + #(x <= v)) / (2N) · 100`.
///
/// For `[1, 2, 3, 4]` and `v = 3`: `(2 + 3)/8 · 100 = 62.5`; `v = 4` gives
/// `(3 + 4)/8 · 100 = 87.5` — **not** 100, which is the whole point: a strict
/// `<=` rank would read the top of any series as `panic`.
#[test]
fn percentile_rank_places_ties_in_the_middle() {
    let series = [1.0, 2.0, 3.0, 4.0];
    assert_eq!(percentile_rank(&series, 3.0), Some(62.5));
    assert_eq!(percentile_rank(&series, 4.0), Some(87.5));
    assert_eq!(percentile_rank(&series, 1.0), Some(12.5));
    assert_eq!(percentile_rank(&[2.0; 5], 2.0), Some(50.0));
    assert_eq!(percentile_rank(&[], 1.0), None);
}

// ─────────────────────────── compute_volatility_state ────────────────────────

/// KOSPI absolute fallback (no percentile history): each of the four bands, at
/// the amplitude Python was run with.
///
/// `rv20` values printed by Python: `9.743` (calm, `< 12`), `16.206` (normal),
/// `25.853` (elevated, `>= 22`), `35.443` (panic, `>= 35`).
#[test]
fn volatility_absolute_fallback_covers_every_kospi_band() {
    let cases = [
        (
            6_i64,
            VolatilityState::Calm,
            9.74294117050875,
            0.7000000000000001,
        ),
        (
            10,
            VolatilityState::Normal,
            16.20600577110786,
            1.0999999999999999,
        ),
        (
            16,
            VolatilityState::Elevated,
            25.852767292832702,
            1.7000000000000002,
        ),
        (22, VolatilityState::Panic, 35.44272714176391, 2.3),
    ];
    for (amp, state, rv20, atr_pct) in cases {
        let bars = alternating(amp, 61);
        let (got, m) = compute_volatility_state(&bars, Board::Kospi)
            .expect("valid")
            .expect("enough bars");
        assert_eq!(got, state, "amplitude {amp}");
        some_close(m.rv20_annual_pct, rv20);
        assert_eq!(m.atr_pct, Some(atr_pct));
        assert_eq!(m.rv20_percentile, None, "no percentile history at 61 bars");
        assert_eq!(m.atr_percentile, None);
        assert_eq!(m.vol_of_vol_z, None);

        // KOSDAQ refuses the absolute cut outright.
        assert!(
            compute_volatility_state(&bars, Board::Kosdaq)
                .expect("valid")
                .is_none(),
            "KOSDAQ must stay honest-None at amplitude {amp}"
        );
    }
}

/// 60 bars is one short of the 61-bar requirement, and a non-positive low
/// refuses the classification entirely.
#[test]
fn volatility_state_is_none_below_the_warmup_or_on_a_corrupt_bar() {
    assert!(
        compute_volatility_state(&alternating(10, 60), Board::Kospi)
            .expect("valid")
            .is_none()
    );
    let mut bars = alternating(10, 61);
    bars[0] = Bar::new(0, p(1000), p(1001), p(0), p(1000), 1).expect("legal bar");
    assert!(
        compute_volatility_state(&bars, Board::Kospi)
            .expect("valid")
            .is_none()
    );
}

/// The percentile path, on 300 bars whose volatility jumps at bar 250.
///
/// Python parity: `rv20_percentile = 94.642857…` (just under the 95 panic cut),
/// `atr_percentile = 97.977…` (over the 80 elevated cut) → `elevated`, and the
/// vol-of-vol z is `None` because the last 20 rv values are identical.
/// The board is irrelevant once a percentile exists — KOSDAQ agrees.
#[test]
fn volatility_percentile_path_matches_python_and_ignores_the_board() {
    let bars = regime_shift_300(6, 22);
    let (state, m) = compute_volatility_state(&bars, Board::Kospi)
        .expect("valid")
        .expect("enough bars");
    assert_eq!(state, VolatilityState::Elevated);
    some_close(m.rv20_annual_pct, 35.44272714176391);
    some_close(m.rv60_annual_pct, 31.745013803276407);
    some_close(m.atr_pct, 2.2090301624201167);
    some_close(m.rv20_percentile, 94.64285714285714);
    some_close(m.atr_percentile, 97.97794117647058);
    assert_eq!(
        m.vol_of_vol_z, None,
        "a constant trailing rv window has no dispersion"
    );

    let (kosdaq_state, _) = compute_volatility_state(&bars, Board::Kosdaq)
        .expect("valid")
        .expect("enough bars");
    assert_eq!(kosdaq_state, VolatilityState::Elevated);
}

/// The mirror image — volatility collapses at bar 250 — lands on `calm` with a
/// low percentile on both axes.
#[test]
fn volatility_percentile_path_reports_calm_when_the_tape_quietens() {
    let (state, m) = compute_volatility_state(&regime_shift_300(22, 6), Board::Kospi)
        .expect("valid")
        .expect("enough bars");
    assert_eq!(state, VolatilityState::Calm);
    some_close(m.rv20_annual_pct, 9.74294117050875);
    some_close(m.rv60_annual_pct, 17.239808984261597);
    some_close(m.atr_pct, 0.7379435129290668);
    some_close(m.rv20_percentile, 5.357142857142857);
    some_close(m.atr_percentile, 0.1838235294117647);
}

/// A perfectly flat tape has `rv20 == 0.0` — a real measurement, not a gap — so
/// KOSPI reads `calm` and the ATR percentage is still reported.
#[test]
fn volatility_state_reports_a_true_zero_rather_than_a_missing_value() {
    let flat: Vec<Bar> = (0..61).map(|i| bar(i, 1000, 1001, 999, 1000)).collect();
    let (state, m) = compute_volatility_state(&flat, Board::Kospi)
        .expect("valid")
        .expect("enough bars");
    assert_eq!(state, VolatilityState::Calm);
    assert_eq!(m.rv20_annual_pct, Some(0.0));
    assert_eq!(m.rv60_annual_pct, Some(0.0));
    assert_eq!(m.atr_pct, Some(0.2));
    // The ATR itself agrees with the shared indicator kernel.
    let atr = wilder_atr(&flat, 14).expect("valid").expect("enough bars");
    assert_eq!(atr.stat(), 2.0);
}

/// Every branch of the classification table, at and around its thresholds.
///
/// The percentile rule takes precedence; `atr_pctile` is a secondary axis that
/// simply does not vote when absent; with no percentile the absolute cut is
/// KOSPI-only and KOSDAQ stays `None`.
#[test]
fn classify_vol_boundaries_are_exact() {
    use VolatilityState::*;
    // panic: rv percentile >= 95 ...
    assert_eq!(
        classify_vol(None, Some(95.0), None, None, Board::Kospi),
        Some(Panic)
    );
    assert_eq!(
        classify_vol(None, Some(94.999_999_999), None, None, Board::Kospi),
        Some(Elevated)
    );
    // ... or vol-of-vol z >= 2 together with rv percentile >= 75.
    assert_eq!(
        classify_vol(None, Some(75.0), None, Some(2.0), Board::Kospi),
        Some(Panic)
    );
    assert_eq!(
        classify_vol(None, Some(74.999_999_999), None, Some(2.0), Board::Kospi),
        Some(Normal),
        "the z axis cannot fire below the 75 percentile"
    );
    assert_eq!(
        classify_vol(None, Some(75.0), None, Some(1.999_999_999), Board::Kospi),
        Some(Elevated)
    );
    // elevated: rv >= 75, or the ATR percentile alone at >= 80.
    assert_eq!(
        classify_vol(None, Some(10.0), Some(80.0), None, Board::Kospi),
        Some(Elevated)
    );
    assert_eq!(
        classify_vol(None, Some(10.0), Some(79.999_999_999), None, Board::Kospi),
        Some(Normal),
        "rv <= 20 is calm only when the ATR axis agrees"
    );
    // calm: rv <= 20 and (ATR absent, or ATR <= 30).
    assert_eq!(
        classify_vol(None, Some(20.0), None, None, Board::Kospi),
        Some(Calm)
    );
    assert_eq!(
        classify_vol(None, Some(20.000_000_1), None, None, Board::Kospi),
        Some(Normal)
    );
    assert_eq!(
        classify_vol(None, Some(20.0), Some(30.0), None, Board::Kospi),
        Some(Calm)
    );
    assert_eq!(
        classify_vol(None, Some(20.0), Some(30.000_000_1), None, Board::Kospi),
        Some(Normal)
    );
    // absolute fallback, KOSPI only.
    assert_eq!(
        classify_vol(Some(35.0), None, None, None, Board::Kospi),
        Some(Panic)
    );
    assert_eq!(
        classify_vol(Some(34.999_999_9), None, None, None, Board::Kospi),
        Some(Elevated)
    );
    assert_eq!(
        classify_vol(Some(22.0), None, None, None, Board::Kospi),
        Some(Elevated)
    );
    assert_eq!(
        classify_vol(Some(21.999_999_9), None, None, None, Board::Kospi),
        Some(Normal)
    );
    assert_eq!(
        classify_vol(Some(12.0), None, None, None, Board::Kospi),
        Some(Normal),
        "12.0 is the normal floor, not calm"
    );
    assert_eq!(
        classify_vol(Some(11.999_999_9), None, None, None, Board::Kospi),
        Some(Calm)
    );
    assert_eq!(
        classify_vol(Some(11.0), None, None, None, Board::Kosdaq),
        None
    );
    assert_eq!(classify_vol(None, None, None, None, Board::Kospi), None);
    // A percentile makes the board irrelevant.
    assert_eq!(
        classify_vol(None, Some(96.0), None, None, Board::Kosdaq),
        Some(Panic)
    );
}

// ───────────────────────────────── kr flow ───────────────────────────────────

/// Hand calculation: 19 zeros then `100`, window 20.
///
/// mean = `5`, sample variance = `(19·25 + 95²)/19 = 500`, so `sd = √500 =
/// 22.36068` and `z = 95/22.36068 = 4.2485291572496`. Python printed
/// `4.2485291572496005`.
#[test]
fn kr_flow_z_score_matches_the_hand_computed_spike() {
    let mut foreign = [0.0f64; 20];
    foreign[19] = 100.0;
    let mut inst = [0.0f64; 20];
    inst[19] = 50.0;

    let (state, m) = compute_kr_flow_state(&foreign, &inst, KrFlowParams::default())
        .expect("valid")
        .expect("enough history");
    assert_eq!(state, FlowState::ForeignAccum);
    some_close(m.foreign_net_z20, 4.2485291572496005);
    some_close(m.inst_net_z20, 4.2485291572496005);
    assert_eq!(m.foreign_cum5_krw, Some(100.0));
    assert_eq!(m.foreign_cum20_krw, Some(100.0));
    close_approx(95.0 / 500.0f64.sqrt(), 4.2485291572496005);

    let mut sold = [0.0f64; 20];
    sold[19] = -100.0;
    let (state, m) = compute_kr_flow_state(&sold, &inst, KrFlowParams::default())
        .expect("valid")
        .expect("enough history");
    assert_eq!(state, FlowState::ForeignDistrib);
    some_close(m.foreign_net_z20, -4.2485291572496005);
    assert_eq!(m.foreign_cum5_krw, Some(-100.0));
}

/// A mild oscillation stays `neutral` (`z = 0.9747 < 1.0`), and the institution
/// axis reports its own honest `None` when it has no dispersion.
#[test]
fn kr_flow_is_neutral_inside_the_threshold_band() {
    let foreign: Vec<f64> = (0..20).map(|i| 10.0 + f64::from(i % 2)).collect();
    let inst = [5.0f64; 20];
    let (state, m) = compute_kr_flow_state(&foreign, &inst, KrFlowParams::default())
        .expect("valid")
        .expect("enough history");
    assert_eq!(state, FlowState::Neutral);
    some_close(m.foreign_net_z20, 0.9746794344808966);
    assert_eq!(
        m.inst_net_z20, None,
        "a constant institution series has no z-score"
    );
    assert_eq!(m.foreign_cum5_krw, Some(53.0));
    assert_eq!(m.foreign_cum20_krw, Some(210.0));
}

/// The threshold is inclusive on both sides: `z = 0` with `z_threshold = 0`
/// classifies as accumulation, and the same `z` with the default threshold is
/// neutral. The short cumulative sums are `None` because the history is shorter
/// than 5 — never `0.0`.
#[test]
fn kr_flow_threshold_is_inclusive_and_short_sums_stay_none() {
    let vals = [1.0, -1.0, 0.0];
    let zero_th = KrFlowParams::new(3, 0.0).expect("valid params");
    let (state, m) = compute_kr_flow_state(&vals, &vals, zero_th)
        .expect("valid")
        .expect("enough history");
    assert_eq!(state, FlowState::ForeignAccum);
    assert_eq!(m.foreign_net_z20, Some(0.0));
    assert_eq!(m.foreign_cum5_krw, None);
    assert_eq!(m.foreign_cum20_krw, None);

    let one_th = KrFlowParams::new(3, 1.0).expect("valid params");
    let (state, _) = compute_kr_flow_state(&vals, &vals, one_th)
        .expect("valid")
        .expect("enough history");
    assert_eq!(state, FlowState::Neutral);
}

/// Short history and a zero-dispersion series both yield `None` for the whole
/// classification — a missing measurement is not `neutral`.
#[test]
fn kr_flow_is_none_on_short_history_and_zero_dispersion() {
    let short = [1.0f64; 19];
    assert!(
        compute_kr_flow_state(&short, &short, KrFlowParams::default())
            .expect("valid")
            .is_none()
    );
    let flat = [3.0f64; 20];
    assert!(
        compute_kr_flow_state(&flat, &flat, KrFlowParams::default())
            .expect("valid")
            .is_none()
    );
    let mut with_nan = [1.0f64; 20];
    with_nan[5] = f64::NAN;
    assert!(
        compute_kr_flow_state(&with_nan, &flat, KrFlowParams::default())
            .expect("valid")
            .is_none()
    );
}

/// The two Python `ValueError`s become constructor refusals, so an invalid
/// window or threshold can never reach the computation.
#[test]
fn kr_flow_params_refuse_the_python_value_errors() {
    for bad in [0usize, 1] {
        assert!(matches!(
            KrFlowParams::new(bad, 1.0),
            Err(KernelError::InvalidParameter { name: "window", .. })
        ));
    }
    for bad in [-1.0, f64::NAN, f64::INFINITY] {
        assert!(matches!(
            KrFlowParams::new(20, bad),
            Err(KernelError::InvalidParameter {
                name: "z_threshold",
                ..
            })
        ));
    }
    assert_eq!(KrFlowParams::default().window(), 20);
    assert_eq!(KrFlowParams::default().z_threshold(), 1.0);
    assert!(matches!(
        zscore_last(&[1.0, 2.0], 1),
        Err(KernelError::InvalidParameter { name: "window", .. })
    ));
}

/// The z-score helper on its own: hand values, plus the two honest-`None`
/// branches.
#[test]
fn zscore_last_is_honest_about_short_and_flat_input() {
    let mut spike = [0.0f64; 20];
    spike[19] = 100.0;
    some_close(zscore_last(&spike, 20).expect("valid"), 4.2485291572496005);
    assert_eq!(zscore_last(&[7.0; 20], 20).expect("valid"), None);
    assert_eq!(zscore_last(&[1.0, 2.0], 3).expect("valid"), None);
    assert_eq!(zscore_last(&[1.0, -1.0, 0.0], 3).expect("valid"), Some(0.0));
}
