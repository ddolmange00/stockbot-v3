//! 종목분석 '분석' 탭 — the company report (`plan/impl/COMPANY-REPORT.md` §6).
//!
//! | route | answer |
//! |---|---|
//! | `GET /api/v1/instrument/report?market=&symbol=[&report_id=]` | `ui.company_report.v1`: the engine's state and today's budget (from the worker's row and the usage ledger), the instrument's latest request (its stage, place in line, failure cause), the stored report (sections, tables, evidence, check, usage, whether it can be refreshed) and its earlier revisions |
//! | `POST /api/v1/instrument/report` `{market, symbol}` | the same model after the request: `202` a new request (`CREATED`), `200` the active one (`MERGED`) |
//! | `GET /api/v1/instrument/insight?market=&symbol=` | `ui.ai_insight.v1` (DESK-1101 P2-3, `report::insight`): the engine's state, the month's budget, the instrument's latest insight request (its stage, place in line, whether [다시 분석] asked a fresh call, how many facts it reads, its failure cause) and the insight shown — the latest finished request's, else the newest stored — every sentence with the facts it cites (name, value, source, as-of; never an id), every level resolved to its price and words, each view's reward-risk from those prices, the scenario proposal with its check by the factory's rules (or why it has none), the D1 closes of the path, the basis (candidate or not, setup, grades) and whether it still stands against the runner's rows now |
//! | `POST /api/v1/instrument/insight` `{market, symbol, again?}` | the same model after queueing an insight (`again` = [다시 분석]: a fresh call even when an insight of the same key is stored): `202` / `200` as the report's; `429` with the month's spend and what is left when the month's cap is reached |
//! | `GET /api/v1/instrument/report-data?market=&symbol=&section=` | `ui.company_report_data.v1` (G15): a section's '지금 값' — the report's builder over the sections asked (`section`, comma-separated ids of the layout's ten), without the LLM: their tables in the layout, the evidence the tables cite, the inputs they read, as of the request — or, from the desk's kept read of the instrument, as of that read (at most 60 s old, invalidated by a new generation; `as_of` says which, `report::bundle::kept`) |
//!
//! The desk queues the report and reads it: the report is written by the separate `stock-surface
//! report-worker`, which holds the LLM key; this process holds none (AGENTS §4). The budget is the
//! configuration's (정민님 2026-10-25: $10 per request, $200 a KST month — `report::config`), the
//! spend the usage ledger's. The POST is
//! guarded as the analysis request is (loopback `Host`, `Origin`, `application/json`, the per-process
//! `X-Desk-Token`, a body bound, a rate and a queue bound). The report is LLM opinion and never an
//! input of the runner (AGENTS §3); its route computes nothing — every value is the worker's. The
//! report data runs the worker's own builder (`report::bundle::build_sections_kept`, keyless: lake
//! and read-model reads only), reading only the sources the sections asked use — one computation,
//! never a second one of the same numbers: an identical ask while one runs joins it, and the next
//! asks of the same instrument are built from the kept read (desk saturation 2026-10-19).

