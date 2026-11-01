//! `ui.runtime_live_book.v1` — `/api/v1/runtime/live-book?account=`, read on request
//! (`plan/impl/STAGE-BOUNDARIES.md` §9-6 ②③⑤: the auto page's book of one live account).
//!
//! One account the deployment declares live (`shadow_config.v1` `live`,
//! [`LiveVenueDecl`](crate::live_config::LiveVenueDecl)), from
//! the producers that state it, each as it states itself:
//!
//! | side | source | read for |
//! |---|---|---|
//! | the runner's book | the deployment's `runtime.sqlite`: `execution_accounts`, the open lots, `execution_lot_events` replayed by the runtime's own ledger rebuild, the runner's valuation | holdings by lot, each lot's economic book (`AUTO_LIVE` · `MANUAL_LIVE` · …, fixed by its opening allocation) and whether a person acted on an auto lot, realized P&L net of fees, unrealized P&L after close fees |
//! | the live execd's book | `<state_dir>/live-execd/execution.sqlite`: `orders`, `fills`, `execution_reconcile`, `toss_backup_stops` | orders, fills and their booked fees, its own unresolved reconcile against Toss, the broker-side backup stops |
//! | Toss | the broker view's store `data/state/toss_account.sqlite`: `snapshot_latest`, `orders` (read-only, its own credential) | what Toss holds, and what it states of each of our orders: status, filled, commission, tax |
//! | the live execd's status | `live-execd/live_venue_status.json` | the backup-stop outcomes, newest first |
//!
//! # Agreement — the desk compares, never picks
//!
//! - **The account** first (lead 2026-10-15): the broker view states the fingerprint of the Toss
//!   account its snapshot was read from (`meta.account_fingerprint`), the live execd the one its
//!   venue resolved (`live_venue_status.json` `account_fingerprint`), both
//!   `stock_broker_toss::model::account_fingerprint`. Different = `ACCOUNT_MISMATCH`, stated above
//!   everything, and no holding or order is compared (each `NOT_COMPARED` with that reason) — two
//!   accounts' rows would all read as disagreements. Either side without one = `NOT_COMPARED` with
//!   why; the rows are compared as before.
//! - **Holdings**, per symbol: the runner's open lots of this account against Toss's position of
//!   the same symbol (the deployment's venue symbol, the one the live venue trades under) in the
//!   account's market — `MATCH`, `QTY_DIFFERS`, `BOOK_ONLY`, `BROKER_ONLY`, or `NOT_COMPARED` with
//!   why: the snapshot is absent, unreadable or past its 300 s freshness, or a lot or fill of the
//!   symbol changed after Toss was observed. A Toss position is the whole Toss account's — 정민님's
//!   own Toss trades included — so `BROKER_ONLY` and `QTY_DIFFERS` are facts to look at, not a
//!   verdict: the live execd's own unresolved reconcile rows of the symbol stand beside them.
//! - **Orders**: an execd order Toss named (`toss:<orderId>`) against the broker view's row of
//!   that id — `MATCH`, `OPEN_DIFFERS` (one side still working, the other ended), `FILLED_DIFFERS`,
//!   `BROKER_MISSING`; `NO_BROKER_ID` before Toss named it; `NOT_COMPARED` when the broker view's
//!   last whole order read is older than the order's last change. Each order carries execd's booked
//!   fee (the declared fee schedule, `toss_venue` "Fill identity") beside Toss's commission and tax,
//!   and whether they differ once both sides state the same filled quantity.
//! - **Toss-only orders**: the newest orders in the account's currency whose id no order of the
//!   live execd names — placed in the Toss app, or one of ours whose answer was lost (the execd's
//!   `UNKNOWN_RECOVERY` orders are listed among the working ones).
//!
//! # P&L
//!
//! The account's P&L is the runner's, as it states it: `execution_accounts` realized (net of the
//! fees `LotLedger` released) and fees, its valuation's unrealized after close fees, all at the
//! declared fee schedule, which is named. Toss's per-holding P&L is shown on the holding as Toss
//! states it. Toss's realized FIFO is the whole Toss account's (the 계좌 page) and mixes trades
//! placed outside this account, so it is a named gap here — never split or recomputed.
//!
//! Nothing here sizes, scores or judges a trade.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;

use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Map, Value, json};
use stock_broker_view::store::{ACCOUNT_FINGERPRINT_KEY, ORDERS_PULLED_KEY, Reader, StoreError};
use stock_domain::sqlite::{EXECUTION_SCHEMA_VERSION, RUNTIME_SCHEMA_VERSION};

use super::display::{Book, Display};
use super::live::{backup_outcomes, live_file, source as status_source};
use super::paper::{StatusFile, divergence};
use super::portfolio::{self, LotView};
use super::read::{self, InstrumentMap};
use super::{
    Answer, Refused, RuntimeConfig, RuntimeRead, account_json, at_ns, at_value, fill_row, gap,
    named, sql_refused,
};
use crate::deploy::LIVE_EXECD_STATE_DIR;
use crate::execution::toss_venue::toss_order_id;
use crate::legacy_import::SourceStatus;
use crate::legacy_import::py::{kst_text, rfc3339_micros};
use crate::surface_http::account_toss::{self, Dec, STALE_AFTER_SEC};
use crate::surface_http::blank::{not_applicable, reason_nulls, unjudgeable};
use crate::surface_http::briefing::NameIndex;
use crate::surface_http::envelope::SourceFile;

/// `/api/v1/runtime/live-book`.
pub const RUNTIME_LIVE_BOOK: &str = "ui.runtime_live_book.v1";

/// Ended orders published after every working one, newest first.
const ENDED_ORDERS_CAP: usize = 100;
/// Fills published, newest first.
const FILLS_CAP: usize = 100;
/// The broker view's newest orders read for the Toss-only list.
const BROKER_RECENT: usize = 200;
/// Toss-only orders published, newest first.
const BROKER_ONLY_CAP: usize = 50;

/// The execd order states that may still work at Toss.
const WORKING: [&str; 7] = [
    "INTENT",
    "PREFLIGHT",
    "SUBMITTED",
    "ACK",
    "PARTIAL",
    "PENDING_CANCEL",
    "UNKNOWN_RECOVERY",
];

const ORDER_COLUMNS: &str = "order_id, broker_order_id, intent_id, instrument_id, side, order_kind, qty_raw, qty_scale, \
     filled_qty_raw, limit_price_raw, price_scale, state, submitted_at_ns, updated_at_ns";

const LOT_SOURCE: &str = "runtime.sqlite execution_lot_events";
const EXEC_SOURCE: &str = "live-execd/execution.sqlite";

// ── the live execd's book ───────────────────────────────────────────────────

/// One `orders` row of the live execd.
struct ExecOrder {
    order_id: String,
    broker_order_id: Option<String>,
    intent_id: String,
    instrument_id: String,
    side: String,
    kind: String,
    qty: String,
    filled: String,
    limit_price: Option<String>,
    state: String,
    submitted_at_ns: Option<i64>,
    updated_at_ns: i64,
}

fn exec_order(r: &rusqlite::Row<'_>) -> rusqlite::Result<ExecOrder> {
    let qty_scale: i64 = r.get(7)?;
    let price_scale: i64 = r.get(10)?;
    Ok(ExecOrder {
        order_id: r.get(0)?,
        broker_order_id: r.get(1)?,
        intent_id: r.get(2)?,
        instrument_id: r.get(3)?,
        side: r.get(4)?,
        kind: r.get(5)?,
        qty: read::decimal(r.get(6)?, qty_scale),
        filled: read::decimal(r.get(8)?, qty_scale),
        limit_price: r
            .get::<_, Option<i64>>(9)?
            .map(|raw| read::decimal(raw, price_scale)),
        state: r.get(11)?,
        submitted_at_ns: r.get(12)?,
        updated_at_ns: r.get(13)?,
    })
}

