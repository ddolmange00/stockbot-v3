//! Golden (S8 B, PLAN ladder 20 PURE KERNEL): session-aligned resampling —
//! `stock_data::resample`: minute (and, since S-4b, second) bars onto the fixed
//! grid, and the calendar-bounded daily/weekly bars (`resample_sessions`).
//!
//! Parity target: `stockbot/market_data/bars/resample.py::resample_minute_bars`
//! (KST `09:00` anchor, `floor` bucket index from that anchor, completed buckets
//! only, bucket key = (trading day, index), no cross-day merge). The Python
//! original filters nothing inside the tape it is handed, so its behaviour is
//! `SessionPolicy::Extended` on the KR schedule — every parity fixture below
//! uses that policy, and the policy-specific fixtures state theirs explicitly.
//!
//! Every expected OHLCV number below is hand-computed from the constructed
//! series, not copied from an implementation run (`IMP-20-KERNEL.md` §11).

use std::collections::BTreeSet;

use chrono::{Datelike, NaiveDate};
use stock_data::bar::Bar;
use stock_data::calendar::session::SessionState;
use stock_data::calendar::{MarketCalendar, TradingDaySet, UsRuleCalendar};
use stock_data::error::KernelError;
use stock_data::resample::{
    BarLabel, IntervalClosed, ResampleSpec, ResampledBar, SessionContext, SessionInterval,
    SessionPolicy, SessionResampleSpec, SessionStateSet, fixed_width_ns, resample,
    resample_sessions, resample_until, session_interval, timeframe_minutes,
};
use stock_domain::arrow_schema::Timeframe;
use stock_domain::market::MarketId;
use stock_domain::numeric::{Fixed, Price};

const NS_PER_SEC: i64 = 1_000_000_000;
const NS_PER_MIN: i64 = 60 * NS_PER_SEC;
const NS_PER_HOUR: i64 = 60 * NS_PER_MIN;
const NS_PER_DAY: i64 = 24 * NS_PER_HOUR;

/// KST = UTC+9.
const KST_NS: i64 = 9 * NS_PER_HOUR;
/// KRX regular session open, 09:00 local.
const KR_OPEN_NS: i64 = 9 * NS_PER_HOUR;
/// NYSE regular session open, 09:30 local.
const US_OPEN_NS: i64 = 9 * NS_PER_HOUR + 30 * NS_PER_MIN;

/// Two arbitrary but adjacent epoch days, used as "day A" and "day B".
/// 2026-09-22 (Tue) and 2026-09-23 (Wed).
const DAY_A: i64 = 20_718;
const DAY_B: i64 = 20_719;
/// 2026-09-22 in New York: EDT, UTC-4.
const EDT_NS: i64 = -4 * NS_PER_HOUR;
/// 2026-11-27 (Fri), the day after Thanksgiving — a real NYSE early close.
const DAY_US_EARLY: i64 = 20_784;
/// 2026-11-27 in New York: EST, UTC-5.
const EST_NS: i64 = -5 * NS_PER_HOUR;

/// Exchange-local `day`/`hh:mm:ss` as a UTC epoch-ns instant.
fn ts_in(day: i64, hour: i64, minute: i64, second: i64, tz_offset_ns: i64) -> i64 {
    day * NS_PER_DAY + hour * NS_PER_HOUR + minute * NS_PER_MIN + second * NS_PER_SEC - tz_offset_ns
}

/// KST-local `day`/`hh:mm:ss` as a UTC epoch-ns instant.
fn ts(day: i64, hour: i64, minute: i64, second: i64) -> i64 {
    ts_in(day, hour, minute, second, KST_NS)
}

fn px(raw: i64) -> Price {
    Fixed::new(raw, 2).expect("scale 2 is in contract")
}

fn bar(ts_ns: i64, open: i64, high: i64, low: i64, close: i64, volume: i64) -> Bar {
    Bar::new(ts_ns, px(open), px(high), px(low), px(close), volume).expect("valid OHLCV")
}

/// One bar whose whole OHLC is `price` — the price identifies which source bar
/// landed in which bucket.
fn flat_bar(ts_ns: i64, price: i64, volume: i64) -> Bar {
    bar(ts_ns, price, price, price, price, volume)
}

fn kr_session() -> SessionContext {
    SessionContext {
        hours: None,
        market: MarketId::Kr,
        is_trading_day: true,
        early_close: false,
    }
}

#[test]
fn dated_session_anchors_fixed_daily_and_weekly_bars_at_the_actual_open() {
    use stock_data::calendar::{LocalMinute, SessionHours};
    let date = NaiveDate::from_ymd_opt(2026, 9, 22).unwrap();
    let mut hours = SessionHours::standard(MarketId::Kr, false);
    hours.open_auction = LocalMinute::new(9, 50).unwrap();
    hours.regular_open = LocalMinute::new(10, 0).unwrap();
    let cal = TradingDaySet::kr(
        BTreeSet::from([date]),
        (
            NaiveDate::from_ymd_opt(2026, 9, 21).unwrap(),
            NaiveDate::from_ymd_opt(2026, 9, 27).unwrap(),
        ),
        "dated-hours-fixture",
    )
    .unwrap()
    .with_session_hours(std::collections::BTreeMap::from([(date, hours)]))
    .unwrap();
    for tf in [Timeframe::D1, Timeframe::W1] {
        let interval = session_interval(tf, &cal, date).unwrap().unwrap();
        assert_eq!(interval.start_ns, ts(DAY_A, 10, 0, 0));
        assert_eq!(interval.end_ns, ts(DAY_A, 15, 30, 0));
    }
    let spec = ResampleSpec::for_trading_day(
        Timeframe::M1,
        Timeframe::M15,
        SessionPolicy::RegularOnly,
        &cal,
        ts(DAY_A, 10, 0, 0),
    )
    .unwrap();
    let tape = [
        flat_bar(ts(DAY_A, 9, 59, 0), 999, 999),
        flat_bar(ts(DAY_A, 10, 0, 0), 100, 10),
        flat_bar(ts(DAY_A, 10, 14, 0), 110, 20),
        flat_bar(ts(DAY_A, 10, 15, 0), 120, 30),
    ];
    let result = resample_until(&tape, &spec, ts(DAY_A, 10, 30, 0)).unwrap();
    assert_eq!(result.excluded_by_policy(), 1);
    assert_eq!(result.bars().len(), 2);
    assert_eq!(result.bars()[0].ts_ns(), ts(DAY_A, 10, 0, 0));
    assert_eq!(result.bars()[0].volume(), 30);
    assert_eq!(result.bars()[1].volume(), 30);
}

/// KR spec: M1 -> `target`, 09:00 session anchor, left-closed, start-labelled,
/// no grace, every session state admitted. This is exactly the Python
/// original's configuration.
fn kr_spec(target: Timeframe) -> ResampleSpec {
    ResampleSpec {
        source_tf: Timeframe::M1,
        target_tf: target,
        session_policy: SessionPolicy::Extended,
        session: kr_session(),
        session_anchor_offset_ns: KR_OPEN_NS,
        tz_offset_ns: KST_NS,
        interval_closed: IntervalClosed::Left,
        label: BarLabel::Start,
        late_tick_grace_ns: 0,
    }
}

/// The same spec under another session policy.
fn kr_spec_with(target: Timeframe, policy: SessionPolicy) -> ResampleSpec {
    ResampleSpec {
        session_policy: policy,
        ..kr_spec(target)
    }
}

/// Minute `i` of the 09:00 hour on `day`: open 1000+i, high 1005+i, low 995+i,
/// close 1001+i, volume 10+i.
fn ramp_minute(day: i64, i: i64) -> Bar {
    bar(
        ts(day, 9, i, 0),
        1000 + i,
        1005 + i,
        995 + i,
        1001 + i,
        10 + i,
    )
}

/// Finalized bars only — for the fixtures that do not assert on the policy count.
fn run(bars: &[Bar], spec: &ResampleSpec) -> Vec<ResampledBar> {
    resample(bars, spec)
        .expect("valid series and spec")
        .into_bars()
}

fn ts_of(out: &[ResampledBar]) -> Vec<i64> {
    out.iter().map(ResampledBar::ts_ns).collect()
}

fn opens_of(out: &[ResampledBar]) -> Vec<Price> {
    out.iter().map(ResampledBar::open).collect()
}

