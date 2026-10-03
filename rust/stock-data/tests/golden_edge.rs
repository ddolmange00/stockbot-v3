//! MEA-16 edge events and frequency statistics (`stock_data::edge`).
//!
//! 1. **Hand calculation** — the zone engine's 68-bar fixture (zigzag traced
//!    in `golden_zones.rs`): every zone retest, its condition, target and
//!    label (HIT / FAIL / CENSORED at the series end) as derived by hand; a
//!    zero-volume bar censors a window.
//! 2. **Point in time** — the events of every prefix are the whole series'
//!    events known by then: resolved labels identical, a window the prefix
//!    cannot finish is censored, never guessed.
//! 3. **Statistics** — Wilson interval against published values and the
//!    algebraically independent form; the minimum-sample rule; the effective
//!    sample of clustered events; halves, years, recent window; type-7
//!    quartiles; determinism and input-order invariance.
//! 4. **Segments** — the price-break and calendar-gap cuts.

use stock_data::bar::Bar;
use stock_data::edge::events::{
    CensorReason, EdgeCondition, EdgeEvent, EdgeKind, Outcome, overlap_clusters, segment_events,
    zone_retests,
};
use stock_data::edge::segments::{Segment, is_series_break, series_segments};
use stock_data::edge::stats::{
    EdgeSummary, Observation, SampleStatus, estimate, quartiles, recent_cutoff, summarize,
    wilson_interval, year_of,
};
use stock_data::indicators::wilder_atr;
use stock_data::structure::fvg::Bias;
use stock_domain::numeric::{Fixed, Price};

const DAY_NS: i64 = 86_400_000_000_000;

fn px(raw: i64) -> Price {
    Fixed::new(raw, 0).unwrap()
}

/// `golden_zones.rs` bar rule: open = previous close; a down bar has high =
/// open + 1, low = close − 2; an up bar high = close + 1, low = open; the
/// first bar is `[c − 1, c + 1]`.
fn bars_from(closes: &[i64]) -> Vec<Bar> {
    let mut out = Vec::with_capacity(closes.len());
    for (i, &c) in closes.iter().enumerate() {
        let o = if i == 0 { c } else { closes[i - 1] };
        let (h, l) = if i == 0 {
            (c + 1, c - 1)
        } else if c < o {
            (o + 1, c - 2)
        } else {
            (c + 1, o)
        };
        out.push(Bar::new(i as i64 * DAY_NS, px(o), px(h), px(l), px(c), 1_000).unwrap());
    }
    out
}

fn ramp(out: &mut Vec<i64>, to: i64, step: i64) {
    let mut c = *out.last().unwrap();
    while c != to {
        c += step;
        out.push(c);
    }
}

/// The 68-bar zone fixture (`golden_zones.rs`): zone 0 = resistance
/// `[1000, 1001]` confirmed @4, zone 1 = support `[898, 898 + w]` confirmed
/// @14 (broken by the close 890 @43), zone 2 = resistance below 961 confirmed
/// @40, zone 3 = support at 848 confirmed @56.
fn fixture() -> Vec<Bar> {
    let mut c = vec![1000];
    ramp(&mut c, 900, -10);
    ramp(&mut c, 1000, 10);
    ramp(&mut c, 900, -10);
    ramp(&mut c, 960, 10);
    ramp(&mut c, 870, -10);
    c.extend([880, 890, 897, 880]);
    ramp(&mut c, 850, -10);
    ramp(&mut c, 1000, 10);
    assert_eq!(c.len(), 68);
    bars_from(&c)
}

/// `⌈ATR(bars[..=at])⌉` — the target reach of an event whose bar is `at + 1`.
fn reach(bars: &[Bar], at: usize) -> i64 {
    wilder_atr(&bars[..=at], 14).unwrap().unwrap().stat().ceil() as i64
}

fn zone_events(events: &[EdgeEvent]) -> Vec<&EdgeEvent> {
    events
        .iter()
        .filter(|e| e.kind == EdgeKind::ZoneRetest)
        .collect()
}

