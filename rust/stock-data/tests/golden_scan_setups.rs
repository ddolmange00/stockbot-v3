//! Scan setups ([R] measurement, `stock_data::screen::setups`): every hit carries
//! `H < X < E`, judges only its input's last bar, and `track` follows the
//! design's timing rules (fill, then the first of stop / target / close under X).

use stock_data::bar::Bar;
use stock_data::screen::pyf::Ohlcv;
use stock_data::screen::setups::{
    Archetype, Bucket, CHASE_CAP, Outcome, SetupHit, Timing, scan, track,
};
use stock_domain::numeric::{Fixed, Price};

const DAY_NS: i64 = 86_400_000_000_000;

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
