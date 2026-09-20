//! Transaction cost models — KR cash equity and US cash equity.
//!
//! Port of `stockbot/markets/kr/cost_model.py` and
//! `stockbot/markets/us/us_cost_model.py`. The rate schedules, their sources and
//! the reason a single model has to serve both the shadow-fill path and the
//! measurement path live in those docstrings; this module carries the arithmetic
//! and the 2026 defaults.
//!
//! Two kinds of number live here and they must not be mixed up:
//!
//! * **realized money** ([`realized_costs_kr`], [`realized_net_kr`],
//!   [`realized_costs_us`], [`realized_net_us`], [`buy_cost_us`],
//!   [`sell_cost_us`]) is exact integer arithmetic in `i128`, returned as
//!   [`Money`] with **no rounding at all** — the result scale is
//!   `price_scale + rate_scale` (widened for the per-share TAF), so every digit
//!   the rate produced is preserved. Quantising to a broker's minor unit is the
//!   caller's decision, made once, at the ledger boundary;
//! * **screening statistics** ([`KrCostModel::round_trip_pct`],
//!   [`UsCostModel::round_trip_pct`], `slippage_pct`) are percentages, and those
//!   are `f64` — the one place `IMP-CODE-RULES.md` §3 allows it. They are a
//!   first-order additive approximation (as in Python) and never touch an order.
//!
//! Differences from Python, all deliberate:
//!
//! * rates are **fractions**, not percents: `0.015%` is
//!   `Fixed::new(15, 5)` = `0.00015`. Python stores `0.015` and divides by 100 at
//!   every use site; storing the fraction removes that repeated conversion and
//!   keeps the realized-cost multiplication exact;
//! * `entry`/`exit` must be positive and share one scale, and `qty` must be
//!   `>= 1`. Python accepts a negative or zero quantity and returns a negative or
//!   zero cost; on this path that is malformed input, not a result;
//! * realized costs are exact. Python's `0.00015 * 210_000` is
//!   `31.499999999999996`; here it is `31.5` (raw `3_150_000` at scale 5). The
//!   binary-float residue is the error, not the fix;
//! * a `CostModel` carries `version` and `effective_from` (`IMP-20-KERNEL.md` §8:
//!   today's fee schedule must never be applied to a past trade). Nothing here
//!   selects a model by date — that is the caller's ledger decision — but the
//!   stamp travels with the rates so the choice can be audited.
//!
//! Slippage is deliberately **not** charged by the realized functions: it is
//! already internalized in the fill prices, and subtracting it again would
//! double-count (same contract as the Python originals).

use stock_domain::error::DomainError;
use stock_domain::numeric::{Fixed, MAX_SCALE, Money, Price};

use crate::error::KernelError;

/// A cost rate as a **fraction** of notional (or of price, for slippage):
/// `0.00015` is 1.5 basis points, i.e. the `0.015%` Python spells as `0.015`.
pub type Rate = Fixed;

/// Identifier of a fee schedule generation.
///
/// Paired with `effective_from`, it is what lets a reader tell which schedule
/// produced a recorded cost. Blank is refused: an unnamed schedule cannot be
/// audited.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct CostModelVersion(String);

impl CostModelVersion {
    /// Builds a version tag, refusing an empty or whitespace-only string.
    ///
    /// # Errors
    ///
    /// [`KernelError::InvalidParameter`] when the tag is blank.
    pub fn new(value: impl Into<String>) -> Result<CostModelVersion, KernelError> {
        let value = value.into();
        if value.trim().is_empty() {
            return Err(KernelError::InvalidParameter {
                name: "version",
                reason: "cost model version must be a non-blank tag".to_string(),
            });
        }
        Ok(CostModelVersion(value))
    }

    /// The validated tag.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// KR cash-equity cost schedule.
///
/// * `commission_rate` — charged on **both** sides, fraction of notional.
/// * `tax_rate` — 증권거래세, **sell side only**, fraction of notional.
/// * `slippage_rate` — fraction of price, per **MARKET** fill side. A LIMIT leg
///   takes none. Used by [`KrCostModel::round_trip_pct`] only; the realized
///   functions treat it as already internalized in the fill price.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KrCostModel {
    version: CostModelVersion,
    effective_from: String,
    commission_rate: Rate,
    tax_rate: Rate,
    slippage_rate: Rate,
}

