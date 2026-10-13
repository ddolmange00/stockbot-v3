//! Review attribution kernel (`plan/UI.md` §18.1, rule [`ATTRIBUTION_RULE`];
//! verdicts [`VERDICT_RULE`]) — pure: no clock, no I/O, no SQL.
//!
//! The owner's question (2026-09-27): per market, per strategy package and per
//! scan detector / entry path, *which scan did badly and was the position
//! management bad* — answered from what the runner's ledger holds and the
//! completed daily bars the runner reads, never from a number this module
//! invents.
//!
//! # Inputs (the reader fills them from the runner's ledger)
//!
//! * [`TradeInput`] — one lot of the replayed `LotLedger`: its buy and sell
//!   fills (quantity, the fill price the lot event carries, the fee the
//!   allocator charged, the fill instant, the sell's management cause read from
//!   the runner's intent id `pm:<lot>:<cause>:<decision_at_ns>`), its realized
//!   P&L net of every fee (`LotLedger::reduce_lot`), and from its
//!   `position_state` the sleeve, the initial and last stop, the frozen 1R and
//!   the per-share risk.
//! * [`CandidateInput`] — one `candidate_record`: how far it went (scenario →
//!   trigger → a filled lot) and, when it closed, why.
//! * [`NoTradeInput`] — one `no_trade_record` with its forward outcome
//!   (`no_trade_forward_d1.v1`, gross of fees).
//! * completed `D1` bars per instrument, oldest first.
//!
//! # Exit classes ([`ExitClass`])
//!
//! A sell's class is its management cause, a protective stop split by what
//! the stop was when it fired: after a TP2 sell of the same lot it is the
//! runner's trail (`TRAIL_STOP`), after a TP1 sell the break-even stop TP1
//! armed (`BREAKEVEN_STOP`), otherwise a stop raised above the initial one
//! (`RAISED_STOP` — break-even arm or structure trail) or the initial stop
//! itself (`INITIAL_STOP`); before any take-profit, a stop raised above the
//! average entry is a profit exit (`PROFIT_STOP`, the `PROFIT` family — the
//! `SWING_PM_V4` ladder takes profit this way, STR-28). A stop sell whose stops are unknown is
//! `STOP_UNCLASSIFIED`; a sell whose cause cannot be read is `UNKNOWN`. The
//! lot's class is its last sell's. The `STRATEGY.md` §7-1 ⑤ adverse-filing
//! exit (`ADVERSE_DISCLOSURE`, a protective `AUTO` exit of the runner) is its
//! own class in the protective (`STOP`) family — not a price stop, so it stays
//! out of the "손절 후 반등" follow-up. The §7-1 조기청산 ① 선제손절
//! (`ANTICIPATORY_STOP`), ③ 종가확정 이탈 (`CLOSE_CONFIRM_BREAK`) and a starter
//! lot's invalidated scenario (`THESIS_INVALIDATED`, §5-2) are discretionary
//! structure exits: the `SIGNAL` family beside `REVERSE_SIGNAL`, measured.
//! The US book's planned target reached (`TARGET_REACHED`, §7-1 US 관리) is a
//! `PROFIT` exit followed as the take-profits are. The `STRATEGY.md` §4-1
//! EXIT_BY_AVG of a confirmed break of the invalidation line `X` is split by
//! its branch: under the average (`EXIT_BY_AVG_STOP_LOSS`) a loss stop of the
//! `STOP` family, followed as the initial stop is ("손절 후 반등"); at or above
//! it (`EXIT_BY_AVG_TAKE_PROFIT`) a `PROFIT` exit followed as the
//! take-profits are.
//!
//! # Path metrics (completed daily bars — `PATH_BASIS`)
//!
//! Over the bars from the entry session through the exit session, both whole:
//! MFE = highest high − average entry, MAE = lowest low − average entry, in R
//! (the lot's per-share risk; an `ACCUMULATE` lot has no R and is measured in
//! percent of the entry instead — `unit`). A bar's inside order is unknown, so
//! the entry and exit sessions count whole: an upper bound on both. Exit
//! capture = (average exit − average entry) / MFE, only when MFE > 0.
//!
//! After each sell, the next [`POST_EXIT_SESSIONS`] completed sessions:
//! each close, the highest high and the lowest low against the sell price (in
//! R, or percent), and whether a high reached the lot's average entry again.
//! Fewer sessions than the horizon is `complete: false` and stays out of every
//! roll-up.
//!
//! # Alternative exits (`ALT_EXIT_RULE`, owner 2026-10-06)
//!
//! For an R-bearing lot, four profit-taking rules the management does **not**
//! use (`STRATEGY.md` §7: no fixed take-profit — the 2026-10-06 measurement
//! found none better than the structural ladder) are replayed on the lot's
//! completed daily bars from the entry session through the exit session: the
//! first session a rule would have sold the whole lot at its close, that
//! close in R against the average entry, and the difference to the lot's
//! actual gross R. A rule that never fired before the exit is `fired: false`.
//! Rules: `CLIMAX_EMA20_3ATR` / `CLIMAX_EMA20_4ATR` (close > EMA20 + k ×
//! Wilder ATR14), `ONEIL_25PCT_15S` (within 15 sessions of the entry, close ≥
//! +25 %), `RUN_7OF8_15PCT` (7 of the last 8 closes up and close ≥ +15 %).
//! Gross of fees, daily closes only — a review figure for the owner's 매매
//! 회고, never a decision input.
//!
//! # Roll-ups and verdicts
//!
//! Every ratio is basis points floored toward negative infinity over exact
//! rationals; a median of an even sample is the floored mean of the middle
//! two; the mean is never published without the sample size and the median.
//! A verdict is a row of [`VERDICT_TABLE`]: below its sample gate it is
//! `INSUFFICIENT_SAMPLE` with `n/required`, never a conclusion. Nothing here
//! changes a strategy rule — the verdicts are displayed and recorded only
//! (`STRATEGY.md` §11 evidence-only).

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};

use chrono::NaiveDate;
use serde_json::{Value, json};
use stock_data::bar::Bar;
use stock_data::calendar::{local_datetime, market_tz};
use stock_domain::market::MarketId;
use stock_domain::numeric::Fixed;

/// Identity of the attribution rules (module doc).
pub const ATTRIBUTION_RULE: &str = "review_attribution.v1";
/// Identity of the verdict table ([`VERDICT_TABLE`]).
pub const VERDICT_RULE: &str = "review_verdict.v1";
/// Completed sessions followed after a sell.
pub const POST_EXIT_SESSIONS: usize = 10;
/// Identity of the alternative-exit replay (module doc).
pub const ALT_EXIT_RULE: &str = "review_alternative_exits.v1";
/// The replayed rules, in display order (module doc).
pub const ALT_EXIT_RULES: [&str; 4] = [
    "CLIMAX_EMA20_3ATR",
    "CLIMAX_EMA20_4ATR",
    "ONEIL_25PCT_15S",
    "RUN_7OF8_15PCT",
];
/// How the holding path is read.
pub const PATH_BASIS: &str = "D1_SESSION_RANGE";
/// Closed lots (strategy exits, R-bearing) before an R verdict is stated —
/// `STRATEGY.md` §11 `REVIEW` from 30 (`performance::REVIEW_MIN_CLOSED`).
pub const R_SAMPLE_MIN: u64 = 30;

const BP: i128 = 10_000;

// ── exact rationals ─────────────────────────────────────────────────────────

/// An exact rational `num / den`, `den > 0`, kept reduced.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct Q {
    num: i128,
    den: i128,
}

fn gcd(mut a: i128, mut b: i128) -> i128 {
    a = a.abs();
    b = b.abs();
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a.max(1)
}

impl Q {
    fn new(num: i128, den: i128) -> Option<Q> {
        if den == 0 {
            return None;
        }
        let (num, den) = if den < 0 { (-num, -den) } else { (num, den) };
        let g = gcd(num, den);
        Some(Q {
            num: num / g,
            den: den / g,
        })
    }

    /// A fixed-point amount, exactly.
    pub fn of(value: Fixed) -> Q {
        Q::new(
            i128::from(value.raw()),
            10_i128.pow(u32::from(value.scale())),
        )
        .unwrap_or(Q { num: 0, den: 1 })
    }

    const ZERO: Q = Q { num: 0, den: 1 };

    fn add(self, o: Q) -> Option<Q> {
        Q::new(
            self.num
                .checked_mul(o.den)?
                .checked_add(o.num.checked_mul(self.den)?)?,
            self.den.checked_mul(o.den)?,
        )
    }

    fn sub(self, o: Q) -> Option<Q> {
        self.add(Q {
            num: -o.num,
            den: o.den,
        })
    }

    fn mul(self, o: Q) -> Option<Q> {
        Q::new(self.num.checked_mul(o.num)?, self.den.checked_mul(o.den)?)
    }

    fn div(self, o: Q) -> Option<Q> {
        if o.num == 0 {
            return None;
        }
        Q::new(self.num.checked_mul(o.den)?, self.den.checked_mul(o.num)?)
    }

    fn signum(self) -> i128 {
        self.num.signum()
    }

    /// `self / of` in basis points, floored; `None` when `of` is not positive.
    fn bp(self, of: Q) -> Option<i64> {
        if of.num <= 0 {
            return None;
        }
        let q = self.div(of)?;
        i64::try_from(q.num.checked_mul(BP)?.div_euclid(q.den)).ok()
    }

    /// The value at `scale` decimals, floored.
    fn text(self, scale: u8) -> String {
        let p = 10_i128.pow(u32::from(scale.min(18)));
        let raw = self.num.saturating_mul(p).div_euclid(self.den);
        super::super::review::decimal128(raw, scale)
    }
}

