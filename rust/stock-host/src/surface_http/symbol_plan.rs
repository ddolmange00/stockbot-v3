//! `ui.symbol_plan.v1` — 종목 조건부 계획 (`plan/STR.md` STR-24 "심볼 화면 조건부
//! 계획"): `GET /api/v1/instrument/plan?market=KR|US&symbol=` answers, for one
//! instrument, **what the runner's own S04 rule waits for, where, on what
//! evidence, with which stop and which ladder** — in sentences built from
//! code templates (no model writes a word here) and numbers the kernels
//! produced. Nothing is judged, scored or ordered here; a value no producer
//! gives is `null` with its reason.
//!
//! Read only, like `ui.scenario_request.v1` and `ui.instrument_outlook.v1`:
//! the runner's databases are opened read-only, the lake through the runner's
//! boot backfill (the outlook's cached history), and the answer says it
//! changed nothing (`read_only`).
//!
//! # Where every number comes from
//!
//! | block | value | source |
//! |---|---|---|
//! | coordinates | entry · stop · target · expiry · invalidation | the runner's open S04 candidate's scenario (`ui.runtime_instrument.v1` row) when it has one (`basis.coordinates = RUNNER_CANDIDATE`), else `scenario::evaluate` over the same completed bars (`REQUEST_EVALUATION`) — the scenario route's own answer |
//! | `now` | scenario state · candidate state · entry state · Family · grade | the scenario evaluation; the runner's candidate row and the §3-3 grade document it restated (`Display::candidate_grade`) — a non-candidate has none and says so |
//! | `wait` | trigger, arm price, chase limit, conditions | the scenario's entry; `level_respect` (`+0.1 %`), the Family chase cap (`plan.rs` `chase_archetype` — F02 = 3.0 %), the package's `can_arm` / `can_trigger` guards in words ([`CONDITION_TEXTS`]) |
//! | `wait.zone` · `stop.zone` | the support/resistance zone at the trigger / at the stop's floor | `stock_data::structure::zones` over the completed bars (the chart overlay's wire form, `chart::zone_value`), nearest within the engine's own merge tolerance |
//! | `evidence.structure` | structure sources at those zones, the latest swing break | `market_structure` (observe-only, DAT-25) |
//! | `evidence.edge` | conditional frequencies with sample size and interval | the chart's MEA-16 overlay (`chart::edge::edge_overlay`) — the instrument's own events and the committed market cross-section; observe-only, never a gate |
//! | `stop` | the stop **as the pinned package's rule computes it** | the coordinates above — V1 scenarios: floor (`base_low`) − 0.4 ATR, at least 1.0 ATR under the entry; §4-1 scenarios: the hard stop `H = X − cushion`; this module restates the formula, it never moves the stop |
//! | `invalidation_model` | `X`, `H`, the cushion, the close confirmation, EXIT_BY_AVG, the width cap on `anchor − H` (a record, [`STOP_OVER_CAP`]), the weakening record | §4-1 packages only (`SWING_PM_V3`, "Plan models" below): `X` = the scenario's structure floor (the runner's frozen `structure_floor`, or the request evaluation's `floor`), `H` = its stop, the package's `SWING_PM_V3` keys, `manage.rs` `x_broken` for the threshold. No weakening cell: the runner's §4-1 `SCENARIO_WEAKENED` is a report of its tick only, and no record of it has been written since FIX-1025 B1 retired the observation recorder (dbf72be24) — runtime generation 29 keeps no decision tape either |
//! | `ladder` | starter · main · leg 2 · leg 3 | the pinned package's plan model ("Plan models"): `SWING_3_TRANCHE_V1` = one leg, the whole 1R; `SWING_STARTER_LADDER_V1` = the runner's starter admission (the card grade, [`card_admitted`]) and `stock_strategy::swing_ladder` `decide_starter_band`, `plan_starter_ladder`; `SWING_INVALIDATION_LADDER_V1` = `plan_invalidation_ladder` ([`x_plan`]) — on the runner's own inputs (key-level supports below the price, `FEATURE.atr_14` on the price grid), shown as the active plan or, when the active version does not plan a ladder, in the `if_active` column |
//! | `reward` | target or none, TP rungs in R; §4-1: reward/risk on the planned average, a multiplier only | the coordinates and the package's position policy (`tp1_r`, `tp2_r`, trail) |
//! | `against` | what the runner itself refuses on | the runner's own rules and facts, read by [`rules_value`]: an untracked instrument, a candidate pinned to a version that is not active, the grade (unknown, missing axes, not A, undecided), an ineligible Family, a stop wider than 8 % of the chase limit (no invalidation model) |
//! | `observations` | what the desk reads — not a judgement | [`OBSERVATION_CODES`]: the desk's edge statistics (small samples, an interval under one half, a trigger zone that rejects), its zones (resistance inside the chase band or before the first take-profit — STRATEGY §4-1 enters under a resistance anyway), its structure (a bearish last swing break), stale daily bars, and the runner's own record of an X-model stop over the package's cap ([`STOP_OVER_CAP`], 2026-11-03: no refusal, 1R alone sizes it). None moves the runner's entry, sizing or refusal |
//!
//! The last price is the latest completed daily close (the lake has no
//! intraday bars), as in the scenario route; `gaps[]` says so.
//!
//! **Whose account** (desk <-> runner parity 6, lead 97 2026-10-11).
//! `basis.account` states it: the plan's quantities are always the reference
//! account's ("The §4-1 plan" below — no account is read here). The runner's
//! own account, axes and ADV cap size only its candidates, in its gate preview
//! (`ui.runtime_gates.v1`), which the desk shows under this plan; the line
//! says whether the runner holds one on the instrument (any package —
//! `runner_candidates`, the open candidates `ui.runtime_instrument.v1` reads),
//! "러너 후보 아님 — 참조 계좌 계획" when it holds none, and why it cannot
//! tell when the runner's source was not read.
//!
//! **Price basis.** The bars are the lake's completed `D1` rows read as the
//! runner's daily facts read them (`composition/derive.rs`, "The price
//! basis"), through the same functions (`scenario::lanes_on_basis`: the
//! runner's `PriceBasisBook` over the deployment's lake root, `series`,
//! `DailyLane::of`, `DailyLane::weeks_before`): a lane no corporate-action row
//! or break verdict reaches is the stored lane, bit for bit; a reached lane is
//! its DAT-13 back-adjusted view as of the request — only the factors and
//! verdicts knowable then; a US break nothing explains is pending and read
//! across, a knowable `DATA_ERROR` verdict cuts — from the bar after the
//! view's last cut, beside the view's own weeks. The request-time ATR,
//! breakout, key levels, zones, structure and edge overlay are therefore the
//! runner's across a split, and so are the coordinates of a runner candidate.
//! The view's last bar is the stored print itself, so `last_close` is the
//! stored close (`last_price_basis = D1_CLOSE`). `basis.price_basis` states
//! which (`STORED_LANE` | `ADJUSTED_VIEW` with its first bar, the bars before
//! the cut and the factor revision | `PRICE_BASIS_NOT_READ` with a gap and a
//! source file: the stored lane, which is not the runner's where a row
//! reaches it). `ui.scenario_request.v1` and `ui.instrument_outlook.v1` read
//! the same lanes, so the three never differ for one instrument.
//!
//! # The desk pattern scenario (정민님 2026-10-13 04:1x)
//!
//! `desk_pattern`: when the coordinates are not a runner candidate's, the scenarios the
//! instrument's own daily pattern draws through the runner's kernels (`desk_pattern.rs`: the
//! chart's last-bar setup verdict, `playbook::of_pair`, the active V2 package of the pair,
//! `setup_scenario_v2_at`) — `source = DESK_PATTERN`, display only, each pair or its cause; with a
//! runner candidate's scenario, `status = RUNNER_FIRST` and nothing is computed.
//!
//! # Plan models (version-aware)
//!
//! The plan is the one the package **the scenario is pinned to** declares,
//! decided as the runner decides it ([`plan_model`]): a `SWING_PM_V3` position
//! policy is the §4-1 invalidation model (`plan.rs` `x_model_of` — the
//! compiler holds it together with `SWING_SCENARIO_FACTORY_V2`,
//! `SWING_INVALIDATION_LADDER_V1` and `INVALIDATION_HARD_STOP_V1`), else a
//! starter-planning tranche policy (`plans_starter`) is the §5-2 starter
//! ladder, else one tranche. A runner candidate pinned to another version than
//! the active one is planned under its own version's registered package
//! (`read` resolves it read-only from `package_record` and re-verifies it as
//! the active set's members are), and the answer says the runner does not
//! work it (`PIN_NOT_ACTIVE`); a version that cannot be read falls back to the
//! request-time evaluation under the active package, with a gap.
//!
//! # Setup packages (review G-01, 2026-10-13)
//!
//! **Which package.** The runner's open candidates are read across every
//! scenario package of the active set ([`RunnerView::from_read`] — never only
//! the first member); the plan is the chosen candidate's package
//! (`package.selection = RUNNER_CANDIDATE`), else a package whose scenario
//! the desk recomputes (`REQUEST_EVALUATION`), else the first
//! (`FIRST_SCENARIO_PACKAGE`); `package.scenario_packages` lists them all and
//! `now.runner.candidates` every open candidate with its E · X · H.
//!
//! **A setup package** (`SETUP_SCENARIO_FACTORY_V1`, every deployed member)
//! is planned from the runner's record only (`scenario::recomputes` is
//! false; the scenario route's "Setup packages"): with a runner scenario, the
//! coordinates are its E (`wait.trigger`), X and H (`invalidation_model`,
//! `stop`), expiry and invalidations (`basis.coordinates = RUNNER_CANDIDATE`);
//! without one, `NO_PLAN` (or `NOT_READY` when the runner's source was not
//! read) with the runner's own reason ([`RunnerView::absent`]) — never a
//! recomputed scenario. The S04 breakout's chase limit, arm price, Family
//! condition and the §4-1 ladder are not stated for it (the card grade's
//! admission is: FIX-1025 C2 admits every entry kind at it): the runner prices and sizes a setup entry with its setup ladder
//! (`plan.rs` `plan_setup_ladder`), which this model does not restate yet —
//! `ladder.model = SETUP_LADDER` with the gap, `gaps[]` `ladder` and
//! `against`. The breakout recomputation path stays for the breakout
//! factories (S04 1.0.0–1.4.0 and any later breakout package); no deployed
//! member uses it today.
//!
//! # The §4-1 plan ([`x_plan`])
//!
//! The runner's starter sizing (`plan.rs` `size_starter_x`), step for step,
//! on a **reference account** — no account is read here: NAV
//! [`REFERENCE_NAV`] (raw money at the price scale), 1R = the package's risk
//! rate of it — `plan::risk_rate_ppm`, the runner's own function ([`risk_rate`]:
//! a flat policy's rate, 50 bp for `NAV_RISK_0P5PCT_V1`, or under
//! `SETUP_TYPE_RISK_TIERS_V1` the runner candidate's pair type's base, at grade
//! B and before the sector role; `package.risk_rate` states it), the notional cap the runner's
//! `NOTIONAL_CAP_PPM` (30 %), no ADV clip, every sizing axis neutral. The
//! refusals in the runner's order (`ALREADY_CROSSED_ANCHOR`,
//! `NO_INVALIDATION_LINE`, `INSIDE_INVALIDATION`, the notional cap below one share
//! — `(anchor − H) × 10⁶ > cap_ppm × anchor` is no refusal since 2026-11-03, the
//! observation [`STOP_OVER_CAP`]),
//! then `stock_strategy::swing_ladder::plan_invalidation_ladder` itself, then
//! reward/risk on the planned average (`(target − avg) / (avg − H)` under 3
//! halves the budget and plans again; no target = ×1.0). The quantities are
//! the reference account's; the screen shows their shares of the plan and the
//! planned average, which a real account reproduces up to whole-share
//! rounding (`gaps[]` `quantity`). The main entry's limit is the trigger's
//! breakout chase limit — the cap of the package's only eligible Family
//! (`F02`); another Family is not entered at all (the `FAMILY` condition).

use std::cmp::Reverse;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};

use axum::Router;
use axum::extract::rejection::QueryRejection;
use axum::extract::{Query, State};
use axum::http::HeaderMap;
use axum::response::Response;
use axum::routing::get;
use chrono::Datelike;
use serde_json::{Map, Value, json};
use stock_analysis::edge::MarketEdge;
use stock_data::bar::Bar;
use stock_data::calendar::{MarketCalendar, local_datetime, market_tz};
use stock_data::edge::stats::EDGE_STATS_RULE;
use stock_data::resample::session_interval;
use stock_data::structure::breakout::Detection;
use stock_data::structure::breakout_geometry::{LEVEL_BUFFER_BP, TRIGGER_BREAK_BUFFER_BP};
use stock_data::structure::key_levels::{KeyLevelInputs, build_key_levels};
use stock_data::structure::level_map::{KeyLevels, ZoneRole, build_structures_below};
use stock_data::structure::market_structure::{
    Depth, STRUCTURE_RULE, build_market_structure, structure_zone_evidence,
};
use stock_data::structure::zones::{ZONE_RULE, Zone, ZoneSet, build_zones};
use stock_data::tick::round_to_market_tick;
use stock_domain::arrow_schema::Timeframe;
use stock_domain::family::Family;
use stock_domain::market::MarketId;
use stock_domain::numeric::{Fixed, Price, RoundMode};
use stock_strategy::VerifiedPackage;
use stock_strategy::ir::NormalizedStrategyIr;
use stock_strategy::policy_params::PositionPolicyParams;
use stock_strategy::registry::policy::{DiscoveryKind, DiscoveryRule};
use stock_strategy::swing_ladder::{
    ApproachSide, InvalidationLadder, InvalidationLadderInput, LadderGeometry, LadderRefusal,
    StarterDecision, StarterLadderInput, decide_starter_band, plan_invalidation_ladder,
    plan_starter_ladder, split_quantities,
};

use super::analysis::chart::edge::{EdgeInput, edge_overlay};
use super::analysis::{self, COMPOSITE_KIND, bot, chart, last, read_model_in};
use super::blank;
use super::outlook::{self, px_text, reason_word, zone_px};
use super::runtime::read as runtime_db;
use super::runtime::{Answer, RuntimeConfig};
use super::scenario::{self, Evaluation, bp, feature_atr, local_date_text, px};
use super::server::AppState;
use crate::composition::derive::lane_breakout;
use crate::composition::derive_acc::walk;
use crate::composition::discovery::weeks_before;
use crate::composition::manage::US_CLOSE_JUDGEMENT_LEAD_MINUTES;
use crate::composition::plan::{
    ChaseArchetype, MAX_STOP_WIDTH_BP, NOTIONAL_CAP_PPM, RISK_BUDGETS, SETUP_TYPE_RISK_TIERS_V1,
    STARTER_LADDER_POLICIES, SetupType, chase_archetype, plans_starter,
};
use crate::legacy_import::SourceStatus;
use rusqlite::OptionalExtension;
use stock_domain::sqlite::RUNTIME_SCHEMA_VERSION;
use stock_domain::sqlite::registry;

/// `ui.symbol_plan.v1`.
pub const SYMBOL_PLAN: &str = "ui.symbol_plan.v1";
/// The starter ladder's tranche policy (`STARTER_LADDER_POLICIES[0]`) in the desk's words — what
/// a sentence and the one-tranche plan's "if active" column (`if_active.policy_name`) call it.
pub const STARTER_LADDER_WORDS: &str = "스타터 사다리 정책";
/// The template and reading-rule revision of this model (a change of any
/// sentence, rule or field bumps it).
pub const PLAN_RULE: &str = "symbol_plan.2026-10-18.1";
/// The reference account the §4-1 plan is sized on (module doc, "The §4-1
/// plan"): raw money at the price scale — 1R of it is 10¹⁰ raw units at the
/// 50 bp budget, so the kernel's whole-share floors move a tranche's share of
/// the plan by well under 0.01 %.
pub const REFERENCE_NAV: i128 = 2_000_000_000_000;
/// Parts per million in one.
const PPM: i128 = 1_000_000;
/// `plan.rs` `RR_HALF_PPM`: reward/risk under 3 halves the budget.
const RR_HALF_PPM: i128 = 500_000;
/// The authored S04 version whose capital policy first planned the starter
/// and the ladder (`strategies/packages/S04_SWING_BREAKOUT/1.1.0` — the test
/// below compiles it and checks its tranche policy). Only the tests name it:
/// the plan never shows a fixed version — the ladder version it states is the
/// active (deployed) package's own when that package plans the starter
/// ladder, and the one-tranche plan's "if active" column names the tranche
/// policy, not a package version (lead 08 2026-10-14: a retired version's
/// name must not reach the desk).
#[cfg(test)]
pub const LADDER_PACKAGE_VERSION: &str = "1.1.0";
/// [`rules_value`] `EDGE_CI_LOW`: an interval whose lower end is under this
/// share is listed among the observations (a reading rule, not a gate).
pub const CI_HALF: f64 = 0.5;
/// Basis points in one.
const BP: i128 = 10_000;

/// The package guards this module can state in words, by their exact text
/// (`[entry] can_arm` / `can_trigger` of S04 1.0.0 and 1.1.0). A guard not
/// listed is carried raw with "no template" — never guessed.
pub const CONDITION_TEXTS: [(&str, &str); 2] = [
    (
        "level_respect AND (rvol_band == 'CONFIRMED' OR rvol_band == 'SOFT_ZONE')",
        "ARM",
    ),
    (
        "resistance_break AND tick_rvol >= 2.0 AND session_turnover >= turnover_floor",
        "TRIGGER",
    ),
];

// ── the route ────────────────────────────────────────────────────────────────

type QueryPairs = Result<Query<Vec<(String, String)>>, QueryRejection>;

async fn plan_route(
    State(state): State<AppState>,
    query: QueryPairs,
    headers: HeaderMap,
) -> Response {
    read_model_in(
        super::blocking::heavy(),
        state,
        query,
        headers,
        COMPOSITE_KIND,
        SYMBOL_PLAN,
        |store, pairs, now_us| {
            let inst = analysis::instrument(last(pairs, "market"), last(pairs, "symbol"))?;
            let root = store.instrument().root().to_path_buf();
            let names = store.names();
            let inputs = outlook::Inputs {
                config: store.runtime_config(),
                root: &root,
                names: &names,
            };
            prepared_plan(&inputs, store.instrument(), &inst, now_us)
        },
    )
    .await
}

/// The plan of `inst` as the route serves it (FIX-1025 E12, `prepared`): computed now on the
/// runner's candidate when the runner holds one, else the plan kept this session, else computed on
/// this request and kept for the session (kept only when the daily index was read whole).
pub fn prepared_plan(
    inputs: &outlook::Inputs<'_>,
    reads: &analysis::InstrumentReads,
    inst: &analysis::Instrument,
    now_us: i64,
) -> Answer {
    let market = if inst.market == "US" {
        MarketId::Us
    } else {
        MarketId::Kr
    };
    let mut identity = scenario::identity(inputs.config, inputs.names, market, &inst.symbol);
    identity.insert("symbol".into(), json!(inst.symbol));
    super::prepared::serve(
        inputs.root,
        inst,
        super::prepared::Kind::Plan,
        super::prepared::runner_holds(inputs.config, inputs.names, inst, now_us),
        now_us,
        || identity.clone(),
        || super::analysis::chart::d1_whole(reads, inst.market),
        || read(inputs, reads, inst, now_us),
    )
}

/// The plan's `NOT_READY` answer: `code` and `reason` (what `source` could not give), every
/// block empty with that reason.
pub(crate) fn not_ready_plan(
    identity: &Map<String, Value>,
    instrument: &str,
    code: &str,
    source: &str,
    reason: String,
) -> Value {
    let mut out = Map::new();
    out.extend(identity.clone());
    out.insert("symbol".into(), json!(instrument));
    let mut data = json!({
        "rule": PLAN_RULE,
        "status": "NOT_READY",
        "status_reason": {"code": code, "reason": reason},
        "basis": null, "package": null,
        "summary": [{"id": "now", "text": format!("지금: 계획을 세울 수 없음 — {reason}")}],
        "now": null, "wait": null, "evidence": null, "stop": null, "invalidation_model": null, "ladder": null,
        "reward": null, "invalidation": [], "expiry": null, "against": [], "observations": [],
        "chart": {"lines": [], "zones": []},
        "rules": rules_value(), "gaps": [],
    });
    if let Value::Object(map) = &mut data {
        for (k, v) in out {
            map.insert(k, v);
        }
    }
    let text = format!("계획을 세울 수 없음({code}) — {reason}");
    let why = match code {
        "NO_SCENARIO_PACKAGE" => blank::not_applicable(text),
        // The batch's answer is not there yet (`prepared`): not a read failure, and no code in
        // the sentence.
        "PREPARED_NOT_READY" | "PREPARED_RUNNER_CLOSED" => {
            blank::not_ready(format!("계획을 세울 수 없음 — {reason}"), None, None, "")
        }
        _ => blank::error(text, source, &reason, None),
    };
    blank::reason_nulls(&mut data, |_key: &str| why.clone());
    data
}

/// The route, merged into the server's router.
pub fn routes() -> Router<AppState> {
    Router::new().route("/api/v1/instrument/plan", get(plan_route))
}

// ── the runner's side ───────────────────────────────────────────────────────

/// What the runner holds for the instrument, as `ui.runtime_instrument.v1`
/// reads it: its open candidate of any deployed scenario package (the one
/// with a scenario first, in the cards' order — expiry soonest, then id) and
/// the grade document restated for it (review G-01, 2026-10-13: every
/// scenario package of the active set, never only the first).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RunnerView {
    /// `READY` | `NOT_READY` | `NOT_CONFIGURED` | `UNREADABLE`.
    pub status: String,
    pub blank_reason: Option<String>,
    pub tracked: Option<bool>,
    pub tracked_blank_reason: Option<String>,
    /// The candidate row (`runtime::candidate_row` + display decoration).
    pub candidate: Option<Value>,
    /// Every open candidate row of the scenario packages read, in the
    /// runner's order (the chosen one among them); `None` = not read.
    pub candidates: Option<Vec<Value>>,
    /// The scenario packages' most recently closed candidate row, when the
    /// runner holds no open one (its terminal reason is the honest "why no
    /// scenario"); `None` = none closed, or not read.
    pub closed: Option<Value>,
    /// The candidate's grade document (`bot::Detailed::grades`; blank with its cause since
    /// runtime generation 29 keeps none).
    pub grade: Option<Value>,
    /// The runner's session X-1 floor for the instrument
    /// (`ui.runtime_instrument.v1` `session_floor`, a published
    /// `runner_session_floor` row); `None` when it published none.
    pub floor: Option<Value>,
    /// Every open candidate the runner holds on the instrument, any package
    /// (`ui.runtime_instrument.v1` `open`), by id; `None` = not read.
    pub open: Option<Vec<String>>,
}

impl RunnerView {
    /// No runner facts, and why.
    pub fn unavailable(status: &str, reason: String) -> RunnerView {
        RunnerView {
            status: status.to_string(),
            blank_reason: Some(reason),
            ..RunnerView::default()
        }
    }

    /// From a `ui.runtime_instrument.v1` `data` and its grade documents: the
    /// open and closed rows of the packages `strategy_ids` (the active set's
    /// scenario packages, `scenario::scenario_packages`) — another
    /// strategy's row (an accumulation candidate) is never the plan's.
    pub fn from_read(
        data: &Value,
        grades: &BTreeMap<String, Value>,
        strategy_ids: &[&str],
    ) -> Self {
        let source = &data["runtime_source"];
        let ready = source["status"].as_str() == Some("READY");
        let open = rows_of_packages(&data["open"], strategy_ids);
        let candidate = open
            .iter()
            .find(|row| row["scenario"].is_object())
            .or_else(|| open.first())
            .map(|row| (*row).clone());
        let grade = candidate
            .as_ref()
            .and_then(|row| row["candidate_id"].as_str())
            .and_then(|id| grades.get(id))
            .cloned();
        RunnerView {
            status: source["status"].as_str().unwrap_or("NOT_READY").to_string(),
            blank_reason: source["blank_reason"].as_str().map(str::to_string),
            tracked: data["tracked"].as_bool(),
            tracked_blank_reason: data["tracked_blank_reason"].as_str().map(str::to_string),
            candidate,
            candidates: ready.then(|| open.iter().map(|row| (*row).clone()).collect()),
            closed: rows_of_packages(&data["closed"], strategy_ids)
                .first()
                .filter(|_| ready && open.is_empty())
                .map(|row| (*row).clone()),
            grade,
            floor: (data["session_floor"]["status"].as_str() == Some("READY"))
                .then(|| data["session_floor"].clone()),
            open: (source["status"].as_str() == Some("READY")).then(|| {
                data["open"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|row| row["candidate_id"].as_str().map(str::to_string))
                    .collect()
            }),
        }
    }

    /// The version the candidate's package pin names (`strategy_version`).
    pub fn pinned_version(&self) -> Option<&str> {
        self.candidate
            .as_ref()
            .and_then(|row| row["strategy_version"].as_str())
    }

    /// The chosen candidate's package (`strategy_id`).
    pub fn strategy_id(&self) -> Option<&str> {
        self.candidate
            .as_ref()
            .and_then(|row| row["strategy_id"].as_str())
    }

    /// The chosen candidate's scenario, when the runner built one.
    pub fn scenario(&self) -> Option<&Value> {
        self.candidate
            .as_ref()
            .and_then(|row| row.get("scenario"))
            .filter(|s| s.is_object())
    }

    /// Why the runner holds no scenario on the instrument, from its own facts
    /// (`status`, verdict code, reason) — never a recomputed one:
    /// [`RUNNER_NOT_READY`] (its source was not read), [`NOT_TRACKED`]
    /// (outside its universe), [`RUNNER_OBSERVING`] (open candidates, none
    /// with a scenario yet), [`RUNNER_CLOSED`] (the last candidate closed,
    /// with its terminal reason) or [`NO_RUNNER_CANDIDATE`].
    pub fn absent(&self) -> (&'static str, &'static str, String) {
        if self.status != "READY" {
            let reason = self
                .blank_reason
                .clone()
                .unwrap_or_else(|| format!("러너 원천 {}", self.status));
            return ("NOT_READY", RUNNER_NOT_READY, reason);
        }
        if self.tracked == Some(false) {
            let reason = self
                .tracked_blank_reason
                .clone()
                .unwrap_or_else(|| "러너 유니버스 밖 종목 — 러너가 보지 않음".to_string());
            return ("NO_SCENARIO", NOT_TRACKED, reason);
        }
        let open = self.candidates.as_deref().unwrap_or_default();
        if !open.is_empty() {
            // No package ids in the sentence (the desk's summary contract, G1): each candidate's
            // strategy and state are in `now.runner.candidates`, which the desk names.
            return (
                "NO_SCENARIO",
                RUNNER_OBSERVING,
                format!(
                    "러너 열린 후보 {}건 — 아직 시나리오 없음(발견·관찰 단계)",
                    open.len()
                ),
            );
        }
        if let Some(row) = &self.closed {
            return (
                "NO_SCENARIO",
                RUNNER_CLOSED,
                format!(
                    "러너 열린 후보 없음 — 최근 후보 종결({}{})",
                    str_of(row, "terminal_reason").map_or_else(
                        || "후보 행에 종결 사유 칸 없음".to_string(),
                        |code| registry_words(code, &["candidate", "scenario"])
                    ),
                    str_of(row, "ended_at").map_or(String::new(), |at| format!(", {at}"))
                ),
            );
        }
        (
            "NO_SCENARIO",
            NO_RUNNER_CANDIDATE,
            "러너 후보 기록 없음 — 배포된 시나리오 패키지 어느 것도 이 종목에서 후보를 열지 않음"
                .to_string(),
        )
    }

    /// `runner_scenarios` of `ui.scenario_request.v1` and `ui.symbol_plan.v1`
    /// `now.runner.candidates`: every open candidate of the scenario packages
    /// as the runner recorded it — package, version, scope, state, and its
    /// scenario's E · X · H, target and expiry (`expired` against `now_ns`)
    /// — beside why there is none when there is none.
    pub fn block(&self, now_ns: i64) -> Value {
        let (status, code, reason) = match self.scenario() {
            Some(_) => ("SCENARIO", RUNNER_SCENARIO, String::new()),
            None => self.absent(),
        };
        let mut out = json!({
            "source": "RUNTIME",
            "status": self.status,
            "blank_reason": self.blank_reason,
            "candidate_id": self.candidate.as_ref().and_then(|row| row.get("candidate_id")).cloned(),
            "candidates": self.candidates.as_ref().map(|rows| {
                rows.iter().map(|row| candidate_summary(row, now_ns)).collect::<Vec<_>>()
            }),
            "verdict": {
                "status": status,
                "code": code,
                "reason": if reason.is_empty() { Value::Null } else { json!(reason) },
            },
        });
        let (_, _, absent) = self.absent();
        blank::reason_nulls(&mut out, |key: &str| match key {
            _ if self.status != "READY" => blank::unjudgeable(
                format!("러너 원천을 읽지 못함 — {absent}"),
                "러너 상태 DB(runtime.sqlite)",
                "읽지 못함",
            ),
            "candidate_id" if self.candidate.is_none() => blank::not_applicable(absent.clone()),
            _ => missing_value(key, "러너 시나리오 블록"),
        });
        if let Some(verdict) = out.get_mut("verdict") {
            blank::reason_nulls(verdict, |key: &str| match key {
                "reason" => blank::not_applicable(
                    "러너 후보 시나리오가 있음 — 사유는 시나리오가 없을 때만 싣는다",
                ),
                _ => missing_value(key, "러너 시나리오 판정"),
            });
        }
        out
    }
}

/// `verdict.code`: the answer's scenario is the runner's open candidate's
/// (its record, not a recomputation).
pub const RUNNER_SCENARIO: &str = "RUNNER_SCENARIO";
/// `verdict.code`: the runner's source was not read.
pub const RUNNER_NOT_READY: &str = "RUNNER_NOT_READY";
/// `verdict.code`: the instrument is outside the runner's universe.
pub const NOT_TRACKED: &str = "NOT_TRACKED";
/// `verdict.code`: open candidates, none with a scenario yet.
pub const RUNNER_OBSERVING: &str = "RUNNER_OBSERVING";
/// `verdict.code`: no open candidate; the last one closed.
pub const RUNNER_CLOSED: &str = "RUNNER_CLOSED";
/// `verdict.code`: the runner never opened a candidate on the instrument.
pub const NO_RUNNER_CANDIDATE: &str = "NO_RUNNER_CANDIDATE";

/// The rows of `rows` (a `ui.runtime_instrument.v1` candidate list) whose
/// package is one of `strategy_ids`, in their order.
fn rows_of_packages<'v>(rows: &'v Value, strategy_ids: &[&str]) -> Vec<&'v Value> {
    rows.as_array()
        .into_iter()
        .flatten()
        .filter(|row| {
            row["strategy_id"]
                .as_str()
                .is_some_and(|id| strategy_ids.contains(&id))
        })
        .collect()
}