impl KrCostModel {
    /// Builds a schedule, refusing a negative rate, a blank version or an
    /// `effective_from` that is not ISO `YYYY-MM-DD`.
    ///
    /// # Errors
    ///
    /// [`KernelError::InvalidParameter`] for a negative rate,
    /// [`KernelError::Domain`] ([`DomainError::InvalidDate`]) for a malformed date.
    pub fn new(
        version: CostModelVersion,
        effective_from: impl Into<String>,
        commission_rate: Rate,
        tax_rate: Rate,
        slippage_rate: Rate,
    ) -> Result<KrCostModel, KernelError> {
        let effective_from = require_iso_date(effective_from.into())?;
        require_non_negative("commission_rate", commission_rate)?;
        require_non_negative("tax_rate", tax_rate)?;
        require_non_negative("slippage_rate", slippage_rate)?;
        Ok(KrCostModel {
            version,
            effective_from,
            commission_rate,
            tax_rate,
            slippage_rate,
        })
    }

    /// The 2026 KR schedule: commission `0.015%` both sides, 증권거래세 `0.20%`
    /// sell-side, slippage `5 bps` per MARKET side — field for field the Python
    /// `KrCostModel` defaults.
    ///
    /// # Errors
    ///
    /// Only if the compiled-in constants violate their own contract.
    pub fn default_2026() -> Result<KrCostModel, KernelError> {
        KrCostModel::new(
            CostModelVersion::new("KR-CASH-2026-01")?,
            "2026-01-01",
            Fixed::new(15, 5)?, // 0.015% of notional, both sides
            Fixed::new(2, 3)?,  // 0.20% 증권거래세, sell side only
            Fixed::new(5, 4)?,  // 5 bps per MARKET side
        )
    }

    /// Schedule generation tag.
    pub fn version(&self) -> &CostModelVersion {
        &self.version
    }

    /// First trading date this schedule applies to, ISO `YYYY-MM-DD`.
    pub fn effective_from(&self) -> &str {
        &self.effective_from
    }

    /// Commission as a fraction of notional, charged on both sides.
    pub fn commission_rate(&self) -> Rate {
        self.commission_rate
    }

    /// 증권거래세 as a fraction of notional, sell side only.
    pub fn tax_rate(&self) -> Rate {
        self.tax_rate
    }

    /// Slippage as a fraction of price, per MARKET fill side.
    pub fn slippage_rate(&self) -> Rate {
        self.slippage_rate
    }

    /// Widest scale among this schedule's rates. Realized costs come back at
    /// `price_scale + rate_scale()`, so a caller can size its ledger column
    /// before calling.
    pub fn rate_scale(&self) -> u8 {
        self.commission_rate
            .scale()
            .max(self.tax_rate.scale())
            .max(self.slippage_rate.scale())
    }

    /// Per-side MARKET slippage as a **percent** of price (statistic).
    ///
    /// # Errors
    ///
    /// [`KernelError::Overflow`] if the rate scale cannot be expanded.
    pub fn slippage_pct(&self) -> Result<f64, KernelError> {
        fraction_to_pct(
            i128::from(self.slippage_rate.raw()),
            self.slippage_rate.scale(),
        )
    }

    /// Round-trip cost as a **percent** of notional for one buy -> sell cycle:
    /// commission (both sides) + 증권거래세 (sell) + slippage on each MARKET leg.
    ///
    /// Pass `false` for a leg filled as LIMIT — it takes no slippage. This is the
    /// number to subtract from a gross percent move to get the net a real round
    /// trip would have captured; it is a first-order additive approximation, as
    /// in Python, and is not an order-path number.
    ///
    /// # Errors
    ///
    /// [`KernelError::Overflow`] if expanding the rates to a common scale leaves
    /// `i128`.
    pub fn round_trip_pct(
        &self,
        market_entry: bool,
        market_exit: bool,
    ) -> Result<f64, KernelError> {
        let scale = self.rate_scale();
        let commission = at_scale(self.commission_rate, scale)?
            .checked_mul(2)
            .ok_or(KernelError::Overflow)?;
        let tax = at_scale(self.tax_rate, scale)?;
        let slippage = at_scale(self.slippage_rate, scale)?
            .checked_mul(market_legs(market_entry, market_exit))
            .ok_or(KernelError::Overflow)?;
        let total = checked_sum(&[commission, tax, slippage])?;
        fraction_to_pct(total, scale)
    }

