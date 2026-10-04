//! Golden: `stock_strategy::x1_floor` — the `STRATEGY.md` §5-1 X-1 floor on
//! the basis of its accumulation (the 2026-10-05 volume-basis decision).
//!
//! KR is the §2 recalibration over regular-session cross-sections: over the
//! cross-sections `golden_universe.rs` checks against the legacy Python it
//! gives the legacy numbers under the regular basis's codes — and where the
//! universe floor falls back to the fixed 50억, the X-1 floor is not ready.
//! US is computed by hand beside each case, on shares that are exact in
//! binary (n / 64).

use chrono::{Days, NaiveDate};
use stock_strategy::universe::{CLAMP_LOW_KRW, CrossRow, FIXED_FLOOR_KRW};
use stock_strategy::x1_floor::{
    ShareRow, US_X1_THRESHOLD_USD, X1_NOT_READY, X1Basis, X1Floor, X1FloorReading, X1NotReady,
    kr_x1_floor, us_x1_floor,
};

fn day(i: i64) -> NaiveDate {
    let start: NaiveDate = "2026-09-01".parse().expect("date");
    start + Days::new(u64::try_from(i).expect("day"))
}

fn ready(floor: X1Floor) -> X1FloorReading {
    match floor {
        X1Floor::Ready(reading) => reading,
        X1Floor::NotReady(not_ready) => panic!("not ready: {not_ready:?}"),
    }
}

fn not_ready(floor: X1Floor) -> X1NotReady {
    match floor {
        X1Floor::NotReady(not_ready) => not_ready,
        X1Floor::Ready(reading) => panic!("ready: {reading:?}"),
    }
}

// ── KR ──────────────────────────────────────────────────────────────────────

/// `golden_universe.rs`'s cross-section, read as regular-session turnover:
/// instrument `j` trades `(j + 1) × (base + i × step)` won in session `i` and
/// is worth 2,000억, or 500억 every third (under the 1,000억 cap floor).
fn session(i: i64, rows: i64, base: i64, step: i64) -> Vec<CrossRow> {
    (0..rows)
        .map(|j| CrossRow {
            turnover: Some(((j + 1) * (base + i * step)) as f64),
            market_cap: Some(if j % 3 != 0 { 2e11 } else { 5e10 }),
        })
        .collect()
}

/// `sessions` sessions, newest first, `partial` of them 300 instruments wide.
fn kr(sessions: i64, base: i64, step: i64, partial: &[i64]) -> X1Floor {
    kr_x1_floor((0..sessions).rev().map(|i| {
        let rows = if partial.contains(&i) { 300 } else { 600 };
        (day(i), session(i, rows, base, step))
    }))
}

#[test]
fn the_kr_floor_is_the_universe_rule_over_regular_session_cross_sections() {
    let floor = kr(20, 3_000_000, 40_000, &[]);
    assert_eq!(floor.basis_code(), "regular_quantile_recalibrated");
    let floor = ready(floor);
    assert_eq!(floor.value, 1_324_072_412.0);
    assert_eq!(floor.basis, X1Basis::RegularQuantileRecalibrated);
    assert_eq!(floor.raw_quantile, Some(1_324_072_412.0));
    assert_eq!(floor.regular_share, None);
    assert_eq!((floor.sample_sessions, floor.skipped_sessions), (20, 0));
    assert_eq!(
        (floor.sample_first, floor.sample_last),
        (Some(day(0)), Some(day(19)))
    );

    let low = kr(20, 100_000, 1_000, &[]);
    assert_eq!(low.basis_code(), "regular_quantile_clamped_low");
    let low = ready(low);
    assert_eq!(low.value, CLAMP_LOW_KRW);
    assert_eq!(low.raw_quantile, Some(42_895_245.3));

    let high = kr(20, 30_000_000, 100_000, &[]);
    assert_eq!(high.basis_code(), "regular_quantile_clamped_high");
    let high = ready(high);
    assert_eq!(high.value, FIXED_FLOOR_KRW);
    assert_eq!(high.raw_quantile, Some(12_124_272_530.0));

    // Two narrow cross-sections among 22 are skipped and counted.
    let skipped = ready(kr(22, 3_000_000, 40_000, &[3, 7]));
    assert_eq!(skipped.value, 1_355_411_404.0);
    assert_eq!((skipped.sample_sessions, skipped.skipped_sessions), (20, 2));
}

