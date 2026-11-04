//! Axum routes of `stock-surface serve` (`plan/UI.md` §14, §15).
//!
//! | route | answer |
//! |---|---|
//! | `GET /api/v1/health` | `ui.health.v1` (built per request: `importer`, `ws`) |
//! | `GET /api/v1/safety` | `ui.safety.v1` |
//! | `GET /api/v1/index-strip` | `ui.index_strip.v1` |
//! | `GET /api/v1/symbols/search?q=&limit=` | `ui.symbol_search.v1` |
//! | `GET /api/v1/symbols/dictionary` | `ui.symbol_dictionary.v1` |
//! | `GET /api/v1/briefing` | `ui.briefing.v1` |
//! | `GET /api/v1/sector-flow` | `ui.sector_flow.v1` |
//! | `GET /api/v1/market-context` | `ui.market_context.v1` |
//! | `GET /api/v1/macro-panel` | `ui.macro_panel.v1` — the briefing's macro panel: rates and the Treasury curve, USD/KRW and the Fed H.10 dollar and currencies, VIX · VKOSPI · the K200 put/call ratio, WTI · Brent, QQQ and the sector SPDRs, the KR industry indexes; each cell value, change, twenty-point line, source, as-of, cadence and age, the items with no allowed source listed in `omitted` — materialized each tick from the market-context reader, the atlas tree's D1 closes and the map sweep, `/ws/v1` topic `macro_panel` ([`super::macro_panel`], DESK-1018 C5) |
//! | `GET /api/v1/market-direction` | `ui.market_direction.v1` — the briefing's market direction: per market a verdict word (우호 · 중립 · 경계) with the evidence that made it, each item a level read against its own history and one line of meaning, and the K200 option chain's volatility read — a fixed display rule (`direction.2026-10-27.2`), never a runner input; materialized each tick from the market-context reader and the atlas tree's benchmark D1 closes, `/ws/v1` topic `market_direction` ([`super::market_direction`]) |
//! | `GET /api/v1/calendar/reading?id=` | `ui.calendar_reading.v1` — one calendar row's release reading, which the list leaves out (`has_release_reading`; [`super::calendar_lists::compact`], FIX-1021 B8), and for an indicator row its change from the previous value (`versus`) and its indicator's past releases (`history`); unknown id `404` |
//! | `GET /api/v1/calendar[?lists=HELD,INTEREST,…]` | `ui.calendar.v1` — with `lists=` the published calendar narrowed to those lists as its own snapshot ([`super::calendar_lists`], DESK-1018 C9; malformed `422`, unreadable `503`) |
//! | `GET /api/v1/market-session` | `ui.market_session.v1` — both markets' session from the boot calendars, computed on request ([`super::market_session`]) |
//! | `GET /api/v1/events` | `ui.event_radar.v1` |
//! | `GET /api/v1/automation/summary` | `ui.automation.v1` |
//! | `GET /api/v1/candidates?view=top5\|full` | `ui.candidate_row.v1` (default `top5`; another view `422`) |
//! | `GET /api/v1/briefing/reports` | `ui.session_report_index.v1` |
//! | `GET /api/v1/briefing/report?date=&kind=[&sequence=]` | `ui.session_report.v1` (default = the last sequence); built on request or ahead by the importer, the last eight kept ([`super::materializer::ReportCache`]) |
//! | `GET /api/v1/briefing/report/facts?date=&kind=[&sequence=]&section=&label=[&offset=0][&limit=50]` | `ui.session_report_facts.v1`, `limit` 1–200 |
//! | `GET /api/v1/runtime/auto?market=KR\|US[&account=]` | `ui.runtime_auto.v1` (plan/UI.md §16, `source.kind = RUNTIME`); the market's Shadow account, or with `account=` that account read on request (unknown `404`) |
//! | `GET /api/v1/runtime/account?market=KR\|US[&account=]` | `ui.runtime_account.v1` (same `account=` rule) |
//! | `GET /api/v1/runtime/system` | `ui.runtime_health.v1` |
//! | `GET /api/v1/runtime/lane?market=&lane=[&offset=0][&limit=50]` | `ui.runtime_lane.v1`, read on request |
//! | `GET /api/v1/runtime/candidate?id=` | `ui.runtime_candidate.v1`, read on request |
//! | `GET /api/v1/runtime/position?id=` | `ui.runtime_position.v1`, read on request |
//! | `GET /api/v1/discover?market=KR\|US` | `ui.discover.v1` (plan/UI.md §17 — scan export joined with the runner) |
//! | `GET /api/v1/scenario?market=KR\|US&instrument=` | `ui.scenario_request.v1` (plan/UI.md §17.1 — the runner's S04 rule over the lake's completed daily bars, computed on request, read only; [`super::scenario`]) |
//! | `GET /api/v1/instrument/outlook?market=&symbol=` · `POST /api/v1/instrument/outlook/summary` | `ui.instrument_outlook.v1` (plan/UI.md §19.2 — the runner's own rules over the same lake bars as one fact bundle; the POST queues one explanation row; [`super::outlook`]) |
//! | `GET /api/v1/instrument/plan?market=&symbol=` | `ui.symbol_plan.v1` (plan/STR.md STR-24 — the conditional plan: what the runner's S04 rule waits for, where, on what evidence, stop and ladder, in template sentences; read only; [`super::symbol_plan`]) |
//! | `GET /api/v1/screener` | `ui.screener.v1` |
//! | `GET /api/v1/screener/rows?market=KR\|US[&offset=&snapshot=]` | `ui.screener_rows.v1` — one page of a market's 꿀종목 rows, which the screener leaves out (`discover.rows_paged`; [`super::discover::take_rows`]); the build `snapshot` names while kept (the last three, [`super::discover::KeptScreener`]), else the last build's, its `page.snapshot` saying which |
//! | `GET /api/v1/discover/runner-rows?market=KR\|US[&offset=&snapshot=]` | `ui.runner_rows.v1` — every open runner candidate of a market in pages (the discover model carries the newest 200), read on request and kept 30 s ([`super::discover::runner_rows`]) |
//! | `GET /api/v1/setups` paging | `offset=` and `snapshot=` page the kept screen ([`super::setup_screen`] **Pages**) |
//! | `GET /api/v1/setups?market=KR\|US[&setup=&timing=&archetype=&bucket=]` | `ui.setup_screen.v1` — the latest knowable `scan_setup` run as one row per fired pair, server facets, the runner's candidate on the pair, read on request ([`super::setup_screen`], STR-31 §6) |
//! | `GET /api/v1/runtime/portfolio?market=KR\|US[&account=]` | `ui.runtime_portfolio.v1` (plan/UI.md §18), read on request; the market's Shadow account, or with `account=` that account (blank `422`, unknown `404`) |
//! | `GET /api/v1/runtime/scenario-board?market=KR\|US[&rows=LOT\|CANDIDATE]` | `ui.scenario_board.v1` — every open scenario and open lot of the market's Shadow deployments in one read: E/X/H/target, mark and distance, entry state, wait label and expiry for a scenario; average, X, the stop in force, zone, ladder and (not held yet) the entry limit's distance for a lot; `rows=` keeps one kind (DESK-1018 C7, [`super::runtime::scenario_board`]) |
//! | `GET /api/v1/runtime/portfolio-risk?market=KR\|US[&account=]` | `ui.portfolio_risk.v1` — the account's holdings as one book: sector exposure, portfolio beta and beta-adjusted exposure, pairwise correlation, and today's P&L per fill (the brokers' 일간 손익), read on request (same `account=` rule; [`super::runtime::portfolio_risk`], DESK-1018 C3) |
//! | `GET /api/v1/runtime/alert-feed?market=KR\|US` | `ui.alert_feed.v1` — the desk alert centre: the market's state transitions of the last seven days derived from the runner's stores and the lake's filing lists (protective sells, holding events, candidate moves, interest filings), ×N folded and in four tiers, read on request and polled by the desk shell — no `/ws/v1` topic ([`super::runtime::alert_feed`], DESK-1018 C4) |
//! | `GET /api/v1/runtime/pnl?market=KR\|US[&account=paper\|toss]` | `ui.runtime_pnl.v1` — the account's P&L by session, ISO week, month and year with the closes it is read from and a server-built curve: `paper` (default) on the broker's session closes (`account_day`) from the paper account's opening record, `toss` on the published Toss market curve (`flows_unknown`), read on request ([`super::runtime::pnl`]) |
//! | `GET /api/v1/runtime/strategies?market=KR\|US` | `ui.strategies.v1` — the 자동매매 › 전략 page: every package the runner runs (the members and the versions held `NO_NEW` beside them, verified as the runner verifies them), each one's rules in words from its own IR, and the market's lots of each strategy and version — the portfolio answer's rows, read on request ([`super::runtime::strategies`]) |
//! | `GET /api/v1/lists?market=KR\|US` | `ui.lists.v1` — the desk's three lists in one read: the owner's interest list (the desk ledger, its state), the runner's watch and today's candidate lists and today's moves between them (none kept since runtime generation 29: each `null` with that cause), and per symbol the alert centre's latest alert, the KRX designation, the quote, the newest filing and the next earnings date, read on request ([`super::runtime::lists`], DESK-1018 C9) |
//! | `GET /api/v1/lists/moves?market=KR\|US[&offset=&snapshot=]` | `ui.lists_moves.v1` — one page of a market's list moves of today, which `ui.lists.v1` leaves out (`moves_paged`; [`super::runtime::lists::take_moves`]); always the last computation's, its `page.snapshot` saying which |
//! | `GET /api/v1/runtime/paper?market=KR\|US&account=` | `ui.runtime_paper.v1` — a paper (모의투자) account's venue status, broker cash, unknown orders, reconcile divergence and contest conditions, read on request (blank `422`, unknown `404`; [`super::runtime::paper`]) |
//! | `GET /api/v1/runtime/live-book?account=` | `ui.runtime_live_book.v1` — one declared live account's book: holdings by lot (each lot's economic book and whether a person acted on an auto lot) beside Toss's position, the live execd's orders and fills beside Toss's row of each order (status, filled, commission, tax), its unresolved reconcile rows, the backup stops and their outcomes, the runner's realized and unrealized P&L at the declared fee schedule; agreement per holding and order, never one side picked, read on request ([`super::runtime::live_book`]) |
//! | `GET /api/v1/runtime/live-accounts` | `ui.runtime_live_accounts.v1` — every live account the deployment declares with the live execd's status: the venue, the account's ON and the command it rests on, the six ON prerequisites as execd states them, new-risk readiness, broker cash, backup stops, or "실거래 계좌 미선언", read on request ([`super::runtime::live`]) |
//! | `GET /api/v1/runtime/paper-accounts` | `ui.runtime_paper_accounts.v1` — every paper account the runner's `paper_account_status.json` states or the deployment declares (`OPEN`/`EXCLUDED` and why, the opening record, whether the runtime now beating wrote the file), or "모의 계좌 미선언", read on request |
//! | `GET /api/v1/runtime/holding-events?market=KR\|US` | `ui.runtime_holding_events.v1` — the runner's holdings joined with the collected event caches (STR-9), read on request ([`super::runtime::holding_events`]) |
//! | `GET /api/v1/ai/selection?market=KR\|US[&session=][&symbol=][&stage=][&offset=&snapshot=]` · `GET /api/v1/ai/selection/detail?market=&symbol=&setup=[&session=]` | `ui.ai_selection.v1` · `ui.ai_selection_detail.v1` — the candidate ledger (DESK-1101 P1-2): one row per market, session and instrument with its stage, setups, AI final selection (최종 후보 · 관심 · 제외 · 관찰 and why) and reason line — the 자동매매 › 후보 page (whole, with the setups no runner candidate holds), the brief's 러너 후보 zone (`stage=`), the stock page's candidate block (`symbol=`); the run and the market read; paged; one candidate's review with its cited facts, the scenario before and after the AI, the three grades — read on request from the runner's file, the batch's store, the runner's records and the setup screen, all read-only ([`super::runtime::ai_selection`], [`super::runtime::ledger`]) |
//! | `GET /api/v1/ai/measure?market=KR\|US` | `ui.ai_measure.v1` — the AI final selection measured (자동매매 › 수익 'AI 관문 성과'): per 3 · 5 · 10 sessions the final candidates beside the watched and rejected S/A names (excess over KOSPI · SPY before costs, stop rate, MFE, sample size and `SMALL` under 30 or 5 sessions) and the AI's checked scenario picks against the scenario's own — read on request from the analysis lake `ai_selection_outcome.v1` (`stock-analysis ai-measure`) ([`super::runtime::ai_measure`]) |
//! | `GET /api/v1/ai/spend` | `ui.ai_spend.v1` — the 시스템 › 상태 line: today's AI selection spend against the day's cap, this month's spend of every call against the month's cap, each market's last selection run — read on request from the usage ledger, the selection configuration and the batch's store ([`super::runtime::ai_spend`]) |
//! | `GET /api/v1/runtime/gates?market=KR\|US` | `ui.runtime_gates.v1` — the runner's gate preview now: per waiting candidate, the refusing gate and the planner's condition, the sized request before arbitration, or why not previewed (desk <-> runner parity 5), read on request ([`super::runtime::gates`]) |
//! | `GET /api/v1/instrument/flow-intraday?market=&symbol=` | `ui.instrument_flow_intraday.v1` — one instrument's intraday flow: KR foreign-broker and program net and the provisional estimate (`investor_intraday.v1`), 체결강도 and aggressor volume per minute (`trade_flow.v1`), the socket's large prints (`trade_prints_large.v1`), the ten-level depth change (`quotes.v3`); US the same where the market has the source (investor types not supported, FINRA short volume stopped); read on request, no `/ws/v1` topic — the desk polls it ([`super::analysis::flow_intraday`], DESK-1018 C6) |
//! | `GET /api/v1/instrument?market=&symbol=[&section=]` · `/api/v1/instrument/chart?market=&symbol=[&tf=D1][&limit=]` · `/api/v1/instrument/quick?market=&symbol=` · `/api/v1/instrument/order-preview?market=&symbol=&account=&side=[&price=&qty=]` · `/api/v1/runtime/instrument?market=&symbol=` · `/api/v1/runtime/sell-slots?market=[&symbol=]` · N-PORT `/api/v1/instrument/fund-holders` · `/api/v1/instrument/fund` · `/api/v1/instrument/fund-overlap` · `/api/v1/atlas/fund-positioning` | plan/UI.md §19 종목분석, read on request ([`super::analysis`], [`super::analysis::nport`]) |
//! | `GET /api/v1/atlas/map?market=KR\|US` | `ui.market_map.v1` (plan/UI.md §21) |
//! | `GET /api/v1/atlas/intraday?market=KR\|US` | `ui.atlas_intraday.v1` — the map's intraday change from the collector's sweep (`docs/research/2026-10-12-briefing-split-atlas-memo.md` §10, [`atlas::intraday`]) |
//! | `GET /api/v1/atlas/relations?market=&code=[&depth=1\|2]` | `ui.relationship_graph.v1`, built per request from the importer's atlas index; unknown instrument `404` |
//! | `GET /api/v1/atlas/sectors` | `ui.sector_tree.v1` (plan/UI.md §21.1) |
//! | `GET /api/v1/atlas/field?market=&id=[&offset=&limit=]` | `ui.field_members.v1` (§21.1), built per request; unknown field `404` |
//! | `GET /api/v1/atlas/sector-rotation?market=[&days=]` | `ui.sector_rotation.v1` — sectors × the last sessions against the market ([`atlas::sector_rotation`], DESK-1018 C9′) |
//! | `GET /api/v1/atlas/rotation?market=&parent=[&days=&limit=]` | `ui.rs_rotation.v1` (§21.3), built from the tree's closes on the first request and kept per atlas index ([`atlas::rotation::Cache`]); unknown sector/field `404` |
//! | `GET /api/v1/atlas/knowledge` | `ui.knowledge.v1` |
//! | `GET /api/v1/atlas/library` | `ui.report_library.v1` |
//! | `GET /api/v1/commands` · `POST /api/v1/commands` · `GET /api/v1/commands/receipt?id=` | plan/UI.md §22 operator commands ([`super::command`]) |
//! | `GET /api/v1/analysis/request?market=&symbol=` · `POST /api/v1/analysis/request` | plan/UI.md §19.1 analysis requests ([`super::analysis_request`]) — a request row for the analysis job, no command |
//! | `GET /ws/v1` | `hello` then `invalidate` messages; a client's `watch` adds `live` messages for that instrument ([`super::live`]) |
//! | any method on any other `/api/*` or `/ws/*` path | `404` JSON |
//! | another method on a route above | `405` |
//! | everything else, `GET`/`HEAD` | `ui/desk/dist`: an existing file; `/assets/*` strictly (`404` when missing); other paths fall back to `index.html`; `503` JSON while the directory is missing |
//! | everything else, another method | `405` JSON |
//!
//! A report request with a malformed parameter — `date` must be a calendar
//! date — is `422`; a brief, section or list fact that does not exist is
//! `404`; a brief whose body breaks the contract is `200` with `data: null`
//! and the reason on its `source.files` entry (`UNREADABLE`); a brief that
//! cannot be read right now (contention, a vanished file) is `503` with
//! `Retry-After` — not a verdict, nothing is kept.
//!
//! Three routes write: `POST /api/v1/commands` (plan/UI.md §22 — the
//! audited human path — brakes and the two manual releases, no order, no
//! mode change — same-origin, token and the operator's own process; see
//! [`super::command`]), `POST /api/v1/analysis/request` (plan/UI.md §19.1
//! — one request row in the analysis request queue, under the same
//! browser and user checks; see [`super::analysis_request`]) and
//! `POST /api/v1/instrument/outlook/summary` (plan/UI.md §19.2 — one
//! explanation request row, the same header checks; see
//! [`super::outlook`]). Every request must name a loopback `Host`
//! (DNS-rebinding guard) and a WebSocket upgrade from a browser must come
//! from a loopback `Origin`.
//!
//! Responses carry `ETag: W/"<snapshot_id>"`, answer a matching
//! `If-None-Match` with `304`, and send the br or gzip body prepared when the
//! snapshot was built if `Accept-Encoding` allows (`Vary: Accept-Encoding`).
//! A static file in a text format over 1 KB is compressed once when it is read
//! (`/assets/*` at start, anything else on its first request or after it
//! changes). `/assets/*` are served `public, max-age=31536000, immutable`;
//! `index.html` and the other root files `no-cache`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::SystemTime;

