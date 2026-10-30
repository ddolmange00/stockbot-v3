//! `ui.scenario_request.v1` — `GET /api/v1/scenario?market=KR|US&instrument=<id>`
//! (`plan/UI.md` §17.1): the scenario the runner's own S04 rule would build for
//! any instrument, candidate or not, from the lake's completed daily bars —
//! computed on request, **read only**, for analysis.
//!
//! Nothing is recorded, reserved, ordered or changed: no candidate is created,
//! the runner's databases are opened read-only (the active package set only),
//! and the answer says so (`read_only`). The instrument is not a bot candidate
//! because this route evaluated it.
//!
//! # The same functions as the runner
//!
//! Every step is the runner's own code, called with the inputs the runner
//! would have, and every place the inputs differ is named in `gaps[]`:
//!
//! | step | runner | here |
//! |---|---|---|
//! | package | the runtime's active set (`store::load_active`) | the same set, read through a read-only connection (`store::load_active_rows`) — every member re-verified; a package whose discovery pin names a rule this build implements and whose scenario pin has a producer |
//! | daily history | the boot backfill (`LakeDailyBackfill`) over the deployment's `daily_history`, into a bar store sized by the registry and the active set's warmups (`lane_depths`), weeks rolled up from the days | the same backfill, for this one instrument, through the market-local date of the request (a completed day the lake has committed is a day the running runner's daily feed has delivered) |
//! | `FEATURE.atr_14` | `wilder_atr(D1, 14)`, published through `fixed_from_stat` | the same, the same round trip |
//! | `STRUCTURE.BREAKOUT` | `derive.rs` (both v1 detectors, the live window of 5 trading days) | [`derive::lane_breakout`] |
//! | key levels, base low | `discovery.rs` `compose`: `build_key_levels` (the live detection as the detector level, the weeks before the latest day's week), `resolve_base_low` at the entry | the same calls |
//! | support/resistance zones (`levels.zones`, STR-24) | not read by the runner yet (display/read model only) | `build_zones` over the same completed daily bars with the key levels above as as-of sources — the chart overlay's wire form |
//! | scenario | `swing_v1` against the candidate record (id, creation instant) | `swing_v1_at` with the detection's session completion as the creation instant — the earliest instant the runner could have discovered it; the runner's own candidate expires from its discovery instant, at or after this one |
//! | last price | the latest completed `M15` close (`entry.trigger_tf`) | the latest completed `D1` close — the lake holds no intraday bars (`gaps.last_price`) |
//! | Family | `classify_family_v0` on the latest completed `H1` close | not judged — no `H1` bars (`gaps.family`) |
//!
//! When the scenario does not hold, `verdict.code` says which step refused and
//! `verdict.reason` why, and the detector facts of the latest bar say which of
//! their conditions were not met — never an empty answer.
//!
//! # Setup packages (review G-01, 2026-10-13)
//!
//! The table above is the breakout factories' (`SWING_SCENARIO_FACTORY_V1`
//! / `_V2`). A package pinning `SETUP_SCENARIO_FACTORY_V1` — every member of
//! the deployed set — builds its scenario from the runner's own
//! `STRUCTURE.SETUPS` pair and candidate record (`setup_scenario`), which
//! this route does not have and does not imitate. So, in order:
//!
//! 1. **The runner's scenario.** The runner's open candidates on the
//!    instrument are read (`ui.runtime_instrument.v1`'s reader, read only)
//!    across *every* scenario package of the active set. When one carries a
//!    scenario (the first in the runner's order — expiry soonest, then id),
//!    the answer's `scenario` is that record — E = `entry`, X = `floor`
//!    (`structure_floor`), H = `stop`, target, expiry, the candidate's
//!    package, version, structural scope and states (`kind` =
//!    `verdict.code` = `RUNNER_SCENARIO`; `HORIZON_EXPIRED` past its expiry).
//!    Only arithmetic on those values is added (distance to E, `E − H`).
//! 2. **A recomputation.** Without one, a package whose factory is a breakout
//!    factory is evaluated as above (`recomputes`).
//! 3. **Why not.** Otherwise there is no scenario, and `verdict` says why
//!    from the runner's facts (`RUNNER_NOT_READY`, `NOT_TRACKED`,
//!    `RUNNER_OBSERVING`, `RUNNER_CLOSED` with the terminal reason,
//!    `NO_RUNNER_CANDIDATE`); a caller that does not read the runner (the
//!    outlook) gets `SCENARIO_NOT_RECOMPUTED`.
//!
//! The evaluated package's daily facts (detectors, detection, levels, zones)
//! are kept in every case — they are the bars'. `package.selection` says why
//! the package was the one read (`RUNNER_CANDIDATE` | `REQUEST_EVALUATION` |
//! `FIRST_SCENARIO_PACKAGE`), `package.scenario_packages` lists every
//! package considered, and `runner_scenarios` every open candidate of them
//! with its E · X · H — so a second package's candidate is never dropped.
//! The shape is additive to v1 (no field removed or retyped).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use chrono::Datelike;

use axum::Router;
use axum::extract::rejection::QueryRejection;
use axum::extract::{Query, State};
use axum::http::HeaderMap;
use axum::response::Response;
use axum::routing::get;
use serde_json::{Value, json};
use stock_analysis::price_basis::{LedgerKey, ledger_key};
use stock_data::bar::{Bar, to_f64};
use stock_data::calendar::{MarketCalendar, local_datetime, market_tz, trading_days_between};
use stock_data::indicators::{AtrValue, wilder_atr};
use stock_data::resample::session_interval;
use stock_data::structure::KeyLevels;
use stock_data::structure::breakout::{
    Detection, Momentum52wParams, RectangleParams, STALE_BREAKOUT_BP, breakout_is_stale,
    momentum_52w_facts, rectangle_facts,
};
use stock_data::structure::key_levels::{
    KeyLevelInputs, MA_LEVEL_MAX_DIST_ATR, MA_LEVEL_PERIODS, WEEKLY_AGG_MIN_DAILY_BARS,
    WEEKLY_MIN_WEEKS, build_key_levels, resolve_base_low,
};
use stock_data::structure::level_map::{LevelZone, ZoneSide, build_level_map};
use stock_data::structure::trendline::TrendlineParams;
use stock_data::structure::zones::{ZONE_RULE, build_zones};
use stock_domain::arrow_schema::Timeframe;
use stock_domain::market::MarketId;
use stock_domain::numeric::Fixed;
use stock_domain::sqlite::RUNTIME_SCHEMA_VERSION;
use stock_domain::sqlite::registry;
use stock_strategy::ir::{FamilyGate, InvalidationGuard, NormalizedStrategyIr, RuntimeState};
use stock_strategy::lifecycle::{
    BASE_MAX_ATR, BreakoutDetection, FactoryRefusal, QUEUE_TTL_TRADING_DAYS, REACH_ATR_PER_SESSION,
    REACH_MAX_PERCENT_OF_PRICE, ScenarioFactory, SupportZone, SwingInputs, entry_unreachable,
    swing_scenario_at, trigger_level,
};
use stock_strategy::policy_params::PositionPolicyParams;
use stock_strategy::registry::policy::DiscoveryRule;
use stock_strategy::registry::store::{ActiveSet, load_active_rows, runtime_state_code};

use super::analysis::chart;
use super::analysis::{COMPOSITE_KIND, last, read_model};
use super::blank;
use super::envelope::SourceFile;
use super::runtime::read::{self, InstrumentMap, decimal};
use super::runtime::{Answer, Refused, RuntimeConfig};
use super::server::AppState;
use super::symbol_plan::{RUNNER_NOT_READY, RUNNER_OBSERVING, RUNNER_SCENARIO, RunnerView};
use crate::composition::BarStore;
use crate::composition::derive::{
    ATR_PERIOD, BREAKOUT_WARMUP, DailyLane, fixed_from_stat, lane_breakout,
};
use crate::composition::derive_basis::PriceBasisBook;
use crate::composition::discovery::weeks_before;
use crate::composition::plan::{ChaseArchetype, MAX_STOP_WIDTH_BP};
use crate::composition::runner::lane_depths;
use crate::legacy_import::SourceStatus;
use crate::legacy_import::py::rfc3339_micros;
use crate::shadow_config::ShadowConfig;

/// `ui.scenario_request.v1`.
pub const SCENARIO_REQUEST: &str = "ui.scenario_request.v1";
/// The longest instrument id a request may name (the §19 symbol grammar).
const INSTRUMENT_MAX: usize = 16;
/// Zones listed on each side of the price.
const ZONES_PER_SIDE: usize = 2;
/// Bars of the detection window reported (`STRUCTURE.BREAKOUT` liveness).
const LIVE_WINDOW: u32 = QUEUE_TTL_TRADING_DAYS;

// ── the route ────────────────────────────────────────────────────────────────

async fn scenario_route(
    State(state): State<AppState>,
    query: Result<Query<Vec<(String, String)>>, QueryRejection>,
    headers: HeaderMap,
) -> Response {
    read_model(
        state,
        query,
        headers,
        COMPOSITE_KIND,
        SCENARIO_REQUEST,
        |store, pairs, now_us| {
            let (market, instrument) = request(last(pairs, "market"), last(pairs, "instrument"))?;
            let names = store.names();
            prepared_read(
                store.instrument().root(),
                store.runtime_config(),
                &names,
                market,
                &instrument,
                now_us,
            )
        },
    )
    .await
}

/// The route, merged into the server's router.
pub fn routes() -> Router<AppState> {
    Router::new().route("/api/v1/scenario", get(scenario_route))
}

/// `market` + `instrument` of a request, or `422` (the §19 grammar: letters,
/// digits, `.` `_` `-`, not starting with `.`, 1–16, upper-cased).
pub fn request(
    market: Option<&str>,
    instrument: Option<&str>,
) -> Result<(MarketId, String), Refused> {
    let market = match market {
        Some("KR") => MarketId::Kr,
        Some("US") => MarketId::Us,
        _ => {
            return Err(Refused::Invalid(
                "INVALID_MARKET",
                "market 은 KR 또는 US".into(),
            ));
        }
    };
    let id = instrument
        .map(str::trim)
        .unwrap_or_default()
        .to_ascii_uppercase();
    let valid = !id.is_empty()
        && id.len() <= INSTRUMENT_MAX
        && !id.starts_with('.')
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'));
    if !valid {
        return Err(Refused::Invalid(
            "INVALID_INSTRUMENT",
            format!("instrument 는 영문·숫자·. _ - 1–{INSTRUMENT_MAX}자"),
        ));
    }
    Ok((market, id))
}

// ── the package ──────────────────────────────────────────────────────────────

/// The active set last verified, by `(state dir, revision, member ids)`: a
/// member's re-verification recompiles its source, which a request need not
/// repeat while the pointer has not moved.
type Verified = (String, Arc<ActiveSet>);
static ACTIVE: Mutex<Option<Verified>> = Mutex::new(None);

/// The runtime's active set, read through a read-only connection and verified
/// as `store::load_active` verifies it. `Err` = why there is none to read.
pub(crate) fn active_set(
    config: &RuntimeConfig,
    now_ns: i64,
) -> Result<(Arc<ActiveSet>, String), String> {
    let Some(dir) = config.state_dirs.first() else {
        return Err("러너 배포(--runtime-state) 미지정 — 러너 패키지를 읽을 곳이 없음".into());
    };
    let (file, conn) = read::open_checked(dir, read::RUNTIME_DB, RUNTIME_SCHEMA_VERSION);
    let Some(conn) = conn else {
        return Err(file
            .reason
            .unwrap_or_else(|| format!("{} 을 열 수 없음", read::RUNTIME_DB)));
    };
    let revision = registry::active_revision(&conn).map_err(|error| error.to_string())?;
    let Some(revision) = revision else {
        return Err("러너에 활성화된 패키지 없음(활성 포인터 없음)".into());
    };
    let rows = registry::members_of(&conn, revision).map_err(|error| error.to_string())?;
    let key = format!(
        "{}|{revision}|{}",
        dir.display(),
        rows.iter()
            .map(|row| format!(
                "{}={}:{}",
                row.strategy_id, row.package_id, row.runtime_state
            ))
            .collect::<Vec<_>>()
            .join(",")
    );
    if let Some((held, set)) = ACTIVE
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()
        && *held == key
    {
        return Ok((Arc::clone(set), dir.display().to_string()));
    }
    let ctx = crate::packages::context(now_ns).map_err(|error| error.to_string())?;
    let set = load_active_rows(
        || Ok(Some(revision)),
        |_| Ok(rows),
        &|package_id| registry::package_record(&conn, package_id),
        &ctx,
    )
    .map_err(|error| format!("활성 패키지 검증 실패 — {error}"))?
    .ok_or_else(|| "러너에 활성화된 패키지 없음".to_string())?;
    let set = Arc::new(set);
    *ACTIVE.lock().unwrap_or_else(PoisonError::into_inner) = Some((key, Arc::clone(&set)));
    Ok((set, dir.display().to_string()))
}

/// One scenario package of the active set: strategy id, its verified IR, its
/// discovery rule and runtime state.
pub(crate) type ScenarioPackage<'a> = (
    &'a str,
    &'a NormalizedStrategyIr,
    DiscoveryRule,
    RuntimeState,
);

/// The members whose discovery pin names a rule this build implements and
/// whose scenario pin has a producer — the packages the runner discovers and
/// builds scenarios for (`discovery.rs`, "Packages"). A retired member is not
/// one: it takes no new work.
pub(crate) fn scenario_packages(set: &ActiveSet) -> Vec<ScenarioPackage<'_>> {
    set.members
        .iter()
        .filter(|(_, member)| member.runtime_state != RuntimeState::Retired)
        .filter_map(|(strategy_id, member)| {
            let ir = &member.verified.compiled.frozen.ir;
            let rule = ir
                .discovery
                .policy_ref
                .as_ref()
                .and_then(DiscoveryRule::of)?;
            ScenarioFactory::of(ir).ok()?;
            Some((strategy_id.as_str(), ir, rule, member.runtime_state))
        })
        .collect()
}

/// Whether the desk recomputes `ir`'s scenario on request (module doc, "Setup
/// packages"): the breakout factories (`SWING_SCENARIO_FACTORY_V1`/`_V2`),
/// whose inputs are the completed daily bars' breakout. A setup package's
/// scenario (`SETUP_SCENARIO_FACTORY_V1`) is built from the runner's
/// `STRUCTURE.SETUPS` pair and its candidate record — it is the runner's
/// record or none, never a recomputation here.
pub(super) fn recomputes(ir: &NormalizedStrategyIr) -> bool {
    matches!(
        ScenarioFactory::of(ir),
        Ok(ScenarioFactory::SwingV1 | ScenarioFactory::SwingV2)
    )
}

/// `package.selection`: the package is the runner candidate's.
pub const SELECTED_BY_RUNNER: &str = "RUNNER_CANDIDATE";
/// `package.selection`: no runner scenario; the first package whose scenario
/// the desk recomputes.
pub const SELECTED_FOR_RECOMPUTE: &str = "REQUEST_EVALUATION";
/// `package.selection`: no runner scenario and no package the desk
/// recomputes — the first scenario package, named so the answer says whose
/// rules it read.
pub const SELECTED_FIRST: &str = "FIRST_SCENARIO_PACKAGE";

/// The package an answer is about, and why (`package.selection`): the runner
/// candidate's (`candidate` = its `strategy_id`) when it is one of
/// `packages`, else the first package the desk recomputes, else the first.
pub(super) fn select_package<'a>(
    packages: &[ScenarioPackage<'a>],
    candidate: Option<&str>,
) -> Option<(&'static str, ScenarioPackage<'a>)> {
    if let Some(found) = candidate.and_then(|id| packages.iter().find(|p| p.0 == id)) {
        return Some((SELECTED_BY_RUNNER, *found));
    }
    if let Some(found) = packages.iter().find(|p| recomputes(p.1)) {
        return Some((SELECTED_FOR_RECOMPUTE, *found));
    }
    packages.first().map(|found| (SELECTED_FIRST, *found))
}

