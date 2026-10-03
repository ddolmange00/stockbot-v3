//! KRX daily price limits by date — the table a daily price-break test reads.
//!
//! A close-to-close move a session cannot produce is how a split, a share
//! consolidation or a bad print shows up in a daily series
//! (`edge::segments`, `adjust::view`). On KRX the session bound is the daily
//! price limit around the session's reference price (기준가), and the limit is
//! not one number across the history the lake now holds:
//!
//! | from (session date) | limit |
//! |---|---|
//! | 1998-12-07 | ±15 % |
//! | 2015-06-15 | ±30 % |
//!
//! (KOSPI and KOSDAQ widened together on 2015-06-15.) A 25 % move in 2012 is
//! therefore no session at all — a corporate action or a bad print — while the
//! same move in 2020 is an ordinary limit-up day. Before 1998-12-07 the limit was
//! narrower still; the table answers `None` there and the caller falls back to
//! the widest known limit, which can only miss a break, never invent one.
//!
//! # What "within the limit" allows on top of the limit itself
//!
//! Two roundings make a legitimate session look a hair outside `prev × (1 ± L)`
//! in stored data, and both are allowed for — nothing else is:
//!
//! * **re-based reference price** — on an ex-rights (or other re-based) session
//!   KRX's reference price is the theoretical price rounded onto the tick grid,
//!   so it can sit up to one tick away from the exact re-based previous close.
//!   Only a caller that knows the pair was re-based (an adjustment factor
//!   between the two bars) passes `rebased = true`; the band then widens by one
//!   reference-price tick ([`kr_reference_tick`]).
//! * **integer rounding of adjusted history** — migrated provider history is
//!   back-adjusted and rounded to whole won, so each stored price is up to half a
//!   won off: `1.15` won of slack around the bound (`0.5` on the close, `0.5 ×
//!   (1 + L)` on the previous close). The slack is capped at `0.1 %` of the
//!   previous close, so on a 3-won liquidation print (a `3 → 2` day, which no
//!   limit allows) it is a fraction of a won and the break still shows. Measured
//!   2026-10-04 on the lake: every migrated-history pair just outside ±30 % was
//!   within 1.1 won of the bound at a price of 1,111 won or more.
//!
//! The tick grid is the finest of the two boards at that date (a daily series
//! keyed by the short code does not say which board printed it): before the
//! 2023-01-25 unification the KOSDAQ grid (`<1,000` 1 · `<5,000` 5 · `<10,000`
//! 10 · `<50,000` 50 · otherwise 100) is never coarser than the KOSPI one; from
//! then on both boards share [`crate::tick`]'s grid. A finer grid only widens
//! the band.
//!
//! What this table does **not** know: liquidation trading (정리매매) has no
//! limit, and a relisting or post-consolidation first session opens on a
//! re-priced reference (50 %–200 %). Both are real sessions the limit test
//! reports as breaks; telling them apart needs the listing calendar, not a
//! wider band.

use chrono::NaiveDate;
use stock_domain::market::MarketId;
use stock_domain::numeric::Price;

use crate::tick::tick_size;

/// Version of the limit table and its rounding allowances.
pub const KR_PRICE_LIMIT_RULE: &str = "kr-price-limit.2026-10-04.1";

/// `(first session date, limit in basis points)`, ascending. The only place the
/// limit numbers and their dates appear.
const KR_DAILY_LIMITS: [((i32, u32, u32), u32); 2] =
    [((1998, 12, 7), 1_500), ((2015, 6, 15), 3_000)];

/// The limit [`kr_within_limit`] uses before the table starts — the widest
/// limit KRX has had, so an unknown era can only miss a break.
pub const KR_WIDEST_LIMIT: f64 = 0.30;

/// First session of the unified KOSPI/KOSDAQ tick grid ([`crate::tick`]).
const KR_UNIFIED_TICK_FROM: (i32, u32, u32) = (2023, 1, 25);

/// Pre-unification tick grid, KOSDAQ (the finer board): `(upper_exclusive_won, tick_won)`.
const KR_PRE_2023_TICK_BANDS: [(Option<f64>, f64); 5] = [
    (Some(1_000.0), 1.0),
    (Some(5_000.0), 5.0),
    (Some(10_000.0), 10.0),
    (Some(50_000.0), 50.0),
    (None, 100.0),
];

