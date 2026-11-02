//! `SETUP_SCENARIO_FACTORY_V2@1.0.0` (`plan/impl/STR-32-playbooks.md` §2, §0-1):
//! the playbook scenario of one setup candidate — or of an intraday momentum
//! candidate (`PB-MOM`, STR-32 §3) — with its invalidation line on the nearest
//! structural evidence band and, for a laddered pullback, its legs on evidence
//! bands (`STRUCTURE.CONFLUENCE`, the level engine of STR-32 §1-1).
//!
//! The steps of `SETUP_SCENARIO_FACTORY_V1` hold unless the table says
//! otherwise (pin, labels, cushion, calendar, pair, scale, `E` on the tick
//! grid by timing, `H = X − cushion × ATR`, the width cap of the pair):
//!
//! | step | rule |
//! |---|---|
//! | playbook | the pair's ([`crate::playbook::of_pair`]); a pair after its confirmed breakout ([`SetupStage::AfterBreakout`]) is `PB-BRK-PB`; a [`V2Source::Momentum`] input is `PB-MOM`. `PB-EVT` pairs have no V2 variant (`UNSUPPORTED_PLAYBOOK`) |
//! | pre-breakout entry (2026-10-28, 정민님 "돌파 직전에 사서 돌파하는 걸 봐야지", coordinator decision) | `BRK` (a `PB-BRK` pair before its confirmed breakout): `E` = the pivot less [`PRE_BREAKOUT_OFFSET_ATR_PPM`] of the D1 ATR on the tick grid, down — never under the pair's `X` (up) — a resting limit inside the base (`SCENARIO_PRE_BREAKOUT`, `PB_BRK` on `T4`, the pivot its `from_entry`); every rule below reads that `E`, the breakout structure's floor the pivot. No limit fills before a D1 close over the pivot: the pair moves to `PB-BRK-PB` (no chase) |
//! | `X` by variant | `PULL`, `BRK`: the **band rule** below over the pair's `X` · `BRK-PB`: `(E − 0.5 ATR) × (1 − b)` — the breakout band's low under the buffer · `RET` (2026-10-22): the band rule over the pair's `X` (bands of the scope's timeframe or higher, as `PULL`); no band: the pair's `X` — over the cap recorded, not narrowed (OVERHAUL-1103) — or, when the pair's `X` is not under `E`, `E × (1 − b)` — an M15 close under the level · `REV`: the pair's `X` (the spring or breakdown low) · `MOM`: the anchor's invalidation (the M3 swing low or VWAP − buffer) |
//! | band rule (정민님 2026-10-13 03:2x, SB-44) | of the support bands of `STRUCTURE.CONFLUENCE` that are not `BROKEN` and lie strictly between the pair's `X` and `E` (`lo > X`, `hi < E`), the deepest whose `lo × (1 − b)` gives a hard stop within the pair's width cap: `X = lo × (1 − b)` on the tick grid, down. No band, or none within the cap: the pair's `X` ([`XSource::Setup`]) — the setup geometry, as V1 |
//! | `H` | `X − cushion × ATR` — the D1 ATR, `MOM` the anchor's `stop_atr` |
//! | `H` under the weekly structure (FIX-1025 H1, a package on `SWING_INVALIDATION_LADDER_V2` — [`weekly_stop_rule`]) | `PULL`, `BRK`, `BRK-PB`, `RET`: `X` = the nearest **strong** support band (strength ≥ [`STRONG_SUPPORT_MIN_STRENGTH_MILLI`], a `D1` or `W1` band, not `BROKEN`, its top at or under `E`) under the buffer, the next one down while `E − H` < [`STOP_MIN_DISTANCE_ATR_PPM`] D1 ATR; none: the variant's own `X` above. Then `E − H` over [`STOP_MAX_WEEKLY_ATR_PPM`] W1 ATR is **recorded, not refused** (정민님 2026-11-03; `SCENARIO_STOP_BEYOND_WEEKLY_RANGE` before): [`SwingProvenance::stop_beyond_weekly`]; no weekly ATR is recorded ([`PlaybookScenario::weekly_atr_unknown`]), never a refusal |
//! | `X` room (2026-10-28, 정민님 "손절을 한 칸으로 놔서", lead design item 2) | `PULL`, `BRK`, `BRK-PB`, `RET`, `REV`, after every rule above: `X = min(X, E − ⌈`[`X_MIN_ROOM_ATR_PPM`]` × ATR⌉)` on the tick grid, down — the close-break line (the lot's frozen `entry_structure_lo`) never less than 1 D1 ATR under the entry ([`XSource::AtrRoom`] when it moved; `H = X − cushion` follows). The support scenarios take it on each band's `X` alike |
//! | width | the cap still chooses `X` (the band rule above, the support scenarios below); a final `E − H` above the pair's cap of `E` is **recorded, not refused** (정민님 2026-11-03 "다 권장대로"; `STOP_TOO_WIDE` before): [`SwingProvenance::stop_over_cap`] — `H` stays the protective stop, the planner sizes on the risk budget alone |
//! | stale, reach | **recorded, not refused** (정민님 2026-10-13 03:0x): [`PlaybookScenario::stale_breakout`], [`PlaybookScenario::entry_unreachable`]; the chase cap stops the order |
//! | legs (`PULL`, `RET`; T4 only) | [`pick_legs`] between `X` and `E` (module doc there): strong bands only; then `X` at least 1 D1 ATR under the deepest band leg (2026-10-28 item 3), before the width cap |
//! | expiry | the 5th trading day as V1; `MOM` the anchor's session close |
//!
//! **Support scenarios** (TRADING-PIPELINE §7-3, lead 46 L2, approved 2026-10-13): a pair whose
//! `X` broke on a D1 close before any entry is revised to the next support band under it
//! (`SCENARIO_NEXT_SUPPORT`, [`next_support_v2`]) by [`support_facts`]: of the support bands not
//! `BROKEN` whose top lies strictly under the ceiling (the old `X` and the latest close) and within
//! [`SUPPORT_REACH_ATR_PPM`] D1 ATR under the lower of the latest price and the ceiling
//! (OVERHAUL-1103 O-5: a band further down is a stop or invalidation reference, never an entry),
//! the nearest — then one whose hard stop fits the pair's own cap, then the stronger: `E` = its
//! top (down), `X` = its low × (1 − b) (down), `H = X − cushion × ATR`, traded as `PB-PULL` on
//! `T4` (a limit at `E`, waiting as a pullback: [`crate::playbook::support_wait_label`]),
//! expiring on the queue's 5th trading day from its own instant. On the weekly stop rule (FIX-1025
//! H1, lead 10-25: no path skips it) each band's `X` is the H1 row's under that band's `E` — the
//! band itself counts — and a band whose `E − H` is over 1.5 W1 ATR does not fit; no W1 ATR is
//! recorded as on the row. A band that does not fit is drawn with its flags recorded (정민님
//! 2026-11-03: no refusal). No band within reach: no revision (the scan's invalidation closes the
//! candidate).
//!
//! A breakout keeps its own scenario (OVERHAUL-1103 O-5; 정민님 2026-11-03: a wide stop is
//! recorded and sized by the 1R budget alone): its `E`, `X` and `H`, a stop over the cap recorded
//! (`width` above). The attach no longer turns a breakout-family pair whose `X` lies under its
//! breakout structure into a pullback to a support band (§19 ⑥, `SCENARIO_BREAKOUT_TO_SUPPORT`,
//! 2026-10-13 to 11-03: 017890's 55-day breakout at 16,420 became a limit at 11,150, 32 % under
//! it); the code stays readable on the scenarios written then.
//!
//! `b` = the package's `invalidation_confirm_buffer_bps`. Every price is on
//! the lane's scale (the ATR's) and the market's tick grid.

use stock_data::calendar::MarketCalendar;
use stock_data::error::KernelError;
use stock_data::indicators::AtrValue;
use stock_data::screen::setups::{Timing, fact_id};
use stock_data::structure::breakout::breakout_is_stale;
use stock_domain::market::MarketId;
use stock_domain::numeric::{Fixed, Price, RoundMode};

