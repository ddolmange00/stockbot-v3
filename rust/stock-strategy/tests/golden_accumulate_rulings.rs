//! Golden: the owner's rulings of 2026-09-27 on `STRATEGY.md` §3-2 ④ and §7-2
//! (`stock_strategy::accumulate::{chart, tranche, thesis}`). Every expectation
//! is worked out here from the ruling and the legacy rule it cites, never read
//! back from the kernel.

use std::collections::BTreeSet;

use chrono::{Datelike, Days, NaiveDate};
use stock_data::bar::Bar;
use stock_data::calendar::TradingDayVerdict;
use stock_domain::numeric::Fixed;
use stock_domain::quality::Quality;
use stock_strategy::accumulate::chart::{base_box, chart_condition, trend_template};
use stock_strategy::accumulate::thesis::{Disclosure, block_category, thesis};
use stock_strategy::accumulate::tranche::{
    AccPlan, PlanState, TrancheSizing, size_tranche, tranche_due,
};
use stock_strategy::accumulate::{
    self, Buyback, Catalyst, Coverage, DecisionDay, Feed, Financials, Grade, HiddenGemInputs,
    Input, Reading, Verdict,
};

const DAY_NS: i64 = 86_400_000_000_000;

fn day(text: &str) -> NaiveDate {
    text.parse().expect("fixture date")
}

fn px(raw: i64) -> Fixed {
    Fixed::new(raw, 0).expect("price")
}

/// A bar whose open, high, low and close are `close` except the ones named.
fn bar(i: usize, close: i64, high: Option<i64>, low: Option<i64>) -> Bar {
    let ts = i64::try_from(i + 1).expect("small") * DAY_NS;
    Bar::new(
        ts,
        px(close),
        px(high.unwrap_or(close)),
        px(low.unwrap_or(close)),
        px(close),
        1_000,
    )
    .expect("valid fixture bar")
}

fn series(closes: &[i64]) -> Vec<Bar> {
    closes
        .iter()
        .enumerate()
        .map(|(i, c)| bar(i, *c, None, None))
        .collect()
}

// ── ④ trend template ────────────────────────────────────────────────────────

/// 252 closes of `level`, the first bar's low at 90 % so the window is not
/// degenerate (its high above its low).
fn flat(level: i64) -> Vec<Bar> {
    let mut bars = series(&vec![level; 252]);
    bars[0] = bar(0, level, None, Some(level * 9 / 10));
    bars
}

#[test]
fn trend_template_equality_fails_and_one_unit_up_passes() {
    // Every close equal: SMA50 = SMA150 = SMA200 and SMA200 equals its value
    // 22 bars ago — "above" and "rising" are strict, so neither holds; the close
    // is the 52-week high, so it is within 25 % of it.
    let t = trend_template(&flat(100)).expect("judged");
    assert_eq!(t.aligned, Verdict::NotMet);
    assert_eq!(t.rising, Verdict::NotMet);
    assert_eq!(t.near_high, Verdict::Met);

    // The last close one unit up: Σ50 = 5001, Σ150 = 15001, Σ200 = 20001.
    // 3·5001 = 15003 > 15001 and 4·15001 = 60004 > 3·20001 = 60003: aligned.
    // SMA200 of the closes without the last 22 bars is 100: rising.
    let mut bars = flat(100);
    bars[251] = bar(251, 101, None, None);
    let t = trend_template(&bars).expect("judged");
    assert_eq!(
        (t.aligned, t.rising, t.near_high),
        (Verdict::Met, Verdict::Met, Verdict::Met)
    );

    // One unit down instead: every average above the close's side — not aligned,
    // SMA200 falling.
    let mut bars = flat(100);
    bars[251] = bar(251, 99, None, None);
    let t = trend_template(&bars).expect("judged");
    assert_eq!((t.aligned, t.rising), (Verdict::NotMet, Verdict::NotMet));
}

