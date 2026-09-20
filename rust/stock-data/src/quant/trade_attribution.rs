//! Per-trade path attribution: MFE/MAE excursions, Chande efficiency and the
//! implementation-shortfall decomposition.
//!
//! Port of `stockbot/shared/quant/trade_attribution.py`. The *why* — Sweeney's
//! favorable/adverse excursion as an entry/stop diagnostic, Perold's shortfall
//! identity and the reason the impact split stays uncalibrated — lives in that
//! docstring; this module carries the arithmetic and the contracts.
//!
//! Three kinds of number live here and they must not be mixed up:
//!
//! * **prices** are integer ticks ([`Price`]) at one shared scale. Python took
//!   `float` prices and re-checked `math.isfinite` on every one; here a
//!   non-finite price cannot exist, so those checks are gone and the remaining
//!   refusals (non-positive entry, mixed scale, length mismatch) are
//!   [`KernelError`];
//! * **realized money** ([`compute_pnl_attribution`]) is exact `i128`
//!   arithmetic returned as [`Money`], with **no rounding**, at one scale shared
//!   by every field of [`PnlAttribution`] (`max` of the price scale and the
//!   supplied cost scales) — so Perold's identity can be checked by adding raw
//!   integers. Python computes the same numbers in binary floating point;
//!   agreement is exact wherever the doubles were exact and within `1e-9`
//!   otherwise;
//! * **ratios and statistics** (percent excursions, R-multiples, efficiencies)
//!   are `f64`, the one place `plan/impl/IMP-CODE-RULES.md` §3 allows it. Their
//!   formulas keep Python's exact operation order, so the doubles match
//!   bit for bit on the parity fixtures.
//!
//! `None` keeps its Python meaning throughout: *not computable*, never `0`. An
//! empty forward path is `Ok(None)`, an absent arrival price leaves its
//! shortfall children `None`, and an incomplete cost set leaves the net `None`.

use std::collections::BTreeMap;

use chrono::NaiveDate;
use stock_domain::instrument::InstrumentId;
use stock_domain::numeric::{Fixed, Money, Price};

use crate::bar::to_f64;
use crate::error::KernelError;

/// Denominators at or below this are treated as zero, exactly as in Python.
const EPS: f64 = 1e-9;

// --- excursions ------------------------------------------------------------

/// Path excursion statistics for one trade (long basis) over the forward bars.
///
/// `mfe_pct >= 0` and `mae_pct <= 0` by construction: entry is the baseline, so
/// a favorable excursion can never be worse than "no move" and an adverse one
/// never better. The R-normalized fields are `None` when no usable stop was
/// supplied — never fabricated.
///
/// Fields are private and [`Excursions::new`] enforces the sign invariants that
/// Python re-checked inside `compute_trade_efficiency`; here they cannot be
/// violated by a hand-built or round-tripped value in the first place.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Excursions {
    mfe_pct: f64,
    mae_pct: f64,
    mfe_r: Option<f64>,
    mae_r: Option<f64>,
    mfe_bar: Option<usize>,
    mae_bar: Option<usize>,
}

impl Excursions {
    /// Builds an excursion record, refusing a non-finite or wrong-signed field.
    ///
    /// `mfe_bar`/`mae_bar` are the 0-based bar of each extreme. Python spells
    /// "the extreme never left entry" as the sentinel `-1`; this port spells it
    /// `None`, because a sentinel index is exactly the kind of magic value the
    /// crate contract keeps out of its types.
    ///
    /// # Errors
    ///
    /// [`KernelError::NonFinite`] for a NaN/inf field,
    /// [`KernelError::InvalidParameter`] for a negative MFE, a positive MAE or
    /// their R-normalized counterparts.
    pub fn new(
        mfe_pct: f64,
        mae_pct: f64,
        mfe_r: Option<f64>,
        mae_r: Option<f64>,
        mfe_bar: Option<usize>,
        mae_bar: Option<usize>,
    ) -> Result<Excursions, KernelError> {
        require_non_negative_stat("mfe_pct", mfe_pct)?;
        require_non_positive_stat("mae_pct", mae_pct)?;
        if let Some(v) = mfe_r {
            require_non_negative_stat("mfe_r", v)?;
        }
        if let Some(v) = mae_r {
            require_non_positive_stat("mae_r", v)?;
        }
        Ok(Excursions {
            mfe_pct,
            mae_pct,
            mfe_r,
            mae_r,
            mfe_bar,
            mae_bar,
        })
    }

