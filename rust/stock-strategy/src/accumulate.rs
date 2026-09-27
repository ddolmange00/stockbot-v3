//! `STRATEGY.md` §3-2 HIDDEN_GEM — the four measurable conditions and the
//! grade, decided **only where every reading the canon leaves open agrees**.
//!
//! Pure: inputs and the decision date in, verdicts out. No clock, no I/O. The
//! producers of the inputs are Python jobs (`python/stockbot_io`, the
//! `acc_inputs.v1` snapshot) and the host publishes the grade
//! (`stock-host` `composition/derive_acc.rs`); neither decides anything this
//! module decides.
//!
//! # Three values, never a default
//!
//! Every condition is [`Verdict::Met`], [`Verdict::NotMet`] or
//! [`Verdict::Unknown`]. An input that was not produced, a source that does not
//! exist for the market, a window the source does not cover and a threshold
//! the canon does not state are all `Unknown` — never `NotMet`, never `Met`.
//! Conjunctions and disjunctions are Kleene's: `NotMet ∧ x = NotMet`,
//! `Met ∨ x = Met`, anything else with an `Unknown` is `Unknown`.
//!
//! # Readings the canon leaves open
//!
//! Where §3-2 names a quantity without fixing its definition, the kernel
//! evaluates **every candidate reading** and decides only when they agree;
//! otherwise the part is `Unknown` with a note naming the open point. Nothing
//! here picks one reading. The open points (each reported as a
//! `SPEC_CONFLICT` for an owner ruling) are:
//!
//! | part | readings evaluated |
//! |---|---|
//! | ① 순차입금/자본 < 1 | net debt ∈ [interest-bearing debt found − cash − short-term investments, total liabilities − cash]: `< equity` at the top ⇒ met, `≥ equity` at the bottom ⇒ not met |
//! | ① ROE ≥ 17% | TTM net income over ending equity, and over the mean of ending and year-ago equity |
//! | ③ 자사주 관측 창 | the disclosure inside the 60-day window, and inside its own acquisition period ("취득 완료 기한 3개월 = 관측 창") |
//! | ③ 외국인/기관 streak | both sides together (the legacy `combined_streak`), either side alone, and the two sides' sum |
//! | ③ streak 과 60일 창 | only the window's own days, and the whole run of any run that reaches into the window |
//! | ③ 내부자 순매수 | a reported holding change is not a trade reason: any insider report in the window is `Unknown` |
//! | ③ 실적 서프라이즈 | no threshold is stated: a release in the window with no estimate stored before it, or one beaten, is `Unknown`; one missed or met is not a surprise |
//! | ④ 차트 | box length, alignment window and volume dry-up/expansion are not defined: always `Unknown` |
//!
//! # The grade
//!
//! "4조건 전부 = A, 3조건 = B, 그 외 = C". With `m` conditions met and `u`
//! unknown: `m + u ≤ 2` ⇒ `C` whatever the unknowns turn out to be; `m = 4` ⇒
//! `A`; `m = 3 ∧ u = 0` ⇒ `B`; anything else has no grade ([`Evaluation::grade`]
//! is `None`). While ④ is undefined no instrument can reach `A` or `B`.
//!
//! # Windows and availability
//!
//! Windows are calendar windows ending the day before the decision date `D`
//! (the market-local date the decision is taken on): "최근 60일" = the days in
//! `[D − 60, D)`, "최근 6개월" = `[D − 6 months, D)`. A dated input is used
//! only when its date is **before** `D` — a DART filing is date-stamped
//! without an instant (`AvailabilityPolicy::NEXT_SESSION`), and a day's flow
//! is final only after that day's close. Each source states the span over
//! which it holds every record (`complete_from ..= complete_through`); a
//! verdict that needs the absence of a record is `Unknown` unless that span
//! reaches from the window's start through the last trading day before `D`
//! (the caller's `previous_session` — filings and flows follow the trading
//! calendar).

