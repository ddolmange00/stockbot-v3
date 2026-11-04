//! The desk's 모의투자 tab models (자동매매 · 모의투자, DESK2), read on
//! request — the first for one paper account `account=` names, the second
//! for every paper account at once:
//!
//! | model | route |
//! |---|---|
//! | `ui.runtime_paper.v1` | `/api/v1/runtime/paper?market=&account=` ([`paper_for`]) |
//! | `ui.runtime_paper_accounts.v1` | `/api/v1/runtime/paper-accounts` ([`paper_accounts_for`]) |
//!
//! `ui.runtime_paper.v1` projects what execd stated and stored:
//!
//! - `venue` — the account's entry of execd's `paper_venue_status.json`
//!   (`crate::shadow_config::PaperStatusFile`: `ENABLED`/`DISABLED` and the
//!   `PAPER_*` code, written whole at boot and on every change of the status,
//!   which for an opened venue includes the cash heartbeat). No file and no
//!   declaration is "모의 계좌 미선언"; an `ENABLED` entry older than the
//!   declared cash validity is `STALE` with its write time (a `DISABLED` one
//!   is written on change only, so its age is not judged).
//! - `broker_cash` — the cash observation execd last published to the runner
//!   (`Wire::BrokerCash`), as the file restates it: 주문가능현금, 예수금, the
//!   broker's answer time, quality and TR, and the fresh balance answer's
//!   총평가금액 (`total_eval`, KR `tot_evlu_amt`) with its TR and time.
//!   Absent = `null` + reason, never 0.
//! - `unknown_orders` — orders in `UNKNOWN_RECOVERY`, send attempts whose
//!   answer is `UNKNOWN`/`PENDING`, the venue's operator hand-offs and the
//!   reconcile rows awaiting an operator, each tagged with its source.
//! - `reconcile_divergence` — the account's unresolved non-`MATCHED`
//!   `execution_reconcile` rows.
//! - `contest` — the 한투모투배틀 award conditions over the account's broker
//!   fills inside the contest window ([`contest_progress`]) and the contest
//!   return ({(총평가금액 − 1억)/1억}×100, 총평가금액 = the broker's own
//!   총평가금액 — KIS 잔고 `tot_evlu_amt` — with its TR and time; `NOT_READY`
//!   when execd published none, [`contest_return`]).
//!
//! `ui.runtime_paper_accounts.v1` is the runner's side, with no account
//! selected: each deployment's `paper_account_status.json`
//! (`crate::shadow_config::RunnerPaper` — `OPEN`, the runner plans the
//! account, or `EXCLUDED` with its `PAPER_ACCOUNT_*` code and sentence; the
//! ledger's opening record; how many instruments are on the contest list, or
//! why it did not read) beside the accounts the deployment's `shadow_config.v1`
//! declares. The runner writes the file at its first step after a boot and
//! whenever a status changes, never on a clock, so its age says nothing: it
//! is `FRESH` when the runtime process `runtime_heartbeat` names wrote it
//! (`producer` = `stock-runtime:<pid>`), `STALE` when another process did,
//! else `NOT_JUDGED`. No declaration and no account on file — the file
//! absent, or restated with none — is "모의 계좌 미선언".
//!
//! Nothing here sizes, scores or judges a trade; the figures are counts and
//! sums of stored rows, and the contest's targets are the rules' own numbers.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use chrono::{NaiveDate, TimeZone};
use rusqlite::{Connection, params};
use serde_json::{Map, Value, json};
use stock_data::calendar::market_tz;
use stock_domain::sqlite::EXECUTION_SCHEMA_VERSION;

use super::portfolio::decimal128;
use super::read::{self, InstrumentMap, PaperDecl};
use super::{
    Answer, RuntimeRead, at_text, at_value, gap, join, local_date, market_id, named, named_read,
    sql_refused,
};
use crate::execution::kis_venue::{
    CONTEST_SOURCE_ID, ContestUniverse, HANTOO_MTB_2026, load_contest_universe,
};
use crate::legacy_import::SourceStatus;
use crate::shadow_config::{
    PAPER_ACCOUNT_STATUS_FILE, PAPER_ACCOUNT_STATUS_SCHEMA, PAPER_STATUS_FILE, PAPER_STATUS_SCHEMA,
};
use crate::surface_http::blank::{not_applicable, not_ready, reason_nulls, unjudgeable};
use crate::surface_http::briefing::NameIndex;
use crate::surface_http::envelope::SourceFile;

/// `ui.runtime_paper.v1`.
pub const RUNTIME_PAPER: &str = "ui.runtime_paper.v1";
/// `ui.runtime_paper_accounts.v1`.
pub const RUNTIME_PAPER_ACCOUNTS: &str = "ui.runtime_paper_accounts.v1";

/// Rows of a list in these models.
pub const LIST_CAP: usize = 200;
/// BUY fills read per side for the scenario comparison.
pub const ENTRY_FILLS_CAP: usize = 5_000;

// ── the contest's rules ─────────────────────────────────────────────────────

/// One paper contest's award conditions and return base, as its rules state
/// them (`[U]` where the rules leave a definition open — `trade_amount`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ContestRules {
    /// The contest (`kis_venue::ContestDefinition::contest_id`).
    pub contest_id: &'static str,
    /// The market its accounts trade.
    pub market: &'static str,
    /// First trading day counted (market-local date, inclusive).
    pub first_day: &'static str,
    /// Last trading day counted (market-local date, inclusive).
    pub last_day: &'static str,
    /// 매매금액 누계 target, whole currency units.
    pub amount_target: i64,
    /// 매매일수 target.
    pub days_target: u64,
    /// 매매종목수 target (instruments of the contest list).
    pub symbols_target: u64,
    /// Open API 체결 횟수 target (orders with a fill).
    pub orders_target: u64,
    /// The return's base (총평가금액 at the start), whole currency units.
    pub base_capital: i64,
}

/// 한투모투배틀 AI리그 2026 (체결 기준): 2026-10-12 – 2026-11-20, 매매금액
/// 5억 원, 매매일수 5일, 매매종목수 5종목(대회 종목 목록 안), Open API 체결
/// 5회, 수익률 = {(총평가금액 − 1억)/1억}×100.
pub const HANTOO_MTB_2026_RULES: ContestRules = ContestRules {
    contest_id: HANTOO_MTB_2026.contest_id,
    market: "KR",
    first_day: "2026-10-12",
    last_day: "2026-11-20",
    amount_target: 500_000_000,
    days_target: 5,
    symbols_target: 5,
    orders_target: 5,
    base_capital: 100_000_000,
};

/// The rules of `contest`, when this build knows them.
pub fn contest_rules(contest: &str) -> Option<&'static ContestRules> {
    (contest == HANTOO_MTB_2026_RULES.contest_id).then_some(&HANTOO_MTB_2026_RULES)
}

/// `[start, end)` instants of the market-local dates `first..=last`.
fn local_span(market: &str, first: &str, last: &str) -> Option<(i64, i64)> {
    let tz = market_tz(market_id(market)?);
    let start = NaiveDate::parse_from_str(first, "%Y-%m-%d").ok()?;
    let end = NaiveDate::parse_from_str(last, "%Y-%m-%d")
        .ok()?
        .succ_opt()?;
    let at = |day: NaiveDate| {
        tz.from_local_datetime(&day.and_hms_opt(0, 0, 0)?)
            .earliest()?
            .timestamp_nanos_opt()
    };
    Some((at(start)?, at(end)?))
}

// ── decimals ────────────────────────────────────────────────────────────────

/// A decimal string (`-12.340`) as `(raw, scale)`.
fn parse_decimal(text: &str) -> Option<(i128, u8)> {
    let (negative, body) = match text.strip_prefix('-') {
        Some(body) => (true, body),
        None => (false, text),
    };
    let (whole, fraction) = body.split_once('.').unwrap_or((body, ""));
    if whole.is_empty()
        || !whole.bytes().all(|b| b.is_ascii_digit())
        || !fraction.bytes().all(|b| b.is_ascii_digit())
        || fraction.len() > 18
    {
        return None;
    }
    let raw: i128 = format!("{whole}{fraction}").parse().ok()?;
    Some((if negative { -raw } else { raw }, fraction.len() as u8))
}

fn rescale(raw: i128, from: u8, to: u8) -> Option<i128> {
    raw.checked_mul(10_i128.checked_pow(u32::from(to.checked_sub(from)?))?)
}

/// An exact sum of amounts at differing scales, kept at the largest; `None`
/// once it overflowed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Exact {
    raw: i128,
    scale: u8,
}

impl Exact {
    fn of(raw: i128, scale: u8) -> Exact {
        Exact { raw, scale }
    }

    pub(super) fn add(self, other: Exact) -> Option<Exact> {
        let scale = self.scale.max(other.scale);
        Some(Exact {
            raw: rescale(self.raw, self.scale, scale)?.checked_add(rescale(
                other.raw,
                other.scale,
                scale,
            )?)?,
            scale,
        })
    }

    pub(super) fn sub(self, other: Exact) -> Option<Exact> {
        self.add(Exact {
            raw: other.raw.checked_neg()?,
            scale: other.scale,
        })
    }

    /// Whether it is zero, at whatever scale.
    pub(super) const fn is_zero(self) -> bool {
        self.raw == 0
    }

    pub(super) fn text(self) -> String {
        decimal128(self.raw, self.scale)
    }

    pub(super) fn parse(text: &str) -> Option<Exact> {
        parse_decimal(text).map(|(raw, scale)| Exact { raw, scale })
    }

    /// `self / whole` in basis points (×10 000), truncated toward zero.
    pub(super) fn ratio_bp(self, whole: Exact) -> Option<i128> {
        let scale = self.scale.max(whole.scale);
        let part = rescale(self.raw, self.scale, scale)?;
        let whole = rescale(whole.raw, whole.scale, scale)?;
        (whole != 0).then(|| part.checked_mul(10_000).map(|p| p / whole))?
    }
}

/// `qty × price` of a fill's raw columns.
fn notional(qty: (i64, i64), price: (i64, i64)) -> Option<Exact> {
    let scale = u8::try_from(qty.1.checked_add(price.1)?).ok()?;
    Some(Exact::of(
        i128::from(qty.0).checked_mul(i128::from(price.0))?,
        scale,
    ))
}

/// A money JSON (`{raw, scale}`) as its exact decimal text.
pub(super) fn money_text(value: &Value) -> Option<String> {
    money_of(value).map(Exact::text)
}

fn money_of(value: &Value) -> Option<Exact> {
    let raw = value.get("raw")?.as_i64()?;
    let scale = u8::try_from(value.get("scale")?.as_u64()?).ok()?;
    Some(Exact::of(i128::from(raw), scale))
}

// ── award conditions ────────────────────────────────────────────────────────

/// One broker fill as the contest counts it (`execution.sqlite fills`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContestFill {
    pub fill_id: String,
    pub order_id: String,
    pub instrument_id: String,
    /// `BUY` · `SELL`.
    pub side: String,
    /// `(qty_raw, qty_scale)`.
    pub qty: (i64, i64),
    /// `(price_raw, price_scale)`.
    pub price: (i64, i64),
    pub occurred_at_ns: i64,
}

/// The contest's tradable list as far as it could be read.
pub enum ContestList<'a> {
    /// Read whole: `contains(code)` answers membership.
    Ready {
        contains: &'a dyn Fn(&str) -> bool,
        contest_id: String,
        /// The base date the rules fix the list at — its as-of.
        base_date: String,
        generation: u64,
        size: usize,
    },
    /// Not readable; why.
    NotReady(String),
}

fn progress_bp(value: i128, target: i128) -> Option<i64> {
    (target > 0).then(|| {
        i64::try_from(value.max(0).saturating_mul(10_000) / target)
            .unwrap_or(i64::MAX)
            .min(10_000)
    })
}

fn count_condition(value: usize, target: u64, definition: &str) -> Value {
    let value_i = i128::try_from(value).unwrap_or(i128::MAX);
    json!({
        "value": value,
        "target": target,
        "met": value_i >= i128::from(target),
        "progress_bp": progress_bp(value_i, i128::from(target)),
        "status": "READY",
        "blank_reason": null,
        "definition": definition,
    })
}

