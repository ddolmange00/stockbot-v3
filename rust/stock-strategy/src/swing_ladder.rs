//! `STRATEGY.md` §5-2 스타터 + 사다리 — the pure geometry and quantity kernel
//! of a SWING starter-and-ladder plan (`SWING_STARTER_LADDER_V1`).
//!
//! Three questions, three functions, no clock, no I/O and no `f64`:
//!
//! | function | question | Python baseline (parity: `tests/fixtures/gen_swing_ladder_parity.py`) |
//! |---|---|---|
//! | [`decide_starter`] | may a waiting candidate take its starter now? | `stockbot/entry/loose_entry.py` `decide_loose_entry` |
//! | [`place_ladder`] | where do the planned legs below an anchor go? | `stockbot/scenario/trade_plan.py` `place_dynamic_ladder` |
//! | [`plan_starter_ladder`] | how many shares does the starter and each leg take? | `stockbot/entry/loose_entry.py` `build_loose_tranche_plan` |
//!
//! [`main_leg_qty`] sizes the main entry (leg 1) against what the starter left
//! of the frozen 1R.
//!
//! [`plan_invalidation_ladder`] is the `STRATEGY.md` §4-1 plan
//! (`SWING_INVALIDATION_LADDER_V1`, module doc "The §4-1 plan").
//!
//! [`plan_setup_ladder`] is the setup ladder of `plan/impl/STR-31-setups.md`
//! §4 (module doc, "The setup ladder").
//!
//! # The plan (`STRATEGY.md` §5-2)
//!
//! ```text
//! leg 0  STARTER  now, at the starter limit             q0 = ceil(Q / 3)            Q = 1R-sized shares at the starter limit
//! leg 1  MAIN     the scenario trigger, chase-capped    sized at trigger time by what the starter left of 1R
//! leg 2  LADDER   placement leg 1, resting LIMIT        q2 = min(q0, Q − q0)
//! leg 3  LADDER   placement leg 2, resting LIMIT        q3 = min(q2, Q − q0 − q2)
//! ```
//!
//! One plan-level stop under every leg, prices of the ladder strictly
//! descending below the starter, quantities non-increasing (`q0 ≥ q2 ≥ q3`),
//! at most [`MAX_TRANCHES`] tranches on the descending ladder (starter and two
//! legs). The worst case of the starter plus every ladder leg filled is
//! `Σ qᵢ (pᵢ − stop) ≤ Q (L0 − stop) ≤ 1R`, because every leg is priced below
//! the starter. The main entry is the other branch of the same remainder: it
//! is sized against the 1R left after everything already committed, so the
//! breakout and the pullback can never both spend the same budget
//! (`stock-position` sizes every add against the frozen 1R).
//!
//! # Leg coordinates — a supports list in, legs out
//!
//! [`place_ladder`] takes the **list of support levels below the anchor** and
//! nothing else about structure: today the host fills it from the key levels
//! (`stock_data::structure::build_structures_below`), and a multi-zone
//! contract can replace that list without touching this kernel. Per the canon
//! (§5-2 "사다리 leg 좌표는 픽스가 아니라 종목마다 구조·변동성 조건부"):
//!
//! ```text
//! leg1 = max(nearest support below the anchor, anchor − 0.5 ATR)
//! leg2 = max(2nd support, anchor − 1.0 ATR), deepened to the impulse's 59 % retrace when one is given
//! leg3 = 3rd support, only when it is within anchor − 1.5 ATR, below leg2 and above the invalidation
//! invalidation = swing_hi − 0.67 × (swing_hi − swing_lo)   (an impulse only)
//! no support and no impulse → no ladder (ATR alone never invents a leg)
//! leg1 − leg2 < 0.25 ATR    → no ladder (the second leg would copy the first)
//! ```
//!
//! Every ATR offset is exact: levels are carried as `raw × PPM` integers
//! ([`Level`]) and only a planned leg is floored onto the market's tick grid,
//! downward — the buy-limit direction.
//!
//! # The §4-1 plan (`SWING_INVALIDATION_LADDER_V1`, PLAN STR-27)
//!
//! One invalidation line `X` and one hard stop `H` (`H < X`) bound the whole
//! plan; the legs are the normal pullback band between `X` and the anchor:
//!
//! ```text
//! legs        = place_ladder's leg1, leg2 on the tick grid (down), kept only X < leg < the tranche above
//! tranches    = starter (L0) · main (M, the trigger's chase limit) · the legs
//! weights     = 1 each with up to three tranches; starter 3, main 2, legs 2 with four   [U]
//!               no leg: starter 1, main 2 (a third now, two thirds at the trigger)      [U]
//!               no leg and no main: the starter alone on a third of B                   [U]
//! D           = Σ wᵢ (pᵢ − H)          S = Σ wᵢ pᵢ
//! B'          = min(B, floor(notional_cap × D / S))                                 the notional cap, exact
//! qᵢ          = floor(wᵢ × B' / D), then ≤ floor(adv_cap / pᵢ), a leg ≤ the tranche above it
//! a leg or the main at 0 shares is dropped and the plan sized again; the starter at 0 drops the
//! rest and is sized alone on its third; the starter alone at 0 is no plan
//! ```
//!
//! **`SWING_INVALIDATION_LADDER_V2`** (FIX-1025 H2, 정민님 2026-10-25 "분할 개념이 없다", APA 10-23:
//! its second leg sat 0.12 ATR under the average, the nearest support winning V1's `max`): the same
//! plan on [`LadderGeometry::V2`] ([`TrancheWeights::EntryHalf`], [`plan_entry_half`]) — the first
//! fill carries half the shares and the legs are the supports **clear of** the tranche above,
//! never under `X` + 0.5 ATR (lead 10-25: a daily close under `X` ends the thesis, so a leg there
//! would buy into the invalidation; OVERHAUL-1103 D10, the lead's 11-03 measurement: a leg **at**
//! `X` did too — of a second rung's fills sitting at `X`, 51 % KR / 47 % US closed under `X` the
//! same session, [`LEG_FLOOR_OVER_X_ATR_PPM`]):
//!
//! ```text
//! tranches    = the starter (L0) and up to two legs; no main entry over L0 (lead 10-25: an add
//!               above the entry is the pyramid's, on a confirmed pullback low — H6)
//! floor       = X + 0.5 ATR (OVERHAUL-1103 D10; it replaces 10-29's leg between X and H)
//! leg1        = the nearest support ≥ floor at least 0.75 ATR under L0, else max(L0 − 1.0 ATR,
//!               floor)
//! leg2        = the nearest support ≥ floor at least 0.75 ATR under leg1,
//!               else max(min(L0 − 2.0 ATR, leg1 − 0.75 ATR), floor)
//!               each on the tick grid (down; a level under the floor the first tick over it); a
//!               leg less than 0.75 ATR under the tranche above does not fit — it and every
//!               deeper leg are not laid
//! weights     = starter 2 · each leg 1, a leg not laid merging into the rung above (2:1:1; one
//!               leg 2:2; none 4 — the starter alone on the whole B')                       [U]
//! qᵢ          = floor(wᵢ × B' / D) as V1, ≤ the ADV cap, a leg ≤ the tranche above; a leg at 0
//!               shares is not laid (its weight merges into the rung above) and the plan sized
//!               again
//! ```
//!
//! So `Σ qᵢ (pᵢ − H) ≤ B' ≤ 1R` as below. V1 stays for the packages that pin it (their lots keep
//! their own rules, FIX-1025 C6(c)).
//!
//! So `Σ qᵢ (pᵢ − H) ≤ Σ wᵢ B' (pᵢ − H) / D = B' ≤ 1R` — the plan's worst case
//! with **every** tranche filled at its price and stopped at `H` is at most
//! 1R, whatever order they fill in; equivalently the 1R denominator is the
//! planned average `Σ qᵢ pᵢ / Σ qᵢ` less `H` (§4-1 "사이징 분모(1R) = 계획 평단 −
//! H", "Σ qᵢ × (pᵢ − H) ≤ 1R"). The weights keep the starter at a third of the
//! planned shares or more (§5-2 "계획 1R 의 1/3") and the descending ladder
//! non-increasing (§5-2 "q1≥q2≥q3"). With no placeable leg the starter is not
//! refused and never carries the whole 1R at once: it is a third and the main
//! entry at the trigger the other two (§4-1 "배치 가능한 사다리 leg 가 0개면
//! 스타터를 거절하지 않고 스타터 1/3 + 본진입(트리거 확인) 2/3 의 2트랜치로
//! 계획한다(추격 금지 유지 — 1R 전부를 스타터에 즉시 싣지 않는다)"); with no
//! main either (no chase limit above the starter) the starter alone is sized
//! on a third of `B'` and the rest of 1R is not planned.
//!
//! # The setup ladder (`plan/impl/STR-31-setups.md` §4, [`SETUP_LADDER_PAIRS`])
//!
//! A support setup (C4, D2, D3 on T4) buys its line in three equal tranches
//! between the entry line `E` and the invalidation line `X`; no starter, no
//! main entry:
//!
//! ```text
//! legs        = E · ⌊(E + X)/2⌋ · ⌊X + (E − X)/4⌋, each down onto the tick grid, kept only X < leg < the leg above
//! V2 pin      = 2026-10-29 (the lead's 07:1x order, `v2_atr`): the legs are placed as V2's are — each
//!               the next frozen support at least 0.75 D1 ATR under the tranche above, else the ATR
//!               level (E less 1 and 2 ATR, held 0.75 ATR under the tranche above), never under
//!               X + 0.5 ATR (OVERHAUL-1103 D10, [`LEG_FLOOR_OVER_X_ATR_PPM`]); a leg that does
//!               not fit is not laid, nor any deeper one. Equal shares as below
//! weights     = 1 each: equal shares, so quantities are non-increasing (STRATEGY.md:303)
//! D           = Σ (pᵢ − H)          S = Σ pᵢ
//! B'          = min(B, floor(notional_cap × D / S))
//! q           = floor(B' / D), then ≤ floor(order_cap / E) — the dearest tranche binds every one
//! q < 1       → the deepest leg goes and the plan is sized again; the first tranche alone at 0 is no plan
//! ```
//!
//! So `Σ q (pᵢ − H) = q × D ≤ B' ≤ 1R` and `Σ q pᵢ ≤ notional_cap`. The legs are
//! a pure function of the scenario's frozen `(E, X)` ([`setup_ladder_prices`]):
//! fixed at discovery, nothing is added on the way down. The lead signed equal
//! shares in place of the scan-setups README's 30/30/40, whose largest tranche
//! would be the deepest one, beside `X`. The first tranche's fill opens the
//! lot; the legs follow the planner's band and re-arm rules.
//!
//! # The profile ladder (`plan/impl/STR-31-setups.md` v1.15 §4 'C3 profile', [`plan_profile_ladder`])
//!
//! A pair a `SWING_PM_V5` ladder profile governs (정민님 2026-10-12, first C3
//! in KR) buys the same prices as the setup ladder, but by **money weights**
//! (the profile's `amount_weights`; the host planner sizes every profile ladder 2:1:1 — leg 1
//! the largest, `PROFILE_LADDER_WEIGHTS`, 정민님 2026-10-25 — whatever a package declares; the
//! packages' `[1, 2, 2]` of 10-12, the lower legs the larger, move in their next versions) and
//! sized by a **planned loss L**
//! instead of the 1R:
//!
//! ```text
//! legs        = setup_ladder_prices(E, X), the first len(w) of them
//! gap rule    = while some leg is nearer than min_gap × ATR to the leg above, the deepest goes
//! A_risk      = ⌊L / Σ wᵢ (pᵢ − H)/pᵢ⌋   (exact rational, then floored)
//! A           = min(A_risk, ⌊notional_cap / W⌋, ⌊cash / W⌋)     W = Σ wᵢ
//! qᵢ          = min(⌊wᵢ A / pᵢ⌋, ⌊order_cap / pᵢ⌋); a leg with qᵢ = 0 goes; q₁ = 0 → NoShares
//! ```
//!
//! So `Σ qᵢ (pᵢ − H) ≤ Σ wᵢ A (pᵢ − H)/pᵢ ≤ L`, `Σ qᵢ pᵢ ≤ W A ≤` both caps:
//! the floors only lower the loss and the notional. The notional cap and the
//! cash scale the **whole** ladder (one `A`), never one leg; the per-order ADV
//! cap cuts the leg it binds. Quantities may rise downwards (they did at the packages' 1:2:2;
//! at the planner's 2:1:1 they mostly fall) — the setup ladder's "non-increasing" is not
//! required here (STRATEGY.md §4-1 사다리 프로필). The
//! legs are a pure function of the frozen `(E, X, H)`, the ATR at the scenario
//! and the profile: fixed at discovery.
//!
//! # Where this differs from Python (`STRATEGY.md` wins)
//!
//! * **Grade.** The canon's starter row reads "후보 등급 A"; the legacy loose
//!   entry admits conviction grade A **and B**. [`decide_starter`] admits A
//!   only, and an unknown grade is no starter (`GRADE_UNKNOWN`), never a pass.
//! * **Source.** The canon adds "HIDDEN_GEM 또는 SWING_QUALITY/SEPA/MEGA
//!   검색식"; the legacy function has no source axis. An unknown source is no
//!   starter (`SOURCE_UNKNOWN`).
//! * **Leg prices.** The legacy loose plan put its later tranches on the raw
//!   structure list (`structures_below`) with no volatility floor; the canon
//!   names `place_dynamic_ladder` as the leg coordinate rule, so the legs here
//!   are [`place_ladder`]'s. Its first two legs become leg 2 and leg 3 (the
//!   starter is the first of the [`MAX_TRANCHES`]); a leg at or below the plan
//!   stop is not placed.

