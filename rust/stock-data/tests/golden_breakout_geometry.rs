//! Golden (S-4b, `WAVE4_CONTRACT` C5/C6): candidate-scoped breakout geometry —
//! `stock_data::structure::breakout_geometry`.
//!
//! Three tiers:
//!
//! 1. **Python parity** — `fixtures/breakout_geometry_parity.json` holds the
//!    verdicts of the legacy functions (`LevelRespect.evaluate`'s breakout
//!    branch, the watcher's `price < trigger`, `evaluate_invalidation` for
//!    `trigger_level_break_intraday` under the queue's setup-phase guard),
//!    written by `fixtures/gen_breakout_geometry_parity.py` (repository venv,
//!    2026-09-24). The same run scanned every exact boundary for trigger raw
//!    `1..=400_000` at scales 0 and 2 and found no float verdict that disagrees
//!    with the exact one.
//! 2. **Boundaries** — for every rule, the success boundary and the very next
//!    failure boundary, hand-computed in integer ticks, including mixed scales.
//! 3. **Malformed** — non-positive prices and an intermediate that leaves
//!    `i128`, each an `Err`, never a verdict.

use serde::Deserialize;
use stock_data::error::KernelError;
use stock_data::structure::breakout_geometry::{
    LEVEL_BUFFER_BP, TRIGGER_BREAK_BUFFER_BP, level_respect, resistance_break, touched,
    trigger_level_break,
};
use stock_domain::numeric::{Fixed, Price};

const FIXTURE: &str = include_str!("fixtures/breakout_geometry_parity.json");

#[derive(Deserialize)]
struct Parity {
    level_buffer_pct: f64,
    trigger_break_buffer_pct: f64,
    level_respect: Vec<CloseCase>,
    resistance_break: Vec<CloseCase>,
    trigger_level_break: Vec<BreakCase>,
    boundary_scan: BoundaryScan,
}

#[derive(Deserialize)]
struct CloseCase {
    trigger: Fixed,
    close: Fixed,
    legacy: bool,
    note: String,
}

#[derive(Deserialize)]
struct BreakCase {
    trigger: Fixed,
    close: Fixed,
    queue_state: String,
    touched: bool,
    legacy: bool,
    note: String,
}

#[derive(Deserialize)]
struct BoundaryScan {
    level_respect: ScanResult,
    trigger_level_break: ScanResult,
}