impl PartialOrd for Q {
    fn partial_cmp(&self, other: &Q) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Q {
    fn cmp(&self, other: &Q) -> Ordering {
        let l = self.num.saturating_mul(other.den);
        let r = other.num.saturating_mul(self.den);
        l.cmp(&r)
    }
}

/// An exact amount at the widest scale it was given.
#[derive(Copy, Clone, Debug, Default)]
struct Amt {
    raw: i128,
    scale: u8,
}

impl Amt {
    fn of(value: Fixed) -> Amt {
        Amt {
            raw: i128::from(value.raw()),
            scale: value.scale(),
        }
    }

    fn at(self, scale: u8) -> i128 {
        self.raw * 10_i128.pow(u32::from(scale.saturating_sub(self.scale)))
    }

    fn add(self, o: Amt) -> Amt {
        let scale = self.scale.max(o.scale);
        Amt {
            raw: self.at(scale) + o.at(scale),
            scale,
        }
    }

    fn text(self) -> String {
        super::super::review::decimal128(self.raw, self.scale)
    }
}

// ── medians and falls ───────────────────────────────────────────────────────

fn median(values: &[i64]) -> Option<i64> {
    if values.is_empty() {
        return None;
    }
    let mut v = values.to_vec();
    v.sort_unstable();
    let n = v.len();
    Some(if n % 2 == 1 {
        v[n / 2]
    } else {
        i64::try_from((i128::from(v[n / 2 - 1]) + i128::from(v[n / 2])).div_euclid(2))
            .unwrap_or(i64::MAX)
    })
}

/// The `p`-th percentile by the nearest-rank rule (`ceil(p/100 · n)`-th value).
fn percentile(values: &[i64], p: usize) -> Option<i64> {
    if values.is_empty() {
        return None;
    }
    let mut v = values.to_vec();
    v.sort_unstable();
    let rank = (p * v.len()).div_ceil(100).max(1);
    v.get(rank - 1).copied()
}

fn mean(values: &[i64]) -> Option<i64> {
    if values.is_empty() {
        return None;
    }
    let sum: i128 = values.iter().map(|v| i128::from(*v)).sum();
    i64::try_from(sum.div_euclid(i128::try_from(values.len()).ok()?)).ok()
}

/// The largest peak-to-trough fall of the running sum of `steps` (starting at
/// zero), as a non-negative number; zero when it never fell.
fn max_fall(steps: &[i128]) -> i128 {
    let (mut sum, mut peak, mut worst) = (0_i128, 0_i128, 0_i128);
    for step in steps {
        sum += step;
        peak = peak.max(sum);
        worst = worst.max(peak - sum);
    }
    worst
}

// ── vocabulary ──────────────────────────────────────────────────────────────

/// What closed (part of) a lot — module doc, "Exit classes".
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ExitClass {
    InitialStop,
    RaisedStop,
    BreakevenStop,
    TrailStop,
    /// STR-28: a stop raised above the average entry, touched — the
    /// `SWING_PM_V4` way of taking profit (no take-profit rung).
    ProfitStop,
    StopUnclassified,
    ProtectionFallback,
    AdverseDisclosure,
    Giveback,
    ReverseSignal,
    AnticipatoryStop,
    CloseConfirmBreak,
    ThesisInvalidated,
    TakeProfit1,
    TakeProfit2,
    TargetReached,
    ExitByAvgStopLoss,
    ExitByAvgTakeProfit,
    TimeStop,
    HoldingLimit,
    Human,
    Unknown,
}

impl ExitClass {
    /// Every class, in the order the model lists them.
    pub const ALL: [ExitClass; 22] = [
        ExitClass::InitialStop,
        ExitClass::RaisedStop,
        ExitClass::BreakevenStop,
        ExitClass::TrailStop,
        ExitClass::ProfitStop,
        ExitClass::StopUnclassified,
        ExitClass::ProtectionFallback,
        ExitClass::AdverseDisclosure,
        ExitClass::Giveback,
        ExitClass::ReverseSignal,
        ExitClass::AnticipatoryStop,
        ExitClass::CloseConfirmBreak,
        ExitClass::ThesisInvalidated,
        ExitClass::TakeProfit1,
        ExitClass::TakeProfit2,
        ExitClass::TargetReached,
        ExitClass::ExitByAvgStopLoss,
        ExitClass::ExitByAvgTakeProfit,
        ExitClass::TimeStop,
        ExitClass::HoldingLimit,
        ExitClass::Human,
        ExitClass::Unknown,
    ];

    /// Stable contract string.
    pub const fn code(self) -> &'static str {
        match self {
            ExitClass::InitialStop => "INITIAL_STOP",
            ExitClass::RaisedStop => "RAISED_STOP",
            ExitClass::BreakevenStop => "BREAKEVEN_STOP",
            ExitClass::TrailStop => "TRAIL_STOP",
            ExitClass::ProfitStop => "PROFIT_STOP",
            ExitClass::StopUnclassified => "STOP_UNCLASSIFIED",
            ExitClass::ProtectionFallback => "PROTECTION_FALLBACK",
            ExitClass::AdverseDisclosure => "ADVERSE_DISCLOSURE",
            ExitClass::Giveback => "GIVEBACK",
            ExitClass::ReverseSignal => "REVERSE_SIGNAL",
            ExitClass::AnticipatoryStop => "ANTICIPATORY_STOP",
            ExitClass::CloseConfirmBreak => "CLOSE_CONFIRM_BREAK",
            ExitClass::ThesisInvalidated => "THESIS_INVALIDATED",
            ExitClass::TakeProfit1 => "TAKE_PROFIT_1",
            ExitClass::TakeProfit2 => "TAKE_PROFIT_2",
            ExitClass::TargetReached => "TARGET_REACHED",
            ExitClass::ExitByAvgStopLoss => "EXIT_BY_AVG_STOP_LOSS",
            ExitClass::ExitByAvgTakeProfit => "EXIT_BY_AVG_TAKE_PROFIT",
            ExitClass::TimeStop => "TIME_STOP",
            ExitClass::HoldingLimit => "HOLDING_LIMIT",
            ExitClass::Human => "HUMAN",
            ExitClass::Unknown => "UNKNOWN",
        }
    }

    /// The family a class belongs to (`STOP · PROFIT · SIGNAL · TIME · HUMAN · UNKNOWN`).
    pub const fn family(self) -> &'static str {
        match self {
            ExitClass::InitialStop
            | ExitClass::RaisedStop
            | ExitClass::BreakevenStop
            | ExitClass::TrailStop
            | ExitClass::StopUnclassified
            | ExitClass::ProtectionFallback
            | ExitClass::AdverseDisclosure
            | ExitClass::ExitByAvgStopLoss => "STOP",
            ExitClass::Giveback
            | ExitClass::ProfitStop
            | ExitClass::TakeProfit1
            | ExitClass::TakeProfit2
            | ExitClass::TargetReached
            | ExitClass::ExitByAvgTakeProfit => "PROFIT",
            ExitClass::ReverseSignal
            | ExitClass::AnticipatoryStop
            | ExitClass::CloseConfirmBreak
            | ExitClass::ThesisInvalidated => "SIGNAL",
            ExitClass::TimeStop | ExitClass::HoldingLimit => "TIME",
            ExitClass::Human => "HUMAN",
            ExitClass::Unknown => "UNKNOWN",
        }
    }

    /// A strategy exit: the lot counts toward the strategy's measurement
    /// (`STRATEGY.md` §11 `alpha_eligible` leaves manual and unknown exits out).
    pub const fn eligible(self) -> bool {
        !matches!(self, ExitClass::Human | ExitClass::Unknown)
    }

    /// The loss stops "손절 후 반등" follows.
    const fn after_stop(self) -> bool {
        matches!(
            self,
            ExitClass::InitialStop | ExitClass::ProtectionFallback | ExitClass::ExitByAvgStopLoss
        )
    }

    /// The profit exits "익절 후 추가 상승" follows.
    const fn after_take(self) -> bool {
        matches!(
            self,
            ExitClass::TakeProfit1
                | ExitClass::TakeProfit2
                | ExitClass::TargetReached
                | ExitClass::ExitByAvgTakeProfit
                | ExitClass::TrailStop
                | ExitClass::ProfitStop
                | ExitClass::Giveback
        )
    }

    /// The time exits "시간 손절 후 결과" follows.
    const fn after_time(self) -> bool {
        matches!(self, ExitClass::TimeStop | ExitClass::HoldingLimit)
    }
}