/// The award conditions over `fills` (the account's broker fills, any
/// order): only fills whose market-local date lies in the contest window
/// count. 매매금액 = Σ qty × price per side (fees and taxes excluded), the
/// target compared with buy + sell — whether the rules mean that sum is
/// `[U]`, so the sides are stated apart; 매매일수 = distinct local dates with
/// a fill; 매매종목수 = distinct instruments with a fill whose code is on the
/// contest list (`NOT_READY` without the list; an instrument whose code the
/// deployment does not name is listed apart, never counted); Open API 체결
/// 횟수 = distinct orders with a fill (a partly filled order counts once).
pub fn contest_progress(
    rules: &ContestRules,
    fills: &[ContestFill],
    symbol_of: &dyn Fn(&str) -> Option<String>,
    list: ContestList<'_>,
) -> Value {
    let in_window = |fill: &&ContestFill| {
        local_date(rules.market, fill.occurred_at_ns)
            .is_some_and(|day| day.as_str() >= rules.first_day && day.as_str() <= rules.last_day)
    };
    let counted: Vec<&ContestFill> = fills.iter().filter(in_window).collect();
    let (mut buy, mut sell) = (Some(Exact::default()), Some(Exact::default()));
    let mut days = BTreeSet::new();
    let mut orders = BTreeSet::new();
    let mut instruments = BTreeSet::new();
    for fill in &counted {
        let amount = notional(fill.qty, fill.price);
        let sum = if fill.side == "SELL" {
            &mut sell
        } else {
            &mut buy
        };
        *sum = sum.zip(amount).and_then(|(sum, amount)| sum.add(amount));
        if let Some(day) = local_date(rules.market, fill.occurred_at_ns) {
            days.insert(day);
        }
        orders.insert(fill.order_id.as_str());
        instruments.insert(fill.instrument_id.as_str());
    }
    let total = buy.zip(sell).and_then(|(b, s)| b.add(s));
    let amount = match total {
        Some(total) => {
            let target = Exact::of(i128::from(rules.amount_target), 0);
            let ratio = total.ratio_bp(target).map(|bp| bp.clamp(0, 10_000));
            json!({
                "buy": buy.map(Exact::text),
                "sell": sell.map(Exact::text),
                "total": total.text(),
                "value": total.text(),
                "target": rules.amount_target.to_string(),
                "met": total.sub(target).is_some_and(|d| d.raw >= 0),
                "progress_bp": ratio.and_then(|bp| i64::try_from(bp).ok()),
                "status": "READY",
                "blank_reason": null,
                "definition": "체결 금액(수량×체결가, 수수료·세금 제외) — 매수 합·매도 합·합계를 따로 싣고 목표는 합계와 비교",
                "definition_uncertain": "[U] 규정의 '매매금액' 이 매수+매도 합계인지 확인 전",
            })
        }
        None => json!({
            "buy": null, "sell": null, "total": null, "value": null,
            "target": rules.amount_target.to_string(), "met": null, "progress_bp": null,
            "status": "NOT_READY",
            "blank_reason": "체결 금액 합이 정수 범위를 넘음",
            "definition": "체결 금액(수량×체결가, 수수료·세금 제외)",
            "definition_uncertain": "[U] 규정의 '매매금액' 이 매수+매도 합계인지 확인 전",
        }),
    };
    let mut on_list = BTreeSet::new();
    let mut off_list = BTreeSet::new();
    let mut unresolved = BTreeSet::new();
    let symbols = match &list {
        ContestList::NotReady(reason) => {
            for instrument in &instruments {
                match symbol_of(instrument) {
                    Some(code) => {
                        on_list.insert(code);
                    }
                    None => {
                        unresolved.insert(instrument.to_string());
                    }
                }
            }
            json!({
                "value": null, "target": rules.symbols_target, "met": null, "progress_bp": null,
                "status": "NOT_READY",
                "blank_reason": format!("대회 종목 목록을 읽지 못함 — {reason}"),
                "traded_codes": on_list.iter().collect::<Vec<_>>(),
                "outside_list": [],
                "unresolved": unresolved.iter().collect::<Vec<_>>(),
                "list": null,
                "definition": "대회 종목 목록 안 종목 중 체결이 있는 종목 수",
            })
        }
        ContestList::Ready {
            contains,
            contest_id,
            base_date,
            generation,
            size,
        } => {
            for instrument in &instruments {
                match symbol_of(instrument) {
                    Some(code) if contains(&code) => {
                        on_list.insert(code);
                    }
                    Some(code) => {
                        off_list.insert(code);
                    }
                    None => {
                        unresolved.insert(instrument.to_string());
                    }
                }
            }
            let value = on_list.len();
            let value_i = i128::try_from(value).unwrap_or(i128::MAX);
            let target = i128::from(rules.symbols_target);
            let partial = !unresolved.is_empty();
            json!({
                "value": value,
                "target": rules.symbols_target,
                "met": value_i >= target,
                "progress_bp": progress_bp(value_i, target),
                "status": if partial { "PARTIAL" } else { "READY" },
                "blank_reason": partial.then(|| format!(
                    "종목 기호를 모르는 체결 종목 {}개 — 목록 안인지 판정하지 않음(세지 않음)",
                    unresolved.len()
                )),
                "traded_codes": on_list.iter().collect::<Vec<_>>(),
                "outside_list": off_list.iter().collect::<Vec<_>>(),
                "unresolved": unresolved.iter().collect::<Vec<_>>(),
                // The list is the rules' fixed base date's; its collector is stopped (index.krx.co.kr
                // terms, lead 2026-10-18) and the rules never move the date.
                "list": {"contest_id": contest_id, "base_date": base_date, "generation": generation, "size": size},
                "definition": "대회 종목 목록 안 종목 중 체결이 있는 종목 수",
            })
        }
    };
    let window = local_span(rules.market, rules.first_day, rules.last_day);
    let mut trading_days = count_condition(
        days.len(),
        rules.days_target,
        "체결이 있는 거래일 수(시장 현지 날짜)",
    );
    trading_days["dates"] = json!(days.iter().collect::<Vec<_>>());
    json!({
        "contest_id": rules.contest_id,
        "market": rules.market,
        "window": {
            "first_day": rules.first_day,
            "last_day": rules.last_day,
            "from": at_value(window.map(|w| w.0)),
            "until": at_value(window.map(|w| w.1)),
        },
        "basis": "BROKER_FILLS",
        "fills_in_window": counted.len(),
        "fills_outside_window": fills.len() - counted.len(),
        "trade_amount": amount,
        "trading_days": trading_days,
        "symbols": symbols,
        "api_orders": count_condition(
            orders.len(),
            rules.orders_target,
            "체결이 1건 이상 있는 주문 수 — 한 주문의 분할 체결은 1회",
        ),
    })
}

/// The account's fills of the contest window (`[from, until)`, read whole).
fn window_fills(
    conn: &Connection,
    account_id: &str,
    from: i64,
    until: i64,
) -> rusqlite::Result<Vec<ContestFill>> {
    let mut stmt = conn.prepare(
        "SELECT fill_id, order_id, instrument_id, side, qty_raw, qty_scale, price_raw, price_scale, occurred_at_ns \
         FROM fills WHERE account_id = ?1 AND occurred_at_ns >= ?2 AND occurred_at_ns < ?3 \
         ORDER BY occurred_at_ns, fill_id",
    )?;
    let rows = stmt.query_map(params![account_id, from, until], |r| {
        Ok(ContestFill {
            fill_id: r.get(0)?,
            order_id: r.get(1)?,
            instrument_id: r.get(2)?,
            side: r.get(3)?,
            qty: (r.get(4)?, r.get(5)?),
            price: (r.get(6)?, r.get(7)?),
            occurred_at_ns: r.get(8)?,
        })
    })?;
    rows.collect()
}

// ── the contest list ────────────────────────────────────────────────────────

/// The contest list under `root`, read once per committed generation (the
/// loader verifies every file's sha256; the partition's `CURRENT` is read on
/// every call to see a new generation).
fn contest_universe(root: &Path) -> Result<Arc<ContestUniverse>, String> {
    type Cache = BTreeMap<PathBuf, (u64, Arc<ContestUniverse>)>;
    static CACHE: std::sync::Mutex<Option<Cache>> = std::sync::Mutex::new(None);
    let year: i32 = HANTOO_MTB_2026
        .base_date
        .get(..4)
        .and_then(|y| y.parse().ok())
        .ok_or_else(|| "대회 기준일에 연도 없음".to_string())?;
    let current = stock_domain::lake::relations_partition_segment(CONTEST_SOURCE_ID, year)
        .ok()
        .and_then(|partition| {
            stock_lake::layout::partition_dir(
                root,
                stock_domain::canonical::RELATIONS_DATASET,
                &partition,
            )
            .ok()
        })
        .and_then(|dir| stock_lake::layout::read_current(&dir).ok().flatten());
    if let Some(generation) = current {
        let cache = CACHE
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some((known, universe)) = cache.as_ref().and_then(|c| c.get(root))
            && *known == generation
        {
            return Ok(Arc::clone(universe));
        }
    }
    let universe = Arc::new(load_contest_universe(root, &HANTOO_MTB_2026)?);
    let mut cache = CACHE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    cache.get_or_insert_with(BTreeMap::new).insert(
        root.to_path_buf(),
        (universe.generation(), Arc::clone(&universe)),
    );
    Ok(universe)
}

// ── execd's status file ─────────────────────────────────────────────────────

/// A status file written whole (`{schema, produced_at_ns, producer, <list>}`:
/// execd's `paper_venue_status.json`, the runner's `paper_account_status.json`,
/// the live execd's `live_venue_status.json` — [`super::live`]) as one read
/// found it.
pub(crate) enum StatusFile {
    Missing,
    Unreadable(String),
    Loaded {
        produced_at_ns: Option<i64>,
        producer: Option<String>,
        items: Vec<Value>,
    },
}

pub(crate) fn read_status_file(path: &Path, schema: &str, list: &str) -> StatusFile {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return StatusFile::Missing,
        Err(error) => return StatusFile::Unreadable(format!("읽을 수 없음 — {error}")),
    };
    let doc: Value = match serde_json::from_slice(&bytes) {
        Ok(doc) => doc,
        Err(error) => return StatusFile::Unreadable(format!("JSON 아님 — {error}")),
    };
    if doc.get("schema").and_then(Value::as_str) != Some(schema) {
        return StatusFile::Unreadable(format!("스키마가 {schema} 아님"));
    }
    let Some(items) = doc.get(list).and_then(Value::as_array) else {
        return StatusFile::Unreadable(format!("{list} 목록 없음"));
    };
    StatusFile::Loaded {
        produced_at_ns: doc.get("produced_at_ns").and_then(Value::as_i64),
        producer: doc
            .get("producer")
            .and_then(Value::as_str)
            .map(str::to_string),
        items: items.clone(),
    }
}

/// How current the status entry is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Freshness {
    Fresh,
    Stale,
    NotJudged,
}

impl Freshness {
    pub(super) const fn code(self) -> &'static str {
        match self {
            Freshness::Fresh => "FRESH",
            Freshness::Stale => "STALE",
            Freshness::NotJudged => "NOT_JUDGED",
        }
    }
}

/// The account's venue as execd's file states it.
pub(super) struct VenueRead {
    pub(super) json: Value,
    pub(super) entry: Option<Value>,
    pub(super) freshness: Freshness,
    pub(super) file: SourceFile,
}

