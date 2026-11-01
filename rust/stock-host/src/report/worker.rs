//! The report worker (`stock-surface report-worker`, `plan/impl/COMPANY-REPORT.md` §0, §5): a
//! resident process apart from the keyless desk. It holds no lane or cache between requests: a
//! request's bundle is read from the lake and the read-model functions, used, and dropped.
//!
//! One company report: `BUNDLING` (the bundle as of now) → the same bundle already written by the
//! same model and prompt → `DONE` (reused, no call) → the key (`REPORT_ENGINE_NOT_CONFIGURED`) →
//! the request's and the KST month's budget against the call's worst case
//! (`REPORT_BUDGET_EXHAUSTED`, no call) → `WRITING` →
//! `CHECKING` → failed sentences or missing cover items → (budget again) `REWRITING` once → the
//! report sealed and stored → `DONE`. A failed rewrite call keeps the first draft, its failures
//! marked. Every call is a `usage` row, whatever its outcome. An insight request
//! (`queue::Kind::Insight`) runs [`super::insight::process`] under the same key, request cap,
//! month cap and ledger, with the selection's model (`config/ai_selection.v1.json`) priced at its
//! own row of the price table; it reads the desk's market models over `--desk` (GET only).
//!
//! The worker beats (its `worker` row's `checked_at_us`) between requests and every
//! [`HEARTBEAT_S`] while one runs — an effort-`xhigh` call streams for minutes, and the desk calls
//! a worker silent after `WORKER_SILENT_AFTER_S`.
//!
//! After each request the worker reads its resident set; above `rss_cap_mb` it ends (exit 0, the
//! cause logged) so its scheduler starts a fresh one.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use std::process::ExitCode;
use std::time::Duration;

use stock_analysis::report::checker::{check_sentence, summarize};
use stock_analysis::report::contract::{
    Bundle, CHECKER_REVISION, Check, CheckCode, Draft, DraftSentence, Horizon, InputState, Kind,
    REPORT_SCHEMA, Report, Role, SECTIONS, Section, Sentence, Usage,
};
use stock_analysis::report::store;

use super::bundle;
use super::config::{ModelPrices, ReportConfig, worst_case_usd};
use super::engine::{
    Engine, EngineError, estimate_input_tokens, first_turn, load_key, rewrite_turns,
};
use super::prompt::{Failure, report_revision, rewrite_instruction};
use super::queue::{self, Outcome, Request, State, UsageRow, WorkerRow};
use crate::surface_http::runtime::RuntimeConfig;

/// The worker's arguments.
#[derive(Clone, Debug)]
pub struct WorkerArgs {
    /// The repository root (`data/`, `config/`, `env/`).
    pub repo_root: PathBuf,
    /// One pass, then exit.
    pub once: bool,
    /// The deployment the bundle's chart facts read (`--runtime-state`, `--shadow-config`, as the
    /// desk's `serve` is given them); empty = the `chart` input is `DESK_PATTERN_NOT_CONFIGURED`.
    pub runtime: RuntimeConfig,
    /// The desk's base URL (its market models, read by the insight — GET only).
    pub desk: String,
}

const USAGE: &str = "stock-surface report-worker --repo-root <repo> [--once] \
                     [--runtime-state <dir>]... [--shadow-config <file>]... \
                     [--desk http://127.0.0.1:9120]";

/// The desk the worker reads the market models from when `--desk` is not given.
pub const DEFAULT_DESK: &str = "http://127.0.0.1:9120";

/// Seconds between beats while a request runs.
pub const HEARTBEAT_S: u64 = 30;

/// Runs `work`, calling `beat` every `period` until it finishes (the first call one period in).
pub async fn with_heartbeat<T>(
    work: impl Future<Output = T>,
    period: Duration,
    beat: impl Fn(),
) -> T {
    let mut work = std::pin::pin!(work);
    let mut ticker = tokio::time::interval_at(tokio::time::Instant::now() + period, period);
    loop {
        tokio::select! {
            out = &mut work => return out,
            _ = ticker.tick() => beat(),
        }
    }
}

