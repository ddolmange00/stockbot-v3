//! `ui.runtime_pnl.v1` — `GET /api/v1/runtime/pnl?market=KR|US[&account=paper|toss]`: the
//! account's profit and loss by session, ISO week, month and year, and the closes it is read
//! from, for the desk's portfolio P&L screen. Read on request (no tick model). Display only:
//! nothing here is an input to selection, entry or sizing.
//!
//! One `basis` per answer (`paper` broker-derived, `toss` the Toss samples), and one
//! `close_basis` per day, always stated (`close_basis_text` in the owner's words) — a paper
//! series may hold broker-recorded and restored closes side by side (정민님 10-27 "과거기록
//! 남은거 있지 않냐 모의투자 내역보면 알텐데"), both read from the broker, never the runner's book:
//!
//! | `account` | `close_basis` | closes | provisional today |
//! |---|---|---|---|
//! | `paper` (default) | `BROKER_ACCOUNT_DAY` | `runtime.sqlite` `account_day` of the market's paper account ([`day_records::account_day`], one row per session: the broker's 총평가금액 of its first complete read after the close; US the broker's dollar pieces added, the basis in `source`) — kept wherever the session has one | `BROKER_BALANCE_NOW`: the broker book's total now ([`super::broker_book::block_in`]: KR `tot_evlu_amt`, US the same dollar pieces) |
//! | `paper` | `RESTORED_FROM_BROKER_FILLS` | a session after the baseline session without a row: restored ([`restore`]) from the broker's fills since the opening ([`BrokerFill`]: a named fill's shares at the price the ledger replays it at; an order the broker's daily-order rows counted — its unnamed steps — at the rows' cumulative × average, `execution::unnamed_order_totals`) — opening deposit − buys + sells − fees through the session, plus the shares held at its close × **that session's** lake `D1` close (the highest knowable revision of that day; its source, revision and availability in `restored.prices[]`) | — |
//! | `toss` | `TOSS_PNL_SAMPLE` | the published `ui.account.v1` market curve (`curve.markets.<M>.points`: the Toss follow-up's daily sample of that market's NAV, its currency, per KST day) | the curve's `LIVE_SNAPSHOT` point |
//!
//! The runner's own NAV (`runtime_nav_point`) is never read: it is the runner's book, not the
//! broker's, so its `runtime_nav_restatement` corrections (generation 30) have no place here.
//!
//! Restored fees (`fees_restored`, and a restored day's `fees`) are the account's cost schedule
//! (`PAPER_COST_SCHEDULE`, the version in `fees_restored_schedule`: KR the contest's commission
//! and the sell tax, US KIS 모의 해외's `[U]` rates) on each fill's broker price and shares — the
//! schedule execd books the account's named fills with. KIS 모의 states no fee of its own (KR
//! 금일제비용 reads 0, US has no field), and an unnamed step's ledger fee is the plan's budget,
//! not a fee, so neither is read. A missing input (no close for a held name, an order whose rows
//! state no average, a fill without a date, no schedule) leaves the session blank with its
//! `DESK_PNL_RESTORE_*` reason; nothing is filled in. Stored rows are never written.
//!
//! | value | source | arithmetic here |
//! |---|---|---|
//! | `baseline` | `<state>/paper_account_openings.jsonl` (`PAPER_ACCOUNT_OPENINGS_FILE`, the account's last record): the deposit the ledger opened on, its instant; `session` = the last session completed at that instant, whose close the baseline stands for | none |
//! | `days[].close_total` | `account_day.total_eval_raw` at its scale, `close_read_at` = `as_of_ns`, `close_source` = `source` (the broker answer, or the US basis) — the row as stored, never patched (KR 10-26 keeps the fees of its 20:51 read); a close with a correction (`account_day_restatement`, generation 31) is the newest correction's total, with `close_restated` true, the recorded row in `original` and the correction's words in `restatement` ([`restated_point`]) | none |
//! | `days[].change` | that close and the previous session's (the baseline for the session after the baseline session) | difference, and ÷ the previous × 100 at two places, half away from zero |
//! | `days[].realized` | the runner's lot ledger replayed one event at a time (`execution::realized_by_fill`: each SELL's realized P&L net of fees, plus later `LOT_FEE` restatements of its fee; `FILL_PRICE` restatements are already the price it replays at), every lot event of the account — named fills and unnamed steps alike — dated by [`super::portfolio::fill_instants`] (`BROKER_FILL`: execd's fill notice; `EXECD_SEEN`: when execd observed the broker's order row that counted an unnamed step) | Σ of the sells dated that session at or after the opening |
//! | `days[].fees` | `account_day.fees_raw` (KR 금일제비용, tax included; US the broker states none); a restored day the schedule's Σ over its fills | none / Σ |
//! | `days[].fees_restored` · `restored` | every paper session after the baseline session: [`restore`]'s fees of the session's fills, and its whole restoration (`total`, `cash`, `holdings_value`, `fill_count`, `fills_through`, `prices[]`) — beside a broker row too, so the two can be compared | [`restore`] |
//! | `days[].fees_runner_accrued` | the replayed lots' fee of each fill dated that session (`RUNNER_ACCRUED`, the ledger's own schedule): the allocation's as booked plus its `LOT_FEE` restatements' change ([`super::portfolio::ledger`]) — the fee the ledger's cash and realized P&L hold | Σ |
//! | `days[].unrealized_change` | `change` and `realized` | `change − realized` (`DERIVED`: a broker close difference less the runner's realized) |
//! | `periods` · `months[]` · `curve` | the closes above | the change between the endpoint closes; realized Σ over the period's sessions |
//! | `trade_stats.trades[]` | the same replay lot by lot (`execution::LotRealized`: each lot's own `reduce_lot` result and the pin it was opened under), dated as `days[].realized` | Σ per sale (below) |
//! | `trade_stats.trades[].setup` | `runtime.sqlite` `candidate_day` (`setup`, kept for every session — `prune_before` deletes gate and alert rows only) of the lot's instrument under its pin's `strategy@version`, the newest session at or before the session of the fill that opened the lot | none |
//! | `trade_stats.periods.<id>` | `trades[]` of the period's sessions (the same five periods, first days and opening cut as `periods`), and the period's day closes | the tallies and the drawdown below |
//!
//! **Trade statistics** (수익 시안 B 매매 일지형, DESK-1101 §5-6 — 정민님 09-27 "어느 전략·관리가
//! 나빴는지"):
//! - One **sale** (매도 1건) = what one lot sold on one sell order (`sell_order_key`: the broker's
//!   partial fills of the order summed — the unit `days[].realized_sells` counts, 정민님 10-29) in
//!   one session. Two orders on the same lot the same day are two sales; one order that sold two
//!   lots is two sales, each with its own lot's attribution.
//! - A sale's `realized` is net of fees and taxes — the ledger's allocated fees, with the later
//!   `LOT_FEE` restatements of its fee. Its `result` is the account answer's per-fill `outcome`
//!   rule ([`super::fill_pnl::SaleOutcome`], 정민님 2026-11-03 "tp1근처면 익절 평단 근처면 본절"):
//!   against the cost it closed (`basis`), it **wins** (`WIN` = 익절) above + the market's
//!   break-even band ([`super::fill_pnl::breakeven_band_bp`]: KR 0.5 % · US 0.8 %), **loses**
//!   (`LOSS` = 손절) below − the band, and is **even** (`EVEN` = 본절) within it, counted in
//!   `sales` and in neither. `win_rate` = wins ÷ sales × 100; `avg_win` = Σ wins ÷
//!   wins, `avg_loss` = Σ losses ÷ losses, `avg` = Σ ÷ sales (at the money's scale, half away from
//!   zero); `payoff` (손익비) = avg_win ÷ |avg_loss| = Σ wins × losses ÷ (|Σ losses| × wins), two
//!   places — blank with its code, never infinite, when a side has no sale. A small sample still
//!   states its values, with `sales` beside them.
//! - **Max drawdown** = over the period's day closes (`days[]`, today's provisional value
//!   included and said so), starting from the close the period's change starts from: the deepest
//!   fall of a close below the highest close before it, as an amount and as a percent of that
//!   peak. A session without a value is skipped and counted (`sessions_unvalued`, the first one's
//!   reason) — nothing is filled in. A Toss curve carries deposits and withdrawals, so it states
//!   none.
//! - `by_strategy` groups the sales by the pin's managing strategy (its versions listed),
//!   `by_setup` by the setup code; a sale whose setup does not read is grouped by its reason —
//!   a person's lot (`DESK_PNL_SETUP_HUMAN_LOT`), an opening fill without an instant
//!   (`DESK_PNL_SETUP_OPEN_UNDATED`), no `candidate_day` row up to the opening session
//!   (`DESK_PNL_SETUP_NO_CARD`), the table unreadable (`DESK_PNL_SETUP_UNREAD`) — with its count.
//! - The lots of a sell must add up to it; a sell whose lots do not is a contract fault and blanks
//!   the statistics.
//!
//! A blank is `null` with its reason — the registry's `DESK_PNL_*` code in `cause` and
//! `reason_code` (`CODE{arg=value}`) — never 0: a session the account has no row of
//! (`DESK_PNL_NO_DAY_ROW`, `DESK_PNL_BEFORE_RECORDING` before its first row), a period whose
//! endpoint close is missing (the same code, naming that session), a fill without an instant.
//! Each market in its own currency; nothing is converted.
//!
//! A US session that has closed but has no row yet — the runner takes a KIS 모의 US close only
//! after KIS's KST-morning batch (`composition::lot_notes`, 07:45 KST at the earliest) — stays
//! today's provisional point (`BROKER_BALANCE_NOW`) with its cause beside it:
//! `provisional_reason` (`DESK_PNL_US_SETTLE_PENDING`, the day row and `today`) and
//! `to_provisional_reason` (a period or month ending on it). Before the batch that value may
//! leave out the cash the session's expired and cancelled buys held.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use chrono::{Datelike, NaiveDate};
use serde_json::{Map, Value, json};
use stock_data::calendar::MarketCalendar;
use stock_domain::instrument::InstrumentId;
use stock_domain::market::MarketId;
use stock_domain::sqlite::day_records::{self, AccountDay, AccountDayRestatement};

use super::fill_pnl::SaleOutcome;
use super::portfolio::{self, FillInstant};
use super::portfolio_risk::sessions_at;
use super::read::Defect;
use super::{Answer, Refused, at_ns, check_market, local_date, open_all, sql_refused};
use crate::legacy_import::SourceStatus;
use crate::surface_http::analysis::chart;
use crate::surface_http::blank;
use crate::surface_http::briefing::NameIndex;
use crate::surface_http::envelope::SourceFile;
use crate::surface_http::materializer::{Model, Store};

/// `ui.runtime_pnl.v1`.
pub const RUNTIME_PNL: &str = "ui.runtime_pnl.v1";
/// The registry owner of this model's reasons.
const OWNER: &str = "desk";
/// Every reason code this model states (each pinned by a unit test against the registry).
pub const REASON_CODES: [&str; 35] = [
    "DESK_PNL_NO_DAY_ROW",
    "DESK_PNL_US_SETTLE_PENDING",
    "DESK_PNL_US_ESTIMATED_FLOWS",
    "DESK_PNL_BEFORE_RECORDING",
    "DESK_PNL_NO_BROKER_TOTAL",
    "DESK_PNL_BROKER_READ_STALE",
    "DESK_PNL_NO_BASELINE",
    "DESK_PNL_BASELINE_SESSION",
    "DESK_PNL_BROKER_FEES_NOT_STATED",
    "DESK_PNL_REALIZED_UNDATED",
    "DESK_PNL_REALIZED_REPLAY_REFUSED",
    "DESK_PNL_NO_CALENDAR",
    "DESK_PNL_NO_ACCOUNT",
    "DESK_PNL_FIRST_SAMPLE",
    "DESK_PNL_TOSS_NO_VALUE",
    "DESK_PNL_TOSS_REALIZED_NOT_PUBLISHED",
    "DESK_PNL_TOSS_FEES_NOT_PUBLISHED",
    "DESK_PNL_TOSS_NOT_PUBLISHED",
    "DESK_PNL_RESTORE_NO_CLOSE",
    "DESK_PNL_RESTORE_NO_FILL_PRICE",
    "DESK_PNL_RESTORE_ORDER_TWO_SESSIONS",
    "DESK_PNL_RESTORE_FILL_UNDATED",
    "DESK_PNL_RESTORE_SHORT_HOLDING",
    "DESK_PNL_RESTORE_NO_FEE_SCHEDULE",
    "DESK_PNL_RESTORE_NO_LAKE",
    "DESK_PNL_RESTORE_FILLS_UNREAD",
    "DESK_PNL_SETUP_HUMAN_LOT",
    "DESK_PNL_SETUP_OPEN_UNDATED",
    "DESK_PNL_SETUP_NO_CARD",
    "DESK_PNL_SETUP_UNREAD",
    "DESK_PNL_STATS_NO_SALES",
    "DESK_PNL_STATS_NO_WIN",
    "DESK_PNL_STATS_NO_LOSS",
    "DESK_PNL_DRAWDOWN_NO_CLOSE",
    "DESK_PNL_DRAWDOWN_FLOWS_MIXED",
];

const LOTS: &str = "runtime.sqlite execution_lot_events";

/// `close_basis` of a session close the broker recorded (`account_day`).
pub const BROKER_ACCOUNT_DAY: &str = "BROKER_ACCOUNT_DAY";
/// `close_basis` of a session close restored from the broker's fills and that session's closes.
pub const RESTORED_FROM_BROKER_FILLS: &str = "RESTORED_FROM_BROKER_FILLS";
/// `close_basis` of today's value before its close is recorded: the broker's balance now.
pub const BROKER_BALANCE_NOW: &str = "BROKER_BALANCE_NOW";
/// `close_basis` of a Toss sample day.
pub const TOSS_PNL_SAMPLE: &str = "TOSS_PNL_SAMPLE";
/// `fees_restored_basis`: the account's cost schedule on the broker's price and shares.
pub const PAPER_COST_SCHEDULE: &str = "PAPER_COST_SCHEDULE";

/// The owner's words for a `close_basis`.
pub fn basis_text(basis: &str) -> &'static str {
    match basis {
        BROKER_ACCOUNT_DAY => "증권사 마감 잔고 기록",
        RESTORED_FROM_BROKER_FILLS => "증권사 체결 내역과 그날 종가로 복원",
        BROKER_BALANCE_NOW => "증권사 잔고 지금 값(마감 전 잠정)",
        TOSS_PNL_SAMPLE => "토스 계좌 일별 표본",
        _ => "",
    }
}

// ── reasons ─────────────────────────────────────────────────────────────────

/// The text form `CODE` / `CODE{a=1,b=2}`.
fn text_form(code: &str, args: &[(&str, String)]) -> String {
    if args.is_empty() {
        return code.to_string();
    }
    let body: Vec<String> = args.iter().map(|(k, v)| format!("{k}={v}")).collect();
    format!("{code}{{{}}}", body.join(","))
}

/// The blank reason of registry code `code` with `args` (and the producer's `detail`): the kind
/// follows the registry row (a data gap or an unjudged input is `NOT_READY`, a fault
/// `UNJUDGEABLE`, a record `NOT_APPLICABLE`), `text` is the row's sentence with its arguments,
/// `cause` the reason (`{owner, code, args}`) and `reason_code` its text form.
pub(super) fn why(code: &str, args: &[(&str, String)], detail: Option<&str>) -> Value {
    let form = text_form(code, args);
    let parsed = stock_reasons::Owner::from_id(OWNER)
        .and_then(|owner| stock_reasons::ReasonRef::parse_text(owner, &form));
    let Some(reason) = parsed else {
        return blank::unjudgeable(
            format!("사유 사전에 없는 손익 사유 {form}"),
            "stock-reasons desk",
            "미등록 코드",
        );
    };
    let mut words = reason.reason.ko().to_string();
    for (name, value) in args {
        words = words.replace(&format!("{{{name}}}"), value);
    }
    if let Some(detail) = detail.filter(|d| !d.trim().is_empty()) {
        words = format!("{words} — {detail}");
    }
    let mut out = match reason.reason.kind() {
        stock_reasons::Kind::DataGap | stock_reasons::Kind::Unjudged => {
            blank::not_ready(words, None, None, "")
        }
        stock_reasons::Kind::Fault => blank::unjudgeable(words, LOTS, "계약 위반"),
        _ => blank::not_applicable(words),
    };
    if let Value::Object(map) = &mut out {
        map.insert(
            "cause".into(),
            serde_json::to_value(&reason).unwrap_or(Value::Null),
        );
        map.insert("reason_code".into(), json!(form));
    }
    out
}

fn ymd(day: NaiveDate) -> String {
    day.format("%Y-%m-%d").to_string()
}

// ── exact money ─────────────────────────────────────────────────────────────

/// An exact amount `raw × 10^-scale`; sums and differences at the wider scale.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Amt {
    /// The digits.
    pub raw: i128,
    /// Places.
    pub scale: u8,
}

impl Amt {
    /// `raw × 10^-scale`.
    pub fn new(raw: i128, scale: u8) -> Amt {
        Amt { raw, scale }
    }

    fn at(self, scale: u8) -> Option<i128> {
        self.raw
            .checked_mul(10_i128.checked_pow(u32::from(scale.checked_sub(self.scale)?))?)
    }

    fn add(self, other: Amt) -> Option<Amt> {
        let scale = self.scale.max(other.scale);
        Some(Amt::new(
            self.at(scale)?.checked_add(other.at(scale)?)?,
            scale,
        ))
    }

    fn sub(self, other: Amt) -> Option<Amt> {
        let scale = self.scale.max(other.scale);
        Some(Amt::new(
            self.at(scale)?.checked_sub(other.at(scale)?)?,
            scale,
        ))
    }

    /// `self + other` at the wider scale; `None` past the integer range (the account `pnl` block's
    /// sums, `super::account_pnl`).
    pub fn plus(self, other: Amt) -> Option<Amt> {
        self.add(other)
    }

    /// `self − other` at the wider scale; `None` past the integer range.
    pub fn minus(self, other: Amt) -> Option<Amt> {
        self.sub(other)
    }

    /// The decimal text.
    pub fn text(self) -> String {
        portfolio::decimal128(self.raw, self.scale)
    }

    /// A plain decimal (`-12.340`), at most 18 places.
    pub fn parse(text: &str) -> Option<Amt> {
        let (negative, body) = match text.trim().strip_prefix('-') {
            Some(body) => (true, body),
            None => (false, text.trim()),
        };
        let (whole, fraction) = body.split_once('.').unwrap_or((body, ""));
        if whole.is_empty()
            || fraction.len() > 18
            || !whole.bytes().all(|b| b.is_ascii_digit())
            || !fraction.bytes().all(|b| b.is_ascii_digit())
        {
            return None;
        }
        let raw: i128 = format!("{whole}{fraction}").parse().ok()?;
        Some(Amt::new(
            if negative { -raw } else { raw },
            u8::try_from(fraction.len()).ok()?,
        ))
    }
}

/// `change ÷ base × 100` at two places, half away from zero ([`super::fill_pnl::pct`]).
pub(super) fn pct_of(change: Amt, base: Amt) -> Option<String> {
    let scale = change.scale.max(base.scale);
    super::fill_pnl::pct(change.at(scale)?, base.at(scale)?)
}

fn amt_value(amount: &Result<Amt, Value>) -> Value {
    amount
        .as_ref()
        .map_or(Value::Null, |amount| json!(amount.text()))
}

fn sum_all<'a>(items: impl IntoIterator<Item = &'a Result<Amt, Value>>) -> Result<Amt, Value> {
    let mut total = Amt::new(0, 0);
    for item in items {
        total = total
            .add(*item.as_ref().map_err(Clone::clone)?)
            .ok_or_else(|| blank::unjudgeable("합계가 정수 범위를 넘음", "손익 합계", "범위 밖"))?;
    }
    Ok(total)
}

fn diff(to: &Result<Amt, Value>, from: &Result<Amt, Value>) -> Result<Amt, Value> {
    let (to, from) = (
        to.as_ref().map_err(Clone::clone)?,
        from.as_ref().map_err(Clone::clone)?,
    );
    to.sub(*from)
        .ok_or_else(|| blank::unjudgeable("차이가 정수 범위를 넘음", "손익 차이", "범위 밖"))
}

// ── the series ──────────────────────────────────────────────────────────────

/// One point of the series: a session's close (or a sample day's value), or today's
/// provisional value.
#[derive(Clone, Debug)]
pub struct Point {
    /// The session (paper) or the sample's day (Toss).
    pub date: NaiveDate,
    /// The value, or why there is none.
    pub value: Result<Amt, Value>,
    /// Today's value before its close is recorded.
    pub provisional: bool,
    /// Where the value came from (the broker answer / the US basis / the sample's basis).
    pub source: Value,
    /// When the value was read (RFC 3339), when known.
    pub read_at: Value,
    /// The broker's fees of the day.
    pub fees: Result<Amt, Value>,
    /// What `fees` is.
    pub fees_basis: Value,
    /// What the value is (`BROKER_ACCOUNT_DAY` · `RESTORED_FROM_BROKER_FILLS` ·
    /// `BROKER_BALANCE_NOW` · `TOSS_PNL_SAMPLE`); `None` beside a blank value.
    pub basis: Option<&'static str>,
    /// Keys the day row carries besides (paper: `fees_restored`, `restored`).
    pub extra: Map<String, Value>,
}

/// What a period's first endpoint stands on.
#[derive(Clone, Debug)]
pub enum Start {
    /// The paper account's opening (`baseline`): the close of `session`.
    Baseline {
        /// The opening deposit.
        amount: Amt,
        /// The last session completed at the opening.
        session: NaiveDate,
    },
    /// The series' first valued point (Toss: no opening record).
    FirstSample,
}

/// The realized P&L the series reads.
#[derive(Clone, Debug)]
pub enum Realized {
    /// Per date: Σ of the sells dated that day, their count.
    ByDate(BTreeMap<NaiveDate, (Amt, usize)>),
    /// Why there is none per day (each day and period blank with it).
    Blank(Value),
}

/// A series and how its periods read it.
#[derive(Clone, Debug)]
pub struct Series {
    /// Oldest first; the last may be provisional.
    pub points: Vec<Point>,
    /// The first endpoint's rule.
    pub start: Start,
    /// Realized P&L.
    pub realized: Realized,
    /// The runner's accrued fees per date (paper), or why none.
    pub accrued: Result<BTreeMap<NaiveDate, Amt>, Value>,
    /// Today: the last session (or sample day).
    pub today: NaiveDate,
    /// Period realized published as a whole (Toss `realized_block` windows): `name → amount`.
    pub period_realized: Option<BTreeMap<String, Result<Amt, Value>>>,
}

/// An endpoint: its value and what it is.
struct End {
    kind: &'static str,
    date: Option<NaiveDate>,
    value: Result<Amt, Value>,
    provisional: bool,
    basis: Option<&'static str>,
}

impl End {
    /// The first day whose sells a period from this endpoint counts: the baseline session itself
    /// (the fills before the opening are already out), else the period's own first day.
    fn realized_from(&self, start: NaiveDate) -> NaiveDate {
        match (self.kind, self.date) {
            ("BASELINE", Some(session)) => session,
            _ => start,
        }
    }

    fn json(&self, prefix: &str) -> Map<String, Value> {
        let mut map = Map::new();
        map.insert(prefix.into(), json!(self.kind));
        map.insert(format!("{prefix}_session"), json!(self.date.map(ymd)));
        map.insert(format!("{prefix}_total"), amt_value(&self.value));
        if let Err(why) = &self.value {
            map.insert(format!("{prefix}_total_blank_reason"), why.clone());
        }
        map.insert(format!("{prefix}_provisional"), json!(self.provisional));
        map.insert(format!("{prefix}_basis"), json!(self.basis));
        if self.basis.is_none() {
            let why = match &self.value {
                Err(why) => why.clone(),
                Ok(_) => blank::not_applicable("개설 금액 — 마감 값이 아님"),
            };
            map.insert(format!("{prefix}_basis_blank_reason"), why);
        }
        map
    }
}

