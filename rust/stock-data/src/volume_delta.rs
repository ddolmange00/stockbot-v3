//! Volume delta and its cumulative candles (CVD) — owner decision 2026-10-18 ("차트 CVD 창, 실측 ·
//! 근사 둘 다"; rule [`VOLUME_DELTA_RULE`]). Pure: integers in, integers out, no clock, no I/O;
//! the caller says which bars or seconds form a span and where a cumulative period starts.
//!
//! # Two ways to sign volume
//!
//! * **Measured** — the feed's own aggressor side (`trade_flow.v1`, one row per second with a
//!   print): a second adds its buy-initiated volume, its sell-initiated volume and the volume of no
//!   side ([`Delta::push`]). The side is the feed's (KRX `CCLD_DVSN`; US the step of the feed's
//!   cumulative buy/sell volumes — the caller says which).
//! * **Approximate** — the lower-timeframe bar's polarity ([`bar_polarity`], TradingView's Up/Down
//!   Volume rule, support article 43000672561): a bar whose close is above its open is all buy
//!   volume, below its open all sell volume; a bar that closes at its open compares its close with
//!   the previous bar's close (at or above = buy, below = sell). **One difference, stated:** the
//!   previous bar is the previous bar *of the same session* — the first bar of a session that closes
//!   at its open has no previous bar here and its volume is unclassified (`other`), so a stored
//!   session never depends on another session's bars (TradingView reads the previous session's
//!   last bar).
//!
//! # A span ([`Delta`])
//!
//! `buy`, `sell`, `other` (non-negative volumes), `units` folded, and the path of the running
//! `buy − sell` inside the span from 0 at its start: `path_high ≥ 0 ≥ path_low`, the net between
//! them. A unit (a lower-timeframe bar, a second) moves the running sum once by its own net — the
//! order of prints inside a unit is not known, so a unit has no path of its own.
//!
//! # Cumulative candles ([`cumulate`])
//!
//! Each bar's candle: `open` = the running sum before it, `close` = after it, `high` / `low` = the
//! open plus the span's path extremes. The sum starts at 0 where the caller restarts it (a new
//! period — the session on an intraday chart) and again after a bar without a delta (a gap is
//! never bridged — the candle after it is `fresh`, as a period's first is).

use crate::error::KernelError;

/// Rule version of this module (bump on any change of a rule).
pub const VOLUME_DELTA_RULE: &str = "volume-delta.2026-10-18.1";

/// How an approximate bar's volume is signed ([`bar_polarity`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Polarity {
    /// All buy volume.
    Up,
    /// All sell volume.
    Down,
    /// Neither: the session's first bar closed at its open.
    Unclassified,
}

impl Polarity {
    /// `(buy, sell, other)` of `volume` signed by this polarity.
    pub fn sign(self, volume: i64) -> (i64, i64, i64) {
        match self {
            Polarity::Up => (volume, 0, 0),
            Polarity::Down => (0, volume, 0),
            Polarity::Unclassified => (0, 0, volume),
        }
    }
}

/// TradingView's Up/Down Volume polarity of one bar (module doc): close above open = up, below =
/// down, at the open = the close against `prev_close` (at or above = up, below = down) — and
/// [`Polarity::Unclassified`] when there is no previous bar of the session.
pub fn bar_polarity(open: i64, close: i64, prev_close: Option<i64>) -> Polarity {
    if close > open {
        Polarity::Up
    } else if close < open {
        Polarity::Down
    } else {
        match prev_close {
            Some(prev) if close >= prev => Polarity::Up,
            Some(_) => Polarity::Down,
            None => Polarity::Unclassified,
        }
    }
}

/// The polarity of each bar of one session, oldest first (`opens[i]`, `closes[i]` at one price
/// scale) — the previous bar of the session for a bar that closes at its open, none for the first.
pub fn session_polarities(opens: &[i64], closes: &[i64]) -> Result<Vec<Polarity>, KernelError> {
    if opens.len() != closes.len() {
        return Err(KernelError::InvalidParameter {
            name: "closes",
            reason: format!("{} closes for {} opens", closes.len(), opens.len()),
        });
    }
    Ok(opens
        .iter()
        .zip(closes)
        .enumerate()
        .map(|(i, (&open, &close))| bar_polarity(open, close, i.checked_sub(1).map(|p| closes[p])))
        .collect())
}

