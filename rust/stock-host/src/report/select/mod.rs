//! The AI final selection batch (`stock-surface ai-select`, `plan/impl/DESK-1101-RUN.md` P1-4 ·
//! P1-5; 정민님 2026-11-01: "1. 기본 필터 2. 검색식 3. 종목들 점수화 4. s,a등급 종목들 최종 ai검수 …
//! 헤지펀드 트레이더처럼 … 최종 후보로 산정 … 시나리오 검토해서 더 정교하게 수치 조정 … 종목 최종후보 오르면
//! 그날 매매"; "클라우드 모델은 장전에 … 한번 자동호출").
//!
//! One run of one market's session:
//!
//! 1. the session's candidates ([`candidates`]): stock grade S · A, one review per `(symbol, setup)`;
//! 2. the market read (`MARKET_READ`): the desk's market models as facts ([`facts::market`]) → the
//!    session's regime, favoured and disfavoured setups, key risks — once a session, again only
//!    when its facts changed;
//! 3. each candidate (`CANDIDATE_REVIEW`, [`SelectConfig::parallel_calls`] in flight, in the order
//!    and under the cutoff of "Schedule"): a stored
//!    review of the same `(symbol, setup, scenario id)` (a revision of the scenario keeps it) by the same model and prompts is
//!    reused without a call (정민님: "새로운 셋업 없을 때에는 ai해석 매번 업데이트할 필요가 없기
//!    때문") while the market read's regime is the one it was made under (11-02, [`same_regime`]);
//!    else the facts ([`facts::candidate`]) → the answer → the checker ([`answer`]) → one
//!    rewrite with the failures → settled and stored;
//! 4. the PM pass (`PM_PASS`, two or more final candidates): demotes overlaps to `WATCH` and ranks,
//!    never promotes ([`answer::check_pm`]); its verdict on each final candidate is stored per
//!    `(symbol, setup, scenario id)` of the session ([`store::put_pm_verdicts`]). A run whose PM
//!    pass gives none (fewer than two finals, no engine, a failed call or check) carries the
//!    stored demotions ([`carry_pm_demotions`]): a reused review's `FINAL` never undoes a demotion
//!    an earlier pass of the session made (11-02 audit);
//! 5. the runner's file of the session ([`store::write_day`], `ai_selection.v1`): a row for each
//!    verdict that is new or moved, a missing row for each candidate without one, all at the run's
//!    end instant — the instant the runner can first read them. One run of a market-session at a
//!    time ([`store::lock_day`]); an existing file that does not read is never written over — the
//!    run stops before any call (`AI_DAY_FILE_UNREADABLE`), the file kept.
//!
//! The AI narrows, never widens (AGENTS §2 · §3, 정민님 11-01): it reads only names the stock-grade
//! gate admits; its scenario adjustment is stored and shown, the runner keeps the scenario's own
//! numbers (stage 1); a late, failed or unaffordable review is a missing row and the runner trades
//! the rule (`AI_FALLBACK_RULE`). Nothing of an account goes out (scope (a)).
//!
//! # Budget
//!
//! Each call is a row of the report queue's `usage` ledger (`request_id` = the review id,
//! `aisel-…`). A call goes out only while the KST day's selection calls plus this one's expected
//! cost stay within `budget.daily_usd` and the KST month's calls of every kind plus its worst case
//! within `budget.monthly_usd`; past either it is `AI_BUDGET_EXHAUSTED`. The deadline
//! (`deadline.<M>` of the session) stops new calls the same way (`AI_TIMEOUT`).
//!
//! # Schedule (OVERHAUL-1103 O-19)
//!
//! 11-03 US: 71 names, 39 reviewed, 32 past the deadline. The facts were the bottleneck — 48 s a
//! name with three at once, every one decoding the whole stage-1 snapshot again; the calls took
//! 39 s with 2.3 of 10 in flight on average — and none was built before the market read's call
//! ended. Now:
//!
//! - the facts are built while the market read's call runs (without the read, laid on after —
//!   [`facts::with_market_read`]); a name with a stored review waits for the read, whose regime
//!   decides the reuse; the stage-1 snapshot is decoded once a run (`report::bundle::sources`);
//! - the order is the runner's ([`review_order`]): the names holding a resting seat (its planning
//!   pass's `resting_rank` — `E` within reach first, the standing order, the sector caps — read off
//!   its hot demand document, `pre_open_seats`), then the names whose line is within the pass's
//!   reach of the close (1.5 ATR, the same document's `distance_atr_milli`), then the rest, each
//!   part in [`candidates::read`]'s order. A slot to
//!   build facts is taken in that order (first come, first served), and a call slot as the facts
//!   are done, so a cut falls on the last;
//! - [`SelectConfig::bundles_at_once`] facts at once: past [`BUNDLES_FLOOR`] (11-03's three) a new
//!   build only while the process's resident set is under the report worker's cap
//!   (`company_report.v1.json` `worker.rss_cap_mb`) plus the stage-1 snapshot it holds once for
//!   every name ([`BundleGate`]);
//! - from the cutoff — the deadline less [`SelectConfig::pm_reserve_s`] — no candidate's first
//!   call starts, nor facts whose build and call this run's means say would end past it; the PM
//!   pass starts with the verdicts in by then, and a call already out lands until the deadline,
//!   its final ranked after the pass's ([`rank_late`]). A name left is `AI_TIMEOUT` with the step
//!   it stopped at (`stage`) and its timings.
//!
//! Every review logs and stores (`check.timing`) where its time went — `bundle_wait_ms` ·
//! `bundle_ms` · `read_wait_ms` · `queue_ms` · `call_ms`; the run's end (`AI_SELECT_DONE`
//! `schedule`) the means, the resident set and its peak, the snapshot held and the gate's waits.
//!
//! Exit: 0 every candidate has a verdict (`COMPLETE`), or a run without `--session` on a day the
//! market does not trade (`AI_NOT_A_SESSION_DAY` — US: the NYSE rule, KR: the deployment's KRX
//! table; nothing called), 3 some are missing (`PARTIAL`), 2 the run
//! failed before writing the file (another run holds the session's lock — `AI_SELECT_LOCKED`; the
//! existing file does not read — `AI_DAY_FILE_UNREADABLE`).

pub mod adjust;
pub mod answer;
pub mod candidates;
pub mod config;
pub mod counterfactual;
pub mod facts;
pub mod store;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use chrono::NaiveDate;
use serde_json::{Value, json};

use stock_domain::market::MarketId;
use stock_strategy::playbook::ai_selection::{
    AiConfidence, AiFinalGrade, AiMissingCause, AiMissingRow, AiRunStatus, AiSelectionFile,
    AiSelectionRow, SCHEMA,
};
use tokio::sync::{OwnedSemaphorePermit, Semaphore, mpsc, watch};

use self::answer::{CandidateReview, Checked};
use self::candidates::Candidate;
use self::config::SelectConfig;
use self::facts::{DeskModels, Facts};
use super::config::{ModelPrices, ReportConfig, worst_case_usd};
use super::engine::{Answer, Ask, Engine, EngineError, estimate_tokens_with, load_key};
use super::queue::{self, UsageRow};
use super::worker::now_us;
use crate::surface_http::analysis::InstrumentReads;
use crate::surface_http::runtime::RuntimeConfig;

/// Output tokens a call is expected to spend when no call of the day has said yet.
pub const EXPECTED_OUTPUT_TOKENS: u64 = 4_000;
/// A candidate call's expected length before this run has timed one (module doc, "Schedule";
/// 11-03 Sonnet high: KR 48 s, the US 39 s a review on average).
pub const EXPECTED_CALL_MS: u64 = 45_000;

const USAGE: &str = "stock-surface ai-select --repo-root <repo> --market KR|US \
    [--session YYYY-MM-DD] [--runtime-state <dir>]... [--shadow-config <file>]... \
    [--desk http://127.0.0.1:9120] [--limit N] [--dry-run] [--print-facts SYMBOL]";

const CANDIDATE_INSTRUCTION: &str = "위 묶음의 후보 하나를 판정한다 — 최종 후보(FINAL)·관심(WATCH)·제외(REJECT). \
     시나리오 조정은 레벨 메뉴 id 또는 KEEP 로만. 스키마의 JSON 하나만 답한다.";
const MARKET_INSTRUCTION: &str =
    "위 묶음으로 이번 세션의 시장을 판독한다. 스키마의 JSON 하나만 답한다.";
const PM_INSTRUCTION: &str = "위 최종 후보들을 같은 장부의 포트폴리오로 보고 기대 우위 순서로 순위를 매긴다. \
     같은 재료·같은 이야기로 사실상 한 베팅인 것이 묶음 문장으로 분명할 때만 그 안의 약한 쪽을 keep=false 로 \
     관심으로 내리고, 그 밖에는 모두 keep=true 다. 새 후보를 넣지 않는다. 스키마의 JSON 하나만 답한다.";

/// The batch's arguments.
#[derive(Clone, Debug)]
pub struct Args {
    /// The repository root (`data/`, `config/`, `env/`).
    pub repo_root: PathBuf,
    /// The market.
    pub market: MarketId,
    /// The session; `None` = the next one with candidates.
    pub session: Option<NaiveDate>,
    /// The deployment (`--runtime-state`, `--shadow-config`).
    pub runtime: RuntimeConfig,
    /// The desk's base URL (its market models).
    pub desk: String,
    /// Review the first N candidates only.
    pub limit: Option<usize>,
    /// Build every facts, call nothing, write nothing.
    pub dry_run: bool,
    /// Print this symbol's facts as the model would read them, then stop.
    pub print_facts: Option<String>,
}

/// Parses the arguments after `ai-select`.
///
/// # Errors
///
/// The usage.
pub fn parse_args(args: impl IntoIterator<Item = String>) -> Result<Args, String> {
    let mut repo_root = None;
    let mut market = None;
    let mut session = None;
    let mut runtime = RuntimeConfig::default();
    let mut desk = "http://127.0.0.1:9120".to_owned();
    let mut limit = None;
    let mut dry_run = false;
    let mut print_facts = None;
    let mut args = args.into_iter();
    while let Some(flag) = args.next() {
        match flag.as_str() {
            "--dry-run" => dry_run = true,
            "--repo-root" | "--market" | "--session" | "--runtime-state" | "--shadow-config"
            | "--desk" | "--limit" | "--print-facts" => {
                let value = args.next().ok_or_else(|| USAGE.to_owned())?;
                match flag.as_str() {
                    "--repo-root" => repo_root = Some(PathBuf::from(value)),
                    "--market" => {
                        market = Some(MarketId::from_code(&value).map_err(|_| USAGE.to_owned())?);
                    }
                    "--session" => {
                        session = Some(
                            NaiveDate::parse_from_str(&value, "%Y-%m-%d")
                                .map_err(|_| USAGE.to_owned())?,
                        );
                    }
                    "--runtime-state" => runtime.state_dirs.push(value.into()),
                    "--shadow-config" => runtime.shadow_configs.push(value.into()),
                    "--desk" => desk = value.trim_end_matches('/').to_owned(),
                    "--limit" => limit = Some(value.parse().map_err(|_| USAGE.to_owned())?),
                    _ => print_facts = Some(value),
                }
            }
            _ => return Err(USAGE.to_owned()),
        }
    }
    Ok(Args {
        repo_root: repo_root.ok_or_else(|| USAGE.to_owned())?,
        market: market.ok_or_else(|| USAGE.to_owned())?,
        session,
        runtime,
        desk,
        limit,
        dry_run,
        print_facts,
    })
}

fn log(line: Value) {
    println!("{line}");
}

/// `stock-surface ai-select …`.
pub fn main(args: impl IntoIterator<Item = String>) -> ExitCode {
    let args = match parse_args(args) {
        Ok(args) => args,
        Err(why) => {
            eprintln!("{why}");
            return ExitCode::from(2);
        }
    };
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .worker_threads(4)
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(e) => {
            eprintln!("tokio: {e}");
            return ExitCode::from(2);
        }
    };
    match runtime.block_on(run(args)) {
        Ok(Some(status)) => {
            if status == AiRunStatus::Complete {
                ExitCode::SUCCESS
            } else {
                ExitCode::from(3)
            }
        }
        Ok(None) => ExitCode::SUCCESS,
        Err(why) => {
            log(json!({"event": "AI_SELECT_FAILED", "detail": why}));
            ExitCode::from(2)
        }
    }
}

/// The desk's market models a market read reads, over its local HTTP API (GET only, the five at
/// once); a model the desk does not answer is `None` with why in [`DeskModels::unread`] (the batch
/// and the desk's insight).
pub(crate) async fn desk_models(desk: &str) -> DeskModels {
    let client = match reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .build()
    {
        Ok(client) => client,
        Err(e) => {
            let why = format!("HTTP 클라이언트를 만들지 못함 — {e}");
            return DeskModels {
                unread: facts::DESK_MODELS
                    .iter()
                    .map(|(name, _)| (*name, why.clone()))
                    .collect(),
                ..DeskModels::default()
            };
        }
    };
    let get = |path: &'static str| {
        let client = client.clone();
        let url = format!("{desk}{path}");
        async move {
            let response = client
                .get(url)
                .send()
                .await
                .map_err(|e| format!("데스크에 닿지 못함 — {e}"))?;
            let status = response.status();
            if !status.is_success() {
                return Err(format!("데스크가 HTTP {status} 로 답함"));
            }
            response
                .json::<Value>()
                .await
                .map_err(|e| format!("데스크 답이 JSON 이 아님 — {e}"))
        }
    };
    let [direction, sector_flow, index_strip, macro_panel, calendar] = facts::DESK_MODELS;
    let (d, s, i, m, c) = tokio::join!(
        get(direction.1),
        get(sector_flow.1),
        get(index_strip.1),
        get(macro_panel.1),
        get(calendar.1),
    );
    let mut models = DeskModels::default();
    let mut keep = |name: &'static str, answer: Result<Value, String>| match answer {
        Ok(value) => Some(value),
        Err(why) => {
            models.unread.insert(name, why);
            None
        }
    };
    let (d, s, i, m, c) = (
        keep(direction.0, d),
        keep(sector_flow.0, s),
        keep(index_strip.0, i),
        keep(macro_panel.0, m),
        keep(calendar.0, c),
    );
    models.direction = d;
    models.sector_flow = s;
    models.index_strip = i;
    models.macro_panel = m;
    models.calendar = c;
    models
}

/// What one candidate came to.
enum Outcome {
    /// A stored review of the same key.
    Reused(Box<store::ReviewRow>),
    /// Reviewed now.
    Reviewed(Box<store::ReviewRow>),
    /// No verdict.
    Missing(AiMissingCause, String),
}

/// What every call of a run shares.
struct Ctx {
    cfg: SelectConfig,
    engine: Option<Engine>,
    engine_missing: String,
    prices: Option<ModelPrices>,
    price_revision: String,
    usage: Mutex<Option<rusqlite::Connection>>,
    store: Mutex<rusqlite::Connection>,
    reserved: Mutex<f64>,
    output_seen: Mutex<(u64, u64)>,
    /// The kinds whose schema the API refused as a grammar too large (`grammar_refused`): their
    /// calls go without a structured output format from then on ([`with_schema_text`]).
    no_grammar: Mutex<BTreeSet<String>>,
    /// Each candidate's `STOP_WIDTH` cap by `(symbol, setup)` ([`adjust::width_cap_in`]), read
    /// once a run from the runner's active set.
    caps: BTreeMap<(String, String), adjust::WidthCap>,
    deadline_us: i64,
    /// The candidates' cutoff (module doc, "Schedule"): the deadline less the PM pass's reserve.
    cutoff_us: i64,
    /// This run's facts builds and candidate calls so far (the admission's estimates).
    timing: Mutex<RunTiming>,
    run_id: String,
    market: MarketId,
    session: NaiveDate,
    /// Whether a candidate call has written the candidate prompt's cache (OVERHAUL-1103 O-9):
    /// until then one candidate call goes alone ([`Ctx::warm_lock`]) and the others read the cache
    /// it wrote — 11-03 the eight parallel first calls each wrote it (8 writes, 0 reads).
    cache_warm: std::sync::atomic::AtomicBool,
    /// Held by the candidate call that writes the cache while [`Ctx::cache_warm`] is false.
    warm_lock: tokio::sync::Mutex<()>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn cause_of(e: &EngineError) -> AiMissingCause {
    match e.code {
        "REPORT_OUTPUT_REFUSED" => AiMissingCause::AiRefused,
        "REPORT_SPEND_LIMIT" | "REPORT_BILLING" => AiMissingCause::AiBudgetExhausted,
        "REPORT_ENGINE_NOT_CONFIGURED"
        | "REPORT_ENGINE_AUTH_FAILED"
        | "REPORT_ENGINE_FORBIDDEN" => AiMissingCause::AiNotConfigured,
        _ if e.detail.contains("시간 초과") => AiMissingCause::AiTimeout,
        _ => AiMissingCause::AiApiError,
    }
}

/// Whether the API refused the call's schema as a grammar too large to compile (`HTTP 400`; 11-01
/// 21:32 the candidate review's, every candidate of the first real run).
fn grammar_refused(e: &EngineError) -> bool {
    e.detail.contains("compiled grammar is too large")
}

/// `messages` with `schema` written into the last user turn: the call then goes without a
/// structured output format (`Engine::body_for` of a null schema) and the checker reads the answer.
fn with_schema_text(messages: &[Value], schema: &Value) -> Vec<Value> {
    let mut turns = messages.to_vec();
    let block = json!({"type": "text", "text": format!(
        "[출력 형식] 아래 JSON 스키마에 맞는 JSON 객체 하나만 답한다 — 앞뒤 설명이나 코드 울타리 없이.\n{}",
        serde_json::to_string(schema).unwrap_or_default()
    )});
    if let Some(last) = turns.iter_mut().rev().find(|turn| turn["role"] == "user") {
        let content = match last["content"].take() {
            Value::Array(mut items) => {
                items.push(block);
                Value::Array(items)
            }
            Value::String(text) => json!([{"type": "text", "text": text}, block]),
            _ => json!([block]),
        };
        last["content"] = content;
    }
    turns
}

/// The JSON object of an answer given without a structured output format: from its first `{` to
/// its last `}` (a code fence or words around it dropped); the text itself when it holds none.
fn json_body(text: &str) -> String {
    match (text.find('{'), text.rfind('}')) {
        (Some(open), Some(close)) if open < close => text[open..=close].to_owned(),
        _ => text.to_owned(),
    }
}

fn retryable(e: &EngineError) -> bool {
    matches!(
        e.code,
        "REPORT_RATE_LIMITED" | "REPORT_OVERLOADED" | "REPORT_API_UNREACHABLE"
    )
}

impl Ctx {
    /// Whether a call of `estimate` input tokens may go out (module doc, "Budget"); reserves its
    /// expected cost while it runs.
    fn reserve(&self, estimate: u64, max_tokens: u32) -> Result<f64, String> {
        let prices = self
            .prices
            .ok_or_else(|| format!("단가표에 {} 없음", self.cfg.model))?;
        let now = now_us();
        if now > self.deadline_us {
            return Err("AI_DEADLINE_PASSED: 세션 마감 시각이 지나 새 호출을 하지 않음".to_owned());
        }
        let usage = lock(&self.usage);
        let Some(conn) = usage.as_ref() else {
            return Err("사용량 장부를 열지 못함".to_owned());
        };
        let day = queue::day_kst(now);
        // A ledger that does not read spends nothing more (the cap is taken as reached).
        let (today, _) = queue::spent_selection_on_day(conn, &day).unwrap_or((f64::INFINITY, 0));
        let (month, _) =
            queue::spent_in_month(conn, &queue::month_kst(now)).unwrap_or((f64::INFINITY, 0));
        drop(usage);
        let (seen_out, seen_n) = *lock(&self.output_seen);
        let out = seen_out
            .checked_div(seen_n)
            .unwrap_or(EXPECTED_OUTPUT_TOKENS);
        let expected = (estimate as f64 * prices.input + out as f64 * prices.output) / 1_000_000.0;
        let worst = worst_case_usd(&prices, estimate, max_tokens);
        let mut reserved = lock(&self.reserved);
        budget_check(
            &self.cfg.budget,
            &day,
            Spend {
                today,
                month,
                reserved: *reserved,
                expected,
                worst,
            },
        )?;
        *reserved += expected;
        Ok(expected)
    }

