//! The display cells of the runner-source models (`plan/UI.md` §16 · §18 · §19): an instrument's
//! current mark, a scenario's distances, a lot's unrealized P&L and R multiple, the 52-week range,
//! an account's NAV — and the heartbeat, the execution mode and the display-only KR+US
//! combination under a USD/KRW rate.
//!
//! Runtime generation 29 keeps no display valuation (FIX-1025 B7: the runner's 5 s
//! `runtime_mark` / `runtime_valuation` rows are gone). The cells are rebuilt here, on the read,
//! from the producers that still state each fact (FIX-1025 E4, 정민님 2026-10-25 "보이는 건 빠지면
//! 안 됨" · AGENTS §2 "보유·평단·현금의 정답은 증권사 조회 값"), one [`Book`] per answer:
//!
//! | cell | source |
//! |---|---|
//! | mark | the newest observation within the deployment's quote tolerance (`quote_max_age_ns`, the value the planner and preflight hold a quote to) of the collector's live quote (`live_view.v2.sqlite` `quote`, KIS WebSocket / REST — `LIVE_QUOTE`), the map sweep's KIS quote (`live_sweep.v1.sqlite` — `KIS_SWEEP`) and, for a symbol the account holds, the close of the collector's newest committed `OHLCV.S1` print of the day (`TRADE` — the HOT stream follows every held lot, `hot_demand` `OPEN_POSITION`, while `live_view.v2` carries only the names a desk tab watches: 2026-10-28 15:4x it held 0 quotes and the held KR rows were marked by the broker's row; the runner's own `TRADE` observation, dated at the print's interval end, [`Book::hot_print`]) and the broker's 현재가 on its holding row of the account's balance answer at the answer's instant (`BROKER_ROW` — a book built with [`BrokerRows`]: the portfolio answer threads the `broker_holdings` block it shows, 2026-10-28: the desk's lists cover only watched names and the sweep only the US top N, so 24 of 26 held US rows were marked at the 10-26 close while the broker's rows were minutes old). A live quote is dated by the venue's own time and fresh by the newer of that and its receipt (a REST answer received now states the last price now — the desk's 2026-10-08 rule); it carries its session and exchange (`session`, `venue`). A fresh US live quote of the day market or the pre-market ([`BROKER_ROW_FROZEN_SESSIONS`] — the collector follows every held US lot's price then, `stock_stream::live::watch` "Held lots") outranks the broker's row whatever their instants: the row's instant is its answer's, refreshed every few seconds, while its 현재가 stays at the 20:00 ET last through the KIS day market (measured 2026-10-28 07:2x–10:14 KST, all 26 held US rows unchanged; the pre-market behaviour of the row is unmeasured); with none fresh, the newest of those and the last completed daily close the lake holds (`D1_CLOSE`, dated at the bar's availability, its trade date in the sentence), marked `STALE` — a weekend's mark is Friday's close, said to be Friday's close. No observation at all = no mark, and every figure that needs one says which source had nothing |
//! | distance | the scenario's entry / stop / target (the candidate row's `scenario`) − the mark, and that in bp of the mark floored (`LEVEL_MINUS_MARK_BP_OF_MARK`, the runner's basis) |
//! | lot | the runner's own lot figures (`composition::valuation::lot_figures`): the lot journal's shares, exact cost and entry fee still on them (`execution_lot_events` replayed by [`crate::execution::books`] — the fill cost; exec's broker restatement of a lot's shares and cost (FIX-1025 A4, `execution_restatements` `LOT_BOOK`) replays into it once `books` reads that table; `cost_basis_source` = the runner's lot journal: the broker states holdings per symbol, not per lot), `qty × mark`, the fee the account's schedule charges a hypothetical full close at the mark; the R multiple of the net figure against the lot's frozen 1R (`position_state`). Value and gross need only the lot and the mark: with no fee schedule (the deployment file does not read) they stand, and only the fee-dependent cells (close fee, net, its bp, R) say the schedule is missing |
//! | 52-week range | the last [`WEEK52_SESSIONS`] completed daily bars the lake holds (the desk's month index), the mark's place in it |
//! | account | NAV = the broker's 총평가금액 (execd's balance answer, `BROKER_TOTAL_EVAL` — the order preview's own reader); the holdings beside it are the broker's holding rows of that same answer (`BROKER_HOLDINGS_AT_MARK`, AGENTS §2): Σ `qty × mark` (the mark above; a stale or missing one gives way to the broker's own 현재가 of the answer when the answer is newer — `BROKER_BALANCE`, dated), Σ unrealized against the broker's 매입금액 (fees out: the entry fees already left the cash — so the account's `unrealized_after_close_fees` is gross − close fees, while a lot's `unrealized_net` also subtracts the entry fee still on its shares; the name `unrealized_net` is the lot's only, 2026-10-28), Σ the hypothetical full close's fee; only when every row has a price. `book_at_cost` = the ledger's cash + reserved + deployed + entry fees. The same rows of an answer's own broker read, with each row's 매입금액, value and close fee, feed the account's `pnl` block ([`Display::holdings_at`], `account_pnl`) |
//!
//! Every ratio is basis points floored toward negative infinity; every amount is exact at the
//! widest scale its inputs carry, as a decimal string. Nothing is a judgement: no score, no grade.
//!
//! The one sum the surface makes across markets is the combined view: KR NAV (KRW) plus US NAV
//! (USD) × the USD/KRW rate the desk's market strip already shows (`ui.index_strip.v1`
//! `USDKRW`). It is labelled display-only: the markets never share capital (`STRATEGY.md` §1),
//! and no rate reaches a sizing path.

use std::cell::{Cell, OnceCell, RefCell};
use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use rusqlite::{Connection, OptionalExtension};
use serde_json::{Value, json};
use stock_domain::market::MarketId;
use stock_domain::numeric::{Money, Price, Qty};
use stock_execution::FeeSchedule;
use stock_position::Side;
use stock_stream::live::store::LiveReader;

use super::read::{self, Heartbeat, InstrumentMap};
use super::{RuntimeConfig, RuntimeRead, at_ns, join};
use crate::composition::valuation::{decimal, lot_figures};
use crate::execution::OpenLot;
use crate::legacy_import::py::kst_text_or_raw;
use crate::shadow_config::ShadowConfig;
use crate::surface_http::analysis::InstrumentReads;
use crate::surface_http::analysis::chart::{self, DailyClose};
use crate::surface_http::analysis::d1_facts::{self, Built};
use crate::surface_http::analysis::flow_intraday;
use crate::surface_http::atlas::intraday::{self, SweepSnapshot};
use crate::surface_http::blank;

/// A heartbeat older than the writer lease's TTL is stale: the lease itself
/// may be taken over past it.
pub const HEARTBEAT_STALE_AFTER_NS: i64 = stock_domain::sqlite::LEASE_TTL_NS;
/// The quote tolerance when the deployment's file does not read (the runner's default).
pub const DEFAULT_QUOTE_MAX_AGE_NS: i64 = 30_000_000_000;
/// Completed daily sessions the 52-week range spans (the runner's).
pub const WEEK52_SESSIONS: usize = crate::composition::valuation::WEEK52_SESSIONS;

/// The collector's live quote.
pub const LIVE_QUOTE: &str = "LIVE_QUOTE";
/// The close of the newest committed `OHLCV.S1` print of the collector's HOT stream (a held
/// symbol only) — the runner's own `TRADE` observation (`composition::valuation`).
pub const TRADE: &str = "TRADE";
/// The map sweep's KIS quote.
pub const KIS_SWEEP: &str = "KIS_SWEEP";
/// The broker's 현재가 on the account's holding row of its balance answer (a held symbol only).
pub const BROKER_ROW: &str = "BROKER_ROW";
/// The last completed daily close in the lake.
pub const D1_CLOSE: &str = "D1_CLOSE";
/// The mark sources, in their order of preference on equal instants.
pub const MARK_SOURCES: [&str; 5] = [LIVE_QUOTE, TRADE, KIS_SWEEP, BROKER_ROW, D1_CLOSE];
/// How a scenario's distance is measured.
pub const DISTANCE_BASIS: &str = "LEVEL_MINUS_MARK_BP_OF_MARK";
/// What an account's NAV is.
pub const NAV_BASIS: &str = "BROKER_TOTAL_EVAL";
/// What an account's holdings figures are: the broker's holding rows at the marks.
pub const HOLDINGS_BASIS: &str = "BROKER_HOLDINGS_AT_MARK";
/// A holding marked by the broker's own 현재가 of its balance answer.
pub const BROKER_BALANCE: &str = "BROKER_BALANCE";

fn seconds(ns: i64) -> f64 {
    ((ns as f64) / 1e8).round() / 10.0
}

fn source_word(source: &str) -> &'static str {
    match source {
        LIVE_QUOTE => "수집기 실시간 시세",
        TRADE => "수집기 실시간 체결(1초 봉)",
        KIS_SWEEP => "KIS 지도 시세 스윕",
        BROKER_ROW => "증권사 잔고 현재가",
        D1_CLOSE => "직전 완료 일봉 종가",
        BROKER_BALANCE => "증권사 잔고 응답의 현재가",
        _ => "목록 밖 원천",
    }
}

/// A mark's source in words, with its date and staleness when it is stale (the lists' quote
/// fallback states this as its source).
pub fn source_text(mark: &Mark) -> String {
    mark.why
        .clone()
        .unwrap_or_else(|| mark_word(mark.source, mark.session, mark.venue.as_deref()))
}

/// The extended sessions of a live quote, in words (`stock_stream::live::DisplaySession` codes).
fn session_word(session: &str) -> Option<&'static str> {
    match session {
        "DAY" => Some("주간 거래"),
        "PRE" => Some("프리마켓"),
        "AFTER" => Some("애프터마켓"),
        _ => None,
    }
}

/// A mark's source in words — a live quote of an extended session says which session and which
/// exchange printed it.
fn mark_word(source: &str, session: Option<&str>, venue: Option<&str>) -> String {
    match (source, session.and_then(session_word)) {
        (LIVE_QUOTE, Some(session)) => match venue {
            Some(venue) => format!("수집기 {session} 체결가({venue})"),
            None => format!("수집기 {session} 체결가"),
        },
        _ => source_word(source).to_string(),
    }
}

/// The US sessions in which a fresh live quote outranks the account's broker row whatever their
/// instants (module doc, "mark").
pub const BROKER_ROW_FROZEN_SESSIONS: [&str; 2] = ["DAY", "PRE"];

fn missing_text(code: &str) -> String {
    match code {
        "FEE_REFUSED" => "가정 청산 수수료를 계좌 수수료표가 거부함".to_string(),
        "ARITHMETIC" => "금액 계산이 정수 범위를 넘음".to_string(),
        other => format!("평가 계산 사유 {other}"),
    }
}

fn bp(numerator: i128, denominator: i128) -> Option<i64> {
    if denominator <= 0 {
        return None;
    }
    i64::try_from(numerator.checked_mul(10_000)?.div_euclid(denominator)).ok()
}

fn widen(raw: i128, from: u8, to: u8) -> Option<i128> {
    raw.checked_mul(10_i128.checked_pow(u32::from(to.checked_sub(from)?))?)
}

fn price_text(price: Price) -> String {
    decimal(i128::from(price.raw()), price.scale())
}

/// One instrument's mark (module doc).
#[derive(Clone, Debug)]
pub struct Mark {
    /// The price.
    pub price: Price,
    /// One of [`MARK_SOURCES`].
    pub source: &'static str,
    /// The observation's own instant.
    pub as_of_ns: i64,
    /// Not within the quote tolerance (or a daily close).
    pub stale: bool,
    /// Why it is stale, in words.
    pub why: Option<String>,
    /// A live quote's session (`DAY`, `PRE`, `REGULAR`, `AFTER`), when the collector stated it.
    pub session: Option<&'static str>,
    /// A live quote's exchange or division (`BAQ`, `NAS`, `J`, `UN`, …).
    pub venue: Option<String>,
}

/// One observation a mark is chosen from ([`Book::observe_symbol`]).
struct Seen {
    source: &'static str,
    price: Price,
    /// The observation's own instant (the mark's `as_of`).
    at: i64,
    /// The instant its freshness is judged at: a live quote's receipt when newer than `at`.
    fresh_at: i64,
    /// A daily close's trade date.
    day: Option<String>,
    /// A live quote's session and venue.
    session: Option<&'static str>,
    venue: Option<String>,
}

impl Seen {
    fn plain(source: &'static str, price: Price, at: i64) -> Seen {
        Seen {
            source,
            price,
            at,
            fresh_at: at,
            day: None,
            session: None,
            venue: None,
        }
    }

    fn mark(&self, stale: bool, why: Option<String>) -> Mark {
        Mark {
            price: self.price,
            source: self.source,
            as_of_ns: self.at,
            stale,
            why,
            session: self.session,
            venue: self.venue.clone(),
        }
    }
}

/// A broker's decimal text as a positive price — `None` for no text, a text that does not read, or
/// a price at or below zero (never a 0 mark).
fn positive_price(text: Option<&str>) -> Option<Price> {
    text.and_then(parse_decimal)
        .and_then(|(raw, scale)| Price::new(i64::try_from(raw).ok()?, scale).ok())
        .filter(|p| p.raw() > 0)
}

/// A broker symbol and a desk symbol name the same instrument: KIS spells a US class share
/// `BRK/B`, the masters `BRK.B`.
pub(super) fn same_symbol(broker: &str, desk: &str) -> bool {
    broker
        .replace('/', ".")
        .eq_ignore_ascii_case(&desk.replace('/', "."))
}

/// One account's broker holding rows of one balance answer (the portfolio answer's
/// `broker_holdings` block — execd's `broker_cash.balance.holdings`, `as_of_ns`), as a mark
/// source of the symbols the account holds ([`BROKER_ROW`], module doc "mark").
#[derive(Clone, Debug)]
pub struct BrokerRows {
    market: &'static str,
    /// The balance answer's instant.
    as_of_ns: i64,
    /// `(instrument execd resolved the row to, the broker's symbol, its 현재가 when positive)`.
    rows: Vec<(Option<String>, String, Option<Price>)>,
}

impl BrokerRows {
    /// The rows `rows` (each a `crate::execution::BrokerHoldingFacts` object: `symbol`,
    /// `instrument_id`, `price`) of `market`'s account, answered at `as_of_ns`. A row without a
    /// symbol is not a row of any instrument and is left out.
    pub fn new(market: &str, as_of_ns: i64, rows: &[Value]) -> BrokerRows {
        BrokerRows {
            market: if market == "US" { "US" } else { "KR" },
            as_of_ns,
            rows: rows
                .iter()
                .filter_map(|row| {
                    let symbol = row.get("symbol").and_then(Value::as_str)?;
                    Some((
                        row.get("instrument_id")
                            .and_then(Value::as_str)
                            .map(str::to_string),
                        symbol.to_string(),
                        positive_price(row.get("price").and_then(Value::as_str)),
                    ))
                })
                .collect(),
        }
    }

    /// The row of `instrument` (by the instrument execd resolved, else the symbol in either
    /// spelling) in `market`: `Some(its 현재가 or None)`; `None` = no row.
    fn find(&self, market: &str, instrument: Option<&str>, symbol: &str) -> Option<Option<Price>> {
        if market != self.market {
            return None;
        }
        self.rows
            .iter()
            .find(|(id, theirs, _)| match (id, instrument) {
                (Some(id), Some(instrument)) if id == instrument => true,
                _ => same_symbol(theirs, symbol),
            })
            .map(|(_, _, price)| *price)
    }
}

