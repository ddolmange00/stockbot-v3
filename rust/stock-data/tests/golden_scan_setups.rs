//! Scan setups ([R] measurement and, from rule `.3`, the runner's catalog,
//! `stock_data::screen::setups`): every hit carries `H < X < E`, judges only
//! its input's last bar, and `track` follows the design's timing rules (fill,
//! then the first of stop / target / close under X).
//!
//! Rule `.4` (`docs/research/2026-10-11-setup-logic-audit/rule-4-definitions.md`):
//! the 33 pairs and their order stay rule `.3`'s while the definitions change,
//! so no pair judges byte for byte as `.3` did. The frozen `.3` judge (`rule_3`,
//! at the end) holds the zone setups to what they keep — their gate, entry,
//! `fired` and bucket, an invalidation at or under `.3`'s — over every prefix of
//! a seeded corpus; every hit states its definition there; the boundaries the
//! review asked for have fixtures; the geometry lies on the input bars; a
//! verdict is a function of its prefix alone.
//!
//! Rule `.5` (decision D-2 as amended 2026-10-12, the same document): a zone
//! setup's `X` is the next support's bottom only while the stop its package
//! plans on it fits the package's cap, else `.3`'s `X` exactly — the frozen
//! judge holds both branches over the corpus.
//!
//! Rule `.6` (STR-32 WP3b, lead 46 2026-10-13): the four A3 bases from the ATR zigzag
//! (`patterns::bases_v2`) behind the trend template (the double bottom an O'Neil base in an
//! uptrend). The A3 fixtures were reshaped for it — each keeps its intent and now carries what
//! `.6` reads that `.4` did not: the volume dry-up (cup handle, flat base's last 10 bars, the W's
//! lighter second leg), the swing low before the base (flat, double bottom) and the template's 252
//! bars (flat). The `.3` comparisons the reshaped fixtures no longer make are dropped, each noted.
//!
//! Rule `.8` (`plan/impl/FLOW-1018.md` §1-2, 2026-10-18): five pairs appended after `.3`'s 33 (C7, C8,
//! D4, E5, F4) — the first 33 keep their order. F4 reads more than the bars (`ScanContext`), so the
//! seeded corpus (bars alone) never states it; the five keep their own fixtures in the module's
//! unit tests, and the corpus holds the 33 to what it held.

use std::collections::BTreeMap;
use std::sync::LazyLock;

use stock_data::bar::{Bar, to_f64};
use stock_data::indicators::wilder_atr;
use stock_data::screen::patterns::{bases_v2, daily};
use stock_data::screen::pyf::{self, Kind, Ohlcv, SwingParams};
use stock_data::screen::setups::{
    Archetype, BoxRole, Bucket, CHASE_CAP, GeometryHit, H_ATR, LineRole, OBSERVE_ONLY, Outcome,
    PivotLabel, READY_ATR, SETUP_RULE, SETUP_TIMINGS, SetupHit, Timing, X_BUFFER,
    ZONE_HARD_STOP_CUSHION_ATR_PPM, ZONE_SETUPS, ZONE_STOP_WIDTH_CAP_PPM, chase_cap_bp, scan,
    scan_with_geometry, track,
};
use stock_data::screen::trend_state::{TrendState, trend_state};
use stock_data::screen::trend_template::{TrendTemplateGrade, trend_template};
use stock_data::structure::breakout::{momentum_52w, rectangle, rectangle_facts};
use stock_data::structure::key_levels::{KeyLevelInputs, build_key_levels, ma_levels};
use stock_data::structure::level_map::KeyLevels;
use stock_data::structure::zones::{Zone, ZoneSet, ZoneState, build_zones};
use stock_domain::numeric::{Fixed, Price};

const DAY_NS: i64 = 86_400_000_000_000;
const D3: &str = "D3_DOWNTREND_SUPPORT_LADDER";
/// The money floor the corpus is judged under: a stated floor every synthetic surge clears (the
/// corpus' prices are no market's; `c6_needs_a_stated_money_floor` tests the floor itself).
const FLOOR: Option<f64> = Some(0.0);

fn px(cents: i64) -> Price {
    Fixed::new(cents, 2).unwrap()
}

/// Closes → bars with a ±1 % range, steady volume; a weekday calendar from 2024-01-01.
fn series(closes: &[f64]) -> (Vec<Bar>, Vec<i32>) {
    let mut bars = Vec::new();
    let mut days = Vec::new();
    let mut day: i32 = 19_723; // 2024-01-01 (Monday)
    for (i, &c) in closes.iter().enumerate() {
        let o = if i == 0 { c } else { closes[i - 1] };
        let (hi, lo) = (o.max(c) * 1.01, o.min(c) * 0.99);
        let r = |v: f64| px((v * 100.0).round() as i64);
        bars.push(Bar::new(i as i64 * DAY_NS, r(o), r(hi), r(lo), r(c), 1_000_000).unwrap());
        days.push(day);
        day += if (day + 3).rem_euclid(7) == 4 { 3 } else { 1 }; // Friday → Monday
    }
    (bars, days)
}

/// A long uptrend, then a 25-bar flat range just under its high.
fn trend_then_base() -> Vec<f64> {
    let mut c: Vec<f64> = (0..280).map(|i| 50.0 + i as f64 * 0.25).collect();
    let top = *c.last().unwrap();
    for i in 0..25 {
        c.push(top - 2.0 + (i % 5) as f64 * 0.4);
    }
    c
}

#[test]
fn every_hit_orders_hard_stop_under_invalidation_under_entry() {
    let (bars, days) = series(&trend_then_base());
    let hits = scan(&bars, &days, FLOOR);
    assert!(!hits.is_empty(), "an uptrend into a base holds some setup");
    for h in &hits {
        assert!(
            h.hard_stop < h.invalidation && h.invalidation < h.entry,
            "{h:?}"
        );
        assert!(h.atr > 0.0);
    }
}

fn hit(timing: Timing, entry: f64, x: f64, close: f64, fired: bool) -> SetupHit {
    SetupHit {
        setup: "TEST",
        archetype: Archetype::Breakout,
        playbook: "S04",
        timing,
        entry,
        invalidation: x,
        hard_stop: x - 1.0,
        atr: 2.0,
        close,
        fired,
        bucket: Bucket::Ready,
    }
}

fn bar(o: f64, h: f64, l: f64, c: f64) -> Ohlcv {
    Ohlcv {
        open: o,
        high: h,
        low: l,
        close: c,
        volume: 1.0,
    }
}

#[test]
fn a_buy_stop_fills_at_the_line_then_hits_the_two_r_target() {
    // E = 100, X = 95, H = 94 → fill 100, R = 6, target 112.
    let h = hit(Timing::LineCross, 100.0, 95.0, 98.0, false);
    let after = [
        bar(98.0, 99.0, 97.0, 98.5),
        bar(99.0, 101.0, 98.0, 100.5),
        bar(101.0, 113.0, 100.0, 112.0),
    ];
    let t = track(&h, &after);
    assert_eq!(t.outcome, Outcome::Target);
    assert_eq!(t.fill_after, Some(2));
    assert_eq!(t.fill, Some(100.0));
    assert_eq!(t.r, Some(2.0));
}

#[test]
fn a_gap_beyond_the_chase_cap_does_not_fill() {
    let h = hit(Timing::LineCross, 100.0, 95.0, 98.0, false);
    let gap = 100.0 * (1.0 + CHASE_CAP) + 1.0;
    let t = track(&h, &[bar(gap, gap + 1.0, gap - 0.5, gap)]);
    assert_eq!(t.outcome, Outcome::WatchOpen);
}

#[test]
fn a_close_under_x_ends_the_watch_and_a_held_trade() {
    // Close confirmation never reached, then a close under 95 × 0.995.
    let w = hit(Timing::CloseConfirm, 100.0, 95.0, 98.0, false);
    let t = track(
        &w,
        &[bar(98.0, 99.0, 96.5, 97.0), bar(97.0, 97.5, 94.6, 94.0)],
    );
    assert_eq!(t.outcome, Outcome::WatchInvalidated);
    let h = hit(Timing::LimitAtLine, 100.0, 95.0, 101.0, false);
    // Filled at 100, then a close under X without touching H = 94.
    let t = track(
        &h,
        &[bar(101.0, 101.0, 99.5, 100.0), bar(99.0, 99.5, 94.2, 94.3)],
    );
    assert_eq!(t.outcome, Outcome::Invalidated);
    assert_eq!(t.fill, Some(100.0));
}

#[test]
fn a_same_bar_stop_and_target_resolve_to_the_stop() {
    let h = hit(Timing::AtClose, 100.0, 95.0, 100.0, true);
    let t = track(&h, &[bar(100.0, 120.0, 90.0, 100.0)]);
    assert_eq!(t.outcome, Outcome::Stop);
    assert_eq!(t.fill_after, Some(0));
    assert_eq!(t.exit, Some(94.0));
}

// ── the corpus and its fixtures ──────────────────────────────────────────────

/// Rows `(open, high, low, close, volume)` → bars at scale 2 (each price rounded to the cent, the
/// high and low widened to cover the open and close) on the weekday calendar from 2024-01-01.
fn bars_from(rows: &[(f64, f64, f64, f64, f64)]) -> (Vec<Bar>, Vec<i32>) {
    let mut bars = Vec::with_capacity(rows.len());
    let mut days = Vec::with_capacity(rows.len());
    let mut day: i32 = 19_723; // 2024-01-01 (Monday)
    let cents = |p: f64| (p * 100.0).round() as i64;
    for (i, &(o, h, l, c, v)) in rows.iter().enumerate() {
        let (o, c) = (cents(o), cents(c));
        let (h, l) = (cents(h).max(o).max(c), cents(l).min(o).min(c));
        bars.push(
            Bar::new(
                i as i64 * DAY_NS,
                px(o),
                px(h),
                px(l),
                px(c),
                v.round() as i64,
            )
            .expect("a valid bar"),
        );
        days.push(day);
        day += if (day + 3).rem_euclid(7) == 4 { 3 } else { 1 };
    }
    (bars, days)
}

/// SplitMix64: a seeded stream for the corpus, no dependency.
struct Rng(u64);

impl Rng {
    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// Uniform in `[0, 1)`.
    fn unit(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / (1_u64 << 53) as f64
    }

    fn between(&mut self, lo: f64, hi: f64) -> f64 {
        lo + (hi - lo) * self.unit()
    }

    /// About standard normal (Irwin–Hall over twelve uniforms).
    fn normal(&mut self) -> f64 {
        (0..12).map(|_| self.unit()).sum::<f64>() - 6.0
    }
}

/// A seeded walk through drift regimes (down, flat, up; calm to wild) with episodic gap-ups on
/// heavy volume, gap-downs reclaimed the same day and money surges: the shapes the 33 setups
/// look for, none placed by hand.
fn generated(seed: u64, len: usize) -> (Vec<Bar>, Vec<i32>) {
    const DRIFTS: [f64; 7] = [-0.006, -0.003, 0.0, 0.0, 0.002, 0.004, 0.008];
    let mut rng = Rng(seed);
    let mut close = rng.between(20.0, 150.0);
    let base_volume = rng.between(2.0e5, 2.0e6);
    let (mut drift, mut sigma, mut left) = (0.0, 0.02, 0_usize);
    let mut rows = Vec::with_capacity(len);
    for _ in 0..len {
        if left == 0 {
            drift = DRIFTS[(rng.next_u64() % 7) as usize];
            sigma = rng.between(0.006, 0.03);
            left = 15 + (rng.next_u64() % 90) as usize;
        }
        left -= 1;
        let event = rng.unit();
        let (gap, change, volume) = if event < 0.012 {
            // An episodic gap up on heavy volume.
            (
                rng.between(0.10, 0.20),
                rng.between(-0.02, 0.06),
                rng.between(3.5, 8.0),
            )
        } else if event < 0.022 {
            // A gap down reclaimed the same day.
            (
                rng.between(-0.08, -0.03),
                rng.between(0.03, 0.07),
                rng.between(2.2, 4.0),
            )
        } else if event < 0.03 {
            // A money surge.
            (
                rng.between(0.0, 0.03),
                rng.between(0.15, 0.22),
                rng.between(5.5, 9.0),
            )
        } else {
            (
                sigma * 0.25 * rng.normal(),
                drift + sigma * rng.normal(),
                rng.between(0.6, 1.5),
            )
        };
        let open = (close * (1.0 + gap)).max(1.0);
        let next = (open * (1.0 + change)).max(1.0);
        let high = open.max(next) * (1.0 + sigma * rng.unit());
        let low = open.min(next) * (1.0 - sigma * rng.unit());
        rows.push((open, high, low, next, base_volume * volume));
        close = next;
    }
    bars_from(&rows)
}

/// One `bars_from` row: open, high, low, close, volume.
type Row = (f64, f64, f64, f64, f64);
/// A local bar: close, low (`None` = a 0.5 % wick under the body), volume.
type Local = (f64, Option<f64>, f64);
/// The fixtures' steady volume.
const V: f64 = 1.0e6;

/// `n` bars moving geometrically from `start` to `end`, each opening at the previous close, with
/// ±1 % wicks and the steady volume.
fn trend_rows(start: f64, end: f64, n: i32) -> Vec<Row> {
    let mut rows = Vec::new();
    let mut prev = start;
    for i in 0..n {
        let c = start * (end / start).powf(f64::from(i) / f64::from(n - 1));
        let o = if i == 0 { c } else { prev };
        rows.push((o, o.max(c) * 1.01, o.min(c) * 0.99, c, V));
        prev = c;
    }
    rows
}

/// `rows` continued by `local`: each bar opens at the previous close with a 0.5 % wick over its
/// body (and under it, unless a low is given).
fn then(mut rows: Vec<Row>, local: &[Local]) -> Vec<Row> {
    let mut prev = rows.last().map_or(0.0, |r| r.3);
    for &(c, low, volume) in local {
        let o = prev;
        rows.push((
            o,
            o.max(c) * 1.005,
            low.unwrap_or(o.min(c) * 0.995),
            c,
            volume,
        ));
        prev = c;
    }
    rows
}

/// A 260-bar move from `start` to 108, then a floor at 99–100 tested three times with rallies of
/// about 12 % between: the floor bar (index 264, low 99.00) founds a swing-low support zone, the
/// second test (276) joins it, and the last bar (286) touches it a third time and closes 0.6 over
/// its top. From 200 the floor sits in a downtrend (SMA50 < SMA200, close < SMA200); from 54 in
/// an uptrend.
fn floor_after(start: f64) -> (Vec<Bar>, Vec<i32>) {
    const TESTS: [Local; 27] = [
        (106.0, None, V),
        (104.0, None, V),
        (102.5, None, V),
        (101.0, None, V),
        (100.0, Some(99.0), V), // 264: the floor
        (102.0, None, V),
        (104.5, None, V),
        (107.0, None, V),
        (109.5, None, V),
        (111.0, None, V),
        (112.0, None, V),
        (110.0, None, V),
        (107.5, None, V),
        (105.0, None, V),
        (103.0, None, V),
        (101.2, None, V),
        (100.4, Some(99.8), V), // 276: the second test
        (102.0, None, V),
        (104.5, None, V),
        (107.0, None, V),
        (109.5, None, V),
        (111.5, None, V),
        (109.0, None, V),
        (106.5, None, V),
        (104.0, None, V),
        (102.0, None, V),
        (100.6, Some(99.8), V), // 286: the third test, judged
    ];
    bars_from(&then(trend_rows(start, 108.0, 260), &TESTS))
}

/// One floor test after a rise from 54 to 108: the floor bar (264, low 99.00) founds a swing-low
/// zone at 99.00–100.00, a rally to 112 confirms it, the price falls back, and `tail` is the last
/// five bars, the last closing at 100.60 on a low of 99.80. The floor is the only swing low of
/// the last 120 bars, so no support trendline forms.
fn single_floor(tail: &[Local]) -> (Vec<Bar>, Vec<i32>) {
    const HEAD: [Local; 15] = [
        (106.0, None, V),
        (104.0, None, V),
        (102.5, None, V),
        (101.0, None, V),
        (100.0, Some(99.0), V), // 264: the floor
        (102.0, None, V),
        (104.5, None, V),
        (107.0, None, V),
        (109.5, None, V),
        (111.0, None, V),
        (112.0, None, V),
        (110.0, None, V),
        (107.5, None, V),
        (105.0, None, V),
        (103.0, None, V),
    ];
    bars_from(&then(then(trend_rows(54.0, 108.0, 260), &HEAD), tail))
}

/// Four closes inside the zone: the 5-day average (99.76) sits in its box.
const MA5_IN_ZONE: [Local; 5] = [
    (99.6, Some(99.1), V),
    (99.4, Some(99.05), V),
    (99.5, Some(99.1), V),
    (99.7, Some(99.2), V),
    (100.6, Some(99.8), V),
];
/// Four closes over the zone: the 5-day average (101.30) sits over the price, 1.3 over the box.
const MA5_OVER_ZONE: [Local; 5] = [
    (102.2, None, V),
    (101.6, None, V),
    (101.2, None, V),
    (100.9, None, V),
    (100.6, Some(99.8), V),
];

/// A fall from 150 to 92, a swing low at 87.00 inside the 20 bars before the last (the level the
/// reclaim reads), a capitulation day on 5× volume, three dry bars on half volume, then the last
/// bar closing back over 87 at 89 on `reclaim_volume`.
fn capitulation_reclaim(reclaim_volume: f64) -> (Vec<Bar>, Vec<i32>) {
    let local: [Local; 21] = [
        (91.0, None, V),
        (90.0, None, V),
        (89.2, None, V),
        (88.5, None, V),
        (88.0, None, V),
        (87.5, Some(87.0), V), // the swing low
        (89.0, None, V),
        (90.5, None, V),
        (91.5, None, V),
        (92.5, None, V),
        (93.0, None, V),
        (92.0, None, V),
        (90.5, None, V),
        (89.0, None, V),
        (87.8, None, V),
        (86.5, None, V),
        (84.0, None, 5.0 * V), // capitulation
        (83.6, None, 0.5 * V),
        (83.3, None, 0.5 * V),
        (83.0, None, 0.5 * V),
        (89.0, None, reclaim_volume), // the reclaim, judged
    ];
    bars_from(&then(trend_rows(150.0, 92.0, 240), &local))
}

/// A steady rise from 50 to 150 (the trend template holds), then the pullback rows `tail` (open,
/// high, low, close): a peak at 156 the judged bar's last 20 never top, and the legs after it.
fn h2_after(tail: &[(f64, f64, f64, f64)]) -> (Vec<Bar>, Vec<i32>) {
    let mut rows = trend_rows(50.0, 150.0, 280);
    rows.extend(tail.iter().map(|&(o, h, l, c)| (o, h, l, c, V)));
    bars_from(&rows)
}

/// The peak, then two lower highs: the first leg down.
const H2_PEAK_AND_LEG: [(f64, f64, f64, f64); 3] = [
    (150.0, 156.0, 149.5, 155.0), // the peak
    (155.0, 155.5, 152.0, 153.0),
    (153.0, 153.5, 150.5, 151.0),
];

/// `H2_PEAK_AND_LEG`, then `rest`.
fn h2_leg(rest: &[(f64, f64, f64, f64)]) -> Vec<(f64, f64, f64, f64)> {
    let mut rows = H2_PEAK_AND_LEG.to_vec();
    rows.extend_from_slice(rest);
    rows
}

/// A 20-day breakout out of a 60-bar base at 100 (index 60, closing 103), then `after` closes,
/// a base at `base` for 30 bars and a fresh breakout closing at `last` — the turtles' S1 on the
/// last bar, its previous breakout's trade replayed by the rule.
fn s1_after(after: &[f64], base: f64, last: f64) -> (Vec<Bar>, Vec<i32>) {
    let mut closes = vec![100.0; 60];
    closes.push(103.0);
    closes.extend_from_slice(after);
    closes.extend(std::iter::repeat_n(base, 30));
    closes.push(last);
    series(&closes)
}

/// The S1 breakout won: a rally to 121, the 10-day low taken on the way back at about 108.9 —
/// over the entry — then a base at 108 and a new breakout at 112.
fn s1_won() -> (Vec<Bar>, Vec<i32>) {
    s1_after(
        &[
            104.0, 106.0, 108.0, 110.0, 112.0, 114.0, 116.0, 118.0, 120.0, 121.0, 118.0, 115.0,
            112.0, 109.0, 106.0,
        ],
        108.0,
        112.0,
    )
}

/// The S1 breakout lost: back under the base, the 10-day low (99) taken under the entry (101) —
/// then a base at 96 and a new breakout at 99.
fn s1_lost() -> (Vec<Bar>, Vec<i32>) {
    s1_after(&[101.0, 99.0, 97.0, 95.0], 96.0, 99.0)
}