use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::rejection::QueryRejection;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Query, Request, State};
use axum::http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode, Uri, header};
use axum::middleware::{self, Next};
use axum::response::Response;
use axum::routing::get;
use serde_json::{Value, json};

use super::atlas;
use super::briefing;
use super::envelope::{Effort, Encoded, Published, SourceFile};
use super::hub::Hub;
use super::materializer::{Model, Store, now_us};
use super::models;
use super::runtime::{self, Refused};
use crate::legacy_import::SourceStatus;
use crate::legacy_import::py::{kst_text_or_raw, normalized_date, rfc3339_micros};
use crate::legacy_import::reports::{self, FACT_PAGE_MAX, KINDS, LIST_CAP, PageError, ReadError};
use crate::legacy_import::universe::{self, DEFAULT_LIMIT};

/// Shared by every handler.
#[derive(Clone)]
pub struct AppState {
    /// Published read models (and the session-report bodies kept).
    pub store: Arc<Store>,
    /// WebSocket fan-out.
    pub hub: Arc<Hub>,
    /// `ui/desk/dist` and its compressed-file cache.
    pub assets: Arc<Assets>,
    /// Operator commands (plan/UI.md §22): the command route and its gate
    /// (its token and user check also guard the analysis request route).
    pub commands: Arc<super::command::Gate>,
    /// Analysis requests (plan/UI.md §19.1): the request queue route.
    pub analysis_requests: Arc<super::analysis_request::Requests>,
    /// Company reports (`plan/impl/COMPANY-REPORT.md` §6): the report queue route; the separate
    /// report worker writes.
    pub company_reports: Arc<super::company_report::Reports>,
    /// The desk's live view over `/ws/v1` ([`super::live`]).
    pub live: Arc<super::live::LiveHub>,
}

/// The router.
pub fn router(state: AppState) -> Router {
    super::blocking::set_log_dir(state.store.repo_root().join("data/state/logs/desk"));
    let reading = state.clone();
    Router::new()
        .route("/api/v1/health", get(health))
        .route("/api/v1/safety", get(safety))
        .route("/api/v1/index-strip", get(index_strip))
        .route("/api/v1/symbols/search", get(search))
        .route("/api/v1/symbols/dictionary", get(dictionary))
        .route("/api/v1/briefing", get(briefing_model))
        .route("/api/v1/sector-flow", get(sector_flow))
        .route("/api/v1/market-context", get(market_context))
        .route("/api/v1/macro-panel", get(macro_panel))
        .route("/api/v1/market-direction", get(market_direction))
        .route(
            "/api/v1/instrument/flow-intraday",
            get(instrument_flow_intraday),
        )
        .route("/api/v1/calendar", get(calendar))
        .route("/api/v1/calendar/reading", get(calendar_reading))
        .route("/api/v1/events", get(events))
        .route("/api/v1/automation/summary", get(automation))
        .route("/api/v1/candidates", get(candidates))
        .route("/api/v1/briefing/reports", get(report_index))
        .route("/api/v1/briefing/report", get(report))
        .route("/api/v1/briefing/report/facts", get(report_facts))
        .route("/api/v1/runtime/auto", get(runtime_auto))
        .route("/api/v1/runtime/account", get(runtime_account))
        .route("/api/v1/runtime/system", get(runtime_system))
        .route("/api/v1/runtime/lane", get(runtime_lane))
        .route("/api/v1/runtime/candidate", get(runtime_candidate))
        .route("/api/v1/runtime/position", get(runtime_position))
        .route("/api/v1/discover", get(discover_model))
        .route("/api/v1/screener", get(screener_model))
        .route("/api/v1/screener/rows", get(screener_rows))
        .route("/api/v1/discover/runner-rows", get(runner_rows_model))
        .route("/api/v1/setups", get(setup_screen_model))
        .route("/api/v1/runtime/portfolio", get(runtime_portfolio))
        .route(
            "/api/v1/runtime/portfolio-risk",
            get(runtime_portfolio_risk),
        )
        .route(
            "/api/v1/runtime/scenario-board",
            get(runtime_scenario_board),
        )
        .route("/api/v1/runtime/alert-feed", get(runtime_alert_feed))
        .route("/api/v1/runtime/pnl", get(runtime_pnl))
        .route("/api/v1/runtime/strategies", get(runtime_strategies))
        .route("/api/v1/lists", get(lists_model))
        .route("/api/v1/lists/moves", get(lists_moves))
        .route("/api/v1/runtime/paper", get(runtime_paper))
        .route(
            "/api/v1/runtime/paper-accounts",
            get(runtime_paper_accounts),
        )
        .route("/api/v1/runtime/live-accounts", get(runtime_live_accounts))
        .route("/api/v1/runtime/live-book", get(runtime_live_book))
        .route(
            "/api/v1/runtime/holding-events",
            get(runtime_holding_events),
        )
        .route("/api/v1/runtime/gates", get(runtime_gates))
        .route("/api/v1/account", get(account_model))
        .route("/api/v1/system/data", get(system_data))
        .route("/api/v1/system/logs", get(system_logs))
        .route("/api/v1/stack/health", get(stack_health))
        .route("/api/v1/atlas/map", get(atlas_map))
        .route("/api/v1/atlas/intraday", get(atlas_intraday))
        .route("/api/v1/atlas/relations", get(atlas_relations))
        .route("/api/v1/atlas/sectors", get(atlas_sectors))
        .route("/api/v1/atlas/field", get(atlas_field))
        .route("/api/v1/atlas/rotation", get(atlas_rotation))
        .route("/api/v1/atlas/sector-rotation", get(atlas_sector_rotation))
        .route("/api/v1/atlas/knowledge", get(atlas_knowledge))
        .route("/api/v1/atlas/library", get(atlas_library))
        .route("/api/v1/atlas/graph", get(atlas_graph))
        .route("/api/v1/atlas/logo", get(atlas_logo))
        .route("/ws/v1", get(websocket))
        .merge(super::analysis::routes())
        .merge(super::analysis_request::routes())
        .merge(super::company_report::routes())
        .merge(super::scenario::routes())
        .merge(super::market_session::routes())
        .merge(super::outlook::routes())
        .merge(super::symbol_plan::routes())
        .merge(super::command::routes())
        .merge(super::alert_mute::routes())
        .merge(super::interest_list::routes())
        .merge(super::runtime::ai_selection::routes())
        .merge(super::runtime::ai_measure::routes())
        .merge(super::runtime::ai_spend::routes())
        .fallback(fallback)
        .layer(middleware::from_fn_with_state(reading, note_request))
        .layer(middleware::from_fn(loopback_host))
        .with_state(state)
}

/// Every request tells the importer someone is reading ([`Store::touch`]):
/// the importer keeps its poll interval while the desk is read and slows to
/// its idle interval when nobody has asked for a while.
///
/// [`Store::touch`]: super::materializer::Store::touch
async fn note_request(State(state): State<AppState>, request: Request, next: Next) -> Response {
    let now = now_us();
    state.store.touch(now);
    if let Some(running_us) = state.store.first_tick_running_us(now) {
        let page_read = request.method() == Method::GET && state.store.pages_ready();
        // The query as the handlers read it: a route naming a market waits for that market's.
        let pairs = Query::<Vec<(String, String)>>::try_from_uri(request.uri())
            .map(|Query(pairs)| pairs)
            .unwrap_or_default();
        let path = request.uri().path().to_string();
        // A model saved under the contract this executable has stands for it until the first
        // tick publishes it (`materializer::saved`) — served, and marked as what it is — on a
        // route that reads its models' slots alone ([`saved_serves`]).
        let serves_saved = saved_serves(&path, &pairs);
        if let Some(refused) =
            first_tick_gate(&path, &pairs, page_read, Some(running_us), &|model| {
                state.store.published(model)
                    || (serves_saved && state.store.saved_at(model).is_some())
            })
        {
            return refused;
        }
        let saved = serves_saved
            .then(|| saved_mark(&path, &pairs, now, &|model| state.store.saved_at(model)))
            .flatten();
        let mut response = next.run(request).await;
        if let Some((age_ms, text)) = saved {
            mark_saved(response.headers_mut(), age_ms, &text);
        }
        return response;
    }
    next.run(request).await
}

/// Whether a saved snapshot can stand for `path`'s models (`materializer::saved`): a route of
/// [`route_models`] that reads its models' slots alone — not the search (the universe), a
/// calendar reading (the readings), the 꿀종목 rows (their store), the relation network or a
/// field's members (the atlas index) — each of which the first tick writes beside its model, so a
/// saved model would be served beside nothing (11-04 review: the universe is written with the
/// dictionary ~4 s in, the readings and the rows just before their models, the index before the
/// graphs — none is saved), nor a runner model naming an account, which reads no model at all
/// (it answers once the names are stated, [`names_an_account`]).
fn saved_serves(path: &str, pairs: &[(String, String)]) -> bool {
    let beside = matches!(
        path,
        "/api/v1/symbols/search"
            | "/api/v1/calendar/reading"
            | "/api/v1/screener/rows"
            | "/api/v1/atlas/relations"
            | "/api/v1/atlas/field"
    );
    !beside && !names_an_account(path, pairs) && route_models(path, pairs).is_some()
}

/// The mark of a route answered from saved snapshots (`materializer::saved`) during the first
/// tick: the age of the oldest it reads (ms) and `저장본 · <시각 KST>` with why — `None` when the
/// route reads none (or reads more than published models).
fn saved_mark(
    path: &str,
    pairs: &[(String, String)],
    now_us: i64,
    saved_at: &dyn Fn(Model) -> Option<i64>,
) -> Option<(i64, String)> {
    let oldest = route_models(path, pairs)?
        .into_iter()
        .filter_map(saved_at)
        .min()?;
    let at = chrono::DateTime::from_timestamp_micros(oldest)
        .map(|at| {
            at.with_timezone(&chrono::FixedOffset::east_opt(9 * 3600).expect("KST"))
                .format("%m-%d %H:%M")
                .to_string()
        })
        .unwrap_or_else(|| "시각 변환 실패(저장 시각이 범위 밖)".to_string());
    Some((
        now_us.saturating_sub(oldest) / 1_000,
        format!(
            "저장본 · {at} — 데스크 재시작 뒤 첫 적재 전, 지난 실행이 게시한 값(첫 적재가 바꿈)"
        ),
    ))
}

/// `X-Stock-Served: stale` with the saved snapshot's age and why ([`saved_mark`]) — the marks a
/// kept answer carries ([`mark_served`]).
fn mark_saved(headers: &mut HeaderMap, age_ms: i64, text: &str) {
    headers.insert(HEADER_SERVED, HeaderValue::from_static("stale"));
    if let Ok(age) = HeaderValue::from_str(&age_ms.max(0).to_string()) {
        headers.insert(HEADER_AGE_MS, age);
    }
    if let Ok(value) = HeaderValue::from_str(&percent_encode(text)) {
        headers.insert(HEADER_RECOMPUTE_ERROR, value);
    }
}

/// The socket answers while the importer's first tick runs (2026-10-28: a 79e3b59d8 desk bound
/// 9120 and answered nothing for 900 s, its first tick never landing — the server started only
/// after it). Until a tick has completed, every `/api` route but health answers 503
/// `IMPORTER_FIRST_TICK` at once, with how long the first tick has run: nothing unpublished is
/// served and nothing waits on it. Health answers as it does for a stopped importer — 200, its
/// `importer.blank_reason` naming the first tick and its seconds. The assets and `/ws/v1` pass.
///
/// The instrument page's GET routes ([`instrument_page`]) pass too once `page_read` — a GET while
/// the tick has stated the names and the semantic overlay they join (`Store::pages_ready`): they
/// read no published model, only their own readers, so nothing unpublished is served
/// (2026-10-29: the stock page waited 517 s on a first tick it reads nothing of).
///
/// A route that answers from published models alone ([`route_models`]) passes once those models
/// are `published` — the first tick publishes each as it is built — and until then says which it
/// waits for ("첫 적재 중"; 2026-10-29: every other page waited 207–517 s for the slowest model of
/// the tick). Every other route waits for the whole first tick, as before.
fn first_tick_gate(
    path: &str,
    pairs: &[(String, String)],
    page_read: bool,
    first_tick_running_us: Option<i64>,
    published: &dyn Fn(Model) -> bool,
) -> Option<Response> {
    let running_us = first_tick_running_us?;
    if !path.starts_with("/api/") || path == "/api/v1/health" {
        return None;
    }
    if page_read && (instrument_page(path) || names_an_account(path, pairs)) {
        return None;
    }
    let text = match route_models(path, pairs) {
        Some(models) => {
            let waiting: Vec<&str> = models
                .into_iter()
                .filter(|model| !published(*model))
                .map(Model::topic)
                .collect();
            if waiting.is_empty() {
                return None;
            }
            format!(
                "임포터 첫 틱 진행 중({} 초째) — {} 첫 적재 중",
                running_us / 1_000_000,
                waiting.join(", ")
            )
        }
        None => first_tick_text(running_us),
    };
    let mut refused = json_error(
        StatusCode::SERVICE_UNAVAILABLE,
        "IMPORTER_FIRST_TICK",
        &text,
    );
    refused
        .headers_mut()
        .insert(header::RETRY_AFTER, HeaderValue::from_static("2"));
    Some(refused)
}

