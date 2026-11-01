//! The desk's AI insight (`ai_insight.v1`; DESK-1101 §4-1 D, §5-8, run plan P1-4 `INSIGHT` and
//! P2-3; 정민님 2026-11-01: "종목분석 — LLM 해석을 맨 위에, 요청하면 보이게 … 지표·셋업·섹터 흐름·
//! 시장·파생을 다 보고 여러 관점에서 매수 인사이트", "ai의 그 종목 요약은 캐싱되어서 계속 남도록 분석
//! 날짜와 함께 데스크에 표시 … 무효화되지 않는 이상 ai해석 계속 남아도됨", "데스크에서 호출은 수동으로").
//! It replaced the entry opinion (FIX-1025 E15) under the same request kind. Advice the owner
//! reads; never an input of selection, entry, sizing or orders (AGENTS §3,
//! `tests/report_isolation.rs`).
//!
//! # One request ([`process`])
//!
//! `BUNDLING`: the name's rows of the runner's next session (`select::candidates::of_symbol` —
//! the reviewed setup first; none = not a candidate), its stock grade record when it has no row,
//! the market's newest market read (`ai_selection.sqlite`, read-only — the worker never creates
//! the batch's store), the desk's market models (GET), then the facts
//! (`select::facts::insight`, `ai_insight_bundle.v1` — scope (a) checked inside) and their count
//! for the desk's progress line. Then [`answer`]: an insight of the same key by the same model and
//! prompt is reused without a call unless the desk asked [다시 분석] (`queue::insight_ask`) — the
//! key is the candidate's setup and scenario id (a revision of the scenario keeps it), or the
//! facts' hash for a name that is not a candidate; else the engine (the selection's model,
//! `config/ai_selection.v1.json`, at `effort.insight`), the request cap and the KST month's cap
//! against the call's worst case at that model's prices → `WRITING` → `CHECKING` (the selection's
//! checker, `select::answer::check_insight`) → one `REWRITING` with the failures → settled →
//! stored (`queue::put_insight`) with the level menu, the proposal's check by the factory's rules
//! (`select::adjust::check`, only when the runner holds a scenario for the name — else the picks
//! are resolved to menu prices with no rule check, and the stored answer says so), the D1 closes
//! of the desk's scenario path and the basis (candidate or not, setup, scenario, grades). Every
//! call is a `usage` row.
//!
//! # Scope (a)
//!
//! No account state goes out (정민님 2026-11-01 "외부로 보내는 범위는 a" — public data and the
//! bot's setup and scenario numbers only; 2026-10-13 "계좌·보유·주문·키는 보내지 않는다"):
//! [`out_of_scope`] refuses facts that name a holding, an account or its money before any call — by
//! an object key ([`out_of_scope_key`]) or by an account word in a fact's `label` or `input`
//! ([`account_word`]).

use std::path::Path;

use serde_json::{Value, json};
use stock_domain::market::MarketId;

use super::config::ReportConfig;
use super::engine::{Answer, Ask, Engine, EngineError, estimate_tokens_with};
use super::queue::{self, InsightRow, Outcome, Request, State};
use super::select::answer::{self as ans, Failure};
use super::select::candidates::{self, Candidate, OfSymbol};
use super::select::config::{INSIGHT_KIND, SelectConfig};
use super::select::facts::{self, DeskModels, Facts, InsightContext};
use super::select::{adjust, store};
use super::worker::{budget_allows_at, failed, ledger, now_us};
use crate::surface_http::analysis::InstrumentReads;
use crate::surface_http::runtime::RuntimeConfig;

/// Object keys the facts may never carry (scope (a), module doc): a holding, the account and its
/// money. Matched whole and as `_`-separated parts, case-insensitive (`avg_price`, `eval_amount`).
pub const OUT_OF_SCOPE_KEYS: [&str; 13] = [
    "holding",
    "holdings",
    "account",
    "account_no",
    "avg_price",
    "average_price",
    "eval_amount",
    "pnl",
    "nav",
    "cash",
    "orderable",
    "deposit",
    "balance",
];

/// The first object key of `value` (any depth) that names account state ([`OUT_OF_SCOPE_KEYS`]).
pub fn out_of_scope_key(value: &Value) -> Option<String> {
    match value {
        Value::Object(map) => map.iter().find_map(|(key, inner)| {
            let lowered = key.to_ascii_lowercase();
            let hit = OUT_OF_SCOPE_KEYS.contains(&lowered.as_str())
                || lowered
                    .split('_')
                    .any(|part| OUT_OF_SCOPE_KEYS.contains(&part));
            if hit {
                Some(key.clone())
            } else {
                out_of_scope_key(inner)
            }
        }),
        Value::Array(items) => items.iter().find_map(out_of_scope_key),
        _ => None,
    }
}

