//! Support/resistance **zone list** over one timeframe's completed bars
//! (STR-24, `plan/STR.md`).
//!
//! The chart used to draw one support and one resistance line: the nearest
//! confirmed swing low below the last close and the nearest swing high above
//! it ([`nearest_swing_levels`](crate::structure::swings::nearest_swing_levels)).
//! This module keeps that very pivot rule ([`detect_confirmed_swings`], default
//! [`SwingParams`]) and widens it: every confirmed pivot becomes a price *zone*
//! with a history, and the zones are ranked on each side of the price.
//!
//! # Zone
//!
//! * **Birth.** A pivot exists only from its confirming bar on
//!   ([`ConfirmedSwing::confirmed_idx`](crate::structure::swings::ConfirmedSwing)).
//!   At that bar it either joins the nearest existing zone within
//!   `merge_atr × ATR` (distance 0 inside the box) or opens a new zone. ATR is
//!   the causal Wilder ATR at the confirming bar; without one (warm-up) the
//!   tolerance is 0 — exact containment only, never a guessed width.
//! * **Box.** A swing-low zone is `[low, low + w]`, a swing-high zone
//!   `[high − w, high]`: the pivot extreme is one edge, so the old single line
//!   is that edge of its box. `w` = the pivot bar's wick (low → body bottom,
//!   high → body top) clamped to `[min_width_atr, max_width_atr] × ATR` (ticks:
//!   min rounded up, max down); without ATR, `w` = the wick. A new box is cut
//!   back so it never overlaps an existing zone — zones are pairwise disjoint,
//!   so "the next zone below" is unambiguous.
//! * **Immutable.** `lo`, `hi`, `created_idx` (the pivot bar) and
//!   `confirmed_idx` never change after birth. A later pivot that joins the
//!   zone is appended to `pivots` (and to `sources`) without moving the box, so
//!   a box drawn from its birth never repaints its past. The fold is causal:
//!   the zones of `bars[..=k]` are exactly the zones of the whole series with
//!   `confirmed_idx <= k`, with the same immutable fields.
//!
//! # State (origin role = support for a swing low, resistance for a swing high)
//!
//! Evaluated on every completed bar after `confirmed_idx`, on closes:
//!
//! | from | condition | to |
//! |---|---|---|
//! | `ACTIVE` | close beyond the box against the origin role (support: `close < lo`; resistance: `close > hi`) | `BROKEN` |
//! | `BROKEN` | close beyond the box on the origin side (support: `close > hi`) — reclaimed | `ACTIVE` |
//! | `BROKEN` | after at least one bar that did not touch the box, a bar that touches it and still closes beyond against the origin role — the retest held from the other side | `FLIPPED` |
//! | `FLIPPED` | close beyond the box on the origin side | `ACTIVE` |
//!
//! Current role: `ACTIVE` = origin role, `FLIPPED` = the opposite role,
//! `BROKEN` = none (not support or resistance until retested or reclaimed).
//!
//! # Evidence
//!
//! * `touches` — touch *events* from the pivot bar through the last bar: a bar
//!   touches iff `high >= lo && low <= hi`, and a run of consecutive touching
//!   bars is one event (the pivot bar starts the first one) — the level map's
//!   own touch rule.
//! * `last_reaction` — the bar on which the latest touch run ended and the side
//!   price left on (`UP` = the bar's low above `hi`, `DOWN` = high below `lo`).
//!   A run that is still going is not a reaction yet.
//! * `sources` — `swing_low` / `swing_high` for the member pivots, plus every
//!   as-of [`KeyLevels`] coordinate ([`collect_levels`], the level map's very
//!   collection: prior high/low, weekly swing, moving average, trendline,
//!   detector levels …) within `merge_atr × ATR(as-of)` of the box. Those are
//!   as-of evidence: they belong to the last bar and are not part of the
//!   immutable box.
//! * `families` — distinct source families (`swing` + the level map's
//!   [`LevelFamily`](crate::structure::level_map::LevelFamily) labels): several
//!   coordinates of one family (or two pivots) count once, so one high is not
//!   inflated into several independent proofs.
//! * `strength = families + min(touches, touch_cap)` — a deterministic
//!   *display* weight for how much evidence sits at the zone. It is not a
//!   trading score, ranking key, probability or entry/stop input.
//!
//! # Ranking ([`ZoneSet`])
//!
//! * supports — zones whose current role is support, nearest first: `hi`
//!   descending (a zone price is inside comes first), then `lo` descending.
//!   [`ZoneSet::supports_below`] is the order a stop/ladder consumer reads
//!   "the next valid support below an entry zone" from (STR-24; wiring the stop
//!   to it is a separate, approved change — not this module).
//! * resistances — current role resistance, `lo` ascending then `hi`.
//! * broken — `BROKEN` zones, most recent break first.
//!
//! # Extension point (DAT-25)
//!
//! Order blocks, fair-value gaps, liquidity sweeps, equal highs/lows and
//! BOS/CHoCH are [`ZoneSource`] variants produced by
//! [`market_structure`](crate::structure::market_structure), each with its own
//! confirmation bar. They are observe-only until MEA-16 measures them: they
//! are attached in a separate evidence list and never change a zone built
//! here (box, state, sources, families, strength or ranking).

