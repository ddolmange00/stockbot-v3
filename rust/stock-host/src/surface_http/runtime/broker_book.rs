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
//! | `holdings_total` | the holdings' sums — Σ 매입금액 and Σ 평가금액 of the rows above ([`holdings_total`]); the holdings' P&L is the answer's `pnl` block (`account_pnl`), not a sum of the broker's 평가손익 |
//!
//! Two figures are derived here and nothing else, both from the broker's own texts only:
//! `holdings_total` — the sums of the rows' 매입금액 / 평가금액 (the rows' 평가손익 sum and rate went with
//! 2026-10-28's one P&L producer, the answer's `pnl` block) — and the US `cash.total_eval` (정민님
//! 2026-10-27 "왜 미장은 총 평가금액이 없냐") — those holdings' value + 주문가능현금 + 미체결 매수 금액.
//! No share, no other sum.
//! A figure the broker did not state is `null` with the reason (which answer, which field), never 0.
//! The runner's own ledger (`execution_accounts`) is not the account's truth on screen and is not
//! read here.
//!
//! **A US total between the close and its close row is provisional** (2026-10-28): KIS 모의 해외
//! hands the cash its cancelled and expired buys held back to 주문가능현금 only in its KST morning
//! batch, so from the US close until the runner records the session's close
//! (`composition::lot_notes`, 07:45 KST at the earliest) the composed total may leave that cash
//! out. Such a total keeps its figure with `total_eval_provisional: true` and the cause in
//! `total_eval_provisional_reason` ([`UnsettledUsClose`]).

use chrono::NaiveDate;
use serde_json::{Map, Value, json};
use stock_data::calendar::MarketCalendar;
use stock_domain::market::MarketId;

use super::RuntimeRead;
use super::display::BrokerRows;
use super::paper::{Exact, broker_cash_json, money_text, venue_read};
use crate::surface_http::blank::{not_applicable, not_ready, reason_nulls, unjudgeable};
use crate::surface_http::briefing::NameIndex;
use crate::surface_http::envelope::SourceFile;

/// A KIS 모의 US session that has closed and whose close row the runner has not recorded yet
/// (`composition::lot_notes`, module doc): until it does, a US total read after that close is
/// provisional.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct UnsettledUsClose {
    /// The session (its New York date).
    pub session: NaiveDate,
    /// Its regular close, wall ns.
    pub close_ns: i64,
    /// The first instant its close row may be read at (`composition::us_settle_floor_ns`).
    pub floor_ns: i64,
}

impl UnsettledUsClose {
    /// The last US session `calendar` has completed by `now_ns`, unless `recorded` — the newest
    /// session the account has a close row of — is it or later. `None` when the calendar cannot
    /// answer.
    pub(super) fn at(
        calendar: &dyn MarketCalendar,
        now_ns: i64,
        recorded: Option<NaiveDate>,
    ) -> Option<UnsettledUsClose> {
        let session = calendar.latest_completed_session(now_ns).ok()??;
        if recorded.is_some_and(|recorded| recorded >= session) {
            return None;
        }
        let close_ns = stock_data::resample::session_interval(
            stock_domain::arrow_schema::Timeframe::D1,
            calendar,
            session,
        )
        .ok()??
        .end_ns;
        Some(UnsettledUsClose {
            session,
            close_ns,
            floor_ns: crate::composition::us_settle_floor_ns(close_ns)?,
        })
    }

    /// [`UnsettledUsClose::at`] for `account_id` of the deployment `index` of `read`: the
    /// deployment's US calendar, and the newest close row its `runtime.sqlite` read states.
    fn of_read(read: &RuntimeRead, index: usize, account_id: &str) -> Option<UnsettledUsClose> {
        let (shadow, _) = crate::surface_http::outlook::shadow(&read.config).ok()?;
        let calendar = shadow.market_calendar(MarketId::Us)?;
        let recorded = read.deployments[index]
            .facts
            .as_ref()
            .and_then(|facts| facts.account_days.get(account_id).copied());
        UnsettledUsClose::at(calendar.as_ref(), read.now_ns(), recorded)
    }

