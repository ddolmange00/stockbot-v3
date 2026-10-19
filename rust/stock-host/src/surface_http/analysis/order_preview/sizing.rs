//! T2.6 (owner decision 2026-10-18 #8, `plan/impl/DESK-1018.md` §4.1 C1 `sizing`): a person's
//! order quantity from a percentage or an amount, computed here on the server — the desk sends
//! the percentage and draws what comes back, never a quantity of its own. The order preview and
//! the order door (`surface_http::command`) call the same functions.
//!
//! * `BUY`: the capacity is the account's orderable cash at a stated instant ([`super::capacity`]);
//!   the quantity is the most whole shares whose cost — price × shares plus the account's own fee
//!   of one fill (`FeeSchedule::fill_fee`) — fits the budget (`capacity × pct`, or the amount).
//! * `SELL`: the capacity is the sellable quantity; the quantity is `⌊capacity × pct⌋` whole
//!   shares, or the most whole shares the amount is worth at the price (`⌊amount / price⌋`).
//! * `RISK_R` (the preview's only — the order door never forms it, `super::basis_of` refuses it
//!   there): a `BUY`'s most whole shares whose loss at the stop line ([`loss_at_stop`]: the
//!   distance × the shares plus the entry fee at the limit and the exit fee and tax at the stop,
//!   the account's own schedule — lead decision ① 2026-10-18) is at most `R × 1R`; 1R is the
//!   account's NAV times the package's rate (`super::read` reads both, `plan::risk_rate_ppm`). A
//!   `SELL` is [`DESK_RISK_R_BUY_ONLY`], a stop not below the limit [`STOP_NOT_BELOW_PRICE`], no
//!   fee schedule [`FEE_REFUSED`] (a loss without its fees is not stated).
//! * An add (owner answer 2026-10-18 evening ③): the preview's `risk` block states the whole
//!   lot's loss at the lot's stop after the add ([`lot_loss_at_stop`] — the held shares at their
//!   exact cost and the entry fee still on them, the add at its limit with its fee, every share's
//!   exit fee at the stop), signed. `RISK_R` still sizes on the order's own [`loss_at_stop`].
//!
//! Always rounded down to whole shares (`QTY_SCALE = 0`), never up. An amount is not cut to the
//! capacity: the order goes as asked and the preflight refuses what the account cannot pay or
//! sell (the preview states the caps beside it, `limits_applied`). A basis that cannot be stated
//! is a registered cause, never a zero: [`PRICE_REQUIRED`], [`QTY_ZERO_AT_BASIS`] (with the
//! one-share amount), and the capacity's own ([`CASH_UNKNOWN`] · [`CASH_STALE`] ·
//! [`SELLABLE_UNKNOWN`]).
//!
//! [`deviation`] is how far a limit stands from the best quote on the side that fills at once
//! (a `BUY` against the best ask, a `SELL` against the best bid) — the window's fat-finger check
//! (DESK-1018 §1.1, IBKR's precautionary settings), and the order door's (it recomputes it at
//! acceptance, `surface_http::command`): only a limit that crosses the quote by the threshold
//! needs the confirmation; one resting far from the market on its own side does not (lead T2.6
//! follow-up item 3).

use std::cmp::Ordering;

use stock_domain::market::MarketId;
use stock_domain::numeric::Fixed;
use stock_position::Side;

use crate::surface_http::runtime::read::fixed;

/// No price: a `BUY` cannot be sized on cash (or a `SELL` on an amount) without one.
pub const PRICE_REQUIRED: &str = "PRICE_REQUIRED";
/// The basis buys or sells no whole share (the one-share amount is stated).
pub const QTY_ZERO_AT_BASIS: &str = "QTY_ZERO_AT_BASIS";
/// The account's orderable cash cannot be read.
pub const CASH_UNKNOWN: &str = "CASH_UNKNOWN";
/// The account's orderable cash is past its validity (the execd's own, or its status file's).
pub const CASH_STALE: &str = "CASH_STALE";
/// The sellable quantity cannot be read, or the broker's is past its validity.
pub const SELLABLE_UNKNOWN: &str = "SELLABLE_UNKNOWN";
/// `RISK_R`: a `BUY` asked in R has no stop line (`stop_line`) — no distance to size on.
pub const NO_STOP_LINE: &str = "NO_STOP_LINE";
/// `RISK_R`: the stop line is not below the limit — no loss per share to size on.
pub const STOP_NOT_BELOW_PRICE: &str = "STOP_NOT_BELOW_PRICE";
/// `RISK_R`: the account's NAV (the runner's capital base) cannot be read — no 1R.
pub const NAV_UNKNOWN: &str = "NAV_UNKNOWN";
/// `RISK_R`: the runner's NAV of the account was published longer ago than the runner display's
/// rule (`runtime::display::PUBLICATION_STALE_AFTER_NS`) — no current 1R to size on (lead
/// decision ② 2026-10-18).
pub const NAV_STALE: &str = "NAV_STALE";
/// `RISK_R` is a `BUY`'s basis: a sell is asked in shares, an amount or a share of the sellable.
pub const DESK_RISK_R_BUY_ONLY: &str = "DESK_RISK_R_BUY_ONLY";
/// The account's fee schedule does not price the fills: a loss at the stop is not stated
/// without its fees.
pub const FEE_REFUSED: &str = "FEE_REFUSED";

