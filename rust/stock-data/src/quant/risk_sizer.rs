//! Risk-budget position sizing — the Rust port of
//! `stockbot/shared/quant/risk_sizer.py`.
//!
//! Two coupled outputs, both anchored to a **fixed** risk budget:
//!
//! 1. the initial stop distance is `atr_mult × ATR`, with `atr_mult` chosen by
//!    market-cap tier (smaller cap → wider stop);
//! 2. the quantity is `floor(risk_budget / per_share_risk)`. Because
//!    `per_share_risk` *is* the stop distance, a wider stop yields a smaller
//!    size for the same money at risk — quantity floats so that risk does not.
//!
//! Long-only, KR cash market. This is the **initial** entry stop; the
//! ratchet-up trailing stop is a different concern and does not live here.
//!
//! ## What this module is not
//!
//! It is arithmetic, not judgement. It picks no strategy, reads no setting and
//! decides nothing about whether to trade: every threshold arrives as a
//! [`SizingParams`] field, and the env parsing that Python does in
//! `load_sizing_params` / `load_size_mult_params` stays with the caller (a
//! kernel that reads the process environment cannot promise "same input, same
//! quantity"). Python's `log.info` / `log.error` calls have no counterpart
//! here either: a pure kernel reports through its return value, so the two
//! facts those log lines carried are fields —
//! [`SizingResult::atr_mult_invalid`] and [`SizeMultBreakdown::grade_mult_invalid`].
//!
//! ## Number discipline
//!
//! Prices, the stop and money arrive as integer-tick [`Fixed`] values and the
//! quantity leaves as an `i64`. The arithmetic **between** them runs in `f64`,
//! in Python's operation order, because that is what the port has to reproduce
//! bit for bit: the structure stop is deliberately off-grid (`structure −
//! buffer × ATR`), and snapping it to the tick grid before the floor
//! comparison and the quantity division would decide both on a different
//! number than Python decides on. So, as in [`crate::quant::setup_geometry`],
//! the result reports **both**: `*_stat` is the unrounded Python value and
//! [`SizingResult::stop_loss`] is that value placed back on the grid under a
//! caller-supplied [`RoundMode`] — moving a stop by one tick is a risk
//! decision, not a formatting detail.
//!
//! Sources: `stockbot/shared/quant/risk_sizer.py` (856 lines, the whole file),
//! `plan/impl/IMP-20-KERNEL.md`, `plan/impl/IMP-CODE-RULES.md` §1–§3.

use std::collections::BTreeMap;

use serde::Serialize;
use stock_domain::numeric::{Fixed, Money, Price, RoundMode};

use crate::bar::{Bar, scale_factor, to_f64};
use crate::error::KernelError;
use crate::quant::setup_geometry::stop_atr_floor_distance;
use crate::quant::slippage::{DEFAULT_MAX_PARTICIPATION_PCT, compute_liquidity_cap};

/// `i64::MIN` as an exact `f64` (`-2^63`).
const I64_MIN_F64: f64 = -9_223_372_036_854_775_808.0;
/// `2^63` as an exact `f64`; `i64::MAX` is not representable, so the upper
/// bound is exclusive against this value.
const I64_BOUND_F64: f64 = 9_223_372_036_854_775_808.0;

/// Structure-stop buffer below the structural level, as an ATR multiple
/// (`DEFAULT_STOP_BUFFER_ATR`). Absorbs stop-hunts and upper wicks.
pub const DEFAULT_STOP_BUFFER_ATR: f64 = 0.4;
/// Minimum `entry − stop` distance on the structure path, as an ATR multiple
/// (`DEFAULT_STOP_MIN_ATR`). Keeps a structure stop that sits almost on the
/// entry from being scratched by ordinary noise.
pub const DEFAULT_STOP_MIN_ATR: f64 = 1.0;

/// Tier used when the caller names none (`_DEFAULT_TIER`).
pub const DEFAULT_TIER: MarketCapTier = MarketCapTier::Large;

// ── market-cap tier ──────────────────────────────────────────────────────────

/// Market-cap tier. `Unknown` is a first-class answer, not a missing one.
///
/// Python carries these as bare strings; [`MarketCapTier::code`] preserves the
/// exact tokens the ledger and the ATR-multiple table are keyed by.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
pub enum MarketCapTier {
    /// Largest caps, tightest stop multiple.
    #[serde(rename = "mega")]
    Mega,
    /// Large caps.
    #[serde(rename = "large")]
    Large,
    /// Mid caps.
    #[serde(rename = "mid")]
    Mid,
    /// Small caps.
    #[serde(rename = "small")]
    Small,
    /// Below the small floor.
    #[serde(rename = "micro")]
    Micro,
    /// Market cap absent or non-positive.
    ///
    /// It is **not** silently read as `Large`: a 2026-06-10 audit found every
    /// entry sized as `large` (1.2 × ATR), under-stopping small caps by about
    /// 2×. `Unknown` rides each consumer's documented conservative fallback —
    /// here [`SizingParams::atr_mult_fallback`] (2.0: wider stop, fewer shares).
    #[serde(rename = "unknown")]
    Unknown,
}

impl MarketCapTier {
    /// Every variant, in descending capitalisation order.
    pub const ALL: [MarketCapTier; 6] = [
        MarketCapTier::Mega,
        MarketCapTier::Large,
        MarketCapTier::Mid,
        MarketCapTier::Small,
        MarketCapTier::Micro,
        MarketCapTier::Unknown,
    ];

    /// Stable contract string — the exact token Python returns.
    pub const fn code(self) -> &'static str {
        match self {
            MarketCapTier::Mega => "mega",
            MarketCapTier::Large => "large",
            MarketCapTier::Mid => "mid",
            MarketCapTier::Small => "small",
            MarketCapTier::Micro => "micro",
            MarketCapTier::Unknown => "unknown",
        }
    }
}

/// Market-cap floors (KRW), descending.
///
/// [`Default`] is the V2 `_BOUNDARIES_KR` table converted at a **documented
/// reference rate of 1,400 KRW/USD** (mega $200B / large $30B / mid $5B /
/// small $500M). The rate is an assumption, not a V2-verbatim figure: V3 has
/// no FX feed, so it is frozen here rather than drifting silently, and a caller
/// whose rate has moved materially passes its own table.
///
/// Floors are integers on a declared grid, so the comparison against a market
/// cap is exact integer arithmetic instead of the `f64` comparison Python
/// makes. The two agree for every cap below `2^53`; above it the integer
/// comparison is the more faithful one. The table is held as raws plus one
/// scale for the same reason [`crate::tick`] holds its band tables that way: a
/// constant table cannot go through a fallible constructor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TierBoundaries {
    floors: Vec<(MarketCapTier, i64)>,
    scale: u8,
}

impl TierBoundaries {
    /// Builds a floor table, refusing a non-positive floor, a mixed scale or a
    /// table that is not strictly descending.
    ///
    /// An out-of-order table would make a tier unreachable — the classifier
    /// walks the rows top to bottom and takes the first floor the cap clears —
    /// so the ordering is enforced once here instead of being re-checked at
    /// every classification. An empty table is legal and classifies every
    /// positive cap as [`MarketCapTier::Micro`], exactly as Python's empty
    /// tuple does; its scale is `0`.
    ///
    /// # Errors
    ///
    /// [`KernelError::MixedScale`] when two floors sit on different grids,
    /// [`KernelError::InvalidParameter`] for a non-positive or out-of-order
    /// floor.
    pub fn new(floors: &[(MarketCapTier, Money)]) -> Result<TierBoundaries, KernelError> {
        let scale = floors.first().map_or(0, |(_, floor)| floor.scale());
        let mut previous: Option<i64> = None;
        let mut rows: Vec<(MarketCapTier, i64)> = Vec::with_capacity(floors.len());
        for (tier, floor) in floors {
            if floor.scale() != scale {
                return Err(KernelError::MixedScale {
                    left: scale,
                    right: floor.scale(),
                });
            }
            if floor.raw() <= 0 {
                return Err(KernelError::InvalidParameter {
                    name: "floors_krw",
                    reason: format!("floor for {} must be positive", tier.code()),
                });
            }
            if let Some(previous) = previous
                && floor.raw() >= previous
            {
                return Err(KernelError::InvalidParameter {
                    name: "floors_krw",
                    reason: "floors must be strictly descending".to_string(),
                });
            }
            previous = Some(floor.raw());
            rows.push((*tier, floor.raw()));
        }
        Ok(TierBoundaries {
            floors: rows,
            scale,
        })
    }

