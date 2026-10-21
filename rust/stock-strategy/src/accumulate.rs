//! `STRATEGY.md` §3-2 HIDDEN_GEM — the four measurable conditions and the
//! grade, under the definitions decided on 2026-10-21 (below).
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
//! exist for the market and a window the source does not cover are `Unknown`
//! — never `NotMet`, never `Met` — and the note names **which input** is
//! missing for that instrument. Conjunctions and disjunctions are Kleene's:
//! `NotMet ∧ x = NotMet`, `Met ∨ x = Met`, anything else with an `Unknown` is
//! `Unknown`.
//!
//! # Definitions — 정민님 위임 결정 2026-10-21
//!
//! §3-2 named these quantities without fixing them; until 2026-10-21 the
//! kernel judged a part only where every candidate reading agreed. The owner
//! delegated the choice ("결정항목 너가 조사해서 채워"); each part now has one
//! definition, the Korean sell-side / statutory convention where one exists.
//! The same table is in `STRATEGY.md` §3-2.
//!
//! | part | decided definition | why · source |
//! |---|---|---|
//! | ① 순차입금 | 총차입금(단기차입금·유동성장기차입금·장기차입금·사채·유동성사채) **+ 리스부채(유동·비유동)** − 현금및현금성자산 − 단기금융상품; 분모 = 자본총계(연결) | 국내 신용평가 3사의 총차입금 정의(K-IFRS 1116 시행 2019 이후 리스부채 포함)와 증권사 순차입금비율 관행. 단기금융상품 미보고 = 0(순차입금을 키우는 쪽 — 거짓 충족 없음). 차입금은 DART 표준 계정 id 로 찾은 값(회사 고유 계정은 읽지 않음) |
//! | ① ROE | **지배주주 순이익(최근 4분기) / 평균 지배주주지분**, 평균 = (기말 + 1년 전 같은 시점) / 2 | FnGuide·증권사 ROE(지배) 관행. 분자가 4분기 합이므로 분모도 같은 12개월의 양 끝 평균. 별도(OFS) 재무제표는 비지배지분이 없어 지배 = 전체 |
//! | ② 리포트 0건 | 커버리지 = **투자의견(목표가)을 낸 증권사 리포트**; 센서스 = KIS 종목투자의견 원장(`FHKST663300C0`)이 조회한 구간 전체 | 컨센서스 집계(FnGuide 커버리지 수)가 세는 것도 의견 낸 증권사다. 대표님 리포트 인박스는 부재의 증거가 아니다. 응답 상한 100행은 리포트가 *있는* 종목만 자르므로(그 종목은 이미 미충족) 0건 판정에 영향 없음 |
//! | ② 거래대금 하위 절반 [U] | **같은 섹터 안 중앙 거래대금 하위 절반**: 그 종목의 중앙 거래대금 < 같은 섹터(core 스크린 업종) 종목들의 중앙 거래대금의 중앙값(엄격 미만). 원천 = 생산자가 실은 core 스크린 행(`median_turnover_krw` · 미장 `median_dollar_volume_usd`)과 그 거래일 | 리드 결정 2026-10-21([U] — 정민님 확인 전 초기값): 종목별 기관 보유율의 공개 일별 원천이 없어 옛 조건(외국인·기관 합산 보유율 하위 절반)은 어떤 종목도 판정할 수 없었다(A·B 등급 구조적 불가). 그 조건은 삭제하고 '관심 밖'을 시장이 실제로 거래하는 양(같은 섹터 대비)으로 잰다 |
//! | ③ 자사주 관측 창 | **취득 기간 안**: 판정일 ≤ 공시된 취득 종료일(종료일 미기재 = 공시일 + 3개월) | §3-2 괄호 "취득 완료 기한 3개월 = 관측 창" 그대로 — 회사가 실제로 장에서 사는 기간. 직접취득 결정 후 3개월 안 취득(자본시장법 시행령 §176의2). 목적에 임직원 보상 문구가 있으면 불인정, 그 외 목적은 인정 |
//! | ③ 외국인/기관 연속 | **어느 한쪽이라도** 5거래일 연속 순매수. 연속에 세는 날 = 그날 그쪽 순매수 **금액 ≥ 그 종목 20거래일 평균 거래대금의 1 %** [U](20거래일 = 그날까지의 완료 일봉 20개, 생산자가 레코드마다 싣는다). 연속은 통째로 센다 — 창(최근 60일) 안 세션을 하나라도 포함한 연속이면 창 밖에서 시작한 날도 길이에 넣는다 | "/" = 또는. 소형주에는 외국인·기관 동반 매수가 드물다(레거시 `combined_streak` 동반 조건은 이 정의에 포함됨). 금액 하한 = 리드 결정 2026-10-21([U]): 하루 +14주 같은 잡음 순매수를 연속에 세지 않는다. 금액·평균이 없는 날은 센 경우와 안 센 경우를 둘 다 보고 답이 같을 때만 판정 |
//! | ③ 내부자 순매수 | 임원·주요주주 소유보고 중 **장내매수 − 장내매도 수량 > 0**(증여·상속·스톡옵션 행사·신주 배정 제외) | 내부자 거래 연구의 표준(Lakonishok–Lee 2001, Cohen–Malloy–Pomorski 2012 — 장내 거래만). DART `elestock` 은 사유 없이 증감만 주므로 창 안 보고가 있으면 "사유별 수량 미수집"을 적은 판정 불가 |
//! | ③ 실적 서프라이즈 | 잠정·확정 실적 **영업이익이 발표 전 마지막 컨센서스 대비 +10% 이상** | 국내 증권가 관행(컨센서스 ±10% = 어닝 서프라이즈/쇼크). 컨센서스는 발표 전 저장된 값만(PIT). 저장된 실적 컨센서스가 없으면 그 발표마다 "발표 전 컨센서스 없음" |
//!
//! ④ 차트 was ruled by the owner on 2026-09-27 (the legacy trend template and
//! 80-session box, [`chart`]); it is judged from completed daily bars by the
//! caller and handed to [`evaluate`]. The same ruling fixed the thesis
//! invalidation ([`thesis`]) and the weekly tranche cadence ([`tranche`]).
//!
//! # Evidence
//!
//! Every reading lists each of its parts ([`Part`]), met or not: a stable id,
//! the verdict, the observed value in words (never blank), the inputs read,
//! the kind of record it rests on and the date that record runs through. A
//! reader shows these; it computes none. `Reading::notes` keeps the
//! `part: value` line of each part not met (the thesis reason reads them).
//!
//! # The grade
//!
//! "4조건 전부 = A, 3조건 = B, 그 외 = C". With `m` conditions met and `u`
//! unknown: `m + u ≤ 2` ⇒ `C` whatever the unknowns turn out to be; `m = 4` ⇒
//! `A`; `m = 3 ∧ u = 0` ⇒ `B`; anything else has no grade ([`Evaluation::grade`]
//! is `None`).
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

