//! Golden (`plan/impl/STR-31-setups.md` §4, rule `setup-entry.2026-10-11.1`):
//! the setup entry kernels `stock_data::structure::setup_entry` — T1–T6
//! `setup_arm` / `setup_fire`, `setup_needs_rvol` and `setup_x_broken` as truth
//! tables. Every price boundary is checked at its exact integer value and one
//! tick past it (KRW, scale 0, unless a case mixes scales); the unknown cases
//! are `None`, never `false`; malformed input is an `Err`, never a verdict.

use stock_data::bar::Bar;
use stock_data::error::KernelError;
use stock_data::screen::setups::Timing;
use stock_data::structure::breakout_geometry::LEVEL_BUFFER_BP;
use stock_data::structure::setup_entry::{
    ArmFire, Ground, Held, SETUP_ENTRY_RULE, Scenario, SessionPosition, T1_RANGE_NS,
    T1_WINDOW_END_NS, T4_BAND_BP, arm_fire, needs_rvol, t1_fire, t3_fire, t4_fire, t5_fire, t6_fire,
    x_broken,
};
use stock_domain::numeric::{Fixed, Price};

const MIN: i64 = 60_000_000_000;
const DAY: i64 = 1_440 * MIN;
/// A regular session's open (UTC ns).
const OPEN: i64 = 20_000 * DAY;
/// The candidate became ready the evening before.
const READY: i64 = OPEN - 9 * 60 * MIN;

const TIMINGS: [Timing; 6] = [
    Timing::OpenRange,
    Timing::LineCross,
    Timing::CloseConfirm,
    Timing::LimitAtLine,
    Timing::SignalBar,
    Timing::AtClose,
];

/// KRW at scale 0.
fn won(raw: i64) -> Price {
    Fixed::new(raw, 0).expect("scale 0")
}

fn ohlc(ts: i64, o: i64, h: i64, l: i64, c: i64) -> Bar {
    Bar::new(ts, won(o), won(h), won(l), won(c), 100).expect("a valid bar")
}

/// A bar opening and closing at `c` inside `[l, h]`.
fn bar(ts: i64, h: i64, l: i64, c: i64) -> Bar {
    ohlc(ts, c, h, l, c)
}

/// E 10 000, X 9 000, H 8 500, buffer 50 bp (`X × (1 − b)` = 8 955), ready the evening before.
fn scenario() -> Scenario {
    Scenario {
        entry: won(10_000),
        invalidation: won(9_000),
        hard_stop: won(8_500),
        ready_at_ns: READY,
        buffer_bp: 50,
    }
}

/// The session at `OPEN`, the `after_ready`-th to open since ready.
fn session(after_ready: u32) -> Option<SessionPosition> {
    Some(SessionPosition {
        open_ns: OPEN,
        after_ready,
    })
}

fn held<'a>(trigger: &'a [Bar], d1: &'a [Bar], session: Option<SessionPosition>) -> Held<'a> {
    Held {
        trigger,
        d1,
        session,
    }
}

#[test]
fn rule_and_constants() {
    assert_eq!(SETUP_ENTRY_RULE, "setup-entry.2026-10-21.1");
    // T4's band is the pullback band (100 bp, the host's LEG_ARMING_BAND_BP); T2 arms on the
    // breakout geometry's 10 bp clean break.
    assert_eq!(T4_BAND_BP, 100);
    assert_eq!(LEVEL_BUFFER_BP, 10);
    assert_eq!((T1_RANGE_NS, T1_WINDOW_END_NS), (5 * MIN, 30 * MIN));
}

#[test]
fn only_t2_needs_rvol() {
    for timing in TIMINGS {
        assert_eq!(
            needs_rvol(timing),
            timing == Timing::LineCross,
            "{timing:?}"
        );
    }
}