    /// The floor table, descending, as raws at [`TierBoundaries::scale`].
    pub fn floors(&self) -> &[(MarketCapTier, i64)] {
        &self.floors
    }

    /// Scale the floors are expressed at.
    pub const fn scale(&self) -> u8 {
        self.scale
    }
}

impl Default for TierBoundaries {
    /// `_V2_KR_TIER_FLOORS_KRW`, in whole KRW (scale 0). The four constants
    /// satisfy the invariants by inspection, so no fallible path is needed.
    fn default() -> Self {
        TierBoundaries {
            floors: vec![
                (MarketCapTier::Mega, 280_000_000_000_000),
                (MarketCapTier::Large, 42_000_000_000_000),
                (MarketCapTier::Mid, 7_000_000_000_000),
                (MarketCapTier::Small, 700_000_000_000),
            ],
            scale: 0,
        }
    }
}

/// Market cap (KRW) → tier.
///
/// `None` or a non-positive cap is [`MarketCapTier::Unknown`]. Python also has
/// to reject NaN, `inf` and `bool` there; a [`Money`] cannot be any of those,
/// so those three guards are satisfied by the type rather than by a check.
///
/// # Errors
///
/// [`KernelError::MixedScale`] when the cap is not on the same grid as the
/// floors — comparing raw integers across two scales would silently misfile a
/// tier by a factor of ten.
pub fn classify_market_cap_tier(
    market_cap: Option<Money>,
    boundaries: &TierBoundaries,
) -> Result<MarketCapTier, KernelError> {
    let Some(cap) = market_cap else {
        return Ok(MarketCapTier::Unknown);
    };
    if cap.raw() <= 0 {
        return Ok(MarketCapTier::Unknown);
    }
    if cap.scale() != boundaries.scale() {
        return Err(KernelError::MixedScale {
            left: boundaries.scale(),
            right: cap.scale(),
        });
    }
    for (tier, floor) in boundaries.floors() {
        if cap.raw() >= *floor {
            return Ok(*tier);
        }
    }
    Ok(MarketCapTier::Micro)
}

// ── sizing configuration ─────────────────────────────────────────────────────

/// Sizing configuration.
///
/// `risk_per_trade_pct` and `max_position_pct` are reasoned defaults, not
/// V2-validated ones: they bound risk, they do not claim edge. Every field is
/// env-tunable on the Python side, which is why [`SizingParams::validate`]
/// exists — a zero or non-finite value here disables a guard silently rather
/// than loudly, so it is refused before it can size an order.
#[derive(Clone, Debug, PartialEq)]
pub struct SizingParams {
    /// Money at risk per trade, as a percent of equity. `0.5` is the
    /// literature prior (Qullamaggie envelope 0.25~1%); the conviction grade
    /// multiplier (A 1.5 / B 1.0 / C 0.5) rides on top, giving 0.75 / 0.5 /
    /// 0.25 %.
    pub risk_per_trade_pct: f64,
    /// Hard ceiling on one position's notional, as a percent of equity.
    pub max_position_pct: f64,
    /// Tier → ATR multiple for the initial stop. A tier that is absent from
    /// the table falls back to [`SizingParams::atr_mult_fallback`], exactly as
    /// Python's `dict.get(tier, fallback)` does.
    pub atr_mult_by_tier: BTreeMap<MarketCapTier, f64>,
    /// Multiple used for an unknown/absent tier — the V2 default `sl_atr_mult`.
    pub atr_mult_fallback: f64,
    /// How far below a support zone's low the stop may be placed, as an ATR
    /// multiple. Lowering-only: it can deepen the ATR stop, never lift it.
    pub zone_stop_buffer_atr: f64,
    /// How far below the structural level the structure stop sits, as an ATR
    /// multiple (`STOP_BUFFER_ATR`).
    pub structure_buffer_atr: f64,
    /// Minimum `entry − stop` distance on the structure path, as an ATR
    /// multiple (`STOP_MIN_ATR`). The tier path needs no floor — its multiples
    /// are already 1.0~2.5.
    pub stop_min_atr: f64,
    /// Ceiling on the order's share of the name's average daily turnover, in
    /// percent. It **reduces quantity**; it does not block the entry.
    pub max_participation_pct: f64,
}

impl Default for SizingParams {
    /// The Python dataclass defaults, which satisfy [`SizingParams::validate`]
    /// by inspection.
    fn default() -> Self {
        SizingParams {
            risk_per_trade_pct: 0.5,
            max_position_pct: 20.0,
            atr_mult_by_tier: default_atr_mult_by_tier(),
            atr_mult_fallback: 2.0,
            zone_stop_buffer_atr: 0.5,
            structure_buffer_atr: DEFAULT_STOP_BUFFER_ATR,
            stop_min_atr: DEFAULT_STOP_MIN_ATR,
            max_participation_pct: DEFAULT_MAX_PARTICIPATION_PCT,
        }
    }
}

/// `_V2_ATR_SL_MULT_BY_TIER` — the V2 `sup_mult_1` column. Smaller cap → wider
/// stop, matching KR microstructure. [`MarketCapTier::Unknown`] is deliberately
/// absent, so it rides the fallback.
pub fn default_atr_mult_by_tier() -> BTreeMap<MarketCapTier, f64> {
    BTreeMap::from([
        (MarketCapTier::Mega, 1.0),
        (MarketCapTier::Large, 1.2),
        (MarketCapTier::Mid, 1.5),
        (MarketCapTier::Small, 2.0),
        (MarketCapTier::Micro, 2.5),
    ])
}

impl SizingParams {
    /// Refuses a parameter that would disable a guard or produce a negative
    /// size.
    ///
    /// Python runs these checks in `__post_init__`; here they run in
    /// [`RiskSizer::new`], so a [`RiskSizer`] cannot exist over invalid
    /// parameters even though the fields are public. The three percent fields
    /// must be finite `> 0` (a zero risk budget sizes nothing, a NaN compares
    /// false against everything and silently disables its ceiling); the two
    /// buffers may be `0` (stop exactly at the level) but not negative, which
    /// would lift the stop *above* the level it is meant to sit under.
    ///
    /// # Errors
    ///
    /// [`KernelError::InvalidParameter`] naming the offending field.
    pub fn validate(&self) -> Result<(), KernelError> {
        for (name, value) in [
            ("risk_per_trade_pct", self.risk_per_trade_pct),
            ("max_position_pct", self.max_position_pct),
            ("max_participation_pct", self.max_participation_pct),
            ("atr_mult_fallback", self.atr_mult_fallback),
            ("stop_min_atr", self.stop_min_atr),
        ] {
            require_finite_positive(name, value)?;
        }
        for (name, value) in [
            ("zone_stop_buffer_atr", self.zone_stop_buffer_atr),
            ("structure_buffer_atr", self.structure_buffer_atr),
        ] {
            if !(value.is_finite() && value >= 0.0) {
                return Err(KernelError::InvalidParameter {
                    name,
                    reason: format!("must be a finite number >= 0, got {value}"),
                });
            }
        }
        Ok(())
    }
}

/// Refuses a value that is not finite and strictly positive.
fn require_finite_positive(name: &'static str, value: f64) -> Result<(), KernelError> {
    if !(value.is_finite() && value > 0.0) {
        return Err(KernelError::InvalidParameter {
            name,
            reason: format!("must be a finite number > 0, got {value}"),
        });
    }
    Ok(())
}

// ── sizing result vocabulary ─────────────────────────────────────────────────

