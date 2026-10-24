//! Scenario-factory label interpreter (`IMP-40` §1 `ScenarioFactory`): the
//! rule that turns a package's coordinate **labels** into the prices and the
//! instant [`super::on_candidate_ready`] builds a scenario from.
//!
//! [`super::on_candidate_ready`] never reads a label — every coordinate
//! arrives as a [`ScenarioFacts`] field. This module is where a label becomes a
//! fact. The factory is chosen by the IR's scenario policy pin
//! (`scenario.policy_refs[]`, [`ScenarioFactory::of`]), never by strategy id
//! (`IMP-30` 금지: strategy별 if/else), and three factories have a producer:
//!
//! | pin | labels it reads | producer |
//! |---|---|---|
//! | `SWING_SCENARIO_FACTORY_V1@1.0.0` | entry `trigger_level` · stop `base_low` · target `NONE` · expiry `queue_ttl_5_trading_days` | [`swing_v1`] |
//! | `SWING_SCENARIO_FACTORY_V2@1.0.0` | entry `trigger_level` · stop `invalidation_hard_stop` · target `NONE` · expiry `queue_ttl_5_trading_days` | [`swing_v2`] |
//! | `SETUP_SCENARIO_FACTORY_V1@1.0.0` | entry `setup_entry_line` · stop `invalidation_hard_stop` · target `NONE` · expiry `queue_ttl_5_trading_days` | [`setup_scenario`] |
//! | `SETUP_SCENARIO_FACTORY_V2@1.0.0` | the same labels (`PB-MOM`: expiry = the anchor's session close) | [`v2::setup_scenario_v2`] (STR-32 playbooks) |
//!
//! Any other pin (`ACC_SCENARIO_FACTORY_V1` is Tier B: its review schedule is
//! unbuilt) and any label the factory has no rule for are refused, never
//! approximated. The two swing factories read a breakout detection
//! ([`SwingInputs`]) and the setup factory a setup pair ([`SetupInputs`]): a
//! producer called on the other kind's pin is `UNSUPPORTED_SCENARIO_FACTORY`.
//!
//! # `SWING_SCENARIO_FACTORY_V1@1.0.0`
//!
//! The legacy breakout plan (`stockbot/scenario/trade_plan.py`,
//! `scenario_template.py`, `scenario_queue.py`) for one live
//! `STRUCTURE.BREAKOUT` detection, step for step:
//!
//! | step | rule | legacy |
//! |---|---|---|
//! | entry `trigger_level` | the breakout level on the market's tick grid, nearest (an exact half rounds up) | `trade_plan.py:830-835` |
//! | stale gate | refused when `(last − entry) / last > 10 %`, on the rounded entry — `stock_data::structure::breakout::breakout_is_stale` | `trade_plan.py:849-856`, `scenario_template.py:253,274-311` |
//! | reach gate | refused when the entry lies below the last price by more than `min(1.5 ATR × 5 sessions, 30 % of the last price)` ([`entry_unreachable`]) | `trade_plan.py:857-864,898-918`, `scenario_template.py:255-271` |
//! | stop floor | the verdict of `stock_data::structure::key_levels::resolve_base_low` at the entry: a support zone within 3.0 ATR below it is the base (`base_low`), its low the floor; no zone below the entry (`base_low_absent`) or a deeper one (`base_low_too_deep`) falls back to the declared stop source, the breakout level | `trade_plan.py:169,225-262` |
//! | stop `base_low` | `floor − 0.4 ATR`, widened to at least `1.0 ATR` below the entry, down to the tick grid, `0 < stop < entry` | `trade_plan.py:88-89,701-726` |
//! | structure floor | the stop floor itself, as the scenario's `structure_floor` — the level a lot entered on the scenario freezes (§7-1 ③.42 역신호 and the ① 선제손절 streak) | `order_loop.py` `structure_lo=_structure_stop` (the same `resolve_plan_stop_floor` value), `position_factory.py:111` |
//! | target | none: a breakout runs on the PM trail (template `T01`) | `scenario_template.py:124-127,163`, `trade_plan.py:667` |
//! | expiry `queue_ttl_5_trading_days` | the creation instant's local time of day on the 5th trading day after its local date | `scenario_queue.py:136,1344-1368` |
//! | market | one rule for KR and US: the market adapter is the instrument's tick grid (`stock_data::tick`, KRX 호가가격단위 / SEC Rule 612) and its calendar, in its own zone | `ARCHITECTURE.md` §3 |
//!
//! The support zone is selected outside this module: the host builds the
//! instrument's key levels (`stock_data::structure::key_levels::build_key_levels`)
//! and resolves the base low on them with `resolve_base_low` at this
//! factory's own entry ([`trigger_level`]), this factory's ATR and
//! [`BASE_MAX_ATR`]; the resolution arrives as [`SupportZone`]. The depth
//! rule is the kernel's and is not restated here: the factory takes the
//! kernel's verdict, checks that it was reached at the entry — a zone chosen
//! at another price cannot become the stop — and that it is one the kernel
//! can give, and maps it onto the floor with the kernel's own fallback
//! (`BaseLowResolution::floor`). The detector's own `base_low` is carried into
//! the provenance as evidence; the stop floor is the support zone's, as in
//! legacy, where the detector's base reaches the zone selection as one key
//! level among the others.
//!
//! # Arithmetic
//!
//! Every price is an integer on one grid — each price input shares the
//! breakout level's scale, and so does the ATR ([`AtrValue::price_scale`]) —
//! or the call is refused. The ATR is a statistic, so its multiples are the
//! only floats: the kernel's base depth (`entry − low > 3.0 × atr`, compared
//! in `f64` as legacy compares it), and
//!
//! * the `0.4 ATR` buffer becomes a price delta rounded **up**
//!   ([`AtrValue::to_price_delta`]), so `floor − buffer` is legacy's float
//!   `floor − 0.4 × atr` floored onto the price grid. The ATR floor
//!   ([`apply_stop_atr_floor`], rounding down) and the tick rounding (down)
//!   then land on the stop legacy's float pipeline rounds to: flooring onto
//!   the finer grid first never changes a floor onto the coarser tick grid.
//!
//! # `SWING_SCENARIO_FACTORY_V2@1.0.0` (`STRATEGY.md` §4-1, PLAN STR-27)
//!
//! The §4-1 invalidation model for the same breakout detection: every step of
//! [`swing_v1`] up to the support zone, then
//!
//! | step | rule | §4-1 |
//! |---|---|---|
//! | invalidation line `X` | the found base zone's low — the kernel's `base_low` verdict, strictly between zero and the entry; the scenario's `structure_floor` | S04 행 "X = 돌파한 베이스 존 하단(멀티TF 최근접 지지존 하단)" |
//! | no structure | no zone below the entry (`base_low_absent`) or only one deeper than [`BASE_MAX_ATR`] (`base_low_too_deep`) is `NO_INVALIDATION_STRUCTURE` — never the breakout level, never an ATR distance | "구조가 없으면 시나리오를 만들지 않는다(ATR 만으로 X 날조 금지)" |
//! | hard stop `H` (stop `invalidation_hard_stop`) | `X − cushion × ATR`, the cushion the package's `hard_stop_cushion_atr` (`SWING_PM_V3`), the delta rounded **up** onto the price grid and `H` **down** onto the tick grid; `0 < H < X` | "H = X − 쿠션 … 초기값 0.5 ATR [U]" |
//! | no ATR floor | the `1.0 ATR` minimum distance and the `0.4 ATR` buffer of V1 are gone | §6 "0.4 ATR·1.0 ATR floor·tier 폴백은 폐기 대상" |
//!
//! `H < X < entry` holds by construction. The stop width cap (`STOP_TOO_WIDE`,
//! `anchor − H`) is the planner's, on the package's `stop_width_cap_pct`.
//!
//! The stale gate compares exact integers (the kernel's `(last − entry) ×
//! 10 000 > 1 000 × last`). So does the reach gate's price cap (`gap × 100 >
//! last × 30`);
//! its ATR horizon, multiplied as legacy multiplies it, is floored onto the
//! price grid, because a gap on the grid exceeds a real horizon exactly when
//! it exceeds the horizon's floor. After the 10 % stale gate the 30 % cap
//! cannot bind; the ATR horizon does when the ATR is under 10 / 7.5 ≈ 1.33 %
//! of the price.
//!
//! The expiry is the creation's local time of day, in the market's zone, on
//! the 5th trading day after the creation's local date — legacy's
//! `created + timedelta(days=span)`, whose rule is the same local time of
//! day (STR-16, `scenario_queue.py:1344-1368`, "시각(HH:MM)은 적재 시각
//! 그대로"). In the KR zone (a fixed +09:00, no daylight saving) that is
//! exactly `created + N × 24 h`; in `America/New_York` a span across a
//! daylight-saving change is an hour longer or shorter, so the wall clock
//! stays where it was. The local time is mapped through the zone: an
//! ambiguous one (a fall-back hour) takes the earlier instant, one that does
//! not exist (a spring-forward gap — a Sunday 02:00–03:00, never a trading
//! day) is `CALENDAR_UNKNOWN`. An unknown day on the way is `CALENDAR_UNKNOWN`
//! too: legacy's calendar-day fallback is not ported, an unknown calendar is
//! not a known lifetime.
//!
//! # `SETUP_SCENARIO_FACTORY_V1@1.0.0` (`plan/impl/STR-31-setups.md` §3)
//!
//! The §4-1 invalidation model for one live `STRUCTURE.SETUPS` pair of a setup
//! candidate: its entry line `E` and invalidation line `X` are the pair's own
//! — no support zone is resolved, no breakout level read. In order:
//!
//! | step | rule |
//! |---|---|
//! | pair | the candidate's structural scope names a pair of the setup rule the package pins (`registry::policy::DiscoveryRule::pair_of_scope`); the inputs carry that pair's timing, and — through [`setup_scenario`] — the detection the candidate was created from (`detected_at_ns` = the creation's `occurred_at_ns`); `E` is a positive price. Otherwise `SETUP_NOT_LIVE`. The host decides newer and older detections before it calls (a newer one supersedes the candidate, an older one waits) and raises `SETUP_NOT_LIVE` itself for a pair whose facts are absent or unreadable |
//! | scale | the lane's price scale is the ATR's ([`AtrValue::price_scale`]); the latest trigger-timeframe close must be on it (`MIXED_SCALE`) and positive (`NOT_POSITIVE`) |
//! | `E` | the published line (any scale, up to the fact's six decimals) on the market's tick grid, **up** for T1, T2, T3, T5 and T6 — the line has to be reached — and **down** for T4 — a resting limit never pays above its line — then on the lane's scale (`MIXED_SCALE` if the tick cannot be written there); no positive tick is `DEGENERATE_ENTRY` |
//! | `X` | the published line on the tick grid, **down**, then on the lane's scale; not above zero, or not strictly below `E`, is `NO_INVALIDATION_STRUCTURE` |
//! | `H` (stop `invalidation_hard_stop`) | `X − cushion × ATR`, as V2: the delta rounded **up** onto the price grid, `H` **down** onto the tick grid; not strictly in `(0, X)` is `DEGENERATE_STOP`; a package without the §4-1 keys is `NO_HARD_STOP_CUSHION` |
//! | width | `(E − H) × 10⁶ > stop_width_cap_pct (ppm) × E` is `STOP_TOO_WIDE` — the planner's gate 4 formula (`stock-host` `plan.rs` `x_width_refusal`), applied at the scenario so a deep-`X` setup closes once instead of re-triggering against the cap every session |
//! | gates | none: V2's stale and reach gates are **records, not refusals** here too (정민님 2026-10-13 03:0x, decision h; lead 46 pre-install review 10) — the caller states them on the scenario's note (`stock-host` `discovery.rs`), the chase cap stops the order |
//! | target, expiry | none (the PM manages the exit); the 5th trading day at the creation's local time, as V1 |
//!
//! The scenario's `structure_floor` is `X`. The provenance reuses
//! [`SwingProvenance`]: `breakout_level` and `detector_base_low` carry the
//! published `E` and `X` before rounding, `breakout_detector` the pair's fact
//! id (`stock_data::screen::setups::fact_id`, `a2_box_breakout_t2`),
//! `floor_source` [`FloorSource::SetupInvalidation`], `support_zone` is empty
//! (no zone is measured) and `hard_stop_cushion` is `X − H`.
//!
//! # Refusals
//!
//! In this order — a kernel refusal surfaces from the step that called the
//! kernel; [`FactoryRefusal::code`] is stable:
//!
//! | code | when |
//! |---|---|
//! | `NO_SCENARIO_FACTORY` | the IR pins no scenario factory |
//! | `AMBIGUOUS_SCENARIO_FACTORY` | the IR pins more than one |
//! | `UNSUPPORTED_SCENARIO_FACTORY` | the pin has no producer here (another id, or another version), or the producer is the other kind's (a swing factory on a setup pin, the setup factory on a swing pin) |
//! | `UNSUPPORTED_LABEL` | a coordinate label the factory has no rule for (entry, stop, target, expiry, in that order) |
//! | `CALENDAR_MARKET_MISMATCH` | the calendar is another market's |
//! | `SETUP_NOT_LIVE` | setup: the candidate's pair is not the package rule's, the inputs carry another timing or another detection than the candidate's, or `E` is not a positive price (module doc, step "pair") |
//! | `MIXED_SCALE` | an input off the breakout level's grid; setup: a last price off the lane's scale, or a rounded `E` or `X` the lane's scale cannot write |
//! | `NOT_POSITIVE` | a non-positive last price or breakout level |
//! | `DEGENERATE_ENTRY` | the breakout level (setup: `E`) rounds to no positive tick |
//! | `STALE_BREAKOUT` | the stale gate (the breakout factories; the setup factory records it) |
//! | `ENTRY_UNREACHABLE` | the reach gate (the breakout factories; the setup factory records it) |
//! | `ZONE_ANCHOR_MISMATCH` | the support zone was selected at another price than the entry |
//! | `SUPPORT_ZONE_INCONSISTENT` | a base-low resolution the kernel cannot give at the entry: a found or too-deep verdict without its zone, or with a low not strictly between zero and the entry; an absent verdict with a zone; a verdict that measured nothing (`base_low_no_input` — the factory always has its anchor and ATR) |
//! | `NO_INVALIDATION_STRUCTURE` | V2: no base zone below the entry, or only a too-deep one; setup: `X` not above zero or not below `E` on the tick grid |
//! | `NO_HARD_STOP_CUSHION` | V2, setup: the package declares no `hard_stop_cushion_atr` (neither `SWING_PM_V3` nor `SWING_PM_V4`) |
//! | `DEGENERATE_STOP` | the stop is not above zero, or not below the entry (V2, setup: not below `X`) |
//! | `STOP_TOO_WIDE` | setup: `E − H` wider than the pair's cap of `E` — its ladder profile's `ladder_profile_stop_width_cap_pct` in the profile's markets (`SWING_PM_V5`, STR-31 v1.15), else the package's `stop_width_cap_pct` |
//! | `CALENDAR_UNKNOWN` | an unknown day before the 5th trading day, or an expiry local time the zone does not have on that day |
//! | `KERNEL_REFUSED` | a `stock-data` kernel refused (an ATR whose reach horizon or stop buffer leaves `i64`, …) |
//!
//! The setup factory refuses in its own order: pin, labels, cushion
//! (`NO_HARD_STOP_CUSHION`), calendar, pair (`SETUP_NOT_LIVE`), scale, `E`,
//! `X`, `H`, width (`STOP_TOO_WIDE`), expiry.