/// A sell's class from its management cause (`composition::manage::Cause`
/// codes), the causes of the lot's earlier sells, its stops and its average
/// entry. A stop that had been raised **above** the average entry and was then
/// touched is a profit exit (`PROFIT_STOP`): under `SWING_PM_V4` there is no
/// take-profit rung, so the raised stop is how profit is taken (`STRATEGY.md`
/// §7 "손절선이 평단 위에 있으면 ①이 곧 익절이다", PLAN STR-28).
pub fn classify(
    cause: Option<&str>,
    earlier: &[&str],
    initial_stop: Option<Fixed>,
    last_stop: Option<Fixed>,
    avg_entry: Option<Q>,
) -> ExitClass {
    match cause {
        Some("PROTECTIVE_STOP" | "RUNNER_TRAIL" | "BREAKEVEN_ARM" | "STRUCTURE_BREAKEVEN") => {
            if earlier.contains(&"TAKE_PROFIT_2") || cause == Some("RUNNER_TRAIL") {
                ExitClass::TrailStop
            } else if earlier.contains(&"TAKE_PROFIT_1") {
                ExitClass::BreakevenStop
            } else {
                match (initial_stop, last_stop) {
                    (_, Some(last)) if avg_entry.is_some_and(|avg| Q::of(last) > avg) => {
                        ExitClass::ProfitStop
                    }
                    (Some(first), Some(last)) if Q::of(last) > Q::of(first) => {
                        ExitClass::RaisedStop
                    }
                    (Some(_), Some(_)) => ExitClass::InitialStop,
                    _ => ExitClass::StopUnclassified,
                }
            }
        }
        Some("PROTECTION_DEADLINE") => ExitClass::ProtectionFallback,
        Some("ADVERSE_DISCLOSURE") => ExitClass::AdverseDisclosure,
        Some("GIVEBACK") => ExitClass::Giveback,
        Some("REVERSE_SIGNAL") => ExitClass::ReverseSignal,
        Some("ANTICIPATORY_STOP") => ExitClass::AnticipatoryStop,
        Some("CLOSE_CONFIRM_BREAK") => ExitClass::CloseConfirmBreak,
        Some("THESIS_INVALIDATED") => ExitClass::ThesisInvalidated,
        // STR-32 §2 PB-BRK 실패 돌파 (manage `Cause::FailedBreakout`): the thesis broke.
        Some("FAILED_BREAKOUT") => ExitClass::ThesisInvalidated,
        // §19 ① (manage `Cause::ZoneRejectTakeProfit`): a strong resistance rejected the price
        // over the average — the profit taken on the structure.
        Some("PM_TP_ZONE_REJECT") => ExitClass::ExitByAvgTakeProfit,
        Some("TAKE_PROFIT_1") => ExitClass::TakeProfit1,
        Some("TAKE_PROFIT_2") => ExitClass::TakeProfit2,
        Some("TARGET_REACHED") => ExitClass::TargetReached,
        Some("EXIT_BY_AVG_STOP_LOSS") => ExitClass::ExitByAvgStopLoss,
        Some("EXIT_BY_AVG_TAKE_PROFIT") => ExitClass::ExitByAvgTakeProfit,
        Some("TIME_STOP") => ExitClass::TimeStop,
        Some("HOLDING_LIMIT") => ExitClass::HoldingLimit,
        Some("HUMAN_PROTECT" | "HUMAN_REDUCE") => ExitClass::Human,
        _ => ExitClass::Unknown,
    }
}

// ── inputs ──────────────────────────────────────────────────────────────────

/// How a candidate or a lot entered: the detector that fired (S04 — recomputed
/// from the completed bars, the runner records none) or the discovery axis of a
/// package without a detector rule.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EntryPath {
    /// `DETECTOR` · `DISCOVERY_AXIS` · `SETUP` · `UNKNOWN`.
    pub kind: &'static str,
    /// The detector code (`MOMENTUM_52W`, `RECTANGLE`), the axis code, the
    /// setup pair (`A2_BOX_BREAKOUT_T2`, STR-31), or `UNKNOWN`.
    pub code: String,
    /// Where the code came from.
    pub basis: &'static str,
    /// Why there is no code.
    pub blank_reason: Option<String>,
}

impl EntryPath {
    /// A path that could not be resolved, and why.
    pub fn unknown(reason: impl Into<String>) -> EntryPath {
        EntryPath {
            kind: "UNKNOWN",
            code: "UNKNOWN".into(),
            basis: "NONE",
            blank_reason: Some(reason.into()),
        }
    }

    fn json(&self) -> Value {
        json!({"kind": self.kind, "code": self.code, "basis": self.basis, "blank_reason": self.blank_reason})
    }
}

/// One fill of a lot.
#[derive(Clone, Debug)]
pub struct Leg {
    pub fill_id: String,
    pub intent_id: String,
    pub qty: Fixed,
    /// The lot event's fill price; `None` when the event is missing.
    pub price: Option<Fixed>,
    pub fee: Fixed,
    /// The fill instant (execd), else the decision instant the intent names.
    pub at_ns: Option<i64>,
    /// The management cause of a sell (`None` for a buy or an unreadable id).
    pub cause: Option<String>,
}

/// One lot (module doc, "Inputs").
#[derive(Clone, Debug)]
pub struct TradeInput {
    pub position_id: String,
    pub market: MarketId,
    pub instrument_id: String,
    /// `{symbol, name, name_blank_reason}` for the row, as the reader resolved them.
    pub display: Value,
    pub strategy_id: String,
    pub package_version: String,
    pub candidate_id: Option<String>,
    pub path: EntryPath,
    pub sleeve: Option<String>,
    pub currency: String,
    pub closed: bool,
    pub buys: Vec<Leg>,
    pub sells: Vec<Leg>,
    /// Realized P&L net of every fee (`LotLedger`).
    pub realized: Fixed,
    pub fees: Fixed,
    /// The allocator's signed slippage, when every fill carried one.
    pub slippage: Option<Fixed>,
    pub initial_stop: Option<Fixed>,
    pub last_stop: Option<Fixed>,
    pub initial_risk_1r: Option<Fixed>,
    pub per_share_risk: Option<Fixed>,
    /// Sessions the runner observed the lot holding (`sessions_seen`).
    pub runner_sessions: Option<u32>,
    /// `true` when the fill instants are decision instants (execd unread).
    pub decision_times: bool,
    pub notes: Vec<String>,
}

/// One candidate (module doc, "Inputs").
#[derive(Clone, Debug)]
pub struct CandidateInput {
    pub candidate_id: String,
    pub market: MarketId,
    pub strategy_id: String,
    pub path: EntryPath,
    pub created_at_ns: i64,
    pub scenario_ready: bool,
    pub triggered: bool,
    pub filled: bool,
    /// The terminal reason when closed.
    pub closed_reason: Option<String>,
}

/// One refusal and its forward outcome (module doc, "Inputs").
#[derive(Clone, Debug)]
pub struct NoTradeInput {
    pub market: MarketId,
    pub strategy_id: String,
    pub path: EntryPath,
    pub decided_at_ns: i64,
    pub reasons: Vec<String>,
    /// `(r_multiple_bp, outcome kind)` when labelled.
    pub outcome: Option<(i64, String)>,
}

/// The reporting window per market: local dates, inclusive; `from = None` = all.
#[derive(Clone, Debug)]
pub struct Period {
    pub code: &'static str,
    /// By market code.
    pub from: BTreeMap<&'static str, Option<NaiveDate>>,
    /// By market code.
    pub to: BTreeMap<&'static str, NaiveDate>,
}

impl Period {
    fn holds(&self, market: MarketId, ns: Option<i64>) -> bool {
        let Some(ns) = ns else {
            return self.code == "ALL";
        };
        let date = local_date(market, ns);
        let from_ok = self
            .from
            .get(market.code())
            .copied()
            .flatten()
            .is_none_or(|from| date >= from);
        let to_ok = self.to.get(market.code()).is_none_or(|to| date <= *to);
        from_ok && to_ok
    }
}

