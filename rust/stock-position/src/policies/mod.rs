//! `STRATEGY.md` §7-1 position management, as a [`crate::PositionPolicy`].
//!
//! The reducer owns the mechanical ledger and the seven invariants; this module
//! owns the §7-1 lattice that decides, on one mark, whether to protect, take
//! profit, tighten or leave. It only ever **proposes**: every proposal goes back
//! through [`crate::safety::check_policy_scope`] and
//! [`crate::safety::check_invariants`], and a refusal there is the right answer,
//! not a bug to route around. Nothing in here widens a stop, and nothing in here
//! can, because every stop proposal is passed through [`breakeven::raise_only`]
//! before it leaves.
//!
//! # The lattice
//!
//! `STRATEGY.md` §7-1 fixes the branch order; [`StrategyPolicy::reduce`] walks it
//! top to bottom and the first rung that fires wins:
//!
//! | rung | §7-1 | rule | module |
//! |---|---|---|---|
//! | ① | `EXITED` | closed / unknown / flat / exit already working -> quiet | this file |
//! | ② | 데이터 불량 | [`stock_domain::quality::Quality`] not actionable -> quiet | this file |
//! | ③ | 가격 ≤ stop | [`protective::stop_breached`] | `protective.rs` |
//! | ③.4 | giveback | [`giveback::should_giveback_exit`] | `giveback.rs` |
//! | ③.42 | 역신호 | [`giveback::should_reverse_signal_exit`] | `giveback.rs` |
//! | ③.43 | 구조 트레일 | [`trail::structure_lo_raise_candidate`] | `trail.rs` |
//! | ③.5 | 본절 arm | [`breakeven::arm_breakeven_stop`] | `breakeven.rs` |
//! | ④ | TP1 | [`take_profit::tp1_target_price`] | `take_profit.rs` |
//! | ⑤ | TP2 | [`take_profit::tp_target`] | `take_profit.rs` |
//! | ⑥ | 트레일 | [`trail::trail_stop`] | `trail.rs` |
//! | ⑥.5 | 피라미딩 | [`pyramid::propose_pyramid`] | `pyramid.rs` |
//! | ⑥.6 | 재시나리오 | [`RESCENARIO_NOT_READY`] — never fires | this file |
//! | ⑦ | 보유 상한 | `holding_limit_trading_days` | this file |
//! | ⑧ | time-stop | [`time_stop::should_time_stop`] | `time_stop.rs` |
//!
//! ⑥.5 피라미딩 is a rung that **decides** and never sends: it fires
//! [`Proposal::Pyramid`] (shares, limit, the stop the add brings), which this
//! policy turns into no transition at all. The runtime takes it to the reducer
//! as [`crate::PositionEvent::PyramidRequested`], which validates the add
//! against the lot's books again, records the rung and its
//! [`crate::OrderProgress`], and on every fill applies the mandatory
//! `new_stop = new_avg − 1R/new_qty` raise. A policy that emitted the order
//! intent itself would produce an order with no rung behind it. It is off
//! unless [`ManageFactsInput::pyramid`] is given (`STRATEGY.md` §7-1 US 관리:
//! US runs the grid with pyramiding off). It cannot preempt ⑧: the add needs
//! `MFE ≥ 1.0R`, the time stop `MFE < 0.5R`. It does preempt ⑦ on the bar it
//! fires, as the Python decider's `ADD` did; the horizon is judged again on
//! the next bar, which is not a new high of the same price.
//!
//! ⑥.6 재시나리오 is **NOT_READY**: `STRATEGY.md` names the rung (§7-1 branch
//! order; §7-1 US 관리 lists it as off for US) and nothing else — no trigger,
//! no inputs, no threshold, no effect ([`RESCENARIO_NOT_READY`]). The lattice
//! keeps its place and never fires it, so ⑦ and ⑧ below it behave as if it
//! were absent.
//!
//! # Where the facts come from
//!
//! [`crate::PositionPolicy::reduce`] takes `(state, event, ctx)` and nothing
//! else, and the reducer calls it exactly once per event. The high-water mark,
//! the entry ATR, the bar count and the take-profit stage are none of the three,
//! so [`StrategyPolicy`] receives them at construction
//! ([`StrategyPolicy::with_facts`]) and the runtime builds one policy per tick.
//! That was chosen over the alternatives because it needs no change to
//! `reducer.rs`, `state.rs` or `policy.rs`:
//!
//! * adding the fields to [`PositionState`] would make the reducer responsible
//!   for maintaining a high-water mark and a bar count it has no event for, and
//!   [`crate::safety::check_policy_scope`] would then have to decide who owns
//!   them;
//! * adding them to [`crate::PolicyContext`] would change a type the reducer and
//!   every existing golden construct;
//! * a per-tick policy value costs one clone of a small `Copy`-shaped struct and
//!   keeps the trait signature untouched.
//!
//! A fact that is `None` is **unknown**, and an unknown fact never fires a rung
//! (`.claude/rules/principles.md` §D). The lattice is evaluated only on
//! [`crate::PositionEvent::MarketData`]: a §7-1 decision needs a mark, and that
//! is the only event carrying one — and the only one carrying the confirmed
//! swing low the structure rungs consume.
//!
//! # Numbers
//!
//! Every tunable is an exact [`Ratio`], not an `f64`. `0.4` is `2/5` and the
//! comparison `MFE ≥ 0.75R` is the integer cross-product
//! `mfe_num × 4 ≥ per_share_risk × 3`, so a threshold case lands on the same
//! side of the boundary on every machine. Prices are built with integer
//! arithmetic and then snapped to the exchange tick grid by
//! [`align_stop`] (floor) and [`align_limit`] (ceiling) — a stop is never
//! rounded **tighter** than its geometry and a take-profit limit is never
//! rounded to a **worse** fill than its level.

use stock_data::tick::round_to_market_tick;
use stock_domain::market::MarketId;
use stock_domain::numeric::{Money, Price, Qty, RoundMode};
use stock_domain::quality::Quality;

use crate::error::PositionError;
use crate::event::PositionEvent;
use crate::intent::{PositionIntent, Purpose, ReasonCode, Side, Transition};
use crate::policy::{PolicyContext, PositionPolicy};
use crate::state::{PositionPhase, PositionState, PyramidBook, Sleeve};

pub mod breakeven;
pub mod focus;
pub mod forecast;
pub mod giveback;
pub mod ladder;
pub mod protective;
pub mod pyramid;
pub mod take_profit;
pub mod time_stop;
pub mod trail;

use ladder::{LadderFacts, LadderParams};
use pyramid::{PyramidInputs, PyramidParams, PyramidVerdict};