use stock_data::calendar::{MarketCalendar, add_trading_days, local_datetime, market_tz};
use stock_data::error::KernelError;
use stock_data::indicators::AtrValue;
use stock_data::quant::{DEFAULT_STOP_BUFFER_ATR, DEFAULT_STOP_MIN_ATR, apply_stop_atr_floor};
use stock_data::screen::setups::{Timing, fact_id};
use stock_data::structure::breakout::{STALE_BREAKOUT_BP, breakout_is_stale};
use stock_data::structure::key_levels::{
    BREAKOUT_BASE_MAX_ATR, BaseLowProvenance, BaseLowResolution,
};
use stock_data::tick::round_to_market_tick;
use stock_domain::candidate::CandidateId;
use stock_domain::market::MarketId;
use stock_domain::numeric::{Fixed, Price, RoundMode};
use thiserror::Error;

use super::{CandidateRecord, ScenarioFacts};
use crate::ir::{NormalizedCoordinates, NormalizedStrategyIr};
use crate::policy_params::{PPM, position_policy_params};
use crate::registry::policy::{
    DiscoveryKind, DiscoveryRule, PolicyKind, SETUP_SCENARIO_FACTORY, SETUP_SCENARIO_FACTORY_V2,
    X_MODEL_SCENARIO_FACTORY,
};

pub mod v2;

