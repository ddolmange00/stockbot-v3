//! Golden (S8 B, PLAN ladder 20 PURE KERNEL): market-breadth-internals parity
//! with `stockbot/market_data/breadth_internals.py`.
//!
//! Three tiers, per `plan/impl/IMP-20-KERNEL.md` §11:
//!
//! 1. **hand calculation** — [`small_panel_matches_hand_calculation`] derives
//!    every number of the six-symbol fixture in comments from the formula: the
//!    three A/D rows, the mean-close vote, the new-high/new-low comparison and
//!    each rounding;
//! 2. **Python parity** — every fixture in this file was fed to the Python
//!    original with `.venv/Scripts/python.exe` (2026-09-20) and produced these
//!    exact values, `to_dict` key order and blank-reason strings included;
//! 3. **adversarial** — a sample under `min_members`, a window longer than the
//!    axis, an all-flat panel, a symbol absent on the judged session, a symbol
//!    with no prior session, a split-like jump with and without the guard, a
//!    duplicate session, a duplicate symbol, reversed bar order, a mixed price
//!    scale and a broken session axis. Each asserts `None`/`Err`, never a `0`.
//!
//! Every statistic here is `+ - * /` over small integers, so `assert_eq!` on
//! `f64` is exact on both sides: the Rust literal and CPython's `repr` parse to
//! the same double.

use chrono::{Days, NaiveDate};
use stock_data::bar::Bar;
use stock_data::breadth::{
    BlankReason, BreadthField, BreadthInternalsAccumulator, BreadthInternalsParams,
    BreadthInternalsSnapshot, CaJump, breadth_measurement_contract, compute_breadth_internals,
};
use stock_data::error::KernelError;
use stock_domain::numeric::{Fixed, Price};

/// One day in nanoseconds, so fixture bars carry plausible timestamps. The
/// kernel never reads them — the session key is the injected [`NaiveDate`].
const DAY_NS: i64 = 86_400_000_000_000;

fn day(i: u64) -> NaiveDate {
    NaiveDate::from_ymd_opt(2024, 1, 1)
        .expect("2024-01-01 is a real date")
        .checked_add_days(Days::new(i))
        .expect("fixture date stays in range")
}

fn p(raw: i64) -> Price {
    Fixed::new(raw, 0).expect("scale 0 is in contract")
}

fn bar_at(i: u64, close: i64, high: i64, low: i64) -> (NaiveDate, Bar) {
    let bar = Bar::new(
        i as i64 * DAY_NS,
        p(close),
        p(high),
        p(low),
        p(close),
        1_000,
    )
    .expect("valid fixture bar");
    (day(i), bar)
}

/// `open = close`, `high = close + 2`, `low = close - 2`.
fn simple(i: u64, close: i64) -> (NaiveDate, Bar) {
    bar_at(i, close, close + 2, close - 2)
}

fn series(closes: &[i64]) -> Vec<(NaiveDate, Bar)> {
    closes
        .iter()
        .enumerate()
        .map(|(i, c)| simple(i as u64, *c))
        .collect()
}

fn view(owned: &[(String, Vec<(NaiveDate, Bar)>)]) -> Vec<(&str, &[(NaiveDate, Bar)])> {
    owned
        .iter()
        .map(|(s, bars)| (s.as_str(), bars.as_slice()))
        .collect()
}

// ───────────────────────────── the SMALL fixture ─────────────────────────────
//
// Six symbols over eight consecutive sessions (2024-01-01 .. 2024-01-08), every
// close an integer so each mean and ratio is exact.

const S1: [i64; 8] = [100, 101, 102, 103, 104, 105, 106, 110];
const S2: [i64; 8] = [100, 99, 98, 97, 96, 95, 94, 90];
const S3: [i64; 8] = [100, 100, 100, 100, 100, 100, 100, 100];
const S4: [i64; 8] = [100, 102, 101, 103, 102, 104, 103, 105];
const S5: [i64; 8] = [100, 98, 99, 97, 98, 96, 97, 95];
const S6: [i64; 8] = [100, 101, 100, 101, 100, 101, 100, 101];

fn small_sessions() -> Vec<NaiveDate> {
    (0..8).map(day).collect()
}

fn small_panel() -> Vec<(String, Vec<(NaiveDate, Bar)>)> {
    [
        ("S1", S1),
        ("S2", S2),
        ("S3", S3),
        ("S4", S4),
        ("S5", S5),
        ("S6", S6),
    ]
    .into_iter()
    .map(|(name, closes)| (name.to_string(), series(&closes)))
    .collect()
}

/// `ma_windows=(3,)`, `high_low_window=4`, `ad_smoothing_sessions=3`,
/// `min_members=3`, `min_window_coverage=0.75` — short enough to check by hand.
fn small_params() -> BreadthInternalsParams {
    BreadthInternalsParams::new(&[3], 4, 3, 3, 0.75).expect("small params are in contract")
}