pub mod chart;
pub mod thesis;
pub mod tranche;

use chrono::{Days, Months, NaiveDate};
use serde::Serialize;
use stock_domain::numeric::Fixed;
use stock_domain::quality::Quality;

/// ③ "최근 60일 안에 하나 이상".
pub const CATALYST_WINDOW_DAYS: u64 = 60;
/// ② "최근 6개월 증권사 리포트 0건".
pub const COVERAGE_WINDOW_MONTHS: u32 = 6;
/// ③ "취득 완료 기한 3개월 = 관측 창" — the legal acquisition period, the
/// window when a disclosure states no end.
pub const BUYBACK_PERIOD_MONTHS: u32 = 3;
/// ③ "외국인/기관 순매수 streak ≥ 5일".
pub const FLOW_STREAK_DAYS: usize = 5;
/// ③ a session counts in a streak only when that side's net buying is at
/// least this % of the instrument's 20-session average traded value [U]
/// (module doc).
pub const FLOW_MIN_PERCENT_OF_AVG_VALUE: i128 = 1;
/// ① "분기 EPS YoY ≥ +25%".
pub const EPS_YOY_MIN_PERCENT: i128 = 25;
/// ① "ROE ≥ 17%".
pub const ROE_MIN_PERCENT: i128 = 17;
/// ③ 실적 서프라이즈: operating income at least this far above the consensus
/// stored before the release (module doc).
pub const SURPRISE_MIN_PERCENT: i128 = 10;
/// §3-2 "임직원 인센티브 목적 … 촉매 불인정": a buyback purpose naming any of
/// these is an incentive purpose and not a catalyst, whatever else it names
/// (module doc).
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
}

/// One part of a condition and what it rests on (module doc, "Evidence").
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Part {
    /// Stable id (`quality.operating_income`, `neglect.reports`,
    /// `catalyst.flow_streak`, …).
    pub id: String,
    /// The part as the canon words it.
    pub part: String,
    pub verdict: Verdict,
    /// The observed value in words — never blank.
    pub value: String,
    /// The snapshot inputs read (`financials`, `coverage`, `turnover`,
    /// `buybacks`, `insider`, `flows`, `earnings`, `bars.d1`).
    pub inputs: Vec<String>,
    /// The kind of record the value rests on.
    pub source: String,
    /// The last day that record covers, when it has one.
    pub as_of: Option<NaiveDate>,
}

impl Part {
    /// A part with its id, words, verdict and value; no input, source or date yet.
    pub fn new(id: &str, part: &str, verdict: Verdict, value: impl Into<String>) -> Part {
        Part {
            id: id.to_string(),
            part: part.to_string(),
            verdict,
            value: value.into(),
            inputs: Vec::new(),
            source: String::new(),
            as_of: None,
        }
    }

