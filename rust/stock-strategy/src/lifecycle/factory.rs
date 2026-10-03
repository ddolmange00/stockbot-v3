//! Scenario-factory label interpreter (`IMP-40` §1 `ScenarioFactory`): the
//! rule that turns a package's coordinate **labels** into the prices and the
//! instant [`super::on_candidate_ready`] builds a scenario from.
//!
//! [`super::on_candidate_ready`] never reads a label — every coordinate
//! arrives as a [`ScenarioFacts`] field. This module is where a label becomes a
//! fact. The factory is chosen by the IR's scenario policy pin
//! (`scenario.policy_refs[]`, [`ScenarioFactory::of`]), never by strategy id
//! (`IMP-30` 금지: strategy별 if/else), and one factory has a producer:
//!
//! | pin | labels it reads | producer |
//! |---|---|---|
//! | `SWING_SCENARIO_FACTORY_V1@1.0.0` | entry `trigger_level` · stop `base_low` · target `NONE` · expiry `queue_ttl_5_trading_days` | [`swing_v1`] |
//!
//! Any other pin (`ACC_SCENARIO_FACTORY_V1` is Tier B: its review schedule is
//! unbuilt) and any label the factory has no rule for are refused, never
//! approximated.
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
//! # Refusals
//!
//! In this order — a kernel refusal surfaces from the step that called the
//! kernel; [`FactoryRefusal::code`] is stable:
//!
//! | code | when |
//! |---|---|
//! | `NO_SCENARIO_FACTORY` | the IR pins no scenario factory |
//! | `AMBIGUOUS_SCENARIO_FACTORY` | the IR pins more than one |
//! | `UNSUPPORTED_SCENARIO_FACTORY` | the pin has no producer here (another id, or another version) |
//! | `UNSUPPORTED_LABEL` | a coordinate label the factory has no rule for (entry, stop, target, expiry, in that order) |
//! | `CALENDAR_MARKET_MISMATCH` | the calendar is another market's |
//! | `MIXED_SCALE` | an input off the breakout level's grid |
//! | `NOT_POSITIVE` | a non-positive last price or breakout level |
//! | `DEGENERATE_ENTRY` | the breakout level rounds to no positive tick |
//! | `STALE_BREAKOUT` | the stale gate |
//! | `ENTRY_UNREACHABLE` | the reach gate |
//! | `ZONE_ANCHOR_MISMATCH` | the support zone was selected at another price than the entry |
//! | `SUPPORT_ZONE_INCONSISTENT` | a base-low resolution the kernel cannot give at the entry: a found or too-deep verdict without its zone, or with a low not strictly between zero and the entry; an absent verdict with a zone; a verdict that measured nothing (`base_low_no_input` — the factory always has its anchor and ATR) |
//! | `DEGENERATE_STOP` | the stop is not above zero, or not below the entry |
//! | `CALENDAR_UNKNOWN` | an unknown day before the 5th trading day, or an expiry local time the zone does not have on that day |
//! | `KERNEL_REFUSED` | a `stock-data` kernel refused (an ATR whose reach horizon or stop buffer leaves `i64`, …) |

use stock_data::calendar::{MarketCalendar, add_trading_days, local_datetime, market_tz};
use stock_data::error::KernelError;
use stock_data::indicators::AtrValue;
use stock_data::quant::{DEFAULT_STOP_BUFFER_ATR, DEFAULT_STOP_MIN_ATR, apply_stop_atr_floor};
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
use crate::registry::policy::PolicyKind;

/// Coordinate label: the breakout trigger (entry).
pub const TRIGGER_LEVEL: &str = "trigger_level";
/// Coordinate label: the base-low structural stop.
pub const BASE_LOW: &str = "base_low";
/// Coordinate label: the queue lifetime of five trading days (expiry).
pub const QUEUE_TTL_5_TRADING_DAYS: &str = "queue_ttl_5_trading_days";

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
}