impl Series {
    /// The endpoint standing before `date`: the last point before it, the baseline when that is
    /// the baseline session or earlier, or (Toss) the first valued point.
    fn before(&self, date: NaiveDate) -> End {
        let last = self.points.iter().rev().find(|p| p.date < date);
        match (&self.start, last) {
            (Start::Baseline { amount, session }, p) if p.is_none_or(|p| p.date <= *session) => {
                End {
                    kind: "BASELINE",
                    date: Some(*session),
                    value: Ok(*amount),
                    provisional: false,
                    basis: None,
                }
            }
            (Start::FirstSample, None) => match self.points.iter().find(|p| p.value.is_ok()) {
                Some(first) => End {
                    kind: "FIRST_SAMPLE",
                    date: Some(first.date),
                    value: first.value.clone(),
                    provisional: first.provisional,
                    basis: first.basis,
                },
                None => End {
                    kind: "FIRST_SAMPLE",
                    date: None,
                    value: Err(why(
                        "DESK_PNL_TOSS_NO_VALUE",
                        &[("date", ymd(date))],
                        Some("값이 있는 표본이 하나도 없음"),
                    )),
                    provisional: false,
                    basis: None,
                },
            },
            (_, Some(p)) => End {
                kind: if p.provisional {
                    "PROVISIONAL"
                } else {
                    "CLOSE"
                },
                date: Some(p.date),
                value: p.value.clone(),
                provisional: p.provisional,
                basis: p.basis,
            },
            (Start::Baseline { .. }, None) => unreachable!("matched above"),
        }
    }

    /// The endpoint at the last point on or before `date`.
    fn at(&self, date: NaiveDate) -> Option<End> {
        self.points
            .iter()
            .rev()
            .find(|p| p.date <= date)
            .map(|p| End {
                kind: if p.provisional {
                    "PROVISIONAL"
                } else {
                    "CLOSE"
                },
                date: Some(p.date),
                value: p.value.clone(),
                provisional: p.provisional,
                basis: p.basis,
            })
    }

    fn baseline_session(&self) -> Option<NaiveDate> {
        match self.start {
            Start::Baseline { session, .. } => Some(session),
            Start::FirstSample => None,
        }
    }

    /// `fees_restored` · `fees_restored_basis` of `points` into `map`: Σ of each day's
    /// restored fees (`fees_restored`, [`restore`]); blank with the first day's reason — naming
    /// that day — when a day has none. Nothing for a Toss series (no fills are read).
    fn put_fees_restored<'p>(
        &self,
        map: &mut Map<String, Value>,
        points: impl IntoIterator<Item = &'p Point>,
    ) {
        if self.period_realized.is_some() {
            return;
        }
        let mut total: Result<Amt, Value> = Ok(Amt::new(0, 0));
        for point in points {
            let day = point
                .extra
                .get("fees_restored")
                .and_then(Value::as_str)
                .and_then(Amt::parse);
            let Some(day) = day else {
                let mut reason = point
                    .extra
                    .get("fees_restored_blank_reason")
                    .cloned()
                    .unwrap_or_else(|| {
                        blank::not_applicable("복원하지 않은 세션 — 개설 기준 세션")
                    });
                let named = format!(
                    "{} 세션의 복원 수수료가 없어 합계를 내지 않음 — {}",
                    ymd(point.date),
                    reason["text"].as_str().unwrap_or("사유 기록 없음")
                );
                if let Value::Object(fields) = &mut reason {
                    fields.insert("text".into(), json!(named));
                } else {
                    reason = blank::not_ready(named, None, None, "");
                }
                total = Err(reason);
                break;
            };
            total = total.and_then(|t| t.add(day).ok_or_else(overflow));
        }
        map.insert("fees_restored".into(), amt_value(&total));
        map.insert("fees_restored_basis".into(), json!(PAPER_COST_SCHEDULE));
        if let Err(why) = &total {
            map.insert("fees_restored_blank_reason".into(), why.clone());
        }
    }

    /// Realized over `[from, to]`.
    fn realized_over(&self, from: NaiveDate, to: NaiveDate) -> (Result<Amt, Value>, usize) {
        match &self.realized {
            Realized::Blank(why) => (Err(why.clone()), 0),
            Realized::ByDate(days) => {
                let mut total = Amt::new(0, 0);
                let mut sells = 0;
                for (amount, count) in days.range(from..=to).map(|(_, v)| v) {
                    match total.add(*amount) {
                        Some(sum) => total = sum,
                        None => {
                            return (
                                Err(blank::unjudgeable(
                                    "실현손익 합계가 정수 범위를 넘음",
                                    LOTS,
                                    "범위 밖",
                                )),
                                0,
                            );
                        }
                    }
                    sells += count;
                }
                (Ok(total), sells)
            }
        }
    }

    fn accrued_over(&self, from: NaiveDate, to: NaiveDate) -> Result<Amt, Value> {
        let days = self.accrued.as_ref().map_err(Clone::clone)?;
        sum_all(
            &days
                .range(from..=to)
                .map(|(_, v)| Ok(*v))
                .collect::<Vec<_>>(),
        )
    }

    fn day_rows(&self) -> Vec<Value> {
        let baseline_session = self.baseline_session();
        self.points
            .iter()
            .enumerate()
            .map(|(index, point)| {
                let change = if baseline_session == Some(point.date) {
                    Err(why(
                        "DESK_PNL_BASELINE_SESSION",
                        &[("session", ymd(point.date))],
                        None,
                    ))
                } else if index == 0 && baseline_session.is_none() {
                    Err(why(
                        "DESK_PNL_FIRST_SAMPLE",
                        &[("date", ymd(point.date))],
                        None,
                    ))
                } else {
                    let from = self.before(point.date);
                    diff(&point.value, &from.value).map(|change| (change, from))
                };
                let (realized, sells) = self.realized_over(point.date, point.date);
                let unrealized = match &change {
                    Ok((change, _)) => diff(&Ok(*change), &realized),
                    Err(why) => Err(why.clone()),
                };
                let mut row = Map::new();
                row.insert("session".into(), json!(ymd(point.date)));
                row.insert("close_total".into(), amt_value(&point.value));
                row.insert("close_read_at".into(), point.read_at.clone());
                row.insert("close_source".into(), point.source.clone());
                row.insert("close_basis".into(), json!(point.basis));
                row.insert(
                    "close_basis_text".into(),
                    json!(point.basis.map(basis_text)),
                );
                row.insert("provisional".into(), json!(point.provisional));
                match &change {
                    Ok((change, from)) => {
                        row.insert("change".into(), json!(change.text()));
                        let pct = from
                            .value
                            .as_ref()
                            .ok()
                            .and_then(|base| pct_of(*change, *base));
                        row.insert("change_pct".into(), json!(pct));
                        if pct.is_none() {
                            row.insert(
                                "change_pct_blank_reason".into(),
                                blank::not_applicable("앞 종가가 0 이하 — 등락률을 내지 않음"),
                            );
                        }
                        row.insert("change_from".into(), json!(from.kind));
                        row.insert("change_from_session".into(), json!(from.date.map(ymd)));
                    }
                    Err(why) => {
                        for key in ["change", "change_pct", "change_from", "change_from_session"] {
                            row.insert(key.into(), Value::Null);
                            row.insert(format!("{key}_blank_reason"), why.clone());
                        }
                    }
                }
                row.insert("realized".into(), amt_value(&realized));
                row.insert("realized_sells".into(), json!(sells));
                if let Err(why) = &realized {
                    row.insert("realized_blank_reason".into(), why.clone());
                    row.insert("realized_sells_blank_reason".into(), why.clone());
                }
                row.insert("fees".into(), amt_value(&point.fees));
                row.insert("fees_basis".into(), point.fees_basis.clone());
                if let Err(why) = &point.fees {
                    row.insert("fees_blank_reason".into(), why.clone());
                }
                let accrued = self.accrued_over(point.date, point.date);
                row.insert("fees_runner_accrued".into(), amt_value(&accrued));
                if let Err(why) = &accrued {
                    row.insert("fees_runner_accrued_blank_reason".into(), why.clone());
                }
                row.insert("unrealized_change".into(), amt_value(&unrealized));
                row.insert("unrealized_change_basis".into(), json!("DERIVED"));
                if let Err(why) = &unrealized {
                    row.insert("unrealized_change_blank_reason".into(), why.clone());
                }
                if let Err(why) = &point.value {
                    row.insert("close_total_blank_reason".into(), why.clone());
                    row.insert("blank_reason".into(), why.clone());
                }
                row.extend(point.extra.clone());
                let mut row = Value::Object(row);
                blank::reason_nulls(&mut row, |key| point_blank(point, key));
                row
            })
            .collect()
    }

    /// The endpoint a period from `start` (its first day) changes from: the opening for
    /// `since_opening`, else the last close before `start`.
    fn period_from(&self, name: &str, start: NaiveDate) -> End {
        if name == "since_opening" {
            match &self.start {
                Start::Baseline { amount, session } => End {
                    kind: "BASELINE",
                    date: Some(*session),
                    value: Ok(*amount),
                    provisional: false,
                    basis: None,
                },
                Start::FirstSample => self.before(NaiveDate::MIN),
            }
        } else {
            self.before(start)
        }
    }

    /// A period from `start` (its first day) through today.
    fn period(&self, name: &str, start: NaiveDate) -> Value {
        let from = self.period_from(name, start);
        let to = self.at(self.today).unwrap_or_else(|| End {
            kind: "CLOSE",
            date: None,
            value: Err(blank::not_ready("기간 끝 값이 아직 없음", None, None, "")),
            provisional: false,
            basis: None,
        });
        let realized = match self.period_realized.as_ref().map(|by| by.get(name)) {
            Some(Some(amount)) => (amount.clone(), None),
            Some(None) => (
                Err(why("DESK_PNL_TOSS_REALIZED_NOT_PUBLISHED", &[], None)),
                None,
            ),
            None => {
                let (amount, sells) = self.realized_over(from.realized_from(start), self.today);
                (amount, Some(sells))
            }
        };
        let change = diff(&to.value, &from.value);
        let mut map = Map::new();
        map.insert("start".into(), json!(ymd(start)));
        map.extend(from.json("from"));
        map.extend(to.json("to"));
        if let Some(reason) = self
            .points
            .iter()
            .rev()
            .find(|p| p.date <= self.today)
            .and_then(provisional_reason)
        {
            map.insert("to_provisional_reason".into(), reason);
        }
        map.insert("change".into(), amt_value(&change));
        let pct = change
            .as_ref()
            .ok()
            .zip(from.value.as_ref().ok())
            .and_then(|(c, b)| pct_of(*c, *b));
        map.insert("change_pct".into(), json!(pct));
        match &change {
            Err(why) => {
                map.insert("change_blank_reason".into(), why.clone());
                map.insert("change_pct_blank_reason".into(), why.clone());
            }
            Ok(_) if pct.is_none() => {
                map.insert(
                    "change_pct_blank_reason".into(),
                    blank::not_applicable("시작 값이 0 이하 — 등락률을 내지 않음"),
                );
            }
            Ok(_) => {}
        }
        map.insert("realized".into(), amt_value(&realized.0));
        if let Some(sells) = realized.1 {
            map.insert("realized_sells".into(), json!(sells));
        }
        if let Err(why) = &realized.0 {
            map.insert("realized_blank_reason".into(), why.clone());
            map.insert("realized_sells_blank_reason".into(), why.clone());
        }
        let unrealized = change
            .as_ref()
            .map_err(Clone::clone)
            .and_then(|c| diff(&Ok(*c), &realized.0));
        map.insert("unrealized_change".into(), amt_value(&unrealized));
        if let Err(why) = &unrealized {
            map.insert("unrealized_change_blank_reason".into(), why.clone());
        }
        // The period's own sessions: from its first day (the baseline session's fills are
        // before the opening) through today.
        let baseline = self.baseline_session();
        self.put_fees_restored(
            &mut map,
            self.points
                .iter()
                .filter(|p| p.date >= start && p.date <= self.today && Some(p.date) != baseline),
        );
        Value::Object(map)
    }

    /// The five periods and their first days: today, the ISO week (Monday), the month, the year,
    /// since the opening (the baseline session, else the first point).
    fn period_starts(&self) -> [(&'static str, NaiveDate); 5] {
        let today = self.today;
        let monday =
            today - chrono::Duration::days(i64::from(today.weekday().num_days_from_monday()));
        let month = today.with_day(1).unwrap_or(today);
        let year = NaiveDate::from_ymd_opt(today.year(), 1, 1).unwrap_or(today);
        let opening = self
            .baseline_session()
            .or_else(|| self.points.first().map(|p| p.date))
            .unwrap_or(today);
        [
            ("today", today),
            ("week", monday),
            ("month", month),
            ("year", year),
            ("since_opening", opening),
        ]
    }

    fn periods(&self) -> Value {
        let mut map = Map::new();
        for (name, start) in self.period_starts() {
            map.insert(name.into(), self.period(name, start));
        }
        Value::Object(map)
    }

    /// The points grouped by `key` (ISO week / month): the last point of each group.
    fn grouped<K: Ord + Copy>(&self, key: impl Fn(NaiveDate) -> K) -> Vec<(K, Vec<&Point>)> {
        let mut groups: BTreeMap<K, Vec<&Point>> = BTreeMap::new();
        let baseline = self.baseline_session();
        for point in &self.points {
            if baseline == Some(point.date) {
                continue;
            }
            groups.entry(key(point.date)).or_default().push(point);
        }
        groups.into_iter().collect()
    }

    fn curve_point(point: &Point, first: NaiveDate, group: &[&Point]) -> Value {
        let mut map = Map::new();
        map.insert("from".into(), json!(ymd(first)));
        map.insert("session".into(), json!(ymd(point.date)));
        map.insert("value".into(), amt_value(&point.value));
        if let Err(why) = &point.value {
            map.insert("value_blank_reason".into(), why.clone());
        }
        map.insert("provisional".into(), json!(point.provisional));
        map.insert("close_basis".into(), json!(point.basis));
        if let Err(why) = &point.value {
            map.insert("close_basis_blank_reason".into(), why.clone());
        }
        map.insert("sessions".into(), json!(group.len()));
        map.insert(
            "sessions_with_record".into(),
            json!(
                group
                    .iter()
                    .filter(|p| p.value.is_ok() && !p.provisional)
                    .count()
            ),
        );
        map.insert("sessions_restored".into(), json!(restored_count(group)));
        Value::Object(map)
    }

    fn curve(&self) -> Value {
        let day: Vec<Value> = self
            .points
            .iter()
            .map(|p| Self::curve_point(p, p.date, std::slice::from_ref(&p)))
            .collect();
        let week: Vec<Value> = self
            .grouped(|d| {
                let w = d.iso_week();
                (w.year(), w.week())
            })
            .into_iter()
            .filter_map(|(_, group)| {
                let last = group.last()?;
                Some(Self::curve_point(last, group[0].date, &group))
            })
            .collect();
        let month: Vec<Value> = self
            .grouped(|d| (d.year(), d.month()))
            .into_iter()
            .filter_map(|(_, group)| {
                let last = group.last()?;
                Some(Self::curve_point(last, group[0].date, &group))
            })
            .collect();
        let start = match &self.start {
            Start::Baseline { amount, session } => {
                json!({"kind": "BASELINE", "session": ymd(*session), "value": amount.text()})
            }
            Start::FirstSample => {
                json!({"kind": "FIRST_SAMPLE", "session": null, "value": null,
                       "session_blank_reason": blank::not_applicable("토스 계좌는 개설 기록이 없음 — 기간 시작은 첫 표본"),
                       "value_blank_reason": blank::not_applicable("토스 계좌는 개설 기록이 없음 — 기간 시작은 첫 표본")})
            }
        };
        json!({"start": start, "day": day, "week": week, "month": month})
    }

    fn months(&self) -> Vec<Value> {
        self.grouped(|d| (d.year(), d.month()))
            .into_iter()
            .map(|((year, month), group)| {
                let first_day = NaiveDate::from_ymd_opt(year, month, 1).unwrap_or(group[0].date);
                let from = self.before(first_day);
                let last = group[group.len() - 1];
                let to = End {
                    kind: if last.provisional {
                        "PROVISIONAL"
                    } else {
                        "CLOSE"
                    },
                    date: Some(last.date),
                    value: last.value.clone(),
                    provisional: last.provisional,
                    basis: last.basis,
                };
                let change = diff(&to.value, &from.value);
                let this_month = (year, month) == (self.today.year(), self.today.month());
                let realized = match &self.period_realized {
                    Some(by) => match by.get("month") {
                        Some(amount) if this_month => amount.clone(),
                        _ => Err(why("DESK_PNL_TOSS_REALIZED_NOT_PUBLISHED", &[], None)),
                    },
                    None => {
                        self.realized_over(from.realized_from(first_day), last.date)
                            .0
                    }
                };
                let fees = sum_all(group.iter().map(|p| &p.fees));
                let accrued = self.accrued_over(from.realized_from(first_day), last.date);
                let unrealized = change
                    .as_ref()
                    .map_err(Clone::clone)
                    .and_then(|c| diff(&Ok(*c), &realized));
                let pct = change
                    .as_ref()
                    .ok()
                    .zip(from.value.as_ref().ok())
                    .and_then(|(c, b)| pct_of(*c, *b));
                let mut map = Map::new();
                map.insert("month".into(), json!(format!("{year:04}-{month:02}")));
                map.extend(from.json("from"));
                map.extend(to.json("to"));
                if let Some(reason) = provisional_reason(last) {
                    map.insert("to_provisional_reason".into(), reason);
                }
                map.insert("change".into(), amt_value(&change));
                map.insert("pct".into(), json!(pct));
                match &change {
                    Err(why) => {
                        map.insert("change_blank_reason".into(), why.clone());
                        map.insert("pct_blank_reason".into(), why.clone());
                    }
                    Ok(_) if pct.is_none() => {
                        map.insert(
                            "pct_blank_reason".into(),
                            blank::not_applicable("시작 값이 0 이하 — 등락률을 내지 않음"),
                        );
                    }
                    Ok(_) => {}
                }
                for (key, value) in [
                    ("realized", &realized),
                    ("fees", &fees),
                    ("fees_runner_accrued", &accrued),
                    ("unrealized_change", &unrealized),
                ] {
                    map.insert(key.into(), amt_value(value));
                    if let Err(why) = value {
                        map.insert(format!("{key}_blank_reason"), why.clone());
                    }
                }
                self.put_fees_restored(&mut map, group.iter().copied());
                map.insert("sessions".into(), json!(group.len()));
                map.insert(
                    "sessions_with_record".into(),
                    json!(
                        group
                            .iter()
                            .filter(|p| p.value.is_ok() && !p.provisional)
                            .count()
                    ),
                );
                map.insert("sessions_restored".into(), json!(restored_count(&group)));
                Value::Object(map)
            })
            .collect()
    }

    fn today_block(&self) -> Value {
        let Some(point) = self.points.iter().rev().find(|p| p.date == self.today) else {
            return json!({"session": ymd(self.today), "total": null,
                "total_blank_reason": blank::not_ready("오늘 값이 아직 없음", None, None, ""),
                "change": null, "change_blank_reason": blank::not_ready("오늘 값이 아직 없음", None, None, "")});
        };
        let from = self.before(point.date);
        let change = diff(&point.value, &from.value);
        let pct = change
            .as_ref()
            .ok()
            .zip(from.value.as_ref().ok())
            .and_then(|(c, b)| pct_of(*c, *b));
        let mut map = Map::new();
        map.insert("session".into(), json!(ymd(point.date)));
        map.insert("provisional".into(), json!(point.provisional));
        if let Some(reason) = provisional_reason(point) {
            map.insert("provisional_reason".into(), reason);
        }
        map.insert("total".into(), amt_value(&point.value));
        if let Err(why) = &point.value {
            map.insert("total_blank_reason".into(), why.clone());
        }
        map.insert("total_basis".into(), point.source.clone());
        map.insert("read_at".into(), point.read_at.clone());
        map.extend(from.json("from"));
        map.insert("change".into(), amt_value(&change));
        map.insert("change_pct".into(), json!(pct));
        if let Err(why) = &change {
            map.insert("change_blank_reason".into(), why.clone());
            map.insert("change_pct_blank_reason".into(), why.clone());
        } else if pct.is_none() {
            map.insert(
                "change_pct_blank_reason".into(),
                blank::not_applicable("앞 종가가 0 이하 — 등락률을 내지 않음"),
            );
        }
        let mut out = Value::Object(map);
        blank::reason_nulls(&mut out, |key| point_blank(point, key));
        out
    }

    /// `days`, `today`, `periods`, `curve`, `months` into `data`.
    fn put(&self, data: &mut Map<String, Value>) {
        data.insert("days".into(), Value::Array(self.day_rows()));
        data.insert("today".into(), self.today_block());
        data.insert("periods".into(), self.periods());
        data.insert("curve".into(), self.curve());
        data.insert("months".into(), Value::Array(self.months()));
    }
}

/// The points of `group` whose close is restored from the broker's fills.
fn restored_count(group: &[&Point]) -> usize {
    group
        .iter()
        .filter(|p| p.value.is_ok() && p.basis == Some(RESTORED_FROM_BROKER_FILLS))
        .count()
}

/// Why a cell of `point`'s row beside its value is blank: the value's own reason when it has
/// none, else what the source does not carry.
fn point_blank(point: &Point, key: &str) -> Value {
    if let Err(why) = &point.value {
        return why.clone();
    }
    match key {
        "fees_basis" => point
            .fees
            .as_ref()
            .err()
            .cloned()
            .unwrap_or_else(|| blank::not_applicable("수수료 기준 없음")),
        "close_read_at" | "read_at" => {
            blank::not_applicable("이 원천은 조회 시각을 싣지 않음 — 표본 날짜만")
        }
        _ => blank::not_applicable(format!("{key} — 이 원천에 없는 칸")),
    }
}

// ── paper: the broker's closes ──────────────────────────────────────────────

/// One account fill as the series dates it.
#[derive(Clone, Debug)]
pub struct DatedFill {
    /// The lot event's fill id (`unnamed:<order>:<cumulative>` for an unnamed step).
    pub fill_id: String,
    /// Its instrument.
    pub instrument_id: String,
    /// Whether it sells.
    pub sell: bool,
    /// What it realized (sells; 0 for a buy), with later fee restatements.
    pub realized: Amt,
    /// What the shares it sold had cost, with the entry fee released with them (the ledger's
    /// `basis`; 0 for a buy) — the base of a sale's return on the 판매수익 rows.
    pub basis: Amt,
    /// The fee the replayed lots allocated to it.
    pub fee: Amt,
    /// Its instant and what that instant is.
    pub at: Option<(i64, FillInstant)>,
    /// A sell's figures lot by lot, each with its lot's pin (empty for a buy) — they add up to
    /// `realized` and `basis`.
    pub lots: Vec<SaleLot>,
}

/// What a fill's date is read from (`BROKER_FILL`: execd's fill notice; `EXECD_SEEN`: when
/// execd observed the broker's order row that counted an unnamed step).
pub fn date_source(instant: FillInstant) -> &'static str {
    match instant {
        FillInstant::Notice => "BROKER_FILL",
        FillInstant::Observed => "EXECD_SEEN",
    }
}

/// The order a sell fill belongs to: `kis-paper:<date>:<ODNO>`, its zeros dropped, for a named
/// fill (`kis-paper:<date>:<ODNO>:<time>:<qty>:<price>`) and an unnamed step
/// (`unnamed:kis-paper:<date>:<ODNO>:<cumulative>`) alike; any other id is its own order. The
/// desk counts a day's sells by order, not by the broker's partial fills (정민님 2026-10-29 "뭔
/// 매도 62건이냐": one SFA take-profit order filled in 62 pieces).
pub(super) fn sell_order_key(fill_id: &str) -> String {
    let id = fill_id.strip_prefix("unnamed:").unwrap_or(fill_id);
    let mut parts = id.split(':');
    match (parts.next(), parts.next(), parts.next()) {
        (Some(venue), Some(date), Some(odno))
            if venue == crate::execution::kis_venue::BROKER_ORDER_PREFIX
                && date.len() == 8
                && !odno.is_empty() =>
        {
            let odno = odno.trim_start_matches('0');
            format!(
                "{venue}:{date}:{}",
                if odno.is_empty() { "0" } else { odno }
            )
        }
        _ => fill_id.to_owned(),
    }
}