use chrono::{Days, Months, NaiveDate};
use serde::Serialize;
use stock_domain::numeric::Fixed;
use stock_domain::quality::Quality;

/// ③ "최근 60일 안에 하나 이상".
pub const CATALYST_WINDOW_DAYS: u64 = 60;
/// ② "최근 6개월 증권사 리포트 0건".
pub const COVERAGE_WINDOW_MONTHS: u32 = 6;
/// ③ "취득 완료 기한 3개월 = 관측 창" — the legal acquisition period.
pub const BUYBACK_PERIOD_MONTHS: u32 = 3;
/// ③ "외국인/기관 순매수 streak ≥ 5일".
pub const FLOW_STREAK_DAYS: usize = 5;
/// ① "분기 EPS YoY ≥ +25%".
pub const EPS_YOY_MIN_PERCENT: i128 = 25;
/// ① "ROE ≥ 17%".
pub const ROE_MIN_PERCENT: i128 = 17;
/// §3-2 "임직원 인센티브 목적 … 촉매 불인정": a buyback purpose naming any of
/// these is an incentive purpose. A purpose naming one of these **and** another
/// aim is mixed and decides nothing.
pub const INCENTIVE_PURPOSE_KEYWORDS: [&str; 9] = [
    "임직원",
    "성과",
    "보상",
    "상여",
    "우리사주",
    "주식매수선택권",
    "스톡옵션",
    "주식기준",
    "RSU",
];
/// A buyback purpose naming one of these states an aim besides incentives.
pub const SHAREHOLDER_PURPOSE_KEYWORDS: [&str; 5] = ["주가", "주주", "가치", "소각", "안정"];

// ── verdicts ────────────────────────────────────────────────────────────────

/// One three-valued verdict.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Verdict {
    Met,
    NotMet,
    Unknown,
}

impl Verdict {
    /// The wire code (`MET` | `NOT_MET` | `UNKNOWN`).
    pub const fn code(self) -> &'static str {
        match self {
            Verdict::Met => "MET",
            Verdict::NotMet => "NOT_MET",
            Verdict::Unknown => "UNKNOWN",
        }
    }

    const fn of(value: bool) -> Verdict {
        if value { Verdict::Met } else { Verdict::NotMet }
    }

    /// Kleene conjunction.
    pub const fn and(self, other: Verdict) -> Verdict {
        match (self, other) {
            (Verdict::NotMet, _) | (_, Verdict::NotMet) => Verdict::NotMet,
            (Verdict::Met, Verdict::Met) => Verdict::Met,
            _ => Verdict::Unknown,
        }
    }

    /// Kleene disjunction.
    pub const fn or(self, other: Verdict) -> Verdict {
        match (self, other) {
            (Verdict::Met, _) | (_, Verdict::Met) => Verdict::Met,
            (Verdict::NotMet, Verdict::NotMet) => Verdict::NotMet,
            _ => Verdict::Unknown,
        }
    }

    /// Two readings of one part: decided only when they agree.
    const fn agree(self, other: Verdict) -> Verdict {
        match (self, other) {
            (Verdict::Met, Verdict::Met) => Verdict::Met,
            (Verdict::NotMet, Verdict::NotMet) => Verdict::NotMet,
            _ => Verdict::Unknown,
        }
    }
}

/// A verdict and why — every `NotMet` and `Unknown` part names itself.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Reading {
    pub verdict: Verdict,
    /// One line per part that is not met or not known, `part: why`.
    pub notes: Vec<String>,
}

impl Reading {
    fn new(verdict: Verdict) -> Reading {
        Reading {
            verdict,
            notes: Vec::new(),
        }
    }

    fn note(mut self, verdict: Verdict, part: &str, why: impl Into<String>) -> Reading {
        if verdict != Verdict::Met {
            self.notes.push(format!("{part}: {}", why.into()));
        }
        self
    }
}