/// Words a fact's `label` or `input` may never carry (scope (a), module doc): a holding's quantity,
/// the average price, the valuation P&L, the deposit, the orderable cash, the account. Matched with
/// the text's spaces dropped (`보유 수량` = `보유수량`).
pub const OUT_OF_SCOPE_WORDS: [&str; 6] =
    ["보유수량", "평단", "평가손익", "예수금", "주문가능", "계좌"];

/// English tokens a fact's `label` or `input` may never carry (scope (a)): matched whole, the text
/// lower-cased and split on every character that is not an ASCII letter or digit (`_` included —
/// `eval_amount` holds `eval`; `evaluation` and `quantity` hold none); `avg_price` is the two tokens
/// `avg` · `price` in a row ([`account_word`]).
pub const OUT_OF_SCOPE_TOKENS: [&str; 5] = ["qty", "pnl", "account", "accounts", "eval"];

/// The first account word of `text` ([`OUT_OF_SCOPE_WORDS`], [`OUT_OF_SCOPE_TOKENS`], `avg_price`
/// · `average_price`), `None` when it names none.
#[must_use]
pub fn account_word(text: &str) -> Option<&'static str> {
    let joined: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    if let Some(word) = OUT_OF_SCOPE_WORDS
        .iter()
        .find(|word| joined.contains(**word))
    {
        return Some(*word);
    }
    let lowered = text.to_lowercase();
    let tokens: Vec<&str> = lowered
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|token| !token.is_empty())
        .collect();
    if let Some(token) = OUT_OF_SCOPE_TOKENS
        .iter()
        .find(|word| tokens.contains(*word))
    {
        return Some(*token);
    }
    tokens.windows(2).find_map(|pair| match pair {
        ["avg", "price"] => Some("avg_price"),
        ["average", "price"] => Some("average_price"),
        _ => None,
    })
}

/// What of `value` (any depth) names account state (scope (a), module doc): an object key
/// ([`out_of_scope_key`]), else a fact's `label` or `input` carrying an account word
/// ([`account_word`]) — the key, or `label "…" (word)` · `input "…" (word)`. The facts' builder
/// refuses on it before any call (`select::facts`, `AI_SCOPE_REFUSED`).
#[must_use]
pub fn out_of_scope(value: &Value) -> Option<String> {
    out_of_scope_key(value).or_else(|| out_of_scope_text(value))
}

fn out_of_scope_text(value: &Value) -> Option<String> {
    match value {
        Value::Object(map) => map
            .iter()
            .find_map(|(key, inner)| match (key.as_str(), inner) {
                ("label" | "input", Value::String(text)) => {
                    account_word(text).map(|word| format!("{key} \"{text}\" ({word})"))
                }
                _ => out_of_scope_text(inner),
            }),
        Value::Array(items) => items.iter().find_map(out_of_scope_text),
        _ => None,
    }
}

/// The instruction after the facts.
pub const INSTRUCTION: &str = "위 사실 묶음으로 이 종목을 지금 사도 되는지, 단타·스윙·중장기 관점마다 \
     어떻게 다룰지, 시나리오를 어떻게 설계할지 판단한다. 레벨은 레벨 메뉴 id 또는 NONE 으로만. 스키마의 \
     JSON 하나만 답한다.";

/// What a stored insight's proposal check says when it has none.
pub const NO_SCENARIO_CHECK: &str =
    "봇 시나리오가 없는 종목 — 공장 규칙 검사 없이 메뉴 가격만 옮김";

/// The facts of one request and what they are keyed by.
#[derive(Clone, Debug)]
pub struct Prepared {
    /// The facts the call reads.
    pub facts: Facts,
    /// The runner's standing candidate row of the name, when it holds one.
    pub trade: Option<Candidate>,
    /// The runner session read, when one.
    pub session: Option<String>,
    /// The name's other setups that session.
    pub other_setups: Vec<String>,
    /// A name with no row: its stock grade record (grade, day).
    pub stock_grade: Option<(String, String)>,
    /// The market read's session, when one was read.
    pub market_read_session: Option<String>,
    /// The candidate's `STOP_WIDTH` cap the proposal is checked against (`adjust::width_cap`: its
    /// deployed package's, 20 % with why when unread), when the runner holds a row for the name.
    pub width_cap: Option<adjust::WidthCap>,
}