/// The realized and accrued figures by market-local date, and the `realized` block: the fills
/// after `opened_at_ns`, each dated by its instant; a fill without one blanks every day (it may
/// be any of them).
pub fn date_fills(
    fills: &[DatedFill],
    market: &str,
    opened_at_ns: i64,
) -> (Realized, Result<BTreeMap<NaiveDate, Amt>, Value>, Value) {
    let date = |at: i64| {
        local_date(market, at).and_then(|d| NaiveDate::parse_from_str(&d, "%Y-%m-%d").ok())
    };
    let mut realized: BTreeMap<NaiveDate, (Amt, usize)> = BTreeMap::new();
    let mut orders: BTreeMap<NaiveDate, BTreeSet<String>> = BTreeMap::new();
    let mut sales: BTreeMap<NaiveDate, BTreeMap<String, Sales>> = BTreeMap::new();
    let mut accrued: BTreeMap<NaiveDate, Amt> = BTreeMap::new();
    let mut rows = Vec::new();
    let (mut undated, mut undated_sells, mut before) = (0_u64, 0_u64, 0_u64);
    let mut sources: BTreeMap<&str, u64> = BTreeMap::new();
    let mut overflow = false;
    for fill in fills {
        let Some((at, instant)) = fill.at else {
            undated += 1;
            if fill.sell {
                undated_sells += 1;
                rows.push(json!({"fill_id": fill.fill_id, "instrument_id": fill.instrument_id,
                    "session": null, "at": null, "date_source": null, "realized": fill.realized.text(),
                    "blank_reason": why("DESK_PNL_REALIZED_UNDATED", &[("fills", "1".into())], Some(&fill.fill_id))}));
            }
            continue;
        };
        if at < opened_at_ns {
            before += 1;
            continue;
        }
        let Some(day) = date(at) else {
            undated += 1;
            continue;
        };
        let slot = accrued.entry(day).or_insert(Amt::new(0, 0));
        match slot.add(fill.fee) {
            Some(sum) => *slot = sum,
            None => overflow = true,
        }
        if fill.sell {
            *sources.entry(date_source(instant)).or_default() += 1;
            let slot = realized.entry(day).or_insert((Amt::new(0, 0), 0));
            match slot.0.add(fill.realized) {
                Some(sum) => slot.0 = sum,
                None => overflow = true,
            }
            orders
                .entry(day)
                .or_default()
                .insert(sell_order_key(&fill.fill_id));
            let sale = sales
                .entry(day)
                .or_default()
                .entry(fill.instrument_id.clone())
                .or_default();
            match (sale.realized.add(fill.realized), sale.basis.add(fill.basis)) {
                (Some(realized), Some(basis)) => {
                    sale.realized = realized;
                    sale.basis = basis;
                }
                _ => overflow = true,
            }
            sale.orders.insert(sell_order_key(&fill.fill_id));
            rows.push(
                json!({"fill_id": fill.fill_id, "instrument_id": fill.instrument_id,
                "session": ymd(day), "at": at_ns(at), "date_source": date_source(instant),
                "instant_kind": instant.code(), "realized": fill.realized.text()}),
            );
        }
    }
    // A day's sells = its sell orders, not the broker's partial fills of them.
    for (day, slot) in &mut realized {
        slot.1 = orders.get(day).map_or(0, BTreeSet::len);
    }
    let realized_out = if overflow {
        Realized::Blank(blank::unjudgeable(
            "실현손익 합계가 정수 범위를 넘음",
            LOTS,
            "범위 밖",
        ))
    } else if undated_sells > 0 {
        Realized::Blank(why(
            "DESK_PNL_REALIZED_UNDATED",
            &[("fills", undated_sells.to_string())],
            None,
        ))
    } else {
        Realized::ByDate(realized)
    };
    let accrued_out = if undated > 0 {
        Err(why(
            "DESK_PNL_REALIZED_UNDATED",
            &[("fills", undated.to_string())],
            Some("배분 수수료도 날짜를 가르지 못함"),
        ))
    } else if overflow {
        Err(blank::unjudgeable(
            "수수료 합계가 정수 범위를 넘음",
            LOTS,
            "범위 밖",
        ))
    } else {
        Ok(accrued)
    };
    rows.sort_by(|a, b| a["at"].as_str().cmp(&b["at"].as_str()));
    let mut block = json!({
        "basis": "LOT_LEDGER_PER_FILL",
        "sells": rows,
        "date_sources": sources,
        "undated_fills": undated,
        "before_opening_fills": before,
    });
    // The 판매수익 lists: blank with the realized figures' own reason when those do not read.
    let lists = match &realized_out {
        Realized::ByDate(_) => sales_lists(&sales)
            .ok_or_else(|| blank::unjudgeable("판매수익 합계가 정수 범위를 넘음", LOTS, "범위 밖")),
        Realized::Blank(why) => Err(why.clone()),
    };
    match lists {
        Ok((days, months)) => {
            block["sales_days"] = days;
            block["sales_months"] = months;
        }
        Err(why) => {
            block["sales_days"] = Value::Null;
            block["sales_months"] = Value::Null;
            block["sales_blank_reason"] = why;
        }
    }
    (realized_out, accrued_out, block)
}

/// Names the 판매수익 rows' instruments: `symbol` (the id without its market prefix) and `name`,
/// else `name_blank_reason`.
fn name_sales(block: &mut Value, names: &NameIndex, market: &str) {
    for key in ["sales_days", "sales_months"] {
        let Some(list) = block.get_mut(key).and_then(Value::as_array_mut) else {
            continue;
        };
        for head in list {
            let Some(rows) = head.get_mut("instruments").and_then(Value::as_array_mut) else {
                continue;
            };
            for row in rows {
                let id = row["instrument_id"].as_str().unwrap_or_default().to_owned();
                let symbol = id
                    .split_once(':')
                    .map_or(id.as_str(), |(_, s)| s)
                    .to_owned();
                let (name, why) = super::named(names, Some(market), Some(&symbol));
                row["symbol"] = json!(symbol);
                row["name"] = name;
                if let Some(why) = why {
                    row["name_blank_reason"] = json!(why);
                }
            }
        }
    }
}

/// One instrument's sales over a day or a month (the 판매수익 rows): what they realized net of
/// fees and taxes, what the shares sold had cost with their entry fee, and the sell orders.
#[derive(Clone, Debug)]
struct Sales {
    realized: Amt,
    basis: Amt,
    orders: BTreeSet<String>,
}

impl Default for Sales {
    fn default() -> Self {
        Sales {
            realized: Amt::new(0, 0),
            basis: Amt::new(0, 0),
            orders: BTreeSet::new(),
        }
    }
}

impl Sales {
    /// Adds `other` in; `None` past the integer range.
    fn merge(&mut self, other: &Sales) -> Option<()> {
        self.realized = self.realized.add(other.realized)?;
        self.basis = self.basis.add(other.basis)?;
        self.orders.extend(other.orders.iter().cloned());
        Some(())
    }

    /// `realized`, `basis`, `pct` (realized ÷ basis × 100) and `orders`.
    fn fields(&self) -> Map<String, Value> {
        let mut out = Map::new();
        out.insert("realized".into(), json!(self.realized.text()));
        out.insert("basis".into(), json!(self.basis.text()));
        out.insert("pct".into(), json!(pct_of(self.realized, self.basis)));
        out.insert("orders".into(), json!(self.orders.len()));
        out
    }
}

/// An instrument's rows, the largest realized first.
fn sales_instruments(by: &BTreeMap<String, (Sales, usize)>) -> Vec<Value> {
    let mut rows: Vec<(&String, &(Sales, usize))> = by.iter().collect();
    rows.sort_by(|a, b| {
        let at = |s: &Sales| s.realized.at(18).unwrap_or(0);
        at(&b.1.0).cmp(&at(&a.1.0)).then_with(|| a.0.cmp(b.0))
    });
    rows.into_iter()
        .map(|(instrument, (sales, days))| {
            let mut row = sales.fields();
            row.insert("instrument_id".into(), json!(instrument));
            row.insert("days".into(), json!(days));
            Value::Object(row)
        })
        .collect()
}

/// The 판매수익 lists (정민님 2026-10-29, the Toss 판매수익 screen as the reference: "그날 판
/// 거에 대해서 … 여러 건이면 그 한날에 분할매도해서 수익을 봐도 합해서"): `sales_days` = each
/// day's sales by instrument, a day's sells of one name summed into its one row, newest day
/// first; `sales_months` = each month's by instrument, newest first. Every total is stated here —
/// the desk adds nothing. `None` past the integer range.
fn sales_lists(sales: &BTreeMap<NaiveDate, BTreeMap<String, Sales>>) -> Option<(Value, Value)> {
    let mut days = Vec::new();
    let mut months: BTreeMap<String, BTreeMap<String, (Sales, usize)>> = BTreeMap::new();
    for (day, by) in sales.iter().rev() {
        let mut total = Sales::default();
        let mut rows: BTreeMap<String, (Sales, usize)> = BTreeMap::new();
        for (instrument, sale) in by {
            total.merge(sale)?;
            rows.insert(instrument.clone(), (sale.clone(), 1));
            let month = months.entry(day.format("%Y-%m").to_string()).or_default();
            let slot = month.entry(instrument.clone()).or_default();
            slot.0.merge(sale)?;
            slot.1 += 1;
        }
        let mut head = total.fields();
        head.insert("session".into(), json!(ymd(*day)));
        head.insert("instruments".into(), json!(sales_instruments(&rows)));
        days.push(Value::Object(head));
    }
    let mut month_rows = Vec::new();
    for (month, by) in months.iter().rev() {
        let mut total = Sales::default();
        for (sale, _) in by.values() {
            total.merge(sale)?;
        }
        let mut head = total.fields();
        head.insert("month".into(), json!(month));
        head.insert(
            "days".into(),
            json!(
                sales
                    .keys()
                    .filter(|d| d.format("%Y-%m").to_string() == *month)
                    .count()
            ),
        );
        head.insert("instruments".into(), json!(sales_instruments(by)));
        month_rows.push(Value::Object(head));
    }
    Some((Value::Array(days), Value::Array(month_rows)))
}

// ── trade statistics (module doc, "Trade statistics") ─────────────────────────

/// One lot's share of a sell fill (`execution::LotRealized`): what the sell realized on that lot
/// net of fees and taxes (its later fee restatements in), the cost it closed, and the lot's pin.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SaleLot {
    /// The lot.
    pub lot_id: String,
    /// The pin's managing strategy.
    pub strategy: String,
    /// The pin's package version.
    pub package_version: String,
    /// A person's lot (`HUMAN_MANUAL`).
    pub human: bool,
    /// The fill that opened the lot.
    pub opened_by: Option<String>,
    /// Realized on this lot.
    pub realized: Amt,
    /// The cost closed on this lot.
    pub basis: Amt,
}

/// One sale (module doc): what one lot sold on one sell order in one session.
#[derive(Clone, Debug)]
pub struct Trade {
    /// The market-local session of its fills.
    pub session: NaiveDate,
    /// Its first fill's instant.
    pub at_ns: i64,
    /// The instrument.
    pub instrument_id: String,
    /// The sell order (`sell_order_key`).
    pub order: String,
    /// The lot sold.
    pub lot_id: String,
    /// The lot's managing strategy.
    pub strategy: String,
    /// The lot's package version.
    pub package_version: String,
    /// The setup code the lot was opened under, or why it does not read.
    pub setup: Result<String, Value>,
    /// Realized net of fees and taxes.
    pub realized: Amt,
    /// The cost the sale closed (shares' cost basis with their entry fee).
    pub basis: Amt,
    /// Broker fills summed into it.
    pub fills: usize,
    /// What it came to — `realized` against `basis` under the market's band (module doc); set
    /// by [`trades`] once its fills are summed.
    pub outcome: SaleOutcome,
}

impl Amt {
    /// `self` against `other` at the wider scale; `None` past the integer range.
    fn cmp_to(self, other: Amt) -> Option<std::cmp::Ordering> {
        let scale = self.scale.max(other.scale);
        Some(self.at(scale)?.cmp(&other.at(scale)?))
    }
}

/// `raw ÷ n` half away from zero; `None` for no `n`.
fn div_round(raw: i128, n: i128) -> Option<i128> {
    if n <= 0 {
        return None;
    }
    let half_up = (raw.checked_abs()?.checked_mul(2)? / n).checked_add(1)? / 2;
    Some(if raw < 0 { -half_up } else { half_up })
}

/// `a ÷ b` at two places, half away from zero, as text; `None` when `b` is not positive.
fn ratio2(a: i128, b: i128) -> Option<String> {
    div_round(a.checked_mul(100)?, b).map(|hundredths| portfolio::decimal128(hundredths, 2))
}

/// The sales of `fills` after `opened_at_ns` (module doc), oldest first, each lot's setup from
/// `setups`. `Err` = why there are none: a sell without an instant (the realized figures' own
/// reason), a sell whose lots do not add up to it, a sum past the integer range.
pub fn trades(
    fills: &[DatedFill],
    market: &str,
    opened_at_ns: i64,
    setups: &BTreeMap<String, Result<String, Value>>,
) -> Result<Vec<Trade>, Value> {
    let mut by: BTreeMap<(NaiveDate, String, String), Trade> = BTreeMap::new();
    let mut undated = 0_u64;
    let overflow = || blank::unjudgeable("매도 합계가 정수 범위를 넘음", LOTS, "범위 밖");
    let band = MarketId::from_code(market)
        .map(super::fill_pnl::breakeven_band_bp)
        .map_err(|_| {
            blank::unjudgeable(
                format!("시장 {market} 의 본절 폭이 없음 — 익절 · 본절 · 손절을 가르지 못함"),
                "stock-strategy playbook::pm round_trip_cost_bps",
                "시장 코드가 KR · US 가 아님",
            )
        })?;
    for fill in fills.iter().filter(|f| f.sell) {
        let Some((at, _)) = fill.at else {
            undated += 1;
            continue;
        };
        if at < opened_at_ns {
            continue;
        }
        let Some(session) =
            local_date(market, at).and_then(|d| NaiveDate::parse_from_str(&d, "%Y-%m-%d").ok())
        else {
            undated += 1;
            continue;
        };
        let parts = fill
            .lots
            .iter()
            .try_fold(Amt::new(0, 0), |sum, lot| sum.add(lot.realized))
            .ok_or_else(overflow)?;
        if parts.cmp_to(fill.realized) != Some(std::cmp::Ordering::Equal) {
            return Err(blank::unjudgeable(
                format!(
                    "매도 {} 의 로트별 실현 합 {} 이 그 매도의 실현 {} 과 다름",
                    fill.fill_id,
                    parts.text(),
                    fill.realized.text()
                ),
                LOTS,
                "로트 몫 불일치",
            ));
        }
        let order = sell_order_key(&fill.fill_id);
        for lot in &fill.lots {
            let trade = by
                .entry((session, order.clone(), lot.lot_id.clone()))
                .or_insert_with(|| Trade {
                    session,
                    at_ns: at,
                    instrument_id: fill.instrument_id.clone(),
                    order: order.clone(),
                    lot_id: lot.lot_id.clone(),
                    strategy: lot.strategy.clone(),
                    package_version: lot.package_version.clone(),
                    setup: setups.get(&lot.lot_id).cloned().unwrap_or_else(|| {
                        Err(why(
                            "DESK_PNL_SETUP_UNREAD",
                            &[],
                            Some("이 로트의 셋업을 찾지 않음"),
                        ))
                    }),
                    realized: Amt::new(0, 0),
                    basis: Amt::new(0, 0),
                    fills: 0,
                    // Decided below, once every fill of the sale is summed.
                    outcome: SaleOutcome::Breakeven,
                });
            trade.realized = trade.realized.add(lot.realized).ok_or_else(overflow)?;
            trade.basis = trade.basis.add(lot.basis).ok_or_else(overflow)?;
            trade.fills += 1;
            trade.at_ns = trade.at_ns.min(at);
        }
    }
    if undated > 0 {
        return Err(why(
            "DESK_PNL_REALIZED_UNDATED",
            &[("fills", undated.to_string())],
            None,
        ));
    }
    let mut out: Vec<Trade> = by.into_values().collect();
    for trade in &mut out {
        let scale = trade.realized.scale.max(trade.basis.scale);
        let (Some(realized), Some(basis)) = (trade.realized.at(scale), trade.basis.at(scale))
        else {
            return Err(overflow());
        };
        trade.outcome = SaleOutcome::of(realized, basis, band);
    }
    out.sort_by(|a, b| a.at_ns.cmp(&b.at_ns).then_with(|| a.lot_id.cmp(&b.lot_id)));
    Ok(out)
}

/// The setup each sold lot was opened under, by lot id (module doc): the `candidate_day` row of
/// the lot's instrument under its pin's `strategy@version`, the newest session at or before the
/// session of the fill that opened it (`times`); a person's lot, an opening fill without an
/// instant, no row and an unreadable table each with their code.
pub(super) fn lot_setups(
    tx: &rusqlite::Connection,
    market: &str,
    fills: &[DatedFill],
    times: &BTreeMap<String, (i64, FillInstant)>,
) -> BTreeMap<String, Result<String, Value>> {
    use rusqlite::OptionalExtension as _;
    let mut stmt = tx.prepare(
        "SELECT setup FROM candidate_day WHERE market = ?1 AND symbol = ?2 AND strategy = ?3 \
         AND session <= ?4 ORDER BY session DESC LIMIT 1",
    );
    let mut out = BTreeMap::new();
    for fill in fills.iter().filter(|f| f.sell) {
        for lot in &fill.lots {
            if out.contains_key(&lot.lot_id) {
                continue;
            }
            let strategy = format!("{}@{}", lot.strategy, lot.package_version);
            let opened = lot
                .opened_by
                .as_ref()
                .and_then(|fill| times.get(fill))
                .and_then(|(at, _)| local_date(market, *at));
            let setup = match (lot.human, opened, &mut stmt) {
                (true, _, _) => Err(why("DESK_PNL_SETUP_HUMAN_LOT", &[], None)),
                (false, None, _) => Err(why(
                    "DESK_PNL_SETUP_OPEN_UNDATED",
                    &[("strategy", arg_text(&strategy))],
                    lot.opened_by.as_deref(),
                )),
                (false, Some(_), Err(error)) => {
                    Err(why("DESK_PNL_SETUP_UNREAD", &[], Some(&error.to_string())))
                }
                (false, Some(session), Ok(stmt)) => match stmt
                    .query_row(
                        rusqlite::params![market, fill.instrument_id, strategy, session],
                        |r| r.get::<_, String>(0),
                    )
                    .optional()
                {
                    Ok(Some(setup)) => Ok(setup),
                    Ok(None) => Err(why(
                        "DESK_PNL_SETUP_NO_CARD",
                        &[("strategy", arg_text(&strategy))],
                        Some(&format!("{} {session} 까지", fill.instrument_id)),
                    )),
                    Err(error) => Err(why("DESK_PNL_SETUP_UNREAD", &[], Some(&error.to_string()))),
                },
            };
            out.insert(lot.lot_id.clone(), setup);
        }
    }
    out
}

/// A group of sales tallied: counts, Σ wins, Σ losses, Σ realized, Σ cost closed.
#[derive(Clone, Copy, Debug)]
struct Tally {
    sales: usize,
    wins: usize,
    losses: usize,
    won: Amt,
    lost: Amt,
    realized: Amt,
    basis: Amt,
}

impl Tally {
    /// `trades` tallied; `None` past the integer range.
    fn of<'t>(trades: impl IntoIterator<Item = &'t Trade>) -> Option<Tally> {
        let zero = Amt::new(0, 0);
        let mut t = Tally {
            sales: 0,
            wins: 0,
            losses: 0,
            won: zero,
            lost: zero,
            realized: zero,
            basis: zero,
        };
        for trade in trades {
            t.sales += 1;
            t.realized = t.realized.add(trade.realized)?;
            t.basis = t.basis.add(trade.basis)?;
            match trade.outcome {
                SaleOutcome::TakeProfit => {
                    t.wins += 1;
                    t.won = t.won.add(trade.realized)?;
                }
                SaleOutcome::StopLoss => {
                    t.losses += 1;
                    t.lost = t.lost.add(trade.realized)?;
                }
                SaleOutcome::Breakeven => {}
            }
        }
        Some(t)
    }

    /// The tally's cells (module doc): each figure, or null beside its code.
    fn fields(&self) -> Map<String, Value> {
        let mut out = Map::new();
        let none = why("DESK_PNL_STATS_NO_SALES", &[], None);
        let mut put = |key: &str, value: Option<String>, reason: &Value| {
            if value.is_none() {
                out.insert(format!("{key}_blank_reason"), reason.clone());
            }
            out.insert(key.into(), json!(value));
        };
        let n = |count: usize| i128::try_from(count).unwrap_or(i128::MAX);
        let mean = |sum: Amt, count: usize| {
            div_round(sum.raw, n(count)).map(|raw| Amt::new(raw, sum.scale).text())
        };
        let no_win = if self.sales == 0 {
            none.clone()
        } else {
            why("DESK_PNL_STATS_NO_WIN", &[], None)
        };
        let no_loss = if self.sales == 0 {
            none.clone()
        } else {
            why("DESK_PNL_STATS_NO_LOSS", &[], None)
        };
        put(
            "win_rate",
            super::fill_pnl::pct(n(self.wins), n(self.sales)),
            &none,
        );
        put("avg", mean(self.realized, self.sales), &none);
        put("avg_win", mean(self.won, self.wins), &no_win);
        put("avg_loss", mean(self.lost, self.losses), &no_loss);
        let scale = self.won.scale.max(self.lost.scale);
        let payoff = self
            .won
            .at(scale)
            .zip(self.lost.at(scale))
            .and_then(|(won, lost)| {
                ratio2(
                    won.checked_mul(n(self.losses))?,
                    lost.checked_abs()?.checked_mul(n(self.wins))?,
                )
            })
            .filter(|_| self.wins > 0);
        let payoff_why = if self.losses == 0 { &no_loss } else { &no_win };
        put("payoff", payoff, payoff_why);
        put(
            "pct",
            pct_of(self.realized, self.basis),
            &if self.sales == 0 {
                none.clone()
            } else {
                blank::not_applicable("판 주식의 원가가 0 이하 — 수익률을 내지 않음")
            },
        );
        out.insert("sales".into(), json!(self.sales));
        out.insert("wins".into(), json!(self.wins));
        out.insert("losses".into(), json!(self.losses));
        out.insert("even".into(), json!(self.sales - self.wins - self.losses));
        out.insert("realized".into(), json!(self.realized.text()));
        out.insert("won".into(), json!(self.won.text()));
        out.insert("lost".into(), json!(self.lost.text()));
        out
    }
}

/// The sale keys a tally writes, for a period whose sales do not read.
const TALLY_KEYS: [&str; 13] = [
    "sales", "wins", "losses", "even", "realized", "won", "lost", "win_rate", "avg", "avg_win",
    "avg_loss", "payoff", "pct",
];