/// A +-30% adjacent-close move, i.e. the KR price-limit shape of
/// `has_corporate_action_jump`. Injected, never owned by the kernel.
fn ca_jump(series: &[(NaiveDate, f64)]) -> bool {
    series
        .windows(2)
        .any(|w| w[0].1 > 0.0 && (w[1].1 / w[0].1 - 1.0).abs() >= 0.3)
}

fn run(
    panel: &[(String, Vec<(NaiveDate, Bar)>)],
    sessions: &[NaiveDate],
    params: BreadthInternalsParams,
    guard: Option<CaJump<'_>>,
) -> Option<BreadthInternalsSnapshot> {
    compute_breadth_internals(&view(panel), sessions, params, guard)
        .expect("fixture is well formed")
}

// ────────────────────────────── 1. happy path ────────────────────────────────

/// Every number below is derived from the fixture, then confirmed against the
/// Python original.
///
/// A/D, each session against the one before it on the axis:
///
/// * d5 (`20240106`): S1 105>104 adv, S2 95<96 dec, S3 100=100 unc,
///   S4 104>102 adv, S5 96<98 dec, S6 101>100 adv → 3/2/1,
///   net `(3-2)/5*100 = 20.0`;
/// * d6: S1 adv, S2 dec, S3 unc, S4 103<104 dec, S5 97>96 adv, S6 100<101 dec
///   → 2/3/1, net `-20.0`;
/// * d7 (judged): S1 110>106 adv, S2 90<94 dec, S3 unc, S4 105>103 adv,
///   S5 95<97 dec, S6 101>100 adv → 3/2/1, net `20.0`.
///
/// `member_count = 3+2+1 = 6`; `advance_decline_ratio = round(3/2, 3) = 1.5`;
/// `net_advance_pct_ma = round((20.0 - 20.0 + 20.0)/3, 3) = round(6.666…, 3)
/// = 6.667`.
///
/// Mean close over the trailing 3 sessions (d5, d6, d7), anchor above it?
/// S1 `321/3 = 107` < 110 ✓, S2 `279/3 = 93` > 90 ✗, S3 `100` = 100 ✗
/// (strict `>`), S4 `312/3 = 104` < 105 ✓, S5 `288/3 = 96` > 95 ✗,
/// S6 `302/3 = 100.666…` < 101 ✓ → `3/6`, `round(50.0, 3) = 50.0`.
///
/// New high/low over the trailing 4 sessions (d4..d7), judged session excluded
/// from the comparison: highs are `close+2`, lows `close-2`.
/// S1 high 112 > max(106,107,108) ✓; S4 high 107 > max(104,106,105) ✓;
/// S2 low 88 < min(94,93,92) ✓; S5 low 93 < min(96,94,95) ✓; S3 and S6 neither.
/// → 2 highs, 2 lows out of 6: `round(2/6*100, 3) = 33.333`,
/// `net = round(0/6*100, 3) = 0.0`, `nh_nl_ratio = round(2/4, 4) = 0.5`.
///
/// No guard was injected, so the one blank reason is `CA_GUARD_NOT_INJECTED`;
/// the axis (8) already exceeds `required_sessions` (`max(3,4,3)+1 = 5`).
#[test]
fn small_panel_matches_hand_calculation() {
    let panel = small_panel();
    let snap = run(&panel, &small_sessions(), small_params(), None).expect("sample clears min");

    assert_eq!(snap.session, day(7));
    assert_eq!(snap.member_count, 6);
    assert_eq!(snap.advance_decline.advances, 3);
    assert_eq!(snap.advance_decline.declines, 2);
    assert_eq!(snap.advance_decline.unchanged, 1);
    assert_eq!(snap.advance_decline.net_advance_pct, Some(20.0));
    assert_eq!(snap.advance_decline_ratio, Some(1.5));
    assert_eq!(snap.net_advance_pct_ma, Some(6.667));
    assert_eq!(snap.smoothing_sessions, 3);
    assert_eq!(snap.smoothing_sessions_used, 3);
    assert_eq!(snap.smoothing_blank_reason, None);

    let rows = &snap.session_advance_decline;
    assert_eq!(rows.len(), 3);
    assert_eq!(
        rows.iter()
            .map(|r| (
                r.session,
                r.advances,
                r.declines,
                r.unchanged,
                r.net_advance_pct
            ))
            .collect::<Vec<_>>(),
        vec![
            (day(5), 3, 2, 1, Some(20.0)),
            (day(6), 2, 3, 1, Some(-20.0)),
            (day(7), 3, 2, 1, Some(20.0)),
        ]
    );

    assert_eq!(snap.moving_average.len(), 1);
    let ma = snap.moving_average[0];
    assert_eq!((ma.window, ma.above, ma.counted), (3, 3, 6));
    assert_eq!(ma.pct, Some(50.0));
    assert_eq!(ma.blank_reason, None);

    let nhl = snap.new_high_low;
    assert_eq!(
        (nhl.window, nhl.new_highs, nhl.new_lows, nhl.counted),
        (4, 2, 2, 6)
    );
    assert_eq!(nhl.new_high_pct, Some(33.333));
    assert_eq!(nhl.new_low_pct, Some(33.333));
    assert_eq!(nhl.net_new_high_pct, Some(0.0));
    assert_eq!(nhl.nh_nl_ratio, Some(0.5));
    assert_eq!(nhl.blank_reason, None);

    assert_eq!(snap.symbols_seen, 6);
    assert_eq!(snap.absent_at_session, 0);
    assert_eq!(snap.ad_missing_prior, 0);
    assert_eq!(snap.ad_corporate_action_suspect, 0);
    assert_eq!(snap.corporate_action_suspect, 0);
    assert_eq!(snap.blank_reasons, vec![BlankReason::NoCaGuard]);
}