/// One span's signed volume (module doc, "A span").
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Delta {
    /// Buy volume (measured: buy-initiated; approximate: the up bars').
    pub buy: i64,
    /// Sell volume.
    pub sell: i64,
    /// Volume of no side (measured: no aggressor stated; approximate: unclassified).
    pub other: i64,
    /// Highest running `buy − sell` inside the span, from 0 at its start (≥ 0).
    pub path_high: i64,
    /// Lowest running `buy − sell` inside the span (≤ 0).
    pub path_low: i64,
    /// Units folded.
    pub units: u32,
}

fn overflow(what: &'static str) -> KernelError {
    KernelError::InvalidParameter {
        name: what,
        reason: "the sum leaves i64".to_string(),
    }
}

impl Delta {
    /// `buy − sell`.
    pub fn net(&self) -> i64 {
        self.buy - self.sell
    }

    /// `buy + sell + other`.
    pub fn total(&self) -> i64 {
        self.buy + self.sell + self.other
    }

    /// Adds one unit: its buy, sell and no-side volumes (each ≥ 0); the running sum moves once by
    /// its net.
    pub fn push(&mut self, buy: i64, sell: i64, other: i64) -> Result<(), KernelError> {
        if buy < 0 || sell < 0 || other < 0 {
            return Err(KernelError::InvalidParameter {
                name: "volume",
                reason: format!("negative volume (buy {buy}, sell {sell}, other {other})"),
            });
        }
        self.buy = self.buy.checked_add(buy).ok_or_else(|| overflow("buy"))?;
        self.sell = self
            .sell
            .checked_add(sell)
            .ok_or_else(|| overflow("sell"))?;
        self.other = self
            .other
            .checked_add(other)
            .ok_or_else(|| overflow("other"))?;
        self.buy
            .checked_add(self.sell)
            .and_then(|s| s.checked_add(self.other))
            .ok_or_else(|| overflow("total"))?;
        let net = self.net();
        self.path_high = self.path_high.max(net);
        self.path_low = self.path_low.min(net);
        self.units = self.units.checked_add(1).ok_or_else(|| overflow("units"))?;
        Ok(())
    }

    /// Appends the span `next` that follows this one: its volumes add, its path is shifted by this
    /// span's net.
    pub fn then(&mut self, next: &Delta) -> Result<(), KernelError> {
        let base = self.net();
        let high = base
            .checked_add(next.path_high)
            .ok_or_else(|| overflow("path_high"))?;
        let low = base
            .checked_add(next.path_low)
            .ok_or_else(|| overflow("path_low"))?;
        self.buy = self
            .buy
            .checked_add(next.buy)
            .ok_or_else(|| overflow("buy"))?;
        self.sell = self
            .sell
            .checked_add(next.sell)
            .ok_or_else(|| overflow("sell"))?;
        self.other = self
            .other
            .checked_add(next.other)
            .ok_or_else(|| overflow("other"))?;
        self.path_high = self.path_high.max(high);
        self.path_low = self.path_low.min(low);
        self.units = self
            .units
            .checked_add(next.units)
            .ok_or_else(|| overflow("units"))?;
        Ok(())
    }

    /// One session's approximate delta: each bar signed by [`session_polarities`], oldest first.
    pub fn approximate(
        opens: &[i64],
        closes: &[i64],
        volumes: &[i64],
    ) -> Result<Delta, KernelError> {
        if volumes.len() != opens.len() {
            return Err(KernelError::InvalidParameter {
                name: "volumes",
                reason: format!("{} volumes for {} bars", volumes.len(), opens.len()),
            });
        }
        let mut out = Delta::default();
        for (polarity, &volume) in session_polarities(opens, closes)?.into_iter().zip(volumes) {
            let (buy, sell, other) = polarity.sign(volume);
            out.push(buy, sell, other)?;
        }
        Ok(out)
    }
}

/// One bar's cumulative candle ([`cumulate`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CvdCandle {
    /// The running sum before the bar.
    pub open: i64,
    /// `open` + the bar's `path_high`.
    pub high: i64,
    /// `open` + the bar's `path_low`.
    pub low: i64,
    /// The running sum after the bar.
    pub close: i64,
    /// The sum started at 0 on this bar (a period's first bar, or the first after a gap).
    pub fresh: bool,
}