/// The ticks of the percentage slider the desk draws (`steps`), basis points (Toss PC's
/// 10 · 25 · 50 · 100 %, DESK-1018 §1.1).
pub const STEPS_BP: [u32; 4] = [1_000, 2_500, 5_000, 10_000];

/// `[U]` (DESK-1018 §6.1, initial): a limit this many basis points or more from the best quote
/// on the filling side asks the window's second confirmation (`needs_confirm`). An initial value
/// with no measured basis; a package key once the `HUMAN_MANUAL` package declares one.
pub const DEVIATION_CONFIRM_BP: u32 = 300;
/// `[U]` (DESK-1018 §6.1, initial): the same in exchange ticks.
pub const DEVIATION_CONFIRM_TICKS: u32 = 10;

/// Tick counts stop here (a limit this far from the quote is past every threshold anyway).
pub const TICKS_COUNTED: u32 = 100_000;

/// How the quantity is asked (`qty_basis`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Basis {
    /// Whole shares, as stated (`qty`).
    Shares(i64),
    /// An amount in the account's currency (`amount`).
    Amount(Fixed),
    /// A share of the capacity, basis points 1..=10 000 (`pct_bp`): of the orderable cash for a
    /// `BUY`, of the sellable quantity for a `SELL`.
    CashPct(u32),
    /// A multiple of the account's 1R at the stop line (`r_bp`, 1R = 10 000) — the preview's
    /// only (module doc).
    RiskR {
        /// The multiple, 1R = 10 000.
        r_bp: u32,
        /// 1R in the account's currency: NAV × the package's rate.
        unit: Fixed,
        /// The stop line the loss is counted at.
        stop: Fixed,
    },
}

impl Basis {
    /// The contract's word (`qty_basis`).
    pub const fn code(self) -> &'static str {
        match self {
            Basis::Shares(_) => "SHARES",
            Basis::Amount(_) => "AMOUNT",
            Basis::CashPct(_) => "CASH_PCT",
            Basis::RiskR { .. } => "RISK_R",
        }
    }
}

/// What the account can spend or sell, and when that was stated.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Capacity {
    /// Cash (`BUY`, at the account's money scale) or shares (`SELL`).
    pub amount: Fixed,
    /// `KRW` · `USD` for cash; `SHARES` for a sellable quantity.
    pub unit: &'static str,
    /// Where it was read ([`super::capacity`]'s sources).
    pub source: &'static str,
    /// The instant it was stated, RFC 3339 (the source's own, else the read's).
    pub as_of: Option<String>,
}

impl Capacity {
    /// The contract's cell (`sizing.capacity`).
    pub fn cell(&self) -> serde_json::Value {
        serde_json::json!({
            "amount": fixed(self.amount),
            "unit": self.unit,
            "source": self.source,
            "as_of": self.as_of,
        })
    }
}

/// One sized quantity.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SizedQty {
    /// Whole shares, at least one.
    pub qty: i64,
    /// `price × qty` (`None` without a price).
    pub notional: Option<Fixed>,
    /// The account's fee of one fill (`None` without a price or a fee schedule).
    pub fee: Option<Fixed>,
    /// `BUY`: `notional + fee`; `None` for a `SELL` or without a price.
    pub cash_needed: Option<Fixed>,
    /// The share of the capacity the quantity takes, basis points, rounded down (at most the
    /// asked share, because the quantity is rounded down); `None` without a capacity.
    pub pct_bp_effective: Option<u32>,
}

