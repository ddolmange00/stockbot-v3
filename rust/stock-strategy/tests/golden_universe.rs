//! Golden: `stock_strategy::universe` — the `STRATEGY.md` §2 KR universe
//! floors against the legacy Python (`stockbot/markets/kr/sources/
//! krx_universe.py` `compute_liquidity_floor` · `eligible_turnovers` ·
//! `quantile_of_sorted` · `passes_kr_universe`).
//!
//! The expected numbers were printed by the legacy functions themselves from
//! the repository venv (2026-10-04), over the same generated cross-sections
//! this file builds: session `i`, instrument `j` trades `(j + 1) × (base + i ×
//! step)` won and is worth 2,000억 (`j % 3 ≠ 0`) or 500억 (`j % 3 = 0`, under
//! the 1,000억 cap floor) — so 400 of every 600 are cap-eligible.

use chrono::{Days, NaiveDate};
use stock_strategy::universe::{
    CLAMP_LOW_KRW, CrossRow, FIXED_FLOOR_KRW, FloorBasis, LiquidityFloor, MIN_MARKET_CAP_KRW,
    OWNER_FIXED_FLOOR_KRW, QUANTILE, UniverseVerdict, collect_samples, compute_liquidity_floor,
    eligible_turnovers, kr_universe, legacy_liquidity_floor, quantile_of_sorted,
};

fn session(i: i64, rows: i64, base: i64, step: i64) -> Vec<CrossRow> {
    (0..rows)
        .map(|j| CrossRow {
            turnover: Some(((j + 1) * (base + i * step)) as f64),
            market_cap: Some(if j % 3 != 0 { 2e11 } else { 5e10 }),
        })
        .collect()
}

/// `sessions` sessions, newest first (2026-09-01 + i), `partial` of them only
/// 300 instruments wide.
fn floor_of(sessions: i64, base: i64, step: i64, partial: &[i64]) -> LiquidityFloor {
    let start: NaiveDate = "2026-09-01".parse().expect("date");
    let newest_first = (0..sessions).rev().map(|i| {
        let rows = if partial.contains(&i) { 300 } else { 600 };
        (
            start + Days::new(u64::try_from(i).expect("day")),
            session(i, rows, base, step),
        )
    });
    let (samples, skipped) = collect_samples(newest_first);
    legacy_liquidity_floor(&samples, skipped)
}

#[test]
fn the_quantile_is_the_legacy_linear_interpolation() {
    assert_eq!(
        quantile_of_sorted(&[1.0, 2.0, 4.0, 8.0, 16.0], QUANTILE),
        Some(6.4208)
    );
    assert_eq!(quantile_of_sorted(&[5.0], QUANTILE), Some(5.0));
    assert_eq!(quantile_of_sorted(&[1.0, 3.0], 0.5), Some(2.0));
    assert_eq!(quantile_of_sorted(&[], QUANTILE), None);
}

/// `(sessions, base, step, partial)` → `(value, basis, raw, usable, skipped)`.
type FloorCase = (
    i64,
    i64,
    i64,
    &'static [i64],
    f64,
    FloorBasis,
    Option<f64>,
    usize,
    usize,
);

#[test]
fn the_floor_reproduces_the_legacy_recalibration() {
    let cases: [FloorCase; 5] = [
        (
            20,
            3_000_000,
            40_000,
            &[],
            1_324_072_412.0,
            FloorBasis::QuantileRecalibrated,
            Some(1_324_072_412.0),
            20,
            0,
        ),
        (
            9,
            3_000_000,
            40_000,
            &[],
            FIXED_FLOOR_KRW,
            FloorBasis::FixedFallback,
            None,
            9,
            0,
        ),
        (
            20,
            100_000,
            1_000,
            &[],
            CLAMP_LOW_KRW,
            FloorBasis::QuantileClampedLow,
            Some(42_895_245.3),
            20,
            0,
        ),
        (
            20,
            30_000_000,
            100_000,
            &[],
            FIXED_FLOOR_KRW,
            FloorBasis::QuantileClampedHigh,
            Some(12_124_272_530.0),
            20,
            0,
        ),
        (
            22,
            3_000_000,
            40_000,
            &[3, 7],
            1_355_411_404.0,
            FloorBasis::QuantileRecalibrated,
            Some(1_355_411_404.0),
            20,
            2,
        ),
    ];
    for (sessions, base, step, partial, value, basis, raw, usable, skipped) in cases {
        let floor = floor_of(sessions, base, step, partial);
        assert_eq!(floor.value_krw, value, "{floor:?}");
        assert_eq!(floor.basis, basis, "{floor:?}");
        assert_eq!(floor.raw_quantile_krw, raw, "{floor:?}");
        assert_eq!(floor.sample_sessions, usable, "{floor:?}");
        assert_eq!(floor.skipped_sessions, skipped, "{floor:?}");
        assert_eq!(floor.cohort_median, Some(400.0), "{floor:?}");
    }
    assert_eq!(
        FloorBasis::QuantileRecalibrated.code(),
        "quantile_recalibrated"
    );
    assert_eq!(FloorBasis::FixedFallback.code(), "fixed_fallback");
}