    /// Best favorable excursion as a percent of entry (`>= 0`).
    pub const fn mfe_pct(&self) -> f64 {
        self.mfe_pct
    }
    /// Worst adverse excursion as a percent of entry (`<= 0`).
    pub const fn mae_pct(&self) -> f64 {
        self.mae_pct
    }
    /// Favorable excursion in R units, if a usable stop was supplied.
    pub const fn mfe_r(&self) -> Option<f64> {
        self.mfe_r
    }
    /// Adverse excursion in R units, if a usable stop was supplied.
    pub const fn mae_r(&self) -> Option<f64> {
        self.mae_r
    }
    /// Bar of the highest high, if price ever rose above entry.
    pub const fn mfe_bar(&self) -> Option<usize> {
        self.mfe_bar
    }
    /// Bar of the lowest low, if price ever fell below entry.
    pub const fn mae_bar(&self) -> Option<usize> {
        self.mae_bar
    }
}

/// Outlier clamps on the R-normalized excursions.
///
/// An `|mae_r|` past 2.0 means price blew through twice the stop distance, which
/// is a data-quality signal rather than a trade statistic; the mirror cap on
/// `mfe_r` is Python's. `None` disables that side.
///
/// Python validates neither bound, so a positive floor or a negative cap
/// produces an `Excursions` that fails only later, inside
/// `compute_trade_efficiency`. Here the same refusal happens at the parameter,
/// which is the only intentional behaviour change in this type.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ExcursionClamps {
    mae_r_floor: Option<f64>,
    mfe_r_cap: Option<f64>,
}

impl ExcursionClamps {
    /// Builds clamps, refusing a non-finite bound, a positive floor or a
    /// negative cap.
    ///
    /// # Errors
    ///
    /// [`KernelError::NonFinite`] or [`KernelError::InvalidParameter`].
    pub fn new(
        mae_r_floor: Option<f64>,
        mfe_r_cap: Option<f64>,
    ) -> Result<ExcursionClamps, KernelError> {
        if let Some(v) = mae_r_floor {
            require_non_positive_stat("mae_r_floor", v)?;
        }
        if let Some(v) = mfe_r_cap {
            require_non_negative_stat("mfe_r_cap", v)?;
        }
        Ok(ExcursionClamps {
            mae_r_floor,
            mfe_r_cap,
        })
    }

    /// Python's keyword defaults: floor `-2.0 R`, cap `+10.0 R`.
    pub const fn default_prior() -> ExcursionClamps {
        ExcursionClamps {
            mae_r_floor: Some(-2.0),
            mfe_r_cap: Some(10.0),
        }
    }

    /// Both clamps disabled (Python's `mae_r_floor=None, mfe_r_cap=None`).
    pub const fn unclamped() -> ExcursionClamps {
        ExcursionClamps {
            mae_r_floor: None,
            mfe_r_cap: None,
        }
    }
}