    /// The inputs read and the record kind.
    pub fn from(mut self, inputs: &[&str], source: &str) -> Part {
        self.inputs = inputs.iter().map(|s| (*s).to_string()).collect();
        self.source = source.to_string();
        self
    }

    /// The last day the record covers.
    pub fn as_of(mut self, day: Option<NaiveDate>) -> Part {
        self.as_of = day;
        self
    }
}

/// A verdict and its parts — every part, met or not, with its value.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Reading {
    pub verdict: Verdict,
    /// One line per part that is not met or not known, `part: value`.
    pub notes: Vec<String>,
    /// Every part, met or not (module doc, "Evidence").
    pub parts: Vec<Part>,
}

impl Reading {
    /// A reading with no part yet.
    pub fn new(verdict: Verdict) -> Reading {
        Reading {
            verdict,
            notes: Vec::new(),
            parts: Vec::new(),
        }
    }

    /// Adds a part; one not met also adds its `part: value` note.
    pub fn with(mut self, part: Part) -> Reading {
        if part.verdict != Verdict::Met {
            self.notes.push(format!("{}: {}", part.part, part.value));
        }
        self.parts.push(part);
        self
    }

    /// Adds a part named only by its words, with `why` as its value.
    pub fn note(self, verdict: Verdict, part: &str, why: impl Into<String>) -> Reading {
        self.with(Part::new(part, part, verdict, why))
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
    /// Trailing four quarters' net income attributable to the owners of the
    /// parent (지배주주 순이익) — ROE's numerator.
    pub net_income_owners_ttm: Option<i64>,
    /// Total equity (자본총계) at the latest period end — the net-debt ratio's
    /// denominator.
    pub equity: Option<i64>,
    /// Total equity at the period end one year earlier.
    pub equity_year_ago: Option<i64>,
    /// Equity attributable to the owners of the parent (지배주주지분) at the
    /// latest period end and one year earlier — ROE's average denominator.
    pub equity_owners: Option<i64>,
    pub equity_owners_year_ago: Option<i64>,
    pub total_liabilities: Option<i64>,
    pub cash: Option<i64>,
    pub short_term_investments: Option<i64>,
    /// Borrowings and bonds found under the standard account ids (an issuer's
    /// own account ids are not read).
    pub interest_bearing_debt: Option<i64>,
    /// Lease liabilities, current and non-current (K-IFRS 1116 / ASC 842),
    /// under the standard account ids. `None` = not stated by the producer.
    pub lease_liabilities: Option<i64>,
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
    /// The span over which a source holds **every** covering report (one with
    /// an investment opinion, module doc) on the instrument — the KIS
    /// investment-opinion ledger's queried span; `None` when no census source
    /// answered (the owner's inbox is never one: an absent report there
    /// proves nothing).
    pub census: Option<(NaiveDate, NaiveDate)>,
    pub quality: Quality,
}

/// ② turnover [U]: the instrument's median daily traded value and its
/// sector's (module doc), as the producer read them off one core screen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Turnover {
    /// The instrument's median daily traded value, whole currency units.
    pub value: i64,
    pub currency: String,
    /// The core screen's sector of the instrument.
    pub sector: String,
    /// The median of the sector's instruments' median traded values.
    pub sector_median: i64,
    /// Instruments of the sector with a traded value.
    pub sector_size: u32,
    /// The core screen's trading date.
    pub trading_date: NaiveDate,
    /// The column read (`core_screen_rows.median_turnover_krw`, …).
    pub source: String,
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

/// One session's net buying: shares, the amounts and the instrument's
/// 20-session average traded value through that session (amounts in whole
/// currency units; `None` = not carried).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FlowDay {
    pub date: NaiveDate,
    pub foreign: i64,
    pub institution: i64,
    pub foreign_value: Option<i64>,
    pub institution_value: Option<i64>,
    pub avg_traded_value_20d: Option<i64>,
}

/// One earnings release: the operating income it reported and the consensus
/// operating income stored **before** it (same period, same unit).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Release {
    pub date: NaiveDate,
    /// The released operating income; `None` = not carried.
    pub operating_income: Option<i64>,
    /// The consensus mean last stored before the release; `None` = none stored.
    pub consensus_before: Option<i64>,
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

/// Everything §3-2 and the §7-2 thesis read for one instrument (the chart is
/// judged from bars by the caller, [`chart::chart_condition`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HiddenGemInputs {
    pub financials: Input<Financials>,
    pub coverage: Input<Coverage>,
    pub turnover: Input<Turnover>,
    pub catalyst: Catalyst,
    /// Disclosure titles — the §7-1 ⑤ block list of the thesis
    /// ([`thesis::thesis`]).
    pub disclosures: Input<Feed<thesis::Disclosure>>,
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