/// Coordinate label: the breakout trigger (entry).
pub const TRIGGER_LEVEL: &str = "trigger_level";
/// Coordinate label: a setup pair's entry line `E` (entry,
/// `SETUP_SCENARIO_FACTORY_V1`, `plan/impl/STR-31-setups.md` §2).
pub const SETUP_ENTRY_LINE: &str = "setup_entry_line";
/// Coordinate label: the base-low structural stop.
pub const BASE_LOW: &str = "base_low";
/// Coordinate label: the queue lifetime of five trading days (expiry).
pub const QUEUE_TTL_5_TRADING_DAYS: &str = "queue_ttl_5_trading_days";
/// Coordinate label: the §4-1 hard stop `H = X − cushion` (stop, V2).
pub const INVALIDATION_HARD_STOP: &str = "invalidation_hard_stop";

/// Stop buffer below the structural floor, in ATR — the sizer's own constant
/// (`STRUCTURAL_INVALIDATION_V1`, legacy `trade_plan.py:88` `_K_STOP_ATR`,
/// `risk_sizer.py` `DEFAULT_STOP_BUFFER_ATR`).
pub const STOP_BUFFER_ATR: f64 = DEFAULT_STOP_BUFFER_ATR;
/// Minimum stop distance below the entry, in ATR — the sizer's own constant
/// (legacy `trade_plan.py:89` `_K_STOP_MIN_ATR`).
pub const MIN_STOP_ATR: f64 = DEFAULT_STOP_MIN_ATR;
/// Deepest support zone below the entry that still counts as the breakout's
/// base, in ATR — the depth the host resolves the support zone with
/// ([`SupportZone`]), and the kernel's own constant
/// (`stock_data::structure::key_levels::BREAKOUT_BASE_MAX_ATR`, legacy
/// `trade_plan.py:169`). `[U]`: legacy marks it an unmeasured prior (twice the
/// p90 base depth of one session's candidates).
pub const BASE_MAX_ATR: f64 = BREAKOUT_BASE_MAX_ATR;
/// Stale-breakout gate: the last price more than this many percent above the
/// entry means the breakout already ran — the kernel's gate
/// (`stock_data::structure::breakout::STALE_BREAKOUT_BP` = 1 000 bp, legacy
/// `scenario_template.py:253` `STALE_BREAKOUT_PCT_SWING`). `[U]`: a swing
/// prior legacy leaves to Shadow calibration.
pub const STALE_BREAKOUT_PERCENT: i64 = STALE_BREAKOUT_BP / 100;
/// Queue lifetime in trading days (`STRATEGY.md` §4 큐 TTL = 5 거래일, legacy
/// `scenario_queue.py:136`).
pub const QUEUE_TTL_TRADING_DAYS: u32 = 5;
/// Reach horizon per session, in ATR (legacy `scenario_template.py:264`
/// `REACH_ATR_PER_SESSION`); the horizon spans [`QUEUE_TTL_TRADING_DAYS`]
/// sessions, the queue lifetime legacy's `REACH_SESSIONS_SWING = 5.0`
/// (`:265`) mirrors. `[U]`: a lenient prior — one ATR of daily range plus the
/// true range's gap term and a margin against over-blocking — left to Shadow
/// calibration.
pub const REACH_ATR_PER_SESSION: f64 = 1.5;
/// Cap of the reach horizon, in percent of the last price (legacy
/// `scenario_template.py:270` `REACH_MAX_FRACTION_OF_PRICE = 0.30`). `[U]`: a
/// conservative prior matched to the KR daily price limit (−30 %).
pub const REACH_MAX_PERCENT_OF_PRICE: i64 = 30;

/// The scenario factories this crate has a producer for, by exact pin.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScenarioFactory {
    /// `SWING_SCENARIO_FACTORY_V1@1.0.0` ([`swing_v1`]).
    SwingV1,
    /// `SWING_SCENARIO_FACTORY_V2@1.0.0` ([`swing_v2`], `STRATEGY.md` §4-1).
    SwingV2,
    /// `SETUP_SCENARIO_FACTORY_V1@1.0.0` ([`setup_scenario`],
    /// `plan/impl/STR-31-setups.md` §3).
    SetupV1,
    /// `SETUP_SCENARIO_FACTORY_V2@1.0.0` ([`v2::setup_scenario_v2`],
    /// `plan/impl/STR-32-playbooks.md` §2): the playbook scenario.
    SetupV2,
}

impl ScenarioFactory {
    /// Every factory with a producer.
    pub const ALL: [ScenarioFactory; 4] = [
        ScenarioFactory::SwingV1,
        ScenarioFactory::SwingV2,
        ScenarioFactory::SetupV1,
        ScenarioFactory::SetupV2,
    ];

    /// The policy id a package pins.
    pub const fn id(self) -> &'static str {
        match self {
            Self::SwingV1 => "SWING_SCENARIO_FACTORY_V1",
            Self::SwingV2 => X_MODEL_SCENARIO_FACTORY,
            Self::SetupV1 => SETUP_SCENARIO_FACTORY,
            Self::SetupV2 => SETUP_SCENARIO_FACTORY_V2,
        }
    }

    /// The one version the producer implements.
    pub const fn version(self) -> &'static str {
        match self {
            Self::SwingV1 | Self::SwingV2 | Self::SetupV1 | Self::SetupV2 => "1.0.0",
        }
    }

    /// Whether the factory states the §4-1 invalidation model: its stop is the
    /// hard stop `H` and its structure floor the invalidation line `X`.
    pub const fn is_invalidation_model(self) -> bool {
        matches!(self, Self::SwingV2 | Self::SetupV1 | Self::SetupV2)
    }

    /// `ID@VERSION`, the spelling of [`crate::registry::policy::PolicyRef::pin`].
    pub fn pin(self) -> String {
        format!("{}@{}", self.id(), self.version())
    }

    /// The factory `ir`'s scenario policy pin names.
    ///
    /// Exactly one `scenario.policy_refs[]` entry decides the coordinates: none
    /// is `NO_SCENARIO_FACTORY`, several are `AMBIGUOUS_SCENARIO_FACTORY`, and a
    /// pin with no producer here — another id, another version, or a reference
    /// that is not a scenario policy — is `UNSUPPORTED_SCENARIO_FACTORY`.
    pub fn of(ir: &NormalizedStrategyIr) -> Result<ScenarioFactory, FactoryRefusal> {
        let references = &ir.scenario.policy_refs;
        let [reference] = references.as_slice() else {
            return Err(if references.is_empty() {
                FactoryRefusal::NoFactory
            } else {
                FactoryRefusal::AmbiguousFactory {
                    count: references.len(),
                }
            });
        };
        Self::ALL
            .into_iter()
            .find(|factory| {
                reference.kind == PolicyKind::Scenario
                    && reference.id == factory.id()
                    && reference.version == factory.version()
            })
            .ok_or_else(|| FactoryRefusal::UnsupportedFactory {
                pin: reference.pin(),
            })
    }
}

/// One live `STRUCTURE.BREAKOUT` detection of the instrument, as the view
/// holds it (the host passes one only while `breakout_detected` holds).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BreakoutDetection {
    /// `breakout_level`: the level the detector stamps as the breakout
    /// reference (`stock_data::structure::breakout` `Detection`). A rectangle's
    /// box top has been cleared by the completed D1 close (`> top × 1.005`);
    /// a 52-week high need not have been — a momentum close may still sit up
    /// to 1 % under it (`close >= 0.99 × high`, legacy `momentum.py:99`).
    /// Acceptance above the level is not this field's claim: Family v0's
    /// primary-timeframe close check makes it (`super::classify_family_v0`).
    pub breakout_level: Price,
    /// `base_low`: the detector's own base floor — the rectangle's box
    /// bottom; the 52-week detector stamps none (legacy
    /// `breakout_volume.py:136-138`). Provenance only: the stop floor is the
    /// support zone's.
    pub base_low: Option<Price>,
    /// `breakout_detector` code (`MOMENTUM_52W` | `RECTANGLE`), verbatim.
    pub detector: String,
}

/// The support zone below the entry: the key-level kernel's base-low
/// resolution, made by the host at this factory's entry.
#[derive(Clone, Debug, PartialEq)]
pub struct SupportZone {
    /// The price the resolution was made at. It must be this factory's entry
    /// ([`trigger_level`]); anything else is `ZONE_ANCHOR_MISMATCH`.
    pub anchor: Price,
    /// `stock_data::structure::key_levels::resolve_base_low` over the
    /// instrument's key levels at `anchor`, with this factory's ATR and
    /// [`BASE_MAX_ATR`]: the nearest support zone below the anchor and whether
    /// it holds as the base. Its verdict is taken as it is (module doc); a
    /// verdict the kernel cannot give is `SUPPORT_ZONE_INCONSISTENT`.
    pub resolution: BaseLowResolution,
}