/// What a lot's figures need ([`Book::lot_inputs`]).
struct LotInputs {
    lot: OpenLot,
    /// The account's fee schedule, or why there is none.
    fees: Result<FeeSchedule, String>,
    money_scale: u8,
    initial_risk_1r: Option<Money>,
}

/// An account's ledger `book_at_cost` `(raw, scale)` and its currency.
type AccountBook = ((i128, u8), String);

/// What an account's broker holdings are worth at the marks ([`holdings_figures`]).
#[derive(Debug)]
pub(super) struct Holdings {
    pub(super) scale: u8,
    /// Σ `qty × mark`, or why not (a row with no price at all).
    pub(super) value: Result<i128, String>,
    /// Σ (`qty × mark` − the broker's 매입금액).
    pub(super) gross: Result<i128, String>,
    /// Σ the hypothetical full close's fee at the mark, or why not.
    pub(super) fees: Result<i128, String>,
    /// Σ the broker's own 평가금액 of the rows (at its 현재가), or why not.
    pub(super) broker_value: Result<i128, String>,
    /// Rows holding shares.
    pub(super) rows: usize,
    /// Rows marked within the quote tolerance.
    pub(super) live: usize,
    /// Rows marked by a stale mark or the broker's own price of the answer.
    pub(super) stale: usize,
    /// The stale rows, in words.
    pub(super) stale_whys: Vec<String>,
    /// Each row holding shares, in the answer's order: its value at its mark (at `scale`), or
    /// why it has no mark.
    pub(super) each: Vec<HoldingRow>,
}

/// One broker holding row at its mark ([`Holdings::each`]).
#[derive(Debug)]
pub(super) struct HoldingRow {
    /// The instrument execd resolved the row to, when it did.
    pub(super) instrument_id: Option<String>,
    /// The broker's symbol.
    pub(super) symbol: String,
    /// The broker's 보유수량.
    pub(super) qty: i64,
    /// Its mark and `qty × mark` at [`Holdings::scale`], or why it has no mark.
    pub(super) marked: Result<(Mark, i128), String>,
    /// The broker's 매입금액 at [`Holdings::scale`], or why it does not read.
    pub(super) purchase: Result<i128, String>,
    /// The hypothetical full close's fee of the row at its mark, at [`Holdings::scale`], or why
    /// not.
    pub(super) close_fee: Result<i128, String>,
}

/// One broker holding's mark: the book's (live quote, sweep, daily close) when fresh; when it is
/// stale or missing, the broker's own 현재가 of the balance answer if that answer is newer — a
/// real, dated price (the answer's instant), said to be the broker's.
fn holding_mark(
    found: Result<Mark, String>,
    broker: Option<Price>,
    answer_ns: Option<i64>,
) -> Result<Mark, String> {
    let theirs = |why: String| {
        let (price, at) = (broker?, answer_ns?);
        Some(Mark {
            price,
            source: BROKER_BALANCE,
            as_of_ns: at,
            stale: true,
            why: Some(format!(
                "증권사 잔고 응답의 현재가({}) — {why}",
                kst_text_or_raw(at.div_euclid(1_000))
            )),
            session: None,
            venue: None,
        })
    };
    match found {
        Ok(mark) if !mark.stale => Ok(mark),
        Ok(mark) => {
            if answer_ns.is_some_and(|at| at > mark.as_of_ns)
                && let Some(newer) = theirs(mark.why.clone().unwrap_or_default())
            {
                return Ok(newer);
            }
            Ok(mark)
        }
        Err(why) => theirs(why.clone()).ok_or(why),
    }
}

/// The broker holdings of `balance` (`broker_cash.balance` — `holdings[]` as
/// [`crate::execution::BrokerHoldingFacts`], `as_of_ns`) at the marks `mark_of` gives (by the
/// row's instrument when execd resolved it, else its symbol), at `money_scale`: value, gross
/// (against the broker's 매입금액 — fees out: the entry fees left the cash already), and the
/// hypothetical full close's fee under `fees` — the lot kernel's fee step
/// (`FeeSchedule::fill_fee`, then [`crate::execution::fee_at_scale`]).
fn holdings_figures(
    balance: &Value,
    mark_of: &dyn Fn(&crate::execution::BrokerHoldingFacts) -> Result<Mark, String>,
    fees: &Result<FeeSchedule, String>,
    money_scale: u8,
) -> Result<Holdings, String> {
    let rows: Vec<crate::execution::BrokerHoldingFacts> = match balance.get("holdings") {
        None | Some(Value::Null) => Vec::new(),
        Some(rows) => serde_json::from_value(rows.clone())
            .map_err(|error| format!("증권사 잔고 응답의 보유 행을 읽지 못함 — {error}"))?,
    };
    let answer_ns = balance.get("as_of_ns").and_then(Value::as_i64);
    struct Row {
        price: Price,
        qty: Qty,
        purchase: Result<(i128, u8), String>,
        broker_value: Option<(i128, u8)>,
        stale: Option<String>,
    }
    /// One row as seen: the broker's row, its shares, its mark (or why none), its 매입금액.
    type SeenRow<'r> = (
        &'r crate::execution::BrokerHoldingFacts,
        Qty,
        Result<Mark, String>,
        Result<(i128, u8), String>,
    );
    let mut marked = Vec::new();
    let mut unmarked = Vec::new();
    // `(row, its mark or why none)` of every row holding shares, in the answer's order.
    let mut seen: Vec<SeenRow<'_>> = Vec::new();
    for row in &rows {
        let Some(qty) = row.qty.filter(|q| *q > 0) else {
            continue;
        };
        let qty = i64::try_from(qty)
            .ok()
            .and_then(|q| Qty::new(q, 0).ok())
            .ok_or_else(|| format!("{} 보유수량 {qty} 가 수량 범위 밖", row.symbol))?;
        let broker = positive_price(row.price.as_deref());
        let purchase = row
            .purchase_amount
            .as_deref()
            .and_then(parse_decimal)
            .ok_or_else(|| format!("증권사 잔고 응답이 {} 의 매입금액을 적지 않음", row.symbol));
        let found = holding_mark(mark_of(row), broker, answer_ns);
        match &found {
            Ok(mark) => marked.push(Row {
                price: mark.price,
                qty,
                purchase: purchase.clone(),
                broker_value: row.eval_amount.as_deref().and_then(parse_decimal),
                stale: mark
                    .stale
                    .then(|| format!("{} — {}", row.symbol, mark.why.clone().unwrap_or_default())),
            }),
            Err(why) => unmarked.push(format!("{} — {why}", row.symbol)),
        }
        seen.push((row, qty, found, purchase));
    }
    let scale = marked
        .iter()
        .flat_map(|r| {
            [
                r.price.scale(),
                r.purchase.as_ref().map_or(0, |p| p.1),
                r.broker_value.map_or(0, |b| b.1),
            ]
        })
        .chain([money_scale])
        .max()
        .unwrap_or(money_scale);
    let overflow = || "금액 계산이 정수 범위를 넘음".to_string();
    let none_marked = (!unmarked.is_empty()).then(|| {
        format!(
            "기준가 없는 보유 {}개 — 보유 합계를 싣지 않음: {}",
            unmarked.len(),
            unmarked.join("; ")
        )
    });
    let value_of = |r: &Row| -> Result<i128, String> {
        widen(i128::from(r.price.raw()), r.price.scale(), scale)
            .and_then(|p| p.checked_mul(i128::from(r.qty.raw())))
            .ok_or_else(overflow)
    };
    let sum = |pick: &dyn Fn(&Row) -> Result<i128, String>| -> Result<i128, String> {
        if let Some(why) = &none_marked {
            return Err(why.clone());
        }
        marked.iter().try_fold(0_i128, |acc, r| {
            acc.checked_add(pick(r)?).ok_or_else(overflow)
        })
    };
    let value = sum(&value_of);
    let gross = sum(&|r| {
        let (raw, at) = r.purchase.clone()?;
        value_of(r)?
            .checked_sub(widen(raw, at, scale).ok_or_else(overflow)?)
            .ok_or_else(overflow)
    });
    // The hypothetical full close's fee of `qty` at `price` — the lot kernel's fee step.
    let close_fee = |price: Price, qty: Qty| -> Result<i128, String> {
        let schedule = fees
            .as_ref()
            .map_err(|why| format!("청산 수수료 — {why}"))?;
        let fee = schedule
            .fill_fee(Side::Sell, price, qty)
            .map_err(|_| missing_text("FEE_REFUSED"))?;
        let fee = crate::execution::fee_at_scale(fee, money_scale)
            .map_err(|_| missing_text("ARITHMETIC"))?;
        widen(i128::from(fee.raw()), fee.scale(), scale).ok_or_else(overflow)
    };
    let fees = match fees {
        Err(why) => Err(format!("청산 수수료 — {why}")),
        Ok(_) => sum(&|r| close_fee(r.price, r.qty)),
    };
    let broker_value = sum(&|r| {
        let (raw, at) = r
            .broker_value
            .ok_or_else(|| "증권사 잔고 응답이 평가금액을 적지 않은 보유 행이 있음".to_string())?;
        widen(raw, at, scale).ok_or_else(overflow)
    });
    let stale_whys: Vec<String> = marked.iter().filter_map(|r| r.stale.clone()).collect();
    let each = seen
        .into_iter()
        .map(|(row, qty, found, purchase)| HoldingRow {
            instrument_id: row.instrument_id.clone(),
            symbol: row.symbol.clone(),
            qty: qty.raw(),
            close_fee: match &found {
                Ok(mark) => close_fee(mark.price, qty),
                Err(why) => Err(why.clone()),
            },
            marked: found.and_then(|mark| {
                let value = widen(i128::from(mark.price.raw()), mark.price.scale(), scale)
                    .and_then(|p| p.checked_mul(i128::from(qty.raw())))
                    .ok_or_else(overflow)?;
                Ok((mark, value))
            }),
            purchase: purchase.and_then(|(raw, at)| widen(raw, at, scale).ok_or_else(overflow)),
        })
        .collect();
    Ok(Holdings {
        scale,
        value,
        gross,
        fees,
        broker_value,
        rows: marked.len() + unmarked.len(),
        live: marked.len() - stale_whys.len(),
        stale: stale_whys.len(),
        stale_whys,
        each,
    })
}

/// One lot at its mark: value and gross from the lot and the mark alone; the close fee and the
/// net figure from the fee schedule, or why not.
struct Valued {
    mark: Mark,
    scale: u8,
    value: i128,
    gross: i128,
    /// `(close_fee, unrealized_net)` at `scale`.
    fee: Result<(i128, i128), String>,
}

/// `qty × mark` and that less the lot's cost, at the widest scale of the money, the mark and the
/// cost — [`lot_figures`]' own scale rule and arithmetic without its fee step (the kernel takes
/// the fee first by design: the runner never values a lot without its schedule; the desk shows
/// the fee-free figures when the deployment file does not read).
fn bare_figures(lot: &OpenLot, mark: Price, money_scale: u8) -> Option<(u8, i128, i128)> {
    if lot.qty.scale() != 0 {
        return None;
    }
    let scale = money_scale
        .max(mark.scale())
        .max(lot.cost_basis.scale())
        .max(lot.entry_fee_basis.scale());
    let value = widen(i128::from(mark.raw()), mark.scale(), scale)?
        .checked_mul(i128::from(lot.qty.raw()))?;
    let cost = widen(
        i128::from(lot.cost_basis.raw()),
        lot.cost_basis.scale(),
        scale,
    )?;
    Some((scale, value, value.checked_sub(cost)?))
}

/// The newest `HEALTHY` `S1` print of one symbol in one committed generation ([`hot_newest`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct HotPrint {
    close: i64,
    price_scale: u8,
    ts_ns: i64,
}

/// What [`hot_newest`] keeps of one symbol in one partition: the generation it read and that
/// generation's manifest digest (the manifest names each file and its sha256 — a committed
/// generation is never rewritten, a new commit is a new generation), the symbol's newest
/// `HEALTHY` print in it, and from when that is the answer at any instant.
struct HotKept {
    generation: u64,
    manifest: String,
    newest: Option<HotPrint>,
    /// The latest `pit_available_at_ns` among the symbol's `HEALTHY` rows of the generation
    /// (`i64::MIN` = none): at or after it no row is still unknowable, so `newest` stands.
    knowable_from: i64,
}

/// `(lake root, partition, symbol)`.
type HotKey = (std::path::PathBuf, String, String);

/// Symbols [`HOT_KEPT`] holds at most (one per held symbol and day); past it the set starts over.
const HOT_KEPT_MAX: usize = 4_096;

/// The held symbols' newest prints, by partition generation ([`hot_newest`]).
static HOT_KEPT: Mutex<Option<HashMap<HotKey, HotKept>>> = Mutex::new(None);

/// `(generation, manifest digest)` of `partition`'s committed generation now, or `None` when that
/// cannot be told (no `CURRENT`, a manifest that does not read — the read then says why).
fn hot_stamp(root: &Path, partition: &str) -> Option<(u64, String)> {
    use stock_stream::pipeline::BARS_DATASET;
    let dir = stock_lake::layout::partition_dir(root, BARS_DATASET, partition).ok()?;
    let generation = stock_lake::layout::read_current(&dir).ok()??;
    let manifest =
        stock_lake::reader::read_manifest_at(root, BARS_DATASET, partition, generation).ok()?;
    Some((generation, manifest.manifest_sha256().to_string()))
}

/// The newest `HEALTHY` `OHLCV.S1` print of `symbol` in `partition` knowable at `now_ns`
/// ([`Book::hot_print`]; `None` = none) and whether the kept print answered (no partition read),
/// read once per committed generation of the
/// partition: every answer with a held lot read the symbol's bucket of the day whole and turned
/// the symbol's rows into `BarRow`s to keep one (2026-10-29 KR: 11 lots, ~93 k rows a
/// recomputation, the portfolio recomputed about every minute, and the account and position
/// answers the same again), though a committed generation never changes — the KR buckets stand
/// still from the evening on, a US one moves every few seconds while the market trades. A
/// generation read is the same rows read again, so the kept print is the read's own answer; it
/// is kept only when every one of the symbol's `HEALTHY` rows was knowable at the read (the
/// answer is then the same at any later instant) and served only for the same generation and
/// manifest. A read that fails, or that has a file it could not verify, is never kept and says
/// why as before.
fn hot_newest(
    root: &Path,
    partition: &str,
    symbol: &str,
    now_ns: i64,
) -> Result<(Option<HotPrint>, bool), String> {
    use stock_stream::pipeline::{BARS_DATASET, read_committed_bars_in_one};
    let key: HotKey = (
        root.to_path_buf(),
        partition.to_string(),
        symbol.to_string(),
    );
    let stamp = hot_stamp(root, partition);
    if let Some((generation, manifest)) = &stamp
        && let Some(held) = HOT_KEPT
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .and_then(|kept| kept.get(&key))
            .filter(|held| {
                held.generation == *generation
                    && held.manifest == *manifest
                    && now_ns >= held.knowable_from
            })
    {
        return Ok((held.newest, true));
    }
    let Some(committed) =
        read_committed_bars_in_one(root, BARS_DATASET, partition, u64::MAX, symbol)
            .map_err(|error| format!("{partition}: {error}"))?
    else {
        return Ok((None, false));
    };
    if !committed.quarantined.is_empty() {
        return Err(format!(
            "{partition}: 검증되지 않은 파일 — {}",
            committed.quarantined.join("; ")
        ));
    }
    // The symbol's `HEALTHY` rows in the read's order; the print is the newest of those knowable
    // now (the last of equal `(ts_ns, revision)`, as `max_by_key` keeps it).
    let healthy: Vec<_> = committed
        .rows
        .iter()
        .filter(|row| row.instrument_id == symbol && row.quality == "HEALTHY")
        .collect();
    let newest = healthy
        .iter()
        .filter(|row| row.pit_available_at_ns <= now_ns)
        .max_by_key(|row| (row.ts_ns, row.revision))
        .map(|row| HotPrint {
            close: row.close,
            price_scale: row.price_scale,
            ts_ns: row.ts_ns,
        });
    let knowable_from = healthy
        .iter()
        .map(|row| row.pit_available_at_ns)
        .max()
        .unwrap_or(i64::MIN);
    if let Some((generation, manifest)) = stamp
        && generation == committed.generation
        && now_ns >= knowable_from
    {
        let mut kept = HOT_KEPT.lock().unwrap_or_else(PoisonError::into_inner);
        let kept = kept.get_or_insert_with(HashMap::new);
        if kept.len() >= HOT_KEPT_MAX && !kept.contains_key(&key) {
            kept.clear();
        }
        kept.insert(
            key,
            HotKept {
                generation,
                manifest,
                newest,
                knowable_from,
            },
        );
    }
    Ok((newest, false))
}