#[test]
fn timeframe_minutes_covers_only_fixed_width_grids() {
    assert_eq!(timeframe_minutes(Timeframe::M1), Some(1));
    assert_eq!(timeframe_minutes(Timeframe::M5), Some(5));
    assert_eq!(timeframe_minutes(Timeframe::M15), Some(15));
    assert_eq!(timeframe_minutes(Timeframe::M30), Some(30));
    assert_eq!(timeframe_minutes(Timeframe::H1), Some(60));
    // S1 is narrower than the source grid; D1/W1 need the trading calendar.
    assert_eq!(timeframe_minutes(Timeframe::S1), None);
    assert_eq!(timeframe_minutes(Timeframe::D1), None);
    assert_eq!(timeframe_minutes(Timeframe::W1), None);
}

/// Happy path. 60 minute bars 09:00..09:59 plus one witness bar at 10:00.
///
/// Hand-computed 09:00 hour: open = 1000 (i=0), high = max(1005+i) = 1064,
/// low = min(995+i) = 995, close = 1001+59 = 1060,
/// volume = sum(10+i, i=0..59) = 60*10 + 59*60/2 = 600 + 1770 = 2370.
#[test]
fn completed_hour_bucket_aggregates_ohlcv_by_hand() {
    let mut bars: Vec<Bar> = (0..60).map(|i| ramp_minute(DAY_A, i)).collect();
    bars.push(bar(ts(DAY_A, 10, 0, 0), 2000, 2000, 2000, 2000, 7));

    let out = run(&bars, &kr_spec(Timeframe::H1));

    assert_eq!(out.len(), 1, "the 10:00 bucket is still forming");
    let h = out[0];
    assert_eq!(h.ts_ns(), ts(DAY_A, 9, 0, 0), "start label");
    assert_eq!(h.open(), px(1000));
    assert_eq!(h.high(), px(1064));
    assert_eq!(h.low(), px(995));
    assert_eq!(h.close(), px(1060));
    assert_eq!(h.volume(), 2370);
    assert_eq!(h.source_bar_count(), 60);
    assert_eq!(h.excluded_by_policy(), 0);
    assert_eq!(h.period_minutes(), 60);
    assert_eq!(h.revision(), 0, "this kernel finalizes a bucket once");
    // The payload re-enters the other kernels as an ordinary Bar.
    assert_eq!(h.bar().ts_ns(), h.ts_ns());
    assert_eq!(h.bar().price_scale(), 2);
}

/// Boundary: the witness is the last bar *inside* the bucket, so nothing is
/// final. Look-ahead safety costs the trailing bucket — by design.
#[test]
fn a_bucket_without_a_bar_past_its_end_is_withheld() {
    let bars: Vec<Bar> = (0..60).map(|i| ramp_minute(DAY_A, i)).collect();
    assert_eq!(bars.last().expect("non-empty").ts_ns(), ts(DAY_A, 9, 59, 0));

    let out = run(&bars, &kr_spec(Timeframe::H1));
    assert!(
        out.is_empty(),
        "09:59 < 10:00 end, so the hour is not final"
    );
}

/// Boundary: a bar exactly at the bucket end finalizes it (left-closed
/// `[start, end)`) and belongs to the *next* bucket, not this one.
#[test]
fn a_bar_exactly_at_the_end_closes_the_bucket_and_opens_the_next() {
    let bars = vec![
        bar(ts(DAY_A, 9, 0, 0), 100, 110, 90, 105, 1),
        bar(ts(DAY_A, 9, 4, 0), 105, 120, 100, 118, 2),
        // exactly 09:05 — opens the second M5 bucket
        bar(ts(DAY_A, 9, 5, 0), 118, 130, 118, 129, 4),
        bar(ts(DAY_A, 9, 10, 0), 129, 129, 129, 129, 8),
    ];

    let out = run(&bars, &kr_spec(Timeframe::M5));

    assert_eq!(ts_of(&out), vec![ts(DAY_A, 9, 0, 0), ts(DAY_A, 9, 5, 0)]);
    assert_eq!(out[0].source_bar_count(), 2);
    assert_eq!(out[0].close(), px(118), "09:04 close, not the 09:05 bar");
    assert_eq!(out[0].high(), px(120));
    assert_eq!(out[0].volume(), 3);
    assert_eq!(out[1].source_bar_count(), 1);
    assert_eq!(out[1].open(), px(118));
    assert_eq!(out[1].volume(), 4);
}

/// Pre-open bars sit at a negative bucket index and never merge into the
/// opening bucket (Python: `floor` division keeps them apart). Under
/// `Extended`, which is the Python configuration, they are admitted.
#[test]
fn pre_open_bars_form_their_own_bucket() {
    let bars = pre_open_tape();

    let out = run(&bars, &kr_spec(Timeframe::H1));

    assert_eq!(
        ts_of(&out),
        vec![ts(DAY_A, 8, 0, 0), ts(DAY_A, 9, 0, 0)],
        "index -1 spans 08:00-09:00"
    );
    assert_eq!(out[0].source_bar_count(), 2);
    assert_eq!(out[0].open(), px(500));
    assert_eq!(out[0].close(), px(508));
    assert_eq!(out[0].high(), px(510));
    assert_eq!(out[0].low(), px(495));
    assert_eq!(out[0].volume(), 8);
    assert_eq!(out[1].source_bar_count(), 2);
    assert_eq!(out[1].open(), px(600));
    assert_eq!(out[1].close(), px(630));
    assert_eq!(out[1].volume(), 24);
}

/// 08:30 (NXT pre) and 08:59 (KRX call auction) on day A, then the 09:00 hour.
fn pre_open_tape() -> Vec<Bar> {
    vec![
        bar(ts(DAY_A, 8, 30, 0), 500, 505, 495, 502, 3),
        bar(ts(DAY_A, 8, 59, 0), 502, 510, 500, 508, 5),
        bar(ts(DAY_A, 9, 0, 0), 600, 620, 600, 615, 11),
        bar(ts(DAY_A, 9, 59, 0), 615, 640, 610, 630, 13),
        bar(ts(DAY_A, 10, 0, 0), 630, 630, 630, 630, 1),
    ]
}

/// The same tape under `RegularOnly`: the 08:00 bucket disappears instead of
/// being published as a strategy-visible pre-market aggregate, and the two bars
/// it held are reported as excluded rather than dropped in silence.
#[test]
fn regular_only_removes_the_pre_open_bucket_and_counts_it() {
    let bars = pre_open_tape();

    let out = resample(
        &bars,
        &kr_spec_with(Timeframe::H1, SessionPolicy::RegularOnly),
    )
    .expect("valid series and spec");

    assert_eq!(
        ts_of(out.bars()),
        vec![ts(DAY_A, 9, 0, 0)],
        "08:30 is NXT pre, 08:59 is the call auction — neither is Regular"
    );
    assert_eq!(out.excluded_by_policy(), 2);
    let h = out.bars()[0];
    assert_eq!(h.source_bar_count(), 2, "09:00 and 09:59, unchanged");
    assert_eq!(
        h.excluded_by_policy(),
        0,
        "the excluded bars belong to the 08:00 bucket, not this one"
    );
    assert_eq!(h.open(), px(600));
    assert_eq!(h.close(), px(630));
    assert_eq!(h.volume(), 24);
}

/// Two trading days: same session index, different day -> different buckets.
#[test]
fn two_trading_days_are_never_merged() {
    let bars = vec![
        bar(ts(DAY_A, 9, 0, 0), 100, 110, 100, 105, 1),
        bar(ts(DAY_A, 9, 30, 0), 105, 115, 104, 112, 2),
        bar(ts(DAY_B, 9, 0, 0), 200, 210, 200, 205, 4),
        bar(ts(DAY_B, 9, 30, 0), 205, 215, 204, 212, 8),
        bar(ts(DAY_B, 10, 0, 0), 212, 212, 212, 212, 16),
    ];

    let out = run(&bars, &kr_spec(Timeframe::H1));

    assert_eq!(ts_of(&out), vec![ts(DAY_A, 9, 0, 0), ts(DAY_B, 9, 0, 0)]);
    assert_eq!(out[0].source_bar_count(), 2);
    assert_eq!(out[0].high(), px(115));
    assert_eq!(out[0].volume(), 3);
    assert_eq!(out[1].source_bar_count(), 2);
    assert_eq!(out[1].high(), px(215));
    assert_eq!(out[1].volume(), 12);
    assert_eq!(
        out[0].ts_ns() + NS_PER_DAY,
        out[1].ts_ns(),
        "one calendar day apart, no DST in KST"
    );
}

