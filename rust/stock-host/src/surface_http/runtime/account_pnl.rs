//! `pnl` — the account's profit and loss in one block (정민님 2026-10-28 "왤케 장부 맞는게없냐
//! 도대체 한곳에서 불러서 계산하는게 아니야??" · "평단대비 손실이나 수익 얼만지만 중요하지"): computed
//! once per answer from the answer's one broker read (its `broker_book`) and the account's stored
//! ledger figures — never a replay of the whole ledger (정민님 "진입가만 알고 현재가만 알면 뺄셈이랑
//! 곱셈으로 … 장부 전체 훑을 일인가?") — and carried by `ui.runtime_account.v1`, `ui.runtime_auto.v1` and `ui.runtime_portfolio.v1`
//! — the setup strip, the portfolio's top cells and holdings column, the fill list's total, the P&L
//! page's hero and the commander read these figures, never one of their own. Every P&L is against
//! the average cost (the broker's 매입금액 for what is held, the lot ledger's cost for what was sold);
//! nothing is measured against yesterday's close.
//!
//! | figure | source | arithmetic here |
//! |---|---|---|
//! | `total_eval` | the broker book's 총평가금액 (`broker_book.cash.total_eval`: KR `tot_evlu_amt`, US the broker's dollar pieces added) | none — the broker's own figure, the one every other 총평가금액 reader shows (capital, contest, combined); only while a held row is marked by a US day-market or pre-market print (`display::BROKER_ROW_FROZEN_SESSIONS` — the broker's row stays at the 20:00 ET last then): − Σ the broker's 평가금액 + Σ 보유수량 × 기준가 (`BROKER_TOTAL_AT_MARKS`, the commander's 10-28 rule). A KR row marked by a live quote seconds newer than the broker's row keeps the broker's total, so `since_opening` and `unrealized` may stand on marks seconds apart — the gap says so |
//! | `total_pnl` (the headline, 정민님 10-28 "진입가격과 수량만 알면 … 실현손익이랑 합치면 현재까지 총 손익금액 실시간") | `realized_since_opening` and `unrealized_after_fees` below | their sum, live per answer on the marks; `pct` = ÷ the opening × 100 |
//! | `since_opening` (the reconciliation line, `basis.nav_change`) | `total_eval` and the broker's recorded opening (`paper_account_openings.jsonl`, [`super::pnl::opening`] — the P&L page's baseline) | `amount` = `total_eval − base`, `pct` = ÷ `base` × 100 (two places, half away from zero) |
//! | `unrealized` | the broker's holding rows of that read at the marks ([`super::display::Display::holdings_at`]) — no ledger | Σ (보유수량 × 기준가 − 증권사 매입금액) = Σ (기준가 − 평단) × 보유수량 up to the broker's rounding of its average (매입금액 is what was paid, the average is rounded): against the average cost, before fees; `pct` = ÷ Σ 매입금액 × 100 |
//! | `unrealized_after_fees` | `unrealized`, the entry fee still on the open lots (the ledger's stored `execution_accounts.open_fee_basis`, one row) and the hypothetical full close's fee of each row at its mark (the account's fee table — KR commission + the sell tax, US the schedule's sell side) | `unrealized − entry fees − close fees` — a lot's `valuation.unrealized_net` definition, summed |
//! | `realized_since_opening` | the ledger's stored account figure (`execution_accounts.realized_pnl`, one row — it moves with every fill, unnamed step and fee restatement) and the realized P&L of the sells before the opening ([`ledger_realized`]) | `stored − before the opening`: the P&L page's since-opening rule (its set leaves the pre-opening fills out; KR the 10-13 adopted 005930 round trip, −1,032) |
//! | `realized_today` | the sells dated today's session (`portfolio_risk::sessions_at`; the market-local date when the calendar does not answer, said so), dated the P&L page's way (execd's fill notice; an unnamed step by when execd saw its row) — the lots of only the instruments those sells touched replayed (`execution::realized_by_fill`; nothing stores a sell's realized P&L per event), `basis.ledger_replayed` names them | Σ of those sells' realized P&L net of fees, with their later `LOT_FEE` restatements |
//! | `fees_today` | the broker book's 그날 수수료 (`broker_book.day.fees_today`, tax included); beside it (`ledger_amount`) the ledger's fee of today's fills: their lot events' allocation rows plus their `LOT_FEE` restatements | Σ |
//! | `holdings[]` | each broker row of that read at its mark | `qty × mark`; that − 매입금액; ÷ 매입금액 × 100 |
//!
//! Each figure is `{label, amount, as_of, yardstick, source, blank_reason}` (`label` the screen's
//! word, `yardstick` the definition); a figure nobody states is `null` with its reason (`code` +
//! text) — never 0. `basis` states how they meet: `nav_change (since_opening) = total_pnl + gap`,
//! the gap with its known part (the close fees not yet paid) and the rest (the broker's book against
//! the runner's ledger — e.g. an unnamed step's fee budget — and the marks against the broker's
//! 현재가).

use std::collections::BTreeSet;

use chrono::NaiveDate;
use rusqlite::Connection;
use serde_json::{Map, Value, json};
use stock_domain::market::MarketId;

use super::display::{Display, Holdings};
use super::pnl::{self, Amt};
use super::{at_ns, local_date, read};
use crate::surface_http::blank;

const LOTS: &str = "runtime.sqlite execution_lot_events";
const BROKER: &str = "paper_venue_status.json broker_cash.balance";

/// The opening the block reads (`paper_account_openings.jsonl`, the account's last record).
#[derive(Clone, Debug)]
pub struct Opening {
    /// The deposit the ledger opened on.
    pub amount: Amt,
    /// When.
    pub at_ns: i64,
}

/// One account's ledger figures, read once per poll (or per request-time answer) without
/// replaying the ledger (정민님 2026-10-28 "장부 전체 훑을 일인가?"): the stored account row, the
/// fills dated today and the lots of only the instruments a sell touched today or before the
/// opening.
#[derive(Clone, Debug)]
pub struct LedgerRealized {
    /// The opening, or why there is none.
    pub opening: Result<Opening, Value>,
    /// The session the today figures are of (the calendar's, else the market-local date).
    pub session: Option<NaiveDate>,
    /// Σ the realized P&L of the sells dated `session` at or after the opening and their count, or
    /// why not.
    pub today: Result<(Amt, usize), Value>,
    /// Σ the ledger's fee of every fill dated `session` (the allocation as booked plus its
    /// `LOT_FEE` restatements — what the P&L page's `fees_runner_accrued` sums), or why not.
    pub fees_today: Result<Amt, Value>,
    /// Σ the realized P&L of the sells before the opening (the stored account figure carries them;
    /// the P&L page's since-opening set leaves them out), or why not.
    pub before_opening: Result<Amt, Value>,
    /// The instruments whose lots were replayed — today's sells' and the pre-opening sells' only.
    pub replayed: BTreeSet<String>,
    /// When the ledger was read.
    pub read_at_ns: i64,
}

