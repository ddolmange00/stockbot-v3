//! Builtin capability registry for the strategy compiler (`plan/S8.md` §C).
//!
//! A capability is a **name for data the platform can actually produce today**.
//! Every entry below cites the producer that makes it (`file:line`); nothing is
//! registered because a document mentions it. `STRATEGY.md:136` lists
//! `OHLCV.D1`, `STRUCTURE.ZONES`, `SECTOR_RS`, `EVENT_NEWS` and
//! `BROKER_ORDER_WRITE` as *examples*, not as the vocabulary — `EVENT_NEWS` has
//! no producer in `rust/stock-data` and is therefore absent here, and
//! `BROKER_ORDER_WRITE` is absent by design ([`FORBIDDEN_CAPABILITIES`]).
//!
//! Scope boundary (`plan/S8.md` §E): this table carries **no provider binding,
//! no failure class, no degraded behavior, no recovery probe and no escalation**
//! — the six `ARCHITECTURE.md:229` Capability Registry fields are the ladder-50
//! (S8 E) deliverable that layers provider wiring on top of these ids. S8 C owns
//! the id / timeframe / authority table only, so that a package can be refused
//! at compile time for naming data nobody produces.
//!
//! Timeframe notation (lead code map §6 S14): the timeframe part of an id is
//! always [`Timeframe::code`]. `OHLCV.H1` is the id; `OHLCV.M60` is not a
//! capability and not a timeframe (`arrow_schema.rs:21` has no `M60`).
//!
//! Two ids are registered ahead of their kernels, against the S-4b interface
//! the owner approved on 2026-09-24: `SESSION.ACTIVITY` (kernel
//! `rust/stock-data/src/intraday.rs`) and `STRUCTURE.BREAKOUT` (kernel
//! `rust/stock-data/src/structure/breakout.rs`), both published by the host
//! derivation `rust/stock-host/src/composition/derive.rs`. Their citations
//! name the file and the symbol; the line is added when the kernel lands.
//! Registration only lets a package *declare* them. Until a producer publishes
//! a fact, the runtime has no state for them and [`CapabilityGate`] blocks every
//! package that requires them — nothing reads as available because it is
//! registered.
//!
//! `STRUCTURE.SETUPS` (`plan/impl/STR-31-setups.md` §1) follows the same rule:
//! its kernel is `rust/stock-data/src/screen/setups.rs` `scan`, and the host
//! derivation `rust/stock-host/src/composition/derive.rs` publishes it beside
//! `STRUCTURE.BREAKOUT` (STR-31 WP-C). Until that derivation runs, a setup
//! package is blocked on it — honest `NOT_READY`.
//!
//! The canonical ACCUMULATE package (`STRATEGY.md` §7-2) adds four produced
//! ids and one registered ahead of any producer:
//!
//! * `BENCHMARK.MA50_MA200` — the §7-2 market-direction gate, published by
//!   `rust/stock-host/src/composition/derive_acc.rs` from the market
//!   benchmark's completed `D1` bars;
//! * `HIDDEN_GEM.GRADE` (§3-2) — graded by [`crate::accumulate`] from the
//!   `acc_inputs.v1` snapshots the Python producers write, published by
//!   `derive_acc.rs` only where the open conditions cannot change the grade
//!   (④ 차트 from the instrument's completed daily bars, 대표님 확정
//!   2026-09-27);
//! * `THESIS.INVALIDATION` (§7-2 exit reason ①, 대표님 확정 2026-09-27: a
//!   90-day §7-1 ⑤ block disclosure or ①/③ not met,
//!   [`crate::accumulate::thesis`]) and `ACCUMULATION.TRANCHE_DUE` (§7-2, one
//!   tranche per trading week, [`crate::accumulate::tranche`]) — published by
//!   `derive_acc.rs`;
//! * `PROMOTION.SWING_TO_ACCUMULATE` (§7-3) — its meaning is the canonical
//!   sentence it cites, but condition ② has no source in either market and
//!   the canon does not fix the moment of a promotion, so **no host
//!   derivation publishes it**. A package that requires it is blocked by
//!   [`CapabilityGate`] on every view: honest `NOT_READY`, never a default
//!   value.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use stock_domain::arrow_schema::Timeframe;
use stock_domain::data_role::DataAuthority;