/// The published models a route answers from and nothing else — its handler reads their slots
/// (and what the importer writes before publishing them: the universe before the dictionary, the
/// calendar's readings before the calendar, the 꿀종목 rows before the screener, the atlas index
/// before the graphs — the relation network and a field's members read that index alone, so they
/// wait for the market's graph, not the whole tick: 11-01 the network waited 88 s, 11-03 184 s,
/// for a first tick it reads nothing else of). A route naming a
/// market (`market=`) reads that market's model; without one it is refused by its handler, and
/// waits here for both. `runtime/auto` and `runtime/account` naming an account read the runner at
/// request time over the names the tick stated first: they answer once those are stated
/// ([`names_an_account`]), never from a published or saved model. `None` = a route that reads more
/// than published models.
fn route_models(path: &str, pairs: &[(String, String)]) -> Option<Vec<Model>> {
    let by_market = |pick: fn(&str) -> Option<Model>| match last(pairs, "market").and_then(pick) {
        Some(model) => vec![model],
        None => ["KR", "US"].into_iter().filter_map(pick).collect(),
    };
    let model = match path {
        "/api/v1/safety" => Model::Safety,
        "/api/v1/index-strip" => Model::IndexStrip,
        "/api/v1/symbols/dictionary" | "/api/v1/symbols/search" => Model::Dictionary,
        "/api/v1/briefing" => Model::Briefing,
        "/api/v1/sector-flow" => Model::SectorFlow,
        "/api/v1/market-context" => Model::MarketContext,
        "/api/v1/macro-panel" => Model::MacroPanel,
        "/api/v1/market-direction" => Model::MarketDirection,
        "/api/v1/calendar" | "/api/v1/calendar/reading" => Model::Calendar,
        "/api/v1/events" => Model::EventRadar,
        "/api/v1/automation/summary" => Model::Automation,
        "/api/v1/candidates" if last(pairs, "view") == Some("full") => Model::CandidatesFull,
        "/api/v1/candidates" => Model::CandidatesTop5,
        "/api/v1/briefing/reports" => Model::SessionReports,
        "/api/v1/runtime/system" => Model::RuntimeSystem,
        "/api/v1/screener" | "/api/v1/screener/rows" => Model::Screener,
        "/api/v1/account" => Model::Account,
        "/api/v1/system/data" => Model::DataHealth,
        "/api/v1/system/logs" => Model::LogTail,
        "/api/v1/atlas/sectors" => Model::AtlasSectors,
        "/api/v1/atlas/knowledge" => Model::AtlasKnowledge,
        "/api/v1/atlas/library" => Model::AtlasLibrary,
        "/api/v1/runtime/auto" => return Some(by_market(Model::runtime_auto)),
        "/api/v1/runtime/account" => return Some(by_market(Model::runtime_account)),
        "/api/v1/discover" => return Some(by_market(Model::discover)),
        "/api/v1/atlas/map" => return Some(by_market(Model::atlas_map)),
        "/api/v1/atlas/intraday" => return Some(by_market(Model::atlas_intraday)),
        "/api/v1/atlas/graph" | "/api/v1/atlas/relations" | "/api/v1/atlas/field" => {
            return Some(by_market(Model::atlas_graph));
        }
        _ => return None,
    };
    Some(vec![model])
}

/// `runtime/auto` and `runtime/account` naming an account (`account=`): read on request over the
/// runner's stores, the instrument readers and the names (`runtime::auto_named` · `account_named`
/// through [`runtime_read_with`]) — like [`RUNTIME_PAGE_READS`], nothing a tick builds but the
/// names, so they answer once `page_read` (until 11-04 they waited for the market's published
/// model, which they do not read).
fn names_an_account(path: &str, pairs: &[(String, String)]) -> bool {
    matches!(path, "/api/v1/runtime/auto" | "/api/v1/runtime/account")
        && last(pairs, "account").is_some()
}

/// The instrument page's request-time routes (`analysis.rs`, `symbol_plan.rs`, `outlook.rs`,
/// `company_report.rs`, the flow panel): `/api/v1/instrument` and below, and the runner's view of
/// one instrument.
fn instrument_page(path: &str) -> bool {
    path == "/api/v1/instrument"
        || path.starts_with("/api/v1/instrument/")
        || path == "/api/v1/runtime/instrument"
        || RUNTIME_PAGE_READS.contains(&path)
}

/// The 자동매매 page's runner reads that join nothing a tick builds but the names
/// (`runtime_read_with` over the runner's stores, the instrument readers and the names): they
/// answer with the instrument page once `page_read` (2026-10-29). The portfolio risk (the atlas'
/// sectors) and the P&L (a published model) wait for the tick like every other route.
const RUNTIME_PAGE_READS: [&str; 10] = [
    "/api/v1/runtime/portfolio",
    "/api/v1/runtime/gates",
    "/api/v1/runtime/scenario-board",
    "/api/v1/runtime/holding-events",
    "/api/v1/runtime/alert-feed",
    "/api/v1/ai/selection",
    "/api/v1/ai/selection/detail",
    // The AI selection measured (the analysis lake) and its spend (the ledgers): nothing a tick builds.
    "/api/v1/ai/measure",
    "/api/v1/ai/spend",
    // The 전략 tab: the package set and the portfolio reading, read on request.
    "/api/v1/runtime/strategies",
];

/// The first tick running for `running_us`, said.
fn first_tick_text(running_us: i64) -> String {
    format!(
        "임포터 첫 틱 진행 중({} 초째) — 첫 게시 전이라 데스크 모델 없음",
        running_us / 1_000_000
    )
}

pub(super) fn json_error(status: StatusCode, code: &str, message: &str) -> Response {
    let body = json!({"error_code": code, "error": message}).to_string();
    let mut response = Response::new(Body::from(body));
    *response.status_mut() = status;
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json; charset=utf-8"),
    );
    response
}

/// `If-None-Match` names `id` (quoted or not, weak or strong, in a list, or `*`).
/// Weak comparison: `W/"id"` and `"id"` both match.
fn if_none_match(headers: &HeaderMap, id: &str) -> bool {
    headers
        .get_all(header::IF_NONE_MATCH)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .map(str::trim)
        .any(|tag| {
            if tag == "*" {
                return true;
            }
            let tag = tag.strip_prefix("W/").unwrap_or(tag);
            let tag = tag
                .strip_prefix('"')
                .and_then(|inner| inner.strip_suffix('"'))
                .unwrap_or(tag);
            tag == id
        })
}

/// A content coding the client accepts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Coding {
    /// `br`.
    Br,
    /// `gzip`.
    Gzip,
}

/// `Accept-Encoding` → the codings the client accepts, best first (highest
/// `q`, `br` before `gzip` on a tie). `*` covers a coding not listed; `q=0`
/// refuses one.
pub fn accepted_codings(headers: &HeaderMap) -> Vec<Coding> {
    let (mut br, mut gzip, mut star) = (None::<f32>, None::<f32>, None::<f32>);
    for value in headers
        .get_all(header::ACCEPT_ENCODING)
        .iter()
        .filter_map(|value| value.to_str().ok())
    {
        for item in value.split(',') {
            let mut parts = item.split(';');
            let coding = parts.next().unwrap_or("").trim().to_ascii_lowercase();
            let q = parts
                .filter_map(|param| param.trim().strip_prefix("q="))
                .map(|q| q.trim().parse::<f32>().unwrap_or(0.0))
                .next()
                .unwrap_or(1.0);
            match coding.as_str() {
                "br" => br = Some(q),
                "gzip" | "x-gzip" => gzip = Some(q),
                "*" => star = Some(q),
                _ => {}
            }
        }
    }
    let q_br = br.or(star).unwrap_or(0.0);
    let q_gzip = gzip.or(star).unwrap_or(0.0);
    let mut accepted: Vec<(Coding, f32)> = [(Coding::Br, q_br), (Coding::Gzip, q_gzip)]
        .into_iter()
        .filter(|(_, q)| *q > 0.0)
        .collect();
    accepted.sort_by(|a, b| b.1.total_cmp(&a.1));
    accepted.into_iter().map(|(coding, _)| coding).collect()
}

/// The best variant of `body` the client accepts: `(bytes, Content-Encoding)`.
fn pick<'a>(
    identity: &'a Bytes,
    encoded: &'a Encoded,
    headers: &HeaderMap,
) -> (&'a Bytes, Option<&'static str>) {
    for coding in accepted_codings(headers) {
        match coding {
            Coding::Br => {
                if let Some(br) = &encoded.br {
                    return (br, Some("br"));
                }
            }
            Coding::Gzip => {
                if let Some(gzip) = &encoded.gzip {
                    return (gzip, Some("gzip"));
                }
            }
        }
    }
    (identity, None)
}

/// The envelope bytes (compressed when accepted), or `304` when the client
/// already has them.
pub(super) fn respond(published: &Published, headers: &HeaderMap) -> Response {
    let Ok(etag) = HeaderValue::from_str(&format!("W/\"{}\"", published.snapshot_id)) else {
        return json_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "ETAG_INVALID",
            "snapshot_id is not a header value",
        );
    };
    let mut response = if if_none_match(headers, &published.snapshot_id) {
        let mut response = Response::new(Body::empty());
        *response.status_mut() = StatusCode::NOT_MODIFIED;
        response
    } else {
        // A client that accepts no coding never makes a live snapshot compress.
        // A published snapshot the compressor has not reached goes at the fast quality, made for
        // this request alone: no request thread runs the high one ([`Published::encoded_for_request`]).
        let encoded =
            (!accepted_codings(headers).is_empty()).then(|| published.encoded_for_request());
        let (body, coding) = match &encoded {
            Some(encoded) => pick(&published.body, encoded, headers),
            None => (&published.body, None),
        };
        let mut response = Response::new(Body::from(body.clone()));
        let headers = response.headers_mut();
        headers.insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/json; charset=utf-8"),
        );
        headers.insert(
            header::X_CONTENT_TYPE_OPTIONS,
            HeaderValue::from_static("nosniff"),
        );
        if let Some(coding) = coding {
            headers.insert(header::CONTENT_ENCODING, HeaderValue::from_static(coding));
        }
        response
    };
    let headers = response.headers_mut();
    headers.insert(header::ETAG, etag);
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    headers.insert(header::VARY, HeaderValue::from_static("Accept-Encoding"));
    response
}

/// Why `importer.alive` is `false` — the last completed tick named by its
/// absolute KST time: a published sentence never says "N초 전" (§15).
fn importer_blank(alive: bool, last_tick_us: Option<i64>) -> Option<String> {
    match (alive, last_tick_us) {
        (true, _) => None,
        (false, None) => Some("임포터가 아직 한 번도 틱을 마치지 못함".to_string()),
        (false, Some(at)) => Some(format!(
            "임포터 멈춤 — 마지막 완료 틱 {}(게시된 스냅샷은 그 시점에 동결)",
            kst_text_or_raw(at)
        )),
    }
}

/// `ui.health.v1`: the importer's part plus what only the request time
/// knows — whether the importer is still ticking, and the WebSocket counters.
async fn health(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let now = now_us();
    let core = state.store.health();
    // Before the first tick lands there is no importer-built part: the request-time part alone.
    let first_tick = state.store.first_tick_running_us(now);
    let mut data = match (&core.data, first_tick) {
        (Value::Null, Some(_)) => json!({}),
        _ => core.data.clone(),
    };
    let (alive, last_tick_us) = state.store.importer_status(now);
    let stats = state.hub.stats();
    let importer_blank = match first_tick {
        Some(running_us) => Some(first_tick_text(running_us)),
        None => importer_blank(alive, last_tick_us),
    };
    if let Value::Object(map) = &mut data {
        map.insert(
            "ws".to_string(),
            json!({"clients": stats.clients, "sent": stats.sent, "dropped": stats.dropped}),
        );
        map.insert(
            "importer".to_string(),
            json!({
                "alive": alive,
                "last_tick_at": last_tick_us.and_then(rfc3339_micros),
                "blank_reason": importer_blank,
            }),
        );
    }
    let published = Published::build(
        models::HEALTH,
        &data,
        &core.files,
        now,
        String::new(),
        Effort::Dynamic,
    );
    respond(&published, &headers)
}

async fn safety(State(state): State<AppState>, headers: HeaderMap) -> Response {
    respond(&state.store.safety(), &headers)
}

async fn index_strip(State(state): State<AppState>, headers: HeaderMap) -> Response {
    respond(&state.store.index_strip(), &headers)
}

async fn dictionary(State(state): State<AppState>, headers: HeaderMap) -> Response {
    respond(&state.store.dictionary(), &headers)
}

async fn briefing_model(State(state): State<AppState>, headers: HeaderMap) -> Response {
    respond(&state.store.model(Model::Briefing), &headers)
}

async fn sector_flow(State(state): State<AppState>, headers: HeaderMap) -> Response {
    respond(&state.store.model(Model::SectorFlow), &headers)
}

async fn market_context(State(state): State<AppState>, headers: HeaderMap) -> Response {
    respond(&state.store.model(Model::MarketContext), &headers)
}

/// `ui.macro_panel.v1` ([`super::macro_panel`], DESK-1018 C5).
async fn macro_panel(State(state): State<AppState>, headers: HeaderMap) -> Response {
    respond(&state.store.model(Model::MacroPanel), &headers)
}

/// `ui.market_direction.v1` ([`super::market_direction`], 정민님 2026-10-27).
async fn market_direction(State(state): State<AppState>, headers: HeaderMap) -> Response {
    respond(&state.store.model(Model::MarketDirection), &headers)
}

/// `ui.instrument_flow_intraday.v1` ([`super::analysis::flow_intraday`], DESK-1018 C6).
async fn instrument_flow_intraday(
    State(state): State<AppState>,
    query: QueryPairs,
    headers: HeaderMap,
) -> Response {
    super::analysis::read_model(
        state,
        query,
        headers,
        super::envelope::SOURCE_KIND,
        super::analysis::flow_intraday::FLOW_INTRADAY,
        |store, pairs, now| {
            let inst = super::analysis::instrument(last(pairs, "market"), last(pairs, "symbol"))?;
            super::analysis::flow_intraday::read(store, &inst, now)
        },
    )
    .await
}

async fn calendar(
    State(state): State<AppState>,
    query: QueryPairs,
    headers: HeaderMap,
) -> Response {
    let pairs = match query_pairs(query) {
        Ok(pairs) => pairs,
        Err(refusal) => return refusal.response(),
    };
    let published = state.store.model(Model::Calendar);
    let Some(raw) = last(&pairs, "lists") else {
        return respond(&published, &headers);
    };
    match super::calendar_lists::filtered(&published, raw, now_us()) {
        Ok(narrowed) => respond(&narrowed, &headers),
        Err((code @ "INVALID_LISTS", message)) => {
            json_error(StatusCode::UNPROCESSABLE_ENTITY, code, &message)
        }
        Err((code, message)) => json_error(StatusCode::SERVICE_UNAVAILABLE, code, &message),
    }
}

async fn events(State(state): State<AppState>, headers: HeaderMap) -> Response {
    respond(&state.store.model(Model::EventRadar), &headers)
}

async fn automation(State(state): State<AppState>, headers: HeaderMap) -> Response {
    respond(&state.store.model(Model::Automation), &headers)
}

async fn report_index(State(state): State<AppState>, headers: HeaderMap) -> Response {
    respond(&state.store.model(Model::SessionReports), &headers)
}

type QueryPairs = Result<Query<Vec<(String, String)>>, QueryRejection>;

/// A request refused before anything is read: the JSON error it answers with.
struct Refusal {
    status: StatusCode,
    code: &'static str,
    message: String,
}

impl Refusal {
    fn new(status: StatusCode, code: &'static str, message: impl Into<String>) -> Refusal {
        Refusal {
            status,
            code,
            message: message.into(),
        }
    }

    fn unprocessable(code: &'static str, message: impl Into<String>) -> Refusal {
        Refusal::new(StatusCode::UNPROCESSABLE_ENTITY, code, message)
    }

    fn response(self) -> Response {
        json_error(self.status, self.code, &self.message)
    }
}