/// A gap inside a bucket is not zero-filled, and an empty bucket is not emitted.
/// `source_bar_count` is how a consumer sees the hole.
#[test]
fn empty_buckets_are_absent_and_thin_buckets_report_their_count() {
    let bars = vec![
        bar(ts(DAY_A, 9, 0, 0), 100, 110, 100, 105, 1),
        bar(ts(DAY_A, 9, 1, 0), 105, 106, 101, 102, 2),
        // 09:05-09:09 bucket has no bars at all
        bar(ts(DAY_A, 9, 10, 0), 102, 140, 102, 138, 4),
        bar(ts(DAY_A, 9, 11, 0), 138, 139, 130, 131, 8),
        bar(ts(DAY_A, 9, 15, 0), 131, 131, 131, 131, 1),
    ];

    let out = run(&bars, &kr_spec(Timeframe::M5));

    assert_eq!(
        ts_of(&out),
        vec![ts(DAY_A, 9, 0, 0), ts(DAY_A, 9, 10, 0)],
        "09:05 bucket is absent, never a zero bar"
    );
    for b in &out {
        assert_eq!(b.source_bar_count(), 2);
        assert_eq!(b.excluded_by_policy(), 0, "a hole is not a policy cut");
        assert_eq!(b.period_minutes(), 5);
        assert!(b.volume() > 0);
    }
    assert_eq!(out[1].high(), px(140));
    assert_eq!(out[1].low(), px(102));
    assert_eq!(out[1].close(), px(131));
    assert_eq!(out[1].volume(), 12);
}

/// Sub-minute timestamps floor into the same bucket the Python minute-floor
/// puts them in, on both sides of the anchor.
#[test]
fn sub_minute_timestamps_floor_into_the_same_buckets_as_python() {
    let bars = vec![
        // 08:59:30 -> delta -30s -> index -1 (08:00 bucket for H1)
        bar(ts(DAY_A, 8, 59, 30), 90, 95, 85, 92, 1),
        // 09:00:30 -> index 0
        bar(ts(DAY_A, 9, 0, 30), 100, 105, 99, 104, 2),
        bar(ts(DAY_A, 10, 0, 0), 104, 104, 104, 104, 1),
    ];

    let out = run(&bars, &kr_spec(Timeframe::H1));

    assert_eq!(ts_of(&out), vec![ts(DAY_A, 8, 0, 0), ts(DAY_A, 9, 0, 0)]);
    assert_eq!(out[0].source_bar_count(), 1);
    assert_eq!(out[1].source_bar_count(), 1);
}

/// `BarLabel::End` moves the stamp to the bucket end; nothing else changes.
#[test]
fn end_label_stamps_the_bucket_end() {
    let mut bars: Vec<Bar> = (0..60).map(|i| ramp_minute(DAY_A, i)).collect();
    bars.push(bar(ts(DAY_A, 10, 0, 0), 2000, 2000, 2000, 2000, 7));

    let spec = ResampleSpec {
        label: BarLabel::End,
        ..kr_spec(Timeframe::H1)
    };
    let out = run(&bars, &spec);

    assert_eq!(ts_of(&out), vec![ts(DAY_A, 10, 0, 0)]);
    assert_eq!(out[0].open(), px(1000));
    assert_eq!(out[0].close(), px(1060));
    assert_eq!(out[0].volume(), 2370);
}

/// A 60s grace window pushes the finalization witness from `end` to
/// `end + 60s`: the 10:00 bar no longer finalizes the 09:00 hour, the 10:01 one
/// does.
#[test]
fn late_tick_grace_delays_finalization() {
    let base: Vec<Bar> = (0..60).map(|i| ramp_minute(DAY_A, i)).collect();
    let spec = ResampleSpec {
        late_tick_grace_ns: 60 * NS_PER_SEC,
        ..kr_spec(Timeframe::H1)
    };

    let mut at_end = base.clone();
    at_end.push(bar(ts(DAY_A, 10, 0, 0), 2000, 2000, 2000, 2000, 7));
    assert!(
        run(&at_end, &spec).is_empty(),
        "10:00 is inside the grace window"
    );

    let mut past_grace = at_end.clone();
    past_grace.push(bar(ts(DAY_A, 10, 1, 0), 2000, 2000, 2000, 2000, 7));
    let out = run(&past_grace, &spec);
    assert_eq!(ts_of(&out), vec![ts(DAY_A, 9, 0, 0)]);
    assert_eq!(out[0].source_bar_count(), 60, "grace folds in no extra bar");

    // Grace 0 (the Python default) finalizes on the 10:00 bar.
    let out_zero = run(&at_end, &kr_spec(Timeframe::H1));
    assert_eq!(ts_of(&out_zero), vec![ts(DAY_A, 9, 0, 0)]);
}

/// A different exchange moves the whole session grid, with no hard-coded
/// `09:00` anywhere: US regular open 09:30 ET at UTC-4.
#[test]
fn session_anchor_and_tz_are_inputs_not_constants() {
    let us_ts = |hour: i64, minute: i64| ts_in(DAY_A, hour, minute, 0, EDT_NS);
    let spec = ResampleSpec {
        session: SessionContext {
            hours: None,
            market: MarketId::Us,
            is_trading_day: true,
            early_close: false,
        },
        session_anchor_offset_ns: US_OPEN_NS,
        tz_offset_ns: EDT_NS,
        ..kr_spec(Timeframe::M30)
    };
    let bars = vec![
        bar(us_ts(9, 30), 100, 110, 100, 108, 1),
        bar(us_ts(9, 59), 108, 112, 106, 111, 2),
        bar(us_ts(10, 0), 111, 111, 111, 111, 4),
    ];

    let out = run(&bars, &spec);

    assert_eq!(ts_of(&out), vec![us_ts(9, 30)]);
    assert_eq!(out[0].source_bar_count(), 2);
    assert_eq!(out[0].volume(), 3);
    assert_eq!(out[0].period_minutes(), 30);
}

/// Turnover: summed when every member reports it, absent when any member does
/// not. A partial sum would read downstream as a real traded value.
#[test]
fn turnover_sums_only_when_every_member_reports_it() {
    let with_turnover = |ts_ns: i64, close: i64, volume: i64, turnover: Option<i64>| {
        Bar::with_turnover(
            ts_ns,
            px(close),
            px(close),
            px(close),
            px(close),
            volume,
            turnover,
        )
        .expect("valid OHLCV")
    };
    let closing = with_turnover(ts(DAY_A, 9, 10, 0), 100, 1, Some(1));

    let complete = vec![
        with_turnover(ts(DAY_A, 9, 0, 0), 100, 2, Some(200)),
        with_turnover(ts(DAY_A, 9, 1, 0), 100, 3, Some(300)),
        closing,
    ];
    let out = run(&complete, &kr_spec(Timeframe::M5));
    assert_eq!(out[0].bar().turnover(), Some(500));

    let partial = vec![
        with_turnover(ts(DAY_A, 9, 0, 0), 100, 2, Some(200)),
        with_turnover(ts(DAY_A, 9, 1, 0), 100, 3, None),
        closing,
    ];
    let out = run(&partial, &kr_spec(Timeframe::M5));
    assert_eq!(
        out[0].bar().turnover(),
        None,
        "absent stays absent, never a partial sum"
    );
    assert_eq!(out[0].volume(), 5, "volume is still summed");
}

#[test]
fn empty_input_yields_no_bars() {
    let out = resample(&[], &kr_spec(Timeframe::H1)).expect("valid spec");
    assert!(out.bars().is_empty());
    assert_eq!(out.excluded_by_policy(), 0);
}

// ── session policy ─────────────────────────────────────────────────────────

/// One bar on each side of every KR session boundary, M5 buckets.
///
/// Hand-assigned buckets (anchor 09:00, 5-minute grid, `floor` index):
/// 08:30 → idx -6 [08:30], 08:59 → idx -1 [08:55], 09:00 → idx 0 [09:00],
/// 15:19 → idx 75 [15:15], 15:20 → idx 76 [15:20], 15:29 → idx 77 [15:25],
/// 15:30 → idx 78 [15:30], 15:40 → idx 80 [15:40], 15:45 → idx 81 [15:45]
/// (the witness; its own bucket ends 15:50 and is never final).
///
/// Hand-assigned states (`market_session.py` table): 08:30 NXT pre = PreOpen,
/// 08:59 call auction = OpenAuction, 09:00 and 15:19 continuous = Regular,
/// 15:20 / 15:29 / 15:30 closing = CloseAuction (15:30 is bar finality, not a
/// phase edge), 15:40 and 15:45 NXT after = AfterHours.
fn kr_boundary_tape() -> Vec<Bar> {
    vec![
        flat_bar(ts(DAY_A, 8, 30, 0), 50, 1),
        flat_bar(ts(DAY_A, 8, 59, 0), 100, 2),
        flat_bar(ts(DAY_A, 9, 0, 0), 200, 4),
        flat_bar(ts(DAY_A, 15, 19, 0), 300, 8),
        flat_bar(ts(DAY_A, 15, 20, 0), 400, 16),
        flat_bar(ts(DAY_A, 15, 29, 0), 500, 32),
        flat_bar(ts(DAY_A, 15, 30, 0), 600, 64),
        flat_bar(ts(DAY_A, 15, 40, 0), 700, 128),
        flat_bar(ts(DAY_A, 15, 45, 0), 800, 256),
    ]
}