/// Parses the arguments after `report-worker`.
pub fn parse_args(args: impl IntoIterator<Item = String>) -> Result<WorkerArgs, String> {
    let mut repo_root = None;
    let mut once = false;
    let mut runtime = RuntimeConfig::default();
    let mut desk = DEFAULT_DESK.to_owned();
    let mut args = args.into_iter();
    while let Some(flag) = args.next() {
        match flag.as_str() {
            "--repo-root" => {
                repo_root = Some(PathBuf::from(
                    args.next().ok_or(format!("--repo-root 값 없음; {USAGE}"))?,
                ));
            }
            "--once" => once = true,
            "--runtime-state" => runtime.state_dirs.push(PathBuf::from(
                args.next()
                    .ok_or(format!("--runtime-state 값 없음; {USAGE}"))?,
            )),
            "--shadow-config" => runtime.shadow_configs.push(PathBuf::from(
                args.next()
                    .ok_or(format!("--shadow-config 값 없음; {USAGE}"))?,
            )),
            "--desk" => {
                desk = args
                    .next()
                    .ok_or(format!("--desk 값 없음; {USAGE}"))?
                    .trim_end_matches('/')
                    .to_owned();
            }
            other => return Err(format!("알 수 없는 인자 {other}; {USAGE}")),
        }
    }
    Ok(WorkerArgs {
        repo_root: repo_root.ok_or(format!("--repo-root 필요; {USAGE}"))?,
        once,
        runtime,
        desk,
    })
}

/// The wall clock, UTC microseconds (the workspace's chrono has no clock).
pub fn now_us() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .and_then(|d| i64::try_from(d.as_micros()).ok())
        .unwrap_or(0)
}

/// `at_us` as RFC 3339 UTC with microseconds.
pub fn rfc3339(at_us: i64) -> String {
    chrono::DateTime::<chrono::Utc>::from_timestamp_micros(at_us)
        .map(|t| t.to_rfc3339_opts(chrono::SecondsFormat::Micros, true))
        .unwrap_or_default()
}

fn log(line: serde_json::Value) {
    println!("{line}");
}

fn rss_mb() -> Option<f64> {
    use crate::observability::{Measured, OsProbe, ProcessProbe};
    match OsProbe.memory() {
        Measured::Value(memory) => Some(memory.rss_bytes as f64 / 1_048_576.0),
        Measured::Unavailable(_) => None,
    }
}

/// `stock-surface report-worker …`.
pub fn main(args: impl IntoIterator<Item = String>) -> ExitCode {
    let args = match parse_args(args) {
        Ok(args) => args,
        Err(why) => {
            eprintln!("{why}");
            return ExitCode::from(2);
        }
    };
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(e) => {
            eprintln!("tokio runtime: {e}");
            return ExitCode::from(1);
        }
    };
    runtime.block_on(run(args))
}

async fn run(args: WorkerArgs) -> ExitCode {
    let root = args.repo_root.clone();
    let config = match ReportConfig::load(&root) {
        Ok(config) => config,
        Err(why) => {
            log(serde_json::json!({"report_worker": "config_refused", "cause": why}));
            return ExitCode::from(2);
        }
    };
    log(
        serde_json::json!({"report_worker": "start", "pid": std::process::id(),
        "model": config.engine.model, "request_cap_usd": config.budget.request_cap_usd,
        "monthly_cap_usd": config.budget.monthly_cap_usd,
        "rss_cap_mb": config.worker.rss_cap_mb, "rss_mb": rss_mb()}),
    );
    let mut engine_status = ("UNKNOWN_YET".to_owned(), None::<String>);
    loop {
        let conn = match queue::open(&root, true) {
            Ok(Some(conn)) => conn,
            Ok(None) => unreachable!("open with create"),
            Err(why) => {
                log(serde_json::json!({"report_worker": "queue_refused", "cause": why}));
                return ExitCode::from(2);
            }
        };
        let now = now_us();
        let _ = queue::expire(&conn, now);
        beat(&conn, &config, &engine_status, None);
        let next = queue::next(&conn).unwrap_or(None);
        match next {
            Some(request) => {
                beat(&conn, &config, &engine_status, Some(&request.request_id));
                let current = engine_status.clone();
                let outcome = with_heartbeat(
                    process(
                        &root,
                        &conn,
                        &config,
                        &args.runtime,
                        &args.desk,
                        &request,
                        &mut engine_status,
                    ),
                    Duration::from_secs(HEARTBEAT_S),
                    || beat(&conn, &config, &current, Some(&request.request_id)),
                )
                .await;
                let _ = queue::finish(&conn, &request.request_id, &outcome, now_us());
                log(
                    serde_json::json!({"report_worker": "request", "id": request.request_id,
                    "outcome": format!("{outcome:?}"), "rss_mb": rss_mb()}),
                );
                beat(&conn, &config, &engine_status, None);
                if rss_mb().is_some_and(|mb| mb > config.worker.rss_cap_mb as f64) {
                    log(
                        serde_json::json!({"report_worker": "exit", "cause": "RSS_CAP",
                        "rss_mb": rss_mb(), "rss_cap_mb": config.worker.rss_cap_mb}),
                    );
                    return ExitCode::SUCCESS;
                }
            }
            None if args.once => return ExitCode::SUCCESS,
            None => {}
        }
        drop(conn);
        tokio::time::sleep(Duration::from_millis(config.worker.poll_ms)).await;
    }
}