#[test]
fn hand_fixture_zone_retests_and_labels() {
    let bars = fixture();
    let edge = segment_events(&bars, CensorReason::SeriesEnd, None).unwrap();
    let z = &edge.zones.zones;
    assert_eq!(z.len(), 4);
    let w1 = z[1].hi.raw() - 898;
    assert_eq!(z[1].lo, px(898));

    let got: Vec<(usize, usize, Bias, EdgeCondition, Outcome, Option<usize>)> =
        zone_events(&edge.events)
            .iter()
            .map(|e| {
                (
                    e.anchor,
                    e.idx,
                    e.side,
                    e.condition,
                    e.outcome,
                    e.resolved_idx,
                )
            })
            .collect();
    // Zone 0 (resistance [1000, 1001]): touched again @20 (bar 19 high 991);
    // ATR₁₉ ≈ 11.6 (nine up bars of true range 11 pull it under 12), so the
    // target is 1000 − 12 = 988 — bar 21's low (close 990 − 2).
    // Zone 1 (support): retest 1 @30 (bar 29 low 908 > hi), up to hi + ⌈ATR₂₉⌉
    // on bar 32 (high 921); retest 2 @42 (bar 41 low 908), close 890 < 898 @43.
    // Zone 2 (resistance under 961): retest @63, close 970 above it @64.
    // Zone 0 again @67 (bar 66 high 991): the window runs past the series.
    assert_eq!(
        got,
        vec![
            (
                0,
                20,
                Bias::Bear,
                EdgeCondition::First,
                Outcome::Hit,
                Some(21)
            ),
            (
                1,
                30,
                Bias::Bull,
                EdgeCondition::First,
                Outcome::Hit,
                Some(32)
            ),
            (
                1,
                42,
                Bias::Bull,
                EdgeCondition::Repeat,
                Outcome::Fail,
                Some(43)
            ),
            (
                2,
                63,
                Bias::Bear,
                EdgeCondition::First,
                Outcome::Fail,
                Some(64)
            ),
            (
                0,
                67,
                Bias::Bear,
                EdgeCondition::Repeat,
                Outcome::Censored,
                None
            ),
        ],
        "{:#?}",
        zone_events(&edge.events)
    );
    let e = zone_events(&edge.events);
    // Targets: zone edge ± ⌈1 ATR⌉ of the bar before the touch.
    assert_eq!(reach(&bars, 19), 12);
    assert_eq!(e[0].target, px(1000 - reach(&bars, 19)));
    assert_eq!(e[1].target, px(898 + w1 + reach(&bars, 29)));
    assert!(
        921 >= e[1].target.raw() && 911 < e[1].target.raw(),
        "bar 31 high 911 must not reach it"
    );
    assert_eq!(e[2].invalidation, Some(px(898)));
    // Reference = the first price inside the box: min(hi, open) for support.
    assert_eq!(e[1].reference, px((898 + w1).min(910)));
    assert_eq!(e[0].reference, px(1000));
    // Bars to outcome and the censoring reason.
    assert_eq!(e[0].bars_to_outcome, Some(1));
    assert_eq!(e[2].bars_to_outcome, Some(1));
    assert_eq!(e[4].censor, Some(CensorReason::SeriesEnd));
    assert_eq!((e[4].label_from, e[4].window_end), (67, 76));
    // MFE/MAE in ATRs from the reference: retest 2's adverse move is to the
    // low of bar 43 (888), its favourable only the touch bar's close (900).
    let atr41 = wilder_atr(&bars[..=41], 14).unwrap().unwrap().stat();
    let r = e[2].reference.raw();
    assert!((e[2].mae_atr.unwrap() - (r - 888) as f64 / atr41).abs() < 1e-12);
    assert!((e[2].mfe_atr.unwrap() - (901 - r) as f64 / atr41).abs() < 1e-12);

    // The live-condition helper agrees with the events: zone 1 is broken
    // (no live condition), zone 0 has a retest under way (its second).
    let z1 = zone_retests(&z[1], &bars);
    assert_eq!(
        (z1.retests.clone(), z1.broken_idx),
        (vec![30, 42], Some(43))
    );
    assert_eq!(z1.live_condition(), None);
    let z0 = zone_retests(&z[0], &bars);
    assert!(z0.touching_now);
    assert_eq!(z0.live_condition(), Some((EdgeCondition::Repeat, 2)));
    let z3 = zone_retests(&z[3], &bars);
    assert_eq!(z3.live_condition(), Some((EdgeCondition::First, 1)));
}