use std::cmp::Reverse;
use std::collections::{BTreeMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use axum::Router;
use axum::extract::rejection::QueryRejection;
use axum::extract::{Query, Request, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::Response;
use axum::routing::get;
use serde::Deserialize;
use serde_json::{Value, json};
use stock_analysis::report::store;

use super::analysis;
use super::analysis_request::requestable;
use super::command::{Refused, check_headers};
use super::envelope::{Effort, Published, SOURCE_KIND, SourceFile};
use super::materializer::now_us;
use super::runtime::RuntimeConfig;
use super::server::{AppState, json_error, respond};
use crate::legacy_import::SourceStatus;
use crate::report::config::ReportConfig;
use crate::report::queue::{self, DB_FILE, Enqueued, Kind};

/// `ui.company_report.v1`.
pub const MODEL: &str = "ui.company_report.v1";
/// `ui.company_report_data.v1` (G15).
pub const DATA_MODEL: &str = "ui.company_report_data.v1";
/// `ui.ai_insight.v1` (DESK-1101 P2-3).
pub const INSIGHT_MODEL: &str = "ui.ai_insight.v1";
/// The POST body bound.
pub const BODY_MAX: usize = 512;
/// POSTs per window at most.
pub const RATE_MAX: usize = 6;
/// The rate window.
pub const RATE_WINDOW: Duration = Duration::from_secs(60);
/// A worker silent this long is reported silent.
pub const WORKER_SILENT_AFTER_S: i64 = 120;
// The worker beats every `HEARTBEAT_S` while a request runs: silent = four beats missed.
const _: () = assert!(crate::report::worker::HEARTBEAT_S * 4 <= WORKER_SILENT_AFTER_S as u64);
/// Earlier revisions listed at most.
pub const REVISIONS_MAX: usize = 10;
const SECOND_US: i64 = 1_000_000;

fn us_text(us: Option<i64>) -> Option<String> {
    us.map(crate::report::worker::rfc3339)
}

fn request_value(request: &queue::Request, position: Option<i64>) -> Value {
    json!({
        "request_id": request.request_id,
        "state": request.state.code(),
        "stage_started_at": us_text(request.stage_at_us),
        "requested_at": us_text(Some(request.requested_at_us)),
        "started_at": us_text(request.started_at_us),
        "completed_at": us_text(request.completed_at_us),
        "queue_position": position,
        "reused": request.reused,
        "failure": request.failure_code.as_ref().map(|code| json!({
            "code": code, "detail": request.failure_detail,
        })),
        "kind": request.kind.code(),
    })
}

fn worker_value(worker: Option<&queue::WorkerRow>, now: i64) -> Value {
    match worker {
        None => json!({
            "checked_at": null, "silent": true, "rss_mb": null,
            "blank_reason": "리포트 작성기가 아직 한 번도 돌지 않음 — 작성기 예약 작업이 등록되기 전",
        }),
        Some(w) => {
            let silent = now - w.checked_at_us > WORKER_SILENT_AFTER_S * SECOND_US;
            json!({
                "checked_at": us_text(Some(w.checked_at_us)),
                "silent": silent,
                "rss_mb": w.rss_mb,
                "blank_reason": silent.then(|| format!(
                    "리포트 작성기가 {WORKER_SILENT_AFTER_S}초 넘게 응답 없음 — 작성기 프로세스가 멈췄거나 꺼짐"
                )),
            })
        }
    }
}

fn engine_value(worker: Option<&queue::WorkerRow>) -> Value {
    match worker {
        None => json!({"status": "UNKNOWN_YET", "model": null, "checked_at": null,
            "cause": {"code": "REPORT_WORKER_NEVER_RAN", "detail": "워커가 아직 키를 확인하지 않음"}}),
        Some(w) => {
            let cause = w
                .engine_cause
                .as_ref()
                .map(|text| match text.split_once(": ") {
                    Some((code, detail)) => json!({"code": code, "detail": detail}),
                    None => json!({"code": text, "detail": text}),
                });
            json!({"status": w.engine_status, "model": w.model,
                "checked_at": us_text(Some(w.checked_at_us)), "cause": cause})
        }
    }
}

/// The KST month's budget: the caps from the configuration (else the worker's row), the spend
/// from the usage ledger.
fn budget_value(
    conn: Option<&rusqlite::Connection>,
    config: Option<&ReportConfig>,
    worker: Option<&queue::WorkerRow>,
    now: i64,
) -> Value {
    let month = queue::month_kst(now);
    let (spent, calls) = conn
        .and_then(|c| queue::spent_in_month(c, &month).ok())
        .unwrap_or((0.0, 0));
    let monthly = config
        .map(|c| c.budget.monthly_cap_usd)
        .or_else(|| worker.and_then(|w| w.monthly_cap_usd));
    let request = config
        .map(|c| c.budget.request_cap_usd)
        .or_else(|| worker.and_then(|w| w.request_cap_usd));
    let why = "리포트 설정 파일을 읽지 못했고 작성기도 아직 상한을 적지 않음";
    json!({
        "month_kst": month,
        "monthly_cap_usd": monthly,
        "monthly_cap_usd_blank_reason": monthly.is_none().then_some(why),
        "request_cap_usd": request,
        "request_cap_usd_blank_reason": request.is_none().then_some(why),
        "spent_usd": spent,
        "remaining_usd": monthly.map(|cap| (cap - spent).max(0.0)),
        "remaining_usd_blank_reason": monthly.is_none().then_some(why),
        "calls_month": calls,
        "status": match monthly {
            Some(cap) if spent >= cap => "EXHAUSTED",
            Some(_) => "OK",
            None => "UNKNOWN_YET",
        },
        "price_revision": config
            .map(|c| c.prices.revision.clone())
            .or_else(|| worker.and_then(|w| w.price_revision.clone())),
    })
}

/// The month's refusal before a request is queued (the worker checks every call again).
fn month_refusal(conn: &rusqlite::Connection, config: &ReportConfig, now: i64) -> Option<Refused> {
    let month = queue::month_kst(now);
    let (spent, _) = queue::spent_in_month(conn, &month).ok()?;
    let cap = config.budget.monthly_cap_usd;
    (spent >= cap).then(|| {
        Refused(
            StatusCode::TOO_MANY_REQUESTS,
            "REPORT_BUDGET_EXHAUSTED",
            format!(
                "이번 달({month} KST) AI 사용 ${spent:.2} 가 한도 ${cap:.2} 에 닿음 — 남은 한도 ${:.2}, 다음 달 1일(KST)부터 다시",
                (cap - spent).max(0.0)
            ),
        )
    })
}

/// The stored report as the desk shows it, its revisions, and the lake file.
fn report_value(
    root: &Path,
    market: &str,
    symbol: &str,
    report_id: Option<&str>,
) -> (Value, Value, Value, SourceFile) {
    let lake = root.join("data").join(stock_analysis::ANALYSIS_LAKE);
    let path = format!(
        "data/{}/company_report/{}",
        stock_analysis::ANALYSIS_LAKE,
        stock_analysis::deep::deep_partition(market, stock_analysis::deep::bucket_of(symbol))
    );
    let file = |status: SourceStatus, blank: Option<String>| SourceFile {
        name: "company_report",
        path: path.clone(),
        mtime: None,
        status,
        blank_reason: blank,
    };
    let rows = match store::rows_of(&lake, market, symbol) {
        Ok(rows) => rows,
        Err(e) => {
            let why = format!("리포트 저장소를 읽지 못함 — {e}");
            return (
                Value::Null,
                json!(why),
                json!([]),
                file(SourceStatus::Missing, Some(why)),
            );
        }
    };
    let mut revisions: Vec<&store::ReportRow> = rows.iter().collect();
    revisions.sort_by_key(|r| Reverse((r.as_of_ns, r.created_at_ns)));
    let listed: Vec<Value> = revisions
        .iter()
        .take(REVISIONS_MAX)
        .map(|r| {
            json!({"report_id": r.report_id, "as_of": r.as_of, "model": r.model,
                "check_status": r.check_status,
                "created_at": us_text(Some(r.created_at_ns / 1_000))})
        })
        .collect();
    let chosen = match report_id {
        Some(id) => revisions.iter().find(|r| r.report_id == id).copied(),
        None => revisions.first().copied(),
    };
    let Some(row) = chosen else {
        let why = match report_id {
            Some(_) => "고른 판의 리포트가 저장소에 없음".to_string(),
            None => "이 종목의 리포트가 아직 없음 — 요청하면 작성기가 씀".to_string(),
        };
        return (
            Value::Null,
            json!(why),
            json!(listed),
            file(SourceStatus::Ok, None),
        );
    };
    let report = match row.report() {
        Ok(report) => report,
        Err(why) => {
            let why = format!("저장된 리포트를 읽지 못함 — {why}");
            return (
                Value::Null,
                json!(why.clone()),
                json!(listed),
                file(SourceStatus::Ok, Some(why)),
            );
        }
    };
    let bundle = &report.bundle;
    let tables: serde_json::Map<String, Value> = bundle
        .get("tables")
        .and_then(Value::as_array)
        .map(|tables| {
            tables
                .iter()
                .filter_map(|t| Some((t.get("id")?.as_str()?.to_owned(), t.clone())))
                .collect()
        })
        .unwrap_or_default();
    let evidence: serde_json::Map<String, Value> = bundle
        .get("evidence")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|e| {
                    let id = e.get("id")?.as_str()?.to_owned();
                    let pick = |k: &str| e.get(k).cloned().unwrap_or(Value::Null);
                    Some((
                        id,
                        json!({"label": pick("label"), "value": pick("value"),
                        "decimals": pick("decimals"), "display": pick("display"),
                        "unit": pick("unit"), "grade": pick("grade"), "source": pick("source"),
                        "source_url": pick("source_url"), "available_at": pick("available_at"),
                        "input": pick("input")}),
                    ))
                })
                .collect()
        })
        .unwrap_or_default();
    let reasons = crate::report::bundle::refresh_reasons(root, market, symbol, &report.as_of);
    let usage = &report.usage;
    let value = json!({
        "report_id": report.report_id,
        "as_of": report.as_of,
        "created_at": report.created_at,
        "model": report.model,
        "prompt_revision": report.prompt_revision,
        "refresh": {
            "status": if reasons.is_empty() { "CURRENT" } else { "REFRESHABLE" },
            "reasons": reasons,
        },
        "check": report.check,
        "usage": {
            "cost_usd": usage.cost_usd,
            "input_tokens": usage.calls.iter().map(|c| c.input_tokens).sum::<u64>(),
            "output_tokens": usage.calls.iter().map(|c| c.output_tokens).sum::<u64>(),
            "cache_read_input_tokens": usage.calls.iter().map(|c| c.cache_read_input_tokens).sum::<u64>(),
            "calls": usage.calls.len(),
            "fallback_calls": usage.calls.iter().filter(|c| c.fallback_from.is_some()).count(),
            "cost_notes": usage.calls.iter().filter_map(|c| c.cost_note.clone()).collect::<Vec<_>>(),
        },
        "sections": report.sections,
        "tables": tables,
        "evidence": evidence,
    });
    (
        value,
        Value::Null,
        json!(listed),
        file(SourceStatus::Ok, None),
    )
}