/// What the stop was actually placed against — a cohort measurement axis.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize)]
pub enum StopBasis {
    /// Pure tier ATR multiple.
    #[serde(rename = "atr_tier")]
    AtrTier,
    /// Tier ATR, then deepened to a support zone's low minus its buffer.
    #[serde(rename = "atr_tier+floor")]
    AtrTierFloor,
    /// Structural level minus the structure buffer.
    #[serde(rename = "structure")]
    Structure,
    /// Structure path, then widened by the minimum-distance ATR floor.
    #[serde(rename = "structure+floor")]
    StructureFloor,
}

impl StopBasis {
    /// Every variant, in the order the sizing path can reach them.
    pub const ALL: [StopBasis; 4] = [
        StopBasis::AtrTier,
        StopBasis::AtrTierFloor,
        StopBasis::Structure,
        StopBasis::StructureFloor,
    ];

    /// Stable contract string — the exact token Python stamps.
    pub const fn code(self) -> &'static str {
        match self {
            StopBasis::AtrTier => "atr_tier",
            StopBasis::AtrTierFloor => "atr_tier+floor",
            StopBasis::Structure => "structure",
            StopBasis::StructureFloor => "structure+floor",
        }
    }
}

/// Which ceiling reduced the quantity.
///
/// When both bind, **both** are reported: overwriting one with the other would
/// later read as "the notional ceiling never bound".
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize)]
pub enum SizingCap {
    /// The single-position notional ceiling.
    #[serde(rename = "max_position")]
    MaxPosition,
    /// The ADV participation ceiling.
    #[serde(rename = "participation")]
    Participation,
    /// Both, in that order.
    #[serde(rename = "max_position+participation")]
    MaxPositionAndParticipation,
}

impl SizingCap {
    /// Every variant.
    pub const ALL: [SizingCap; 3] = [
        SizingCap::MaxPosition,
        SizingCap::Participation,
        SizingCap::MaxPositionAndParticipation,
    ];

    /// Stable contract string — the exact token Python stamps.
    pub const fn code(self) -> &'static str {
        match self {
            SizingCap::MaxPosition => "max_position",
            SizingCap::Participation => "participation",
            SizingCap::MaxPositionAndParticipation => "max_position+participation",
        }
    }
}

/// Why the sizer returned no position.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize)]
pub enum NoEntryReason {
    /// A price, ATR, equity or risk multiplier was non-finite or non-positive.
    #[serde(rename = "invalid_inputs")]
    InvalidInputs,
    /// The stop came out at or below zero — no valid long stop exists.
    #[serde(rename = "stop_below_zero")]
    StopBelowZero,
    /// The risk budget does not cover a single share at this stop distance.
    #[serde(rename = "risk_budget_below_one_share")]
    RiskBudgetBelowOneShare,
    /// The notional ceiling does not cover a single share.
    #[serde(rename = "notional_cap_below_one_share")]
    NotionalCapBelowOneShare,
    /// One share already exceeds the ADV participation ceiling — our minimum
    /// unit would corner the name's liquidity.
    #[serde(rename = "participation_cap_below_one_share")]
    ParticipationCapBelowOneShare,
}

impl NoEntryReason {
    /// Every variant.
    pub const ALL: [NoEntryReason; 5] = [
        NoEntryReason::InvalidInputs,
        NoEntryReason::StopBelowZero,
        NoEntryReason::RiskBudgetBelowOneShare,
        NoEntryReason::NotionalCapBelowOneShare,
        NoEntryReason::ParticipationCapBelowOneShare,
    ];

    /// Stable contract string — the exact token Python stamps.
    pub const fn code(self) -> &'static str {
        match self {
            NoEntryReason::InvalidInputs => "invalid_inputs",
            NoEntryReason::StopBelowZero => "stop_below_zero",
            NoEntryReason::RiskBudgetBelowOneShare => "risk_budget_below_one_share",
            NoEntryReason::NotionalCapBelowOneShare => "notional_cap_below_one_share",
            NoEntryReason::ParticipationCapBelowOneShare => "participation_cap_below_one_share",
        }
    }
}

/// Outcome of a sizing request.
///
/// `qty == 0` means "do not enter" and [`SizingResult::reason`] says why;
/// a caller's risk engine also refuses a sub-1 quantity on its own.
#[derive(Copy, Clone, Debug, PartialEq, Serialize)]
pub struct SizingResult {
    qty: i64,
    stop_loss: Price,
    stop_loss_stat: f64,
    atr_mult_used: f64,
    atr_mult_invalid: bool,
    per_share_risk: f64,
    risk_amount: f64,
    notional: Money,
    capped_by: Option<SizingCap>,
    reason: Option<NoEntryReason>,
    stop_basis: StopBasis,
    participation_pct: Option<f64>,
}

impl SizingResult {
    /// Shares to buy. `0` = no entry.
    pub const fn qty(&self) -> i64 {
        self.qty
    }

    /// The stop on the tick grid, rounded from [`SizingResult::stop_loss_stat`]
    /// under the request's [`RoundMode`]. On a refusal it is `0` at the entry's
    /// scale, as Python's `_no_entry` default is `0.0`.
    pub const fn stop_loss(&self) -> Price {
        self.stop_loss
    }

    /// The stop as Python computes it: the **unrounded** float, so a parity
    /// fixture can compare the two bit for bit. This — not the rounded price —
    /// is what [`SizingResult::per_share_risk`] and the quantity were derived
    /// from.
    pub const fn stop_loss_stat(&self) -> f64 {
        self.stop_loss_stat
    }

    /// ATR multiple actually applied.
    pub const fn atr_mult_used(&self) -> f64 {
        self.atr_mult_used
    }

    /// Whether the tier table held a non-finite or non-positive multiple and
    /// [`SizingParams::atr_mult_fallback`] was substituted. Python only writes
    /// this to a log line; a pure kernel has to return it, or the substitution
    /// is invisible to the caller.
    pub const fn atr_mult_invalid(&self) -> bool {
        self.atr_mult_invalid
    }

    /// `entry − stop`, the 1R distance the quantity was divided by.
    pub const fn per_share_risk(&self) -> f64 {
        self.per_share_risk
    }

    /// The risk budget, `equity × risk_per_trade_pct / 100 × risk_multiplier`
    /// (Python's `risk_amount_krw`).
    ///
    /// `f64` rather than [`Money`] on purpose: it exists only as the numerator
    /// of the quantity division, and snapping it to the money grid would change
    /// the quantity Python computes. It is a budget statistic, never a ledger
    /// amount.
    pub const fn risk_amount(&self) -> f64 {
        self.risk_amount
    }

    /// `qty × entry_price`, exact integer arithmetic on the entry's grid.
    pub const fn notional(&self) -> Money {
        self.notional
    }

    /// Which ceiling reduced the quantity, or `None` when the full 1R budget
    /// went in.
    pub const fn capped_by(&self) -> Option<SizingCap> {
        self.capped_by
    }

    /// Why there is no position, or `None` when there is one.
    pub const fn reason(&self) -> Option<NoEntryReason> {
        self.reason
    }

    /// What the stop was placed against.
    pub const fn stop_basis(&self) -> StopBasis {
        self.stop_basis
    }

    /// This order's share of the name's ADV, in percent, measured **after** any
    /// clip.
    ///
    /// `None` = no usable ADV was supplied, so the participation ceiling could
    /// not be applied and the quantity is whatever the other rules produced.
    /// Python spells the same fact `NaN`; this crate keeps absent absent rather
    /// than letting a NaN travel (`IMP-20-KERNEL.md` §5).
    pub const fn participation_pct(&self) -> Option<f64> {
        self.participation_pct
    }

    /// Whether a position was actually sized.
    pub const fn sizable(&self) -> bool {
        self.qty >= 1
    }
}