/// One open runner candidate as the answers list it: its package, version,
/// structural scope and states, and its scenario's coordinates as the runner
/// froze them — `entry` = E, `structure_floor` = X, `stop` = H.
pub fn candidate_summary(row: &Value, now_ns: i64) -> Value {
    let scenario = row.get("scenario").filter(|s| s.is_object()).map(|s| {
        let mut out = json!({
            "scenario_id": s.get("scenario_id").cloned(),
            "entry": s.get("entry").cloned(),
            "structure_floor": s.get("structure_floor").cloned(),
            "stop": s.get("stop").cloned(),
            "target": s.get("target").cloned(),
            "wait_label": s.get("wait_label").cloned(),
            "expiry_at": s.get("expiry_at").cloned(),
            "expired": rfc3339_ns(&s["expiry_at"]).map(|ns| ns <= now_ns),
        });
        reason_summary_scenario(&mut out, s);
        out
    });
    let mut out = json!({
        "candidate_id": row.get("candidate_id").cloned(),
        "strategy_id": row.get("strategy_id").cloned(),
        "strategy_version": row.get("strategy_version").cloned(),
        "structural_scope": row.get("structural_scope").cloned(),
        "state": row.get("state").cloned(),
        "entry_state": row.get("entry_state").cloned(),
        "last_why_not": row.get("last_why_not").cloned(),
        "scenario": scenario,
    });
    reason_summary(&mut out, row);
    out
}

// ── SB-52: why a cell is blank ──────────────────────────────────────────────
//
// Every builder below puts `<field>_blank_reason` beside each null it writes, from the state
// that left it blank: the runner's own row reasons first (`runtime::candidate_row` reasons every
// null it writes), the plan model, the coordinates' source, the kernels' facts. A block another
// module builds and this one embeds (the zone wire form, the request evaluation's detection) is
// reasoned where it is embedded; a reason already there is kept.

/// The reason the runner's row gave for its blank `key` (`runtime::candidate_row` writes one
/// beside every null), when it gave one.
fn own_reason(row: &Value, key: &str) -> Option<Value> {
    row.get(format!("{key}_blank_reason").as_str())
        .filter(|why| !why.is_null())
        .cloned()
}

/// A column the row behind a cell does not carry at all — a row of another shape than its
/// producer writes; names the row and the column.
fn missing_column(key: &str, source: &str) -> Value {
    blank::unjudgeable(format!("{source}에 {key} 칸이 없음"), source, "칸 없음")
}

/// The defensive line for a blank cell no arm names: its source and its field.
fn missing_value(key: &str, source: &str) -> Value {
    blank::unjudgeable(
        format!("{source} 의 {key} 값이 비어 있음"),
        source,
        "값 없음",
    )
}

/// Why each blank cell of a [`candidate_summary`] row is blank: the runner row's own reason; a
/// column the row does not carry; else the stage the candidate has not reached (no scenario =
/// before SCENARIO_READY: no entry state, no refusal).
fn reason_summary(out: &mut Value, row: &Value) {
    let ready = row.get("scenario").is_some_and(Value::is_object);
    blank::reason_nulls(out, |key: &str| {
        if let Some(why) = own_reason(row, key) {
            return why;
        }
        match key {
            _ if row.get(key).is_none() => missing_column(key, "러너 후보 행"),
            "entry_state" | "last_why_not" if !ready => blank::not_applicable(
                "시나리오 준비(SCENARIO_READY) 전 — 진입 상태·진입 거절 기록 없음",
            ),
            "last_why_not" => blank::not_applicable("진입을 거절한 기록 없음"),
            "scenario" => blank::not_applicable(
                "시나리오 준비(SCENARIO_READY) 전 — 러너가 아직 이 후보의 시나리오를 만들지 않음",
            ),
            _ => missing_value(key, "러너 후보 행"),
        }
    });
}

/// Why each blank cell of a [`candidate_summary`] scenario is blank: the runner row's own reason
/// (`runtime::candidate_row` reasons its scenario's nulls), else what the frozen scenario does not
/// hold — no X (not a structure scenario), no target (trail), no stop (accumulation).
fn reason_summary_scenario(out: &mut Value, scenario: &Value) {
    blank::reason_nulls(out, |key: &str| {
        if let Some(why) = own_reason(scenario, key) {
            return why;
        }
        match key {
            "expired" if scenario["expiry_at"].is_null() => blank::unjudgeable(
                "러너 시나리오에 만료 시각(expiry_at)이 없어 만료 여부를 판정하지 못함",
                "러너 후보 행의 시나리오 expiry_at",
                "값 없음",
            ),
            "expired" => blank::unjudgeable(
                "러너 시나리오의 만료 시각(expiry_at)을 RFC 3339 로 읽지 못함",
                "러너 후보 행의 시나리오 expiry_at",
                "형식 오류",
            ),
            _ if scenario.get(key).is_none() => missing_column(key, "러너 후보 행의 시나리오"),
            "structure_floor" => blank::not_applicable(
                "이 시나리오는 구조 무효선 X 를 얼리지 않음 — 구조 시나리오(SWING_SCENARIO_FACTORY_V2) 아님",
            ),
            "target" => blank::not_applicable("추적(trail) 모드 시나리오 — 고정 목표가 없음"),
            "stop" => blank::not_applicable("적립(ACCUMULATE) 시나리오 — 구조 손절가 없음"),
            _ => missing_value(key, "러너 후보 행의 시나리오"),
        }
    });
}

/// An RFC 3339 instant in nanoseconds.
pub(super) fn rfc3339_ns(value: &Value) -> Option<i64> {
    value
        .as_str()
        .and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok())
        .and_then(|t| t.timestamp_nanos_opt())
}

// ── the plan model ──────────────────────────────────────────────────────────

/// The §4-1 keys of a `SWING_PM_V3` package the plan states.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct XRules {
    /// `stop_width_cap_pct`, ppm of the anchor.
    pub width_cap_ppm: u32,
    /// `hard_stop_cushion_atr`, ppm of the ATR.
    pub cushion_atr_ppm: u32,
    /// `invalidation_confirm_tf` (`D1`).
    pub confirm_tf: &'static str,
    /// `invalidation_confirm_bars`.
    pub confirm_bars: u32,
    /// `invalidation_confirm_buffer_bps`.
    pub confirm_buffer_bps: u32,
    /// The §4-1 ladder its tranche policy pins, as the runner reads it (`plan.rs`
    /// `ladder_geometry_of`, FIX-1025 H2): `SWING_INVALIDATION_LADDER_V2` = V2 (legs clear of the
    /// tranche above by 0.75 ATR, 2:1:1), else V1.
    pub geometry: LadderGeometry,
}

/// The §4-1 ladder geometry `ir`'s tranche policy pins (the kernel's `LadderGeometry::of_tranche`,
/// V1 for any other policy — the runner's `plan.rs` `ladder_geometry_of`).
pub fn ladder_geometry_of(ir: &NormalizedStrategyIr) -> LadderGeometry {
    match &ir.capital_policy {
        stock_domain::capital::CapitalPolicy::RiskBased {
            tranche_policy_ref, ..
        } => LadderGeometry::of_tranche(tranche_policy_ref).unwrap_or(LadderGeometry::V1),
        _ => LadderGeometry::V1,
    }
}

/// How the pinned package plans its entry (module doc, "Plan models").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlanModel {
    /// `SWING_PM_V3`: the §4-1 invalidation model.
    XModel(XRules),
    /// A starter-planning tranche policy (`SWING_STARTER_LADDER_V1`).
    StarterLadder,
    /// One tranche, the whole 1R at the trigger.
    OneTranche,
}

impl PlanModel {
    /// Stable contract string.
    pub const fn code(self) -> &'static str {
        match self {
            PlanModel::XModel(_) => "X_MODEL",
            PlanModel::StarterLadder => "STARTER_LADDER",
            PlanModel::OneTranche => "ONE_TRANCHE",
        }
    }
}

/// The plan model of `ir`, decided as the runner decides it (`plan.rs`
/// `x_model_of`, then `plans_starter`).
pub fn plan_model(ir: &NormalizedStrategyIr) -> PlanModel {
    if let Ok(params) = stock_strategy::position_policy_params(ir)
        && let Some(v3) = params.invalidation_model()
    {
        return PlanModel::XModel(XRules {
            width_cap_ppm: v3.stop_width_cap_ppm(),
            cushion_atr_ppm: v3.hard_stop_cushion_atr_ppm(),
            confirm_tf: v3.invalidation_confirm_tf().code(),
            confirm_bars: v3.invalidation_confirm_bars(),
            confirm_buffer_bps: v3.invalidation_confirm_buffer_bps(),
            geometry: ladder_geometry_of(ir),
        });
    }
    if plans_starter(&ir.capital_policy) {
        PlanModel::StarterLadder
    } else {
        PlanModel::OneTranche
    }
}

// ── the package's 1R rate (one backend function) ────────────────────────────

/// `risk_rate.basis`: the rate is the package's (or its pair's) base at grade B, before the
/// card's grade step and the sector role (b0, T1.4) — never an entry's actual risk.
pub const RISK_RATE_BASIS: &str = "PACKAGE_BASE_GRADE_B";

/// A package's 1R rate as the runner's own labels read it (`plan::risk_rate`, whose `.ppm` is
/// `plan::risk_rate_ppm` — the one function; the desk keeps no copy of the rate table and judges
/// no setup type).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RiskRate {
    /// The package's `risk_budget_policy_ref`.
    pub policy_id: String,
    /// `true` = `SETUP_TYPE_RISK_TIERS_V1` (the rate is the pair's setup type's base);
    /// `false` = a flat rate (`RISK_BUDGETS`).
    pub tiers: bool,
    /// ppm of the capital base, at grade B, before the sector role.
    pub ppm: i64,
    /// The candidate scope the setup type was read on; `None` = the rate does not depend on one.
    pub scope: Option<String>,
    /// The setup type whose base the rate is (`plan::risk_rate`, `SetupType::of_pair` — the
    /// planner's one judgement); `None` for a flat rate.
    pub setup_type: Option<SetupType>,
}

/// A setup type as the desk states it: `(code, plain name)` — `T_I` · `T_II` · `T_III` and the
/// FLOW-1018 §1-4 words (the capital link's label is `SetupType::label`).
pub const fn setup_type_words(setup_type: SetupType) -> (&'static str, &'static str) {
    match setup_type {
        SetupType::Immediate => ("T_I", "T-I 즉시 반응형"),
        SetupType::LimitSingle => ("T_II", "T-II 지정가 단일 진입"),
        SetupType::Accumulation => ("T_III", "T-III 매집형 분할 사다리"),
    }
}

/// Why a package has no 1R rate here.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RiskRateGap {
    /// The capital policy is not `RISK_BASED` (its kind, as the IR spells it).
    NotRiskBased(&'static str),
    /// A risk policy the runner has no rate for (`UNSUPPORTED_RISK_BUDGET`): its id.
    Unsupported(String),
    /// `SETUP_TYPE_RISK_TIERS_V1` on a setup package, with no candidate pair of the package's
    /// rule to read the setup type on (`risk_rate_ppm` would take T-I for a scope it does not
    /// know): the policy id.
    PairUnknown(String),
}

/// The risk policies the runner has a rate for, by id (`plan.rs` `RISK_BUDGETS` and
/// `SETUP_TYPE_RISK_TIERS_V1`).
pub fn known_risk_policies() -> Vec<&'static str> {
    RISK_BUDGETS
        .iter()
        .map(|(id, _)| *id)
        .chain(std::iter::once(SETUP_TYPE_RISK_TIERS_V1))
        .collect()
}

/// A 1R policy in the desk's words (a sentence names no raw policy id).
pub const fn risk_policy_words(tiers: bool) -> &'static str {
    if tiers {
        "셋업 유형별 1R 정책"
    } else {
        "평평한 1R 정책"
    }
}

/// The 1R rate of `ir` for a candidate of `scope` in `market` — `plan::risk_rate` (its `.ppm` is
/// `plan::risk_rate_ppm`, the function the runner's labels call, `composition/runner.rs` notional
/// cap), with the setup type it is the base of. A setup package
/// under the tier policy is read only on a scope its discovery rule owns; any other package's
/// rate does not depend on the scope.
///
/// # Errors
///
/// [`RiskRateGap`]: not `RISK_BASED`, a policy with no rate, or the tier policy without a pair.
pub fn risk_rate(
    ir: &NormalizedStrategyIr,
    scope: Option<&str>,
    market: MarketId,
) -> Result<RiskRate, RiskRateGap> {
    let policy_id = match &ir.capital_policy {
        stock_domain::capital::CapitalPolicy::RiskBased {
            risk_budget_policy_ref,
            ..
        } => risk_budget_policy_ref.as_str(),
        stock_domain::capital::CapitalPolicy::TargetWeight { .. } => {
            return Err(RiskRateGap::NotRiskBased("TARGET_WEIGHT"));
        }
        stock_domain::capital::CapitalPolicy::FixedNotional { .. } => {
            return Err(RiskRateGap::NotRiskBased("FIXED_NOTIONAL"));
        }
    };
    let tiers = policy_id == SETUP_TYPE_RISK_TIERS_V1;
    let scope = scope.filter(|scope| !scope.is_empty());
    let setup_rule = ir
        .discovery
        .policy_ref
        .as_ref()
        .and_then(DiscoveryRule::of)
        .filter(|rule| rule.kind() == DiscoveryKind::Setups);
    if tiers
        && let Some(rule) = setup_rule
        && !scope.is_some_and(|scope| rule.owns_scope(scope))
    {
        return Err(RiskRateGap::PairUnknown(policy_id.to_string()));
    }
    let found = crate::composition::plan::risk_rate(ir, scope.unwrap_or(""), market)
        .ok_or_else(|| RiskRateGap::Unsupported(policy_id.to_string()))?;
    Ok(RiskRate {
        policy_id: policy_id.to_string(),
        tiers,
        ppm: found.ppm,
        scope: if tiers && setup_rule.is_some() {
            scope.map(str::to_string)
        } else {
            None
        },
        setup_type: found.setup_type,
    })
}

/// The structural scope of the runner candidate a plan reads (`None` = no candidate).
pub fn candidate_scope(runner: &RunnerView) -> Option<&str> {
    runner
        .candidate
        .as_ref()
        .and_then(|row| str_of(row, "structural_scope"))
}

/// Why a plan has no 1R rate, in the desk's words (no raw policy id — the `risk_rate` block holds
/// it).
pub fn risk_gap_words(gap: &RiskRateGap) -> String {
    match gap {
        RiskRateGap::NotRiskBased(_) => {
            "패키지 자본 정책이 위험 기준이 아님 — 1R 이 없어 계획을 세우지 않음".to_string()
        }
        RiskRateGap::Unsupported(_) => format!(
            "패키지의 1R 예산 정책이 러너 예산표({} · {})에 없음 — 러너도 이 진입을 거부, 계획을 세우지 않음",
            risk_policy_words(false),
            risk_policy_words(true)
        ),
        RiskRateGap::PairUnknown(_) => format!(
            "{}은 셋업 쌍의 유형마다 기준이 다름 — 이 패키지의 셋업 쌍인 러너 후보가 없어 계획을 세우지 않음",
            risk_policy_words(true)
        ),
    }
}

/// The `risk_rate` evidence block of [`risk_rate`]'s answer: the policy, the rate in ppm and bp,
/// the flat rate or the setup type's base, the scope it was read on and its basis — every `null`
/// with its reason.
pub fn risk_rate_json(rate: &Result<RiskRate, RiskRateGap>) -> Value {
    let ok = rate.as_ref().ok();
    let (policy_id, kind) = match rate {
        Ok(found) => (
            Some(found.policy_id.clone()),
            Some(if found.tiers {
                "SETUP_TYPE_TIERS"
            } else {
                "FLAT"
            }),
        ),
        Err(RiskRateGap::PairUnknown(id)) => (Some(id.clone()), Some("SETUP_TYPE_TIERS")),
        Err(RiskRateGap::Unsupported(id)) => (Some(id.clone()), None),
        Err(RiskRateGap::NotRiskBased(_)) => (None, None),
    };
    let tiers = kind == Some("SETUP_TYPE_TIERS");
    let ppm = ok.map(|found| found.ppm);
    let setup_type = ok.and_then(|found| found.setup_type);
    // Every base the runner knows is whole bp at grade B (50 · 150 · 125 · 100): exact.
    let whole_bp = ppm.filter(|ppm| ppm % 100 == 0).map(|ppm| ppm / 100);
    let mut out = json!({
        "policy_id": policy_id,
        "policy_kind": kind,
        "policy_name": kind.map(|_| risk_policy_words(tiers)),
        "rate_ppm": ppm,
        "rate_bp": whole_bp,
        "flat_bp": whole_bp.filter(|_| !tiers),
        "setup_risk_base_ppm": ppm.filter(|_| tiers),
        "setup_risk_type": setup_type.map(|t| setup_type_words(t).0),
        "setup_risk_type_name": setup_type.map(|t| setup_type_words(t).1),
        "setup_risk_type_label": setup_type.map(SetupType::label),
        "structural_scope": ok.and_then(|found| found.scope.clone()),
        "basis": RISK_RATE_BASIS,
        "basis_label": if tiers { "기준(등급 B · 역할 전)" } else { "기준(등급 B)" },
        "basis_text": if tiers {
            "패키지 셋업 쌍의 유형 기준 — 실제 진입의 1R 은 계획기가 카드 등급 한 단계와 섹터 역할(같은 틱 경합이 정함)을 더해 정하고 체결된 진입의 자본 링크에 적음 — 이 값은 진입의 실제 위험이 아님"
        } else {
            "패키지의 평평한 비율 — 실제 진입의 1R 은 계획기가 카드 등급 한 단계를 더해 정하고 체결된 진입의 자본 링크에 적음 — 이 값은 진입의 실제 위험이 아님"
        },
        "known_policies": known_risk_policies(),
        "source": "plan::risk_rate(러너 라벨과 같은 함수 — 비율과 셋업 유형)",
    });
    let known = known_risk_policies().join(" · ");
    blank::reason_nulls(&mut out, |key: &str| match (key, rate) {
        (_, Err(RiskRateGap::NotRiskBased(policy))) => blank::not_applicable(format!(
            "자본 정책이 {} — 1R 위험 예산 없음",
            if *policy == "TARGET_WEIGHT" {
                "목표 비중(TARGET_WEIGHT)"
            } else {
                "고정 금액(FIXED_NOTIONAL)"
            }
        )),
        (_, Err(RiskRateGap::Unsupported(id))) => blank::unjudgeable(
            format!(
                "UNSUPPORTED_RISK_BUDGET: 위험 예산 정책 {id} 는 러너 예산표에 없음(아는 정책 {known}) — 계획기는 이 패키지의 진입을 거부"
            ),
            "패키지 IR capital_policy.risk_budget_policy_ref",
            "예산 표에 없음",
        ),
        ("flat_bp", Err(RiskRateGap::PairUnknown(_))) => {
            blank::not_applicable("셋업 유형별 1R 정책 — 평평한 비율 없음")
        }
        (_, Err(RiskRateGap::PairUnknown(_))) => blank::unjudgeable(
            "셋업 유형별 1R 정책은 셋업 쌍의 유형마다 기준이 다름 — 이 패키지 발견 규칙의 셋업 쌍인 러너 후보가 없어 비율을 정하지 않음",
            "러너 후보 structural_scope",
            "쌍 없음",
        ),
        ("rate_bp", Ok(_)) => {
            blank::not_applicable("기준이 bp 정수가 아님 — rate_ppm 이 정확한 값")
        }
        ("flat_bp", Ok(_)) => blank::not_applicable("셋업 유형별 1R 정책 — 평평한 비율 없음"),
        ("setup_risk_base_ppm", Ok(_)) => {
            blank::not_applicable("평평한 1R 정책 — 셋업 유형 기준 없음(자본 링크에도 적지 않음)")
        }
        ("setup_risk_type" | "setup_risk_type_name" | "setup_risk_type_label", Ok(found))
            if found.tiers =>
        {
            blank::unjudgeable(
                "러너 함수가 셋업 유형별 1R 정책의 비율에 유형을 싣지 않음",
                "plan::risk_rate setup_type",
                "유형 없음",
            )
        }
        ("setup_risk_type" | "setup_risk_type_name" | "setup_risk_type_label", Ok(_)) => {
            blank::not_applicable("평평 정책 — 유형 없음")
        }
        ("structural_scope", Ok(_)) => {
            blank::not_applicable("이 패키지의 비율은 셋업 쌍에 기대지 않음")
        }
        _ => missing_value(key, "패키지 1R 비율"),
    });
    out
}

// ── the §4-1 plan ───────────────────────────────────────────────────────────

/// What [`x_plan`] reads — the runner's starter inputs (`plan.rs`
/// `size_starter_x`) and the account it is sized on.
#[derive(Clone, Copy, Debug)]
pub struct XPlanInput<'a> {
    pub market: MarketId,
    /// The scenario's entry (the anchor).
    pub trigger: Price,
    /// The scenario's stop: the hard stop `H`.
    pub hard_stop: Price,
    /// The scenario's structure floor: the invalidation line `X`.
    pub x: Option<Price>,
    /// The starter's limit, on the tick grid.
    pub starter_limit: Price,
    /// The main entry's limit (the trigger's chase limit); `None` = none.
    pub main_limit: Option<Price>,
    pub target: Option<Price>,
    /// Support levels below the starter (raw).
    pub supports_below: &'a [i128],
    /// Daily ATR on the price grid (raw).
    pub atr: Option<i128>,
    pub rules: XRules,
    /// The 1R rate, ppm of NAV — the package's base ([`risk_rate`], `plan::risk_rate_ppm`), as
    /// the runner's starter sizing takes it (`plan.rs` `size_starter_x` `risk_ppm`).
    pub risk_ppm: u32,
    /// NAV (raw money at the price scale).
    pub nav: i128,
    /// The notional one order may take (raw money); `None` = not clipped.
    pub order_cap: Option<i128>,
}

/// [`x_plan`]'s plan.
#[derive(Clone, Debug, PartialEq)]
pub struct XPlan {
    /// The kernel's plan at the final budget.
    pub ladder: InvalidationLadder,
    /// 1R after the reward/risk multiplier (raw money).
    pub budget_1r: i128,
    /// The notional cap (raw money).
    pub notional_cap: i128,
    /// The reward/risk multiplier, ppm (1.0 or 0.5).
    pub rr_mult_ppm: i128,
    /// `(target − avg) / (avg − H)` on the first plan's average; `None`
    /// without a target.
    pub rr: Option<f64>,
}

/// Why [`x_plan`] plans nothing: the runner's refusal code and the sentence.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct XRefusal {
    pub code: String,
    pub text: String,
}

fn x_refusal(code: &str, text: String) -> XRefusal {
    XRefusal {
        code: code.to_string(),
        text,
    }
}

/// §4-1 width over the package's cap (`plan.rs` `x_width_over`, the same exact
/// comparison): `(anchor − H) × 10⁶ > cap_ppm × anchor` — recorded by the runner, not refused
/// (정민님 2026-11-03).
pub fn x_too_wide(anchor: Price, hard_stop: Price, cap_ppm: u32) -> bool {
    let anchor_raw = i128::from(anchor.raw());
    (anchor_raw - i128::from(hard_stop.raw())) * PPM > i128::from(cap_ppm) * anchor_raw
}

/// The runner's §4-1 starter plan (`plan.rs` `size_starter_x`) over
/// `input` — module doc, "The §4-1 plan". The ladder is
/// `plan_invalidation_ladder`'s; nothing of it is recomputed here.
pub fn x_plan(input: &XPlanInput<'_>) -> Result<XPlan, XRefusal> {
    let market = input.market;
    let limit = input.starter_limit;
    let trigger = input.trigger;
    let stop = input.hard_stop;
    if limit.scale() != trigger.scale() || limit.raw() >= trigger.raw() {
        return Err(x_refusal(
            "ALREADY_CROSSED_ANCHOR",
            format!(
                "스타터 가격 {}이 트리거 {} 아래가 아님 — 스타터·사다리는 트리거 아래에서만",
                money(market, limit),
                money(market, trigger)
            ),
        ));
    }
    let Some(x) = input.x else {
        return Err(x_refusal(
            "NO_INVALIDATION_LINE",
            "시나리오에 무효화선 X 가 없음 — 러너는 X 없는 계획을 세우지 않음".to_string(),
        ));
    };
    if !(stop.raw() < x.raw() && x.raw() < limit.raw()) {
        return Err(x_refusal(
            "INSIDE_INVALIDATION",
            format!(
                "스타터 가격 {}이 무효화선 X {} 위가 아님 — X 아래 자리는 무효화 구간이라 사지 않음",
                money(market, limit),
                money(market, x)
            ),
        ));
    }
    // 정민님 2026-11-03: a hard stop over the package's cap is no refusal — the runner plans on it,
    // sized on 1R alone, and records it (`plan.rs` `x_width_over`); the screen's observation says so.
    let limit_raw = i128::from(limit.raw());
    // `nav × ppm × mult / 10¹²` — for a flat rate the same floor as v1's `nav × bp × mult / 10¹⁰`.
    let budget_for =
        |mult_ppm: i128| input.nav * i128::from(input.risk_ppm) * mult_ppm / (PPM * PPM);
    let cap = input.nav * i128::from(NOTIONAL_CAP_PPM) / PPM;
    if cap / limit_raw < 1 {
        return Err(x_refusal(
            "NOTIONAL_CAP",
            format!(
                "종목당 한도로 스타터 가격 {}에 1주도 못 삼",
                money(market, limit)
            ),
        ));
    }
    if let Some(order_cap) = input.order_cap
        && order_cap / limit_raw < 1
    {
        return Err(x_refusal(
            "ADV_CAP",
            format!(
                "거래대금 1% 한도로 스타터 가격 {}에 1주도 못 삼",
                money(market, limit)
            ),
        ));
    }
    let ladder_at = |budget: i128| {
        plan_invalidation_ladder(&InvalidationLadderInput {
            market,
            starter_limit: limit,
            main_limit: input.main_limit,
            invalidation: x,
            hard_stop: stop,
            budget_1r: budget,
            notional_cap: cap,
            order_cap: input.order_cap,
            supports_below: input.supports_below,
            atr: input.atr,
            geometry: input.rules.geometry,
        })
        .map_err(|refusal| {
            x_refusal(
                refusal.code(),
                match refusal {
                    LadderRefusal::NoShares => "1R 로 스타터 1주도 못 삼".to_string(),
                    LadderRefusal::Geometry => {
                        "H < X < 스타터 순서가 아님 — 계획을 세우지 않음".to_string()
                    }
                    _ => format!("사다리 커널 거부 {}", refusal.code()),
                },
            )
        })
    };
    let full = budget_for(PPM);
    let first = ladder_at(full)?;
    let (rr, rr_mult_ppm) = match input.target {
        None => (None, PPM),
        Some(target) => {
            let qty = i128::from(first.planned_qty);
            let average = first.planned_notional / qty;
            let reward = i128::from(target.raw()) - average;
            let risk = average - i128::from(stop.raw());
            let rr = (risk > 0).then(|| reward as f64 / risk as f64);
            (rr, if reward < 3 * risk { RR_HALF_PPM } else { PPM })
        }
    };
    let budget_1r = budget_for(rr_mult_ppm);
    let ladder = if rr_mult_ppm == PPM {
        first
    } else {
        ladder_at(budget_1r)?
    };
    Ok(XPlan {
        ladder,
        budget_1r,
        notional_cap: cap,
        rr_mult_ppm,
        rr,
    })
}

/// A ppm share as a percent with up to one decimal (`80 000` → `8%`).
fn ppm_pct(ppm: u32) -> String {
    let tenths = (ppm + 500) / 1_000;
    if tenths.is_multiple_of(10) {
        format!("{}%", tenths / 10)
    } else {
        format!("{}.{}%", tenths / 10, tenths % 10)
    }
}

/// A ppm ratio as a decimal (`500 000` → `0.5`, `1 250 000` → `1.25`).
fn ppm_ratio(ppm: u32) -> String {
    let whole = ppm / 1_000_000;
    let frac = format!("{:06}", ppm % 1_000_000);
    let frac = frac.trim_end_matches('0');
    if frac.is_empty() {
        format!("{whole}")
    } else {
        format!("{whole}.{frac}")
    }
}

/// `part / whole` as a percent with one decimal (half up); `—` when empty.
fn part_pct(part: i128, whole: i128) -> String {
    if whole <= 0 || part < 0 {
        return "—".to_string();
    }
    let tenths = (part * 1_000 + whole / 2) / whole;
    format!("{}.{}%", tenths / 10, tenths % 10)
}

/// `numerator / denominator` at the price scale plus two digits, truncated
/// toward zero (a planned average for reading).
fn ratio_price(numerator: i128, denominator: i128, scale: u8) -> Option<Fixed> {
    if denominator <= 0 {
        return None;
    }
    let raw = numerator * 100 / denominator;
    Fixed::new(i64::try_from(raw).ok()?, scale + 2).ok()
}

// ── small helpers ───────────────────────────────────────────────────────────

fn str_of<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key).and_then(Value::as_str)
}

/// A decimal price string (`scenario::px`, `runtime::fixed`) at `scale`;
/// `None` for anything else (more decimals than the scale included).
pub fn parse_price(text: &str, scale: u8) -> Option<Price> {
    let (negative, body) = text
        .strip_prefix('-')
        .map_or((false, text), |rest| (true, rest));
    let (int, frac) = body.split_once('.').unwrap_or((body, ""));
    if int.is_empty()
        || !int.bytes().all(|b| b.is_ascii_digit())
        || !frac.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let frac = frac.trim_end_matches('0');
    if frac.len() > usize::from(scale) {
        return None;
    }
    let mut raw: i128 = int.parse().ok()?;
    for _ in 0..scale {
        raw = raw.checked_mul(10)?;
    }
    let mut digits = frac.to_string();
    while digits.len() < usize::from(scale) {
        digits.push('0');
    }
    if !digits.is_empty() {
        raw = raw.checked_add(digits.parse::<i128>().ok()?)?;
    }
    if negative {
        raw = -raw;
    }
    Fixed::new(i64::try_from(raw).ok()?, scale).ok()
}

/// A price for reading: separators, the market's unit.
fn money(market: MarketId, price: Price) -> String {
    let text = px_text(&px(price));
    match market {
        MarketId::Kr => format!("{text}원"),
        MarketId::Us => format!("${text}"),
    }
}

/// A zone bound for reading (at most two decimals), the market's unit.
fn zone_money(market: MarketId, text: &str) -> String {
    let text = zone_px(text);
    match market {
        MarketId::Kr => format!("{text}원"),
        MarketId::Us => format!("${text}"),
    }
}

/// Basis points as a signed percent with one decimal (half away from zero).
fn pct(bp: i64) -> String {
    let tenths = (bp.abs() + 5) / 10;
    let sign = match bp.signum() {
        1 => "+",
        -1 => "-",
        _ => "",
    };
    format!("{sign}{}.{}%", tenths / 10, tenths % 10)
}

/// Basis points as an unsigned percent with one decimal.
fn pct_abs(bp: i64) -> String {
    let tenths = (bp.abs() + 5) / 10;
    format!("{}.{}%", tenths / 10, tenths % 10)
}

/// A share (0–1) as a whole percent.
fn share(v: f64) -> String {
    format!("{:.0}%", v * 100.0)
}

/// `entry + r × (entry − stop)` (the scenario route's `take_profit` rule,
/// truncated toward zero at the price scale).
fn take_profit(entry: Price, stop: Price, r_ppm: u32) -> Option<Price> {
    let risk = i128::from(entry.raw()) - i128::from(stop.raw());
    if risk <= 0 {
        return None;
    }
    let raw = i128::from(entry.raw()) + risk * i128::from(r_ppm) / 1_000_000;
    Fixed::new(i64::try_from(raw).ok()?, entry.scale()).ok()
}