use super::{
    FactoryRefusal, FloorSource, INVALIDATION_HARD_STOP, SETUP_ENTRY_LINE, ScenarioFactory,
    SetupInputs, SwingProvenance, SwingScenario, coordinate_labels, entry_unreachable, hard_stop,
    live_pair, on_lane_tick, positive, queue_expiry, scenario_id,
};
use crate::ir::NormalizedStrategyIr;
use crate::lifecycle::{CandidateRecord, ScenarioFacts};
use crate::playbook::{Playbook, Variant, of_pair};
use crate::policy_params::{PPM, position_policy_params};
use crate::registry::policy::{DiscoveryKind, DiscoveryRule};

/// Basis points per unit.
const BP: i128 = 10_000;

/// 2026-10-28 (the pre-breakout entry, coordinator decision on 정민님 16:3x): how far under the pivot a
/// `PB-BRK` pair rests its limit, in D1 ATR (1.0 — the replay's m, chosen on the sessions before its
/// evaluation window; `plan/impl/STR-32-playbooks.md` §2-2) [U].
pub const PRE_BREAKOUT_OFFSET_ATR_PPM: u32 = 1_000_000;

/// `BRK-PB`: half the breakout band below the pivot, in ATR (STR-32 §2 "돌파
/// 구간(피벗 ± 0.5 ATR)").
pub const BRK_PB_BAND_ATR_PPM: u32 = 500_000;

/// 정민님 §19 ⑥ (2026-10-13): the width cap of a breakout-family scenario (PB-BRK, PB-BRK-PB,
/// PB-MOM) whose `X` sits inside its breakout structure — at or over the breakout band's low
/// less the cushion (`E − 0.5 ATR − cushion × ATR`): 12 % of `E` [U]. A deeper `X` keeps the
/// package's cap (8 %). Every other playbook keeps the package's.
pub const BREAKOUT_STOP_WIDTH_CAP_PPM: u32 = 120_000;

/// FIX-1025 H1 (정민님 2026-10-25 "손절선이 타이트", APA 10-23): the least band strength (scale 3)
/// of the support `H` sits under — `6 ln 2 ≈ 4.159`, the strength the desk's and the zone
/// machine's "강도 중·대" read (host `manage.rs` `ZONE_TP_MIN_STRENGTH_MILLI`, 정민님 §19 ①) [U].
pub const STRONG_SUPPORT_MIN_STRENGTH_MILLI: i64 = 4_159;

/// FIX-1025 H1: the nearest `E − H` a strong support may give, in D1 ATR — a nearer one is passed
/// for the next one down (1.0 [U]).
pub const STOP_MIN_DISTANCE_ATR_PPM: u32 = 1_000_000;

/// FIX-1025 H1: the widest `E − H`, in W1 ATR — wider is "위험 대비 자리 아님", no entry (1.5 [U]).
pub const STOP_MAX_WEEKLY_ATR_PPM: u32 = 1_500_000;

/// 2026-10-28 (lead design item 2, 정민님 "손절을 한 칸으로 놔서"): the least room between `E` and the
/// close-break line `X`, in D1 ATR (1.0 [U]) — the entry diagnosis of 10-28: the paper breakouts'
/// `X` 0.34–0.73 ATR under the fill, stopped on the day's noise; the replay of the last 60
/// sessions (`plan/impl/STR-32-playbooks.md` §2-2) stopped within two sessions 5.3 % of fills
/// with it against 6.3 % without.
pub const X_MIN_ROOM_ATR_PPM: u32 = 1_000_000;

/// The narrowest gap between two legs, and between a leg and `E`, in D1 ATR
/// (STR-32 §2 `min_leg_gap_atr`; the C3 profile's 0.5, design 15891514 §1:
/// legs closer than this fill together).
pub const MIN_LEG_GAP_ATR_PPM: u32 = 500_000;

/// A level-engine band's state (`STRUCTURE.CONFLUENCE` `*_state`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BandState {
    /// `UNTESTED`.
    Untested,
    /// `TESTED`.
    Tested,
    /// `BROKEN`: closed through on its TF beyond the buffer — never a leg or `X`.
    Broken,
    /// `FLIPPED`: a broken resistance retested as support.
    Flipped,
}

impl BandState {
    /// The fact's code; `None` for another spelling.
    pub fn parse(code: &str) -> Option<BandState> {
        Some(match code {
            "UNTESTED" => BandState::Untested,
            "TESTED" => BandState::Tested,
            "BROKEN" => BandState::Broken,
            "FLIPPED" => BandState::Flipped,
            _ => return None,
        })
    }

    /// The fact's code ([`BandState::parse`]'s inverse).
    pub const fn code(self) -> &'static str {
        match self {
            BandState::Untested => "UNTESTED",
            BandState::Tested => "TESTED",
            BandState::Broken => "BROKEN",
            BandState::Flipped => "FLIPPED",
        }
    }
}

/// One support band of `STRUCTURE.CONFLUENCE` (`sup<k>_*`, af 221b3f23).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LevelBand {
    /// `k` of `sup<k>_*` (1 = nearest under the anchor).
    pub k: u8,
    /// `sup<k>_lo`.
    pub lo: Price,
    /// `sup<k>_hi`.
    pub hi: Price,
    /// `sup<k>_strength`, raw at scale 3 (display and ordering only until the
    /// forward measurement; here: which band of a range is the leg).
    pub strength: i64,
    /// `sup<k>_evidence_n`.
    pub evidence_n: u32,
    /// `sup<k>_state`.
    pub state: BandState,
    /// `sup<k>_tfs` (`W1+D1+H1`).
    pub tfs: String,
}

/// What the level engine states for the instrument at the decision.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LevelInput {
    /// No `STRUCTURE.CONFLUENCE` fact readable — "사실 없음" (STR-32 WP3):
    /// the setup geometry, stamped [`FallbackReason::NoConfluenceFact`].
    Absent,
    /// The fact: its support bands under `conf_anchor`, nearest first. An
    /// empty list is a fact that found no band — "구간 없음".
    Bands(Vec<LevelBand>),
}

/// `PB-MOM`'s entry anchor (02's discovery side, STR-32 §3).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MomEntry {
    /// The first M1 close over the complete five-minute opening range's high.
    OrbHigh,
    /// The M1 close that crossed over the session VWAP holding the prior low.
    VwapReclaim,
}

/// `PB-MOM`'s invalidation anchor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MomStop {
    /// The latest confirmed M3 swing low.
    M3SwingLow,
    /// The session VWAP under the package's buffer.
    VwapBuffer,
}

/// The anchor of a `PB-MOM` candidate, as its trigger bar decided it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MomentumAnchor {
    /// Which entry.
    pub entry_kind: MomEntry,
    /// The entry line (rounded up onto the tick grid here).
    pub entry: Price,
    /// Which invalidation.
    pub stop_kind: MomStop,
    /// `X`, the buffer already applied by the producer (down onto the grid here).
    pub invalidation: Price,
    /// The ATR the cushion is measured in (the package's intraday TF).
    pub stop_atr: AtrValue,
    /// Where `stop_atr` came from: the M3 ATR14, or the D1 ATR when the M3
    /// bars were too few (02, 2026-10-13 — stated, never silent).
    pub atr_source: MomAtrSource,
    /// The trigger bar's completion (PIT).
    pub observed_at_ns: i64,
    /// The session's close: an unfilled `PB-MOM` scenario expires there.
    pub session_close_ns: i64,
}

/// Where a `PB-MOM` anchor's cushion ATR came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MomAtrSource {
    /// The M3 ATR14 (the previous session's M3 bars and today's).
    M3,
    /// Too few M3 bars: the D1 ATR14 (`MOM_ATR_D1_FALLBACK`).
    D1Fallback,
}

impl MomAtrSource {
    /// Stable code.
    pub const fn code(self) -> &'static str {
        match self {
            MomAtrSource::M3 => "M3",
            MomAtrSource::D1Fallback => "MOM_ATR_D1_FALLBACK",
        }
    }
}