/// `ui.company_report.v1` `data` and files.
#[allow(clippy::too_many_arguments)]
fn model(
    state: &AppState,
    root: &Path,
    market: &'static str,
    symbol: &str,
    grammar: Result<(), String>,
    report_id: Option<&str>,
    answer: Option<&str>,
    now: i64,
) -> Result<(Value, Vec<SourceFile>), String> {
    let conn = queue::open(root, false)?;
    let (latest, position) = match &conn {
        Some(c) => queue::latest(c, Kind::CompanyReport, market, symbol)?,
        None => (None, None),
    };
    let config = ReportConfig::load(root).ok();
    let worker = match &conn {
        Some(c) => queue::worker(c)?,
        None => None,
    };
    let (report, report_blank, revisions, report_file) =
        report_value(root, market, symbol, report_id);
    let blank = grammar.err();
    let data = json!({
        "market": market,
        "symbol": symbol,
        "requestable": blank.is_none(),
        "blank_reason": blank.clone().map(Value::String).unwrap_or(report_blank),
        "csrf_token": blank.is_none().then(|| state.commands.token().to_string()),
        "engine": engine_value(worker.as_ref()),
        "budget": budget_value(conn.as_ref(), config.as_ref(), worker.as_ref(), now),
        "request": latest.as_ref().map(|r| request_value(r, position)),
        "worker": worker_value(worker.as_ref(), now),
        "report": report,
        "revisions": revisions,
        "answer": answer,
        "limits": {"rate_max": RATE_MAX, "rate_window_ms": RATE_WINDOW.as_millis() as u64,
            "queue_max": queue::QUEUE_MAX, "body_max_bytes": BODY_MAX,
            "window_hours": queue::WINDOW_HOURS},
    });
    let queue_file = SourceFile {
        name: "report_requests",
        path: DB_FILE.to_string(),
        mtime: None,
        status: if conn.is_some() {
            SourceStatus::Ok
        } else {
            SourceStatus::Missing
        },
        blank_reason: conn
            .is_none()
            .then(|| "리포트 요청 대기열 없음 — 아직 요청이 없음".to_string()),
    };
    Ok((data, vec![report_file, queue_file]))
}

/// The POST's rate window, below `root`.
#[derive(Debug)]
pub struct Reports {
    root: PathBuf,
    posts: Mutex<VecDeque<Instant>>,
}

impl Reports {
    /// Reports below `root` (the `--repo-root`).
    pub fn new(root: &Path) -> Reports {
        Reports {
            root: root.to_path_buf(),
            posts: Mutex::new(VecDeque::new()),
        }
    }

    fn rate(&self) -> Result<(), Refused> {
        let mut posts = self.posts.lock().unwrap_or_else(PoisonError::into_inner);
        let now = Instant::now();
        while posts
            .front()
            .is_some_and(|at| now.duration_since(*at) >= RATE_WINDOW)
        {
            posts.pop_front();
        }
        if posts.len() >= RATE_MAX {
            return Err(Refused(
                StatusCode::TOO_MANY_REQUESTS,
                "RATE_LIMITED",
                format!(
                    "리포트 요청은 {}초에 {RATE_MAX}번까지 — 잠시 뒤 다시",
                    RATE_WINDOW.as_secs()
                ),
            ));
        }
        posts.push_back(now);
        Ok(())
    }

    fn submit(
        &self,
        kind: Kind,
        market: &'static str,
        symbol: &str,
        again: bool,
    ) -> Result<&'static str, Refused> {
        let unavailable = |message: String| {
            Refused(
                StatusCode::SERVICE_UNAVAILABLE,
                "QUEUE_UNAVAILABLE",
                message,
            )
        };
        let mut conn = queue::open(&self.root, true)
            .map_err(unavailable)?
            .ok_or_else(|| unavailable("리포트 요청 대기열을 만들지 못함".to_string()))?;
        let now = now_us();
        let config = ReportConfig::load(&self.root).map_err(|why| {
            unavailable(format!(
                "리포트 설정을 읽지 못해 예산을 확인할 수 없음 — {why}"
            ))
        })?;
        if let Some(refused) = month_refusal(&conn, &config, now) {
            return Err(refused);
        }
        let queued = match kind {
            Kind::Insight => queue::enqueue_insight(&mut conn, market, symbol, now, again),
            Kind::CompanyReport => queue::enqueue(&mut conn, kind, market, symbol, now),
        };
        match queued.map_err(unavailable)? {
            Enqueued::Created(_) => Ok("CREATED"),
            Enqueued::Merged(_) => Ok("MERGED"),
            Enqueued::Full => Err(Refused(
                StatusCode::TOO_MANY_REQUESTS,
                "QUEUE_FULL",
                format!(
                    "기다리는 AI 요청이 {}건 — 앞의 요청이 끝난 뒤 다시",
                    queue::QUEUE_MAX
                ),
            )),
        }
    }
}

/// The report's and the report data's routes, merged into the server's router.
pub fn routes() -> Router<AppState> {
    Router::new()
        .route(
            "/api/v1/instrument/report",
            get(status_route).post(post_route),
        )
        .route("/api/v1/instrument/report-data", get(data_route))
        .route(
            "/api/v1/instrument/insight",
            get(insight_status_route).post(insight_post_route),
        )
}

fn no_store(mut response: Response) -> Response {
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

#[allow(clippy::too_many_arguments)]
async fn reply(
    state: AppState,
    market: &'static str,
    symbol: String,
    grammar: Result<(), String>,
    report_id: Option<String>,
    answer: Option<&'static str>,
    status: StatusCode,
    headers: &HeaderMap,
) -> Response {
    let reading = state.clone();
    let built = super::blocking::reads()
        .run("company_report", move || {
            let now = now_us();
            let root = reading.company_reports.root.clone();
            model(
                &reading,
                &root,
                market,
                &symbol,
                grammar,
                report_id.as_deref(),
                answer,
                now,
            )
            .map(|(data, files)| {
                Published::build_kind(
                    SOURCE_KIND,
                    MODEL,
                    &data,
                    &files,
                    now,
                    String::new(),
                    Effort::Dynamic,
                )
            })
        })
        .await;
    match built {
        Ok(Ok(published)) => {
            let mut response = no_store(respond(&published, headers));
            if response.status() == StatusCode::OK {
                *response.status_mut() = status;
            }
            response
        }
        Ok(Err(message)) => {
            let mut response = json_error(
                StatusCode::SERVICE_UNAVAILABLE,
                "COMPANY_REPORT_RETRY",
                &message,
            );
            response
                .headers_mut()
                .insert(header::RETRY_AFTER, HeaderValue::from_static("1"));
            response
        }
        Err(denied) => denied.response(),
    }
}

type QueryPairs = Result<Query<Vec<(String, String)>>, QueryRejection>;

async fn status_route(
    State(state): State<AppState>,
    headers: HeaderMap,
    query: QueryPairs,
) -> Response {
    let Ok(Query(pairs)) = query else {
        return json_error(
            StatusCode::BAD_REQUEST,
            "INVALID_QUERY",
            "query string is not form-encoded",
        );
    };
    let inst = match analysis::instrument(
        analysis::last(&pairs, "market"),
        analysis::last(&pairs, "symbol"),
    ) {
        Ok(inst) => inst,
        Err(super::runtime::Refused::Invalid(code, message)) => {
            return json_error(StatusCode::UNPROCESSABLE_ENTITY, code, &message);
        }
        Err(_) => {
            return json_error(
                StatusCode::UNPROCESSABLE_ENTITY,
                "INVALID_SYMBOL",
                "market·symbol 이 맞지 않음",
            );
        }
    };
    let report_id = analysis::last(&pairs, "report_id").map(str::to_owned);
    if report_id
        .as_deref()
        .is_some_and(|id| id.len() != 64 || !id.bytes().all(|b| b.is_ascii_hexdigit()))
    {
        return json_error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "INVALID_REPORT_ID",
            "report_id 는 64자리 16진수",
        );
    }
    let (symbol, grammar) = match requestable(inst.market, &inst.symbol) {
        Ok((_, symbol)) => (symbol, Ok(())),
        Err(why) => (inst.symbol.clone(), Err(why)),
    };
    reply(
        state,
        inst.market,
        symbol,
        grammar,
        report_id,
        None,
        StatusCode::OK,
        &headers,
    )
    .await
}