impl Prepared {
    /// The reuse key's setup, scenario id and the scenario's revision (`("", "", 0)` for a name
    /// that is not a candidate — its facts' hash keys it).
    #[must_use]
    pub fn key(&self) -> (String, String, i64) {
        match &self.trade {
            Some(c) => {
                let (id, rev) = c.scenario_key();
                (c.setup.clone(), id, rev)
            }
            None => (String::new(), String::new(), 0),
        }
    }
}

/// Reads what the facts of `market:symbol` need and builds them (module doc, `BUNDLING`) —
/// blocking reads of the lake and the runner's stores.
///
/// # Errors
///
/// The facts do not build (`REPORT_BUNDLE_FAILED`) or name account state (`AI_SCOPE_REFUSED: …`).
pub fn prepare(
    root: &Path,
    runtime: &RuntimeConfig,
    market: MarketId,
    symbol: &str,
    desk: Option<&DeskModels>,
    now_us: i64,
) -> Result<Prepared, String> {
    let data_state = root.join("data").join("state");
    let (session, rows, unread) =
        match candidates::of_symbol(runtime, &data_state, market, symbol, now_us) {
            OfSymbol::Session(day, rows) => (Some(day), rows, None),
            OfSymbol::NoSession => (None, Vec::new(), None),
            OfSymbol::Unread(why) => (None, Vec::new(), Some(why)),
        };
    let trade = rows.first().cloned();
    let mut other_setups: Vec<String> = Vec::new();
    for c in rows.iter().skip(1) {
        if trade.as_ref().is_some_and(|t| t.setup == c.setup) || other_setups.contains(&c.setup) {
            continue;
        }
        other_setups.push(c.setup.clone());
    }
    let stock_grade = match (&trade, &unread) {
        (None, None) => candidates::record_grade(
            &data_state,
            market,
            session.unwrap_or_else(|| candidates::session_floor(market, now_us)),
            symbol,
        ),
        _ => None,
    };
    let read_row = match store::open_read(&root.join(store::DB_FILE)) {
        Ok(Some(conn)) => store::newest_market_read(&conn, market.code())
            .and_then(|row| row.ok_or_else(|| "이 시장의 AI 시장 판독이 아직 없음".to_owned())),
        Ok(None) => {
            Err("AI 선정 저장소가 아직 없음 — 장전 선정이 이 기계에서 돈 적 없음".to_owned())
        }
        Err(why) => Err(why),
    };
    let reads = InstrumentReads::new(root).with_live_state(runtime.state_dirs.first().cloned());
    let ctx = InsightContext {
        session,
        rows_unread: unread,
        trade: trade.as_ref(),
        other_setups: other_setups.clone(),
        stock_grade: stock_grade.clone(),
        market_read: read_row
            .as_ref()
            .map(|row| (&row.answer, row.session.clone()))
            .map_err(Clone::clone),
        desk,
    };
    let facts = facts::insight(root, runtime, &reads, market, symbol, &ctx, now_us)?;
    let width_cap = trade
        .as_ref()
        .map(|cand| adjust::width_cap(runtime, cand, now_us.saturating_mul(1_000)));
    Ok(Prepared {
        facts,
        trade,
        session: session.map(|s| s.to_string()),
        other_setups,
        stock_grade,
        market_read_session: read_row.ok().map(|row| row.session),
        width_cap,
    })
}