/// A setup pair's stage: its first playbook, or `PB-BRK-PB` once the D1 close
/// confirmed its breakout (the scan's decision).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SetupStage {
    /// The pair's own playbook.
    First,
    /// A `PB-BRK` pair after a D1 close over its pivot.
    AfterBreakout,
}

/// Where the scenario's lines come from.
#[derive(Clone, Debug, PartialEq)]
pub enum V2Source {
    /// A live `STRUCTURE.SETUPS` pair, as V1 reads it.
    Setup {
        /// The pair's published `E`, before rounding.
        entry: Price,
        /// The pair's published `X`, before rounding.
        invalidation: Price,
        /// `<id>__detected_at_ns`.
        detected_at_ns: i64,
        /// The pair's timing.
        timing: Timing,
        /// The pair's stage.
        stage: SetupStage,
    },
    /// A `PB-MOM` candidate's anchor.
    Momentum(MomentumAnchor),
}

/// Everything [`setup_scenario_v2`] reads besides the IR, the candidate and
/// the calendar.
#[derive(Clone, Debug, PartialEq)]
pub struct V2Inputs {
    /// The instrument's market.
    pub market: MarketId,
    /// The latest completed price-TF close, on the lane's scale.
    pub last_price: Price,
    /// D1 ATR14 on the lane's scale.
    pub atr_14: AtrValue,
    /// FIX-1025 H1: W1 ATR14 on the lane's scale over the weeks completed before the decision's
    /// week; `None` = not known (too few weeks, or not read: a package off the weekly stop rule).
    pub atr_w1: Option<AtrValue>,
    /// The lines' source.
    pub source: V2Source,
    /// The level engine's bands.
    pub levels: LevelInput,
}

/// Where `X` came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum XSource {
    /// The pair's own `X` (no band, or none within the cap; `REV` always).
    Setup,
    /// The support band `sup<k>` under the buffer.
    Band { k: u8 },
    /// `RET`: the level under the buffer.
    Level,
    /// `BRK-PB`: the breakout band's low under the buffer.
    BreakoutBand,
    /// `MOM`: the anchor's invalidation.
    Momentum(MomStop),
    /// The room rule moved `X` down to `E − 1 D1 ATR` ([`X_MIN_ROOM_ATR_PPM`]); `from` is the
    /// source of the line it moved.
    AtrRoom {
        /// What `X` was before the room rule.
        from: &'static str,
    },
}

impl XSource {
    /// Stable code, the provenance's and decision rows' spelling.
    pub fn code(self) -> String {
        match self {
            XSource::Setup => "SETUP".to_owned(),
            XSource::Band { k } => format!("BAND_SUP{k}"),
            XSource::Level => "LEVEL".to_owned(),
            XSource::BreakoutBand => "BREAKOUT_BAND".to_owned(),
            XSource::Momentum(MomStop::M3SwingLow) => "MOM_M3_SWING_LOW".to_owned(),
            XSource::Momentum(MomStop::VwapBuffer) => "MOM_VWAP_BUFFER".to_owned(),
            XSource::AtrRoom { from } => format!("ATR_ROOM_FROM_{from}"),
        }
    }
}

/// Why a laddered pullback's legs are the setup geometry (`ladder_levels_fallback`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FallbackReason {
    /// No `STRUCTURE.CONFLUENCE` fact — "사실 없음".
    NoConfluenceFact,
    /// The fact holds no usable band between `X` and `E` — "구간 없음".
    NoBandInRange,
}

impl FallbackReason {
    /// Stable code.
    pub const fn code(self) -> &'static str {
        match self {
            FallbackReason::NoConfluenceFact => "NO_CONFLUENCE_FACT",
            FallbackReason::NoBandInRange => "NO_BAND_IN_RANGE",
        }
    }
}

/// A laddered pullback's legs below `E` (leg 1 is `E` itself).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LegPlan {
    /// Legs 2 (and 3) on evidence bands, strictly descending, each strictly
    /// between `X` and `E`: `(price, k)` with `k` the band's `sup<k>`.
    Bands(Vec<(Price, u8)>),
    /// The setup geometry (`plan_setup_ladder`'s `⌊(E + X)/2⌋`,
    /// `⌊X + (E − X)/4⌋`), and why.
    Fallback(FallbackReason),
}

/// A V2 scenario and how it was reached.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlaybookScenario {
    /// The facts and V1-shaped provenance (`E`, `H`, `structure_floor` = `X`).
    pub scenario: SwingScenario,
    /// The playbook.
    pub playbook: Playbook,
    /// The variant that drew it.
    pub variant: Variant,
    /// Where `X` came from.
    pub x_source: XSource,
    /// The last price was more than 10 % over `E` (recorded, not refused).
    pub stale_breakout: bool,
    /// `E` lay beyond the reach horizon below the last price (recorded, not refused).
    pub entry_unreachable: bool,
    /// `PULL` on T4: the legs; `None` for every other scenario.
    pub legs: Option<LegPlan>,
    /// `MOM`: where the cushion ATR came from; `None` for a setup scenario.
    pub mom_atr_source: Option<MomAtrSource>,
    /// FIX-1025 H1: the weekly stop rule applied and no W1 ATR was known — the 1.5 W1 ATR bound
    /// was not judged (recorded, not refused).
    pub weekly_atr_unknown: bool,
}

/// `SETUP_SCENARIO_FACTORY_V2@1.0.0` (module doc) for `candidate`.
pub fn setup_scenario_v2(
    ir: &NormalizedStrategyIr,
    candidate: &CandidateRecord,
    inputs: &V2Inputs,
    calendar: &dyn MarketCalendar,
) -> Result<PlaybookScenario, FactoryRefusal> {
    let id = candidate.id();
    let created = candidate.created();
    v2_facts(
        ir,
        id.structural_scope(),
        scenario_id(id),
        created.decision_at_ns(),
        Some(created.occurred_at_ns()),
        inputs,
        calendar,
    )
}

/// [`setup_scenario_v2`] for a scenario no candidate record names (as
/// [`super::setup_scenario_at`]).
pub fn setup_scenario_v2_at(
    ir: &NormalizedStrategyIr,
    structural_scope: &str,
    scenario_id: String,
    created_at_ns: i64,
    inputs: &V2Inputs,
    calendar: &dyn MarketCalendar,
) -> Result<PlaybookScenario, FactoryRefusal> {
    v2_facts(
        ir,
        structural_scope,
        scenario_id,
        created_at_ns,
        None,
        inputs,
        calendar,
    )
}