/// The `to_dict` port: key order and values byte-for-byte as Python emitted
/// them, `above_ma3_*` flattening included.
#[test]
fn small_panel_flat_dict_matches_python_to_dict() {
    let panel = small_panel();
    let snap = run(&panel, &small_sessions(), small_params(), None).expect("sample clears min");

    let expected: Vec<(&str, BreadthField)> = vec![
        ("session", BreadthField::Session("20240108".to_string())),
        ("member_count", BreadthField::Count(6)),
        ("advances", BreadthField::Count(3)),
        ("declines", BreadthField::Count(2)),
        ("unchanged", BreadthField::Count(1)),
        ("advance_decline_ratio", BreadthField::Stat(Some(1.5))),
        ("net_advance_pct", BreadthField::Stat(Some(20.0))),
        ("net_advance_pct_ma", BreadthField::Stat(Some(6.667))),
        ("smoothing_sessions", BreadthField::Count(3)),
        ("smoothing_sessions_used", BreadthField::Count(3)),
        ("above_ma3_pct", BreadthField::Stat(Some(50.0))),
        ("above_ma3_counted", BreadthField::Count(6)),
        ("high_low_window", BreadthField::Count(4)),
        ("new_high_count", BreadthField::Count(2)),
        ("new_low_count", BreadthField::Count(2)),
        ("new_high_low_counted", BreadthField::Count(6)),
        ("new_high_pct", BreadthField::Stat(Some(33.333))),
        ("new_low_pct", BreadthField::Stat(Some(33.333))),
        ("net_new_high_pct", BreadthField::Stat(Some(0.0))),
        ("nh_nl_ratio", BreadthField::Stat(Some(0.5))),
        ("symbols_seen", BreadthField::Count(6)),
        ("absent_at_session", BreadthField::Count(0)),
        ("ad_missing_prior", BreadthField::Count(0)),
        ("ad_corporate_action_suspect", BreadthField::Count(0)),
        ("corporate_action_suspect", BreadthField::Count(0)),
        (
            "blank_reasons",
            BreadthField::Reasons(vec!["CA_GUARD_NOT_INJECTED".to_string()]),
        ),
    ];
    let actual = snap.to_flat_dict();
    assert_eq!(actual.len(), expected.len());
    for (got, want) in actual.iter().zip(expected) {
        assert_eq!((got.0.as_str(), got.1.clone()), (want.0, want.1));
    }
}