use serde::Serialize;
use stock_data::screen::setups::Timing;
use stock_data::tick::{is_tick_aligned, round_to_market_tick};
use stock_domain::market::MarketId;
use stock_domain::numeric::{Price, RoundMode};

/// Parts per million: every ratio of the geometry, and the scale a [`Level`]
/// carries over a raw price.
pub const PPM: i128 = 1_000_000;

/// Basis points in one.
const BP: i128 = 10_000;

/// Tranches on the descending ladder: the starter and two planned legs
/// (`STRATEGY.md` §5-2 `MAX_TRANCHES=3`; `stockbot/entry/tranche_plan.py:70`).
pub const MAX_TRANCHES: usize = 3;

/// The starter takes this share of the planned shares: one third
/// (`STRATEGY.md` §5-2 "계획 1R 의 1/3"; legacy `first_tranche_fraction`).
pub const STARTER_DENOMINATOR: i64 = 3;

/// OVERHAUL-1103 D10 (the lead's 11-03 measurement, `research/gap1103/`): every V2 leg
/// ([`plan_entry_half`], the V2 setup ladder) rests at or over `X` plus this share of the D1 ATR,
/// ppm (0.5). A leg at `X` filled into the setup's break: of the fills of a second rung sitting at
/// `X`, 51 % (KR) / 47 % (US) closed under `X` the same session — the lot invalidated right after
/// it bought. A leg that cannot fit there is not laid; its quantity merges into the rung above.
/// It replaces the 10-29 leg between `X` and `H` (at or over `H` + 0.25 ATR): no leg rests under
/// this floor.
pub const LEG_FLOOR_OVER_X_ATR_PPM: i128 = 500_000;

/// A price level as `raw × PPM` at the price's scale — exact for any ATR or
/// retrace offset of a raw price.
pub type Level = i128;

/// The ladder geometry's constants, in ppm. [`LadderGeometry::V1`] is the
/// adopted set; every number cites its Python constant.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct LadderGeometry {
    /// leg1's ATR floor: `anchor − k1 × ATR` (`_LADDER_K1_ATR = 0.5`).
    pub k1_ppm: i128,
    /// leg2's ATR floor (`_LADDER_K2_ATR = 1.0`).
    pub k2_ppm: i128,
    /// leg3's depth limit (`_LADDER_K3_ATR = 1.5`).
    pub k3_ppm: i128,
    /// The narrowest leg1 − leg2 gap, in ATR (`_LADDER_MIN_GAP_ATR = 0.25`).
    pub min_gap_ppm: i128,
    /// The impulse's median retrace that deepens leg2 (`_LADDER_RETRACE_MID = 0.59`).
    pub retrace_mid_ppm: i128,
    /// The impulse retrace that invalidates the setup (`_LADDER_RETRACE_INVALID = 0.67`).
    pub retrace_invalid_ppm: i128,
    /// Which §4-1 plan the geometry is ([`TrancheWeights`]).
    pub weights: TrancheWeights,
}

/// Which §4-1 plan [`plan_invalidation_ladder`] draws.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum TrancheWeights {
    /// V1: [`place_ladder`]'s legs; equal weights with up to three, starter 3 · main 2 · legs 2
    /// with four, starter 1 · main 2 with no leg, the starter alone on a third.
    StarterThird,
    /// V2 (정민님 2026-10-25 "1차 비중은 2:1:1", lead 10-25): [`plan_entry_half`] — the starter 2,
    /// each leg 1, a leg not laid merging into the rung above (OVERHAUL-1103 D10); no main; legs
    /// in `[X + 0.5 ATR, L0)` ([`LEG_FLOOR_OVER_X_ATR_PPM`]).
    EntryHalf,
}

impl LadderGeometry {
    /// `stockbot/scenario/trade_plan.py:974-993`.
    pub const V1: LadderGeometry = LadderGeometry {
        k1_ppm: 500_000,
        k2_ppm: 1_000_000,
        k3_ppm: 1_500_000,
        min_gap_ppm: 250_000,
        retrace_mid_ppm: 590_000,
        retrace_invalid_ppm: 670_000,
        weights: TrancheWeights::StarterThird,
    };

    /// `SWING_INVALIDATION_LADDER_V2` (FIX-1025 H2, module doc): the fallback legs at 1.0 and 2.0
    /// D1 ATR under the anchor, every leg at least 0.75 ATR under the tranche above, 2:1:1.
    /// `k3` and the retraces are unread ([`plan_entry_half`] has no third leg or impulse).
    pub const V2: LadderGeometry = LadderGeometry {
        k1_ppm: 1_000_000,
        k2_ppm: 2_000_000,
        k3_ppm: 0,
        min_gap_ppm: 750_000,
        retrace_mid_ppm: 590_000,
        retrace_invalid_ppm: 670_000,
        weights: TrancheWeights::EntryHalf,
    };

    /// The geometry of the §4-1 tranche policy `id` (`registry::policy::X_MODEL_TRANCHE` = V1,
    /// `X_MODEL_TRANCHE_V2` = V2); `None` for another id.
    pub fn of_tranche(id: &str) -> Option<LadderGeometry> {
        match id {
            crate::registry::policy::X_MODEL_TRANCHE => Some(LadderGeometry::V1),
            crate::registry::policy::X_MODEL_TRANCHE_V2 => Some(LadderGeometry::V2),
            _ => None,
        }
    }
}

/// What fixed a leg's price.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum LegSource {
    /// A support level from the list.
    Structure,
    /// The ATR floor below the anchor.
    Atr,
    /// The impulse's median retrace.
    RetraceBand,
}

impl LegSource {
    /// The legacy provenance label (`LadderPlacement.leg{1,2}_source`).
    pub const fn code(self) -> &'static str {
        match self {
            LegSource::Structure => "structure",
            LegSource::Atr => "atr",
            LegSource::RetraceBand => "retrace_band",
        }
    }
}

/// [`place_ladder`]'s answer: up to three levels below the anchor, as exact
/// [`Level`]s, strictly descending.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Placement {
    /// The first (shallowest) leg.
    pub leg1: Level,
    pub leg1_source: LegSource,
    /// The second leg.
    pub leg2: Level,
    pub leg2_source: LegSource,
    /// A third leg — structure only.
    pub leg3: Option<Level>,
    /// The impulse retrace below which the setup is void, when an impulse was
    /// given.
    pub invalidation: Option<Level>,
}