/// The query as form pairs (a query that is not form-encoded is `400`).
fn query_pairs(query: QueryPairs) -> Result<Vec<(String, String)>, Refusal> {
    match query {
        Ok(Query(pairs)) => Ok(pairs),
        Err(_) => Err(Refusal::new(
            StatusCode::BAD_REQUEST,
            "INVALID_QUERY",
            "query string is not form-encoded",
        )),
    }
}

/// Starlette keeps the last value of a repeated parameter.
fn last<'a>(pairs: &'a [(String, String)], key: &str) -> Option<&'a str> {
    pairs
        .iter()
        .rev()
        .find(|(name, _)| name == key)
        .map(|(_, value)| value.as_str())
}

async fn candidates(
    State(state): State<AppState>,
    query: QueryPairs,
    headers: HeaderMap,
) -> Response {
    let pairs = match query_pairs(query) {
        Ok(pairs) => pairs,
        Err(refusal) => return refusal.response(),
    };
    let model = match last(&pairs, "view") {
        None | Some("top5") => Model::CandidatesTop5,
        Some("full") => Model::CandidatesFull,
        Some(_) => {
            return json_error(
                StatusCode::UNPROCESSABLE_ENTITY,
                "INVALID_VIEW",
                "view must be top5 or full",
            );
        }
    };
    respond(&state.store.model(model), &headers)
}

/// `ui.calendar_reading.v1` — one calendar row's release reading (`?id=` the row id), which the
/// calendar list leaves out ([`super::calendar_lists::compact`], FIX-1021 B8): `{id,
/// release_reading, release_reading_blank_reason?, versus?, history?}` as the last calendar build
/// read it ([`super::calendar_lists::Readings::get`]); a row id the build held no entry for is
/// `404`, a missing `id` `422`.
async fn calendar_reading(
    State(state): State<AppState>,
    query: QueryPairs,
    headers: HeaderMap,
) -> Response {
    let pairs = match query_pairs(query) {
        Ok(pairs) => pairs,
        Err(refusal) => return refusal.response(),
    };
    let Some(id) = last(&pairs, "id").filter(|id| !id.trim().is_empty()) else {
        return json_error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "INVALID_ID",
            "id 는 달력 행 id(ui.calendar.v1 rows[].id)",
        );
    };
    match state.store.calendar_reading(id) {
        Some(data) => respond(
            &Published::build(
                super::calendar_lists::CALENDAR_READING,
                &data,
                &[],
                now_us(),
                String::new(),
                Effort::Dynamic,
            ),
            &headers,
        ),
        None => json_error(
            StatusCode::NOT_FOUND,
            "CALENDAR_READING_NOT_FOUND",
            "마지막 달력 빌드에 이 id 의 발표 해석·지표 이력 항목이 없음",
        ),
    }
}

/// The market model a `?market=KR|US` request names (`422` otherwise).
fn market_model(query: QueryPairs, pick: fn(&str) -> Option<Model>) -> Result<Model, Refusal> {
    let pairs = query_pairs(query)?;
    last(&pairs, "market")
        .and_then(pick)
        .ok_or_else(|| Refusal::unprocessable("INVALID_MARKET", "market must be KR or US"))
}

/// Whether the request names an account (`account=`): the market model of
/// that account is read on request instead of the published default.
fn names_account(query: &QueryPairs) -> bool {
    matches!(query, Ok(Query(pairs)) if pairs.iter().any(|(name, _)| name == "account"))
}

async fn runtime_auto(
    State(state): State<AppState>,
    query: QueryPairs,
    headers: HeaderMap,
) -> Response {
    if names_account(&query) {
        return runtime_read_with(
            state,
            query,
            headers,
            runtime::RUNTIME_AUTO,
            |store, pairs, now| {
                runtime::auto_named(
                    store.runtime_config(),
                    &store.names(),
                    last(pairs, "market"),
                    last(pairs, "account"),
                    now,
                    Some(store.instrument()),
                )
            },
        )
        .await;
    }
    match market_model(query, Model::runtime_auto) {
        Ok(model) => respond(&state.store.model(model), &headers),
        Err(refusal) => refusal.response(),
    }
}

async fn runtime_account(
    State(state): State<AppState>,
    query: QueryPairs,
    headers: HeaderMap,
) -> Response {
    if names_account(&query) {
        return runtime_read_with(
            state,
            query,
            headers,
            runtime::RUNTIME_ACCOUNT,
            |store, pairs, now| {
                runtime::account_named(
                    store.runtime_config(),
                    &store.names(),
                    last(pairs, "market"),
                    last(pairs, "account"),
                    now,
                    Some(store.instrument()),
                )
            },
        )
        .await;
    }
    match market_model(query, Model::runtime_account) {
        Ok(model) => respond(&state.store.model(model), &headers),
        Err(refusal) => refusal.response(),
    }
}

async fn runtime_system(State(state): State<AppState>, headers: HeaderMap) -> Response {
    respond(&state.store.model(Model::RuntimeSystem), &headers)
}

async fn discover_model(
    State(state): State<AppState>,
    query: QueryPairs,
    headers: HeaderMap,
) -> Response {
    match market_model(query, Model::discover) {
        Ok(model) => respond(&state.store.model(model), &headers),
        Err(refusal) => refusal.response(),
    }
}

async fn screener_model(State(state): State<AppState>, headers: HeaderMap) -> Response {
    respond(&state.store.model(Model::Screener), &headers)
}

/// `ui.screener_rows.v1` — one page of a market's 꿀종목 rows of the last screener build
/// (`?market=KR|US`, `offset=` the first row, `snapshot=` the build the client pages).
async fn screener_rows(
    State(state): State<AppState>,
    query: QueryPairs,
    headers: HeaderMap,
) -> Response {
    let pairs = match query_pairs(query) {
        Ok(pairs) => pairs,
        Err(refusal) => return refusal.response(),
    };
    let Some(market) = last(&pairs, "market").filter(|m| matches!(*m, "KR" | "US")) else {
        return json_error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "INVALID_MARKET",
            "market must be KR or US",
        );
    };
    let offset = match last(&pairs, "offset").filter(|v| !v.is_empty()) {
        None => 0,
        Some(text) => match text.parse::<usize>() {
            Ok(offset) => offset,
            Err(_) => {
                return json_error(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "INVALID_OFFSET",
                    "offset 는 0 이상의 정수",
                );
            }
        },
    };
    // The build `snapshot` names while it is kept (a topic published at a tick's end names a
    // build the next tick may already have replaced — L-3), else the last build's: the page says
    // its own, and a client paging a build no longer kept sees it moved and starts over.
    let wanted = last(&pairs, "snapshot").filter(|v| !v.is_empty());
    let kept = state.store.screener_rows(wanted);
    let data = super::discover::rows_page(&kept, market, offset);
    respond(
        &Published::build(
            super::discover::SCREENER_ROWS,
            &data,
            &[],
            now_us(),
            String::new(),
            Effort::Dynamic,
        ),
        &headers,
    )
}

/// `ui.runner_rows.v1` — a market's open runner candidates, all of them, in pages
/// ([`super::discover::runner_rows`]), read on request.
async fn runner_rows_model(
    State(state): State<AppState>,
    query: QueryPairs,
    headers: HeaderMap,
) -> Response {
    super::analysis::read_model(
        state,
        query,
        headers,
        super::analysis::COMPOSITE_KIND,
        super::discover::RUNNER_ROWS,
        super::discover::runner_rows,
    )
    .await
}

/// `ui.setup_screen.v1` — the setups screen ([`super::setup_screen`]), read on request.
async fn setup_screen_model(
    State(state): State<AppState>,
    query: QueryPairs,
    headers: HeaderMap,
) -> Response {
    super::analysis::read_model(
        state,
        query,
        headers,
        super::analysis::COMPOSITE_KIND,
        super::setup_screen::SETUP_SCREEN,
        super::setup_screen::read,
    )
    .await
}

/// `ui.account.v1` (plan/UI.md §20) — the Toss account, read only.
async fn account_model(State(state): State<AppState>, headers: HeaderMap) -> Response {
    respond(&state.store.model(Model::Account), &headers)
}

/// `ui.data_health.v1` (§20).
async fn system_data(State(state): State<AppState>, headers: HeaderMap) -> Response {
    respond(&state.store.model(Model::DataHealth), &headers)
}

/// `ui.log_tail.v1` (§20).
async fn system_logs(State(state): State<AppState>, headers: HeaderMap) -> Response {
    respond(&state.store.model(Model::LogTail), &headers)
}

/// The platform's serving verdict as a status code (§20): `200` only when
/// `stockctl health` would be green for every `--runtime-state`, `503`
/// otherwise. Read at request time, never cached.
async fn stack_health(State(state): State<AppState>) -> Response {
    let store = Arc::clone(&state.store);
    let task = super::blocking::reads()
        .run("stack_health", move || {
            let now_ns = now_us().saturating_mul(1_000);
            super::stack_health::stack_health(store.runtime_config(), now_ns)
        })
        .await;
    let (ok, body) = match task {
        Ok(verdict) => verdict,
        Err(denied) => return denied.response(),
    };
    let mut response = Response::new(Body::from(body.to_string()));
    *response.status_mut() = if ok {
        StatusCode::OK
    } else {
        StatusCode::SERVICE_UNAVAILABLE
    };
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json; charset=utf-8"),
    );
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

async fn atlas_map(
    State(state): State<AppState>,
    query: QueryPairs,
    headers: HeaderMap,
) -> Response {
    match market_model(query, Model::atlas_map) {
        Ok(model) => respond(&state.store.model(model), &headers),
        Err(refusal) => refusal.response(),
    }
}

/// `ui.atlas_intraday.v1`: one market's published intraday map.
async fn atlas_intraday(
    State(state): State<AppState>,
    query: QueryPairs,
    headers: HeaderMap,
) -> Response {
    match market_model(query, Model::atlas_intraday) {
        Ok(model) => respond(&state.store.model(model), &headers),
        Err(refusal) => refusal.response(),
    }
}

async fn atlas_knowledge(State(state): State<AppState>, headers: HeaderMap) -> Response {
    respond(&state.store.model(Model::AtlasKnowledge), &headers)
}

async fn atlas_library(State(state): State<AppState>, headers: HeaderMap) -> Response {
    respond(&state.store.model(Model::AtlasLibrary), &headers)
}

async fn atlas_sectors(State(state): State<AppState>, headers: HeaderMap) -> Response {
    respond(&state.store.model(Model::AtlasSectors), &headers)
}

/// `ui.sector_graph.v1` (plan/UI.md §21.2): one market's published graph.
async fn atlas_graph(
    State(state): State<AppState>,
    query: QueryPairs,
    headers: HeaderMap,
) -> Response {
    match market_model(query, Model::atlas_graph) {
        Ok(model) => respond(&state.store.model(model), &headers),
        Err(refusal) => refusal.response(),
    }
}

/// One stored instrument logo (plan/UI.md §21.2) — the bytes the logo job
/// stored, never fetched here. Served sandboxed: an SVG opened directly
/// cannot run anything under this origin.
async fn atlas_logo(
    State(state): State<AppState>,
    query: QueryPairs,
    headers: HeaderMap,
) -> Response {
    let pairs = match query_pairs(query) {
        Ok(pairs) => pairs,
        Err(refusal) => return refusal.response(),
    };
    let market = match last(&pairs, "market") {
        Some(m @ ("KR" | "US")) => m.to_string(),
        _ => {
            return json_error(
                StatusCode::UNPROCESSABLE_ENTITY,
                "INVALID_MARKET",
                "market must be KR or US",
            );
        }
    };
    let code = match last(&pairs, "code").map(str::trim) {
        Some(c)
            if !c.is_empty()
                && c.len() <= 16
                && c.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-') =>
        {
            c.to_ascii_uppercase()
        }
        _ => {
            return json_error(
                StatusCode::UNPROCESSABLE_ENTITY,
                "INVALID_CODE",
                "code must be 1-16 of [A-Za-z0-9.-]",
            );
        }
    };
    let root = state.store.instrument().root().to_path_buf();
    let task = super::blocking::reads()
        .run("logo", move || atlas::logos::fetch(&root, &market, &code))
        .await;
    let logo = match task {
        Ok(Ok(Some(logo))) => logo,
        Ok(Ok(None)) => {
            return json_error(StatusCode::NOT_FOUND, "LOGO_NOT_FOUND", "no stored logo");
        }
        Ok(Err(reason)) => {
            return json_error(
                StatusCode::SERVICE_UNAVAILABLE,
                "LOGO_STORE_UNREADABLE",
                &reason,
            );
        }
        Err(denied) => return denied.response(),
    };
    let etag = format!("\"{}\"", logo.sha256);
    let mut response = if if_none_match(&headers, &logo.sha256) {
        let mut r = Response::new(Body::empty());
        *r.status_mut() = StatusCode::NOT_MODIFIED;
        r
    } else {
        Response::new(Body::from(logo.bytes))
    };
    let h = response.headers_mut();
    if let Ok(value) = HeaderValue::from_str(&logo.content_type) {
        h.insert(header::CONTENT_TYPE, value);
    }
    if let Ok(value) = HeaderValue::from_str(&etag) {
        h.insert(header::ETAG, value);
    }
    h.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, max-age=86400"),
    );
    h.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    h.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static("default-src 'none'; style-src 'unsafe-inline'; sandbox"),
    );
    response
}

/// `ui.field_members.v1`: one page of a field, from the atlas index in memory.
async fn atlas_field(
    State(state): State<AppState>,
    query: QueryPairs,
    headers: HeaderMap,
) -> Response {
    let pairs = match query_pairs(query) {
        Ok(pairs) => pairs,
        Err(refusal) => return refusal.response(),
    };
    // A read of a second or more says where its time went in the serve log (`SLOW_PARTS`).
    let mut parts = super::blocking::Parts::new(
        atlas::FIELD_MEMBERS,
        format!(
            "{}:{}",
            last(&pairs, "market").unwrap_or_default(),
            last(&pairs, "id").unwrap_or_default()
        ),
    );
    let index = state.store.atlas();
    let answer = atlas::field_members(
        &index,
        last(&pairs, "market"),
        last(&pairs, "id"),
        last(&pairs, "offset"),
        last(&pairs, "limit"),
    );
    parts.mark("read");
    match answer {
        Ok((data, files)) => {
            let published = Published::build(
                atlas::FIELD_MEMBERS,
                &data,
                &files,
                now_us(),
                String::new(),
                Effort::Dynamic,
            );
            parts.mark("publish");
            respond(&published, &headers)
        }
        Err(atlas::Refused::Invalid(code, message)) => {
            json_error(StatusCode::UNPROCESSABLE_ENTITY, code, &message)
        }
        Err(atlas::Refused::NotFound(message)) => {
            json_error(StatusCode::NOT_FOUND, "ATLAS_NOT_FOUND", &message)
        }
    }
}

/// `ui.sector_rotation.v1` ([`atlas::sector_rotation`], DESK-1018 C9′): kept per atlas index.
async fn atlas_sector_rotation(
    State(state): State<AppState>,
    query: QueryPairs,
    headers: HeaderMap,
) -> Response {
    let pairs = match query_pairs(query) {
        Ok(pairs) => pairs,
        Err(refusal) => return refusal.response(),
    };
    let index = state.store.atlas();
    match atlas::sector_rotation::sector_rotation(
        &index,
        last(&pairs, "market"),
        last(&pairs, "days"),
    ) {
        Ok((data, files)) => respond(
            &Published::build(
                atlas::sector_rotation::SECTOR_ROTATION,
                &data,
                &files,
                now_us(),
                String::new(),
                Effort::Dynamic,
            ),
            &headers,
        ),
        Err(atlas::Refused::Invalid(code, message)) => {
            json_error(StatusCode::UNPROCESSABLE_ENTITY, code, &message)
        }
        Err(atlas::Refused::NotFound(message)) => {
            json_error(StatusCode::NOT_FOUND, "ATLAS_NOT_FOUND", &message)
        }
    }
}