/// Completed daily bars per `(market, instrument)`, oldest first.
pub type Bars = BTreeMap<(&'static str, String), Vec<Bar>>;

fn local_date(market: MarketId, ns: i64) -> NaiveDate {
    local_datetime(ns, market_tz(market)).date_naive()
}

// ── one trade ───────────────────────────────────────────────────────────────

/// What one sell did afterwards.
#[derive(Clone, Debug)]
struct Post {
    sessions: usize,
    complete: bool,
    path: Vec<i64>,
    max_high: Option<i64>,
    min_low: Option<i64>,
    close: Option<i64>,
    reclaimed: bool,
    reclaim_session: Option<usize>,
}

#[derive(Clone, Debug)]
struct ExitRow {
    class: ExitClass,
    cause: Option<String>,
    qty: Fixed,
    price: Option<Fixed>,
    at_ns: Option<i64>,
    post: Option<Post>,
    post_blank: Option<String>,
}

/// One alternative exit of one lot (module doc, "Alternative exits").
#[derive(Clone, Debug)]
struct AltExit {
    rule: &'static str,
    /// The session it would have sold at, when it fired before the exit.
    date: Option<NaiveDate>,
    /// That session's close.
    price: Option<Fixed>,
    /// That close against the average entry, in R bp.
    r_bp: Option<i64>,
    /// `r_bp` − the lot's actual gross R bp.
    vs_actual_bp: Option<i64>,
}

/// The four rules over `lane` (completed D1, oldest first) from the session
/// of `from` through `to`, against the average entry `avg` and the R `unit`.
/// `None` when the held sessions are not in the lane.
fn alternative_exits(
    lane: &[Bar],
    market: MarketId,
    (from, to): (NaiveDate, NaiveDate),
    avg: Q,
    unit: Q,
    actual_r: Option<i64>,
) -> Option<Vec<AltExit>> {
    let held: Vec<usize> = (0..lane.len())
        .filter(|&i| {
            let d = local_date(market, lane[i].ts_ns());
            d >= from && d <= to
        })
        .collect();
    let first = *held.first()?;
    let closes: Vec<stock_domain::numeric::Price> = lane.iter().map(Bar::close).collect();
    let ema = stock_data::indicators::ema_series(&closes, 20).ok()?;
    let atr = stock_data::indicators::wilder_atr_prefixes(lane, 14).ok()?;
    #[allow(clippy::cast_precision_loss)]
    let avg_f = avg.num as f64 / avg.den as f64;
    let close_f = |i: usize| stock_data::bar::to_f64(lane[i].close());
    let fires = |rule: &str, i: usize| -> bool {
        let c = close_f(i);
        let line = |k: f64| match (ema.get(i).copied().flatten(), atr.get(i).copied().flatten()) {
            (Some(e), Some(a)) => c > e + k * a.stat(),
            _ => false,
        };
        match rule {
            "CLIMAX_EMA20_3ATR" => line(3.0),
            "CLIMAX_EMA20_4ATR" => line(4.0),
            "ONEIL_25PCT_15S" => i - first < 15 && c >= avg_f * 1.25,
            "RUN_7OF8_15PCT" => {
                i >= 8
                    && c >= avg_f * 1.15
                    && (i - 7..=i).filter(|&j| close_f(j) > close_f(j - 1)).count() >= 7
            }
            _ => false,
        }
    };
    Some(
        ALT_EXIT_RULES
            .iter()
            .map(
                |&rule| match held.iter().copied().find(|&i| fires(rule, i)) {
                    Some(i) => {
                        let price = lane[i].close();
                        let r_bp = Q::of(price).sub(avg).and_then(|d| d.bp(unit));
                        AltExit {
                            rule,
                            date: Some(local_date(market, lane[i].ts_ns())),
                            price: Some(price),
                            r_bp,
                            vs_actual_bp: r_bp.zip(actual_r).map(|(alt, act)| alt - act),
                        }
                    }
                    None => AltExit {
                        rule,
                        date: None,
                        price: None,
                        r_bp: None,
                        vs_actual_bp: None,
                    },
                },
            )
            .collect(),
    )
}

/// One trade measured.
#[derive(Clone, Debug)]
struct Measured {
    market: MarketId,
    strategy_id: String,
    path: EntryPath,
    currency: String,
    closed_at: Option<i64>,
    class: ExitClass,
    realized: Fixed,
    fees: Fixed,
    slippage: Option<Fixed>,
    net_r: Option<i64>,
    unit_r: bool,
    mfe: Option<i64>,
    mae: Option<i64>,
    capture: Option<i64>,
    path_complete: bool,
    holding: Option<u32>,
    exits: Vec<ExitRow>,
    /// Alternative exits of an R-bearing lot whose held sessions are in the
    /// lane (module doc); empty otherwise.
    alternatives: Vec<AltExit>,
    row: Value,
}

fn weighted(legs: &[Leg]) -> Option<(Q, Q)> {
    let mut value = Q::ZERO;
    let mut qty = Q::ZERO;
    for leg in legs {
        let price = Q::of(leg.price?);
        let q = Q::of(leg.qty);
        value = value.add(price.mul(q)?)?;
        qty = qty.add(q)?;
    }
    if qty.signum() <= 0 {
        return None;
    }
    Some((value.div(qty)?, qty))
}

fn scale_of(trade: &TradeInput) -> u8 {
    trade
        .buys
        .iter()
        .chain(&trade.sells)
        .filter_map(|leg| leg.price.map(Fixed::scale))
        .max()
        .unwrap_or(0)
}

fn at_text(ns: Option<i64>) -> Value {
    super::super::at_value(ns)
}

fn measure(trade: &TradeInput, bars: &Bars) -> Measured {
    let market = trade.market;
    let scale = scale_of(trade);
    let entry = weighted(&trade.buys);
    let exit = weighted(&trade.sells);
    let avg_entry = entry.map(|(p, _)| p);
    let avg_exit = exit.map(|(p, _)| p);
    let opened_at = trade.buys.iter().filter_map(|l| l.at_ns).min();
    let closed_at = trade.sells.iter().filter_map(|l| l.at_ns).max();
    let mut notes = trade.notes.clone();

    // The R unit: the per-share risk the runner froze, else entry − initial stop.
    let r_unit = trade
        .per_share_risk
        .map(Q::of)
        .filter(|q| q.signum() > 0)
        .or_else(|| {
            let (avg, stop) = (avg_entry?, Q::of(trade.initial_stop?));
            avg.sub(stop).filter(|q| q.signum() > 0)
        })
        .filter(|_| trade.sleeve.as_deref() != Some("ACCUMULATE"));
    let unit_r = r_unit.is_some();
    // Path figures are in R, or in percent of the entry when the lot has no R.
    let unit_of = |base: Q| r_unit.unwrap_or(base);

    // Classes: each sell by its cause, in time order.
    let mut order: Vec<&Leg> = trade.sells.iter().collect();
    order.sort_by_key(|l| (l.at_ns, l.fill_id.clone()));
    let mut earlier: Vec<&str> = Vec::new();
    let mut classes: Vec<ExitClass> = Vec::new();
    for leg in &order {
        classes.push(classify(
            leg.cause.as_deref(),
            &earlier,
            trade.initial_stop,
            trade.last_stop,
            avg_entry,
        ));
        if let Some(cause) = leg.cause.as_deref() {
            earlier.push(cause);
        }
    }
    let class = classes.last().copied().unwrap_or(ExitClass::Unknown);

    // Holding path from the completed daily bars.
    let lane = bars.get(&(market.code(), trade.instrument_id.clone()));
    let entry_date = opened_at.map(|ns| local_date(market, ns));
    let exit_date = closed_at.map(|ns| local_date(market, ns));
    let mut path_status = "MISSING";
    let mut path_blank: Option<String> = None;
    let (mut mfe, mut mae, mut mfe_pct, mut mae_pct, mut capture) = (None, None, None, None, None);
    let mut sessions: Option<u32> = None;
    match (lane, entry_date, exit_date, avg_entry) {
        (None, ..) => path_blank = Some("이 종목의 완료 일봉을 읽지 못함".into()),
        (_, None, ..) | (_, _, None, _) => {
            path_blank = Some("진입·청산 시각이 없어 보유 구간을 정할 수 없음".into());
        }
        (_, _, _, None) => path_blank = Some("체결가가 없어 평균 진입가를 정할 수 없음".into()),
        (Some(lane), Some(from), Some(to), Some(avg)) => {
            let held: Vec<&Bar> = lane
                .iter()
                .filter(|b| {
                    let d = local_date(market, b.ts_ns());
                    d >= from && d <= to
                })
                .collect();
            let last_day = lane.last().map(|b| local_date(market, b.ts_ns()));
            if held.is_empty() {
                path_blank = Some(format!("{from}~{to} 완료 일봉 없음"));
            } else {
                let high = held.iter().map(|b| Q::of(b.high())).max();
                let low = held.iter().map(|b| Q::of(b.low())).min();
                if let (Some(high), Some(low)) = (high, low) {
                    mfe = high.sub(avg).and_then(|d| d.bp(unit_of(avg)));
                    mae = low.sub(avg).and_then(|d| d.bp(unit_of(avg)));
                    mfe_pct = high.sub(avg).and_then(|d| d.bp(avg));
                    mae_pct = low.sub(avg).and_then(|d| d.bp(avg));
                    if let Some(exit) = avg_exit
                        && high > avg
                    {
                        capture = exit
                            .sub(avg)
                            .and_then(|gain| gain.bp(high.sub(avg).unwrap_or(Q::ZERO)));
                    }
                }
                sessions = u32::try_from(held.len()).ok();
                let covers_exit = last_day.is_some_and(|d| d >= to);
                path_status = if covers_exit && trade.closed {
                    "COMPLETE"
                } else {
                    "PARTIAL"
                };
                if !covers_exit {
                    path_blank = Some(format!("청산일 {to} 완료 일봉 적재 전 — 그 전까지로 잰 값"));
                }
            }
        }
    }
    let holding = sessions.or(trade.runner_sessions);
    let holding_basis = if sessions.is_some() {
        "D1_BARS"
    } else if trade.runner_sessions.is_some() {
        "RUNNER_SESSIONS_SEEN"
    } else {
        "NONE"
    };

    // After each sell.
    let exits: Vec<ExitRow> = order
        .iter()
        .zip(&classes)
        .map(|(leg, class)| {
            let (post, post_blank) = match (lane, leg.at_ns, leg.price, avg_entry) {
                (Some(lane), Some(at), Some(price), Some(avg)) => {
                    let day = local_date(market, at);
                    let after: Vec<&Bar> = lane
                        .iter()
                        .filter(|b| local_date(market, b.ts_ns()) > day)
                        .take(POST_EXIT_SESSIONS)
                        .collect();
                    let p = Q::of(price);
                    let unit = unit_of(p);
                    let rel = |x: Q| x.sub(p).and_then(|d| d.bp(unit));
                    let path: Vec<i64> =
                        after.iter().filter_map(|b| rel(Q::of(b.close()))).collect();
                    let reclaim_session = after
                        .iter()
                        .position(|b| Q::of(b.high()) >= avg)
                        .map(|i| i + 1);
                    (
                        Some(Post {
                            sessions: after.len(),
                            complete: after.len() == POST_EXIT_SESSIONS,
                            max_high: after.iter().map(|b| Q::of(b.high())).max().and_then(rel),
                            min_low: after.iter().map(|b| Q::of(b.low())).min().and_then(rel),
                            close: path.last().copied(),
                            path,
                            reclaimed: reclaim_session.is_some(),
                            reclaim_session,
                        }),
                        None,
                    )
                }
                (None, ..) => (None, Some("완료 일봉 없음".to_string())),
                (_, None, ..) => (None, Some("청산 시각 없음".to_string())),
                _ => (None, Some("체결가 없음".to_string())),
            };
            ExitRow {
                class: *class,
                cause: leg.cause.clone(),
                qty: leg.qty,
                price: leg.price,
                at_ns: leg.at_ns,
                post,
                post_blank,
            }
        })
        .collect();

    // Net R against the frozen 1R (SWING only).
    let net_r = trade
        .initial_risk_1r
        .filter(|r| r.raw() > 0)
        .filter(|_| trade.sleeve.as_deref() == Some("SWING"))
        .and_then(|r| Q::of(trade.realized).bp(Q::of(r)));
    let gross_r = match (avg_exit, avg_entry, r_unit) {
        (Some(exit), Some(entry), Some(unit)) => exit.sub(entry).and_then(|d| d.bp(unit)),
        _ => None,
    };
    let alternatives = match (lane, entry_date, exit_date, avg_entry, r_unit) {
        (Some(lane), Some(from), Some(to), Some(avg), Some(unit)) if trade.closed => {
            alternative_exits(lane, market, (from, to), avg, unit, gross_r).unwrap_or_default()
        }
        _ => Vec::new(),
    };
    if trade.sleeve.is_none() {
        notes.push("러너 관리 상태 없음 — 슬리브·손절·1R 값이 없음".into());
    }
    if trade.decision_times {
        notes.push("execd 체결 시각을 읽지 못해 결정 시각으로 보유 구간을 잡음".into());
    }

    let exit_rows: Vec<Value> = exits
        .iter()
        .map(|e| {
            json!({
                "class": e.class.code(),
                "family": e.class.family(),
                "cause": e.cause,
                "qty": super::super::read::fixed(e.qty),
                "price": e.price.map(super::super::read::fixed),
                "at": at_text(e.at_ns),
                "post": e.post.as_ref().map(|p| json!({
                    "unit": if unit_r { "R" } else { "PCT" },
                    "sessions": p.sessions,
                    "horizon": POST_EXIT_SESSIONS,
                    "complete": p.complete,
                    "path_bp": p.path,
                    "max_high_bp": p.max_high,
                    "min_low_bp": p.min_low,
                    "close_bp": p.close,
                    "reclaimed_entry": p.reclaimed,
                    "reclaim_session": p.reclaim_session,
                })),
                "post_blank_reason": e.post_blank,
            })
        })
        .collect();
    let alternative_json = json!({
        "rule": ALT_EXIT_RULE,
        "basis": "D1_CLOSE_GROSS",
        "rows": alternatives.iter().map(|a| json!({
            "rule": a.rule,
            "fired": a.date.is_some(),
            "date": a.date.map(|d| d.to_string()),
            "price": a.price.map(super::super::read::fixed),
            "r_bp": a.r_bp,
            "vs_actual_bp": a.vs_actual_bp,
        })).collect::<Vec<_>>(),
        "blank_reason": alternatives.is_empty().then_some("청산 전이거나 R·일봉이 없어 대안 청산을 재지 않음"),
    });
    let mut row = json!({
        "position_id": trade.position_id,
        "market": market.code(),
        "instrument_id": trade.instrument_id,
        "strategy_id": trade.strategy_id,
        "package_version": trade.package_version,
        "path": trade.path.json(),
        "candidate_id": trade.candidate_id,
        "sleeve": trade.sleeve,
        "currency": trade.currency,
        "opened_at": at_text(opened_at),
        "closed_at": at_text(closed_at),
        "entry_date": entry_date.map(|d| d.to_string()),
        "exit_date": exit_date.map(|d| d.to_string()),
        "holding_sessions": holding,
        "holding_basis": holding_basis,
        "qty": entry.map(|(_, q)| q.text(8)).map(trim_zeros),
        "avg_entry": avg_entry.map(|q| q.text(scale)),
        "avg_exit": avg_exit.map(|q| q.text(scale)),
        "initial_stop": trade.initial_stop.map(super::super::read::fixed),
        "last_stop": trade.last_stop.map(super::super::read::fixed),
        "per_share_risk": r_unit.map(|q| q.text(scale)),
        "realized_pnl": super::super::read::fixed(trade.realized),
        "fees": super::super::read::fixed(trade.fees),
        "slippage": trade.slippage.map(super::super::read::fixed),
        "net_r_bp": net_r,
        "gross_r_bp": gross_r,
        "exit_class": class.code(),
        "exit_family": class.family(),
        "eligible": class.eligible(),
        "path_metrics": {
            "status": path_status,
            "basis": PATH_BASIS,
            "unit": if unit_r { "R" } else { "PCT" },
            "mfe_bp": if unit_r { mfe } else { mfe_pct },
            "mae_bp": if unit_r { mae } else { mae_pct },
            "mfe_pct_bp": mfe_pct,
            "mae_pct_bp": mae_pct,
            "capture_bp": capture,
            "blank_reason": path_blank,
        },
        "exits": exit_rows,
        "alternative_exits": alternative_json,
        "blank_reason": (!notes.is_empty()).then(|| notes.join("; ")),
    });
    if let (Value::Object(map), Value::Object(display)) = (&mut row, &trade.display) {
        for (k, v) in display {
            map.insert(k.clone(), v.clone());
        }
    }
    Measured {
        market,
        strategy_id: trade.strategy_id.clone(),
        path: trade.path.clone(),
        currency: trade.currency.clone(),
        closed_at,
        class,
        realized: trade.realized,
        fees: trade.fees,
        slippage: trade.slippage,
        net_r,
        unit_r,
        mfe: if unit_r { mfe } else { None },
        mae: if unit_r { mae } else { None },
        capture: if unit_r { capture } else { None },
        path_complete: path_status == "COMPLETE",
        holding,
        exits,
        alternatives,
        row,
    }
}

fn trim_zeros(text: String) -> String {
    if !text.contains('.') {
        return text;
    }
    text.trim_end_matches('0').trim_end_matches('.').to_string()
}

// ── groups ──────────────────────────────────────────────────────────────────

/// `(market or ALL, strategy, path code)`.
type Key = (Option<&'static str>, String, String);

#[derive(Default)]
struct Group<'a> {
    path: Option<EntryPath>,
    trades: Vec<&'a Measured>,
    candidates: Vec<&'a CandidateInput>,
    no_trades: Vec<&'a NoTradeInput>,
}

fn key_text(key: &Key) -> String {
    format!("{}|{}|{}", key.0.unwrap_or("ALL"), key.1, key.2)
}

fn funnel_json(candidates: &[&CandidateInput]) -> Value {
    let n = candidates.len();
    let ready = candidates.iter().filter(|c| c.scenario_ready).count();
    let triggered = candidates.iter().filter(|c| c.triggered).count();
    let filled = candidates.iter().filter(|c| c.filled).count();
    let rate = |part: usize, whole: usize| -> Value {
        (part * 10_000)
            .checked_div(whole)
            .map_or(Value::Null, |bp| json!(i64::try_from(bp).unwrap_or(0)))
    };
    let mut drops: BTreeMap<(usize, String), usize> = BTreeMap::new();
    for c in candidates {
        let stage = if !c.scenario_ready {
            0
        } else if !c.triggered {
            1
        } else if !c.filled {
            2
        } else {
            continue;
        };
        let reason = c.closed_reason.clone().unwrap_or_else(|| "OPEN".into());
        *drops.entry((stage, reason)).or_default() += 1;
    }
    const STAGES: [&str; 3] = ["SCENARIO", "TRIGGER", "FILL"];
    json!({
        "candidates": n,
        "scenario_ready": ready,
        "triggered": triggered,
        "filled": filled,
        "conversion": {
            "scenario_bp": rate(ready, n),
            "trigger_bp": rate(triggered, ready),
            "fill_bp": rate(filled, triggered),
        },
        "drops": drops.into_iter().map(|((stage, reason), count)| json!({"stage": STAGES[stage], "reason": reason, "count": count})).collect::<Vec<_>>(),
    })
}

/// No-trade reasons in `IMP-70` §15 order.
const NO_TRADE_REASONS: [&str; 9] = [
    "DATA_NOT_READY",
    "FAMILY_MISMATCH",
    "ENTRY_NOT_TRIGGERED",
    "SAFETY_DENY",
    "CAPITAL_DENY",
    "LIQUIDITY_DENY",
    "EXPIRED",
    "COMPETING_OPPORTUNITY",
    "THESIS_INVALIDATED",
];

struct Missed {
    labeled_filled: usize,
    missed_sum: i128,
    avoided_sum: i128,
}

fn no_trade_json(records: &[&NoTradeInput]) -> (Value, Missed) {
    let by_reason: Vec<Value> = NO_TRADE_REASONS
        .iter()
        .map(|reason| {
            json!({"reason": reason, "count": records.iter().filter(|r| r.reasons.iter().any(|x| x == reason)).count()})
        })
        .collect();
    let labeled: Vec<(i64, &str)> = records
        .iter()
        .filter_map(|r| r.outcome.as_ref().map(|(bp, kind)| (*bp, kind.as_str())))
        .collect();
    let not_filled = labeled.iter().filter(|(_, k)| *k == "NOT_FILLED").count();
    let filled: Vec<i64> = labeled
        .iter()
        .filter(|(_, k)| *k != "NOT_FILLED")
        .map(|(bp, _)| *bp)
        .collect();
    let missed: Vec<i64> = filled.iter().copied().filter(|v| *v > 0).collect();
    let avoided: Vec<i64> = filled.iter().copied().filter(|v| *v < 0).collect();
    let flat = filled.iter().filter(|v| **v == 0).count();
    let sum = |v: &[i64]| -> i128 { v.iter().map(|x| i128::from(*x)).sum() };
    let block = json!({
        "records": records.len(),
        "by_reason": by_reason,
        "labeled": labeled.len(),
        "pending": records.len() - labeled.len(),
        "not_filled": not_filled,
        "flat": flat,
        "missed": {"n": missed.len(), "r_sum_bp": i64::try_from(sum(&missed)).ok(), "median_bp": median(&missed)},
        "avoided": {"n": avoided.len(), "r_sum_bp": i64::try_from(sum(&avoided)).ok(), "median_bp": median(&avoided)},
        "basis": "GROSS_NO_FEES",
    });
    (
        block,
        Missed {
            labeled_filled: filled.len(),
            missed_sum: sum(&missed),
            avoided_sum: -sum(&avoided),
        },
    )
}

/// The numbers the verdict table reads.
#[derive(Default)]
struct Figures {
    r_n: u64,
    r_mean: Option<i64>,
    r_median: Option<i64>,
    capture_n: u64,
    capture_median: Option<i64>,
    stop_n: u64,
    stop_rate: Option<i64>,
    take_n: u64,
    take_median: Option<i64>,
    time_n: u64,
    time_median: Option<i64>,
    missed_n: u64,
    missed_sum: i128,
    avoided_sum: i128,
}

fn performance_json(trades: &[&Measured], figures: &mut Figures) -> Value {
    let eligible: Vec<&&Measured> = trades.iter().filter(|t| t.class.eligible()).collect();
    let (mut wins, mut losses, mut even) = (0_usize, 0_usize, 0_usize);
    for t in trades {
        match Q::of(t.realized).signum() {
            1 => wins += 1,
            -1 => losses += 1,
            _ => even += 1,
        }
    }
    let mut ordered: Vec<&&Measured> = eligible.clone();
    ordered.sort_by_key(|t| t.closed_at);
    let rs: Vec<i64> = ordered.iter().filter_map(|t| t.net_r).collect();
    let r_block = if rs.is_empty() {
        Value::Null
    } else {
        let wins_r: Vec<i64> = rs.iter().copied().filter(|v| *v > 0).collect();
        let losses_r: Vec<i64> = rs.iter().copied().filter(|v| *v < 0).collect();
        let gp: i128 = wins_r.iter().map(|v| i128::from(*v)).sum();
        let gl: i128 = -losses_r.iter().map(|v| i128::from(*v)).sum::<i128>();
        figures.r_n = rs.len() as u64;
        figures.r_mean = mean(&rs);
        figures.r_median = median(&rs);
        json!({
            "n": rs.len(),
            "mean_bp": mean(&rs),
            "median_bp": median(&rs),
            "avg_win_bp": mean(&wins_r),
            "avg_loss_bp": mean(&losses_r),
            "profit_factor_bp": if gl == 0 { Value::Null } else { json!(i64::try_from(gp * BP / gl).ok()) },
            "profit_factor_blank_reason": (gl == 0).then_some("손실 거래 없음 — PF 정의되지 않음"),
            "max_drawdown_bp": i64::try_from(max_fall(&rs.iter().map(|v| i128::from(*v)).collect::<Vec<_>>())).ok(),
        })
    };
    let r_blank = if !r_block.is_null() {
        None
    } else if trades.is_empty() {
        Some("청산된 거래 없음 — 표본 0 은 집계하지 않음")
    } else {
        Some("R 이 있는 전략 청산 없음 — R 은 1R 이 기록된 스윙 로트만(적립은 R 없음)")
    };
    // Money, per currency (markets are never summed across currencies).
    let mut by_currency: BTreeMap<&str, Vec<&&Measured>> = BTreeMap::new();
    for t in trades {
        by_currency.entry(t.currency.as_str()).or_default().push(t);
    }
    let money: Vec<Value> = by_currency
        .into_iter()
        .map(|(currency, mut list)| {
            list.sort_by_key(|t| t.closed_at);
            let net = list
                .iter()
                .fold(Amt::default(), |a, t| a.add(Amt::of(t.realized)));
            let fees = list
                .iter()
                .fold(Amt::default(), |a, t| a.add(Amt::of(t.fees)));
            let gp = list
                .iter()
                .filter(|t| t.realized.raw() > 0)
                .fold(Amt::default(), |a, t| a.add(Amt::of(t.realized)));
            let gl = list
                .iter()
                .filter(|t| t.realized.raw() < 0)
                .fold(Amt::default(), |a, t| a.add(Amt::of(t.realized)));
            let scale = list.iter().map(|t| t.realized.scale()).max().unwrap_or(0);
            let steps: Vec<i128> = list.iter().map(|t| Amt::of(t.realized).at(scale)).collect();
            let slippage_known = list.iter().all(|t| t.slippage.is_some());
            let slippage = slippage_known.then(|| {
                list.iter()
                    .filter_map(|t| t.slippage)
                    .fold(Amt::default(), |a, s| a.add(Amt::of(s)))
                    .text()
            });
            let gross = net.add(fees);
            let pf = (gl.raw != 0).then(|| {
                let s = gp.scale.max(gl.scale);
                i64::try_from(gp.at(s) * BP / -gl.at(s)).ok()
            });
            json!({
                "currency": currency,
                "trades": list.len(),
                "net": net.text(),
                "fees": fees.text(),
                "gross_before_fees": gross.text(),
                "gross_profit": gp.text(),
                "gross_loss": Amt { raw: -gl.raw, scale: gl.scale }.text(),
                "profit_factor_bp": pf.flatten(),
                "profit_factor_blank_reason": (gl.raw == 0).then_some("손실 거래 없음 — PF 정의되지 않음"),
                "max_drawdown": Amt { raw: max_fall(&steps), scale }.text(),
                "slippage": slippage,
                "basis": "NET_OF_FEES_AND_TAX",
            })
        })
        .collect();
    let holdings: Vec<i64> = trades
        .iter()
        .filter_map(|t| t.holding.map(i64::from))
        .collect();
    let rate = if trades.is_empty() {
        Value::Null
    } else {
        json!(i64::try_from(wins * 10_000 / trades.len()).unwrap_or(0))
    };
    json!({
        "closed": trades.len(),
        "eligible": eligible.len(),
        "excluded": {
            "HUMAN": trades.iter().filter(|t| t.class == ExitClass::Human).count(),
            "UNKNOWN": trades.iter().filter(|t| t.class == ExitClass::Unknown).count(),
        },
        "wins": wins,
        "losses": losses,
        "breakeven": even,
        "win_rate_bp": rate,
        "r": r_block,
        "r_blank_reason": r_blank,
        "money": money,
        "holding": {"n": holdings.len(), "median_sessions": median(&holdings), "max_sessions": holdings.iter().max()},
        "evidence_label": if (eligible.len() as u64) < R_SAMPLE_MIN { "HOLD" } else { "REVIEW" },
    })
}

fn management_json(trades: &[&Measured], figures: &mut Figures) -> Value {
    let exits: Vec<Value> = ExitClass::ALL
        .iter()
        .filter_map(|class| {
            let legs = trades
                .iter()
                .flat_map(|t| &t.exits)
                .filter(|e| e.class == *class)
                .count();
            let closed_by: Vec<&&Measured> = trades.iter().filter(|t| t.class == *class).collect();
            if legs == 0 && closed_by.is_empty() {
                return None;
            }
            let rs: Vec<i64> = closed_by.iter().filter_map(|t| t.net_r).collect();
            Some(json!({
                "class": class.code(),
                "family": class.family(),
                "exits": legs,
                "lots_closed": closed_by.len(),
                "net_r": {"n": rs.len(), "mean_bp": mean(&rs), "median_bp": median(&rs)},
            }))
        })
        .collect();
    let r_trades: Vec<&&Measured> = trades
        .iter()
        .filter(|t| t.unit_r && t.class.eligible())
        .collect();
    let mfes: Vec<i64> = r_trades.iter().filter_map(|t| t.mfe).collect();
    let maes: Vec<i64> = r_trades.iter().filter_map(|t| t.mae).collect();
    // Exit capture of the lots that had at least 1R of room (`LOW_EXIT_CAPTURE`).
    let captures: Vec<i64> = r_trades
        .iter()
        .filter(|t| t.path_complete && t.mfe.is_some_and(|m| m >= 10_000))
        .filter_map(|t| t.capture)
        .collect();
    let all_captures: Vec<i64> = r_trades.iter().filter_map(|t| t.capture).collect();
    figures.capture_n = captures.len() as u64;
    figures.capture_median = median(&captures);

    let posts = |pick: fn(ExitClass) -> bool| -> (Vec<&Post>, usize) {
        let mut done = Vec::new();
        let mut pending = 0;
        for t in r_trades.iter() {
            for e in t.exits.iter().filter(|e| pick(e.class)) {
                match &e.post {
                    Some(p) if p.complete => done.push(p),
                    Some(_) | None => pending += 1,
                }
            }
        }
        (done, pending)
    };
    let (stops, stop_pending) = posts(ExitClass::after_stop);
    let reclaimed = stops.iter().filter(|p| p.reclaimed).count();
    let stop_rate =
        (!stops.is_empty()).then(|| i64::try_from(reclaimed * 10_000 / stops.len()).unwrap_or(0));
    figures.stop_n = stops.len() as u64;
    figures.stop_rate = stop_rate;
    let (takes, take_pending) = posts(ExitClass::after_take);
    let further: Vec<i64> = takes.iter().filter_map(|p| p.max_high).collect();
    figures.take_n = further.len() as u64;
    figures.take_median = median(&further);
    let (times, time_pending) = posts(ExitClass::after_time);
    let closes: Vec<i64> = times.iter().filter_map(|p| p.close).collect();
    figures.time_n = closes.len() as u64;
    figures.time_median = median(&closes);
    let alternative_rollup: Vec<Value> = ALT_EXIT_RULES
        .iter()
        .map(|&rule| {
            let rows: Vec<&AltExit> = r_trades
                .iter()
                .filter(|t| t.path_complete)
                .filter_map(|t| t.alternatives.iter().find(|a| a.rule == rule))
                .collect();
            let diffs: Vec<i64> = rows.iter().filter_map(|a| a.vs_actual_bp).collect();
            json!({
                "rule": rule,
                "lots": rows.len(),
                "fired": rows.iter().filter(|a| a.date.is_some()).count(),
                "better": diffs.iter().filter(|d| **d > 0).count(),
                "worse": diffs.iter().filter(|d| **d < 0).count(),
                "median_vs_actual_bp": median(&diffs),
                "mean_vs_actual_bp": mean(&diffs),
            })
        })
        .collect::<Vec<_>>();
    json!({
        "unit": "R",
        "exits": exits,
        "mfe": {"n": mfes.len(), "median_bp": median(&mfes), "p25_bp": percentile(&mfes, 25), "p75_bp": percentile(&mfes, 75)},
        "mae": {"n": maes.len(), "median_bp": median(&maes), "p25_bp": percentile(&maes, 25), "p75_bp": percentile(&maes, 75)},
        "capture": {
            "n": all_captures.len(), "median_bp": median(&all_captures),
            "p25_bp": percentile(&all_captures, 25), "p75_bp": percentile(&all_captures, 75),
            "room_1r": {"n": captures.len(), "median_bp": median(&captures)},
        },
        "after_stop": {"complete": stops.len(), "pending": stop_pending, "reclaimed": reclaimed, "rate_bp": stop_rate},
        "after_take": {"complete": further.len(), "pending": take_pending, "median_further_bp": median(&further), "mean_further_bp": mean(&further)},
        "after_time": {
            "complete": closes.len(), "pending": time_pending, "median_close_bp": median(&closes),
            "up": closes.iter().filter(|v| **v > 0).count(), "down": closes.iter().filter(|v| **v < 0).count(),
        },
        "horizon_sessions": POST_EXIT_SESSIONS,
        "path_basis": PATH_BASIS,
        "alternative_exits": alternative_rollup,
    })
}

// ── verdicts ────────────────────────────────────────────────────────────────

/// One row of the verdict table (`plan/UI.md` §18.1 — thresholds `[prior]`).
pub struct VerdictRule {
    pub code: &'static str,
    pub severity: &'static str,
    /// The sample the gate counts.
    pub sample: &'static str,
    pub required: u64,
    /// The threshold, in basis points of what `metric` is.
    pub threshold_bp: i64,
    pub metric: &'static str,
    pub label: &'static str,
}

/// `review_verdict.v1`.
pub const VERDICT_TABLE: [VerdictRule; 9] = [
    VerdictRule {
        code: "NEGATIVE_EXPECTANCY",
        severity: "WARN",
        sample: "R_CLOSED",
        required: R_SAMPLE_MIN,
        threshold_bp: 0,
        metric: "MEAN_AND_MEDIAN_NET_R",
        label: "기대값 음수",
    },
    VerdictRule {
        code: "POSITIVE_EXPECTANCY",
        severity: "INFO",
        sample: "R_CLOSED",
        required: R_SAMPLE_MIN,
        threshold_bp: 0,
        metric: "MEAN_AND_MEDIAN_NET_R",
        label: "기대값 양수",
    },
    VerdictRule {
        code: "LOW_EXIT_CAPTURE",
        severity: "WARN",
        sample: "ROOM_1R",
        required: 20,
        threshold_bp: 4_000,
        metric: "MEDIAN_CAPTURE",
        label: "청산 효율 낮음",
    },
    VerdictRule {
        code: "STOP_TOO_TIGHT",
        severity: "WARN",
        sample: "AFTER_STOP",
        required: 15,
        threshold_bp: 5_000,
        metric: "RECLAIM_RATE",
        label: "손절이 촘촘함",
    },
    VerdictRule {
        code: "EARLY_TAKE_PROFIT",
        severity: "WARN",
        sample: "AFTER_TAKE",
        required: 15,
        threshold_bp: 10_000,
        metric: "MEDIAN_FURTHER_R",
        label: "익절이 이름",
    },
    VerdictRule {
        code: "TIME_STOP_PREMATURE",
        severity: "WARN",
        sample: "AFTER_TIME",
        required: 10,
        threshold_bp: 5_000,
        metric: "MEDIAN_CLOSE_R",
        label: "시간 손절 뒤 상승",
    },
    VerdictRule {
        code: "TIME_STOP_PROTECTIVE",
        severity: "INFO",
        sample: "AFTER_TIME",
        required: 10,
        threshold_bp: -5_000,
        metric: "MEDIAN_CLOSE_R",
        label: "시간 손절이 하락을 피함",
    },
    VerdictRule {
        code: "ENTRY_FILTER_COSTLY",
        severity: "WARN",
        sample: "NO_TRADE_FILLED",
        required: R_SAMPLE_MIN,
        threshold_bp: 0,
        metric: "MISSED_MINUS_AVOIDED_R",
        label: "놓친 기회가 피한 손실보다 큼",
    },
    VerdictRule {
        code: "ENTRY_FILTER_PROTECTIVE",
        severity: "INFO",
        sample: "NO_TRADE_FILLED",
        required: R_SAMPLE_MIN,
        threshold_bp: 0,
        metric: "MISSED_MINUS_AVOIDED_R",
        label: "미진입이 손실을 더 피함",
    },
];

fn r_text(bp: i64) -> String {
    let sign = if bp < 0 {
        "−"
    } else if bp > 0 {
        "+"
    } else {
        ""
    };
    let abs = bp.unsigned_abs();
    format!("{sign}{}.{:02}R", abs / 10_000, (abs % 10_000) / 100)
}

fn pct_text(bp: i64) -> String {
    format!("{}%", bp.div_euclid(100))
}

fn verdicts(f: &Figures) -> Vec<Value> {
    VERDICT_TABLE
        .iter()
        .map(|rule| {
            let n = match rule.sample {
                "R_CLOSED" => f.r_n,
                "ROOM_1R" => f.capture_n,
                "AFTER_STOP" => f.stop_n,
                "AFTER_TAKE" => f.take_n,
                "AFTER_TIME" => f.time_n,
                _ => f.missed_n,
            };
            let (fired, value, text) = match rule.code {
                "NEGATIVE_EXPECTANCY" | "POSITIVE_EXPECTANCY" => {
                    let (m, md) = (f.r_mean.unwrap_or(0), f.r_median.unwrap_or(0));
                    let fired = if rule.code == "NEGATIVE_EXPECTANCY" { m < 0 && md < 0 } else { m > 0 && md > 0 };
                    (fired, f.r_mean, format!("{} — 평균 {} · 중앙 {} (n={n}, 수수료·세금 차감)", rule.label, r_text(m), r_text(md)))
                }
                "LOW_EXIT_CAPTURE" => {
                    let c = f.capture_median.unwrap_or(0);
                    (c < rule.threshold_bp, f.capture_median, format!("{} — MFE 1R 이상 거래의 실현/MFE 중앙 {} (n={n})", rule.label, pct_text(c)))
                }
                "STOP_TOO_TIGHT" => {
                    let r = f.stop_rate.unwrap_or(0);
                    (r >= rule.threshold_bp, f.stop_rate, format!("{} — 최초 손절 뒤 {POST_EXIT_SESSIONS}세션 안 진입가 회복 {} (n={n})", rule.label, pct_text(r)))
                }
                "EARLY_TAKE_PROFIT" => {
                    let m = f.take_median.unwrap_or(0);
                    (m >= rule.threshold_bp, f.take_median, format!("{} — 익절 뒤 {POST_EXIT_SESSIONS}세션 최고가가 청산가보다 중앙 {} (n={n})", rule.label, r_text(m)))
                }
                "TIME_STOP_PREMATURE" | "TIME_STOP_PROTECTIVE" => {
                    let m = f.time_median.unwrap_or(0);
                    let fired = if rule.threshold_bp >= 0 { m >= rule.threshold_bp } else { m <= rule.threshold_bp };
                    (fired, f.time_median, format!("{} — 시간·보유 한도 청산 {POST_EXIT_SESSIONS}세션 뒤 종가가 청산가 대비 중앙 {} (n={n})", rule.label, r_text(m)))
                }
                _ => {
                    let net = f.missed_sum - f.avoided_sum;
                    let fired = if rule.code == "ENTRY_FILTER_COSTLY" { net > 0 } else { net < 0 };
                    let missed = i64::try_from(f.missed_sum).unwrap_or(i64::MAX);
                    let avoided = i64::try_from(f.avoided_sum).unwrap_or(i64::MAX);
                    (fired, i64::try_from(net).ok(), format!("{} — 미진입 사후 놓친 {} · 피한 {} (n={n}, 수수료 전)", rule.label, r_text(missed), r_text(-avoided)))
                }
            };
            let (status, text) = if n < rule.required {
                ("INSUFFICIENT_SAMPLE", format!("{} — 표본 부족 {n}/{}", rule.label, rule.required))
            } else if fired {
                ("FIRED", text)
            } else {
                ("NOT_FIRED", text)
            };
            json!({
                "code": rule.code,
                "rule": VERDICT_RULE,
                "severity": rule.severity,
                "status": status,
                "sample": rule.sample,
                "n": n,
                "required": rule.required,
                "metric": rule.metric,
                "value_bp": if n < rule.required { Value::Null } else { json!(value) },
                "threshold_bp": rule.threshold_bp,
                "text": text,
            })
        })
        .collect()
}

fn group_json(key: &Key, group: &Group<'_>) -> Value {
    let mut figures = Figures::default();
    let (no_trade, missed) = no_trade_json(&group.no_trades);
    figures.missed_n = missed.labeled_filled as u64;
    figures.missed_sum = missed.missed_sum;
    figures.avoided_sum = missed.avoided_sum;
    let performance = performance_json(&group.trades, &mut figures);
    let management = management_json(&group.trades, &mut figures);
    let verdicts = verdicts(&figures);
    let fired = verdicts.iter().filter(|v| v["status"] == "FIRED").count();
    json!({
        "key": key_text(key),
        "market": key.0,
        "strategy_id": key.1,
        "path": group.path.as_ref().map_or_else(|| EntryPath::unknown("경로 없음").json(), EntryPath::json),
        "funnel": funnel_json(&group.candidates),
        "no_trade": no_trade,
        "performance": performance,
        "management": management,
        "verdicts": verdicts,
        "fired": fired,
        "sample": {"eligible": figures.r_n, "required": R_SAMPLE_MIN},
    })
}

/// What [`build`] returns: the model's computed parts.
pub struct Built {
    pub groups: Vec<Value>,
    pub combined: Option<Vec<Value>>,
    pub totals: Vec<Value>,
    pub trades: Vec<Value>,
    pub trades_total: usize,
}

/// Trades a model lists, newest close first.
pub const TRADE_CAP: usize = 300;

/// The roll-ups of one request (module doc). `markets` are the markets in
/// scope; `combined` adds the across-market groups (R and counts — money stays
/// per currency).
pub fn build(
    markets: &[MarketId],
    combined: bool,
    period: &Period,
    trades: &[TradeInput],
    candidates: &[CandidateInput],
    no_trades: &[NoTradeInput],
    bars: &Bars,
) -> Built {
    let measured: Vec<Measured> = trades
        .iter()
        .filter(|t| t.closed && markets.contains(&t.market))
        .map(|t| measure(t, bars))
        .filter(|m| period.holds(m.market, m.closed_at))
        .collect();
    let cands: Vec<&CandidateInput> = candidates
        .iter()
        .filter(|c| markets.contains(&c.market) && period.holds(c.market, Some(c.created_at_ns)))
        .collect();
    let refusals: Vec<&NoTradeInput> = no_trades
        .iter()
        .filter(|r| markets.contains(&r.market) && period.holds(r.market, Some(r.decided_at_ns)))
        .collect();

    let mut groups: BTreeMap<Key, Group<'_>> = BTreeMap::new();
    let mut totals: BTreeMap<Key, Group<'_>> = BTreeMap::new();
    let mut across: BTreeMap<Key, Group<'_>> = BTreeMap::new();
    for m in &measured {
        for (map, key) in keys(m.market, &m.strategy_id, &m.path, combined) {
            let g = pick(&mut groups, &mut totals, &mut across, map, key, &m.path);
            g.trades.push(m);
        }
    }
    for c in &cands {
        for (map, key) in keys(c.market, &c.strategy_id, &c.path, combined) {
            let g = pick(&mut groups, &mut totals, &mut across, map, key, &c.path);
            g.candidates.push(c);
        }
    }
    for r in &refusals {
        for (map, key) in keys(r.market, &r.strategy_id, &r.path, combined) {
            let g = pick(&mut groups, &mut totals, &mut across, map, key, &r.path);
            g.no_trades.push(r);
        }
    }
    // A market with nothing still gets its total row (zero is a fact).
    for market in markets {
        totals
            .entry((Some(market.code()), String::new(), String::new()))
            .or_default();
    }
    if combined {
        totals
            .entry((None, String::new(), String::new()))
            .or_default();
    }
    let mut rows: Vec<&Measured> = measured.iter().collect();
    rows.sort_by_key(|m| std::cmp::Reverse(m.closed_at));
    let trades_total = rows.len();
    Built {
        groups: groups.iter().map(|(k, g)| group_json(k, g)).collect(),
        combined: combined.then(|| across.iter().map(|(k, g)| group_json(k, g)).collect()),
        totals: totals.iter().map(|(k, g)| group_json(k, g)).collect(),
        trades: rows
            .into_iter()
            .take(TRADE_CAP)
            .map(|m| m.row.clone())
            .collect(),
        trades_total,
    }
}

/// Which map a key lands in: 0 = market × strategy × path, 1 = a total, 2 = across markets.
fn keys(market: MarketId, strategy: &str, path: &EntryPath, combined: bool) -> Vec<(u8, Key)> {
    let mut out = vec![
        (
            0,
            (Some(market.code()), strategy.to_string(), path.code.clone()),
        ),
        (1, (Some(market.code()), String::new(), String::new())),
    ];
    if combined {
        out.push((2, (None, strategy.to_string(), path.code.clone())));
        out.push((1, (None, String::new(), String::new())));
    }
    out
}

fn pick<'m, 'a>(
    groups: &'m mut BTreeMap<Key, Group<'a>>,
    totals: &'m mut BTreeMap<Key, Group<'a>>,
    across: &'m mut BTreeMap<Key, Group<'a>>,
    map: u8,
    key: Key,
    path: &EntryPath,
) -> &'m mut Group<'a> {
    let target = match map {
        0 => groups,
        1 => totals,
        _ => across,
    };
    let g = target.entry(key).or_default();
    if map != 1 && g.path.is_none() {
        g.path = Some(path.clone());
    }
    g
}

/// Every instrument whose bars the model reads: closed lots, and candidates
/// whose path is recomputed from bars.
pub fn instruments_of(trades: &[TradeInput]) -> BTreeSet<(&'static str, String)> {
    trades
        .iter()
        .filter(|t| t.closed)
        .map(|t| (t.market.code(), t.instrument_id.clone()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f(raw: i64, scale: u8) -> Fixed {
        Fixed::new(raw, scale).unwrap()
    }

    #[test]
    fn rationals_floor_toward_the_larger_loss() {
        assert_eq!(Q::of(f(-1, 0)).bp(Q::of(f(3, 0))), Some(-3_334));
        assert_eq!(Q::of(f(1, 0)).bp(Q::of(f(3, 0))), Some(3_333));
        assert_eq!(Q::of(f(1, 0)).bp(Q::ZERO), None);
        assert_eq!(Q::of(f(15_000, 2)).text(1), "150.0");
    }

    #[test]
    fn a_stop_is_classified_by_what_the_stop_was() {
        let (first, raised) = (Some(f(950, 0)), Some(f(1_000, 0)));
        assert_eq!(
            classify(Some("PROTECTIVE_STOP"), &[], first, first, None),
            ExitClass::InitialStop
        );
        assert_eq!(
            classify(Some("PROTECTIVE_STOP"), &[], first, raised, None),
            ExitClass::RaisedStop
        );
        assert_eq!(
            classify(
                Some("PROTECTIVE_STOP"),
                &["TAKE_PROFIT_1"],
                first,
                raised,
                None
            ),
            ExitClass::BreakevenStop
        );
        assert_eq!(
            classify(
                Some("PROTECTIVE_STOP"),
                &["TAKE_PROFIT_1", "TAKE_PROFIT_2"],
                first,
                raised,
                None
            ),
            ExitClass::TrailStop
        );
        // STR-28: a stop raised above the average entry and touched is a profit
        // exit; at or under the average it stays a raised stop.
        let above_avg = classify(
            Some("PROTECTIVE_STOP"),
            &[],
            first,
            raised,
            Some(Q::of(f(990, 0))),
        );
        assert_eq!(above_avg, ExitClass::ProfitStop);
        assert_eq!(above_avg.code(), "PROFIT_STOP");
        assert!(above_avg.eligible() && above_avg.after_take() && !above_avg.after_stop());
        assert_eq!(above_avg.family(), "PROFIT");
        assert_eq!(
            classify(
                Some("PROTECTIVE_STOP"),
                &[],
                first,
                raised,
                Some(Q::of(f(1_000, 0)))
            ),
            ExitClass::RaisedStop
        );
        assert_eq!(
            classify(Some("PROTECTIVE_STOP"), &[], None, None, None),
            ExitClass::StopUnclassified
        );
        assert_eq!(
            classify(Some("HUMAN_PROTECT"), &[], first, first, None),
            ExitClass::Human
        );
        // §7-1 ⑤: the adverse-filing exit is a protective strategy exit, not a price stop.
        let adverse = classify(
            Some("ADVERSE_DISCLOSURE"),
            &["TAKE_PROFIT_1"],
            first,
            raised,
            None,
        );
        assert_eq!(adverse, ExitClass::AdverseDisclosure);
        assert_eq!(adverse.code(), "ADVERSE_DISCLOSURE");
        assert_eq!(adverse.family(), "STOP");
        assert!(adverse.eligible());
        assert!(!adverse.after_stop());
        // §7-1 조기청산 ① · ③ and a starter's invalidated scenario: strategy
        // exits on a structure signal, measured (`STRATEGY.md` §11 excludes
        // none of them), followed by no price-stop path.
        for (cause, class) in [
            ("ANTICIPATORY_STOP", ExitClass::AnticipatoryStop),
            ("CLOSE_CONFIRM_BREAK", ExitClass::CloseConfirmBreak),
            ("THESIS_INVALIDATED", ExitClass::ThesisInvalidated),
        ] {
            let got = classify(Some(cause), &[], first, raised, None);
            assert_eq!(got, class);
            assert_eq!(got.code(), cause);
            assert_eq!(got.family(), "SIGNAL");
            assert!(got.eligible());
            assert!(!got.after_stop() && !got.after_take() && !got.after_time());
        }
        // §7-1 US 관리: the planned target reached is a profit exit, followed
        // as the take-profits are.
        let target = classify(Some("TARGET_REACHED"), &[], first, raised, None);
        assert_eq!(target, ExitClass::TargetReached);
        assert_eq!(target.family(), "PROFIT");
        assert!(target.eligible() && target.after_take());
        // §4-1 EXIT_BY_AVG: a loss stop under the average, a profit exit at or
        // above it — both measured.
        let below = classify(Some("EXIT_BY_AVG_STOP_LOSS"), &[], first, raised, None);
        assert_eq!(below, ExitClass::ExitByAvgStopLoss);
        assert_eq!(
            (below.code(), below.family()),
            ("EXIT_BY_AVG_STOP_LOSS", "STOP")
        );
        assert!(below.eligible() && below.after_stop() && !below.after_take());
        let above = classify(Some("EXIT_BY_AVG_TAKE_PROFIT"), &[], first, raised, None);
        assert_eq!(above, ExitClass::ExitByAvgTakeProfit);
        assert_eq!(
            (above.code(), above.family()),
            ("EXIT_BY_AVG_TAKE_PROFIT", "PROFIT")
        );
        assert!(above.eligible() && above.after_take() && !above.after_stop());
        assert_eq!(classify(None, &[], first, first, None), ExitClass::Unknown);
        assert_eq!(
            classify(Some("NEW_RUNG"), &[], first, first, None),
            ExitClass::Unknown
        );
    }

    #[test]
    fn medians_percentiles_and_falls() {
        assert_eq!(median(&[3, 1, 2]), Some(2));
        assert_eq!(median(&[-3, 2]), Some(-1));
        assert_eq!(median(&[]), None);
        assert_eq!(percentile(&[10, 20, 30, 40], 25), Some(10));
        assert_eq!(percentile(&[10, 20, 30, 40], 75), Some(30));
        assert_eq!(max_fall(&[5, -3, -4, 10, -2]), 7);
        assert_eq!(max_fall(&[1, 2]), 0);
    }
}
