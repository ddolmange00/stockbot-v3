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

use crate::surface_http::blank;
// No-trade reasons in `IMP-70` §15 order — the surface's one list (`NoTradeReason::ALL`).
use crate::surface_http::runtime::NO_TRADE_REASONS;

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
    /// FLOW-1018 §1-7 '프로필' (T1, exit `x11` · `x11r`): a strong band's rejection confirmed at a
    /// profit — the whole lot sold.
    BandRejectTakeProfit,
    /// Exit `x12`: a swing lot's first unclear verdict at a strong band — half sold.
    BandUnclearHalf,
    /// Exit `x13`: a day lot's surge — a third sold once its break-even stood.
    DaySurgePart,
    /// A day lot's TP1 line already at or over the price — the whole lot sold as the touch's
    /// take-profit instead of a stop raised over it (`PM_TP1_LINE_SELL`).
    Tp1LineSell,
    TimeStop,
    HoldingLimit,
    Human,
    Unknown,
}

impl ExitClass {
    /// Every class, in the order the model lists them.
    pub const ALL: [ExitClass; 26] = [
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
        ExitClass::BandRejectTakeProfit,
        ExitClass::BandUnclearHalf,
        ExitClass::DaySurgePart,
        ExitClass::Tp1LineSell,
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
            ExitClass::BandRejectTakeProfit => "BAND_REJECT_TAKE_PROFIT",
            ExitClass::BandUnclearHalf => "BAND_UNCLEAR_HALF",
            ExitClass::DaySurgePart => "DAY_SURGE_PART",
            ExitClass::Tp1LineSell => "TP1_LINE_SELL",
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
            | ExitClass::ExitByAvgTakeProfit
            | ExitClass::BandRejectTakeProfit
            | ExitClass::BandUnclearHalf
            | ExitClass::DaySurgePart
            | ExitClass::Tp1LineSell => "PROFIT",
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
                | ExitClass::BandRejectTakeProfit
                | ExitClass::BandUnclearHalf
                | ExitClass::DaySurgePart
                | ExitClass::Tp1LineSell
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
        // 정민님 결정 ⑦: an after-hours breach is the same stop, judged on the
        // extended session's low.
        Some(
            "PROTECTIVE_STOP"
            | "RUNNER_TRAIL"
            | "BREAKEVEN_ARM"
            | "STRUCTURE_BREAKEVEN"
            | "AFTER_H_BREACH",
        ) => {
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
        // FLOW-1018 §1-7 '프로필' (T1, `composition::manage::Cause`): the strong-band take-profits
        // and the day TP1 line's sale — profit exits of the system, measured.
        Some("EXIT_BAND_REJECT_TAKE_PROFIT") => ExitClass::BandRejectTakeProfit,
        Some("EXIT_BAND_UNCLEAR_HALF") => ExitClass::BandUnclearHalf,
        Some("EXIT_DAY_SURGE_PART") => ExitClass::DaySurgePart,
        Some("PM_TP1_LINE_SELL") => ExitClass::Tp1LineSell,
        // FLOW-1018 §1-7: the guarded half's stop (TP1 − 0.3·ATR, over the average once TP1 is
        // touched) — the profit kept on that half; an earlier binary's TP2 touch order a TP2.
        Some("TP1_GUARD_STOP") => ExitClass::ProfitStop,
        Some("PM_TP2_TAKE_PROFIT") => ExitClass::TakeProfit2,
        Some("TAKE_PROFIT_1") => ExitClass::TakeProfit1,
        Some("TAKE_PROFIT_2") => ExitClass::TakeProfit2,
        Some("TARGET_REACHED") => ExitClass::TargetReached,
        Some("EXIT_BY_AVG_STOP_LOSS") => ExitClass::ExitByAvgStopLoss,
        Some("EXIT_BY_AVG_TAKE_PROFIT") => ExitClass::ExitByAvgTakeProfit,
        Some("TIME_STOP") => ExitClass::TimeStop,
        Some("HOLDING_LIMIT") => ExitClass::HoldingLimit,
        // Owner ticket design 2026-10-19: a person's higher stop line sold its shares (exit x3h).
        Some("HUMAN_PROTECT" | "HUMAN_REDUCE" | "EXIT_HUMAN_STOP_LINE") => ExitClass::Human,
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
    /// The sell's intent id — named when its cause cannot be read from it (SB-52).
    intent_id: String,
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
    /// The held sessions, and those the rule could be read on (its indicators or look-back
    /// there) — SB-52.
    held: usize,
    readable: usize,
    /// Why the rule could be read on no held session, when so.
    unread: Option<Value>,
}

/// What a replayed rule asks of a session (module doc, "Alternative exits").
fn rule_condition(rule: &str) -> &'static str {
    match rule {
        "CLIMAX_EMA20_3ATR" => "종가 > EMA20 + 3×ATR14",
        "CLIMAX_EMA20_4ATR" => "종가 > EMA20 + 4×ATR14",
        "ONEIL_25PCT_15S" => "진입 15세션 안 종가 ≥ 평균 진입가 +25%",
        "RUN_7OF8_15PCT" => "최근 8종가 중 7번 상승·종가 ≥ 평균 진입가 +15%",
        _ => "정의되지 않은 규칙",
    }
}

/// Why `rule` could be read on none of a lot's `held` sessions: the lane through the last
/// held session holds `through` bars — fewer than the look-back the rule needs
/// (`RUN_7OF8_15PCT` compares nine closes, EMA20 starts at the 20th bar) — or the
/// indicators stopped early (`ema_series` ends at a mixed scale or a non-positive average).
fn unread_rule(rule: &str, through: usize, held: usize) -> Value {
    let short = |need: usize, what: &str| {
        blank::unjudgeable(
            format!(
                "{rule} 판정 불가 — 보유 구간 마지막 세션까지 완료 일봉 {through}개, {what} {need}개 필요"
            ),
            "D1 완료 일봉",
            "길이 부족",
        )
    };
    match rule {
        "RUN_7OF8_15PCT" => short(9, "최근 8종가 연속 비교에"),
        "CLIMAX_EMA20_3ATR" | "CLIMAX_EMA20_4ATR" if through < 20 => {
            short(20, "EMA20(ATR14 는 15개)에")
        }
        "CLIMAX_EMA20_3ATR" | "CLIMAX_EMA20_4ATR" => blank::unjudgeable(
            format!(
                "{rule} 판정 불가 — 보유 {held}세션 모두 EMA20·ATR14 값이 없음(지표가 가격 단위 혼재·비정상 값에서 멈춤)"
            ),
            "D1 완료 일봉 EMA20·ATR14",
            "계산 불가",
        ),
        _ => blank::unjudgeable(
            format!("{rule} 판정 불가 — 보유 {held}세션 중 규칙을 읽을 세션 없음"),
            "D1 완료 일봉",
            "판정 세션 없음",
        ),
    }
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
    // Whether a rule has its inputs at session `i` (the indicators, the look-back).
    let readable = |rule: &str, i: usize| -> bool {
        match rule {
            "CLIMAX_EMA20_3ATR" | "CLIMAX_EMA20_4ATR" => {
                ema.get(i).copied().flatten().is_some() && atr.get(i).copied().flatten().is_some()
            }
            "ONEIL_25PCT_15S" => i - first < 15,
            "RUN_7OF8_15PCT" => i >= 8,
            _ => false,
        }
    };
    let through = held.last().map_or(0, |last| last + 1);
    Some(
        ALT_EXIT_RULES
            .iter()
            .map(|&rule| {
                let read = held.iter().filter(|&&i| readable(rule, i)).count();
                let unread = (read == 0).then(|| unread_rule(rule, through, held.len()));
                match held.iter().copied().find(|&i| fires(rule, i)) {
                    Some(i) => {
                        let price = lane[i].close();
                        let r_bp = Q::of(price).sub(avg).and_then(|d| d.bp(unit));
                        AltExit {
                            rule,
                            date: Some(local_date(market, lane[i].ts_ns())),
                            price: Some(price),
                            r_bp,
                            vs_actual_bp: r_bp.zip(actual_r).map(|(alt, act)| alt - act),
                            held: held.len(),
                            readable: read,
                            unread,
                        }
                    }
                    None => AltExit {
                        rule,
                        date: None,
                        price: None,
                        r_bp: None,
                        vs_actual_bp: None,
                        held: held.len(),
                        readable: read,
                        unread,
                    },
                }
            })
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
    /// What the roll-ups' blank reasons read (SB-52): the sleeve (`None` without the runner
    /// state), whether the held high was above the average entry, whether every sell was
    /// priced (an average exit exists).
    sleeve: Option<String>,
    peak_above: bool,
    exit_priced: bool,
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
    // Why the path figures are blank while the path is not measured (SB-52).
    let mut path_why: Option<Value> = None;
    let mut peak_above = false;
    let (mut mfe, mut mae, mut mfe_pct, mut mae_pct, mut capture) = (None, None, None, None, None);
    let mut sessions: Option<u32> = None;
    match (lane, entry_date, exit_date, avg_entry) {
        (None, ..) => {
            let text = "이 종목의 완료 일봉을 읽지 못함";
            path_why = Some(blank::unjudgeable(text, "D1 완료 일봉", "없음"));
            path_blank = Some(text.into());
        }
        (_, None, ..) | (_, _, None, _) => {
            let text = "진입·청산 시각이 없어 보유 구간을 정할 수 없음";
            path_why = Some(blank::unjudgeable(text, "진입·청산 체결 시각", "시각 없음"));
            path_blank = Some(text.into());
        }
        (_, _, _, None) => {
            let text = "체결가가 없어 평균 진입가를 정할 수 없음";
            path_why = Some(blank::unjudgeable(
                text,
                "매수 체결가(execution_lot_events)",
                "체결가 없음",
            ));
            path_blank = Some(text.into());
        }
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
                path_why = Some(held_gap(lane, market, (from, to)));
                path_blank = Some(format!("{from}~{to} 완료 일봉 없음"));
            } else {
                let high = held.iter().map(|b| Q::of(b.high())).max();
                let low = held.iter().map(|b| Q::of(b.low())).min();
                if let (Some(high), Some(low)) = (high, low) {
                    peak_above = high > avg;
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
                intent_id: leg.intent_id.clone(),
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

    let exit_rows: Vec<Value> = exits.iter().map(|e| exit_json(e, unit_r)).collect();
    let exit_priced = avg_exit.is_some();
    // The lot's gross R reason — also why an alternative's difference to it is blank.
    let gross_why = gross_r_blank(trade, avg_entry, avg_exit, r_unit);
    let alternative_rows: Vec<Value> = alternatives
        .iter()
        .map(|a| {
            let mut row = json!({
                "rule": a.rule,
                "fired": a.date.is_some(),
                "date": a.date.map(|d| d.to_string()),
                "price": a.price.map(super::super::read::fixed),
                "r_bp": a.r_bp,
                "vs_actual_bp": a.vs_actual_bp,
            });
            blank::reason_nulls(&mut row, |key: &str| alt_blank(a, key, &gross_why));
            row
        })
        .collect();
    let alternative_json = json!({
        "rule": ALT_EXIT_RULE,
        "basis": "D1_CLOSE_GROSS",
        "rows": alternative_rows,
        "blank_reason": alternatives.is_empty().then_some("청산 전이거나 R·일봉이 없어 대안 청산을 재지 않음"),
    });
    let mut path_json = json!({
        "status": path_status,
        "basis": PATH_BASIS,
        "unit": if unit_r { "R" } else { "PCT" },
        "mfe_bp": if unit_r { mfe } else { mfe_pct },
        "mae_bp": if unit_r { mae } else { mae_pct },
        "mfe_pct_bp": mfe_pct,
        "mae_pct_bp": mae_pct,
        "capture_bp": capture,
        "blank_reason": path_blank,
    });
    blank::reason_nulls(&mut path_json, |key: &str| match (&path_why, key) {
        (Some(why), "mfe_bp" | "mae_bp" | "mfe_pct_bp" | "mae_pct_bp" | "capture_bp") => {
            why.clone()
        }
        (None, "capture_bp") if !exit_priced => average_blank(&trade.sells, "매도"),
        (None, "capture_bp") if !peak_above => blank::not_applicable(
            "보유 구간 최고가가 평균 진입가 이하(MFE ≤ 0) — 청산 효율(실현 ÷ MFE) 정의되지 않음",
        ),
        (None, "mfe_bp" | "mae_bp" | "mfe_pct_bp" | "mae_pct_bp" | "capture_bp") => {
            range_blank("보유 경로(bp)")
        }
        _ => super::super::column_blank(key, "리뷰 귀속 보유 경로"),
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
        "path_metrics": path_json,
        "exits": exit_rows,
        "alternative_exits": alternative_json,
        "blank_reason": (!notes.is_empty()).then(|| notes.join("; ")),
    });
    if let (Value::Object(map), Value::Object(display)) = (&mut row, &trade.display) {
        for (k, v) in display {
            map.insert(k.clone(), v.clone());
        }
    }
    let stated = |key: &str| -> Value {
        match key {
            "candidate_id" => blank::unjudgeable(
                "로트 핀의 진입 결정 id 가 러너 형식(entry:<후보 id>@<결정 ns>)이 아니고 러너 관리 기록(ManageMemory)에도 후보 id 가 없음",
                "포지션 핀 entry_decision_id · position_state sidecar",
                "후보 id 없음",
            ),
            "sleeve" => no_state("슬리브"),
            "opened_at" | "entry_date" if trade.buys.is_empty() => no_legs("매수"),
            "opened_at" | "entry_date" => time_blank(opened_at, "매수"),
            "closed_at" | "exit_date" if trade.sells.is_empty() => no_legs("매도"),
            "closed_at" | "exit_date" => time_blank(closed_at, "매도"),
            "holding_sessions" => blank::unjudgeable(
                format!(
                    "완료 일봉으로 보유 세션을 세지 못함({}) — 러너 관리 기록의 보유 세션 수(sessions_seen)도 없음",
                    path_blank.as_deref().unwrap_or("보유 구간 측정 없음")
                ),
                "D1 완료 일봉 · position_state sidecar sessions_seen",
                "없음",
            ),
            "qty" | "avg_entry" => average_blank(&trade.buys, "매수"),
            "avg_exit" => average_blank(&trade.sells, "매도"),
            "initial_stop" => stop_blank(trade, "최초 손절가"),
            "last_stop" => stop_blank(trade, "현재 손절가"),
            "per_share_risk" => unit_blank(trade, avg_entry),
            "slippage" => blank::unjudgeable(
                "이 로트의 체결 중 슬리피지가 매겨지지 않은 체결이 있음 — 배분기는 기준가(주문 지정가)가 없는 체결(시장가 주문)의 슬리피지를 0 이 아닌 빈 값으로 둠",
                "execution_lot_events 체결 배분 슬리피지(기준가 = 주문 지정가)",
                "기준가 없음",
            ),
            "net_r_bp" => net_r_blank(trade),
            "gross_r_bp" => gross_why.clone(),
            _ => super::super::column_blank(key, "리뷰 귀속 거래 행"),
        }
    };
    blank::reason_nulls(&mut row, stated);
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
        sleeve: trade.sleeve.clone(),
        peak_above,
        exit_priced,
        row,
    }
}

// ── SB-52: why a trade's cell is blank ──────────────────────────────────────
//
// Each builder puts `<key>_blank_reason` beside every null it writes, read from the inputs
// the value came from: a lot's legs, its runner state (sleeve, stops, 1R), its bars, a sell's
// follow-up, an alternative rule's sessions. A catch-all names the object and the key.

/// One sell of a lot as the model lists it, its blank cells reasoned: a cause the intent id
/// does not give, the lot event's missing price, the instant, and in the follow-up the
/// sessions not completed yet.
fn exit_json(e: &ExitRow, unit_r: bool) -> Value {
    let post = e.post.as_ref().map(|p| {
        let mut post = json!({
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
        });
        blank::reason_nulls(&mut post, |key: &str| post_blank(p, key));
        post
    });
    let mut row = json!({
        "class": e.class.code(),
        "family": e.class.family(),
        "cause": e.cause,
        "qty": super::super::read::fixed(e.qty),
        "price": e.price.map(super::super::read::fixed),
        "at": at_text(e.at_ns),
        "post": post,
        "post_blank_reason": e.post_blank,
    });
    blank::reason_nulls(&mut row, |key: &str| match key {
        "cause" => blank::unjudgeable(
            format!(
                "매도 의도 id {} 가 이 로트의 러너 청산 id(pm:<로트>:<원인>:<결정 ns>)가 아님 — 관리 원인 없음, 분류 UNKNOWN",
                e.intent_id
            ),
            "execution_lot_events intent_id",
            "러너 청산 id 아님",
        ),
        "price" => blank::unjudgeable(
            "이 매도 체결의 로트 이벤트 체결가가 없음",
            "runtime.sqlite execution_lot_events price_raw",
            "체결가 없음",
        ),
        "at" => time_blank(e.at_ns, "이 매도의"),
        _ => super::super::column_blank(key, "리뷰 귀속 매도 행"),
    });
    row
}

/// Why a cell of a sell's follow-up ([`Post`]) is blank: no session completed after the sell
/// yet, or none of the sessions seen reached the average entry (the follow-up complete, or
/// still running).
fn post_blank(p: &Post, key: &str) -> Value {
    let (seen, horizon) = (p.sessions, POST_EXIT_SESSIONS);
    let progress = |text: String| {
        blank::not_ready(
            text,
            u64::try_from(seen).ok(),
            u64::try_from(horizon).ok(),
            "세션",
        )
    };
    match key {
        "max_high_bp" | "min_low_bp" | "close_bp" | "reclaim_session" if seen == 0 => progress(
            format!("청산일 뒤 완료된 세션 없음 — 다음 세션 일봉 적재 전(추적 0/{horizon} 세션)"),
        ),
        "reclaim_session" if p.complete => blank::not_applicable(format!(
            "청산 뒤 {horizon}세션 동안 고가가 평균 진입가에 닿지 않음 — 회복 없음"
        )),
        "reclaim_session" => progress(format!(
            "청산 뒤 {seen}세션 동안 평균 진입가 회복 없음 — 추적 {seen}/{horizon} 세션 진행 중"
        )),
        "max_high_bp" | "min_low_bp" | "close_bp" => range_blank("청산 뒤 경로(bp)"),
        _ => super::super::column_blank(key, "리뷰 귀속 청산 뒤 추적"),
    }
}

/// Why a cell of one alternative-exit row is blank (module doc, "Alternative exits"): the
/// rule could be read on no held session, was read but never met before the exit, or fired
/// while the lot's actual gross R (`actual`, its own reason) is not known.
fn alt_blank(a: &AltExit, key: &str, actual: &Value) -> Value {
    match (a.date, key) {
        (None, "date" | "price" | "r_bp" | "vs_actual_bp") => {
            a.unread.clone().unwrap_or_else(|| {
                blank::not_applicable(format!(
                    "{}({}) — 진입~청산 {}세션 중 판정한 {}세션에서 발동하지 않음, 대안 청산 없음",
                    a.rule,
                    rule_condition(a.rule),
                    a.held,
                    a.readable
                ))
            })
        }
        (Some(_), "vs_actual_bp") if a.r_bp.is_some() => actual.clone(),
        (Some(_), "r_bp" | "vs_actual_bp") => range_blank("대안 청산 R(bp)"),
        _ => super::super::column_blank(key, "리뷰 귀속 대안 청산 행"),
    }
}

/// Why a lot's bar lane holds no bar of its held window (`measure`): the lane ends before
/// the entry (later sessions not loaded yet), starts after the exit (older than the bars
/// read), or has a hole there.
fn held_gap(lane: &[Bar], market: MarketId, (from, to): (NaiveDate, NaiveDate)) -> Value {
    let first = lane.first().map(|b| local_date(market, b.ts_ns()));
    let last = lane.last().map(|b| local_date(market, b.ts_ns()));
    match (first, last) {
        (Some(_), Some(last)) if last < from => blank::not_ready(
            format!("완료 일봉이 {last} 까지만 있음 — 보유 구간 {from}~{to} 일봉 적재 전"),
            None,
            None,
            "",
        ),
        (Some(first), Some(_)) if first > to => blank::unjudgeable(
            format!("읽은 완료 일봉이 {first} 부터 — 보유 구간 {from}~{to} 은 읽은 이력보다 앞섬"),
            "D1 완료 일봉",
            "이력 범위 밖",
        ),
        (Some(_), Some(_)) => blank::unjudgeable(
            format!("보유 구간 {from}~{to} 에 완료 일봉 없음 — 일봉 이력 공백"),
            "D1 완료 일봉",
            "이력 공백",
        ),
        _ => blank::unjudgeable("이 종목의 완료 일봉 0개", "D1 완료 일봉", "없음"),
    }
}

/// A lot with no fill of one side (`side` = 매수 · 매도): the replayed ledger holds none.
fn no_legs(side: &str) -> Value {
    blank::unjudgeable(
        format!("로트에 {side} 체결 기록 없음"),
        "runtime.sqlite execution_lot_events",
        "체결 없음",
    )
}

/// Why an instant of a lot is blank: none of its `what` fills carries one — no execd fill
/// time and no decision instant in the intent or pin id — or the one it carries is outside
/// what RFC 3339 writes.
fn time_blank(at: Option<i64>, what: &str) -> Value {
    match at {
        Some(_) => super::super::instant_blank("execd fills.occurred_at_ns · 결정 시각"),
        None => blank::unjudgeable(
            format!(
                "{what} 체결 시각 없음 — execd 체결 시각도, 의도·핀 id 의 결정 시각도 읽지 못함"
            ),
            "execd fills.occurred_at_ns · 결정 id 시각",
            "시각 없음",
        ),
    }
}

/// Why a lot's average price of one side (`side` = 매수 · 매도) is blank ([`weighted`]): no
/// fill of that side, or a fill whose lot event carries no price.
fn average_blank(legs: &[Leg], side: &str) -> Value {
    let unpriced = legs.iter().filter(|leg| leg.price.is_none()).count();
    if legs.is_empty() {
        no_legs(side)
    } else if unpriced > 0 {
        blank::unjudgeable(
            format!(
                "{side} 체결 {}건 중 {unpriced}건의 로트 이벤트에 체결가가 없음 — 평균가·수량을 내지 않음",
                legs.len()
            ),
            "runtime.sqlite execution_lot_events price_raw",
            "체결가 없음",
        )
    } else {
        range_blank("평균가(체결가 × 수량 ÷ 수량 합)")
    }
}

/// Why a figure that comes from the lot's runner state is blank when the lot has none: no
/// `position_state` row for it, or one `row_defects` names (`TradeInput::sleeve` is `None`).
fn no_state(what: &str) -> Value {
    blank::unjudgeable(
        format!("이 로트의 러너 관리 상태(position_state)가 없거나 읽지 못함 — {what} 없음"),
        "runtime.sqlite position_state",
        "행 없음",
    )
}

/// Why a lot's stop is blank: no runner state, an `ACCUMULATE` lot (no per-name stop,
/// `STRATEGY.md` §7), else a state without the stop its sleeve carries.
fn stop_blank(trade: &TradeInput, which: &str) -> Value {
    match trade.sleeve.as_deref() {
        None => no_state(which),
        Some("ACCUMULATE") => blank::not_applicable("적립(ACCUMULATE) 로트 — 종목별 손절가 없음"),
        Some(sleeve) => blank::unjudgeable(
            format!("{sleeve} 로트의 러너 관리 상태에 {which} 없음"),
            "runtime.sqlite position_state state_json",
            "값 없음",
        ),
    }
}

/// Why a lot has no R unit (`measure`'s `r_unit`): an `ACCUMULATE` lot is measured in
/// percent; a lot without its runner state has no stop; otherwise the runner's per-share
/// risk is gone (stop raised to or above the cost) and the average entry less the initial
/// stop is not known or not positive.
fn unit_blank(trade: &TradeInput, avg_entry: Option<Q>) -> Value {
    match (trade.sleeve.as_deref(), avg_entry, trade.initial_stop) {
        (Some("ACCUMULATE"), ..) => blank::not_applicable(
            "적립(ACCUMULATE) 로트 — R(주당 위험)을 두지 않고 진입가 대비 % 로 잼",
        ),
        (None, ..) => no_state("손절가·주당 위험"),
        (_, None, _) => blank::unjudgeable(
            "손절가가 평단 이상으로 올라 러너 주당 위험이 없고, 평균 진입가가 없어(체결가 없는 매수) 최초 손절가로 다시 잴 수 없음",
            "매수 체결가(execution_lot_events)",
            "체결가 없음",
        ),
        (_, _, None) => blank::unjudgeable(
            "러너 관리 상태에 손절가가 없음 — 주당 위험 없음",
            "runtime.sqlite position_state state_json",
            "값 없음",
        ),
        _ => blank::unjudgeable(
            "손절가가 평단 이상으로 올라 러너 주당 위험이 없고, 평균 진입가가 최초 손절가 이하 — 주당 위험이 0 이하",
            "매수 체결가 · position_state 최초 손절가",
            "0 이하",
        ),
    }
}

/// Why a lot's net R is blank: no runner state (no frozen 1R), an `ACCUMULATE` lot or another
/// sleeve than `SWING` (net R is the swing lots' measure), a frozen 1R that is missing or not
/// positive, or an R outside the integer range.
fn net_r_blank(trade: &TradeInput) -> Value {
    match (trade.sleeve.as_deref(), trade.initial_risk_1r) {
        (None, _) => no_state("진입 때 고정한 1R"),
        (Some("ACCUMULATE"), _) => blank::not_applicable(
            "적립(ACCUMULATE) 로트 — 1R 이 없어 순 R 없음(손익은 통화 금액으로만)",
        ),
        (Some("SWING"), Some(r)) if r.raw() > 0 => range_blank("순 R(실현 손익 ÷ 1R)"),
        (Some("SWING"), _) => blank::unjudgeable(
            "진입 때 고정한 1R 이 없거나 0 이하 — 순 R 의 분모 없음",
            "runtime.sqlite position_state initial_risk_1r",
            "0 이하",
        ),
        (Some(sleeve), _) => blank::not_applicable(format!(
            "{sleeve} 로트 — 순 R 은 1R 을 고정한 스윙(SWING) 로트만"
        )),
    }
}

/// Why a lot's gross R is blank: no R unit ([`unit_blank`]), no average entry or exit
/// ([`average_blank`]), or an R outside the integer range.
fn gross_r_blank(
    trade: &TradeInput,
    avg_entry: Option<Q>,
    avg_exit: Option<Q>,
    r_unit: Option<Q>,
) -> Value {
    if r_unit.is_none() {
        unit_blank(trade, avg_entry)
    } else if avg_entry.is_none() {
        average_blank(&trade.buys, "매수")
    } else if avg_exit.is_none() {
        average_blank(&trade.sells, "매도")
    } else {
        range_blank("총 R((평균 청산가 − 평균 진입가) ÷ 주당 위험)")
    }
}

/// A figure whose inputs are all there but that the exact arithmetic did not state: a
/// floored ratio or sum outside the integer range, or a denominator that is not positive
/// ([`Q::bp`], [`weighted`], [`mean`]) — a defensive line.
fn range_blank(what: &str) -> Value {
    blank::unjudgeable(
        format!(
            "{what} — 입력은 있으나 정확 계산이 정수 범위를 넘거나 분모가 0 이하라 값을 쓰지 않음"
        ),
        what,
        "계산 범위 밖",
    )
}

/// The counted causes of an empty sample: `label n건` for each cause with a count, joined.
fn counted(parts: &[(&str, usize)]) -> String {
    parts
        .iter()
        .filter(|(_, n)| *n > 0)
        .map(|(label, n)| format!("{label} {n}건"))
        .collect::<Vec<_>>()
        .join(" · ")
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
    let mut conversion = json!({
        "scenario_bp": rate(ready, n),
        "trigger_bp": rate(triggered, ready),
        "fill_bp": rate(filled, triggered),
    });
    // A rate is blank exactly when its denominator stage holds no candidate.
    blank::reason_nulls(&mut conversion, |key: &str| match key {
        "scenario_bp" => blank::not_applicable(
            "이 기간에 발견된 이 묶음의 후보 0건 — 시나리오 준비 비율의 분모 없음",
        ),
        "trigger_bp" => blank::not_applicable(format!(
            "시나리오 준비(SCENARIO_READY)에 이른 후보 0건(후보 {n}건) — 트리거 비율의 분모 없음"
        )),
        "fill_bp" => blank::not_applicable(format!(
            "트리거된 후보 0건(후보 {n}건 · 시나리오 준비 {ready}건) — 체결 비율의 분모 없음"
        )),
        _ => super::super::column_blank(key, "리뷰 귀속 깔때기 전환율"),
    });
    json!({
        "candidates": n,
        "scenario_ready": ready,
        "triggered": triggered,
        "filled": filled,
        "conversion": conversion,
        "drops": drops.into_iter().map(|((stage, reason), count)| json!({"stage": STAGES[stage], "reason": reason, "count": count})).collect::<Vec<_>>(),
    })
}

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
    let side = |values: &[i64], word: &str, others: &[(&str, usize)]| -> Value {
        let mut out = json!({"n": values.len(), "r_sum_bp": i64::try_from(sum(values)).ok(), "median_bp": median(values)});
        blank::reason_nulls(&mut out, |key: &str| match key {
            "median_bp" if values.is_empty() => {
                outcome_blank(word, records.len(), labeled.len(), others)
            }
            "median_bp" | "r_sum_bp" => range_blank("미진입 사후 R 합·중앙(bp)"),
            _ => super::super::column_blank(key, "리뷰 귀속 미진입 사후 결과"),
        });
        out
    };
    let missed_json = side(
        &missed,
        "양수(놓친 기회)",
        &[
            ("체결 안 됨", not_filled),
            ("0R", flat),
            ("음수(피한 손실)", avoided.len()),
        ],
    );
    let avoided_json = side(
        &avoided,
        "음수(피한 손실)",
        &[
            ("체결 안 됨", not_filled),
            ("0R", flat),
            ("양수(놓친 기회)", missed.len()),
        ],
    );
    let block = json!({
        "records": records.len(),
        "by_reason": by_reason,
        "labeled": labeled.len(),
        "pending": records.len() - labeled.len(),
        "not_filled": not_filled,
        "flat": flat,
        "missed": missed_json,
        "avoided": avoided_json,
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

/// Why the median of one side (`word`) of the refusals' forward outcomes is blank
/// (`no_trade_json`): no refusal in the window, refusals whose `no_trade_forward_d1.v1`
/// label (`r_multiple_bp`) is not there yet, or labelled ones none of which landed on that
/// side (`others` = where they landed).
fn outcome_blank(word: &str, total: usize, labeled: usize, others: &[(&str, usize)]) -> Value {
    let pending = total - labeled;
    if total == 0 {
        blank::not_applicable("이 기간 이 묶음의 미진입 기록 0건 — 사후 결과 없음")
    } else if labeled == 0 {
        blank::not_ready(
            format!(
                "미진입 {total}건 모두 사후 결과(R) 라벨 전 — 관찰 창(no_trade_forward_d1.v1)이 끝나야 라벨이 붙음"
            ),
            Some(0),
            u64::try_from(total).ok(),
            "건",
        )
    } else if pending > 0 {
        blank::not_ready(
            format!(
                "미진입 {total}건 중 사후 결과(R) 라벨 전 {pending}건 — 라벨된 {labeled}건에는 사후 R 이 {word}인 건 없음"
            ),
            u64::try_from(labeled).ok(),
            u64::try_from(total).ok(),
            "건",
        )
    } else {
        blank::not_applicable(format!(
            "라벨된 미진입 {labeled}건 중 사후 R 이 {word}인 건 없음({})",
            counted(others)
        ))
    }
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
        let mut block = json!({
            "n": rs.len(),
            "mean_bp": mean(&rs),
            "median_bp": median(&rs),
            "avg_win_bp": mean(&wins_r),
            "avg_loss_bp": mean(&losses_r),
            "profit_factor_bp": if gl == 0 { Value::Null } else { json!(i64::try_from(gp * BP / gl).ok()) },
            "profit_factor_blank_reason": (gl == 0).then_some("손실 거래 없음 — PF 정의되지 않음"),
            "max_drawdown_bp": i64::try_from(max_fall(&rs.iter().map(|v| i128::from(*v)).collect::<Vec<_>>())).ok(),
        });
        blank::reason_nulls(&mut block, |key: &str| match key {
            "avg_win_bp" if wins_r.is_empty() => blank::not_applicable(format!(
                "순 R 이 양수인 청산 0건(R 청산 {}건) — 평균 이익 없음",
                rs.len()
            )),
            "avg_loss_bp" if losses_r.is_empty() => blank::not_applicable(format!(
                "순 R 이 음수인 청산 0건(R 청산 {}건) — 평균 손실 없음",
                rs.len()
            )),
            "profit_factor_bp" if gl == 0 => blank::not_applicable(
                "순 R 이 음수인 청산 0건 — 손익비(PF)의 분모(손실 합) 0, 정의되지 않음",
            ),
            "mean_bp" | "median_bp" | "avg_win_bp" | "avg_loss_bp" | "profit_factor_bp"
            | "max_drawdown_bp" => range_blank("순 R 통계(bp)"),
            _ => super::super::column_blank(key, "리뷰 귀속 순 R"),
        });
        block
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
            let mut row = json!({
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
            });
            let unslipped = list.iter().filter(|t| t.slippage.is_none()).count();
            blank::reason_nulls(&mut row, |key: &str| match key {
                "profit_factor_bp" if gl.raw == 0 => blank::not_applicable(format!(
                    "{currency} 손실 거래 0건 — 손익비(PF)의 분모(손실 합) 0, 정의되지 않음"
                )),
                "slippage" => blank::unjudgeable(
                    format!(
                        "{currency} 거래 {}건 중 {unslipped}건에 슬리피지 없음 — 기준가(주문 지정가) 없는 체결이 있는 로트는 슬리피지를 재지 않아 합계를 내지 않음",
                        list.len()
                    ),
                    "로트 슬리피지(체결 배분 기준가 = 주문 지정가)",
                    "기준가 없음",
                ),
                "profit_factor_bp" => range_blank("통화별 손익비(bp)"),
                _ => super::super::column_blank(key, "리뷰 귀속 통화별 손익"),
            });
            row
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
    let mut holding = json!({"n": holdings.len(), "median_sessions": median(&holdings), "max_sessions": holdings.iter().max()});
    blank::reason_nulls(&mut holding, |key: &str| match key {
        "median_sessions" | "max_sessions" if trades.is_empty() => {
            blank::not_applicable("이 기간 이 묶음에 청산된 거래 0건 — 보유 세션 없음")
        }
        "median_sessions" | "max_sessions" => blank::unjudgeable(
            format!(
                "청산 {}건 모두 보유 세션 수 없음 — 완료 일봉 보유 구간도, 러너 보유 세션 기록(sessions_seen)도 없음",
                trades.len()
            ),
            "D1 완료 일봉 · position_state sidecar sessions_seen",
            "없음",
        ),
        _ => super::super::column_blank(key, "리뷰 귀속 보유 세션"),
    });
    let mut out = json!({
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
        "holding": holding,
        "evidence_label": if (eligible.len() as u64) < R_SAMPLE_MIN { "HOLD" } else { "REVIEW" },
    });
    // `r` carries its own sentence (`r_blank_reason`); the win rate is blank only with no close.
    blank::reason_nulls(&mut out, |key: &str| match key {
        "win_rate_bp" => blank::not_applicable("이 기간 이 묶음에 청산된 거래 0건 — 승률 없음"),
        _ => super::super::column_blank(key, "리뷰 귀속 성과"),
    });
    out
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
            let mut net_r = json!({"n": rs.len(), "mean_bp": mean(&rs), "median_bp": median(&rs)});
            blank::reason_nulls(&mut net_r, |key: &str| match key {
                "mean_bp" | "median_bp" if rs.is_empty() => class_r_blank(*class, legs, &closed_by),
                "mean_bp" | "median_bp" => range_blank("청산 종류별 순 R(bp)"),
                _ => super::super::column_blank(key, "리뷰 귀속 청산 종류별 순 R"),
            });
            Some(json!({
                "class": class.code(),
                "family": class.family(),
                "exits": legs,
                "lots_closed": closed_by.len(),
                "net_r": net_r,
            }))
        })
        .collect();
    let r_trades: Vec<&&Measured> = trades
        .iter()
        .filter(|t| t.unit_r && t.class.eligible())
        .collect();
    // Why every R roll-up below is blank when the group has no R strategy exit at all.
    let no_r = no_r_trades(trades);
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
            let fired = rows.iter().filter(|a| a.date.is_some()).count();
            let mut out = json!({
                "rule": rule,
                "lots": rows.len(),
                "fired": fired,
                "better": diffs.iter().filter(|d| **d > 0).count(),
                "worse": diffs.iter().filter(|d| **d < 0).count(),
                "median_vs_actual_bp": median(&diffs),
                "mean_vs_actual_bp": mean(&diffs),
            });
            blank::reason_nulls(&mut out, |key: &str| match key {
                "median_vs_actual_bp" | "mean_vs_actual_bp" if diffs.is_empty() => no_r
                    .clone()
                    .unwrap_or_else(|| alt_rollup_blank(rule, &rows, fired, &r_trades)),
                "median_vs_actual_bp" | "mean_vs_actual_bp" => range_blank("대안 청산 차이(bp)"),
                _ => super::super::column_blank(key, "리뷰 귀속 대안 청산 집계"),
            });
            out
        })
        .collect::<Vec<_>>();
    // The R samples' blank reasons: none at all (`no_r`), else why this sample is empty.
    let path_sample = |what: &str| -> Value {
        no_r.clone().unwrap_or_else(|| {
            blank::unjudgeable(
                format!(
                    "R 전략 청산 {}건 모두 보유 경로를 재지 못함 — {what} 표본 없음(거래별 path_metrics 사유)",
                    r_trades.len()
                ),
                "D1 완료 일봉 보유 경로",
                "경로 없음",
            )
        })
    };
    let mut mfe = json!({"n": mfes.len(), "median_bp": median(&mfes), "p25_bp": percentile(&mfes, 25), "p75_bp": percentile(&mfes, 75)});
    blank::reason_nulls(&mut mfe, |key: &str| match key {
        "median_bp" | "p25_bp" | "p75_bp" if mfes.is_empty() => path_sample("MFE"),
        "median_bp" | "p25_bp" | "p75_bp" => range_blank("MFE 분위(bp)"),
        _ => super::super::column_blank(key, "리뷰 귀속 MFE"),
    });
    let mut mae = json!({"n": maes.len(), "median_bp": median(&maes), "p25_bp": percentile(&maes, 25), "p75_bp": percentile(&maes, 75)});
    blank::reason_nulls(&mut mae, |key: &str| match key {
        "median_bp" | "p25_bp" | "p75_bp" if maes.is_empty() => path_sample("MAE"),
        "median_bp" | "p25_bp" | "p75_bp" => range_blank("MAE 분위(bp)"),
        _ => super::super::column_blank(key, "리뷰 귀속 MAE"),
    });
    let mut room = json!({"n": captures.len(), "median_bp": median(&captures)});
    blank::reason_nulls(&mut room, |key: &str| match key {
        "median_bp" if captures.is_empty() => no_r.clone().unwrap_or_else(|| room_blank(&r_trades)),
        "median_bp" => range_blank("MFE 1R 이상 청산 효율(bp)"),
        _ => super::super::column_blank(key, "리뷰 귀속 MFE 1R 이상 청산 효율"),
    });
    let mut capture = json!({
        "n": all_captures.len(), "median_bp": median(&all_captures),
        "p25_bp": percentile(&all_captures, 25), "p75_bp": percentile(&all_captures, 75),
        "room_1r": room,
    });
    blank::reason_nulls(&mut capture, |key: &str| match key {
        "median_bp" | "p25_bp" | "p75_bp" if all_captures.is_empty() => {
            no_r.clone().unwrap_or_else(|| capture_blank(&r_trades))
        }
        "median_bp" | "p25_bp" | "p75_bp" => range_blank("청산 효율 분위(bp)"),
        _ => super::super::column_blank(key, "리뷰 귀속 청산 효율"),
    });
    let follow = |pick: fn(ExitClass) -> bool, what: &str| -> Value {
        no_r.clone()
            .unwrap_or_else(|| follow_blank(&r_trades, pick, what))
    };
    let mut after_stop = json!({"complete": stops.len(), "pending": stop_pending, "reclaimed": reclaimed, "rate_bp": stop_rate});
    blank::reason_nulls(&mut after_stop, |key: &str| match key {
        "rate_bp" if stops.is_empty() => follow(ExitClass::after_stop, STOP_EXITS),
        "rate_bp" => range_blank("손절 후 반등 비율(bp)"),
        _ => super::super::column_blank(key, "리뷰 귀속 손절 후 추적"),
    });
    let mut after_take = json!({"complete": further.len(), "pending": take_pending, "median_further_bp": median(&further), "mean_further_bp": mean(&further)});
    blank::reason_nulls(&mut after_take, |key: &str| match key {
        "median_further_bp" | "mean_further_bp" if further.is_empty() => {
            follow(ExitClass::after_take, TAKE_EXITS)
        }
        "median_further_bp" | "mean_further_bp" => range_blank("익절 뒤 추가 상승(bp)"),
        _ => super::super::column_blank(key, "리뷰 귀속 익절 후 추적"),
    });
    let mut after_time = json!({
        "complete": closes.len(), "pending": time_pending, "median_close_bp": median(&closes),
        "up": closes.iter().filter(|v| **v > 0).count(), "down": closes.iter().filter(|v| **v < 0).count(),
    });
    blank::reason_nulls(&mut after_time, |key: &str| match key {
        "median_close_bp" if closes.is_empty() => follow(ExitClass::after_time, TIME_EXITS),
        "median_close_bp" => range_blank("시간 청산 뒤 종가(bp)"),
        _ => super::super::column_blank(key, "리뷰 귀속 시간 청산 후 추적"),
    });
    json!({
        "unit": "R",
        "exits": exits,
        "mfe": mfe,
        "mae": mae,
        "capture": capture,
        "after_stop": after_stop,
        "after_take": after_take,
        "after_time": after_time,
        "horizon_sessions": POST_EXIT_SESSIONS,
        "path_basis": PATH_BASIS,
        "alternative_exits": alternative_rollup,
    })
}

// The classes each follow-up reads (`ExitClass::after_stop` · `after_take` · `after_time`),
// named in its blank reasons.
const STOP_EXITS: &str = "최초 손절류(INITIAL_STOP·PROTECTION_FALLBACK·EXIT_BY_AVG_STOP_LOSS)";
const TAKE_EXITS: &str = "익절류(TAKE_PROFIT_1·2·TARGET_REACHED·EXIT_BY_AVG_TAKE_PROFIT·TRAIL_STOP·PROFIT_STOP·GIVEBACK)";
const TIME_EXITS: &str = "시간·보유 한도(TIME_STOP·HOLDING_LIMIT)";

/// Why a group has no R strategy exit to roll the path, capture, follow-up and alternative
/// figures over (`management_json`'s `r_trades`): nothing closed, or every close was a lot
/// without an R unit (an `ACCUMULATE` lot, or one whose R could not be set) or a manual /
/// unreadable exit (`ExitClass::eligible`). `None` when there is one.
fn no_r_trades(trades: &[&Measured]) -> Option<Value> {
    if trades.is_empty() {
        return Some(blank::not_applicable(
            "이 기간 이 묶음에 청산된 거래 0건 — 집계할 표본 없음",
        ));
    }
    if trades.iter().any(|t| t.unit_r && t.class.eligible()) {
        return None;
    }
    let accumulate = trades
        .iter()
        .filter(|t| !t.unit_r && t.sleeve.as_deref() == Some("ACCUMULATE"))
        .count();
    let unset = trades.iter().filter(|t| !t.unit_r).count() - accumulate;
    let unknown = trades
        .iter()
        .filter(|t| t.unit_r && t.class == ExitClass::Unknown)
        .count();
    let human = trades.len() - accumulate - unset - unknown;
    let text = format!(
        "R 로 잴 전략 청산 0건 — 청산 {}건: {}",
        trades.len(),
        counted(&[
            ("적립(R 없음)", accumulate),
            ("R 단위를 정하지 못한 로트", unset),
            ("수동 청산(HUMAN, 측정 제외)", human),
            ("청산 원인을 읽지 못한 매도(UNKNOWN, 측정 제외)", unknown),
        ])
    );
    Some(if unset + unknown == 0 {
        blank::not_applicable(text)
    } else {
        blank::unjudgeable(text, "로트 주당 위험(R) · 청산 원인(의도 id)", "없음")
    })
}

/// Why an exit class's net R is blank (`management_json`): no lot ended on that class (it
/// appears only as an earlier sell of a lot, whose net R belongs to its last sell's class),
/// or none of the lots it closed has a net R ([`net_r_blank`] per lot).
fn class_r_blank(class: ExitClass, legs: usize, closed_by: &[&&Measured]) -> Value {
    if closed_by.is_empty() {
        return blank::not_applicable(format!(
            "{} 로 끝난 로트 0건 — 이 종류는 로트 중간 매도 {legs}건으로만 나옴(로트의 순 R 은 마지막 매도 종류에 귀속)",
            class.code()
        ));
    }
    let accumulate = closed_by
        .iter()
        .filter(|t| t.sleeve.as_deref() == Some("ACCUMULATE"))
        .count();
    let stateless = closed_by.iter().filter(|t| t.sleeve.is_none()).count();
    let other = closed_by.len() - accumulate - stateless;
    let text = format!(
        "{} 로 끝난 로트 {}건 모두 순 R 없음 — {}",
        class.code(),
        closed_by.len(),
        counted(&[
            ("적립(1R 없음)", accumulate),
            ("러너 관리 상태 없음", stateless),
            ("1R 없음·0 이하·계산 범위 밖", other),
        ])
    );
    if stateless + other == 0 {
        blank::not_applicable(text)
    } else {
        blank::unjudgeable(text, "로트 1R(position_state initial_risk_1r)", "없음")
    }
}

/// Why the exit capture of a group's R strategy exits is blank (`management_json`): none was
/// measured — no held path, a held high at or under the average entry (MFE ≤ 0: capture is
/// not defined), or no average exit.
fn capture_blank(r_trades: &[&&Measured]) -> Value {
    let no_path = r_trades.iter().filter(|t| t.mfe.is_none()).count();
    let no_peak = r_trades
        .iter()
        .filter(|t| t.mfe.is_some() && !t.peak_above)
        .count();
    let no_exit = r_trades
        .iter()
        .filter(|t| t.mfe.is_some() && t.peak_above && !t.exit_priced)
        .count();
    if no_path + no_peak + no_exit == 0 {
        return range_blank("청산 효율(bp)");
    }
    let text = format!(
        "R 전략 청산 {}건 중 청산 효율을 잰 거래 0건 — {}",
        r_trades.len(),
        counted(&[
            ("보유 경로 없음", no_path),
            ("최고가가 평균 진입가 이하(MFE ≤ 0)", no_peak),
            ("평균 청산가 없음", no_exit),
        ])
    );
    if no_path + no_exit == 0 {
        blank::not_applicable(text)
    } else {
        blank::unjudgeable(text, "보유 경로 · 평균 청산가", "없음")
    }
}

/// Why the exit capture over the R strategy exits with at least 1R of room is blank
/// (`LOW_EXIT_CAPTURE`'s sample): no measured exit reached 1R of MFE, those that did still
/// have a partial path (the exit session's bar not loaded), or no average exit.
fn room_blank(r_trades: &[&&Measured]) -> Value {
    let roomy = r_trades
        .iter()
        .filter(|t| t.mfe.is_some_and(|m| m >= 10_000))
        .count();
    let complete = r_trades
        .iter()
        .filter(|t| t.path_complete && t.mfe.is_some_and(|m| m >= 10_000))
        .count();
    let no_path = r_trades.iter().filter(|t| t.mfe.is_none()).count();
    if roomy == 0 && no_path == 0 {
        blank::not_applicable(format!(
            "R 전략 청산 {}건 중 최대 유리 이동(MFE)이 1R 이상인 거래 0건 — 청산 효율 낮음 판정의 표본 아님",
            r_trades.len()
        ))
    } else if roomy == 0 {
        blank::unjudgeable(
            format!(
                "R 전략 청산 {}건 중 MFE 1R 이상인 거래 0건 — 보유 경로를 재지 못한 {no_path}건은 판정 밖",
                r_trades.len()
            ),
            "D1 완료 일봉 보유 경로",
            "경로 없음",
        )
    } else if complete == 0 {
        blank::not_ready(
            format!(
                "MFE 1R 이상 {roomy}건 모두 보유 경로가 청산일 일봉 적재 전(PARTIAL) — 경로가 완결되면 셈"
            ),
            Some(0),
            u64::try_from(roomy).ok(),
            "건",
        )
    } else {
        blank::unjudgeable(
            format!("MFE 1R 이상·경로 완결 {complete}건 모두 평균 청산가 없음 — 청산 효율 없음"),
            "매도 체결가(execution_lot_events)",
            "체결가 없음",
        )
    }
}

/// Why a follow-up figure is blank (`after_stop` · `after_take` · `after_time`): no R
/// strategy sell of those classes (`what`), or none whose ten sessions are complete — still
/// running, or not measurable (no bars, instant or price: the sell's `post_blank_reason`).
fn follow_blank(r_trades: &[&&Measured], pick: fn(ExitClass) -> bool, what: &str) -> Value {
    let (mut legs, mut done, mut running) = (0_usize, 0_usize, 0_usize);
    for t in r_trades {
        for e in t.exits.iter().filter(|e| pick(e.class)) {
            legs += 1;
            match &e.post {
                Some(p) if p.complete => done += 1,
                Some(_) => running += 1,
                None => {}
            }
        }
    }
    let unread = legs - done - running;
    if legs == 0 {
        blank::not_applicable(format!(
            "R 전략 청산 중 {what} 매도 0건 — 청산 뒤 {POST_EXIT_SESSIONS}세션 추적 대상 없음"
        ))
    } else if done > 0 {
        range_blank("청산 뒤 추적 통계(bp)")
    } else if running > 0 {
        blank::not_ready(
            format!(
                "{what} 매도 {legs}건 중 청산 뒤 {POST_EXIT_SESSIONS}세션 추적이 끝난 것 0건 — {}",
                counted(&[("추적 중", running), ("경로를 재지 못함", unread)])
            ),
            Some(0),
            u64::try_from(legs).ok(),
            "건",
        )
    } else {
        blank::unjudgeable(
            format!(
                "{what} 매도 {unread}건 모두 청산 뒤 경로를 재지 못함 — 매도별 post_blank_reason"
            ),
            "D1 완료 일봉 · 매도 체결 시각 · 체결가",
            "없음",
        )
    }
}

/// Why an alternative rule's difference to the actual exits is blank (`management_json`):
/// no R strategy exit has a complete held path (yet, or at all), the replay was refused for
/// every one, the rule could be read on none of them, it never fired where it was read, or
/// it fired only where the actual gross R is not known.
fn alt_rollup_blank(rule: &str, rows: &[&AltExit], fired: usize, r_trades: &[&&Measured]) -> Value {
    let complete = r_trades.iter().filter(|t| t.path_complete).count();
    let partial = r_trades
        .iter()
        .filter(|t| !t.path_complete && t.mfe.is_some())
        .count();
    let missing = r_trades.len() - complete - partial;
    if complete == 0 && partial > 0 {
        return blank::not_ready(
            format!(
                "R 전략 청산 {}건 중 보유 경로가 완결된 거래 0건 — {}",
                r_trades.len(),
                counted(&[
                    ("청산일 일봉 적재 전", partial),
                    ("보유 경로 없음", missing)
                ])
            ),
            Some(0),
            u64::try_from(r_trades.len()).ok(),
            "건",
        );
    }
    if complete == 0 {
        return blank::unjudgeable(
            format!(
                "R 전략 청산 {}건 모두 보유 경로를 재지 못함 — 대안 청산을 비교할 로트 없음",
                r_trades.len()
            ),
            "D1 완료 일봉 보유 경로",
            "경로 없음",
        );
    }
    if rows.is_empty() {
        return blank::unjudgeable(
            format!(
                "보유 경로가 완결된 R 청산 {complete}건 모두 대안 청산 재생이 일봉 지표 계산에서 거부됨"
            ),
            "D1 완료 일봉 EMA20·ATR14",
            "계산 거부",
        );
    }
    let read = rows.iter().filter(|a| a.unread.is_none()).count();
    if fired == 0 && read == 0 {
        blank::unjudgeable(
            format!(
                "{rule} 판정 불가 — 경로 완결 로트 {}건 모두 보유 세션에서 이 규칙을 읽지 못함(로트별 alternative_exits.rows 사유)",
                rows.len()
            ),
            "D1 완료 일봉",
            "판정 세션 없음",
        )
    } else if fired == 0 {
        blank::not_applicable(format!(
            "{rule}({}) — 판정한 로트 {read}건(경로 완결 {}건) 모두 청산 전 발동하지 않음, 실제와 비교할 값 없음",
            rule_condition(rule),
            rows.len()
        ))
    } else {
        blank::unjudgeable(
            format!(
                "{rule} 발동 {fired}건 모두 실제 총 R 없음 — 평균 청산가가 없어 차이를 내지 않음"
            ),
            "매도 체결가(execution_lot_events)",
            "체결가 없음",
        )
    }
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
            let mut verdict = json!({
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
            });
            blank::reason_nulls(&mut verdict, |key: &str| match key {
                "value_bp" if n < rule.required => blank::not_ready(
                    format!(
                        "{} — 판정 표본({}) {n}/{}건, 표본이 차기 전에는 값·판정을 내지 않음",
                        rule.label,
                        sample_word(rule.sample),
                        rule.required
                    ),
                    Some(n),
                    Some(rule.required),
                    "건",
                ),
                "value_bp" => range_blank("판정 값(bp)"),
                _ => super::super::column_blank(key, "리뷰 귀속 판정"),
            });
            verdict
        })
        .collect()
}