/// `ui.rs_rotation.v1`: the rotation against one parent, from the atlas index in memory.
/// A body built over the same index parts is served again without computing.
async fn atlas_rotation(
    State(state): State<AppState>,
    query: QueryPairs,
    headers: HeaderMap,
) -> Response {
    let pairs = match query_pairs(query) {
        Ok(pairs) => pairs,
        Err(refusal) => return refusal.response(),
    };
    let refused = |refusal| match refusal {
        atlas::Refused::Invalid(code, message) => {
            json_error(StatusCode::UNPROCESSABLE_ENTITY, code, &message)
        }
        atlas::Refused::NotFound(message) => {
            json_error(StatusCode::NOT_FOUND, "ATLAS_NOT_FOUND", &message)
        }
    };
    let args = match atlas::rotation::Args::parse(
        last(&pairs, "market"),
        last(&pairs, "parent"),
        last(&pairs, "days"),
        last(&pairs, "limit"),
    ) {
        Ok(args) => args,
        Err(refusal) => return refused(refusal),
    };
    let index = state.store.atlas();
    match rotation_body(&state.store, &index, args) {
        Ok(published) => respond(&published, &headers),
        Err(refusal) => refused(refusal),
    }
}

/// The rotation body of `args` over `index`: the kept one, or built and kept.
fn rotation_body(
    store: &Store,
    index: &atlas::AtlasIndex,
    args: atlas::rotation::Args,
) -> Result<Arc<Published>, atlas::Refused> {
    let kept = store.rotations();
    if let Some(published) = kept.get(index, &args) {
        return Ok(published);
    }
    let (data, files) = atlas::rotation::rotation_of(index, &args)?;
    let published = Arc::new(Published::build(
        atlas::rotation::ROTATION,
        &data,
        &files,
        now_us(),
        String::new(),
        Effort::Dynamic,
    ));
    kept.put(index, args, Arc::clone(&published));
    Ok(published)
}

/// The desk's first map request per market — `parent=MARKET`, the default
/// `days`, `limit=40` (`ui/desk/src/lib/pages/atlas/flow/FlowMap.svelte`
/// `DRAW_LIMIT`) — built into the kept bodies over `index` (the materializer
/// calls it on its own thread once per new tree). A refusal is only logged:
/// the request path answers it as before.
pub(super) fn warm_rotations(store: &Store, index: &atlas::AtlasIndex) {
    for market in ["KR", "US"] {
        let started = std::time::Instant::now();
        let outcome = atlas::rotation::Args::parse(Some(market), Some("MARKET"), None, Some("40"))
            .and_then(|args| rotation_body(store, index, args));
        match outcome {
            Ok(_) => eprintln!(
                "stock-surface: rotation {market} warmed in {} ms",
                started.elapsed().as_millis()
            ),
            Err(_) => {
                eprintln!("stock-surface: rotation {market} not warmed (refused for this index)")
            }
        }
    }
}

/// `ui.relationship_graph.v1`: answered from the atlas index in memory (no
/// file is read on the request; what every instrument shares — `edge_kinds`, the supply lines
/// on each roster and whom they touch — is built once per index parts, the request builds the
/// lines of its instrument alone).
async fn atlas_relations(
    State(state): State<AppState>,
    query: QueryPairs,
    headers: HeaderMap,
) -> Response {
    let pairs = match query_pairs(query) {
        Ok(pairs) => pairs,
        Err(refusal) => return refusal.response(),
    };
    // A read of a second or more says where its time went in the serve log (`SLOW_PARTS`).
    let mut parts = super::blocking::Parts::new(
        atlas::RELATIONSHIP_GRAPH,
        format!(
            "{}:{}",
            last(&pairs, "market").unwrap_or_default(),
            last(&pairs, "code").unwrap_or_default()
        ),
    );
    let index = state.store.atlas();
    let answer = atlas::relations(
        &index,
        last(&pairs, "market"),
        last(&pairs, "code"),
        last(&pairs, "depth"),
    );
    parts.mark("read");
    match answer {
        Ok((data, files)) => {
            let published = Published::build(
                atlas::RELATIONSHIP_GRAPH,
                &data,
                &files,
                now_us(),
                String::new(),
                Effort::Dynamic,
            );
            parts.mark("publish");
            respond(&published, &headers)
        }
        Err(atlas::Refused::Invalid(code, message)) => {
            json_error(StatusCode::UNPROCESSABLE_ENTITY, code, &message)
        }
        Err(atlas::Refused::NotFound(message)) => {
            json_error(StatusCode::NOT_FOUND, "ATLAS_NOT_FOUND", &message)
        }
    }
}

/// One request-time runner read: the configured deployments, the name
/// index, the query pairs and the request's clock (µs).
type RuntimeReader = fn(
    &runtime::RuntimeConfig,
    &super::briefing::NameIndex,
    &[(String, String)],
    i64,
) -> runtime::Answer;

/// A runner read made on request (§16): off the async threads, one read-only
/// connection per database, opened and closed by the read.
async fn runtime_read(
    state: AppState,
    query: QueryPairs,
    headers: HeaderMap,
    schema: &'static str,
    read: RuntimeReader,
) -> Response {
    runtime_read_with(state, query, headers, schema, move |store, pairs, now| {
        read(store.runtime_config(), &store.names(), pairs, now)
    })
    .await
}

/// [`runtime_read`] for a read that needs more of the store than the deployments and the name
/// index (the repository root of the collector's caches).
async fn runtime_read_with<F>(
    state: AppState,
    query: QueryPairs,
    headers: HeaderMap,
    schema: &'static str,
    read: F,
) -> Response
where
    F: FnOnce(&Store, &[(String, String)], i64) -> runtime::Answer + Send + 'static,
{
    let pairs = match query_pairs(query) {
        Ok(pairs) => pairs,
        Err(refusal) => return refusal.response(),
    };
    let key = (schema, runtime_key(&pairs));
    let store = Arc::clone(&state.store);
    let build = move || {
        let now = now_us();
        read(&store, &pairs, now).map(|(data, files)| {
            Published::build_kind(
                runtime::SOURCE_KIND,
                schema,
                &data,
                &files,
                now,
                String::new(),
                Effort::Dynamic,
            )
        })
    };
    let (task, served) = match runtime_kept_for(schema) {
        None => (
            super::blocking::reads()
                .run(schema, build)
                .await
                .map(Arc::new),
            None,
        ),
        Some(freshness) => {
            let owner = Arc::clone(&state.store);
            let runner = Arc::clone(&state.store);
            let (answer, served) = Arc::clone(state.store.runtime_answers())
                .get_lazy(
                    super::blocking::reads(),
                    schema,
                    key,
                    freshness,
                    move || runtime_owner_stamps(&owner),
                    move || runtime_runner_marks(&runner),
                    |answer| match answer {
                        Err(Refused::Unavailable(message)) => Some(message.clone()),
                        _ => None,
                    },
                    build,
                )
                .await;
            (answer, Some(served))
        }
    };
    let mut response = runtime_response(task.as_deref(), &headers);
    mark_served(response.headers_mut(), served.as_ref());
    response
}

/// `X-Stock-Served` (`fresh|stale|computed|uncached`) and, for a stale answer, `X-Stock-Age-Ms`
/// (since its computation started) and `X-Stock-Recompute-Error` (why the last recomputation
/// gave no answer, in Korean, percent-encoded UTF-8) — a kept answer is never served as current
/// without saying so (2026-10-22: a 19-minute-old portfolio). Headers, not a body field: the
/// body is the snapshot its `ETag` hashes, shared by every request.
fn mark_served(headers: &mut HeaderMap, served: Option<&super::read_cache::Served>) {
    use super::read_cache::Served;
    let state = match served {
        None => "uncached",
        Some(Served::Fresh) => "fresh",
        Some(Served::Computed) => "computed",
        Some(Served::Stale(_)) => "stale",
    };
    headers.insert(HEADER_SERVED, HeaderValue::from_static(state));
    if let Some(Served::Stale(staleness)) = served {
        if let Ok(age) = HeaderValue::from_str(&staleness.age.as_millis().to_string()) {
            headers.insert(HEADER_AGE_MS, age);
        }
        if let Some(failure) = &staleness.failure
            && let Ok(value) = HeaderValue::from_str(&percent_encode(failure))
        {
            headers.insert(HEADER_RECOMPUTE_ERROR, value);
        }
    }
}

const HEADER_SERVED: HeaderName = HeaderName::from_static("x-stock-served");
const HEADER_AGE_MS: HeaderName = HeaderName::from_static("x-stock-age-ms");
const HEADER_RECOMPUTE_ERROR: HeaderName = HeaderName::from_static("x-stock-recompute-error");

/// `text` as `encodeURIComponent` writes it (a header value is visible ASCII; the desk decodes
/// it with `decodeURIComponent`).
fn percent_encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        match byte {
            b'A'..=b'Z'
            | b'a'..=b'z'
            | b'0'..=b'9'
            | b'-'
            | b'_'
            | b'.'
            | b'!'
            | b'~'
            | b'*'
            | b'\''
            | b'('
            | b')' => out.push(byte as char),
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

/// The response of a runner read's answer.
fn runtime_response(
    task: Result<&Result<Published, Refused>, &super::blocking::Denied>,
    headers: &HeaderMap,
) -> Response {
    match task {
        Ok(Ok(published)) => respond(published, headers),
        Ok(Err(Refused::Invalid(code, message))) => {
            json_error(StatusCode::UNPROCESSABLE_ENTITY, code, message)
        }
        Ok(Err(Refused::NotFound(message))) => {
            json_error(StatusCode::NOT_FOUND, "RUNTIME_NOT_FOUND", message)
        }
        Ok(Err(Refused::Unavailable(message))) => {
            let mut response = json_error(
                StatusCode::SERVICE_UNAVAILABLE,
                "RUNTIME_READ_RETRY",
                message,
            );
            response
                .headers_mut()
                .insert(header::RETRY_AFTER, HeaderValue::from_static("1"));
            response
        }
        Err(denied) => denied.response(),
    }
}

/// How long a runner read model is kept ([`super::read_cache`], FIX-1021 B1): an answer stands
/// at least 5 s while the runner writes and at most 30 s whatever the markers say; an older one
/// is served at once, marked stale, while it recomputes in the background (FIX-1025 E20 — no
/// request waits on a kept answer). The lists and the alert feed stand 30 s: each computes in
/// 12–38 s (2026-10-26), so at 5 s the runner's every tick restarted one as the last landed. `None` for
/// the live account reads — they read the live execd's own book, a store the change markers do
/// not follow — which compute on every request as before.
fn runtime_kept_for(schema: &str) -> Option<super::read_cache::Freshness> {
    match schema {
        runtime::live::RUNTIME_LIVE_ACCOUNTS | runtime::live_book::RUNTIME_LIVE_BOOK => None,
        runtime::lists::LISTS_MODEL | runtime::alert_feed::ALERT_FEED => {
            Some(super::read_cache::Freshness {
                min_age: std::time::Duration::from_secs(30),
                max_age: std::time::Duration::from_secs(30),
            })
        }
        _ => Some(super::read_cache::Freshness {
            min_age: std::time::Duration::from_secs(5),
            max_age: std::time::Duration::from_secs(30),
        }),
    }
}

/// The request key of a runner read: the query's names in order, the last value of a repeated
/// name ([`last`]'s rule), so two spellings of one request share an answer.
fn runtime_key(pairs: &[(String, String)]) -> Vec<(String, String)> {
    let mut named: std::collections::BTreeMap<&str, &str> = std::collections::BTreeMap::new();
    for (name, value) in pairs {
        named.insert(name, value);
    }
    named
        .into_iter()
        .map(|(name, value)| (name.to_string(), value.to_string()))
        .collect()
}

/// What a kept runner answer was computed over, the owner's part: the owner's own ledgers — the
/// alert mutes and the interest list (with their `-wal`), whose write is waited for, never
/// answered stale. Four file stamps: read on every request.
fn runtime_owner_stamps(store: &Store) -> Vec<i64> {
    let root = store.repo_root();
    let mut owner = Vec::new();
    for db in [super::alert_mute::DB_FILE, super::interest_list::DB_FILE] {
        owner.extend(runtime::read::file_stamp(&root.join(db)));
        owner.extend(runtime::read::file_stamp(&root.join(format!("{db}-wal"))));
    }
    owner
}

/// How long one read of the runner's change markers answers every key that asks
/// ([`runtime_runner_marks`]).
const RUNNER_MARKS_REUSE: std::time::Duration = std::time::Duration::from_secs(1);

/// The runner's part: the deployments' change markers ([`runtime::read::change_marks`], 50–150 ms
/// over the runtime database, 2026-10-31), read only when a kept answer is past its `min_age`
/// ([`super::read_cache::ReadCache::get_lazy`]) and then once for every key that asks within
/// [`RUNNER_MARKS_REUSE`] — the desk polls about twenty keys at once, and each read them alone.
/// A reused read is at most that old: as a computation's version it is from before the
/// computation (a write since moves the markers again, the rule `read_cache` keeps); as a
/// comparison it sees a write at most that late. A read that is running is waited for, not
/// repeated.
fn runtime_runner_marks(store: &Store) -> Vec<i64> {
    static LAST: Mutex<Option<MarksRead>> = Mutex::new(None);
    reuse_marks(
        &LAST,
        &store.runtime_config().state_dirs,
        std::time::Instant::now(),
        RUNNER_MARKS_REUSE,
        runtime::read::change_marks,
    )
}

/// One read of the runner's change markers: when, over which state directories, what.
struct MarksRead {
    at: std::time::Instant,
    dirs: Vec<PathBuf>,
    marks: Vec<i64>,
}

/// The markers `last` holds when they are of `dirs` and younger than `reuse` at `now`, else
/// `read`'s (kept in `last`); the lock is held through the read, so concurrent askers share it.
fn reuse_marks(
    last: &Mutex<Option<MarksRead>>,
    dirs: &[PathBuf],
    now: std::time::Instant,
    reuse: std::time::Duration,
    read: impl FnOnce(&[PathBuf]) -> Vec<i64>,
) -> Vec<i64> {
    let mut last = last.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(held) = last.as_ref()
        && held.dirs == dirs
        && now.saturating_duration_since(held.at) < reuse
    {
        return held.marks.clone();
    }
    let marks = read(dirs);
    *last = Some(MarksRead {
        at: now,
        dirs: dirs.to_vec(),
        marks: marks.clone(),
    });
    marks
}

async fn runtime_lane(
    State(state): State<AppState>,
    query: QueryPairs,
    headers: HeaderMap,
) -> Response {
    runtime_read(
        state,
        query,
        headers,
        runtime::RUNTIME_LANE,
        |config, names, pairs, _| {
            runtime::lane(
                config,
                names,
                last(pairs, "market"),
                last(pairs, "lane"),
                last(pairs, "offset"),
                last(pairs, "limit"),
            )
        },
    )
    .await
}

async fn runtime_candidate(
    State(state): State<AppState>,
    query: QueryPairs,
    headers: HeaderMap,
) -> Response {
    runtime_read_with(
        state,
        query,
        headers,
        runtime::RUNTIME_CANDIDATE,
        |store, pairs, now| {
            runtime::candidate(
                store.runtime_config(),
                &store.names(),
                last(pairs, "id"),
                now,
                Some(store.instrument()),
            )
        },
    )
    .await
}

async fn runtime_position(
    State(state): State<AppState>,
    query: QueryPairs,
    headers: HeaderMap,
) -> Response {
    runtime_read_with(
        state,
        query,
        headers,
        runtime::RUNTIME_POSITION,
        |store, pairs, now| {
            runtime::position(
                store.runtime_config(),
                &store.names(),
                last(pairs, "id"),
                now,
                Some(store.instrument()),
            )
        },
    )
    .await
}

/// The runner reads the 자동매매 page and the top bar open with (`market` each, `account=paper`
/// for the P&L), each market's: computed once at `serve` start into the kept answers
/// (`Store::runtime_answers`) through the routes themselves, so the first visit after a restart
/// is served at once (2026-10-29: the first portfolio after the 19:46 restart took 15.1 s - a
/// kept answer is served at once, but none was kept yet). Waits until the first tick has stated
/// the names the rows join (`Store::pages_ready`); the answers then follow the cache's rules like
/// any other (`read_cache`). Each pass is logged with its time.
pub(super) fn spawn_runtime_warm(state: AppState) {
    tokio::spawn(async move {
        while !state.store.pages_ready() {
            tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        }
        let started = std::time::Instant::now();
        let query = |pairs: &[(&str, &str)]| -> QueryPairs {
            Ok(Query(
                pairs
                    .iter()
                    .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
                    .collect(),
            ))
        };
        for market in ["KR", "US"] {
            let by_market = [("market", market)];
            let paper = [("market", market), ("account", "paper")];
            let s = || State(state.clone());
            let h = HeaderMap::new;
            runtime_portfolio(s(), query(&by_market), h()).await;
            runtime_portfolio_risk(s(), query(&by_market), h()).await;
            runtime_pnl(s(), query(&paper), h()).await;
            runtime_gates(s(), query(&by_market), h()).await;
            runtime_scenario_board(s(), query(&by_market), h()).await;
            runtime_holding_events(s(), query(&by_market), h()).await;
            runtime_alert_feed(s(), query(&by_market), h()).await;
        }
        eprintln!(
            "stock-surface: runtime page reads warmed in {} ms",
            started.elapsed().as_millis()
        );
    });
}

async fn runtime_portfolio(
    State(state): State<AppState>,
    query: QueryPairs,
    headers: HeaderMap,
) -> Response {
    runtime_read_with(
        state,
        query,
        headers,
        runtime::portfolio::RUNTIME_PORTFOLIO,
        |store, pairs, now| {
            runtime::portfolio::portfolio_reading(
                store.runtime_config(),
                &store.names(),
                last(pairs, "market"),
                last(pairs, "account"),
                now,
                Some(store.instrument()),
            )
        },
    )
    .await
}

/// `ui.runtime_gates.v1` — the runner's gate preview now ([`runtime::gates`]).
async fn runtime_gates(
    State(state): State<AppState>,
    query: QueryPairs,
    headers: HeaderMap,
) -> Response {
    runtime_read_with(
        state,
        query,
        headers,
        runtime::gates::RUNTIME_GATES,
        |store, pairs, _now| {
            runtime::gates::gates(
                store.runtime_config(),
                &store.names(),
                last(pairs, "market"),
            )
        },
    )
    .await
}

/// `ui.runtime_holding_events.v1` — the runner's holdings joined with the collected event
/// caches under the repository's `data/state` ([`runtime::holding_events`]).
async fn runtime_holding_events(
    State(state): State<AppState>,
    query: QueryPairs,
    headers: HeaderMap,
) -> Response {
    runtime_read_with(
        state,
        query,
        headers,
        runtime::holding_events::RUNTIME_HOLDING_EVENTS,
        |store, pairs, now| {
            runtime::holding_events::holding_events(
                store.runtime_config(),
                &store.names(),
                store.instrument().root(),
                last(pairs, "market"),
                now,
            )
        },
    )
    .await
}

/// `ui.scenario_board.v1` ([`runtime::scenario_board`], DESK-1018 C7).
async fn runtime_scenario_board(
    State(state): State<AppState>,
    query: QueryPairs,
    headers: HeaderMap,
) -> Response {
    runtime_read_with(
        state,
        query,
        headers,
        runtime::scenario_board::SCENARIO_BOARD,
        |store, pairs, now| {
            runtime::scenario_board::read_with(
                store.runtime_config(),
                &store.names(),
                last(pairs, "market"),
                last(pairs, "rows"),
                now,
                Some(store.instrument()),
            )
        },
    )
    .await
}

/// `ui.portfolio_risk.v1` ([`runtime::portfolio_risk`], DESK-1018 C3).
async fn runtime_portfolio_risk(
    State(state): State<AppState>,
    query: QueryPairs,
    headers: HeaderMap,
) -> Response {
    runtime_read_with(
        state,
        query,
        headers,
        runtime::portfolio_risk::PORTFOLIO_RISK,
        |store, pairs, now| {
            runtime::portfolio_risk::read(store, last(pairs, "market"), last(pairs, "account"), now)
        },
    )
    .await
}

/// `ui.runtime_pnl.v1` ([`runtime::pnl`]): the account's P&L by session, week, month and year.
async fn runtime_pnl(
    State(state): State<AppState>,
    query: QueryPairs,
    headers: HeaderMap,
) -> Response {
    runtime_read_with(
        state,
        query,
        headers,
        runtime::pnl::RUNTIME_PNL,
        |store, pairs, now| {
            runtime::pnl::read(store, last(pairs, "market"), last(pairs, "account"), now)
        },
    )
    .await
}

/// `ui.strategies.v1` ([`runtime::strategies`], DESK-1101 §5-7): the deployed packages, their
/// rules in words and each strategy's lots.
async fn runtime_strategies(
    State(state): State<AppState>,
    query: QueryPairs,
    headers: HeaderMap,
) -> Response {
    runtime_read_with(
        state,
        query,
        headers,
        runtime::strategies::STRATEGIES,
        |store, pairs, now| {
            runtime::strategies::read(
                store.runtime_config(),
                &store.names(),
                last(pairs, "market"),
                now,
                Some(store.instrument()),
            )
        },
    )
    .await
}

/// `ui.alert_feed.v1` ([`runtime::alert_feed`], DESK-1018 C4).
async fn runtime_alert_feed(
    State(state): State<AppState>,
    query: QueryPairs,
    headers: HeaderMap,
) -> Response {
    runtime_read_with(
        state,
        query,
        headers,
        runtime::alert_feed::ALERT_FEED,
        |store, pairs, now| runtime::alert_feed::read(store, last(pairs, "market"), now),
    )
    .await
}

/// `ui.lists.v1` ([`runtime::lists`], DESK-1018 C9).
async fn lists_model(
    State(state): State<AppState>,
    query: QueryPairs,
    headers: HeaderMap,
) -> Response {
    runtime_read_with(
        state,
        query,
        headers,
        runtime::lists::LISTS_MODEL,
        |store, pairs, now| runtime::lists::read(store, last(pairs, "market"), now),
    )
    .await
}

/// `ui.lists_moves.v1` — one page of a market's list moves of the last `ui.lists.v1` computation
/// (`?market=KR|US`, `offset=` the first move, `snapshot=` the computation the client pages).
async fn lists_moves(
    State(state): State<AppState>,
    query: QueryPairs,
    headers: HeaderMap,
) -> Response {
    let pairs = match query_pairs(query) {
        Ok(pairs) => pairs,
        Err(refusal) => return refusal.response(),
    };
    let Some(market) = last(&pairs, "market").filter(|m| matches!(*m, "KR" | "US")) else {
        return json_error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "INVALID_MARKET",
            "market must be KR or US",
        );
    };
    let offset = match last(&pairs, "offset").filter(|v| !v.is_empty()) {
        None => 0,
        Some(text) => match text.parse::<usize>() {
            Ok(offset) => offset,
            Err(_) => {
                return json_error(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "INVALID_OFFSET",
                    "offset 는 0 이상의 정수",
                );
            }
        },
    };
    // The last computation's moves whatever `snapshot` the request names: the page says its own,
    // and a client paging an older one sees it moved and starts over.
    let kept = state.store.lists_moves(market);
    let data = runtime::lists::moves_page(kept.as_deref(), market, offset);
    respond(
        &Published::build(
            runtime::lists::LISTS_MOVES,
            &data,
            &[],
            now_us(),
            String::new(),
            Effort::Dynamic,
        ),
        &headers,
    )
}