#[test]
fn t2_arms_on_the_clean_break_and_fires_on_the_line() {
    // (latest trigger close, arm, fire): E × 1.001 = 10 010.
    for (close, arm, fire) in [
        (10_010, true, true),
        (10_009, false, true),
        (10_000, false, true),
        (9_999, false, false),
    ] {
        let lane = [bar(OPEN + MIN, close, close, close)];
        let got = arm_fire(
            Timing::LineCross,
            &scenario(),
            &held(&lane, &[], session(1)),
        );
        assert_eq!(got, Ok(Some(ArmFire { arm, fire })), "close {close}");
    }
    let nothing = arm_fire(Timing::LineCross, &scenario(), &held(&[], &[], session(1)));
    assert_eq!(nothing, Ok(None), "no trigger bar: unknown");
}

#[test]
fn t4_fires_inside_the_band_over_x() {
    // E × 1.01 = 10 100 (inclusive); X × (1 − 0.005) = 8 955 (exclusive).
    for (close, buffer_bp, fire) in [
        (10_100, 50, true),
        (10_101, 50, false),
        (9_500, 50, true),
        (8_956, 50, true),
        (8_955, 50, false),
        (9_001, 0, true),
        (9_000, 0, false),
    ] {
        let got = t4_fire(won(close), won(10_000), won(9_000), buffer_bp);
        assert_eq!(got, Ok(fire), "close {close}, buffer {buffer_bp}");
    }
    let lane = [bar(OPEN + MIN, 10_101, 10_101, 10_101)];
    let got = arm_fire(
        Timing::LimitAtLine,
        &scenario(),
        &held(&lane, &[], session(1)),
    );
    assert_eq!(
        got,
        Ok(Some(ArmFire {
            arm: false,
            fire: false
        }))
    );
    let lane = [bar(OPEN + MIN, 10_100, 10_100, 10_100)];
    let got = arm_fire(
        Timing::LimitAtLine,
        &scenario(),
        &held(&lane, &[], session(1)),
    );
    assert_eq!(
        got,
        Ok(Some(ArmFire {
            arm: true,
            fire: true
        }))
    );
    let nothing = arm_fire(
        Timing::LimitAtLine,
        &scenario(),
        &held(&[], &[], session(1)),
    );
    assert_eq!(nothing, Ok(None));
}

#[test]
fn t3_fires_on_a_daily_close_at_e_in_a_session_after_ready() {
    let daily = |close: i64| [ohlc(OPEN - DAY, close, close, close, close)];
    let fire = |close: i64, at: Option<SessionPosition>| {
        t3_fire(won(10_000), won(9_000), 50, at, &daily(close))
    };
    assert_eq!(fire(10_000, session(1)), Ok(Some(true)));
    assert_eq!(fire(9_999, session(1)), Ok(Some(false)));
    assert_eq!(
        fire(10_000, session(2)),
        Ok(Some(true)),
        "checked every session"
    );
    assert_eq!(
        fire(10_000, session(0)),
        Ok(Some(false)),
        "opened before ready"
    );
    assert_eq!(fire(10_000, None), Ok(Some(false)), "in no regular session");
    assert_eq!(
        t3_fire(won(10_000), won(9_000), 50, session(1), &[]),
        Ok(None),
        "no daily bar: unknown"
    );
    let d1 = daily(10_000);
    let got = arm_fire(
        Timing::CloseConfirm,
        &scenario(),
        &held(&[], &d1, session(1)),
    );
    assert_eq!(
        got,
        Ok(Some(ArmFire {
            arm: true,
            fire: true
        }))
    );
}