/// A market's facts book as one answer found it ([`Book::facts`]): `Ok(None)` = none holds.
type FactsFound = Result<Option<Arc<Built>>, String>;

/// Why a row has no ATR ([`Book::d1_atr`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AtrMiss {
    /// No facts book holds for the answer yet — one is being built ("ATR 계산 중").
    Building(String),
    /// The book (or the lake) has none for this name, and why.
    Absent(String),
}

/// One answer's view of the producers (module doc): opened once, read lazily, each instrument's
/// mark chosen once.
pub struct Book<'a> {
    config: &'a RuntimeConfig,
    instruments: &'a InstrumentMap,
    reads: Option<&'a InstrumentReads>,
    now_ns: i64,
    shadow: Result<Arc<ShadowConfig>, String>,
    live: OnceCell<Result<Option<LiveReader>, String>>,
    /// The collector's lake and bucket count ([`Book::hot_print`]), read once per answer.
    hot: OnceCell<Result<(std::path::PathBuf, u16), String>>,
    sweeps: RefCell<BTreeMap<&'static str, Arc<SweepSnapshot>>>,
    marks: RefCell<BTreeMap<String, Result<Mark, String>>>,
    /// The account's broker holding rows the answer shows, when it threads them
    /// ([`Book::with_broker_rows`]): a held symbol's [`BROKER_ROW`] mark.
    broker: Option<BrokerRows>,
    /// Each market's lake `D1` month listing, read once per answer ([`chart::d1_listing`]).
    d1_listings: RefCell<BTreeMap<&'static str, Arc<Result<chart::D1Listing, String>>>>,
    /// The daily marks read from the per-name facts book, never the month index decoded on the
    /// request ([`Book::cached_daily`]).
    cached_daily: bool,
    /// Each market's facts book as this answer found it, looked up once ([`Book::facts`]).
    facts: RefCell<BTreeMap<&'static str, FactsFound>>,
    runtimes: OnceCell<Vec<Option<Connection>>>,
    /// How long this book's marks spent reading each source (observation only,
    /// [`Book::source_reads`]).
    took: Cell<SourceTook>,
}

/// The time a [`Book`]'s marks spent on each source and how many symbols consulted it, and how
/// many HOT prints the kept generation answered without a partition read ([`hot_newest`]).
#[derive(Clone, Copy, Debug, Default)]
struct SourceTook {
    live: (Duration, u32),
    trade: (Duration, u32),
    trade_kept: u32,
    sweep: (Duration, u32),
    daily: (Duration, u32),
}

/// A mark source [`SourceTook`] times.
#[derive(Clone, Copy, Debug)]
enum Source {
    Live,
    Trade,
    Sweep,
    Daily,
}

/// `{ms, calls}` of one source.
fn took_json((took, calls): (Duration, u32)) -> Value {
    json!({"ms": u64::try_from(took.as_millis()).unwrap_or(u64::MAX), "calls": calls})
}