/// One `toss_backup_stops` row.
struct StopRow {
    symbol: String,
    instrument_id: String,
    state: String,
    conditional_id: Option<String>,
    qty: String,
    trigger: String,
    expire_date: String,
    sent_at_ns: i64,
    updated_at_ns: i64,
}

/// What this model reads of the live execd's book, from one read transaction.
struct ExecBook {
    working: Vec<ExecOrder>,
    ended: Vec<ExecOrder>,
    ended_more: bool,
    /// `order_id → Σ booked fee` of the listed orders that have fills.
    fees: HashMap<String, Option<Dec>>,
    fills: Vec<read::Fill>,
    fills_more: bool,
    /// `instrument_id → the account's latest fill`, ns.
    last_fill_ns: HashMap<String, i64>,
    /// The account's unresolved, non-`MATCHED` reconcile rows (`paper::divergence`).
    divergence: Vec<Value>,
    stops: Vec<StopRow>,
    /// Every Toss order id this execd named, of any account.
    ours: BTreeSet<String>,
}

fn read_book(
    conn: &Connection,
    account_id: &str,
    instruments: &InstrumentMap,
    names: &NameIndex,
) -> rusqlite::Result<ExecBook> {
    let working_states = WORKING
        .iter()
        .map(|s| format!("'{s}'"))
        .collect::<Vec<_>>()
        .join(", ");
    let working: Vec<ExecOrder> = {
        let mut stmt = conn.prepare(&format!(
            "SELECT {ORDER_COLUMNS} FROM orders WHERE account_id = ?1 AND state IN ({working_states}) \
             ORDER BY updated_at_ns DESC, order_id"
        ))?;
        stmt.query_map(params![account_id], exec_order)?
            .collect::<rusqlite::Result<_>>()?
    };
    let mut ended: Vec<ExecOrder> = {
        let mut stmt = conn.prepare(&format!(
            "SELECT {ORDER_COLUMNS} FROM orders WHERE account_id = ?1 AND state NOT IN ({working_states}) \
             ORDER BY updated_at_ns DESC, order_id LIMIT {}",
            ENDED_ORDERS_CAP + 1
        ))?;
        stmt.query_map(params![account_id], exec_order)?
            .collect::<rusqlite::Result<_>>()?
    };
    let ended_more = ended.len() > ENDED_ORDERS_CAP;
    ended.truncate(ENDED_ORDERS_CAP);
    let mut fees = HashMap::new();
    {
        let mut stmt = conn.prepare("SELECT fee_raw, fee_scale FROM fills WHERE order_id = ?1")?;
        for order in working.iter().chain(&ended) {
            let rows: Vec<(i64, i64)> = stmt
                .query_map(params![order.order_id], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<rusqlite::Result<_>>()?;
            if rows.is_empty() {
                continue;
            }
            let sum = rows.iter().try_fold(Dec::ZERO, |sum, (raw, scale)| {
                Dec::parse(&read::decimal(*raw, *scale)).and_then(|fee| sum.checked_add(fee))
            });
            fees.insert(order.order_id.clone(), sum);
        }
    }
    let mut fills = read::account_fills(conn, account_id, FILLS_CAP + 1)?;
    let fills_more = fills.len() > FILLS_CAP;
    fills.truncate(FILLS_CAP);
    let last_fill_ns: HashMap<String, i64> = {
        let mut stmt = conn.prepare(
            "SELECT instrument_id, max(occurred_at_ns) FROM fills WHERE account_id = ?1 GROUP BY instrument_id",
        )?;
        stmt.query_map(params![account_id], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?
    };
    let divergence = divergence(conn, account_id, instruments, names)?;
    let stops: Vec<StopRow> = {
        let mut stmt = conn.prepare(
            "SELECT symbol, instrument_id, state, conditional_id, qty_raw, qty_scale, trigger_raw, trigger_scale, \
             expire_date, sent_at_ns, updated_at_ns FROM toss_backup_stops WHERE account_id = ?1 ORDER BY symbol",
        )?;
        stmt.query_map(params![account_id], |r| {
            Ok(StopRow {
                symbol: r.get(0)?,
                instrument_id: r.get(1)?,
                state: r.get(2)?,
                conditional_id: r.get(3)?,
                qty: read::decimal(r.get(4)?, r.get(5)?),
                trigger: read::decimal(r.get(6)?, r.get(7)?),
                expire_date: r.get(8)?,
                sent_at_ns: r.get(9)?,
                updated_at_ns: r.get(10)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?
    };
    let ours: BTreeSet<String> = {
        let mut stmt =
            conn.prepare("SELECT broker_order_id FROM orders WHERE broker_order_id IS NOT NULL")?;
        stmt.query_map([], |r| r.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?
            .iter()
            .filter_map(|id| toss_order_id(id).map(str::to_string))
            .collect()
    };
    Ok(ExecBook {
        working,
        ended,
        ended_more,
        fees,
        fills,
        fills_more,
        last_fill_ns,
        divergence,
        stops,
        ours,
    })
}

// ── Toss (the broker view's store) ──────────────────────────────────────────

/// What this model reads of the broker view's store, from one read transaction.
struct TossRead {
    /// The latest snapshot document, or why there is none.
    snapshot: Result<Value, String>,
    /// The last whole order-history read, µs (`ORDERS_PULLED_KEY`).
    pulled_us: Option<i64>,
    /// `order_id → toss_order.v1` of the asked ids the store holds.
    orders: HashMap<String, Value>,
    /// The newest orders, `(order_id, toss_order.v1)`, newest first.
    recent: Vec<(String, Value)>,
    /// Why the store as a whole was not read (`None` when it was).
    unread: Option<String>,
    /// The Toss account the snapshot was read from (`ACCOUNT_FINGERPRINT_KEY`).
    account_fingerprint: Option<String>,
    file: SourceFile,
    defects: Vec<Value>,
}

/// `(snapshot (doc, written µs), orders pulled, account fingerprint, asked orders, newest orders)`
/// as stored text.
type TossRaw = (
    Option<(String, i64)>,
    Option<String>,
    Option<String>,
    Vec<(String, String)>,
    Vec<(String, String)>,
);

fn toss_read(root: &Path, ids: &[String]) -> TossRead {
    let path = root.join(account_toss::STORE_REL);
    let shown = path.display().to_string();
    let failed = |status: SourceStatus, why: String| TossRead {
        snapshot: Err(why.clone()),
        pulled_us: None,
        orders: HashMap::new(),
        recent: Vec::new(),
        unread: Some(why.clone()),
        account_fingerprint: None,
        file: SourceFile {
            name: "toss_account_store",
            path: shown.clone(),
            mtime: None,
            status,
            blank_reason: Some(why),
        },
        defects: Vec::new(),
    };
    let mut reader = match Reader::open(&path) {
        Ok(Some(reader)) => reader,
        Ok(None) => {
            return failed(
                SourceStatus::Missing,
                "토스 계좌 저장소 없음 — 토스 계좌 서비스(브로커 뷰)가 아직 쓰지 않음".to_string(),
            );
        }
        Err(error) => {
            return failed(
                SourceStatus::Unreadable,
                format!("토스 계좌 저장소를 읽지 못함 — {error}"),
            );
        }
    };
    let raw = reader.within(|conn| -> Result<TossRaw, StoreError> {
        let snapshot: Option<(String, i64)> = conn
            .query_row(
                "SELECT doc, written_at_us FROM snapshot_latest WHERE id = 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let pulled: Option<String> = conn
            .query_row(
                "SELECT value FROM meta WHERE key = ?1",
                params![ORDERS_PULLED_KEY],
                |r| r.get(0),
            )
            .optional()?;
        let fingerprint: Option<String> = conn
            .query_row(
                "SELECT value FROM meta WHERE key = ?1",
                params![ACCOUNT_FINGERPRINT_KEY],
                |r| r.get(0),
            )
            .optional()?;
        let mut asked = Vec::new();
        {
            let mut stmt = conn.prepare("SELECT doc FROM orders WHERE order_id = ?1")?;
            for id in ids {
                if let Some(doc) = stmt
                    .query_row(params![id], |r| r.get::<_, String>(0))
                    .optional()?
                {
                    asked.push((id.clone(), doc));
                }
            }
        }
        let mut stmt = conn.prepare(&format!(
            "SELECT order_id, doc FROM orders ORDER BY sort_stamp DESC, order_id DESC LIMIT {BROKER_RECENT}"
        ))?;
        let recent: Vec<(String, String)> = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        Ok((snapshot, pulled, fingerprint, asked, recent))
    });
    let (snapshot, pulled, fingerprint, asked, recent) = match raw {
        Ok(raw) => raw,
        Err(error) => {
            return failed(
                SourceStatus::Unreadable,
                format!("토스 계좌 저장소를 읽지 못함 — {error}"),
            );
        }
    };
    let mut defects = Vec::new();
    let mut parse = |table: &str, key: &str, text: &str| match serde_json::from_str::<Value>(text) {
        Ok(doc) => Some(doc),
        Err(error) => {
            defects.push(
                json!({"table": table, "key": key, "reason": format!("JSON 아님 — {error}")}),
            );
            None
        }
    };
    let written = snapshot.as_ref().map(|(_, at)| *at);
    let snapshot = match snapshot {
        None => Err(
            "토스 계좌 스냅샷이 아직 없음 — 토스 계좌 서비스(브로커 뷰)가 첫 동기화를 쓰지 않음"
                .to_string(),
        ),
        Some((text, _)) => parse("snapshot_latest", "1", &text)
            .ok_or_else(|| "토스 계좌 스냅샷이 JSON 이 아님".to_string()),
    };
    let orders = asked
        .iter()
        .filter_map(|(id, text)| parse("orders", id, text).map(|doc| (id.clone(), doc)))
        .collect();
    let recent = recent
        .iter()
        .filter_map(|(id, text)| parse("orders", id, text).map(|doc| (id.clone(), doc)))
        .collect();
    TossRead {
        snapshot,
        pulled_us: pulled.and_then(|text: String| text.parse::<i64>().ok()),
        orders,
        recent,
        unread: None,
        account_fingerprint: fingerprint,
        file: SourceFile {
            name: "toss_account_store",
            path: shown,
            mtime: written.and_then(rfc3339_micros),
            status: SourceStatus::Ok,
            blank_reason: None,
        },
        defects,
    }
}

/// The Toss snapshot as the holdings comparison takes it.
enum Observed {
    /// Observed at this instant (µs) and within its freshness.
    Fresh(i64),
    /// Not to be compared: why.
    Not(String),
}

/// Whether a Toss order status is still working (`OPEN` of `GET /api/v1/orders`); `None` for a
/// status this build does not know.
fn toss_open(status: &str) -> Option<bool> {
    match status {
        "PENDING" | "PARTIAL_FILLED" | "PENDING_CANCEL" | "PENDING_REPLACE" => Some(true),
        "FILLED" | "CANCELED" | "REJECTED" | "CANCEL_REJECTED" | "REPLACE_REJECTED"
        | "REPLACED" => Some(false),
        _ => None,
    }
}

fn same(a: Dec, b: Dec) -> Option<bool> {
    a.checked_sub(b).map(Dec::is_zero)
}

fn kst_us(us: i64) -> String {
    kst_text(us).unwrap_or_else(|| format!("{us}µs"))
}

// ── agreement ───────────────────────────────────────────────────────────────

/// Whether the broker view and the live execd read one Toss account (module doc): `(state, why)`
/// — `MATCH`, `ACCOUNT_MISMATCH`, or `NOT_COMPARED` when either side states no fingerprint.
/// `reported` = the status file lists the account; `status_why` = why it does not.
fn account_check(
    live: Option<&str>,
    reported: bool,
    status_why: &str,
    broker: Option<&str>,
    broker_unread: Option<&str>,
) -> (&'static str, Option<String>) {
    match (live, broker) {
        (Some(live), Some(broker)) if live == broker => ("MATCH", None),
        (Some(_), Some(_)) => (
            "ACCOUNT_MISMATCH",
            Some(
                "브로커 뷰와 실거래 집행이 서로 다른 토스 계좌를 읽음(계좌 지문이 다름) — 보유 · 주문을 맞춰 보지 않음"
                    .to_string(),
            ),
        ),
        (None, _) if !reported => (
            "NOT_COMPARED",
            Some(format!("실거래 집행이 확인한 토스 계좌 없음 — {status_why}")),
        ),
        (None, _) => (
            "NOT_COMPARED",
            Some(
                "실거래 집행이 아직 이 계좌의 토스 계좌를 확인하지 않음 — 거래처가 열리기 전이거나 그 칸을 싣기 전 빌드"
                    .to_string(),
            ),
        ),
        (Some(_), None) => (
            "NOT_COMPARED",
            Some(match broker_unread {
                Some(why) => format!("브로커 뷰의 토스 계좌를 확인하지 못함 — {why}"),
                None => "브로커 뷰가 토스 계좌 지문을 아직 기록하지 않음 — 첫 동기화 전이거나 그 기록 전 빌드".to_string(),
            }),
        ),
    }
}

/// One holding's agreement (module doc): `(agreement, why not compared)`.
fn holding_agreement(
    book: Option<&str>,
    broker: Option<&str>,
    symbol_known: bool,
    observed: &Observed,
    changed_us: Option<i64>,
) -> (&'static str, Option<String>) {
    if !symbol_known {
        return (
            "NOT_COMPARED",
            Some("배포 설정에 이 종목의 시장 기호가 없어 토스 보유와 맞출 수 없음".to_string()),
        );
    }
    let at = match observed {
        Observed::Not(why) => return ("NOT_COMPARED", Some(why.clone())),
        Observed::Fresh(at) => *at,
    };
    if let Some(changed) = changed_us.filter(|changed| *changed > at) {
        return (
            "NOT_COMPARED",
            Some(format!(
                "토스 관측({}) 뒤에 이 종목의 로트 · 체결이 바뀜({}) — 다음 관측에서 비교",
                kst_us(at),
                kst_us(changed)
            )),
        );
    }
    let parse = |text: Option<&str>| text.map(|t| Dec::parse(t).ok_or_else(|| t.to_string()));
    match (parse(book), parse(broker)) {
        (Some(Err(text)), _) | (_, Some(Err(text))) => (
            "NOT_COMPARED",
            Some(format!("수량 {text} 를 10진수로 읽지 못함")),
        ),
        (Some(Ok(_)), None) => ("BOOK_ONLY", None),
        (None, Some(Ok(_))) => ("BROKER_ONLY", None),
        (Some(Ok(b)), Some(Ok(t))) => match same(b, t) {
            Some(true) => ("MATCH", None),
            Some(false) => ("QTY_DIFFERS", None),
            None => (
                "NOT_COMPARED",
                Some("수량의 자릿수가 비교 범위를 넘음".to_string()),
            ),
        },
        (None, None) => ("MATCH", None),
    }
}

/// One execd order's agreement with Toss's row of it (module doc): `(agreement, why)`.
/// `store` = the broker view's last whole order read (µs), or why the store was not read.
fn order_agreement(
    order: &ExecOrder,
    broker: Option<&Value>,
    store: Result<Option<i64>, &str>,
) -> (&'static str, Option<String>) {
    let Some(id) = order.broker_order_id.as_deref() else {
        return (
            "NO_BROKER_ID",
            Some("토스가 아직 주문 번호를 주지 않음 — 나가기 전이거나 응답 전".to_string()),
        );
    };
    if toss_order_id(id).is_none() {
        return (
            "NOT_COMPARED",
            Some("토스 주문 번호 형식(toss:…)이 아닌 증권사 번호".to_string()),
        );
    }
    let pulled = match store {
        Err(why) => return ("NOT_COMPARED", Some(why.to_string())),
        Ok(None) => {
            return (
                "NOT_COMPARED",
                Some("브로커 뷰가 토스 주문 이력을 끝까지 읽은 시각이 기록되지 않음".to_string()),
            );
        }
        Ok(Some(pulled)) => pulled,
    };
    let changed = order.updated_at_ns.div_euclid(1_000);
    if pulled < changed {
        return (
            "NOT_COMPARED",
            Some(format!(
                "브로커 뷰의 마지막 토스 주문 이력 읽기({})가 이 주문의 마지막 변화({}) 전 — 다음 읽기에서 비교",
                kst_us(pulled),
                kst_us(changed)
            )),
        );
    }
    let Some(row) = broker else {
        return ("BROKER_MISSING", None);
    };
    let working = WORKING.contains(&order.state.as_str());
    let status = row.get("status").and_then(Value::as_str).unwrap_or("");
    if toss_open(status).is_some_and(|open| open != working) {
        return ("OPEN_DIFFERS", None);
    }
    let toss_filled = account_toss::filled_qty(row).unwrap_or(Dec::ZERO);
    match Dec::parse(&order.filled).and_then(|ours| same(ours, toss_filled)) {
        Some(true) => ("MATCH", None),
        Some(false) => ("FILLED_DIFFERS", None),
        None => (
            "NOT_COMPARED",
            Some(format!("체결 수량 {} 을 10진수로 읽지 못함", order.filled)),
        ),
    }
}

// ── rows ────────────────────────────────────────────────────────────────────

fn order_json(
    order: &ExecOrder,
    book: &ExecBook,
    toss: &TossRead,
    mismatch: Option<&str>,
    (instruments, names): (&InstrumentMap, &NameIndex),
    (purposes, purpose_error): (&BTreeMap<String, read::PlanPurpose>, Option<&str>),
) -> Value {
    let symbol = instruments.symbol(&order.instrument_id);
    let (name, name_why) = named(names, instruments.market(&order.instrument_id), symbol);
    let broker_row = order
        .broker_order_id
        .as_deref()
        .and_then(toss_order_id)
        .and_then(|id| toss.orders.get(id));
    let store = match (&toss.unread, mismatch) {
        (Some(why), _) => Err(why.as_str()),
        (None, Some(why)) => Err(why),
        (None, None) => Ok(toss.pulled_us),
    };
    let (agreement, agreement_reason) = order_agreement(order, broker_row, store);
    let booked = book.fees.get(&order.order_id).copied();
    let broker_fee = broker_row
        .and_then(|row| Dec::of(row.get("commission"))?.checked_add(Dec::of(row.get("tax"))?));
    // Fees are compared only when both sides state the same filled quantity.
    let fee_differs = match (agreement, booked.flatten(), broker_fee) {
        ("MATCH", Some(ours), Some(theirs)) => same(ours, theirs).map(|same| !same),
        _ => None,
    };
    let broker = broker_row.map(|row| {
        let get = |key: &str| row.get(key).cloned().unwrap_or(Value::Null);
        let mut out = json!({
            "status": get("status"),
            "quantity": get("quantity"),
            "filled_quantity": account_toss::filled_qty(row).map_or(json!("0"), |q| json!(q.text())),
            "average_filled_price": get("average_filled_price"),
            "commission": get("commission"),
            "tax": get("tax"),
            "at": account_toss::order_stamp(row).map_or(Value::Null, account_toss::at_us),
        });
        reason_nulls(&mut out, |key| {
            unjudgeable(
                format!("토스 주문 기록에 {key} 값이 없음"),
                "토스 주문 기록 toss_order.v1",
                "값 없음",
            )
        });
        out
    });
    let mut row = json!({
        "order_id": order.order_id,
        "broker_order_id": order.broker_order_id,
        "intent_id": order.intent_id,
        "instrument_id": order.instrument_id,
        "symbol": symbol,
        "name": name,
        "side": order.side,
        "order_kind": order.kind,
        "qty": order.qty,
        "filled_qty": order.filled,
        "limit_price": order.limit_price,
        "state": order.state,
        "working": WORKING.contains(&order.state.as_str()),
        "submitted_at": at_value(order.submitted_at_ns),
        "updated_at": at_ns(order.updated_at_ns),
        "booked_fee": booked.flatten().map(Dec::text),
        "broker": broker,
        "agreement": agreement,
        "agreement_reason": agreement_reason,
        "fee_differs": fee_differs,
    });
    // The order's plan purpose and whether it was adopted, as the runner's request states them
    // (`read::put_purpose` — the account page's rule): an adopted BUY is no new entry.
    if let Value::Object(map) = &mut row {
        read::put_purpose(map, purposes, purpose_error);
    }
    let no_broker = || match (&toss.unread, agreement) {
        (Some(why), _) => unjudgeable(why.clone(), "토스 계좌 저장소", "읽지 못함"),
        (None, "NO_BROKER_ID") => {
            not_applicable("토스 주문 번호 전 — 토스의 행을 찾을 번호가 없음")
        }
        (None, "BROKER_MISSING") => unjudgeable(
            "브로커 뷰가 이 주문 뒤에 토스 주문 이력을 읽었는데 이 번호가 없음",
            "토스 계좌 저장소 orders",
            "행 없음",
        ),
        (None, _) => unjudgeable(
            "브로커 뷰가 이 주문의 토스 행을 아직 읽지 않음",
            "토스 계좌 저장소 orders",
            "읽기 전",
        ),
    };
    reason_nulls(&mut row, |key| match key {
        "broker_order_id" => not_applicable("토스가 아직 주문 번호를 주지 않음"),
        "symbol" => unjudgeable(
            "배포 설정에 이 종목의 시장 기호 없음",
            "배포 설정 종목 지도",
            "기호 없음",
        ),
        "name" => unjudgeable(
            name_why
                .clone()
                .unwrap_or_else(|| "종목 이름을 찾지 못함".to_string()),
            "종목 사전",
            "이름 없음",
        ),
        "limit_price" => not_applicable("시장가 주문 — 지정가 없음"),
        "submitted_at" => not_applicable("아직 증권사로 보내지 않음"),
        "updated_at" => unjudgeable("주문 행의 시각을 바꿀 수 없음", EXEC_SOURCE, "시각 아님"),
        "booked_fee" => match booked {
            Some(None) => unjudgeable(
                "체결 수수료를 10진수로 더하지 못함",
                "live-execd/execution.sqlite fills",
                "값 이상",
            ),
            _ => not_applicable("체결 전 — 장부에 수수료 없음"),
        },
        "broker" => no_broker(),
        "fee_differs" => not_applicable(
            "비교하지 않음 — 양쪽 체결 수량이 같다고 확인된 주문만, 수수료 · 세금이 둘 다 있을 때",
        ),
        _ => unjudgeable(format!("주문 행에 {key} 없음"), EXEC_SOURCE, "칸 없음"),
    });
    row
}

fn lot_json(
    lot: &read::Lot,
    ledger: &HashMap<String, LotView>,
    ledger_why: Option<&str>,
    shown: &Display<'_>,
    facts: Option<&read::RuntimeFacts>,
) -> Value {
    let view = ledger.get(&lot.position_id);
    // Who opened the lot (de a9dfc7d9d) beside its book and intervention: origin says who opened
    // it, intervention whether a person touched it since.
    let (origin, origin_why) = super::origin_cell(
        facts
            .and_then(|f| super::lot_memory(f, &lot.position_id))
            .as_ref(),
    );
    let mut row = json!({
        "position_id": lot.position_id,
        "qty": lot.qty,
        "avg_price": lot.avg_price,
        "strategy": lot.strategy,
        "package_version": lot.package_version,
        "scenario_id": lot.scenario_id,
        "opened_at": at_ns(lot.opened_at_ns),
        "updated_at": at_ns(lot.updated_at_ns),
        "economic_book": view.and_then(|v| v.book),
        "intervention": view.map(|v| v.intervention),
        "realized_pnl": view.map(|v| read::fixed(v.realized)),
        "accrued_fee": view.map(|v| read::fixed(v.accrued_fee)),
        "valuation": shown.lot(&lot.position_id, &lot.instrument_id),
        "origin": origin,
        "origin_blank_reason": origin_why,
    });
    reason_nulls(&mut row, |key| match key {
        "opened_at" | "updated_at" => unjudgeable(
            format!("로트 행의 {key} 를 시각으로 바꿀 수 없음"),
            "runtime.sqlite",
            "시각 아님",
        ),
        _ => match ledger_why {
            Some(why) => unjudgeable(why.to_string(), LOT_SOURCE, "원장 없음"),
            None => unjudgeable(
                "로트 원장에 이 로트가 없음 — 체결이 원장에 들기 전",
                LOT_SOURCE,
                "로트 없음",
            ),
        },
    });
    row
}

fn stop_json(stop: &StopRow) -> Value {
    let mut row = json!({
        "state": stop.state,
        "conditional_id": stop.conditional_id,
        "qty": stop.qty,
        "trigger": stop.trigger,
        "expire_date": stop.expire_date,
        "sent_at": at_ns(stop.sent_at_ns),
        "updated_at": at_ns(stop.updated_at_ns),
    });
    let state = stop.state.clone();
    reason_nulls(&mut row, |key| match key {
        "conditional_id" if state == "PENDING_CREATE" => {
            not_applicable("만드는 중 — 토스가 답하기 전에는 조건 주문 번호 없음")
        }
        "conditional_id" => unjudgeable(
            "답을 잃음 — 토스의 조건 주문 목록으로 확인하는 중",
            "live-execd/execution.sqlite toss_backup_stops",
            "번호 없음",
        ),
        _ => unjudgeable(
            format!("예비 손절 행의 {key} 를 시각으로 바꿀 수 없음"),
            "live-execd/execution.sqlite toss_backup_stops",
            "시각 아님",
        ),
    });
    row
}

/// A holding being assembled: the symbol's lots on our side, Toss's position on the other.
#[derive(Default)]
struct Holding<'a> {
    instrument_id: Option<String>,
    symbol: Option<String>,
    lots: Vec<&'a read::Lot>,
    broker: Option<&'a Value>,
}

// ── the model ───────────────────────────────────────────────────────────────

/// `ui.runtime_live_book.v1` of the live account `account=` names (module doc).
pub fn live_book_for(
    config: &RuntimeConfig,
    names: &NameIndex,
    root: &Path,
    account: Option<&str>,
    now_us: i64,
) -> Answer {
    let account_id = account
        .filter(|id| !id.is_empty())
        .ok_or_else(|| {
            Refused::Invalid(
                "INVALID_ACCOUNT",
                "account 는 비어 있지 않은 계좌 ID".into(),
            )
        })?
        .to_string();
    let read = RuntimeRead::poll(config, now_us);
    let Some(decl) = read
        .instruments
        .live
        .iter()
        .find(|decl| decl.account_id == account_id)
    else {
        let mut why = vec![format!("실거래 선언에 계좌 {account_id} 없음")];
        if !config.configured() {
            why.push("러너 상태 폴더가 지정되지 않음".to_string());
        }
        why.extend(read.instruments.live_defects.iter().cloned());
        return Err(Refused::NotFound(why.join("; ")));
    };
    let market = decl.market.code();
    let found = read.select_account(market, Some(&account_id));
    let home = found.as_ref().ok().map(|(index, _)| *index);
    let Some(live_dir) = home
        .map(|index| read.deployments[index].state_dir.clone())
        .or_else(|| {
            config
                .state_dirs
                .iter()
                .find(|dir| {
                    dir.join(LIVE_EXECD_STATE_DIR)
                        .join(read::EXECUTION_DB)
                        .is_file()
                })
                .cloned()
        })
        .or_else(|| config.state_dirs.first().cloned())
    else {
        return Err(Refused::NotFound(
            "러너 상태 폴더가 지정되지 않음 — stock-surface serve --runtime-state".to_string(),
        ));
    };
    let mut files = read.files();

    // The runner's side.
    let runtime_why: Option<String> = found.as_ref().err().map(|why| {
        let mut reasons = vec![format!(
            "러너 장부에 이 계좌 행이 없음 — 첫 주문 전이거나 러너가 실거래 계좌를 열지 않음({why})"
        )];
        reasons.extend(
            read.deployments
                .iter()
                .filter_map(|d| d.runtime.reason.clone()),
        );
        reasons.join("; ")
    });
    let facts = home.and_then(|index| read.deployments[index].facts.as_ref());
    let book = Book::new(config, &read.instruments, None, read.now_ns());
    let shown = book.display();
    let mut defects: Vec<read::Defect> = Vec::new();
    let (ledger, ledger_why): (HashMap<String, LotView>, Option<String>) = match home {
        Some(index) => {
            let (db, conn) = read::open_checked(
                &read.deployments[index].state_dir,
                read::RUNTIME_DB,
                RUNTIME_SCHEMA_VERSION,
            );
            match conn {
                Some(conn) => match portfolio::ledger(&conn, &account_id, &mut defects) {
                    Ok((lots, failed)) => (
                        lots.into_iter()
                            .map(|lot| (format!("{account_id}:{}", lot.lot_id), lot))
                            .collect(),
                        (!failed.is_empty()).then(|| {
                            format!(
                                "로트 원장을 다시 세우지 못한 종목 {} — 이 종목 로트의 장부 · 손익은 비움",
                                failed.join(", ")
                            )
                        }),
                    ),
                    Err(error) => (
                        HashMap::new(),
                        Some(format!("로트 원장을 읽지 못함 — {error}")),
                    ),
                },
                None => (
                    HashMap::new(),
                    Some(
                        db.reason
                            .unwrap_or_else(|| "러너 기록을 읽지 못함".to_string()),
                    ),
                ),
            }
        }
        None => (HashMap::new(), runtime_why.clone()),
    };
    let lots: Vec<&read::Lot> = facts
        .map(|facts| {
            facts
                .lots
                .iter()
                .filter(|lot| lot.account_id == account_id)
                .collect()
        })
        .unwrap_or_default();

    // The live execd's side.
    let (mut exec_db, exec_conn) = read::open_path(
        live_dir.join(LIVE_EXECD_STATE_DIR).join(read::EXECUTION_DB),
        read::EXECUTION_DB,
        EXECUTION_SCHEMA_VERSION,
    );
    if exec_db.status == SourceStatus::Missing {
        exec_db.reason = Some(
            "실거래 집행 장부 없음 — 이 배포에서 실거래 집행이 아직 기동하지 않음".to_string(),
        );
    }
    files.push(SourceFile {
        name: "live_execution_db",
        path: exec_db.path.display().to_string(),
        mtime: None,
        status: exec_db.status,
        blank_reason: exec_db.reason.clone(),
    });
    let exec_why = exec_db
        .reason
        .clone()
        .unwrap_or_else(|| "실거래 집행 장부를 읽지 못함".to_string());
    let book = match &exec_conn {
        Some(conn) => {
            let tx = conn.unchecked_transaction().map_err(sql_refused)?;
            let book =
                read_book(&tx, &account_id, &read.instruments, names).map_err(sql_refused)?;
            tx.finish().map_err(sql_refused)?;
            Some(book)
        }
        None => None,
    };
    // Each live fill's candidate (FIX-1021 B4) and each order's plan purpose and adoption (the
    // runner's own request, `read::plan_purposes`): its order's intent in the deployment's runner
    // records.
    let runner_records = match (&book, home) {
        (Some(_), Some(index)) => {
            let (db, conn) = read::open_checked(
                &read.deployments[index].state_dir,
                read::RUNTIME_DB,
                RUNTIME_SCHEMA_VERSION,
            );
            conn.ok_or_else(|| {
                db.reason
                    .unwrap_or_else(|| format!("{}을 열지 못함", read::db_text(read::RUNTIME_DB)))
            })
        }
        (_, None) => Err(runtime_why
            .clone()
            .unwrap_or_else(|| "러너 장부에 이 계좌 행이 없음".to_string())),
        (None, Some(_)) => Err(exec_why.clone()),
    };
    let fill_candidates = match (&exec_conn, &book, &runner_records) {
        (Some(exec), Some(book), Ok(runtime)) => read::fill_candidates(runtime, exec, &book.fills),
        _ => read::FillCandidates::new(),
    };
    let (purposes, purpose_error) = match (&book, &runner_records) {
        (Some(book), Ok(runtime)) => match read::plan_purposes(
            runtime,
            book.working
                .iter()
                .chain(&book.ended)
                .map(|order| order.intent_id.as_str()),
        ) {
            Ok(purposes) => (purposes, None),
            Err(error) => (BTreeMap::new(), Some(error.to_string())),
        },
        (_, Err(why)) => (BTreeMap::new(), Some(why.clone())),
        (None, Ok(_)) => (BTreeMap::new(), None),
    };

    // The live execd's status file (the backup-stop outcomes).
    let status = live_file(config);
    let entry = match &status.read {
        StatusFile::Loaded { items, .. } => items
            .iter()
            .find(|v| v.get("account_id").and_then(Value::as_str) == Some(&account_id)),
        _ => None,
    };
    let outcomes = backup_outcomes(entry);
    let outcomes_why = match &status.read {
        StatusFile::Missing => "실거래 집행 상태 기록 없음 — 실거래 집행 미기동".to_string(),
        StatusFile::Unreadable(why) => format!("실거래 집행 상태 기록 {why}"),
        StatusFile::Loaded { .. } if entry.is_none() => {
            "실거래 집행 상태 기록에 이 계좌 없음".to_string()
        }
        StatusFile::Loaded { .. } => {
            "상태 기록에 예비 손절 결과 칸이 없음 — 그 칸을 싣기 전 실거래 집행기 판본".to_string()
        }
    };
    files.extend(status_source(&status, None));

    // Toss.
    let asked: Vec<String> = book
        .iter()
        .flat_map(|book| book.working.iter().chain(&book.ended))
        .filter_map(|order| order.broker_order_id.as_deref().and_then(toss_order_id))
        .map(str::to_string)
        .collect();
    let toss = toss_read(root, &asked);
    files.push(toss.file.clone());
    let checked = toss
        .snapshot
        .as_ref()
        .map_err(Clone::clone)
        .and_then(|doc| {
            account_toss::check_snapshot(doc)
                .map_err(|why| format!("토스 계좌 스냅샷 계약 불일치 — {why}"))
        });
    let (account_state, account_why) = account_check(
        entry
            .and_then(|e| e.get("account_fingerprint"))
            .and_then(Value::as_str),
        entry.is_some(),
        &outcomes_why,
        toss.account_fingerprint.as_deref(),
        toss.unread.as_deref(),
    );
    let mismatch = (account_state == "ACCOUNT_MISMATCH")
        .then_some(account_why.clone())
        .flatten();
    let observed = match &checked {
        _ if mismatch.is_some() => Observed::Not(mismatch.clone().unwrap_or_default()),
        Err(why) => Observed::Not(why.clone()),
        Ok(snapshot) if now_us - snapshot.observed_us > STALE_AFTER_SEC * 1_000_000 => {
            Observed::Not(format!(
                "토스 관측 {} — {STALE_AFTER_SEC}초 기준을 넘겨 비교하지 않음",
                kst_us(snapshot.observed_us)
            ))
        }
        Ok(snapshot) => Observed::Fresh(snapshot.observed_us),
    };
    let mut broker = match &checked {
        Ok(snapshot) => json!({
            "observed_at": account_toss::at_us(snapshot.observed_us),
            "status": if matches!(observed, Observed::Fresh(_)) { "LIVE" } else { "STALE" },
            "account_ref": snapshot.doc.get("account_id").and_then(Value::as_str).map(account_toss::mask_account),
            "orders_read_at": toss.pulled_us.map_or(Value::Null, account_toss::at_us),
            "blank_reason": match &observed { Observed::Not(why) => Some(why.clone()), Observed::Fresh(_) => None },
        }),
        Err(why) => json!({
            "observed_at": null, "status": "UNREAD", "account_ref": null,
            "orders_read_at": toss.pulled_us.map_or(Value::Null, account_toss::at_us),
            "blank_reason": why,
        }),
    };
    reason_nulls(&mut broker, |key| match key {
        "orders_read_at" => unjudgeable(
            "브로커 뷰가 토스 주문 이력을 끝까지 읽은 시각을 기록하지 않음 — 아직 한 번도 성공하지 않았거나 그 기록 전 빌드",
            "토스 계좌 저장소 meta",
            "기록 없음",
        ),
        _ => unjudgeable(
            format!("토스 계좌 스냅샷에 {key} 없음"),
            "토스 계좌 스냅샷",
            "값 없음",
        ),
    });

    // Holdings: the account's lots and Toss's positions of its market, by symbol.
    let mut holdings: BTreeMap<String, Holding<'_>> = BTreeMap::new();
    for lot in lots.iter().copied() {
        let symbol = read.instruments.symbol(&lot.instrument_id);
        let key = symbol.map_or_else(|| format!("~{}", lot.instrument_id), str::to_string);
        let holding = holdings.entry(key).or_default();
        holding.instrument_id = Some(lot.instrument_id.clone());
        holding.symbol = symbol.map(str::to_string);
        holding.lots.push(lot);
    }
    if let Ok(snapshot) = &checked {
        for position in snapshot.positions {
            if position.get("market").and_then(Value::as_str) != Some(market) {
                continue;
            }
            let Some(symbol) = position.get("symbol").and_then(Value::as_str) else {
                continue;
            };
            let holding = holdings.entry(symbol.to_string()).or_default();
            holding.symbol = Some(symbol.to_string());
            holding.broker = Some(position);
            if holding.instrument_id.is_none() {
                // Toss-only: the deployment's id when exactly one instrument trades this symbol.
                let ids = read.instruments.ids_of(market, symbol);
                if let [id] = ids.as_slice() {
                    holding.instrument_id = Some(id.clone());
                }
            }
        }
    }
    let observed_at = checked
        .as_ref()
        .map_or(Value::Null, |s| account_toss::at_us(s.observed_us));
    let outcome_rows: Vec<Value> = outcomes.as_array().cloned().unwrap_or_default();
    let holding_rows: Vec<Value> = holdings
        .values()
        .map(|holding| {
            let book_qty = (!holding.lots.is_empty())
                .then(|| {
                    holding
                        .lots
                        .iter()
                        .try_fold(Dec::ZERO, |sum, lot| sum.checked_add(Dec::parse(&lot.qty)?))
                })
                .map(|sum| sum.map_or_else(|| "?".to_string(), Dec::text));
            let broker_qty = holding
                .broker
                .and_then(|row| row.get("quantity"))
                .and_then(Value::as_str);
            let changed_ns = holding
                .lots
                .iter()
                .map(|lot| lot.updated_at_ns)
                .chain(
                    holding
                        .instrument_id
                        .as_ref()
                        .and_then(|id| book.as_ref()?.last_fill_ns.get(id).copied()),
                )
                .max();
            let (agreement, agreement_reason) = holding_agreement(
                book_qty.as_deref(),
                broker_qty,
                holding.symbol.is_some(),
                &observed,
                changed_ns.map(|ns| ns.div_euclid(1_000)),
            );
            let (name, name_why) = match holding.broker.and_then(|row| row.get("name")) {
                Some(Value::String(name)) => (json!(name), None),
                _ => named(names, Some(market), holding.symbol.as_deref()),
            };
            let reconcile: Vec<Value> = book
                .as_ref()
                .map(|book| {
                    book.divergence
                        .iter()
                        .filter(|row| {
                            row.get("instrument_id").and_then(Value::as_str)
                                == holding.instrument_id.as_deref()
                        })
                        .cloned()
                        .collect()
                })
                .unwrap_or_default();
            let stop = book.as_ref().and_then(|book| {
                book.stops.iter().find(|stop| {
                    Some(stop.symbol.as_str()) == holding.symbol.as_deref()
                        || Some(stop.instrument_id.as_str()) == holding.instrument_id.as_deref()
                })
            });
            let symbol_outcomes: Vec<Value> = outcome_rows
                .iter()
                .rev()
                .filter(|o| {
                    o.get("symbol").and_then(Value::as_str) == holding.symbol.as_deref()
                })
                .cloned()
                .collect();
            let mut row = json!({
                "symbol": holding.symbol,
                "instrument_id": holding.instrument_id,
                "name": name,
                "book_qty": book_qty,
                "lots": holding.lots.iter().map(|lot| lot_json(lot, &ledger, ledger_why.as_deref(), &shown, facts)).collect::<Vec<_>>(),
                "broker": holding.broker.map(|row| account_toss::holding_row(row, &observed_at)),
                "agreement": agreement,
                "agreement_reason": agreement_reason,
                "reconcile": reconcile,
                "backup_stop": stop.map(stop_json),
                "backup_outcomes": if outcomes.is_null() { Value::Null } else { Value::Array(symbol_outcomes) },
            });
            let has_lots = !holding.lots.is_empty();
            reason_nulls(&mut row, |key| match key {
                "symbol" => unjudgeable(
                    "배포 설정에 이 종목의 시장 기호 없음",
                    "배포 설정 종목 지도",
                    "기호 없음",
                ),
                "instrument_id" => unjudgeable(
                    "배포 설정에서 이 토스 종목의 종목 id 를 하나로 정할 수 없음 — 러너가 다루지 않는 종목",
                    "배포 설정 종목 지도",
                    "id 없음",
                ),
                "name" => unjudgeable(
                    name_why.clone().unwrap_or_else(|| "종목 이름을 찾지 못함".to_string()),
                    "종목 사전",
                    "이름 없음",
                ),
                "book_qty" => match &runtime_why {
                    Some(why) => unjudgeable(why.clone(), "runtime.sqlite", "계좌 없음"),
                    None => not_applicable("러너 장부에 이 종목의 열린 로트 없음"),
                },
                "broker" => match &observed {
                    Observed::Not(why) if checked.is_err() => {
                        unjudgeable(why.clone(), "토스 계좌 스냅샷", "읽지 못함")
                    }
                    _ => not_applicable("토스 보유에 이 종목 없음"),
                },
                "backup_stop" => match &book {
                    None => unjudgeable(exec_why.clone(), EXEC_SOURCE, "읽지 못함"),
                    Some(_) if has_lots => unjudgeable(
                        "이 종목의 예비 손절 행 없음 — 집행이 아직 걸지 않음(장 마감 · 첫 동기화 전) 또는 걸 수 없음(실패 기록 참고)",
                        "live-execd/execution.sqlite toss_backup_stops",
                        "행 없음",
                    ),
                    Some(_) => not_applicable("러너 로트가 없는 종목 — 예비 손절을 걸지 않음"),
                },
                "backup_outcomes" => unjudgeable(outcomes_why.clone(), "live_venue_status.json", "읽지 못함"),
                _ => unjudgeable(format!("보유 행에 {key} 없음"), "실거래 장부", "칸 없음"),
            });
            row
        })
        .collect();

    // Orders, fills, the Toss-only orders, the reconcile rows.
    let mut data = Map::new();
    data.insert("account_id".into(), json!(account_id));
    data.insert("market".into(), json!(market));
    data.insert("currency".into(), json!(decl.currency));
    data.insert("venue".into(), json!(decl.venue));
    data.insert("fee_schedule".into(), json!(decl.fee_schedule));
    data.insert(
        "account_check".into(),
        json!({"state": account_state, "blank_reason": account_why}),
    );
    data.insert("broker".into(), broker);
    data.insert("holdings".into(), Value::Array(holding_rows));
    match &book {
        Some(book) => {
            let orders: Vec<Value> = book
                .working
                .iter()
                .chain(&book.ended)
                .map(|order| {
                    order_json(
                        order,
                        book,
                        &toss,
                        mismatch.as_deref(),
                        (&read.instruments, names),
                        (&purposes, purpose_error.as_deref()),
                    )
                })
                .collect();
            data.insert("orders".into(), Value::Array(orders));
            data.insert("orders_ended_truncated".into(), json!(book.ended_more));
            data.insert(
                "fills".into(),
                Value::Array(
                    book.fills
                        .iter()
                        .map(|fill| fill_row(fill, &read.instruments, names, &fill_candidates))
                        .collect(),
                ),
            );
            data.insert("fills_truncated".into(), json!(book.fills_more));
            data.insert("reconcile".into(), Value::Array(book.divergence.clone()));
        }
        None => {
            data.insert("orders".into(), Value::Null);
            data.insert("orders_ended_truncated".into(), json!(false));
            data.insert("fills".into(), Value::Null);
            data.insert("fills_truncated".into(), json!(false));
            data.insert("reconcile".into(), Value::Null);
        }
    }
    let broker_only: Option<Vec<Value>> = match (&toss.unread, &book) {
        _ if mismatch.is_some() => None,
        (Some(_), _) | (_, None) => None,
        (None, Some(book)) => Some(
            toss.recent
                .iter()
                .filter(|(id, row)| {
                    !book.ours.contains(id)
                        && row.get("currency").and_then(Value::as_str) == Some(decl.currency.as_str())
                })
                .take(BROKER_ONLY_CAP)
                .map(|(id, row)| {
                    let symbol = row.get("symbol").and_then(Value::as_str);
                    let (name, name_why) = named(names, Some(market), symbol);
                    let get = |key: &str| row.get(key).cloned().unwrap_or(Value::Null);
                    let mut out = json!({
                        "order_id": id,
                        "symbol": symbol,
                        "name": name,
                        "side": get("side"),
                        "status": get("status"),
                        "quantity": get("quantity"),
                        "filled_quantity": account_toss::filled_qty(row).map_or(json!("0"), |q| json!(q.text())),
                        "average_filled_price": get("average_filled_price"),
                        "commission": get("commission"),
                        "tax": get("tax"),
                        "at": account_toss::order_stamp(row).map_or(Value::Null, account_toss::at_us),
                    });
                    reason_nulls(&mut out, |key| match key {
                        "name" => unjudgeable(
                            name_why.clone().unwrap_or_else(|| "종목 이름을 찾지 못함".to_string()),
                            "종목 사전",
                            "이름 없음",
                        ),
                        _ => unjudgeable(
                            format!("토스 주문 기록에 {key} 값이 없음"),
                            "토스 주문 기록 toss_order.v1",
                            "값 없음",
                        ),
                    });
                    out
                })
                .collect(),
        ),
    };
    data.insert(
        "broker_only_orders".into(),
        broker_only.map_or(Value::Null, Value::Array),
    );

    // P&L — the runner's, as it states it.
    let runtime_account = found.as_ref().ok().map(|(_, account)| *account);
    let mut pnl = json!({
        "basis": format!(
            "러너 장부 — 실현 손익은 로트 원장이 수수료 · 세금을 뺀 값, 평가 손익은 가정 청산 수수료를 뺀 값, 수수료 · 세금은 계좌 수수료표 {}",
            decl.fee_schedule
        ),
        "account": runtime_account.map(account_json),
        "valuation": runtime_account.map(|account| shown.account(&account.account_id)),
        "broker_realized": null,
    });
    reason_nulls(&mut pnl, |key| match key {
        "broker_realized" => not_applicable(
            "토스의 실현 손익(선입선출)은 토스 계좌 전체의 것 — 이 계좌 밖(토스 앱 직접 매매)이 섞여 이 계좌 몫으로 나누지 않음, 계좌 페이지에",
        ),
        _ => unjudgeable(
            runtime_why
                .clone()
                .unwrap_or_else(|| "러너 장부를 읽지 못함".to_string()),
            "runtime.sqlite execution_accounts",
            "계좌 없음",
        ),
    });
    data.insert("pnl".into(), pnl);
    let mut row_defects: Vec<Value> = defects
        .iter()
        .map(|d| json!({"table": d.table, "key": d.key, "reason": d.reason}))
        .collect();
    row_defects.extend(toss.defects.iter().cloned());
    data.insert("defects".into(), Value::Array(row_defects));
    data.insert(
        "gaps".into(),
        json!([gap(
            "book_actor_per_action",
            "로트의 장부(자동 · 사람)와 사람이 손댄 자동 로트는 러너가 적은 그대로 — 행위 하나하나의 행위자는 로트 이력(검토 탭)에",
        )]),
    );
    let mut data = Value::Object(data);
    reason_nulls(&mut data, |key| match key {
        "orders" | "fills" | "reconcile" => unjudgeable(exec_why.clone(), EXEC_SOURCE, "읽지 못함"),
        "broker_only_orders" => match (&toss.unread, &mismatch) {
            (_, Some(why)) => not_applicable(why.clone()),
            (Some(why), _) => unjudgeable(why.clone(), "토스 계좌 저장소", "읽지 못함"),
            (None, None) => unjudgeable(
                format!("우리 주문 번호를 몰라 토스에만 있는 주문을 가를 수 없음 — {exec_why}"),
                EXEC_SOURCE,
                "읽지 못함",
            ),
        },
        _ => unjudgeable(format!("{key} 없음"), "실거래 장부", "칸 없음"),
    });
    Ok((data, files))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn order(state: &str, broker: Option<&str>, filled: &str, updated_at_ns: i64) -> ExecOrder {
        ExecOrder {
            order_id: "o1".into(),
            broker_order_id: broker.map(str::to_string),
            intent_id: "i1".into(),
            instrument_id: "KRX:005930".into(),
            side: "BUY".into(),
            kind: "LIMIT".into(),
            qty: "10".into(),
            filled: filled.into(),
            limit_price: Some("70000".into()),
            state: state.into(),
            submitted_at_ns: Some(1),
            updated_at_ns,
        }
    }

    #[test]
    fn an_order_is_compared_only_once_toss_named_it_and_the_broker_view_read_past_it() {
        let toss = json!({"status": "PARTIAL_FILLED", "quantity": "10", "filled_quantity": "4"});
        // No Toss id yet: nothing to look up.
        assert_eq!(
            order_agreement(&order("SUBMITTED", None, "0", 5_000), None, Ok(Some(10))).0,
            "NO_BROKER_ID"
        );
        // The broker view's last whole read is older than our last change.
        let (agreement, why) = order_agreement(
            &order("PARTIAL", Some("toss:A1"), "4", 20_000),
            Some(&toss),
            Ok(Some(10)),
        );
        assert_eq!(agreement, "NOT_COMPARED");
        assert!(why.unwrap().contains("다음 읽기"));
        // The store not read: its reason.
        assert_eq!(
            order_agreement(
                &order("ACK", Some("toss:A1"), "0", 5_000),
                None,
                Err("저장소 없음")
            ),
            ("NOT_COMPARED", Some("저장소 없음".to_string()))
        );
        // Read after it and absent.
        assert_eq!(
            order_agreement(
                &order("ACK", Some("toss:A1"), "0", 5_000),
                None,
                Ok(Some(10))
            )
            .0,
            "BROKER_MISSING"
        );
        // Both working, same filled quantity.
        assert_eq!(
            order_agreement(
                &order("PARTIAL", Some("toss:A1"), "4.0", 5_000),
                Some(&toss),
                Ok(Some(10))
            )
            .0,
            "MATCH"
        );
        // Both working, Toss filled more.
        assert_eq!(
            order_agreement(
                &order("PARTIAL", Some("toss:A1"), "3", 5_000),
                Some(&toss),
                Ok(Some(10))
            )
            .0,
            "FILLED_DIFFERS"
        );
        // We say working, Toss says ended.
        let cancelled = json!({"status": "CANCELED", "quantity": "10", "filled_quantity": "4"});
        assert_eq!(
            order_agreement(
                &order("PARTIAL", Some("toss:A1"), "4", 5_000),
                Some(&cancelled),
                Ok(Some(10))
            )
            .0,
            "OPEN_DIFFERS"
        );
        // A FILLED row without filled_quantity reads its quantity.
        let filled = json!({"status": "FILLED", "quantity": "10"});
        assert_eq!(
            order_agreement(
                &order("FILLED", Some("toss:A1"), "10", 5_000),
                Some(&filled),
                Ok(Some(10))
            )
            .0,
            "MATCH"
        );
    }

    #[test]
    fn a_holding_is_compared_by_quantity_while_toss_is_fresh_and_nothing_moved_after_it() {
        let fresh = Observed::Fresh(1_000);
        assert_eq!(
            holding_agreement(Some("10"), Some("10.000"), true, &fresh, Some(900)).0,
            "MATCH"
        );
        assert_eq!(
            holding_agreement(Some("10"), Some("12"), true, &fresh, Some(900)).0,
            "QTY_DIFFERS"
        );
        assert_eq!(
            holding_agreement(Some("10"), None, true, &fresh, None).0,
            "BOOK_ONLY"
        );
        assert_eq!(
            holding_agreement(None, Some("3"), true, &fresh, None).0,
            "BROKER_ONLY"
        );
        // A fill after Toss was observed: the next observation compares.
        assert_eq!(
            holding_agreement(Some("10"), Some("12"), true, &fresh, Some(1_001)).0,
            "NOT_COMPARED"
        );
        // A stale or unread snapshot: its own reason.
        let stale = Observed::Not("토스 관측 오래됨".into());
        assert_eq!(
            holding_agreement(Some("10"), Some("10"), true, &stale, None),
            ("NOT_COMPARED", Some("토스 관측 오래됨".to_string()))
        );
        // No venue symbol: nothing to match Toss's row by.
        assert_eq!(
            holding_agreement(Some("10"), None, false, &fresh, None).0,
            "NOT_COMPARED"
        );
    }

    #[test]
    fn the_account_check_compares_fingerprints_and_names_a_missing_side() {
        assert_eq!(
            account_check(Some("ab12"), true, "", Some("ab12"), None),
            ("MATCH", None)
        );
        assert_eq!(
            account_check(Some("ab12"), true, "", Some("cd34"), None).0,
            "ACCOUNT_MISMATCH"
        );
        let (state, why) = account_check(None, true, "", Some("ab12"), None);
        assert_eq!(state, "NOT_COMPARED");
        assert!(why.unwrap().contains("확인하지 않음"));
        let (state, why) = account_check(None, false, "상태 기록 없음", Some("ab12"), None);
        assert_eq!(state, "NOT_COMPARED");
        assert!(why.unwrap().contains("상태 기록 없음"));
        let (state, why) = account_check(Some("ab12"), true, "", None, Some("저장소 없음"));
        assert_eq!(state, "NOT_COMPARED");
        assert!(why.unwrap().contains("저장소 없음"));
    }

    #[test]
    fn toss_open_follows_the_open_group_and_does_not_claim_an_unknown_status() {
        for status in [
            "PENDING",
            "PARTIAL_FILLED",
            "PENDING_CANCEL",
            "PENDING_REPLACE",
        ] {
            assert_eq!(toss_open(status), Some(true), "{status}");
        }
        for status in [
            "FILLED",
            "CANCELED",
            "REJECTED",
            "CANCEL_REJECTED",
            "REPLACE_REJECTED",
            "REPLACED",
        ] {
            assert_eq!(toss_open(status), Some(false), "{status}");
        }
        assert_eq!(toss_open("SOMETHING_NEW"), None);
    }
}