/// Evaluates §3-2 for one instrument on `day`, with ④ as the caller judged it
/// from the instrument's completed daily bars ([`chart::chart_condition`]).
pub fn evaluate(inputs: &HiddenGemInputs, chart: &Reading, day: DecisionDay) -> Evaluation {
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
    if let Input::Present(t) = &inputs.turnover {
        worst(t.quality);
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
    let neglect = neglect(&inputs.coverage, &inputs.turnover, day);
    let catalyst = catalyst(&inputs.catalyst, day);
    let chart = chart.clone();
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

/// How bad a quality is, `HEALTHY` 0 … `MISSING` 5 (the worst of several
/// inputs is the one of highest rank).
pub const fn rank(quality: Quality) -> u8 {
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
    const SOURCE: &str = "정기보고서 재무제표(최근 4분기 · 기말)";
    let f = match input {
        Input::Present(f) => f,
        other => {
            return Reading::new(Verdict::Unknown).with(
                Part::new("quality.financials", "재무", Verdict::Unknown, other.why())
                    .from(&["financials"], SOURCE),
            );
        }
    };
    let positive = |value: Option<i64>| value.map_or(Verdict::Unknown, |v| Verdict::of(v > 0));
    let oi = positive(f.operating_income_ttm);
    let ocf = positive(f.operating_cash_flow_ttm);
    let (leverage, leverage_why) = leverage(f);
    let (eps, eps_why) = eps_growth(f);
    let (roe, roe_why) = roe(f);
    let growth = eps.or(roe);
    let verdict = oi.and(ocf).and(leverage).and(growth);
    let part = |id: &str, words: &str, verdict: Verdict, value: String| {
        Part::new(id, words, verdict, value).from(&["financials"], SOURCE)
    };
    Reading::new(verdict)
        .with(part(
            "quality.operating_income",
            "영업이익(최근 4분기) > 0",
            oi,
            describe("영업이익", f.operating_income_ttm),
        ))
        .with(part(
            "quality.operating_cash_flow",
            "영업현금흐름(최근 4분기) > 0",
            ocf,
            describe("영업현금흐름", f.operating_cash_flow_ttm),
        ))
        .with(part(
            "quality.leverage",
            "순차입금/자본 < 1",
            leverage,
            leverage_why,
        ))
        .with(part(
            "quality.growth",
            "분기 EPS 전년비 ≥ +25% 또는 ROE ≥ 17%",
            growth,
            format!("EPS {eps_why} · ROE {roe_why}"),
        ))
}

fn describe(what: &str, value: Option<i64>) -> String {
    match value {
        Some(v) => format!("{what} {v}"),
        None => format!("{what} 보고되지 않음"),
    }
}

/// Net debt below total equity (module doc: borrowings and bonds + lease
/// liabilities − cash − short-term financial instruments; an unreported
/// short-term instrument is 0, which can only raise the net debt).
///
/// With the lease liabilities not stated (a snapshot written before the
/// producer carried them), the part is still decided where the lease cannot
/// change it: lease ≥ 0 bounds the net debt from below by the debt alone, and
/// every liability bounds it from above.
fn leverage(f: &Financials) -> (Verdict, String) {
    let Some(equity) = f.equity else {
        return (Verdict::Unknown, "자본총계 보고 없음".to_string());
    };
    if equity <= 0 {
        // A ratio over no positive equity is not "< 1".
        return (
            Verdict::NotMet,
            format!("자본총계 {equity} ≤ 0(완전자본잠식)"),
        );
    }
    let Some(debt) = f.interest_bearing_debt else {
        return (Verdict::Unknown, "차입금·사채 보고 없음".to_string());
    };
    let Some(cash) = f.cash else {
        return (Verdict::Unknown, "현금및현금성자산 보고 없음".to_string());
    };
    let investments = i128::from(f.short_term_investments.unwrap_or(0));
    let (equity, debt, cash) = (i128::from(equity), i128::from(debt), i128::from(cash));
    match f.lease_liabilities {
        Some(lease) => {
            let net = debt + i128::from(lease) - cash - investments;
            (
                Verdict::of(net < equity),
                format!(
                    "순차입금 {net}(차입금·사채 {debt} + 리스부채 {lease} − 현금 {cash} − 단기금융상품 {investments}) · 자본총계 {equity}"
                ),
            )
        }
        None => {
            let floor = debt - cash - investments;
            if floor >= equity {
                return (
                    Verdict::NotMet,
                    format!(
                        "리스부채 전 순차입금 {floor}(차입금·사채 {debt} − 현금 {cash} − 단기금융상품 {investments})만으로 자본총계 {equity} 이상"
                    ),
                );
            }
            if let Some(liabilities) = f.total_liabilities
                && i128::from(liabilities) - cash - investments < equity
            {
                return (
                    Verdict::Met,
                    format!(
                        "리스부채 입력 없음 — 부채총계 {liabilities} − 현금 {cash} − 단기금융상품 {investments}(순차입금의 상한) < 자본총계 {equity}"
                    ),
                );
            }
            (
                Verdict::Unknown,
                format!(
                    "리스부채 입력 없음(이 스냅샷 생산자가 싣지 않음) — 리스부채 전 순차입금 {floor} · 자본총계 {equity}"
                ),
            )
        }
    }
}

/// Quarterly EPS YoY ≥ 25 %, only over a positive year-ago base (the legacy
/// `_yoy` rule: a growth rate from a loss or a zero is not comparable).
fn eps_growth(f: &Financials) -> (Verdict, String) {
    let (Some(now), Some(then)) = (f.eps_quarter, f.eps_quarter_year_ago) else {
        return (
            Verdict::Unknown,
            "분기 EPS 또는 전년 같은 분기 EPS 보고 없음(사업보고서만 있으면 분기 EPS 없음)"
                .to_string(),
        );
    };
    let scale = now.scale().max(then.scale());
    let (Ok(now_n), Ok(then_n)) = (now.normalize_to(scale), then.normalize_to(scale)) else {
        return (Verdict::Unknown, "EPS 자릿수를 맞추지 못함".to_string());
    };
    let (now_raw, then_raw) = (i128::from(now_n.raw()), i128::from(then_n.raw()));
    if then_raw <= 0 {
        return (
            Verdict::NotMet,
            format!(
                "전년 같은 분기 EPS {} ≤ 0 — 성장률 비교 불가",
                decimal(then)
            ),
        );
    }
    // (now − then) / then ≥ 25/100  ⟺  100·(now − then) ≥ 25·then.
    (
        Verdict::of(100 * (now_raw - then_raw) >= EPS_YOY_MIN_PERCENT * then_raw),
        format!("{} vs 전년 {}", decimal(now), decimal(then)),
    )
}

/// ROE ≥ 17 %: owners' TTM net income over the mean of the owners' equity at
/// the period end and one year earlier (module doc).
fn roe(f: &Financials) -> (Verdict, String) {
    let Some(income) = f.net_income_owners_ttm else {
        return (
            Verdict::Unknown,
            "지배주주 순이익(최근 4분기) 입력 없음".to_string(),
        );
    };
    let Some(ending) = f.equity_owners else {
        return (Verdict::Unknown, "기말 지배주주지분 입력 없음".to_string());
    };
    let Some(prior) = f.equity_owners_year_ago else {
        return (
            Verdict::Unknown,
            "1년 전 지배주주지분 입력 없음 — 평균 자본을 만들 수 없음".to_string(),
        );
    };
    let sum = i128::from(ending) + i128::from(prior);
    if sum <= 0 {
        return (
            Verdict::NotMet,
            format!("평균 지배주주지분 ≤ 0(기말 {ending} · 1년 전 {prior})"),
        );
    }
    let income = i128::from(income);
    // income / (sum / 2) ≥ 17/100 ⟺ 200·income ≥ 17·sum.
    let met = 200 * income >= ROE_MIN_PERCENT * sum;
    // In tenths of a percent, toward zero — shown, never compared.
    let permille = 2000 * income / sum;
    (
        Verdict::of(met),
        format!(
            "{}{}.{}%(지배주주 순이익 {income} / 평균 지배주주지분 {})",
            if permille < 0 { "-" } else { "" },
            (permille / 10).abs(),
            (permille % 10).abs(),
            sum / 2
        ),
    )
}

/// An exact decimal in words (`raw` 12345 at scale 1 → `1234.5`).
fn decimal(value: Fixed) -> String {
    let raw = i128::from(value.raw());
    let scale = u32::from(value.scale());
    if scale == 0 {
        return raw.to_string();
    }
    let unit = 10_i128.pow(scale);
    format!(
        "{}{}.{:0width$}",
        if raw < 0 { "-" } else { "" },
        (raw / unit).abs(),
        (raw % unit).abs(),
        width = scale as usize
    )
}

// ── ② neglect ───────────────────────────────────────────────────────────────

/// "최근 6개월 증권사 리포트 0건 ∧ 같은 섹터 안 중앙 거래대금 하위 절반" [U]
/// (module doc — the 2026-10-21 lead decision replaced the holdings part).
fn neglect(coverage: &Input<Coverage>, turnover: &Input<Turnover>, day: DecisionDay) -> Reading {
    let decision = day.date;
    let start = months_before(decision, COVERAGE_WINDOW_MONTHS);
    let reports = match coverage {
        Input::Present(c) => {
            let seen = c
                .report_dates
                .iter()
                .filter(|day| start.is_some_and(|start| **day >= start) && **day < decision)
                .count();
            let census = c.census.map(|(_, through)| through);
            if seen > 0 {
                (
                    Verdict::NotMet,
                    format!("{} 이후 리포트 {seen}건", fmt_day(start)),
                    census,
                )
            } else if let Some((from, through)) = c
                .census
                .filter(|(from, through)| {
                    start.is_some_and(|start| *from <= start) && *through >= day.previous_session
                })
            {
                (
                    Verdict::Met,
                    format!("리포트 0건 — 투자의견 원장 {from} ~ {through} 전수 조회"),
                    census,
                )
            } else {
                (
                    Verdict::Unknown,
                    match c.census {
                        None => {
                            "본 리포트 0건이지만 투자의견 원장(센서스) 조회 구간이 이 스냅샷에 없음"
                                .to_string()
                        }
                        Some((from, through)) => format!(
                            "본 리포트 0건이지만 투자의견 원장이 {from} ~ {through} 만 조회 — 6개월 창 {} ~ {} 를 덮지 못함",
                            fmt_day(start),
                            day.previous_session
                        ),
                    },
                    census,
                )
            }
        }
        other => (Verdict::Unknown, other.why().to_string(), None),
    };
    let (traded, traded_why, traded_as_of, traded_source) = match turnover {
        Input::Present(t) => {
            let below = t.value < t.sector_median;
            (
                Verdict::of(below),
                format!(
                    "중앙 거래대금 {} {} {} 섹터 '{}' {}종목 중앙값 {} {}",
                    t.value,
                    t.currency,
                    if below { "<" } else { "≥" },
                    t.sector,
                    t.sector_size,
                    t.sector_median,
                    t.currency
                ),
                Some(t.trading_date),
                t.source.clone(),
            )
        }
        other => (
            Verdict::Unknown,
            other.why().to_string(),
            None,
            "core 스크린 행".to_string(),
        ),
    };
    Reading::new(reports.0.and(traded))
        .with(
            Part::new(
                "neglect.reports",
                "최근 6개월 리포트 0건",
                reports.0,
                reports.1,
            )
            .from(&["coverage"], "증권사 투자의견 원장")
            .as_of(reports.2),
        )
        .with(
            Part::new(
                "neglect.turnover",
                "같은 섹터 안 중앙 거래대금 하위 절반",
                traded,
                traded_why,
            )
            .from(&["turnover"], &traded_source)
            .as_of(traded_as_of),
        )
}

// ── ③ catalyst ──────────────────────────────────────────────────────────────

/// "최근 60일 안에 하나 이상: 자사주 직접취득 공시 · 내부자 순매수 · 외국인/기관
/// 순매수 streak ≥ 5일 · 실적 서프라이즈".
fn catalyst(inputs: &Catalyst, day: DecisionDay) -> Reading {
    let window = day.date.checked_sub_days(Days::new(CATALYST_WINDOW_DAYS));
    let buyback = buyback(&inputs.buybacks, day);
    let insider = insider(&inputs.insider, day, window);
    let flow = flow(&inputs.flows, day, window);
    let earnings = earnings(&inputs.earnings, day, window);
    let verdict = buyback.0.or(insider.0).or(flow.0).or(earnings.0);
    Reading::new(verdict)
        .with(
            Part::new("catalyst.buyback", "자사주 직접취득", buyback.0, buyback.1)
                .from(&["buybacks"], "자기주식 취득 결정 공시")
                .as_of(feed_through(&inputs.buybacks)),
        )
        .with(
            Part::new("catalyst.insider", "내부자 순매수", insider.0, insider.1)
                .from(&["insider"], "임원·주요주주 소유 보고")
                .as_of(feed_through(&inputs.insider)),
        )
        .with(
            Part::new(
                "catalyst.flow_streak",
                "외국인/기관 순매수 연속 ≥ 5일",
                flow.0,
                flow.1,
            )
            .from(&["flows"], "투자자별 순매수(수량·금액) · 20거래일 평균 거래대금")
            .as_of(feed_through(&inputs.flows)),
        )
        .with(
            Part::new(
                "catalyst.earnings_surprise",
                "실적 서프라이즈",
                earnings.0,
                earnings.1,
            )
            .from(&["earnings"], "실적 발표 · 발표 전 컨센서스")
            .as_of(feed_through(&inputs.earnings)),
        )
}

/// The last day a present feed covers.
fn feed_through<T>(input: &Input<Feed<T>>) -> Option<NaiveDate> {
    match input {
        Input::Present(feed) => Some(feed.complete_through),
        _ => None,
    }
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
        "{what}이 {} ~ {} 만 빠짐없이 가짐",
        feed.complete_from, feed.complete_through
    )
}

/// A direct-acquisition buyback is a catalyst while its acquisition runs
/// (module doc): the decision date is at or before the stated end, or — no
/// end stated — within [`BUYBACK_PERIOD_MONTHS`] of the disclosure.
fn buyback(input: &Input<Feed<Buyback>>, day: DecisionDay) -> (Verdict, String) {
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
        let (end, stated) = match record.acquisition_end {
            Some(end) => (Some(end), true),
            None => (
                record
                    .disclosed
                    .checked_add_months(Months::new(BUYBACK_PERIOD_MONTHS)),
                false,
            ),
        };
        let running = match end {
            Some(end) => Verdict::of(decision <= end),
            None => Verdict::Unknown,
        };
        verdict = verdict.or(purpose.and(running));
        why.push(format!(
            "{} 공시 · 목적 {} · 취득 기간 ~{}{} {}",
            record.disclosed,
            purpose_words(purpose, &record.purpose),
            fmt_day(end),
            if stated {
                ""
            } else {
                "(종료일 미기재 — 공시일 + 3개월)"
            },
            match running {
                Verdict::Met => "진행 중",
                Verdict::NotMet => "종료",
                Verdict::Unknown => "날짜 계산 불가",
            }
        ));
    }
    if why.is_empty() {
        why.push(format!(
            "직접취득 결정 공시 없음(공시 목록 {} ~ {})",
            feed.complete_from, feed.complete_through
        ));
    }
    if verdict == Verdict::NotMet && !covers(feed, period_start, day) {
        verdict = Verdict::Unknown;
        why.push(incomplete("공시 목록", feed));
    }
    (verdict, why.join("; "))
}

