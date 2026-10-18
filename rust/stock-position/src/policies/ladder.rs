//! `STRATEGY.md` §7 (owner 2026-10-06) — the structural stop ladder and
//! structural pyramiding (`SWING_PM_V4`, PLAN STR-28).
//!
//! No holding-time rung and no take-profit rung: a lot leaves on its stop, on
//! a confirmed break of `X` or on a disclosure. Profit is kept by raising the
//! stop to the chart's structure, and a winner is added to only after that
//! structure confirms.
//!
//! # Stop ladder (§7-1, raise-only)
//!
//! | stage | condition | candidate |
//! |---|---|---|
//! | 1 | no daily higher low yet, and an intraday confirmed low at or above break-even | break-even |
//! | 1′ | MFE ≥ `breakeven_fallback_mfe_r` | break-even |
//! | 2 | a daily higher low `HL` | `HL − cushion × D1 ATR(14)` |
//!
//! Break-even is the average plus the round trip (`breakeven_cost`). The
//! intraday stage lifts to break-even only — a stop tucked under an intraday
//! low would shake the daily trend out. A candidate at or above the mark is
//! not a stop (it would be hit by the price it was computed at) and is
//! dropped; the higher of the remaining candidates is proposed, and the caller
//! keeps it only when it raises the stop. Stage 1′ applies whether or not a
//! daily higher low exists, as the management simulation measured it
//! (`scripts/research/acc_management_sim.py`, `C2_struct_be15`).
//!
//! The host computes the structure (confirmed lows of `ladder_pivot_bars`
//! completed bars each side, the latest daily higher low since the entry, the
//! D1 ATR) from completed bars only; this module receives the levels.
//!
//! # Structural add (§7-1b)
//!
//! All of: adds taken `< max_adds`; the stop at or above the average (the lot
//! cannot lose); a higher low confirmed since the last add or the entry (the
//! host gives [`LadderAddFacts`] only then); the last completed daily close and
//! the decision price above the prior swing high; that close not above
//! `EMA20 + overheat × ATR` (unknown = no add); the previous leg × the size
//! ratio at least one share; the stop the add brings (the reducer's
//! `new_avg − 1R/new_qty`, [`pyramid`](super::pyramid)) below the decision
//! price. The reducer validates the add again (`reducer.rs`
//! `on_pyramid_requested`).

use stock_domain::numeric::Price;

use crate::error::PositionError;
use crate::policies::pyramid::{PyramidInputs, PyramidRefusal, PyramidVerdict, projection};
use crate::policies::{Ratio, Rule};

/// The ladder's thresholds, as exact rationals.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LadderParams {
    /// Stage 2's cushion under a daily higher low, in D1 ATR.
    pub cushion_atr: Ratio,
    /// Stage 1′'s MFE, in R.
    pub breakeven_fallback_mfe_r: Ratio,
    /// The round trip above the average that break-even keeps, as a fraction
    /// of the average.
    pub breakeven_cost: Ratio,
    /// §7-1b overheat line above EMA20, in D1 ATR.
    pub overheat_atr: Ratio,
    /// §7-1b adds per lot.
    pub max_adds: u32,
    /// §7-1b each add as a fraction of the previous leg (`≤ 0.5`).
    pub size_ratio: Ratio,
    /// Completed bars each side of a confirmed low (`ladder_pivot_bars`) —
    /// what a caller reading structure from bars (the host, the
    /// counterfactual arms) needs; this module reads levels only.
    pub pivot_bars: usize,
}