/// The lines a variant starts from, before the band rule.
struct Lines {
    playbook: Playbook,
    variant: Variant,
    /// `E` on the tick grid and the lane's scale.
    entry: Price,
    /// The published `X` (the pair's or the anchor's), before rounding.
    published_x: Price,
    /// The published `E`, before rounding.
    published_e: Price,
    /// The fact id the provenance names.
    detector: String,
    /// `(setup, timing)` of a setup pair; the width cap and legs read it.
    pair: Option<(&'static str, Timing)>,
}

fn v2_facts(
    ir: &NormalizedStrategyIr,
    structural_scope: &str,
    scenario_id: String,
    created_at_ns: i64,
    detection: Option<i64>,
    inputs: &V2Inputs,
    calendar: &dyn MarketCalendar,
) -> Result<PlaybookScenario, FactoryRefusal> {
    let factory = ScenarioFactory::of(ir)?;
    if factory != ScenarioFactory::SetupV2 {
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
    let model = params
        .invalidation_model()
        .ok_or(FactoryRefusal::NoHardStopCushion)?;
    let cushion_ppm = model.hard_stop_cushion_atr_ppm();
    let buffer_bps = model.invalidation_confirm_buffer_bps();
    if calendar.market() != inputs.market {
        return Err(FactoryRefusal::CalendarMarketMismatch {
            instrument: inputs.market,
            calendar: calendar.market(),
        });
    }
    let lane = inputs.atr_14.price_scale();
    if inputs.last_price.scale() != lane {
        return Err(FactoryRefusal::MixedScale {
            field: "last_price",
            expected: lane,
            found: inputs.last_price.scale(),
        });
    }
    positive("last_price", inputs.last_price)?;
    let lines = lines(ir, structural_scope, detection, inputs, lane)?;
    let cap_ppm = match lines.pair {
        Some((setup, timing)) => params.stop_width_cap_ppm_for(setup, timing, inputs.market),
        None => Some(model.stop_width_cap_ppm()),
    }
    .ok_or(FactoryRefusal::NoHardStopCushion)?;
    // 2026-10-28 (module doc, "pre-breakout entry"): a PB-BRK pair before its breakout rests its
    // limit inside the base; the pivot stays the breakout structure's anchor.
    let pivot = lines.entry;
    let pre_breakout = lines.variant == Variant::Brk;
    let entry = if pre_breakout {
        pre_breakout_entry(inputs.market, pivot, lines.published_x, inputs.atr_14, lane)?
    } else {
        pivot
    };
    let stop_atr = match &inputs.source {
        V2Source::Momentum(anchor) => anchor.stop_atr,
        V2Source::Setup { .. } => inputs.atr_14,
    };
    // §19 ⑥: a breakout-family `X` inside the breakout structure takes the wider cap.
    let breakout_family = matches!(lines.variant, Variant::Brk | Variant::BrkPb | Variant::Mom);
    let structure_atr = match lines.variant {
        Variant::Mom => stop_atr,
        _ => inputs.atr_14,
    };
    let structure_floor = if breakout_family {
        let half = AtrValue::new(
            f64::from(BRK_PB_BAND_ATR_PPM) / f64::from(PPM) * structure_atr.stat(),
            lane,
        )?
        .to_price_delta(RoundMode::Up)?;
        let cushion = AtrValue::new(
            f64::from(cushion_ppm) / f64::from(PPM) * structure_atr.stat(),
            lane,
        )?
        .to_price_delta(RoundMode::Up)?;
        Some(i128::from(pivot.raw()) - i128::from(half.raw()) - i128::from(cushion.raw()))
    } else {
        None
    };
    let cap_for = |x: Price| -> u32 {
        match structure_floor {
            Some(floor) if i128::from(x.raw()) >= floor => cap_ppm.max(BREAKOUT_STOP_WIDTH_CAP_PPM),
            _ => cap_ppm,
        }
    };
    let within_cap = |x: Price| -> Result<Option<(Price, Price)>, FactoryRefusal> {
        let (stop, cushion) = hard_stop(inputs.market, x, stop_atr, cushion_ppm)?;
        let width = i128::from(entry.raw()) - i128::from(stop.raw());
        Ok(
            (width * i128::from(PPM) <= i128::from(cap_for(x)) * i128::from(entry.raw()))
                .then_some((stop, cushion)),
        )
    };
    // X by variant (module doc).
    let setup_x = on_lane_tick(
        inputs.market,
        lines.published_x,
        RoundMode::Down,
        lane,
        "invalidation",
    )?;
    let (x, x_source) = match lines.variant {
        Variant::Pull | Variant::Brk => {
            // A pullback's X is a support zone of its own timeframe or higher (정민님 2026-10-22,
            // MPC: a thinner lower-timeframe zone put X 0.16 ATR under E) — never an H1-only band
            // under a D1 setup. A breakout keeps every band.
            let min_rank = match lines.variant {
                Variant::Pull => scope_tf_rank(structural_scope),
                _ => 0,
            };
            band_x(
                inputs,
                entry,
                setup_x,
                buffer_bps,
                lane,
                min_rank,
                &within_cap,
            )?
        }
        Variant::BrkPb => {
            let half = AtrValue::new(
                f64::from(BRK_PB_BAND_ATR_PPM) / f64::from(PPM) * inputs.atr_14.stat(),
                lane,
            )?
            .to_price_delta(RoundMode::Up)?;
            let low = Fixed::new(entry.raw() - half.raw(), lane).map_err(KernelError::from)?;
            (
                under_buffer(inputs.market, low, buffer_bps, lane)?,
                XSource::BreakoutBand,
            )
        }
        Variant::Ret => {
            // A retest's X is the deepest support band of its own timeframe or higher under the
            // level whose hard stop fits the cap - the bands it ladders into on the way down
            // (정민님 2026-10-22: "하락중인데 밑에 지지선 구간에다가 진입대기", the 10-21
            // whipsaw add under the retested line). No such band: the setup's own X — a stop
            // over the cap recorded, never narrowed to a line the structure does not draw
            // (OVERHAUL-1103, 정민님 2026-11-03) — and an M15 close under the level,
            // `E × (1 − b)`, only when the setup's X is not under the entry.
            let banded = band_x(
                inputs,
                entry,
                setup_x,
                buffer_bps,
                lane,
                scope_tf_rank(structural_scope),
                &within_cap,
            )?;
            match banded {
                (x, XSource::Band { k }) => (x, XSource::Band { k }),
                _ if setup_x.raw() < entry.raw() => (setup_x, XSource::Setup),
                _ => (
                    under_buffer(inputs.market, entry, buffer_bps, lane)?,
                    XSource::Level,
                ),
            }
        }
        Variant::Rev => (setup_x, XSource::Setup),
        Variant::Mom => match &inputs.source {
            V2Source::Momentum(anchor) => (setup_x, XSource::Momentum(anchor.stop_kind)),
            V2Source::Setup { .. } => {
                return Err(FactoryRefusal::V2SourceMismatch {
                    reason: "a MOM scenario reads a momentum anchor",
                });
            }
        },
    };
    // FIX-1025 H1: `H` under the nearest strong D1/W1 support at least one D1 ATR under `E`.
    let weekly = weekly_stop_rule(ir)
        && matches!(
            lines.variant,
            Variant::Pull | Variant::Brk | Variant::BrkPb | Variant::Ret
        );
    let (x, x_source) = if weekly {
        strong_support_x(inputs, entry, buffer_bps, lane, cushion_ppm)?.unwrap_or((x, x_source))
    } else {
        (x, x_source)
    };
    // 2026-10-28 (item 2): the close-break line at least 1 D1 ATR under `E`.
    let (x, x_source) = if matches!(
        lines.variant,
        Variant::Pull | Variant::Brk | Variant::BrkPb | Variant::Ret | Variant::Rev
    ) {
        match room_x(inputs.market, entry, x, inputs.atr_14, lane)? {
            Some(roomed) => (
                roomed,
                XSource::AtrRoom {
                    from: x_source.room_code(),
                },
            ),
            None => (x, x_source),
        }
    } else {
        (x, x_source)
    };
    if x.raw() <= 0 {
        return Err(FactoryRefusal::NoInvalidationStructure {
            reason: "the invalidation line is not above zero",
        });
    }
    if x.raw() >= entry.raw() {
        return Err(FactoryRefusal::NoInvalidationStructure {
            reason: "the invalidation line is not below the entry",
        });
    }
    let legs = match (lines.variant, lines.pair) {
        (Variant::Pull | Variant::Ret, Some((_, Timing::LimitAtLine))) => Some(pick_legs(
            inputs.market,
            entry,
            x,
            &inputs.levels,
            inputs.atr_14,
            lane,
        )?),
        _ => None,
    };
    // 2026-10-28 (item 3, 정민님 "하락하다가 유의미한 빗각이나 지지선 닿을 때 매수하면서 모아가는 거"): the
    // ladder's stop under its deepest leg with the room — never a tick under a leg.
    let (x, x_source) = match &legs {
        Some(LegPlan::Bands(placed)) => match placed.last() {
            Some((deepest, _)) => match room_x(inputs.market, *deepest, x, inputs.atr_14, lane)? {
                Some(roomed) => (roomed, XSource::AtrRoom { from: "LEG" }),
                None => (x, x_source),
            },
            None => (x, x_source),
        },
        _ => (x, x_source),
    };
    if x.raw() <= 0 {
        return Err(FactoryRefusal::NoInvalidationStructure {
            reason: "the invalidation line is not above zero",
        });
    }
    let (stop, cushion) = hard_stop(inputs.market, x, stop_atr, cushion_ppm)?;
    let width = i128::from(entry.raw()) - i128::from(stop.raw());
    // 정민님 2026-11-03: a stop over the cap is recorded, not refused — and a breakout keeps its
    // own scenario (OVERHAUL-1103 O-5, module doc "Support scenarios").
    let stop_over_cap = width * i128::from(PPM) > i128::from(cap_for(x)) * i128::from(entry.raw());
    // FIX-1025 H1: wider than 1.5 W1 ATR is recorded (정민님 2026-11-03, no refusal); an unknown
    // W1 ATR is recorded.
    let weekly_atr_unknown = weekly && inputs.atr_w1.is_none();
    let stop_beyond_weekly = match inputs.atr_w1 {
        Some(weekly_atr) if weekly => width > i128::from(weekly_bound(weekly_atr, lane)?.raw()),
        _ => false,
    };
    // 정민님 2026-10-13 03:0x: stale and reach are records, never refusals.
    let stale_breakout = breakout_is_stale(inputs.last_price, entry)?;
    let unreachable = entry_unreachable(inputs.last_price, entry, inputs.atr_14)?;
    let expiry_at_ns = match &inputs.source {
        V2Source::Momentum(anchor) => anchor.session_close_ns,
        V2Source::Setup { .. } => queue_expiry(calendar, created_at_ns)?,
    };
    // Band legs are frozen on the scenario (`coordinates.ladder_legs`); a
    // fallback leaves them empty and the planner draws the setup geometry.
    let ladder_legs = match &legs {
        Some(LegPlan::Bands(legs)) => legs.iter().map(|(price, _)| *price).collect(),
        _ => Vec::new(),
    };
    Ok(PlaybookScenario {
        scenario: SwingScenario {
            facts: ScenarioFacts {
                scenario_id,
                entry_price: entry,
                stop_price: Some(stop),
                target_price: None,
                expiry_at_ns,
                structure_floor: Some(x),
                ladder_legs,
                anchor_observed_at_ns: match &inputs.source {
                    V2Source::Momentum(anchor) => Some(anchor.observed_at_ns),
                    V2Source::Setup { .. } => None,
                },
                support: pre_breakout.then(|| stock_domain::scenario::SupportRevision {
                    cause: stock_domain::scenario::SupportRevision::PRE_BREAKOUT.to_owned(),
                    playbook: Playbook::Brk.code().to_owned(),
                    timing: Timing::LimitAtLine.code().to_owned(),
                    from_entry: pivot,
                    depth: 1,
                }),
            },
            provenance: SwingProvenance {
                factory,
                breakout_level: lines.published_e,
                breakout_detector: lines.detector,
                detector_base_low: Some(lines.published_x),
                floor: x,
                floor_source: FloorSource::SetupInvalidation,
                support_zone: match x_source {
                    XSource::Band { k } => band_tfs(&inputs.levels, k),
                    _ => String::new(),
                },
                atr_floor_widened: false,
                hard_stop_cushion: Some(cushion),
                stop_over_cap,
                stop_beyond_weekly,
            },
        },
        playbook: lines.playbook,
        variant: lines.variant,
        x_source,
        stale_breakout,
        entry_unreachable: unreachable,
        legs,
        mom_atr_source: match &inputs.source {
            V2Source::Momentum(anchor) => Some(anchor.atr_source),
            V2Source::Setup { .. } => None,
        },
        weekly_atr_unknown,
    })
}

/// What [`support_facts`] builds a support scenario from (module doc, "Support scenarios").
struct SupportInputs<'i> {
    inputs: &'i V2Inputs,
    /// Every band's top lies strictly under it.
    ceiling: Price,
    cushion_ppm: u32,
    buffer_bps: u32,
    /// The pair's own width cap.
    cap_ppm: u32,
    lane: u8,
    scenario_id: String,
    expiry_at_ns: i64,
    factory: ScenarioFactory,
    published_e: Price,
    published_x: Price,
    detector: String,
    support: stock_domain::scenario::SupportRevision,
    /// The package is on the weekly stop rule ([`weekly_stop_rule`], FIX-1025 H1): the support
    /// scenario's `H` takes it as every other (lead 10-25: no path skips the weekly check).
    weekly: bool,
}

/// OVERHAUL-1103 (O-5, research `support_patterns` §1-1): a support band is an entry only this many
/// D1 ATR (14) under the latest price — a band further down is a stop or invalidation reference,
/// never an entry. Support levels predict small, short-lived bounces (Osler 2000: +4–6 %p over
/// random levels, about a week), throwbacks start about 8 % (mostly 4–10 %) over the breakout
/// (Bulkowski); no study puts a usable support 30 % away. The prior is 3 (pre-registered, the
/// measurement compares 1.5, 2, 3 and 4).
pub const SUPPORT_REACH_ATR_PPM: u32 = 3_000_000;

/// The support scenario of `given` (module doc, "Support scenarios"); `None` without a band within
/// reach. On the weekly stop rule (`given.weekly`, FIX-1025 H1) each band's `X` is
/// [`strong_support_x`]'s under its `E`. Only a band within [`SUPPORT_REACH_ATR_PPM`] D1 ATR under
/// the lower of the latest price and the ceiling is an entry; among them the nearest wins
/// (OVERHAUL-1103: the strongest — Osler 2000 found the strength grades useless — put 017890's
/// entry 32 % under its price), then one that fits (within the pair's cap and, on the weekly rule,
/// within 1.5 W1 ATR), then the stronger. A band that does not fit is drawn with its flags recorded
/// (정민님 2026-11-03: no refusal).
fn support_facts(given: &SupportInputs<'_>) -> Result<Option<PlaybookScenario>, FactoryRefusal> {
    let inputs = given.inputs;
    let LevelInput::Bands(bands) = &inputs.levels else {
        return Ok(None);
    };
    let market = inputs.market;
    let lane = given.lane;
    struct Pick {
        /// `(E, fits, strength)`: max wins — the nearest band first.
        key: (i64, bool, i64),
        entry: Price,
        x: Price,
        x_k: u8,
        roomed: bool,
        stop: Price,
        cushion: Price,
        over_cap: bool,
        beyond_weekly: bool,
    }
    let bound = match (given.weekly, inputs.atr_w1) {
        (true, Some(weekly_atr)) => Some(weekly_bound(weekly_atr, lane)?),
        _ => None,
    };
    let reach = AtrValue::new(
        f64::from(SUPPORT_REACH_ATR_PPM) / f64::from(PPM) * inputs.atr_14.stat(),
        lane,
    )?
    .to_price_delta(RoundMode::Up)?;
    // Measured from the lower of the latest price and the ceiling: a next-support revision's
    // ceiling is the latest close under the broken `X`.
    let reach_from = inputs.last_price.raw().min(given.ceiling.raw());
    let reach_floor = i128::from(reach_from) - i128::from(reach.raw());
    let mut picked: Option<Pick> = None;
    for band in bands {
        if band.state == BandState::Broken || band.lo.raw() <= 0 || band.hi.raw() < band.lo.raw() {
            continue;
        }
        let entry = on_lane_tick(market, band.hi, RoundMode::Down, lane, "band hi")?;
        if entry.raw() <= 0 || entry.raw() >= given.ceiling.raw() {
            continue;
        }
        if i128::from(entry.raw()) < reach_floor {
            continue;
        }
        let lo = on_lane_tick(market, band.lo, RoundMode::Down, lane, "band lo")?;
        let x = under_buffer(market, lo, given.buffer_bps, lane)?;
        if x.raw() <= 0 || x.raw() >= entry.raw() {
            continue;
        }
        // FIX-1025 H1: under the nearest strong D1/W1 support a D1 ATR away; none: the band's own.
        let strong = if given.weekly {
            strong_support_x(inputs, entry, given.buffer_bps, lane, given.cushion_ppm)?
        } else {
            None
        };
        let (x, x_k) = match strong {
            Some((x, XSource::Band { k })) => (x, k),
            _ => (x, band.k),
        };
        // 2026-10-28 (item 2): the room rule on every path.
        let roomed = room_x(market, entry, x, inputs.atr_14, lane)?;
        let x = roomed.unwrap_or(x);
        let roomed = roomed.is_some();
        if x.raw() <= 0 {
            continue;
        }
        let Ok((stop, cushion)) = hard_stop(market, x, inputs.atr_14, given.cushion_ppm) else {
            continue;
        };
        let width = i128::from(entry.raw()) - i128::from(stop.raw());
        let over_cap =
            width * i128::from(PPM) > i128::from(given.cap_ppm) * i128::from(entry.raw());
        let beyond_weekly = bound.is_some_and(|bound| width > i128::from(bound.raw()));
        // The nearest band first, then one that fits, then the stronger.
        let key = (entry.raw(), !over_cap && !beyond_weekly, band.strength);
        if picked.as_ref().is_none_or(|held| key > held.key) {
            picked = Some(Pick {
                key,
                entry,
                x,
                x_k,
                roomed,
                stop,
                cushion,
                over_cap,
                beyond_weekly,
            });
        }
    }
    let Some(Pick {
        entry,
        x,
        x_k,
        roomed,
        stop,
        cushion,
        over_cap,
        beyond_weekly,
        ..
    }) = picked
    else {
        return Ok(None);
    };
    Ok(Some(PlaybookScenario {
        scenario: SwingScenario {
            facts: ScenarioFacts {
                scenario_id: given.scenario_id.clone(),
                entry_price: entry,
                stop_price: Some(stop),
                target_price: None,
                expiry_at_ns: given.expiry_at_ns,
                structure_floor: Some(x),
                ladder_legs: Vec::new(),
                anchor_observed_at_ns: None,
                support: Some(given.support.clone()),
            },
            provenance: SwingProvenance {
                factory: given.factory,
                breakout_level: given.published_e,
                breakout_detector: given.detector.clone(),
                detector_base_low: Some(given.published_x),
                floor: x,
                floor_source: FloorSource::SetupInvalidation,
                support_zone: band_tfs(&inputs.levels, x_k),
                atr_floor_widened: false,
                hard_stop_cushion: Some(cushion),
                stop_over_cap: over_cap,
                stop_beyond_weekly: beyond_weekly,
            },
        },
        playbook: Playbook::Pull,
        variant: Variant::Pull,
        x_source: if roomed {
            XSource::AtrRoom { from: "BAND" }
        } else {
            XSource::Band { k: x_k }
        },
        stale_breakout: breakout_is_stale(inputs.last_price, entry)?,
        entry_unreachable: entry_unreachable(inputs.last_price, entry, inputs.atr_14)?,
        legs: None,
        mom_atr_source: None,
        weekly_atr_unknown: given.weekly && inputs.atr_w1.is_none(),
    }))
}

/// Lead 46 L2 (TRADING-PIPELINE §7-3, decision d): the next support revision of `candidate`'s
/// setup scenario, whose `X` broke on a completed D1 close before any entry — a support band
/// strictly under `ceiling` (the old `X` and the latest close), its `E`, `X`, `H` by the module
/// doc's rule, its queue expiry counted from `revised_at_ns` (the scenario's life, not a holding
/// time). `from_entry` and `depth` carry the support chain (the first support revision of a pair's
/// own scenario: its `E`, depth 1). `None` without a band within reach ([`SUPPORT_REACH_ATR_PPM`]).
///
/// # Errors
///
/// As [`setup_scenario_v2`] for the package, the calendar and the inputs' scale.
#[allow(clippy::too_many_arguments)]
pub fn next_support_v2(
    ir: &NormalizedStrategyIr,
    candidate: &CandidateRecord,
    inputs: &V2Inputs,
    ceiling: Price,
    from_entry: Price,
    depth: u32,
    revised_at_ns: i64,
    calendar: &dyn MarketCalendar,
) -> Result<Option<PlaybookScenario>, FactoryRefusal> {
    let factory = ScenarioFactory::of(ir)?;
    if factory != ScenarioFactory::SetupV2 {
        return Err(FactoryRefusal::UnsupportedFactory { pin: factory.pin() });
    }
    let Ok(params) = position_policy_params(ir) else {
        return Err(FactoryRefusal::NoHardStopCushion);
    };
    let model = params
        .invalidation_model()
        .ok_or(FactoryRefusal::NoHardStopCushion)?;
    if calendar.market() != inputs.market {
        return Err(FactoryRefusal::CalendarMarketMismatch {
            instrument: inputs.market,
            calendar: calendar.market(),
        });
    }
    let lane = inputs.atr_14.price_scale();
    let V2Source::Setup {
        entry,
        invalidation,
        timing,
        ..
    } = &inputs.source
    else {
        return Err(FactoryRefusal::V2SourceMismatch {
            reason: "a support revision reads a setup pair",
        });
    };
    let id = candidate.id();
    let rule = ir
        .discovery
        .policy_ref
        .as_ref()
        .and_then(DiscoveryRule::of)
        .ok_or(FactoryRefusal::SetupNotLive {
            reason: "the package has no setup discovery rule",
        })?;
    let (setup, _) =
        rule.pair_of_scope(id.structural_scope())
            .ok_or(FactoryRefusal::SetupNotLive {
                reason: "the scope is no pair of the rule",
            })?;
    let cap_ppm = params
        .stop_width_cap_ppm_for(setup, *timing, inputs.market)
        .ok_or(FactoryRefusal::NoHardStopCushion)?;
    let support = stock_domain::scenario::SupportRevision {
        cause: stock_domain::scenario::SupportRevision::NEXT_SUPPORT.to_owned(),
        playbook: Playbook::Pull.code().to_owned(),
        timing: Timing::LimitAtLine.code().to_owned(),
        from_entry,
        depth,
    };
    support_facts(&SupportInputs {
        inputs,
        ceiling,
        cushion_ppm: model.hard_stop_cushion_atr_ppm(),
        buffer_bps: model.invalidation_confirm_buffer_bps(),
        cap_ppm,
        lane,
        scenario_id: scenario_id(id),
        expiry_at_ns: queue_expiry(calendar, revised_at_ns)?,
        factory,
        published_e: *entry,
        published_x: *invalidation,
        detector: fact_id(setup, *timing),
        support,
        weekly: weekly_stop_rule(ir),
    })
}

/// The playbook, variant and entry line of the input (module doc, step
/// "playbook").
fn lines(
    ir: &NormalizedStrategyIr,
    structural_scope: &str,
    detection: Option<i64>,
    inputs: &V2Inputs,
    lane: u8,
) -> Result<Lines, FactoryRefusal> {
    match &inputs.source {
        V2Source::Setup {
            entry,
            invalidation,
            detected_at_ns,
            timing,
            stage,
        } => {
            let v1 = SetupInputs {
                market: inputs.market,
                last_price: inputs.last_price,
                entry: *entry,
                invalidation: *invalidation,
                detected_at_ns: *detected_at_ns,
                timing: *timing,
                atr_14: inputs.atr_14,
            };
            let (setup, timing) = live_pair(ir, structural_scope, detection, &v1)?;
            let first = of_pair(setup, timing).ok_or(FactoryRefusal::SetupNotLive {
                reason: "the pair has no playbook",
            })?;
            let playbook = match (first, stage) {
                (Playbook::Brk, SetupStage::AfterBreakout) => Playbook::BrkPb,
                (_, SetupStage::AfterBreakout) => {
                    return Err(FactoryRefusal::V2SourceMismatch {
                        reason: "only a PB-BRK pair moves to PB-BRK-PB",
                    });
                }
                (playbook, SetupStage::First) => playbook,
            };
            let variant = playbook
                .variant()
                .ok_or(FactoryRefusal::UnsupportedPlaybook {
                    playbook: playbook.code(),
                })?;
            let mode = if timing == Timing::LimitAtLine {
                RoundMode::Down
            } else {
                RoundMode::Up
            };
            let rounded = on_lane_tick(inputs.market, *entry, mode, lane, "entry")?;
            if rounded.raw() <= 0 {
                return Err(FactoryRefusal::DegenerateEntry {
                    breakout_level: *entry,
                });
            }
            if invalidation.raw() <= 0 {
                return Err(FactoryRefusal::NoInvalidationStructure {
                    reason: "the invalidation line is not above zero",
                });
            }
            Ok(Lines {
                playbook,
                variant,
                entry: rounded,
                published_x: *invalidation,
                published_e: *entry,
                detector: fact_id(setup, timing),
                pair: Some((setup, timing)),
            })
        }
        V2Source::Momentum(anchor) => {
            let setup_rule = ir
                .discovery
                .policy_ref
                .as_ref()
                .and_then(DiscoveryRule::of)
                .is_some_and(|rule| rule.kind() == DiscoveryKind::Setups);
            if setup_rule {
                return Err(FactoryRefusal::V2SourceMismatch {
                    reason: "a setup package reads a setup pair, not a momentum anchor",
                });
            }
            positive("momentum entry", anchor.entry)?;
            // An anchor of a closed session cannot be entered on.
            if anchor.observed_at_ns >= anchor.session_close_ns {
                return Err(FactoryRefusal::MomAnchorStale {
                    observed_at_ns: anchor.observed_at_ns,
                });
            }
            if anchor.stop_atr.price_scale() != lane {
                return Err(FactoryRefusal::MixedScale {
                    field: "stop_atr",
                    expected: lane,
                    found: anchor.stop_atr.price_scale(),
                });
            }
            let rounded = on_lane_tick(inputs.market, anchor.entry, RoundMode::Up, lane, "entry")?;
            if rounded.raw() <= 0 {
                return Err(FactoryRefusal::DegenerateEntry {
                    breakout_level: anchor.entry,
                });
            }
            if anchor.invalidation.raw() <= 0 {
                return Err(FactoryRefusal::NoInvalidationStructure {
                    reason: "the invalidation line is not above zero",
                });
            }
            Ok(Lines {
                playbook: Playbook::Mom,
                variant: Variant::Mom,
                entry: rounded,
                published_x: anchor.invalidation,
                published_e: anchor.entry,
                detector: match anchor.entry_kind {
                    MomEntry::OrbHigh => "mom_orb_high".to_owned(),
                    MomEntry::VwapReclaim => "mom_vwap_reclaim".to_owned(),
                },
                pair: None,
            })
        }
    }
}

/// 2026-10-28 (module doc, "pre-breakout entry"): `pivot − ⌈`[`PRE_BREAKOUT_OFFSET_ATR_PPM`]` ×
/// atr⌉` on the tick grid, down, never under the pair's published `X` on the grid, up.
fn pre_breakout_entry(
    market: MarketId,
    pivot: Price,
    published_x: Price,
    atr: AtrValue,
    lane: u8,
) -> Result<Price, FactoryRefusal> {
    let offset = AtrValue::new(
        f64::from(PRE_BREAKOUT_OFFSET_ATR_PPM) / f64::from(PPM) * atr.stat(),
        lane,
    )?
    .to_price_delta(RoundMode::Up)?;
    let floor = on_lane_tick(market, published_x, RoundMode::Up, lane, "invalidation")?;
    let raw = (pivot.raw() - offset.raw()).max(floor.raw());
    if raw <= 0 {
        return Err(FactoryRefusal::DegenerateEntry {
            breakout_level: pivot,
        });
    }
    let line = Fixed::new(raw, lane).map_err(KernelError::from)?;
    on_lane_tick(market, line, RoundMode::Down, lane, "entry")
}

/// `price × (1 − b)` on the tick grid, down, on the lane's scale.
fn under_buffer(
    market: MarketId,
    price: Price,
    buffer_bps: u32,
    lane: u8,
) -> Result<Price, FactoryRefusal> {
    let raw = i128::from(price.raw()) * (BP - i128::from(buffer_bps)) / BP;
    let raw = i64::try_from(raw).map_err(|_| KernelError::Overflow)?;
    let scaled = Fixed::new(raw, price.scale()).map_err(KernelError::from)?;
    on_lane_tick(market, scaled, RoundMode::Down, lane, "invalidation")
}

/// The usable support bands strictly between `x` and `entry`, deepest first,
/// as `(lo, hi, band)` on the tick grid and the lane's scale.
fn usable_bands(
    market: MarketId,
    bands: &[LevelBand],
    x: Price,
    entry: Price,
    lane: u8,
) -> Result<Vec<(Price, Price, &LevelBand)>, FactoryRefusal> {
    let mut usable = Vec::new();
    for band in bands {
        if band.state == BandState::Broken || band.lo.raw() <= 0 || band.hi.raw() < band.lo.raw() {
            continue;
        }
        let lo = on_lane_tick(market, band.lo, RoundMode::Down, lane, "band lo")?;
        let hi = on_lane_tick(market, band.hi, RoundMode::Down, lane, "band hi")?;
        if lo.raw() > x.raw() && hi.raw() < entry.raw() {
            usable.push((lo, hi, band));
        }
    }
    usable.sort_by_key(|(lo, hi, band)| (lo.raw(), hi.raw(), band.k));
    Ok(usable)
}

/// FIX-1025 H1: the widest `E − H` the weekly stop rule admits without its record —
/// [`STOP_MAX_WEEKLY_ATR_PPM`] of `weekly_atr`, down onto the price grid.
fn weekly_bound(weekly_atr: AtrValue, lane: u8) -> Result<Price, FactoryRefusal> {
    Ok(AtrValue::new(
        f64::from(STOP_MAX_WEEKLY_ATR_PPM) / f64::from(PPM) * weekly_atr.stat(),
        lane,
    )?
    .to_price_delta(RoundMode::Down)?)
}

/// FIX-1025 H1: whether `ir` places `H` under the weekly structure (module doc) — its tranche
/// policy is `SWING_INVALIDATION_LADDER_V2`, whose legs lie between `E` and that `H` (H2): the two
/// are one plan, pinned together.
pub fn weekly_stop_rule(ir: &NormalizedStrategyIr) -> bool {
    matches!(
        &ir.capital_policy,
        stock_domain::capital::CapitalPolicy::RiskBased { tranche_policy_ref, .. }
            if tranche_policy_ref == crate::registry::policy::X_MODEL_TRANCHE_V2
    )
}

/// 2026-10-28 (module doc, "`X` room"): `E − ⌈`[`X_MIN_ROOM_ATR_PPM`]` × atr⌉` on the tick grid, down,
/// when `x` lies over it — `Some` the moved line; `None` when `x` already has the room.
fn room_x(
    market: MarketId,
    entry: Price,
    x: Price,
    atr: AtrValue,
    lane: u8,
) -> Result<Option<Price>, FactoryRefusal> {
    let room = AtrValue::new(
        f64::from(X_MIN_ROOM_ATR_PPM) / f64::from(PPM) * atr.stat(),
        lane,
    )?
    .to_price_delta(RoundMode::Up)?;
    let limit = i128::from(entry.raw()) - i128::from(room.raw());
    if i128::from(x.raw()) <= limit {
        return Ok(None);
    }
    let raw = i64::try_from(limit).map_err(|_| KernelError::Overflow)?;
    if raw <= 0 {
        return Err(FactoryRefusal::NoInvalidationStructure {
            reason: "the room under the entry reaches zero",
        });
    }
    let line = Fixed::new(raw, lane).map_err(KernelError::from)?;
    Ok(Some(on_lane_tick(
        market,
        line,
        RoundMode::Down,
        lane,
        "invalidation",
    )?))
}

impl XSource {
    /// The bare source the room rule names when it moved this `X` (`XSource::AtrRoom`).
    const fn room_code(self) -> &'static str {
        match self {
            XSource::Setup => "SETUP",
            XSource::Band { .. } => "BAND",
            XSource::Level => "LEVEL",
            XSource::BreakoutBand => "BREAKOUT_BAND",
            XSource::Momentum(_) => "MOM",
            XSource::AtrRoom { from } => from,
        }
    }
}