#[test]
fn kr_session_boundaries_are_selected_by_policy() {
    let bars = kr_boundary_tape();
    let case = |policy: SessionPolicy| {
        resample(&bars, &kr_spec_with(Timeframe::M5, policy)).expect("valid series and spec")
    };

    // Extended = the Python behaviour: every print in the tape is a bar.
    let extended = case(SessionPolicy::Extended);
    assert_eq!(
        ts_of(extended.bars()),
        vec![
            ts(DAY_A, 8, 30, 0),
            ts(DAY_A, 8, 55, 0),
            ts(DAY_A, 9, 0, 0),
            ts(DAY_A, 15, 15, 0),
            ts(DAY_A, 15, 20, 0),
            ts(DAY_A, 15, 25, 0),
            ts(DAY_A, 15, 30, 0),
            ts(DAY_A, 15, 40, 0),
        ]
    );
    assert_eq!(extended.excluded_by_policy(), 0);
    assert_eq!(
        opens_of(extended.bars()),
        [50, 100, 200, 300, 400, 500, 600, 700].map(px).to_vec()
    );

    // RegularOnly: continuous matching only — 09:00 and 15:19 survive.
    let regular = case(SessionPolicy::RegularOnly);
    assert_eq!(
        ts_of(regular.bars()),
        vec![ts(DAY_A, 9, 0, 0), ts(DAY_A, 15, 15, 0)]
    );
    assert_eq!(opens_of(regular.bars()), [200, 300].map(px).to_vec());
    assert_eq!(
        regular.excluded_by_policy(),
        7,
        "08:30 08:59 15:20 15:29 15:30 15:40 15:45"
    );

    // RegularWithAuctions: the two single-price auctions come back, NXT does not.
    let auctions = case(SessionPolicy::RegularWithAuctions);
    assert_eq!(
        ts_of(auctions.bars()),
        vec![
            ts(DAY_A, 8, 55, 0),
            ts(DAY_A, 9, 0, 0),
            ts(DAY_A, 15, 15, 0),
            ts(DAY_A, 15, 20, 0),
            ts(DAY_A, 15, 25, 0),
            ts(DAY_A, 15, 30, 0),
        ]
    );
    assert_eq!(
        opens_of(auctions.bars()),
        [100, 200, 300, 400, 500, 600].map(px).to_vec()
    );
    assert_eq!(auctions.excluded_by_policy(), 3, "08:30 15:40 15:45");

    // Explicit: an arbitrary combination — the NXT windows alone.
    let nxt = case(
        SessionPolicy::explicit(&[SessionState::PreOpen, SessionState::AfterHours])
            .expect("non-empty"),
    );
    assert_eq!(
        ts_of(nxt.bars()),
        vec![ts(DAY_A, 8, 30, 0), ts(DAY_A, 15, 40, 0)]
    );
    assert_eq!(opens_of(nxt.bars()), [50, 700].map(px).to_vec());
    assert_eq!(
        nxt.excluded_by_policy(),
        6,
        "08:59 09:00 15:19 15:20 15:29 15:30"
    );

    // Every emitted bar has exactly one member here, so a narrower policy only
    // ever removes bars — it never rewrites the ones that remain.
    for out in [&extended, &regular, &auctions, &nxt] {
        for b in out.bars() {
            assert_eq!(b.source_bar_count(), 1);
            assert_eq!(b.excluded_by_policy(), 0, "one bar per bucket in this tape");
            assert_eq!(b.period_minutes(), 5);
        }
    }
}

/// A bucket that straddles a session boundary keeps its admitted members and
/// reports the refused ones, so "thin because the policy cut it" is never read
/// as "thin because the feed dropped".
#[test]
fn a_bucket_straddling_the_close_reports_its_excluded_members() {
    let bars = vec![
        flat_bar(ts(DAY_A, 15, 19, 0), 300, 8),  // Regular
        flat_bar(ts(DAY_A, 15, 20, 0), 400, 16), // CloseAuction
        flat_bar(ts(DAY_A, 15, 30, 0), 600, 64), // CloseAuction
        flat_bar(ts(DAY_A, 16, 0, 0), 700, 1),   // AfterHours, witness
    ];

    let regular = resample(
        &bars,
        &kr_spec_with(Timeframe::H1, SessionPolicy::RegularOnly),
    )
    .expect("valid series and spec");
    assert_eq!(ts_of(regular.bars()), vec![ts(DAY_A, 15, 0, 0)]);
    let b = regular.bars()[0];
    assert_eq!(b.source_bar_count(), 1, "only 15:19 is continuous matching");
    assert_eq!(
        b.excluded_by_policy(),
        2,
        "15:20 and 15:30 inside this hour"
    );
    assert_eq!(b.open(), px(300));
    assert_eq!(b.close(), px(300));
    assert_eq!(b.volume(), 8, "refused volume is never folded in");
    assert_eq!(
        regular.excluded_by_policy(),
        3,
        "the 16:00 witness is refused too, in its own still-forming bucket"
    );

    let extended = resample(&bars, &kr_spec(Timeframe::H1)).expect("valid series and spec");
    let b = extended.bars()[0];
    assert_eq!(b.source_bar_count(), 3);
    assert_eq!(b.excluded_by_policy(), 0);
    assert_eq!(b.volume(), 88);
    assert_eq!(extended.excluded_by_policy(), 0);
}

/// US early close (2026-11-27, the day after Thanksgiving): the regular session
/// ends 13:00 ET, so the 13:00 bucket is after-hours on that day and regular on
/// any other. The policy reads the day's own table — nothing is hard-coded.
#[test]
fn us_early_close_moves_the_regular_boundary() {
    let us_ts = |hour: i64, minute: i64| ts_in(DAY_US_EARLY, hour, minute, 0, EST_NS);
    let bars = vec![
        flat_bar(us_ts(12, 30), 100, 1),
        flat_bar(us_ts(13, 0), 200, 2),
        flat_bar(us_ts(13, 30), 300, 4), // witness
    ];
    let spec = |early_close: bool, policy: SessionPolicy| ResampleSpec {
        session: SessionContext {
            hours: None,
            market: MarketId::Us,
            is_trading_day: true,
            early_close,
        },
        session_policy: policy,
        session_anchor_offset_ns: US_OPEN_NS,
        tz_offset_ns: EST_NS,
        ..kr_spec(Timeframe::M30)
    };

    let early_regular =
        resample(&bars, &spec(true, SessionPolicy::RegularOnly)).expect("valid series and spec");
    assert_eq!(
        ts_of(early_regular.bars()),
        vec![us_ts(12, 30)],
        "13:00 is already after-hours on an early-close day"
    );
    assert_eq!(early_regular.excluded_by_policy(), 2);

    let early_extended =
        resample(&bars, &spec(true, SessionPolicy::Extended)).expect("valid series and spec");
    assert_eq!(
        ts_of(early_extended.bars()),
        vec![us_ts(12, 30), us_ts(13, 0)]
    );
    assert_eq!(early_extended.excluded_by_policy(), 0);

    // Same tape, full-session table: 13:00 is continuous matching again.
    let full_regular =
        resample(&bars, &spec(false, SessionPolicy::RegularOnly)).expect("valid series and spec");
    assert_eq!(
        ts_of(full_regular.bars()),
        vec![us_ts(12, 30), us_ts(13, 0)]
    );
    assert_eq!(full_regular.excluded_by_policy(), 0);
}