/// Everything [`swing_v1`] reads besides the IR, the candidate and the
/// calendar.
#[derive(Clone, Debug, PartialEq)]
pub struct SwingInputs {
    /// The instrument's market; its tick grid and calendar zone.
    pub market: MarketId,
    /// Close of the latest completed bar the host decides on.
    pub last_price: Price,
    /// The live detection the candidate was discovered from.
    pub breakout: BreakoutDetection,
    /// The support zone below the entry.
    pub support_zone: SupportZone,
    /// `FEATURE.atr_14` (D1) as the statistic, on the prices' scale.
    pub atr_14: AtrValue,
}

/// Everything [`setup_scenario`] reads besides the IR, the candidate and the
/// calendar (`plan/impl/STR-31-setups.md` §2-1): the candidate's live
/// `STRUCTURE.SETUPS` pair as published, and the market facts the gates read.
#[derive(Clone, Debug, PartialEq)]
pub struct SetupInputs {
    /// The instrument's market; its tick grid and calendar zone.
    pub market: MarketId,
    /// Close of the latest completed trigger-timeframe bar, on the lane's
    /// price scale.
    pub last_price: Price,
    /// The pair's entry line `E` as published (`<id>__entry`), before tick
    /// rounding: on the lane's price basis, at the fact's own scale (at most
    /// six decimals).
    pub entry: Price,
    /// The pair's invalidation line `X` as published (`<id>__invalidation`),
    /// before tick rounding, as [`SetupInputs::entry`].
    pub invalidation: Price,
    /// `<id>__detected_at_ns`: the end of the session whose completed D1 bar
    /// the pair was judged on. [`setup_scenario`] requires the candidate's
    /// own detection (its creation's `occurred_at_ns`).
    pub detected_at_ns: i64,
    /// The pair's entry timing; it decides how `E` meets the tick grid.
    pub timing: Timing,
    /// `FEATURE.atr_14` (D1) as the statistic, on the lane's price scale —
    /// the scale `E`, `X` and `H` are written on.
    pub atr_14: AtrValue,
}

/// Where the stop's structural floor came from (legacy `FLOOR_SOURCE_*`,
/// `trade_plan.py:173-177`): the kernel's base-low verdict
/// (`BaseLowProvenance`), or a setup pair's own invalidation line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FloorSource {
    /// The support zone's low, within [`BASE_MAX_ATR`] of the entry.
    BaseLow,
    /// No support zone below the entry: the breakout level.
    BaseLowAbsent,
    /// The support zone lies deeper than [`BASE_MAX_ATR`]: the breakout level.
    BaseLowTooDeep,
    /// `SETUP_SCENARIO_FACTORY_V1`: the setup pair's published invalidation
    /// line `X`, on the tick grid — no zone is resolved.
    SetupInvalidation,
}

impl FloorSource {
    /// Legacy provenance spelling (`setup_invalidation` for the setup
    /// factory's, which legacy did not have).
    pub const fn code(self) -> &'static str {
        match self {
            Self::BaseLow => "base_low",
            Self::BaseLowAbsent => "base_low_absent",
            Self::BaseLowTooDeep => "base_low_too_deep",
            Self::SetupInvalidation => "setup_invalidation",
        }
    }
}

/// How a scenario factory reached its facts, for evidence. The field names are
/// the breakout factories'; the setup factory fills each with its own
/// counterpart (module doc, `SETUP_SCENARIO_FACTORY_V1`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SwingProvenance {
    /// The factory that produced the facts.
    pub factory: ScenarioFactory,
    /// The detection's `breakout_level`, before tick rounding; setup: the
    /// pair's published entry line `E`, before tick rounding.
    pub breakout_level: Price,
    /// The detection's `breakout_detector`; setup: the pair's fact id
    /// (`a2_box_breakout_t2`).
    pub breakout_detector: String,
    /// The detection's `base_low`; the 52-week detector stamps none. Setup:
    /// the pair's published invalidation line `X`, before tick rounding.
    pub detector_base_low: Option<Price>,
    /// The structural floor the stop hangs from — the level a later
    /// `structure_break` evaluation reads.
    pub floor: Price,
    /// Why that floor.
    pub floor_source: FloorSource,
    /// The sources of the zone the resolution measured (`LevelSource::name`,
    /// `+`-joined, in the zone's order), found or too deep; empty when no zone
    /// lies below the entry, and for a setup (no zone is resolved).
    pub support_zone: String,
    /// Whether the [`MIN_STOP_ATR`] floor moved the stop on the price grid.
    pub atr_floor_widened: bool,
    /// V2 and setup: the distance `X − H` on the price grid
    /// (`hard_stop_cushion_atr` × ATR, rounded up, then `H` down onto the tick
    /// grid); `None` for V1.
    pub hard_stop_cushion: Option<Price>,
}

/// A candidate's coordinate facts and how they were reached.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SwingScenario {
    /// The input of [`super::on_candidate_ready`].
    pub facts: ScenarioFacts,
    /// Evidence.
    pub provenance: SwingProvenance,
}