/// FIX-1025 H1 (module doc): `X` on the nearest strong `D1`/`W1` support band under `E` (its top
/// at or under `E` — a support scenario's own band counts, not `BROKEN`, strength ≥ [`STRONG_SUPPORT_MIN_STRENGTH_MILLI`]) — its low under the
/// buffer — passing each whose `H` lies less than [`STOP_MIN_DISTANCE_ATR_PPM`] D1 ATR under
/// `E`; `None` without one (the variant's own `X` stands).
fn strong_support_x(
    inputs: &V2Inputs,
    entry: Price,
    buffer_bps: u32,
    lane: u8,
    cushion_ppm: u32,
) -> Result<Option<(Price, XSource)>, FactoryRefusal> {
    let LevelInput::Bands(bands) = &inputs.levels else {
        return Ok(None);
    };
    let market = inputs.market;
    let least = AtrValue::new(
        f64::from(STOP_MIN_DISTANCE_ATR_PPM) / f64::from(PPM) * inputs.atr_14.stat(),
        lane,
    )?
    .to_price_delta(RoundMode::Up)?;
    let mut strong = Vec::new();
    for band in bands {
        if band.state == BandState::Broken
            || band.lo.raw() <= 0
            || band.hi.raw() < band.lo.raw()
            || band.strength < STRONG_SUPPORT_MIN_STRENGTH_MILLI
            || band_tf_rank(&band.tfs) < tf_rank("D1")
        {
            continue;
        }
        let lo = on_lane_tick(market, band.lo, RoundMode::Down, lane, "band lo")?;
        let hi = on_lane_tick(market, band.hi, RoundMode::Down, lane, "band hi")?;
        if hi.raw() <= entry.raw() {
            strong.push((lo, hi, band));
        }
    }
    // Nearest first: the highest top, then the highest low, then the lower `k`.
    strong.sort_by_key(|(lo, hi, band)| {
        (
            std::cmp::Reverse(hi.raw()),
            std::cmp::Reverse(lo.raw()),
            band.k,
        )
    });
    for (lo, _, band) in strong {
        let x = under_buffer(market, lo, buffer_bps, lane)?;
        if x.raw() <= 0 || x.raw() >= entry.raw() {
            continue;
        }
        let Ok((stop, _)) = hard_stop(market, x, inputs.atr_14, cushion_ppm) else {
            continue;
        };
        if i128::from(entry.raw()) - i128::from(stop.raw()) < i128::from(least.raw()) {
            continue;
        }
        return Ok(Some((x, XSource::Band { k: band.k })));
    }
    Ok(None)
}