/// Where the §2 universe floor takes the fixed 50억 — a full-day number —
/// the X-1 floor is not ready, and says why.
#[test]
fn too_few_kr_cross_sections_are_not_ready_never_the_fixed_floor() {
    let floor = kr(9, 3_000_000, 40_000, &[]);
    assert_eq!(floor.basis_code(), X1_NOT_READY);
    assert_eq!(
        not_ready(floor),
        X1NotReady {
            reason: "9 usable regular-session cross-sections, fewer than 10 (0 skipped)".to_owned(),
            sample_sessions: 9,
            skipped_sessions: 0,
        }
    );
    // Twelve sessions, three of them too narrow: nine usable.
    let narrow = not_ready(kr(12, 3_000_000, 40_000, &[1, 4, 9]));
    assert_eq!((narrow.sample_sessions, narrow.skipped_sessions), (9, 3));
}

// ── US ──────────────────────────────────────────────────────────────────────

/// A session trading `regular` million shares on the exchanges in the
/// regular session, of a consolidated 64 million: a share of `regular / 64`.
fn us_session(regular: i64) -> ShareRow {
    ShareRow {
        regular: Some(regular as f64 * 1e6),
        consolidated: Some(64e6),
    }
}

/// ```text
/// 25 sessions, newest first: i = 24 … 5 trade 43 … 24 of 64 million, the
/// five oldest 1 of 64 — read only if the newest twenty were not enough.
/// shares 24/64 … 43/64   median (33/64 + 34/64) / 2 = 67/128 = 0.5234375
/// floor = 10,000,000 × 67/128 = 5,234,375
/// ```
#[test]
fn the_us_floor_is_the_threshold_times_the_median_regular_share() {
    let floor = us_x1_floor(
        (0..25)
            .rev()
            .map(|i| (day(i), us_session(if i >= 5 { 19 + i } else { 1 }))),
    );
    assert_eq!(floor.basis_code(), "regular_volume_share_of_threshold");
    let floor = ready(floor);
    assert_eq!(floor.regular_share, Some(0.523_437_5));
    assert_eq!(floor.value, 5_234_375.0);
    assert_eq!(floor.value, US_X1_THRESHOLD_USD * 67.0 / 128.0);
    assert_eq!(floor.basis, X1Basis::RegularVolumeShareOfThreshold);
    assert_eq!(floor.raw_quantile, None);
    assert_eq!((floor.sample_sessions, floor.skipped_sessions), (20, 0));
    assert_eq!(
        (floor.sample_first, floor.sample_last),
        (Some(day(5)), Some(day(24)))
    );
}

/// A session that cannot give a share is skipped and counted, never read
/// as one: the regular total unknown, a consolidated day of zero, a share
/// above one (the exchanges' part of the regular session cannot exceed the
/// consolidated day), no regular trade at all.
#[test]
fn a_session_without_a_share_is_skipped_and_counted() {
    let unusable = [
        ShareRow {
            regular: None,
            consolidated: Some(64e6),
        },
        ShareRow {
            regular: Some(32e6),
            consolidated: Some(0.0),
        },
        us_session(65),
        us_session(0),
    ];
    // Newest first: the four unusable ones between the twenty usable ones.
    let mut rows: Vec<ShareRow> = (24..44).rev().map(us_session).collect();
    for (k, row) in unusable.into_iter().enumerate() {
        rows.insert(2 * k + 1, row);
    }
    let floor =
        ready(us_x1_floor(rows.into_iter().enumerate().map(|(k, row)| {
            (day(30 - i64::try_from(k).expect("index")), row)
        })));
    assert_eq!(floor.regular_share, Some(0.523_437_5));
    assert_eq!((floor.sample_sessions, floor.skipped_sessions), (20, 4));

    // Nine usable among fifteen: not ready, and why.
    let few = us_x1_floor((0..15).rev().map(|i| {
        (
            day(i),
            if i % 5 < 3 {
                us_session(32)
            } else {
                us_session(0)
            },
        )
    }));
    assert_eq!(few.basis_code(), X1_NOT_READY);
    assert_eq!(
        not_ready(few),
        X1NotReady {
            reason: "9 usable sessions of the regular share, fewer than 10 (6 skipped)".to_owned(),
            sample_sessions: 9,
            skipped_sessions: 6,
        }
    );

    // Never more than sixty sessions back: sixty unusable, then twenty that
    // would do.
    let far = not_ready(us_x1_floor((0..80).rev().map(|i| {
        (
            day(i),
            if i >= 20 {
                us_session(0)
            } else {
                us_session(32)
            },
        )
    })));
    assert_eq!((far.sample_sessions, far.skipped_sessions), (0, 60));
}