pub(super) fn venue_read(
    state_dir: &Path,
    account_id: &str,
    decl: Option<&PaperDecl>,
    now_ns: i64,
) -> VenueRead {
    // Execd's file, in its own directory once deploy moved it there (item A).
    let path = crate::deploy::execd_state_dir(state_dir).join(PAPER_STATUS_FILE);
    let read = read_status_file(&path, PAPER_STATUS_SCHEMA, "venues");
    let declared = decl.is_some();
    let blank = |status: &str, reason: String, file: Value| {
        json!({
            "status": status, "declared": declared,
            "state": null, "reason_code": null, "order_capability": null, "new_risk_ready": null,
            "degraded": null, "manual_intervention": null, "universe_generation": null,
            "notices_connected": null, "account_truth": null,
            "file": file, "blank_reason": reason,
        })
    };
    let file_entry = |status: SourceStatus, reason: Option<String>| SourceFile {
        name: "paper_venue_status",
        path: path.display().to_string(),
        mtime: None,
        status,
        blank_reason: reason,
    };
    match read {
        StatusFile::Missing => {
            let reason = if declared {
                "배포 설정이 이 모의 계좌를 선언했으나 집행기 상태 기록 없음 — 집행기 미기동 또는 상태 기록을 쓰기 전 판본".to_string()
            } else {
                "모의 계좌 미선언 — 배포 설정에 이 계좌의 모의 계좌 선언도, 집행기 상태 기록도 없음"
                    .to_string()
            };
            VenueRead {
                json: blank(
                    if declared {
                        "NOT_REPORTED"
                    } else {
                        "NOT_DECLARED"
                    },
                    reason.clone(),
                    Value::Null,
                ),
                entry: None,
                freshness: Freshness::NotJudged,
                file: file_entry(SourceStatus::Missing, Some(reason)),
            }
        }
        StatusFile::Unreadable(reason) => {
            let reason = format!("집행기 모의 계좌 상태 기록 {reason}");
            VenueRead {
                json: blank("UNREADABLE", reason.clone(), Value::Null),
                entry: None,
                freshness: Freshness::NotJudged,
                file: file_entry(SourceStatus::Unreadable, Some(reason)),
            }
        }
        StatusFile::Loaded {
            produced_at_ns,
            producer,
            items: venues,
        } => {
            let entry = venues
                .iter()
                .find(|v| v.get("account_id").and_then(Value::as_str) == Some(account_id))
                .cloned();
            let age_ns = produced_at_ns.map(|at| now_ns.saturating_sub(at));
            let enabled = entry
                .as_ref()
                .and_then(|e| e.get("state"))
                .and_then(Value::as_str)
                == Some("ENABLED");
            let stale_after_ns = decl
                .and_then(|d| d.cash_validity_ms)
                .and_then(|ms| i64::try_from(ms).ok())
                .and_then(|ms| ms.checked_mul(1_000_000));
            let (freshness, freshness_reason) = match (
                entry.is_some(),
                enabled,
                stale_after_ns,
                age_ns,
            ) {
                (false, _, _, _) => (
                    Freshness::NotJudged,
                    Some("이 계좌의 항목 없음".to_string()),
                ),
                (true, false, _, _) => (
                    Freshness::NotJudged,
                    Some(
                        "열리지 않은(DISABLED) 모의 계좌는 상태가 바뀔 때만 기록 — 기록 시각만 표기"
                            .to_string(),
                    ),
                ),
                (true, true, None, _) => (
                    Freshness::NotJudged,
                    Some(
                        "배포 설정에 이 계좌의 cash_validity_ms 없음 — 낡음 기준 없음".to_string(),
                    ),
                ),
                (true, true, Some(_), None) => (
                    Freshness::NotJudged,
                    Some("상태 기록에 기록 시각 없음".to_string()),
                ),
                (true, true, Some(limit), Some(age)) if age > limit => (
                    Freshness::Stale,
                    Some(format!(
                        "집행기가 {} 이후 상태를 다시 쓰지 않음 — 현금 확인 주기({}초)를 넘김, 집행기가 멈췄을 수 있음",
                        produced_at_ns
                            .map_or_else(|| "상태 기록에 기록 시각 없음".to_string(), at_text),
                        limit / 1_000_000_000
                    )),
                ),
                (true, true, Some(_), Some(_)) => (Freshness::Fresh, None),
            };
            let mut file = json!({
                "path": path.display().to_string(),
                "produced_at": at_value(produced_at_ns),
                "producer": producer,
                "age_sec": age_ns.map(|ns| ns / 1_000_000_000),
                "freshness": freshness.code(),
                "stale_after_sec": stale_after_ns.map(|ns| ns / 1_000_000_000),
                "freshness_reason": freshness_reason,
            });
            reason_nulls(&mut file, |key| match key {
                "stale_after_sec" => unjudgeable(
                    "배포 설정에 이 계좌의 cash_validity_ms 없음 — 낡음 기준 없음",
                    "배포 설정 [[paper]] cash_validity_ms",
                    "값 없음",
                ),
                "produced_at" | "age_sec" => unjudgeable(
                    "집행기 상태 기록에 기록 시각 없음",
                    "paper_venue_status.json produced_at_ns",
                    "시각 없음",
                ),
                _ => unjudgeable(
                    format!("집행기 상태 기록에 {key} 없음"),
                    "paper_venue_status.json",
                    "칸 없음",
                ),
            });
            let source = file_entry(
                if freshness == Freshness::Stale {
                    SourceStatus::Stale
                } else {
                    SourceStatus::Ok
                },
                freshness_reason
                    .clone()
                    .filter(|_| freshness == Freshness::Stale),
            );
            let Some(entry) = entry else {
                let listed: Vec<&str> = venues
                    .iter()
                    .filter_map(|v| v.get("account_id").and_then(Value::as_str))
                    .collect();
                let reason = format!(
                    "{} — 집행기 상태 기록에 이 계좌 없음(기록된 계좌: {})",
                    if declared {
                        "모의 계좌 선언됨"
                    } else {
                        "모의 계좌 미선언"
                    },
                    if listed.is_empty() {
                        "없음".to_string()
                    } else {
                        listed.join(", ")
                    }
                );
                return VenueRead {
                    json: blank(
                        if declared {
                            "NOT_REPORTED"
                        } else {
                            "NOT_DECLARED"
                        },
                        reason,
                        file,
                    ),
                    entry: None,
                    freshness,
                    file: source,
                };
            };
            let field = |key: &str| entry.get(key).cloned().unwrap_or(Value::Null);
            let mut json = json!({
                "status": "REPORTED",
                "declared": declared,
                "state": field("state"),
                "reason_code": field("reason_code"),
                "order_capability": field("order_capability"),
                "new_risk_ready": field("new_risk_ready"),
                "degraded": field("degraded"),
                "manual_intervention": field("manual_intervention"),
                "universe_generation": field("universe_generation"),
                "notices_connected": field("notices_connected"),
                "account_truth": field("account_truth"),
                "file": file,
                "blank_reason": (freshness == Freshness::Stale).then_some(freshness_reason).flatten(),
            });
            reason_nulls(&mut json, |key| venue_field_blank(&entry, key));
            VenueRead {
                json,
                entry: Some(entry),
                freshness,
                file: source,
            }
        }
    }
}

/// Why `key` of execd's status of this venue is blank: an execd build without the field, a
/// venue not opened, an open venue without a closing code, the contest list not read.
fn venue_field_blank(entry: &Value, key: &str) -> Value {
    if entry.get(key).is_none() {
        return unjudgeable(
            format!("집행기 상태 기록에 {key} 없음 — 이 칸을 싣기 전 집행기 판본"),
            "paper_venue_status.json",
            "키 없음",
        );
    }
    let disabled = entry.get("state").and_then(Value::as_str) == Some("DISABLED");
    let contest = entry
        .get("degraded")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .find(|reason| reason.starts_with("contest list NOT_READY"));
    match key {
        _ if disabled => not_applicable(
            "모의 계좌가 열리지 않음(DISABLED) — 브로커에 연결하지 않아 이 값이 없음",
        ),
        "reason_code" => not_applicable("모의 계좌가 열려 있음(ENABLED) — 닫힌 사유 코드 없음"),
        "universe_generation" => match contest {
            Some(reason) => not_ready(
                format!("대회 종목 목록 준비 안 됨 — {reason}"),
                None,
                None,
                "",
            ),
            None => unjudgeable(
                "집행기가 대회 종목 목록 판본을 싣지 않았고 degraded 에도 사유 없음",
                "paper_venue_status.json",
                "판본 없음",
            ),
        },
        _ => unjudgeable(
            format!("집행기가 {key} 를 비워 보냄"),
            "paper_venue_status.json",
            "값 없음",
        ),
    }
}

/// `broker_cash` of the paper model, or why there is none.
pub(super) fn broker_cash_json(
    venue: &VenueRead,
    currency: &str,
    now_ns: i64,
) -> (Value, Option<String>) {
    broker_cash_of(
        venue.entry.as_ref(),
        venue.json["blank_reason"]
            .as_str()
            .unwrap_or("집행기 모의 계좌 상태 없음"),
        venue.freshness == Freshness::Stale,
        "모의 계좌가",
        "paper_venue_status.json",
        currency,
        now_ns,
    )
}

/// `broker_cash` of an execd status entry (`entry`: the cash observation execd
/// last published to the runner, as its file restates it), or why there is
/// none. `missing` = why there is no entry, `subject` = the venue as a
/// sentence's subject ("모의 venue 가", "실거래 거래처가"), `file` = the status
/// file named in the reasons.
pub(crate) fn broker_cash_of(
    entry: Option<&Value>,
    missing: &str,
    stale: bool,
    subject: &str,
    file: &str,
    currency: &str,
    now_ns: i64,
) -> (Value, Option<String>) {
    let Some(entry) = entry else {
        return (Value::Null, Some(missing.to_string()));
    };
    let cash = match entry.get("broker_cash") {
        Some(cash @ Value::Object(_)) => cash,
        Some(Value::Null) => {
            return (
                Value::Null,
                Some(
                    if entry.get("state").and_then(Value::as_str) == Some("ENABLED") {
                        "집행기가 아직 브로커 현금을 러너에 게시하지 않음 — 첫 잔고·주문가능 조회 전".to_string()
                    } else {
                        format!("{subject} 열리지 않아(DISABLED) 브로커 조회 없음")
                    },
                ),
            );
        }
        _ => {
            return (
                Value::Null,
                Some(
                    "상태 기록에 브로커 현금 없음 — 브로커 현금을 싣기 전 집행기 판본".to_string(),
                ),
            );
        }
    };
    let amount = |key: &str| cash.get(key).and_then(money_of).map(Exact::text);
    let quality = cash.get("quality").and_then(Value::as_str);
    let valid_until = cash.get("valid_until_ns").and_then(Value::as_i64);
    let mut reasons = Vec::new();
    if quality != Some("HEALTHY") {
        // The quality in words (FIX-1025 E13: no codes on the screen).
        let word = match quality {
            Some("STALE") => "지연 — 허용 시간보다 오래된 조회",
            Some("DEGRADED") => "품질 저하 — 조회 일부가 결손",
            Some("MISSING") => "값 없음 — 증권사 답에 칸이 없음",
            Some("UNSUPPORTED") => "이 거래처가 지원하지 않는 값",
            Some("CONFLICTED") => "증권사 답끼리 값이 다름",
            Some(_) => "정상이 아님",
            None => "품질 칸 없음",
        };
        reasons.push(format!(
            "브로커 현금 품질 {word}{}",
            cash.get("reason")
                .and_then(Value::as_str)
                .map(|r| format!(" — {r}"))
                .unwrap_or_default()
        ));
    }
    if valid_until.is_some_and(|until| now_ns > until) {
        reasons.push("집행기가 정한 사용 기한이 지남".to_string());
    }
    if stale {
        reasons.push("집행기 상태 기록이 낡음".to_string());
    }
    // The broker's own total (KIS 잔고 총평가금액), from the balance answer execd published
    // beside the cash while it was fresh (`BrokerBalanceFacts::total_eval`). A US account's
    // answer states none in dollars, so it is the broker's dollar pieces added
    // ([`us_total_eval`]) — here, the one reader of execd's cash, so the account card, the P&L
    // block, the combined NAV and the order preview all state the same total.
    let balance = cash.get("balance").filter(|b| b.is_object());
    let stated = balance.and_then(|b| b.get("total_eval")).and_then(money_of);
    let composed = match (stated, balance) {
        // KIS 모의 해외 only — Toss states its own (`toss_venue` cap basis).
        (None, Some(b))
            if currency == "USD"
                && cash.get("venue").and_then(Value::as_str) == Some("KIS_PAPER") =>
        {
            Some(us_total_eval(b, cash))
        }
        _ => None,
    };
    let total_eval = stated
        .or_else(|| {
            composed
                .as_ref()
                .and_then(|c| c.as_ref().ok())
                .map(|t| Exact::of(i128::from(t.total_raw), t.scale))
        })
        .map(Exact::text);
    // A composed total that carries execd's flow estimates (the working buys' hold, an unsettled
    // session's cash) is provisional at any hour, the regular session included (O-26 #3).
    let estimated = composed
        .as_ref()
        .and_then(|c| c.as_ref().ok())
        .and_then(us_total_estimated);
    let total_eval_basis = match &composed {
        Some(Ok(_)) => json!(US_TOTAL_EVAL_BASIS),
        _ => Value::Null,
    };
    let total_eval_why = match (balance, &total_eval, &composed) {
        (_, Some(_), _) => Value::Null,
        (None, None, _) => unjudgeable(
            "집행기가 신선한 잔고 응답을 싣지 않음 — 잔고 조회가 아직 없거나 허용 시간보다 오래됨",
            &format!("{file} broker_cash.balance"),
            "값 없음",
        ),
        (Some(_), None, Some(Err(missing))) => unjudgeable(
            format!(
                "모의 해외 잔고 응답은 달러 총평가금액을 적지 않아 보유 평가금액 합 · 주문가능현금 · 걸린 매수가 묶은 현금을 더하는데 {missing} — 일부만 더하지 않음"
            ),
            &format!("{file} broker_cash.balance"),
            "값 없음",
        ),
        (Some(b), None, _) => unjudgeable(
            format!(
                "잔고 응답({})의 총평가금액을 집행기가 싣지 않음",
                b.get("source_tr")
                    .and_then(Value::as_str)
                    .unwrap_or("TR 칸 없음")
            ),
            &format!("{file} broker_cash.balance"),
            "값 없음",
        ),
    };
    let mut out = json!({
        "orderable_cash": amount("orderable_cash"),
        "deposit": amount("deposit"),
        "total_eval": total_eval,
        "total_eval_blank_reason": total_eval_why,
        "total_eval_basis": total_eval_basis,
        "total_eval_as_of": at_value(balance.and_then(|b| b.get("as_of_ns")).and_then(Value::as_i64)),
        "total_eval_source_tr": balance.and_then(|b| b.get("source_tr")).cloned().unwrap_or(Value::Null),
        "currency": currency,
        "as_of": at_value(cash.get("as_of_ns").and_then(Value::as_i64)),
        "observed_at": at_value(cash.get("observed_at_ns").and_then(Value::as_i64)),
        "valid_until": at_value(valid_until),
        "quality": quality,
        "source_tr": cash.get("source_tr").cloned().unwrap_or(Value::Null),
        "reason": cash.get("reason").cloned().unwrap_or(Value::Null),
        "usable_now": reasons.is_empty(),
        "blank_reason": join(&reasons),
    });
    reason_nulls(&mut out, |key| match key {
        "reason" if quality == Some("HEALTHY") => {
            not_applicable("브로커 현금 품질 정상 — 품질 사유 없음")
        }
        "total_eval_basis" if stated.is_some() => {
            not_applicable("증권사가 총평가금액을 적음 — 서버가 더하지 않음")
        }
        "total_eval_basis" => not_applicable("총평가금액 없음 — 더한 근거 없음"),
        _ => unjudgeable(
            format!("집행기가 브로커 현금의 {key} 를 싣지 않음"),
            &format!("{file} broker_cash"),
            "값 없음",
        ),
    });
    if let Some(words) = estimated {
        // `broker_book` replaces the cause with the close window's when a closed session waits
        // for its close row (`UnsettledUsClose`) — the same flows, said for that window.
        out["total_eval_provisional"] = json!(true);
        out["total_eval_provisional_reason"] = not_ready(words, None, None, "");
    }
    (out, None)
}