use serde::{Deserialize, Serialize};
use stock_domain::numeric::{Fixed, Price};

use crate::bar::{Bar, check_series, scale_factor};
use crate::error::KernelError;
use crate::indicators::{AtrValue, wilder_atr_prefixes};
use crate::structure::level_map::{KeyLevels, LevelSource, ZoneRole, collect_levels};
use crate::structure::swings::{SwingKind, SwingParams, detect_confirmed_swings};

/// Rule version of this module's output (bump on any change of a formula,
/// default or state transition).
pub const ZONE_RULE: &str = "sr-zones.2026-10-03.1";
/// Zones listed per side by default.
pub const DEFAULT_PER_SIDE: usize = 3;
/// Minimum box width, in ATRs (the level map's own `zone_min_width_atr`).
pub const DEFAULT_MIN_WIDTH_ATR: f64 = 0.25;
/// Maximum box width, in ATRs — a long-wick pivot bar does not become a band
/// half the chart high.
pub const DEFAULT_MAX_WIDTH_ATR: f64 = 0.5;
/// Pivot-to-zone and level-to-zone tolerance, in ATRs.
pub const DEFAULT_MERGE_ATR: f64 = 0.25;
/// Touch events counted into `strength` at most.
pub const DEFAULT_TOUCH_CAP: u32 = 5;

/// Zone parameters. Every value is a display/structure prior, not a measured
/// edge; [`ZONE_RULE`] names the set.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ZoneParams {
    /// Pivot rule — the default is the chart's existing swing rule.
    pub swing: SwingParams,
    /// Minimum box width in ATRs.
    pub min_width_atr: f64,
    /// Maximum box width in ATRs.
    pub max_width_atr: f64,
    /// Merge / attach tolerance in ATRs.
    pub merge_atr: f64,
    /// Zones listed per side.
    pub per_side: usize,
    /// Touch events counted into `strength` at most.
    pub touch_cap: u32,
}

impl Default for ZoneParams {
    fn default() -> Self {
        ZoneParams {
            swing: SwingParams::default(),
            min_width_atr: DEFAULT_MIN_WIDTH_ATR,
            max_width_atr: DEFAULT_MAX_WIDTH_ATR,
            merge_atr: DEFAULT_MERGE_ATR,
            per_side: DEFAULT_PER_SIDE,
            touch_cap: DEFAULT_TOUCH_CAP,
        }
    }
}

impl ZoneParams {
    /// Refuses a non-finite or negative width/tolerance, `min > max` and a
    /// zero `per_side`.
    pub fn validate(&self) -> Result<(), KernelError> {
        for (name, value) in [
            ("min_width_atr", self.min_width_atr),
            ("max_width_atr", self.max_width_atr),
            ("merge_atr", self.merge_atr),
        ] {
            if !value.is_finite() || value < 0.0 {
                return Err(KernelError::InvalidParameter {
                    name: "ZoneParams",
                    reason: format!("{name} must be finite and >= 0, got {value}"),
                });
            }
        }
        if self.min_width_atr > self.max_width_atr {
            return Err(KernelError::InvalidParameter {
                name: "ZoneParams",
                reason: format!(
                    "min_width_atr {} exceeds max_width_atr {}",
                    self.min_width_atr, self.max_width_atr
                ),
            });
        }
        if self.per_side == 0 {
            return Err(KernelError::InvalidParameter {
                name: "ZoneParams",
                reason: "per_side must be >= 1".to_string(),
            });
        }
        Ok(())
    }
}