/// Places the ladder below `anchor` (module doc, "Leg coordinates"):
/// `place_dynamic_ladder` in exact integers. `anchor`, `supports_below`,
/// `atr` and `impulse` (`(swing_hi, swing_lo)`) are raw prices of one scale.
/// `None` is the legacy honest-None: no anchor, no ATR, no basis for a leg,
/// legs out of order, an invalidation at or above leg2, or a gap below the
/// minimum. The V2 plan places its legs itself ([`plan_entry_half`]).
pub fn place_ladder(
    anchor: i128,
    supports_below: &[i128],
    atr: Option<i128>,
    impulse: Option<(i128, i128)>,
    geometry: &LadderGeometry,
) -> Option<Placement> {
    if anchor <= 0 {
        return None;
    }
    let atr = atr.filter(|atr| *atr > 0)?;
    let a = anchor * PPM;
    // Supports strictly below the anchor, nearest first. Duplicates are kept,
    // as the legacy `sorted(...)` keeps them: the caller dedups its list.
    let mut below: Vec<Level> = supports_below
        .iter()
        .copied()
        .filter(|level| *level > 0 && *level < anchor)
        .map(|level| level * PPM)
        .collect();
    below.sort_unstable_by(|left, right| right.cmp(left));
    if below.is_empty() && impulse.is_none() {
        return None;
    }

    let floor1 = a - geometry.k1_ppm * atr;
    let (leg1, leg1_source) = match below.first() {
        Some(&level) if level >= floor1 => (level, LegSource::Structure),
        _ => (floor1, LegSource::Atr),
    };

    let mut retrace_band = None;
    let mut invalidation = None;
    if let Some((swing_hi, swing_lo)) = impulse
        && swing_hi > 0
        && swing_lo > 0
        && swing_hi > swing_lo
    {
        let span = swing_hi - swing_lo;
        retrace_band = Some(swing_hi * PPM - geometry.retrace_mid_ppm * span);
        invalidation = Some(swing_hi * PPM - geometry.retrace_invalid_ppm * span);
    }

    // leg2: structure (when not deeper than the ATR floor) else the ATR floor,
    // then deepened — never raised — to the retrace band
    // (`trade_plan.resolve_leg2`).
    let floor2 = a - geometry.k2_ppm * atr;
    let (mut leg2, mut leg2_source) = match below.get(1) {
        Some(&level) if level >= floor2 => (level, LegSource::Structure),
        _ => (floor2, LegSource::Atr),
    };
    if let Some(band) = retrace_band
        && band < leg2
    {
        leg2 = band;
        leg2_source = LegSource::RetraceBand;
    }

    if !(leg1 > leg2 && leg2 > 0) {
        return None;
    }
    if let Some(level) = invalidation
        && !(0 < level && level < leg2)
    {
        return None;
    }
    if leg1 - leg2 < geometry.min_gap_ppm * atr {
        return None;
    }

    let leg3 = below.get(2).copied().filter(|&level| {
        level >= a - geometry.k3_ppm * atr
            && leg2 > level
            && level > 0
            && invalidation.is_none_or(|invalid| invalid < level)
    });

    Some(Placement {
        leg1,
        leg1_source,
        leg2,
        leg2_source,
        leg3,
        invalidation,
    })
}

/// The side from which the thesis expects price to reach its anchor
/// (`loose_entry.ApproachSide`): from below for a breakout or a reclaim, from
/// above for a pullback.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ApproachSide {
    Below,
    Above,
}

/// The §3-3 candidate grade the starter row reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum StarterGrade {
    A,
    B,
    C,
}

/// What [`decide_starter`] reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StarterFacts {
    /// The candidate's §3-3 grade at the instant; `None` = no producer or not
    /// decided.
    pub grade: Option<StarterGrade>,
    /// Whether the candidate's source is one the starter row names
    /// (HIDDEN_GEM, SWING_QUALITY, SEPA, MEGA); `None` = not known.
    pub source_eligible: Option<bool>,
    /// The conviction extension axis (`-1` extended / chasing, else not): the
    /// legacy overheat input; `None` when the host has no producer, which
    /// the band check below then carries alone.
    pub extended: Option<bool>,
    /// The observed price (raw).
    pub price: i128,
    /// The scenario anchor — the trigger of a breakout (raw).
    pub anchor: i128,
    pub approach: ApproachSide,
    /// The proximity band, in basis points of the anchor — the archetype's
    /// own chase band, never a new constant (`loose_entry.band_pct_map`).
    pub band_bp: u32,
}

/// [`decide_starter`]'s verdict: eligible, or the first fact that is not.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct StarterDecision {
    pub eligible: bool,
    /// `STARTER_IMMEDIATE` or the refusal, in the order the checks run:
    /// `GRADE_UNKNOWN`, `GRADE_INELIGIBLE`, `SOURCE_UNKNOWN`,
    /// `SOURCE_INELIGIBLE`, `EXTENDED`, `NON_POSITIVE_LEVELS`,
    /// `ALREADY_CROSSED_ANCHOR`, `THESIS_INVALIDATED_BELOW_ANCHOR`,
    /// `OUTSIDE_PROXIMITY_BAND`.
    pub reason: &'static str,
}

impl StarterDecision {
    const fn no(reason: &'static str) -> StarterDecision {
        StarterDecision {
            eligible: false,
            reason,
        }
    }
}

/// Whether a waiting candidate takes its starter now (`STRATEGY.md` §5-2
/// 스타터 row; `decide_loose_entry` with the canon's grade and source axes —
/// module doc, "Where this differs").
pub fn decide_starter(facts: &StarterFacts) -> StarterDecision {
    match facts.grade {
        None => return StarterDecision::no("GRADE_UNKNOWN"),
        Some(StarterGrade::A) => {}
        Some(_) => return StarterDecision::no("GRADE_INELIGIBLE"),
    }
    match facts.source_eligible {
        None => return StarterDecision::no("SOURCE_UNKNOWN"),
        Some(false) => return StarterDecision::no("SOURCE_INELIGIBLE"),
        Some(true) => {}
    }
    if facts.extended == Some(true) {
        return StarterDecision::no("EXTENDED");
    }
    decide_starter_band(facts.price, facts.anchor, facts.approach, facts.band_bp)
}

/// The proximity band half of the starter (정민님 2026-10-13 decision h: an entry = one
/// definition + one confirmation, every other filter recorded only): `price` approaching
/// `anchor` from `approach`'s side, within `band_bp` of it. The host's starter is defined by
/// the playbook score card (the planner's threshold) and this band, and confirmed by a socket
/// print; the §3-3 grade, the source and the extension that [`decide_starter`] gates on are
/// recorded there, never checked. Refusals, in order: `NON_POSITIVE_LEVELS`,
/// `ALREADY_CROSSED_ANCHOR`, `THESIS_INVALIDATED_BELOW_ANCHOR`, `OUTSIDE_PROXIMITY_BAND`.
pub fn decide_starter_band(
    price: i128,
    anchor: i128,
    approach: ApproachSide,
    band_bp: u32,
) -> StarterDecision {
    if price <= 0 || anchor <= 0 || band_bp == 0 {
        return StarterDecision::no("NON_POSITIVE_LEVELS");
    }
    match approach {
        ApproachSide::Below if price >= anchor => {
            return StarterDecision::no("ALREADY_CROSSED_ANCHOR");
        }
        ApproachSide::Above if price < anchor => {
            return StarterDecision::no("THESIS_INVALIDATED_BELOW_ANCHOR");
        }
        _ => {}
    }
    // |price − anchor| / anchor > band  ⇔  |price − anchor| × 10 000 > band × anchor
    if (price - anchor).abs() * BP > i128::from(band_bp) * anchor {
        return StarterDecision::no("OUTSIDE_PROXIMITY_BAND");
    }
    StarterDecision {
        eligible: true,
        reason: "STARTER_IMMEDIATE",
    }
}

/// The starter and the ladder legs' quantities out of `planned` shares
/// (`build_loose_tranche_plan`): `q0 = max(1, ceil(Q/3))`, then each later
/// tranche the smaller of the one before and what is left. With
/// `q0 = ceil(Q/3)` two later tranches always place the rest. Empty for
/// `planned < 1`.
pub fn split_quantities(planned: i64) -> Vec<i64> {
    if planned < 1 {
        return Vec::new();
    }
    let first = ((planned + STARTER_DENOMINATOR - 1) / STARTER_DENOMINATOR).max(1);
    let mut quantities = vec![first];
    let mut remaining = planned - first;
    while remaining > 0 && quantities.len() < MAX_TRANCHES {
        let next = remaining.min(*quantities.last().unwrap_or(&first));
        quantities.push(next);
        remaining -= next;
    }
    quantities
}

/// One planned ladder leg.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct PlannedLeg {
    /// The resting LIMIT price, on the tick grid.
    pub price: Price,
    pub qty: i64,
    pub source: LegSource,
}

/// [`plan_starter_ladder`]'s plan.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct StarterLadder {
    /// Shares of the starter (leg 0).
    pub starter_qty: i64,
    /// Leg 2 and leg 3, strictly descending, quantities non-increasing.
    pub legs: Vec<PlannedLeg>,
    /// The placement the legs were taken from.
    pub placement: Placement,
    /// `Σ qᵢ (pᵢ − stop)` over the starter and the legs, raw money at the
    /// price scale: the plan's worst case before the main entry.
    pub ladder_risk: i128,
}

/// Why no starter ladder forms.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum LadderRefusal {
    /// The starter limit is not above the stop, or a price is not positive.
    Geometry,
    /// Fewer than one share planned.
    NoShares,
    /// [`place_ladder`] places nothing below the starter.
    NoLadderStructure,
    /// Placed legs do not cover the planned shares above the stop, below the
    /// starter, strictly descending on the tick grid.
    LegsUnplaceable,
    /// A leg cannot be put on the tick grid.
    Tick,
}

impl LadderRefusal {
    pub const fn code(self) -> &'static str {
        match self {
            LadderRefusal::Geometry => "LADDER_GEOMETRY",
            LadderRefusal::NoShares => "LADDER_NO_SHARES",
            LadderRefusal::NoLadderStructure => "NO_LADDER_STRUCTURE",
            LadderRefusal::LegsUnplaceable => "LADDER_LEGS_UNPLACEABLE",
            LadderRefusal::Tick => "LADDER_TICK",
        }
    }
}

/// What [`plan_starter_ladder`] reads; prices at one scale.
#[derive(Clone, Copy, Debug)]
pub struct StarterLadderInput<'a> {
    pub market: MarketId,
    /// The starter's limit, on the tick grid — the ladder's anchor.
    pub starter_limit: Price,
    /// The plan stop under every leg.
    pub stop: Price,
    /// `Q`: the shares the whole 1R buys at the starter limit, after every
    /// cap the planner applies.
    pub planned_qty: i64,
    /// Support levels below the starter (raw, any order).
    pub supports_below: &'a [i128],
    /// Daily ATR (raw), when known.
    pub atr: Option<i128>,
    /// `(swing_hi, swing_lo)` of the impulse, when one is known.
    pub impulse: Option<(i128, i128)>,
    pub geometry: LadderGeometry,
}

