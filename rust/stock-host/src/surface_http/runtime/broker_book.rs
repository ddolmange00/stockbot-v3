//! The account as the broker states it (FIX-1025 E5, 정민님 2026-10-25 "보유 포지션 평단, 개수,
//! 현재가, 수익률, 평가금, 전체 시드 정확하게 불러와서 … 수수료도"): the `broker_book` block of
//! `ui.runtime_account.v1` (beside the selection's `broker`, the paper tab's fields), built on the importer tick from one small file — execd's
//! `paper_venue_status.json` (`venues[].broker_cash`, the cash observation execd last published
//! to the runner, rewritten on every broker read).
//!
//! | field | source |
//! |---|---|
//! | `cash` | `broker_cash` as [`super::paper`] restates it: 예수금 (`deposit`), 주문가능현금 (`orderable_cash`), 총평가금액 (`total_eval`, KR `tot_evlu_amt`; US the broker's dollar pieces added — Σ 평가금액 + 주문가능현금 + 미체결 매수 금액, `total_eval_basis`), the answer's time, quality and TR |
//! | `holdings[]` | `broker_cash.balance.holdings` — each row the broker's own decimal text: 보유수량, 매입평균가, 현재가, 매입금액, 평가금액, 평가손익, 평가손익률 (`pnl_rate_pct`) |
//! | `day` | `broker_cash.balance` 의 그날 합계 — 수수료 (`fees_today`), 매수·매도 금액 (`buy_amount_today`, `sell_amount_today`), when execd states them |
//! | `pnl_total` | the holdings' P&L in one figure — Σ 평가손익 and Σ 매입금액 of the rows above, and their rate ([`holdings_pnl`]) |
//!
//! Two figures are derived here and nothing else, both from the broker's own texts only (정민님
//! 2026-10-27): `pnl_total` ("포폴에 수익 퍼센트도 나오는거지? … 없으면 당연히 있어야하는 기능이니까
//! 추가해놔") — the sums of the rows' 평가손익 / 매입금액 / 평가금액 and the rate between them — and the
//! US `cash.total_eval` ("왜 미장은 총 평가금액이 없냐") — those holdings' value + 주문가능현금 +
//! 미체결 매수 금액. No share, no other sum.
//! A figure the broker did not state is `null` with the reason (which answer, which field), never 0.
//! The runner's own ledger (`execution_accounts`) is not the account's truth on screen and is not
//! read here.

use serde_json::{Map, Value, json};

use super::RuntimeRead;
use super::display::BrokerRows;
use super::paper::{Exact, broker_cash_json, money_text, venue_read};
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
    let (block, file, _) = block_marked(read, index, market, account_id, currency, names);
    (block, file)
}

/// [`block`], and its holding rows as a mark source of the symbols the account holds
/// (`display::BROKER_ROW`) — the same answer the block shows (no second read), only when the
/// block carries the broker's rows with their answer's instant and nothing against them.
pub(super) fn block_marked(
    read: &RuntimeRead,
    index: usize,
    market: &str,
    account_id: &str,
    currency: &str,
    names: &NameIndex,
) -> (Value, SourceFile, Option<BrokerRows>) {
    block_in_marked(
        &read.deployments[index].state_dir,
        read.instruments.paper_decl(account_id),
        read.now_ns(),
        market,
        account_id,
        currency,
        names,
    )
}

/// [`block`] of the deployment at `state_dir` (`decl` = the account's paper declaration) at
/// `now_ns`, for a request-time read that holds no poll (`ui.runtime_pnl.v1`'s provisional
/// total).
pub(super) fn block_in(
    state_dir: &std::path::Path,
    decl: Option<&super::read::PaperDecl>,
    now_ns: i64,
    market: &str,
    account_id: &str,
    currency: &str,
    names: &NameIndex,
) -> (Value, SourceFile) {
    let (block, file, _) =
        block_in_marked(state_dir, decl, now_ns, market, account_id, currency, names);
    (block, file)
}