/// Why ⑥.6 재시나리오 never fires (module doc). An owner decision, not a
/// missing producer: the Python rung (`rescenario.decide_rescenario` over a
/// re-evaluated daily pattern, `pattern_reeval.py`, with a `0.5R` target-raise
/// arm and a strategy remap) was never written into `STRATEGY.md`, and its
/// numbers are not invented here.
pub const RESCENARIO_NOT_READY: &str = "STRATEGY.md §7-1 names ⑥.6 재시나리오 but defines no \
     trigger, input, threshold or effect (target/structure raise, strategy remap); the legacy \
     Python rule was never adopted into the spec — NOT_READY until the owner states it";

// ── vocabulary ───────────────────────────────────────────────────────────────

code_enum! {
    /// Where the lot sits on the §7-1 take-profit ladder.
    ///
    /// This is the Python `stockbot.position.models.PositionState` enum, which
    /// is a different axis from [`PositionPhase`]: the phase says whether an
    /// order is working, the stage says which take-profit rungs are still ahead.
    /// The runtime advances it when a take-profit fill is applied; a stale stage
    /// re-proposes the rung it already took, which is why it is a validated
    /// input rather than something guessed from the book.
    pub enum LadderStage {
        /// Nothing realised yet; TP1, the break-even arm and the time stop live here.
        InitialRisk => "INITIAL_RISK",
        /// TP1 realised, stop at break-even; TP2 is next.
        Tp1Locked => "TP1_LOCKED",
        /// TP2 realised; the raise-only trail owns the remainder.
        Runner => "RUNNER",
    }
}

code_enum! {
    /// Multi-axis exit forecast lean (Python `exit_forecast.ForecastLean`).
    ///
    /// The codes are the Python `StrEnum` values verbatim, so a recorded lean
    /// crosses the boundary without a translation table.
    pub enum ForecastLean {
        /// Conviction leans toward adding: the runner may defer a trail raise.
        Add => "add",
        /// No lean.
        Hold => "hold",
        /// Conviction leans toward leaving: ③.42 may fire on a loser.
        Exit => "exit",
    }
}

code_enum! {
    /// Which §7-1 rung produced a proposal.
    ///
    /// [`crate::ReasonCode`] is the reducer's vocabulary and is deliberately
    /// coarser than the lattice; this enum is what a decision tape needs to tell
    /// a giveback exit from a time stop.
    pub enum Rule {
        /// ③ mark at or below the stop.
        ProtectiveStop => "PROTECTIVE_STOP",
        /// ③.4 profit handed back past the threshold.
        Giveback => "GIVEBACK",
        /// ③.42 EXIT lean on a loser with broken structure.
        ReverseSignal => "REVERSE_SIGNAL",
        /// ③.43 stop raised under a confirmed swing low.
        StructureBreakeven => "STRUCTURE_BREAKEVEN",
        /// ③.5 break-even arm fallback.
        BreakevenArm => "BREAKEVEN_ARM",
        /// ④ TP1 partial plus the break-even stop.
        TakeProfit1 => "TAKE_PROFIT_1",
        /// ⑤ TP2 partial plus the start of the trail.
        TakeProfit2 => "TAKE_PROFIT_2",
        /// ⑥ runner trail raise.
        RunnerTrail => "RUNNER_TRAIL",
        /// ⑥.5 add to a winner: decided here, sent through the reducer's
        /// `PyramidRequested`.
        Pyramid => "PYRAMID",
        /// ⑦ SWING holding horizon expired.
        HoldingLimit => "HOLDING_LIMIT",
        /// ⑧ dead money: stalled and never moved.
        TimeStop => "TIME_STOP",
    }
}

code_enum! {
    /// Which level TP1 fires at (`take_profit_manager.tp1_target_price`).
    pub enum Tp1Anchor {
        /// `entry + tp1_r × R`.
        RMultiple => "r_multiple",
        /// `min(entry + tp1_r × R, target_at_entry)` — the entry-frozen
        /// structure target when it is closer.
        StructureTarget => "structure_target",
    }
}

// ── exact rationals ──────────────────────────────────────────────────────────

/// An exact non-negative rational multiplier.
///
/// `STRATEGY.md` §7-1 states its thresholds as decimals (`0.75R`, `40%`,
/// `3.0 × ATR`). Holding them as `f64` would put a boundary case — `MFE`
/// exactly `0.75R` — on whichever side the last rounding error fell, so they are
/// held as exact fractions and every comparison is an integer cross-product.
/// `IMP-CODE-RULES` §3 permits `f64` for a statistic; it does not require one,
/// and a threshold that decides an order is not a statistic.
#[derive(Copy, Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct Ratio {
    num: i64,
    den: i64,
}

impl Ratio {
    /// Builds `num/den`, refusing a non-positive denominator or a negative
    /// numerator. Every §7-1 multiplier is a non-negative fraction; a negative
    /// one would invert a comparison rather than loosen it.
    pub const fn new(num: i64, den: i64) -> Result<Ratio, PositionError> {
        if den <= 0 {
            return Err(PositionError::CorruptState("ratio denominator must be > 0"));
        }
        if num < 0 {
            return Err(PositionError::CorruptState("ratio numerator must be >= 0"));
        }
        Ok(Ratio { num, den })
    }

    /// Numerator.
    pub const fn num(self) -> i64 {
        self.num
    }

    /// Denominator, always `> 0`.
    pub const fn den(self) -> i64 {
        self.den
    }

    /// `ceil(value × self)` in `i128`, refusing an overflow rather than wrapping.
    ///
    /// Ceiling is the direction that makes a subtrahend larger and an addend
    /// larger: a trailing stop computed as `high − ceil(R × trail_r)` sits at or
    /// **below** the exact level and a take-profit target at or **above** it, so
    /// rounding can never tighten a stop or fire a target early.
    pub fn mul_ceil(self, value: i64) -> Result<i64, PositionError> {
        let product = i128::from(value)
            .checked_mul(i128::from(self.num))
            .ok_or(PositionError::Overflow("ratio.mul_ceil"))?;
        let den = i128::from(self.den);
        let quotient = product.div_euclid(den);
        let raised = if product.rem_euclid(den) == 0 {
            quotient
        } else {
            quotient + 1
        };
        i64::try_from(raised).map_err(|_| PositionError::Overflow("ratio.mul_ceil"))
    }