/// The starter's quantity and the planned legs (module doc, "The plan").
pub fn plan_starter_ladder(input: &StarterLadderInput<'_>) -> Result<StarterLadder, LadderRefusal> {
    let limit = i128::from(input.starter_limit.raw());
    let stop = i128::from(input.stop.raw());
    let scale = input.starter_limit.scale();
    if input.stop.scale() != scale || stop <= 0 || limit <= stop {
        return Err(LadderRefusal::Geometry);
    }
    let quantities = split_quantities(input.planned_qty);
    let Some(&starter_qty) = quantities.first() else {
        return Err(LadderRefusal::NoShares);
    };
    let placement = place_ladder(
        limit,
        input.supports_below,
        input.atr,
        input.impulse,
        &input.geometry,
    )
    .ok_or(LadderRefusal::NoLadderStructure)?;

    let mut legs = Vec::with_capacity(quantities.len() - 1);
    let mut previous = limit;
    let candidates = [
        (placement.leg1, placement.leg1_source),
        (placement.leg2, placement.leg2_source),
    ];
    let mut candidate = candidates.iter();
    for &qty in &quantities[1..] {
        let leg = loop {
            let Some(&(level, source)) = candidate.next() else {
                return Err(LadderRefusal::LegsUnplaceable);
            };
            let raw = level.div_euclid(PPM);
            if raw <= stop {
                continue;
            }
            let raw = i64::try_from(raw).map_err(|_| LadderRefusal::Tick)?;
            let price = Price::new(raw, scale).map_err(|_| LadderRefusal::Tick)?;
            let price = round_to_market_tick(input.market, price, RoundMode::Down)
                .map_err(|_| LadderRefusal::Tick)?;
            let price_raw = i128::from(price.raw());
            if stop < price_raw && price_raw < previous {
                break PlannedLeg { price, qty, source };
            }
        };
        previous = i128::from(leg.price.raw());
        legs.push(leg);
    }

    let mut ladder_risk = i128::from(starter_qty) * (limit - stop);
    for leg in &legs {
        ladder_risk += i128::from(leg.qty) * (i128::from(leg.price.raw()) - stop);
    }
    Ok(StarterLadder {
        starter_qty,
        legs,
        placement,
        ladder_risk,
    })
}

/// One tranche of a §4-1 plan beside the starter.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct PlannedTranche {
    /// The limit, on the tick grid.
    pub price: Price,
    /// Shares.
    pub qty: i64,
}

/// [`plan_invalidation_ladder`]'s plan.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct InvalidationLadder {
    /// Shares of the starter.
    pub starter_qty: i64,
    /// The main entry at the trigger; `None` when none was given or nothing
    /// was left for it (the starter is then a third of the plan alone).
    pub main: Option<PlannedTranche>,
    /// The legs, strictly descending above `X`, quantities non-increasing.
    pub legs: Vec<PlannedTranche>,
    /// The leg sources, in leg order.
    pub leg_sources: Vec<LegSource>,
    /// The budget the plan was sized on (`B'`, raw money): 1R, or less when
    /// the notional cap binds.
    pub sized_budget: i128,
    /// `Σ qᵢ (pᵢ − H)` over every tranche (raw money) — the loss with all of
    /// them filled at their prices and stopped at `H`; `≤ sized_budget`.
    pub planned_risk: i128,
    /// `Σ qᵢ`.
    pub planned_qty: i64,
    /// `Σ qᵢ pᵢ` (raw money): the planned average is this over
    /// [`InvalidationLadder::planned_qty`].
    pub planned_notional: i128,
}

/// What [`plan_invalidation_ladder`] reads; prices at one scale, money at the
/// same scale.
#[derive(Clone, Copy, Debug)]
pub struct InvalidationLadderInput<'a> {
    pub market: MarketId,
    /// The starter's limit `L0`, on the tick grid.
    pub starter_limit: Price,
    /// The main entry's limit at the trigger, above `L0`; `None` = no main.
    pub main_limit: Option<Price>,
    /// The invalidation line `X`.
    pub invalidation: Price,
    /// The hard stop `H`, below `X`.
    pub hard_stop: Price,
    /// `B`: the 1R budget (raw money).
    pub budget_1r: i128,
    /// The notional the plan may take in all (raw money).
    pub notional_cap: i128,
    /// The notional one order may take (1 % of ADV, raw money); `None` =
    /// unknown, not clipped.
    pub order_cap: Option<i128>,
    /// Support levels below the starter (raw, any order).
    pub supports_below: &'a [i128],
    /// Daily ATR (raw), when known.
    pub atr: Option<i128>,
    pub geometry: LadderGeometry,
}

/// The §4-1 weights of `n` tranches (starter first): equal with up to three,
/// the starter a third of the shares with four; the starter and the main with
/// no leg are a third and two thirds.
fn tranche_weights(n: usize, with_main: bool) -> Vec<i128> {
    if n >= 4 {
        let mut weights = vec![3];
        weights.extend(std::iter::repeat_n(2, n - 1));
        weights
    } else if n == 2 && with_main {
        vec![1, 2]
    } else {
        vec![1; n]
    }
}

/// The §4-1 plan (module doc, "The §4-1 plan"); on [`LadderGeometry::V2`] [`plan_entry_half`].
pub fn plan_invalidation_ladder(
    input: &InvalidationLadderInput<'_>,
) -> Result<InvalidationLadder, LadderRefusal> {
    if input.geometry.weights == TrancheWeights::EntryHalf {
        return plan_entry_half(input);
    }
    let scale = input.starter_limit.scale();
    let limit = i128::from(input.starter_limit.raw());
    let x = i128::from(input.invalidation.raw());
    let h = i128::from(input.hard_stop.raw());
    let main = input.main_limit.map(|main| i128::from(main.raw()));
    if input.invalidation.scale() != scale
        || input.hard_stop.scale() != scale
        || input.main_limit.is_some_and(|main| main.scale() != scale)
        || !(0 < h && h < x && x < limit)
        || main.is_some_and(|main| main <= limit)
        || input.budget_1r <= 0
    {
        return Err(LadderRefusal::Geometry);
    }

    // The legs: the placement's two levels, on the tick grid, strictly between
    // X and the tranche above.
    let mut legs: Vec<(i128, LegSource)> = Vec::new();
    if let Some(placement) = place_ladder(
        limit,
        input.supports_below,
        input.atr,
        None,
        &input.geometry,
    ) {
        let mut previous = limit;
        for (level, source) in [
            (placement.leg1, placement.leg1_source),
            (placement.leg2, placement.leg2_source),
        ] {
            let raw = i64::try_from(level.div_euclid(PPM)).map_err(|_| LadderRefusal::Tick)?;
            if i128::from(raw) <= x {
                continue;
            }
            let price = Price::new(raw, scale).map_err(|_| LadderRefusal::Tick)?;
            let price = round_to_market_tick(input.market, price, RoundMode::Down)
                .map_err(|_| LadderRefusal::Tick)?;
            let price_raw = i128::from(price.raw());
            if x < price_raw && price_raw < previous {
                legs.push((price_raw, source));
                previous = price_raw;
            }
        }
    }
    let mut with_main = main.is_some();
    loop {
        // Tranches: starter, main, legs. No leg: the starter a third and the
        // main two; no main either: the starter alone on a third of B'.
        let mut prices = vec![limit];
        if with_main && let Some(main) = main {
            prices.push(main);
        }
        prices.extend(legs.iter().map(|(price, _)| *price));
        let weights = tranche_weights(prices.len(), with_main);
        let d: i128 = weights.iter().zip(&prices).map(|(w, p)| w * (p - h)).sum();
        let s: i128 = weights.iter().zip(&prices).map(|(w, p)| w * p).sum();
        let budget = input.budget_1r.min(input.notional_cap.max(0) * d / s);
        let alone = if prices.len() == 1 { 3 } else { 1 };
        let mut quantities: Vec<i128> = weights.iter().map(|w| w * budget / (d * alone)).collect();
        if let Some(cap) = input.order_cap {
            for (qty, price) in quantities.iter_mut().zip(&prices) {
                *qty = (*qty).min(cap.max(0) / price);
            }
        }
        // The descending ladder is non-increasing: starter ≥ leg2 ≥ leg3.
        let first_leg = if with_main { 2 } else { 1 };
        let mut above = quantities[0];
        for qty in quantities.iter_mut().skip(first_leg) {
            *qty = (*qty).min(above);
            above = *qty;
        }
        if quantities[0] < 1 {
            if prices.len() == 1 {
                return Err(LadderRefusal::NoShares);
            }
            // No share of the starter in a split plan: the starter alone, on
            // its third.
            with_main = false;
            legs.clear();
            continue;
        }
        if let Some(zero) = quantities.iter().skip(first_leg).position(|qty| *qty < 1) {
            // The deepest legs go first: everything from the first empty one.
            legs.truncate(zero);
            continue;
        }
        if with_main && quantities[1] < 1 {
            with_main = false;
            continue;
        }
        let to_i64 = |qty: i128| i64::try_from(qty).map_err(|_| LadderRefusal::Tick);
        let price = |raw: i128| -> Result<Price, LadderRefusal> {
            Price::new(i64::try_from(raw).map_err(|_| LadderRefusal::Tick)?, scale)
                .map_err(|_| LadderRefusal::Tick)
        };
        let main_tranche = if with_main {
            Some(PlannedTranche {
                price: price(prices[1])?,
                qty: to_i64(quantities[1])?,
            })
        } else {
            None
        };
        let mut planned_legs = Vec::with_capacity(legs.len());
        for ((leg_price, _), qty) in legs.iter().zip(quantities.iter().skip(first_leg)) {
            planned_legs.push(PlannedTranche {
                price: price(*leg_price)?,
                qty: to_i64(*qty)?,
            });
        }
        let planned_risk: i128 = quantities
            .iter()
            .zip(&prices)
            .map(|(q, p)| q * (p - h))
            .sum();
        let planned_notional: i128 = quantities.iter().zip(&prices).map(|(q, p)| q * p).sum();
        let planned_qty = to_i64(quantities.iter().sum())?;
        return Ok(InvalidationLadder {
            starter_qty: to_i64(quantities[0])?,
            main: main_tranche,
            legs: planned_legs,
            leg_sources: legs.iter().map(|(_, source)| *source).collect(),
            sized_budget: budget,
            planned_risk,
            planned_qty,
            planned_notional,
        });
    }
}