/// Per-trade MFE/MAE from the forward bar path (long basis).
///
/// `highs`/`lows` are the entry-forward bars in time order and must be the same
/// length. Entry is the baseline: the favorable excursion is
/// `max(0, highest_high - entry)` and the adverse one `min(0, lowest_low -
/// entry)`, so a trade that only fell has `mfe_pct == 0.0` — not a negative
/// "favorable" excursion — and its `mfe_bar` is `None`. Ties go to the first
/// occurrence, as Python's `max`/`min` over indices do.
///
/// An empty path returns `Ok(None)`: no forward bar was observed, which is not
/// the same fact as a zero excursion.
///
/// # Errors
///
/// [`KernelError::InvalidParameter`] for a non-positive entry or a
/// length mismatch, [`KernelError::MixedScale`] when a high/low/stop does not
/// share the entry's price scale, [`KernelError::Overflow`] on integer
/// overflow, [`KernelError::NonFinite`] if a computed statistic is not finite.
pub fn compute_mfe_mae(
    entry_price: Price,
    highs: &[Price],
    lows: &[Price],
    stop_price: Option<Price>,
    clamps: &ExcursionClamps,
) -> Result<Option<Excursions>, KernelError> {
    if entry_price.raw() <= 0 {
        return Err(KernelError::InvalidParameter {
            name: "entry_price",
            reason: format!("must be > 0, got raw {}", entry_price.raw()),
        });
    }
    if highs.len() != lows.len() {
        return Err(KernelError::InvalidParameter {
            name: "highs",
            reason: format!(
                "highs/lows must be equal length, got {} and {}",
                highs.len(),
                lows.len()
            ),
        });
    }
    let scale = entry_price.scale();
    for p in highs.iter().chain(lows.iter()).chain(stop_price.iter()) {
        if p.scale() != scale {
            return Err(KernelError::MixedScale {
                left: scale,
                right: p.scale(),
            });
        }
    }
    let (Some(&first_high), Some(&first_low)) = (highs.first(), lows.first()) else {
        return Ok(None); // no forward bars — honest, not a fabricated 0
    };

    // First occurrence of each extreme: strict comparison never moves the index
    // onto a later equal value, matching Python's `max`/`min` over `range`.
    let mut hi_bar = 0usize;
    let mut highest = first_high;
    for (i, p) in highs.iter().enumerate() {
        if p.raw() > highest.raw() {
            hi_bar = i;
            highest = *p;
        }
    }
    let mut lo_bar = 0usize;
    let mut lowest = first_low;
    for (i, p) in lows.iter().enumerate() {
        if p.raw() < lowest.raw() {
            lo_bar = i;
            lowest = *p;
        }
    }

    let entry_raw = entry_price.raw();
    let favorable = signed_delta(highest.raw(), entry_raw, scale)?;
    let adverse = signed_delta(lowest.raw(), entry_raw, scale)?;
    let favorable = to_f64(Fixed::new(favorable.raw().max(0), scale)?);
    let adverse = to_f64(Fixed::new(adverse.raw().min(0), scale)?);
    let mfe_bar = (highest.raw() > entry_raw).then_some(hi_bar);
    let mae_bar = (lowest.raw() < entry_raw).then_some(lo_bar);

    let entry = to_f64(entry_price);
    let mfe_pct = favorable / entry * 100.0;
    let mae_pct = adverse / entry * 100.0;

    let mut mfe_r: Option<f64> = None;
    let mut mae_r: Option<f64> = None;
    if let Some(stop) = stop_price {
        let denom = to_f64(signed_delta(entry_raw, stop.raw(), scale)?).abs();
        if denom > EPS {
            let mut favorable_r = favorable / denom;
            let mut adverse_r = adverse / denom;
            if let Some(floor) = clamps.mae_r_floor
                && adverse_r < floor
            {
                adverse_r = floor;
            }
            if let Some(cap) = clamps.mfe_r_cap
                && favorable_r > cap
            {
                favorable_r = cap;
            }
            mfe_r = Some(favorable_r);
            mae_r = Some(adverse_r);
        }
    }

    Excursions::new(mfe_pct, mae_pct, mfe_r, mae_r, mfe_bar, mae_bar).map(Some)
}

// --- per-trade record ------------------------------------------------------

/// One per-trade attribution row: entry context, path excursions and outcome.
///
/// A pure container; the ablation layer that groups rows by feature lives above
/// this crate. `F` is the caller's feature-value type — Python's `features` is a
/// `Mapping[str, object]`, and this port refuses to guess a closed value enum
/// for it rather than flattening everything to strings.
#[derive(Clone, Debug, PartialEq)]
pub struct TradeAttribution<F> {
    /// Instrument the trade was in.
    pub symbol: InstrumentId,
    /// Trading date of the entry (Python carried the same date as a string).
    pub entry_date: NaiveDate,
    /// Entry price in integer ticks.
    pub entry_price: Price,
    /// Path excursions, or `None` when the forward path was not evaluable.
    pub excursions: Option<Excursions>,
    /// Realized return in percent, or `None` while the trade is open.
    pub realized_return_pct: Option<f64>,
    /// Entry-time feature snapshot to attribute against.
    pub features: BTreeMap<String, F>,
}

// --- efficiency ------------------------------------------------------------