/// 70 flat bars at 100 (lows 99), the new 20-bar low (97.00) printed `printed_back` bars before
/// the last bar, the bars between it and the last bar over it, then a last bar breaking under
/// it (96.50) and closing back over it (98.80) — Turtle Soup when the low is four bars old.
fn soup(printed_back: usize) -> (Vec<Bar>, Vec<i32>) {
    let mut rows: Vec<Row> = (0..70).map(|_| (100.0, 101.0, 99.0, 100.0, V)).collect();
    rows.push((100.0, 100.5, 97.0, 98.0, V)); // the new 20-bar low
    for _ in 1..printed_back {
        rows.push((98.0, 99.5, 97.8, 99.0, V));
    }
    rows.push((99.0, 99.6, 96.5, 98.8, V)); // the breakdown, reclaimed: judged
    bars_from(&rows)
}

/// Closes → rows opening at the previous close with `wick` (a fraction) over and under the body,
/// bar `i`'s volume `volume(i)`.
fn rows_of(closes: &[f64], wick: f64, volume: impl Fn(usize) -> f64) -> Vec<Row> {
    let mut rows = Vec::with_capacity(closes.len());
    for (i, &c) in closes.iter().enumerate() {
        let o = if i == 0 { c } else { closes[i - 1] };
        rows.push((
            o,
            o.max(c) * (1.0 + wick),
            o.min(c) * (1.0 - wick),
            c,
            volume(i),
        ));
    }
    rows
}

/// Closes from `start` through each `(to, bars)` leg in turn, each leg geometric over its bars.
fn path(start: f64, legs: &[(f64, usize)]) -> Vec<f64> {
    let mut closes = vec![start];
    for &(to, bars) in legs {
        let from = *closes.last().expect("a start");
        closes.extend((1..=bars).map(|i| from * (to / from).powf(i as f64 / bars as f64)));
    }
    closes
}

/// O'Neil's cup with handle in a stage-2 trend: a rise from 50 to the left rim (100, bar 199), a
/// 50-bar fall to the cup's low (76), a rise to 95 and on to the right rim (99.5, bar 301), a
/// 7-bar handle down to `handle` on half volume (rule `.6`'s dry-up), then the judged bar closing
/// at `last` (±1 % wicks). With the handle at 97 the cup is formed (102 bars, ~25 % deep, the
/// handle in its upper half); at 86 the handle sits in the lower half and runs too deep — a cup
/// the detector does not form.
fn cup(last: f64, handle: f64) -> (Vec<Bar>, Vec<i32>) {
    let mut closes = path(
        50.0,
        &[
            (100.0, 199),
            (76.0, 50),
            (95.0, 25),
            (99.5, 27),
            (handle, 7),
        ],
    );
    closes.push(last);
    bars_from(&rows_of(&closes, 0.01, |i| {
        if (302..=308).contains(&i) { 0.5 * V } else { V }
    }))
}

/// Minervini's VCP in a stage-2 trend: a rise to 100, then three contractions — 25 %, 14 %, 9 % —
/// and a rise back to 96.5 (judged, under the last swing high, ±0.5 % wicks). `dry`: the last
/// contraction on 40 % volume (the dry-up the detector requires); else on full volume.
fn vcp(dry: bool) -> (Vec<Bar>, Vec<i32>) {
    let closes = path(
        50.0,
        &[
            (100.0, 199),
            (75.0, 10),
            (98.0, 15),
            (84.3, 8),
            (97.0, 10),
            (89.2, 6),
            (96.5, 5),
        ],
    );
    let quiet = |i: usize| dry && (241..=249).contains(&i);
    bars_from(&rows_of(
        &closes,
        0.005,
        |i| if quiet(i) { 0.4 * V } else { V },
    ))
}

/// O'Neil's W as a base in an uptrend (rule `.6`): a dip from 55 to 45 (the swing low the ≥ 30 %
/// prior advance is read from), a rise to 100, the first bottom, the middle peak, the second
/// bottom (within 1 % of the first — under it, a recorded shakeout) on 60 % volume, and a rally
/// back toward the peak (judged, ±1 % wicks).
fn double_bottom(legs: &[(f64, usize)]) -> (Vec<Bar>, Vec<i32>) {
    let mut all = vec![(45.0, 10), (100.0, 199)];
    all.extend_from_slice(legs);
    let middle = 10 + 199 + legs[0].1 + legs[1].1;
    let second = middle + legs[2].1;
    bars_from(&rows_of(&path(55.0, &all), 0.01, |i| {
        if (middle..=second).contains(&i) {
            0.6 * V
        } else {
            V
        }
    }))
}

/// A W about 22 % deep from its left high.
const W_SHALLOW: [(f64, usize); 4] = [(80.0, 14), (90.0, 9), (79.5, 9), (88.0, 8)];
/// The same W about 34 % deep — past O'Neil's 30 %.
const W_DEEP: [(f64, usize); 4] = [(68.0, 14), (78.0, 9), (67.6, 9), (76.0, 8)];

/// Bulkowski's high tight flag broken out on the judged bar: 230 bars at 50, a 19-bar pole to 100
/// (+100 %), a 6-bar flag drifting to 92, then the judged bar closing at 103 over the flag.
fn high_tight_flag_breakout() -> (Vec<Bar>, Vec<i32>) {
    let mut closes = vec![50.0; 230];
    closes.extend(path(50.0, &[(100.0, 19), (92.0, 6)]).into_iter().skip(1));
    closes.push(103.0);
    bars_from(&rows_of(&closes, 0.01, |_| V))
}

/// O'Neil's flat base broken out on the judged bar (rule `.6`): a dip from 60 to 50 (the swing low
/// of the prior advance), a 220-bar rise to 80 (the template's year of bars), a 30-bar base from
/// that top swinging between about 72 and 79.5 (about 12 % deep) with its last 10 bars on half
/// volume (the dry-up), then the judged bar closing at 82 — over the top, inside the 3 % chase cap.
fn flat_base_breakout() -> (Vec<Bar>, Vec<i32>) {
    let mut closes = path(60.0, &[(50.0, 10), (80.0, 220)]);
    closes.extend([
        76.5, 74.0, 72.0, 73.5, 76.0, 78.5, 79.5, 77.0, 74.5, 72.5, 74.0, 76.5, 78.0, 79.0, 77.5,
        75.0, 73.0, 74.0, 76.0, 77.5, 78.5, 78.0, 77.0, 76.5, 77.0, 77.5, 78.0, 77.5, 78.0, 78.5,
    ]);
    closes.push(82.0);
    let n = closes.len();
    bars_from(&rows_of(&closes, 0.01, |i| {
        if (n - 11..=n - 2).contains(&i) {
            0.5 * V
        } else {
            V
        }
    }))
}

/// A rise from 50 to 100 over 230 bars (close over MA200), a wide prior bar (low 94.00), then a
/// green gap-down day opening at `open` on 2.5× volume that recovers to `close` — the engine's
/// gap-down reclaim; Larry Williams' Oops only when the open is under the prior low.
fn gap_down(open: f64, low: f64, high: f64, close: f64) -> (Vec<Bar>, Vec<i32>) {
    let mut rows = trend_rows(50.0, 100.0, 230);
    rows.push((100.0, 101.0, 94.0, 100.0, V));
    rows.push((open, high, low, close, 2.5 * V));
    bars_from(&rows)
}

/// The corpus every rule golden walks: the floor, D2 and E3 fixtures (each with its near miss),
/// the base above, the H2, S1, Turtle Soup and gap-down fixtures, and 16 seeded walks of 330 bars.
static CORPUS: LazyLock<Vec<(Vec<Bar>, Vec<i32>)>> = LazyLock::new(|| {
    let mut corpus = vec![
        floor_after(200.0),
        floor_after(54.0),
        single_floor(&MA5_IN_ZONE),
        single_floor(&MA5_OVER_ZONE),
        capitulation_reclaim(4.0 * V),
        capitulation_reclaim(1.2 * V),
        series(&trend_then_base()),
        h2_after(&h2_leg(&H2_SIGNAL)),
        s1_won(),
        s1_lost(),
        soup(5),
        gap_down(93.0, 92.5, 95.5, 95.0),
        cup(103.0, 97.0),
        vcp(true),
        double_bottom(&W_SHALLOW),
        high_tight_flag_breakout(),
        flat_base_breakout(),
    ];
    corpus.extend((1..=16).map(|seed| generated(seed, 330)));
    corpus
});

/// Every judgeable prefix of the corpus (60 bars and up).
fn prefixes() -> impl Iterator<Item = (&'static [Bar], &'static [i32])> {
    CORPUS
        .iter()
        .flat_map(|(bars, days)| (59..bars.len()).map(move |end| (&bars[..=end], &days[..=end])))
}

/// The trend template's verdict on the last bar (`trend_template.rs`, the design's §2-F1).
fn template_passes(bars: &[Bar]) -> bool {
    trend_template(bars)
        .ok()
        .flatten()
        .is_some_and(|tt| tt.grade == TrendTemplateGrade::Pass)
}

// ── rules `.4` and `.5` against rule `.3` ───────────────────────────────────

#[test]
fn rule_five_keeps_rule_three_s_pairs() {
    // Rule `.6` keeps `.5`'s (and `.3`'s) pairs and order; only the A3 definitions moved. Rule `.8`
    // appends five pairs after them.
    assert_eq!(SETUP_RULE, "scan-setups.2026-10-18.8");
    assert_eq!(rule_3::SETUP_RULE, "scan-setups.2026-10-11.3");
    let now: Vec<(&str, &str)> = SETUP_TIMINGS[..rule_3::SETUP_TIMINGS.len()]
        .iter()
        .map(|(s, t)| (*s, t.code()))
        .collect();
    let then: Vec<(&str, &str)> = rule_3::SETUP_TIMINGS
        .iter()
        .map(|(s, t)| (*s, t.code()))
        .collect();
    assert_eq!(now, then);
    assert!(OBSERVE_ONLY.is_empty() && rule_3::OBSERVE_ONLY.is_empty());
}

/// A zone setup's `X` by decision D-2 as amended 2026-10-12 (rule `.5`), stated apart from the
/// judge: the bottom of the next valid support under the entry zone (`supports_below`'s first)
/// while the stop its package plans on it — `E − H`, `H = X − cushion × ATR` — is no wider than the
/// package's cap of `E` (the setup factory's `STOP_TOO_WIDE` test, in the judge's arithmetic), else
/// the entry zone's own bottom, `.3`'s `X` — which is also `X` with no support under the zone.
fn zone_x_by_definition(zones: &ZoneSet, zone: &Zone, e: f64, atr: f64) -> f64 {
    let own = to_f64(zone.lo);
    zones.supports_below(zone.lo).first().map_or(own, |next| {
        let x = to_f64(next.lo);
        if planned_stop_fits(e, x, atr) { x } else { own }
    })
}

/// Whether the stop the zone setups' packages plan on `X` fits their cap:
/// `(E − (X − cushion × ATR)) × 10⁶ ≤ cap (ppm) × E`.
fn planned_stop_fits(e: f64, x: f64, atr: f64) -> bool {
    let h = x - f64::from(ZONE_HARD_STOP_CUSHION_ATR_PPM) / 1e6 * atr;
    (e - h) * 1e6 <= f64::from(ZONE_STOP_WIDTH_CAP_PPM) * e
}

/// Over every prefix of the corpus the zone setups state what the frozen `.3` judge states — gate
/// (B2, D2, D3; C4 on a trend-template day — rule `.4` adds the template to its gate), entry,
/// `fired` and bucket — and an invalidation that is the next support's bottom (deeper than `.3`'s)
/// only where the planned stop on it fits the cap, `.3`'s own exactly where it does not or no
/// support lies under the zone. Both branches of rule `.5` are reached.
#[test]
fn zone_setups_keep_rule_three_s_gates_and_entries() {
    let mut compared: BTreeMap<&str, usize> = BTreeMap::new();
    let (mut kept, mut fell_back, mut none_under) = (0_usize, 0_usize, 0_usize);
    for (bars, days) in prefixes() {
        let template = template_passes(bars);
        let now: Vec<SetupHit> = scan(bars, days, FLOOR)
            .into_iter()
            .filter(|h| ZONE_SETUPS.contains(&h.setup))
            .collect();
        let then: Vec<rule_3::SetupHit> = rule_3::scan(bars, days)
            .into_iter()
            .filter(|h| ZONE_SETUPS.contains(&h.setup))
            .filter(|h| h.setup != "C4_SUPPORT_ZONE" || template)
            .collect();
        let what = format!("prefix of {} bars: {now:?} vs {then:?}", bars.len());
        assert_eq!(now.len(), then.len(), "{what}");
        let zones = (!now.is_empty()).then(|| build_zones(bars, None, None).expect("zones"));
        for (n, o) in now.iter().zip(&then) {
            assert_eq!(
                (
                    n.setup,
                    n.timing.code(),
                    n.entry.to_bits(),
                    n.fired,
                    n.bucket.code()
                ),
                (
                    o.setup,
                    o.timing.code(),
                    o.entry.to_bits(),
                    o.fired,
                    o.bucket.code()
                ),
                "{what}"
            );
            // `.3`'s X is the entry zone's bottom; rule `.5` keeps the next support's under it
            // only where the planned stop fits, and is `.3`'s X bit for bit everywhere else.
            let zones = zones.as_ref().expect("zones");
            let zone = zones
                .supports()
                .into_iter()
                .find(|z| to_f64(z.hi) == n.entry && to_f64(z.lo) == o.invalidation)
                .expect("the entry zone, `.3`'s X its bottom");
            match zones.supports_below(zone.lo).first() {
                Some(next) if planned_stop_fits(n.entry, to_f64(next.lo), n.atr) => {
                    assert_eq!(n.invalidation, to_f64(next.lo), "{what}");
                    assert!(n.invalidation < o.invalidation, "{what}");
                    kept += 1;
                }
                Some(_) => {
                    assert_eq!(n.invalidation.to_bits(), o.invalidation.to_bits(), "{what}");
                    fell_back += 1;
                }
                None => {
                    assert_eq!(n.invalidation.to_bits(), o.invalidation.to_bits(), "{what}");
                    none_under += 1;
                }
            }
            *compared.entry(n.setup).or_default() += 1;
        }
    }
    eprintln!(
        "zone setups compared: {compared:?}; X kept at the next support {kept}, fell back to `.3`'s \
         {fell_back}, no support under {none_under}"
    );
    // Not vacuous: every zone setup is compared, and both branches of rule `.5` are taken.
    assert_eq!(compared.len(), ZONE_SETUPS.len(), "{compared:?}");
    assert!(
        kept >= 1,
        "the corpus never keeps a next support inside the cap"
    );
    assert!(
        fell_back >= 1,
        "the corpus never falls back from a next support outside the cap"
    );
}

// ── D3, D2, E3 by their definitions ─────────────────────────────────────────

/// D3 needs the downtrend: the same floor, tested the same way, is D3 after a fall and never D3
/// after a rise.
#[test]
fn d3_requires_downtrend() {
    let (down, down_days) = floor_after(200.0);
    let t = down.len() - 1;
    let closes: Vec<f64> = down.iter().map(|b| to_f64(b.close())).collect();
    let sma = |w: usize| closes[t + 1 - w..=t].iter().sum::<f64>() / w as f64;
    assert!(
        sma(50) < sma(200) && closes[t] < sma(200),
        "the fixture falls"
    );

    let hits = scan(&down, &down_days, FLOOR);
    let d3: Vec<&SetupHit> = hits.iter().filter(|h| h.setup == D3).collect();
    assert_eq!(d3.len(), 1, "{hits:#?}");
    let h = d3[0];
    assert_eq!(
        (h.archetype, h.playbook, h.timing, h.fired),
        (Archetype::Support, "S09", Timing::LimitAtLine, false)
    );
    // No support under the floor after the fall: X is the floor zone's own bottom.
    assert_eq!(h.invalidation, 99.0, "X = the floor's low");
    assert!(h.hard_stop < h.invalidation && h.invalidation < h.entry);
    assert_eq!(h.hard_stop, h.invalidation - H_ATR * h.atr);
    assert_eq!(h.bucket, Bucket::Ready, "{h:?}");
    // The zone it names is `build_zones`' own: ACTIVE, founded on the floor, touched three times.
    let zones = build_zones(&down, None, None).expect("zones");
    let zone = zones
        .supports()
        .into_iter()
        .find(|z| to_f64(z.hi) == h.entry && to_f64(z.lo) == h.invalidation)
        .expect("E and X are a support zone's top and bottom");
    assert_eq!(zone.state, ZoneState::Active);
    assert_eq!(zone.created_idx, 264);
    assert!(zone.touches >= 2, "{zone:?}");
    assert!(
        zones.supports_below(zone.lo).is_empty(),
        "no support under it"
    );
    // Its geometry: the zone's box from the floor, its member swings, the lines from the floor.
    let with = scan_with_geometry(&down, &down_days, FLOOR);
    let g = &with
        .iter()
        .find(|g| g.hit.setup == D3)
        .expect("D3 with geometry")
        .geometry;
    let zone_box = g
        .boxes
        .iter()
        .find(|b| b.role == BoxRole::Zone)
        .expect("a ZONE box");
    assert_eq!(
        (zone_box.from_at, zone_box.to_at, zone_box.lo, zone_box.hi),
        (264, t, h.invalidation, h.entry)
    );
    let members: Vec<(usize, f64)> = zone
        .pivots
        .iter()
        .map(|p| (p.idx, to_f64(p.price)))
        .collect();
    let marked: Vec<(usize, f64)> = g.pivots.iter().map(|p| (p.at, p.price)).collect();
    assert_eq!(marked, members);
    assert!(g.pivots.iter().all(|p| p.label == PivotLabel::SwingLow));
    assert_eq!(g.start, 264);

    // The same floor after a rise: no downtrend, so no D3; C4 there needs the trend template.
    let (up, up_days) = floor_after(54.0);
    let hits = scan(&up, &up_days, FLOOR);
    assert!(hits.iter().all(|h| h.setup != D3), "{hits:#?}");
    let c4 = hits.iter().find(|h| h.setup == "C4_SUPPORT_ZONE");
    assert_eq!(c4.is_some(), template_passes(&up), "{hits:#?}");
    if let Some(c4) = c4 {
        assert_eq!(c4.invalidation, 99.0);
    }
}

/// The scan's ATR(14), restated (Wilder, seeded with the first 14 true ranges' mean).
fn wilder_atr14(o: &[Ohlcv], end: usize) -> Option<f64> {
    const P: usize = 14;
    if end < P {
        return None;
    }
    let tr = |i: usize| {
        let pc = o[i - 1].close;
        (o[i].high - o[i].low)
            .max((o[i].high - pc).abs())
            .max((o[i].low - pc).abs())
    };
    let mut a = (1..=P).map(tr).sum::<f64>() / P as f64;
    for i in P + 1..=end {
        a = (a * (P as f64 - 1.0) + tr(i)) / P as f64;
    }
    (a.is_finite() && a > 0.0).then_some(a)
}

/// D3 by its definition (STR-31 §0, rules `.4` and `.5`), stated apart from the judge: in a
/// downtrend (SMA50 < SMA200, close < SMA200), the nearest ACTIVE support zone with at least two
/// touches whose box the close sits in or within 0.5 ATR above; `E` = its top, `X` =
/// [`zone_x_by_definition`] (decision D-2 as amended) — under the judge's common gates (`H > 0`,
/// `X < E`).
fn d3_by_definition(bars: &[Bar]) -> Option<(f64, f64)> {
    let o = pyf::ohlcv_of(bars);
    let t = o.len() - 1;
    let atr = wilder_atr14(&o, t)?;
    let sma = |w: usize| {
        (t + 1 >= w).then(|| o[t + 1 - w..=t].iter().map(|b| b.close).sum::<f64>() / w as f64)
    };
    let (m50, m200, c) = (sma(50)?, sma(200)?, o[t].close);
    if !(m50 < m200 && c < m200) {
        return None;
    }
    let zones = build_zones(bars, None, None).ok()?;
    let z = zones.supports().into_iter().find(|z| {
        z.state == ZoneState::Active
            && z.touches >= 2
            && c >= to_f64(z.lo)
            && c - to_f64(z.hi) <= READY_ATR * atr
    })?;
    let e = to_f64(z.hi);
    let x = zone_x_by_definition(&zones, z, e, atr);
    (x - H_ATR * atr > 0.0 && x < e && c >= x * (1.0 - X_BUFFER)).then_some((e, x))
}

