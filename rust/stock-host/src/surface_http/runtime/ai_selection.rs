//! `ui.ai_selection.v1` — `GET /api/v1/ai/selection?market=KR|US[&session=YYYY-MM-DD]` — and
//! `ui.ai_selection_detail.v1` — `GET /api/v1/ai/selection/detail?market=&symbol=&setup=[&session=]`
//! (`plan/DESK-1101.md` §5-4, `plan/impl/DESK-1101-RUN.md` P2-2): the desk's 자동매매 › 후보 page — the
//! session's candidates with the AI final selection beside each (최종 후보 · 관심 · 제외 · 관찰), and one
//! candidate's review in full. Read on request, every source read-only.
//!
//! | what | source |
//! |---|---|
//! | the session | `session=`, else the earliest session from the market's local today on that has candidate rows ([`candidates::next_session`] — the batch's own default) |
//! | the rows | every `(symbol, setup)` of the session as the AI batch reads them ([`candidates::read`]: `candidate_day` A/B with a scenario, the strategies of one setup one row, the stock grade the row's own or the grade-fill record's) |
//! | the AI verdict and its group | the runner's file of the session (`data/state/ai_selection/<M>-<session>.json`, [`AiSelectionFile`]) read at the request instant through the runner's own rule ([`admission`]): `FINAL` → 최종 후보 (its rank), `WATCH` → 관심, `REJECT` → 제외 — the PM pass's demotions included, which the stored review does not carry; no verdict → 관찰 with why: the stock grade is not S · A (never reviewed), the review is running, there is no file, the setup is not in it, or the review failed (the missing row's cause) — each but the first and the running one traded by the rule (`AI_FALLBACK_RULE`) |
//! | the run | the batch's store (`data/state/ai_selection.sqlite`, opened read-only — the desk never creates it): the newest finished run of the session (status, start, end, its counts) and a newer one still running; the session's market read (regime, summary, the five readings — direction · sentiment · risk perception · flows · volatility expectation — the favoured and disfavoured setups by name, key risks; every sentence with the facts it cites) |
//! | a row's list line and its review | the stored review the file's row names (`review_id`): `one_line` in the list; every sentence list, the event risks, the agreement and the scenario adjustment in the detail, each sentence with the facts it cites as the review stored them (`cited_json`: name, value, source, as-of — never the fact's id) |
//! | the runner state | the candidate's record (`candidate_record` of the scenario's candidate, read-only through the §16 opener): candidate state, entry state, terminal reason; the planner's gate preview from the day row |
//! | entry `E` · current price | the scenario's `E`; the desk's mark ([`Book`]: the live quote, the sweep, the held print, else the last completed daily close, dated) and the distance in bp of the mark floored (the runner's `LEVEL_MINUS_MARK_BP_OF_MARK`) |
//!
//! The detail adds the scenario before and after the AI: the current scenario's `E` · `X` · `H` · target ·
//! ladder, and each AI pick resolved to its price and its level through the menu the review stored
//! (`KEEP` = the scenario's own); the runner trades the scenario's own numbers (stage 1 — the AI's
//! picks are shown, not applied). The three grades with their reasons: the AI's (confidence, agreement
//! with the bot), the stock grade's basis (score, coverage, the items it could not read), the setup card's
//! score and its measures.
//!
//! Nothing here is a judgement: the verdicts, ranks and sentences are the batch's, the grades and scores
//! the runner's. A blank says why (AGENTS §3): no run, a store or a file that does not read, a review the
//! store does not hold.

use std::collections::BTreeMap;
use std::path::Path;

use axum::Router;
use axum::extract::rejection::QueryRejection;
use axum::extract::{Query, State};
use axum::http::HeaderMap;
use axum::response::Response;
use axum::routing::get;
use chrono::NaiveDate;
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};
use stock_domain::market::MarketId;
use stock_strategy::playbook::ai_selection::{
    AI_NO_FILE, AiAdmission, AiFinalGrade, AiSelectionFile, admission,
};

use super::display::{Book, Display};
use super::read::InstrumentMap;
use super::{
    Answer, NANOS_PER_MICRO, Opened, Refused, RuntimeConfig, SOURCE_KIND, at_ns, check_market,
    named, open_all, sql_refused,
};
use crate::composition::valuation::decimal;
use crate::legacy_import::SourceStatus;
use crate::report::select::candidates::{self, Candidate};
use crate::report::select::config::SelectConfig;
use crate::report::select::{facts, store};
use crate::surface_http::analysis::{InstrumentReads, last, read_model};
use crate::surface_http::blank;
use crate::surface_http::briefing::NameIndex;
use crate::surface_http::envelope::SourceFile;
use crate::surface_http::server::AppState;

/// `ui.ai_selection.v1`.
pub const AI_SELECTION: &str = "ui.ai_selection.v1";
/// `ui.ai_selection_detail.v1`.
pub const AI_SELECTION_DETAIL: &str = "ui.ai_selection_detail.v1";

/// The groups, in the order the rows come.
pub const GROUPS: [&str; 4] = ["FINAL", "WATCH", "REJECT", "OBSERVE"];

/// The sentence lists of a review the detail carries, in the review's order.
pub const SECTIONS: [&str; 7] = [
    "bot_view",
    "thesis",
    "catalysts",
    "strengths",
    "bear_case",
    "invalidation",
    "watch",
];

/// Why a row has no verdict: the stock grade is not S · A.
pub const STOCK_GRADE_NOT_SA: &str = "STOCK_GRADE_NOT_SA";
/// Why a row has no verdict: no stock grade.
pub const STOCK_GRADE_UNGRADED: &str = "STOCK_GRADE_UNGRADED";
/// Why a row has no verdict: the session's review is running.
pub const AI_RUNNING: &str = "AI_RUNNING";
/// Why a row has no verdict: the runner's file does not read.
pub const AI_FILE_UNREADABLE: &str = "AI_FILE_UNREADABLE";

/// A run still `RUNNING` this long after its start is taken as stopped, not running: the batch
/// writes no end when it dies, and a run is bounded well within it (each call
/// `call_timeout_s`, `parallel_calls` at once, a session's deadline).
pub const RUN_STALLED_AFTER_US: i64 = 3 * 3_600 * 1_000_000;

type QueryPairs = Result<Query<Vec<(String, String)>>, QueryRejection>;

async fn list_route(
    State(state): State<AppState>,
    query: QueryPairs,
    headers: HeaderMap,
) -> Response {
    read_model(
        state,
        query,
        headers,
        SOURCE_KIND,
        AI_SELECTION,
        |store, pairs, now_us| {
            read(
                store.repo_root(),
                store.runtime_config(),
                &store.names(),
                last(pairs, "market"),
                last(pairs, "session"),
                now_us,
                Some(store.instrument()),
            )
        },
    )
    .await
}

async fn detail_route(
    State(state): State<AppState>,
    query: QueryPairs,
    headers: HeaderMap,
) -> Response {
    read_model(
        state,
        query,
        headers,
        SOURCE_KIND,
        AI_SELECTION_DETAIL,
        |store, pairs, now_us| {
            detail(
                store.repo_root(),
                store.runtime_config(),
                &store.names(),
                Key {
                    market: last(pairs, "market"),
                    symbol: last(pairs, "symbol"),
                    setup: last(pairs, "setup"),
                    session: last(pairs, "session"),
                },
                now_us,
                Some(store.instrument()),
            )
        },
    )
    .await
}

/// The routes, merged into the server's router.
pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/v1/ai/selection", get(list_route))
        .route("/api/v1/ai/selection/detail", get(detail_route))
}

// ── the session ─────────────────────────────────────────────────────────────

fn market_of(market: &str) -> MarketId {
    if market == "US" {
        MarketId::Us
    } else {
        MarketId::Kr
    }
}

/// The session asked for, or the batch's default; `Ok(Err(why))` = no session has rows.
fn session_of(
    config: &RuntimeConfig,
    market: &'static str,
    session: Option<&str>,
    now_ns: i64,
) -> Result<Result<(NaiveDate, &'static str), String>, Refused> {
    if let Some(text) = session {
        return NaiveDate::parse_from_str(text, "%Y-%m-%d")
            .map(|day| Ok((day, "REQUESTED")))
            .map_err(|_| {
                Refused::Invalid(
                    "INVALID_SESSION",
                    "session 은 YYYY-MM-DD(시장 현지 날짜)".into(),
                )
            });
    }
    // The batch's own floor: today's session until it is over, else the next one.
    let today = candidates::session_floor(market_of(market), now_ns / 1_000);
    match candidates::next_session(config, market_of(market), today) {
        Ok(day) => Ok(Ok((day, "NEXT_WITH_ROWS"))),
        Err(why) if why.starts_with("AI_NO_SESSION") => Ok(Err(why)),
        Err(why) => Err(Refused::Unavailable(why)),
    }
}

// ── the AI side ─────────────────────────────────────────────────────────────

/// What the batch left for one market-session: its store, the runner's file, the runs.
struct AiSide {
    store: Option<Connection>,
    store_why: Option<String>,
    file: Option<AiSelectionFile>,
    /// The file is there but does not read (else: there is none).
    file_unreadable: bool,
    runs: Vec<store::RunRow>,
    files: Vec<SourceFile>,
    now_us: i64,
}

impl AiSide {
    fn read(root: &Path, market: &str, session: &str, now_us: i64) -> AiSide {
        let store_path = root.join(store::DB_FILE);
        let (db, store_why, store_status) = match store::open_read(&store_path) {
            Ok(Some(conn)) => (Some(conn), None, SourceStatus::Ok),
            Ok(None) => (
                None,
                Some(
                    "AI 선정 저장소 없음 — 이 컴퓨터에서 AI 선정 배치가 아직 돈 적 없음".to_owned(),
                ),
                SourceStatus::Missing,
            ),
            Err(why) => (None, Some(why), SourceStatus::Unreadable),
        };
        let runs = db
            .as_ref()
            .map(|conn| store::runs(conn, market, session).unwrap_or_default())
            .unwrap_or_default();
        let day_path = store::day_path(root, market, session);
        let (file, file_why, file_status) = match store::read_day(&day_path) {
            Ok(Some(file)) => (Some(file), None, SourceStatus::Ok),
            Ok(None) => (
                None,
                Some(format!(
                    "{market} {session} AI 선정 파일 없음 — 이 세션 검수가 아직 끝나지 않음"
                )),
                SourceStatus::Missing,
            ),
            Err(why) => (None, Some(why), SourceStatus::Unreadable),
        };
        let files = vec![
            SourceFile {
                name: "ai_selection_store",
                path: store::DB_FILE.to_owned(),
                mtime: None,
                status: store_status,
                blank_reason: store_why.clone(),
            },
            SourceFile {
                name: "ai_selection_day",
                path: format!("{}/{market}-{session}.json", store::DAY_DIR),
                mtime: None,
                status: file_status,
                blank_reason: file_why.clone(),
            },
        ];
        AiSide {
            store: db,
            store_why,
            file,
            file_unreadable: file_status == SourceStatus::Unreadable,
            runs,
            files,
            now_us,
        }
    }

    /// The newest run that ended.
    fn finished(&self) -> Option<&store::RunRow> {
        self.runs.iter().find(|r| r.status != "RUNNING")
    }

    /// A run newer than the newest that ended, still running ([`RUN_STALLED_AFTER_US`]).
    fn running(&self) -> Option<&store::RunRow> {
        self.newer_running()
            .filter(|r| self.now_us.saturating_sub(r.started_at_us) <= RUN_STALLED_AFTER_US)
    }