// ── inputs ──────────────────────────────────────────────────────────────────

/// One input as its producer stated it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Input<T> {
    /// Produced for this instrument.
    Present(T),
    /// The producer ran and could not produce it for this instrument (reason).
    Missing(String),
    /// No source for it exists in this market (reason, and what would make one).
    Unsupported(String),
}

impl<T> Input<T> {
    fn why(&self) -> &str {
        match self {
            Input::Present(_) => "present",
            Input::Missing(why) | Input::Unsupported(why) => why,
        }
    }
}

/// ① inputs: the latest statements available, amounts in whole units of the
/// statement currency. `None` = the statement does not report the item.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Financials {
    /// Trailing four quarters.
    pub operating_income_ttm: Option<i64>,
    pub operating_cash_flow_ttm: Option<i64>,
    pub net_income_ttm: Option<i64>,
    /// At the latest period end.
    pub equity: Option<i64>,
    /// At the period end one year earlier.
    pub equity_year_ago: Option<i64>,
    pub total_liabilities: Option<i64>,
    pub cash: Option<i64>,
    pub short_term_investments: Option<i64>,
    /// Borrowings and bonds found under the standard account ids — a floor of
    /// the interest-bearing debt (an issuer's own account ids are not read).
    pub interest_bearing_debt: Option<i64>,
    /// The latest quarter's EPS and the same quarter a year earlier.
    pub eps_quarter: Option<Fixed>,
    pub eps_quarter_year_ago: Option<Fixed>,
    pub quality: Quality,
}

/// ② coverage evidence: the dates of the broker reports each source knows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Coverage {
    /// Every report date seen, any source.
    pub report_dates: Vec<NaiveDate>,
    /// The span over which a source holds **every** report on the
    /// instrument; `None` when no source is a census (the owner's inbox and a
    /// broker-opinion ledger are not: an absent report proves nothing).
    pub census: Option<(NaiveDate, NaiveDate)>,
    pub quality: Quality,
}

/// ② holdings: whether foreign + institutional ownership is in the market's
/// bottom half.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Holdings {
    pub bottom_half: bool,
    pub quality: Quality,
}

/// One direct-acquisition buyback decision (자기주식 취득 결정; a trust
/// contract is not one — §3-2 "직접취득").
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Buyback {
    /// Disclosure date.
    pub disclosed: NaiveDate,
    /// Last day of the acquisition period, when stated.
    pub acquisition_end: Option<NaiveDate>,
    /// The stated purpose, verbatim.
    pub purpose: String,
}

/// A dated feed that holds every record from `complete_from` through
/// `complete_through`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Feed<T> {
    pub complete_from: NaiveDate,
    pub complete_through: NaiveDate,
    pub records: Vec<T>,
    pub quality: Quality,
}

/// One session's net buying, in shares.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FlowDay {
    pub date: NaiveDate,
    pub foreign: i64,
    pub institution: i64,
}

/// One earnings release and, when an estimate was stored before it, how the
/// actual compared.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Release {
    pub date: NaiveDate,
    /// `Some(Greater)` = beat, `Some(Less)` = missed, `Some(Equal)` = in line;
    /// `None` = no estimate stored before the release.
    pub versus_estimate: Option<core::cmp::Ordering>,
}

/// ③ inputs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Catalyst {
    pub buybacks: Input<Feed<Buyback>>,
    /// Insider holding-change reports (dates).
    pub insider: Input<Feed<NaiveDate>>,
    /// Consecutive sessions, oldest first, from `complete_from`.
    pub flows: Input<Feed<FlowDay>>,
    pub earnings: Input<Feed<Release>>,
}

/// Everything §3-2 reads for one instrument.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HiddenGemInputs {
    pub financials: Input<Financials>,
    pub coverage: Input<Coverage>,
    pub holdings: Input<Holdings>,
    pub catalyst: Catalyst,
}