    fn release(&self, expected: f64) {
        let mut reserved = lock(&self.reserved);
        *reserved = (*reserved - expected).max(0.0);
    }

    fn ledger(
        &self,
        review_id: &str,
        n: usize,
        purpose: &str,
        result: &Result<Answer, EngineError>,
    ) {
        let (status, outcome, usage) = match result {
            Ok(answer) => (
                Some(answer.http_status),
                "OK".to_owned(),
                Some(answer.usage.clone()),
            ),
            Err(e) => (
                e.http_status,
                e.code.to_owned(),
                e.usage.as_deref().cloned(),
            ),
        };
        let usage = usage.unwrap_or_default();
        if usage.output_tokens > 0 {
            let mut seen = lock(&self.output_seen);
            seen.0 += usage.output_tokens;
            seen.1 += 1;
        }
        let at = now_us();
        if let Some(conn) = lock(&self.usage).as_ref() {
            let _ = queue::record_usage(
                conn,
                &UsageRow {
                    call_id: format!("{review_id}#{n}"),
                    request_id: review_id.to_owned(),
                    day_kst: queue::day_kst(at),
                    at_us: at,
                    model: if usage.model.is_empty() {
                        self.cfg.model.clone()
                    } else {
                        usage.model.clone()
                    },
                    purpose: purpose.to_owned(),
                    http_status: status,
                    outcome,
                    input_tokens: usage.input_tokens,
                    output_tokens: usage.output_tokens,
                    cache_creation_input_tokens: usage.cache_creation_input_tokens,
                    cache_read_input_tokens: usage.cache_read_input_tokens,
                    cost_usd: usage.cost_usd,
                    fallback_from: usage.fallback_from.clone(),
                    cost_note: usage.cost_note.clone(),
                    price_revision: self.price_revision.clone(),
                },
            );
        }
    }

    /// One call of `kind` (`n` = its number within the review, `purpose` `WRITE` · `REWRITE`),
    /// retried once on a rate limit, an overload or a lost connection.
    async fn ask(
        &self,
        review_id: &str,
        n: &mut usize,
        purpose: &str,
        kind: &str,
        schema: Value,
        messages: &[Value],
    ) -> Result<Answer, (AiMissingCause, String)> {
        let Some(engine) = &self.engine else {
            return Err((AiMissingCause::AiNotConfigured, self.engine_missing.clone()));
        };
        let system = &self.cfg.prompts[kind];
        let texts: Vec<&str> = messages
            .iter()
            .flat_map(|m| m["content"].as_array().into_iter().flatten())
            .filter_map(|c| c["text"].as_str())
            .collect();
        let estimate = estimate_tokens_with(system, &texts);
        let max_tokens = self.cfg.max_tokens_of(kind);
        let mut ask = Ask {
            system: system.as_str(),
            schema,
            effort: self.cfg.effort_of(kind),
            max_tokens,
        };
        let mut turns = messages.to_vec();
        if lock(&self.no_grammar).contains(kind) {
            turns = with_schema_text(&turns, &ask.schema);
            ask.schema = Value::Null;
        }
        // The candidate prompt's cache is written by one call alone; the parallel others wait for
        // it and read the cache (O-9). A failed warming call hands the lock to the next waiter.
        let warming = if kind == "candidate_review"
            && !self.cache_warm.load(std::sync::atomic::Ordering::Acquire)
        {
            let guard = self.warm_lock.lock().await;
            if self.cache_warm.load(std::sync::atomic::Ordering::Acquire) {
                None
            } else {
                Some(guard)
            }
        } else {
            None
        };
        // A call ends by the session's deadline, so no verdict lands after it (the runner's
        // resting pass reads the file right after the deadline and judges each candidate once).
        let limit = Duration::from_secs(self.cfg.call_timeout_s + 30);
        let mut retried = false;
        loop {
            let expected = self.reserve(estimate, max_tokens).map_err(|why| {
                if why.starts_with("AI_DEADLINE_PASSED") {
                    (AiMissingCause::AiTimeout, why)
                } else {
                    (AiMissingCause::AiBudgetExhausted, why)
                }
            })?;
            *n += 1;
            let left = u64::try_from(self.deadline_us.saturating_sub(now_us()).max(1_000_000))
                .unwrap_or(1_000_000);
            let limit = limit.min(Duration::from_micros(left));
            let result =
                match tokio::time::timeout(limit, engine.call_for(purpose, &ask, &turns)).await {
                    Ok(result) => result,
                    Err(_) => Err(EngineError {
                        code: "REPORT_API_UNREACHABLE",
                        detail: format!("응답 시간 초과 ({}초)", limit.as_secs()),
                        http_status: None,
                        usage: None,
                    }),
                };
            self.ledger(review_id, *n, purpose, &result);
            self.release(expected);
            match result {
                Ok(mut answer) => {
                    if ask.schema.is_null() {
                        answer.text = json_body(&answer.text);
                    }
                    if warming.is_some() {
                        self.cache_warm
                            .store(true, std::sync::atomic::Ordering::Release);
                    }
                    return Ok(answer);
                }
                // The schema's grammar refused: the same call again without the format, the
                // schema in the turn; this kind's later calls go so at once.
                Err(e) if grammar_refused(&e) && !ask.schema.is_null() => {
                    log(json!({"event": "AI_GRAMMAR_REFUSED", "kind": kind, "detail": e.detail}));
                    lock(&self.no_grammar).insert(kind.to_owned());
                    turns = with_schema_text(&turns, &ask.schema);
                    ask.schema = Value::Null;
                }
                Err(e) if !retried && retryable(&e) && !e.detail.contains("시간 초과") => {
                    retried = true;
                    tokio::time::sleep(Duration::from_secs(20)).await;
                }
                Err(e) => return Err((cause_of(&e), format!("{}: {}", e.code, e.detail))),
            }
        }
    }

    fn review_id(&self, what: &str) -> String {
        format!(
            "aisel-{}-{}-{what}-{}",
            self.market.code(),
            self.session,
            now_us()
        )
    }
}

/// What a call would add to what is spent (module doc, "Budget"), USD.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spend {
    /// The KST day's selection calls so far (`queue::spent_selection_on_day`).
    pub today: f64,
    /// The KST month's calls of every kind so far (`queue::spent_in_month`).
    pub month: f64,
    /// Calls of this run in flight, their expected cost.
    pub reserved: f64,
    /// This call's expected cost.
    pub expected: f64,
    /// This call's worst case (`worst_case_usd`).
    pub worst: f64,
}

/// Whether a call may go out under `budget` (module doc, "Budget"): the day's selection spend with
/// the calls in flight and this one's expected cost within `daily_usd`, the month's spend with them
/// and this one's worst case within `monthly_usd`. Past either = the refusal in words
/// (`AI_BUDGET_DAY` · `AI_BUDGET_MONTH`, the batch's `AI_BUDGET_EXHAUSTED`).
///
/// # Errors
///
/// The cap it would pass.
pub fn budget_check(budget: &config::Budget, day: &str, s: Spend) -> Result<(), String> {
    let daily = budget.daily_cap(day);
    if s.today + s.reserved + s.expected > daily {
        return Err(format!(
            "AI_BUDGET_DAY: 오늘(KST {day}) 선정 사용 ${:.2} + 진행 중 ${:.2} + 이번 ${:.2} > 하루 한도 ${:.2}",
            s.today, s.reserved, s.expected, daily
        ));
    }
    if s.month + s.reserved + s.worst > budget.monthly_usd {
        return Err(format!(
            "AI_BUDGET_MONTH: 이번 달 사용 ${:.2} + 진행 중 ${:.2} + 이번 최대 ${:.2} > 월 한도 ${:.2}",
            s.month, s.reserved, s.worst, budget.monthly_usd
        ));
    }
    Ok(())
}

fn user_turn(text: &str, instruction: &str) -> Value {
    json!({"role": "user", "content": [
        {"type": "text", "text": text},
        {"type": "text", "text": instruction}
    ]})
}

/// The cited items of an answer (every id its sentences name), for the desk's "근거 n".
pub(crate) fn cited(answer: &Value, facts: &Facts) -> Value {
    fn ids(value: &Value, out: &mut BTreeSet<String>) {
        match value {
            Value::Object(map) => {
                if let Some(list) = map.get("evidence").and_then(Value::as_array) {
                    out.extend(list.iter().filter_map(Value::as_str).map(str::to_owned));
                }
                for v in map.values() {
                    ids(v, out);
                }
            }
            Value::Array(items) => items.iter().for_each(|v| ids(v, out)),
            Value::String(s) if s.starts_with('L') && facts_menu_like(s) => {
                out.insert(s.clone());
            }
            _ => {}
        }
    }
    fn facts_menu_like(s: &str) -> bool {
        s.len() >= 3 && s[1..].chars().all(|c| c.is_ascii_digit())
    }
    let mut set = BTreeSet::new();
    ids(answer, &mut set);
    let registry = facts.registry();
    Value::Array(
        set.iter()
            .filter_map(|id| registry.get(id.as_str()))
            .map(|e| serde_json::to_value(e).unwrap_or(Value::Null))
            .collect(),
    )
}

/// Whether a stored review decided at `decided_at_us` was made under the regime of the session's
/// market read `now` (module doc, step 3): its regime is the newest read at or before it
/// ([`store::regime_at`]). No read now, or none then, = the same (nothing says otherwise).
fn same_regime(ctx: &Ctx, now: Option<&Value>, decided_at_us: i64) -> bool {
    let Some(current) = now.and_then(|read| read["regime"].as_str()) else {
        return true;
    };
    match store::regime_at(&lock(&ctx.store), ctx.market.code(), decided_at_us) {
        Ok(Some(then)) => then == current,
        Ok(None) | Err(_) => true,
    }
}

/// How a candidate's facts are built at an instant (UTC µs) — a blocking read of its lake, without
/// the market read (laid on after, [`facts::with_market_read`]); the batch's = [`facts::candidate`]
/// over the run's instrument reads.
type FactsBuild = dyn Fn(&Candidate, i64) -> Result<Facts, String> + Send + Sync;

/// The session's market read as the reviews wait for it (module doc, "Schedule"): `None` until
/// its call ends, then the read (`None` inside when it failed).
type ReadWait = watch::Receiver<Option<Arc<Option<Value>>>>;

/// The market read once its call ended (a closed channel = no read).
async fn read_of(mut read: ReadWait) -> Arc<Option<Value>> {
    match read.wait_for(Option::is_some).await {
        Ok(held) => Option::clone(&held).unwrap_or_else(|| Arc::new(None)),
        Err(_) => Arc::new(None),
    }
}

/// Milliseconds from `from_us` to `to_us` (0 when the clock went back).
fn ms_between(from_us: i64, to_us: i64) -> u64 {
    u64::try_from(to_us.saturating_sub(from_us) / 1_000).unwrap_or(0)
}

/// Where a review's time went (module doc, "Schedule"), ms: waiting for a slot to build its facts
/// (from the reviews' start), building them, waiting for the market read after them, waiting for a
/// call slot, and its calls (a rewrite included).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize)]
struct Timing {
    bundle_wait_ms: u64,
    bundle_ms: u64,
    read_wait_ms: u64,
    queue_ms: u64,
    call_ms: u64,
}

/// A review's end: what it came to, its timings and the step it ended at (`REUSED` · `REVIEWED`,
/// or the step a missing one stopped at — `REUSE_READ` · `BEFORE_BUNDLE` · `BUNDLE` ·
/// `BEFORE_CALL` · `CALL` · `CHECK` · `STORE`, or `UNFINISHED` when none came by the deadline).
struct Done {
    outcome: Outcome,
    timing: Timing,
    stage: &'static str,
}

impl Done {
    fn missing(cause: AiMissingCause, why: String, stage: &'static str, timing: Timing) -> Done {
        Done {
            outcome: Outcome::Missing(cause, why),
            timing,
            stage,
        }
    }
}

/// One step's running total of a run: sum, count, max, ms.
#[derive(Clone, Copy, Debug, Default)]
struct Took {
    sum_ms: u64,
    n: u64,
    max_ms: u64,
}

impl Took {
    fn add(&mut self, ms: u64) {
        self.sum_ms = self.sum_ms.saturating_add(ms);
        self.n += 1;
        self.max_ms = self.max_ms.max(ms);
    }

    fn mean_ms(&self) -> Option<u64> {
        self.sum_ms.checked_div(self.n)
    }

    fn to_json(self) -> Value {
        json!({"n": self.n, "mean_ms": self.mean_ms(), "max_ms": self.max_ms})
    }
}

/// The run's facts builds and candidate calls so far — the estimates the admission reads.
#[derive(Clone, Copy, Debug, Default)]
struct RunTiming {
    bundles: Took,
    calls: Took,
}

impl RunTiming {
    /// `(facts build, candidate call)` expected now, ms: this run's means; a build none has
    /// timed yet is 0 (nothing known against it), a call [`EXPECTED_CALL_MS`].
    fn estimates(&self) -> (u64, u64) {
        (
            self.bundles.mean_ms().unwrap_or(0),
            self.calls.mean_ms().unwrap_or(EXPECTED_CALL_MS),
        )
    }
}

/// Whether a step expected to take `est_ms` from `now_us` ends by `by_us`.
fn ends_by(now_us: i64, est_ms: u64, by_us: i64) -> bool {
    now_us.saturating_add(i64::try_from(est_ms.saturating_mul(1_000)).unwrap_or(i64::MAX)) <= by_us
}

/// `HH:MM:SS <zone>` of an instant in `market`'s exchange zone (the refusals' words).
fn local_clock(market: MarketId, at_us: i64) -> String {
    chrono::DateTime::<chrono::Utc>::from_timestamp_micros(at_us).map_or_else(
        || at_us.to_string(),
        |at| {
            at.with_timezone(&stock_data::calendar::market_tz(market))
                .format("%H:%M:%S %Z")
                .to_string()
        },
    )
}

/// Whether a candidate's facts may start building at `now_us` (module doc, "Schedule"): its build
/// and its first call (`est` = this run's means, [`RunTiming::estimates`]) end by the cutoff — the
/// deadline less the PM pass's reserve — and by the deadline. Else the refusal (`AI_TIMEOUT`).
///
/// # Errors
///
/// `AI_DEADLINE_PASSED: …` with the instants and the estimates.
fn bundle_admits(
    market: MarketId,
    now_us: i64,
    est: (u64, u64),
    cutoff_us: i64,
    deadline_us: i64,
) -> Result<(), String> {
    let (bundle_ms, call_ms) = est;
    let both = bundle_ms.saturating_add(call_ms);
    if ends_by(now_us, both, cutoff_us) && ends_by(now_us, both, deadline_us) {
        return Ok(());
    }
    Err(format!(
        "AI_DEADLINE_PASSED: 후보 검수 마감 {}(세션 마감 {} − PM 몫)까지 묶음 {:.0}s + 호출 {:.0}s(이번 실행 평균)가 남지 않아 묶음을 만들지 않음",
        local_clock(market, cutoff_us),
        local_clock(market, deadline_us),
        bundle_ms as f64 / 1_000.0,
        call_ms as f64 / 1_000.0
    ))
}

