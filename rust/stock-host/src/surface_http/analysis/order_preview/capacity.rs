//! T2.6: what an account can spend or sell now ([`Capacity`], DESK-1018 §4.1 C1
//! `sizing.capacity`) — the order preview's `sizing` and the order door's sized quantity read it
//! through [`read`], so the window and the door never disagree on the basis.
//!
//! | side · lane | capacity | source |
//! |---|---|---|
//! | `BUY` · Shadow | the runtime ledger's free cash (`execution_accounts.cash_raw` — not reserved, not deployed, not open fee basis: preflight check 11's) | [`SHADOW_LEDGER_CASH`] |
//! | `BUY` · paper · live | the orderable cash its execd last published (its status file, the preview's `broker_cash`), only while `usable_now` — else [`CASH_STALE`] | [`EXECD_BROKER_CASH`] |
//! | `SELL` · Shadow · paper | the book's holding — the lot's shares (or every lot of the instrument) in an open phase — less the sells of ours not ended on it (ordered less filled: working, cancelling, unknown all hold shares) | [`BOOK_HOLDING_LESS_WORKING_SELLS`] |
//! | `SELL` · live | the smaller of that and Toss's own `sellable_quantity` as the broker view last read it — a broker view that is stale or did not read the symbol is [`SELLABLE_UNKNOWN`] | [`BOOK_AND_TOSS_SELLABLE`] |
//!
//! Every read is read-only and fails closed: a file or row that does not read is the capacity's
//! cause, never zero.

use std::path::Path;

use rusqlite::{Connection, OptionalExtension, params};
use serde_json::Value;
use stock_domain::market::MarketId;
use stock_domain::numeric::Fixed;
use stock_position::Side;
use stock_runtime::human::HumanSide;

use super::sizing::{CASH_STALE, CASH_UNKNOWN, Capacity, Refusal, SELLABLE_UNKNOWN};
use crate::legacy_import::py::rfc3339_micros;
use crate::surface_http::materializer::Store;
use crate::surface_http::runtime::read::{self as runtime_read, InstrumentMap};

/// `BUY` · Shadow: the runtime ledger's free cash.
pub const SHADOW_LEDGER_CASH: &str = "SHADOW_LEDGER_CASH";
/// `BUY` · paper · live: the orderable cash the execd last published.
pub const EXECD_BROKER_CASH: &str = "EXECD_BROKER_CASH";
/// `SELL` · Shadow · paper: the book's holding less our sells not ended.
pub const BOOK_HOLDING_LESS_WORKING_SELLS: &str = "BOOK_HOLDING_LESS_WORKING_SELLS";
/// `SELL` · live: the smaller of the book's and Toss's sellable quantity.
pub const BOOK_AND_TOSS_SELLABLE: &str = "BOOK_AND_TOSS_SELLABLE";

/// What [`read`] reads for.
pub struct Ask<'a> {
    /// `SHADOW` · `PAPER` · `LIVE`.
    pub lane: &'a str,
    /// The order account.
    pub account: &'a str,
    /// `BUY`: cash; `SELL`: shares.
    pub side: Side,
    /// The account's market.
    pub market: MarketId,
    /// `SELL`: the lot whose shares are sold (`position_id`, `<account>:<lot>`) — a `REDUCE`'s
    /// target; `None` = every lot of [`Ask::instruments`].
    pub lot: Option<&'a str>,
    /// `SELL` without a lot: the runner's instrument ids the instrument is held under.
    pub instruments: &'a [String],
}

impl Ask<'_> {
    fn currency(&self) -> &'static str {
        if self.market == MarketId::Kr {
            "KRW"
        } else {
            "USD"
        }
    }
}

/// A decimal string (`-`, digits, one `.`) as a [`Fixed`] at its own places.
pub fn decimal(text: &str) -> Option<Fixed> {
    let (sign, body) = match text.strip_prefix('-') {
        Some(rest) => (-1_i64, rest),
        None => (1, text),
    };
    let (whole, frac) = body.split_once('.').unwrap_or((body, ""));
    if whole.is_empty()
        || !whole.bytes().all(|b| b.is_ascii_digit())
        || !frac.bytes().all(|b| b.is_ascii_digit())
        || (body.contains('.') && frac.is_empty())
    {
        return None;
    }
    let raw: i64 = format!("{whole}{frac}").parse().ok()?;
    Fixed::new(sign.checked_mul(raw)?, u8::try_from(frac.len()).ok()?).ok()
}