#[test]
fn near_high_is_at_most_25_percent_under_the_highest_high_of_252_bars() {
    // Closes at 300, one earlier bar's high at 400: (400 − 300) / 400 = 25 %
    // exactly → met; a close of 299 is 25.25 % under → not met.
    let with_close = |close: i64| {
        let mut bars = flat(300);
        bars[100] = bar(100, 300, Some(400), None);
        bars[251] = bar(251, close, None, None);
        trend_template(&bars).expect("judged").near_high
    };
    assert_eq!(with_close(300), Verdict::Met);
    assert_eq!(with_close(299), Verdict::NotMet);

    // A high older than the 252-bar window does not count.
    let mut bars = flat(300);
    bars.insert(0, bar(0, 300, Some(10_000), None));
    let bars: Vec<Bar> = bars
        .iter()
        .enumerate()
        .map(|(i, b)| {
            Bar::new(
                i64::try_from(i + 1).expect("small") * DAY_NS,
                b.open(),
                b.high(),
                b.low(),
                b.close(),
                1_000,
            )
            .expect("bar")
        })
        .collect();
    assert_eq!(bars.len(), 253);
    assert_eq!(
        trend_template(&bars).expect("judged").near_high,
        Verdict::Met
    );
}

#[test]
fn fewer_than_252_bars_or_a_degenerate_window_is_not_judged() {
    let short = series(&vec![100; 251]);
    assert!(trend_template(&short).is_err());
    let reading = chart_condition(&short);
    assert_eq!(
        reading.verdict,
        Verdict::Unknown,
        "warm-up is never NOT_MET"
    );
    // Every bar identical: the 52-week high equals the low — not judged.
    assert!(trend_template(&series(&vec![100; 252])).is_err());
    assert_eq!(
        chart_condition(&series(&vec![100; 252])).verdict,
        Verdict::Unknown
    );
}

// ── ④ box and the whole condition ───────────────────────────────────────────

/// 220 rising closes (5000 + 20·i) then an 80-session zigzag between `bottom`
/// and `top`, ten sessions a leg, starting at the bottom.
fn uptrend_then_box(bottom: i64, top: i64) -> Vec<Bar> {
    let mut closes: Vec<i64> = (0..220).map(|i| 5_000 + 20 * i).collect();
    let step = (top - bottom) / 10;
    for k in 0..80_i64 {
        let leg = k / 10;
        let into = k % 10;
        closes.push(if leg % 2 == 0 {
            bottom + step * into
        } else {
            top - step * into
        });
    }
    series(&closes)
}

#[test]
fn an_uptrend_into_a_20_percent_box_meets_the_chart() {
    // Box 10000 ↔ 12000: four touches of the top, three or four of the bottom,
    // alternating, width 20 % (inside 4–35 %). The last 252 closes: SMA50 is the
    // box (~11000), SMA150 and SMA200 include the lower uptrend — aligned; the
    // closes leaving the SMA200 are lower than the ones entering — rising; the
    // last close 10200 is 15 % under the high 12000.
    let bars = uptrend_then_box(10_000, 12_000);
    let trend = trend_template(&bars).expect("judged");
    assert_eq!(
        (trend.aligned, trend.rising, trend.near_high),
        (Verdict::Met, Verdict::Met, Verdict::Met)
    );
    assert_eq!(base_box(&bars).0, Verdict::Met);
    let reading = chart_condition(&bars);
    assert_eq!(reading.verdict, Verdict::Met);
    assert!(reading.notes.is_empty());
}

#[test]
fn a_box_wider_than_35_percent_or_no_rails_is_not_met() {
    // 10000 ↔ 14000: width 40 %.
    let wide = uptrend_then_box(10_000, 14_000);
    let (verdict, why) = base_box(&wide);
    assert_eq!(verdict, Verdict::NotMet);
    assert!(why.contains("35%"), "{why}");
    let reading = chart_condition(&wide);
    assert_eq!(reading.verdict, Verdict::NotMet);
    assert!(reading.notes.iter().any(|n| n.starts_with("80거래일 박스")));

    // A 3 % wiggle never reverses by the swing threshold (4 %): no rail at all.
    let (verdict, why) = base_box(&uptrend_then_box(10_000, 10_300));
    assert_eq!(verdict, Verdict::NotMet);
    assert!(why.contains("레일이 없음"), "{why}");
}