/// The cumulative candles of `deltas` (oldest first): the sum restarts at 0 where `restart[i]`
/// and after every `None` (module doc, "Cumulative candles"); a `None` delta has no candle.
pub fn cumulate(
    deltas: &[Option<Delta>],
    restart: &[bool],
) -> Result<Vec<Option<CvdCandle>>, KernelError> {
    if deltas.len() != restart.len() {
        return Err(KernelError::InvalidParameter {
            name: "restart",
            reason: format!("{} restart flags for {} bars", restart.len(), deltas.len()),
        });
    }
    let mut out = Vec::with_capacity(deltas.len());
    let mut running: Option<i64> = None;
    for (delta, &fresh_period) in deltas.iter().zip(restart) {
        let Some(delta) = delta else {
            running = None;
            out.push(None);
            continue;
        };
        let fresh = fresh_period || running.is_none();
        let open = if fresh { 0 } else { running.unwrap_or(0) };
        let at = |step: i64, what| open.checked_add(step).ok_or_else(|| overflow(what));
        let candle = CvdCandle {
            open,
            high: at(delta.path_high, "high")?,
            low: at(delta.path_low, "low")?,
            close: at(delta.net(), "close")?,
            fresh,
        };
        running = Some(candle.close);
        out.push(Some(candle));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn polarity_follows_the_close_then_the_previous_close() {
        assert_eq!(bar_polarity(100, 101, None), Polarity::Up);
        assert_eq!(bar_polarity(100, 99, Some(200)), Polarity::Down);
        // At the open: at or above the previous close = up, below = down.
        assert_eq!(bar_polarity(100, 100, Some(100)), Polarity::Up);
        assert_eq!(bar_polarity(100, 100, Some(99)), Polarity::Up);
        assert_eq!(bar_polarity(100, 100, Some(101)), Polarity::Down);
        // The session's first bar at its open has no previous bar.
        assert_eq!(bar_polarity(100, 100, None), Polarity::Unclassified);
    }

    #[test]
    fn a_session_signs_each_bar_and_tracks_its_path() {
        // Bars: up 10, down 30, doji above the previous close 5, up 20.
        let d = Delta::approximate(
            &[100, 102, 100, 100],
            &[102, 100, 100, 104],
            &[10, 30, 5, 20],
        )
        .unwrap();
        assert_eq!((d.buy, d.sell, d.other), (35, 30, 0));
        assert_eq!(d.net(), 5);
        // Running: 10, −20, −15, 5.
        assert_eq!((d.path_high, d.path_low, d.units), (10, -20, 4));
    }

    #[test]
    fn the_first_doji_of_a_session_is_unclassified() {
        let d = Delta::approximate(&[100, 100], &[100, 101], &[7, 3]).unwrap();
        assert_eq!((d.buy, d.sell, d.other), (3, 0, 7));
        assert_eq!((d.path_high, d.path_low), (3, 0));
    }

    #[test]
    fn spans_join_with_the_path_shifted() {
        let mut a = Delta::default();
        a.push(10, 0, 0).unwrap();
        a.push(0, 25, 1).unwrap();
        let mut b = Delta::default();
        b.push(0, 5, 0).unwrap();
        b.push(40, 0, 0).unwrap();
        let mut whole = a;
        whole.then(&b).unwrap();
        let mut flat = Delta::default();
        for (buy, sell, other) in [(10, 0, 0), (0, 25, 1), (0, 5, 0), (40, 0, 0)] {
            flat.push(buy, sell, other).unwrap();
        }
        assert_eq!(whole, flat);
        assert_eq!(
            (whole.path_high, whole.path_low, whole.net()),
            (20, -20, 20)
        );
    }

    #[test]
    fn candles_restart_on_a_period_and_after_a_gap() {
        let span = |buy, sell| {
            let mut d = Delta::default();
            d.push(buy, sell, 0).unwrap();
            Some(d)
        };
        let deltas = [span(10, 0), span(0, 4), None, span(3, 0), span(5, 0)];
        let restart = [true, false, false, false, true];
        let c = cumulate(&deltas, &restart).unwrap();
        let c: Vec<_> = c
            .iter()
            .map(|c| c.map(|c| (c.open, c.high, c.low, c.close, c.fresh)))
            .collect();
        assert_eq!(
            c,
            vec![
                Some((0, 10, 0, 10, true)),
                Some((10, 10, 6, 6, false)),
                None,
                Some((0, 3, 0, 3, true)),
                Some((0, 5, 0, 5, true)),
            ]
        );
    }

    #[test]
    fn a_negative_volume_is_refused() {
        assert!(Delta::default().push(-1, 0, 0).is_err());
        assert!(Delta::approximate(&[1], &[2], &[]).is_err());
    }
}