async fn data_route(
    State(state): State<AppState>,
    headers: HeaderMap,
    query: QueryPairs,
) -> Response {
    let Ok(Query(pairs)) = query else {
        return json_error(
            StatusCode::BAD_REQUEST,
            "INVALID_QUERY",
            "query string is not form-encoded",
        );
    };
    let inst = match analysis::instrument(
        analysis::last(&pairs, "market"),
        analysis::last(&pairs, "symbol"),
    ) {
        Ok(inst) => inst,
        Err(super::runtime::Refused::Invalid(code, message)) => {
            return json_error(StatusCode::UNPROCESSABLE_ENTITY, code, &message);
        }
        Err(_) => {
            return json_error(
                StatusCode::UNPROCESSABLE_ENTITY,
                "INVALID_SYMBOL",
                "market·symbol 이 맞지 않음",
            );
        }
    };
    let sections: Vec<String> = analysis::last(&pairs, "section")
        .unwrap_or("")
        .split(',')
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(str::to_owned)
        .collect();
    if sections.is_empty()
        || sections
            .iter()
            .any(|id| stock_analysis::report::contract::section_title(id).is_none())
    {
        return json_error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "INVALID_SECTION",
            "section 은 리포트 배치의 절 id(쉼표로 여럿): cover · earnings · statements · business · \
             valuation · shareholder · dilution · market · calendar · risks",
        );
    }
    let symbol = match requestable(inst.market, &inst.symbol) {
        Ok((_, symbol)) => symbol,
        Err(why) => return json_error(StatusCode::UNPROCESSABLE_ENTITY, "INVALID_SYMBOL", &why),
    };
    let root = state.company_reports.root.clone();
    let runtime = state.store.runtime_config().clone();
    let market = inst.market;
    // One of the instrument page's heavy reads (`blocking::heavy`); the same ask while one runs
    // joins it (`blocking::Pool::run_shared`), and the sources come from the desk's kept read of
    // the instrument when one serves (`report::bundle::kept`).
    let key = (market, symbol.clone(), sections.clone());
    let built = super::blocking::heavy()
        .run_shared(data_flights(), key, "company_report_sections", move || {
            let now = now_us();
            let asked: Vec<&str> = sections.iter().map(String::as_str).collect();
            crate::report::bundle::build_sections_kept(
                &root,
                market,
                &symbol,
                now,
                Some(&runtime),
                &asked,
            )
            .map(|bundle| {
                let data = json!({
                    "schema": DATA_MODEL,
                    "market": bundle.market,
                    "symbol": bundle.symbol,
                    "name": bundle.name,
                    "as_of": bundle.as_of,
                    "sections": asked,
                    "layout_revision": stock_analysis::report::layout::LAYOUT_REVISION,
                    "builder_revision": bundle.builder_revision,
                    "data_id": bundle.bundle_id,
                    "inputs": bundle.inputs,
                    "evidence": bundle.evidence,
                    "tables": bundle.tables,
                    "context": bundle.context,
                    "disclosure_digest": bundle.disclosure_digest,
                });
                Published::build_kind(
                    SOURCE_KIND,
                    DATA_MODEL,
                    &data,
                    &[],
                    now,
                    String::new(),
                    Effort::Dynamic,
                )
            })
        })
        .await;
    match built.as_deref() {
        Ok(Ok(published)) => no_store(respond(published, &headers)),
        Ok(Err(message)) => json_error(
            StatusCode::SERVICE_UNAVAILABLE,
            "REPORT_DATA_UNAVAILABLE",
            message,
        ),
        Err(denied) => denied.response(),
    }
}

/// A report-data ask: market, symbol, the sections as asked.
type DataKey = (&'static str, String, Vec<String>);

/// The report-data asks computing now (`blocking::Pool::run_shared`).
fn data_flights() -> &'static super::blocking::Flights<DataKey, Result<Published, String>> {
    static FLIGHTS: std::sync::LazyLock<
        super::blocking::Flights<DataKey, Result<Published, String>>,
    > = std::sync::LazyLock::new(super::blocking::Flights::new);
    &FLIGHTS
}

/// A POST body.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Body {
    market: String,
    symbol: String,
}

async fn post_route(State(state): State<AppState>, request: Request) -> Response {
    let (parts, body) = request.into_parts();
    let headers = parts.headers;
    if let Err(refused) = check_headers(&state.commands, &headers) {
        return refused.response();
    }
    if let Err(refused) = state.company_reports.rate() {
        let mut response = refused.response();
        response
            .headers_mut()
            .insert(header::RETRY_AFTER, HeaderValue::from_static("60"));
        return response;
    }
    let Ok(bytes) = axum::body::to_bytes(body, BODY_MAX).await else {
        return Refused(
            StatusCode::PAYLOAD_TOO_LARGE,
            "BODY_TOO_LARGE",
            format!("본문은 {BODY_MAX}바이트까지"),
        )
        .response();
    };
    let body: Body = match serde_json::from_slice(&bytes) {
        Ok(body) => body,
        Err(error) => {
            return json_error(
                StatusCode::UNPROCESSABLE_ENTITY,
                "INVALID_BODY",
                &format!("본문은 {{market, symbol}} 만 — {error}"),
            );
        }
    };
    let (market, symbol) = match requestable(&body.market, &body.symbol) {
        Ok(found) => found,
        Err(why) => {
            return json_error(StatusCode::UNPROCESSABLE_ENTITY, "INVALID_SYMBOL", &why);
        }
    };
    let reports = Arc::clone(&state.company_reports);
    let asked = symbol.clone();
    let decided = super::blocking::writes()
        .run("company_report_submit", move || {
            reports.submit(Kind::CompanyReport, market, &asked, false)
        })
        .await;
    let (outcome, status) = match decided {
        Ok(Ok("CREATED")) => ("CREATED", StatusCode::ACCEPTED),
        Ok(Ok(_)) => ("MERGED", StatusCode::OK),
        Ok(Err(refused)) => {
            let mut response = refused.response();
            if response.status() == StatusCode::TOO_MANY_REQUESTS {
                response
                    .headers_mut()
                    .insert(header::RETRY_AFTER, HeaderValue::from_static("60"));
            }
            return response;
        }
        Err(denied) => return denied.response(),
    };
    reply(
        state,
        market,
        symbol,
        Ok(()),
        None,
        Some(outcome),
        status,
        &headers,
    )
    .await
}

// ── the desk's AI insight (DESK-1101 P2-3, `report::insight`) ────────────────