    /// `floor(value × self)` in `i128` — the share count `math.floor(qty × f)`
    /// produces in `take_profit_manager.scale_out_qty`.
    pub fn mul_floor(self, value: i64) -> Result<i64, PositionError> {
        let product = i128::from(value)
            .checked_mul(i128::from(self.num))
            .ok_or(PositionError::Overflow("ratio.mul_floor"))?;
        let lowered = product.div_euclid(i128::from(self.den));
        i64::try_from(lowered).map_err(|_| PositionError::Overflow("ratio.mul_floor"))
    }

    /// Whether `left/right >= self`, as the exact cross-product
    /// `left × den >= right × num`. `right` is a per-share risk and is always
    /// positive, so the inequality does not flip.
    pub fn at_or_above(self, left: i64, right: i64) -> Result<bool, PositionError> {
        let lhs = i128::from(left)
            .checked_mul(i128::from(self.den))
            .ok_or(PositionError::Overflow("ratio.at_or_above"))?;
        let rhs = i128::from(right)
            .checked_mul(i128::from(self.num))
            .ok_or(PositionError::Overflow("ratio.at_or_above"))?;
        Ok(lhs >= rhs)
    }

    /// Whether `left/right < self` — the strict complement of
    /// [`Ratio::at_or_above`], written out so a caller cannot forget the
    /// negation and turn `MFE < 0.5R` into `MFE <= 0.5R`.
    pub fn strictly_above(self, left: i64, right: i64) -> Result<bool, PositionError> {
        Ok(!self.at_or_above(left, right)?)
    }
}

// ── tunables ─────────────────────────────────────────────────────────────────

/// The §7-1 thresholds, as exact rationals.
///
/// [`StrategyParams::canonical`] is `STRATEGY.md` §7-1 verbatim. Where the
/// Python `ManageParams` default differs, the canonical value is used and the
/// difference is named in the field doc — `STRATEGY.md` is the 정본 and
/// `.claude/rules/principles.md` §A says the document wins only when it is the
/// one being revised, which `PLAN` STR-20 records for the one case below.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StrategyParams {
    /// TP1 distance in R. §7-1 `TP1`: `+1.0R`.
    pub tp1_r: Ratio,
    /// Fraction of the open lot taken at TP1. §7-1: `40%`.
    pub tp1_fraction: Ratio,
    /// Which level TP1 fires at. Python `ManageParams.tp1_anchor` default.
    pub tp1_anchor: Tp1Anchor,
    /// TP2 distance in R. §7-1 `TP2`: `+2.0R`.
    pub tp2_r: Ratio,
    /// Fraction of the remainder taken at TP2. §7-1: `50%`.
    pub tp2_fraction: Ratio,
    /// Fixed leg of the trail. §7-1 `트레일`: `고정 1.0R`.
    pub trail_r: Ratio,
    /// Chandelier leg of the trail. §7-1: `고점 − 3.0 × ATR(진입 시)`.
    /// `None` disables the term (the fixed-R trail still protects).
    pub chandelier_mult: Option<Ratio>,
    /// Structure leg of the runner trail. §7-1: `확정 스윙 저 − 0.3 ATR`.
    pub runner_structure_buffer_atr_mult: Option<Ratio>,
    /// Break-even arm threshold. §7-1 본절 arm 2순위: `MFE ≥ 0.75R`.
    ///
    /// The Python `ManageParams.arm_r` default is still `0.35`; §7-1 records
    /// that as the stale side (`[코드 현행 = 0.35R 고정 → PLAN STR-20]`, with
    /// "0.35R 고정 무장은 폐지 확정" above it), so the canonical `0.75R` is what
    /// this port carries.
    pub breakeven_arm_r: Ratio,
    /// How far above entry the break-even arm locks. §7-1: `raise_only(current,
    /// entry)`, i.e. zero.
    pub breakeven_lock_r: Ratio,
    /// Arm for the ③.43 structure break-even ladder. Python
    /// `structure_lo_raise_arm_r`, and §7-1 트레일 `MFE ≥ 0.5R arm`.
    pub structure_arm_r: Ratio,
    /// How far below the confirmed swing low the ③.43 stop is placed. Python
    /// `conviction_modulate.structure_lo_raise_candidate` `stop_below_frac`
    /// prior `0.001`: a stop on the level itself is taken out by a touch of it.
    pub structure_stop_below: Ratio,
    /// Excursion that arms the giveback exit. §7-1 `giveback`: `MFE ≥ 1.0R`.
    pub giveback_arm_r: Ratio,
    /// Handed-back fraction of the excursion that fires it. §7-1: `40% 반납`.
    pub giveback_frac: Ratio,
    /// Winner protection on ③.42: at or above this MFE the reverse signal is
    /// refused. Python `reverse_signal_min_mfe_r`.
    pub reverse_signal_min_mfe_r: Ratio,
    /// How many forecast axes must be present for ③.42. Python `min_axes`.
    pub reverse_signal_min_axes: u8,
    /// Bars of stall before ⑧ fires. §7-1 `time-stop`: `5봉`.
    pub time_stop_stall_bars: u32,
    /// Excursion below which ⑧ calls the lot dead money. §7-1: `MFE < 0.5R`.
    pub time_stop_min_mfe_r: Ratio,
    /// Danger band in which a runner trail raise may **not** be deferred.
    /// Python `trail_defer_danger_r`.
    pub trail_defer_danger_r: Ratio,
    /// SWING holding horizon in trading days. §7-1 `보유 상한`: `60거래일`.
    /// `0` disables the rung.
    pub holding_limit_trading_days: u32,
    /// ⑥.5 피라미딩. §7-1 불타기: `MFE ≥ 1.0R` · `최대 3회` · `× 0.5`. Under
    /// `SWING_PM_V1` these are `STRATEGY.md`'s literals
    /// ([`PyramidParams::canonical`]); under `SWING_PM_V2` they are the
    /// package's keys (`STRATEGY.md` §4-1 "피라미딩 파라미터 (J)"), at most
    /// [`crate::state::MAX_PYRAMID_ADDS`] adds — the reducer's ceiling.
    pub pyramid: PyramidParams,
    /// `SWING_PM_V4` (`STRATEGY.md` §7, owner 2026-10-06): when present the
    /// lattice is the structural ladder ([`ladder`]) — ③, ③.42, the
    /// structural raise, the break-even arm and the structural add — and
    /// every take-profit, trail, giveback, holding-limit and time-stop field
    /// above is not read.
    pub ladder: Option<LadderParams>,
}