/// A purpose verdict in words, with the purpose as filed.
fn purpose_words(verdict: Verdict, text: &str) -> String {
    match verdict {
        Verdict::Met => format!("'{text}'"),
        Verdict::NotMet => format!("'{text}'(임직원 보상 목적 — 불인정)"),
        Verdict::Unknown => "미수집(취득 결정 세부를 받지 못함)".to_string(),
    }
}

/// An incentive purpose is no catalyst, whatever else it names (§3-2); any
/// other stated purpose is one; a blank purpose was not collected.
fn purpose(text: &str) -> Verdict {
    if text.trim().is_empty() {
        return Verdict::Unknown;
    }
    Verdict::of(!INCENTIVE_PURPOSE_KEYWORDS.iter().any(|k| text.contains(k)))
}

/// Insider net buying = open-market purchases − open-market sales > 0 in the
/// window (module doc). The reports carry only their dates (DART `elestock`
/// states a holding change, not its reason): a report in the window leaves the
/// part open with that named; no report over a complete window is no catalyst.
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
    let seen: Vec<&NaiveDate> = feed
        .records
        .iter()
        .filter(|day| window.is_some_and(|start| **day >= start) && **day < decision)
        .collect();
    if let (Some(first), Some(last)) = (seen.first(), seen.last()) {
        let dates = if first == last {
            first.to_string()
        } else {
            format!("{first} ~ {last}")
        };
        (
            Verdict::Unknown,
            format!(
                "창 안 임원·주요주주 소유보고 {}건({dates}) — 변동 사유별 수량(장내매수·장내매도) 미수집",
                seen.len()
            ),
        )
    } else if covers(feed, window, day) {
        (Verdict::NotMet, "창 안 내부자 보고 없음".to_string())
    } else {
        (Verdict::Unknown, incomplete("내부자 보고 목록", feed))
    }
}