/// Where a zone's evidence came from.
///
/// `#[non_exhaustive]`. [`build_zones`] produces only the swing and
/// `KeyLevels` sources. The DAT-25 market-structure sources (BOS/CHoCH,
/// sweep, equal highs/lows, order block, fair-value gap) are attached by
/// [`structure_zone_evidence`](crate::structure::market_structure::structure_zone_evidence)
/// into a **separate** list — observe-only, they never enter a zone's
/// `sources`, `families`, `strength` or ranking.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ZoneSource {
    /// A confirmed swing low on the zone's timeframe.
    SwingLow,
    /// A confirmed swing high on the zone's timeframe.
    SwingHigh,
    /// An as-of `KeyLevels` coordinate inside the tolerance band.
    Level(LevelSource),
    /// A break of structure through a pivot at the zone (DAT-25).
    Bos,
    /// A change of character through a pivot at the zone (DAT-25).
    Choch,
    /// A liquidity sweep of a pivot at the zone (DAT-25).
    LiquiditySweep,
    /// Equal highs at the zone (DAT-25).
    EqualHighs,
    /// Equal lows at the zone (DAT-25).
    EqualLows,
    /// A live order block overlapping the zone (DAT-25).
    OrderBlock,
    /// A live fair-value gap overlapping the zone (DAT-25).
    FairValueGap,
}

impl ZoneSource {
    /// Wire name (`swing_low`, `swing_high`, the `KeyLevels` field name, or
    /// the structure source's name).
    pub const fn name(self) -> &'static str {
        match self {
            ZoneSource::SwingLow => "swing_low",
            ZoneSource::SwingHigh => "swing_high",
            ZoneSource::Level(source) => source.name(),
            ZoneSource::Bos => "bos",
            ZoneSource::Choch => "choch",
            ZoneSource::LiquiditySweep => "liquidity_sweep",
            ZoneSource::EqualHighs => "equal_highs",
            ZoneSource::EqualLows => "equal_lows",
            ZoneSource::OrderBlock => "order_block",
            ZoneSource::FairValueGap => "fair_value_gap",
        }
    }

    /// Family the `families` count dedupes on.
    pub const fn family(self) -> &'static str {
        match self {
            ZoneSource::SwingLow | ZoneSource::SwingHigh => "swing",
            ZoneSource::Level(source) => source.family().label(),
            ZoneSource::Bos | ZoneSource::Choch => "structure_break",
            ZoneSource::LiquiditySweep => "sweep",
            ZoneSource::EqualHighs | ZoneSource::EqualLows => "equal_level",
            ZoneSource::OrderBlock => "order_block",
            ZoneSource::FairValueGap => "fair_value_gap",
        }
    }
}

/// A zone's state (module doc table).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ZoneState {
    /// Holding its origin role.
    Active,
    /// Closed through against its origin role, not yet reclaimed or retested.
    Broken,
    /// Broken, then retested from the other side and held: the opposite role.
    Flipped,
}

impl ZoneState {
    /// Wire code.
    pub const fn code(self) -> &'static str {
        match self {
            ZoneState::Active => "ACTIVE",
            ZoneState::Broken => "BROKEN",
            ZoneState::Flipped => "FLIPPED",
        }
    }
}

/// The side price left a zone on after a touch run.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ReactionDirection {
    /// Left above `hi`.
    Up,
    /// Left below `lo`.
    Down,
}

impl ReactionDirection {
    /// Wire code.
    pub const fn code(self) -> &'static str {
        match self {
            ReactionDirection::Up => "UP",
            ReactionDirection::Down => "DOWN",
        }
    }
}

/// One member pivot of a zone.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ZonePivot {
    /// Pivot bar.
    pub idx: usize,
    /// Confirming bar.
    pub confirmed_idx: usize,
    /// Low or high.
    pub kind: SwingKind,
    /// Pivot price.
    pub price: Price,
}

/// The latest touch run's end.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ZoneReaction {
    /// The first bar after the run (it no longer touched the box).
    pub idx: usize,
    /// Which side price left on.
    pub direction: ReactionDirection,
}