/// Eight symbols x 260 sessions through the **default** window set
/// (`20/50/200`, 252-session highs/lows, 10-session smoothing), with
/// `min_members` lowered to 5 so a small universe still reports.
///
/// Closes are `1000 + 100s + (s-3)i + ((i(s+1)) mod 7) - 3`: symbols 0..2 drift
/// down, 3 is flat under a 7-session wobble and 4..7 drift up, so half the
/// universe sits above every mean and both tails of the 52-week range are hit.
/// Values below are the Python original's output for this exact panel.
#[test]
fn panel8_default_windows_match_python() {
    let panel: Vec<(String, Vec<(NaiveDate, Bar)>)> = (0..8_i64)
        .map(|s| {
            let (base, step) = (1000 + 100 * s, s - 3);
            let bars = (0..260_i64)
                .map(|i| {
                    let close = base + step * i + ((i * (s + 1)) % 7) - 3;
                    bar_at(i as u64, close, close + 5 + i % 3, close - 5 - (i + s) % 3)
                })
                .collect();
            (format!("P{s}"), bars)
        })
        .collect();
    let sessions: Vec<NaiveDate> = (0..260).map(day).collect();
    let params = BreadthInternalsParams::new(&[20, 50, 200], 252, 10, 5, 0.9)
        .expect("panel8 params are in contract");

    let snap = run(&panel, &sessions, params, None).expect("sample clears min");

    assert_eq!(snap.session, day(259)); // 2024-09-16
    assert_eq!(snap.member_count, 8);
    assert_eq!(snap.advance_decline.advances, 2);
    assert_eq!(snap.advance_decline.declines, 6);
    assert_eq!(snap.advance_decline.unchanged, 0);
    assert_eq!(snap.advance_decline_ratio, Some(0.333));
    assert_eq!(snap.advance_decline.net_advance_pct, Some(-50.0));
    assert_eq!(snap.net_advance_pct_ma, Some(8.214));
    assert_eq!(snap.smoothing_sessions, 10);
    assert_eq!(snap.smoothing_sessions_used, 10);

    assert_eq!(
        snap.session_advance_decline
            .iter()
            .map(|r| (r.advances, r.declines, r.unchanged, r.net_advance_pct))
            .collect::<Vec<_>>(),
        vec![
            (4, 3, 1, Some(14.286)),
            (4, 3, 1, Some(14.286)),
            (2, 6, 0, Some(-50.0)),
            (6, 1, 1, Some(71.429)),
            (4, 3, 1, Some(14.286)),
            (4, 3, 1, Some(14.286)),
            (5, 3, 0, Some(25.0)),
            (4, 3, 1, Some(14.286)),
            (4, 3, 1, Some(14.286)),
            (2, 6, 0, Some(-50.0)),
        ]
    );
    assert_eq!(snap.session_advance_decline[0].session, day(250));
    assert_eq!(snap.session_advance_decline[9].session, day(259));

    assert_eq!(
        snap.moving_average
            .iter()
            .map(|ma| (ma.window, ma.counted, ma.pct))
            .collect::<Vec<_>>(),
        vec![
            (20, 8, Some(50.0)),
            (50, 8, Some(50.0)),
            (200, 8, Some(50.0))
        ]
    );
    let nhl = snap.new_high_low;
    assert_eq!(
        (nhl.window, nhl.new_highs, nhl.new_lows, nhl.counted),
        (252, 2, 3, 8)
    );
    assert_eq!(nhl.new_high_pct, Some(25.0));
    assert_eq!(nhl.new_low_pct, Some(37.5));
    assert_eq!(nhl.net_new_high_pct, Some(-12.5));
    assert_eq!(nhl.nh_nl_ratio, Some(0.4));
    assert_eq!(snap.blank_reasons, vec![BlankReason::NoCaGuard]);
}

// ──────────────────── 2. corporate-action guard behaviour ────────────────────

/// A symbol that halves overnight (`200 -> 100`, a 2:1 split) is removed from
/// the judged session's A/D **and** from every window axis once the guard is
/// injected; without the guard it is counted as a genuine decline and drags
/// three axes with it.
///
/// With the guard: `ad_corporate_action_suspect = 1` (the anchor session),
/// `corporate_action_suspect = 1` (both the 4- and the 3-session window are
/// dirty, so the symbol clears no axis), `symbols_seen = 7`, and
/// `CA_GUARD_NOT_INJECTED` is gone. The split symbol is flat on d5 and d6, so
/// those rows gain one `unchanged` each while their net stays put.
#[test]
fn corporate_action_guard_drops_the_split_symbol() {
    let mut panel = small_panel();
    panel.push((
        "S7".to_string(),
        series(&[200, 200, 200, 200, 200, 200, 200, 100]),
    ));
    let guard: CaJump = &ca_jump;

    let on = run(&panel, &small_sessions(), small_params(), Some(guard)).expect("clears min");
    assert_eq!(on.symbols_seen, 7);
    assert_eq!(on.member_count, 6);
    assert_eq!(on.ad_corporate_action_suspect, 1);
    assert_eq!(on.corporate_action_suspect, 1);
    assert_eq!(on.ad_missing_prior, 0);
    assert_eq!(on.absent_at_session, 0);
    assert_eq!(
        on.session_advance_decline
            .iter()
            .map(|r| (r.advances, r.declines, r.unchanged, r.net_advance_pct))
            .collect::<Vec<_>>(),
        vec![
            (3, 2, 2, Some(20.0)),
            (2, 3, 2, Some(-20.0)),
            (3, 2, 1, Some(20.0)),
        ]
    );
    assert_eq!(on.moving_average[0].counted, 6);
    assert_eq!(on.new_high_low.counted, 6);
    assert_eq!(
        on.blank_reasons,
        vec![BlankReason::AdCorporateAction { symbols: 1 }]
    );

    let off = run(&panel, &small_sessions(), small_params(), None).expect("clears min");
    assert_eq!(off.member_count, 7);
    assert_eq!(off.advance_decline.declines, 3);
    assert_eq!(off.advance_decline_ratio, Some(1.0));
    assert_eq!(off.advance_decline.net_advance_pct, Some(0.0));
    assert_eq!(off.net_advance_pct_ma, Some(0.0));
    assert_eq!(off.moving_average[0].counted, 7);
    assert_eq!(off.moving_average[0].pct, Some(42.857));
    assert_eq!(off.new_high_low.counted, 7);
    assert_eq!(off.new_high_low.new_lows, 3);
    assert_eq!(off.new_high_low.net_new_high_pct, Some(-14.286));
    assert_eq!(off.new_high_low.nh_nl_ratio, Some(0.4));
    assert_eq!(off.ad_corporate_action_suspect, 0);
    assert_eq!(off.corporate_action_suspect, 0);
    assert_eq!(off.blank_reasons, vec![BlankReason::NoCaGuard]);
}

