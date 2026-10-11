//! Scan setups ([R] measurement and, from rule `.3`, the runner's catalog,
//! `stock_data::screen::setups`): every hit carries `H < X < E`, judges only
//! its input's last bar, and `track` follows the design's timing rules (fill,
//! then the first of stop / target / close under X).
//!
//! Rule `.3` (`plan/impl/STR-31-setups.md` §0, §6, §7): the 32 pairs of `.2`
//! judge byte-identically — a frozen copy of the `.2` judge (`rule_2`, at the
//! end) is the oracle over every prefix of a seeded corpus; D3 needs a
//! downtrend and is exactly its definition; the geometry lies on the input
//! bars; a verdict is a function of its prefix alone.

use std::collections::BTreeMap;
use std::sync::LazyLock;

use stock_data::bar::{Bar, to_f64};
use stock_data::indicators::wilder_atr;
use stock_data::screen::patterns::daily;
use stock_data::screen::pyf::{self, Ohlcv};
use stock_data::screen::setups::{
    Archetype, BoxRole, Bucket, CHASE_CAP, GeometryHit, H_ATR, LineRole, OBSERVE_ONLY, Outcome,
    PivotLabel, READY_ATR, SETUP_RULE, SETUP_TIMINGS, SetupHit, Timing, X_BUFFER, scan,
    scan_with_geometry, track,
};
use stock_data::screen::trend_state::{TrendState, trend_state};
use stock_data::structure::breakout::{momentum_52w, rectangle};
use stock_data::structure::key_levels::{KeyLevelInputs, build_key_levels, ma_levels};
use stock_data::structure::level_map::KeyLevels;
use stock_data::structure::zones::{ZoneState, build_zones};
use stock_domain::numeric::{Fixed, Price};

const DAY_NS: i64 = 86_400_000_000_000;
const D3: &str = "D3_DOWNTREND_SUPPORT_LADDER";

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
    let hits = scan(&bars, &days);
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

// ── rule `.3` ────────────────────────────────────────────────────────────────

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