/// Exactly the facts [`RiskSizer::size_long`] reads.
///
/// Python takes the same values as keyword-only arguments; this struct is that
/// argument list. `stop_round_mode` is the one addition — see the module
/// header on why the grid placement is the caller's decision.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct SizingRequest {
    /// Intended entry price.
    pub entry_price: Price,
    /// ATR at the entry timeframe, in price units (a statistic, hence `f64`).
    pub atr: f64,
    /// Account equity the risk budget is a percent of.
    pub account_equity: Money,
    /// Market-cap tier that selects the ATR multiple.
    pub tier: MarketCapTier,
    /// Support zone low. When present, the stop may be **deepened** to
    /// `support_floor − zone_stop_buffer_atr × ATR` — never lifted. Mutually
    /// exclusive with `structure_stop`.
    pub support_floor: Option<Price>,
    /// Conviction/context multiplier applied to the risk **budget** only. The
    /// stop geometry is untouched by it (invariant).
    pub risk_multiplier: f64,
    /// Strategy structural stop level (e.g. an ORB range low). When present
    /// and below the entry, the stop is `structure_stop − structure_buffer_atr
    /// × ATR`, then subject to the minimum-distance ATR floor. Mutually
    /// exclusive with `support_floor`.
    pub structure_stop: Option<Price>,
    /// The name's average daily turnover, from [`average_daily_turnover`].
    /// `None` or a non-positive value means the producer is absent: the
    /// participation ceiling is then not applied and that fact is reported,
    /// rather than the quantity being quietly reduced or the entry blocked.
    pub avg_daily_turnover: Option<f64>,
    /// How the unrounded stop is placed back on the tick grid.
    pub stop_round_mode: RoundMode,
}

impl SizingRequest {
    /// A request with Python's defaults: tier [`DEFAULT_TIER`], risk multiplier
    /// `1.0`, no support floor, no structure stop, no ADV.
    pub const fn new(
        entry_price: Price,
        atr: f64,
        account_equity: Money,
        stop_round_mode: RoundMode,
    ) -> SizingRequest {
        SizingRequest {
            entry_price,
            atr,
            account_equity,
            tier: DEFAULT_TIER,
            support_floor: None,
            risk_multiplier: 1.0,
            structure_stop: None,
            avg_daily_turnover: None,
            stop_round_mode,
        }
    }
}

/// The facts a refusal carries — Python's `_no_entry` keyword arguments.
struct Refusal {
    atr_mult: f64,
    atr_mult_invalid: bool,
    stop_loss: Price,
    stop_loss_stat: f64,
    per_share_risk: f64,
    risk_amount: f64,
}

impl Refusal {
    /// A refusal before any stop was computed (Python's defaults: `0.0`).
    fn empty(atr_mult: f64, atr_mult_invalid: bool, scale: u8) -> Result<Refusal, KernelError> {
        Ok(Refusal {
            atr_mult,
            atr_mult_invalid,
            stop_loss: Fixed::new(0, scale)?,
            stop_loss_stat: 0.0,
            per_share_risk: 0.0,
            risk_amount: 0.0,
        })
    }

    /// The zero-quantity result. `stop_basis` stays [`StopBasis::AtrTier`] and
    /// `participation_pct` absent, exactly as Python's `_no_entry` leaves the
    /// two additive-default fields even when the structure path ran.
    fn into_result(self, reason: NoEntryReason) -> Result<SizingResult, KernelError> {
        Ok(SizingResult {
            qty: 0,
            stop_loss: self.stop_loss,
            stop_loss_stat: self.stop_loss_stat,
            atr_mult_used: self.atr_mult,
            atr_mult_invalid: self.atr_mult_invalid,
            per_share_risk: self.per_share_risk,
            risk_amount: self.risk_amount,
            notional: Fixed::new(0, self.stop_loss.scale())?,
            capped_by: None,
            reason: Some(reason),
            stop_basis: StopBasis::AtrTier,
            participation_pct: None,
        })
    }
}

/// ATR-based initial stop and risk-budget-fixed quantity.
///
/// Holds validated [`SizingParams`]; the sizing itself is pure.
#[derive(Clone, Debug, PartialEq)]
pub struct RiskSizer {
    params: SizingParams,
}

impl RiskSizer {
    /// Builds a sizer over validated parameters.
    ///
    /// # Errors
    ///
    /// Whatever [`SizingParams::validate`] refuses.
    pub fn new(params: SizingParams) -> Result<RiskSizer, KernelError> {
        params.validate()?;
        Ok(RiskSizer { params })
    }

    /// Read-only access to the configuration.
    pub const fn params(&self) -> &SizingParams {
        &self.params
    }

    /// Tier → ATR multiple, with the fallback for an absent or broken entry.
    ///
    /// Returns `(multiple, substituted)`. A non-positive or non-finite table
    /// entry would give a zero or negative stop distance — a division by zero
    /// at sizing, or a stop at/above the entry — so the validated fallback is
    /// substituted and the substitution is reported.
    fn atr_mult(&self, tier: MarketCapTier) -> (f64, bool) {
        let mult = self
            .params
            .atr_mult_by_tier
            .get(&tier)
            .copied()
            .unwrap_or(self.params.atr_mult_fallback);
        if !mult.is_finite() || mult <= 0.0 {
            return (self.params.atr_mult_fallback, true);
        }
        (mult, false)
    }