// ───────────────────────── 3. boundary / honest absence ──────────────────────

/// Six symbols against the default `min_members = 20`: the answer is `None`,
/// not a snapshot of six.
#[test]
fn sample_below_min_members_is_none() {
    let panel = small_panel();
    assert!(
        run(
            &panel,
            &small_sessions(),
            BreadthInternalsParams::default(),
            None
        )
        .is_none()
    );
}

/// A 20-session high/low window over an 8-session axis measures nobody:
/// `counted = 0`, every percentage `None` (never `0.0`), and the axis shortfall
/// is reported as `WINDOW_SESSIONS_SHORT:8/21` beside `SUB_MIN_MEMBERS:0/3`.
/// The 3-session mean axis is unaffected.
#[test]
fn window_longer_than_the_axis_blanks_that_axis_only() {
    let panel = small_panel();
    let params = BreadthInternalsParams::new(&[3], 20, 3, 3, 0.75).expect("in contract");
    assert_eq!(params.required_sessions(), 21);

    let snap = run(&panel, &small_sessions(), params, None).expect("clears min");
    assert_eq!(snap.moving_average[0].pct, Some(50.0));

    let nhl = snap.new_high_low;
    assert_eq!(
        (nhl.window, nhl.new_highs, nhl.new_lows, nhl.counted),
        (20, 0, 0, 0)
    );
    assert_eq!(nhl.new_high_pct, None);
    assert_eq!(nhl.new_low_pct, None);
    assert_eq!(nhl.net_new_high_pct, None);
    assert_eq!(nhl.nh_nl_ratio, None);
    assert_eq!(
        nhl.blank_reason,
        Some(BlankReason::SubMinMembers {
            counted: 0,
            required: 3
        })
    );
    assert_eq!(
        snap.blank_reasons,
        vec![
            BlankReason::NoCaGuard,
            BlankReason::WindowSessionsShort {
                sessions: 8,
                required: 21
            }
        ]
    );
    assert_eq!(
        snap.blank_reason_lines(),
        vec![
            "CA_GUARD_NOT_INJECTED".to_string(),
            "WINDOW_SESSIONS_SHORT:8/21".to_string(),
            "nhnl:SUB_MIN_MEMBERS:0/3".to_string(),
        ]
    );
}

/// Four symbols that never move: `advances = declines = 0` on every session, so
/// `net_advance_pct` and `advance_decline_ratio` are `None` and the smoothing
/// average is refused with `SMOOTHING_WINDOW_SHORT:0/3` — none of them folds to
/// `0.0` or to a neutral `0.5`.
///
/// The mean-close and new-high axes still report honestly: nobody is strictly
/// above a flat mean (`0.0` out of a real denominator of 4), nobody set a new
/// extreme, and `nh_nl_ratio` stays `None` because `0/(0+0)` is undefined.
#[test]
fn flat_panel_keeps_every_undefined_ratio_none() {
    let panel: Vec<(String, Vec<(NaiveDate, Bar)>)> = (0..4)
        .map(|k| (format!("F{k}"), series(&[100; 8])))
        .collect();

    let snap = run(&panel, &small_sessions(), small_params(), None).expect("clears min");
    assert_eq!(snap.member_count, 4);
    assert_eq!(snap.advance_decline.advances, 0);
    assert_eq!(snap.advance_decline.declines, 0);
    assert_eq!(snap.advance_decline.unchanged, 4);
    assert_eq!(snap.advance_decline_ratio, None);
    assert_eq!(snap.advance_decline.net_advance_pct, None);
    assert_eq!(snap.net_advance_pct_ma, None);
    assert_eq!(snap.smoothing_sessions_used, 0);
    assert_eq!(
        snap.smoothing_blank_reason,
        Some(BlankReason::SmoothingWindowShort {
            used: 0,
            required: 3
        })
    );
    assert!(
        snap.session_advance_decline
            .iter()
            .all(|r| r.net_advance_pct.is_none())
    );

    assert_eq!(snap.moving_average[0].counted, 4);
    assert_eq!(snap.moving_average[0].pct, Some(0.0));
    let nhl = snap.new_high_low;
    assert_eq!((nhl.new_highs, nhl.new_lows, nhl.counted), (0, 0, 4));
    assert_eq!(nhl.new_high_pct, Some(0.0));
    assert_eq!(nhl.net_new_high_pct, Some(0.0));
    assert_eq!(nhl.nh_nl_ratio, None);
    assert_eq!(
        snap.blank_reason_lines(),
        vec![
            "CA_GUARD_NOT_INJECTED".to_string(),
            "smoothing:SMOOTHING_WINDOW_SHORT:0/3".to_string(),
        ]
    );
}