/// The structure one decision sees (host-computed, completed bars only).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LadderFacts {
    /// The latest confirmed daily higher low since the entry.
    pub daily_higher_low: Option<Price>,
    /// D1 ATR(14) over the completed daily bars.
    pub daily_atr: Option<Price>,
    /// The latest confirmed intraday low since the entry.
    pub intraday_low: Option<Price>,
    /// §7-1b's facts, present only when a higher low was confirmed since the
    /// last add (or the entry) and no add used it yet.
    pub add: Option<LadderAddFacts>,
    /// STR-32 WP6: a playbook lot's management (`stock_strategy::playbook::pm`,
    /// host-computed): when present it replaces the ladder's raise stages and
    /// caps the structural adds; `None` for every other lot. The host's
    /// counterfactual arms fill it; the live management runs the pm table's rows
    /// on the feature layer's columns and leaves it `None`.
    pub playbook: Option<PlaybookStop>,
}

/// What a playbook PM variant asks of one decision (STR-32 WP6): its highest
/// stop and the rule that names it, and how many structural adds the lot may
/// take in all.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlaybookStop {
    /// The variant's proposal (before tick alignment and raise-only, which
    /// are the caller's); `None` = nothing to raise to yet.
    pub proposal: Option<(Rule, Price)>,
    /// The variant's adds in all (one).
    pub max_adds: u32,
    /// The variant's add trigger fired on the decision's latest bar — its record code
    /// (`stock_strategy::playbook::pm::AddTrigger::code`); a playbook lot adds on it alone
    /// ([`propose_playbook_add`]), never by the §7-1b structure. `None` = not now.
    pub add_trigger: Option<&'static str>,
}

/// What a structural add reads beyond the lot's books.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LadderAddFacts {
    /// The highest daily high from the entry (or the last add) to the fresh
    /// higher low.
    pub prior_swing_high: Price,
    /// The last completed daily close.
    pub daily_close: Price,
    /// EMA(20) of the completed daily closes.
    pub ema20: Option<Price>,
}

/// Break-even: the average plus the round trip, rounded up.
pub fn breakeven_level(avg: Price, cost: Ratio) -> Result<Price, PositionError> {
    let lift = cost.mul_ceil(avg.raw())?;
    let raw = avg
        .raw()
        .checked_add(lift)
        .ok_or(PositionError::Overflow("ladder.breakeven"))?;
    Ok(Price::new(raw, avg.scale())?)
}

/// What [`raise_candidate`] reads.
#[derive(Clone, Copy, Debug)]
pub struct RaiseInputs<'a> {
    /// The decision price.
    pub mark: Price,
    /// The lot's average.
    pub avg: Price,
    /// The R the lot is managed in.
    pub per_share_risk: Price,
    /// `max(0, high_water − avg)`.
    pub mfe_numerator: i64,
    /// The structure.
    pub facts: &'a LadderFacts,
    /// The thresholds.
    pub params: &'a LadderParams,
}

/// Stage 2's level: the daily higher low less `ceil(cushion_atr × ATR)` — `None` without both
/// facts (the level function `hl_less_cushion`).
///
/// # Errors
///
/// Arithmetic overflow.
pub fn structure_level(
    facts: &LadderFacts,
    params: &LadderParams,
) -> Result<Option<i64>, PositionError> {
    let (Some(low), Some(atr)) = (facts.daily_higher_low, facts.daily_atr) else {
        return Ok(None);
    };
    let cushion = params.cushion_atr.mul_ceil(atr.raw())?;
    low.raw()
        .checked_sub(cushion)
        .map(Some)
        .ok_or(PositionError::Overflow("ladder.structure"))
}

/// Stage 2 asks for its level ([`structure_level`]): positive and under the mark.
///
/// # Errors
///
/// Arithmetic overflow.
pub fn structure_stage(inputs: &RaiseInputs<'_>) -> Result<Option<Price>, PositionError> {
    match structure_level(inputs.facts, inputs.params)? {
        Some(level) if level > 0 && level < inputs.mark.raw() => {
            Ok(Some(Price::new(level, inputs.mark.scale())?))
        }
        _ => Ok(None),
    }
}