/// Capability id: either a bare family (`EVENT.WINDOWS`) or a
/// `FAMILY.MEMBER` pair whose member is a [`Timeframe::code`] ([`OHLCV_FAMILY`])
/// or a feature id ([`FEATURE_FAMILY`]).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct CapabilityId(pub String);

impl CapabilityId {
    /// The id as written in `data_contract`.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// `(family, member)` split on the first `.`; a bare family has no member.
    pub fn split(&self) -> (&str, Option<&str>) {
        match self.0.split_once('.') {
            Some((family, member)) => (family, Some(member)),
            None => (self.0.as_str(), None),
        }
    }
}

impl core::fmt::Display for CapabilityId {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(&self.0)
    }
}

/// Bar family: the member **must** parse as a [`Timeframe`], so an unsupported
/// bar interval fails at the source stage (`plan/S8.md` §C acceptance).
pub const OHLCV_FAMILY: &str = "OHLCV";

/// Feature family: the member is a `stock_data::feature_registry::FeatureId`.
pub const FEATURE_FAMILY: &str = "FEATURE";

/// Capabilities that exist as a platform concept but can never be granted to a
/// package, provider plugin or feature plugin (`plan/S8.md` §C IN-0034:
/// "provider plugin 은 broker write capability 획득 불가").
///
/// They are deliberately **not** registry entries: requesting one is
/// [`crate::error::CompileError::ForbiddenCapabilityRequested`], never
/// "unknown". Listing one in `data_contract.forbidden` stays legal — that is
/// exactly how `STRATEGY.md:136` shows `BROKER_ORDER_WRITE` being used.
pub const FORBIDDEN_CAPABILITIES: [&str; 1] = ["BROKER_ORDER_WRITE"];

/// One registered capability.
///
/// `authority` is a **ceiling, not a default**: the most decision authority a
/// package may claim for this data (`STRATEGY.md:330` five-value ladder). A
/// package still declares its own `authority` per requirement and may declare
/// less; it may not declare more. `timeframe` is a **pin**: `Some(tf)` means the
/// id itself fixes the bar timeframe, `None` means the capability is not tied to
/// one and the package chooses (e.g. structure zones over H1 bars).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CapabilitySpec {
    pub id: CapabilityId,
    /// None means the capability is not tied to a bar timeframe.
    pub timeframe: Option<Timeframe>,
    /// Maximum authority this capability may be granted, never a default.
    pub authority: DataAuthority,
    /// Always `false`. Kept as an explicit field so that a future edit that
    /// tries to grant broker write through a capability fails the compiler
    /// instead of passing silently (IN-0034).
    pub grants_broker_write: bool,
    /// Bars the producer needs before it can emit a value at all, when the
    /// producer states one. `None` = the registry pins no minimum.
    ///
    /// Enforcement is **not** this stage's: `WarmupUnsatisfiable` belongs to
    /// `TYPE_CHECK` (`error.rs:210`), which reads the same numbers off
    /// `stock_data::feature_registry`. The value is carried in the manifest so
    /// that stage does not have to re-derive it.
    pub min_warmup_bars: Option<u32>,
}

/// Compile-time capability table. Ordering is irrelevant by construction
/// (`BTreeMap`), which is what makes registration order permutation-invariant
/// (`STRATEGY.md:157` hidden-coupling check 1).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CapabilityRegistry {
    pub specs: BTreeMap<CapabilityId, CapabilitySpec>,
}

impl CapabilityRegistry {
    /// Registered spec for `id`, or `None`. Never a fabricated entry.
    pub fn get(&self, id: &CapabilityId) -> Option<&CapabilitySpec> {
        self.specs.get(id)
    }

    /// Whether `id` is a platform-denied capability ([`FORBIDDEN_CAPABILITIES`]).
    pub fn is_platform_forbidden(id: &CapabilityId) -> bool {
        FORBIDDEN_CAPABILITIES.contains(&id.as_str())
    }