impl<'a> Book<'a> {
    /// The producers of `config`'s deployments at `now_ns`; `reads` = the desk's lake reads (the
    /// daily closes and the 52-week range — `None` in a read that has none, which then says so).
    pub fn new(
        config: &'a RuntimeConfig,
        instruments: &'a InstrumentMap,
        reads: Option<&'a InstrumentReads>,
        now_ns: i64,
    ) -> Book<'a> {
        Book {
            config,
            instruments,
            reads,
            now_ns,
            shadow: crate::surface_http::outlook::shadow(config).map(|(shadow, _)| shadow),
            live: OnceCell::new(),
            hot: OnceCell::new(),
            sweeps: RefCell::new(BTreeMap::new()),
            marks: RefCell::new(BTreeMap::new()),
            broker: None,
            d1_listings: RefCell::new(BTreeMap::new()),
            cached_daily: false,
            facts: RefCell::new(BTreeMap::new()),
            runtimes: OnceCell::new(),
            took: Cell::new(SourceTook::default()),
        }
    }

    /// Where this book's marks spent their time so far, per source — `{live, trade, sweep, d1}`,
    /// each `{ms, calls}` (`calls` = the symbols that consulted it; `trade.kept` = the HOT prints
    /// a kept generation answered without reading the lake) — for a slow read's
    /// `blocking::Parts` note. Observation only.
    pub fn source_reads(&self) -> Value {
        let took = self.took.get();
        let mut trade = took_json(took.trade);
        trade["kept"] = json!(took.trade_kept);
        json!({
            "live": took_json(took.live),
            "trade": trade,
            "sweep": took_json(took.sweep),
            "d1": took_json(took.daily),
        })
    }

    /// Adds the time since `started` to `source`'s, and one call.
    fn timed(&self, started: Instant, source: Source) {
        let mut took = self.took.get();
        let slot = match source {
            Source::Live => &mut took.live,
            Source::Trade => &mut took.trade,
            Source::Sweep => &mut took.sweep,
            Source::Daily => &mut took.daily,
        };
        slot.0 += started.elapsed();
        slot.1 += 1;
        self.took.set(took);
    }

    /// The same book with the account's broker holding rows of the answer (the block the answer
    /// itself shows — no second read): each held symbol's 현재가 joins its mark's sources
    /// ([`BROKER_ROW`]). Set before the first mark is read.
    pub fn with_broker_rows(mut self, rows: Option<BrokerRows>) -> Book<'a> {
        self.marks.get_mut().clear();
        self.broker = rows;
        self
    }

    /// The same book reading a mark's daily close from the per-name facts book
    /// ([`d1_facts`]) — while it builds, from the months the index already holds, never one
    /// decoded on the request: a list that marks every row (the candidate ledger, O-23). The ATR
    /// ([`Book::d1_atr`]) reads only the facts book in any book. Set before the first mark.
    pub fn cached_daily(mut self) -> Book<'a> {
        self.marks.get_mut().clear();
        self.cached_daily = true;
        self
    }

    /// The display cells over this book.
    pub fn display(&self) -> Display<'_> {
        Display { book: self }
    }

    /// The instant the book reads at.
    pub fn now_ns(&self) -> i64 {
        self.now_ns
    }

    fn tolerance_ns(&self) -> i64 {
        self.shadow
            .as_ref()
            .map_or(DEFAULT_QUOTE_MAX_AGE_NS, |s| s.quote_max_age_ns())
    }

    fn live(&self) -> &Result<Option<LiveReader>, String> {
        self.live.get_or_init(|| match self.config.state_dirs.first() {
            None => Err("러너 상태 폴더(--runtime-state) 미지정 — 수집기 실시간 시세 파일을 찾을 곳 없음".into()),
            Some(dir) => LiveReader::open(dir)
                .map_err(|error| format!("수집기 실시간 시세 파일을 읽지 못함 — {error}")),
        })
    }

    /// The newest committed `OHLCV.S1` print of `symbol` on `id`'s local date that is `HEALTHY` and
    /// knowable now — the collector's HOT stream, which follows every held lot (`hot_demand`
    /// `OPEN_POSITION`): the lake and bucket count the deployment names for the runner's book
    /// (`runner.quotes`, [`flow_intraday::quotes_lake`] — the prints share the book's partitions,
    /// `stock_stream::quotes::quotes_partition`), the symbol's one bucket of the day, only the row
    /// groups that can hold it decoded (`read_committed_bars_in_one`), kept per committed
    /// generation across answers ([`hot_newest`]). Dated at the print's interval end, the runner's
    /// `TRADE` as-of; a print is fresh by that instant alone — a name that stops printing ages like
    /// a quiet book. `Ok(None)` = no print of the symbol today.
    fn hot_print(&self, id: MarketId, symbol: &str) -> Result<Option<Seen>, String> {
        const S1_NS: i64 = 1_000_000_000;
        let (root, buckets) = self
            .hot
            .get_or_init(|| flow_intraday::quotes_lake(self.config))
            .as_ref()
            .map_err(Clone::clone)?;
        let date =
            stock_data::calendar::local_datetime(self.now_ns, stock_data::calendar::market_tz(id))
                .date_naive()
                .to_string();
        let partition = stock_stream::quotes::quotes_partition(id, &date, symbol, *buckets)
            .map_err(|error| error.to_string())?;
        let (newest, kept) = hot_newest(root, &partition, symbol, self.now_ns)?;
        if kept {
            let mut took = self.took.get();
            took.trade_kept += 1;
            self.took.set(took);
        }
        let Some(print) = newest else {
            return Ok(None);
        };
        let price = Price::new(print.close, print.price_scale)
            .map_err(|error| format!("1초 봉 종가가 가격 형식이 아님 — {error}"))?;
        if price.raw() <= 0 {
            return Err("1초 봉 종가가 양수 가격이 아님".into());
        }
        Ok(Some(Seen::plain(
            TRADE,
            price,
            print.ts_ns.saturating_add(S1_NS),
        )))
    }

    fn sweep(&self, market: &'static str) -> Arc<SweepSnapshot> {
        let mut sweeps = self.sweeps.borrow_mut();
        Arc::clone(sweeps.entry(market).or_insert_with(|| {
            let id = if market == "US" {
                MarketId::Us
            } else {
                MarketId::Kr
            };
            match self.config.state_dirs.first() {
                Some(dir) => intraday::read_for_kept(dir, id, self.now_ns),
                None => Arc::new(SweepSnapshot {
                    blank: Some(
                        "러너 상태 폴더(--runtime-state) 미지정 — 시세 스윕 저장소를 찾을 곳 없음"
                            .into(),
                    ),
                    ..SweepSnapshot::default()
                }),
            }
        }))
    }

    /// The last completed daily bars of `instrument` (at most `sessions`), or why none.
    fn daily(&self, instrument: &str, sessions: usize) -> Result<Vec<DailyClose>, String> {
        let (Some(market), Some(symbol)) = (
            self.instruments.market(instrument),
            self.instruments.symbol(instrument),
        ) else {
            return Err("배포 설정 종목 지도에 이 종목의 시장·기호가 없음".into());
        };
        self.daily_symbol(market, symbol, sessions)
    }

    /// The market's `D1` listing, read once per answer.
    fn listing(
        &self,
        reads: &InstrumentReads,
        key: &'static str,
    ) -> Arc<Result<chart::D1Listing, String>> {
        Arc::clone(
            self.d1_listings
                .borrow_mut()
                .entry(key)
                .or_insert_with(|| Arc::new(chart::d1_listing(reads, key))),
        )
    }

    fn daily_symbol(
        &self,
        market: &str,
        symbol: &str,
        sessions: usize,
    ) -> Result<Vec<DailyClose>, String> {
        let Some(reads) = self.reads else {
            return Err("이 조회는 lake 일봉을 읽지 않음".into());
        };
        let key: &'static str = if market == "US" { "US" } else { "KR" };
        match self.listing(reads, key).as_ref() {
            Ok(listing) => {
                chart::daily_tail_listed(reads, key, symbol, sessions, self.now_ns, listing)
            }
            Err(why) => Err(why.clone()),
        }
    }

    /// The market's facts book holding for this answer ([`d1_facts`]), looked up once: `Ok(None)`
    /// = none holds (a build starts — the read says "계산 중"), `Err` = no lake read here or the
    /// lake's listing does not read.
    fn facts(&self, key: &'static str) -> FactsFound {
        let Some(reads) = self.reads else {
            return Err("이 조회는 lake 일봉을 읽지 않음".into());
        };
        if let Some(found) = self.facts.borrow().get(key) {
            return found.clone();
        }
        let found = match self.listing(reads, key).as_ref() {
            Ok(listing) => {
                let book = reads.d1_facts().book(key, listing, self.now_ns);
                if book.is_none() {
                    reads.spawn_d1_facts(key);
                }
                Ok(book)
            }
            Err(why) => Err(why.clone()),
        };
        self.facts.borrow_mut().insert(key, found.clone());
        found
    }

    /// The facts book's state for `market` as this answer found it (`READY` · `BUILDING` · `NONE`
    /// with why) — the candidate ledger's `atr_book` header; `None` = no lake read here.
    pub fn facts_state(&self, market: &str) -> Option<Value> {
        let reads = self.reads?;
        let key: &'static str = if market == "US" { "US" } else { "KR" };
        Some(match self.facts(key) {
            Ok(book) => reads.d1_facts().state_json(key, book.as_deref(), None),
            Err(why) => reads.d1_facts().state_json(key, None, Some(&why)),
        })
    }

    /// The last completed daily bar of `symbol` from the facts book ([`Book::cached_daily`]);
    /// while it builds, from the months the index holds (none decoded here).
    fn cached_close(&self, market: &str, symbol: &str) -> Result<Vec<DailyClose>, String> {
        let Some(reads) = self.reads else {
            return Err("이 조회는 lake 일봉을 읽지 않음".into());
        };
        let key: &'static str = if market == "US" { "US" } else { "KR" };
        match self.facts(key)? {
            Some(book) => match book.fact(symbol) {
                Some(fact) => fact.close.clone().map(|last| last.into_iter().collect()),
                None => Err(format!(
                    "lake 최근 {}개월 일봉에 이 종목 없음",
                    chart::BOOK_MONTHS
                )),
            },
            None => match self.listing(reads, key).as_ref() {
                Ok(listing) => chart::daily_tail_held(reads, key, symbol, 1, self.now_ns, listing),
                Err(why) => Err(why.clone()),
            },
        }
    }

    /// `FEATURE.atr_14` of `instrument` as the runner computes and reads it, with the trade date
    /// of the last bar it read, from the per-name facts book ([`d1_facts`], [`d1_facts::atr_of`]
    /// over the last [`d1_facts::ATR_SESSIONS`] completed daily bars the lake holds) — never the
    /// month index on the request. The stored lane: the runner reads a lane a split or a
    /// back-adjustment reaches on its price basis (`derive.rs` "The price basis"), so the two
    /// differ only on such a lane. `Err` = why none: [`AtrMiss::Building`] while no book holds
    /// for this answer (one is being built), [`AtrMiss::Absent`] otherwise.
    pub fn d1_atr(&self, instrument: &str) -> Result<(Price, String), AtrMiss> {
        let (Some(market), Some(symbol)) = (
            self.instruments.market(instrument),
            self.instruments.symbol(instrument),
        ) else {
            return Err(AtrMiss::Absent(
                "배포 설정 종목 지도에 이 종목의 시장·기호가 없음".into(),
            ));
        };
        let key: &'static str = if market == "US" { "US" } else { "KR" };
        match self.facts(key) {
            Ok(Some(book)) => match book.fact(symbol) {
                Some(fact) => fact.atr.clone().map_err(AtrMiss::Absent),
                None => Err(AtrMiss::Absent(format!(
                    "lake 최근 {}개월 일봉에 이 종목 없음",
                    chart::BOOK_MONTHS
                ))),
            },
            Ok(None) => Err(AtrMiss::Building(d1_facts::building_reason(key))),
            Err(why) => Err(AtrMiss::Absent(why)),
        }
    }

    /// The mark of `instrument` (module doc), or why there is none.
    pub fn mark_of(&self, instrument: &str) -> Result<Mark, String> {
        if let Some(found) = self.marks.borrow().get(instrument) {
            return found.clone();
        }
        let found = self.observe(instrument);
        self.marks
            .borrow_mut()
            .insert(instrument.to_string(), found.clone());
        found
    }

    /// The mark of the venue symbol `symbol` of `market` (module doc), or why there is none —
    /// the lists' quote fallback, keyed by symbol.
    pub fn mark_of_symbol(&self, market: &str, symbol: &str) -> Result<Mark, String> {
        let key = format!("{market}|{symbol}");
        if let Some(found) = self.marks.borrow().get(&key) {
            return found.clone();
        }
        let found = self.observe_symbol(market, symbol, None);
        self.marks.borrow_mut().insert(key, found.clone());
        found
    }

    fn observe(&self, instrument: &str) -> Result<Mark, String> {
        let (Some(market), Some(symbol)) = (
            self.instruments.market(instrument),
            self.instruments.symbol(instrument),
        ) else {
            return Err(
                "배포 설정 종목 지도에 이 종목의 시장·기호가 없음 — 시세를 찾을 종목 기호가 없음"
                    .into(),
            );
        };
        self.observe_symbol(market, symbol, Some(instrument))
    }

    /// The mark of `symbol` of `market` (`instrument` = the deployment's instrument of it, when
    /// the caller has one — a broker row execd resolved matches on it).
    fn observe_symbol(
        &self,
        market: &str,
        symbol: &str,
        instrument: Option<&str>,
    ) -> Result<Mark, String> {
        let (market, id): (&'static str, MarketId) = if market == "US" {
            ("US", MarketId::Us)
        } else {
            ("KR", MarketId::Kr)
        };
        // In preference order on equal instants.
        let mut seen: Vec<Seen> = Vec::new();
        let mut missing: Vec<String> = Vec::new();
        let started = Instant::now();
        match self.live() {
            Ok(Some(reader)) => match reader.quote(id, symbol) {
                Ok(Some(stored)) => {
                    let quote = &stored.quote;
                    // The mark's instant is the venue's own (its stated time, else the receipt);
                    // its freshness is the newer of that and the receipt — a REST answer received
                    // now states the last price now, however long ago that price printed (the
                    // desk's rule of 2026-10-08: a REST quote is fresh by its query, a mark is
                    // dated by its event).
                    let at = quote.facts.quoted_at_ns.or(quote.price_received_ns);
                    match (quote.facts.price.filter(|p| *p > 0), at) {
                        (Some(raw), Some(at)) => match Price::new(raw, quote.price_scale) {
                            Ok(price) => seen.push(Seen {
                                source: LIVE_QUOTE,
                                price,
                                at,
                                fresh_at: quote.price_received_ns.map_or(at, |r| r.max(at)),
                                day: None,
                                session: quote.session.map(|s| s.code()),
                                venue: Some(quote.venue.clone()).filter(|v| !v.is_empty()),
                            }),
                            Err(error) => missing.push(format!(
                                "수집기 실시간 시세의 현재가가 가격 형식이 아님 — {error}"
                            )),
                        },
                        _ => missing.push("수집기 실시간 시세에 현재가 · 시각이 없음".into()),
                    }
                }
                Ok(None) => {
                    missing.push("수집기 실시간 시세에 이 종목 행 없음(수집 대상 밖)".into())
                }
                Err(error) => missing.push(format!("수집기 실시간 시세를 읽지 못함 — {error}")),
            },
            Ok(None) => missing.push("수집기 실시간 시세 파일 없음(수집기 미기동)".into()),
            Err(why) => missing.push(why.clone()),
        }
        self.timed(started, Source::Live);
        // A held symbol (a row of the account's broker answer — AGENTS §2, the broker states the
        // holdings): the collector's HOT stream print. Only the held: a candidate list marks every
        // row and a lake read each would be a scan of the universe.
        let broker = self.broker.as_ref().filter(|b| b.market == market);
        let held = broker.and_then(|b| b.find(market, instrument, symbol));
        if held.is_some() {
            let started = Instant::now();
            match self.hot_print(id, symbol) {
                Ok(Some(print)) => seen.push(print),
                Ok(None) => missing.push("수집기 체결 스트림에 오늘 이 종목 1초 봉 없음".into()),
                Err(why) => missing.push(format!("수집기 체결 스트림 — {why}")),
            }
            self.timed(started, Source::Trade);
        }
        let started = Instant::now();
        let sweep = self.sweep(market);
        self.timed(started, Source::Sweep);
        match &sweep.blank {
            Some(why) => missing.push(format!("시세 스윕 — {why}")),
            None => match sweep.rows(market).stocks.get(symbol) {
                Some(stock) => match stock.quote.price.filter(|p| *p > 0) {
                    Some(raw) => match Price::new(raw, stock.quote.price_scale) {
                        Ok(price) => seen.push(Seen::plain(KIS_SWEEP, price, stock.received_ns)),
                        Err(error) => {
                            missing.push(format!("시세 스윕의 현재가가 가격 형식이 아님 — {error}"))
                        }
                    },
                    None => missing.push("시세 스윕 행에 현재가 없음".into()),
                },
                None => missing.push(format!(
                    "시세 스윕에 이 종목 행 없음(국장 지도 종목 · 미장 시총 상위 {} 밖)",
                    intraday::US_TOP_N
                )),
            },
        }
        // A held symbol: the broker's 현재가 on the account's holding row, at the answer's instant
        // (AGENTS §2 — the broker's answer). No row, or no positive price on it, adds nothing.
        // Another market's account holds none of this market's symbols: its rows say nothing here.
        if let Some(broker) = broker {
            match held {
                Some(Some(price)) => seen.push(Seen::plain(BROKER_ROW, price, broker.as_of_ns)),
                Some(None) => missing.push("증권사 잔고 행에 양수 현재가 없음".into()),
                None => missing.push("증권사 잔고 응답에 이 종목 행 없음".into()),
            }
        }
        let now = self.now_ns;
        let tolerance = self.tolerance_ns();
        let fresh = |at: i64| at <= now && now.saturating_sub(at) <= tolerance;
        // A fresh live or sweep quote wins below whatever the daily close says, so the lake is
        // read only when neither is fresh (a candidate list marks every row: 2026-10-27).
        let quoted = seen.iter().any(|o| fresh(o.fresh_at));
        if !quoted {
            let started = Instant::now();
            let daily = if self.cached_daily {
                self.cached_close(market, symbol)
            } else {
                self.daily_symbol(market, symbol, 1)
            };
            self.timed(started, Source::Daily);
            match daily {
                Ok(rows) => match rows.last() {
                    Some(last) => match Price::new(last.close, last.scale) {
                        Ok(price) if last.close > 0 => {
                            seen.push(Seen {
                                day: Some(last.day.clone()),
                                ..Seen::plain(D1_CLOSE, price, last.available_ns)
                            });
                        }
                        _ => {
                            missing.push(format!("lake 일봉 {} 종가가 양수 가격이 아님", last.day))
                        }
                    },
                    None => missing.push("lake 에 이 종목의 완료 일봉 없음".into()),
                },
                Err(why) => missing.push(format!("직전 일봉 종가 — {why}")),
            }
        }
        let newest = |pick: &dyn Fn(&Seen) -> bool| {
            seen.iter()
                .filter(|o| pick(o))
                .fold(None::<&Seen>, |kept, o| match kept {
                    Some(k) if k.at >= o.at => Some(k),
                    _ => Some(o),
                })
        };
        let live = |o: &Seen| o.source != D1_CLOSE && fresh(o.fresh_at);
        // A US quote the collector took in the day market or the pre-market outranks the broker's
        // row whatever their instants: the row's instant is its balance answer's (seconds old,
        // refreshed every few seconds) while its 현재가 stays at the 20:00 ET last through the day
        // market (measured 2026-10-28 07:2x–10:14 KST: all 26 held US rows unchanged).
        let extended = |o: &Seen| {
            market == "US"
                && o.source == LIVE_QUOTE
                && o.session
                    .is_some_and(|s| BROKER_ROW_FROZEN_SESSIONS.contains(&s))
                && live(o)
        };
        if let Some(o) = newest(&extended).or_else(|| newest(&live)) {
            return Ok(o.mark(false, None));
        }
        let Some(o) = newest(&|_| true) else {
            return Err(format!("기준가 없음 — {}", missing.join("; ")));
        };
        let why = match &o.day {
            Some(day) => format!(
                "{}({day}) — 수집기 실시간 시세{} · 시세 스윕{}에 허용 {}초 안의 값 없음",
                source_word(o.source),
                if held.is_some() {
                    " · 수집기 체결 스트림"
                } else {
                    ""
                },
                if broker.is_some() {
                    " · 증권사 잔고 현재가"
                } else {
                    ""
                },
                tolerance / 1_000_000_000
            ),
            None => format!(
                "{} 기준({}) — 시세 허용 {}초를 넘은 값",
                mark_word(o.source, o.session, o.venue.as_deref()),
                kst_text_or_raw(o.at.div_euclid(1_000)),
                tolerance / 1_000_000_000
            ),
        };
        Ok(o.mark(true, Some(why)))
    }

    fn runtimes(&self) -> &[Option<Connection>] {
        self.runtimes.get_or_init(|| {
            self.config
                .state_dirs
                .iter()
                .map(|dir| {
                    read::open_checked(
                        dir,
                        read::RUNTIME_DB,
                        stock_domain::sqlite::RUNTIME_SCHEMA_VERSION,
                    )
                    .1
                })
                .collect()
        })
    }

    fn fees(&self, account_id: &str) -> Result<FeeSchedule, String> {
        let shadow = self
            .shadow
            .as_ref()
            .map_err(|why| format!("수수료 표 — {why}"))?;
        shadow.order_fees(account_id).ok_or_else(|| {
            format!(
                "배포 설정에 계좌 {account_id} 의 수수료 표 없음 — 가정 청산 수수료를 셀 수 없음"
            )
        })
    }

    /// The lot journal's open lot `lot_id` of `account_id` in `instrument` on `conn`, or why not.
    fn open_lot(
        conn: &Connection,
        account_id: &str,
        lot_id: &str,
        instrument: &str,
    ) -> Result<Option<OpenLot>, String> {
        let instrument_id = stock_domain::instrument::InstrumentId::new(instrument)
            .map_err(|error| format!("종목 id {instrument:?} 가 형식에 맞지 않음 — {error}"))?;
        let id = stock_execution::LotId::new(lot_id)
            .map_err(|error| format!("로트 id {lot_id:?} 가 로트 원장 id 형식이 아님 — {error}"))?;
        let books = crate::execution::books(conn, account_id, &instrument_id)
            .map_err(|error| format!("로트 원장(체결 배분 기록)을 다시 세우지 못함 — {error}"))?;
        Ok(books
            .values()
            .find_map(|ledger| ledger.lot(&id))
            .filter(|lot| lot.qty().raw() > 0)
            .map(|lot| OpenLot {
                position_id: format!("{account_id}:{lot_id}"),
                lot_id: lot.lot_id().clone(),
                instrument_id: instrument_id.clone(),
                qty: lot.qty(),
                avg_cost: lot.avg_cost(),
                cost_basis: lot.cost_basis(),
                entry_fee_basis: lot.entry_fee_basis(),
                pin: lot.management_owner().clone(),
                // Not read by the figures (the ledger's revision and opening are `open_positions`').
                position_revision: 0,
                opened_at_ns: 0,
                opened_by_fill_ids: lot.opened_by_fill_ids().to_vec(),
            }))
    }

    fn money_scale(conn: &Connection, account_id: &str) -> Result<u8, String> {
        let scale: Option<i64> = conn
            .query_row(
                "SELECT scale FROM execution_accounts WHERE account_id = ?1",
                [account_id],
                |r| r.get(0),
            )
            .optional()
            .map_err(|error| format!("러너 계좌 장부를 읽지 못함 — {error}"))?;
        let scale = scale.ok_or_else(|| format!("러너 계좌 장부에 계좌 {account_id} 없음"))?;
        u8::try_from(scale)
            .map_err(|_| format!("계좌 {account_id} 의 금액 자릿수 {scale} 가 범위 밖"))
    }

    /// What lot `position_id` (`<account>:<lot>`) needs for its figures, from the deployment
    /// whose ledger holds it.
    fn lot_inputs(&self, position_id: &str) -> Result<LotInputs, String> {
        let mut reasons = Vec::new();
        for conn in self.runtimes().iter().flatten() {
            let row: Option<(String, String)> = conn
                .query_row(
                    "SELECT account_id, instrument_id FROM open_positions WHERE position_id = ?1",
                    [position_id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()
                .map_err(|error| format!("러너 로트 장부(open_positions)를 읽지 못함 — {error}"))?;
            let Some((account_id, instrument)) = row else {
                continue;
            };
            let Some(lot_id) = position_id.strip_prefix(&format!("{account_id}:")) else {
                reasons.push(format!(
                    "로트 {position_id} 의 id 가 계좌 {account_id} 로 시작하지 않음"
                ));
                continue;
            };
            let Some(lot) = Self::open_lot(conn, &account_id, lot_id, &instrument)? else {
                return Err(
                    "로트 원장에 이 로트의 보유 수량이 없음 — 청산된 로트이거나 진입 체결 전"
                        .into(),
                );
            };
            let initial_risk_1r = read::position_by_id(conn, position_id)
                .map_err(|error| format!("러너 포지션 상태를 읽지 못함 — {error}"))?
                .and_then(Result::ok)
                .map(|p| p.state.initial_risk_1r())
                .filter(|r| r.raw() > 0);
            return Ok(LotInputs {
                lot,
                fees: self.fees(&account_id),
                money_scale: Self::money_scale(conn, &account_id)?,
                initial_risk_1r,
            });
        }
        if self.runtimes().iter().all(Option::is_none) {
            return Err("러너 기록(runtime.sqlite)을 열지 못함 — 로트 원장 없음".into());
        }
        Err(join(&reasons)
            .unwrap_or_else(|| format!("러너 로트 장부(open_positions)에 로트 {position_id} 없음")))
    }

    /// The ledger's `book_at_cost` `(raw, scale)` of `account_id` (cash + reserved + deployed +
    /// the entry fees still on open lots, `execution_accounts`), its money scale and currency.
    fn account_book(&self, account_id: &str) -> Result<AccountBook, String> {
        for conn in self.runtimes().iter().flatten() {
            let row: Option<(String, i64, i64, i64, i64, i64)> = conn
                .query_row(
                    "SELECT currency, scale, cash_raw, reserved_raw, deployed_raw, open_fee_basis_raw \
                     FROM execution_accounts WHERE account_id = ?1",
                    [account_id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)),
                )
                .optional()
                .map_err(|error| format!("러너 계좌 장부를 읽지 못함 — {error}"))?;
            let Some((currency, scale, cash, reserved, deployed, fee_basis)) = row else {
                continue;
            };
            let scale = u8::try_from(scale)
                .map_err(|_| format!("계좌 {account_id} 의 금액 자릿수 {scale} 가 범위 밖"))?;
            let book = i128::from(cash)
                + i128::from(reserved)
                + i128::from(deployed)
                + i128::from(fee_basis);
            return Ok(((book, scale), currency));
        }
        Err(if self.runtimes().iter().all(Option::is_none) {
            "러너 기록(runtime.sqlite)을 열지 못함 — 계좌 장부 없음".to_string()
        } else {
            format!("러너 계좌 장부에 계좌 {account_id} 없음")
        })
    }
}