    fn cost_scale(&self, price_scale: u8) -> Result<u8, KernelError> {
        bounded_scale(price_scale, self.rate_scale())
    }
}

/// Realized KR costs for one long round trip, at a single shared [`Money`] scale.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KrRealizedCosts {
    /// Commission on the entry **and** exit notional.
    pub commission: Money,
    /// 증권거래세 on the exit notional.
    pub tax: Money,
}

/// Exact realized KR costs for one long round-trip leg.
///
/// `commission = rate * (entry_notional + exit_notional)`;
/// `tax = rate * exit_notional`. Both come back at scale
/// `entry.scale() + model.rate_scale()` with nothing rounded away. Slippage is
/// not charged here (it is inside the fill prices).
///
/// # Errors
///
/// [`KernelError::MixedScale`] when the two prices disagree on scale,
/// [`KernelError::InvalidParameter`] for a non-positive price or quantity,
/// [`KernelError::Domain`] ([`DomainError::InvalidScale`]) when the exact result
/// would need a scale above [`MAX_SCALE`], [`KernelError::Overflow`] when it
/// leaves `i64`.
pub fn realized_costs_kr(
    entry: Price,
    exit: Price,
    qty: i64,
    model: &KrCostModel,
) -> Result<KrRealizedCosts, KernelError> {
    let price_scale = require_round_trip_inputs(entry, exit, qty)?;
    let cost_scale = model.cost_scale(price_scale)?;
    let qty = i128::from(qty);

    let both_notional = notional(entry, exit, qty)?;
    let exit_notional = one_notional(exit, qty)?;

    Ok(KrRealizedCosts {
        commission: fee(
            model.commission_rate,
            both_notional,
            price_scale,
            cost_scale,
        )?,
        tax: fee(model.tax_rate, exit_notional, price_scale, cost_scale)?,
    })
}

/// Net realized P&L for one long KR round-trip leg:
/// `qty * (exit - entry) - commission - 증권거래세`, at the same scale as
/// [`realized_costs_kr`].
///
/// # Errors
///
/// As [`realized_costs_kr`].
pub fn realized_net_kr(
    entry: Price,
    exit: Price,
    qty: i64,
    model: &KrCostModel,
) -> Result<Money, KernelError> {
    let costs = realized_costs_kr(entry, exit, qty, model)?;
    let cost_scale = model.cost_scale(entry.scale())?;
    let gross = gross_at(entry, exit, qty, cost_scale)?;
    let net = checked_sum(&[
        gross,
        -i128::from(costs.commission.raw()),
        -i128::from(costs.tax.raw()),
    ])?;
    money(net, cost_scale)
}

/// US cash-equity cost schedule.
///
/// * `commission_rate` — both sides, fraction of notional.
/// * `sec_fee_rate` — SEC Section 31 fee, **sell side only**, fraction of notional.
/// * `taf_per_share` — FINRA TAF, sell side only, **money per share**, with
///   `taf_cap_per_trade` applied **per trade** (so a split exit pays more in
///   total than one block — call this once per fill, never on a summed quantity).
/// * `slippage_rate` — fraction of price, per MARKET fill side.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UsCostModel {
    version: CostModelVersion,
    effective_from: String,
    commission_rate: Rate,
    sec_fee_rate: Rate,
    taf_per_share: Money,
    taf_cap_per_trade: Money,
    slippage_rate: Rate,
}