/// One support/resistance zone (module doc).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Zone {
    /// Creation order (0 = first zone born). An identity within one series.
    pub ordinal: usize,
    /// The founding pivot's kind: `Low` = support origin, `High` = resistance.
    pub origin: SwingKind,
    /// Box lower bound (immutable).
    pub lo: Price,
    /// Box upper bound (immutable).
    pub hi: Price,
    /// Founding pivot bar (immutable).
    pub created_idx: usize,
    /// Bar whose completion confirmed the founding pivot (immutable) — the
    /// zone does not exist before it.
    pub confirmed_idx: usize,
    /// Founding pivot first, then joined pivots in confirmation order.
    pub pivots: Vec<ZonePivot>,
    /// Touch events through the last bar.
    pub touches: u32,
    /// The latest finished touch run, if any.
    pub last_reaction: Option<ZoneReaction>,
    /// State as of the last bar.
    pub state: ZoneState,
    /// Bar of the latest state transition (`confirmed_idx` if none).
    pub state_since_idx: usize,
    /// Bar of the latest break (`ACTIVE`/`FLIPPED` → `BROKEN`), if any.
    pub broken_idx: Option<usize>,
    /// `BROKEN → FLIPPED` transitions so far.
    pub flips: u32,
    /// Distinct sources, by name.
    pub sources: Vec<ZoneSource>,
    /// Distinct source families.
    pub families: u32,
    /// `families + min(touches, touch_cap)` — display weight, not a score.
    pub strength: u32,
}

impl Zone {
    /// The role the zone currently plays; `None` while `BROKEN`.
    pub fn role(&self) -> Option<ZoneRole> {
        let origin = match self.origin {
            SwingKind::Low => ZoneRole::Support,
            SwingKind::High => ZoneRole::Resistance,
        };
        match self.state {
            ZoneState::Active => Some(origin),
            ZoneState::Broken => None,
            ZoneState::Flipped => Some(match origin {
                ZoneRole::Support => ZoneRole::Resistance,
                _ => ZoneRole::Support,
            }),
        }
    }
}

/// Every zone of one series as of its last bar, and the rankings.
#[derive(Clone, Debug, PartialEq)]
pub struct ZoneSet {
    /// All zones in creation order (including broken ones).
    pub zones: Vec<Zone>,
    /// Index of the last bar (`None` for an empty series).
    pub as_of_idx: Option<usize>,
    /// Close of the last bar.
    pub as_of_close: Option<Price>,
    /// Causal ATR at the last bar (`None` in warm-up) — the as-of tolerance base.
    pub atr: Option<AtrValue>,
    /// The parameters used.
    pub params: ZoneParams,
}

impl ZoneSet {
    /// Zones currently acting as support, nearest first (`hi` desc, `lo` desc).
    pub fn supports(&self) -> Vec<&Zone> {
        let mut out: Vec<&Zone> = self
            .zones
            .iter()
            .filter(|z| z.role() == Some(ZoneRole::Support))
            .collect();
        out.sort_by(|a, b| {
            b.hi.raw()
                .cmp(&a.hi.raw())
                .then_with(|| b.lo.raw().cmp(&a.lo.raw()))
                .then_with(|| a.ordinal.cmp(&b.ordinal))
        });
        out
    }

    /// Zones currently acting as resistance, nearest first (`lo` asc, `hi` asc).
    pub fn resistances(&self) -> Vec<&Zone> {
        let mut out: Vec<&Zone> = self
            .zones
            .iter()
            .filter(|z| z.role() == Some(ZoneRole::Resistance))
            .collect();
        out.sort_by(|a, b| {
            a.lo.raw()
                .cmp(&b.lo.raw())
                .then_with(|| a.hi.raw().cmp(&b.hi.raw()))
                .then_with(|| a.ordinal.cmp(&b.ordinal))
        });
        out
    }

    /// `BROKEN` zones, most recent break first.
    pub fn broken(&self) -> Vec<&Zone> {
        let mut out: Vec<&Zone> = self
            .zones
            .iter()
            .filter(|z| z.state == ZoneState::Broken)
            .collect();
        out.sort_by(|a, b| {
            b.broken_idx
                .cmp(&a.broken_idx)
                .then_with(|| a.ordinal.cmp(&b.ordinal))
        });
        out
    }

    /// Valid supports entirely below `price` (`hi < price`), nearest first —
    /// "the next support below an entry zone" is
    /// `supports_below(entry_zone.lo).first()`.
    pub fn supports_below(&self, price: Price) -> Vec<&Zone> {
        self.supports()
            .into_iter()
            .filter(|z| z.hi.raw() < price.raw())
            .collect()
    }
}

