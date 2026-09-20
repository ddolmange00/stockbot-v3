//! Golden 1 (S8A spec §3, §8-2.6, §9-1 numeric): Fixed scale contract and tick
//! rounding.

use stock_domain::error::DomainError;
use stock_domain::numeric::{Fixed, MAX_SCALE, Prob, RoundMode};

fn fx(raw: i64) -> Fixed {
    Fixed::new(raw, 2).expect("scale 2 is in contract")
}

#[test]
fn scale_is_bounded_by_the_declared_contract() {
    assert_eq!(MAX_SCALE, 18);
    assert!(Fixed::new(1, 0).is_ok());
    assert!(Fixed::new(1, MAX_SCALE).is_ok());
    assert!(matches!(
        Fixed::new(1, MAX_SCALE + 1),
        Err(DomainError::InvalidScale)
    ));
    assert!(matches!(Fixed::new(1, 255), Err(DomainError::InvalidScale)));
}

#[test]
fn an_out_of_contract_scale_cannot_arrive_through_serde() {
    let good: Fixed = serde_json::from_str(r#"{"raw":105,"scale":2}"#).expect("in contract");
    assert_eq!(good.raw(), 105);
    assert_eq!(good.scale(), 2);
    assert_eq!(
        serde_json::to_string(&good).expect("serializable"),
        r#"{"raw":105,"scale":2}"#
    );
    assert!(serde_json::from_str::<Fixed>(r#"{"raw":1,"scale":19}"#).is_err());
}

/// Comparing two scales is a runtime concern: the compiler emits whatever the
/// source declared, and only the runtime knows which scale a comparison needs.
#[test]
fn normalize_to_rescales_only_without_loss() {
    let won = Fixed::new(71_500, 0).expect("valid");
    let upscaled = won.normalize_to(2).expect("exact");
    assert_eq!(upscaled.raw(), 7_150_000);
    assert_eq!(upscaled.scale(), 2);
    assert_eq!(upscaled.normalize_to(0).expect("exact").raw(), 71_500);
    assert_eq!(won.normalize_to(0).expect("no-op"), won);

    // 105 at scale 2 is 1.05; it has no exact representation at scale 1.
    assert!(matches!(
        fx(105).normalize_to(1),
        Err(DomainError::LossyRescale)
    ));
    assert_eq!(fx(100).normalize_to(1).expect("exact").raw(), 10);

    assert!(matches!(
        fx(1).normalize_to(19),
        Err(DomainError::InvalidScale)
    ));
    assert!(matches!(
        Fixed::new(i64::MAX, 0).expect("valid").normalize_to(18),
        Err(DomainError::NumericOverflow)
    ));
}

#[test]
fn exact_multiple_is_unchanged_in_every_mode() {
    for mode in [RoundMode::Down, RoundMode::Up, RoundMode::Nearest] {
        let out = fx(105).round_to_tick(5, mode).expect("tick 5 is valid");
        assert_eq!(out.raw(), 105, "mode {mode:?}");
        assert_eq!(out.scale(), 2);
    }
}

#[test]
fn non_multiple_rounds_per_mode() {
    assert_eq!(
        fx(107).round_to_tick(5, RoundMode::Down).unwrap().raw(),
        105
    );
    assert_eq!(fx(107).round_to_tick(5, RoundMode::Up).unwrap().raw(), 110);
    // 107 is 2 away from 105 and 3 away from 110.
    assert_eq!(
        fx(107).round_to_tick(5, RoundMode::Nearest).unwrap().raw(),
        105
    );
    // 108 is 3 away from 105 and 2 away from 110.
    assert_eq!(
        fx(108).round_to_tick(5, RoundMode::Nearest).unwrap().raw(),
        110
    );
    // Exact half rounds away from zero.
    assert_eq!(
        fx(25).round_to_tick(10, RoundMode::Nearest).unwrap().raw(),
        30
    );
}

#[test]
fn negative_raw_uses_floor_and_ceil_not_truncation() {
    assert_eq!(
        fx(-107).round_to_tick(5, RoundMode::Down).unwrap().raw(),
        -110
    );
    assert_eq!(
        fx(-107).round_to_tick(5, RoundMode::Up).unwrap().raw(),
        -105
    );
    assert_eq!(
        fx(-107).round_to_tick(5, RoundMode::Nearest).unwrap().raw(),
        -105
    );
    assert_eq!(
        fx(-25).round_to_tick(10, RoundMode::Nearest).unwrap().raw(),
        -30
    );
}

#[test]
fn non_positive_tick_is_rejected() {
    assert!(matches!(
        fx(105).round_to_tick(0, RoundMode::Down),
        Err(DomainError::InvalidTick)
    ));
    assert!(matches!(
        fx(105).round_to_tick(-5, RoundMode::Up),
        Err(DomainError::InvalidTick)
    ));
}

/// Only the bound the mode actually needs may be computed: rounding the largest
/// representable price *down* must not fail just because rounding it *up* would
/// overflow.
#[test]
fn extremes_only_overflow_in_the_direction_that_really_overflows() {
    let max = Fixed::new(i64::MAX, 0).expect("valid");
    assert_eq!(
        max.round_to_tick(2, RoundMode::Down).unwrap().raw(),
        i64::MAX - 1
    );
    assert!(matches!(
        max.round_to_tick(2, RoundMode::Up),
        Err(DomainError::NumericOverflow)
    ));

    let min = Fixed::new(i64::MIN, 0).expect("valid");
    // i64::MIN is exactly divisible by 2, so no bound is needed at all.
    assert_eq!(min.round_to_tick(2, RoundMode::Up).unwrap().raw(), i64::MIN);
    // i64::MIN is not divisible by 3: flooring underflows, ceiling does not.
    assert!(matches!(
        min.round_to_tick(3, RoundMode::Down),
        Err(DomainError::NumericOverflow)
    ));
    assert!(min.round_to_tick(3, RoundMode::Up).is_ok());
}

#[test]
fn prob_rejects_nan_inf_and_out_of_range() {
    assert!(Prob::new(0.0).is_ok());
    assert!(Prob::new(1.0).is_ok());
    assert_eq!(Prob::new(0.25).unwrap().get(), 0.25);
    for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -0.001, 1.001] {
        assert!(
            matches!(Prob::new(bad), Err(DomainError::InvalidProb)),
            "{bad} must be rejected"
        );
    }
}

#[test]
fn prob_cannot_be_smuggled_in_through_serde() {
    assert!(serde_json::from_str::<Prob>("0.5").is_ok());
    assert!(serde_json::from_str::<Prob>("1.5").is_err());
}

#[test]
fn round_mode_codes_are_stable() {
    assert_eq!(RoundMode::Down.code(), "DOWN");
    assert_eq!(RoundMode::Up.code(), "UP");
    assert_eq!(RoundMode::Nearest.code(), "NEAREST");
}