/// Why a composed US total `t` is provisional, or `None` when it is the broker's figures alone
/// (O-26 #3, 2026-11-04): the working buys' hold and the unsettled cash are not stated by KIS —
/// execd fills them from the trade date's opening 주문가능현금 and the day's flows with the fee
/// schedule's fees (`execution::BrokerBalanceFacts`), so a total carrying either is an estimate
/// until KIS's batch (O-22b measured ±hundreds of dollars a session against it). Until
/// 2026-11-04 only a read after the close was marked (`broker_book::UnsettledUsClose`): during
/// the session a total with a working buy's hold was shown as the broker's.
fn us_total_estimated(t: &crate::execution::UsComposedTotal) -> Option<String> {
    let money = |raw: i64| Exact::of(i128::from(raw), t.scale).text();
    let mut pieces = Vec::new();
    if t.hold_raw != 0 {
        pieces.push(format!("걸린 매수가 묶은 현금 {}", money(t.hold_raw)));
    }
    if t.unsettled_raw != 0 {
        pieces.push(format!("미정산 현금 {}", money(t.unsettled_raw)));
    }
    (!pieces.is_empty()).then(|| {
        format!(
            "집행기 추정 포함 — {} 는 증권사가 적은 값이 아니라 거래일 시작 주문가능현금 + 그날 매도 − 매수 − \
             수수료표 수수료 − 지금 주문가능현금으로 메운 값(KIS 모의 해외는 달러 총평가금액을 적지 않음 · \
             증권사 아침 정산값과 세션마다 수백 달러 차가 날 수 있음)",
            pieces.join(" · ")
        )
    })
}

/// How a US account's total is made ([`us_total_eval`]).
pub(super) const US_TOTAL_EVAL_BASIS: &str = "보유 평가금액 합 + 주문가능현금 + 걸린 매수가 묶은 현금 + 미정산 현금 — 증권사 달러 값을 서버가 더함(모의 해외는 달러 총평가금액을 적지 않음 · 묶은 현금 = 거래일 시작 주문가능현금 + 오늘 매도 − 매수 − 수수료표 수수료 − 지금 주문가능현금, 걸린 매수 없으면 0 · 미정산 현금 = 증권사 아침 정산 전 세션의 같은 흐름 중 주문가능현금에 아직 없는 몫, 정산 뒤 0 — 금요일분은 월요일 정산) · 마감 기록과 같은 합(UsComposedTotal)";

/// A US account's total (정민님 2026-10-27 "왜 미장은 총 평가금액이 없냐" · "핵심인건데"): KIS 모의
/// 해외 states none in dollars — its totals block (`account_totals`) is KRW-scale and mixes
/// currencies, so it is not read. So the total is the broker's own dollar pieces added —
/// `crate::execution::UsComposedTotal`, the very sum the runner's session row makes (정민님
/// 2026-11-04: one formula): Σ 평가금액 of the balance's holding rows, 주문가능현금, the cash
/// working buys hold and the cash an unsettled session's flows put in the account that
/// 주문가능현금 does not count yet (execd's `unsettled_cash` — Saturday morning a Friday's sales
/// are not in 주문가능현금 until Monday's batch). Every piece or none: `Err` names the missing
/// pieces, never a partial total.
fn us_total_eval(
    balance: &Value,
    cash: &Value,
) -> Result<crate::execution::UsComposedTotal, String> {
    use crate::execution::{BrokerBalanceFacts, UsComposedTotal, UsTotalGap};
    let facts: BrokerBalanceFacts = serde_json::from_value(balance.clone())
        .map_err(|error| format!("집행기 잔고 응답을 읽지 못함({error})"))?;
    let orderable = cash
        .get("orderable_cash")
        .cloned()
        .and_then(|value| serde_json::from_value::<stock_domain::numeric::Money>(value).ok());
    match UsComposedTotal::of(orderable, &facts) {
        Ok(total) => Ok(total),
        Err(gaps) => Err(gaps
            .iter()
            .map(|gap| match gap {
                UsTotalGap::Orderable => "주문가능현금 없음".to_string(),
                UsTotalGap::Hold => "걸린 매수가 묶은 현금 없음(오늘 주문 조회 전, 걸린 매수가 있는데 집행기가 거래일 시작 현금을 보지 못함, 또는 읽지 못한 주문 행)".to_string(),
                UsTotalGap::Unsettled => "미정산 현금 없음(정산 전 세션에 주문이 있는데 집행기에 그 거래일 시작 현금 기록이 없음, 또는 읽지 못한 주문 행)".to_string(),
                UsTotalGap::HeldCount => format!(
                    "보유 행이 {}개뿐(응답이 센 종목 {})",
                    facts.holdings.len(),
                    facts
                        .held_instruments
                        .map_or_else(|| "수 없음".to_string(), |held| format!("{held}개"))
                ),
                UsTotalGap::EvalAmount(symbol) => format!("{symbol} 의 평가금액 없음"),
                UsTotalGap::Scale => "금액 자릿수가 서로 다름".to_string(),
                UsTotalGap::Overflow => "합이 자릿수를 넘음".to_string(),
            })
            .collect::<Vec<_>>()
            .join(" · ")),
    }
}

// ── unknown orders · divergence ─────────────────────────────────────────────

/// `(symbol, name, why the name is blank)` of `instrument`.
fn instrument_cells(
    instrument: Option<&str>,
    instruments: &InstrumentMap,
    names: &NameIndex,
) -> (Value, Value, Option<String>) {
    let Some(instrument) = instrument else {
        return (Value::Null, Value::Null, None);
    };
    let symbol = instruments.symbol(instrument);
    let (name, why) = named(names, instruments.market(instrument), symbol);
    (
        symbol.map_or(Value::Null, |s| Value::String(s.to_string())),
        name,
        why,
    )
}

/// Why a blank cell of an `unknown_orders` row from `source` is blank: what that source keeps.
fn unknown_cell_blank(
    source: &str,
    field: &str,
    instrument: bool,
    name_why: Option<&str>,
) -> Value {
    let no_order = || {
        unjudgeable(
            "이 의도의 주문 행이 orders 에 없음 — 주문 id·종목·방향을 채울 행이 없음",
            "execution.sqlite orders",
            "행 없음",
        )
    };
    match (source, field) {
        (_, "symbol") if instrument => unjudgeable(
            "배포 설정에 이 종목의 시장 기호 없음",
            "배포 설정 종목 지도",
            "기호 없음",
        ),
        (_, "name") if instrument => unjudgeable(
            name_why.unwrap_or("종목 이름을 찾지 못함").to_string(),
            "종목 사전",
            "이름 없음",
        ),
        ("RECONCILE_MANUAL_INTERVENTION", _) => not_applicable(
            "운영자 개입 대조 행 — 주문 하나에 묶이지 않아 주문 id·의도·방향·수량·브로커 응답이 없음(대조 내용은 reconcile_divergence)",
        ),
        (_, "order_id" | "instrument_id" | "symbol" | "name" | "side") => no_order(),
        ("VENUE_MANUAL_INTERVENTION", _) => unjudgeable(
            "집행기 상태 기록의 운영자 개입 목록은 의도 id 만 싣는다 — 주문 상태·수량·브로커 번호·시각 없음",
            "paper_venue_status.json manual_intervention",
            "의도 id 만",
        ),
        (_, "broker_order_id") => not_ready(
            "브로커 주문번호 미수신 — 제출 결과를 아직 확인하지 못함",
            None,
            None,
            "",
        ),
        ("ORDER_UNKNOWN_RECOVERY", "msg_cd" | "detail") => not_applicable(
            "주문 원장 행에는 브로커 응답이 없음 — 같은 의도의 제출 기록(SUBMIT_*) 행에 있음",
        ),
        (_, "msg_cd" | "detail") => not_ready(
            "브로커 응답 미수신 — 제출 응답(코드·원문)이 오지 않음",
            None,
            None,
            "",
        ),
        (_, "qty") => unjudgeable(
            "브로커 제출 기록에는 수량이 없음 — 같은 의도의 주문 행(ORDER_UNKNOWN_RECOVERY)에 있음",
            "execution.sqlite execution_broker_submits",
            "수량 칸 없음",
        ),
        _ => unjudgeable(format!("{source} 행에 {field} 없음"), source, "칸 없음"),
    }
}

fn unknown_orders(
    conn: &Connection,
    account_id: &str,
    manual: &[Value],
    instruments: &InstrumentMap,
    names: &NameIndex,
) -> rusqlite::Result<Vec<Value>> {
    let mut rows = Vec::new();
    let row = |source: &str,
               order_id: Option<String>,
               intent_id: Option<String>,
               instrument: Option<String>,
               side: Option<String>,
               qty: Option<String>,
               state: Option<String>,
               broker_order_id: Option<String>,
               msg_cd: Option<String>,
               at: Option<i64>,
               detail: Option<String>| {
        let (symbol, name, name_why) = instrument_cells(instrument.as_deref(), instruments, names);
        let mut out = json!({
            "source": source, "order_id": order_id, "intent_id": intent_id,
            "instrument_id": instrument, "symbol": symbol, "name": name,
            "side": side, "qty": qty, "state": state, "broker_order_id": broker_order_id,
            "msg_cd": msg_cd, "at": at_value(at), "detail": detail,
        });
        reason_nulls(&mut out, |field| {
            unknown_cell_blank(source, field, instrument.is_some(), name_why.as_deref())
        });
        out
    };
    {
        let mut stmt = conn.prepare(
            "SELECT order_id, intent_id, instrument_id, side, qty_raw, qty_scale, state, broker_order_id, updated_at_ns \
             FROM orders WHERE account_id = ?1 AND state = 'UNKNOWN_RECOVERY' ORDER BY updated_at_ns DESC, order_id",
        )?;
        let found = stmt.query_map([account_id], |r| {
            Ok(row(
                "ORDER_UNKNOWN_RECOVERY",
                Some(r.get(0)?),
                Some(r.get(1)?),
                Some(r.get(2)?),
                Some(r.get(3)?),
                Some(read::decimal(r.get(4)?, r.get(5)?)),
                Some(r.get(6)?),
                r.get(7)?,
                None,
                Some(r.get(8)?),
                None,
            ))
        })?;
        for item in found {
            rows.push(item?);
        }
    }
    {
        let mut stmt = conn.prepare(
            "SELECT s.intent_id, s.outcome, s.broker_order_id, s.msg_cd, s.msg, s.attempt_at_ns, \
             (SELECT order_id FROM orders o WHERE o.intent_id = s.intent_id LIMIT 1), \
             (SELECT instrument_id FROM orders o WHERE o.intent_id = s.intent_id LIMIT 1), \
             (SELECT side FROM orders o WHERE o.intent_id = s.intent_id LIMIT 1) \
             FROM execution_broker_submits s WHERE s.account_id = ?1 AND s.outcome IN ('UNKNOWN', 'PENDING') \
             ORDER BY s.attempt_at_ns DESC, s.intent_id",
        )?;
        let found = stmt.query_map([account_id], |r| {
            let outcome: String = r.get(1)?;
            Ok(row(
                if outcome == "PENDING" {
                    "SUBMIT_PENDING"
                } else {
                    "SUBMIT_UNKNOWN"
                },
                r.get(6)?,
                Some(r.get(0)?),
                r.get(7)?,
                r.get(8)?,
                None,
                Some(outcome),
                r.get(2)?,
                r.get(3)?,
                Some(r.get(5)?),
                r.get(4)?,
            ))
        })?;
        for item in found {
            rows.push(item?);
        }
    }
    for intent in manual.iter().filter_map(Value::as_str) {
        let (order_id, instrument, side): (Option<String>, Option<String>, Option<String>) = conn
            .query_row(
                "SELECT order_id, instrument_id, side FROM orders WHERE intent_id = ?1 LIMIT 1",
                [intent],
                |r| Ok((Some(r.get(0)?), Some(r.get(1)?), Some(r.get(2)?))),
            )
            .or_else(|error| match error {
                rusqlite::Error::QueryReturnedNoRows => Ok((None, None, None)),
                other => Err(other),
            })?;
        rows.push(row(
            "VENUE_MANUAL_INTERVENTION",
            order_id,
            Some(intent.to_string()),
            instrument,
            side,
            None,
            None,
            None,
            None,
            None,
            Some("모의 계좌가 브로커 증거와 맞추지 못해 운영자에게 넘긴 주문".to_string()),
        ));
    }
    {
        let mut stmt = conn.prepare(
            "SELECT reconcile_id, instrument_id, order_id, detail, opened_at_ns FROM execution_reconcile \
             WHERE account_id = ?1 AND state = 'MANUAL_INTERVENTION_REQUIRED' AND resolved_at_ns IS NULL \
             ORDER BY opened_at_ns DESC, reconcile_id",
        )?;
        let found = stmt.query_map([account_id], |r| {
            let reconcile_id: String = r.get(0)?;
            let detail: String = r.get(3)?;
            Ok(row(
                "RECONCILE_MANUAL_INTERVENTION",
                r.get(2)?,
                None,
                Some(r.get(1)?),
                None,
                None,
                Some("MANUAL_INTERVENTION_REQUIRED".to_string()),
                None,
                None,
                Some(r.get(4)?),
                Some(format!("{reconcile_id}: {detail}")),
            ))
        })?;
        for item in found {
            rows.push(item?);
        }
    }
    Ok(rows)
}