/// Why a quantity cannot be stated: a registered cause and the sentence.
pub type Refusal = (&'static str, String);

/// The account's fee (and tax) of one fill: `side`, `price`, `qty` (≥ 1) whole shares — its own
/// schedule (`FeeSchedule::fill_fee`), the one the door and the preview both size with.
pub type FeeOf<'a> = &'a dyn Fn(Side, Fixed, i64) -> Result<Fixed, String>;

/// `a` and `b` at the finer of their scales.
fn aligned(a: Fixed, b: Fixed) -> Result<(i128, i128), String> {
    let scale = a.scale().max(b.scale());
    let a = a.normalize_to(scale).map_err(|error| error.to_string())?;
    let b = b.normalize_to(scale).map_err(|error| error.to_string())?;
    Ok((i128::from(a.raw()), i128::from(b.raw())))
}

/// `a + b` at the finer scale.
pub(super) fn add(a: Fixed, b: Fixed) -> Result<Fixed, String> {
    let scale = a.scale().max(b.scale());
    let (a, b) = aligned(a, b)?;
    let raw = i64::try_from(a + b).map_err(|_| "amount out of range".to_string())?;
    Fixed::new(raw, scale).map_err(|error| error.to_string())
}

/// `price × qty` at the price's scale.
pub(super) fn times(price: Fixed, qty: i64) -> Result<Fixed, String> {
    let raw = i128::from(price.raw()) * i128::from(qty);
    let raw = i64::try_from(raw).map_err(|_| "notional out of range".to_string())?;
    Fixed::new(raw, price.scale()).map_err(|error| error.to_string())
}

/// `capacity × bp / 10 000`, rounded down at the capacity's scale.
fn share_of(capacity: Fixed, bp: u32) -> Result<Fixed, String> {
    let raw = i128::from(capacity.raw()) * i128::from(bp) / 10_000;
    let raw = i64::try_from(raw).map_err(|_| "amount out of range".to_string())?;
    Fixed::new(raw, capacity.scale()).map_err(|error| error.to_string())
}

/// The whole shares of `amount` (any scale), rounded down.
fn whole(amount: Fixed) -> i64 {
    let unit = 10_i128.pow(u32::from(amount.scale()));
    i64::try_from(i128::from(amount.raw()).div_euclid(unit)).unwrap_or(0)
}

/// What `qty` shares at `price` cost a buyer: `price × qty` plus the entry fee.
fn cost(price: Fixed, qty: i64, fee: FeeOf<'_>) -> Result<Fixed, String> {
    add(times(price, qty)?, fee(Side::Buy, price, qty)?)
}

/// The most whole shares in `0..=hi` whose `spent(q)` fits `budget` (`spent` rises with the
/// shares and `spent(0)` is nothing): a binary search.
fn most_within(
    hi: i64,
    budget: Fixed,
    spent: &dyn Fn(i64) -> Result<Fixed, String>,
) -> Result<i64, String> {
    let (mut lo, mut hi) = (0_i64, hi.max(0));
    // Invariant: spent(lo) <= budget; the answer lies in [lo, hi].
    while lo < hi {
        let mid = lo + (hi - lo + 1) / 2;
        let (used, limit) = aligned(spent(mid)?, budget)?;
        if used.cmp(&limit) == Ordering::Greater {
            hi = mid - 1;
        } else {
            lo = mid;
        }
    }
    Ok(lo)
}

/// The most whole shares at `price` whose cost fits `budget`: over `0..=⌊budget / price⌋`.
fn most_shares(price: Fixed, budget: Fixed, fee: FeeOf<'_>) -> Result<i64, String> {
    if price.raw() <= 0 {
        return Err("the price is not positive".to_string());
    }
    let (budget_raw, price_raw) = aligned(budget, price)?;
    if budget_raw <= 0 {
        return Ok(0);
    }
    let hi = i64::try_from(budget_raw / price_raw).map_err(|_| "too many shares".to_string())?;
    most_within(hi, budget, &|qty| cost(price, qty, fee))
}

/// `price − stop` at the finer scale when the stop is below the price; `None` when it is not.
///
/// # Errors
///
/// Prices of no common scale.
pub fn stop_distance(price: Fixed, stop: Fixed) -> Result<Option<Fixed>, String> {
    let scale = price.scale().max(stop.scale());
    let (p, s) = aligned(price, stop)?;
    if p <= s {
        return Ok(None);
    }
    let raw = i64::try_from(p - s).map_err(|_| "distance out of range".to_string())?;
    Fixed::new(raw, scale)
        .map(Some)
        .map_err(|error| error.to_string())
}

/// 1R in money: `nav × rate_ppm / 10⁶`, rounded down at the NAV's scale.
///
/// # Errors
///
/// An amount out of range.
pub fn risk_unit(nav: Fixed, rate_ppm: i64) -> Result<Fixed, String> {
    let raw = i128::from(nav.raw()) * i128::from(rate_ppm) / 1_000_000;
    let raw = i64::try_from(raw).map_err(|_| "amount out of range".to_string())?;
    Fixed::new(raw, nav.scale()).map_err(|error| error.to_string())
}

/// `unit × r_bp / 10 000` (the loss an R multiple allows), rounded down at the unit's scale.
///
/// # Errors
///
/// An amount out of range.
pub fn r_share(unit: Fixed, r_bp: u32) -> Result<Fixed, String> {
    share_of(unit, r_bp)
}

/// The loss of `qty` (≥ 1) shares bought at `price` and sold at `stop` — the one definition the
/// preview's risk block and `RISK_R` share (lead decision ① 2026-10-18): `qty × (price − stop)`
/// plus the entry fee at `price` and the exit fee (and tax) at `stop`, the account's own
/// schedule. With it, the parts: `(loss, entry_fee, exit_fee)`.
///
/// # Errors
///
/// A stop not below the price, a fee the schedule refuses, an amount out of range.
pub fn loss_at_stop(
    price: Fixed,
    stop: Fixed,
    qty: i64,
    fee: FeeOf<'_>,
) -> Result<(Fixed, Fixed, Fixed), String> {
    let distance =
        stop_distance(price, stop)?.ok_or_else(|| "the stop is not below the price".to_string())?;
    let entry = fee(Side::Buy, price, qty)?;
    let exit = fee(Side::Sell, stop, qty)?;
    Ok((add(add(times(distance, qty)?, entry)?, exit)?, entry, exit))
}

/// `a − b` at the finer scale, signed.
pub(super) fn sub(a: Fixed, b: Fixed) -> Result<Fixed, String> {
    let scale = a.scale().max(b.scale());
    let (a, b) = aligned(a, b)?;
    let raw = i64::try_from(a - b).map_err(|_| "amount out of range".to_string())?;
    Fixed::new(raw, scale).map_err(|error| error.to_string())
}

/// A lot's loss at its stop after an add ([`lot_loss_at_stop`]), with its parts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LotLoss {
    /// Signed: what the whole lot loses when every share goes at the stop — positive a loss,
    /// negative a gain the stop has locked in (the stop above the lot's break-even).
    pub loss: Fixed,
    /// Every entry fee inside it: the held shares' (still on them) and the add's at its limit.
    pub entry_fee: Fixed,
    /// The add's entry fee at its limit.
    pub add_entry_fee: Fixed,
    /// The exit fee and tax of every share at the stop, one fill.
    pub exit_fee: Fixed,
    /// The shares after the add.
    pub qty_after: i64,
}

