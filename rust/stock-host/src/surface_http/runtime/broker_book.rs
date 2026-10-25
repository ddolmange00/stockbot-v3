//! The account as the broker states it (FIX-1025 E5, 정민님 2026-10-25 "보유 포지션 평단, 개수,
//! 현재가, 수익률, 평가금, 전체 시드 정확하게 불러와서 … 수수료도"): the `broker_book` block of
//! `ui.runtime_account.v1` (beside the selection's `broker`, the paper tab's fields), built on the importer tick from one small file — execd's
//! `paper_venue_status.json` (`venues[].broker_cash`, the cash observation execd last published
//! to the runner, rewritten on every broker read).
//!
//! | field | source |
//! |---|---|
//! | `cash` | `broker_cash` as [`super::paper`] restates it: 예수금 (`deposit`), 주문가능현금 (`orderable_cash`), 총평가금액 (`total_eval`, KR `tot_evlu_amt`; US once execd reads the US total), the answer's time, quality and TR |
//! | `holdings[]` | `broker_cash.balance.holdings` — each row the broker's own decimal text: 보유수량, 매입평균가, 현재가, 매입금액, 평가금액, 평가손익, 평가손익률 (`pnl_rate_pct`) |
//! | `day` | `broker_cash.balance` 의 그날 합계 — 수수료 (`fees_today`), 매수·매도 금액 (`buy_amount_today`, `sell_amount_today`), when execd states them |
//!
//! Nothing is computed here: no return, no share, no sum. A figure the broker did not state is
//! `null` with the reason (which answer, which field), never 0. The runner's own ledger
//! (`execution_accounts`, `runtime_valuation`) is not the account's truth on screen and is not
//! read here.

use serde_json::{Map, Value, json};

use super::RuntimeRead;
use super::paper::{broker_cash_json, money_text, venue_read};
use crate::surface_http::blank::{not_applicable, reason_nulls, unjudgeable};
use crate::surface_http::briefing::NameIndex;
use crate::surface_http::envelope::SourceFile;

/// The broker's figures of the day `day` carries, when execd states them (FIX-1025 A4).
pub const DAY_FIELDS: [&str; 3] = ["fees_today", "buy_amount_today", "sell_amount_today"];

/// The holding row's broker texts, in the order the row carries them.
const HOLDING_FIELDS: [&str; 8] = [
    "avg_price",
    "price",
    "purchase_amount",
    "eval_amount",
    "pnl",
    "pnl_rate_pct",
    "qty",
    "orderable_qty",
];

/// The `broker_book` block of `account_id` (deployment `index`), and execd's status file as a source.
pub fn block(
    read: &RuntimeRead,
    index: usize,
    market: &str,
    account_id: &str,
    currency: &str,
    names: &NameIndex,
) -> (Value, SourceFile) {
    let now_ns = read.now_ns();
    let deployment = &read.deployments[index];
    let decl = read.instruments.paper_decl(account_id);
    let venue = venue_read(&deployment.state_dir, account_id, decl, now_ns);
    let (cash, cash_reason) = broker_cash_json(&venue, currency, now_ns);
    let balance = venue
        .entry
        .as_ref()
        .and_then(|entry| entry.get("broker_cash"))
        .and_then(|cash| cash.get("balance"))
        .filter(|balance| balance.is_object());
    let source_tr = balance
        .and_then(|b| b.get("source_tr"))
        .and_then(Value::as_str)
        .unwrap_or("잔고 응답");
    let holdings: Value = match balance.map(|b| b.get("holdings")) {
        None => Value::Null,
        Some(None) => Value::Array(Vec::new()),
        Some(Some(rows)) => Value::Array(
            rows.as_array()
                .into_iter()
                .flatten()
                .map(|row| holding_row(row, market, names))
                .collect(),
        ),
    };
    let holdings_why = match (&cash, balance) {
        (Value::Null, _) => cash_reason
            .clone()
            .map(Value::String)
            .unwrap_or(Value::Null),
        (_, None) => json!(
            "집행기가 신선한 잔고 응답을 싣지 않음 — 잔고 조회가 아직 없거나 허용 시간보다 오래됨"
        ),
        _ => Value::Null,
    };
    let mut day = Map::new();
    for key in DAY_FIELDS {
        let text = balance.and_then(|b| b.get(key)).and_then(money_text);
        day.insert(key.into(), text.map_or(Value::Null, Value::String));
    }
    let mut day = Value::Object(day);
    reason_nulls(&mut day, |key| match balance {
        None => unjudgeable(
            "집행기가 신선한 잔고 응답을 싣지 않아 그날 합계도 없음",
            "paper_venue_status.json broker_cash.balance",
            "값 없음",
        ),
        Some(_) if key == "fees_today" && market == "US" => unjudgeable(
            "증권사 모의 해외 잔고 응답에는 그날 수수료 칸이 없음 — 0 이 아니라 증권사가 적지 않은 값",
            "paper_venue_status.json broker_cash.balance",
            "칸 없음",
        ),
        Some(_) => unjudgeable(
            format!(
                "{source_tr} 응답의 그날 합계({}) 를 집행기가 싣지 않음 — 증권사 합계를 싣기 전 집행기 빌드",
                day_word(key)
            ),
            "paper_venue_status.json broker_cash.balance",
            "칸 없음",
        ),
    });
    // The US total: the broker's totals block is shown as written, but its currency is not yet
    // verified (exec, 10-25) — the total stays empty with that reason, never 0.
    let mut cash = cash;
    if market == "US" && cash.is_object() && cash.get("total_eval").is_none_or(Value::is_null) {
        cash["total_eval_blank_reason"] = unjudgeable(
            "미장 총평가금액은 비워 둠 — 증권사 계좌 합계 칸의 통화를 집행기가 아직 확인하지 않음(0 이 아님)",
            "paper_venue_status.json broker_cash.balance.account_totals",
            "통화 미확인",
        );
    }
    let mut out = json!({
        "account_id": account_id,
        "currency": currency,
        "cash": cash,
        "cash_blank_reason": cash_reason,
        "holdings": holdings,
        "holdings_blank_reason": holdings_why,
        "holdings_as_of": balance
            .and_then(|b| b.get("as_of_ns"))
            .and_then(Value::as_i64)
            .and_then(super::at_ns),
        "holdings_source_tr": balance.and_then(|b| b.get("source_tr")).cloned().unwrap_or(Value::Null),
        "day": day,
        "venue_state": venue.json.get("state").cloned().unwrap_or(Value::Null),
        "file": venue.json.get("file").cloned().unwrap_or(Value::Null),
    });
    reason_nulls(&mut out, |key| match key {
        "cash" => json!(cash_reason.clone().unwrap_or_default()),
        "holdings_as_of" | "holdings_source_tr" => unjudgeable(
            "집행기가 신선한 잔고 응답을 싣지 않음",
            "paper_venue_status.json broker_cash.balance",
            "값 없음",
        ),
        "venue_state" | "file" => json!(
            venue.json["blank_reason"]
                .as_str()
                .unwrap_or("집행기 모의 거래처 상태 없음")
        ),
        _ => not_applicable("해당 없음"),
    });
    (out, venue.file)
}