/// "No bar on the judged session" and "no bar on the session before it" are
/// different facts with different counters, and neither is repaired with a
/// carried-forward close.
///
/// `S8` stops after d6: it is `absent_at_session`, contributes to no axis at
/// all. `S9` has d0..d5 and d7 but no d6: it reaches the judged session, so it
/// is *not* absent, but its A/D is dropped (`ad_missing_prior = 1`). Its
/// window coverage then splits the two axes — 2 of the 3 mean-window sessions
/// is under `0.75*3 = 2.25` so the mean axis stays at 6, while 3 of the 4
/// high/low sessions meets `0.75*4 = 3.0` so that axis counts 7 and S9's d7
/// high (109 > 107) makes a third new high.
#[test]
fn absent_anchor_and_missing_prior_are_counted_separately() {
    let mut panel = small_panel();
    panel.push((
        "S8".to_string(),
        (0..7).map(|i| simple(i, 100 + i as i64)).collect(),
    ));
    panel.push((
        "S9".to_string(),
        [0_u64, 1, 2, 3, 4, 5, 7]
            .into_iter()
            .map(|i| simple(i, 100 + i as i64))
            .collect(),
    ));

    let snap = run(&panel, &small_sessions(), small_params(), None).expect("clears min");
    assert_eq!(snap.symbols_seen, 8);
    assert_eq!(snap.absent_at_session, 1);
    assert_eq!(snap.ad_missing_prior, 1);
    assert_eq!(snap.ad_corporate_action_suspect, 0);
    assert_eq!(snap.member_count, 6);
    assert_eq!(
        snap.session_advance_decline
            .iter()
            .map(|r| (r.advances, r.declines, r.unchanged, r.net_advance_pct))
            .collect::<Vec<_>>(),
        vec![
            (4, 2, 1, Some(33.333)),
            (2, 3, 1, Some(-20.0)),
            (3, 2, 1, Some(20.0)),
        ]
    );
    assert_eq!(snap.net_advance_pct_ma, Some(11.111));
    assert_eq!(snap.moving_average[0].counted, 6);
    assert_eq!(snap.new_high_low.counted, 7);
    assert_eq!(snap.new_high_low.new_highs, 3);
    assert_eq!(snap.new_high_low.new_lows, 2);
    assert_eq!(snap.new_high_low.new_high_pct, Some(42.857));
    assert_eq!(snap.new_high_low.nh_nl_ratio, Some(0.6));
    assert_eq!(
        snap.blank_reasons,
        vec![
            BlankReason::AdNoPriorSession { symbols: 1 },
            BlankReason::NoCaGuard
        ]
    );
}

// ────────────────────── 4. duplicates, order, malformed ──────────────────────

/// Two bars for the same session: the **last** pair wins, as the Python
/// `by_date[bar.date] = bar` assignment did. Replacing S1's `110` close with
/// `90` flips it from advance to decline, drops it below its own mean and turns
/// its new high into a new low — so a silent "first wins" would be visible.
#[test]
fn duplicate_session_keeps_the_last_bar() {
    let mut panel = small_panel();
    panel[0].1.push(simple(7, 90));

    let snap = run(&panel, &small_sessions(), small_params(), None).expect("clears min");
    assert_eq!(snap.member_count, 6);
    assert_eq!(snap.advance_decline.advances, 2);
    assert_eq!(snap.advance_decline.declines, 3);
    assert_eq!(snap.advance_decline_ratio, Some(0.667));
    assert_eq!(snap.advance_decline.net_advance_pct, Some(-20.0));
    assert_eq!(snap.net_advance_pct_ma, Some(-6.667));
    assert_eq!(snap.moving_average[0].above, 2);
    assert_eq!(snap.moving_average[0].pct, Some(33.333));
    assert_eq!(snap.new_high_low.new_highs, 1);
    assert_eq!(snap.new_high_low.new_lows, 3);
    assert_eq!(snap.new_high_low.new_high_pct, Some(16.667));
    assert_eq!(snap.new_high_low.new_low_pct, Some(50.0));
    assert_eq!(snap.new_high_low.net_new_high_pct, Some(-33.333));
    assert_eq!(snap.new_high_low.nh_nl_ratio, Some(0.25));
}

