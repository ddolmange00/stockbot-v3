//! Golden (S-4b, `WAVE4_CONTRACT`): the v1 key-level sources and the breakout
//! base low — `stock_data::structure::key_levels`.
//!
//! Tiers:
//!
//! 1. **Python parity** — `fixtures/key_levels_parity.json`, written by
//!    `fixtures/gen_key_levels_parity.py` with the repository venv (2026-09-24):
//!    at ten window ends of a seeded regime-switching series (both detectors,
//!    one, or none firing) the legacy weekly, moving-average, trendline, prior
//!    and detector levels; the legacy weekly bars that are the port's `w1`
//!    input; and `resolve_structure_stop_floor` run by the legacy code on the
//!    port's whole-won levels (`grid`) and on its own floats (`legacy`). The port
//!    must rebuild `grid` exactly and resolve the same zone to the bit.
//! 2. **Boundaries** — the 20-week minimum, the strict weekly sides, the
//!    2-ATR moving-average gate, the 3-ATR base depth, the straddling zone and
//!    the no-input / absent fallbacks, each from the legacy functions.
//! 3. **Contract** — merge rules, gates on missing inputs, scale refusals.

use serde::Deserialize;
use stock_data::bar::Bar;
use stock_data::error::KernelError;
use stock_data::indicators::{AtrValue, wilder_atr};
use stock_data::structure::breakout::{Detection, Detector, momentum_52w, rectangle};
use stock_data::structure::key_levels::{
    BREAKOUT_BASE_MAX_ATR, BaseLowProvenance, KeyLevelInputs, MA_LEVEL_MAX_DIST_ATR,
    MA_LEVEL_PERIODS, WEEKLY_AGG_MIN_DAILY_BARS, WEEKLY_MIN_WEEKS, build_key_levels, ma_levels,
    prior_levels, resolve_base_low, weekly_swing_levels,
};
use stock_data::structure::level_map::{KeyLevels, LevelZone};
use stock_domain::numeric::{Fixed, Price};

const FIXTURE: &str = include_str!("fixtures/key_levels_parity.json");
const DAY_NS: i64 = 86_400_000_000_000;

/// A Python number: a float carried as its `repr` string, or a whole-won
/// integer. `serde_json`'s default float parser is not correctly rounded (it can
/// land one ulp off), `str::parse` is, so the bit-exact comparisons below compare
/// Python's bits; the integers are exact either way.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Py(f64);

impl<'de> Deserialize<'de> for Py {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Wire {
            Repr(String),
            Whole(i64),
        }
        match Wire::deserialize(deserializer)? {
            Wire::Repr(text) => text.parse().map(Py).map_err(serde::de::Error::custom),
            Wire::Whole(value) => Ok(Py(value as f64)),
        }
    }
}

#[derive(Deserialize)]
struct Parity {
    spec: Spec,
    d1: Vec<[i64; 5]>,
    w1_all: Vec<[i64; 5]>,
    points: Vec<Point>,
    weekly: Vec<WeeklyCase>,
    ma: Vec<MaCase>,
    base_low: Vec<BaseLowCase>,
}

#[derive(Deserialize)]
struct Spec {
    strategy_id: String,
    stop_source: String,
    stop_structure: String,
}

#[derive(Deserialize)]
struct Point {
    end: usize,
    price: i64,
    atr: Py,
    w1_len: usize,
    weekly_n: Option<usize>,
    ma_near_periods: Option<Vec<usize>>,
    detections: Vec<DetectionRow>,
    legacy: Levels,
    grid: Levels,
    anchor: Py,
    anchor_is_trigger: bool,
    grid_anchor: Option<Py>,
    legacy_base_low: Resolution,
    grid_base_low: Resolution,
}

#[derive(Deserialize)]
struct DetectionRow {
    detector: String,
    grid_resistance: i64,
    grid_support: Option<i64>,
}

/// One `KeyLevels` projection; `grid` rows are whole wons, `legacy` floats.
#[derive(Deserialize)]
struct Levels {
    prior_high: Option<Py>,
    prior_low: Option<Py>,
    prior_close: Option<Py>,
    weekly_support: Option<Py>,
    weekly_resistance: Option<Py>,
    ma_support: Option<Py>,
    ma_resistance: Option<Py>,
    trendline_support: Option<Py>,
    trendline_resistance: Option<Py>,
    support: Option<Py>,
    resistance: Option<Py>,
}