fn day_word(key: &str) -> &'static str {
    match key {
        "fees_today" => "수수료",
        "buy_amount_today" => "매수 금액",
        "sell_amount_today" => "매도 금액",
        _ => "합계",
    }
}

fn holding_word(key: &str) -> &'static str {
    match key {
        "avg_price" => "매입평균가",
        "price" => "현재가",
        "purchase_amount" => "매입금액",
        "eval_amount" => "평가금액",
        "pnl" => "평가손익",
        "pnl_rate_pct" => "평가손익률",
        "qty" => "보유수량",
        "orderable_qty" => "주문가능수량",
        _ => "값",
    }
}

/// One broker holding row with its name; the figures as the broker stated them.
fn holding_row(row: &Value, market: &str, names: &NameIndex) -> Value {
    let symbol = row.get("symbol").and_then(Value::as_str);
    let (name, name_why) = super::named(names, Some(market), symbol);
    let mut out = Map::new();
    out.insert("symbol".into(), json!(symbol));
    out.insert("name".into(), name);
    for key in HOLDING_FIELDS {
        out.insert(key.into(), row.get(key).cloned().unwrap_or(Value::Null));
    }
    let mut out = Value::Object(out);
    reason_nulls(&mut out, |key| match key {
        "name" => json!(
            name_why
                .clone()
                .unwrap_or_else(|| "이름 사전에 없음".to_string())
        ),
        _ => unjudgeable(
            format!(
                "증권사 잔고 응답이 이 종목의 {} 를 적지 않음",
                holding_word(key)
            ),
            "paper_venue_status.json broker_cash.balance.holdings",
            "값 없음",
        ),
    });
    out
}

/// The broker's holding row of `symbol` in `market`'s default account, or why there is none (the
/// entry opinion's `holding`, `crate::report::opinion`).
pub fn holding_of(read: &RuntimeRead, market: &str, symbol: &str, names: &NameIndex) -> Value {
    let (index, account) = match read.select_account(market, None) {
        Ok(found) => found,
        Err(why) => return json!({"held": null, "row": null, "blank_reason": why}),
    };
    let (book, _) = block(
        read,
        index,
        market,
        &account.account_id,
        &account.currency,
        names,
    );
    match book["holdings"].as_array() {
        None => json!({"held": null, "row": null,
            "blank_reason": book["holdings_blank_reason"].clone()}),
        Some(rows) => {
            let row = rows
                .iter()
                .find(|r| r["symbol"].as_str() == Some(symbol))
                .cloned();
            json!({
                "held": row.is_some(),
                "row": row,
                "as_of": book["holdings_as_of"].clone(),
                "blank_reason": null,
            })
        }
    }
}