/// `value` price units → ticks at `sf`, rounded up (`ceil`) or down.
fn ticks(value: f64, sf: f64, up: bool) -> Result<i64, KernelError> {
    let scaled = value * sf;
    if !scaled.is_finite() {
        return Err(KernelError::NonFinite("zone width"));
    }
    let rounded = if up { scaled.ceil() } else { scaled.floor() };
    if !(0.0..9.0e18).contains(&rounded) {
        return Err(KernelError::Overflow);
    }
    Ok(rounded as i64)
}

/// Tick distance from `price` to `[lo, hi]` (0 inside).
fn distance(price: i64, lo: i64, hi: i64) -> i64 {
    if price < lo {
        lo - price
    } else if price > hi {
        price - hi
    } else {
        0
    }
}

fn price(raw: i64, scale: u8) -> Result<Price, KernelError> {
    Fixed::new(raw, scale).map_err(KernelError::from)
}

/// Touch events, the latest reaction and the state machine over `bars`
/// (module doc), from the zone's pivot bar through the last bar.
fn evolve(zone: &mut Zone, bars: &[Bar]) -> Result<(), KernelError> {
    let (lo, hi) = (zone.lo.raw(), zone.hi.raw());
    let mut touches: u32 = 0;
    let mut previous = false;
    let mut reaction: Option<ZoneReaction> = None;
    let mut state = ZoneState::Active;
    let mut since = zone.confirmed_idx;
    let mut broken: Option<usize> = None;
    let mut flips: u32 = 0;
    let mut departed = false;
    for (i, bar) in bars.iter().enumerate().skip(zone.created_idx) {
        let touched = bar.high().raw() >= lo && bar.low().raw() <= hi;
        if touched && !previous {
            touches = touches.checked_add(1).ok_or(KernelError::Overflow)?;
        }
        if !touched && previous {
            reaction = Some(ZoneReaction {
                idx: i,
                direction: if bar.low().raw() > hi {
                    ReactionDirection::Up
                } else {
                    ReactionDirection::Down
                },
            });
        }
        previous = touched;
        if i <= zone.confirmed_idx {
            continue;
        }
        let close = bar.close().raw();
        let (against, reclaimed) = match zone.origin {
            SwingKind::Low => (close < lo, close > hi),
            SwingKind::High => (close > hi, close < lo),
        };
        match state {
            ZoneState::Active => {
                if against {
                    state = ZoneState::Broken;
                    since = i;
                    broken = Some(i);
                    departed = false;
                }
            }
            ZoneState::Broken => {
                if reclaimed {
                    state = ZoneState::Active;
                    since = i;
                } else if departed && touched && against {
                    state = ZoneState::Flipped;
                    since = i;
                    flips = flips.checked_add(1).ok_or(KernelError::Overflow)?;
                } else if !touched {
                    departed = true;
                }
            }
            ZoneState::Flipped => {
                if reclaimed {
                    state = ZoneState::Active;
                    since = i;
                }
            }
        }
    }
    zone.touches = touches;
    zone.last_reaction = reaction;
    zone.state = state;
    zone.state_since_idx = since;
    zone.broken_idx = broken;
    zone.flips = flips;
    Ok(())
}