/// Over every prefix of the corpus D3 fires exactly when its definition holds, on the zone the
/// definition names.
#[test]
fn d3_matches_its_definition_on_the_corpus() {
    let mut fired = 0_usize;
    for (bars, days) in prefixes() {
        let got: Vec<(f64, f64)> = scan(bars, days, FLOOR)
            .iter()
            .filter(|h| h.setup == D3)
            .map(|h| (h.entry, h.invalidation))
            .collect();
        let want: Vec<(f64, f64)> = d3_by_definition(bars).into_iter().collect();
        assert_eq!(got, want, "prefix of {} bars", bars.len());
        fired += got.len();
    }
    eprintln!("D3 fired on {fired} prefixes");
    assert!(fired >= 1, "the corpus never reaches D3");
}

/// D2's support evidence as its definition states it, built here apart from the judge: the key
/// levels of the daily bars, their complete Monday-based weeks (not the last bar's week, not a
/// first week the window starts after its Monday), the last close, ATR(14) and the last bar's
/// breakout detections — without the prior session's high and low.
fn d2_key_levels(bars: &[Bar], days: &[i32]) -> Option<KeyLevels> {
    let week = |d: i32| (d + 3).div_euclid(7);
    let (first, last) = (week(days[0]), week(days[days.len() - 1]));
    let from_monday = (days[0] + 3).rem_euclid(7) == 0;
    let mut weeks: Vec<Bar> = Vec::new();
    let mut i = 0;
    while i < bars.len() {
        let w = week(days[i]);
        let mut j = i;
        while j + 1 < bars.len() && week(days[j + 1]) == w {
            j += 1;
        }
        if w != last && (w != first || from_monday) {
            let span = &bars[i..=j];
            weeks.push(
                Bar::new(
                    span[0].ts_ns(),
                    span[0].open(),
                    span.iter().map(Bar::high).max_by_key(|p| p.raw())?,
                    span.iter().map(Bar::low).min_by_key(|p| p.raw())?,
                    span[span.len() - 1].close(),
                    span.iter().map(Bar::volume).sum(),
                )
                .ok()?,
            );
        }
        i = j + 1;
    }
    let detections: Vec<_> = [momentum_52w(bars).ok()?, rectangle(bars).ok()?]
        .into_iter()
        .flatten()
        .collect();
    let mut levels = build_key_levels(
        &KeyLevelInputs {
            d1: bars,
            w1: &weeks,
            price: bars[bars.len() - 1].close(),
            atr: wilder_atr(bars, 14).ok()?,
            detections: &detections,
        },
        None,
    )
    .ok()?;
    levels.prior_high = None;
    levels.prior_low = None;
    Some(levels)
}

/// D2 by its definition (rules `.3`, `.4` and `.5`), stated apart from the judge: in the pullback
/// uptrend (SMA50 over SMA200, the close over SMA200), the nearest support zone whose box the
/// close sits in or within 0.5 ATR above — not a flipped one — whose sources span at least two
/// families once [`d2_key_levels`] are attached; `E` = its top, `X` = [`zone_x_by_definition`]
/// (decision D-2 as amended) — under the judge's common gates.
fn d2_by_definition(bars: &[Bar], days: &[i32]) -> Option<(f64, f64)> {
    let o = pyf::ohlcv_of(bars);
    let t = o.len() - 1;
    let atr = wilder_atr14(&o, t)?;
    let sma = |w: usize| {
        (t + 1 >= w).then(|| o[t + 1 - w..=t].iter().map(|b| b.close).sum::<f64>() / w as f64)
    };
    let (m50, m200, c) = (sma(50)?, sma(200)?, o[t].close);
    if !(m50 > m200 && c > m200) {
        return None;
    }
    let zones = build_zones(bars, None, None).ok()?;
    let z = zones
        .supports()
        .into_iter()
        .find(|z| c >= to_f64(z.lo) && c - to_f64(z.hi) <= READY_ATR * atr)?;
    if z.state == ZoneState::Flipped {
        return None;
    }
    let with = build_zones(bars, Some(&d2_key_levels(bars, days)?), None).ok()?;
    if with.zones.get(z.ordinal)?.families < 2 {
        return None;
    }
    let e = to_f64(z.hi);
    let x = zone_x_by_definition(&zones, z, e, atr);
    (x - H_ATR * atr > 0.0 && x < e && c >= x * (1.0 - X_BUFFER)).then_some((e, x))
}

/// D2 fires where a support level of a second family meets the zone — here the 5-day average,
/// pinned in the box by four closes inside it — and C4 beside it on the same zone and lines on a
/// trend-template day; the same zone and last bar after four closes over the zone, with no level
/// of another family within the zones' tolerance, is no D2.
#[test]
fn d2_fires_where_a_second_support_family_meets_the_zone() {
    let floor = |bars: &[Bar]| {
        let zones = build_zones(bars, None, None).expect("zones");
        zones
            .supports()
            .into_iter()
            .find(|z| z.created_idx == 264)
            .map(|z| (z.ordinal, z.lo, z.hi))
            .expect("the floor zone")
    };
    let (bars, days) = single_floor(&MA5_IN_ZONE);
    let (ordinal, lo, hi) = floor(&bars);
    // The level, read off the producer rather than assumed: the 5-day average is the nearest one
    // under the price, inside the box.
    let atr = wilder_atr(&bars, 14).expect("atr").expect("warm");
    let ma = ma_levels(&bars, bars[bars.len() - 1].close(), atr, None)
        .expect("averages")
        .expect("near averages");
    let under = ma.support.expect("an average under the price");
    assert_eq!(under.period, 5, "{ma:?}");
    assert!(
        lo.raw() <= under.value.raw() && under.value.raw() <= hi.raw(),
        "{under:?}"
    );
    let levels = d2_key_levels(&bars, &days).expect("key levels");
    let with = build_zones(&bars, Some(&levels), None).expect("zones");
    assert!(
        with.zones[ordinal].families >= 2,
        "{:?}",
        with.zones[ordinal].sources
    );
    let hits = scan(&bars, &days, FLOOR);
    let d2 = hits
        .iter()
        .find(|h| h.setup == "D2_CONFLUENCE_ZONE")
        .expect("D2");
    assert_eq!(
        (d2.archetype, d2.playbook, d2.timing, d2.fired),
        (Archetype::Support, "S03s", Timing::LimitAtLine, false)
    );
    // The next valid support under the floor zone is the series' first low, which the rise from 54
    // confirmed as a swing low — so far under the floor that the stop the package plans on it
    // (`E − (X − 0.5 ATR)`) is wider than its 8 % cap, which rule `.4` published and the factory
    // then refused (`STOP_TOO_WIDE`). Rule `.5` (decision D-2 as amended) falls back to the floor
    // zone's own bottom, `.3`'s X.
    let zones = build_zones(&bars, None, None).expect("zones");
    let below = zones
        .supports_below(lo)
        .first()
        .map(|z| to_f64(z.lo))
        .expect("the rise's first low under the floor");
    assert!(below < 60.0, "{below}");
    assert!(!planned_stop_fits(to_f64(hi), below, d2.atr), "{below}");
    assert_eq!((d2.entry, d2.invalidation), (to_f64(hi), to_f64(lo)));
    assert!(
        planned_stop_fits(d2.entry, d2.invalidation, d2.atr),
        "{d2:?}"
    );
    let c4 = hits.iter().find(|h| h.setup == "C4_SUPPORT_ZONE");
    assert_eq!(c4.is_some(), template_passes(&bars), "{hits:#?}");
    if let Some(c4) = c4 {
        assert_eq!(
            (c4.entry, c4.invalidation, c4.hard_stop, c4.bucket),
            (d2.entry, d2.invalidation, d2.hard_stop, d2.bucket)
        );
    }

    // The near miss: the same zone and last bar; the average over the box, nothing else in reach.
    let (bars, days) = single_floor(&MA5_OVER_ZONE);
    let (ordinal, _, _) = floor(&bars);
    let levels = d2_key_levels(&bars, &days).expect("key levels");
    let with = build_zones(&bars, Some(&levels), None).expect("zones");
    assert_eq!(
        with.zones[ordinal].families, 1,
        "{:?}",
        with.zones[ordinal].sources
    );
    let hits = scan(&bars, &days, FLOOR);
    assert!(
        hits.iter().all(|h| h.setup != "D2_CONFLUENCE_ZONE"),
        "{hits:#?}"
    );
    assert_eq!(
        hits.iter().any(|h| h.setup == "C4_SUPPORT_ZONE"),
        template_passes(&bars),
        "{hits:#?}"
    );
}

/// Over every prefix of the corpus D2 fires exactly when its definition holds, on the zone it
/// names — beside C4 on that zone exactly on a trend-template day.
#[test]
fn d2_matches_its_definition_on_the_corpus() {
    let mut fired = 0_usize;
    for (bars, days) in prefixes() {
        let hits = scan(bars, days, FLOOR);
        let got: Vec<(f64, f64)> = hits
            .iter()
            .filter(|h| h.setup == "D2_CONFLUENCE_ZONE")
            .map(|h| (h.entry, h.invalidation))
            .collect();
        let want: Vec<(f64, f64)> = d2_by_definition(bars, days).into_iter().collect();
        assert_eq!(got, want, "prefix of {} bars", bars.len());
        let template = template_passes(bars);
        for &(e, x) in &got {
            assert_eq!(
                hits.iter()
                    .any(|h| h.setup == "C4_SUPPORT_ZONE" && (h.entry, h.invalidation) == (e, x)),
                template,
                "D2 and C4 at {} bars",
                bars.len()
            );
        }
        fired += got.len();
    }
    eprintln!("D2 fired on {fired} prefixes");
    assert!(fired >= 1, "the corpus never reaches D2");
}

/// E3 by its definition (rule `.4`), stated apart from the judge: the CRR engine's verdict with
/// the instrument's trend reading on the bar before the judged one (`trend_state` = DOWNTREND,
/// `daily::detect_crr`'s contract — the reclaim's own close does not undo it), both timings — `X`
/// = the 10-bar low, `E` = the reclaim level or the close if higher (T3), the close (T6) — under
/// the judge's common gates.
fn e3_by_definition(bars: &[Bar]) -> Vec<(Timing, f64, f64)> {
    let o = pyf::ohlcv_of(bars);
    let t = o.len() - 1;
    let Some(atr) = wilder_atr14(&o, t) else {
        return Vec::new();
    };
    let trend_down = trend_state(&bars[..t])
        .ok()
        .flatten()
        .map(|state| state == TrendState::Downtrend);
    let Some(cr) = daily::detect_crr(&o, trend_down).filter(|cr| cr.is_crr) else {
        return Vec::new();
    };
    let c = o[t].close;
    let x = o[t.saturating_sub(9)..=t]
        .iter()
        .map(|b| b.low)
        .fold(f64::INFINITY, f64::min);
    [
        (Timing::CloseConfirm, cr.reclaim_ref.max(c)),
        (Timing::AtClose, c),
    ]
    .into_iter()
    .filter(|&(_, e)| x - H_ATR * atr > 0.0 && x < e && c >= x * (1.0 - X_BUFFER))
    .map(|(timing, e)| (timing, e, x))
    .collect()
}

/// E3 fires on a capitulation reclaim in a downtrend — a close back over the swing low the price
/// broke, on heavy volume, after a climax and a dry-up and an RSI(2) turn — once under each
/// timing; the same bars with the reclaim on light volume (RVOL ≈ 1.07 < 1.5) are no E3.
#[test]
fn e3_fires_on_a_capitulation_reclaim_in_a_downtrend() {
    let (bars, days) = capitulation_reclaim(4.0 * V);
    let t = bars.len() - 1;
    // The engine's own readings first: a downtrend on the bar before, and the CRR verdict on it.
    assert_eq!(trend_state(&bars[..t]), Ok(Some(TrendState::Downtrend)));
    let cr = daily::detect_crr(&pyf::ohlcv_of(&bars), Some(true)).expect("judged");
    assert!(cr.is_crr, "{cr:?}");
    assert_eq!(cr.reclaim_ref, 87.0);
    let x = (t - 9..=t)
        .map(|i| to_f64(bars[i].low()))
        .fold(f64::INFINITY, f64::min);
    let hits = scan(&bars, &days, FLOOR);
    let e3: Vec<&SetupHit> = hits
        .iter()
        .filter(|h| h.setup == "E3_CRR_RECLAIM")
        .collect();
    assert_eq!(e3.len(), 2, "{hits:#?}");
    for (h, timing) in e3.iter().zip([Timing::CloseConfirm, Timing::AtClose]) {
        assert_eq!(
            (h.timing, h.entry, h.invalidation, h.fired, h.bucket),
            (timing, 89.0, x, true, Bucket::Ready)
        );
        assert_eq!((h.archetype, h.playbook), (Archetype::Reversal, "S09"));
    }

    // The near miss: the reclaim on light volume.
    let (bars, days) = capitulation_reclaim(1.2 * V);
    let cr = daily::detect_crr(&pyf::ohlcv_of(&bars), Some(true)).expect("judged");
    assert!(!cr.is_crr, "{cr:?}");
    let hits = scan(&bars, &days, FLOOR);
    assert!(
        hits.iter().all(|h| h.setup != "E3_CRR_RECLAIM"),
        "{hits:#?}"
    );
}

/// Over every prefix of the corpus E3 fires exactly when its definition holds.
#[test]
fn e3_matches_its_definition_on_the_corpus() {
    let mut fired = 0_usize;
    for (bars, days) in prefixes() {
        let got: Vec<(Timing, f64, f64)> = scan(bars, days, FLOOR)
            .iter()
            .filter(|h| h.setup == "E3_CRR_RECLAIM")
            .map(|h| (h.timing, h.entry, h.invalidation))
            .collect();
        assert_eq!(got, e3_by_definition(bars), "prefix of {} bars", bars.len());
        fired += got.len();
    }
    eprintln!("E3 fired {fired} times");
    assert!(fired >= 2, "the corpus never reaches E3");
}

// ── rule `.4`: every hit states its definition ───────────────────────────────

/// Over every prefix of the corpus every hit states its rule-`.4` definition
/// (`rule-4-definitions.md` §2–§3), re-read here off the public detectors and zones where they
/// exist: the chase caps, the formed A3 bases and their lines, the structure ending before the
/// judged bar, the base lows, the box's extreme rails, the zone setups' next support, the trend
/// template, the moving averages met before the touch, C5's single attempt, Turtle Soup's four
/// bars, the CRR trend on the bar before, E4's swing low and the Oops gap.
#[test]
fn definitions_hold_on_the_corpus() {
    let mut seen: BTreeMap<&str, usize> = BTreeMap::new();
    for (bars, days) in prefixes() {
        let hits = scan(bars, days, FLOOR);
        if hits.is_empty() {
            continue;
        }
        let o = pyf::ohlcv_of(bars);
        let t = o.len() - 1;
        let c = o[t].close;
        let max_h = |a: usize, b: usize| {
            o[a..=b]
                .iter()
                .map(|x| x.high)
                .fold(f64::NEG_INFINITY, f64::max)
        };
        let min_l =
            |a: usize, b: usize| o[a..=b].iter().map(|x| x.low).fold(f64::INFINITY, f64::min);
        let zones = build_zones(bars, None, None).expect("zones");
        let supports = zones.supports();
        let template = template_passes(bars);
        for h in &hits {
            let what = format!("{} {} at {} bars", h.setup, h.timing.code(), bars.len());
            *seen.entry(h.setup).or_default() += 1;
            assert!(
                h.hard_stop < h.invalidation && h.invalidation < h.entry,
                "{what}"
            );
            // The proximity bound is the package's cap (§2-4): a breakout line left beyond it is
            // gone; a confirming close is READY only inside it.
            let cap = f64::from(chase_cap_bp(h.setup).expect("every setup has a cap")) / 10_000.0;
            if matches!(h.timing, Timing::LineCross | Timing::OpenRange)
                || (h.timing == Timing::CloseConfirm && h.bucket == Bucket::Ready)
            {
                assert!(c <= h.entry * (1.0 + cap), "{what}");
            }
            // The base low (A1, A3 flat, A4): the nearest support under E with a pivot in the
            // window before the judged bar, else that window's lowest low.
            let window = match h.setup {
                "A1_52W_HIGH" => Some(t - 30),
                "A3_FLAT_BASE" => Some(t - 25),
                "A4_TIGHT_AFTER_MOVE" => Some(t - 10),
                _ => None,
            };
            if let Some(from) = window {
                let zone_low = supports
                    .iter()
                    .find(|z| {
                        to_f64(z.hi) < h.entry
                            && z.pivots.iter().any(|p| (from..t).contains(&p.idx))
                    })
                    .map(|z| to_f64(z.lo));
                assert_eq!(
                    h.invalidation,
                    zone_low.unwrap_or(min_l(from, t - 1)),
                    "{what}"
                );
            }
            match h.setup {
                "A2_BOX_BREAKOUT" | "D1_BOX_BOTTOM" => {
                    let r = rectangle_facts(bars, None).expect("facts").expect("a box");
                    assert_eq!(h.invalidation, to_f64(r.bottom_low), "{what}");
                    if h.setup == "A2_BOX_BREAKOUT" {
                        assert_eq!(h.entry, to_f64(r.top_high), "{what}");
                        assert!(
                            r.reasons.iter().all(|&why| why == "no_breakout"),
                            "{what}: {:?}",
                            r.reasons
                        );
                    } else {
                        assert_eq!(r.state.label(), "in_box", "{what}");
                    }
                }
                // Rule `.6`: the A3 bases are `bases_v2`'s on the structure before the judged bar.
                "A3_CUP_HANDLE" => {
                    let v = bases_v2::cup_with_handle(&o[..t]).expect("formed before t");
                    assert_eq!(
                        (h.entry, h.invalidation),
                        (v.pivot, v.invalidation),
                        "{what}"
                    );
                    assert!(template, "{what}: the trend template");
                }
                "A3_VCP" => {
                    let v = bases_v2::vcp(&o[..t]).expect("formed before t");
                    assert_eq!(
                        (h.entry, h.invalidation),
                        (v.pivot, v.invalidation),
                        "{what}"
                    );
                    assert!(template, "{what}: the trend template");
                }
                "A3_DOUBLE_BOTTOM" => {
                    let closes: Vec<f64> = o[..=t].iter().map(|b| b.close).collect();
                    let v = bases_v2::double_bottom(&o[..t], &closes).expect("formed before t");
                    assert_eq!(
                        (h.entry, h.invalidation),
                        (v.pivot, v.invalidation),
                        "{what}"
                    );
                }
                "A3_FLAT_BASE" => {
                    let v = bases_v2::flat_base(&o[..t]).expect("formed before t");
                    assert_eq!(
                        (h.entry, h.invalidation),
                        (v.pivot, v.invalidation),
                        "{what}"
                    );
                    assert!(template, "{what}: the trend template");
                }
                "A4_TIGHT_AFTER_MOVE" => {
                    assert_eq!(h.entry, max_h(t - 10, t - 1), "{what}");
                    let range = |a: usize, b: usize| max_h(a, b) - min_l(a, b);
                    assert!(range(t - 5, t - 1) < range(t - 10, t - 6), "{what}");
                    assert!(min_l(t - 5, t - 1) > min_l(t - 10, t - 6), "{what}");
                }
                "A5_HIGH_TIGHT_FLAG" => assert_eq!(h.entry, max_h(t - 42, t - 1), "{what}"),
                "B1_PIVOT_RETEST" => {
                    let fresh = |k: usize| {
                        o[k].close > max_h(k - 55, k - 1) && o[k - 1].close <= max_h(k - 56, k - 2)
                    };
                    let k = (t - 10..t).find(|&k| fresh(k)).expect("a fresh breakout");
                    assert_eq!(
                        (h.entry, h.invalidation),
                        (max_h(k - 55, k - 1), min_l(k - 20, k - 1)),
                        "{what}"
                    );
                }
                "B2_FLIP_RETEST" | "C4_SUPPORT_ZONE" | "D2_CONFLUENCE_ZONE" | D3 => {
                    let z = supports
                        .iter()
                        .find(|z| to_f64(z.hi) == h.entry)
                        .expect("the entry zone");
                    assert_eq!(
                        h.invalidation,
                        zone_x_by_definition(&zones, z, h.entry, h.atr),
                        "{what}"
                    );
                }
                "C5_H2_PULLBACK" => {
                    let top = max_h(t - 20, t - 1);
                    let p = (t - 20..t)
                        .rev()
                        .find(|&i| o[i].high == top)
                        .expect("the peak");
                    let up = |i: usize| o[i].high > o[i - 1].high;
                    let attempts = (p + 1..t)
                        .filter(|&i| up(i) && (i == p + 1 || !up(i - 1)))
                        .count();
                    assert_eq!((attempts, up(t)), (1, false), "{what}");
                    assert_eq!((h.entry, h.invalidation), (o[t].high, o[t].low), "{what}");
                }
                "C6_SURGE_PULLBACK" => {
                    let nearest = supports.first().expect("a support");
                    assert_eq!(h.entry, to_f64(nearest.hi), "{what}");
                    assert!(h.invalidation <= to_f64(nearest.lo), "{what}");
                }
                "E2_FAILED_BREAKDOWN" => {
                    let soup = [t - 1, t].into_iter().any(|k| {
                        let support = min_l(k - 20, k - 1);
                        let printed = (k - 20..k).rev().find(|&i| o[i].low == support);
                        o[k].low < support
                            && c > support
                            && printed.is_some_and(|at| k - at >= 4)
                            && h.entry == support
                    });
                    assert!(soup, "{what}");
                }
                "E3_CRR_RECLAIM" => {
                    assert_eq!(
                        trend_state(&bars[..t]),
                        Ok(Some(TrendState::Downtrend)),
                        "{what}"
                    );
                }
                "E4_RSI2_OVERSOLD" => {
                    // Rule `.7` (review A A1-3): a swing low of the whole series' zigzag that lies
                    // in the 60-bar window — the window alone would invent one at its edge.
                    let from = t.saturating_sub(60);
                    let swings = pyf::detect_swings(&o[..t], &SwingParams::default());
                    assert!(
                        swings.iter().any(|w| w.kind == Kind::Low
                            && w.idx >= from
                            && w.price == h.invalidation
                            && w.price < c),
                        "{what}"
                    );
                }
                "F3_GAPDOWN_RECLAIM" => {
                    assert!(o[t].open < o[t - 1].low && c >= o[t - 1].low, "{what}");
                }
                _ => {}
            }
            if matches!(
                h.setup,
                "C2_EMA10_PULLBACK" | "C2_EMA21_PULLBACK" | "C4_SUPPORT_ZONE" | "C5_H2_PULLBACK"
            ) {
                assert!(template, "{what}: the trend template");
            }
            if matches!(
                h.setup,
                "C2_EMA10_PULLBACK"
                    | "C2_EMA21_PULLBACK"
                    | "C3_SMA50_FIRST_TOUCH"
                    | "F2_POST_GAP_PULLBACK"
            ) {
                // Met before the touch (decision D-1 (A)): the low still over the line, the close
                // within 1 ATR of it.
                assert!(o[t].low > h.entry && c - h.entry <= h.atr, "{what}");
            }
        }
    }
    eprintln!("definitions checked: {seen:?}");
}