/// A closed day is not a quiet empty result: every bar is refused and counted.
#[test]
fn a_non_trading_day_admits_nothing_and_says_so() {
    let bars = kr_boundary_tape();
    let spec = ResampleSpec {
        session: SessionContext {
            hours: None,
            is_trading_day: false,
            ..kr_session()
        },
        ..kr_spec(Timeframe::M5)
    };

    let out = resample(&bars, &spec).expect("valid series and spec");
    assert!(out.bars().is_empty());
    assert_eq!(out.excluded_by_policy(), 9, "all nine prints refused");

    // Naming `Closed` explicitly is the only way to aggregate them.
    let closed = SessionPolicy::explicit(&[SessionState::Closed]).expect("non-empty");
    let out = resample(
        &bars,
        &ResampleSpec {
            session_policy: closed,
            ..spec
        },
    )
    .expect("valid series and spec");
    assert_eq!(out.bars().len(), 8, "the 15:45 bucket is still forming");
    assert_eq!(out.excluded_by_policy(), 0);
}

/// IN-0055 acceptance shape: the same tape under the same policy produces the
/// same finalized bars, every time — and a different policy produces different
/// ones, so the policy is a real part of the contract rather than decoration.
#[test]
fn same_tape_and_policy_yield_identical_finalized_bars() {
    let bars = kr_boundary_tape();
    let spec = kr_spec_with(Timeframe::M5, SessionPolicy::RegularWithAuctions);

    let first = resample(&bars, &spec).expect("valid series and spec");
    let second = resample(&bars, &spec).expect("valid series and spec");
    assert_eq!(first, second);
    assert_eq!(
        format!("{first:?}"),
        format!("{second:?}"),
        "identical down to the rendered bytes"
    );

    // Re-running in two halves (replay) reaches the same finalized bars as one
    // pass over the whole tape, for the buckets both passes finalize.
    let (head, tail) = bars.split_at(3);
    let replay_head = resample(head, &spec).expect("valid series and spec");
    assert!(
        ts_of(replay_head.bars())
            .iter()
            .all(|t| ts_of(first.bars()).contains(t)),
        "a prefix finalizes a subset of the same buckets"
    );
    assert!(!tail.is_empty());

    let other = resample(
        &bars,
        &kr_spec_with(Timeframe::M5, SessionPolicy::RegularOnly),
    )
    .expect("valid series and spec");
    assert_ne!(first, other, "a different policy is a different contract");
}

/// An empty explicit policy cannot be built: it would admit nothing while
/// claiming to be a selection.
#[test]
fn an_empty_explicit_policy_is_refused() {
    assert!(matches!(
        SessionStateSet::new(&[]),
        Err(KernelError::InvalidParameter {
            name: "session_policy",
            ..
        })
    ));
    assert!(matches!(
        SessionPolicy::explicit(&[]),
        Err(KernelError::InvalidParameter {
            name: "session_policy",
            ..
        })
    ));

    // Duplicates are idempotent, and the set reports its members in order.
    let set = SessionStateSet::new(&[
        SessionState::Regular,
        SessionState::PreOpen,
        SessionState::Regular,
    ])
    .expect("non-empty");
    assert_eq!(
        set.states().collect::<Vec<_>>(),
        vec![SessionState::PreOpen, SessionState::Regular]
    );
    assert!(set.contains(SessionState::Regular));
    assert!(!set.contains(SessionState::AfterHours));
}

/// The grid offsets are cross-checked against the market's own tables: an
/// anchor that is not the market's regular open, or an exchange offset that is
/// not the zone's true offset at that instant, is refused rather than used.
#[test]
fn grid_offsets_must_agree_with_the_market_tables() {
    // KR market, US anchor.
    let wrong_anchor = ResampleSpec {
        session_anchor_offset_ns: US_OPEN_NS,
        ..kr_spec(Timeframe::H1)
    };
    assert!(matches!(
        wrong_anchor.validate(),
        Err(KernelError::InvalidParameter {
            name: "session_anchor_offset_ns",
            ..
        })
    ));

    // KR market, ET offset: the spec itself is well-formed, but the first bar
    // proves the offset is not Seoul's.
    let wrong_tz = ResampleSpec {
        tz_offset_ns: EDT_NS,
        ..kr_spec(Timeframe::H1)
    };
    assert!(wrong_tz.validate().is_ok(), "no instant, no verdict");
    assert!(matches!(
        resample(&[bar(ts(DAY_A, 9, 0, 0), 100, 110, 90, 105, 1)], &wrong_tz),
        Err(KernelError::InvalidParameter {
            name: "tz_offset_ns",
            ..
        })
    ));

    // A US tape that crosses the DST transition under one fixed offset is
    // refused at the first bar on the other side (2026-11-01 02:00 ET).
    let us_spec = ResampleSpec {
        session: SessionContext {
            hours: None,
            market: MarketId::Us,
            is_trading_day: true,
            early_close: false,
        },
        session_anchor_offset_ns: US_OPEN_NS,
        tz_offset_ns: EST_NS,
        ..kr_spec(Timeframe::M30)
    };
    let edt_day = ts_in(DAY_A, 10, 0, 0, EDT_NS); // still EDT, offset -4
    assert!(matches!(
        resample(&[bar(edt_day, 100, 110, 90, 105, 1)], &us_spec),
        Err(KernelError::InvalidParameter {
            name: "tz_offset_ns",
            ..
        })
    ));
}

/// Malformed input. Unlike the Python original this kernel does not sort a copy
/// of its input: out-of-order or duplicated timestamps are refused.
#[test]
fn unordered_or_duplicate_bars_are_refused() {
    let descending = vec![
        bar(ts(DAY_A, 9, 5, 0), 100, 110, 90, 105, 1),
        bar(ts(DAY_A, 9, 0, 0), 100, 110, 90, 105, 1),
        bar(ts(DAY_A, 10, 0, 0), 100, 110, 90, 105, 1),
    ];
    assert!(matches!(
        resample(&descending, &kr_spec(Timeframe::H1)),
        Err(KernelError::UnorderedBars(1))
    ));

    let duplicated = vec![
        bar(ts(DAY_A, 9, 0, 0), 100, 110, 90, 105, 1),
        bar(ts(DAY_A, 9, 0, 0), 100, 110, 90, 105, 1),
    ];
    assert!(matches!(
        resample(&duplicated, &kr_spec(Timeframe::H1)),
        Err(KernelError::UnorderedBars(1))
    ));
}

#[test]
fn mixed_price_scales_are_refused() {
    let a = Bar::new(ts(DAY_A, 9, 0, 0), px(100), px(110), px(90), px(105), 1).expect("valid");
    let s0 = |raw: i64| Fixed::new(raw, 0).expect("scale 0");
    let b = Bar::new(ts(DAY_A, 9, 1, 0), s0(100), s0(110), s0(90), s0(105), 1).expect("valid");
    assert!(matches!(
        resample(&[a, b], &kr_spec(Timeframe::H1)),
        Err(KernelError::MixedScale { left: 2, right: 0 })
    ));
}

/// Malformed spec. Every refusal is explicit — none of these silently degrades
/// to a supported neighbour.
#[test]
fn unsupported_specs_are_refused_not_approximated() {
    let bad = |spec: ResampleSpec, field: &'static str| {
        // The spec is refused with or without bars.
        match spec.validate() {
            Err(KernelError::InvalidParameter { name, .. }) => assert_eq!(name, field),
            other => panic!("expected InvalidParameter({field}), got {other:?}"),
        }
        match resample(&[], &spec) {
            Err(KernelError::InvalidParameter { name, .. }) => assert_eq!(name, field),
            other => panic!("expected InvalidParameter({field}), got {other:?}"),
        }
    };

    // Source must be S1 or M1 (`S1` is accepted: `s1_source_*` below).
    for tf in [Timeframe::M5, Timeframe::H1, Timeframe::D1, Timeframe::W1] {
        bad(
            ResampleSpec {
                source_tf: tf,
                ..kr_spec(Timeframe::H1)
            },
            "source_tf",
        );
    }
    // An S1 source still needs a wider fixed-width target.
    for tf in [Timeframe::S1, Timeframe::D1] {
        bad(
            ResampleSpec {
                source_tf: Timeframe::S1,
                ..kr_spec(tf)
            },
            "target_tf",
        );
    }
    // Target must be wider than the source and have a fixed minute width.
    for tf in [Timeframe::S1, Timeframe::M1] {
        bad(kr_spec(tf), "target_tf");
    }
    for tf in [Timeframe::D1, Timeframe::W1] {
        bad(kr_spec(tf), "target_tf");
    }
    // Right-closed intervals are declared unsupported, not quietly left-closed.
    bad(
        ResampleSpec {
            interval_closed: IntervalClosed::Right,
            ..kr_spec(Timeframe::H1)
        },
        "interval_closed",
    );
    // Session anchor must fall inside the local day.
    for offset in [-NS_PER_SEC, NS_PER_DAY, NS_PER_DAY + NS_PER_HOUR] {
        bad(
            ResampleSpec {
                session_anchor_offset_ns: offset,
                ..kr_spec(Timeframe::H1)
            },
            "session_anchor_offset_ns",
        );
    }
    // Exchange offset must be a real UTC offset.
    for offset in [NS_PER_DAY, -NS_PER_DAY] {
        bad(
            ResampleSpec {
                tz_offset_ns: offset,
                ..kr_spec(Timeframe::H1)
            },
            "tz_offset_ns",
        );
    }
    // Negative grace would finalize a bucket before its end.
    bad(
        ResampleSpec {
            late_tick_grace_ns: -1,
            ..kr_spec(Timeframe::H1)
        },
        "late_tick_grace_ns",
    );

    // The valid KR spec is accepted.
    assert!(kr_spec(Timeframe::H1).validate().is_ok());
}