    /// A run newer than the newest that ended, `RUNNING` with no end long past its start: stopped.
    fn stalled(&self) -> Option<&store::RunRow> {
        self.newer_running()
            .filter(|r| self.now_us.saturating_sub(r.started_at_us) > RUN_STALLED_AFTER_US)
    }

    fn newer_running(&self) -> Option<&store::RunRow> {
        let after = self.finished().map_or(i64::MIN, |r| r.started_at_us);
        self.runs
            .iter()
            .find(|r| r.status == "RUNNING" && r.started_at_us > after)
    }
}

/// A row's verdict.
#[derive(Clone, Debug, PartialEq)]
enum Verdict {
    /// The file's latest review of the setup at the instant.
    Reviewed {
        grade: AiFinalGrade,
        rank: Option<u32>,
        confidence: &'static str,
        review_id: String,
        decided_at_ns: i64,
    },
    /// No verdict, and why.
    Observe(&'static str),
}

fn verdict(c: &Candidate, ai: &AiSide, now_ns: i64) -> Verdict {
    let fallback = |cause: &str| -> Verdict {
        if !c.reviewed() {
            return Verdict::Observe(if c.stock_grade == "UNGRADED" {
                STOCK_GRADE_UNGRADED
            } else {
                STOCK_GRADE_NOT_SA
            });
        }
        let waiting = matches!(cause, "AI_NO_FILE" | "AI_NOT_REVIEWED");
        if waiting && ai.running().is_some() {
            return Verdict::Observe(AI_RUNNING);
        }
        Verdict::Observe(cause_code(cause))
    };
    let Some(file) = &ai.file else {
        return fallback(if ai.file_unreadable {
            AI_FILE_UNREADABLE
        } else {
            AI_NO_FILE
        });
    };
    let reading = file.reading(&c.symbol, now_ns);
    match admission(Some(&reading), &c.setup) {
        AiAdmission::Fallback { cause } => fallback(&cause),
        AiAdmission::Final { .. } | AiAdmission::NotFinal { .. } => {
            match reading.reviews.get(&c.setup) {
                Some(row) => Verdict::Reviewed {
                    grade: row.final_grade,
                    rank: row.rank,
                    confidence: row.confidence.code(),
                    review_id: row.review_id.clone(),
                    decided_at_ns: row.decided_at_ns,
                },
                None => fallback(AI_NO_FILE),
            }
        }
    }
}

/// The closed cause codes the desk names (a missing row's cause, the runner's fallbacks).
fn cause_code(cause: &str) -> &'static str {
    match cause {
        "AI_TIMEOUT" => "AI_TIMEOUT",
        "AI_CHECK_FAILED" => "AI_CHECK_FAILED",
        "AI_BUDGET_EXHAUSTED" => "AI_BUDGET_EXHAUSTED",
        "AI_REFUSED" => "AI_REFUSED",
        "AI_API_ERROR" => "AI_API_ERROR",
        "AI_NOT_CONFIGURED" => "AI_NOT_CONFIGURED",
        "AI_BUNDLE_FAILED" => "AI_BUNDLE_FAILED",
        "AI_NOT_REVIEWED" => "AI_NOT_REVIEWED",
        "AI_FILE_UNREADABLE" => AI_FILE_UNREADABLE,
        _ => AI_NO_FILE,
    }
}

/// Why a row is in 관찰, in words (module doc).
fn observe_words(code: &str, c: &Candidate) -> String {
    let rule = " — 규칙대로 진행";
    match code {
        STOCK_GRADE_NOT_SA => format!("종목 등급 {} — AI 검수는 S·A 종목만", c.stock_grade),
        STOCK_GRADE_UNGRADED => {
            if c.stock_grade_basis["from"] == "NONE" {
                "종목 등급 기록 없음 — AI 검수 대상 아님".to_owned()
            } else {
                "종목 등급을 매기지 못함 — AI 검수 대상 아님".to_owned()
            }
        }
        AI_RUNNING => "AI 검수 중".to_owned(),
        "AI_TIMEOUT" => format!("AI 검수 시간 초과{rule}"),
        "AI_CHECK_FAILED" => format!("AI 답이 검사를 통과하지 못함{rule}"),
        "AI_BUDGET_EXHAUSTED" => format!("AI 비용 한도에 닿음{rule}"),
        "AI_REFUSED" => format!("AI 가 답을 거절함{rule}"),
        "AI_API_ERROR" => format!("AI 호출 오류{rule}"),
        "AI_NOT_CONFIGURED" => format!("AI 호출 설정 없음{rule}"),
        "AI_BUNDLE_FAILED" => format!("AI 에 줄 자료를 만들지 못함{rule}"),
        "AI_NOT_REVIEWED" => format!("이 셋업은 AI 검수 기록 없음{rule}"),
        AI_FILE_UNREADABLE => format!("AI 선정 파일을 읽지 못함{rule}"),
        _ => format!("이 세션 AI 검수 결과 없음{rule}"),
    }
}

// ── one row ─────────────────────────────────────────────────────────────────

/// A price of the scenario's coordinates (`{raw, scale}`) as a decimal string.
fn coordinate(scenario: &Value, key: &str) -> Option<String> {
    let point = &scenario["coordinates"][key];
    let raw = point["raw"].as_i64()?;
    let scale = u8::try_from(point["scale"].as_u64().unwrap_or(0)).ok()?;
    Some(decimal(i128::from(raw), scale))
}

/// The candidate the scenario belongs to (`candidate_id`, else the scenario id without `SCN:`).
fn candidate_id(scenario: &Value) -> Option<String> {
    scenario["candidate_id"]
        .as_str()
        .map(str::to_owned)
        .or_else(|| {
            scenario["scenario_id"]
                .as_str()
                .and_then(|id| id.strip_prefix("SCN:"))
                .map(str::to_owned)
        })
}

/// The runner's record of one candidate: state, entry state, terminal reason.
type RunnerState = (String, Option<String>, Option<String>);

/// The records of `ids` in the deployments' runtimes (the first that holds each).
fn runner_states(
    opened: &Opened,
    ids: &[String],
) -> Result<BTreeMap<String, RunnerState>, Refused> {
    let mut out = BTreeMap::new();
    for (_, runtime, _) in &opened.deployments {
        let Some(conn) = runtime else { continue };
        let mut stmt = conn
            .prepare(
                "SELECT state, entry_state, terminal_reason FROM candidate_record \
                 WHERE candidate_id = ?1",
            )
            .map_err(sql_refused)?;
        for id in ids {
            if out.contains_key(id) {
                continue;
            }
            let found: Option<RunnerState> = stmt
                .query_row(params![id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
                .optional()
                .map_err(sql_refused)?;
            if let Some(found) = found {
                out.insert(id.clone(), found);
            }
        }
    }
    Ok(out)
}

/// `(level − mark) × 10,000 ÷ mark` floored, the runner's distance.
fn distance_bp(level: Option<&str>, current: &Value) -> Option<i64> {
    super::scenario_board::bp_of_mark(level?, current["price"].as_str()?)
}

/// What every row of one read shares.
struct Ctx<'a> {
    market: &'static str,
    ai: &'a AiSide,
    states: &'a BTreeMap<String, RunnerState>,
    instruments: &'a InstrumentMap,
    names: &'a NameIndex,
    marks: Display<'a>,
    one_lines: &'a BTreeMap<String, String>,
}

/// The stock grade's source word (`ROW` · `RECORD` · `NONE`) and the record's day.
fn grade_from(c: &Candidate) -> (&'static str, Option<String>) {
    match c.stock_grade_basis["from"].as_str().unwrap_or("NONE") {
        "ROW" => ("ROW", None),
        from if from.starts_with("RECORD") => {
            ("RECORD", from.strip_prefix("RECORD ").map(str::to_owned))
        }
        _ => ("NONE", None),
    }
}

/// One list row (module doc) of `c` with its verdict `v`.
fn row(c: &Candidate, v: Verdict, ctx: &Ctx<'_>) -> (Value, Verdict) {
    let symbol = ctx
        .instruments
        .symbol(&c.symbol)
        .map(str::to_owned)
        .or_else(|| (!ctx.instruments.configured()).then(|| c.symbol.clone()));
    let (name, name_why) = named(ctx.names, Some(ctx.market), symbol.as_deref());
    let entry = coordinate(&c.scenario, "entry");
    let current = ctx.marks.mark(&c.symbol);
    let distance = distance_bp(entry.as_deref(), &current);
    let candidate = candidate_id(&c.scenario);
    let state = candidate
        .as_ref()
        .and_then(|id| ctx.states.get(id).cloned());
    let (from, record_day) = grade_from(c);
    let (group, ai, observe) = match &v {
        Verdict::Reviewed {
            grade,
            rank,
            confidence,
            review_id,
            decided_at_ns,
        } => (
            grade.code(),
            json!({
                "grade": grade.code(),
                "rank": rank,
                "confidence": confidence,
                "decided_at": at_ns(*decided_at_ns),
                "one_line": ctx.one_lines.get(review_id),
            }),
            Value::Null,
        ),
        Verdict::Observe(code) => (
            "OBSERVE",
            Value::Null,
            json!({"code": code, "text": observe_words(code, c)}),
        ),
    };
    let mut out = json!({
        "key": format!("{}|{}", c.symbol, c.setup),
        "instrument_id": c.symbol,
        "symbol": symbol,
        "name": name,
        "setup": c.setup,
        "setup_name": facts::setup_name(&c.setup),
        "candidate_id": candidate,
        "strategies": c.strategies,
        "card_grade": c.card_grade,
        "score_ppm": c.score_ppm,
        "stock_grade": c.stock_grade,
        "stock_grade_from": from,
        "stock_grade_day": record_day,
        "group": group,
        "ai": ai,
        "observe": observe,
        "state": state.as_ref().map(|(state, entry, terminal)| json!({
            "candidate": state, "entry": entry, "terminal": terminal,
        })),
        "gate": c.gate_verdict.as_ref().map(|verdict| json!({
            "verdict": verdict, "codes": c.gate_codes,
        })),
        "entry": entry,
        "current": current,
        "entry_distance_bp": distance,
    });
    let store_why = ctx.ai.store_why.clone();
    blank::reason_nulls(&mut out["ai"], |key| match key {
        "rank" => blank::not_applicable("순위는 최종 후보에만"),
        "one_line" => match &store_why {
            Some(why) => blank::unjudgeable(why.clone(), "AI 선정 저장소", "읽지 못함"),
            None => blank::unjudgeable(
                "AI 선정 저장소에 이 검수의 한 줄이 없음",
                "AI 선정 저장소",
                "값 없음",
            ),
        },
        _ => blank::unjudgeable(format!("AI 판정에 {key} 없음"), "AI 선정 파일", "값 없음"),
    });
    blank::reason_nulls(&mut out["state"], |key| match key {
        "entry" => blank::not_applicable("진입 기계 상태 없음 — 셋업 준비 전이거나 종결"),
        "terminal" => blank::not_applicable("종결되지 않은 후보"),
        _ => blank::unjudgeable(
            format!("후보 기록에 {key} 없음"),
            "candidate_record",
            "값 없음",
        ),
    });
    blank::reason_nulls(&mut out["gate"], |_| {
        blank::not_applicable("관문 미리보기가 코드를 남기지 않음")
    });
    blank::reason_nulls(&mut out, |key| match key {
        "symbol" | "name" => blank::unjudgeable(
            name_why
                .clone()
                .unwrap_or_else(|| "배포 설정 종목 지도·종목 사전에 이 종목이 없음".to_owned()),
            "배포 설정 · 종목 사전",
            "값 없음",
        ),
        "stock_grade_day" => blank::not_applicable("등급 보완 기록에서 읽은 등급이 아님"),
        "candidate_id" => {
            blank::unjudgeable("시나리오에 후보 id 가 없음", "candidate_day", "값 없음")
        }
        "ai" => blank::not_applicable("AI 판정 없음 — observe 가 까닭"),
        "observe" => blank::not_applicable("AI 판정이 있음"),
        "state" => blank::unjudgeable(
            "러너 후보 기록에 이 시나리오의 후보가 없음",
            "runtime.sqlite candidate_record",
            "값 없음",
        ),
        "gate" => blank::not_applicable("러너가 이 후보의 관문을 아직 미리보지 않음"),
        "entry" => blank::unjudgeable("시나리오에 진입가 없음", "candidate_day", "값 없음"),
        "entry_distance_bp" => blank::unjudgeable(
            "진입가 또는 기준가가 없어 거리를 잴 수 없음",
            "기준가",
            "값 없음",
        ),
        _ => blank::unjudgeable(format!("후보 행에 {key} 없음"), "candidate_day", "값 없음"),
    });
    (out, v)
}

/// The rows' order: the groups in [`GROUPS`] order; a final candidate by its rank, a reviewed one by
/// its confidence, then the stock grade and the card score as the batch reads them.
fn order_key(row: &Value) -> (usize, i64, u8, i64, String) {
    let group = GROUPS
        .iter()
        .position(|g| row["group"] == *g)
        .unwrap_or(GROUPS.len());
    let first = match row["ai"]["confidence"].as_str() {
        _ if row["group"] == "FINAL" => row["ai"]["rank"].as_i64().unwrap_or(i64::MAX),
        Some("HIGH") => 0,
        Some("MEDIUM") => 1,
        Some("LOW") => 2,
        _ => 3,
    };
    let grade = match row["stock_grade"].as_str() {
        Some("S") => 0,
        Some("A") => 1,
        Some("B") => 2,
        Some("C") => 3,
        _ => 4,
    };
    (
        group,
        first,
        grade,
        -row["score_ppm"].as_i64().unwrap_or(0),
        row["key"].as_str().unwrap_or("").to_owned(),
    )
}

// ── sentences and their facts ───────────────────────────────────────────────

/// Strips a trailing parenthesis of ASCII words (`러너 후보 행 (candidate_day)` → `러너 후보 행`):
/// a source's internal name is not shown.
fn source_words(text: &str) -> String {
    let mut out = text.trim().to_owned();
    while let Some(open) = out.rfind(" (") {
        let inner = &out[open + 2..];
        let Some(inner) = inner.strip_suffix(')') else {
            break;
        };
        if inner.is_ascii() {
            out.truncate(open);
        } else {
            break;
        }
    }
    out
}

/// One cited fact as the desk shows it: its name, value, source and as-of — never its id. A card
/// measure is named by [`facts::measure_name`] (a story item by the desk's own table — `item`), a
/// code-valued fact carries its code beside the value for the desk's term table.
fn desk_fact(e: &Value) -> Value {
    let id = e["id"].as_str().unwrap_or("");
    let mut fact = json!({
        "label": e["label"],
        "value": e["display"],
        "source": source_words(e["source"].as_str().unwrap_or("")),
        "as_of": e["available_at"],
    });
    if let Some(item) = id.strip_prefix("TRD-IND-") {
        match facts::measure_name(item) {
            Some(name) => fact["label"] = json!(name),
            None => {
                fact["label"] = json!("종목 이야기 항목");
                fact["item"] = json!(item);
            }
        }
        // A measure the card did not read as a number states its status (`STATED · TURNAROUND`,
        // `UNKNOWN · NO_PRODUCER`): the words of it, the state's code for the desk's table.
        if let Some(text) = e["value"].as_str() {
            let mut parts = text.split(" · ");
            let (status, code) = (parts.next().unwrap_or(""), parts.next());
            fact["value"] = json!(match status {
                "STATED" => "상태로 판정",
                "COUNTED_IN_STORY" => "종목 이야기 점수에서 셈",
                _ => "읽지 못한 항목",
            });
            if let (Some(code), "STATED") = (code, status) {
                fact["code"] = json!({"kind": "STATE", "code": code});
            }
        }
    }
    let code = |key: &str, value: &str| -> Value { json!({"kind": key, "code": value}) };
    match id {
        "TRD-SETUP" => {
            let setup = e["display"]
                .as_str()
                .and_then(|d| d.split(" — ").next())
                .unwrap_or("");
            fact["code"] = code("SETUP", setup);
        }
        "TRD-STRATEGIES" => {
            fact["code"] = json!({"kind": "STRATEGIES", "codes": e["display"]
                .as_str()
                .unwrap_or("")
                .split(", ")
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()});
        }
        "TRD-GATE" => {
            let verdict = e["display"]
                .as_str()
                .and_then(|d| d.split_whitespace().next())
                .unwrap_or("");
            fact["code"] = code("GATE", verdict);
        }
        "MR-REGIME" => fact["code"] = code("REGIME", e["display"].as_str().unwrap_or("")),
        "TRD-EXPIRY" => fact["code"] = code("AT", e["display"].as_str().unwrap_or("")),
        _ => {}
    }
    fact
}

/// The cited items of a stored answer by id.
fn cited_by_id(cited: &Value) -> BTreeMap<String, Value> {
    cited
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|e| Some((e["id"].as_str()?.to_owned(), e.clone())))
        .collect()
}