async fn runtime_paper(
    State(state): State<AppState>,
    query: QueryPairs,
    headers: HeaderMap,
) -> Response {
    runtime_read(
        state,
        query,
        headers,
        runtime::paper::RUNTIME_PAPER,
        |config, names, pairs, now| {
            runtime::paper::paper_for(
                config,
                names,
                last(pairs, "market"),
                last(pairs, "account"),
                now,
            )
        },
    )
    .await
}

async fn runtime_paper_accounts(
    State(state): State<AppState>,
    query: QueryPairs,
    headers: HeaderMap,
) -> Response {
    runtime_read(
        state,
        query,
        headers,
        runtime::paper::RUNTIME_PAPER_ACCOUNTS,
        |config, _, _, now| runtime::paper::paper_accounts_for(config, now),
    )
    .await
}

async fn runtime_live_accounts(
    State(state): State<AppState>,
    query: QueryPairs,
    headers: HeaderMap,
) -> Response {
    runtime_read(
        state,
        query,
        headers,
        runtime::live::RUNTIME_LIVE_ACCOUNTS,
        |config, _, _, now| runtime::live::live_accounts_for(config, now),
    )
    .await
}

async fn runtime_live_book(
    State(state): State<AppState>,
    query: QueryPairs,
    headers: HeaderMap,
) -> Response {
    runtime_read_with(
        state,
        query,
        headers,
        runtime::live_book::RUNTIME_LIVE_BOOK,
        |store, pairs, now| {
            runtime::live_book::live_book_for(
                store.runtime_config(),
                &store.names(),
                store.repo_root(),
                last(pairs, "account"),
                now,
            )
        },
    )
    .await
}

/// A decimal integer ≥ `minimum` (digits only).
fn parse_count(raw: &str, minimum: u64) -> Option<u64> {
    let raw = raw.trim();
    if raw.is_empty() || !raw.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    raw.parse::<u64>().ok().filter(|value| *value >= minimum)
}

/// `date`, `kind` and the optional `sequence` of a report request.
struct ReportQuery {
    date: String,
    kind: String,
    sequence: Option<i64>,
}

fn report_query(pairs: &[(String, String)]) -> Result<ReportQuery, Refusal> {
    let date = last(pairs, "date")
        .and_then(|raw| normalized_date(Some(&Value::String(raw.to_string()))))
        // The shape is not enough: `2026-02-30` is no date.
        .filter(|date| chrono::NaiveDate::parse_from_str(date, "%Y-%m-%d").is_ok())
        .ok_or_else(|| {
            Refusal::unprocessable("INVALID_DATE", "date must be a calendar date YYYY-MM-DD")
        })?;
    let kind = last(pairs, "kind")
        .filter(|kind| KINDS.contains(kind))
        .ok_or_else(|| {
            Refusal::unprocessable(
                "INVALID_KIND",
                "kind must be PREMARKET, INTRADAY or POSTMARKET",
            )
        })?
        .to_string();
    let sequence = match last(pairs, "sequence") {
        None => None,
        Some(raw) => Some(
            parse_count(raw, 1)
                .and_then(|value| i64::try_from(value).ok())
                .ok_or_else(|| {
                    Refusal::unprocessable("INVALID_SEQUENCE", "sequence must be an integer >= 1")
                })?,
        ),
    };
    Ok(ReportQuery {
        date,
        kind,
        sequence,
    })
}

/// The brief a request names, or `404`.
fn resolve_report(state: &AppState, query: &ReportQuery) -> Result<reports::ReportEntry, Refusal> {
    let catalog = state.store.reports();
    let Some(catalog) = catalog.as_ref() else {
        return Err(Refusal::new(
            StatusCode::NOT_FOUND,
            "REPORTS_UNAVAILABLE",
            "세션 리포트 원장이 없거나 읽을 수 없음",
        ));
    };
    catalog
        .find(&query.date, &query.kind, query.sequence)
        .cloned()
        .ok_or_else(|| {
            Refusal::new(
                StatusCode::NOT_FOUND,
                "REPORT_NOT_FOUND",
                "no session report for that date, kind and sequence",
            )
        })
}

/// A facts-page request: the brief, the section, the label, the offset and
/// the limit. Every parameter is checked (`422`) before the brief is looked up.
type FactsRequest = (reports::ReportEntry, String, String, usize, usize);

fn facts_request(state: &AppState, query: QueryPairs) -> Result<FactsRequest, Refusal> {
    let pairs = query_pairs(query)?;
    let report = report_query(&pairs)?;
    let section = last(&pairs, "section")
        .filter(|value| !value.is_empty())
        .ok_or_else(|| Refusal::unprocessable("INVALID_SECTION", "section is required"))?;
    let label = last(&pairs, "label")
        .filter(|value| !value.is_empty())
        .ok_or_else(|| Refusal::unprocessable("INVALID_LABEL", "label is required"))?;
    let offset = match last(&pairs, "offset") {
        None => 0,
        Some(raw) => parse_count(raw, 0)
            .and_then(|value| usize::try_from(value).ok())
            .ok_or_else(|| {
                Refusal::unprocessable("INVALID_OFFSET", "offset must be an integer >= 0")
            })?,
    };
    let limit = match last(&pairs, "limit") {
        None => LIST_CAP,
        Some(raw) => parse_count(raw, 1)
            .and_then(|value| usize::try_from(value).ok())
            .filter(|value| *value <= FACT_PAGE_MAX)
            .ok_or_else(|| {
                Refusal::unprocessable(
                    "INVALID_LIMIT",
                    format!("limit must be an integer 1..={FACT_PAGE_MAX}"),
                )
            })?,
    };
    let entry = resolve_report(state, &report)?;
    Ok((entry, section.to_string(), label.to_string(), offset, limit))
}

/// A brief that could not be read this time — contention with its writer, a
/// file that vanished between the index and the request. Not a verdict on
/// the brief: `503` with `Retry-After`, and nothing is kept.
fn read_again(reason: &str) -> Response {
    let mut response = json_error(StatusCode::SERVICE_UNAVAILABLE, "REPORT_READ_RETRY", reason);
    response
        .headers_mut()
        .insert(header::RETRY_AFTER, HeaderValue::from_static("1"));
    response
}

async fn report(State(state): State<AppState>, query: QueryPairs, headers: HeaderMap) -> Response {
    let resolved = query_pairs(query)
        .and_then(|pairs| report_query(&pairs))
        .and_then(|report| resolve_report(&state, &report));
    let entry = match resolved {
        Ok(entry) => entry,
        Err(refusal) => return refusal.response(),
    };
    if let Some(kept) = state.store.cached_report(&entry) {
        return respond(&kept, &headers);
    }
    let store = Arc::clone(&state.store);
    match super::blocking::reads()
        .run("session_report", move || store.report(&entry))
        .await
    {
        Ok(Ok(published)) => respond(&published, &headers),
        Ok(Err(reason)) => read_again(&reason),
        Err(denied) => denied.response(),
    }
}

async fn report_facts(
    State(state): State<AppState>,
    query: QueryPairs,
    headers: HeaderMap,
) -> Response {
    let (entry, section, label, offset, limit) = match facts_request(&state, query) {
        Ok(request) => request,
        Err(refusal) => return refusal.response(),
    };
    let task = super::blocking::reads()
        .run("session_report_facts", move || {
            let page = briefing::report_facts(&entry, &section, &label, offset, limit);
            (entry, page)
        })
        .await;
    let (entry, page) = match task {
        Ok(result) => result,
        Err(denied) => return denied.response(),
    };
    let (data, files): (Value, Vec<SourceFile>) = match page {
        Ok(page) => page,
        Err(PageError::NotFound(message)) => {
            return json_error(StatusCode::NOT_FOUND, "FACT_NOT_FOUND", &message);
        }
        Err(PageError::Refused(ReadError::Transient(reason))) => return read_again(&reason),
        // The body check refuses the brief: no values from it.
        Err(PageError::Refused(ReadError::Invalid(reason))) => (
            Value::Null,
            vec![briefing::report_file(
                &entry,
                SourceStatus::Unreadable,
                Some(reason),
            )],
        ),
    };
    let published = Published::build(
        briefing::SESSION_REPORT_FACTS,
        &data,
        &files,
        now_us(),
        String::new(),
        Effort::Dynamic,
    );
    respond(&published, &headers)
}

/// FastAPI `limit: int`: an integer literal (surrounding whitespace allowed);
/// out-of-range values saturate before the `[1, 50]` clamp.
fn parse_limit(raw: &str) -> Option<i64> {
    let text = raw.trim();
    let (negative, digits) = match text.as_bytes().first() {
        Some(b'-') => (true, &text[1..]),
        Some(b'+') => (false, &text[1..]),
        _ => (false, text),
    };
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some(match digits.parse::<i64>() {
        Ok(value) if negative => -value,
        Ok(value) => value,
        Err(_) if negative => i64::MIN,
        Err(_) => i64::MAX,
    })
}