// ── §7-2 weekly tranche schedule ────────────────────────────────────────────

/// Weekdays open except the dates listed; unknown from `unknown_from` on.
struct Calendar {
    closed: BTreeSet<NaiveDate>,
    unknown_from: NaiveDate,
}

impl TradingDayVerdict for Calendar {
    fn is_open_day(&self, date: NaiveDate) -> Option<bool> {
        if date >= self.unknown_from {
            return None;
        }
        Some(date.weekday().num_days_from_monday() < 5 && !self.closed.contains(&date))
    }
}

/// The week of 2026-10-12 closed through (a holiday week); Monday–Wednesday of
/// 2026-11-02 closed (a partial holiday week).
fn calendar() -> Calendar {
    let mut closed = BTreeSet::new();
    for offset in 0..7 {
        closed.insert(day("2026-10-12") + Days::new(offset));
    }
    for d in ["2026-11-02", "2026-11-03", "2026-11-04"] {
        closed.insert(day(d));
    }
    Calendar {
        closed,
        unknown_from: day("2027-06-01"),
    }
}

fn plan(start: &str, bought: &[&str]) -> AccPlan {
    AccPlan {
        start: Some(day(start)),
        bought_weeks: bought.iter().map(|d| day(d)).collect(),
    }
}

#[test]
fn the_first_tranche_is_due_on_any_open_day_and_never_on_a_closed_one() {
    let cal = calendar();
    let due = tranche_due(&AccPlan::default(), &cal, day("2026-10-07"));
    assert_eq!(
        (due.due, due.index, due.state),
        (Some(true), Some(1), PlanState::NoPlan)
    );
    // Saturday, and a day of the holiday week: nothing is due.
    for closed in ["2026-10-10", "2026-10-14"] {
        let due = tranche_due(&AccPlan::default(), &cal, day(closed));
        assert_eq!(due.due, Some(false), "{closed}");
    }
    // A day the calendar does not know decides nothing.
    let due = tranche_due(&AccPlan::default(), &cal, day("2027-06-02"));
    assert_eq!(due.due, None);
}

#[test]
fn one_tranche_per_trading_week_skipping_holiday_weeks_without_catch_up() {
    let cal = calendar();
    let bought_first = plan("2026-10-05", &["2026-10-05"]);
    // The start week holds its tranche: nothing more that week.
    let due = tranche_due(&bought_first, &cal, day("2026-10-08"));
    assert_eq!((due.due, due.index), (Some(false), Some(1)));
    // The closed week counts no tranche; the next week's is tranche 2.
    let due = tranche_due(&bought_first, &cal, day("2026-10-20"));
    assert_eq!(
        (due.due, due.index, due.state),
        (Some(true), Some(2), PlanState::Active)
    );
    // Week 2 not bought: the week of 10-26 is tranche 3, not a second try at 2.
    let due = tranche_due(&bought_first, &cal, day("2026-10-27"));
    assert_eq!((due.due, due.index), (Some(true), Some(3)));
    // A week with some open days is a trading week: closed Monday → not due,
    // open Thursday → due, tranche 4.
    let due = tranche_due(&bought_first, &cal, day("2026-11-02"));
    assert_eq!((due.due, due.index), (Some(false), Some(4)));
    let due = tranche_due(&bought_first, &cal, day("2026-11-05"));
    assert_eq!((due.due, due.index), (Some(true), Some(4)));
    // Trading weeks from 10-05: 10-05 (1), 10-19 (2), 10-26 (3), 11-02 (4), …,
    // 12-28 (12); 2027-01-04 is the 13th — the plan is complete.
    let due = tranche_due(&bought_first, &cal, day("2026-12-29"));
    assert_eq!((due.due, due.index), (Some(true), Some(12)));
    let due = tranche_due(&bought_first, &cal, day("2027-01-05"));
    assert_eq!((due.due, due.state), (Some(false), PlanState::Complete));
    // A plan whose weeks reach an unknown day is not decided.
    let due = tranche_due(&plan("2027-05-24", &[]), &cal, day("2027-06-02"));
    assert_eq!(due.due, None);
}

