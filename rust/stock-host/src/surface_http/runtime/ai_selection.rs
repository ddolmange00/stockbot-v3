//! `ui.ai_selection.v1` — the candidate ledger — `GET /api/v1/ai/selection?market=KR|US[&session=YYYY-MM-DD][&symbol=][&stage=A,B,…][&offset=&snapshot=]`
//! — and `ui.ai_selection_detail.v1` — `GET /api/v1/ai/selection/detail?market=&symbol=&setup=[&session=]`
//! (`plan/DESK-1101.md` §3-1 FR-1 · FR-2, §5-4; `plan/impl/DESK-1101-RUN.md` P1-2, P2-2): one row per
//! market, session and instrument, with the AI final selection beside it (최종 후보 · 관심 · 제외 · 관찰),
//! its stage ([`ledger`]) and one reason line — the rows every desk screen that shows candidates reads:
//! the 자동매매 › 후보 page (the whole ledger), the brief's 러너 후보 zone (`stage=` the stages that may
//! still enter) and the stock page's candidate block (`symbol=` its instrument's row). One candidate's
//! review in full is the detail. Read on request, every source read-only.
//!
//! | what | source |
//! |---|---|
//! | the session | `session=` (`session_basis` `REQUESTED`), else the desk's default ([`default_session`]): the market-local date's session if it has candidate rows (`MARKET_LOCAL_DATE` — KR Asia/Seoul, US America/New_York: the day's session stays until local midnight, after the close too), else the earliest later one with rows (`NEXT_WITH_ROWS` — a weekend, a holiday), else the newest earlier one (`LATEST_WITH_ROWS`); none at all = `NONE`. Not the batch's floor ([`candidates::session_floor`], next session from the close), which the batch and the runner keep. `previous_session` = the newest earlier session with an AI selection file, `next_session` = the earliest later session with candidate rows (the next session's prep, written after the close) |
//! | a row | one instrument of the session: its card setups — every `(symbol, setup)` as the AI batch reads them ([`candidates::read`]: `candidate_day` A/B with a scenario, the strategies of one setup one entry, the stock grade the row's own or the grade-fill record's) — and the runner's open candidates on it with no card row this session (`candidate_record`, any package: a watch-list candidate whose card is C/D or not yet scored, one still discovering, a held lot's), each a `setups[]` entry; `origin` `CARD` · `RUNNER` |
//! | the setups no runner candidate holds | not read (정민님 2026-11-03 L-1: the names outside automatic trading leave the 후보 page — the setup screen `/discover/setups` lists them); `scan` stays `SKIPPED` with why, `origin` `SCAN` no longer occurs |
//! | the AI verdict and its group | the runner's file of the session (`data/state/ai_selection/<M>-<session>.json`, [`AiSelectionFile`]) read at the request instant through the runner's own rule ([`admission`]): `FINAL` → 최종 후보 (its rank), `WATCH` → 관심, `REJECT` → 제외 — the PM pass's demotions included, which the stored review does not carry; no verdict → 관찰 with why: the stock grade is not S · A (never reviewed), the review is running, there is no file, the setup is not in it, or the review failed (the missing row's cause) — each but the first and the running one traded by the rule (`AI_FALLBACK_RULE`); a runner candidate with no card row has none (`NO_CARD_ROW`), a scan row no setup to carry one (its `wait` says why). A row's group is its lead setup's |
//! | the run | the batch's store (`data/state/ai_selection.sqlite`, opened read-only — the desk never creates it): the newest finished run of the session (status, start, end, its counts) and a newer one still running; the session's market read (regime, summary, the five readings — direction · sentiment · risk perception · flows · volatility expectation — the favoured and disfavoured setups by name, key risks; every sentence with the facts it cites) |
//! | a setup's list line and its review | the stored review the file's row names (`review_id`): `one_line` in the list; every sentence list, the event risks, the agreement and the scenario adjustment in the detail, each sentence with the facts it cites as the review stored them (`cited_json`: name, value, source, as-of — never the fact's id) |
//! | the runner state | each setup's candidate record (`candidate_record`, read-only through the §16 opener): candidate state, entry state, terminal reason, last entry step; the planner's gate preview from the day row; today's session bounds (`lists::day_of`) |
//! | stage · wait · lead · reason line | [`ledger`]: each setup's stage from those facts and what it waits on (a registry code and its words), the lead setup whose numbers the row states, the reason line (setup + the card's largest contributions + the wait) |
//! | entry `E` · current price | the lead setup's scenario `E`; the desk's mark of the instrument, read once per row ([`Book`]: the live quote, the sweep, the held print, else the last completed daily close, dated) and the distance in bp of the mark floored (the runner's `LEVEL_MINUS_MARK_BP_OF_MARK`) |
//! | list · ATR distance · AI verdict (정민님 2026-11-03 L-1) | `list` = `WATCHLIST` (워치리스트, automatic-trading targets: the lead setup's stage is not `OBSERVE` — the stock grade a new entry admits, a card row of the session with a scenario, the runner's candidate open, so neither invalidated nor expired) · `CANDIDATE` (후보: of those, the mark within [`RESTING_REACH_ATR_MILLI`] of `E` — the runner's resting-seat reach — or within [`SEATED_REACH_ATR_MILLI`] while the runner has seated it: entry `TRIGGERED` · `ORDER_PENDING`) · `null` (off the 후보 page, the lead's wait says why); `entry_distance_atr_milli` = `(mark − E) ÷ ATR` in thousandths, signed (`+` = the mark above `E` — opposite to `entry_distance_bp`'s `E − mark`), rounded as the runner's `hot_set::atr_milli`, the ATR the runner's `FEATURE.atr_14` recomputed off the lake's completed daily bars ([`Book::d1_atr`]) — no ATR = `WATCHLIST`, never `CANDIDATE`; `ai_verdict` = the lead's `FINAL` · `WATCH` · `REJECT`, else `RULE` (`rule_entry`), else `NONE` — a column, not a list |
//! | order | the lists (후보, 워치리스트, the rest), and in each the AI's finals by rank, then the rows the runner enters by its rule, then the card score (high first), then the key |
//! | counts | of the answer's rows: by list, by group (and of 관찰 the rows the runner enters by its rule — `rule_entry`: no AI verdict for a cause other than the stock grade or a running review), by stage, by origin |
//!
//! **Pages.** A computed ledger is kept for [`KEPT_US`] and served in pages of whole rows under the
//! envelope's page budget (`offset`, `snapshot`, `page` — the setup screen's form): a large ledger
//! (until 11-03 the US one with its scan rows) outgrows one envelope.
//!
//! The detail adds the scenario before and after the AI: the current scenario's `E` · `X` · `H` · target ·
//! ladder, and each AI pick resolved to its price and its level through the menu the review stored
//! (`KEEP` = the scenario's own); the runner trades the scenario's own numbers (stage 1 — the AI's
//! picks are shown, not applied). The three grades with their reasons: the AI's (confidence, agreement
//! with the bot), the stock grade's basis (score, coverage, the items it could not read), the setup card's
//! score and its measures. Its `row` is the instrument's ledger row, `setup` the setup's entry.
//!
//! Nothing here is a judgement: the verdicts, ranks and sentences are the batch's, the grades and scores
//! the runner's, the stages its states. A blank says why (AGENTS §3): no run, a store or a file that does
//! not read, a review the store does not hold.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;
use std::sync::{Arc, LazyLock, Mutex};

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
use stock_domain::numeric::Price;
use stock_strategy::playbook::ai_selection::{
    AI_NO_FILE, AiAdmission, AiFinalGrade, AiSelectionFile, admission,
};

use super::display::{AtrMiss, Book};
use super::ledger::{self, Ai, Runner, SetupFacts, Stage, Top, Wait};
use super::lists::day_of;
use super::pipeline;
use super::read::InstrumentMap;
use super::{
    Answer, NANOS_PER_MICRO, Opened, Refused, RuntimeConfig, SOURCE_KIND, at_ns, check_market,
    named, open_all, sql_refused,
};
use crate::composition::runner::{KR_BATCH_LEAD_NS, RESTING_REACH_ATR_MILLI, US_BATCH_LEAD_NS};
use crate::composition::valuation::decimal;
use crate::legacy_import::SourceStatus;
use crate::report::select::candidates::{self, Candidate};
use crate::report::select::config::SelectConfig;
use crate::report::select::{facts, store};
use crate::surface_http::analysis::{InstrumentReads, last, read_model};
use crate::surface_http::blank;
use crate::surface_http::blocking::Parts;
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
            let some = |key: &str| last(pairs, key).filter(|v| !v.is_empty());
            let ask = Ask {
                market: some("market"),
                session: some("session"),
                symbol: some("symbol"),
                stages: some("stage"),
            };
            let offset = offset_of(pairs)?;
            let key = format!(
                "{:?}|{:?}|{:?}|{:?}",
                ask.market, ask.session, ask.symbol, ask.stages
            );
            paged(key, some("snapshot"), offset, now_us, || {
                read(
                    store.repo_root(),
                    store.runtime_config(),
                    &store.names(),
                    ask,
                    now_us,
                    Some(store.instrument()),
                )
            })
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

/// `session_basis` of a session `session=` named.
pub const BASIS_REQUESTED: &str = "REQUESTED";
/// `session_basis` of the market-local date's own session (it has rows).
pub const BASIS_MARKET_LOCAL_DATE: &str = "MARKET_LOCAL_DATE";
/// `session_basis` of the earliest later session with rows (the local date has none: a weekend, a
/// holiday, rows not yet written).
pub const BASIS_NEXT_WITH_ROWS: &str = "NEXT_WITH_ROWS";
/// `session_basis` of the newest earlier session with rows (none from the local date on).
pub const BASIS_LATEST_WITH_ROWS: &str = "LATEST_WITH_ROWS";
/// `session_basis` when no session of the market has rows.
pub const BASIS_NONE: &str = "NONE";

/// The market-local calendar date at `now_ns` (KR Asia/Seoul, US America/New_York) — the desk's
/// day, which turns at local midnight, never at the close (정민님 2026-11-03: "오늘 11/3일인데 왜
/// 자꾸 세션이 넘어가버리지").
fn local_date(market: MarketId, now_ns: i64) -> NaiveDate {
    chrono::DateTime::<chrono::Utc>::from_timestamp_micros(now_ns.div_euclid(NANOS_PER_MICRO))
        .unwrap_or_default()
        .with_timezone(&stock_data::calendar::market_tz(market))
        .date_naive()
}

/// The session asked for, or the desk's default ([`default_session`]); `Ok(Err(why))` = no session
/// has rows.
fn session_of(
    config: &RuntimeConfig,
    market: &'static str,
    session: Option<&str>,
    now_ns: i64,
) -> Result<Result<(NaiveDate, &'static str), String>, Refused> {
    if let Some(text) = session {
        return NaiveDate::parse_from_str(text, "%Y-%m-%d")
            .map(|day| Ok((day, BASIS_REQUESTED)))
            .map_err(|_| {
                Refused::Invalid(
                    "INVALID_SESSION",
                    "session 은 YYYY-MM-DD(시장 현지 날짜)".into(),
                )
            });
    }
    default_session(config, market_of(market), now_ns)
}

/// The session the desk shows when none is named: the market-local date's ([`local_date`]) if it
/// has candidate rows, else the earliest later one with rows, else the newest earlier one — each
/// with its `session_basis`. A display rule only: the batch and the runner keep their own floor,
/// which moves to the next session at the close ([`candidates::session_floor`]); after the close the
/// desk still shows the day's session until local midnight, the next one a link away
/// (`next_session`).
fn default_session(
    config: &RuntimeConfig,
    market: MarketId,
    now_ns: i64,
) -> Result<Result<(NaiveDate, &'static str), String>, Refused> {
    let today = local_date(market, now_ns);
    match candidates::next_session(config, market, today) {
        Ok(day) if day == today => return Ok(Ok((day, BASIS_MARKET_LOCAL_DATE))),
        Ok(day) => return Ok(Ok((day, BASIS_NEXT_WITH_ROWS))),
        Err(why) if why.starts_with("AI_NO_SESSION") => {}
        Err(why) => return Err(Refused::Unavailable(why)),
    }
    match candidates::latest_session_before(config, market, today) {
        Ok(Some(day)) => Ok(Ok((day, BASIS_LATEST_WITH_ROWS))),
        Ok(None) => Ok(Err(format!(
            "AI_NO_SESSION: {} 후보 행이 있는 세션 없음 — 러너가 아직 후보 행을 쓰지 않았거나 러너 상태 폴더가 주어지지 않음",
            market.code()
        ))),
        Err(why) => Err(Refused::Unavailable(why)),
    }
}

/// The session after `session` that has candidate rows — the page's link forward (after the close
/// the next session's rows are already there while the desk still shows the day's) — or why none.
fn next_session_after(
    config: &RuntimeConfig,
    market: &'static str,
    session: NaiveDate,
) -> Result<String, Value> {
    let Some(after) = session.succ_opt() else {
        return Err(blank::not_applicable("이 세션 뒤 날짜 없음"));
    };
    match candidates::next_session(config, market_of(market), after) {
        Ok(day) => Ok(day.format("%Y-%m-%d").to_string()),
        Err(why) if why.starts_with("AI_NO_SESSION") => Err(blank::not_applicable(
            "이 세션 뒤에 후보 행이 있는 세션 없음",
        )),
        Err(why) => Err(blank::unjudgeable(
            format!("다음 세션을 찾지 못함 — {why}"),
            "러너 후보 행",
            "읽지 못함",
        )),
    }
}

