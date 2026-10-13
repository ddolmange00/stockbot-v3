//! The intraday momentum trigger and invalidation of `PB-MOM` (`plan/impl/STR-32-playbooks.md` §2
//! and §3, rule [`MOMENTUM_RULE`]): what a candidate the ranking lists promoted waits for — **one**
//! of two triggers, the opening-range breakout or the VWAP reclaim (정민님 2026-10-13 03:0x: the
//! trigger filters on one of the two, nothing else) — and the line its stop is measured from.
//! Pure: no clock, no calendar, no I/O.
//!
//! **Input.** `bars` = the caller's **completed** M1 bars of **one regular session**, oldest first,
//! one price scale (`check_series`), labelled by their start, **the first one the session's open**:
//! the opening range and the session VWAP are read from the open, so a slice that does not start
//! there cannot decide ([`MomUnknown::NotFromOpen`] — the caller waits; it never reads a partial
//! VWAP). A minute without a trade has no bar; the kernels never fill one.
//!
//! # The trigger ([`first_trigger`])
//!
//! The first bar `t` that **completed after** the discovery (`since_ns`: `start + 1 min >
//! since_ns` — no bar decided before the candidate existed is read as its trigger) and `t ≥ 1`,
//! on which either crossing happened:
//!
//! | trigger | on bar `t` | entry `E` |
//! |---|---|---|
//! | [`MomEntryKind::OrbHigh`] | `t` began at or after `open + ORB_WIDTH` (the range is final), `close[t] > ORH` and `close[t−1] ≤ ORH`, `ORH` = the highest high of the bars that began in `[open, open + ORB_WIDTH)` | `ORH` |
//! | [`MomEntryKind::VwapReclaim`] | `close[t] > VWAP[t]`, `close[t−1] ≤ VWAP[t−1]`, and `low[t] ≥` the lowest low of the run of bars up to `t−1` that closed at or under their VWAP (the prior low held) | `close[t]` |
//!
//! `VWAP[i]` = the volume-weighted typical price `(H + L + C) / 3` of `bars[..=i]` (the session
//! VWAP of `intraday_levels::session_vwap`, prefix by prefix); a prefix of zero volume has none and
//! no reclaim is read on it. Both on one bar: the breakout (its line is the range's, not the bar's).
//! A crossing, not a level: a name already far above both lines at its discovery waits for a dip
//! under its VWAP and the reclaim — an `E` at the range high far under the price could never fill
//! inside the chase cap.
//!
//! # A volume the VWAP cannot read ([`VwapUse::Degraded`])
//!
//! A US name the realtime socket did not carry from the open takes its session's first minutes
//! from the REST minute tape (SB-65, lead 46 2026-10-13): prices that trade, but an exchange-only
//! volume — not the consolidated tape the session VWAP is made of. Under
//! [`VwapUse::Degraded`] the VWAP is not read for a decision: the opening-range breakout still
//! fires on prices; a VWAP reclaim does not ([`MomUnknown::VwapDegraded`] while nothing fired),
//! and without an M3 swing low there is no invalidation line ([`invalidation_with`] answers
//! `None`) rather than one drawn from a VWAP made up of that volume.
//!
//! # The invalidation ([`invalidation`])
//!
//! `X` = the latest **confirmed** M3 swing low under `E`, of the session's complete M3 bars up to the
//! trigger's completion ([`m3_bars`]: three-minute buckets from the open, a bucket made of the M1
//! bars that began in it, only buckets that ended by the trigger's completion), the zigzag's own
//! confirmation rule (`structure::swings::detect_confirmed_swings` with the caller's parameters —
//! the shared pivot table's M3 row). Without one (the session's first minutes), `X` =
//! `VWAP[t] × (1 − MOM_VWAP_BUFFER_BP)` floored onto the price scale (the factory floors it onto the
//! tick grid). A line at or over `E` is none ([`invalidation`] answers `None`: no invalidation
//! structure).
//!
//! # M3
//!
//! The domain has no `M3` timeframe (`stock_domain::arrow_schema::Timeframe`); the roll-up here is
//! the table's M3 and nothing else reads it. A bucket's open is its first bar's, its close its last
//! bar's, its high and low the extremes, its volume the sum; it is labelled by its start.