/// Whether a candidate's first call may start at `now_us` (module doc, "Schedule"): before the
/// cutoff, and its expected length (`call_ms`) ends by the deadline — a call already out may land
/// after the cutoff, never after the deadline. Else the refusal (`AI_TIMEOUT`).
///
/// # Errors
///
/// `AI_DEADLINE_PASSED: …` with the instants and the estimate.
fn call_admits(
    market: MarketId,
    now_us: i64,
    call_ms: u64,
    cutoff_us: i64,
    deadline_us: i64,
) -> Result<(), String> {
    if now_us <= cutoff_us && ends_by(now_us, call_ms, deadline_us) {
        return Ok(());
    }
    Err(format!(
        "AI_DEADLINE_PASSED: 후보 검수 마감 {}(세션 마감 {} − PM 몫)이 지났거나 호출 {:.0}s(이번 실행 평균)가 세션 마감 전에 끝나지 않아 첫 호출을 하지 않음",
        local_clock(market, cutoff_us),
        local_clock(market, deadline_us),
        call_ms as f64 / 1_000.0
    ))
}

/// The slots to build facts and the memory gate (module doc, "Schedule"): a slot is taken in the
/// review order (the semaphore is first come, first served), and then a build starts while fewer
/// than [`BUNDLES_FLOOR`] are building, or while the process's resident set is under the cap — the
/// report worker's (`company_report.v1.json` `worker.rss_cap_mb`, a request's budget) plus the
/// stage-1 snapshot the process holds once for every name (`UniverseCache`, counted once, not per
/// build).
struct BundleGate {
    slots: Arc<Semaphore>,
    building: std::sync::atomic::AtomicUsize,
    cap_mb: f64,
    /// Builds that waited for the resident set.
    waits: std::sync::atomic::AtomicUsize,
}

/// Held while one facts build runs ([`BundleGate::building`]).
struct Building<'a>(&'a std::sync::atomic::AtomicUsize);

impl Drop for Building<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, std::sync::atomic::Ordering::AcqRel);
    }
}

/// How often a build waiting for the resident set looks again.
const RSS_POLL: Duration = Duration::from_millis(250);

/// Builds the memory gate never holds back (module doc, "Schedule"): 11-03 ran three at once, each
/// decoding the whole stage-1 snapshot for itself, and the machine held; a working set that stays
/// over the ceiling after a decode never takes the batch below it.
pub const BUNDLES_FLOOR: usize = 3;

/// The process's resident set and private commit, MB (`None` = the OS did not say).
fn memory_mb() -> Option<(f64, f64, f64)> {
    use crate::observability::{Measured, OsProbe, ProcessProbe};
    match OsProbe.memory() {
        Measured::Value(m) => Some((
            m.rss_bytes as f64 / 1_048_576.0,
            m.peak_rss_bytes as f64 / 1_048_576.0,
            m.private_commit_bytes as f64 / 1_048_576.0,
        )),
        Measured::Unavailable(_) => None,
    }
}

/// The stage-1 snapshots the process holds (`UniverseCache` census `bytes`), MB.
fn held_snapshot_mb() -> f64 {
    stock_analysis::read::UniverseCache::global()
        .census()
        .iter()
        .filter_map(|held| held["bytes"].as_f64())
        .sum::<f64>()
        / 1_048_576.0
}

impl BundleGate {
    fn new(at_once: usize, cap_mb: u64) -> BundleGate {
        BundleGate {
            slots: Arc::new(Semaphore::new(at_once.max(1))),
            building: std::sync::atomic::AtomicUsize::new(0),
            cap_mb: cap_mb as f64,
            waits: std::sync::atomic::AtomicUsize::new(0),
        }
    }

    /// Whether a build may start with `building` running at a resident set of `rss_mb` under a
    /// ceiling of `ceiling_mb`: below [`BUNDLES_FLOOR`] always, else under the ceiling (an unknown
    /// resident set does not hold one).
    fn opens(building: usize, rss_mb: Option<f64>, ceiling_mb: f64) -> bool {
        building < BUNDLES_FLOOR || rss_mb.is_none_or(|rss| rss < ceiling_mb)
    }

    /// A slot (in the order asked), once the resident set lets a build start; `None` = closed.
    async fn slot(&self) -> Option<OwnedSemaphorePermit> {
        let slot = Arc::clone(&self.slots).acquire_owned().await.ok()?;
        let mut waited = false;
        loop {
            let rss = memory_mb().map(|(rss, _, _)| rss);
            let building = self.building.load(std::sync::atomic::Ordering::Acquire);
            if Self::opens(building, rss, self.cap_mb + held_snapshot_mb()) {
                return Some(slot);
            }
            if !waited {
                waited = true;
                self.waits.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
            }
            tokio::time::sleep(RSS_POLL).await;
        }
    }

    /// Counts one build while the guard lives.
    fn building(&self) -> Building<'_> {
        self.building
            .fetch_add(1, std::sync::atomic::Ordering::AcqRel);
        Building(&self.building)
    }
}

/// One candidate (module doc, step 3 and "Schedule"). `slot` = the slot the dispatcher took for its
/// facts in the review order (`None` = take one now); `t0_us` = the reviews' start.
#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
async fn review_one(
    ctx: Arc<Ctx>,
    build: Arc<FactsBuild>,
    cand: Candidate,
    read: ReadWait,
    gate: Arc<BundleGate>,
    calls: Arc<Semaphore>,
    slot: Option<OwnedSemaphorePermit>,
    t0_us: i64,
) -> Done {
    let mut timing = Timing::default();
    let (scenario_id, scenario_rev) = cand.scenario_key();
    let hit = store::reusable(
        &lock(&ctx.store),
        cand.market.code(),
        &cand.symbol,
        &cand.setup,
        &scenario_id,
        &ctx.cfg.model,
        &ctx.cfg.prompt_revision,
    );
    match hit {
        // 정민님 2026-11-02 ("장전에 판단 달라지면"): a review made under another market regime is
        // judged again — the 08:14 run read the regime anew and reused the 01:14 verdicts made
        // under the old one. Same regime (or no read now) = reused as before.
        Ok(Some(row)) => {
            let now = read_of(read.clone()).await;
            if same_regime(&ctx, (*now).as_ref(), row.decided_at_us) {
                return Done {
                    outcome: Outcome::Reused(Box::new(row)),
                    timing,
                    stage: "REUSED",
                };
            }
        }
        Ok(None) => {}
        Err(why) => {
            return Done::missing(AiMissingCause::AiApiError, why, "REUSE_READ", timing);
        }
    }
    let slot = match slot {
        Some(slot) => slot,
        None => match gate.slot().await {
            Some(slot) => slot,
            None => {
                return Done::missing(
                    AiMissingCause::AiBundleFailed,
                    "closed".into(),
                    "BEFORE_BUNDLE",
                    timing,
                );
            }
        },
    };
    let bundle_at = now_us();
    timing.bundle_wait_ms = ms_between(t0_us, bundle_at);
    let estimates = lock(&ctx.timing).estimates();
    if let Err(why) = bundle_admits(
        ctx.market,
        bundle_at,
        estimates,
        ctx.cutoff_us,
        ctx.deadline_us,
    ) {
        return Done::missing(AiMissingCause::AiTimeout, why, "BEFORE_BUNDLE", timing);
    }
    let built = {
        let building = gate.building();
        let (build, c) = (Arc::clone(&build), cand.clone());
        let built = tokio::task::spawn_blocking(move || build(&c, bundle_at)).await;
        drop(building);
        drop(slot);
        built
    };
    timing.bundle_ms = ms_between(bundle_at, now_us());
    let facts = match built {
        Ok(Ok(facts)) => facts,
        Ok(Err(why)) => {
            return Done::missing(AiMissingCause::AiBundleFailed, why, "BUNDLE", timing);
        }
        Err(e) => {
            return Done::missing(
                AiMissingCause::AiBundleFailed,
                e.to_string(),
                "BUNDLE",
                timing,
            );
        }
    };
    lock(&ctx.timing).bundles.add(timing.bundle_ms);
    // The market read laid on the facts once its call ended (built meanwhile — O-19).
    let read_at = now_us();
    let market_read = read_of(read).await;
    timing.read_wait_ms = ms_between(read_at, now_us());
    let facts = match (*market_read).as_ref() {
        Some(read) => match facts::with_market_read(facts, read, bundle_at.saturating_mul(1_000)) {
            Ok(facts) => facts,
            Err(why) => {
                return Done::missing(AiMissingCause::AiBundleFailed, why, "BUNDLE", timing);
            }
        },
        None => facts,
    };
    // The bundle as sent, kept beside the verdict (a failed write costs the comparison, never the
    // review).
    let (market_code, session_text) = (cand.market.code(), cand.session.to_string());
    if let Err(why) = store::save_bundle(
        &lock(&ctx.store),
        &store::BundleRow {
            facts_hash: &facts.hash,
            kind: "CANDIDATE_REVIEW",
            market: market_code,
            session: &session_text,
            symbol: &cand.symbol,
            setup: &cand.setup,
            stored_at_us: now_us(),
            text: &facts.text,
        },
    ) {
        log(json!({"event": "AI_BUNDLE_NOT_KEPT", "symbol": cand.symbol, "detail": why}));
    }
    let queued_at = now_us();
    let Ok(_permit) = calls.acquire().await else {
        return Done::missing(
            AiMissingCause::AiApiError,
            "closed".into(),
            "BEFORE_CALL",
            timing,
        );
    };
    let started = now_us();
    timing.queue_ms = ms_between(queued_at, started);
    let call_ms = lock(&ctx.timing).estimates().1;
    if let Err(why) = call_admits(ctx.market, started, call_ms, ctx.cutoff_us, ctx.deadline_us) {
        return Done::missing(AiMissingCause::AiTimeout, why, "BEFORE_CALL", timing);
    }
    let review_id = ctx.review_id(&format!("{}-{}", cand.symbol, cand.setup));
    let first_turn = user_turn(&facts.text, CANDIDATE_INSTRUCTION);
    let mut n = 0usize;
    let first = match ctx
        .ask(
            &review_id,
            &mut n,
            "WRITE",
            "candidate_review",
            answer::candidate_schema(),
            std::slice::from_ref(&first_turn),
        )
        .await
    {
        Ok(answer) => answer,
        Err((cause, why)) => {
            timing.call_ms = ms_between(started, now_us());
            return Done::missing(cause, why, "CALL", timing);
        }
    };
    let mut cost = first.usage.cost_usd;
    let mut checked: Result<Checked<CandidateReview>, String> =
        answer::check_candidate(&first.text, &facts);
    // A first answer whose only failures the settle step cuts (a long list, a long one-liner) is
    // settled as it is — no second ask (OVERHAUL-1103 O-9).
    let needs_rewrite = match &checked {
        Ok(c) => answer::worth_a_rewrite(&c.failures),
        Err(_) => true,
    };
    let mut first_failures = Value::Null;
    if needs_rewrite {
        let failures = match &checked {
            Ok(c) => c.failures.clone(),
            Err(why) => vec![answer::Failure {
                at: "answer".into(),
                code: "PARSE".into(),
                detail: why.clone(),
            }],
        };
        first_failures = serde_json::to_value(&failures).unwrap_or(Value::Null);
        let turns = vec![
            first_turn,
            json!({"role": "assistant", "content": [{"type": "text", "text": first.text}]}),
            json!({"role": "user", "content": [{"type": "text", "text": answer::rewrite_instruction(&failures)}]}),
        ];
        match ctx
            .ask(
                &review_id,
                &mut n,
                "REWRITE",
                "candidate_review",
                answer::candidate_schema(),
                &turns,
            )
            .await
        {
            Ok(second) => {
                cost += second.usage.cost_usd;
                checked = answer::check_candidate(&second.text, &facts);
            }
            Err((cause, why)) => {
                // The first answer stands if it parsed; its failing sentences are dropped below.
                if checked.is_err() {
                    timing.call_ms = ms_between(started, now_us());
                    return Done::missing(cause, why, "CALL", timing);
                }
            }
        }
    }
    timing.call_ms = ms_between(started, now_us());
    lock(&ctx.timing).calls.add(timing.call_ms);
    let settled = match checked.and_then(answer::settle_candidate) {
        Ok(settled) => settled,
        Err(why) => {
            return Done::missing(AiMissingCause::AiCheckFailed, why, "CHECK", timing);
        }
    };
    let answer_json = serde_json::to_value(&settled.answer).unwrap_or(Value::Null);
    let cap = ctx
        .caps
        .get(&(cand.symbol.clone(), cand.setup.clone()))
        .cloned()
        .unwrap_or_else(|| adjust::WidthCap::fallback("배치가 이 후보의 상한을 읽지 않음"));
    let check = adjust::check(
        &settled.answer.scenario_adjust,
        &cand.scenario,
        &facts.menu,
        facts.atr,
        &cap,
    );
    // D8: a FINAL on an adjustment the checker refuses goes to the runner as WATCH; the store keeps
    // the AI's own verdict beside the demotion ([`verdict_grade`]).
    let own = adjust::own(&cand.scenario, &facts.menu, facts.atr, &cap);
    let demotion = adjust::demotion(&settled.answer.final_grade, &check, &own);
    let mut notes = settled.notes.clone();
    if let Some(d) = &demotion {
        notes.push(format!("{}: {}", d.cause, d.failures.join("; ")));
        log(
            json!({"event": d.cause, "symbol": cand.symbol, "setup": cand.setup,
                   "failures": d.failures}),
        );
    }
    let decided_at_us = now_us();
    // OVERHAUL-1103 O-28: the scenario's plan beside the AI's, once (module `counterfactual`).
    let counterfactual = counterfactual::row(
        &review_id,
        &cand,
        &scenario_id,
        scenario_rev,
        decided_at_us,
        &check,
        facts.atr,
        &facts.menu,
    );
    let row = store::ReviewRow {
        review_id: review_id.clone(),
        kind: "CANDIDATE_REVIEW".into(),
        run_id: ctx.run_id.clone(),
        market: cand.market.code().into(),
        session: cand.session.to_string(),
        symbol: cand.symbol.clone(),
        setup: cand.setup.clone(),
        scenario_id,
        scenario_rev,
        facts_hash: facts.hash.clone(),
        model: ctx.cfg.model.clone(),
        prompt_revision: ctx.cfg.prompt_revision.clone(),
        decided_at_us,
        final_grade: Some(settled.answer.final_grade.clone()),
        rank: Some(settled.answer.rank),
        confidence: Some(settled.answer.confidence.clone()),
        cited: cited(&answer_json, &facts),
        answer: json!({
            "review": answer_json,
            "menu": facts.to_json()["menu"],
            "adjust_check": check,
            "demotion": demotion,
            "strategies": cand.strategies,
            "stock_grade": cand.stock_grade,
            "card_grade": cand.card_grade,
            "score_ppm": cand.score_ppm,
            "head": facts.head,
            "missing_inputs": facts.missing,
        }),
        check: json!({
            "checker": answer::CHECKER_REVISION,
            "first_failures": first_failures,
            "notes": notes,
            "calls": n,
            "seconds": (now_us() - started) as f64 / 1e6,
            "timing": timing,
        }),
        cost_usd: cost,
    };
    if let Err(why) = store::insert_review(&lock(&ctx.store), &row) {
        return Done::missing(AiMissingCause::AiApiError, why, "STORE", timing);
    }
    // A record that does not write is said, never the verdict's failure.
    if let Err(why) = store::put_counterfactual(&lock(&ctx.store), &counterfactual) {
        log(json!({"event": "AI_ADJUST_COUNTERFACTUAL_NOT_KEPT", "symbol": cand.symbol,
                   "setup": cand.setup, "detail": why}));
    }
    Done {
        outcome: Outcome::Reviewed(Box::new(row)),
        timing,
        stage: "REVIEWED",
    }
}

/// Where a candidate stands in the review order (module doc, "Schedule").
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Tier {
    /// Holds a resting seat of the runner's planning pass (`pre_open_seats`).
    Seated,
    /// Its line within reach of the close (the runner's hot demand `distance_atr_milli` ≤
    /// `RESTING_REACH_ATR_MILLI`, 1.5 ATR — the reach its resting pass seats first).
    Near,
    /// The others.
    Rest,
}

impl Tier {
    const fn code(self) -> &'static str {
        match self {
            Tier::Seated => "SEATED",
            Tier::Near => "NEAR",
            Tier::Rest => "REST",
        }
    }
}

/// The runner's standing of `market`'s instruments (module doc, "Schedule"), read off its hot
/// demand document (`hot_demand.v1.json` of each `--runtime-state`): the instruments holding a
/// resting seat (its planning pass's `resting_rank` — `E` within reach first, the standing order,
/// the sector caps — named from KR 08:00 / US 08:00 ET), and the candidates whose line is within
/// the pass's reach of their close (`distance_atr_milli`, the runner's `hot_set::atr_milli` —
/// 1.5 ATR, `RESTING_REACH_ATR_MILLI`); `note` = what was read (each file's age, or why not).
#[derive(Clone, Debug, Default)]
struct Standing {
    seated: BTreeSet<String>,
    near: BTreeSet<String>,
    note: Vec<Value>,
}

fn standing(runtime: &RuntimeConfig, market: MarketId, now_ns: i64) -> Standing {
    use crate::composition::runner::RESTING_REACH_ATR_MILLI;
    use stock_stream::hot_demand::{DemandReason, HotDemandDocument, hot_demand_path};
    let mut out = Standing::default();
    for dir in &runtime.state_dirs {
        let file = hot_demand_path(dir).display().to_string();
        match HotDemandDocument::read(dir) {
            Ok(Some(doc)) => {
                let seats = doc.pre_open_seats_of(market);
                let near: BTreeSet<String> = doc
                    .entries
                    .iter()
                    .filter(|e| {
                        e.market == market
                            && e.distance_atr_milli
                                .is_some_and(|milli| milli <= RESTING_REACH_ATR_MILLI)
                            && matches!(
                                e.reason,
                                DemandReason::EntryNearCandidate | DemandReason::SetupWatch
                            )
                    })
                    .map(|e| e.instrument_id.clone())
                    .collect();
                out.note.push(
                    json!({"file": file, "seated": seats.len(), "near": near.len(),
                                     "age_s": (now_ns - doc.produced_at_ns) / 1_000_000_000}),
                );
                out.seated.extend(seats);
                out.near.extend(near);
            }
            Ok(None) => out.note.push(json!({"file": file, "unread": "NO_FILE"})),
            Err(e) => out
                .note
                .push(json!({"file": file, "unread": e.to_string()})),
        }
    }
    out
}