/// `trades` grouped by `key` (sorted by sales, then realized, then key), each row its tally and
/// `head(key)`'s cells; `None` past the integer range.
fn grouped_tallies<K: Ord + Clone>(
    trades: &[&Trade],
    key: impl Fn(&Trade) -> K,
    head: impl Fn(&K, &[&Trade]) -> Map<String, Value>,
) -> Option<Vec<Value>> {
    let mut groups: BTreeMap<K, Vec<&Trade>> = BTreeMap::new();
    for &trade in trades {
        groups.entry(key(trade)).or_default().push(trade);
    }
    let mut rows = Vec::new();
    for (k, group) in &groups {
        let tally = Tally::of(group.iter().copied())?;
        rows.push((tally, k.clone(), group.clone()));
    }
    rows.sort_by(|a, b| {
        b.0.sales
            .cmp(&a.0.sales)
            .then_with(|| {
                b.0.realized
                    .cmp_to(a.0.realized)
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
            .then_with(|| a.1.cmp(&b.1))
    });
    Some(
        rows.into_iter()
            .map(|(tally, k, group)| {
                let mut row = head(&k, &group);
                row.extend(tally.fields());
                Value::Object(row)
            })
            .collect(),
    )
}

/// A drawdown's running peak: the value, its session, whether it is the period's starting value.
type Peak = (Amt, Option<NaiveDate>, bool);

impl Series {
    /// The drawdown of the closes of a period from `start` whose change starts at `from`
    /// (module doc).
    fn drawdown(&self, from: &End, start: NaiveDate) -> Value {
        let baseline = self.baseline_session();
        let points: Vec<&Point> = self
            .points
            .iter()
            .filter(|p| p.date >= start && p.date <= self.today && Some(p.date) != baseline)
            .collect();
        let mut unvalued = 0_usize;
        let mut first_why: Option<Value> = None;
        let mut provisional = false;
        // The running peak and the deepest fall below it: (fall, the peak, the trough, its session).
        let mut peak: Option<Peak> = None;
        let mut worst: Option<(Amt, Peak, Amt, NaiveDate)> = None;
        match &from.value {
            Ok(value) => peak = Some((*value, from.date, true)),
            Err(reason) => {
                unvalued += 1;
                first_why = Some(reason.clone());
            }
        }
        for point in &points {
            let value = match &point.value {
                Ok(value) => *value,
                Err(reason) => {
                    unvalued += 1;
                    first_why.get_or_insert_with(|| reason.clone());
                    continue;
                }
            };
            provisional |= point.provisional;
            match peak {
                Some(high) if value.cmp_to(high.0) == Some(std::cmp::Ordering::Less) => {
                    let Some(fall) = value.sub(high.0) else {
                        return blank::unjudgeable(
                            "낙폭이 정수 범위를 넘음",
                            "손익 곡선",
                            "범위 밖",
                        );
                    };
                    if worst.is_none_or(|w| fall.cmp_to(w.0) == Some(std::cmp::Ordering::Less)) {
                        worst = Some((fall, high, value, point.date));
                    }
                }
                Some(high) if value.cmp_to(high.0) == Some(std::cmp::Ordering::Equal) => {}
                _ => peak = Some((value, Some(point.date), false)),
            }
        }
        let mut map = Map::new();
        map.insert("start".into(), json!(from.kind));
        map.insert("start_session".into(), json!(from.date.map(ymd)));
        map.insert("sessions".into(), json!(points.len()));
        map.insert("sessions_unvalued".into(), json!(unvalued));
        if let Some(reason) = &first_why {
            map.insert("unvalued_reason".into(), reason.clone());
        }
        map.insert("provisional".into(), json!(provisional));
        let Some(high) = peak else {
            let reason = why("DESK_PNL_DRAWDOWN_NO_CLOSE", &[], None);
            for key in [
                "amount",
                "pct",
                "peak",
                "peak_session",
                "trough",
                "trough_session",
            ] {
                map.insert(key.into(), Value::Null);
                map.insert(format!("{key}_blank_reason"), reason.clone());
            }
            return Value::Object(map);
        };
        let top = match worst {
            Some((fall, top, low, low_at)) => {
                map.insert("amount".into(), json!(fall.text()));
                let pct = pct_of(fall, top.0);
                map.insert("pct".into(), json!(pct));
                if pct.is_none() {
                    map.insert(
                        "pct_blank_reason".into(),
                        blank::not_applicable("최고점이 0 이하 — 낙폭률을 내지 않음"),
                    );
                }
                map.insert("trough".into(), json!(low.text()));
                map.insert("trough_session".into(), json!(ymd(low_at)));
                top
            }
            None => {
                // No close below the highest before it: a drawdown of 0.
                map.insert("amount".into(), json!(Amt::new(0, high.0.scale).text()));
                map.insert("pct".into(), json!("0.00"));
                let none = blank::not_applicable("최고점 아래로 내려간 마감 없음");
                for key in ["trough", "trough_session"] {
                    map.insert(key.into(), Value::Null);
                    map.insert(format!("{key}_blank_reason"), none.clone());
                }
                high
            }
        };
        map.insert("peak".into(), json!(top.0.text()));
        map.insert("peak_session".into(), json!(top.1.map(ymd)));
        map.insert("peak_is_start".into(), json!(top.2));
        Value::Object(map)
    }

    /// `trade_stats` (module doc): per period the sales tally, by strategy and by setup, and the
    /// drawdown; `trades[]` newest first. `trades` blank → every sale cell blank with its reason;
    /// `flows_unknown` → no drawdown.
    fn trade_stats(&self, trades: &Result<Vec<Trade>, Value>, flows_unknown: bool) -> Value {
        let mut periods = Map::new();
        for (name, start) in self.period_starts() {
            let from = self.period_from(name, start);
            let first = from.realized_from(start);
            let mut map = Map::new();
            map.insert("start".into(), json!(ymd(start)));
            map.insert("realized_from".into(), json!(ymd(first)));
            if flows_unknown {
                map.insert("drawdown".into(), Value::Null);
                map.insert(
                    "drawdown_blank_reason".into(),
                    why("DESK_PNL_DRAWDOWN_FLOWS_MIXED", &[], None),
                );
            } else {
                map.insert("drawdown".into(), self.drawdown(&from, start));
            }
            let tallied = trades.as_ref().map_err(Clone::clone).and_then(|all| {
                let mine: Vec<&Trade> = all
                    .iter()
                    .filter(|t| t.session >= first && t.session <= self.today)
                    .collect();
                let range = || blank::unjudgeable("매도 합계가 정수 범위를 넘음", LOTS, "범위 밖");
                let tally = Tally::of(mine.iter().copied()).ok_or_else(range)?;
                let by_strategy = grouped_tallies(
                    &mine,
                    |t| t.strategy.clone(),
                    |strategy, group| {
                        let versions: BTreeSet<&str> =
                            group.iter().map(|t| t.package_version.as_str()).collect();
                        let mut head = Map::new();
                        head.insert("strategy".into(), json!(strategy));
                        head.insert("versions".into(), json!(versions));
                        head
                    },
                )
                .ok_or_else(range)?;
                let by_setup = grouped_tallies(
                    &mine,
                    |t| match &t.setup {
                        Ok(setup) => (0_u8, setup.clone()),
                        Err(reason) => (
                            1,
                            reason["reason_code"]
                                .as_str()
                                .unwrap_or_default()
                                .to_owned(),
                        ),
                    },
                    |_, group| {
                        let mut head = Map::new();
                        match &group[0].setup {
                            Ok(setup) => {
                                head.insert("setup".into(), json!(setup));
                            }
                            Err(reason) => {
                                head.insert("setup".into(), Value::Null);
                                head.insert("setup_blank_reason".into(), reason.clone());
                                head.insert("reason_code".into(), reason["reason_code"].clone());
                            }
                        }
                        head
                    },
                )
                .ok_or_else(range)?;
                Ok((tally, by_strategy, by_setup))
            });
            match tallied {
                Ok((tally, by_strategy, by_setup)) => {
                    map.extend(tally.fields());
                    map.insert("by_strategy".into(), json!(by_strategy));
                    map.insert("by_setup".into(), json!(by_setup));
                }
                Err(reason) => {
                    for key in TALLY_KEYS.iter().chain(&["by_strategy", "by_setup"]) {
                        map.insert((*key).into(), Value::Null);
                        map.insert(format!("{key}_blank_reason"), reason.clone());
                    }
                }
            }
            periods.insert(name.into(), Value::Object(map));
        }
        let mut out = Map::new();
        out.insert("unit".into(), json!("LOT_SELL_ORDER_SESSION"));
        out.insert("net_of".into(), json!("LEDGER_FEES_AND_TAXES"));
        out.insert("periods".into(), Value::Object(periods));
        match trades {
            Ok(all) => {
                let rows: Vec<Value> = all.iter().rev().map(trade_json).collect();
                out.insert("trades".into(), json!(rows));
            }
            Err(reason) => {
                out.insert("trades".into(), Value::Null);
                out.insert("trades_blank_reason".into(), reason.clone());
            }
        }
        Value::Object(out)
    }
}

/// One sale's row: its session, instrument, order, lot and attribution, its figures and result
/// (its outcome: `WIN` 익절 · `EVEN` 본절 · `LOSS` 손절).
fn trade_json(trade: &Trade) -> Value {
    let pct = pct_of(trade.realized, trade.basis);
    let result = match trade.outcome {
        SaleOutcome::TakeProfit => "WIN",
        SaleOutcome::StopLoss => "LOSS",
        SaleOutcome::Breakeven => "EVEN",
    };
    let mut row = json!({
        "session": ymd(trade.session),
        "at": at_ns(trade.at_ns),
        "instrument_id": trade.instrument_id,
        "order": trade.order,
        "lot_id": trade.lot_id,
        "strategy": trade.strategy,
        "package_version": trade.package_version,
        "setup": trade.setup.as_ref().ok(),
        "realized": trade.realized.text(),
        "basis": trade.basis.text(),
        "pct": pct,
        "fills": trade.fills,
        "result": result,
    });
    if let Err(reason) = &trade.setup {
        row["setup_blank_reason"] = reason.clone();
    }
    if pct.is_none() {
        row["pct_blank_reason"] =
            blank::not_applicable("판 주식의 원가가 0 이하 — 수익률을 내지 않음");
    }
    row
}

/// Names the sales' instruments (`symbol`, `name`, else `name_blank_reason`) as [`name_sales`].
fn name_trades(stats: &mut Value, names: &NameIndex, market: &str) {
    let Some(rows) = stats.get_mut("trades").and_then(Value::as_array_mut) else {
        return;
    };
    for row in rows {
        let id = row["instrument_id"].as_str().unwrap_or_default().to_owned();
        let symbol = id
            .split_once(':')
            .map_or(id.as_str(), |(_, s)| s)
            .to_owned();
        let (name, why) = super::named(names, Some(market), Some(&symbol));
        row["symbol"] = json!(symbol);
        row["name"] = name;
        if let Some(why) = why {
            row["name_blank_reason"] = json!(why);
        }
    }
}

/// The account's opening record (the last of the account on file), or why there is none.
pub(super) fn opening(
    state_dir: &std::path::Path,
    account_id: &str,
) -> Result<crate::shadow_config::PaperOpeningRecord, Value> {
    crate::shadow_config::opening_records(state_dir)
        .into_iter()
        .rev()
        .find(|record| record.account_id == account_id)
        .ok_or_else(|| {
            why(
                "DESK_PNL_NO_BASELINE",
                &[],
                // The account, not the file: a file name is no screen word (R1); the source is on
                // the answer's own files. The account in screen words, not its id.
                Some(&format!("{} 개설 기록 없음", account_word(account_id))),
            )
        })
}

/// An account id (`<KR|US>-<PAPER|LIVE>-<n>`) in screen words — "국장 모의계좌" · "미장 실계좌";
/// any other id as it is.
fn account_word(account_id: &str) -> String {
    let mut parts = account_id.split('-');
    let market = match parts.next() {
        Some("KR") => "국장",
        Some("US") => "미장",
        _ => return account_id.to_owned(),
    };
    let kind = match parts.next() {
        Some("PAPER") => "모의계좌",
        Some("LIVE") => "실계좌",
        _ => return account_id.to_owned(),
    };
    match (parts.next(), parts.next()) {
        (Some("1"), None) => format!("{market} {kind}"),
        (Some(n), None) if !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) => {
            format!("{market} {kind} {n}")
        }
        _ => account_id.to_owned(),
    }
}

/// The close of `session`: the broker's row (`BROKER_ACCOUNT_DAY`, as stored), else the close
/// restored from the broker's fills (`RESTORED_FROM_BROKER_FILLS`, [`restore`]) — blank with the
/// restoration's reason when an input is missing — else, for a session nothing restores (the
/// baseline session), why there is no row: before the account's first row
/// (`DESK_PNL_BEFORE_RECORDING`), else `DESK_PNL_NO_DAY_ROW`. A broker-row day carries the
/// restored fees beside its own (`fees_restored`).
fn close_point(
    session: NaiveDate,
    row: Option<&AccountDay>,
    first_recorded: Option<NaiveDate>,
    restored: Option<&Restored>,
    schedule: &Result<String, Value>,
) -> Point {
    let extra = restored_extra(restored, schedule);
    if let (None, Some(restored)) = (row, restored) {
        return Point {
            date: session,
            value: restored.total.clone(),
            provisional: false,
            source: json!(RESTORED_FROM_BROKER_FILLS),
            read_at: Value::Null,
            fees: restored.fees.clone(),
            fees_basis: json!(PAPER_COST_SCHEDULE),
            basis: restored.total.is_ok().then_some(RESTORED_FROM_BROKER_FILLS),
            extra,
        };
    }
    let Some(row) = row else {
        let reason = if first_recorded.is_none_or(|first| session < first) {
            why(
                "DESK_PNL_BEFORE_RECORDING",
                &[("session", ymd(session))],
                Some(&match first_recorded {
                    Some(first) => format!("첫 기록 {}", ymd(first)),
                    None => "이 계좌의 마감 기록이 아직 하나도 없음".to_string(),
                }),
            )
        } else {
            why("DESK_PNL_NO_DAY_ROW", &[("session", ymd(session))], None)
        };
        return Point {
            date: session,
            value: Err(reason.clone()),
            provisional: false,
            source: Value::Null,
            read_at: Value::Null,
            fees: Err(reason),
            fees_basis: Value::Null,
            basis: None,
            extra,
        };
    };
    let fees = match row.fees_raw {
        Some(raw) => Ok(Amt::new(i128::from(raw), row.scale)),
        None => Err(why(
            "DESK_PNL_BROKER_FEES_NOT_STATED",
            &[("session", ymd(session))],
            (row.market == "US").then_some("모의 해외 잔고 응답에는 그날 수수료 칸이 없음"),
        )),
    };
    Point {
        date: session,
        value: Ok(Amt::new(i128::from(row.total_eval_raw), row.scale)),
        provisional: false,
        source: json!(row.source),
        read_at: json!(at_ns(row.as_of_ns)),
        fees,
        fees_basis: json!(if row.market == "KR" {
            "BROKER_DAY_FEES_INCL_TAX"
        } else {
            "BROKER_DAY_FEES"
        }),
        basis: Some(BROKER_ACCOUNT_DAY),
        extra,
    }
}

/// A recorded close with a later correction (runtime generation 31, `account_day_restatement`,
/// 정민님 2026-10-28 — the US 10-27 close read before KIS's overnight batch): the close is the
/// newest correction's total, so every change from or to it follows the correction; the day says
/// so (`close_restated`), keeps the recorded row beside it (`original`: its total, cash, 주문가능현금,
/// read instant and basis — the row itself is never rewritten) and the correction's own words
/// (`restatement`: its number, cash, approval, cause and when it was applied). The basis stays the
/// broker's record (`BROKER_ACCOUNT_DAY`).
fn restated_point(mut point: Point, row: &AccountDay, newest: &AccountDayRestatement) -> Point {
    let fixed = &newest.correction;
    let money = |raw: i64, scale: u8| json!(Amt::new(i128::from(raw), scale).text());
    point.value = Ok(Amt::new(i128::from(fixed.total_eval_raw), fixed.scale));
    let mut original = Map::new();
    original.insert("close_total".into(), money(row.total_eval_raw, row.scale));
    original.insert("cash".into(), money(row.cash_raw, row.scale));
    if let Some(orderable) = row.orderable_raw {
        original.insert("orderable".into(), money(orderable, row.scale));
    }
    if let Some(at) = at_ns(row.as_of_ns) {
        original.insert("read_at".into(), json!(at));
    }
    original.insert("source".into(), json!(row.source));
    let mut restatement = Map::new();
    restatement.insert("no".into(), json!(newest.restatement_no));
    restatement.insert("cash".into(), money(fixed.cash_raw, fixed.scale));
    if let Some(orderable) = fixed.orderable_raw {
        restatement.insert("orderable".into(), money(orderable, fixed.scale));
    }
    restatement.insert("approval".into(), json!(fixed.approval));
    restatement.insert("cause".into(), json!(fixed.cause));
    if let Some(at) = at_ns(fixed.applied_at_ns) {
        restatement.insert("applied_at".into(), json!(at));
    }
    point.extra.insert("close_restated".into(), json!(true));
    point
        .extra
        .insert("original".into(), Value::Object(original));
    point
        .extra
        .insert("restatement".into(), Value::Object(restatement));
    point
}

/// The key a provisional point's cause rides in its `extra` (and so in its day row), and the
/// `today` block and a period ending on it carry (`provisional_reason`, `to_provisional_reason`).
const PROVISIONAL_REASON: &str = "provisional_reason";

/// Why `point` is provisional beyond "today, before its close" — a closed KIS 모의 US session not
/// yet recorded (`DESK_PNL_US_SETTLE_PENDING`) — when it says.
fn provisional_reason(point: &Point) -> Option<Value> {
    point
        .provisional
        .then(|| point.extra.get(PROVISIONAL_REASON).cloned())
        .flatten()
}

/// Today's provisional point from the broker book (`book` = [`super::broker_book::block_in`]).
fn live_point(book: &Value, market: &str, session: NaiveDate, extra: Map<String, Value>) -> Point {
    let cash = &book["cash"];
    let total = cash["total_eval"].as_str().and_then(Amt::parse);
    let read_at = cash["total_eval_as_of"].clone();
    let read_on = read_at
        .as_str()
        .and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok())
        .and_then(|t| t.timestamp_nanos_opt())
        .and_then(|ns| local_date(market, ns));
    let value = match total {
        None => {
            let detail = cash["total_eval_blank_reason"]["text"]
                .as_str()
                .or_else(|| cash["total_eval_blank_reason"].as_str())
                .or_else(|| book["cash_blank_reason"].as_str())
                .map(str::to_string);
            Err(why(
                "DESK_PNL_NO_BROKER_TOTAL",
                &[("session", ymd(session))],
                detail.as_deref(),
            ))
        }
        Some(_) if read_on.as_deref() != Some(ymd(session).as_str()) => Err(why(
            "DESK_PNL_BROKER_READ_STALE",
            &[
                ("session", ymd(session)),
                ("read_on", read_on.unwrap_or_else(|| "시각 없음".into())),
            ],
            None,
        )),
        Some(total) => Ok(total),
    };
    let basis = cash
        .get("total_eval_basis")
        .filter(|b| b.is_string())
        .cloned()
        .unwrap_or_else(|| cash["total_eval_source_tr"].clone());
    let day_fees = book["day"]["fees_today"].as_str().and_then(Amt::parse);
    let valued = value.is_ok();
    Point {
        date: session,
        value,
        provisional: true,
        source: basis,
        read_at,
        fees: day_fees.ok_or_else(|| {
            why(
                "DESK_PNL_BROKER_FEES_NOT_STATED",
                &[("session", ymd(session))],
                Some("오늘 마감 전 — 증권사 그날 합계를 아직 읽지 못함"),
            )
        }),
        fees_basis: json!("BROKER_DAY_FEES_SO_FAR"),
        basis: valued.then_some(BROKER_BALANCE_NOW),
        extra,
    }
}

/// The account's fills, dated by `times` ([`portfolio::fill_instants`]), from the replayed ledger
/// read in `tx`; `Err` = why the realized figures do not read (a refused replay names the
/// instrument).
pub(super) fn account_fills(
    tx: &rusqlite::Connection,
    times: &BTreeMap<String, (i64, FillInstant)>,
    account_id: &str,
    defects: &mut Vec<Defect>,
) -> Result<Result<Vec<DatedFill>, Value>, Refused> {
    let (lots, failed) = portfolio::ledger(tx, account_id, defects).map_err(sql_refused)?;
    if let Some(instrument) = failed.first() {
        return Ok(Err(why(
            "DESK_PNL_REALIZED_REPLAY_REFUSED",
            &[("instrument", instrument.replace([',', '=', '{', '}'], " "))],
            None,
        )));
    }
    // The fee each fill carries over its lots.
    let mut fees: BTreeMap<String, Amt> = BTreeMap::new();
    let mut instruments: BTreeSet<String> = BTreeSet::new();
    for lot in &lots {
        instruments.insert(lot.instrument_id.clone());
        for f in &lot.fills {
            let fee = Amt::new(i128::from(f.fee.raw()), f.fee.scale());
            let slot = fees.entry(f.fill_id.clone()).or_insert(Amt::new(0, 0));
            *slot = slot.add(fee).unwrap_or(*slot);
        }
    }
    let mut out = Vec::new();
    for instrument in instruments {
        let replay = InstrumentId::new(instrument.clone())
            .map_err(|error| error.to_string())
            .and_then(|id| {
                crate::execution::realized_by_fill(tx, account_id, &id)
                    .map_err(|error| error.to_string())
            });
        let rows = match replay {
            Ok(rows) => rows,
            Err(error) => {
                return Ok(Err(why(
                    "DESK_PNL_REALIZED_REPLAY_REFUSED",
                    &[("instrument", instrument.replace([',', '=', '{', '}'], " "))],
                    Some(&error),
                )));
            }
        };
        for row in rows {
            let lots = row
                .lots
                .iter()
                .map(|lot| SaleLot {
                    lot_id: lot.lot_id.clone(),
                    strategy: lot.strategy.clone(),
                    package_version: lot.package_version.clone(),
                    human: lot.human,
                    opened_by: lot.opened_by.clone(),
                    realized: Amt::new(lot.realized + lot.restated, row.scale),
                    basis: Amt::new(lot.basis, row.scale),
                })
                .collect();
            out.push(DatedFill {
                realized: Amt::new(row.realized + row.restated, row.scale),
                basis: Amt::new(row.basis, row.scale),
                fee: fees.get(&row.fill_id).copied().unwrap_or(Amt::new(0, 0)),
                at: times.get(&row.fill_id).copied(),
                sell: row.sell,
                instrument_id: instrument.clone(),
                fill_id: row.fill_id,
                lots,
            });
        }
    }
    Ok(Ok(out))
}

// ── paper: closes restored from the broker's fills ─────────────────────────

/// One broker fill as the restored closes read it: a named fill (its notice's shares at the
/// price the ledger replays it at), or a whole order the broker's daily-order rows counted
/// (unnamed steps — and any named fill of the same order — at the rows' cumulative and average).
#[derive(Clone, Debug)]
pub struct BrokerFill {
    /// The lot event's fill id, or the order id of an order read from its rows.
    pub id: String,
    /// Its instrument.
    pub instrument_id: String,
    /// Whether it sells.
    pub sell: bool,
    /// Whole shares.
    pub qty: i128,
    /// The session it is in, or why none.
    pub session: Result<NaiveDate, Value>,
    /// price × qty, or why there is none.
    pub notional: Result<Amt, Value>,
    /// Its fee at the account's cost schedule, or why none.
    pub fee: Result<Amt, Value>,
    /// The lot events it stands for.
    pub events: usize,
    /// What its price is (`BROKER_FILL_NOTICE` · `BROKER_ROW_AVERAGE` ·
    /// `BROKER_ROW_RESTATED_AVERAGE`), `None` beside a missing price.
    pub price_source: Option<&'static str>,
}

/// `price_source` of a named fill: the notice's price (a `FILL_PRICE` restatement's where one
/// corrected it).
pub const BROKER_FILL_NOTICE: &str = "BROKER_FILL_NOTICE";
/// `price_source` of an order the broker's daily-order rows counted: the rows' average.
pub const BROKER_ROW_AVERAGE: &str = "BROKER_ROW_AVERAGE";
/// `price_source` of a sealed order whose rows stated no average: the broker's average its
/// answer was restated with afterwards (`DurableExecution::restate_sealed_average`).
pub const BROKER_ROW_RESTATED_AVERAGE: &str = "BROKER_ROW_RESTATED_AVERAGE";

