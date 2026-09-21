//! OHLCV bar — the one input shape every kernel in this crate reads.
//!
//! Prices are integer ticks ([`Price`] = `stock_domain::numeric::Fixed`) at one
//! shared scale; there is no `f64` price anywhere in this type. The column
//! layout mirrors `stock_domain::arrow_schema::bars_schema` (`open/high/low/close`
//! with `price_scale`, `volume`, nullable `turnover`). The schema's `revision: UInt32`
//! column is bar *identity* per IMP-50 §8 and lives on the resampled/lake row,
//! not on this in-memory input type — see `resample::ResampledBar::revision`.
//!
//! Construction is the only way in ([`Bar::new`]): an inverted bar, a mixed
//! scale or a negative volume is refused at the boundary, so no kernel has to
//! re-check it and none can silently "repair" it.

use serde::{Deserialize, Serialize};
use stock_domain::numeric::{Fixed, Price};

use crate::error::KernelError;

/// One completed OHLCV bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "BarWire")]
pub struct Bar {
    ts_ns: i64,
    open: Price,
    high: Price,
    low: Price,
    close: Price,
    volume: i64,
    turnover: Option<i64>,
}

/// Untrusted on-the-wire shape of [`Bar`]; only reachable through `TryFrom`.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BarWire {
    ts_ns: i64,
    open: Price,
    high: Price,
    low: Price,
    close: Price,
    volume: i64,
    #[serde(default)]
    turnover: Option<i64>,
}

impl TryFrom<BarWire> for Bar {
    type Error = KernelError;

    fn try_from(w: BarWire) -> Result<Self, Self::Error> {
        Bar::with_turnover(
            w.ts_ns, w.open, w.high, w.low, w.close, w.volume, w.turnover,
        )
    }
}

impl Bar {
    /// Builds a bar, enforcing one scale across OHLC, `low <= min(open, close)`,
    /// `high >= max(open, close)` and `volume >= 0`.
    pub fn new(
        ts_ns: i64,
        open: Price,
        high: Price,
        low: Price,
        close: Price,
        volume: i64,
    ) -> Result<Bar, KernelError> {
        Bar::with_turnover(ts_ns, open, high, low, close, volume, None)
    }

    /// [`Bar::new`] plus an optional traded value (`turnover`), which must be
    /// non-negative when present. Absent stays absent — it is never `0`.
    pub fn with_turnover(
        ts_ns: i64,
        open: Price,
        high: Price,
        low: Price,
        close: Price,
        volume: i64,
        turnover: Option<i64>,
    ) -> Result<Bar, KernelError> {
        let scale = open.scale();
        for (name, p) in [("high", high), ("low", low), ("close", close)] {
            if p.scale() != scale {
                return Err(KernelError::MixedScale {
                    left: scale,
                    right: p.scale(),
                });
            }
            let _ = name;
        }
        let (o, h, l, c) = (open.raw(), high.raw(), low.raw(), close.raw());
        if l > h {
            return Err(KernelError::InvalidBar(format!("low {l} > high {h}")));
        }
        if l > o.min(c) {
            return Err(KernelError::InvalidBar(format!(
                "low {l} above min(open {o}, close {c})"
            )));
        }
        if h < o.max(c) {
            return Err(KernelError::InvalidBar(format!(
                "high {h} below max(open {o}, close {c})"
            )));
        }
        if volume < 0 {
            return Err(KernelError::InvalidBar(format!("negative volume {volume}")));
        }
        if let Some(t) = turnover
            && t < 0
        {
            return Err(KernelError::InvalidBar(format!("negative turnover {t}")));
        }
        Ok(Bar {
            ts_ns,
            open,
            high,
            low,
            close,
            volume,
            turnover,
        })
    }

    /// Bar timestamp (ns since unix epoch). Whether it labels the bar start or
    /// end is declared by the series' `BarLabel`, not guessed here.
    pub const fn ts_ns(&self) -> i64 {
        self.ts_ns
    }
    /// Open price.
    pub const fn open(&self) -> Price {
        self.open
    }
    /// High price.
    pub const fn high(&self) -> Price {
        self.high
    }
    /// Low price.
    pub const fn low(&self) -> Price {
        self.low
    }
    /// Close price.
    pub const fn close(&self) -> Price {
        self.close
    }
    /// Traded volume (units).
    pub const fn volume(&self) -> i64 {
        self.volume
    }
    /// Traded value, if the provider reported it.
    pub const fn turnover(&self) -> Option<i64> {
        self.turnover
    }
    /// Scale shared by the four prices.
    pub const fn price_scale(&self) -> u8 {
        self.open.scale()
    }
}

/// Checks that every bar shares `bars[0]`'s price scale and that timestamps are
/// strictly ascending. Kernels call this once at their boundary so the math
/// below can assume one grid.
pub fn check_series(bars: &[Bar]) -> Result<(), KernelError> {
    let Some(first) = bars.first() else {
        return Ok(());
    };
    let scale = first.price_scale();
    for (i, b) in bars.iter().enumerate() {
        if b.price_scale() != scale {
            return Err(KernelError::MixedScale {
                left: scale,
                right: b.price_scale(),
            });
        }
        if i > 0 && b.ts_ns <= bars[i - 1].ts_ns {
            return Err(KernelError::UnorderedBars(i));
        }
    }
    Ok(())
}

/// `10^scale` as `f64`, for converting an integer-tick price into the float
/// domain of a *statistic*. Never used to produce a price.
pub fn scale_factor(scale: u8) -> f64 {
    10f64.powi(i32::from(scale))
}

/// Integer-tick price as a float statistic input (`raw / 10^scale`).
///
/// This is the only sanctioned Fixed → f64 path in the crate. Its output feeds
/// ratios and statistics; anything that must become a price again goes back
/// through [`Fixed::round_to_tick`] with an explicit rounding mode.
pub fn to_f64(p: Fixed) -> f64 {
    p.raw() as f64 / scale_factor(p.scale())
}