#[test]
fn zero_volume_bar_censors_and_tail_reason_is_kept() {
    let mut bars = fixture();
    // Bar 31 (inside retest 1's window, before its resolution @32) with no volume.
    let b = bars[31];
    bars[31] = Bar::new(b.ts_ns(), b.open(), b.high(), b.low(), b.close(), 0).unwrap();
    let edge = segment_events(&bars, CensorReason::PriceBreak, None).unwrap();
    let e = zone_events(&edge.events);
    let retest = e.iter().find(|e| e.idx == 30).unwrap();
    assert_eq!(retest.outcome, Outcome::Censored);
    assert_eq!(retest.censor, Some(CensorReason::ZeroVolume));
    // The window past the segment carries the segment's own tail reason.
    let last = e.iter().find(|e| e.idx == 67).unwrap();
    assert_eq!(last.censor, Some(CensorReason::PriceBreak));
    // A touch on a zero-volume bar is no event.
    let b = bars[42];
    bars[42] = Bar::new(b.ts_ns(), b.open(), b.high(), b.low(), b.close(), 0).unwrap();
    let edge = segment_events(&bars, CensorReason::SeriesEnd, None).unwrap();
    assert!(zone_events(&edge.events).iter().all(|e| e.idx != 42));
}

/// A deterministic pseudo-random walk (LCG), positive prices, scale 0.
fn walk(n: usize, seed: u64) -> Vec<Bar> {
    let mut state = seed;
    let mut next = || {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (state >> 33) as i64
    };
    let mut close = 10_000i64;
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let open = close;
        let step = next() % 401 - 200;
        close = (close + step).max(1_000);
        let hi = open.max(close) + next() % 120;
        let lo = (open.min(close) - next() % 120).max(1);
        out.push(
            Bar::new(
                i as i64 * DAY_NS,
                px(open),
                px(hi),
                px(lo),
                px(close),
                1 + next() % 5_000,
            )
            .unwrap(),
        );
    }
    out
}

/// The event's fields fixed when it happens (no label).
fn identity(
    e: &EdgeEvent,
) -> (
    EdgeKind,
    &'static str,
    EdgeCondition,
    usize,
    usize,
    u32,
    usize,
    Price,
    Price,
) {
    (
        e.kind,
        e.side.code(),
        e.condition,
        e.anchor,
        e.anchor_confirmed_idx,
        e.ordinal,
        e.idx,
        e.reference,
        e.target,
    )
}

#[test]
fn prefixes_never_see_the_future() {
    for bars in [fixture(), walk(260, 7), walk(260, 99)] {
        let full = segment_events(&bars, CensorReason::SeriesEnd, None)
            .unwrap()
            .events;
        assert!(!full.is_empty());
        for k in 20..bars.len() {
            let part = segment_events(&bars[..=k], CensorReason::SeriesEnd, None)
                .unwrap()
                .events;
            for e in &part {
                assert!(e.idx <= k);
                // Its identity exists in the full run.
                let twin = full
                    .iter()
                    .find(|f| identity(f) == identity(e))
                    .unwrap_or_else(|| panic!("prefix {k} invented {e:#?}"));
                if e.outcome == Outcome::Censored && e.censor == Some(CensorReason::SeriesEnd) {
                    // Not finished by k: the full label resolves after k.
                    assert!(
                        twin.resolved_idx.is_none_or(|r| r > k)
                            || twin.outcome == Outcome::Censored
                    );
                    assert!(e.window_end > k);
                } else {
                    assert_eq!(e, twin, "prefix {k}");
                }
            }
            // Every full event resolved by k is in the prefix, identical.
            for f in full
                .iter()
                .filter(|f| f.resolved_idx.is_some_and(|r| r <= k))
            {
                assert!(part.contains(f), "prefix {k} lost {f:#?}");
            }
        }
    }
}

#[test]
fn deterministic() {
    let bars = walk(400, 3);
    let a = segment_events(&bars, CensorReason::SeriesEnd, None)
        .unwrap()
        .events;
    let b = segment_events(&bars, CensorReason::SeriesEnd, None)
        .unwrap()
        .events;
    assert_eq!(a, b);
    for kind in EdgeKind::ALL {
        assert!(a.iter().any(|e| e.kind == kind), "walk has no {kind:?}");
    }
    let obs: Vec<Observation> = a
        .iter()
        .enumerate()
        .map(|(i, e)| Observation {
            outcome: e.outcome,
            censor: e.censor,
            day: i32::try_from(e.idx).unwrap(),
            cluster: (i / 3) as u64,
            cross_cluster: None,
            bars_to_outcome: e.bars_to_outcome,
            mfe_atr: e.mfe_atr,
            mae_atr: e.mae_atr,
        })
        .collect();
    let s1 = summarize(&obs, Some(100));
    let mut reversed = obs.clone();
    reversed.reverse();
    let s2 = summarize(&reversed, Some(100));
    assert_eq!(s1, s2, "input order must not change the summary");
}