use stock_domain::numeric::Price;

use crate::bar::{Bar, check_series, to_f64};
use crate::error::KernelError;
use crate::indicators::{AtrValue, wilder_atr};
use crate::structure::swings::{SwingKind, SwingParams, detect_confirmed_swings};

/// Rule version of this module (bump on any change of a rule or a constant).
pub const MOMENTUM_RULE: &str = "intraday-momentum.2026-10-13.2";
/// One M1 bar's width, ns.
pub const M1_NS: i64 = 60_000_000_000;
/// One M3 bucket's width, ns.
pub const M3_NS: i64 = 3 * M1_NS;
/// The opening range's width: the first five minutes (STR-32 §2, `[U]` — a new package version
/// after Shadow forward measurement changes it).
pub const ORB_WIDTH_NS: i64 = 5 * M1_NS;
/// The VWAP line's buffer when no M3 swing low stands under the entry, bp (`[U]`, preregistered
/// 2026-10-13; STR-32 §2 "VWAP 버퍼").
pub const MOM_VWAP_BUFFER_BP: u32 = 30;
/// The M3 ATR's period (the cushion's ATR, `stop_atr`).
pub const MOM_ATR_PERIOD: usize = 14;

/// Basis points per unit.
const BP_PER_UNIT: i64 = 10_000;

/// Which trigger fired.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MomEntryKind {
    /// The first M1 close over the final opening range's high.
    OrbHigh,
    /// The M1 close back over the session VWAP that held the prior low.
    VwapReclaim,
}

impl MomEntryKind {
    /// Stable code.
    pub const fn code(self) -> &'static str {
        match self {
            MomEntryKind::OrbHigh => "ORB_HIGH",
            MomEntryKind::VwapReclaim => "VWAP_RECLAIM",
        }
    }
}

/// Where the invalidation line came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MomStopKind {
    /// The latest confirmed M3 swing low under the entry.
    M3SwingLow,
    /// The trigger bar's VWAP under [`MOM_VWAP_BUFFER_BP`].
    VwapBuffer,
}

impl MomStopKind {
    /// Stable code.
    pub const fn code(self) -> &'static str {
        match self {
            MomStopKind::M3SwingLow => "M3_SWING_LOW",
            MomStopKind::VwapBuffer => "VWAP_BUFFER",
        }
    }
}

/// The bar a trigger fired on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MomTrigger {
    /// Which.
    pub kind: MomEntryKind,
    /// `E`: the range high, or the reclaim close.
    pub entry: Price,
    /// The bar's position in the slice.
    pub index: usize,
    /// Its start (`Bar::ts_ns`).
    pub bar_start_ns: i64,
    /// Its completion: start + one minute — the instant the trigger became knowable.
    pub completed_ns: i64,
    /// `VWAP[t]`.
    pub vwap: f64,
    /// The opening range's high, when the range is final at `t`.
    pub orb_high: Option<Price>,
}

/// Why the bars cannot decide.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MomUnknown {
    /// No bar.
    NoBars,
    /// The slice does not begin at the session's open.
    NotFromOpen,
    /// Nothing fired, and the VWAP half of the rule cannot be read: the session's volume is
    /// not the consolidated tape ([`VwapUse::Degraded`]).
    VwapDegraded,
}

/// Whether the session VWAP may be read for a decision (module doc, "A volume the VWAP cannot
/// read").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VwapUse {
    /// The bars' volume is the session's tape: both triggers, and the VWAP line.
    Read,
    /// The bars' volume is not the consolidated tape: the breakout only, no VWAP line.
    Degraded,
}