/// Re-feeding a symbol across a chunk boundary must not double-count: the
/// second `add` is dropped whole, even when it carries wildly different bars.
#[test]
fn duplicate_symbol_add_is_ignored() {
    let panel = small_panel();
    let sessions = small_sessions();
    let mut acc = BreadthInternalsAccumulator::new(&sessions, small_params(), None)
        .expect("axis is well formed");
    for (symbol, bars) in &panel {
        acc.add(symbol, bars).expect("fixture bars are well formed");
    }
    acc.add("S1", &series(&[900, 901, 902, 903, 904, 905, 906, 910]))
        .expect("duplicate add is a no-op");

    assert_eq!(acc.symbols_seen(), 6);
    assert_eq!(acc.sessions().len(), 8);
    let snap = acc.snapshot().expect("clears min");
    let baseline = run(&panel, &sessions, small_params(), None).expect("clears min");
    assert_eq!(snap, baseline);
}

/// Bars arriving newest-first are the same panel: the session key comes from
/// the caller, not from the position in the slice. This is deliberate Python
/// parity — its `by_date` dict was equally order-blind — and it is why this
/// kernel does **not** run `bar::check_series` over a symbol's bars.
#[test]
fn reversed_bar_order_is_the_same_panel() {
    let panel = small_panel();
    let reversed: Vec<(String, Vec<(NaiveDate, Bar)>)> = panel
        .iter()
        .map(|(s, bars)| {
            let mut b = bars.clone();
            b.reverse();
            (s.clone(), b)
        })
        .collect();

    let baseline = run(&panel, &small_sessions(), small_params(), None).expect("clears min");
    let shuffled = run(&reversed, &small_sessions(), small_params(), None).expect("clears min");
    assert_eq!(shuffled, baseline);
}

/// Two price scales inside one symbol are refused rather than compared as raw
/// ticks. Python had no scale to mix (its prices were `f64`), so this is a
/// Rust-side guard, not a ported rule.
#[test]
fn mixed_price_scale_within_a_symbol_is_refused() {
    let mut bars = series(&S1);
    let scaled = Bar::new(
        7 * DAY_NS,
        Fixed::new(11_000, 2).expect("scale 2 is in contract"),
        Fixed::new(11_200, 2).expect("scale 2 is in contract"),
        Fixed::new(10_800, 2).expect("scale 2 is in contract"),
        Fixed::new(11_000, 2).expect("scale 2 is in contract"),
        1_000,
    )
    .expect("valid bar");
    bars[7] = (day(7), scaled);

    let sessions = small_sessions();
    let mut acc = BreadthInternalsAccumulator::new(&sessions, small_params(), None)
        .expect("axis is well formed");
    assert_eq!(
        acc.add("S1", &bars),
        Err(KernelError::MixedScale { left: 0, right: 2 })
    );
}

/// A one-session axis, a descending axis and a repeated session are all refused
/// at construction — Python's three `_valid_sessions` `ValueError`s, minus the
/// `YYYYMMDD` string check that [`NaiveDate`] makes unnecessary.
#[test]
fn broken_session_axis_is_refused() {
    let params = small_params();
    for axis in [vec![day(0)], Vec::new()] {
        assert!(matches!(
            BreadthInternalsAccumulator::new(&axis, params.clone(), None),
            Err(KernelError::InvalidParameter {
                name: "sessions",
                ..
            })
        ));
    }
    for axis in [
        vec![day(1), day(0)],
        vec![day(0), day(1), day(1)],
        vec![day(0), day(2), day(1)],
    ] {
        assert!(matches!(
            BreadthInternalsAccumulator::new(&axis, params.clone(), None),
            Err(KernelError::InvalidParameter {
                name: "sessions",
                ..
            })
        ));
    }
}