// ── rule `.4`: the boundaries ────────────────────────────────────────────────

/// The H2 signal bar after one attempt up — the first leg down from the peak, one bar over the
/// bar before (H1), the judged bar back under it: `E` = its high, `X` = its low.
const H2_SIGNAL: [(f64, f64, f64, f64); 2] = [
    (151.0, 154.0, 150.8, 153.5), // H1
    (153.5, 153.8, 151.6, 152.0), // the second leg's first bar: judged
];

/// C5 counts attempts as Brooks does (the review's boundaries): one attempt (H1) behind a
/// lower-high bar makes that bar the H2 signal bar; a second attempt (H2 already happened, an H3
/// setup) is no C5; a bar whose high only equals the bar before's ends an attempt — the next
/// higher high is a new one; consecutive higher highs are one attempt.
#[test]
fn c5_counts_attempts_up_like_brooks() {
    let c5 = |rest: &[(f64, f64, f64, f64)]| {
        let (bars, days) = h2_after(&h2_leg(rest));
        assert!(template_passes(&bars), "the fixture's trend holds");
        scan(&bars, &days, FLOOR)
            .into_iter()
            .filter(|h| h.setup == "C5_H2_PULLBACK")
            .map(|h| (h.entry, h.invalidation, h.fired, h.bucket))
            .collect::<Vec<_>>()
    };
    // One attempt: H2's signal bar.
    assert_eq!(c5(&H2_SIGNAL), vec![(153.8, 151.6, true, Bucket::Ready)]);
    // Two attempts: no C5.
    assert_eq!(
        c5(&[
            (151.0, 154.0, 150.8, 153.5), // H1
            (153.5, 153.2, 150.2, 150.5), // down
            (150.5, 153.9, 150.3, 153.0), // H2 happened
            (153.0, 153.5, 151.0, 151.5),
        ]),
        vec![]
    );
    // An equal high ends the attempt: the next higher high is a second one.
    assert_eq!(
        c5(&[
            (151.0, 154.0, 150.8, 153.5), // H1
            (153.5, 154.0, 151.0, 152.5), // equal high
            (152.5, 154.3, 152.0, 154.0), // a second attempt
            (154.0, 154.2, 152.2, 152.6),
        ]),
        vec![]
    );
    // Consecutive higher highs are one attempt.
    assert_eq!(
        c5(&[
            (151.0, 154.0, 150.8, 153.5), // H1
            (153.5, 154.6, 153.0, 154.2), // the same attempt
            (154.2, 154.4, 152.5, 153.0), // the signal bar
        ]),
        vec![(154.4, 152.5, true, Bucket::Ready)]
    );
    // An attempt still going (the judged bar over the bar before) is no signal bar yet.
    assert_eq!(c5(&[(151.0, 154.0, 150.8, 153.5)]), vec![]);
}

/// A6 is the turtles' S1: the breakout after a winning 20-day breakout is skipped, the one after a
/// losing breakout is taken; A7 (S2) never skips. Rule `.3` took both.
#[test]
fn a6_skips_the_breakout_after_a_winning_one() {
    let a6 = |bars: &[Bar], days: &[i32]| {
        scan(bars, days, FLOOR)
            .into_iter()
            .filter(|h| h.setup == "A6_DONCHIAN_20")
            .count()
    };
    let a6_rule_3 = |bars: &[Bar], days: &[i32]| {
        rule_3::scan(bars, days)
            .into_iter()
            .filter(|h| h.setup == "A6_DONCHIAN_20")
            .count()
    };
    let (won, won_days) = s1_won();
    assert_eq!(a6_rule_3(&won, &won_days), 1, "a fresh 20-day breakout");
    assert_eq!(a6(&won, &won_days), 0, "skipped after a winner");
    let (lost, lost_days) = s1_lost();
    assert_eq!(a6_rule_3(&lost, &lost_days), 1, "a fresh 20-day breakout");
    assert_eq!(a6(&lost, &lost_days), 1, "taken after a loser");
}

/// E2 is Turtle Soup: the 20-bar low broken must be at least four bars old.
#[test]
fn e2_needs_the_broken_low_four_bars_old() {
    let e2 = |printed_back: usize| {
        let (bars, days) = soup(printed_back);
        let now: Vec<(f64, f64)> = scan(&bars, &days, FLOOR)
            .into_iter()
            .filter(|h| h.setup == "E2_FAILED_BREAKDOWN")
            .map(|h| (h.entry, h.invalidation))
            .collect();
        let then = rule_3::scan(&bars, &days)
            .into_iter()
            .filter(|h| h.setup == "E2_FAILED_BREAKDOWN")
            .count();
        (now, then)
    };
    assert_eq!(e2(2), (vec![], 1), "two bars old: `.3`'s E2, not `.4`'s");
    assert_eq!(e2(5), (vec![(97.0, 96.5)], 1), "five bars old");
}

/// F3 is Larry Williams' Oops: the engine's gap-down reclaim whose open is under the prior low and
/// whose close is back at or over it; a gap under the prior close that stays over the prior low is
/// no F3. X = the day's low.
#[test]
fn f3_needs_an_open_under_the_prior_low() {
    let f3 = |bars: &[Bar], days: &[i32]| {
        scan(bars, days, FLOOR)
            .into_iter()
            .filter(|h| h.setup == "F3_GAPDOWN_RECLAIM")
            .map(|h| (h.entry, h.invalidation))
            .collect::<Vec<_>>()
    };
    let (oops, oops_days) = gap_down(93.0, 92.5, 95.5, 95.0);
    assert_eq!(
        daily::detect_gapdown_reclaim(&pyf::ohlcv_of(&oops)),
        Some(true)
    );
    assert_eq!(f3(&oops, &oops_days), vec![(95.0, 92.5)]);
    // Gap under the prior close (100), over the prior low (94): the engine's day, not an Oops.
    let (gap, gap_days) = gap_down(96.5, 96.0, 99.5, 99.0);
    assert_eq!(
        daily::detect_gapdown_reclaim(&pyf::ohlcv_of(&gap)),
        Some(true)
    );
    assert_eq!(f3(&gap, &gap_days), vec![]);
    assert_eq!(
        rule_3::scan(&gap, &gap_days)
            .into_iter()
            .filter(|h| h.setup == "F3_GAPDOWN_RECLAIM")
            .count(),
        1,
        "`.3` took it"
    );
}

/// C6 is judged only under a stated money floor (decision D-5): the corpus's first C6 is gone with
/// no floor and with a floor its surge day does not clear.
#[test]
fn c6_needs_a_stated_money_floor() {
    let (bars, days) = prefixes()
        .find(|(bars, days)| {
            scan(bars, days, FLOOR)
                .iter()
                .any(|h| h.setup == "C6_SURGE_PULLBACK")
        })
        .expect("the corpus reaches C6");
    let c6 = |floor: Option<f64>| {
        scan(bars, days, floor)
            .iter()
            .any(|h| h.setup == "C6_SURGE_PULLBACK")
    };
    assert!(c6(Some(0.0)));
    assert!(!c6(None), "no floor stated, no C6");
    assert!(!c6(Some(f64::MAX)), "a floor the surge does not clear");
}

/// The A3 bases emit only when formed (`rule-4-definitions.md` 2-2, audit (a)1; rule `.6`): the
/// formed cup, VCP and double bottom fire; their twins that are only near the pivot — a handle in
/// the cup's lower half, contractions without the volume dry-up, a W past 33 % deep — are none.
/// The cup's and the VCP's twins were `.3` hits; the reshaped W (rule `.6`) is no longer compared
/// with `.3`. The VCP's X is its last contraction's low, over `.3`'s base low (audit (a)3).
#[test]
fn a3_bases_emit_only_when_formed() {
    let now = |(bars, days): &(Vec<Bar>, Vec<i32>), setup: &str| -> Vec<SetupHit> {
        scan(bars, days, FLOOR)
            .into_iter()
            .filter(|h| h.setup == setup)
            .collect()
    };
    let then = |(bars, days): &(Vec<Bar>, Vec<i32>), setup: &str| -> Vec<rule_3::SetupHit> {
        rule_3::scan(bars, days)
            .into_iter()
            .filter(|h| h.setup == setup)
            .collect()
    };
    for (setup, formed, near) in [
        ("A3_CUP_HANDLE", cup(99.0, 97.0), cup(95.0, 86.0)),
        ("A3_VCP", vcp(true), vcp(false)),
        (
            "A3_DOUBLE_BOTTOM",
            double_bottom(&W_SHALLOW),
            double_bottom(&W_DEEP),
        ),
    ] {
        assert_eq!(now(&formed, setup).len(), 1, "{setup}: formed");
        assert_eq!(now(&near, setup).len(), 0, "{setup}: near only");
        if setup != "A3_DOUBLE_BOTTOM" {
            assert_eq!(
                then(&near, setup).len(),
                1,
                "{setup}: `.3` took the near one"
            );
        }
    }
    let (v, base) = (
        &now(&vcp(true), "A3_VCP")[0],
        &then(&vcp(true), "A3_VCP")[0],
    );
    assert_eq!(v.entry, base.entry, "the same pivot");
    assert!(
        v.invalidation > base.invalidation,
        "the last contraction's low {} over the base low {}",
        v.invalidation,
        base.invalidation
    );
}

/// The structure ends on the bar before the judged one (`rule-4-definitions.md` 2-1, audit (a)2):
/// on a breakout day the cup's pivot, the flag's high and the flat base's top are the base's, and
/// the hit fires there. `.3` read the breakout bar into its structure: the cup's pivot rose to the
/// breakout's own high (never fired), and the flag and the flat base were lost.
#[test]
fn a_breakout_day_keeps_its_base() {
    let fired = |hits: &[SetupHit], setup: &str| {
        hits.iter()
            .filter(|h| h.setup == setup)
            .map(|h| (h.timing, h.fired))
            .collect::<Vec<_>>()
    };
    let (bars, days) = cup(103.0, 97.0);
    let now = scan(&bars, &days, FLOOR);
    let cup_now = now
        .iter()
        .find(|h| h.setup == "A3_CUP_HANDLE")
        .expect("the cup on its breakout day");
    assert!(cup_now.fired, "{cup_now:?}");
    let cup_then = rule_3::scan(&bars, &days)
        .into_iter()
        .find(|h| h.setup == "A3_CUP_HANDLE")
        .expect("`.3`'s cup");
    assert!(
        !cup_then.fired && cup_then.entry > cup_now.entry,
        "{cup_then:?}"
    );

    let (bars, days) = high_tight_flag_breakout();
    let now = scan(&bars, &days, FLOOR);
    assert_eq!(
        fired(&now, "A5_HIGH_TIGHT_FLAG"),
        vec![(Timing::LineCross, true), (Timing::CloseConfirm, true)]
    );
    assert!(
        rule_3::scan(&bars, &days)
            .iter()
            .all(|h| h.setup != "A5_HIGH_TIGHT_FLAG")
    );

    // The flat base (rule `.6`'s fixture: a year of bars and a 30-bar base) fires on its breakout
    // day; `.3`'s lost flat base was the old 25-bar fixture's point and is not compared any more.
    let (bars, days) = flat_base_breakout();
    let now = scan(&bars, &days, FLOOR);
    assert_eq!(fired(&now, "A3_FLAT_BASE"), vec![(Timing::LineCross, true)]);
}

// ── the geometry and the prefix ──────────────────────────────────────────────

/// One geometry against its hit and the bars it was judged on (module doc of
/// `scan_with_geometry`).
fn check_geometry(g: &GeometryHit, bars: &[Bar]) {
    let (h, geo) = (&g.hit, &g.geometry);
    let t = bars.len() - 1;
    let what = format!("{} {}", h.setup, h.timing.code());
    assert_eq!(geo.as_of, t, "{what}");
    for (role, level) in [
        (LineRole::Entry, h.entry),
        (LineRole::Invalidation, h.invalidation),
        (LineRole::HardStop, h.hard_stop),
    ] {
        let lines: Vec<_> = geo.lines.iter().filter(|l| l.role == role).collect();
        assert_eq!(lines.len(), 1, "{what}: one {} line", role.code());
        let l = lines[0];
        assert_eq!(
            (l.from.level, l.to.level, l.to.at, l.extend),
            (level, level, t, true),
            "{what}: {} line",
            role.code()
        );
    }
    let mut starts = Vec::new();
    for l in &geo.lines {
        assert!(l.from.at <= l.to.at && l.to.at <= t, "{what}: {l:?}");
        assert!(
            l.from.level.is_finite() && l.to.level.is_finite(),
            "{what}: {l:?}"
        );
        starts.push(l.from.at);
    }
    for b in &geo.boxes {
        assert!(b.from_at <= b.to_at && b.to_at <= t, "{what}: {b:?}");
        assert!(
            b.lo.is_finite() && b.hi.is_finite() && b.lo <= b.hi,
            "{what}: {b:?}"
        );
        starts.push(b.from_at);
    }
    for p in &geo.pivots {
        assert!(p.at <= t, "{what}: {p:?}");
        let bar = &bars[p.at];
        let printed = [bar.open(), bar.high(), bar.low(), bar.close()].map(to_f64);
        assert!(
            printed.contains(&p.price),
            "{what}: {} at {} is no price of that bar {printed:?}",
            p.label.code(),
            p.at
        );
        starts.push(p.at);
    }
    assert_eq!(Some(geo.start), starts.iter().copied().min(), "{what}");
    match h.setup {
        "A9_CONVERGING_LINES" => {
            let line = |role: LineRole| {
                geo.lines
                    .iter()
                    .find(|l| l.role == role)
                    .copied()
                    .expect("a line")
            };
            let (upper, lower) = (line(LineRole::Upper), line(LineRole::Lower));
            assert_eq!((lower.to.at, lower.to.level), (t, h.invalidation), "{what}");
            // E is the upper line one bar on.
            assert_eq!(upper.to.at, t, "{what}");
            let slope = (upper.to.level - upper.from.level) / (upper.to.at - upper.from.at) as f64;
            assert!(
                (upper.to.level + slope - h.entry).abs() <= 1e-9 * h.entry.abs().max(1.0),
                "{what}: {upper:?} vs E {}",
                h.entry
            );
        }
        "B2_FLIP_RETEST" | "C4_SUPPORT_ZONE" | "D2_CONFLUENCE_ZONE" | D3 => {
            let zone: Vec<_> = geo
                .boxes
                .iter()
                .filter(|b| b.role == BoxRole::Zone)
                .collect();
            assert_eq!(zone.len(), 1, "{what}");
            // The entry zone's box; X is its bottom or the next support's under it.
            assert_eq!(zone[0].hi, h.entry, "{what}");
            assert!(h.invalidation <= zone[0].lo, "{what}");
        }
        _ => {}
    }
}

/// Every geometry anchor is a bar of the input at or before the judged one, every pivot price was
/// printed on its bar, the E / X / H lines are exactly the hit's levels — and the hits are
/// `scan`'s, in its order.
#[test]
fn geometry_anchors_lie_on_input_bars() {
    let mut checked: BTreeMap<&str, usize> = BTreeMap::new();
    for (bars, days) in prefixes() {
        let with = scan_with_geometry(bars, days, FLOOR);
        let hits: Vec<&SetupHit> = with.iter().map(|g| &g.hit).collect();
        assert_eq!(hits, scan(bars, days, FLOOR).iter().collect::<Vec<_>>());
        for g in &with {
            check_geometry(g, bars);
            *checked.entry(g.hit.setup).or_default() += 1;
        }
    }
    eprintln!("geometry checked: {checked:?}");
    // Every setup of `.3`'s pairs has its geometry checked somewhere in the corpus; rule `.8`'s five
    // may appear too (their own fixtures are the module's unit tests — F4 needs `ScanContext`).
    let codes: std::collections::BTreeSet<&str> = SETUP_TIMINGS[..rule_3::SETUP_TIMINGS.len()]
        .iter()
        .map(|(s, _)| *s)
        .collect();
    let all: std::collections::BTreeSet<&str> = SETUP_TIMINGS.iter().map(|(s, _)| *s).collect();
    let seen: std::collections::BTreeSet<&str> = checked.keys().copied().collect();
    assert!(codes.is_subset(&seen), "{:?}", codes.difference(&seen));
    assert!(seen.is_subset(&all));
    assert!(!seen.contains("F4_ADVERSE_ABSORB_RECLAIM"));
}

/// Prefix determinism: a verdict — hits and geometry — on bar `k` is a function of `bars[..=k]`
/// alone. The prefix judged on its own (a fresh copy) and judged as the head of the full series
/// agree, and no anchor points past `k`.
#[test]
fn appending_bars_never_changes_a_past_verdict() {
    for (bars, days) in CORPUS.iter() {
        for k in (59..bars.len()).step_by(7) {
            let (head, head_days) = (bars[..=k].to_vec(), days[..=k].to_vec());
            let alone = scan_with_geometry(&head, &head_days, FLOOR);
            assert_eq!(
                alone,
                scan_with_geometry(&bars[..=k], &days[..=k], FLOOR),
                "k = {k}"
            );
            for g in &alone {
                assert_eq!(g.geometry.as_of, k);
                assert!(g.geometry.lines.iter().all(|l| l.to.at <= k));
                assert!(g.geometry.boxes.iter().all(|b| b.to_at <= k));
                assert!(g.geometry.pivots.iter().all(|p| p.at <= k));
            }
        }
    }
}

// ── the frozen rule `.3` judge ──────────────────────────────────────────────

