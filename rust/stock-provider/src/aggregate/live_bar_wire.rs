//! Immutable emitted bars may be decoded only through their value contract.
use super::*;

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct LiveBarWire {
    instrument_id: InstrumentId,
    market: MarketId,
    tf: Timeframe,
    interval_start_ns: i64,
    interval_end_ns: i64,
    open: Option<Fixed>,
    high: Option<Fixed>,
    low: Option<Fixed>,
    close: Option<Fixed>,
    volume: Option<Fixed>,
    turnover: Option<Fixed>,
    revision: u32,
    status: BarStatus,
    coverage_gap: bool,
}

impl TryFrom<LiveBarWire> for LiveBar {
    type Error = ProviderError;

    fn try_from(w: LiveBarWire) -> Result<Self, Self::Error> {
        let invalid = || ProviderError::InconsistentBar {
            status: w.status.code(),
            reason: "decoded bar violates interval, status or numeric contract".into(),
        };
        let width = match w.tf {
            Timeframe::S1 => NS_PER_SEC,
            Timeframe::M1 => 60 * NS_PER_SEC,
            _ => return Err(invalid()),
        };
        if w.interval_start_ns < 0
            || w.interval_start_ns % width != 0
            || w.interval_start_ns.checked_add(width) != Some(w.interval_end_ns)
        {
            return Err(invalid());
        }
        match (
            w.status, w.open, w.high, w.low, w.close, w.volume, w.turnover,
        ) {
            (BarStatus::Traded, Some(o), Some(h), Some(l), Some(c), Some(v), Some(t))
                if [o, h, l, c]
                    .iter()
                    .all(|p| p.raw() > 0 && p.scale() == o.scale())
                    && l.raw() <= o.raw().min(c.raw())
                    && h.raw() >= o.raw().max(c.raw())
                    && l.raw() <= h.raw()
                    && v.raw() > 0
                    && t.raw() > 0
                    && t.scale() == o.scale() => {}
            (BarStatus::NoTrade, None, None, None, None, Some(v), Some(t))
                if v.raw() == 0 && t.raw() == 0 && w.revision == 0 && !w.coverage_gap => {}
            (BarStatus::Missing, None, None, None, None, None, None) if w.revision == 0 => {}
            _ => return Err(invalid()),
        }
        Ok(Self {
            instrument_id: w.instrument_id,
            market: w.market,
            tf: w.tf,
            interval_start_ns: w.interval_start_ns,
            interval_end_ns: w.interval_end_ns,
            open: w.open,
            high: w.high,
            low: w.low,
            close: w.close,
            volume: w.volume,
            turnover: w.turnover,
            revision: w.revision,
            status: w.status,
            coverage_gap: w.coverage_gap,
        })
    }
}