/// One insight request through the worker (module doc); `engine` is made only when a call is
/// needed, for the selection's model.
pub async fn process(
    root: &Path,
    conn: &rusqlite::Connection,
    config: &ReportConfig,
    runtime: &RuntimeConfig,
    desk: &str,
    request: &Request,
    engine: impl FnOnce(&SelectConfig) -> Result<Engine, Outcome>,
) -> Outcome {
    if !queue::advance(conn, &request.request_id, State::Bundling, now_us()).unwrap_or(false) {
        return failed("REPORT_EXPIRED", "요청이 만료됨");
    }
    let cfg = match SelectConfig::load(root) {
        Ok(cfg) => cfg,
        Err(why) => {
            return failed(
                "REPORT_ENGINE_NOT_CONFIGURED",
                format!("AI 설정을 읽지 못함 — {why}"),
            );
        }
    };
    let market = match MarketId::from_code(&request.market) {
        Ok(market) => market,
        Err(e) => return failed("REPORT_BUNDLE_FAILED", e.to_string()),
    };
    let models = super::select::desk_models(desk).await;
    let prepared = match prepare(
        root,
        runtime,
        market,
        &request.symbol,
        Some(&models),
        now_us(),
    ) {
        Ok(prepared) => prepared,
        Err(why) if why.starts_with("AI_SCOPE_REFUSED") => {
            return failed("REPORT_SCOPE_REFUSED", why);
        }
        Err(why) => return failed("REPORT_BUNDLE_FAILED", why),
    };
    let _ = queue::set_facts_count(conn, &request.request_id, prepared.facts.evidence.len());
    let again = queue::insight_ask(conn, &request.request_id)
        .map(|ask| ask.again)
        .unwrap_or(false);
    answer(conn, config, &cfg, request, &prepared, again, engine).await
}

fn turn(facts_text: &str) -> Value {
    json!({"role": "user", "content": [
        {"type": "text", "text": facts_text, "cache_control": {"type": "ephemeral"}},
        {"type": "text", "text": INSTRUCTION}
    ]})
}

fn served(answer: &Answer, engine: &Engine) -> String {
    if answer.usage.model.is_empty() {
        engine.model().to_owned()
    } else {
        answer.usage.model.clone()
    }
}

/// The call, the checker and the store over `prepared` (module doc): the stored insight of the same
/// key is reused without a call unless `again`.
pub async fn answer(
    conn: &rusqlite::Connection,
    config: &ReportConfig,
    cfg: &SelectConfig,
    request: &Request,
    prepared: &Prepared,
    again: bool,
    engine: impl FnOnce(&SelectConfig) -> Result<Engine, Outcome>,
) -> Outcome {
    let advance = |state: State| queue::advance(conn, &request.request_id, state, now_us());
    let (setup, scenario_id, _) = prepared.key();
    if !again
        && let Ok(Some(kept)) = queue::insight_of_key(
            conn,
            &request.market,
            &request.symbol,
            &setup,
            &scenario_id,
            &prepared.facts.hash,
            &cfg.model,
            &cfg.insight_revision,
        )
    {
        return Outcome::Done {
            report_id: kept.request_id,
            reused: true,
        };
    }
    let Some(prices) = config.prices.usd_per_mtok.get(&cfg.model).copied() else {
        return failed(
            "REPORT_ENGINE_NOT_CONFIGURED",
            format!("단가표에 모델 {} 이 없음", cfg.model),
        );
    };
    let engine = match engine(cfg) {
        Ok(engine) => engine,
        Err(outcome) => return outcome,
    };
    let system = cfg.prompts[INSIGHT_KIND].as_str();
    let ask = Ask {
        system,
        schema: ans::insight_schema(),
        effort: cfg.effort_of(INSIGHT_KIND),
        max_tokens: cfg.max_tokens_of(INSIGHT_KIND),
    };
    let facts_text = &prepared.facts.text;
    let first_turn = turn(facts_text);
    let estimate = estimate_tokens_with(system, &[facts_text, INSTRUCTION]);
    if let Err(e) = budget_allows_at(
        conn,
        config,
        prices,
        &request.request_id,
        estimate,
        ask.max_tokens,
    ) {
        return failed(e.code, e.detail);
    }
    let _ = advance(State::Writing);
    let first = engine
        .call_for("WRITE", &ask, std::slice::from_ref(&first_turn))
        .await;
    ledger(
        conn,
        request,
        0,
        "WRITE",
        engine.model(),
        &config.prices.revision,
        &first,
    );
    let first = match first {
        Ok(first) => first,
        Err(EngineError { code, detail, .. }) => return failed(code, detail),
    };
    let mut cost = first.usage.cost_usd;
    let mut model = served(&first, &engine);
    let mut calls = 1usize;
    let _ = advance(State::Checking);
    let mut checked = ans::check_insight(&first.text, &prepared.facts);
    let mut first_failures = Value::Null;
    let needs_rewrite = match &checked {
        Ok(c) => !c.failures.is_empty(),
        Err(_) => true,
    };
    if needs_rewrite {
        let failures: Vec<Failure> = match &checked {
            Ok(c) => c.failures.clone(),
            Err(why) => vec![Failure {
                at: "answer".into(),
                code: "PARSE".into(),
                detail: why.clone(),
            }],
        };
        first_failures = serde_json::to_value(&failures).unwrap_or(Value::Null);
        let instruction = ans::insight_rewrite_instruction(&failures);
        let estimate = estimate_tokens_with(
            system,
            &[facts_text, INSTRUCTION, &first.text, &instruction],
        );
        if budget_allows_at(
            conn,
            config,
            prices,
            &request.request_id,
            estimate,
            ask.max_tokens,
        )
        .is_ok()
        {
            let _ = advance(State::Rewriting);
            let turns = vec![
                first_turn,
                json!({"role": "assistant", "content": [{"type": "text", "text": first.text}]}),
                json!({"role": "user", "content": [{"type": "text", "text": instruction}]}),
            ];
            let second = engine.call_for("REWRITE", &ask, &turns).await;
            ledger(
                conn,
                request,
                1,
                "REWRITE",
                engine.model(),
                &config.prices.revision,
                &second,
            );
            calls += 1;
            match second {
                Ok(second) => {
                    cost += second.usage.cost_usd;
                    model = served(&second, &engine);
                    checked = ans::check_insight(&second.text, &prepared.facts);
                }
                Err(e) => {
                    // A failed rewrite that was charged still counts; the first answer stands if
                    // it parsed (its failing sentences are dropped on settle).
                    if let Some(usage) = &e.usage {
                        cost += usage.cost_usd;
                    }
                    if checked.is_err() {
                        return failed(e.code, e.detail);
                    }
                }
            }
        }
    }
    let settled = match checked {
        Ok(c) => match ans::settle_insight(c) {
            Ok(settled) => settled,
            Err(why) => return failed("REPORT_CHECK_FAILED", why),
        },
        Err(why) => return failed("REPORT_OUTPUT_INVALID", why),
    };
    let row = stored_row(
        request,
        cfg,
        prepared,
        &settled,
        first_failures,
        model,
        cost,
        calls,
    );
    match queue::put_insight(conn, &row) {
        Ok(()) => Outcome::Done {
            report_id: request.request_id.clone(),
            reused: false,
        },
        Err(why) => failed("REPORT_STORE_FAILED", why),
    }
}

