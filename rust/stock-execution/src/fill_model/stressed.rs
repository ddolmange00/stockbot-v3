//! The stressed arm — realistic under a declared adverse profile
//! (`IMP-80` §9 `STRESSED`, `STRATEGY.md` §11 3-arm).
//!
//! Mechanically it *is* [`RealisticFillModel`](super::RealisticFillModel): the
//! same book walk, the same impact law, the same queue rule
//! ([`REALISTIC_FILL_RULE_ID`](super::REALISTIC_FILL_RULE_ID)), run with the
//! crate-private `Knobs` taken from a [`StressProfile`]. Nothing is
//! re-implemented, so the two arms can differ in severity and never in
//! behaviour.
//!
//! Four levers, all of them inputs:
//!
//! | lever | effect |
//! |---|---|
//! | `spread_mult_ppm` | the paid half-spread is multiplied by `k`; the taken side moves away from the mid. A MARKET order priced off a print has no spread to widen and pays the realistic price |
//! | `liquidity_div_ppm` | displayed size, the print a quote-less MARKET order takes, and what a resting limit takes from a print are divided by `k`; the queue ahead is a market fact and is not |
//! | `latency_mult_ppm` | `decision + submit` latency is multiplied by `k`, so the order meets a later point |
//! | `adverse_move_ppm` | the assumed adverse move after a resting-limit fill |
//!
//! # No default profile
//!
//! [`StressProfile`] has no `Default` and no `default_2026()`. A stress level
//! is a claim about how bad execution can get, and `STRATEGY.md` §15 forbids
//! adopting an unverified number: whoever runs the arm states the profile, and
//! the goldens state theirs literally. A compiled-in default would quietly
//! become the number every promotion decision was made against.
//!
//! # Adverse selection is a note, not a price
//!
//! `IMP-80` §5 asks for the adverse-selection assumption to travel with the
//! result, and `IMP-80` §8 is where the real number gets measured. Applying
//! `adverse_move_ppm` to the fill price would bury an assumption inside a
//! number that reads like a measurement, so the arm does not: a resting-limit
//! fill carries [`Reason::AdverseSelectionAssumed`](super::Reason), and the
//! magnitude stays readable on the profile the caller passed in. Mark-out P&L
//! is the consumer's calculation, not the fill's.

use super::market_path::MarketPath;
use super::realistic::{Knobs, evaluate_book};
use super::{Arm, FillContext, FillIntent, FillModel, FillModelError, FillOutcome, PPM, Ppm};

/// How much worse than realistic the stressed arm assumes execution is.
///
/// Every field is a required input. Fields are private and
/// [`StressProfile::new`] is the one way in, so a profile that would make the
/// arm *better* than realistic cannot be built.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct StressProfile {
    spread_mult: Ppm,
    liquidity_div: Ppm,
    latency_mult: Ppm,
    adverse_move: Ppm,
}

impl StressProfile {
    /// Builds a profile.
    ///
    /// # Errors
    ///
    /// [`FillModelError::InvalidField`] when any multiplier is below
    /// `1.0` ([`PPM`]): a stressed arm that widened nothing would silently
    /// duplicate the realistic arm and break the `ideal >= realistic >=
    /// stressed` cost ordering the goldens assert.
    pub fn new(
        spread_mult: Ppm,
        liquidity_div: Ppm,
        latency_mult: Ppm,
        adverse_move: Ppm,
    ) -> Result<StressProfile, FillModelError> {
        for (name, value) in [
            ("spread_mult", spread_mult),
            ("liquidity_div", liquidity_div),
            ("latency_mult", latency_mult),
        ] {
            if value.get() < PPM {
                return Err(FillModelError::invalid_field(
                    name,
                    format!("must be >= {PPM} ppm (1.0), got {value}"),
                ));
            }
        }
        Ok(StressProfile {
            spread_mult,
            liquidity_div,
            latency_mult,
            adverse_move,
        })
    }

    /// Quoted-spread multiplier.
    pub const fn spread_mult(self) -> Ppm {
        self.spread_mult
    }

    /// Displayed-liquidity divisor.
    pub const fn liquidity_div(self) -> Ppm {
        self.liquidity_div
    }

    /// Latency multiplier.
    pub const fn latency_mult(self) -> Ppm {
        self.latency_mult
    }

    /// Assumed adverse move after a resting-limit fill, in ppm of price.
    ///
    /// Reported, not applied — see the module docs.
    pub const fn adverse_move(self) -> Ppm {
        self.adverse_move
    }
}

/// The pessimistic arm.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct StressedFillModel {
    profile: StressProfile,
}

impl StressedFillModel {
    /// Builds the arm around a stated profile.
    pub const fn new(profile: StressProfile) -> StressedFillModel {
        StressedFillModel { profile }
    }

    /// The profile this arm runs with.
    pub const fn profile(&self) -> StressProfile {
        self.profile
    }
}

impl FillModel for StressedFillModel {
    fn arm(&self) -> Arm {
        Arm::Stressed
    }

    fn evaluate(
        &self,
        intent: &FillIntent,
        path: &MarketPath,
        ctx: &FillContext,
    ) -> Result<FillOutcome, FillModelError> {
        let knobs = Knobs {
            spread_mult_ppm: self.profile.spread_mult.get(),
            liquidity_div_ppm: self.profile.liquidity_div.get(),
            latency_mult_ppm: self.profile.latency_mult.get(),
            adverse: true,
        };
        evaluate_book(intent, path, ctx, knobs, Arm::Stressed)
    }
}