// ── evaluation ──────────────────────────────────────────────────────────────

/// `A` | `B` | `C`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum Grade {
    A,
    B,
    C,
}

impl Grade {
    pub const fn code(self) -> &'static str {
        match self {
            Grade::A => "A",
            Grade::B => "B",
            Grade::C => "C",
        }
    }
}

/// The four conditions and what follows from them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Evaluation {
    pub quality_condition: Reading,
    pub neglect: Reading,
    pub catalyst: Reading,
    pub chart: Reading,
    /// Conditions met.
    pub met: u8,
    /// Conditions unknown.
    pub unknown: u8,
    /// The grade, when every open condition cannot change it.
    pub grade: Option<Grade>,
    /// §7-3 "HIDDEN_GEM 조건 ≥ 3", when decided.
    pub at_least_three: Option<bool>,
    /// The worst quality among the inputs read.
    pub input_quality: Quality,
}

/// The day a decision is taken on: its market-local date and the last
/// trading day before it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DecisionDay {
    pub date: NaiveDate,
    pub previous_session: NaiveDate,
}

/// Evaluates §3-2 for one instrument on `day`.
pub fn evaluate(inputs: &HiddenGemInputs, day: DecisionDay) -> Evaluation {
    let mut quality = Quality::Healthy;
    let mut worst = |q: Quality| {
        if rank(q) > rank(quality) {
            quality = q;
        }
    };
    if let Input::Present(f) = &inputs.financials {
        worst(f.quality);
    }
    if let Input::Present(c) = &inputs.coverage {
        worst(c.quality);
    }
    if let Input::Present(h) = &inputs.holdings {
        worst(h.quality);
    }
    for q in [
        feed_quality(&inputs.catalyst.buybacks),
        feed_quality(&inputs.catalyst.insider),
        feed_quality(&inputs.catalyst.flows),
        feed_quality(&inputs.catalyst.earnings),
    ]
    .into_iter()
    .flatten()
    {
        worst(q);
    }
    let quality_condition = quality_condition(&inputs.financials);
    let neglect = neglect(&inputs.coverage, &inputs.holdings, day);
    let catalyst = catalyst(&inputs.catalyst, day);
    let chart = chart();
    let verdicts = [
        quality_condition.verdict,
        neglect.verdict,
        catalyst.verdict,
        chart.verdict,
    ];
    let met = verdicts.iter().filter(|v| **v == Verdict::Met).count() as u8;
    let unknown = verdicts.iter().filter(|v| **v == Verdict::Unknown).count() as u8;
    let grade = if met + unknown <= 2 {
        Some(Grade::C)
    } else if met == 4 {
        Some(Grade::A)
    } else if met == 3 && unknown == 0 {
        Some(Grade::B)
    } else {
        None
    };
    let at_least_three = if met >= 3 {
        Some(true)
    } else if met + unknown < 3 {
        Some(false)
    } else {
        None
    };
    Evaluation {
        quality_condition,
        neglect,
        catalyst,
        chart,
        met,
        unknown,
        grade,
        at_least_three,
        input_quality: quality,
    }
}

fn feed_quality<T>(input: &Input<Feed<T>>) -> Option<Quality> {
    match input {
        Input::Present(feed) => Some(feed.quality),
        _ => None,
    }
}

const fn rank(quality: Quality) -> u8 {
    match quality {
        Quality::Healthy => 0,
        Quality::Degraded => 1,
        Quality::Stale => 2,
        Quality::Conflicted => 3,
        Quality::Unsupported => 4,
        Quality::Missing => 5,
    }
}

// ── ① quality ───────────────────────────────────────────────────────────────