    /// [`UnsettledUsClose::at`] for a request-time read of `account_id` (the portfolio answer):
    /// the deployment's US calendar, and the newest close row `runtime` (its `runtime.sqlite`)
    /// holds of the account.
    pub(super) fn of_runtime(
        config: &super::RuntimeConfig,
        runtime: &rusqlite::Connection,
        account_id: &str,
        now_ns: i64,
    ) -> Option<UnsettledUsClose> {
        let (shadow, _) = crate::surface_http::outlook::shadow(config).ok()?;
        let calendar = shadow.market_calendar(MarketId::Us)?;
        let recorded: Option<String> = runtime
            .query_row(
                "SELECT max(session) FROM account_day WHERE account_id = ?1",
                [account_id],
                |row| row.get(0),
            )
            .ok()
            .flatten();
        let recorded = recorded.and_then(|s| NaiveDate::parse_from_str(&s, "%Y-%m-%d").ok());
        UnsettledUsClose::at(calendar.as_ref(), now_ns, recorded)
    }

    /// Why a US total read at `as_of_ns` is provisional: `None` unless it is a read of this
    /// session (its New York date) at or after its close.
    pub(super) fn reason(&self, as_of_ns: i64) -> Option<Value> {
        let read_on = super::local_date("US", as_of_ns)?;
        if read_on != self.session.format("%Y-%m-%d").to_string() || as_of_ns < self.close_ns {
            return None;
        }
        Some(not_ready(self.words(as_of_ns), None, None, ""))
    }

    /// The cause in the owner's words for a read at `as_of_ns`: before the settle floor KIS's
    /// batch has not run (the expired and cancelled buys' cash not back yet); from it the runner
    /// waits for the cash to stand still with nothing working.
    pub(super) fn words(&self, as_of_ns: i64) -> String {
        if as_of_ns < self.floor_ns {
            format!(
                "증권사 정산 전 — {} 마감 뒤 만료·취소된 매수 주문에 묶인 금액이 아직 주문가능현금에 \
                 돌아오지 않았을 수 있음(KIS 모의 해외는 KST 아침 일괄 정산 · 마감 기록은 07:45 KST 이후)",
                self.session
            )
        } else {
            format!(
                "마감 기록 전 — 증권사 정산 뒤 주문가능현금이 5분간 그대로이고 집행기에 작동 중인 주문이 \
                 없을 때 {} 마감 기록을 남김",
                self.session
            )
        }
    }
}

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
    let read = block_marked(read, index, market, account_id, currency, names);
    (read.block, read.file)
}

/// One read of execd's status file for an account: the `broker_book` block, the file, its holding
/// rows as the held symbols' mark source, and the raw balance answer they came from.
pub(super) struct BookRead {
    /// The `broker_book` block.
    pub(super) block: Value,
    /// execd's status file as a source.
    pub(super) file: SourceFile,
    /// The holding rows as a mark source (`display::BROKER_ROW`), when the block states nothing
    /// against them.
    pub(super) marks: Option<BrokerRows>,
    /// The raw `broker_cash.balance` of the same read (`holdings[]` as
    /// `crate::execution::BrokerHoldingFacts`, `as_of_ns`), when execd carried one — the `pnl`
    /// block values the rows at the marks from it (`account_pnl`).
    pub(super) balance: Option<Value>,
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
) -> BookRead {
    let unsettled = if market == "US" {
        UnsettledUsClose::of_read(read, index, account_id)
    } else {
        None
    };
    block_in_marked(
        &read.deployments[index].state_dir,
        read.instruments.paper_decl(account_id),
        read.now_ns(),
        market,
        account_id,
        currency,
        names,
        unsettled,
    )
}