fn sql_why(error: &rusqlite::Error) -> Value {
    blank::error(
        "러너 원장을 읽지 못함",
        "runtime.sqlite",
        &error.to_string(),
        None,
    )
}

/// What [`ledger_realized`] read, before it is split into its fields.
struct Dated {
    today: (Amt, usize),
    fees: Amt,
    before: Amt,
}

/// [`LedgerRealized`] of `account` on `session` (`Err` = the calendar did not answer: the
/// market-local date of `now_ns`) from `runtime` (one snapshot) and `execution`'s fill notices.
///
/// Dated the P&L page's way ([`super::portfolio::fill_instants`]: a named fill by execd's fill
/// notice, an unnamed step by when execd saw its order row), counted the P&L page's way
/// (`execution::realized_by_fill`: a sell's realized P&L net of fees plus its later `LOT_FEE`
/// restatements) — but only on the instruments a sell was dated today or before the opening; the
/// fees of today's fills from their lot events' allocation rows and `LOT_FEE` restatements.
pub fn ledger_realized(
    runtime: &Connection,
    execution: Option<&Connection>,
    state_dir: &std::path::Path,
    account: &read::Account,
    session: Result<NaiveDate, String>,
    now_ns: i64,
) -> LedgerRealized {
    let opening = pnl::opening(state_dir, &account.account_id).map(|record| Opening {
        amount: Amt::new(
            i128::from(record.opening_cash.raw()),
            record.opening_cash.scale(),
        ),
        at_ns: record.opened_at_ns,
    });
    let opened_at = opening.as_ref().map_or(i64::MIN, |o| o.at_ns);
    let market = account.market.as_str();
    let date_of = |at: i64| {
        local_date(market, at).and_then(|d| NaiveDate::parse_from_str(&d, "%Y-%m-%d").ok())
    };
    let day = session.ok().or_else(|| date_of(now_ns));
    let scale = u8::try_from(account.scale).unwrap_or(0);
    let mut replayed = BTreeSet::new();
    let read = (|| -> Result<Dated, Value> {
        let day = day.ok_or_else(|| {
            blank::unjudgeable(
                format!("시장 {market} 의 오늘 날짜를 정할 수 없음"),
                "거래소 달력",
                "날짜 없음",
            )
        })?;
        let tx = runtime.unchecked_transaction().map_err(|e| sql_why(&e))?;
        let mut defects = Vec::new();
        let times =
            super::portfolio::fill_instants(&tx, execution, &account.account_id, &mut defects)
                .map_err(|e| sql_why(&e))?;
        // The account's fills — `(fill id, instrument, sell)`: execd's named fills and the ledger's
        // unnamed steps.
        let mut fills: Vec<(String, String, bool)> = Vec::new();
        if let Some(exec) = execution {
            let mut stmt = exec
                .prepare(
                    "SELECT broker_fill_id, instrument_id, side FROM fills \
                     WHERE account_id = ?1 AND broker_fill_id IS NOT NULL",
                )
                .map_err(|e| sql_why(&e))?;
            let rows = stmt
                .query_map([&account.account_id], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)? == "SELL",
                    ))
                })
                .map_err(|e| sql_why(&e))?;
            for row in rows {
                fills.push(row.map_err(|e| sql_why(&e))?);
            }
        } else {
            // Without execd's notices a named sell's day is not known (the P&L page's rule).
            let named: i64 = tx
                .query_row(
                    "SELECT count(*) FROM execution_lot_events WHERE account_id = ?1 \
                     AND fill_id NOT LIKE 'unnamed:%' \
                     AND json_extract(allocator_json, '$.side') = 'SELL'",
                    [&account.account_id],
                    |r| r.get(0),
                )
                .map_err(|e| sql_why(&e))?;
            if named > 0 {
                return Err(pnl::why(
                    "DESK_PNL_REALIZED_UNDATED",
                    &[("fills", named.to_string())],
                    Some("execution.sqlite 를 읽지 못해 체결 통보 시각 없음"),
                ));
            }
        }
        {
            let mut stmt = tx
                .prepare(
                    "SELECT fill_id, instrument_id, json_extract(allocator_json, '$.side') \
                     FROM execution_lot_events WHERE account_id = ?1 AND fill_id LIKE 'unnamed:%'",
                )
                .map_err(|e| sql_why(&e))?;
            let rows = stmt
                .query_map([&account.account_id], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, Option<String>>(2)?.as_deref() == Some("SELL"),
                    ))
                })
                .map_err(|e| sql_why(&e))?;
            for row in rows {
                fills.push(row.map_err(|e| sql_why(&e))?);
            }
        }
        // Dated: today's fills, and the instruments a sell touched today or before the opening.
        let (mut today_ids, mut fee_instruments, mut sell_instruments) =
            (BTreeSet::new(), BTreeSet::new(), BTreeSet::new());
        let mut undated = 0_u64;
        for (id, instrument, sell) in &fills {
            let Some((at, _)) = times.get(id) else {
                undated += u64::from(*sell);
                continue;
            };
            if *at < opened_at {
                if *sell {
                    sell_instruments.insert(instrument.clone());
                }
            } else if date_of(*at) == Some(day) {
                today_ids.insert(id.clone());
                fee_instruments.insert(instrument.clone());
                if *sell {
                    sell_instruments.insert(instrument.clone());
                }
            }
        }
        if undated > 0 {
            return Err(pnl::why(
                "DESK_PNL_REALIZED_UNDATED",
                &[("fills", undated.to_string())],
                None,
            ));
        }
        // The realized P&L of those instruments' sells, replayed one instrument at a time.
        // Today's sells are counted by order, not by the broker's partial fills (`pnl::sell_order_key`).
        let (mut today, mut sells, mut before) =
            (Amt::new(0, scale), BTreeSet::new(), Amt::new(0, scale));
        for instrument in &sell_instruments {
            let id = stock_domain::instrument::InstrumentId::new(instrument.clone()).map_err(
                |error| {
                    pnl::why(
                        "DESK_PNL_REALIZED_REPLAY_REFUSED",
                        &[("instrument", instrument.replace([',', '=', '{', '}'], " "))],
                        Some(&error.to_string()),
                    )
                },
            )?;
            let rows = crate::execution::realized_by_fill(&tx, &account.account_id, &id).map_err(
                |error| {
                    pnl::why(
                        "DESK_PNL_REALIZED_REPLAY_REFUSED",
                        &[("instrument", instrument.replace([',', '=', '{', '}'], " "))],
                        Some(&error.to_string()),
                    )
                },
            )?;
            replayed.insert(instrument.clone());
            for row in rows.iter().filter(|row| row.sell) {
                let Some((at, _)) = times.get(&row.fill_id) else {
                    return Err(pnl::why(
                        "DESK_PNL_REALIZED_UNDATED",
                        &[("fills", "1".into())],
                        Some(&row.fill_id),
                    ));
                };
                let amount = Amt::new(row.realized + row.restated, row.scale);
                if *at < opened_at {
                    before = before.plus(amount).ok_or_else(overflow)?;
                } else if date_of(*at) == Some(day) {
                    today = today.plus(amount).ok_or_else(overflow)?;
                    sells.insert(pnl::sell_order_key(&row.fill_id));
                }
            }
        }
        let fees = fees_of(
            &tx,
            &account.account_id,
            &fee_instruments,
            &today_ids,
            scale,
        )?;
        tx.finish().map_err(|e| sql_why(&e))?;
        Ok(Dated {
            today: (today, sells.len()),
            fees,
            before,
        })
    })();
    let (today, fees_today, before_opening) = match read {
        Ok(d) => (Ok(d.today), Ok(d.fees), Ok(d.before)),
        Err(why) => (Err(why.clone()), Err(why.clone()), Err(why)),
    };
    LedgerRealized {
        opening,
        session: day,
        today,
        fees_today,
        before_opening,
        replayed,
        read_at_ns: now_ns,
    }
}