/// A stored sentence (`{text, evidence[]}`) with its facts resolved (`facts`), `None` for one with
/// no words.
fn sentence(s: &Value, cited: &BTreeMap<String, Value>) -> Option<Value> {
    let text = s["text"].as_str().filter(|t| !t.trim().is_empty())?;
    let ids: Vec<&str> = s["evidence"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    let facts: Vec<Value> = ids
        .iter()
        .filter_map(|id| cited.get(*id))
        .map(desk_fact)
        .collect();
    let unresolved = ids.len() - facts.len();
    let mut out = json!({"text": text, "facts": facts});
    if unresolved > 0 {
        out["facts_unresolved"] = json!(unresolved);
    }
    Some(out)
}

fn sentences(list: &Value, cited: &BTreeMap<String, Value>) -> Vec<Value> {
    list.as_array()
        .into_iter()
        .flatten()
        .filter_map(|s| sentence(s, cited))
        .collect()
}

// ── the header ──────────────────────────────────────────────────────────────

fn run_json(run: &store::RunRow) -> Value {
    let us = |v: i64| at_ns(v.saturating_mul(NANOS_PER_MICRO));
    let n = |key: &str| run.summary[key].as_i64();
    let mut out = json!({
        "status": run.status,
        "started_at": us(run.started_at_us),
        "finished_at": run.finished_at_us.and_then(us),
        "eligible": n("eligible"),
        "reviewed": n("reviewed"),
        "reused": n("reused"),
        "missing": n("missing"),
    });
    let running = run.status == "RUNNING";
    blank::reason_nulls(&mut out, |key| match key {
        "finished_at" if running => blank::not_ready("AI 선정이 도는 중", None, None, ""),
        _ if running => blank::not_ready("도는 중이라 실행 요약이 아직 없음", None, None, ""),
        _ => blank::unjudgeable(
            format!("실행 기록에 {key} 없음"),
            "AI 선정 저장소 runs",
            "값 없음",
        ),
    });
    out
}

/// The market read's readings beside its summary, in the order the desk lists them (`ai_market_read.v1`).
pub const MARKET_READINGS: [&str; 5] = [
    "direction",
    "sentiment",
    "risk_perception",
    "flows",
    "volatility_expectation",
];

/// A stored favoured / disfavoured setup list (`[{setup, sentence}]`): the code, its name
/// ([`facts::setup_name`] — `null` and why for a code the table does not hold, never the code as
/// a name) and the sentence with its facts.
fn setup_views(list: &Value, cited: &BTreeMap<String, Value>) -> Vec<Value> {
    list.as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| {
            let code = v["setup"].as_str().filter(|c| !c.trim().is_empty())?;
            let name = facts::setup_name(code);
            let mut out = json!({
                "setup": code,
                "setup_name": (name != code).then_some(name),
                "sentence": sentence(&v["sentence"], cited),
            });
            blank::reason_nulls(&mut out, |key| match key {
                "setup_name" => blank::unjudgeable(
                    format!("셋업 이름 표에 없는 셋업 코드({code})"),
                    "report/select/facts.rs SETUP_NAMES",
                    "이름 없음",
                ),
                _ => blank::unjudgeable(
                    "AI 가 이 셋업에 붙인 문장이 비어 있음",
                    "AI 시장 판독",
                    "문장 없음",
                ),
            });
            Some(out)
        })
        .collect()
}

fn market_read_json(ai: &AiSide, market: &str, session: &str) -> (Value, Value) {
    let Some(conn) = &ai.store else {
        return (
            Value::Null,
            blank::unjudgeable(
                ai.store_why
                    .clone()
                    .unwrap_or_else(|| "AI 선정 저장소를 열지 못함".to_owned()),
                "AI 선정 저장소",
                "없음",
            ),
        );
    };
    match store::market_read(conn, market, session) {
        Ok(Some(row)) => {
            let cited = cited_by_id(&row.cited);
            let mut out = json!({
                "regime": row.answer["regime"],
                "decided_at": at_ns(row.decided_at_us.saturating_mul(NANOS_PER_MICRO)),
                "summary": sentences(&row.answer["summary"], &cited),
                "key_risks": sentences(&row.answer["key_risks"], &cited),
                "favored_setups": setup_views(&row.answer["favored_setups"], &cited),
                "disfavored_setups": setup_views(&row.answer["disfavored_setups"], &cited),
            });
            // The five readings the desk's 오늘 lists under the summary (DESK-1101 §5-2), each a
            // sentence list of the stored answer — an empty list is a reading the checker dropped.
            for key in MARKET_READINGS {
                out[key] = json!(sentences(&row.answer[key], &cited));
            }
            (out, Value::Null)
        }
        Ok(None) => (
            Value::Null,
            blank::not_ready(
                format!(
                    "{market} {session} 시장 판독 없음 — 이 세션 AI 선정 전이거나 판독이 실패함"
                ),
                None,
                None,
                "",
            ),
        ),
        Err(why) => (
            Value::Null,
            blank::error(why, "AI 선정 저장소", "시장 판독 읽기 실패", None),
        ),
    }
}

fn deadline_json(root: &Path, market: MarketId, session: NaiveDate) -> (Value, Value) {
    match SelectConfig::load(root).and_then(|cfg| cfg.deadline_us(market, session)) {
        Ok(us) => (
            json!(at_ns(us.saturating_mul(NANOS_PER_MICRO))),
            Value::Null,
        ),
        Err(why) => (
            Value::Null,
            blank::unjudgeable(why, "config/ai_selection.v1.json", "읽지 못함"),
        ),
    }
}

/// Everything a read of one session shares: the rows with their verdicts, the AI side, the files.
struct Session {
    day: NaiveDate,
    basis: &'static str,
    cands: Vec<Candidate>,
    rows: Vec<(Value, Verdict)>,
    ai: AiSide,
    files: Vec<SourceFile>,
    runtime_blank: Option<String>,
}