#[test]
fn overlap_clusters_join_shared_anchors_and_windows() {
    let base = segment_events(&fixture(), CensorReason::SeriesEnd, None)
        .unwrap()
        .events;
    let mut e = base[0];
    let mut mk = |anchor: usize, from: usize, to: usize| {
        e.anchor = anchor;
        e.label_from = from;
        e.idx = from;
        e.window_end = to;
        e
    };
    let list = [
        mk(1, 0, 9),
        mk(2, 5, 14),
        mk(3, 20, 29),
        mk(1, 40, 49),
        mk(4, 60, 69),
    ];
    let refs: Vec<&EdgeEvent> = list.iter().collect();
    // 0–1 overlap; 3 shares anchor 1 with 0; 2 and 4 alone.
    assert_eq!(overlap_clusters(&refs), vec![0, 0, 1, 0, 2]);
}

// ── statistics ──────────────────────────────────────────────────────────────

/// Wilson bounds in the independent closed form
/// `(2np + z² ∓ z √(z² + 4np(1 − p))) / (2(n + z²))`.
fn wilson_closed(k: f64, n: f64, z: f64) -> (f64, f64) {
    let p = k / n;
    let root = z * (z * z + 4.0 * n * p * (1.0 - p)).sqrt();
    let d = 2.0 * (n + z * z);
    (
        (2.0 * n * p + z * z - root) / d,
        (2.0 * n * p + z * z + root) / d,
    )
}

#[test]
fn wilson_matches_published_values_and_the_closed_form() {
    // Newcombe (1998), Stat. Med. 17:857, Table I, method 3 (score, z = 1.96).
    for (k, n, lo, hi) in [
        (81.0, 263.0, 0.2553, 0.3662),
        (15.0, 148.0, 0.0624, 0.1605),
        (0.0, 20.0, 0.0, 0.1611),
        (1.0, 29.0, 0.0061, 0.1718),
    ] {
        let (a, b) = wilson_interval(k, n, 1.96).unwrap();
        assert!(
            (a - lo).abs() < 5e-5 && (b - hi).abs() < 5e-5,
            "{k}/{n}: {a} {b}"
        );
    }
    for (k, n) in [(28.0, 41.0), (7.0, 7.0), (3.0, 12.5), (0.0, 1.0)] {
        let (a, b) = wilson_interval(k, n, 1.959_963_984_540_054).unwrap();
        let (c, d) = wilson_closed(k, n, 1.959_963_984_540_054);
        assert!((a - c.max(0.0)).abs() < 1e-12 && (b - d.min(1.0)).abs() < 1e-12);
    }
    assert_eq!(wilson_interval(1.0, 0.0, 1.96), None);
    assert_eq!(wilson_interval(3.0, 2.0, 1.96), None);
}

fn obs(hit: bool, day: i32, cluster: u64) -> Observation {
    Observation {
        outcome: if hit { Outcome::Hit } else { Outcome::Fail },
        censor: None,
        day,
        cluster,
        cross_cluster: None,
        bars_to_outcome: Some(1),
        mfe_atr: None,
        mae_atr: None,
    }
}

#[test]
fn minimum_sample_rule() {
    // Independent events (one cluster each): n_eff = n exactly.
    let make = |n: usize| -> Vec<Observation> {
        (0..n)
            .map(|i| obs(i % 3 != 0, i as i32, i as u64))
            .collect()
    };
    for (n, status) in [
        (9, SampleStatus::NoEstimate),
        (10, SampleStatus::LowSample),
        (29, SampleStatus::LowSample),
        (30, SampleStatus::Ok),
    ] {
        let v = make(n);
        let refs: Vec<&Observation> = v.iter().collect();
        let est = estimate(&refs);
        assert_eq!(est.n_eff, Some(n as f64), "n {n}");
        assert_eq!(est.status, status, "n {n}");
        assert_eq!(est.rate.is_some(), status != SampleStatus::NoEstimate);
        assert_eq!(est.ci_lo.is_some(), est.rate.is_some());
        if let (Some(p), Some(lo), Some(hi)) = (est.rate, est.ci_lo, est.ci_hi) {
            let (a, b) = wilson_closed(est.hits as f64, n as f64, 1.959_963_984_540_054);
            assert!((lo - a).abs() < 1e-12 && (hi - b).abs() < 1e-12);
            assert!(lo <= p && p <= hi);
        }
    }
    // Ambiguous and censored events never enter the denominator.
    let mut v = make(12);
    v.push(Observation {
        outcome: Outcome::Ambiguous,
        ..obs(true, 50, 50)
    });
    v.push(Observation {
        outcome: Outcome::Censored,
        censor: Some(CensorReason::SeriesEnd),
        ..obs(true, 51, 51)
    });
    let s = summarize(&v, None);
    assert_eq!(
        (s.events, s.overall.n, s.ambiguous, s.censored),
        (14, 12, 1, 1)
    );
    assert_eq!(s.censored_by, [1, 0, 0, 0]);
}