/// What a verdict's sample counts (`VerdictRule::sample`), for its blank reason.
fn sample_word(sample: &str) -> String {
    match sample {
        "R_CLOSED" => "순 R 이 있는 전략 청산".to_string(),
        "ROOM_1R" => "보유 경로가 완결되고 MFE 1R 이상인 R 전략 청산".to_string(),
        "AFTER_STOP" => format!("청산 뒤 {POST_EXIT_SESSIONS}세션 추적이 끝난 최초 손절류 매도"),
        "AFTER_TAKE" => format!("청산 뒤 {POST_EXIT_SESSIONS}세션 추적이 끝난 익절류 매도"),
        "AFTER_TIME" => {
            format!("청산 뒤 {POST_EXIT_SESSIONS}세션 추적이 끝난 시간·보유 한도 매도")
        }
        "NO_TRADE_FILLED" => "사후 결과가 체결로 라벨된 미진입".to_string(),
        _ => sample.to_string(),
    }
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
    let mut row = json!({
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
    });
    // Only the across-market rows (`combined`, the `ALL` total) leave the market blank.
    blank::reason_nulls(&mut row, |cell: &str| match cell {
        "market" => blank::not_applicable(
            "시장 합산 묶음(ALL) — 한 시장에 속하지 않음(R·건수만 합산, 돈은 통화별)",
        ),
        _ => super::super::column_blank(cell, "리뷰 귀속 묶음"),
    });
    row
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
    let inputs = RollUpInputs {
        markets,
        period,
        trades,
        candidates,
        no_trades,
        bars,
    };
    roll_up(&inputs, combined, true).0
}

