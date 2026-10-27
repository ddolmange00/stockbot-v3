//! `ui.runtime_pnl.v1` — `GET /api/v1/runtime/pnl?market=KR|US[&account=paper|toss]`: the
//! account's profit and loss by session, ISO week, month and year, and the closes it is read
//! from, for the desk's portfolio P&L screen. Read on request (no tick model). Display only:
//! nothing here is an input to selection, entry or sizing.
//!
//! One `basis` per answer, never two spliced into one series:
//!
//! | `account` | `basis` | closes | provisional today |
//! |---|---|---|---|
//! | `paper` (default) | `BROKER_ACCOUNT_DAY` | `runtime.sqlite` `account_day` of the market's paper account ([`day_records::account_day`], one row per session: the broker's 총평가금액 of its first complete read after the close; US the broker's dollar pieces added, the basis in `source`) | the broker book's total now ([`super::broker_book::block_in`]: KR `tot_evlu_amt`, US the same dollar pieces) |
//! | `toss` | `TOSS_PNL_SAMPLE` | the published `ui.account.v1` market curve (`curve.markets.<M>.points`: the Toss follow-up's daily sample of that market's NAV, its currency, per KST day) | the curve's `LIVE_SNAPSHOT` point |
//!
//! The runner's own NAV (`runtime_nav_point`) is never read: it is the runner's book, not the
//! broker's, so its `runtime_nav_restatement` corrections (generation 30) have no place here.
//!
//! | value | source | arithmetic here |
//! |---|---|---|
//! | `baseline` | `<state>/paper_account_openings.jsonl` (`PAPER_ACCOUNT_OPENINGS_FILE`, the account's last record): the deposit the ledger opened on, its instant; `session` = the last session completed at that instant, whose close the baseline stands for | none |
//! | `days[].close_total` | `account_day.total_eval_raw` at its scale, `close_read_at` = `as_of_ns`, `close_source` = `source` (the broker answer, or the US basis) — the row as stored, never patched (KR 10-26 keeps the fees of its 20:51 read) | none |
//! | `days[].change` | that close and the previous session's (the baseline for the session after the baseline session) | difference, and ÷ the previous × 100 at two places, half away from zero |
//! | `days[].realized` | the runner's lot ledger replayed one event at a time (`execution::realized_by_fill`: each SELL's realized P&L net of fees, plus later `LOT_FEE` restatements of its fee; `FILL_PRICE` restatements are already the price it replays at), every lot event of the account — named fills and unnamed steps alike — dated by [`super::portfolio::fill_instants`] (`BROKER_FILL`: execd's fill notice; `EXECD_SEEN`: when execd observed the broker's order row that counted an unnamed step) | Σ of the sells dated that session at or after the opening |
//! | `days[].fees` | `account_day.fees_raw` (KR 금일제비용, tax included; US the broker states none) | none |
//! | `days[].fees_runner_accrued` | the replayed lots' allocated fee of each fill dated that session (`RUNNER_ACCRUED`, the ledger's own schedule) | Σ |
//! | `days[].unrealized_change` | `change` and `realized` | `change − realized` (`DERIVED`: a broker close difference less the runner's realized) |
//! | `periods` · `months[]` · `curve` | the closes above | the change between the endpoint closes; realized Σ over the period's sessions |
//!
//! A blank is `null` with its reason — the registry's `DESK_PNL_*` code in `cause` and
//! `reason_code` (`CODE{arg=value}`) — never 0: a session the account has no row of
//! (`DESK_PNL_NO_DAY_ROW`, `DESK_PNL_BEFORE_RECORDING` before its first row), a period whose
//! endpoint close is missing (the same code, naming that session), a fill without an instant.
//! Each market in its own currency; nothing is converted.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use chrono::{Datelike, NaiveDate};
use serde_json::{Map, Value, json};
use stock_data::calendar::MarketCalendar;
use stock_domain::instrument::InstrumentId;
use stock_domain::market::MarketId;
use stock_domain::sqlite::day_records::{self, AccountDay};

use super::portfolio::{self, FillInstant};
use super::portfolio_risk::sessions_at;
use super::read::Defect;
use super::{Answer, Refused, at_ns, check_market, local_date, open_all, sql_refused};
use crate::legacy_import::SourceStatus;
use crate::surface_http::blank;
use crate::surface_http::briefing::NameIndex;
use crate::surface_http::envelope::SourceFile;
use crate::surface_http::materializer::{Model, Store};

/// `ui.runtime_pnl.v1`.
pub const RUNTIME_PNL: &str = "ui.runtime_pnl.v1";
/// The registry owner of this model's reasons.
const OWNER: &str = "desk";
/// Every reason code this model states (each pinned by a unit test against the registry).
pub const REASON_CODES: [&str; 16] = [
    "DESK_PNL_NO_DAY_ROW",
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
];

