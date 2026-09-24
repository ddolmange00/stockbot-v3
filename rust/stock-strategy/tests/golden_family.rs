//! Golden tests for the Family classifier v0 (`src/lifecycle/family.rs`).
//!
//! * **happy path** — a live breakout whose primary close holds the level is
//!   `F02_BREAKOUT_CONTINUATION`;
//! * **boundary** — a close exactly at the level, and one unit below it, on
//!   one scale and across two;
//! * **malformed / missing** — no detection, no completed primary bar, a
//!   rescale that leaves `i64`;
//! * **restart / duplicate** — v0 is a function of its inputs and emits no
//!   Family but F02 and `UNRESOLVED`.

use stock_domain::error::DomainError;
use stock_domain::family::Family;
use stock_domain::numeric::Fixed;
use stock_strategy::lifecycle::{BreakoutDetection, FAMILY_CLASSIFIER_V0, classify_family_v0};

fn px(raw: i64, scale: u8) -> Fixed {
    Fixed::new(raw, scale).expect("scale within contract")
}

fn detection(level: Fixed) -> BreakoutDetection {
    BreakoutDetection {
        breakout_level: level,
        base_low: px(45_000, 0),
        detector: "MOMENTUM_52W".to_owned(),
    }
}

#[test]
fn f02_needs_a_live_breakout_and_a_primary_close_at_or_above_its_level() {
    let live = detection(px(50_000, 0));
    for (close, family) in [
        (50_001, Family::F02BreakoutContinuation),
        (50_000, Family::F02BreakoutContinuation),
        (49_999, Family::Unresolved),
    ] {
        assert_eq!(
            classify_family_v0(Some(&live), Some(px(close, 0))),
            Ok(family),
            "{close}"
        );
    }
}

#[test]
fn anything_missing_is_unresolved() {
    let live = detection(px(50_000, 0));
    let above = Some(px(60_000, 0));
    assert_eq!(classify_family_v0(None, above), Ok(Family::Unresolved));
    assert_eq!(
        classify_family_v0(Some(&live), None),
        Ok(Family::Unresolved)
    );
    assert_eq!(classify_family_v0(None, None), Ok(Family::Unresolved));
}

#[test]
fn prices_compare_on_their_common_scale() {
    let live = detection(px(50_000, 0));
    // 50,000.00 is the level; 49,999.99 is one hundredth below it.
    assert_eq!(
        classify_family_v0(Some(&live), Some(px(5_000_000, 2))),
        Ok(Family::F02BreakoutContinuation)
    );
    assert_eq!(
        classify_family_v0(Some(&live), Some(px(4_999_999, 2))),
        Ok(Family::Unresolved)
    );
    // The finer scale on the level's side.
    let fine = detection(px(5_000_001, 2));
    assert_eq!(
        classify_family_v0(Some(&fine), Some(px(50_000, 0))),
        Ok(Family::Unresolved)
    );
    assert_eq!(
        classify_family_v0(Some(&fine), Some(px(50_001, 0))),
        Ok(Family::F02BreakoutContinuation)
    );
}

#[test]
fn a_rescale_that_leaves_i64_is_refused() {
    let huge = detection(px(i64::MAX, 0));
    assert_eq!(
        classify_family_v0(Some(&huge), Some(px(1, 1))),
        Err(DomainError::NumericOverflow)
    );
}

#[test]
fn v0_emits_only_f02_or_unresolved_and_repeats() {
    let levels = [px(1, 0), px(50_000, 0), px(5_000_050, 2)];
    let closes = [
        None,
        Some(px(0, 0)),
        Some(px(49_999, 0)),
        Some(px(50_000, 0)),
        Some(px(5_000_049, 2)),
    ];
    for level in levels {
        let live = detection(level);
        for close in closes {
            for breakout in [None, Some(&live)] {
                let family = classify_family_v0(breakout, close).expect("in range");
                assert!(
                    matches!(family, Family::F02BreakoutContinuation | Family::Unresolved),
                    "{family}"
                );
                assert_eq!(classify_family_v0(breakout, close), Ok(family));
            }
        }
    }
    assert_eq!(FAMILY_CLASSIFIER_V0, "FAMILY_CLASSIFIER_V0");
}