/// Why no scenario facts were produced (codes in the module doc).
#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum FactoryRefusal {
    /// The IR pins no scenario factory.
    #[error("the package pins no scenario factory")]
    NoFactory,
    /// The IR pins several; one decides the coordinates.
    #[error("the package pins {count} scenario factories; exactly one decides the coordinates")]
    AmbiguousFactory { count: usize },
    /// The pin has no producer in this crate.
    #[error("scenario factory {pin} has no producer")]
    UnsupportedFactory { pin: String },
    /// A coordinate label the factory has no rule for; `None` = the package
    /// declares the coordinate absent (`NONE`).
    #[error("the scenario factory has no rule for coordinate {coordinate} = {}", .label.as_deref().unwrap_or("NONE"))]
    UnsupportedLabel {
        coordinate: &'static str,
        label: Option<String>,
    },
    /// The calendar is another market's.
    #[error("the {calendar} calendar cannot count {instrument} trading days")]
    CalendarMarketMismatch {
        instrument: MarketId,
        calendar: MarketId,
    },
    /// An input off the breakout level's grid.
    #[error("{field} is on scale {found}, the breakout level on scale {expected}")]
    MixedScale {
        field: &'static str,
        expected: u8,
        found: u8,
    },
    /// A price input that must be positive is not.
    #[error("{field} must be a positive price")]
    NotPositive { field: &'static str },
    /// The breakout level rounds to no positive tick.
    #[error("the breakout level {breakout_level:?} rounds to no positive tick")]
    DegenerateEntry { breakout_level: Price },
    /// The last price is more than [`STALE_BREAKOUT_PERCENT`] above the entry.
    #[error("stale breakout: the last price {last:?} is more than 10 % above the entry {entry:?}")]
    StaleBreakout { last: Price, entry: Price },
    /// The entry lies beyond the reach horizon below the last price
    /// ([`entry_unreachable`]).
    #[error("the entry {entry:?} lies beyond the reach horizon below the last price {last:?}")]
    EntryUnreachable { last: Price, entry: Price },
    /// The support zone was selected at another price than the entry.
    #[error("the support zone was selected at {anchor:?}, not at the entry {entry:?}")]
    ZoneAnchorMismatch { anchor: Price, entry: Price },
    /// The base-low resolution is not one the kernel gives at the entry.
    #[error("inconsistent base-low resolution: {reason}")]
    SupportZoneInconsistent { reason: &'static str },
    /// V2: no base zone below the entry, or only one deeper than
    /// [`BASE_MAX_ATR`]: no structure to invalidate on.
    #[error("no invalidation structure: {reason}")]
    NoInvalidationStructure { reason: &'static str },
    /// V2: the package declares no hard-stop cushion (`SWING_PM_V3`).
    #[error("the package declares no hard_stop_cushion_atr")]
    NoHardStopCushion,
    /// The stop is not strictly between zero and the entry.
    #[error("degenerate stop: {reason}")]
    DegenerateStop { reason: &'static str },
    /// Setup: the candidate's pair is not the one the inputs carry, or cannot
    /// be read (module doc, step "pair"). The host raises it as well for a
    /// pair whose facts are absent or unreadable — the factory's inputs cannot
    /// say "absent".
    #[error("the setup pair is not live: {reason}")]
    SetupNotLive { reason: &'static str },
    /// Setup: `(E − H) × 10⁶ > cap × E` — the hard stop lies further under
    /// the entry than the package's `stop_width_cap_pct` allows.
    #[error(
        "stop too wide: the entry {entry:?} lies more than {cap_ppm} ppm of it above the hard stop {hard_stop:?}"
    )]
    StopTooWide {
        entry: Price,
        hard_stop: Price,
        cap_ppm: u32,
    },
    /// V2 under the weekly stop rule (FIX-1025 H1): `E − H` is wider than 1.5 W1 ATR (`bound`) —
    /// "위험 대비 자리 아님", no entry.
    #[error(
        "stop beyond the weekly range: the entry {entry:?} lies more than {bound:?} (1.5 W1 ATR) above the hard stop {hard_stop:?}"
    )]
    StopBeyondWeeklyRange {
        entry: Price,
        hard_stop: Price,
        bound: Price,
    },
    /// The calendar does not know every day up to the target trading day.
    #[error(
        "the calendar does not know every day up to the 5th trading day after the creation at {created_at_ns}"
    )]
    CalendarUnknown { created_at_ns: i64 },
    /// V2: the input's source is not the one the playbook reads (a momentum
    /// anchor on a setup package, a setup pair on a `PB-MOM` scenario, a
    /// non-breakout pair after a breakout).
    #[error("the factory V2 input does not fit: {reason}")]
    V2SourceMismatch { reason: &'static str },
    /// V2: the pair's playbook has no V2 variant (`PB-EVT` keeps V1).
    #[error("playbook {playbook} has no SETUP_SCENARIO_FACTORY_V2 variant")]
    UnsupportedPlaybook { playbook: &'static str },
    /// V2 `PB-MOM`: the anchor was observed at or after its session's close.
    #[error("the momentum anchor observed at {observed_at_ns} is past its session")]
    MomAnchorStale { observed_at_ns: i64 },
    /// A `stock-data` kernel refused.
    #[error("kernel refused: {0}")]
    Kernel(#[from] KernelError),
}

impl FactoryRefusal {
    /// Stable diagnostic code, one per variant.
    pub const fn code(&self) -> &'static str {
        match self {
            Self::NoFactory => "NO_SCENARIO_FACTORY",
            Self::AmbiguousFactory { .. } => "AMBIGUOUS_SCENARIO_FACTORY",
            Self::UnsupportedFactory { .. } => "UNSUPPORTED_SCENARIO_FACTORY",
            Self::UnsupportedLabel { .. } => "UNSUPPORTED_LABEL",
            Self::CalendarMarketMismatch { .. } => "CALENDAR_MARKET_MISMATCH",
            Self::MixedScale { .. } => "MIXED_SCALE",
            Self::NotPositive { .. } => "NOT_POSITIVE",
            Self::DegenerateEntry { .. } => "DEGENERATE_ENTRY",
            Self::StaleBreakout { .. } => "STALE_BREAKOUT",
            Self::EntryUnreachable { .. } => "ENTRY_UNREACHABLE",
            Self::ZoneAnchorMismatch { .. } => "ZONE_ANCHOR_MISMATCH",
            Self::SupportZoneInconsistent { .. } => "SUPPORT_ZONE_INCONSISTENT",
            Self::NoInvalidationStructure { .. } => "NO_INVALIDATION_STRUCTURE",
            Self::NoHardStopCushion => "NO_HARD_STOP_CUSHION",
            Self::DegenerateStop { .. } => "DEGENERATE_STOP",
            Self::SetupNotLive { .. } => "SETUP_NOT_LIVE",
            Self::StopTooWide { .. } => "STOP_TOO_WIDE",
            Self::StopBeyondWeeklyRange { .. } => "SCENARIO_STOP_BEYOND_WEEKLY_RANGE",
            Self::CalendarUnknown { .. } => "CALENDAR_UNKNOWN",
            Self::V2SourceMismatch { .. } => "V2_SOURCE_MISMATCH",
            Self::UnsupportedPlaybook { .. } => "UNSUPPORTED_PLAYBOOK",
            Self::MomAnchorStale { .. } => "MOM_ANCHOR_STALE",
            Self::Kernel(_) => "KERNEL_REFUSED",
        }
    }
}

/// The entry `trigger_level`: `breakout_level` on `market`'s tick grid,
/// nearest. The host selects the support zone at this price ([`SupportZone`]).
pub fn trigger_level(market: MarketId, breakout_level: Price) -> Result<Price, FactoryRefusal> {
    positive("breakout_level", breakout_level)?;
    let entry = round_to_market_tick(market, breakout_level, RoundMode::Nearest)?;
    if entry.raw() <= 0 {
        return Err(FactoryRefusal::DegenerateEntry { breakout_level });
    }
    Ok(entry)
}

/// The scenario id of `candidate`'s scenario: `SCN:` and the candidate id — one
/// logical opportunity per candidate, stable across its revisions.
pub fn scenario_id(candidate: &CandidateId) -> String {
    format!("SCN:{candidate}")
}

/// Whether an entry below the last price lies beyond what the scenario's
/// lifetime can reach (legacy `_entry_unreachable`, `trade_plan.py:898-918`,
/// SH-3.1a): `last − entry > min(REACH_ATR_PER_SESSION × atr ×
/// QUEUE_TTL_TRADING_DAYS, REACH_MAX_PERCENT_OF_PRICE % of last)`. An entry at
/// or above the last price is never unreachable — that side is the stale
/// gate's.
///
/// Exact on the price grid (module doc, "Arithmetic"): the cap as integers,
/// `gap × 100 > last × REACH_MAX_PERCENT_OF_PRICE`; the ATR horizon floored
/// onto the grid. Legacy skips the gate when the price or the ATR is missing;
/// here both are inputs, a non-positive price is
/// [`KernelError::InvalidParameter`], and inputs off one scale are
/// [`KernelError::MixedScale`].
pub fn entry_unreachable(last: Price, entry: Price, atr: AtrValue) -> Result<bool, KernelError> {
    for scale in [last.scale(), atr.price_scale()] {
        if scale != entry.scale() {
            return Err(KernelError::MixedScale {
                left: entry.scale(),
                right: scale,
            });
        }
    }
    for (name, price) in [("last", last), ("entry", entry)] {
        if price.raw() <= 0 {
            return Err(KernelError::InvalidParameter {
                name,
                reason: format!("must be a positive price, got raw {}", price.raw()),
            });
        }
    }
    let gap = i128::from(last.raw()) - i128::from(entry.raw());
    if gap <= 0 {
        return Ok(false);
    }
    if gap * 100 > i128::from(last.raw()) * i128::from(REACH_MAX_PERCENT_OF_PRICE) {
        return Ok(true);
    }
    // `1.5 × atr × 5`, in legacy's operation order.
    let horizon = REACH_ATR_PER_SESSION * atr.stat() * f64::from(QUEUE_TTL_TRADING_DAYS);
    let horizon = AtrValue::new(horizon, atr.price_scale())?.to_price_delta(RoundMode::Down)?;
    Ok(gap > i128::from(horizon.raw()))
}

/// `SWING_SCENARIO_FACTORY_V1@1.0.0`: the scenario facts of `candidate`
/// (module doc, refusal order included).
///
/// `candidate` supplies the scenario id and the creation instant the expiry
/// counts from — the instant [`super::on_candidate_ready`] measures the expiry
/// against. `calendar` is the instrument market's trading-day calendar.
pub fn swing_v1(
    ir: &NormalizedStrategyIr,
    candidate: &CandidateRecord,
    inputs: &SwingInputs,
    calendar: &dyn MarketCalendar,
) -> Result<SwingScenario, FactoryRefusal> {
    swing_v1_at(
        ir,
        scenario_id(candidate.id()),
        candidate.created().decision_at_ns(),
        inputs,
        calendar,
    )
}

/// [`swing_v1`] for a scenario no candidate record names: the scenario id and
/// the creation instant the expiry counts from are given instead of read off
/// a [`CandidateRecord`]. Same rules, same refusals, in the same order — the
/// one producer, called by the read-only request-time evaluation of the
/// surface (`GET /api/v1/scenario`, `plan/UI.md` §17.1), which holds no
/// candidate and writes nothing.
pub fn swing_v1_at(
    ir: &NormalizedStrategyIr,
    scenario_id: String,
    created_at_ns: i64,
    inputs: &SwingInputs,
    calendar: &dyn MarketCalendar,
) -> Result<SwingScenario, FactoryRefusal> {
    let factory = ScenarioFactory::of(ir)?;
    if factory != ScenarioFactory::SwingV1 {
        return Err(FactoryRefusal::UnsupportedFactory { pin: factory.pin() });
    }
    coordinate_labels(&ir.scenario.coordinates, TRIGGER_LEVEL, BASE_LOW)?;
    let (entry, zone_resolution) = breakout_entry(inputs, calendar)?;
    let (floor, floor_source) = stop_floor(entry, inputs.breakout.breakout_level, zone_resolution)?;
    let (stop, atr_floor_widened) = stop_price(inputs.market, entry, floor, inputs.atr_14)?;
    let expiry_at_ns = queue_expiry(calendar, created_at_ns)?;
    Ok(SwingScenario {
        facts: ScenarioFacts {
            scenario_id,
            entry_price: entry,
            stop_price: Some(stop),
            target_price: None,
            expiry_at_ns,
            structure_floor: Some(floor),
            ladder_legs: Vec::new(),
            anchor_observed_at_ns: None,
            support: None,
        },
        provenance: provenance(
            factory,
            inputs,
            floor,
            floor_source,
            atr_floor_widened,
            None,
        ),
    })
}

/// [`swing_v1`] or [`swing_v2`], whichever the IR's scenario pin names.
pub fn swing_scenario(
    ir: &NormalizedStrategyIr,
    candidate: &CandidateRecord,
    inputs: &SwingInputs,
    calendar: &dyn MarketCalendar,
) -> Result<SwingScenario, FactoryRefusal> {
    swing_scenario_at(
        ir,
        scenario_id(candidate.id()),
        candidate.created().decision_at_ns(),
        inputs,
        calendar,
    )
}

/// [`swing_v1_at`] or [`swing_v2_at`], whichever the IR's scenario pin names.
/// A setup pin reads a setup pair, not a breakout detection
/// ([`setup_scenario`]): `UNSUPPORTED_SCENARIO_FACTORY` here.
pub fn swing_scenario_at(
    ir: &NormalizedStrategyIr,
    scenario_id: String,
    created_at_ns: i64,
    inputs: &SwingInputs,
    calendar: &dyn MarketCalendar,
) -> Result<SwingScenario, FactoryRefusal> {
    match ScenarioFactory::of(ir)? {
        ScenarioFactory::SwingV1 => swing_v1_at(ir, scenario_id, created_at_ns, inputs, calendar),
        ScenarioFactory::SwingV2 => swing_v2_at(ir, scenario_id, created_at_ns, inputs, calendar),
        factory @ (ScenarioFactory::SetupV1 | ScenarioFactory::SetupV2) => {
            Err(FactoryRefusal::UnsupportedFactory { pin: factory.pin() })
        }
    }
}

/// `SWING_SCENARIO_FACTORY_V2@1.0.0` (module doc): the §4-1 invalidation
/// model's facts of `candidate`.
pub fn swing_v2(
    ir: &NormalizedStrategyIr,
    candidate: &CandidateRecord,
    inputs: &SwingInputs,
    calendar: &dyn MarketCalendar,
) -> Result<SwingScenario, FactoryRefusal> {
    swing_v2_at(
        ir,
        scenario_id(candidate.id()),
        candidate.created().decision_at_ns(),
        inputs,
        calendar,
    )
}

/// [`swing_v2`] for a scenario no candidate record names (as [`swing_v1_at`]).
pub fn swing_v2_at(
    ir: &NormalizedStrategyIr,
    scenario_id: String,
    created_at_ns: i64,
    inputs: &SwingInputs,
    calendar: &dyn MarketCalendar,
) -> Result<SwingScenario, FactoryRefusal> {
    let factory = ScenarioFactory::of(ir)?;
    if factory != ScenarioFactory::SwingV2 {
        return Err(FactoryRefusal::UnsupportedFactory { pin: factory.pin() });
    }
    coordinate_labels(
        &ir.scenario.coordinates,
        TRIGGER_LEVEL,
        INVALIDATION_HARD_STOP,
    )?;
    let cushion_ppm = match position_policy_params(ir) {
        Ok(params) => params
            .invalidation_model()
            .map(|v3| v3.hard_stop_cushion_atr_ppm())
            .ok_or(FactoryRefusal::NoHardStopCushion)?,
        Err(_) => return Err(FactoryRefusal::NoHardStopCushion),
    };
    let (entry, resolution) = breakout_entry(inputs, calendar)?;
    let x = invalidation_line(entry, resolution)?;
    let (stop, cushion) = hard_stop(inputs.market, x, inputs.atr_14, cushion_ppm)?;
    let expiry_at_ns = queue_expiry(calendar, created_at_ns)?;
    Ok(SwingScenario {
        facts: ScenarioFacts {
            scenario_id,
            entry_price: entry,
            stop_price: Some(stop),
            target_price: None,
            expiry_at_ns,
            structure_floor: Some(x),
            ladder_legs: Vec::new(),
            anchor_observed_at_ns: None,
            support: None,
        },
        provenance: provenance(
            factory,
            inputs,
            x,
            FloorSource::BaseLow,
            false,
            Some(cushion),
        ),
    })
}

/// `SETUP_SCENARIO_FACTORY_V1@1.0.0` (module doc): the scenario facts of the
/// setup candidate `candidate`, from its live pair.
///
/// `candidate` supplies the pair (its structural scope), the detection the
/// inputs must be (its creation's `occurred_at_ns`), the scenario id, and the
/// creation instant the expiry counts from. The host decides a newer live
/// detection (the candidate is superseded) and an older one (the candidate
/// waits) before it calls, as for a breakout; any other mismatch is
/// `SETUP_NOT_LIVE`.
pub fn setup_scenario(
    ir: &NormalizedStrategyIr,
    candidate: &CandidateRecord,
    inputs: &SetupInputs,
    calendar: &dyn MarketCalendar,
) -> Result<SwingScenario, FactoryRefusal> {
    let id = candidate.id();
    let created = candidate.created();
    setup_facts(
        ir,
        id.structural_scope(),
        scenario_id(id),
        created.decision_at_ns(),
        Some(created.occurred_at_ns()),
        inputs,
        calendar,
    )
}

/// [`setup_scenario`] for a scenario no candidate record names (as
/// [`swing_v1_at`]): the candidate's structural scope, the scenario id and the
/// creation instant are given. Without a record there is no detection to hold
/// the inputs to; every other rule and refusal is [`setup_scenario`]'s.
pub fn setup_scenario_at(
    ir: &NormalizedStrategyIr,
    structural_scope: &str,
    scenario_id: String,
    created_at_ns: i64,
    inputs: &SetupInputs,
    calendar: &dyn MarketCalendar,
) -> Result<SwingScenario, FactoryRefusal> {
    setup_facts(
        ir,
        structural_scope,
        scenario_id,
        created_at_ns,
        None,
        inputs,
        calendar,
    )
}

/// The setup factory's steps (module doc), in its refusal order. `detection`
/// = the candidate's detection instant, when a record is at hand.
fn setup_facts(
    ir: &NormalizedStrategyIr,
    structural_scope: &str,
    scenario_id: String,
    created_at_ns: i64,
    detection: Option<i64>,
    inputs: &SetupInputs,
    calendar: &dyn MarketCalendar,
) -> Result<SwingScenario, FactoryRefusal> {
    let factory = ScenarioFactory::of(ir)?;
    if factory != ScenarioFactory::SetupV1 {
        return Err(FactoryRefusal::UnsupportedFactory { pin: factory.pin() });
    }
    coordinate_labels(
        &ir.scenario.coordinates,
        SETUP_ENTRY_LINE,
        INVALIDATION_HARD_STOP,
    )?;
    let Ok(params) = position_policy_params(ir) else {
        return Err(FactoryRefusal::NoHardStopCushion);
    };
    let cushion_ppm = params
        .invalidation_model()
        .map(|model| model.hard_stop_cushion_atr_ppm())
        .ok_or(FactoryRefusal::NoHardStopCushion)?;
    if calendar.market() != inputs.market {
        return Err(FactoryRefusal::CalendarMarketMismatch {
            instrument: inputs.market,
            calendar: calendar.market(),
        });
    }
    let (setup, timing) = live_pair(ir, structural_scope, detection, inputs)?;
    // Step 5's cap is the pair's: its ladder profile's in this market, else the
    // package's (`plan/impl/STR-31-setups.md` v1.15 §3).
    let cap_ppm = params
        .stop_width_cap_ppm_for(setup, timing, inputs.market)
        .ok_or(FactoryRefusal::NoHardStopCushion)?;
    let lane = inputs.atr_14.price_scale();
    if inputs.last_price.scale() != lane {
        return Err(FactoryRefusal::MixedScale {
            field: "last_price",
            expected: lane,
            found: inputs.last_price.scale(),
        });
    }
    positive("last_price", inputs.last_price)?;
    // E: up to the line a buy-stop or a close has to reach; down for T4's
    // resting limit, which never pays above its line.
    let entry_mode = if timing == Timing::LimitAtLine {
        RoundMode::Down
    } else {
        RoundMode::Up
    };
    let entry = on_lane_tick(inputs.market, inputs.entry, entry_mode, lane, "entry")?;
    if entry.raw() <= 0 {
        return Err(FactoryRefusal::DegenerateEntry {
            breakout_level: inputs.entry,
        });
    }
    let x_not_above_zero = FactoryRefusal::NoInvalidationStructure {
        reason: "the invalidation line is not above zero",
    };
    if inputs.invalidation.raw() <= 0 {
        return Err(x_not_above_zero);
    }
    let x = on_lane_tick(
        inputs.market,
        inputs.invalidation,
        RoundMode::Down,
        lane,
        "invalidation",
    )?;
    if x.raw() <= 0 {
        return Err(x_not_above_zero);
    }
    if x.raw() >= entry.raw() {
        return Err(FactoryRefusal::NoInvalidationStructure {
            reason: "the invalidation line is not below the entry",
        });
    }
    let (stop, cushion) = hard_stop(inputs.market, x, inputs.atr_14, cushion_ppm)?;
    // `(E − H) × 10⁶ > cap × E`, the planner's gate 4 (`x_width_refusal`).
    let width = i128::from(entry.raw()) - i128::from(stop.raw());
    if width * i128::from(PPM) > i128::from(cap_ppm) * i128::from(entry.raw()) {
        return Err(FactoryRefusal::StopTooWide {
            entry,
            hard_stop: stop,
            cap_ppm,
        });
    }
    // The stale and reach gates are records (module doc, "gates"): the caller states them.
    let expiry_at_ns = queue_expiry(calendar, created_at_ns)?;
    Ok(SwingScenario {
        facts: ScenarioFacts {
            scenario_id,
            entry_price: entry,
            stop_price: Some(stop),
            target_price: None,
            expiry_at_ns,
            structure_floor: Some(x),
            ladder_legs: Vec::new(),
            anchor_observed_at_ns: None,
            support: None,
        },
        provenance: SwingProvenance {
            factory,
            breakout_level: inputs.entry,
            breakout_detector: fact_id(setup, timing),
            detector_base_low: Some(inputs.invalidation),
            floor: x,
            floor_source: FloorSource::SetupInvalidation,
            support_zone: String::new(),
            atr_floor_widened: false,
            hard_stop_cushion: Some(cushion),
        },
    })
}

/// The candidate's pair, held to the inputs (module doc, step "pair"): a pair
/// of the setup rule the package pins, named by the candidate's structural
/// scope, carried by inputs of its timing and — with a record — of its
/// detection, with a positive entry line.
fn live_pair(
    ir: &NormalizedStrategyIr,
    structural_scope: &str,
    detection: Option<i64>,
    inputs: &SetupInputs,
) -> Result<(&'static str, Timing), FactoryRefusal> {
    let not_live = |reason: &'static str| FactoryRefusal::SetupNotLive { reason };
    let rule = ir
        .discovery
        .policy_ref
        .as_ref()
        .and_then(DiscoveryRule::of)
        .filter(|rule| rule.kind() == DiscoveryKind::Setups)
        .ok_or_else(|| not_live("the package pins no setup discovery rule"))?;
    let (setup, timing) = rule.pair_of_scope(structural_scope).ok_or_else(|| {
        not_live("the candidate's scope is no pair of the package's discovery rule")
    })?;
    if timing != inputs.timing {
        return Err(not_live(
            "the inputs carry another timing than the candidate's pair",
        ));
    }
    if detection.is_some_and(|detected_at_ns| detected_at_ns != inputs.detected_at_ns) {
        return Err(not_live(
            "the inputs carry another detection than the candidate's",
        ));
    }
    if inputs.entry.raw() <= 0 {
        return Err(not_live("the pair's entry line is not a positive price"));
    }
    Ok((setup, timing))
}

/// `price` on `market`'s tick grid by `mode`, written on the lane's scale
/// (module doc, steps `E` and `X`): raised to a scale that holds both its own
/// digits and the lane's, rounded there, then lowered to the lane's scale.
/// Lowering is exact when the tick is a whole number of the lane's units; a
/// lane too coarse for the tick is `MIXED_SCALE`, never a second rounding.
fn on_lane_tick(
    market: MarketId,
    price: Price,
    mode: RoundMode,
    lane: u8,
    field: &'static str,
) -> Result<Price, FactoryRefusal> {
    let work = price.scale().max(lane);
    let raised = price.normalize_to(work).map_err(KernelError::from)?;
    let rounded = round_to_market_tick(market, raised, mode)?;
    rounded
        .normalize_to(lane)
        .map_err(|_| FactoryRefusal::MixedScale {
            field,
            expected: lane,
            found: work,
        })
}

/// The evidence both swing factories record.
fn provenance(
    factory: ScenarioFactory,
    inputs: &SwingInputs,
    floor: Price,
    floor_source: FloorSource,
    atr_floor_widened: bool,
    hard_stop_cushion: Option<Price>,
) -> SwingProvenance {
    let breakout = &inputs.breakout;
    SwingProvenance {
        factory,
        breakout_level: breakout.breakout_level,
        breakout_detector: breakout.detector.clone(),
        detector_base_low: breakout.base_low,
        floor,
        floor_source,
        support_zone: inputs.support_zone.resolution.zone.as_ref().map_or_else(
            String::new,
            |measured| {
                measured
                    .sources
                    .iter()
                    .map(|source| source.name())
                    .collect::<Vec<_>>()
                    .join("+")
            },
        ),
        atr_floor_widened,
        hard_stop_cushion,
    }
}

/// The steps both swing factories share, in the refusal order of the module
/// doc: the calendar, the scales, the entry, the stale and reach gates and the
/// zone's anchor. Returns the entry and the base-low resolution.
fn breakout_entry<'i>(
    inputs: &'i SwingInputs,
    calendar: &dyn MarketCalendar,
) -> Result<(Price, &'i BaseLowResolution), FactoryRefusal> {
    if calendar.market() != inputs.market {
        return Err(FactoryRefusal::CalendarMarketMismatch {
            instrument: inputs.market,
            calendar: calendar.market(),
        });
    }
    let breakout = &inputs.breakout;
    let zone = &inputs.support_zone;
    let measured = zone.resolution.zone.as_ref();
    let scale = breakout.breakout_level.scale();
    for (field, found) in [
        ("last_price", Some(inputs.last_price.scale())),
        ("base_low", breakout.base_low.map(Fixed::scale)),
        ("support_zone.anchor", Some(zone.anchor.scale())),
        (
            "support_zone.low",
            measured.map(|measured| measured.lo.scale()),
        ),
        ("atr_14", Some(inputs.atr_14.price_scale())),
    ] {
        if let Some(found) = found
            && found != scale
        {
            return Err(FactoryRefusal::MixedScale {
                field,
                expected: scale,
                found,
            });
        }
    }
    positive("last_price", inputs.last_price)?;
    let entry = trigger_level(inputs.market, breakout.breakout_level)?;
    if breakout_is_stale(inputs.last_price, entry)? {
        return Err(FactoryRefusal::StaleBreakout {
            last: inputs.last_price,
            entry,
        });
    }
    if entry_unreachable(inputs.last_price, entry, inputs.atr_14)? {
        return Err(FactoryRefusal::EntryUnreachable {
            last: inputs.last_price,
            entry,
        });
    }
    if zone.anchor != entry {
        return Err(FactoryRefusal::ZoneAnchorMismatch {
            anchor: zone.anchor,
            entry,
        });
    }
    Ok((entry, &zone.resolution))
}