    /// `(stop_loss, qty)` for a long entry under a fixed money-at-risk budget.
    ///
    /// The order of operations is Python's, term for term, because the port has
    /// to reproduce the quantity exactly:
    ///
    /// 1. stop = `entry − atr_mult × ATR`, then the structure **or** support
    ///    branch may move it *down*;
    /// 2. `per_share_risk = entry − stop` — recomputed from the **actual**
    ///    stop, so a deepened stop shrinks the quantity instead of overspending
    ///    the budget;
    /// 3. `qty = floor(risk_budget / per_share_risk)`;
    /// 4. the notional ceiling, then the participation ceiling — both reduce
    ///    only, so the result is a `min()`, and this order makes the
    ///    participation stamp read on the **final** quantity.
    ///
    /// # Errors
    ///
    /// [`KernelError::InvalidParameter`] when `structure_stop` and
    /// `support_floor` are both supplied (the caller picks one by the
    /// strategy's stop source — supplying both is a design conflict, not a
    /// precedence question); [`KernelError::MixedScale`] when a supplied level
    /// is not on the entry's grid; [`KernelError::Overflow`] or
    /// [`KernelError::NonFinite`] when a quantity, the notional or the grid
    /// placement leaves the representable range.
    pub fn size_long(&self, req: &SizingRequest) -> Result<SizingResult, KernelError> {
        if req.structure_stop.is_some() && req.support_floor.is_some() {
            return Err(KernelError::InvalidParameter {
                name: "structure_stop",
                reason: "structure_stop and support_floor are mutually exclusive \
                         (caller picks one by strategy stop_source)"
                    .to_string(),
            });
        }
        let scale = req.entry_price.scale();
        for level in [req.support_floor, req.structure_stop]
            .into_iter()
            .flatten()
        {
            if level.scale() != scale {
                return Err(KernelError::MixedScale {
                    left: scale,
                    right: level.scale(),
                });
            }
        }

        let (atr_mult, atr_mult_invalid) = self.atr_mult(req.tier);

        // Boundary cases first (IMP-CODE-RULES §11): NaN is unordered, so every
        // `<= 0` comparison against it is false and a feed gap would slip past
        // a bare sign check and blow up in the floor() below. A `Fixed` price
        // or equity cannot be NaN/inf, so only the two float inputs need the
        // finiteness guard; the sign guards still apply to all four.
        let entry = to_f64(req.entry_price);
        let equity = to_f64(req.account_equity);
        if !req.atr.is_finite()
            || !req.risk_multiplier.is_finite()
            || entry <= 0.0
            || req.atr <= 0.0
            || equity <= 0.0
            || req.risk_multiplier <= 0.0
        {
            return Refusal::empty(atr_mult, atr_mult_invalid, scale)?
                .into_result(NoEntryReason::InvalidInputs);
        }

        let stop_distance = atr_mult * req.atr;
        let mut stop_loss = entry - stop_distance;
        let mut stop_basis = StopBasis::AtrTier;

        if let Some(structure_stop) = req.structure_stop {
            let structural = to_f64(structure_stop);
            // A structural level at or above the entry is not a stop; ignore it
            // and keep the tier ATR stop.
            if structural > 0.0 && structural < entry {
                stop_loss = structural - self.params.structure_buffer_atr * req.atr;
                stop_basis = StopBasis::Structure;
                // Minimum-distance floor, structure path only — the tier path's
                // 1.0~2.5 multiples are already past it. The floor *distance*
                // is the shared kernel
                // ([`stop_atr_floor_distance`], the same rule the scanner's
                // displayed stop and the US plan use); the widen-only `min` is
                // spelled out here rather than going through
                // `apply_stop_atr_floor`, whose contract takes two grid prices:
                // this stop is deliberately off-grid, and rounding it to call
                // the wrapper would decide the comparison on a different number
                // than Python compares. Same operations, same order, so the
                // value is identical.
                let floor_distance =
                    stop_atr_floor_distance(Some(req.atr), self.params.stop_min_atr);
                if floor_distance > 0.0 {
                    let floor_stop = entry - floor_distance;
                    if floor_stop < stop_loss {
                        stop_loss = floor_stop;
                        stop_basis = StopBasis::StructureFloor;
                    }
                }
            }
        } else if let Some(support_floor) = req.support_floor {
            let support = to_f64(support_floor);
            // A zone above the entry is not support; ignore it.
            if support > 0.0 && support < entry {
                let floored = support - self.params.zone_stop_buffer_atr * req.atr;
                // Lowering-only: adopted only when it is deeper than the ATR
                // stop. This is the choice of an *initial* stop, so it does not
                // touch the raise-only invariant.
                if floored < stop_loss {
                    stop_loss = floored;
                    stop_basis = StopBasis::AtrTierFloor;
                }
            }
        }

        if stop_loss <= 0.0 {
            // ATR (or the zone floor) is so deep the stop lands at or below
            // zero — no valid long stop exists.
            return Refusal::empty(atr_mult, atr_mult_invalid, scale)?
                .into_result(NoEntryReason::StopBelowZero);
        }

        let per_share_risk = entry - stop_loss;
        // The conviction multiplier scales the **budget** only; the stop
        // geometry above is invariant to it.
        let risk_amount = equity * self.params.risk_per_trade_pct / 100.0 * req.risk_multiplier;
        let raw_qty = floor_to_i64(risk_amount / per_share_risk, "qty")?;

        let stop_price = round_price(stop_loss, scale, req.stop_round_mode)?;
        let refusal = || Refusal {
            atr_mult,
            atr_mult_invalid,
            stop_loss: stop_price,
            stop_loss_stat: stop_loss,
            per_share_risk,
            risk_amount,
        };

        if raw_qty < 1 {
            return refusal().into_result(NoEntryReason::RiskBudgetBelowOneShare);
        }

        // Notional ceiling: one position never exceeds max_position_pct of
        // equity.
        let max_notional = equity * self.params.max_position_pct / 100.0;
        let mut qty = raw_qty;
        let mut capped_by: Option<SizingCap> = None;
        if qty as f64 * entry > max_notional {
            qty = floor_to_i64(max_notional / entry, "qty")?;
            capped_by = Some(SizingCap::MaxPosition);
            if qty < 1 {
                return refusal().into_result(NoEntryReason::NotionalCapBelowOneShare);
            }
        }

        // Participation ceiling, after the notional one: both only reduce, so
        // the result is a min() either way, and this order makes the stamp
        // below read on the final quantity. No usable ADV = no clip and an
        // absent stamp, never a silent reduction.
        let mut participation_pct: Option<f64> = None;
        if let Some(adv) = req.avg_daily_turnover
            && adv.is_finite()
            && adv > 0.0
        {
            let liquidity = compute_liquidity_cap(
                qty as f64 * entry,
                adv,
                self.params.max_participation_pct,
                None,
            )?;
            if liquidity.capped_notional() < qty as f64 * entry {
                qty = floor_to_i64(liquidity.capped_notional() / entry, "qty")?;
                // Both ceilings are kept when both bind.
                capped_by = Some(if capped_by.is_some() {
                    SizingCap::MaxPositionAndParticipation
                } else {
                    SizingCap::Participation
                });
                if qty < 1 {
                    // One share alone corners the name's liquidity. No entry —
                    // the ceiling is not quietly exceeded.
                    return refusal().into_result(NoEntryReason::ParticipationCapBelowOneShare);
                }
            }
            participation_pct = Some(qty as f64 * entry / adv * 100.0);
        }

        Ok(SizingResult {
            qty,
            stop_loss: stop_price,
            stop_loss_stat: stop_loss,
            atr_mult_used: atr_mult,
            atr_mult_invalid,
            per_share_risk,
            risk_amount,
            notional: notional_of(qty, req.entry_price)?,
            capped_by,
            reason: None,
            stop_basis,
            participation_pct,
        })
    }
}

/// `qty × price` on the price's own grid, in exact integer arithmetic.
///
/// Python multiplies two floats here. The integer product is exact instead of
/// nearly exact, and it is the figure a ledger would carry, so it is the one
/// the result reports; the `f64` product still drives the ceiling comparisons
/// above, where Python's operation order has to be preserved.
fn notional_of(qty: i64, price: Price) -> Result<Money, KernelError> {
    let raw = price.raw().checked_mul(qty).ok_or(KernelError::Overflow)?;
    Fixed::new(raw, price.scale()).map_err(KernelError::from)
}

/// `floor(value)` as an `i64`, refusing NaN/inf and anything outside the range.
///
/// Python's `math.floor` yields an unbounded `int`; an `i64` quantity cannot,
/// so a quantity that large is refused rather than wrapped.
fn floor_to_i64(value: f64, name: &'static str) -> Result<i64, KernelError> {
    let floored = value.floor();
    if !floored.is_finite() {
        return Err(KernelError::NonFinite(name));
    }
    if !(I64_MIN_F64..I64_BOUND_F64).contains(&floored) {
        return Err(KernelError::Overflow);
    }
    Ok(floored as i64)
}

/// Places a statistic back on the tick grid at `scale` under `mode`.
fn round_price(value: f64, scale: u8, mode: RoundMode) -> Result<Price, KernelError> {
    let scaled = value * scale_factor(scale);
    if !scaled.is_finite() {
        return Err(KernelError::NonFinite("stop_loss"));
    }
    let rounded = match mode {
        RoundMode::Down => scaled.floor(),
        RoundMode::Up => scaled.ceil(),
        RoundMode::Nearest => scaled.round(),
    };
    if !(I64_MIN_F64..I64_BOUND_F64).contains(&rounded) {
        return Err(KernelError::Overflow);
    }
    Fixed::new(rounded as i64, scale).map_err(KernelError::from)
}

// ── average daily turnover ───────────────────────────────────────────────────

/// Where an ADV figure's session values came from.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize)]
pub enum AdvBasis {
    /// Every session used the exchange's reported traded value.
    #[serde(rename = "official")]
    Official,
    /// Some sessions official, the rest `close × volume`.
    #[serde(rename = "mixed")]
    Mixed,
    /// Every session approximated as `close × volume`.
    #[serde(rename = "proxy")]
    Proxy,
    /// No usable figure — sample short, or a session's inputs unusable.
    #[serde(rename = "unavailable")]
    Unavailable,
}

impl AdvBasis {
    /// Every variant.
    pub const ALL: [AdvBasis; 4] = [
        AdvBasis::Official,
        AdvBasis::Mixed,
        AdvBasis::Proxy,
        AdvBasis::Unavailable,
    ];

    /// Stable contract string — the exact token Python stamps.
    pub const fn code(self) -> &'static str {
        match self {
            AdvBasis::Official => "official",
            AdvBasis::Mixed => "mixed",
            AdvBasis::Proxy => "proxy",
            AdvBasis::Unavailable => "unavailable",
        }
    }
}

/// An N-session average traded value and its provenance.
#[derive(Copy, Clone, Debug, PartialEq, Serialize)]
pub struct AdvEstimate {
    value: Option<f64>,
    basis: AdvBasis,
    official_days: u32,
    proxy_days: u32,
}