#[test]
fn clustered_events_shrink_the_effective_sample() {
    // Two clusters of ten identical outcomes: p = 0.5, V = 2·5²/20² → n_eff 2.
    let mut v: Vec<Observation> = (0..10).map(|i| obs(true, i, 1)).collect();
    v.extend((0..10).map(|i| obs(false, i, 2)));
    let refs: Vec<&Observation> = v.iter().collect();
    let est = estimate(&refs);
    assert_eq!(est.n, 20);
    assert!((est.n_eff.unwrap() - 2.0).abs() < 1e-12);
    assert_eq!(est.status, SampleStatus::NoEstimate);
    assert_eq!(est.rate, None);
    // p = 1: the variance is silent, n_eff = the cluster count.
    let all: Vec<Observation> = (0..40).map(|i| obs(true, i, (i / 4) as u64)).collect();
    let refs: Vec<&Observation> = all.iter().collect();
    assert_eq!(estimate(&refs).n_eff, Some(10.0));
    // Two-way: forty instruments, all reacting the same way on four days.
    let cross: Vec<Observation> = (0..40)
        .map(|i| Observation {
            cross_cluster: Some((i % 4) as u64),
            ..obs(i % 4 < 2, i % 4, i as u64)
        })
        .collect();
    let refs: Vec<&Observation> = cross.iter().collect();
    let est = estimate(&refs);
    // V_b = 4·(10·0.5)²/40² = 0.0625 dominates → n_eff = 0.25 / 0.0625 = 4.
    assert!((est.n_eff.unwrap() - 4.0).abs() < 1e-12, "{est:?}");
}

#[test]
fn halves_years_recent_and_quartiles() {
    // 2023: 20 hits; 2024: 20 fails.
    let d2023 = 19_358; // 2023-01-01
    let d2024 = 19_723; // 2024-01-01
    assert_eq!((year_of(d2023), year_of(d2024)), (Some(2023), Some(2024)));
    let mut v: Vec<Observation> = (0..20).map(|i| obs(true, d2023 + i, i as u64)).collect();
    v.extend((0..20).map(|i| obs(false, d2024 + i, 100 + i as u64)));
    let s: EdgeSummary = summarize(&v, Some(d2024 + 10));
    assert_eq!((s.halves[0].hits, s.halves[1].hits), (20, 0));
    assert_eq!(s.stable, Some(false));
    assert_eq!(
        s.years
            .iter()
            .map(|y| (y.year, y.estimate.n, y.estimate.hits))
            .collect::<Vec<_>>(),
        vec![(2023, 20, 20), (2024, 20, 0)]
    );
    let recent = s.recent.unwrap();
    assert_eq!((recent.n, recent.hits), (10, 0));
    assert_eq!(s.overall.rate, Some(0.5));
    assert_eq!((s.first_day, s.last_day), (Some(d2023), Some(d2024 + 19)));
    // Same rate in both halves → stable.
    let even: Vec<Observation> = (0..40).map(|i| obs(i % 2 == 0, i, i as u64)).collect();
    assert_eq!(summarize(&even, None).stable, Some(true));
    // Too few for halves → no stability verdict.
    let few: Vec<Observation> = (0..12).map(|i| obs(i % 2 == 0, i, i as u64)).collect();
    assert_eq!(summarize(&few, None).stable, None);

    let q = quartiles([4.0, 1.0, 3.0, 2.0]).unwrap();
    assert_eq!((q.p25, q.p50, q.p75), (1.75, 2.5, 3.25));
    assert_eq!(quartiles([f64::NAN]), None);

    assert_eq!(recent_cutoff(0..249), None);
    assert_eq!(recent_cutoff((0..300).chain(0..300)), Some(50));
}

// ── segments ────────────────────────────────────────────────────────────────

