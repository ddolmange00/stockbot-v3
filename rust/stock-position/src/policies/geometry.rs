//! One decision's geometry of a lot: what the §7-1 lattice measured a mark against — the
//! average, the stop, the excursion, the R — derived once from the lot's books.
//!
//! The judgment layer's predicates and level functions read it (`stock-judge`, design §12-1 D:
//! `pm_inputs_ready`, the V4 raises and adds, the reverse signal); the lattice reads the same
//! values through [`super::StrategyPolicy`] until its last call is gone.

use stock_domain::numeric::Price;

use crate::error::PositionError;
use crate::state::{PositionPhase, PositionState};

/// One decision's geometry (module doc).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LotGeometry {
    /// The lot's price scale.
    pub scale: u8,
    /// The average (cost per share).
    pub entry: Price,
    /// The decision price.
    pub mark: Price,
    /// The stop in force.
    pub stop: Price,
    /// The highest mark seen, this one included.
    pub high_water: Price,
    /// The R the lot is managed in: the average less the risk anchor.
    pub per_share_risk: Price,
}

impl LotGeometry {
    /// The geometry of `state` at `mark`, or `None` when nothing may be judged on it: a lot
    /// closed, in unknown recovery or leaving under a full exit, a flat lot, one without a stop
    /// or an initial stop, or one whose R is not positive. `high_water` is the highest mark seen
    /// before (`None` = not tracked: this mark is the whole excursion); `risk_anchor` the stop
    /// an add re-anchored the management R to — taken while at or above the initial stop and
    /// under the average, the initial stop otherwise.
    ///
    /// # Errors
    ///
    /// [`PositionError::ScaleMismatch`] when `mark` is not on the lot's price scale, and the
    /// arithmetic's overflow.
    pub fn of(
        state: &PositionState,
        mark: Price,
        high_water: Option<Price>,
        risk_anchor: Option<Price>,
    ) -> Result<Option<LotGeometry>, PositionError> {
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
        if mark.scale() != scale {
            return Err(PositionError::ScaleMismatch("market_data.last"));
        }
        let (Some(stop), Some(initial_stop)) = (state.stop(), state.initial_stop()) else {
            return Ok(None);
        };
        let anchor = match risk_anchor {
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
        let high_water = match high_water {
            Some(high) if high.raw() > mark.raw() => high,
            _ => mark,
        };
        Ok(Some(LotGeometry {
            scale,
            entry: state.avg_price(),
            mark,
            stop,
            high_water,
            per_share_risk: Price::new(risk, scale)?,
        }))
    }

    /// `max(0, high_water − entry)` — the numerator of `MFE in R`, kept whole so a threshold
    /// lands on the same side as the cross-product the rules compare with.
    ///
    /// # Errors
    ///
    /// [`PositionError::Overflow`].
    pub fn mfe_numerator(&self) -> Result<i64, PositionError> {
        let raw = self
            .high_water
            .raw()
            .checked_sub(self.entry.raw())
            .ok_or(PositionError::Overflow("policy.mfe_numerator"))?;
        Ok(raw.max(0))
    }
}