impl UsCostModel {
    /// Builds a schedule, refusing a negative rate or fee, a blank version or an
    /// `effective_from` that is not ISO `YYYY-MM-DD`.
    ///
    /// # Errors
    ///
    /// As [`KrCostModel::new`].
    pub fn new(
        version: CostModelVersion,
        effective_from: impl Into<String>,
        commission_rate: Rate,
        sec_fee_rate: Rate,
        taf_per_share: Money,
        taf_cap_per_trade: Money,
        slippage_rate: Rate,
    ) -> Result<UsCostModel, KernelError> {
        let effective_from = require_iso_date(effective_from.into())?;
        require_non_negative("commission_rate", commission_rate)?;
        require_non_negative("sec_fee_rate", sec_fee_rate)?;
        require_non_negative("taf_per_share", taf_per_share)?;
        require_non_negative("taf_cap_per_trade", taf_cap_per_trade)?;
        require_non_negative("slippage_rate", slippage_rate)?;
        Ok(UsCostModel {
            version,
            effective_from,
            commission_rate,
            sec_fee_rate,
            taf_per_share,
            taf_cap_per_trade,
            slippage_rate,
        })
    }

    /// The 2026 US schedule: commission `0.25%` both sides, SEC fee `0.00206%`
    /// sell-side (effective 2026-04-04), TAF `$0.000195`/share capped at `$9.79`
    /// per trade, slippage `5 bps` per MARKET side — field for field the Python
    /// `UsCostModel` defaults.
    ///
    /// # Errors
    ///
    /// Only if the compiled-in constants violate their own contract.
    pub fn default_2026() -> Result<UsCostModel, KernelError> {
        UsCostModel::new(
            CostModelVersion::new("US-CASH-2026-04")?,
            "2026-04-04",
            Fixed::new(25, 4)?,  // 0.25% of notional, both sides
            Fixed::new(206, 7)?, // 0.00206% of notional, sell side only
            Fixed::new(195, 6)?, // $0.000195 per share, sell side only
            Fixed::new(979, 2)?, // $9.79 cap, per trade
            Fixed::new(5, 4)?,   // 5 bps per MARKET side
        )
    }

    /// Schedule generation tag.
    pub fn version(&self) -> &CostModelVersion {
        &self.version
    }

    /// First trading date this schedule applies to, ISO `YYYY-MM-DD`.
    pub fn effective_from(&self) -> &str {
        &self.effective_from
    }

    /// Commission as a fraction of notional, charged on both sides.
    pub fn commission_rate(&self) -> Rate {
        self.commission_rate
    }

    /// SEC Section 31 fee as a fraction of notional, sell side only.
    pub fn sec_fee_rate(&self) -> Rate {
        self.sec_fee_rate
    }

    /// FINRA TAF per share, sell side only.
    pub fn taf_per_share(&self) -> Money {
        self.taf_per_share
    }

    /// FINRA TAF cap, applied per trade.
    pub fn taf_cap_per_trade(&self) -> Money {
        self.taf_cap_per_trade
    }

    /// Slippage as a fraction of price, per MARKET fill side.
    pub fn slippage_rate(&self) -> Rate {
        self.slippage_rate
    }

    /// Widest scale among this schedule's rates (the per-share TAF is money, not
    /// a rate, and widens the result scale separately).
    pub fn rate_scale(&self) -> u8 {
        self.commission_rate
            .scale()
            .max(self.sec_fee_rate.scale())
            .max(self.slippage_rate.scale())
    }

    /// Per-side MARKET slippage as a **percent** of price (statistic).
    ///
    /// # Errors
    ///
    /// [`KernelError::Overflow`] if the rate scale cannot be expanded.
    pub fn slippage_pct(&self) -> Result<f64, KernelError> {
        fraction_to_pct(
            i128::from(self.slippage_rate.raw()),
            self.slippage_rate.scale(),
        )
    }