/// Overflow is an error, never a wrapped timestamp.
#[test]
fn extreme_timestamps_overflow_instead_of_wrapping() {
    let far = Bar::new(i64::MAX - 1, px(100), px(110), px(90), px(105), 1).expect("valid");
    assert!(matches!(
        resample(&[far], &kr_spec(Timeframe::H1)),
        Err(KernelError::Overflow)
    ));
}

// ── S1 source ──────────────────────────────────────────────────────────────

/// `S1 -> M1`: three seconds of 09:00 plus the 09:01:00 second that witnesses
/// the minute over. Hand-computed: open 100 (09:00:00), high 110 (09:00:30),
/// low 99 (09:00:00), close 102 (09:00:59), volume 1+2+3 = 6.
#[test]
fn s1_source_rolls_up_into_minutes_by_hand() {
    let second = |minute: i64, second: i64| ts(DAY_A, 9, minute, second);
    let tape = vec![
        bar(second(0, 0), 100, 104, 99, 103, 1),
        bar(second(0, 30), 103, 110, 102, 108, 2),
        bar(second(0, 59), 108, 109, 101, 102, 3),
        bar(second(1, 0), 102, 102, 102, 102, 4),
    ];
    let spec = ResampleSpec {
        source_tf: Timeframe::S1,
        ..kr_spec(Timeframe::M1)
    };
    let out = run(&tape, &spec);
    assert_eq!(ts_of(&out), vec![ts(DAY_A, 9, 0, 0)]);
    let minute = out[0];
    assert_eq!(
        (minute.open(), minute.high(), minute.low(), minute.close()),
        (px(100), px(110), px(99), px(102))
    );
    assert_eq!(minute.volume(), 6);
    assert_eq!(minute.source_bar_count(), 3);
    assert_eq!(minute.period_minutes(), 1);
    assert_eq!(minute.revision(), 0);

    // Boundary: 09:00:59 is the minute's own last second, not a witness.
    assert!(run(&tape[..3], &spec).is_empty());

    // The same seconds straight onto M5 land in the same bucket values.
    let mut to_m5 = tape[..3].to_vec();
    to_m5.push(bar(second(5, 0), 102, 102, 102, 102, 4));
    let m5 = run(
        &to_m5,
        &ResampleSpec {
            source_tf: Timeframe::S1,
            ..kr_spec(Timeframe::M5)
        },
    );
    assert_eq!(ts_of(&m5), vec![ts(DAY_A, 9, 0, 0)]);
    assert_eq!(
        m5[0].bar(),
        minute.bar(),
        "one grid rule, whatever the width"
    );
    assert_eq!(m5[0].period_minutes(), 5);
}

/// A second is classified by the local minute it falls in — the granularity
/// the live aggregator reads a print at — so `RegularOnly` keeps 09:00:00 and
/// 15:19:59 and refuses the call auction's 08:59:59 and the closing auction's
/// 15:20:00, counting what it cut.
#[test]
fn s1_seconds_are_classified_by_their_minute() {
    let tape = vec![
        flat_bar(ts(DAY_A, 8, 59, 59), 100, 1),
        flat_bar(ts(DAY_A, 9, 0, 0), 200, 2),
        flat_bar(ts(DAY_A, 15, 19, 59), 300, 4),
        flat_bar(ts(DAY_A, 15, 20, 0), 400, 8),
        flat_bar(ts(DAY_A, 15, 21, 0), 500, 16),
    ];
    let spec = ResampleSpec {
        source_tf: Timeframe::S1,
        ..kr_spec_with(Timeframe::M1, SessionPolicy::RegularOnly)
    };
    let out = resample(&tape, &spec).expect("valid series and spec");
    assert_eq!(
        ts_of(out.bars()),
        vec![ts(DAY_A, 9, 0, 0), ts(DAY_A, 15, 19, 0)]
    );
    assert_eq!(opens_of(out.bars()), [200, 300].map(px).to_vec());
    assert_eq!(
        out.excluded_by_policy(),
        3,
        "08:59:59, 15:20:00 and the 15:21:00 witness"
    );
}

/// The completion witness as an argument: the instant of a later source bar
/// the caller observed but does not hand over. It may not precede the tape's
/// own last bar.
#[test]
fn the_completion_witness_can_be_stated() {
    let hour: Vec<Bar> = (0..60).map(|i| ramp_minute(DAY_A, i)).collect();
    let spec = kr_spec(Timeframe::H1);
    assert!(
        run(&hour, &spec).is_empty(),
        "the tape alone witnesses 09:59"
    );

    let out = resample_until(&hour, &spec, ts(DAY_A, 10, 0, 0)).expect("witnessed");
    assert_eq!(ts_of(out.bars()), vec![ts(DAY_A, 9, 0, 0)]);
    let h = out.bars()[0];
    assert_eq!(
        (h.open(), h.close(), h.volume()),
        (px(1000), px(1060), 2370)
    );

    // One nanosecond short of the end is not a witness.
    let short = resample_until(&hour, &spec, ts(DAY_A, 10, 0, 0) - 1).expect("valid");
    assert!(short.bars().is_empty());
    // The tape's own last bar as the witness is `resample`.
    assert_eq!(
        resample_until(&hour, &spec, ts(DAY_A, 9, 59, 0)).expect("valid"),
        resample(&hour, &spec).expect("valid")
    );
    // Grace still applies on top of a stated witness.
    let graced = ResampleSpec {
        late_tick_grace_ns: 60 * NS_PER_SEC,
        ..spec
    };
    assert!(
        resample_until(&hour, &graced, ts(DAY_A, 10, 0, 0))
            .expect("valid")
            .bars()
            .is_empty()
    );
    assert_eq!(
        resample_until(&hour, &graced, ts(DAY_A, 10, 1, 0))
            .expect("valid")
            .bars()
            .len(),
        1
    );
    // A witness before the tape's last bar contradicts the tape.
    assert!(matches!(
        resample_until(&hour, &spec, ts(DAY_A, 9, 59, 0) - 1),
        Err(KernelError::InvalidParameter {
            name: "witness_ns",
            ..
        })
    ));
    // Nothing to finalize is an empty answer, not an error.
    let empty = resample_until(&[], &spec, ts(DAY_A, 10, 0, 0)).expect("valid");
    assert!(empty.bars().is_empty());
}

#[test]
fn fixed_width_is_the_one_interval_arithmetic() {
    assert_eq!(fixed_width_ns(Timeframe::S1), Some(NS_PER_SEC));
    assert_eq!(fixed_width_ns(Timeframe::M1), Some(NS_PER_MIN));
    assert_eq!(fixed_width_ns(Timeframe::M15), Some(15 * NS_PER_MIN));
    assert_eq!(fixed_width_ns(Timeframe::H1), Some(NS_PER_HOUR));
    assert_eq!(fixed_width_ns(Timeframe::D1), None);
    assert_eq!(fixed_width_ns(Timeframe::W1), None);
}

// ── calendar-bounded bars ──────────────────────────────────────────────────

fn date(text: &str) -> NaiveDate {
    text.parse().expect("fixture date")
}

/// Local `hh:mm` on `day` in a zone `offset_ns` from UTC, as a UTC instant.
fn local(day: &str, hour: u32, minute: u32, offset_ns: i64) -> i64 {
    date(day)
        .and_hms_opt(hour, minute, 0)
        .expect("fixture time")
        .and_utc()
        .timestamp_nanos_opt()
        .expect("in range")
        - offset_ns
}

fn kst(day: &str, hour: u32, minute: u32) -> i64 {
    local(day, hour, minute, KST_NS)
}