impl MomUnknown {
    /// Stable code.
    pub const fn code(self) -> &'static str {
        match self {
            MomUnknown::NoBars => "MOM_NO_BARS",
            MomUnknown::NotFromOpen => "MOM_M1_NOT_FROM_OPEN",
            MomUnknown::VwapDegraded => "MOM_VWAP_DEGRADED",
        }
    }
}

/// The trigger's answer: fired, not yet, or not decidable.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MomDecision {
    /// A trigger fired (module doc).
    Fired(MomTrigger),
    /// Neither crossing on a bar completed after the discovery.
    NotYet,
    /// The bars cannot decide.
    Unknown(MomUnknown),
}

/// The invalidation line (module doc).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MomStop {
    /// Where it came from.
    pub kind: MomStopKind,
    /// `X`, on the bars' price scale, before the tick grid.
    pub invalidation: Price,
    /// The swing low's M3 bucket start, for an `M3SwingLow`.
    pub swing_at_ns: Option<i64>,
}

/// `VWAP[i]` of every prefix `bars[..=i]` (module doc); `None` for a prefix of zero volume.
fn vwap_prefixes(bars: &[Bar]) -> Vec<Option<f64>> {
    let mut weighted = 0.0_f64;
    let mut volume = 0_i64;
    bars.iter()
        .map(|bar| {
            let typical = (to_f64(bar.high()) + to_f64(bar.low()) + to_f64(bar.close())) / 3.0;
            weighted += typical * bar.volume() as f64;
            volume = volume.saturating_add(bar.volume());
            (volume > 0).then(|| weighted / volume as f64)
        })
        .collect()
}

/// The first trigger after `since_ns` (module doc, "The trigger").
///
/// # Errors
///
/// An unordered or mixed-scale slice.
pub fn first_trigger(
    bars: &[Bar],
    open_ns: i64,
    since_ns: i64,
) -> Result<MomDecision, KernelError> {
    first_trigger_with(bars, open_ns, since_ns, VwapUse::Read)
}

/// [`first_trigger`] under `vwap_use` (module doc, "A volume the VWAP cannot read"): under
/// [`VwapUse::Degraded`] only the breakout fires, and nothing fired is
/// [`MomUnknown::VwapDegraded`].
///
/// # Errors
///
/// As [`first_trigger`].
pub fn first_trigger_with(
    bars: &[Bar],
    open_ns: i64,
    since_ns: i64,
    vwap_use: VwapUse,
) -> Result<MomDecision, KernelError> {
    check_series(bars)?;
    let Some(first) = bars.first() else {
        return Ok(MomDecision::Unknown(MomUnknown::NoBars));
    };
    if first.ts_ns() != open_ns {
        return Ok(MomDecision::Unknown(MomUnknown::NotFromOpen));
    }
    let range_end = open_ns
        .checked_add(ORB_WIDTH_NS)
        .ok_or(KernelError::Overflow)?;
    let orb_high = bars
        .iter()
        .filter(|bar| bar.ts_ns() < range_end)
        .map(|bar| bar.high())
        .max_by_key(|price| price.raw());
    let vwap = vwap_prefixes(bars);
    // The run of bars that closed at or under their VWAP, ending at `t − 1`: its lowest low.
    let mut dip_low: Option<i64> = None;
    for (t, bar) in bars.iter().enumerate() {
        let completed = bar
            .ts_ns()
            .checked_add(M1_NS)
            .ok_or(KernelError::Overflow)?;
        if t >= 1 && completed > since_ns {
            let before = &bars[t - 1];
            let range_final = bar.ts_ns() >= range_end;
            let orb = match (range_final, orb_high) {
                (true, Some(high)) => (bar.close().raw() > high.raw()
                    && before.close().raw() <= high.raw())
                .then_some(high),
                _ => None,
            };
            let reclaim = match (vwap[t - 1], vwap[t], dip_low) {
                _ if vwap_use == VwapUse::Degraded => false,
                (Some(vwap_before), Some(vwap_now), Some(low)) => {
                    to_f64(before.close()) <= vwap_before
                        && to_f64(bar.close()) > vwap_now
                        && bar.low().raw() >= low
                }
                _ => false,
            };
            let fired = match (orb, reclaim) {
                (Some(high), _) => Some((MomEntryKind::OrbHigh, high)),
                (None, true) => Some((MomEntryKind::VwapReclaim, bar.close())),
                (None, false) => None,
            };
            if let (Some((kind, entry)), Some(vwap_now)) = (fired, vwap[t]) {
                return Ok(MomDecision::Fired(MomTrigger {
                    kind,
                    entry,
                    index: t,
                    bar_start_ns: bar.ts_ns(),
                    completed_ns: completed,
                    vwap: vwap_now,
                    orb_high: if range_final { orb_high } else { None },
                }));
            }
        }
        dip_low = match vwap[t] {
            Some(line) if to_f64(bar.close()) <= line => {
                Some(dip_low.map_or(bar.low().raw(), |low| low.min(bar.low().raw())))
            }
            _ => None,
        };
    }
    Ok(match vwap_use {
        VwapUse::Read => MomDecision::NotYet,
        VwapUse::Degraded => MomDecision::Unknown(MomUnknown::VwapDegraded),
    })
}