/// The loss of a lot holding `held_qty` shares at the exact cost `held_cost` (fees out) with
/// `held_entry_fee` still on them, after an add of `add_qty` (≥ 1) shares at `price`, when every
/// share goes at `stop` (owner answer 2026-10-18 evening ③, an add's "손절 나갔을 때"):
/// `held_cost + held_entry_fee + price × add_qty + entry fee(price, add_qty) + exit fee and
/// tax(stop, every share) − stop × every share`, the account's own schedule. Signed: a stop
/// above the lot's break-even is a negative loss (a gain locked in), never refused — and the
/// add's own limit may sit anywhere against the stop. With nothing held it is [`loss_at_stop`].
///
/// # Errors
///
/// A fee the schedule refuses, an amount out of range.
pub fn lot_loss_at_stop(
    held_qty: i64,
    held_cost: Fixed,
    held_entry_fee: Fixed,
    price: Fixed,
    stop: Fixed,
    add_qty: i64,
    fee: FeeOf<'_>,
) -> Result<LotLoss, String> {
    let qty_after = held_qty
        .checked_add(add_qty)
        .ok_or_else(|| "shares out of range".to_string())?;
    let add_entry_fee = fee(Side::Buy, price, add_qty)?;
    let exit_fee = fee(Side::Sell, stop, qty_after)?;
    let held = add(held_cost, held_entry_fee)?;
    let added = add(times(price, add_qty)?, add_entry_fee)?;
    let paid = add(add(held, added)?, exit_fee)?;
    Ok(LotLoss {
        loss: sub(paid, times(stop, qty_after)?)?,
        entry_fee: add(held_entry_fee, add_entry_fee)?,
        add_entry_fee,
        exit_fee,
        qty_after,
    })
}

/// `part / whole` in basis points, rounded down; `None` for a whole not positive.
pub fn bp_of(part: Fixed, whole: Fixed) -> Option<i64> {
    let (part, whole) = aligned(part, whole).ok()?;
    (whole > 0)
        .then(|| i64::try_from(part * 10_000 / whole).ok())
        .flatten()
}

/// A schedule of no fee, for an account whose fee schedule this build does not carry.
fn no_fee(_: Side, _: Fixed, _: i64) -> Result<Fixed, String> {
    Fixed::new(0, 0).map_err(|error| error.to_string())
}

/// What one share is (`min_amount`): a `BUY`'s cash for one share (the price and its fee), a
/// `SELL`'s notional of one share.
pub fn one_share(side: Side, price: Fixed, fee: Option<FeeOf<'_>>) -> Option<Fixed> {
    match (side, fee) {
        (Side::Buy, Some(fee)) => cost(price, 1, fee).ok(),
        _ => Some(price),
    }
}