    /// Bind a runtime observation to an existing producer. Unknown capabilities
    /// and broker-write grants cannot be smuggled in through health updates.
    pub fn runtime_state(
        &self,
        id: &CapabilityId,
        quality: stock_domain::quality::Quality,
        observed_at_ns: i64,
        revision: String,
        observations: u32,
    ) -> Result<RuntimeCapability, String> {
        let spec = self
            .get(id)
            .ok_or_else(|| format!("unknown capability: {id}"))?;
        if spec.grants_broker_write
            || Self::is_platform_forbidden(id)
            || observed_at_ns < 0
            || revision.trim().is_empty()
        {
            return Err(format!("invalid runtime capability: {id}"));
        }
        Ok(RuntimeCapability {
            id: id.clone(),
            quality,
            observed_at_ns,
            revision,
            observations,
        })
    }
}

/// Runtime evidence is separate from the compiler's static producer catalog.
///
/// `observations` is what a requirement's `warmup_bars` is counted against,
/// and the host sets it per capability family: for `OHLCV.<TF>` it is the
/// number of completed bars the bar store holds for that lane of the
/// instrument, backfilled history included; every other capability is
/// producer-derived — its producer publishes a fact only once its own warmup
/// is met, and the compiler expands its requirement's `warmup_bars` to 0
/// (`expand.rs` `expand_requirement`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RuntimeCapability {
    pub id: CapabilityId,
    pub quality: stock_domain::quality::Quality,
    pub observed_at_ns: i64,
    pub revision: String,
    pub observations: u32,
}

/// Per-consumer gate. Optional degradation is evidence, never a global stop.
///
/// A requirement is **available** exactly when its capability has a state,
/// the state is `HEALTHY`, `observations >= warmup_bars`, and the state's age
/// `a` is known with `0 <= a <= max_staleness_ms × 1_000_000` ns. Unavailable
/// required capabilities are `blocked`, unavailable optional ones
/// `degraded_optional`, each in contract order.
///
/// Two clocks measure the age. [`CapabilityGate::evaluate_aged`] takes ages
/// the host computed in **session time** — the regular-session time the
/// market calendar counts (early closes honoured) from the fact's instant to
/// the decision instant — so `max_staleness_ms` is read in session time and a
/// weekend or a holiday does not age a daily fact. An instant on a day the
/// calendar does not know has no age (`None`), and an unknown age is never
/// fresh. [`CapabilityGate::evaluate`] measures the same rule on the wall
/// clock (`now_ns - observed_at_ns`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CapabilityGate {
    pub blocked: Vec<CapabilityId>,
    pub degraded_optional: Vec<CapabilityId>,
}

impl CapabilityGate {
    /// The gate with wall-clock ages: a state is `now_ns - observed_at_ns`
    /// old, so a state observed after `now_ns` is not fresh.
    pub fn evaluate(
        contract: &crate::ir::NormalizedDataContract,
        states: &BTreeMap<CapabilityId, RuntimeCapability>,
        now_ns: i64,
    ) -> Self {
        Self::gate(contract, states, |_, state| {
            Some(i128::from(now_ns) - i128::from(state.observed_at_ns))
        })
    }

    /// The gate with ages the host computed in session time, one per
    /// capability (type doc). A capability `ages` has no entry for, or an entry
    /// of `None`, is of unknown age and therefore not fresh; a negative age (a
    /// fact after the decision instant) is not fresh either.
    pub fn evaluate_aged(
        contract: &crate::ir::NormalizedDataContract,
        states: &BTreeMap<CapabilityId, RuntimeCapability>,
        ages: &BTreeMap<CapabilityId, Option<i64>>,
    ) -> Self {
        Self::gate(contract, states, |id, _| {
            ages.get(id).copied().flatten().map(i128::from)
        })
    }