/// The session's complete M3 buckets of `bars` (module doc, "M3"): three-minute buckets from
/// `open_ns`, each of the M1 bars that began in it, only those that ended at or before
/// `through_ns`.
///
/// # Errors
///
/// An unordered or mixed-scale slice, a bar before the open, an overflow.
pub fn m3_bars(bars: &[Bar], open_ns: i64, through_ns: i64) -> Result<Vec<Bar>, KernelError> {
    check_series(bars)?;
    let mut out: Vec<Bar> = Vec::new();
    let mut open_bucket: Option<(i64, Bar)> = None;
    let flush = |bucket: Option<(i64, Bar)>, out: &mut Vec<Bar>| -> Result<(), KernelError> {
        if let Some((start, bar)) = bucket {
            let end = start.checked_add(M3_NS).ok_or(KernelError::Overflow)?;
            if end <= through_ns {
                out.push(bar);
            }
        }
        Ok(())
    };
    for bar in bars {
        let offset = bar
            .ts_ns()
            .checked_sub(open_ns)
            .ok_or(KernelError::Overflow)?;
        if offset < 0 {
            return Err(KernelError::InvalidParameter {
                name: "bars",
                reason: format!("a bar at {} began before the open {open_ns}", bar.ts_ns()),
            });
        }
        let start = open_ns + offset - offset % M3_NS;
        open_bucket = match open_bucket {
            Some((held, merged)) if held == start => {
                let high = if bar.high().raw() > merged.high().raw() {
                    bar.high()
                } else {
                    merged.high()
                };
                let low = if bar.low().raw() < merged.low().raw() {
                    bar.low()
                } else {
                    merged.low()
                };
                let volume = merged
                    .volume()
                    .checked_add(bar.volume())
                    .ok_or(KernelError::Overflow)?;
                Some((
                    held,
                    Bar::new(held, merged.open(), high, low, bar.close(), volume)?,
                ))
            }
            other => {
                flush(other, &mut out)?;
                Some((
                    start,
                    Bar::new(
                        start,
                        bar.open(),
                        bar.high(),
                        bar.low(),
                        bar.close(),
                        bar.volume(),
                    )?,
                ))
            }
        };
    }
    flush(open_bucket, &mut out)?;
    Ok(out)
}