#[test]
fn t5_fires_once_a_high_since_ready_reaches_e() {
    let before = bar(READY - MIN, 10_500, 9_000, 9_500); // reached E, but before ready
    let short = bar(OPEN + MIN, 9_999, 9_500, 9_600);
    let reach = bar(OPEN + 2 * MIN, 10_000, 9_500, 9_600);
    let e = won(10_000);
    assert_eq!(t5_fire(e, READY, &[before, short]), Ok(Some(false)));
    assert_eq!(t5_fire(e, READY, &[before, short, reach]), Ok(Some(true)));
    assert_eq!(
        t5_fire(e, READY, &[short]),
        Ok(None),
        "the lane no longer covers ready"
    );
    assert_eq!(t5_fire(e, READY, &[reach]), Ok(Some(true)));
    assert_eq!(t5_fire(e, READY, &[]), Ok(None));
    let lane = [before, short, reach];
    let got = arm_fire(Timing::SignalBar, &scenario(), &held(&lane, &[], None));
    assert_eq!(
        got,
        Ok(Some(ArmFire {
            arm: true,
            fire: true
        }))
    );
}

#[test]
fn t6_fires_only_in_the_first_session_after_ready() {
    assert!(!t6_fire(None));
    assert!(!t6_fire(session(0)));
    assert!(t6_fire(session(1)));
    assert!(!t6_fire(session(2)));
    for (at, fire) in [(session(1), true), (session(2), false)] {
        let got = arm_fire(Timing::AtClose, &scenario(), &held(&[], &[], at));
        assert_eq!(got, Ok(Some(ArmFire { arm: fire, fire })), "{at:?}");
    }
}

/// The M1 lane: the previous session's last bar (so the lane covers the open), then one bar per
/// `(minutes after the open, high)`.
fn m1(minutes: &[(i64, i64)]) -> Vec<Bar> {
    let mut lane = vec![bar(OPEN - DAY + 389 * MIN, 9_900, 9_800, 9_850)];
    lane.extend(
        minutes
            .iter()
            .map(|&(m, high)| bar(OPEN + m * MIN, high, high - 100, high - 1)),
    );
    lane
}

#[test]
fn t1_fires_on_the_opening_range_break_inside_its_window() {
    let e = won(10_000);
    // The first five minutes: ORH = 10 050, over E.
    let range = [
        (0, 10_020),
        (1, 10_050),
        (2, 10_010),
        (3, 10_000),
        (4, 10_030),
    ];
    let with = |window: &[(i64, i64)]| {
        let mut minutes = range.to_vec();
        minutes.extend_from_slice(window);
        m1(&minutes)
    };
    let fire = |lane: &[Bar]| t1_fire(e, session(1), lane);
    assert_eq!(fire(&with(&[])), Ok(Some(false)), "the window is not open");
    assert_eq!(
        fire(&with(&[(5, 10_049)])),
        Ok(Some(false)),
        "over E, under ORH"
    );
    assert_eq!(fire(&with(&[(5, 10_050)])), Ok(Some(true)), "at ORH");
    assert_eq!(
        fire(&with(&[(29, 10_050)])),
        Ok(Some(true)),
        "last window minute"
    );
    assert_eq!(
        fire(&with(&[(30, 10_050)])),
        Ok(Some(false)),
        "the window closed"
    );
    assert_eq!(
        fire(&with(&[(6, 10_060), (7, 10_000)])),
        Ok(Some(true)),
        "an earlier bar of the window reached it"
    );
    // ORH under E: E is the line.
    let low_range = [(0, 9_950), (1, 9_950), (2, 9_950), (3, 9_950), (4, 9_950)];
    let low = |window: (i64, i64)| {
        let mut minutes = low_range.to_vec();
        minutes.push(window);
        m1(&minutes)
    };
    assert_eq!(fire(&low((5, 9_999))), Ok(Some(false)));
    assert_eq!(fire(&low((5, 10_000))), Ok(Some(true)));
    // Unknown, not false: the lane starts after the open, or holds no first-five-minute bar.
    let late: Vec<Bar> = [(2, 10_000), (3, 10_000), (5, 10_100)]
        .iter()
        .map(|&(m, high)| bar(OPEN + m * MIN, high, high - 100, high - 1))
        .collect();
    assert_eq!(fire(&late), Ok(None));
    assert_eq!(fire(&m1(&[(5, 10_100), (6, 10_100)])), Ok(None));
    assert_eq!(fire(&[]), Ok(None));
    // Only a session that opened after ready, and only inside a regular session.
    let lane = with(&[(5, 10_050)]);
    assert_eq!(t1_fire(e, session(0), &lane), Ok(Some(false)));
    assert_eq!(t1_fire(e, None, &lane), Ok(Some(false)));
    assert_eq!(t1_fire(e, session(2), &lane), Ok(Some(true)));
    let got = arm_fire(
        Timing::OpenRange,
        &scenario(),
        &held(&lane, &[], session(1)),
    );
    assert_eq!(
        got,
        Ok(Some(ArmFire {
            arm: true,
            fire: true
        }))
    );
}