/// Chande-style trade efficiency, edge ratio and giveback for one trade.
///
/// `None` means not computable (zero excursion range, zero denominator, missing
/// R), never a fabricated value. `etd_pct` is typed `f64` rather than
/// `Option<f64>` because [`compute_trade_efficiency`] — Python's only producer —
/// always computes it; the optional spelling in the Python dataclass has no
/// reachable `None`.
///
/// Measurement only: nothing here may become an auto-applied weight.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TradeEfficiency {
    /// `favorable / range`; 1 = entered at the trade low.
    pub entry_efficiency: Option<f64>,
    /// `(realized_move - adverse) / range`; 1 = exited at the trade high.
    pub exit_efficiency: Option<f64>,
    /// `realized_move / range`.
    pub total_efficiency: Option<f64>,
    /// Giveback off the high as a percent of entry.
    pub etd_pct: f64,
    /// `realized_move / favorable`: the fraction of the MFE actually realized.
    pub capture_ratio: Option<f64>,
    /// `mfe_pct / |mae_pct|`: the per-trade E-ratio.
    pub edge_ratio: Option<f64>,
    /// `mfe_r - realized_r`: the R-unit pullback from the peak.
    pub giveback_r: Option<f64>,
}

/// Per-trade efficiency from one [`Excursions`] plus entry/exit price.
///
/// `exit_price` is only required to be a price in the same scale — a
/// non-positive exit is not refused here, matching Python, which finite-checks
/// the exit but does not bound it.
///
/// # Errors
///
/// [`KernelError::InvalidParameter`] for a non-positive entry,
/// [`KernelError::MixedScale`] when exit and entry disagree on scale,
/// [`KernelError::NonFinite`] for a non-finite `realized_r`.
pub fn compute_trade_efficiency(
    excursions: &Excursions,
    entry_price: Price,
    exit_price: Price,
    realized_r: Option<f64>,
) -> Result<TradeEfficiency, KernelError> {
    if entry_price.raw() <= 0 {
        return Err(KernelError::InvalidParameter {
            name: "entry_price",
            reason: format!("must be > 0, got raw {}", entry_price.raw()),
        });
    }
    if exit_price.scale() != entry_price.scale() {
        return Err(KernelError::MixedScale {
            left: entry_price.scale(),
            right: exit_price.scale(),
        });
    }
    if let Some(r) = realized_r
        && !r.is_finite()
    {
        return Err(KernelError::NonFinite("realized_r"));
    }

    let entry = to_f64(entry_price);
    let exit = to_f64(exit_price);
    let favorable = excursions.mfe_pct / 100.0 * entry; // >= 0
    let adverse = excursions.mae_pct / 100.0 * entry; // <= 0
    let range = favorable - adverse; // >= 0
    let realized_move = exit - entry;

    let (entry_efficiency, exit_efficiency, total_efficiency) = if range > EPS {
        (
            Some(favorable / range),
            Some((realized_move - adverse) / range),
            Some(realized_move / range),
        )
    } else {
        (None, None, None)
    };
    let etd_pct = (favorable - realized_move) / entry * 100.0;
    let capture_ratio = (favorable > EPS).then(|| realized_move / favorable);
    let edge_ratio =
        (excursions.mae_pct.abs() > EPS).then(|| excursions.mfe_pct / excursions.mae_pct.abs());
    let giveback_r = match (excursions.mfe_r, realized_r) {
        (Some(mfe_r), Some(realized)) => Some(mfe_r - realized),
        _ => None,
    };

    Ok(TradeEfficiency {
        entry_efficiency,
        exit_efficiency,
        total_efficiency,
        etd_pct,
        capture_ratio,
        edge_ratio,
        giveback_r,
    })
}

// --- implementation shortfall ----------------------------------------------