impl StrategyParams {
    /// `STRATEGY.md` §7-1 as written.
    ///
    /// # Errors
    ///
    /// Only through [`Ratio::new`], and every literal below is in range; the
    /// `Result` exists so the table stays a plain list of fractions instead of
    /// a wall of `unwrap`s (`IMP-CODE-RULES` §10 forbids those here).
    pub fn canonical() -> Result<StrategyParams, PositionError> {
        Ok(StrategyParams {
            tp1_r: Ratio::new(1, 1)?,
            tp1_fraction: Ratio::new(2, 5)?,
            tp1_anchor: Tp1Anchor::RMultiple,
            tp2_r: Ratio::new(2, 1)?,
            tp2_fraction: Ratio::new(1, 2)?,
            trail_r: Ratio::new(1, 1)?,
            chandelier_mult: Some(Ratio::new(3, 1)?),
            runner_structure_buffer_atr_mult: Some(Ratio::new(3, 10)?),
            breakeven_arm_r: Ratio::new(3, 4)?,
            breakeven_lock_r: Ratio::new(0, 1)?,
            structure_arm_r: Ratio::new(1, 2)?,
            structure_stop_below: Ratio::new(1, 1_000)?,
            giveback_arm_r: Ratio::new(1, 1)?,
            giveback_frac: Ratio::new(2, 5)?,
            reverse_signal_min_mfe_r: Ratio::new(1, 2)?,
            reverse_signal_min_axes: 2,
            time_stop_stall_bars: 5,
            time_stop_min_mfe_r: Ratio::new(1, 2)?,
            trail_defer_danger_r: Ratio::new(7, 20)?,
            holding_limit_trading_days: 60,
            pyramid: PyramidParams::canonical()?,
            ladder: None,
        })
    }
}

// ── ambient facts ────────────────────────────────────────────────────────────

/// Everything a §7-1 decision needs that the position ledger does not carry.
///
/// A parameter struct rather than a twelve-argument constructor, so a swing low
/// and a target cannot be swapped by position (the shape
/// [`crate::PositionOpen`] already uses).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ManageFactsInput {
    /// Which market's tick grid the proposed prices must land on.
    pub market: MarketId,
    /// Where the lot sits on the take-profit ladder.
    pub stage: LadderStage,
    /// Highest mark seen on this lot so far. `None` = not tracked yet, in which
    /// case the current mark is the whole excursion.
    pub high_water: Option<Price>,
    /// Daily ATR frozen at entry. `None` disables the chandelier and structure
    /// trail terms — the fixed-R trail still protects.
    pub atr_at_entry: Option<Price>,
    /// Completed bars since entry. `None` = unknown, and ⑧ never fires on it.
    pub bars_held: Option<u32>,
    /// Trading days since entry. `None` = unknown, and ⑦ never fires on it.
    pub trading_days_held: Option<u32>,
    /// The entry-frozen structural level whose loss invalidates the thesis
    /// (Python `Position.structure_lo`). `None` = ③.42 cannot see a break.
    pub entry_structure_lo: Option<Price>,
    /// The entry-frozen structure target, for [`Tp1Anchor::StructureTarget`].
    pub target_at_entry: Option<Price>,
    /// Multi-axis forecast lean. `None` = unknown: ③.42 cannot fire and ⑥ is
    /// never deferred.
    pub lean: Option<ForecastLean>,
    /// How many forecast axes were present. Meaningless without `lean`.
    pub forecast_axes: u8,
    /// The stop the lot's R is measured from once an add re-anchored it
    /// (the Python `_grow_pyramid_position`: `initial_stop = new_stop`,
    /// `per_share_risk = new_avg − new_stop`). `None` = never pyramided: R is
    /// `avg − initial_stop`. The reducer's `initial_stop` — the entry's — does
    /// not move; this is the management R alone.
    pub risk_anchor_stop: Option<Price>,
    /// ⑥.5 피라미딩's facts; `None` = the rung is off (US, a counterfactual
    /// arm).
    pub pyramid: Option<PyramidFacts>,
    /// The structure a `SWING_PM_V4` decision reads; `None` = no structure is
    /// known (only ③, ③.42 and stage 1′ can fire).
    pub ladder: Option<LadderFacts>,
}

/// What ⑥.5 needs beyond the lot's books.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PyramidFacts {
    /// The highest mark seen **before** this decision — the "new high" is
    /// judged against it. `None` = nothing seen yet: the lot's average.
    pub prior_high_water: Option<Price>,
}

/// Validated [`ManageFactsInput`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ManageFacts {
    input: ManageFactsInput,
    scale: Option<u8>,
}

impl ManageFacts {
    /// Validates the facts: every price present must be positive and all of them
    /// must share one scale.
    ///
    /// A non-positive price is refused rather than dropped: a zero high-water
    /// mark or a zero ATR is a wiring bug, and silently treating it as "absent"
    /// would hide the bug behind a rung that quietly stopped firing.
    pub fn new(input: ManageFactsInput) -> Result<ManageFacts, PositionError> {
        let mut scale: Option<u8> = None;
        for (name, value) in [
            ("manage_facts.high_water", input.high_water),
            ("manage_facts.atr_at_entry", input.atr_at_entry),
            ("manage_facts.entry_structure_lo", input.entry_structure_lo),
            ("manage_facts.target_at_entry", input.target_at_entry),
            ("manage_facts.risk_anchor_stop", input.risk_anchor_stop),
            (
                "manage_facts.pyramid.prior_high_water",
                input.pyramid.and_then(|facts| facts.prior_high_water),
            ),
            (
                "manage_facts.ladder.daily_higher_low",
                input.ladder.and_then(|facts| facts.daily_higher_low),
            ),
            (
                "manage_facts.ladder.daily_atr",
                input.ladder.and_then(|facts| facts.daily_atr),
            ),
            (
                "manage_facts.ladder.intraday_low",
                input.ladder.and_then(|facts| facts.intraday_low),
            ),
            (
                "manage_facts.ladder.add.prior_swing_high",
                input
                    .ladder
                    .and_then(|facts| facts.add)
                    .map(|add| add.prior_swing_high),
            ),
            (
                "manage_facts.ladder.add.daily_close",
                input
                    .ladder
                    .and_then(|facts| facts.add)
                    .map(|add| add.daily_close),
            ),
            (
                "manage_facts.ladder.add.ema20",
                input
                    .ladder
                    .and_then(|facts| facts.add)
                    .and_then(|add| add.ema20),
            ),
        ] {
            let Some(price) = value else { continue };
            if price.raw() <= 0 {
                return Err(PositionError::invalid_field(name, "must be positive"));
            }
            match scale {
                None => scale = Some(price.scale()),
                Some(seen) if seen != price.scale() => {
                    return Err(PositionError::ScaleMismatch("manage_facts"));
                }
                Some(_) => {}
            }
        }
        Ok(ManageFacts { input, scale })
    }