/// The corpus every rule-`.3` golden walks: the floor, D2 and E3 fixtures (each with its near
/// miss), the base above and 16 seeded walks of 330 bars.
static CORPUS: LazyLock<Vec<(Vec<Bar>, Vec<i32>)>> = LazyLock::new(|| {
    let mut corpus = vec![
        floor_after(200.0),
        floor_after(54.0),
        single_floor(&MA5_IN_ZONE),
        single_floor(&MA5_OVER_ZONE),
        capitulation_reclaim(4.0 * V),
        capitulation_reclaim(1.2 * V),
        series(&trend_then_base()),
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

/// A hit as both rules state it: codes, the five levels as bit patterns, `fired`, the bucket.
#[derive(Debug, PartialEq)]
struct Verdict {
    setup: &'static str,
    archetype: &'static str,
    playbook: &'static str,
    timing: &'static str,
    /// E, X, H, ATR, close.
    levels: [u64; 5],
    fired: bool,
    bucket: &'static str,
}

impl Verdict {
    fn of(h: &SetupHit) -> Verdict {
        Verdict {
            setup: h.setup,
            archetype: h.archetype.code(),
            playbook: h.playbook,
            timing: h.timing.code(),
            levels: [h.entry, h.invalidation, h.hard_stop, h.atr, h.close].map(f64::to_bits),
            fired: h.fired,
            bucket: h.bucket.code(),
        }
    }

    fn of_rule_2(h: &rule_2::SetupHit) -> Verdict {
        Verdict {
            setup: h.setup,
            archetype: h.archetype.code(),
            playbook: h.playbook,
            timing: h.timing.code(),
            levels: [h.entry, h.invalidation, h.hard_stop, h.atr, h.close].map(f64::to_bits),
            fired: h.fired,
            bucket: h.bucket.code(),
        }
    }
}

#[test]
fn rule_three_appends_d3_and_shapes_c5() {
    assert_eq!(SETUP_RULE, "scan-setups.2026-10-11.3");
    assert_eq!(SETUP_TIMINGS.len(), 33);
    assert_eq!(SETUP_TIMINGS[32], (D3, Timing::LimitAtLine));
    // The 32 pairs of `.2` keep their order and indices.
    let pairs_2: Vec<(&str, &str)> = rule_2::SETUP_TIMINGS
        .iter()
        .map(|(s, t)| (*s, t.code()))
        .collect();
    let pairs_3: Vec<(&str, &str)> = SETUP_TIMINGS[..32]
        .iter()
        .map(|(s, t)| (*s, t.code()))
        .collect();
    assert_eq!(pairs_3, pairs_2);
    assert!(rule_2::OBSERVE_ONLY.contains(&"C5_H2_PULLBACK"));
    assert!(!OBSERVE_ONLY.contains(&"C5_H2_PULLBACK"));
}

/// The setups rule `.3` changes on purpose, each with an empty `.2` output: D3 is new, and D2 and
/// E3 (both timings) could never fire in `.2` (the zones carried no key level; the CRR engine was
/// handed no trend reading) — zero rows in either market's measurement. Every other pair must
/// judge exactly as `.2` did.
const CHANGED_IN_RULE_3: [&str; 3] = [D3, "D2_CONFLUENCE_ZONE", "E3_CRR_RECLAIM"];

/// Over every prefix of the corpus, rule `.3` minus the setups it changes on purpose
/// ([`CHANGED_IN_RULE_3`]) states exactly what the frozen `.2` judge states — same hits, same
/// order, the same bits in every level.
#[test]
fn old_pairs_identical_to_rule_2() {
    let mut seen: BTreeMap<(&str, &str), usize> = BTreeMap::new();
    let mut judged = 0_usize;
    for (bars, days) in prefixes() {
        let now: Vec<Verdict> = scan(bars, days)
            .iter()
            .filter(|h| !CHANGED_IN_RULE_3.contains(&h.setup))
            .map(Verdict::of)
            .collect();
        let then: Vec<Verdict> = rule_2::scan(bars, days)
            .iter()
            .map(Verdict::of_rule_2)
            .collect();
        assert_eq!(now, then, "prefix of {} bars", bars.len());
        for v in &then {
            *seen.entry((v.setup, v.timing)).or_default() += 1;
        }
        judged += 1;
    }
    eprintln!("{judged} prefixes; pairs of `.2` hit: {seen:?}");
    // The oracle itself never states a changed setup.
    assert!(seen.keys().all(|(s, _)| !CHANGED_IN_RULE_3.contains(s)));
    // Not vacuous: the corpus reaches every unchanged pair (29: the 32 of `.2` but D2 and E3's
    // two).
    let unchanged = SETUP_TIMINGS
        .iter()
        .filter(|(s, _)| !CHANGED_IN_RULE_3.contains(s))
        .count();
    assert_eq!(unchanged, 29);
    assert_eq!(
        seen.len(),
        unchanged,
        "the corpus reaches only {} pairs: {seen:?}",
        seen.len()
    );
}

/// D3 needs the downtrend: the same floor, tested the same way, is D3 after a fall and the
/// uptrend's C4 after a rise — never D3.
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

    let hits = scan(&down, &down_days);
    let d3: Vec<&SetupHit> = hits.iter().filter(|h| h.setup == D3).collect();
    assert_eq!(d3.len(), 1, "{hits:#?}");
    let h = d3[0];
    assert_eq!(
        (h.archetype, h.playbook, h.timing, h.fired),
        (Archetype::Support, "S09", Timing::LimitAtLine, false)
    );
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
    // Its geometry: the zone's box from the floor, its member swings, the lines from the floor.
    let with = scan_with_geometry(&down, &down_days);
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

    // The same floor after a rise: an uptrend, so C4 — and no D3.
    let (up, up_days) = floor_after(54.0);
    let hits = scan(&up, &up_days);
    assert!(hits.iter().all(|h| h.setup != D3), "{hits:#?}");
    let c4 = hits
        .iter()
        .find(|h| h.setup == "C4_SUPPORT_ZONE")
        .expect("the floor in an uptrend is C4");
    assert_eq!(c4.invalidation, 99.0);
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

/// D3 by its definition (STR-31 §0), stated apart from the judge: in a downtrend (SMA50 < SMA200,
/// close < SMA200), the nearest ACTIVE support zone with at least two touches whose box the close
/// sits in or within 0.5 ATR above; `(E, X)` = its `(hi, lo)`, under the judge's common gates
/// (`H > 0`, `X < E`).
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
    let (e, x) = (to_f64(z.hi), to_f64(z.lo));
    (x - H_ATR * atr > 0.0 && x < e && c >= x * (1.0 - X_BUFFER)).then_some((e, x))
}

/// Over every prefix of the corpus D3 fires exactly when its definition holds, on the zone the
/// definition names.
#[test]
fn d3_matches_its_definition_on_the_corpus() {
    let mut fired = 0_usize;
    for (bars, days) in prefixes() {
        let got: Vec<(f64, f64)> = scan(bars, days)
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

/// D2 by its definition (rule `.3`), stated apart from the judge: in the pullback uptrend (SMA50
/// over SMA200, the close over SMA200), the nearest support zone whose box the close sits in or
/// within 0.5 ATR above — not a flipped one — whose sources span at least two families once
/// [`d2_key_levels`] are attached; `(E, X)` = its `(hi, lo)`, under the judge's common gates.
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
    let (e, x) = (to_f64(z.hi), to_f64(z.lo));
    (x - H_ATR * atr > 0.0 && x < e && c >= x * (1.0 - X_BUFFER)).then_some((e, x))
}

/// D2 fires where a support level of a second family meets the zone — here the 5-day average,
/// pinned in the box by four closes inside it — beside C4 on the same zone; the same zone and
/// last bar after four closes over the zone, with no level of another family within the zones'
/// tolerance, is C4 alone.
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
    let hits = scan(&bars, &days);
    let d2 = hits
        .iter()
        .find(|h| h.setup == "D2_CONFLUENCE_ZONE")
        .expect("D2");
    assert_eq!(
        (d2.archetype, d2.playbook, d2.timing, d2.fired),
        (Archetype::Support, "S03s", Timing::LimitAtLine, false)
    );
    assert_eq!((d2.entry, d2.invalidation), (to_f64(hi), to_f64(lo)));
    assert_eq!(d2.invalidation, 99.0);
    let c4 = hits
        .iter()
        .find(|h| h.setup == "C4_SUPPORT_ZONE")
        .expect("C4 beside it");
    assert_eq!(
        (c4.entry, c4.invalidation, c4.hard_stop, c4.bucket),
        (d2.entry, d2.invalidation, d2.hard_stop, d2.bucket)
    );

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
    let hits = scan(&bars, &days);
    assert!(
        hits.iter().all(|h| h.setup != "D2_CONFLUENCE_ZONE"),
        "{hits:#?}"
    );
    assert!(
        hits.iter().any(|h| h.setup == "C4_SUPPORT_ZONE"),
        "{hits:#?}"
    );
}

/// Over every prefix of the corpus D2 fires exactly when its definition holds, on the zone it
/// names — and always beside C4 on that zone (C4 is `.2`'s, unchanged).
#[test]
fn d2_matches_its_definition_on_the_corpus() {
    let mut fired = 0_usize;
    for (bars, days) in prefixes() {
        let hits = scan(bars, days);
        let got: Vec<(f64, f64)> = hits
            .iter()
            .filter(|h| h.setup == "D2_CONFLUENCE_ZONE")
            .map(|h| (h.entry, h.invalidation))
            .collect();
        let want: Vec<(f64, f64)> = d2_by_definition(bars, days).into_iter().collect();
        assert_eq!(got, want, "prefix of {} bars", bars.len());
        for &(e, x) in &got {
            assert!(
                hits.iter()
                    .any(|h| h.setup == "C4_SUPPORT_ZONE" && (h.entry, h.invalidation) == (e, x)),
                "D2 without its C4 at {} bars",
                bars.len()
            );
        }
        fired += got.len();
    }
    eprintln!("D2 fired on {fired} prefixes");
    assert!(fired >= 1, "the corpus never reaches D2");
}

/// E3 by its definition (rule `.3`), stated apart from the judge: the CRR engine's verdict with
/// the instrument's trend reading (`trend_state` = DOWNTREND, `daily::detect_crr`'s contract),
/// both timings — `X` = the 10-bar low, `E` = the reclaim level or the close if higher (T3), the
/// close (T6) — under the judge's common gates.
fn e3_by_definition(bars: &[Bar]) -> Vec<(Timing, f64, f64)> {
    let o = pyf::ohlcv_of(bars);
    let t = o.len() - 1;
    let Some(atr) = wilder_atr14(&o, t) else {
        return Vec::new();
    };
    let trend_down = trend_state(bars)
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
    // The engine's own readings first: a downtrend, and the CRR verdict on that trend.
    assert_eq!(trend_state(&bars), Ok(Some(TrendState::Downtrend)));
    let cr = daily::detect_crr(&pyf::ohlcv_of(&bars), Some(true)).expect("judged");
    assert!(cr.is_crr, "{cr:?}");
    assert_eq!(cr.reclaim_ref, 87.0);
    let t = bars.len() - 1;
    let x = (t - 9..=t)
        .map(|i| to_f64(bars[i].low()))
        .fold(f64::INFINITY, f64::min);
    let hits = scan(&bars, &days);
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
    let hits = scan(&bars, &days);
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
        let got: Vec<(Timing, f64, f64)> = scan(bars, days)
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
            let end = |role: LineRole| {
                geo.lines
                    .iter()
                    .find(|l| l.role == role)
                    .map(|l| (l.to.at, l.to.level))
            };
            assert_eq!(end(LineRole::Upper), Some((t, h.entry)), "{what}");
            assert_eq!(end(LineRole::Lower), Some((t, h.invalidation)), "{what}");
        }
        "B2_FLIP_RETEST" | "C4_SUPPORT_ZONE" | "D2_CONFLUENCE_ZONE" | D3 => {
            let zone: Vec<_> = geo
                .boxes
                .iter()
                .filter(|b| b.role == BoxRole::Zone)
                .collect();
            assert_eq!(zone.len(), 1, "{what}");
            assert_eq!(
                (zone[0].lo, zone[0].hi),
                (h.invalidation, h.entry),
                "{what}"
            );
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
        let with = scan_with_geometry(bars, days);
        let hits: Vec<&SetupHit> = with.iter().map(|g| &g.hit).collect();
        assert_eq!(hits, scan(bars, days).iter().collect::<Vec<_>>());
        for g in &with {
            check_geometry(g, bars);
            *checked.entry(g.hit.setup).or_default() += 1;
        }
    }
    eprintln!("geometry checked: {checked:?}");
    // Every setup's geometry is checked somewhere in the corpus.
    let codes: std::collections::BTreeSet<&str> = SETUP_TIMINGS.iter().map(|(s, _)| *s).collect();
    assert_eq!(
        checked
            .keys()
            .copied()
            .collect::<std::collections::BTreeSet<_>>(),
        codes
    );
}

/// Prefix determinism: a verdict — hits and geometry — on bar `k` is a function of `bars[..=k]`
/// alone. The prefix judged on its own (a fresh copy) and judged as the head of the full series
/// agree, and no anchor points past `k`.
#[test]
fn appending_bars_never_changes_a_past_verdict() {
    for (bars, days) in CORPUS.iter() {
        for k in (59..bars.len()).step_by(7) {
            let (head, head_days) = (bars[..=k].to_vec(), days[..=k].to_vec());
            let alone = scan_with_geometry(&head, &head_days);
            assert_eq!(
                alone,
                scan_with_geometry(&bars[..=k], &days[..=k]),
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

// ── the frozen rule `.2` judge ──────────────────────────────────────────────

/// `rust/stock-data/src/screen/setups.rs` at commit 8110d896 (rule `scan-setups.2026-10-04.2`),
/// verbatim but for `crate::` → `stock_data::` and its own test module dropped: the oracle
/// `old_pairs_identical_to_rule_2` holds rule `.3` to. Frozen — never edit it to make a test
/// pass; a deliberate change of an old pair is a new rule and a new oracle.
#[rustfmt::skip]
#[allow(unused, clippy::all)]
mod rule_2 {
    //! Scan setups — the [R]-lane expansion of the discovery screens
    //! (`docs/research/2026-10-04-scan-setups/README.md`): base archetypes × the
    //! setups that establish them × a per-setup entry timing. Research only: no
    //! runner, package or discovery policy reads this module.
    //!
    //! [`scan`] judges the **last** bar of its input (nothing after it is read) and
    //! returns every setup that holds there, each with its entry line `E`, its
    //! invalidation line `X` (the structural level that says the scenario is wrong —
    //! a setup without one is not emitted, STRATEGY §4-1), the hard stop
    //! `H = X − 0.5 ATR` and whether the setup is ready for the next session
    //! ([`Bucket::Ready`]) or only watched ([`Bucket::Watch`]). [`track`] then walks
    //! the bars after the judged one under the setup's timing rule (fill, then the
    //! first of hard stop / +2R target / confirmed close under `X` / horizon).
    //!
    //! Parameters are the originators' or public implementations' defaults (the
    //! design's §2 table); none is tuned here. Prices are the bars' tick values as
    //! `f64` (statistics, never sent as prices).

    use stock_data::bar::{Bar, to_f64};
    use stock_data::regime::adx;
    use stock_data::screen::patterns::{bases, daily, reversals};
    use stock_data::screen::pyf::{self, Kind, Ohlcv, SwingParams};
    use stock_data::structure::breakout::{RectangleState, momentum_52w_facts, rectangle_facts};
    use stock_data::structure::zones::{ZoneState, build_zones};

    /// The rule version of this module (bump on any change of a definition).
    pub const SETUP_RULE: &str = "scan-setups.2026-10-04.2";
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
    /// observed and accumulated, never a discovery candidate.
    pub const OBSERVE_ONLY: [&str; 1] = ["C5_H2_PULLBACK"];

    /// Every `(setup, timing)` pair [`scan`] can emit, in its order — the vocabulary a reader of the
    /// published facts (`plan/impl/IMP-50-DATA.md` §19) names them by. A new hit site adds its pair
    /// here (`tests::every_emitted_pair_is_listed` checks the source).
    pub const SETUP_TIMINGS: [(&str, Timing); 32] = [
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

    /// The latest confirmed swing low strictly under `below` within the last `look` bars.
    fn swing_low_under(s: &S, t: usize, below: f64, look: usize) -> Option<f64> {
        let from = t.saturating_sub(look);
        let sw = pyf::detect_swings(&s.b[from..t], &SwingParams::default());
        sw.iter()
            .rev()
            .filter(|w| w.kind == Kind::Low && w.price < below)
            .map(|w| w.price)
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

    /// Every setup holding on the last bar of `bars` (one scale, oldest first);
    /// `days` = each bar's session date (`Date32`), for the weekly setup.
    pub fn scan(bars: &[Bar], days: &[i32]) -> Vec<SetupHit> {
        let mut out = Vec::new();
        if bars.len() < 60 || days.len() != bars.len() {
            return out;
        }
        let ohlcv = pyf::ohlcv_of(bars);
        let s = S { b: &ohlcv };
        let t = s.n() - 1;
        let Some(atr) = s.atr(t) else { return out };
        let ctx = Ctx { t, c: s.c(t), atr };
        let mut push = |h: Option<SetupHit>| out.extend(h);
        use Archetype as A;
        use Timing as T;

        // ── A. breakout ──
        if let Ok(Some(f)) = momentum_52w_facts(bars, None) {
            let e = to_f64(f.high_52w);
            let x = s.min_l(t.saturating_sub(29), t);
            if f.is_breakout || (f.near_high && f.tight_base) {
                push(ctx.hit(
                    "A1_52W_HIGH",
                    A::Breakout,
                    "S04",
                    T::LineCross,
                    e,
                    x,
                    f.is_breakout,
                ));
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
            if boxed && (r.is_rectangle_breakout || r.state == RectangleState::NearTop) {
                push(ctx.hit(
                    "A2_BOX_BREAKOUT",
                    A::Breakout,
                    "S04",
                    T::LineCross,
                    top,
                    bottom,
                    r.is_rectangle_breakout,
                ));
            }
            // D1 box-bottom retest: inside the box, the close within READY_ATR over the floor.
            if boxed && r.state == RectangleState::InBox && ctx.c - bottom <= READY_ATR * atr {
                push(ctx.hit(
                    "D1_BOX_BOTTOM",
                    A::Support,
                    "S03s",
                    T::LimitAtLine,
                    bottom + 0.25 * atr,
                    bottom - 0.25 * atr,
                    false,
                ));
            }
        }
        if let Some(v) = bases::detect_cup_handle(&ohlcv)
            && (v.is_cup_handle || v.near_pivot)
        {
            push(ctx.hit(
                "A3_CUP_HANDLE",
                A::Breakout,
                "S04",
                T::LineCross,
                v.pivot_price,
                v.handle_low,
                v.is_cup_handle && ctx.c > v.pivot_price,
            ));
        }
        if let Some(v) = bases::detect_vcp(&ohlcv)
            && (v.is_vcp || v.near_pivot)
        {
            push(ctx.hit(
                "A3_VCP",
                A::Breakout,
                "S04",
                T::LineCross,
                v.pivot_price,
                v.base_low,
                ctx.c > v.pivot_price,
            ));
        }
        if let Some(v) = reversals::detect_double_bottom(&ohlcv)
            && (v.detected || v.near)
        {
            push(ctx.hit(
                "A3_DOUBLE_BOTTOM",
                A::Breakout,
                "S04",
                T::LineCross,
                v.resistance,
                v.support,
                ctx.c > v.resistance,
            ));
        }
        // A3 flat base: last 25 bars (5 weeks) within 15 %, after a ≥ 30 % rise into it.
        if t >= 25 + 60 {
            let (bh, bl) = (s.max_h(t - 24, t), s.min_l(t - 24, t));
            let prior_low = s.min_l(t - 24 - 60, t - 25);
            if bh > 0.0 && (bh - bl) / bh <= 0.15 && bh >= 1.30 * prior_low {
                let e = s.max_h(t - 24, t - 1).max(bl);
                push(ctx.hit(
                    "A3_FLAT_BASE",
                    A::Breakout,
                    "S04",
                    T::LineCross,
                    e,
                    bl,
                    ctx.c > e,
                ));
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
                push(ctx.hit(
                    "A4_TIGHT_AFTER_MOVE",
                    A::Breakout,
                    "S04",
                    T::LineCross,
                    e,
                    cl,
                    ctx.c > e,
                ));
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
                    // The design lists T2 and T3 for A5: both are measured, one row each.
                    push(ctx.hit(
                        "A5_HIGH_TIGHT_FLAG",
                        A::Breakout,
                        "S04",
                        T::LineCross,
                        hi,
                        flag_low,
                        ctx.c > hi,
                    ));
                    push(ctx.hit(
                        "A5_HIGH_TIGHT_FLAG",
                        A::Breakout,
                        "S04",
                        T::CloseConfirm,
                        hi,
                        flag_low,
                        ctx.c > hi,
                    ));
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
                    push(ctx.hit(code, A::Breakout, "S04", T::LineCross, e, x, ctx.c > e));
                }
            }
        }
        // A8 Weinstein stage 2 on weekly bars (ISO week = Monday-based Date32 bucket).
        if let Some(h) = weekly_stage2(&s, days, &ctx) {
            push(Some(h));
        }
        // A9 converging two-line pattern (relaxed geometry).
        if let Some(h) = converging_lines(&s, &ctx) {
            push(Some(h));
        }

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
                        push(ctx.hit(
                            "B1_PIVOT_RETEST",
                            A::Retest,
                            "S04",
                            T::LimitAtLine,
                            level,
                            x,
                            false,
                        ));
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
                if z.state == ZoneState::Flipped {
                    // B2: resistance turned support.
                    push(ctx.hit(
                        "B2_FLIP_RETEST",
                        A::Retest,
                        "S04",
                        T::LimitAtLine,
                        hi,
                        lo,
                        false,
                    ));
                } else if uptrend(&s, t) {
                    if z.families >= 2 {
                        // D2: confluence (≥ 2 source families) — the whipsaw band scaled into.
                        push(ctx.hit(
                            "D2_CONFLUENCE_ZONE",
                            A::Support,
                            "S03s",
                            T::LimitAtLine,
                            hi,
                            lo,
                            false,
                        ));
                    } else {
                        // C4: nearest support zone, three tranches from its top.
                        push(ctx.hit(
                            "C4_SUPPORT_ZONE",
                            A::Pullback,
                            "S03s",
                            T::LimitAtLine,
                            hi,
                            lo,
                            false,
                        ));
                    }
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
                push(ctx.hit(
                    "C1_HOLY_GRAIL",
                    A::Pullback,
                    "S06",
                    T::SignalBar,
                    s.h(t),
                    s.l(t),
                    true,
                ));
            }
        }
        // C2 EMA10/21 surfing pullback.
        if trend_ok(&s, t) {
            for (code_w, w) in [(10usize, 10usize), (21, 21)] {
                let Some(e) = s.ema_c(t, w) else { continue };
                if s.l(t) <= e + 0.25 * atr && ctx.c >= e - 0.25 * atr {
                    if let Some(x) = swing_low_under(&s, t, e, 60) {
                        let code = if code_w == 10 {
                            "C2_EMA10_PULLBACK"
                        } else {
                            "C2_EMA21_PULLBACK"
                        };
                        push(ctx.hit(code, A::Pullback, "S03s", T::LimitAtLine, e, x, false));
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
                && let Some(x) = swing_low_under(&s, t, m50, 120)
            {
                push(ctx.hit(
                    "C3_SMA50_FIRST_TOUCH",
                    A::Pullback,
                    "S03s",
                    T::LimitAtLine,
                    m50,
                    x,
                    false,
                ));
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
                    push(ctx.hit(
                        "C5_H2_PULLBACK",
                        A::Pullback,
                        "S03s",
                        T::SignalBar,
                        s.h(t),
                        x,
                        true,
                    ));
                }
            }
        }
        // C6 pullback after a money surge (S06).
        if let Some(daily::Outcome::Decided(m)) = daily::detect_momentum_pullback(&ohlcv, Some(0.0))
            && m.is_pullback
            && let Some(e) = m.sma_fast
        {
            push(ctx.hit(
                "C6_SURGE_PULLBACK",
                A::Pullback,
                "S06",
                T::LimitAtLine,
                e,
                m.surge_low,
                false,
            ));
        }

        // ── E. reversal ──
        if let Some(sp) = daily::detect_wyckoff_spring(&ohlcv)
            && sp.detected
        {
            let x = s.min_l(t.saturating_sub(4), t);
            push(ctx.hit(
                "E1_SPRING",
                A::Reversal,
                "S10",
                T::CloseConfirm,
                sp.support,
                x,
                ctx.c >= sp.support,
            ));
        }
        // E2 failed breakdown: a low under the prior 20-bar low within the last 2 bars, today's close back over it.
        if t > 25 {
            for k in [t - 1, t] {
                let support = s.min_l(k - 20, k - 1);
                if s.l(k) < support && ctx.c > support {
                    let x = s.min_l(k, t);
                    push(ctx.hit(
                        "E2_FAILED_BREAKDOWN",
                        A::Reversal,
                        "S10",
                        T::CloseConfirm,
                        support,
                        x,
                        true,
                    ));
                    break;
                }
            }
        }
        if let Some(cr) = daily::detect_crr(&ohlcv, None)
            && cr.is_crr
        {
            let x = s.min_l(t.saturating_sub(9), t);
            // The design lists T3 and T6 for E3: both are measured, one row each.
            push(ctx.hit(
                "E3_CRR_RECLAIM",
                A::Reversal,
                "S09",
                T::CloseConfirm,
                cr.reclaim_ref.max(ctx.c),
                x,
                ctx.c >= cr.reclaim_ref,
            ));
            push(ctx.hit(
                "E3_CRR_RECLAIM",
                A::Reversal,
                "S09",
                T::AtClose,
                ctx.c,
                x,
                true,
            ));
        }
        // E4 RSI(2) < 10 over SMA200 (Connors): fill at the close; X = the 5-bar low.
        if let (Some(r2), Some(m200)) = (s.rsi(t, 2), s.sma_c(t, 200))
            && r2 < 10.0
            && ctx.c > m200
        {
            let x = s.min_l(t.saturating_sub(4), t);
            if x < ctx.c {
                push(ctx.hit(
                    "E4_RSI2_OVERSOLD",
                    A::Reversal,
                    "S09",
                    T::AtClose,
                    ctx.c,
                    x,
                    true,
                ));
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
            push(ctx.hit(
                "F1_EPISODIC_PIVOT",
                A::Event,
                "S08",
                T::OpenRange,
                s.h(t),
                s.l(t),
                true,
            ));
        }
        if t > 21
            && let Some(k) = (t - 20..t).rev().find(|&k| ep(k))
        {
            let untouched = (k + 1..t).all(|i| s.ema_c(i, 20).is_some_and(|e| s.l(i) > e));
            for w in [10usize, 20] {
                let Some(e) = s.ema_c(t, w) else { continue };
                if untouched && s.l(t) <= e + 0.25 * atr && ctx.c >= e - 0.25 * atr {
                    push(ctx.hit(
                        "F2_POST_GAP_PULLBACK",
                        A::Event,
                        "S08",
                        T::LimitAtLine,
                        e,
                        s.l(k),
                        false,
                    ));
                    break;
                }
            }
        }
        if daily::detect_gapdown_reclaim(&ohlcv) == Some(true) {
            let x = s.min_l(t.saturating_sub(1), t);
            push(ctx.hit(
                "F3_GAPDOWN_RECLAIM",
                A::Event,
                "S07",
                T::AtClose,
                ctx.c,
                x,
                true,
            ));
        }
        out
    }

    /// A8: weekly bars from `days` (Monday-based week buckets; the current week so far included).
    fn weekly_stage2(s: &S, days: &[i32], ctx: &Ctx) -> Option<SetupHit> {
        // Date32 day 0 = 1970-01-01, a Thursday: Monday-based week = (d + 3).div_euclid(7).
        let mut weeks: Vec<(i32, f64, f64, f64)> = Vec::new(); // (week, high, low, close)
        for (i, d) in days.iter().enumerate() {
            let w = (d + 3).div_euclid(7);
            match weeks.last_mut() {
                Some(last) if last.0 == w => {
                    last.1 = last.1.max(s.h(i));
                    last.2 = last.2.min(s.l(i));
                    last.3 = s.c(i);
                }
                _ => weeks.push((w, s.h(i), s.l(i), s.c(i))),
            }
        }
        let n = weeks.len();
        if n < 30 + 26 + 4 {
            return None;
        }
        let ma = |end: usize| weeks[end + 1 - 30..=end].iter().map(|w| w.3).sum::<f64>() / 30.0;
        let (m, m_prev) = (ma(n - 1), ma(n - 5));
        let close = weeks[n - 1].3;
        if !(close > m && m > m_prev) {
            return None;
        }
        // The base = the 25 weeks before the last two, so last week's close can be judged against it.
        let base_hi = weeks[n - 27..n - 2]
            .iter()
            .map(|w| w.1)
            .fold(f64::NEG_INFINITY, f64::max);
        // A breakout counts in the week it crosses; a stock already past the base is not this setup.
        let crossed = close > base_hi;
        if crossed && weeks[n - 2].3 > base_hi {
            return None;
        }
        // Approaching: within 3 daily ATR under the base high.
        if !crossed && base_hi - close > 3.0 * ctx.atr {
            return None;
        }
        ctx.hit(
            "A8_STAGE2_WEEKLY",
            Archetype::Breakout,
            "S04",
            Timing::CloseConfirm,
            base_hi,
            m,
            crossed,
        )
    }

    /// A9: two lines through the last 2–3 confirmed swing highs and lows (ordinary least squares),
    /// converging (end width ≤ 0.8 × start width), each pivot within 0.5 ATR of its line, at most one
    /// close outside the band (by more than 0.25 ATR) between the first pivot and the judged bar.
    fn converging_lines(s: &S, ctx: &Ctx) -> Option<SetupHit> {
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
            return None;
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
            return None;
        }
        let tol = 0.5 * ctx.atr;
        if hs.iter().any(|p| (p.1 - up(p.0)).abs() > tol)
            || ls.iter().any(|p| (p.1 - lo(p.0)).abs() > tol)
        {
            return None;
        }
        let outside = (start as usize..t)
            .filter(|&i| {
                let x = i as f64;
                s.c(i) > up(x) + 0.25 * ctx.atr || s.c(i) < lo(x) - 0.25 * ctx.atr
            })
            .count();
        if outside > 1 {
            return None;
        }
        ctx.hit(
            "A9_CONVERGING_LINES",
            Archetype::Breakout,
            "S04",
            Timing::LineCross,
            up(now),
            lo(now),
            ctx.c > up(now),
        )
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