/// The price of an order the broker's daily-order rows counted (`qty` = the lot journal's
/// shares of it): the rows' cumulative × average (`BROKER_ROW_AVERAGE`), else × the average a
/// sealed order was restated with (`BROKER_ROW_RESTATED_AVERAGE`); `(notional, average,
/// source)`, or why neither exists — the rows' share count must be the journal's.
pub fn order_price(
    order: &str,
    totals: Option<&crate::execution::OrderFillTotals>,
    qty: i128,
) -> Result<(Amt, Amt, &'static str), Value> {
    let no_price = |detail: String| {
        why(
            "DESK_PNL_RESTORE_NO_FILL_PRICE",
            &[("order", arg_text(order))],
            Some(&detail),
        )
    };
    let money = |raw: i64, scale: u8| Amt::new(i128::from(raw), scale);
    let Some(t) = totals else {
        return Err(no_price("증권사 주문행을 다시 세운 기록 없음".into()));
    };
    if t.cumulative.scale() != 0 || i128::from(t.cumulative.raw()) != qty {
        return Err(no_price(format!(
            "증권사 주문행 체결 {}주, 원장 {qty}주",
            t.cumulative.raw()
        )));
    }
    if let (Some(notional), Some(average)) = (t.notional, t.average) {
        return Ok((
            money(notional.raw(), notional.scale()),
            money(average.raw(), average.scale()),
            BROKER_ROW_AVERAGE,
        ));
    }
    if let Some(average) = t.restated_average {
        let average = money(average.raw(), average.scale());
        let notional = average.times(qty).ok_or_else(overflow)?;
        return Ok((notional, average, BROKER_ROW_RESTATED_AVERAGE));
    }
    Err(no_price(
        "증권사 주문행에 평균 체결가 없고 나중에 정정된 평균가도 없음".into(),
    ))
}

/// One session restored from the broker's fills and that session's closes.
#[derive(Clone, Debug)]
pub struct Restored {
    /// `cash + holdings_value`.
    pub total: Result<Amt, Value>,
    /// The opening deposit − buys + sells − fees of every fill through the session.
    pub cash: Result<Amt, Value>,
    /// Σ shares held at the session's close × that session's close.
    pub holdings_value: Result<Amt, Value>,
    /// Σ fees of the session's own fills.
    pub fees: Result<Amt, Value>,
    /// The lot events of the session's own fills.
    pub fills: usize,
    /// The lot events of every fill through the session.
    pub fills_through: usize,
    /// `price_source → lot events` of the fills through the session.
    pub price_sources: BTreeMap<&'static str, usize>,
    /// One row per instrument held at the close (`instrument_id`, `qty`, `close` and its bar —
    /// or `close` null with `close_blank_reason` where the session has none).
    pub prices: Vec<Value>,
}

impl Amt {
    fn times(self, qty: i128) -> Option<Amt> {
        Some(Amt::new(self.raw.checked_mul(qty)?, self.scale))
    }
}

fn overflow() -> Value {
    blank::unjudgeable("복원 합계가 정수 범위를 넘음", "복원 마감", "범위 밖")
}

fn arg_text(text: &str) -> String {
    text.replace([',', '=', '{', '}'], " ")
}

/// `(instrument, session) →` that session's own close and the bar it is read from, or why none.
pub type CloseOf<'a> = dyn FnMut(&str, NaiveDate) -> Result<(Amt, Value), Value> + 'a;

/// The sessions' restored closes: for each, every fill through it moves the opening deposit
/// (`− notional − fee` a buy, `+ notional − fee` a sell) and the shares held, and the shares held
/// at the close are valued at `closes(instrument, session)` (that session's own close and the
/// bar it is read from). The first missing input of a session blanks it with its reason — a fill
/// without a date blanks every session (it may be in any of them); nothing is filled in.
pub fn restore(
    opening: Amt,
    fills: &[BrokerFill],
    sessions: &[NaiveDate],
    closes: &mut CloseOf<'_>,
) -> BTreeMap<NaiveDate, Restored> {
    let undated = fills.iter().filter(|f| f.session.is_err()).count();
    let undated_why = fills.iter().find_map(|f| f.session.as_ref().err().cloned());
    let mut out = BTreeMap::new();
    for &session in sessions {
        let own: Vec<&BrokerFill> = fills
            .iter()
            .filter(|f| f.session.as_ref().ok() == Some(&session))
            .collect();
        let fees = sum_all(own.iter().map(|f| &f.fee));
        let mut cash: Result<Amt, Value> = match &undated_why {
            Some(first) if undated > 1 => Err(why(
                "DESK_PNL_RESTORE_FILL_UNDATED",
                &[("fills", undated.to_string())],
                why_text(first).as_deref(),
            )),
            Some(first) => Err(first.clone()),
            None => Ok(opening),
        };
        let mut held: BTreeMap<&str, i128> = BTreeMap::new();
        let mut through = 0;
        let mut price_sources: BTreeMap<&'static str, usize> = BTreeMap::new();
        for fill in fills
            .iter()
            .filter(|f| f.session.as_ref().is_ok_and(|d| *d <= session))
        {
            through += fill.events;
            if let Some(source) = fill.price_source {
                *price_sources.entry(source).or_default() += fill.events;
            }
            *held.entry(fill.instrument_id.as_str()).or_default() +=
                if fill.sell { -fill.qty } else { fill.qty };
            cash = cash.and_then(|cash| {
                let notional = fill.notional.clone()?;
                let fee = fill.fee.clone()?;
                let moved = if fill.sell {
                    cash.add(notional)
                } else {
                    cash.sub(notional)
                };
                moved.and_then(|c| c.sub(fee)).ok_or_else(overflow)
            });
        }
        let mut value: Result<Amt, Value> = Ok(Amt::new(0, 0));
        let mut prices = Vec::new();
        for (instrument, qty) in held.iter().filter(|(_, q)| **q != 0) {
            if *qty < 0 {
                let short = why(
                    "DESK_PNL_RESTORE_SHORT_HOLDING",
                    &[
                        ("session", ymd(session)),
                        ("instrument", arg_text(instrument)),
                    ],
                    Some(&format!("{qty}주")),
                );
                prices.push(json!({"instrument_id": instrument, "qty": qty.to_string(),
                                   "close": null, "close_blank_reason": short}));
                if value.is_ok() {
                    value = Err(short);
                }
                continue;
            }
            match closes(instrument, session) {
                Ok((close, bar)) => {
                    let mut row = json!({"instrument_id": instrument, "qty": qty.to_string(),
                                         "close": close.text()});
                    if let (Value::Object(row), Value::Object(bar)) = (&mut row, bar) {
                        row.extend(bar);
                    }
                    prices.push(row);
                    value = value.and_then(|v| {
                        close
                            .times(*qty)
                            .and_then(|worth| v.add(worth))
                            .ok_or_else(overflow)
                    });
                }
                Err(missing) => {
                    // Every held name is listed — the missing close says why beside its shares.
                    prices.push(json!({"instrument_id": instrument, "qty": qty.to_string(),
                                       "close": null, "close_blank_reason": missing}));
                    if value.is_ok() {
                        value = Err(missing);
                    }
                }
            }
        }
        let total = match (&cash, &value) {
            (Ok(c), Ok(v)) => c.add(*v).ok_or_else(overflow),
            (Err(why), _) | (_, Err(why)) => Err(why.clone()),
        };
        out.insert(
            session,
            Restored {
                total,
                cash,
                holdings_value: value,
                fees,
                fills: own.iter().map(|f| f.events).sum(),
                fills_through: through,
                price_sources,
                prices,
            },
        );
    }
    out
}

/// A reason's own sentence, to carry it as another reason's detail.
fn why_text(reason: &Value) -> Option<String> {
    reason["text"].as_str().map(str::to_string)
}

/// The account's cost schedule (the one execd books the account's fills with:
/// `shadow_config::paper_costs` — KR the contest's, US KIS 모의 해외's), or why none.
fn paper_costs(
    decl: Option<&super::read::PaperDecl>,
    market: &str,
) -> Result<crate::execution::kis_venue::PaperCostSchedule, Value> {
    use crate::execution::kis_venue::PaperCostSchedule;
    let none = |detail: &str| why("DESK_PNL_RESTORE_NO_FEE_SCHEDULE", &[], Some(detail));
    let decl = decl.ok_or_else(|| none("배포 설정에 이 계좌의 모의 선언 없음"))?;
    let from = decl
        .cost_effective_from
        .as_deref()
        .ok_or_else(|| none("모의 선언에 cost_effective_from 없음"))?;
    let built = match decl.market.as_deref().unwrap_or(market) {
        "KR" => PaperCostSchedule::kis_contest_2026(from),
        "US" => PaperCostSchedule::kis_paper_us_2026(from),
        other => return Err(none(&format!("모의 선언의 시장 {other}"))),
    };
    built.map_err(|error| none(&error.to_string()))
}

/// The schedule's version tag (`KR-KIS-PAPER-CONTEST-2026` · `US-KIS-PAPER-2026`).
fn schedule_version(costs: &crate::execution::kis_venue::PaperCostSchedule) -> String {
    match costs.schedule() {
        stock_execution::FeeSchedule::Kr(model) => model.version().as_str().to_string(),
        stock_execution::FeeSchedule::Us(model) => model.version().as_str().to_string(),
    }
}

fn side_of(sell: bool) -> stock_position::Side {
    if sell {
        stock_position::Side::Sell
    } else {
        stock_position::Side::Buy
    }
}

/// The fee of `qty` at `price` on `costs`, at the account's money scale.
fn schedule_fee(
    costs: &Result<crate::execution::kis_venue::PaperCostSchedule, Value>,
    sell: bool,
    price: Amt,
    qty: i128,
    money_scale: u8,
) -> Result<Amt, Value> {
    let costs = costs.as_ref().map_err(Clone::clone)?;
    let unreadable = |detail: String| why("DESK_PNL_RESTORE_NO_FEE_SCHEDULE", &[], Some(&detail));
    let price = stock_domain::numeric::Price::new(
        i64::try_from(price.raw).map_err(|e| unreadable(e.to_string()))?,
        price.scale,
    )
    .map_err(|e| unreadable(e.to_string()))?;
    let qty = stock_domain::numeric::Qty::new(
        i64::try_from(qty).map_err(|e| unreadable(e.to_string()))?,
        0,
    )
    .map_err(|e| unreadable(e.to_string()))?;
    costs
        .fill_fee(side_of(sell), price, qty, money_scale)
        .map(|fee| Amt::new(i128::from(fee.raw()), fee.scale()))
        .map_err(|e| unreadable(format!("수수료표가 이 체결을 셈하지 못함 — {e}")))
}