impl AdvEstimate {
    /// The average traded value, or `None` when it could not be computed.
    /// Python spells the same fact `NaN`; it is never `0`.
    pub const fn value(&self) -> Option<f64> {
        self.value
    }

    /// What the session values rest on.
    pub const fn basis(&self) -> AdvBasis {
        self.basis
    }

    /// Sessions taken from the exchange's reported traded value.
    pub const fn official_days(&self) -> u32 {
        self.official_days
    }

    /// Sessions approximated as `close × volume`.
    pub const fn proxy_days(&self) -> u32 {
        self.proxy_days
    }

    /// The unavailable answer, with no days counted — Python's early returns.
    const fn unavailable() -> AdvEstimate {
        AdvEstimate {
            value: None,
            basis: AdvBasis::Unavailable,
            official_days: 0,
            proxy_days: 0,
        }
    }
}

/// Completed daily bars → the N-session average traded value plus provenance.
///
/// Per session the value is the bar's **reported traded value**
/// ([`Bar::turnover`]) when the provider supplied a positive one, and
/// `close × volume` otherwise. The distinction matters across a split or a
/// merge, where an adjusted close multiplied by a raw volume distorts the
/// figure by the adjustment factor, while the reported traded value is the
/// money that actually changed hands and is adjustment-independent.
///
/// The estimate is in money units. A reported traded value sits on the bar's
/// price grid (the lake's `turnover` column at `price_scale`): it is read off
/// that grid as the proxy's close is — at scale 4 a raw 12,345,670,000 is
/// 1,234,567 — never summed raw beside proxy sessions in money.
///
/// Fewer bars than `window` gives [`AdvBasis::Unavailable`], not the mean of
/// what is there: the "average" of a three-day listing is not an average, and a
/// participation ceiling computed from it would be a number with nothing behind
/// it.
///
/// Look-ahead is structurally zero — the only sessions read are the bars handed
/// in.
pub fn average_daily_turnover(bars: &[Bar], window: usize) -> AdvEstimate {
    if window < 1 {
        return AdvEstimate::unavailable();
    }
    if bars.len() < window {
        return AdvEstimate::unavailable();
    }
    let recent = &bars[bars.len() - window..];
    let mut total = 0.0_f64;
    let mut official_days = 0_u32;
    let mut proxy_days = 0_u32;
    for bar in recent {
        // A `Bar` cannot carry a non-finite close or a negative volume — that is
        // refused at construction — so only the positive-close guard remains.
        if bar.close().raw() <= 0 {
            return AdvEstimate::unavailable();
        }
        match bar.turnover() {
            Some(turnover) if turnover > 0 => {
                total += turnover as f64 / scale_factor(bar.price_scale());
                official_days += 1;
            }
            _ => {
                total += to_f64(bar.close()) * bar.volume() as f64;
                proxy_days += 1;
            }
        }
    }
    let average = total / recent.len() as f64;
    if !(average.is_finite() && average > 0.0) {
        return AdvEstimate::unavailable();
    }
    let basis = if official_days > 0 && proxy_days == 0 {
        AdvBasis::Official
    } else if official_days > 0 {
        AdvBasis::Mixed
    } else {
        AdvBasis::Proxy
    };
    AdvEstimate {
        value: Some(average),
        basis,
        official_days,
        proxy_days,
    }
}

// ── final size multiplier (STR-14) ───────────────────────────────────────────

/// The neutral multiplier. Absence is neutral, never a penalty.
const SIZE_MULT_NEUTRAL: f64 = 1.0;

/// Setup archetype, the `StrategySpec.archetype` vocabulary.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize)]
pub enum Archetype {
    /// Breakout — the only archetype with its own regime damping row.
    #[serde(rename = "BREAKOUT")]
    Breakout,
    /// Reclaim.
    #[serde(rename = "RECLAIM")]
    Reclaim,
    /// Pullback.
    #[serde(rename = "PULLBACK")]
    Pullback,
}

impl Archetype {
    /// Every variant (`strategy_spec._ARCHETYPES`).
    pub const ALL: [Archetype; 3] = [Archetype::Breakout, Archetype::Reclaim, Archetype::Pullback];

    /// Stable contract string.
    pub const fn code(self) -> &'static str {
        match self {
            Archetype::Breakout => "BREAKOUT",
            Archetype::Reclaim => "RECLAIM",
            Archetype::Pullback => "PULLBACK",
        }
    }
}

/// Market regime state (`compute_trend_state` output vocabulary).
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize)]
pub enum RegimeState {
    /// Uptrend — no damping.
    #[serde(rename = "bull")]
    Bull,
    /// Range.
    #[serde(rename = "sideways")]
    Sideways,
    /// Downtrend.
    #[serde(rename = "bear")]
    Bear,
}

impl RegimeState {
    /// Every variant.
    pub const ALL: [RegimeState; 3] = [RegimeState::Bull, RegimeState::Sideways, RegimeState::Bear];

    /// Stable contract string.
    pub const fn code(self) -> &'static str {
        match self {
            RegimeState::Bull => "bull",
            RegimeState::Sideways => "sideways",
            RegimeState::Bear => "bear",
        }
    }
}

/// Parameters of the eight-axis multiplier chain (`STRATEGY.md` §5-3).
///
/// [`Default`] reproduces the Python dataclass defaults. The first four axes
/// were carried over verbatim from the old `entry.conviction.ContextMultParams`
/// chain; the last four are the multipliers `STRATEGY.md` declared but no code
/// applied (rr §5-1, market band §1, drawdown §8, loss streak §8).
#[derive(Copy, Clone, Debug, PartialEq, Serialize)]
pub struct SizeMultParams {
    /// Annualised volatility the vol-targeting axis aims at, in percent.
    pub vol_target_annual_pct: f64,
    /// Lower clamp of the vol-targeting multiplier — 1.0: a volatile name is
    /// not sized down (대표님 2026-10-05: volatility is the opportunity, not a
    /// reason to shrink; the stop distance already sets the 1R quantity).
    pub vol_mult_lo: f64,
    /// Upper clamp of the vol-targeting multiplier.
    pub vol_mult_hi: f64,
    /// Breakout in a bear regime.
    pub regime_mult_bear_breakout: f64,
    /// Breakout in a sideways regime.
    pub regime_mult_sideways_breakout: f64,
    /// Any other archetype in a bear regime.
    pub regime_mult_bear_other: f64,
    /// Any other archetype in a sideways regime.
    pub regime_mult_sideways_other: f64,
    /// RSI above which the overheat ramp starts.
    pub rsi_overheat_start: f64,
    /// RSI at which the overheat ramp reaches its floor.
    pub rsi_overheat_full: f64,
    /// Floor of the overheat multiplier.
    pub overheat_mult_floor: f64,
    /// Lower edge of the damped R:R band (inclusive).
    pub rr_band_lo: f64,
    /// Upper edge of the damped R:R band (exclusive).
    pub rr_band_hi: f64,
    /// Multiplier inside `[rr_band_lo, rr_band_hi)`.
    pub rr_mult_band: f64,
    /// Multiplier when the KR:US allocation band is breached.
    pub market_band_mult: f64,
    /// Cumulative drawdown, in percent, at which the drawdown axis engages.
    pub drawdown_trigger_pct: f64,
    /// Multiplier once the drawdown trigger is reached.
    pub drawdown_mult: f64,
    /// Consecutive losses at which the streak axis engages.
    pub loss_streak_trigger: i64,
    /// Multiplier once the streak trigger is reached.
    pub loss_streak_mult: f64,
    /// Lower clamp of the whole chain.
    pub chain_clamp_lo: f64,
    /// Upper clamp of the whole chain.
    pub chain_clamp_hi: f64,
}