/// The newest session before `session` the AI selection left a file of (`data/state/ai_selection/
/// <M>-<YYYY-MM-DD>.json`) — the one the page offers to look back at (정민님 2026-11-02: the day's
/// verdicts out of reach once the page moved on). `None` = no earlier file.
fn previous_session(root: &Path, market: &str, session: &str) -> Option<String> {
    let dir = store::day_path(root, market, session)
        .parent()?
        .to_path_buf();
    let prefix = format!("{market}-");
    std::fs::read_dir(dir)
        .ok()?
        .filter_map(Result::ok)
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter_map(|name| {
            let day = name
                .strip_prefix(&prefix)?
                .strip_suffix(".json")?
                .to_owned();
            NaiveDate::parse_from_str(&day, "%Y-%m-%d")
                .ok()
                .map(|_| day)
        })
        .filter(|day| day.as_str() < session)
        .max()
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
        STOCK_GRADE_NOT_SA => format!(
            "종목 등급 {} — AI 검수는 {} 종목만",
            c.stock_grade,
            crate::report::select::candidates::reviewed_grades(c.market).join("·")
        ),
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

/// Whether a 관찰 row of `code` enters by the runner's rule (`AI_FALLBACK_RULE`): the AI was to
/// review it and left no verdict (failed, out of budget, timed out, no file, not reviewed) — every
/// code [`observe_words`] ends with "규칙대로 진행". Not the stock grades the AI never reviews nor a
/// review still running.
fn rule_entry(code: &str) -> bool {
    !matches!(code, STOCK_GRADE_NOT_SA | STOCK_GRADE_UNGRADED | AI_RUNNING)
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

/// The runner's record of one candidate (`candidate_record`, read-only): its package, state, entry
/// state, terminal reason, scenario and last entry step.
#[derive(Clone, Debug)]
struct Rec {
    id: String,
    instrument: String,
    strategy: String,
    state: String,
    entry: Option<String>,
    terminal: Option<String>,
    scenario: Value,
    last_step_ns: Option<i64>,
}

/// The columns [`rec_of`] reads — a record whose JSON does not parse keeps its columns, its
/// scenario and last step blank.
const REC_COLUMNS: &str = "candidate_id, instrument_id, strategy_id || '@' || strategy_version, \
     state, entry_state, terminal_reason, \
     CASE WHEN json_valid(record_json) THEN json_extract(record_json, '$.scenario') END, \
     CASE WHEN json_valid(record_json) THEN json_extract(record_json, '$.last_step_at_ns') END";

fn rec_of(r: &rusqlite::Row<'_>) -> rusqlite::Result<Rec> {
    let scenario: Option<String> = r.get(6)?;
    Ok(Rec {
        id: r.get(0)?,
        instrument: r.get(1)?,
        strategy: r.get(2)?,
        state: r.get(3)?,
        entry: r.get(4)?,
        terminal: r.get(5)?,
        scenario: scenario
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or(Value::Null),
        last_step_ns: r.get(7)?,
    })
}

/// The deployments' open candidates (any package; the first deployment that holds an id) and the
/// records of `ids` that are not open — by id.
fn records(opened: &Opened, ids: &[String]) -> Result<BTreeMap<String, Rec>, Refused> {
    let mut out: BTreeMap<String, Rec> = BTreeMap::new();
    for (_, runtime, _) in &opened.deployments {
        let Some(conn) = runtime else { continue };
        let mut open = conn
            .prepare(&format!(
                "SELECT {REC_COLUMNS} FROM candidate_record WHERE state != 'CLOSED'"
            ))
            .map_err(sql_refused)?;
        for rec in open.query_map([], rec_of).map_err(sql_refused)? {
            let rec = rec.map_err(sql_refused)?;
            out.entry(rec.id.clone()).or_insert(rec);
        }
        let mut one = conn
            .prepare(&format!(
                "SELECT {REC_COLUMNS} FROM candidate_record WHERE candidate_id = ?1"
            ))
            .map_err(sql_refused)?;
        for id in ids {
            if out.contains_key(id) {
                continue;
            }
            if let Some(rec) = one
                .query_row(params![id], rec_of)
                .optional()
                .map_err(sql_refused)?
            {
                out.insert(id.clone(), rec);
            }
        }
    }
    Ok(out)
}

/// The session's C/D names (`candidate_day_names`): the card grade each fell to, by instrument. A
/// table that does not read (a generation before it) names none.
fn low_names(opened: &Opened, market: &str, session: &str) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for (_, runtime, _) in &opened.deployments {
        let Some(conn) = runtime else { continue };
        let Ok(mut stmt) = conn.prepare(
            "SELECT grade, symbols_json FROM candidate_day_names WHERE session = ?1 AND market = ?2",
        ) else {
            continue;
        };
        let Ok(rows) = stmt.query_map(params![session, market], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        }) else {
            continue;
        };
        for (grade, symbols) in rows.flatten() {
            for symbol in serde_json::from_str::<Vec<String>>(&symbols).unwrap_or_default() {
                out.entry(symbol).or_insert_with(|| grade.clone());
            }
        }
    }
    out
}

/// `(level − mark) × 10,000 ÷ mark` floored, the runner's distance.
fn distance_bp(level: Option<&str>, current: &Value) -> Option<i64> {
    super::scenario_board::bp_of_mark(level?, current["price"].as_str()?)
}

/// What every row of one read shares.
struct Ctx<'a> {
    market: &'static str,
    /// The session's AI selection deadline is still ahead (`config/ai_selection.v1.json`): a row
    /// with no AI file waits for the run, it does not enter by the rule yet.
    before_deadline: bool,
    ai: &'a AiSide,
    recs: &'a BTreeMap<String, Rec>,
    instruments: &'a InstrumentMap,
    names: &'a NameIndex,
    one_lines: &'a BTreeMap<String, String>,
    /// Today's regular session `(open, close)` on the deployment's calendar (an arm judged in it is
    /// today's — the runner's list rule).
    today: Option<(i64, i64)>,
    now_ns: i64,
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

/// How long before today's open an arm still counts as today's: the resting pass arms before the
/// open (KR from 08:30, US 08:25 ET — 30 and 65 minutes ahead), the previous session's last arm is
/// at least ~17 h older (DESK-1101 11-01: an entry armed before the open read "the session passed").
const ARMED_BEFORE_OPEN_NS: i64 = 6 * 3_600 * 1_000_000_000;

/// The ledger's view of a record ([`ledger::Runner`]).
fn runner_of<'r>(rec: &'r Rec, ctx: &Ctx<'_>) -> Runner<'r> {
    Runner {
        state: &rec.state,
        entry: rec.entry.as_deref(),
        terminal: rec.terminal.as_deref(),
        armed_today: armed_for_today(ctx.today, ctx.now_ns, rec.last_step_ns),
    }
}

/// Whether an arm judged at `step` is today's session's: before today's close and no earlier than
/// [`ARMED_BEFORE_OPEN_NS`] ahead of its open. `today = None` (no calendar) = not known as today's.
fn armed_for_today(today: Option<(i64, i64)>, now_ns: i64, step: Option<i64>) -> bool {
    today.is_some_and(|(open, close)| {
        now_ns < close && step.is_some_and(|step| step >= open.saturating_sub(ARMED_BEFORE_OPEN_NS))
    })
}

/// Why a setup with no card row has no AI verdict.
pub const NO_CARD_ROW: &str = "NO_CARD_ROW";

/// One setup of a ledger row: its wire form and what the row and the detail read of it.
struct SetupRow {
    json: Value,
    /// The day row's verdict (`None` = a runner candidate with no card row).
    verdict: Option<Verdict>,
    stage: Stage,
    wait: Wait,
    setup: Option<String>,
    /// The card's largest contributions (`None` = no card).
    top: Option<Vec<Top>>,
    ai_rank: Option<i64>,
    score: i64,
    distance: Option<i64>,
    key: String,
}

/// The state and gate cells of a setup and their reasons.
fn state_json(rec: Option<&Rec>) -> Value {
    rec.map_or(Value::Null, |r| {
        let mut state = json!({"candidate": r.state, "entry": r.entry, "terminal": r.terminal});
        blank::reason_nulls(&mut state, |key| match key {
            "entry" => blank::not_applicable("진입 기계 상태 없음 — 셋업 준비 전이거나 종결"),
            "terminal" => blank::not_applicable("종결되지 않은 후보"),
            _ => blank::unjudgeable(
                format!("후보 기록에 {key} 없음"),
                "candidate_record",
                "값 없음",
            ),
        });
        state
    })
}

/// The setup's scenario levels: entry `E`, structure floor `X`, stop `H`, target.
fn levels(scenario: &Value) -> [(&'static str, Option<String>); 4] {
    [
        ("entry", coordinate(scenario, "entry")),
        ("invalidation", coordinate(scenario, "structure_floor")),
        ("stop", coordinate(scenario, "stop")),
        ("target", coordinate(scenario, "target")),
    ]
}

/// The reasons of a setup's blank cells.
fn setup_blanks(out: &mut Value, store_why: Option<&String>) {
    blank::reason_nulls(&mut out["ai"], |key| match key {
        "rank" => blank::not_applicable("순위는 최종 후보에만"),
        "one_line" => match store_why {
            Some(why) => blank::unjudgeable(why.clone(), "AI 선정 저장소", "읽지 못함"),
            None => blank::unjudgeable(
                "AI 선정 저장소에 이 검수의 한 줄이 없음",
                "AI 선정 저장소",
                "값 없음",
            ),
        },
        _ => blank::unjudgeable(format!("AI 판정에 {key} 없음"), "AI 선정 파일", "값 없음"),
    });
    blank::reason_nulls(&mut out["gate"], |_| {
        blank::not_applicable("관문 미리보기가 코드를 남기지 않음")
    });
    let no_card = out["setup"].is_null();
    blank::reason_nulls(out, |key| match key {
        "setup" | "setup_name" | "card_grade" | "score_ppm" | "top" => {
            blank::not_applicable("이 세션 A·B 셋업 카드 행이 없는 러너 후보")
        }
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
        "gate" if no_card => blank::not_applicable("카드 행이 없어 관문 미리보기도 없음"),
        "gate" => blank::not_applicable("러너가 이 후보의 관문을 아직 미리보지 않음"),
        "entry" if no_card => blank::not_applicable("시나리오가 아직 없는 후보"),
        "entry" => blank::unjudgeable("시나리오에 진입가 없음", "candidate_day", "값 없음"),
        "invalidation" => blank::not_applicable("이 시나리오는 구조 무효선 X 를 얼리지 않음"),
        "stop" => blank::not_applicable("시나리오에 손절가 없음"),
        "target" => blank::not_applicable("시나리오에 목표가 없음"),
        "entry_distance_bp" => blank::unjudgeable(
            "진입가 또는 기준가가 없어 거리를 잴 수 없음",
            "기준가",
            "값 없음",
        ),
        _ => blank::unjudgeable(format!("후보 행에 {key} 없음"), "candidate_day", "값 없음"),
    });
}

/// One card setup (`c`, its verdict `v`) of a ledger row, its distance read off the row's mark.
fn setup_entry(c: &Candidate, v: Verdict, current: &Value, ctx: &Ctx<'_>) -> SetupRow {
    let lv = levels(&c.scenario);
    let distance = distance_bp(lv[0].1.as_deref(), current);
    let candidate = candidate_id(&c.scenario);
    let rec = candidate.as_ref().and_then(|id| ctx.recs.get(id));
    let waiting_run =
        matches!(&v, Verdict::Observe(code) if *code == AI_NO_FILE && ctx.before_deadline);
    let words = match &v {
        Verdict::Observe(_) if waiting_run => {
            "AI 선정 전 — 마감 전에 결과가 오면 반영, 없으면 규칙대로".to_owned()
        }
        Verdict::Observe(code) => observe_words(code, c),
        Verdict::Reviewed { .. } => String::new(),
    };
    let (group, ai, observe, ai_kind, ai_rank) = match &v {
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
            match grade {
                AiFinalGrade::Final => Ai::Final,
                AiFinalGrade::Watch => Ai::Watch,
                AiFinalGrade::Reject => Ai::Reject,
            },
            rank.map(i64::from),
        ),
        Verdict::Observe(code) => (
            "OBSERVE",
            Value::Null,
            json!({"code": code, "text": words}),
            Ai::None {
                code,
                words: &words,
            },
            None,
        ),
    };
    let sf = SetupFacts {
        market: ctx.market,
        stock_grade: Some(&c.stock_grade),
        ai: ai_kind,
        runner: rec.map(|r| runner_of(r, ctx)),
        gate: c
            .gate_verdict
            .as_deref()
            .map(|verdict| (verdict, c.gate_codes.as_deref())),
    };
    let (stage, wait) = ledger::setup_stage(&sf);
    let top = ledger::top_measures(&c.indicators, c.score_ppm, c.p_ppm, c.s_ppm, c.w_ppm);
    let key = format!("{}|{}", c.symbol, c.setup);
    let mut out = json!({
        "key": key,
        "setup": c.setup,
        "setup_name": facts::setup_name(&c.setup),
        "candidate_id": candidate,
        "strategies": c.strategies,
        "card_grade": c.card_grade,
        "score_ppm": c.score_ppm,
        "group": group,
        "rule_entry": !waiting_run && matches!(&v, Verdict::Observe(code) if rule_entry(code)),
        "ai": ai,
        "observe": observe,
        "state": state_json(rec),
        "gate": c.gate_verdict.as_ref().map(|verdict| json!({
            "verdict": verdict, "codes": c.gate_codes,
        })),
        "entry_distance_bp": distance,
        "stage": stage.code(),
        "wait": wait.json(),
        "top": top.iter().map(Top::json).collect::<Vec<_>>(),
    });
    for (name, price) in lv {
        out[name] = json!(price);
    }
    setup_blanks(&mut out, ctx.ai.store_why.as_ref());
    SetupRow {
        json: out,
        verdict: Some(v),
        stage,
        wait,
        setup: Some(c.setup.clone()),
        top: Some(top),
        ai_rank,
        score: c.score_ppm,
        distance,
        key,
    }
}