    /// The one availability rule both clocks share; `age` answers for a
    /// capability that has a state.
    fn gate(
        contract: &crate::ir::NormalizedDataContract,
        states: &BTreeMap<CapabilityId, RuntimeCapability>,
        age: impl Fn(&CapabilityId, &RuntimeCapability) -> Option<i128>,
    ) -> Self {
        let unavailable = |r: &&crate::ir::NormalizedCapabilityRequirement| {
            !states.get(&r.capability).is_some_and(|s| {
                s.quality == stock_domain::quality::Quality::Healthy
                    && s.observations >= r.warmup_bars
                    && age(&r.capability, s).is_some_and(|age| {
                        (0..=i128::from(r.max_staleness_ms) * 1_000_000).contains(&age)
                    })
            })
        };
        Self {
            blocked: contract
                .required
                .iter()
                .filter(unavailable)
                .map(|r| r.capability.clone())
                .collect(),
            degraded_optional: contract
                .optional
                .iter()
                .filter(unavailable)
                .map(|r| r.capability.clone())
                .collect(),
        }
    }
}

/// `(feature id, min_observations)` of every spec in
/// `stock_data::feature_registry::builtin_registry`
/// (`rust/stock-data/src/feature_registry.rs:523`), all on `D1`.
///
/// Mirrored as a constant rather than read at run time because [`builtin`] is
/// infallible while `builtin_registry` returns `Result`, and a silent
/// `unwrap_or_default` would hide a registry that failed to build.
/// `tests/golden_capability.rs` pins this table against the feature registry, so
/// the two cannot drift.
const BUILTIN_FEATURES: [(&str, u32); 13] = [
    // indicators.rs:139 `wilder_atr(bars, 14)`.
    ("atr_14", 15),
    // indicators.rs:239 `avg_volume(bars, 20)`.
    ("avg_volume_20", 20),
    // indicators.rs:330 `bollinger_bands(closes, 20, 2.0)`.
    ("bb_lower_20_2", 20),
    ("bb_mid_20_2", 20),
    ("bb_upper_20_2", 20),
    // regime.rs:1146 `compute_volatility_state` percentile rank.
    ("market_rv20_pctile", 264),
    // regime.rs:809 `compute_trend_state` 200-day average.
    ("market_trend_vote", 200),
    // indicators.rs:265 `wilder_rsi(closes, 14)`.
    ("rsi_14", 15),
    // indicators.rs:308 `sma(closes, w)`.
    ("sma_120", 120),
    ("sma_20", 20),
    ("sma_240", 240),
    ("sma_5", 5),
    ("sma_60", 60),
];