/// `tick_floor(entry × (10 000 + cap) / 10 000)` — the planner's main-entry
/// limit (`composition/plan.rs` `chase_limit`, same formula, read only).
fn chase_limit(entry: Price, cap_bp: u32, market: MarketId) -> Option<Price> {
    let raw = i128::from(entry.raw()) * (BP + i128::from(cap_bp)) / BP;
    let capped = Price::new(i64::try_from(raw).ok()?, entry.scale()).ok()?;
    round_to_market_tick(market, capped, RoundMode::Down).ok()
}

/// `price × (10 000 + bp) / 10 000` exactly when it lands on the scale,
/// else rounded `mode` at the scale (a threshold, not a traded price).
fn scaled(price: Price, bp_delta: i64, mode: RoundMode) -> Option<Price> {
    let num = i128::from(price.raw()) * (BP + i128::from(bp_delta));
    let raw = match mode {
        RoundMode::Up => (num + BP - 1).div_euclid(BP),
        _ => num.div_euclid(BP),
    };
    Fixed::new(i64::try_from(raw).ok()?, price.scale()).ok()
}

/// `FEATURE.atr_14` (the fact value) on the price grid, as the runner hands
/// it to the ladder (`runner.rs` starters: normalized, or rounded up).
fn atr_on_grid(fact: Fixed, scale: u8) -> Option<i128> {
    let value = if fact.scale() <= scale {
        fact.normalize_to(scale).ok()?
    } else {
        let factor = 10_i64.checked_pow(u32::from(fact.scale() - scale))?;
        fact.round_to_tick(factor, RoundMode::Up)
            .ok()?
            .normalize_to(scale)
            .ok()?
    };
    Some(i128::from(value.raw()))
}

/// The X-1 floor as the plan's sentences name it — the number the runner set
/// for the session in progress, or the plain words and a `gaps[]` reason that
/// says why there is none. The runner sets it per session on its own
/// accumulation's basis (2026-10-05, `composition::regular_sessions`,
/// `stock_strategy::x1_floor`) — KR one per session from the cohort's
/// regular-session turnover, US one per instrument from its regular volume
/// share — and publishes it (`runner_session_floor`, read here through
/// `ui.runtime_instrument.v1` `session_floor`); nothing here computes one.
#[derive(Clone, Debug, PartialEq)]
enum FloorView {
    /// Set for the session in progress: the sentence's words.
    Set(String),
    /// No number for the session in progress, and why.
    Gap(String),
}

impl FloorView {
    fn of(input: &PlanInput<'_>) -> FloorView {
        let market = input.market;
        let runner = input.runner;
        if runner.status != "READY" {
            return FloorView::Gap(format!(
                "러너 상태를 읽지 못해 세션 하한을 보일 수 없음 — {}",
                runner.blank_reason.as_deref().unwrap_or("이유 없음")
            ));
        }
        if runner.tracked == Some(false) {
            return FloorView::Gap(format!(
                "러너가 보지 않는 종목이라 세션 하한이 없음 — {}",
                runner
                    .tracked_blank_reason
                    .as_deref()
                    .unwrap_or("러너 유니버스 밖")
            ));
        }
        let today = local_datetime(input.now_ns, market_tz(market)).date_naive();
        let in_progress = match session_interval(Timeframe::D1, input.calendar, today) {
            Ok(Some(open)) if open.start_ns <= input.now_ns && input.now_ns < open.end_ns => {
                Some(today.format("%Y-%m-%d").to_string())
            }
            _ => None,
        };
        let floor = runner.floor.as_ref();
        let earlier = floor.map_or(String::new(), |f| {
            let session = f["session"].as_str().unwrap_or("?");
            match floor_words(market, f) {
                Some(words) => format!(" · 지난 세션({session}) {words}"),
                None => format!(
                    " · 지난 세션({session}) 하한은 정하지 못했음 — {}",
                    f["why"].as_str().unwrap_or("이유 없음")
                ),
            }
        });
        match (in_progress, floor) {
            (Some(today), Some(f)) if f["session"].as_str() == Some(today.as_str()) => {
                match f["floor_status"].as_str() {
                    Some("READY") => floor_words(market, f).map_or_else(
                        || FloorView::Gap("러너가 게시한 이 세션 하한 값을 읽지 못함".to_string()),
                        |words| FloorView::Set(format!("러너가 이 세션에 정한 {words}")),
                    ),
                    _ => FloorView::Gap(format!(
                        "러너가 이 세션({today}) 하한을 정하지 못함 — {}",
                        f["why"].as_str().unwrap_or("이유 없음")
                    )),
                }
            }
            (Some(today), _) => FloorView::Gap(format!(
                "이 세션({today}) 하한은 러너가 아직 정하지 않음 — {}{earlier}",
                match market {
                    MarketId::Kr => "개장 뒤 국장 첫 체결 때 정함",
                    MarketId::Us => "개장 뒤 이 종목 첫 체결 때 정함",
                }
            )),
            (None, _) => FloorView::Gap(format!(
                "장중이 아님 — 다음 세션 하한은 그 세션 개장 뒤 러너가 정함{earlier}"
            )),
        }
    }

    /// What the plan's sentences say of the floor.
    fn words(&self, market: MarketId) -> String {
        match self {
            FloorView::Set(words) => words.clone(),
            FloorView::Gap(_) => match market {
                MarketId::Kr => "러너가 그 세션에 정한 하한".to_string(),
                MarketId::Us => "러너가 그 종목·세션에 정한 하한".to_string(),
            },
        }
    }

    /// The plan's `gaps[]` reason when there is no number (the desk shows it
    /// as written, so it names no code identifier).
    fn gap(&self) -> Option<&str> {
        match self {
            FloorView::Set(_) => None,
            FloorView::Gap(why) => Some(why),
        }
    }
}

/// A set floor's words — the amount and what it rests on — from its
/// `session_floor`; `None` when it is not a readable set floor.
fn floor_words(market: MarketId, floor: &Value) -> Option<String> {
    if floor["floor_status"].as_str() != Some("READY") {
        return None;
    }
    let value = floor["value"].as_f64()?;
    let sessions = floor["sample_sessions"].as_u64()?;
    match market {
        MarketId::Kr => {
            let eok = |v: f64| format!("{:.1}억", v / 1e8);
            let quantile = floor["raw_quantile"].as_f64();
            let basis = match (floor["basis"].as_str()?, quantile) {
                ("regular_quantile_recalibrated", _) => "정규장 거래대금 분위".to_string(),
                ("regular_quantile_clamped_low", Some(q)) => {
                    format!("정규장 거래대금 분위 {}을 하한까지 올림", eok(q))
                }
                ("regular_quantile_clamped_high", Some(q)) => {
                    format!("정규장 거래대금 분위 {}을 상한까지 내림", eok(q))
                }
                _ => return None,
            };
            Some(format!(
                "하한 {} 원({basis}, 단면 {sessions}개)",
                eok(value)
            ))
        }
        MarketId::Us => {
            let regular = floor["regular_share"].as_f64()?;
            Some(format!(
                "하한 {:.0}만 달러(1000만 달러 × 정규장 거래소 체결 거래량 비중 {}, 최근 {sessions}세션 중앙값)",
                value / 1e4,
                share(regular)
            ))
        }
    }
}

fn gap(field: &str, reason: &str) -> Value {
    json!({"field": field, "reason": reason})
}

// ── zones ───────────────────────────────────────────────────────────────────

/// The engine's merge tolerance (`merge_atr × ATR(as-of)`) in raw units.
fn tolerance(set: &ZoneSet, scale: u8) -> i64 {
    set.atr.map_or(0, |atr| {
        let raw = atr.stat() * set.params.merge_atr * 10f64.powi(i32::from(scale));
        if raw.is_finite() && raw > 0.0 {
            raw.floor() as i64
        } else {
            0
        }
    })
}

/// The zone at `price` within the tolerance: the preferred role first, then
/// the nearest box, the strongest, the newest.
fn zone_at(set: &ZoneSet, price: Price, prefer: ZoneRole, tol: i64) -> Option<&Zone> {
    let p = price.raw();
    set.zones
        .iter()
        .filter(|z| z.lo.raw() - tol <= p && p <= z.hi.raw() + tol)
        .min_by_key(|z| {
            let distance = if p < z.lo.raw() {
                z.lo.raw() - p
            } else if p > z.hi.raw() {
                p - z.hi.raw()
            } else {
                0
            };
            (
                z.role() != Some(prefer),
                distance,
                Reverse(z.strength),
                Reverse(z.ordinal),
            )
        })
}

/// A zone's rank in its side's list (1 = nearest), 0 when it has no role.
fn rank_of(set: &ZoneSet, zone: &Zone) -> usize {
    let list = match zone.role() {
        Some(ZoneRole::Support) => set.supports(),
        Some(ZoneRole::Resistance) => set.resistances(),
        _ => return 0,
    };
    list.iter()
        .position(|z| z.ordinal == zone.ordinal)
        .map_or(0, |i| i + 1)
}

/// Why each blank cell of an embedded zone (`chart::zone_value`, the chart overlay's wire form)
/// is blank, from the zone engine's own state (`stock_data::structure::zones`): no role while
/// BROKEN, no break time unless it ever broke, no reaction while the touch run that began at its
/// pivot has not ended.
fn reason_zone(zone: &mut Value) {
    let state = str_of(zone, "state").unwrap_or("").to_string();
    blank::reason_nulls(zone, |key: &str| match key {
        "broken_at" if state == "ACTIVE" => {
            blank::not_applicable("종가로 이탈한 적 없는 존 — 이탈 시각 없음")
        }
        "role" if state == "BROKEN" => {
            blank::not_applicable("이탈(BROKEN)한 존 — 지금 맡은 지지·저항 역할 없음")
        }
        "last_reaction" => blank::not_ready(
            "존을 만든 봉부터 마지막 봉까지 접촉이 끊긴 적 없음 — 끝난 반응 없음",
            None,
            None,
            "",
        ),
        _ => missing_value(key, "지지·저항 존"),
    });
}

/// A zone in words: box, role/state, touches, sources.
fn zone_words(market: MarketId, zone: &Value) -> String {
    let role = match (str_of(zone, "role"), str_of(zone, "state")) {
        (_, Some("BROKEN")) => "이탈한 존",
        (Some("SUPPORT"), Some("FLIPPED")) => "지지로 바뀐 존",
        (Some("RESISTANCE"), Some("FLIPPED")) => "저항으로 바뀐 존",
        (Some("SUPPORT"), _) => "지지 존",
        (Some("RESISTANCE"), _) => "저항 존",
        _ => "존",
    };
    let sources: Vec<&str> = zone["sources"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(source_word)
        .collect();
    format!(
        "{role} {}~{}(접촉 {}회{})",
        str_of(zone, "lo").map_or("—".into(), |t| zone_money(market, t)),
        str_of(zone, "hi").map_or("—".into(), |t| zone_money(market, t)),
        zone["touches"].as_u64().unwrap_or(0),
        if sources.is_empty() {
            String::new()
        } else {
            format!("·근거 {}", sources.join("·"))
        }
    )
}

/// A zone or structure source name in words (the desk's `ZONE_SOURCE_LABEL`
/// words, so a source reads the same on the chart and here).
fn source_word(name: &str) -> &str {
    match name {
        "swing_low" => "스윙 저점",
        "swing_high" => "스윙 고점",
        "weekly_support" => "주봉 스윙 저점",
        "weekly_resistance" => "주봉 스윙 고점",
        "support" => "검출 베이스 저점",
        "resistance" => "검출 돌파선",
        "prior_high" => "전일 고가",
        "prior_low" => "전일 저가",
        "ma_support" => "아래 이동평균",
        "ma_resistance" => "위 이동평균",
        "trendline_support" => "아래 추세선",
        "trendline_resistance" => "위 추세선",
        "bos" => "구조 돌파(BOS)",
        "choch" => "추세 전환 돌파(CHoCH)",
        "liquidity_sweep" => "유동성 스윕",
        "equal_highs" => "동일 고점",
        "equal_lows" => "동일 저점",
        "order_block" => "오더블록",
        "fair_value_gap" => "FVG",
        other => other,
    }
}

// ── edge (MEA-16, observe-only) ─────────────────────────────────────────────

fn group<'v>(scope: &'v Value, kind: &str, side: &str, condition: &str) -> Option<&'v Value> {
    scope["groups"].as_array()?.iter().find(|g| {
        str_of(g, "kind") == Some(kind)
            && str_of(g, "side") == Some(side)
            && str_of(g, "condition") == Some(condition)
    })
}

/// One scope's estimate in words; `short` (the summary's evidence line, the phone's first screen —
/// 정민님 10-26 "이건 뭐라고 해석해야하냐") drops a blank scope's reason, the effective sample and
/// the interval: the rate and the sample count only, the full words stay in the item's `text`.
fn estimate_words(
    scope_word: &str,
    scope: &Value,
    estimate: Option<&Value>,
    short: bool,
) -> String {
    if let Some(reason) = scope["blank_reason"].as_str() {
        return if short {
            format!("{scope_word} 통계 없음")
        } else {
            format!("{scope_word} 통계 없음({reason})")
        };
    }
    let Some(e) = estimate else {
        return format!("{scope_word} 같은 조건의 사건 없음");
    };
    let n = e["n"].as_u64().unwrap_or(0);
    let n_eff = e["n_eff"]
        .as_f64()
        .map_or("—".to_string(), |v| format!("{v:.1}"));
    match (
        str_of(e, "status"),
        e["rate"].as_f64(),
        e["ci_lo"].as_f64(),
        e["ci_hi"].as_f64(),
    ) {
        (Some("NO_ESTIMATE"), ..) | (_, None, ..) if short => {
            format!("{scope_word} 표본 {n}건뿐 — 비율 없음")
        }
        (Some("NO_ESTIMATE"), ..) | (_, None, ..) => {
            format!(
                "{scope_word} 표본 {n}건(유효 {n_eff}) — 유효 표본 10 미만이라 비율을 내지 않음"
            )
        }
        (status, Some(rate), ..) if short => format!(
            "{scope_word} {}(표본 {n}건){}",
            share(rate),
            if status == Some("LOW_SAMPLE") {
                " · 표본 적음"
            } else {
                ""
            }
        ),
        (status, Some(rate), Some(lo), Some(hi)) => format!(
            "{scope_word} {}(표본 {n}건·유효 {n_eff}, 95% 구간 {}~{}){}",
            share(rate),
            share(lo),
            share(hi),
            if status == Some("LOW_SAMPLE") {
                " · 표본 적음"
            } else {
                ""
            }
        ),
        _ => format!("{scope_word} 구간 없음"),
    }
}

/// One edge item: a group in the instrument's own history and in the
/// market's cross-section; `market_blank` = why the cross-section is blank
/// ([`market_edge_blank`]).
fn edge_item(
    id: &str,
    label: &str,
    meaning: &str,
    key: (&str, &str, &str),
    overlay: &Value,
    market_blank: &Value,
) -> Value {
    let (kind, side, condition) = key;
    let own = group(&overlay["self"], kind, side, condition);
    let market = group(&overlay["market"], kind, side, condition);
    let estimate = |g: Option<&Value>| g.map_or(Value::Null, |g| g["overall"].clone());
    let words = |short: bool| {
        format!(
            "{label} — {} · {}",
            estimate_words(
                "이 종목",
                &overlay["self"],
                own.map(|g| &g["overall"]),
                short
            ),
            estimate_words(
                if short {
                    "시장 전체"
                } else {
                    "시장 단면"
                },
                &overlay["market"],
                market.map(|g| &g["overall"]),
                short
            ),
        )
    };
    let measured = own.is_some_and(|g| g["overall"]["rate"].is_number())
        || market.is_some_and(|g| g["overall"]["rate"].is_number());
    let mut item = json!({
        "id": id,
        "label": label,
        "meaning": meaning,
        "kind": kind,
        "side": side,
        "condition": condition,
        "self": estimate(own),
        "self_events": own.and_then(|g| g["events"].as_u64()),
        "market": estimate(market),
        "market_as_of": overlay["market"]["as_of"].clone(),
        "self_blank_reason": overlay["self"]["blank_reason"].clone(),
        "market_blank_reason": overlay["market"]["blank_reason"].clone(),
        "measured": measured,
        "text": words(false),
        "short": words(true),
    });
    // A blank scope says why in its own `blank_reason`; a read scope without this group has no
    // event of the condition (`chart::edge` lists only the groups that have events).
    let self_scope = str_of(&overlay["self"], "blank_reason").map(str::to_string);
    blank::reason_nulls(&mut item, |key: &str| match key {
        "self" | "self_events" => match &self_scope {
            Some(why) => blank::unjudgeable(
                format!("이 종목 통계 없음 — {why}"),
                "이 종목 일봉 사건(MEA-16)",
                "계산 불가",
            ),
            None => blank::unjudgeable(
                format!(
                    "이 종목 이력에 이 조건({kind}·{side}·{condition})의 사건 없음 — 비율 없음"
                ),
                "이 종목 일봉 사건(MEA-16)",
                "사건 0건",
            ),
        },
        "market" => blank::unjudgeable(
            format!("시장 단면에 이 조건({kind}·{side}·{condition})의 사건 없음 — 비율 없음"),
            "시장 단면 통계(MEA-16)",
            "사건 0건",
        ),
        "market_as_of" => market_blank.clone(),
        _ => missing_value(key, "근거 통계 항목"),
    });
    item
}

/// Why the market cross-section of the edge overlay is blank (`chart::edge` `market_value`,
/// whose sentence it carries): the bars' dates unreadable, the summaries unreadable (ERROR),
/// never computed (NOT_READY) or of another rule version (STALE).
fn market_edge_blank(
    days_read: bool,
    input: &Result<Option<Arc<MarketEdge>>, String>,
    overlay: &Value,
) -> Value {
    let said = str_of(&overlay["market"], "blank_reason").map(str::to_string);
    match (days_read, input, said) {
        (false, ..) => blank::unjudgeable(
            "완료 일봉의 거래일을 해석할 수 없어 시장 단면 통계와 맞추지 못함",
            "완료 일봉 거래일",
            "형식 오류",
        ),
        (true, Err(why), Some(said)) => {
            blank::error(said, "data/lake/analysis/edge_stats", why, None)
        }
        (true, Ok(None), Some(said)) => blank::not_ready(said, None, None, ""),
        (true, Ok(Some(_)), Some(said)) => blank::stale(said, None),
        (true, _, None) => blank::unjudgeable(
            "시장 단면 통계에 기준일(as_of)이 없음",
            "시장 단면 통계 as_of",
            "값 없음",
        ),
    }
}

/// The edge item of a plan zone the overlay has no event key for ([`zone_edge_key`]'s `Err`):
/// the statistic does not cover the zone, for the reason it names.
fn unlisted_zone_item(id: &str, label: &str, reason: &str) -> Value {
    let text = format!("{label} 통계 없음 — {reason}");
    let why = blank::not_applicable(text.clone());
    json!({
        "id": id, "label": label, "text": text, "self": null, "market": null,
        "self_blank_reason": why, "market_blank_reason": why,
    })
}

/// Why the plan has no coordinates, in one line: the runner's own reason for a setup package
/// ([`RunnerView::absent`]), else the request evaluation's verdict.
fn no_scenario_reason(s04: &Value, absent: Option<&(&str, &str, String)>) -> String {
    match absent {
        Some((_, _, reason)) => reason.clone(),
        None => str_of(&s04["verdict"], "reason").map_or_else(
            || {
                str_of(&s04["verdict"], "code").map_or_else(
                    || "시나리오 판정에 사유 없음".to_string(),
                    |code| registry_words(code, &["scenario", "desk"]),
                )
            },
            str::to_string,
        ),
    }
}

/// The registry's words for `code` (the first of `owners` that holds it) — a sentence never
/// shows the code itself (G1, the desk's screen rule); the code stays in its own field.
fn registry_words(code: &str, owners: &[&str]) -> String {
    owners
        .iter()
        .find_map(|owner| {
            stock_reasons::Owner::from_id(owner)
                .and_then(|owner| stock_reasons::Reason::parse(owner, code))
        })
        .map_or_else(
            || "사유 사전에 아직 없는 사유".to_string(),
            |reason| reason.ko().to_string(),
        )
}

/// The zone's edge key (`ZONE_RETEST`, side, the condition its next retest
/// counts under) from the overlay's zone entries, or why none.
fn zone_edge_key(overlay: &Value, zone: &Zone) -> Result<(String, String), String> {
    let id = format!("z{}", zone.ordinal);
    let entry = overlay["zones"]
        .as_array()
        .and_then(|zones| zones.iter().find(|z| str_of(z, "zone_id") == Some(&id)));
    match entry {
        Some(e) => match (str_of(e, "side"), str_of(e, "condition")) {
            (Some(side), Some(condition)) => Ok((side.to_string(), condition.to_string())),
            _ => Err(str_of(e, "blank_reason")
                .unwrap_or("이 존의 사건 조건 없음")
                .to_string()),
        },
        None => Err("통계 목록(위·아래 각 3개·최근 이탈) 밖의 존".to_string()),
    }
}

// ── the plan ────────────────────────────────────────────────────────────────

/// Everything [`compose`] reads.
pub struct PlanInput<'a> {
    pub market: MarketId,
    /// The plan's scenario package (module doc, "Setup packages": the runner
    /// candidate's, else one the desk recomputes, else the first).
    pub strategy_id: &'a str,
    pub ir: &'a NormalizedStrategyIr,
    /// Completed daily bars, oldest first (the runner's backfill lane).
    pub d1: &'a [Bar],
    /// Completed weekly bars, oldest first.
    pub w1: &'a [Bar],
    pub calendar: &'a dyn MarketCalendar,
    pub now_ns: i64,
    pub runner: &'a RunnerView,
    /// The market's committed MEA-16 summaries (`None` = never computed).
    pub market_edge: &'a Result<Option<Arc<MarketEdge>>, String>,
    /// The active package's version when `ir` is another one — the runner
    /// candidate's pinned version (module doc, "Plan models"); `None` = `ir`
    /// is the active package.
    pub active_version: Option<&'a str>,
}

/// The coordinates the plan states and where they came from.
struct Coordinates {
    source: &'static str,
    entry: Price,
    stop: Option<Price>,
    target: Option<Price>,
    /// The scenario's structure floor: the runner's frozen
    /// `structure_floor`, or the request evaluation's `floor` (§4-1: `X`).
    floor: Option<Price>,
    expiry_at: Value,
    expired: bool,
    invalidation: Vec<(String, String)>,
}

/// Whether the runner candidate's pin names `ir`'s version (a row without
/// `strategy_version` is taken as the plan's own).
fn pin_matches(input: &PlanInput<'_>) -> bool {
    input
        .runner
        .pinned_version()
        .is_none_or(|version| version == input.ir.identity.version)
}

fn coordinates(input: &PlanInput<'_>, s04: &Value, scale: u8) -> Option<Coordinates> {
    let runner = input
        .runner
        .candidate
        .as_ref()
        .and_then(|row| row.get("scenario"))
        .filter(|s| s.is_object())
        .filter(|_| pin_matches(input));
    if let Some(s) = runner
        && let Some(entry) = str_of(s, "entry").and_then(|t| parse_price(t, scale))
    {
        let expiry = s["expiry_at"].clone();
        let expired = expiry
            .as_str()
            .and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok())
            .and_then(|t| t.timestamp_nanos_opt())
            .is_some_and(|ns| ns <= input.now_ns);
        return Some(Coordinates {
            source: "RUNNER_CANDIDATE",
            entry,
            stop: str_of(s, "stop").and_then(|t| parse_price(t, scale)),
            target: str_of(s, "target").and_then(|t| parse_price(t, scale)),
            floor: str_of(s, "structure_floor").and_then(|t| parse_price(t, scale)),
            expiry_at: expiry,
            expired,
            invalidation: s["invalidation"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|i| {
                    Some((
                        str_of(i, "kind")?.to_string(),
                        str_of(i, "spec")?.to_string(),
                    ))
                })
                .collect(),
        });
    }
    let s = s04.get("scenario").filter(|s| s.is_object())?;
    let entry = str_of(s, "entry").and_then(|t| parse_price(t, scale))?;
    Some(Coordinates {
        source: "REQUEST_EVALUATION",
        entry,
        stop: str_of(s, "stop").and_then(|t| parse_price(t, scale)),
        target: str_of(s, "target").and_then(|t| parse_price(t, scale)),
        floor: str_of(s, "floor").and_then(|t| parse_price(t, scale)),
        expiry_at: s["expiry_at"].clone(),
        expired: s["expired"].as_bool().unwrap_or(false),
        invalidation: input
            .ir
            .scenario
            .invalidation
            .iter()
            .map(|c| (c.kind.code().to_string(), c.spec.clone()))
            .collect(),
    })
}

/// The runner's Family on the candidate row, when stamped.
fn runner_family(runner: &RunnerView) -> Option<(Family, String)> {
    let family = runner.candidate.as_ref()?.get("family")?;
    let code = str_of(family, "family")?;
    Some((Family::from_code(code).ok()?, code.to_string()))
}

/// Whether the runner admits the candidate's card (FIX-1025 C2, 정민님 2026-10-25 "매매 등급도
/// A,B등급만"): the grade document is the card in the runner's day record
/// (`analysis::bot::card_grade` — `candidate_day.grade`, the planner's `ScoreCard` grade), and
/// its `starter_grade` is that grade when `runner.entry_grades` admits it. `plan.rs`
/// `below_threshold` refuses every entry kind on it — a trigger's card at the gate (`g19c4`), a
/// starter's own card in `size_starter`, a waiting candidate's in `hold_request`; the §3-3 axis
/// grade is recorded on the starter's `CAPITAL_DECISION` only (decision h), never checked.
/// A card is judged whatever the package; without one only a package that grades is refused
/// (`plan.rs` `ungraded`: `graded` = its scenario factory is `SETUP_V2` —
/// `GATE_GRADE_UNGRADED`, no score table no entry). `Err` = the refusal:
/// `DESK_GRADE_NOT_ADMITTED` (a card the runner does not admit — its grade left out since
/// 2026-10-26, its `basis` kept), `GRADE_UNKNOWN` (a grading package's candidate with no card in
/// the latest session).
fn card_admitted(grade: Option<&Value>, graded: bool) -> Result<(), &'static str> {
    match grade {
        Some(g) if g["starter_grade"].is_string() => Ok(()),
        Some(g) if g["grade"].is_string() || g["basis"].is_string() => {
            Err("DESK_GRADE_NOT_ADMITTED")
        }
        _ if graded => Err("GRADE_UNKNOWN"),
        _ => Ok(()),
    }
}

/// Whether the package grades its entries (`plan.rs` `Prepared::graded`): its scenario
/// factory is `SETUP_V2`.
fn grades_entries(ir: &NormalizedStrategyIr) -> bool {
    stock_strategy::lifecycle::ScenarioFactory::of(ir)
        == Ok(stock_strategy::lifecycle::ScenarioFactory::SetupV2)
}

/// The package's guard expression in words (`CONDITION_TEXTS`).
fn condition_value(
    market: MarketId,
    role: &str,
    expression: Option<&str>,
    entry: Price,
    arm: Option<Price>,
    floor_words: &str,
) -> Value {
    let Some(expression) = expression else {
        return json!({"code": role, "expression": null, "text": null, "blank_reason": "패키지에 이 조건식이 없음"});
    };
    let known = CONDITION_TEXTS
        .iter()
        .find(|(text, _)| *text == expression)
        .map(|(_, code)| *code);
    let text = match known {
        Some("ARM") => Some(format!(
            "15분봉 종가가 {}(트리거 +{}) 이상으로 마감하고 거래량 배수 구간이 '확인' 또는 '중간'이면 무장",
            arm.map_or("—".into(), |p| money(market, p)),
            pct_abs(LEVEL_BUFFER_BP)
        )),
        Some("TRIGGER") => Some(format!(
            "무장 뒤 15분봉 종가 {} 이상 · 발화 틱 거래량 배수 2.0 이상 · 장중 누적 거래대금 {} 이상이면 진입 신호",
            money(market, entry),
            floor_words
        )),
        _ => None,
    };
    json!({
        "code": role,
        "expression": expression,
        "text": text,
        "blank_reason": if text.is_none() { json!("이 조건식의 문장 틀 없음 — 원 식 그대로") } else { Value::Null },
    })
}