/// What `ask`'s account can spend or sell at `now_ns`, from `state_dir`'s `runtime.sqlite` and
/// the deployment's files (module doc).
///
/// # Errors
///
/// [`CASH_UNKNOWN`] · [`CASH_STALE`] · [`SELLABLE_UNKNOWN`] with the sentence.
pub fn read(
    store: &Store,
    state_dir: &Path,
    ask: &Ask<'_>,
    now_ns: i64,
) -> Result<Capacity, Refusal> {
    let now = rfc3339_micros(now_ns.div_euclid(1_000));
    match (ask.side, ask.lane) {
        (Side::Buy, "SHADOW") => {
            let conn = runtime(state_dir).map_err(|why| (CASH_UNKNOWN, why))?;
            ledger_cash(&conn, ask.account, now).map_err(|why| (CASH_UNKNOWN, why))
        }
        (Side::Buy, lane) => {
            let (cell, why, _) =
                super::broker_cash(store, lane, ask.account, ask.currency(), now_ns);
            execd_cash(&cell, &why, ask.currency())
        }
        (Side::Sell, lane) => {
            let conn = runtime(state_dir).map_err(|why| (SELLABLE_UNKNOWN, why))?;
            let (book, instrument) =
                book_sellable(&conn, ask).map_err(|why| (SELLABLE_UNKNOWN, why))?;
            if lane != "LIVE" {
                return Ok(Capacity {
                    amount: book,
                    unit: "SHARES",
                    source: BOOK_HOLDING_LESS_WORKING_SELLS,
                    as_of: now,
                });
            }
            let symbol = instrument
                .as_deref()
                .and_then(|id| {
                    InstrumentMap::load_cached(&store.runtime_config().shadow_configs)
                        .symbol(id)
                        .map(str::to_owned)
                })
                .ok_or((
                    SELLABLE_UNKNOWN,
                    "배포 설정에 이 로트 종목의 거래소 심볼이 없음 — 토스 판매가능 수량을 찾지 못함"
                        .to_string(),
                ))?;
            let (limits, why, _) =
                super::broker_limits(store, "LIVE", ask.market, &symbol, now_ns.div_euclid(1_000));
            toss_capped(book, &limits, &why)
        }
    }
}

/// The runtime ledger's free cash of `account` (preflight check 11's, on every lane — the
/// preview's `INSUFFICIENT_BUYING_POWER` cap).
///
/// # Errors
///
/// Why the ledger does not read.
pub fn ledger(state_dir: &Path, account: &str, now_ns: i64) -> Result<Capacity, String> {
    let conn = runtime(state_dir)?;
    ledger_cash(&conn, account, rfc3339_micros(now_ns.div_euclid(1_000)))
}

/// `state_dir`'s `runtime.sqlite`, read-only at the schema this build reads.
fn runtime(state_dir: &Path) -> Result<Connection, String> {
    let (db, conn) = runtime_read::open_checked(
        state_dir,
        runtime_read::RUNTIME_DB,
        stock_domain::sqlite::RUNTIME_SCHEMA_VERSION,
    );
    conn.ok_or_else(|| {
        format!(
            "러너 장부(runtime.sqlite)를 읽지 못함 — {}",
            db.reason.as_deref().unwrap_or("열지 못함")
        )
    })
}

/// The Shadow ledger's free cash of `account`.
fn ledger_cash(conn: &Connection, account: &str, now: Option<String>) -> Result<Capacity, String> {
    let row = conn
        .query_row(
            "SELECT cash_raw, scale, currency FROM execution_accounts WHERE account_id = ?1",
            [account],
            |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, String>(2)?,
                ))
            },
        )
        .optional()
        .map_err(|error| format!("장부 계좌(execution_accounts)를 읽지 못함 — {error}"))?;
    let (raw, scale, currency) =
        row.ok_or_else(|| format!("장부(execution_accounts)에 계좌 {account} 가 없음"))?;
    let scale = u8::try_from(scale).map_err(|_| format!("장부 계좌의 자릿수 {scale}"))?;
    Ok(Capacity {
        amount: Fixed::new(raw, scale).map_err(|error| error.to_string())?,
        unit: if currency == "KRW" { "KRW" } else { "USD" },
        source: SHADOW_LEDGER_CASH,
        as_of: now,
    })
}

/// The execd's published cash (`broker_cash` cell) as a capacity: usable now, or its cause.
fn execd_cash(cell: &Value, why: &Value, currency: &'static str) -> Result<Capacity, Refusal> {
    let text = |reason: &Value| {
        reason["text"]
            .as_str()
            .or_else(|| reason.as_str())
            .unwrap_or("집행 상태 파일에 브로커 현금 없음")
            .to_string()
    };
    if !cell.is_object() {
        return Err((CASH_UNKNOWN, text(why)));
    }
    if cell["usable_now"].as_bool() != Some(true) {
        return Err((
            CASH_STALE,
            format!(
                "브로커 현금을 지금 쓸 수 없음 — {}",
                cell["blank_reason"].as_str().unwrap_or("사용 기한 · 품질")
            ),
        ));
    }
    let amount = cell["orderable_cash"].as_str().and_then(decimal).ok_or((
        CASH_UNKNOWN,
        "execd 가 주문 가능 현금을 싣지 않음".to_string(),
    ))?;
    Ok(Capacity {
        amount,
        unit: currency,
        source: EXECD_BROKER_CASH,
        as_of: cell["as_of"].as_str().map(str::to_owned),
    })
}