/// Stages 1 and 1′ ask for break-even ([`breakeven_level`]): under the mark, and either no
/// daily higher low with the intraday low at or above break-even (1) or the excursion at
/// `breakeven_fallback_mfe_r` R (1′).
///
/// # Errors
///
/// Arithmetic overflow, or a non-positive break-even.
pub fn breakeven_stage(inputs: &RaiseInputs<'_>) -> Result<Option<Price>, PositionError> {
    let breakeven = breakeven_level(inputs.avg, inputs.params.breakeven_cost)?;
    let intraday = inputs.facts.daily_higher_low.is_none()
        && inputs
            .facts
            .intraday_low
            .is_some_and(|low| low.raw() >= breakeven.raw());
    let fallback = inputs.per_share_risk.raw() > 0
        && inputs
            .params
            .breakeven_fallback_mfe_r
            .at_or_above(inputs.mfe_numerator, inputs.per_share_risk.raw())?;
    Ok((breakeven.raw() < inputs.mark.raw() && (intraday || fallback)).then_some(breakeven))
}

/// The highest stop the ladder asks for at this decision, and which stage
/// asked — before tick alignment and before the raise-only comparison, which
/// are the caller's. Break-even wins only above stage 2's level.
///
/// # Errors
///
/// Arithmetic overflow, or a non-positive break-even.
pub fn raise_candidate(inputs: &RaiseInputs<'_>) -> Result<Option<(Rule, Price)>, PositionError> {
    let structure = structure_stage(inputs)?;
    let breakeven = breakeven_stage(inputs)?;
    Ok(match (structure, breakeven) {
        (Some(level), Some(even)) if even.raw() > level.raw() => Some((Rule::BreakevenArm, even)),
        (Some(level), _) => Some((Rule::StructureBreakeven, level)),
        (None, Some(even)) => Some((Rule::BreakevenArm, even)),
        (None, None) => None,
    })
}

/// §7-1b: whether to add now (module doc). `inputs.lean` is not read.
///
/// # Errors
///
/// Scale mismatches and arithmetic overflow.
pub fn propose_structural_add(
    inputs: &PyramidInputs,
    add: &LadderAddFacts,
    daily_atr: Option<Price>,
    params: &LadderParams,
) -> Result<PyramidVerdict, PositionError> {
    let refuse = |reason| Ok(PyramidVerdict::Refused(reason));
    if inputs.adds_taken >= params.max_adds {
        return refuse(PyramidRefusal::MaxAddsReached);
    }
    if inputs.current_stop.raw() < inputs.entry.raw() {
        return refuse(PyramidRefusal::StopBelowAverage);
    }
    let high = add.prior_swing_high.raw();
    if add.daily_close.raw() <= high || inputs.mark.raw() <= high {
        return refuse(PyramidRefusal::NoNewHigh);
    }
    let (Some(ema20), Some(atr)) = (add.ema20, daily_atr) else {
        return refuse(PyramidRefusal::OverheatUnknown);
    };
    let line = ema20
        .raw()
        .checked_add(params.overheat_atr.mul_floor(atr.raw())?)
        .ok_or(PositionError::Overflow("ladder.overheat"))?;
    if add.daily_close.raw() > line {
        return refuse(PyramidRefusal::Overheated);
    }
    sized_add(inputs, params)
}

