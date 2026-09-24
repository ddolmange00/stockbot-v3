//! Golden (S-4b, `WAVE4_CONTRACT` C14): the v1 daily breakout detectors —
//! `stock_data::structure::breakout`.
//!
//! Four tiers:
//!
//! 1. **Python parity** — `fixtures/breakout_parity.json`, written by
//!    `fixtures/gen_breakout_parity.py` with the repository venv (2026-09-24),
//!    holds what the legacy `detect_52w_breakout`, `detect_rectangle_breakout`
//!    and `is_stale_breakout` returned on hand-built boundary series and on
//!    **every window** of two seeded regime-switching series (134 52-week and
//!    312 / 326 rectangle evaluations, 6 and 214 of them breakouts). Every
//!    integer, flag, state and reason must match exactly; every reported
//!    statistic bit for bit, except the base CV, whose sample standard deviation
//!    this crate computes two-pass (`quant::numeric::stdev`, one ulp from
//!    `statistics.stdev`).
//! 2. **Boundaries** — each threshold's success boundary and the next failure
//!    boundary: in the fixture (proximity, bullish, CV, volume ratio, warmup, box
//!    width, confirm, near band, alternation, touches) and swept across price
//!    magnitudes here (52-week proximity, rectangle confirm, stale entry).
//! 3. **The one legacy float divergence** — the legacy rectangle confirms a
//!    close *equal* to `box_top × 1.005` (`1.0 + 0.005` is below 1.005 in
//!    binary); the exact rule does not. Pinned on the fixture case and on the
//!    generator's scan.
//! 4. **Malformed** — corrupt, unordered and mixed-scale bars, parameters that
//!    could never evaluate, non-positive prices: each an `Err`.

use std::collections::BTreeMap;

use serde::Deserialize;
use stock_data::bar::Bar;
use stock_data::error::KernelError;
use stock_data::structure::breakout::{
    Detection, Detector, ExactMean, MOMENTUM_52W_MIN_BARS, Momentum52wFacts, Momentum52wParams,
    RECTANGLE_BASE_WINDOW, RECTANGLE_MIN_BARS, RectangleFacts, RectangleParams, RectangleState,
    STALE_BREAKOUT_BP, breakout_is_stale, momentum_52w, momentum_52w_facts, rectangle,
    rectangle_facts,
};
use stock_domain::numeric::{Fixed, Price, RoundMode};

const FIXTURE: &str = include_str!("fixtures/breakout_parity.json");
/// One day in nanoseconds; bar `i` of a series is stamped `i` days.
const DAY_NS: i64 = 86_400_000_000_000;

/// A Python float, carried in the fixture as its `repr` string: `serde_json`'s
/// default number parser is not correctly rounded (it can land one ulp off),
/// `str::parse` is, so the bit-exact comparisons below compare Python's bits.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Py(f64);

impl<'de> Deserialize<'de> for Py {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        text.parse().map(Py).map_err(serde::de::Error::custom)
    }
}

/// A float field of a heterogeneous sweep row (a `repr` string, see [`Py`]).
fn float(value: &serde_json::Value) -> f64 {
    value
        .as_str()
        .expect("a float repr")
        .parse()
        .expect("a float")
}

#[derive(Deserialize)]
struct Parity {
    momentum_params: BTreeMap<String, serde_json::Value>,
    rectangle_params: BTreeMap<String, serde_json::Value>,
    stale_breakout_pct_swing: Py,
    series: BTreeMap<String, Vec<[i64; 5]>>,
    momentum: Vec<MomentumCase>,
    rectangle: Vec<RectangleCase>,
    sweeps: Vec<Sweep>,
    stale: Vec<StaleCase>,
    boundary_scan: BoundaryScan,
}

#[derive(Deserialize)]
struct MomentumCase {
    id: String,
    series: String,
    start: usize,
    end: usize,
    patches: Vec<[i64; 6]>,
    legacy: Option<MomentumLegacy>,
}

#[derive(Debug, Deserialize)]
struct MomentumLegacy {
    is_breakout: bool,
    close: i64,
    high_52w: i64,
    base_cv: Py,
    vrat: Py,
    reasons: Vec<String>,
}