/// The display cells over one [`Book`].
#[derive(Clone, Copy)]
pub struct Display<'b> {
    book: &'b Book<'b>,
}

fn blank_mark(why: &str) -> Value {
    json!({
        "price": null, "source": null, "as_of": null, "age_sec": null,
        "stale": null, "status": "MISSING", "blank_reason": why,
    })
}

fn blank_lot(mark: Value, why: &str) -> Value {
    json!({
        "market_value": null, "unrealized_gross": null, "close_fee": null,
        "unrealized_net": null, "unrealized_net_bp_of_cost": null, "r_multiple_bp": null,
        "close_fee_basis": null, "cost_basis_source": null, "mark": mark,
        "blank_reason": why,
    })
}

/// Where a lot's cost is read from (module doc, "lot").
pub const COST_BASIS_SOURCE: &str = "RUNNER_LOT_JOURNAL";

impl<'a> Display<'a> {
    /// `current{price, source, as_of, age_sec, stale, status, blank_reason}` of an instrument
    /// (module doc, "mark"). The runner publication's `quality` and `published_at` left with
    /// the publication (generation 29): no source here has them, so the cells are gone.
    pub fn mark(&self, instrument: &str) -> Value {
        match self.book.mark_of(instrument) {
            Err(why) => blank_mark(&why),
            Ok(mark) => self.mark_json(&mark),
        }
    }

    /// [`Self::mark`]'s cell of a mark found.
    /// A live quote's `session` and `venue` are there when the collector stated them (absent, not
    /// null, for every other source: a null needs a reason, and there is none to state).
    fn mark_json(&self, mark: &Mark) -> Value {
        let mut out = json!({
            "price": price_text(mark.price),
            "source": mark.source,
            "as_of": at_ns(mark.as_of_ns),
            "age_sec": seconds(self.book.now_ns.saturating_sub(mark.as_of_ns)),
            "stale": mark.stale,
            "status": if mark.stale { "STALE" } else { "LIVE" },
            "blank_reason": mark.why,
        });
        if let Some(session) = mark.session {
            out["session"] = json!(session);
        }
        if let Some(venue) = &mark.venue {
            out["venue"] = json!(venue);
        }
        out
    }

    /// [`Self::mark_json`] for a sibling model (`account_pnl`'s holding rows).
    pub(super) fn mark_cell(&self, mark: &Mark) -> Value {
        self.mark_json(mark)
    }

    /// The account's broker holding rows of `balance` (execd's `broker_cash.balance` as the
    /// answer's `broker_book` read it — `holdings[]`, `as_of_ns`) at this book's marks, at
    /// `money_scale` under the account's fee schedule ([`holdings_figures`]): the figures the
    /// `pnl` block (`account_pnl`) states, from the same read as its broker book.
    pub(super) fn holdings_at(
        &self,
        account_id: &str,
        market: &str,
        balance: &Value,
        money_scale: u8,
    ) -> Result<Holdings, String> {
        let fees = self.book.fees(account_id);
        let mark_of = |row: &crate::execution::BrokerHoldingFacts| match &row.instrument_id {
            Some(instrument) => self.book.mark_of(instrument),
            None => self.book.mark_of_symbol(market, &row.symbol),
        };
        holdings_figures(balance, &mark_of, &fees, money_scale)
    }

    /// `distance{entry, stop, target, basis, blank_reason}` of a candidate row's scenario — each
    /// level `{price, distance, distance_bp}`.
    pub fn distance(&self, row: &Value) -> Value {
        let scenario = &row["scenario"];
        if !scenario.is_object() {
            return json!({
                "entry": null, "stop": null, "target": null, "basis": null,
                "blank_reason": "후보에 준비된 시나리오가 없음 — 진입 · 손절 · 목표 수준이 없어 거리를 잴 수 없음",
            });
        }
        let mark = row["instrument_id"]
            .as_str()
            .ok_or_else(|| "후보 행에 종목 id 없음".to_string())
            .and_then(|id| self.book.mark_of(id));
        let level = |key: &str| -> Value {
            let Some(text) = scenario[key].as_str() else {
                return Value::Null;
            };
            let distance = mark.as_ref().map_err(Clone::clone).and_then(|m| {
                let overflow = || "수준 · 기준가 자릿수를 맞추다 범위를 넘음".to_string();
                let (level, level_scale) = parse_decimal(text)
                    .ok_or_else(|| format!("시나리오 수준 {text} 을 숫자로 읽지 못함"))?;
                let scale = level_scale.max(m.price.scale());
                let level = widen(level, level_scale, scale).ok_or_else(overflow)?;
                let at = widen(i128::from(m.price.raw()), m.price.scale(), scale)
                    .ok_or_else(overflow)?;
                let diff = level.checked_sub(at).ok_or_else(overflow)?;
                Ok((decimal(diff, scale), bp(diff, at)))
            });
            match distance {
                Ok((d, Some(bp))) => json!({"price": text, "distance": d, "distance_bp": bp}),
                Ok((d, None)) => json!({
                    "price": text, "distance": d, "distance_bp": null,
                    "distance_bp_blank_reason": "기준가가 0 이하이거나 bp 값이 범위를 넘음",
                }),
                Err(why) => json!({
                    "price": text, "distance": null, "distance_bp": null, "blank_reason": why,
                }),
            }
        };
        json!({
            "entry": level("entry"),
            "stop": level("stop"),
            "target": level("target"),
            "basis": DISTANCE_BASIS,
            "blank_reason": match &mark {
                Err(why) => Some(why.clone()),
                Ok(m) => m.why.clone(),
            },
        })
    }

    fn figures(&self, inputs: &LotInputs) -> Result<Valued, String> {
        let mark = self.book.mark_of(inputs.lot.instrument_id.as_str())?;
        let (scale, value, gross) = bare_figures(&inputs.lot, mark.price, inputs.money_scale)
            .ok_or_else(|| missing_text("ARITHMETIC"))?;
        let fees = match &inputs.fees {
            Err(why) => {
                return Ok(Valued {
                    mark,
                    scale,
                    value,
                    gross,
                    fee: Err(why.clone()),
                });
            }
            Ok(fees) => fees,
        };
        Ok(
            match lot_figures(&inputs.lot, mark.price, fees, inputs.money_scale) {
                Ok(f) => Valued {
                    mark,
                    scale: f.scale,
                    value: f.market_value,
                    gross: f.unrealized_gross,
                    fee: Ok((f.close_fee, f.unrealized_net)),
                },
                Err(code) => Valued {
                    mark,
                    scale,
                    value,
                    gross,
                    fee: Err(missing_text(code)),
                },
            },
        )
    }

    /// `valuation{market_value, unrealized_gross, close_fee, unrealized_net,
    /// unrealized_net_bp_of_cost, r_multiple_bp, close_fee_basis, cost_basis_source, mark,
    /// blank_reason}` of a position (`<account>:<lot>`); a fee-dependent cell blank for the
    /// missing fee schedule carries `<cell>_blank_reason`.
    pub fn lot(&self, position_id: &str, instrument: &str) -> Value {
        let mark = self.mark(instrument);
        let inputs = match self.book.lot_inputs(position_id) {
            Ok(inputs) => inputs,
            Err(why) => return blank_lot(mark, &why),
        };
        let f = match self.figures(&inputs) {
            Ok(f) => f,
            Err(why) => return blank_lot(mark, &why),
        };
        let cost = widen(
            i128::from(inputs.lot.cost_basis.raw()),
            inputs.lot.cost_basis.scale(),
            f.scale,
        );
        let net = f.fee.as_ref().ok().map(|(_, net)| *net);
        let r = inputs
            .initial_risk_1r
            .and_then(|r| bp(net?, widen(i128::from(r.raw()), r.scale(), f.scale)?));
        let fee_why = f
            .fee
            .as_ref()
            .err()
            .map(|why| format!("청산 수수료 — {why}"));
        let mut out = json!({
            "market_value": decimal(f.value, f.scale),
            "unrealized_gross": decimal(f.gross, f.scale),
            "close_fee": f.fee.as_ref().ok().map(|(fee, _)| decimal(*fee, f.scale)),
            "unrealized_net": net.map(|n| decimal(n, f.scale)),
            "unrealized_net_bp_of_cost": net.and_then(|n| bp(n, cost?)),
            "r_multiple_bp": r,
            "close_fee_basis": f.fee.is_ok().then_some("HYPOTHETICAL_FULL_CLOSE_AT_MARK"),
            "cost_basis_source": COST_BASIS_SOURCE,
            "mark": mark,
            "blank_reason": f.mark.why,
        });
        blank::reason_nulls(&mut out, |field: &str| match (field, &fee_why) {
            ("r_multiple_bp", None) if inputs.initial_risk_1r.is_none() => {
                blank::not_applicable("이 로트에는 1R 이 없음(러너 포지션 상태의 1R 이 0)")
            }
            (_, Some(why)) => blank::not_ready(why.clone(), None, None, ""),
            ("unrealized_net_bp_of_cost", None) => {
                blank::not_applicable("로트 원가가 0 이하라 bp 로 나눌 수 없음")
            }
            _ => blank::not_applicable("1R 이 0 이하라 R 배수를 낼 수 없음"),
        });
        out
    }

    /// `week52{basis, sessions, complete, from_date, to_date, high, high_date, low, low_date,
    /// last_close, position_bp, position_blank_reason, blank_reason}` of an instrument, from
    /// completed daily bars.
    pub fn week52(&self, instrument: &str) -> Value {
        let empty = |reason: String| {
            json!({
                "basis": null, "sessions": null, "complete": null, "from_date": null,
                "to_date": null, "high": null, "high_date": null, "low": null, "low_date": null,
                "last_close": null, "position_bp": null, "position_blank_reason": null,
                "blank_reason": reason,
            })
        };
        let rows = match self.book.daily(instrument, WEEK52_SESSIONS) {
            Ok(rows) if !rows.is_empty() => rows,
            Ok(_) => return empty("lake 에 이 종목의 완료 일봉 없음".into()),
            Err(why) => return empty(format!("52주 범위 — {why}")),
        };
        let scale = rows.iter().map(|r| r.scale).max().unwrap_or(0);
        let at = |raw: i64, from: u8| widen(i128::from(raw), from, scale);
        let high = rows
            .iter()
            .filter_map(|r| Some((at(r.high, r.scale)?, r)))
            .fold(None::<(i128, &DailyClose)>, |kept, (v, r)| match kept {
                Some((k, _)) if k >= v => kept,
                _ => Some((v, r)),
            });
        let low = rows
            .iter()
            .filter_map(|r| Some((at(r.low, r.scale)?, r)))
            .fold(None::<(i128, &DailyClose)>, |kept, (v, r)| match kept {
                Some((k, _)) if k <= v => kept,
                _ => Some((v, r)),
            });
        let (Some((h, high_row)), Some((l, low_row)), Some(first), Some(last)) =
            (high, low, rows.first(), rows.last())
        else {
            return empty("일봉 고가 · 저가를 한 자릿수로 맞출 수 없음".into());
        };
        let mark = self.book.mark_of(instrument);
        let position = mark.as_ref().ok().and_then(|m| {
            let s = scale.max(m.price.scale());
            let p = widen(i128::from(m.price.raw()), m.price.scale(), s)?;
            bp(
                p.checked_sub(widen(l, scale, s)?)?,
                widen(h, scale, s)?.checked_sub(widen(l, scale, s)?)?,
            )
        });
        let complete = rows.len() >= WEEK52_SESSIONS;
        json!({
            "basis": "COMPLETED_D1",
            "sessions": rows.len(),
            "complete": complete,
            "from_date": first.day,
            "to_date": last.day,
            "high": decimal(h, scale),
            "high_date": high_row.day,
            "low": decimal(l, scale),
            "low_date": low_row.day,
            "last_close": at(last.close, last.scale).map(|c| decimal(c, scale)),
            "position_bp": position,
            "position_blank_reason": match (&mark, position) {
                (_, Some(_)) => None,
                (Err(why), None) => Some(why.clone()),
                (Ok(_), None) => Some("52주 고가와 저가가 같아 위치를 낼 수 없음".to_string()),
            },
            "blank_reason": (!complete).then(|| format!(
                "완료 일봉 {}개 — 52주({WEEK52_SESSIONS} 세션)에 못 미침",
                rows.len()
            )),
        })
    }