// ── §7-2 TARGET_WEIGHT sizing ───────────────────────────────────────────────

/// Capital 100 000 000, target 10 % (the package's 1000 bp), limit 10 000.
fn sizing(grade: Grade) -> TrancheSizing {
    TrancheSizing {
        capital_base: 100_000_000,
        target_weight_bps: 1_000,
        plan_target: None,
        grade,
        regime_ppm: None,
        limit: 10_000,
        adv_turnover: None,
        held: 0,
        others: Vec::new(),
    }
}

#[test]
fn a_tranche_is_a_twelfth_of_the_target_times_the_clamped_multiplier() {
    // target 10 000 000, scheduled floor(/12) = 833 333.
    // A: × 1.5 = 1 249 999 (floor) → 124 shares; B: 833 333 → 83 shares.
    let a = size_tranche(&sizing(Grade::A)).expect("sized");
    assert_eq!(
        (a.target, a.scheduled, a.mult_ppm, a.amount, a.qty),
        (10_000_000, 833_333, 1_500_000, 1_249_999, 124)
    );
    assert!(a.regime_neutral);
    let b = size_tranche(&sizing(Grade::B)).expect("sized");
    assert_eq!((b.amount, b.qty), (833_333, 83));
    // Grade C is no entry.
    assert_eq!(
        size_tranche(&sizing(Grade::C)).expect_err("C").code,
        "SAFETY_DENY"
    );
    // A regime of 0.3 is floored at 0.5: A × 0.5 = 0.75 → 624 999 → 62.
    let low = size_tranche(&TrancheSizing {
        regime_ppm: Some(300_000),
        ..sizing(Grade::A)
    })
    .expect("sized");
    assert_eq!((low.mult_ppm, low.qty), (750_000, 62));
    assert!(!low.regime_neutral);
    // A × 2.0 = 3.0 is clamped at 2.0: 1 666 666 → 166.
    let high = size_tranche(&TrancheSizing {
        regime_ppm: Some(2_000_000),
        ..sizing(Grade::A)
    })
    .expect("sized");
    assert_eq!((high.mult_ppm, high.qty), (2_000_000, 166));
    // The plan's target is fixed when it starts: scheduled = 12 000 000 / 12.
    let fixed = size_tranche(&TrancheSizing {
        plan_target: Some(12_000_000),
        capital_base: 50_000_000,
        ..sizing(Grade::B)
    })
    .expect("sized");
    assert_eq!((fixed.scheduled, fixed.qty), (1_000_000, 100));
}

#[test]
fn liquidity_and_the_account_caps_clip_or_refuse_a_tranche() {
    // ADV 50 000 000 → 1 % = 500 000 → 50 shares.
    let clipped = size_tranche(&TrancheSizing {
        adv_turnover: Some(50_000_000),
        ..sizing(Grade::A)
    })
    .expect("sized");
    assert_eq!((clipped.qty, clipped.adv_clipped), (50, true));
    // ADV 900 000 → 9 000: below one share.
    assert_eq!(
        size_tranche(&TrancheSizing {
            adv_turnover: Some(900_000),
            ..sizing(Grade::A)
        })
        .expect_err("thin")
        .code,
        "LIQUIDITY_DENY"
    );
    // 10 % per name: 9 500 000 held leaves 500 000 → 50 shares; 10 000 000 held
    // leaves none.
    let capped = size_tranche(&TrancheSizing {
        held: 9_500_000,
        ..sizing(Grade::A)
    })
    .expect("sized");
    assert_eq!((capped.qty, capped.cap_clipped), (50, true));
    assert_eq!(
        size_tranche(&TrancheSizing {
            held: 10_000_000,
            ..sizing(Grade::A)
        })
        .expect_err("full")
        .code,
        "CAPITAL_DENY"
    );
    // Four names at 9 % (36 %) above 5 %: this one, at 4.5 %, may reach 5 %
    // (500 000 → 50 shares) but not cross it — 5.74 % would make the sum 41.74 %.
    let sum = size_tranche(&TrancheSizing {
        held: 4_500_000,
        others: vec![9_000_000; 4],
        ..sizing(Grade::A)
    })
    .expect("sized");
    assert_eq!((sum.qty, sum.cap_clipped), (50, true));
    assert!(4_500_000 + sum.qty * 10_000 <= 5_000_000);
    // A small account: 500 000 → scheduled 4 166 → A 6 249, below one share.
    assert_eq!(
        size_tranche(&TrancheSizing {
            capital_base: 500_000,
            ..sizing(Grade::A)
        })
        .expect_err("small")
        .code,
        "CAPITAL_DENY"
    );
}