/// A runner candidate on the instrument with no card row this session (module doc): its record's
/// stage, scenario levels and why it has no AI verdict; `low` = its C/D card grade of the session.
fn record_entry(rec: &Rec, low: Option<&str>, current: &Value, ctx: &Ctx<'_>) -> SetupRow {
    let lv = levels(&rec.scenario);
    let distance = distance_bp(lv[0].1.as_deref(), current);
    let sf = SetupFacts {
        market: ctx.market,
        stock_grade: None,
        ai: Ai::NoCard { grade: low },
        runner: Some(runner_of(rec, ctx)),
        gate: None,
    };
    let (stage, wait) = ledger::setup_stage(&sf);
    let key = format!("{}|{}", rec.instrument, rec.id);
    let mut out = json!({
        "key": key,
        "setup": null,
        "setup_name": null,
        "candidate_id": rec.id,
        "strategies": [rec.strategy],
        "card_grade": null,
        "score_ppm": null,
        "group": "OBSERVE",
        "rule_entry": false,
        "ai": null,
        "observe": {
            "code": NO_CARD_ROW,
            "text": "이 세션 A·B 셋업 카드 행 없음 — AI 검수 대상 아님",
        },
        "state": state_json(Some(rec)),
        "gate": null,
        "entry_distance_bp": distance,
        "stage": stage.code(),
        "wait": wait.json(),
        "top": null,
    });
    for (name, price) in lv {
        out[name] = json!(price);
    }
    setup_blanks(&mut out, ctx.ai.store_why.as_ref());
    SetupRow {
        json: out,
        verdict: None,
        stage,
        wait,
        setup: None,
        top: None,
        ai_rank: None,
        score: 0,
        distance,
        key,
    }
}

/// The instrument's stock grade as a row states it: `(grade, from, record day)`.
type StockGrade = (String, &'static str, Option<String>);

/// `list` 후보 (module doc).
pub const LIST_CANDIDATE: &str = "CANDIDATE";
/// `list` 워치리스트 (module doc).
pub const LIST_WATCHLIST: &str = "WATCHLIST";
/// How far from `E` a seated name stays a candidate, in thousandths of the ATR: the runner's reach
/// ([`RESTING_REACH_ATR_MILLI`]) and L-1's 0.2 ATR margin, so a name the runner placed does not
/// leave the list on a tick past 1.5.
pub const SEATED_REACH_ATR_MILLI: i64 = RESTING_REACH_ATR_MILLI as i64 + 200;

/// A row's list (module doc) from its lead setup's stage, its runner entry state and the signed
/// distance of the mark from `E` in thousandths of the ATR (`None` = not read).
fn list_of(stage: Stage, entry: Option<&str>, milli: Option<i64>) -> Option<&'static str> {
    if stage == Stage::Observe {
        return None;
    }
    let reach = if matches!(entry, Some("TRIGGERED" | "ORDER_PENDING")) {
        SEATED_REACH_ATR_MILLI
    } else {
        i64::from(RESTING_REACH_ATR_MILLI)
    };
    Some(match milli {
        Some(milli) if milli.abs() <= reach => LIST_CANDIDATE,
        _ => LIST_WATCHLIST,
    })
}

/// A decimal price as the desk writes it, as a [`Price`].
fn price_of(text: Option<&str>) -> Option<Price> {
    let (raw, scale) = super::display::parse_decimal(text?)?;
    Price::new(i64::try_from(raw).ok()?, scale).ok()
}

/// `(mark − E) ÷ atr` in thousandths, signed (`+` = the mark above `E`), its size the runner's
/// rounding (`hot_set::atr_milli`); `None` when the ATR is not positive.
fn atr_distance_milli(mark: Price, entry: Price, atr: Price) -> Option<i64> {
    let size =
        crate::composition::hot_set::atr_milli(mark, entry, Some(stock_data::bar::to_f64(atr)))?;
    let above = stock_data::bar::to_f64(mark) >= stock_data::bar::to_f64(entry);
    Some(if above {
        i64::from(size)
    } else {
        -i64::from(size)
    })
}

/// The row's AI verdict word (module doc): its lead setup's.
fn ai_verdict(lead: &Value) -> &'static str {
    match lead["ai"]["grade"].as_str() {
        Some("FINAL") => "FINAL",
        Some("WATCH") => "WATCH",
        Some("REJECT") => "REJECT",
        _ if lead["rule_entry"] == Value::Bool(true) => "RULE",
        _ => "NONE",
    }
}

/// The cells a row copies from its lead setup (module doc) — each with its blank reason.
const LEAD_CELLS: [&str; 7] = [
    "setup",
    "setup_name",
    "card_grade",
    "score_ppm",
    "entry",
    "entry_distance_bp",
    "rule_entry",
];

/// One ledger row (module doc) of `instrument`: its setups, the lead's numbers, the stock grade,
/// the mark and the reason line.
fn ledger_row(
    instrument: &str,
    entries: Vec<SetupRow>,
    stock: StockGrade,
    current: Value,
    atr: Option<Result<(Price, String), AtrMiss>>,
    ctx: &Ctx<'_>,
) -> (Value, Vec<(String, Verdict)>) {
    let order: Vec<(Stage, Option<i64>, i64, &str)> = entries
        .iter()
        .map(|e| (e.stage, e.ai_rank, e.score, e.key.as_str()))
        .collect();
    let lead = ledger::lead_of(&order).unwrap_or(0);
    let symbol = ctx
        .instruments
        .symbol(instrument)
        .map(str::to_owned)
        .or_else(|| (!ctx.instruments.configured()).then(|| instrument.to_owned()));
    let (name, name_why) = named(ctx.names, Some(ctx.market), symbol.as_deref());
    let l = &entries[lead];
    let line = ledger::reason_line(
        l.setup.as_deref(),
        l.top.as_deref(),
        l.stage,
        &l.wait,
        l.distance,
    );
    let (grade, from, day) = stock;
    // The list and the ATR distance (module doc): the lead's `E`, the row's mark, the ATR.
    let entry = price_of(l.json["entry"].as_str());
    let mark = price_of(current["price"].as_str());
    let (milli, milli_why) = match (&atr, entry, mark) {
        (None, ..) => (
            None,
            blank::not_applicable("자동매매 대상 밖 — ATR 거리를 재지 않음"),
        ),
        // The facts book is being built (O-23): the answer does not wait for it.
        (Some(Err(AtrMiss::Building(why))), ..) => {
            (None, blank::not_ready(why.clone(), None, None, ""))
        }
        (Some(Err(AtrMiss::Absent(why))), ..) => (
            None,
            blank::unjudgeable(
                format!("ATR(14) 없음 — {why}"),
                "lake 완료 일봉 ATR(14)",
                "값 없음",
            ),
        ),
        (Some(Ok(_)), None, _) => (
            None,
            blank::unjudgeable("진입가가 없어 ATR 거리를 잴 수 없음", "시나리오", "값 없음"),
        ),
        (Some(Ok(_)), _, None) => (
            None,
            blank::unjudgeable("기준가가 없어 ATR 거리를 잴 수 없음", "기준가", "값 없음"),
        ),
        (Some(Ok((value, _))), Some(entry), Some(mark)) => {
            match atr_distance_milli(mark, entry, *value) {
                Some(milli) => (Some(milli), Value::Null),
                None => (
                    None,
                    blank::unjudgeable("ATR 이 0 이하", "lake 완료 일봉 ATR(14)", "0 이하"),
                ),
            }
        }
    };
    let list = list_of(l.stage, l.json["state"]["entry"].as_str(), milli);
    let list_why = blank::not_applicable(format!("자동매매 대상 밖 — {}", l.wait.text));
    // The ATR as the row states it: at the price's decimals (the statistic keeps up to six).
    let (atr_text, atr_day) = match &atr {
        Some(Ok((value, day))) => {
            let places = entry.or(mark).map_or(value.scale(), |price| price.scale());
            (
                Some(format!(
                    "{:.*}",
                    usize::from(places),
                    stock_data::bar::to_f64(*value)
                )),
                Some(day.clone()),
            )
        }
        _ => (None, None),
    };
    let mut out = json!({
        "key": instrument,
        "list": list,
        "ai_verdict": ai_verdict(&l.json),
        "entry_distance_atr_milli": milli,
        "atr": atr_text,
        "atr_day": atr_day,
        "origin": if entries.iter().any(|e| e.setup.is_some()) { "CARD" } else { "RUNNER" },
        "instrument_id": instrument,
        "symbol": symbol,
        "name": name,
        "stage": l.stage.code(),
        "group": l.json["group"],
        "lead": lead,
        "stock_grade": grade,
        "stock_grade_from": from,
        "stock_grade_day": day,
        "current": current,
        "wait": l.wait.json(),
        "reason_line": line,
        "scan": [],
    });
    for cell in LEAD_CELLS {
        out[cell] = l.json[cell].clone();
        let why = format!("{cell}_blank_reason");
        if let Some(reason) = l.json.get(&why) {
            out[why.as_str()] = reason.clone();
        }
    }
    blank::reason_nulls(&mut out, |key| match key {
        "symbol" | "name" => blank::unjudgeable(
            name_why
                .clone()
                .unwrap_or_else(|| "배포 설정 종목 지도·종목 사전에 이 종목이 없음".to_owned()),
            "배포 설정 · 종목 사전",
            "값 없음",
        ),
        "stock_grade_day" => blank::not_applicable("등급 보완 기록에서 읽은 등급이 아님"),
        "list" => list_why.clone(),
        "entry_distance_atr_milli" => milli_why.clone(),
        "atr" | "atr_day" => match &atr {
            Some(Err(_)) => milli_why.clone(),
            _ => blank::not_applicable("자동매매 대상 밖 — ATR 을 읽지 않음"),
        },
        _ => blank::unjudgeable(format!("장부 행에 {key} 없음"), "후보 장부", "값 없음"),
    });
    let mut verdicts = Vec::new();
    let mut setups = Vec::with_capacity(entries.len());
    for e in entries {
        if let Some(v) = e.verdict {
            verdicts.push((e.key, v));
        }
        setups.push(e.json);
    }
    out["setups"] = Value::Array(setups);
    (out, verdicts)
}