    /// `valuation{nav_mark, nav_basis, nav_as_of, market_value, unrealized_after_close_fees,
    /// close_fees, book_at_cost, holdings_basis, holdings_as_of, holdings, holdings_marked_live,
    /// holdings_marked_stale, holding_rows, published_at, status, blank_reason}` of an account
    /// (module doc, "account"); a blank cell carries its own `<cell>_blank_reason`, the row's
    /// sentence joins them. `unrealized_after_close_fees` = gross − the hypothetical close fees
    /// only — the live book's figure (`live_book`); the paper answers' P&L figures are the answer's
    /// `pnl` block (`account_pnl`), and the gross, NAV-after-fees and bp-of-book duplicates went
    /// with it (2026-10-28, 정민님 "기존 … 코드는 … 지워").
    /// `holding_rows[]` = each broker holding row `{instrument_id, symbol, qty, mark,
    /// market_value}` — the broker's 보유수량 at the desk's mark, the row the sums add up
    /// (`ui.portfolio_risk.v1` weighs the book on them).
    pub fn account(&self, account_id: &str) -> Value {
        let mut reasons: Vec<String> = Vec::new();
        let (book, currency) = match self.book.account_book(account_id) {
            Ok(found) => found,
            Err(why) => {
                return json!({
                    "nav_mark": null, "nav_basis": null, "nav_as_of": null,
                    "market_value": null, "unrealized_after_close_fees": null,
                    "close_fees": null, "book_at_cost": null,
                    "holdings_basis": null, "holdings_as_of": null, "holdings": null,
                    "holdings_marked_live": null, "holdings_marked_stale": null,
                    "mark_sources": null, "mark_sessions": null, "marks_oldest_as_of": null,
                    "holding_rows": null,
                    "published_at": null, "status": "MISSING", "blank_reason": why,
                });
            }
        };
        let market = if currency == "USD" { "US" } else { "KR" };
        let shadow = self.book.shadow.as_ref().ok().map(Arc::as_ref);
        let nav = crate::surface_http::analysis::order_preview::account_nav(
            self.book.config,
            shadow,
            account_id,
            &currency,
            self.book.now_ns,
        );
        let nav_why = nav.as_ref().err().map(|(_, why)| why.clone());
        let (nav_mark, nav_as_of, nav_stale) = match &nav {
            Ok(nav) => {
                if nav.stale {
                    reasons.push(format!(
                        "증권사 총평가금액이 낡음 — {}",
                        nav.stale_why
                            .clone()
                            .unwrap_or_else(|| "집행기 사용 규칙 밖".into())
                    ));
                }
                (
                    Some(decimal(i128::from(nav.amount.raw()), nav.amount.scale())),
                    nav.as_of.clone(),
                    nav.stale,
                )
            }
            Err((_, why)) => {
                reasons.push(why.clone());
                (None, None, false)
            }
        };
        // The holdings of the same balance answer the NAV came with (AGENTS §2: the broker's).
        let balance = nav.as_ref().ok().and_then(|nav| nav.balance.as_ref());
        let fees = self.book.fees(account_id);
        let mark_of = |row: &crate::execution::BrokerHoldingFacts| match &row.instrument_id {
            Some(instrument) => self.book.mark_of(instrument),
            None => self.book.mark_of_symbol(market, &row.symbol),
        };
        let held: Result<Holdings, String> = match (balance, &nav_why) {
            (Some(balance), _) => holdings_figures(balance, &mark_of, &fees, book.1),
            (None, Some(why)) => Err(format!("증권사 보유 없음 — {why}")),
            (None, None) => Err(
                "증권사 잔고 응답에 보유 칸이 없음 — 총평가금액만 실은 답(보유 행을 싣기 전 집행기 빌드)"
                    .into(),
            ),
        };
        let holdings_as_of = balance
            .and_then(|b| b.get("as_of_ns"))
            .and_then(Value::as_i64)
            .and_then(at_ns);
        let scale = held.as_ref().map_or(book.1, |h| h.scale);
        let pick = |f: fn(&Holdings) -> &Result<i128, String>| -> Result<i128, String> {
            held.as_ref()
                .map_err(Clone::clone)
                .and_then(|h| f(h).clone())
        };
        let value = pick(|h| &h.value);
        let gross = pick(|h| &h.gross);
        let fees_sum = pick(|h| &h.fees);
        let net = gross.clone().and_then(|g| {
            g.checked_sub(fees_sum.clone()?)
                .ok_or_else(|| "금액 계산이 정수 범위를 넘음".into())
        });
        let book_at_cost = widen(book.0, book.1, scale);
        // With no broker answer the holdings' reason is the NAV's, said once on the row.
        if balance.is_some() || nav_why.is_none() {
            for why in [&value, &fees_sum]
                .into_iter()
                .filter_map(|r| r.as_ref().err())
            {
                if !reasons.contains(why) {
                    reasons.push(why.clone());
                }
            }
        }
        if let Ok(h) = &held
            && h.stale > 0
        {
            reasons.push(format!(
                "허용 시간을 넘은 기준가로 평가한 보유 {}개: {}",
                h.stale,
                h.stale_whys.join("; ")
            ));
        }
        let text = |v: &Result<i128, String>| v.as_ref().ok().map(|v| decimal(*v, scale));
        let holding_rows: Option<Vec<Value>> = held.as_ref().ok().map(|h| {
            h.each
                .iter()
                .map(|row| {
                    let (mark, value) = match &row.marked {
                        Ok((mark, value)) => (self.mark_json(mark), Some(decimal(*value, scale))),
                        Err(why) => (blank_mark(why), None),
                    };
                    let mut out = json!({
                        "instrument_id": row.instrument_id,
                        "symbol": row.symbol,
                        "qty": row.qty.to_string(),
                        "mark": mark,
                        "market_value": value,
                    });
                    blank::reason_nulls(&mut out, |field: &str| match field {
                        "instrument_id" => blank::unjudgeable(
                            "집행기가 이 보유 행의 종목을 정하지 못함 — 증권사 종목코드로만 읽음",
                            "paper_venue_status.json broker_cash.balance.holdings",
                            "값 없음",
                        ),
                        _ => blank::not_ready(
                            format!(
                                "기준가 없음 — {}",
                                row.marked.as_ref().err().cloned().unwrap_or_default()
                            ),
                            None,
                            None,
                            "",
                        ),
                    });
                    out
                })
                .collect()
        });
        // What the holdings' marks were (a reader shows how the sums were valued — e.g. the
        // commander's 보유 평가손익 on the day market's prints): rows per mark source, the live
        // quotes' rows per session, and the oldest mark's instant.
        let marks: Option<Vec<&Mark>> = held.as_ref().ok().map(|h| {
            h.each
                .iter()
                .filter_map(|row| row.marked.as_ref().ok().map(|(mark, _)| mark))
                .collect()
        });
        let mark_sources = marks.as_ref().map(|marks| {
            let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
            for mark in marks {
                *counts.entry(mark.source).or_default() += 1;
            }
            counts
        });
        let mark_sessions = marks.as_ref().map(|marks| {
            let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
            for mark in marks.iter().filter(|m| m.source == LIVE_QUOTE) {
                if let Some(session) = mark.session {
                    *counts.entry(session).or_default() += 1;
                }
            }
            counts
        });
        let marks_oldest_as_of = marks
            .as_ref()
            .and_then(|marks| marks.iter().map(|m| m.as_of_ns).min())
            .and_then(at_ns);
        let mut out = json!({
            "nav_mark": nav_mark,
            "nav_basis": nav_mark.as_ref().map(|_| NAV_BASIS),
            "nav_as_of": nav_as_of,
            "market_value": text(&value),
            "unrealized_after_close_fees": text(&net),
            "close_fees": text(&fees_sum),
            "book_at_cost": book_at_cost.map(|b| decimal(b, scale)),
            "holdings_basis": held.is_ok().then_some(HOLDINGS_BASIS),
            "holdings_as_of": holdings_as_of,
            "holdings": held.as_ref().ok().map(|h| h.rows),
            "holdings_marked_live": held.as_ref().ok().map(|h| h.live),
            "holdings_marked_stale": held.as_ref().ok().map(|h| h.stale),
            "mark_sources": mark_sources,
            "mark_sessions": mark_sessions,
            "marks_oldest_as_of": marks_oldest_as_of,
            "holding_rows": holding_rows,
            "published_at": nav_as_of,
            "status": if nav_mark.is_none() { "MISSING" } else if nav_stale || value.is_err() || held.as_ref().is_ok_and(|h| h.stale > 0) { "STALE" } else { "LIVE" },
            "blank_reason": join(&reasons),
        });
        let cell = |why: Option<&String>| why.map(|w| blank::not_ready(w.clone(), None, None, ""));
        let held_why = held.as_ref().err();
        blank::reason_nulls(&mut out, |field: &str| {
            let why = match field {
                "nav_mark" | "nav_basis" | "nav_as_of" | "published_at" => cell(nav_why.as_ref()),
                "market_value" => cell(value.as_ref().err()),
                "close_fees" => cell(fees_sum.as_ref().err()),
                "unrealized_after_close_fees" => cell(net.as_ref().err()),
                "holdings_basis"
                | "holdings"
                | "holdings_marked_live"
                | "holdings_marked_stale"
                | "mark_sources"
                | "mark_sessions"
                | "holding_rows" => cell(held_why),
                "marks_oldest_as_of" => cell(held_why).or_else(|| {
                    Some(blank::not_applicable(
                        "기준가로 평가한 보유 행이 없음 — 보유가 없거나 모든 행에 기준가가 없음",
                    ))
                }),
                "holdings_as_of" => cell(held_why).or_else(|| {
                    Some(blank::unjudgeable(
                        "증권사 잔고 응답에 응답 시각이 없음",
                        "paper_venue_status.json broker_cash.balance",
                        "값 없음",
                    ))
                }),
                "book_at_cost" => Some(blank::unjudgeable(
                    "계좌 장부 금액을 한 자릿수로 맞추다 범위를 넘음",
                    "execution_accounts",
                    "범위 밖",
                )),
                _ => None,
            };
            why.unwrap_or_else(|| blank::not_applicable("장부 원가가 0 이하라 bp 로 나눌 수 없음"))
        });
        out
    }
}

/// Adds `current` and `distance` to a candidate row (`runtime::candidate_row`).
pub fn decorate_candidate(row: &mut Value, display: Display<'_>) {
    let Some(instrument) = row
        .get("instrument_id")
        .and_then(Value::as_str)
        .map(str::to_string)
    else {
        return;
    };
    let current = display.mark(&instrument);
    let distance = display.distance(row);
    if let Value::Object(map) = row {
        map.insert("current".into(), current);
        map.insert("distance".into(), distance);
    }
}

/// Adds `valuation` to a position row (`runtime::position_row`).
pub fn decorate_position(row: &mut Value, display: Display<'_>) {
    let (Some(id), Some(instrument)) = (
        row.get("position_id")
            .and_then(Value::as_str)
            .map(str::to_string),
        row.get("instrument_id")
            .and_then(Value::as_str)
            .map(str::to_string),
    ) else {
        return;
    };
    if let Value::Object(map) = row {
        map.insert("valuation".into(), display.lot(&id, &instrument));
    }
}

// ── heartbeat and execution mode ─────────────────────────────────────────────

/// One deployment's heartbeat row as `ui.runtime_health.v1.heartbeats[]`.
pub fn heartbeat_json(state_dir: &str, heartbeat: Option<&Heartbeat>, now_ns: i64) -> Value {
    match heartbeat {
        None => json!({
            "state_dir": state_dir, "writer": null, "pid": null, "sequence": null,
            "execution_mode": null, "phase": null, "sent_at": null, "age_sec": null,
            "status": "MISSING",
            "blank_reason": "runtime_heartbeat 행 없음 — 러너가 이 폴더에서 기동된 적 없음",
        }),
        Some(h) => {
            let age = now_ns.saturating_sub(h.sent_at_ns);
            let stale = age > HEARTBEAT_STALE_AFTER_NS;
            json!({
                "state_dir": state_dir,
                "writer": h.writer,
                "pid": h.pid,
                "sequence": h.sequence,
                "execution_mode": h.execution_mode,
                "phase": h.phase,
                "sent_at": at_ns(h.sent_at_ns),
                "age_sec": seconds(age),
                "status": if stale { "STALE" } else { "LIVE" },
                "blank_reason": stale.then(|| format!(
                    "마지막 heartbeat {} — 기준 {}초 초과, 러너가 멈췄을 수 있음",
                    kst_text_or_raw(h.sent_at_ns.div_euclid(1_000)),
                    HEARTBEAT_STALE_AFTER_NS / 1_000_000_000
                )),
            })
        }
    }
}

/// `(mode, as_of, reason)`: the execution mode every configured deployment's
/// fresh heartbeat states, or why none is stated.
pub fn execution_mode(read: &RuntimeRead) -> (Option<String>, Option<i64>, Option<String>) {
    let now_ns = read.now_ns();
    let mut modes: BTreeMap<String, i64> = BTreeMap::new();
    let mut reasons = Vec::new();
    for deployment in &read.deployments {
        match deployment.facts.as_ref().map(|f| f.heartbeat.as_ref()) {
            None => reasons.push(
                deployment
                    .runtime
                    .reason
                    .clone()
                    .unwrap_or_else(|| "러너 기록을 읽지 못함".to_string()),
            ),
            Some(None) => reasons.push("러너 신호 없음 — 러너 기동 전".to_string()),
            Some(Some(h)) if now_ns.saturating_sub(h.sent_at_ns) > HEARTBEAT_STALE_AFTER_NS => {
                reasons.push(format!(
                    "러너 신호가 {} 이후 멈춤",
                    kst_text_or_raw(h.sent_at_ns.div_euclid(1_000))
                ));
            }
            Some(Some(h)) => {
                let at = modes
                    .entry(h.execution_mode.clone())
                    .or_insert(h.sent_at_ns);
                *at = (*at).max(h.sent_at_ns);
            }
        }
    }
    if !reasons.is_empty() {
        return (None, None, join(&reasons));
    }
    match modes.len() {
        0 => (None, None, Some("러너 배포 없음".to_string())),
        1 => modes
            .into_iter()
            .next()
            .map_or((None, None, None), |(mode, at)| {
                (Some(mode), Some(at), None)
            }),
        _ => (
            None,
            None,
            Some(format!(
                "배포마다 실행 모드가 다름 — {}",
                modes.keys().cloned().collect::<Vec<_>>().join(", ")
            )),
        ),
    }
}

// ── FX and the combined view ─────────────────────────────────────────────────

/// A decimal string (`"-1350.25"`) as `(raw, scale)`, exactly; `None` for
/// anything else (an exponent, a second point, no digit).
pub fn parse_decimal(text: &str) -> Option<(i128, u8)> {
    let (negative, digits) = match text.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, text),
    };
    let (whole, fraction) = digits.split_once('.').unwrap_or((digits, ""));
    if whole.is_empty() && fraction.is_empty() {
        return None;
    }
    if !whole
        .bytes()
        .chain(fraction.bytes())
        .all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let scale = u8::try_from(fraction.len()).ok().filter(|s| *s <= 18)?;
    let raw: i128 = format!("{whole}{fraction}").parse().ok()?;
    Some((if negative { -raw } else { raw }, scale))
}

/// `fx{pair, rate, as_of, status, source, use, blank_reason}` from the desk's
/// market strip (`ui.index_strip.v1` item `USDKRW`).
pub fn fx_from_strip(strip: &Value) -> Value {
    let item = strip
        .get("items")
        .and_then(Value::as_array)
        .and_then(|items| {
            items
                .iter()
                .find(|i| i.get("key").and_then(Value::as_str) == Some("USDKRW"))
        });
    let Some(item) = item else {
        return json!({
            "pair": "USD/KRW", "rate": null, "as_of": null, "status": "MISSING",
            "source": null, "use": "DISPLAY_ONLY",
            "blank_reason": "시장 띠에 USD/KRW 항목이 없음",
        });
    };
    let rate = item.get("value").and_then(|v| match v {
        Value::Number(n) => Some(n.to_string()),
        Value::String(s) => Some(s.clone()),
        _ => None,
    });
    let status = item
        .get("status")
        .and_then(Value::as_str)
        .unwrap_or("MISSING");
    let reason = if rate.is_none() {
        Some(
            item.get("blank_reason")
                .and_then(Value::as_str)
                .unwrap_or("USD/KRW 미수집")
                .to_string(),
        )
    } else if status == "STALE" {
        item.get("blank_reason")
            .and_then(Value::as_str)
            .map(|r| format!("환율 낡음 — {r}"))
    } else {
        None
    };
    json!({
        "pair": "USD/KRW",
        "rate": rate,
        "as_of": item.get("as_of").cloned().unwrap_or(Value::Null),
        "status": if rate.is_some() { status } else { "MISSING" },
        "source": item.get("source").cloned().unwrap_or(Value::Null),
        "use": "DISPLAY_ONLY",
        "blank_reason": reason,
    })
}