/// KR session table 2026-05-01 ..= `range_end`: every weekday is listed open
/// except the holidays below. 2026-06-03 **is** listed open — the table's own
/// `KR_AD_HOC_CLOSURES` (the 9th local elections) must close it anyway.
fn kr_calendar(range_end: &str) -> TradingDaySet {
    let first = date("2026-05-01");
    let last = date(range_end);
    let holidays = [
        "2026-05-05", // Children's Day
        "2026-09-24", // Chuseok
        "2026-09-25", // Chuseok
        "2026-12-25", // Christmas
        "2026-12-31", // KRX year-end closure
        "2027-01-01", // New Year
    ]
    .map(date);
    let mut open = BTreeSet::new();
    let mut day = first;
    while day <= last {
        if day.weekday().num_days_from_monday() < 5 && !holidays.contains(&day) {
            open.insert(day);
        }
        day = day.succ_opt().expect("next day");
    }
    TradingDaySet::kr(open, (first, last), "kr-golden-v1").expect("fixture calendar")
}

fn nyse() -> UsRuleCalendar {
    UsRuleCalendar::nyse("nyse-golden-v1").expect("NYSE rules")
}

fn interval(
    tf: Timeframe,
    calendar: &dyn MarketCalendar,
    day: &str,
) -> Result<Option<SessionInterval>, KernelError> {
    session_interval(tf, calendar, date(day))
}

/// Bounds read from the calendar, never from arithmetic: a day is its regular
/// open to its session completion (early close included); a week is the open
/// of its first trading day to the completion of its last. Closed is `None`;
/// unknown is an error.
#[test]
fn session_intervals_follow_the_calendar() {
    let kr = kr_calendar("2027-01-27");
    let day = |from: &str, to: &str| SessionInterval {
        start_ns: kst(from, 9, 0),
        end_ns: kst(to, 15, 30),
        first_day: date(from),
        last_day: date(to),
    };

    // A trading day: 09:00 to 15:30 KST.
    assert_eq!(
        interval(Timeframe::D1, &kr, "2026-06-02"),
        Ok(Some(day("2026-06-02", "2026-06-02")))
    );
    // Closed: the ad-hoc closure the table still lists open, a weekend, a holiday.
    for closed in ["2026-06-03", "2026-06-06", "2026-06-07", "2026-05-05"] {
        assert_eq!(interval(Timeframe::D1, &kr, closed), Ok(None), "{closed}");
    }
    // A week with a closure inside: Monday's open to Friday's close.
    assert_eq!(
        interval(Timeframe::W1, &kr, "2026-06-03"),
        Ok(Some(day("2026-06-01", "2026-06-05")))
    );
    // A week whose Thursday and Friday are holidays ends on Wednesday.
    let chuseok = day("2026-09-21", "2026-09-23");
    for member in ["2026-09-21", "2026-09-23", "2026-09-25", "2026-09-27"] {
        assert_eq!(
            interval(Timeframe::W1, &kr, member),
            Ok(Some(chuseok)),
            "{member}"
        );
    }
    // Year end: ISO week 53 of 2026 runs into 2027 and trades Monday to
    // Wednesday only.
    let year_end = day("2026-12-28", "2026-12-30");
    for member in ["2026-12-28", "2026-12-30", "2026-12-31", "2027-01-01"] {
        assert_eq!(
            interval(Timeframe::W1, &kr, member),
            Ok(Some(year_end)),
            "{member}"
        );
    }
    assert_eq!(interval(Timeframe::D1, &kr, "2026-12-31"), Ok(None));
    // The next week starts on the first trading day of 2027.
    assert_eq!(
        interval(Timeframe::W1, &kr, "2027-01-04"),
        Ok(Some(day("2027-01-04", "2027-01-08")))
    );
    // Unknown: a day past the table, and a week whose tail leaves it — one
    // unknown day could move the week's end.
    assert_eq!(
        interval(Timeframe::D1, &kr, "2027-01-28"),
        Err(KernelError::CalendarUnknown("2027-01-28".into()))
    );
    assert_eq!(
        interval(Timeframe::D1, &kr, "2027-01-27"),
        Ok(Some(day("2027-01-27", "2027-01-27"))),
        "the day itself is still known"
    );
    assert_eq!(
        interval(Timeframe::W1, &kr, "2027-01-25"),
        Err(KernelError::CalendarUnknown("2027-01-28".into()))
    );

    // US: the day after Thanksgiving closes at 13:00 ET (EST, UTC-5), and the
    // week around it skips Thanksgiving itself.
    let us = nyse();
    let et = |day: &str, hour: u32, minute: u32| local(day, hour, minute, EST_NS);
    assert_eq!(
        interval(Timeframe::D1, &us, "2026-11-27"),
        Ok(Some(SessionInterval {
            start_ns: et("2026-11-27", 9, 30),
            end_ns: et("2026-11-27", 13, 0),
            first_day: date("2026-11-27"),
            last_day: date("2026-11-27"),
        }))
    );
    assert_eq!(interval(Timeframe::D1, &us, "2026-11-26"), Ok(None));
    assert_eq!(
        interval(Timeframe::W1, &us, "2026-11-25"),
        Ok(Some(SessionInterval {
            start_ns: et("2026-11-23", 9, 30),
            end_ns: et("2026-11-27", 13, 0),
            first_day: date("2026-11-23"),
            last_day: date("2026-11-27"),
        }))
    );

    // A fixed-width timeframe is resample's, not the calendar's.
    assert!(matches!(
        interval(Timeframe::H1, &kr, "2026-06-02"),
        Err(KernelError::InvalidParameter {
            name: "target_tf",
            ..
        })
    ));
}

/// `for_trading_day` states nothing itself: the day's verdict comes from the
/// calendar, the offset from the zone (DST included), the anchor from the
/// market table.
#[test]
fn a_trading_day_spec_reads_every_calendar_fact() {
    let kr = kr_calendar("2027-01-27");
    let spec = ResampleSpec::for_trading_day(
        Timeframe::S1,
        Timeframe::M15,
        SessionPolicy::RegularOnly,
        &kr,
        kst("2026-06-02", 12, 0),
    )
    .expect("a known day");
    assert_eq!(
        spec.session,
        SessionContext {
            hours: Some(stock_data::calendar::SessionHours::standard(
                MarketId::Kr,
                false
            )),
            market: MarketId::Kr,
            is_trading_day: true,
            early_close: false,
        }
    );
    assert_eq!(
        (spec.session_anchor_offset_ns, spec.tz_offset_ns),
        (KR_OPEN_NS, KST_NS)
    );
    assert_eq!(
        (spec.interval_closed, spec.label, spec.late_tick_grace_ns),
        (IntervalClosed::Left, BarLabel::Start, 0)
    );
    assert_eq!(
        spec.bucket_bounds(kst("2026-06-02", 9, 7) + 30 * NS_PER_SEC),
        Ok((kst("2026-06-02", 9, 0), kst("2026-06-02", 9, 15)))
    );
    let closure = ResampleSpec::for_trading_day(
        Timeframe::S1,
        Timeframe::M1,
        SessionPolicy::RegularOnly,
        &kr,
        kst("2026-06-03", 10, 0),
    )
    .expect("a known day");
    assert!(!closure.session.is_trading_day, "the ad-hoc closure");
    assert_eq!(
        ResampleSpec::for_trading_day(
            Timeframe::S1,
            Timeframe::M1,
            SessionPolicy::RegularOnly,
            &kr,
            kst("2027-02-01", 10, 0),
        ),
        Err(KernelError::CalendarUnknown("2027-02-01".into()))
    );

    let us = nyse();
    let early = ResampleSpec::for_trading_day(
        Timeframe::M1,
        Timeframe::M30,
        SessionPolicy::RegularOnly,
        &us,
        local("2026-11-27", 11, 0, EST_NS),
    )
    .expect("a known day");
    assert_eq!(
        (early.session.early_close, early.tz_offset_ns),
        (true, EST_NS)
    );
    assert_eq!(early.session_anchor_offset_ns, US_OPEN_NS);
    let summer = ResampleSpec::for_trading_day(
        Timeframe::M1,
        Timeframe::M30,
        SessionPolicy::RegularOnly,
        &us,
        local("2026-09-22", 11, 0, EDT_NS),
    )
    .expect("a known day");
    assert_eq!(
        (summer.session.early_close, summer.tz_offset_ns),
        (false, EDT_NS)
    );
    assert_eq!(
        summer.bucket_bounds(local("2026-09-22", 9, 45, EDT_NS)),
        Ok((
            local("2026-09-22", 9, 30, EDT_NS),
            local("2026-09-22", 10, 0, EDT_NS)
        ))
    );
}