/// The review order (module doc, "Schedule"): the candidates whose instrument holds a resting
/// seat, then those whose line is within reach, then the rest — each part in the order given
/// ([`candidates::read`]'s: stock grade S before A before B, then the score). Stable.
fn review_order(
    cands: Vec<Candidate>,
    seated: &BTreeSet<String>,
    near: &BTreeSet<String>,
) -> Vec<(Tier, Candidate)> {
    let mut out: Vec<(Tier, Candidate)> = cands
        .into_iter()
        .map(|cand| {
            let tier = if seated.contains(&cand.symbol) {
                Tier::Seated
            } else if near.contains(&cand.symbol) {
                Tier::Near
            } else {
                Tier::Rest
            };
            (tier, cand)
        })
        .collect();
    out.sort_by_key(|(tier, _)| *tier);
    out
}

/// Takes a slot to build facts for each candidate in the review order (module doc, "Schedule")
/// and starts its review; one with a stored review starts at once (the market read decides it,
/// off this loop). Each review's end goes to `done`.
#[allow(clippy::too_many_arguments)]
async fn dispatch(
    ctx: Arc<Ctx>,
    build: Arc<FactsBuild>,
    cands: Vec<Candidate>,
    read: ReadWait,
    gate: Arc<BundleGate>,
    calls: Arc<Semaphore>,
    done: mpsc::UnboundedSender<(Candidate, Done)>,
    t0_us: i64,
) {
    let start = |cand: Candidate, slot: Option<OwnedSemaphorePermit>| {
        let (ctx, build, read, gate, calls, done) = (
            Arc::clone(&ctx),
            Arc::clone(&build),
            read.clone(),
            Arc::clone(&gate),
            Arc::clone(&calls),
            done.clone(),
        );
        tokio::spawn(async move {
            let end = review_one(ctx, build, cand.clone(), read, gate, calls, slot, t0_us).await;
            let _ = done.send((cand, end));
        });
    };
    let mut to_build = Vec::new();
    for cand in cands {
        let (scenario_id, _) = cand.scenario_key();
        let fresh = matches!(
            store::reusable(
                &lock(&ctx.store),
                cand.market.code(),
                &cand.symbol,
                &cand.setup,
                &scenario_id,
                &ctx.cfg.model,
                &ctx.cfg.prompt_revision,
            ),
            Ok(None)
        );
        if fresh {
            to_build.push(cand);
        } else {
            start(cand, None);
        }
    }
    for cand in to_build {
        let estimates = lock(&ctx.timing).estimates();
        if let Err(why) = bundle_admits(
            ctx.market,
            now_us(),
            estimates,
            ctx.cutoff_us,
            ctx.deadline_us,
        ) {
            let timing = Timing {
                bundle_wait_ms: ms_between(t0_us, now_us()),
                ..Timing::default()
            };
            let _ = done.send((
                cand,
                Done::missing(AiMissingCause::AiTimeout, why, "BEFORE_BUNDLE", timing),
            ));
            continue;
        }
        match gate.slot().await {
            Some(slot) => start(cand, Some(slot)),
            None => {
                let _ = done.send((
                    cand,
                    Done::missing(
                        AiMissingCause::AiBundleFailed,
                        "closed".into(),
                        "BEFORE_BUNDLE",
                        Timing::default(),
                    ),
                ));
            }
        }
    }
}

/// The PM pass's deterministic order of the final candidates: confidence, the review's own rank,
/// the card score.
fn pm_order_key(v: &Verdict) -> (u8, i64, i64) {
    (
        match v.confidence {
            AiConfidence::High => 0,
            AiConfidence::Medium => 1,
            AiConfidence::Low => 2,
        },
        v.review["rank"].as_i64().unwrap_or(i64::MAX),
        -v.cand.score_ppm,
    )
}

/// The verdicts that landed after the PM pass started (module doc, "Schedule"): a demotion an
/// earlier pass of the session stored carries ([`carry_pm_demotions`] — never a promotion), and the
/// finals are ranked after `after` (the pass's last rank) in the pass's order. What was carried and
/// what did not read.
fn rank_late(ctx: &Ctx, after: u32, late: &mut [Verdict]) -> (Vec<String>, Vec<String>) {
    let carried = carry_pm_demotions(
        &lock(&ctx.store),
        ctx.market.code(),
        &ctx.session.to_string(),
        late,
    );
    let mut finals: Vec<usize> = (0..late.len())
        .filter(|&i| late[i].grade == AiFinalGrade::Final)
        .collect();
    finals.sort_by_key(|&i| pm_order_key(&late[i]));
    for v in late.iter_mut() {
        v.rank = None;
    }
    for (n, i) in finals.into_iter().enumerate() {
        late[i].rank = Some(after.saturating_add(u32::try_from(n + 1).unwrap_or(u32::MAX)));
    }
    carried
}

/// The review's event with its timings laid in (module doc, "Schedule").
fn with_timing(mut event: Value, timing: Timing) -> Value {
    if let (Some(map), Ok(Value::Object(fields))) =
        (event.as_object_mut(), serde_json::to_value(timing))
    {
        map.extend(fields);
    }
    event
}

/// What the run's reviews came to (module doc, step 3): the verdicts in before the PM pass, those
/// after it (`late`), the missing.
#[derive(Default)]
struct Tally {
    verdicts: Vec<Verdict>,
    late: Vec<Verdict>,
    missing: Vec<(Candidate, AiMissingCause, String)>,
    seen: BTreeSet<(String, String)>,
    reviewed: usize,
    reused: usize,
    cost: f64,
}

impl Tally {
    fn take(
        &mut self,
        ctx: &Ctx,
        tiers: &BTreeMap<(String, String), Tier>,
        cand: Candidate,
        end: Done,
        late: bool,
    ) {
        let key = (cand.symbol.clone(), cand.setup.clone());
        let tier = tiers.get(&key).map_or("REST", |tier| tier.code());
        self.seen.insert(key);
        match end.outcome {
            Outcome::Reused(row) | Outcome::Reviewed(row) => {
                let row = *row;
                let fresh = row.run_id == ctx.run_id;
                if fresh {
                    self.reviewed += 1;
                    self.cost += row.cost_usd;
                } else {
                    self.reused += 1;
                }
                let event = if fresh { "AI_REVIEWED" } else { "AI_REUSED" };
                log(with_timing(
                    json!({"event": event,
                           "symbol": cand.symbol, "setup": cand.setup,
                           "grade": row.final_grade, "confidence": row.confidence,
                           "cost_usd": row.cost_usd, "review_id": row.review_id,
                           "tier": tier, "late": late}),
                    end.timing,
                ));
                let review = row.answer["review"].clone();
                let verdict = Verdict {
                    grade: verdict_grade(&row),
                    confidence: confidence_of(row.confidence.as_deref().unwrap_or("LOW")),
                    rank: None,
                    review_id: row.review_id,
                    facts_hash: row.facts_hash,
                    review,
                    cand,
                };
                if late {
                    self.late.push(verdict);
                } else {
                    self.verdicts.push(verdict);
                }
            }
            Outcome::Missing(cause, detail) => {
                log(with_timing(
                    json!({"event": "AI_MISSING", "symbol": cand.symbol, "setup": cand.setup,
                           "cause": cause.code(), "detail": detail, "stage": end.stage,
                           "tier": tier, "late": late}),
                    end.timing,
                ));
                self.missing.push((cand, cause, detail));
            }
        }
    }
}

/// Every review's end from `done` until each of `eligible` is in or `until_us` (module doc,
/// "Schedule"); `late` = after the PM pass started. Whether `until_us` came first, and whether the
/// channel closed (every review ended) with one not in.
async fn collect(
    tally: &mut Tally,
    ctx: &Ctx,
    tiers: &BTreeMap<(String, String), Tier>,
    done: &mut mpsc::UnboundedReceiver<(Candidate, Done)>,
    eligible: usize,
    until_us: i64,
    late: bool,
) -> (bool, bool) {
    while tally.seen.len() < eligible {
        // What is in already counts, whatever the clock says.
        match done.try_recv() {
            Ok((cand, end)) => {
                tally.take(ctx, tiers, cand, end, late);
                continue;
            }
            Err(mpsc::error::TryRecvError::Disconnected) => return (false, true),
            Err(mpsc::error::TryRecvError::Empty) => {}
        }
        let Ok(left) = u64::try_from(until_us.saturating_sub(now_us())) else {
            return (true, false);
        };
        match tokio::time::timeout(Duration::from_micros(left), done.recv()).await {
            Ok(Some((cand, end))) => tally.take(ctx, tiers, cand, end, late),
            Ok(None) => return (false, true),
            Err(_) => return (true, false),
        }
    }
    (false, false)
}

/// The reviews' ends until each of `eligible` is in or the cutoff, the PM pass over the verdicts
/// in by then, and the ends after it until the deadline (module doc, "Schedule"): a final that
/// lands after the pass started ranks after the pass's ([`rank_late`]); a name not in by the
/// deadline is missing (`AI_TIMEOUT`, `UNFINISHED`). The tally, the PM pass's notes, whether the
/// cutoff came first, how many landed late.
async fn settle_reviews(
    ctx: &Ctx,
    tiers: &BTreeMap<(String, String), Tier>,
    eligible: &[Candidate],
    done: &mut mpsc::UnboundedReceiver<(Candidate, Done)>,
) -> (Tally, Value, bool, usize) {
    let mut tally = Tally::default();
    let (cut, closed) = collect(
        &mut tally,
        ctx,
        tiers,
        done,
        eligible.len(),
        ctx.cutoff_us,
        false,
    )
    .await;
    if cut {
        log(
            json!({"event": "AI_PM_RESERVE", "cutoff": local_clock(ctx.market, ctx.cutoff_us),
                   "in": tally.seen.len(), "pending": eligible.len() - tally.seen.len()}),
        );
    }
    let by_key = |a: &Verdict, b: &Verdict| {
        (&a.cand.symbol, &a.cand.setup).cmp(&(&b.cand.symbol, &b.cand.setup))
    };
    tally.verdicts.sort_by(by_key);
    let pm = pm_pass(ctx, &mut tally.verdicts).await;
    // A call already out when the pass started lands until the deadline.
    let closed = closed
        || collect(
            &mut tally,
            ctx,
            tiers,
            done,
            eligible.len(),
            ctx.deadline_us,
            true,
        )
        .await
        .1;
    for cand in eligible {
        if tally
            .seen
            .contains(&(cand.symbol.clone(), cand.setup.clone()))
        {
            continue;
        }
        let (cause, why) = if closed {
            (
                AiMissingCause::AiApiError,
                "검수 작업이 결과 없이 끝남".to_owned(),
            )
        } else {
            (
                AiMissingCause::AiTimeout,
                "AI_DEADLINE_PASSED: 세션 마감까지 끝나지 않음(묶음 또는 호출 진행 중)".to_owned(),
            )
        };
        tally.take(
            ctx,
            tiers,
            cand.clone(),
            Done::missing(cause, why, "UNFINISHED", Timing::default()),
            true,
        );
    }
    let late = tally.late.len();
    if late > 0 {
        let after = tally
            .verdicts
            .iter()
            .filter_map(|v| v.rank)
            .max()
            .unwrap_or(0);
        let (carried, unread) = rank_late(ctx, after, &mut tally.late);
        log(
            json!({"event": "AI_LATE_VERDICTS", "n": late, "ranked_after": after,
                   "carried": carried, "carry_unread": unread}),
        );
        tally.verdicts.append(&mut tally.late);
        tally.verdicts.sort_by(by_key);
    }
    (tally, pm, cut, late)
}

/// The market read of the session (module doc, step 2): the stored one when its facts are the same.
async fn market_read(ctx: &Ctx, facts: &Facts, setups: &[String]) -> Result<Value, String> {
    let session = ctx.session.to_string();
    if let Ok(Some(row)) = store::market_read(&lock(&ctx.store), ctx.market.code(), &session)
        && row.facts_hash == facts.hash
        && row.prompt_revision == ctx.cfg.prompt_revision
    {
        return Ok(row.answer);
    }
    let review_id = ctx.review_id("MARKET");
    let session_text = ctx.session.to_string();
    if let Err(why) = store::save_bundle(
        &lock(&ctx.store),
        &store::BundleRow {
            facts_hash: &facts.hash,
            kind: "MARKET_READ",
            market: ctx.market.code(),
            session: &session_text,
            symbol: "MARKET",
            setup: "MARKET",
            stored_at_us: now_us(),
            text: &facts.text,
        },
    ) {
        log(json!({"event": "AI_BUNDLE_NOT_KEPT", "symbol": "MARKET", "detail": why}));
    }
    let turn = user_turn(&facts.text, MARKET_INSTRUCTION);
    let mut n = 0usize;
    let first = ctx
        .ask(
            &review_id,
            &mut n,
            "WRITE",
            "market_read",
            answer::market_schema(),
            std::slice::from_ref(&turn),
        )
        .await
        .map_err(|(cause, why)| format!("{}: {why}", cause.code()))?;
    let mut cost = first.usage.cost_usd;
    let mut checked = answer::check_market(&first.text, facts, setups);
    if !matches!(&checked, Ok(c) if c.failures.is_empty()) {
        let failures = match &checked {
            Ok(c) => c.failures.clone(),
            Err(why) => vec![answer::Failure {
                at: "answer".into(),
                code: "PARSE".into(),
                detail: why.clone(),
            }],
        };
        let turns = vec![
            turn,
            json!({"role": "assistant", "content": [{"type": "text", "text": first.text}]}),
            json!({"role": "user", "content": [{"type": "text", "text": answer::rewrite_instruction(&failures)}]}),
        ];
        if let Ok(second) = ctx
            .ask(
                &review_id,
                &mut n,
                "REWRITE",
                "market_read",
                answer::market_schema(),
                &turns,
            )
            .await
        {
            cost += second.usage.cost_usd;
            checked = answer::check_market(&second.text, facts, setups);
        }
    }
    let settled = checked.and_then(answer::settle_market)?;
    let answer_json = serde_json::to_value(&settled.answer).unwrap_or(Value::Null);
    let row = store::ReviewRow {
        review_id,
        kind: "MARKET_READ".into(),
        run_id: ctx.run_id.clone(),
        market: ctx.market.code().into(),
        session,
        symbol: String::new(),
        setup: String::new(),
        scenario_id: String::new(),
        scenario_rev: 0,
        facts_hash: facts.hash.clone(),
        model: ctx.cfg.model.clone(),
        prompt_revision: ctx.cfg.prompt_revision.clone(),
        decided_at_us: now_us(),
        final_grade: None,
        rank: None,
        confidence: None,
        cited: cited(&answer_json, facts),
        answer: answer_json.clone(),
        check: json!({"checker": answer::CHECKER_REVISION, "notes": settled.notes, "calls": n,
                      "missing_inputs": facts.missing}),
        cost_usd: cost,
    };
    store::insert_review(&lock(&ctx.store), &row)?;
    Ok(answer_json)
}

/// A verdict of one `(symbol, setup)` after the PM pass.
#[derive(Clone, Debug)]
struct Verdict {
    cand: Candidate,
    review_id: String,
    facts_hash: String,
    grade: AiFinalGrade,
    rank: Option<u32>,
    confidence: AiConfidence,
    review: Value,
}

fn grade_of(code: &str) -> AiFinalGrade {
    match code {
        "FINAL" => AiFinalGrade::Final,
        "WATCH" => AiFinalGrade::Watch,
        _ => AiFinalGrade::Reject,
    }
}

/// The verdict a stored review puts in the runner's file: its own (`final_grade`), or the one its
/// `demotion` wrote (D8 — `AI_ADJUST_INVALID`, [`adjust::demotion`]).
fn verdict_grade(row: &store::ReviewRow) -> AiFinalGrade {
    match row.answer["demotion"]["to"].as_str() {
        Some(to) => grade_of(to),
        None => grade_of(row.final_grade.as_deref().unwrap_or("REJECT")),
    }
}

fn confidence_of(code: &str) -> AiConfidence {
    match code {
        "HIGH" => AiConfidence::High,
        "MEDIUM" => AiConfidence::Medium,
        _ => AiConfidence::Low,
    }
}