/// The setup board's roll-ups (`ui.setup_performance.v1`, `plan/impl/DESK-1018.md` C8).
pub struct ByPath {
    /// One group per market × entry path (a setup pair `C3_SMA50_FIRST_TOUCH_T4`, STR-31): its
    /// row in [`build`]'s group shape (`strategy_id` empty — the package is not in the key) and
    /// the packages that traded, found or refused in it, sorted.
    pub groups: Vec<(Value, Vec<String>)>,
    /// The market totals.
    pub totals: Vec<Value>,
    /// Closed lots in the window.
    pub trades_total: usize,
}

/// [`build`] with the strategy package left out of the group key — the setup board reads the
/// same ledger roll-ups by entry path alone (one market a request, no across-market groups).
pub fn build_by_path(
    markets: &[MarketId],
    period: &Period,
    trades: &[TradeInput],
    candidates: &[CandidateInput],
    no_trades: &[NoTradeInput],
    bars: &Bars,
) -> ByPath {
    let inputs = RollUpInputs {
        markets,
        period,
        trades,
        candidates,
        no_trades,
        bars,
    };
    let (built, packages) = roll_up(&inputs, false, false);
    ByPath {
        groups: built.groups.into_iter().zip(packages).collect(),
        totals: built.totals,
        trades_total: built.trades_total,
    }
}

