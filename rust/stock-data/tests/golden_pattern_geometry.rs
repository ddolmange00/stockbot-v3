//! The chart geometry of the two-line detectors (`screen::patterns::lines`)
//! is the lines their verdicts were judged on: each line evaluated at the
//! judged bar is, bit for bit, the level the verdict reports, and every touch
//! is a swing inside `[start, as_of]`.

use stock_data::screen::patterns::lines::{
    self, PatternGeometry, ascending_triangle, descending_triangle, falling_wedge, price_channel,
    symmetrical_triangle,
};
use stock_data::screen::pyf::Ohlcv;

fn bar(close: f64, spread: f64) -> Ohlcv {
    Ohlcv {
        open: close,
        high: close + spread,
        low: close - spread,
        close,
        volume: 1_000.0,
    }
}

/// `len` bars swinging around `mid(i)` with amplitude `amp(i)` and a
/// `period`-bar cycle.
fn wave(len: usize, period: f64, mid: impl Fn(f64) -> f64, amp: impl Fn(f64) -> f64) -> Vec<Ohlcv> {
    (0..len)
        .map(|i| {
            let x = i as f64;
            let close = mid(x) + amp(x) * (std::f64::consts::TAU * x / period).sin();
            bar(close, 0.4)
        })
        .collect()
}

fn check(g: &PatternGeometry, bars: &[Ohlcv], upper_now: f64, lower_now: f64) {
    assert_eq!(g.as_of, bars.len() - 1);
    assert_eq!(g.upper.at(g.as_of), upper_now);
    assert_eq!(g.lower.at(g.as_of), lower_now);
    assert!(!g.upper_touches.is_empty() && !g.lower_touches.is_empty());
    for &(i, _) in g.upper_touches.iter().chain(&g.lower_touches) {
        assert!(
            g.start <= i && i < g.as_of,
            "touch {i} outside [{}, {})",
            g.start,
            g.as_of
        );
    }
    let first = g
        .upper_touches
        .iter()
        .chain(&g.lower_touches)
        .map(|t| t.0)
        .min();
    assert_eq!(Some(g.start), first);
}

#[test]
fn a_converging_wave_is_a_symmetrical_triangle_on_its_own_lines() {
    let bars = wave(150, 14.0, |_| 100.0, |x| (24.0 - 0.15 * x).max(1.0));
    let (verdict, g) = symmetrical_triangle(&bars).expect("evaluated");
    assert!(verdict.is_symmetrical_triangle, "{:?}", verdict.reasons);
    assert!(g.upper.slope < 0.0 && g.lower.slope > 0.0);
    check(&g, &bars, verdict.upper_line_now, verdict.lower_line_now);
    assert_eq!(lines::detect_symmetrical_triangle(&bars), Some(verdict));
}

#[test]
fn wedge_and_channel_lines_are_their_verdict_levels() {
    let bars = wave(
        150,
        14.0,
        |x| 160.0 - 0.3 * x,
        |x| (24.0 - 0.12 * x).max(1.0),
    );
    let (verdict, g) = falling_wedge(&bars).expect("evaluated");
    check(&g, &bars, verdict.upper_line_now, verdict.lower_line_now);
    assert_eq!(lines::detect_falling_wedge(&bars), Some(verdict));

    let bars = wave(150, 14.0, |x| 80.0 + 0.2 * x, |_| 8.0);
    let (verdict, g) = price_channel(&bars).expect("evaluated");
    check(&g, &bars, verdict.upper_line_now, verdict.lower_line_now);
    assert_eq!(lines::detect_price_channel(&bars), Some(verdict));
}

#[test]
fn triangle_flat_and_sloped_lines_are_their_verdict_levels() {
    // An uptrend into a flat-topped base with rising lows (ascending), and
    // its mirror (descending); both need 151+ bars for the 150-bar average.
    let up = wave(
        260,
        14.0,
        |x| {
            if x < 130.0 {
                40.0 + 0.5 * x
            } else {
                105.0 + 0.04 * (x - 130.0)
            }
        },
        |x| {
            if x < 130.0 {
                3.0
            } else {
                (9.0 - 0.04 * (x - 130.0)).max(1.0)
            }
        },
    );
    let (verdict, g) = ascending_triangle(&up).expect("evaluated");
    assert_eq!(g.upper.slope, 0.0);
    check(&g, &up, verdict.resistance, verdict.support);
    assert_eq!(lines::detect_ascending_triangle(&up), Some(verdict));

    let down: Vec<Ohlcv> = up.iter().map(|b| bar(250.0 - b.close, 0.4)).collect();
    let (verdict, g) = descending_triangle(&down).expect("evaluated");
    assert_eq!(g.lower.slope, 0.0);
    check(&g, &down, verdict.resistance, verdict.support);
    assert_eq!(lines::detect_descending_triangle(&down), Some(verdict));
}