    /// The validated facts.
    pub const fn get(&self) -> &ManageFactsInput {
        &self.input
    }

    /// Scale every price fact shares, or `None` when there are no price facts.
    pub const fn scale(&self) -> Option<u8> {
        self.scale
    }
}

// ── what a rung proposes ─────────────────────────────────────────────────────

/// The discretionary half of one transition, before it becomes intents.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Proposal {
    /// Tighten the stop and sell nothing (`P3 TIGHTEN`).
    RaiseStop {
        /// Already raise-only clamped and tick-aligned.
        to: Price,
    },
    /// Take part of the lot, and optionally move the stop with it (`P2 PARTIAL`).
    Reduce {
        /// Shares to sell; always `>= 1`.
        qty: Qty,
        /// Limit for the take-profit sell, tick-aligned upward.
        limit: Price,
        /// Where the stop goes afterwards, when that is a raise.
        stop_to: Option<Price>,
    },
    /// Leave the whole lot (`P0 청산안전` / `P1 EXIT`).
    Exit {
        /// `PROTECTIVE_EXIT` for a stop hit, `EXIT` for a discretionary one.
        purpose: Purpose,
    },
    /// Add to a winner (`P5 ADD`, ⑥.5). No transition here: the runtime
    /// sends it as `PositionEvent::PyramidRequested`.
    Pyramid {
        /// Shares to buy.
        qty: Qty,
        /// The order's limit: the decision price.
        limit: Price,
        /// The stop the add brings once it fills whole at `limit`.
        projected_stop: Price,
    },
}

/// A rung that fired, and which rung it was.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fired {
    /// §7-1 rung.
    pub rule: Rule,
    /// What it wants done.
    pub proposal: Proposal,
}

// ── tick alignment ───────────────────────────────────────────────────────────

/// Snaps a proposed **stop** onto `market`'s tick grid, downward.
///
/// Flooring is the direction that cannot tighten: the snapped stop sits at or
/// below the geometric level the rule computed, so the tick grid never places a
/// stop closer to the market than §7-1 asked for.
///
/// # Errors
///
/// Whatever [`stock_data::tick::round_to_market_tick`] refuses — a non-positive
/// price, or a scale that cannot represent the grid.
pub fn align_stop(market: MarketId, price: Price) -> Result<Price, PositionError> {
    align(market, price, RoundMode::Down)
}

/// Snaps a proposed take-profit **limit** onto `market`'s tick grid, upward.
///
/// Ceiling is the direction that cannot book a worse fill: the snapped limit
/// sits at or above the target level.
///
/// # Errors
///
/// Same as [`align_stop`].
pub fn align_limit(market: MarketId, price: Price) -> Result<Price, PositionError> {
    align(market, price, RoundMode::Up)
}

fn align(market: MarketId, price: Price, mode: RoundMode) -> Result<Price, PositionError> {
    round_to_market_tick(market, price, mode)
        .map_err(|err| PositionError::invalid_field("policy.tick_alignment", &err.to_string()))
}

// ── the policy ───────────────────────────────────────────────────────────────

/// `STRATEGY.md` §7-1 as a [`PositionPolicy`].
///
/// Built per tick with the facts that tick knows; see the module docs for why
/// the facts arrive at construction rather than through the trait.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StrategyPolicy {
    params: StrategyParams,
    facts: ManageFacts,
}

impl StrategyPolicy {
    /// Builds the policy for one tick.
    pub const fn with_facts(params: StrategyParams, facts: ManageFacts) -> StrategyPolicy {
        StrategyPolicy { params, facts }
    }

    /// The thresholds in force.
    pub const fn params(&self) -> &StrategyParams {
        &self.params
    }

    /// The facts this tick was built with.
    pub const fn facts(&self) -> &ManageFacts {
        &self.facts
    }

    /// Walks the §7-1 lattice and returns the first rung that fires.
    ///
    /// Separate from [`PositionPolicy::reduce`] so a caller — or a golden — can
    /// ask "which rung would fire" without turning it into a transition.
    ///
    /// # Errors
    ///
    /// [`PositionError::ScaleMismatch`] when the facts and the ledger disagree
    /// on a price scale, and whatever the arithmetic helpers refuse.
    pub fn evaluate(
        &self,
        state: &PositionState,
        event: &PositionEvent,
    ) -> Result<Option<Fired>, PositionError> {
        let Some(inputs) = self.inputs(state, event)? else {
            return Ok(None);
        };
        self.walk(&inputs)
    }