/// One refusal case: the field the error must name, then the five
/// [`BreadthInternalsParams::new`] arguments in signature order.
type ParamCase = (&'static str, Vec<usize>, usize, usize, usize, f64);

/// Each `__post_init__` refusal, by name. A NaN coverage is refused exactly as
/// Python's `not (0.0 < nan <= 1.0)` refused it.
#[test]
fn params_outside_the_contract_are_refused() {
    let cases: Vec<ParamCase> = vec![
        ("ma_windows", vec![], 252, 10, 20, 0.9),
        ("ma_windows", vec![1, 20], 252, 10, 20, 0.9),
        ("ma_windows", vec![50, 20], 252, 10, 20, 0.9),
        ("ma_windows", vec![20, 20], 252, 10, 20, 0.9),
        ("high_low_window", vec![20], 1, 10, 20, 0.9),
        ("ad_smoothing_sessions", vec![20], 252, 0, 20, 0.9),
        ("min_members", vec![20], 252, 10, 0, 0.9),
        ("min_window_coverage", vec![20], 252, 10, 20, 0.0),
        ("min_window_coverage", vec![20], 252, 10, 20, 1.5),
        ("min_window_coverage", vec![20], 252, 10, 20, f64::NAN),
    ];
    for (name, windows, hl, smoothing, members, coverage) in cases {
        let got = BreadthInternalsParams::new(&windows, hl, smoothing, members, coverage);
        match got {
            Err(KernelError::InvalidParameter { name: got_name, .. }) => {
                assert_eq!(got_name, name, "wrong field refused for {windows:?}")
            }
            other => panic!("expected {name} refusal, got {other:?}"),
        }
    }
    assert!(BreadthInternalsParams::new(&[20, 50, 200], 252, 10, 20, 1.0).is_ok());
}

// ─────────────────────────── 5. contract surfaces ────────────────────────────

/// `required_sessions` = longest window + the one prior session A/D needs.
/// Python printed `5`, `253`, `253` and `21` for these four parameter sets.
#[test]
fn required_sessions_matches_python() {
    assert_eq!(small_params().required_sessions(), 5);
    assert_eq!(
        BreadthInternalsParams::new(&[20, 50, 200], 252, 10, 5, 0.9)
            .expect("in contract")
            .required_sessions(),
        253
    );
    assert_eq!(BreadthInternalsParams::default().required_sessions(), 253);
    assert_eq!(
        BreadthInternalsParams::new(&[3], 20, 3, 3, 0.75)
            .expect("in contract")
            .required_sessions(),
        21
    );
}

/// The Python dataclass defaults, field for field.
#[test]
fn default_params_are_the_python_defaults() {
    let d = BreadthInternalsParams::default();
    assert_eq!(d.ma_windows(), &[20, 50, 200]);
    assert_eq!(d.high_low_window(), 252);
    assert_eq!(d.ad_smoothing_sessions(), 10);
    assert_eq!(d.min_members(), 20);
    assert_eq!(d.min_window_coverage(), 0.9);
}

/// `BREADTH_MEASUREMENT_CONTRACT`, frozen before any observation exists.
#[test]
fn measurement_contract_is_the_frozen_prior() {
    let c = breadth_measurement_contract();
    assert_eq!(c.metric, "spearman_ic_vs_forward_market_return");
    assert_eq!(c.horizon_days, 1);
    assert_eq!(c.basis, "NEXT_OPEN_TO_CLOSE");
    assert_eq!(c.observation_unit, "DAY");
    assert_eq!(c.min_observations, 250);
    assert_eq!(c.min_abs_t, 2.0);
    assert_eq!(c.rule_version, "");
}

/// The blank-reason vocabulary: bare codes identical to the Python module
/// constants, rendered strings identical to its f-strings.
#[test]
fn blank_reason_codes_are_the_python_literals() {
    assert_eq!(BlankReason::NoCaGuard.code(), "CA_GUARD_NOT_INJECTED");
    assert_eq!(
        BlankReason::SubMinMembers {
            counted: 0,
            required: 0
        }
        .code(),
        "SUB_MIN_MEMBERS"
    );
    assert_eq!(
        BlankReason::AdNoPriorSession { symbols: 0 }.code(),
        "AD_NO_PRIOR_SESSION"
    );
    assert_eq!(
        BlankReason::AdCorporateAction { symbols: 0 }.code(),
        "AD_CORPORATE_ACTION_SUSPECT"
    );
    assert_eq!(
        BlankReason::SmoothingWindowShort {
            used: 0,
            required: 0
        }
        .code(),
        "SMOOTHING_WINDOW_SHORT"
    );
    assert_eq!(
        BlankReason::WindowSessionsShort {
            sessions: 0,
            required: 0
        }
        .code(),
        "WINDOW_SESSIONS_SHORT"
    );

    assert_eq!(BlankReason::NoCaGuard.to_string(), "CA_GUARD_NOT_INJECTED");
    assert_eq!(
        BlankReason::AdNoPriorSession { symbols: 3 }.to_string(),
        "AD_NO_PRIOR_SESSION:3"
    );
    assert_eq!(
        BlankReason::AdCorporateAction { symbols: 1 }.to_string(),
        "AD_CORPORATE_ACTION_SUSPECT:1"
    );
    assert_eq!(
        BlankReason::SubMinMembers {
            counted: 0,
            required: 3
        }
        .to_string(),
        "SUB_MIN_MEMBERS:0/3"
    );
    assert_eq!(
        BlankReason::SmoothingWindowShort {
            used: 0,
            required: 3
        }
        .to_string(),
        "SMOOTHING_WINDOW_SHORT:0/3"
    );
    assert_eq!(
        BlankReason::WindowSessionsShort {
            sessions: 8,
            required: 21
        }
        .to_string(),
        "WINDOW_SESSIONS_SHORT:8/21"
    );
}