fn beat(
    conn: &rusqlite::Connection,
    config: &ReportConfig,
    engine: &(String, Option<String>),
    current: Option<&str>,
) {
    let _ = queue::heartbeat(
        conn,
        &WorkerRow {
            checked_at_us: now_us(),
            pid: i64::from(std::process::id()),
            engine_status: engine.0.clone(),
            engine_cause: engine.1.clone(),
            model: Some(config.engine.model.clone()),
            current_request_id: current.map(str::to_owned),
            rss_mb: rss_mb(),
            request_cap_usd: Some(config.budget.request_cap_usd),
            monthly_cap_usd: Some(config.budget.monthly_cap_usd),
            price_revision: Some(config.prices.revision.clone()),
        },
    );
}

pub(super) fn failed(code: &str, detail: impl Into<String>) -> Outcome {
    Outcome::Failed {
        code: code.to_owned(),
        detail: detail.into(),
    }
}

/// The engine of `config` with the key below `root`, or the request's failure; `engine_status`
/// follows what was found.
fn make_engine(
    root: &Path,
    config: &ReportConfig,
    engine_status: &mut (String, Option<String>),
) -> Result<Engine, Outcome> {
    let (key, shape) = match load_key(root, &config.engine) {
        Ok(found) => found,
        Err(e) => {
            *engine_status = (
                "NOT_CONFIGURED".to_owned(),
                Some(format!("{}: {}", e.code, e.detail)),
            );
            return Err(failed(e.code, e.detail));
        }
    };
    if let Err(why) = config.model_prices() {
        return Err(failed("REPORT_ENGINE_NOT_CONFIGURED", why));
    }
    let engine = Engine::new(
        &config.engine,
        &config.engine.endpoint,
        key,
        shape,
        config.prices.clone(),
    )
    .map_err(|e| failed(e.code, e.detail))?;
    if engine_status.0 != "AUTH_FAILED" {
        *engine_status = ("CONFIGURED".to_owned(), None);
    }
    Ok(engine)
}

/// The insight's engine: the report engine's endpoint, key and limits with the selection's model.
fn make_insight_engine(
    root: &Path,
    config: &ReportConfig,
    select: &super::select::config::SelectConfig,
    engine_status: &mut (String, Option<String>),
) -> Result<Engine, Outcome> {
    let mut settings = config.engine.clone();
    settings.model = select.model.clone();
    let (key, shape) = match load_key(root, &settings) {
        Ok(found) => found,
        Err(e) => {
            *engine_status = (
                "NOT_CONFIGURED".to_owned(),
                Some(format!("{}: {}", e.code, e.detail)),
            );
            return Err(failed(e.code, e.detail));
        }
    };
    let engine = Engine::new(
        &settings,
        &settings.endpoint,
        key,
        shape,
        config.prices.clone(),
    )
    .map_err(|e| failed(e.code, e.detail))?;
    if engine_status.0 != "AUTH_FAILED" {
        *engine_status = ("CONFIGURED".to_owned(), None);
    }
    Ok(engine)
}