#[derive(Deserialize)]
struct ScanResult {
    checked: u32,
    divergent: Vec<serde_json::Value>,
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

// ── 1. Python parity ────────────────────────────────────────────────────────

#[test]
fn buffers_are_the_legacy_percentages() {
    let parity = parity();
    // 0.1 % = 10 bp, 0.5 % = 50 bp (conditions.py:97, invalidation.py:101).
    assert_eq!(
        (parity.level_buffer_pct * 100.0).round() as i64,
        LEVEL_BUFFER_BP
    );
    assert_eq!(
        (parity.trigger_break_buffer_pct * 100.0).round() as i64,
        TRIGGER_BREAK_BUFFER_BP
    );
    assert_eq!((LEVEL_BUFFER_BP, TRIGGER_BREAK_BUFFER_BP), (10, 50));
}

#[test]
fn level_respect_matches_the_legacy_breakout_branch() {
    let cases = parity().level_respect;
    assert_eq!(cases.len(), 16);
    for case in &cases {
        assert_eq!(
            level_respect(case.close, case.trigger).expect("well formed"),
            case.legacy,
            "{}",
            case.note
        );
    }
}

#[test]
fn resistance_break_matches_the_watcher_break() {
    let cases = parity().resistance_break;
    assert_eq!(cases.len(), 4);
    for case in &cases {
        assert_eq!(
            resistance_break(case.close, case.trigger).expect("well formed"),
            case.legacy,
            "{}",
            case.note
        );
    }
}

/// The legacy touch is a queue state (`TRIGGERED`/`RETEST_ARMED`, or a stamped
/// `first_touch_at`); the fixture records which verdict the state implies, and
/// the kernel receives it as the `touched` flag.
#[test]
fn trigger_level_break_matches_the_guarded_legacy_invalidation() {
    let cases = parity().trigger_level_break;
    assert_eq!(cases.len(), 13);
    for case in &cases {
        assert_eq!(
            trigger_level_break(case.touched, case.close, case.trigger).expect("well formed"),
            case.legacy,
            "{} (queue state {})",
            case.note,
            case.queue_state
        );
    }
}

#[test]
fn the_boundary_scan_found_no_float_divergence() {
    let scan = parity().boundary_scan;
    // Exact boundaries exist where trigger × 1001 / 1000 (resp. × 199 / 200)
    // is an integer: 400 + 400 and 2000 + 2000 of the scanned triggers.
    assert_eq!(scan.level_respect.checked, 800);
    assert_eq!(scan.trigger_level_break.checked, 4000);
    assert!(scan.level_respect.divergent.is_empty());
    assert!(scan.trigger_level_break.divergent.is_empty());
}

// ── 2. boundaries ───────────────────────────────────────────────────────────

/// `close × 10 000 >= trigger × 10 010`: 10 010 × 10 000 = 100 100 000 =
/// 10 000 × 10 010 passes; 10 009 fails. For 12 345 the boundary is
/// 12 357.345, so 12 358 is the first passing integer and 12 357 the last
/// failing one.
#[test]
fn level_respect_boundary_is_the_exact_decimal() {
    assert!(level_respect(p(10_010), p(10_000)).unwrap());
    assert!(!level_respect(p(10_009), p(10_000)).unwrap());
    assert!(level_respect(p(12_358), p(12_345)).unwrap());
    assert!(!level_respect(p(12_357), p(12_345)).unwrap());
    // At the trigger itself the level is broken but not cleared.
    assert!(!level_respect(p(10_000), p(10_000)).unwrap());
    assert!(resistance_break(p(10_000), p(10_000)).unwrap());
}

/// A close at scale 3 against a trigger at scale 2 is widened, not rounded:
/// 100.100 clears 100.00 × 1.001 = 100.1 exactly; 100.099 does not.
#[test]
fn level_respect_compares_mixed_scales_exactly() {
    let close = |raw| Fixed::new(raw, 3).expect("scale 3");
    assert!(level_respect(close(100_100), p2(10_000)).unwrap());
    assert!(!level_respect(close(100_099), p2(10_000)).unwrap());
    // A scale-0 close against scale-2 triggers, at scale 2: 10 000 × 10 000 =
    // 100 000 000 >= 9 990 × 10 010 = 99 999 900 passes; 9 991 × 10 010 =
    // 100 009 910 fails.
    assert!(level_respect(p(100), p2(9_990)).unwrap());
    assert!(!level_respect(p(100), p2(9_991)).unwrap());
}

#[test]
fn resistance_break_boundary_is_the_trigger() {
    assert!(resistance_break(p(10_000), p(10_000)).unwrap());
    assert!(!resistance_break(p(9_999), p(10_000)).unwrap());
    // Mixed scales: 100.00 at scale 2 equals 100 at scale 0.
    assert!(resistance_break(p2(10_000), p(100)).unwrap());
    assert!(!resistance_break(p2(9_999), p(100)).unwrap());
}

/// `level_respect` is `resistance_break` plus the 10 bp buffer, so it can
/// never pass where the plain break fails.
#[test]
fn level_respect_implies_resistance_break() {
    for trigger in [1, 7, 999, 1_000, 12_345, 99_999] {
        for close in (trigger - 1).max(1)..=trigger + trigger / 100 + 2 {
            if level_respect(p(close), p(trigger)).unwrap() {
                assert!(resistance_break(p(close), p(trigger)).unwrap());
            }
        }
    }
}

#[test]
fn touched_needs_a_high_at_the_trigger() {
    let none: Vec<Price> = Vec::new();
    assert!(!touched(none, p(10_000)).unwrap(), "no bar since ready");
    assert!(!touched([p(9_990), p(9_999)], p(10_000)).unwrap());
    assert!(touched([p(9_990), p(10_000), p(9_900)], p(10_000)).unwrap());
    // Mixed scales: 10 000.00 reaches 10 000; 9 999.99 does not.
    assert!(touched([p2(1_000_000)], p(10_000)).unwrap());
    assert!(!touched([p2(999_999)], p(10_000)).unwrap());
}

/// `close × 10 000 < trigger × 9 950`: at 9 950 the close sits exactly on the
/// threshold and is not below it; 9 949 is. For 12 345 the threshold is
/// 12 283.275.
#[test]
fn trigger_level_break_boundary_is_the_exact_decimal() {
    assert!(!trigger_level_break(true, p(9_950), p(10_000)).unwrap());
    assert!(trigger_level_break(true, p(9_949), p(10_000)).unwrap());
    assert!(!trigger_level_break(true, p(12_284), p(12_345)).unwrap());
    assert!(trigger_level_break(true, p(12_283), p(12_345)).unwrap());
    // Mixed scales: 9 950.00 is on the threshold, 9 949.99 below it.
    assert!(!trigger_level_break(true, p2(995_000), p(10_000)).unwrap());
    assert!(trigger_level_break(true, p2(994_999), p(10_000)).unwrap());
}

/// Before the touch a close under the trigger is the wait, not a failure —
/// `false`, never missing (C6). The same close after the touch invalidates.
#[test]
fn a_pre_touch_break_is_false() {
    assert!(!trigger_level_break(false, p(5_000), p(10_000)).unwrap());
    assert!(!trigger_level_break(false, p(9_949), p(10_000)).unwrap());
    assert!(trigger_level_break(true, p(5_000), p(10_000)).unwrap());
}

/// A bar that spikes through the trigger and closes back under the buffer
/// touches and fails on the same bar — the touch window includes the bar
/// being judged.
#[test]
fn a_spike_that_closes_back_below_fails_on_its_own_bar() {
    let (high, close, trigger) = (p(10_120), p(9_900), p(10_000));
    let was_touched = touched([p(9_800), high], trigger).unwrap();
    assert!(was_touched);
    assert!(trigger_level_break(was_touched, close, trigger).unwrap());
}

// ── 3. malformed ────────────────────────────────────────────────────────────

fn refused(result: Result<bool, KernelError>, name: &str) -> bool {
    matches!(result, Err(KernelError::InvalidParameter { name: n, .. }) if n == name)
}

#[test]
fn non_positive_prices_are_refused() {
    for trigger in [p(0), p(-10_000)] {
        assert!(refused(level_respect(p(10_000), trigger), "trigger"));
        assert!(refused(resistance_break(p(10_000), trigger), "trigger"));
        assert!(refused(touched([p(10_000)], trigger), "trigger"));
        let none: Vec<Price> = Vec::new();
        assert!(refused(touched(none, trigger), "trigger"));
        assert!(refused(
            trigger_level_break(true, p(10_000), trigger),
            "trigger"
        ));
        // Validated before the touch short-circuit, too.
        assert!(refused(
            trigger_level_break(false, p(10_000), trigger),
            "trigger"
        ));
    }
    assert!(refused(level_respect(p(0), p(10_000)), "close"));
    assert!(refused(resistance_break(p(-1), p(10_000)), "close"));
    assert!(refused(
        trigger_level_break(false, p(0), p(10_000)),
        "close"
    ));
    // A malformed high after the touch is still refused.
    assert!(refused(touched([p(10_000), p(0)], p(10_000)), "highs"));
}

/// `i64::MAX` at scale 0 widened to scale 18 is ≈ 9.2e36; times 10 000 it
/// leaves `i128`. The buffered comparisons refuse it; the plain break, which
/// multiplies by nothing, still answers.
#[test]
fn an_intermediate_outside_i128_is_refused() {
    let huge = p(i64::MAX);
    let tiny = Fixed::new(1, 18).expect("scale 18");
    assert_eq!(level_respect(huge, tiny), Err(KernelError::Overflow));
    assert_eq!(
        trigger_level_break(true, huge, tiny),
        Err(KernelError::Overflow)
    );
    assert_eq!(resistance_break(huge, tiny), Ok(true));
}