/// The account's broker fills since `opened_at_ns` from the runtime's lot journal (`tx`) —
/// [`BrokerFill`]: a named fill at the price the ledger replays it at
/// ([`portfolio::fill_prices`], a `FILL_PRICE` restatement's where one corrected it); an order
/// with an unnamed step at the broker's daily-order rows' cumulative and average
/// ([`crate::execution::unnamed_order_totals`]), its shares the lot events' Σ (the two must
/// agree). Each dated by its instant (`times`, [`portfolio::fill_instants`]); each fee at the
/// account's cost schedule on that price. `Err` = the journal or the replay does not read.
#[allow(clippy::too_many_arguments)]
fn broker_fills(
    tx: &rusqlite::Connection,
    account_id: &str,
    market: &str,
    opened_at_ns: i64,
    times: &BTreeMap<String, (i64, FillInstant)>,
    costs: &Result<crate::execution::kis_venue::PaperCostSchedule, Value>,
    money_scale: u8,
) -> Result<Vec<BrokerFill>, Value> {
    let unread = |detail: String| why("DESK_PNL_RESTORE_FILLS_UNREAD", &[], Some(&detail));
    let prices = portfolio::fill_prices(tx, account_id).map_err(|e| unread(e.to_string()))?;
    let totals = crate::execution::unnamed_order_totals(tx, account_id)
        .map_err(|e| unread(format!("증권사 주문행 다시 세우기 실패 — {e}")))?;
    let events: Vec<(String, String, String)> = {
        let mut stmt = tx
            .prepare(
                "SELECT fill_id, instrument_id, allocator_json FROM execution_lot_events \
                 WHERE account_id = ?1 ORDER BY causal_seq",
            )
            .map_err(|e| unread(e.to_string()))?;
        stmt.query_map([account_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .and_then(|rows| rows.collect())
            .map_err(|e| unread(e.to_string()))?
    };
    let date = |at: i64| {
        local_date(market, at).and_then(|d| NaiveDate::parse_from_str(&d, "%Y-%m-%d").ok())
    };
    // order → (instrument, sell, Σ shares, lot events, sessions, undated events)
    type Group = (String, bool, i128, usize, BTreeSet<NaiveDate>, usize);
    let mut groups: BTreeMap<String, Group> = BTreeMap::new();
    let mut out = Vec::new();
    let unnamed_orders: BTreeSet<String> = events
        .iter()
        .filter_map(|(id, _, _)| {
            id.strip_prefix(stock_execution::UNNAMED_FILL_PREFIX)
                .and_then(|rest| rest.rsplit_once(':'))
                .map(|(order, _)| order.to_string())
        })
        .collect();
    for (fill_id, instrument, allocator) in &events {
        let doc: Value = serde_json::from_str(allocator)
            .map_err(|e| unread(format!("{fill_id} 의 원장 행을 읽지 못함 — {e}")))?;
        let sell = match doc["side"].as_str() {
            Some("SELL") => true,
            Some("BUY") => false,
            other => return Err(unread(format!("{fill_id} 의 매매 방향 {other:?}"))),
        };
        let order = doc["expected_order"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        let qty = doc["fills"]
            .as_array()
            .and_then(|fills| fills.iter().find(|f| f["fill_id"] == fill_id.as_str()))
            .filter(|f| f["qty"]["scale"] == 0)
            .and_then(|f| f["qty"]["raw"].as_i64())
            .map(i128::from)
            .ok_or_else(|| unread(format!("{fill_id} 의 체결 수량이 원장 행에 없음")))?;
        let at = times.get(fill_id).map(|(at, _)| *at);
        if at.is_some_and(|at| at < opened_at_ns) {
            continue;
        }
        let session = at.and_then(date);
        if unnamed_orders.contains(&order) {
            let group = groups
                .entry(order.clone())
                .or_insert_with(|| (instrument.clone(), sell, 0, 0, BTreeSet::new(), 0));
            group.2 += qty;
            group.3 += 1;
            match session {
                Some(day) => {
                    group.4.insert(day);
                }
                None => group.5 += 1,
            }
            continue;
        }
        let price = prices
            .get(fill_id)
            .and_then(|p| Amt::parse(p))
            .ok_or_else(|| unread(format!("{fill_id} 의 체결가 없음")));
        let notional = price
            .clone()
            .and_then(|p| p.times(qty).ok_or_else(overflow));
        let price_source = price.is_ok().then_some(BROKER_FILL_NOTICE);
        let fee = price.and_then(|p| schedule_fee(costs, sell, p, qty, money_scale));
        out.push(BrokerFill {
            id: fill_id.clone(),
            instrument_id: instrument.clone(),
            sell,
            qty,
            session: session.ok_or_else(|| {
                why(
                    "DESK_PNL_RESTORE_FILL_UNDATED",
                    &[("fills", "1".into())],
                    Some(fill_id),
                )
            }),
            notional,
            fee,
            events: 1,
            price_source,
        });
    }
    for (order, (instrument, sell, qty, events, sessions, undated)) in groups {
        let session = if undated > 0 {
            Err(why(
                "DESK_PNL_RESTORE_FILL_UNDATED",
                &[("fills", undated.to_string())],
                Some(&order),
            ))
        } else if sessions.len() == 1 {
            Ok(*sessions.iter().next().expect("one session"))
        } else {
            Err(why(
                "DESK_PNL_RESTORE_ORDER_TWO_SESSIONS",
                &[("order", arg_text(&order))],
                Some(
                    &sessions
                        .iter()
                        .map(|d| ymd(*d))
                        .collect::<Vec<_>>()
                        .join(", "),
                ),
            ))
        };
        let priced = order_price(&order, totals.get(&order), qty);
        let fee = priced
            .clone()
            .and_then(|(_, average, _)| schedule_fee(costs, sell, average, qty, money_scale));
        let price_source = priced.as_ref().ok().map(|(_, _, source)| *source);
        out.push(BrokerFill {
            id: order,
            instrument_id: instrument,
            sell,
            qty,
            session,
            notional: priced.map(|(notional, _, _)| notional),
            fee,
            events,
            price_source,
        });
    }
    Ok(out)
}

/// `(instrument, session) →` that session's own lake `D1` close and its bar, through the desk's
/// daily index ([`chart::daily_tail_listed`], the highest knowable revision of the day) — one
/// tail per instrument, read once per answer.
struct LakeCloses<'a> {
    reads: Option<&'a crate::surface_http::analysis::InstrumentReads>,
    instruments: &'a super::read::InstrumentMap,
    market: &'a str,
    depth: usize,
    now_ns: i64,
    listing: Option<Result<chart::D1Listing, String>>,
    tails: BTreeMap<String, Result<Vec<chart::DailyClose>, String>>,
}

impl LakeCloses<'_> {
    fn close(&mut self, instrument: &str, session: NaiveDate) -> Result<(Amt, Value), Value> {
        let missing = |detail: &str| {
            why(
                "DESK_PNL_RESTORE_NO_CLOSE",
                &[
                    ("session", ymd(session)),
                    ("instrument", arg_text(instrument)),
                ],
                Some(detail),
            )
        };
        let Some(reads) = self.reads else {
            return Err(why("DESK_PNL_RESTORE_NO_LAKE", &[], None));
        };
        let symbol = match (
            self.instruments.market(instrument),
            self.instruments.symbol(instrument),
        ) {
            (Some(market), Some(symbol)) if market == self.market => symbol.to_string(),
            (Some(market), Some(_)) => {
                return Err(missing(&format!("배포 설정 종목 지도의 시장이 {market}")));
            }
            _ => return Err(missing("배포 설정 종목 지도에 이 종목의 기호가 없음")),
        };
        let market = self.market;
        let listing = self
            .listing
            .get_or_insert_with(|| chart::d1_listing(reads, market));
        let listing = match listing {
            Ok(listing) => listing,
            Err(error) => return Err(missing(error.as_str())),
        };
        let (depth, now_ns) = (self.depth, self.now_ns);
        let tail = self.tails.entry(instrument.to_string()).or_insert_with(|| {
            chart::daily_tail_listed(reads, market, &symbol, depth, now_ns, listing)
        });
        let rows = tail.as_ref().map_err(|error| missing(error.as_str()))?;
        let day = ymd(session);
        let bar = rows
            .iter()
            .find(|row| row.day == day)
            .ok_or_else(|| missing("그 세션 일봉 없음"))?;
        if bar.close <= 0 {
            return Err(missing("그 세션 일봉 종가가 양수가 아님"));
        }
        Ok((
            Amt::new(i128::from(bar.close), bar.scale),
            json!({"symbol": symbol, "bar_day": bar.day, "source": "LAKE_D1",
                   "source_id": bar.source_id, "revision": bar.revision,
                   "available_at": at_ns(bar.available_ns)}),
        ))
    }
}

/// `restored_fills`: each broker fill the restored closes read, with its price source.
fn fills_json(fills: &Result<Vec<BrokerFill>, Value>) -> Value {
    let fills = match fills {
        Ok(fills) => fills,
        Err(why) => return json!({"fills": null, "fills_blank_reason": why}),
    };
    let rows: Vec<Value> = fills
        .iter()
        .map(|f| {
            let mut row = Map::new();
            row.insert("id".into(), json!(f.id));
            row.insert("instrument_id".into(), json!(f.instrument_id));
            row.insert("side".into(), json!(if f.sell { "SELL" } else { "BUY" }));
            row.insert("qty".into(), json!(f.qty.to_string()));
            row.insert("lot_events".into(), json!(f.events));
            row.insert(
                "session".into(),
                json!(f.session.as_ref().ok().map(|d| ymd(*d))),
            );
            if let Err(why) = &f.session {
                row.insert("session_blank_reason".into(), why.clone());
            }
            for (key, value) in [("notional", &f.notional), ("fee", &f.fee)] {
                row.insert(key.into(), amt_value(value));
                if let Err(why) = value {
                    row.insert(format!("{key}_blank_reason"), why.clone());
                }
            }
            row.insert("price_source".into(), json!(f.price_source));
            if f.price_source.is_none() {
                let why = f
                    .notional
                    .as_ref()
                    .err()
                    .cloned()
                    .unwrap_or_else(|| blank::not_applicable("가격 출처 없음"));
                row.insert("price_source_blank_reason".into(), why);
            }
            Value::Object(row)
        })
        .collect();
    json!({"fills": rows, "fee_basis": PAPER_COST_SCHEDULE})
}

/// The `restored` block of a day row.
fn restored_json(restored: &Restored, schedule: &Result<String, Value>) -> Value {
    let mut map = Map::new();
    for (key, value) in [
        ("total", &restored.total),
        ("cash", &restored.cash),
        ("holdings_value", &restored.holdings_value),
        ("fees", &restored.fees),
    ] {
        map.insert(key.into(), amt_value(value));
        if let Err(why) = value {
            map.insert(format!("{key}_blank_reason"), why.clone());
        }
    }
    map.insert("fees_basis".into(), json!(PAPER_COST_SCHEDULE));
    map.insert("fee_schedule".into(), json!(schedule.as_ref().ok()));
    if let Err(why) = schedule {
        map.insert("fee_schedule_blank_reason".into(), why.clone());
    }
    map.insert("fill_count".into(), json!(restored.fills));
    map.insert("fills_through".into(), json!(restored.fills_through));
    map.insert("fill_price_sources".into(), json!(restored.price_sources));
    map.insert("prices".into(), json!(restored.prices));
    map.insert("price_source".into(), json!("LAKE_D1"));
    Value::Object(map)
}

/// `fees_restored` · `fees_restored_basis` · `fees_restored_schedule` · `restored` of a paper
/// day from `restored` (`None` = the session was not restored: the baseline session).
fn restored_extra(
    restored: Option<&Restored>,
    schedule: &Result<String, Value>,
) -> Map<String, Value> {
    let mut extra = Map::new();
    let Some(restored) = restored else {
        return extra;
    };
    extra.insert("fees_restored".into(), amt_value(&restored.fees));
    if let Err(why) = &restored.fees {
        extra.insert("fees_restored_blank_reason".into(), why.clone());
    }
    extra.insert("fees_restored_basis".into(), json!(PAPER_COST_SCHEDULE));
    extra.insert(
        "fees_restored_schedule".into(),
        json!(schedule.as_ref().ok()),
    );
    if let Err(why) = schedule {
        extra.insert("fees_restored_schedule_blank_reason".into(), why.clone());
    }
    extra.insert("restored".into(), restored_json(restored, schedule));
    extra
}

fn shell(market: &str, account: &str, basis: &str) -> Map<String, Value> {
    let mut data = Map::new();
    data.insert("market".into(), json!(market));
    data.insert("account".into(), json!(account));
    data.insert("basis".into(), json!(basis));
    data
}

fn rules(data: &mut Map<String, Value>) {
    data.insert(
        "rules".into(),
        json!({
            "change": "변동 = 그 세션 마감 총평가금액 − 앞 세션 마감 총평가금액(개설 기준 세션 다음 세션은 개설 금액); 등락률 = 변동 ÷ 앞 값 × 100(소수 둘째 자리, 반올림)",
            "realized": "실현손익 = 러너 로트 원장을 체결 하나씩 다시 세워 매도 체결마다 더해진 실현손익(수수료 · 세금 뺀 값, 그 매도의 수수료 정정 포함, 체결가 정정은 정정된 값으로 다시 셈) — 미지정 체결(unnamed)도 같음; 날짜 = 체결 통보 시각(BROKER_FILL) 또는 미지정 몫은 집행기가 증권사 주문행을 확인한 시각(EXECD_SEEN)의 시장 날짜; 개설 전 체결은 빼고, 로트 장부 정정(LOT_BOOK)처럼 체결에 붙지 않는 이동분은 들지 않음",
            "unrealized_change": "평가손익 변동(DERIVED) = 변동 − 실현손익 — 증권사 마감 차이에서 러너 원장 실현손익을 뺀 파생값",
            "periods": "기간 변동 = 기간 끝 값(오늘이면 오늘 마감 기록, 없으면 증권사 잔고 지금 값 — 잠정) − 기간 시작 전 마지막 마감(개설 기준 세션 이전이면 개설 금액); 주 = ISO 주(월요일 시작), 달 = 지난달 마지막 마감부터",
            "fees": "수수료 = 증권사 그날 합계(국장 금일제비용, 세금 포함); 미장은 증권사가 적지 않아 비고, 러너 원장의 배분 수수료(RUNNER_ACCRUED)는 따로",
            "restored": "복원 마감(RESTORED_FROM_BROKER_FILLS) = 개설 금액 − 매수 금액 + 매도 금액 − 수수료(그 세션까지 체결 전부) + 그 세션 마감 보유 수량 × 그 세션 일봉 종가; 체결 금액 = 체결 통보 수량 × 체결가, 통보 없이 증권사 일별 주문 행으로 센 체결은 주문 전체를 그 행의 체결 수량 × 평균가로; 증권사 마감 기록이 있는 날은 그 기록이 우선",
            "fees_restored": "복원 수수료(PAPER_COST_SCHEDULE) = 모의투자 수수료표(국장 대회 규정 수수료 + 매도 제세금, 미장 해외 수수료표)로 체결마다 계산 — 모의 계좌는 증권사가 그날 수수료를 적지 않음(국장 0으로 읽힘)",
            "trade_sale": "매도 1건 = 한 로트가 한 매도 주문으로 한 세션에 판 것(증권사 부분 체결은 합침, 같은 날 두 주문이면 두 건, 한 주문이 두 로트를 팔면 로트마다 한 건)",
            "trade_result": "승(익절) = 수수료 · 세금 뺀 실현손익이 판 주식 원가의 +본절 폭 초과, 패(손절) = −본절 폭 미만, 그 사이 = 본절(건수에만 셈); 본절 폭 = 그 시장 왕복 비용 + 체결 미끄러짐 0.2%p — 국장 ±0.5%, 미장 ±0.8%; 승률 = 승 ÷ 매도 건수 × 100; 수수료 · 세금 = 러너 로트 원장이 배분한 값(모의 수수료표, 증권사 수수료 정정 반영)",
            "trade_payoff": "손익비 = 평균 이익 ÷ 평균 손실의 크기(소수 둘째 자리, 반올림); 이익 · 손실 매도 한쪽이 없으면 내지 않음",
            "trade_drawdown": "최대 낙폭 = 기간 변동의 시작 값부터 그 기간 마감 곡선(오늘은 잠정 값)에서 앞선 최고점 대비 가장 깊이 내려간 폭과 그 최고점 대비 비율; 값 없는 세션은 건너뛰고 수를 셈",
            "trade_setup": "셋업 = 그 로트를 연 체결 세션까지의 러너 후보 일지(그 종목 · 전략 판본) 가장 최근 행의 셋업",
        }),
    );
}

/// `ui.runtime_pnl.v1` of `market`'s paper account under `calendar` at `now_us` (the core of
/// [`read`], public so a fixture can hand it a calendar).
pub fn paper(
    config: &super::RuntimeConfig,
    names: &NameIndex,
    reads: Option<&crate::surface_http::analysis::InstrumentReads>,
    market: Option<&str>,
    calendar: Result<Arc<dyn MarketCalendar + Send + Sync>, String>,
    now_us: i64,
) -> Answer {
    let market = check_market(market)?;
    let market_id = if market == "US" {
        MarketId::Us
    } else {
        MarketId::Kr
    };
    let now_ns = now_us.saturating_mul(1_000);
    let opened = open_all(config);
    let mut files = opened.files.clone();
    let mut data = shell(market, "paper", "BROKER_ACCOUNT_DAY");
    data.insert(
        "basis_text".into(),
        json!(
            "증권사 계좌 마감 기록 — 세션마다 마감 뒤 첫 완전한 잔고 조회의 총평가금액; 기록이 없는 지난 세션은 증권사 체결 내역과 그날 종가로 복원(날마다 기준을 적음)"
        ),
    );
    data.insert(
        "close_bases".into(),
        json!([
            BROKER_ACCOUNT_DAY,
            RESTORED_FROM_BROKER_FILLS,
            BROKER_BALANCE_NOW
        ]),
    );
    data.insert("flows_unknown".into(), json!(false));
    data.insert(
        "currency".into(),
        json!(if market == "US" { "USD" } else { "KRW" }),
    );
    rules(&mut data);
    let mut defects = Vec::new();
    let home = match portfolio::home_for(&opened, market, None)? {
        Ok(home) => home,
        Err(reason) => {
            let why = why("DESK_PNL_NO_ACCOUNT", &[], Some(&reason));
            return Ok((blank_rest(data, &why), files));
        }
    };
    let account_id = home.account.account_id.clone();
    data.insert("account_id".into(), json!(account_id));
    data.insert("currency".into(), json!(home.account.currency));
    let calendar = match calendar {
        Ok(calendar) => calendar,
        Err(reason) => {
            let why = why("DESK_PNL_NO_CALENDAR", &[], Some(&reason));
            return Ok((blank_rest(data, &why), files));
        }
    };
    // The baseline.
    let record = match opening(home.state_dir, &account_id) {
        Ok(record) => record,
        Err(why) => return Ok((blank_rest(data, &why), files)),
    };
    files.push(SourceFile {
        name: "paper_account_openings",
        path: home
            .state_dir
            .join(crate::shadow_config::PAPER_ACCOUNT_OPENINGS_FILE)
            .display()
            .to_string(),
        mtime: None,
        status: SourceStatus::Ok,
        blank_reason: None,
    });
    let unanswered = |e: stock_data::error::KernelError| format!("거래소 달력이 답하지 못함 — {e}");
    let baseline_session = match calendar.latest_completed_session(record.opened_at_ns) {
        Ok(Some(session)) => session,
        Ok(None) | Err(_) => {
            let why = why(
                "DESK_PNL_NO_CALENDAR",
                &[],
                Some("개설 시각의 마지막 완료 세션을 달력이 답하지 못함"),
            );
            return Ok((blank_rest(data, &why), files));
        }
    };
    let amount = Amt::new(
        i128::from(record.opening_cash.raw()),
        record.opening_cash.scale(),
    );
    data.insert(
        "baseline".into(),
        json!({
            "amount": amount.text(),
            "at": at_ns(record.opened_at_ns),
            "opened_on": local_date(market, record.opened_at_ns),
            "session": ymd(baseline_session),
            "source": "PAPER_OPENING_RECORD",
            "source_tr": record.deposit_source_tr,
            "source_as_of": at_ns(record.deposit_as_of_ns),
        }),
    );
    // Today and the last closed session.
    let (today, last_closed) =
        match sessions_at(calendar.as_ref(), market_id, now_ns).and_then(|(today, _)| {
            calendar
                .latest_completed_session(now_ns)
                .map_err(unanswered)?
                .map(|closed| (today, closed))
                .ok_or_else(|| "거래소 달력에 완료된 세션 없음".to_string())
        }) {
            Ok(pair) => pair,
            Err(reason) => {
                let why = why("DESK_PNL_NO_CALENDAR", &[], Some(&reason));
                return Ok((blank_rest(data, &why), files));
            }
        };
    data.insert("last_closed_session".into(), json!(ymd(last_closed)));
    // The sessions from the baseline session on, each with its row.
    let mut sessions = Vec::new();
    let mut unanswered_days = Vec::new();
    let mut day = baseline_session;
    while day <= today.max(last_closed) {
        match calendar.is_open_day(day) {
            Some(true) => sessions.push(day),
            Some(false) => {}
            None => unanswered_days.push(day),
        }
        let Some(next) = day.succ_opt() else { break };
        day = next;
    }
    let mut rows: BTreeMap<NaiveDate, AccountDay> = BTreeMap::new();
    for session in &sessions {
        if let Some(row) =
            day_records::account_day(home.runtime, &ymd(*session), &account_id, market)
                .map_err(|error| Refused::Unavailable(format!("러너 DB 읽기 실패 — {error}")))?
        {
            rows.insert(*session, row);
        }
    }
    // Each recorded close's newest correction (generation 31, `account_day_restatement`).
    let mut corrections: BTreeMap<NaiveDate, AccountDayRestatement> = BTreeMap::new();
    for session in rows.keys() {
        if let Some(newest) =
            day_records::account_day_restatements(home.runtime, &ymd(*session), &account_id, market)
                .map_err(|error| Refused::Unavailable(format!("러너 DB 읽기 실패 — {error}")))?
                .pop()
        {
            corrections.insert(*session, newest);
        }
    }
    let first_recorded = rows.keys().next().copied();
    // The fills: their instants, the realized replay and the broker fills, in one snapshot.
    let tx = home.runtime.unchecked_transaction().map_err(sql_refused)?;
    let times = portfolio::fill_instants(&tx, home.execution, &account_id, &mut defects)
        .map_err(sql_refused)?;
    let replayed = account_fills(&tx, &times, &account_id, &mut defects)?;
    let setups = match &replayed {
        Ok(fills) => lot_setups(&tx, market, fills, &times),
        Err(_) => BTreeMap::new(),
    };
    let costs = paper_costs(opened.instruments.paper_decl(&account_id), market);
    let schedule = costs.as_ref().map(schedule_version).map_err(Clone::clone);
    let fills = broker_fills(
        &tx,
        &account_id,
        market,
        record.opened_at_ns,
        &times,
        &costs,
        record.opening_cash.scale(),
    );
    tx.finish().map_err(sql_refused)?;
    data.insert("restored_fills".into(), fills_json(&fills));
    // Every session after the baseline session, restored from the broker's fills.
    let restorable: Vec<NaiveDate> = sessions
        .iter()
        .copied()
        .filter(|s| *s > baseline_session)
        .collect();
    let restored: BTreeMap<NaiveDate, Restored> = match &fills {
        Ok(fills) => {
            let mut lake = LakeCloses {
                reads,
                instruments: &opened.instruments,
                market,
                depth: sessions.len() + 5,
                now_ns,
                listing: None,
                tails: BTreeMap::new(),
            };
            restore(amount, fills, &restorable, &mut |instrument, session| {
                lake.close(instrument, session)
            })
        }
        Err(why) => restorable
            .iter()
            .map(|s| {
                (
                    *s,
                    Restored {
                        total: Err(why.clone()),
                        cash: Err(why.clone()),
                        holdings_value: Err(why.clone()),
                        fees: Err(why.clone()),
                        fills: 0,
                        fills_through: 0,
                        price_sources: BTreeMap::new(),
                        prices: Vec::new(),
                    },
                )
            })
            .collect(),
    };
    let mut points: Vec<Point> = sessions
        .iter()
        .filter(|s| **s <= last_closed)
        .map(|s| close_point(*s, rows.get(s), first_recorded, restored.get(s), &schedule))
        .map(
            |point| match (rows.get(&point.date), corrections.get(&point.date)) {
                (Some(row), Some(newest)) => restated_point(point, row, newest),
                _ => point,
            },
        )
        .collect();
    // Today before its close is recorded: the broker book's total now.
    let recorded_today = today <= last_closed && rows.contains_key(&today);
    if !recorded_today && today >= baseline_session && sessions.contains(&today) {
        // A US session closed and not recorded yet waits for KIS's overnight batch
        // (`composition::lot_notes`): its value now is provisional for that cause.
        let unsettled = (market_id == MarketId::Us)
            .then(|| {
                super::broker_book::UnsettledUsClose::at(
                    calendar.as_ref(),
                    now_ns,
                    rows.keys().next_back().copied(),
                )
            })
            .flatten();
        let (book, file) = super::broker_book::block_in(
            home.state_dir,
            opened.instruments.paper_decl(&account_id),
            now_ns,
            market,
            &account_id,
            &home.account.currency,
            names,
            unsettled,
        );
        files.push(file);
        let mut live = live_point(
            &book,
            market,
            today,
            restored_extra(restored.get(&today), &schedule),
        );
        if let Some(unsettled) = unsettled.filter(|u| u.session == today) {
            let read_ns = live
                .read_at
                .as_str()
                .and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok())
                .and_then(|t| t.timestamp_nanos_opt())
                .unwrap_or(now_ns);
            live.extra.insert(
                PROVISIONAL_REASON.into(),
                why(
                    "DESK_PNL_US_SETTLE_PENDING",
                    &[("session", ymd(today))],
                    Some(&unsettled.words(read_ns)),
                ),
            );
        } else if book["cash"]["total_eval_provisional"].as_bool() == Some(true) {
            // During the session too (O-26 #3): the total carries execd's flow estimates — the
            // cash cell names the pieces (`paper::us_total_estimated`).
            let detail = book["cash"]["total_eval_provisional_reason"]["text"]
                .as_str()
                .map(str::to_string);
            live.extra.insert(
                PROVISIONAL_REASON.into(),
                why(
                    "DESK_PNL_US_ESTIMATED_FLOWS",
                    &[("session", ymd(today))],
                    detail.as_deref(),
                ),
            );
        }
        match points.last_mut() {
            Some(last) if last.date == today => *last = live,
            _ => points.push(live),
        }
    }
    for day in &unanswered_days {
        defects.push(Defect {
            table: "calendar",
            key: ymd(*day),
            reason: "거래소 달력이 이 날의 개장 여부를 답하지 못함 — 세션 목록에서 뺌".into(),
        });
    }
    // Realized and accrued fees, dated.
    let (realized, accrued, mut block) = match &replayed {
        Ok(fills) => date_fills(fills, market, record.opened_at_ns),
        Err(why) => (
            Realized::Blank(why.clone()),
            Err(why.clone()),
            json!({"basis": "LOT_LEDGER_PER_FILL", "sells": null, "sells_blank_reason": why}),
        ),
    };
    let sales = match &replayed {
        Ok(fills) => trades(fills, market, record.opened_at_ns, &setups),
        Err(why) => Err(why.clone()),
    };
    if home.execution.is_none() {
        defects.push(Defect {
            table: "fills",
            key: account_id.clone(),
            reason: "execution.sqlite 를 읽지 못해 체결 통보 시각 없음 — 이름 있는 체결의 날짜를 가르지 못함".into(),
        });
    }
    name_sales(&mut block, names, market);
    data.insert("realized".into(), block);
    let series = Series {
        points,
        start: Start::Baseline {
            amount,
            session: baseline_session,
        },
        realized,
        accrued,
        today,
        period_realized: None,
    };
    series.put(&mut data);
    let mut stats = series.trade_stats(&sales, false);
    name_trades(&mut stats, names, market);
    data.insert("trade_stats".into(), stats);
    data.insert("row_defects".into(), portfolio::defects_json(&defects));
    let mut data = Value::Object(data);
    blank::reason_nulls(&mut data, |key| {
        blank::not_applicable(format!("{key} — 이 계좌 답에 해당 없음"))
    });
    Ok((data, files))
}

/// `data` with every series block null for `why`.
fn blank_rest(mut data: Map<String, Value>, why: &Value) -> Value {
    for key in [
        "baseline",
        "days",
        "today",
        "periods",
        "curve",
        "months",
        "realized",
        "trade_stats",
    ] {
        data.entry(key.to_string()).or_insert(Value::Null);
        if data[key].is_null() {
            data.insert(format!("{key}_blank_reason"), why.clone());
        }
    }
    for key in ["account_id", "last_closed_session"] {
        if !data.contains_key(key) {
            data.insert(key.into(), Value::Null);
            data.insert(format!("{key}_blank_reason"), why.clone());
        }
    }
    data.insert("row_defects".into(), json!([]));
    data.insert("blank_reason".into(), why.clone());
    Value::Object(data)
}

// ── toss: the published account model ───────────────────────────────────────

/// `ui.runtime_pnl.v1` of the Toss account's `market` from the published `ui.account.v1`
/// `data` (`curve.markets.<M>.points` and `markets.<M>.realized`, `account_toss`): the same
/// shape on the samples' days, its basis `TOSS_PNL_SAMPLE`. The curve's rise and fall carries
/// deposits and withdrawals (`flows_unknown`: the producer keeps no flow-adjusted curve), the
/// realized figures are the published windows only, and no fee is in the samples.
pub fn toss(account: Option<&Value>, market: &str) -> Value {
    let mut data = shell(market, "toss", "TOSS_PNL_SAMPLE");
    data.insert(
        "basis_text".into(),
        json!("토스 계좌 시장별 일별 표본(그 시장 통화의 현금 + 보유 평가, KST 날짜) — 오늘은 실시간 스냅샷(잠정)"),
    );
    data.insert("flows_unknown".into(), json!(true));
    data.insert("period_label".into(), json!("입출금 포함"));
    data.insert("account_id".into(), Value::Null);
    data.insert(
        "account_id_blank_reason".into(),
        blank::not_applicable("토스 실계좌 — 계좌 번호는 화면에 싣지 않음"),
    );
    data.insert("baseline".into(), Value::Null);
    data.insert(
        "baseline_blank_reason".into(),
        blank::not_applicable("토스 계좌는 개설 기록이 없음 — 기간 시작은 첫 표본"),
    );
    rules(&mut data);
    let Some(account) = account else {
        let why = why("DESK_PNL_TOSS_NOT_PUBLISHED", &[], None);
        return blank_rest(data, &why);
    };
    let curve = &account["curve"]["markets"][market];
    let currency = curve["currency"].clone();
    data.insert("currency".into(), currency);
    let Some(raw_points) = curve["points"].as_array() else {
        let why = why(
            "DESK_PNL_TOSS_NOT_PUBLISHED",
            &[],
            curve["blank_reason"].as_str().or(Some("시장 곡선 칸 없음")),
        );
        return blank_rest(data, &why);
    };
    let fees_why = why("DESK_PNL_TOSS_FEES_NOT_PUBLISHED", &[], None);
    let mut points = Vec::new();
    for raw in raw_points {
        let Some(date) = raw["date"]
            .as_str()
            .and_then(|d| NaiveDate::parse_from_str(d, "%Y-%m-%d").ok())
        else {
            continue;
        };
        let value = raw["value"].as_str().and_then(Amt::parse).ok_or_else(|| {
            let detail = raw["blank_reason"]
                .as_str()
                .map(str::to_string)
                .unwrap_or_else(|| {
                    raw["blank_reason"]["text"]
                        .as_str()
                        .unwrap_or("")
                        .to_string()
                });
            why(
                "DESK_PNL_TOSS_NO_VALUE",
                &[("date", ymd(date))],
                Some(&detail),
            )
        });
        let valued = value.is_ok();
        points.push(Point {
            date,
            value,
            provisional: raw["basis"] == "LIVE_SNAPSHOT",
            source: raw["basis"].clone(),
            read_at: Value::Null,
            fees: Err(fees_why.clone()),
            fees_basis: Value::Null,
            basis: valued.then_some(TOSS_PNL_SAMPLE),
            extra: Map::new(),
        });
    }
    // The follow-up samples every KST day: a day between two samples without one is a gap point,
    // so no change spans it.
    points.sort_by_key(|p| p.date);
    let mut filled: Vec<Point> = Vec::with_capacity(points.len());
    for point in points {
        if let Some(last) = filled.last().map(|p| p.date) {
            let mut day = last.succ_opt();
            while let Some(missing) = day.filter(|d| *d < point.date) {
                let why = why(
                    "DESK_PNL_TOSS_NO_VALUE",
                    &[("date", ymd(missing))],
                    Some("그날 표본 없음"),
                );
                filled.push(Point {
                    date: missing,
                    value: Err(why),
                    provisional: false,
                    source: Value::Null,
                    read_at: Value::Null,
                    fees: Err(fees_why.clone()),
                    fees_basis: Value::Null,
                    basis: None,
                    extra: Map::new(),
                });
                day = missing.succ_opt();
            }
        }
        filled.push(point);
    }
    let points = filled;
    let realized = &account["markets"][market]["realized"];
    let mut windows = BTreeMap::new();
    for name in ["today", "week", "month", "year"] {
        let period = &realized["periods"][name];
        let amount = period["amount"]
            .as_str()
            .and_then(Amt::parse)
            .ok_or_else(|| {
                let detail = period["blank_reason"]
                    .as_str()
                    .or_else(|| realized["blank_reason"].as_str())
                    .unwrap_or("토스 실현손익 칸 없음");
                why("DESK_PNL_TOSS_REALIZED_NOT_PUBLISHED", &[], Some(detail))
            });
        windows.insert(name.to_string(), amount);
    }
    let today = points.last().map(|p| p.date).or_else(|| {
        realized["today"]
            .as_str()
            .and_then(|d| NaiveDate::parse_from_str(d, "%Y-%m-%d").ok())
    });
    let Some(today) = today else {
        let why = why(
            "DESK_PNL_TOSS_NO_VALUE",
            &[("date", "없음".into())],
            Some("표본 0건"),
        );
        return blank_rest(data, &why);
    };
    data.insert(
        "last_closed_session".into(),
        json!(
            points
                .iter()
                .rev()
                .find(|p| !p.provisional)
                .map(|p| ymd(p.date))
        ),
    );
    data.insert(
        "realized".into(),
        json!({"basis": "TOSS_FIFO_WINDOWS", "tz_basis": realized["tz_basis"], "today": realized["today"],
               "sells": null, "sells_blank_reason": why("DESK_PNL_TOSS_REALIZED_NOT_PUBLISHED", &[], None)}),
    );
    let series = Series {
        points,
        start: Start::FirstSample,
        realized: Realized::Blank(why("DESK_PNL_TOSS_REALIZED_NOT_PUBLISHED", &[], None)),
        accrued: Err(fees_why),
        today,
        period_realized: Some(windows),
    };
    series.put(&mut data);
    data.insert(
        "trade_stats".into(),
        series.trade_stats(
            &Err(why("DESK_PNL_TOSS_REALIZED_NOT_PUBLISHED", &[], None)),
            true,
        ),
    );
    data.insert("row_defects".into(), json!([]));
    let mut data = Value::Object(data);
    blank::reason_nulls(&mut data, |key| {
        blank::not_applicable(format!("{key} — 토스 표본에 해당 없음"))
    });
    data
}

// ── the route ───────────────────────────────────────────────────────────────