/// STR-32 WP6: a playbook lot's one add once its variant's trigger fired (the host's
/// [`PlaybookStop::add_trigger`]): adds taken `< max_adds`; the stop at or above the average
/// (§7-1b: the lot cannot lose — "불타기는 손절선 ≥ 평단일 때만"); then the §7-1b size (the
/// previous leg × the size ratio, at least one share) — no more than keeps the lot's new average
/// at or under the stop in force ([`average_cap`], FLOW-1018 §1-7: '추가 뒤 손절 ≥ 평단') — and the
/// stop the add brings below the price. The trigger replaces §7-1b's higher-low / new-high
/// structure (the table's pyramid guard rows add theirs: TP1, the pullback, the overheat, the room
/// over the stop); nothing else is waived, and the reducer validates the add again.
///
/// # Errors
///
/// Scale mismatches and arithmetic overflow.
pub fn propose_playbook_add(
    inputs: &PyramidInputs,
    max_adds: u32,
    params: &LadderParams,
) -> Result<PyramidVerdict, PositionError> {
    if inputs.adds_taken >= max_adds {
        return Ok(PyramidVerdict::Refused(PyramidRefusal::MaxAddsReached));
    }
    if inputs.current_stop.raw() < inputs.entry.raw() {
        return Ok(PyramidVerdict::Refused(PyramidRefusal::StopBelowAverage));
    }
    let cap = average_cap(inputs)?;
    if cap < 1 {
        return Ok(PyramidVerdict::Refused(
            PyramidRefusal::LiftsAverageOverStop,
        ));
    }
    sized_add_within(inputs, params, Some(cap))
}

/// FLOW-1018 §1-7 (정민님 '추가 뒤 손절 ≥ 평단'): the most shares an add at `inputs.mark` may buy
/// so the lot's new average stays at or under the stop in force —
/// `⌊(stop × held − cost) ÷ (mark − stop)⌋`, the cost exact; 0 when the stop is under the average
/// or the mark not over the stop.
///
/// # Errors
///
/// Scale mismatches and arithmetic overflow.
pub fn average_cap(inputs: &PyramidInputs) -> Result<i64, PositionError> {
    let scale = inputs.mark.scale();
    if inputs.current_stop.scale() != scale || inputs.cost_basis.scale() != scale {
        return Err(PositionError::ScaleMismatch("pyramid.average_cap"));
    }
    let stop = i128::from(inputs.current_stop.raw());
    let room = stop * i128::from(inputs.qty_open.raw()) - i128::from(inputs.cost_basis.raw());
    let step = i128::from(inputs.mark.raw()) - stop;
    if room < 0 || step <= 0 {
        return Ok(0);
    }
    i64::try_from(room / step).map_err(|_| PositionError::Overflow("pyramid.average_cap"))
}

/// FLOW-1018 §1-5 (lead 10-18): the absorption add's shares at `inputs.mark` over the stop in
/// force — at most `sold` (the trim's sold shares: it buys back, never past the lot before the
/// filing) and at most what keeps the lot's open risk `cost' − stop × qty'` within the frozen 1R,
/// `⌊(1R − (cost − stop × held)) ÷ (mark − stop)⌋`; 0 when the mark is not over the stop or no
/// room is left.
///
/// # Errors
///
/// Scale mismatches and arithmetic overflow.
pub fn absorb_add_qty(inputs: &PyramidInputs, sold: i64) -> Result<i64, PositionError> {
    let scale = inputs.mark.scale();
    if inputs.current_stop.scale() != scale
        || inputs.cost_basis.scale() != scale
        || inputs.risk_1r.scale() != scale
    {
        return Err(PositionError::ScaleMismatch("pyramid.absorb_add_qty"));
    }
    let stop = i128::from(inputs.current_stop.raw());
    let step = i128::from(inputs.mark.raw()) - stop;
    if step <= 0 || sold <= 0 {
        return Ok(0);
    }
    let open =
        (i128::from(inputs.cost_basis.raw()) - stop * i128::from(inputs.qty_open.raw())).max(0);
    let room = i128::from(inputs.risk_1r.raw()) - open;
    if room <= 0 {
        return Ok(0);
    }
    i64::try_from((room / step).min(i128::from(sold)))
        .map_err(|_| PositionError::Overflow("pyramid.absorb_add_qty"))
}

/// §7-1b's size and stop check, shared by both adds: the previous leg × the size ratio, at
/// least one share, and the stop the add brings under its price.
///
/// # Errors
///
/// Scale mismatches and arithmetic overflow.
pub fn sized_add(
    inputs: &PyramidInputs,
    params: &LadderParams,
) -> Result<PyramidVerdict, PositionError> {
    sized_add_within(inputs, params, None)
}