/// The rows' order (module doc): the lists — 후보, 워치리스트, then the rows off the 후보 page —
/// and in each the AI's finals by rank, the rows the runner enters by its rule, the others; then
/// the card score (high first), the stock grade, the card rows before the runner's, the key.
fn order_key(row: &Value) -> (u8, u8, i64, i64, u8, u8, String) {
    let list = match row["list"].as_str() {
        Some(LIST_CANDIDATE) => 0,
        Some(LIST_WATCHLIST) => 1,
        _ => 2,
    };
    let (verdict, rank) = match row["ai_verdict"].as_str() {
        Some("FINAL") => {
            let lead = row["lead"]
                .as_u64()
                .and_then(|i| row["setups"].get(usize::try_from(i).ok()?));
            let rank = lead
                .and_then(|l| l["ai"]["rank"].as_i64())
                .unwrap_or(i64::MAX);
            (0, rank)
        }
        Some("RULE") => (1, 0),
        _ => (2, 0),
    };
    let grade = match row["stock_grade"].as_str() {
        Some("S") => 0,
        Some("A") => 1,
        Some("B") => 2,
        Some("C") => 3,
        _ => 4,
    };
    let origin = match row["origin"].as_str() {
        Some("CARD") => 0,
        Some("RUNNER") => 1,
        _ => 2,
    };
    (
        list,
        verdict,
        rank,
        -row["score_ppm"].as_i64().unwrap_or(0),
        grade,
        origin,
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
pub(crate) fn desk_fact(e: &Value) -> Value {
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
pub(crate) fn cited_by_id(cited: &Value) -> BTreeMap<String, Value> {
    cited
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|e| Some((e["id"].as_str()?.to_owned(), e.clone())))
        .collect()
}

/// A stored sentence (`{text, evidence[]}`) with its facts resolved (`facts`), `None` for one with
/// no words.
pub(crate) fn sentence(s: &Value, cited: &BTreeMap<String, Value>) -> Option<Value> {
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

pub(crate) fn sentences(list: &Value, cited: &BTreeMap<String, Value>) -> Vec<Value> {
    list.as_array()
        .into_iter()
        .flatten()
        .filter_map(|s| sentence(s, cited))
        .collect()
}

// ── the header ──────────────────────────────────────────────────────────────

pub(super) fn run_json(run: &store::RunRow) -> Value {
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

/// The runner's card rows of `market`'s `session` (`candidate_day`): how many, the first stated,
/// the last updated — the pipeline's `cards` ([`pipeline`]).
fn card_rows(opened: &Opened, market: &str, session: &str) -> Result<pipeline::Cards, String> {
    let mut out = pipeline::Cards::default();
    let mut read_any = false;
    for (_, runtime, _) in &opened.deployments {
        let Some(conn) = runtime else { continue };
        let (rows, first, last): (i64, Option<i64>, Option<i64>) = conn
            .query_row(
                "SELECT COUNT(*), MIN(first_seen_ns), MAX(updated_ns) FROM candidate_day \
                 WHERE market = ?1 AND session = ?2",
                params![market, session],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .map_err(|e| format!("러너 카드 행(candidate_day)을 읽지 못함 — {e}"))?;
        read_any = true;
        out.rows += rows;
        out.first_ns = match (out.first_ns, first) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        out.last_ns = out.last_ns.max(last);
    }
    if read_any {
        Ok(out)
    } else {
        Err("러너 상태 DB(runtime.sqlite)가 열리지 않음".to_owned())
    }
}

/// The instant of the runner's pre-open order batch of `market`'s `session` — its own rule
/// (`composition::runner::resting::pre_open_batch`): the pre-open window's close on the
/// deployment's calendar less [`KR_BATCH_LEAD_NS`] · [`US_BATCH_LEAD_NS`]; or why none.
fn batch_at(config: &RuntimeConfig, market: &str, session: NaiveDate) -> Result<i64, String> {
    let id = market_of(market);
    let (shadow, _) = crate::surface_http::outlook::shadow(config)?;
    let calendar = shadow
        .market_calendar(id)
        .ok_or_else(|| format!("배포 설정(--shadow-config)에 {market} 거래소 달력 없음"))?;
    let window = crate::execution::extended_hours::pre_open_window(calendar.as_ref(), session)
        .ok_or_else(|| format!("{session} 은 {market} 거래일이 아님 — 장전 일괄 없음"))?;
    let lead = match id {
        MarketId::Kr => KR_BATCH_LEAD_NS,
        MarketId::Us => US_BATCH_LEAD_NS,
    };
    Ok(window.close_ns.saturating_sub(lead))
}

/// The session's pipeline block ([`pipeline`]) from what the ledger read.
fn pipeline_json(
    root: &Path,
    config: &RuntimeConfig,
    opened: &Opened,
    market: &'static str,
    session: NaiveDate,
    ai: &AiSide,
    now_ns: i64,
) -> Value {
    let day = session.format("%Y-%m-%d").to_string();
    let tasks = pipeline::tasks_dir();
    pipeline::block(&pipeline::Inputs {
        root,
        market,
        session,
        now_ns,
        tasks: tasks.as_deref(),
        cards: card_rows(opened, market, &day),
        ai: pipeline::AiRun {
            finished: ai
                .finished()
                .map(|r| (r.status.clone(), r.started_at_us, r.finished_at_us)),
            running_since_us: ai.running().map(|r| r.started_at_us),
            stalled_since_us: ai.stalled().map(|r| r.started_at_us),
            deadline_us: SelectConfig::load(root)
                .and_then(|cfg| cfg.deadline_us(market_of(market), session))
                .ok(),
        },
        batch: batch_at(config, market, session),
    })
}

/// One list request (module doc).
#[derive(Clone, Copy, Debug, Default)]
pub struct Ask<'a> {
    /// `KR` · `US`.
    pub market: Option<&'a str>,
    /// `YYYY-MM-DD`, else the desk's default ([`default_session`]).
    pub session: Option<&'a str>,
    /// One instrument's row — the runner's instrument id or its symbol (the stock page).
    pub symbol: Option<&'a str>,
    /// `STAGE,STAGE,…` — the rows of these stages only (the brief).
    pub stages: Option<&'a str>,
}

/// The stages a request names ([`Ask::stages`]); an unknown one is refused.
fn stages_of(text: Option<&str>) -> Result<Option<Vec<Stage>>, Refused> {
    let Some(text) = text else { return Ok(None) };
    text.split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|code| {
            Stage::of_code(code).ok_or_else(|| {
                Refused::Invalid(
                    "INVALID_STAGE",
                    format!(
                        "stage 는 {} 중 쉼표로 — 받은 값 {code:?}",
                        ledger::STAGES.join(" · ")
                    ),
                )
            })
        })
        .collect::<Result<Vec<_>, _>>()
        .map(Some)
}

/// Everything a read of one session shares: the ledger rows, the card setups' verdicts by setup
/// key, the AI side, the files.
struct Session {
    day: NaiveDate,
    basis: &'static str,
    /// The per-name daily facts book as the rows read it (`atr_book`, O-23); `None` = no lake.
    atr_book: Option<Value>,
    cands: Vec<Candidate>,
    rows: Vec<Value>,
    verdicts: BTreeMap<String, Verdict>,
    ai: AiSide,
    files: Vec<SourceFile>,
    runtime_blank: Option<String>,
    /// The deployments as the read opened them (the pipeline's card rows).
    opened: Opened,
}

#[allow(clippy::too_many_arguments)]
fn read_session(
    root: &Path,
    config: &RuntimeConfig,
    names: &NameIndex,
    market: &'static str,
    (day, basis): (NaiveDate, &'static str),
    now_ns: i64,
    reads: Option<&InstrumentReads>,
    symbol: Option<&str>,
    timing: &mut Parts,
) -> Result<Session, Refused> {
    let session = day.format("%Y-%m-%d").to_string();
    let data_state = root.join("data").join("state");
    let opened = open_all(config);
    timing.mark("open");
    let instruments = &opened.instruments;
    // One instrument (the stock page): its rows only, before any record or mark is read.
    let wanted = |instrument: &str| {
        symbol.is_none_or(|s| instrument == s || instruments.symbol(instrument) == Some(s))
    };
    let mut cands = candidates::read(config, &data_state, market_of(market), day)
        .map_err(Refused::Unavailable)?;
    cands.retain(|c| wanted(&c.symbol));
    timing.mark("cards");
    let ai = AiSide::read(root, market, &session, now_ns.div_euclid(NANOS_PER_MICRO));
    timing.mark("ai");
    let ids: Vec<String> = cands
        .iter()
        .filter_map(|c| candidate_id(&c.scenario))
        .collect();
    let recs = records(&opened, &ids)?;
    timing.mark("records");
    // The runner's open candidates with no card row this session (module doc): of this market by
    // the deployment's map — with no map, only on a name the session's card rows hold.
    let carded: BTreeSet<&str> = ids.iter().map(String::as_str).collect();
    let card_names: BTreeSet<&str> = cands.iter().map(|c| c.symbol.as_str()).collect();
    let extra: Vec<&Rec> = recs
        .values()
        .filter(|r| {
            r.state != "CLOSED"
                && !carded.contains(r.id.as_str())
                && wanted(&r.instrument)
                && match instruments.market(&r.instrument) {
                    Some(m) => m == market,
                    None => !instruments.configured() && card_names.contains(r.instrument.as_str()),
                }
        })
        .collect();
    // The rows' daily closes and ATR from the per-name facts book only (O-23): never the month
    // index decoded on the request.
    let book = Book::new(config, instruments, reads, now_ns).cached_daily();
    let marks = book.display();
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
    let low = if extra.is_empty() {
        BTreeMap::new()
    } else {
        low_names(&opened, market, &session)
    };
    let today = day_of(config, market, now_ns).0.session;
    let before_deadline = SelectConfig::load(root)
        .and_then(|cfg| cfg.deadline_us(market_of(market), day))
        .is_ok_and(|deadline_us| now_ns / NANOS_PER_MICRO < deadline_us);
    timing.mark("store");
    let ctx = Ctx {
        market,
        before_deadline,
        ai: &ai,
        recs: &recs,
        instruments,
        names,
        one_lines: &one_lines,
        today,
        now_ns,
    };
    let mut cards: BTreeMap<&str, Vec<(&Candidate, Verdict)>> = BTreeMap::new();
    for (c, v) in cands.iter().zip(verdicts) {
        cards.entry(c.symbol.as_str()).or_default().push((c, v));
    }
    let mut runner_only: BTreeMap<&str, Vec<&Rec>> = BTreeMap::new();
    for r in &extra {
        runner_only
            .entry(r.instrument.as_str())
            .or_default()
            .push(r);
    }
    let every: BTreeSet<&str> = cards.keys().chain(runner_only.keys()).copied().collect();
    let mut records_read = None;
    let mut rows = Vec::with_capacity(every.len());
    let mut by_setup = BTreeMap::new();
    let mut mark_took = std::time::Duration::ZERO;
    let mut atr_took = std::time::Duration::ZERO;
    for instrument in every {
        let started = std::time::Instant::now();
        let current = marks.mark(instrument);
        mark_took += started.elapsed();
        let mut entries = Vec::new();
        let mut stock: Option<StockGrade> = None;
        for (c, v) in cards.remove(instrument).unwrap_or_default() {
            if stock.is_none() {
                let (from, record_day) = grade_from(c);
                stock = Some((c.stock_grade.clone(), from, record_day));
            }
            entries.push(setup_entry(c, v, &current, &ctx));
        }
        for r in runner_only.get(instrument).into_iter().flatten() {
            let grade = low.get(r.instrument.as_str()).map(String::as_str);
            entries.push(record_entry(r, grade, &current, &ctx));
        }
        // A runner candidate with no card row: the name's grade-fill record, as the batch reads it.
        let stock = stock.unwrap_or_else(|| {
            let records = records_read.get_or_insert_with(|| {
                candidates::grade_records(&data_state, market_of(market), day)
            });
            match records.get(instrument) {
                Some((record_day, record)) => (
                    record
                        .grade
                        .clone()
                        .unwrap_or_else(|| "UNGRADED".to_owned()),
                    "RECORD",
                    Some(record_day.clone()),
                ),
                None => ("UNGRADED".to_owned(), "NONE", None),
            }
        });
        // The ATR only for a name the 후보 page lists (some setup past `OBSERVE`, module doc).
        let started = std::time::Instant::now();
        let atr = entries
            .iter()
            .any(|e| e.stage != Stage::Observe)
            .then(|| book.d1_atr(instrument));
        atr_took += started.elapsed();
        let (row, verdicts) = ledger_row(instrument, entries, stock, current, atr, &ctx);
        by_setup.extend(verdicts);
        rows.push(row);
    }
    rows.sort_by_key(order_key);
    timing.mark("rows");
    timing.note(
        "rows_ms",
        json!({"marks": mark_took.as_millis() as u64, "atr": atr_took.as_millis() as u64, "rows": rows.len()}),
    );
    timing.note("mark_reads", book.source_reads());
    let atr_book = book.facts_state(market);
    if let Some(state) = &atr_book {
        timing.note("atr_book", state["status"].clone());
    }
    // The book borrows the deployments' instrument map; the session keeps the deployments.
    drop(book);
    let runtime_blank = super::not_ready(&opened.files);
    let mut files = opened.files.clone();
    files.extend(ai.files.iter().cloned());
    Ok(Session {
        day,
        basis,
        atr_book,
        cands,
        rows,
        verdicts: by_setup,
        ai,
        files,
        runtime_blank,
        opened,
    })
}

/// The rows' counts: by group (the 후보 page's tabs), by stage, by origin.
fn counts(rows: &[Value]) -> Value {
    let n = |key: &str, value: &str| rows.iter().filter(|r| r[key] == value).count();
    let mut stages = serde_json::Map::new();
    for stage in Stage::ALL {
        stages.insert(stage.code().to_owned(), json!(n("stage", stage.code())));
    }
    json!({
        "all": rows.len(),
        "sa": rows
            .iter()
            .filter(|r| r["origin"] == "CARD" && matches!(r["stock_grade"].as_str(), Some("S" | "A")))
            .count(),
        "lists": {"candidate": n("list", LIST_CANDIDATE), "watchlist": n("list", LIST_WATCHLIST)},
        "final": n("group", "FINAL"),
        "watch": n("group", "WATCH"),
        "reject": n("group", "REJECT"),
        "observe": n("group", "OBSERVE"),
        // Of the 관찰 rows, those the runner enters by its rule (no AI verdict, `rule_entry`).
        "rule_entry": rows.iter().filter(|r| r["rule_entry"] == Value::Bool(true)).count(),
        "stages": stages,
        "origins": {"card": n("origin", "CARD"), "runner": n("origin", "RUNNER"), "scan": n("origin", "SCAN")},
    })
}

/// The answer's order line.
const ORDER: &str =
    "후보 → 워치리스트 → 자동매매 대상 밖, 각각 AI 최종(순위) → 규칙 진입 → 카드 점수 높은 순";

/// Why the ledger reads no setup-screen rows (module doc).
const SCAN_LEFT: &str = "후보 장부는 자동매매 대상만 — 검색식만 걸린 셋업은 셋업 화면(/discover/setups)에서 (L-1, 2026-11-03)";

/// `ui.ai_selection.v1` — the candidate ledger of `market`'s session (module doc) at `now_us`;
/// `root` = the repository root (`data/state` below it), `reads` the desk's lake reads for the
/// marks and the ATR. The whole answer — the route pages it.
pub fn read(
    root: &Path,
    config: &RuntimeConfig,
    names: &NameIndex,
    ask: Ask<'_>,
    now_us: i64,
    reads: Option<&InstrumentReads>,
) -> Answer {
    let market = check_market(ask.market)?;
    let stages = stages_of(ask.stages)?;
    let now_ns = now_us.saturating_mul(NANOS_PER_MICRO);
    // Where a slow ledger's time went (`SLOW_PARTS`, O-23: the route's one `read` part said
    // nothing of 50–59 s).
    let mut timing = Parts::new(
        "ai_selection.read",
        format!(
            "{market}{}{}",
            ask.symbol.map(|s| format!(":{s}")).unwrap_or_default(),
            ask.stages
                .map(|s| format!(" stage={s}"))
                .unwrap_or_default()
        ),
    );
    let picked = match session_of(config, market, ask.session, now_ns)? {
        Ok(picked) => picked,
        Err(why) => return Ok(no_session(root, market, why, config, &ask, now_ns)),
    };
    timing.mark("session");
    let s = read_session(
        root,
        config,
        names,
        market,
        picked,
        now_ns,
        reads,
        ask.symbol,
        &mut timing,
    )?;
    let session = s.day.format("%Y-%m-%d").to_string();
    let pipeline = pipeline_json(root, config, &s.opened, market, s.day, &s.ai, now_ns);
    timing.mark("pipeline");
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
    let mut rows = s.rows;
    let files = s.files;
    let mut scan_block =
        json!({"status": "SKIPPED", "as_of": null, "rows": null, "why": SCAN_LEFT});
    blank::reason_nulls(&mut scan_block, |_| blank::not_applicable(SCAN_LEFT));
    if let Some(stages) = &stages {
        rows.retain(|r| {
            r["stage"]
                .as_str()
                .and_then(Stage::of_code)
                .is_some_and(|stage| stages.contains(&stage))
        });
    }
    let absent = (ask.symbol.is_some() && rows.is_empty()).then(|| {
        format!(
            "{market} {session} 후보 장부에 이 종목 행 없음 — 러너 카드 행도 열린 러너 후보도 없음"
        )
    });
    let previous = previous_session(root, market, &session);
    let (next, next_why) = match next_session_after(config, market, s.day) {
        Ok(day) => (Some(day), Value::Null),
        Err(why) => (None, why),
    };
    let mut out = json!({
        "market": market,
        "session": session,
        "session_basis": s.basis,
        "previous_session": previous,
        "next_session": next,
        "symbol": ask.symbol,
        "stages": stages.as_ref().map(|list| list.iter().map(|s| s.code()).collect::<Vec<_>>()),
        "status": status,
        "run": finished.map(run_json),
        "running": running.map(run_json),
        "stalled": stalled.map(run_json),
        "deadline_at": deadline,
        "market_read": market_read,
        "scan": scan_block,
        "pipeline": pipeline,
        "atr_book": s.atr_book,
        "counts": counts(&rows),
        "rows": rows,
        "absent": absent,
        "order": ORDER,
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
        "symbol" => blank::not_applicable("시장 전체 읽기"),
        "stages" => blank::not_applicable("모든 단계"),
        "absent" => blank::not_applicable("행이 있거나 시장 전체 읽기"),
        "previous_session" => blank::not_applicable("이 세션 전에 AI 선정 파일 없음"),
        "next_session" => next_why.clone(),
        "atr_book" => blank::not_applicable("이 조회는 lake 일봉을 읽지 않음 — ATR 장부 없음"),
        "blank_reason" => Value::Null,
        _ => blank::unjudgeable(format!("{key} 없음"), "AI 선정", "값 없음"),
    });
    // The rows repeat the same few reasons (관찰's, no mark's): each once, in `reason_dict`.
    blank::intern_reasons(&mut out);
    timing.mark("answer");
    Ok((out, files))
}

/// The answer when no session of the market has candidate rows — with the pipeline of the
/// market-local date (nothing ran yet, or what runs now).
fn no_session(
    root: &Path,
    market: &'static str,
    why: String,
    config: &RuntimeConfig,
    ask: &Ask<'_>,
    now_ns: i64,
) -> (Value, Vec<SourceFile>) {
    let opened = open_all(config);
    let today = local_date(market_of(market), now_ns);
    let ai = AiSide::read(
        root,
        market,
        &today.format("%Y-%m-%d").to_string(),
        now_ns.div_euclid(NANOS_PER_MICRO),
    );
    let pipeline = pipeline_json(root, config, &opened, market, today, &ai, now_ns);
    let reason = blank::not_ready(why.clone(), None, None, "");
    let mut out = json!({
        "market": market,
        "session": null,
        "session_blank_reason": reason,
        "session_basis": BASIS_NONE,
        "previous_session": null,
        "next_session": null,
        "symbol": ask.symbol,
        "stages": null,
        "stages_blank_reason": blank::not_applicable("세션이 없어 거를 행도 없음"),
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
        "scan": {"status": "SKIPPED", "as_of": null, "rows": null, "why": "세션이 없어 장부도 없음"},
        "pipeline": pipeline,
        "counts": counts(&[]),
        "rows": [],
        "absent": ask.symbol.map(|_| why.clone()),
        "order": ORDER,
        "blank_reason": why,
    });
    blank::reason_nulls(&mut out["scan"], |_| {
        blank::not_applicable("세션이 없어 장부도 없음")
    });
    blank::reason_nulls(&mut out, |key| match key {
        "symbol" => blank::not_applicable("시장 전체 읽기"),
        _ => blank::not_applicable("세션이 없어 장부도 없음"),
    });
    (out, opened.files)
}

// ── pages ───────────────────────────────────────────────────────────────────

/// How long a computed ledger is kept for the pages that follow its first (and a request within
/// it shares it): the brief, the 후보 page and a follow-up page read the same computation.
pub const KEPT_US: i64 = 15_000_000;
/// The most computations kept.
const KEPT_MAX: usize = 8;

struct Kept {
    at_us: i64,
    snapshot: String,
    data: Arc<Value>,
    files: Vec<SourceFile>,
    /// Computed while the ATR book was building (`atr_book.status` `BUILDING`): it serves the
    /// pages that name its snapshot only — the next first page computes again, so the rows get
    /// their ATR as soon as the book is ready instead of [`KEPT_US`] later (O-23).
    building: bool,
}

static KEPT: LazyLock<Mutex<HashMap<String, Kept>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

/// The page at `offset` of the kept computation of `key` (the one `wanted` names, else one younger
/// than [`KEPT_US`]), else of `compute` now: whole rows under the page budget, the header and the
/// reason dictionary on every page, `page` saying the total and the next offset (the setup
/// screen's pages, `setup_screen::read`).
fn paged(
    key: String,
    wanted: Option<&str>,
    offset: usize,
    now_us: i64,
    compute: impl FnOnce() -> Answer,
) -> Answer {
    use crate::surface_http::envelope::{MAX_BODY_BYTES, PAGE_BUDGET, page_block, page_span};
    let kept = {
        let guard = KEPT
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard
            .get(&key)
            .filter(|k| {
                wanted == Some(k.snapshot.as_str()) || (!k.building && now_us - k.at_us < KEPT_US)
            })
            .map(|k| (Arc::clone(&k.data), k.files.clone(), k.snapshot.clone()))
    };
    let (data, files, snapshot) = match kept {
        Some(kept) => kept,
        None => {
            let (data, files) = compute()?;
            let snapshot = format!("L{now_us}");
            let building = data["atr_book"]["status"] == "BUILDING";
            let data = Arc::new(data);
            let mut guard = KEPT
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if guard.len() >= KEPT_MAX
                && !guard.contains_key(&key)
                && let Some(oldest) = guard
                    .iter()
                    .min_by_key(|(_, k)| k.at_us)
                    .map(|(k, _)| k.clone())
            {
                guard.remove(&oldest);
            }
            guard.insert(
                key,
                Kept {
                    at_us: now_us,
                    snapshot: snapshot.clone(),
                    data: Arc::clone(&data),
                    files: files.clone(),
                    building,
                },
            );
            (data, files, snapshot)
        }
    };
    let empty = Vec::new();
    let rows = data.get("rows").and_then(Value::as_array).unwrap_or(&empty);
    // Every page carries the whole head (market read, counts, scan, the reason dictionary): the
    // rows get the cap less that head and the envelope's room, so `fit` never cuts a page whose
    // `next_offset` already counted the cut rows (DESK-1101 11-01 review — a US ledger with many
    // scan rows can carry a head past PAGE_BUDGET's 256 KB allowance).
    const ENVELOPE_ROOM: usize = 64 * 1024;
    let head: usize = data.as_object().map_or(0, |map| {
        map.iter()
            .filter(|(k, _)| k.as_str() != "rows")
            .map(|(k, v)| k.len() + v.to_string().len() + 4)
            .sum()
    });
    let budget = MAX_BODY_BYTES
        .saturating_sub(head + ENVELOPE_ROOM)
        .clamp(16 * 1024, PAGE_BUDGET);
    let (start, end) = page_span(rows, offset, budget);
    let mut out = serde_json::Map::new();
    if let Some(map) = data.as_object() {
        for (k, v) in map {
            if k != "rows" {
                out.insert(k.clone(), v.clone());
            }
        }
    }
    out.insert("rows".into(), Value::Array(rows[start..end].to_vec()));
    out.insert("page".into(), page_block(start, end, rows.len(), &snapshot));
    Ok((Value::Object(out), files))
}

/// `offset=` of a request (`0` when absent).
fn offset_of(pairs: &[(String, String)]) -> Result<usize, Refused> {
    match last(pairs, "offset").filter(|v| !v.is_empty()) {
        None => Ok(0),
        Some(text) => text.parse::<usize>().map_err(|_| {
            Refused::Invalid(
                "INVALID_OFFSET",
                format!("offset 는 0 이상의 정수 — 받은 값 {text:?}"),
            )
        }),
    }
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

/// The scenario's own stop width and first-target reward ratio, as the adjustment check measures
/// them (`report::select::adjust` — `(E − H) / E × 100`, `(T − E) / (E − H)`), two decimals:
/// `(risk_pct, rr1)` — `rr1` only with a target (the trailing exits carry none).
fn stop_room(
    entry: Option<&str>,
    stop: Option<&str>,
    target: Option<&str>,
) -> (Option<f64>, Option<f64>) {
    let num = |v: Option<&str>| {
        v.and_then(|t| t.parse::<f64>().ok())
            .filter(|v| v.is_finite())
    };
    let round2 = |v: f64| (v * 100.0).round() / 100.0;
    let (e, h, t) = (num(entry), num(stop), num(target));
    let risk = match (e, h) {
        (Some(e), Some(h)) if e > 0.0 => Some(round2((e - h) / e * 100.0)),
        _ => None,
    };
    let rr1 = match (e, h, t) {
        (Some(e), Some(h), Some(t)) if e > h => Some(round2((t - e) / (e - h))),
        _ => None,
    };
    (risk, rr1)
}

/// One failure of the adjustment check (`CODE: words`) as `{code, text}` — the words as stored,
/// their prices (the check writes four decimals) in `market`'s price display ([`price_text`]).
pub(crate) fn failure_json(failure: &str, market: &str) -> Value {
    let failure = failure_prices(failure, market);
    match failure.split_once(": ") {
        Some((code, words)) if code.chars().all(|c| c.is_ascii_uppercase() || c == '_') => {
            json!({"code": code, "text": words})
        }
        _ => json!({"code": null, "text": failure}),
    }
}

/// The four-decimal numbers of a check failure (`진입−무효선 11000.0000 < 1.00 ATR (12000.0000)` —
/// the prices; the ATR multiple and the percent keep their two) in `market`'s price display.
fn failure_prices(failure: &str, market: &str) -> String {
    failure
        .split(' ')
        .map(|word| {
            let (open, rest) = word
                .strip_prefix('(')
                .map_or(("", word), |rest| ("(", rest));
            let (body, close) = rest
                .strip_suffix(')')
                .map_or((rest, ""), |body| (body, ")"));
            let four = body.split_once('.').is_some_and(|(int, frac)| {
                !int.is_empty()
                    && int.bytes().all(|b| b.is_ascii_digit() || b == b'-')
                    && frac.len() == 4
                    && frac.bytes().all(|b| b.is_ascii_digit())
            });
            match body.parse::<f64>().ok().filter(|_| four) {
                Some(v) => {
                    let decimals = if market == "US" { 2 } else { 0 };
                    format!(
                        "{open}{}{close}",
                        crate::surface_http::outlook::num(v, decimals)
                    )
                }
                None => word.to_owned(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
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
    let entry = coordinate(s, "entry");
    let stop = coordinate(s, "stop");
    let target = coordinate(s, "target");
    let (risk_pct, rr1) = stop_room(entry.as_deref(), stop.as_deref(), target.as_deref());
    let has_stop_room = risk_pct.is_some();
    let mut before = json!({
        "entry": entry,
        "invalidation": coordinate(s, "structure_floor"),
        "stop": stop,
        "targets": target.into_iter().collect::<Vec<_>>(),
        "ladder": ladder,
        "wait_label": s["coordinates"]["wait_label"],
        "expiry_at": s["coordinates"]["expiry_at_ns"].as_i64().and_then(at_ns),
        "risk_pct": risk_pct,
        "rr1": rr1,
    });
    blank::reason_nulls(&mut before, |key| match key {
        "invalidation" => blank::not_applicable("이 시나리오는 구조 무효선 X 를 얼리지 않음"),
        "stop" => blank::not_applicable("시나리오에 손절가 없음"),
        "risk_pct" => blank::not_applicable("시나리오에 진입가 · 손절가가 없어 손절폭 없음"),
        "rr1" if !has_stop_room => {
            blank::not_applicable("시나리오에 진입가 · 손절가가 없어 손익비 없음")
        }
        "rr1" => blank::not_applicable("시나리오에 목표가 없음 — 추적 청산이라 손익비 없음"),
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
                .map(|f| failure_json(f, market))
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
    // Why the verdict the runner reads is lower than the review's own: the batch's `demotion`
    // (D8 `AI_ADJUST_INVALID`, `report::select::adjust::demotion` — written before the PM pass),
    // else the PM pass.
    let lowered = review.final_grade.as_deref() == Some("FINAL") && grade == "WATCH";
    let cause = review.answer["demotion"]["cause"].as_str();
    let demotion = lowered.then(|| match cause {
        Some(cause) => json!({
            "by": cause,
            "label": ledger::registry_ko("gate", cause)
                .map_or("AI 의 시나리오 조정이 검사를 못 넘어 관심으로 내림", |ko| {
                    ko.split(" — ").next().unwrap_or(ko).trim()
                }),
            "failures": review.answer["demotion"]["failures"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(|f| failure_json(f, c.market.code()))
                .collect::<Vec<_>>(),
        }),
        None => json!({
            "by": "PM",
            "label": "후보끼리 본 마지막 검토(PM)가 관심으로 내림",
            "failures": [],
        }),
    });
    let demoted = lowered && cause.is_none();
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
        "demotion": demotion,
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
        "demotion" => blank::not_applicable("러너가 받은 판정이 검수 판정 그대로"),
        _ => blank::unjudgeable(
            format!("저장된 검수에 {key} 없음"),
            "AI 선정 저장소",
            "값 없음",
        ),
    });
    out
}

/// OVERHAUL-1103 O-17b item 5 (정민님 2026-11-04 "실적 D-2 · 예상 하회 가능(근거 …) → 진입 보류" / "예상
/// 부합·상회 → 진입", the same words in both markets): the review's earnings line — the stored
/// review's `earnings_view` against the market's earnings events file through the gate's own
/// functions (`stock_strategy::playbook::earnings::{ahead, admission, admission_words}`) **on the
/// runner's own terms** (lead 11-04: the desk shows the runner's verdict): the deployed
/// `runner.earnings` (window · gate · rule hold) and the deployed exchange calendar of the market
/// (`--shadow-config`, `outlook::shadow`; a day past its table counts as a weekday's, as the runner
/// does). A deploy that does not read, or names no calendar for the market, leaves the line blank
/// with its code (`EARNINGS_POLICY_UNREAD` · `EARNINGS_CALENDAR_UNREAD`) — never the defaults. A
/// view out of the window or a review that is not final states the view only (no `→`).
fn earnings_json(
    root: &Path,
    config: &RuntimeConfig,
    review: &store::ReviewRow,
    verdict: &Verdict,
    c: &Candidate,
) -> Value {
    use chrono::Datelike;
    use stock_strategy::playbook::earnings as e;
    let view = serde_json::from_value::<crate::report::select::answer::EarningsViewAnswer>(
        review.answer["review"]["earnings_view"].clone(),
    )
    .ok()
    .and_then(|answer| answer.view());
    let view_json = view.as_ref().map(|view| {
        json!({
            "expect": serde_json::to_value(view.expect).unwrap_or(Value::Null),
            "reaction": serde_json::to_value(view.reaction).unwrap_or(Value::Null),
            "confidence": serde_json::to_value(view.confidence).unwrap_or(Value::Null),
            "reasons": view.reasons,
            "bad": view.bad(),
        })
    });
    let blank_out = |reason: Value| {
        let mut out = json!({"line": null, "line_blank_reason": reason, "view": view_json.clone()});
        blank::reason_nulls(&mut out, |_| {
            blank::not_applicable("AI 가 실적 판단을 남기지 않음 (창 밖이거나 검사기가 판단을 버림)")
        });
        out
    };
    let shadow = match crate::surface_http::outlook::shadow(config) {
        Ok((shadow, _)) => shadow,
        Err(why) => {
            return blank_out(blank::unjudgeable(
                format!("EARNINGS_POLICY_UNREAD 배포 설정의 실적 관문(runner.earnings)을 읽지 못함 — {why}"),
                "shadow_config",
                "읽지 못함",
            ));
        }
    };
    let policy = shadow.resting_policy().earnings;
    let Some(calendar) = shadow.market_calendar(c.market) else {
        return blank_out(blank::unjudgeable(
            format!(
                "EARNINGS_CALENDAR_UNREAD 배포 설정에 {} 거래소 달력이 없음 (이 시장을 거래하지 않음)",
                c.market.code()
            ),
            "shadow_config",
            "달력 없음",
        ));
    };
    let file = match crate::surface_http::analysis::earnings::market_file(root, c.market.code()) {
        Ok(file) => file,
        Err(why) => {
            return blank_out(blank::error(
                "실적 일정 파일을 읽지 못함",
                "earnings_events",
                &why,
                None,
            ));
        }
    };
    let trading = |day: NaiveDate| {
        stock_data::calendar::TradingDayVerdict::is_open_day(calendar.as_ref(), day)
            .unwrap_or_else(|| day.weekday().num_days_from_monday() < 5)
    };
    let ahead = e::ahead(
        file.as_deref(),
        &c.symbol,
        c.session,
        c.session,
        policy.window_sessions,
        &trading,
    );
    let days = match &ahead {
        e::EarningsAhead::InWindow { event, .. } => Some((event.date - c.session).num_days()),
        _ => None,
    };
    let is_final =
        matches!(verdict, Verdict::Reviewed { grade, .. } if *grade == AiFinalGrade::Final);
    // The runner's rule hold, read as the runner reads it (`Runner::earnings_reading`).
    let rule_weak = policy
        .rule_hold
        .then(|| {
            let row = file.as_deref()?.instruments.get(&c.symbol)?;
            let rule = e::rule_expectation(row, c.market.code());
            (rule.weak == Some(true)).then(|| rule.reasons.join(" · "))
        })
        .flatten();
    let reading = e::EarningsReading {
        ahead: ahead.clone(),
        gated: policy.gates(c.market.code()),
        rule_weak,
    };
    let line = if is_final {
        e::admission_words(&e::admission(Some(&reading), Some(view.as_ref())), days)
    } else {
        None
    }
    .or_else(|| {
        view.as_ref().map(|view| {
            let head = days.map_or_else(|| "실적".to_owned(), |days| format!("실적 D-{days}"));
            format!("{head} · {}", view.ko())
        })
    });
    let mut out = json!({
        "line": line,
        "window": ahead.words(),
        "policy": {"window_sessions": policy.window_sessions, "gate": policy.gate,
                   "rule_hold": policy.rule_hold},
        "view": view_json,
    });
    blank::reason_nulls(&mut out, |key| match key {
        "line" => blank::not_applicable("실적 발표가 진입 창 밖이고 AI 실적 판단도 없음"),
        _ => blank::not_applicable(
            "AI 가 실적 판단을 남기지 않음 (창 밖이거나 검사기가 판단을 버림)",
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
    let mut timing = Parts::new("ai_selection.detail", format!("{market}:{symbol}:{setup}"));
    let s = read_session(
        root,
        config,
        names,
        market,
        picked,
        now_ns,
        reads,
        Some(symbol),
        &mut timing,
    )?;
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
    let entry_key = format!("{}|{}", c.symbol, c.setup);
    let row = s
        .rows
        .iter()
        .find(|r| r["instrument_id"] == c.symbol.as_str())
        .cloned()
        .ok_or_else(|| Refused::NotFound(format!("{symbol} 장부 행 없음")))?;
    let entry = row["setups"]
        .as_array()
        .and_then(|list| list.iter().find(|e| e["key"] == entry_key.as_str()))
        .cloned()
        .ok_or_else(|| Refused::NotFound(format!("{symbol} {setup} 셋업 없음")))?;
    let v = s
        .verdicts
        .get(&entry_key)
        .cloned()
        .ok_or_else(|| Refused::NotFound(format!("{symbol} {setup} 판정 없음")))?;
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
                entry["observe"]["text"]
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
    let review_value = review.as_ref().map(|r| {
        let mut out = review_json(r, &v, pm, c);
        out["earnings"] = earnings_json(root, config, r, &v, c);
        out
    });
    let mut out = json!({
        "market": market,
        "session": session,
        "row": row,
        "setup": entry,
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
    #[test]
    fn an_arm_before_the_open_is_todays_and_yesterdays_is_not() {
        const H: i64 = 3_600 * 1_000_000_000;
        // KR: open 09:00, close 15:30 (as ns from the day's midnight, for the arithmetic only).
        let (open, close) = (9 * H, 15 * H + H / 2);
        let today = Some((open, close));
        // The resting pass arms at 08:30, read at 08:40: today's.
        assert!(armed_for_today(
            today,
            8 * H + 2 * H / 3,
            Some(8 * H + H / 2)
        ));
        // Armed in the session, read in it: today's.
        assert!(armed_for_today(today, 10 * H, Some(9 * H + H / 4)));
        // Yesterday's last arm (14:00, 19 h before today's open): not today's.
        assert!(!armed_for_today(today, 8 * H + H / 2, Some(open - 19 * H)));
        // After the close, or with no calendar: not today's.
        assert!(!armed_for_today(today, close, Some(10 * H)));
        assert!(!armed_for_today(None, 10 * H, Some(10 * H)));
    }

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
            &crate::report::select::adjust::WidthCap::fallback("test"),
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
            Some("C"),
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
                    earnings_view: None,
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

    fn ask<'a>(market: Option<&'a str>, session: Option<&'a str>) -> Ask<'a> {
        Ask {
            market,
            session,
            ..Ask::default()
        }
    }

    /// The lead setup of a ledger row.
    fn lead(row: &Value) -> &Value {
        let i = usize::try_from(row["lead"].as_u64().expect("lead")).expect("index");
        &row["setups"][i]
    }

    #[test]
    fn ai_selection_groups_rows_by_the_runner_file_and_says_why_one_has_no_verdict() {
        let t = temp("groups");
        fixture(&t, true);
        let (data, files) = read(
            &t.root,
            &runtime(&t),
            &names(),
            ask(Some("KR"), Some("2026-11-02")),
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
        // 워치리스트 (no ATR without a lake): the rule entry before the AI's watch; the C name is off
        // the 후보 page (L-1).
        let order: Vec<(&str, Option<&str>, &str)> = rows
            .iter()
            .map(|r| {
                (
                    r["instrument_id"].as_str().expect("id"),
                    r["list"].as_str(),
                    r["ai_verdict"].as_str().expect("verdict"),
                )
            })
            .collect();
        assert_eq!(
            order,
            [
                ("000660", Some(LIST_WATCHLIST), "RULE"),
                ("005930", Some(LIST_WATCHLIST), "WATCH"),
                ("035420", None, "NONE"),
            ]
        );
        assert_eq!(
            data["counts"]["lists"],
            json!({"candidate": 0, "watchlist": 2})
        );
        let samsung = rows
            .iter()
            .find(|r| r["instrument_id"] == "005930")
            .expect("005930");
        // The PM pass demoted the final candidate: the file's WATCH stands, not the review's FINAL.
        assert_eq!(samsung["instrument_id"], "005930");
        assert_eq!(samsung["group"], "WATCH");
        assert_eq!(lead(samsung)["ai"]["grade"], "WATCH");
        assert!(lead(samsung)["ai"]["rank"].is_null());
        assert_eq!(
            lead(samsung)["ai"]["one_line"],
            "20일선 지지 재확인, 기관 순매수 전환"
        );
        assert_eq!(lead(samsung)["state"]["entry"], "ARMED");
        assert_eq!(
            lead(samsung)["candidate_id"],
            "005930:S06@1.6.0:SCOPE:DAYS:1"
        );
        assert_eq!(lead(samsung)["gate"]["verdict"], "REFUSED");
        assert_eq!(samsung["entry"], "70000");
        assert_eq!(samsung["setup_name"], facts::setup_name("PB_PULL"));
        // No mark without a deployment map: blank with why, never 0.
        assert!(samsung["current"]["price"].is_null());
        assert!(samsung["entry_distance_bp"].is_null());
        assert!(!samsung["entry_distance_bp_blank_reason"].is_null());
        // A missing row's cause, then a name never reviewed (C — KR reviews S·A·B since 11-01), in the
        // batch's order.
        let missing = rows
            .iter()
            .find(|r| r["instrument_id"] == "000660")
            .expect("000660");
        assert_eq!(missing["group"], "OBSERVE");
        assert_eq!(lead(missing)["observe"]["code"], "AI_TIMEOUT");
        assert_eq!(
            lead(missing)["observe"]["text"],
            "AI 검수 시간 초과 — 규칙대로 진행"
        );
        let b = rows
            .iter()
            .find(|r| r["instrument_id"] == "035420")
            .expect("035420");
        assert_eq!(lead(b)["observe"]["code"], STOCK_GRADE_NOT_SA);
        assert!(
            lead(b)["observe"]["text"]
                .as_str()
                .expect("t")
                .contains("종목 등급 C — AI 검수는 S·A·B 종목만")
        );
        assert!(lead(b)["ai"].is_null() && !lead(b)["ai_blank_reason"].is_null());
        // The AI failed on 000660, so the runner enters it by its rule (규칙 진입); the C name is
        // never reviewed — no rule entry; the reviewed one has a verdict.
        assert_eq!(missing["rule_entry"], true);
        assert_eq!(lead(missing)["rule_entry"], true);
        assert_eq!(b["rule_entry"], false);
        assert_eq!(samsung["rule_entry"], false);
        assert_eq!(data["counts"]["rule_entry"], 1);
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
            ask(Some("KR"), Some("2026-11-02")),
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
            .map(|r| lead(r)["observe"]["code"].as_str().expect("code"))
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
            ask(Some("KR"), Some("2026-11-02")),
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
        assert_eq!(lead(s)["observe"]["code"], AI_RUNNING);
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
            ask(Some("KR"), Some("2026-11-02")),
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
        assert_eq!(lead(s)["observe"]["code"], AI_NO_FILE);
    }

    /// D8: a FINAL the batch wrote WATCH for its refused adjustment (`answer.demotion`,
    /// `AI_ADJUST_INVALID`) says so — the registry's words and the broken rule — never 'PM 강등'.
    #[test]
    fn ai_selection_detail_names_an_adjustment_demotion_not_the_pm() {
        let t = temp("demotion");
        fixture(&t, true);
        let conn = store::open_path(&t.root.join(store::DB_FILE)).expect("store");
        conn.execute(
            "UPDATE reviews SET answer_json = json_set(answer_json, '$.demotion', json(?1)) \
             WHERE review_id = 'rv-1'",
            params![
                json!({"from": "FINAL", "to": "WATCH", "cause": "AI_ADJUST_INVALID",
                       "failures": ["X_ROOM: 진입−무효선 750.0000 < 1.00 ATR (1786.0000)"]})
                .to_string()
            ],
        )
        .expect("demotion");
        drop(conn);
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
        assert_eq!(review["demoted_by_pm"], false);
        let demotion = &review["demotion"];
        assert_eq!(demotion["by"], "AI_ADJUST_INVALID");
        assert_eq!(demotion["label"], "AI 조정 무효로 관심");
        assert_eq!(demotion["failures"][0]["code"], "X_ROOM");
        assert_eq!(
            demotion["failures"][0]["text"],
            "진입−무효선 750 < 1.00 ATR (1,786)"
        );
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
        assert_eq!(review["demotion"]["by"], "PM");
        assert_eq!(review["pm"]["keep"], false);
        assert_eq!(review["pm"]["reason"]["text"], "같은 업종 후보와 겹침.");
        assert_eq!(review["inputs_unread"], 1);
        // OVERHAUL-1103 O-17b: no earnings file and no earnings view — no line, and why.
        assert!(
            review["earnings"]["line"].is_null(),
            "{}",
            review["earnings"]
        );
        assert!(
            review["earnings"]["line_blank_reason"].is_object(),
            "{}",
            review["earnings"]
        );
        assert!(review["earnings"]["view"].is_null());
        // The desk reads the runner's own terms: no deploy named here, so no line — the code says
        // why, never the defaults.
        assert!(
            review["earnings"]["line_blank_reason"]["text"]
                .as_str()
                .is_some_and(|text| text.starts_with("EARNINGS_POLICY_UNREAD")),
            "{}",
            review["earnings"]
        );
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
        // The check's four-decimal prices in the price display; the ATR multiple keeps its two.
        assert_eq!(
            sc["failures"][0]["text"],
            "진입−무효선 2,000 < 1.00 ATR (2,500)"
        );
        assert!((sc["risk_pct"].as_f64().expect("risk") - 5.0).abs() < 1e-9);
        // The scenario the runner trades: its own stop width and first-target ratio.
        assert_eq!(sc["before"]["risk_pct"], 4.29);
        assert_eq!(sc["before"]["rr1"], 2.0);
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
            ask(Some("KR"), Some("2026-11-02")),
            NOW_US,
            None,
        )
        .expect("read");
        assert_eq!(data["rows"].as_array().expect("rows").len(), 90);
        let bytes = crate::surface_http::envelope::canonical_json(&data).len();
        println!("ai_selection list, 90 rows: {bytes} bytes");
        assert!(bytes < 300_000, "{bytes}");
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
            ask(Some("KR"), None),
            now_us,
            None,
        )
        .expect("read");
        assert_eq!(data["session"], "2026-11-02");
        assert_eq!(data["session_basis"], BASIS_NEXT_WITH_ROWS);
        // After the last session with rows (2026-11-07 06:20 KST): that session, the newest earlier.
        let later_us = 1_794_000_000_000_000;
        let (later, _) = read(
            &t.root,
            &runtime(&t),
            &names(),
            ask(Some("KR"), None),
            later_us,
            None,
        )
        .expect("later");
        assert_eq!(later["session"], "2026-11-02");
        assert_eq!(later["session_basis"], BASIS_LATEST_WITH_ROWS);
        // No session of the market has rows: no session, said — not an error.
        let empty = temp("session-none");
        let conn = Connection::open(empty.state.join("runtime.sqlite")).expect("db");
        conn.execute_batch(DDL).expect("ddl");
        drop(conn);
        let (none, _) = read(
            &empty.root,
            &runtime(&empty),
            &names(),
            ask(Some("KR"), None),
            later_us,
            None,
        )
        .expect("none");
        assert!(none["session"].is_null());
        assert_eq!(none["session_basis"], BASIS_NONE);
        assert!(none["next_session"].is_null());
        assert_eq!(none["rows"], json!([]));
        assert!(matches!(
            read(
                &t.root,
                &runtime(&t),
                &names(),
                ask(Some("KR"), Some("11/02")),
                NOW_US,
                None,
            ),
            Err(Refused::Invalid("INVALID_SESSION", _))
        ));
        assert!(matches!(
            read(
                &t.root,
                &runtime(&t),
                &names(),
                ask(Some("JP"), None),
                NOW_US,
                None,
            ),
            Err(Refused::Invalid("INVALID_MARKET", _))
        ));
    }

    /// Copies the fixture's KR 2026-11-02 rows to `market`'s `sessions` — the default reads only
    /// which sessions have rows.
    fn rows_on(t: &Temp, market: &str, sessions: &[&str]) {
        let conn = Connection::open(t.state.join("runtime.sqlite")).expect("db");
        for session in sessions {
            conn.execute(
                "INSERT INTO candidate_day (session, market, symbol, strategy, setup, grade,                  score_ppm, s_ppm, p_ppm, w_ppm, indicators_json, scenario_json, first_seen_ns,                  updated_ns, gate_verdict, gate_codes, stock_grade, stock_grade_json) SELECT ?1,                  ?2, symbol, strategy, setup, grade, score_ppm, s_ppm, p_ppm, w_ppm,                  indicators_json, scenario_json, first_seen_ns, updated_ns, gate_verdict,                  gate_codes, stock_grade, stock_grade_json FROM candidate_day                  WHERE market = 'KR' AND session = '2026-11-02'",
                params![session, market],
            )
            .expect("copy");
        }
    }

    /// An RFC 3339 instant as UTC ns.
    fn at_ns(text: &str) -> i64 {
        chrono::DateTime::parse_from_rfc3339(text)
            .expect("instant")
            .timestamp_nanos_opt()
            .expect("ns")
    }

    #[test]
    fn the_desk_shows_the_local_dates_session_until_midnight_not_the_batchs_next_one() {
        let t = temp("local-date");
        fixture(&t, true);
        rows_on(&t, "KR", &["2026-11-03", "2026-11-09"]);
        rows_on(&t, "US", &["2026-11-02", "2026-11-03"]);
        let config = runtime(&t);
        let pick = |market: &str, at: &str| -> Result<(String, &'static str), String> {
            default_session(&config, market_of(market), at_ns(at))
                .expect("read")
                .map(|(day, basis)| (day.format("%Y-%m-%d").to_string(), basis))
        };
        let shown = |day: &str, basis: &'static str| Ok((day.to_owned(), basis));
        // KR, a trading day at 17:30 KST: the batch's floor is already 11-03, the desk stays on 11-02.
        let evening = "2026-11-02T17:30:00+09:00";
        assert_eq!(
            candidates::session_floor(MarketId::Kr, at_ns(evening) / 1_000).to_string(),
            "2026-11-03"
        );
        assert_eq!(
            pick("KR", evening),
            shown("2026-11-02", BASIS_MARKET_LOCAL_DATE)
        );
        assert_eq!(
            pick("KR", "2026-11-02T23:59:00+09:00"),
            shown("2026-11-02", BASIS_MARKET_LOCAL_DATE)
        );
        // 00:10 KST: the next day's.
        assert_eq!(
            pick("KR", "2026-11-03T00:10:00+09:00"),
            shown("2026-11-03", BASIS_MARKET_LOCAL_DATE)
        );
        // A Saturday: the next trading day's rows.
        assert_eq!(
            pick("KR", "2026-11-07T10:00:00+09:00"),
            shown("2026-11-09", BASIS_NEXT_WITH_ROWS)
        );
        // US at 07:00 KST = 17:00 ET the day before, after its close: the ET date's session …
        assert_eq!(
            pick("US", "2026-11-03T07:00:00+09:00"),
            shown("2026-11-02", BASIS_MARKET_LOCAL_DATE)
        );
        // … until ET midnight (14:00 KST).
        assert_eq!(
            pick("US", "2026-11-03T14:00:00+09:00"),
            shown("2026-11-03", BASIS_MARKET_LOCAL_DATE)
        );
        // No rows from the local date on: the newest earlier session.
        assert_eq!(
            pick("KR", "2026-11-10T10:00:00+09:00"),
            shown("2026-11-09", BASIS_LATEST_WITH_ROWS)
        );
        assert_eq!(
            pick("US", "2026-11-05T10:00:00-05:00"),
            shown("2026-11-03", BASIS_LATEST_WITH_ROWS)
        );

        // The page at 17:30 KST: the day's run and verdicts, the next session a link away.
        let (data, _) = read(
            &t.root,
            &config,
            &names(),
            ask(Some("KR"), None),
            at_ns(evening) / 1_000,
            None,
        )
        .expect("read");
        assert_eq!(data["session"], "2026-11-02");
        assert_eq!(data["session_basis"], BASIS_MARKET_LOCAL_DATE);
        assert_eq!(data["status"], "PARTIAL");
        assert!(
            data["run"].is_object(),
            "the day's run, not 아직 AI 분석 없음"
        );
        assert_eq!(data["next_session"], "2026-11-03");
        assert!(data["previous_session"].is_null());
        // The last session with rows has no next one, and says so.
        let (last, _) = read(
            &t.root,
            &config,
            &names(),
            ask(Some("KR"), Some("2026-11-09")),
            at_ns(evening) / 1_000,
            None,
        )
        .expect("last");
        assert_eq!(last["session_basis"], BASIS_REQUESTED);
        assert!(last["next_session"].is_null());
        assert!(
            !blank::reasonless_nulls(&last)
                .iter()
                .any(|path| path.contains("next_session")),
            "a null next session says why"
        );
    }

    /// L-1 (정민님 2026-11-03): 후보 = a trading target within 1.5 ATR of `E` (1.7 while the runner
    /// has seated it); farther, or with no ATR, 워치리스트; `OBSERVE` (the grade gate, an ended
    /// setup, no scenario) off the page.
    #[test]
    fn a_target_near_its_entry_is_a_candidate_one_far_or_unmeasured_is_watched() {
        let p = |raw| Price::new(raw, 0).expect("price");
        // 10,000 against E 9,720 on an ATR of 200: +1.4 ATR; against E 10,400: −2.0 ATR.
        let near = atr_distance_milli(p(10_000), p(9_720), p(200));
        assert_eq!(near, Some(1_400));
        let far = atr_distance_milli(p(10_000), p(10_400), p(200));
        assert_eq!(far, Some(-2_000));
        let armed = Some("ARMED");
        assert_eq!(list_of(Stage::EntryWait, armed, near), Some(LIST_CANDIDATE));
        assert_eq!(
            list_of(Stage::AiSelected, Some("WATCH"), far),
            Some(LIST_WATCHLIST)
        );
        // The boundary: 1.5 in, 1.6 out — unless the runner seated the name, then to 1.7.
        assert_eq!(
            list_of(Stage::EntryWait, armed, Some(-1_500)),
            Some(LIST_CANDIDATE)
        );
        assert_eq!(
            list_of(Stage::EntryWait, armed, Some(1_600)),
            Some(LIST_WATCHLIST)
        );
        assert_eq!(
            list_of(Stage::Order, Some("ORDER_PENDING"), Some(1_700)),
            Some(LIST_CANDIDATE)
        );
        assert_eq!(
            list_of(Stage::Signal, Some("TRIGGERED"), Some(-1_701)),
            Some(LIST_WATCHLIST)
        );
        // No ATR: watched, never a candidate.
        assert_eq!(
            list_of(Stage::AiSelected, Some("WATCH"), None),
            Some(LIST_WATCHLIST)
        );
        // Off the page whatever the distance.
        assert_eq!(list_of(Stage::Observe, None, near), None);
        assert_eq!(list_of(Stage::Observe, armed, Some(0)), None);
        // A non-positive ATR measures nothing.
        assert_eq!(atr_distance_milli(p(10_000), p(9_720), p(0)), None);
    }

    #[test]
    fn an_ended_setup_leaves_the_candidate_page() {
        let t = temp("ended");
        fixture(&t, true);
        let conn = Connection::open(t.state.join("runtime.sqlite")).expect("db");
        conn.execute(
            "UPDATE candidate_record SET state = 'CLOSED', terminal_reason = 'STRUCTURE_LOST'              WHERE instrument_id = '005930'",
            [],
        )
        .expect("close");
        drop(conn);
        let (data, _) = read(
            &t.root,
            &runtime(&t),
            &names(),
            ask(Some("KR"), Some("2026-11-02")),
            NOW_US,
            None,
        )
        .expect("read");
        let ended = row_of(&data, "005930");
        assert_eq!(ended["stage"], "OBSERVE");
        assert!(ended["list"].is_null());
        assert!(
            ended["list_blank_reason"]["text"]
                .as_str()
                .expect("t")
                .starts_with("자동매매 대상 밖"),
            "{}",
            ended["list_blank_reason"]
        );
        assert_eq!(
            data["counts"]["lists"],
            json!({"candidate": 0, "watchlist": 1})
        );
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

    #[test]
    fn a_check_failure_states_its_prices_in_the_price_display_and_the_scenario_its_room() {
        assert_eq!(
            failure_prices("진입−손절 1234.6000 < 1.50 ATR (12000.0000)", "KR"),
            "진입−손절 1,235 < 1.50 ATR (12,000)"
        );
        assert_eq!(
            failure_prices("진입−무효선 0.4321 < 1.00 ATR (2.5000)", "US"),
            "진입−무효선 0.43 < 1.00 ATR (2.50)"
        );
        // No four-decimal number: the words as stored.
        assert_eq!(
            failure_prices("손절폭 13.00% > 12%", "KR"),
            "손절폭 13.00% > 12%"
        );
        assert_eq!(
            stop_room(Some("70000"), Some("67000"), None),
            (Some(4.29), None)
        );
        assert_eq!(
            stop_room(Some("10.00"), Some("9.50"), Some("11.00")),
            (Some(5.0), Some(2.0))
        );
        assert_eq!(stop_room(Some("70000"), None, Some("76000")), (None, None));
        assert!(
            rule_entry("AI_TIMEOUT") && rule_entry("AI_BUDGET_EXHAUSTED") && rule_entry(AI_NO_FILE)
        );
        assert!(!rule_entry(AI_RUNNING) && !rule_entry(STOCK_GRADE_NOT_SA));
    }
    // ── the ledger (P1-2) ───────────────────────────────────────────────────

    /// A deployment map naming `ids` for KR (the record universe reads the market off it).
    fn shadow(t: &Temp, ids: &[&str]) -> std::path::PathBuf {
        let path = t.root.join("shadow_config.json");
        let instruments: Vec<Value> = ids
            .iter()
            .map(|id| json!({"instrument_id": id, "venue_symbol": {"market": "KR", "symbol": id}}))
            .collect();
        std::fs::write(
            &path,
            json!({"schema": "shadow_config.v1", "instruments": instruments}).to_string(),
        )
        .expect("shadow");
        path
    }

    fn record(
        conn: &Connection,
        id: &str,
        instrument: &str,
        state: &str,
        entry: Option<&str>,
        scenario: Option<Value>,
    ) {
        let record_json = json!({"scenario": scenario, "last_step_at_ns": 5}).to_string();
        conn.execute(
            "INSERT INTO candidate_record (candidate_id, instrument_id, strategy_id, strategy_version, \
             state, entry_state, record_json, created_at_ns) VALUES (?1, ?2, 'S09', '1.2.0', ?3, ?4, ?5, 1)",
            params![id, instrument, state, entry, record_json],
        )
        .expect("record");
    }

    /// [`fixture`] with the gate of 000660 passing (its entry armed: the rule trades it — the AI
    /// timed out), and on the deployment's map three runner candidates with no card row: a held
    /// lot, one still discovering, a C name on watch — and a second package's candidate on 005930.
    fn ledger_fixture(t: &Temp) -> RuntimeConfig {
        fixture(t, true);
        let conn = Connection::open(t.state.join("runtime.sqlite")).expect("db");
        conn.execute(
            "UPDATE candidate_day SET gate_verdict = 'PASS', gate_codes = 'PASS' WHERE symbol = '000660'",
            [],
        )
        .expect("pass");
        conn.execute_batch(
            "CREATE TABLE candidate_day_names (session TEXT, market TEXT, grade TEXT, \
             symbols_json TEXT, updated_ns INTEGER); \
             INSERT INTO candidate_day_names VALUES ('2026-11-02', 'KR', 'C', '[\"373220\"]', 1);",
        )
        .expect("names");
        let at = |id: &str, entry: i64| -> Value {
            serde_json::from_str(&scenario(id, entry)).expect("scenario")
        };
        let held = "051910:S09@1.2.0:SCOPE:DAYS:1";
        record(
            &conn,
            held,
            "051910",
            "SCENARIO_READY",
            Some("ACTIVE"),
            Some(at(held, 400_000)),
        );
        record(
            &conn,
            "068270:S09@1.2.0:SCOPE:DAYS:1",
            "068270",
            "DISCOVERED",
            None,
            None,
        );
        let watch = "373220:S09@1.2.0:SCOPE:DAYS:1";
        record(
            &conn,
            watch,
            "373220",
            "SCENARIO_READY",
            Some("WATCH"),
            Some(at(watch, 350_000)),
        );
        record(
            &conn,
            "005930:S09@1.2.0:SCOPE:DAYS:1",
            "005930",
            "SCENARIO_READY",
            Some("WATCH"),
            None,
        );
        drop(conn);
        RuntimeConfig {
            state_dirs: vec![t.state.clone()],
            shadow_configs: vec![shadow(
                t,
                &["005930", "000660", "035420", "051910", "068270", "373220"],
            )],
        }
    }

    /// `v` with every `{"ref": id}` of `data`'s reason dictionary put back.
    fn resolved(data: &Value, v: &Value) -> Value {
        match v {
            Value::Object(map) => {
                if map.len() == 1
                    && let Some(Value::String(id)) = map.get("ref")
                {
                    return data[blank::REASON_DICT][id.as_str()].clone();
                }
                Value::Object(
                    map.iter()
                        .map(|(k, x)| (k.clone(), resolved(data, x)))
                        .collect(),
                )
            }
            Value::Array(items) => Value::Array(items.iter().map(|x| resolved(data, x)).collect()),
            other => other.clone(),
        }
    }

    fn row_of(data: &Value, instrument: &str) -> Value {
        let row = data["rows"]
            .as_array()
            .expect("rows")
            .iter()
            .find(|r| r["instrument_id"] == instrument)
            .unwrap_or_else(|| panic!("{instrument}"));
        resolved(data, row)
    }

    /// What the brief's 러너 후보 zone asks for.
    const BRIEF_STAGES: &str = "CANDIDATE,AI_SELECTED,ENTRY_WAIT,SIGNAL,ORDER";

    #[test]
    fn ledger_the_three_screens_read_the_same_row_of_an_instrument() {
        let t = temp("three");
        let config = ledger_fixture(&t);
        let read_as = |ask: Ask<'_>| {
            read(&t.root, &config, &names(), ask, NOW_US, None)
                .expect("read")
                .0
        };
        let candidates_page = read_as(ask(Some("KR"), Some("2026-11-02")));
        let stock_page = read_as(Ask {
            symbol: Some("000660"),
            ..ask(Some("KR"), Some("2026-11-02"))
        });
        let brief = read_as(Ask {
            stages: Some(BRIEF_STAGES),
            ..ask(Some("KR"), Some("2026-11-02"))
        });
        let row = row_of(&candidates_page, "000660");
        assert_eq!(row, row_of(&stock_page, "000660"));
        assert_eq!(row, row_of(&brief, "000660"));
        assert_eq!(stock_page["rows"].as_array().expect("rows").len(), 1);
        // The numbers each screen states, once: the rule trades an armed S·A candidate the AI
        // timed out on.
        assert_eq!(row["stage"], "ENTRY_WAIT");
        assert_eq!(row["entry"], "120000");
        assert_eq!(row["stock_grade"], "A");
        assert_eq!(row["card_grade"], "A");
        assert_eq!(row["group"], "OBSERVE");
        assert_eq!(lead(&row)["observe"]["code"], "AI_TIMEOUT");
        assert!(
            row["reason_line"]
                .as_str()
                .expect("line")
                .contains("AI 검수 시간 초과"),
            "{}",
            row["reason_line"]
        );
        // The brief reads only the stages that may still enter.
        let stages: Vec<&str> = brief["rows"]
            .as_array()
            .expect("rows")
            .iter()
            .map(|r| r["stage"].as_str().expect("stage"))
            .collect();
        assert_eq!(stages, ["ENTRY_WAIT"]);
        assert_eq!(brief["counts"]["stages"]["ENTRY_WAIT"], 1);
        assert_eq!(brief["scan"]["status"], "SKIPPED");
        // A name with no row on the stock page says why.
        let none = read_as(Ask {
            symbol: Some("999999"),
            ..ask(Some("KR"), Some("2026-11-02"))
        });
        assert_eq!(none["rows"], json!([]));
        assert!(none["absent"].as_str().is_some());
    }

    #[test]
    fn ledger_one_row_per_name_with_the_runner_candidates_and_lists_only_the_trading_targets() {
        let t = temp("rows");
        let config = ledger_fixture(&t);
        let (data, _) = read(
            &t.root,
            &config,
            &names(),
            ask(Some("KR"), Some("2026-11-02")),
            NOW_US,
            None,
        )
        .expect("read");
        let order: Vec<&str> = data["rows"]
            .as_array()
            .expect("rows")
            .iter()
            .map(|r| r["instrument_id"].as_str().expect("id"))
            .collect();
        // 워치리스트 first (no ATR here, so no 후보): the rule entry, then by the card score — then
        // the names off the 후보 page (L-1).
        assert_eq!(
            order,
            ["000660", "005930", "051910", "035420", "068270", "373220"]
        );
        let lists: Vec<Option<&str>> = data["rows"]
            .as_array()
            .expect("rows")
            .iter()
            .map(|r| r["list"].as_str())
            .collect();
        let watchlist = Some(LIST_WATCHLIST);
        assert_eq!(lists, [watchlist, watchlist, watchlist, None, None, None]);
        assert_eq!(
            data["counts"]["lists"],
            json!({"candidate": 0, "watchlist": 3})
        );
        assert_eq!(data["counts"]["all"], 6);
        assert_eq!(
            data["counts"]["origins"],
            json!({"card": 3, "runner": 3, "scan": 0})
        );
        assert_eq!(data["counts"]["stages"]["HELD"], 1);
        assert_eq!(data["counts"]["stages"]["AI_WATCH"], 1);
        assert_eq!(data["counts"]["stages"]["OBSERVE"], 3);
        // The setups no runner candidate holds are the setup screen's, not the ledger's (L-1).
        assert_eq!(data["scan"]["status"], "SKIPPED");
        assert!(
            data["rows"]
                .as_array()
                .expect("rows")
                .iter()
                .all(|r| r["origin"] != "SCAN")
        );
        // One row per name: 005930's second package (no card row) is a setup of the same row; the
        // card setup leads it.
        let samsung = row_of(&data, "005930");
        assert_eq!(samsung["setups"].as_array().expect("setups").len(), 2);
        assert_eq!(samsung["lead"], 0);
        assert_eq!(samsung["stage"], "AI_WATCH");
        assert_eq!(samsung["setups"][1]["stage"], "OBSERVE");
        assert_eq!(samsung["setups"][1]["observe"]["code"], NO_CARD_ROW);
        // The runner's candidates with no card row (the 후보 page's dropped watch-list rows).
        let held = row_of(&data, "051910");
        assert_eq!(held["origin"], "RUNNER");
        assert_eq!(held["stage"], "HELD");
        assert_eq!(held["entry"], "400000");
        assert_eq!(
            held["reason_line"],
            "셋업 카드 없음 · 진입이 체결돼 포지션이 열림"
        );
        assert_eq!(
            row_of(&data, "068270")["wait"]["code"],
            "LISTS_NOT_SCENARIO_READY"
        );
        let low = row_of(&data, "373220");
        assert!(
            low["wait"]["text"]
                .as_str()
                .expect("t")
                .contains("(카드 C)"),
            "{}",
            low["wait"]
        );
        // Off the 후보 page, and why: the lead's wait; no ATR read for it.
        let off = row_of(&data, "373220");
        assert!(off["list"].is_null());
        assert!(
            off["list_blank_reason"]["text"]
                .as_str()
                .expect("t")
                .starts_with("자동매매 대상 밖"),
            "{}",
            off["list_blank_reason"]
        );
        assert!(off["entry_distance_atr_milli"].is_null() && off["atr"].is_null());
        // A watchlist name with no ATR (no lake here): 워치리스트, never 후보, and why.
        let watched = row_of(&data, "005930");
        assert_eq!(watched["list"], "WATCHLIST");
        assert_eq!(watched["ai_verdict"], "WATCH");
        assert!(watched["entry_distance_atr_milli"].is_null());
        assert!(
            watched["entry_distance_atr_milli_blank_reason"]["text"]
                .as_str()
                .expect("t")
                .contains("ATR(14) 없음"),
            "{}",
            watched["entry_distance_atr_milli_blank_reason"]
        );
        assert_eq!(row_of(&data, "000660")["ai_verdict"], "RULE");
        // Every row has a reason line, in words — never a code.
        let codey = |text: &str| {
            text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                .any(|w| w.contains('_') && w.chars().all(|c| c.is_ascii_uppercase() || c == '_'))
        };
        for r in data["rows"].as_array().expect("rows") {
            let line = r["reason_line"].as_str().expect("line");
            assert!(!line.is_empty() && !codey(line), "{line}");
        }
        assert!(
            blank::reasonless_nulls(&data).is_empty(),
            "{:?}",
            blank::reasonless_nulls(&data)
        );
    }

    #[test]
    fn ledger_refuses_an_unknown_stage_and_pages_a_kept_computation() {
        let t = temp("stage");
        fixture(&t, true);
        assert!(matches!(
            read(
                &t.root,
                &runtime(&t),
                &names(),
                Ask {
                    stages: Some("ENTRY_WAIT,NOPE"),
                    ..ask(Some("KR"), Some("2026-11-02"))
                },
                NOW_US,
                None,
            ),
            Err(Refused::Invalid("INVALID_STAGE", _))
        ));
        let key = format!("ledger-page-test-{}", std::process::id());
        let first = paged(key.clone(), None, 0, NOW_US, || {
            Ok((json!({"rows": [1, 2, 3], "market": "KR"}), Vec::new()))
        })
        .expect("first")
        .0;
        assert_eq!(first["page"]["total"], 3);
        assert!(first["page"]["next_offset"].is_null());
        assert_eq!(first["market"], "KR");
        // Within the kept time (or naming its snapshot) the same computation answers.
        let snapshot = first["page"]["snapshot"]
            .as_str()
            .expect("snapshot")
            .to_owned();
        let again = paged(
            key,
            Some(snapshot.as_str()),
            2,
            NOW_US + KEPT_US * 2,
            || Ok((json!({"rows": []}), Vec::new())),
        )
        .expect("again")
        .0;
        assert_eq!(again["rows"], json!([3]));
        assert_eq!(again["page"]["offset"], 2);
    }

    /// O-23: a ledger read with no ATR book holding answers at once — the 워치리스트 rows' ATR
    /// blank `NOT_READY` "ATR 계산 중", `atr_book` `BUILDING` — and starts the build; the next
    /// read takes the ATR and the daily marks from the book, walking no month of the index.
    #[test]
    fn ledger_answers_at_once_while_the_atr_book_builds_then_reads_it() {
        use crate::surface_http::analysis::InstrumentReads;
        use crate::surface_http::analysis::d1_facts::testkit::{kst, sessions, write_d1};
        let t = temp("atrbook");
        let config = ledger_fixture(&t);
        let day = |text: &str| NaiveDate::parse_from_str(text, "%Y-%m-%d").expect("date");
        write_d1(
            &t.root,
            &["005930", "000660", "051910"],
            &sessions(day("2026-11-02"), 130),
        );
        let reads = InstrumentReads::new(&t.root);
        let now_us = kst(day("2026-11-03"), 10, 0) / 1_000;
        let read_now = || {
            read(
                &t.root,
                &config,
                &names(),
                ask(Some("KR"), Some("2026-11-02")),
                now_us,
                Some(&reads),
            )
            .expect("read")
            .0
        };
        let started = std::time::Instant::now();
        let cold = read_now();
        let took = started.elapsed();
        assert!(took < std::time::Duration::from_secs(3), "{took:?}");
        assert_eq!(
            cold["atr_book"]["status"], "BUILDING",
            "{}",
            cold["atr_book"]
        );
        let watched = row_of(&cold, "005930");
        assert_eq!(watched["list"], LIST_WATCHLIST);
        assert!(watched["entry_distance_atr_milli"].is_null());
        assert_eq!(
            watched["entry_distance_atr_milli_blank_reason"]["code"],
            "NOT_READY"
        );
        assert!(
            watched["entry_distance_atr_milli_blank_reason"]["text"]
                .as_str()
                .expect("text")
                .starts_with("ATR 계산 중"),
            "{}",
            watched["entry_distance_atr_milli_blank_reason"]
        );
        // The read started the build (in the background); once done the next read has the ATR.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while reads.d1_facts().builds() == 0 || reads.d1_facts().building_since("KR").is_some() {
            assert!(std::time::Instant::now() < deadline, "the book never built");
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let finds = reads.index().finds();
        let warm = read_now();
        assert_eq!(warm["atr_book"]["status"], "READY", "{}", warm["atr_book"]);
        let row = row_of(&warm, "005930");
        assert_eq!(row["atr_day"], "2026-11-02");
        assert!(row["atr"].is_string(), "{}", row["atr"]);
        assert!(row["entry_distance_atr_milli"].is_i64(), "{row}");
        // The mark is the book's last close (no quote source in the fixture), dated.
        assert_eq!(row["current"]["source"], "D1_CLOSE", "{}", row["current"]);
        // Neither the ATR nor the marks walked a month of the index.
        assert_eq!(reads.index().finds(), finds);
        assert_eq!(reads.d1_facts().builds(), 1);
        // The pipeline block is there, each step with a state (no scheduler folder here: why).
        let steps = warm["pipeline"]["steps"].as_array().expect("steps");
        assert_eq!(
            steps
                .iter()
                .map(|s| s["step"].as_str().expect("step"))
                .collect::<Vec<_>>(),
            ["SCAN", "AI", "BATCH"]
        );
        assert_eq!(warm["pipeline"]["cards"]["rows"], 3);
        assert!(
            blank::reasonless_nulls(&warm).is_empty(),
            "{:?}",
            blank::reasonless_nulls(&warm)
        );
    }
}