/// The band rule (module doc): the deepest usable band whose `lo × (1 − b)`
/// keeps the hard stop within the cap; otherwise the pair's `X`.
///
/// `min_rank`: the least timeframe rank ([`tf_rank`]) a band must carry among its `tfs` to set
/// `X` — a pullback's own timeframe ([`scope_tf_rank`]); `0` = every band.
fn band_x(
    inputs: &V2Inputs,
    entry: Price,
    setup_x: Price,
    buffer_bps: u32,
    lane: u8,
    min_rank: u8,
    within_cap: &dyn Fn(Price) -> Result<Option<(Price, Price)>, FactoryRefusal>,
) -> Result<(Price, XSource), FactoryRefusal> {
    let LevelInput::Bands(bands) = &inputs.levels else {
        return Ok((setup_x, XSource::Setup));
    };
    for (lo, _, band) in usable_bands(inputs.market, bands, setup_x, entry, lane)? {
        if band_tf_rank(&band.tfs) < min_rank {
            continue;
        }
        let x = under_buffer(inputs.market, lo, buffer_bps, lane)?;
        if x.raw() <= setup_x.raw() || x.raw() >= entry.raw() {
            continue;
        }
        if within_cap(x)?.is_some() {
            return Ok((x, XSource::Band { k: band.k }));
        }
    }
    Ok((setup_x, XSource::Setup))
}

