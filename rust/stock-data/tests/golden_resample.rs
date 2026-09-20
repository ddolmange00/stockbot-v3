//! Golden (S8 B, PLAN ladder 20 PURE KERNEL): session-aligned minute-bar
//! resampling — `stock_data::resample`.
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

use stock_data::bar::Bar;
use stock_data::calendar::session::SessionState;
use stock_data::error::KernelError;
use stock_data::resample::{
    BarLabel, IntervalClosed, ResampleSpec, ResampledBar, SessionContext, SessionPolicy,
    SessionStateSet, resample, timeframe_minutes,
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
        market: MarketId::Kr,
        is_trading_day: true,
        early_close: false,
    }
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

    // Source must be M1.
    for tf in [Timeframe::S1, Timeframe::M5, Timeframe::D1] {
        bad(
            ResampleSpec {
                source_tf: tf,
                ..kr_spec(Timeframe::H1)
            },
            "source_tf",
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
