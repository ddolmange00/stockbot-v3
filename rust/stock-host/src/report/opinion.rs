//! The entry opinion (FIX-1025 E15, 정민님 2026-10-25 05시: "클라우드 모델은 데스크에서 요청할때만 …
//! 들어갈지 말지 조언"): pressed on the instrument page, answered by the report worker with the
//! engine's model — "지금 들어갈지·왜·조심할 점" over the facts the desk itself shows for the
//! instrument. Advice the owner reads; never an input of selection, entry, sizing or orders
//! (AGENTS §3, `tests/report_isolation.rs`).
//!
//! # The facts ([`facts`], `entry_opinion_facts.v1`)
//!
//! | block | read through |
//! |---|---|
//! | `plan` | `ui.symbol_plan.v1` — the runner's candidate (coordinates, states, grade) when it holds one, else the premarket batch's plan of the instrument's own daily pattern; the wait, stop, ladder, what the runner refuses on (the page's own reader, `surface_http::symbol_plan::prepared_plan`) — its static rule table and chart coordinates left out |
//! | `outlook` | `ui.instrument_outlook.v1` `facts[]` — the chart pattern, scenario and score facts as sentences (`surface_http::outlook::prepared_outlook`) |
//! | `holding` | the broker's holding row of the instrument in the market's paper account (`surface_http::runtime::broker_book::holding_of`) |
//!
//! `facts_digest` = sha256 of the facts without their as-of: an opinion on the same facts by the
//! same model and prompt is answered from the stored one, without a call.
//!
//! # The answer
//!
//! `{verdict: ENTER_NOW | WAIT | SKIP, headline, reasons[1..=3], cautions[1..=3]}` (structured
//! output, `prompt::opinion_schema`), checked whole ([`check_answer`]) and stored in the queue's
//! `entry_opinions`. Every call is a `usage` row and counts in the request and month budgets.

use std::path::Path;

use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use super::config::ReportConfig;
use super::engine::{Engine, EngineError, estimate_tokens_with, opinion_turn};
use super::prompt::{OPINION_REVISION, OPINION_SYSTEM, OPINION_VERDICTS};
use super::queue::{self, Outcome, Request, State};
use super::worker::{budget_allows, failed, ledger, now_us, rfc3339};
use crate::surface_http::analysis::{self, InstrumentReads};
use crate::surface_http::briefing::NameIndex;
use crate::surface_http::runtime::{RuntimeConfig, RuntimeRead, broker_book};
use crate::surface_http::{outlook, symbol_plan};

/// The facts' schema.
pub const FACTS_SCHEMA: &str = "entry_opinion_facts.v1";
/// Sentences per list at most.
pub const LINES_MAX: usize = 3;
/// Characters per sentence at most.
pub const LINE_CHARS_MAX: usize = 240;
/// Plan keys the facts leave out: the static rule table, the chart's coordinates, the
/// developer's gap notes and the envelope's own bookkeeping.
const PLAN_DROPPED: [&str; 4] = ["rules", "chart", "gaps", "source"];

/// The facts of `market:symbol` at `now_us` (module doc) and their digest.
pub fn facts(
    root: &Path,
    runtime: &RuntimeConfig,
    market: &str,
    symbol: &str,
    now_us: i64,
) -> Result<(Value, String), String> {
    let inst = analysis::instrument(Some(market), Some(symbol))
        .map_err(|_| format!("종목 표기가 맞지 않음 — {market} {symbol}"))?;
    let names = NameIndex::default();
    let inputs = outlook::Inputs {
        config: runtime,
        root,
        names: &names,
    };
    let reads = InstrumentReads::new(root);
    // The answers the page itself shows (FIX-1025 E12: the runner's candidate, else the premarket
    // batch's) — the worker computes no plan of its own.
    let plan = match symbol_plan::prepared_plan(&inputs, &reads, &inst, now_us) {
        Ok((mut data, _)) => {
            if let Value::Object(map) = &mut data {
                for key in PLAN_DROPPED {
                    map.remove(key);
                }
            }
            data
        }
        Err(_) => {
            json!({"blank_reason": "종목 계획을 읽지 못함 — 러너 배포 또는 패키지를 읽지 못함"})
        }
    };
    let (outlook_data, _) = outlook::prepared_outlook(&inputs, &inst, now_us.saturating_mul(1_000));
    let outlook_facts = outlook_data
        .get("facts")
        .cloned()
        .unwrap_or_else(|| json!([]));
    let read = RuntimeRead::poll(runtime, now_us);
    let holding = broker_book::holding_of(&read, inst.market, &inst.symbol, &names);
    let mut body = Map::new();
    body.insert("schema".into(), json!(FACTS_SCHEMA));
    body.insert("market".into(), json!(inst.market));
    body.insert("symbol".into(), json!(inst.symbol));
    body.insert(
        "name".into(),
        plan.get("name").cloned().unwrap_or(Value::Null),
    );
    body.insert("plan".into(), plan);
    body.insert("outlook".into(), json!({"facts": outlook_facts}));
    body.insert("holding".into(), holding);
    let digest = hex(&Sha256::digest(
        serde_json::to_vec(&Value::Object(body.clone())).unwrap_or_default(),
    ));
    body.insert("as_of".into(), json!(rfc3339(now_us)));
    Ok((Value::Object(body), digest))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The model's answer checked whole: the schema's shape, a known verdict, a headline, one to
/// [`LINES_MAX`] reasons and cautions, no empty or overlong sentence.
pub fn check_answer(text: &str) -> Result<Value, String> {
    let answer: Value =
        serde_json::from_str(text).map_err(|e| format!("출력이 스키마 JSON 이 아님 — {e}"))?;
    let verdict = answer
        .get("verdict")
        .and_then(Value::as_str)
        .filter(|v| OPINION_VERDICTS.contains(v))
        .ok_or("판단(verdict)이 셋 중 하나가 아님")?;
    let line = |v: &Value| {
        v.as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty() && s.chars().count() <= LINE_CHARS_MAX)
            .map(str::to_owned)
    };
    let headline = answer
        .get("headline")
        .and_then(line)
        .ok_or("결론 문장이 비었거나 너무 김")?;
    let list = |key: &str| -> Result<Vec<String>, String> {
        let items = answer
            .get(key)
            .and_then(Value::as_array)
            .ok_or(format!("{key} 목록 없음"))?;
        let lines: Vec<String> = items.iter().filter_map(line).collect();
        if lines.is_empty() || lines.len() != items.len() || lines.len() > LINES_MAX {
            return Err(format!(
                "{key} 는 비지 않은 문장 1~{LINES_MAX}개여야 함 (받은 {}개)",
                items.len()
            ));
        }
        Ok(lines)
    };
    Ok(json!({
        "verdict": verdict,
        "headline": headline,
        "reasons": list("reasons")?,
        "cautions": list("cautions")?,
    }))
}