impl Default for SizeMultParams {
    /// The Python dataclass defaults (`vol_mult_lo` 1.0 since 2026-10-05, both
    /// sides), which satisfy [`SizeMultParams::validate`] by inspection.
    fn default() -> Self {
        SizeMultParams {
            vol_target_annual_pct: 12.0,
            vol_mult_lo: 1.0,
            vol_mult_hi: 1.5,
            regime_mult_bear_breakout: 0.6,
            regime_mult_sideways_breakout: 0.8,
            regime_mult_bear_other: 0.8,
            regime_mult_sideways_other: 0.9,
            rsi_overheat_start: 70.0,
            rsi_overheat_full: 85.0,
            overheat_mult_floor: 0.6,
            rr_band_lo: 1.5,
            rr_band_hi: 3.0,
            rr_mult_band: 0.5,
            market_band_mult: 0.5,
            drawdown_trigger_pct: 8.0,
            drawdown_mult: 0.5,
            loss_streak_trigger: 5,
            loss_streak_mult: 0.5,
            chain_clamp_lo: 0.25,
            chain_clamp_hi: 2.0,
        }
    }
}

impl SizeMultParams {
    /// Refuses a parameter set that would invert, hard-block or invert-sign the
    /// chain.
    ///
    /// Python validates in `__post_init__`; here the check runs at the entry of
    /// [`final_size_multiplier`], the one function that reads these fields, so
    /// a struct literal cannot bypass it.
    ///
    /// The rules, verbatim: every listed value finite `> 0`; neither clamp pair
    /// inverted; `rsi_overheat_start < rsi_overheat_full`; the overheat floor in
    /// `(0, 1]`; the two breakout regime multipliers `>= 0.5` (a regime axis
    /// must stay a soft damper — turning it into a hard gate would drop whole
    /// regimes out of the sample); `rr_band_lo < rr_band_hi`; the four soft
    /// multipliers in `(0, 1]` (`0` is a hard block, which only the risk
    /// engine's gates may do, and `> 1` would mean a penalty *increases* size);
    /// `loss_streak_trigger >= 1`.
    ///
    /// # Errors
    ///
    /// [`KernelError::InvalidParameter`] naming the offending field or rule.
    pub fn validate(&self) -> Result<(), KernelError> {
        for (name, value) in [
            ("vol_target_annual_pct", self.vol_target_annual_pct),
            ("vol_mult_lo", self.vol_mult_lo),
            ("vol_mult_hi", self.vol_mult_hi),
            ("regime_mult_bear_breakout", self.regime_mult_bear_breakout),
            (
                "regime_mult_sideways_breakout",
                self.regime_mult_sideways_breakout,
            ),
            ("regime_mult_bear_other", self.regime_mult_bear_other),
            (
                "regime_mult_sideways_other",
                self.regime_mult_sideways_other,
            ),
            ("rsi_overheat_start", self.rsi_overheat_start),
            ("rsi_overheat_full", self.rsi_overheat_full),
            ("overheat_mult_floor", self.overheat_mult_floor),
            ("rr_band_lo", self.rr_band_lo),
            ("rr_band_hi", self.rr_band_hi),
            ("rr_mult_band", self.rr_mult_band),
            ("market_band_mult", self.market_band_mult),
            ("drawdown_trigger_pct", self.drawdown_trigger_pct),
            ("drawdown_mult", self.drawdown_mult),
            ("loss_streak_mult", self.loss_streak_mult),
            ("chain_clamp_lo", self.chain_clamp_lo),
            ("chain_clamp_hi", self.chain_clamp_hi),
        ] {
            require_finite_positive(name, value)?;
        }
        if self.vol_mult_lo > self.vol_mult_hi || self.chain_clamp_lo > self.chain_clamp_hi {
            return Err(KernelError::InvalidParameter {
                name: "chain_clamp_lo",
                reason: "clamp bounds inverted".to_string(),
            });
        }
        // Both were proved finite by the loop above, so `>=` is exactly
        // Python's `not (start < full)` — no NaN can reach this comparison.
        if self.rsi_overheat_start >= self.rsi_overheat_full {
            return Err(KernelError::InvalidParameter {
                name: "rsi_overheat_start",
                reason: "must be < rsi_overheat_full".to_string(),
            });
        }
        if !(self.overheat_mult_floor > 0.0 && self.overheat_mult_floor <= 1.0) {
            return Err(KernelError::InvalidParameter {
                name: "overheat_mult_floor",
                reason: "must be in (0, 1]".to_string(),
            });
        }
        for (name, value) in [
            ("regime_mult_bear_breakout", self.regime_mult_bear_breakout),
            (
                "regime_mult_sideways_breakout",
                self.regime_mult_sideways_breakout,
            ),
        ] {
            if value < 0.5 - 1e-9 {
                return Err(KernelError::InvalidParameter {
                    name,
                    reason: "must be >= 0.5 (soft-only floor)".to_string(),
                });
            }
        }
        // Finite by the loop above, as with the RSI pair.
        if self.rr_band_lo >= self.rr_band_hi {
            return Err(KernelError::InvalidParameter {
                name: "rr_band_lo",
                reason: "must be < rr_band_hi".to_string(),
            });
        }
        for (name, value) in [
            ("rr_mult_band", self.rr_mult_band),
            ("market_band_mult", self.market_band_mult),
            ("drawdown_mult", self.drawdown_mult),
            ("loss_streak_mult", self.loss_streak_mult),
        ] {
            if !(value > 0.0 && value <= 1.0) {
                return Err(KernelError::InvalidParameter {
                    name,
                    reason: format!("must be in (0, 1], got {value}"),
                });
            }
        }
        if self.loss_streak_trigger < 1 {
            return Err(KernelError::InvalidParameter {
                name: "loss_streak_trigger",
                reason: format!("must be an int >= 1, got {}", self.loss_streak_trigger),
            });
        }
        Ok(())
    }
}

/// The eight axes of the multiplier chain. Every one is caller-computed —
/// this function fetches nothing.
///
/// `None` is "not known" and multiplies by `1.0`. Absence is never turned into
/// a penalty, and a penalty is never fabricated from a missing producer.
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct SizeMultInputs {
    /// Conviction grade multiplier (A 1.5 / B 1.0 / C 0.5).
    ///
    /// `None` = no grade was produced → neutral. A **broken** value
    /// (non-finite, zero, negative) is a different fact: it was produced and it
    /// is damaged, so it is not demoted to neutral but clamped to
    /// [`SizeMultParams::chain_clamp_lo`], with
    /// [`SizeMultBreakdown::grade_mult_invalid`] set.
    pub grade_mult: Option<f64>,
    /// Setup archetype. `None` = playbook not registered → no regime damping.
    pub archetype: Option<Archetype>,
    /// Market regime. `None` = unclassified (warmup short) → neutral.
    pub regime_state: Option<RegimeState>,
    /// Realised annualised volatility, percent. `None`/non-positive = no
    /// vol-targeting.
    pub realized_vol_annual_pct: Option<f64>,
    /// Wilder RSI at the entry tick. `None` = feed not wired.
    pub rsi_14: Option<f64>,
    /// Planned R:R. `None` = no target (trail mode) → neutral.
    pub rr_ratio: Option<f64>,
    /// Whether the KR:US allocation band holds. `None` = producer not wired.
    pub market_band_ok: Option<bool>,
    /// Cumulative drawdown from the high, percent, positive convention.
    pub cumulative_drawdown_pct: Option<f64>,
    /// Consecutive losing exits immediately before this entry.
    pub loss_streak: Option<i64>,
}

/// Per-axis decomposition of the chain, plus the raw and clamped products.
///
/// Python returns the same ten numbers as a `dict`; [`SizeMultBreakdown::axes`]
/// reproduces that mapping in insertion order, because the ledger
/// (`EntryEvalRow.context_mults`) is keyed by those exact strings.
#[derive(Copy, Clone, Debug, PartialEq, Serialize)]
pub struct SizeMultBreakdown {
    /// Conviction grade axis.
    pub grade_mult: f64,
    /// Vol-targeting axis.
    pub vol_mult: f64,
    /// Regime damping axis.
    pub regime_mult: f64,
    /// RSI overheat axis.
    pub overheat_mult: f64,
    /// R:R band axis.
    pub rr_mult: f64,
    /// KR:US allocation band axis.
    pub market_band_mult: f64,
    /// Cumulative drawdown axis.
    pub drawdown_mult: f64,
    /// Loss streak axis.
    pub streak_mult: f64,
    /// Product of the eight axes, before clamping.
    pub raw_multiplier: f64,
    /// The clamped product — the value the sizer is handed.
    pub final_multiplier: f64,
    /// Whether `grade_mult` arrived broken and was clamped rather than read.
    /// Python only writes this to a `log.warning`; a pure kernel returns it.
    pub grade_mult_invalid: bool,
}