/// The book's sellable shares of `ask` and the instrument they are of (the lot's, or the first
/// of [`Ask::instruments`] holding any): the lots' shares less our sells not ended on them.
fn book_sellable(conn: &Connection, ask: &Ask<'_>) -> Result<(Fixed, Option<String>), String> {
    let tx = conn
        .unchecked_transaction()
        .map_err(|error| error.to_string())?;
    let mut rows: Vec<(String, String)> = Vec::new();
    let unread =
        |error: rusqlite::Error| format!("러너 로트(position_state)를 읽지 못함 — {error}");
    match ask.lot {
        Some(lot) => {
            let mut stmt = tx
                .prepare(
                    "SELECT position_id, state_json FROM position_state \
                     WHERE position_id = ?1 AND account_id = ?2",
                )
                .map_err(unread)?;
            for row in stmt
                .query_map(params![lot, ask.account], |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
                })
                .map_err(unread)?
            {
                rows.push(row.map_err(unread)?);
            }
        }
        None => {
            let mut stmt = tx
                .prepare(
                    "SELECT position_id, state_json FROM position_state \
                     WHERE account_id = ?1 AND instrument_id = ?2",
                )
                .map_err(unread)?;
            for id in ask.instruments {
                for row in stmt
                    .query_map(params![ask.account, id], |r| {
                        Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
                    })
                    .map_err(unread)?
                {
                    rows.push(row.map_err(unread)?);
                }
            }
        }
    }
    let (lots, skipped) = crate::execution::toss_venue::held_lots_from_rows(&rows);
    if !skipped.is_empty() {
        return Err(format!(
            "러너 로트 {}개를 읽지 못함 — 보유를 정하지 않음: {}",
            skipped.len(),
            skipped.join("; ")
        ));
    }
    if let Some(lot) = ask.lot
        && lots.is_empty()
    {
        return Err(format!(
            "러너 장부에 로트 {lot} 의 보유가 없음(닫혔거나 다른 계좌)"
        ));
    }
    let instruments: std::collections::BTreeSet<String> = lots
        .iter()
        .map(|lot| lot.instrument.as_str().to_owned())
        .collect();
    let held = lots
        .iter()
        .try_fold(0_i128, |sum, lot| whole_raw(lot.qty).map(|qty| sum + qty))?;
    let mut selling = 0_i128;
    for instrument in &instruments {
        let orders = crate::service::durable::control::human_orders(&tx, ask.account, instrument)
            .map_err(|error| format!("러너의 걸린 주문을 읽지 못함 — {error}"))?;
        for row in orders {
            let order = &row.order;
            if order.side != HumanSide::Sell || ask.lot.is_some_and(|lot| order.position_id != lot)
            {
                continue;
            }
            selling += (whole_raw(order.quantity)? - whole_raw(order.filled)?).max(0);
        }
    }
    let sellable =
        i64::try_from((held - selling).max(0)).map_err(|_| "보유 수량 범위 밖".to_string())?;
    Ok((
        Fixed::new(sellable, 0).map_err(|error| error.to_string())?,
        instruments.into_iter().next(),
    ))
}

/// A whole-share quantity's count (a fractional one is no book quantity).
fn whole_raw(qty: Fixed) -> Result<i128, String> {
    if qty.scale() != 0 {
        return Err(format!(
            "정수 주가 아닌 수량 {}",
            crate::surface_http::runtime::read::fixed(qty)
        ));
    }
    Ok(i128::from(qty.raw()))
}