/// What [`roll_up`] reads.
struct RollUpInputs<'i> {
    markets: &'i [MarketId],
    period: &'i Period,
    trades: &'i [TradeInput],
    candidates: &'i [CandidateInput],
    no_trades: &'i [NoTradeInput],
    bars: &'i Bars,
}

/// [`build`]'s roll-ups; `by_strategy` = the package is part of a group's key. The second part
/// lists, per group in `Built::groups` order, the packages its rows came from.
fn roll_up(
    inputs: &RollUpInputs<'_>,
    combined: bool,
    by_strategy: bool,
) -> (Built, Vec<Vec<String>>) {
    let RollUpInputs {
        markets,
        period,
        trades,
        candidates,
        no_trades,
        bars,
    } = *inputs;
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
    let mut packages: BTreeMap<Key, BTreeSet<&str>> = BTreeMap::new();
    for m in &measured {
        for (map, key) in keys(m.market, &m.strategy_id, &m.path, combined, by_strategy) {
            if map == 0 {
                packages
                    .entry(key.clone())
                    .or_default()
                    .insert(m.strategy_id.as_str());
            }
            let g = pick(&mut groups, &mut totals, &mut across, map, key, &m.path);
            g.trades.push(m);
        }
    }
    for c in &cands {
        for (map, key) in keys(c.market, &c.strategy_id, &c.path, combined, by_strategy) {
            if map == 0 {
                packages
                    .entry(key.clone())
                    .or_default()
                    .insert(c.strategy_id.as_str());
            }
            let g = pick(&mut groups, &mut totals, &mut across, map, key, &c.path);
            g.candidates.push(c);
        }
    }
    for r in &refusals {
        for (map, key) in keys(r.market, &r.strategy_id, &r.path, combined, by_strategy) {
            if map == 0 {
                packages
                    .entry(key.clone())
                    .or_default()
                    .insert(r.strategy_id.as_str());
            }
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
    let group_packages = groups
        .keys()
        .map(|k| {
            packages
                .get(k)
                .map(|set| set.iter().map(|s| (*s).to_string()).collect())
                .unwrap_or_default()
        })
        .collect();
    let built = Built {
        groups: groups.iter().map(|(k, g)| group_json(k, g)).collect(),
        combined: combined.then(|| across.iter().map(|(k, g)| group_json(k, g)).collect()),
        totals: totals.iter().map(|(k, g)| group_json(k, g)).collect(),
        trades: rows
            .into_iter()
            .take(TRADE_CAP)
            .map(|m| m.row.clone())
            .collect(),
        trades_total,
    };
    (built, group_packages)
}

/// Which map a key lands in: 0 = market × strategy × path (× path alone when not
/// `by_strategy`), 1 = a total, 2 = across markets.
fn keys(
    market: MarketId,
    strategy: &str,
    path: &EntryPath,
    combined: bool,
    by_strategy: bool,
) -> Vec<(u8, Key)> {
    let strategy = if by_strategy {
        strategy.to_string()
    } else {
        String::new()
    };
    let mut out = vec![
        (
            0,
            (Some(market.code()), strategy.clone(), path.code.clone()),
        ),
        (1, (Some(market.code()), String::new(), String::new())),
    ];
    if combined {
        out.push((2, (None, strategy, path.code.clone())));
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
        // FLOW-1018 §1-7 '프로필' (T1, G2 safety re-check 10-18): the strong-band take-profits,
        // the day surge's third and the TP1 line's sale are profit exits, measured and followed
        // as take-profits — never UNKNOWN (which would leave them out of the setup board).
        for (cause, class, code) in [
            (
                "EXIT_BAND_REJECT_TAKE_PROFIT",
                ExitClass::BandRejectTakeProfit,
                "BAND_REJECT_TAKE_PROFIT",
            ),
            (
                "EXIT_BAND_UNCLEAR_HALF",
                ExitClass::BandUnclearHalf,
                "BAND_UNCLEAR_HALF",
            ),
            (
                "EXIT_DAY_SURGE_PART",
                ExitClass::DaySurgePart,
                "DAY_SURGE_PART",
            ),
            ("PM_TP1_LINE_SELL", ExitClass::Tp1LineSell, "TP1_LINE_SELL"),
            (
                "PM_TP2_TAKE_PROFIT",
                ExitClass::TakeProfit2,
                "TAKE_PROFIT_2",
            ),
            ("TP1_GUARD_STOP", ExitClass::ProfitStop, "PROFIT_STOP"),
        ] {
            let got = classify(Some(cause), &[], first, raised, None);
            assert_eq!(got, class, "{cause}");
            assert_eq!((got.code(), got.family()), (code, "PROFIT"), "{cause}");
            assert!(
                got.eligible() && got.after_take() && !got.after_stop(),
                "{cause}"
            );
        }
        assert_eq!(
            ExitClass::ALL
                .iter()
                .filter(|c| c.family() == "PROFIT")
                .count(),
            10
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