/// A level of the stored menu in the desk's words (the model reads the menu's own labels, with
/// state codes; the desk reads these).
fn level_words(kind: &str, label: &str) -> String {
    match kind {
        "SUPPORT_BAND" => "지지 구간".to_owned(),
        "RESISTANCE_BAND" => "저항 구간".to_owned(),
        "SWING_LOW" => "스윙 저점".to_owned(),
        "SWING_HIGH" => "스윙 고점".to_owned(),
        "MA20" => "20일선".to_owned(),
        "MA60" => "60일선".to_owned(),
        "MA120" => "120일선".to_owned(),
        "SETUP_ENTRY" => "셋업 진입가".to_owned(),
        "SETUP_INVALIDATION" => "셋업 무효선".to_owned(),
        "SETUP_STOP" => "셋업 손절가".to_owned(),
        "SETUP_TARGET" => "셋업 목표가".to_owned(),
        _ => label.to_owned(),
    }
}

/// A price as the desk states it (KR whole won, US cents).
fn price_text(price: f64, market: &str) -> String {
    let decimals = if market == "US" { 2 } else { 0 };
    format!("{price:.decimals$}")
}

/// The stored menu by id: `(price, the level as the desk shows it)`.
fn menu_levels(menu: &Value, market: &str) -> BTreeMap<String, (f64, Value)> {
    menu.as_array()
        .into_iter()
        .flatten()
        .filter_map(|m| {
            let id = m["id"].as_str()?;
            let price = m["price"].as_f64().filter(|p| p.is_finite() && *p > 0.0)?;
            let kind = m["kind"].as_str().unwrap_or("");
            let band = m["band"].as_array().and_then(|edges| {
                let lo = edges.first()?.as_f64()?;
                let hi = edges.get(1)?.as_f64()?;
                Some(json!([price_text(lo, market), price_text(hi, market)]))
            });
            Some((
                id.to_owned(),
                (
                    price,
                    json!({
                        "kind": kind,
                        "words": level_words(kind, m["label"].as_str().unwrap_or("")),
                        "price": price_text(price, market),
                        "band": band,
                    }),
                ),
            ))
        })
        .collect()
}

/// `(target − entry) ÷ (entry − stop)`, when the three stand in order.
fn reward_risk(entry: Option<f64>, stop: Option<f64>, target: Option<f64>) -> Option<f64> {
    let (e, h, t) = (entry?, stop?, target?);
    (e > h && t > e).then(|| ((t - e) / (e - h) * 100.0).round() / 100.0)
}

/// Whether a stored insight still stands against the runner's rows now (정민님 2026-11-01
/// "무효화되지 않는 이상 ai해석 계속 남아도됨"): a candidate's insight while its setup and scenario are
/// still a row, a name's insight while it is still no candidate and the session it was written for
/// is still the session now (a desk reads one-session-old research as reference only — lead
/// 2026-11-01 on 정민님's leave). `current: null` when the rows could not be read.
fn standing(runtime: &RuntimeConfig, row: &queue::InsightRow, now_us: i64) -> Value {
    use crate::report::select::{candidates, facts};
    let unread = |why: String| json!({"current": null, "reason": why});
    let Ok(market) = stock_domain::market::MarketId::from_code(&row.market) else {
        return unread(format!("시장 {} 을 읽지 못함", row.market));
    };
    if !runtime
        .state_dirs
        .iter()
        .any(|dir| dir.join("runtime.sqlite").is_file())
    {
        return unread("러너 상태 폴더가 설정되지 않아 지금 후보인지 확인하지 못함".to_owned());
    }
    let floor = candidates::session_floor(market, now_us);
    let keys = match candidates::keys_of_symbol(runtime, market, floor, &row.symbol) {
        Ok(found) => found.map(|(_, keys)| keys).unwrap_or_default(),
        Err(why) => return unread(format!("러너 후보 행을 읽지 못함 — {why}")),
    };
    let setups = || {
        let mut names: Vec<String> = Vec::new();
        for (setup, _) in &keys {
            let name = facts::setup_name(setup).to_owned();
            if !names.contains(&name) {
                names.push(name);
            }
        }
        names.join(", ")
    };
    if row.setup.is_empty() {
        if keys.is_empty() {
            name_insight_standing(market, row.created_at_us, now_us)
        } else {
            json!({"current": false, "reason": format!("분석 뒤 봇 후보가 됨 — {}", setups())})
        }
    } else if keys
        .iter()
        .any(|(setup, id)| *setup == row.setup && *id == row.scenario_id)
    {
        json!({"current": true, "reason": null})
    } else if keys.is_empty() {
        json!({"current": false, "reason": "분석 뒤 봇 후보에서 빠짐"})
    } else {
        json!({"current": false, "reason": format!("분석 뒤 셋업·시나리오가 바뀜 — 지금 {}", setups())})
    }
}

/// A name's (no candidate) insight stands while the session it was written for — the first session
/// not over at its writing (`candidates::session_floor`) — is still the session now: the next not
/// over (the floor now), or the market-local date's, which the desk shows until local midnight after
/// the close too (정민님 2026-11-03 — `runtime::ai_selection`'s default session): written at 10:00,
/// it stands at 17:30 the same day and lapses at midnight; written at 20:00 for the next session, it
/// stands through that session's day.
fn name_insight_standing(
    market: stock_domain::market::MarketId,
    created_at_us: i64,
    now_us: i64,
) -> Value {
    use crate::report::select::candidates::session_floor;
    let written_for = session_floor(market, created_at_us);
    let today = chrono::DateTime::<chrono::Utc>::from_timestamp_micros(now_us)
        .unwrap_or_default()
        .with_timezone(&stock_data::calendar::market_tz(market))
        .date_naive();
    if written_for == session_floor(market, now_us) || written_for == today {
        json!({"current": true, "reason": null})
    } else {
        json!({"current": false, "reason": "분석 뒤 장이 한 번 지남 — 지난 세션 기준 분석"})
    }
}