// ── §7-2 thesis invalidation ────────────────────────────────────────────────

const D: &str = "2026-09-28";
const PREVIOUS: &str = "2026-09-25";

fn on_d() -> DecisionDay {
    DecisionDay {
        date: day(D),
        previous_session: day(PREVIOUS),
    }
}

fn strong() -> Financials {
    Financials {
        operating_income_ttm: Some(50),
        operating_cash_flow_ttm: Some(40),
        net_income_ttm: Some(30),
        net_income_owners_ttm: Some(30),
        equity: Some(100),
        equity_year_ago: Some(90),
        equity_owners: Some(100),
        equity_owners_year_ago: Some(90),
        total_liabilities: Some(60),
        cash: Some(20),
        short_term_investments: Some(5),
        interest_bearing_debt: Some(10),
        lease_liabilities: Some(5),
        eps_quarter: Some(px(130)),
        eps_quarter_year_ago: Some(px(100)),
        quality: Quality::Healthy,
    }
}

fn feed<T>(from: &str, through: &str, records: Vec<T>) -> Input<Feed<T>> {
    Input::Present(Feed {
        complete_from: day(from),
        complete_through: day(through),
        records,
        quality: Quality::Healthy,
    })
}

fn disclosure(date: &str, title: &str) -> Disclosure {
    Disclosure {
        date: day(date),
        title: title.into(),
        filing: format!("rcept-{date}"),
    }
}

/// ① met, ③ met (a running buyback), the disclosure feed as given.
fn inputs(disclosures: Input<Feed<Disclosure>>) -> HiddenGemInputs {
    HiddenGemInputs {
        financials: Input::Present(strong()),
        coverage: Input::Present(Coverage {
            report_dates: vec![day("2026-08-01")],
            census: None,
            quality: Quality::Healthy,
        }),
        turnover: Input::Unsupported("no source".into()),
        catalyst: Catalyst {
            buybacks: feed(
                "2026-01-01",
                PREVIOUS,
                vec![Buyback {
                    disclosed: day("2026-08-10"),
                    acquisition_end: Some(day("2026-11-09")),
                    purpose: "주가안정".into(),
                }],
            ),
            insider: feed("2026-01-01", PREVIOUS, Vec::new()),
            flows: feed("2026-06-01", PREVIOUS, Vec::new()),
            earnings: feed("2026-01-01", PREVIOUS, Vec::new()),
        },
        disclosures,
    }
}

fn judge(i: &HiddenGemInputs) -> (Option<bool>, &'static str) {
    let chart = Reading::new(Verdict::Unknown).note(Verdict::Unknown, "차트", "fixture");
    let evaluation = accumulate::evaluate(i, &chart, on_d());
    let t = thesis(i, &evaluation, on_d());
    (t.invalidated, t.reason)
}

/// The 90-day window of D: 2026-06-30 ..= the previous session.
const WINDOW_FROM: &str = "2026-06-30";

#[test]
fn the_thesis_is_intact_only_with_both_conditions_met_and_a_complete_feed() {
    let complete = feed(
        WINDOW_FROM,
        PREVIOUS,
        vec![disclosure("2026-09-01", "분기보고서")],
    );
    assert_eq!(judge(&inputs(complete)), (Some(false), "INTACT"));
}

