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

use std::collections::BTreeSet;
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
use stock_data::bar::{Bar, to_f64};
use stock_data::calendar::{MarketCalendar, local_datetime, market_tz, trading_days_between};
use stock_data::indicators::{AtrValue, wilder_atr};
use stock_data::resample::session_interval;
use stock_data::structure::KeyLevels;
use stock_data::structure::breakout::{
    Detection, STALE_BREAKOUT_BP, breakout_is_stale, momentum_52w_facts, rectangle_facts,
};
use stock_data::structure::key_levels::{KeyLevelInputs, build_key_levels, resolve_base_low};
use stock_data::structure::level_map::{LevelZone, ZoneSide, build_level_map};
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
use super::envelope::SourceFile;
use super::runtime::read::{self, InstrumentMap, decimal};
use super::runtime::{Answer, Refused, RuntimeConfig};
use super::server::AppState;
use super::symbol_plan::{RUNNER_SCENARIO, RunnerView};
use crate::composition::BarStore;
use crate::composition::derive::{
    ATR_PERIOD, BREAKOUT_WARMUP, DailyLane, fixed_from_stat, lane_breakout,
};
use crate::composition::derive_basis::PriceBasisBook;
use crate::composition::discovery::weeks_before;
use crate::composition::plan::{ChaseArchetype, MAX_STOP_WIDTH_BP, RISK_BUDGETS};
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
            read(
                store.runtime_config(),
                &store.names(),
                market,
                &instrument,
                now_us.saturating_mul(1_000),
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
pub(super) fn active_set(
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
pub(super) type ScenarioPackage<'a> = (
    &'a str,
    &'a NormalizedStrategyIr,
    DiscoveryRule,
    RuntimeState,
);

/// The members whose discovery pin names a rule this build implements and
/// whose scenario pin has a producer — the packages the runner discovers and
/// builds scenarios for (`discovery.rs`, "Packages"). A retired member is not
/// one: it takes no new work.
pub(super) fn scenario_packages(set: &ActiveSet) -> Vec<ScenarioPackage<'_>> {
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
                json!({
                    "strategy_id": strategy_id,
                    "version": ir.identity.version,
                    "runtime_state": runtime_state_code(*state),
                    "discovery_rule": rule.id(),
                    "scenario_factory": ScenarioFactory::of(ir).map(ScenarioFactory::pin).ok(),
                    "recomputed_on_request": recomputes(ir),
                })
            })
            .collect(),
    )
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
    let reader = |to| {
        shadow
            .daily_history_reader(market, instruments.clone(), to)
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
/// root, held for the process: each request refreshes the market it reads,
/// which reads again only what moved — on an unchanged lake, the committed
/// generations only. The markets refreshed at least once are kept beside it:
/// a market never read is not the runner's basis, whatever the book says.
static PRICE_BASIS: Mutex<Option<HeldBasis>> = Mutex::new(None);

struct HeldBasis {
    root: PathBuf,
    book: PriceBasisBook,
    read: BTreeSet<&'static str>,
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
    /// ([`lanes_on_basis`] over the process's book, refreshed first).
    pub(super) fn on_basis(&self, instrument: &str, market: MarketId, now_ns: i64) -> BasisLanes {
        let d1 = self.lane(instrument, Timeframe::D1);
        let w1 = self.lane(instrument, Timeframe::W1);
        let mut held = PRICE_BASIS.lock().unwrap_or_else(PoisonError::into_inner);
        if held.as_ref().is_none_or(|held| held.root != self.lake_root) {
            *held = Some(HeldBasis {
                root: self.lake_root.clone(),
                book: PriceBasisBook::from_lake(self.lake_root.clone()),
                read: BTreeSet::new(),
            });
        }
        let held = held.as_mut().expect("set above");
        let refused = match held.book.refresh(&[market], now_ns) {
            Ok(_) => {
                held.read.insert(market.code());
                None
            }
            Err(error) => Some(error),
        };
        if !held.read.contains(market.code()) {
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
        }
        let mut lanes = lanes_on_basis(
            &d1,
            &w1,
            &held.book,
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
    BasisLanes {
        basis: json!({
            "code": ADJUSTED_VIEW,
            "reached": true,
            "from_date": d1.first().map(|bar| local_date_text(market, bar.ts_ns())),
            "bars_before_cut": lane.from,
            "factor_revision": revision,
            "factors_known_at": known.map_or(Value::Null, at),
            "next_rebase": lane.next_rebase.map(|d| d.to_string()),
            "weeks": if weeks.is_some() { "VIEW_WEEKS" } else { "NOT_ROLLED" },
            "weeks_reason": weeks_reason,
        }),
        d1,
        w1: weeks.unwrap_or_default(),
        not_read: None,
    }
}

// ── request ──────────────────────────────────────────────────────────────────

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
    let runner = match super::analysis::bot::read_detailed(config, names, &inst, now_us, false) {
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
    match runner {
        Some(view) if view.scenario().is_some() => {
            if let Some(row) = &view.candidate {
                project_runner_scenario(&mut data, row, ir, last, now_ns);
            }
        }
        Some(view) if !recomputes(ir) => {
            let (status, code, reason) = view.absent();
            data["status"] = json!(status);
            data["verdict"] = json!({"code": code, "reason": reason});
        }
        None if !recomputes(ir) => {
            data["status"] = json!("NO_SCENARIO");
            data["verdict"] = json!({"code": SCENARIO_NOT_RECOMPUTED, "reason": format!(
                "{} — 이 답은 러너 후보 기록을 읽지 않음(종목 계획·시나리오 보기가 러너 시나리오를 보인다)",
                not_recomputed_reason(ir)
            )});
        }
        _ => {}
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
        package["scenario_packages"] = packages_value(&packages);
        map.insert("package".into(), package);
        map.insert(
            "runner_scenarios".into(),
            runner.map_or_else(
                || {
                    json!({"source": "RUNTIME", "status": "NOT_READ", "blank_reason": "이 답은 러너 후보 기록을 읽지 않음",
                           "candidate_id": null, "candidates": null,
                           "verdict": {"status": "NOT_READY", "code": "RUNNER_NOT_READ", "reason": "이 답은 러너 후보 기록을 읽지 않음"}})
                },
                |view| view.block(now_ns),
            ),
        );
    }
    data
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
    data["scenario"] = json!({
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
    json!({
        "strategy_id": strategy_id,
        "version": ir.identity.version,
        "runtime_state": runtime_state_code(state),
        "active_revision": set.revision,
        "discovery_rule": rule.id(),
        "scenario_factory": ScenarioFactory::of(ir).map(ScenarioFactory::pin).ok(),
        "others": others,
    })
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
    let basis = json!({
        "bars": "LAKE_COMPLETED_D1",
        "d1_count": e.d1.len(),
        "w1_count": e.w1.len(),
        "last_trade_date": last_bar.map(|bar| local_date_text(market, bar.ts_ns())),
        "last_close": last_bar.map(|bar| px(bar.close())),
        "last_price_basis": "D1_CLOSE",
        "runner_last_price_basis": format!("{}_CLOSE", ir.entry.trigger_tf.code()),
        "evaluated_at": at(e.now_ns),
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
        "exits": exits(ir),
        "sizing": sizing(),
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
        out["gaps"] = Value::Array(gaps);
        return out;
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
        out["gaps"] = Value::Array(gaps);
        return out;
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
            out["gaps"] = Value::Array(gaps);
            return out;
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
    let key_levels = weeks.and_then(|w1| {
        build_key_levels(
            &KeyLevelInputs {
                d1: e.d1,
                w1,
                price: latest.close(),
                atr,
                detections: &level_detections,
            },
            None,
        )
        .ok()
    });
    out["levels"] = levels(key_levels.as_ref(), latest.close(), atr, e.d1, market);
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
        out["sizing"] = setup_sizing(ir);
    };
    let Some(live) = breakout.live else {
        if !recompute {
            not_recomputed(&mut out);
            out["gaps"] = Value::Array(gaps);
            return out;
        }
        set_verdict(
            &mut out,
            "NO_SCENARIO",
            "NO_LIVE_DETECTION",
            format!(
                "최근 {LIVE_WINDOW}거래일 안에 52주 신고가 돌파·박스 돌파 검출이 없음 — S04 는 검출이 있어야 후보가 되고 시나리오를 만든다(두 검출기가 마지막 일봉에서 어느 조건에 미달했는지 함께 싣는다)"
            ),
        );
        out["gaps"] = Value::Array(gaps);
        return out;
    };
    let detected_date = local_date_text(market, live.detected_at_ns);
    let age = local_datetime(live.detected_at_ns, market_tz(market)).date_naive();
    let latest_date = local_datetime(latest.ts_ns(), market_tz(market)).date_naive();
    let age = trading_days_between(calendar, age, latest_date)
        .ok()
        .flatten();
    out["detection"] = json!({
        "detector": live.detector.code(),
        "breakout_level": px(live.level),
        "base_low": live.base_low.map(px),
        "detected_at": at(live.detected_at_ns),
        "detected_date": detected_date,
        "age_trading_days": age,
        "live_window_trading_days": LIVE_WINDOW,
    });
    if !recompute {
        not_recomputed(&mut out);
        out["gaps"] = Value::Array(gaps);
        return out;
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
        out["gaps"] = Value::Array(gaps);
        return out;
    };
    let Some(w1) = weeks else {
        set_verdict(
            &mut out,
            "NO_SCENARIO",
            "CALENDAR_UNKNOWN",
            "거래일 달력이 마지막 일봉이 든 주의 날 중 개장 여부를 싣지 않은 날이 있음 — 러너는 이 후보를 STRUCTURE_LOST 로 닫는다"
                .into(),
        );
        out["gaps"] = Value::Array(gaps);
        return out;
    };
    let refused = |out: &mut Value, refusal: &FactoryRefusal| {
        let code = refusal.code();
        set_verdict(out, "NO_SCENARIO", code, refusal_reason(refusal));
    };
    let entry = match trigger_level(market, live.level) {
        Ok(entry) => entry,
        Err(refusal) => {
            refused(&mut out, &refusal);
            out["gaps"] = Value::Array(gaps);
            return out;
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
            out["gaps"] = Value::Array(gaps);
            return out;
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
        Err(refusal) => refused(&mut out, &refusal),
        Ok(built) => {
            let facts = &built.facts;
            let provenance = &built.provenance;
            let stop = facts.stop_price;
            let risk = stop.map(|stop| Fixed::new(entry.raw() - stop.raw(), entry.scale()));
            let risk = risk.and_then(Result::ok);
            let expired = facts.expiry_at_ns <= e.now_ns;
            let params = stock_strategy::position_policy_params(ir).ok();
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
            let (tp1, tp2) = match params {
                Some(PositionPolicyParams::Swing(swing)) => {
                    (take(Some(swing.tp1_r_ppm())), take(Some(swing.tp2_r_ppm())))
                }
                _ => (Value::Null, Value::Null),
            };
            out["scenario"] = json!({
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

/// `sizing` of a setup package: the 1R budget its risk policy names and the
/// width cap its scenario factory refuses on (`E − H` against `E`); the
/// order's price and the ladder's shares are the runner's setup ladder's, not
/// stated here.
fn setup_sizing(ir: &NormalizedStrategyIr) -> Value {
    let budget = match &ir.capital_policy {
        stock_domain::capital::CapitalPolicy::RiskBased {
            risk_budget_policy_ref,
            ..
        } => RISK_BUDGETS
            .iter()
            .find(|(id, _)| *id == risk_budget_policy_ref.as_str())
            .copied(),
        _ => None,
    };
    let cap_bp = stock_strategy::position_policy_params(ir)
        .ok()
        .and_then(|params| {
            params
                .invalidation_model()
                .map(|model| model.stop_width_cap_ppm() / 100)
        });
    json!({
        "kind": "RISK_BASED",
        "risk_budget_ref": budget.map(|(id, _)| id),
        "risk_budget_bp": budget.map(|(_, bp)| bp),
        "max_stop_width_bp": cap_bp,
        "chase_cap_bp": null,
        "formula": "계획 위험 Σ 수량×(가격 − 하드 손절 H) ≤ 1R · (진입선 E − H) ÷ E 가 상한을 넘으면 시나리오를 만들지 않음",
        "blank_reason": "셋업 진입의 지정가·다리별 수량은 러너 셋업 사다리가 계좌 자본·호가로 발주 직전에 정함 — 이 답은 수량·지정가를 내지 않음",
    })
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
    let stale = breakout_is_stale(last, entry).ok();
    let unreachable = entry_unreachable(last, entry, atr).ok();
    json!([
        {
            "gate": "STALE_BREAKOUT",
            "passed": stale.map(|stale| !stale),
            "measured_bp": bp(last, entry, last),
            "limit_bp": STALE_BREAKOUT_BP,
            "rule": "(마지막 가격 − 트리거) / 마지막 가격 ≤ 10%",
        },
        {
            "gate": "ENTRY_UNREACHABLE",
            "passed": unreachable.map(|unreachable| !unreachable),
            "measured_bp": bp(last, entry, last),
            "limit_bp": null,
            "rule": format!(
                "트리거가 마지막 가격 아래일 때 그 거리 ≤ min({REACH_ATR_PER_SESSION} ATR × {QUEUE_TTL_TRADING_DAYS}거래일, 가격의 {REACH_MAX_PERCENT_OF_PRICE}%)"
            ),
        },
    ])
}

/// Both detectors on the latest bar, with the conditions each measured.
fn detectors(d1: &[Bar]) -> Value {
    let momentum = match momentum_52w_facts(d1, None) {
        Ok(Some(facts)) => json!({
            "detector": "MOMENTUM_52W",
            "evaluated": true,
            "fired": facts.is_breakout,
            "reasons": facts.reasons(),
            "facts": {
                "close": px(facts.close),
                "high_52w": px(facts.high_52w),
                "near_high": facts.near_high,
                "bullish": facts.bullish,
                "tight_base": facts.tight_base,
                "base_cv": facts.base_cv,
                "volume_ok": facts.volume_ok,
                "vrat": facts.vrat,
            },
            "blank_reason": null,
        }),
        Ok(None) => json!({
            "detector": "MOMENTUM_52W", "evaluated": false, "fired": false, "reasons": [], "facts": null,
            "blank_reason": format!("완료 일봉 {}개 — 52주 신고가 검출은 252개(또는 양의 거래량 기준선)가 있어야 판정", d1.len()),
        }),
        Err(error) => json!({
            "detector": "MOMENTUM_52W", "evaluated": false, "fired": false, "reasons": [], "facts": null,
            "blank_reason": format!("커널 거부 — {error}"),
        }),
    };
    let rectangle = match rectangle_facts(d1, None) {
        Ok(Some(facts)) => json!({
            "detector": "RECTANGLE",
            "evaluated": true,
            "fired": facts.is_rectangle_breakout,
            "reasons": facts.reasons,
            "facts": {
                "state": facts.state.label(),
                "close": px(facts.close),
                "box_top": facts.box_top.stat(),
                "box_bottom": facts.box_bottom.stat(),
                "box_width": facts.box_width,
                "box_length_bars": facts.box_length_bars,
                "top_touches": facts.top_touches,
                "bottom_touches": facts.bottom_touches,
                "close_vs_top": facts.close_vs_top,
            },
            "blank_reason": null,
        }),
        Ok(None) => json!({
            "detector": "RECTANGLE", "evaluated": false, "fired": false, "reasons": [], "facts": null,
            "blank_reason": format!("완료 일봉 {}개 — 박스 검출은 60개와 스윙 고점·저점이 있어야 판정", d1.len()),
        }),
        Err(error) => json!({
            "detector": "RECTANGLE", "evaluated": false, "fired": false, "reasons": [], "facts": null,
            "blank_reason": format!("커널 거부 — {error}"),
        }),
    };
    json!([momentum, rectangle])
}

fn zone_json(zone: &LevelZone) -> Value {
    json!({
        "lo": px(zone.lo),
        "hi": px(zone.hi),
        "center": px(zone.center),
        "strength": zone.strength,
        "sources": zone.sources.iter().map(|source| source.name()).collect::<Vec<_>>(),
        "side": zone.side.label(),
    })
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

/// The key levels and the confluence zones nearest the price on each side.
fn levels(
    key: Option<&KeyLevels>,
    price: Fixed,
    atr: Option<AtrValue>,
    d1: &[Bar],
    market: MarketId,
) -> Value {
    let zones = zone_list(key, d1, market);
    let Some(kl) = key else {
        return json!({"key": null, "zones_above": [], "zones_below": [], "zones_at": [],
            "zones": zones,
            "blank_reason": "핵심 레벨을 만들 수 없음(주봉 달력 또는 레벨 커널)"});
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
    json!({
        "key": {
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
        },
        "atr_14": atr.map(|atr| format!("{}", atr.stat())),
        "zones_above": above.iter().take(ZONES_PER_SIDE).map(zone_json).collect::<Vec<_>>(),
        "zones_below": below.iter().take(ZONES_PER_SIDE).map(zone_json).collect::<Vec<_>>(),
        "zones_at": at_price.iter().map(zone_json).collect::<Vec<_>>(),
        "zones": zones,
        "blank_reason": null,
    })
}

/// The package's entry rules and invalidations, as declared.
fn entry_rules(ir: &NormalizedStrategyIr) -> Value {
    json!({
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
    })
}

/// The position policy's exits, as the package pins them.
fn exits(ir: &NormalizedStrategyIr) -> Value {
    let ppm = |value: u32| f64::from(value) / 1_000_000.0;
    match stock_strategy::position_policy_params(ir) {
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
    }
}

/// The planner's sizing rule (`plan.rs` "Sizing").
fn sizing() -> Value {
    json!({
        "kind": "RISK_BASED",
        "risk_budget_ref": RISK_BUDGETS[0].0,
        "risk_budget_bp": RISK_BUDGETS[0].1,
        "max_stop_width_bp": MAX_STOP_WIDTH_BP,
        "chase_cap_bp": ChaseArchetype::Breakout.cap_bp(),
        "formula": "수량 = 자본 × 0.5% × 배수 ÷ (지정가 − 손절가) · 지정가 = 트리거 × (1 + 추격 상한) · 손절 폭 8% 초과면 거부",
        "blank_reason": "수량은 러너 계좌 자본·호가·거래대금 기준으로 발주 직전에 정함 — 분석 계산은 수량을 내지 않음",
    })
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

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
    }

    #[test]
    fn the_request_grammar_is_the_instrument_grammar() {
        assert_eq!(request(Some("US"), Some(" nvda ")).unwrap().1, "NVDA");
        assert!(request(Some("JP"), Some("7203")).is_err());
        for bad in ["", ".x", "a/b", "ABCDEFGHIJKLMNOPQ"] {
            assert!(request(Some("KR"), Some(bad)).is_err(), "{bad}");
        }
    }
}