/// [`block_in`] and [`block_marked`]'s mark rows.
fn block_in_marked(
    state_dir: &std::path::Path,
    decl: Option<&super::read::PaperDecl>,
    now_ns: i64,
    market: &str,
    account_id: &str,
    currency: &str,
    names: &NameIndex,
) -> (Value, SourceFile, Option<BrokerRows>) {
    let venue = venue_read(state_dir, account_id, decl, now_ns);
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
    let pnl_total = match holdings.as_array() {
        Some(rows) => holdings_pnl(rows),
        None => Value::Null,
    };
    // The US total (정민님 2026-10-27 "왜 미장은 총 평가금액이 없냐" · "핵심인건데"): KIS 모의 해외
    // states none in dollars — its totals block is KRW-scale and mixes currencies, so it is not
    // read — and funds the account as orderable USD (USD deposit 0). So the total is the broker's
    // own dollar pieces added: the holdings' value (Σ 평가금액 of the rows), the orderable cash
    // (`VTTS3007R`) and the cash today's working buys hold (execd's `unfilled_buy_amount`,
    // `VTTS3035R`). A missing piece leaves it empty with the pieces there are — never a partial
    // total.
    let mut cash = cash;
    if market == "US" && cash.is_object() && cash.get("total_eval").is_none_or(Value::is_null) {
        us_total_eval(
            &mut cash,
            pnl_total["eval"].as_str(),
            balance
                .and_then(|b| b.get("unfilled_buy_amount"))
                .and_then(money_text),
            balance
                .and_then(|b| b.get("as_of_ns"))
                .and_then(Value::as_i64)
                .and_then(super::at_ns)
                .map_or(Value::Null, Value::String),
        );
    }
    let mut out = json!({
        "account_id": account_id,
        "currency": currency,
        "cash": cash,
        "cash_blank_reason": cash_reason,
        "pnl_total": pnl_total,
        "holdings": holdings,
        "holdings_blank_reason": holdings_why.clone(),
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
        "pnl_total" => holdings_why.clone(),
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
    // The rows the block shows, as the held symbols' mark source (`display::BROKER_ROW`): the
    // balance answer's own rows (with the instrument execd resolved) at its instant — only when the
    // block states nothing against them.
    let marks = balance.filter(|_| holdings_why.is_null()).and_then(|b| {
        let at = b.get("as_of_ns").and_then(Value::as_i64)?;
        let rows = b.get("holdings").and_then(Value::as_array);
        Some(BrokerRows::new(
            market,
            at,
            rows.map_or(&[][..], Vec::as_slice),
        ))
    });
    (out, venue.file, marks)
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

/// The US `cash.total_eval` from the broker's dollar pieces (see [`block`]): Σ 평가금액 of the
/// holding rows (`holdings_eval`), the orderable cash already in `cash`, and `unfilled` — the cash
/// working buys hold. All three or none: a missing piece leaves the total null with the pieces
/// named.
fn us_total_eval(
    cash: &mut Value,
    holdings_eval: Option<&str>,
    unfilled: Option<String>,
    as_of: Value,
) {
    let parts = [
        ("보유 평가금액 합", holdings_eval.map(str::to_string)),
        (
            "주문가능현금",
            cash["orderable_cash"].as_str().map(str::to_string),
        ),
        ("미체결 매수 금액", unfilled),
    ];
    let total = parts.iter().try_fold(Exact::default(), |acc, (_, text)| {
        acc.add(Exact::parse(text.as_deref()?)?)
    });
    if let Some(total) = total {
        cash["total_eval"] = json!(total.text());
        cash["total_eval_basis"] = json!(
            "보유 평가금액 합 + 주문가능현금 + 미체결 매수 금액 — 증권사 달러 값을 서버가 더함(모의 해외는 달러 총평가금액을 적지 않음)"
        );
        cash["total_eval_as_of"] = as_of;
        if let Some(map) = cash.as_object_mut() {
            map.remove("total_eval_blank_reason");
        }
        return;
    }
    let have: Vec<String> = parts
        .iter()
        .filter_map(|(name, text)| text.as_ref().map(|t| format!("{name} {t}")))
        .collect();
    let missing: Vec<&str> = parts
        .iter()
        .filter(|(_, text)| text.is_none())
        .map(|(name, _)| *name)
        .collect();
    let missing = if missing.is_empty() {
        "읽을 수 있는 금액 글자".to_string()
    } else {
        missing.join(" · ")
    };
    cash["total_eval_blank_reason"] = unjudgeable(
        format!(
            "미장 총평가금액을 내지 않음 — {missing} 값이 없음(있는 값: {}) · 일부만 더하지 않음",
            if have.is_empty() {
                "없음".to_string()
            } else {
                have.join(" · ")
            }
        ),
        "paper_venue_status.json broker_cash",
        "값 없음",
    );
}

/// The holdings' P&L in one figure (`pnl_total`, 정민님 2026-10-27): Σ 평가손익, Σ 매입금액 and
/// Σ 평가금액 of the broker rows (`holding_row` output — the broker's own texts) and the rate
/// Σ평가손익 ÷ Σ매입금액 in % to two places, truncated toward zero. A row missing a figure leaves
/// that sum (and the rate, when it is 평가손익 or 매입금액) empty with the row named — never a
/// partial sum. No rows = nothing held.
fn holdings_pnl(rows: &[Value]) -> Value {
    let mut out = json!({
        "pnl": null,
        "purchase": null,
        "eval": null,
        "rate_pct": null,
        "rows": rows.len(),
        "basis": "증권사 보유 행 합계 — 평가손익 합 ÷ 매입금액 합",
    });
    if rows.is_empty() {
        reason_nulls(&mut out, |_| {
            not_applicable("보유 없음 — 더할 보유 행이 없음")
        });
        return out;
    }
    let sum = |key: &str| -> Result<Exact, String> {
        rows.iter().try_fold(Exact::default(), |acc, row| {
            let who = row["name"]
                .as_str()
                .or_else(|| row["symbol"].as_str())
                .unwrap_or("—");
            let value = row[key]
                .as_str()
                .and_then(Exact::parse)
                .ok_or_else(|| format!("{who} 의 {}", holding_word(key)))?;
            acc.add(value)
                .ok_or_else(|| format!("{} 합이 자릿수를 넘음", holding_word(key)))
        })
    };
    let (pnl, purchase, eval) = (sum("pnl"), sum("purchase_amount"), sum("eval_amount"));
    if let Ok(v) = &pnl {
        out["pnl"] = json!(v.text());
    }
    if let Ok(v) = &purchase {
        out["purchase"] = json!(v.text());
    }
    if let Ok(v) = &eval {
        out["eval"] = json!(v.text());
    }
    // A missing row figure names the row; the rate also stops at a zero purchase sum.
    let missing = |r: &Result<Exact, String>| {
        r.as_ref().err().map(|who| {
            format!("증권사 잔고 응답이 {who} 를 적지 않아 합계를 내지 않음 — 일부만 더하지 않음")
        })
    };
    let rate = match (&pnl, &purchase) {
        (Ok(p), Ok(base)) => p
            .ratio_bp(*base)
            .ok_or_else(|| "매입금액 합이 0 이라 수익률을 내지 않음".to_string()),
        (Err(_), _) => Err(missing(&pnl).unwrap_or_default()),
        (_, Err(_)) => Err(missing(&purchase).unwrap_or_default()),
    };
    if let Ok(bp) = &rate {
        let abs = bp.unsigned_abs();
        out["rate_pct"] = json!(format!(
            "{}{}.{:02}",
            if *bp < 0 { "-" } else { "" },
            abs / 100,
            abs % 100
        ));
    }
    let reasons = [
        ("pnl", missing(&pnl)),
        ("purchase", missing(&purchase)),
        ("eval", missing(&eval)),
        ("rate_pct", rate.err()),
    ];
    reason_nulls(&mut out, |key| {
        let text = reasons
            .iter()
            .find(|(k, _)| *k == key)
            .and_then(|(_, w)| w.clone())
            .unwrap_or_else(|| "증권사 보유 행 합계를 내지 않음".to_string());
        unjudgeable(
            text,
            "paper_venue_status.json broker_cash.balance.holdings",
            "값 없음",
        )
    });
    out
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

#[cfg(test)]
mod tests {
    use super::*;

    fn row(name: &str, pnl: Option<&str>, purchase: &str, eval: &str) -> Value {
        json!({"symbol": name, "name": name, "pnl": pnl, "purchase_amount": purchase, "eval_amount": eval})
    }

    #[test]
    fn pnl_total_sums_the_broker_rows_and_rates_over_the_purchase_sum() {
        let rows = [
            row("NC", Some("71000"), "14199500", "14270500"),
            row("SFA", Some("-353250"), "14052150", "13698900"),
        ];
        let out = holdings_pnl(&rows);
        assert_eq!(out["pnl"], "-282250");
        assert_eq!(out["purchase"], "28251650");
        assert_eq!(out["eval"], "27969400");
        // -282250 / 28251650 = -0.999 % → truncated toward zero to two places.
        assert_eq!(out["rate_pct"], "-0.99");
        assert_eq!(out["rows"], 2);
        assert!(out.get("pnl_blank_reason").is_none_or(Value::is_null));
    }

    #[test]
    fn a_row_without_pnl_leaves_the_sum_and_rate_empty_with_the_row_named() {
        let rows = [
            row("NC", Some("71000"), "14199500", "14270500"),
            row("HMM", None, "9623250", "9538650"),
        ];
        let out = holdings_pnl(&rows);
        assert!(out["pnl"].is_null());
        assert!(out["rate_pct"].is_null());
        assert_eq!(out["purchase"], "23822750");
        let why = out["pnl_blank_reason"].to_string();
        assert!(why.contains("HMM 의 평가손익"), "{why}");
        assert!(out["rate_pct_blank_reason"].to_string().contains("HMM"));
    }

    #[test]
    fn no_rows_is_nothing_held() {
        let out = holdings_pnl(&[]);
        assert!(out["pnl"].is_null());
        assert!(out["pnl_blank_reason"].to_string().contains("보유 없음"));
    }
}

#[cfg(test)]
mod us_total_tests {
    use super::*;

    #[test]
    fn the_us_total_is_holdings_value_plus_orderable_cash_plus_working_buys() {
        let mut cash = json!({"orderable_cash": "44343.3300", "total_eval": null,
            "total_eval_blank_reason": "x"});
        us_total_eval(
            &mut cash,
            Some("49432.54000000"),
            Some("4881.8600".to_string()),
            json!("2026-10-27T07:16:00Z"),
        );
        assert_eq!(cash["total_eval"], "98657.73000000");
        assert!(
            cash["total_eval_basis"]
                .as_str()
                .unwrap()
                .starts_with("보유 평가금액 합 + 주문가능현금 + 미체결 매수 금액")
        );
        assert_eq!(cash["total_eval_as_of"], "2026-10-27T07:16:00Z");
        assert!(cash.get("total_eval_blank_reason").is_none());
    }

    #[test]
    fn a_missing_piece_leaves_the_us_total_empty_with_the_pieces_named() {
        let mut cash = json!({"orderable_cash": "44343.3300", "total_eval": null});
        us_total_eval(&mut cash, Some("49432.54"), None, Value::Null);
        assert!(cash["total_eval"].is_null());
        let why = cash["total_eval_blank_reason"].to_string();
        assert!(why.contains("미체결 매수 금액 값이 없음"), "{why}");
        assert!(why.contains("보유 평가금액 합 49432.54"), "{why}");
        assert!(why.contains("주문가능현금 44343.3300"), "{why}");
    }
}