/// `rust/stock-data/src/screen/setups.rs` at commit 8955fa8a (rule `scan-setups.2026-10-11.3`),
/// verbatim but for `crate::` → `stock_data::` and its own test module dropped: the oracle
/// `zone_pairs_keep_rule_three_s_gates_and_entries` holds rule `.4`'s zone setups to. Frozen —
/// never edit it to make a test pass; a deliberate change of an old pair is a new rule and a new
/// oracle.
#[rustfmt::skip]
#[allow(unused, clippy::all)]
mod rule_3 {
    //! Scan setups — the [R]-lane expansion of the discovery screens
    //! (`docs/research/2026-10-04-scan-setups/README.md`) and, from rule `.3`, the setup catalog
    //! the runner and the desk read (`plan/impl/STR-31-setups.md`): base archetypes × the setups
    //! that establish them × a per-setup entry timing.
    //!
    //! [`scan`] judges the **last** bar of its input (nothing after it is read) and
    //! returns every setup that holds there, each with its entry line `E`, its
    //! invalidation line `X` (the structural level that says the scenario is wrong —
    //! a setup without one is not emitted, STRATEGY §4-1), the hard stop
    //! `H = X − 0.5 ATR` and whether the setup is ready for the next session
    //! ([`Bucket::Ready`]) or only watched ([`Bucket::Watch`]). [`track`] then walks
    //! the bars after the judged one under the setup's timing rule (fill, then the
    //! first of hard stop / +2R target / confirmed close under `X` / horizon).
    //! [`scan_with_geometry`] returns the same hits, in the same order, each with the
    //! chart geometry it was judged on ([`SetupGeometry`]: lines, boxes and pivots
    //! anchored on the input bars) for the desk's `overlays.setups` (STR-31 §6).
    //!
    //! Readers: the lake producer `stock-analysis setup-facts` (`scan_setup`,
    //! `plan/impl/IMP-50-DATA.md` §19), the runner's `STRUCTURE.SETUPS` fact
    //! (STR-31 §1) and the desk. [`track`] is the research measurement rule; the
    //! entry rules the runner applies to a ready candidate are
    //! [`stock_data::structure::setup_entry`]'s (STR-31 §4).
    //!
    //! Rule `.3` over `.2` (2026-10-11): `D3_DOWNTREND_SUPPORT_LADDER` is added
    //! (STR-31 §0), `C5_H2_PULLBACK` is no longer observe-only, the geometry is
    //! new, and the two setups `.2` could never fire now fire (no row in either
    //! market's measurement): D2 counts its zone's source families with the support
    //! key levels attached (the zones every other zone setup reads carry none), and
    //! E3 (both timings) hands the CRR engine the trend reading its contract names.
    //! The other 29 pairs of `.2` judge byte-identically (golden
    //! `old_pairs_identical_to_rule_2`), so `.2` candidate files stay valid.
    //!
    //! Parameters are the originators' or public implementations' defaults (the
    //! design's §2 table); none is tuned here. Prices are the bars' tick values as
    //! `f64` (statistics, never sent as prices).

    use stock_data::bar::{Bar, to_f64};
    use stock_data::indicators::wilder_atr;
    use stock_data::regime::adx;
    use stock_data::screen::patterns::{bases, daily, reversals};
    use stock_data::screen::pyf::{self, Kind, Ohlcv, SwingParams};
    use stock_data::screen::trend_state::{TrendState, trend_state};
    use stock_data::structure::breakout::{
        Detection, Momentum52wParams, RECTANGLE_BASE_WINDOW, RectangleState, momentum_52w,
        momentum_52w_facts, rectangle, rectangle_facts,
    };
    use stock_data::structure::key_levels::{KeyLevelInputs, build_key_levels};
    use stock_data::structure::level_map::KeyLevels;
    use stock_data::structure::swings::SwingKind;
    use stock_data::structure::zones::{Zone, ZoneState, build_zones};

    /// The rule version of this module (bump on any change of a definition).
    pub const SETUP_RULE: &str = "scan-setups.2026-10-11.3";
    /// Distance (in ATR) under which a line is reachable next session.
    pub const READY_ATR: f64 = 0.5;
    /// Chase cap above a breakout entry line (O'Neil buy range).
    pub const CHASE_CAP: f64 = 0.05;
    /// Confirmation buffer of a close under `X`.
    pub const X_BUFFER: f64 = 0.005;
    /// Hard-stop cushion under `X`, in ATR.
    pub const H_ATR: f64 = 0.5;
    /// Target in R from the fill.
    pub const TARGET_R: f64 = 2.0;

    /// Base archetype (the owner's framing).
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
    pub enum Archetype {
        Breakout,
        Retest,
        Pullback,
        Support,
        Reversal,
        Event,
    }