/// Σ the ledger's fee of the fills `ids` (of `instruments`): each lot event's allocation rows
/// (`allocator_json.applied[].rows[].allocated_fee`) plus the fill's `LOT_FEE` restatements'
/// change (`after − before`) — the fee `portfolio::ledger` gives a fill, read from the rows.
fn fees_of(
    tx: &Connection,
    account: &str,
    instruments: &BTreeSet<String>,
    ids: &BTreeSet<String>,
    scale: u8,
) -> Result<Amt, Value> {
    let mut total = Amt::new(0, scale);
    let mut events = tx
        .prepare(
            "SELECT allocator_json FROM execution_lot_events \
             WHERE account_id = ?1 AND instrument_id = ?2",
        )
        .map_err(|e| sql_why(&e))?;
    for instrument in instruments {
        let rows = events
            .query_map(rusqlite::params![account, instrument], |r| {
                r.get::<_, String>(0)
            })
            .map_err(|e| sql_why(&e))?;
        for row in rows {
            let json: Value = serde_json::from_str(&row.map_err(|e| sql_why(&e))?)
                .map_err(|e| blank::unjudgeable(e.to_string(), LOTS, "JSON 아님"))?;
            for applied in json["applied"].as_array().into_iter().flatten() {
                if !applied["fill_id"]
                    .as_str()
                    .is_some_and(|id| ids.contains(id))
                {
                    continue;
                }
                for alloc in applied["rows"].as_array().into_iter().flatten() {
                    let fee = &alloc["allocated_fee"];
                    let (Some(raw), Some(at)) = (fee["raw"].as_i64(), fee["scale"].as_u64()) else {
                        return Err(blank::unjudgeable(
                            "로트 배분 행에 수수료가 없음",
                            LOTS,
                            "값 없음",
                        ));
                    };
                    let at = u8::try_from(at).map_err(|_| overflow())?;
                    total = total
                        .plus(Amt::new(i128::from(raw), at))
                        .ok_or_else(overflow)?;
                }
            }
        }
    }
    let has: i64 = tx
        .query_row(
            "SELECT count(*) FROM sqlite_master WHERE type='table' AND name='execution_restatements'",
            [],
            |r| r.get(0),
        )
        .map_err(|e| sql_why(&e))?;
    if has > 0 {
        let mut stmt = tx
            .prepare(
                "SELECT fill_id, before_raw, after_raw, scale FROM execution_restatements \
                 WHERE account_id = ?1 AND kind = 'LOT_FEE' AND fill_id IS NOT NULL",
            )
            .map_err(|e| sql_why(&e))?;
        let rows = stmt
            .query_map([account], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, i64>(2)?,
                    r.get::<_, u8>(3)?,
                ))
            })
            .map_err(|e| sql_why(&e))?;
        for row in rows {
            let (fill, before, after, at) = row.map_err(|e| sql_why(&e))?;
            if ids.contains(&fill) {
                total = total
                    .plus(Amt::new(i128::from(after) - i128::from(before), at))
                    .ok_or_else(overflow)?;
            }
        }
    }
    Ok(total)
}

/// Today's session of `market` on the deployment's calendar (the P&L page's `today`), or why not.
pub(super) fn session_today(
    config: &super::RuntimeConfig,
    market: &str,
    now_ns: i64,
) -> Result<NaiveDate, String> {
    let market_id = if market == "US" {
        MarketId::Us
    } else {
        MarketId::Kr
    };
    let (shadow, _) = crate::surface_http::outlook::shadow(config)?;
    let calendar = shadow
        .market_calendar(market_id)
        .ok_or_else(|| format!("배포 설정(--shadow-config)에 {market} 거래소 달력 없음"))?;
    super::portfolio_risk::sessions_at(calendar.as_ref(), market_id, now_ns).map(|(day, _)| day)
}

/// What [`block`] reads.
pub(super) struct Inputs<'a> {
    pub account: &'a read::Account,
    /// The answer's `broker_book` block.
    pub broker_book: &'a Value,
    /// Why there is no `broker_book`, when there is none.
    pub broker_why: Option<&'a str>,
    /// The raw balance answer of the same read (`broker_book::BookRead::balance`).
    pub balance: Option<&'a Value>,
    /// The answer's marks (a book built with the same read's broker rows).
    pub shown: Display<'a>,
    /// The account's realized set, or why it was not read.
    pub realized: Result<&'a LedgerRealized, String>,
    /// Today's session ([`session_today`]).
    pub session: Result<NaiveDate, String>,
    pub now_ns: i64,
}

fn ymd(day: NaiveDate) -> String {
    day.format("%Y-%m-%d").to_string()
}

/// A decimal text the broker or the block wrote.
fn amt_of(value: &Value) -> Option<Amt> {
    value.as_str().and_then(Amt::parse)
}

/// A reason value as it was given (a sentence or a reason object), as a reason object.
fn reason_of(value: &Value, fallback: &str) -> Value {
    match value {
        Value::Object(map) if map.contains_key("code") => value.clone(),
        Value::String(text) if !text.trim().is_empty() => {
            blank::unjudgeable(text.clone(), BROKER, "값 없음")
        }
        _ => blank::unjudgeable(fallback, BROKER, "값 없음"),
    }
}

fn overflow() -> Value {
    blank::unjudgeable("금액 계산이 정수 범위를 넘음", "손익 계산", "범위 밖")
}