/// `combined{currency: KRW, kr_nav, us_nav, us_nav_krw, total, fx, status,
/// use, blank_reason}` — the KR and US accounts' NAVs ([`Display::account`]: the broker's
/// 총평가금액) added under `fx`, for display only.
pub fn combined(read: &RuntimeRead, fx: &Value, display: Display<'_>) -> Value {
    let mut reasons = Vec::new();
    let mut nav_stale = false;
    let mut nav = |market: &str, reasons: &mut Vec<String>| -> Option<String> {
        let (_, account) = match read.account_of(market) {
            Ok(found) => found,
            Err(reason) => {
                reasons.push(reason);
                return None;
            }
        };
        let valuation = display.account(&account.account_id);
        match valuation.get("nav_mark").and_then(Value::as_str) {
            Some(nav) => {
                if valuation.get("status").and_then(Value::as_str) == Some("STALE") {
                    nav_stale = true;
                    reasons.push(format!(
                        "{} 평가 낡음 — {}",
                        super::market_word(market),
                        valuation
                            .get("blank_reason")
                            .and_then(Value::as_str)
                            .unwrap_or("REASON_NOT_RECORDED: 계좌 평가 블록에 blank_reason 없음")
                    ));
                }
                Some(nav.to_string())
            }
            None => {
                // The NAV cell's own reason (the broker's), not the row's joined sentence.
                reasons.push(format!(
                    "{} 평가 NAV 없음 — {}",
                    super::market_word(market),
                    valuation
                        .get("nav_mark_blank_reason")
                        .and_then(|why| why.get("text"))
                        .and_then(Value::as_str)
                        .or_else(|| valuation.get("blank_reason").and_then(Value::as_str))
                        .unwrap_or("REASON_NOT_RECORDED: 계좌 평가 블록에 blank_reason 없음")
                ));
                None
            }
        }
    };
    let kr = nav("KR", &mut reasons);
    let us = nav("US", &mut reasons);
    let rate = fx.get("rate").and_then(Value::as_str).map(str::to_string);
    if rate.is_none() {
        reasons.push(format!(
            "USD/KRW 없음 — {}",
            fx.get("blank_reason")
                .and_then(Value::as_str)
                .unwrap_or("환율 원천 없음")
        ));
    }
    let computed = (|| {
        let (k, ks) = parse_decimal(kr.as_deref()?)?;
        let (u, us_scale) = parse_decimal(us.as_deref()?)?;
        let (r, rs) = parse_decimal(rate.as_deref()?)?;
        let converted_scale = us_scale.checked_add(rs)?;
        let converted = u.checked_mul(r)?;
        let scale = ks.max(converted_scale);
        let total = widen(k, ks, scale)?.checked_add(widen(converted, converted_scale, scale)?)?;
        Some((
            super::portfolio::decimal128(converted, converted_scale),
            super::portfolio::decimal128(total, scale),
        ))
    })();
    let fx_stale = fx.get("status").and_then(Value::as_str) == Some("STALE");
    if fx_stale && let Some(reason) = fx.get("blank_reason").and_then(Value::as_str) {
        reasons.push(reason.to_string());
    }
    json!({
        "currency": "KRW",
        "kr_nav": kr,
        "us_nav": us,
        "us_nav_krw": computed.as_ref().map(|(c, _)| c.clone()),
        "total": computed.as_ref().map(|(_, t)| t.clone()),
        "fx": fx,
        "status": if computed.is_none() { "MISSING" } else if fx_stale || nav_stale { "STALE" } else { "LIVE" },
        "use": "DISPLAY_ONLY",
        "note": "표시용 환산 — 국장·미장 자본은 독립이고 환율은 어떤 사이징에도 쓰지 않음",
        "blank_reason": join(&reasons),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mark(price: i64, stale: bool, at: i64) -> Mark {
        Mark {
            price: Price::new(price, 0).unwrap(),
            source: LIVE_QUOTE,
            as_of_ns: at,
            stale,
            why: stale.then(|| "낡은 시세".to_string()),
            session: None,
            venue: None,
        }
    }

    fn balance(rows: Value) -> Value {
        json!({"as_of_ns": 2_000, "source_tr": "VTTC8434R", "holdings": rows})
    }

    /// The broker's rows at the marks: Σ qty × mark, gross against the broker's 매입금액, the
    /// close fee from the schedule; a row with no live mark takes the broker's own newer price.
    #[test]
    fn holdings_are_the_brokers_rows_at_the_marks() {
        let rows = json!([
            {"symbol": "005930", "instrument_id": "KR:005930", "qty": 30, "price": "1010",
             "purchase_amount": "30000"},
            {"symbol": "000660", "qty": 10, "price": "2000", "purchase_amount": "21000"},
            {"symbol": "035720", "qty": 0, "price": "500", "purchase_amount": "0"},
        ]);
        let marks = |row: &crate::execution::BrokerHoldingFacts| match row.symbol.as_str() {
            "005930" => Ok(mark(1_020, false, 3_000)),
            _ => Err("수집기 실시간 시세에 이 종목 행 없음".to_string()),
        };
        let fees = stock_data::cost::KrCostModel::default_2026()
            .map(FeeSchedule::Kr)
            .map_err(|e| e.to_string());
        let h = holdings_figures(&balance(rows.clone()), &marks, &fees, 0).unwrap();
        assert_eq!((h.rows, h.live, h.stale), (2, 1, 1));
        // 30 × 1 020 + 10 × 2 000 (the broker's own price of the answer).
        assert_eq!(h.value, Ok(50_600));
        assert_eq!(h.gross, Ok(50_600 - 51_000));
        assert!(h.fees.as_ref().is_ok_and(|f| *f > 0), "{:?}", h.fees);
        assert!(
            h.stale_whys[0].contains("증권사 잔고 응답의 현재가"),
            "{:?}",
            h.stale_whys
        );
        // Each row the sums add up, at its own mark (the book `ui.portfolio_risk.v1` weighs).
        let each: Vec<_> = h
            .each
            .iter()
            .map(|r| {
                (
                    r.instrument_id.as_deref(),
                    r.symbol.as_str(),
                    r.qty,
                    r.marked.as_ref().ok().map(|(_, v)| *v),
                    r.marked.as_ref().ok().map(|(m, _)| m.source),
                )
            })
            .collect();
        assert_eq!(
            each,
            [
                (
                    Some("KR:005930"),
                    "005930",
                    30,
                    Some(30_600),
                    Some(LIVE_QUOTE)
                ),
                (None, "000660", 10, Some(20_000), Some(BROKER_BALANCE)),
            ]
        );
        // No fee schedule: value and gross stand, the fee says why.
        let none = Err("배포 설정 거부".to_string());
        let h = holdings_figures(&balance(rows), &marks, &none, 0).unwrap();
        assert_eq!(h.value, Ok(50_600));
        assert!(h.fees.unwrap_err().starts_with("청산 수수료 — "));
    }

    /// A row with no price anywhere blanks the sums with which row and why — never a partial sum.
    #[test]
    fn a_row_without_any_price_blanks_the_sums() {
        let rows = json!([{"symbol": "000660", "qty": 10, "purchase_amount": "21000"}]);
        let marks = |_: &crate::execution::BrokerHoldingFacts| Err("기준가 없음".to_string());
        let h = holdings_figures(&balance(rows), &marks, &Err("x".into()), 0).unwrap();
        let why = h.value.unwrap_err();
        assert!(why.contains("000660 — 기준가 없음"), "{why}");
        assert_eq!(h.each.len(), 1);
        assert!(h.each[0].marked.is_err());
        assert!(h.gross.is_err());
    }

    /// A fresh mark wins; a stale one gives way only to a newer broker answer.
    #[test]
    fn a_stale_mark_gives_way_to_a_newer_broker_price_only() {
        let broker = Some(Price::new(990, 0).unwrap());
        assert_eq!(
            holding_mark(Ok(mark(1_000, false, 1)), broker, Some(9))
                .unwrap()
                .source,
            LIVE_QUOTE
        );
        assert_eq!(
            holding_mark(Ok(mark(1_000, true, 1)), broker, Some(9))
                .unwrap()
                .source,
            BROKER_BALANCE
        );
        assert_eq!(
            holding_mark(Ok(mark(1_000, true, 10)), broker, Some(9))
                .unwrap()
                .source,
            LIVE_QUOTE
        );
        assert!(holding_mark(Err("없음".into()), None, Some(9)).is_err());
    }

    fn instant(text: &str) -> i64 {
        chrono::DateTime::parse_from_rfc3339(text)
            .unwrap()
            .timestamp_nanos_opt()
            .unwrap()
    }

    /// A scratch deployment for the broker-row marks: a state folder with no collector file and no
    /// sweep (neither quote source answers), the instrument map, and a lake whose last completed
    /// KR:005930 daily bar is 2026-10-26's (close 70 000, available 16:05 KST).
    fn broker_row_world(tag: &str) -> (std::path::PathBuf, RuntimeConfig, InstrumentMap) {
        let root = std::env::temp_dir().join(format!(
            "host-display-{tag}-{}-{}",
            std::process::id(),
            instant("2026-10-28T01:30:43+09:00")
        ));
        let _ = std::fs::remove_dir_all(&root);
        let state = root.join("state");
        std::fs::create_dir_all(&state).unwrap();
        let config_path = state.join("shadow_config.json");
        let doc = json!({
            "schema": "shadow_config.v1",
            "instruments": [
                {"instrument_id": "KR:005930", "venue_symbol": {"market": "KR", "symbol": "005930"}},
                {"instrument_id": "US:BRK.B", "venue_symbol": {"market": "US", "symbol": "BRK.B"}},
            ],
        });
        std::fs::write(&config_path, serde_json::to_vec(&doc).unwrap()).unwrap();
        let lake = root.join("data/lake/canonical");
        std::fs::create_dir_all(&lake).unwrap();
        let received = instant("2026-10-26T16:05:00+09:00");
        let close = 70_000;
        stock_stream::pipeline::LakeWriter::new(&lake, "fixture-display")
            .commit(&stock_stream::pipeline::CommitUnit {
                partition: "market=KR/tf=D1/period=2026-10".to_string(),
                rows: vec![stock_stream::pipeline::BarRow {
                    instrument_id: "005930".to_string(),
                    market: "KR".to_string(),
                    ts_ns: instant("2026-10-26T09:00:00+09:00"),
                    open: close - 500,
                    high: close + 1_000,
                    low: close - 1_500,
                    close,
                    price_scale: 0,
                    volume: 1_000,
                    turnover: Some(close * 1_000),
                    pit_available_at_ns: received,
                    quality: "HEALTHY".to_string(),
                    source_id: "krx_openapi".to_string(),
                    revision: 0,
                    ingested_at_ns: Some(received + 1_000_000_000),
                }],
                source_revisions: vec!["id-scheme:raw".to_string()],
            })
            .unwrap();
        let config = RuntimeConfig {
            state_dirs: vec![state],
            shadow_configs: vec![config_path.clone()],
        };
        let instruments = InstrumentMap::load(&[config_path]);
        (root, config, instruments)
    }

    /// 2026-10-28 (US session, 01:30 KST): a held row is marked by the broker's 현재가 on the
    /// account's holding row — fresh = `BROKER_ROW` live; past the 30 s tolerance but newer than
    /// the daily close = still the row, `STALE`, said so; older than the close, no row, or a row
    /// with no positive price = the chain as before (the lake's close, never 0).
    #[test]
    fn a_held_row_is_marked_by_the_brokers_row_before_the_daily_close() {
        let (root, config, instruments) = broker_row_world("broker-row");
        let reads = InstrumentReads::new(&root);
        let now = instant("2026-10-28T01:30:43+09:00");
        let row = |symbol: &str, id: Option<&str>, price: &str| {
            json!({"symbol": symbol, "instrument_id": id, "qty": 3, "price": price,
                   "purchase_amount": "210000"})
        };
        let mark = |rows: Option<(&str, i64, Vec<Value>)>, instrument: &str| {
            Book::new(&config, &instruments, Some(&reads), now)
                .with_broker_rows(rows.map(|(market, at, rows)| BrokerRows::new(market, at, &rows)))
                .mark_of(instrument)
        };
        let kr = |at: i64, rows: Vec<Value>| Some(("KR", at, rows));

        // Fresh (2 s): the broker's row, live.
        let fresh = mark(
            kr(
                now - 2_000_000_000,
                vec![row("005930", Some("KR:005930"), "70100")],
            ),
            "KR:005930",
        )
        .unwrap();
        assert_eq!(
            (fresh.source, price_text(fresh.price), fresh.stale),
            (BROKER_ROW, "70100".to_string(), false)
        );
        assert_eq!(fresh.as_of_ns, now - 2_000_000_000);
        assert!(fresh.why.is_none(), "{fresh:?}");

        // Without the rows the same book reads the 10-26 close (the close the stale row beats).
        let close = mark(None, "KR:005930").unwrap();
        assert_eq!(
            (close.source, price_text(close.price), close.stale),
            (D1_CLOSE, "70000".to_string(), true)
        );

        // Five minutes old: past the tolerance, newer than the close — the row, stale, its why.
        let stale = mark(
            kr(
                now - 300_000_000_000,
                vec![row("005930", Some("KR:005930"), "70100")],
            ),
            "KR:005930",
        )
        .unwrap();
        assert_eq!(
            (stale.source, price_text(stale.price), stale.stale),
            (BROKER_ROW, "70100".to_string(), true)
        );
        let why = stale.why.clone().unwrap_or_default();
        assert!(
            why.starts_with("증권사 잔고 현재가 기준(") && why.ends_with("초를 넘은 값"),
            "{why}"
        );

        // A broker answer older than the close: the close is newer and wins.
        let older = mark(
            kr(
                instant("2026-10-26T12:00:00+09:00"),
                vec![row("005930", Some("KR:005930"), "69000")],
            ),
            "KR:005930",
        )
        .unwrap();
        assert_eq!((older.source, older.stale), (D1_CLOSE, true));
        assert!(
            older
                .why
                .as_deref()
                .is_some_and(|w| w.contains("시세 스윕 · 증권사 잔고 현재가에 허용 ")),
            "{older:?}"
        );

        // No row of the symbol, or a row without a positive price: the chain as before.
        for rows in [
            vec![row("000660", Some("KR:000660"), "200000")],
            vec![row("005930", Some("KR:005930"), "0")],
            vec![json!({"symbol": "005930", "qty": 3})],
        ] {
            let found = mark(kr(now - 2_000_000_000, rows), "KR:005930").unwrap();
            assert_eq!(
                (found.source, price_text(found.price)),
                (D1_CLOSE, "70000".to_string())
            );
        }
        // Another market's rows never mark this one.
        let other = mark(
            Some((
                "US",
                now - 2_000_000_000,
                vec![row("005930", None, "70100")],
            )),
            "KR:005930",
        )
        .unwrap();
        assert_eq!(other.source, D1_CLOSE);

        // KIS spells a US class share `BRK/B`, the master `BRK.B`: the same row.
        let class = mark(
            Some((
                "US",
                now - 2_000_000_000,
                vec![row("BRK/B", None, "471.25")],
            )),
            "US:BRK.B",
        )
        .unwrap();
        assert_eq!(
            (class.source, price_text(class.price), class.stale),
            (BROKER_ROW, "471.25".to_string(), false)
        );
        // No row and no close: no mark, and the reason names the broker's answer too.
        let none = mark(Some(("US", now - 2_000_000_000, Vec::new())), "US:BRK.B").unwrap_err();
        assert!(
            none.contains("증권사 잔고 응답에 이 종목 행 없음"),
            "{none}"
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    /// 2026-10-28 (정민님 "주간거래 시세도 반영해"): in the KIS day market the broker's US row is
    /// seconds old by its answer but its 현재가 is the 20:00 ET last, so the collector's day-market
    /// quote of a held lot outranks it whatever the instants — fresh by its receipt (the venue's
    /// own time, the mark's `as_of`, may be older than the tolerance), its session and exchange
    /// carried to the cell. In the regular session the newest still wins; a day-market quote past
    /// the tolerance gives way to the fresh row.
    #[test]
    fn a_held_us_lot_is_marked_by_the_day_market_quote_over_the_brokers_newer_row() {
        use stock_stream::live::DisplaySession;
        use stock_stream::live::fetch::QuoteFacts;
        use stock_stream::live::store::{LiveQuote, LiveStore, QuoteSource};
        let (root, config, instruments) = broker_row_world("day-market");
        let reads = InstrumentReads::new(&root);
        let now = instant("2026-10-28T11:30:00+09:00");
        let mut store = LiveStore::open(&config.state_dirs[0]).unwrap();
        let mut put = |session: DisplaySession, venue: &str, received: i64| {
            let quote = LiveQuote {
                market: MarketId::Us,
                symbol: "BRK.B".to_string(),
                session: Some(session),
                venue: venue.to_string(),
                source: QuoteSource::KisRest,
                price_scale: 4,
                facts: QuoteFacts {
                    price: Some(4_752_500),
                    // The venue's stated time: 90 s ago (a thin day-market name).
                    quoted_at_ns: Some(now - 90_000_000_000),
                    ..QuoteFacts::default()
                },
                price_received_ns: Some(received),
                book_received_ns: None,
            };
            store.write(None, Some(&quote), &[]).unwrap();
        };
        let book = || {
            Book::new(&config, &instruments, Some(&reads), now).with_broker_rows(Some(
                BrokerRows::new(
                    "US",
                    now - 2_000_000_000,
                    &[json!({"symbol": "BRK/B", "qty": 3, "price": "471.25",
                             "purchase_amount": "1400"})],
                ),
            ))
        };

        // Day market, received 10 s ago, the broker's row 2 s old: the quote.
        put(DisplaySession::Day, "BAY", now - 10_000_000_000);
        let held = book();
        let day = held.mark_of("US:BRK.B").unwrap();
        assert_eq!(
            (day.source, day.price, day.stale),
            (LIVE_QUOTE, Price::new(4_752_500, 4).unwrap(), false)
        );
        assert_eq!(day.as_of_ns, now - 90_000_000_000, "dated by the venue");
        assert_eq!(
            (day.session, day.venue.as_deref()),
            (Some("DAY"), Some("BAY"))
        );
        assert_eq!(source_text(&day), "수집기 주간 거래 체결가(BAY)");
        let cell = held.display().mark("US:BRK.B");
        assert_eq!(
            (
                cell["source"].as_str(),
                cell["session"].as_str(),
                cell["venue"].as_str()
            ),
            (Some(LIVE_QUOTE), Some("DAY"), Some("BAY"))
        );
        assert_eq!(cell["status"], "LIVE");

        // The pre-market (row behaviour unmeasured): the same rule.
        put(DisplaySession::Pre, "NYS", now - 10_000_000_000);
        let pre = book().mark_of("US:BRK.B").unwrap();
        assert_eq!((pre.source, pre.session), (LIVE_QUOTE, Some("PRE")));

        // The regular session: the newest wins — the broker's row, 8 s newer.
        put(DisplaySession::Regular, "NYS", now - 10_000_000_000);
        let regular = book().mark_of("US:BRK.B").unwrap();
        assert_eq!(
            (regular.source, regular.price, regular.session),
            (BROKER_ROW, Price::new(47_125, 2).unwrap(), None)
        );

        // A day-market quote received 40 s ago (past the 30 s tolerance): the fresh row.
        put(DisplaySession::Day, "BAY", now - 40_000_000_000);
        let lapsed = book().mark_of("US:BRK.B").unwrap();
        assert_eq!((lapsed.source, lapsed.stale), (BROKER_ROW, false));

        drop(store);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// [`broker_row_world`] whose deployment names the collector's lake for the runner's book
    /// (`runner.quotes`, 16 buckets) and the HOT stream's `S1` prints of `005930` on 2026-10-27
    /// committed there: `(interval start, close, quality)` each, knowable a second after its start.
    fn hot_world(
        tag: &str,
        prints: &[(i64, i64, &str)],
    ) -> (std::path::PathBuf, RuntimeConfig, InstrumentMap) {
        let (root, config, _) = broker_row_world(tag);
        let lake = root.join("data/lake/canonical");
        let path = config.shadow_configs[0].clone();
        let doc = json!({
            "schema": "shadow_config.v1",
            "instruments": [
                {"instrument_id": "KR:005930", "venue_symbol": {"market": "KR", "symbol": "005930"}},
                {"instrument_id": "US:BRK.B", "venue_symbol": {"market": "US", "symbol": "BRK.B"}},
            ],
            "runner": {"quotes": {"source": "LAKE", "lake_root": lake.display().to_string(),
                                  "buckets": 16}},
        });
        std::fs::write(&path, serde_json::to_vec(&doc).unwrap()).unwrap();
        if prints.is_empty() {
            return (root, config, InstrumentMap::load(&[path]));
        }
        commit_hot(&lake, prints);
        let instruments = InstrumentMap::load(&[path]);
        (root, config, instruments)
    }

    /// The `S1` partition of `005930` on 2026-10-27 that [`hot_world`] commits to.
    fn hot_partition() -> String {
        stock_stream::quotes::quotes_partition(MarketId::Kr, "2026-10-27", "005930", 16).unwrap()
    }

    /// Commits `prints` (`(interval start, close, quality)`, each knowable a second after its
    /// start) into [`hot_partition`] of `lake`, merged with what it holds: one new generation.
    fn commit_hot(lake: &std::path::Path, prints: &[(i64, i64, &str)]) {
        use stock_stream::pipeline::{BarRow, CommitUnit, LakeWriter, SOURCE_ID};
        let second = 1_000_000_000;
        LakeWriter::new(lake, "fixture-hot")
            .commit(&CommitUnit {
                partition: hot_partition(),
                rows: prints
                    .iter()
                    .map(|(ts, close, quality)| BarRow {
                        instrument_id: "005930".to_string(),
                        market: "KR".to_string(),
                        ts_ns: *ts,
                        open: *close,
                        high: *close,
                        low: *close,
                        close: *close,
                        price_scale: 0,
                        volume: 10,
                        turnover: None,
                        pit_available_at_ns: ts + second,
                        quality: (*quality).to_string(),
                        source_id: SOURCE_ID.to_string(),
                        revision: 0,
                        ingested_at_ns: Some(ts + second),
                    })
                    .collect(),
                source_revisions: vec!["id-scheme:raw".to_string()],
            })
            .unwrap();
    }

    /// 2026-10-28 (정민님 "보유 종목들 시세 실시간 스트림은 가능하잖아"): a held lot is marked by
    /// the collector's HOT stream print (`TRADE`, the close of its newest committed `S1` bar, dated
    /// at the bar's end) when that is the newest fresh observation — over an older broker row; a
    /// print past the tolerance gives way to the fresh row; a `DEGRADED` print is not an
    /// observation (the newest `HEALTHY` one is); and a symbol the account does not hold never
    /// reads the stream (its mark is the chain without it).
    #[test]
    fn a_held_lot_is_marked_by_a_fresh_hot_stream_print_over_an_older_broker_row() {
        let now = instant("2026-10-27T10:00:00+09:00");
        let second = 1_000_000_000;
        let held_row = |at: i64| {
            Some(BrokerRows::new(
                "KR",
                at,
                &[
                    json!({"symbol": "005930", "instrument_id": "KR:005930", "qty": 3,
                         "price": "70100", "purchase_amount": "210000"}),
                ],
            ))
        };

        // The print ended 2 s ago (70 500), the broker's row is 10 s old (70 100): the print.
        let (root, config, instruments) = hot_world(
            "hot-fresh",
            &[
                (now - 63 * second, 70_300, "HEALTHY"),
                (now - 3 * second, 70_500, "HEALTHY"),
            ],
        );
        let reads = InstrumentReads::new(&root);
        let book = Book::new(&config, &instruments, Some(&reads), now)
            .with_broker_rows(held_row(now - 10 * second));
        let fresh = book.mark_of("KR:005930").unwrap();
        assert_eq!(
            (
                fresh.source,
                price_text(fresh.price),
                fresh.stale,
                fresh.as_of_ns
            ),
            (TRADE, "70500".to_string(), false, now - 2 * second)
        );
        assert_eq!(source_text(&fresh), "수집기 실시간 체결(1초 봉)");
        assert_eq!(book.display().mark("KR:005930")["source"], TRADE);
        // The broker's row newer than the print (both fresh): the row — the newest fresh wins.
        let newer_row = Book::new(&config, &instruments, Some(&reads), now)
            .with_broker_rows(held_row(now - second))
            .mark_of("KR:005930")
            .unwrap();
        assert_eq!((newer_row.source, newer_row.stale), (BROKER_ROW, false));
        // Not held (no broker row of the symbol): the stream is not read — the daily close.
        let unheld = Book::new(&config, &instruments, Some(&reads), now)
            .with_broker_rows(Some(BrokerRows::new("KR", now - second, &[])))
            .mark_of("KR:005930")
            .unwrap();
        assert_eq!(unheld.source, D1_CLOSE);
        assert!(
            !unheld
                .why
                .clone()
                .unwrap_or_default()
                .contains("체결 스트림"),
            "{unheld:?}"
        );
        let _ = std::fs::remove_dir_all(&root);

        // The newest print ended 60 s ago (past the 30 s tolerance), the row is 2 s old: the row.
        let (root, config, instruments) =
            hot_world("hot-stale", &[(now - 61 * second, 70_500, "HEALTHY")]);
        let reads = InstrumentReads::new(&root);
        let stale = Book::new(&config, &instruments, Some(&reads), now)
            .with_broker_rows(held_row(now - 2 * second))
            .mark_of("KR:005930")
            .unwrap();
        assert_eq!(
            (stale.source, price_text(stale.price), stale.stale),
            (BROKER_ROW, "70100".to_string(), false)
        );
        // With no row price either fresh, the newest of them stands, stale: the print.
        let both_old = Book::new(&config, &instruments, Some(&reads), now)
            .with_broker_rows(held_row(now - 300 * second))
            .mark_of("KR:005930")
            .unwrap();
        assert_eq!((both_old.source, both_old.stale), (TRADE, true));
        let _ = std::fs::remove_dir_all(&root);

        // The newest print DEGRADED: the HEALTHY one before it is the observation.
        let (root, config, instruments) = hot_world(
            "hot-degraded",
            &[
                (now - 6 * second, 70_200, "HEALTHY"),
                (now - 3 * second, 70_900, "DEGRADED"),
            ],
        );
        let reads = InstrumentReads::new(&root);
        let degraded = Book::new(&config, &instruments, Some(&reads), now)
            .with_broker_rows(held_row(now - 20 * second))
            .mark_of("KR:005930")
            .unwrap();
        assert_eq!(
            (
                degraded.source,
                price_text(degraded.price),
                degraded.as_of_ns
            ),
            (TRADE, "70200".to_string(), now - 5 * second)
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A held symbol with no print today and a broker row past the tolerance: the stream says it had
    /// none, and the stale mark's sentence names it among the sources consulted.
    #[test]
    fn a_held_lot_without_a_print_says_the_stream_had_none() {
        let now = instant("2026-10-27T10:00:00+09:00");
        let (root, config, instruments) = hot_world("hot-none", &[]);
        let reads = InstrumentReads::new(&root);
        let mark = Book::new(&config, &instruments, Some(&reads), now)
            .with_broker_rows(Some(BrokerRows::new(
                "KR",
                instant("2026-10-26T12:00:00+09:00"),
                &[
                    json!({"symbol": "005930", "instrument_id": "KR:005930", "qty": 3,
                         "price": "69000", "purchase_amount": "210000"}),
                ],
            )))
            .mark_of("KR:005930")
            .unwrap();
        assert_eq!((mark.source, mark.stale), (D1_CLOSE, true));
        let why = mark.why.unwrap_or_default();
        assert!(
            why.contains(
                "수집기 실시간 시세 · 수집기 체결 스트림 · 시세 스윕 · 증권사 잔고 현재가에 허용 "
            ),
            "{why}"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// 2026-10-29 (the holdings page 15 s): a held symbol's print is read once per committed
    /// generation of its partition, not once per answer. A new commit is read afresh; a second
    /// answer over the same generation is marked by the kept print without reading the partition
    /// (its data files are gone here, so a read would fail); and an instant before every row of
    /// the generation is knowable is never answered from the kept print.
    #[test]
    fn a_held_symbols_print_is_read_once_per_committed_generation() {
        let now = instant("2026-10-27T10:00:00+09:00");
        let second = 1_000_000_000;
        let (root, config, instruments) =
            hot_world("hot-kept", &[(now - 4 * second, 70_300, "HEALTHY")]);
        let reads = InstrumentReads::new(&root);
        let mark = |at: i64| {
            let book = Book::new(&config, &instruments, Some(&reads), at).with_broker_rows(Some(
                BrokerRows::new(
                    "KR",
                    now - 20 * second,
                    &[
                        json!({"symbol": "005930", "instrument_id": "KR:005930", "qty": 3,
                             "price": "70100", "purchase_amount": "210000"}),
                    ],
                ),
            ));
            let mark = book.mark_of("KR:005930").unwrap();
            (mark, book.source_reads()["trade"]["kept"].clone())
        };
        // `(source, price, as of, whether the kept print answered)`.
        let seen = |(mark, kept): (Mark, Value)| {
            (mark.source, price_text(mark.price), mark.as_of_ns, kept)
        };
        assert_eq!(
            seen(mark(now)),
            (TRADE, "70300".to_string(), now - 3 * second, json!(0))
        );
        // The same generation again: the kept print, no read.
        assert_eq!(
            seen(mark(now)),
            (TRADE, "70300".to_string(), now - 3 * second, json!(1))
        );

        // A new commit is a new generation: read afresh.
        let lake = root.join("data/lake/canonical");
        commit_hot(&lake, &[(now - 2 * second, 70_500, "HEALTHY")]);
        assert_eq!(
            seen(mark(now)),
            (TRADE, "70500".to_string(), now - second, json!(0))
        );

        // The generation's data files gone (a read of them fails): the kept print answers.
        let dir = stock_lake::layout::partition_dir(
            &lake,
            stock_stream::pipeline::BARS_DATASET,
            &hot_partition(),
        )
        .unwrap();
        for entry in std::fs::read_dir(&dir).unwrap().flatten() {
            if entry.file_name().to_string_lossy().starts_with("gen-") {
                std::fs::remove_dir_all(entry.path()).unwrap();
            }
        }
        assert_eq!(
            seen(mark(now)),
            (TRADE, "70500".to_string(), now - second, json!(1))
        );

        // Before the newest print is knowable the kept one is not the answer: the partition is
        // read, its files do not read, the stream adds no mark — the broker's row stands.
        let (early, _) = mark(now - second - 1);
        assert_eq!((early.source, early.stale), (BROKER_ROW, false));
        let _ = std::fs::remove_dir_all(&root);
    }
}