/// The newest twenty usable sessions are read, never more than sixty
/// sessions back; the cohort is the cap-eligible instruments' official
/// traded value — none known, or a cap unknown, is out of it.
#[test]
fn the_samples_are_the_newest_twenty_usable_and_the_cohort_is_cap_eligible() {
    let floor = floor_of(30, 3_000_000, 40_000, &[]);
    assert_eq!(
        (floor.sample_first, floor.sample_last),
        ("2026-09-11".parse().ok(), "2026-09-30".parse().ok())
    );
    // Sixty partial sessions: nothing usable, the fixed floor.
    let floor = floor_of(70, 3_000_000, 40_000, &(10..70).collect::<Vec<_>>());
    assert_eq!(floor.basis, FloorBasis::FixedFallback);
    assert_eq!(floor.skipped_sessions, 60);
    let cohort = eligible_turnovers(&[
        CrossRow {
            turnover: Some(3.0),
            market_cap: Some(MIN_MARKET_CAP_KRW),
        },
        CrossRow {
            turnover: None,
            market_cap: Some(2e11),
        },
        CrossRow {
            turnover: Some(1.0),
            market_cap: None,
        },
        CrossRow {
            turnover: Some(2.0),
            market_cap: Some(MIN_MARKET_CAP_KRW - 1.0),
        },
        CrossRow {
            turnover: Some(0.0),
            market_cap: Some(2e11),
        },
    ]);
    assert_eq!(cohort, vec![3.0]);
}

/// `passes_kr_universe`, with an unknown input never a pass.
#[test]
fn the_universe_predicate_tells_below_from_unknown() {
    let floor = 2_807_045_030.0;
    assert_eq!(
        kr_universe(Some(1e11), Some(floor), floor),
        UniverseVerdict::Pass
    );
    // Owner decision 2026-10-12 14:1x: the gate's cap floor is 500억 (the cohort keeps 1,000억).
    assert_eq!(
        kr_universe(Some(5e10), Some(floor), floor),
        UniverseVerdict::Pass
    );
    assert!(matches!(
        kr_universe(Some(5e10 - 1.0), Some(9e9), floor),
        UniverseVerdict::Below {
            floor: "MARKET_CAP",
            ..
        }
    ));
    assert!(matches!(
        kr_universe(Some(2e11), Some(floor - 1.0), floor),
        UniverseVerdict::Below {
            floor: "LIQUIDITY",
            ..
        }
    ));
    assert!(matches!(
        kr_universe(None, Some(9e9), floor),
        UniverseVerdict::Unknown { .. }
    ));
    assert!(matches!(
        kr_universe(Some(2e11), None, floor),
        UniverseVerdict::Unknown { .. }
    ));
}

/// Owner decision 2026-10-12 14:0x: the applied floor is 10억 whatever the samples say — basis
/// `OwnerFixed` — and the legacy recalibration is kept beside it for the record (its quantile, its
/// samples); the floor widens only (10억 is the old clamp's bottom).
#[test]
fn the_applied_floor_is_the_owners_fixed_10eok_with_the_legacy_lineage_kept() {
    for (sessions, base, step, partial) in [
        (30, 20, 1, &[][..]),
        (5, 20, 1, &[][..]),
        (30, 1, 0, &[][..]),
    ] {
        let start: NaiveDate = "2026-09-01".parse().expect("date");
        let newest_first = (0..sessions).rev().map(|i| {
            let rows = if partial.contains(&i) { 300 } else { 600 };
            (
                start + Days::new(u64::try_from(i).expect("day")),
                session(i, rows, base, step),
            )
        });
        let (samples, skipped) = collect_samples(newest_first);
        let legacy = legacy_liquidity_floor(&samples, skipped);
        let applied = compute_liquidity_floor(&samples, skipped);
        assert_eq!(applied.value_krw, OWNER_FIXED_FLOOR_KRW);
        assert_eq!(applied.basis, FloorBasis::OwnerFixed);
        assert_eq!(applied.raw_quantile_krw, legacy.raw_quantile_krw);
        assert_eq!(applied.sample_sessions, legacy.sample_sessions);
        assert!(applied.value_krw <= FIXED_FLOOR_KRW && applied.value_krw >= CLAMP_LOW_KRW);
    }
    assert_eq!(FloorBasis::OwnerFixed.code(), "owner_fixed_10eok");
}