/// The zone list of `bars` (completed bars of one timeframe, oldest first) as
/// of its last bar — module doc for every rule.
///
/// `key_levels` (optional, on the bars' scale) are attached as as-of sources;
/// they never create a zone and never move a box. An empty series gives an
/// empty set.
pub fn build_zones(
    bars: &[Bar],
    key_levels: Option<&KeyLevels>,
    params: Option<&ZoneParams>,
) -> Result<ZoneSet, KernelError> {
    let p = params.copied().unwrap_or_default();
    p.validate()?;
    check_series(bars)?;
    let Some(last) = bars.last() else {
        return Ok(ZoneSet {
            zones: Vec::new(),
            as_of_idx: None,
            as_of_close: None,
            atr: None,
            params: p,
        });
    };
    let scale = last.price_scale();
    if let Some(kl) = key_levels
        && kl.scale() != scale
    {
        return Err(KernelError::MixedScale {
            left: scale,
            right: kl.scale(),
        });
    }
    let sf = scale_factor(scale);
    let atr = wilder_atr_prefixes(bars, p.swing.atr_period)?;
    let pivots = detect_confirmed_swings(bars, &p.swing, None)?;

    // ── birth: pivots in confirmation order ──
    let mut zones: Vec<Zone> = Vec::new();
    for confirmed in &pivots {
        let swing = confirmed.swing;
        let atr_c = atr[confirmed.confirmed_idx];
        let tol = match atr_c {
            Some(a) => ticks(a.stat() * p.merge_atr, sf, false)?,
            None => 0,
        };
        let at = swing.price.raw();
        let member = ZonePivot {
            idx: swing.idx,
            confirmed_idx: confirmed.confirmed_idx,
            kind: swing.kind,
            price: swing.price,
        };
        let mut nearest: Option<(i64, usize)> = None;
        for (k, zone) in zones.iter().enumerate() {
            let d = distance(at, zone.lo.raw(), zone.hi.raw());
            if d <= tol && nearest.is_none_or(|(best, _)| d < best) {
                nearest = Some((d, k));
            }
        }
        if let Some((_, k)) = nearest {
            zones[k].pivots.push(member);
            continue;
        }
        let bar = &bars[swing.idx];
        let (min_w, max_w) = match atr_c {
            Some(a) => {
                let min_w = ticks(a.stat() * p.min_width_atr, sf, true)?;
                let max_w = ticks(a.stat() * p.max_width_atr, sf, false)?.max(min_w);
                (min_w, max_w)
            }
            None => (0, i64::MAX),
        };
        let (open, close) = (bar.open().raw(), bar.close().raw());
        let (lo, hi) = match swing.kind {
            SwingKind::Low => {
                let wick = open.min(close) - at;
                let mut hi = at
                    .checked_add(wick.clamp(min_w, max_w))
                    .ok_or(KernelError::Overflow)?;
                for zone in &zones {
                    if zone.lo.raw() > at {
                        hi = hi.min(zone.lo.raw() - 1);
                    }
                }
                (at, hi)
            }
            SwingKind::High => {
                let wick = at - open.max(close);
                let mut lo = at
                    .checked_sub(wick.clamp(min_w, max_w))
                    .ok_or(KernelError::Overflow)?;
                for zone in &zones {
                    if zone.hi.raw() < at {
                        lo = lo.max(zone.hi.raw() + 1);
                    }
                }
                (lo, at)
            }
        };
        zones.push(Zone {
            ordinal: zones.len(),
            origin: swing.kind,
            lo: price(lo, scale)?,
            hi: price(hi, scale)?,
            created_idx: swing.idx,
            confirmed_idx: confirmed.confirmed_idx,
            pivots: vec![member],
            touches: 0,
            last_reaction: None,
            state: ZoneState::Active,
            state_since_idx: confirmed.confirmed_idx,
            broken_idx: None,
            flips: 0,
            sources: Vec::new(),
            families: 0,
            strength: 0,
        });
    }

    // ── history and as-of evidence ──
    let as_of_atr = atr[bars.len() - 1];
    let as_of_tol = match as_of_atr {
        Some(a) => ticks(a.stat() * p.merge_atr, sf, false)?,
        None => 0,
    };
    let levels = match key_levels {
        Some(kl) => collect_levels(kl, None)?,
        None => Vec::new(),
    };
    for zone in &mut zones {
        evolve(zone, bars)?;
        let mut sources: Vec<ZoneSource> = zone
            .pivots
            .iter()
            .map(|m| match m.kind {
                SwingKind::Low => ZoneSource::SwingLow,
                SwingKind::High => ZoneSource::SwingHigh,
            })
            .collect();
        for level in &levels {
            if distance(level.price.raw(), zone.lo.raw(), zone.hi.raw()) <= as_of_tol {
                sources.push(ZoneSource::Level(level.source));
            }
        }
        sources.sort_by(|a, b| a.name().cmp(b.name()));
        sources.dedup();
        let mut families: Vec<&'static str> = sources.iter().map(|s| s.family()).collect();
        families.sort_unstable();
        families.dedup();
        zone.families = u32::try_from(families.len()).map_err(|_| KernelError::Overflow)?;
        zone.strength = zone
            .families
            .checked_add(zone.touches.min(p.touch_cap))
            .ok_or(KernelError::Overflow)?;
        zone.sources = sources;
    }
    Ok(ZoneSet {
        zones,
        as_of_idx: Some(bars.len() - 1),
        as_of_close: Some(last.close()),
        atr: as_of_atr,
        params: p,
    })
}