/// V2's `X` (module doc): the found base zone's low, strictly between zero and
/// the entry. No zone, or only a too-deep one, is no structure; a verdict the
/// kernel cannot give is refused as V1 refuses it.
fn invalidation_line(
    entry: Price,
    resolution: &BaseLowResolution,
) -> Result<Price, FactoryRefusal> {
    let inconsistent = |reason| FactoryRefusal::SupportZoneInconsistent { reason };
    let measured = resolution
        .zone
        .as_ref()
        .map(|zone| (zone.lo, zone.lo.raw() > 0 && zone.lo.raw() < entry.raw()));
    match (resolution.provenance, measured) {
        (BaseLowProvenance::Found, Some((low, true))) => Ok(low),
        (BaseLowProvenance::TooDeep, Some((_, true))) => {
            Err(FactoryRefusal::NoInvalidationStructure {
                reason: FloorSource::BaseLowTooDeep.code(),
            })
        }
        (BaseLowProvenance::Absent, None) => Err(FactoryRefusal::NoInvalidationStructure {
            reason: FloorSource::BaseLowAbsent.code(),
        }),
        (BaseLowProvenance::Found | BaseLowProvenance::TooDeep, None) => {
            Err(inconsistent("a found or too-deep verdict carries no zone"))
        }
        (BaseLowProvenance::Found | BaseLowProvenance::TooDeep, Some((_, false))) => Err(
            inconsistent("the measured zone's low is not strictly between zero and the entry"),
        ),
        (BaseLowProvenance::Absent, Some(_)) => {
            Err(inconsistent("an absent verdict carries a zone"))
        }
        (BaseLowProvenance::NoInput, _) => Err(inconsistent(
            "the resolution measured nothing (no anchor or no ATR)",
        )),
    }
}