impl ScenarioFactory {
    /// Every factory with a producer.
    pub const ALL: [ScenarioFactory; 1] = [ScenarioFactory::SwingV1];

    /// The policy id a package pins.
    pub const fn id(self) -> &'static str {
        match self {
            Self::SwingV1 => "SWING_SCENARIO_FACTORY_V1",
        }
    }

    /// The one version the producer implements.
    pub const fn version(self) -> &'static str {
        match self {
            Self::SwingV1 => "1.0.0",
        }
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

/// Where the stop's structural floor came from (legacy `FLOOR_SOURCE_*`,
/// `trade_plan.py:173-177`): the kernel's base-low verdict
/// (`BaseLowProvenance`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FloorSource {
    /// The support zone's low, within [`BASE_MAX_ATR`] of the entry.
    BaseLow,
    /// No support zone below the entry: the breakout level.
    BaseLowAbsent,
    /// The support zone lies deeper than [`BASE_MAX_ATR`]: the breakout level.
    BaseLowTooDeep,
}

impl FloorSource {
    /// Legacy provenance spelling.
    pub const fn code(self) -> &'static str {
        match self {
            Self::BaseLow => "base_low",
            Self::BaseLowAbsent => "base_low_absent",
            Self::BaseLowTooDeep => "base_low_too_deep",
        }
    }
}

/// How the swing factory reached its facts, for evidence.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SwingProvenance {
    /// The factory that produced the facts.
    pub factory: ScenarioFactory,
    /// The detection's `breakout_level`, before tick rounding.
    pub breakout_level: Price,
    /// The detection's `breakout_detector`.
    pub breakout_detector: String,
    /// The detection's `base_low`; the 52-week detector stamps none.
    pub detector_base_low: Option<Price>,
    /// The structural floor the stop hangs from — the level a later
    /// `structure_break` evaluation reads.
    pub floor: Price,
    /// Why that floor.
    pub floor_source: FloorSource,
    /// The sources of the zone the resolution measured (`LevelSource::name`,
    /// `+`-joined, in the zone's order), found or too deep; empty when no zone
    /// lies below the entry.
    pub support_zone: String,
    /// Whether the [`MIN_STOP_ATR`] floor moved the stop on the price grid.
    pub atr_floor_widened: bool,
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
    /// The stop is not strictly between zero and the entry.
    #[error("degenerate stop: {reason}")]
    DegenerateStop { reason: &'static str },
    /// The calendar does not know every day up to the target trading day.
    #[error(
        "the calendar does not know every day up to the 5th trading day after the creation at {created_at_ns}"
    )]
    CalendarUnknown { created_at_ns: i64 },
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
            Self::DegenerateStop { .. } => "DEGENERATE_STOP",
            Self::CalendarUnknown { .. } => "CALENDAR_UNKNOWN",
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
    swing_labels(&ir.scenario.coordinates)?;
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
    let (floor, floor_source) = stop_floor(entry, breakout.breakout_level, &zone.resolution)?;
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
        },
        provenance: SwingProvenance {
            factory,
            breakout_level: breakout.breakout_level,
            breakout_detector: breakout.detector.clone(),
            detector_base_low: breakout.base_low,
            floor,
            floor_source,
            support_zone: measured.map_or_else(String::new, |measured| {
                measured
                    .sources
                    .iter()
                    .map(|source| source.name())
                    .collect::<Vec<_>>()
                    .join("+")
            }),
            atr_floor_widened,
        },
    })
}

/// The labels the swing factory has rules for, checked in coordinate order.
fn swing_labels(coordinates: &NormalizedCoordinates) -> Result<(), FactoryRefusal> {
    let rules: [(&'static str, Option<&str>, Option<&str>); 4] = [
        (
            "entry",
            Some(coordinates.entry.as_str()),
            Some(TRIGGER_LEVEL),
        ),
        ("stop", coordinates.stop.as_deref(), Some(BASE_LOW)),
        // A breakout runs on the PM trail: the factory produces no target.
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