/// `{label, amount, as_of, yardstick, source, blank_reason}` and `extra`; every other null
/// explained by `why`.
fn figure(
    label: &str,
    amount: &Result<Amt, Value>,
    as_of: Option<String>,
    yardstick: &str,
    source: &str,
    extra: Map<String, Value>,
) -> Value {
    let mut out = Map::new();
    out.insert("label".into(), json!(label));
    out.insert(
        "amount".into(),
        amount.as_ref().map_or(Value::Null, |a| json!(a.text())),
    );
    out.insert("as_of".into(), json!(as_of));
    out.insert("yardstick".into(), json!(yardstick));
    out.insert("source".into(), json!(source));
    out.insert(
        "blank_reason".into(),
        amount.as_ref().err().cloned().unwrap_or(Value::Null),
    );
    out.extend(extra);
    let mut out = Value::Object(out);
    blank::reason_nulls(&mut out, |key| match key {
        "as_of" => blank::not_applicable("이 값을 적은 원천이 시각을 싣지 않음"),
        other => blank::not_applicable(format!("{other} — 이 값에 해당 없음")),
    });
    out
}

/// `part ÷ whole × 100` at two places, half away from zero; `None` for a whole ≤ 0.
fn pct(part: Amt, whole: Amt) -> Option<String> {
    pnl::pct_of(part, whole)
}

/// The block's held rows and sums, from [`Display::holdings_at`].
struct Held {
    /// Σ 보유수량 × 기준가.
    value: Result<Amt, Value>,
    /// Σ (보유수량 × 기준가 − 매입금액).
    gross: Result<Amt, Value>,
    /// Σ 매입금액.
    purchase: Result<Amt, Value>,
    /// Σ the hypothetical full close's fee.
    close_fees: Result<Amt, Value>,
    /// Σ the broker's own 평가금액.
    broker_value: Result<Amt, Value>,
    /// Whether a row is marked by a print its broker row is frozen through (US day market, pre-market).
    frozen_marked: bool,
    /// The oldest mark's instant.
    oldest: Option<String>,
    rows: Vec<Value>,
}

fn not_ready(text: String) -> Value {
    blank::not_ready(text, None, None, "")
}

fn held(holdings: Result<Holdings, String>, shown: Display<'_>) -> Held {
    let h = match holdings {
        Ok(h) => h,
        Err(why) => {
            let why = not_ready(why);
            return Held {
                value: Err(why.clone()),
                gross: Err(why.clone()),
                purchase: Err(why.clone()),
                close_fees: Err(why.clone()),
                broker_value: Err(why),
                frozen_marked: false,
                oldest: None,
                rows: Vec::new(),
            };
        }
    };
    let at = |v: &Result<i128, String>| -> Result<Amt, Value> {
        v.as_ref()
            .map(|raw| Amt::new(*raw, h.scale))
            .map_err(|why| not_ready(why.clone()))
    };
    let purchase = h.each.iter().try_fold(Amt::new(0, h.scale), |acc, row| {
        let p = row
            .purchase
            .as_ref()
            .map_err(|why| not_ready(why.clone()))?;
        acc.plus(Amt::new(*p, h.scale)).ok_or_else(overflow)
    });
    // A row marked by a US day-market / pre-market print: the broker's row of it stays at the 20:00 ET
    // last through those sessions (`display::BROKER_ROW_FROZEN_SESSIONS`, measured 2026-10-28).
    let frozen_marked = h.each.iter().any(|row| {
        row.marked.as_ref().is_ok_and(|(mark, _)| {
            mark.source == super::display::LIVE_QUOTE
                && mark
                    .session
                    .is_some_and(|s| super::display::BROKER_ROW_FROZEN_SESSIONS.contains(&s))
        })
    });
    let oldest = h
        .each
        .iter()
        .filter_map(|row| row.marked.as_ref().ok().map(|(mark, _)| mark.as_of_ns))
        .min()
        .and_then(at_ns);
    let rows = h
        .each
        .iter()
        .map(|row| {
            let value = row.marked.as_ref().map(|(_, v)| Amt::new(*v, h.scale));
            let purchase = row.purchase.as_ref().map(|p| Amt::new(*p, h.scale));
            let unrealized: Result<Amt, Value> = match (&value, &purchase) {
                (Ok(v), Ok(p)) => v.minus(*p).ok_or_else(overflow),
                (Err(why), _) => Err(not_ready(format!("기준가 없음 — {why}"))),
                (_, Err(why)) => Err(blank::unjudgeable(why.to_string(), BROKER, "값 없음")),
            };
            let rate = unrealized
                .as_ref()
                .ok()
                .zip(purchase.as_ref().ok())
                .and_then(|(u, p)| pct(*u, *p));
            let mut out = json!({
                "instrument_id": row.instrument_id,
                "symbol": row.symbol,
                "qty": row.qty.to_string(),
                "mark": match &row.marked {
                    Ok((mark, _)) => shown.mark_cell(mark),
                    Err(_) => Value::Null,
                },
                "market_value": value.as_ref().ok().map(|v| v.text()),
                "purchase": purchase.as_ref().ok().map(|p| p.text()),
                "unrealized": unrealized.as_ref().ok().map(|u| u.text()),
                "unrealized_pct": rate,
                "close_fee": row.close_fee.as_ref().ok().map(|f| Amt::new(*f, h.scale).text()),
            });
            let unrealized_why = unrealized.as_ref().err().cloned();
            blank::reason_nulls(&mut out, |key| match key {
                "instrument_id" => blank::unjudgeable(
                    "집행기가 이 보유 행의 종목을 정하지 못함 — 증권사 종목코드로만 읽음",
                    BROKER,
                    "값 없음",
                ),
                "mark" | "market_value" => not_ready(format!(
                    "기준가 없음 — {}",
                    row.marked.as_ref().err().cloned().unwrap_or_default()
                )),
                "purchase" => blank::unjudgeable(
                    row.purchase.as_ref().err().cloned().unwrap_or_default(),
                    BROKER,
                    "값 없음",
                ),
                "close_fee" => not_ready(row.close_fee.as_ref().err().cloned().unwrap_or_default()),
                "unrealized_pct" if unrealized_why.is_none() => {
                    blank::not_applicable("매입금액이 0 이하라 수익률을 내지 않음")
                }
                _ => unrealized_why
                    .clone()
                    .unwrap_or_else(|| blank::not_applicable("해당 없음")),
            });
            out
        })
        .collect();
    Held {
        value: at(&h.value),
        gross: at(&h.gross),
        purchase,
        close_fees: at(&h.fees),
        broker_value: at(&h.broker_value),
        frozen_marked,
        oldest,
        rows,
    }
}