/// [`sized_add`] held to at most `cap` shares (a playbook lot's [`average_cap`]).
///
/// # Errors
///
/// Scale mismatches and arithmetic overflow.
pub fn sized_add_within(
    inputs: &PyramidInputs,
    params: &LadderParams,
    cap: Option<i64>,
) -> Result<PyramidVerdict, PositionError> {
    let refuse = |reason| Ok(PyramidVerdict::Refused(reason));
    let previous = inputs.last_add_qty.unwrap_or(inputs.base_qty);
    let qty = params.size_ratio.mul_floor(previous.raw())?;
    let qty = cap.map_or(qty, |cap| qty.min(cap));
    if qty < 1 {
        return refuse(PyramidRefusal::AddQtyBelowOne);
    }
    let (projected, _, _) = projection(inputs, qty)?;
    if projected >= i128::from(inputs.mark.raw()) {
        return refuse(PyramidRefusal::StopNotBelowPrice);
    }
    let projected =
        i64::try_from(projected).map_err(|_| PositionError::Overflow("ladder.projected_stop"))?;
    Ok(PyramidVerdict::Add {
        qty: stock_domain::numeric::Qty::new(qty, 0)?,
        limit: inputs.mark,
        projected_stop: Price::new(projected, inputs.mark.scale())?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn px(raw: i64) -> Price {
        Price::new(raw, 0).unwrap()
    }

    fn params() -> LadderParams {
        LadderParams {
            cushion_atr: Ratio::new(3, 10).unwrap(),
            breakeven_fallback_mfe_r: Ratio::new(3, 2).unwrap(),
            breakeven_cost: Ratio::new(30, 10_000).unwrap(),
            overheat_atr: Ratio::new(3, 1).unwrap(),
            max_adds: 3,
            size_ratio: Ratio::new(1, 2).unwrap(),
            pivot_bars: 2,
        }
    }

    fn raise(facts: &LadderFacts, mark: i64, mfe: i64) -> Option<(Rule, i64)> {
        let params = params();
        raise_candidate(&RaiseInputs {
            mark: px(mark),
            avg: px(10_000),
            per_share_risk: px(500),
            mfe_numerator: mfe,
            facts,
            params: &params,
        })
        .unwrap()
        .map(|(rule, price)| (rule, price.raw()))
    }

    const NONE: LadderFacts = LadderFacts {
        daily_higher_low: None,
        daily_atr: None,
        intraday_low: None,
        add: None,
        playbook: None,
    };

    #[test]
    fn nothing_without_structure_or_excursion() {
        assert_eq!(raise(&NONE, 10_400, 400), None);
    }

    #[test]
    fn the_fallback_breakeven_arms_at_one_and_a_half_r() {
        // 1.5R of 500 = 750; break-even = 10 000 + ceil(10 000 × 0.003) = 10 030.
        assert_eq!(raise(&NONE, 10_700, 749), None);
        assert_eq!(
            raise(&NONE, 10_700, 750),
            Some((Rule::BreakevenArm, 10_030))
        );
    }

    #[test]
    fn an_intraday_low_lifts_only_to_breakeven_and_only_before_a_daily_higher_low() {
        let facts = LadderFacts {
            intraday_low: Some(px(10_200)),
            ..NONE
        };
        assert_eq!(
            raise(&facts, 10_300, 300),
            Some((Rule::BreakevenArm, 10_030))
        );
        let below = LadderFacts {
            intraday_low: Some(px(10_020)),
            ..NONE
        };
        assert_eq!(raise(&below, 10_300, 300), None);
        let daily = LadderFacts {
            daily_higher_low: Some(px(9_800)),
            daily_atr: Some(px(200)),
            intraday_low: Some(px(10_200)),
            add: None,
            playbook: None,
        };
        // the daily stage owns it now: 9 800 − ceil(0.3 × 200) = 9 740.
        assert_eq!(
            raise(&daily, 10_300, 300),
            Some((Rule::StructureBreakeven, 9_740))
        );
    }

    #[test]
    fn the_daily_higher_low_minus_the_cushion() {
        let facts = LadderFacts {
            daily_higher_low: Some(px(10_500)),
            daily_atr: Some(px(200)),
            ..NONE
        };
        assert_eq!(
            raise(&facts, 11_000, 1_000),
            Some((Rule::StructureBreakeven, 10_440))
        );
    }

    #[test]
    fn a_candidate_at_or_above_the_mark_is_dropped() {
        let facts = LadderFacts {
            daily_higher_low: Some(px(10_500)),
            daily_atr: Some(px(200)),
            ..NONE
        };
        assert_eq!(raise(&facts, 10_440, 0), None);
    }

    fn add_inputs(stop: i64, mark: i64) -> PyramidInputs {
        PyramidInputs {
            market: stock_domain::market::MarketId::Kr,
            mark: px(mark),
            prior_high_water: px(mark),
            entry: px(10_000),
            per_share_risk: px(500),
            current_stop: px(stop),
            qty_open: stock_domain::numeric::Qty::new(100, 0).unwrap(),
            cost_basis: stock_domain::numeric::Money::new(1_000_000, 0).unwrap(),
            risk_1r: stock_domain::numeric::Money::new(50_000, 0).unwrap(),
            base_qty: stock_domain::numeric::Qty::new(100, 0).unwrap(),
            last_add_qty: None,
            adds_taken: 0,
            lean: None,
        }
    }

    /// FLOW-1018 §1-5: the absorption add's shares — 100 held at cost 1,000,000 (average
    /// 10,000), 1R 50,000; the stop 9,600 under the 9,800 price leaves `1,000,000 − 960,000 =
    /// 40,000` open, room 10,000 at 200 a share: 50, held to the trim's 33; none at the stop, none
    /// when the open risk is past the 1R.
    #[test]
    fn the_absorption_add_buys_back_within_the_trim_and_the_1r() {
        assert_eq!(absorb_add_qty(&add_inputs(9_600, 9_800), 33).unwrap(), 33);
        assert_eq!(absorb_add_qty(&add_inputs(9_600, 9_800), 100).unwrap(), 50);
        assert_eq!(absorb_add_qty(&add_inputs(9_800, 9_800), 33).unwrap(), 0);
        assert_eq!(absorb_add_qty(&add_inputs(9_000, 9_800), 33).unwrap(), 0);
        assert_eq!(absorb_add_qty(&add_inputs(9_600, 9_800), 0).unwrap(), 0);
    }

    fn add_facts(close: i64) -> LadderAddFacts {
        LadderAddFacts {
            prior_swing_high: px(11_000),
            daily_close: px(close),
            ema20: Some(px(10_600)),
        }
    }

    /// STR-32 WP6: a playbook add needs no higher low or new high — its trigger is the host's —
    /// but keeps §7-1b's safety: the stop at or above the average, the variant's one add, the
    /// size and the stop it brings; FLOW-1018 §1-7 holds its size to the average cap. Here the
    /// stop at 10,050 over the 10,000 average (100 shares, cost 1,000,000) allows
    /// ⌊(10,050 × 100 − 1,000,000) ÷ (10,400 − 10,050)⌋ = ⌊5,000 ÷ 350⌋ = 14 shares at 10,400 —
    /// not half the 100: the 14 keep the average (1,145,600 ÷ 114 = 10,049.1…) under 10,050.
    #[test]
    fn a_playbook_add_rides_its_trigger_within_the_safety_rules() {
        let verdict = propose_playbook_add(&add_inputs(10_050, 10_400), 1, &params()).unwrap();
        assert!(
            matches!(verdict, PyramidVerdict::Add { qty, .. } if qty.raw() == 14),
            "{verdict:?}"
        );
        // A wider stop leaves room for the whole half: ⌊(10,300 × 100 − 1,000,000) ÷ 100⌋ = 300.
        let wide = propose_playbook_add(&add_inputs(10_300, 10_400), 1, &params()).unwrap();
        assert!(
            matches!(wide, PyramidVerdict::Add { qty, .. } if qty.raw() == 50),
            "{wide:?}"
        );
        // The stop at the average: one share would lift it over the stop.
        assert_eq!(
            propose_playbook_add(&add_inputs(10_000, 10_400), 1, &params()).unwrap(),
            PyramidVerdict::Refused(PyramidRefusal::LiftsAverageOverStop)
        );
        assert_eq!(average_cap(&add_inputs(10_050, 10_400)).unwrap(), 14);
        assert_eq!(
            average_cap(&add_inputs(10_050, 10_050)).unwrap(),
            0,
            "no room over the stop"
        );
        assert_eq!(
            propose_playbook_add(&add_inputs(9_900, 10_400), 1, &params()).unwrap(),
            PyramidVerdict::Refused(PyramidRefusal::StopBelowAverage)
        );
        let mut taken = add_inputs(10_050, 10_400);
        taken.adds_taken = 1;
        assert_eq!(
            propose_playbook_add(&taken, 1, &params()).unwrap(),
            PyramidVerdict::Refused(PyramidRefusal::MaxAddsReached)
        );
    }

    #[test]
    fn a_structural_add_needs_a_stop_at_or_above_the_average() {
        let verdict = propose_structural_add(
            &add_inputs(9_900, 11_100),
            &add_facts(11_100),
            Some(px(200)),
            &params(),
        )
        .unwrap();
        assert_eq!(
            verdict,
            PyramidVerdict::Refused(PyramidRefusal::StopBelowAverage)
        );
    }

    #[test]
    fn a_structural_add_needs_the_close_above_the_prior_swing_high() {
        let verdict = propose_structural_add(
            &add_inputs(10_100, 11_100),
            &add_facts(11_000),
            Some(px(200)),
            &params(),
        )
        .unwrap();
        assert_eq!(verdict, PyramidVerdict::Refused(PyramidRefusal::NoNewHigh));
    }

    #[test]
    fn an_overheated_or_unknown_close_never_adds() {
        // 10 600 + 3 × 100 = 10 900 < 11 100.
        let hot = propose_structural_add(
            &add_inputs(10_100, 11_100),
            &add_facts(11_100),
            Some(px(100)),
            &params(),
        )
        .unwrap();
        assert_eq!(hot, PyramidVerdict::Refused(PyramidRefusal::Overheated));
        let unknown = propose_structural_add(
            &add_inputs(10_100, 11_100),
            &add_facts(11_100),
            None,
            &params(),
        )
        .unwrap();
        assert_eq!(
            unknown,
            PyramidVerdict::Refused(PyramidRefusal::OverheatUnknown)
        );
    }

    #[test]
    fn a_structural_add_is_half_the_previous_leg() {
        let verdict = propose_structural_add(
            &add_inputs(10_100, 11_100),
            &add_facts(11_100),
            Some(px(200)),
            &params(),
        )
        .unwrap();
        let PyramidVerdict::Add {
            qty,
            limit,
            projected_stop,
        } = verdict
        else {
            panic!("{verdict:?}");
        };
        assert_eq!((qty.raw(), limit.raw()), (50, 11_100));
        assert!(projected_stop.raw() < 11_100 && projected_stop.raw() >= 10_100);
    }

    #[test]
    fn the_depth_is_capped() {
        let mut inputs = add_inputs(10_100, 11_100);
        inputs.adds_taken = 3;
        let verdict =
            propose_structural_add(&inputs, &add_facts(11_100), Some(px(200)), &params()).unwrap();
        assert_eq!(
            verdict,
            PyramidVerdict::Refused(PyramidRefusal::MaxAddsReached)
        );
    }
}