/// The V2 §4-1 plan (module doc, `SWING_INVALIDATION_LADDER_V2`): the starter at L0 and up to two
/// legs in `[X + 0.5 ATR, L0)` ([`LEG_FLOOR_OVER_X_ATR_PPM`], OVERHAUL-1103 D10), each at least
/// `min_gap` ATR under the tranche above — a support there, else `L0 − k × ATR` held at that floor
/// — weighed starter 2 · each leg 1, a leg not laid (it cannot fit over the floor and the gap)
/// merging its weight into the rung above: 2:2 with one leg, the starter alone with none. The
/// descending quantities stay non-increasing and `Σ qᵢ (pᵢ − H) ≤ B'`. The input's main limit is
/// not planned. No ATR lays no leg: the starter alone on the whole `B'`.
pub fn plan_entry_half(
    input: &InvalidationLadderInput<'_>,
) -> Result<InvalidationLadder, LadderRefusal> {
    const MAX_LEGS: usize = 2;
    let scale = input.starter_limit.scale();
    let limit = i128::from(input.starter_limit.raw());
    let x = i128::from(input.invalidation.raw());
    let h = i128::from(input.hard_stop.raw());
    if input.invalidation.scale() != scale
        || input.hard_stop.scale() != scale
        || !(0 < h && h < x && x < limit)
        || input.budget_1r <= 0
    {
        return Err(LadderRefusal::Geometry);
    }
    let geometry = &input.geometry;
    let mut legs: Vec<(i128, LegSource)> = Vec::new();
    if let Some(atr) = input.atr.filter(|atr| *atr > 0) {
        // OVERHAUL-1103 D10: no leg under `X` + 0.5 ATR.
        let floor = x * PPM + LEG_FLOOR_OVER_X_ATR_PPM * atr;
        let mut below: Vec<Level> = input
            .supports_below
            .iter()
            .map(|level| level * PPM)
            .filter(|level| *level >= floor && *level < limit * PPM)
            .collect();
        below.sort_unstable_by(|left, right| right.cmp(left));
        let gap = geometry.min_gap_ppm * atr;
        let a = limit * PPM;
        let mut above = a;
        for k in [geometry.k1_ppm, geometry.k2_ppm] {
            let (level, source) = match below.iter().copied().find(|level| above - level >= gap) {
                Some(level) => (level, LegSource::Structure),
                None => ((a - k * atr).min(above - gap).max(floor), LegSource::Atr),
            };
            let raw = i64::try_from(level.div_euclid(PPM)).map_err(|_| LadderRefusal::Tick)?;
            let price = Price::new(raw, scale).map_err(|_| LadderRefusal::Tick)?;
            let mut price = round_to_market_tick(input.market, price, RoundMode::Down)
                .map_err(|_| LadderRefusal::Tick)?;
            if i128::from(price.raw()) * PPM < floor {
                // Held at a floor off the grid: the first tick at or over it.
                let lifted = i64::try_from((floor + PPM - 1).div_euclid(PPM))
                    .map_err(|_| LadderRefusal::Tick)?;
                price = round_to_market_tick(
                    input.market,
                    Price::new(lifted, scale).map_err(|_| LadderRefusal::Tick)?,
                    RoundMode::Up,
                )
                .map_err(|_| LadderRefusal::Tick)?;
            }
            let price_raw = i128::from(price.raw());
            // A leg under the floor, or nearer than the gap to the tranche above, does not fit:
            // it and every deeper leg are not laid (their weight merges into the rung above).
            if price_raw * PPM < floor || above - price_raw * PPM < gap {
                break;
            }
            legs.push((price_raw, source));
            above = price_raw * PPM;
        }
    }
    loop {
        let mut prices = vec![limit];
        prices.extend(legs.iter().map(|(price, _)| *price));
        // A leg not laid merges its weight into the rung above (OVERHAUL-1103 D10): the deepest
        // laid rung, the starter when none is.
        let folded = i128::try_from(MAX_LEGS - legs.len()).map_err(|_| LadderRefusal::Tick)?;
        let mut weights = vec![2];
        weights.extend(std::iter::repeat_n(1, legs.len()));
        if let Some(deepest) = weights.last_mut() {
            *deepest += folded;
        }
        let d: i128 = weights.iter().zip(&prices).map(|(w, p)| w * (p - h)).sum();
        let s: i128 = weights.iter().zip(&prices).map(|(w, p)| w * p).sum();
        let budget = input.budget_1r.min(input.notional_cap.max(0) * d / s);
        let mut quantities: Vec<i128> = weights.iter().map(|w| w * budget / d).collect();
        if let Some(cap) = input.order_cap {
            for (qty, price) in quantities.iter_mut().zip(&prices) {
                *qty = (*qty).min(cap.max(0) / price);
            }
        }
        // The descending ladder is non-increasing: starter ≥ leg2 ≥ leg3.
        let mut above = quantities[0];
        for qty in quantities.iter_mut().skip(1) {
            *qty = (*qty).min(above);
            above = *qty;
        }
        if quantities[0] < 1 {
            return Err(LadderRefusal::NoShares);
        }
        if let Some(zero) = quantities.iter().skip(1).position(|qty| *qty < 1) {
            legs.truncate(zero);
            continue;
        }
        let to_i64 = |qty: i128| i64::try_from(qty).map_err(|_| LadderRefusal::Tick);
        let mut planned_legs = Vec::with_capacity(legs.len());
        for ((leg_price, _), qty) in legs.iter().zip(quantities.iter().skip(1)) {
            planned_legs.push(PlannedTranche {
                price: Price::new(
                    i64::try_from(*leg_price).map_err(|_| LadderRefusal::Tick)?,
                    scale,
                )
                .map_err(|_| LadderRefusal::Tick)?,
                qty: to_i64(*qty)?,
            });
        }
        let planned_risk: i128 = quantities
            .iter()
            .zip(&prices)
            .map(|(q, p)| q * (p - h))
            .sum();
        let planned_notional: i128 = quantities.iter().zip(&prices).map(|(q, p)| q * p).sum();
        return Ok(InvalidationLadder {
            starter_qty: to_i64(quantities[0])?,
            main: None,
            legs: planned_legs,
            leg_sources: legs.iter().map(|(_, source)| *source).collect(),
            sized_budget: budget,
            planned_risk,
            planned_qty: to_i64(quantities.iter().sum())?,
            planned_notional,
        });
    }
}

/// The `(setup, timing)` pairs whose entry is the setup ladder
/// ([`plan_setup_ladder`], `plan/impl/STR-31-setups.md` §4 "Ladders for C4,
/// D2, D3"; `plan/impl/FLOW-1018.md` §1-2 adds the resting structure pullbacks C7, C8 and D4).
/// Every other setup pair enters in one tranche.
pub const SETUP_LADDER_PAIRS: [(&str, Timing); 6] = [
    ("C4_SUPPORT_ZONE", Timing::LimitAtLine),
    ("D2_CONFLUENCE_ZONE", Timing::LimitAtLine),
    ("D3_DOWNTREND_SUPPORT_LADDER", Timing::LimitAtLine),
    ("C7_FIB_618_RETRACE", Timing::LimitAtLine),
    ("C8_FVG_FILL", Timing::LimitAtLine),
    ("D4_TRENDLINE_SUPPORT", Timing::LimitAtLine),
];

/// The setup ladder's prices (module doc, "The setup ladder"): `E`, then
/// `⌊(E + X)/2⌋` and `⌊X + (E − X)/4⌋` down onto `market`'s tick grid, each
/// kept only strictly between `X` and the price above it — one, two or three
/// prices, strictly descending.
///
/// `E` must lie on the tick grid (the scenario factory's entry), `X` strictly
/// between zero and `E`, both at one scale: [`LadderRefusal::Geometry`]
/// otherwise, [`LadderRefusal::Tick`] for an `E` off the grid.
pub fn setup_ladder_prices(
    market: MarketId,
    entry: Price,
    invalidation: Price,
) -> Result<Vec<Price>, LadderRefusal> {
    let scale = entry.scale();
    let e = i128::from(entry.raw());
    let x = i128::from(invalidation.raw());
    if invalidation.scale() != scale || !(0 < x && x < e) {
        return Err(LadderRefusal::Geometry);
    }
    if !is_tick_aligned(market, entry).map_err(|_| LadderRefusal::Tick)? {
        return Err(LadderRefusal::Tick);
    }
    let mut prices = vec![entry];
    let mut above = e;
    // `⌊X + (E − X)/4⌋ = ⌊(E + 3X)/4⌋`. Flooring in raw units first changes no
    // floor onto the tick grid, whose points are whole raw units.
    for level in [(e + x).div_euclid(2), (e + 3 * x).div_euclid(4)] {
        let raw = i64::try_from(level).map_err(|_| LadderRefusal::Tick)?;
        let price = Price::new(raw, scale).map_err(|_| LadderRefusal::Tick)?;
        let price = round_to_market_tick(market, price, RoundMode::Down)
            .map_err(|_| LadderRefusal::Tick)?;
        let price_raw = i128::from(price.raw());
        if x < price_raw && price_raw < above {
            prices.push(price);
            above = price_raw;
        }
    }
    Ok(prices)
}

/// What [`plan_setup_ladder`] reads: the scenario's frozen `E`, `X` and `H` at
/// one scale, money at the same scale.
#[derive(Clone, Copy, Debug)]
pub struct SetupLadderInput {
    pub market: MarketId,
    /// The entry line `E` (the scenario's entry), on the tick grid.
    pub entry: Price,
    /// The invalidation line `X` (the scenario's structure floor).
    pub invalidation: Price,
    /// The hard stop `H` (the scenario's stop), below `X`.
    pub hard_stop: Price,
    /// `B`: the 1R budget (raw money).
    pub budget_1r: i128,
    /// The notional the plan may take in all (raw money).
    pub notional_cap: i128,
    /// The notional one order may take (1 % of ADV, raw money); `None` =
    /// unknown, not clipped.
    pub order_cap: Option<i128>,
    /// 2026-10-29 (the lead's 06:5x and 07:1x orders, 정민님 "spacing ≥ 0.75 D1 ATR"): the D1 ATR
    /// (raw) a package pinning `SWING_INVALIDATION_LADDER_V2` places its legs by
    /// ([`v2_ladder_prices`]: the next support at least 0.75 ATR under the tranche above, else the
    /// ATR level, never under `X` + 0.5 ATR); `None` = the setup geometry (an earlier pin keeps
    /// its meaning).
    pub v2_atr: Option<i128>,
}