/// The quantity `basis` asks of `side` at `price` on `capacity` (module doc).
///
/// # Errors
///
/// A registered cause ([`Refusal`]).
pub fn size(
    side: Side,
    basis: Basis,
    price: Option<Fixed>,
    capacity: Option<&Capacity>,
    fee: Option<FeeOf<'_>>,
) -> Result<SizedQty, Refusal> {
    let fee_or_none: FeeOf<'_> = fee.unwrap_or(&no_fee);
    let qty = match (basis, side) {
        (Basis::Shares(qty), _) => qty,
        (Basis::Amount(amount), Side::Buy) => {
            let price = price.ok_or((
                PRICE_REQUIRED,
                "금액으로 수량을 정하려면 지정가가 있어야 함".to_string(),
            ))?;
            most_shares(price, amount, fee_or_none).map_err(|why| (PRICE_REQUIRED, why))?
        }
        (Basis::Amount(amount), Side::Sell) => {
            let price = price.filter(|p| p.raw() > 0).ok_or((
                PRICE_REQUIRED,
                "금액으로 매도 수량을 정하려면 지정가가 있어야 함".to_string(),
            ))?;
            let (amount_raw, price_raw) =
                aligned(amount, price).map_err(|why| (PRICE_REQUIRED, why))?;
            i64::try_from(amount_raw / price_raw).unwrap_or(i64::MAX)
        }
        (Basis::CashPct(bp), Side::Buy) => {
            let capacity = capacity.ok_or((
                CASH_UNKNOWN,
                "주문 가능 현금을 읽지 못함 — 비율로 수량을 정할 수 없음".to_string(),
            ))?;
            let price = price.ok_or((
                PRICE_REQUIRED,
                "현금 비율로 수량을 정하려면 지정가가 있어야 함".to_string(),
            ))?;
            let budget = share_of(capacity.amount, bp).map_err(|why| (CASH_UNKNOWN, why))?;
            most_shares(price, budget, fee_or_none).map_err(|why| (PRICE_REQUIRED, why))?
        }
        (Basis::CashPct(bp), Side::Sell) => {
            let capacity = capacity.ok_or((
                SELLABLE_UNKNOWN,
                "매도 가능 수량을 읽지 못함 — 비율로 수량을 정할 수 없음".to_string(),
            ))?;
            whole(share_of(capacity.amount, bp).map_err(|why| (SELLABLE_UNKNOWN, why))?)
        }
        (Basis::RiskR { r_bp, unit, stop }, Side::Buy) => {
            let price = price.ok_or((
                PRICE_REQUIRED,
                "R 기준으로 수량을 정하려면 지정가가 있어야 함".to_string(),
            ))?;
            let distance = stop_distance(price, stop)
                .map_err(|why| (PRICE_REQUIRED, why))?
                .ok_or_else(|| {
                    (
                        STOP_NOT_BELOW_PRICE,
                        format!(
                            "손절선 {}이 지정가 {} 아래가 아님 — 1주당 손실이 없어 R 로 수량을 정하지 않음",
                            fixed(stop),
                            fixed(price)
                        ),
                    )
                })?;
            // The loss counts its fees (lead decision ①): no schedule, no stated loss.
            let fee = fee.ok_or_else(|| {
                (
                    FEE_REFUSED,
                    "이 계좌의 수수료 표가 없어 손절까지 손실(수수료 · 세금 포함)을 셀 수 없음 — R 로 수량을 정하지 않음"
                        .to_string(),
                )
            })?;
            let allowed = r_share(unit, r_bp).map_err(|why| (NAV_UNKNOWN, why))?;
            let (allowed_raw, per_share) =
                aligned(allowed, distance).map_err(|why| (PRICE_REQUIRED, why))?;
            let hi = i64::try_from(allowed_raw / per_share).unwrap_or(i64::MAX);
            most_within(hi, allowed, &|qty| {
                loss_at_stop(price, stop, qty, fee).map(|(loss, _, _)| loss)
            })
            .map_err(|why| (FEE_REFUSED, why))?
        }
        (Basis::RiskR { .. }, Side::Sell) => {
            return Err((
                DESK_RISK_R_BUY_ONLY,
                "R 기준 수량은 매수에만 — 매도는 주 · 금액 · 매도 가능 수량 비율".to_string(),
            ));
        }
    };
    if qty <= 0 {
        let one = price.and_then(|price| one_share(side, price, fee));
        return Err((
            QTY_ZERO_AT_BASIS,
            one.map_or_else(
                || "이 기준으로는 1주도 안 됨".to_string(),
                |one| format!("이 기준으로는 1주도 안 됨 — 1주 금액 {}", fixed(one)),
            ),
        ));
    }
    let notional = price.and_then(|price| times(price, qty).ok());
    let fee_amount = match (fee, price) {
        (Some(fee), Some(price)) => fee(side, price, qty).ok(),
        _ => None,
    };
    let cash_needed = match (side, notional, fee_amount) {
        (Side::Buy, Some(notional), Some(fee)) => add(notional, fee).ok(),
        (Side::Buy, Some(notional), None) => Some(notional),
        _ => None,
    };
    let pct_bp_effective = capacity.and_then(|capacity| {
        let used = match side {
            Side::Buy => cash_needed?,
            Side::Sell => Fixed::new(qty, 0).ok()?,
        };
        let (used, whole) = aligned(used, capacity.amount).ok()?;
        if whole <= 0 {
            return None;
        }
        u32::try_from(used * 10_000 / whole).ok()
    });
    Ok(SizedQty {
        qty,
        notional,
        fee: fee_amount,
        cash_needed,
        pct_bp_effective,
    })
}