pub(super) fn divergence(
    conn: &Connection,
    account_id: &str,
    instruments: &InstrumentMap,
    names: &NameIndex,
) -> rusqlite::Result<Vec<Value>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT reconcile_id, instrument_id, order_id, state, expected_json, observed_json, detail, opened_at_ns \
         FROM execution_reconcile WHERE account_id = ?1 AND resolved_at_ns IS NULL AND state <> 'MATCHED' \
         ORDER BY opened_at_ns DESC, reconcile_id LIMIT {}",
        LIST_CAP + 1
    ))?;
    let rows = stmt.query_map([account_id], |r| {
        let instrument: String = r.get(1)?;
        let parse =
            |text: String| serde_json::from_str::<Value>(&text).unwrap_or(Value::String(text));
        let (symbol, name, name_why) = instrument_cells(Some(&instrument), instruments, names);
        let mut out = json!({
            "reconcile_id": r.get::<_, String>(0)?,
            "instrument_id": instrument,
            "symbol": symbol,
            "name": name,
            "order_id": r.get::<_, Option<String>>(2)?,
            "state": r.get::<_, String>(3)?,
            "expected": parse(r.get(4)?),
            "observed": parse(r.get(5)?),
            "detail": r.get::<_, String>(6)?,
            "opened_at": at_value(Some(r.get(7)?)),
        });
        reason_nulls(&mut out, |field| match field {
            "order_id" => not_applicable("계좌·종목 단위 대조 — 주문 하나에 묶이지 않음"),
            "symbol" => unjudgeable(
                "배포 설정에 이 종목의 시장 기호 없음",
                "배포 설정 종목 지도",
                "기호 없음",
            ),
            "name" => unjudgeable(
                name_why
                    .as_deref()
                    .unwrap_or("종목 이름을 찾지 못함")
                    .to_string(),
                "종목 사전",
                "이름 없음",
            ),
            _ => unjudgeable(
                format!("대조 행에 {field} 없음"),
                "execution.sqlite execution_reconcile",
                "칸 없음",
            ),
        });
        Ok(out)
    })?;
    rows.collect()
}

// ── the contest return ──────────────────────────────────────────────────────

/// `contest.return`: {(총평가금액 − base)/base}×100 with 총평가금액 = the
/// broker's own 총평가금액 — KIS 잔고 `tot_evlu_amt` as execd last published it
/// (`broker_cash.total_eval`, the balance answer's TR and instant beside it).
///
/// Not 예수금 + 보유 평가: 예수금 (`dnca_tot_amt`) keeps a buy's cash until it
/// settles (D+2), so that sum counted a buy twice until then (KR-PAPER-1
/// 068270 bought 2026-10-21: +7.50 % shown, about −0.01 % true). The broker's
/// total nets it — fixture `inquire_balance_with_holding.json`: `dnca_tot_amt`
/// 100,403,738 still holds the day's 72,600 buy, `tot_evlu_amt` 100,403,728 =
/// `prvs_rcdl_excc_amt` (D+2) 100,331,128 + `scts_evlu_amt` 72,600. The
/// deposit and the runner's holdings value stay beside it as inputs, used by
/// nothing. No total, no return (`NOT_READY` with why) — never the old sum.
fn contest_return(
    rules: &ContestRules,
    cash: &Value,
    cash_reason: Option<&str>,
    valuation: &Value,
) -> Value {
    let deposit = cash.get("deposit").and_then(Value::as_str);
    let held = valuation.get("market_value").and_then(Value::as_str);
    let deposit_why = deposit.is_none().then(|| match cash_reason {
        Some(reason) => format!("예수금 없음 — {reason}"),
        None => {
            "예수금 없음 — 브로커 잔고 응답에 예수금(dnca_tot_amt)이 없거나 읽지 못함".to_string()
        }
    });
    let held_why = held.is_none().then(|| {
        format!(
            "보유 평가 없음 — {}",
            valuation
                .get("blank_reason")
                .and_then(Value::as_str)
                .unwrap_or("REASON_NOT_RECORDED: 계좌 평가 블록에 blank_reason 없음")
        )
    });
    let total = cash.get("total_eval").and_then(Value::as_str);
    let total_why = total.is_none().then(|| match cash_reason {
        Some(reason) => format!("브로커 총평가금액 없음 — {reason}"),
        None => format!(
            "브로커 총평가금액 없음 — {}",
            cash.get("total_eval_blank_reason")
                .and_then(|why| why.get("text"))
                .and_then(Value::as_str)
                .unwrap_or("REASON_NOT_RECORDED: 현금 블록에 total_eval 사유 없음")
        ),
    });
    let mut missing: Vec<String> = total_why.iter().cloned().collect();
    let inputs = json!({
        "total_eval": {
            "value": total,
            "as_of": cash.get("total_eval_as_of").cloned().unwrap_or(Value::Null),
            "source": "EXECD_BROKER_BALANCE",
            "source_tr": cash.get("total_eval_source_tr").cloned().unwrap_or(Value::Null),
            "source_note": cash.get("total_eval_basis").and_then(Value::as_str).map_or_else(
                || "집행기가 러너에 마지막으로 게시한 브로커 잔고 응답의 총평가금액(KIS 잔고 tot_evlu_amt — 결제 전 매수 대금을 뺀 예수금 + 유가 평가)".to_string(),
                |basis| format!("집행기가 러너에 마지막으로 게시한 브로커 잔고 응답 — {basis}"),
            ),
            "blank_reason": total_why,
        },
        "deposit": {
            "value": deposit, "as_of": cash.get("as_of").cloned().unwrap_or(Value::Null),
            "source": "EXECD_BROKER_CASH", "source_tr": cash.get("source_tr").cloned().unwrap_or(Value::Null),
            "quality": cash.get("quality").cloned().unwrap_or(Value::Null),
            "source_note": "참고 — 집행기가 러너에 마지막으로 게시한 브로커 현금의 예수금(KIS 잔고 dnca_tot_amt, 결제 전 매수 대금 포함), 수익률 계산에 쓰지 않음",
            "blank_reason": deposit_why,
        },
        "holdings_value": {
            "value": held, "published_at": valuation.get("holdings_as_of").cloned().unwrap_or(Value::Null),
            "published_at_blank_reason": valuation.get("holdings_as_of_blank_reason").cloned().unwrap_or(Value::Null),
            "source": "BROKER_HOLDINGS_AT_MARK",
            "status": valuation.get("status").cloned().unwrap_or(Value::Null),
            "holdings_marked_stale": valuation.get("holdings_marked_stale").cloned().unwrap_or(Value::Null),
            "source_note": "참고 — 이 계좌의 보유 평가(증권사 잔고 응답의 보유 수량 × 기준가: 수집기 실시간 시세 · 지도 시세 스윕 · 직전 완료 일봉 종가, 그보다 새 잔고 응답이면 그 응답의 현재가), 수익률 계산에 쓰지 않음",
            "blank_reason": held_why,
        },
    });
    let base = Exact::of(i128::from(rules.base_capital), 0);
    let total = total.and_then(Exact::parse);
    let (value, bp) = match total {
        Some(total) if missing.is_empty() => {
            let bp = total.sub(base).and_then(|gain| gain.ratio_bp(base));
            (Some(total), bp)
        }
        _ => (None, None),
    };
    if value.is_none() && missing.is_empty() {
        missing.push("총평가금액 수익률 계산이 정수 범위를 넘음".to_string());
    }
    let mut stale = Vec::new();
    if value.is_some() && cash.get("usable_now").and_then(Value::as_bool) != Some(true) {
        stale.push(format!(
            "브로커 총평가 기준 낡음 — {}",
            cash.get("blank_reason")
                .and_then(Value::as_str)
                .unwrap_or("REASON_NOT_RECORDED: 현금 블록에 blank_reason 없음")
        ));
    }
    let status = if value.is_none() {
        "NOT_READY"
    } else if stale.is_empty() {
        "LIVE"
    } else {
        "STALE"
    };
    json!({
        "status": status,
        "return_pct": bp.map(|bp| decimal128(bp, 2)),
        "return_bp": bp.and_then(|bp| i64::try_from(bp).ok()),
        "total_eval": value.map(Exact::text),
        "base": rules.base_capital.to_string(),
        // 2026-10-28: the contest's rule base, said as such — the account's own P&L is against its
        // recorded opening (`pnl.since_opening`, `account_pnl`), a different yardstick.
        "base_label": if rules.base_capital % 100_000_000 == 0 {
            format!("규정 기준 {}억", rules.base_capital / 100_000_000)
        } else {
            format!("규정 기준 {}원", rules.base_capital)
        },
        "inputs": inputs,
        "formula": "{(총평가금액 − 1억)/1억}×100, 총평가금액 = 브로커 잔고의 총평가금액(KIS tot_evlu_amt) — 소수 둘째 자리 아래 버림",
        "blank_reason": join(&if value.is_none() { missing } else { stale }),
    })
}

// ── ui.runtime_paper.v1 ─────────────────────────────────────────────────────

fn paper_gaps() -> Vec<Value> {
    vec![gap(
        "broker_holdings",
        "브로커 잔고의 종목별 보유는 집행기 상태 기록에 없음 — 보유는 러너 장부(모의 체결 반영)",
    )]
}