/// [`plan_setup_ladder`]'s plan.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SetupLadder {
    /// The tranches: the first at `E` — its fill opens the lot — then the
    /// legs, strictly descending, every one strictly above `X`, every one the
    /// same number of shares.
    pub tranches: Vec<PlannedTranche>,
    /// The budget the plan was sized on (`B'`, raw money): 1R, or less when
    /// the notional cap binds.
    pub sized_budget: i128,
    /// `Σ q (pᵢ − H)` (raw money) — the loss with every tranche filled and
    /// stopped at `H`; `≤ sized_budget`.
    pub planned_risk: i128,
    /// `Σ q`.
    pub planned_qty: i64,
    /// `Σ q pᵢ` (raw money).
    pub planned_notional: i128,
}

/// The setup ladder (module doc, "The setup ladder"): the prices of
/// [`setup_ladder_prices`], equal shares at the planned average with every
/// tranche filled.
pub fn plan_setup_ladder(input: &SetupLadderInput) -> Result<SetupLadder, LadderRefusal> {
    setup_ladder_at(input, None)
}

/// [`plan_setup_ladder`] on the legs the scenario froze on evidence bands
/// (`ScenarioCoordinates::ladder_legs`, STR-32 §2 `PB-PULL`) instead of the
/// setup geometry: the tranches are `E` and `legs`, which must descend
/// strictly from `E`, stay strictly above `X` and sit on the entry's scale
/// (`LegsUnplaceable` otherwise); everything else is [`plan_setup_ladder`]'s.
/// Empty `legs` = [`plan_setup_ladder`].
pub fn plan_setup_ladder_on(
    input: &SetupLadderInput,
    legs: &[Price],
) -> Result<SetupLadder, LadderRefusal> {
    setup_ladder_at(input, Some(legs))
}

/// `E` and the frozen `legs`, checked; `None` legs or none at all = the
/// setup geometry ([`setup_ladder_prices`]).
fn ladder_prices(
    market: MarketId,
    entry: Price,
    invalidation: Price,
    legs: Option<&[Price]>,
) -> Result<Vec<Price>, LadderRefusal> {
    let Some(legs) = legs.filter(|legs| !legs.is_empty()) else {
        return setup_ladder_prices(market, entry, invalidation);
    };
    let x = i128::from(invalidation.raw());
    let mut above = i128::from(entry.raw());
    let mut prices = vec![entry];
    for &leg in legs {
        let raw = i128::from(leg.raw());
        if leg.scale() != entry.scale() || raw >= above || raw <= x {
            return Err(LadderRefusal::LegsUnplaceable);
        }
        prices.push(leg);
        above = raw;
    }
    Ok(prices)
}

fn setup_ladder_at(
    input: &SetupLadderInput,
    legs: Option<&[Price]>,
) -> Result<SetupLadder, LadderRefusal> {
    let h = i128::from(input.hard_stop.raw());
    let x = i128::from(input.invalidation.raw());
    if input.hard_stop.scale() != input.entry.scale()
        || input.invalidation.scale() != input.entry.scale()
        || !(0 < h && h < x)
        || input.budget_1r <= 0
    {
        return Err(LadderRefusal::Geometry);
    }
    let mut prices = match input.v2_atr.filter(|atr| *atr > 0) {
        Some(atr) => v2_ladder_prices(input, legs.unwrap_or_default(), atr)?,
        None => ladder_prices(input.market, input.entry, input.invalidation, legs)?,
    };
    loop {
        let d: i128 = prices.iter().map(|price| i128::from(price.raw()) - h).sum();
        let s: i128 = prices.iter().map(|price| i128::from(price.raw())).sum();
        let budget = input.budget_1r.min(input.notional_cap.max(0) * d / s);
        let mut qty = budget / d;
        if let Some(cap) = input.order_cap {
            // The first tranche is the dearest: its cap binds every one.
            qty = qty.min(cap.max(0) / i128::from(input.entry.raw()));
        }
        if qty < 1 {
            if prices.len() == 1 {
                return Err(LadderRefusal::NoShares);
            }
            // The deepest leg goes first.
            prices.truncate(prices.len() - 1);
            continue;
        }
        let shares = i64::try_from(qty).map_err(|_| LadderRefusal::Tick)?;
        let count = i64::try_from(prices.len()).map_err(|_| LadderRefusal::Tick)?;
        return Ok(SetupLadder {
            tranches: prices
                .iter()
                .map(|&price| PlannedTranche { price, qty: shares })
                .collect(),
            sized_budget: budget,
            planned_risk: qty * d,
            planned_qty: shares.checked_mul(count).ok_or(LadderRefusal::Tick)?,
            planned_notional: qty * s,
        });
    }
}

/// The V2 pin's setup ladder prices (module doc, "The setup ladder", 2026-10-29): `E`, then up to
/// two legs, each the nearest of the frozen `supports` at least 0.75 `atr` under the tranche above,
/// else the ATR level — `E` less 1 and 2 `atr`, held 0.75 `atr` under the tranche above — never
/// under `X` + 0.5 `atr` ([`LEG_FLOOR_OVER_X_ATR_PPM`], OVERHAUL-1103 D10; the first tick at or
/// over it); a leg that does not fit is not laid, nor any deeper one — the equal tranches left
/// share its budget.
fn v2_ladder_prices(
    input: &SetupLadderInput,
    supports: &[Price],
    atr: i128,
) -> Result<Vec<Price>, LadderRefusal> {
    let geometry = LadderGeometry::V2;
    let scale = input.entry.scale();
    let entry = i128::from(input.entry.raw()) * PPM;
    let lowest = i128::from(input.invalidation.raw()) * PPM + LEG_FLOOR_OVER_X_ATR_PPM * atr;
    let gap = geometry.min_gap_ppm * atr;
    let mut below: Vec<Level> = supports
        .iter()
        .filter(|support| support.scale() == scale)
        .map(|support| i128::from(support.raw()) * PPM)
        .filter(|level| *level >= lowest && *level < entry)
        .collect();
    below.sort_unstable_by(|left, right| right.cmp(left));
    let mut prices = vec![input.entry];
    let mut above = entry;
    for k in [geometry.k1_ppm, geometry.k2_ppm] {
        let level = match below.iter().copied().find(|level| above - level >= gap) {
            Some(level) => level,
            None => (entry - k * atr).min(above - gap).max(lowest),
        };
        let raw = i64::try_from(level.div_euclid(PPM)).map_err(|_| LadderRefusal::Tick)?;
        let price = Price::new(raw, scale).map_err(|_| LadderRefusal::Tick)?;
        let mut price = round_to_market_tick(input.market, price, RoundMode::Down)
            .map_err(|_| LadderRefusal::Tick)?;
        if i128::from(price.raw()) * PPM < lowest {
            // Held at a floor off the grid: the first tick at or over it.
            let floor = i64::try_from((lowest + PPM - 1).div_euclid(PPM))
                .map_err(|_| LadderRefusal::Tick)?;
            price = round_to_market_tick(
                input.market,
                Price::new(floor, scale).map_err(|_| LadderRefusal::Tick)?,
                RoundMode::Up,
            )
            .map_err(|_| LadderRefusal::Tick)?;
        }
        let level = i128::from(price.raw()) * PPM;
        if level < lowest || above - level < gap {
            break;
        }
        prices.push(price);
        above = level;
    }
    Ok(prices)
}

/// Every leg at least `gap` below the leg above it.
fn gaps_hold(prices: &[Price], gap: i128) -> bool {
    prices
        .windows(2)
        .all(|pair| i128::from(pair[0].raw()) - i128::from(pair[1].raw()) >= gap)
}

/// The geometry's profile legs kept `gap` apart (정민님 2026-10-22 "2,3차매수 예약이 안뜨냐"):
/// the setup ladder's prices when they hold the gap; else the deepest leg that does, re-placed
/// rather than dropped — `E` and the half-way leg, `E` and the quarter leg, then `E` and the
/// first tick above `X` (the whipsaw zone over the support, where the add belongs); `E` alone
/// only when even that leg is nearer than `gap`. Before, a leg nearer than `gap` was dropped
/// with every leg under it, so a band wide enough for a second leg kept none (067310 10-22:
/// E 38 600, X 36 650, gap 1 650 — legs 37 600 and 37 100 dropped, 36 700 fits).
fn spaced_profile_prices(
    market: MarketId,
    prices: &[Price],
    invalidation: Price,
    gap: i128,
) -> Result<Vec<Price>, LadderRefusal> {
    let Some(&entry) = prices.first() else {
        return Err(LadderRefusal::Geometry);
    };
    if gaps_hold(prices, gap) {
        return Ok(prices.to_vec());
    }
    let mut options: Vec<Vec<Price>> = Vec::new();
    if prices.len() >= 2 {
        options.push(prices[..2].to_vec());
    }
    if prices.len() >= 3 {
        options.push(vec![entry, prices[2]]);
    }
    let next_tick = Price::new(
        invalidation
            .raw()
            .checked_add(1)
            .ok_or(LadderRefusal::Tick)?,
        invalidation.scale(),
    )
    .map_err(|_| LadderRefusal::Tick)?;
    let above_x =
        round_to_market_tick(market, next_tick, RoundMode::Up).map_err(|_| LadderRefusal::Tick)?;
    if prices.len() >= 2 && above_x.raw() < entry.raw() {
        options.push(vec![entry, above_x]);
    }
    Ok(options
        .into_iter()
        .find(|option| gaps_hold(option, gap))
        .unwrap_or_else(|| vec![entry]))
}

/// What [`plan_profile_ladder`] reads: the scenario's frozen `E`, `X` and
/// `H`, the D1 ATR at the scenario, at one price scale; money at the same
/// scale (module doc, "The profile ladder").
#[derive(Clone, Copy, Debug)]
pub struct ProfileLadderInput<'a> {
    pub market: MarketId,
    /// The entry line `E`, on the tick grid.
    pub entry: Price,
    /// The invalidation line `X`.
    pub invalidation: Price,
    /// The hard stop `H`, below `X`.
    pub hard_stop: Price,
    /// D1 ATR(14) (raw, the price scale), `> 0`.
    pub atr: i128,
    /// Money per leg, top to bottom (the profile's `amount_weights`).
    pub weights: &'a [u32],
    /// The least leg gap in ATR, as ppm.
    pub min_leg_gap_atr_ppm: u32,
    /// `L`: the planned loss at `H` with every leg filled (raw money).
    pub loss_budget: i128,
    /// The whole ladder's notional cap (raw money).
    pub notional_cap: i128,
    /// One order's notional cap (1 % of ADV, raw money); `None` = unknown.
    pub order_cap: Option<i128>,
    /// New-entry cash (raw money); `None` = not checked here.
    pub cash: Option<i128>,
}