/// The M3 ATR of `m3` (Wilder, [`MOM_ATR_PERIOD`]); `None` while fewer than `period + 1` buckets
/// are held — the caller may hold the previous session's buckets before today's.
///
/// # Errors
///
/// As [`wilder_atr`].
pub fn m3_atr(m3: &[Bar]) -> Result<Option<AtrValue>, KernelError> {
    wilder_atr(m3, MOM_ATR_PERIOD)
}

/// The invalidation line of `trigger` (module doc, "The invalidation"); `None` when the line would
/// not be under the entry.
///
/// # Errors
///
/// As [`m3_bars`] and the swing detector; a scale out of range.
pub fn invalidation(
    bars: &[Bar],
    open_ns: i64,
    trigger: &MomTrigger,
    params: &SwingParams,
) -> Result<Option<MomStop>, KernelError> {
    invalidation_with(bars, open_ns, trigger, params, VwapUse::Read)
}

/// [`invalidation`] under `vwap_use` (module doc, "A volume the VWAP cannot read"): under
/// [`VwapUse::Degraded`] only an M3 swing low is a line — no VWAP line is drawn.
///
/// # Errors
///
/// As [`invalidation`].
pub fn invalidation_with(
    bars: &[Bar],
    open_ns: i64,
    trigger: &MomTrigger,
    params: &SwingParams,
    vwap_use: VwapUse,
) -> Result<Option<MomStop>, KernelError> {
    let through = bars
        .get(..=trigger.index)
        .ok_or(KernelError::InvalidParameter {
            name: "trigger",
            reason: format!("index {} outside {} bars", trigger.index, bars.len()),
        })?;
    let m3 = m3_bars(through, open_ns, trigger.completed_ns)?;
    let entry = trigger.entry.raw();
    let swing = detect_confirmed_swings(&m3, params, None)?
        .into_iter()
        .filter(|confirmed| {
            confirmed.swing.kind == SwingKind::Low && confirmed.swing.price.raw() < entry
        })
        .max_by_key(|confirmed| (confirmed.confirmed_idx, confirmed.swing.idx));
    if let Some(confirmed) = swing {
        return Ok(Some(MomStop {
            kind: MomStopKind::M3SwingLow,
            invalidation: confirmed.swing.price,
            swing_at_ns: m3.get(confirmed.swing.idx).map(Bar::ts_ns),
        }));
    }
    if vwap_use == VwapUse::Degraded {
        return Ok(None);
    }
    let scale = trigger.entry.scale();
    let units = 10_f64.powi(i32::from(scale));
    let line = trigger.vwap * units * (BP_PER_UNIT - i64::from(MOM_VWAP_BUFFER_BP)) as f64
        / BP_PER_UNIT as f64;
    if !line.is_finite() {
        return Err(KernelError::NonFinite("vwap"));
    }
    let raw = line.floor() as i64;
    if raw <= 0 || raw >= entry {
        return Ok(None);
    }
    Ok(Some(MomStop {
        kind: MomStopKind::VwapBuffer,
        invalidation: Price::new(raw, scale).map_err(|_| KernelError::InvalidParameter {
            name: "scale",
            reason: format!("price scale {scale}"),
        })?,
        swing_at_ns: None,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::structure::swings::SwingParams;

    const OPEN: i64 = 1_000 * M1_NS;

    fn p(raw: i64) -> Price {
        Price::new(raw, 0).unwrap()
    }

    /// A bar at minute `m` from the open: open, high, low, close, volume.
    fn bar(m: i64, o: i64, h: i64, l: i64, c: i64, v: i64) -> Bar {
        Bar::new(OPEN + m * M1_NS, p(o), p(h), p(l), p(c), v).unwrap()
    }

    fn opening() -> Vec<Bar> {
        vec![
            bar(0, 1000, 1010, 995, 1005, 100),
            bar(1, 1005, 1020, 1000, 1015, 100),
            bar(2, 1015, 1018, 1008, 1010, 100),
            // Every close of the range over its VWAP: no dip, so no reclaim before the tests'.
            bar(3, 1010, 1014, 1008, 1012, 100),
            bar(4, 1012, 1016, 1010, 1014, 100),
        ]
    }

    #[test]
    fn the_range_breaks_on_the_first_close_over_its_final_high() {
        let mut bars = opening();
        bars.push(bar(5, 1006, 1019, 1005, 1018, 100));
        bars.push(bar(6, 1018, 1030, 1017, 1025, 300));
        let MomDecision::Fired(fired) = first_trigger(&bars, OPEN, OPEN).unwrap() else {
            panic!("fired");
        };
        assert_eq!(fired.kind, MomEntryKind::OrbHigh);
        assert_eq!(fired.entry, p(1020), "E = the range high");
        assert_eq!(fired.index, 6);
        assert_eq!(fired.completed_ns, OPEN + 7 * M1_NS);
    }

    #[test]
    fn inside_the_window_the_range_is_not_final() {
        let bars = vec![
            bar(0, 1000, 1010, 995, 1005, 100),
            bar(1, 1005, 1030, 1004, 1028, 100),
        ];
        // Bar 1 closes over bar 0's high inside the window: no breakout (and over its VWAP from a
        // close at or under it — a reclaim, the only trigger it can be).
        let decision = first_trigger(&bars, OPEN, OPEN).unwrap();
        assert!(matches!(
            decision,
            MomDecision::NotYet
                | MomDecision::Fired(MomTrigger {
                    kind: MomEntryKind::VwapReclaim,
                    ..
                })
        ));
    }

    #[test]
    fn a_bar_decided_before_the_discovery_is_not_its_trigger() {
        let mut bars = opening();
        bars.push(bar(5, 1006, 1025, 1005, 1024, 100));
        bars.push(bar(6, 1024, 1030, 1020, 1028, 100));
        // Discovered after bar 5 completed: its crossing is past; bar 6 crosses nothing.
        assert_eq!(
            first_trigger(&bars, OPEN, OPEN + 6 * M1_NS).unwrap(),
            MomDecision::NotYet
        );
    }

    #[test]
    fn the_vwap_is_reclaimed_by_a_close_over_it_that_holds_the_dip_low() {
        let mut bars = opening();
        // A run under the VWAP (about 1008) to a low of 990, then a close back over it.
        bars.push(bar(5, 1006, 1007, 992, 995, 200));
        bars.push(bar(6, 995, 998, 990, 994, 200));
        bars.push(bar(7, 994, 1016, 991, 1015, 400));
        let MomDecision::Fired(fired) = first_trigger(&bars, OPEN, OPEN).unwrap() else {
            panic!("fired");
        };
        assert_eq!(fired.kind, MomEntryKind::VwapReclaim);
        assert_eq!((fired.index, fired.entry), (7, p(1015)));
        // A reclaim bar that undercut the dip's low does not hold it.
        let mut lower = bars.clone();
        lower[7] = bar(7, 994, 1016, 985, 1015, 400);
        assert_eq!(
            first_trigger(&lower, OPEN, OPEN).unwrap(),
            MomDecision::NotYet
        );
    }

    #[test]
    fn a_slice_not_from_the_open_cannot_decide() {
        let bars = vec![bar(1, 1000, 1010, 995, 1005, 100)];
        assert_eq!(
            first_trigger(&bars, OPEN, OPEN).unwrap(),
            MomDecision::Unknown(MomUnknown::NotFromOpen)
        );
        assert_eq!(
            first_trigger(&[], OPEN, OPEN).unwrap(),
            MomDecision::Unknown(MomUnknown::NoBars)
        );
    }

    #[test]
    fn m3_buckets_are_complete_three_minute_rollups_from_the_open() {
        let bars = opening();
        let m3 = m3_bars(&bars, OPEN, OPEN + 5 * M1_NS).unwrap();
        assert_eq!(m3.len(), 1, "the second bucket [3, 6) has not ended");
        let first = m3[0];
        assert_eq!(
            (
                first.ts_ns(),
                first.open(),
                first.high(),
                first.low(),
                first.close(),
                first.volume()
            ),
            (OPEN, p(1000), p(1020), p(995), p(1010), 300)
        );
        assert_eq!(m3_bars(&bars, OPEN, OPEN + 6 * M1_NS).unwrap().len(), 2);
    }

    #[test]
    fn without_a_swing_low_the_line_is_the_vwap_under_its_buffer() {
        let mut bars = opening();
        bars.push(bar(5, 1006, 1019, 1005, 1018, 100));
        bars.push(bar(6, 1018, 1030, 1017, 1025, 300));
        let MomDecision::Fired(fired) = first_trigger(&bars, OPEN, OPEN).unwrap() else {
            panic!("fired");
        };
        let stop = invalidation(&bars, OPEN, &fired, &SwingParams::default())
            .unwrap()
            .expect("a line");
        assert_eq!(stop.kind, MomStopKind::VwapBuffer);
        let expected = (fired.vwap * 9_970.0 / 10_000.0).floor() as i64;
        assert_eq!(stop.invalidation, p(expected));
        assert!(stop.invalidation.raw() < fired.entry.raw());
    }

    /// SB-65 (lead 46): under a degraded volume a VWAP reclaim does not fire — nothing fired
    /// says `MOM_VWAP_DEGRADED` — while the opening-range breakout still does on prices, and
    /// without an M3 swing low no VWAP line is drawn.
    #[test]
    fn a_degraded_volume_fires_the_breakout_only_and_draws_no_vwap_line() {
        let open = 1_000 * M1_NS;
        let bar = |minute: i64, low: i64, high: i64, close: i64| {
            Bar::new(
                open + minute * M1_NS,
                Price::new(close, 0).expect("price"),
                Price::new(high, 0).expect("price"),
                Price::new(low, 0).expect("price"),
                Price::new(close, 0).expect("price"),
                100,
            )
            .expect("bar")
        };
        // A dip under the VWAP and a reclaim inside the opening range: a reclaim, no breakout.
        let reclaim = [
            bar(0, 100, 110, 108),
            bar(1, 99, 106, 100),
            bar(2, 100, 107, 106),
        ];
        assert!(matches!(
            first_trigger(&reclaim, open, open).expect("decision"),
            MomDecision::Fired(MomTrigger {
                kind: MomEntryKind::VwapReclaim,
                ..
            })
        ));
        assert_eq!(
            first_trigger_with(&reclaim, open, open, VwapUse::Degraded).expect("decision"),
            MomDecision::Unknown(MomUnknown::VwapDegraded)
        );
        assert_eq!(MomUnknown::VwapDegraded.code(), "MOM_VWAP_DEGRADED");
        // The range (high 110) broken after it is final: the breakout fires either way.
        let breakout = [
            bar(0, 100, 110, 108),
            bar(1, 104, 109, 107),
            bar(2, 104, 109, 108),
            bar(3, 104, 109, 108),
            bar(4, 104, 109, 109),
            bar(5, 105, 109, 109),
            bar(6, 108, 113, 112),
        ];
        let MomDecision::Fired(trigger) =
            first_trigger_with(&breakout, open, open, VwapUse::Degraded).expect("decision")
        else {
            panic!("the breakout fires on prices");
        };
        assert_eq!(trigger.kind, MomEntryKind::OrbHigh);
        let params = SwingParams::default();
        assert_eq!(
            invalidation_with(&breakout, open, &trigger, &params, VwapUse::Degraded).expect("line"),
            None,
            "no swing low yet, and no VWAP line under a degraded volume"
        );
        assert!(matches!(
            invalidation(&breakout, open, &trigger, &params).expect("line"),
            Some(MomStop {
                kind: MomStopKind::VwapBuffer,
                ..
            })
        ));
    }
}