/// `ui.symbol_plan.v1` `data` (without the identity) over bars already read.
/// Pure: the same inputs give the same answer.
#[allow(clippy::too_many_lines)]
pub fn compose(input: &PlanInput<'_>) -> Value {
    let market = input.market;
    // The plan model's own steps (`blocking::Parts`): the scenario, the kernels' zones, edge and
    // structure, the rest of the plan. The instrument is not an input here — its line is the one
    // `symbol_plan.read` writes beside it, keyed by the market and the package.
    let mut parts = super::blocking::Parts::new(
        "symbol_plan.compose",
        format!("{}:{}", market.code(), input.strategy_id),
    );
    parts.note("d1_bars", json!(input.d1.len()));
    let s04 = scenario::evaluate(&Evaluation {
        market,
        ir: input.ir,
        d1: input.d1,
        w1: input.w1,
        calendar: input.calendar,
        now_ns: input.now_ns,
    });
    parts.mark("s04_evaluate");
    // Module doc, "Setup packages": the scenario is the runner's own record
    // or none — never a recomputation.
    let recompute = scenario::recomputes(input.ir);
    // FIX-1025 gaps sweep: a gap names a missing input of a drawn cell and why (the pinned
    // version not read, the floor without its number, the price basis unread) — no notes.
    let mut gaps: Vec<Value> = Vec::new();
    let mut package = package_facts(input);
    parts.mark("package_facts");
    let Some(latest) = input.d1.last() else {
        return not_ready(&s04, package, gaps, "lake 에 이 종목의 완료 일봉이 없음");
    };
    let scale = latest.close().scale();
    let close = latest.close();
    let as_of_date = local_date_text(market, latest.ts_ns());
    let today = local_datetime(input.now_ns, market_tz(market)).date_naive();
    let last_day = local_datetime(latest.ts_ns(), market_tz(market)).date_naive();
    let expected = walk(input.calendar, today, false);
    let fresh = expected.map(|e| last_day >= e);
    let label = |i: usize| {
        input.d1.get(i).map_or(Value::Null, |bar| {
            json!(local_date_text(market, bar.ts_ns()))
        })
    };

    // ── the kernels' facts ──
    let atr = feature_atr(input.d1);
    let breakout = lane_breakout(input.d1, input.calendar).ok();
    let weeks = weeks_before(input.w1, latest, input.calendar, market);
    let level_detections: Vec<Detection> = match breakout.as_ref() {
        Some(b) => match &b.live {
            Some(live) => vec![Detection {
                detector: live.detector,
                breakout_level: live.level,
                base_low: live.base_low,
                bar_index: input.d1.len() - 1,
                bar_ts_ns: latest.ts_ns(),
            }],
            None => b.today.clone(),
        },
        None => Vec::new(),
    };
    parts.mark("atr_breakout_weeks");
    let key_levels = |detections: &[Detection]| -> Option<KeyLevels> {
        build_key_levels(
            &KeyLevelInputs {
                d1: input.d1,
                w1: weeks?,
                price: close,
                atr: atr.map(|(_, a)| a),
                detections,
            },
            None,
        )
        .ok()
    };
    let display_levels = key_levels(&level_detections);
    parts.mark("key_levels");
    let zone_set = build_zones(input.d1, display_levels.as_ref(), None).ok();
    parts.mark("build_zones");
    let days: Option<Vec<i32>> = input
        .d1
        .iter()
        .map(|bar| stock_analysis::time::parse_date(&local_date_text(market, bar.ts_ns())).ok())
        .collect();
    let edge = match &days {
        Some(days) => edge_overlay(
            input.d1,
            0,
            zone_set.as_ref(),
            &EdgeInput {
                market: market.code(),
                days: days.clone(),
                market_stats: input.market_edge.clone(),
                // The plan draws no setups overlay from this input.
                kernel_volume: None,
                f4: None,
                setups: super::analysis::chart::setups::SetupsSource::Judge,
            },
        ),
        None => {
            json!({"self": {"groups": [], "blank_reason": "거래일을 해석할 수 없는 봉"}, "market": {"groups": [], "blank_reason": "거래일을 해석할 수 없는 봉"}, "zones": []})
        }
    };
    parts.mark("edge_overlay");
    let market_blank = market_edge_blank(days.is_some(), input.market_edge, &edge);
    let week_keys: Option<Vec<i64>> = input
        .d1
        .iter()
        .map(|bar| {
            let week = local_datetime(bar.ts_ns(), market_tz(market))
                .date_naive()
                .iso_week();
            Some(i64::from(week.year()) * 100 + i64::from(week.week()))
        })
        .collect();
    let structure = build_market_structure(input.d1, week_keys.as_deref(), 0, None).ok();
    parts.mark("market_structure");
    let zone_evidence = match (&zone_set, &structure) {
        (Some(set), Some(ms)) => structure_zone_evidence(set, ms).unwrap_or_default(),
        _ => Vec::new(),
    };
    parts.mark("zone_evidence");
    let structure_sources = |zone: &Zone| -> Vec<&'static str> {
        zone_evidence
            .iter()
            .find(|e| e.ordinal == zone.ordinal)
            .map(|e| e.sources.iter().map(|s| s.name()).collect())
            .unwrap_or_default()
    };
    let last_swing_break = structure.as_ref().and_then(|ms| {
        ms.breaks
            .iter()
            .rev()
            .find(|b| b.depth == Depth::Swing)
            .map(|b| {
                json!({
                    "type": b.kind.code(),
                    "direction": b.direction.code(),
                    "level": px(b.level),
                    "at": label(b.idx),
                })
            })
    });

    // ── the runner ──
    let runner = input.runner;
    let candidate = runner.candidate.as_ref();
    let family = runner_family(runner);
    let eligible_families: Vec<&str> = match &input.ir.entry.eligible_families {
        stock_strategy::ir::FamilyGate::Allow(families) => {
            families.iter().map(|f| f.code()).collect()
        }
        stock_strategy::ir::FamilyGate::NotDeclared => Vec::new(),
    };
    // A grade document: a graded card, or a card the runner does not admit (its grade left out,
    // `basis` kept — `analysis::bot::card_grade`).
    let grade_doc = runner
        .grade
        .as_ref()
        .filter(|g| !g["grade"].is_null() || g["basis"].is_string());
    let grade_value = grade_value(runner, grade_doc);

    let model = plan_model(input.ir);
    let coords = coordinates(input, &s04, scale);
    if !pin_matches(input) {
        gaps.push(gap(
            "coordinates",
            // G1 (lead 10-18): no version number in a sentence — the two are
            // `package.pinned_version` and `package.version`.
            "러너 후보는 다른 판본에 고정 — 그 판본 패키지를 읽지 못해 이 계획의 판본 규칙으로 다시 계산한 좌표를 싣는다(두 판본은 package 칸)",
        ));
    }
    let s04_status = str_of(&s04, "status").unwrap_or("NOT_READY");
    let s04_code = s04["verdict"]["code"].clone();
    let s04_reason = str_of(&s04["verdict"], "reason").map(str::to_string);
    if let Some(c) = &coords
        && c.source == "RUNNER_CANDIDATE"
        && let Some(own) = s04.get("scenario").filter(|s| s.is_object())
        && (str_of(own, "entry") != Some(px(c.entry).as_str())
            || str_of(own, "stop") != c.stop.map(px).as_deref())
    {
        gaps.push(gap(
            "coordinates",
            "러너 후보의 좌표와 지금 일봉으로 다시 계산한 좌표가 다름 — 러너 값(후보가 만들어질 때 고정)을 싣는다",
        ));
    }
    // A setup package's plan without a runner scenario: why, from the
    // runner's own facts (module doc, "Setup packages").
    let absent = (!recompute && coords.is_none()).then(|| runner.absent());
    let status = match (&coords, s04_status, &absent) {
        (Some(c), _, _) if !c.expired => "PLAN",
        (None, _, Some(("NOT_READY", _, _))) => "NOT_READY",
        (None, _, Some(_)) => "NO_PLAN",
        (_, "NOT_READY", _) if coords.is_none() => "NOT_READY",
        _ => "NO_PLAN",
    };

    let scenario_now = match (recompute, coords.as_ref(), &absent) {
        (false, Some(c), _) => json!({
            "source": "RUNNER_CANDIDATE",
            "status": if c.expired { "NO_SCENARIO" } else { "SCENARIO" },
            "code": if c.expired { "HORIZON_EXPIRED" } else { RUNNER_SCENARIO },
            "reason": if c.expired { json!("러너 후보 시나리오의 유효기간이 지남 — 러너는 이 후보를 닫는다") } else { Value::Null },
            "state": if c.expired {
                "EXPIRED"
            } else if close.raw() >= c.entry.raw() {
                "AT_OR_ABOVE_TRIGGER"
            } else {
                "BELOW_TRIGGER"
            },
            "detection": null,
        }),
        (false, None, Some((absent_status, code, reason))) => json!({
            "source": "RUNNER_CANDIDATE",
            "status": absent_status,
            "code": code,
            "reason": reason,
            "state": null,
            "detection": null,
        }),
        _ => json!({
            "source": "REQUEST_EVALUATION",
            "status": s04_status,
            "code": s04_code,
            "reason": s04_reason,
            "state": s04.get("scenario").and_then(|s| s.get("state")).cloned().unwrap_or(Value::Null),
            "detection": s04["detection"].clone(),
        }),
    };
    // A Family code on the row this build does not know is not "no Family".
    let family_code = candidate
        .and_then(|c| c.get("family"))
        .and_then(|f| str_of(f, "family"));
    let mut now = json!({
        "scenario": scenario_now,
        "runner": {
            "status": runner.status,
            "blank_reason": runner.blank_reason,
            "tracked": runner.tracked,
            "tracked_blank_reason": runner.tracked_blank_reason,
            "candidate_id": candidate.and_then(|c| c.get("candidate_id")).cloned(),
            "state": candidate.and_then(|c| c.get("state")).cloned(),
            "entry_state": candidate.and_then(|c| c.get("entry_state")).cloned(),
            "last_why_not": candidate.and_then(|c| c.get("last_why_not")).cloned(),
            "family": family.as_ref().map(|(_, code)| code.clone()),
            "family_at": candidate.and_then(|c| c.get("family")).and_then(|f| f.get("at")).cloned(),
            "family_eligible": family.as_ref().map(|(f, _)| eligible_families.contains(&f.code())),
            "family_blank_reason": match (&family, family_code) {
                (Some(_), _) => Value::Null,
                (None, Some(code)) => json!(format!(
                    "러너 후보 행의 가격 행동 유형 코드 {code} 를 이 빌드의 유형 목록에서 찾지 못함"
                )),
                (None, None) => json!(
                    "가격 행동 유형(60분봉)은 러너 후보 행에만 찍힘 — 이 종목의 러너 후보 행에 없음"
                ),
            },
            "eligible_families": eligible_families,
            "candidate_blank_reason": if candidate.is_some() { Value::Null } else {
                json!(runner.absent().2)
            },
            "candidates": runner.candidates.as_ref().map(|rows| {
                rows.iter().map(|row| candidate_summary(row, input.now_ns)).collect::<Vec<_>>()
            }),
        },
        "grade": grade_value,
    });
    reason_now(&mut now, runner, family_code);

    // ── zones at the coordinates ──
    let tol = zone_set.as_ref().map_or(0, |set| tolerance(set, scale));
    let zone_json = |zone: &Zone| -> Value {
        let set = zone_set.as_ref().expect("a zone comes from the set");
        let mut v = chart::zone_value(zone, rank_of(set, zone), set.as_of_idx, &label);
        v["structure_sources"] = json!(structure_sources(zone));
        reason_zone(&mut v);
        v
    };
    let trigger_zone = coords.as_ref().and_then(|c| {
        zone_set
            .as_ref()
            .and_then(|set| zone_at(set, c.entry, ZoneRole::Resistance, tol))
    });
    let floor = s04
        .get("scenario")
        .and_then(|s| str_of(s, "floor"))
        .and_then(|t| parse_price(t, scale));
    let floor_source = s04
        .get("scenario")
        .and_then(|s| str_of(s, "floor_source"))
        .map(str::to_string);
    // The stop's zone: at the support floor the stop hangs from (a found
    // `base_low`; §4-1: X), else at the stop itself — never the trigger's own
    // zone.
    let stop_anchor = coords.as_ref().and_then(|c| {
        if matches!(model, PlanModel::XModel(_)) && c.floor.is_some() {
            c.floor
        } else if c.source == "REQUEST_EVALUATION" && floor_source.as_deref() == Some("base_low") {
            floor.or(c.stop)
        } else {
            c.stop
        }
    });
    let stop_zone_at = stop_anchor.and_then(|p| {
        zone_set
            .as_ref()
            .and_then(|set| zone_at(set, p, ZoneRole::Support, tol))
    });
    let stop_zone = stop_zone_at.filter(|z| trigger_zone.is_none_or(|t| t.ordinal != z.ordinal));
    // Why the stop has no zone of its own when the engine made no zones, or its zone at the
    // anchor is the trigger's (`None` = no zone overlaps the anchor).
    let stop_zone_miss = match (zone_set.as_ref(), stop_zone_at, stop_zone) {
        (None, ..) => Some("존 계산 불가"),
        (Some(_), Some(_), None) => {
            Some("손절 근처 존이 트리거 존과 같은 존 — 손절 근거 존으로 따로 싣지 않음")
        }
        _ => None,
    };

    // ── wait ──
    // The breakout's chase limit and arm price are S04's rules; a setup
    // entry is priced by the runner's setup ladder (module doc, "Setup
    // packages") — none is stated for it.
    let chase_cap_bp = ChaseArchetype::Breakout.cap_bp();
    let chase = coords
        .as_ref()
        .filter(|_| recompute)
        .and_then(|c| chase_limit(c.entry, chase_cap_bp, market));
    let arm_price = coords
        .as_ref()
        .filter(|_| recompute)
        .and_then(|c| scaled(c.entry, LEVEL_BUFFER_BP, RoundMode::Up));
    let invalid_price = coords
        .as_ref()
        .and_then(|c| scaled(c.entry, -TRIGGER_BREAK_BUFFER_BP, RoundMode::Up));
    let turnover_floor = FloorView::of(input);
    let wait = if recompute {
        wait_value(
            input,
            &turnover_floor,
            coords.as_ref(),
            close,
            chase,
            arm_price,
            trigger_zone.map(&zone_json),
            &s04,
            zone_set.as_ref(),
            tol,
            &zone_json,
        )
    } else {
        setup_wait_value(
            input,
            &turnover_floor,
            coords.as_ref(),
            close,
            trigger_zone.map(&zone_json),
            zone_set.as_ref(),
        )
    };
    // The X-1 floor is named only in the entry sentences of a plan with a
    // trigger ([`FloorView`]); where it is named without its number, the plan
    // says why.
    if !wait["trigger"].is_null()
        && let Some(why) = turnover_floor.gap()
    {
        gaps.push(gap("turnover_floor", why));
    }

    // ── evidence ──
    let mut items = Vec::new();
    if let Some(zone) = trigger_zone {
        match zone_edge_key(&edge, zone) {
            Ok((side, condition)) => items.push(edge_item(
                "trigger_zone",
                if side == "BEAR" {
                    "트리거 존 되밀림"
                } else {
                    "트리거 존 지지 반응"
                },
                if side == "BEAR" {
                    "존에 다시 닿은 뒤 10봉 안에 아래로 1 ATR 밀린 비율 — 높을수록 돌파에 불리"
                } else {
                    "존에 다시 닿은 뒤 10봉 안에 위로 1 ATR 반등한 비율"
                },
                ("ZONE_RETEST", &side, &condition),
                &edge,
                &market_blank,
            )),
            Err(reason) => items.push(unlisted_zone_item("trigger_zone", "트리거 존", &reason)),
        }
    }
    items.push(edge_item(
        "breakout_retest",
        "돌파 뒤 리테스트 반등",
        "스윙 고점을 종가로 넘은 뒤 10봉 안 되돌림에서 위로 1 ATR 반등이 먼저 나온 비율",
        ("BOS_RETEST", "BULL", "SWING"),
        &edge,
        &market_blank,
    ));
    if let Some(zone) = stop_zone {
        match zone_edge_key(&edge, zone) {
            Ok((side, condition)) => items.push(edge_item(
                "stop_zone",
                "손절 근거 존 지지 반응",
                "존에 다시 닿은 뒤 10봉 안에 위로 1 ATR 반등한 비율",
                ("ZONE_RETEST", &side, &condition),
                &edge,
                &market_blank,
            )),
            Err(reason) => items.push(unlisted_zone_item("stop_zone", "손절 근거 존", &reason)),
        }
    }
    let mut structure_block = json!({
        "rule_version": STRUCTURE_RULE,
        "role": "OBSERVE_ONLY",
        "last_swing_break": last_swing_break,
        "trigger_zone_sources": trigger_zone.map(&structure_sources),
        "stop_zone_sources": stop_zone.map(&structure_sources),
        "blank_reason": if structure.is_none() { json!("시장구조 계산 불가") } else { Value::Null },
    });
    // The zones the sources are read at: none without coordinates, none when the engine made no
    // zones, none overlapping the price (the stop's: or its zone is the trigger's).
    let no_coordinates = match &absent {
        Some(("NOT_READY", code, reason)) => blank::unjudgeable(
            format!("러너 원천을 읽지 못해 러너 시나리오 좌표 없음({code}) — {reason}"),
            "러너 상태 DB(runtime.sqlite)",
            "읽지 못함",
        ),
        _ => blank::not_applicable(format!(
            "시나리오 좌표 없음 — {}",
            no_scenario_reason(&s04, absent.as_ref())
        )),
    };
    blank::reason_nulls(&mut structure_block, |key: &str| match key {
        "last_swing_break" if structure.is_none() => blank::unjudgeable(
            "시장구조 커널이 이 일봉으로 구조를 계산하지 못함",
            "시장구조(build_market_structure)",
            "계산 불가",
        ),
        "last_swing_break" => blank::not_applicable("스윙 깊이 구조 돌파(BOS·CHoCH) 기록 없음"),
        "trigger_zone_sources" | "stop_zone_sources" if coords.is_none() => no_coordinates.clone(),
        "trigger_zone_sources" | "stop_zone_sources" if zone_set.is_none() => blank::unjudgeable(
            "지지·저항 존 커널이 이 일봉으로 존을 만들지 못함",
            "지지·저항 존(build_zones)",
            "계산 불가",
        ),
        "trigger_zone_sources" => blank::not_applicable(if recompute {
            "트리거 가격에 겹치는 지지·저항 존 없음 — 트리거 = 검출 돌파선"
        } else {
            "진입선 가격에 겹치는 지지·저항 존 없음"
        }),
        "stop_zone_sources" if stop_anchor.is_none() => {
            blank::not_applicable("손절가·무효화선이 없어 손절 근거 존을 찾지 않음")
        }
        "stop_zone_sources" => blank::not_applicable(
            stop_zone_miss
                .unwrap_or("손절 기준가(지지 하단·무효화선·손절) 근처에 겹치는 지지 존 없음"),
        ),
        _ => missing_value(key, "근거 시장구조"),
    });
    let mut edge_block = json!({
        "role": "OBSERVE_ONLY",
        "rule_version": EDGE_STATS_RULE,
        "rule": chart::edge::EDGE_RULE_TEXT,
        "items": items,
        "market_as_of": edge["market"]["as_of"].clone(),
        "blank_reason": edge["blank_reason"].clone(),
    });
    blank::reason_nulls(&mut edge_block, |key: &str| match key {
        "market_as_of" => market_blank.clone(),
        _ => missing_value(key, "근거 통계"),
    });
    let evidence = json!({
        "zone_rule": ZONE_RULE,
        "structure": structure_block,
        "edge": edge_block,
        "text": evidence_text(market, trigger_zone.map(&zone_json).as_ref(), &items, last_swing_break.as_ref()),
        "headline": evidence_headline(&items, last_swing_break.as_ref()),
    });

    // ── stop ──
    let mut stop = stop_value(
        market,
        model,
        coords.as_ref(),
        chase,
        floor,
        floor_source.as_deref(),
        &s04,
        stop_zone.map(&zone_json),
        stop_zone_miss,
    );
    if !recompute && let Some(text) = stop["text"].as_str() {
        // The X of a setup scenario is its pair's invalidation line, not a
        // breakout base (`setup_scenario`: X on the tick grid, H = X −
        // cushion, refused when E − H is wider than the cap).
        stop["text"] = json!(
            text.replace("트리거 대비", "진입선 대비")
                .replace("(베이스 존 하단)", "(러너 셋업 시나리오의 무효화선)")
        );
        stop["formula"] = json!(
            "하드 손절 H = 셋업 무효화선 X − 쿠션(ATR 배수), 호가 단위 내림 — 러너가 후보 시나리오에 고정한 값 · 손절 폭 = (진입선 E − H) ÷ E 가 상한을 넘으면 러너는 시나리오를 만들지 않음 · 장중 체결가가 H 이하면 확인 없이 보호 청산(이 화면은 손절을 바꾸지 않음)"
        );
    }
    // A stop with a price (no price = the block's own `blank_reason`): what its model and its
    // coordinates' source do not carry.
    if !stop["price"].is_null() {
        let x_model = matches!(model, PlanModel::XModel(_));
        let runner_coords = coords
            .as_ref()
            .is_some_and(|c| c.source == "RUNNER_CANDIDATE");
        blank::reason_nulls(&mut stop, |key: &str| match key {
            "atr_floor_widened" if x_model => blank::not_applicable(
                "하드 손절 H = 무효화선 X − 쿠션 — 1.0 ATR 최소 폭 넓힘은 베이스 저점 기준 손절(V1) 규칙에만",
            ),
            "floor" if x_model => blank::unjudgeable(
                "시나리오에 무효화선 X 가 없음 — 러너는 X 없는 계획을 세우지 않음",
                "시나리오 structure_floor",
                "값 없음",
            ),
            "floor_source" | "support_zone_sources" if x_model && runner_coords => {
                blank::not_applicable(
                    "무효화선 X 는 러너가 시나리오에 고정한 구조 레벨 — 요청 평가의 기준·지지 근거는 섞지 않음",
                )
            }
            "floor" | "floor_source" | "support_zone_sources" | "atr_floor_widened"
                if runner_coords =>
            {
                blank::not_applicable(
                    "러너 후보 시나리오의 손절(후보가 만들어질 때 고정) — 러너 기록에 이 근거가 없고 요청 평가 값은 섞지 않음",
                )
            }
            "floor" | "floor_source" | "support_zone_sources" | "atr_floor_widened" => {
                blank::unjudgeable(
                    format!("요청 평가 시나리오에 {key} 값이 없음"),
                    "S04 요청 평가 scenario",
                    "값 없음",
                )
            }
            "width_bp_from_limit" if !recompute => blank::not_applicable(
                "셋업 진입의 지정가는 러너 셋업 사다리가 정함 — 지정가 기준 손절 폭 없음",
            ),
            "width_bp_from_limit" => blank::unjudgeable(
                "추격 상한을 호가 단위에 놓을 수 없음 — 지정가 기준 손절 폭 없음",
                "트리거 가격",
                "호가 단위 밖",
            ),
            _ => missing_value(key, "계획 stop"),
        });
    }

    // ── ladder ──
    let starter = coords.as_ref().map(|c| {
        starter_inputs(
            market,
            c,
            close,
            atr.map(|(fact, _)| fact),
            family.as_ref().map(|(f, _)| *f),
            (grade_doc, grades_entries(input.ir)),
            &key_levels(breakout.as_ref().map_or(&[][..], |b| &b.today[..])),
        )
    });
    let x_planned = match (model, coords.as_ref(), starter.as_ref()) {
        // A setup entry is planned by the runner's setup ladder, not the
        // §4-1 kernel this screen restates (module doc, "Setup packages").
        _ if !recompute => None,
        (PlanModel::XModel(rules), Some(c), Some(st)) => Some(match (c.stop, st.limit) {
            (Some(stop), Some(limit)) => {
                match risk_rate(input.ir, candidate_scope(input.runner), market)
                    .map(|rate| u32::try_from(rate.ppm))
                {
                    Ok(Ok(risk_ppm)) => x_plan(&XPlanInput {
                        market,
                        trigger: c.entry,
                        hard_stop: stop,
                        x: c.floor,
                        starter_limit: limit,
                        main_limit: chase,
                        target: c.target,
                        supports_below: &st.supports,
                        atr: st.atr,
                        rules,
                        risk_ppm,
                        nav: REFERENCE_NAV,
                        order_cap: None,
                    }),
                    Ok(Err(_)) => Err(x_refusal(
                        "RISK_BUDGET_UNKNOWN",
                        "러너 함수가 돌려준 1R 비율이 범위 밖 — 계획을 세우지 않음".to_string(),
                    )),
                    Err(gap) => Err(x_refusal("RISK_BUDGET_UNKNOWN", risk_gap_words(&gap))),
                }
            }
            (None, _) => Err(x_refusal(
                "NO_STOP",
                "하드 손절 H 가 없어 계획을 세우지 않음".to_string(),
            )),
            (_, None) => Err(x_refusal(
                "TICK",
                "마지막 종가를 호가 단위에 놓을 수 없음".to_string(),
            )),
        }),
        _ => None,
    };
    let ladder = if recompute {
        ladder_value(
            input,
            &package,
            model,
            coords.as_ref(),
            chase,
            starter.as_ref(),
            x_planned.as_ref(),
        )
    } else {
        package["plan_model"] = json!(SETUP_LADDER);
        json!({
            "active": package["plans_starter"].as_bool().unwrap_or(false),
            "version": package["version"].clone(),
            "tranche_policy": package["tranche_policy"].clone(),
            "model": SETUP_LADDER,
            "rows": [], "starter": null, "refusal": null, "if_active": null,
            "x_plan": null, "single_entry": null, "share_rule": null,
            "text": null,
            "blank_reason": SETUP_LADDER_GAP,
        })
    };

    // ── the §4-1 invalidation model ──
    let invalidation_model = match model {
        PlanModel::XModel(rules) => {
            invalidation_model_value(input, rules, coords.as_ref(), floor_source.as_deref())
        }
        _ => Value::Null,
    };

    // ── reward · invalidation · expiry ──
    let reward = reward_value(input, model, coords.as_ref(), x_planned.as_ref());
    let invalidation = invalidation_value(
        input,
        model,
        coords.as_ref(),
        invalid_price,
        floor,
        floor_source.as_deref(),
        &invalidation_model,
    );
    let expiry = expiry_value(market, coords.as_ref(), &s04);

    // ── against · observations ──
    let (mut against, observations) = against_value(
        input,
        model,
        coords.as_ref(),
        chase,
        zone_set.as_ref(),
        grade_doc,
        family.as_ref(),
        &eligible_families,
        &items,
        last_swing_break.as_ref(),
        &reward,
        fresh,
    );
    if !recompute {
        // The Family refusal restated here is the S04 starter's; a setup
        // pair's own (its starter, priority and concurrency cap) are the
        // runner's gate preview's — not claimed here.
        if let Value::Array(rows) = &mut against {
            rows.retain(|row| !SETUP_UNCLAIMED.contains(&str_of(row, "code").unwrap_or("")));
        }
    }

    // ── chart ──
    let chart_value = chart_value(
        market,
        coords.as_ref(),
        chase,
        &ladder,
        &reward,
        &invalidation_model,
        trigger_zone.map(&zone_json),
        stop_zone.map(&zone_json),
        s04["detection"]["detected_date"].clone(),
    );

    let mut basis = json!({
        "bars": "LAKE_COMPLETED_D1",
        "d1_count": input.d1.len(),
        "last_trade_date": as_of_date,
        "last_close": px(close),
        "last_price_basis": "D1_CLOSE",
        "expected_session": expected.map(|d| d.to_string()),
        "fresh": fresh,
        "coordinates": coords.as_ref().map(|c| c.source),
        "evaluated_at": scenario::at(input.now_ns),
        "account": account_value(input.runner),
    });
    blank::reason_nulls(&mut basis, |key: &str| match key {
        "coordinates" => no_coordinates.clone(),
        // `derive_acc::walk`: the calendar states no open day before today within its scan.
        "expected_session" | "fresh" => blank::unjudgeable(
            "거래일 달력이 오늘 이전 날의 개장 여부를 싣지 않음 — 직전 거래일을 정하지 못해 일봉 신선도를 판정하지 않음",
            "거래일 달력",
            "범위 밖",
        ),
        _ => missing_value(key, "계획 basis"),
    });
    let plan_model_code = str_of(&package, "plan_model").unwrap_or("—").to_string();
    let mut out = json!({
        "rule": PLAN_RULE,
        "status": status,
        "status_reason": {
            "code": match (status, &absent) {
                ("PLAN", _) => Value::Null,
                (_, Some((_, code, _))) => json!(code),
                _ if !recompute => json!("HORIZON_EXPIRED"),
                _ => s04_code.clone(),
            },
            "reason": match (status, &absent) {
                ("PLAN", _) => Value::Null,
                (_, Some((_, _, reason))) => json!(reason),
                _ if coords.as_ref().is_some_and(|c| c.expired) => json!("시나리오 유효기간이 지남 — 러너는 이 후보를 닫는다"),
                _ => json!(s04_reason),
            },
        },
        "basis": basis,
        "package": package,
        "now": now,
        "wait": wait,
        "evidence": evidence,
        "stop": stop,
        "invalidation_model": invalidation_model,
        "ladder": ladder,
        "reward": reward,
        "invalidation": invalidation,
        "expiry": expiry,
        "against": against,
        "observations": observations,
        "chart": chart_value,
        "rules": rules_value(),
        "gaps": gaps,
    });
    if let Some(status_reason) = out.get_mut("status_reason") {
        blank::reason_nulls(status_reason, |key: &str| {
            if status == "PLAN" {
                blank::not_applicable("계획 있음(PLAN) — 상태 사유는 계획이 없을 때만 싣는다")
            } else {
                blank::unjudgeable(
                    format!("요청 평가 판정에 {key} 가 없음"),
                    "S04 요청 평가 verdict",
                    "값 없음",
                )
            }
        });
    }
    blank::reason_nulls(&mut out, |key: &str| match key {
        "invalidation_model" => blank::not_applicable(format!(
            "무효화 모델(X·H 계획)은 무효화 모델 판본에만 — 이 판본의 계획 모델은 {}",
            match plan_model_code.as_str() {
                "STARTER_LADDER" => "스타터 사다리",
                "ONE_TRANCHE" => "1트랜치",
                SETUP_LADDER => "러너 셋업 사다리",
                _ => "package.plan_model 칸",
            }
        )),
        _ => missing_value(key, "종목 계획"),
    });
    let summary = summary_lines(market, &out, close, &as_of_date, &s04, recompute);
    out["summary"] = Value::Array(summary);
    out
}

/// `ladder.model` / `package.plan_model` of a setup package: the runner's
/// setup ladder (`plan.rs` `plan_setup_ladder`), which this screen does not
/// restate yet.
pub const SETUP_LADDER: &str = "SETUP_LADDER";
/// Why a setup package's plan carries no ladder rows.
const SETUP_LADDER_GAP: &str = "셋업 패키지의 진입 사다리와 지정가는 러너가 후보를 만들 때 정함 — 러너 후보 문서에 실리면 여기에 그림";
/// The `against` codes that are the S04 starter's rules, not claimed for a
/// setup package (the card grade's admission is every entry's, FIX-1025 C2).
const SETUP_UNCLAIMED: [&str; 1] = ["FAMILY_NOT_ELIGIBLE"];

/// The wait block of a setup package's plan (module doc, "Setup packages"):
/// the runner's entry line E and the package's arm/trigger guards as written;
/// the order's price is the runner's setup ladder's (not stated). Without a
/// runner scenario, why — from the runner's facts.
fn setup_wait_value(
    input: &PlanInput<'_>,
    floor: &FloorView,
    coords: Option<&Coordinates>,
    close: Price,
    zone: Option<Value>,
    zone_set: Option<&ZoneSet>,
) -> Value {
    let market = input.market;
    let Some(c) = coords else {
        let resistance = zone_set.and_then(|set| {
            set.resistances()
                .into_iter()
                .find(|z| z.lo.raw() > close.raw())
                .map(|z| format!("{}~{}", money(market, z.lo), money(market, z.hi)))
        });
        let (absent_status, _, why) = input.runner.absent();
        let text = format!(
            "기다리는 자리: 러너 셋업 시나리오 없음 — {why}{}",
            resistance.map_or(String::new(), |words| format!(
                " · 가장 가까운 위 저항 존 {words}"
            ))
        );
        let mut out = json!({
            "trigger": null, "arm_price": null, "chase_limit": null, "chase_cap_bp": null,
            "distance_bp": null, "zone": null, "zone_blank_reason": null,
            "conditions": [], "detectors": [], "nearest_resistance": null,
            "text": text,
        });
        blank::reason_nulls(&mut out, |key: &str| match key {
            "nearest_resistance" => blank::not_applicable(
                "셋업 패키지 대기는 가장 가까운 위 저항 존을 문장(text)으로만 싣는다",
            ),
            "trigger" | "arm_price" | "chase_limit" | "chase_cap_bp" | "distance_bp" | "zone"
                if absent_status == "NOT_READY" =>
            {
                blank::unjudgeable(
                    format!("러너 원천을 읽지 못함 — {why}"),
                    "러너 상태 DB(runtime.sqlite)",
                    "읽지 못함",
                )
            }
            "trigger" | "arm_price" | "chase_limit" | "chase_cap_bp" | "distance_bp" | "zone" => {
                blank::not_applicable(format!("러너 셋업 시나리오 없음 — {why}"))
            }
            _ => missing_value(key, "계획 wait"),
        });
        return out;
    };
    let floor_words = floor.words(market);
    let conditions = vec![
        condition_value(
            market,
            "ARM",
            Some(input.ir.entry.can_arm.as_str()),
            c.entry,
            None,
            &floor_words,
        ),
        condition_value(
            market,
            "TRIGGER",
            Some(input.ir.entry.can_trigger.as_str()),
            c.entry,
            None,
            &floor_words,
        ),
        json!({
            "code": "ORDER",
            "expression": null,
            "text": null,
            "blank_reason": SETUP_LADDER_GAP,
        }),
    ];
    // The candidate's setup pair (`structural_scope`, e.g. D1_SETUP_E4_RSI2_OVERSOLD_T6) is a
    // code: it stays in the runner candidate row, not in this sentence (10-27 phone check — the
    // desk names the runner candidates under the 'now' line from `now.runner.candidates`).
    let zone_blank = if zone.is_none() {
        json!(if zone_set.is_none() {
            "존 계산 불가"
        } else {
            "진입선 가격에 겹치는 지지·저항 존 없음"
        })
    } else {
        Value::Null
    };
    let text = format!(
        "기다리는 자리: 진입선 {}{}(러너 후보 시나리오) · 조건: 패키지의 무장·발화 식 그대로(러너가 15분봉 마감마다 판정)",
        money(market, c.entry),
        zone.as_ref()
            .map_or(String::new(), |z| format!(" — {}", zone_words(market, z))),
    );
    let mut out = json!({
        "trigger": px(c.entry),
        "arm_price": null,
        "chase_limit": null,
        "chase_cap_bp": null,
        "distance_bp": bp(c.entry, close, close),
        "zone": zone,
        "zone_blank_reason": zone_blank,
        "conditions": conditions,
        "detectors": [],
        "nearest_resistance": null,
        "text": text,
    });
    blank::reason_nulls(&mut out, |key: &str| match key {
        "arm_price" | "chase_limit" | "chase_cap_bp" => blank::not_applicable(
            "셋업 진입의 지정가는 러너 셋업 사다리가 정함 — 돌파 셋업 무장가·추격 상한 규칙 없음",
        ),
        "nearest_resistance" => blank::not_applicable(
            "시나리오가 있으면 기다리는 자리는 진입선과 그 존 — 위 저항 존은 시나리오가 없을 때만 싣는다",
        ),
        "distance_bp" => blank::unjudgeable(
            "진입선과 마지막 종가의 가격 단위가 다르거나 종가가 0 이하라 거리를 잴 수 없음",
            "마지막 완료 일봉 종가",
            "단위 불일치·0 이하",
        ),
        _ => missing_value(key, "계획 wait"),
    });
    out
}