#[test]
fn x_broken_on_a_daily_close_under_x_or_a_low_at_h_since_ready() {
    // The judged session closed under X × (1 − b) = 8 955 — before ready, so it does not count.
    let judged = ohlc(OPEN - DAY, 9_100, 9_200, 8_800, 8_900);
    let daily = |close: i64| [judged, ohlc(OPEN, close, close, close, close)];
    let quiet = bar(READY - MIN, 9_600, 9_500, 9_550);
    let s = scenario();
    let broken = |trigger: &[Bar], d1: &[Bar]| {
        x_broken(&s, &held(trigger, d1, session(1)), Ground::DailyAndIntraday)
    };
    assert_eq!(broken(&[quiet], &[judged]), Ok(Some(false)));
    assert_eq!(broken(&[quiet], &daily(8_954)), Ok(Some(true)));
    assert_eq!(broken(&[quiet], &daily(8_955)), Ok(Some(false)));
    // A trigger bar since ready at or under H = 8 500.
    let at_h = bar(OPEN + MIN, 9_000, 8_500, 8_600);
    let over_h = bar(OPEN + MIN, 9_000, 8_501, 8_600);
    assert_eq!(broken(&[quiet, at_h], &[judged]), Ok(Some(true)));
    assert_eq!(broken(&[quiet, over_h], &[judged]), Ok(Some(false)));
    // Before ready a low under H does not count either.
    let early = bar(READY - 2 * MIN, 9_000, 8_400, 8_600);
    assert_eq!(broken(&[early, quiet], &[judged]), Ok(Some(false)));
    // A lane that no longer covers ready: unknown unless a break is in view.
    assert_eq!(broken(&[over_h], &[judged]), Ok(None));
    assert_eq!(broken(&[at_h], &[judged]), Ok(Some(true)));
    assert_eq!(broken(&[quiet], &[]), Ok(None));
    // A completed day since ready that traded at H breaks on the D1 lane alone.
    let touched = [judged, ohlc(OPEN, 9_200, 9_300, 8_500, 9_100)];
    assert_eq!(broken(&[], &touched), Ok(Some(true)));
}

/// FIX-1021 §2-1: a setup candidate's resting limit needs no intraday lane — on the daily ground
/// an unbroken X is known from the D1 lane alone, and an intraday low at H still breaks it.
#[test]
fn x_broken_on_the_daily_ground_needs_no_intraday_lane() {
    let judged = ohlc(OPEN - DAY, 9_100, 9_200, 8_800, 8_900);
    let s = scenario();
    let daily = |trigger: &[Bar], d1: &[Bar]| {
        x_broken(&s, &held(trigger, d1, session(1)), Ground::Daily)
    };
    assert_eq!(daily(&[], &[judged]), Ok(Some(false)));
    let over_h = bar(OPEN + MIN, 9_000, 8_501, 8_600);
    let at_h = bar(OPEN + MIN, 9_000, 8_500, 8_600);
    assert_eq!(daily(&[over_h], &[judged]), Ok(Some(false)));
    assert_eq!(daily(&[at_h], &[judged]), Ok(Some(true)));
    assert_eq!(daily(&[], &[]), Ok(None), "no D1 lane cannot say X held");
}