#[test]
fn a_block_disclosure_within_90_days_invalidates() {
    for title in [
        "감사보고서제출(감사의견 거절)",
        "횡령·배임혐의발생",
        "상장폐지 결정",
        "회생절차개시신청",
        "주권매매거래정지",
    ] {
        let feed = feed(WINDOW_FROM, PREVIOUS, vec![disclosure("2026-09-01", title)]);
        assert_eq!(judge(&inputs(feed)), (Some(true), "BLOCK_EVENT"), "{title}");
    }
    // The window's first day counts; the day before it does not.
    let at_edge = feed(
        "2026-06-01",
        PREVIOUS,
        vec![disclosure(WINDOW_FROM, "주권매매거래정지")],
    );
    assert_eq!(judge(&inputs(at_edge)), (Some(true), "BLOCK_EVENT"));
    let before = feed(
        "2026-06-01",
        PREVIOUS,
        vec![disclosure("2026-06-29", "주권매매거래정지")],
    );
    assert_eq!(judge(&inputs(before)), (Some(false), "INTACT"));
    // A halt lifted is no block; embezzlement "해제" is still embezzlement.
    assert_eq!(block_category("주권매매거래정지해제"), None);
    assert_eq!(block_category("횡령·배임혐의 해소"), Some("embezzlement"));
    // A block found in a partial feed is still a block.
    let partial = feed(
        "2026-09-01",
        "2026-09-10",
        vec![disclosure("2026-09-05", "상장폐지 사유발생")],
    );
    assert_eq!(judge(&inputs(partial)), (Some(true), "BLOCK_EVENT"));
}

#[test]
fn a_financial_or_catalyst_condition_turning_not_met_invalidates() {
    let complete = || feed(WINDOW_FROM, PREVIOUS, Vec::new());
    let mut loss = inputs(complete());
    loss.financials = Input::Present(Financials {
        operating_income_ttm: Some(0),
        ..strong()
    });
    assert_eq!(judge(&loss), (Some(true), "FINANCIALS_NOT_MET"));
    // The buyback over and no other catalyst in a complete window.
    let mut quiet = inputs(complete());
    quiet.catalyst.buybacks = feed("2026-01-01", PREVIOUS, Vec::new());
    // Every weekday from 2026-06-01 through the previous session net selling.
    let mut selling = Vec::new();
    let mut date = day("2026-06-01");
    while date <= day(PREVIOUS) {
        if date.weekday().num_days_from_monday() < 5 {
            selling.push(stock_strategy::accumulate::FlowDay {
                date,
                foreign: -1,
                institution: -1,
                foreign_value: Some(-1_000),
                institution_value: Some(-1_000),
                avg_traded_value_20d: Some(100_000),
            });
        }
        date = date.succ_opt().expect("next");
    }
    quiet.catalyst.flows = feed("2026-06-01", PREVIOUS, selling);
    assert_eq!(judge(&quiet), (Some(true), "CATALYST_NOT_MET"));
}

#[test]
fn stale_or_missing_data_never_reads_as_an_intact_thesis() {
    // The feed ends before the previous session: not decided.
    let stale = feed(WINDOW_FROM, "2026-09-20", Vec::new());
    assert_eq!(judge(&inputs(stale)), (None, "UNDECIDED"));
    // The feed starts inside the window: not decided.
    let short = feed("2026-08-01", PREVIOUS, Vec::new());
    assert_eq!(judge(&inputs(short)), (None, "UNDECIDED"));
    // No feed at all (the US today): not decided.
    assert_eq!(
        judge(&inputs(Input::Unsupported(
            "no US block-list source".into()
        ))),
        (None, "UNDECIDED")
    );
    // ① unknown (an unreported item) with a complete feed: not decided.
    let mut open = inputs(feed(WINDOW_FROM, PREVIOUS, Vec::new()));
    open.financials = Input::Present(Financials {
        operating_cash_flow_ttm: None,
        ..strong()
    });
    assert_eq!(judge(&open), (None, "UNDECIDED"));
}
