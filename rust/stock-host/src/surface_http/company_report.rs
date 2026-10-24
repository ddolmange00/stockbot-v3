//! 종목분석 '분석' 탭 — the company report (`plan/impl/COMPANY-REPORT.md` §6).
//!
//! | route | answer |
//! |---|---|
//! | `GET /api/v1/instrument/report?market=&symbol=[&report_id=]` | `ui.company_report.v1`: the engine's state and today's budget (from the worker's row and the usage ledger), the instrument's latest request (its stage, place in line, failure cause), the stored report (sections, tables, evidence, check, usage, whether it can be refreshed) and its earlier revisions |
//! | `POST /api/v1/instrument/report` `{market, symbol}` | the same model after the request: `202` a new request (`CREATED`), `200` the active one (`MERGED`) |
//! | `GET /api/v1/instrument/opinion?market=&symbol=` | `ui.entry_opinion.v1` (FIX-1025 E15): the engine's state, the month's budget, the instrument's latest entry opinion request and the newest opinion stored (`report::opinion`) |
//! | `POST /api/v1/instrument/opinion` `{market, symbol}` | the same model after queueing an opinion: `202` / `200` as the report's; `429` with the month's spend and what is left when the month's cap is reached |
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
use std::collections::VecDeque;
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
use super::server::{AppState, json_error, respond};
use crate::legacy_import::SourceStatus;
use crate::report::config::ReportConfig;
use crate::report::queue::{self, DB_FILE, Enqueued, Kind};

/// `ui.company_report.v1`.
pub const MODEL: &str = "ui.company_report.v1";
/// `ui.company_report_data.v1` (G15).
pub const DATA_MODEL: &str = "ui.company_report_data.v1";
/// `ui.entry_opinion.v1` (FIX-1025 E15).
pub const OPINION_MODEL: &str = "ui.entry_opinion.v1";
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
        match queue::enqueue(&mut conn, kind, market, symbol, now).map_err(unavailable)? {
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
            "/api/v1/instrument/opinion",
            get(opinion_status_route).post(opinion_post_route),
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
            reports.submit(Kind::CompanyReport, market, &asked)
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

// ── the entry opinion (FIX-1025 E15) ────────────────────────────────────────

/// The stored opinion as the desk shows it.
fn opinion_value(opinion: &queue::Opinion) -> Value {
    let answer: Value = serde_json::from_str(&opinion.answer).unwrap_or(Value::Null);
    json!({
        "request_id": opinion.request_id,
        "verdict": answer.get("verdict").cloned().unwrap_or(Value::Null),
        "headline": answer.get("headline").cloned().unwrap_or(Value::Null),
        "reasons": answer.get("reasons").cloned().unwrap_or_else(|| json!([])),
        "cautions": answer.get("cautions").cloned().unwrap_or_else(|| json!([])),
        "created_at": us_text(Some(opinion.created_at_us)),
        "facts_as_of": opinion.facts_as_of,
        "model": opinion.model,
        "cost_usd": opinion.cost_usd,
    })
}

/// `ui.entry_opinion.v1` `data` and files.
fn opinion_model(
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
        Some(c) => queue::latest(c, Kind::EntryOpinion, market, symbol)?,
        None => (None, None),
    };
    let worker = match &conn {
        Some(c) => queue::worker(c)?,
        None => None,
    };
    let stored = match &conn {
        Some(c) => queue::latest_opinion(c, market, symbol)?,
        None => None,
    };
    let config = ReportConfig::load(root).ok();
    let blank = grammar.err();
    let opinion_why = stored.is_none().then_some(
        "이 종목의 AI 진입 조언이 아직 없음 — 누르면 작성기가 셋업·시나리오·수치를 읽고 씀",
    );
    let data = json!({
        "market": market,
        "symbol": symbol,
        "requestable": blank.is_none(),
        "blank_reason": blank,
        "csrf_token": state.commands.token().to_string(),
        "engine": engine_value(worker.as_ref()),
        "budget": budget_value(conn.as_ref(), config.as_ref(), worker.as_ref(), now),
        "request": latest.as_ref().map(|r| request_value(r, position)),
        "worker": worker_value(worker.as_ref(), now),
        "opinion": stored.as_ref().map(opinion_value),
        "opinion_blank_reason": opinion_why,
        "answer": answer,
        "advice_only": "AI 의견 — 정민님이 읽는 조언이며 자동매매의 선정·진입·수량 입력이 아님",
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

async fn opinion_reply(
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
        .run("entry_opinion", move || {
            let now = now_us();
            let root = reading.company_reports.root.clone();
            opinion_model(&reading, &root, market, &symbol, grammar, answer, now).map(
                |(data, files)| {
                    Published::build_kind(
                        SOURCE_KIND,
                        OPINION_MODEL,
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
                "ENTRY_OPINION_RETRY",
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

async fn opinion_status_route(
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
    opinion_reply(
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

async fn opinion_post_route(State(state): State<AppState>, request: Request) -> Response {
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
        .run("entry_opinion_submit", move || {
            reports.submit(Kind::EntryOpinion, market, &asked)
        })
        .await;
    let (outcome, status) = match decided {
        Ok(Ok("CREATED")) => ("CREATED", StatusCode::ACCEPTED),
        Ok(Ok(_)) => ("MERGED", StatusCode::OK),
        Ok(Err(refused)) => return refused.response(),
        Err(denied) => return denied.response(),
    };
    opinion_reply(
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
}