async fn search(State(state): State<AppState>, query: QueryPairs, headers: HeaderMap) -> Response {
    let pairs = match query_pairs(query) {
        Ok(pairs) => pairs,
        Err(refusal) => return refusal.response(),
    };
    let limit = match last(&pairs, "limit") {
        None => DEFAULT_LIMIT,
        Some(raw) => match parse_limit(raw) {
            Some(limit) => limit,
            None => {
                return json_error(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "INVALID_LIMIT",
                    "limit must be an integer",
                );
            }
        },
    };
    let universe = state.store.universe();
    let result = universe::search(
        &universe.kr,
        &universe.us,
        last(&pairs, "q").unwrap_or(""),
        limit,
    );
    let published = Published::build(
        models::SYMBOL_SEARCH,
        &models::search_data(&result),
        &universe.files,
        now_us(),
        String::new(),
        Effort::Dynamic,
    );
    respond(&published, &headers)
}

/// Host names an operator allowed besides loopback (`stock-surface serve
/// --allow-host <name>`, e.g. the tailnet name `tailscale serve` forwards) —
/// exact DNS names, set once at serve start, never a wildcard. Empty = loopback
/// only.
static ALLOWED_HOSTS: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();

/// Sets the extra host names once (lower-cased); a second call is refused.
pub fn allow_hosts(names: Vec<String>) -> Result<(), String> {
    for name in &names {
        let valid = !name.is_empty()
            && name.len() <= 253
            && name.contains('.')
            && name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-');
        if !valid {
            return Err(format!(
                "--allow-host {name}: expected a DNS name without port"
            ));
        }
    }
    ALLOWED_HOSTS
        .set(names.into_iter().map(|n| n.to_ascii_lowercase()).collect())
        .map_err(|_| "allowed hosts are already set".to_string())
}

/// The host name of a `Host`/authority value, lower-cased, without its port.
fn authority_host(authority: &str) -> Option<String> {
    let host = if let Some(rest) = authority.strip_prefix('[') {
        rest.split_once(']')?.0
    } else {
        authority
            .rsplit_once(':')
            .map_or(authority, |(host, _)| host)
    };
    Some(host.to_ascii_lowercase())
}

/// The host part of a `Host`/authority value is `127.0.0.1`, `localhost`,
/// `[::1]` or a name the operator allowed ([`allow_hosts`]).
fn loopback_authority(authority: &str) -> bool {
    let Some(host) = authority_host(authority) else {
        return false;
    };
    matches!(host.as_str(), "127.0.0.1" | "localhost" | "::1") || operator_allowed(&host)
}

fn operator_allowed(host: &str) -> bool {
    ALLOWED_HOSTS
        .get()
        .is_some_and(|allowed| allowed.iter().any(|name| name == host))
}

/// A page served through the operator's TLS proxy for an allowed name
/// (`tailscale serve` → `https://<name>:<port>` in front of this server): its
/// `Origin` is `https://<name>[:port]` while the proxied `Host` names the same
/// host. Same host name, an operator-allowed name, and https — the proxy's
/// port is not this server's, so ports are not compared.
pub(super) fn proxied_same_origin(origin: &str, host: &str) -> bool {
    let Some(authority) = origin.strip_prefix("https://") else {
        return false;
    };
    match (authority_host(authority), authority_host(host)) {
        (Some(origin_host), Some(host)) => origin_host == host && operator_allowed(&host),
        _ => false,
    }
}

/// Every request must address this machine by a loopback name: a page on
/// another origin that rebinds its DNS to 127.0.0.1 still sends its own Host.
async fn loopback_host(request: Request, next: Next) -> Response {
    let host = request
        .headers()
        .get(header::HOST)
        .and_then(|value| value.to_str().ok());
    if !host.is_some_and(loopback_authority) {
        return json_error(
            StatusCode::FORBIDDEN,
            "HOST_NOT_LOOPBACK",
            "Host must be 127.0.0.1, localhost or [::1]",
        );
    }
    next.run(request).await
}

/// `Origin: http(s)://<loopback>[:port]`.
fn loopback_origin(origin: &str) -> bool {
    let Some((scheme, rest)) = origin.split_once("://") else {
        return false;
    };
    matches!(scheme, "http" | "https") && !rest.contains('/') && loopback_authority(rest)
}

async fn websocket(
    State(state): State<AppState>,
    headers: HeaderMap,
    upgrade: WebSocketUpgrade,
) -> Response {
    if let Some(origin) = headers.get(header::ORIGIN)
        && !origin.to_str().is_ok_and(loopback_origin)
    {
        return json_error(
            StatusCode::FORBIDDEN,
            "ORIGIN_NOT_LOOPBACK",
            "WebSocket Origin must be a loopback page",
        );
    }
    let hub = Arc::clone(&state.hub);
    let live = Arc::clone(&state.live);
    upgrade
        .max_message_size(4096)
        .max_frame_size(4096)
        .on_upgrade(move |socket| client(socket, hub, live))
}

/// One WebSocket client: `hello`, then its queue, until it closes, errs or
/// the hub drops it as a slow consumer (the kill signal also interrupts a
/// send that the client stopped reading). A text message from the client is
/// a live-view `watch`/`unwatch` ([`super::live`]); anything else carries
/// nothing.
async fn client(mut socket: WebSocket, hub: Arc<Hub>, live: Arc<super::live::LiveHub>) {
    let Some(mut subscription) = hub.subscribe() else {
        let _ = socket.send(Message::Close(None)).await;
        return;
    };
    let hello = Hub::hello(subscription.seq);
    if socket.send(Message::Text(hello.into())).await.is_ok() {
        loop {
            tokio::select! {
                () = subscription.kill.notified() => break,
                message = subscription.receiver.recv() => {
                    let Some(text) = message else { break };
                    tokio::select! {
                        sent = socket.send(Message::Text(text.as_ref().into())) => {
                            if sent.is_err() {
                                break;
                            }
                        }
                        () = subscription.kill.notified() => break,
                    }
                }
                incoming = socket.recv() => match incoming {
                    None | Some(Err(_)) | Some(Ok(Message::Close(_))) => break,
                    Some(Ok(Message::Text(text))) => {
                        if let Some(reply) = live.on_message(subscription.id, text.as_str())
                            && socket.send(Message::Text(reply.into())).await.is_err()
                        {
                            break;
                        }
                    }
                    // Binary from the client carries nothing; pings are answered by the codec.
                    Some(Ok(_)) => {}
                },
            }
        }
    }
    live.on_close(subscription.id);
    hub.unsubscribe(subscription.id);
}

fn under(path: &str, prefix: &str) -> bool {
    path == prefix
        || path
            .strip_prefix(prefix)
            .is_some_and(|rest| rest.starts_with('/'))
}

async fn fallback(
    State(state): State<AppState>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
) -> Response {
    let path = uri.path().to_string();
    if under(&path, "/api") || under(&path, "/ws") {
        return json_error(
            StatusCode::NOT_FOUND,
            "NOT_FOUND",
            "no such read-model route",
        );
    }
    if method != Method::GET && method != Method::HEAD {
        return json_error(
            StatusCode::METHOD_NOT_ALLOWED,
            "METHOD_NOT_ALLOWED",
            "the read model has no write route",
        );
    }
    let assets = Arc::clone(&state.assets);
    match super::blocking::assets()
        .run("static", move || assets.serve(&path, &headers))
        .await
    {
        Ok(response) => response,
        Err(denied) => denied.response(),
    }
}