/// Slack for whole-won rounding of adjusted history: half a won on the close
/// plus half a won on the previous close scaled by `1 + L`.
pub const ROUNDING_SLACK_WON: f64 = 1.15;

/// Cap of [`ROUNDING_SLACK_WON`] as a fraction of the previous close.
pub const ROUNDING_SLACK_REL: f64 = 1e-3;

fn ymd((y, m, d): (i32, u32, u32)) -> NaiveDate {
    // The table literals are valid dates; a typo would fail every test that
    // touches the table, so this never runs on a bad literal in a build.
    NaiveDate::from_ymd_opt(y, m, d).unwrap_or(NaiveDate::MIN)
}

/// The KRX daily price limit (a fraction, `0.30` = ±30 %) in force on
/// `session`, or `None` before the table starts.
pub fn kr_daily_limit(session: NaiveDate) -> Option<f64> {
    KR_DAILY_LIMITS
        .iter()
        .rev()
        .find(|(from, _)| session >= ymd(*from))
        .map(|(_, bps)| f64::from(*bps) / 10_000.0)
}

/// Tick (won) of a reference price `price` on `session`, finest board.
pub fn kr_reference_tick(session: NaiveDate, price: f64) -> f64 {
    if !price.is_finite() || price <= 0.0 {
        return 1.0;
    }
    if session >= ymd(KR_UNIFIED_TICK_FROM) {
        // One grid for both boards since 2023-01-25 — the order-path table.
        let whole = price.floor().max(1.0);
        if whole < i64::MAX as f64
            && let Ok(won) = Price::new(whole as i64, 0)
            && let Ok(tick) = tick_size(MarketId::Kr, won)
        {
            return tick.raw() as f64;
        }
        return 1_000.0;
    }
    KR_PRE_2023_TICK_BANDS
        .iter()
        .find(|(upper, _)| upper.is_none_or(|upper| price < upper))
        .map_or(100.0, |(_, tick)| *tick)
}

/// Whether a close of `close` after a previous close of `prev` (both in won,
/// `prev` already on the later bar's price basis) is a move a KRX session on
/// `session` can produce.
///
/// `rebased` = an adjustment factor sits between the two bars, so KRX's
/// reference price was a theoretical price rounded onto the tick grid (see the
/// module docs). A non-finite or non-positive price is never within.
pub fn kr_within_limit(session: NaiveDate, prev: f64, close: f64, rebased: bool) -> bool {
    if !prev.is_finite() || !close.is_finite() || prev <= 0.0 || close <= 0.0 {
        return false;
    }
    let limit = kr_daily_limit(session).unwrap_or(KR_WIDEST_LIMIT);
    let base_slack = if rebased {
        kr_reference_tick(session, prev)
    } else {
        0.0
    };
    let rounding = ROUNDING_SLACK_WON.min(ROUNDING_SLACK_REL * prev);
    let upper = (prev + base_slack) * (1.0 + limit) + rounding;
    let lower = (prev - base_slack) * (1.0 - limit) - rounding;
    (lower..=upper).contains(&close)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).unwrap()
    }

    #[test]
    fn limit_widens_on_2015_06_15() {
        assert_eq!(kr_daily_limit(d(2015, 6, 12)), Some(0.15));
        assert_eq!(kr_daily_limit(d(2015, 6, 15)), Some(0.30));
        assert_eq!(kr_daily_limit(d(1998, 12, 4)), None);
    }

    #[test]
    fn ticks_by_era() {
        assert_eq!(kr_reference_tick(d(2020, 1, 2), 999.0), 1.0);
        assert_eq!(kr_reference_tick(d(2020, 1, 2), 1_500.0), 5.0);
        assert_eq!(kr_reference_tick(d(2020, 1, 2), 600_000.0), 100.0);
        assert_eq!(kr_reference_tick(d(2023, 1, 25), 1_500.0), 1.0);
        assert_eq!(kr_reference_tick(d(2023, 1, 25), 600_000.0), 1_000.0);
    }
}