    /// Round-trip cost as a **percent** of notional at `price`: commission (both
    /// sides) + SEC fee (sell) + TAF (sell, per-share, hence the `price`) +
    /// slippage on each MARKET leg.
    ///
    /// The TAF **cap is ignored here**, exactly as in Python: the cap only ever
    /// lowers the cost, so leaving it out keeps a screening verdict conservative.
    /// [`realized_costs_us`] applies it.
    ///
    /// The Python defaults for this call are `market_entry=False`,
    /// `market_exit=True` (the US design enters on LIMIT); Rust has no default
    /// arguments, so the caller states both legs.
    ///
    /// # Errors
    ///
    /// [`KernelError::InvalidParameter`] when `price <= 0`,
    /// [`KernelError::Overflow`] on scale expansion.
    pub fn round_trip_pct(
        &self,
        price: Price,
        market_entry: bool,
        market_exit: bool,
    ) -> Result<f64, KernelError> {
        require_positive_price("price", price)?;
        let scale = self.rate_scale();
        let commission = at_scale(self.commission_rate, scale)?
            .checked_mul(2)
            .ok_or(KernelError::Overflow)?;
        let sec_fee = at_scale(self.sec_fee_rate, scale)?;
        let slippage = at_scale(self.slippage_rate, scale)?
            .checked_mul(market_legs(market_entry, market_exit))
            .ok_or(KernelError::Overflow)?;
        let notional_pct = fraction_to_pct(checked_sum(&[commission, sec_fee, slippage])?, scale)?;

        // taf_pct = taf_per_share / price * 100, as one correctly-rounded
        // division so the per-share fee does not pick up a second rounding.
        let numerator = i128::from(self.taf_per_share.raw())
            .checked_mul(pow10_i128(price.scale())?)
            .and_then(|v| v.checked_mul(100))
            .ok_or(KernelError::Overflow)?;
        let denominator = i128::from(price.raw())
            .checked_mul(pow10_i128(self.taf_per_share.scale())?)
            .ok_or(KernelError::Overflow)?;
        let taf_pct = numerator as f64 / denominator as f64;

        let total = notional_pct + taf_pct;
        if !total.is_finite() {
            return Err(KernelError::NonFinite("round_trip_pct"));
        }
        Ok(total)
    }

    fn cost_scale(&self, price_scale: u8) -> Result<u8, KernelError> {
        let scale = bounded_scale(price_scale, self.rate_scale())?
            .max(self.taf_per_share.scale())
            .max(self.taf_cap_per_trade.scale());
        if scale > MAX_SCALE {
            return Err(DomainError::InvalidScale.into());
        }
        Ok(scale)
    }

    /// `min(qty * taf_per_share, taf_cap_per_trade)`, compared at the wider of
    /// the two scales so the cap is never clipped by a rescale.
    fn taf(&self, qty: i128, cost_scale: u8) -> Result<i128, KernelError> {
        let taf_scale = self
            .taf_per_share
            .scale()
            .max(self.taf_cap_per_trade.scale());
        let per_share = at_scale(self.taf_per_share, taf_scale)?;
        let cap = at_scale(self.taf_cap_per_trade, taf_scale)?;
        let uncapped = qty.checked_mul(per_share).ok_or(KernelError::Overflow)?;
        rescale(uncapped.min(cap), taf_scale, cost_scale)
    }
}

/// Realized US costs for one long round trip, at a single shared [`Money`] scale.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UsRealizedCosts {
    /// Commission on the entry **and** exit notional.
    pub commission: Money,
    /// SEC Section 31 fee on the exit notional.
    pub sec_fee: Money,
    /// FINRA TAF on the exit quantity, capped per trade.
    pub taf: Money,
}

/// Exact realized US costs for one long round-trip leg.
///
/// `commission = rate * (entry_notional + exit_notional)`;
/// `sec_fee = rate * exit_notional`;
/// `taf = min(qty * per_share, cap)` — sell side only, cap **per trade**.
///
/// Commission and the SEC fee are linear in notional, so splitting an exit and
/// summing the legs gives the same total; the TAF cap is not, so a split exit
/// pays at least as much. Call this once per actual fill.
///
/// # Errors
///
/// As [`realized_costs_kr`].
pub fn realized_costs_us(
    entry: Price,
    exit: Price,
    qty: i64,
    model: &UsCostModel,
) -> Result<UsRealizedCosts, KernelError> {
    let price_scale = require_round_trip_inputs(entry, exit, qty)?;
    let cost_scale = model.cost_scale(price_scale)?;
    let qty = i128::from(qty);

    let both_notional = notional(entry, exit, qty)?;
    let exit_notional = one_notional(exit, qty)?;

    Ok(UsRealizedCosts {
        commission: fee(
            model.commission_rate,
            both_notional,
            price_scale,
            cost_scale,
        )?,
        sec_fee: fee(model.sec_fee_rate, exit_notional, price_scale, cost_scale)?,
        taf: money(model.taf(qty, cost_scale)?, cost_scale)?,
    })
}