#[test]
fn arm_is_fire_for_every_timing_but_t2() {
    let lanes: [Vec<Bar>; 3] = [
        vec![bar(OPEN + 5 * MIN, 10_005, 10_005, 10_005)],
        vec![bar(OPEN + 5 * MIN, 9_500, 9_500, 9_500)],
        m1(&[(0, 9_990), (5, 10_020)]),
    ];
    let d1 = [ohlc(OPEN - DAY, 10_000, 10_000, 10_000, 10_000)];
    for lane in &lanes {
        for at in [None, session(0), session(1), session(2)] {
            for timing in TIMINGS {
                if timing == Timing::LineCross {
                    continue;
                }
                if let Some(v) =
                    arm_fire(timing, &scenario(), &held(lane, &d1, at)).expect("well formed")
                {
                    assert_eq!(v.arm, v.fire, "{timing:?} {at:?}");
                }
            }
        }
    }
}

#[test]
fn mixed_scales_compare_exactly() {
    // E 10 000.00 and X 9 000.00 at scale 2 against whole-won closes.
    let (e2, x2) = (
        Fixed::new(1_000_000, 2).unwrap(),
        Fixed::new(900_000, 2).unwrap(),
    );
    assert_eq!(t4_fire(won(10_100), e2, x2, 50), Ok(true));
    assert_eq!(t4_fire(won(10_101), e2, x2, 50), Ok(false));
    let s = Scenario {
        entry: e2,
        invalidation: x2,
        hard_stop: Fixed::new(850_000, 2).unwrap(),
        ..scenario()
    };
    let lane = [bar(OPEN + MIN, 10_010, 10_010, 10_010)];
    let got = arm_fire(Timing::LineCross, &s, &held(&lane, &[], session(1)));
    assert_eq!(
        got,
        Ok(Some(ArmFire {
            arm: true,
            fire: true
        }))
    );
}

#[test]
fn malformed_inputs_are_refused() {
    let lane = [bar(OPEN + MIN, 10_000, 10_000, 10_000)];
    let refused = |s: Scenario, name: &str| {
        for timing in TIMINGS {
            let got = arm_fire(timing, &s, &held(&lane, &[], session(1)));
            assert!(
                matches!(&got, Err(KernelError::InvalidParameter { name: n, .. }) if *n == name),
                "{timing:?}: {got:?}"
            );
        }
        let got = x_broken(&s, &held(&lane, &[], session(1)), Ground::Daily);
        assert!(
            matches!(&got, Err(KernelError::InvalidParameter { name: n, .. }) if *n == name),
            "x_broken: {got:?}"
        );
    };
    refused(
        Scenario {
            hard_stop: won(9_000),
            ..scenario()
        },
        "scenario",
    );
    refused(
        Scenario {
            invalidation: won(10_000),
            ..scenario()
        },
        "scenario",
    );
    refused(
        Scenario {
            entry: won(0),
            ..scenario()
        },
        "entry",
    );
    refused(
        Scenario {
            buffer_bp: 10_000,
            ..scenario()
        },
        "buffer_bp",
    );
    // An intermediate past i128 is an overflow, never a wrapped comparison.
    let tiny = Fixed::new(1, 18).unwrap();
    assert_eq!(
        t4_fire(won(i64::MAX), tiny, tiny, 0),
        Err(KernelError::Overflow)
    );
    // A lane out of order is refused.
    let unordered = [
        bar(OPEN + 2 * MIN, 10_000, 10_000, 10_000),
        bar(OPEN + MIN, 10_000, 10_000, 10_000),
    ];
    assert_eq!(
        t5_fire(won(10_000), READY, &unordered),
        Err(KernelError::UnorderedBars(1))
    );
}