/// "영업이익·영업현금흐름 양수 ∧ 순차입금/자본 < 1 ∧ (분기 EPS YoY ≥ +25% 또는
/// ROE ≥ 17%)".
fn quality_condition(input: &Input<Financials>) -> Reading {
    let f = match input {
        Input::Present(f) => f,
        other => {
            return Reading::new(Verdict::Unknown).note(
                Verdict::Unknown,
                "financials",
                other.why().to_string(),
            );
        }
    };
    let positive = |value: Option<i64>| value.map_or(Verdict::Unknown, |v| Verdict::of(v > 0));
    let oi = positive(f.operating_income_ttm);
    let ocf = positive(f.operating_cash_flow_ttm);
    let leverage = leverage(f);
    let eps = eps_growth(f);
    let roe = roe(f);
    let growth = eps.or(roe);
    let verdict = oi.and(ocf).and(leverage).and(growth);
    Reading::new(verdict)
        .note(oi, "operating_income_ttm>0", describe(f.operating_income_ttm))
        .note(
            ocf,
            "operating_cash_flow_ttm>0",
            describe(f.operating_cash_flow_ttm),
        )
        .note(
            leverage,
            "net_debt/equity<1",
            if leverage == Verdict::Unknown {
                "the net-debt readings disagree or an item is not reported (SPEC_CONFLICT: 순차입금 정의)"
            } else {
                "not below one"
            },
        )
        .note(
            growth,
            "eps_yoy>=25%|roe>=17%",
            if growth == Verdict::Unknown {
                "an item is not reported, or the two ROE readings disagree (SPEC_CONFLICT: ROE 분모)"
            } else {
                "neither holds"
            },
        )
}

fn describe(value: Option<i64>) -> String {
    match value {
        Some(v) => format!("{v}"),
        None => "not reported".to_string(),
    }
}

/// Net debt below equity, decided over the bounds of every net-debt reading.
fn leverage(f: &Financials) -> Verdict {
    let Some(equity) = f.equity else {
        return Verdict::Unknown;
    };
    if equity <= 0 {
        // A ratio over no positive equity is not "< 1" under any reading.
        return Verdict::NotMet;
    }
    let equity = i128::from(equity);
    // The top: every reading's debt is part of the liabilities, and every
    // reading's cash-like assets include the cash.
    if let (Some(liabilities), Some(cash)) = (f.total_liabilities, f.cash)
        && i128::from(liabilities) - i128::from(cash) < equity
    {
        return Verdict::Met;
    }
    // The bottom: the debt found is a floor, the cash-like assets at most the
    // cash and the short-term investments.
    if let (Some(debt), Some(cash), Some(investments)) =
        (f.interest_bearing_debt, f.cash, f.short_term_investments)
        && i128::from(debt) - i128::from(cash) - i128::from(investments) >= equity
    {
        return Verdict::NotMet;
    }
    Verdict::Unknown
}

/// Quarterly EPS YoY ≥ 25 %, only over a positive year-ago base (the legacy
/// `_yoy` rule: a growth rate from a loss or a zero is not comparable).
fn eps_growth(f: &Financials) -> Verdict {
    let (Some(now), Some(then)) = (f.eps_quarter, f.eps_quarter_year_ago) else {
        return Verdict::Unknown;
    };
    let scale = now.scale().max(then.scale());
    let (Ok(now), Ok(then)) = (now.normalize_to(scale), then.normalize_to(scale)) else {
        return Verdict::Unknown;
    };
    let (now, then) = (i128::from(now.raw()), i128::from(then.raw()));
    if then <= 0 {
        return Verdict::NotMet;
    }
    // (now − then) / then ≥ 25/100  ⟺  100·(now − then) ≥ 25·then.
    Verdict::of(100 * (now - then) >= EPS_YOY_MIN_PERCENT * then)
}