/// V2's `H = X − cushion × ATR`: the delta rounded up onto the price grid,
/// `H` down onto the tick grid — both roundings put `H` lower, never higher.
/// Returns `H` and `X − H`.
fn hard_stop(
    market: MarketId,
    x: Price,
    atr: AtrValue,
    cushion_ppm: u32,
) -> Result<(Price, Price), FactoryRefusal> {
    let cushion = f64::from(cushion_ppm) / f64::from(PPM);
    let delta =
        AtrValue::new(cushion * atr.stat(), atr.price_scale())?.to_price_delta(RoundMode::Up)?;
    let not_above_zero = FactoryRefusal::DegenerateStop {
        reason: "the hard stop is not above zero",
    };
    let raw = x
        .raw()
        .checked_sub(delta.raw())
        .ok_or(not_above_zero.clone())?;
    if raw <= 0 {
        return Err(not_above_zero);
    }
    let unrounded = Fixed::new(raw, x.scale()).map_err(KernelError::from)?;
    let stop = round_to_market_tick(market, unrounded, RoundMode::Down)?;
    if stop.raw() <= 0 {
        return Err(not_above_zero);
    }
    if stop.raw() >= x.raw() {
        return Err(FactoryRefusal::DegenerateStop {
            reason: "the hard stop is not below the invalidation line",
        });
    }
    let cushion = Fixed::new(x.raw() - stop.raw(), x.scale()).map_err(KernelError::from)?;
    Ok((stop, cushion))
}