impl SizeMultBreakdown {
    /// The ten ledger keys and their values, in Python's dict order.
    pub const fn axes(&self) -> [(&'static str, f64); 10] {
        [
            ("grade_mult", self.grade_mult),
            ("vol_mult", self.vol_mult),
            ("regime_mult", self.regime_mult),
            ("overheat_mult", self.overheat_mult),
            ("rr_mult", self.rr_mult),
            ("market_band_mult", self.market_band_mult),
            ("drawdown_mult", self.drawdown_mult),
            ("streak_mult", self.streak_mult),
            ("raw_multiplier", self.raw_multiplier),
            ("final_multiplier", self.final_multiplier),
        ]
    }
}

/// Whether an optional statistic is present, finite and strictly positive
/// (`_pos_finite`).
fn pos_finite(value: Option<f64>) -> bool {
    matches!(value, Some(v) if v.is_finite() && v > 0.0)
}

/// The eight-axis multiplier chain — the one place sizing multiplication
/// happens.
///
/// `final = clamp(grade × vol × regime × overheat × rr × market_band × dd ×
/// streak, lo, hi)` (`STRATEGY.md` §5-3). No axis can drive the product to `0`:
/// hard blocking belongs to the risk engine's gates, not to a size multiplier.
///
/// Grade multipliers themselves (A/B/C) are a setup-quality judgement owned by
/// a higher layer; only the already-computed value arrives here, so this kernel
/// stays free of strategy vocabulary.
///
/// # Errors
///
/// Whatever [`SizeMultParams::validate`] refuses.
pub fn final_size_multiplier(
    inputs: &SizeMultInputs,
    params: &SizeMultParams,
) -> Result<(f64, SizeMultBreakdown), KernelError> {
    params.validate()?;

    // Absent and broken are separated. The older code demoted both to 1.0, so a
    // damaged conviction was indistinguishable from a healthy grade B.
    let mut grade_mult_invalid = false;
    let grade_mult = match inputs.grade_mult {
        None => SIZE_MULT_NEUTRAL,
        Some(value) if pos_finite(Some(value)) => value,
        Some(_) => {
            grade_mult_invalid = true;
            params.chain_clamp_lo
        }
    };

    let mut vol_mult = SIZE_MULT_NEUTRAL;
    if let Some(realized) = inputs.realized_vol_annual_pct
        && pos_finite(Some(realized))
    {
        vol_mult = (params.vol_target_annual_pct / realized)
            .max(params.vol_mult_lo)
            .min(params.vol_mult_hi);
    }

    // The regime axis lives here and nowhere else, so it cannot be counted
    // twice against the grade axis. An unknown archetype damps nothing.
    let mut regime_mult = SIZE_MULT_NEUTRAL;
    match inputs.archetype {
        Some(Archetype::Breakout) => match inputs.regime_state {
            Some(RegimeState::Bear) => regime_mult = params.regime_mult_bear_breakout,
            Some(RegimeState::Sideways) => regime_mult = params.regime_mult_sideways_breakout,
            _ => {}
        },
        Some(_) => match inputs.regime_state {
            Some(RegimeState::Bear) => regime_mult = params.regime_mult_bear_other,
            Some(RegimeState::Sideways) => regime_mult = params.regime_mult_sideways_other,
            _ => {}
        },
        None => {}
    }

    // RSI overheat: neutral at or below the start, the floor at or above full,
    // linear between. A different measurement from the grade axis's chase
    // penalty — this one is momentum overheat.
    let mut overheat_mult = SIZE_MULT_NEUTRAL;
    if let Some(rsi) = inputs.rsi_14
        && rsi.is_finite()
        && rsi > params.rsi_overheat_start
    {
        let fraction = ((rsi - params.rsi_overheat_start)
            / (params.rsi_overheat_full - params.rsi_overheat_start))
            .min(1.0);
        overheat_mult = 1.0 - fraction * (1.0 - params.overheat_mult_floor);
    }

    // §5-1 R:R: damped inside `[lo, hi)`, neutral at or above `hi`. Below `lo`
    // the risk engine's absolute floor already refuses the trade, so nothing is
    // shaved here — one offence, one penalty.
    let mut rr_mult = SIZE_MULT_NEUTRAL;
    if let Some(rr) = inputs.rr_ratio
        && rr.is_finite()
        && params.rr_band_lo <= rr
        && rr < params.rr_band_hi
    {
        rr_mult = params.rr_mult_band;
    }

    // §1 KR:US allocation band — damped only on a definite breach.
    let market_band_mult = if inputs.market_band_ok == Some(false) {
        params.market_band_mult
    } else {
        SIZE_MULT_NEUTRAL
    };

    // §8 cumulative drawdown — damping engages **at** the trigger, the same
    // `>=` boundary the portfolio gate uses. At exactly 8.00% the gate already
    // raises its warning, so leaving size at 1.0x there would turn one rule
    // into two numbers.
    let mut drawdown_mult = SIZE_MULT_NEUTRAL;
    if let Some(drawdown) = inputs.cumulative_drawdown_pct
        && drawdown.is_finite()
        && drawdown >= params.drawdown_trigger_pct
    {
        drawdown_mult = params.drawdown_mult;
    }

    // §8 loss streak.
    let mut streak_mult = SIZE_MULT_NEUTRAL;
    if let Some(streak) = inputs.loss_streak
        && streak >= params.loss_streak_trigger
    {
        streak_mult = params.loss_streak_mult;
    }

    let raw = grade_mult
        * vol_mult
        * regime_mult
        * overheat_mult
        * rr_mult
        * market_band_mult
        * drawdown_mult
        * streak_mult;
    let final_multiplier = raw.max(params.chain_clamp_lo).min(params.chain_clamp_hi);
    Ok((
        final_multiplier,
        SizeMultBreakdown {
            grade_mult,
            vol_mult,
            regime_mult,
            overheat_mult,
            rr_mult,
            market_band_mult,
            drawdown_mult,
            streak_mult,
            raw_multiplier: raw,
            final_multiplier,
            grade_mult_invalid,
        },
    ))
}

/// Plan coordinates → gross R:R, or `None` when the coordinates do not describe
/// a trade.
///
/// This is the only R:R knowable *before* sizing, which is what makes it the
/// producer for [`SizeMultInputs::rr_ratio`]: the sizer's own stop is a sizing
/// *output*, so using it here would be circular. The risk engine's `rr_too_low`
/// is a separate hard gate on filled coordinates.
///
/// An absent, non-positive or inverted coordinate set gives `None` — never a
/// fabricated ratio.
///
/// # Errors
///
/// [`KernelError::MixedScale`] when the three coordinates are not on one grid.
pub fn plan_rr_ratio(
    entry: Option<Price>,
    stop: Option<Price>,
    target: Option<Price>,
) -> Result<Option<f64>, KernelError> {
    let (Some(entry), Some(stop), Some(target)) = (entry, stop, target) else {
        return Ok(None);
    };
    for level in [stop, target] {
        if level.scale() != entry.scale() {
            return Err(KernelError::MixedScale {
                left: entry.scale(),
                right: level.scale(),
            });
        }
    }
    if entry.raw() <= 0 || stop.raw() <= 0 || target.raw() <= 0 {
        return Ok(None);
    }
    // Differenced in the float domain, in Python's order: the ports of this
    // ratio are compared against Python's value bit for bit.
    let risk = to_f64(entry) - to_f64(stop);
    if risk <= 0.0 {
        return Ok(None);
    }
    let reward = to_f64(target) - to_f64(entry);
    if reward <= 0.0 {
        return Ok(None);
    }
    Ok(Some(reward / risk))
}