/// Whose account the plan's quantities are (module doc, "Whose account"):
/// always the reference account; whether the runner holds a candidate on the
/// instrument, whose real-account sizing is its gate preview's.
fn account_value(runner: &RunnerView) -> Value {
    let open = runner.open.as_ref();
    json!({
        "code": "REFERENCE_ACCOUNT",
        "runner_candidates": open.map(Vec::len),
        "text": match open {
            Some(ids) if !ids.is_empty() => {
                "러너 후보 있음 — 이 계획의 수량은 참조 계좌의 것, 러너 실계좌 수량은 '러너 게이트 지금'"
            }
            Some(_) => "러너 후보 아님 — 참조 계좌 계획",
            None => "참조 계좌 계획 — 러너 후보인지 읽지 못함",
        },
        "blank_reason": open.is_none().then(|| {
            runner
                .blank_reason
                .clone()
                .unwrap_or_else(|| format!("러너 원천 {}", runner.status))
        }),
    })
}

/// The package facts the plan names.
fn package_facts(input: &PlanInput<'_>) -> Value {
    let tranche = match &input.ir.capital_policy {
        stock_domain::capital::CapitalPolicy::RiskBased {
            tranche_policy_ref, ..
        } => Some(tranche_policy_ref.clone()),
        _ => None,
    };
    let mut out = json!({
        "strategy_id": input.strategy_id,
        "version": input.ir.identity.version,
        "tranche_policy": tranche,
        "plans_starter": plans_starter(&input.ir.capital_policy),
        "ladder_policy": STARTER_LADDER_POLICIES[0],
        // The deployed package's own version when it plans the starter ladder — never a fixed string.
        "ladder_version": plans_starter(&input.ir.capital_policy).then(|| input.ir.identity.version.clone()),
        "plan_model": plan_model(input.ir).code(),
        "pinned_version": input.runner.pinned_version(),
        "active_version": input.active_version.unwrap_or(&input.ir.identity.version),
        // The package's 1R rate as the runner reads it — the runner candidate's pair under the
        // setup-type policy (b0 T1.4: the base at grade B, before the sector role).
        "risk_rate": risk_rate_json(&risk_rate(
            input.ir,
            candidate_scope(input.runner),
            input.market,
        )),
    });
    let runner = input.runner;
    blank::reason_nulls(&mut out, |key: &str| match key {
        "pinned_version" if runner.status != "READY" => blank::unjudgeable(
            format!(
                "러너 원천을 읽지 못해 후보의 판본 고정을 읽지 않음 — {}",
                runner.absent().2
            ),
            "러너 상태 DB(runtime.sqlite)",
            "읽지 못함",
        ),
        "pinned_version" if runner.candidate.is_none() => {
            blank::not_applicable("러너 후보 없음 — 판본 고정(pinned_version)은 러너 후보에만 있음")
        }
        "pinned_version" => blank::unjudgeable(
            "러너 후보 행에 판본(strategy_version) 칸이 없음 — 이 계획의 판본으로 봄",
            "러너 후보 행 strategy_version",
            "칸 없음",
        ),
        "tranche_policy" => blank::not_applicable(
            "패키지 자본 정책이 위험 기준(RiskBased)이 아님 — 트랜치 정책 없음",
        ),
        "ladder_version" => blank::not_applicable(
            "활성 판본이 1트랜치로 계획함 — 스타터 사다리를 계획하는 판본이 아님",
        ),
        _ => missing_value(key, "계획 package"),
    });
    out
}

/// A plan with no bars to read.
fn not_ready(s04: &Value, package: Value, gaps: Vec<Value>, reason: &str) -> Value {
    let mut out = json!({
        "rule": PLAN_RULE,
        "status": "NOT_READY",
        "status_reason": {"code": s04["verdict"]["code"].clone(), "reason": reason},
        "basis": null,
        "package": package,
        "summary": [{"id": "now", "text": format!("지금: 계획을 세울 수 없음 — {reason}")}],
        "now": null, "wait": null, "evidence": null, "stop": null, "invalidation_model": null, "ladder": null,
        "reward": null, "invalidation": [], "expiry": null, "against": [], "observations": [],
        "chart": {"lines": [], "zones": []},
        "rules": rules_value(),
        "gaps": gaps,
    });
    // Every block hangs on the bars: none read, none built.
    let why = blank::not_ready(format!("계획을 세울 수 없음 — {reason}"), None, None, "");
    blank::reason_nulls(&mut out, |_key: &str| why.clone());
    out
}

/// Why each blank cell of the plan's `now` block is blank: the scenario's source and verdict
/// (`now.scenario` — a setup package's is the runner's record, a breakout's the request
/// evaluation's), the request evaluation's detection (`scenario::evaluate`'s, embedded here: the
/// 52-week detector stamps no base low), the runner's read and its candidate row (`now.runner`);
/// `family_code` = the Family code the candidate row carries, read or not.
fn reason_now(now: &mut Value, runner: &RunnerView, family_code: Option<&str>) {
    if let Some(scenario) = now.get_mut("scenario").filter(|s| s.is_object()) {
        let source = str_of(scenario, "source").unwrap_or("").to_string();
        let status = str_of(scenario, "status").unwrap_or("").to_string();
        let code = str_of(scenario, "code").unwrap_or("—").to_string();
        let reason = str_of(scenario, "reason").unwrap_or("—").to_string();
        if let Some(detection) = scenario.get_mut("detection").filter(|d| d.is_object()) {
            let detector = str_of(detection, "detector").unwrap_or("—").to_string();
            blank::reason_nulls(detection, |key: &str| match key {
                "base_low" if detector == "MOMENTUM_52W" => blank::not_applicable(
                    "52주 신고가 검출(MOMENTUM_52W)은 베이스 저점을 찍지 않음 — 베이스 저점은 박스 돌파(RECTANGLE) 검출의 박스 하단",
                ),
                "age_trading_days" => blank::unjudgeable(
                    "거래일 달력으로 검출일부터 마지막 일봉까지 거래일 수를 세지 못함",
                    "거래일 달력",
                    "범위 밖",
                ),
                _ => missing_value(key, "요청 평가의 돌파 검출"),
            });
        }
        let runner_record = source == "RUNNER_CANDIDATE";
        blank::reason_nulls(scenario, |key: &str| match key {
            "reason" if status == "SCENARIO" => {
                blank::not_applicable("시나리오가 있음 — 사유는 시나리오가 없을 때만 싣는다")
            }
            "detection" if runner_record => blank::not_applicable(
                "셋업 패키지의 시나리오는 러너 후보 기록 — 요청 때 돌파 검출로 다시 만들지 않음",
            ),
            "state" if runner_record && status == "NOT_READY" => blank::unjudgeable(
                format!("러너 원천을 읽지 못함 — {reason}"),
                "러너 상태 DB(runtime.sqlite)",
                "읽지 못함",
            ),
            "state" | "detection" if status == "NOT_READY" => blank::not_ready(
                format!("요청 평가가 판정 전에 멈춤({code}) — {reason}"),
                None,
                None,
                "",
            ),
            // The code is `status_reason.code` — a sentence names none (G1).
            "state" if runner_record => {
                blank::not_applicable("러너 셋업 시나리오 없음 — 트리거 대비 상태 없음")
            }
            "state" => blank::not_applicable("요청 평가에 시나리오 없음 — 트리거 대비 상태 없음"),
            "detection" if code == "NO_LIVE_DETECTION" => {
                blank::not_applicable("최근 5거래일 안 돌파 검출 없음 — 검출 블록 없음")
            }
            "detection" => blank::unjudgeable(
                format!("돌파 검출 블록 없음({code}) — {reason}"),
                "S04 요청 평가 detection",
                "블록 없음",
            ),
            _ => missing_value(key, "계획 now.scenario"),
        });
    }
    let unread = runner.status != "READY";
    let (_, _, absent) = runner.absent();
    let candidate = runner.candidate.as_ref();
    let has_scenario = runner.scenario().is_some();
    if let Some(block) = now.get_mut("runner").filter(|r| r.is_object()) {
        let family_read = !block["family"].is_null();
        blank::reason_nulls(block, |key: &str| {
            if unread {
                return blank::unjudgeable(
                    format!("러너 원천을 읽지 못함 — {absent}"),
                    "러너 상태 DB(runtime.sqlite)",
                    "읽지 못함",
                );
            }
            let Some(row) = candidate else {
                return match key {
                    "tracked" | "candidates" => missing_value(key, "러너 종목 조회"),
                    _ => blank::not_applicable(absent.clone()),
                };
            };
            if let Some(why) = own_reason(row, key) {
                return why;
            }
            match key {
                "tracked" | "candidates" => missing_value(key, "러너 종목 조회"),
                "entry_state" | "last_why_not" if !has_scenario => blank::not_applicable(
                    "시나리오 준비(SCENARIO_READY) 전 — 진입 상태·진입 거절 기록 없음",
                ),
                "last_why_not" => blank::not_applicable("진입을 거절한 기록 없음"),
                "family_at" | "family_eligible" => match (family_code, family_read) {
                    (Some(code), false) => blank::unjudgeable(
                        format!(
                            "러너 후보 행의 가격 행동 유형 코드 {code} 를 이 빌드의 유형 목록에서 찾지 못함"
                        ),
                        "러너 후보 행 family",
                        "형식 오류",
                    ),
                    (Some(_), true) => blank::unjudgeable(
                        "러너 후보 행에 가격 행동 유형 판정 시각(at)이 없음",
                        "러너 후보 행 family.at",
                        "값 없음",
                    ),
                    (None, _) => own_reason(row, "family").unwrap_or_else(|| {
                        blank::not_applicable("러너 후보 행에 가격 행동 유형(60분봉)이 찍히지 않음")
                    }),
                },
                _ if row.get(key).is_none() => missing_column(key, "러너 후보 행"),
                _ => missing_value(key, "러너 후보 행"),
            }
        });
    }
}

/// The grade block: the runner's §3-3 grade document, cut to its breakdown.
fn grade_value(runner: &RunnerView, grade: Option<&Value>) -> Value {
    let Some(g) = grade else {
        let reason = runner
            .grade
            .as_ref()
            .and_then(|g| str_of(g, "blank_reason"))
            .map(str::to_string)
            .unwrap_or_else(|| {
                if runner.candidate.is_some() {
                    "러너가 이 후보의 등급을 게시하지 않음".to_string()
                } else {
                    "후보 등급은 러너 후보에만 매긴다 — 이 종목은 지금 러너 후보가 아님".to_string()
                }
            });
        return json!({"grade": null, "starter_grade": null, "blank_reason": reason});
    };
    let missing: Vec<Value> = g["axes_missing"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|m| json!({"axis": m["axis"].clone(), "outcome": m["outcome"].clone(), "why": m["why"].clone()}))
        .collect();
    let playbook_axes: Vec<Value> = g["playbook"]["axes"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|a| json!({"axis": a["axis"].clone(), "score": a["score"].clone(), "state": a["state"].clone(), "why": a["why"].clone()}))
        .collect();
    let mut out = json!({
        "grade": g["grade"].clone(),
        "starter_grade": g["starter_grade"].clone(),
        "rule_version": g["rule_version"].clone(),
        "a_reachable": g["a_reachable"].clone(),
        "axes_hit": g["axes_hit"].clone(),
        "axes_missing": missing,
        "playbook_score": g["playbook"]["score"].clone(),
        "playbook_range": g["playbook"]["range"].clone(),
        "playbook_axes": playbook_axes,
        "source_eligible": g["source_eligible"].clone(),
        "source_tags": g["source_tags"].clone(),
        "blank_reason": g["blank_reason"].clone(),
    });
    // Since generation 29 the document is the card in the runner's day record
    // (`analysis::bot::card_grade`): its basis, session, setup and score beside the grade.
    let card = g["basis"].is_string();
    if card && let Value::Object(map) = &mut out {
        for key in [
            "basis",
            "card_session",
            "card_setup",
            "card_score_ppm",
            "card_updated_at",
            "admitted_grades",
            "admitted_basis",
            "admitted_reason",
        ] {
            map.insert(key.into(), g[key].clone());
            let why = format!("{key}_blank_reason");
            if !g[why.as_str()].is_null() {
                map.insert(why.clone(), g[why.as_str()].clone());
            }
        }
        for key in [
            "grade",
            "starter_grade",
            "rule_version",
            "a_reachable",
            "source_eligible",
        ] {
            let why = format!("{key}_blank_reason");
            if !g[why.as_str()].is_null() {
                map.insert(why.clone(), g[why.as_str()].clone());
            }
        }
    }
    let report = || {
        blank::not_applicable(
            "§3-3 축 등급 보고서는 기록만 하고 진입 관문이 아님 — 러너 기록 세대 29부터 저장하지 않음",
        )
    };
    // The runner's grade report (`stock_strategy::candidate_grade`): no starter grade while the
    // undecided axes could still lift a B/C to A; no source verdict while no source holds and
    // not every source is decided against.
    let grade_word = str_of(g, "grade").unwrap_or("—").to_string();
    blank::reason_nulls(&mut out, |key: &str| match key {
        "playbook_score" | "playbook_range" if card => report(),
        "starter_grade" if g["a_reachable"] == Value::Bool(true) => blank::unjudgeable(
            format!(
                "스타터 등급 미확정 — 등급 {grade_word}이지만 측정 못 한 축이 A 로 올릴 수 있음"
            ),
            "러너 등급 문서 axes_missing",
            "측정 못 한 축",
        ),
        "source_eligible" => blank::unjudgeable(
            "출처 미결 — 충족한 출처 검색식이 없고 모든 출처가 불충족으로 판정되지도 않음",
            "러너 등급 문서 source_eligible",
            "미결",
        ),
        "playbook_score" | "playbook_range" => blank::unjudgeable(
            "러너 등급 문서에 플레이북 점수(playbook)가 없음",
            "러너 등급 문서 playbook",
            "값 없음",
        ),
        _ => missing_value(key, "러너 등급 문서"),
    });
    out
}

#[allow(clippy::too_many_arguments)]
fn wait_value(
    input: &PlanInput<'_>,
    floor: &FloorView,
    coords: Option<&Coordinates>,
    close: Price,
    chase: Option<Price>,
    arm: Option<Price>,
    zone: Option<Value>,
    s04: &Value,
    zone_set: Option<&ZoneSet>,
    tol: i64,
    zone_json: &dyn Fn(&Zone) -> Value,
) -> Value {
    let market = input.market;
    let Some(c) = coords else {
        // No scenario: what the rule waits for is a detection.
        let resistance = zone_set.and_then(|set| {
            set.resistances()
                .into_iter()
                .find(|z| z.lo.raw() > close.raw() - tol)
                .map(zone_json)
        });
        let detectors: Vec<Value> = s04["detectors"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|d| {
                let level = match str_of(d, "detector") {
                    Some("MOMENTUM_52W") => d["facts"]["high_52w"].as_str().map(str::to_string),
                    Some("RECTANGLE") => d["facts"]["box_top"].as_f64().map(|v| format!("{v}")),
                    _ => None,
                };
                let unmet: Vec<&str> = d["reasons"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .map(reason_word)
                    .collect();
                let mut row = json!({
                    "detector": d["detector"].clone(),
                    "level": level,
                    "evaluated": d["evaluated"].clone(),
                    "unmet": unmet,
                    "blank_reason": d["blank_reason"].clone(),
                });
                // An evaluated detector (an unevaluated one says why in `blank_reason`).
                if d["evaluated"] == Value::Bool(true) {
                    blank::reason_nulls(&mut row, |key: &str| match key {
                        "level" => blank::unjudgeable(
                            "검출기 사실에 기준 레벨(52주 고가·박스 상단)이 유한한 값으로 없음",
                            "S04 요청 평가 detectors facts",
                            "값 없음",
                        ),
                        _ => missing_value(key, "S04 요청 평가 검출기"),
                    });
                }
                row
            })
            .collect();
        let text = no_plan_wait_text(market, s04, &detectors, resistance.as_ref());
        let mut out = json!({
            "trigger": null, "arm_price": null, "chase_limit": null, "chase_cap_bp": null,
            "distance_bp": null, "zone": null, "zone_blank_reason": null,
            "conditions": [], "detectors": detectors, "nearest_resistance": resistance,
            "text": text,
        });
        blank::reason_nulls(&mut out, |key: &str| match key {
            "nearest_resistance" if zone_set.is_none() => blank::unjudgeable(
                "지지·저항 존 커널이 이 일봉으로 존을 만들지 못함",
                "지지·저항 존(build_zones)",
                "계산 불가",
            ),
            "nearest_resistance" => blank::not_applicable("마지막 종가 위에 저항 존 없음"),
            "trigger" | "arm_price" | "chase_limit" | "chase_cap_bp" | "distance_bp" | "zone" => {
                blank::not_applicable(
                    "시나리오 없음 — 트리거·무장가·추격 상한·트리거 존은 돌파 검출로 시나리오가 서야 정해짐",
                )
            }
            _ => missing_value(key, "계획 wait"),
        });
        return out;
    };
    let floor_words = floor.words(market);
    let conditions = vec![
        condition_value(
            market,
            "ARM",
            Some(input.ir.entry.can_arm.as_str()),
            c.entry,
            arm,
            &floor_words,
        ),
        condition_value(
            market,
            "TRIGGER",
            Some(input.ir.entry.can_trigger.as_str()),
            c.entry,
            arm,
            &floor_words,
        ),
        runner_rule(json!({
            "code": "FAMILY",
            "expression": null,
            "text": "60분봉 가격 행동 유형이 '돌파 지속'일 때만 진입(패키지 허용 유형)",
            "blank_reason": null,
        })),
        runner_rule(json!({
            "code": "ORDER",
            "expression": null,
            "text": chase.map(|p| format!(
                "진입 주문 = 지정가 {} 매수(트리거 +{} 추격 상한 — 그보다 비싸게 사지 않음)",
                money(market, p), pct_abs(i64::from(ChaseArchetype::Breakout.cap_bp()))
            )),
            "blank_reason": if chase.is_none() { json!("추격 상한을 호가 단위에 놓을 수 없음") } else { Value::Null },
        })),
    ];
    let distance = bp(c.entry, close, close);
    let zone_blank = if zone.is_none() {
        json!(if zone_set.is_none() {
            "존 계산 불가"
        } else {
            "트리거 가격에 겹치는 지지·저항 존 없음 — 트리거 = 검출 돌파선"
        })
    } else {
        Value::Null
    };
    let text = format!(
        "기다리는 자리: 트리거 {}{} · 조건: {}",
        money(market, c.entry),
        zone.as_ref()
            .map_or(String::new(), |z| format!(" — {}", zone_words(market, z))),
        [
            arm.map(|p| format!("15분봉 종가 {} 이상 마감(무장)", money(market, p))),
            Some(format!(
                "15분봉 종가 {} 이상·발화 틱 거래량 2배 이상·장중 거래대금 {} 이상이면 진입",
                money(market, c.entry),
                floor_words
            )),
            chase.map(|p| format!("지정가 상한 {}", money(market, p))),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" → ")
    );
    let mut out = json!({
        "trigger": px(c.entry),
        "arm_price": arm.map(px),
        "chase_limit": chase.map(px),
        "chase_cap_bp": ChaseArchetype::Breakout.cap_bp(),
        "distance_bp": distance,
        "zone": zone,
        "zone_blank_reason": zone_blank,
        "conditions": conditions,
        "detectors": [],
        "nearest_resistance": null,
        "text": text,
    });
    blank::reason_nulls(&mut out, |key: &str| match key {
        "nearest_resistance" => blank::not_applicable(
            "시나리오가 있으면 기다리는 자리는 트리거와 그 존 — 위 저항 존은 시나리오가 없을 때만 싣는다",
        ),
        "arm_price" => blank::unjudgeable(
            format!(
                "무장가(트리거 +{})를 가격 눈금에 놓지 못함",
                pct_abs(LEVEL_BUFFER_BP)
            ),
            "트리거 가격",
            "눈금 밖",
        ),
        "chase_limit" => blank::unjudgeable(
            "추격 상한을 호가 단위에 놓을 수 없음",
            "트리거 가격",
            "호가 단위 밖",
        ),
        "distance_bp" => blank::unjudgeable(
            "트리거와 마지막 종가의 가격 단위가 다르거나 종가가 0 이하라 거리를 잴 수 없음",
            "마지막 완료 일봉 종가",
            "단위 불일치·0 이하",
        ),
        _ => missing_value(key, "계획 wait"),
    });
    out
}

/// A plan condition that is the runner's own rule (the Family gate, the order's limit), not one
/// of the package's guard expressions: it has no expression to show.
fn runner_rule(mut condition: Value) -> Value {
    let rule = match str_of(&condition, "code") {
        Some("FAMILY") => "패키지 허용 가격 행동 유형",
        Some("ORDER") => "트리거 + 추격 상한 지정가 주문",
        _ => "러너 진입 규칙",
    };
    blank::reason_nulls(&mut condition, |key: &str| match key {
        "expression" => blank::not_applicable(format!(
            "패키지 조건식이 아닌 러너 규칙({rule}) — 원 식 없음"
        )),
        "text" => blank::unjudgeable(
            "추격 상한을 호가 단위에 놓을 수 없음",
            "트리거 가격",
            "호가 단위 밖",
        ),
        _ => missing_value(key, "계획 조건"),
    });
    condition
}

fn no_plan_wait_text(
    market: MarketId,
    s04: &Value,
    detectors: &[Value],
    resistance: Option<&Value>,
) -> String {
    let code = str_of(&s04["verdict"], "code").unwrap_or("");
    let head = match code {
        "NO_LIVE_DETECTION" => {
            let parts: Vec<String> = detectors
                .iter()
                .map(|d| {
                    let name = match str_of(d, "detector") {
                        Some("MOMENTUM_52W") => "52주 신고가 돌파",
                        Some("RECTANGLE") => "박스 상단 돌파",
                        _ => "돌파",
                    };
                    let level = str_of(d, "level")
                        .and_then(|l| l.parse::<f64>().ok())
                        .map_or(String::new(), |v| {
                            format!(
                                " {}",
                                match market {
                                    MarketId::Kr => format!("{}원", outlook::num(v, 0)),
                                    MarketId::Us => format!("${}", outlook::num(v, 2)),
                                }
                            )
                        });
                    let unmet: Vec<&str> = d["unmet"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_str)
                        .collect();
                    if d["evaluated"] != Value::Bool(true) {
                        format!(
                            "{name}(판정 안 됨: {})",
                            str_of(d, "blank_reason").unwrap_or("—")
                        )
                    } else if unmet.is_empty() {
                        format!("{name}{level}")
                    } else {
                        format!("{name}{level}(마지막 일봉 미달: {})", unmet.join(" · "))
                    }
                })
                .collect();
            format!(
                "기다리는 자리: 돌파 검출 — {} · 검출된 날 트리거·손절·사다리가 정해진다",
                parts.join(" / ")
            )
        }
        "STALE_BREAKOUT" => {
            "기다리는 자리: 이미 트리거에서 10% 넘게 올라 이 돌파는 지나감 — 새 베이스와 새 돌파 검출을 기다린다".to_string()
        }
        "HORIZON_EXPIRED" => {
            "기다리는 자리: 이 돌파의 유효기간(검출 뒤 5거래일)이 지남 — 새 돌파 검출을 기다린다".to_string()
        }
        _ => format!(
            "기다리는 자리: 시나리오가 성립하지 않음 — {}",
            str_of(&s04["verdict"], "reason").unwrap_or("시나리오 판정에 사유 문장 없음")
        ),
    };
    match resistance {
        Some(z) => format!("{head} · 가장 가까운 위 {}", zone_words(market, z)),
        None => head,
    }
}

fn evidence_text(
    market: MarketId,
    zone: Option<&Value>,
    items: &[Value],
    last_break: Option<&Value>,
) -> String {
    let mut parts = Vec::new();
    if let Some(z) = zone {
        let structure: Vec<&str> = z["structure_sources"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(source_word)
            .collect();
        parts.push(format!(
            "트리거 {}{}",
            zone_words(market, z),
            if structure.is_empty() {
                String::new()
            } else {
                format!(" · 시장구조 {}", structure.join("·"))
            }
        ));
    }
    if let Some(b) = last_break {
        parts.push(break_words(b));
    }
    for item in items {
        if let Some(text) = str_of(item, "text") {
            parts.push(text.to_string());
        }
    }
    format!("근거(관측 통계, 진입 조건 아님): {}", parts.join(" · "))
}

/// The latest swing break in words.
fn break_words(b: &Value) -> String {
    format!(
        "마지막 스윙 구조 {} {} {}",
        str_of(b, "at").unwrap_or("—"),
        match str_of(b, "direction") {
            Some("BULL") => "상승",
            Some("BEAR") => "하락",
            _ => "",
        },
        // In words (10-26 phone check: "상승 CHoCH"): BOS = the swing broke in the trend's own
        // direction, CHoCH = the first break against it (the trend's character changed).
        match str_of(b, "type") {
            Some("BOS") => "구조 돌파",
            Some("CHOCH") => "추세 전환",
            _ => "",
        }
    )
}

/// The summary's evidence line: the measured frequencies (blank scopes
/// without their reasons) and the latest swing break.
fn evidence_headline(items: &[Value], last_break: Option<&Value>) -> String {
    let mut parts: Vec<String> = items
        .iter()
        .filter(|i| i["measured"] == Value::Bool(true))
        .filter_map(|i| str_of(i, "short").map(str::to_string))
        .collect();
    if parts.is_empty() {
        parts.push("같은 조건의 과거 빈도 — 비율을 낼 표본 없음".to_string());
    }
    if let Some(b) = last_break {
        parts.push(break_words(b));
    }
    format!("근거(관측 통계, 진입 조건 아님): {}", parts.join(" · "))
}

/// `zone_miss` = why the stop has no zone when the engine made none or its zone is the
/// trigger's (`None` = no zone overlaps the stop's anchor).
#[allow(clippy::too_many_arguments)]
fn stop_value(
    market: MarketId,
    model: PlanModel,
    coords: Option<&Coordinates>,
    chase: Option<Price>,
    floor: Option<Price>,
    floor_source: Option<&str>,
    s04: &Value,
    zone: Option<Value>,
    zone_miss: Option<&str>,
) -> Value {
    let Some(c) = coords else {
        return json!({"price": null, "blank_reason": "시나리오가 없어 손절 좌표도 없음"});
    };
    let Some(stop) = c.stop else {
        return json!({"price": null, "blank_reason": "좌표에 손절가 없음"});
    };
    let width_trigger = bp(c.entry, stop, c.entry);
    let width_limit = chase.and_then(|limit| bp(limit, stop, limit));
    if let PlanModel::XModel(rules) = model {
        // §4-1: the stop is the hard stop H = X − cushion.
        let cushion = c
            .floor
            .and_then(|x| Fixed::new(x.raw() - stop.raw(), x.scale()).ok())
            .filter(|cushion| cushion.raw() > 0);
        let text = format!(
            "하드 손절 H {}(트리거 대비 {}){}",
            money(market, stop),
            width_trigger.map_or("—".into(), |b| pct(-b)),
            match (c.floor, cushion) {
                (Some(x), Some(cushion)) => format!(
                    " — 무효화선 X {}(베이스 존 하단) − 쿠션 {}({} ATR)",
                    money(market, x),
                    money(market, cushion),
                    ppm_ratio(rules.cushion_atr_ppm)
                ),
                _ => " — 무효화선 X 없음".to_string(),
            }
        );
        return json!({
            "price": px(stop),
            "source": c.source,
            "basis": "HARD_STOP",
            "floor": c.floor.map(px),
            "floor_source": floor_source.filter(|_| c.source == "REQUEST_EVALUATION"),
            "support_zone_sources": s04.get("scenario").filter(|s| s.is_object() && c.source == "REQUEST_EVALUATION").map(|s| s["support_zone_sources"].clone()),
            "atr_floor_widened": null,
            "width_bp_from_trigger": width_trigger,
            "width_bp_from_limit": width_limit,
            "max_width_bp": rules.width_cap_ppm / 100,
            "width_basis": "ANCHOR_MINUS_H",
            "formula": format!(
                "하드 손절 H = 무효화선 X(돌파한 베이스 존 하단, 3 ATR 안) − 쿠션 {} ATR, 호가 단위 내림 — X 구조가 없으면 시나리오를 만들지 않음 · 손절 폭 = (트리거 − H) ÷ 트리거 ≤ {} · 장중 체결가가 H 이하면 확인 없이 보호 청산 — 현행 산식 그대로(이 화면은 손절을 바꾸지 않음)",
                ppm_ratio(rules.cushion_atr_ppm),
                ppm_pct(rules.width_cap_ppm)
            ),
            "zone": zone,
            "zone_blank_reason": if zone.is_none() { json!(zone_miss.unwrap_or("무효화선 근처에 겹치는 지지 존 없음")) } else { Value::Null },
            "text": text,
            "blank_reason": null,
        });
    }
    let scenario = s04.get("scenario").filter(|s| s.is_object());
    let request = c.source == "REQUEST_EVALUATION";
    let floor_words = match (request, floor_source) {
        (true, Some("base_low")) => {
            floor.map(|f| format!("지지 겹침 구간 하단 {} − 0.4 ATR", money(market, f)))
        }
        (true, Some("base_low_too_deep")) => floor.map(|f| {
            format!(
                "가장 가까운 지지 겹침 구간이 3 ATR 보다 깊어 돌파선 {} − 0.4 ATR",
                money(market, f)
            )
        }),
        (true, Some(_)) => floor.map(|f| {
            format!(
                "트리거 아래 지지 겹침 구간이 없어 돌파선 {} − 0.4 ATR",
                money(market, f)
            )
        }),
        _ => None,
    };
    let widened = scenario
        .filter(|_| request)
        .and_then(|s| s["atr_floor_widened"].as_bool());
    let text = format!(
        "손절 {}(트리거 대비 {}){}{}",
        money(market, stop),
        width_trigger.map_or("—".into(), |b| pct(-b)),
        floor_words.map_or(String::new(), |w| format!(" — {w}")),
        if widened == Some(true) {
            " · 1.0 ATR 최소 폭으로 넓힘"
        } else {
            ""
        }
    );
    json!({
        "price": px(stop),
        "source": c.source,
        "basis": "BASE_LOW",
        "floor": floor.filter(|_| request).map(px),
        "floor_source": floor_source.filter(|_| request),
        "support_zone_sources": scenario.filter(|_| request).map(|s| s["support_zone_sources"].clone()),
        "atr_floor_widened": widened,
        "width_bp_from_trigger": width_trigger,
        "width_bp_from_limit": width_limit,
        "max_width_bp": MAX_STOP_WIDTH_BP,
        "width_basis": "LIMIT_MINUS_STOP",
        "formula": "손절 = 지지 겹침 구간 하단(3 ATR 안, 없으면 돌파선) − 0.4 ATR, 트리거보다 최소 1.0 ATR 아래, 호가 단위 내림 — 현행 산식 그대로(이 화면은 손절을 바꾸지 않음)",
        "zone": zone,
        "zone_blank_reason": if zone.is_none() { json!(zone_miss.unwrap_or("손절 근처에 겹치는 지지 존 없음")) } else { Value::Null },
        "text": text,
        "blank_reason": null,
    })
}

/// One ladder row: a leg 2/3 is one limit price (no range end); the main entry's range ends at
/// the chase limit, the starter's band starts at its lower edge — both on the tick grid.
fn row(
    leg: &str,
    price: Option<Price>,
    price_to: Option<Price>,
    share: &str,
    source: Option<&str>,
    condition: String,
) -> Value {
    let mut out = json!({
        "leg": leg,
        "price": price.map(px),
        "price_to": price_to.map(px),
        "order": "LIMIT",
        "share": share,
        "source": source,
        "condition": condition,
    });
    blank::reason_nulls(&mut out, |key: &str| match (key, leg) {
        ("price_to", "LEG2" | "LEG3") => {
            blank::not_applicable("2·3차는 한 가격의 지정가 — 가격 범위 끝 없음")
        }
        ("price_to", "MAIN") => blank::unjudgeable(
            "추격 상한을 호가 단위에 놓을 수 없음 — 본진입 지정가 범위 끝 없음",
            "트리거 가격",
            "호가 단위 밖",
        ),
        ("price", "STARTER") => blank::unjudgeable(
            "스타터 밴드 하단(트리거 아래 밴드)을 호가 단위에 놓지 못함",
            "트리거 가격",
            "호가 단위 밖",
        ),
        _ => missing_value(key, "진입 사다리 행"),
    });
    out
}

/// The starter's inputs as the runner hands them to the planner
/// (`runner.rs` starters, `plan.rs` `plan_starters`): the band, the limit (the
/// last close on the tick grid — the runner's is the ask), the §5-2 decision,
/// the key-level supports below the price and `FEATURE.atr_14` on the price
/// grid.
struct StarterInputs {
    band_bp: u32,
    band_lo: Option<Price>,
    family_known: bool,
    limit: Option<Price>,
    eligible: bool,
    reason: &'static str,
    supports: Vec<i128>,
    atr: Option<i128>,
    /// Whether `FEATURE.atr_14` was measured (no `atr` with it = off the price grid).
    atr_measured: bool,
}

fn starter_inputs(
    market: MarketId,
    c: &Coordinates,
    close: Price,
    atr_fact: Option<Fixed>,
    family: Option<Family>,
    (grade, graded): (Option<&Value>, bool),
    runner_levels: &Option<KeyLevels>,
) -> StarterInputs {
    let band_bp = chase_archetype(family).cap_bp();
    let band_lo = scaled(c.entry, -i64::from(band_bp), RoundMode::Up)
        .and_then(|p| round_to_market_tick(market, p, RoundMode::Up).ok());
    // The runner's starter: its card admitted (C2), then the band (decision h) — the §3-3 grade,
    // the source and the extension are recorded by the runner, never checked.
    let decision = match card_admitted(grade, graded) {
        Err(reason) => StarterDecision {
            eligible: false,
            reason,
        },
        Ok(()) => decide_starter_band(
            i128::from(close.raw()),
            i128::from(c.entry.raw()),
            ApproachSide::Below,
            band_bp,
        ),
    };
    let supports: Vec<i128> = runner_levels
        .as_ref()
        .and_then(|levels| build_structures_below(levels, Some(close), None).ok())
        .unwrap_or_default()
        .into_iter()
        .map(|p| i128::from(p.raw()))
        .collect();
    StarterInputs {
        band_bp,
        band_lo,
        family_known: family.is_some(),
        limit: round_to_market_tick(market, close, RoundMode::Nearest).ok(),
        eligible: decision.eligible,
        reason: decision.reason,
        supports,
        atr: atr_fact.and_then(|f| atr_on_grid(f, close.scale())),
        atr_measured: atr_fact.is_some(),
    }
}

/// The starter block of the ladder.
fn starter_json(st: &StarterInputs) -> Value {
    let mut out = json!({
        "eligible_now": st.eligible,
        "reason": st.reason,
        "band_bp": st.band_bp,
        "band_lo": st.band_lo.map(px),
        "band_basis": if st.family_known { "RUNNER_FAMILY" } else { "FAMILY_UNKNOWN" },
        "limit_basis": "D1_CLOSE",
        "limit": st.limit.map(px),
        "supports_below": st.supports.iter().map(|raw| raw.to_string()).collect::<Vec<_>>(),
        "atr": st.atr.map(|raw| raw.to_string()),
    });
    blank::reason_nulls(&mut out, |key: &str| match key {
        "band_lo" => blank::unjudgeable(
            "스타터 밴드 하단(트리거 아래 밴드)을 호가 단위에 놓지 못함",
            "트리거 가격",
            "호가 단위 밖",
        ),
        "limit" => blank::unjudgeable(
            "마지막 종가를 호가 단위에 놓을 수 없음",
            "마지막 완료 일봉 종가",
            "호가 단위 밖",
        ),
        "atr" if !st.atr_measured => blank::unjudgeable(
            "ATR(14)을 잴 완료 일봉이 모자람 — 사다리의 ATR 바닥 없음",
            "완료 일봉",
            "봉 부족",
        ),
        "atr" => blank::unjudgeable(
            "ATR(14)을 가격 눈금에 놓지 못함 — 사다리의 ATR 바닥 없음",
            "FEATURE.atr_14",
            "눈금 밖",
        ),
        _ => missing_value(key, "스타터 입력"),
    });
    out
}

/// The starter row: the band under the trigger and when it is taken.
fn starter_row(
    market: MarketId,
    c: &Coordinates,
    st: &StarterInputs,
    share: &str,
    planned_limit: Option<Price>,
) -> Value {
    row(
        "STARTER",
        st.band_lo,
        Some(c.entry),
        share,
        Some("band"),
        format!(
            "가격이 트리거 아래 {} 안({}~{} 미만)이면 그때 호가로 즉시{} — 카드 등급이 러너 진입 등급(기본 A·B) 밖이면 받지 않음",
            pct_abs(i64::from(st.band_bp)),
            st.band_lo.map_or("—".into(), |p| money(market, p)),
            money(market, c.entry),
            planned_limit.map_or(String::new(), |limit| format!(
                "(마지막 종가 기준 {})",
                money(market, limit)
            ))
        ),
    )
}

/// The ladder rows in one line; `with_share` adds each tranche's share.
fn ladder_words(
    market: MarketId,
    rows: &[Value],
    st: &StarterInputs,
    scale: u8,
    with_share: bool,
) -> String {
    rows.iter()
        .map(|r| {
            let leg = match str_of(r, "leg") {
                Some("STARTER") => "스타터",
                Some("MAIN") => "본진입",
                Some("LEG2") => "2차",
                Some("LEG3") => "3차",
                _ => "—",
            };
            let price = str_of(r, "price").and_then(|t| parse_price(t, scale));
            let to = str_of(r, "price_to").and_then(|t| parse_price(t, scale));
            let share = str_of(r, "share").unwrap_or("");
            let tail = if with_share && str_of(r, "leg") != Some("STARTER") {
                format!("({share})")
            } else {
                String::new()
            };
            match (str_of(r, "leg"), price, to) {
                (Some("STARTER"), lo, Some(t)) => format!(
                    "{leg} {}~{} 미만에서 {share}({})",
                    lo.map_or("—".into(), |p| money(market, p)),
                    money(market, t),
                    if st.eligible {
                        "마지막 종가 기준 지금 조건 충족".to_string()
                    } else {
                        format!("지금 미충족: {}", starter_reason_word(st.reason))
                    }
                ),
                (_, Some(p), Some(t)) => {
                    format!("{leg} {}~{}{tail}", money(market, p), money(market, t))
                }
                (_, Some(p), None) => format!("{leg} {}{tail}", money(market, p)),
                _ => format!("{leg} —"),
            }
        })
        .collect::<Vec<_>>()
        .join(" → ")
}

/// A leg's source in words.
fn leg_source_words(code: &str) -> &'static str {
    match code {
        "structure" => "아래 지지 레벨",
        "atr" => "ATR 바닥",
        _ => "되돌림 구간",
    }
}

fn ladder_value(
    input: &PlanInput<'_>,
    package: &Value,
    model: PlanModel,
    coords: Option<&Coordinates>,
    chase: Option<Price>,
    starter: Option<&StarterInputs>,
    x_planned: Option<&Result<XPlan, XRefusal>>,
) -> Value {
    let active = package["plans_starter"].as_bool().unwrap_or(false);
    let version = str_of(package, "version").unwrap_or("—").to_string();
    let tranche = str_of(package, "tranche_policy").unwrap_or("—").to_string();
    let (Some(c), Some(st)) = (coords, starter) else {
        return json!({
            "active": active, "version": version, "tranche_policy": tranche,
            "model": model.code(),
            "rows": [], "if_active": null,
            "share_rule": match model { PlanModel::XModel(rules) => x_share_rule(rules.geometry), _ => V1_SHARE_RULE },
            "text": null, "blank_reason": "시나리오가 없어 진입 사다리도 없음",
        });
    };
    match (model, x_planned) {
        (PlanModel::XModel(rules), Some(planned)) => x_ladder_value(
            input.market,
            &version,
            &tranche,
            c,
            chase,
            st,
            planned,
            rules.geometry,
        ),
        _ => v1_ladder_value(input.market, active, &version, &tranche, c, chase, st),
    }
}

const V1_SHARE_RULE: &str = "스타터 = 계획 수량의 1/3(올림) · 2차 ≤ 스타터 · 3차 = 나머지(≤ 2차) — 세 칸 합계가 1R 계획 수량, 본진입은 스타터가 남긴 1R 잔여(2·3차와 같은 잔여의 다른 갈래), 손절은 하나";
const X_SHARE_RULE: &str = "전 트랜치(스타터·본진입·2·3차)가 모두 체결된다고 보고 계획 평단 기준 Σ 수량×(가격 − 하드 손절 H) ≤ 1R — 비중은 트랜치 3개 이하면 균등, 4개면 3:2:2:2 · 2·3차는 무효화선 X 위·스타터 아래에만 · 2·3차 자리가 없으면 스타터 1/3 + 본진입(트리거 확인) 2/3 — 1R 전부를 스타터에 즉시 싣지 않는다(본진입 자리도 없으면 스타터만 1R 의 1/3) · 본진입 뒤에도 2·3차 유지 · 기간 안에 만료된 2·3차는 다음 거래일 같은 값으로 다시 건다(X 유지·시나리오 유효·kill 이력 없음)";

/// The §4-1 share rule of the pinned ladder, in the desk's words (FIX-1025 H2 / C6(d): V2 = the
/// starter weighed 2 and legs 1 · 1 in `[X, E)` clear of the tranche above, a leg that does not
/// fit folding into the starter, no main above `E` — `swing_ladder::plan_entry_half`).
fn x_share_rule(geometry: LadderGeometry) -> &'static str {
    if geometry == LadderGeometry::V2 {
        X_SHARE_RULE_V2
    } else {
        X_SHARE_RULE
    }
}

