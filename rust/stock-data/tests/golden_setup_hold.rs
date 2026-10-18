//! Golden (`plan/impl/STR-31-setups.md` v1.15-b §4 'T4 entry hold', rule
//! `setup-hold.2026-10-19.1`): the bar half of the T4 entry hold,
//! `stock_data::structure::setup_entry::hold_pressure`, as a truth table — a
//! pressure bar (three falling closes in the approach zone, above `X`), a
//! release bar (a close over the previous high, or a rising bar without a new
//! low), the last pressure wins, malformed input is an `Err`.

use stock_data::bar::Bar;
use stock_data::structure::setup_entry::{SETUP_HOLD_RULE, Scenario, hold_pressure};
use stock_domain::numeric::{Fixed, Price};

const MIN: i64 = 60_000_000_000;
const OPEN: i64 = 20_000 * 1_440 * MIN;
const BAR: i64 = 15 * MIN;

fn won(raw: i64) -> Price {
    Fixed::new(raw, 0).expect("scale 0")
}

/// E 10 000, X 9 000, H 8 500.
fn scenario() -> Scenario {
    Scenario {
        entry: won(10_000),
        invalidation: won(9_000),
        hard_stop: won(8_500),
        ready_at_ns: OPEN - 600 * MIN,
        buffer_bp: 50,
    }
}

/// The session's `i`-th M15 bar.
fn ohlc(i: i64, o: i64, h: i64, l: i64, c: i64) -> Bar {
    Bar::new(OPEN + i * BAR, won(o), won(h), won(l), won(c), 100).expect("a valid bar")
}

/// Bars closing at `closes` in turn, each opening at its close + 10 (a falling
/// bar), high = open + 20, low = close − 20.
fn falling(closes: &[i64]) -> Vec<Bar> {
    closes
        .iter()
        .enumerate()
        .map(|(i, &c)| ohlc(i as i64, c + 10, c + 30, c - 20, c))
        .collect()
}

/// The approach zone: E + 1 ATR with ATR 400.
fn zone() -> Price {
    won(400)
}

fn held(bars: &[Bar]) -> bool {
    hold_pressure(&scenario(), 3, zone(), bars).expect("a verdict")
}

#[test]
fn the_rule_is_versioned() {
    assert_eq!(SETUP_HOLD_RULE, "setup-hold.2026-10-19.1");
}

/// FLOW-1018 §1-9 (lead 10-19): the hold's window is time — 45 minutes is three 15-minute closes
/// on an M15, M5 or M1 trigger lane alike, a coarser lane keeps its own bars, a run shorter than
/// one hold bar is one close.
#[test]
fn the_hold_window_is_time_not_a_bar_count() {
    use stock_data::structure::setup_entry::{HOLD_BAR_MINUTES, hold_lane};
    assert_eq!(HOLD_BAR_MINUTES, 15);
    assert_eq!(hold_lane(15, 3), (15, 3));
    assert_eq!(hold_lane(1, 45), (15, 3));
    assert_eq!(hold_lane(5, 9), (15, 3));
    assert_eq!(hold_lane(30, 3), (30, 3));
    assert_eq!(hold_lane(1, 10), (15, 1));
    assert_eq!(hold_lane(1, 0), (15, 1));
}

/// Three falling closes after the first bar, the last inside E + zone and
/// above X, hold; two do not; no bar holds nothing.
#[test]
fn three_falling_closes_in_the_zone_hold() {
    assert!(!held(&[]));
    assert!(!held(&falling(&[10_600, 10_500, 10_390])), "two falls");
    assert!(held(&falling(&[10_600, 10_500, 10_390, 10_300])));
    // The zone's edge: E + 400 = 10 400 holds, 10 401 does not.
    assert!(held(&falling(&[10_700, 10_600, 10_500, 10_400])));
    assert!(!held(&falling(&[10_701, 10_601, 10_501, 10_401])));
    // A flat close breaks the run.
    assert!(!held(&falling(&[10_600, 10_500, 10_500, 10_300])));
}

/// The last close must be above X (a close at or under X is the scenario's
/// business, `setup_x_broken`, not a hold).
#[test]
fn a_pressure_bar_is_above_x() {
    assert!(held(&falling(&[9_400, 9_300, 9_200, 9_001])));
    assert!(!held(&falling(&[9_300, 9_200, 9_100, 9_000])));
}

/// A close over the previous bar's high releases; so does a rising bar with
/// no new low; a further fall after the release holds again.
#[test]
fn a_release_bar_ends_the_hold() {
    let mut bars = falling(&[10_600, 10_500, 10_390, 10_300]);
    // Previous bar: high 10 330, low 10 280. Close 10 331 > 10 330: release.
    bars.push(ohlc(4, 10_300, 10_340, 10_290, 10_331));
    assert!(!held(&bars));
    let mut inside = falling(&[10_600, 10_500, 10_390, 10_300]);
    // Close 10 320 not over 10 330, but rising (open 10 300) with low 10 280 = the previous low.
    inside.push(ohlc(4, 10_300, 10_325, 10_280, 10_320));
    assert!(!held(&inside), "a rising bar without a new low");
    let mut new_low = falling(&[10_600, 10_500, 10_390, 10_300]);
    // Rising but with a new low (10 279 < 10 280): no release.
    new_low.push(ohlc(4, 10_300, 10_325, 10_279, 10_320));
    assert!(held(&new_low));
    // After a release, three more falls hold again.
    let mut again = bars.clone();
    for (i, c) in [10_320_i64, 10_310, 10_250].into_iter().enumerate() {
        again.push(ohlc(5 + i as i64, c + 10, c + 30, c - 20, c));
    }
    assert!(held(&again), "the last pressure wins");
}

/// Malformed input is an error, never a verdict.
#[test]
fn malformed_input_is_an_error() {
    let bars = falling(&[10_600, 10_500, 10_390, 10_300]);
    assert!(hold_pressure(&scenario(), 0, zone(), &bars).is_err());
    assert!(hold_pressure(&scenario(), 3, won(-1), &bars).is_err());
    let upside_down = Scenario {
        hard_stop: won(9_500),
        ..scenario()
    };
    assert!(hold_pressure(&upside_down, 3, zone(), &bars).is_err());
}