/// ROE ≥ 17 % over ending equity and over average equity, agreed.
fn roe(f: &Financials) -> Verdict {
    let (Some(income), Some(equity)) = (f.net_income_ttm, f.equity) else {
        return Verdict::Unknown;
    };
    let income = i128::from(income);
    let ending = i128::from(equity);
    let ratio_at = |denominator2: i128| -> Verdict {
        // income / (denominator2 / 2) ≥ 17/100 ⟺ 200·income ≥ 17·denominator2.
        if denominator2 <= 0 {
            return Verdict::NotMet;
        }
        Verdict::of(200 * income >= ROE_MIN_PERCENT * denominator2)
    };
    let on_ending = ratio_at(2 * ending);
    let on_average = match f.equity_year_ago {
        Some(prior) => ratio_at(ending + i128::from(prior)),
        None => Verdict::Unknown,
    };
    on_ending.agree(on_average)
}

// ── ② neglect ───────────────────────────────────────────────────────────────

/// "최근 6개월 증권사 리포트 0건 ∧ 기관 보유 낮음(외국인·기관 합산 보유율 하위 절반)".
fn neglect(coverage: &Input<Coverage>, holdings: &Input<Holdings>, day: DecisionDay) -> Reading {
    let decision = day.date;
    let start = months_before(decision, COVERAGE_WINDOW_MONTHS);
    let reports = match coverage {
        Input::Present(c) => {
            let seen = c
                .report_dates
                .iter()
                .filter(|day| start.is_some_and(|start| **day >= start) && **day < decision)
                .count();
            if seen > 0 {
                (
                    Verdict::NotMet,
                    format!("{seen} report(s) since {}", fmt_day(start)),
                )
            } else if c.census.zip(start).is_some_and(|((from, through), start)| {
                from <= start && through >= day.previous_session
            }) {
                (Verdict::Met, String::new())
            } else {
                (
                    Verdict::Unknown,
                    "no report seen, and no source is a census of broker coverage".to_string(),
                )
            }
        }
        other => (Verdict::Unknown, other.why().to_string()),
    };
    let held = match holdings {
        Input::Present(h) => (
            Verdict::of(h.bottom_half),
            "not in the bottom half".to_string(),
        ),
        other => (Verdict::Unknown, other.why().to_string()),
    };
    Reading::new(reports.0.and(held.0))
        .note(reports.0, "reports_6m==0", reports.1)
        .note(held.0, "foreign+institution_holding_bottom_half", held.1)
}

// ── ③ catalyst ──────────────────────────────────────────────────────────────

/// "최근 60일 안에 하나 이상: 자사주 직접취득 공시 · 내부자 순매수 · 외국인/기관
/// 순매수 streak ≥ 5일 · 실적 서프라이즈".
fn catalyst(inputs: &Catalyst, day: DecisionDay) -> Reading {
    let window = day.date.checked_sub_days(Days::new(CATALYST_WINDOW_DAYS));
    let buyback = buyback(&inputs.buybacks, day, window);
    let insider = insider(&inputs.insider, day, window);
    let flow = flow(&inputs.flows, day, window);
    let earnings = earnings(&inputs.earnings, day, window);
    let verdict = buyback.0.or(insider.0).or(flow.0).or(earnings.0);
    Reading::new(verdict)
        .note(buyback.0, "buyback_direct", buyback.1)
        .note(insider.0, "insider_net_buy", insider.1)
        .note(flow.0, "flow_streak>=5", flow.1)
        .note(earnings.0, "earnings_surprise", earnings.1)
}

/// Whether `feed` holds every record from `start` through the last trading
/// day before the decision.
fn covers<T>(feed: &Feed<T>, start: Option<NaiveDate>, day: DecisionDay) -> bool {
    start.is_some_and(|start| feed.complete_from <= start)
        && feed.complete_through >= day.previous_session
}

/// Why `feed` cannot show an absence.
fn incomplete<T>(what: &str, feed: &Feed<T>) -> String {
    format!(
        "the {what} is complete only over {} ..= {}",
        feed.complete_from, feed.complete_through
    )
}