const LOTS: &str = "runtime.sqlite execution_lot_events";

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
fn why(code: &str, args: &[(&str, String)], detail: Option<&str>) -> Value {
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
fn pct_of(change: Amt, base: Amt) -> Option<String> {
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
                }
            }
            (Start::FirstSample, None) => match self.points.iter().find(|p| p.value.is_ok()) {
                Some(first) => End {
                    kind: "FIRST_SAMPLE",
                    date: Some(first.date),
                    value: first.value.clone(),
                    provisional: first.provisional,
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
            })
    }

    fn baseline_session(&self) -> Option<NaiveDate> {
        match self.start {
            Start::Baseline { session, .. } => Some(session),
            Start::FirstSample => None,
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
                let mut row = Value::Object(row);
                blank::reason_nulls(&mut row, |key| point_blank(point, key));
                row
            })
            .collect()
    }

    /// A period from `start` (its first day) through today.
    fn period(&self, name: &str, start: NaiveDate) -> Value {
        let from = if name == "since_opening" {
            match &self.start {
                Start::Baseline { amount, session } => End {
                    kind: "BASELINE",
                    date: Some(*session),
                    value: Ok(*amount),
                    provisional: false,
                },
                Start::FirstSample => self.before(NaiveDate::MIN),
            }
        } else {
            self.before(start)
        };
        let to = self.at(self.today).unwrap_or_else(|| End {
            kind: "CLOSE",
            date: None,
            value: Err(blank::not_ready("기간 끝 값이 아직 없음", None, None, "")),
            provisional: false,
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
        Value::Object(map)
    }

    fn periods(&self) -> Value {
        let today = self.today;
        let monday =
            today - chrono::Duration::days(i64::from(today.weekday().num_days_from_monday()));
        let month = today.with_day(1).unwrap_or(today);
        let year = NaiveDate::from_ymd_opt(today.year(), 1, 1).unwrap_or(today);
        let opening = self
            .baseline_session()
            .or_else(|| self.points.first().map(|p| p.date))
            .unwrap_or(today);
        json!({
            "today": self.period("today", today),
            "week": self.period("week", monday),
            "month": self.period("month", month),
            "year": self.period("year", year),
            "since_opening": self.period("since_opening", opening),
        })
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
    /// The fee the replayed lots allocated to it.
    pub fee: Amt,
    /// Its instant and what that instant is.
    pub at: Option<(i64, FillInstant)>,
}

/// What a fill's date is read from (`BROKER_FILL`: execd's fill notice; `EXECD_SEEN`: when
/// execd observed the broker's order row that counted an unnamed step).
pub fn date_source(instant: FillInstant) -> &'static str {
    match instant {
        FillInstant::Notice => "BROKER_FILL",
        FillInstant::Observed => "EXECD_SEEN",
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
                Some(sum) => *slot = (sum, slot.1 + 1),
                None => overflow = true,
            }
            rows.push(
                json!({"fill_id": fill.fill_id, "instrument_id": fill.instrument_id,
                "session": ymd(day), "at": at_ns(at), "date_source": date_source(instant),
                "instant_kind": instant.code(), "realized": fill.realized.text()}),
            );
        }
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
    let block = json!({
        "basis": "LOT_LEDGER_PER_FILL",
        "sells": rows,
        "date_sources": sources,
        "undated_fills": undated,
        "before_opening_fills": before,
    });
    (realized_out, accrued_out, block)
}

/// The account's opening record (the last of the account on file), or why there is none.
fn opening(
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
                Some(&format!(
                    "{} 에 {account_id} 기록 없음",
                    crate::shadow_config::PAPER_ACCOUNT_OPENINGS_FILE
                )),
            )
        })
}

/// The row of `session` or why none: before the account's first row
/// (`DESK_PNL_BEFORE_RECORDING`), else `DESK_PNL_NO_DAY_ROW`.
fn close_point(
    session: NaiveDate,
    row: Option<&AccountDay>,
    first_recorded: Option<NaiveDate>,
) -> Point {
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
    }
}

/// Today's provisional point from the broker book (`book` = [`super::broker_book::block_in`]).
fn live_point(book: &Value, market: &str, session: NaiveDate) -> Point {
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
    }
}