/// [`block`] of the deployment at `state_dir` (`decl` = the account's paper declaration) at
/// `now_ns`, for a request-time read that holds no poll (`ui.runtime_pnl.v1`'s provisional
/// total); `unsettled` = the US session closed and not yet recorded, when there is one.
#[allow(clippy::too_many_arguments)]
pub(super) fn block_in(
    state_dir: &std::path::Path,
    decl: Option<&super::read::PaperDecl>,
    now_ns: i64,
    market: &str,
    account_id: &str,
    currency: &str,
    names: &NameIndex,
    unsettled: Option<UnsettledUsClose>,
) -> (Value, SourceFile) {
    let read = block_in_marked(
        state_dir, decl, now_ns, market, account_id, currency, names, unsettled,
    );
    (read.block, read.file)
}

/// [`block_in`] with its mark rows and raw balance ([`BookRead`]): a request-time answer's one
/// read of the broker (the portfolio answer's `capital`, `pnl` and marks).
#[allow(clippy::too_many_arguments)]
pub(super) fn block_in_marked(
    state_dir: &std::path::Path,
    decl: Option<&super::read::PaperDecl>,
    now_ns: i64,
    market: &str,
    account_id: &str,
    currency: &str,
    names: &NameIndex,
    unsettled: Option<UnsettledUsClose>,
) -> BookRead {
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
    let holdings_total = match holdings.as_array() {
        Some(rows) => holdings_total(rows),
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
        let balance_at = balance
            .and_then(|b| b.get("as_of_ns"))
            .and_then(Value::as_i64);
        us_total_eval(
            &mut cash,
            holdings_total["eval"].as_str(),
            balance
                .and_then(|b| b.get("unfilled_buy_amount"))
                .and_then(money_text),
            balance_at
                .and_then(super::at_ns)
                .map_or(Value::Null, Value::String),
        );
        // Between the close and the session's close row the composed total is provisional.
        if let Some(reason) = balance_at
            .zip(unsettled)
            .and_then(|(at, unsettled)| unsettled.reason(at))
            .filter(|_| cash["total_eval"].is_string())
        {
            cash["total_eval_provisional"] = json!(true);
            cash["total_eval_provisional_reason"] = reason;
        }
    }
    let mut out = json!({
        "account_id": account_id,
        "currency": currency,
        "cash": cash,
        "cash_blank_reason": cash_reason,
        "holdings_total": holdings_total,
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
        "holdings_total" => holdings_why.clone(),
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
    let balance = balance.filter(|_| holdings_why.is_null()).cloned();
    BookRead {
        block: out,
        file: venue.file,
        marks,
        balance,
    }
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

/// The holdings' sums (`holdings_total`): Σ 매입금액 and Σ 평가금액 of the broker rows
/// (`holding_row` output — the broker's own texts) — what the `capital` block and the US total read.
/// A row missing a figure leaves that sum empty with the row named — never a partial sum. No rows =
/// nothing held. The holdings' P&L is the answer's `pnl` block (`account_pnl`, 2026-10-28), not a sum
/// of the broker's 평가손익 rows here.
fn holdings_total(rows: &[Value]) -> Value {
    let mut out = json!({
        "purchase": null,
        "eval": null,
        "rows": rows.len(),
        "basis": "증권사 보유 행 합계 — 매입금액 합 · 평가금액 합",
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
    let (purchase, eval) = (sum("purchase_amount"), sum("eval_amount"));
    if let Ok(v) = &purchase {
        out["purchase"] = json!(v.text());
    }
    if let Ok(v) = &eval {
        out["eval"] = json!(v.text());
    }
    // A missing row figure names the row.
    let missing = |r: &Result<Exact, String>| {
        r.as_ref().err().map(|who| {
            format!("증권사 잔고 응답이 {who} 를 적지 않아 합계를 내지 않음 — 일부만 더하지 않음")
        })
    };
    let reasons = [("purchase", missing(&purchase)), ("eval", missing(&eval))];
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
    fn holdings_total_sums_the_broker_rows() {
        let rows = [
            row("NC", Some("71000"), "14199500", "14270500"),
            row("SFA", Some("-353250"), "14052150", "13698900"),
        ];
        let out = holdings_total(&rows);
        assert_eq!(out["purchase"], "28251650");
        assert_eq!(out["eval"], "27969400");
        assert_eq!(out["rows"], 2);
        // The broker's 평가손익 rows are not summed here (the `pnl` block owns P&L).
        assert!(
            out.get("pnl").is_none() && out.get("rate_pct").is_none(),
            "{out}"
        );
    }

    #[test]
    fn a_row_without_a_figure_leaves_that_sum_empty_with_the_row_named() {
        let mut hmm = row("HMM", None, "9623250", "9538650");
        hmm["eval_amount"] = Value::Null;
        let rows = [row("NC", Some("71000"), "14199500", "14270500"), hmm];
        let out = holdings_total(&rows);
        assert!(out["eval"].is_null());
        assert_eq!(out["purchase"], "23822750");
        let why = out["eval_blank_reason"].to_string();
        assert!(why.contains("HMM 의 평가금액"), "{why}");
    }

    #[test]
    fn no_rows_is_nothing_held() {
        let out = holdings_total(&[]);
        assert!(out["eval"].is_null());
        assert!(out["eval_blank_reason"].to_string().contains("보유 없음"));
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

    fn utc(day: u32, hour: u32, minute: u32) -> i64 {
        NaiveDate::from_ymd_opt(2026, 10, day)
            .and_then(|date| date.and_hms_opt(hour, minute, 0))
            .and_then(|at| at.and_utc().timestamp_nanos_opt())
            .expect("an instant")
    }

    /// 2026-10-28 (정민님 07:39 KST, 총손익 +$728.09): the US session of 10-27 closed at 16:00 EDT
    /// (05:00 KST) and its close row is taken from 07:45 KST. A total read after that close is
    /// provisional until the row is in — before the floor because KIS's batch has not handed the
    /// expired and cancelled buys' cash back, from it because the runner waits for the cash to
    /// stand still — and a read before the close, or of the next New York date, is not.
    #[test]
    fn a_us_total_read_after_the_close_and_before_its_row_is_provisional_with_its_cause() {
        let close = UnsettledUsClose {
            session: NaiveDate::from_ymd_opt(2026, 10, 27).expect("a date"),
            close_ns: utc(27, 20, 0),
            floor_ns: crate::composition::us_settle_floor_ns(utc(27, 20, 0)).expect("a floor"),
        };
        assert_eq!(close.floor_ns, utc(27, 22, 45), "07:45 KST 10-28");
        assert_eq!(close.reason(utc(27, 19, 59)), None, "before the close");
        let before_batch = close.reason(utc(27, 20, 0)).expect("at the close");
        assert_eq!(before_batch["code"], "NOT_READY");
        let text = before_batch["text"].as_str().expect("words");
        assert!(text.starts_with("증권사 정산 전"), "{text}");
        assert!(text.contains("만료·취소된 매수 주문에 묶인 금액"), "{text}");
        let waiting = close.reason(utc(27, 22, 50)).expect("after the floor");
        assert!(
            waiting["text"]
                .as_str()
                .is_some_and(|t| t.starts_with("마감 기록 전")),
            "{waiting}"
        );
        // 00:30 EDT 10-28: the next New York date — a read of another session.
        assert_eq!(close.reason(utc(28, 4, 30)), None);

        // The composed total keeps its figure and carries the marker beside it.
        let mut cash = json!({"orderable_cash": "10962.6300", "total_eval": null});
        us_total_eval(
            &mut cash,
            Some("87329.5600"),
            Some("0.0000".to_string()),
            json!("2026-10-27T22:36:08Z"),
        );
        assert_eq!(cash["total_eval"], "98292.1900");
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