/// Capabilities the current code actually produces, and the two S-4b ids
/// registered ahead of their kernels (module doc).
///
/// | family | producer |
/// |---|---|
/// | `OHLCV.<TF>` | `stock-data/src/bar.rs:22` `Bar`, resampled by `resample.rs:872` |
/// | `STRUCTURE.SWINGS` · `ZONES` · `TRENDLINES` | `structure/swings.rs:149`, `structure/level_map.rs:1169`, `structure/trendline.rs:382` |
/// | `STRUCTURE.BREAKOUT` | `structure/breakout.rs` daily detectors, published by `stock-host` `composition/derive.rs` (S-4b) |
/// | `STRUCTURE.TIERS` | `structure/tiers.rs` `tier` per M15/H1/D1/W1 and `alignment`, published by `stock-host` `composition/derive.rs` (STR-32 §0-3) |
/// | `STRUCTURE.CONFLUENCE` | `structure/level_engine.rs` `build_bands` over the W1/D1/H1 evidence, published by `stock-host` `composition/derive.rs` (STR-32 §1-1) |
/// | `STRUCTURE.SETUPS` | `screen/setups.rs` `scan` over the completed D1 lane, published by `stock-host` `composition/derive.rs` (STR-31) |
/// | `STRUCTURE.SETUPS_M15` | the same `scan` over the D1 window and the session's completed M15 bars, published by `stock-host` `composition/derive.rs` (B v1) |
/// | `SESSION.ACTIVITY` | `intraday.rs` `SessionAccumulator` · `rvol_pace` · `rvol_band`, published by `stock-host` `composition/derive.rs` (S-4b) |
/// | `BENCHMARK.MA50_MA200` | the market benchmark's completed `D1` closes, published by `stock-host` `composition/derive_acc.rs` |
/// | `HIDDEN_GEM.GRADE` | `accumulate.rs` over the `acc_inputs.v1` snapshots, published by `stock-host` `composition/derive_acc.rs` |
/// | `THESIS.INVALIDATION` · `ACCUMULATION.TRANCHE_DUE` | `accumulate/thesis.rs` · `accumulate/tranche.rs`, published by `stock-host` `composition/derive_acc.rs` |
/// | `PROMOTION.SWING_TO_ACCUMULATE` | none yet (module doc) |
/// | `FEATURE.*` | `feature_registry.rs:523` (13 specs) |
/// | `CALENDAR.*` | `calendar/session.rs:410`, `calendar/trading_days.rs:71` |
/// | `REGIME.*` | `regime.rs:809/885/1146/1230/1305` |
/// | `BREADTH.INTERNALS` | `breadth.rs:1091` |
/// | `SECTOR_RS.MAP` | `sector_rs.rs:251`, built for the S04 grade by `stock-host` `composition/derive_grade.rs` (not routed) |
/// | `FACTOR.*` | `factor.rs:1179/1328/1392` |
/// | `EVENT.WINDOWS` | `event_windows.rs:984` |
/// | `QUALITY.BARS` | `quality.rs:309` |
/// | `INTEGRITY.DAILY_SERIES` | `integrity.rs:417` |
///
/// Authority ceilings are `REQUIRED` (unrestricted) unless a canonical sentence
/// caps them; each cap cites its source at the call site below.
pub fn builtin() -> CapabilityRegistry {
    use DataAuthority::{Confirmatory, Required, RiskOnly};

    let mut registry = CapabilityRegistry::default();
    let mut add = |id: String,
                   timeframe: Option<Timeframe>,
                   authority: DataAuthority,
                   min_warmup_bars: Option<u32>| {
        registry.specs.insert(
            CapabilityId(id.clone()),
            CapabilitySpec {
                id: CapabilityId(id),
                timeframe,
                authority,
                grants_broker_write: false,
                min_warmup_bars,
            },
        );
    };

    // Bars, one id per supported timeframe. `Timeframe::ALL` is the source of
    // the suffix, so an id can never name an interval the schema dropped
    // (`arrow_schema.rs:21`; H4 was retired, `semantic_abi.v1.json:476`).
    // `STRATEGY.md:330`: 봉 = REQUIRED.
    for tf in Timeframe::ALL {
        add(
            format!("{OHLCV_FAMILY}.{}", tf.code()),
            Some(tf),
            Required,
            None,
        );
    }

    // Price structure. Not timeframe-pinned: the same detector runs on whatever
    // completed-bar series the package points it at.
    // `structure/swings.rs:149` detect_swings.
    add("STRUCTURE.SWINGS".to_owned(), None, Required, None);
    // `structure/level_map.rs:1169` build_level_map (multi-timeframe zones).
    add("STRUCTURE.ZONES".to_owned(), None, Required, None);
    // The level engine's support/resistance bands (STR-32 §1-1 L1): value
    // `conf_anchor` (the close judged against: the day's, then each completed
    // hour's); per band below the anchor, nearest first (`hi` descending), k =
    // 1..5: values `sup<k>_lo`, `sup<k>_hi`, `sup<k>_strength` (scale 3),
    // `sup<k>_evidence_n`, codes `sup<k>_state` (`UNTESTED` | `TESTED` |
    // `BROKEN` | `FLIPPED`), `sup<k>_tfs` (`W1+D1+H1`, longest first),
    // `sup<k>_kinds` (`ZONE+MA+PRIOR_LOW`, the evidence kinds); the same
    // `res<k>_*` above it, nearest first (`lo` ascending); `in_*` the
    // strongest band holding the anchor. A band that does not exist has no
    // keys — never a zero. Codes `conf_width` (`PER_TF`: each item within
    // half its own timeframe's ATR, capped at one D1-ATR, STR-32 §6-1), `conf_rule`,
    // `conf_sources` (the evidence families present: `ZONE`, `PERIOD`, `MA`,
    // `VP`; later `AVWAP`) and `vp_evidence` (`READY` with `vp_bar_source` once
    // the stored session profiles of the last 60 sessions fold, else
    // `NOT_READY` with `vp_evidence_cause`). Kernel `structure/level_engine.rs` over the
    // W1/D1 zones, prior-period levels and moving averages, re-folded with
    // the H1 zones on each completed hour, published by `stock-host`
    // `composition/derive.rs`. v0: the H1 zones read the hour bars from the
    // daily lane's first bar on (its last price cut). Timeframe free and
    // producer-derived like `STRUCTURE.BREAKOUT`; display and ordering only
    // until the forward measurement (no gate reads the strength).
    add("STRUCTURE.CONFLUENCE".to_owned(), None, Required, None);
    // The structure tiers (STR-32 §0-3 1): per tier `<p>` of `w1`, `d1`, `h1`,
    // `m15` code `<p>_structure` (`UP` | `DOWN` | `RANGE`, or why not), values
    // `<p>_pivot_run`, `<p>_slope_ppm`, `<p>_s1_atr`, `<p>_r1_atr` (scale 3),
    // code `<p>_last_break`; codes `tiers_alignment` (`ALIGNED_UP` |
    // `PULLBACK_IN_UPTREND` | `COUNTER_TREND` | `RANGE`, or why none),
    // `tiers_basis`, `tiers_rule`. Kernel `structure/tiers.rs`, published by
    // `stock-host` `composition/derive.rs` (`derive_tiers.rs`) at each
    // completed D1 bar and again at each completed M15 or H1 bar. Timeframe
    // free and producer-derived like `STRUCTURE.CONFLUENCE`; display, ordering
    // and score components only.
    add("STRUCTURE.TIERS".to_owned(), None, Required, None);
    // `structure/trendline.rs:382` compute_trendlines.
    add("STRUCTURE.TRENDLINES".to_owned(), None, Required, None);
    // The instrument's live daily breakout (S-4b): values `breakout_level` and
    // `base_low` (price scale), code `breakout_detector` (`MOMENTUM_52W` |
    // `RECTANGLE`), flag `breakout_detected`. Kernel `structure/breakout.rs`
    // (52-week momentum and rectangle detectors over completed D1 bars),
    // published per D1 close by `stock-host` `composition/derive.rs`. Timeframe
    // free, and producer-derived: the detector publishes nothing before its
    // own history is met, so the requirement's warmup is 0.
    add("STRUCTURE.BREAKOUT".to_owned(), None, Required, None);
    // The instrument's candidate-shaped scan setups (STR-31 §1): flag
    // `setups_judged`, value `setups_as_of`, and per candidate-shaped pair
    // `<id>` = `fact_id(setup, timing)` the values `<id>__entry`,
    // `<id>__invalidation` (price units on the lane's basis) and
    // `<id>__detected_at_ns`, the flags `<id>__fired`, `<id>__bucket_ready`,
    // `<id>__proximity_ok`. Kernel `screen/setups.rs` `scan` over the
    // completed D1 lane, published per D1 close by `stock-host`
    // `composition/derive.rs` once the lane holds 260 bars. Timeframe free and
    // producer-derived like `STRUCTURE.BREAKOUT`; read by the setup discovery
    // rules (`registry::policy::SETUPS_CAPABILITY`), not by a guard.
    add("STRUCTURE.SETUPS".to_owned(), None, Required, None);
    // The intraday setups (B v1, lead 46 2026-10-13): the same keys for the
    // `T2`/`T4` pairs judged on the session's completed `M15` bars beside the
    // daily window, `<id>__detected_at_ns` the `M15` bar's end, value
    // `tod_rvol`, code `volume_basis` = `TOD_RVOL`. Published per completed
    // `M15` bar of the regular session by `stock-host` `composition/derive.rs`;
    // timeframe free and producer-derived like `STRUCTURE.SETUPS`; read by the
    // setup discovery rules' `M15_SETUP_*` scopes.
    add("STRUCTURE.SETUPS_M15".to_owned(), None, Required, None);

    // The instrument's regular-session activity (S-4b): values `tick_rvol`
    // (scale 4), `session_turnover` and `turnover_floor` (market money scale)
    // and `session_volume` (quantity), code `rvol_band` (`CONFIRMED` |
    // `SOFT_ZONE` | `WEAK`, absent while the RVOL is unknown). Kernel
    // `intraday.rs` (`SessionAccumulator`, `rvol_pace`, `rvol_band`),
    // published by `stock-host` `composition/derive.rs`. Timeframe free and
    // producer-derived like `STRUCTURE.BREAKOUT`.
    add("SESSION.ACTIVITY".to_owned(), None, Required, None);

    // The market-direction gate of `STRATEGY.md` §7-2 ("기준지수 50일선 위 ∧
    // 50 > 200", unknown → hold): code `market_direction_gate` (`PASS` |
    // `FAIL`), code `benchmark_instrument`, values `benchmark_close`,
    // `benchmark_sma50`, `benchmark_sma200` (exact, price scale + 2 / + 3).
    // Published per consuming instrument by `stock-host`
    // `composition/derive_acc.rs` from the completed `D1` bars of the benchmark
    // the deployment names for the market, once 200 are held — timeframe free
    // and producer-derived like `STRUCTURE.BREAKOUT`. Not `REGIME.TREND`: that
    // is the regime vote over a series, not this predicate on the benchmark.
    add("BENCHMARK.MA50_MA200".to_owned(), None, Required, None);

    // `STRATEGY.md` §3-2 grade: code `hidden_gem_grade` (`A` | `B` | `C`),
    // present only where decided (the fact is `MISSING` otherwise), codes
    // `cond_*` per condition. Graded by `crate::accumulate` from the
    // `acc_inputs.v1` snapshots, published by `stock-host`
    // `composition/derive_acc.rs` (module doc).
    add("HIDDEN_GEM.GRADE".to_owned(), None, Required, None);
    // Registered ahead of any producer (module doc): the canonical sentence
    // fixes the meaning, a ruling it needs is missing, and nothing publishes a
    // fact — a package requiring one is blocked, never defaulted.
    // `STRATEGY.md` §7-3 promotion: flag `promoted_from_swing`. The condition
    // count is graded (`conditions_at_least_three` on `HIDDEN_GEM.GRADE`);
    // the moment a lot is promoted is not fixed (`stock-position`
    // `PromotionGate`).
    add(
        "PROMOTION.SWING_TO_ACCUMULATE".to_owned(),
        None,
        Required,
        None,
    );
    // `STRATEGY.md` §7-2 twelve equal tranches, one per trading week (대표님
    // 확정 2026-09-27): flag `next_tranche_due`, published by `stock-host`
    // `composition/derive_acc.rs` (`crate::accumulate::tranche`).
    add("ACCUMULATION.TRANCHE_DUE".to_owned(), None, Required, None);
    // `STRATEGY.md` §7-2 exit reason ① thesis invalidation (대표님 확정
    // 2026-09-27: 90-day §7-1 ⑤ block disclosure or ①/③ not met): flag
    // `thesis_invalidation`, published by `derive_acc.rs`
    // (`crate::accumulate::thesis`).
    add("THESIS.INVALIDATION".to_owned(), None, Required, None);

    // Registry-defined features; the feature registry owns kind/unit/warmup.
    for (id, min_observations) in BUILTIN_FEATURES {
        add(
            format!("{FEATURE_FAMILY}.{id}"),
            Some(Timeframe::D1),
            Required,
            Some(min_observations),
        );
    }

    // Calendar facts. Session state and the trading-day axis are inputs the
    // kernel refuses to invent (`breadth.rs:11-20`), so a package must declare
    // them rather than assume "09:00".
    // `calendar/session.rs:410` session_state_at.
    add("CALENDAR.SESSION".to_owned(), None, Required, None);
    // `calendar/trading_days.rs:71` trading_days_between / `:143` TradingDaySet.
    add("CALENDAR.TRADING_DAYS".to_owned(), None, Required, None);

    // Market regime, daily. Warmups are the producers' own public constants.
    // `regime.rs:809` compute_trend_state, `regime.rs:42` MIN_TREND_BARS.
    add(
        "REGIME.TREND".to_owned(),
        Some(Timeframe::D1),
        Required,
        Some(stock_data::regime::MIN_TREND_BARS as u32),
    );
    // `regime.rs:885` compute_market_posture, `regime.rs:63` MIN_POSTURE_BARS.
    add(
        "REGIME.POSTURE".to_owned(),
        Some(Timeframe::D1),
        Required,
        Some(stock_data::regime::MIN_POSTURE_BARS as u32),
    );
    // `regime.rs:1146` compute_volatility_state, `regime.rs:76` MIN_HISTORY_PCTILE
    // (the percentile rank, not the 61-bar realized vol, is the binding window).
    add(
        "REGIME.VOLATILITY".to_owned(),
        Some(Timeframe::D1),
        Required,
        Some(stock_data::regime::MIN_HISTORY_PCTILE as u32),
    );
    // `regime.rs:1230` compute_composite_regime — takes the two states as
    // arguments, so it has no bar window of its own. `regime.rs:1228`: "a soft
    // measurement axis, never a hard gate" → ceiling CONFIRMATORY.
    add(
        "REGIME.COMPOSITE".to_owned(),
        Some(Timeframe::D1),
        Confirmatory,
        None,
    );
    // `regime.rs:1305` compute_kr_flow_state, `regime.rs:93` KR_FLOW_WINDOW.
    // `STRATEGY.md:334`: KR 수급 = CONFIRMATORY (가중 0 until [U] passes).
    add(
        "REGIME.KR_FLOW".to_owned(),
        Some(Timeframe::D1),
        Confirmatory,
        Some(stock_data::regime::KR_FLOW_WINDOW as u32),
    );

    // `breadth.rs:1091` compute_breadth_internals. `breadth.rs:8`: "never a
    // label, never a ranking, never an entry gate" → ceiling CONFIRMATORY.
    add(
        "BREADTH.INTERNALS".to_owned(),
        Some(Timeframe::D1),
        Confirmatory,
        None,
    );

    // `sector_rs.rs:251` compute_sector_rs_map. `STRATEGY.md:136` shows
    // SECTOR_RS as an `optional[]` example and `STRATEGY.md:67` holds ranking
    // weight at zero until forward significance → ceiling CONFIRMATORY.
    // Built today by `stock-host` `composition/derive_grade.rs` for the S04
    // grade's sector RS axis (DAT-2, membership and caps from the analysis
    // lake's `instrument_reference`, `composition/derive_reference.rs`) — read
    // by the grade, not published as a fact on a route.
    add(
        "SECTOR_RS.MAP".to_owned(),
        Some(Timeframe::D1),
        Confirmatory,
        None,
    );

    // `factor.rs:1179` compute_residual_momentum_map.
    add(
        "FACTOR.RESIDUAL_MOMENTUM".to_owned(),
        Some(Timeframe::D1),
        Required,
        None,
    );
    // `factor.rs:1328` compute_dynamic_momentum_map.
    add(
        "FACTOR.DYNAMIC_MOMENTUM".to_owned(),
        Some(Timeframe::D1),
        Required,
        None,
    );
    // `factor.rs:1392` compute_market_risk. `factor.rs:19`: "for display and
    // risk reading only" → ceiling RISK_ONLY.
    add(
        "FACTOR.MARKET_RISK".to_owned(),
        Some(Timeframe::D1),
        RiskOnly,
        None,
    );

    // `event_windows.rs:984` active_event_windows — event windows, not news.
    add("EVENT.WINDOWS".to_owned(), None, Required, None);

    // Data honesty inputs (`STRATEGY.md:343` ABSTAIN_DATA_QUALITY): a package
    // that wants to abstain on bad data must be able to require the verdict.
    // `quality.rs:309` check_quality.
    add(
        "QUALITY.BARS".to_owned(),
        Some(Timeframe::D1),
        Required,
        None,
    );
    // `integrity.rs:417` daily_series_integrity.
    add(
        "INTEGRITY.DAILY_SERIES".to_owned(),
        Some(Timeframe::D1),
        Required,
        None,
    );

    registry
}