/// The PM pass (module doc, step 4) over the final verdicts; ranks every final candidate.
async fn pm_pass(ctx: &Ctx, verdicts: &mut [Verdict]) -> Value {
    let mut finals: Vec<usize> = (0..verdicts.len())
        .filter(|&i| verdicts[i].grade == AiFinalGrade::Final)
        .collect();
    // The deterministic order: confidence, the review's own rank, the card score.
    finals.sort_by_key(|&i| pm_order_key(&verdicts[i]));
    let mut notes = json!({"finals": finals.len()});
    // Whether this run's pass gave a verdict on its finals (else the stored ones carry).
    let mut judged = false;
    if finals.len() >= 2 && ctx.engine.is_some() {
        let rows: Vec<facts::Final> = finals
            .iter()
            .map(|&i| {
                let v = &verdicts[i];
                let first = |key: &str| {
                    v.review[key][0]["text"]
                        .as_str()
                        .unwrap_or_default()
                        .to_owned()
                };
                facts::Final {
                    symbol: v.cand.symbol.clone(),
                    setup: v.cand.setup.clone(),
                    name: String::new(),
                    rank: v.review["rank"].as_i64().unwrap_or(0),
                    confidence: v.confidence.code().to_owned(),
                    one_line: v.review["one_line"].as_str().unwrap_or_default().to_owned(),
                    thesis: first("thesis"),
                    bear: first("bear_case"),
                    score_ppm: v.cand.score_ppm,
                    stock_grade: v.cand.stock_grade.clone(),
                    sector: String::new(),
                }
            })
            .collect();
        match facts::pm(ctx.market, ctx.session, &rows, now_us()) {
            Ok(pm_facts) => {
                let keys: Vec<(String, String)> = rows
                    .iter()
                    .map(|r| (r.symbol.clone(), r.setup.clone()))
                    .collect();
                let review_id = ctx.review_id("PM");
                let mut n = 0usize;
                let turn = user_turn(&pm_facts.text, PM_INSTRUCTION);
                match ctx
                    .ask(
                        &review_id,
                        &mut n,
                        "WRITE",
                        "pm_pass",
                        answer::pm_schema(&keys),
                        std::slice::from_ref(&turn),
                    )
                    .await
                {
                    Ok(answer) => match answer::check_pm(&answer.text, &pm_facts, &keys) {
                        Ok(checked) => {
                            let checked = answer::settle_pm(checked);
                            let mut order: Vec<usize> = Vec::new();
                            for row in &checked.answer.ranked {
                                if let Some(&i) = finals.iter().find(|&&i| {
                                    verdicts[i].cand.symbol == row.symbol
                                        && verdicts[i].cand.setup == row.setup
                                }) {
                                    if !row.keep {
                                        verdicts[i].grade = AiFinalGrade::Watch;
                                    }
                                    order.push(i);
                                }
                            }
                            for &i in &finals {
                                if !order.contains(&i) {
                                    order.push(i);
                                }
                            }
                            finals = order;
                            judged = true;
                            let decided_at_us = now_us();
                            let pm_rows: Vec<store::PmVerdict> = finals
                                .iter()
                                .map(|&i| {
                                    let v = &verdicts[i];
                                    store::PmVerdict {
                                        market: ctx.market.code().into(),
                                        session: ctx.session.to_string(),
                                        symbol: v.cand.symbol.clone(),
                                        setup: v.cand.setup.clone(),
                                        scenario_id: v.cand.scenario_key().0,
                                        keep: v.grade == AiFinalGrade::Final,
                                        review_id: v.review_id.clone(),
                                        pm_review_id: review_id.clone(),
                                        run_id: ctx.run_id.clone(),
                                        decided_at_us,
                                    }
                                })
                                .collect();
                            if let Err(why) = store::put_pm_verdicts(&lock(&ctx.store), &pm_rows) {
                                log(
                                    json!({"event": "AI_PM_VERDICTS_NOT_STORED", "pm": review_id,
                                           "detail": why}),
                                );
                            }
                            let answer_json =
                                serde_json::to_value(&checked.answer).unwrap_or(Value::Null);
                            let _ = store::insert_review(
                                &lock(&ctx.store),
                                &store::ReviewRow {
                                    review_id: review_id.clone(),
                                    kind: "PM_PASS".into(),
                                    run_id: ctx.run_id.clone(),
                                    market: ctx.market.code().into(),
                                    session: ctx.session.to_string(),
                                    symbol: String::new(),
                                    setup: String::new(),
                                    scenario_id: String::new(),
                                    scenario_rev: 0,
                                    facts_hash: pm_facts.hash.clone(),
                                    model: ctx.cfg.model.clone(),
                                    prompt_revision: ctx.cfg.prompt_revision.clone(),
                                    decided_at_us: now_us(),
                                    final_grade: None,
                                    rank: None,
                                    confidence: None,
                                    cited: cited(&answer_json, &pm_facts),
                                    answer: answer_json,
                                    check: json!({"notes": checked.notes}),
                                    cost_usd: answer.usage.cost_usd,
                                },
                            );
                            notes = json!({"finals": rows.len(), "pm": review_id,
                                           "notes": checked.notes});
                        }
                        Err(why) => notes = json!({"finals": rows.len(), "pm_failed": why}),
                    },
                    Err((cause, why)) => {
                        notes = json!({"finals": rows.len(), "pm_failed": format!("{}: {why}", cause.code())});
                    }
                }
            }
            Err(why) => notes = json!({"finals": finals.len(), "pm_failed": why}),
        }
    }
    // A stored demotion carries only when this run's pass was due and did not answer (no engine, the
    // call or its check failed). With fewer than two finals there is no overlap to judge: an earlier
    // demotion against a name no longer final does not hold the one left.
    if !judged && finals.len() >= 2 {
        let (carried, unread) = carry_pm_demotions(
            &lock(&ctx.store),
            ctx.market.code(),
            &ctx.session.to_string(),
            verdicts,
        );
        if !carried.is_empty() {
            log(json!({"event": "AI_PM_CARRIED", "carried": carried}));
            notes["pm_carried"] = json!(carried);
        }
        if !unread.is_empty() {
            log(json!({"event": "AI_PM_CARRY_UNREAD", "detail": unread}));
            notes["pm_carry_unread"] = json!(unread);
        }
    }
    let mut rank = 0u32;
    for i in finals {
        if verdicts[i].grade == AiFinalGrade::Final {
            rank += 1;
            verdicts[i].rank = Some(rank);
        } else {
            verdicts[i].rank = None;
        }
    }
    notes
}

/// The stored PM verdicts carried onto `verdicts` when this run's PM pass gave none (module doc,
/// step 4; 11-02 audit): each final candidate whose `(symbol, setup, scenario id)` the latest PM
/// pass of `market`'s `session` demoted is `WATCH` again. Never promotes. Returns the keys carried
/// (`symbol setup (pm pass)`) and the reads that failed — such a candidate keeps its verdict.
fn carry_pm_demotions(
    conn: &rusqlite::Connection,
    market: &str,
    session: &str,
    verdicts: &mut [Verdict],
) -> (Vec<String>, Vec<String>) {
    let mut carried = Vec::new();
    let mut unread = Vec::new();
    for v in verdicts
        .iter_mut()
        .filter(|v| v.grade == AiFinalGrade::Final)
    {
        let (scenario_id, _) = v.cand.scenario_key();
        match store::pm_verdict(
            conn,
            market,
            session,
            &v.cand.symbol,
            &v.cand.setup,
            &scenario_id,
        ) {
            Ok(Some(held)) if !held.keep => {
                v.grade = AiFinalGrade::Watch;
                carried.push(format!(
                    "{} {} ({})",
                    v.cand.symbol, v.cand.setup, held.pm_review_id
                ));
            }
            Ok(_) => {}
            Err(why) => unread.push(format!("{} {}: {why}", v.cand.symbol, v.cand.setup)),
        }
    }
    (carried, unread)
}

/// An existing runner file at `path` that does not read (`why`; 11-02 audit): said, and kept — the
/// run writes nothing over it. The refusal's words (`AI_DAY_FILE_UNREADABLE`, exit 2).
fn day_file_unreadable(path: &Path, why: &str) -> String {
    log(
        json!({"event": "AI_DAY_FILE_UNREADABLE", "file": path.display().to_string(),
               "detail": why, "kept": true}),
    );
    format!(
        "AI_DAY_FILE_UNREADABLE: {} 를 읽지 못해 덮어쓰지 않음(그대로 둠) — {why}",
        path.display()
    )
}

/// The runner file after this run (module doc, step 5).
fn merged_file(
    held: Option<AiSelectionFile>,
    ctx: &Ctx,
    verdicts: &[Verdict],
    missing: &[(Candidate, AiMissingCause, String)],
    at_ns: i64,
) -> AiSelectionFile {
    let mut file = held.unwrap_or_else(|| AiSelectionFile {
        schema: SCHEMA.to_owned(),
        market: ctx.market.code().to_owned(),
        session: ctx.session.to_string(),
        run_id: String::new(),
        produced_at_ns: 0,
        model: String::new(),
        prompt_revision: String::new(),
        status: AiRunStatus::Partial,
        rows: Vec::new(),
        missing: Vec::new(),
    });
    for v in verdicts {
        let latest = file
            .rows
            .iter()
            .filter(|r| r.symbol == v.cand.symbol && r.setup == v.cand.setup)
            .max_by_key(|r| r.decided_at_ns);
        let moved = latest.is_none_or(|r| {
            r.final_grade != v.grade
                || r.rank != v.rank
                || r.confidence != v.confidence
                || r.review_id != v.review_id
        });
        if moved {
            file.rows.push(AiSelectionRow {
                symbol: v.cand.symbol.clone(),
                setup: v.cand.setup.clone(),
                strategies: v.cand.strategies.clone(),
                final_grade: v.grade,
                rank: v.rank,
                confidence: v.confidence,
                decided_at_ns: at_ns,
                review_id: v.review_id.clone(),
                bundle_hash: v.facts_hash.clone(),
                // OVERHAUL-1103 O-17: the review's earnings view, for the gate (under its
                // exception) and the measure.
                earnings_view: serde_json::from_value::<answer::CandidateReview>(v.review.clone())
                    .ok()
                    .and_then(|review| review.earnings_view)
                    .and_then(|view| view.view()),
            });
        }
    }
    for (cand, cause, detail) in missing {
        file.missing.push(AiMissingRow {
            symbol: cand.symbol.clone(),
            setup: cand.setup.clone(),
            cause: *cause,
            detail: detail.chars().take(400).collect(),
            at_ns,
        });
    }
    file.run_id = ctx.run_id.clone();
    file.produced_at_ns = at_ns;
    file.model = ctx.cfg.model.clone();
    file.prompt_revision = ctx.cfg.prompt_revision.clone();
    file.status = if missing.is_empty() {
        AiRunStatus::Complete
    } else {
        AiRunStatus::Partial
    };
    file
}

fn setups_of(cands: &[Candidate]) -> Vec<(String, usize)> {
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for c in cands {
        *counts.entry(c.setup.clone()).or_default() += 1;
    }
    counts.into_iter().collect()
}

/// Why a run at `now_us` of `market` calls nothing: the market's local date then is not one of its
/// trading days — US: a weekend day or an NYSE holiday (`UsRuleCalendar::nyse`); KR: the
/// deployment's KRX table (`kr`, the shadow config's boot calendar — lunar holidays are data, not
/// a rule) says closed. `None` = a trading day, or a calendar that cannot judge the day (none
/// given, the date outside its table — the run goes on as before).
fn not_a_session_day(
    market: MarketId,
    now_us: i64,
    kr: Option<&dyn stock_data::calendar::TradingDayVerdict>,
) -> Option<String> {
    let day = chrono::DateTime::<chrono::Utc>::from_timestamp_micros(now_us)?
        .with_timezone(&stock_data::calendar::market_tz(market))
        .date_naive();
    let open = match market {
        MarketId::Us => stock_data::calendar::UsRuleCalendar::nyse("ai-select")
            .ok()?
            .is_trading_day(day)
            .ok()?,
        MarketId::Kr => kr?.is_open_day(day)?,
    };
    (!open).then(|| match market {
        MarketId::Us => {
            format!("{day} 은 뉴욕 거래일이 아님(주말·휴장) — 다음 세션 아침 실행이 검수")
        }
        MarketId::Kr => {
            format!("{day} 은 KRX 거래일이 아님(주말·휴장) — 다음 세션 아침 실행이 검수")
        }
    })
}