/// [`plan_profile_ladder`]'s plan: the ladder and what bound it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ProfileLadder {
    /// The tranches (strictly descending prices above `X`, the first at `E`),
    /// `sized_budget` = `L`, `planned_risk` = `Σ qᵢ (pᵢ − H) ≤ L`.
    pub ladder: SetupLadder,
    /// `A`: leg 1's money unit the quantities were floored from (raw money).
    pub unit: i128,
    /// The notional cap lowered `A` below the planned loss's.
    pub notional_capped: bool,
    /// The cash lowered `A` below the planned loss's and the notional cap's
    /// (`ladder_cash_clipped`).
    pub cash_clipped: bool,
    /// The ADV cap cut at least one leg.
    pub order_capped: bool,
}

/// The profile ladder (module doc, "The profile ladder").
pub fn plan_profile_ladder(input: &ProfileLadderInput<'_>) -> Result<ProfileLadder, LadderRefusal> {
    profile_ladder_at(input, None)
}

/// [`plan_profile_ladder`] on the legs the scenario froze on evidence bands
/// (as [`plan_setup_ladder_on`]); the leg gap and the weights apply to them
/// as to the geometry's. Empty `legs` = [`plan_profile_ladder`].
pub fn plan_profile_ladder_on(
    input: &ProfileLadderInput<'_>,
    legs: &[Price],
) -> Result<ProfileLadder, LadderRefusal> {
    profile_ladder_at(input, Some(legs))
}

fn profile_ladder_at(
    input: &ProfileLadderInput<'_>,
    legs: Option<&[Price]>,
) -> Result<ProfileLadder, LadderRefusal> {
    let h = i128::from(input.hard_stop.raw());
    let x = i128::from(input.invalidation.raw());
    if input.hard_stop.scale() != input.entry.scale()
        || !(0 < h && h < x)
        || input.loss_budget <= 0
        || input.atr <= 0
        || input.weights.is_empty()
        || input.weights.contains(&0)
    {
        return Err(LadderRefusal::Geometry);
    }
    let mut prices = ladder_prices(input.market, input.entry, input.invalidation, legs)?;
    prices.truncate(input.weights.len());
    let gap = input.atr * i128::from(input.min_leg_gap_atr_ppm) / PPM_I128;
    if legs.is_none_or(<[Price]>::is_empty) {
        prices = spaced_profile_prices(input.market, &prices, input.invalidation, gap)?;
    } else {
        while prices.len() > 1 && !gaps_hold(&prices, gap) {
            prices.pop();
        }
    }
    let weights: Vec<i128> = input.weights[..prices.len()]
        .iter()
        .map(|&w| i128::from(w))
        .collect();
    let raw: Vec<i128> = prices.iter().map(|price| i128::from(price.raw())).collect();
    // A_risk = ⌊L × Πp / Σ wᵢ (pᵢ − H) Π_{j≠i} pⱼ⌋, exact in i128 (≤ 3 prices).
    let product = raw
        .iter()
        .try_fold(1_i128, |acc, &p| acc.checked_mul(p))
        .ok_or(LadderRefusal::Tick)?;
    let mut denominator = 0_i128;
    for (i, (&p, &w)) in raw.iter().zip(&weights).enumerate() {
        let others = raw
            .iter()
            .enumerate()
            .filter(|&(j, _)| j != i)
            .try_fold(1_i128, |acc, (_, &q)| acc.checked_mul(q))
            .ok_or(LadderRefusal::Tick)?;
        let term = w
            .checked_mul(p - h)
            .and_then(|v| v.checked_mul(others))
            .ok_or(LadderRefusal::Tick)?;
        denominator = denominator.checked_add(term).ok_or(LadderRefusal::Tick)?;
    }
    if denominator <= 0 {
        return Err(LadderRefusal::Geometry);
    }
    let a_risk = input
        .loss_budget
        .checked_mul(product)
        .ok_or(LadderRefusal::Tick)?
        / denominator;
    let total_weight: i128 = weights.iter().sum();
    // The notional cap is shared over every declared leg (lead 2026-10-22): a leg the gap or the
    // geometry dropped does not hand its money to the legs left — a lone leg 1 takes its own
    // share `w₁ / Σw` of the cap, never the whole cap.
    let declared_weight: i128 = input.weights.iter().map(|&w| i128::from(w)).sum();
    let a_notional = input.notional_cap.max(0) / declared_weight.max(total_weight);
    let a_cash = input.cash.map(|cash| cash.max(0) / total_weight);
    let a_capped = a_risk.min(a_notional);
    let unit = a_cash.map_or(a_capped, |cash| a_capped.min(cash));
    let mut order_capped = false;
    let mut tranches = Vec::with_capacity(raw.len());
    for ((&p, &w), &price) in raw.iter().zip(&weights).zip(&prices) {
        let mut qty = w * unit / p;
        if let Some(cap) = input.order_cap {
            let by_order = cap.max(0) / p;
            if by_order < qty {
                qty = by_order;
                order_capped = true;
            }
        }
        let qty = i64::try_from(qty).map_err(|_| LadderRefusal::Tick)?;
        tranches.push(PlannedTranche { price, qty });
    }
    if tranches.first().is_none_or(|first| first.qty < 1) {
        return Err(LadderRefusal::NoShares);
    }
    tranches.retain(|tranche| tranche.qty > 0);
    let planned_risk: i128 = tranches
        .iter()
        .map(|t| i128::from(t.qty) * (i128::from(t.price.raw()) - h))
        .sum();
    let planned_notional: i128 = tranches
        .iter()
        .map(|t| i128::from(t.qty) * i128::from(t.price.raw()))
        .sum();
    let planned_qty = tranches
        .iter()
        .try_fold(0_i64, |acc, t| acc.checked_add(t.qty))
        .ok_or(LadderRefusal::Tick)?;
    // The floors only lower the loss (module doc); a plan over L is a defect.
    if planned_risk > input.loss_budget {
        return Err(LadderRefusal::LegsUnplaceable);
    }
    Ok(ProfileLadder {
        ladder: SetupLadder {
            tranches,
            sized_budget: input.loss_budget,
            planned_risk,
            planned_qty,
            planned_notional,
        },
        unit,
        notional_capped: a_notional < a_risk,
        cash_clipped: a_cash.is_some_and(|cash| cash < a_capped),
        order_capped,
    })
}

/// Millionths in one, as `i128` (the profile's ATR gap).
const PPM_I128: i128 = 1_000_000;

/// The initial-stop floor, in D1 ATR (ppm): a new plan's hard stop is at least this far under its
/// entry — `H = min(X − cushion, E − k × ATR)` (정민님 2026-10-22, lead decision `k = 1.0`). The
/// structure stop of a thin zone sat 0.66 ATR under `E` (MPC, US-PAPER-1 10-21): risk sizing then
/// bought the whole notional cap against a stop inside the day's noise.
pub const INITIAL_STOP_FLOOR_ATR_PPM: u32 = 1_000_000;

/// Which rule set a new plan's hard stop ([`initial_stop`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum InitialStopRule {
    /// The scenario's structure stop `X − cushion` — already at least the floor under `E`.
    Structure,
    /// The floor `E − k × ATR`, under the structure stop.
    AtrFloor,
    /// The floor held to the stop-width cap (`E × (1 − cap)`, on the tick grid up), still under
    /// the structure stop.
    AtrFloorCapped,
}

impl InitialStopRule {
    pub const fn code(self) -> &'static str {
        match self {
            InitialStopRule::Structure => "STRUCTURE",
            InitialStopRule::AtrFloor => "ATR_FLOOR",
            InitialStopRule::AtrFloorCapped => "ATR_FLOOR_CAPPED",
        }
    }

    /// The record's number for the rule (`initial_stop_rule`): 0, 1, 2.
    pub const fn ordinal(self) -> i128 {
        match self {
            InitialStopRule::Structure => 0,
            InitialStopRule::AtrFloor => 1,
            InitialStopRule::AtrFloorCapped => 2,
        }
    }
}

/// A new plan's hard stop ([`initial_stop`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct InitialStop {
    /// The stop the plan is sized on and the lot opens with; never above the structure stop.
    pub stop: Price,
    /// Which rule set it.
    pub rule: InitialStopRule,
    /// The D1 ATR read back from the scenario's cushion (raw, the price scale).
    pub atr: i128,
    /// `(E − stop) / ATR`, ppm — the stop's distance in ATR, for the stop-out-by-distance
    /// measurement.
    pub distance_atr_ppm: i128,
}

/// The hard stop of a new plan (정민님 2026-10-22, [`INITIAL_STOP_FLOOR_ATR_PPM`]): the structure
/// stop `structure_stop` (`X − ⌈cushion × ATR⌉`, the factory's), or — when that sits nearer to
/// `entry` than `floor_atr_ppm` of the ATR — `E − ⌈k × ATR⌉` down onto the tick grid. The ATR is
/// the scenario's, read back from its cushion: `(X − H) × 10⁶ ÷ cushion_ppm` (as the planner's
/// leg gap reads it). With `width_cap_ppm` the floor is held to `E − ⌊cap × E⌋` (up onto the tick
/// grid) — the floor only widens a stop the package's cap already admitted, never past the cap.
/// The result is never above `structure_stop`: it widens before the entry only.
///
/// # Errors
///
/// [`LadderRefusal::Geometry`] unless `0 < H < X < E` at one scale and `cushion_ppm > 0`;
/// [`LadderRefusal::Tick`] when a price cannot go onto the tick grid.
pub fn initial_stop(
    market: MarketId,
    entry: Price,
    invalidation: Price,
    structure_stop: Price,
    cushion_ppm: u32,
    floor_atr_ppm: u32,
    width_cap_ppm: Option<u32>,
) -> Result<InitialStop, LadderRefusal> {
    let scale = entry.scale();
    let e = i128::from(entry.raw());
    let x = i128::from(invalidation.raw());
    let h = i128::from(structure_stop.raw());
    if invalidation.scale() != scale
        || structure_stop.scale() != scale
        || !(0 < h && h < x && x < e)
        || cushion_ppm == 0
    {
        return Err(LadderRefusal::Geometry);
    }
    let atr = (x - h) * PPM_I128 / i128::from(cushion_ppm);
    if atr <= 0 {
        return Err(LadderRefusal::Geometry);
    }
    let distance = |stop: i128| (e - stop) * PPM_I128 / atr;
    let structure = InitialStop {
        stop: structure_stop,
        rule: InitialStopRule::Structure,
        atr,
        distance_atr_ppm: distance(h),
    };
    // ⌈k × ATR⌉, then the floor down onto the tick grid (the factory's rounding of `H`).
    let delta = (atr * i128::from(floor_atr_ppm) + PPM_I128 - 1) / PPM_I128;
    let on_grid = |raw: i128, mode: RoundMode| -> Result<Price, LadderRefusal> {
        let raw = i64::try_from(raw).map_err(|_| LadderRefusal::Tick)?;
        let price = Price::new(raw, scale).map_err(|_| LadderRefusal::Tick)?;
        round_to_market_tick(market, price, mode).map_err(|_| LadderRefusal::Tick)
    };
    if e - delta <= 0 {
        // A floor at or under zero: the structure stop stands (it is above zero).
        return Ok(structure);
    }
    let mut floor = on_grid(e - delta, RoundMode::Down)?;
    let mut rule = InitialStopRule::AtrFloor;
    if let Some(cap_ppm) = width_cap_ppm {
        let lowest = e - e * i128::from(cap_ppm) / PPM_I128;
        if lowest > 0 && i128::from(floor.raw()) < lowest {
            floor = on_grid(lowest, RoundMode::Up)?;
            rule = InitialStopRule::AtrFloorCapped;
        }
    }
    let floor_raw = i128::from(floor.raw());
    if floor_raw <= 0 || floor_raw >= h {
        return Ok(structure);
    }
    Ok(InitialStop {
        stop: floor,
        rule,
        atr,
        distance_atr_ppm: distance(floor_raw),
    })
}