/// One entry opinion request through the worker (`BUNDLING` → (reuse) → `WRITING` → `CHECKING`
/// → `DONE`); `engine` is made only when a call is needed.
pub async fn process(
    root: &Path,
    conn: &rusqlite::Connection,
    config: &ReportConfig,
    runtime: &RuntimeConfig,
    request: &Request,
    engine: impl FnOnce() -> Result<Engine, Outcome>,
) -> Outcome {
    let advance = |state: State| queue::advance(conn, &request.request_id, state, now_us());
    if !advance(State::Bundling).unwrap_or(false) {
        return failed("REPORT_EXPIRED", "요청이 만료됨");
    }
    let (facts, digest) = match facts(root, runtime, &request.market, &request.symbol, now_us()) {
        Ok(found) => found,
        Err(cause) => return failed("REPORT_BUNDLE_FAILED", cause),
    };
    if let Ok(Some(kept)) = queue::opinion_of_facts(
        conn,
        &request.market,
        &request.symbol,
        &digest,
        &config.engine.model,
        OPINION_REVISION,
    ) {
        return Outcome::Done {
            report_id: kept.request_id,
            reused: true,
        };
    }
    let engine = match engine() {
        Ok(engine) => engine,
        Err(outcome) => return outcome,
    };
    let facts_text = facts.to_string();
    let ask = engine.opinion_ask(&config.opinion);
    let estimate = estimate_tokens_with(OPINION_SYSTEM, &[&facts_text]);
    if let Err(e) = budget_allows(conn, config, &request.request_id, estimate, ask.max_tokens) {
        return failed(e.code, e.detail);
    }
    let _ = advance(State::Writing);
    let answer = engine
        .call_for("WRITE", &ask, &[opinion_turn(&facts_text)])
        .await;
    ledger(
        conn,
        request,
        0,
        "WRITE",
        engine.model(),
        &config.prices.revision,
        &answer,
    );
    let answer = match answer {
        Ok(answer) => answer,
        Err(EngineError { code, detail, .. }) => return failed(code, detail),
    };
    let _ = advance(State::Checking);
    let checked = match check_answer(&answer.text) {
        Ok(checked) => checked,
        Err(why) => return failed("REPORT_OUTPUT_INVALID", why),
    };
    let stored = queue::Opinion {
        request_id: request.request_id.clone(),
        market: request.market.clone(),
        symbol: request.symbol.clone(),
        facts_digest: digest,
        facts_as_of: facts
            .get("as_of")
            .and_then(Value::as_str)
            .map(str::to_owned),
        // The model that served (a server-side fallback's), else the one asked.
        model: if answer.usage.model.is_empty() {
            engine.model().to_owned()
        } else {
            answer.usage.model.clone()
        },
        prompt_revision: OPINION_REVISION.to_owned(),
        created_at_us: now_us(),
        answer: checked.to_string(),
        cost_usd: answer.usage.cost_usd,
    };
    match queue::put_opinion(conn, &stored) {
        Ok(()) => Outcome::Done {
            report_id: request.request_id.clone(),
            reused: false,
        },
        Err(why) => failed("REPORT_STORE_FAILED", why),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_answer_is_checked_whole() {
        let ok = check_answer(
            r#"{"verdict":"WAIT","headline":"아직 기다릴 자리","reasons":["진입 조건 전"],"cautions":["무효화 아래로 닫히면 접음"]}"#,
        )
        .unwrap();
        assert_eq!(ok["verdict"], "WAIT");
        for bad in [
            r#"{"verdict":"BUY","headline":"x","reasons":["a"],"cautions":["b"]}"#,
            r#"{"verdict":"WAIT","headline":" ","reasons":["a"],"cautions":["b"]}"#,
            r#"{"verdict":"WAIT","headline":"x","reasons":[],"cautions":["b"]}"#,
            r#"{"verdict":"WAIT","headline":"x","reasons":["a","b","c","d"],"cautions":["b"]}"#,
            r#"{"verdict":"WAIT","headline":"x","reasons":["a",""],"cautions":["b"]}"#,
            "not json",
        ] {
            assert!(check_answer(bad).is_err(), "{bad}");
        }
    }
}