/// Inputs to [`compute_pnl_attribution`], long basis.
///
/// Fill prices are required; arrival prices and costs are optional and their
/// absence propagates as `None` rather than as a zero. `target_qty` is the size
/// the plan asked for and `closed_qty` the size actually round-tripped, so
/// `target_qty - closed_qty` is what the missed-opportunity child prices.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PnlInputs {
    /// Size the plan asked for.
    pub target_qty: i64,
    /// Size actually round-tripped; must not exceed `target_qty`.
    pub closed_qty: i64,
    /// Average entry fill price.
    pub entry_avg_fill_price: Price,
    /// Average exit fill price.
    pub exit_avg_fill_price: Price,
    /// Decision-time (arrival) price of the entry leg, if recorded.
    pub entry_arrival_price: Option<Price>,
    /// Decision-time (arrival) price of the exit leg, if recorded.
    pub exit_arrival_price: Option<Price>,
    /// Realized commission over both legs.
    pub commission: Option<Money>,
    /// Realized 증권거래세 (sell side).
    pub securities_transaction_tax: Option<Money>,
    /// Realized 농특세 (sell side).
    pub agriculture_surtax: Option<Money>,
    /// Planned risk per share (`|entry - stop|`), the R unit of the multiple.
    pub initial_risk_per_share: Option<Money>,
}

/// Implementation-shortfall decomposition of one closed trade (long basis).
///
/// The parent identity (Perold 1988) is `implementation_shortfall =
/// paper_gross_pnl - realized_net_pnl`, and it must equal the sum of the
/// children. [`compute_pnl_attribution`] fills **mode (a), impact-unsplit**:
/// `arrival_drift_slippage`, `fill_quality_residual` and the two impact fields
/// need a calibrated unimpacted mid and stay `None`, so the raw per-leg
/// slippage *is* that unsplit bundle and the identity reads
///
/// ```text
/// IS = entry_slippage + exit_slippage + missed_opportunity_cost
///      + commission + securities_transaction_tax + agriculture_surtax
/// ```
///
/// The mode (b) fields are carried, not dropped, because the invariant that
/// matters is "never both the raw slippage and its split children" — that is
/// the double-count trap, and it can only be stated if both can be named.
///
/// Every money field shares one scale (`max` of the price scale and the supplied
/// cost scales), so the identity can be checked on raw integers. Python's
/// `_krw` suffixes are dropped: the arithmetic is currency-neutral and the
/// [`Money`] carries its own scale, exactly as in [`crate::cost`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PnlAttribution {
    /// `target_qty * (exit_arrival - entry_arrival)`: the frictionless ideal.
    pub paper_gross_pnl: Option<Money>,
    /// `closed_qty * (exit_fill - entry_fill)`: real fills, pre-cost.
    pub realized_gross_pnl: Option<Money>,
    /// Gross less commission, 증권거래세 and 농특세; `None` unless all three are known.
    pub realized_net_pnl: Option<Money>,
    /// `net / (initial_risk_per_share * closed_qty)`, the Van Tharp R-multiple.
    pub realized_r_multiple: Option<f64>,
    /// Parent: `paper_gross - realized_net`.
    pub implementation_shortfall: Option<Money>,
    /// Mode (b) child — always `None` here (needs calibration).
    pub arrival_drift_slippage: Option<Money>,
    /// Mode (b) child — always `None` here (needs calibration).
    pub fill_quality_residual: Option<Money>,
    /// `(target_qty - closed_qty) * (exit_arrival - entry_arrival)`; may be negative.
    pub missed_opportunity_cost: Option<Money>,
    /// Commission over both legs, as supplied.
    pub commission: Option<Money>,
    /// 증권거래세, as supplied.
    pub securities_transaction_tax: Option<Money>,
    /// 농특세, as supplied.
    pub agriculture_surtax: Option<Money>,
    /// Mode (b) child — always `None` here (needs calibration).
    pub temporary_market_impact: Option<Money>,
    /// Mode (b) child — always `None` here (needs calibration).
    pub permanent_market_impact: Option<Money>,
    /// `closed_qty * (entry_fill - entry_arrival)`.
    pub entry_slippage: Option<Money>,
    /// `-closed_qty * (exit_fill - exit_arrival)`.
    pub exit_slippage: Option<Money>,
}