const X_SHARE_RULE_V2: &str = "스타터(진입 자리)와 2·3차가 모두 체결된다고 보고 계획 평단 기준 Σ 수량×(가격 − 하드 손절 H) ≤ 1R — 비중은 스타터 2 : 2차 1 : 3차 1, 놓지 못한 다리의 몫은 스타터로(다리 하나면 3 : 1, 없으면 스타터 하나에 계획 전부) · 진입 위 본진입은 두지 않음(진입 위 추가는 눌림 저점이 확인된 불타기 몫) · 2차 = 진입에서 0.75 ATR 이상 아래의 가장 가까운 지지(무효화선 X 이상), 없으면 진입 − 1.0 ATR · 3차 = 2차에서 0.75 ATR 이상 아래의 가장 가까운 지지(X 이상), 없으면 진입 − 2.0 ATR 과 2차 − 0.75 ATR 중 낮은 값 · 다리는 X 아래로 가지 않음(X 에서 멈춤) · 바로 위 트랜치와 0.75 ATR 이 안 되는 다리와 그 아래 다리는 놓지 않음 · 0주가 되는 다리도 놓지 않음 · ATR 이 없으면 다리 없이 스타터 하나 · X 는 진입 아래 가장 가까운 강한 일봉·주봉 지지대, 하드 손절 H 는 그 아래(진입 − H 가 주봉 ATR 1.5 배보다 넓으면 진입하지 않음)";

/// The §4-1 ladder (module doc, "The §4-1 plan"): [`x_plan`]'s tranches as
/// shares of the plan.
#[allow(clippy::too_many_arguments)]
fn x_ladder_value(
    market: MarketId,
    version: &str,
    tranche: &str,
    c: &Coordinates,
    chase: Option<Price>,
    st: &StarterInputs,
    planned: &Result<XPlan, XRefusal>,
    geometry: LadderGeometry,
) -> Value {
    // The runner's trigger path when no starter was placed (`plan.rs` `size`,
    // X-model branch): one entry of the whole 1R at the chase limit. A starter
    // plan never puts the whole 1R in at once — with no ladder room it is a
    // third now and two thirds at the trigger (§4-1, STR-27 M6).
    let v2 = geometry == LadderGeometry::V2;
    let mut single_entry = json!({
        "leg": "MAIN",
        "basis": "NO_STARTER",
        "price": px(c.entry),
        "price_to": chase.map(px),
        "share": "1R 전부",
        "text": format!(
            "스타터를 걸지 않았을 때만: 트리거 {} 돌파 확인으로 지정가 {}까지 본진입 한 번에 1R 전부(사다리 없음, 1주당 위험 = 지정가 − 하드 손절 H) — {}",
            money(market, c.entry),
            chase.map_or("—".into(), |p| money(market, p)),
            if v2 {
                "스타터를 건 계획은 스타터 2 : 2·3차 1 : 1 로 나눈다(놓을 다리가 없으면 스타터 하나에 계획 전부, 진입 위 본진입 없음)"
            } else {
                "스타터를 건 계획은 1R 전부를 스타터에 싣지 않는다(2·3차 자리가 없으면 스타터 1/3 + 본진입 2/3)"
            }
        ),
    });
    blank::reason_nulls(&mut single_entry, |key: &str| match key {
        "price_to" => blank::unjudgeable(
            "추격 상한을 호가 단위에 놓을 수 없음 — 본진입 지정가 범위 끝 없음",
            "트리거 가격",
            "호가 단위 밖",
        ),
        _ => missing_value(key, "스타터 없는 본진입"),
    });
    let starter = starter_json(st);
    let (Ok(plan), Some(h)) = (planned, c.stop) else {
        let refusal = planned.as_ref().err().map_or_else(
            || json!({"code": "NO_STOP", "text": "하드 손절 H 가 없어 계획을 세우지 않음"}),
            |r| json!({"code": r.code, "text": r.text}),
        );
        let rows = vec![
            starter_row(market, c, st, "—", None),
            row(
                "MAIN",
                Some(c.entry),
                chase,
                "1R 전부",
                Some("trigger"),
                str_of(&single_entry, "text").unwrap_or("").to_string(),
            ),
        ];
        let text = format!(
            "진입(무효화 모델): {} (스타터·2·3차: {})",
            ladder_words(market, &rows, st, c.entry.scale(), false),
            str_of(&refusal, "text").unwrap_or("—")
        );
        let mut out = json!({
            "active": true,
            "version": version,
            "tranche_policy": tranche,
            "model": "X_MODEL",
            "rows": rows,
            "starter": starter,
            "refusal": refusal,
            "x_plan": null,
            "single_entry": single_entry,
            "if_active": null,
            "share_rule": x_share_rule(geometry),
            "split_example": null,
            "text": text,
            "blank_reason": null,
        });
        let code = str_of(&refusal, "code").unwrap_or("—").to_string();
        let said = str_of(&refusal, "text").unwrap_or("—").to_string();
        blank::reason_nulls(&mut out, |key: &str| match key {
            // An input the plan needs is missing or off the grid, or the runner's rule refuses.
            "x_plan"
                if matches!(
                    code.as_str(),
                    "NO_STOP" | "TICK" | "RISK_BUDGET_UNKNOWN" | "NO_INVALIDATION_LINE"
                ) =>
            {
                blank::unjudgeable(
                    format!("계획을 세우지 않음({code}) — {said}"),
                    "무효화 모델 계획 입력",
                    "값 없음",
                )
            }
            "x_plan" => blank::not_applicable(format!("러너 계획 규칙이 거부({code}) — {said}")),
            _ => x_ladder_blank(key, geometry),
        });
        return out;
    };
    let l = &plan.ladder;
    let h_raw = i128::from(h.raw());
    let total_qty = i128::from(l.planned_qty);
    let scale = c.entry.scale();
    let tag = |mut r: Value, qty: i64, price: Price| {
        let q = i128::from(qty);
        r["qty_ref"] = json!(qty);
        r["risk_share"] = json!(part_pct(
            q * (i128::from(price.raw()) - h_raw),
            l.planned_risk
        ));
        r
    };
    let mut rows = Vec::new();
    rows.push(tag(
        starter_row(
            market,
            c,
            st,
            &part_pct(i128::from(l.starter_qty), total_qty),
            st.limit,
        ),
        l.starter_qty,
        st.limit.unwrap_or(c.entry),
    ));
    if let Some(main) = l.main {
        rows.push(tag(
            row(
                "MAIN",
                Some(c.entry),
                Some(main.price),
                &part_pct(i128::from(main.qty), total_qty),
                Some("trigger"),
                format!(
                    "트리거 {} 돌파 확인 시 지정가 {}까지 — 2·3차 주문은 그대로 둔다",
                    money(market, c.entry),
                    money(market, main.price)
                ),
            ),
            main.qty,
            main.price,
        ));
    }
    for (i, (leg, source)) in l.legs.iter().zip(&l.leg_sources).enumerate() {
        rows.push(tag(
            row(
                if i == 0 { "LEG2" } else { "LEG3" },
                Some(leg.price),
                None,
                &part_pct(i128::from(leg.qty), total_qty),
                Some(source.code()),
                format!(
                    "{} 지정가 대기(스타터 체결 뒤, 무효화선 X {} {} {}) · 체결 안 되면 다음 거래일 같은 값으로 다시 건다(X 유지·유효기간 안)",
                    money(market, leg.price),
                    c.floor.map_or("—".into(), |x| money(market, x)),
                    if v2 { "이상" } else { "위" },
                    leg_source_words(source.code())
                ),
            ),
            leg.qty,
            leg.price,
        ));
    }
    let money_at = |raw: i128| -> Value {
        i64::try_from(raw)
            .ok()
            .and_then(|raw| Fixed::new(raw, scale).ok())
            .map_or(Value::Null, |m| json!(px(m)))
    };
    let average = ratio_price(l.planned_notional, total_qty, scale);
    let per_share = ratio_price(l.planned_notional - h_raw * total_qty, total_qty, scale);
    let tranches = 1 + usize::from(l.main.is_some()) + l.legs.len();
    // §4-1: no ladder room is a third now and two thirds at the trigger;
    // with no main either, the starter alone on a third.
    let split = match (l.legs.is_empty(), l.main.is_some()) {
        (false, _) => "",
        // V2 plans no main above E: no leg laid is the starter alone on the whole plan.
        (true, false) if v2 => {
            " — 바로 위 트랜치와 0.75 ATR 이상 떨어진 X 이상의 2·3차 자리가 없어(또는 ATR 없음 · 0주) 스타터 하나에 계획 전부(진입 위 본진입 없음)"
        }
        (true, true) => {
            " — 무효화선 X 위·스타터 아래에 놓을 2·3차 자리가 없어 스타터 1/3 + 트리거 확인 본진입 2/3(1R 전부를 스타터에 즉시 싣지 않음)"
        }
        (true, false) => {
            " — 2·3차 자리도 본진입 자리도 없어 스타터만 1R 의 1/3(나머지 2/3 는 계획하지 않음)"
        }
    };
    // The notional cap binds when the plan was sized on less than 1R
    // (`plan_invalidation_ladder` `B' = min(B, cap × D / S)`).
    let capped = l.sized_budget < plan.budget_1r;
    let x_text = format!(
        "계획 평단 {}(전 트랜치 체결 가정) − 하드 손절 H {} = 1주당 위험 {} · 트랜치 {tranches}개 Σ 수량×(가격 − H) ≤ 1R{}{}",
        average.map_or("—".into(), |p| money(market, p)),
        money(market, h),
        per_share.map_or("—".into(), |p| money(market, p)),
        split,
        if capped {
            format!(
                " · 종목당 한도({})에 묶여 계획 위험은 1R 의 {}",
                ppm_pct(NOTIONAL_CAP_PPM),
                part_pct(l.planned_risk, plan.budget_1r)
            )
        } else {
            String::new()
        }
    );
    let mut x_plan = json!({
        "basis": "REFERENCE_NAV",
        "reference_nav": money_at(REFERENCE_NAV),
        "budget_1r": money_at(plan.budget_1r),
        "notional_cap": money_at(plan.notional_cap),
        "planned_qty": l.planned_qty,
        "planned_notional": money_at(l.planned_notional),
        "planned_risk": money_at(l.planned_risk),
        "within_1r": l.planned_risk <= plan.budget_1r,
        "sized_budget": money_at(l.sized_budget),
        "notional_capped": capped,
        "planned_average": average.map(px),
        "risk_per_share": per_share.map(px),
        "x_line": c.floor.map(px),
        "hard_stop": px(h),
        "tranches": tranches,
        "rr": plan.rr,
        "rr_mult": plan.rr_mult_ppm as f64 / PPM as f64,
        "text": x_text,
    });
    blank::reason_nulls(&mut x_plan, |key: &str| match key {
        "rr" if c.target.is_none() => blank::not_applicable(
            "고정 목표가가 없어(추적 청산) 계획 평단 기준 손익비 없음 — 곱수 ×1",
        ),
        "rr" => blank::unjudgeable(
            "계획 평단이 하드 손절 H 보다 높지 않아 손익비를 잴 수 없음",
            "계획 평단·하드 손절 H",
            "평단 ≤ H",
        ),
        "reference_nav" | "budget_1r" | "notional_cap" | "planned_notional" | "planned_risk"
        | "sized_budget" | "planned_average" | "risk_per_share" => blank::unjudgeable(
            "금액이 가격 단위 고정소수로 쓸 수 있는 범위를 넘음",
            "무효화 모델 계획 금액",
            "범위 밖",
        ),
        _ => missing_value(key, "무효화 모델 계획"),
    });
    let text = format!(
        "진입(무효화 모델): {} · {x_text}{}",
        ladder_words(market, &rows, st, c.entry.scale(), true),
        if st.eligible {
            String::new()
        } else {
            format!(
                " · 스타터 없이 트리거 돌파 확인으로 들어가면 지정가 {}까지 본진입 1R 전부(2·3차 없음)",
                chase.map_or("—".into(), |p| money(market, p))
            )
        }
    );
    let mut out = json!({
        "active": true,
        "version": version,
        "tranche_policy": tranche,
        "model": "X_MODEL",
        "rows": rows,
        "starter": starter,
        "refusal": null,
        "x_plan": x_plan,
        "single_entry": single_entry,
        "if_active": null,
        "share_rule": x_share_rule(geometry),
        "split_example": null,
        "text": text,
        "blank_reason": null,
    });
    blank::reason_nulls(&mut out, |key: &str| x_ladder_blank(key, geometry));
    out
}

/// Why a cell of the §4-1 ladder is blank whatever it planned: the active version plans it (no
/// "if active" column), its shares follow the tranche count (no 10-share split example), a plan
/// that stands has no refusal.
fn x_ladder_blank(key: &str, geometry: LadderGeometry) -> Value {
    match key {
        "split_example" if geometry == LadderGeometry::V2 => blank::not_applicable(
            "무효화 모델(V2) 비중은 스타터 2 : 2·3차 1 : 1(놓지 못한 다리 몫은 스타터로) — 10주 분할 예시는 스타터 사다리 판본에만",
        ),
        "if_active" => blank::not_applicable(
            "활성 판본이 무효화 모델로 계획함 — '활성 시' 열은 1트랜치 판본에만",
        ),
        "split_example" => blank::not_applicable(
            "무효화 모델 비중은 트랜치 수로 정함(3개 이하 균등·4개 3:2:2:2) — 10주 분할 예시는 스타터 사다리 판본에만",
        ),
        "refusal" => blank::not_applicable("무효화 모델 계획이 섰음 — 거부 없음"),
        _ => missing_value(key, "진입 사다리(무효화 모델)"),
    }
}

/// The §5-2 starter ladder (`SWING_STARTER_LADDER_V1`) — or, for a version
/// that plans one tranche, that tranche and the starter version's ladder in
/// the `if_active` column.
fn v1_ladder_value(
    market: MarketId,
    active: bool,
    version: &str,
    tranche: &str,
    c: &Coordinates,
    chase: Option<Price>,
    st: &StarterInputs,
) -> Value {
    // The planner refuses an entry whose stop lies more than 8 % under its
    // limit — the chase limit (`plan.rs` `size`, and the starter's main rung).
    let main_width_ok = match (chase, c.stop) {
        (Some(limit), Some(stop)) => {
            (i128::from(limit.raw()) - i128::from(stop.raw())) * BP
                <= i128::from(MAX_STOP_WIDTH_BP) * i128::from(limit.raw())
        }
        _ => true,
    };
    let main_row = |share: &str| {
        row(
            "MAIN",
            Some(c.entry),
            chase,
            share,
            Some("trigger"),
            format!(
                "트리거 {} 돌파 확인 시 지정가 {}까지{}",
                money(market, c.entry),
                chase.map_or("—".into(), |p| money(market, p)),
                if main_width_ok {
                    String::new()
                } else {
                    format!(
                        " — 지정가 상한 대비 손절 폭이 {}를 넘어 러너는 이 진입을 거부",
                        pct_abs(i64::from(MAX_STOP_WIDTH_BP))
                    )
                }
            ),
        )
    };
    // The starter-and-ladder plan on the runner's own inputs.
    let plan = match (st.limit, c.stop) {
        (Some(limit), Some(stop)) if limit.raw() < c.entry.raw() => {
            let width_ok = (i128::from(limit.raw()) - i128::from(stop.raw())) * BP
                <= i128::from(MAX_STOP_WIDTH_BP) * i128::from(limit.raw());
            if !width_ok {
                Err(("STOP_TOO_WIDE".to_string(), format!(
                    "스타터 가격 {} 기준 손절 폭이 {} 상한을 넘음 — 러너는 스타터를 거부",
                    money(market, limit), pct_abs(i64::from(MAX_STOP_WIDTH_BP))
                )))
            } else {
                plan_starter_ladder(&StarterLadderInput {
                    market,
                    starter_limit: limit,
                    stop,
                    planned_qty: 3,
                    supports_below: &st.supports,
                    atr: st.atr,
                    impulse: None,
                    // The runner's starter-ladder call site (`composition::plan`, the
                    // SWING_STARTER_LADDER_V1 tranche) plans on V1: a V2 pin is the
                    // invalidation model's ([`x_plan`]), never this policy's.
                    geometry: LadderGeometry::V1,
                })
                .map(|ladder| (limit, ladder))
                .map_err(|refusal| {
                    (refusal.code().to_string(), match refusal.code() {
                        "NO_LADDER_STRUCTURE" => "스타터 아래 지지 레벨·ATR 이 없어 2·3차 자리를 정하지 못함(ATR 만으로 자리를 만들지 않음) — 러너는 이 스타터를 받지 않음(트리거 진입만)".to_string(),
                        "LADDER_LEGS_UNPLACEABLE" => "손절 위·스타터 아래에 2·3차를 차례로 놓을 자리가 없음 — 러너는 이 스타터를 받지 않음(트리거 진입만)".to_string(),
                        "LADDER_GEOMETRY" => "스타터 가격이 손절보다 높지 않음".to_string(),
                        other => format!("사다리 커널 거부 {other}"),
                    })
                })
            }
        }
        (Some(_), Some(_)) => Err((
            "ALREADY_CROSSED_ANCHOR".to_string(),
            "가격이 이미 트리거 이상 — 스타터·사다리는 트리거 아래에서만(트리거 아래로 되돌아오면 다시 계산)".to_string(),
        )),
        (_, None) => Err(("NO_STOP".to_string(), "손절가가 없어 사다리를 놓지 않음".to_string())),
        (None, _) => Err(("TICK".to_string(), "마지막 종가를 호가 단위에 놓을 수 없음".to_string())),
    };
    let ladder_rows: Vec<Value> = {
        let mut rows = vec![starter_row(
            market,
            c,
            st,
            "1/3",
            plan.as_ref().ok().map(|(limit, _)| *limit),
        )];
        rows.push(main_row("1R 잔여"));
        if let Ok((_, ladder)) = &plan {
            for (i, leg) in ladder.legs.iter().enumerate() {
                rows.push(row(
                    if i == 0 { "LEG2" } else { "LEG3" },
                    Some(leg.price),
                    None,
                    if i == 0 { "≤ 1/3" } else { "나머지" },
                    Some(leg.source.code()),
                    format!(
                        "{} 지정가 대기(스타터 체결 뒤, {})",
                        money(market, leg.price),
                        leg_source_words(leg.source.code())
                    ),
                ));
            }
        }
        rows
    };
    let starter = starter_json(st);
    let refusal = plan
        .as_ref()
        .err()
        .map(|(code, text)| json!({"code": code, "text": text}));
    let full_text = format!(
        "{}{}",
        ladder_words(market, &ladder_rows, st, c.entry.scale(), false),
        refusal
            .as_ref()
            .and_then(|r| str_of(r, "text"))
            .map_or(String::new(), |t| format!(" (스타터·2·3차: {t})"))
    );
    let planned = blank::not_applicable("스타터 사다리 계획이 섰음 — 거부 없음");
    if active {
        let mut out = json!({
            "active": true,
            "version": version,
            "tranche_policy": tranche,
            "model": "STARTER_LADDER",
            "rows": ladder_rows,
            "starter": starter,
            "refusal": refusal,
            "if_active": null,
            "share_rule": V1_SHARE_RULE,
            "split_example": split_quantities(10),
            "text": format!("진입(스타터 사다리 판본): {full_text}"),
            "blank_reason": null,
        });
        blank::reason_nulls(&mut out, |key: &str| match key {
            "refusal" => planned.clone(),
            "if_active" => blank::not_applicable(
                "활성 판본이 스타터 사다리로 계획함 — '활성 시' 열은 1트랜치 판본에만",
            ),
            _ => missing_value(key, "진입 사다리(스타터 사다리)"),
        });
        out
    } else {
        let current = vec![main_row("1R 전부")];
        let mut if_active = json!({
            "version": null,
            // The policy by its plain name for the column's title and the sentences (G1: no raw
            // id in a sentence); its id stays in `tranche_policy`, for the glossary tooltip.
            "policy_name": STARTER_LADDER_WORDS,
            "tranche_policy": STARTER_LADDER_POLICIES[0],
            "rows": ladder_rows,
            "starter": starter,
            "refusal": refusal,
            "text": full_text,
        });
        blank::reason_nulls(&mut if_active, |key: &str| match key {
            "refusal" => planned.clone(),
            "version" => blank::not_applicable(format!(
                "{STARTER_LADDER_WORDS}을 따를 때의 계획 — 배포된 판본이 아니라 정책 이름으로 부름"
            )),
            _ => missing_value(key, "진입 사다리 '활성 시' 열"),
        });
        let mut out = json!({
            "active": false,
            "version": version,
            "tranche_policy": tranche,
            "model": "ONE_TRANCHE",
            "rows": current,
            "starter": null,
            "refusal": null,
            "if_active": if_active,
            "share_rule": V1_SHARE_RULE,
            "split_example": split_quantities(10),
            "text": format!(
                "진입: 지금 판본(1트랜치)은 트리거에서 1R 한 번 · 사다리 판본이 켜지면({STARTER_LADDER_WORDS}) {full_text}"
            ),
            "blank_reason": null,
        });
        blank::reason_nulls(&mut out, |key: &str| match key {
            "starter" | "refusal" => blank::not_applicable(format!(
                "지금 판본(1트랜치)에는 스타터·사다리가 없음 — 사다리 판본이 켜질 때의 스타터·사다리와 그 거부는 '활성 시' 열({STARTER_LADDER_WORDS})에"
            )),
            _ => missing_value(key, "진입 사다리(1트랜치)"),
        });
        out
    }
}