/// `ui.runtime_pnl.v1` of `market` and `account` (`paper`, the default, or `toss`) at `now_us`.
pub fn read(store: &Store, market: Option<&str>, account: Option<&str>, now_us: i64) -> Answer {
    let market = check_market(market)?;
    match account.unwrap_or("paper") {
        "paper" => {
            let market_id = if market == "US" {
                MarketId::Us
            } else {
                MarketId::Kr
            };
            let calendar =
                super::super::outlook::shadow(store.runtime_config()).and_then(|(shadow, _)| {
                    shadow.market_calendar(market_id).ok_or_else(|| {
                        format!("배포 설정(--shadow-config)에 {market} 거래소 달력 없음")
                    })
                });
            paper(
                store.runtime_config(),
                &store.names(),
                Some(store.instrument()),
                Some(market),
                calendar,
                now_us,
            )
        }
        "toss" => {
            let published = store.model(Model::Account);
            let envelope: Option<Value> = serde_json::from_slice(&published.body).ok();
            let data = envelope
                .as_ref()
                .and_then(|e| e.get("data"))
                .filter(|d| d.is_object());
            let file = SourceFile {
                name: "toss_account_model",
                path: crate::surface_http::account_toss::ACCOUNT.to_string(),
                mtime: Some(published.generated_at.clone()),
                status: if data.is_some() {
                    SourceStatus::Ok
                } else {
                    SourceStatus::Missing
                },
                blank_reason: data
                    .is_none()
                    .then(|| "토스 계좌 모델이 아직 게시되지 않음".to_string()),
            };
            Ok((toss(data, market), vec![file]))
        }
        _ => Err(Refused::Invalid(
            "INVALID_ACCOUNT",
            "account 는 paper 또는 toss".into(),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn no_schedule() -> Result<String, Value> {
        Err(why("DESK_PNL_RESTORE_NO_FEE_SCHEDULE", &[], Some("test")))
    }

    fn d(month: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, month, day).unwrap()
    }

    #[test]
    fn every_code_is_registered_and_reads_back() {
        let owner = stock_reasons::Owner::from_id(OWNER).unwrap();
        for code in REASON_CODES {
            assert!(
                stock_reasons::Reason::parse(owner, code).is_some(),
                "{code} is not in registry/desk.toml"
            );
        }
        for text in [
            "DESK_PNL_NO_DAY_ROW{session=2026-10-23}",
            "DESK_PNL_BEFORE_RECORDING{session=2026-10-20}",
            "DESK_PNL_BROKER_READ_STALE{session=2026-10-27,read_on=2026-10-26}",
            "DESK_PNL_REALIZED_UNDATED{fills=2}",
            "DESK_PNL_REALIZED_REPLAY_REFUSED{instrument=KR:005930}",
            "DESK_PNL_TOSS_NO_VALUE{date=2026-10-20}",
            "DESK_PNL_FIRST_SAMPLE{date=2026-10-20}",
            "DESK_PNL_BASELINE_SESSION{session=2026-10-19}",
        ] {
            assert!(
                stock_reasons::ReasonRef::parse_text(owner, text).is_some(),
                "{text}"
            );
        }
        let reason = why(
            "DESK_PNL_NO_DAY_ROW",
            &[("session", "2026-10-23".into())],
            None,
        );
        assert_eq!(
            reason["reason_code"],
            "DESK_PNL_NO_DAY_ROW{session=2026-10-23}"
        );
        assert_eq!(reason["cause"]["code"], "DESK_PNL_NO_DAY_ROW");
        assert!(reason["text"].as_str().unwrap().contains("2026-10-23"));
        assert!(!reason["text"].as_str().unwrap().contains('{'));
    }

    #[test]
    fn amounts_are_exact_across_scales() {
        let a = Amt::parse("100000.0000").unwrap();
        let b = Amt::parse("98657.73000000").unwrap();
        assert_eq!(b.sub(a).unwrap().text(), "-1342.27000000");
        assert_eq!(Amt::parse("-12").unwrap().text(), "-12");
        assert!(Amt::parse("1e5").is_none());
        assert_eq!(
            pct_of(Amt::new(-3_043_471, 0), Amt::new(99_998_975, 0)).as_deref(),
            Some("-3.04")
        );
    }

    fn fill(id: &str, sell: bool, realized: i128, at: Option<(i64, FillInstant)>) -> DatedFill {
        DatedFill {
            fill_id: id.into(),
            instrument_id: "KR:005930".into(),
            sell,
            realized: Amt::new(realized, 0),
            basis: Amt::new(if sell { 10_000 } else { 0 }, 0),
            fee: Amt::new(10, 0),
            at,
            lots: if sell {
                vec![lot("L1", "S12_STRUCTURE_PULLBACK", realized, 10_000)]
            } else {
                Vec::new()
            },
        }
    }

    /// A lot's share of a sell: `realized` and `basis` in won, its pin's strategy at 1.0.0.
    fn lot(id: &str, strategy: &str, realized: i128, basis: i128) -> SaleLot {
        SaleLot {
            lot_id: id.into(),
            strategy: strategy.into(),
            package_version: "1.0.0".into(),
            human: strategy == "HUMAN_MANUAL",
            opened_by: Some(format!("open-{id}")),
            realized: Amt::new(realized, 0),
            basis: Amt::new(basis, 0),
        }
    }

    /// 2026-10-21 01:00 UTC (10:00 KST) + `h` hours.
    fn kst_10_21(h: i64) -> i64 {
        1_792_544_400_000_000_000 + h * 3_600_000_000_000
    }

    /// An unnamed sell is dated by the instant execd observed its order row (`EXECD_SEEN`), a
    /// named one by its fill notice (`BROKER_FILL`); a fill before the opening is left out.
    #[test]
    fn an_unnamed_sell_is_dated_by_when_execd_saw_its_row() {
        let fills = [
            fill(
                "kis-paper:1",
                false,
                0,
                Some((kst_10_21(0), FillInstant::Notice)),
            ),
            fill(
                "kis-paper:2",
                true,
                500,
                Some((kst_10_21(1), FillInstant::Notice)),
            ),
            fill(
                "unnamed:kis-paper:20261021:0000045553:3",
                true,
                -200,
                Some((kst_10_21(24), FillInstant::Observed)),
            ),
            fill(
                "old",
                true,
                999,
                Some((kst_10_21(-48), FillInstant::Notice)),
            ),
        ];
        let (realized, accrued, block) = date_fills(&fills, "KR", kst_10_21(-1));
        let Realized::ByDate(days) = realized else {
            panic!("dated")
        };
        assert_eq!(days[&d(10, 21)], (Amt::new(500, 0), 1));
        assert_eq!(days[&d(10, 22)], (Amt::new(-200, 0), 1));
        assert_eq!(accrued.unwrap()[&d(10, 21)], Amt::new(20, 0));
        let sells = block["sells"].as_array().unwrap();
        assert_eq!(sells.len(), 2);
        assert_eq!(
            sells[1]["fill_id"],
            "unnamed:kis-paper:20261021:0000045553:3"
        );
        assert_eq!(sells[1]["date_source"], "EXECD_SEEN");
        assert_eq!(sells[1]["session"], "2026-10-22");
        assert_eq!(sells[0]["date_source"], "BROKER_FILL");
        assert_eq!(block["before_opening_fills"], 1);
        assert_eq!(block["date_sources"]["EXECD_SEEN"], 1);
    }

    /// 정민님 10-29 "뭔 매도 62건이냐": one take-profit order filled in many pieces is one sell —
    /// a day's sells count its sell orders (`sell_order_key`), named fills and an unnamed step of
    /// the same ODNO (zeros or not) alike; the realized sum is every fill's.
    #[test]
    fn a_days_sells_count_orders_not_partial_fills() {
        let at = |m: i64| Some((kst_10_21(1) + m * 60_000_000_000, FillInstant::Notice));
        let fills = [
            fill("kis-paper:20261021:12885:093811:11:26550", true, 100, at(0)),
            fill("kis-paper:20261021:12885:093814:25:26600", true, 200, at(1)),
            fill("unnamed:kis-paper:20261021:0000012885:44", true, 50, at(2)),
            fill("kis-paper:20261021:12901:094500:5:26700", true, 30, at(3)),
            fill("kis-paper:20261021:12885:093900:3:26550", false, 0, at(4)),
        ];
        let (realized, _, block) = date_fills(&fills, "KR", kst_10_21(-1));
        let Realized::ByDate(days) = realized else {
            panic!("dated")
        };
        assert_eq!(
            days[&d(10, 21)],
            (Amt::new(380, 0), 2),
            "two sell orders, four fills"
        );
        assert_eq!(
            block["sells"].as_array().unwrap().len(),
            4,
            "every fill still listed"
        );
        assert_eq!(
            sell_order_key("unnamed:kis-paper:20261021:0000012885:44"),
            sell_order_key("kis-paper:20261021:12885:093811:11:26550")
        );
        assert_eq!(sell_order_key("toss:abc"), "toss:abc");
        // The 판매수익 lists: the day's four sell fills of one name are one row, summed.
        let day = &block["sales_days"][0];
        assert_eq!(day["session"], "2026-10-21");
        assert_eq!(day["realized"], "380");
        assert_eq!(day["orders"], 2);
        let row = &day["instruments"][0];
        assert_eq!(row["instrument_id"], "KR:005930");
        assert_eq!(row["realized"], "380");
        assert_eq!(row["basis"], "40000");
        assert_eq!(row["pct"], "0.95");
        assert_eq!(day["instruments"].as_array().unwrap().len(), 1);
        let month = &block["sales_months"][0];
        assert_eq!(month["month"], "2026-10");
        assert_eq!(month["realized"], "380");
        assert_eq!(month["instruments"][0]["days"], 1);
    }

    #[test]
    fn a_sell_without_an_instant_blanks_every_days_realized() {
        let fills = [
            fill("a", true, 500, Some((kst_10_21(1), FillInstant::Notice))),
            fill("unnamed:x:1", true, 1, None),
        ];
        let (realized, accrued, _) = date_fills(&fills, "KR", 0);
        let Realized::Blank(why) = realized else {
            panic!("blank")
        };
        assert_eq!(why["reason_code"], "DESK_PNL_REALIZED_UNDATED{fills=1}");
        assert!(accrued.is_err());
    }

    fn close(date: NaiveDate, total: i128) -> Point {
        Point {
            date,
            value: Ok(Amt::new(total, 0)),
            provisional: false,
            source: json!("VTTC8434R"),
            read_at: Value::Null,
            fees: Ok(Amt::new(1, 0)),
            fees_basis: json!("BROKER_DAY_FEES_INCL_TAX"),
            basis: Some(BROKER_ACCOUNT_DAY),
            extra: Map::new(),
        }
    }

    fn series(points: Vec<Point>, today: NaiveDate) -> Series {
        Series {
            points,
            start: Start::Baseline {
                amount: Amt::new(1_000, 0),
                session: d(10, 19),
            },
            realized: Realized::ByDate(BTreeMap::from([(d(10, 21), (Amt::new(30, 0), 1))])),
            accrued: Ok(BTreeMap::new()),
            today,
            period_realized: None,
        }
    }

    #[test]
    fn a_gap_blanks_its_change_and_the_next_and_the_period_names_the_missing_session() {
        let gap = close_point(d(10, 21), None, Some(d(10, 20)), None, &no_schedule());
        let s = series(
            vec![
                close_point(d(10, 19), None, Some(d(10, 20)), None, &no_schedule()),
                close(d(10, 20), 1_100),
                gap,
                close(d(10, 22), 1_050),
                close(d(10, 26), 1_200),
            ],
            d(10, 26),
        );
        let rows = s.day_rows();
        assert_eq!(
            rows[0]["change_blank_reason"]["cause"]["code"],
            "DESK_PNL_BASELINE_SESSION"
        );
        assert_eq!(
            rows[0]["close_total_blank_reason"]["reason_code"],
            "DESK_PNL_BEFORE_RECORDING{session=2026-10-19}"
        );
        // The session after the baseline session compares with the baseline.
        assert_eq!(
            (rows[1]["change"].as_str(), rows[1]["change_from"].as_str()),
            (Some("100"), Some("BASELINE"))
        );
        assert_eq!(rows[1]["change_pct"], "10.00");
        assert_eq!(
            rows[2]["blank_reason"]["reason_code"],
            "DESK_PNL_NO_DAY_ROW{session=2026-10-21}"
        );
        assert_eq!(rows[2]["realized"], "30");
        // The day after a gap has no previous close.
        assert!(rows[3]["change"].is_null());
        assert_eq!(
            rows[3]["change_blank_reason"]["reason_code"],
            "DESK_PNL_NO_DAY_ROW{session=2026-10-21}"
        );
        let periods = s.periods();
        // The week of 10-26 starts after Friday 10-23, which has no point: the last before Monday
        // is 10-22.
        assert_eq!(periods["week"]["from_session"], "2026-10-22");
        assert_eq!(periods["week"]["change"], "150");
        assert_eq!(periods["since_opening"]["change"], "200");
        assert_eq!(periods["since_opening"]["realized"], "30");
        assert_eq!(periods["since_opening"]["unrealized_change"], "170");
        let curve = s.curve();
        assert_eq!(curve["week"].as_array().unwrap().len(), 2);
        assert_eq!(curve["week"][0]["sessions_with_record"], 2);
        // A month whose previous close is missing is blank naming it.
        let s = series(
            vec![
                close_point(d(10, 19), None, None, None, &no_schedule()),
                close(d(10, 20), 1),
            ],
            d(11, 2),
        );
        let mut s = s;
        s.points.push(close_point(
            d(10, 30),
            None,
            Some(d(10, 20)),
            None,
            &no_schedule(),
        ));
        s.points.push(close(d(11, 2), 5));
        let months = s.months();
        let november = months.iter().find(|m| m["month"] == "2026-11").unwrap();
        assert!(november["change"].is_null());
        assert_eq!(
            november["change_blank_reason"]["reason_code"],
            "DESK_PNL_NO_DAY_ROW{session=2026-10-30}"
        );
        assert!(blank::reasonless_nulls(&Value::Array(months)).is_empty());
    }

    #[test]
    fn us_fees_are_blank_with_the_brokers_reason() {
        let row = AccountDay {
            session: "2026-10-27".into(),
            account_id: "US-PAPER-1".into(),
            market: "US".into(),
            currency: "USD".into(),
            scale: 4,
            total_eval_raw: 986_577_300,
            cash_raw: 1,
            orderable_raw: None,
            realized_pnl_raw: None,
            fees_raw: None,
            tax_raw: None,
            nav_raw: None,
            source: "US 합산".into(),
            as_of_ns: 1,
        };
        let point = close_point(d(10, 27), Some(&row), Some(d(10, 27)), None, &no_schedule());
        assert_eq!(point.value.unwrap().text(), "98657.7300");
        let why = point.fees.unwrap_err();
        assert_eq!(
            why["reason_code"],
            "DESK_PNL_BROKER_FEES_NOT_STATED{session=2026-10-27}"
        );
        assert!(why["text"].as_str().unwrap().contains("모의 해외"));
    }

    #[test]
    fn a_broker_read_of_another_day_is_not_todays_total() {
        let book = json!({"cash": {"total_eval": "100", "total_eval_as_of": "2026-10-26T07:00:00Z",
                                   "total_eval_source_tr": "VTTC8434R"}, "day": {}});
        let live = live_point(&book, "KR", d(10, 27), Map::new());
        assert_eq!(
            live.value.unwrap_err()["reason_code"],
            "DESK_PNL_BROKER_READ_STALE{session=2026-10-27,read_on=2026-10-26}"
        );
        let book = json!({"cash": {"total_eval": null, "total_eval_blank_reason": {"code": "UNJUDGEABLE", "text": "잔고 응답 없음"}}, "day": {}});
        let live = live_point(&book, "KR", d(10, 27), Map::new());
        let why = live.value.unwrap_err();
        assert_eq!(
            why["reason_code"],
            "DESK_PNL_NO_BROKER_TOTAL{session=2026-10-27}"
        );
        assert!(why["text"].as_str().unwrap().contains("잔고 응답 없음"));
    }

    fn bought(
        id: &str,
        instrument: &str,
        day: NaiveDate,
        qty: i128,
        notional: i128,
        fee: i128,
    ) -> BrokerFill {
        BrokerFill {
            id: id.into(),
            instrument_id: instrument.into(),
            sell: false,
            qty,
            session: Ok(day),
            notional: Ok(Amt::new(notional, 0)),
            fee: Ok(Amt::new(fee, 0)),
            events: 1,
            price_source: Some(BROKER_FILL_NOTICE),
        }
    }

    fn sold(
        id: &str,
        instrument: &str,
        day: NaiveDate,
        qty: i128,
        notional: i128,
        fee: i128,
    ) -> BrokerFill {
        BrokerFill {
            sell: true,
            ..bought(id, instrument, day, qty, notional, fee)
        }
    }

    /// `A` closes 110 on 10-21 and 120 on 10-22; `B` has no 10-22 close.
    fn lake(instrument: &str, session: NaiveDate) -> Result<(Amt, Value), Value> {
        match (instrument, session.day()) {
            ("A", 21) => Ok((Amt::new(110, 0), json!({"bar_day": "2026-10-21"}))),
            ("A", 22) => Ok((Amt::new(120, 0), json!({"bar_day": "2026-10-22"}))),
            _ => Err(why(
                "DESK_PNL_RESTORE_NO_CLOSE",
                &[("session", ymd(session)), ("instrument", instrument.into())],
                Some("그 세션 일봉 없음"),
            )),
        }
    }

    /// The cash path moves by every fill through the session, the shares held at its close are
    /// valued at that session's close, and a held name without one blanks the total — not the
    /// cash, not the session before.
    #[test]
    fn a_restored_close_is_cash_plus_shares_at_that_sessions_close() {
        let fills = [
            bought("a1", "A", d(10, 21), 10, 1_000, 1),
            sold("a2", "A", d(10, 22), 4, 480, 2),
            bought("b1", "B", d(10, 22), 5, 500, 1),
        ];
        let restored = restore(
            Amt::new(1_000_000, 0),
            &fills,
            &[d(10, 20), d(10, 21), d(10, 22)],
            &mut lake,
        );
        let before = &restored[&d(10, 20)];
        assert_eq!(before.total.as_ref().unwrap().text(), "1000000");
        assert_eq!(before.fees.as_ref().unwrap().text(), "0");
        assert_eq!((before.fills, before.fills_through), (0, 0));
        let first = &restored[&d(10, 21)];
        assert_eq!(first.cash.as_ref().unwrap().text(), "998999");
        assert_eq!(first.holdings_value.as_ref().unwrap().text(), "1100");
        assert_eq!(first.total.as_ref().unwrap().text(), "1000099");
        assert_eq!(first.prices[0]["qty"], "10");
        assert_eq!(first.prices[0]["close"], "110");
        assert_eq!(first.prices[0]["bar_day"], "2026-10-21");
        let second = &restored[&d(10, 22)];
        assert_eq!(second.cash.as_ref().unwrap().text(), "998976");
        assert_eq!(second.fees.as_ref().unwrap().text(), "3");
        assert_eq!((second.fills, second.fills_through), (2, 3));
        assert_eq!(
            second.total.as_ref().unwrap_err()["reason_code"],
            "DESK_PNL_RESTORE_NO_CLOSE{session=2026-10-22,instrument=B}"
        );
        // Every held name is listed: A at its close, B's close null with why, beside its shares.
        assert_eq!(second.prices.len(), 2);
        assert_eq!(second.prices[0]["close"], "120");
        assert_eq!(second.prices[1]["instrument_id"], "B");
        assert_eq!(second.prices[1]["qty"], "5");
        assert!(second.prices[1]["close"].is_null());
        assert_eq!(
            second.prices[1]["close_blank_reason"]["reason_code"],
            "DESK_PNL_RESTORE_NO_CLOSE{session=2026-10-22,instrument=B}"
        );
    }

    /// A fill without a broker price blanks its own session and every one after it, never the
    /// sessions before; a fill without a date blanks every session; more sold than bought is a
    /// missing fill, not a short.
    #[test]
    fn a_missing_input_blanks_only_the_sessions_it_reaches() {
        let mut unpriced = bought("o1", "A", d(10, 22), 1, 0, 0);
        unpriced.notional = Err(why(
            "DESK_PNL_RESTORE_NO_FILL_PRICE",
            &[("order", "kis-paper:20261022:0000004466".into())],
            Some("증권사 주문행에 평균 체결가 없음"),
        ));
        let fills = [bought("a1", "A", d(10, 21), 10, 1_000, 1), unpriced];
        let restored = restore(
            Amt::new(5_000, 0),
            &fills,
            &[d(10, 21), d(10, 22)],
            &mut lake,
        );
        assert_eq!(restored[&d(10, 21)].total.as_ref().unwrap().text(), "5099");
        assert_eq!(
            restored[&d(10, 22)].total.as_ref().unwrap_err()["reason_code"],
            "DESK_PNL_RESTORE_NO_FILL_PRICE{order=kis-paper:20261022:0000004466}"
        );
        let mut undated = sold("u", "A", d(10, 22), 1, 100, 1);
        undated.session = Err(why(
            "DESK_PNL_RESTORE_FILL_UNDATED",
            &[("fills", "1".into())],
            Some("u"),
        ));
        let fills = [bought("a1", "A", d(10, 21), 10, 1_000, 1), undated];
        let restored = restore(Amt::new(5_000, 0), &fills, &[d(10, 21)], &mut lake);
        assert_eq!(
            restored[&d(10, 21)].total.as_ref().unwrap_err()["reason_code"],
            "DESK_PNL_RESTORE_FILL_UNDATED{fills=1}"
        );
        let fills = [sold("s", "A", d(10, 21), 3, 300, 1)];
        let restored = restore(Amt::new(5_000, 0), &fills, &[d(10, 21)], &mut lake);
        assert_eq!(
            restored[&d(10, 21)].total.as_ref().unwrap_err()["reason_code"],
            "DESK_PNL_RESTORE_SHORT_HOLDING{session=2026-10-21,instrument=A}"
        );
    }

    /// A session with the broker's row keeps it and shows the restored fees beside; one without
    /// takes the restored close under its own basis; a failed restoration is blank with its
    /// reason and no basis.
    #[test]
    fn the_broker_row_wins_and_the_restored_close_fills_a_session_without_one() {
        let fills = [bought("a1", "A", d(10, 21), 10, 1_000, 13)];
        let restored = restore(
            Amt::new(5_000, 0),
            &fills,
            &[d(10, 21), d(10, 22)],
            &mut lake,
        );
        let schedule: Result<String, Value> = Ok("KR-KIS-PAPER-CONTEST-2026".to_string());
        let row = AccountDay {
            session: "2026-10-21".into(),
            account_id: "KR-PAPER-1".into(),
            market: "KR".into(),
            currency: "KRW".into(),
            scale: 0,
            total_eval_raw: 5_090,
            cash_raw: 1,
            orderable_raw: None,
            realized_pnl_raw: None,
            fees_raw: Some(0),
            tax_raw: None,
            nav_raw: None,
            source: "VTTC8434R".into(),
            as_of_ns: 1,
        };
        let broker = close_point(
            d(10, 21),
            Some(&row),
            Some(d(10, 21)),
            restored.get(&d(10, 21)),
            &schedule,
        );
        assert_eq!(broker.value.as_ref().unwrap().text(), "5090");
        assert_eq!(broker.basis, Some(BROKER_ACCOUNT_DAY));
        assert_eq!(broker.fees.as_ref().unwrap().text(), "0");
        assert_eq!(broker.extra["fees_restored"], "13");
        assert_eq!(broker.extra["fees_restored_basis"], PAPER_COST_SCHEDULE);
        assert_eq!(broker.extra["restored"]["total"], "5087");
        let gap = close_point(
            d(10, 22),
            None,
            Some(d(10, 21)),
            restored.get(&d(10, 22)),
            &schedule,
        );
        assert_eq!(gap.value.as_ref().unwrap().text(), "5187");
        assert_eq!(gap.basis, Some(RESTORED_FROM_BROKER_FILLS));
        assert_eq!(gap.fees_basis, PAPER_COST_SCHEDULE);
        assert_eq!(gap.extra["restored"]["fill_count"], 0);
        assert_eq!(gap.extra["restored"]["fills_through"], 1);
        let s = series(
            vec![
                close_point(d(10, 19), None, Some(d(10, 21)), None, &no_schedule()),
                broker,
                gap,
            ],
            d(10, 22),
        );
        let rows = s.day_rows();
        assert_eq!(rows[2]["close_basis"], RESTORED_FROM_BROKER_FILLS);
        assert_eq!(
            rows[2]["close_basis_text"],
            "증권사 체결 내역과 그날 종가로 복원"
        );
        assert_eq!(rows[2]["change"], "97");
        assert_eq!(rows[1]["close_basis"], BROKER_ACCOUNT_DAY);
        assert!(blank::reasonless_nulls(&Value::Array(rows)).is_empty());
        // The month and the periods sum the days' restored fees (the baseline session has none
        // and is not in them).
        let months = s.months();
        assert_eq!(months[0]["fees_restored"], "13");
        assert_eq!(months[0]["fees_restored_basis"], PAPER_COST_SCHEDULE);
        let periods = s.periods();
        assert_eq!(periods["since_opening"]["fees_restored"], "13");
        assert_eq!(periods["today"]["fees_restored"], "0");
        // A day without restored fees blanks its month, naming the day.
        let mut unpriced = bought("o1", "A", d(10, 22), 1, 0, 0);
        unpriced.fee = Err(why(
            "DESK_PNL_RESTORE_NO_FILL_PRICE",
            &[("order", "kis-paper:20261022:0000004466".into())],
            None,
        ));
        let gapped = restore(
            Amt::new(5_000, 0),
            &[bought("a1", "A", d(10, 21), 10, 1_000, 13), unpriced],
            &[d(10, 21), d(10, 22)],
            &mut lake,
        );
        let s = series(
            vec![
                close_point(d(10, 21), None, None, gapped.get(&d(10, 21)), &schedule),
                close_point(d(10, 22), None, None, gapped.get(&d(10, 22)), &schedule),
            ],
            d(10, 22),
        );
        let month = &s.months()[0];
        assert!(month["fees_restored"].is_null());
        let why_blank = &month["fees_restored_blank_reason"];
        assert_eq!(
            why_blank["reason_code"],
            "DESK_PNL_RESTORE_NO_FILL_PRICE{order=kis-paper:20261022:0000004466}"
        );
        assert!(
            why_blank["text"]
                .as_str()
                .unwrap()
                .starts_with("2026-10-22 세션")
        );
        assert!(blank::reasonless_nulls(&Value::Array(s.months())).is_empty());
        let missing = restore(
            Amt::new(5_000, 0),
            &[bought("b1", "B", d(10, 22), 1, 10, 1)],
            &[d(10, 22)],
            &mut lake,
        );
        let blank_day = close_point(d(10, 22), None, None, missing.get(&d(10, 22)), &schedule);
        assert_eq!(blank_day.basis, None);
        assert_eq!(
            blank_day.value.unwrap_err()["reason_code"],
            "DESK_PNL_RESTORE_NO_CLOSE{session=2026-10-22,instrument=B}"
        );
    }

    /// An order the broker's rows counted is priced at the rows' average, else at the average
    /// its sealed answer was restated with (the US 10-21 TNL/KBR/MPC/GFL shape), else nothing.
    #[test]
    fn an_order_takes_the_rows_average_then_the_restated_one() {
        use stock_domain::numeric::{Money, Price, Qty};
        let order = "kis-paper:20261021:0000045552";
        let totals = |notional: Option<i64>, average: Option<i64>, restated: Option<i64>| {
            crate::execution::OrderFillTotals {
                side: "BUY",
                cumulative: Qty::new(63, 0).unwrap(),
                notional: notional.map(|n| Money::new(n, 4).unwrap()),
                average: average.map(|a| Price::new(a, 4).unwrap()),
                restated_average: restated.map(|a| Price::new(a, 4).unwrap()),
            }
        };
        let rows = totals(Some(295_509_060), Some(4_690_620), Some(4_000_000));
        let (notional, average, source) = order_price(order, Some(&rows), 63).unwrap();
        assert_eq!(
            (notional.text().as_str(), average.text().as_str(), source),
            ("29550.9060", "469.0620", BROKER_ROW_AVERAGE)
        );
        let sealed = totals(None, None, Some(4_690_620));
        let (notional, _, source) = order_price(order, Some(&sealed), 63).unwrap();
        assert_eq!(
            (notional.text().as_str(), source),
            ("29550.9060", BROKER_ROW_RESTATED_AVERAGE)
        );
        let none = totals(None, None, None);
        assert_eq!(
            order_price(order, Some(&none), 63).unwrap_err()["reason_code"],
            "DESK_PNL_RESTORE_NO_FILL_PRICE{order=kis-paper:20261021:0000045552}"
        );
        assert_eq!(
            order_price(order, Some(&sealed), 62).unwrap_err()["reason_code"],
            "DESK_PNL_RESTORE_NO_FILL_PRICE{order=kis-paper:20261021:0000045552}"
        );
        assert!(order_price(order, None, 63).is_err());
    }

    /// A sell of `lots`, its figures their sums, at `at`.
    fn sell(id: &str, lots: Vec<SaleLot>, at: i64) -> DatedFill {
        let sum = |pick: fn(&SaleLot) -> Amt| {
            lots.iter()
                .fold(Amt::new(0, 0), |a, l| a.add(pick(l)).unwrap())
        };
        DatedFill {
            fill_id: id.into(),
            instrument_id: "005930".into(),
            sell: true,
            realized: sum(|l| l.realized),
            basis: sum(|l| l.basis),
            fee: Amt::new(0, 0),
            at: Some((at, FillInstant::Notice)),
            lots,
        }
    }

    /// The small book the tallies are counted from by hand: 10-21 lot A (S12, opened as PB_PULL)
    /// sells +200 then +100 on one order in two pieces (one sale, +300), one order sells lot B
    /// (S12, PB_BRK) −100 and lot C (S04, no card) −200 (two sales); 10-22 lot A +100 on a new
    /// order and a person's lot D 0.
    fn hand_book() -> (Vec<DatedFill>, BTreeMap<String, Result<String, Value>>) {
        let at = |day: i64, minutes: i64| kst_10_21(24 * day) + minutes * 60_000_000_000;
        let fills = vec![
            sell(
                "kis-paper:20261021:100:093000:5:1",
                vec![lot("A", "S12_STRUCTURE_PULLBACK", 200, 5_000)],
                at(0, 0),
            ),
            sell(
                "kis-paper:20261021:0000100:093100:5:1",
                vec![lot("A", "S12_STRUCTURE_PULLBACK", 100, 5_000)],
                at(0, 1),
            ),
            sell(
                "kis-paper:20261021:200:100000:3:1",
                vec![
                    lot("B", "S12_STRUCTURE_PULLBACK", -100, 4_000),
                    lot("C", "S04_SWING_BREAKOUT", -200, 8_000),
                ],
                at(0, 30),
            ),
            sell(
                "kis-paper:20261022:300:093000:1:1",
                vec![lot("A", "S12_STRUCTURE_PULLBACK", 100, 3_000)],
                at(1, 0),
            ),
            sell(
                "kis-paper:20261022:400:094000:1:1",
                vec![lot("D", "HUMAN_MANUAL", 0, 2_000)],
                at(1, 10),
            ),
        ];
        let setups = BTreeMap::from([
            ("A".to_string(), Ok("PB_PULL".to_string())),
            ("B".to_string(), Ok("PB_BRK".to_string())),
            (
                "C".to_string(),
                Err(why(
                    "DESK_PNL_SETUP_NO_CARD",
                    &[("strategy", "S04_SWING_BREAKOUT@1.0.0".into())],
                    None,
                )),
            ),
            (
                "D".to_string(),
                Err(why("DESK_PNL_SETUP_HUMAN_LOT", &[], None)),
            ),
        ]);
        (fills, setups)
    }

    /// Win rate, payoff, the averages and the groups of [`hand_book`], each counted by hand.
    #[test]
    fn the_tallies_match_a_hand_count() {
        let (fills, setups) = hand_book();
        let sales = trades(&fills, "KR", kst_10_21(-1), &setups).unwrap();
        assert_eq!(
            sales.len(),
            5,
            "one order in two pieces is one sale; one order on two lots two"
        );
        assert_eq!(sales[0].realized, Amt::new(300, 0));
        assert_eq!(sales[0].fills, 2);
        let (realized, accrued, _) = date_fills(&fills, "KR", kst_10_21(-1));
        let s = Series {
            points: vec![close(d(10, 21), 1_000), close(d(10, 22), 1_100)],
            start: Start::Baseline {
                amount: Amt::new(1_000, 0),
                session: d(10, 20),
            },
            realized,
            accrued,
            today: d(10, 22),
            period_realized: None,
        };
        let stats = s.trade_stats(&Ok(sales), false);
        let all = &stats["periods"]["since_opening"];
        // 5 sales: wins +300 +100, losses −100 −200, one even.
        assert_eq!(
            (&all["sales"], &all["wins"], &all["losses"], &all["even"]),
            (&json!(5), &json!(2), &json!(2), &json!(1))
        );
        assert_eq!(all["win_rate"], "40.00", "2 ÷ 5");
        assert_eq!(all["avg_win"], "200", "400 ÷ 2");
        assert_eq!(all["avg_loss"], "-150", "−300 ÷ 2");
        assert_eq!(all["payoff"], "1.33", "200 ÷ 150");
        assert_eq!(all["realized"], "100");
        assert_eq!(all["avg"], "20", "100 ÷ 5");
        assert_eq!(all["pct"], "0.37", "100 ÷ 27,000 × 100");
        // The tally is the period's realized: the same sells, the same days.
        let periods = s.periods();
        for name in ["today", "week", "month", "year", "since_opening"] {
            assert_eq!(
                stats["periods"][name]["realized"], periods[name]["realized"],
                "{name}"
            );
        }
        // By strategy: S12 three sales (+300 −100 +100), S04 one (−200), the person's lot one (0).
        let by = all["by_strategy"].as_array().unwrap();
        assert_eq!(by[0]["strategy"], "S12_STRUCTURE_PULLBACK");
        assert_eq!(by[0]["versions"], json!(["1.0.0"]));
        assert_eq!(
            (
                &by[0]["sales"],
                &by[0]["win_rate"],
                &by[0]["payoff"],
                &by[0]["avg"]
            ),
            (&json!(3), &json!("66.67"), &json!("2.00"), &json!("100"))
        );
        let s04 = by
            .iter()
            .find(|r| r["strategy"] == "S04_SWING_BREAKOUT")
            .unwrap();
        assert_eq!(s04["win_rate"], "0.00");
        assert_eq!(s04["avg_loss"], "-200");
        assert!(s04["payoff"].is_null());
        assert_eq!(
            s04["payoff_blank_reason"]["reason_code"],
            "DESK_PNL_STATS_NO_WIN"
        );
        let person = by.iter().find(|r| r["strategy"] == "HUMAN_MANUAL").unwrap();
        assert_eq!((&person["even"], &person["wins"]), (&json!(1), &json!(0)));
        assert_eq!(
            person["payoff_blank_reason"]["reason_code"],
            "DESK_PNL_STATS_NO_LOSS"
        );
        // By setup: PB_PULL two sales, then one each by realized — the unattributed by their codes.
        let by = all["by_setup"].as_array().unwrap();
        assert_eq!(by.len(), 4);
        assert_eq!(
            (&by[0]["setup"], &by[0]["sales"]),
            (&json!("PB_PULL"), &json!(2))
        );
        assert_eq!(by[1]["reason_code"], "DESK_PNL_SETUP_HUMAN_LOT");
        assert!(by[1]["setup"].is_null());
        assert_eq!(by[2]["setup"], "PB_BRK");
        assert_eq!(
            by[3]["reason_code"],
            "DESK_PNL_SETUP_NO_CARD{strategy=S04_SWING_BREAKOUT@1.0.0}"
        );
        assert_eq!(by[3]["sales"], 1);
        // Today (10-22): +100 and 0 — no loss, so no average loss and no payoff.
        let today = &stats["periods"]["today"];
        assert_eq!(
            (&today["sales"], &today["win_rate"]),
            (&json!(2), &json!("50.00"))
        );
        assert!(today["avg_loss"].is_null());
        assert_eq!(
            today["avg_loss_blank_reason"]["reason_code"],
            "DESK_PNL_STATS_NO_LOSS"
        );
        // The sales newest first, each with its result.
        let rows = stats["trades"].as_array().unwrap();
        assert_eq!(rows.len(), 5);
        assert_eq!(
            (&rows[0]["lot_id"], &rows[0]["result"]),
            (&json!("D"), &json!("EVEN"))
        );
        assert_eq!(
            rows[0]["setup_blank_reason"]["reason_code"],
            "DESK_PNL_SETUP_HUMAN_LOT"
        );
        assert_eq!(rows[4]["order"], "kis-paper:20261021:100");
        assert_eq!(
            (&rows[4]["realized"], &rows[4]["result"]),
            (&json!("300"), &json!("WIN"))
        );
        assert!(blank::reasonless_nulls(&stats).is_empty());
    }

    /// 정민님 2026-11-03 ("tp1근처면 익절 평단 근처면 본절"): a sale within ± the market's band of
    /// what it closed is 본절 (`EVEN`) — counted in `sales`, in neither wins nor losses — and the
    /// per-sale `result` agrees with the tally. KR's band is 0.5 %, the US's 0.8 %.
    #[test]
    fn a_sale_near_the_average_is_even_by_the_markets_band() {
        let at = |minutes: i64| kst_10_21(0) + minutes * 60_000_000_000;
        // +0.27 % (a raised stop just over the average), +0.6 %, −0.6 % (a sale at the raw
        // average after the round trip), +3 % (TP1).
        let fills = vec![
            sell(
                "kis-paper:20261021:1:093000:1:1",
                vec![lot("A", "S12_STRUCTURE_PULLBACK", 540, 200_029)],
                at(0),
            ),
            sell(
                "kis-paper:20261021:2:093000:1:1",
                vec![lot("B", "S12_STRUCTURE_PULLBACK", 60, 10_000)],
                at(1),
            ),
            sell(
                "kis-paper:20261021:3:093000:1:1",
                vec![lot("C", "S12_STRUCTURE_PULLBACK", -60, 10_000)],
                at(2),
            ),
            sell(
                "kis-paper:20261021:4:093000:1:1",
                vec![lot("D", "S12_STRUCTURE_PULLBACK", 300, 10_000)],
                at(3),
            ),
        ];
        let result = |market: &str| -> Vec<(String, &'static str)> {
            trades(&fills, market, kst_10_21(-1), &BTreeMap::new())
                .unwrap()
                .iter()
                .map(|t| (t.lot_id.clone(), t.outcome.code()))
                .collect()
        };
        assert_eq!(
            result("KR"),
            [
                ("A".to_string(), "BREAKEVEN"),
                ("B".to_string(), "TAKE_PROFIT"),
                ("C".to_string(), "STOP_LOSS"),
                ("D".to_string(), "TAKE_PROFIT"),
            ]
        );
        assert_eq!(
            result("US"),
            [
                ("A".to_string(), "BREAKEVEN"),
                ("B".to_string(), "BREAKEVEN"),
                ("C".to_string(), "BREAKEVEN"),
                ("D".to_string(), "TAKE_PROFIT"),
            ]
        );
        let sales = trades(&fills, "KR", kst_10_21(-1), &BTreeMap::new()).unwrap();
        let (realized, accrued, _) = date_fills(&fills, "KR", kst_10_21(-1));
        let s = Series {
            points: vec![close(d(10, 21), 1_000)],
            start: Start::Baseline {
                amount: Amt::new(1_000, 0),
                session: d(10, 20),
            },
            realized,
            accrued,
            today: d(10, 21),
            period_realized: None,
        };
        let stats = s.trade_stats(&Ok(sales), false);
        let all = &stats["periods"]["since_opening"];
        assert_eq!(
            (&all["sales"], &all["wins"], &all["losses"], &all["even"]),
            (&json!(4), &json!(2), &json!(1), &json!(1))
        );
        assert_eq!(all["win_rate"], "50.00", "2 ÷ 4");
        assert_eq!(
            all["avg_win"], "180",
            "(60 + 300) ÷ 2 — the 본절 +540 is no win"
        );
        let rows = stats["trades"].as_array().unwrap();
        let of = |lot: &str| rows.iter().find(|r| r["lot_id"] == lot).unwrap()["result"].clone();
        assert_eq!(
            [of("A"), of("B"), of("C"), of("D")],
            [json!("EVEN"), json!("WIN"), json!("LOSS"), json!("WIN")]
        );
        assert!(trades(&fills, "JP", 0, &BTreeMap::new()).is_err());
    }

    /// A lot's setup is the runner's card of its instrument under its pin's `strategy@version`
    /// at or before the session its opening fill is dated — never a later session's card.
    #[test]
    fn a_lots_setup_is_its_card_at_or_before_the_opening_session() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE candidate_day (session TEXT, market TEXT, symbol TEXT, strategy TEXT, setup TEXT);
             INSERT INTO candidate_day VALUES ('2026-10-20', 'KR', '005930', 'S12_STRUCTURE_PULLBACK@1.0.0', 'PB_PULL');
             INSERT INTO candidate_day VALUES ('2026-10-21', 'KR', '005930', 'S12_STRUCTURE_PULLBACK@1.0.0', 'PB_BRK');
             INSERT INTO candidate_day VALUES ('2026-10-23', 'KR', '000660', 'S04_SWING_BREAKOUT@1.0.0', 'PB_RET');
             INSERT INTO candidate_day VALUES ('2026-10-21', 'US', '005930', 'S12_STRUCTURE_PULLBACK@1.0.0', 'PB_MOM');",
        )
        .unwrap();
        let at = kst_10_21(1);
        let mut later = sell(
            "kis-paper:20261022:2:100000:1:1",
            vec![lot("B", "S04_SWING_BREAKOUT", 10, 100)],
            at,
        );
        later.instrument_id = "000660".into();
        let fills = vec![
            sell(
                "kis-paper:20261021:1:100000:1:1",
                vec![
                    lot("A", "S12_STRUCTURE_PULLBACK", 10, 100),
                    lot("C", "S12_STRUCTURE_PULLBACK", 10, 100),
                    lot("D", "HUMAN_MANUAL", 10, 100),
                    lot("E", "S12_STRUCTURE_PULLBACK", 10, 100),
                ],
                at,
            ),
            later,
        ];
        let notice = |h: i64| (kst_10_21(h), FillInstant::Notice);
        let times = BTreeMap::from([
            ("open-A".to_string(), notice(0)),
            ("open-B".to_string(), notice(24)),
            ("open-C".to_string(), notice(-48)),
            ("open-D".to_string(), notice(0)),
        ]);
        let setups = lot_setups(&conn, "KR", &fills, &times);
        // A opened 10-21: that session's card (PB_BRK), not 10-20's, not the US row.
        assert_eq!(setups["A"].as_ref().unwrap(), "PB_BRK");
        // B opened 10-22: its only card is 10-23's — a later session does not stand for it.
        assert_eq!(
            setups["B"].as_ref().unwrap_err()["reason_code"],
            "DESK_PNL_SETUP_NO_CARD{strategy=S04_SWING_BREAKOUT@1.0.0}"
        );
        // C opened 10-19, before any card.
        assert_eq!(
            setups["C"].as_ref().unwrap_err()["reason_code"],
            "DESK_PNL_SETUP_NO_CARD{strategy=S12_STRUCTURE_PULLBACK@1.0.0}"
        );
        assert_eq!(
            setups["D"].as_ref().unwrap_err()["reason_code"],
            "DESK_PNL_SETUP_HUMAN_LOT"
        );
        // E's opening fill has no instant.
        assert_eq!(
            setups["E"].as_ref().unwrap_err()["reason_code"],
            "DESK_PNL_SETUP_OPEN_UNDATED{strategy=S12_STRUCTURE_PULLBACK@1.0.0}"
        );
        // A runtime without the table: the setup does not read (a fault), the person's lot still is one.
        let bare = rusqlite::Connection::open_in_memory().unwrap();
        let unread = lot_setups(&bare, "KR", &fills, &times);
        assert_eq!(
            unread["A"].as_ref().unwrap_err()["reason_code"],
            "DESK_PNL_SETUP_UNREAD"
        );
        assert_eq!(
            unread["D"].as_ref().unwrap_err()["reason_code"],
            "DESK_PNL_SETUP_HUMAN_LOT"
        );
    }

    /// A sell whose lots do not add up to it, or without an instant, leaves no sales to count.
    #[test]
    fn a_sell_whose_lots_do_not_add_up_blanks_the_sales() {
        let mut bad = sell(
            "kis-paper:20261021:1:093000:1:1",
            vec![lot("A", "S12_STRUCTURE_PULLBACK", 200, 5_000)],
            kst_10_21(0),
        );
        bad.realized = Amt::new(201, 0);
        let why = trades(&[bad], "KR", 0, &BTreeMap::new()).unwrap_err();
        assert!(why["text"].as_str().unwrap().contains("로트별 실현 합"));
        let mut undated = sell(
            "kis-paper:20261021:1:093000:1:1",
            vec![lot("A", "S12_STRUCTURE_PULLBACK", 200, 5_000)],
            kst_10_21(0),
        );
        undated.at = None;
        assert_eq!(
            trades(&[undated], "KR", 0, &BTreeMap::new()).unwrap_err()["reason_code"],
            "DESK_PNL_REALIZED_UNDATED{fills=1}"
        );
        let s = series(vec![close(d(10, 20), 1_000)], d(10, 20));
        let stats = s.trade_stats(&Err(why), false);
        let all = &stats["periods"]["since_opening"];
        assert!(all["win_rate"].is_null() && all["by_setup"].is_null());
        assert!(
            all["drawdown"]["amount"].is_string(),
            "the curve still reads"
        );
        assert!(blank::reasonless_nulls(&stats).is_empty());
    }

    /// The drawdown counted by hand: from the opening's 1,000 the closes 1,100 · 990 · (none) ·
    /// 880 · 1,200 · 1,150 (today, provisional) — the deepest fall is 1,100 → 880, not the last.
    #[test]
    fn the_drawdown_is_the_deepest_fall_below_an_earlier_peak() {
        let gap = close_point(d(10, 22), None, Some(d(10, 20)), None, &no_schedule());
        let mut now = close(d(10, 27), 1_150);
        now.provisional = true;
        let s = series(
            vec![
                close(d(10, 20), 1_100),
                close(d(10, 21), 990),
                gap,
                close(d(10, 23), 880),
                close(d(10, 26), 1_200),
                now,
            ],
            d(10, 27),
        );
        let stats = s.trade_stats(&Ok(Vec::new()), false);
        let all = &stats["periods"]["since_opening"]["drawdown"];
        assert_eq!(all["start"], "BASELINE");
        assert_eq!(all["amount"], "-220", "1,100 → 880");
        assert_eq!(all["pct"], "-20.00", "220 ÷ 1,100");
        assert_eq!(
            (&all["peak"], &all["peak_session"], &all["peak_is_start"]),
            (&json!("1100"), &json!("2026-10-20"), &json!(false))
        );
        assert_eq!(
            (&all["trough"], &all["trough_session"]),
            (&json!("880"), &json!("2026-10-23"))
        );
        assert_eq!(
            (&all["sessions"], &all["sessions_unvalued"]),
            (&json!(6), &json!(1))
        );
        assert_eq!(all["provisional"], true);
        // The week (from 10-26) starts at 10-23's 880: 1,200 → 1,150 is −50, 4.17 % of 1,200.
        let week = &stats["periods"]["week"]["drawdown"];
        assert_eq!(
            (&week["start"], &week["start_session"]),
            (&json!("CLOSE"), &json!("2026-10-23"))
        );
        assert_eq!(
            (&week["amount"], &week["pct"]),
            (&json!("-50"), &json!("-4.17"))
        );
        // Today's change starts at 10-26's close — the peak is that starting value.
        let today = &stats["periods"]["today"]["drawdown"];
        assert_eq!(
            (&today["amount"], &today["peak_is_start"]),
            (&json!("-50"), &json!(true))
        );
        // No sale: the counts are 0 and the rates blank with their code.
        let none = &stats["periods"]["since_opening"];
        assert_eq!(
            (&none["sales"], &none["realized"]),
            (&json!(0), &json!("0"))
        );
        assert_eq!(
            none["win_rate_blank_reason"]["reason_code"],
            "DESK_PNL_STATS_NO_SALES"
        );
        // Only rising: a drawdown of 0, no trough.
        let up = series(
            vec![close(d(10, 20), 1_100), close(d(10, 21), 1_200)],
            d(10, 21),
        );
        let rising = up.trade_stats(&Ok(Vec::new()), false);
        let flat = &rising["periods"]["since_opening"]["drawdown"];
        assert_eq!(
            (&flat["amount"], &flat["pct"]),
            (&json!("0"), &json!("0.00"))
        );
        assert!(flat["trough"].is_null() && flat["trough_blank_reason"].is_object());
        // A curve with deposits and withdrawals in it states none.
        let mixed = up.trade_stats(&Ok(Vec::new()), true);
        assert!(mixed["periods"]["month"]["drawdown"].is_null());
        assert_eq!(
            mixed["periods"]["month"]["drawdown_blank_reason"]["reason_code"],
            "DESK_PNL_DRAWDOWN_FLOWS_MIXED"
        );
        assert!(blank::reasonless_nulls(&stats).is_empty());
    }
}