/// The `pnl` block (module doc).
pub(super) fn block(inputs: &Inputs<'_>) -> Value {
    let account = inputs.account;
    let market = account.market.as_str();
    let scale = u8::try_from(account.scale).unwrap_or(0);
    let book = inputs.broker_book;
    let cash = &book["cash"];
    let read_at = at_ns(inputs.now_ns);

    // ── held: the broker's rows of this read at the marks ──
    let holdings = match inputs.balance {
        Some(balance) => inputs
            .shown
            .holdings_at(&account.account_id, market, balance, scale),
        None => Err(match inputs.broker_why {
            Some(why) => format!("증권사 잔고 없음 — {why}"),
            None => book["holdings_blank_reason"]
                .as_str()
                .map(str::to_string)
                .or_else(|| book["cash_blank_reason"].as_str().map(str::to_string))
                .unwrap_or_else(|| "증권사 잔고 응답에 보유 행이 없음".to_string()),
        }),
    };
    let held = held(holdings, inputs.shown);
    let holdings_as_of = book["holdings_as_of"].as_str().map(str::to_string);

    // ── total_eval ──
    let broker_total: Result<Amt, Value> = match amt_of(&cash["total_eval"]) {
        Some(total) => Ok(total),
        None if cash.is_object() => Err(reason_of(
            &cash["total_eval_blank_reason"],
            "증권사 총평가금액 없음",
        )),
        None => Err(reason_of(
            &book["cash_blank_reason"],
            inputs.broker_why.unwrap_or("증권사 잔고 없음"),
        )),
    };
    let swapped = match (&broker_total, &held.value, &held.broker_value) {
        (Ok(total), Ok(value), Ok(theirs)) if held.frozen_marked && value != theirs => {
            total.minus(*theirs).and_then(|cash| cash.plus(*value))
        }
        _ => None,
    };
    let (total_eval, total_yardstick, total_source) = match swapped {
        Some(total) => (
            Ok(total),
            "총평가금액 = 증권사 총평가금액 − 증권사 보유 평가금액 + 보유수량 × 기준가(미장 주간 거래 · 프리마켓 체결가 — 그동안 증권사 행 현재가가 멈춤)",
            "BROKER_TOTAL_AT_MARKS",
        ),
        None => (
            broker_total.clone(),
            "총평가금액 = 증권사 총평가금액",
            "BROKER_TOTAL_EVAL",
        ),
    };
    let total_as_of = cash["total_eval_as_of"].as_str().map(str::to_string);
    let mut total_extra = Map::new();
    total_extra.insert(
        "broker_total".into(),
        broker_total
            .as_ref()
            .map_or(Value::Null, |t| json!(t.text())),
    );
    if let Err(why) = &broker_total {
        total_extra.insert("broker_total_blank_reason".into(), why.clone());
    }
    total_extra.insert(
        "provisional".into(),
        json!(cash["total_eval_provisional"].as_bool() == Some(true)),
    );
    if cash["total_eval_provisional"].as_bool() == Some(true) {
        total_extra.insert(
            "provisional_reason".into(),
            cash["total_eval_provisional_reason"].clone(),
        );
    }
    let total_fig = figure(
        "총평가금액",
        &total_eval,
        total_as_of.clone(),
        total_yardstick,
        total_source,
        total_extra,
    );

    // ── since_opening ──
    let realized = inputs.realized.as_ref().map_err(|why| {
        blank::unjudgeable(format!("러너 원장을 읽지 못함 — {why}"), LOTS, "읽지 못함")
    });
    let opening: Result<&Opening, Value> = realized
        .as_ref()
        .map_err(Clone::clone)
        .and_then(|r| r.opening.as_ref().map_err(Clone::clone));
    let base = opening.as_ref().map(|o| o.amount).map_err(Clone::clone);
    let change: Result<Amt, Value> = match (&total_eval, &base) {
        (Ok(t), Ok(b)) => t.minus(*b).ok_or_else(overflow),
        (Err(why), _) | (_, Err(why)) => Err(why.clone()),
    };
    let change_pct = change
        .as_ref()
        .ok()
        .zip(base.as_ref().ok())
        .and_then(|(c, b)| pct(*c, *b));
    let mut since_extra = Map::new();
    since_extra.insert("pct".into(), json!(change_pct));
    since_extra.insert(
        "base".into(),
        base.as_ref().map_or(Value::Null, |b| json!(b.text())),
    );
    since_extra.insert("base_source".into(), json!("PAPER_OPENING_RECORD"));
    since_extra.insert("base_label".into(), json!("개설 기준(증권사 개설 기록)"));
    since_extra.insert(
        "base_at".into(),
        json!(opening.as_ref().ok().and_then(|o| at_ns(o.at_ns))),
    );
    if let Err(why) = &base {
        since_extra.insert("base_blank_reason".into(), why.clone());
        since_extra.insert("base_at_blank_reason".into(), why.clone());
    }
    if change.is_ok() && change_pct.is_none() {
        since_extra.insert(
            "pct_blank_reason".into(),
            blank::not_applicable("개설 기준이 0 이하 — 수익률을 내지 않음"),
        );
    }
    // 2026-10-28 (정민님 "진입가격과 수량만 알면 … 지금까지 실현손익이랑 합치면 현재까지 총 손익금액 실시간"):
    // the headline is `total_pnl`; this broker-NAV change is its reconciliation line.
    let since_fig = figure(
        "총평가 변동",
        &change,
        total_as_of.clone(),
        "총평가 변동 = 총평가금액 − 개설 기준(증권사가 개설 때 적은 예수금) — 총손익과의 대조",
        "PAPER_OPENING_RECORD",
        since_extra,
    );

    // ── unrealized ──
    let unrealized_pct = held
        .gross
        .as_ref()
        .ok()
        .zip(held.purchase.as_ref().ok())
        .and_then(|(g, p)| pct(*g, *p));
    let mut unreal_extra = Map::new();
    unreal_extra.insert("pct".into(), json!(unrealized_pct));
    unreal_extra.insert(
        "purchase".into(),
        held.purchase
            .as_ref()
            .map_or(Value::Null, |p| json!(p.text())),
    );
    unreal_extra.insert(
        "market_value".into(),
        held.value.as_ref().map_or(Value::Null, |v| json!(v.text())),
    );
    unreal_extra.insert("rows".into(), json!(held.rows.len()));
    unreal_extra.insert("marks_oldest_as_of".into(), json!(held.oldest));
    if let Err(why) = &held.purchase {
        unreal_extra.insert("purchase_blank_reason".into(), why.clone());
    }
    if let Err(why) = &held.value {
        unreal_extra.insert("market_value_blank_reason".into(), why.clone());
    }
    if held.gross.is_ok() && unrealized_pct.is_none() {
        unreal_extra.insert(
            "pct_blank_reason".into(),
            blank::not_applicable("보유 없음 · 매입금액 0 — 수익률을 내지 않음"),
        );
    }
    let unreal_fig = figure(
        "평가손익",
        &held.gross,
        holdings_as_of.clone(),
        "평가손익 = 보유수량 × 기준가 − 증권사 매입금액(평단 대비 · 수수료 전)",
        "BROKER_HOLDINGS_AT_MARK",
        unreal_extra,
    );

    // ── unrealized after fees ──
    let entry_fees = Amt::new(i128::from(account.open_fee_basis), scale);
    let after_fees: Result<Amt, Value> = match (&held.gross, &held.close_fees) {
        (Ok(g), Ok(f)) => g
            .minus(entry_fees)
            .and_then(|v| v.minus(*f))
            .ok_or_else(overflow),
        (Err(why), _) | (_, Err(why)) => Err(why.clone()),
    };
    let mut after_extra = Map::new();
    after_extra.insert("entry_fees".into(), json!(entry_fees.text()));
    after_extra.insert(
        "close_fees".into(),
        held.close_fees
            .as_ref()
            .map_or(Value::Null, |f| json!(f.text())),
    );
    if let Err(why) = &held.close_fees {
        after_extra.insert("close_fees_blank_reason".into(), why.clone());
    }
    let after_fig = figure(
        "수수료 뺀 평가손익",
        &after_fees,
        holdings_as_of.clone(),
        "수수료 뺀 평가손익 = 평가손익 − 보유 로트 매수 수수료(러너 원장) − 지금 판다고 친 매도 수수료·세금",
        "BROKER_HOLDINGS_AT_MARK_LESS_FEES",
        after_extra,
    );

    // ── realized ──
    let session = realized.as_ref().ok().and_then(|r| r.session);
    let session_basis = Value::from(if inputs.session.is_ok() {
        "MARKET_SESSION"
    } else {
        "MARKET_LOCAL_DATE"
    });
    let realized_as_of = realized.as_ref().ok().and_then(|r| at_ns(r.read_at_ns));
    let today: Result<(Amt, usize), Value> = realized
        .as_ref()
        .map_err(Clone::clone)
        .and_then(|r| r.today.clone());
    let mut today_extra = Map::new();
    today_extra.insert("session".into(), json!(session.map(ymd)));
    today_extra.insert("session_basis".into(), session_basis);
    if let Err(why) = &inputs.session {
        today_extra.insert(
            "session_basis_reason".into(),
            blank::not_applicable(format!(
                "거래소 달력이 오늘 세션을 답하지 못해 시장 현지 날짜로 셈 — {why}"
            )),
        );
    }
    today_extra.insert(
        "sells".into(),
        today.as_ref().map_or(Value::Null, |(_, n)| json!(n)),
    );
    let today_amount = today.as_ref().map(|(a, _)| *a).map_err(Clone::clone);
    let today_fig = figure(
        "오늘 실현",
        &today_amount,
        realized_as_of.clone(),
        "오늘 실현손익 = 오늘 매도마다 (매도 금액 − 평단 원가 − 수수료 · 세금), 러너 로트 원장 — 미지정 체결 · 수수료 정정 포함",
        "LOT_LEDGER_PER_FILL",
        today_extra,
    );
    // Since the opening: the ledger's stored figure (`execution_accounts.realized_pnl`, one row —
    // it moves with every fill, unnamed step and fee restatement) less the sells before the
    // opening, which the P&L page's since-opening set leaves out (KR: the 10-13 adopted 005930
    // round trip, −1,032).
    let stored = Amt::new(i128::from(account.realized_pnl), scale);
    let before_opening: Result<Amt, Value> = realized
        .as_ref()
        .map_err(Clone::clone)
        .and_then(|r| r.before_opening.clone());
    let since_amount: Result<Amt, Value> = match (&opening, &before_opening) {
        (Err(why), _) | (_, Err(why)) => Err(why.clone()),
        (Ok(_), Ok(before)) => stored.minus(*before).ok_or_else(overflow),
    };
    let mut since_r_extra = Map::new();
    since_r_extra.insert("sells".into(), Value::Null);
    since_r_extra.insert(
        "sells_blank_reason".into(),
        blank::not_applicable("누적 매도 건수는 세지 않음 — 원장에 저장된 계좌 실현손익을 읽음"),
    );
    since_r_extra.insert("stored".into(), json!(stored.text()));
    since_r_extra.insert(
        "before_opening".into(),
        before_opening
            .as_ref()
            .map_or(Value::Null, |b| json!(b.text())),
    );
    if let Err(why) = &before_opening {
        since_r_extra.insert("before_opening_blank_reason".into(), why.clone());
    }
    since_r_extra.insert(
        "from".into(),
        json!(opening.as_ref().ok().and_then(|o| at_ns(o.at_ns))),
    );
    let since_r_fig = figure(
        "누적 실현",
        &since_amount,
        realized_as_of.clone(),
        "누적 실현손익 = 러너 원장에 저장된 계좌 실현손익(매도마다 매도 금액 − 평단 원가 − 수수료 · 세금, 미지정 체결 · 수수료 정정 포함) − 개설 전 매도의 실현손익",
        "LOT_LEDGER_ACCOUNT_ROW",
        since_r_extra,
    );

    // ── fees today (the broker's) ──
    let day = &book["day"];
    let fees_today = match amt_of(&day["fees_today"]) {
        Some(fees) => Ok(fees),
        None => Err(reason_of(
            &day["fees_today_blank_reason"],
            "증권사 그날 수수료 없음",
        )),
    };
    // Beside it, the fee the runner's ledger holds for today's fills (the allocation rows plus
    // their `LOT_FEE` restatements — what the realized figures are net of).
    let ledger_fees: Result<Amt, Value> = realized
        .as_ref()
        .map_err(Clone::clone)
        .and_then(|r| r.fees_today.clone());
    let mut fees_extra = Map::new();
    fees_extra.insert(
        "ledger_amount".into(),
        ledger_fees
            .as_ref()
            .map_or(Value::Null, |f| json!(f.text())),
    );
    fees_extra.insert("ledger_label".into(), json!("러너 원장 수수료"));
    fees_extra.insert(
        "ledger_yardstick".into(),
        json!("러너 원장이 오늘 체결마다 든 수수료 · 세금의 합(수수료 정정 포함) — 실현손익이 뺀 수수료"),
    );
    if let Err(why) = &ledger_fees {
        fees_extra.insert("ledger_amount_blank_reason".into(), why.clone());
    }
    let fees_fig = figure(
        "오늘 수수료",
        &fees_today,
        holdings_as_of.clone(),
        "오늘 수수료 = 증권사가 적은 그날 수수료 합계(세금 포함)",
        "BROKER_DAY_FEES",
        fees_extra,
    );

    // ── the headline: total P&L, live ──
    // 정민님 2026-10-28 "진입가격과 수량만 알면 평가금액이랑 평가손익 바로 나오고 지금까지 실현손익이랑
    // 합치면 현재까지 총 손익금액 실시간": the realized since the opening (stored) + the unrealized after
    // fees on the broker rows at the marks — no NAV read, no ledger replay.
    let total_pnl: Result<Amt, Value> = match (&since_amount, &after_fees) {
        (Ok(r), Ok(u)) => r.plus(*u).ok_or_else(overflow),
        (Err(why), _) | (_, Err(why)) => Err(why.clone()),
    };
    let total_pct = total_pnl
        .as_ref()
        .ok()
        .zip(base.as_ref().ok())
        .and_then(|(t, b)| pct(*t, *b));
    let mut total_extra = Map::new();
    total_extra.insert("pct".into(), json!(total_pct));
    total_extra.insert(
        "base".into(),
        base.as_ref().map_or(Value::Null, |b| json!(b.text())),
    );
    total_extra.insert("base_label".into(), json!("개설 기준(증권사 개설 기록)"));
    if let Err(why) = &base {
        total_extra.insert("base_blank_reason".into(), why.clone());
    }
    if total_pnl.is_ok() && total_pct.is_none() {
        total_extra.insert(
            "pct_blank_reason".into(),
            match &base {
                Err(why) => why.clone(),
                Ok(_) => blank::not_applicable("개설 기준이 0 이하 — 수익률을 내지 않음"),
            },
        );
    }
    let total_pnl_fig = figure(
        "총손익",
        &total_pnl,
        holdings_as_of.clone(),
        "총손익 = 누적 실현 + 수수료 뺀 평가손익(보유수량 × (기준가 − 평단) − 보유 로트 매수 수수료 − 지금 판다고 친 매도 수수료 · 세금); 수익률 = ÷ 개설 기준 × 100",
        "REALIZED_PLUS_UNREALIZED_AFTER_FEES",
        total_extra,
    );

    // ── how they meet ──
    let gap: Result<Amt, Value> = match (&change, &total_pnl) {
        (Ok(c), Ok(t)) => c.minus(*t).ok_or_else(overflow),
        (Err(why), _) | (_, Err(why)) => Err(why.clone()),
    };
    let residual: Result<Amt, Value> = match (&gap, &held.close_fees) {
        (Ok(g), Ok(f)) => g.minus(*f).ok_or_else(overflow),
        (Err(why), _) | (_, Err(why)) => Err(why.clone()),
    };
    let mut basis = json!({
        "identity": "총평가 변동(총평가금액 − 개설 기준) = 총손익(누적 실현 + 수수료 뺀 평가손익) + 차이",
        "nav_change": change.as_ref().ok().map(|c| c.text()),
        "gap": gap.as_ref().ok().map(|g| g.text()),
        "gap_close_fees": held.close_fees.as_ref().ok().map(|f| f.text()),
        "gap_rest": residual.as_ref().ok().map(|r| r.text()),
        "gap_text": "차이 = 지금 판다고 친 매도 수수료 · 세금(아직 내지 않아 총평가금액에 없음) + 나머지(증권사 장부와 러너 원장의 차이 — 미지정 체결의 수수료 예산 · 정정 등, 그리고 총평가금액의 증권사 현재가와 평가손익의 기준가 차이)",
        "currency": account.currency,
        // What the realized figures read: the stored account row, today's fills, and the lots of
        // only these instruments (today's and the pre-opening sells') — never the whole ledger.
        "ledger_replayed": realized
            .as_ref()
            .map(|r| r.replayed.iter().cloned().collect::<Vec<_>>())
            .unwrap_or_default(),
    });
    let gap_why = gap.as_ref().err().cloned();
    let residual_why = residual.as_ref().err().cloned();
    let close_why = held.close_fees.as_ref().err().cloned();
    let change_why = change.as_ref().err().cloned();
    blank::reason_nulls(&mut basis, |key| match key {
        "nav_change" => change_why
            .clone()
            .unwrap_or_else(|| blank::not_applicable("해당 없음")),
        "gap" => gap_why
            .clone()
            .unwrap_or_else(|| blank::not_applicable("해당 없음")),
        "gap_close_fees" => close_why
            .clone()
            .unwrap_or_else(|| blank::not_applicable("해당 없음")),
        _ => residual_why
            .clone()
            .unwrap_or_else(|| blank::not_applicable("해당 없음")),
    });

    let mut out = json!({
        "account_id": account.account_id,
        "market": market,
        "currency": account.currency,
        "read_at": read_at,
        "total_pnl": total_pnl_fig,
        "total_eval": total_fig,
        "since_opening": since_fig,
        "unrealized": unreal_fig,
        "unrealized_after_fees": after_fig,
        "realized_today": today_fig,
        "realized_since_opening": since_r_fig,
        "fees_today": fees_fig,
        "holdings": held.rows,
        "basis": basis,
    });
    blank::reason_nulls(&mut out, |_| {
        blank::not_applicable("조회 시각을 RFC 3339 로 쓸 수 없음")
    });
    out
}