/// The labels the factories have rules for, checked in coordinate order;
/// `entry` and `stop` = the factory's entry and stop labels.
fn coordinate_labels(
    coordinates: &NormalizedCoordinates,
    entry: &str,
    stop: &str,
) -> Result<(), FactoryRefusal> {
    let rules: [(&'static str, Option<&str>, Option<&str>); 4] = [
        ("entry", Some(coordinates.entry.as_str()), Some(entry)),
        ("stop", coordinates.stop.as_deref(), Some(stop)),
        // A breakout or a setup runs on the PM: the factory produces no target.
        ("target", coordinates.target.as_deref(), None),
        (
            "expiry",
            Some(coordinates.expiry.as_str()),
            Some(QUEUE_TTL_5_TRADING_DAYS),
        ),
    ];
    for (coordinate, declared, rule) in rules {
        if declared != rule {
            return Err(FactoryRefusal::UnsupportedLabel {
                coordinate,
                label: declared.map(str::to_owned),
            });
        }
    }
    Ok(())
}

fn positive(field: &'static str, price: Price) -> Result<(), FactoryRefusal> {
    if price.raw() <= 0 {
        return Err(FactoryRefusal::NotPositive { field });
    }
    Ok(())
}

/// The structural floor of the `base_low` stop and why: the kernel's
/// resolution at `entry` (legacy `resolve_structure_stop_floor`,
/// `trade_plan.py:225-262`) — the found zone's low, and otherwise the
/// kernel's fallback, the declared stop source: the breakout level
/// (`BaseLowResolution::floor`).
///
/// Only a verdict the kernel gives with an anchor and an ATR is taken: found
/// and too deep carry the zone they measured, whose low lies strictly between
/// zero and the anchor; absent carries none. Anything else — no-input
/// included, since the factory always has both — is refused, never mapped.
fn stop_floor(
    entry: Price,
    breakout_level: Price,
    resolution: &BaseLowResolution,
) -> Result<(Price, FloorSource), FactoryRefusal> {
    let inconsistent = |reason| FactoryRefusal::SupportZoneInconsistent { reason };
    let measured = resolution
        .zone
        .as_ref()
        .map(|zone| (zone.lo, zone.lo.raw() > 0 && zone.lo.raw() < entry.raw()));
    match (resolution.provenance, measured) {
        (BaseLowProvenance::Found, Some((low, true))) => Ok((low, FloorSource::BaseLow)),
        (BaseLowProvenance::TooDeep, Some((_, true))) => {
            Ok((breakout_level, FloorSource::BaseLowTooDeep))
        }
        (BaseLowProvenance::Absent, None) => Ok((breakout_level, FloorSource::BaseLowAbsent)),
        (BaseLowProvenance::Found | BaseLowProvenance::TooDeep, None) => {
            Err(inconsistent("a found or too-deep verdict carries no zone"))
        }
        (BaseLowProvenance::Found | BaseLowProvenance::TooDeep, Some((_, false))) => Err(
            inconsistent("the measured zone's low is not strictly between zero and the entry"),
        ),
        (BaseLowProvenance::Absent, Some(_)) => {
            Err(inconsistent("an absent verdict carries a zone"))
        }
        (BaseLowProvenance::NoInput, _) => Err(inconsistent(
            "the resolution measured nothing (no anchor or no ATR)",
        )),
    }
}

/// `floor − 0.4 ATR`, widened to `1.0 ATR` below the entry, down to the tick
/// grid; and whether the widening moved it (module doc, "Arithmetic").
fn stop_price(
    market: MarketId,
    entry: Price,
    floor: Price,
    atr: AtrValue,
) -> Result<(Price, bool), FactoryRefusal> {
    let buffer = AtrValue::new(STOP_BUFFER_ATR * atr.stat(), atr.price_scale())?
        .to_price_delta(RoundMode::Up)?;
    // Both are positive, so the difference stays inside `i64`.
    let raw = Fixed::new(floor.raw() - buffer.raw(), floor.scale()).map_err(KernelError::from)?;
    let widened =
        apply_stop_atr_floor(entry, raw, Some(atr.stat()), MIN_STOP_ATR, RoundMode::Down)?;
    let not_above_zero = FactoryRefusal::DegenerateStop {
        reason: "the stop is not above zero",
    };
    if widened.stop_price().raw() <= 0 {
        return Err(not_above_zero);
    }
    let stop = round_to_market_tick(market, widened.stop_price(), RoundMode::Down)?;
    if stop.raw() <= 0 {
        return Err(not_above_zero);
    }
    if stop.raw() >= entry.raw() {
        return Err(FactoryRefusal::DegenerateStop {
            reason: "the stop is not below the entry",
        });
    }
    Ok((stop, widened.floored()))
}

/// The instant [`QUEUE_TTL_TRADING_DAYS`] trading days after `created_at_ns`,
/// at its local time of day in the calendar's zone (module doc,
/// "Arithmetic").
fn queue_expiry(calendar: &dyn MarketCalendar, created_at_ns: i64) -> Result<i64, FactoryRefusal> {
    let zone = market_tz(calendar.market());
    let created = local_datetime(created_at_ns, zone);
    let target = add_trading_days(calendar, created.date_naive(), QUEUE_TTL_TRADING_DAYS)?
        .ok_or(FactoryRefusal::CalendarUnknown { created_at_ns })?;
    // The creation's wall clock, nanoseconds included, on the target date.
    let expiry = target
        .and_time(created.time())
        .and_local_timezone(zone)
        .earliest()
        .ok_or(FactoryRefusal::CalendarUnknown { created_at_ns })?;
    expiry
        .timestamp_nanos_opt()
        .ok_or(FactoryRefusal::Kernel(KernelError::Overflow))
}