/// The live book's sellable capped at Toss's own (`broker_limits` block), or why Toss's is not
/// usable now.
fn toss_capped(book: Fixed, limits: &Value, why: &Value) -> Result<Capacity, Refusal> {
    if !limits.is_object() {
        return Err((
            SELLABLE_UNKNOWN,
            format!(
                "토스 판매가능 수량을 읽지 못함 — {}",
                why["text"].as_str().unwrap_or("브로커 뷰 없음")
            ),
        ));
    }
    if limits["stale"].as_bool() != Some(false) {
        return Err((
            SELLABLE_UNKNOWN,
            "토스 브로커 뷰의 판매가능 수량이 낡음(15분 넘음) — 비율로 정하지 않음".to_string(),
        ));
    }
    let toss = limits["sellable_quantity"]
        .as_str()
        .and_then(decimal)
        .ok_or_else(|| {
            (
                SELLABLE_UNKNOWN,
                format!(
                    "토스 판매가능 수량 없음 — {}",
                    limits["sellable_quantity_blank_reason"]["text"]
                        .as_str()
                        .unwrap_or("브로커 뷰가 이 종목을 적지 않음")
                ),
            )
        })?;
    let toss_whole = i128::from(toss.raw()).div_euclid(10_i128.pow(u32::from(toss.scale())));
    let shares = i128::from(book.raw()).min(toss_whole).max(0);
    Ok(Capacity {
        amount: Fixed::new(i64::try_from(shares).unwrap_or(0), 0)
            .map_err(|error| (SELLABLE_UNKNOWN, error.to_string()))?,
        unit: "SHARES",
        source: BOOK_AND_TOSS_SELLABLE,
        as_of: limits["observed_at"].as_str().map(str::to_owned),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// The execd's cash cell: usable is a capacity at its own instant; unusable is `CASH_STALE`
    /// with the cell's reason; none is `CASH_UNKNOWN` with the file's reason.
    #[test]
    fn the_execds_cash_is_a_capacity_only_while_usable() {
        let usable = json!({"orderable_cash": "1250000", "usable_now": true,
                            "as_of": "2026-10-18T00:00:00.000000Z", "blank_reason": null});
        let capacity = execd_cash(&usable, &Value::Null, "KRW").unwrap();
        assert_eq!(capacity.amount, Fixed::new(1_250_000, 0).unwrap());
        assert_eq!(capacity.source, EXECD_BROKER_CASH);
        assert_eq!(
            capacity.as_of.as_deref(),
            Some("2026-10-18T00:00:00.000000Z")
        );
        let stale = json!({"orderable_cash": "1250000", "usable_now": false,
                           "blank_reason": "execd 가 정한 사용 기한이 지남"});
        let (code, why) = execd_cash(&stale, &Value::Null, "KRW").unwrap_err();
        assert_eq!(code, CASH_STALE);
        assert!(why.contains("사용 기한"), "{why}");
        let none = execd_cash(
            &Value::Null,
            &json!({"code": "UNJUDGEABLE", "text": "집행 상태 파일 없음 — 집행 미기동"}),
            "KRW",
        )
        .unwrap_err();
        assert_eq!(
            none,
            (
                CASH_UNKNOWN,
                "집행 상태 파일 없음 — 집행 미기동".to_string()
            )
        );
    }

    /// Live: the book's sellable capped at Toss's (a fractional US sellable counts whole shares);
    /// a stale broker view or no symbol row is `SELLABLE_UNKNOWN`, never the book alone.
    #[test]
    fn a_live_sale_is_capped_at_tosss_sellable_and_refuses_a_stale_view() {
        let book = Fixed::new(10, 0).unwrap();
        let fresh = |sellable: Value| {
            json!({"sellable_quantity": sellable, "stale": false,
                   "observed_at": "2026-10-18T00:00:00.000000Z"})
        };
        assert_eq!(
            toss_capped(book, &fresh(json!("7")), &Value::Null)
                .unwrap()
                .amount,
            Fixed::new(7, 0).unwrap()
        );
        assert_eq!(
            toss_capped(book, &fresh(json!("12.5")), &Value::Null)
                .unwrap()
                .amount,
            book,
            "the book's 10 is the smaller"
        );
        assert_eq!(
            toss_capped(book, &fresh(json!("5.5")), &Value::Null)
                .unwrap()
                .amount,
            Fixed::new(5, 0).unwrap()
        );
        let mut stale = fresh(json!("7"));
        stale["stale"] = json!(true);
        assert_eq!(
            toss_capped(book, &stale, &Value::Null).unwrap_err().0,
            SELLABLE_UNKNOWN
        );
        assert_eq!(
            toss_capped(book, &fresh(Value::Null), &Value::Null)
                .unwrap_err()
                .0,
            SELLABLE_UNKNOWN
        );
        assert_eq!(
            toss_capped(
                book,
                &Value::Null,
                &json!({"text": "토스 브로커 뷰 저장소 없음"})
            )
            .unwrap_err()
            .0,
            SELLABLE_UNKNOWN
        );
    }

    /// A decimal string at its own places; anything else is none.
    #[test]
    fn a_decimal_string_reads_at_its_own_places() {
        assert_eq!(decimal("1250000"), Some(Fixed::new(1_250_000, 0).unwrap()));
        assert_eq!(decimal("15234.56"), Some(Fixed::new(1_523_456, 2).unwrap()));
        assert_eq!(decimal("-3.5"), Some(Fixed::new(-35, 1).unwrap()));
        assert_eq!(decimal("1."), None);
        assert_eq!(decimal(".5"), None);
        assert_eq!(decimal("1e3"), None);
    }
}