async fn process(
    root: &Path,
    conn: &rusqlite::Connection,
    config: &ReportConfig,
    runtime: &RuntimeConfig,
    desk: &str,
    request: &Request,
    engine_status: &mut (String, Option<String>),
) -> Outcome {
    if request.kind == queue::Kind::Insight {
        let outcome = {
            let status = &mut *engine_status;
            super::insight::process(root, conn, config, runtime, desk, request, |select| {
                make_insight_engine(root, config, select, status)
            })
            .await
        };
        if let Outcome::Failed { code, detail } = &outcome
            && code == "REPORT_ENGINE_AUTH_FAILED"
        {
            *engine_status = ("AUTH_FAILED".to_owned(), Some(format!("{code}: {detail}")));
        }
        return outcome;
    }
    let lake = root.join("data").join(stock_analysis::ANALYSIS_LAKE);
    let advance = |state: State| queue::advance(conn, &request.request_id, state, now_us());
    if !advance(State::Bundling).unwrap_or(false) {
        return failed("REPORT_EXPIRED", "요청이 만료됨");
    }
    let bundle = match bundle::build(
        root,
        &request.market,
        &request.symbol,
        now_us(),
        Some(runtime),
    ) {
        Ok(bundle) => bundle,
        Err(cause) => return failed("REPORT_BUNDLE_FAILED", cause),
    };
    if let Ok(Some(row)) = store::of_bundle(
        &lake,
        &request.market,
        &request.symbol,
        &bundle.bundle_id,
        &config.engine.model,
        &report_revision(&config.engine.effort),
    ) {
        return Outcome::Done {
            report_id: row.report_id,
            reused: true,
        };
    }
    let engine = match make_engine(root, config, engine_status) {
        Ok(engine) => engine,
        Err(outcome) => return outcome,
    };
    let result = write_report(config, conn, &engine, &bundle, request, &advance).await;
    match &result {
        Err(e) if e.code == "REPORT_ENGINE_AUTH_FAILED" => {
            *engine_status = (
                "AUTH_FAILED".to_owned(),
                Some(format!("{}: {}", e.code, e.detail)),
            );
        }
        Ok(_) => *engine_status = ("CONFIGURED".to_owned(), None),
        Err(_) => {}
    }
    match result {
        Ok(report) => match store::put(&lake, &report, now_us().saturating_mul(1_000)) {
            Ok(_) => Outcome::Done {
                report_id: report.report_id,
                reused: false,
            },
            Err(e) => failed("REPORT_STORE_FAILED", e.to_string()),
        },
        Err(e) => failed(e.code, e.detail),
    }
}

/// Whether `request_id` may make a call of `estimate` input tokens and `max_tokens` output: its
/// worst case within what the request has left of `request_cap_usd` and what the KST month has
/// left of `monthly_cap_usd` (정민님 2026-10-25), or the exhausted cause with what is left. A
/// ledger that does not read counts as spent.
pub(super) fn budget_allows(
    conn: &rusqlite::Connection,
    config: &ReportConfig,
    request_id: &str,
    estimate: u64,
    max_tokens: u32,
) -> Result<(), EngineError> {
    let prices = config.model_prices().map_err(|why| EngineError {
        code: "REPORT_ENGINE_NOT_CONFIGURED",
        detail: why,
        http_status: None,
        usage: None,
    })?;
    budget_allows_at(conn, config, prices, request_id, estimate, max_tokens)
}

/// [`budget_allows`] at `prices` (a call of another model than the report's — the insight's).
pub(super) fn budget_allows_at(
    conn: &rusqlite::Connection,
    config: &ReportConfig,
    prices: ModelPrices,
    request_id: &str,
    estimate: u64,
    max_tokens: u32,
) -> Result<(), EngineError> {
    let month = queue::month_kst(now_us());
    let (spent, calls) = queue::spent_in_month(conn, &month).unwrap_or((f64::INFINITY, 0));
    let mine = queue::spent_by_request(conn, request_id).unwrap_or(f64::INFINITY);
    let worst = worst_case_usd(&prices, estimate, max_tokens);
    let budget = &config.budget;
    let exhausted = |detail: String| EngineError {
        code: "REPORT_BUDGET_EXHAUSTED",
        detail,
        http_status: None,
        usage: None,
    };
    if spent + worst > budget.monthly_cap_usd {
        return Err(exhausted(format!(
            "이번 달({month} KST) 사용 ${spent:.2} / 한도 ${:.2}, 호출 {calls}회 — 남은 한도 ${:.2}, 이번 호출 최대 ${worst:.2}",
            budget.monthly_cap_usd,
            (budget.monthly_cap_usd - spent).max(0.0)
        )));
    }
    if mine + worst > budget.request_cap_usd {
        return Err(exhausted(format!(
            "이 요청 사용 ${mine:.2} — 이번 호출 최대 ${worst:.2} 를 더하면 요청당 상한 ${:.2} 를 넘음",
            budget.request_cap_usd
        )));
    }
    Ok(())
}