fn read_session(
    root: &Path,
    config: &RuntimeConfig,
    names: &NameIndex,
    market: &'static str,
    (day, basis): (NaiveDate, &'static str),
    now_ns: i64,
    reads: Option<&InstrumentReads>,
) -> Result<Session, Refused> {
    let session = day.format("%Y-%m-%d").to_string();
    let cands = candidates::read(
        config,
        &root.join("data").join("state"),
        market_of(market),
        day,
    )
    .map_err(Refused::Unavailable)?;
    let ai = AiSide::read(root, market, &session, now_ns.div_euclid(NANOS_PER_MICRO));
    let opened = open_all(config);
    let ids: Vec<String> = cands
        .iter()
        .filter_map(|c| candidate_id(&c.scenario))
        .collect();
    let states = runner_states(&opened, &ids)?;
    let book = Book::new(config, &opened.instruments, reads, now_ns);
    let verdicts: Vec<Verdict> = cands.iter().map(|c| verdict(c, &ai, now_ns)).collect();
    // The one line of every reviewed row, one statement over the store.
    let review_ids: Vec<&str> = verdicts
        .iter()
        .filter_map(|v| match v {
            Verdict::Reviewed { review_id, .. } => Some(review_id.as_str()),
            Verdict::Observe(_) => None,
        })
        .collect();
    let one_lines = match &ai.store {
        Some(conn) => store::one_lines(conn, &review_ids).unwrap_or_default(),
        None => BTreeMap::new(),
    };
    let ctx = Ctx {
        market,
        ai: &ai,
        states: &states,
        instruments: &opened.instruments,
        names,
        marks: book.display(),
        one_lines: &one_lines,
    };
    let mut rows: Vec<(Value, Verdict)> = cands
        .iter()
        .zip(verdicts)
        .map(|(c, v)| row(c, v, &ctx))
        .collect();
    rows.sort_by_key(|row| order_key(&row.0));
    let runtime_blank = super::not_ready(&opened.files);
    let mut files = opened.files.clone();
    files.extend(ai.files.iter().cloned());
    Ok(Session {
        day,
        basis,
        cands,
        rows,
        ai,
        files,
        runtime_blank,
    })
}

fn counts(rows: &[(Value, Verdict)], cands: &[Candidate]) -> Value {
    let n = |group: &str| rows.iter().filter(|(r, _)| r["group"] == group).count();
    json!({
        "all": rows.len(),
        "sa": cands.iter().filter(|c| c.reviewed()).count(),
        "final": n("FINAL"),
        "watch": n("WATCH"),
        "reject": n("REJECT"),
        "observe": n("OBSERVE"),
    })
}

/// `ui.ai_selection.v1` of `market`'s session (module doc) at `now_us`; `root` = the repository root
/// (`data/state` below it), `reads` the desk's lake reads for the marks.
pub fn read(
    root: &Path,
    config: &RuntimeConfig,
    names: &NameIndex,
    market: Option<&str>,
    session: Option<&str>,
    now_us: i64,
    reads: Option<&InstrumentReads>,
) -> Answer {
    let market = check_market(market)?;
    let now_ns = now_us.saturating_mul(NANOS_PER_MICRO);
    let picked = match session_of(config, market, session, now_ns)? {
        Ok(picked) => picked,
        Err(why) => return Ok(no_session(market, why, config)),
    };
    let s = read_session(root, config, names, market, picked, now_ns, reads)?;
    let session = s.day.format("%Y-%m-%d").to_string();
    let (market_read, market_read_why) = market_read_json(&s.ai, market, &session);
    let (deadline, deadline_why) = deadline_json(root, market_of(market), s.day);
    let finished = s.ai.finished();
    let running = s.ai.running();
    let stalled = s.ai.stalled();
    let status = match (finished, running) {
        (Some(run), _) => run.status.clone(),
        (None, Some(_)) => "RUNNING".to_owned(),
        (None, None) => "NONE".to_owned(),
    };
    let mut out = json!({
        "market": market,
        "session": session,
        "session_basis": s.basis,
        "status": status,
        "run": finished.map(run_json),
        "running": running.map(run_json),
        "stalled": stalled.map(run_json),
        "deadline_at": deadline,
        "market_read": market_read,
        "counts": counts(&s.rows, &s.cands),
        "rows": s.rows.iter().map(|(r, _)| r.clone()).collect::<Vec<_>>(),
        "order": "최종 후보(순위) → 관심 · 제외(확신 높은 순) → 관찰 — 같으면 종목 등급 · 카드 점수 순",
        "blank_reason": s.runtime_blank,
    });
    let no_run =
        s.ai.store_why
            .clone()
            .unwrap_or_else(|| format!("{market} {session} AI 선정 실행 기록 없음"));
    blank::reason_nulls(&mut out, |key| match key {
        "run" => blank::not_ready(no_run.clone(), None, None, ""),
        "running" => blank::not_applicable("지금 도는 AI 선정 없음"),
        "stalled" => blank::not_applicable("끝 기록 없이 멈춘 AI 선정 없음"),
        "deadline_at" => deadline_why.clone(),
        "market_read" => market_read_why.clone(),
        "blank_reason" => Value::Null,
        _ => blank::unjudgeable(format!("{key} 없음"), "AI 선정", "값 없음"),
    });
    // The rows repeat the same few reasons (관찰's, no mark's): each once, in `reason_dict`.
    blank::intern_reasons(&mut out);
    Ok((out, s.files))
}

/// The answer when no session from today on has candidate rows.
fn no_session(market: &str, why: String, config: &RuntimeConfig) -> (Value, Vec<SourceFile>) {
    let opened = open_all(config);
    let reason = blank::not_ready(why.clone(), None, None, "");
    (
        json!({
            "market": market,
            "session": null,
            "session_blank_reason": reason,
            "session_basis": "NEXT_WITH_ROWS",
            "status": "NONE",
            "run": null,
            "run_blank_reason": blank::not_applicable("세션이 없어 AI 선정 실행도 없음"),
            "running": null,
            "running_blank_reason": blank::not_applicable("지금 도는 AI 선정 없음"),
            "stalled": null,
            "stalled_blank_reason": blank::not_applicable("세션이 없어 AI 선정 실행도 없음"),
            "deadline_at": null,
            "deadline_at_blank_reason": blank::not_applicable("세션이 없어 마감 시각도 없음"),
            "market_read": null,
            "market_read_blank_reason": blank::not_applicable("세션이 없어 시장 판독도 없음"),
            "counts": {"all": 0, "sa": 0, "final": 0, "watch": 0, "reject": 0, "observe": 0},
            "rows": [],
            "order": "최종 후보(순위) → 관심 · 제외(확신 높은 순) → 관찰 — 같으면 종목 등급 · 카드 점수 순",
            "blank_reason": why,
        }),
        opened.files,
    )
}

// ── the detail ──────────────────────────────────────────────────────────────

/// The detail's request.
#[derive(Clone, Copy, Debug)]
pub struct Key<'a> {
    /// `KR` · `US`.
    pub market: Option<&'a str>,
    /// The runner's instrument id (`instrument_id` of a list row).
    pub symbol: Option<&'a str>,
    /// The playbook code.
    pub setup: Option<&'a str>,
    /// `YYYY-MM-DD`, else the list's default.
    pub session: Option<&'a str>,
}

/// A price the adjustment check states (`f64`) at the market's decimals.
fn price_text(price: &Value, market: &str) -> Option<String> {
    let v = price.as_f64().filter(|v| v.is_finite() && *v > 0.0)?;
    let decimals = if market == "US" { 2 } else { 0 };
    Some(format!("{v:.decimals$}"))
}

/// One failure of the adjustment check (`CODE: words`) as `{code, text}` — the words as stored.
fn failure_json(failure: &str) -> Value {
    match failure.split_once(": ") {
        Some((code, words)) if code.chars().all(|c| c.is_ascii_uppercase() || c == '_') => {
            json!({"code": code, "text": words})
        }
        _ => json!({"code": null, "text": failure}),
    }
}

