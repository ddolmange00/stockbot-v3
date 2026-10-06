//! A session's official traded value as a daily [`Bar`] states it, and how a
//! value observed beside the bar (`daily_values.v1`, read point-in-time by
//! `stock_lake::daily_values::DailyValueBook`) meets it.
//!
//! # Precedence
//!
//! A bar's own statement is the session's: a positive traded value on the
//! bar, or a bar of no volume and no value (nothing traded — an official 0).
//! A value observed beside the bar gives only a bar of a trade that carries
//! none its official value ([`with_official_value`]); a session without a bar
//! stays without one — the value holds no price. Where the bar and the
//! observed value both state a session the two are compared by the reader, an
//! observation, never a choice between them.

use stock_domain::numeric::Fixed;

use crate::bar::{Bar, scale_factor};

/// The bar's own statement of its session's official traded value, in money
/// units: its positive traded value, or 0 for a bar of no volume and no value
/// (nothing traded); `None` for a bar of a trade without one.
pub fn bar_value(bar: &Bar) -> Option<f64> {
    match bar.turnover() {
        Some(value) if value > 0 => Some(value as f64 / scale_factor(bar.price_scale())),
        _ if bar.volume() == 0 => Some(0.0),
        _ => None,
    }
}

/// `bar` with the observed value `value_raw` at `value_scale` as its official
/// traded value, when the bar is of a trade and states none (module doc,
/// "Precedence"): the value on the bar's price grid — the grid raised to the
/// value's scale when that is finer, each price re-expressed on it exactly.
/// `None` = the bar stands as it is: it states its own value, the value is not
/// positive (a trade of no value is no official value), or no grid holds both
/// exactly.
pub fn with_official_value(bar: &Bar, value_raw: i64, value_scale: u8) -> Option<Bar> {
    if bar_value(bar).is_some() || value_raw <= 0 {
        return None;
    }
    let scale = bar.price_scale().max(value_scale);
    let on = |price: Fixed| price.normalize_to(scale).ok();
    let turnover = Fixed::new(value_raw, value_scale)
        .ok()?
        .normalize_to(scale)
        .ok()?
        .raw();
    Bar::with_turnover(
        bar.ts_ns(),
        on(bar.open())?,
        on(bar.high())?,
        on(bar.low())?,
        on(bar.close())?,
        bar.volume(),
        Some(turnover),
    )
    .ok()
}