    /// ① and ② plus the derived geometry, or `None` when nothing may fire.
    fn inputs<'a>(
        &'a self,
        state: &'a PositionState,
        event: &PositionEvent,
    ) -> Result<Option<ManageInputs<'a>>, PositionError> {
        // The lattice is a price-tick decision; nothing else carries a mark or a
        // confirmed swing low.
        let PositionEvent::MarketData {
            last,
            structure_low,
            ..
        } = event
        else {
            return Ok(None);
        };

        // ① EXITED — and its Rust neighbours. A closed lot accepts no
        // management; an unknown book is frozen until it is reconciled; a lot
        // with a full exit already working must not have a second one stacked on
        // it; a flat lot has nothing to manage.
        match state.phase() {
            PositionPhase::Closed | PositionPhase::UnknownRecovery | PositionPhase::Exiting => {
                return Ok(None);
            }
            PositionPhase::Open | PositionPhase::Reducing => {}
        }
        if state.qty().raw() <= 0 {
            return Ok(None);
        }

        let scale = state.avg_price().scale();
        if let Some(fact_scale) = self.facts.scale()
            && fact_scale != scale
        {
            return Err(PositionError::ScaleMismatch("manage_facts.scale"));
        }
        if last.scale() != scale {
            return Err(PositionError::ScaleMismatch("market_data.last"));
        }

        // A §7-1 stop rule needs a stop and a positive 1R distance. `ACCUMULATE`
        // has neither by design (§7-2 "종목별 하드 스탑 없음"), so this policy —
        // which is the §7-1 SWING lattice — proposes nothing for it.
        let (Some(stop), Some(initial_stop)) = (state.stop(), state.initial_stop()) else {
            return Ok(None);
        };
        // After an add, R is measured from the stop the add re-anchored —
        // when that anchor is a real stop of this lot (at or above the initial
        // one) still below its cost; anything else keeps the entry's R.
        let anchor = match self.facts.get().risk_anchor_stop {
            Some(anchor)
                if anchor.raw() >= initial_stop.raw() && anchor.raw() < state.avg_price().raw() =>
            {
                anchor
            }
            _ => initial_stop,
        };
        let risk = state
            .avg_price()
            .raw()
            .checked_sub(anchor.raw())
            .ok_or(PositionError::Overflow("policy.per_share_risk"))?;
        if risk <= 0 {
            return Ok(None);
        }

        let high_water = match self.facts.get().high_water {
            Some(high) if high.raw() > last.raw() => high,
            _ => *last,
        };

        Ok(Some(ManageInputs {
            facts: &self.facts,
            params: &self.params,
            scale,
            entry: state.avg_price(),
            mark: *last,
            stop,
            high_water,
            per_share_risk: Price::new(risk, scale)?,
            swing_low: trail::structure_trail_lo(*structure_low, Some(*last)),
            qty_open: state.qty(),
            sleeve: state.sleeve(),
            cost_basis: state.cost_basis(),
            risk_1r: state.initial_risk_1r(),
            pyramid_book: state.pyramid_book(),
        }))
    }

    fn walk(&self, inp: &ManageInputs<'_>) -> Result<Option<Fired>, PositionError> {
        // ③ 가격 ≤ stop
        if protective::stop_breached(inp.mark, inp.stop) {
            return Ok(Some(Fired {
                rule: Rule::ProtectiveStop,
                proposal: Proposal::Exit {
                    purpose: Purpose::ProtectiveExit,
                },
            }));
        }

        // `SWING_PM_V4`: the structural ladder, no take-profit or time rung.
        if let Some(ladder) = &inp.params.ladder {
            return self.walk_ladder(inp, ladder);
        }

        // ③.4 giveback
        if giveback::should_giveback_exit(&giveback::GivebackInputs {
            entry: inp.entry,
            per_share_risk: inp.per_share_risk,
            high_water: inp.high_water,
            mark: inp.mark,
            arm_r: inp.params.giveback_arm_r,
            frac: inp.params.giveback_frac,
        })? {
            return Ok(Some(Fired {
                rule: Rule::Giveback,
                proposal: Proposal::Exit {
                    purpose: Purpose::Exit,
                },
            }));
        }

        // ③.42 역신호
        if let Some(fired) = reverse_signal(inp)? {
            return Ok(Some(fired));
        }

        let stage = inp.facts.get().stage;
        let tp1_level = take_profit::tp1_target_price(&take_profit::Tp1Inputs {
            entry: inp.entry,
            per_share_risk: inp.per_share_risk,
            tp1_r: inp.params.tp1_r,
            anchor: inp.params.tp1_anchor,
            target_at_entry: inp.facts.get().target_at_entry,
        })?;
        let pre_tp1 = stage == LadderStage::InitialRisk && inp.mark.raw() < tp1_level.raw();

        // ③.43 구조 트레일 — the structure-first half of §7-1's break-even arm.
        if pre_tp1
            && inp
                .params
                .structure_arm_r
                .at_or_above(inp.mfe_numerator()?, inp.per_share_risk.raw())?
            && let Some(candidate) = trail::structure_lo_raise_candidate(
                inp.stop,
                inp.swing_low,
                inp.mark,
                inp.params.structure_stop_below,
            )?
        {
            let to = align_stop(inp.facts.get().market, candidate)?;
            if to.raw() > inp.stop.raw() {
                return Ok(Some(Fired {
                    rule: Rule::StructureBreakeven,
                    proposal: Proposal::RaiseStop { to },
                }));
            }
        }

        // ③.5 본절 arm — §7-1 makes this the *fallback*, reachable only when
        // there is no usable structure this tick ("폴백, 유효 구조 0개일 때만").
        // The Python chain evaluates it whenever ③.43 did not *fire*, which is a
        // looser gate; see the crate report's SPEC_CONFLICT table.
        if pre_tp1 && inp.swing_low.is_none() {
            let armed = breakeven::arm_breakeven_stop(&breakeven::ArmInputs {
                current_stop: inp.stop,
                entry: inp.entry,
                per_share_risk: inp.per_share_risk,
                mfe_numerator: Some(inp.mfe_numerator()?),
                arm_r: inp.params.breakeven_arm_r,
                lock_r: inp.params.breakeven_lock_r,
                mark: inp.mark,
            })?;
            let to = align_stop(inp.facts.get().market, armed)?;
            if to.raw() > inp.stop.raw() {
                return Ok(Some(Fired {
                    rule: Rule::BreakevenArm,
                    proposal: Proposal::RaiseStop { to },
                }));
            }
        }

        // ④ TP1
        if stage == LadderStage::InitialRisk && inp.mark.raw() >= tp1_level.raw() {
            let qty = take_profit::scale_out_qty(inp.qty_open, inp.params.tp1_fraction)?;
            if qty.raw() >= 1 {
                let stop_to = breakeven::breakeven_stop(inp.stop, inp.entry);
                let stop_to = align_stop(inp.facts.get().market, stop_to)?;
                return Ok(Some(Fired {
                    rule: Rule::TakeProfit1,
                    proposal: Proposal::Reduce {
                        qty,
                        limit: align_limit(inp.facts.get().market, tp1_level)?,
                        stop_to: (stop_to.raw() > inp.stop.raw()).then_some(stop_to),
                    },
                }));
            }
        }

        // ⑤ TP2
        if stage == LadderStage::Tp1Locked {
            let tp2_level =
                take_profit::tp_target(inp.entry, inp.per_share_risk, inp.params.tp2_r)?;
            if inp.mark.raw() >= tp2_level.raw() {
                let qty = take_profit::scale_out_qty(inp.qty_open, inp.params.tp2_fraction)?;
                if qty.raw() >= 1 {
                    // §7-1 "TP2 ... 트레일 개시": the same fixed-R + chandelier
                    // geometry as ⑥, without the structure term (the Python TP2
                    // branch passes no `structure_lo`).
                    let stop_to = trail::trail_stop(&trail::TrailInputs {
                        current_stop: inp.stop,
                        high_water: inp.high_water,
                        per_share_risk: inp.per_share_risk,
                        trail_r: inp.params.trail_r,
                        atr_at_entry: inp.facts.get().atr_at_entry,
                        chandelier_mult: inp.params.chandelier_mult,
                        structure_lo: None,
                        structure_buffer_atr_mult: None,
                    })?;
                    let stop_to = align_stop(inp.facts.get().market, stop_to)?;
                    return Ok(Some(Fired {
                        rule: Rule::TakeProfit2,
                        proposal: Proposal::Reduce {
                            qty,
                            limit: align_limit(inp.facts.get().market, tp2_level)?,
                            stop_to: (stop_to.raw() > inp.stop.raw()).then_some(stop_to),
                        },
                    }));
                }
            }
        }

        // ⑥ 트레일
        if stage == LadderStage::Runner {
            let candidate = trail::trail_stop(&trail::TrailInputs {
                current_stop: inp.stop,
                high_water: inp.high_water,
                per_share_risk: inp.per_share_risk,
                trail_r: inp.params.trail_r,
                atr_at_entry: inp.facts.get().atr_at_entry,
                chandelier_mult: inp.params.chandelier_mult,
                structure_lo: inp.swing_low,
                structure_buffer_atr_mult: inp.params.runner_structure_buffer_atr_mult,
            })?;
            let to = align_stop(inp.facts.get().market, candidate)?;
            let deferred = trail::should_defer_trail_raise(&trail::DeferInputs {
                lean: inp.facts.get().lean,
                candidate_stop: to,
                current_stop: inp.stop,
                mark: inp.mark,
                per_share_risk: inp.per_share_risk,
                danger_r: inp.params.trail_defer_danger_r,
            })?;
            if to.raw() > inp.stop.raw() && !deferred {
                return Ok(Some(Fired {
                    rule: Rule::RunnerTrail,
                    proposal: Proposal::RaiseStop { to },
                }));
            }
        }

        // ⑥.5 피라미딩 — below every exit, raise and take-profit above it.
        if let Some(fired) = self.pyramid(inp)? {
            return Ok(Some(fired));
        }

        // ⑥.6 재시나리오 — NOT_READY ([`RESCENARIO_NOT_READY`]): never fires.

        // ⑦ 보유 상한 — unconditional horizon expiry, above ⑧ so a stalled lot
        // that is also past its horizon is attributed to the horizon.
        if inp.params.holding_limit_trading_days > 0
            && inp.sleeve != Sleeve::Accumulate
            && let Some(days) = inp.facts.get().trading_days_held
            && days >= inp.params.holding_limit_trading_days
        {
            return Ok(Some(Fired {
                rule: Rule::HoldingLimit,
                proposal: Proposal::Exit {
                    purpose: Purpose::Exit,
                },
            }));
        }

        // ⑧ time-stop
        if time_stop::should_time_stop(&time_stop::TimeStopInputs {
            stage,
            bars_held: inp.facts.get().bars_held,
            mfe_numerator: inp.mfe_numerator()?,
            per_share_risk: inp.per_share_risk,
            stall_bars: inp.params.time_stop_stall_bars,
            min_mfe_r: inp.params.time_stop_min_mfe_r,
        })? {
            return Ok(Some(Fired {
                rule: Rule::TimeStop,
                proposal: Proposal::Exit {
                    purpose: Purpose::Exit,
                },
            }));
        }

        Ok(None)
    }
}