/// Net realized P&L for one long US round-trip leg:
/// `qty * (exit - entry) - commission - sec_fee - taf`, in USD at the scale of
/// [`realized_costs_us`]. FX is not an axis here.
///
/// # Errors
///
/// As [`realized_costs_us`].
pub fn realized_net_us(
    entry: Price,
    exit: Price,
    qty: i64,
    model: &UsCostModel,
) -> Result<Money, KernelError> {
    let costs = realized_costs_us(entry, exit, qty, model)?;
    let cost_scale = model.cost_scale(entry.scale())?;
    let gross = gross_at(entry, exit, qty, cost_scale)?;
    let net = checked_sum(&[
        gross,
        -i128::from(costs.commission.raw()),
        -i128::from(costs.sec_fee.raw()),
        -i128::from(costs.taf.raw()),
    ])?;
    money(net, cost_scale)
}

/// One-side BUY cost in USD: commission only (the SEC fee and TAF are sell-side).
///
/// # Errors
///
/// As [`realized_costs_us`].
pub fn buy_cost_us(price: Price, qty: i64, model: &UsCostModel) -> Result<Money, KernelError> {
    require_positive_price("price", price)?;
    require_positive_qty(qty)?;
    let cost_scale = model.cost_scale(price.scale())?;
    let notional = one_notional(price, i128::from(qty))?;
    fee(model.commission_rate, notional, price.scale(), cost_scale)
}

/// One-side SELL cost in USD: commission + SEC fee + TAF.
///
/// The TAF cap is per trade, so this must be called once per sell fill — never on
/// a summed quantity (same contract as [`realized_costs_us`]).
///
/// # Errors
///
/// As [`realized_costs_us`].
pub fn sell_cost_us(price: Price, qty: i64, model: &UsCostModel) -> Result<Money, KernelError> {
    require_positive_price("price", price)?;
    require_positive_qty(qty)?;
    let cost_scale = model.cost_scale(price.scale())?;
    let notional = one_notional(price, i128::from(qty))?;
    let total = checked_sum(&[
        i128::from(fee(model.commission_rate, notional, price.scale(), cost_scale)?.raw()),
        i128::from(fee(model.sec_fee_rate, notional, price.scale(), cost_scale)?.raw()),
        model.taf(i128::from(qty), cost_scale)?,
    ])?;
    money(total, cost_scale)
}

// --- shared arithmetic -----------------------------------------------------

/// `rate * notional`, exact, re-expressed at `cost_scale`.
fn fee(
    rate: Rate,
    notional_raw: i128,
    price_scale: u8,
    cost_scale: u8,
) -> Result<Money, KernelError> {
    let product = notional_raw
        .checked_mul(i128::from(rate.raw()))
        .ok_or(KernelError::Overflow)?;
    let from_scale = price_scale
        .checked_add(rate.scale())
        .ok_or(KernelError::Overflow)?;
    money(rescale(product, from_scale, cost_scale)?, cost_scale)
}

/// `(entry + exit) * qty` in raw price units.
fn notional(entry: Price, exit: Price, qty: i128) -> Result<i128, KernelError> {
    i128::from(entry.raw())
        .checked_add(i128::from(exit.raw()))
        .and_then(|sum| sum.checked_mul(qty))
        .ok_or(KernelError::Overflow)
}

/// `price * qty` in raw price units.
fn one_notional(price: Price, qty: i128) -> Result<i128, KernelError> {
    i128::from(price.raw())
        .checked_mul(qty)
        .ok_or(KernelError::Overflow)
}

/// `qty * (exit - entry)`, re-expressed at `cost_scale`.
fn gross_at(entry: Price, exit: Price, qty: i64, cost_scale: u8) -> Result<i128, KernelError> {
    let delta = i128::from(exit.raw())
        .checked_sub(i128::from(entry.raw()))
        .ok_or(KernelError::Overflow)?;
    let gross = delta
        .checked_mul(i128::from(qty))
        .ok_or(KernelError::Overflow)?;
    rescale(gross, entry.scale(), cost_scale)
}

/// Re-expresses `value` from `from_scale` at the wider `to_scale`.
///
/// Widening only: a narrower target would have to drop digits, and this module
/// never rounds a realized cost.
fn rescale(value: i128, from_scale: u8, to_scale: u8) -> Result<i128, KernelError> {
    let Some(headroom) = to_scale.checked_sub(from_scale) else {
        return Err(DomainError::LossyRescale.into());
    };
    value
        .checked_mul(pow10_i128(headroom)?)
        .ok_or(KernelError::Overflow)
}