/// A timeframe code's rank, finer to coarser (`M1` 1 … `H1` 6, `D1` 8, `W1` 9, `MN` 10); an
/// unknown code is 0.
pub fn tf_rank(code: &str) -> u8 {
    match code.trim() {
        "M1" => 1,
        "M3" => 2,
        "M5" => 3,
        "M15" => 4,
        "M30" => 5,
        "H1" => 6,
        "H4" => 7,
        "D1" => 8,
        "W1" => 9,
        "MN" | "MN1" => 10,
        _ => 0,
    }
}

/// A setup scope's own timeframe rank: its prefix (`D1_SETUP_C8_FVG_FILL_T4` → `D1`); 0 = none.
pub fn scope_tf_rank(scope: &str) -> u8 {
    scope.split('_').next().map_or(0, tf_rank)
}

/// A band's coarsest timeframe rank over its `tfs` (`W1+D1+H1` → `W1`); 0 = none stated.
pub fn band_tf_rank(tfs: &str) -> u8 {
    tfs.split('+').map(tf_rank).max().unwrap_or(0)
}

/// The tfs of band `k` (the provenance's `support_zone`).
fn band_tfs(levels: &LevelInput, k: u8) -> String {
    match levels {
        LevelInput::Bands(bands) => bands
            .iter()
            .find(|band| band.k == k)
            .map(|band| format!("sup{k}:{}", band.tfs))
            .unwrap_or_default(),
        LevelInput::Absent => String::new(),
    }
}