/// Percent-decodes one path segment; `None` for a malformed escape or non-UTF-8.
fn decode_segment(segment: &str) -> Option<String> {
    let bytes = segment.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            let hex = segment.get(index + 1..index + 3)?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            index += 3;
        } else {
            out.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// The request path as file-name segments, refusing traversal, hidden
/// files, drive/stream syntax and separators smuggled inside a segment.
fn segments(path: &str) -> Option<Vec<String>> {
    let mut out = Vec::new();
    for raw in path.split('/').filter(|segment| !segment.is_empty()) {
        let segment = decode_segment(raw)?;
        if segment.starts_with('.')
            || segment
                .chars()
                .any(|c| matches!(c, '/' | '\\' | ':' | '\0') || c.is_control())
        {
            return None;
        }
        out.push(segment);
    }
    Some(out)
}

fn extension(path: &Path) -> String {
    path.extension()
        .and_then(|extension| extension.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default()
}

fn content_type(path: &Path) -> &'static str {
    match extension(path).as_str() {
        "html" => "text/html; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" | "map" => "application/json; charset=utf-8",
        "webmanifest" => "application/manifest+json",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "ico" => "image/x-icon",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        "wasm" => "application/wasm",
        "txt" => "text/plain; charset=utf-8",
        "xml" => "application/xml",
        "arrow" => "application/vnd.apache.arrow.file",
        _ => "application/octet-stream",
    }
}

/// Formats that are not already compressed.
fn compressible(path: &Path) -> bool {
    matches!(
        extension(path).as_str(),
        "html"
            | "js"
            | "mjs"
            | "css"
            | "json"
            | "map"
            | "webmanifest"
            | "svg"
            | "ttf"
            | "otf"
            | "wasm"
            | "txt"
            | "xml"
            | "arrow"
    )
}

/// One file of `ui/desk/dist`, as last read.
struct Asset {
    len: u64,
    modified: Option<SystemTime>,
    body: Bytes,
    encoded: Encoded,
    content_type: &'static str,
}

/// `ui/desk/dist` with a cache of every file served, `/assets/*` compressed.
pub struct Assets {
    root: PathBuf,
    cache: Mutex<HashMap<PathBuf, Arc<Asset>>>,
}

impl Assets {
    /// The build directory (it may not exist yet).
    pub fn new(root: PathBuf) -> Assets {
        Assets {
            root,
            cache: Mutex::new(HashMap::new()),
        }
    }

    /// Reads and compresses every file under `<root>/assets` (start-up).
    /// Returns how many files were prepared.
    pub fn warm(&self) -> usize {
        let Ok(root) = self.root.canonicalize() else {
            return 0;
        };
        let mut pending = vec![root.join("assets")];
        let mut prepared = 0;
        while let Some(dir) = pending.pop() {
            let Ok(entries) = std::fs::read_dir(&dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                match entry.file_type() {
                    Ok(kind) if kind.is_dir() => pending.push(path),
                    Ok(kind) if kind.is_file() && self.load(&path).is_some() => prepared += 1,
                    _ => {}
                }
            }
        }
        prepared
    }

    /// The cached file, re-read (and, when compressible and over
    /// [`super::envelope::COMPRESS_MIN_BYTES`], compressed) when its length or
    /// mtime changed.
    fn load(&self, path: &Path) -> Option<Arc<Asset>> {
        let metadata = std::fs::metadata(path).ok()?;
        let (len, modified) = (metadata.len(), metadata.modified().ok());
        let cache = self.cache.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(asset) = cache.get(path)
            && asset.len == len
            && asset.modified == modified
        {
            return Some(Arc::clone(asset));
        }
        drop(cache);
        let body = std::fs::read(path).ok()?;
        let encoded = if compressible(path) {
            Encoded::of(&body, Effort::Published)
        } else {
            Encoded::default()
        };
        let asset = Arc::new(Asset {
            len,
            modified,
            body: Bytes::from(body),
            encoded,
            content_type: content_type(path),
        });
        self.cache
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(path.to_path_buf(), Arc::clone(&asset));
        Some(asset)
    }

    fn file_response(&self, path: &Path, immutable: bool, headers: &HeaderMap) -> Response {
        let Some(asset) = self.load(path) else {
            return json_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "STATIC_UNREADABLE",
                "static file could not be read",
            );
        };
        let (body, coding) = pick(&asset.body, &asset.encoded, headers);
        let mut response = Response::new(Body::from(body.clone()));
        let out = response.headers_mut();
        out.insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static(asset.content_type),
        );
        out.insert(
            header::CACHE_CONTROL,
            HeaderValue::from_static(if immutable {
                "public, max-age=31536000, immutable"
            } else {
                "no-cache"
            }),
        );
        out.insert(
            header::X_CONTENT_TYPE_OPTIONS,
            HeaderValue::from_static("nosniff"),
        );
        if asset.encoded.br.is_some() || asset.encoded.gzip.is_some() {
            out.insert(header::VARY, HeaderValue::from_static("Accept-Encoding"));
        }
        if let Some(coding) = coding {
            out.insert(header::CONTENT_ENCODING, HeaderValue::from_static(coding));
        }
        response
    }

    /// An existing file; `/assets/*` strictly (a missing hashed asset is
    /// `404`, never `index.html`); every other path falls back to `index.html`
    /// (SPA routes such as `/analysis/US/BRK.B`).
    fn serve(&self, path: &str, headers: &HeaderMap) -> Response {
        let Ok(canonical_root) = self.root.canonicalize() else {
            return json_error(
                StatusCode::SERVICE_UNAVAILABLE,
                "ASSETS_MISSING",
                &format!(
                    "정적 자산 디렉터리 없음: {} — ui/desk 빌드 전",
                    self.root.display()
                ),
            );
        };
        let Some(parts) = segments(path) else {
            return json_error(StatusCode::NOT_FOUND, "NOT_FOUND", "no such file");
        };
        let is_asset = parts.first().is_some_and(|first| first == "assets");
        if !parts.is_empty() {
            let candidate = parts
                .iter()
                .fold(canonical_root.clone(), |acc, part| acc.join(part));
            if let Ok(resolved) = candidate.canonicalize()
                && resolved.starts_with(&canonical_root)
                && resolved.is_file()
            {
                return self.file_response(&resolved, is_asset, headers);
            }
            if is_asset {
                return json_error(StatusCode::NOT_FOUND, "NOT_FOUND", "no such asset");
            }
        }
        let index = canonical_root.join("index.html");
        if index.is_file() {
            return self.file_response(&index, false, headers);
        }
        json_error(
            StatusCode::SERVICE_UNAVAILABLE,
            "ASSETS_MISSING",
            &format!(
                "index.html 없음: {} — ui/desk 빌드 전",
                canonical_root.display()
            ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One read of the runner's markers answers every asker within the reuse window, over the
    /// same state directories; past it, or for other directories, they are read again and a move
    /// is seen — a reused read is never older than the window.
    #[test]
    fn the_runner_markers_are_reused_within_the_window_only() {
        use std::time::{Duration, Instant};
        let last: Mutex<Option<MarksRead>> = Mutex::new(None);
        let dirs = vec![PathBuf::from("a")];
        let window = Duration::from_secs(1);
        let start = Instant::now();
        let reads = std::cell::Cell::new(0);
        let ask = |dirs: &[PathBuf], at: Instant, marks: i64| {
            reuse_marks(&last, dirs, at, window, |_| {
                reads.set(reads.get() + 1);
                vec![marks]
            })
        };
        assert_eq!(ask(&dirs, start, 1), vec![1]);
        // the store moved, inside the window: the held read (at most a window late)
        assert_eq!(ask(&dirs, start + Duration::from_millis(999), 2), vec![1]);
        // past the window: read again, the move seen
        assert_eq!(ask(&dirs, start + window, 2), vec![2]);
        // other state directories: never another's read
        assert_eq!(ask(&[PathBuf::from("b")], start + window, 3), vec![3]);
        assert_eq!(reads.get(), 3);
    }

    /// The slow lists and alert feed stand 30 s; the other runner reads 5 s; the live reads are
    /// not kept.
    #[test]
    fn slow_runner_reads_are_kept_longer() {
        let min = |schema: &str| runtime_kept_for(schema).map(|f| f.min_age.as_secs());
        assert_eq!(min(runtime::lists::LISTS_MODEL), Some(30));
        assert_eq!(min(runtime::alert_feed::ALERT_FEED), Some(30));
        assert_eq!(min(runtime::RUNTIME_ACCOUNT), Some(5));
        assert_eq!(min(runtime::live_book::RUNTIME_LIVE_BOOK), None);
    }

    /// [`first_tick_gate`] with no query and nothing published yet.
    fn gate(path: &str, page_read: bool, running_us: Option<i64>) -> Option<Response> {
        first_tick_gate(path, &[], page_read, running_us, &|_| false)
    }

    /// Until the first tick lands every `/api` route but health answers 503
    /// `IMPORTER_FIRST_TICK` at once while nothing is published; health, the assets and the
    /// WebSocket pass; after it nothing is gated.
    #[test]
    fn the_api_answers_first_tick_while_the_first_tick_runs() {
        let refused = gate("/api/v1/safety", false, Some(42_500_000)).expect("gated");
        assert_eq!(refused.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(
            refused.headers().get(header::RETRY_AFTER),
            Some(&HeaderValue::from_static("2"))
        );
        for path in ["/api/v1/runtime/portfolio", "/api/v1/command"] {
            assert!(gate(path, false, Some(0)).is_some(), "{path}");
        }
        for path in [
            "/api/v1/health",
            "/",
            "/index.html",
            "/assets/app.js",
            "/ws/v1",
        ] {
            assert!(gate(path, false, Some(0)).is_none(), "{path}");
        }
        assert!(gate("/api/v1/safety", false, None).is_none());
        assert!(first_tick_text(42_500_000).contains("42 초째"));
    }

    /// 2026-10-29: the first tick publishes each model as it is built. A route that answers from
    /// published models alone passes once they are published and until then says which it waits
    /// for; a route naming a market waits for that market's model only (both without one); a
    /// route that reads more than published models waits for the whole first tick.
    #[test]
    fn a_saved_snapshot_answers_during_the_first_tick_and_says_so() {
        let saved_at = 1_793_000_000_000_000_i64;
        let saved = |model: Model| (model == Model::Safety).then_some(saved_at);
        let either = |model: Model| saved(model).is_some();
        // A route of a saved model answers during the first tick; another still waits.
        assert!(first_tick_gate("/api/v1/safety", &[], false, Some(0), &either).is_none());
        assert!(first_tick_gate("/api/v1/briefing", &[], false, Some(0), &either).is_some());
        let (age, text) =
            saved_mark("/api/v1/safety", &[], saved_at + 90_000_000, &saved).expect("marked");
        assert_eq!(age, 90_000);
        assert!(text.starts_with("저장본 · "), "{text}");
        assert!(saved_mark("/api/v1/briefing", &[], saved_at, &saved).is_none());
        assert!(saved_mark("/api/v1/lists", &[], saved_at, &saved).is_none());
        // A route that reads beside its model what the first tick writes is never answered from
        // a saved model.
        let query = |pairs: &[(&str, &str)]| -> Vec<(String, String)> {
            pairs
                .iter()
                .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
                .collect()
        };
        assert!(saved_serves("/api/v1/safety", &[]));
        assert!(saved_serves(
            "/api/v1/runtime/auto",
            &query(&[("market", "KR")])
        ));
        for (path, pairs) in [
            ("/api/v1/symbols/search", query(&[("q", "삼성")])),
            ("/api/v1/calendar/reading", query(&[("id", "x")])),
            ("/api/v1/screener/rows", Vec::new()),
            ("/api/v1/atlas/relations", query(&[("market", "KR")])),
            ("/api/v1/atlas/field", query(&[("market", "KR")])),
            (
                "/api/v1/runtime/auto",
                query(&[("market", "KR"), ("account", "KR-PAPER-1")]),
            ),
            ("/api/v1/lists", Vec::new()),
        ] {
            assert!(!saved_serves(path, &pairs), "{path}");
        }
        let mut headers = HeaderMap::new();
        mark_saved(&mut headers, age, &text);
        assert_eq!(headers[HEADER_SERVED], "stale");
        assert_eq!(headers[HEADER_AGE_MS], "90000");
        assert!(
            headers[HEADER_RECOMPUTE_ERROR]
                .to_str()
                .unwrap()
                .starts_with("%EC%A0%80%EC%9E%A5%EB%B3%B8"),
            "percent-encoded 저장본"
        );
    }

    #[test]
    fn a_route_of_published_models_answers_once_they_are_published() {
        let published = [Model::Safety, Model::RuntimeAutoKr, Model::CandidatesTop5];
        let is_published = |model: Model| published.contains(&model);
        let query = |pairs: &[(&str, &str)]| -> Vec<(String, String)> {
            pairs
                .iter()
                .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
                .collect()
        };
        let pass = |path: &str, pairs: &[(&str, &str)]| {
            first_tick_gate(path, &query(pairs), false, Some(5_000_000), &is_published).is_none()
        };
        assert!(pass("/api/v1/safety", &[]));
        assert!(pass("/api/v1/runtime/auto", &[("market", "KR")]));
        assert!(!pass("/api/v1/runtime/auto", &[("market", "US")]));
        assert!(!pass("/api/v1/runtime/auto", &[]), "no market: both");
        // A runner model naming an account reads the runner over the names: it answers once the
        // names are stated (`page_read`), published market model or not (11-04).
        let nothing = |_: Model| false;
        for path in ["/api/v1/runtime/auto", "/api/v1/runtime/account"] {
            let named = query(&[("market", "US"), ("account", "US-PAPER-1")]);
            assert!(
                first_tick_gate(path, &named, true, Some(5_000_000), &nothing).is_none(),
                "{path} named, names stated"
            );
            assert!(
                first_tick_gate(path, &named, false, Some(5_000_000), &nothing).is_some(),
                "{path} named, before the names"
            );
            let unnamed = query(&[("market", "US")]);
            assert!(
                first_tick_gate(path, &unnamed, true, Some(5_000_000), &nothing).is_some(),
                "{path} unnamed waits for its model"
            );
        }
        assert!(pass("/api/v1/candidates", &[]));
        assert!(pass("/api/v1/candidates", &[("view", "top5")]));
        assert!(!pass("/api/v1/candidates", &[("view", "full")]));
        for path in [
            "/api/v1/briefing",
            "/api/v1/calendar/reading",
            "/api/v1/screener/rows",
        ] {
            assert!(!pass(path, &[]), "{path}");
        }
        // Reads more than published models: the whole first tick, published or not.
        let everything = |_: Model| true;
        for path in [
            "/api/v1/runtime/portfolio",
            "/api/v1/lists",
            "/api/v1/briefing/report",
        ] {
            assert!(
                first_tick_gate(path, &[], false, Some(0), &everything).is_some(),
                "{path}"
            );
        }
        // The relation network and a field's members read the atlas index the tick writes before
        // it publishes the market's graph: they wait for that graph alone.
        for path in ["/api/v1/atlas/relations", "/api/v1/atlas/field"] {
            let graph_kr = |model: Model| model == Model::AtlasGraphKr;
            let pairs = query(&[("market", "KR")]);
            assert!(
                first_tick_gate(path, &pairs, false, Some(0), &graph_kr).is_none(),
                "{path}"
            );
            let nothing = |_: Model| false;
            assert!(
                first_tick_gate(path, &pairs, false, Some(0), &nothing).is_some(),
                "{path}"
            );
            let us = query(&[("market", "US")]);
            assert!(
                first_tick_gate(path, &us, false, Some(0), &graph_kr).is_some(),
                "{path} US"
            );
        }
        // The refusal names what the route waits for.
        let refused = first_tick_gate(
            "/api/v1/discover",
            &query(&[("market", "US")]),
            false,
            Some(7_000_000),
            &is_published,
        )
        .expect("discover_us is not published");
        assert_eq!(refused.status(), StatusCode::SERVICE_UNAVAILABLE);
        // Every mapped route names models the store has.
        for path in [
            "/api/v1/symbols/search",
            "/api/v1/atlas/map",
            "/api/v1/atlas/graph",
            "/api/v1/atlas/intraday",
            "/api/v1/runtime/account",
        ] {
            let models = route_models(path, &[]).expect(path);
            assert_eq!(
                models.len(),
                if path.contains("search") { 1 } else { 2 },
                "{path}"
            );
        }
    }

    /// 2026-10-29: the instrument page's GET routes answer during a first tick once it stated
    /// the names and the semantic overlay (`page_read`); every other `/api` route stays gated, and
    /// before that the page is gated too.
    #[test]
    fn the_instrument_page_answers_during_a_first_tick_once_its_inputs_are_stated() {
        let page = [
            "/api/v1/instrument",
            "/api/v1/instrument/chart",
            "/api/v1/instrument/plan",
            "/api/v1/instrument/quick",
            "/api/v1/instrument/flow-intraday",
            "/api/v1/runtime/instrument",
            "/api/v1/runtime/portfolio",
            "/api/v1/runtime/gates",
            "/api/v1/runtime/scenario-board",
            "/api/v1/runtime/holding-events",
            "/api/v1/runtime/alert-feed",
        ];
        for path in page {
            assert!(gate(path, true, Some(0)).is_none(), "{path}");
            assert!(gate(path, false, Some(0)).is_some(), "{path}");
        }
        for path in [
            "/api/v1/safety",
            "/api/v1/runtime/portfolio-risk",
            "/api/v1/runtime/pnl",
            "/api/v1/runtime/instruments",
            "/api/v1/instruments",
            "/api/v1/command",
        ] {
            assert!(gate(path, true, Some(0)).is_some(), "{path}");
        }
    }

    #[test]
    fn etag_matching_accepts_quoted_weak_listed_and_star() {
        let mut headers = HeaderMap::new();
        headers.insert(header::IF_NONE_MATCH, HeaderValue::from_static("W/\"abc\""));
        assert!(if_none_match(&headers, "abc"));
        headers.insert(header::IF_NONE_MATCH, HeaderValue::from_static("\"abc\""));
        assert!(if_none_match(&headers, "abc"));
        headers.insert(
            header::IF_NONE_MATCH,
            HeaderValue::from_static("W/\"x\", abc"),
        );
        assert!(if_none_match(&headers, "abc"));
        headers.insert(header::IF_NONE_MATCH, HeaderValue::from_static("*"));
        assert!(if_none_match(&headers, "abc"));
        headers.insert(header::IF_NONE_MATCH, HeaderValue::from_static("\"abd\""));
        assert!(!if_none_match(&headers, "abc"));
    }

    #[test]
    fn accept_encoding_negotiation() {
        let accepted = |value: &'static str| {
            let mut headers = HeaderMap::new();
            headers.insert(header::ACCEPT_ENCODING, HeaderValue::from_static(value));
            accepted_codings(&headers)
        };
        assert_eq!(
            accepted("gzip, deflate, br, zstd"),
            [Coding::Br, Coding::Gzip]
        );
        assert_eq!(accepted("gzip"), [Coding::Gzip]);
        assert_eq!(accepted("br;q=0.5, gzip;q=0.9"), [Coding::Gzip, Coding::Br]);
        assert_eq!(accepted("br;q=0, gzip"), [Coding::Gzip]);
        assert_eq!(accepted("identity"), []);
        assert_eq!(accepted("*"), [Coding::Br, Coding::Gzip]);
        assert_eq!(accepted("*;q=0.1, br;q=0"), [Coding::Gzip]);
        assert_eq!(accepted_codings(&HeaderMap::new()), []);
    }

    #[test]
    fn an_allowed_tailnet_name_is_accepted_and_nothing_else() {
        // The name is set once for this test binary; no other test uses it.
        let _ = allow_hosts(vec!["desk-host.example.ts.net".into()]);
        assert!(loopback_authority("desk-host.example.ts.net"));
        assert!(loopback_authority("DESK-HOST.example.ts.net:8445"));
        assert!(loopback_origin("https://desk-host.example.ts.net:8445"));
        // `tailscale serve` keeps the browser's Host (serve.go `r.Out.Host = r.In.Host`): the
        // phone's page posts with the same name and port in Origin and Host.
        assert!(proxied_same_origin(
            "https://desk-host.example.ts.net:8445",
            "desk-host.example.ts.net:8445"
        ));
        assert!(!proxied_same_origin(
            "http://desk-host.example.ts.net:8445",
            "desk-host.example.ts.net:8445"
        ));
        assert!(!proxied_same_origin(
            "https://other.example.ts.net:8445",
            "other.example.ts.net:8445"
        ));
        assert!(!loopback_authority("evil.desk-host.example.ts.net"));
        assert!(!loopback_authority("example.ts.net"));
        assert!(
            allow_hosts(vec!["x.example.net".into()]).is_err(),
            "set once"
        );
        assert!(allow_hosts(vec!["*.example.net".into()]).is_err());
    }

    #[test]
    fn loopback_names_only() {
        for (authority, expected) in [
            ("127.0.0.1:9120", true),
            ("localhost:5173", true),
            ("LOCALHOST", true),
            ("[::1]:9120", true),
            ("127.0.0.2:9120", false),
            ("evil.example:9120", false),
            ("[::2]:1", false),
            ("", false),
        ] {
            assert_eq!(loopback_authority(authority), expected, "{authority}");
        }
        assert!(loopback_origin("http://127.0.0.1:5173"));
        assert!(!loopback_origin("http://evil.example"));
        assert!(!loopback_origin("null"));
    }

    /// §15 review: a stopped importer is named by the absolute time of its
    /// last completed tick, not by an age that changes every second.
    #[test]
    fn a_stopped_importer_names_its_last_tick_in_kst() {
        assert_eq!(importer_blank(true, Some(1)), None);
        assert_eq!(
            importer_blank(false, None).as_deref(),
            Some("임포터가 아직 한 번도 틱을 마치지 못함")
        );
        // 2026-09-23T03:00:00Z = 12:00:00 KST.
        assert_eq!(
            importer_blank(false, Some(1_790_132_400_000_000)).as_deref(),
            Some(
                "임포터 멈춤 — 마지막 완료 틱 2026-09-23 12:00:00 KST(게시된 스냅샷은 그 시점에 동결)"
            )
        );
    }

    #[test]
    fn counts_and_dates_are_checked() {
        assert_eq!(parse_count("007", 1), Some(7));
        assert_eq!(parse_count("0", 1), None);
        assert_eq!(parse_count("-1", 0), None);
        assert_eq!(parse_count("1.5", 0), None);
        let pairs = |date: &str| {
            vec![
                ("date".to_string(), date.to_string()),
                ("kind".to_string(), "INTRADAY".to_string()),
            ]
        };
        assert_eq!(
            report_query(&pairs("20260923")).ok().map(|q| q.date),
            Some("2026-09-23".to_string())
        );
        // §15 review: the shape of a date is not enough.
        for refused in ["2026-02-30", "2026-13-01", "20260230", "2026-9-23"] {
            let refusal = report_query(&pairs(refused)).err().expect(refused);
            assert_eq!(
                (refusal.status, refusal.code),
                (StatusCode::UNPROCESSABLE_ENTITY, "INVALID_DATE"),
                "{refused}"
            );
        }
    }

    #[test]
    fn limit_parsing_saturates() {
        assert_eq!(parse_limit("30"), Some(30));
        assert_eq!(parse_limit(" -3 "), Some(-3));
        assert_eq!(parse_limit("99999999999999999999"), Some(i64::MAX));
        assert_eq!(parse_limit("3.5"), None);
        assert_eq!(parse_limit(""), None);
    }

    #[test]
    fn traversal_and_hidden_segments_are_refused() {
        assert_eq!(
            segments("/assets/app.js"),
            Some(vec!["assets".into(), "app.js".into()])
        );
        assert_eq!(segments("/assets/%2e%2e/secret"), None);
        assert_eq!(segments("/../x"), None);
        assert_eq!(segments("/a%5Cb"), None);
        assert_eq!(segments("/C:%5Cwindows"), None);
        assert_eq!(segments("/.env"), None);
        assert_eq!(segments("/%zz"), None);
        assert_eq!(
            segments("/analysis/US/BRK.B"),
            Some(vec!["analysis".into(), "US".into(), "BRK.B".into()])
        );
    }
}