/// A [`Fixed`]'s raw value re-expressed at `to_scale`.
fn at_scale(value: Fixed, to_scale: u8) -> Result<i128, KernelError> {
    rescale(i128::from(value.raw()), value.scale(), to_scale)
}

/// Fraction (at `scale`) -> percent, as the `f64` statistic it is.
fn fraction_to_pct(raw: i128, scale: u8) -> Result<f64, KernelError> {
    let numerator = raw.checked_mul(100).ok_or(KernelError::Overflow)?;
    let pct = numerator as f64 / pow10_i128(scale)? as f64;
    if !pct.is_finite() {
        return Err(KernelError::NonFinite("pct"));
    }
    Ok(pct)
}

fn checked_sum(terms: &[i128]) -> Result<i128, KernelError> {
    let mut total: i128 = 0;
    for term in terms {
        total = total.checked_add(*term).ok_or(KernelError::Overflow)?;
    }
    Ok(total)
}

fn market_legs(market_entry: bool, market_exit: bool) -> i128 {
    i128::from(u8::from(market_entry) + u8::from(market_exit))
}

fn money(raw: i128, scale: u8) -> Result<Money, KernelError> {
    let raw = i64::try_from(raw).map_err(|_| KernelError::Overflow)?;
    Ok(Fixed::new(raw, scale)?)
}

/// `price_scale + rate_scale`, refused when the exact result would need a scale
/// outside the [`Fixed`] contract. Truncating instead would silently round a
/// realized fee.
fn bounded_scale(price_scale: u8, rate_scale: u8) -> Result<u8, KernelError> {
    let scale = price_scale
        .checked_add(rate_scale)
        .ok_or(KernelError::Overflow)?;
    if scale > MAX_SCALE {
        return Err(DomainError::InvalidScale.into());
    }
    Ok(scale)
}

fn pow10_i128(exp: u8) -> Result<i128, KernelError> {
    10_i128
        .checked_pow(u32::from(exp))
        .ok_or(KernelError::Overflow)
}

/// Shared entry checks for a round-trip leg; returns the one price scale.
fn require_round_trip_inputs(entry: Price, exit: Price, qty: i64) -> Result<u8, KernelError> {
    if entry.scale() != exit.scale() {
        return Err(KernelError::MixedScale {
            left: entry.scale(),
            right: exit.scale(),
        });
    }
    require_positive_price("entry", entry)?;
    require_positive_price("exit", exit)?;
    require_positive_qty(qty)?;
    Ok(entry.scale())
}

fn require_positive_price(name: &'static str, price: Price) -> Result<(), KernelError> {
    if price.raw() <= 0 {
        return Err(KernelError::InvalidParameter {
            name,
            reason: format!("must be > 0, got raw {}", price.raw()),
        });
    }
    Ok(())
}

fn require_positive_qty(qty: i64) -> Result<(), KernelError> {
    if qty <= 0 {
        return Err(KernelError::InvalidParameter {
            name: "qty",
            reason: format!("must be >= 1, got {qty}"),
        });
    }
    Ok(())
}

fn require_non_negative(name: &'static str, value: Fixed) -> Result<(), KernelError> {
    if value.raw() < 0 {
        return Err(KernelError::InvalidParameter {
            name,
            reason: format!("must be >= 0, got raw {}", value.raw()),
        });
    }
    Ok(())
}

/// ISO `YYYY-MM-DD` shape check. Calendar validity belongs to the trading-day
/// calendar, not to a fee schedule stamp (same rule as the lake partition path
/// in `stock-domain`, whose checker is private to that crate).
fn require_iso_date(value: String) -> Result<String, KernelError> {
    let bytes = value.as_bytes();
    let shaped = bytes.len() == 10
        && bytes.iter().enumerate().all(|(index, byte)| match index {
            4 | 7 => *byte == b'-',
            _ => byte.is_ascii_digit(),
        });
    if !shaped {
        return Err(DomainError::InvalidDate.into());
    }
    Ok(value)
}