fn buyback(
    input: &Input<Feed<Buyback>>,
    day: DecisionDay,
    window: Option<NaiveDate>,
) -> (Verdict, String) {
    let decision = day.date;
    let feed = match input {
        Input::Present(feed) => feed,
        other => return (Verdict::Unknown, other.why().to_string()),
    };
    let period_start = months_before(decision, BUYBACK_PERIOD_MONTHS);
    let mut verdict = Verdict::NotMet;
    let mut why = Vec::new();
    for record in feed.records.iter().filter(|r| r.disclosed < decision) {
        let purpose = purpose(&record.purpose);
        // Reading A: disclosed inside the 60-day window.
        let in_window = window.is_some_and(|start| record.disclosed >= start);
        // Reading B: the acquisition period still runs on the decision date.
        let in_period = match record.acquisition_end {
            Some(end) => Verdict::of(decision <= end),
            None => Verdict::Unknown,
        };
        let timing = Verdict::of(in_window).agree(in_period);
        let this = purpose.and(timing);
        if this != Verdict::NotMet {
            why.push(format!(
                "{} purpose={} window={} period={}",
                record.disclosed,
                purpose.code(),
                in_window,
                in_period.code()
            ));
        }
        verdict = verdict.or(this);
    }
    if verdict == Verdict::NotMet && !(covers(feed, window, day) && covers(feed, period_start, day))
    {
        verdict = Verdict::Unknown;
        why.push(incomplete("disclosure feed", feed));
    }
    (verdict, why.join("; "))
}

/// Incentive purposes are no catalyst; a purpose naming both is undecided.
fn purpose(text: &str) -> Verdict {
    let incentive = INCENTIVE_PURPOSE_KEYWORDS.iter().any(|k| text.contains(k));
    let shareholder = SHAREHOLDER_PURPOSE_KEYWORDS
        .iter()
        .any(|k| text.contains(k));
    match (incentive, shareholder) {
        (true, false) => Verdict::NotMet,
        (false, true) => Verdict::Met,
        _ => Verdict::Unknown,
    }
}

fn insider(
    input: &Input<Feed<NaiveDate>>,
    day: DecisionDay,
    window: Option<NaiveDate>,
) -> (Verdict, String) {
    let decision = day.date;
    let feed = match input {
        Input::Present(feed) => feed,
        other => return (Verdict::Unknown, other.why().to_string()),
    };
    let seen = feed
        .records
        .iter()
        .filter(|day| window.is_some_and(|start| **day >= start) && **day < decision)
        .count();
    if seen > 0 {
        (
            Verdict::Unknown,
            format!(
                "{seen} insider report(s) in the window; a holding change is not a trade reason (SPEC_CONFLICT: 내부자 순매수)"
            ),
        )
    } else if covers(feed, window, day) {
        (
            Verdict::NotMet,
            "no insider report in the window".to_string(),
        )
    } else {
        (Verdict::Unknown, incomplete("insider feed", feed))
    }
}

fn flow(
    input: &Input<Feed<FlowDay>>,
    day: DecisionDay,
    window: Option<NaiveDate>,
) -> (Verdict, String) {
    let decision = day.date;
    let feed = match input {
        Input::Present(feed) => feed,
        other => return (Verdict::Unknown, other.why().to_string()),
    };
    let Some(start) = window else {
        return (Verdict::Unknown, "no window".to_string());
    };
    let days: Vec<&FlowDay> = feed.records.iter().filter(|d| d.date < decision).collect();
    let both = |d: &FlowDay| d.foreign > 0 && d.institution > 0;
    let foreign = |d: &FlowDay| d.foreign > 0;
    let institution = |d: &FlowDay| d.institution > 0;
    let sum = |d: &FlowDay| i128::from(d.foreign) + i128::from(d.institution) > 0;
    // Met: both sides together for five of the window's own days — every
    // reading holds then.
    if longest(&days, start, both, false).0 >= FLOW_STREAK_DAYS {
        return (Verdict::Met, String::new());
    }
    // Not met: under every reading, every run reaching into the window —
    // counted whole — is shorter than five, and no run is cut by the start of
    // the feed.
    let mut open = false;
    let mut longest_any = 0;
    for predicate in [foreign as fn(&FlowDay) -> bool, institution, sum] {
        let (length, cut) = longest(&days, start, predicate, true);
        longest_any = longest_any.max(length);
        open |= cut;
    }
    if longest_any < FLOW_STREAK_DAYS && !open && covers(feed, window, day) {
        return (
            Verdict::NotMet,
            format!("longest one-sided run {longest_any} session(s)"),
        );
    }
    (
        Verdict::Unknown,
        if covers(feed, window, day) {
            format!(
                "a one-sided or summed run of {longest_any} session(s): the readings of \"외국인/기관\" disagree (SPEC_CONFLICT)"
            )
        } else {
            incomplete("flow series", feed)
        },
    )
}