async fn run(args: Args) -> Result<Option<AiRunStatus>, String> {
    let root = args.repo_root.clone();
    let cfg = SelectConfig::load(&root)?;
    let report = ReportConfig::load(&root)?;
    // 정민님 2026-11-01: re-asking on a material disclosure is off until turned on, and the batch
    // has no disclosure trigger yet — a file that turns it on is said, not silently ignored.
    if cfg.reuse.rerun_on_material_disclosure {
        log(json!({"event": "AI_REUSE_DISCLOSURE_RERUN_NOT_WIRED",
                   "detail": "reuse.rerun_on_material_disclosure = true, 공시 재검수 경로가 아직 없어 키 재사용 규칙 그대로"}));
    }
    let started = now_us();
    // A scheduled run (no --session) on a day the market does not trade calls nothing: the next
    // session's own morning run reviews it (DESK-1101-RUN P1-6, 11-03 — the tasks run Mon-Fri; a
    // KR weekday holiday read off the deployment's KRX table, 11-04).
    if args.session.is_none() {
        let kr = match args.market {
            MarketId::Kr => match crate::surface_http::outlook::shadow(&args.runtime) {
                Ok((shadow, _)) => shadow.market_calendar(MarketId::Kr),
                Err(why) => {
                    log(json!({"event": "AI_SESSION_DAY_UNJUDGED", "market": "KR", "detail": why}));
                    None
                }
            },
            MarketId::Us => None,
        };
        let kr = kr
            .as_deref()
            .map(|c| c as &dyn stock_data::calendar::TradingDayVerdict);
        if let Some(why) = not_a_session_day(args.market, started, kr) {
            log(
                json!({"event": "AI_NOT_A_SESSION_DAY", "market": args.market.code(), "detail": why}),
            );
            return Ok(None);
        }
    }
    let session = match args.session {
        Some(session) => session,
        None => candidates::next_session(
            &args.runtime,
            args.market,
            candidates::session_floor(args.market, started),
        )?,
    };
    let data_state = root.join("data").join("state");
    let all = candidates::read(&args.runtime, &data_state, args.market, session)?;
    // The review order (module doc, "Schedule"): the runner's seats, then near, then the rest;
    // `--limit` takes the first of it.
    let seat_read = standing(&args.runtime, args.market, now_us().saturating_mul(1_000));
    let mut ordered = review_order(
        all.iter().filter(|c| c.reviewed()).cloned().collect(),
        &seat_read.seated,
        &seat_read.near,
    );
    if let Some(limit) = args.limit {
        ordered.truncate(limit);
    }
    let tiers: BTreeMap<(String, String), Tier> = ordered
        .iter()
        .map(|(tier, c)| ((c.symbol.clone(), c.setup.clone()), *tier))
        .collect();
    let eligible: Vec<Candidate> = ordered.into_iter().map(|(_, c)| c).collect();
    let in_tier = |tier: Tier| tiers.values().filter(|t| **t == tier).count();
    let order = json!({"seated": in_tier(Tier::Seated), "near": in_tier(Tier::Near),
                       "rest": in_tier(Tier::Rest), "read": seat_read.note});
    let setups = setups_of(&eligible);
    let setup_codes: Vec<String> = setups.iter().map(|(code, _)| code.clone()).collect();
    let mut models = desk_models(&args.desk).await;
    // OVERHAUL-1103 O-17b item 3: this week's earnings of the session's S · A candidates.
    let graded: Vec<(String, String)> = eligible
        .iter()
        .map(|c| (c.symbol.clone(), c.stock_grade.clone()))
        .collect();
    models.week_earnings = Some(facts::week_earnings(&root, args.market, session, &graded));
    let market_facts = facts::market(args.market, session, &models, &setups, started)?;
    let reads = Arc::new(
        InstrumentReads::new(&root).with_live_state(args.runtime.state_dirs.first().cloned()),
    );
    log(
        json!({"event": "AI_SELECT_START", "market": args.market.code(), "session": session.to_string(),
               "candidates": all.len(), "eligible": eligible.len(), "model": cfg.model,
               "prompt_revision": cfg.prompt_revision, "dry_run": args.dry_run}),
    );
    log(json!({"event": "AI_ORDER", "market": args.market.code(), "order": order.clone()}));
    if args.dry_run || args.print_facts.is_some() {
        return dry_run(
            &args,
            &cfg,
            &report,
            &eligible,
            &market_facts,
            &reads,
            started,
        )
        .map(|()| None);
    }
    // The width cap each candidate's adjustment is checked against (`adjust::package_cap`): its
    // deployed package's, the runner's active set read once a run; 20 % with why when unread.
    let packages =
        crate::surface_http::scenario::active_set(&args.runtime, started.saturating_mul(1_000));
    let caps: BTreeMap<(String, String), adjust::WidthCap> = eligible
        .iter()
        .map(|cand| {
            let cap = match &packages {
                Ok((set, _)) => adjust::width_cap_in(set, cand),
                Err(why) => adjust::WidthCap::fallback(&format!("러너 패키지를 읽지 못함 — {why}")),
            };
            ((cand.symbol.clone(), cand.setup.clone()), cap)
        })
        .collect();
    drop(packages);
    let fallbacks: Vec<&str> = caps
        .values()
        .filter(|cap| {
            cap.ppm == adjust::FALLBACK_STOP_WIDTH_CAP_PPM && cap.source.starts_with("기본")
        })
        .map(|cap| cap.source.as_str())
        .collect();
    if let Some(first) = fallbacks.first() {
        log(json!({"event": "AI_WIDTH_CAP_FALLBACK", "n": fallbacks.len(), "first": first}));
    }
    let prices = report.prices.usd_per_mtok.get(&cfg.model).copied();
    let (engine, engine_missing) = match load_key(&root, &report.engine) {
        Ok((key, shape)) => {
            let mut settings = report.engine.clone();
            settings.model = cfg.model.clone();
            settings.request_timeout_s = cfg.call_timeout_s;
            let endpoint = settings.endpoint.clone();
            match Engine::new(&settings, &endpoint, key, shape, report.prices.clone()) {
                Ok(engine) => (Some(engine), String::new()),
                Err(e) => (None, format!("{}: {}", e.code, e.detail)),
            }
        }
        Err(e) => (None, format!("{}: {}", e.code, e.detail)),
    };
    let run_id = format!("aisel-run-{}-{session}-{started}", args.market.code());
    let path = store::day_path(&root, args.market.code(), &session.to_string());
    // One run of a market-session at a time (11-02 audit): two runs merging into the same file
    // would each drop the other's rows. Held to the run's end (the guard removes it).
    let (_day_lock, stale) =
        store::lock_day(&path, &format!("{run_id} pid={}", std::process::id()))?;
    if let Some(stale) = stale {
        log(
            json!({"event": "AI_SELECT_LOCK_STALE", "lock": store::lock_path(&path).display().to_string(),
                   "held": stale.held, "age_s": stale.age_s}),
        );
    }
    // An existing runner file that does not read is never written over (11-02 audit: its rows
    // were dropped): refused before any call, the file kept as it is.
    if let Err(why) = store::read_day(&path) {
        return Err(day_file_unreadable(&path, &why));
    }
    let store_conn = store::open(&root)?;
    if let Err(why) = store::save_prompts(&store_conn, &cfg.prompt_revision, started, &cfg.prompts)
    {
        log(json!({"event": "AI_PROMPTS_NOT_KEPT", "detail": why}));
    }
    // OVERHAUL-1103 O-28: the earlier reviews' counterfactual rows linked to the lots their
    // candidates filled (the runner's ENTRY notes, read-only) — said, never the run's failure.
    match counterfactual::link_fills(&store_conn, &args.runtime, started) {
        Ok(0) => {}
        Ok(linked) => log(json!({"event": "AI_ADJUST_COUNTERFACTUAL_LINKED", "rows": linked})),
        Err(why) => log(json!({"event": "AI_ADJUST_COUNTERFACTUAL_LINK_FAILED", "detail": why})),
    }
    store::start_run(
        &store_conn,
        &run_id,
        args.market.code(),
        &session.to_string(),
        started,
        &cfg.model,
        &cfg.prompt_revision,
    )?;
    let deadline_us = cfg.deadline_us(args.market, session)?;
    let cutoff_us = deadline_us.saturating_sub(
        i64::try_from(cfg.pm_reserve_s.saturating_mul(1_000_000)).unwrap_or(i64::MAX),
    );
    let ctx = Arc::new(Ctx {
        deadline_us,
        cutoff_us,
        timing: Mutex::new(RunTiming::default()),
        cfg,
        engine,
        engine_missing,
        prices,
        price_revision: report.prices.revision.clone(),
        usage: Mutex::new(queue::open(&root, true).ok().flatten()),
        store: Mutex::new(store_conn),
        reserved: Mutex::new(0.0),
        output_seen: Mutex::new((0, 0)),
        no_grammar: Mutex::new(BTreeSet::new()),
        caps,
        run_id: run_id.clone(),
        market: args.market,
        session,
        cache_warm: std::sync::atomic::AtomicBool::new(false),
        warm_lock: tokio::sync::Mutex::new(()),
    });
    // The run's assembly budget (lead 11-03: US documents assembled at bundle time held to a
    // share a name and a total a run — the US batch ends before 08:20 ET).
    let assemble = Arc::new(crate::report::bundle::sources::AssembleBudget::run());
    let build: Arc<FactsBuild> = {
        let (root, runtime, reads) = (root.clone(), args.runtime.clone(), Arc::clone(&reads));
        Arc::new(move |cand: &Candidate, at_us: i64| {
            facts::candidate(&root, &runtime, &reads, cand, None, at_us, &assemble)
        })
    };
    let gate = Arc::new(BundleGate::new(
        ctx.cfg.bundles_at_once,
        report.worker.rss_cap_mb,
    ));
    let calls = Arc::new(Semaphore::new(ctx.cfg.parallel_calls));
    let (read_tx, read_rx) = watch::channel(None);
    let (done_tx, mut done_rx) = mpsc::unbounded_channel();
    // The facts are built while the market read's call runs (module doc, "Schedule").
    tokio::spawn(dispatch(
        Arc::clone(&ctx),
        Arc::clone(&build),
        eligible.clone(),
        read_rx,
        Arc::clone(&gate),
        Arc::clone(&calls),
        done_tx,
        now_us(),
    ));
    let read = match market_read(&ctx, &market_facts, &setup_codes).await {
        Ok(read) => Some(read),
        Err(why) => {
            log(json!({"event": "AI_MARKET_READ_FAILED", "detail": why}));
            None
        }
    };
    read_tx.send_replace(Some(Arc::new(read.clone())));
    let (tally, pm, cut, late) = settle_reviews(&ctx, &tiers, &eligible, &mut done_rx).await;
    drop(read_tx);
    let Tally {
        verdicts,
        missing,
        reviewed,
        reused,
        cost,
        ..
    } = tally;
    let memory = memory_mb();
    let took = *lock(&ctx.timing);
    let schedule = json!({
        "order": order,
        "bundles_at_once": ctx.cfg.bundles_at_once, "parallel_calls": ctx.cfg.parallel_calls,
        "bundle": took.bundles.to_json(), "call": took.calls.to_json(),
        "pm_reserve_s": ctx.cfg.pm_reserve_s, "pm_cutoff_reached": cut, "late": late,
        "rss_mb": memory.map(|m| m.0), "rss_peak_mb": memory.map(|m| m.1),
        "private_mb": memory.map(|m| m.2),
        "rss_cap_mb": report.worker.rss_cap_mb, "snapshot_held_mb": held_snapshot_mb(),
        "rss_gate_waits": gate.waits.load(std::sync::atomic::Ordering::Acquire),
    });
    let at_ns = now_us().saturating_mul(1_000);
    let held = match store::read_day(&path) {
        Ok(held) => held,
        Err(why) => {
            let why = day_file_unreadable(&path, &why);
            let _ = store::finish_run(
                &lock(&ctx.store),
                &run_id,
                now_us(),
                "FAILED",
                &json!({"event": "AI_SELECT_FAILED", "detail": why}),
            );
            return Err(why);
        }
    };
    let file = merged_file(held, &ctx, &verdicts, &missing, at_ns);
    store::write_day(&path, &file)?;
    let mut by_cause: BTreeMap<&str, usize> = BTreeMap::new();
    for (_, cause, _) in &missing {
        *by_cause.entry(cause.code()).or_default() += 1;
    }
    let count = |g: AiFinalGrade| verdicts.iter().filter(|v| v.grade == g).count();
    let summary = json!({
        "event": "AI_SELECT_DONE",
        "market": args.market.code(), "session": session.to_string(),
        "status": if file.status == AiRunStatus::Complete { "COMPLETE" } else { "PARTIAL" },
        "candidates": all.len(), "eligible": eligible.len(),
        "reviewed": reviewed, "reused": reused, "missing": missing.len(),
        "missing_by_cause": by_cause,
        "final": count(AiFinalGrade::Final), "watch": count(AiFinalGrade::Watch),
        "reject": count(AiFinalGrade::Reject),
        "market_read": read.is_some(), "pm": pm, "schedule": schedule,
        "cost_usd": cost, "seconds": (now_us() - started) as f64 / 1e6,
        "file": path.display().to_string(),
    });
    log(summary.clone());
    store::finish_run(
        &lock(&ctx.store),
        &run_id,
        now_us(),
        if file.status == AiRunStatus::Complete {
            "COMPLETE"
        } else {
            "PARTIAL"
        },
        &summary,
    )?;
    Ok(Some(file.status))
}