/// The stored insight as the desk shows it: every sentence with the facts it cites (name, value,
/// source, as-of — never an id), every level resolved to its price and words, the reward-risk of
/// each view from those prices, the proposal with its check, the D1 closes of the path, the basis
/// and whether it still stands.
fn insight_value(row: &queue::InsightRow, standing: Value) -> Value {
    use super::runtime::ai_selection::{cited_by_id, failure_json, sentence, sentences};
    let a = &row.answer;
    let ins = &a["insight"];
    let market = row.market.as_str();
    let cited = cited_by_id(&row.cited);
    let menu = menu_levels(&a["menu"], market);
    let pick = |id: &Value| -> (Option<f64>, Value) {
        match id.as_str().and_then(|id| menu.get(id)) {
            Some((price, level)) => (Some(*price), level.clone()),
            None => (None, Value::Null),
        }
    };
    let views: Vec<Value> = ins["views"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|v| {
            let (e, entry) = pick(&v["entry"]);
            let (h, stop) = pick(&v["stop"]);
            let (t, target) = pick(&v["target"]);
            json!({
                "horizon": v["horizon"],
                "stance": v["stance"],
                "sentences": sentences(&v["sentences"], &cited),
                "entry": entry,
                "stop": stop,
                "target": target,
                "reward_risk": reward_risk(e, h, t),
            })
        })
        .collect();
    let proposal = &ins["scenario_proposal"];
    let mut levels = Vec::new();
    let mut prices: BTreeMap<&str, f64> = BTreeMap::new();
    for slot in crate::report::select::answer::PROPOSAL_SLOTS {
        let p = &proposal[slot];
        let (price, level) = pick(&p["level"]);
        if let Some(price) = price {
            prices.insert(slot, price);
            levels.push(json!({
                "slot": slot,
                "level": level,
                "reason": sentence(&p["reason"], &cited),
            }));
        }
    }
    let check = &a["adjust_check"];
    let scenario = if levels.is_empty() {
        Value::Null
    } else {
        json!({
            "horizon": proposal["horizon"],
            "levels": levels,
            "reward_risk": check["rr1"].as_f64().map(|r| (r * 100.0).round() / 100.0).or_else(|| {
                reward_risk(
                    prices.get("entry").copied(),
                    prices.get("stop").copied(),
                    prices.get("target1").copied(),
                )
            }),
            "risk_pct": check["risk_pct"].as_f64().or_else(|| {
                match (prices.get("entry"), prices.get("stop")) {
                    (Some(e), Some(h)) if *e > 0.0 => Some((e - h) / e * 100.0),
                    _ => None,
                }
            }).map(|r| (r * 100.0).round() / 100.0),
            "check": check.is_object().then(|| json!({
                "valid": check["valid"].as_bool() == Some(true),
                "changed": check["changed"],
                "failures": check["failures"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .map(|f| failure_json(f, market))
                    .collect::<Vec<_>>(),
            })),
            "check_blank_reason": a["adjust_check_blank"],
        })
    };
    json!({
        "request_id": row.request_id,
        "created_at": us_text(Some(row.created_at_us)),
        "cost_usd": row.cost_usd,
        "verdict_now": ins["verdict_now"],
        "confidence": ins["confidence"],
        "headline": sentences(&ins["headline"], &cited),
        "views": views,
        "scenario": scenario,
        "scenario_blank_reason": levels_blank(&a["adjust_check_blank"], proposal),
        "bear_case": sentences(&ins["bear_case"], &cited),
        "event_risk": sentences(&ins["event_risk"], &cited),
        "watch_conditions": sentences(&ins["watch_conditions"], &cited),
        "bot_view": sentences(&ins["bot_view"], &cited),
        "agreement": ins["agreement"],
        "agreement_note": sentence(&ins["agreement_note"], &cited),
        "path": {
            "closes": a["path"]["closes"],
        },
        "basis": {
            "candidate": a["basis"]["candidate"].as_bool() == Some(true),
            "session": a["basis"]["session"],
            "setup": a["basis"]["setup"],
            "setup_name": a["basis"]["setup_name"],
            "stock_grade": a["basis"]["stock_grade"],
            "card_grade": a["basis"]["card_grade"],
            "current": standing["current"],
            "current_reason": standing["reason"],
        },
        "facts_count": a["facts_count"],
        "missing_inputs": a["missing_inputs"].as_array().map_or(0, Vec::len),
    })
}

/// Why the proposal shows no levels, when it does not.
fn levels_blank(blank: &Value, proposal: &Value) -> Value {
    let empty = crate::report::select::answer::PROPOSAL_SLOTS
        .iter()
        .all(|slot| proposal[slot]["level"].as_str().is_none_or(|l| l == "NONE"));
    if empty {
        json!(
            blank
                .as_str()
                .unwrap_or("시나리오 제안 없음 — 세 관점 모두 피함")
        )
    } else {
        Value::Null
    }
}

/// `ui.ai_insight.v1` `data` and files.
#[allow(clippy::too_many_arguments)]
fn insight_model(
    state: &AppState,
    root: &Path,
    market: &'static str,
    symbol: &str,
    grammar: Result<(), String>,
    answer: Option<&str>,
    now: i64,
) -> Result<(Value, Vec<SourceFile>), String> {
    let conn = queue::open(root, false)?;
    let (latest, position) = match &conn {
        Some(c) => queue::latest(c, Kind::Insight, market, symbol)?,
        None => (None, None),
    };
    let ask = match (&conn, &latest) {
        (Some(c), Some(r)) => queue::insight_ask(c, &r.request_id)?,
        _ => queue::InsightAsk::default(),
    };
    let worker = match &conn {
        Some(c) => queue::worker(c)?,
        None => None,
    };
    let stored = match &conn {
        Some(c) => queue::shown_insight(c, market, symbol)?,
        None => None,
    };
    let config = ReportConfig::load(root).ok();
    let blank = grammar.err();
    let request = latest.as_ref().map(|r| {
        let mut v = request_value(r, position);
        v["again"] = json!(ask.again);
        v["facts_count"] = json!(ask.facts_count);
        v
    });
    let insight = stored
        .as_ref()
        .map(|row| insight_value(row, standing(state.store.runtime_config(), row, now)));
    let data = json!({
        "market": market,
        "symbol": symbol,
        "requestable": blank.is_none(),
        "blank_reason": blank,
        "csrf_token": state.commands.token().to_string(),
        "engine": engine_value(worker.as_ref()),
        "budget": budget_value(conn.as_ref(), config.as_ref(), worker.as_ref(), now),
        "request": request,
        "worker": worker_value(worker.as_ref(), now),
        "insight": insight,
        "insight_blank_reason": stored.is_none().then_some("이 종목의 AI 인사이트가 아직 없음"),
        "answer": answer,
    });
    let queue_file = SourceFile {
        name: "report_requests",
        path: DB_FILE.to_string(),
        mtime: None,
        status: if conn.is_some() {
            SourceStatus::Ok
        } else {
            SourceStatus::Missing
        },
        blank_reason: conn
            .is_none()
            .then(|| "AI 요청 대기열 없음 — 아직 요청이 없음".to_string()),
    };
    Ok((data, vec![queue_file]))
}

async fn insight_reply(
    state: AppState,
    market: &'static str,
    symbol: String,
    grammar: Result<(), String>,
    answer: Option<&'static str>,
    status: StatusCode,
    headers: &HeaderMap,
) -> Response {
    let reading = state.clone();
    let built = super::blocking::reads()
        .run("ai_insight", move || {
            let now = now_us();
            let root = reading.company_reports.root.clone();
            insight_model(&reading, &root, market, &symbol, grammar, answer, now).map(
                |(data, files)| {
                    Published::build_kind(
                        SOURCE_KIND,
                        INSIGHT_MODEL,
                        &data,
                        &files,
                        now,
                        String::new(),
                        Effort::Dynamic,
                    )
                },
            )
        })
        .await;
    match built {
        Ok(Ok(published)) => {
            let mut response = no_store(respond(&published, headers));
            if response.status() == StatusCode::OK {
                *response.status_mut() = status;
            }
            response
        }
        Ok(Err(message)) => {
            let mut response = json_error(
                StatusCode::SERVICE_UNAVAILABLE,
                "AI_INSIGHT_RETRY",
                &message,
            );
            response
                .headers_mut()
                .insert(header::RETRY_AFTER, HeaderValue::from_static("1"));
            response
        }
        Err(denied) => denied.response(),
    }
}

async fn insight_status_route(
    State(state): State<AppState>,
    headers: HeaderMap,
    query: QueryPairs,
) -> Response {
    let Ok(Query(pairs)) = query else {
        return json_error(
            StatusCode::BAD_REQUEST,
            "INVALID_QUERY",
            "query string is not form-encoded",
        );
    };
    let inst = match analysis::instrument(
        analysis::last(&pairs, "market"),
        analysis::last(&pairs, "symbol"),
    ) {
        Ok(inst) => inst,
        Err(super::runtime::Refused::Invalid(code, message)) => {
            return json_error(StatusCode::UNPROCESSABLE_ENTITY, code, &message);
        }
        Err(_) => {
            return json_error(
                StatusCode::UNPROCESSABLE_ENTITY,
                "INVALID_SYMBOL",
                "market·symbol 이 맞지 않음",
            );
        }
    };
    let (symbol, grammar) = match requestable(inst.market, &inst.symbol) {
        Ok((_, symbol)) => (symbol, Ok(())),
        Err(why) => (inst.symbol.clone(), Err(why)),
    };
    insight_reply(
        state,
        inst.market,
        symbol,
        grammar,
        None,
        StatusCode::OK,
        &headers,
    )
    .await
}

/// The insight's POST body: `again` = [다시 분석] (a fresh call even when an insight of the same
/// key is stored).
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct InsightBody {
    market: String,
    symbol: String,
    #[serde(default)]
    again: bool,
}

async fn insight_post_route(State(state): State<AppState>, request: Request) -> Response {
    let (parts, body) = request.into_parts();
    let headers = parts.headers;
    if let Err(refused) = check_headers(&state.commands, &headers) {
        return refused.response();
    }
    if let Err(refused) = state.company_reports.rate() {
        let mut response = refused.response();
        response
            .headers_mut()
            .insert(header::RETRY_AFTER, HeaderValue::from_static("60"));
        return response;
    }
    let Ok(bytes) = axum::body::to_bytes(body, BODY_MAX).await else {
        return Refused(
            StatusCode::PAYLOAD_TOO_LARGE,
            "BODY_TOO_LARGE",
            format!("본문은 {BODY_MAX}바이트까지"),
        )
        .response();
    };
    let body: InsightBody = match serde_json::from_slice(&bytes) {
        Ok(body) => body,
        Err(error) => {
            return json_error(
                StatusCode::UNPROCESSABLE_ENTITY,
                "INVALID_BODY",
                &format!("본문은 {{market, symbol, again}} 만 — {error}"),
            );
        }
    };
    let (market, symbol) = match requestable(&body.market, &body.symbol) {
        Ok(found) => found,
        Err(why) => {
            return json_error(StatusCode::UNPROCESSABLE_ENTITY, "INVALID_SYMBOL", &why);
        }
    };
    let reports = Arc::clone(&state.company_reports);
    let asked = symbol.clone();
    let again = body.again;
    let decided = super::blocking::writes()
        .run("ai_insight_submit", move || {
            reports.submit(Kind::Insight, market, &asked, again)
        })
        .await;
    let (outcome, status) = match decided {
        Ok(Ok("CREATED")) => ("CREATED", StatusCode::ACCEPTED),
        Ok(Ok(_)) => ("MERGED", StatusCode::OK),
        Ok(Err(refused)) => return refused.response(),
        Err(denied) => return denied.response(),
    };
    insight_reply(
        state,
        market,
        symbol,
        Ok(()),
        Some(outcome),
        status,
        &headers,
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_worker_that_never_ran_says_so() {
        let engine = engine_value(None);
        assert_eq!(engine["status"], "UNKNOWN_YET");
        assert_eq!(engine["cause"]["code"], "REPORT_WORKER_NEVER_RAN");
        assert_eq!(worker_value(None, 0)["silent"], true);
        let budget = budget_value(None, None, None, 0);
        assert_eq!(budget["status"], "UNKNOWN_YET");
        assert!(budget["monthly_cap_usd_blank_reason"].is_string());
        let row = queue::WorkerRow {
            checked_at_us: 1_000_000_000,
            pid: 1,
            engine_status: "NOT_CONFIGURED".into(),
            engine_cause: Some("REPORT_ENGINE_NOT_CONFIGURED: env/llm.env 없음".into()),
            model: Some("claude-opus-5-5".into()),
            current_request_id: None,
            rss_mb: Some(80.0),
            request_cap_usd: Some(10.0),
            monthly_cap_usd: Some(200.0),
            price_revision: Some("p".into()),
        };
        let engine = engine_value(Some(&row));
        assert_eq!(engine["cause"]["code"], "REPORT_ENGINE_NOT_CONFIGURED");
        assert_eq!(engine["cause"]["detail"], "env/llm.env 없음");
        assert_eq!(
            worker_value(Some(&row), 1_000_000_000 + 121 * SECOND_US)["silent"],
            true
        );
        assert_eq!(
            budget_value(None, None, Some(&row), 0)["remaining_usd"],
            200.0
        );
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let config = ReportConfig::load(&root).unwrap();
        let from_file = budget_value(None, Some(&config), None, 0);
        assert_eq!(from_file["monthly_cap_usd"], 200.0);
        assert_eq!(from_file["request_cap_usd"], 10.0);
        assert_eq!(from_file["status"], "OK");
    }

    fn stored_insight() -> queue::InsightRow {
        let line = |text: &str, ids: &[&str]| json!({"text": text, "evidence": ids});
        let pick =
            |level: &str, why: &str| json!({"level": level, "reason": line(why, &["TRD-E"])});
        queue::InsightRow {
            request_id: "desk-insight-kr-005930-x".into(),
            market: "KR".into(),
            symbol: "005930".into(),
            setup: "PB_PULL".into(),
            scenario_id: "SCN:1".into(),
            scenario_rev: 2,
            session: Some("2026-11-02".into()),
            facts_hash: "h".into(),
            model: "claude-opus-5-5".into(),
            prompt_revision: "ai-insight.x".into(),
            created_at_us: 1_761_955_200_000_000,
            answer: json!({
                "schema": "ai_insight.v1",
                "insight": {
                    "verdict_now": "WAIT", "confidence": "MEDIUM",
                    "headline": [line("진입가는 100원이다.", &["TRD-E"])],
                    "views": [
                        {"horizon": "INTRADAY", "stance": "AVOID", "sentences": [line("오늘은 피한다.", &["TRD-E"])],
                         "entry": "NONE", "stop": "NONE", "target": "NONE"},
                        {"horizon": "SWING", "stance": "WAIT", "sentences": [line("지지를 본다.", &["TRD-E"])],
                         "entry": "L03", "stop": "L05", "target": "L01"},
                        {"horizon": "POSITION", "stance": "SPLIT_BUY", "sentences": [line("나눠 산다.", &["TRD-E"])],
                         "entry": "L03", "stop": "L05", "target": "L02"}
                    ],
                    "scenario_proposal": {"horizon": "SWING", "entry": pick("L03", "지지 위다."),
                        "invalidation": {"level": "NONE", "reason": line("", &[])},
                        "stop": pick("L05", "구조 아래다."), "target1": pick("L01", "고점이다."),
                        "target2": {"level": "NONE", "reason": line("", &[])}},
                    "bear_case": [line("지지가 깨지면 틀린다.", &["TRD-E"])],
                    "event_risk": [],
                    "watch_conditions": [line("거래량을 본다.", &["TRD-E", "GONE-1"])],
                    "bot_view": [line("봇은 눌림 매수로 본다.", &["TRD-E"])],
                    "agreement": "PARTIAL",
                    "agreement_note": line("", &[])
                },
                "menu": [
                    {"id": "L01", "kind": "RESISTANCE_BAND", "label": "저항 구간 120–125 (상태 ACTIVE)", "price": 120.0, "band": [120.0, 125.0]},
                    {"id": "L02", "kind": "SWING_HIGH", "label": "가까운 스윙 고점", "price": 110.0, "band": null},
                    {"id": "L03", "kind": "SETUP_ENTRY", "label": "셋업 기본 진입가 E", "price": 100.0, "band": null},
                    {"id": "L05", "kind": "ATR_MULTIPLE", "label": "진입가 − 1.5 ATR", "price": 92.0, "band": null}
                ],
                "adjust_check": {"rule": "r", "valid": false, "changed": ["targets"],
                    "failures": ["STOP_WIDTH: 손절폭 13.00% > 12%"], "rr1": 2.5, "risk_pct": 8.0,
                    "before": {}, "after": {}, "x_room_atr": null},
                "adjust_check_blank": null,
                "path": {"closes": [["2026-10-30", 101.0], ["2026-10-31", 99.0]], "atr": 4.0},
                "basis": {"candidate": true, "session": "2026-11-02", "setup": "PB_PULL",
                          "setup_name": "눌림 매수 — 지지 띠에서 분할", "stock_grade": "S", "card_grade": "A"},
                "head": "h", "facts_count": 152, "missing_inputs": ["chart: x"]
            }),
            check: json!({}),
            cited: json!([{"id": "TRD-E", "input": "trade", "label": "시나리오 진입가 E", "value": 100.0,
                           "unit": "KRW", "decimals": 0, "display": "100원", "grade": "A",
                           "source": "러너 시나리오 (factory v2)", "available_at": "2026-11-01T00:00:00Z"}]),
            cost_usd: 0.31,
        }
    }

    /// The route's answer: sentences with their facts by name, value, source and as-of (no id
    /// anywhere), levels as price and words, each view's reward-risk from the prices, the proposal
    /// with its check, the path and the basis with whether it still stands.
    #[test]
    fn an_insight_is_shown_with_facts_levels_and_its_standing() {
        let standing = json!({"current": false, "reason": "분석 뒤 셋업·시나리오가 바뀜"});
        let v = insight_value(&stored_insight(), standing);
        assert_eq!(v["verdict_now"], "WAIT");
        assert_eq!(v["headline"][0]["text"], "진입가는 100원이다.");
        let fact = &v["headline"][0]["facts"][0];
        assert_eq!(fact["label"], "시나리오 진입가 E");
        assert_eq!(fact["value"], "100원");
        assert_eq!(fact["source"], "러너 시나리오");
        assert!(fact.get("id").is_none());
        // A cited id the store does not hold is counted, not shown.
        assert_eq!(v["watch_conditions"][0]["facts_unresolved"], 1);
        let swing = &v["views"][1];
        assert_eq!(swing["entry"]["price"], "100");
        assert_eq!(swing["entry"]["words"], "셋업 진입가");
        assert_eq!(swing["target"]["band"], json!(["120", "125"]));
        // (120 − 100) ÷ (100 − 92) = 2.5.
        assert_eq!(swing["reward_risk"], 2.5);
        assert_eq!(v["views"][0]["entry"], Value::Null);
        assert_eq!(v["views"][0]["reward_risk"], Value::Null);
        let scenario = &v["scenario"];
        let slots: Vec<&str> = scenario["levels"]
            .as_array()
            .unwrap()
            .iter()
            .map(|l| l["slot"].as_str().unwrap())
            .collect();
        assert_eq!(slots, vec!["entry", "stop", "target1"]);
        assert_eq!(scenario["reward_risk"], 2.5);
        assert_eq!(scenario["check"]["valid"], false);
        assert_eq!(scenario["check"]["failures"][0]["code"], "STOP_WIDTH");
        assert_eq!(v["scenario_blank_reason"], Value::Null);
        assert_eq!(v["agreement_note"], Value::Null);
        assert_eq!(v["path"]["closes"][1][1], 99.0);
        assert_eq!(v["basis"]["current"], false);
        assert_eq!(v["basis"]["stock_grade"], "S");
        assert_eq!(v["facts_count"], 152);
        assert_eq!(v["missing_inputs"], 1);
        fn no_id(v: &Value) -> bool {
            match v {
                Value::Object(map) => !map.contains_key("id") && map.values().all(no_id),
                Value::Array(items) => items.iter().all(no_id),
                _ => true,
            }
        }
        assert!(no_id(&v), "{v:#}");
        // A name with no proposal says why.
        let mut empty = stored_insight();
        empty.answer["insight"]["scenario_proposal"] = json!({"horizon": "SWING",
            "entry": {"level": "NONE"}, "invalidation": {"level": "NONE"}, "stop": {"level": "NONE"},
            "target1": {"level": "NONE"}, "target2": {"level": "NONE"}});
        empty.answer["adjust_check"] = Value::Null;
        let v = insight_value(&empty, json!({"current": true, "reason": null}));
        assert_eq!(v["scenario"], Value::Null);
        assert!(v["scenario_blank_reason"].is_string());
    }

    #[test]
    fn a_name_insight_stands_for_its_session_only() {
        use stock_domain::market::MarketId;
        const H: i64 = 3_600_000_000;
        // 2026-11-02 10:00 KST = 01:00 UTC; 15:00 KST the same session; 17:30 KST after its close,
        // the same day; 2026-11-03 09:00 KST the next.
        let written = 1_793_581_200_000_000;
        let kr = MarketId::Kr;
        for (now, current) in [
            (written + 5 * H, true),
            (written + 7 * H + H / 2, true),
            (written + 14 * H - H / 6, true),
            (written + 14 * H + H / 6, false),
            (written + 23 * H, false),
        ] {
            assert_eq!(
                name_insight_standing(kr, written, now)["current"],
                current,
                "at {now}"
            );
        }
        // Written 2026-11-02 20:00 KST, after the close: for 11-03 — it stands the next morning and
        // after that day's close, and lapses at the next midnight.
        let evening = written + 10 * H;
        assert_eq!(name_insight_standing(kr, evening, evening)["current"], true);
        assert_eq!(
            name_insight_standing(kr, evening, evening + 13 * H)["current"],
            true
        );
        assert_eq!(
            name_insight_standing(kr, evening, evening + 20 * H)["current"],
            true
        );
        assert_eq!(
            name_insight_standing(kr, evening, evening + 28 * H + H / 6)["current"],
            false
        );
        let stale = name_insight_standing(kr, written, written + 23 * H);
        assert_eq!(stale["current"], false);
        assert!(
            stale["reason"]
                .as_str()
                .is_some_and(|r| r.contains("장이 한 번 지남"))
        );
    }

    #[test]
    fn an_insight_without_the_runner_state_does_not_claim_it_stands() {
        let s = standing(&RuntimeConfig::default(), &stored_insight(), 1);
        assert_eq!(s["current"], Value::Null);
        assert!(s["reason"].as_str().unwrap().contains("러너 상태"));
        assert_eq!(reward_risk(Some(100.0), Some(100.0), Some(120.0)), None);
        assert_eq!(level_words("MA60", "60일 이동평균"), "60일선");
        assert_eq!(level_words("ATR_MULTIPLE", "종가 − 2 ATR"), "종가 − 2 ATR");
    }
}