#[derive(Deserialize)]
struct RectangleCase {
    id: String,
    series: String,
    start: usize,
    end: usize,
    patches: Vec<[i64; 6]>,
    params: Option<ParamOverrides>,
    legacy: Option<RectangleLegacy>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ParamOverrides {
    reversal_min_pct: Option<Py>,
    reversal_atr_mult: Option<Py>,
    use_trend_filter: Option<bool>,
}

#[derive(Debug, Deserialize)]
struct RectangleLegacy {
    is_rectangle_breakout: bool,
    near_breakout: bool,
    state: String,
    box_top: Py,
    box_bottom: Py,
    box_width_pct: Py,
    box_length_bars: usize,
    top_touches: usize,
    bottom_touches: usize,
    top_dispersion_pct: Py,
    bottom_dispersion_pct: Py,
    alternation_ok: bool,
    close: i64,
    close_vs_top_pct: Py,
    breakout_margin_pct: Py,
    ma_trend: Py,
    reasons: Vec<String>,
}

#[derive(Deserialize)]
struct Sweep {
    seed: u64,
    rows: Vec<[i64; 5]>,
    momentum: Vec<Vec<serde_json::Value>>,
    rectangle: Vec<Vec<serde_json::Value>>,
}

#[derive(Deserialize)]
struct StaleCase {
    last: Fixed,
    level: Fixed,
    legacy: bool,
    note: String,
}

#[derive(Deserialize)]
struct BoundaryScan {
    proximity: Tally<serde_json::Value>,
    rectangle_confirm: Tally<ConfirmRow>,
    stale: BTreeMap<String, Tally<StaleRow>>,
}

#[derive(Deserialize)]
struct Tally<T> {
    checked: u64,
    divergent: u64,
    sample: Vec<T>,
}

#[derive(Deserialize)]
struct ConfirmRow {
    sum: i64,
    count: i64,
    close: i64,
}

#[derive(Deserialize)]
struct StaleRow {
    last: i64,
    level: i64,
    legacy: bool,
}

fn parity() -> Parity {
    serde_json::from_str(FIXTURE).expect("fixture parses")
}

fn p(raw: i64) -> Price {
    Fixed::new(raw, 0).expect("scale 0 is in contract")
}

fn p2(raw: i64) -> Price {
    Fixed::new(raw, 2).expect("scale 2 is in contract")
}

/// Bars from `[open, high, low, close, volume]` rows, bar `i` stamped
/// `(first + i)` days.
fn bars_from(rows: &[[i64; 5]], first: usize) -> Vec<Bar> {
    rows.iter()
        .enumerate()
        .map(|(i, r)| {
            let ts = i64::try_from(first + i).expect("small index") * DAY_NS;
            Bar::new(ts, p(r[0]), p(r[1]), p(r[2]), p(r[3]), r[4]).expect("valid fixture bar")
        })
        .collect()
}

fn case_bars(
    parity: &Parity,
    series: &str,
    start: usize,
    end: usize,
    patches: &[[i64; 6]],
) -> Vec<Bar> {
    let mut rows = parity.series[series].clone();
    for patch in patches {
        let index = usize::try_from(patch[0]).expect("patch index");
        rows[index] = [patch[1], patch[2], patch[3], patch[4], patch[5]];
    }
    bars_from(&rows[start..end], start)
}

fn bp(fraction: &serde_json::Value) -> i64 {
    (float(fraction) * 10_000.0).round() as i64
}

fn int(value: &serde_json::Value) -> usize {
    usize::try_from(value.as_u64().expect("an integer")).expect("fits")
}

/// Relative closeness for the one statistic that is not bit-exact.
fn close_to(port: f64, legacy: f64) -> bool {
    (port - legacy).abs() <= 4.0 * f64::EPSILON * legacy.abs().max(f64::MIN_POSITIVE)
}

fn assert_momentum(id: &str, legacy: &MomentumLegacy, facts: &Momentum52wFacts) {
    assert_eq!(facts.is_breakout, legacy.is_breakout, "{id}");
    assert_eq!(facts.close, p(legacy.close), "{id}");
    assert_eq!(facts.high_52w, p(legacy.high_52w), "{id}");
    assert_eq!(facts.vrat, legacy.vrat.0, "{id}: vrat is bit-exact");
    assert!(
        close_to(facts.base_cv, legacy.base_cv.0),
        "{id}: base_cv {} vs {}",
        facts.base_cv,
        legacy.base_cv.0
    );
    assert_eq!(facts.reasons(), legacy.reasons, "{id}");
}

fn legacy_ma(ma_trend: Py) -> Option<f64> {
    // The legacy writes -1.0 for "not computed" (rectangle_breakout.py:281).
    (ma_trend.0 != -1.0).then_some(ma_trend.0)
}

/// Everything but the verdict: the rails, the statistics and the geometry.
fn assert_rectangle_measures(id: &str, legacy: &RectangleLegacy, facts: &RectangleFacts) {
    assert_eq!(facts.box_top.stat(), legacy.box_top.0, "{id}: box_top");
    assert_eq!(
        facts.box_bottom.stat(),
        legacy.box_bottom.0,
        "{id}: box_bottom"
    );
    assert_eq!(facts.box_width, legacy.box_width_pct.0, "{id}: box_width");
    assert_eq!(facts.box_length_bars, legacy.box_length_bars, "{id}");
    assert_eq!(facts.top_touches, legacy.top_touches, "{id}");
    assert_eq!(facts.bottom_touches, legacy.bottom_touches, "{id}");
    assert_eq!(facts.box_top.count() as usize, legacy.top_touches, "{id}");
    assert_eq!(
        facts.box_bottom.count() as usize,
        legacy.bottom_touches,
        "{id}"
    );
    assert_eq!(facts.top_dispersion, legacy.top_dispersion_pct.0, "{id}");
    assert_eq!(
        facts.bottom_dispersion, legacy.bottom_dispersion_pct.0,
        "{id}"
    );
    assert_eq!(facts.alternation_ok, legacy.alternation_ok, "{id}");
    assert_eq!(facts.close, p(legacy.close), "{id}");
    assert_eq!(facts.close_vs_top, legacy.close_vs_top_pct.0, "{id}");
    assert_eq!(facts.breakout_margin, legacy.breakout_margin_pct.0, "{id}");
    assert_eq!(facts.ma_trend, legacy_ma(legacy.ma_trend), "{id}");
}

fn assert_rectangle(id: &str, legacy: &RectangleLegacy, facts: &RectangleFacts) {
    assert_rectangle_measures(id, legacy, facts);
    assert_eq!(
        facts.is_rectangle_breakout, legacy.is_rectangle_breakout,
        "{id}"
    );
    assert_eq!(facts.near_breakout, legacy.near_breakout, "{id}");
    assert_eq!(facts.state.label(), legacy.state, "{id}");
    assert_eq!(facts.reasons, legacy.reasons, "{id}");
}

fn rectangle_params(overrides: Option<&ParamOverrides>) -> Option<RectangleParams> {
    let o = overrides?;
    let mut params = RectangleParams::default();
    if let Some(v) = o.reversal_min_pct {
        params.swing.reversal_min_pct = v.0;
    }
    if let Some(v) = o.reversal_atr_mult {
        params.swing.reversal_atr_mult = v.0;
    }
    if let Some(v) = o.use_trend_filter {
        params.use_trend_filter = v;
    }
    Some(params)
}

// ── 1. Python parity ────────────────────────────────────────────────────────

#[test]
fn default_parameters_are_the_legacy_values() {
    let parity = parity();
    let m = &parity.momentum_params;
    let mp = Momentum52wParams::default();
    assert_eq!(mp.min_bars, int(&m["breakout_min_bars"]));
    assert_eq!(mp.min_bars, MOMENTUM_52W_MIN_BARS);
    assert_eq!(mp.high_window, int(&m["high_window"]));
    assert_eq!(mp.proximity_bp, bp(&m["breakout_proximity"]));
    assert_eq!(mp.base_window, int(&m["base_window"]));
    assert_eq!(mp.base_max_cv_bp, bp(&m["base_max_cv"]));
    assert_eq!(mp.vrat_window, int(&m["vrat_window"]));
    assert_eq!(mp.min_vrat_bp, bp(&m["breakout_min_vrat"]));

    let r = &parity.rectangle_params;
    let rp = RectangleParams::default();
    assert_eq!(rp.min_bars, int(&r["min_bars"]));
    assert_eq!(rp.min_bars, RECTANGLE_MIN_BARS);
    assert_eq!(rp.base_window, int(&r["base_window"]));
    assert_eq!(rp.base_window, RECTANGLE_BASE_WINDOW);
    assert_eq!(rp.ma_trend, int(&r["ma_trend"]));
    assert_eq!(
        rp.use_trend_filter,
        r["use_trend_filter"].as_bool().expect("bool")
    );
    assert_eq!(rp.min_touches_per_rail, int(&r["min_touches_per_rail"]));
    assert_eq!(rp.level_tol_bp, bp(&r["level_tol"]));
    assert_eq!(rp.min_range_bp, bp(&r["min_range_pct"]));
    assert_eq!(rp.max_range_bp, bp(&r["max_range_pct"]));
    assert_eq!(rp.confirm_bp, bp(&r["confirm_pct"]));
    assert_eq!(rp.near_breakout_bp, bp(&r["near_breakout_pct"]));
    assert_eq!(rp.swing.atr_period, int(&r["atr_period"]));
    assert_eq!(rp.swing.reversal_min_pct, float(&r["reversal_min_pct"]));
    assert_eq!(rp.swing.reversal_atr_mult, float(&r["reversal_atr_mult"]));
    assert_eq!(rp.swing.min_leg_bars, int(&r["min_leg_bars"]));

    assert_eq!(
        (parity.stale_breakout_pct_swing.0 * 10_000.0).round() as i64,
        STALE_BREAKOUT_BP
    );
}

#[test]
fn momentum_cases_match_the_legacy_detector() {
    let parity = parity();
    assert_eq!(parity.momentum.len(), 13);
    for case in &parity.momentum {
        let bars = case_bars(&parity, &case.series, case.start, case.end, &case.patches);
        let facts = momentum_52w_facts(&bars, None).expect("well formed");
        match (&case.legacy, &facts) {
            (None, None) => {}
            (Some(legacy), Some(facts)) => assert_momentum(&case.id, legacy, facts),
            (legacy, facts) => panic!("{}: legacy {legacy:?} vs port {facts:?}", case.id),
        }
        let detection = momentum_52w(&bars).expect("well formed");
        let expected = case.legacy.as_ref().is_some_and(|l| l.is_breakout);
        assert_eq!(detection.is_some(), expected, "{}", case.id);
        if let Some(d) = detection {
            let last = bars.last().expect("non-empty");
            assert_eq!(d.detector, Detector::Momentum52w);
            assert_eq!(
                d.breakout_level,
                p(case.legacy.as_ref().expect("legacy").high_52w)
            );
            assert_eq!(d.base_low, None, "the 52-week detector stamps no support");
            assert_eq!(d.bar_index, bars.len() - 1);
            assert_eq!(d.bar_ts_ns, last.ts_ns());
        }
    }
}

#[test]
fn rectangle_cases_match_the_legacy_detector() {
    let parity = parity();
    assert_eq!(parity.rectangle.len(), 23);
    for case in &parity.rectangle {
        let bars = case_bars(&parity, &case.series, case.start, case.end, &case.patches);
        let params = rectangle_params(case.params.as_ref());
        let facts = rectangle_facts(&bars, params.as_ref()).expect("well formed");
        match (&case.legacy, &facts) {
            (None, None) => {}
            (Some(legacy), Some(facts)) if case.id == "confirm_exact" => {
                // Tier 3: the one boundary the legacy float gets wrong.
                assert_rectangle_measures(&case.id, legacy, facts);
                assert!(
                    legacy.is_rectangle_breakout,
                    "legacy confirms the equal close"
                );
                assert_eq!(legacy.state, "broke_out");
                assert!(!facts.is_rectangle_breakout, "the exact rule does not");
                assert_eq!(facts.state, RectangleState::AboveBox);
                assert_eq!(facts.reasons, vec!["no_breakout"]);
                assert!(
                    facts.breakout_margin > 0.0,
                    "the reported float margin still carries the legacy artefact"
                );
            }
            (Some(legacy), Some(facts)) => assert_rectangle(&case.id, legacy, facts),
            (legacy, facts) => panic!("{}: legacy {legacy:?} vs port {facts:?}", case.id),
        }
    }
}

#[test]
fn rectangle_detections_carry_the_stamped_levels() {
    let parity = parity();
    let by_id = |id: &str| {
        let case = parity
            .rectangle
            .iter()
            .find(|c| c.id == id)
            .expect("case exists");
        let bars = case_bars(&parity, &case.series, case.start, case.end, &case.patches);
        let params = rectangle_params(case.params.as_ref());
        let facts = rectangle_facts(&bars, params.as_ref())
            .expect("well formed")
            .expect("evaluated");
        (bars, facts)
    };

    let (bars, facts) = by_id("breakout");
    let detection = facts.detection().expect("rounds").expect("a breakout");
    assert_eq!(
        detection,
        Detection {
            detector: Detector::Rectangle,
            breakout_level: p(10_000),
            base_low: Some(p(9_000)),
            bar_index: 128,
            bar_ts_ns: 128 * DAY_NS,
        }
    );
    assert_eq!(rectangle(&bars).expect("well formed"), Some(detection));

    // Rail mean 10,001.875 -> the nearest won; the legacy trigger rounds the same
    // float to the nearest 10-won tick, 10,000, as the 10,002 here does.
    let (_, facts) = by_id("uneven_top_rail");
    let detection = facts.detection().expect("rounds").expect("a breakout");
    assert_eq!(
        (facts.box_top.sum_raw(), facts.box_top.count()),
        (80_015, 8)
    );
    assert_eq!(detection.breakout_level, p(10_002));

    let (_, facts) = by_id("half_tick_top_rail");
    let detection = facts.detection().expect("rounds").expect("a breakout");
    assert_eq!(facts.box_top.stat(), 10_000.125);
    assert_eq!(detection.breakout_level, p(10_000));

    // Seeded at 10,000, all eight swing highs are within 4 % of the seed; the
    // running-mean re-filter drops 9,600 (6.3 % under the 10,250 mean), leaving
    // seven: 10,000 + 6 × 10,400 = 72,400.
    let (_, facts) = by_id("refined_rail");
    assert_eq!(
        (facts.box_top.sum_raw(), facts.box_top.count()),
        (72_400, 7)
    );
    assert_eq!(facts.top_touches, 7);

    // Rail mean 9,000.625: a floor is never raised, so the base low is 9,000.
    let (_, facts) = by_id("uneven_bottom_rail");
    let detection = facts.detection().expect("rounds").expect("a breakout");
    assert_eq!(facts.box_bottom.stat(), 9_000.625);
    assert_eq!(detection.base_low, Some(p(9_000)));

    // Not a breakout: no detection, however close.
    let (bars, facts) = by_id("confirm_exact");
    assert_eq!(facts.detection().expect("rounds"), None);
    assert_eq!(rectangle(&bars).expect("well formed"), None);
    let (_, facts) = by_id("near_top_boundary");
    assert!(facts.near_breakout);
    assert_eq!(
        facts.detection().expect("rounds"),
        None,
        "near_top is surfaced as a fact, never a detection"
    );
}

#[test]
fn every_window_of_the_realistic_series_matches_the_legacy_detectors() {
    let parity = parity();
    assert_eq!(parity.sweeps.len(), 2);
    let mut momentum_breakouts = 0;
    let mut rectangle_breakouts = 0;
    for sweep in &parity.sweeps {
        let bars = bars_from(&sweep.rows, 0);
        let seed = sweep.seed;
        let mut evaluated = 0;
        for row in &sweep.momentum {
            let end = int(&row[0]);
            let facts = momentum_52w_facts(&bars[..end], None).expect("well formed");
            if row.len() == 1 {
                assert!(facts.is_none(), "seed {seed} end {end}: not evaluated");
                continue;
            }
            evaluated += 1;
            let facts = facts.unwrap_or_else(|| panic!("seed {seed} end {end}: evaluated"));
            let legacy = MomentumLegacy {
                is_breakout: row[1].as_bool().expect("bool"),
                close: bars[end - 1].close().raw(),
                high_52w: row[2].as_i64().expect("int"),
                base_cv: Py(float(&row[3])),
                vrat: Py(float(&row[4])),
                reasons: split(&row[5]),
            };
            assert_momentum(&format!("seed {seed} end {end}"), &legacy, &facts);
            momentum_breakouts += usize::from(facts.is_breakout);
        }
        assert_eq!(evaluated, 134, "seed {seed}: every window from 252 bars on");

        let mut evaluated = 0;
        for row in &sweep.rectangle {
            let end = int(&row[0]);
            let facts = rectangle_facts(&bars[..end], None).expect("well formed");
            if row.len() == 1 {
                assert!(facts.is_none(), "seed {seed} end {end}: not evaluated");
                continue;
            }
            evaluated += 1;
            let id = format!("seed {seed} end {end}");
            let facts = facts.unwrap_or_else(|| panic!("{id}: evaluated"));
            assert_eq!(
                facts.is_rectangle_breakout,
                row[1].as_bool().expect("bool"),
                "{id}"
            );
            assert_eq!(facts.state.label(), row[2].as_str().expect("str"), "{id}");
            assert_eq!(facts.box_top.stat(), float(&row[3]), "{id}");
            assert_eq!(facts.box_bottom.stat(), float(&row[4]), "{id}");
            assert_eq!(facts.top_touches, int(&row[5]), "{id}");
            assert_eq!(facts.bottom_touches, int(&row[6]), "{id}");
            assert_eq!(facts.box_length_bars, int(&row[7]), "{id}");
            assert_eq!(facts.reasons, split(&row[8]), "{id}");
            rectangle_breakouts += usize::from(facts.is_rectangle_breakout);
        }
        let expected = if seed == 7_331 { 326 } else { 312 };
        assert_eq!(evaluated, expected, "seed {seed}: evaluated windows");
    }
    // The sweep is only evidence if the detectors actually fired on it.
    assert_eq!(momentum_breakouts, 6);
    assert_eq!(rectangle_breakouts, 214);
}

fn split(joined: &serde_json::Value) -> Vec<String> {
    let text = joined.as_str().expect("str");
    if text.is_empty() {
        Vec::new()
    } else {
        text.split(',').map(str::to_string).collect()
    }
}

// ── 2. Boundaries across magnitudes ─────────────────────────────────────────

/// A 252-bar series whose only open question is the 52-week proximity: flat
/// history at `close` with one `high` wick, a zero-CV base, a bullish judged
/// bar on ten times the volume.
fn proximity_series(high: i64, close: i64) -> Vec<Bar> {
    let mut rows: Vec<[i64; 5]> =
        vec![[close, close, close, close, 100]; MOMENTUM_52W_MIN_BARS - 1];
    rows[100] = [close, high, close, close, 100];
    rows.push([close - 1, close, close - 1, close, 1_000]);
    bars_from(&rows, 0)
}

#[test]
fn proximity_is_exact_at_every_magnitude() {
    // The legacy float agrees with the exact rule on all 4,000 exact boundaries
    // with a 52-week high up to 400,000 (generator scan).
    let parity = parity();
    assert_eq!(parity.boundary_scan.proximity.checked, 4_000);
    assert_eq!(parity.boundary_scan.proximity.divergent, 0);
    assert!(parity.boundary_scan.proximity.sample.is_empty());

    for high in [
        100, 1_000, 9_900, 10_000, 12_300, 50_000, 99_900, 123_400, 400_000,
    ] {
        let boundary = high * 99 / 100;
        let at = momentum_52w_facts(&proximity_series(high, boundary), None)
            .expect("well formed")
            .expect("evaluated");
        assert!(
            at.near_high && at.is_breakout,
            "high {high}: close {boundary} passes"
        );
        let under = momentum_52w_facts(&proximity_series(high, boundary - 1), None)
            .expect("well formed")
            .expect("evaluated");
        assert!(!under.near_high, "high {high}: one tick under fails");
        assert_eq!(under.reasons(), vec!["below_52w_proximity"]);
    }
}

#[test]
fn rectangle_confirm_is_exact_at_every_magnitude() {
    // Scaling every price of the base box by k keeps its geometry (the zigzag
    // compares ratios), so the confirm boundary sits at 10,050·k.
    let parity = parity();
    let rows = &parity.series["rectangle_base"];
    for k in [1_i64, 2, 3, 7, 10, 100] {
        let scaled: Vec<[i64; 5]> = rows
            .iter()
            .map(|r| [r[0] * k, r[1] * k, r[2] * k, r[3] * k, r[4]])
            .collect();
        let with_close = |close: i64| {
            let mut series = scaled.clone();
            let last = series.len() - 1;
            series[last] = [9_400 * k, close + 10, 9_390 * k, close, 450_000];
            rectangle_facts(&bars_from(&series, 0), None)
                .expect("well formed")
                .expect("evaluated")
        };
        let top = 10_000 * k;
        let at = with_close(10_050 * k);
        assert_eq!(at.box_top.stat(), top as f64, "k {k}");
        assert!(
            !at.is_rectangle_breakout,
            "k {k}: equal to the confirm level"
        );
        assert_eq!(at.state, RectangleState::AboveBox, "k {k}");
        let above = with_close(10_050 * k + 1);
        assert!(above.is_rectangle_breakout, "k {k}: one tick above");
        assert_eq!(above.state, RectangleState::BrokeOut, "k {k}");
    }
}

#[test]
fn the_legacy_confirm_divergence_is_exactly_the_equal_close() {
    // Of 15,000 exact confirm boundaries (rail sums up to 1,200,000 over 1-3
    // swings), the legacy float calls 12,476 a breakout. Every sampled one is a
    // close exactly equal to top × 1.005 — the case the exact rule refuses.
    let parity = parity();
    let confirm = &parity.boundary_scan.rectangle_confirm;
    assert_eq!(confirm.checked, 15_000);
    assert_eq!(confirm.divergent, 12_476);
    assert_eq!(confirm.sample.len(), 12);
    for row in &confirm.sample {
        assert_eq!(
            i128::from(row.close) * i128::from(row.count) * 10_000,
            i128::from(row.sum) * 10_050,
            "an exact boundary: close·count·10^4 == sum·(10^4 + 50)"
        );
    }
}

#[test]
fn stale_matches_the_legacy_cases() {
    let parity = parity();
    assert_eq!(parity.stale.len(), 7);
    for case in &parity.stale {
        assert_eq!(
            breakout_is_stale(case.last, case.level).expect("positive prices"),
            case.legacy,
            "{}",
            case.note
        );
    }
}

#[test]
fn stale_is_exact_at_every_whole_won_boundary() {
    // `(last - level) / last > 10 %` has its exact boundary at last = level / 0.9.
    // At scale 0 the legacy float agrees on all 44,444 of them up to 400,000; the
    // port answers every one "not stale" and one won above "stale".
    let parity = parity();
    let scale0 = &parity.boundary_scan.stale["scale_0"];
    assert_eq!((scale0.checked, scale0.divergent), (44_444, 0));
    for level in (9..=400_000_i64).step_by(9) {
        let last = level * 10 / 9;
        assert!(!breakout_is_stale(p(last), p(level)).expect("positive"));
        assert!(breakout_is_stale(p(last + 1), p(level)).expect("positive"));
    }
    // At scale 2 the float misjudges 18,828 of 44,444 boundaries as stale
    // (e.g. 1.10 over 0.99); the port keeps the exact answer.
    let scale2 = &parity.boundary_scan.stale["scale_2"];
    assert_eq!((scale2.checked, scale2.divergent), (44_444, 18_828));
    for row in &scale2.sample {
        assert!(
            row.legacy,
            "the sampled divergences are float false positives"
        );
        assert!(!breakout_is_stale(p2(row.last), p2(row.level)).expect("positive"));
    }
}

#[test]
fn stale_rules_below_the_entry_and_across_scales() {
    assert!(!breakout_is_stale(p(9_000), p(9_000)).expect("positive"));
    assert!(!breakout_is_stale(p(8_000), p(9_000)).expect("positive"));
    // 10,000.00 over 9,000 (scale 0): widened, never rounded.
    assert!(!breakout_is_stale(p2(1_000_000), p(9_000)).expect("positive"));
    assert!(breakout_is_stale(p2(1_000_001), p(9_000)).expect("positive"));
}

// ── 4. Malformed input ──────────────────────────────────────────────────────

fn base_rows(parity: &Parity) -> Vec<[i64; 5]> {
    parity.series["momentum_base"].clone()
}

#[test]
fn a_non_positive_price_is_refused_not_treated_as_a_quiet_market() {
    let parity = parity();
    let mut rows = base_rows(&parity);
    rows[5] = [10, 10, 0, 10, 100];
    let bars = bars_from(&rows, 0);
    assert!(matches!(
        momentum_52w_facts(&bars, None),
        Err(KernelError::InvalidBar(_))
    ));
    assert!(matches!(
        rectangle_facts(&bars, None),
        Err(KernelError::InvalidBar(_))
    ));
    assert!(matches!(
        breakout_is_stale(p(0), p(9_000)),
        Err(KernelError::InvalidParameter { .. })
    ));
    assert!(matches!(
        breakout_is_stale(p(9_000), p(-1)),
        Err(KernelError::InvalidParameter { .. })
    ));
}

#[test]
fn unordered_and_mixed_scale_series_are_refused() {
    let parity = parity();
    let mut bars = bars_from(&base_rows(&parity), 0);
    bars.swap(10, 11);
    assert!(matches!(
        momentum_52w(&bars),
        Err(KernelError::UnorderedBars(_))
    ));
    assert!(matches!(
        rectangle(&bars),
        Err(KernelError::UnorderedBars(_))
    ));

    let mut bars = bars_from(&base_rows(&parity), 0);
    let odd = bars[20];
    bars[20] = Bar::new(odd.ts_ns(), p2(1), p2(1), p2(1), p2(1), 1).expect("valid bar");
    assert!(matches!(
        momentum_52w(&bars),
        Err(KernelError::MixedScale { .. })
    ));
}

#[test]
fn parameters_that_could_never_evaluate_are_refused() {
    let bars = bars_from(&[[100, 101, 99, 100, 10]; 300], 0);
    for params in [
        Momentum52wParams {
            min_bars: 1,
            ..Momentum52wParams::default()
        },
        Momentum52wParams {
            high_window: 1,
            ..Momentum52wParams::default()
        },
        Momentum52wParams {
            base_window: 1,
            ..Momentum52wParams::default()
        },
        Momentum52wParams {
            vrat_window: 0,
            ..Momentum52wParams::default()
        },
        Momentum52wParams {
            proximity_bp: 0,
            ..Momentum52wParams::default()
        },
        Momentum52wParams {
            base_max_cv_bp: 10_001,
            ..Momentum52wParams::default()
        },
        Momentum52wParams {
            min_vrat_bp: 0,
            ..Momentum52wParams::default()
        },
    ] {
        assert!(
            matches!(
                momentum_52w_facts(&bars, Some(&params)),
                Err(KernelError::InvalidParameter { .. })
            ),
            "{params:?}"
        );
    }
    for params in [
        RectangleParams {
            min_bars: 1,
            ..RectangleParams::default()
        },
        RectangleParams {
            ma_trend: 0,
            ..RectangleParams::default()
        },
        RectangleParams {
            level_tol_bp: 0,
            ..RectangleParams::default()
        },
        RectangleParams {
            min_range_bp: 4_000,
            max_range_bp: 3_500,
            ..RectangleParams::default()
        },
        RectangleParams {
            confirm_bp: -1,
            ..RectangleParams::default()
        },
    ] {
        assert!(
            matches!(
                rectangle_facts(&bars, Some(&params)),
                Err(KernelError::InvalidParameter { .. })
            ),
            "{params:?}"
        );
    }
}

#[test]
fn a_flat_market_is_not_a_breakout_and_not_an_error() {
    // Zero CV, no volume surge, no swing: evaluated without a breakout (52-week)
    // and not evaluated (rectangle, no rail) — never an error, never a detection.
    let bars = bars_from(&[[100, 101, 99, 100, 10]; 300], 0);
    let facts = momentum_52w_facts(&bars, None)
        .expect("well formed")
        .expect("evaluated");
    assert!(!facts.is_breakout);
    assert_eq!(facts.base_cv, 0.0);
    assert_eq!(momentum_52w(&bars).expect("well formed"), None);
    assert_eq!(rectangle_facts(&bars, None).expect("well formed"), None);
}

// ── exact mean and the wire codes ───────────────────────────────────────────

#[test]
fn exact_mean_rounds_once_in_the_named_direction() {
    let mean = ExactMean::of(&[p(10_001), p(10_000)]).expect("one scale");
    assert_eq!((mean.sum_raw(), mean.count(), mean.scale()), (20_001, 2, 0));
    assert_eq!(mean.stat(), 10_000.5);
    assert_eq!(mean.to_price(RoundMode::Down).expect("fits"), p(10_000));
    assert_eq!(mean.to_price(RoundMode::Up).expect("fits"), p(10_001));
    assert_eq!(
        mean.to_price(RoundMode::Nearest).expect("fits"),
        p(10_001),
        "an exact half goes away from zero"
    );
    let third = ExactMean::of(&[p(1), p(1), p(2)]).expect("one scale");
    assert_eq!(third.to_price(RoundMode::Nearest).expect("fits"), p(1));
    assert_eq!(third.to_price(RoundMode::Up).expect("fits"), p(2));
    let cents = ExactMean::of(&[p2(1_005), p2(1_006)]).expect("one scale");
    assert_eq!(cents.to_price(RoundMode::Nearest).expect("fits"), p2(1_006));
    assert_eq!(cents.stat(), 10.055);

    assert!(matches!(
        ExactMean::of(&[]),
        Err(KernelError::InvalidParameter { .. })
    ));
    assert!(matches!(
        ExactMean::of(&[p(1), p2(1)]),
        Err(KernelError::MixedScale { .. })
    ));
}

#[test]
fn detector_codes_are_the_wire_vocabulary() {
    assert_eq!(Detector::Momentum52w.code(), "MOMENTUM_52W");
    assert_eq!(Detector::Rectangle.code(), "RECTANGLE");
    assert_eq!(Detector::ALL, [Detector::Momentum52w, Detector::Rectangle]);
    for detector in Detector::ALL {
        assert_eq!(
            serde_json::to_string(&detector).expect("serializes"),
            format!("\"{}\"", detector.code())
        );
    }
    let state_labels: Vec<&str> = [
        RectangleState::BrokeOut,
        RectangleState::AboveBox,
        RectangleState::NearTop,
        RectangleState::InBox,
        RectangleState::BelowBox,
    ]
    .iter()
    .map(|s| s.label())
    .collect();
    assert_eq!(
        state_labels,
        ["broke_out", "above_box", "near_top", "in_box", "below_box"]
    );
}