/// A laddered pullback's legs (STR-32 §2 `PB-PULL`, WP3 U2): of the usable
/// support bands strictly between `X` and `E` whose top is at least
/// [`MIN_LEG_GAP_ATR_PPM`] of D1 ATR under `E` **and whose strength is a strong support's**
/// ([`STRONG_SUPPORT_MIN_STRENGTH_MILLI`], H1's; 2026-10-28 item 3 — the 10-28 diagnosis: 12 KR
/// pullback / downtrend-ladder lots, one positive, legs on weak bands), leg 3 is the strongest
/// (ties: the deeper), leg 2 the strongest whose top is at least the gap over leg 3's and the
/// gap under `E`. A leg's price is its band's top on the tick grid, down. No fact:
/// [`FallbackReason::NoConfluenceFact`]; no strong band in range:
/// [`FallbackReason::NoBandInRange`] — the setup geometry either way. The factory then puts `X`
/// at least 1 D1 ATR under the deepest band leg ([`XSource::AtrRoom`] `LEG`).
pub fn pick_legs(
    market: MarketId,
    entry: Price,
    x: Price,
    levels: &LevelInput,
    atr: AtrValue,
    lane: u8,
) -> Result<LegPlan, FactoryRefusal> {
    let LevelInput::Bands(bands) = levels else {
        return Ok(LegPlan::Fallback(FallbackReason::NoConfluenceFact));
    };
    let gap = AtrValue::new(
        f64::from(MIN_LEG_GAP_ATR_PPM) / f64::from(PPM) * atr.stat(),
        lane,
    )?
    .to_price_delta(RoundMode::Up)?
    .raw();
    let ceiling = entry.raw() - gap;
    let usable: Vec<(Price, &LevelBand)> = usable_bands(market, bands, x, entry, lane)?
        .into_iter()
        .filter(|(_, hi, band)| {
            hi.raw() <= ceiling && band.strength >= STRONG_SUPPORT_MIN_STRENGTH_MILLI
        })
        .map(|(_, hi, band)| (hi, band))
        .collect();
    let Some((leg3, band3)) = strongest(usable.iter()) else {
        return Ok(LegPlan::Fallback(FallbackReason::NoBandInRange));
    };
    let leg2 = strongest(usable.iter().filter(|(hi, _)| hi.raw() >= leg3.raw() + gap));
    Ok(LegPlan::Bands(match leg2 {
        Some((leg2, band2)) => vec![(leg2, band2.k), (leg3, band3.k)],
        None => vec![(leg3, band3.k)],
    }))
}

/// The strongest of `candidates` (ties: the deeper top).
fn strongest<'b>(
    candidates: impl Iterator<Item = &'b (Price, &'b LevelBand)>,
) -> Option<(Price, &'b LevelBand)> {
    candidates
        .max_by_key(|(hi, band)| (band.strength, std::cmp::Reverse(hi.raw())))
        .copied()
}