/// The longest run of `predicate` touching `[start, …)`: counting only the
/// window's own days, or (`whole`) the whole run. `cut` = a run that reaches
/// the window starts at the first day of the series, so its length there is a
/// floor.
fn longest(
    days: &[&FlowDay],
    start: NaiveDate,
    predicate: impl Fn(&FlowDay) -> bool,
    whole: bool,
) -> (usize, bool) {
    let mut best = 0;
    let mut cut = false;
    let mut run = 0;
    let mut run_starts_series = false;
    for (index, day) in days.iter().enumerate() {
        if predicate(day) {
            if run == 0 {
                run_starts_series = index == 0;
            }
            if whole || day.date >= start {
                run += 1;
            }
            if day.date >= start {
                best = best.max(run);
                cut |= run_starts_series;
            }
        } else {
            run = 0;
        }
    }
    (best, cut)
}

fn earnings(
    input: &Input<Feed<Release>>,
    day: DecisionDay,
    window: Option<NaiveDate>,
) -> (Verdict, String) {
    let decision = day.date;
    let feed = match input {
        Input::Present(feed) => feed,
        other => return (Verdict::Unknown, other.why().to_string()),
    };
    let mut verdict = Verdict::NotMet;
    let mut why = Vec::new();
    for release in feed
        .records
        .iter()
        .filter(|r| window.is_some_and(|start| r.date >= start) && r.date < decision)
    {
        let this = match release.versus_estimate {
            None => {
                why.push(format!("{}: no estimate stored before it", release.date));
                Verdict::Unknown
            }
            Some(core::cmp::Ordering::Greater) => {
                why.push(format!(
                    "{}: beat, no surprise threshold stated (SPEC_CONFLICT)",
                    release.date
                ));
                Verdict::Unknown
            }
            Some(_) => Verdict::NotMet,
        };
        verdict = verdict.or(this);
    }
    if verdict == Verdict::NotMet && !covers(feed, window, day) {
        verdict = Verdict::Unknown;
        why.push(incomplete("release feed", feed));
    }
    (verdict, why.join("; "))
}

// ── ④ chart ─────────────────────────────────────────────────────────────────

/// "장기 베이스(≥ 8주 박스) 후 구조 전환: 50>150>200 정배열 진입 또는 200일선
/// 상향 전환, 52주 고점 −25% 이내, 거래량 드라이업→확대" — the box, the
/// alignment window and the volume terms are not defined.
fn chart() -> Reading {
    Reading::new(Verdict::Unknown).note(
        Verdict::Unknown,
        "chart",
        "SPEC_CONFLICT: box definition, alignment window and volume dry-up/expansion are not defined",
    )
}

// ── dates ───────────────────────────────────────────────────────────────────

fn months_before(day: NaiveDate, months: u32) -> Option<NaiveDate> {
    day.checked_sub_months(Months::new(months))
}

fn fmt_day(day: Option<NaiveDate>) -> String {
    day.map_or_else(|| "?".to_string(), |d| d.to_string())
}