fn reward_value(
    input: &PlanInput<'_>,
    model: PlanModel,
    coords: Option<&Coordinates>,
    x_planned: Option<&Result<XPlan, XRefusal>>,
) -> Value {
    let market = input.market;
    let params = stock_strategy::position_policy_params(input.ir).ok();
    let Some(c) = coords else {
        return json!({"target": null, "take_profit": [], "text": null, "blank_reason": "시나리오가 없어 손익 계획 없음"});
    };
    let (rungs, trail) = match (&params, c.stop) {
        (Some(PositionPolicyParams::Swing(p)), Some(stop)) => (
            vec![
                ("TP1", p.tp1_r_ppm(), p.tp1_fraction_ppm()),
                ("TP2", p.tp2_r_ppm(), p.tp2_fraction_ppm()),
            ]
            .into_iter()
            .map(|(rung, r, fraction)| {
                let mut out = json!({
                    "rung": rung,
                    "r": f64::from(r) / 1_000_000.0,
                    "fraction": f64::from(fraction) / 1_000_000.0,
                    "price": take_profit(c.entry, stop, r).map(px),
                });
                blank::reason_nulls(&mut out, |key: &str| match key {
                    "price" => blank::unjudgeable(
                        "손절가가 트리거보다 낮지 않아 R 단위 익절가를 놓지 못함",
                        "시나리오 stop",
                        "트리거 이상",
                    ),
                    _ => missing_value(key, "부분 익절 단계"),
                });
                out
            })
            .collect::<Vec<_>>(),
            json!({"trail_r": f64::from(p.trail_r_ppm()) / 1_000_000.0,
                   "chandelier_atr": f64::from(p.chandelier_atr_ppm()) / 1_000_000.0}),
        ),
        _ => (Vec::new(), Value::Null),
    };
    let risk = c
        .stop
        .and_then(|stop| Fixed::new(c.entry.raw() - stop.raw(), c.entry.scale()).ok());
    let rr = c.target.and_then(|target| {
        let risk = i128::from(c.entry.raw()) - i128::from(c.stop?.raw());
        (risk > 0)
            .then(|| (i128::from(target.raw()) - i128::from(c.entry.raw())) as f64 / risk as f64)
    });
    let rung_words: Vec<String> = rungs
        .iter()
        .filter_map(|r| {
            let price = str_of(r, "price").and_then(|t| parse_price(t, c.entry.scale()))?;
            Some(format!(
                "{} {}(+{:.1}R·{})",
                if r["rung"] == "TP1" { "1차" } else { "2차" },
                money(market, price),
                r["r"].as_f64().unwrap_or(0.0),
                share(r["fraction"].as_f64().unwrap_or(0.0))
            ))
        })
        .collect();
    // §4-1 "손익비는 진입 거절 사유가 아니다": the X model's reward/risk is on
    // the planned average and only scales the budget.
    let x_rr = match (model, x_planned) {
        (PlanModel::XModel(_), Some(Ok(plan))) => Some((plan.rr, plan.rr_mult_ppm)),
        _ => None,
    };
    let target_text = match (c.target, rr, x_rr) {
        (Some(t), _, Some((Some(rr), mult))) => format!(
            "목표 {}(계획 평단 기준 손익비 {rr:.1} — 곱수 ×{}, 진입 거절 사유 아님)",
            money(market, t),
            ppm_ratio(u32::try_from(mult).unwrap_or(0))
        ),
        (Some(t), Some(rr), _) => format!("목표 {}(손익비 {rr:.1})", money(market, t)),
        (Some(t), None, _) => format!("목표 {}", money(market, t)),
        (None, _, Some(_)) => "목표가 없음(추적 청산, 손익비 곱수 ×1)".to_string(),
        (None, _, None) => "목표가 없음(추적 청산)".to_string(),
    };
    let text = format!(
        "{target_text}{}",
        if rung_words.is_empty() {
            String::new()
        } else {
            format!(" — 부분 익절 {}", rung_words.join(", "))
        }
    );
    let mut out = json!({
        "target": c.target.map(px),
        "target_rule": if c.target.is_none() { json!("TRAIL") } else { json!("PRICE") },
        "rr": rr,
        "rr_basis": if x_rr.is_some() { "PLANNED_AVERAGE" } else { "TRIGGER" },
        "rr_planned_average": x_rr.and_then(|(rr, _)| rr),
        "rr_mult": x_rr.map(|(_, mult)| mult as f64 / PPM as f64),
        "rr_floor": if matches!(model, PlanModel::XModel(_)) { Value::Null } else { json!(1.5) },
        "risk_per_share": risk.map(px),
        "take_profit": rungs,
        "take_profit_basis": "TRIGGER_PLUS_R",
        "trail": trail,
        "text": text,
        "blank_reason": null,
    });
    // The planned-average reward/risk and its multiplier: the X model's plan only — not this
    // model, not computed (a setup package's ladder is the runner's), or refused.
    let x_blank = match (model, x_planned) {
        (PlanModel::XModel(_), Some(Ok(_))) => None,
        (PlanModel::XModel(_), Some(Err(refusal))) => Some(blank::not_applicable(format!(
            "무효화 모델 계획을 세우지 않음({}) — {} — 계획 평단 없음",
            refusal.code, refusal.text
        ))),
        (PlanModel::XModel(_), None) => Some(blank::not_applicable(
            "셋업 패키지 — 계획 평단은 러너 셋업 사다리가 정함(이 화면은 그 계산을 싣지 않음)",
        )),
        _ => Some(blank::not_applicable(
            "계획 평단 기준 손익비·곱수는 무효화 모델(X_MODEL) 판본에만 — 이 판본은 트리거 기준 손익비와 그 하한(rr_floor)으로 읽음",
        )),
    };
    blank::reason_nulls(&mut out, |key: &str| match (key, &x_blank) {
        ("rr_planned_average" | "rr_mult", Some(why)) => why.clone(),
        ("rr_planned_average", None) if c.target.is_none() => blank::not_applicable(
            "고정 목표가가 없어(추적 청산) 계획 평단 기준 손익비 없음 — 곱수 ×1",
        ),
        ("rr_planned_average", None) => blank::unjudgeable(
            "계획 평단이 하드 손절 H 보다 높지 않아 손익비를 잴 수 없음",
            "계획 평단·하드 손절 H",
            "평단 ≤ H",
        ),
        ("target", _) => blank::not_applicable("고정 목표가 없음 — 추적 청산(TRAIL)"),
        ("rr", _) if c.target.is_none() => {
            blank::not_applicable("고정 목표가가 없어(추적 청산) 트리거 기준 손익비 없음")
        }
        ("rr", _) => blank::unjudgeable(
            "손절가가 없거나 트리거보다 낮지 않아 트리거 기준 손익비를 잴 수 없음",
            "시나리오 stop",
            "값 없음",
        ),
        ("rr_floor", _) => blank::not_applicable(
            "무효화 모델 판본은 손익비를 진입 거절 사유로 쓰지 않음 — 하한 없음(계획 평단 기준 곱수만)",
        ),
        ("risk_per_share", _) => blank::not_applicable("손절가가 없어 1주 위험 없음"),
        // Only the swing grammar's R-multiple trail is stated here (`position_policy_params`).
        ("trail", _) => match &params {
            Some(PositionPolicyParams::Swing(_)) => {
                blank::not_applicable("손절가가 없어 R 단위 추적 청산 규칙 없음")
            }
            Some(PositionPolicyParams::Ladder(_)) => blank::not_applicable(
                "포지션 정책이 스윙 사다리 문법 — 부분 익절·추적 청산은 그 관리 규칙이 정하고 이 화면은 R 단위로 싣지 않음",
            ),
            Some(PositionPolicyParams::Accumulate(_)) => blank::not_applicable(
                "포지션 정책이 적립(ACC_PM) 문법 — R 단위 추적 청산 규칙 없음",
            ),
            None => blank::unjudgeable(
                "패키지 포지션 정책 파라미터를 읽지 못함",
                "패키지 IR position policy",
                "읽지 못함",
            ),
        },
        _ => missing_value(key, "계획 reward"),
    });
    out
}

/// The sentence of a plan whose package does not judge the X close break in its market for its
/// setup (OVERHAUL-1103 O-27) — the holding axis's (`portfolio.rs` `x_close_break_note`).
pub const NO_CLOSE_BREAK: &str = "무효선 없음 — 손절선만(미장)";

/// Whether the plan's package judges the close-confirmed break of `X` in its market for the
/// runner candidate's setup (OVERHAUL-1103 O-27, `NormalizedStrategyIr::judges_close_break_for`;
/// no candidate = the setup is not known — judged unless the scope binds every setup).
fn close_break_judged(input: &PlanInput<'_>) -> bool {
    // The row's own scope (`runtime::candidate_row` `structural_scope`), else its candidate id's.
    let scope = input.runner.candidate.as_ref().and_then(|row| {
        row["structural_scope"]
            .as_str()
            .map(str::to_owned)
            .or_else(|| {
                row["candidate_id"]
                    .as_str()
                    .and_then(|id| stock_domain::candidate::CandidateId::parse(id).ok())
                    .map(|id| id.structural_scope().to_owned())
            })
    });
    match scope {
        Some(scope) => input.ir.judges_close_break_for(input.market.code(), &scope),
        None => input
            .ir
            .scenario
            .judges_close_break(input.market.code(), None),
    }
}

/// The §4-1 block (`invalidation_model`): `X`, `H`, the cushion, the close
/// confirmation and its exits, the width rule (module doc: no weakening cell).
fn invalidation_model_value(
    input: &PlanInput<'_>,
    rules: XRules,
    coords: Option<&Coordinates>,
    floor_source: Option<&str>,
) -> Value {
    let market = input.market;
    let Some(c) = coords else {
        return json!({"x": null, "hard_stop": null, "text": null, "blank_reason": "시나리오가 없어 무효화선도 없음"});
    };
    let judged = close_break_judged(input);
    let x = c.floor;
    let h = c.stop;
    let cushion = match (x, h) {
        (Some(x), Some(h)) => Fixed::new(x.raw() - h.raw(), x.scale())
            .ok()
            .filter(|d| d.raw() > 0),
        _ => None,
    };
    // `manage.rs` `x_broken`: a close under `X × (1 − buffer)` — shown as the
    // first price on the grid that is not under it.
    let confirm_below =
        x.and_then(|x| scaled(x, -i64::from(rules.confirm_buffer_bps), RoundMode::Up));
    // `manage.rs` `close_confirm_window`: KR the closing call auction (its VI
    // extension included), US one fixed instant `US_CLOSE_JUDGEMENT_LEAD_MINUTES`
    // before the regular session's completion — both judged (§4-1 판정 시점
    // 근사).
    let (confirm_status, confirm_reason) = ("READY", Value::Null);
    let width_bp = h.and_then(|h| bp(c.entry, h, c.entry));
    let too_wide = h.is_some_and(|h| x_too_wide(c.entry, h, rules.width_cap_ppm));
    let confirm_text = match market {
        // O-27: no close break for this market and setup — the hard stop alone.
        _ if !judged => NO_CLOSE_BREAK.to_owned(),
        MarketId::Kr => format!(
            "보유 중 종가 단일가 직전 마지막 체결가(일봉 종가 근사 — VI 로 단일가가 연장되면 연장 종료까지)가 {}(무효화선 X -{}) 미만으로 {}번 마감하면 무효 확정 → 평단 아래면 손절 청산, 평단 이상이면 익절·본절 청산(전량)",
            confirm_below.map_or("—".into(), |p| money(market, p)),
            pct_abs(i64::from(rules.confirm_buffer_bps)),
            rules.confirm_bars
        ),
        MarketId::Us => {
            let lead = US_CLOSE_JUDGEMENT_LEAD_MINUTES;
            let instant = stock_data::calendar::session_complete_minute(MarketId::Us, false)
                .minutes_since_midnight()
                .saturating_sub(lead);
            format!(
                "보유 중 정규장 종료 {lead}분 전({:02}:{:02} ET, 조기폐장일은 그날 종료 {lead}분 전) 고정 시점 1회의 최신 체결가(일봉 종가 근사)가 {}(무효화선 X -{}) 미만으로 {}번 마감하면 무효 확정 → 남은 {lead}분 안에 청산 — 평단 아래면 손절 청산, 평단 이상이면 익절·본절 청산(전량)",
                instant / 60,
                instant % 60,
                confirm_below.map_or("—".into(), |p| money(market, p)),
                pct_abs(i64::from(rules.confirm_buffer_bps)),
                rules.confirm_bars
            )
        }
    };
    let text = if !judged {
        format!(
            "{NO_CLOSE_BREAK} · 하드 손절 H {}(X′ − {} ATR) · 장중 체결가가 H 이하면 확인 없이 보호 청산 · X′ {} 는 종가로 판정하지 않고 다리 바닥으로만 씀",
            h.map_or("—".into(), |p| money(market, p)),
            ppm_ratio(rules.cushion_atr_ppm),
            x.map_or("—".into(), |p| money(market, p)),
        )
    } else {
        format!(
            "무효화선 X {}{} · 하드 손절 H {}(X − {} ATR) · {confirm_text} · 장중 체결가가 H 이하면 확인 없이 보호 청산 · X 위의 하락은 정상 눌림(2·3차 자리) — 지표 악화만으로는 무효화하지 않음",
            x.map_or("—".into(), |p| money(market, p)),
            match (c.source, floor_source) {
                ("REQUEST_EVALUATION", Some("base_low")) => "(돌파한 베이스 존 하단)".to_string(),
                ("RUNNER_CANDIDATE", _) => "(러너 시나리오가 고정한 구조 레벨)".to_string(),
                _ => String::new(),
            },
            h.map_or("—".into(), |p| money(market, p)),
            ppm_ratio(rules.cushion_atr_ppm),
        )
    };
    let mut out = json!({
        "close_break": judged,
        "x": x.map(px),
        "x_source": if c.source == "RUNNER_CANDIDATE" { json!("RUNNER_STRUCTURE_FLOOR") } else { json!(floor_source) },
        "hard_stop": h.map(px),
        "cushion": cushion.map(px),
        "cushion_atr": f64::from(rules.cushion_atr_ppm) / 1_000_000.0,
        "rule_spec": "invalidation_line_close_break",
        "hard_stop_spec": "hard_stop_intraday_touch",
        "confirm": {
            "tf": rules.confirm_tf,
            "bars": rules.confirm_bars,
            "buffer_bps": rules.confirm_buffer_bps,
            "below": confirm_below.map(px),
            "status": confirm_status,
            "blank_reason": confirm_reason,
            "text": confirm_text,
        },
        "exits": if judged { json!([
            {"code": "EXIT_BY_AVG_STOP_LOSS", "when": "무효 확정 때 가격 < 평단 — 손절 청산(전량, 시장가)"},
            {"code": "EXIT_BY_AVG_TAKE_PROFIT", "when": "무효 확정 때 가격 ≥ 평단 — 익절·본절 청산(전량, 시장가)"},
        ]) } else { json!([]) },
        "width": {
            "basis": "ANCHOR_MINUS_H",
            "bp": width_bp,
            "cap_bp": rules.width_cap_ppm / 100,
            "too_wide": too_wide,
        },
        "text": text,
        "blank_reason": if x.is_none() { json!("시나리오에 무효화선 X 가 없음 — 러너는 X 없는 계획을 세우지 않음") } else { Value::Null },
    });
    // With X (without it the block's own `blank_reason` says why): what H and the grid leave out.
    if x.is_some() {
        let no_stop = || {
            blank::unjudgeable(
                "시나리오에 하드 손절 H(stop)가 없음",
                "시나리오 stop",
                "값 없음",
            )
        };
        blank::reason_nulls(&mut out, |key: &str| match key {
            "x_source" => blank::unjudgeable(
                "요청 평가 시나리오에 X 의 기준(floor_source)이 없음",
                "S04 요청 평가 scenario floor_source",
                "값 없음",
            ),
            "hard_stop" => no_stop(),
            "cushion" if h.is_none() => no_stop(),
            "cushion" => blank::unjudgeable(
                "무효화선 X 가 하드 손절 H 보다 높지 않음 — 쿠션 없음",
                "시나리오 structure_floor·stop",
                "X ≤ H",
            ),
            _ => missing_value(key, "무효화 모델"),
        });
        if let Some(confirm) = out.get_mut("confirm") {
            blank::reason_nulls(confirm, |key: &str| match key {
                "below" => blank::unjudgeable(
                    "무효화선 X 아래 확인 가격을 가격 눈금에 놓지 못함",
                    "시나리오 structure_floor",
                    "눈금 밖",
                ),
                _ => missing_value(key, "무효화선 종가 확인"),
            });
        }
        if let Some(width) = out.get_mut("width") {
            blank::reason_nulls(width, |key: &str| match key {
                "bp" if h.is_none() => no_stop(),
                _ => missing_value(key, "손절 폭"),
            });
        }
    }
    out
}

fn invalidation_value(
    input: &PlanInput<'_>,
    model: PlanModel,
    coords: Option<&Coordinates>,
    invalid_price: Option<Price>,
    floor: Option<Price>,
    floor_source: Option<&str>,
    x_model: &Value,
) -> Value {
    let market = input.market;
    let Some(c) = coords else {
        return json!([]);
    };
    if let PlanModel::XModel(_) = model {
        // §4-1: no pre-entry guard; the three are judged on a held lot.
        let confirm_ready = x_model["confirm"]["status"] == "READY";
        let close_break = close_break_judged(input);
        let out: Vec<Value> = c
            .invalidation
            .iter()
            .map(|(kind, spec)| {
                let (price, evaluated, text) = match spec.as_str() {
                    // O-27: not judged in this market for this setup — the hard stop alone.
                    "invalidation_line_close_break" if !close_break => {
                        (Value::Null, false, NO_CLOSE_BREAK.to_string())
                    }
                    "invalidation_line_close_break" => (
                        x_model["confirm"]["below"].clone(),
                        confirm_ready,
                        str_of(&x_model["confirm"], "text")
                            .unwrap_or("무효화선 X 종가 이탈")
                            .to_string(),
                    ),
                    "hard_stop_intraday_touch" => (
                        c.stop.map_or(Value::Null, |p| json!(px(p))),
                        true,
                        format!(
                            "장중 체결가가 하드 손절 H {} 이하면 확인 없이 보호 청산",
                            c.stop.map_or("—".into(), |p| money(market, p))
                        ),
                    ),
                    "adverse_disclosure_block" => (
                        Value::Null,
                        true,
                        "차단 대상 악재 공시가 나오면 즉시 보호 청산".to_string(),
                    ),
                    other => (
                        Value::Null,
                        false,
                        format!("{other}(문장 틀 없음 — 원 코드)"),
                    ),
                };
                let mut row = json!({
                    "kind": kind,
                    "spec": spec,
                    "price": price,
                    "evaluated_by_runner": evaluated,
                    "stage": "HOLDING",
                    "text": text,
                });
                blank::reason_nulls(&mut row, |key: &str| match (key, spec.as_str()) {
                    ("price", "invalidation_line_close_break") if !close_break => {
                        blank::not_applicable(NO_CLOSE_BREAK)
                    }
                    ("price", "invalidation_line_close_break") => blank::unjudgeable(
                        "무효화선 X 가 없거나 그 아래 확인 가격을 가격 눈금에 놓지 못함",
                        "시나리오 structure_floor",
                        "값 없음",
                    ),
                    ("price", "hard_stop_intraday_touch") => blank::unjudgeable(
                        "시나리오에 하드 손절 H(stop)가 없음",
                        "시나리오 stop",
                        "값 없음",
                    ),
                    ("price", _) => invalidation_without_price(spec),
                    _ => missing_value(key, "무효화 조건"),
                });
                row
            })
            .collect();
        return Value::Array(out);
    }
    let guard = match &input.ir.entry.invalidate {
        stock_strategy::ir::InvalidationGuard::Expression(expression) => Some(expression.as_str()),
        stock_strategy::ir::InvalidationGuard::Absent => None,
    };
    let mut out: Vec<Value> = Vec::new();
    for (kind, spec) in &c.invalidation {
        let evaluated = guard == Some(spec.as_str());
        let (price, text) = match spec.as_str() {
            "trigger_level_break_intraday" => (
                invalid_price,
                format!(
                    "트리거에 한 번 닿은 뒤 15분봉 종가가 {}(트리거 -{}) 미만이면 무효",
                    invalid_price.map_or("—".into(), |p| money(market, p)),
                    pct_abs(TRIGGER_BREAK_BUFFER_BP)
                ),
            ),
            "structure_break_intraday" => {
                let floor = floor.filter(|_| c.source == "REQUEST_EVALUATION");
                (
                    floor,
                    match (floor, floor_source) {
                        (Some(f), Some("base_low")) => {
                            format!("베이스 저점(지지 겹침 구간 하단) {} 상실", money(market, f))
                        }
                        (Some(f), _) => format!("구조 기준선(돌파선) {} 상실", money(market, f)),
                        (None, _) => "베이스 저점 상실".to_string(),
                    },
                )
            }
            "rvol_collapse" => (None, "돌파 거래량 소멸".to_string()),
            other => (None, other.to_string()),
        };
        let mut row = json!({
            "kind": kind,
            "spec": spec,
            "price": price.map(px),
            "evaluated_by_runner": evaluated,
            "stage": if evaluated { "PRE_ENTRY" } else { "DECLARED" },
            "text": if evaluated { text } else { format!("{text}(시나리오 선언 — 러너가 진입 전에 판정하는 무효화는 트리거 재이탈 하나)") },
        });
        blank::reason_nulls(&mut row, |key: &str| match (key, spec.as_str()) {
            ("price", "trigger_level_break_intraday") => blank::unjudgeable(
                format!(
                    "트리거 -{} 가격을 가격 눈금에 놓지 못함",
                    pct_abs(TRIGGER_BREAK_BUFFER_BP)
                ),
                "트리거 가격",
                "눈금 밖",
            ),
            ("price", "structure_break_intraday") if c.source == "RUNNER_CANDIDATE" => {
                blank::not_applicable(
                    "러너 후보 시나리오는 구조 기준선을 기록하지 않음 — 요청 평가의 기준선은 섞지 않음",
                )
            }
            ("price", "structure_break_intraday") => blank::unjudgeable(
                "요청 평가 시나리오에 구조 기준선(floor)이 없음",
                "S04 요청 평가 scenario floor",
                "값 없음",
            ),
            ("price", _) => invalidation_without_price(spec),
            _ => missing_value(key, "무효화 조건"),
        });
        out.push(row);
    }
    Value::Array(out)
}

/// Why a scenario invalidation has no price: the condition is not a price level (the volume
/// collapse, the adverse disclosure block) or has no sentence template here.
fn invalidation_without_price(spec: &str) -> Value {
    match spec {
        "rvol_collapse" => blank::not_applicable("돌파 거래량 소멸 — 가격 조건이 아님"),
        "adverse_disclosure_block" => {
            blank::not_applicable("차단 대상 악재 공시 — 가격 조건이 아님")
        }
        other => blank::not_applicable(format!(
            "무효화 코드 {other} — 이 화면의 문장 틀 밖이라 가격 조건으로 읽지 않음"
        )),
    }
}

fn expiry_value(market: MarketId, coords: Option<&Coordinates>, s04: &Value) -> Value {
    let Some(c) = coords else {
        return json!({"at": null, "expired": null, "text": null, "blank_reason": "시나리오가 없어 만료도 없음"});
    };
    let local = c
        .expiry_at
        .as_str()
        .and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok())
        .map(|t| {
            t.with_timezone(&market_tz(market))
                .format("%m-%d %H:%M")
                .to_string()
        });
    let mut out = json!({
        "at": c.expiry_at.clone(),
        "local": local,
        "basis": s04.get("scenario").and_then(|s| s.get("expiry_basis")).cloned().unwrap_or(json!("DETECTION_SESSION_END_PLUS_5_TRADING_DAYS")),
        "expired": c.expired,
        "text": format!(
            "만료 {}(검출 뒤 5거래일) — 그때까지 진입 신호가 없으면 후보 종료, 새 검출이면 새 시나리오",
            local.as_deref().unwrap_or("—")
        ),
        "blank_reason": null,
    });
    blank::reason_nulls(&mut out, |key: &str| match key {
        "at" | "local" if c.expiry_at.is_null() => blank::unjudgeable(
            "시나리오에 만료 시각(expiry_at)이 없음",
            "시나리오 expiry_at",
            "값 없음",
        ),
        "local" => blank::unjudgeable(
            "만료 시각(expiry_at)을 RFC 3339 로 읽지 못함",
            "시나리오 expiry_at",
            "형식 오류",
        ),
        _ => missing_value(key, "계획 expiry"),
    });
    out
}

/// The codes of the plan's `observations` — what the desk reads off its own
/// zones, edge statistics and structure and the bars' freshness: none is a judgement the runner makes, so none sits
/// among `against` (the desk-vs-runner audit, 2026-10-04 §A: only the
/// runner's own refusals are evidence against).
pub const OBSERVATION_CODES: [&str; 9] = [
    "BARS_STALE",
    "EDGE_NO_ESTIMATE",
    "EDGE_LOW_SAMPLE",
    "EDGE_CI_LOW",
    "TRIGGER_ZONE_REJECTS",
    "RESISTANCE_IN_CHASE",
    "RESISTANCE_BEFORE_TP1",
    "STRUCTURE_BEAR",
    STOP_OVER_CAP,
];

/// An X-model plan whose hard stop lies further under the trigger than the package's cap: the
/// runner's record (`plan.rs` `x_width_over`, 정민님 2026-11-03) — no refusal, so an observation.
pub const STOP_OVER_CAP: &str = "STOP_OVER_CAP";

/// `(against, observations)`: every reading of the plan by the fixed rules in
/// [`rules_value`], the runner's own refusals apart from the desk's
/// observations ([`OBSERVATION_CODES`]).
#[allow(clippy::too_many_arguments)]
fn against_value(
    input: &PlanInput<'_>,
    model: PlanModel,
    coords: Option<&Coordinates>,
    chase: Option<Price>,
    zone_set: Option<&ZoneSet>,
    grade: Option<&Value>,
    family: Option<&(Family, String)>,
    eligible: &[&str],
    items: &[Value],
    last_break: Option<&Value>,
    reward: &Value,
    fresh: Option<bool>,
) -> (Value, Value) {
    let market = input.market;
    let mut against: Vec<Value> = Vec::new();
    let mut observations: Vec<Value> = Vec::new();
    let mut push = |code: &str, text: String| {
        let row = json!({"code": code, "text": text});
        if OBSERVATION_CODES.contains(&code) {
            observations.push(row);
        } else {
            against.push(row);
        }
    };
    if input.runner.tracked == Some(false) {
        push(
            "NOT_TRACKED",
            "러너 유니버스 밖 종목 — 러너는 이 계획대로 매매하지 않음(같은 규칙의 분석용 계산)"
                .into(),
        );
    }
    if let Some(active) = input.active_version
        && active != input.ir.identity.version
    {
        push(
            "PIN_NOT_ACTIVE",
            // G1: the versions are `package.pinned_version` / `package.active_version`.
            "러너 후보는 지금 활성 판본이 아닌 판본에 고정 — 러너는 이 후보로 진입하지 않음(이 계획은 그 고정 판본의 규칙, 두 판본은 package 칸)"
                .to_string(),
        );
    }
    if fresh == Some(false) {
        push(
            "BARS_STALE",
            "마지막 완료 일봉이 직전 거래일보다 오래됨 — 좌표가 하루 이상 늦을 수 있음".into(),
        );
    }
    // The card's admission (`card_admitted`, FIX-1025 C2): the runner's own refusal of every
    // entry kind.
    match card_admitted(grade, grades_entries(input.ir)) {
        Ok(()) => {}
        Err("DESK_GRADE_NOT_ADMITTED") => push(
            "DESK_GRADE_NOT_ADMITTED",
            format!(
                "카드 등급이 러너 진입 등급({}) 밖이라 진입을 받지 않음",
                grade
                    .and_then(|g| str_of(g, "admitted_grades"))
                    .unwrap_or("A·B")
            ),
        ),
        Err(_) => push(
            "GRADE_UNKNOWN",
            "카드 등급 없음 — 점수표로 등급을 매기는 셋업 패키지는 최근 세션 카드의 등급(A·B)으로만 진입을 받음".into(),
        ),
    }
    if let Some((f, code)) = family
        && !eligible.contains(&f.code())
    {
        push(
            "FAMILY_NOT_ELIGIBLE",
            format!("60분봉 가격 행동 유형 {code} — 이 패키지는 돌파 지속에서만 진입"),
        );
    }
    for item in items {
        let id = str_of(item, "id").unwrap_or("");
        let label = str_of(item, "label").unwrap_or("");
        let own = &item["self"];
        match str_of(own, "status") {
            Some("NO_ESTIMATE") => push(
                "EDGE_NO_ESTIMATE",
                format!("{label} — 이 종목 유효 표본 10 미만(비율 없음)"),
            ),
            Some("LOW_SAMPLE") => push(
                "EDGE_LOW_SAMPLE",
                format!("{label} — 이 종목 유효 표본 30 미만"),
            ),
            _ => {}
        }
        let side = str_of(item, "side");
        if let Some(lo) = own["ci_lo"].as_f64() {
            if side == Some("BULL") && lo < CI_HALF {
                push(
                    "EDGE_CI_LOW",
                    format!("{label} — 95% 구간 하단 {}로 절반 미만", share(lo)),
                );
            }
            if id == "trigger_zone" && side == Some("BEAR") && lo >= CI_HALF {
                push(
                    "TRIGGER_ZONE_REJECTS",
                    format!("{label} — 95% 구간 하단 {}로 절반 이상 되밀림", share(lo)),
                );
            }
        }
    }
    if let (Some(c), Some(set)) = (coords, zone_set) {
        let tp1 = reward["take_profit"]
            .as_array()
            .and_then(|r| r.first())
            .and_then(|r| str_of(r, "price"))
            .and_then(|t| parse_price(t, c.entry.scale()));
        for z in set.resistances() {
            if z.lo.raw() <= c.entry.raw() {
                continue;
            }
            let words = format!("{}~{}", money(market, z.lo), money(market, z.hi));
            if chase.is_some_and(|limit| z.lo.raw() <= limit.raw()) {
                push(
                    "RESISTANCE_IN_CHASE",
                    format!("추격 상한 안에 저항 존 {words}"),
                );
                break;
            }
            if tp1.is_some_and(|tp| z.lo.raw() < tp.raw()) {
                push(
                    "RESISTANCE_BEFORE_TP1",
                    format!("1차 익절 전에 저항 존 {words}"),
                );
            }
            break;
        }
        if let PlanModel::XModel(rules) = model {
            if let Some(stop) = c.stop
                && x_too_wide(c.entry, stop, rules.width_cap_ppm)
            {
                push(
                    STOP_OVER_CAP,
                    format!(
                        "트리거 {} 대비 하드 손절 H 폭이 {} 를 넘음 — 러너는 거부하지 않고 이 손절로 1R 만큼만 수량을 정해 진입하며 넓은 손절로 기록",
                        money(market, c.entry),
                        ppm_pct(rules.width_cap_ppm)
                    ),
                );
            }
        } else if let (Some(stop), Some(limit)) = (c.stop, chase)
            && (i128::from(limit.raw()) - i128::from(stop.raw())) * BP
                > i128::from(MAX_STOP_WIDTH_BP) * i128::from(limit.raw())
        {
            push(
                "STOP_TOO_WIDE",
                format!(
                    "지정가 상한 {} 대비 손절 폭이 {} 를 넘음 — 러너는 이 진입을 거부",
                    money(market, limit),
                    pct_abs(i64::from(MAX_STOP_WIDTH_BP))
                ),
            );
        }
    }
    if let Some(b) = last_break
        && str_of(b, "direction") == Some("BEAR")
    {
        push(
            "STRUCTURE_BEAR",
            format!(
                "마지막 스윙 구조가 하락 돌파({} {})",
                str_of(b, "at").unwrap_or("—"),
                str_of(b, "level").map_or("—".to_string(), px_text)
            ),
        );
    }
    (Value::Array(against), Value::Array(observations))
}