    impl Archetype {
        pub const fn code(self) -> &'static str {
            match self {
                Archetype::Breakout => "BREAKOUT",
                Archetype::Retest => "RETEST",
                Archetype::Pullback => "PULLBACK",
                Archetype::Support => "SUPPORT",
                Archetype::Reversal => "REVERSAL",
                Archetype::Event => "EVENT",
            }
        }
    }

    /// Entry timing family (design §3).
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
    pub enum Timing {
        /// Opening range: buy-stop at the event day's high from the next session.
        OpenRange,
        /// Intraday buy-stop at `E`, chase cap `E × (1 + CHASE_CAP)`.
        LineCross,
        /// Close confirmation: fill at the first close at or above `E`.
        CloseConfirm,
        /// Resting limit at `E`.
        LimitAtLine,
        /// Buy-stop above the signal bar's high.
        SignalBar,
        /// Fill at the judged bar's close.
        AtClose,
    }

    impl Timing {
        pub const fn code(self) -> &'static str {
            match self {
                Timing::OpenRange => "T1_OPEN_RANGE",
                Timing::LineCross => "T2_LINE_CROSS",
                Timing::CloseConfirm => "T3_CLOSE_CONFIRM",
                Timing::LimitAtLine => "T4_LIMIT_AT_LINE",
                Timing::SignalBar => "T5_SIGNAL_BAR",
                Timing::AtClose => "T6_AT_CLOSE",
            }
        }

        /// `T1`…`T6`: the code's number part.
        pub const fn short(self) -> &'static str {
            match self {
                Timing::OpenRange => "T1",
                Timing::LineCross => "T2",
                Timing::CloseConfirm => "T3",
                Timing::LimitAtLine => "T4",
                Timing::SignalBar => "T5",
                Timing::AtClose => "T6",
            }
        }
    }

    /// Ready for the next session, or watched until invalidation.
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
    pub enum Bucket {
        Ready,
        Watch,
    }

    impl Bucket {
        pub const fn code(self) -> &'static str {
            match self {
                Bucket::Ready => "READY",
                Bucket::Watch => "WATCH",
            }
        }
    }

    /// One setup holding on the judged bar.
    #[derive(Clone, Debug, PartialEq)]
    pub struct SetupHit {
        /// Setup code (design §2, e.g. `A1_52W_HIGH`).
        pub setup: &'static str,
        pub archetype: Archetype,
        /// The STRATEGY §3-2b playbook it feeds.
        pub playbook: &'static str,
        pub timing: Timing,
        /// Entry line.
        pub entry: f64,
        /// Invalidation line.
        pub invalidation: f64,
        /// Hard stop `X − H_ATR × ATR`.
        pub hard_stop: f64,
        /// ATR(14) at the judged bar.
        pub atr: f64,
        /// Close of the judged bar.
        pub close: f64,
        /// The setup's signal completed on the judged bar (vs. still forming).
        pub fired: bool,
        pub bucket: Bucket,
    }

    /// Setups published with weight 0 (owner 2026-10-06, scan-measurement decision ②): their facts are
    /// observed and accumulated, never a discovery candidate. Empty from rule `.3`: `C5_H2_PULLBACK`
    /// left it on 2026-10-11 (정민님 "all", `plan/impl/STR-31-setups.md` §0).
    pub const OBSERVE_ONLY: [&str; 0] = [];

    /// Every `(setup, timing)` pair [`scan`] can emit, in its order — the vocabulary a reader of the
    /// published facts (`plan/impl/IMP-50-DATA.md` §19) names them by. A new hit site adds its pair
    /// here (`tests::every_emitted_pair_is_listed` checks the source); a new pair is appended, so the
    /// index of every earlier pair stays what its readers hold (rule `.3` appended D3 as the 33rd).
    pub const SETUP_TIMINGS: [(&str, Timing); 33] = [
        ("A1_52W_HIGH", Timing::LineCross),
        ("A2_BOX_BREAKOUT", Timing::LineCross),
        ("D1_BOX_BOTTOM", Timing::LimitAtLine),
        ("A3_CUP_HANDLE", Timing::LineCross),
        ("A3_VCP", Timing::LineCross),
        ("A3_DOUBLE_BOTTOM", Timing::LineCross),
        ("A3_FLAT_BASE", Timing::LineCross),
        ("A4_TIGHT_AFTER_MOVE", Timing::LineCross),
        ("A5_HIGH_TIGHT_FLAG", Timing::LineCross),
        ("A5_HIGH_TIGHT_FLAG", Timing::CloseConfirm),
        ("A6_DONCHIAN_20", Timing::LineCross),
        ("A7_DONCHIAN_55", Timing::LineCross),
        ("A8_STAGE2_WEEKLY", Timing::CloseConfirm),
        ("A9_CONVERGING_LINES", Timing::LineCross),
        ("B1_PIVOT_RETEST", Timing::LimitAtLine),
        ("B2_FLIP_RETEST", Timing::LimitAtLine),
        ("D2_CONFLUENCE_ZONE", Timing::LimitAtLine),
        ("C4_SUPPORT_ZONE", Timing::LimitAtLine),
        ("C1_HOLY_GRAIL", Timing::SignalBar),
        ("C2_EMA10_PULLBACK", Timing::LimitAtLine),
        ("C2_EMA21_PULLBACK", Timing::LimitAtLine),
        ("C3_SMA50_FIRST_TOUCH", Timing::LimitAtLine),
        ("C5_H2_PULLBACK", Timing::SignalBar),
        ("C6_SURGE_PULLBACK", Timing::LimitAtLine),
        ("E1_SPRING", Timing::CloseConfirm),
        ("E2_FAILED_BREAKDOWN", Timing::CloseConfirm),
        ("E3_CRR_RECLAIM", Timing::CloseConfirm),
        ("E3_CRR_RECLAIM", Timing::AtClose),
        ("E4_RSI2_OVERSOLD", Timing::AtClose),
        ("F1_EPISODIC_PIVOT", Timing::OpenRange),
        ("F2_POST_GAP_PULLBACK", Timing::LimitAtLine),
        ("F3_GAPDOWN_RECLAIM", Timing::AtClose),
        ("D3_DOWNTREND_SUPPORT_LADDER", Timing::LimitAtLine),
    ];

    /// The published facts' id of one `(setup, timing)`: the lower-cased setup + `_t1`…`_t6`
    /// (`a5_high_tight_flag_t2`) — the `<ID>` of `scan_setup__<ID>__<field>`.
    pub fn fact_id(setup: &str, timing: Timing) -> String {
        format!(
            "{}_{}",
            setup.to_ascii_lowercase(),
            timing.short().to_ascii_lowercase()
        )
    }

    /// The timing's entry-line proximity on the judged close (`READY_ATR`; owner decision ①), without
    /// the `fired` short-cut of [`Bucket::Ready`].
    pub fn within_reach(timing: Timing, entry: f64, invalidation: f64, close: f64, atr: f64) -> bool {
        match timing {
            Timing::LineCross | Timing::SignalBar | Timing::OpenRange => {
                (entry - close) <= READY_ATR * atr && close <= entry * (1.0 + CHASE_CAP)
            }
            Timing::LimitAtLine => close >= entry - 0.25 * atr && (close - entry) <= READY_ATR * atr,
            Timing::CloseConfirm => (entry - close) <= READY_ATR * atr && close >= invalidation,
            Timing::AtClose => true,
        }
    }

    impl SetupHit {
        /// `(E − close) / ATR`; positive = the close sits under the entry line.
        pub fn entry_dist_atr(&self) -> f64 {
            (self.entry - self.close) / self.atr
        }

        /// The entry line is within the timing's reach (decision ①).
        pub fn proximity_ok(&self) -> bool {
            within_reach(
                self.timing,
                self.entry,
                self.invalidation,
                self.close,
                self.atr,
            )
        }

        /// `max(0, 1 − |entry_dist_atr| / READY_ATR)`: 1 on the line, 0 at `READY_ATR` away. A
        /// display/ordering fact, not a trading weight.
        pub fn proximity_score(&self) -> f64 {
            (1.0 - self.entry_dist_atr().abs() / READY_ATR).max(0.0)
        }

        /// Published with weight 0 (decision ②).
        pub fn observe_only(&self) -> bool {
            OBSERVE_ONLY.contains(&self.setup)
        }
    }

    // ── chart geometry (rule `.3`, STR-31 §6) ───────────────────────────────────

    /// What a [`GeometryLine`] marks.
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
    pub enum LineRole {
        /// The upper line of a two-line pattern (A9).
        Upper,
        /// The lower line of a two-line pattern (A9).
        Lower,
        /// The entry line `E`.
        Entry,
        /// The invalidation line `X`.
        Invalidation,
        /// The hard stop `H`.
        HardStop,
        /// A moving average the setup is judged on: two of its values.
        Ma,
    }

    impl LineRole {
        pub const ALL: [LineRole; 6] = [
            LineRole::Upper,
            LineRole::Lower,
            LineRole::Entry,
            LineRole::Invalidation,
            LineRole::HardStop,
            LineRole::Ma,
        ];

        pub const fn code(self) -> &'static str {
            match self {
                LineRole::Upper => "UPPER",
                LineRole::Lower => "LOWER",
                LineRole::Entry => "ENTRY",
                LineRole::Invalidation => "INVALIDATION",
                LineRole::HardStop => "HARD_STOP",
                LineRole::Ma => "MA",
            }
        }
    }

    /// What a [`GeometryBox`] marks.
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
    pub enum BoxRole {
        /// A base the setup breaks out of (A1, A3 VCP / flat, A4, A8).
        Base,
        /// A rectangle (A2, D1).
        Box,
        /// A flag after its pole (A5).
        Flag,
        /// A support zone (B2, C4, D2, D3).
        Zone,
        /// A price channel (A6, A7).
        Range,
        /// A gap between two bars (F1, F2, F3).
        Gap,
    }

    impl BoxRole {
        pub const ALL: [BoxRole; 6] = [
            BoxRole::Base,
            BoxRole::Box,
            BoxRole::Flag,
            BoxRole::Zone,
            BoxRole::Range,
            BoxRole::Gap,
        ];

        pub const fn code(self) -> &'static str {
            match self {
                BoxRole::Base => "BASE",
                BoxRole::Box => "BOX",
                BoxRole::Flag => "FLAG",
                BoxRole::Zone => "ZONE",
                BoxRole::Range => "RANGE",
                BoxRole::Gap => "GAP",
            }
        }
    }

    /// What a [`GeometryPivot`] marks.
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
    pub enum PivotLabel {
        /// A1: the 52-week high.
        High52w,
        /// A breakout pivot (the buy point's high): A3 cup / VCP / flat, A4, B1.
        Pivot,
        /// The low of the base `X` sits on: A1, A3 VCP / flat, A4, B1.
        BaseLow,
        /// A8: the weekly base's high.
        BaseHigh,
        /// A3 cup: the handle's low.
        HandleLow,
        /// A3 cup: the cup's low.
        CupLow,
        /// A3 double bottom: the neckline high.
        Neckline,
        /// A support low: A3 double bottom, E1, E2.
        Support,
        /// A3 flat, A4: the low before the ≥ 30 % rise.
        PriorLow,
        /// A5: the pole's low.
        PoleLow,
        /// A5: the flag's high.
        FlagHigh,
        /// A5: the flag's low.
        FlagLow,
        /// A6, A7: the channel high.
        ChannelHigh,
        /// A6, A7: the low `X` sits on.
        ChannelLow,
        /// A confirmed swing high: A9, a zone member, C5.
        SwingHigh,
        /// A confirmed swing low: A9, a zone member, C2, C3.
        SwingLow,
        /// B1: the breakout close.
        Breakout,
        /// C1, C5: the signal bar's high.
        Signal,
        /// C6: the surge day's low.
        SurgeDay,
        /// E1: the spring low.
        SpringLow,
        /// E2: the low of the breakdown.
        Breakdown,
        /// E3: the reclaimed swing low.
        ReclaimRef,
        /// F1, F2: the gap day's low.
        GapDay,
        /// The low of a short window `X` sits on: C5, E3, E4, F3.
        RecentLow,
    }

    impl PivotLabel {
        pub const ALL: [PivotLabel; 24] = [
            PivotLabel::High52w,
            PivotLabel::Pivot,
            PivotLabel::BaseLow,
            PivotLabel::BaseHigh,
            PivotLabel::HandleLow,
            PivotLabel::CupLow,
            PivotLabel::Neckline,
            PivotLabel::Support,
            PivotLabel::PriorLow,
            PivotLabel::PoleLow,
            PivotLabel::FlagHigh,
            PivotLabel::FlagLow,
            PivotLabel::ChannelHigh,
            PivotLabel::ChannelLow,
            PivotLabel::SwingHigh,
            PivotLabel::SwingLow,
            PivotLabel::Breakout,
            PivotLabel::Signal,
            PivotLabel::SurgeDay,
            PivotLabel::SpringLow,
            PivotLabel::Breakdown,
            PivotLabel::ReclaimRef,
            PivotLabel::GapDay,
            PivotLabel::RecentLow,
        ];

        pub const fn code(self) -> &'static str {
            match self {
                PivotLabel::High52w => "HIGH_52W",
                PivotLabel::Pivot => "PIVOT",
                PivotLabel::BaseLow => "BASE_LOW",
                PivotLabel::BaseHigh => "BASE_HIGH",
                PivotLabel::HandleLow => "HANDLE_LOW",
                PivotLabel::CupLow => "CUP_LOW",
                PivotLabel::Neckline => "NECKLINE",
                PivotLabel::Support => "SUPPORT",
                PivotLabel::PriorLow => "PRIOR_LOW",
                PivotLabel::PoleLow => "POLE_LOW",
                PivotLabel::FlagHigh => "FLAG_HIGH",
                PivotLabel::FlagLow => "FLAG_LOW",
                PivotLabel::ChannelHigh => "CHANNEL_HIGH",
                PivotLabel::ChannelLow => "CHANNEL_LOW",
                PivotLabel::SwingHigh => "SWING_HIGH",
                PivotLabel::SwingLow => "SWING_LOW",
                PivotLabel::Breakout => "BREAKOUT",
                PivotLabel::Signal => "SIGNAL",
                PivotLabel::SurgeDay => "SURGE_DAY",
                PivotLabel::SpringLow => "SPRING_LOW",
                PivotLabel::Breakdown => "BREAKDOWN",
                PivotLabel::ReclaimRef => "RECLAIM_REF",
                PivotLabel::GapDay => "GAP_DAY",
                PivotLabel::RecentLow => "RECENT_LOW",
            }
        }
    }

    /// A point of a line: an input bar and a level on it (price units, a statistic).
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct Anchor {
        /// Index into the bars the geometry was judged on.
        pub at: usize,
        pub level: f64,
    }

    /// A straight line between two anchors (`from.at <= to.at`); `extend` = drawn on to the right of
    /// `to`.
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct GeometryLine {
        pub role: LineRole,
        pub from: Anchor,
        pub to: Anchor,
        pub extend: bool,
    }

    /// A price band `[lo, hi]` over the bars `from_at..=to_at`.
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct GeometryBox {
        pub role: BoxRole,
        pub from_at: usize,
        pub to_at: usize,
        pub lo: f64,
        pub hi: f64,
    }

    /// A marked bar and the price on it the setup reads (one of that bar's own prices).
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct GeometryPivot {
        pub at: usize,
        pub price: f64,
        pub label: PivotLabel,
    }

    /// The geometry one hit was judged on ([`scan_with_geometry`]). Every bar index is at most
    /// [`SetupGeometry::as_of`]; the ENTRY, INVALIDATION and HARD_STOP lines are horizontal at the
    /// hit's `E`, `X` and `H`, end on the judged bar and extend to the right.
    #[derive(Clone, Debug, PartialEq)]
    pub struct SetupGeometry {
        /// The earliest bar any line, box or pivot refers to.
        pub start: usize,
        /// The judged bar (the input's last).
        pub as_of: usize,
        pub lines: Vec<GeometryLine>,
        pub boxes: Vec<GeometryBox>,
        pub pivots: Vec<GeometryPivot>,
    }

    /// One [`scan_with_geometry`] result: a [`scan`] hit and its geometry.
    #[derive(Clone, Debug, PartialEq)]
    pub struct GeometryHit {
        pub hit: SetupHit,
        pub geometry: SetupGeometry,
    }

    // ── series helpers (f64 statistics over one instrument) ─────────────────────

    struct S<'a> {
        b: &'a [Ohlcv],
    }

    impl S<'_> {
        fn n(&self) -> usize {
            self.b.len()
        }
        fn c(&self, i: usize) -> f64 {
            self.b[i].close
        }
        fn h(&self, i: usize) -> f64 {
            self.b[i].high
        }
        fn l(&self, i: usize) -> f64 {
            self.b[i].low
        }
        fn o(&self, i: usize) -> f64 {
            self.b[i].open
        }
        fn v(&self, i: usize) -> f64 {
            self.b[i].volume
        }
        /// Simple mean of `f` over `[end + 1 − w, end]`.
        fn sma(&self, end: usize, w: usize, f: fn(&Ohlcv) -> f64) -> Option<f64> {
            (w > 0 && end + 1 >= w)
                .then(|| self.b[end + 1 - w..=end].iter().map(f).sum::<f64>() / w as f64)
        }
        fn sma_c(&self, end: usize, w: usize) -> Option<f64> {
            self.sma(end, w, |b| b.close)
        }
        /// EMA of the close at `end`, seeded with the first window's mean.
        fn ema_c(&self, end: usize, w: usize) -> Option<f64> {
            if w == 0 || end + 1 < w {
                return None;
            }
            let alpha = 2.0 / (w as f64 + 1.0);
            let mut e = self.b[..w].iter().map(|b| b.close).sum::<f64>() / w as f64;
            for i in w..=end {
                e += alpha * (self.c(i) - e);
            }
            Some(e)
        }
        /// Wilder ATR(14) at `end`.
        fn atr(&self, end: usize) -> Option<f64> {
            const P: usize = 14;
            if end < P {
                return None;
            }
            let tr = |i: usize| {
                let pc = self.c(i - 1);
                (self.h(i) - self.l(i))
                    .max((self.h(i) - pc).abs())
                    .max((self.l(i) - pc).abs())
            };
            let mut a = (1..=P).map(tr).sum::<f64>() / P as f64;
            for i in P + 1..=end {
                a = (a * (P as f64 - 1.0) + tr(i)) / P as f64;
            }
            (a.is_finite() && a > 0.0).then_some(a)
        }
        /// Wilder RSI(p) of the close at `end`.
        fn rsi(&self, end: usize, p: usize) -> Option<f64> {
            if end < p {
                return None;
            }
            let d = |i: usize| self.c(i) - self.c(i - 1);
            let (mut g, mut l) = (0.0, 0.0);
            for i in 1..=p {
                let x = d(i);
                if x > 0.0 { g += x } else { l -= x }
            }
            g /= p as f64;
            l /= p as f64;
            for i in p + 1..=end {
                let x = d(i);
                g = (g * (p as f64 - 1.0) + x.max(0.0)) / p as f64;
                l = (l * (p as f64 - 1.0) + (-x).max(0.0)) / p as f64;
            }
            if l == 0.0 {
                return Some(100.0);
            }
            Some(100.0 - 100.0 / (1.0 + g / l))
        }
        fn max_h(&self, from: usize, to: usize) -> f64 {
            self.b[from..=to]
                .iter()
                .map(|b| b.high)
                .fold(f64::NEG_INFINITY, f64::max)
        }
        fn min_l(&self, from: usize, to: usize) -> f64 {
            self.b[from..=to]
                .iter()
                .map(|b| b.low)
                .fold(f64::INFINITY, f64::min)
        }
        /// The last bar in `[from, to]` whose high is exactly `level`: a detector's level found on
        /// the bar that printed it (geometry only).
        fn last_high_at(&self, from: usize, to: usize, level: f64) -> Option<usize> {
            (from..=to).rev().find(|&i| self.h(i) == level)
        }
        /// The last bar in `[from, to]` whose low is exactly `level` (geometry only).
        fn last_low_at(&self, from: usize, to: usize, level: f64) -> Option<usize> {
            (from..=to).rev().find(|&i| self.l(i) == level)
        }
    }

    /// Trend template core (Minervini, RS omitted — it needs the cross-section).
    fn trend_ok(s: &S, t: usize) -> bool {
        let (Some(m50), Some(m150), Some(m200)) = (s.sma_c(t, 50), s.sma_c(t, 150), s.sma_c(t, 200))
        else {
            return false;
        };
        let Some(m200_prev) = (t >= 21).then(|| s.sma_c(t - 21, 200)).flatten() else {
            return false;
        };
        let c = s.c(t);
        let hi = s.max_h(t.saturating_sub(251), t);
        c > m150 && c > m200 && m150 > m200 && m200 > m200_prev && c > m50 && c >= 0.75 * hi
    }

    /// Lighter uptrend for pullback setups: SMA50 over SMA200 and the close over SMA200.
    fn uptrend(s: &S, t: usize) -> bool {
        match (s.sma_c(t, 50), s.sma_c(t, 200)) {
            (Some(m50), Some(m200)) => m50 > m200 && s.c(t) > m200,
            _ => false,
        }
    }

    /// The mirror of [`uptrend`] (D3, STR-31 §0): SMA50 under SMA200 and the close under SMA200.
    fn downtrend(s: &S, t: usize) -> bool {
        match (s.sma_c(t, 50), s.sma_c(t, 200)) {
            (Some(m50), Some(m200)) => m50 < m200 && s.c(t) < m200,
            _ => false,
        }
    }

    /// The latest confirmed swing low strictly under `below` within the last `look` bars: its bar
    /// and its price.
    fn swing_low_under(s: &S, t: usize, below: f64, look: usize) -> Option<(usize, f64)> {
        let from = t.saturating_sub(look);
        let sw = pyf::detect_swings(&s.b[from..t], &SwingParams::default());
        sw.iter()
            .rev()
            .filter(|w| w.kind == Kind::Low && w.price < below)
            .map(|w| (w.idx + from, w.price))
            .next()
    }

    struct Ctx {
        t: usize,
        c: f64,
        atr: f64,
    }

    impl Ctx {
        /// A hit, or `None` when the levels break `H < X < E` or are not finite.
        #[allow(clippy::too_many_arguments)]
        fn hit(
            &self,
            setup: &'static str,
            archetype: Archetype,
            playbook: &'static str,
            timing: Timing,
            entry: f64,
            invalidation: f64,
            fired: bool,
        ) -> Option<SetupHit> {
            let hard_stop = invalidation - H_ATR * self.atr;
            if !(entry.is_finite()
                && invalidation.is_finite()
                && hard_stop > 0.0
                && invalidation < entry)
            {
                return None;
            }
            // Already invalidated on the judged bar: not a candidate.
            if self.c < invalidation * (1.0 - X_BUFFER) {
                return None;
            }
            let ready = fired || within_reach(timing, entry, invalidation, self.c, self.atr);
            // A breakout line already left behind beyond the chase cap is no longer this setup's entry.
            if matches!(timing, Timing::LineCross | Timing::OpenRange)
                && self.c > entry * (1.0 + CHASE_CAP)
            {
                return None;
            }
            Some(SetupHit {
                setup,
                archetype,
                playbook,
                timing,
                entry,
                invalidation,
                hard_stop,
                atr: self.atr,
                close: self.c,
                fired,
                bucket: if ready { Bucket::Ready } else { Bucket::Watch },
            })
        }
    }

    // ── where the judge puts its hits ───────────────────────────────────────────

    /// The hits alone ([`scan`]) or each with its geometry ([`scan_with_geometry`]); the geometry
    /// closure runs only for the latter, so [`scan`] pays nothing for it.
    trait Sink {
        fn emit(&mut self, hit: Option<SetupHit>, geometry: impl FnOnce(&SetupHit) -> SetupGeometry);
    }

    struct Hits(Vec<SetupHit>);

    impl Sink for Hits {
        fn emit(&mut self, hit: Option<SetupHit>, _: impl FnOnce(&SetupHit) -> SetupGeometry) {
            self.0.extend(hit);
        }
    }

    struct WithGeometry(Vec<GeometryHit>);

    impl Sink for WithGeometry {
        fn emit(&mut self, hit: Option<SetupHit>, geometry: impl FnOnce(&SetupHit) -> SetupGeometry) {
            if let Some(hit) = hit {
                let geometry = geometry(&hit);
                self.0.push(GeometryHit { hit, geometry });
            }
        }
    }

    /// Bars between the two anchors of an MA line (the average `MA_SPAN` bars before the judged one
    /// and at it — a chord of the curve, both ends exact).
    const MA_SPAN: usize = 5;

    /// The window `reversals::detect_double_bottom` reads its swings from (`tail(bars, 130)`).
    const DOUBLE_BOTTOM_WINDOW: usize = 130;

    /// How far back `daily::detect_wyckoff_spring`'s support can sit: a 20-bar lookback before a
    /// spring bar at most 7 bars back (spring window 5 + reclaim 2).
    const SPRING_SUPPORT_REACH: usize = 26;

    /// One hit's [`SetupGeometry`] under construction.
    struct Geo {
        as_of: usize,
        lines: Vec<GeometryLine>,
        boxes: Vec<GeometryBox>,
        pivots: Vec<GeometryPivot>,
    }

    impl Geo {
        /// The hit's ENTRY line from `entry_at` and its INVALIDATION and HARD_STOP lines from `x_at`,
        /// horizontal to the judged bar `as_of` and extended right.
        fn new(h: &SetupHit, as_of: usize, entry_at: usize, x_at: usize) -> Geo {
            let ray = |role, at, level| GeometryLine {
                role,
                from: Anchor { at, level },
                to: Anchor { at: as_of, level },
                extend: true,
            };
            Geo {
                as_of,
                lines: vec![
                    ray(LineRole::Entry, entry_at, h.entry),
                    ray(LineRole::Invalidation, x_at, h.invalidation),
                    ray(LineRole::HardStop, x_at, h.hard_stop),
                ],
                boxes: Vec::new(),
                pivots: Vec::new(),
            }
        }

        /// A line between two `(bar, level)` anchors, not extended.
        fn line(mut self, role: LineRole, from: (usize, f64), to: (usize, f64)) -> Geo {
            self.lines.push(GeometryLine {
                role,
                from: Anchor {
                    at: from.0,
                    level: from.1,
                },
                to: Anchor {
                    at: to.0,
                    level: to.1,
                },
                extend: false,
            });
            self
        }

        /// The MA line from `ma` at `MA_SPAN` bars before the judged bar to `now`, the value the
        /// setup read on the judged bar; none while `ma` is undefined back there.
        fn ma(self, ma: impl Fn(usize) -> Option<f64>, now: f64) -> Geo {
            let as_of = self.as_of;
            match as_of
                .checked_sub(MA_SPAN)
                .and_then(|at| ma(at).map(|level| (at, level)))
            {
                Some(back) => self.line(LineRole::Ma, back, (as_of, now)),
                None => self,
            }
        }

        fn rect(mut self, role: BoxRole, from_at: usize, to_at: usize, lo: f64, hi: f64) -> Geo {
            self.boxes.push(GeometryBox {
                role,
                from_at,
                to_at,
                lo,
                hi,
            });
            self
        }

        /// A pivot on bar `at`; nothing when the bar was not found.
        fn pivot(mut self, at: Option<usize>, price: f64, label: PivotLabel) -> Geo {
            if let Some(at) = at {
                self.pivots.push(GeometryPivot { at, price, label });
            }
            self
        }

        fn done(self) -> SetupGeometry {
            let start = self
                .lines
                .iter()
                .map(|l| l.from.at)
                .chain(self.boxes.iter().map(|b| b.from_at))
                .chain(self.pivots.iter().map(|p| p.at))
                .min()
                .unwrap_or(self.as_of);
            SetupGeometry {
                start,
                as_of: self.as_of,
                lines: self.lines,
                boxes: self.boxes,
                pivots: self.pivots,
            }
        }
    }

    /// Every setup holding on the last bar of `bars` (one scale, oldest first);
    /// `days` = each bar's session date (`Date32`), for the weekly setup.
    pub fn scan(bars: &[Bar], days: &[i32]) -> Vec<SetupHit> {
        let mut sink = Hits(Vec::new());
        judge(bars, days, &mut sink);
        sink.0
    }

    /// [`scan`]'s hits, in its order, each with the geometry it was judged on (STR-31 §6).
    ///
    /// Known limits (v1, accepted 2026-10-11):
    ///
    /// * A2 and D1 boxes span the rectangle detector's whole window (`RECTANGLE_BASE_WINDOW`
    ///   bars): `RectangleFacts` reports the rails' means, not their member swings.
    /// * MA lines are chords of the curve: the average `MA_SPAN` (5) bars before the judged bar and
    ///   at it, both values exact.
    /// * A level a detector reports without its bar is anchored on the last bar of the detector's
    ///   window that printed it; an equal price elsewhere in that window is not told apart.
    /// * D2 is drawn as its zone; the key level that made the zone a confluence is not drawn.
    /// * D3's bucket is C4's reach (`within_reach` for T4): a close more than 0.25 ATR under the
    ///   zone top is WATCH, not READY.
    ///
    /// Every geometry carries the ENTRY / INVALIDATION / HARD_STOP lines ([`SetupGeometry`]) plus:
    ///
    /// | setup | E line from / X, H lines from | box | other lines, pivots |
    /// |---|---|---|---|
    /// | A1 | the 52-week-high bar / the 30-bar base's low | BASE: the 30 bars | `HIGH_52W`, `BASE_LOW` |
    /// | A2, D1 | the rectangle's window (`RECTANGLE_BASE_WINDOW` bars) | BOX: the rails over that window | — |
    /// | A3 cup | pivot / handle low | — | `PIVOT`, `HANDLE_LOW`, `CUP_LOW` |
    /// | A3 VCP | pivot / base low | BASE: the structure window | `PIVOT`, `BASE_LOW` |
    /// | A3 double bottom | neckline / support | — | `NECKLINE`, `SUPPORT` |
    /// | A3 flat, A4 | pivot / base low | BASE | `PIVOT`, `BASE_LOW`, `PRIOR_LOW` |
    /// | A5 (T2, T3) | flag high / flag low | FLAG | `FLAG_HIGH`, `FLAG_LOW`, `POLE_LOW` |
    /// | A6, A7 | channel high / channel low | RANGE: the channel | `CHANNEL_HIGH`, `CHANNEL_LOW` |
    /// | A8 | base high / the judged bar | BASE: the 25-week base | MA: the 30-week average 4 weeks apart; `BASE_HIGH` |
    /// | A9 | the judged bar | — | UPPER, LOWER through the fitted swings; `SWING_HIGH`, `SWING_LOW` |
    /// | B1 | channel high / base low | — | `PIVOT`, `BREAKOUT`, `BASE_LOW` |
    /// | B2, C4, D2, D3 | the zone's founding pivot | ZONE | the zone's member swings |
    /// | C1 | the judged bar | — | MA: EMA20; `SIGNAL` |
    /// | C2, C3 | the judged bar / the swing low | — | MA: the EMA / SMA50; `SWING_LOW` |
    /// | C5 | the judged bar / the pullback low | — | `SWING_HIGH`, `RECENT_LOW`, `SIGNAL` |
    /// | C6 | the judged bar / the surge day | — | MA: SMA5; `SURGE_DAY` |
    /// | E1 | support / spring low | — | `SUPPORT`, `SPRING_LOW` |
    /// | E2 | support / breakdown low | — | `SUPPORT`, `BREAKDOWN` |
    /// | E3 (T3, T6) | the judged bar / the 10-bar low | — | `RECLAIM_REF`, `RECENT_LOW` |
    /// | E4 | the judged bar / the 5-bar low | — | MA: SMA200; `RECENT_LOW` |
    /// | F1, F2 | the judged bar / the gap day | GAP | F2 MA: the EMA; `GAP_DAY` |
    /// | F3 | the judged bar / the 2-bar low | GAP | `RECENT_LOW` |
    ///
    /// A detector that reports a level but not its bar (A1's 52-week high, A3, E1, E3) is anchored on
    /// the last bar of the window it read whose high (low) equals that level exactly — a bar that
    /// printed it; a level that is no bar's price (a rectangle rail mean, a moving average) starts at
    /// its window or at the judged bar.
    pub fn scan_with_geometry(bars: &[Bar], days: &[i32]) -> Vec<GeometryHit> {
        let mut sink = WithGeometry(Vec::new());
        judge(bars, days, &mut sink);
        sink.0
    }

    /// The judge behind [`scan`] and [`scan_with_geometry`]: every setup holding on the last bar.
    fn judge<K: Sink>(bars: &[Bar], days: &[i32], sink: &mut K) {
        if bars.len() < 60 || days.len() != bars.len() {
            return;
        }
        let ohlcv = pyf::ohlcv_of(bars);
        let s = S { b: &ohlcv };
        let t = s.n() - 1;
        let Some(atr) = s.atr(t) else { return };
        let ctx = Ctx { t, c: s.c(t), atr };
        use Archetype as A;
        use Timing as T;

        // ── A. breakout ──
        if let Ok(Some(f)) = momentum_52w_facts(bars, None) {
            let e = to_f64(f.high_52w);
            let x = s.min_l(t.saturating_sub(29), t);
            if f.is_breakout || (f.near_high && f.tight_base) {
                sink.emit(
                    ctx.hit(
                        "A1_52W_HIGH",
                        A::Breakout,
                        "S04",
                        T::LineCross,
                        e,
                        x,
                        f.is_breakout,
                    ),
                    |h| {
                        let base = t.saturating_sub(29);
                        let window = Momentum52wParams::default().high_window;
                        let high_at = s.last_high_at(t.saturating_sub(window - 1), t - 1, e);
                        let low_at = s.last_low_at(base, t, x);
                        Geo::new(h, t, high_at.unwrap_or(base), low_at.unwrap_or(base))
                            .rect(BoxRole::Base, base, t, x, s.max_h(base, t))
                            .pivot(high_at, e, PivotLabel::High52w)
                            .pivot(low_at, x, PivotLabel::BaseLow)
                            .done()
                    },
                );
            }
        }
        let rect = rectangle_facts(bars, None).ok().flatten();
        if let Some(r) = &rect {
            let mean = |m: stock_data::structure::breakout::ExactMean| {
                m.sum_raw() as f64 / f64::from(m.count()) / 10f64.powi(i32::from(m.scale()))
            };
            let (top, bottom) = (mean(r.box_top), mean(r.box_bottom));
            let boxed =
                r.top_touches >= 2 && r.bottom_touches >= 2 && (0.04..=0.35).contains(&r.box_width);
            // The rails' member swings are not reported: the box spans the window they were read from.
            let window = t.saturating_sub(RECTANGLE_BASE_WINDOW - 1);
            let boxed_geometry = |h: &SetupHit| {
                Geo::new(h, t, window, window)
                    .rect(BoxRole::Box, window, t, bottom, top)
                    .done()
            };
            if boxed && (r.is_rectangle_breakout || r.state == RectangleState::NearTop) {
                sink.emit(
                    ctx.hit(
                        "A2_BOX_BREAKOUT",
                        A::Breakout,
                        "S04",
                        T::LineCross,
                        top,
                        bottom,
                        r.is_rectangle_breakout,
                    ),
                    boxed_geometry,
                );
            }
            // D1 box-bottom retest: inside the box, the close within READY_ATR over the floor.
            if boxed && r.state == RectangleState::InBox && ctx.c - bottom <= READY_ATR * atr {
                sink.emit(
                    ctx.hit(
                        "D1_BOX_BOTTOM",
                        A::Support,
                        "S03s",
                        T::LimitAtLine,
                        bottom + 0.25 * atr,
                        bottom - 0.25 * atr,
                        false,
                    ),
                    boxed_geometry,
                );
            }
        }
        if let Some(v) = bases::detect_cup_handle(&ohlcv)
            && (v.is_cup_handle || v.near_pivot)
        {
            sink.emit(
                ctx.hit(
                    "A3_CUP_HANDLE",
                    A::Breakout,
                    "S04",
                    T::LineCross,
                    v.pivot_price,
                    v.handle_low,
                    v.is_cup_handle && ctx.c > v.pivot_price,
                ),
                |h| {
                    let window = t.saturating_sub(bases::cup_params::BASE_WINDOW - 1);
                    let pivot_at = s.last_high_at(window, t, v.pivot_price);
                    let handle_at = s.last_low_at(window, t, v.handle_low);
                    let cup_at = s.last_low_at(window, t, v.cup_low);
                    Geo::new(
                        h,
                        t,
                        pivot_at.unwrap_or(window),
                        handle_at.unwrap_or(window),
                    )
                    .pivot(pivot_at, v.pivot_price, PivotLabel::Pivot)
                    .pivot(handle_at, v.handle_low, PivotLabel::HandleLow)
                    .pivot(cup_at, v.cup_low, PivotLabel::CupLow)
                    .done()
                },
            );
        }
        if let Some(v) = bases::detect_vcp(&ohlcv)
            && (v.is_vcp || v.near_pivot)
        {
            sink.emit(
                ctx.hit(
                    "A3_VCP",
                    A::Breakout,
                    "S04",
                    T::LineCross,
                    v.pivot_price,
                    v.base_low,
                    ctx.c > v.pivot_price,
                ),
                |h| {
                    // The structure is the base window without the judged bar.
                    let window = t.saturating_sub(bases::vcp_params::BASE_WINDOW - 1);
                    let pivot_at = s.last_high_at(window, t - 1, v.pivot_price);
                    let low_at = s.last_low_at(window, t - 1, v.base_low);
                    Geo::new(h, t, pivot_at.unwrap_or(window), low_at.unwrap_or(window))
                        .rect(
                            BoxRole::Base,
                            window,
                            t - 1,
                            v.base_low,
                            s.max_h(window, t - 1),
                        )
                        .pivot(pivot_at, v.pivot_price, PivotLabel::Pivot)
                        .pivot(low_at, v.base_low, PivotLabel::BaseLow)
                        .done()
                },
            );
        }
        if let Some(v) = reversals::detect_double_bottom(&ohlcv)
            && (v.detected || v.near)
        {
            sink.emit(
                ctx.hit(
                    "A3_DOUBLE_BOTTOM",
                    A::Breakout,
                    "S04",
                    T::LineCross,
                    v.resistance,
                    v.support,
                    ctx.c > v.resistance,
                ),
                |h| {
                    // The swings come from the window without the judged bar.
                    let window = t.saturating_sub(DOUBLE_BOTTOM_WINDOW - 1);
                    let neck_at = s.last_high_at(window, t - 1, v.resistance);
                    let support_at = s.last_low_at(window, t - 1, v.support);
                    Geo::new(
                        h,
                        t,
                        neck_at.unwrap_or(window),
                        support_at.unwrap_or(window),
                    )
                    .pivot(neck_at, v.resistance, PivotLabel::Neckline)
                    .pivot(support_at, v.support, PivotLabel::Support)
                    .done()
                },
            );
        }
        // A3 flat base: last 25 bars (5 weeks) within 15 %, after a ≥ 30 % rise into it.
        if t >= 25 + 60 {
            let (bh, bl) = (s.max_h(t - 24, t), s.min_l(t - 24, t));
            let prior_low = s.min_l(t - 24 - 60, t - 25);
            if bh > 0.0 && (bh - bl) / bh <= 0.15 && bh >= 1.30 * prior_low {
                let e = s.max_h(t - 24, t - 1).max(bl);
                sink.emit(
                    ctx.hit(
                        "A3_FLAT_BASE",
                        A::Breakout,
                        "S04",
                        T::LineCross,
                        e,
                        bl,
                        ctx.c > e,
                    ),
                    |h| {
                        let pivot_at = s.last_high_at(t - 24, t - 1, e);
                        let low_at = s.last_low_at(t - 24, t, bl);
                        let prior_at = s.last_low_at(t - 24 - 60, t - 25, prior_low);
                        Geo::new(h, t, pivot_at.unwrap_or(t - 24), low_at.unwrap_or(t - 24))
                            .rect(BoxRole::Base, t - 24, t, bl, bh)
                            .pivot(pivot_at, e, PivotLabel::Pivot)
                            .pivot(low_at, bl, PivotLabel::BaseLow)
                            .pivot(prior_at, prior_low, PivotLabel::PriorLow)
                            .done()
                    },
                );
            }
        }
        // A4 tight consolidation after a ≥ 30 % move (Qullamaggie): 10-bar range ≤ 15 %, higher lows, over EMA20.
        if t >= 75 {
            let (ch, cl) = (s.max_h(t - 9, t), s.min_l(t - 9, t));
            let moved = s.c(t - 10) >= 1.30 * s.min_l(t - 73, t - 10);
            let tight = ch > 0.0 && (ch - cl) / ch <= 0.15;
            let higher_lows = s.min_l(t - 4, t) > s.min_l(t - 9, t - 5);
            let over = s.ema_c(t, 20).is_some_and(|e| ctx.c > e);
            if moved && tight && higher_lows && over {
                let e = s.max_h(t - 9, t - 1);
                sink.emit(
                    ctx.hit(
                        "A4_TIGHT_AFTER_MOVE",
                        A::Breakout,
                        "S04",
                        T::LineCross,
                        e,
                        cl,
                        ctx.c > e,
                    ),
                    |h| {
                        let pivot_at = s.last_high_at(t - 9, t - 1, e);
                        let low_at = s.last_low_at(t - 9, t, cl);
                        let move_low = s.min_l(t - 73, t - 10);
                        let move_at = s.last_low_at(t - 73, t - 10, move_low);
                        Geo::new(h, t, pivot_at.unwrap_or(t - 9), low_at.unwrap_or(t - 9))
                            .rect(BoxRole::Base, t - 9, t, cl, ch)
                            .pivot(pivot_at, e, PivotLabel::Pivot)
                            .pivot(low_at, cl, PivotLabel::BaseLow)
                            .pivot(move_at, move_low, PivotLabel::PriorLow)
                            .done()
                    },
                );
            }
        }
        // A5 high tight flag: highest high of 42 bars ≥ 1.9 × the lowest low before it; flag ≥ 3 bars, ≤ 25 % deep.
        if t >= 42 {
            let from = t - 41;
            let (mut hi_i, mut hi) = (from, f64::NEG_INFINITY);
            for i in from..=t {
                if s.h(i) > hi {
                    (hi_i, hi) = (i, s.h(i));
                }
            }
            if hi_i + 3 <= t && hi_i > from {
                let pole_low = s.min_l(from, hi_i - 1);
                let flag_low = s.min_l(hi_i + 1, t);
                if hi >= 1.9 * pole_low && flag_low >= 0.75 * hi {
                    let flag_geometry = |h: &SetupHit| {
                        let low_at = s.last_low_at(hi_i + 1, t, flag_low);
                        let pole_at = s.last_low_at(from, hi_i - 1, pole_low);
                        Geo::new(h, t, hi_i, low_at.unwrap_or(hi_i))
                            .rect(BoxRole::Flag, hi_i, t, flag_low, hi)
                            .pivot(Some(hi_i), hi, PivotLabel::FlagHigh)
                            .pivot(low_at, flag_low, PivotLabel::FlagLow)
                            .pivot(pole_at, pole_low, PivotLabel::PoleLow)
                            .done()
                    };
                    // The design lists T2 and T3 for A5: both are measured, one row each.
                    sink.emit(
                        ctx.hit(
                            "A5_HIGH_TIGHT_FLAG",
                            A::Breakout,
                            "S04",
                            T::LineCross,
                            hi,
                            flag_low,
                            ctx.c > hi,
                        ),
                        flag_geometry,
                    );
                    sink.emit(
                        ctx.hit(
                            "A5_HIGH_TIGHT_FLAG",
                            A::Breakout,
                            "S04",
                            T::CloseConfirm,
                            hi,
                            flag_low,
                            ctx.c > hi,
                        ),
                        flag_geometry,
                    );
                }
            }
        }
        // A6 / A7 Donchian 20 / 55.
        for (code, w, xw) in [
            ("A6_DONCHIAN_20", 20usize, 10usize),
            ("A7_DONCHIAN_55", 55, 20),
        ] {
            if t > w + 1 {
                let e = s.max_h(t - w, t - 1);
                let x = s.min_l(t - xw, t - 1);
                // Fresh only: yesterday's close was still inside yesterday's channel (a lane making a
                // new high every day is already in its trend, not a new candidate).
                let was_inside = s.c(t - 1) <= s.max_h(t - 1 - w, t - 2);
                // Watched only while the line is within 1 ATR (every lane has a channel high above it).
                let near = ctx.c <= e && e - ctx.c <= atr;
                if near || (ctx.c > e && was_inside) {
                    sink.emit(
                        ctx.hit(code, A::Breakout, "S04", T::LineCross, e, x, ctx.c > e),
                        |h| {
                            let high_at = s.last_high_at(t - w, t - 1, e);
                            let low_at = s.last_low_at(t - xw, t - 1, x);
                            Geo::new(h, t, high_at.unwrap_or(t - w), low_at.unwrap_or(t - xw))
                                .rect(BoxRole::Range, t - w, t - 1, s.min_l(t - w, t - 1), e)
                                .pivot(high_at, e, PivotLabel::ChannelHigh)
                                .pivot(low_at, x, PivotLabel::ChannelLow)
                                .done()
                        },
                    );
                }
            }
        }
        // A8 Weinstein stage 2 on weekly bars (ISO week = Monday-based Date32 bucket).
        weekly_stage2(&s, days, &ctx, sink);
        // A9 converging two-line pattern (relaxed geometry).
        converging_lines(&s, &ctx, sink);

        // ── B. breakout retest ──
        // B1: a 55-bar breakout close in the last 10 bars, the close back within ±3 % of that level on lighter volume.
        if t >= 70 {
            for k in (t - 10..t).rev() {
                let level = s.max_h(k - 55, k - 1);
                if s.c(k) > level {
                    let near = (ctx.c - level).abs() <= 0.03 * level;
                    let lighter = s.sma(t, 3, |b| b.volume).is_some_and(|v| v < s.v(k));
                    if near && lighter && k < t {
                        let x = s.min_l(k - 20, k - 1);
                        sink.emit(
                            ctx.hit(
                                "B1_PIVOT_RETEST",
                                A::Retest,
                                "S04",
                                T::LimitAtLine,
                                level,
                                x,
                                false,
                            ),
                            |h| {
                                let pivot_at = s.last_high_at(k - 55, k - 1, level);
                                let low_at = s.last_low_at(k - 20, k - 1, x);
                                Geo::new(h, t, pivot_at.unwrap_or(k - 55), low_at.unwrap_or(k - 20))
                                    .pivot(pivot_at, level, PivotLabel::Pivot)
                                    .pivot(Some(k), s.c(k), PivotLabel::Breakout)
                                    .pivot(low_at, x, PivotLabel::BaseLow)
                                    .done()
                            },
                        );
                    }
                    break;
                }
            }
        }
        let zone_set = build_zones(bars, None, None).ok();
        if let Some(zs) = &zone_set {
            for z in zs.supports() {
                let (lo, hi) = (to_f64(z.lo), to_f64(z.hi));
                if !(ctx.c >= lo && ctx.c - hi <= READY_ATR * atr) {
                    continue;
                }
                let geometry = |h: &SetupHit| zone_geometry(h, z, t);
                if z.state == ZoneState::Flipped {
                    // B2: resistance turned support.
                    sink.emit(
                        ctx.hit(
                            "B2_FLIP_RETEST",
                            A::Retest,
                            "S04",
                            T::LimitAtLine,
                            hi,
                            lo,
                            false,
                        ),
                        geometry,
                    );
                } else if uptrend(&s, t) {
                    // D2: confluence (≥ 2 source families) — the whipsaw band scaled into. Rule `.3`
                    // counts the zone's families with the support key levels attached
                    // (`d2_confluent`); the zones here carry none, so in `.2` this never held and C4
                    // took every such zone. C4 still does (unchanged), so D2 fires beside it.
                    if d2_confluent(bars, days, z) {
                        sink.emit(
                            ctx.hit(
                                "D2_CONFLUENCE_ZONE",
                                A::Support,
                                "S03s",
                                T::LimitAtLine,
                                hi,
                                lo,
                                false,
                            ),
                            geometry,
                        );
                    }
                    // C4: nearest support zone, three tranches from its top.
                    sink.emit(
                        ctx.hit(
                            "C4_SUPPORT_ZONE",
                            A::Pullback,
                            "S03s",
                            T::LimitAtLine,
                            hi,
                            lo,
                            false,
                        ),
                        geometry,
                    );
                }
                break; // nearest qualifying support only
            }
        }

        // ── C. pullback in an uptrend ──
        let up = uptrend(&s, t);
        // C1 Holy Grail: ADX(14) > 30 and rising, the low touches EMA20 → buy-stop over the bar's high.
        if up && t > 30 {
            let a_now = adx(bars, 14).ok().flatten();
            let a_prev = adx(&bars[..t], 14).ok().flatten();
            if let (Some(a), Some(p), Some(e20)) = (a_now, a_prev, s.ema_c(t, 20))
                && a > 30.0
                && a > p
                && s.l(t) <= e20
                && ctx.c >= e20 - 0.25 * atr
            {
                sink.emit(
                    ctx.hit(
                        "C1_HOLY_GRAIL",
                        A::Pullback,
                        "S06",
                        T::SignalBar,
                        s.h(t),
                        s.l(t),
                        true,
                    ),
                    |h| {
                        Geo::new(h, t, t, t)
                            .ma(|i| s.ema_c(i, 20), e20)
                            .pivot(Some(t), s.h(t), PivotLabel::Signal)
                            .done()
                    },
                );
            }
        }
        // C2 EMA10/21 surfing pullback.
        if trend_ok(&s, t) {
            for (code_w, w) in [(10usize, 10usize), (21, 21)] {
                let Some(e) = s.ema_c(t, w) else { continue };
                if s.l(t) <= e + 0.25 * atr && ctx.c >= e - 0.25 * atr {
                    if let Some((x_at, x)) = swing_low_under(&s, t, e, 60) {
                        let code = if code_w == 10 {
                            "C2_EMA10_PULLBACK"
                        } else {
                            "C2_EMA21_PULLBACK"
                        };
                        sink.emit(
                            ctx.hit(code, A::Pullback, "S03s", T::LimitAtLine, e, x, false),
                            |h| {
                                Geo::new(h, t, t, x_at)
                                    .ma(|i| s.ema_c(i, w), e)
                                    .pivot(Some(x_at), x, PivotLabel::SwingLow)
                                    .done()
                            },
                        );
                    }
                    break;
                }
            }
        }
        // C3 first SMA50 touch after a 55-bar breakout within 60 bars.
        if up
            && t >= 120
            && let Some(m50) = s.sma_c(t, 50)
        {
            let broke = (t - 60..t).any(|k| s.c(k) > s.max_h(k - 55, k - 1));
            let first = (t - 20..t).all(|i| s.sma_c(i, 50).is_some_and(|m| s.l(i) > m));
            if broke
                && first
                && s.l(t) <= m50 + 0.25 * atr
                && ctx.c >= m50 - 0.25 * atr
                && let Some((x_at, x)) = swing_low_under(&s, t, m50, 120)
            {
                sink.emit(
                    ctx.hit(
                        "C3_SMA50_FIRST_TOUCH",
                        A::Pullback,
                        "S03s",
                        T::LimitAtLine,
                        m50,
                        x,
                        false,
                    ),
                    |h| {
                        Geo::new(h, t, t, x_at)
                            .ma(|i| s.sma_c(i, 50), m50)
                            .pivot(Some(x_at), x, PivotLabel::SwingLow)
                            .done()
                    },
                );
            }
        }
        // C5 daily H2: a pullback from a swing high ≥ 3 bars ago with one failed H1 already; today a lower-high bar.
        if up && t > 20 {
            let sw = pyf::detect_swings(&s.b[t - 20..t], &SwingParams::default());
            if let Some(p) = sw
                .iter()
                .rev()
                .find(|w| w.kind == Kind::High)
                .map(|w| w.idx + t - 20)
                && p + 3 <= t
            {
                let h1 = (p + 1..t).filter(|&i| s.h(i) > s.h(i - 1)).count();
                if h1 >= 1 && s.h(t) < s.h(t - 1) {
                    let x = s.min_l(p, t);
                    sink.emit(
                        ctx.hit(
                            "C5_H2_PULLBACK",
                            A::Pullback,
                            "S03s",
                            T::SignalBar,
                            s.h(t),
                            x,
                            true,
                        ),
                        |h| {
                            let low_at = s.last_low_at(p, t, x);
                            Geo::new(h, t, t, low_at.unwrap_or(p))
                                .pivot(Some(p), s.h(p), PivotLabel::SwingHigh)
                                .pivot(low_at, x, PivotLabel::RecentLow)
                                .pivot(Some(t), s.h(t), PivotLabel::Signal)
                                .done()
                        },
                    );
                }
            }
        }
        // C6 pullback after a money surge (S06).
        if let Some(daily::Outcome::Decided(m)) = daily::detect_momentum_pullback(&ohlcv, Some(0.0))
            && m.is_pullback
            && let Some(e) = m.sma_fast
        {
            sink.emit(
                ctx.hit(
                    "C6_SURGE_PULLBACK",
                    A::Pullback,
                    "S06",
                    T::LimitAtLine,
                    e,
                    m.surge_low,
                    false,
                ),
                |h| {
                    Geo::new(h, t, t, m.surge_idx.unwrap_or(t))
                        .ma(|i| pyf::sma(&pyf::closes(&s.b[..=i]), 5), e)
                        .pivot(m.surge_idx, m.surge_low, PivotLabel::SurgeDay)
                        .done()
                },
            );
        }

        // ── E. reversal ──
        if let Some(sp) = daily::detect_wyckoff_spring(&ohlcv)
            && sp.detected
        {
            let x = s.min_l(t.saturating_sub(4), t);
            sink.emit(
                ctx.hit(
                    "E1_SPRING",
                    A::Reversal,
                    "S10",
                    T::CloseConfirm,
                    sp.support,
                    x,
                    ctx.c >= sp.support,
                ),
                |h| {
                    let recent = t.saturating_sub(4);
                    let support_at =
                        s.last_low_at(t.saturating_sub(SPRING_SUPPORT_REACH), t - 1, sp.support);
                    let low_at = s.last_low_at(recent, t, x);
                    Geo::new(h, t, support_at.unwrap_or(recent), low_at.unwrap_or(recent))
                        .pivot(support_at, sp.support, PivotLabel::Support)
                        .pivot(low_at, x, PivotLabel::SpringLow)
                        .done()
                },
            );
        }
        // E2 failed breakdown: a low under the prior 20-bar low within the last 2 bars, today's close back over it.
        if t > 25 {
            for k in [t - 1, t] {
                let support = s.min_l(k - 20, k - 1);
                if s.l(k) < support && ctx.c > support {
                    let x = s.min_l(k, t);
                    sink.emit(
                        ctx.hit(
                            "E2_FAILED_BREAKDOWN",
                            A::Reversal,
                            "S10",
                            T::CloseConfirm,
                            support,
                            x,
                            true,
                        ),
                        |h| {
                            let support_at = s.last_low_at(k - 20, k - 1, support);
                            let low_at = s.last_low_at(k, t, x);
                            Geo::new(h, t, support_at.unwrap_or(k - 20), low_at.unwrap_or(k))
                                .pivot(support_at, support, PivotLabel::Support)
                                .pivot(low_at, x, PivotLabel::Breakdown)
                                .done()
                        },
                    );
                    break;
                }
            }
        }
        // E3: the CRR engine with the trend reading its contract names (`daily::detect_crr`:
        // `trend_down` = the instrument's `trend_state` is DOWNTREND, as `run_engines`' callers pass
        // it). Rule `.2` passed none, so the engine never judged and E3 never fired.
        let trend_down = trend_state(bars)
            .ok()
            .flatten()
            .map(|state| state == TrendState::Downtrend);
        if let Some(cr) = daily::detect_crr(&ohlcv, trend_down)
            && cr.is_crr
        {
            let x = s.min_l(t.saturating_sub(9), t);
            let crr_geometry = |h: &SetupHit| {
                let recent = t.saturating_sub(9);
                let low_at = s.last_low_at(recent, t, x);
                let reclaim_at = s.last_low_at(t.saturating_sub(20), t - 1, cr.reclaim_ref);
                Geo::new(h, t, t, low_at.unwrap_or(recent))
                    .pivot(reclaim_at, cr.reclaim_ref, PivotLabel::ReclaimRef)
                    .pivot(low_at, x, PivotLabel::RecentLow)
                    .done()
            };
            // The design lists T3 and T6 for E3: both are measured, one row each.
            sink.emit(
                ctx.hit(
                    "E3_CRR_RECLAIM",
                    A::Reversal,
                    "S09",
                    T::CloseConfirm,
                    cr.reclaim_ref.max(ctx.c),
                    x,
                    ctx.c >= cr.reclaim_ref,
                ),
                crr_geometry,
            );
            sink.emit(
                ctx.hit(
                    "E3_CRR_RECLAIM",
                    A::Reversal,
                    "S09",
                    T::AtClose,
                    ctx.c,
                    x,
                    true,
                ),
                crr_geometry,
            );
        }
        // E4 RSI(2) < 10 over SMA200 (Connors): fill at the close; X = the 5-bar low.
        if let (Some(r2), Some(m200)) = (s.rsi(t, 2), s.sma_c(t, 200))
            && r2 < 10.0
            && ctx.c > m200
        {
            let x = s.min_l(t.saturating_sub(4), t);
            if x < ctx.c {
                sink.emit(
                    ctx.hit(
                        "E4_RSI2_OVERSOLD",
                        A::Reversal,
                        "S09",
                        T::AtClose,
                        ctx.c,
                        x,
                        true,
                    ),
                    |h| {
                        let recent = t.saturating_sub(4);
                        let low_at = s.last_low_at(recent, t, x);
                        Geo::new(h, t, t, low_at.unwrap_or(recent))
                            .ma(|i| s.sma_c(i, 200), m200)
                            .pivot(low_at, x, PivotLabel::RecentLow)
                            .done()
                    },
                );
            }
        }

        // ── F. event / gap ──
        let ep = |k: usize| -> bool {
            k >= 63
                && s.o(k) >= 1.10 * s.c(k - 1)
                && s.sma(k - 1, 20, |b| b.volume)
                    .is_some_and(|v| v > 0.0 && s.v(k) >= 3.0 * v)
                && s.c(k - 1) <= 1.30 * s.c(k - 63)
        };
        if ep(t) {
            sink.emit(
                ctx.hit(
                    "F1_EPISODIC_PIVOT",
                    A::Event,
                    "S08",
                    T::OpenRange,
                    s.h(t),
                    s.l(t),
                    true,
                ),
                |h| {
                    Geo::new(h, t, t, t)
                        .rect(BoxRole::Gap, t - 1, t, s.c(t - 1), s.o(t))
                        .pivot(Some(t), s.l(t), PivotLabel::GapDay)
                        .done()
                },
            );
        }
        if t > 21
            && let Some(k) = (t - 20..t).rev().find(|&k| ep(k))
        {
            let untouched = (k + 1..t).all(|i| s.ema_c(i, 20).is_some_and(|e| s.l(i) > e));
            for w in [10usize, 20] {
                let Some(e) = s.ema_c(t, w) else { continue };
                if untouched && s.l(t) <= e + 0.25 * atr && ctx.c >= e - 0.25 * atr {
                    sink.emit(
                        ctx.hit(
                            "F2_POST_GAP_PULLBACK",
                            A::Event,
                            "S08",
                            T::LimitAtLine,
                            e,
                            s.l(k),
                            false,
                        ),
                        |h| {
                            Geo::new(h, t, t, k)
                                .rect(BoxRole::Gap, k - 1, k, s.c(k - 1), s.o(k))
                                .ma(|i| s.ema_c(i, w), e)
                                .pivot(Some(k), s.l(k), PivotLabel::GapDay)
                                .done()
                        },
                    );
                    break;
                }
            }
        }
        if daily::detect_gapdown_reclaim(&ohlcv) == Some(true) {
            let x = s.min_l(t.saturating_sub(1), t);
            sink.emit(
                ctx.hit(
                    "F3_GAPDOWN_RECLAIM",
                    A::Event,
                    "S07",
                    T::AtClose,
                    ctx.c,
                    x,
                    true,
                ),
                |h| {
                    let recent = t.saturating_sub(1);
                    let low_at = s.last_low_at(recent, t, x);
                    Geo::new(h, t, t, low_at.unwrap_or(recent))
                        .rect(BoxRole::Gap, recent, t, s.o(t), s.c(recent))
                        .pivot(low_at, x, PivotLabel::RecentLow)
                        .done()
                },
            );
        }

        // ── D3. downtrend support ladder (rule `.3`, STR-31 §0) ──
        // In a downtrend (the mirror of the pullback uptrend), the nearest ACTIVE support zone touched
        // at least twice whose box the close sits in or within READY_ATR above (C4's proximity rule):
        // E = its top, X = its bottom. The ladder under E is the strategy's, not this judge's.
        if downtrend(&s, t)
            && let Some(z) = zone_set.as_ref().and_then(|zs| {
                zs.supports().into_iter().find(|z| {
                    let (lo, hi) = (to_f64(z.lo), to_f64(z.hi));
                    z.state == ZoneState::Active
                        && z.touches >= 2
                        && ctx.c >= lo
                        && ctx.c - hi <= READY_ATR * atr
                })
            })
        {
            sink.emit(
                ctx.hit(
                    "D3_DOWNTREND_SUPPORT_LADDER",
                    A::Support,
                    "S09",
                    T::LimitAtLine,
                    to_f64(z.hi),
                    to_f64(z.lo),
                    false,
                ),
                |h| zone_geometry(h, z, t),
            );
        }
    }

    /// A8: weekly bars from `days` (Monday-based week buckets; the current week so far included).
    fn weekly_stage2<K: Sink>(s: &S, days: &[i32], ctx: &Ctx, sink: &mut K) {
        // Date32 day 0 = 1970-01-01, a Thursday: Monday-based week = (d + 3).div_euclid(7).
        // (week, high, low, close, first daily bar, last daily bar)
        let mut weeks: Vec<(i32, f64, f64, f64, usize, usize)> = Vec::new();
        for (i, d) in days.iter().enumerate() {
            let w = (d + 3).div_euclid(7);
            match weeks.last_mut() {
                Some(last) if last.0 == w => {
                    last.1 = last.1.max(s.h(i));
                    last.2 = last.2.min(s.l(i));
                    last.3 = s.c(i);
                    last.5 = i;
                }
                _ => weeks.push((w, s.h(i), s.l(i), s.c(i), i, i)),
            }
        }
        let n = weeks.len();
        if n < 30 + 26 + 4 {
            return;
        }
        let ma = |end: usize| weeks[end + 1 - 30..=end].iter().map(|w| w.3).sum::<f64>() / 30.0;
        let (m, m_prev) = (ma(n - 1), ma(n - 5));
        let close = weeks[n - 1].3;
        if !(close > m && m > m_prev) {
            return;
        }
        // The base = the 25 weeks before the last two, so last week's close can be judged against it.
        let base_hi = weeks[n - 27..n - 2]
            .iter()
            .map(|w| w.1)
            .fold(f64::NEG_INFINITY, f64::max);
        // A breakout counts in the week it crosses; a stock already past the base is not this setup.
        let crossed = close > base_hi;
        if crossed && weeks[n - 2].3 > base_hi {
            return;
        }
        // Approaching: within 3 daily ATR under the base high.
        if !crossed && base_hi - close > 3.0 * ctx.atr {
            return;
        }
        sink.emit(
            ctx.hit(
                "A8_STAGE2_WEEKLY",
                Archetype::Breakout,
                "S04",
                Timing::CloseConfirm,
                base_hi,
                m,
                crossed,
            ),
            |h| {
                let t = ctx.t;
                let (base_from, base_to) = (weeks[n - 27].4, weeks[n - 3].5);
                let base_at = s.last_high_at(base_from, base_to, base_hi);
                Geo::new(h, t, base_at.unwrap_or(base_from), t)
                    .rect(
                        BoxRole::Base,
                        base_from,
                        base_to,
                        s.min_l(base_from, base_to),
                        base_hi,
                    )
                    .line(LineRole::Ma, (weeks[n - 5].5, m_prev), (t, m))
                    .pivot(base_at, base_hi, PivotLabel::BaseHigh)
                    .done()
            },
        );
    }

    /// A9: two lines through the last 2–3 confirmed swing highs and lows (ordinary least squares),
    /// converging (end width ≤ 0.8 × start width), each pivot within 0.5 ATR of its line, at most one
    /// close outside the band (by more than 0.25 ATR) between the first pivot and the judged bar.
    fn converging_lines<K: Sink>(s: &S, ctx: &Ctx, sink: &mut K) {
        let t = ctx.t;
        let from = t.saturating_sub(120);
        let sw = pyf::detect_swings(&s.b[from..t], &SwingParams::default());
        let pick = |kind: Kind| -> Vec<(f64, f64)> {
            let v: Vec<(f64, f64)> = sw
                .iter()
                .filter(|w| w.kind == kind)
                .map(|w| ((w.idx + from) as f64, w.price))
                .collect();
            v[v.len().saturating_sub(3)..].to_vec()
        };
        let (hs, ls) = (pick(Kind::High), pick(Kind::Low));
        if hs.len() < 2 || ls.len() < 2 {
            return;
        }
        let fit = |p: &[(f64, f64)]| -> (f64, f64) {
            let n = p.len() as f64;
            let mx = p.iter().map(|q| q.0).sum::<f64>() / n;
            let my = p.iter().map(|q| q.1).sum::<f64>() / n;
            let sxx: f64 = p.iter().map(|q| (q.0 - mx).powi(2)).sum();
            let sxy: f64 = p.iter().map(|q| (q.0 - mx) * (q.1 - my)).sum();
            let slope = if sxx > 0.0 { sxy / sxx } else { 0.0 };
            (slope, my - slope * mx)
        };
        let (us, ui) = fit(&hs);
        let (ls_, li) = fit(&ls);
        let up = |x: f64| us * x + ui;
        let lo = |x: f64| ls_ * x + li;
        let start = hs[0].0.min(ls[0].0);
        let now = t as f64;
        let (w0, w1) = (up(start) - lo(start), up(now) - lo(now));
        if !(w0 > 0.0 && w1 > 0.0 && w1 <= 0.8 * w0) {
            return;
        }
        let tol = 0.5 * ctx.atr;
        if hs.iter().any(|p| (p.1 - up(p.0)).abs() > tol)
            || ls.iter().any(|p| (p.1 - lo(p.0)).abs() > tol)
        {
            return;
        }
        let outside = (start as usize..t)
            .filter(|&i| {
                let x = i as f64;
                s.c(i) > up(x) + 0.25 * ctx.atr || s.c(i) < lo(x) - 0.25 * ctx.atr
            })
            .count();
        if outside > 1 {
            return;
        }
        sink.emit(
            ctx.hit(
                "A9_CONVERGING_LINES",
                Archetype::Breakout,
                "S04",
                Timing::LineCross,
                up(now),
                lo(now),
                ctx.c > up(now),
            ),
            |h| {
                // `start` and every pivot abscissa are bar indices held as f64 (exact).
                let first = start as usize;
                let mut g = Geo::new(h, t, t, t)
                    .line(LineRole::Upper, (first, up(start)), (t, up(now)))
                    .line(LineRole::Lower, (first, lo(start)), (t, lo(now)));
                for &(x, price) in &hs {
                    g = g.pivot(Some(x as usize), price, PivotLabel::SwingHigh);
                }
                for &(x, price) in &ls {
                    g = g.pivot(Some(x as usize), price, PivotLabel::SwingLow);
                }
                g.done()
            },
        );
    }

    /// B2, C4, D2, D3: the zone's box from its founding pivot to the judged bar `t`, its member
    /// swings, and the lines from the founding pivot.
    fn zone_geometry(h: &SetupHit, z: &Zone, t: usize) -> SetupGeometry {
        let mut g = Geo::new(h, t, z.created_idx, z.created_idx).rect(
            BoxRole::Zone,
            z.created_idx,
            t,
            to_f64(z.lo),
            to_f64(z.hi),
        );
        for p in &z.pivots {
            let label = match p.kind {
                SwingKind::Low => PivotLabel::SwingLow,
                SwingKind::High => PivotLabel::SwingHigh,
            };
            g = g.pivot(Some(p.idx), to_f64(p.price), label);
        }
        g.done()
    }

    /// D2 (rule `.3`): whether `zone` — one of the zones every zone setup reads,
    /// `build_zones(bars, None, None)` — has sources in at least two families once the support key
    /// levels of [`d2_key_levels`] are attached: its swing pivots plus a weekly swing, moving
    /// average, trendline or detector level within the zones' own tolerance. Key levels never create
    /// or move a zone (`zones` module doc), so the zone is found again by its ordinal; B2, C4 and D3
    /// keep reading the zones without them.
    fn d2_confluent(bars: &[Bar], days: &[i32], zone: &Zone) -> bool {
        let Some(levels) = d2_key_levels(bars, days) else {
            return false;
        };
        let Ok(with_levels) = build_zones(bars, Some(&levels), None) else {
            return false;
        };
        with_levels
            .zones
            .get(zone.ordinal)
            .is_some_and(|z| z.lo == zone.lo && z.hi == zone.hi && z.families >= 2)
    }

    /// D2's support evidence: the key levels the runner's `STRUCTURE.ZONES` producer attaches
    /// (`build_key_levels` over the daily bars, their [`completed_weeks`], the last close, ATR(14)
    /// and the last bar's two breakout detections — the inputs `composition/derive.rs` passes),
    /// without the prior session's high and low. That `Intraday` family is the very price visit the
    /// zone's own touch counts, not a second support: the design's D2 is two support zones meeting
    /// (`docs/research/2026-10-04-scan-setups/README.md` §2, the `LEVEL_CONFLUENCE_n` levels are
    /// structural ones). `None` when the levels cannot be built.
    fn d2_key_levels(bars: &[Bar], days: &[i32]) -> Option<KeyLevels> {
        let last = bars.last()?;
        let weeks = completed_weeks(bars, days)?;
        let atr = wilder_atr(bars, 14).ok()?;
        let detections: Vec<Detection> = [momentum_52w(bars).ok()?, rectangle(bars).ok()?]
            .into_iter()
            .flatten()
            .collect();
        let mut levels = build_key_levels(
            &KeyLevelInputs {
                d1: bars,
                w1: &weeks,
                price: last.close(),
                atr,
                detections: &detections,
            },
            None,
        )
        .ok()?;
        levels.prior_high = None;
        levels.prior_low = None;
        Some(levels)
    }

    /// The complete weeks of `bars` as weekly bars, rolled up on the Monday-based weeks of `days` as
    /// A8 rolls them: the week of the last bar is left out (not complete; the legacy drops the latest
    /// week unconditionally) and so is a first week the window starts inside (a part of a week is not
    /// a week). Without a calendar this can differ from the runner's calendar weeks around holidays
    /// and early closes. `None` when a week does not make a bar.
    fn completed_weeks(bars: &[Bar], days: &[i32]) -> Option<Vec<Bar>> {
        // (week, its first bar, its last bar)
        let mut spans: Vec<(i32, usize, usize)> = Vec::new();
        for (i, d) in days.iter().enumerate() {
            let w = (d + 3).div_euclid(7);
            match spans.last_mut() {
                Some(last) if last.0 == w => last.2 = i,
                _ => spans.push((w, i, i)),
            }
        }
        spans.pop();
        // Date32 day 0 is a Thursday: Monday = (d + 3) mod 7 == 0.
        if spans
            .first()
            .is_some_and(|&(_, first, _)| (days[first] + 3).rem_euclid(7) != 0)
        {
            spans.remove(0);
        }
        spans
            .iter()
            .map(|&(_, first, last)| {
                let week = &bars[first..=last];
                let high = week.iter().map(Bar::high).max_by_key(|p| p.raw())?;
                let low = week.iter().map(Bar::low).min_by_key(|p| p.raw())?;
                let volume = week
                    .iter()
                    .try_fold(0_i64, |sum, bar| sum.checked_add(bar.volume()))?;
                Bar::new(
                    week[0].ts_ns(),
                    week[0].open(),
                    high,
                    low,
                    week[week.len() - 1].close(),
                    volume,
                )
                .ok()
            })
            .collect()
    }

    // ── forward tracking ────────────────────────────────────────────────────────

    /// How a tracked setup ended.
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
    pub enum Outcome {
        /// Never filled; the watch ended on a confirmed close under `X`.
        WatchInvalidated,
        /// Never filled; still valid at the horizon.
        WatchOpen,
        /// Filled, then the hard stop.
        Stop,
        /// Filled, then a confirmed close under `X`.
        Invalidated,
        /// Filled, then the +2R target.
        Target,
        /// Filled, still held at the horizon (closed at its close).
        Timeout,
    }

    impl Outcome {
        pub const fn code(self) -> &'static str {
            match self {
                Outcome::WatchInvalidated => "WATCH_INVALIDATED",
                Outcome::WatchOpen => "WATCH_OPEN",
                Outcome::Stop => "STOP",
                Outcome::Invalidated => "INVALIDATED",
                Outcome::Target => "TARGET",
                Outcome::Timeout => "TIMEOUT",
            }
        }
    }

    /// One setup's path after the judged bar.
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct Track {
        pub outcome: Outcome,
        /// Bars after the judged bar to the fill (0 = filled at the judged close).
        pub fill_after: Option<usize>,
        pub fill: Option<f64>,
        /// Exit price (filled outcomes).
        pub exit: Option<f64>,
        /// Bars after the judged bar to the end (exit or watch end).
        pub end_after: usize,
        /// Gross return of the trade, fraction.
        pub gross: Option<f64>,
        /// Result in R (R = fill − H).
        pub r: Option<f64>,
        /// Max favourable / adverse excursion while held, in R.
        pub mfe_r: Option<f64>,
        pub mae_r: Option<f64>,
    }

    /// Walks `after` (the bars after the judged one, oldest first, at most the horizon) under the
    /// hit's timing rule. Intraday fills and same-bar stop/target ambiguity resolve pessimistically.
    pub fn track(hit: &SetupHit, after: &[Ohlcv]) -> Track {
        let (e, x, h) = (hit.entry, hit.invalidation, hit.hard_stop);
        let x_break = |c: f64| c < x * (1.0 - X_BUFFER);
        let mut fill: Option<(usize, f64, bool)> = None; // (bars after, price, intraday)
        if hit.timing == Timing::AtClose || (hit.timing == Timing::CloseConfirm && hit.fired) {
            fill = Some((0, hit.close, false));
        }
        let mut i = 0;
        while fill.is_none() && i < after.len() {
            let b = after[i];
            let cap = e * (1.0 + CHASE_CAP);
            let filled = match hit.timing {
                Timing::LineCross | Timing::SignalBar | Timing::OpenRange => {
                    if hit.close >= e {
                        (b.low <= cap).then(|| b.open.min(cap))
                    } else if b.open >= e {
                        (b.open <= cap).then_some(b.open)
                    } else {
                        (b.high >= e).then_some(e)
                    }
                }
                Timing::LimitAtLine => (b.low <= e).then(|| b.open.min(e)),
                Timing::CloseConfirm => (b.close >= e && !x_break(b.close)).then_some(b.close),
                Timing::AtClose => None,
            };
            if let Some(p) = filled {
                fill = Some((i + 1, p, hit.timing != Timing::CloseConfirm));
                break;
            }
            if x_break(b.close) || b.low <= h {
                return Track {
                    outcome: Outcome::WatchInvalidated,
                    fill_after: None,
                    fill: None,
                    exit: None,
                    end_after: i + 1,
                    gross: None,
                    r: None,
                    mfe_r: None,
                    mae_r: None,
                };
            }
            i += 1;
        }
        let Some((at, p, intraday)) = fill else {
            return Track {
                outcome: Outcome::WatchOpen,
                fill_after: None,
                fill: None,
                exit: None,
                end_after: after.len(),
                gross: None,
                r: None,
                mfe_r: None,
                mae_r: None,
            };
        };
        let risk = p - h;
        if risk <= 0.0 {
            // Filled at or under the hard stop (a gap through it): out at the fill.
            return finish(Outcome::Stop, at, p, p, at, 1.0, 0.0, 0.0);
        }
        let target = p + TARGET_R * risk;
        let (mut mfe, mut mae) = (0.0f64, 0.0f64);
        // An intraday fill bar: only its stop matters (pessimistic), its close can invalidate.
        let start = if at == 0 { 0 } else { at - 1 };
        for (k, b) in after.iter().enumerate().skip(start) {
            let first = k == start && at > 0;
            if first && !intraday {
                continue; // filled at this bar's close
            }
            mfe = mfe.max((b.high - p) / risk);
            mae = mae.min((b.low - p) / risk);
            if !first && b.open <= h {
                return finish(Outcome::Stop, at, p, b.open, k + 1, risk, mfe, mae);
            }
            if b.low <= h {
                return finish(Outcome::Stop, at, p, h, k + 1, risk, mfe, mae);
            }
            if !first && b.high >= target {
                return finish(Outcome::Target, at, p, target, k + 1, risk, mfe, mae);
            }
            if x_break(b.close) {
                return finish(Outcome::Invalidated, at, p, b.close, k + 1, risk, mfe, mae);
            }
        }
        let last = after.last().map_or(p, |b| b.close);
        finish(Outcome::Timeout, at, p, last, after.len(), risk, mfe, mae)
    }

    #[allow(clippy::too_many_arguments)]
    fn finish(
        outcome: Outcome,
        at: usize,
        p: f64,
        exit: f64,
        end: usize,
        risk: f64,
        mfe: f64,
        mae: f64,
    ) -> Track {
        Track {
            outcome,
            fill_after: Some(at),
            fill: Some(p),
            exit: Some(exit),
            end_after: end,
            gross: Some(exit / p - 1.0),
            r: Some((exit - p) / risk),
            mfe_r: Some(mfe),
            mae_r: Some(mae),
        }
    }
}