/// `package.scenario_packages`: every scenario package of the active set the
/// answer considered — its version, scenario factory and whether the desk
/// recomputes its scenario.
pub(super) fn packages_value(packages: &[ScenarioPackage<'_>]) -> Value {
    Value::Array(
        packages
            .iter()
            .map(|(strategy_id, ir, rule, state)| {
                let mut row = json!({
                    "strategy_id": strategy_id,
                    "version": ir.identity.version,
                    "runtime_state": runtime_state_code(*state),
                    "discovery_rule": rule.id(),
                    "scenario_factory": ScenarioFactory::of(ir).map(ScenarioFactory::pin).ok(),
                    "recomputed_on_request": recomputes(ir),
                });
                blank::reason_nulls(&mut row, |key: &str| factory_blank(key, ir));
                row
            })
            .collect(),
    )
}

/// Why `scenario_factory` of a package row is blank: the package's scenario pin names no factory
/// with a producer here (`ScenarioFactory::of`'s refusal). [`scenario_packages`] keeps no such
/// package, so this is the defensive line.
fn factory_blank(key: &str, ir: &NormalizedStrategyIr) -> Value {
    match (key, ScenarioFactory::of(ir)) {
        ("scenario_factory", Err(refusal)) => blank::unjudgeable(
            format!(
                "패키지의 시나리오 핀이 이 빌드에 생산자가 있는 시나리오 생산자가 아님 — {refusal}"
            ),
            "패키지 IR scenario.policy_refs",
            refusal.code(),
        ),
        _ => missing_value(key, "시나리오 패키지 행"),
    }
}

// ── the bars ─────────────────────────────────────────────────────────────────

/// The instruments' completed history as the runner's bar store holds it,
/// the calendar and the deployment it was read under.
pub(super) struct History {
    pub(super) store: BarStore,
    pub(super) calendar: Arc<dyn MarketCalendar + Send + Sync>,
    pub(super) config: String,
    /// The deployment's lake root — the runner's (`RunnerConfig::lake_root`),
    /// whose canonical ledger the price basis is read from.
    pub(super) lake_root: PathBuf,
}

impl History {
    /// One instrument's completed bars of `timeframe`, oldest first.
    pub(super) fn lane(&self, instrument: &str, timeframe: Timeframe) -> Vec<Bar> {
        let n = self.store.completed_len(instrument, timeframe);
        if n == 0 {
            return Vec::new();
        }
        self.store
            .bars(instrument, timeframe, n)
            .map(<[Bar]>::to_vec)
            .unwrap_or_default()
    }
}

/// The deployment (`--shadow-config`) the history is read under.
pub(super) fn shadow_config(config: &RuntimeConfig) -> Result<(ShadowConfig, String), String> {
    let Some(path) = config.shadow_configs.first() else {
        return Err(
            "배포 설정(--shadow-config) 미지정 — 일봉 이력·거래일 달력을 읽을 곳이 없음".into(),
        );
    };
    let bytes = std::fs::read(path).map_err(|error| format!("배포 설정 읽기 실패 — {error}"))?;
    let shadow = ShadowConfig::load(path, &stock_runtime::config::digest(&bytes))
        .map_err(|error| format!("배포 설정 거부 — {error}"))?;
    Ok((shadow, path.display().to_string()))
}

/// The runner's boot backfill (`LakeDailyBackfill` over the deployment's
/// `daily_history`) for `instruments`, into a bar store sized as the runner
/// sizes it, through the market-local date of `now_ns`.
pub(super) fn history(
    config: &RuntimeConfig,
    set: &ActiveSet,
    market: MarketId,
    instruments: BTreeSet<String>,
    now_ns: i64,
) -> Result<History, String> {
    let (shadow, config_path) = shadow_config(config)?;
    history_with(&shadow, config_path, set, market, instruments, now_ns)
}

/// [`history`] under a deployment already read.
pub(super) fn history_with(
    shadow: &ShadowConfig,
    config_path: String,
    set: &ActiveSet,
    market: MarketId,
    instruments: BTreeSet<String>,
    now_ns: i64,
) -> Result<History, String> {
    let today = local_datetime(now_ns, market_tz(market)).date_naive();
    // The months this process's month index holds decoded answer for the read when they give
    // exactly its rows (`analysis::chart::months_of`); the rest are read.
    let months = super::analysis::chart::months_of(shadow.lake_root());
    let reader = |to| {
        shadow
            .daily_history_reader(market, instruments.clone(), to)
            .map(|reader| {
                reader.map(|mut reader| {
                    if let Some(months) = &months {
                        reader.backfill = reader.backfill.reading_months_from(Arc::clone(months));
                    }
                    reader
                })
            })
            .map_err(|error| error.to_string())
    };
    let Some(first) = reader(today)? else {
        return Err(format!(
            "배포가 {} 일봉 이력을 읽지 않음(daily_history 없음)",
            market.code()
        ));
    };
    let calendar = Arc::clone(&first.calendar);
    let sized = || -> Result<BarStore, String> {
        let mut store =
            BarStore::from_capabilities(&stock_strategy::registry::capability::builtin())
                .with_calendar(Arc::clone(&calendar))?;
        for (timeframe, depth) in lane_depths(set) {
            if store.capacity(timeframe).is_none_or(|held| held < depth) {
                store = store.with_capacity(timeframe, depth)?;
            }
        }
        Ok(store)
    };
    let mut store = sized()?;
    let until = now_ns;
    if let Err(error) = first.backfill.backfill(&mut store, until) {
        // The month of today may have no committed generation yet (its first
        // session not ingested): read through the month before, as the
        // runner's boot backfill reads through the last session before today.
        let month_start = today.with_day(1).unwrap_or(today);
        let Some(before) = month_start.pred_opt() else {
            return Err(error.to_string());
        };
        let retry = reader(before)?.ok_or_else(|| error.to_string())?;
        store = sized()?;
        retry
            .backfill
            .backfill(&mut store, until)
            .map_err(|second| format!("{error}; 지난달까지로 다시 읽어도 실패 — {second}"))?;
    }
    Ok(History {
        store,
        calendar,
        config: config_path,
        lake_root: shadow.lake_root().to_path_buf(),
    })
}

// ── the price basis ──────────────────────────────────────────────────────────

/// The runner's price basis (`derive_basis.rs`) over the deployment's lake
/// root, held for the process, one book per lake root and market
/// ([`BasisSlot`]): each request refreshes the market it reads, which reads
/// again only what moved — on an unchanged lake, the committed generations
/// only. A market never read successfully has no book: it is not the
/// runner's basis ([`BASIS_NOT_READ`]).
///
/// No request waits on another's lake read unless it needs that read's
/// result (2026-10-29: one global lock held across the refresh and the lane
/// view serialized every plan of both markets behind one cold read — KR
/// 014280 `on_basis` 51.8 s, 0053F0 26.8 s of it waiting, against 230 ms
/// alone). A request checks the book it holds against the lake with no lock
/// held ([`PriceBasisBook::is_current`]) and computes its lanes on that book
/// (an `Arc`); only when the lake moved does it take its market's
/// single-flight lock, where the request ahead may already have read it.
static PRICE_BASIS: Mutex<BTreeMap<PathBuf, Arc<RootBasis>>> = Mutex::new(BTreeMap::new());

/// How long a failed read of a market is answered from its record while the
/// ledger key it failed on has not moved: the same reason without reading the
/// whole ledger again on every request (a refresh error does not say whether
/// it was the ledger or a `D1` partition, so a partition that heals under an
/// unchanged ledger key is read again after this at the latest).
const FAILED_READ_RETRY: std::time::Duration = std::time::Duration::from_secs(60);

/// The books of one lake root, one per market.
#[derive(Default)]
struct RootBasis {
    kr: BasisSlot,
    us: BasisSlot,
}

/// One market's price basis over one lake root.
#[derive(Default)]
struct BasisSlot {
    /// The book of the market's last successful read; `None` until one
    /// succeeded. Locked only to copy or swap the `Arc`, never across a read.
    book: Mutex<Option<Arc<PriceBasisBook>>>,
    /// Held by the one request reading the market again (single flight),
    /// with the read that last failed.
    reading: Mutex<Option<FailedRead>>,
    /// `refresh` calls made (diagnostics and tests).
    reads: std::sync::atomic::AtomicU64,
}

/// A refresh that failed, on the ledger key read just before it.
struct FailedRead {
    key: LedgerKey,
    error: String,
    at: std::time::Instant,
}

impl RootBasis {
    /// The books over `root` (the lock is held only to find them).
    fn of(root: &Path) -> Arc<RootBasis> {
        let mut roots = PRICE_BASIS.lock().unwrap_or_else(PoisonError::into_inner);
        Arc::clone(roots.entry(root.to_path_buf()).or_default())
    }

    fn slot(&self, market: MarketId) -> &BasisSlot {
        match market {
            MarketId::Kr => &self.kr,
            MarketId::Us => &self.us,
        }
    }
}

impl BasisSlot {
    /// The book held now.
    fn held(&self) -> Option<Arc<PriceBasisBook>> {
        self.book
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// The held book when the lake has not moved since it was read.
    fn current_book(&self, market: MarketId, now_ns: i64) -> Option<Arc<PriceBasisBook>> {
        self.held()
            .filter(|book| matches!(book.is_current(market, now_ns), Ok(true)))
    }

    /// `market`'s book refreshed as of `now_ns` (what `refresh` of the held
    /// book gives) and why a refresh failed: the book read before stays (the
    /// runner keeps the basis it holds); `None` = no read ever succeeded.
    fn refreshed(
        &self,
        root: &Path,
        market: MarketId,
        now_ns: i64,
    ) -> (Option<Arc<PriceBasisBook>>, Option<String>) {
        if let Some(book) = self.current_book(market, now_ns) {
            return (Some(book), None);
        }
        let mut failed = self.reading.lock().unwrap_or_else(PoisonError::into_inner);
        // The request ahead may have read what moved.
        if let Some(book) = self.current_book(market, now_ns) {
            return (Some(book), None);
        }
        let key = ledger_key(root, market).ok();
        if let (Some(key), Some(last)) = (&key, failed.as_ref())
            && last.key == *key
            && last.at.elapsed() < FAILED_READ_RETRY
        {
            return (self.held(), Some(last.error.clone()));
        }
        // Read on a book of this request's own: a request still computing on
        // the held one keeps it. Taken out of the slot — a request arriving
        // meanwhile waits above for this read, which it needs — so it is
        // moved, not copied, unless such a request still holds it.
        let taken = self
            .book
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        let had = taken.is_some();
        let (mut book, shared) = match taken {
            None => (
                PriceBasisBook::from_lake(root.to_path_buf()).sharing_lineage(),
                None,
            ),
            Some(held) => match Arc::try_unwrap(held) {
                Ok(book) => (book, None),
                Err(shared) => ((*shared).clone(), Some(shared)),
            },
        };
        // A moved partition's rows from the process's month index where it answers exactly
        // (`PriceBasisBook::reading_months_from`) — once the index is shared.
        if let Some(months) = super::analysis::chart::months_of(root) {
            book = book.reading_months_from(months);
        }
        self.reads
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let (kept, refused) = match book.refresh(&[market], now_ns) {
            Ok(_) => {
                *failed = None;
                (Some(Arc::new(book)), None)
            }
            Err(error) => {
                if let Some(key) = key {
                    *failed = Some(FailedRead {
                        key,
                        error: error.clone(),
                        at: std::time::Instant::now(),
                    });
                }
                // A failed refresh leaves every market's basis as it was
                // (only its partition-read count moves): the book read
                // before goes back.
                let before = shared.or_else(|| had.then(|| Arc::new(book)));
                (before, Some(error))
            }
        };
        *self.book.lock().unwrap_or_else(PoisonError::into_inner) = kept.clone();
        (kept, refused)
    }
}

/// Brings the process's price-basis book of `market` over the lake root `root` up to the lake
/// as of `now_ns` — the read the plan's next request would make ([`BasisSlot::refreshed`]) —
/// for the warm thread after a `D1` or ledger commit (`analysis::watch_daily_months`). The `D1`
/// partitions it read (`PriceBasisBook::partition_reads`, 0 = nothing moved), or why the read
/// failed (the book read before stays, as on a request).
pub(super) fn warm_basis(root: &Path, market: MarketId, now_ns: i64) -> Result<u64, String> {
    let books = RootBasis::of(root);
    let slot = books.slot(market);
    let before = slot.held().map_or(0, |book| book.partition_reads());
    match slot.refreshed(root, market, now_ns) {
        (_, Some(refused)) => Err(refused),
        (book, None) => Ok(book
            .map_or(0, |book| book.partition_reads())
            .saturating_sub(before)),
    }
}

/// `basis.price_basis.code`: the bars are the stored lane — as the runner's
/// daily facts read a lane no ledger row or break verdict reaches, or one
/// whose view moves no bar and cuts nowhere.
pub const STORED_LANE: &str = "STORED_LANE";
/// `basis.price_basis.code`: the bars are the lane's DAT-13 back-adjusted
/// view as of the request, from the bar after its last cut — the runner's.
pub const ADJUSTED_VIEW: &str = "ADJUSTED_VIEW";
/// `basis.price_basis.code`: the ledger could not be read — the bars are the
/// stored lane, which is not what the runner reads where a row reaches it.
pub const BASIS_NOT_READ: &str = "PRICE_BASIS_NOT_READ";

/// One instrument's completed bars as the runner's daily facts and its
/// scenario factory read them (`derive.rs`, "The price basis";
/// `discovery.rs` `compose`).
#[derive(Clone, Debug)]
pub(super) struct BasisLanes {
    /// Completed daily bars, oldest first: the stored lane, or its view from
    /// the bar after the view's last cut.
    pub(super) d1: Vec<Bar>,
    /// The completed weeks beside them: the store's weekly lane beside the
    /// stored lane; beside a view, the view's own weeks before the latest
    /// day's week.
    pub(super) w1: Vec<Bar>,
    /// `basis.price_basis` of the answers.
    pub(super) basis: Value,
    /// Why the bars are not the runner's when the ledger could not be read
    /// (a `gaps[]` entry and a source file).
    pub(super) not_read: Option<String>,
}

impl BasisLanes {
    /// Merges `price_basis` into `answer`'s `basis` block and, when the lanes
    /// are not the runner's, a `price_basis` gap into its `gaps`.
    pub(super) fn annotate(&self, answer: &mut Value) {
        if let Some(basis) = answer.get_mut("basis").and_then(Value::as_object_mut) {
            basis.insert("price_basis".into(), self.basis.clone());
        }
        let reason = self
            .not_read
            .clone()
            .or_else(|| self.basis["weeks_reason"].as_str().map(str::to_string));
        if let Some(reason) = reason
            && let Some(gaps) = answer.get_mut("gaps").and_then(Value::as_array_mut)
        {
            gaps.push(gap("price_basis", &reason));
        }
    }

    /// The source file an unread ledger is reported as.
    pub(super) fn file(&self, root: &Path) -> Option<SourceFile> {
        self.not_read.as_ref().map(|reason| {
            file(
                "price_basis",
                &root.display().to_string(),
                SourceStatus::Unreadable,
                Some(reason.clone()),
            )
        })
    }
}

impl History {
    /// `instrument`'s lanes on the runner's price basis as of `now_ns`
    /// ([`lanes_on_basis`] over the process's book of `market`, refreshed
    /// first — [`PRICE_BASIS`]: computed on a shared book, no lock held).
    pub(super) fn on_basis(&self, instrument: &str, market: MarketId, now_ns: i64) -> BasisLanes {
        let d1 = self.lane(instrument, Timeframe::D1);
        let w1 = self.lane(instrument, Timeframe::W1);
        let books = RootBasis::of(&self.lake_root);
        let (book, refused) = books
            .slot(market)
            .refreshed(&self.lake_root, market, now_ns);
        let Some(book) = book else {
            let reason = format!(
                "기업행위 원장을 읽지 못함 — 저장된 일봉 그대로 계산(러너는 분할·병합을 수정한 봉으로 판단): {}",
                refused.unwrap_or_default()
            );
            return BasisLanes {
                d1,
                w1,
                basis: json!({"code": BASIS_NOT_READ, "reason": reason}),
                not_read: Some(reason),
            };
        };
        let mut lanes = lanes_on_basis(
            &d1,
            &w1,
            &book,
            (market, instrument),
            self.calendar.as_ref(),
            now_ns,
        );
        if let Some(error) = refused
            && let Value::Object(basis) = &mut lanes.basis
        {
            // The runner keeps the basis it holds when a refresh fails.
            basis.insert(
                "refresh_refused".into(),
                json!(format!(
                    "원장 다시 읽기 실패 — 직전에 읽은 원장으로 계산: {error}"
                )),
            );
        }
        lanes
    }
}

/// `stored_d1` / `stored_w1` of `instrument` (completed, oldest first) as the
/// runner reads them at `now_ns` on `book` — the runner's own steps
/// (`derive::daily_lane`, `discovery.rs` `compose`): a lane no row or verdict
/// reaches is the stored lane, bit for bit; a reached one is its view as of
/// `now_ns` (only the factors and verdicts knowable then; a US break nothing
/// explains is pending and read across, a knowable `DATA_ERROR` verdict
/// cuts) from the bar after its last cut, beside its own weeks.
pub(super) fn lanes_on_basis(
    stored_d1: &[Bar],
    stored_w1: &[Bar],
    book: &PriceBasisBook,
    (market, instrument): (MarketId, &str),
    calendar: &dyn MarketCalendar,
    now_ns: i64,
) -> BasisLanes {
    let stored = |reached: bool| BasisLanes {
        d1: stored_d1.to_vec(),
        w1: stored_w1.to_vec(),
        basis: json!({"code": STORED_LANE, "reached": reached}),
        not_read: None,
    };
    let Some(last) = stored_d1.last() else {
        return stored(false);
    };
    if !book.reaches(market, instrument, last.ts_ns()) {
        return stored(false);
    }
    let series = book.series(market, instrument, stored_d1, Some(calendar), now_ns);
    let lane = DailyLane::of(stored_d1, Some(series));
    let Some((revision, known)) = lane.basis.clone() else {
        let mut out = stored(true);
        out.basis["next_rebase"] = json!(lane.next_rebase.map(|d| d.to_string()));
        blank::reason_nulls(&mut out.basis, |key: &str| price_basis_blank(key, None));
        return out;
    };
    let d1 = lane.bars.to_vec();
    let latest = d1
        .last()
        .expect("a view ends on the stored lane's last bar");
    let week = session_interval(
        Timeframe::W1,
        calendar,
        local_datetime(latest.ts_ns(), market_tz(market)).date_naive(),
    )
    .ok()
    .flatten();
    // Weeks the calendar cannot roll are no zone for the runner that day
    // (`derive.rs`): no weeks here either.
    let weeks = week.and_then(|week| {
        lane.weeks_before(stored_w1, &week, calendar)
            .ok()
            .map(|weeks| weeks.into_owned())
    });
    let weeks_reason = weeks.is_none().then_some(
        "수정 봉의 주봉을 달력으로 묶지 못함 — 러너도 이날 존을 만들지 않는다(주봉 없이 계산)",
    );
    let mut basis = json!({
        "code": ADJUSTED_VIEW,
        "reached": true,
        "from_date": d1.first().map(|bar| local_date_text(market, bar.ts_ns())),
        "bars_before_cut": lane.from,
        "factor_revision": revision,
        "factors_known_at": known.map_or(Value::Null, at),
        "next_rebase": lane.next_rebase.map(|d| d.to_string()),
        "weeks": if weeks.is_some() { "VIEW_WEEKS" } else { "NOT_ROLLED" },
        "weeks_reason": weeks_reason,
    });
    blank::reason_nulls(&mut basis, |key: &str| price_basis_blank(key, known));
    BasisLanes {
        basis,
        d1,
        w1: weeks.unwrap_or_default(),
        not_read: None,
    }
}

/// Why a cell of `basis.price_basis` is blank (`derive_basis::BasisSeries`): no action after the
/// lane's last bar is placed (`next_rebase`), no factor moved a bar — the view only cuts
/// (`factors_known_at`, `known` = `None`) — or an instant RFC 3339 cannot write.
fn price_basis_blank(key: &str, known: Option<i64>) -> Value {
    match key {
        "next_rebase" => blank::not_applicable(
            "마지막 봉 뒤로 기준을 바꿀 기업행위(계수·미해결 행위)의 날짜가 놓이지 않음 — 다음 재기준 없음",
        ),
        "factors_known_at" if known.is_none() => {
            blank::not_applicable("봉을 옮긴 계수 없음 — 이 보기는 끊김(cut)으로만 저장 봉과 다름")
        }
        "factors_known_at" => instant_blank("기업행위 원장 계수의 수신 시각(factors_known_at)"),
        _ => missing_value(key, "price_basis"),
    }
}

// ── request ──────────────────────────────────────────────────────────────────

/// `ui.scenario_request.v1` of `instrument` as the route serves it (FIX-1025 E12, `prepared`):
/// computed now on the runner's candidate when the runner holds one, else the answer kept this
/// session, else computed on this request and kept for the session.
pub fn prepared_read(
    root: &std::path::Path,
    config: &RuntimeConfig,
    names: &super::briefing::NameIndex,
    market: MarketId,
    instrument: &str,
    now_us: i64,
) -> Answer {
    let inst = super::analysis::Instrument {
        market: market.code(),
        symbol: instrument.to_string(),
    };
    let identity = identity(config, names, market, instrument);
    super::prepared::serve(
        root,
        &inst,
        super::prepared::Kind::Scenario,
        super::prepared::runner_holds(config, names, &inst, now_us),
        now_us,
        || identity.clone(),
        || Ok(()),
        || {
            read(
                config,
                names,
                market,
                instrument,
                now_us.saturating_mul(1_000),
            )
        },
    )
}

/// `ui.scenario_request.v1` for one instrument at `now_ns`.
pub fn read(
    config: &RuntimeConfig,
    names: &super::briefing::NameIndex,
    market: MarketId,
    instrument: &str,
    now_ns: i64,
) -> Answer {
    let mut files = Vec::new();
    let identity = identity(config, names, market, instrument);
    let head = |status: &str, code: &str, reason: String| {
        let mut head = identity.clone();
        head.insert("status".into(), json!(status));
        head.insert("verdict".into(), json!({"code": code, "reason": reason}));
        Value::Object(head)
    };
    let (set, dir) = match active_set(config, now_ns) {
        Ok(found) => found,
        Err(reason) => {
            files.push(file(
                "runtime_db",
                "runtime.sqlite",
                SourceStatus::Missing,
                Some(reason.clone()),
            ));
            return Ok((head("NOT_READY", "PACKAGE_UNAVAILABLE", reason), files));
        }
    };
    files.push(file("runtime_db", &dir, SourceStatus::Ok, None));
    if scenario_packages(&set).is_empty() {
        let reason =
            "활성 패키지 중 발견 규칙과 시나리오 생산자를 둘 다 가진 것이 없음".to_string();
        return Ok((head("NOT_READY", "NO_SCENARIO_PACKAGE", reason), files));
    }
    let history = match history(
        config,
        &set,
        market,
        BTreeSet::from([instrument.to_string()]),
        now_ns,
    ) {
        Ok(history) => history,
        Err(reason) => {
            files.push(file(
                "lake_d1",
                "data/lake/canonical",
                SourceStatus::Unreadable,
                Some(reason.clone()),
            ));
            return Ok((head("NOT_READY", "HISTORY_UNREADABLE", reason), files));
        }
    };
    files.push(file(
        "shadow_config",
        &history.config,
        SourceStatus::Ok,
        None,
    ));
    let lanes = history.on_basis(instrument, market, now_ns);
    files.extend(lanes.file(&history.lake_root));
    // The runner's own candidates on the instrument (`ui.runtime_instrument.v1`
    // through the same read-only reader), every scenario package's.
    let ids: Vec<&str> = scenario_packages(&set)
        .iter()
        .map(|package| package.0)
        .collect();
    let inst = super::analysis::Instrument {
        market: market.code(),
        symbol: instrument.to_string(),
    };
    let now_us = now_ns.div_euclid(1_000);
    let runner = match super::analysis::bot::read_detailed(config, names, &inst, now_us, None) {
        Ok(read) => {
            files.extend(read.files);
            RunnerView::from_read(&read.data, &read.grades, &ids)
        }
        Err(_) => RunnerView::unavailable(
            "UNREADABLE",
            "러너 상태 DB 를 읽지 못함 — 러너 후보 시나리오를 확인하지 못함".to_string(),
        ),
    };
    let mut data = answer_over(
        &identity,
        &set,
        market,
        &lanes.d1,
        &lanes.w1,
        history.calendar.as_ref(),
        now_ns,
        Some(&runner),
    );
    lanes.annotate(&mut data);
    Ok((data, files))
}

/// `ui.scenario_request.v1` `data` over bars already read (module doc,
/// "Setup packages"): when the runner holds an open candidate with a
/// scenario on the instrument (any scenario package of `set` — `runner`),
/// that scenario as the runner recorded it (`verdict.code` =
/// [`RUNNER_SCENARIO`]) beside the daily facts of its package's evaluation;
/// else a package whose scenario the desk recomputes, evaluated on `d1`/`w1`
/// ([`evaluate`]); else no scenario, and why — from the runner's facts.
/// `runner_scenarios` lists every open candidate of the scenario packages;
/// `package.scenario_packages` every package considered. The route and
/// `ui.instrument_outlook.v1` both answer through here, so the two never
/// differ for the same bars and runner facts. `runner = None`: the runner was
/// not read (the outlook), and the answer says so.
#[allow(clippy::too_many_arguments)]
pub(super) fn answer_over(
    identity: &serde_json::Map<String, Value>,
    set: &ActiveSet,
    market: MarketId,
    d1: &[Bar],
    w1: &[Bar],
    calendar: &dyn MarketCalendar,
    now_ns: i64,
    runner: Option<&RunnerView>,
) -> Value {
    let packages = scenario_packages(set);
    let candidate = runner.and_then(RunnerView::strategy_id);
    let Some((selection, (strategy_id, ir, rule, state))) = select_package(&packages, candidate)
    else {
        let mut head = identity.clone();
        head.insert("status".into(), json!("NOT_READY"));
        head.insert(
            "verdict".into(),
            json!({"code": "NO_SCENARIO_PACKAGE",
                   "reason": "활성 패키지 중 발견 규칙과 시나리오 생산자를 둘 다 가진 것이 없음"}),
        );
        return Value::Object(head);
    };
    let mut data = evaluate(&Evaluation {
        market,
        ir,
        d1,
        w1,
        calendar,
        now_ns,
    });
    let last = d1.last().map(Bar::close);
    // A setup package's scenario is the runner's record or none: its blank scenario says why
    // from the runner's facts, never the request evaluation's step.
    match runner {
        Some(view) if view.scenario().is_some() => {
            if let Some(row) = &view.candidate {
                project_runner_scenario(&mut data, row, ir, last, now_ns);
            }
        }
        Some(view) if !recomputes(ir) => {
            let (status, code, reason) = view.absent();
            data["scenario_blank_reason"] = runner_absent_blank(code, &reason);
            data["status"] = json!(status);
            data["verdict"] = json!({"code": code, "reason": reason});
        }
        None if !recomputes(ir) => {
            let reason = format!(
                "{} — 이 답은 러너 후보 기록을 읽지 않음(종목 계획·시나리오 보기가 러너 시나리오를 보인다)",
                not_recomputed_reason(ir)
            );
            data["scenario_blank_reason"] = blank::not_applicable(reason.clone());
            data["status"] = json!("NO_SCENARIO");
            data["verdict"] = json!({"code": SCENARIO_NOT_RECOMPUTED, "reason": reason});
        }
        _ => {}
    }
    // The 1R rate on the runner candidate's pair when the package is the candidate's (the
    // setup-type policy's base is per pair; the request evaluation knows none).
    if selection == SELECTED_BY_RUNNER
        && let Some(scope) = runner.and_then(super::symbol_plan::candidate_scope)
        && data["sizing"].is_object()
    {
        set_risk_rate(&mut data["sizing"], ir, Some(scope), market);
    }
    if let Value::Object(map) = &mut data {
        for (key, value) in identity {
            map.insert(key.clone(), value.clone());
        }
        let mut package = package_value(set, strategy_id, ir, rule, state, packages.len() - 1);
        package["selection"] = json!(selection);
        package["pinned_version"] = runner
            .filter(|_| selection == SELECTED_BY_RUNNER)
            .and_then(RunnerView::pinned_version)
            .map_or(Value::Null, |version| json!(version));
        if package["pinned_version"].is_null() {
            package["pinned_version_blank_reason"] = match runner {
                None => blank::not_applicable(
                    "이 답은 러너 후보 기록을 읽지 않음 — 후보가 고정한 판본 없음",
                ),
                Some(view) if view.status != "READY" => blank::unjudgeable(
                    format!("러너 원천을 읽지 못함 — {}", view.absent().2),
                    "러너 상태 DB(runtime.sqlite)",
                    "읽지 못함",
                ),
                Some(view) if view.candidate.is_none() => {
                    blank::not_applicable(format!("{} — 후보가 고정한 판본 없음", view.absent().2))
                }
                Some(_) if selection != SELECTED_BY_RUNNER => blank::not_applicable(format!(
                    "러너 후보가 이 패키지({strategy_id})의 것이 아님(선택 {selection}) — 후보가 고정한 판본 없음"
                )),
                Some(_) => blank::unjudgeable(
                    "러너 후보 행에 strategy_version 값이 없음",
                    "러너 후보 행 strategy_version",
                    "값 없음",
                ),
            };
        }
        package["scenario_packages"] = packages_value(&packages);
        map.insert("package".into(), package);
        map.insert(
            "runner_scenarios".into(),
            runner.map_or_else(
                || {
                    json!({"source": "RUNTIME", "status": "NOT_READ", "blank_reason": "이 답은 러너 후보 기록을 읽지 않음",
                           "candidate_id": null, "candidates": null,
                           "candidate_id_blank_reason": blank::not_applicable("이 답(종목 전망)은 러너 후보 기록을 읽지 않음 — 후보 id 없음"),
                           "candidates_blank_reason": blank::not_applicable("이 답(종목 전망)은 러너 후보 기록을 읽지 않음 — 후보 목록 없음"),
                           "verdict": {"status": "NOT_READY", "code": "RUNNER_NOT_READ", "reason": "이 답은 러너 후보 기록을 읽지 않음"}})
                },
                |view| view.block(now_ns),
            ),
        );
    }
    data
}

/// Why a setup package's scenario is blank when the runner holds none ([`RunnerView::absent`]):
/// the runner's source unread (`RUNNER_NOT_READY`), candidates still observing
/// (`RUNNER_OBSERVING`, no scenario yet), or none to show (outside its universe, the last one
/// closed, never one).
fn runner_absent_blank(code: &str, reason: &str) -> Value {
    let text = format!("{reason} — 셋업 패키지의 시나리오는 러너 후보 기록뿐({code})");
    match code {
        RUNNER_NOT_READY => blank::unjudgeable(text, "러너 상태 DB(runtime.sqlite)", "읽지 못함"),
        RUNNER_OBSERVING => blank::not_ready(text, None, None, ""),
        _ => blank::not_applicable(text),
    }
}

/// Replaces `data`'s request-time scenario by the runner's: `row` is the
/// runner's open candidate (`runtime::candidate_row`) whose scenario the
/// answer shows — E (`entry`), X (`structure_floor` → `floor`), H (`stop`),
/// target, expiry as the runner froze them; `entry_distance_bp`,
/// `risk_per_share` and `stop_width_bp` are arithmetic on those and the
/// latest completed close. Nothing the runner did not record is filled in.
fn project_runner_scenario(
    data: &mut Value,
    row: &Value,
    ir: &NormalizedStrategyIr,
    last: Option<Fixed>,
    now_ns: i64,
) {
    let s = &row["scenario"];
    let scale = last.map_or(0, |close| close.scale());
    let price = |key: &str| {
        s[key]
            .as_str()
            .and_then(|text| super::symbol_plan::parse_price(text, scale))
    };
    let entry = price("entry");
    let stop = price("stop");
    let risk = entry
        .zip(stop)
        .and_then(|(entry, stop)| Fixed::new(entry.raw() - stop.raw(), entry.scale()).ok());
    let expired = super::symbol_plan::rfc3339_ns(&s["expiry_at"]).map(|ns| ns <= now_ns);
    let state = match (expired, entry, last) {
        (Some(true), _, _) => json!("EXPIRED"),
        (_, Some(entry), Some(last)) if last.raw() >= entry.raw() => json!("AT_OR_ABOVE_TRIGGER"),
        (_, Some(_), Some(_)) => json!("BELOW_TRIGGER"),
        _ => Value::Null,
    };
    let invalidation_model = ScenarioFactory::of(ir)
        .is_ok_and(ScenarioFactory::is_invalidation_model)
        || !s["structure_floor"].is_null();
    let mut scenario = json!({
        "kind": RUNNER_SCENARIO,
        "source": "RUNNER_CANDIDATE",
        "candidate_id": row["candidate_id"].clone(),
        "strategy_id": row["strategy_id"].clone(),
        "strategy_version": row["strategy_version"].clone(),
        "structural_scope": row["structural_scope"].clone(),
        "candidate_state": row["state"].clone(),
        "entry_state": row["entry_state"].clone(),
        "last_why_not": row["last_why_not"].clone(),
        "scenario_id": s["scenario_id"].clone(),
        "scenario_revision": s["revision"].clone(),
        "wait_label": s["wait_label"].clone(),
        "entry": s["entry"].clone(),
        "entry_basis": "RUNNER_ENTRY",
        "entry_distance_bp": match (entry, last) {
            (Some(entry), Some(last)) => json!(bp(entry, last, last)),
            _ => Value::Null,
        },
        "stop": s["stop"].clone(),
        "stop_basis": if invalidation_model { "HARD_STOP" } else { "RUNNER_STOP" },
        "floor": s["structure_floor"].clone(),
        "floor_source": if s["structure_floor"].is_null() { Value::Null } else { json!("RUNNER_STRUCTURE_FLOOR") },
        "support_zone_sources": [],
        "atr_floor_widened": null,
        "target": s["target"].clone(),
        "target_rule": if s["target"].is_null() { "TRAIL" } else { "PRICE" },
        "take_profit": {"tp1": null, "tp2": null, "basis": null},
        "risk_per_share": risk.map(px),
        "stop_width_bp": match (entry, stop) {
            (Some(entry), Some(stop)) => json!(bp(entry, stop, entry)),
            _ => Value::Null,
        },
        "atr_14": null,
        "expiry_at": s["expiry_at"].clone(),
        "expiry_basis": "RUNNER_CANDIDATE_EXPIRY",
        "expired": expired,
        "state": state,
        "invalidation": s["invalidation"].clone(),
    });
    // The runner row's own reasons first (`runtime::candidate_row` writes one beside every null
    // of the row and of its scenario), then what this projection adds.
    let tp_why = take_profit_blank(&stock_strategy::position_policy_params(ir), || {
        blank::not_applicable(
            "러너 후보 기록은 R 배수 익절가를 싣지 않음 — 시나리오 좌표는 진입·손절·구조선·목표·만료뿐",
        )
    });
    if let Some(take_profit) = scenario.get_mut("take_profit") {
        blank::reason_nulls(take_profit, |_key: &str| tp_why.clone());
    }
    let unparsed = |key: &str| {
        blank::unjudgeable(
            format!(
                "러너 시나리오의 {key} 값 {} 을 마지막 종가 자릿수({scale})의 가격으로 읽지 못함",
                s[key]
            ),
            "runtime.sqlite candidate_record scenario",
            "자릿수 불일치",
        )
    };
    blank::reason_nulls(&mut scenario, |key: &str| {
        let own = match key {
            "candidate_state" => row_reason(row, "state"),
            "scenario_revision" => row_reason(s, "revision"),
            "floor" | "floor_source" => row_reason(s, "structure_floor"),
            "expired" => row_reason(s, "expiry_at"),
            "scenario_id" | "wait_label" | "entry" | "stop" | "target" | "expiry_at"
            | "invalidation" => row_reason(s, key),
            "candidate_id" | "strategy_id" | "strategy_version" | "structural_scope"
            | "entry_state" | "last_why_not" => row_reason(row, key),
            _ => None,
        };
        if let Some(why) = own {
            return why;
        }
        match key {
            "last_why_not" => blank::not_applicable("진입을 거절한 기록 없음"),
            "target" => {
                blank::not_applicable("러너 시나리오에 고정 목표가 없음 — 추적(TRAIL) 청산")
            }
            "floor" | "floor_source" => blank::not_applicable(
                "러너 시나리오가 구조 무효선 X(structure_floor)를 얼리지 않음",
            ),
            "atr_floor_widened" => blank::not_applicable(
                "러너 후보 기록은 ATR 하한 확대 여부를 싣지 않음 — 요청 때 계산한 시나리오의 근거에만 있음",
            ),
            "atr_14" => blank::not_applicable(
                "러너 후보 기록은 시나리오를 만든 때의 ATR 을 싣지 않음 — 일봉 ATR 은 levels.atr_14",
            ),
            "entry_distance_bp" | "state" if last.is_none() => blank::unjudgeable(
                "완료 일봉이 없어 마지막 종가 없음 — 진입선까지 거리·트리거 대비 상태를 재지 않음",
                "lake 완료 일봉",
                "없음",
            ),
            "entry_distance_bp" | "risk_per_share" | "stop_width_bp" | "state"
                if entry.is_none() =>
            {
                unparsed("entry")
            }
            "risk_per_share" | "stop_width_bp" if s["stop"].is_null() => {
                blank::not_applicable("러너 시나리오에 손절가가 없음 — 1주 위험·손절 폭 없음")
            }
            "risk_per_share" | "stop_width_bp" if stop.is_none() => unparsed("stop"),
            "entry_distance_bp" => match (entry, last) {
                (Some(entry), Some(last)) => bp_blank(entry, last, last),
                _ => missing_value(key, "러너 후보 시나리오"),
            },
            "stop_width_bp" => match (entry, stop) {
                (Some(entry), Some(stop)) => bp_blank(entry, stop, entry),
                _ => missing_value(key, "러너 후보 시나리오"),
            },
            "risk_per_share" => blank::unjudgeable(
                "진입가 − 손절가를 가격으로 쓰지 못함(자릿수·범위)",
                "러너 시나리오 entry·stop",
                "변환 실패",
            ),
            "expired" => blank::unjudgeable(
                format!(
                    "러너 시나리오 만료 시각 {} 을 RFC 3339 로 읽지 못함",
                    s["expiry_at"]
                ),
                "runtime.sqlite candidate_record scenario expiry_at",
                "형식 오류",
            ),
            _ => missing_value(key, "러너 후보 시나리오"),
        }
    });
    data["scenario"] = scenario;
    if let Some(map) = data.as_object_mut() {
        // The request evaluation's reason for its own blank scenario no longer applies.
        map.remove("scenario_blank_reason");
    }
    if expired == Some(true) {
        data["status"] = json!("NO_SCENARIO");
        data["verdict"] = json!({"code": "HORIZON_EXPIRED",
            "reason": "러너 후보 시나리오의 유효기간이 지남 — 러너는 이 후보를 닫는다"});
    } else {
        data["status"] = json!("SCENARIO");
        data["verdict"] = json!({"code": RUNNER_SCENARIO, "reason": format!(
            "러너 후보 {}({} {}{})의 시나리오 — 러너 기록 그대로(요청 때 다시 계산하지 않음)",
            row["candidate_id"].as_str().unwrap_or("—"),
            row["strategy_id"].as_str().unwrap_or("—"),
            row["strategy_version"].as_str().unwrap_or("—"),
            row["structural_scope"].as_str().map_or(String::new(), |scope| format!(", 셋업 쌍 {scope}")),
        )});
    }
    // The request-time gates and detection belong to the recomputation; the
    // runner's scenario is not judged by them here.
    data["gates"] = json!([]);
}

/// What every answer about one instrument states first: who it is, that
/// nothing was changed, and whether the runner watches it.
pub(super) fn identity(
    config: &RuntimeConfig,
    names: &super::briefing::NameIndex,
    market: MarketId,
    instrument: &str,
) -> serde_json::Map<String, Value> {
    let (name, name_blank_reason) = match names.resolve(Some(market.code()), instrument) {
        Ok((name, _)) => (Value::String(name), Value::Null),
        Err(reason) => (Value::Null, Value::String(reason)),
    };
    let universe = InstrumentMap::load_cached(&config.shadow_configs);
    let (tracked, tracked_reason) = if config.shadow_configs.is_empty() {
        (
            Value::Null,
            Value::String("배포 설정 미지정 — 러너 유니버스를 읽을 곳이 없음".into()),
        )
    } else if universe.ids_of(market.code(), instrument).is_empty() {
        (
            Value::Bool(false),
            Value::String("러너 유니버스 밖 종목 — 러너는 이 종목을 보지 않음(아래 계산은 같은 규칙의 분석용)".into()),
        )
    } else {
        (Value::Bool(true), Value::Null)
    };
    let Value::Object(map) = json!({
        "market": market.code(),
        "instrument": instrument,
        "name": name,
        "name_blank_reason": name_blank_reason,
        "read_only": read_only(),
        "runner": {"tracked": tracked, "tracked_blank_reason": tracked_reason},
    }) else {
        unreachable!("an object literal")
    };
    map
}

/// `package` of an answer: the scenario package evaluated.
pub(super) fn package_value(
    set: &ActiveSet,
    strategy_id: &str,
    ir: &NormalizedStrategyIr,
    rule: DiscoveryRule,
    state: RuntimeState,
    others: usize,
) -> Value {
    let mut value = json!({
        "strategy_id": strategy_id,
        "version": ir.identity.version,
        "runtime_state": runtime_state_code(state),
        "active_revision": set.revision,
        "discovery_rule": rule.id(),
        "scenario_factory": ScenarioFactory::of(ir).map(ScenarioFactory::pin).ok(),
        "others": others,
    });
    blank::reason_nulls(&mut value, |key: &str| factory_blank(key, ir));
    value
}

pub(super) fn file(
    name: &'static str,
    path: &str,
    status: SourceStatus,
    reason: Option<String>,
) -> SourceFile {
    SourceFile {
        name,
        path: path.to_string(),
        mtime: None,
        status,
        blank_reason: reason,
    }
}

/// What this answer did not do — stated on every answer, so no reader takes
/// the evaluation for a bot decision.
pub(super) fn read_only() -> Value {
    json!({
        "analysis_only": true,
        "bot_candidate": false,
        "orders": false,
        "reservations": false,
        "runner_state_changed": false,
        "note": "분석용 계산 — 봇 후보 등록·주문·예약·러너 상태 변경 없음",
    })
}

// ── the evaluation ───────────────────────────────────────────────────────────

/// Everything [`evaluate`] reads: one package, one instrument's completed
/// bars as the runner's bar store holds them, the market's calendar, now.
pub struct Evaluation<'a> {
    pub market: MarketId,
    pub ir: &'a NormalizedStrategyIr,
    /// Completed daily bars, oldest first (the store's lane).
    pub d1: &'a [Bar],
    /// Completed weekly bars, oldest first (the store's lane; the latest
    /// day's own week is cut here, as the runner cuts it).
    pub w1: &'a [Bar],
    pub calendar: &'a dyn MarketCalendar,
    pub now_ns: i64,
}

pub(super) fn px(price: Fixed) -> String {
    decimal(price.raw(), i64::from(price.scale()))
}

pub(super) fn at(ns: i64) -> Value {
    rfc3339_micros(ns.div_euclid(1_000)).map_or(Value::Null, Value::String)
}

pub(super) fn local_date_text(market: MarketId, ns: i64) -> String {
    local_datetime(ns, market_tz(market))
        .format("%Y-%m-%d")
        .to_string()
}

/// `(a − b) / base` in basis points, rounded toward zero; `None` for a
/// non-positive base or mixed scales.
pub(super) fn bp(a: Fixed, b: Fixed, base: Fixed) -> Option<i64> {
    if a.scale() != b.scale() || base.scale() != a.scale() || base.raw() <= 0 {
        return None;
    }
    let diff = i128::from(a.raw()) - i128::from(b.raw());
    i64::try_from(diff * 10_000 / i128::from(base.raw())).ok()
}

fn gap(field: &str, reason: &str) -> Value {
    json!({"field": field, "reason": reason})
}

/// `FEATURE.atr_14` of `d1` as the runner publishes it (`wilder_atr` through
/// `fixed_from_stat` — the fact value) and reads it back as a statistic on
/// the prices' scale. `None` without enough bars.
pub(super) fn feature_atr(d1: &[Bar]) -> Option<(Fixed, AtrValue)> {
    let scale = d1.last()?.close().scale();
    let value = match wilder_atr(d1, ATR_PERIOD) {
        Ok(Some(atr)) => fixed_from_stat(atr.stat()).ok()?,
        _ => return None,
    };
    let atr = AtrValue::new(to_f64(value), scale).ok()?;
    Some((value, atr))
}

// ── SB-52: why a value is blank ─────────────────────────────────────────────
//
// Every builder of this module puts `<field>_blank_reason` beside each null it writes, from the
// step and the state that left it blank: the kernels' warm-ups, the detection, the factory's
// refusal, the package's declarations, the runner's record. `levels.key` carries sentences (the
// desk reads that map as a map of strings).

/// A cell `source` left blank with no cause named for it — the defensive line: names the source
/// and the field.
fn missing_value(key: &str, source: &str) -> Value {
    blank::unjudgeable(
        format!("{source} 의 {key} 값이 비어 있음"),
        source,
        "값 없음",
    )
}

/// An instant the record holds that RFC 3339 cannot write ([`at`]).
fn instant_blank(source: &str) -> Value {
    blank::unjudgeable(
        "기록된 시각(ns)이 RFC 3339 로 쓸 수 있는 범위 밖",
        source,
        "범위 밖",
    )
}

/// The reason the runner's row gave for its blank `key` (`runtime::candidate_row` writes one
/// beside every null of the row and of its scenario), when it gave one.
fn row_reason(row: &Value, key: &str) -> Option<Value> {
    row.get(format!("{key}_blank_reason").as_str())
        .filter(|why| !why.is_null())
        .cloned()
}

/// Why [`bp`] gave none for `(a − b) / base`: the prices are on different scales, the base is
/// not positive, or the ratio leaves `i64`.
fn bp_blank(a: Fixed, b: Fixed, base: Fixed) -> Value {
    let source = "가격 bp 거리";
    if a.scale() != b.scale() || base.scale() != a.scale() {
        blank::unjudgeable(
            format!(
                "가격 자릿수(scale)가 서로 다름({}·{}·{}) — bp 거리를 재지 않음",
                a.scale(),
                b.scale(),
                base.scale()
            ),
            source,
            "자릿수 불일치",
        )
    } else if base.raw() <= 0 {
        blank::unjudgeable(
            "기준 가격이 0 이하 — bp 거리를 재지 않음",
            source,
            "기준 0 이하",
        )
    } else {
        blank::unjudgeable("bp 거리가 정수 범위(i64)를 넘음", source, "범위 밖")
    }
}

/// Why [`feature_atr`] gives none for `d1` — `then` says what that leaves out: fewer than
/// `ATR_PERIOD + 1` completed bars (`wilder_atr`'s warm-up), a smoothed ATR that is not positive
/// (every true range zero), or a refusal on the way (the kernel, the fact's round trip).
fn atr_blank(d1: &[Bar], then: &str) -> Value {
    let need = ATR_PERIOD + 1;
    if d1.len() < need {
        return blank::not_ready(
            format!(
                "완료 일봉 {}개 — ATR({ATR_PERIOD})은 {need}개부터 잰다 — {then}",
                d1.len()
            ),
            u64::try_from(d1.len()).ok(),
            u64::try_from(need).ok(),
            "일봉",
        );
    }
    let source = "FEATURE.atr_14 (wilder_atr)";
    match wilder_atr(d1, ATR_PERIOD) {
        Ok(None) => blank::unjudgeable(
            format!("ATR({ATR_PERIOD})이 0 — 일봉 고저 폭(true range)이 모두 0 — {then}"),
            source,
            "0 이하",
        ),
        Err(error) => blank::error(
            format!("ATR 커널 거부: {error} — {then}"),
            source,
            &error.to_string(),
            None,
        ),
        Ok(Some(atr)) => {
            let scale = d1.last().map_or(0, |bar| bar.close().scale());
            let read_back = fixed_from_stat(atr.stat())
                .map_err(|error| error.to_string())
                .and_then(|value| {
                    AtrValue::new(to_f64(value), scale)
                        .map(|_| ())
                        .map_err(|error| error.to_string())
                });
            match read_back {
                Err(message) => blank::error(
                    format!("ATR 사실 값의 왕복 변환 실패: {message} — {then}"),
                    "FEATURE.atr_14 (fixed_from_stat · AtrValue::new)",
                    &message,
                    None,
                ),
                Ok(()) => missing_value("atr_14", "FEATURE.atr_14"),
            }
        }
    }
}

/// Why the levels of the latest day's week are blank: the calendar does not place every day of
/// that week (`discovery::weeks_before` = `None`), so no completed week is cut there — `then` says
/// what that leaves out.
fn calendar_week_blank(market: MarketId, latest: &Bar, then: &str) -> Value {
    blank::unjudgeable(
        format!(
            "거래일 달력이 마지막 일봉({})이 든 주의 날 중 개장 여부를 싣지 않은 날이 있음 — {then}",
            local_date_text(market, latest.ts_ns())
        ),
        "거래일 달력(배포 calendar)",
        "주의 날 없음",
    )
}

/// Why the scenario is blank when the factory refused (`factory.rs` "Refusals"): a gate or a
/// structure rule that leaves no scenario (`NOT_APPLICABLE`), a kernel refusal (`ERROR`), else an
/// input the factory cannot build from (`UNJUDGEABLE`, the refusal code its quality).
fn refusal_blank(refusal: &FactoryRefusal) -> Value {
    let text = format!(
        "{} — 시나리오를 만들지 않음({})",
        refusal_reason(refusal),
        refusal.code()
    );
    match refusal {
        FactoryRefusal::StaleBreakout { .. }
        | FactoryRefusal::EntryUnreachable { .. }
        | FactoryRefusal::NoInvalidationStructure { .. }
        | FactoryRefusal::StopTooWide { .. } => blank::not_applicable(text),
        FactoryRefusal::Kernel(error) => blank::error(
            text,
            "stock_strategy::lifecycle 시나리오 생산자",
            &error.to_string(),
            None,
        ),
        _ => blank::unjudgeable(
            text,
            "돌파 시나리오 생산자 입력(swing_scenario_at)",
            refusal.code(),
        ),
    }
}

/// Why the R take-profit prices (`take_profit`) are blank under the package's position policy
/// `params`: a policy with no fixed R take-profit (the structural ladder, accumulation), a policy
/// that cannot be read, or — on the swing grid — `swing()`, why this scenario has none.
fn take_profit_blank(
    params: &Result<PositionPolicyParams, stock_strategy::CompileError>,
    swing: impl FnOnce() -> Value,
) -> Value {
    match params {
        Ok(PositionPolicyParams::Swing(_)) => swing(),
        Ok(ladder @ PositionPolicyParams::Ladder(_)) => blank::not_applicable(format!(
            "사다리 정책({}) — 고정 익절(R 배수) 없음, 구조 손절선 사다리(STRATEGY §7)",
            ladder.grammar().code()
        )),
        Ok(PositionPolicyParams::Accumulate(_)) => {
            blank::not_applicable("누적 매수 정책(ACCUMULATE) — 익절 규칙 없음")
        }
        Err(error) => blank::error(
            format!("포지션 정책을 읽을 수 없음 — {error}"),
            "패키지 IR position_policy",
            &error.to_string(),
            None,
        ),
    }
}

/// Ends the evaluation at a step that stopped it: each top-level block the step left null
/// (`detection`, `levels`, `scenario`) gets `why(block)` beside it, then the gaps.
fn stopped(mut out: Value, gaps: Vec<Value>, why: impl Fn(&str) -> Value) -> Value {
    blank::reason_nulls(&mut out, why);
    out["gaps"] = Value::Array(gaps);
    out
}

/// The request-time scenario (module doc). Pure: the same inputs give the
/// same answer.
pub fn evaluate(e: &Evaluation<'_>) -> Value {
    let market = e.market;
    let ir = e.ir;
    let gaps = vec![
        gap(
            "last_price",
            "러너는 마지막 확정 15분봉 종가(진입 판정 TF)로 돌파 신선도·도달 가능성을 잰다 — 여기는 저장된 분봉이 없어 마지막 완료 일봉 종가로 쟀다",
        ),
        gap(
            "family",
            "Family(F02 돌파 지속) 판정은 최신 확정 60분봉 종가가 돌파 레벨 위인지로 한다 — 저장된 60분봉이 없어 판정하지 않음",
        ),
        gap(
            "session_activity",
            "무장·발화 조건의 장중 RVOL·누적 거래대금은 러너의 장중 봉에서만 잰다 — 이 계산에는 없음(다음 확인 사항으로만 적음)",
        ),
    ];
    let last_bar = e.d1.last();
    let mut basis = json!({
        "bars": "LAKE_COMPLETED_D1",
        "d1_count": e.d1.len(),
        "w1_count": e.w1.len(),
        "last_trade_date": last_bar.map(|bar| local_date_text(market, bar.ts_ns())),
        "last_close": last_bar.map(|bar| px(bar.close())),
        "last_price_basis": "D1_CLOSE",
        "runner_last_price_basis": format!("{}_CLOSE", ir.entry.trigger_tf.code()),
        "evaluated_at": at(e.now_ns),
    });
    blank::reason_nulls(&mut basis, |key: &str| match key {
        "last_trade_date" | "last_close" => blank::not_ready(
            "lake 에 이 종목의 완료 일봉이 없음 — 마지막 거래일·종가 없음",
            Some(0),
            Some(1),
            "일봉",
        ),
        "evaluated_at" => instant_blank("요청 시각(now)"),
        _ => missing_value(key, "요청 평가 basis"),
    });
    let mut out = json!({
        "basis": basis,
        "status": "NOT_READY",
        "verdict": {"code": null, "reason": null},
        "detection": null,
        "detectors": [],
        "scenario": null,
        "gates": [],
        "levels": null,
        "entry_rules": entry_rules(ir),
        "exits": exits(ir, market),
        "sizing": sizing(ir, market),
        "gaps": [],
    });
    let set_verdict = |out: &mut Value, status: &str, code: &str, reason: String| {
        out["status"] = json!(status);
        out["verdict"] = json!({"code": code, "reason": reason});
    };
    let Some(latest) = last_bar else {
        set_verdict(
            &mut out,
            "NOT_READY",
            "NO_BARS",
            "lake 에 이 종목의 완료 일봉이 없음".into(),
        );
        let why = blank::not_ready(
            "lake 에 이 종목의 완료 일봉이 없음 — 돌파 검출·레벨·시나리오를 계산하지 않음",
            Some(0),
            u64::try_from(BREAKOUT_WARMUP).ok(),
            "일봉",
        );
        return stopped(out, gaps, |_key: &str| why.clone());
    };
    out["detectors"] = detectors(e.d1);
    if e.d1.len() < BREAKOUT_WARMUP {
        set_verdict(
            &mut out,
            "NOT_READY",
            "INSUFFICIENT_HISTORY",
            format!(
                "완료 일봉 {}개 — 돌파 검출은 최소 {BREAKOUT_WARMUP}개가 있어야 판정(러너도 그 전에는 돌파 사실을 내지 않음)",
                e.d1.len()
            ),
        );
        let why = blank::not_ready(
            format!(
                "완료 일봉 {}개 — 돌파 검출은 {BREAKOUT_WARMUP}개부터 판정하고 레벨·시나리오는 그 뒤에 계산",
                e.d1.len()
            ),
            u64::try_from(e.d1.len()).ok(),
            u64::try_from(BREAKOUT_WARMUP).ok(),
            "일봉",
        );
        return stopped(out, gaps, |_key: &str| why.clone());
    }
    let breakout = match lane_breakout(e.d1, e.calendar) {
        Ok(breakout) => breakout,
        Err(error) => {
            set_verdict(
                &mut out,
                "NOT_READY",
                "KERNEL_REFUSED",
                format!("돌파 검출 커널 거부 — {error}"),
            );
            let why = blank::error(
                format!("돌파 검출 커널 거부 — {error} — 검출·레벨·시나리오를 계산하지 않음"),
                "derive::lane_breakout (STRUCTURE.BREAKOUT)",
                &error.to_string(),
                None,
            );
            return stopped(out, gaps, |_key: &str| why.clone());
        }
    };
    // `FEATURE.atr_14` as the runner publishes and reads it.
    let atr = feature_atr(e.d1).map(|(_, atr)| atr);
    let calendar = e.calendar;
    let weeks = weeks_before(e.w1, latest, calendar, market);
    let level_detections: Vec<Detection> = match &breakout.live {
        Some(live) => vec![Detection {
            detector: live.detector,
            breakout_level: live.level,
            base_low: live.base_low,
            bar_index: e.d1.len() - 1,
            bar_ts_ns: latest.ts_ns(),
        }],
        None => breakout.today.clone(),
    };
    let level_inputs = KeyLevelInputs {
        d1: e.d1,
        w1: weeks.unwrap_or_default(),
        price: latest.close(),
        atr,
        detections: &level_detections,
    };
    let key_levels = match weeks {
        Some(_) => build_key_levels(&level_inputs, None).map_err(|error| {
            blank::error(
                format!("레벨 커널 거부 — {error}"),
                "stock_data::structure::key_levels::build_key_levels",
                &error.to_string(),
                None,
            )
        }),
        None => Err(calendar_week_blank(
            market,
            latest,
            "주봉을 묶지 못해 핵심 레벨을 만들지 않음",
        )),
    };
    out["levels"] = levels(key_levels.as_ref(), &level_inputs, market);
    // A setup package's scenario is the runner's record or none (module doc,
    // "Setup packages"): the daily facts above stay — they are the bars' —
    // and no breakout scenario is built in its name.
    let recompute = recomputes(ir);
    let not_recomputed = |out: &mut Value| {
        set_verdict(
            out,
            "NO_SCENARIO",
            SCENARIO_NOT_RECOMPUTED,
            not_recomputed_reason(ir),
        );
        out["sizing"] = setup_sizing(ir, market);
    };
    let no_detection = || {
        blank::not_applicable(format!(
            "최근 {LIVE_WINDOW}거래일 안에 52주 신고가 돌파·박스 돌파 검출이 없음 — 두 검출기의 마지막 일봉 조건은 detectors"
        ))
    };
    let Some(live) = breakout.live else {
        if !recompute {
            not_recomputed(&mut out);
            let scenario = blank::not_applicable(not_recomputed_reason(ir));
            return stopped(out, gaps, |key: &str| match key {
                "scenario" => scenario.clone(),
                _ => no_detection(),
            });
        }
        set_verdict(
            &mut out,
            "NO_SCENARIO",
            "NO_LIVE_DETECTION",
            format!(
                "최근 {LIVE_WINDOW}거래일 안에 52주 신고가 돌파·박스 돌파 검출이 없음 — S04 는 검출이 있어야 후보가 되고 시나리오를 만든다(두 검출기가 마지막 일봉에서 어느 조건에 미달했는지 함께 싣는다)"
            ),
        );
        return stopped(out, gaps, |key: &str| match key {
            "scenario" => blank::not_applicable(
                "돌파 검출이 없어 S04 시나리오를 만들지 않음 — S04 는 검출이 있어야 후보가 된다",
            ),
            _ => no_detection(),
        });
    };
    let detected_date = local_date_text(market, live.detected_at_ns);
    let age = local_datetime(live.detected_at_ns, market_tz(market)).date_naive();
    let latest_date = local_datetime(latest.ts_ns(), market_tz(market)).date_naive();
    let age = trading_days_between(calendar, age, latest_date)
        .ok()
        .flatten();
    let mut detection = json!({
        "detector": live.detector.code(),
        "breakout_level": px(live.level),
        "base_low": live.base_low.map(px),
        "detected_at": at(live.detected_at_ns),
        "detected_date": detected_date,
        "age_trading_days": age,
        "live_window_trading_days": LIVE_WINDOW,
    });
    // The live detection merges the day's fired detectors (`derive.rs`): the lowest base low of
    // them, and only the box detector stamps one.
    blank::reason_nulls(&mut detection, |key: &str| match key {
        "base_low" => blank::not_applicable(
            "검출 날 발화한 검출기가 52주 신고가 돌파뿐 — 52주 검출은 베이스 저점을 내지 않음(박스 돌파만 박스 하단을 냄)",
        ),
        "detected_at" => instant_blank("STRUCTURE.BREAKOUT detected_at_ns"),
        "age_trading_days" => blank::unjudgeable(
            format!(
                "거래일 달력으로 검출일 {detected_date}부터 마지막 일봉 {latest_date}까지 거래일 수를 세지 못함"
            ),
            "거래일 달력(배포 calendar)",
            "구간의 날 없음",
        ),
        _ => missing_value(key, "요청 평가 돌파 검출"),
    });
    out["detection"] = detection;
    if !recompute {
        not_recomputed(&mut out);
        let why = blank::not_applicable(not_recomputed_reason(ir));
        return stopped(out, gaps, |_key: &str| why.clone());
    }
    let Some(atr) = atr else {
        set_verdict(
            &mut out,
            "NOT_READY",
            "ATR_UNAVAILABLE",
            format!(
                "ATR({ATR_PERIOD}) 을 잴 일봉이 부족 — 러너도 ATR 없이는 시나리오를 만들지 않고 기다린다"
            ),
        );
        let why = atr_blank(e.d1, "러너도 ATR 없이는 시나리오를 만들지 않고 기다린다");
        return stopped(out, gaps, |_key: &str| why.clone());
    };
    let Some(w1) = weeks else {
        set_verdict(
            &mut out,
            "NO_SCENARIO",
            "CALENDAR_UNKNOWN",
            "거래일 달력이 마지막 일봉이 든 주의 날 중 개장 여부를 싣지 않은 날이 있음 — 러너는 이 후보를 STRUCTURE_LOST 로 닫는다"
                .into(),
        );
        let why = calendar_week_blank(
            market,
            latest,
            "주봉을 묶지 못해 베이스 존을 판정하지 않음 — 러너는 이 후보를 STRUCTURE_LOST 로 닫는다",
        );
        return stopped(out, gaps, |_key: &str| why.clone());
    };
    let refused = |out: &mut Value, refusal: &FactoryRefusal| {
        let code = refusal.code();
        set_verdict(out, "NO_SCENARIO", code, refusal_reason(refusal));
    };
    let entry = match trigger_level(market, live.level) {
        Ok(entry) => entry,
        Err(refusal) => {
            refused(&mut out, &refusal);
            let why = refusal_blank(&refusal);
            return stopped(out, gaps, |_key: &str| why.clone());
        }
    };
    let last = latest.close();
    out["gates"] = gates(last, entry, atr);
    let detections = [Detection {
        detector: live.detector,
        breakout_level: live.level,
        base_low: live.base_low,
        bar_index: e.d1.len() - 1,
        bar_ts_ns: latest.ts_ns(),
    }];
    let composed = build_key_levels(
        &KeyLevelInputs {
            d1: e.d1,
            w1,
            price: last,
            atr: Some(atr),
            detections: &detections,
        },
        None,
    )
    .and_then(|kl| resolve_base_low(&kl, Some(entry), Some(atr), BASE_MAX_ATR));
    let resolution = match composed {
        Ok(resolution) => resolution,
        Err(error) => {
            set_verdict(
                &mut out,
                "NO_SCENARIO",
                "KERNEL_REFUSED",
                format!("레벨 커널 거부 — {error}"),
            );
            let why = blank::error(
                format!("레벨 커널 거부(진입선의 베이스 존 판정) — {error}"),
                "stock_data::structure::key_levels (build_key_levels · resolve_base_low)",
                &error.to_string(),
                None,
            );
            return stopped(out, gaps, |_key: &str| why.clone());
        }
    };
    let inputs = SwingInputs {
        market,
        last_price: last,
        breakout: BreakoutDetection {
            breakout_level: live.level,
            base_low: live.base_low,
            detector: live.detector.code().to_string(),
        },
        support_zone: SupportZone {
            anchor: entry,
            resolution,
        },
        atr_14: atr,
    };
    let scenario_id = format!("REQ:{}:{}", market.code(), live.detected_at_ns);
    // The factory the package pins: V1, or the §4-1 X/H model (stop = H,
    // floor = X).
    match swing_scenario_at(ir, scenario_id, live.detected_at_ns, &inputs, calendar) {
        Err(refusal) => {
            refused(&mut out, &refusal);
            out["scenario_blank_reason"] = refusal_blank(&refusal);
        }
        Ok(built) => {
            let facts = &built.facts;
            let provenance = &built.provenance;
            let stop = facts.stop_price;
            let risk = stop.map(|stop| Fixed::new(entry.raw() - stop.raw(), entry.scale()));
            let risk = risk.and_then(Result::ok);
            let expired = facts.expiry_at_ns <= e.now_ns;
            let params = stock_strategy::position_policy_params(ir);
            let take = |r_ppm: Option<u32>| -> Value {
                match (r_ppm, risk) {
                    (Some(r_ppm), Some(risk)) => {
                        let raw = i128::from(entry.raw())
                            + i128::from(risk.raw()) * i128::from(r_ppm) / 1_000_000;
                        i64::try_from(raw)
                            .ok()
                            .and_then(|raw| Fixed::new(raw, entry.scale()).ok())
                            .map_or(Value::Null, |price| Value::String(px(price)))
                    }
                    _ => Value::Null,
                }
            };
            let (tp1, tp2) = match &params {
                Ok(PositionPolicyParams::Swing(swing)) => {
                    (take(Some(swing.tp1_r_ppm())), take(Some(swing.tp2_r_ppm())))
                }
                _ => (Value::Null, Value::Null),
            };
            let tp_why = take_profit_blank(&params, || match risk {
                Some(_) => blank::unjudgeable(
                    "익절가 E + 1R × 배수가 가격 범위를 넘음",
                    "시나리오 진입가·1R",
                    "범위 밖",
                ),
                None if stop.is_none() => blank::not_applicable(
                    "손절가가 없어 1R 이 없음 — R 배수 익절가를 계산하지 않음",
                ),
                None => blank::unjudgeable(
                    "진입가 − 손절가(1R)를 가격으로 쓰지 못함 — R 배수 익절가를 계산하지 않음",
                    "시나리오 진입가·손절가",
                    "변환 실패",
                ),
            });
            let mut scenario = json!({
                "kind": "BREAKOUT_TRIGGER",
                "wait_label": ir.scenario.coordinates.wait_label,
                "entry": px(entry),
                "entry_basis": "TRIGGER_LEVEL",
                "entry_distance_bp": bp(entry, last, last),
                "stop": stop.map(px),
                "stop_basis": if provenance.factory.is_invalidation_model() { "HARD_STOP" } else { "BASE_LOW" },
                "floor": px(provenance.floor),
                "floor_source": provenance.floor_source.code(),
                "support_zone_sources": provenance.support_zone.split('+').filter(|s| !s.is_empty()).collect::<Vec<_>>(),
                "atr_floor_widened": provenance.atr_floor_widened,
                "target": facts.target_price.map(px),
                "target_rule": "TRAIL",
                "take_profit": {"tp1": tp1, "tp2": tp2, "basis": "ENTRY_PLUS_R"},
                "risk_per_share": risk.map(px),
                "stop_width_bp": stop.and_then(|stop| bp(entry, stop, entry)),
                "atr_14": format!("{}", atr.stat()),
                "expiry_at": at(facts.expiry_at_ns),
                "expiry_basis": "DETECTION_SESSION_END_PLUS_5_TRADING_DAYS",
                "expired": expired,
                "state": if expired { "EXPIRED" } else if last.raw() >= entry.raw() { "AT_OR_ABOVE_TRIGGER" } else { "BELOW_TRIGGER" },
            });
            if let Some(take_profit) = scenario.get_mut("take_profit") {
                blank::reason_nulls(take_profit, |_key: &str| tp_why.clone());
            }
            blank::reason_nulls(&mut scenario, |key: &str| match key {
                "stop" => blank::not_applicable(
                    "패키지 좌표에 손절(stop) 라벨이 없어 시나리오 생산자가 손절가를 내지 않음",
                ),
                "target" => blank::not_applicable(
                    "돌파 시나리오는 목표가 없음(target 라벨 NONE) — 추적 손절(TRAIL)로 청산",
                ),
                "risk_per_share" | "stop_width_bp" if stop.is_none() => {
                    blank::not_applicable("손절가가 없어 1주 위험·손절 폭 없음")
                }
                "risk_per_share" => blank::unjudgeable(
                    "진입가 − 손절가를 가격으로 쓰지 못함(자릿수·범위)",
                    "시나리오 진입가·손절가",
                    "변환 실패",
                ),
                "stop_width_bp" => stop.map_or_else(
                    || missing_value(key, "요청 평가 시나리오"),
                    |stop| bp_blank(entry, stop, entry),
                ),
                "entry_distance_bp" => bp_blank(entry, last, last),
                "expiry_at" => instant_blank("시나리오 만료 시각 expiry_at_ns"),
                _ => missing_value(key, "요청 평가 시나리오"),
            });
            out["scenario"] = scenario;
            if expired {
                set_verdict(
                    &mut out,
                    "NO_SCENARIO",
                    "HORIZON_EXPIRED",
                    "시나리오 좌표는 성립하지만 유효기간(검출 뒤 5거래일)이 지남 — 러너는 이 후보를 닫는다".into(),
                );
            } else {
                set_verdict(
                    &mut out,
                    "SCENARIO",
                    "SCENARIO_BUILT",
                    "S04 시나리오 좌표 성립".into(),
                );
            }
        }
    }
    out["gaps"] = Value::Array(gaps);
    out
}

/// `verdict.code`: the package's scenario is not recomputed on request (a
/// setup package, module doc "Setup packages") — the answer's scenario, if
/// any, is the runner's record.
pub const SCENARIO_NOT_RECOMPUTED: &str = "SCENARIO_NOT_RECOMPUTED";

/// Why `ir`'s scenario is not recomputed on request.
fn not_recomputed_reason(ir: &NormalizedStrategyIr) -> String {
    let pin = ScenarioFactory::of(ir).map_or_else(|_| "—".to_string(), ScenarioFactory::pin);
    format!(
        "{} {} 의 시나리오 생산자({pin})는 러너의 셋업 쌍(STRUCTURE.SETUPS)과 후보 기록으로 시나리오를 만든다 — 데스크는 요청 때 다시 계산하지 않고 러너 후보의 시나리오만 보인다",
        ir.identity.strategy_id, ir.identity.version
    )
}

/// The sizing block's 1R cells — `risk_budget_ref` (the policy id), `risk_budget_bp` (the rate
/// at grade B, whole bp) and the `risk_rate` evidence block — from the runner's own rate function
/// (`symbol_plan::risk_rate`, `plan::risk_rate_ppm`) for a candidate of `scope` (`None` = no
/// candidate pair), each `null` with the block's reason. Replaces what a previous pass set.
pub(super) fn set_risk_rate(
    sizing: &mut Value,
    ir: &NormalizedStrategyIr,
    scope: Option<&str>,
    market: MarketId,
) {
    let block =
        super::symbol_plan::risk_rate_json(&super::symbol_plan::risk_rate(ir, scope, market));
    let Value::Object(map) = sizing else {
        return;
    };
    for (cell, from) in [
        ("risk_budget_ref", "policy_id"),
        ("risk_budget_bp", "rate_bp"),
    ] {
        let value = block[from].clone();
        let reason = format!("{cell}_blank_reason");
        if value.is_null() {
            map.insert(reason, block[format!("{from}_blank_reason")].clone());
        } else {
            map.remove(&reason);
        }
        map.insert(cell.to_string(), value);
    }
    map.insert("risk_rate".to_string(), block);
}

/// `sizing` of a setup package: the 1R rate its risk policy gives ([`set_risk_rate`]) and the
/// width cap its scenario factory refuses on (`E − H` against `E`); the
/// order's price and the ladder's shares are the runner's setup ladder's, not
/// stated here.
fn setup_sizing(ir: &NormalizedStrategyIr, market: MarketId) -> Value {
    let params = stock_strategy::position_policy_params(ir);
    let cap_bp = params.as_ref().ok().and_then(|params| {
        params
            .invalidation_model()
            .map(|model| model.stop_width_cap_ppm() / 100)
    });
    let mut value = json!({
        "kind": "RISK_BASED",
        "risk_budget_ref": null,
        "risk_budget_bp": null,
        "max_stop_width_bp": cap_bp,
        "chase_cap_bp": null,
        "formula": "계획 위험 Σ 수량×(가격 − 하드 손절 H) ≤ 1R · (진입선 E − H) ÷ E 가 상한을 넘으면 시나리오를 만들지 않음",
        "blank_reason": "셋업 진입의 지정가·다리별 수량은 러너 셋업 사다리가 계좌 자본·호가로 발주 직전에 정함 — 이 답은 수량·지정가를 내지 않음",
    });
    // The 1R cells and their reasons are the rate function's (no candidate pair here: the route
    // reads it again on the runner candidate's, `answer_over`).
    set_risk_rate(&mut value, ir, None, market);
    // Per cell (the row's reason above is the order's): the position policy's §4-1 cap, and the
    // planner's chase rule for setup pairs (`plan.rs` `SetupDraft::limit_rule`), which is per
    // pair, not per package.
    blank::reason_nulls(&mut value, |key: &str| match key {
        "max_stop_width_bp" => match &params {
            Ok(params) => blank::not_applicable(format!(
                "포지션 정책 {} 에 §4-1 손절 폭 상한(stop_width_cap_pct) 없음",
                params.grammar().code()
            )),
            Err(error) => blank::error(
                format!("포지션 정책을 읽을 수 없음 — {error}"),
                "패키지 IR position_policy",
                &error.to_string(),
                None,
            ),
        },
        "chase_cap_bp" => blank::not_applicable(
            "셋업 패키지의 추격 상한은 쌍마다 다름 — T4·진입 아키타입 없는 규칙은 진입선 E 에 걸고 추격 없음, 그 밖은 발견 규칙 진입 아키타입의 상한 — 패키지 단위 블록이라 한 값으로 싣지 않음",
        ),
        _ => missing_value(key, "셋업 패키지 sizing"),
    });
    value
}

/// A factory refusal in words (codes: `factory.rs` "Refusals").
fn refusal_reason(refusal: &FactoryRefusal) -> String {
    match refusal {
        FactoryRefusal::StaleBreakout { last, entry } => format!(
            "돌파가 이미 진행됨 — 마지막 종가 {} 가 진입 트리거 {} 보다 {}% 넘게 위(러너는 STRUCTURE_LOST 로 닫는다)",
            px(*last),
            px(*entry),
            STALE_BREAKOUT_BP / 100
        ),
        FactoryRefusal::EntryUnreachable { last, entry } => format!(
            "진입 트리거 {} 가 마지막 종가 {} 아래로 도달 범위(min(1.5 ATR × 5거래일, 가격의 30%))보다 멀다",
            px(*entry),
            px(*last)
        ),
        other => format!("시나리오 생산자 거부 — {other}"),
    }
}

/// The two gates of the factory, measured (they are the factory's own calls).
fn gates(last: Fixed, entry: Fixed, atr: AtrValue) -> Value {
    let stale = breakout_is_stale(last, entry);
    let unreachable = entry_unreachable(last, entry, atr);
    let mut stale_gate = json!({
        "gate": "STALE_BREAKOUT",
        "passed": stale.as_ref().ok().map(|&is_stale| !is_stale),
        "measured_bp": bp(last, entry, last),
        "limit_bp": STALE_BREAKOUT_BP,
        "rule": "(마지막 가격 − 트리거) / 마지막 가격 ≤ 10%",
    });
    blank::reason_nulls(&mut stale_gate, |key: &str| match (key, &stale) {
        ("passed", Err(error)) => blank::error(
            format!("돌파 신선도 커널 거부 — {error}"),
            "stock_data::structure::breakout::breakout_is_stale",
            &error.to_string(),
            None,
        ),
        ("measured_bp", _) => bp_blank(last, entry, last),
        _ => missing_value(key, "STALE_BREAKOUT 관문"),
    });
    let mut reach_gate = json!({
        "gate": "ENTRY_UNREACHABLE",
        "passed": unreachable.as_ref().ok().map(|&is_unreachable| !is_unreachable),
        "measured_bp": bp(last, entry, last),
        "limit_bp": null,
        "rule": format!(
            "트리거가 마지막 가격 아래일 때 그 거리 ≤ min({REACH_ATR_PER_SESSION} ATR × {QUEUE_TTL_TRADING_DAYS}거래일, 가격의 {REACH_MAX_PERCENT_OF_PRICE}%)"
        ),
    });
    blank::reason_nulls(&mut reach_gate, |key: &str| match (key, &unreachable) {
        ("passed", Err(error)) => blank::error(
            format!("도달 가능성 커널 거부 — {error}"),
            "stock_strategy::lifecycle::entry_unreachable",
            &error.to_string(),
            None,
        ),
        ("measured_bp", _) => bp_blank(last, entry, last),
        ("limit_bp", _) => blank::not_applicable(format!(
            "도달 한계는 고정 bp 가 아님 — 판정마다 min({REACH_ATR_PER_SESSION} ATR × {QUEUE_TTL_TRADING_DAYS}거래일, 가격의 {REACH_MAX_PERCENT_OF_PRICE}%)로 계산(rule)"
        )),
        _ => missing_value(key, "ENTRY_UNREACHABLE 관문"),
    });
    json!([stale_gate, reach_gate])
}

/// Both detectors on the latest bar, with the conditions each measured.
fn detectors(d1: &[Bar]) -> Value {
    let momentum = match momentum_52w_facts(d1, None) {
        Ok(Some(facts)) => {
            let mut measured = json!({
                "close": px(facts.close),
                "high_52w": px(facts.high_52w),
                "near_high": facts.near_high,
                "bullish": facts.bullish,
                "tight_base": facts.tight_base,
                "base_cv": facts.base_cv,
                "volume_ok": facts.volume_ok,
                "vrat": facts.vrat,
            });
            blank::reason_nulls(&mut measured, |key: &str| stat_blank("MOMENTUM_52W", key));
            json!({
                "detector": "MOMENTUM_52W",
                "evaluated": true,
                "fired": facts.is_breakout,
                "reasons": facts.reasons(),
                "facts": measured,
                "blank_reason": null,
            })
        }
        Ok(None) => json!({
            "detector": "MOMENTUM_52W", "evaluated": false, "fired": false, "reasons": [], "facts": null,
            "blank_reason": format!("완료 일봉 {}개 — 52주 신고가 검출은 252개(또는 양의 거래량 기준선)가 있어야 판정", d1.len()),
            "facts_blank_reason": momentum_unjudged(d1),
        }),
        Err(error) => json!({
            "detector": "MOMENTUM_52W", "evaluated": false, "fired": false, "reasons": [], "facts": null,
            "blank_reason": format!("커널 거부 — {error}"),
            "facts_blank_reason": blank::error(
                format!("52주 신고가 검출 커널 거부 — {error}"),
                "stock_data::structure::breakout::momentum_52w_facts",
                &error.to_string(),
                None,
            ),
        }),
    };
    let rectangle = match rectangle_facts(d1, None) {
        Ok(Some(facts)) => {
            let mut measured = json!({
                "state": facts.state.label(),
                "close": px(facts.close),
                "box_top": facts.box_top.stat(),
                "box_bottom": facts.box_bottom.stat(),
                "box_width": facts.box_width,
                "box_length_bars": facts.box_length_bars,
                "top_touches": facts.top_touches,
                "bottom_touches": facts.bottom_touches,
                "close_vs_top": facts.close_vs_top,
            });
            blank::reason_nulls(&mut measured, |key: &str| stat_blank("RECTANGLE", key));
            json!({
                "detector": "RECTANGLE",
                "evaluated": true,
                "fired": facts.is_rectangle_breakout,
                "reasons": facts.reasons,
                "facts": measured,
                "blank_reason": null,
            })
        }
        Ok(None) => json!({
            "detector": "RECTANGLE", "evaluated": false, "fired": false, "reasons": [], "facts": null,
            "blank_reason": format!("완료 일봉 {}개 — 박스 검출은 60개와 스윙 고점·저점이 있어야 판정", d1.len()),
            "facts_blank_reason": rectangle_unjudged(d1),
        }),
        Err(error) => json!({
            "detector": "RECTANGLE", "evaluated": false, "fired": false, "reasons": [], "facts": null,
            "blank_reason": format!("커널 거부 — {error}"),
            "facts_blank_reason": blank::error(
                format!("박스 검출 커널 거부 — {error}"),
                "stock_data::structure::breakout::rectangle_facts",
                &error.to_string(),
                None,
            ),
        }),
    };
    json!([momentum, rectangle])
}

/// Why a detector's measured statistic is blank: an `f64` that is not finite serializes as null.
fn stat_blank(detector: &str, key: &str) -> Value {
    blank::unjudgeable(
        format!("{detector} 검출기 통계 {key} 가 유한한 수가 아님"),
        detector,
        "유한하지 않음",
    )
}

/// Why the 52-week detector did not evaluate (`momentum_52w_facts` = `Ok(None)`, its defaults):
/// fewer than its `min_bars` completed bars, or no positive volume baseline (the `vrat_window`
/// volumes before the judged bar sum to zero).
fn momentum_unjudged(d1: &[Bar]) -> Value {
    let p = Momentum52wParams::default();
    if d1.len() < p.min_bars {
        return blank::not_ready(
            format!(
                "완료 일봉 {}개 — 52주 신고가 검출은 {}개부터 판정",
                d1.len(),
                p.min_bars
            ),
            u64::try_from(d1.len()).ok(),
            u64::try_from(p.min_bars).ok(),
            "일봉",
        );
    }
    blank::unjudgeable(
        format!(
            "판정 봉 앞 {}봉의 거래량 합이 0 — 거래량 기준선이 없어 판정하지 않음",
            p.vrat_window
        ),
        "완료 일봉 거래량",
        "기준선 0",
    )
}

/// Why the box detector did not evaluate (`rectangle_facts` = `Ok(None)`, its defaults): fewer
/// than its `min_bars` completed bars, the stage moving average not yet measurable while its
/// trend filter is on, or no swing-high rail and swing-low rail both in the box window.
fn rectangle_unjudged(d1: &[Bar]) -> Value {
    let p = RectangleParams::default();
    let n = d1.len();
    if n < p.min_bars {
        return blank::not_ready(
            format!("완료 일봉 {n}개 — 박스 검출은 {}개부터 판정", p.min_bars),
            u64::try_from(n).ok(),
            u64::try_from(p.min_bars).ok(),
            "일봉",
        );
    }
    if p.use_trend_filter && n < p.ma_trend {
        return blank::not_ready(
            format!(
                "완료 일봉 {n}개 — 박스 검출의 추세 이동평균은 {}개부터",
                p.ma_trend
            ),
            u64::try_from(n).ok(),
            u64::try_from(p.ma_trend).ok(),
            "일봉",
        );
    }
    blank::unjudgeable(
        format!(
            "박스 창(최근 {}봉, 판정 봉 제외)에 스윙 고점 레일과 스윙 저점 레일이 함께 서지 않음 — 박스를 판정하지 않음",
            p.base_window
        ),
        "완료 일봉 스윙(박스 창)",
        "레일 없음",
    )
}

fn zone_json(zone: &LevelZone) -> Value {
    let mut value = json!({
        "lo": px(zone.lo),
        "hi": px(zone.hi),
        "center": px(zone.center),
        "strength": zone.strength,
        "sources": zone.sources.iter().map(|source| source.name()).collect::<Vec<_>>(),
        "side": zone.side.label(),
    });
    blank::reason_nulls(&mut value, |key: &str| match key {
        "strength" => blank::unjudgeable(
            "존 강도 통계가 유한한 수가 아님",
            "stock_data::structure::level_map LevelZone.strength",
            "유한하지 않음",
        ),
        _ => missing_value(key, "레벨 존"),
    });
    value
}

/// The support/resistance zone list (STR-24) over the completed daily bars,
/// with the key levels attached as as-of sources — the chart overlay's wire
/// form ([`chart::zones_value`]), dated by the market-local trade date.
fn zone_list(key: Option<&KeyLevels>, d1: &[Bar], market: MarketId) -> Value {
    match build_zones(d1, key, None) {
        Ok(set) => {
            let date = |i: usize| {
                d1.get(i).map_or(Value::Null, |bar| {
                    json!(local_date_text(market, bar.ts_ns()))
                })
            };
            let mut value = chart::zones_value(&set, 0, &date);
            value["level_sources"] = json!(if key.is_some() {
                "D1_ASOF_KEY_LEVELS"
            } else {
                "SWINGS_ONLY"
            });
            value
        }
        Err(error) => {
            json!({"rule_version": ZONE_RULE, "blank_reason": format!("존 계산 불가 — {error}")})
        }
    }
}

/// The key levels and the confluence zones nearest the price on each side: `key` = the levels
/// built from `inputs`, or why there are none (the calendar placed no week, the level kernel
/// refused).
fn levels(key: Result<&KeyLevels, &Value>, inputs: &KeyLevelInputs<'_>, market: MarketId) -> Value {
    let (price, atr, d1) = (inputs.price, inputs.atr, inputs.d1);
    let zones = zone_list(key.ok(), d1, market);
    let kl = match key {
        Ok(kl) => kl,
        Err(why) => {
            return json!({"key": null, "zones_above": [], "zones_below": [], "zones_at": [],
                "zones": zones,
                "blank_reason": "핵심 레벨을 만들 수 없음(주봉 달력 또는 레벨 커널)",
                "key_blank_reason": why});
        }
    };
    let opt = |p: Option<Fixed>| p.map(px);
    let mut above = Vec::new();
    let mut below = Vec::new();
    let mut at_price = Vec::new();
    if let Ok(map) = build_level_map(kl, price, atr, None, Some(d1)) {
        for zone in map.zones {
            match zone.side {
                ZoneSide::Above => above.push(zone),
                ZoneSide::Below => below.push(zone),
                ZoneSide::At => at_price.push(zone),
            }
        }
    }
    above.sort_by(|a, b| a.center_stat.total_cmp(&b.center_stat));
    below.sort_by(|a, b| b.center_stat.total_cmp(&a.center_stat));
    let mut key_value = json!({
        "price": px(price),
        "resistance": opt(kl.resistance),
        "support": opt(kl.support),
        "prior_high": opt(kl.prior_high),
        "prior_low": opt(kl.prior_low),
        "prior_close": opt(kl.prior_close),
        "weekly_resistance": opt(kl.weekly_resistance),
        "weekly_support": opt(kl.weekly_support),
        "ma_resistance": opt(kl.ma_resistance),
        "ma_support": opt(kl.ma_support),
        "trendline_resistance": opt(kl.trendline_resistance),
        "trendline_support": opt(kl.trendline_support),
    });
    blank::reason_nulls(&mut key_value, |field: &str| {
        Value::String(key_level_blank(field, inputs))
    });
    let mut value = json!({
        "key": key_value,
        "atr_14": atr.map(|atr| format!("{}", atr.stat())),
        "zones_above": above.iter().take(ZONES_PER_SIDE).map(zone_json).collect::<Vec<_>>(),
        "zones_below": below.iter().take(ZONES_PER_SIDE).map(zone_json).collect::<Vec<_>>(),
        "zones_at": at_price.iter().map(zone_json).collect::<Vec<_>>(),
        "zones": zones,
        "blank_reason": null,
    });
    blank::reason_nulls(&mut value, |key: &str| match key {
        "atr_14" => atr_blank(d1, "ATR 값 없음"),
        _ => missing_value(key, "요청 평가 levels"),
    });
    value
}

/// Why one key level is blank (`stock_data::structure::key_levels::build_key_levels`): its
/// source could not evaluate (too few daily bars or weeks, no ATR) or found nothing on that side
/// of the price; the detector levels exist only with a detection, and the 52-week detector
/// stamps no base. A sentence: the desk reads `levels.key` as a map of strings.
fn key_level_blank(field: &str, inputs: &KeyLevelInputs<'_>) -> String {
    let price = px(inputs.price);
    let (n_d1, n_w1) = (inputs.d1.len(), inputs.w1.len());
    let upper = field.ends_with("resistance");
    let side = if upper { "위" } else { "아래" };
    let trend = TrendlineParams::default();
    match field {
        "resistance" | "support" if inputs.detections.is_empty() => format!(
            "최근 {LIVE_WINDOW}거래일 안 돌파 검출 없음 — 검출기 레벨(돌파선·베이스 저점) 없음"
        ),
        "support" if inputs.detections.iter().all(|d| d.base_low.is_none()) => {
            "검출이 52주 신고가 돌파뿐 — 52주 검출은 베이스 저점을 내지 않음(박스 돌파만 박스 하단을 냄)"
                .to_string()
        }
        "prior_high" | "prior_low" | "prior_close" if n_d1 < 2 => {
            format!("완료 일봉 {n_d1}개 — 전일 고가·저가·종가는 일봉 2개부터")
        }
        "weekly_resistance" | "weekly_support" if n_d1 < WEEKLY_AGG_MIN_DAILY_BARS => format!(
            "완료 일봉 {n_d1}개 — 주간 스윙 레벨은 일봉 {WEEKLY_AGG_MIN_DAILY_BARS}개부터"
        ),
        "weekly_resistance" | "weekly_support" if n_w1 < WEEKLY_MIN_WEEKS => format!(
            "완료 주봉 {n_w1}개(마지막 일봉의 주 제외) — 주간 스윙 레벨은 {WEEKLY_MIN_WEEKS}주부터"
        ),
        "weekly_resistance" => format!("현재가 {price} 위에 확정 주간 스윙 고점 없음"),
        "weekly_support" => format!("현재가 {price} 아래에 확정 주간 스윙 저점 없음"),
        "ma_resistance" | "ma_support" | "trendline_resistance" | "trendline_support"
            if inputs.atr.is_none() =>
        {
            "ATR(14) 없음 — 이 레벨은 ATR 거리로 판정하므로 평가하지 않음(까닭은 atr_14 칸)"
                .to_string()
        }
        "ma_resistance" | "ma_support" => format!(
            "현재가 {price} {side} {MA_LEVEL_MAX_DIST_ATR} ATR 안에 든 이동평균({}일선) 없음",
            MA_LEVEL_PERIODS
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("·")
        ),
        "trendline_resistance" | "trendline_support" if n_d1 < trend.min_bars => format!(
            "완료 일봉 {n_d1}개 — 추세선은 일봉 {}개부터",
            trend.min_bars
        ),
        "trendline_resistance" | "trendline_support" => format!(
            "현재가 {price} {side}로 투영되는 유효 추세선 없음 — 최근 {}봉의 스윙 {} 쌍, 터치 {}회 이상(±{} ATR), 종가 이탈 {:.0}% 이하",
            trend.lookback_bars,
            if upper { "고점" } else { "저점" },
            trend.min_touches,
            trend.touch_tol_atr_mult,
            trend.max_penetration_frac * 100.0
        ),
        _ => format!("요청 평가 핵심 레벨의 {field} 값이 비어 있음"),
    }
}

/// The package's entry rules and invalidations, as declared.
fn entry_rules(ir: &NormalizedStrategyIr) -> Value {
    let mut value = json!({
        "can_arm": ir.entry.can_arm,
        "can_trigger": ir.entry.can_trigger,
        "invalidate": match &ir.entry.invalidate {
            InvalidationGuard::Expression(expression) => Value::String(expression.clone()),
            InvalidationGuard::Absent => Value::Null,
        },
        "trigger_tf": ir.entry.trigger_tf.code(),
        "primary_tf": ir.discovery.primary_tf.code(),
        "eligible_families": match &ir.entry.eligible_families {
            FamilyGate::Allow(families) => families.iter().map(|f| f.code()).collect::<Vec<_>>(),
            FamilyGate::NotDeclared => Vec::new(),
        },
        "invalidation": ir.scenario.invalidation.iter().map(|clause| json!({
            "kind": clause.kind.code(),
            "spec": clause.spec,
        })).collect::<Vec<_>>(),
    });
    blank::reason_nulls(&mut value, |key: &str| match key {
        "invalidate" => {
            blank::not_applicable("패키지가 진입 무효화 조건(entry.invalidate)을 선언하지 않음")
        }
        _ => missing_value(key, "패키지 진입 규칙"),
    });
    value
}

/// The position policy's exits, as the package pins them — and, for a lot the playbook PM manages
/// (`stock_strategy::playbook::playbook_pm`), the break-even cost it actually keeps: the market's
/// round trip (`pm::round_trip_cost_bps`, KR 30 · US 60 bp — the market's fact, not the
/// package's), the package's `ladder_breakeven_cost_bps` being the ladder stages' of a lot no
/// playbook manages.
fn exits(ir: &NormalizedStrategyIr, market: MarketId) -> Value {
    let playbook = stock_strategy::playbook::playbook_pm(ir);
    let ppm = |value: u32| f64::from(value) / 1_000_000.0;
    let params = stock_strategy::position_policy_params(ir);
    let mut value = match &params {
        Ok(PositionPolicyParams::Swing(p)) => json!({
            "grammar": "SWING",
            "policy_ref": ir.position_policy.body.get("policy_ref").and_then(|v| v.as_str()),
            "tp1_r": ppm(p.tp1_r_ppm()),
            "tp1_fraction": ppm(p.tp1_fraction_ppm()),
            "tp2_r": ppm(p.tp2_r_ppm()),
            "tp2_fraction": ppm(p.tp2_fraction_ppm()),
            "trail_r": ppm(p.trail_r_ppm()),
            "chandelier_atr": ppm(p.chandelier_atr_ppm()),
            "breakeven_fallback_mfe_r": ppm(p.breakeven_fallback_mfe_r_ppm()),
            "time_stop_stall_bars": p.time_stop_stall_bars(),
            "holding_limit_trading_days": p.holding_limit_trading_days(),
            "blank_reason": null,
        }),
        Ok(PositionPolicyParams::Ladder(p)) => json!({
            "grammar": "SWING_LADDER",
            "policy_ref": ir.position_policy.body.get("policy_ref").and_then(|v| v.as_str()),
            "tp1_r": null,
            "tp2_r": null,
            "time_stop_stall_bars": null,
            "holding_limit_trading_days": null,
            "ladder_pivot_bars": p.pivot_bars(),
            "ladder_cushion_atr": ppm(p.cushion_atr_ppm()),
            "ladder_intraday_tf": p.intraday_tf().code(),
            "ladder_breakeven_fallback_mfe_r": ppm(p.breakeven_fallback_mfe_r_ppm()),
            "ladder_breakeven_cost_bps": p.breakeven_cost_bps(),
            "breakeven_cost_bps": if playbook {
                stock_strategy::playbook::pm::round_trip_cost_bps(market)
            } else {
                p.breakeven_cost_bps()
            },
            "breakeven_cost_basis": if playbook { "MARKET_ROUND_TRIP" } else { "PACKAGE_LADDER" },
            "pyramid_max_adds": p.pyramid_max_adds(),
            "pyramid_size_ratio": ppm(p.pyramid_size_ratio_ppm()),
            "pyramid_overheat_atr": ppm(p.pyramid_overheat_atr_ppm()),
            "blank_reason": "보유 시간·고정 익절 없음 — 구조 손절선 사다리(STRATEGY §7)",
        }),
        Ok(PositionPolicyParams::Accumulate(_)) => json!({
            "grammar": "ACCUMULATE", "blank_reason": "누적 매수 정책 — 스윙 청산 규칙 없음",
        }),
        Err(error) => {
            json!({"grammar": null, "blank_reason": format!("포지션 정책을 읽을 수 없음 — {error}")})
        }
    };
    // Per cell: the ladder grammar (`SWING_PM_V4`/`_V5`, STRATEGY §7) has no take-profit and no
    // holding-time rung; `policy_ref` is the body's own key.
    blank::reason_nulls(&mut value, |key: &str| match (key, &params) {
        ("grammar", Err(error)) => blank::error(
            format!("포지션 정책을 읽을 수 없음 — {error}"),
            "패키지 IR position_policy",
            &error.to_string(),
            None,
        ),
        ("policy_ref", _) => blank::unjudgeable(
            "포지션 정책 본문에 policy_ref 문자열이 없음",
            "패키지 IR position_policy.body.policy_ref",
            "값 없음",
        ),
        ("tp1_r" | "tp2_r", Ok(params)) => blank::not_applicable(format!(
            "사다리 정책({}) — 고정 익절(R 배수) 없음, 구조 손절선 사다리(STRATEGY §7)",
            params.grammar().code()
        )),
        ("time_stop_stall_bars" | "holding_limit_trading_days", Ok(params)) => {
            blank::not_applicable(format!(
                "사다리 정책({}) — 정체 봉 수·보유 기간 청산 없음, 구조 손절선 사다리(STRATEGY §7)",
                params.grammar().code()
            ))
        }
        _ => missing_value(key, "포지션 정책 exits"),
    });
    value
}

/// The planner's sizing rule (`plan.rs` "Sizing") for `ir`: its 1R rate from the runner's own
/// function ([`set_risk_rate`] — a breakout package's draft is no setup pair, so no scope).
fn sizing(ir: &NormalizedStrategyIr, market: MarketId) -> Value {
    let mut value = json!({
        "kind": "RISK_BASED",
        "risk_budget_ref": null,
        "risk_budget_bp": null,
        "max_stop_width_bp": MAX_STOP_WIDTH_BP,
        "chase_cap_bp": ChaseArchetype::Breakout.cap_bp(),
        "formula": "수량 = 자본 × 1R 비율(risk_rate, 등급 B 기준) × 배수 ÷ (지정가 − 손절가) · 지정가 = 트리거 × (1 + 추격 상한) · 손절 폭 8% 초과면 거부",
        "blank_reason": "수량은 러너 계좌 자본·호가·거래대금 기준으로 발주 직전에 정함 — 분석 계산은 수량을 내지 않음",
    });
    set_risk_rate(&mut value, ir, None, market);
    value
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::sync::atomic::Ordering::Relaxed;
    use std::sync::mpsc::{Receiver, channel};
    use std::time::Duration;

    use chrono::{Datelike, NaiveDate};
    use stock_data::calendar::TradingDaySet;

    use super::*;

    const S04: &str =
        include_str!("../../../../strategies/packages/S04_SWING_BREAKOUT/1.0.0/strategy.toml");

    fn ir() -> NormalizedStrategyIr {
        let ctx = crate::packages::context(0).expect("context");
        stock_strategy::compile(S04, &ctx)
            .expect("S04 compiles")
            .frozen
            .ir
    }

    /// Every weekday of 2025-01-01 through 2026-12-31 open.
    fn calendar() -> TradingDaySet {
        let (first, last) = (
            NaiveDate::from_ymd_opt(2025, 1, 1).unwrap(),
            NaiveDate::from_ymd_opt(2026, 12, 31).unwrap(),
        );
        let open: BTreeSet<NaiveDate> = first
            .iter_days()
            .take_while(|day| *day <= last)
            .filter(|day| day.weekday().num_days_from_monday() < 5)
            .collect();
        TradingDaySet::kr(open, (first, last), "scenario-golden").expect("calendar")
    }

    /// `n` weekday bars ending 2026-09-25, labelled at 09:00 KST (00:00 UTC):
    /// a quiet base between 9 900 and 10 000 won, then the last bar as given.
    fn bars(last: (i64, i64, i64, i64, i64)) -> Vec<Bar> {
        let price = |raw| Fixed::new(raw, 0).unwrap();
        let mut days: Vec<NaiveDate> = Vec::new();
        let mut day = NaiveDate::from_ymd_opt(2026, 9, 25).unwrap();
        while days.len() < 300 {
            if day.weekday().num_days_from_monday() < 5 {
                days.push(day);
            }
            day = day.pred_opt().unwrap();
        }
        days.reverse();
        let ts = |d: NaiveDate| {
            d.and_hms_opt(0, 0, 0)
                .unwrap()
                .and_utc()
                .timestamp_nanos_opt()
                .unwrap()
        };
        let mut out: Vec<Bar> = days[..days.len() - 1]
            .iter()
            .enumerate()
            .map(|(i, d)| {
                let wiggle = i64::try_from(i % 5).unwrap() * 10;
                Bar::new(
                    ts(*d),
                    price(9_950 + wiggle),
                    price(10_000),
                    price(9_900),
                    price(9_960 + wiggle),
                    100_000,
                )
                .unwrap()
            })
            .collect();
        let (open, high, low, close, volume) = last;
        out.push(
            Bar::new(
                ts(days[days.len() - 1]),
                price(open),
                price(high),
                price(low),
                price(close),
                volume,
            )
            .unwrap(),
        );
        out
    }

    fn at_ns(date: &str, hour_utc: u32) -> i64 {
        NaiveDate::parse_from_str(date, "%Y-%m-%d")
            .unwrap()
            .and_hms_opt(hour_utc, 0, 0)
            .unwrap()
            .and_utc()
            .timestamp_nanos_opt()
            .unwrap()
    }

    /// A 52-week-high breakout on the last bar (close within 1 % of the high,
    /// up day, tight base, three times the volume) builds the S04 scenario:
    /// the trigger is the 52-week high on the KRX grid, the stop sits under
    /// it, no target (trail), the expiry five trading days after the
    /// detection's session end, and every answer says it changed nothing.
    #[test]
    fn a_live_breakout_builds_the_s04_scenario() {
        let ir = ir();
        let cal = calendar();
        let d1 = bars((9_960, 10_080, 9_950, 10_050, 300_000));
        let out = evaluate(&Evaluation {
            market: MarketId::Kr,
            ir: &ir,
            d1: &d1,
            w1: &[],
            calendar: &cal,
            now_ns: at_ns("2026-09-25", 9),
        });
        assert_eq!(out["status"], "SCENARIO", "{out:#}");
        assert_eq!(out["verdict"]["code"], "SCENARIO_BUILT");
        assert_eq!(out["detection"]["detector"], "MOMENTUM_52W");
        assert_eq!(out["detection"]["breakout_level"], "10000");
        assert_eq!(out["detection"]["detected_date"], "2026-09-25");
        let scenario = &out["scenario"];
        assert_eq!(scenario["entry"], "10000");
        assert_eq!(scenario["kind"], "BREAKOUT_TRIGGER");
        assert_eq!(scenario["target"], Value::Null);
        assert_eq!(scenario["target_rule"], "TRAIL");
        let stop: i64 = scenario["stop"].as_str().unwrap().parse().unwrap();
        assert!(stop > 0 && stop < 10_000, "{scenario:#}");
        // 2026-09-25 (Fri) 15:30 KST + 5 trading days = 2026-10-02 (Fri) 15:30 KST.
        assert_eq!(scenario["expiry_at"], "2026-10-02T06:30:00.000000Z");
        assert_eq!(scenario["expired"], false);
        assert_eq!(out["gates"][0]["gate"], "STALE_BREAKOUT");
        assert_eq!(out["gates"][0]["passed"], true);
        assert_eq!(out["entry_rules"]["trigger_tf"], "M15");
        assert_eq!(out["exits"]["tp1_r"], 1.0);
        assert_eq!(out["sizing"]["risk_budget_bp"], 50);
        // The zone list rides along: the quiet ±0.5 % base never swings 4 %,
        // so there is no confirmed pivot and the answer says so.
        let zones = &out["levels"]["zones"];
        assert_eq!(zones["rule_version"], ZONE_RULE, "{zones:#}");
        assert_eq!(zones["supports"], json!([]));
        assert!(zones["blank_reason"].is_string());
        assert_eq!(zones["as_of"], "2026-09-25");
        // Every blank says why (SB-52): the 52-week detector stamps no base, a breakout trails,
        // the reach limit is no fixed bp, no completed week was given.
        assert_eq!(
            out["detection"]["base_low_blank_reason"]["code"],
            "NOT_APPLICABLE"
        );
        assert_eq!(scenario["target_blank_reason"]["code"], "NOT_APPLICABLE");
        assert_eq!(
            out["gates"][1]["limit_bp_blank_reason"]["code"],
            "NOT_APPLICABLE"
        );
        assert!(
            out["levels"]["key"]["weekly_support_blank_reason"]
                .as_str()
                .is_some_and(|why| why.contains("20주")),
            "{:#}",
            out["levels"]["key"]
        );
        let unreasoned = crate::surface_http::blank::reasonless_nulls(&out);
        assert!(
            unreasoned.is_empty(),
            "scenario evaluation: null without a reason at {unreasoned:?}"
        );
    }

    /// A breakout that already ran more than 10 % past its trigger is
    /// refused by the factory's stale gate, and the answer says which gate
    /// and by how much — not an empty scenario.
    #[test]
    fn a_breakout_run_past_its_trigger_is_refused_and_says_why() {
        let ir = ir();
        let cal = calendar();
        // The judged close is within 1 % of the 52-week high? No — far above:
        // the detector still fires (close >= 0.99 × high), the entry is the
        // high (10 000) and the close 11 500 is 13 % above it.
        let d1 = bars((10_000, 11_600, 9_990, 11_500, 300_000));
        let out = evaluate(&Evaluation {
            market: MarketId::Kr,
            ir: &ir,
            d1: &d1,
            w1: &[],
            calendar: &cal,
            now_ns: at_ns("2026-09-25", 9),
        });
        assert_eq!(out["status"], "NO_SCENARIO", "{out:#}");
        assert_eq!(out["verdict"]["code"], "STALE_BREAKOUT");
        assert_eq!(out["scenario"], Value::Null);
        assert_eq!(out["gates"][0]["passed"], false);
        assert_eq!(out["gates"][0]["measured_bp"], 1304);
        assert!(out["verdict"]["reason"].as_str().unwrap().contains("10%"));
        // The blank scenario names the refusing gate (SB-52).
        let why = &out["scenario_blank_reason"];
        assert_eq!(why["code"], "NOT_APPLICABLE", "{why:#}");
        assert!(why["text"].as_str().unwrap().contains("STALE_BREAKOUT"));
        let unreasoned = crate::surface_http::blank::reasonless_nulls(&out);
        assert!(
            unreasoned.is_empty(),
            "refused evaluation: null without a reason at {unreasoned:?}"
        );
    }

    /// A quiet last bar fires neither detector: no scenario, and the detector
    /// facts name the unmet conditions.
    #[test]
    fn no_detection_names_the_unmet_conditions() {
        let ir = ir();
        let cal = calendar();
        let d1 = bars((9_960, 9_990, 9_950, 9_970, 100_000));
        let out = evaluate(&Evaluation {
            market: MarketId::Kr,
            ir: &ir,
            d1: &d1,
            w1: &[],
            calendar: &cal,
            now_ns: at_ns("2026-09-25", 9),
        });
        assert_eq!(out["status"], "NO_SCENARIO", "{out:#}");
        assert_eq!(out["verdict"]["code"], "NO_LIVE_DETECTION");
        let momentum = &out["detectors"][0];
        assert_eq!(momentum["evaluated"], true);
        assert_eq!(momentum["fired"], false);
        assert!(
            momentum["reasons"]
                .as_array()
                .unwrap()
                .iter()
                .any(|r| r == "volume_insufficient"),
            "{momentum:#}"
        );
        // No detection: the detection, the scenario and the detector levels say so (SB-52).
        assert_eq!(out["detection_blank_reason"]["code"], "NOT_APPLICABLE");
        assert_eq!(out["scenario_blank_reason"]["code"], "NOT_APPLICABLE");
        assert!(out["levels"]["key"]["resistance_blank_reason"].is_string());
        let unreasoned = crate::surface_http::blank::reasonless_nulls(&out);
        assert!(
            unreasoned.is_empty(),
            "undetected evaluation: null without a reason at {unreasoned:?}"
        );
    }

    /// Too little history stops the evaluation before the detection: each blank block says
    /// which step stopped it and how far the bars are (have / need), and no bars at all says
    /// so for the last trade date and close too.
    #[test]
    fn a_short_history_says_why_each_block_is_blank() {
        let ir = ir();
        let cal = calendar();
        let all = bars((9_960, 9_990, 9_950, 9_970, 100_000));
        let short = &all[all.len() - 30..];
        let evaluation = |d1: &[Bar]| {
            evaluate(&Evaluation {
                market: MarketId::Kr,
                ir: &ir,
                d1,
                w1: &[],
                calendar: &cal,
                now_ns: at_ns("2026-09-25", 9),
            })
        };
        let out = evaluation(short);
        assert_eq!(out["verdict"]["code"], "INSUFFICIENT_HISTORY", "{out:#}");
        for block in ["detection", "levels", "scenario"] {
            let why = &out[format!("{block}_blank_reason")];
            assert_eq!(why["code"], "NOT_READY", "{block}: {why:#}");
            assert_eq!(why["have"], 30);
            assert_eq!(why["need"], BREAKOUT_WARMUP);
        }
        assert_eq!(out["detectors"][0]["facts_blank_reason"]["need"], 252);
        let unreasoned = crate::surface_http::blank::reasonless_nulls(&out);
        assert!(
            unreasoned.is_empty(),
            "short history: null without a reason at {unreasoned:?}"
        );

        let none = evaluation(&[]);
        assert_eq!(none["verdict"]["code"], "NO_BARS", "{none:#}");
        assert_eq!(none["scenario_blank_reason"]["have"], 0);
        assert_eq!(
            none["basis"]["last_close_blank_reason"]["code"],
            "NOT_READY"
        );
        let unreasoned = crate::surface_http::blank::reasonless_nulls(&none);
        assert!(
            unreasoned.is_empty(),
            "no bars: null without a reason at {unreasoned:?}"
        );
    }

    #[test]
    fn the_request_grammar_is_the_instrument_grammar() {
        assert_eq!(request(Some("US"), Some(" nvda ")).unwrap().1, "NVDA");
        assert!(request(Some("JP"), Some("7203")).is_err());
        for bad in ["", ".x", "a/b", "ABCDEFGHIJKLMNOPQ"] {
            assert!(request(Some("KR"), Some(bad)).is_err(), "{bad}");
        }
    }

    // ── the price basis held for the process ──────────────────────────────

    /// An empty canonical lake of this test's own.
    fn lake(name: &str) -> PathBuf {
        let root =
            std::env::temp_dir().join(format!("scenario-basis-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("lake root");
        root
    }

    /// `market`'s `corporate_actions` partition committed at `generation`
    /// with nothing behind it: the ledger key reads it, the ledger does not.
    fn unreadable_actions(root: &Path, market: MarketId, generation: u64) {
        let dir = root
            .join("corporate_actions")
            .join(format!("market={}", market.code()))
            .join("period=2024");
        std::fs::create_dir_all(&dir).expect("partition");
        std::fs::write(dir.join("CURRENT"), generation.to_string()).expect("CURRENT");
    }

    /// No bars over `root`: the lanes are empty, the answer is the book's.
    fn bare(root: &Path) -> History {
        History {
            store: BarStore::from_capabilities(&stock_strategy::registry::capability::builtin()),
            calendar: Arc::new(calendar()),
            config: String::new(),
            lake_root: root.to_path_buf(),
        }
    }

    fn now() -> i64 {
        at_ns("2026-09-25", 7)
    }

    /// `on_basis` of `market` over `root`, on a thread of its own.
    fn spawn_on_basis(root: &Path, market: MarketId) -> Receiver<BasisLanes> {
        let (sent, answer) = channel();
        let root = root.to_path_buf();
        std::thread::spawn(move || {
            let _ = sent.send(bare(&root).on_basis("005930", market, now()));
        });
        answer
    }

    #[test]
    fn a_read_in_flight_holds_up_only_the_requests_that_need_it() {
        let root = lake("flight");
        let first = bare(&root).on_basis("005930", MarketId::Kr, now());
        assert_eq!(first.basis, json!({"code": STORED_LANE, "reached": false}));
        let books = RootBasis::of(&root);
        let reads = books.kr.reads.load(Relaxed);
        assert_eq!(reads, 1);

        // A KR read in flight: its single-flight lock held.
        let in_flight = books.kr.reading.lock().unwrap();
        let kr = spawn_on_basis(&root, MarketId::Kr)
            .recv_timeout(Duration::from_secs(20))
            .expect("a KR request on a current book takes no lock");
        assert_eq!(kr.basis, first.basis);
        assert_eq!(
            books.kr.reads.load(Relaxed),
            reads,
            "a current book is not read"
        );
        let us = spawn_on_basis(&root, MarketId::Us)
            .recv_timeout(Duration::from_secs(20))
            .expect("a US request never waits on a KR read");
        assert_eq!(us.basis, json!({"code": STORED_LANE, "reached": false}));
        assert_eq!(books.us.reads.load(Relaxed), 1);

        // The KR ledger moves: a KR request needs the read in flight.
        unreadable_actions(&root, MarketId::Kr, 1);
        let waiting = spawn_on_basis(&root, MarketId::Kr);
        assert!(
            waiting.recv_timeout(Duration::from_millis(300)).is_err(),
            "a request on a moved book waits for the read in flight"
        );
        drop(in_flight);
        let after = waiting
            .recv_timeout(Duration::from_secs(20))
            .expect("answers once the read in flight is done");
        // That read fails: the book read before stays, and says so.
        assert_eq!(after.basis["code"], STORED_LANE);
        assert_eq!(after.not_read, None);
        let refused = after.basis["refresh_refused"].as_str().expect("refused");
        assert!(
            refused.starts_with("원장 다시 읽기 실패 — 직전에 읽은 원장으로 계산: ledger KR:"),
            "{refused}"
        );
        assert_eq!(books.kr.reads.load(Relaxed), reads + 1);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_failed_read_is_not_repeated_while_its_ledger_key_stands() {
        let root = lake("failed");
        unreadable_actions(&root, MarketId::Kr, 1);
        let first = bare(&root).on_basis("005930", MarketId::Kr, now());
        assert_eq!(first.basis["code"], BASIS_NOT_READ);
        let reason = first.not_read.clone().expect("why");
        assert!(reason.contains(": ledger KR:"), "{reason}");
        assert_eq!(first.basis["reason"], reason.as_str());
        let books = RootBasis::of(&root);
        assert_eq!(books.kr.reads.load(Relaxed), 1);

        let again = bare(&root).on_basis("005930", MarketId::Kr, now());
        assert_eq!(again.basis, first.basis, "the same reason, word for word");
        assert_eq!(again.not_read, first.not_read);
        assert_eq!(
            books.kr.reads.load(Relaxed),
            1,
            "the unchanged key is not read again"
        );

        // The ledger key moves: read again.
        unreadable_actions(&root, MarketId::Kr, 2);
        let moved = bare(&root).on_basis("005930", MarketId::Kr, now());
        assert_eq!(moved.basis["code"], BASIS_NOT_READ);
        assert_eq!(books.kr.reads.load(Relaxed), 2);
        let _ = std::fs::remove_dir_all(&root);
    }
}