/// The scenario before and after the AI (module doc): the current scenario's levels, and when the
/// review carries it, the batch's own check of the adjustment (`adjust_check`, `report::select::adjust`
/// — the picks resolved to prices and judged by the factory's rules; the desk resolves nothing).
/// The runner trades the scenario's own numbers either way (stage 1).
fn scenario_json(c: &Candidate, review: Option<&store::ReviewRow>, market: &str) -> Value {
    let s = &c.scenario;
    let ladder: Vec<String> = s["coordinates"]["ladder_legs"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|leg| {
            let raw = leg["raw"].as_i64()?;
            let scale = u8::try_from(leg["scale"].as_u64().unwrap_or(0)).ok()?;
            Some(decimal(i128::from(raw), scale))
        })
        .collect();
    let mut before = json!({
        "entry": coordinate(s, "entry"),
        "invalidation": coordinate(s, "structure_floor"),
        "stop": coordinate(s, "stop"),
        "targets": coordinate(s, "target").into_iter().collect::<Vec<_>>(),
        "ladder": ladder,
        "wait_label": s["coordinates"]["wait_label"],
        "expiry_at": s["coordinates"]["expiry_at_ns"].as_i64().and_then(at_ns),
    });
    blank::reason_nulls(&mut before, |key| match key {
        "invalidation" => blank::not_applicable("이 시나리오는 구조 무효선 X 를 얼리지 않음"),
        "stop" => blank::not_applicable("시나리오에 손절가 없음"),
        "wait_label" => blank::not_applicable("시나리오의 대기 표지 없음"),
        "expiry_at" => blank::not_applicable("시나리오에 만료 시각 없음"),
        _ => blank::unjudgeable(format!("시나리오에 {key} 없음"), "candidate_day", "값 없음"),
    });
    let mut out = json!({
        "revision": s["revision"],
        "before": before,
        "after": null,
        "reason": null,
        "applied": false,
    });
    let Some(review) = review else {
        out["after_blank_reason"] =
            blank::not_applicable("AI 검수가 없어 조정도 없음 — 시나리오 그대로");
        out["reason_blank_reason"] = blank::not_applicable("AI 검수 없음");
        out["applied_reason"] = blank::not_applicable("AI 검수 없음 — 시나리오 그대로");
        return out;
    };
    out["reason"] = sentence(
        &review.answer["review"]["scenario_adjust"]["reason"],
        &cited_by_id(&review.cited),
    )
    .unwrap_or(Value::Null);
    out["review_revision"] = json!(review.scenario_rev);
    out["changed_since_review"] = json!(s["revision"].as_i64() != Some(review.scenario_rev));
    let check = &review.answer["adjust_check"];
    if check.is_object() {
        let side = |side: &Value| {
            let mut v = json!({
                "entry": price_text(&side["entry"], market),
                "invalidation": price_text(&side["invalidation"], market),
                "stop": price_text(&side["stop"], market),
                "targets": side["targets"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|t| price_text(t, market))
                    .collect::<Vec<_>>(),
            });
            blank::reason_nulls(&mut v, |key| {
                blank::not_applicable(format!("조정 검사에 {key} 없음"))
            });
            v
        };
        let valid = check["valid"].as_bool() == Some(true);
        let changed: Vec<&str> = check["changed"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        out["checked_before"] = side(&check["before"]);
        out["after"] = side(&check["after"]);
        out["changed"] = json!(changed);
        out["valid"] = json!(valid);
        out["failures"] = json!(
            check["failures"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(failure_json)
                .collect::<Vec<_>>()
        );
        out["risk_pct"] = check["risk_pct"].clone();
        out["rr1"] = check["rr1"].clone();
        out["x_room_atr"] = check["x_room_atr"].clone();
        out["applied_reason"] = blank::not_applicable(if changed.is_empty() {
            "AI 가 시나리오 수치를 그대로 둠"
        } else if valid {
            "공장 규칙 검사 통과 — 러너는 아직 현재 시나리오 수치로 진입(AI 조정은 기록만)"
        } else {
            "공장 규칙 검사를 통과하지 못해 적용하지 않음 — 시나리오 수치 그대로"
        });
        blank::reason_nulls(&mut out, |key| match key {
            "risk_pct" | "rr1" | "x_room_atr" => {
                blank::not_applicable("조정 검사가 이 값을 잴 수 없었음(가격 · ATR 부족)")
            }
            "reason" => blank::not_applicable("AI 가 조정 이유를 남기지 않음"),
            _ => blank::unjudgeable(
                format!("조정 검사에 {key} 없음"),
                "AI 선정 저장소",
                "값 없음",
            ),
        });
    } else {
        out["after_blank_reason"] = blank::unjudgeable(
            "이 검수에는 조정 검사 기록이 없음(검사가 생기기 전의 검수)",
            "AI 선정 저장소 adjust_check",
            "값 없음",
        );
        out["applied_reason"] = blank::not_applicable("조정 검사 기록 없음 — 시나리오 수치 그대로");
        blank::reason_nulls(&mut out, |key| match key {
            "reason" => blank::not_applicable("AI 가 조정 이유를 남기지 않음"),
            _ => blank::unjudgeable(format!("시나리오에 {key} 없음"), "candidate_day", "값 없음"),
        });
    }
    out
}

/// The stock grade's basis as the desk reads it (module doc).
fn stock_grade_json(c: &Candidate) -> Value {
    let basis = &c.stock_grade_basis;
    let (from, day) = grade_from(c);
    let (score, coverage, missing, rule) = match from {
        "ROW" => {
            let b = &basis["basis"];
            (
                b["score_ppm"].as_i64(),
                b["coverage_ppm"].as_i64(),
                b["missing"]
                    .as_array()
                    .map(|m| {
                        m.iter()
                            .map(|x| json!({"item": x["id"], "cause": x["cause"]}))
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default(),
                b["rule_id"].as_str().map(str::to_owned),
            )
        }
        "RECORD" => (
            basis["story_ppm"].as_i64(),
            basis["coverage_ppm"].as_i64(),
            Vec::new(),
            None,
        ),
        _ => (None, None, Vec::new(), None),
    };
    let mut out = json!({
        "grade": c.stock_grade,
        "from": from,
        "record_day": day,
        "score_ppm": score,
        "coverage_ppm": coverage,
        "missing": missing,
        "rule": rule,
    });
    blank::reason_nulls(&mut out, |key| match (key, from) {
        ("record_day", _) => blank::not_applicable("등급 보완 기록에서 읽은 등급이 아님"),
        ("rule", "ROW") => blank::not_applicable("후보 행이 등급 규칙 판을 싣지 않음"),
        ("rule", _) => blank::not_applicable("후보 행의 등급이 아님 — 규칙 판은 행에만"),
        (_, "NONE") => blank::unjudgeable(
            "종목 등급 기록 없음 — 후보 행에도 등급 보완 기록에도 없음",
            "candidate_day · grade_inputs",
            "값 없음",
        ),
        _ => blank::unjudgeable(
            format!("종목 등급 근거에 {key} 없음"),
            "candidate_day · grade_inputs",
            "값 없음",
        ),
    });
    out
}

/// The setup card: its grade, score, story and the measures behind it (known first, by `f × w`).
fn card_json(c: &Candidate) -> Value {
    let mut measures: Vec<Value> = c
        .indicators
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|r| {
            let id = r["id"].as_str()?;
            let known = r["status"] == "KNOWN" || r["status"] == "STATED";
            let mut m = json!({
                "card": r["card"],
                "name": facts::measure_name(id),
                "item": id,
                "known": known,
                "f_ppm": r["f_ppm"],
                "weight_ppm": r["weight_ppm"],
            });
            if m["name"].is_null() {
                m["name_blank_reason"] =
                    blank::not_applicable("종목 이야기 항목 — 데스크 용어집이 이름을 붙임");
            }
            if m["f_ppm"].is_null() {
                m["f_ppm_blank_reason"] = blank::unjudgeable(
                    "이 항목 값을 읽지 못해 점수에 들지 않음",
                    "점수 카드",
                    "값 없음",
                );
            }
            Some(m)
        })
        .collect();
    let weight =
        |m: &Value| m["f_ppm"].as_i64().unwrap_or(-1) * m["weight_ppm"].as_i64().unwrap_or(0);
    measures.sort_by_key(|m| std::cmp::Reverse(weight(m)));
    let mut out = json!({
        "grade": c.card_grade,
        "score_ppm": c.score_ppm,
        "s_ppm": c.s_ppm,
        "p_ppm": c.p_ppm,
        "w_ppm": c.w_ppm,
        "measures": measures,
    });
    blank::reason_nulls(&mut out, |key| match key {
        "s_ppm" | "w_ppm" => blank::not_applicable("카드에 종목 이야기 점수가 없음"),
        _ => blank::not_applicable("카드에 셋업 점수 P 가 없음"),
    });
    out
}

/// The PM pass's line of `(symbol, setup)` in the pass before `at_ns`.
fn pm_line(
    conn: &Connection,
    market: &str,
    session: &str,
    c: &Candidate,
    at_ns: i64,
) -> Option<Value> {
    let pass = store::pm_pass_before(conn, market, session, at_ns.div_euclid(NANOS_PER_MICRO))
        .ok()
        .flatten()?;
    let cited = cited_by_id(&pass.cited);
    pass.answer["ranked"]
        .as_array()?
        .iter()
        .find(|r| r["symbol"] == c.symbol.as_str() && r["setup"] == c.setup.as_str())
        .map(|r| {
            json!({
                "keep": r["keep"],
                "rank": r["rank"],
                "reason": sentence(&r["reason"], &cited),
            })
        })
}

fn review_json(
    review: &store::ReviewRow,
    verdict: &Verdict,
    pm: Option<Value>,
    c: &Candidate,
) -> Value {
    let r = &review.answer["review"];
    let cited = cited_by_id(&review.cited);
    let mut sections = serde_json::Map::new();
    for key in SECTIONS {
        sections.insert(key.to_owned(), json!(sentences(&r[key], &cited)));
    }
    let events: Vec<Value> = r["event_risk"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|e| {
            let s = sentence(&e["sentence"], &cited)?;
            let days = e["days_to_event"].as_i64().filter(|d| *d >= 0);
            Some(json!({"kind": e["kind"], "days_to_event": days, "sentence": s}))
        })
        .collect();
    let (grade, rank, confidence) = match verdict {
        Verdict::Reviewed {
            grade,
            rank,
            confidence,
            ..
        } => (json!(grade.code()), json!(rank), json!(confidence)),
        Verdict::Observe(_) => (Value::Null, Value::Null, Value::Null),
    };
    let demoted = review.final_grade.as_deref() == Some("FINAL") && grade == "WATCH";
    let missing = review.answer["missing_inputs"]
        .as_array()
        .map_or(0, Vec::len);
    let mut out = json!({
        "decided_at": at_ns(review.decided_at_us.saturating_mul(NANOS_PER_MICRO)),
        "grade": grade,
        "rank": rank,
        "confidence": confidence,
        "reviewed_grade": review.final_grade,
        "demoted_by_pm": demoted,
        "horizon": r["horizon"],
        "one_line": r["one_line"],
        "sections": sections,
        "event_risk": events,
        "agreement": r["agreement"],
        "agreement_note": sentence(&r["agreement_note"], &cited),
        "pm": pm,
        "inputs_unread": missing,
        "scenario_revision": review.scenario_rev,
        "scenario_changed": c.scenario["revision"].as_i64() != Some(review.scenario_rev),
    });
    blank::reason_nulls(&mut out, |key| match key {
        "pm" => blank::not_applicable("이 후보는 PM 검토에 오르지 않음(최종 후보 둘 이상일 때만)"),
        "agreement_note" => blank::not_applicable("AI 가 봇과의 차이를 적지 않음"),
        _ => blank::unjudgeable(
            format!("저장된 검수에 {key} 없음"),
            "AI 선정 저장소",
            "값 없음",
        ),
    });
    out
}

/// `ui.ai_selection_detail.v1` of one `(symbol, setup)` (module doc): the list row, the review, the
/// scenario before and after, the three grades. Unknown symbol or setup `404`.
pub fn detail(
    root: &Path,
    config: &RuntimeConfig,
    names: &NameIndex,
    key: Key<'_>,
    now_us: i64,
    reads: Option<&InstrumentReads>,
) -> Answer {
    let market = check_market(key.market)?;
    let symbol = key.symbol.filter(|s| !s.is_empty()).ok_or_else(|| {
        Refused::Invalid(
            "INVALID_SYMBOL",
            "symbol 필요(목록 행의 instrument_id)".into(),
        )
    })?;
    let setup = key
        .setup
        .filter(|s| !s.is_empty())
        .ok_or_else(|| Refused::Invalid("INVALID_SETUP", "setup 필요(셋업 코드)".into()))?;
    let now_ns = now_us.saturating_mul(NANOS_PER_MICRO);
    let picked = match session_of(config, market, key.session, now_ns)? {
        Ok(picked) => picked,
        Err(why) => return Err(Refused::NotFound(why)),
    };
    let s = read_session(root, config, names, market, picked, now_ns, reads)?;
    let session = s.day.format("%Y-%m-%d").to_string();
    let Some(c) = s
        .cands
        .iter()
        .find(|c| c.symbol == symbol && c.setup == setup)
    else {
        return Err(Refused::NotFound(format!(
            "{market} {session} 후보에 {symbol} {setup} 없음"
        )));
    };
    let (row, v) = s
        .rows
        .iter()
        .find(|(r, _)| r["instrument_id"] == symbol && r["setup"] == setup)
        .cloned()
        .ok_or_else(|| Refused::NotFound(format!("{symbol} {setup} 행 없음")))?;
    let (review, review_why) = match (&v, &s.ai.store) {
        (Verdict::Reviewed { review_id, .. }, Some(conn)) => match store::review(conn, review_id) {
            Ok(Some(review)) => (Some(review), Value::Null),
            Ok(None) => (
                None,
                blank::unjudgeable(
                    "AI 선정 파일이 가리키는 검수가 저장소에 없음",
                    "AI 선정 저장소",
                    "값 없음",
                ),
            ),
            Err(why) => (
                None,
                blank::error(why, "AI 선정 저장소", "검수 읽기 실패", None),
            ),
        },
        (Verdict::Reviewed { .. }, None) => (
            None,
            blank::unjudgeable(
                s.ai.store_why
                    .clone()
                    .unwrap_or_else(|| "AI 선정 저장소를 열지 못함".to_owned()),
                "AI 선정 저장소",
                "없음",
            ),
        ),
        (Verdict::Observe(_), _) => (
            None,
            blank::not_applicable(
                row["observe"]["text"]
                    .as_str()
                    .unwrap_or("AI 검수 없음")
                    .to_owned(),
            ),
        ),
    };
    let pm = match (&v, &s.ai.store) {
        (Verdict::Reviewed { decided_at_ns, .. }, Some(conn)) => {
            pm_line(conn, market, &session, c, *decided_at_ns)
        }
        _ => None,
    };
    let review_value = review.as_ref().map(|r| review_json(r, &v, pm, c));
    let mut out = json!({
        "market": market,
        "session": session,
        "row": row,
        "review": review_value,
        "scenario": scenario_json(c, review.as_ref(), market),
        "grades": {
            "stock": stock_grade_json(c),
            "card": card_json(c),
        },
    });
    if out["review"].is_null() {
        out["review_blank_reason"] = review_why;
    }
    Ok((out, s.files))
}

#[cfg(test)]
mod tests {
    use super::*;
    use stock_strategy::playbook::ai_selection::{
        AiConfidence, AiMissingCause, AiMissingRow, AiRunStatus, AiSelectionRow, SCHEMA,
    };

    const DDL: &str = "CREATE TABLE candidate_day (session TEXT, market TEXT, symbol TEXT, \
        strategy TEXT, setup TEXT, grade TEXT, score_ppm INTEGER, s_ppm INTEGER, p_ppm INTEGER, \
        w_ppm INTEGER, indicators_json TEXT, scenario_json TEXT, first_seen_ns INTEGER, \
        updated_ns INTEGER, last_grade TEXT, downgraded_ns INTEGER, gate_verdict TEXT, \
        gate_codes TEXT, gate_detail_json TEXT, gate_at_ns INTEGER, stock_grade TEXT, \
        stock_grade_json TEXT); \
        CREATE TABLE candidate_record (candidate_id TEXT PRIMARY KEY, instrument_id TEXT, \
        strategy_id TEXT, strategy_version TEXT, state TEXT, entry_state TEXT, \
        terminal_reason TEXT, record_json TEXT, created_at_ns INTEGER);";

    /// A temporary repository root and runtime state directory — never the real `data/`.
    struct Temp {
        root: std::path::PathBuf,
        state: std::path::PathBuf,
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    fn temp(name: &str) -> Temp {
        let root = std::env::temp_dir().join(format!(
            "aisel-desk-{name}-{}-{}",
            std::process::id(),
            crate::report::worker::now_us()
        ));
        let state = root.join("runtime-state");
        std::fs::create_dir_all(&state).expect("dir");
        Temp { root, state }
    }

    fn scenario(id: &str, entry: i64) -> String {
        json!({
            "scenario_id": format!("SCN:{id}"), "revision": 2, "candidate_id": id,
            "coordinates": {
                "entry": {"raw": entry, "scale": 0},
                "stop": {"raw": entry - 3_000, "scale": 0},
                "target": {"raw": entry + 6_000, "scale": 0},
                "structure_floor": {"raw": entry - 2_000, "scale": 0},
                "ladder_legs": [{"raw": entry - 1_000, "scale": 0}],
                "wait_label": "PULLBACK", "expiry_at_ns": 1_800_000_000_000_000_000i64
            }
        })
        .to_string()
    }

    #[allow(clippy::too_many_arguments)]
    fn insert(
        conn: &Connection,
        symbol: &str,
        strategy: &str,
        setup: &str,
        score: i64,
        grade: Option<&str>,
        entry: i64,
    ) {
        let id = format!("{symbol}:{strategy}:SCOPE:DAYS:1");
        conn.execute(
            "INSERT INTO candidate_day (session, market, symbol, strategy, setup, grade, score_ppm, \
             s_ppm, p_ppm, w_ppm, indicators_json, scenario_json, first_seen_ns, updated_ns, \
             gate_verdict, gate_codes, stock_grade, stock_grade_json) VALUES \
             ('2026-11-02', 'KR', ?1, ?2, ?3, 'A', ?4, 700000, 600000, 450000, ?5, ?6, 1, 1, \
             'REFUSED', 'GATE_X', ?7, ?8)",
            params![
                symbol,
                strategy,
                setup,
                score,
                json!([
                    {"card": "P", "group": "rvol_tod", "id": "rvol_tod", "f_ppm": 800000, "weight_ppm": 300000, "status": "KNOWN"},
                    {"card": "P", "group": "trend_quality", "id": "trend_sma50_slope_pct", "f_ppm": null, "weight_ppm": 200000, "status": "UNKNOWN"},
                    {"card": "S", "group": "story", "id": "earn_growth", "f_ppm": 900000, "weight_ppm": 500000, "status": "KNOWN"}
                ])
                .to_string(),
                scenario(&id, entry),
                grade,
                grade.map(|_| json!({"score_ppm": 860000, "coverage_ppm": 920000, "rule_id": "stock-grade.r",
                    "used": ["earn_growth"], "missing": [{"id": "news_tone", "cause": "NO_NEWS"}], "record": "FILL"}).to_string()),
            ],
        )
        .expect("insert");
        conn.execute(
            "INSERT INTO candidate_record (candidate_id, instrument_id, strategy_id, strategy_version, \
             state, entry_state, record_json, created_at_ns) VALUES (?1, ?2, 'S', '1', \
             'SCENARIO_READY', 'ARMED', '{}', 1)",
            params![id, symbol],
        )
        .expect("record");
    }

    fn sentence_of(text: &str, ids: &[&str]) -> Value {
        json!({"text": text, "evidence": ids})
    }

    /// The batch's own check of the review's adjustment (`report::select::adjust::check`): the
    /// stop moved to `L03`, `X` kept on `L02`, judged on a D1 ATR of 2,500 — `E − X` = 2,000 is
    /// under 1 ATR (`X_ROOM`).
    fn adjust_check() -> Value {
        use crate::report::select::answer::{ScenarioAdjust, Sentence};
        let adjust = ScenarioAdjust {
            entry: "KEEP".into(),
            invalidation: "L02".into(),
            stop: "L03".into(),
            targets: vec!["KEEP".into()],
            reason: Sentence {
                text: "손절을 밴드 아래로.".into(),
                evidence: vec!["L03".into()],
            },
        };
        let menu = vec![
            facts::MenuItem {
                id: "L02".into(),
                kind: "SUPPORT_BAND",
                label: "지지 구간".into(),
                price: 68_000.0,
                band: Some((67_000.0, 68_000.0)),
            },
            facts::MenuItem {
                id: "L03".into(),
                kind: "ATR_MULTIPLE",
                label: "진입가 − 1.5 ATR".into(),
                price: 66_500.0,
                band: None,
            },
        ];
        let scenario: Value =
            serde_json::from_str(&scenario("005930:S06@1.6.0:SCOPE:DAYS:1", 70_000)).expect("s");
        serde_json::to_value(crate::report::select::adjust::check(
            &adjust,
            &scenario,
            &menu,
            Some(2_500.0),
        ))
        .expect("check")
    }

    fn review_row(
        id: &str,
        symbol: &str,
        setup: &str,
        grade: &str,
        decided_us: i64,
    ) -> store::ReviewRow {
        store::ReviewRow {
            review_id: id.into(),
            kind: "CANDIDATE_REVIEW".into(),
            run_id: "run-1".into(),
            market: "KR".into(),
            session: "2026-11-02".into(),
            symbol: symbol.into(),
            setup: setup.into(),
            scenario_id: format!("SCN:{symbol}"),
            scenario_rev: 2,
            facts_hash: "h".into(),
            model: "claude-opus-5-5".into(),
            prompt_revision: "p".into(),
            decided_at_us: decided_us,
            final_grade: Some(grade.into()),
            rank: Some(1),
            confidence: Some("HIGH".into()),
            answer: json!({
                "review": {
                    "final_grade": grade, "rank": 1, "confidence": "HIGH", "horizon": "SWING",
                    "one_line": "20일선 지지 재확인, 기관 순매수 전환",
                    "bot_view": [sentence_of("눌림 셋업입니다.", &["TRD-SETUP", "TRD-STRATEGIES"])],
                    "thesis": [sentence_of("지지 밴드에서 버팀.", &["PX-MA20", "TRD-IND-rvol_tod"])],
                    "catalysts": [], "strengths": [],
                    "bear_case": [sentence_of("밴드 하단을 깨면 무효.", &["L02", "F-GONE"])],
                    "invalidation": [], "watch": [],
                    "event_risk": [{"kind": "EARNINGS", "days_to_event": 9, "sentence": sentence_of("실적 발표 9일 뒤.", &["CAL-1"])},
                                   {"kind": "OTHER", "days_to_event": -1, "sentence": sentence_of("", &[])}],
                    "scenario_adjust": {"entry": "KEEP", "invalidation": "L02", "stop": "L03", "targets": ["KEEP"],
                                        "reason": sentence_of("손절을 밴드 아래로.", &["L03"])},
                    "agreement": "AGREE", "agreement_note": sentence_of("봇 판단과 같음.", &["TRD-CARD-GRADE"])
                },
                "menu": [
                    {"id": "L01", "kind": "RESISTANCE_BAND", "label": "저항 구간 80,000원–81,000원 (상태 FRESH, 강도 3, 닿은 횟수 2)", "price": 80000.0, "band": [80000.0, 81000.0]},
                    {"id": "L02", "kind": "SUPPORT_BAND", "label": "지지 구간 67,000원–68,000원 (상태 TESTED, 강도 2, 닿은 횟수 4)", "price": 68000.0, "band": [67000.0, 68000.0]},
                    {"id": "L03", "kind": "ATR_MULTIPLE", "label": "진입가 − 1.5 ATR", "price": 66500.0, "band": null}
                ],
                "adjust_check": adjust_check(),
                "strategies": ["S06@1.6.0"], "stock_grade": "S", "card_grade": "A", "score_ppm": 700000,
                "head": "h", "missing_inputs": ["news: NOT_FOUND"]
            }),
            check: json!({}),
            cited: json!([
                {"id": "TRD-SETUP", "input": "trade", "label": "셋업", "value": "PB_PULL — 눌림", "unit": "text", "display": "PB_PULL — 눌림 매수", "grade": "A", "source": "러너 후보 행 (candidate_day)", "available_at": "2026-11-01T12:00:00Z"},
                {"id": "TRD-STRATEGIES", "input": "trade", "label": "전략", "value": "S06@1.6.0", "unit": "text", "display": "S06@1.6.0, S12@1.6.0", "grade": "A", "source": "러너 후보 행 (candidate_day)", "available_at": "2026-11-01T12:00:00Z"},
                {"id": "PX-MA20", "input": "price", "label": "20일 이동평균", "value": 70500.0, "unit": "krw", "display": "70,500원", "grade": "A", "source": "데스크 D1 차트 (코드 계산)", "available_at": "2026-11-01T12:00:00Z"},
                {"id": "TRD-IND-rvol_tod", "input": "trade", "label": "점수 항목 rvol_tod (P 카드 · rvol_tod · 가중 30.0%) 충족도", "value": 80.0, "unit": "pct", "display": "80.0%", "grade": "A", "source": "러너 후보 행 (candidate_day)", "available_at": "2026-11-01T12:00:00Z"},
                {"id": "L02", "input": "levels", "label": "지지 구간", "value": 68000.0, "unit": "krw", "display": "68,000원", "grade": "A", "source": "레벨 메뉴 (코드 계산 — 데스크 D1 차트·시나리오)", "available_at": "2026-11-01T12:00:00Z"},
                {"id": "L03", "input": "levels", "label": "진입가 − 1.5 ATR", "value": 66500.0, "unit": "krw", "display": "66,500원", "grade": "A", "source": "레벨 메뉴 (코드 계산 — 데스크 D1 차트·시나리오)", "available_at": "2026-11-01T12:00:00Z"},
                {"id": "CAL-1", "input": "calendar", "label": "실적 발표 예정일", "value": "2026-11-11", "unit": "date", "display": "2026-11-11", "grade": "A", "source": "DART", "available_at": "2026-11-01T12:00:00Z"},
                {"id": "TRD-CARD-GRADE", "input": "trade", "label": "셋업 카드 등급", "value": "A", "unit": "text", "display": "A", "grade": "A", "source": "러너 후보 행 (candidate_day)", "available_at": "2026-11-01T12:00:00Z"}
            ]),
            cost_usd: 0.05,
        }
    }

    fn market_read_row(decided_us: i64) -> store::ReviewRow {
        store::ReviewRow {
            review_id: "mr".into(),
            kind: "MARKET_READ".into(),
            symbol: String::new(),
            setup: String::new(),
            scenario_id: String::new(),
            scenario_rev: 0,
            final_grade: None,
            rank: None,
            confidence: None,
            answer: json!({"regime": "RISK_OFF",
                "summary": [sentence_of("외국인 현물 매도가 5일째입니다.", &["MKT-FLOW"])],
                "direction": [sentence_of("코스피가 20일선 아래에 있습니다.", &["MKT-FLOW"])],
                "sentiment": [],
                "risk_perception": [sentence_of("하방 보험 수요가 줄었습니다.", &[])],
                "flows": [sentence_of("외국인 매도가 상단을 누릅니다.", &["MKT-FLOW", "MKT-GONE"])],
                "volatility_expectation": [sentence_of("  ", &["MKT-FLOW"])],
                "favored_setups": [{"setup": "PB_PULL", "sentence": sentence_of("눌림이 유리합니다.", &["MKT-FLOW"])}],
                "disfavored_setups": [{"setup": "XX_NEW", "sentence": sentence_of("", &[])}],
                "key_risks": []}),
            cited: json!([{"id": "MKT-FLOW", "input": "market", "label": "외국인 5일 순매수", "value": -1.0,
                "unit": "krw", "display": "−1조 2,000억원", "grade": "A", "source": "KIS 투자자별 (FHPTJ04400000)",
                "available_at": "2026-11-01T06:40:00Z"}]),
            ..review_row("mr", "", "", "FINAL", decided_us)
        }
    }

    /// A session of three names: 005930 PB_PULL (S, reviewed FINAL then demoted to WATCH by the PM
    /// pass), 000660 PB_BRK (A, a missing row — timed out), 035420 PB_PULL (B, never reviewed).
    fn fixture(t: &Temp, with_file: bool) {
        let conn = Connection::open(t.state.join("runtime.sqlite")).expect("db");
        conn.execute_batch(DDL).expect("ddl");
        conn.pragma_update(
            None,
            "user_version",
            stock_domain::sqlite::RUNTIME_SCHEMA_VERSION,
        )
        .expect("generation");
        insert(
            &conn,
            "005930",
            "S06@1.6.0",
            "PB_PULL",
            700_000,
            Some("S"),
            70_000,
        );
        insert(
            &conn,
            "000660",
            "S04@1.14.0",
            "PB_BRK",
            650_000,
            Some("A"),
            120_000,
        );
        insert(
            &conn,
            "035420",
            "S06@1.6.0",
            "PB_PULL",
            600_000,
            Some("B"),
            200_000,
        );
        drop(conn);
        let store_conn = store::open_path(&t.root.join(store::DB_FILE)).expect("store");
        store::start_run(
            &store_conn,
            "run-1",
            "KR",
            "2026-11-02",
            1_000,
            "claude-opus-5-5",
            "p",
        )
        .expect("run");
        store::insert_review(
            &store_conn,
            &review_row("rv-1", "005930", "PB_PULL", "FINAL", 2_000),
        )
        .expect("review");
        store::insert_review(&store_conn, &market_read_row(1_500)).expect("mr");
        store::insert_review(
            &store_conn,
            &store::ReviewRow {
                review_id: "pm".into(),
                kind: "PM_PASS".into(),
                symbol: String::new(),
                setup: String::new(),
                answer: json!({"ranked": [{"symbol": "005930", "setup": "PB_PULL", "rank": 1, "keep": false,
                    "reason": sentence_of("같은 업종 후보와 겹침.", &["SEC-1"])}]}),
                cited: json!([{"id": "SEC-1", "input": "sector", "label": "업종", "value": "반도체", "unit": "text",
                    "display": "반도체", "grade": "A", "source": "섹터 지도", "available_at": "2026-11-01T12:00:00Z"}]),
                ..review_row("pm", "", "", "FINAL", 2_500)
            },
        )
        .expect("pm");
        store::finish_run(
            &store_conn,
            "run-1",
            3_000,
            "PARTIAL",
            &json!({"eligible": 2, "reviewed": 1,
            "reused": 0, "missing": 1}),
        )
        .expect("finish");
        drop(store_conn);
        if with_file {
            let file = AiSelectionFile {
                schema: SCHEMA.into(),
                market: "KR".into(),
                session: "2026-11-02".into(),
                run_id: "run-1".into(),
                produced_at_ns: 3_000_000,
                model: "claude-opus-5-5".into(),
                prompt_revision: "p".into(),
                status: AiRunStatus::Partial,
                rows: vec![AiSelectionRow {
                    symbol: "005930".into(),
                    setup: "PB_PULL".into(),
                    strategies: vec!["S06@1.6.0".into()],
                    final_grade: AiFinalGrade::Watch,
                    rank: None,
                    confidence: AiConfidence::High,
                    decided_at_ns: 3_000_000,
                    review_id: "rv-1".into(),
                    bundle_hash: "h".into(),
                }],
                missing: vec![AiMissingRow {
                    symbol: "000660".into(),
                    setup: "PB_BRK".into(),
                    cause: AiMissingCause::AiTimeout,
                    detail: "REPORT_API_UNREACHABLE: 응답 시간 초과".into(),
                    at_ns: 3_000_000,
                }],
            };
            store::write_day(&store::day_path(&t.root, "KR", "2026-11-02"), &file).expect("file");
        }
    }

    fn runtime(t: &Temp) -> RuntimeConfig {
        RuntimeConfig {
            state_dirs: vec![t.state.clone()],
            ..RuntimeConfig::default()
        }
    }

    fn names() -> NameIndex {
        NameIndex::default()
    }

    const NOW_US: i64 = 10_000;

    #[test]
    fn ai_selection_groups_rows_by_the_runner_file_and_says_why_one_has_no_verdict() {
        let t = temp("groups");
        fixture(&t, true);
        let (data, files) = read(
            &t.root,
            &runtime(&t),
            &names(),
            Some("KR"),
            Some("2026-11-02"),
            NOW_US,
            None,
        )
        .expect("read");
        assert_eq!(data["session"], "2026-11-02");
        assert_eq!(data["status"], "PARTIAL");
        assert_eq!(data["run"]["reviewed"], 1);
        assert_eq!(data["market_read"]["regime"], "RISK_OFF");
        let summary = &data["market_read"]["summary"][0];
        assert_eq!(summary["text"], "외국인 현물 매도가 5일째입니다.");
        // The fact as the desk shows it: no id, the source without its internal name.
        assert_eq!(summary["facts"][0]["value"], "−1조 2,000억원");
        assert_eq!(summary["facts"][0]["source"], "KIS 투자자별");
        assert!(summary["facts"][0].get("id").is_none());
        // The five readings, each a sentence list with its facts; a sentence of no words is
        // dropped and an id the store does not hold is counted, not invented.
        let read = &data["market_read"];
        assert_eq!(
            read["direction"][0]["text"],
            "코스피가 20일선 아래에 있습니다."
        );
        assert_eq!(read["sentiment"], json!([]));
        assert_eq!(read["risk_perception"][0]["facts"], json!([]));
        assert_eq!(read["flows"][0]["facts"][0]["label"], "외국인 5일 순매수");
        assert_eq!(read["flows"][0]["facts_unresolved"], 1);
        assert_eq!(read["volatility_expectation"], json!([]));
        assert_eq!(read["favored_setups"][0]["setup"], "PB_PULL");
        assert_eq!(
            read["favored_setups"][0]["setup_name"],
            facts::setup_name("PB_PULL")
        );
        assert_eq!(
            read["favored_setups"][0]["sentence"]["text"],
            "눌림이 유리합니다."
        );
        // A code the name table does not hold is no name (never the code as one), and says why.
        let unknown = &read["disfavored_setups"][0];
        assert!(unknown["setup_name"].is_null() && unknown["sentence"].is_null());
        assert_eq!(unknown["setup_name_blank_reason"]["code"], "UNJUDGEABLE");
        assert!(!unknown["sentence_blank_reason"].is_null());
        assert_eq!(data["counts"]["all"], 3);
        assert_eq!(data["counts"]["sa"], 2);
        assert_eq!(data["counts"]["watch"], 1);
        assert_eq!(data["counts"]["final"], 0);
        assert_eq!(data["counts"]["observe"], 2);
        let rows = data["rows"].as_array().expect("rows");
        // The PM pass demoted the final candidate: the file's WATCH stands, not the review's FINAL.
        assert_eq!(rows[0]["instrument_id"], "005930");
        assert_eq!(rows[0]["group"], "WATCH");
        assert_eq!(rows[0]["ai"]["grade"], "WATCH");
        assert!(rows[0]["ai"]["rank"].is_null());
        assert_eq!(
            rows[0]["ai"]["one_line"],
            "20일선 지지 재확인, 기관 순매수 전환"
        );
        assert_eq!(rows[0]["state"]["entry"], "ARMED");
        assert_eq!(rows[0]["candidate_id"], "005930:S06@1.6.0:SCOPE:DAYS:1");
        assert_eq!(rows[0]["gate"]["verdict"], "REFUSED");
        assert_eq!(rows[0]["entry"], "70000");
        assert_eq!(rows[0]["setup_name"], facts::setup_name("PB_PULL"));
        // No mark without a deployment map: blank with why, never 0.
        assert!(rows[0]["current"]["price"].is_null());
        assert!(rows[0]["entry_distance_bp"].is_null());
        assert!(!rows[0]["entry_distance_bp_blank_reason"].is_null());
        // A missing row's cause, then a name never reviewed (B), in the batch's order.
        let missing = rows
            .iter()
            .find(|r| r["instrument_id"] == "000660")
            .expect("000660");
        assert_eq!(missing["group"], "OBSERVE");
        assert_eq!(missing["observe"]["code"], "AI_TIMEOUT");
        assert_eq!(
            missing["observe"]["text"],
            "AI 검수 시간 초과 — 규칙대로 진행"
        );
        let b = rows
            .iter()
            .find(|r| r["instrument_id"] == "035420")
            .expect("035420");
        assert_eq!(b["observe"]["code"], STOCK_GRADE_NOT_SA);
        assert!(
            b["observe"]["text"]
                .as_str()
                .expect("t")
                .contains("종목 등급 B")
        );
        assert!(b["ai"].is_null() && !b["ai_blank_reason"].is_null());
        assert!(
            files
                .iter()
                .any(|f| f.name == "ai_selection_day" && f.status == SourceStatus::Ok)
        );
        // No model name anywhere in the answer.
        assert!(!data.to_string().contains("claude"));
    }

    #[test]
    fn ai_selection_without_a_run_lists_every_row_in_observe_and_says_no_run() {
        let t = temp("norun");
        fixture(&t, false);
        let _ = std::fs::remove_file(t.root.join(store::DB_FILE));
        let (data, _) = read(
            &t.root,
            &runtime(&t),
            &names(),
            Some("KR"),
            Some("2026-11-02"),
            NOW_US,
            None,
        )
        .expect("read");
        assert_eq!(data["status"], "NONE");
        assert!(data["run"].is_null() && data["run_blank_reason"]["code"] == "NOT_READY");
        assert!(data["market_read"].is_null() && !data["market_read_blank_reason"].is_null());
        let codes: Vec<&str> = data["rows"]
            .as_array()
            .expect("rows")
            .iter()
            .map(|r| r["observe"]["code"].as_str().expect("code"))
            .collect();
        assert_eq!(codes.iter().filter(|c| **c == AI_NO_FILE).count(), 2);
        assert_eq!(
            codes.iter().filter(|c| **c == STOCK_GRADE_NOT_SA).count(),
            1
        );
        // The desk never creates the store.
        assert!(!t.root.join(store::DB_FILE).exists());
    }

    #[test]
    fn ai_selection_during_a_run_says_the_review_is_running() {
        let t = temp("running");
        fixture(&t, false);
        let conn = store::open_path(&t.root.join(store::DB_FILE)).expect("store");
        store::start_run(&conn, "run-2", "KR", "2026-11-02", 5_000, "m", "p").expect("run");
        drop(conn);
        let (data, _) = read(
            &t.root,
            &runtime(&t),
            &names(),
            Some("KR"),
            Some("2026-11-02"),
            NOW_US,
            None,
        )
        .expect("read");
        assert_eq!(data["running"]["status"], "RUNNING");
        assert_eq!(data["run"]["status"], "PARTIAL");
        let s = data["rows"]
            .as_array()
            .expect("rows")
            .iter()
            .find(|r| r["instrument_id"] == "005930")
            .expect("row");
        assert_eq!(s["observe"]["code"], AI_RUNNING);
    }

    #[test]
    fn ai_selection_a_run_with_no_end_long_past_its_start_is_stalled_not_running() {
        let t = temp("stalled");
        fixture(&t, false);
        let conn = store::open_path(&t.root.join(store::DB_FILE)).expect("store");
        store::start_run(&conn, "run-2", "KR", "2026-11-02", 5_000, "m", "p").expect("run");
        drop(conn);
        let now_us = 5_000 + RUN_STALLED_AFTER_US + 1;
        let (data, _) = read(
            &t.root,
            &runtime(&t),
            &names(),
            Some("KR"),
            Some("2026-11-02"),
            now_us,
            None,
        )
        .expect("read");
        assert!(data["running"].is_null());
        assert_eq!(data["stalled"]["status"], "RUNNING");
        let s = data["rows"]
            .as_array()
            .expect("rows")
            .iter()
            .find(|r| r["instrument_id"] == "005930")
            .expect("row");
        // Not "검수 중" forever: the row falls to its real cause.
        assert_eq!(s["observe"]["code"], AI_NO_FILE);
    }

    #[test]
    fn ai_selection_detail_resolves_sentences_picks_and_grades() {
        let t = temp("detail");
        fixture(&t, true);
        let (data, _) = detail(
            &t.root,
            &runtime(&t),
            &names(),
            Key {
                market: Some("KR"),
                symbol: Some("005930"),
                setup: Some("PB_PULL"),
                session: Some("2026-11-02"),
            },
            NOW_US,
            None,
        )
        .expect("detail");
        let review = &data["review"];
        assert_eq!(review["grade"], "WATCH");
        assert_eq!(review["reviewed_grade"], "FINAL");
        assert_eq!(review["demoted_by_pm"], true);
        assert_eq!(review["pm"]["keep"], false);
        assert_eq!(review["pm"]["reason"]["text"], "같은 업종 후보와 겹침.");
        assert_eq!(review["inputs_unread"], 1);
        let thesis = &review["sections"]["thesis"][0];
        assert_eq!(thesis["facts"].as_array().expect("f").len(), 2);
        // A card measure is named in Korean, never by its id.
        assert_eq!(
            thesis["facts"][1]["label"],
            facts::measure_name("rvol_tod").expect("n")
        );
        assert!(!thesis.to_string().contains("rvol_tod"));
        // A cited id the store does not hold is counted, not shown.
        assert_eq!(review["sections"]["bear_case"][0]["facts_unresolved"], 1);
        // Code-valued facts carry their code for the desk's term table.
        let bot = &review["sections"]["bot_view"][0]["facts"];
        assert_eq!(bot[0]["code"]["kind"], "SETUP");
        assert_eq!(bot[0]["code"]["code"], "PB_PULL");
        assert_eq!(bot[1]["code"]["codes"], json!(["S06@1.6.0", "S12@1.6.0"]));
        // An event with no words is dropped; a negative day count is no count.
        assert_eq!(review["event_risk"].as_array().expect("e").len(), 1);
        assert_eq!(review["event_risk"][0]["days_to_event"], 9);
        // The scenario before and after: the batch's own check (adjust_check), never re-resolved
        // here — the moved stop, the kept X, the rule it breaks in its stored words.
        let sc = &data["scenario"];
        assert_eq!(sc["before"]["entry"], "70000");
        assert_eq!(sc["before"]["invalidation"], "68000");
        assert_eq!(sc["before"]["targets"], json!(["76000"]));
        assert_eq!(sc["before"]["ladder"], json!(["69000"]));
        assert_eq!(sc["after"]["entry"], "70000");
        assert_eq!(sc["after"]["invalidation"], "68000");
        assert_eq!(sc["after"]["stop"], "66500");
        assert_eq!(sc["after"]["targets"], json!(["76000"]));
        assert_eq!(sc["checked_before"]["stop"], "67000");
        assert_eq!(sc["changed"], json!(["stop"]));
        assert_eq!(sc["valid"], false);
        assert_eq!(sc["failures"][0]["code"], "X_ROOM");
        assert!(
            sc["failures"][0]["text"]
                .as_str()
                .expect("t")
                .starts_with("진입−무효선")
        );
        assert!((sc["risk_pct"].as_f64().expect("risk") - 5.0).abs() < 1e-9);
        assert!(
            sc["applied_reason"]["text"]
                .as_str()
                .expect("t")
                .contains("통과하지 못해")
        );
        assert_eq!(sc["reason"]["text"], "손절을 밴드 아래로.");
        assert_eq!(sc["applied"], false);
        assert_eq!(sc["changed_since_review"], false);
        // The grades' reasons.
        let stock = &data["grades"]["stock"];
        assert_eq!(stock["grade"], "S");
        assert_eq!(stock["from"], "ROW");
        assert_eq!(stock["score_ppm"], 860_000);
        assert_eq!(stock["missing"][0]["item"], "news_tone");
        let card = &data["grades"]["card"];
        assert_eq!(card["grade"], "A");
        // Known measures first by f × w: the story item (0.9 × 0.5) before rvol_tod (0.8 × 0.3).
        assert_eq!(card["measures"][0]["item"], "earn_growth");
        assert!(card["measures"][0]["name"].is_null());
        assert_eq!(
            card["measures"][1]["name"],
            facts::measure_name("rvol_tod").expect("n")
        );
        assert_eq!(card["measures"][2]["known"], false);
        assert!(!data.to_string().contains("claude"));
        // An unknown key is 404; a missing row has no review and says why.
        assert!(matches!(
            detail(
                &t.root,
                &runtime(&t),
                &names(),
                Key {
                    market: Some("KR"),
                    symbol: Some("999999"),
                    setup: Some("PB_PULL"),
                    session: Some("2026-11-02")
                },
                NOW_US,
                None
            ),
            Err(Refused::NotFound(_))
        ));
        let (missing, _) = detail(
            &t.root,
            &runtime(&t),
            &names(),
            Key {
                market: Some("KR"),
                symbol: Some("000660"),
                setup: Some("PB_BRK"),
                session: Some("2026-11-02"),
            },
            NOW_US,
            None,
        )
        .expect("missing");
        assert!(missing["review"].is_null());
        assert_eq!(
            missing["review_blank_reason"]["text"],
            "AI 검수 시간 초과 — 규칙대로 진행"
        );
        assert!(missing["scenario"]["after"].is_null());
    }

    #[test]
    fn ai_selection_list_of_ninety_rows_stays_small() {
        let t = temp("size");
        let conn = Connection::open(t.state.join("runtime.sqlite")).expect("db");
        conn.execute_batch(DDL).expect("ddl");
        conn.pragma_update(
            None,
            "user_version",
            stock_domain::sqlite::RUNTIME_SCHEMA_VERSION,
        )
        .expect("generation");
        for i in 0..90 {
            insert(
                &conn,
                &format!("{:06}", 100_000 + i),
                "S06@1.6.0",
                if i % 2 == 0 { "PB_PULL" } else { "PB_BRK" },
                500_000 + i64::from(i) * 1_000,
                Some(if i % 3 == 0 { "B" } else { "A" }),
                50_000,
            );
        }
        drop(conn);
        let (data, _) = read(
            &t.root,
            &runtime(&t),
            &names(),
            Some("KR"),
            Some("2026-11-02"),
            NOW_US,
            None,
        )
        .expect("read");
        assert_eq!(data["rows"].as_array().expect("rows").len(), 90);
        let bytes = crate::surface_http::envelope::canonical_json(&data).len();
        println!("ai_selection list, 90 rows: {bytes} bytes");
        assert!(bytes < 200_000, "{bytes}");
    }

    #[test]
    fn ai_selection_defaults_to_the_next_session_with_rows_and_refuses_a_bad_one() {
        let t = temp("session");
        fixture(&t, true);
        // 2026-11-01 12:00 KST: the next session with rows is 11-02.
        let now_us = 1_793_502_000_000_000;
        let (data, _) = read(
            &t.root,
            &runtime(&t),
            &names(),
            Some("KR"),
            None,
            now_us,
            None,
        )
        .expect("read");
        assert_eq!(data["session"], "2026-11-02");
        assert_eq!(data["session_basis"], "NEXT_WITH_ROWS");
        // After the last session with rows: no session, said — not an error.
        let later_us = 1_794_000_000_000_000;
        let (none, _) = read(
            &t.root,
            &runtime(&t),
            &names(),
            Some("KR"),
            None,
            later_us,
            None,
        )
        .expect("none");
        assert!(none["session"].is_null());
        assert_eq!(none["rows"], json!([]));
        assert!(matches!(
            read(
                &t.root,
                &runtime(&t),
                &names(),
                Some("KR"),
                Some("11/02"),
                NOW_US,
                None
            ),
            Err(Refused::Invalid("INVALID_SESSION", _))
        ));
        assert!(matches!(
            read(
                &t.root,
                &runtime(&t),
                &names(),
                Some("JP"),
                None,
                NOW_US,
                None
            ),
            Err(Refused::Invalid("INVALID_MARKET", _))
        ));
    }

    #[test]
    fn every_score_table_measure_has_a_korean_name() {
        use stock_strategy::playbook::score;
        let mut ids: Vec<&str> = score::all_tables()
            .into_iter()
            .flat_map(|(_, _, rows)| rows.iter().map(|r| r.id))
            .chain(
                score::all_tables_v2()
                    .into_iter()
                    .flat_map(|(_, t)| t.rows.iter().map(|r| r.id)),
            )
            .chain(
                score::all_tables_v3()
                    .into_iter()
                    .flat_map(|(_, t)| t.rows.iter().map(|r| r.id)),
            )
            .collect();
        ids.sort_unstable();
        ids.dedup();
        let unnamed: Vec<&str> = ids
            .into_iter()
            .filter(|id| facts::measure_name(id).is_none())
            .collect();
        assert!(unnamed.is_empty(), "{unnamed:?}");
    }

    #[test]
    fn a_source_loses_its_internal_name_only() {
        assert_eq!(source_words("러너 후보 행 (candidate_day)"), "러너 후보 행");
        assert_eq!(source_words("러너 시나리오 (factory v2)"), "러너 시나리오");
        assert_eq!(
            source_words("레벨 메뉴 (코드 계산 — 데스크 D1 차트·시나리오)"),
            "레벨 메뉴 (코드 계산 — 데스크 D1 차트·시나리오)"
        );
        assert_eq!(source_words("DART"), "DART");
    }
}