#[test]
fn segments_cut_at_price_breaks_and_calendar_gaps() {
    // A KR session on 2020-03-02 (UTC 00:00 = the 09:00 KST open), ±30 %.
    let kr_2020 = kst_open(2020, 3, 2);
    assert!(!is_series_break(true, kr_2020, 10_000.0, 13_000.0, false));
    assert!(is_series_break(true, kr_2020, 10_000.0, 13_100.0, false));
    assert!(!is_series_break(true, kr_2020, 10_000.0, 7_000.0, false));
    assert!(is_series_break(true, kr_2020, 10_000.0, 5_000.0, false));
    assert!(!is_series_break(false, kr_2020, 100.0, 56.0, false));
    assert!(is_series_break(false, kr_2020, 100.0, 55.0, false));
    assert!(!is_series_break(false, kr_2020, 100.0, 179.0, false));
    assert!(is_series_break(false, kr_2020, 100.0, 180.0, false));
    assert!(is_series_break(false, kr_2020, f64::NAN, 1.0, false));
    assert!(is_series_break(true, kr_2020, 0.0, 1.0, false));

    let mk = |day: i64, c: i64| Bar::new(day * DAY_NS, px(c), px(c), px(c), px(c), 1).unwrap();
    let bars = vec![
        mk(0, 100),
        mk(1, 101),
        mk(2, 50),
        mk(3, 51),
        mk(40, 52),
        mk(41, 53),
    ];
    assert_eq!(
        series_segments(&bars, true, 20),
        vec![
            Segment {
                start: 0,
                end: 2,
                tail: CensorReason::PriceBreak
            },
            Segment {
                start: 2,
                end: 4,
                tail: CensorReason::CalendarGap
            },
            Segment {
                start: 4,
                end: 6,
                tail: CensorReason::SeriesEnd
            },
        ]
    );
    assert!(series_segments(&[], true, 20).is_empty());
}

/// UTC ns of 00:00 UTC on a date = the 09:00 KST open of that KR session.
fn kst_open(y: i32, m: u32, d: u32) -> i64 {
    chrono::NaiveDate::from_ymd_opt(y, m, d)
        .unwrap()
        .and_hms_opt(0, 0, 0)
        .unwrap()
        .and_utc()
        .timestamp_nanos_opt()
        .unwrap()
}

#[test]
fn kr_break_reads_the_limit_in_force_that_session() {
    // ±15 % until 2015-06-12, ±30 % from 2015-06-15 (KOSPI and KOSDAQ together).
    let before = kst_open(2015, 6, 12);
    let after = kst_open(2015, 6, 15);
    assert!(!is_series_break(true, before, 10_000.0, 11_500.0, false));
    assert!(is_series_break(true, before, 10_000.0, 12_000.0, false));
    assert!(is_series_break(true, before, 10_000.0, 8_000.0, false));
    assert!(!is_series_break(true, after, 10_000.0, 12_000.0, false));
    assert!(!is_series_break(true, after, 10_000.0, 8_000.0, false));
    // A 20 % bonus issue (ratio 1 / 1.2) is invisible to a flat ±30 % test but
    // no 2012 session produces it.
    assert!(is_series_break(
        true,
        kst_open(2012, 3, 5),
        12_000.0,
        10_000.0,
        false
    ));
}

#[test]
fn kr_break_allows_the_rounding_stored_data_carries_and_nothing_more() {
    let day = kst_open(2025, 3, 18);
    // Migrated (back-adjusted, whole-won) history: 1,599 → 2,079 is 0.3 won over
    // +30 % (lake 2026-10-04, 008970) and 1,403 → 1,825 is 1.1 won over.
    assert!(!is_series_break(true, day, 1_599.0, 2_079.0, false));
    assert!(!is_series_break(true, day, 1_403.0, 1_825.0, false));
    // Two won over at 1,500 is beyond the rounding slack.
    assert!(is_series_break(true, day, 1_500.0, 1_952.0, false));
    // A 3 → 2 liquidation print stays a break: the slack is capped at 0.1 % of
    // the previous close, a fraction of a won here.
    assert!(is_series_break(true, day, 3.0, 2.0, false));
    assert!(is_series_break(true, day, 202.0, 140.0, false));
    // A re-based pair (ex-rights day): the reference price sits on the tick
    // grid, so one tick of the reference is allowed on top. Prev 10,003 (tick
    // 10): 10,003 × 1.3 = 13,003.9; 13,010 is inside only when re-based.
    assert!(is_series_break(true, day, 10_003.0, 13_010.0, false));
    assert!(!is_series_break(true, day, 10_003.0, 13_010.0, true));
    assert!(is_series_break(true, day, 10_003.0, 13_030.0, true));
}