/// A starter decision's reason in words (the card's admission, [`card_admitted`], or
/// `decide_starter_band`).
fn starter_reason_word(code: &str) -> &str {
    match code {
        "STARTER_IMMEDIATE" => "조건 충족",
        "GRADE_UNKNOWN" => "카드 등급 없음",
        "DESK_GRADE_NOT_ADMITTED" => "카드 등급이 러너 진입 등급 밖",
        "NON_POSITIVE_LEVELS" => "가격 값 이상",
        "ALREADY_CROSSED_ANCHOR" => "가격이 이미 트리거 이상",
        "THESIS_INVALIDATED_BELOW_ANCHOR" => "가격이 기준선 아래",
        "OUTSIDE_PROXIMITY_BAND" => "가격이 밴드 밖",
        other => other,
    }
}

#[allow(clippy::too_many_arguments)]
fn chart_value(
    market: MarketId,
    coords: Option<&Coordinates>,
    chase: Option<Price>,
    ladder: &Value,
    reward: &Value,
    x_model: &Value,
    trigger_zone: Option<Value>,
    stop_zone: Option<Value>,
    detected: Value,
) -> Value {
    let mut lines = Vec::new();
    let mut line = |key: &str, role: &str, price: Option<String>, label: String| {
        if let Some(price) = price {
            lines.push(json!({"key": key, "role": role, "price": price, "label": label}));
        }
    };
    let x_line = str_of(x_model, "x").map(str::to_string);
    if let Some(c) = coords {
        line(
            "plan:trigger",
            "TRIGGER",
            Some(px(c.entry)),
            format!("트리거 {}", money(market, c.entry)),
        );
        line(
            "plan:chase",
            "CHASE",
            chase.map(px),
            format!(
                "추격 상한 {}",
                chase.map_or("—".into(), |p| money(market, p))
            ),
        );
        line(
            "plan:stop",
            "STOP",
            c.stop.map(px),
            format!(
                "{} {}",
                if x_model.is_null() {
                    "손절"
                } else {
                    "하드 손절 H"
                },
                c.stop.map_or("—".into(), |p| money(market, p))
            ),
        );
        line(
            "plan:x",
            "X_LINE",
            x_line.clone(),
            format!(
                "무효화선 X {}",
                x_line
                    .as_deref()
                    .map_or("—".into(), |t| zone_money(market, t))
            ),
        );
    }
    let rows = if ladder["active"] == Value::Bool(true) {
        ladder["rows"].clone()
    } else {
        ladder["if_active"]["rows"].clone()
    };
    for r in rows.as_array().into_iter().flatten() {
        let leg = str_of(r, "leg").unwrap_or("");
        if matches!(leg, "LEG2" | "LEG3")
            && let Some(price) = str_of(r, "price")
        {
            line(
                &format!("plan:{}", leg.to_ascii_lowercase()),
                leg,
                Some(price.to_string()),
                format!(
                    "{} {}",
                    if leg == "LEG2" { "2차" } else { "3차" },
                    zone_money(market, price)
                ),
            );
        }
    }
    for r in reward["take_profit"].as_array().into_iter().flatten() {
        let rung = str_of(r, "rung").unwrap_or("");
        if let Some(price) = str_of(r, "price") {
            line(
                &format!("plan:{}", rung.to_ascii_lowercase()),
                rung,
                Some(price.to_string()),
                format!(
                    "{} {}",
                    if rung == "TP1" {
                        "1차 익절"
                    } else {
                        "2차 익절"
                    },
                    zone_money(market, price)
                ),
            );
        }
    }
    let mut zones = Vec::new();
    for (key, role, label, zone) in [
        (
            "plan:trigger_zone",
            "TRIGGER_ZONE",
            "기다리는 자리",
            trigger_zone,
        ),
        (
            "plan:stop_zone",
            "STOP_ZONE",
            if x_model.is_null() {
                "손절 근거"
            } else {
                "무효화 근거 존"
            },
            stop_zone,
        ),
    ] {
        if let Some(z) = zone {
            zones.push(json!({
                "key": key, "role": role, "label": label,
                "zone_id": z["id"].clone(), "lo": z["lo"].clone(), "hi": z["hi"].clone(),
                "from": z["created_at"].clone(),
            }));
        }
    }
    // §4-1 bands: the normal pullback band (X to the trigger — where the
    // legs wait) and the cushion (H to X — under the line, not yet the stop).
    if let (Some(c), Some(x)) = (coords, x_line.as_deref()) {
        zones.push(plan_band(json!({
            "key": "plan:ladder_band", "role": "LADDER_BAND",
            "label": "정상 눌림 대역(X~트리거, 2·3차 자리)",
            "zone_id": null, "lo": x, "hi": px(c.entry), "from": detected,
        })));
        if let Some(h) = c.stop {
            zones.push(plan_band(json!({
                "key": "plan:cushion", "role": "HARD_STOP_CUSHION",
                "label": "쿠션(H~X, 확인 대기 구간)",
                "zone_id": null, "lo": px(h), "hi": x, "from": detected,
            })));
        }
    }
    json!({"lines": lines, "zones": zones})
}

/// A §4-1 band of the chart (the pullback band, the cushion): drawn from the plan's X, H and
/// trigger, not a detected zone (no zone id), from the request evaluation's detection day.
fn plan_band(mut band: Value) -> Value {
    blank::reason_nulls(&mut band, |key: &str| match key {
        "zone_id" => blank::not_applicable(
            "계획 대역(X·H·트리거로 그림) — 검출된 지지·저항 존이 아니라 존 id 없음",
        ),
        "from" => blank::not_applicable("요청 평가에 돌파 검출이 없어 대역 시작일(검출일) 없음"),
        _ => missing_value(key, "차트 계획 대역"),
    });
    band
}

/// The reading rules the `against` and `observations` lists and the edge
/// items follow.
pub fn rules_value() -> Value {
    json!({
        "id": PLAN_RULE,
        "against": [
            {"code": "NOT_TRACKED", "when": "러너 배포 설정에 이 종목이 없음"},
            {"code": "GRADE_UNKNOWN", "when": "등급을 매기는 셋업 패키지인데 러너 일일 후보 기록의 최근 세션에 이 후보의 카드가 없음"},
            {"code": "DESK_GRADE_NOT_ADMITTED", "when": "카드 등급이 러너 진입 등급(배포 설정, 기본 A·B) 밖"},
            {"code": "FAMILY_NOT_ELIGIBLE", "when": "러너가 찍은 Family 가 패키지 허용 목록 밖"},
            {"code": "STOP_TOO_WIDE", "when": "(추격 상한 − 손절) / 추격 상한 > 8% — 무효화 모델이 없는 판본만, 러너 거부 규칙과 같음"},
            {"code": "PIN_NOT_ACTIVE", "when": "러너 후보가 고정된 판본이 지금 활성 판본이 아님"},
        ],
        "against_note": "러너 자신의 거부 규칙·사실만 — 러너가 이 이유로 진입하지 않는다",
        "observations": [
            {"code": "BARS_STALE", "when": "마지막 완료 일봉 < 직전 거래일"},
            {"code": "EDGE_NO_ESTIMATE", "when": "이 종목 유효 표본 < 10"},
            {"code": "EDGE_LOW_SAMPLE", "when": "이 종목 유효 표본 10~30"},
            {"code": "EDGE_CI_LOW", "when": format!("반등 쪽(BULL) 항목의 95% 구간 하단 < {}", share(CI_HALF))},
            {"code": "TRIGGER_ZONE_REJECTS", "when": format!("트리거 존이 저항(BEAR)이고 되밀림 95% 구간 하단 ≥ {}", share(CI_HALF))},
            {"code": "RESISTANCE_IN_CHASE", "when": "트리거 위 첫 저항 존 하단 ≤ 추격 상한"},
            {"code": "RESISTANCE_BEFORE_TP1", "when": "트리거 위 첫 저항 존 하단 < 1차 익절가 — 정본 §4-1 은 바로 위 저항이 있어도 진입"},
            {"code": STOP_OVER_CAP, "when": "무효화 모델 판본의 (트리거 − 하드 손절 H) / 트리거 > 패키지 상한 — 러너는 거부하지 않고 1R 로만 수량을 정하며 기록"},
            {"code": "STRUCTURE_BEAR", "when": "마지막 스윙 깊이 구조 돌파가 하락"},
        ],
        "observations_note": "판정 아님 — 데스크의 존·통계·구조 관측과 러너의 약화·넓은 손절 기록·일봉 신선도. 러너는 이 항목으로 진입·사이징·거부를 바꾸지 않는다",
        "note": "읽기 규칙일 뿐 진입·사이징·차단 입력이 아님. 통계는 관측 전용",
    })
}

/// Why there is no plan, short (the scenario's own reason stays in
/// `status_reason`).
fn no_plan_reason<'a>(status_reason: &'a Value, s04: &'a Value) -> &'a str {
    match str_of(status_reason, "code").or_else(|| str_of(&s04["verdict"], "code")) {
        Some("NO_LIVE_DETECTION") => "최근 5거래일 안 돌파 검출 없음",
        Some("STALE_BREAKOUT") => "돌파가 트리거에서 10% 넘게 진행됨",
        Some("ENTRY_UNREACHABLE") => "트리거가 도달 범위 밖",
        Some("HORIZON_EXPIRED") => "검출 뒤 5거래일 유효기간 지남",
        Some("CALENDAR_UNKNOWN") => {
            "거래일 달력이 마지막 일봉이 든 주의 날 중 개장 여부를 싣지 않은 날이 있음"
        }
        Some("NO_INVALIDATION_STRUCTURE") => "트리거 아래 무효화선으로 쓸 베이스 존 없음",
        _ => str_of(status_reason, "reason")
            .or_else(|| str_of(&s04["verdict"], "reason"))
            .unwrap_or("계획 판정과 시나리오 판정 모두 사유 문장 없음"),
    }
}

/// The summary lines (3–5), top of the block.
fn summary_lines(
    market: MarketId,
    out: &Value,
    close: Price,
    as_of: &str,
    s04: &Value,
    recompute: bool,
) -> Vec<Value> {
    let status = str_of(out, "status").unwrap_or("NOT_READY");
    let mut lines = Vec::new();
    let date = as_of.get(5..).unwrap_or(as_of);
    let runner = &out["now"]["runner"];
    let grade = &out["now"]["grade"];
    let runner_words = match (str_of(runner, "state"), runner["tracked"].as_bool()) {
        (Some(state), _) => format!(
            "러너 후보{}{}",
            match state {
                "DISCOVERED" => " 발견",
                "OBSERVING" => " 관찰",
                "SCENARIO_READY" => " 시나리오 준비",
                "CLOSED" => " 종결",
                // A state the domain's closed set does not hold — never its code on screen.
                _ => "",
            },
            match str_of(runner, "entry_state") {
                Some("WATCH") => "·진입 감시",
                Some("ARMED") => "·무장",
                Some("TRIGGERED") => "·진입 신호",
                Some("ORDER_PENDING") => "·주문 대기",
                Some("ACTIVE") => "·보유 중",
                _ => "",
            }
        ),
        (None, Some(false)) => "러너 유니버스 밖(분석용 계산)".to_string(),
        _ => "러너 후보 아님(분석용 계산)".to_string(),
    };
    let grade_words = match (str_of(grade, "grade"), grade["playbook_score"].as_f64()) {
        (Some(g), Some(score)) => format!(" · 등급 {g}(플레이북 {score:.1})"),
        (Some(g), None) => format!(" · 등급 {g}"),
        _ => String::new(),
    };
    match status {
        "PLAN" if !recompute => {
            // A setup package (module doc, "Setup packages"): the runner's
            // scenario, its entry line E — no chase band is stated. The package's
            // id and version stay in `package` (no raw id in a sentence, G1).
            let entry = str_of(&out["wait"], "trigger").and_then(|t| parse_price(t, close.scale()));
            // In words (10-27 phone check, the desk's no-symbol rule): 진입선 without its
            // chart letter E.
            let position = match entry {
                Some(e) if close.raw() < e.raw() => format!(
                    "진입선 {}보다 {} 아래",
                    money(market, e),
                    bp(e, close, e).map_or("—".into(), pct_abs)
                ),
                Some(e) => format!(
                    "진입선 {} 위 {}",
                    money(market, e),
                    bp(close, e, e).map_or("—".into(), pct_abs)
                ),
                None => "진입선 —".to_string(),
            };
            lines.push(json!({"id": "now", "text": format!(
                "지금: 러너 셋업 시나리오 대기 — 마지막 종가 {}({date}), {position} · {runner_words}{grade_words}",
                money(market, close)
            )}));
            if let Some(t) = str_of(&out["wait"], "text") {
                lines.push(json!({"id": "wait", "text": t}));
            }
            if let Some(t) = str_of(&out["stop"], "text") {
                lines.push(json!({"id": "stop_ladder", "text": t}));
            }
            let tail: Vec<&str> = [
                str_of(&out["reward"], "text"),
                str_of(&out["expiry"], "text"),
            ]
            .into_iter()
            .flatten()
            .collect();
            if !tail.is_empty() {
                lines.push(json!({"id": "reward_expiry", "text": tail.join(" · ")}));
            }
        }
        "NO_PLAN" if !recompute => {
            lines.push(json!({"id": "now", "text": format!(
                "지금: 러너 셋업 시나리오 없음 — {} · 마지막 종가 {}({date}) · {runner_words}{grade_words}",
                str_of(&out["status_reason"], "reason")
                    .unwrap_or("계획 판정에 사유 문장 없음"),
                money(market, close)
            )}));
            if let Some(t) = str_of(&out["evidence"], "headline") {
                lines.push(json!({"id": "evidence", "text": t}));
            }
        }
        "PLAN" => {
            let trigger =
                str_of(&out["wait"], "trigger").and_then(|t| parse_price(t, close.scale()));
            let chase =
                str_of(&out["wait"], "chase_limit").and_then(|t| parse_price(t, close.scale()));
            let position = match (trigger, chase) {
                (Some(t), _) if close.raw() < t.raw() => format!(
                    "트리거 {}보다 {} 아래",
                    money(market, t),
                    bp(t, close, t).map_or("—".into(), pct_abs)
                ),
                (Some(t), Some(c)) if close.raw() <= c.raw() => format!(
                    "트리거 {} 위 {}(추격 상한 {} 안)",
                    money(market, t),
                    bp(close, t, t).map_or("—".into(), pct_abs),
                    money(market, c)
                ),
                (Some(t), _) => format!(
                    "트리거 {} 위 {} — 추격 상한 밖, 따라 사지 않음",
                    money(market, t),
                    bp(close, t, t).map_or("—".into(), pct_abs)
                ),
                _ => "트리거 —".to_string(),
            };
            lines.push(json!({"id": "now", "text": format!(
                "지금: 돌파 대기 — 마지막 종가 {}({date}), {position} · {runner_words}{grade_words}",
                money(market, close)
            )}));
            if let Some(t) = str_of(&out["wait"], "text") {
                lines.push(json!({"id": "wait", "text": t}));
            }
            if let Some(t) = str_of(&out["evidence"], "headline") {
                lines.push(json!({"id": "evidence", "text": t}));
            }
            let stop = str_of(&out["stop"], "text");
            let ladder = str_of(&out["ladder"], "text");
            let joined: Vec<&str> = [stop, ladder].into_iter().flatten().collect();
            if !joined.is_empty() {
                lines.push(json!({"id": "stop_ladder", "text": joined.join(" · ")}));
            }
            let reward = str_of(&out["reward"], "text");
            let expiry = str_of(&out["expiry"], "text");
            let invalid = out["invalidation"]
                .as_array()
                .and_then(|list| {
                    list.iter()
                        .find(|i| i["evaluated_by_runner"] == Value::Bool(true))
                })
                .and_then(|i| str_of(i, "text"))
                .map(|t| format!("무효화: {t}"));
            let tail: Vec<String> = [
                reward.map(str::to_string),
                invalid,
                expiry.map(str::to_string),
            ]
            .into_iter()
            .flatten()
            .collect();
            if !tail.is_empty() {
                lines.push(json!({"id": "reward_expiry", "text": tail.join(" · ")}));
            }
        }
        "NO_PLAN" => {
            lines.push(json!({"id": "now", "text": format!(
                "지금: 스윙 돌파 시나리오 없음 — {} · 마지막 종가 {}({date}) · {runner_words}{grade_words}",
                no_plan_reason(&out["status_reason"], s04),
                money(market, close)
            )}));
            if let Some(t) = str_of(&out["wait"], "text") {
                lines.push(json!({"id": "wait", "text": t}));
            }
            if let Some(t) = str_of(&out["evidence"], "headline") {
                lines.push(json!({"id": "evidence", "text": t}));
            }
        }
        _ => {
            lines.push(json!({"id": "now", "text": format!(
                "지금: 계획을 세울 수 없음 — {}",
                str_of(&out["status_reason"], "reason")
                    .unwrap_or("계획 판정에 사유 문장 없음")
            )}));
        }
    }
    lines
}

// ── the request ─────────────────────────────────────────────────────────────

/// Packages of pinned versions read back, by `(state dir, package id)`: a
/// package row never changes once registered, so its verification need not
/// be repeated.
static PINNED: Mutex<BTreeMap<String, Arc<VerifiedPackage>>> = Mutex::new(BTreeMap::new());

/// The registered package of `strategy_id@version` (module doc, "Plan
/// models"), read through a read-only connection and verified as the active
/// set's members are: its stored bytes through `load_spkg` under this
/// build's registries, and the proof compared back against the row's
/// identity. `Err` = why there is none to plan with.
fn pinned_package(
    config: &RuntimeConfig,
    strategy_id: &str,
    version: &str,
    now_ns: i64,
) -> Result<Arc<VerifiedPackage>, String> {
    let Some(dir) = config.state_dirs.first() else {
        return Err("러너 배포(--runtime-state) 미지정".into());
    };
    let (file, conn) =
        runtime_db::open_checked(dir, runtime_db::RUNTIME_DB, RUNTIME_SCHEMA_VERSION);
    let Some(conn) = conn else {
        return Err(file
            .reason
            .unwrap_or_else(|| format!("{} 을 열 수 없음", runtime_db::RUNTIME_DB)));
    };
    let package_id: Option<String> = conn
        .query_row(
            "SELECT package_id FROM package_record WHERE strategy_id = ?1 AND version = ?2",
            rusqlite::params![strategy_id, version],
            |row| row.get(0),
        )
        .optional()
        .map_err(|error| error.to_string())?;
    let Some(package_id) = package_id else {
        return Err(format!(
            "러너 후보가 고정된 {strategy_id}@{version} 패키지가 등록돼 있지 않음"
        ));
    };
    let key = format!("{}|{package_id}", dir.display());
    if let Some(held) = PINNED
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&key)
    {
        return Ok(Arc::clone(held));
    }
    let record = registry::package_record(&conn, &package_id)
        .map_err(|error| error.to_string())?
        .ok_or_else(|| format!("패키지 {package_id} 를 읽지 못함"))?;
    let ctx = crate::packages::context(now_ns).map_err(|error| error.to_string())?;
    let verified = stock_strategy::load_spkg(&record.spkg_pb, &ctx).map_err(|error| {
        format!(
            "{strategy_id}@{version} 패키지가 이 빌드에서 검증되지 않음 — {}",
            error.code()
        )
    })?;
    let identity = &verified.compiled.frozen.ir.identity;
    if verified.compiled.package_hash != record.package_id
        || identity.strategy_id != strategy_id
        || identity.version != version
        || record.strategy_id != strategy_id
        || record.version != version
    {
        return Err(format!(
            "패키지 {package_id} 의 기록과 내용이 {strategy_id}@{version} 로 일치하지 않음"
        ));
    }
    let verified = Arc::new(verified);
    PINNED
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(key, Arc::clone(&verified));
    Ok(verified)
}

/// `ui.symbol_plan.v1` for one instrument at `now_us`.
pub fn read(
    inputs: &outlook::Inputs<'_>,
    reads: &analysis::InstrumentReads,
    inst: &analysis::Instrument,
    now_us: i64,
) -> Answer {
    let now_ns = now_us.saturating_mul(1_000);
    let market = if inst.market == "US" {
        MarketId::Us
    } else {
        MarketId::Kr
    };
    let instrument = inst.symbol.as_str();
    // Each reader's share of a slow plan (`blocking::Parts`; the plan model's own steps are its
    // own line, `symbol_plan.compose`).
    let mut parts = super::blocking::Parts::new(
        "symbol_plan.read",
        format!("{}:{}", inst.market, inst.symbol),
    );
    let identity = scenario::identity(inputs.config, inputs.names, market, instrument);
    parts.mark("identity");
    let mut files = Vec::new();
    // `source` = what could not be read (the runtime database, the deployment's config, the
    // lake); a set with no scenario package is not a read failure.
    let head = |code: &str, source: &str, reason: String| -> Value {
        not_ready_plan(&identity, instrument, code, source, reason)
    };
    let active = scenario::active_set(inputs.config, now_ns);
    parts.mark("active_set");
    let (set, dir) = match active {
        Ok(found) => found,
        Err(reason) => {
            files.push(scenario::file(
                "runtime_db",
                "runtime.sqlite",
                SourceStatus::Missing,
                Some(reason.clone()),
            ));
            return Ok((head("PACKAGE_UNAVAILABLE", "runtime.sqlite", reason), files));
        }
    };
    files.push(scenario::file("runtime_db", &dir, SourceStatus::Ok, None));
    let packages = scenario::scenario_packages(&set);
    if packages.is_empty() {
        return Ok((
            head(
                "NO_SCENARIO_PACKAGE",
                "runtime.sqlite active set",
                "활성 패키지 중 발견 규칙과 시나리오 생산자를 둘 다 가진 것이 없음".into(),
            ),
            files,
        ));
    }
    let ids: Vec<&str> = packages.iter().map(|package| package.0).collect();
    parts.mark("scenario_packages");
    let deployment = outlook::shadow(inputs.config);
    parts.mark("shadow");
    let (shadow, _) = match deployment {
        Ok(found) => found,
        Err(reason) => {
            files.push(scenario::file(
                "shadow_config",
                "(미지정)",
                SourceStatus::Missing,
                Some(reason.clone()),
            ));
            return Ok((head("HISTORY_UNREADABLE", "shadow_config", reason), files));
        }
    };
    let config_path = inputs
        .config
        .shadow_configs
        .first()
        .map(|p| p.display().to_string())
        .unwrap_or_default();
    let benchmark = shadow.benchmark(market).map(str::to_string);
    let bars_read = outlook::bars(
        &shadow,
        &config_path,
        &set,
        market,
        instrument,
        benchmark.as_deref(),
        now_ns,
    );
    parts.mark("bars");
    if let Ok((_, hit)) = &bars_read {
        parts.note("bars_cache", json!(if *hit { "HIT" } else { "MISS" }));
    }
    let history = match bars_read {
        Ok((history, _)) => history,
        Err(reason) => {
            files.push(scenario::file(
                "lake_d1",
                &shadow.lake_root().display().to_string(),
                SourceStatus::Unreadable,
                Some(reason.clone()),
            ));
            return Ok((head("HISTORY_UNREADABLE", "lake_d1", reason), files));
        }
    };
    files.push(scenario::file(
        "shadow_config",
        &history.config,
        SourceStatus::Ok,
        None,
    ));
    files.push(scenario::file(
        "lake_d1",
        &shadow.lake_root().display().to_string(),
        SourceStatus::Ok,
        None,
    ));
    // The runner's price basis (module doc, "Price basis").
    let lanes = history.on_basis(instrument, market, now_ns);
    files.extend(lanes.file(&history.lake_root));
    parts.mark("on_basis");
    let detailed = bot::read_detailed(inputs.config, inputs.names, inst, now_us, None);
    parts.mark("bot_read_detailed");
    let runner = match detailed {
        Ok(read) => {
            files.extend(read.files);
            RunnerView::from_read(&read.data, &read.grades, &ids)
        }
        Err(_) => RunnerView::unavailable(
            "UNREADABLE",
            "러너 상태 DB 를 읽지 못함 — 러너 후보·등급 없이 계산".to_string(),
        ),
    };
    parts.mark("runner_view");
    // The package the plan is about (module doc, "Setup packages"): the
    // runner candidate's, else one whose scenario the desk can recompute,
    // else the first.
    let Some((selection, (strategy_id, ir, rule, state))) =
        scenario::select_package(&packages, runner.strategy_id())
    else {
        return Ok((
            head(
                "NO_SCENARIO_PACKAGE",
                "runtime.sqlite active set",
                "활성 패키지 중 발견 규칙과 시나리오 생산자를 둘 다 가진 것이 없음".into(),
            ),
            files,
        ));
    };
    // Version-aware (module doc, "Plan models"): a candidate pinned to
    // another version is planned under that version's registered package.
    let pinned = runner
        .pinned_version()
        .filter(|version| *version != ir.identity.version)
        .map(|version| pinned_package(inputs.config, strategy_id, version, now_ns));
    parts.mark("pinned_package");
    let (plan_ir, active_version) = match &pinned {
        Some(Ok(verified)) => (
            &verified.compiled.frozen.ir,
            Some(ir.identity.version.as_str()),
        ),
        Some(Err(reason)) => {
            files.push(scenario::file(
                "pinned_package",
                &dir,
                SourceStatus::Unreadable,
                Some(reason.clone()),
            ));
            (ir, None)
        }
        None => (ir, None),
    };
    let lake = inputs.root.join("data").join(stock_analysis::ANALYSIS_LAKE);
    let market_edge = stock_analysis::edge::MarketEdgeCache::global()
        .get(&lake, market.code())
        .map_err(|error| error.to_string());
    parts.mark("market_edge");
    let mut data = compose(&PlanInput {
        market,
        strategy_id,
        ir: plan_ir,
        d1: &lanes.d1,
        w1: &lanes.w1,
        calendar: history.calendar.as_ref(),
        now_ns,
        runner: &runner,
        market_edge: &market_edge,
        active_version,
    });
    parts.mark("compose");
    lanes.annotate(&mut data);
    if let Value::Object(map) = &mut data {
        for (key, value) in &identity {
            map.insert(key.clone(), value.clone());
        }
        map.insert("symbol".into(), json!(instrument));
        if let Value::Object(package) = &mut map["package"]
            && let Value::Object(more) =
                scenario::package_value(&set, strategy_id, ir, rule, state, packages.len() - 1)
        {
            for (key, value) in more {
                package.entry(key).or_insert(value);
            }
            package.insert("selection".into(), json!(selection));
            package.insert(
                "scenario_packages".into(),
                scenario::packages_value(&packages),
            );
        }
        // The keys `scenario::package_value` added (the plan's own carry their reasons).
        if let Some(package) = map.get_mut("package") {
            blank::reason_nulls(package, |key: &str| match key {
                "scenario_factory" => blank::unjudgeable(
                    "활성 패키지 IR 에서 시나리오 생산자 핀(ScenarioFactory)을 읽지 못함",
                    "활성 패키지 IR scenario",
                    "읽지 못함",
                ),
                _ => missing_value(key, "계획 package"),
            });
        }
        parts.mark("package_value");
        // The desk pattern scenario (정민님 04:1x, `desk_pattern.rs`): the instrument's own
        // pattern when the runner holds no candidate scenario of it — the runner's comes first.
        let runner_first = map
            .get("basis")
            .and_then(|basis| basis.get("coordinates"))
            .and_then(Value::as_str)
            == Some("RUNNER_CANDIDATE");
        parts.note("runner_first", json!(runner_first));
        let block = super::desk_pattern::block_for(runner_first, || {
            let scan = analysis::chart::setups::last_bar_scan(reads, inst, now_ns);
            parts.mark("last_bar_scan");
            // The last price newer than the judged close (`desk_pattern.rs`, "Last price").
            let newer = |judged: chrono::NaiveDate| {
                vec![
                    ("LIVE", reads.live_regular_last(market, &inst.symbol)),
                    (
                        "M1_CLOSE",
                        analysis::chart::last_lake_minute(reads, inst, &judged.to_string(), now_ns)
                            .map_err(|why| ("M1_UNREADABLE", why)),
                    ),
                ]
            };
            // The runner's bands of the instrument (SB-55, generation 23).
            let levels: Result<Option<stock_strategy::runner_facts::RunnerConfluenceDoc>, String> =
                match inputs.config.state_dirs.first() {
                    None => Err("러너 배포(--runtime-state) 미지정".to_owned()),
                    Some(dir) => {
                        let (file, conn) = runtime_db::open_checked(
                            dir,
                            runtime_db::RUNTIME_DB,
                            RUNTIME_SCHEMA_VERSION,
                        );
                        match conn {
                            None => Err(file.reason.unwrap_or_else(|| {
                                format!("{} 을 열 수 없음", runtime_db::RUNTIME_DB)
                            })),
                            Some(conn) => runtime_db::runner_confluence(&conn, instrument)
                                .map_err(|error| error.to_string())
                                .and_then(|read| read),
                        }
                    }
                };
            parts.mark("runner_confluence");
            super::desk_pattern::desk_patterns(
                scan.as_ref(),
                newer,
                market,
                instrument,
                &packages,
                levels.as_ref().map(Option::as_ref).map_err(String::as_str),
                history.calendar.as_ref(),
                &lanes.w1,
                now_ns,
            )
        });
        // `desk_patterns` (the live price and the lake's last minute among it), or the skip.
        parts.mark("desk_patterns");
        map.insert("desk_pattern".into(), block);
    }
    Ok((data, files))
}

#[cfg(test)]
mod tests;