/// Whether one side's session counts in a streak [U] (module doc): net buying
/// in shares and an amount of at least [`FLOW_MIN_PERCENT_OF_AVG_VALUE`] % of
/// the session's 20-session average traded value. A buying session without
/// the amount or the average is `Unknown`.
fn counts(qty: i64, value: Option<i64>, average: Option<i64>) -> Verdict {
    if qty <= 0 {
        return Verdict::NotMet;
    }
    match (value, average) {
        (Some(value), Some(average)) => Verdict::of(
            value > 0 && 100 * i128::from(value) >= FLOW_MIN_PERCENT_OF_AVG_VALUE * i128::from(average),
        ),
        _ => Verdict::Unknown,
    }
}

/// Either side's qualifying net buying ([`counts`]) on [`FLOW_STREAK_DAYS`]
/// consecutive sessions, the run counted whole and touching the window
/// (module doc). A session whose amount or average is not carried is read both
/// ways; the part is decided only where both readings agree.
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
        return (Verdict::Unknown, "창을 정할 수 없음".to_string());
    };
    let days: Vec<&FlowDay> = feed.records.iter().filter(|d| d.date < decision).collect();
    let foreign_day =
        |d: &FlowDay| counts(d.foreign, d.foreign_value, d.avg_traded_value_20d);
    let institution_day =
        |d: &FlowDay| counts(d.institution, d.institution_value, d.avg_traded_value_20d);
    // Sure = an unread session does not count; open = it does.
    let foreign = longest(&days, start, |d| foreign_day(d) == Verdict::Met);
    let institution = longest(&days, start, |d| institution_day(d) == Verdict::Met);
    let foreign_open = longest(&days, start, |d| foreign_day(d) != Verdict::NotMet);
    let institution_open = longest(&days, start, |d| institution_day(d) != Verdict::NotMet);
    let unread = days
        .iter()
        .filter(|d| {
            d.date >= start
                && (foreign_day(d) == Verdict::Unknown || institution_day(d) == Verdict::Unknown)
        })
        .count();
    let best = foreign.0.max(institution.0);
    let lines = format!(
        "순매수 금액 ≥ 20거래일 평균 거래대금 {FLOW_MIN_PERCENT_OF_AVG_VALUE}%인 날만 — 외국인 최장 {}거래일 · 기관 최장 {}거래일{}",
        foreign.0,
        institution.0,
        if unread > 0 {
            format!(
                " (금액·평균 미기재 순매수일 {unread}일 — 세면 외국인 {} · 기관 {})",
                foreign_open.0, institution_open.0
            )
        } else {
            String::new()
        }
    );
    if best >= FLOW_STREAK_DAYS {
        return (Verdict::Met, lines);
    }
    if foreign_open.0.max(institution_open.0) >= FLOW_STREAK_DAYS {
        return (
            Verdict::Unknown,
            format!("순매수 금액 또는 20거래일 평균 거래대금이 없는 날이 연속을 가름 — {lines}"),
        );
    }
    if !covers(feed, window, day) {
        return (
            Verdict::Unknown,
            format!("{} — {lines}", incomplete("수급 이력", feed)),
        );
    }
    if foreign_open.1 || institution_open.1 {
        return (
            Verdict::Unknown,
            format!(
                "수급 이력이 {}부터만 있어 그날 이어지던 연속의 시작일이 이력 밖에 있음 — {lines}",
                feed.complete_from
            ),
        );
    }
    (Verdict::NotMet, lines)
}