/// ③.42: the EXIT lean on a loser whose entry structure broke.
fn reverse_signal(inp: &ManageInputs<'_>) -> Result<Option<Fired>, PositionError> {
    let structure_broken = match inp.facts.get().entry_structure_lo {
        Some(level) => inp.mark.raw() < level.raw(),
        None => false,
    };
    let fired = giveback::should_reverse_signal_exit(&giveback::ReverseSignalInputs {
        lean: inp.facts.get().lean,
        mfe_numerator: inp.mfe_numerator()?,
        per_share_risk: inp.per_share_risk,
        structure_broken,
        forecast_axes: inp.facts.get().forecast_axes,
        min_mfe_r: inp.params.reverse_signal_min_mfe_r,
        min_axes: inp.params.reverse_signal_min_axes,
    })?;
    Ok(fired.then_some(Fired {
        rule: Rule::ReverseSignal,
        proposal: Proposal::Exit {
            purpose: Purpose::Exit,
        },
    }))
}

impl StrategyPolicy {
    /// `SWING_PM_V4` after ③ (module [`ladder`]): ③.42, then the highest
    /// structural or break-even raise, then the structural add.
    fn walk_ladder(
        &self,
        inp: &ManageInputs<'_>,
        params: &LadderParams,
    ) -> Result<Option<Fired>, PositionError> {
        let facts = self.facts.get().ladder.unwrap_or(LadderFacts {
            daily_higher_low: None,
            daily_atr: None,
            intraday_low: None,
            add: None,
            playbook: None,
        });
        // 정민님 §19 ⑨: a playbook lot's core invalidation (`stock_strategy::playbook::pm`)
        // replaces the reverse signal; every other lot keeps it.
        if facts.playbook.is_none()
            && let Some(fired) = reverse_signal(inp)?
        {
            return Ok(Some(fired));
        }
        // STR-32 WP6: a playbook lot raises by its PM variant alone.
        let candidate = match facts.playbook {
            Some(playbook) => playbook.proposal,
            None => ladder::raise_candidate(&ladder::RaiseInputs {
                mark: inp.mark,
                avg: inp.entry,
                per_share_risk: inp.per_share_risk,
                mfe_numerator: inp.mfe_numerator()?,
                facts: &facts,
                params,
            })?,
        };
        if let Some((rule, candidate)) = candidate.filter(|(_, level)| level.raw() < inp.mark.raw())
        {
            let to = align_stop(self.facts.get().market, candidate)?;
            if to.raw() > inp.stop.raw() {
                return Ok(Some(Fired {
                    rule,
                    proposal: Proposal::RaiseStop { to },
                }));
            }
        }
        // §7-1b — only where ⑥.5 is on (KR), on a `SWING` lot with a book.
        let (Some(_), Some(book)) = (self.facts.get().pyramid, inp.pyramid_book) else {
            return Ok(None);
        };
        if inp.sleeve != Sleeve::Swing {
            return Ok(None);
        }
        let inputs = PyramidInputs {
            market: self.facts.get().market,
            mark: inp.mark,
            prior_high_water: inp.high_water,
            entry: inp.entry,
            per_share_risk: inp.per_share_risk,
            current_stop: inp.stop,
            qty_open: inp.qty_open,
            cost_basis: inp.cost_basis,
            risk_1r: inp.risk_1r,
            base_qty: Qty::new(book.base_qty, 0)?,
            last_add_qty: book.last_add_qty.map(|qty| Qty::new(qty, 0)).transpose()?,
            adds_taken: book.adds_taken,
            lean: self.facts.get().lean,
        };
        let verdict = match (facts.playbook, facts.add) {
            // STR-32 WP6: a playbook lot adds once, on its variant's trigger alone
            // (`pm::AddTrigger`, host-decided), within `pm::PmParams::max_adds`.
            (Some(playbook), _) => match playbook.add_trigger {
                Some(_) => ladder::propose_playbook_add(&inputs, playbook.max_adds, params)?,
                None => return Ok(None),
            },
            (None, Some(add)) => {
                ladder::propose_structural_add(&inputs, &add, facts.daily_atr, params)?
            }
            (None, None) => return Ok(None),
        };
        Ok(match verdict {
            PyramidVerdict::Add {
                qty,
                limit,
                projected_stop,
            } => Some(Fired {
                rule: Rule::Pyramid,
                proposal: Proposal::Pyramid {
                    qty,
                    limit,
                    projected_stop,
                },
            }),
            PyramidVerdict::Refused(_) => None,
        })
    }