/// Each portfolio holding row (a lot) gains `pnl_row` — its instrument's row of the block's
/// `holdings[]` (`qty × 기준가 − 매입금액`, the block's `unrealized` per row) on the account's
/// first held lot of that instrument, so the column sums to the block's `unrealized`; another lot of
/// the same instrument, a lot not yet filled and a lot the broker holds no row of are blank with why.
pub(super) fn attach_rows(holdings: &mut [Value], block: &Value) {
    let rows = block["holdings"].as_array().cloned().unwrap_or_default();
    let block_why = block["blank_reason"]
        .as_str()
        .map(str::to_string)
        .or_else(|| {
            block["unrealized"]["blank_reason"]["text"]
                .as_str()
                .map(str::to_string)
        });
    let mut shown: Vec<usize> = Vec::new();
    for lot in holdings.iter_mut() {
        let Value::Object(map) = lot else {
            continue;
        };
        let held = map.get("held").and_then(Value::as_bool).unwrap_or_else(|| {
            map.get("qty")
                .and_then(Value::as_str)
                .is_some_and(|q| q != "0")
        });
        let instrument = map
            .get("instrument_id")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let symbol = map
            .get("symbol")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let found = rows.iter().position(|row| {
            row["instrument_id"].as_str() == Some(instrument.as_str())
                || row["symbol"]
                    .as_str()
                    .is_some_and(|s| super::display::same_symbol(s, &symbol))
        });
        let (value, why) = match found {
            _ if !held => (Value::Null, blank::not_applicable("체결 전 — 보유가 아님")),
            Some(index) if shown.contains(&index) => (
                Value::Null,
                blank::not_applicable(
                    "같은 종목의 첫 보유 줄에 종목 합으로 실음(증권사는 종목당 한 행)",
                ),
            ),
            Some(index) => {
                shown.push(index);
                (rows[index].clone(), Value::Null)
            }
            None => (
                Value::Null,
                match &block_why {
                    Some(why) => not_ready(why.clone()),
                    None => blank::unjudgeable(
                        "증권사 잔고에 이 종목 행 없음 — 체결 반영 전",
                        BROKER,
                        "행 없음",
                    ),
                },
            ),
        };
        map.insert("pnl_row".into(), value);
        map.insert("pnl_row_blank_reason".into(), why);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_second_lot_of_one_symbol_carries_no_second_row() {
        let block = json!({"holdings": [
            {"instrument_id": "KR:005930", "symbol": "005930", "unrealized": "100"},
            {"instrument_id": "KR:000660", "symbol": "000660", "unrealized": "-40"},
        ], "blank_reason": null, "unrealized": {"blank_reason": null}});
        let mut lots = vec![
            json!({"instrument_id": "KR:005930", "symbol": "005930", "held": true}),
            json!({"instrument_id": "KR:005930", "symbol": "005930", "held": true}),
            json!({"instrument_id": "KR:000660", "symbol": "000660", "held": false}),
            json!({"instrument_id": "KR:035720", "symbol": "035720", "held": true}),
        ];
        attach_rows(&mut lots, &block);
        assert_eq!(lots[0]["pnl_row"]["unrealized"], "100");
        assert!(lots[1]["pnl_row"].is_null());
        assert_eq!(lots[1]["pnl_row_blank_reason"]["code"], "NOT_APPLICABLE");
        assert!(lots[2]["pnl_row"].is_null());
        assert!(lots[3]["pnl_row"].is_null());
        assert_eq!(lots[3]["pnl_row_blank_reason"]["code"], "UNJUDGEABLE");
        // The shown rows sum to the block's: one row per instrument.
        let shown: i64 = lots
            .iter()
            .filter_map(|l| l["pnl_row"]["unrealized"].as_str())
            .map(|t| t.parse::<i64>().unwrap())
            .sum();
        assert_eq!(shown, 100);
    }

    /// The median of `runs` timings of `f`.
    fn median(runs: usize, f: &mut dyn FnMut()) -> std::time::Duration {
        let mut times: Vec<std::time::Duration> = (0..runs)
            .map(|_| {
                let at = std::time::Instant::now();
                f();
                at.elapsed()
            })
            .collect();
        times.sort();
        times[times.len() / 2]
    }

    /// Timing on a read-only copy of a live store, not run by default: `PNL_BENCH_DIR` = a
    /// directory holding `runtime.sqlite`, `execution.sqlite` and `paper_account_openings.jsonl`;
    /// `PNL_BENCH_NOW_NS` = the instant read at. Prints, per account, this producer's cost (what
    /// every poll pays) against the whole-ledger replay it replaced, and both figures.
    #[test]
    #[ignore]
    fn bench_the_ledger_figures_on_a_copy() {
        let Some(dir) = std::env::var_os("PNL_BENCH_DIR") else {
            return;
        };
        let dir = std::path::PathBuf::from(dir);
        let flags = rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY;
        let runtime = Connection::open_with_flags(dir.join("runtime.sqlite"), flags).unwrap();
        let exec = Connection::open_with_flags(dir.join("execution.sqlite"), flags).unwrap();
        let now: i64 = std::env::var("PNL_BENCH_NOW_NS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap();
        let accounts: Vec<read::Account> = {
            let mut stmt = runtime
                .prepare(
                    "SELECT account_id, market, currency, scale, opening_raw, cash_raw, \
                     reserved_raw, deployed_raw, open_fee_basis_raw, accrued_fee_raw, \
                     realized_pnl_raw, revision FROM execution_accounts ORDER BY account_id",
                )
                .unwrap();
            stmt.query_map([], |r| {
                Ok(read::Account {
                    account_id: r.get(0)?,
                    market: r.get(1)?,
                    currency: r.get(2)?,
                    scale: r.get(3)?,
                    opening: r.get(4)?,
                    cash: r.get(5)?,
                    reserved: r.get(6)?,
                    deployed: r.get(7)?,
                    open_fee_basis: r.get(8)?,
                    accrued_fee: r.get(9)?,
                    realized_pnl: r.get(10)?,
                    revision: r.get(11)?,
                })
            })
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap()
        };
        let mut poll = std::time::Duration::ZERO;
        for account in &accounts {
            let day =
                NaiveDate::parse_from_str(&local_date(&account.market, now).unwrap(), "%Y-%m-%d")
                    .unwrap();
            let mut new = None;
            let new_t = median(21, &mut || {
                new = Some(ledger_realized(
                    &runtime,
                    Some(&exec),
                    &dir,
                    account,
                    Ok(day),
                    now,
                ));
            });
            poll += new_t;
            let new = new.unwrap();
            let opened_at = new.opening.as_ref().map_or(i64::MIN, |o| o.at_ns);
            let mut old = None;
            let old_t = median(5, &mut || {
                let tx = runtime.unchecked_transaction().unwrap();
                let mut defects = Vec::new();
                let times = super::super::portfolio::fill_instants(
                    &tx,
                    Some(&exec),
                    &account.account_id,
                    &mut defects,
                )
                .unwrap();
                let fills = match super::super::pnl::account_fills(
                    &tx,
                    &times,
                    &account.account_id,
                    &mut defects,
                ) {
                    Ok(Ok(fills)) => fills,
                    _ => panic!("the full replay refused"),
                };
                old = Some(super::super::pnl::date_fills(
                    &fills,
                    &account.market,
                    opened_at,
                ));
            });
            let (realized, _, _) = old.unwrap();
            let (old_today, old_since) = match &realized {
                pnl::Realized::ByDate(days) => (
                    days.get(&day).map(|(a, n)| format!("{} ({n})", a.text())),
                    days.values()
                        .try_fold(Amt::new(0, 0), |acc, (a, _)| acc.plus(*a))
                        .map(Amt::text),
                ),
                pnl::Realized::Blank(why) => (Some(why.to_string()), None),
            };
            let scale = u8::try_from(account.scale).unwrap_or(0);
            let stored = Amt::new(i128::from(account.realized_pnl), scale);
            eprintln!(
                "BENCH {} new {new_t:?} (replayed {} instruments: {:?}) | full replay {old_t:?} | \
                 today new {:?} full {old_today:?} | since new {:?} (stored {} − before {:?}) full {old_since:?} | \
                 fees today new {:?}",
                account.account_id,
                new.replayed.len(),
                new.replayed,
                new.today
                    .as_ref()
                    .map(|(a, n)| format!("{} ({n})", a.text())),
                new.before_opening
                    .as_ref()
                    .ok()
                    .and_then(|b| stored.minus(*b))
                    .map(Amt::text),
                stored.text(),
                new.before_opening.as_ref().map(|b| b.text()),
                new.fees_today.as_ref().map(|f| f.text()),
            );
        }
        eprintln!("BENCH per poll (every account, this producer) {poll:?}");
    }
}