/// The longest run of `predicate` with at least one session in `[start, …)`,
/// counted whole (its sessions before `start` included). `cut` = such a run
/// shorter than [`FLOW_STREAK_DAYS`] begins at the first session of the
/// series, so its length is a floor.
fn longest(
    days: &[&FlowDay],
    start: NaiveDate,
    predicate: impl Fn(&FlowDay) -> bool,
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
            run += 1;
            if day.date >= start {
                best = best.max(run);
                cut |= run_starts_series && run < FLOW_STREAK_DAYS;
            }
        } else {
            run = 0;
        }
    }
    (best, cut)
}

/// A release in the window whose operating income beat the consensus stored
/// before it by at least [`SURPRISE_MIN_PERCENT`] of the consensus' size
/// (module doc).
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
        let this = match (release.operating_income, release.consensus_before) {
            (_, None) => {
                why.push(format!(
                    "{} 발표 — 발표 전에 저장한 영업이익 컨센서스 없음",
                    release.date
                ));
                Verdict::Unknown
            }
            (None, Some(_)) => {
                why.push(format!("{} 발표 — 발표 영업이익 미수집", release.date));
                Verdict::Unknown
            }
            (Some(actual), Some(consensus)) => {
                let (a, c) = (i128::from(actual), i128::from(consensus));
                // (a − c) / |c| ≥ 10/100 ⟺ 100·(a − c) ≥ 10·|c|, and a beat
                // (a > c) when the consensus is 0.
                let met = a > c && 100 * (a - c) >= SURPRISE_MIN_PERCENT * c.abs();
                why.push(format!(
                    "{} 발표 — 영업이익 {actual} vs 컨센서스 {consensus}",
                    release.date
                ));
                Verdict::of(met)
            }
        };
        verdict = verdict.or(this);
    }
    if why.is_empty() {
        why.push(format!(
            "창 안 실적 발표 없음(발표 목록 {} ~ {})",
            feed.complete_from, feed.complete_through
        ));
    }
    if verdict == Verdict::NotMet && !covers(feed, window, day) {
        verdict = Verdict::Unknown;
        why.push(incomplete("실적 발표 목록", feed));
    }
    (verdict, why.join("; "))
}

// ── dates ───────────────────────────────────────────────────────────────────

fn months_before(day: NaiveDate, months: u32) -> Option<NaiveDate> {
    day.checked_sub_months(Months::new(months))
}

fn fmt_day(day: Option<NaiveDate>) -> String {
    day.map_or_else(|| "?".to_string(), |d| d.to_string())
}