/// `--dry-run` / `--print-facts`: every facts built and measured, nothing called or written.
fn dry_run(
    args: &Args,
    cfg: &SelectConfig,
    report: &ReportConfig,
    eligible: &[Candidate],
    market_facts: &Facts,
    reads: &InstrumentReads,
    now: i64,
) -> Result<(), String> {
    let prices = report.prices.usd_per_mtok.get(&cfg.model).copied();
    let est = |kind: &str, text: &str| estimate_tokens_with(&cfg.prompts[kind], &[text]);
    let mut total_in = est("market_read", &market_facts.text);
    let assemble = crate::report::bundle::sources::AssembleBudget::run();
    log(
        json!({"event": "AI_DRY_MARKET", "evidence": market_facts.evidence.len(),
               "chars": market_facts.text.chars().count(), "tokens_est": total_in,
               "missing": market_facts.missing}),
    );
    for cand in eligible {
        if let Some(only) = &args.print_facts
            && only != &cand.symbol
        {
            continue;
        }
        let started = now_us();
        match facts::candidate(
            &args.repo_root,
            &args.runtime,
            reads,
            cand,
            None,
            now,
            &assemble,
        ) {
            Ok(f) => {
                let tokens = est("candidate_review", &f.text);
                total_in += tokens;
                if args.print_facts.is_some() {
                    println!("{}", f.text);
                    return Ok(());
                }
                log(
                    json!({"event": "AI_DRY_CANDIDATE", "symbol": cand.symbol, "setup": cand.setup,
                           "stock_grade": cand.stock_grade, "evidence": f.evidence.len(),
                           "menu": f.menu.len(), "chars": f.text.chars().count(),
                           "tokens_est": tokens, "missing": f.missing.len(),
                           "seconds": (now_us() - started) as f64 / 1e6}),
                );
            }
            Err(why) => {
                log(json!({"event": "AI_DRY_FAILED", "symbol": cand.symbol, "detail": why}))
            }
        }
    }
    let calls = eligible.len() as u64 + 2;
    let usd = prices.map(|p| {
        (total_in as f64 * p.input + (calls * EXPECTED_OUTPUT_TOKENS) as f64 * p.output) / 1e6
    });
    log(
        json!({"event": "AI_DRY_DONE", "candidates": eligible.len(), "input_tokens_est": total_in,
               "usd_est_first_run": usd, "daily_cap_usd": cfg.budget.daily_cap(&queue::day_kst(now))}),
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The grammar fallback (11-01): the schema rides in the last user turn as text, after what
    /// the turn said; the answer's JSON is read between its first `{` and its last `}`.
    #[test]
    fn a_refused_grammar_puts_the_schema_in_the_turn_and_reads_the_answers_json() {
        let refused = EngineError {
            code: "REPORT_API_REJECTED",
            detail: "HTTP 400 invalid_request_error — The compiled grammar is too large, which                      would cause performance issues."
                .to_owned(),
            http_status: Some(400),
            usage: None,
        };
        assert!(grammar_refused(&refused));
        let other = EngineError {
            detail: "HTTP 400 invalid_request_error — max_tokens".to_owned(),
            ..refused
        };
        assert!(!grammar_refused(&other));

        let schema = json!({"type": "object", "properties": {"a": {"type": "string"}}});
        let turns = [
            json!({"role": "user", "content": [{"type": "text", "text": "묶음"}]}),
            json!({"role": "assistant", "content": [{"type": "text", "text": "{}"}]}),
            json!({"role": "user", "content": "다시 쓴다"}),
        ];
        let sent = with_schema_text(&turns, &schema);
        assert_eq!(sent[0], turns[0]);
        assert_eq!(sent[1], turns[1]);
        let last = sent[2]["content"].as_array().expect("blocks");
        assert_eq!(last[0]["text"], "다시 쓴다");
        let text = last[1]["text"].as_str().expect("text");
        assert!(
            text.starts_with("[출력 형식]") && text.ends_with(&schema.to_string()),
            "{text}"
        );

        assert_eq!(json_body("```json\n{\"a\": 1}\n```"), "{\"a\": 1}");
        assert_eq!(
            json_body("답: {\"a\": {\"b\": 2}} 끝"),
            "{\"a\": {\"b\": 2}}"
        );
        assert_eq!(json_body("없음"), "없음");
    }

    #[test]
    fn the_arguments_parse() {
        let args = parse_args(
            [
                "--repo-root",
                "R",
                "--market",
                "KR",
                "--session",
                "2026-11-02",
                "--runtime-state",
                "S",
                "--limit",
                "3",
                "--dry-run",
            ]
            .map(String::from),
        )
        .expect("parse");
        assert_eq!(args.market, MarketId::Kr);
        assert_eq!(args.session, NaiveDate::from_ymd_opt(2026, 11, 2));
        assert_eq!(args.limit, Some(3));
        assert!(args.dry_run);
        assert_eq!(args.desk, "http://127.0.0.1:9120");
        assert!(parse_args(["--market", "KR"].map(String::from)).is_err());
        assert!(parse_args(["--repo-root", "R", "--market", "JP"].map(String::from)).is_err());
    }

    fn usage_row(request_id: &str, day: &str, cost: f64) -> UsageRow {
        UsageRow {
            call_id: format!("{request_id}#1"),
            request_id: request_id.to_owned(),
            day_kst: day.to_owned(),
            at_us: 1,
            model: "claude-opus-5-5".into(),
            purpose: "WRITE".into(),
            http_status: Some(200),
            outcome: "OK".into(),
            input_tokens: 1,
            output_tokens: 1,
            cache_creation_input_tokens: 0,
            cache_read_input_tokens: 0,
            cost_usd: cost,
            fallback_from: None,
            cost_note: None,
            price_revision: "p".into(),
        }
    }

    #[test]
    fn the_caps_are_the_days_selection_calls_and_the_months_every_call() {
        let dir =
            std::env::temp_dir().join(format!("aisel-budget-{}-{}", std::process::id(), now_us()));
        let conn = queue::open_path(&dir.join("q.sqlite"), true)
            .expect("open")
            .expect("conn");
        for row in [
            usage_row("aisel-KR-2026-11-02-a", "2026-11-01", 4.0),
            usage_row("aisel-US-2026-11-02-b", "2026-11-01", 3.5),
            // Not a selection call: the month's, not the day's.
            usage_row("rq-company-report", "2026-11-01", 9.0),
            // Another day.
            usage_row("aisel-KR-2026-10-31-c", "2026-10-31", 2.0),
        ] {
            queue::record_usage(&conn, &row).expect("usage");
        }
        let (today, calls) = queue::spent_selection_on_day(&conn, "2026-11-01").expect("day");
        assert!((today - 7.5).abs() < 1e-9);
        assert_eq!(calls, 2);
        let (month, _) = queue::spent_in_month(&conn, "2026-11").expect("month");
        assert!((month - 16.5).abs() < 1e-9);
        drop(conn);
        let _ = std::fs::remove_dir_all(&dir);

        let budget = config::Budget {
            daily_usd: 10.0,
            monthly_usd: 200.0,
            daily_overrides: std::collections::BTreeMap::from([("2026-11-02".to_owned(), 20.0)]),
        };
        // A named day's own cap: 11-02 takes $20, so the same spend passes there.
        assert!(
            budget_check(
                &budget,
                "2026-11-02",
                Spend {
                    today: 15.0,
                    month: 30.0,
                    reserved: 0.0,
                    expected: 1.0,
                    worst: 3.0,
                }
            )
            .is_ok()
        );
        let spend = Spend {
            today,
            month,
            reserved: 1.0,
            expected: 1.0,
            worst: 3.0,
        };
        assert!(budget_check(&budget, "2026-11-01", spend).is_ok());
        // 7.5 + 1 in flight + 1.6 > 10: the day's cap.
        let day = budget_check(
            &budget,
            "2026-11-01",
            Spend {
                expected: 1.6,
                ..spend
            },
        )
        .expect_err("day");
        assert!(day.starts_with("AI_BUDGET_DAY"), "{day}");
        // The month near its cap: the worst case decides, not the expected cost.
        let month = budget_check(
            &budget,
            "2026-11-01",
            Spend {
                month: 196.5,
                ..spend
            },
        )
        .expect_err("month");
        assert!(month.starts_with("AI_BUDGET_MONTH"), "{month}");
        // A ledger that does not read is a reached cap.
        assert!(
            budget_check(
                &budget,
                "2026-11-01",
                Spend {
                    today: f64::INFINITY,
                    ..spend
                }
            )
            .is_err()
        );
    }

    fn verdict(symbol: &str, scenario: &str, grade: AiFinalGrade) -> Verdict {
        Verdict {
            cand: Candidate {
                market: MarketId::Kr,
                session: NaiveDate::from_ymd_opt(2026, 11, 3).expect("day"),
                symbol: symbol.into(),
                setup: "PB_PULL".into(),
                strategies: vec!["S06@1.6.0".into()],
                card_grade: "A".into(),
                score_ppm: 700_000,
                s_ppm: None,
                p_ppm: None,
                w_ppm: None,
                indicators: json!([]),
                scenario: json!({"scenario_id": scenario, "revision": 1}),
                stock_grade: "A".into(),
                stock_grade_basis: Value::Null,
                gate_verdict: None,
                gate_codes: None,
            },
            review_id: format!("rv-{symbol}"),
            facts_hash: "h".into(),
            grade,
            rank: None,
            confidence: AiConfidence::High,
            review: json!({}),
        }
    }

    /// 11-02 audit: a 21:30 PM demotion to WATCH came back FINAL at 08:14 when the morning run
    /// reused the review and its PM pass gave no verdict. The stored demotion of the same session
    /// and `(symbol, setup, scenario id)` carries; a kept verdict, another scenario, another
    /// session or a later pass that kept it carries nothing; nothing is promoted.
    #[test]
    fn a_stored_pm_demotion_carries_when_the_pass_gives_none() {
        let dir = std::env::temp_dir().join(format!(
            "aisel-pm-carry-{}-{}",
            std::process::id(),
            now_us()
        ));
        let conn = store::open_path(&dir.join("s.sqlite")).expect("open");
        let pm = |symbol: &str, scenario: &str, session: &str, keep: bool| store::PmVerdict {
            market: "KR".into(),
            session: session.into(),
            symbol: symbol.into(),
            setup: "PB_PULL".into(),
            scenario_id: scenario.into(),
            keep,
            review_id: format!("rv-{symbol}"),
            pm_review_id: "aisel-pm-2130".into(),
            run_id: "run-2130".into(),
            decided_at_us: 1,
        };
        store::put_pm_verdicts(
            &conn,
            &[
                pm("A", "SCN:a", "2026-11-03", false),
                pm("B", "SCN:b", "2026-11-03", true),
                pm("C", "SCN:old", "2026-11-03", false),
                pm("D", "SCN:d", "2026-11-02", false),
                pm("E", "SCN:e", "2026-11-03", false),
            ],
        )
        .expect("put");
        let mut verdicts = vec![
            verdict("A", "SCN:a", AiFinalGrade::Final),
            verdict("B", "SCN:b", AiFinalGrade::Final),
            verdict("C", "SCN:new", AiFinalGrade::Final),
            verdict("D", "SCN:d", AiFinalGrade::Final),
            verdict("E", "SCN:e", AiFinalGrade::Reject),
            verdict("F", "SCN:f", AiFinalGrade::Final),
        ];
        let (carried, unread) = carry_pm_demotions(&conn, "KR", "2026-11-03", &mut verdicts);
        assert_eq!(carried, vec!["A PB_PULL (aisel-pm-2130)"]);
        assert!(unread.is_empty(), "{unread:?}");
        let grades: Vec<AiFinalGrade> = verdicts.iter().map(|v| v.grade).collect();
        assert_eq!(
            grades,
            [
                AiFinalGrade::Watch,
                AiFinalGrade::Final,
                AiFinalGrade::Final,
                AiFinalGrade::Final,
                AiFinalGrade::Reject,
                AiFinalGrade::Final,
            ]
        );
        // A later pass of the session that kept it: carried no more.
        store::put_pm_verdicts(&conn, &[pm("A", "SCN:a", "2026-11-03", true)]).expect("put");
        let mut again = vec![verdict("A", "SCN:a", AiFinalGrade::Final)];
        let (carried, _) = carry_pm_demotions(&conn, "KR", "2026-11-03", &mut again);
        assert!(carried.is_empty(), "{carried:?}");
        assert_eq!(again[0].grade, AiFinalGrade::Final);
        drop(conn);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A fake Messages API (the shape of `tests/report_worker.rs`'s): one event stream per queued
    /// answer text, in order; counts the requests it read.
    async fn fake_api(answers: Vec<String>) -> (String, Arc<std::sync::atomic::AtomicUsize>) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let addr = listener.local_addr().expect("addr");
        let seen = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let count = Arc::clone(&seen);
        tokio::spawn(async move {
            for text in answers {
                let Ok((mut socket, _)) = listener.accept().await else {
                    return;
                };
                let mut buf = Vec::new();
                let mut chunk = [0u8; 65536];
                loop {
                    let n = socket.read(&mut chunk).await.unwrap_or(0);
                    if n == 0 {
                        break;
                    }
                    buf.extend_from_slice(&chunk[..n]);
                    let head = String::from_utf8_lossy(&buf).into_owned();
                    if let Some(end) = head.find("\r\n\r\n") {
                        let length: usize = head[..end]
                            .lines()
                            .find_map(|l| {
                                l.to_ascii_lowercase()
                                    .strip_prefix("content-length:")
                                    .and_then(|v| v.trim().parse().ok())
                            })
                            .unwrap_or(0);
                        if buf.len() >= end + 4 + length {
                            break;
                        }
                    }
                }
                count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                let events: String = [
                    json!({"type": "message_start", "message": {"id": "msg", "type": "message",
                        "role": "assistant", "model": "claude-sonnet-5-5", "content": [],
                        "stop_reason": null, "usage": {"input_tokens": 1000, "output_tokens": 1,
                        "cache_creation_input_tokens": 0, "cache_read_input_tokens": 0}}}),
                    json!({"type": "content_block_start", "index": 0,
                           "content_block": {"type": "text", "text": ""}}),
                    json!({"type": "content_block_delta", "index": 0,
                           "delta": {"type": "text_delta", "text": text}}),
                    json!({"type": "content_block_stop", "index": 0}),
                    json!({"type": "message_delta",
                           "delta": {"stop_reason": "end_turn", "stop_sequence": null},
                           "usage": {"output_tokens": 500}}),
                    json!({"type": "message_stop"}),
                ]
                .iter()
                .map(|e| {
                    format!(
                        "event: {}\ndata: {e}\n\n",
                        e["type"].as_str().unwrap_or_default()
                    )
                })
                .collect();
                let head = "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\n";
                let _ = socket.write_all(head.as_bytes()).await;
                let _ = socket.write_all(events.as_bytes()).await;
                let _ = socket.shutdown().await;
            }
        });
        (format!("http://{addr}/v1/messages"), seen)
    }

    /// One batch's context over the repository's selection and report configurations, the store
    /// and the usage ledger under `dir` (the same files every batch of the test), the engine on
    /// `endpoint`.
    fn batch_ctx(dir: &Path, endpoint: &str, run_id: &str) -> Ctx {
        let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let cfg = SelectConfig::load(&repo).expect("selection config");
        let report = ReportConfig::load(&repo).expect("report config");
        let mut settings = report.engine.clone();
        settings.model = cfg.model.clone();
        let engine = Engine::new(
            &settings,
            endpoint,
            stock_stream::config::SecretString::new("test-key").expect("key"),
            "other",
            report.prices.clone(),
        )
        .expect("engine");
        let deadline_us = now_us() + 3_600_000_000;
        Ctx {
            deadline_us,
            cutoff_us: deadline_us - 90_000_000,
            timing: Mutex::new(RunTiming::default()),
            prices: report.prices.usd_per_mtok.get(&cfg.model).copied(),
            price_revision: report.prices.revision.clone(),
            cfg,
            engine: Some(engine),
            engine_missing: String::new(),
            usage: Mutex::new(queue::open_path(&dir.join("q.sqlite"), true).ok().flatten()),
            store: Mutex::new(store::open_path(&dir.join("s.sqlite")).expect("store")),
            reserved: Mutex::new(0.0),
            output_seen: Mutex::new((0, 0)),
            no_grammar: Mutex::new(BTreeSet::new()),
            caps: BTreeMap::new(),
            run_id: run_id.to_owned(),
            market: MarketId::Kr,
            session: NaiveDate::from_ymd_opt(2026, 11, 4).expect("day"),
            cache_warm: std::sync::atomic::AtomicBool::new(false),
            warm_lock: tokio::sync::Mutex::new(()),
        }
    }

    /// DESK-1101-RUN P1-7 acceptance (§4-7): the key = (market, symbol, setup id, scenario id). A
    /// second batch with the same key makes no call — the usage ledger's rows stay as the first
    /// batch left them and the API sees no request; the review is the first batch's. A new
    /// scenario id (an invalidated scenario's successor) or a new setup is asked again.
    #[tokio::test]
    async fn a_second_batch_of_the_same_key_makes_no_call() {
        use stock_analysis::report::contract::{EvidenceValue, Grade, Unit};
        let dir =
            std::env::temp_dir().join(format!("aisel-reuse-{}-{}", std::process::id(), now_us()));
        let line = json!({"text": "진입가는 17,520원이다.", "evidence": ["TRD-E"]});
        let review = json!({
            "final_grade": "FINAL", "rank": 1, "confidence": "HIGH", "horizon": "SWING",
            "one_line": "20일선 지지 재확인", "bot_view": [line], "thesis": [line],
            "catalysts": [], "strengths": [], "bear_case": [line], "invalidation": [],
            "watch": [], "event_risk": [], "agreement": "AGREE", "agreement_note": line,
            "scenario_adjust": {"entry": "KEEP", "invalidation": "L01", "stop": "KEEP",
                                "targets": ["KEEP"], "reason": line}
        })
        .to_string();
        let (endpoint, requests) = fake_api(vec![review.clone(), review.clone(), review]).await;
        let built = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let build: Arc<FactsBuild> = {
            let built = Arc::clone(&built);
            Arc::new(move |_: &Candidate, _: i64| {
                built.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                Ok(Facts {
                    schema: facts::CANDIDATE_BUNDLE,
                    head: "KR 000001 2026-11-04".into(),
                    evidence: vec![stock_analysis::report::contract::Evidence {
                        id: "TRD-E".into(),
                        input: "trade".into(),
                        label: "진입가".into(),
                        value: EvidenceValue::Number(17_520.0),
                        unit: Unit::Krw,
                        decimals: Some(0),
                        display: "17,520원".into(),
                        grade: Grade::A,
                        source: "scenario".into(),
                        source_url: None,
                        available_at: "2026-11-03T23:00:00Z".into(),
                        finding_category: None,
                    }],
                    menu: vec![facts::MenuItem {
                        id: "L01".into(),
                        kind: "SUPPORT_BAND",
                        label: "지지".into(),
                        price: 17_000.0,
                        band: None,
                    }],
                    missing: Vec::new(),
                    atr: None,
                    text: "TRD-E | 진입가 | 17,520원".into(),
                    hash: "facts-hash".into(),
                    closes: Vec::new(),
                })
            })
        };
        let cand = |setup: &str, scenario: &str| Candidate {
            setup: setup.into(),
            ..verdict("000001", scenario, AiFinalGrade::Final).cand
        };
        let usage_rows = || -> i64 {
            queue::open_path(&dir.join("q.sqlite"), false)
                .expect("ledger")
                .expect("ledger file")
                .query_row("SELECT COUNT(*) FROM usage", [], |r| r.get(0))
                .expect("count")
        };
        let (_read_tx, read) = watch::channel(Some(Arc::new(None)));
        let review_in = |run: &str, cand: Candidate| {
            let ctx = Arc::new(batch_ctx(&dir, &endpoint, run));
            let read = read.clone();
            let build = Arc::clone(&build);
            async move {
                review_one(
                    ctx,
                    build,
                    cand,
                    read,
                    Arc::new(BundleGate::new(1, 600)),
                    Arc::new(Semaphore::new(1)),
                    None,
                    now_us(),
                )
                .await
                .outcome
            }
        };

        // The first batch asks: one call, one ledger row, the review stored.
        let said = |outcome: &Outcome| match outcome {
            Outcome::Reused(row) => format!("REUSED {}", row.review_id),
            Outcome::Reviewed(row) => format!("REVIEWED {}", row.review_id),
            Outcome::Missing(cause, why) => format!("MISSING {} {why}", cause.code()),
        };
        let first = review_in("run-1", cand("PB_PULL", "SCN:a")).await;
        let Outcome::Reviewed(first) = first else {
            panic!("the first batch reviews: {}", said(&first));
        };
        assert_eq!(first.final_grade.as_deref(), Some("FINAL"));
        assert_eq!(usage_rows(), 1);
        assert_eq!(requests.load(std::sync::atomic::Ordering::SeqCst), 1);

        // The second batch, same key (a later revision of the same scenario included): no call.
        let second = review_in(
            "run-2",
            Candidate {
                scenario: json!({"scenario_id": "SCN:a", "revision": 2}),
                ..cand("PB_PULL", "SCN:a")
            },
        )
        .await;
        let Outcome::Reused(second) = second else {
            panic!("the second batch reuses: {}", said(&second));
        };
        assert_eq!(second.review_id, first.review_id);
        assert_eq!(second.run_id, "run-1");
        assert_eq!(usage_rows(), 1, "the same key makes no call");
        assert_eq!(requests.load(std::sync::atomic::Ordering::SeqCst), 1);
        assert_eq!(
            built.load(std::sync::atomic::Ordering::SeqCst),
            1,
            "nor builds facts"
        );

        // An invalidated scenario's successor (another scenario id) and a new setup ask again.
        for (run, again) in [
            ("run-3", cand("PB_PULL", "SCN:b")),
            ("run-4", cand("PB_BREAKOUT", "SCN:a")),
        ] {
            let outcome = review_in(run, again).await;
            assert!(
                matches!(outcome, Outcome::Reviewed(_)),
                "{run}: {}",
                said(&outcome)
            );
        }
        assert_eq!(usage_rows(), 3);
        assert_eq!(requests.load(std::sync::atomic::Ordering::SeqCst), 3);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// DESK-1101-RUN P1-6 (11-03): the US run at 08:06 ET calls nothing on a weekend day or an NYSE
    /// holiday; a trading day and the KR market go on.
    #[test]
    fn a_us_run_on_a_day_new_york_does_not_trade_calls_nothing() {
        let at = |y: i32, m: u32, d: u32| {
            chrono::NaiveDate::from_ymd_opt(y, m, d)
                .expect("day")
                .and_hms_opt(13, 6, 0)
                .expect("time")
                .and_utc()
                .timestamp_micros()
        };
        // Sat 7 Nov · Thanksgiving Thu 26 Nov 2026 (08:06 EST = 13:06 UTC).
        assert!(not_a_session_day(MarketId::Us, at(2026, 11, 7), None).is_some());
        let why = not_a_session_day(MarketId::Us, at(2026, 11, 26), None).expect("holiday");
        assert!(why.starts_with("2026-11-26"), "{why}");
        // Mon 9 Nov and Fri 27 Nov (the half day trades).
        assert!(not_a_session_day(MarketId::Us, at(2026, 11, 9), None).is_none());
        assert!(not_a_session_day(MarketId::Us, at(2026, 11, 27), None).is_none());
    }

    /// DESK-1101-RUN 11-04: the KR run (08:33 KST) on a weekday the deployment's KRX table closes
    /// (a lunar holiday no rule computes) calls nothing; an open day and a day the table does not
    /// know (or no table) go on.
    #[test]
    fn a_kr_run_on_a_day_the_krx_table_closes_calls_nothing() {
        struct Table;
        impl stock_data::calendar::TradingDayVerdict for Table {
            fn is_open_day(&self, date: NaiveDate) -> Option<bool> {
                match date.to_string().as_str() {
                    // 설날 2027-02-08 (Mon) closed, the next day open; others unknown.
                    "2027-02-08" => Some(false),
                    "2027-02-09" => Some(true),
                    _ => None,
                }
            }
        }
        // 08:33 KST = 23:33 UTC the day before.
        let at = |y: i32, m: u32, d: u32| {
            NaiveDate::from_ymd_opt(y, m, d)
                .expect("day")
                .and_hms_opt(23, 33, 0)
                .expect("time")
                .and_utc()
                .timestamp_micros()
        };
        let why = not_a_session_day(MarketId::Kr, at(2027, 2, 7), Some(&Table)).expect("closed");
        assert!(
            why.starts_with("2027-02-08") && why.contains("KRX"),
            "{why}"
        );
        assert!(not_a_session_day(MarketId::Kr, at(2027, 2, 8), Some(&Table)).is_none());
        assert!(not_a_session_day(MarketId::Kr, at(2027, 2, 9), Some(&Table)).is_none());
        assert!(not_a_session_day(MarketId::Kr, at(2027, 2, 7), None).is_none());
    }

    #[test]
    fn an_engine_error_names_its_missing_cause() {
        let e = |code: &'static str, detail: &str| EngineError {
            code,
            detail: detail.into(),
            http_status: None,
            usage: None,
        };
        assert_eq!(
            cause_of(&e("REPORT_OUTPUT_REFUSED", "")),
            AiMissingCause::AiRefused
        );
        assert_eq!(
            cause_of(&e("REPORT_SPEND_LIMIT", "")),
            AiMissingCause::AiBudgetExhausted
        );
        assert_eq!(
            cause_of(&e("REPORT_ENGINE_AUTH_FAILED", "")),
            AiMissingCause::AiNotConfigured
        );
        assert_eq!(
            cause_of(&e("REPORT_API_UNREACHABLE", "응답 시간 초과")),
            AiMissingCause::AiTimeout
        );
        assert_eq!(
            cause_of(&e("REPORT_OVERLOADED", "")),
            AiMissingCause::AiApiError
        );
        assert!(retryable(&e("REPORT_RATE_LIMITED", "")));
        assert!(!retryable(&e("REPORT_OUTPUT_INVALID", "")));
    }

    /// D8: a stored FINAL whose `demotion` wrote WATCH goes to the runner's file as WATCH; the
    /// store keeps the AI's own verdict. A row without one is its own verdict.
    #[test]
    fn a_demoted_review_is_a_watch_in_the_file() {
        let row = |grade: &str, answer: Value| store::ReviewRow {
            review_id: "r".into(),
            kind: "CANDIDATE_REVIEW".into(),
            run_id: "run".into(),
            market: "KR".into(),
            session: "2026-11-03".into(),
            symbol: "039200".into(),
            setup: "PB_REV".into(),
            scenario_id: "s".into(),
            scenario_rev: 1,
            facts_hash: "h".into(),
            model: "m".into(),
            prompt_revision: "p".into(),
            decided_at_us: 1,
            final_grade: Some(grade.into()),
            rank: Some(1),
            confidence: Some("HIGH".into()),
            answer,
            check: Value::Null,
            cited: Value::Null,
            cost_usd: 0.0,
        };
        let demoted = json!({"demotion": {"from": "FINAL", "to": "WATCH",
                                          "cause": "AI_ADJUST_INVALID", "failures": ["X_ROOM: …"]}});
        assert_eq!(verdict_grade(&row("FINAL", demoted)), AiFinalGrade::Watch);
        assert_eq!(
            verdict_grade(&row("FINAL", json!({"demotion": null}))),
            AiFinalGrade::Final
        );
        assert_eq!(
            verdict_grade(&row("REJECT", json!({}))),
            AiFinalGrade::Reject
        );
    }

    // ── OVERHAUL-1103 O-19: the schedule ─────────────────────────────────────

    fn named(symbol: &str) -> Candidate {
        verdict(symbol, &format!("SCN:{symbol}"), AiFinalGrade::Final).cand
    }

    /// O-19: the review order is the runner's — the names holding a resting seat, then those whose
    /// line is within the pass's reach, then the rest — each part in the order the rows were read
    /// (stock grade, then the score); `--limit` takes the first of it.
    #[test]
    fn the_review_order_is_the_runners_seats_then_reach_then_the_rest() {
        let cands: Vec<Candidate> = ["A", "B", "C", "D", "E", "F"].map(named).into();
        let seated: BTreeSet<String> = ["E", "C"].map(String::from).into();
        let near: BTreeSet<String> = ["F", "B", "C"].map(String::from).into();
        let ordered = review_order(cands.clone(), &seated, &near);
        let said: Vec<(&str, Tier)> = ordered
            .iter()
            .map(|(tier, c)| (c.symbol.as_str(), *tier))
            .collect();
        assert_eq!(
            said,
            [
                ("C", Tier::Seated),
                ("E", Tier::Seated),
                ("B", Tier::Near),
                ("F", Tier::Near),
                ("A", Tier::Rest),
                ("D", Tier::Rest),
            ]
        );
        // Nothing read from the runner: the rows' own order.
        let none = review_order(cands, &BTreeSet::new(), &BTreeSet::new());
        let symbols: Vec<&str> = none.iter().map(|(_, c)| c.symbol.as_str()).collect();
        assert_eq!(symbols, ["A", "B", "C", "D", "E", "F"]);
        let mut limited = ordered;
        limited.truncate(3);
        assert_eq!(limited.last().map(|(_, c)| c.symbol.as_str()), Some("B"));
    }

    /// O-19: the seats and the reach are the runner's own hot demand document — `pre_open_seats`
    /// of the market, and a candidate claim of the market within 1.5 ATR (`distance_atr_milli`);
    /// another market's, a held lot's and a farther claim are not near; a state folder without the
    /// file says so.
    #[test]
    fn the_runners_hot_demand_says_its_seats_and_reach() {
        use stock_stream::hot_demand::{
            DemandReason, HotDemandDocument, HotDemandEntry, PreOpenSeat,
        };
        let dir =
            std::env::temp_dir().join(format!("aisel-seats-{}-{}", std::process::id(), now_us()));
        std::fs::create_dir_all(&dir).expect("dir");
        let claim =
            |market: MarketId, id: &str, reason: DemandReason, milli: Option<u32>| HotDemandEntry {
                market,
                instrument_id: id.into(),
                reason,
                strategy_id: Some("S06@1.6.0".into()),
                requested_at_ns: 1,
                priority: None,
                distance_bp: None,
                band: None,
                setup_rank: None,
                distance_atr_milli: milli,
                proximity_cause: None,
                watch_source: None,
            };
        let now_ns = now_us().saturating_mul(1_000);
        HotDemandDocument::new(
            now_ns - 20_000_000_000,
            "test",
            vec![
                claim(
                    MarketId::Kr,
                    "000660",
                    DemandReason::EntryNearCandidate,
                    Some(1_400),
                ),
                claim(
                    MarketId::Kr,
                    "035420",
                    DemandReason::EntryNearCandidate,
                    Some(1_600),
                ),
                claim(
                    MarketId::Kr,
                    "051910",
                    DemandReason::SetupWatch,
                    Some(1_500),
                ),
                claim(
                    MarketId::Kr,
                    "005380",
                    DemandReason::OpenPosition,
                    Some(100),
                ),
                claim(
                    MarketId::Us,
                    "AAPL",
                    DemandReason::EntryNearCandidate,
                    Some(200),
                ),
                claim(
                    MarketId::Kr,
                    "068270",
                    DemandReason::EntryNearCandidate,
                    None,
                ),
            ],
            Vec::new(),
        )
        .with_pre_open_seats(vec![
            PreOpenSeat {
                market: MarketId::Kr,
                instrument_id: "005930".into(),
            },
            PreOpenSeat {
                market: MarketId::Us,
                instrument_id: "MSFT".into(),
            },
        ])
        .write(&dir)
        .expect("write");
        let mut runtime = RuntimeConfig::default();
        runtime.state_dirs.push(dir.clone());
        runtime.state_dirs.push(dir.join("none"));
        let read = standing(&runtime, MarketId::Kr, now_ns);
        assert_eq!(read.seated, BTreeSet::from(["005930".to_owned()]));
        assert_eq!(
            read.near,
            BTreeSet::from(["000660".to_owned(), "051910".to_owned()])
        );
        assert_eq!(read.note[0]["seated"], 1);
        assert_eq!(read.note[0]["age_s"], 20);
        assert_eq!(read.note[1]["unread"], "NO_FILE");
        let us = standing(&runtime, MarketId::Us, now_ns);
        assert_eq!(us.seated, BTreeSet::from(["MSFT".to_owned()]));
        assert_eq!(us.near, BTreeSet::from(["AAPL".to_owned()]));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// O-19: facts start building only when their build and first call (this run's means) end by
    /// the cutoff — the deadline less the PM pass's reserve; a first call starts only before the
    /// cutoff and when it ends by the deadline (one already out may land after the cutoff). Before
    /// any is timed, a build is taken as nothing and a call as [`EXPECTED_CALL_MS`].
    #[test]
    fn a_build_or_a_call_that_cannot_end_in_time_does_not_start() {
        let deadline = 1_793_712_000_000_000; // 2026-11-03 08:20 EST = 13:20 UTC
        let cutoff = deadline - 90_000_000;
        let s = 1_000_000;
        assert!(
            bundle_admits(
                MarketId::Us,
                cutoff - 60 * s,
                (10_000, 45_000),
                cutoff,
                deadline
            )
            .is_ok()
        );
        let refused = bundle_admits(
            MarketId::Us,
            cutoff - 60 * s,
            (20_000, 45_000),
            cutoff,
            deadline,
        )
        .expect_err("65 s do not fit in 60");
        assert!(refused.starts_with("AI_DEADLINE_PASSED"), "{refused}");
        assert!(refused.contains("08:18:30 EST"), "{refused}");
        assert!(bundle_admits(MarketId::Us, cutoff + s, (0, 0), cutoff, deadline).is_err());
        // The first call: before the cutoff and ending by the deadline.
        assert!(call_admits(MarketId::Us, cutoff - s, 45_000, cutoff, deadline).is_ok());
        assert!(call_admits(MarketId::Us, cutoff + s, 1_000, cutoff, deadline).is_err());
        assert!(call_admits(MarketId::Us, cutoff - s, 100_000, cutoff, deadline).is_err());
        let mut took = RunTiming::default();
        assert_eq!(took.estimates(), (0, EXPECTED_CALL_MS));
        took.bundles.add(4_000);
        took.bundles.add(6_000);
        took.calls.add(30_000);
        assert_eq!(took.estimates(), (5_000, 30_000));
        assert_eq!(took.bundles.to_json()["max_ms"], 6_000);
    }

    /// O-19: a build starts with fewer than the floor (three) building whatever the resident set,
    /// or under the ceiling, or when the resident set is not known; at or over it with three or more
    /// building it waits.
    #[test]
    fn the_memory_gate_holds_a_build_only_over_the_ceiling_past_the_floor() {
        assert!(BundleGate::opens(0, Some(5_000.0), 600.0));
        assert!(BundleGate::opens(2, Some(5_000.0), 600.0));
        assert!(BundleGate::opens(3, Some(590.0), 600.0));
        assert!(BundleGate::opens(5, None, 600.0));
        assert!(!BundleGate::opens(3, Some(600.0), 600.0));
        assert!(!BundleGate::opens(5, Some(1_200.0), 1_170.0));
    }

    fn reviewed_row(ctx: &Ctx, symbol: &str, confidence: &str, rank: i64) -> store::ReviewRow {
        store::ReviewRow {
            review_id: format!("rv-{symbol}"),
            kind: "CANDIDATE_REVIEW".into(),
            run_id: ctx.run_id.clone(),
            market: "KR".into(),
            session: "2026-11-04".into(),
            symbol: symbol.into(),
            setup: "PB_PULL".into(),
            scenario_id: format!("SCN:{symbol}"),
            scenario_rev: 1,
            facts_hash: "h".into(),
            model: "m".into(),
            prompt_revision: "p".into(),
            decided_at_us: now_us(),
            final_grade: Some("FINAL".into()),
            rank: Some(rank),
            confidence: Some(confidence.into()),
            answer: json!({"review": {"rank": rank}}),
            check: Value::Null,
            cited: Value::Null,
            cost_usd: 0.1,
        }
    }

    /// O-19: the PM pass starts at the cutoff with the verdicts in by then; a call out at the
    /// cutoff lands until the deadline, its final ranked after the pass's (a demotion an earlier
    /// pass of the session stored carries onto it); a name not in by the deadline is missing
    /// (`AI_TIMEOUT`).
    #[tokio::test]
    async fn the_pm_pass_starts_at_the_cutoff_and_a_late_final_ranks_after() {
        let dir =
            std::env::temp_dir().join(format!("aisel-cutoff-{}-{}", std::process::id(), now_us()));
        let mut ctx = batch_ctx(&dir, "http://127.0.0.1:9/v1/messages", "run-cut");
        ctx.engine = None;
        ctx.cutoff_us = now_us() + 500_000;
        ctx.deadline_us = now_us() + 2_500_000;
        // An earlier pass of the session demoted E.
        store::put_pm_verdicts(
            &lock(&ctx.store),
            &[store::PmVerdict {
                market: "KR".into(),
                session: ctx.session.to_string(),
                symbol: "E".into(),
                setup: "PB_PULL".into(),
                scenario_id: "SCN:E".into(),
                keep: false,
                review_id: "rv-E".into(),
                pm_review_id: "aisel-pm-early".into(),
                run_id: "run-early".into(),
                decided_at_us: 1,
            }],
        )
        .expect("pm");
        let ctx = Arc::new(ctx);
        let eligible: Vec<Candidate> = ["A", "B", "C", "D", "E"]
            .map(|s| Candidate {
                session: NaiveDate::from_ymd_opt(2026, 11, 4).expect("day"),
                ..named(s)
            })
            .into();
        let tiers = BTreeMap::new();
        let (tx, mut rx) = mpsc::unbounded_channel();
        let done = |symbol: &str, confidence: &str, rank: i64| Done {
            outcome: Outcome::Reviewed(Box::new(reviewed_row(&ctx, symbol, confidence, rank))),
            timing: Timing::default(),
            stage: "REVIEWED",
        };
        assert!(
            tx.send((eligible[0].clone(), done("A", "MEDIUM", 1)))
                .is_ok()
        );
        assert!(tx.send((eligible[1].clone(), done("B", "HIGH", 2))).is_ok());
        let late = tx.clone();
        let (c, e) = (done("C", "HIGH", 1), done("E", "HIGH", 1));
        let (cand_c, cand_e) = (eligible[2].clone(), eligible[4].clone());
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(1_000)).await;
            let _ = late.send((cand_c, c));
            let _ = late.send((cand_e, e));
            // D never lands; the sender lives past the deadline.
            tokio::time::sleep(Duration::from_secs(4)).await;
            drop(late);
        });
        let (tally, pm, cut, n_late) = settle_reviews(&ctx, &tiers, &eligible, &mut rx).await;
        assert!(cut, "the cutoff came first");
        assert_eq!(n_late, 2);
        assert_eq!(
            pm["finals"], 2,
            "the pass saw the two in by the cutoff: {pm}"
        );
        assert!(now_us() >= ctx.deadline_us, "waited for D to the deadline");
        let ranks: BTreeMap<&str, (AiFinalGrade, Option<u32>)> = tally
            .verdicts
            .iter()
            .map(|v| (v.cand.symbol.as_str(), (v.grade, v.rank)))
            .collect();
        // B (HIGH) before A (MEDIUM) by the pass; C after them; E's stored demotion carries.
        assert_eq!(ranks["B"], (AiFinalGrade::Final, Some(1)));
        assert_eq!(ranks["A"], (AiFinalGrade::Final, Some(2)));
        assert_eq!(ranks["C"], (AiFinalGrade::Final, Some(3)));
        assert_eq!(ranks["E"], (AiFinalGrade::Watch, None));
        assert_eq!(tally.missing.len(), 1);
        let (cand, cause, why) = &tally.missing[0];
        assert_eq!(cand.symbol, "D");
        assert_eq!(*cause, AiMissingCause::AiTimeout);
        assert!(why.starts_with("AI_DEADLINE_PASSED"), "{why}");
        assert_eq!(tally.reviewed, 4);
        drop(tx);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// O-19: the facts are built in the review order with one slot (the dispatcher takes the slots
    /// in turn), each without the market read and with it laid on once the read's call ends —
    /// the call reads the read's items; past the cutoff nothing is built and each name is
    /// `AI_TIMEOUT` before its facts.
    #[tokio::test]
    async fn the_facts_are_built_in_the_review_order_and_none_past_the_cutoff() {
        use stock_analysis::report::contract::{EvidenceValue, Grade, Unit};
        let dir =
            std::env::temp_dir().join(format!("aisel-order-{}-{}", std::process::id(), now_us()));
        let line = json!({"text": "진입가는 17,520원이다.", "evidence": ["TRD-E"]});
        let review = json!({
            "final_grade": "FINAL", "rank": 1, "confidence": "HIGH", "horizon": "SWING",
            "one_line": "20일선 지지 재확인", "bot_view": [line], "thesis": [line],
            "catalysts": [], "strengths": [], "bear_case": [line], "invalidation": [],
            "watch": [], "event_risk": [], "agreement": "AGREE", "agreement_note": line,
            "scenario_adjust": {"entry": "KEEP", "invalidation": "L01", "stop": "KEEP",
                                "targets": ["KEEP"], "reason": line}
        })
        .to_string();
        let (endpoint, requests) = fake_api(vec![review.clone(), review.clone(), review]).await;
        let order = Arc::new(Mutex::new(Vec::<String>::new()));
        let build: Arc<FactsBuild> = {
            let order = Arc::clone(&order);
            Arc::new(move |cand: &Candidate, _: i64| {
                lock(&order).push(cand.symbol.clone());
                Ok(Facts {
                    schema: facts::CANDIDATE_BUNDLE,
                    head: format!("KR {} 2026-11-04", cand.symbol),
                    evidence: vec![stock_analysis::report::contract::Evidence {
                        id: "TRD-E".into(),
                        input: "trade".into(),
                        label: "진입가".into(),
                        value: EvidenceValue::Number(17_520.0),
                        unit: Unit::Krw,
                        decimals: Some(0),
                        display: "17,520원".into(),
                        grade: Grade::A,
                        source: "scenario".into(),
                        source_url: None,
                        available_at: "2026-11-03T23:00:00Z".into(),
                        finding_category: None,
                    }],
                    menu: vec![facts::MenuItem {
                        id: "L01".into(),
                        kind: "SUPPORT_BAND",
                        label: "지지".into(),
                        price: 17_000.0,
                        band: None,
                    }],
                    missing: Vec::new(),
                    atr: None,
                    text: "TRD-E | 진입가 | 17,520원".into(),
                    hash: format!("facts-{}", cand.symbol),
                    closes: Vec::new(),
                })
            })
        };
        let cands: Vec<Candidate> = ["C", "A", "B"].map(named).into();
        let run = |ctx: Ctx| {
            let ctx = Arc::new(ctx);
            let (read_tx, read_rx) = watch::channel(None);
            let (tx, rx) = mpsc::unbounded_channel();
            let gate = Arc::new(BundleGate::new(1, 600));
            tokio::spawn(dispatch(
                Arc::clone(&ctx),
                Arc::clone(&build),
                cands.clone(),
                read_rx,
                gate,
                Arc::new(Semaphore::new(1)),
                tx,
                now_us(),
            ));
            (ctx, read_tx, rx)
        };
        let (ctx, read_tx, mut rx) = run(batch_ctx(&dir, &endpoint, "run-order"));
        // The facts go on while the market read is out; the calls wait for it.
        for _ in 0..100 {
            if lock(&order).len() == 3 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert_eq!(*lock(&order), ["C", "A", "B"]);
        assert_eq!(requests.load(std::sync::atomic::Ordering::SeqCst), 0);
        read_tx.send_replace(Some(Arc::new(Some(json!({"regime": "RISK_ON"})))));
        let mut ends = Vec::new();
        for _ in 0..3 {
            let (cand, end) = rx.recv().await.expect("an end");
            let why = match &end.outcome {
                Outcome::Missing(cause, why) => format!("{} {why}", cause.code()),
                _ => String::new(),
            };
            assert_eq!(end.stage, "REVIEWED", "{} {why}", cand.symbol);
            ends.push(cand.symbol);
        }
        ends.sort();
        assert_eq!(ends, ["A", "B", "C"]);
        assert_eq!(requests.load(std::sync::atomic::Ordering::SeqCst), 3);
        let text: String = lock(&ctx.store)
            .query_row(
                "SELECT text FROM bundles WHERE kind = 'CANDIDATE_REVIEW' LIMIT 1",
                [],
                |row| row.get(0),
            )
            .expect("the bundle as sent");
        assert!(text.contains("MR-REGIME"), "{text}");
        drop(read_tx);

        // Past the cutoff: nothing built, each name AI_TIMEOUT before its facts.
        lock(&order).clear();
        let mut late = batch_ctx(&dir, &endpoint, "run-late");
        late.cutoff_us = now_us() - 1;
        let fresh: Vec<Candidate> = ["X", "Y"].map(named).into();
        let ctx = Arc::new(late);
        let (_read_tx, read_rx) = watch::channel(Some(Arc::new(None)));
        let (tx, mut rx) = mpsc::unbounded_channel();
        tokio::spawn(dispatch(
            Arc::clone(&ctx),
            Arc::clone(&build),
            fresh,
            read_rx,
            Arc::new(BundleGate::new(1, 600)),
            Arc::new(Semaphore::new(1)),
            tx,
            now_us(),
        ));
        for symbol in ["X", "Y"] {
            let (cand, end) = rx.recv().await.expect("an end");
            assert_eq!(cand.symbol, symbol);
            assert_eq!(end.stage, "BEFORE_BUNDLE");
            assert!(
                matches!(&end.outcome, Outcome::Missing(AiMissingCause::AiTimeout, why) if why.starts_with("AI_DEADLINE_PASSED")),
            );
        }
        assert!(lock(&order).is_empty(), "nothing built past the cutoff");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