/// Six-way implementation-shortfall decomposition, mode (a).
///
/// # Errors
///
/// [`KernelError::InvalidParameter`] for a negative quantity, a `closed_qty`
/// above `target_qty`, a non-positive price or risk, or a negative cost;
/// [`KernelError::MixedScale`] when the prices disagree on scale;
/// [`KernelError::Overflow`] on integer overflow.
pub fn compute_pnl_attribution(inputs: &PnlInputs) -> Result<PnlAttribution, KernelError> {
    require_non_negative_qty("target_qty", inputs.target_qty)?;
    require_non_negative_qty("closed_qty", inputs.closed_qty)?;
    if inputs.closed_qty > inputs.target_qty {
        return Err(KernelError::InvalidParameter {
            name: "closed_qty",
            reason: format!(
                "closed_qty ({}) cannot exceed target_qty ({})",
                inputs.closed_qty, inputs.target_qty
            ),
        });
    }
    let price_scale = inputs.entry_avg_fill_price.scale();
    for (name, price) in [
        ("entry_avg_fill_price", Some(inputs.entry_avg_fill_price)),
        ("exit_avg_fill_price", Some(inputs.exit_avg_fill_price)),
        ("entry_arrival_price", inputs.entry_arrival_price),
        ("exit_arrival_price", inputs.exit_arrival_price),
    ] {
        let Some(price) = price else { continue };
        if price.scale() != price_scale {
            return Err(KernelError::MixedScale {
                left: price_scale,
                right: price.scale(),
            });
        }
        if price.raw() <= 0 {
            return Err(KernelError::InvalidParameter {
                name,
                reason: format!("must be > 0, got raw {}", price.raw()),
            });
        }
    }
    for (name, cost) in [
        ("commission", inputs.commission),
        (
            "securities_transaction_tax",
            inputs.securities_transaction_tax,
        ),
        ("agriculture_surtax", inputs.agriculture_surtax),
    ] {
        if let Some(cost) = cost
            && cost.raw() < 0
        {
            return Err(KernelError::InvalidParameter {
                name,
                reason: format!("must be >= 0 or absent, got raw {}", cost.raw()),
            });
        }
    }
    if let Some(risk) = inputs.initial_risk_per_share
        && risk.raw() <= 0
    {
        return Err(KernelError::InvalidParameter {
            name: "initial_risk_per_share",
            reason: format!("must be > 0 or absent, got raw {}", risk.raw()),
        });
    }

    // One scale for every money field, so the shortfall identity is an integer
    // sum. Widening only: no realized cost is ever rounded here.
    let mut scale = price_scale;
    for cost in [
        inputs.commission,
        inputs.securities_transaction_tax,
        inputs.agriculture_surtax,
    ]
    .into_iter()
    .flatten()
    {
        scale = scale.max(cost.scale());
    }

    let entry_fill = inputs.entry_avg_fill_price;
    let exit_fill = inputs.exit_avg_fill_price;
    let realized_gross = qty_times_delta(inputs.closed_qty, exit_fill, entry_fill, scale)?;

    let realized_net = match (
        inputs.commission,
        inputs.securities_transaction_tax,
        inputs.agriculture_surtax,
    ) {
        (Some(commission), Some(tax), Some(surtax)) => {
            let costs = sum_money(&[commission, tax, surtax], scale)?;
            Some(sub_money(realized_gross, costs, scale)?)
        }
        _ => None,
    };

    let (paper_gross, missed) = match (inputs.entry_arrival_price, inputs.exit_arrival_price) {
        (Some(entry_arrival), Some(exit_arrival)) => (
            Some(qty_times_delta(
                inputs.target_qty,
                exit_arrival,
                entry_arrival,
                scale,
            )?),
            Some(qty_times_delta(
                inputs.target_qty - inputs.closed_qty,
                exit_arrival,
                entry_arrival,
                scale,
            )?),
        ),
        _ => (None, None),
    };
    let entry_slippage = match inputs.entry_arrival_price {
        Some(arrival) => Some(qty_times_delta(
            inputs.closed_qty,
            entry_fill,
            arrival,
            scale,
        )?),
        None => None,
    };
    let exit_slippage = match inputs.exit_arrival_price {
        Some(arrival) => Some(qty_times_delta(
            inputs.closed_qty,
            arrival,
            exit_fill,
            scale,
        )?),
        None => None,
    };
    let implementation_shortfall = match (paper_gross, realized_net) {
        (Some(paper), Some(net)) => Some(sub_money(paper, net, scale)?),
        _ => None,
    };
    let realized_r_multiple = match (realized_net, inputs.initial_risk_per_share) {
        (Some(net), Some(risk)) if inputs.closed_qty > 0 => {
            let denom = to_f64(risk) * inputs.closed_qty as f64;
            let r = to_f64(net) / denom;
            if !r.is_finite() {
                return Err(KernelError::NonFinite("realized_r_multiple"));
            }
            Some(r)
        }
        _ => None,
    };

    Ok(PnlAttribution {
        paper_gross_pnl: paper_gross,
        realized_gross_pnl: Some(realized_gross),
        realized_net_pnl: realized_net,
        realized_r_multiple,
        implementation_shortfall,
        arrival_drift_slippage: None, // mode (a): unsplit — needs calibration
        fill_quality_residual: None,
        missed_opportunity_cost: missed,
        commission: normalize_opt(inputs.commission, scale)?,
        securities_transaction_tax: normalize_opt(inputs.securities_transaction_tax, scale)?,
        agriculture_surtax: normalize_opt(inputs.agriculture_surtax, scale)?,
        temporary_market_impact: None,
        permanent_market_impact: None,
        entry_slippage,
        exit_slippage,
    })
}