/// The account's fills, dated, from the replayed ledger; `Err` = why the realized figures do not
/// read (a refused replay names the instrument).
fn account_fills(
    runtime: &rusqlite::Connection,
    execution: Option<&rusqlite::Connection>,
    account_id: &str,
    defects: &mut Vec<Defect>,
) -> Result<Result<Vec<DatedFill>, Value>, Refused> {
    let tx = runtime.unchecked_transaction().map_err(sql_refused)?;
    let (lots, failed) = portfolio::ledger(&tx, account_id, defects).map_err(sql_refused)?;
    let times =
        portfolio::fill_instants(&tx, execution, account_id, defects).map_err(sql_refused)?;
    if let Some(instrument) = failed.first() {
        tx.finish().map_err(sql_refused)?;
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
                crate::execution::realized_by_fill(&tx, account_id, &id)
                    .map_err(|error| error.to_string())
            });
        let rows = match replay {
            Ok(rows) => rows,
            Err(error) => {
                tx.finish().map_err(sql_refused)?;
                return Ok(Err(why(
                    "DESK_PNL_REALIZED_REPLAY_REFUSED",
                    &[("instrument", instrument.replace([',', '=', '{', '}'], " "))],
                    Some(&error),
                )));
            }
        };
        for row in rows {
            out.push(DatedFill {
                realized: Amt::new(row.realized + row.restated, row.scale),
                fee: fees.get(&row.fill_id).copied().unwrap_or(Amt::new(0, 0)),
                at: times.get(&row.fill_id).copied(),
                sell: row.sell,
                instrument_id: instrument.clone(),
                fill_id: row.fill_id,
            });
        }
    }
    tx.finish().map_err(sql_refused)?;
    Ok(Ok(out))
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
        }),
    );
}

/// `ui.runtime_pnl.v1` of `market`'s paper account under `calendar` at `now_us` (the core of
/// [`read`], public so a fixture can hand it a calendar).
pub fn paper(
    config: &super::RuntimeConfig,
    names: &NameIndex,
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
            "증권사 계좌 마감 기록(account_day) — 세션마다 마감 뒤 첫 완전한 잔고 조회의 총평가금액"
        ),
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
    let first_recorded = rows.keys().next().copied();
    let mut points: Vec<Point> = sessions
        .iter()
        .filter(|s| **s <= last_closed)
        .map(|s| close_point(*s, rows.get(s), first_recorded))
        .collect();
    // Today before its close is recorded: the broker book's total now.
    let recorded_today = today <= last_closed && rows.contains_key(&today);
    if !recorded_today && today >= baseline_session && sessions.contains(&today) {
        let (book, file) = super::broker_book::block_in(
            home.state_dir,
            opened.instruments.paper_decl(&account_id),
            now_ns,
            market,
            &account_id,
            &home.account.currency,
            names,
        );
        files.push(file);
        let live = live_point(&book, market, today);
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
    let (realized, accrued, block) =
        match account_fills(home.runtime, home.execution, &account_id, &mut defects)? {
            Ok(fills) => date_fills(&fills, market, record.opened_at_ns),
            Err(why) => (
                Realized::Blank(why.clone()),
                Err(why.clone()),
                json!({"basis": "LOT_LEDGER_PER_FILL", "sells": null, "sells_blank_reason": why}),
            ),
        };
    if home.execution.is_none() {
        defects.push(Defect {
            table: "fills",
            key: account_id.clone(),
            reason: "execution.sqlite 를 읽지 못해 체결 통보 시각 없음 — 이름 있는 체결의 날짜를 가르지 못함".into(),
        });
    }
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
        "baseline", "days", "today", "periods", "curve", "months", "realized",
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
        points.push(Point {
            date,
            value,
            provisional: raw["basis"] == "LIVE_SNAPSHOT",
            source: raw["basis"].clone(),
            read_at: Value::Null,
            fees: Err(fees_why.clone()),
            fees_basis: Value::Null,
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
            fee: Amt::new(10, 0),
            at,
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
        let gap = close_point(d(10, 21), None, Some(d(10, 20)));
        let s = series(
            vec![
                close_point(d(10, 19), None, Some(d(10, 20))),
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
            vec![close_point(d(10, 19), None, None), close(d(10, 20), 1)],
            d(11, 2),
        );
        let mut s = s;
        s.points.push(close_point(d(10, 30), None, Some(d(10, 20))));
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
        let point = close_point(d(10, 27), Some(&row), Some(d(10, 27)));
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
        let live = live_point(&book, "KR", d(10, 27));
        assert_eq!(
            live.value.unwrap_err()["reason_code"],
            "DESK_PNL_BROKER_READ_STALE{session=2026-10-27,read_on=2026-10-26}"
        );
        let book = json!({"cash": {"total_eval": null, "total_eval_blank_reason": {"code": "UNJUDGEABLE", "text": "잔고 응답 없음"}}, "day": {}});
        let live = live_point(&book, "KR", d(10, 27));
        let why = live.value.unwrap_err();
        assert_eq!(
            why["reason_code"],
            "DESK_PNL_NO_BROKER_TOTAL{session=2026-10-27}"
        );
        assert!(why["text"].as_str().unwrap().contains("잔고 응답 없음"));
    }
}