/// How far a limit stands from the best quote on the side that fills at once.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Deviation {
    /// Signed, basis points of the quote, rounded toward zero: positive = the aggressive side (a
    /// `BUY` above the ask, a `SELL` below the bid), negative = the resting side.
    pub bp: i64,
    /// Exchange ticks between the two prices (the market's grid at each step), at most
    /// [`TICKS_COUNTED`].
    pub ticks: u32,
    /// The limit crosses the quote — a `BUY` above the ask, a `SELL` below the bid: it would fill
    /// at once, deeper the farther it is.
    pub aggressive: bool,
    /// Whether the window asks its second confirmation and the door requires it: an aggressive
    /// limit at [`DEVIATION_CONFIRM_BP`] or [`DEVIATION_CONFIRM_TICKS`] or more (lead T2.6
    /// follow-up item 3). A limit resting on its own side, however far, rests — no confirmation.
    pub needs_confirm: bool,
}

/// [`Deviation`] of `price` from `quote` (the best ask for a `BUY`, the best bid for a `SELL`).
///
/// # Errors
///
/// The tick grid refusing a price, or prices of no common scale.
pub fn deviation(
    market: MarketId,
    side: Side,
    price: Fixed,
    quote: Fixed,
) -> Result<Deviation, String> {
    let (p, q) = aligned(price, quote)?;
    if q <= 0 || p <= 0 {
        return Err("a price is not positive".to_string());
    }
    let toward = match side {
        Side::Buy => p - q,
        Side::Sell => q - p,
    };
    let bp =
        i64::try_from(toward * 10_000 / q).map_err(|_| "deviation out of range".to_string())?;
    let (lo, hi) = if p <= q {
        (price, quote)
    } else {
        (quote, price)
    };
    let mut ticks = 0_u32;
    let mut at = lo;
    while ticks < TICKS_COUNTED {
        let (now, end) = aligned(at, hi)?;
        if now >= end {
            break;
        }
        let step = stock_data::tick::tick_size(market, at).map_err(|error| error.to_string())?;
        at = add(at, step)?;
        ticks += 1;
    }
    let aggressive = toward > 0;
    Ok(Deviation {
        bp,
        ticks,
        aggressive,
        needs_confirm: aggressive
            && (bp.unsigned_abs() >= u64::from(DEVIATION_CONFIRM_BP)
                || ticks >= DEVIATION_CONFIRM_TICKS),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn money(raw: i64) -> Fixed {
        Fixed::new(raw, 0).unwrap()
    }

    /// A fee of 0.015 % of the notional at the fill's own price, rounded up to the won — a
    /// KR-like schedule, either side (the order's price is the one passed in).
    fn kr_fee(_order_price: Fixed) -> impl Fn(Side, Fixed, i64) -> Result<Fixed, String> {
        move |_side, price, qty| {
            let notional = i128::from(price.raw()) * i128::from(qty);
            Ok(money(
                i64::try_from((notional * 15 + 99_999) / 100_000).unwrap(),
            ))
        }
    }

    fn cash(amount: i64) -> Capacity {
        Capacity {
            amount: money(amount),
            unit: "KRW",
            source: "SHADOW_LEDGER_CASH",
            as_of: None,
        }
    }

    fn shares(raw: i64, scale: u8) -> Capacity {
        Capacity {
            amount: Fixed::new(raw, scale).unwrap(),
            unit: "SHARES",
            source: "BOOK_HOLDING_LESS_WORKING_SELLS",
            as_of: None,
        }
    }

    /// A `BUY` at 70,000 on ₩1,000,000 of cash: 100 % buys 14 shares (14 × 70,000 = 980,000 plus
    /// a ₩147 fee fits; 15 do not), 50 % buys 7, rounded down; the effective share states the
    /// rounding; a budget under one share is `QTY_ZERO_AT_BASIS` with the one-share amount.
    #[test]
    fn a_cash_percentage_buys_the_most_whole_shares_its_budget_pays_for() {
        let price = money(70_000);
        let fee = kr_fee(price);
        let capacity = cash(1_000_000);
        let all = size(
            Side::Buy,
            Basis::CashPct(10_000),
            Some(price),
            Some(&capacity),
            Some(&fee),
        )
        .unwrap();
        assert_eq!(all.qty, 14);
        assert_eq!(all.notional, Some(money(980_000)));
        assert_eq!(all.fee, Some(money(147)));
        assert_eq!(all.cash_needed, Some(money(980_147)));
        assert_eq!(all.pct_bp_effective, Some(9_801));
        let half = size(
            Side::Buy,
            Basis::CashPct(5_000),
            Some(price),
            Some(&capacity),
            Some(&fee),
        )
        .unwrap();
        assert_eq!(half.qty, 7);
        let (code, why) = size(
            Side::Buy,
            Basis::CashPct(500),
            Some(price),
            Some(&capacity),
            Some(&fee),
        )
        .unwrap_err();
        assert_eq!(code, QTY_ZERO_AT_BASIS);
        assert!(why.contains("70011"), "{why}");
        assert_eq!(one_share(Side::Buy, price, Some(&fee)), Some(money(70_011)));
    }

    /// The budget's edge: the fee alone tips a share over — exactly ₩70,000 buys none at
    /// 70,000 with a fee, ₩70,011 buys one; an amount is not cut to the cash (the preflight
    /// refuses what the account cannot pay).
    #[test]
    fn the_fee_is_inside_the_budget_and_an_amount_is_not_cut_to_the_cash() {
        let price = money(70_000);
        let fee = kr_fee(price);
        let at = |amount: i64| {
            size(
                Side::Buy,
                Basis::Amount(money(amount)),
                Some(price),
                Some(&cash(100_000)),
                Some(&fee),
            )
        };
        assert_eq!(at(70_000).unwrap_err().0, QTY_ZERO_AT_BASIS);
        assert_eq!(at(70_011).unwrap().qty, 1);
        assert_eq!(at(1_000_000).unwrap().qty, 14, "past the ₩100,000 of cash");
    }

    /// A `SELL` percentage of 37 sellable shares: 50 % is 18 (rounded down), 100 % all 37 — no
    /// price needed; a broker's fractional sellable (US 5.5) gives whole shares; no capacity is
    /// `SELLABLE_UNKNOWN`, a `BUY` without a price `PRICE_REQUIRED`.
    #[test]
    fn a_sell_percentage_is_of_the_sellable_quantity_rounded_down_to_whole_shares() {
        let sellable = shares(37, 0);
        let half = size(
            Side::Sell,
            Basis::CashPct(5_000),
            None,
            Some(&sellable),
            None,
        )
        .unwrap();
        assert_eq!(half.qty, 18);
        assert_eq!(half.pct_bp_effective, Some(4_864));
        assert_eq!(half.cash_needed, None);
        let all = |capacity: &Capacity| {
            size(
                Side::Sell,
                Basis::CashPct(10_000),
                None,
                Some(capacity),
                None,
            )
        };
        assert_eq!(all(&sellable).unwrap().qty, 37);
        assert_eq!(all(&shares(55, 1)).unwrap().qty, 5, "5.5 sellable");
        assert_eq!(all(&shares(5, 1)).unwrap_err().0, QTY_ZERO_AT_BASIS);
        assert_eq!(
            size(Side::Sell, Basis::CashPct(5_000), None, None, None)
                .unwrap_err()
                .0,
            SELLABLE_UNKNOWN
        );
        assert_eq!(
            size(
                Side::Buy,
                Basis::CashPct(5_000),
                None,
                Some(&cash(1_000_000)),
                None
            )
            .unwrap_err()
            .0,
            PRICE_REQUIRED
        );
        // An amount sells what it is worth at the limit: ₩200,000 at 70,000 is 2 shares.
        let worth = size(
            Side::Sell,
            Basis::Amount(money(200_000)),
            Some(money(70_000)),
            Some(&sellable),
            None,
        )
        .unwrap();
        assert_eq!((worth.qty, worth.notional), (2, Some(money(140_000))));
    }

    /// A limit against the filling side's quote: a KR `BUY` at 72,100 over an ask of 70,000 is
    /// +300 bp and 21 ticks (100-won ticks), aggressive — confirmed; 70,100 is +14 bp, one tick —
    /// not; a resting bid ten ticks (or 30 %) under the ask rests on its own side — never
    /// confirmed (lead T2.6 follow-up item 3); a `SELL` ten ticks below the bid is aggressive and
    /// confirmed, one tick below not; a US limit counts cent ticks.
    #[test]
    fn the_deviation_is_signed_toward_the_aggressive_side_and_counts_ticks() {
        let buy = deviation(MarketId::Kr, Side::Buy, money(72_100), money(70_000)).unwrap();
        assert_eq!(
            (buy.bp, buy.ticks, buy.aggressive, buy.needs_confirm),
            (300, 21, true, true)
        );
        let near = deviation(MarketId::Kr, Side::Buy, money(70_100), money(70_000)).unwrap();
        assert_eq!((near.bp, near.ticks, near.needs_confirm), (14, 1, false));
        let resting = deviation(MarketId::Kr, Side::Buy, money(69_000), money(70_000)).unwrap();
        assert_eq!((resting.bp, resting.ticks), (-142, 10));
        assert!(
            !resting.aggressive && !resting.needs_confirm,
            "a resting limit rests"
        );
        let far = deviation(MarketId::Kr, Side::Buy, money(49_000), money(70_000)).unwrap();
        assert!(far.bp <= -3_000 && !far.needs_confirm, "{far:?}");
        let sell = deviation(MarketId::Kr, Side::Sell, money(69_900), money(70_000)).unwrap();
        assert_eq!(
            (sell.bp, sell.ticks, sell.aggressive, sell.needs_confirm),
            (14, 1, true, false)
        );
        let dumped = deviation(MarketId::Kr, Side::Sell, money(69_000), money(70_000)).unwrap();
        assert_eq!((dumped.ticks, dumped.needs_confirm), (10, true));
        let offer = deviation(MarketId::Kr, Side::Sell, money(75_000), money(70_000)).unwrap();
        assert!(
            !offer.aggressive && !offer.needs_confirm,
            "an offer above the bid rests"
        );
        let us = deviation(
            MarketId::Us,
            Side::Buy,
            Fixed::new(1_500_500, 4).unwrap(),
            Fixed::new(15_000, 2).unwrap(),
        )
        .unwrap();
        assert_eq!((us.bp, us.ticks, us.needs_confirm), (3, 5, false));
    }

    /// The loss at the stop counts its fees (lead decision ①): 12 shares bought at 70,000 and
    /// sold at 66,000 lose 12 × 4,000 = 48,000 plus the entry fee ₩126 (0.015 % of 840,000) and
    /// the exit fee ₩119 (of 792,000) = ₩48,245; a stop at or over the price is refused.
    #[test]
    fn the_loss_at_the_stop_counts_both_fills_fees() {
        let fee = kr_fee(money(70_000));
        assert_eq!(
            loss_at_stop(money(70_000), money(66_000), 12, &fee).unwrap(),
            (money(48_245), money(126), money(119))
        );
        assert!(loss_at_stop(money(70_000), money(70_000), 12, &fee).is_err());
    }

    /// An add's lot loss at the lot's stop, signed (owner answer 2026-10-18 evening ③): 10 shares
    /// held at the exact cost ₩700,000 with ₩105 of entry fee on them, plus 5 more at 72,000
    /// (₩360,000 and ₩54 of fee), all 15 sold at 66,000 (₩990,000, exit fee ₩149) lose ₩70,308;
    /// at 71,000 — above the lot's break-even — they keep ₩4,681 (−4,681, exit fee ₩160). Nothing
    /// held is the order's own [`loss_at_stop`] (₩48,245).
    #[test]
    fn a_lots_loss_after_an_add_counts_every_share_and_its_fees_signed() {
        let fee = kr_fee(money(72_000));
        let below = lot_loss_at_stop(
            10,
            money(700_000),
            money(105),
            money(72_000),
            money(66_000),
            5,
            &fee,
        )
        .unwrap();
        assert_eq!(
            below,
            LotLoss {
                loss: money(70_308),
                entry_fee: money(159),
                add_entry_fee: money(54),
                exit_fee: money(149),
                qty_after: 15,
            }
        );
        let above = lot_loss_at_stop(
            10,
            money(700_000),
            money(105),
            money(72_000),
            money(71_000),
            5,
            &fee,
        )
        .unwrap();
        assert_eq!((above.loss, above.exit_fee), (money(-4_681), money(160)));
        let alone = lot_loss_at_stop(
            0,
            money(0),
            money(0),
            money(70_000),
            money(66_000),
            12,
            &fee,
        )
        .unwrap();
        assert_eq!(
            (alone.loss, alone.entry_fee, alone.exit_fee),
            (money(48_245), money(126), money(119))
        );
    }

    /// `RISK_R` sizes the most whole shares whose loss with its fees is at most R × 1R: 0.5 R of
    /// ₩100,000 = ₩50,000 at a ₩4,000 distance is 12 shares (₩48,245 with fees; 13 would lose
    /// ₩52,266); a budget the fees tip over drops a share — ₩48,240 buys 11; without a fee
    /// schedule nothing is stated (`FEE_REFUSED`).
    #[test]
    fn risk_r_sizes_on_the_loss_with_its_fees() {
        let fee = kr_fee(money(70_000));
        let basis = |r_bp: u32| Basis::RiskR {
            r_bp,
            unit: money(100_000),
            stop: money(66_000),
        };
        let at = |r_bp: u32| {
            size(
                Side::Buy,
                basis(r_bp),
                Some(money(70_000)),
                None,
                Some(&fee),
            )
        };
        assert_eq!(at(5_000).unwrap().qty, 12);
        assert_eq!(at(4_824).unwrap().qty, 11, "₩48,240 is under ₩48,245");
        assert_eq!(
            size(Side::Buy, basis(5_000), Some(money(70_000)), None, None)
                .unwrap_err()
                .0,
            FEE_REFUSED
        );
    }
}