    /// ⑥.5: an add, when the rung is on, the lot is a `SWING` lot opened at
    /// its entry order and [`pyramid::propose_pyramid`] says so.
    fn pyramid(&self, inp: &ManageInputs<'_>) -> Result<Option<Fired>, PositionError> {
        let (Some(facts), Some(book)) = (self.facts.get().pyramid, inp.pyramid_book) else {
            return Ok(None);
        };
        if inp.sleeve != Sleeve::Swing {
            return Ok(None);
        }
        let verdict = pyramid::propose_pyramid(
            &PyramidInputs {
                market: self.facts.get().market,
                mark: inp.mark,
                prior_high_water: facts.prior_high_water.unwrap_or(inp.entry),
                entry: inp.entry,
                per_share_risk: inp.per_share_risk,
                current_stop: inp.stop,
                qty_open: inp.qty_open,
                cost_basis: inp.cost_basis,
                risk_1r: inp.risk_1r,
                base_qty: Qty::new(book.base_qty, 0)?,
                last_add_qty: book.last_add_qty.map(|qty| Qty::new(qty, 0)).transpose()?,
                adds_taken: book.adds_taken,
                lean: self.facts.get().lean,
            },
            &self.params.pyramid,
        )?;
        Ok(match verdict {
            PyramidVerdict::Add {
                qty,
                limit,
                projected_stop,
            } => Some(Fired {
                rule: Rule::Pyramid,
                proposal: Proposal::Pyramid {
                    qty,
                    limit,
                    projected_stop,
                },
            }),
            PyramidVerdict::Refused(_) => None,
        })
    }
}

impl PositionPolicy for StrategyPolicy {
    fn reduce(
        &self,
        state: &PositionState,
        event: &PositionEvent,
        _ctx: &PolicyContext,
    ) -> Result<Transition<PositionState, PositionIntent>, PositionError> {
        // ② 데이터 불량 -> HOLD. `STALE`/`MISSING`/`CONFLICTED`/`UNSUPPORTED`
        // are the Python `data_ok=False` tick: the mark is not trustworthy, so
        // nothing is decided on it and the state is left exactly as it was.
        if !actionable(_ctx.quality()) {
            return Ok(Transition::quiet(state.clone(), ReasonCode::NoChange));
        }
        let Some(fired) = self.evaluate(state, event)? else {
            return Ok(Transition::quiet(state.clone(), ReasonCode::NoChange));
        };
        apply(state, &fired)
    }
}

/// Whether a mark carrying this quality may be decided on.
///
/// `DEGRADED` is usable-but-below-contract and stays actionable, matching the
/// Python `ManageContext.data_ok` flag, which is set only for stale/corrupt.
const fn actionable(quality: Quality) -> bool {
    matches!(quality, Quality::Healthy | Quality::Degraded)
}

fn apply(
    state: &PositionState,
    fired: &Fired,
) -> Result<Transition<PositionState, PositionIntent>, PositionError> {
    match &fired.proposal {
        Proposal::RaiseStop { to } => {
            let intent = PositionIntent::StopMoved {
                from: state.stop(),
                to: *to,
            };
            Ok(Transition {
                next: state.with_stop(*to),
                intents: vec![intent],
                reason: ReasonCode::StopRaised,
            })
        }
        Proposal::Reduce {
            qty,
            limit,
            stop_to,
        } => {
            let mut intents = vec![PositionIntent::order(
                Side::Sell,
                *qty,
                Some(*limit),
                Purpose::Reduce,
                None,
            )?];
            let mut next = state.with_phase(PositionPhase::Reducing);
            if let Some(to) = stop_to {
                intents.push(PositionIntent::StopMoved {
                    from: state.stop(),
                    to: *to,
                });
                next = next.with_stop(*to);
            }
            // `ReasonCode` has no partial-take-profit member and `intent.rs` is
            // not this slice's to change; `EXIT_EMITTED` is the closest true
            // statement (an exit order was emitted) and [`Fired::rule`] carries
            // which rung it was.
            Ok(Transition {
                next,
                intents,
                reason: ReasonCode::ExitEmitted,
            })
        }
        // An add is the reducer's to take (`PositionEvent::PyramidRequested`):
        // the policy decides it and changes nothing.
        Proposal::Pyramid { .. } => Ok(Transition::quiet(state.clone(), ReasonCode::NoChange)),
        Proposal::Exit { purpose } => {
            let intent = PositionIntent::order(Side::Sell, state.qty(), None, *purpose, None)?;
            let reason = if *purpose == Purpose::ProtectiveExit {
                ReasonCode::ProtectiveExit
            } else {
                ReasonCode::ExitEmitted
            };
            Ok(Transition {
                next: state.with_phase(PositionPhase::Exiting),
                intents: vec![intent],
                reason,
            })
        }
    }
}

/// The geometry one tick's decision is made from, derived once.
struct ManageInputs<'a> {
    facts: &'a ManageFacts,
    params: &'a StrategyParams,
    scale: u8,
    entry: Price,
    mark: Price,
    stop: Price,
    high_water: Price,
    per_share_risk: Price,
    swing_low: Option<Price>,
    qty_open: Qty,
    sleeve: Sleeve,
    cost_basis: Money,
    risk_1r: Money,
    pyramid_book: Option<PyramidBook>,
}

impl ManageInputs<'_> {
    /// `max(0, high_water − entry)` — the numerator of `MFE in R`.
    ///
    /// Python computes `(new_high - entry) / r if new_high > entry else 0.0`;
    /// keeping the numerator whole and dividing only inside a cross-product is
    /// what makes `MFE == 0.75R` land on the same side here as there.
    fn mfe_numerator(&self) -> Result<i64, PositionError> {
        let raw = self
            .high_water
            .raw()
            .checked_sub(self.entry.raw())
            .ok_or(PositionError::Overflow("policy.mfe_numerator"))?;
        debug_assert_eq!(self.scale, self.entry.scale());
        Ok(raw.max(0))
    }
}