/// `ui.runtime_paper.v1` of the account `account=` names, read on request.
pub fn paper_for(
    config: &super::RuntimeConfig,
    names: &NameIndex,
    market: Option<&str>,
    account: Option<&str>,
    now_us: i64,
) -> Answer {
    let (read, market, account_id) = named_read(config, market, account, now_us)?;
    let now_ns = read.now_ns();
    let (index, account) = read
        .select_account(market, Some(&account_id))
        .map_err(super::Refused::NotFound)?;
    let account = account.clone();
    let venue_kind = read.venue(index, &account);
    let deployment = &read.deployments[index];
    let decl = read.instruments.paper_decl(&account_id);
    let venue = venue_read(&deployment.state_dir, &account_id, decl, now_ns);
    let mut files = read.files();
    files.push(venue.file.clone());
    let (cash, cash_reason) = broker_cash_json(&venue, &account.currency, now_ns);
    let (exec_db, exec) = read::open_checked(
        &deployment.state_dir,
        read::EXECUTION_DB,
        EXECUTION_SCHEMA_VERSION,
    );
    let exec_reason = || {
        exec_db
            .reason
            .clone()
            .unwrap_or_else(|| format!("{}을 읽지 못함", read::db_text(read::EXECUTION_DB)))
    };
    let manual: Vec<Value> = venue
        .entry
        .as_ref()
        .and_then(|e| e.get("manual_intervention"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut data = Map::new();
    data.insert("market".into(), json!(market));
    data.insert("account_id".into(), json!(account_id));
    data.insert("currency".into(), json!(account.currency));
    data.insert("venue_kind".into(), json!(venue_kind.kind));
    data.insert("venue_kind_reason".into(), json!(venue_kind.reason));
    data.insert("venue".into(), venue.json.clone());
    data.insert("broker_cash".into(), cash.clone());
    data.insert("broker_cash_blank_reason".into(), json!(cash_reason));
    match &exec {
        Some(conn) => {
            let tx = conn.unchecked_transaction().map_err(sql_refused)?;
            let unknown = unknown_orders(&tx, &account_id, &manual, &read.instruments, names)
                .map_err(sql_refused)?;
            let mut map = Map::new();
            super::capped(&mut map, "unknown_orders", unknown, LIST_CAP);
            data.extend(map);
            data.insert("unknown_orders_blank_reason".into(), Value::Null);
            let mut rows =
                divergence(&tx, &account_id, &read.instruments, names).map_err(sql_refused)?;
            let truncated = rows.len() > LIST_CAP;
            rows.truncate(LIST_CAP);
            data.insert("reconcile_divergence".into(), Value::Array(rows));
            data.insert("reconcile_divergence_truncated".into(), json!(truncated));
            data.insert("reconcile_divergence_blank_reason".into(), Value::Null);
            tx.finish().map_err(sql_refused)?;
        }
        None => {
            data.insert("unknown_orders".into(), Value::Null);
            data.insert("unknown_orders_blank_reason".into(), json!(exec_reason()));
            data.insert("reconcile_divergence".into(), Value::Null);
            data.insert("reconcile_divergence_truncated".into(), json!(false));
            data.insert(
                "reconcile_divergence_blank_reason".into(),
                json!(exec_reason()),
            );
        }
    }
    let contest_id = decl.and_then(|d| d.contest.as_deref());
    let rules = contest_id.and_then(contest_rules);
    let (contest, contest_reason) = match (venue_kind.kind, contest_id, rules) {
        ("KIS_PAPER", _, Some(rules)) if rules.market == market => {
            match exec
                .as_ref()
                .zip(local_span(rules.market, rules.first_day, rules.last_day))
            {
                None => (Value::Null, Some(exec_reason())),
                Some((conn, (from, until))) => {
                    let fills =
                        window_fills(conn, &account_id, from, until).map_err(sql_refused)?;
                    let universe = match decl.and_then(|d| d.contest_lake_root.as_deref()) {
                        Some(root) => contest_universe(root),
                        None => Err("배포 설정에 대회 종목 목록 위치 없음".to_string()),
                    };
                    let contains;
                    let list = match &universe {
                        Ok(universe) => {
                            contains = |code: &str| universe.contains(code);
                            ContestList::Ready {
                                contains: &contains,
                                contest_id: universe.contest_id().to_string(),
                                base_date: universe.base_date().to_string(),
                                generation: universe.generation(),
                                size: universe.len(),
                            }
                        }
                        Err(reason) => ContestList::NotReady(reason.clone()),
                    };
                    let symbol_of =
                        |instrument: &str| read.instruments.symbol(instrument).map(str::to_string);
                    let mut contest = contest_progress(rules, &fills, &symbol_of, list);
                    let book =
                        super::display::Book::new(config, &read.instruments, None, read.now_ns());
                    let shown = book.display();
                    contest["return"] = contest_return(
                        rules,
                        &cash,
                        cash_reason.as_deref(),
                        &shown.account(&account_id),
                    );
                    (contest, None)
                }
            }
        }
        ("KIS_PAPER", Some(id), Some(_)) => (
            Value::Null,
            Some(format!("대회 {id} 는 {market} 계좌의 대회가 아님")),
        ),
        ("KIS_PAPER", Some(id), None) => (
            Value::Null,
            Some(format!("이 빌드가 규정을 모르는 대회 {id}")),
        ),
        ("KIS_PAPER", None, _) => (
            Value::Null,
            Some(
                "배포 설정에 이 계좌의 모의 계좌 선언(대회)이 없음 — 대회를 정할 선언이 없음"
                    .to_string(),
            ),
        ),
        (kind, _, _) => (
            Value::Null,
            Some(format!("모의투자 계좌가 아님(실행 장소 {kind})")),
        ),
    };
    data.insert("contest".into(), contest);
    data.insert("contest_blank_reason".into(), json!(contest_reason));
    data.insert("gaps".into(), Value::Array(paper_gaps()));
    Ok((Value::Object(data), files))
}

// ── ui.runtime_paper_accounts.v1 ────────────────────────────────────────────

/// Whether the runtime process now beating wrote `paper_account_status.json`
/// (`producer` = `stock-runtime:<pid>` against `runtime_heartbeat.pid`): the
/// runner writes the file at its first step after a boot and whenever a
/// status changes, never on a clock, so its age says nothing.
fn runner_provenance(
    producer: Option<&str>,
    heartbeat: Option<&read::Heartbeat>,
) -> (Freshness, String) {
    let pid = producer
        .and_then(|p| p.strip_prefix("stock-runtime:"))
        .and_then(|p| p.parse::<i64>().ok());
    match (pid, heartbeat) {
        (None, _) => (
            Freshness::NotJudged,
            format!(
                "기록자 {} 가 stock-runtime:<pid> 형식이 아님 — 어느 러너 프로세스가 썼는지 대조할 수 없음",
                producer.unwrap_or("없음")
            ),
        ),
        (Some(_), None) => (
            Freshness::NotJudged,
            "러너 heartbeat 없음 — 어느 러너 프로세스가 썼는지 대조할 수 없어 기록 시각만 표기"
                .to_string(),
        ),
        (Some(pid), Some(beat)) if pid == beat.pid => (
            Freshness::Fresh,
            format!(
                "러너 heartbeat 의 프로세스(pid {pid})가 쓴 기록 — 러너는 기동 직후와 상태가 바뀔 때만 다시 씀"
            ),
        ),
        (Some(pid), Some(beat)) => (
            Freshness::Stale,
            format!(
                "러너 heartbeat 의 프로세스(pid {})가 아직 다시 쓰지 않은 pid {pid} 의 기록 — 이전 러너 기동의 상태일 수 있음",
                beat.pid
            ),
        ),
    }
}

/// One deployment's `paper_account_status.json`, as the model states it.
struct RunnerFile {
    /// Its `files[]` entry, and each of its accounts' `file`.
    json: Value,
    /// Its accounts' entries (each with a non-blank `account_id`).
    entries: Vec<Value>,
    /// `LOADED` · `MISSING` · `UNREADABLE`.
    status: &'static str,
    /// Why it is not loaded, or what it left out.
    reason: Option<String>,
    produced_at_ns: Option<i64>,
    freshness: Freshness,
    source: SourceFile,
}

fn runner_file(deployment: &super::Deployment, now_ns: i64) -> RunnerFile {
    let path = deployment.state_dir.join(PAPER_ACCOUNT_STATUS_FILE);
    let file_entry = |status: SourceStatus, reason: Option<String>| SourceFile {
        name: "paper_account_status",
        path: path.display().to_string(),
        mtime: None,
        status,
        blank_reason: reason,
    };
    let unloaded = |status: &'static str, source: SourceStatus, reason: String| RunnerFile {
        json: json!({
            "path": path.display().to_string(), "status": status,
            "produced_at": null, "producer": null, "age_sec": null,
            "freshness": Freshness::NotJudged.code(), "stale_after_sec": null,
            "freshness_reason": null, "accounts": null, "blank_reason": reason,
        }),
        entries: Vec::new(),
        status,
        reason: Some(reason.clone()),
        produced_at_ns: None,
        freshness: Freshness::NotJudged,
        source: file_entry(source, Some(reason)),
    };
    match read_status_file(&path, PAPER_ACCOUNT_STATUS_SCHEMA, "accounts") {
        StatusFile::Missing => unloaded(
            "MISSING",
            SourceStatus::Missing,
            "러너 모의 계좌 상태 기록 없음 — 모의 계좌를 선언한 배포의 러너가 기동하면 씀"
                .to_string(),
        ),
        StatusFile::Unreadable(reason) => unloaded(
            "UNREADABLE",
            SourceStatus::Unreadable,
            format!("러너 모의 계좌 상태 기록 {reason}"),
        ),
        StatusFile::Loaded {
            produced_at_ns,
            producer,
            items,
        } => {
            let total = items.len();
            let entries: Vec<Value> = items
                .into_iter()
                .filter(|entry| {
                    entry
                        .get("account_id")
                        .and_then(Value::as_str)
                        .is_some_and(|id| !id.is_empty())
                })
                .collect();
            let dropped = total - entries.len();
            let heartbeat = deployment
                .facts
                .as_ref()
                .and_then(|facts| facts.heartbeat.as_ref());
            let (freshness, why) = runner_provenance(producer.as_deref(), heartbeat);
            let reason = (dropped > 0).then(|| format!("account_id 없는 항목 {dropped}건 제외"));
            let stale = (freshness == Freshness::Stale).then(|| why.clone());
            let mut json = json!({
                "path": path.display().to_string(), "status": "LOADED",
                "produced_at": at_value(produced_at_ns), "producer": producer,
                "age_sec": produced_at_ns.map(|at| now_ns.saturating_sub(at) / 1_000_000_000),
                "freshness": freshness.code(), "stale_after_sec": null,
                "freshness_reason": why, "accounts": entries.len(), "blank_reason": reason,
            });
            reason_nulls(&mut json, |key| match key {
                "stale_after_sec" => not_applicable(
                    "러너는 기동 직후와 상태가 바뀔 때만 이 파일을 씀 — 시계 주기가 없어 낡음 기준 없음(기록자 pid 대조로 판정)",
                ),
                "producer" => unjudgeable(
                    "러너 모의 계좌 상태 기록에 기록자 없음",
                    "paper_account_status.json producer",
                    "기록자 없음",
                ),
                _ => unjudgeable(
                    "러너 모의 계좌 상태 기록에 기록 시각 없음",
                    "paper_account_status.json produced_at_ns",
                    "시각 없음",
                ),
            });
            RunnerFile {
                json,
                entries,
                status: "LOADED",
                reason,
                produced_at_ns,
                freshness,
                source: file_entry(
                    if stale.is_some() {
                        SourceStatus::Stale
                    } else {
                        SourceStatus::Ok
                    },
                    stale,
                ),
            }
        }
    }
}

/// The ledger's opening record (`shadow_config::PaperOpeningRecord`) as the
/// desk reads it: the deposit as a decimal, each instant as a time.
fn opening_json(opening: Option<&Value>) -> Value {
    let Some(record) = opening.filter(|value| value.is_object()) else {
        return Value::Null;
    };
    let at = |key: &str| at_value(record.get(key).and_then(Value::as_i64));
    let field = |key: &str| record.get(key).cloned().unwrap_or(Value::Null);
    json!({
        "opening_cash": record.get("opening_cash").and_then(money_of).map(Exact::text),
        "venue": field("venue"),
        "deposit_source_tr": field("deposit_source_tr"),
        "deposit_as_of": at("deposit_as_of_ns"),
        "held_instruments": field("held_instruments"),
        "cash_source_tr": field("cash_source_tr"),
        "cash_as_of": at("cash_as_of_ns"),
        "observed_at": at("observed_at_ns"),
        "opened_at": at("opened_at_ns"),
        "config_sha256": field("config_sha256"),
    })
}

/// An account the runner's file states, as written, beside what the
/// deployment declares of it.
fn reported_row(entry: &Value, file: &RunnerFile, decl: Option<&PaperDecl>) -> Value {
    let field = |key: &str| entry.get(key).cloned().unwrap_or(Value::Null);
    let mut row = json!({
        "account_id": field("account_id"),
        "market": field("market"),
        "declared": decl.is_some(),
        "contest": decl.and_then(|d| d.contest.clone()),
        "status": "REPORTED",
        "execution_mode": field("execution_mode"),
        "state": field("state"),
        "reason_code": field("reason_code"),
        "detail": field("detail"),
        "opening": opening_json(entry.get("opening")),
        "tradable_instruments": field("tradable_instruments"),
        "tradable_not_ready": field("tradable_not_ready"),
        "file": file.json.clone(),
        "blank_reason": (file.freshness == Freshness::Stale).then(|| file.json["freshness_reason"].clone()),
    });
    reason_reported(&mut row, entry, decl);
    row
}

/// Why each blank cell of a [`reported_row`] is blank: what the runner's status
/// (`shadow_config::PaperAccountStatus`) leaves out for an open (`OPEN`) or excluded
/// (`EXCLUDED`) account, and what the deployment does not declare.
fn reason_reported(row: &mut Value, entry: &Value, decl: Option<&PaperDecl>) {
    let open = entry.get("state").and_then(Value::as_str) == Some("OPEN");
    let code = entry
        .get("reason_code")
        .and_then(Value::as_str)
        .unwrap_or("사유 코드 없음")
        .to_string();
    let not_ready_why = entry
        .get("tradable_not_ready")
        .and_then(Value::as_str)
        .map(str::to_string);
    let tradable_read = entry
        .get("tradable_instruments")
        .is_some_and(Value::is_number);
    if let Some(opening) = row.get_mut("opening").filter(|o| o.is_object()) {
        reason_nulls(opening, |key| {
            unjudgeable(
                format!(
                    "원장 개설 기록의 {key} 를 읽지 못함 — 개설 기록 형식(paper_account_opening.v1)은 이 칸을 요구함"
                ),
                "paper_account_status.json accounts[].opening",
                "칸 없음·형식 오류",
            )
        });
    }
    let from_file = |key: &str| match entry.get(key) {
        None => unjudgeable(
            format!("러너 모의 계좌 상태 기록 항목에 {key} 칸 없음 — 이 칸을 싣기 전 러너 판본"),
            "paper_account_status.json accounts[]",
            "키 없음",
        ),
        Some(_) => unjudgeable(
            format!(
                "러너가 {} 계좌의 {key} 를 비워 씀(null)",
                if open {
                    "개설(OPEN)"
                } else {
                    "제외(EXCLUDED)"
                }
            ),
            "paper_account_status.json accounts[]",
            "값 없음",
        ),
    };
    reason_nulls(row, |key| match key {
        "contest" if decl.is_none() => not_applicable(
            "배포 설정에 이 계좌의 모의 계좌 선언 없음 — 대회 지정 없음(러너 상태 기록에만 있는 계좌)",
        ),
        "contest" => not_applicable("배포 설정이 이 계좌를 대회에 지정하지 않음"),
        "reason_code" if open => not_applicable("계좌 개설(OPEN) — 제외 사유 코드 없음"),
        "detail" if open => {
            not_applicable("계좌 개설(OPEN)·원장 개설 기록 있음 — 덧붙일 설명 없음")
        }
        "opening" if open => unjudgeable(
            "계좌 개설(OPEN)인데 러너가 원장 개설 기록을 싣지 않음",
            "paper_account_status.json accounts[].opening",
            "기록 없음",
        ),
        "opening" => not_applicable(format!(
            "계좌 제외({code}) — 러너에 이 계좌의 원장 개설 기록 없음(제외 설명 = detail)"
        )),
        "tradable_instruments" => match &not_ready_why {
            Some(why) => not_ready(
                format!("대회 종목 목록을 읽지 못함 — {why}"),
                None,
                None,
                "",
            ),
            None => from_file(key),
        },
        "tradable_not_ready" if tradable_read => {
            not_applicable("대회 종목 목록을 읽음 — 준비 안 됨 사유 없음")
        }
        _ => from_file(key),
    });
}

/// A declared account no runner file states, and why.
fn unreported_row(decl: &PaperDecl, status: &str, reason: String) -> Value {
    json!({
        "account_id": decl.account_id,
        "market": decl.market,
        "declared": true,
        "contest": decl.contest,
        "status": status,
        "execution_mode": null, "state": null, "reason_code": null, "detail": null,
        "opening": null, "tradable_instruments": null, "tradable_not_ready": null,
        "file": null,
        "blank_reason": reason,
    })
}

/// `ui.runtime_paper_accounts.v1`: every paper account a runner's
/// `paper_account_status.json` states or the deployment declares, read on
/// request (module doc).
pub fn paper_accounts_for(config: &super::RuntimeConfig, now_us: i64) -> Answer {
    let read = RuntimeRead::poll(config, now_us);
    let now_ns = read.now_ns();
    let runner: Vec<RunnerFile> = read
        .deployments
        .iter()
        .map(|deployment| runner_file(deployment, now_ns))
        .collect();
    let mut accounts = Vec::new();
    let mut reported: BTreeSet<String> = BTreeSet::new();
    for file in &runner {
        for entry in &file.entries {
            let id = entry["account_id"].as_str().unwrap_or_default();
            reported.insert(id.to_string());
            accounts.push(reported_row(entry, file, read.instruments.paper_decl(id)));
        }
    }
    let unreadable: Vec<&str> = runner
        .iter()
        .filter(|file| file.status == "UNREADABLE")
        .filter_map(|file| file.reason.as_deref())
        .collect();
    let loaded = runner.iter().any(|file| file.status == "LOADED");
    let listed = reported.iter().cloned().collect::<Vec<_>>().join(", ");
    let mut declared: BTreeSet<&str> = BTreeSet::new();
    for decl in &read.instruments.paper {
        if reported.contains(&decl.account_id) || !declared.insert(decl.account_id.as_str()) {
            continue;
        }
        let (status, reason) = if !unreadable.is_empty() {
            (
                "UNREADABLE",
                format!(
                    "배포 설정이 이 계좌를 모의 계좌로 선언함 — {}",
                    unreadable.join("; ")
                ),
            )
        } else if !loaded {
            (
                "NOT_REPORTED",
                "배포 설정이 이 계좌를 모의 계좌로 선언했으나 러너 상태 기록 없음 — 러너 미기동 또는 상태 기록을 쓰기 전 판본".to_string(),
            )
        } else {
            (
                "NOT_REPORTED",
                format!(
                    "배포 설정이 이 계좌를 모의 계좌로 선언했으나 러너 상태 기록에 없음(기록된 계좌: {}) — 이 선언 전에 기동한 러너의 기록일 수 있음",
                    if listed.is_empty() {
                        "없음"
                    } else {
                        listed.as_str()
                    }
                ),
            )
        };
        accounts.push(unreported_row(decl, status, reason));
    }
    let (status, blank_reason) = if !accounts.is_empty() {
        ("DECLARED", None)
    } else if !read.config.configured() {
        (
            "NOT_CONFIGURED",
            Some(
                "러너 상태 폴더가 지정되지 않음 — stock-surface serve --runtime-state".to_string(),
            ),
        )
    } else if !unreadable.is_empty() {
        (
            "UNREADABLE",
            Some(format!(
                "배포 설정에 모의 계좌 선언은 없으나 러너 상태 기록을 읽지 못해 모의 계좌가 없다고 할 수 없음 — {}",
                unreadable.join("; ")
            )),
        )
    } else {
        let restated: Vec<String> = runner
            .iter()
            .filter(|file| file.status == "LOADED")
            .map(|file| {
                file.produced_at_ns
                    .map_or_else(|| "상태 기록에 기록 시각 없음".to_string(), at_text)
            })
            .collect();
        (
            "NOT_DECLARED",
            Some(if restated.is_empty() {
                "모의 계좌 미선언 — 배포 설정에 모의 계좌 선언이 없고 러너 상태 기록도 없음"
                    .to_string()
            } else {
                format!(
                    "모의 계좌 미선언 — 배포 설정에 모의 계좌 선언이 없고, 러너가 모의 계좌 없음으로 기록({})",
                    restated.join(", ")
                )
            }),
        )
    };
    let mut files = read.files();
    files.extend(runner.iter().map(|file| file.source.clone()));
    let data = json!({
        "status": status,
        "blank_reason": blank_reason,
        "accounts": accounts,
        "files": runner.iter().map(|file| file.json.clone()).collect::<Vec<_>>(),
        "gaps": [gap(
            "account_as_of",
            "러너 상태 기록은 계좌별 시각을 싣지 않음 — 그 계좌 상태의 시각은 기록 시각",
        )],
    });
    Ok((data, files))
}

#[cfg(test)]
mod tests {
    use super::super::at_ns;
    use super::*;

    const KST_DAY: i64 = 24 * 3_600 * 1_000_000_000;

    fn kst(day: &str, hour: i64) -> i64 {
        local_span("KR", day, day).unwrap().0 + hour * 3_600 * 1_000_000_000
    }

    fn fill(
        id: &str,
        order: &str,
        instrument: &str,
        side: &str,
        qty: i64,
        price: i64,
        at: i64,
    ) -> ContestFill {
        ContestFill {
            fill_id: id.into(),
            order_id: order.into(),
            instrument_id: instrument.into(),
            side: side.into(),
            qty: (qty, 0),
            price: (price, 0),
            occurred_at_ns: at,
        }
    }

    fn symbol_of(instrument: &str) -> Option<String> {
        instrument.strip_prefix("KR:").map(str::to_string)
    }

    #[test]
    fn the_window_is_the_contest_dates_in_kst() {
        let (from, until) = local_span("KR", "2026-10-12", "2026-11-20").unwrap();
        assert_eq!(at_ns(from).unwrap(), "2026-10-11T15:00:00.000000Z");
        assert_eq!(at_ns(until).unwrap(), "2026-11-20T15:00:00.000000Z");
        assert_eq!((until - from) % KST_DAY, 0);
    }

    #[test]
    fn a_split_order_counts_once_and_fills_outside_the_window_or_list_do_not_count() {
        let list: BTreeSet<&str> = ["005930", "000660", "035420"].into_iter().collect();
        let contains = |code: &str| list.contains(code);
        let fills = vec![
            // One order filled in three pieces over two days: one API fill.
            fill(
                "f1",
                "o1",
                "KR:005930",
                "BUY",
                10,
                70_000,
                kst("2026-10-12", 0),
            ),
            fill(
                "f2",
                "o1",
                "KR:005930",
                "BUY",
                5,
                70_100,
                kst("2026-10-12", 10),
            ),
            fill(
                "f3",
                "o1",
                "KR:005930",
                "BUY",
                5,
                70_200,
                kst("2026-10-13", 9),
            ),
            // A sell of another listed code.
            fill(
                "f4",
                "o2",
                "KR:000660",
                "SELL",
                2,
                200_000,
                kst("2026-10-14", 10),
            ),
            // Off the list: amount, day and order count, the symbol does not.
            fill(
                "f5",
                "o3",
                "KR:123456",
                "BUY",
                1,
                10_000,
                kst("2026-10-15", 10),
            ),
            // No code known for it: counted nowhere on the list, listed apart.
            fill("f6", "o4", "KR-ODD", "BUY", 1, 1_000, kst("2026-10-15", 11)),
            // Before the first day and on the day after the last: excluded.
            fill(
                "f7",
                "o5",
                "KR:035420",
                "BUY",
                1,
                1_000_000,
                kst("2026-10-12", 0) - 1,
            ),
            fill(
                "f8",
                "o6",
                "KR:035420",
                "BUY",
                1,
                1_000_000,
                kst("2026-11-21", 0),
            ),
            // The last instant of the last day counts.
            fill(
                "f9",
                "o7",
                "KR:035420",
                "SELL",
                1,
                300_000,
                kst("2026-11-21", 0) - 1,
            ),
        ];
        let got = contest_progress(
            &HANTOO_MTB_2026_RULES,
            &fills,
            &symbol_of,
            ContestList::Ready {
                contains: &contains,
                contest_id: "hantoo_mtb_2026".into(),
                base_date: "2026-09-21".into(),
                generation: 3,
                size: 3,
            },
        );
        assert_eq!(got["fills_in_window"], 7);
        assert_eq!(got["fills_outside_window"], 2);
        assert_eq!(got["api_orders"]["value"], 5, "o1 o2 o3 o4 o7");
        assert_eq!(got["api_orders"]["met"], true);
        assert_eq!(got["trading_days"]["value"], 5);
        assert_eq!(
            got["trading_days"]["dates"],
            json!([
                "2026-10-12",
                "2026-10-13",
                "2026-10-14",
                "2026-10-15",
                "2026-11-20"
            ])
        );
        // 700000 + 350500 + 351000 + 10000 + 1000 = 1412500 bought; 400000 + 300000 sold.
        assert_eq!(got["trade_amount"]["buy"], "1412500");
        assert_eq!(got["trade_amount"]["sell"], "700000");
        assert_eq!(got["trade_amount"]["total"], "2112500");
        assert_eq!(got["trade_amount"]["met"], false);
        assert_eq!(
            got["trade_amount"]["progress_bp"], 42,
            "2112500 / 5억 = 0.4225%"
        );
        assert_eq!(got["symbols"]["value"], 3);
        assert_eq!(
            got["symbols"]["traded_codes"],
            json!(["000660", "005930", "035420"])
        );
        assert_eq!(got["symbols"]["outside_list"], json!(["123456"]));
        assert_eq!(got["symbols"]["unresolved"], json!(["KR-ODD"]));
        assert_eq!(got["symbols"]["status"], "PARTIAL");
        assert_eq!(got["symbols"]["met"], false);
        assert_eq!(got["symbols"]["progress_bp"], 6_000);
    }

    #[test]
    fn without_the_list_the_symbol_count_is_not_ready_and_never_zero() {
        let fills = vec![fill(
            "f1",
            "o1",
            "KR:005930",
            "BUY",
            1,
            1_000,
            kst("2026-10-20", 10),
        )];
        let got = contest_progress(
            &HANTOO_MTB_2026_RULES,
            &fills,
            &symbol_of,
            ContestList::NotReady("relations 파티션 없음".into()),
        );
        assert_eq!(got["symbols"]["status"], "NOT_READY");
        assert_eq!(got["symbols"]["value"], Value::Null);
        assert_eq!(got["symbols"]["met"], Value::Null);
        assert!(
            got["symbols"]["blank_reason"]
                .as_str()
                .unwrap()
                .contains("relations 파티션 없음")
        );
        assert_eq!(got["api_orders"]["value"], 1);
        let none = contest_progress(
            &HANTOO_MTB_2026_RULES,
            &[],
            &symbol_of,
            ContestList::NotReady("x".into()),
        );
        assert_eq!(
            none["trade_amount"]["total"], "0",
            "no fills is a counted zero, not a gap"
        );
        assert_eq!(none["trading_days"]["value"], 0);
    }

    /// Each account's broker cash states its own balance's total: the KR account's
    /// `tot_evlu_amt` (`VTTC8434R`); the US account (another app key, `VTTS3012R`) states none
    /// in dollars, so its total is its own dollar pieces added — a missing piece leaves it empty
    /// with the piece named, never a figure of the other account's.
    #[test]
    fn each_accounts_cash_states_its_own_balances_total() {
        let entry = |market: &str, tr: &str, total: Option<i64>| {
            let mut balance = json!({"source_tr": tr, "as_of_ns": 1_000, "held_instruments": 1});
            if let Some(total) = total {
                balance["total_eval"] = json!({"raw": total, "scale": 0});
            }
            json!({"state": "ENABLED", "broker_cash": {
                "account_id": format!("{market}-PAPER-1"), "market": market, "venue": "KIS_PAPER",
                "orderable_cash": {"raw": 1, "scale": 0}, "deposit": {"raw": 2, "scale": 0},
                "as_of_ns": 1_000, "observed_at_ns": 1_000, "valid_until_ns": 9_000,
                "source_tr": "X", "quality": "HEALTHY", "balance": balance}})
        };
        let kr = entry("KR", "VTTC8434R", Some(99_990_000));
        let (cash, why) = broker_cash_of(Some(&kr), "-", false, "모의 계좌가", "f", "KRW", 2_000);
        assert_eq!(why, None);
        assert_eq!(cash["total_eval"], "99990000");
        assert_eq!(cash["total_eval_source_tr"], "VTTC8434R");
        assert_eq!(cash["total_eval_blank_reason"], Value::Null);
        assert_eq!(cash["total_eval_basis"], Value::Null);
        assert!(
            crate::surface_http::blank::reasonless_nulls(&cash).is_empty(),
            "{cash}"
        );
        let us = entry("US", "VTTS3012R", None);
        let (cash, _) = broker_cash_of(Some(&us), "-", false, "모의 계좌가", "f", "USD", 2_000);
        assert_eq!(cash["total_eval"], Value::Null);
        let why = cash["total_eval_blank_reason"]["text"].as_str().unwrap();
        assert!(why.contains("보유 행이 0개뿐(응답이 센 종목 1개)"), "{why}");
        assert!(why.contains("걸린 매수가 묶은 현금 없음"), "{why}");
        assert!(!why.contains("99990000"), "{why}");
        assert!(
            crate::surface_http::blank::reasonless_nulls(&cash).is_empty(),
            "{cash}"
        );
    }

    fn us_entry(rows: Value, held: u64, unfilled: Option<i64>) -> Value {
        us_entry_unsettled(rows, held, unfilled, Some(0))
    }

    fn us_entry_unsettled(
        rows: Value,
        held: u64,
        unfilled: Option<i64>,
        unsettled: Option<i64>,
    ) -> Value {
        let mut balance = json!({"source_tr": "VTTS3012R", "as_of_ns": 1_000,
            "held_instruments": held, "holdings": rows});
        if let Some(raw) = unfilled {
            balance["unfilled_buy_amount"] = json!({"raw": raw, "scale": 4});
        }
        if let Some(raw) = unsettled {
            balance["unsettled_cash"] = json!({"raw": raw, "scale": 4});
        }
        json!({"state": "ENABLED", "broker_cash": {
            "account_id": "US-PAPER-1", "market": "US", "venue": "KIS_PAPER",
            "orderable_cash": {"raw": 443_433_300_i64, "scale": 4}, "deposit": {"raw": 0, "scale": 4},
            "as_of_ns": 1_000, "observed_at_ns": 1_000, "valid_until_ns": 9_000,
            "source_tr": "VTTS3007R", "quality": "HEALTHY", "balance": balance}})
    }

    /// 2026-10-29 03:02 (정민님 폰 "두 시장 합산"): the US NAV was '—' while the account card
    /// showed $102,318.71 — the card added the dollar pieces, the shared cash cell did not. The
    /// cell now adds them, so every reader states the same total: Σ 평가금액 of the rows +
    /// 주문가능현금 + 미체결 매수 금액, its basis named and the answer's TR and time kept.
    #[test]
    fn the_us_total_is_holdings_value_plus_orderable_cash_plus_working_buys() {
        let rows = json!([
            {"symbol": "EXEL", "eval_amount": "2442.18500000"},
            {"symbol": "ANF", "eval_amount": "46990.35500000"},
        ]);
        let us = us_entry(rows, 2, Some(48_818_600));
        let (cash, why) = broker_cash_of(Some(&us), "-", false, "모의 계좌가", "f", "USD", 2_000);
        assert_eq!(why, None);
        // 2442.185 + 46990.355 + 44343.33 + 4881.86, at 주문가능현금's scale (the session row's sum)
        assert_eq!(cash["total_eval"], "98657.7300");
        assert_eq!(cash["total_eval_basis"], US_TOTAL_EVAL_BASIS);
        assert_eq!(cash["total_eval_source_tr"], "VTTS3012R");
        assert_eq!(cash["total_eval_blank_reason"], Value::Null);
        assert!(cash["total_eval_as_of"].is_string(), "{cash}");
        assert!(
            crate::surface_http::blank::reasonless_nulls(&cash).is_empty(),
            "{cash}"
        );
        // O-26 #3: the working buys' hold is execd's flow estimate, not a broker figure — the
        // total says so at any hour (this read is mid-session: no close window applies here).
        assert_eq!(cash["total_eval_provisional"], true, "{cash}");
        let why = &cash["total_eval_provisional_reason"];
        assert_eq!(why["code"], "NOT_READY", "{why}");
        let text = why["text"].as_str().expect("words");
        assert!(text.starts_with("집행기 추정 포함"), "{text}");
        assert!(text.contains("걸린 매수가 묶은 현금 4881.8600"), "{text}");
        assert!(!text.contains("미정산 현금"), "{text}");
        // Nothing held: the cash alone — the broker's figures only, nothing provisional.
        let (cash, _) = broker_cash_of(
            Some(&us_entry(json!([]), 0, Some(0))),
            "-",
            false,
            "모의 계좌가",
            "f",
            "USD",
            2_000,
        );
        assert_eq!(cash["total_eval"], "44343.3300");
        assert!(cash.get("total_eval_provisional").is_none(), "{cash}");
        assert!(
            cash.get("total_eval_provisional_reason").is_none(),
            "{cash}"
        );
    }

    /// 정민님 2026-11-04: Saturday morning a Friday's sales are not in 주문가능현금 until Monday's
    /// batch — the live total adds the unsettled cash execd states (the session row's sum, one
    /// formula), and without it states the piece missing rather than a dip.
    #[test]
    fn the_us_total_adds_an_unsettled_sessions_cash_and_names_it_missing() {
        let rows = json!([{"symbol": "MMSI", "eval_amount": "61193.46000000"}]);
        let mut us = us_entry_unsettled(rows.clone(), 1, Some(0), Some(72_957_442));
        us["broker_cash"]["orderable_cash"] = json!({"raw": 300_181_900_i64, "scale": 4});
        let (cash, _) = broker_cash_of(Some(&us), "-", false, "모의 계좌가", "f", "USD", 2_000);
        // 61,193.46 + 30,018.19 + 0 + 7,295.7442
        assert_eq!(cash["total_eval"], "98507.3942");
        let text = cash["total_eval_provisional_reason"]["text"]
            .as_str()
            .expect("words");
        assert!(text.contains("미정산 현금 7295.7442"), "{text}");
        assert!(!text.contains("걸린 매수"), "{text}");
        let mut us = us_entry_unsettled(rows, 1, Some(0), None);
        us["broker_cash"]["orderable_cash"] = json!({"raw": 300_181_900_i64, "scale": 4});
        let (cash, _) = broker_cash_of(Some(&us), "-", false, "모의 계좌가", "f", "USD", 2_000);
        assert!(cash["total_eval"].is_null());
        let why = cash["total_eval_blank_reason"]["text"].as_str().unwrap();
        assert!(why.contains("미정산 현금 없음"), "{why}");
        assert!(
            crate::surface_http::blank::reasonless_nulls(&cash).is_empty(),
            "{cash}"
        );
    }

    #[test]
    fn a_missing_us_piece_leaves_the_total_empty_with_the_piece_named() {
        // No working-buy amount (an open buy row without a price, or no orders read yet).
        let rows = json!([{"symbol": "EXEL", "eval_amount": "2442.18500000"}]);
        let (cash, _) = broker_cash_of(
            Some(&us_entry(rows, 1, None)),
            "-",
            false,
            "모의 계좌가",
            "f",
            "USD",
            2_000,
        );
        assert!(cash["total_eval"].is_null());
        assert!(cash["total_eval_basis"].is_null());
        let why = cash["total_eval_blank_reason"]["text"].as_str().unwrap();
        assert!(why.contains("걸린 매수가 묶은 현금 없음"), "{why}");
        assert!(why.contains("일부만 더하지 않음"), "{why}");
        // A row without its 평가금액, and an answer that counts more names than it lists.
        let rows = json!([{"symbol": "EXEL"}]);
        let (cash, _) = broker_cash_of(
            Some(&us_entry(rows, 3, Some(0))),
            "-",
            false,
            "모의 계좌가",
            "f",
            "USD",
            2_000,
        );
        assert!(cash["total_eval"].is_null());
        let why = cash["total_eval_blank_reason"]["text"].as_str().unwrap();
        assert!(why.contains("EXEL 의 평가금액 없음"), "{why}");
        assert!(why.contains("보유 행이 1개뿐(응답이 센 종목 3개)"), "{why}");
        assert!(
            crate::surface_http::blank::reasonless_nulls(&cash).is_empty(),
            "{cash}"
        );
    }

    #[test]
    fn the_return_is_the_brokers_total_and_states_its_inputs() {
        // KR-PAPER-1 on 2026-10-21: 068270 bought for 7.5 M, 예수금 not yet net of it.
        let cash = json!({"deposit": "107500000", "total_eval": "99990000", "total_eval_as_of": "b",
            "total_eval_source_tr": "VTTC8434R", "as_of": "t", "source_tr": "VTTC8908R",
            "quality": "HEALTHY", "usable_now": true, "blank_reason": null});
        let live = json!({"market_value": "7490000", "status": "LIVE", "holdings_as_of": "p", "blank_reason": null, "holdings_marked_stale": 0});
        let got = contest_return(&HANTOO_MTB_2026_RULES, &cash, None, &live);
        assert_eq!(got["status"], "LIVE");
        assert_eq!(
            got["total_eval"], "99990000",
            "the broker's total, not 예수금 + 보유 평가"
        );
        assert_eq!(got["return_pct"], "-0.01");
        assert_eq!(got["return_bp"], -1);
        assert_eq!(got["inputs"]["total_eval"]["source_tr"], "VTTC8434R");
        assert_eq!(got["inputs"]["total_eval"]["as_of"], "b");
        assert_eq!(got["inputs"]["deposit"]["value"], "107500000");
        assert_eq!(got["inputs"]["holdings_value"]["value"], "7490000");
        assert!(got.get("definition_uncertain").is_none());
        // Truncated below the second place: 1.234567 % → 1.23.
        let up = json!({"total_eval": "101234567", "usable_now": true});
        let got = contest_return(&HANTOO_MTB_2026_RULES, &up, None, &live);
        assert_eq!(got["return_pct"], "1.23");
        // The runner's holdings value is not needed: the broker's total stands alone.
        let unmarked = json!({"market_value": null, "status": "MISSING", "blank_reason": "기준가 없는 보유 1개", "holdings_marked_stale": 0});
        let got = contest_return(&HANTOO_MTB_2026_RULES, &cash, None, &unmarked);
        assert_eq!(got["status"], "LIVE");
        assert_eq!(got["return_pct"], "-0.01");
        // No total: NOT_READY with why — never the old 예수금 + 보유 평가.
        let no_total = json!({"deposit": "96000000", "total_eval": null, "usable_now": true,
            "total_eval_blank_reason": {"code": "UNJUDGEABLE", "text": "집행기가 신선한 잔고 응답을 싣지 않음"}});
        let got = contest_return(&HANTOO_MTB_2026_RULES, &no_total, None, &live);
        assert_eq!(got["status"], "NOT_READY");
        assert_eq!(got["total_eval"], Value::Null);
        assert_eq!(got["return_pct"], Value::Null);
        assert!(
            got["blank_reason"]
                .as_str()
                .unwrap()
                .contains("신선한 잔고 응답")
        );
        let got = contest_return(
            &HANTOO_MTB_2026_RULES,
            &json!({}),
            Some("상태 기록 없음"),
            &live,
        );
        assert_eq!(got["status"], "NOT_READY");
        assert!(
            got["blank_reason"]
                .as_str()
                .unwrap()
                .contains("상태 기록 없음")
        );
        let stale = json!({"total_eval": "131234567", "usable_now": false, "blank_reason": "브로커 현금 품질 STALE"});
        let got = contest_return(&HANTOO_MTB_2026_RULES, &stale, None, &live);
        assert_eq!(got["status"], "STALE");
        assert_eq!(got["return_pct"], "31.23");
        let loss = json!({"total_eval": "90000000", "usable_now": true});
        let got = contest_return(&HANTOO_MTB_2026_RULES, &loss, None, &live);
        assert_eq!(got["return_pct"], "-10.00");
    }

    #[test]
    fn decimals_are_exact() {
        assert_eq!(
            Exact::parse("1.5")
                .unwrap()
                .sub(Exact::parse("0.25").unwrap())
                .unwrap()
                .text(),
            "1.25"
        );
        assert_eq!(parse_decimal("-0.010"), Some((-10, 3)));
        assert_eq!(parse_decimal("1e5"), None);
    }
}