pub(super) fn ledger(
    conn: &rusqlite::Connection,
    request: &Request,
    n: usize,
    purpose: &str,
    model: &str,
    price_revision: &str,
    result: &Result<super::engine::Answer, EngineError>,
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
    let at = now_us();
    let _ = queue::record_usage(
        conn,
        &UsageRow {
            call_id: format!("{}#{n}", request.request_id),
            request_id: request.request_id.clone(),
            day_kst: queue::day_kst(at),
            at_us: at,
            // The model that served (a server-side fallback's), else the one asked.
            model: if usage.model.is_empty() {
                model.to_owned()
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
            price_revision: price_revision.to_owned(),
        },
    );
}

/// The cover items the draft lacks: a view per horizon — its stance stated and its text
/// opening with the stance's words (`Stance::phrase`) — and three points.
pub fn missing_cover(sentences: &[DraftSentence]) -> Vec<String> {
    let mut missing = Vec::new();
    let views: BTreeSet<&'static str> = sentences
        .iter()
        .filter(|s| s.section == "cover" && s.role == Role::View)
        .filter(|s| {
            s.stance
                .is_some_and(|stance| s.text.trim_start().starts_with(stance.phrase()))
        })
        .filter_map(|s| s.horizon)
        .map(|h| match h {
            Horizon::Short => "SHORT",
            Horizon::Mid => "MID",
            Horizon::Long => "LONG",
        })
        .collect();
    for horizon in ["SHORT", "MID", "LONG"] {
        if !views.contains(horizon) {
            missing.push(format!(
                "cover VIEW {horizon} (stance 를 적고 문장은 그 말 — 매수 관점 / 관망 / 비중 축소 \
                 관점 — 으로 시작)"
            ));
        }
    }
    let points = sentences
        .iter()
        .filter(|s| s.section == "cover" && s.role == Role::Point)
        .count();
    if points < 3 {
        missing.push(format!("cover POINT {}개 더", 3 - points));
    }
    missing
}

/// Writes, checks and (once) rewrites the report of `bundle`; every call is a ledger row.
pub async fn write_report(
    config: &ReportConfig,
    conn: &rusqlite::Connection,
    engine: &Engine,
    bundle: &Bundle,
    request: &Request,
    advance: &dyn Fn(State) -> Result<bool, String>,
) -> Result<Report, EngineError> {
    let bundle_text = serde_json::to_string(bundle).map_err(|e| EngineError {
        code: "REPORT_BUNDLE_FAILED",
        detail: e.to_string(),
        http_status: None,
        usage: None,
    })?;
    budget_allows(
        conn,
        config,
        &request.request_id,
        estimate_input_tokens(&[&bundle_text]),
        engine.max_tokens(),
    )?;
    let _ = advance(State::Writing);
    let first = engine.call("WRITE", &[first_turn(&bundle_text)]).await;
    ledger(
        conn,
        request,
        0,
        "WRITE",
        engine.model(),
        &config.prices.revision,
        &first,
    );
    let first = first?;
    let _ = advance(State::Checking);
    let draft: Draft = serde_json::from_str(&first.text).map_err(|e| EngineError {
        code: "REPORT_OUTPUT_INVALID",
        detail: format!("출력이 스키마 JSON 이 아님 — {e}"),
        http_status: Some(first.http_status),
        usage: None,
    })?;
    let registry = bundle.registry();
    let mut sentences: Vec<(DraftSentence, Check, bool)> = draft
        .sentences
        .into_iter()
        .map(|s| {
            let check = check_sentence(&s, &registry);
            (s, check, false)
        })
        .collect();
    let mut usage = Usage {
        calls: vec![first.usage.clone()],
        cost_usd: first.usage.cost_usd,
        price_revision: config.prices.revision.clone(),
    };
    let drafts: Vec<DraftSentence> = sentences.iter().map(|(s, _, _)| s.clone()).collect();
    let missing = missing_cover(&drafts);
    let failures: Vec<Failure<'_>> = sentences
        .iter()
        .filter(|(_, check, _)| check.code != CheckCode::Pass)
        .map(|(s, check, _)| Failure {
            section: &s.section,
            index: s.index,
            text: &s.text,
            code: check.code.code(),
            details: &check.details,
        })
        .collect();
    if !failures.is_empty() || !missing.is_empty() {
        let instruction = rewrite_instruction(&failures, &missing);
        let estimate = estimate_input_tokens(&[&bundle_text, &first.text, &instruction]);
        if budget_allows(
            conn,
            config,
            &request.request_id,
            estimate,
            engine.max_tokens(),
        )
        .is_ok()
        {
            let _ = advance(State::Rewriting);
            let turns = rewrite_turns(&bundle_text, &first.text, &instruction);
            let second = engine.call("REWRITE", &turns).await;
            ledger(
                conn,
                request,
                1,
                "REWRITE",
                engine.model(),
                &config.prices.revision,
                &second,
            );
            if let Ok(answer) = &second {
                usage.calls.push(answer.usage.clone());
                usage.cost_usd += answer.usage.cost_usd;
                if let Ok(rewrite) = serde_json::from_str::<Draft>(&answer.text) {
                    merge(&mut sentences, rewrite.sentences, &registry);
                }
            }
            // A failed rewrite that was charged still counts in the report's cost.
            if let Err(EngineError {
                usage: Some(charged),
                ..
            }) = &second
            {
                usage.calls.push((**charged).clone());
                usage.cost_usd += charged.cost_usd;
            }
        }
    }
    Ok(assemble(
        bundle,
        sentences,
        usage,
        engine.model(),
        &report_revision(engine.effort()),
    ))
}

/// Replaces sentences by (section, index) with their rewrites (checked again, marked rewritten);
/// new (section, index) pairs are added.
fn merge(
    sentences: &mut Vec<(DraftSentence, Check, bool)>,
    rewrites: Vec<DraftSentence>,
    registry: &BTreeMap<&str, &stock_analysis::report::contract::Evidence>,
) {
    for rewrite in rewrites {
        let check = check_sentence(&rewrite, registry);
        match sentences
            .iter_mut()
            .find(|(s, _, _)| s.section == rewrite.section && s.index == rewrite.index)
        {
            Some(slot) => *slot = (rewrite, check, true),
            None => sentences.push((rewrite, check, true)),
        }
    }
}

/// The report document of `bundle` and its checked sentences (not yet sealed).
pub fn assemble(
    bundle: &Bundle,
    mut sentences: Vec<(DraftSentence, Check, bool)>,
    usage: Usage,
    model: &str,
    revision: &str,
) -> Report {
    sentences.sort_by(|a, b| (a.0.index, &a.0.text).cmp(&(b.0.index, &b.0.text)));
    let inputs: BTreeMap<&str, &InputState> =
        bundle.inputs.iter().map(|i| (i.id.as_str(), i)).collect();
    let summary = summarize(
        sentences
            .iter()
            .map(|(_, check, rewritten)| (check, *rewritten)),
    );
    let sections = SECTIONS
        .iter()
        .map(|(id, title)| {
            let tables: Vec<&stock_analysis::report::contract::Table> =
                bundle.tables.iter().filter(|t| t.section == *id).collect();
            let wanted: BTreeSet<&str> = tables
                .iter()
                .flat_map(|t| t.inputs.iter().map(String::as_str))
                .collect();
            Section {
                id: (*id).to_owned(),
                title: (*title).to_owned(),
                inputs: wanted
                    .iter()
                    .filter_map(|input| inputs.get(input).map(|state| (*state).clone()))
                    .collect(),
                tables: tables.iter().map(|t| t.id.clone()).collect(),
                sentences: sentences
                    .iter()
                    .filter(|(s, _, _)| s.section == *id)
                    .map(|(s, check, rewritten)| Sentence {
                        index: s.index,
                        role: s.role,
                        horizon: s.horizon,
                        stance: if s.role == Role::View { s.stance } else { None },
                        kind: s.kind,
                        text: s.text.clone(),
                        evidence_ids: s.evidence_ids.clone(),
                        needs: if s.kind == Kind::Unavailable {
                            s.needs.clone()
                        } else {
                            None
                        },
                        check: check.clone(),
                        rewritten: *rewritten,
                    })
                    .collect(),
            }
        })
        .collect();
    store::seal(Report {
        schema: REPORT_SCHEMA.to_owned(),
        report_id: String::new(),
        market: bundle.market.clone(),
        symbol: bundle.symbol.clone(),
        name: bundle.name.clone(),
        as_of: bundle.as_of.clone(),
        bundle_id: bundle.bundle_id.clone(),
        model: model.to_owned(),
        prompt_revision: revision.to_owned(),
        checker_revision: CHECKER_REVISION.to_owned(),
        created_at: rfc3339(now_us()),
        sections,
        check: summary,
        usage,
        bundle: serde_json::to_value(bundle).unwrap_or_default(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_long_request_keeps_beating() {
        let beats = std::cell::Cell::new(0u32);
        let out = with_heartbeat(
            async {
                tokio::time::sleep(Duration::from_millis(260)).await;
                7
            },
            Duration::from_millis(50),
            || beats.set(beats.get() + 1),
        )
        .await;
        assert_eq!(out, 7);
        assert!(beats.get() >= 3, "{}", beats.get());
    }
}