// --- shared arithmetic -----------------------------------------------------

/// `left - right` as a [`Fixed`] at `scale`, refusing integer overflow.
fn signed_delta(left: i64, right: i64, scale: u8) -> Result<Fixed, KernelError> {
    let raw = left.checked_sub(right).ok_or(KernelError::Overflow)?;
    Ok(Fixed::new(raw, scale)?)
}

/// `qty * (minuend - subtrahend)`, exact, re-expressed at `scale`.
fn qty_times_delta(
    qty: i64,
    minuend: Price,
    subtrahend: Price,
    scale: u8,
) -> Result<Money, KernelError> {
    let delta = i128::from(minuend.raw())
        .checked_sub(i128::from(subtrahend.raw()))
        .ok_or(KernelError::Overflow)?;
    let product = delta
        .checked_mul(i128::from(qty))
        .ok_or(KernelError::Overflow)?;
    let raw = i64::try_from(product).map_err(|_| KernelError::Overflow)?;
    normalize(Fixed::new(raw, minuend.scale())?, scale)
}

/// Re-expresses a money value at `scale`; widening only, so nothing is rounded.
fn normalize(value: Money, scale: u8) -> Result<Money, KernelError> {
    Ok(value.normalize_to(scale)?)
}

fn normalize_opt(value: Option<Money>, scale: u8) -> Result<Option<Money>, KernelError> {
    match value {
        Some(v) => normalize(v, scale).map(Some),
        None => Ok(None),
    }
}

fn sum_money(terms: &[Money], scale: u8) -> Result<Money, KernelError> {
    let mut total: i64 = 0;
    for term in terms {
        total = total
            .checked_add(normalize(*term, scale)?.raw())
            .ok_or(KernelError::Overflow)?;
    }
    Ok(Fixed::new(total, scale)?)
}

fn sub_money(left: Money, right: Money, scale: u8) -> Result<Money, KernelError> {
    let raw = normalize(left, scale)?
        .raw()
        .checked_sub(normalize(right, scale)?.raw())
        .ok_or(KernelError::Overflow)?;
    Ok(Fixed::new(raw, scale)?)
}

fn require_non_negative_qty(name: &'static str, qty: i64) -> Result<(), KernelError> {
    if qty < 0 {
        return Err(KernelError::InvalidParameter {
            name,
            reason: format!("must be >= 0, got {qty}"),
        });
    }
    Ok(())
}

fn require_non_negative_stat(name: &'static str, value: f64) -> Result<(), KernelError> {
    if !value.is_finite() {
        return Err(KernelError::NonFinite(name));
    }
    if value < 0.0 {
        return Err(KernelError::InvalidParameter {
            name,
            reason: format!("must be >= 0, got {value}"),
        });
    }
    Ok(())
}

fn require_non_positive_stat(name: &'static str, value: f64) -> Result<(), KernelError> {
    if !value.is_finite() {
        return Err(KernelError::NonFinite(name));
    }
    if value > 0.0 {
        return Err(KernelError::InvalidParameter {
            name,
            reason: format!("must be <= 0, got {value}"),
        });
    }
    Ok(())
}