/// The main entry's (leg 1) planned shares: what the 1R left after
/// `committed_risk` buys at `limit` above `stop`, within `notional_room` of
/// the notional cap (raw money). Zero when nothing is left.
pub fn main_leg_qty(
    budget_1r: i128,
    committed_risk: i128,
    limit: i128,
    stop: i128,
    notional_room: i128,
) -> i64 {
    if limit <= stop || limit <= 0 {
        return 0;
    }
    let headroom = budget_1r - committed_risk;
    if headroom <= 0 || notional_room <= 0 {
        return 0;
    }
    let by_risk = headroom / (limit - stop);
    let by_cap = notional_room / limit;
    i64::try_from(by_risk.min(by_cap))
        .unwrap_or(i64::MAX)
        .max(0)
}

#[cfg(test)]
mod initial_stop_tests {
    use super::*;

    fn usd(raw: i64) -> Price {
        Price::new(raw, 4).expect("a dollar price")
    }

    fn won(raw: i64) -> Price {
        Price::new(raw, 0).expect("a won price")
    }

    /// MPC, US-PAPER-1 10-21: E 470.99, X 468.42, H 460.46 (X − 0.5 × 15.92). The structure stop
    /// sat 0.66 ATR under E; the floor puts it at E − 1 ATR = 455.07.
    #[test]
    fn mpc_structure_stop_inside_one_atr_is_floored() {
        let stop = initial_stop(
            MarketId::Us,
            usd(4_709_900),
            usd(4_684_200),
            usd(4_604_600),
            500_000,
            INITIAL_STOP_FLOOR_ATR_PPM,
            Some(300_000),
        )
        .expect("a stop");
        assert_eq!(stop.atr, 159_200);
        assert_eq!(stop.stop, usd(4_550_700));
        assert_eq!(stop.rule, InitialStopRule::AtrFloor);
        assert_eq!(stop.distance_atr_ppm, 1_000_000);
    }

    /// WDS-like: the structure stop already 2.9 ATR under E — it stands, never raised.
    #[test]
    fn a_wider_structure_stop_stands() {
        // ATR 0.53: X − H = 0.265 → H = X − 0.2650; E − H = 2.9 ATR = 1.537.
        let (e, x, h) = (235_300, 220_580, 217_930);
        let stop = initial_stop(
            MarketId::Us,
            usd(e),
            usd(x),
            usd(h),
            500_000,
            INITIAL_STOP_FLOOR_ATR_PPM,
            Some(300_000),
        )
        .expect("a stop");
        assert_eq!(stop.rule, InitialStopRule::Structure);
        assert_eq!(stop.stop, usd(h));
        assert_eq!(stop.atr, 5_300);
        assert!(stop.distance_atr_ppm > 2_000_000);
    }

    /// The floor only widens: over a sweep of X positions the stop is never above the structure
    /// stop, always at least one ATR under E, and on the tick grid.
    #[test]
    fn the_floor_never_raises_the_stop() {
        for x_gap in [10_i64, 300, 900, 2_000, 5_000, 9_000] {
            let e = 1_000_000;
            let x = e - x_gap;
            let h = x - 5_000; // ATR 1.0000 at a 0.5 cushion.
            let stop = initial_stop(
                MarketId::Us,
                usd(e),
                usd(x),
                usd(h),
                500_000,
                INITIAL_STOP_FLOOR_ATR_PPM,
                None,
            )
            .expect("a stop");
            assert!(stop.stop.raw() <= h, "x_gap {x_gap}");
            assert!(e - stop.stop.raw() >= 10_000, "x_gap {x_gap}");
            assert!(is_tick_aligned(MarketId::Us, stop.stop).expect("aligned"));
            let floored = x_gap < 5_000;
            assert_eq!(
                stop.rule == InitialStopRule::AtrFloor,
                floored,
                "x_gap {x_gap}"
            );
        }
    }

    /// KR: the floor goes down onto the won tick grid (100 won over 50 000).
    #[test]
    fn kr_floor_rounds_down_onto_the_tick_grid() {
        // ATR = (51 800 − 50 675) / 0.5 = 2 250; E − ATR = 50 050 → 50 000.
        let stop = initial_stop(
            MarketId::Kr,
            won(52_300),
            won(51_800),
            won(50_675),
            500_000,
            INITIAL_STOP_FLOOR_ATR_PPM,
            Some(300_000),
        )
        .expect("a stop");
        assert_eq!(stop.atr, 2_250);
        assert_eq!(stop.stop, won(50_000));
        assert_eq!(stop.rule, InitialStopRule::AtrFloor);
        assert!(is_tick_aligned(MarketId::Kr, stop.stop).expect("aligned"));
    }

    /// An ATR wider than the package's width cap: the floor is held to the cap, still under the
    /// structure stop.
    #[test]
    fn the_floor_is_held_to_the_width_cap() {
        // E 100, X 99, H 94 → ATR 10; E − ATR = 90 is past the 8 % cap (92).
        let stop = initial_stop(
            MarketId::Us,
            usd(1_000_000),
            usd(990_000),
            usd(940_000),
            500_000,
            INITIAL_STOP_FLOOR_ATR_PPM,
            Some(80_000),
        )
        .expect("a stop");
        assert_eq!(stop.stop, usd(920_000));
        assert_eq!(stop.rule, InitialStopRule::AtrFloorCapped);
    }

    #[test]
    fn a_broken_geometry_is_refused() {
        let refused = initial_stop(
            MarketId::Us,
            usd(1_000_000),
            usd(1_000_000),
            usd(990_000),
            500_000,
            INITIAL_STOP_FLOOR_ATR_PPM,
            None,
        );
        assert_eq!(refused, Err(LadderRefusal::Geometry));
    }

    fn mpc_profile(hard_stop: i64, weights: &'static [u32]) -> ProfileLadder {
        // Base $100 000, T-III grade B L = 1 % = $1 000, the profile's 30 % notional cap.
        plan_profile_ladder(&ProfileLadderInput {
            market: MarketId::Us,
            entry: usd(4_709_900),
            invalidation: usd(4_684_200),
            hard_stop: usd(hard_stop),
            atr: 159_200,
            weights,
            min_leg_gap_atr_ppm: 500_000,
            loss_budget: 10_000_000,
            notional_cap: 300_000_000,
            order_cap: None,
            cash: None,
        })
        .expect("a plan")
    }

    /// MPC regression (US-PAPER-1 10-21). Before: H 460.46 and a lone leg 1 owning the whole cap
    /// (one declared weight reproduces the old pooling) — 63 shares, $29 672.37, risk $663.39.
    /// After: H 455.07 (the floor) and the cap shared over the declared 2:1:1 — leg 1 takes its
    /// half: 31 shares, $14 600.69, risk $493.52 (≤ L $1 000).
    #[test]
    fn mpc_lone_leg_no_longer_takes_the_whole_cap() {
        let before = mpc_profile(4_604_600, &[1]);
        assert_eq!(before.ladder.tranches.len(), 1);
        assert_eq!(before.ladder.planned_qty, 63);
        assert_eq!(before.ladder.planned_notional, 296_723_700);
        assert_eq!(before.ladder.planned_risk, 6_633_900);

        let after = mpc_profile(4_550_700, &[2, 1, 1]);
        // The legs (469.70, 469.06) sit within 0.5 ATR of E: one leg left.
        assert_eq!(after.ladder.tranches.len(), 1);
        assert_eq!(after.ladder.planned_qty, 31);
        assert_eq!(after.ladder.planned_notional, 146_006_900);
        assert_eq!(after.ladder.planned_risk, 4_935_200);
        assert!(after.notional_capped);
        assert!(after.ladder.planned_risk <= 10_000_000);
    }

    /// 2:1:1 (lead 2026-10-22): leg 1 carries half the money, the full ladder's loss at H within L.
    #[test]
    fn profile_weights_two_one_one_put_the_most_on_leg_one() {
        let plan = plan_profile_ladder(&ProfileLadderInput {
            market: MarketId::Us,
            entry: usd(1_000_000),
            invalidation: usd(900_000),
            hard_stop: usd(880_000),
            atr: 40_000,
            weights: &[2, 1, 1],
            min_leg_gap_atr_ppm: 500_000,
            loss_budget: 10_000_000,
            notional_cap: 300_000_000,
            order_cap: None,
            cash: None,
        })
        .expect("a plan");
        let t = &plan.ladder.tranches;
        assert_eq!(t.len(), 3);
        let money = |i: usize| i128::from(t[i].qty) * i128::from(t[i].price.raw());
        assert!(money(0) > money(1) && money(0) > money(2));
        // Leg 1 ≈ 2 × leg 2 (floors aside).
        assert!((money(0) - 2 * money(1)).abs() <= 2 * i128::from(t[0].price.raw()));
        assert!(plan.ladder.planned_risk <= 10_000_000);
        assert!(t[0].qty > t[1].qty);
    }
}