/// The row stored for a settled insight (module doc): the answer with the menu, the proposal's
/// check, the closes and the basis beside it.
#[allow(clippy::too_many_arguments)]
fn stored_row(
    request: &Request,
    cfg: &SelectConfig,
    prepared: &Prepared,
    settled: &ans::Checked<ans::Insight>,
    first_failures: Value,
    model: String,
    cost: f64,
    calls: usize,
) -> InsightRow {
    let facts = &prepared.facts;
    let (setup, scenario_id, scenario_rev) = prepared.key();
    let insight = serde_json::to_value(&settled.answer).unwrap_or(Value::Null);
    let proposal = &settled.answer.scenario_proposal;
    let (adjust_check, adjust_blank) = match (&prepared.trade, proposal.is_empty()) {
        (_, true) => (Value::Null, Some("시나리오 제안 없음")),
        (Some(cand), false) => (
            serde_json::to_value(adjust::check(
                &proposal.to_adjust(),
                &cand.scenario,
                &facts.menu,
                facts.atr,
                &prepared.width_cap.clone().unwrap_or_else(|| {
                    adjust::WidthCap::fallback("후보 패키지의 상한을 읽지 않음")
                }),
            ))
            .unwrap_or(Value::Null),
            None,
        ),
        (None, false) => (Value::Null, Some(NO_SCENARIO_CHECK)),
    };
    let basis = match &prepared.trade {
        Some(c) => json!({
            "candidate": true,
            "session": prepared.session,
            "setup": c.setup,
            "setup_name": facts::setup_name(&c.setup),
            "scenario_id": scenario_id,
            "scenario_rev": scenario_rev,
            "stock_grade": c.stock_grade,
            "card_grade": c.card_grade,
            "strategies": c.strategies,
            "other_setups": prepared.other_setups,
            "market_read_session": prepared.market_read_session,
        }),
        None => json!({
            "candidate": false,
            "session": prepared.session,
            "stock_grade": prepared.stock_grade.as_ref().map(|(grade, _)| grade),
            "stock_grade_day": prepared.stock_grade.as_ref().map(|(_, day)| day),
            "market_read_session": prepared.market_read_session,
        }),
    };
    InsightRow {
        request_id: request.request_id.clone(),
        market: request.market.clone(),
        symbol: request.symbol.clone(),
        setup,
        scenario_id,
        scenario_rev,
        session: prepared.session.clone(),
        facts_hash: facts.hash.clone(),
        model,
        prompt_revision: cfg.insight_revision.clone(),
        created_at_us: now_us(),
        cited: super::select::cited(&insight, facts),
        answer: json!({
            "schema": ans::INSIGHT_SCHEMA,
            "insight": insight,
            "menu": facts.to_json()["menu"],
            "adjust_check": adjust_check,
            "adjust_check_blank": adjust_blank,
            "path": {
                "closes": facts.closes.iter().map(|(d, c)| json!([d, c])).collect::<Vec<_>>(),
                "atr": facts.atr,
            },
            "basis": basis,
            "head": facts.head,
            "facts_count": facts.evidence.len(),
            "missing_inputs": facts.missing,
        }),
        check: json!({
            "checker": ans::CHECKER_REVISION,
            "first_failures": first_failures,
            "notes": settled.notes,
            "calls": calls,
        }),
        cost_usd: cost,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::report::select::facts::MenuItem;
    use stock_analysis::report::contract::{Evidence, EvidenceValue, Grade, Unit};

    /// 정민님 2026-11-01 "외부로 보내는 범위는 a": a holding, the account or its money anywhere
    /// in the facts is refused before a call; the bot's scenario numbers pass.
    #[test]
    fn facts_naming_account_state_are_refused() {
        let plan_only = json!({
            "schema": "x",
            "plan": {"wait": {"entry": "52400"}, "stop": "48249", "ladder": [{"rung": 1, "price": "51000"}],
                     "basis": {"bars": "LAKE_COMPLETED_D1", "last_close": "52700"}},
        });
        assert_eq!(out_of_scope_key(&plan_only), None);
        for (bad, key) in [
            (json!({"holding": {"qty": 3}}), "holding"),
            (
                json!({"plan": {"basis": {"account": {"code": "REFERENCE_ACCOUNT"}}}}),
                "account",
            ),
            (json!({"plan": [{"avg_price": "51000"}]}), "avg_price"),
            (json!({"outlook": {"EVAL_AMOUNT": 1}}), "EVAL_AMOUNT"),
            (json!({"x": {"today_pnl": 1}}), "today_pnl"),
        ] {
            assert_eq!(out_of_scope_key(&bad).as_deref(), Some(key), "{bad}");
        }
    }

    /// 11-02 audit: a key check alone lets an account value through under a public-looking key —
    /// a fact whose `label` or `input` names a holding's quantity, the average, the P&L, the
    /// deposit, the orderable cash or the account is refused too; the public labels that only
    /// look alike (외국인 보유 변화, 평가 · evaluation, quantity) pass.
    #[test]
    fn facts_labelled_with_account_words_are_refused() {
        let fact = |input: &str, label: &str| {
            json!({"schema": "x", "evidence": [
                {"id": "Q-CLOSE", "input": "quote", "label": "종가", "display": "52,700원"},
                {"id": "X-1", "input": input, "label": label, "display": "3"},
            ]})
        };
        for (input, label, word) in [
            ("quote", "보유수량", "보유수량"),
            ("quote", "보유 수량", "보유수량"),
            ("trade", "내 평단", "평단"),
            ("trade", "평가 손익", "평가손익"),
            ("cash", "예수금", "예수금"),
            ("cash", "주문 가능 금액", "주문가능"),
            ("profile", "연결 계좌", "계좌"),
            ("account_summary", "합계", "account"),
            ("trade", "Avg_Price", "avg_price"),
            ("trade", "average price", "average_price"),
            ("trade", "position qty", "qty"),
            ("trade", "today PnL", "pnl"),
            ("eval_amount", "합계", "eval"),
        ] {
            let what = out_of_scope(&fact(input, label)).expect("refused");
            assert!(
                what.ends_with(&format!("({word})")),
                "{input} {label}: {what}"
            );
            assert_eq!(
                account_word(label).or_else(|| account_word(input)),
                Some(word)
            );
        }
        // The key check still answers first.
        assert_eq!(
            out_of_scope(&json!({"x": {"avg_price": 1}})).as_deref(),
            Some("avg_price")
        );
        // Public facts that only look alike.
        for (input, label) in [
            (
                "flows",
                "큰손 흐름 · 외국인 · 기관 순매수(미장 13F 보유 변화)",
            ),
            ("valuation", "밸류에이션 평가"),
            ("valuation", "evaluation basis"),
            ("shorting", "외국인 보유 비율"),
            ("quote", "quantity traded"),
            ("financials_annual", "accountability"),
        ] {
            assert_eq!(out_of_scope(&fact(input, label)), None, "{input} {label}");
        }
        // A value is not a label: a fact's display is not read for words.
        assert_eq!(
            out_of_scope(
                &json!({"evidence": [{"input": "quote", "label": "종가", "display": "계좌"}]})
            ),
            None
        );
    }

    fn temp(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "insight-{name}-{}-{}",
            std::process::id(),
            now_us()
        ));
        std::fs::create_dir_all(&dir).expect("dir");
        dir
    }

    fn prepared(hash: &str) -> Prepared {
        Prepared {
            facts: Facts {
                schema: facts::INSIGHT_BUNDLE,
                head: "h".into(),
                evidence: vec![Evidence {
                    id: "Q-CLOSE".into(),
                    input: "quote".into(),
                    label: "종가".into(),
                    value: EvidenceValue::Number(100.0),
                    unit: Unit::Krw,
                    decimals: Some(0),
                    display: "100원".into(),
                    grade: Grade::A,
                    source: "s".into(),
                    source_url: None,
                    available_at: "2026-11-01T00:00:00Z".into(),
                    finding_category: None,
                }],
                menu: vec![MenuItem {
                    id: "L01".into(),
                    kind: "SUPPORT_BAND",
                    label: "지지".into(),
                    price: 100.0,
                    band: None,
                }],
                missing: Vec::new(),
                atr: None,
                text: "facts".into(),
                hash: hash.into(),
                closes: Vec::new(),
            },
            trade: None,
            session: None,
            other_setups: Vec::new(),
            stock_grade: None,
            market_read_session: None,
            width_cap: None,
        }
    }

    fn request(id: &str) -> Request {
        Request {
            request_id: id.into(),
            kind: queue::Kind::Insight,
            market: "KR".into(),
            symbol: "005930".into(),
            state: State::Bundling,
            requested_at_us: 1,
            started_at_us: Some(1),
            stage_at_us: Some(1),
            completed_at_us: None,
            report_id: None,
            reused: false,
            failure_code: None,
            failure_detail: None,
        }
    }

    /// 정민님 2026-11-01 "무효화되지 않는 이상 ai해석 계속 남아도됨": an insight of the same key is
    /// answered from the store with no engine made and no ledger row; [다시 분석] makes the engine.
    #[tokio::test]
    async fn the_same_key_is_reused_with_no_call_and_again_calls() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let cfg = SelectConfig::load(&root).expect("config/ai_selection.v1.json");
        let config = ReportConfig::load(&root).expect("config/company_report.v1.json");
        let dir = temp("reuse");
        let conn = queue::open_path(&dir.join("q.sqlite"), true)
            .expect("open")
            .expect("conn");
        queue::put_insight(
            &conn,
            &InsightRow {
                request_id: "desk-insight-kept".into(),
                market: "KR".into(),
                symbol: "005930".into(),
                setup: String::new(),
                scenario_id: String::new(),
                scenario_rev: 0,
                session: None,
                facts_hash: "h1".into(),
                model: cfg.model.clone(),
                prompt_revision: cfg.insight_revision.clone(),
                created_at_us: 5,
                answer: json!({"insight": {}}),
                check: json!({}),
                cited: json!([]),
                cost_usd: 0.2,
            },
        )
        .expect("put");
        let never = |_: &SelectConfig| -> Result<Engine, Outcome> {
            panic!("a reused insight makes no engine")
        };
        let outcome = answer(
            &conn,
            &config,
            &cfg,
            &request("r1"),
            &prepared("h1"),
            false,
            never,
        )
        .await;
        assert_eq!(
            outcome,
            Outcome::Done {
                report_id: "desk-insight-kept".into(),
                reused: true
            }
        );
        let ledger_rows: i64 = conn
            .query_row("SELECT COUNT(*) FROM usage", [], |r| r.get(0))
            .expect("usage");
        assert_eq!(ledger_rows, 0);
        // Other facts of a name that is not a candidate: a new call (here the engine refuses).
        let refused = |_: &SelectConfig| -> Result<Engine, Outcome> {
            Err(failed("REPORT_ENGINE_NOT_CONFIGURED", "test"))
        };
        let outcome = answer(
            &conn,
            &config,
            &cfg,
            &request("r2"),
            &prepared("h2"),
            false,
            refused,
        )
        .await;
        assert!(
            matches!(&outcome, Outcome::Failed { code, .. } if code == "REPORT_ENGINE_NOT_CONFIGURED"),
            "{outcome:?}"
        );
        // [다시 분석] on the same key: the engine is asked for.
        let asked = std::cell::Cell::new(false);
        let outcome = answer(
            &conn,
            &config,
            &cfg,
            &request("r3"),
            &prepared("h1"),
            true,
            |_: &SelectConfig| {
                asked.set(true);
                Err(failed("REPORT_ENGINE_NOT_CONFIGURED", "test"))
            },
        )
        .await;
        assert!(asked.get());
        assert!(matches!(outcome, Outcome::Failed { .. }));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A name the runner holds no row for: the public core, a fact saying it is not a candidate,
    /// no setup levels in the menu, the desk's market models — and nothing of an account.
    #[test]
    fn a_name_that_is_not_a_candidate_has_facts_without_a_trade_block() {
        let root = temp("facts");
        let direction = json!({"data": {"markets": [{"market": "KR", "evidence": [
            {"key": "KR_VKOSPI", "label": "변동성 · VKOSPI", "unit": "INDEX", "value": 51.42,
             "percentile": 49.0, "band": "보통", "meaning": "1년 중 49%", "how": "h",
             "source": "KRX", "as_of": "2026-10-29"}]}],
            "options_read": {"put_call_oi": 1.18, "as_of": "2026-10-30"}, "night": []}});
        let models = DeskModels {
            direction: Some(direction),
            sector_flow: None,
            ..DeskModels::default()
        };
        let state = temp("facts-state");
        let runtime = RuntimeConfig {
            state_dirs: vec![state.clone()],
            ..RuntimeConfig::default()
        };
        // An empty runtime database: no session ahead has rows.
        rusqlite::Connection::open(state.join("runtime.sqlite"))
            .expect("db")
            .execute_batch(
                "CREATE TABLE candidate_day (session TEXT, market TEXT, symbol TEXT, \
                 strategy TEXT, setup TEXT, grade TEXT, score_ppm INTEGER, s_ppm INTEGER, \
                 p_ppm INTEGER, w_ppm INTEGER, indicators_json TEXT, scenario_json TEXT, \
                 first_seen_ns INTEGER, updated_ns INTEGER, last_grade TEXT, downgraded_ns INTEGER, \
                 gate_verdict TEXT, gate_codes TEXT, gate_detail_json TEXT, gate_at_ns INTEGER)",
            )
            .expect("ddl");
        let p = prepare(
            &root,
            &runtime,
            MarketId::Kr,
            "005930",
            Some(&models),
            1_761_955_200_000_000,
        )
        .expect("facts");
        assert!(p.trade.is_none());
        assert_eq!(p.key(), (String::new(), String::new(), 0));
        let reg = p.facts.registry();
        assert!(
            reg["TRD-NONE"].display.starts_with("후보 아님"),
            "{}",
            reg["TRD-NONE"].display
        );
        assert!(!reg.contains_key("TRD-E"));
        assert!(reg.contains_key("MKT-KR_VKOSPI"));
        assert!(reg.contains_key("OPT-K200-PC-OI"));
        assert!(!p.facts.menu.iter().any(|m| m.kind.starts_with("SETUP_")));
        assert!(p.facts.head.contains("봇 후보 아님"), "{}", p.facts.head);
        assert!(p.facts.text.starts_with(facts::INSIGHT_BUNDLE));
        // The read market read and the unanswered model are missing inputs, not guesses.
        assert!(
            p.facts
                .missing
                .iter()
                .any(|m| m.starts_with("market_read:"))
        );
        assert!(
            p.facts
                .missing
                .iter()
                .any(|m| m.starts_with("sector_flow:"))
        );
        assert_eq!(out_of_scope(&p.facts.to_json()), None);
        // Without the runner's state the name is not called "not a candidate".
        let unread = prepare(
            &root,
            &RuntimeConfig::default(),
            MarketId::Kr,
            "005930",
            None,
            1_761_955_200_000_000,
        )
        .expect("facts");
        assert!(
            unread.facts.registry()["TRD-NONE"]
                .display
                .starts_with("확인하지 못함")
        );
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&state);
    }
}