#[derive(Debug, Deserialize)]
struct Resolution {
    floor: Option<Py>,
    source: String,
    zone: Option<[Py; 2]>,
}

#[derive(Deserialize)]
struct WeeklyCase {
    id: String,
    w1: Vec<[i64; 5]>,
    d1_len: usize,
    price: i64,
    legacy: Option<WeeklyLegacy>,
}

#[derive(Deserialize)]
struct WeeklyLegacy {
    support: Option<Py>,
    resistance: Option<Py>,
    n_weeks: usize,
}

#[derive(Deserialize)]
struct MaCase {
    id: String,
    closes: Vec<i64>,
    price: i64,
    atr: Py,
    legacy: Option<MaLegacy>,
}

#[derive(Deserialize)]
struct MaLegacy {
    support: Option<Py>,
    resistance: Option<Py>,
    near_periods: Vec<usize>,
}

#[derive(Deserialize)]
struct BaseLowCase {
    id: String,
    levels: std::collections::BTreeMap<String, i64>,
    anchor: Option<i64>,
    atr: Option<Py>,
    legacy: Resolution,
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

fn bars_from(rows: &[[i64; 5]]) -> Vec<Bar> {
    rows.iter()
        .enumerate()
        .map(|(i, r)| {
            let ts = i64::try_from(i).expect("small index") * DAY_NS;
            Bar::new(ts, p(r[0]), p(r[1]), p(r[2]), p(r[3]), r[4]).expect("valid fixture bar")
        })
        .collect()
}

fn atr(stat: f64) -> AtrValue {
    AtrValue::new(stat, 0).expect("positive finite")
}

/// A whole-won fixture level as a price.
fn won(level: Option<Py>) -> Option<Price> {
    level.map(|Py(v)| {
        assert_eq!(v.fract(), 0.0, "a grid level is whole wons, got {v}");
        p(v as i64)
    })
}

fn set_level(kl: &mut KeyLevels, name: &str, price: Price) {
    let slot = match name {
        "support" => &mut kl.support,
        "resistance" => &mut kl.resistance,
        "weekly_support" => &mut kl.weekly_support,
        "weekly_resistance" => &mut kl.weekly_resistance,
        "ma_support" => &mut kl.ma_support,
        other => panic!("fixture level {other} is not mapped"),
    };
    *slot = Some(price);
}

/// The resolved zone against the legacy one: the unrounded bounds are the
/// legacy floats bit for bit, and the tick bounds round them outward.
fn assert_zone(id: &str, port: Option<&LevelZone>, legacy: Option<[Py; 2]>) {
    match (port, legacy) {
        (None, None) => {}
        (Some(zone), Some([Py(lo), Py(hi)])) => {
            assert_eq!(zone.lo_stat, lo, "{id}: lo");
            assert_eq!(zone.hi_stat, hi, "{id}: hi");
            assert_eq!(
                zone.lo,
                p(lo.floor() as i64),
                "{id}: lo on the grid, rounded down"
            );
            assert_eq!(
                zone.hi,
                p(hi.ceil() as i64),
                "{id}: hi on the grid, rounded up"
            );
        }
        (port, legacy) => panic!("{id}: port zone {port:?} vs legacy {legacy:?}"),
    }
}

// ── 1. Python parity ────────────────────────────────────────────────────────

#[test]
fn the_legacy_spec_is_the_breakout_base_low_row() {
    let spec = parity().spec;
    assert_eq!(spec.strategy_id, "S04_swing_breakout");
    assert_eq!(spec.stop_source, "resistance");
    assert_eq!(spec.stop_structure, "base_low");
}

#[test]
fn assembled_levels_match_the_legacy_sources_at_every_point() {
    let parity = parity();
    assert_eq!(parity.points.len(), 10);
    let mut resolutions = [0usize; 4];
    for point in &parity.points {
        let id = format!("end {}", point.end);
        let d1 = bars_from(&parity.d1[..point.end]);
        let w1 = bars_from(&parity.w1_all[..point.w1_len]);
        let price = d1.last().expect("bars").close();
        assert_eq!(price, p(point.price), "{id}");
        let daily_atr = wilder_atr(&d1, 14).expect("well formed").expect("warm");
        assert_eq!(
            daily_atr.stat(),
            point.atr.0,
            "{id}: the legacy ATR, bit for bit"
        );

        // The ported detectors fire where the legacy ones did, with the grid levels.
        let mut detections: Vec<Detection> = Vec::new();
        detections.extend(momentum_52w(&d1).expect("well formed"));
        detections.extend(rectangle(&d1).expect("well formed"));
        assert_eq!(detections.len(), point.detections.len(), "{id}");
        for (port, legacy) in detections.iter().zip(&point.detections) {
            assert_eq!(port.detector.code(), legacy.detector, "{id}");
            assert_eq!(port.breakout_level, p(legacy.grid_resistance), "{id}");
            assert_eq!(port.base_low, legacy.grid_support.map(p), "{id}");
        }

        let kl = build_key_levels(
            &KeyLevelInputs {
                d1: &d1,
                w1: &w1,
                price,
                atr: Some(daily_atr),
                detections: &detections,
            },
            None,
        )
        .expect("well formed");
        let g = &point.grid;
        assert_eq!(kl.prior_high, won(g.prior_high), "{id}");
        assert_eq!(kl.prior_low, won(g.prior_low), "{id}");
        assert_eq!(kl.prior_close, won(g.prior_close), "{id}");
        assert_eq!(kl.weekly_support, won(g.weekly_support), "{id}");
        assert_eq!(kl.weekly_resistance, won(g.weekly_resistance), "{id}");
        assert_eq!(kl.ma_support, won(g.ma_support), "{id}");
        assert_eq!(kl.ma_resistance, won(g.ma_resistance), "{id}");
        assert_eq!(kl.trendline_support, won(g.trendline_support), "{id}");
        assert_eq!(kl.trendline_resistance, won(g.trendline_resistance), "{id}");
        assert_eq!(kl.support, won(g.support), "{id}");
        assert_eq!(kl.resistance, won(g.resistance), "{id}");
        // v1 leaves every other source absent.
        assert_eq!(
            (
                kl.fib_support,
                kl.vp_poc,
                kl.support_zone_lo,
                kl.pattern_target
            ),
            (None, None, None, None),
            "{id}"
        );

        // The grid is the legacy float moved onto the won grid, never further.
        let l = &point.legacy;
        for (name, legacy, grid) in [
            ("prior_high", l.prior_high, g.prior_high),
            ("weekly_support", l.weekly_support, g.weekly_support),
            ("ma_support", l.ma_support, g.ma_support),
            ("ma_resistance", l.ma_resistance, g.ma_resistance),
            (
                "trendline_support",
                l.trendline_support,
                g.trendline_support,
            ),
            (
                "trendline_resistance",
                l.trendline_resistance,
                g.trendline_resistance,
            ),
            ("support", l.support, g.support),
            ("resistance", l.resistance, g.resistance),
        ] {
            match (legacy, grid) {
                (None, None) => {}
                (Some(Py(legacy)), Some(Py(grid))) => {
                    assert!(
                        (legacy - grid).abs() < 1.0,
                        "{id}: {name} {legacy} -> {grid}"
                    );
                }
                _ => panic!("{id}: {name} present on one side only"),
            }
        }
        // The legacy stamps prior_close only for a standard price band; the port
        // always carries it (it is not a zone).
        if let Some(legacy_close) = l.prior_close {
            assert_eq!(won(Some(legacy_close)), kl.prior_close, "{id}");
        }

        // Source-level facts behind the assembly.
        let weekly = weekly_swing_levels(&w1, price, None).expect("well formed");
        assert_eq!(weekly.map(|w| w.n_weeks), point.weekly_n, "{id}");
        let ma = ma_levels(&d1, price, daily_atr, None).expect("well formed");
        assert_eq!(ma.map(|m| m.near_periods), point.ma_near_periods, "{id}");

        // The base low on the port's levels is the legacy resolution on the same
        // levels, to the bit.
        let anchor = p(point.anchor.0 as i64);
        if point.anchor_is_trigger {
            assert_eq!(
                point.grid_anchor,
                Some(point.anchor),
                "{id}: the tick-rounded trigger is the same from either level"
            );
        }
        let resolution =
            resolve_base_low(&kl, Some(anchor), Some(daily_atr), BREAKOUT_BASE_MAX_ATR)
                .expect("well formed");
        let want = &point.grid_base_low;
        assert_eq!(resolution.provenance.label(), want.source, "{id}");
        assert_zone(&id, resolution.zone.as_ref(), want.zone);
        let floor = resolution.floor(kl.resistance);
        match resolution.provenance {
            BaseLowProvenance::Found => {
                let legacy_floor = want.floor.expect("a found floor").0;
                assert_eq!(floor, Some(p(legacy_floor.floor() as i64)), "{id}");
            }
            _ => assert_eq!(floor, won(want.floor), "{id}: the declared level"),
        }
        // On this series the rounding never changed a provenance.
        assert_eq!(point.legacy_base_low.source, want.source, "{id}");
        resolutions[match resolution.provenance {
            BaseLowProvenance::Found => 0,
            BaseLowProvenance::TooDeep => 1,
            BaseLowProvenance::Absent => 2,
            BaseLowProvenance::NoInput => 3,
        }] += 1;
    }
    assert_eq!(
        resolutions,
        [8, 2, 0, 0],
        "found / too deep / absent / no input"
    );
}

// ── 2. Boundaries ───────────────────────────────────────────────────────────

#[test]
fn weekly_levels_match_the_legacy_boundaries() {
    let parity = parity();
    assert_eq!(parity.weekly.len(), 3);
    for case in &parity.weekly {
        assert!(case.d1_len >= WEEKLY_AGG_MIN_DAILY_BARS, "{}", case.id);
        let w1 = bars_from(&case.w1);
        let port = weekly_swing_levels(&w1, p(case.price), None).expect("well formed");
        match (&case.legacy, port) {
            (None, None) => {}
            (Some(legacy), Some(port)) => {
                assert_eq!(port.support, won(legacy.support), "{}", case.id);
                assert_eq!(port.resistance, won(legacy.resistance), "{}", case.id);
                assert_eq!(port.n_weeks, legacy.n_weeks, "{}", case.id);
            }
            (_, port) => panic!("{}: port {port:?}", case.id),
        }
    }
    let by_id = |id: &str| parity.weekly.iter().find(|c| c.id == id).expect("case");
    assert_eq!(by_id("weeks_20").w1.len(), WEEKLY_MIN_WEEKS);
    assert_eq!(by_id("weeks_19").w1.len(), WEEKLY_MIN_WEEKS - 1);
    // A swing low exactly at price is not support: the next one down is.
    let on = by_id("price_on_swing_low");
    let supports = by_id("weeks_20").legacy.as_ref().expect("levels").support;
    assert_eq!(won(supports), Some(p(on.price)));
    assert!(
        on.legacy
            .as_ref()
            .expect("levels")
            .support
            .expect("lower low")
            .0
            < on.price as f64
    );
}

#[test]
fn moving_average_levels_match_the_legacy_gate() {
    let parity = parity();
    assert_eq!(parity.ma.len(), 5);
    for case in &parity.ma {
        let rows: Vec<[i64; 5]> = case
            .closes
            .iter()
            .map(|&c| [c, c + 10, c - 10, c, 1_000])
            .collect();
        let d1 = bars_from(&rows);
        let port = ma_levels(&d1, p(case.price), atr(case.atr.0), None).expect("well formed");
        match (&case.legacy, port) {
            (None, None) => {}
            (Some(legacy), Some(port)) => {
                assert_eq!(port.near_periods, legacy.near_periods, "{}", case.id);
                assert_eq!(
                    port.support.map(|l| l.value_stat),
                    legacy.support.map(|v| v.0),
                    "{}",
                    case.id
                );
                assert_eq!(
                    port.resistance.map(|l| l.value_stat),
                    legacy.resistance.map(|v| v.0),
                    "{}",
                    case.id
                );
                // Outward onto the grid: support down, resistance up.
                assert_eq!(
                    port.support.map(|l| l.value),
                    legacy.support.map(|v| p(v.0.floor() as i64)),
                    "{}",
                    case.id
                );
                assert_eq!(
                    port.resistance.map(|l| l.value),
                    legacy.resistance.map(|v| p(v.0.ceil() as i64)),
                    "{}",
                    case.id
                );
            }
            (_, port) => panic!("{}: port {port:?}", case.id),
        }
    }
    // Ties between periods resolve like the legacy tuple max: all five flat MAs
    // sit at 10,000, and the support names the longest period.
    let flat: Vec<[i64; 5]> = vec![[10_000, 10_010, 9_990, 10_000, 1_000]; 224];
    let port = ma_levels(&bars_from(&flat), p(10_200), atr(100.0), None)
        .expect("well formed")
        .expect("levels");
    assert_eq!(
        port.support.map(|l| (l.value, l.period)),
        Some((p(10_000), 224))
    );
    // The two sides of mixed_sides: MA20 = 10,007.75 below, MA5 = 10,031 above.
    let case = parity
        .ma
        .iter()
        .find(|c| c.id == "mixed_sides")
        .expect("case");
    let rows: Vec<[i64; 5]> = case
        .closes
        .iter()
        .map(|&c| [c, c + 10, c - 10, c, 1_000])
        .collect();
    let port = ma_levels(&bars_from(&rows), p(case.price), atr(case.atr.0), None)
        .expect("well formed")
        .expect("levels");
    assert_eq!(
        port.support.map(|l| (l.value, l.period)),
        Some((p(10_007), 20))
    );
    assert_eq!(
        port.resistance.map(|l| (l.value, l.period)),
        Some((p(10_031), 5))
    );
    assert_eq!(MA_LEVEL_PERIODS, [5, 20, 60, 120, 224]);
    assert_eq!(MA_LEVEL_MAX_DIST_ATR, 2.0);
}

#[test]
fn base_low_resolutions_match_the_legacy_floor() {
    let parity = parity();
    assert_eq!(parity.base_low.len(), 8);
    for case in &parity.base_low {
        let mut kl = KeyLevels::new(0).expect("scale 0");
        for (name, &value) in &case.levels {
            set_level(&mut kl, name, p(value));
        }
        let resolution = resolve_base_low(
            &kl,
            case.anchor.map(p),
            case.atr.map(|a| atr(a.0)),
            BREAKOUT_BASE_MAX_ATR,
        )
        .expect("well formed");
        assert_eq!(
            resolution.provenance.label(),
            case.legacy.source,
            "{}",
            case.id
        );
        let floor = resolution.floor(kl.resistance);
        match resolution.provenance {
            BaseLowProvenance::Found => {
                assert_zone(&case.id, resolution.zone.as_ref(), case.legacy.zone);
                let legacy_floor = case.legacy.floor.expect("a found floor").0;
                assert_eq!(floor, Some(p(legacy_floor.floor() as i64)), "{}", case.id);
            }
            BaseLowProvenance::TooDeep => {
                assert_zone(&case.id, resolution.zone.as_ref(), case.legacy.zone);
                assert_eq!(floor, won(case.legacy.floor), "{}", case.id);
            }
            BaseLowProvenance::Absent | BaseLowProvenance::NoInput => {
                assert!(resolution.zone.is_none(), "{}", case.id);
                assert_eq!(floor, won(case.legacy.floor), "{}", case.id);
            }
        }
    }
    // The depth cap is inclusive: 300 = 3.0 × 100 is kept, 301 is not.
    let by_id = |id: &str| {
        &parity
            .base_low
            .iter()
            .find(|c| c.id == id)
            .expect("case")
            .legacy
    };
    assert_eq!(by_id("found_at_cap").source, "base_low");
    assert_eq!(by_id("too_deep_by_one").source, "base_low_too_deep");
    // A zone straddling the anchor is not a base; the next one down is.
    assert_eq!(
        by_id("straddle_skipped").zone,
        Some([Py(9_787.5), Py(9_812.5)])
    );
    // The legacy zone below zero exists but is no floor.
    assert_eq!(by_id("nonpositive_low").zone, Some([Py(-2.5), Py(22.5)]));
    assert_eq!(by_id("nonpositive_low").source, "base_low_absent");
}

// ── 3. Contract ─────────────────────────────────────────────────────────────

#[test]
fn provenance_labels_are_the_legacy_vocabulary() {
    assert_eq!(BaseLowProvenance::Found.label(), "base_low");
    assert_eq!(BaseLowProvenance::Absent.label(), "base_low_absent");
    assert_eq!(BaseLowProvenance::TooDeep.label(), "base_low_too_deep");
    assert_eq!(BaseLowProvenance::NoInput.label(), "base_low_no_input");
    assert_eq!(BREAKOUT_BASE_MAX_ATR, 3.0);
}

#[test]
fn a_non_positive_anchor_is_no_input_and_a_bad_cap_is_refused() {
    let mut kl = KeyLevels::new(0).expect("scale 0");
    kl.support = Some(p(9_800));
    let zero = resolve_base_low(&kl, Some(p(0)), Some(atr(100.0)), BREAKOUT_BASE_MAX_ATR)
        .expect("well formed");
    assert_eq!(zero.provenance, BaseLowProvenance::NoInput);
    assert_eq!(zero.floor(Some(p(10_000))), Some(p(10_000)));
    for cap in [0.0, -1.0, f64::NAN, f64::INFINITY] {
        assert!(matches!(
            resolve_base_low(&kl, Some(p(10_000)), Some(atr(100.0)), cap),
            Err(KernelError::InvalidParameter { .. })
        ));
    }
    // A wider cap keeps what the legacy cap refuses.
    let mut deep = KeyLevels::new(0).expect("scale 0");
    deep.support = Some(p(9_600));
    deep.weekly_support = Some(p(9_650));
    let legacy_cap = resolve_base_low(&deep, Some(p(10_000)), Some(atr(100.0)), 3.0).expect("ok");
    assert_eq!(legacy_cap.provenance, BaseLowProvenance::TooDeep);
    let wide_cap = resolve_base_low(&deep, Some(p(10_000)), Some(atr(100.0)), 4.0).expect("ok");
    assert_eq!(wide_cap.provenance, BaseLowProvenance::Found);
    assert_eq!(wide_cap.floor(None), Some(p(9_600)));
}

#[test]
fn the_depth_cap_is_measured_on_the_floor_that_is_handed_out() {
    // One support level 9,712 with ATR 100.2 pads to [9,699.475, 9,724.525]
    // (0.25 ATR wide), on the grid [9,699, 9,725]. The cap is 3 × 100.2 = 300.6:
    // the tick floor 9,699 is 301 under the 10,000 anchor — too deep — although
    // the unrounded bound (300.525 under) would pass. The rule is the one
    // `SWING_SCENARIO_FACTORY_V1` applies to the same floor, so the two agree.
    let mut kl = KeyLevels::new(0).expect("scale 0");
    kl.support = Some(p(9_712));
    let resolution = resolve_base_low(&kl, Some(p(10_000)), Some(atr(100.2)), 3.0).expect("ok");
    assert_eq!(resolution.provenance, BaseLowProvenance::TooDeep);
    let zone = resolution
        .zone
        .as_ref()
        .expect("the refused zone is evidence");
    assert_eq!((zone.lo, zone.hi), (p(9_699), p(9_725)));
    assert!(
        10_000.0 - zone.lo_stat < 300.6,
        "the unrounded bound is inside"
    );
    assert_eq!(resolution.floor(Some(p(10_000))), Some(p(10_000)));
    // One tick shallower and the floor itself is inside the cap.
    kl.support = Some(p(9_713));
    let resolution = resolve_base_low(&kl, Some(p(10_000)), Some(atr(100.2)), 3.0).expect("ok");
    assert_eq!(resolution.provenance, BaseLowProvenance::Found);
    assert_eq!(resolution.floor(None), Some(p(9_700)));
}

#[test]
fn prior_levels_are_the_bar_before_the_latest() {
    let bars = bars_from(&[
        [100, 110, 90, 105, 1],
        [105, 120, 100, 118, 1],
        [118, 119, 111, 112, 1],
    ]);
    let prior = prior_levels(&bars).expect("well formed").expect("two bars");
    assert_eq!(
        (prior.high, prior.low, prior.close),
        (p(120), p(100), p(118))
    );
    assert_eq!(prior_levels(&bars[..1]).expect("well formed"), None);
    assert_eq!(prior_levels(&[]).expect("well formed"), None);
}

#[test]
fn detections_merge_like_the_legacy_ranker() {
    // Break-above levels take the highest, buy-below levels the lowest
    // (candidate_ranker.py:269-276); the 52-week detection carries no support.
    let d1 = bars_from(&[[100, 110, 90, 105, 1], [105, 120, 100, 118, 1]]);
    let detections = [
        Detection {
            detector: Detector::Momentum52w,
            breakout_level: p(130),
            base_low: None,
            bar_index: 1,
            bar_ts_ns: DAY_NS,
        },
        Detection {
            detector: Detector::Rectangle,
            breakout_level: p(125),
            base_low: Some(p(95)),
            bar_index: 1,
            bar_ts_ns: DAY_NS,
        },
        Detection {
            detector: Detector::Rectangle,
            breakout_level: p(128),
            base_low: Some(p(97)),
            bar_index: 1,
            bar_ts_ns: DAY_NS,
        },
    ];
    let kl = build_key_levels(
        &KeyLevelInputs {
            d1: &d1,
            w1: &[],
            price: p(118),
            atr: None,
            detections: &detections,
        },
        None,
    )
    .expect("well formed");
    assert_eq!(kl.resistance, Some(p(130)));
    assert_eq!(kl.support, Some(p(95)));
    // Two bars: prior levels only; no ATR: no moving-average or trendline
    // levels; fewer than 60 daily bars: no weekly levels.
    assert_eq!(kl.prior_high, Some(p(110)));
    assert_eq!((kl.ma_support, kl.ma_resistance), (None, None));
    assert_eq!(
        (kl.trendline_support, kl.trendline_resistance),
        (None, None)
    );
    assert_eq!((kl.weekly_support, kl.weekly_resistance), (None, None));
}

#[test]
fn weekly_levels_need_sixty_daily_bars_in_the_assembly() {
    let parity = parity();
    let case = parity
        .weekly
        .iter()
        .find(|c| c.id == "weeks_20")
        .expect("case");
    let w1 = bars_from(&case.w1);
    let direct = weekly_swing_levels(&w1, p(case.price), None)
        .expect("well formed")
        .expect("twenty weeks");
    let rows = vec![[11_000, 11_010, 10_990, 11_000, 1]; WEEKLY_AGG_MIN_DAILY_BARS];
    for (len, expect) in [
        (WEEKLY_AGG_MIN_DAILY_BARS, direct.support),
        (WEEKLY_AGG_MIN_DAILY_BARS - 1, None),
    ] {
        let d1 = bars_from(&rows[..len]);
        let kl = build_key_levels(
            &KeyLevelInputs {
                d1: &d1,
                w1: &w1,
                price: p(case.price),
                atr: None,
                detections: &[],
            },
            None,
        )
        .expect("well formed");
        assert_eq!(kl.weekly_support, expect, "{len} daily bars");
    }
}

#[test]
fn mixed_scales_and_bad_prices_are_refused() {
    let d1 = bars_from(&[[100, 110, 90, 105, 1], [105, 120, 100, 118, 1]]);
    let inputs = |price: Price, atr: Option<AtrValue>, detections: &[Detection]| {
        build_key_levels(
            &KeyLevelInputs {
                d1: &d1,
                w1: &[],
                price,
                atr,
                detections,
            },
            None,
        )
    };
    assert!(matches!(
        inputs(p2(11_800), None, &[]),
        Err(KernelError::MixedScale { .. })
    ));
    assert!(matches!(
        inputs(p(118), Some(AtrValue::new(1.0, 2).expect("atr")), &[]),
        Err(KernelError::MixedScale { .. })
    ));
    let cents = [Detection {
        detector: Detector::Rectangle,
        breakout_level: p2(12_500),
        base_low: None,
        bar_index: 1,
        bar_ts_ns: 0,
    }];
    assert!(matches!(
        inputs(p(118), None, &cents),
        Err(KernelError::MixedScale { .. })
    ));
    assert!(matches!(
        inputs(p(0), None, &[]),
        Err(KernelError::InvalidParameter { .. })
    ));
    let broken = [Bar::new(0, p(10), p(10), p(0), p(10), 1).expect("bar")];
    assert!(matches!(
        weekly_swing_levels(&broken, p(10), None),
        Err(KernelError::InvalidBar(_))
    ));
    assert!(matches!(
        ma_levels(&broken, p(10), atr(1.0), None),
        Err(KernelError::InvalidBar(_))
    ));
}