fn daily() -> SessionResampleSpec {
    SessionResampleSpec {
        source_tf: Timeframe::M1,
        target_tf: Timeframe::D1,
        session_policy: SessionPolicy::RegularOnly,
    }
}

fn weekly_from_days() -> SessionResampleSpec {
    SessionResampleSpec {
        source_tf: Timeframe::D1,
        target_tf: Timeframe::W1,
        session_policy: SessionPolicy::RegularOnly,
    }
}

/// `M1 -> D1` over two KR days and the closure between them.
///
/// 2026-06-02: 09:00, 12:00 and 15:19 are continuous matching; 15:25 is the
/// closing auction — inside the day's interval, so it counts against that bar.
/// 2026-06-03 is closed: its 10:00 print is refused with no interval to hold
/// it. 2026-06-04 09:00 witnesses the 2nd over and starts its own day.
///
/// Hand-computed 2026-06-02: open 100, high 110, low 99, close 102, volume
/// 10+20+30 = 60, three members, one refused inside, 390 minutes.
#[test]
fn daily_bars_span_open_to_session_completion() {
    let kr = kr_calendar("2027-01-27");
    let tape = vec![
        bar(kst("2026-06-02", 9, 0), 100, 105, 99, 104, 10),
        bar(kst("2026-06-02", 12, 0), 104, 110, 103, 108, 20),
        bar(kst("2026-06-02", 15, 19), 108, 109, 101, 102, 30),
        flat_bar(kst("2026-06-02", 15, 25), 120, 5),
        flat_bar(kst("2026-06-03", 10, 0), 90, 7),
        bar(kst("2026-06-04", 9, 0), 200, 201, 199, 200, 1),
    ];
    let witness = kst("2026-06-04", 9, 0);
    let out = resample_sessions(&tape, &daily(), &kr, witness).expect("valid");
    assert_eq!(ts_of(out.bars()), vec![kst("2026-06-02", 9, 0)]);
    let day = out.bars()[0];
    assert_eq!(
        (day.open(), day.high(), day.low(), day.close()),
        (px(100), px(110), px(99), px(102))
    );
    assert_eq!(day.volume(), 60);
    assert_eq!(day.source_bar_count(), 3);
    assert_eq!(
        day.excluded_by_policy(),
        1,
        "the 15:25 closing-auction print"
    );
    assert_eq!(day.period_minutes(), 390);
    assert_eq!(
        out.excluded_by_policy(),
        2,
        "15:25 and the closed day's 10:00"
    );

    // Boundary: the session completion itself witnesses the day; one
    // nanosecond before it does not.
    let the_day = &tape[..3];
    let end = kst("2026-06-02", 15, 30);
    assert!(
        resample_sessions(the_day, &daily(), &kr, end - 1)
            .expect("valid")
            .bars()
            .is_empty()
    );
    assert_eq!(
        resample_sessions(the_day, &daily(), &kr, end)
            .expect("valid")
            .bars()
            .len(),
        1
    );
}

/// `D1 -> W1`: the days of a week with a closure inside, and the year-end week
/// that crosses into 2027. Each bar is labelled at its first day's open and
/// spans to its last day's completion.
#[test]
fn weekly_bars_span_the_trading_days_of_an_iso_week() {
    let kr = kr_calendar("2027-01-27");
    let days = |spec: &[(&str, i64, i64, i64, i64, i64)]| -> Vec<Bar> {
        spec.iter()
            .map(|(day, o, h, l, c, v)| bar(kst(day, 9, 0), *o, *h, *l, *c, *v))
            .collect()
    };
    let june = days(&[
        ("2026-06-01", 100, 105, 95, 101, 10),
        ("2026-06-02", 101, 110, 100, 108, 20),
        ("2026-06-04", 108, 109, 90, 95, 30),
        ("2026-06-05", 95, 99, 94, 98, 40),
    ]);
    let out =
        resample_sessions(&june, &weekly_from_days(), &kr, kst("2026-06-08", 9, 0)).expect("valid");
    assert_eq!(ts_of(out.bars()), vec![kst("2026-06-01", 9, 0)]);
    let week = out.bars()[0];
    assert_eq!(
        (
            week.open(),
            week.high(),
            week.low(),
            week.close(),
            week.volume()
        ),
        (px(100), px(110), px(90), px(98), 100)
    );
    assert_eq!(week.source_bar_count(), 4);
    assert_eq!(week.period_minutes(), 4 * 1440 + 390);
    // Friday's close is the week's end: a witness before it finalizes nothing.
    assert!(
        resample_sessions(&june, &weekly_from_days(), &kr, kst("2026-06-05", 15, 29))
            .expect("valid")
            .bars()
            .is_empty()
    );

    let year_end = days(&[
        ("2026-12-28", 100, 101, 99, 100, 1),
        ("2026-12-29", 100, 102, 98, 101, 2),
        ("2026-12-30", 101, 103, 97, 102, 3),
    ]);
    let out = resample_sessions(&year_end, &weekly_from_days(), &kr, kst("2027-01-04", 9, 0))
        .expect("valid");
    assert_eq!(ts_of(out.bars()), vec![kst("2026-12-28", 9, 0)]);
    let week = out.bars()[0];
    assert_eq!((week.close(), week.volume()), (px(102), 6));
    assert_eq!(
        week.period_minutes(),
        2 * 1440 + 390,
        "Wednesday's close ends it"
    );
}

/// NYSE early close: the regular session and the day both end at 13:00 ET, so
/// a 13:00 print is after-hours — refused, outside the day's interval.
#[test]
fn an_early_close_shortens_the_day() {
    let us = nyse();
    let et = |day: &str, hour: u32, minute: u32| local(day, hour, minute, EST_NS);
    let tape = vec![
        flat_bar(et("2026-11-27", 9, 30), 50, 1),
        flat_bar(et("2026-11-27", 12, 59), 60, 2),
        flat_bar(et("2026-11-27", 13, 0), 70, 3),
    ];
    let out = resample_sessions(&tape, &daily(), &us, et("2026-11-30", 9, 30)).expect("valid");
    assert_eq!(ts_of(out.bars()), vec![et("2026-11-27", 9, 30)]);
    let day = out.bars()[0];
    assert_eq!((day.close(), day.volume()), (px(60), 3));
    assert_eq!(day.excluded_by_policy(), 0, "13:00 lies outside the day");
    assert_eq!(out.excluded_by_policy(), 1);
    assert_eq!(day.period_minutes(), 210);
}

/// Refusals: an unknown day in the tape, a stated witness before the tape's
/// last bar, and every spec the calendar resampler cannot honour.
#[test]
fn calendar_resampling_refuses_what_it_cannot_honour() {
    let kr = kr_calendar("2027-01-27");
    let unknown = vec![flat_bar(kst("2027-02-01", 10, 0), 100, 1)];
    assert_eq!(
        resample_sessions(&unknown, &daily(), &kr, kst("2027-02-02", 9, 0)),
        Err(KernelError::CalendarUnknown("2027-02-01".into()))
    );
    let tape = vec![flat_bar(kst("2026-06-02", 10, 0), 100, 1)];
    assert!(matches!(
        resample_sessions(&tape, &daily(), &kr, kst("2026-06-02", 10, 0) - 1),
        Err(KernelError::InvalidParameter {
            name: "witness_ns",
            ..
        })
    ));

    let bad = |spec: SessionResampleSpec, field: &'static str| match resample_sessions(
        &tape,
        &spec,
        &kr,
        kst("2026-06-04", 9, 0),
    ) {
        Err(KernelError::InvalidParameter { name, .. }) => assert_eq!(name, field),
        other => panic!("expected InvalidParameter({field}), got {other:?}"),
    };
    for policy in [
        SessionPolicy::Extended,
        SessionPolicy::RegularWithAuctions,
        SessionPolicy::explicit(&[SessionState::Regular]).expect("non-empty"),
    ] {
        bad(
            SessionResampleSpec {
                session_policy: policy,
                ..daily()
            },
            "session_policy",
        );
    }
    for source in [Timeframe::M5, Timeframe::H1, Timeframe::D1, Timeframe::W1] {
        bad(
            SessionResampleSpec {
                source_tf: source,
                ..daily()
            },
            "source_tf",
        );
    }
    for target in [Timeframe::M15, Timeframe::H1, Timeframe::S1] {
        bad(
            SessionResampleSpec {
                target_tf: target,
                ..daily()
            },
            "target_tf",
        );
    }
    assert!(weekly_from_days().validate().is_ok());
    assert!(daily().validate().is_ok());
}
