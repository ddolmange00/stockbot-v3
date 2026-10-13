//! Level engine — support/resistance **bands** that show what lines up there
//! (STR-32 §1-1, the `STRUCTURE.CONFLUENCE` kernel; WP4a).
//!
//! No fixed N-bar window is a level (owner 2026-10-12 23:5x: "어중간하게 일봉 7일
//! 뭐 이딴식으로 하지말고 확실한 근거있는 구간으로"). Every band is built from
//! **evidence** that has its own reason to be a level, on several timeframes,
//! and carries the list of what it holds.
//!
//! # Evidence ([`Evidence`], [`EvidenceKind`])
//!
//! | # | evidence | producer here | TF |
//! |---|---|---|---|
//! | E1/E6 | a pivot zone of [`zones`](crate::structure::zones) — its box, touches, state (incl. the flip) — plus the founding pivot's reaction | [`zone_evidence`] | W1·D1·H1·M15 (HOT) |
//! | E2 | volume profile POC / VAH / VAL / HVN / LVN | [`profile_evidence`] | the window's |
//! | E3 | anchored VWAP | [`anchored_vwap`] → [`point_evidence`] | D1 anchor, M1 bars |
//! | E4 | prior day / week / month high-low-close, unfilled gap edges, 52-week high, all-time high | [`period_evidence`] | D1 |
//! | E5 | EMA10·21, SMA50·150·200 (D1), SMA10·30 (W1), each with its slope | [`ma_evidence`] | D1·W1 |
//!
//! The zones run per timeframe with the one shared pivot table
//! ([`pivot_params`](crate::structure::swings::pivot_params)); the caller builds
//! each [`ZoneSet`] with it and hands it over with the same bars.
//!
//! # Bands ([`build_bands`])
//!
//! Evidence is sorted by its lower edge and folded greedily. An item whose box
//! reaches into the open band (its `lo` at or below the band's upper edge so
//! far) is the same place and joins, the band covering its box. Across a gap,
//! an item joins when its `lo` is within the tolerance of the band's **first**
//! member's `hi` (first-member anchoring, as [`cluster_levels`]
//! (crate::structure::cluster::cluster_levels) — no transitive drift across
//! gaps). The band is the union of its members' boxes (a zone box already
//! spans the pivot's wick), so bands never overlap, nest, or reach into the
//! band holding the price (lead 6e 2026-10-14: a box inside a band that a
//! wide later member had stretched used to open a band of its own inside it —
//! a "resistance" within the band holding the price). The tolerance has two
//! preregistered modes ([`BandWidth`];
//! the data decides between them, lead 46 2026-10-13):
//!
//! * [`BandWidth::Single`] — `max(0.5 × D1-ATR, 3 ticks)` for everything
//!   (§1-1 as written);
//! * [`BandWidth::PerTf`] — each item's own timeframe ATR × k, capped at
//!   `cap × D1-ATR`, at least 3 ticks — an H1 swing next to a D1 level stays
//!   its own band unless it is within half an hourly ATR of it. Of two items
//!   the smaller tolerance applies: the finer item must be near on its own
//!   scale (with one width for all, as in `Single`, the two are equal).
//!
//! # Strength (display and ordering only, until measured)
//!
//! `strength = Σ kind_weight × tf_weight × touch_mult × reaction_mult × recency`
//! over the band's evidence, every factor a preregistered `[U]` prior on
//! [`kind_weight`], [`tf_weight`], [`touch_mult`], [`reaction_mult`],
//! [`recency`] — never tuned on outcomes. It orders bands and is shown; it is
//! not a trading score, a gate or a size input (STR-32 §6-1).
//!
//! # State ([`BandState`])
//!
//! From the band's zone members: any `FLIPPED` → `Flipped`; else any `ACTIVE`
//! → `Tested(n)` with `n` the most touches (`Untested` when no zone was
//! touched after its pivot); all zones `BROKEN` → `Broken`. A band with no zone
//! member (a moving average, a profile level alone) is `Untested`: v0 judges
//! breaks on zones only.
//!
//! # Time
//!
//! Every producer reads completed bars only and the latest bar is the as-of;
//! the bands of `bars[..=k]` depend on nothing after `k`.

use std::collections::BTreeSet;

use chrono::{Datelike, NaiveDate};
use serde::Serialize;
use stock_domain::market::MarketId;
use stock_domain::numeric::{Fixed, Price};

use crate::bar::{Bar, check_series, scale_factor};
use crate::calendar::session::{local_datetime, market_tz};
use crate::error::KernelError;
use crate::indicators::{AtrValue, avg_volume, ema_series, sma, wilder_atr};
use crate::structure::swings::{
    ConfirmedSwing, PivotTimeframe, SwingKind, detect_confirmed_swings, pivot_params,
};
use crate::structure::volume_profile::{ProfileLevels, VolumeNode};
use crate::structure::zones::{ZoneParams, ZoneSet, ZoneState, build_zones};

/// Rule label carried by every band set.
pub const LEVEL_ENGINE_RULE: &str = "level-engine.v0";

/// What a piece of evidence is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
pub enum EvidenceKind {
    /// A pivot zone (E1/E6).
    Zone,
    /// Volume-profile point of control (E2).
    Poc,
    /// Value-area high (E2).
    Vah,
    /// Value-area low (E2).
    Val,
    /// High-volume node (E2).
    Hvn,
    /// Low-volume node (E2) — a thin area price tends to cross, not a wall.
    Lvn,
    /// Anchored VWAP (E3).
    AnchoredVwap,
    /// Prior period's high (E4).
    PriorHigh,
    /// Prior period's low (E4).
    PriorLow,
    /// Prior period's close (E4).
    PriorClose,
    /// An edge of an unfilled gap (E4).
    GapEdge,
    /// 52-week high (E4).
    High52w,
    /// Highest high of the whole history given (E4).
    HighAllTime,
    /// A moving average (E5).
    MovingAverage,
    /// The session VWAP (intraday, `structure::intraday_bands`).
    SessionVwap,
    /// A ±1σ / ±2σ band around the session VWAP (intraday).
    VwapBand,
    /// An edge of a completed 5/15/30-minute opening range (intraday).
    OpeningRange,
    /// The level of the latest live M15 swing break, BOS or CHoCH (intraday).
    StructureBreak,
}

impl EvidenceKind {
    /// Wire code.
    pub const fn code(self) -> &'static str {
        match self {
            EvidenceKind::Zone => "ZONE",
            EvidenceKind::Poc => "POC",
            EvidenceKind::Vah => "VAH",
            EvidenceKind::Val => "VAL",
            EvidenceKind::Hvn => "HVN",
            EvidenceKind::Lvn => "LVN",
            EvidenceKind::AnchoredVwap => "AVWAP",
            EvidenceKind::PriorHigh => "PRIOR_HIGH",
            EvidenceKind::PriorLow => "PRIOR_LOW",
            EvidenceKind::PriorClose => "PRIOR_CLOSE",
            EvidenceKind::GapEdge => "GAP_EDGE",
            EvidenceKind::High52w => "HIGH_52W",
            EvidenceKind::HighAllTime => "HIGH_ALL_TIME",
            EvidenceKind::MovingAverage => "MA",
            EvidenceKind::SessionVwap => "SESSION_VWAP",
            EvidenceKind::VwapBand => "VWAP_BAND",
            EvidenceKind::OpeningRange => "OPENING_RANGE",
            EvidenceKind::StructureBreak => "STRUCTURE_BREAK",
        }
    }
}

/// One reason for a price area to be a level.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Evidence {
    /// Timeframe it was read on.
    pub tf: PivotTimeframe,
    /// What it is.
    pub kind: EvidenceKind,
    /// Lower edge (a point level has `lo == hi`).
    pub lo: Price,
    /// Upper edge.
    pub hi: Price,
    /// Its timeframe's ATR as of the last bar ([`BandWidth::PerTf`]); `None`
    /// in warm-up — the D1 ATR stands in. Not serialized: an input of the
    /// fold, not part of what a band states.
    #[serde(skip)]
    pub tf_atr: Option<AtrValue>,
    /// Touch events (zones; 0 otherwise).
    pub touches: u32,
    /// The founding pivot's reaction in ATRs of its timeframe (zones).
    pub reaction_atr: Option<f64>,
    /// Zone state (zones).
    pub state: Option<ZoneState>,
    /// Bars of its timeframe since it formed.
    pub age_bars: Option<u32>,
    /// Slope over the last [`MA_SLOPE_BARS`] bars, parts per million (moving averages).
    pub slope_ppm: Option<i64>,
    /// Human-readable label (`zone#3`, `SMA200`, `POC:60s`, `prior_week_high`…).
    pub label: String,
}

impl Evidence {
    /// A point level (`lo == hi`) with no zone fields.
    pub fn point(
        tf: PivotTimeframe,
        kind: EvidenceKind,
        price: Price,
        tf_atr: Option<AtrValue>,
        age_bars: Option<u32>,
        label: impl Into<String>,
    ) -> Evidence {
        Evidence {
            tf,
            kind,
            lo: price,
            hi: price,
            tf_atr,
            touches: 0,
            reaction_atr: None,
            state: None,
            age_bars,
            slope_ppm: None,
            label: label.into(),
        }
    }
}

// ── preregistered weights ([U] priors, STR-32 §1-1) ──────────────────────────

/// Weight of an evidence kind.
pub const fn kind_weight(kind: EvidenceKind) -> f64 {
    match kind {
        EvidenceKind::Zone | EvidenceKind::Poc => 1.0,
        EvidenceKind::High52w | EvidenceKind::HighAllTime => 0.8,
        EvidenceKind::Vah
        | EvidenceKind::Val
        | EvidenceKind::Hvn
        | EvidenceKind::AnchoredVwap
        | EvidenceKind::PriorHigh
        | EvidenceKind::PriorLow
        | EvidenceKind::SessionVwap => 0.6,
        EvidenceKind::GapEdge | EvidenceKind::MovingAverage | EvidenceKind::StructureBreak => 0.5,
        EvidenceKind::PriorClose | EvidenceKind::OpeningRange => 0.4,
        EvidenceKind::Lvn | EvidenceKind::VwapBand => 0.3,
    }
}

/// Weight of a timeframe: W1 > D1 > H1 > M15 > M3.
pub const fn tf_weight(tf: PivotTimeframe) -> f64 {
    match tf {
        PivotTimeframe::W1 => 4.0,
        PivotTimeframe::D1 => 3.0,
        PivotTimeframe::H1 => 2.0,
        PivotTimeframe::M15 => 1.0,
        PivotTimeframe::M3 => 0.5,
    }
}

/// `1 + 0.25 × min(touches − 1, 4)`: each test after the pivot adds a quarter,
/// at most double.
pub fn touch_mult(touches: u32) -> f64 {
    1.0 + 0.25 * f64::from(touches.saturating_sub(1).min(4))
}

/// `1 + 0.25 × min(reaction, 4)`: a pivot that moved price 4 ATRs doubles.
pub fn reaction_mult(reaction_atr: Option<f64>) -> f64 {
    reaction_atr.map_or(1.0, |r| 1.0 + 0.25 * r.clamp(0.0, 4.0))
}

/// Half-life of evidence age, in bars of its timeframe: W1 52 (a year), D1
/// 120 (half a year), H1 140 (about 20 sessions), M15 130 (about 5 sessions),
/// M3 650 (about 5 KR sessions).
pub const fn half_life_bars(tf: PivotTimeframe) -> u32 {
    match tf {
        PivotTimeframe::W1 => 52,
        PivotTimeframe::D1 => 120,
        PivotTimeframe::H1 => 140,
        PivotTimeframe::M15 => 130,
        PivotTimeframe::M3 => 650,
    }
}

/// `0.5 ^ (age / half_life)`; 1 without an age.
pub fn recency(tf: PivotTimeframe, age_bars: Option<u32>) -> f64 {
    age_bars.map_or(1.0, |age| {
        0.5f64.powf(f64::from(age) / f64::from(half_life_bars(tf)))
    })
}

/// The contribution of one piece of evidence to its band's strength.
pub fn evidence_strength(e: &Evidence) -> f64 {
    kind_weight(e.kind)
        * tf_weight(e.tf)
        * touch_mult(e.touches)
        * reaction_mult(e.reaction_atr)
        * recency(e.tf, e.age_bars)
}

// ── bands ────────────────────────────────────────────────────────────────────

/// How far apart two pieces of evidence may be and still form one band.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub enum BandWidth {
    /// `max(d1_atr_mult × D1-ATR, min_ticks × tick)` for every item.
    Single {
        /// D1-ATR multiple (§1-1: 0.5).
        d1_atr_mult: f64,
        /// Floor in ticks (§1-1: 3).
        min_ticks: u32,
    },
    /// Each item: `min(k × its TF ATR, cap × D1-ATR)`, at least `min_ticks`.
    PerTf {
        /// Multiple of the item's own timeframe ATR.
        k: f64,
        /// Cap as a D1-ATR multiple.
        cap_d1_atr_mult: f64,
        /// Floor in ticks.
        min_ticks: u32,
    },
}

impl BandWidth {
    /// §1-1 as written: `max(0.5 × D1-ATR, 3 ticks)`.
    pub const SINGLE: BandWidth = BandWidth::Single {
        d1_atr_mult: 0.5,
        min_ticks: 3,
    };
    /// The per-timeframe alternative (STR-32 §6-1 idea): half its own ATR,
    /// capped at one D1-ATR, at least 3 ticks.
    pub const PER_TF: BandWidth = BandWidth::PerTf {
        k: 0.5,
        cap_d1_atr_mult: 1.0,
        min_ticks: 3,
    };

    /// Wire code.
    pub const fn code(self) -> &'static str {
        match self {
            BandWidth::Single { .. } => "SINGLE",
            BandWidth::PerTf { .. } => "PER_TF",
        }
    }

    fn validate(&self) -> Result<(), KernelError> {
        let (mult, extra) = match *self {
            BandWidth::Single { d1_atr_mult, .. } => (d1_atr_mult, 0.0),
            BandWidth::PerTf {
                k, cap_d1_atr_mult, ..
            } => (k, cap_d1_atr_mult),
        };
        for (name, v) in [("multiple", mult), ("cap", extra)] {
            if !v.is_finite() || v < 0.0 {
                return Err(KernelError::InvalidParameter {
                    name,
                    reason: format!("must be finite and >= 0, got {v}"),
                });
            }
        }
        Ok(())
    }

    /// Tolerance of one item in raw ticks (rounded up).
    fn tolerance(&self, e: &Evidence, d1_atr: AtrValue, tick_raw: i64) -> i64 {
        let unit = scale_factor(d1_atr.price_scale());
        let (raw, min_ticks) = match *self {
            BandWidth::Single {
                d1_atr_mult,
                min_ticks,
            } => (d1_atr_mult * d1_atr.stat() * unit, min_ticks),
            BandWidth::PerTf {
                k,
                cap_d1_atr_mult,
                min_ticks,
            } => {
                let own = e.tf_atr.unwrap_or(d1_atr).stat();
                (
                    (k * own).min(cap_d1_atr_mult * d1_atr.stat()) * unit,
                    min_ticks,
                )
            }
        };
        (raw.ceil() as i64).max(i64::from(min_ticks) * tick_raw)
    }
}

/// Where a band sits against the price it was built for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
pub enum BandSide {
    /// Entirely below.
    Below,
    /// Entirely above.
    Above,
    /// The price is inside it.
    Inside,
}

/// Band state (module doc).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
pub enum BandState {
    /// No zone member was touched after its pivot (or no zone member).
    Untested,
    /// Holding, tested this many times (the most touches of a member zone).
    Tested(u32),
    /// Every zone member is broken.
    Broken,
    /// A zone member was broken and held from the other side: the role flipped.
    Flipped,
}

impl BandState {
    /// Wire code.
    pub const fn code(self) -> &'static str {
        match self {
            BandState::Untested => "UNTESTED",
            BandState::Tested(_) => "TESTED",
            BandState::Broken => "BROKEN",
            BandState::Flipped => "FLIPPED",
        }
    }
}

/// One support/resistance band.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Band {
    /// Lower edge.
    pub lo: Price,
    /// Upper edge.
    pub hi: Price,
    /// Against the price.
    pub side: BandSide,
    /// Σ [`evidence_strength`].
    pub strength: f64,
    /// State.
    pub state: BandState,
    /// Distinct timeframes among the evidence, longest first.
    pub tfs: Vec<PivotTimeframe>,
    /// The evidence, as folded (by `lo`, then `hi`).
    pub evidence: Vec<Evidence>,
}

/// The bands around one price.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct BandSet {
    /// Rule label ([`LEVEL_ENGINE_RULE`]).
    pub rule: &'static str,
    /// The width mode used.
    pub width: BandWidth,
    /// The price the sides are judged against.
    pub price: Price,
    /// Bands below, strongest first (ties: nearest first).
    pub below: Vec<Band>,
    /// Bands above, strongest first (ties: nearest first).
    pub above: Vec<Band>,
    /// Bands the price is inside, strongest first.
    pub inside: Vec<Band>,
}

impl BandSet {
    /// The bands below the price, nearest first (`hi` descending, then `lo`
    /// descending) — the order a stop or a ladder walks them in.
    pub fn supports_nearest(&self) -> Vec<&Band> {
        let mut bands: Vec<&Band> = self.below.iter().collect();
        bands.sort_by_key(|b| std::cmp::Reverse((b.hi.raw(), b.lo.raw())));
        bands
    }

    /// The bands above the price, nearest first (`lo` ascending, then `hi`
    /// ascending) — the order a target walks them in.
    pub fn resistances_nearest(&self) -> Vec<&Band> {
        let mut bands: Vec<&Band> = self.above.iter().collect();
        bands.sort_by_key(|a| (a.lo.raw(), a.hi.raw()));
        bands
    }
}

/// Folds `evidence` into bands around `price` (module doc, "Bands").
///
/// `d1_atr` is the instrument's daily ATR as of the last completed day and
/// `tick` the market tick at `price`; both share `price`'s scale, as does
/// every evidence edge. No evidence is no band, never a made-up one.
pub fn build_bands(
    price: Price,
    d1_atr: AtrValue,
    tick: Fixed,
    evidence: &[Evidence],
    width: BandWidth,
) -> Result<BandSet, KernelError> {
    width.validate()?;
    let scale = price.scale();
    for s in [d1_atr.price_scale(), tick.scale()] {
        if s != scale {
            return Err(KernelError::MixedScale {
                left: scale,
                right: s,
            });
        }
    }
    if tick.raw() <= 0 {
        return Err(KernelError::InvalidParameter {
            name: "tick",
            reason: format!("must be positive, got {}", tick.raw()),
        });
    }
    for e in evidence {
        if e.lo.scale() != scale || e.hi.scale() != scale {
            return Err(KernelError::MixedScale {
                left: scale,
                right: e.lo.scale().max(e.hi.scale()),
            });
        }
        if e.lo.raw() > e.hi.raw() {
            return Err(KernelError::InvalidParameter {
                name: "evidence",
                reason: format!("{}: lo {} above hi {}", e.label, e.lo.raw(), e.hi.raw()),
            });
        }
    }
    let mut items: Vec<&Evidence> = evidence.iter().collect();
    items.sort_by(|a, b| {
        (a.lo.raw(), a.hi.raw(), a.tf, a.kind, &a.label).cmp(&(
            b.lo.raw(),
            b.hi.raw(),
            b.tf,
            b.kind,
            &b.label,
        ))
    });

    // Each band's members and the upper edge of their union so far.
    let mut groups: Vec<(Vec<&Evidence>, i64)> = Vec::new();
    for e in items {
        if let Some((group, hi)) = groups.last_mut() {
            // A box reaching into the open band is the same place: it joins and the band
            // covers it (module doc, "Bands").
            if e.lo.raw() <= *hi {
                *hi = (*hi).max(e.hi.raw());
                group.push(e);
                continue;
            }
            let first = group[0];
            let tol = width
                .tolerance(first, d1_atr, tick.raw())
                .min(width.tolerance(e, d1_atr, tick.raw()));
            if e.lo.raw() - first.hi.raw() <= tol {
                *hi = (*hi).max(e.hi.raw());
                group.push(e);
                continue;
            }
        }
        groups.push((vec![e], e.hi.raw()));
    }

    let mut set = BandSet {
        rule: LEVEL_ENGINE_RULE,
        width,
        price,
        below: Vec::new(),
        above: Vec::new(),
        inside: Vec::new(),
    };
    for (group, _) in groups {
        let lo = group.iter().map(|e| e.lo.raw()).min().unwrap_or(0);
        let hi = group.iter().map(|e| e.hi.raw()).max().unwrap_or(0);
        let side = if hi < price.raw() {
            BandSide::Below
        } else if lo > price.raw() {
            BandSide::Above
        } else {
            BandSide::Inside
        };
        let tfs: BTreeSet<PivotTimeframe> = group.iter().map(|e| e.tf).collect();
        let band = Band {
            lo: Fixed::new(lo, scale)?,
            hi: Fixed::new(hi, scale)?,
            side,
            strength: group.iter().copied().map(evidence_strength).sum(),
            state: band_state(&group),
            tfs: tfs.into_iter().rev().collect(),
            evidence: group.into_iter().cloned().collect(),
        };
        match side {
            BandSide::Below => set.below.push(band),
            BandSide::Above => set.above.push(band),
            BandSide::Inside => set.inside.push(band),
        }
    }
    let p = price.raw();
    let distance = |b: &Band| (b.lo.raw() - p).abs().min((b.hi.raw() - p).abs());
    for side in [&mut set.below, &mut set.above, &mut set.inside] {
        side.sort_by(|a, b| {
            b.strength
                .total_cmp(&a.strength)
                .then_with(|| distance(a).cmp(&distance(b)))
                .then_with(|| a.lo.raw().cmp(&b.lo.raw()))
        });
    }
    Ok(set)
}

fn band_state(group: &[&Evidence]) -> BandState {
    let zones: Vec<&&Evidence> = group.iter().filter(|e| e.state.is_some()).collect();
    if zones.is_empty() {
        return BandState::Untested;
    }
    if zones.iter().any(|e| e.state == Some(ZoneState::Flipped)) {
        return BandState::Flipped;
    }
    let holding: Vec<&&&Evidence> = zones
        .iter()
        .filter(|e| e.state == Some(ZoneState::Active))
        .collect();
    if holding.is_empty() {
        return BandState::Broken;
    }
    // A zone's pivot bar starts its first touch run; a test is a later one.
    let tests = holding
        .iter()
        .map(|e| e.touches.saturating_sub(1))
        .max()
        .unwrap_or(0);
    if tests == 0 {
        BandState::Untested
    } else {
        BandState::Tested(tests)
    }
}

// ── evidence producers ───────────────────────────────────────────────────────

/// E1/E6: one piece of evidence per zone of `zones` (built over `bars` with
/// `pivot_params(tf)`), its box, touches, state, age, and the founding pivot's
/// reaction: the move to the next opposite confirmed pivot (or, for the last
/// pivot, to the extreme since) in ATRs as of the last bar.
pub fn zone_evidence(
    tf: PivotTimeframe,
    zones: &ZoneSet,
    bars: &[Bar],
) -> Result<Vec<Evidence>, KernelError> {
    check_series(bars)?;
    let Some(last_idx) = zones.as_of_idx else {
        return Ok(Vec::new());
    };
    if last_idx + 1 != bars.len() {
        return Err(KernelError::InvalidParameter {
            name: "bars",
            reason: format!(
                "zones were built over {} bars, {} given",
                last_idx + 1,
                bars.len()
            ),
        });
    }
    let swings = detect_confirmed_swings(bars, &zones.params.swing, None)?;
    let atr = zones.atr.map(|a| a.stat());
    let unit = bars.last().map_or(1.0, |b| scale_factor(b.price_scale()));
    let mut out = Vec::with_capacity(zones.zones.len());
    for zone in &zones.zones {
        let reaction = atr.and_then(|a| {
            pivot_reaction(&swings, bars, zone.created_idx).map(|ticks| ticks / unit / a)
        });
        out.push(Evidence {
            tf,
            kind: EvidenceKind::Zone,
            lo: zone.lo,
            hi: zone.hi,
            tf_atr: zones.atr,
            touches: zone.touches,
            reaction_atr: reaction,
            state: Some(zone.state),
            age_bars: u32::try_from(last_idx - zone.created_idx).ok(),
            slope_ppm: None,
            label: format!("{}:zone#{}", tf.code(), zone.ordinal),
        });
    }
    Ok(out)
}

/// E1/E6 on one timeframe with the shared pivot table: the zones of `bars`
/// built with [`pivot_params`]`(tf)` and the level map's other zone defaults,
/// as evidence. Fewer bars than a pivot needs is no evidence.
pub fn tf_zone_evidence(tf: PivotTimeframe, bars: &[Bar]) -> Result<Vec<Evidence>, KernelError> {
    let params = ZoneParams {
        swing: pivot_params(tf),
        ..ZoneParams::default()
    };
    let zones = build_zones(bars, None, Some(&params))?;
    zone_evidence(tf, &zones, bars)
}

/// ATR period of the weekly moving averages' tolerance ([`daily_evidence`]).
pub const W1_ATR_PERIOD: usize = 14;

/// The daily-close evidence of one instrument as of its last completed day:
/// the W1 and D1 zones ([`tf_zone_evidence`]), the prior-period levels
/// ([`period_evidence`]) and the moving averages ([`ma_evidence`]). `w1` are
/// the completed weeks before the last day's own week, `d1_atr` the daily ATR
/// as of the last day; every bar shares one scale.
pub fn daily_evidence(
    market: MarketId,
    d1: &[Bar],
    w1: &[Bar],
    d1_atr: AtrValue,
) -> Result<Vec<Evidence>, KernelError> {
    let mut out = tf_zone_evidence(PivotTimeframe::W1, w1)?;
    out.extend(tf_zone_evidence(PivotTimeframe::D1, d1)?);
    out.extend(period_evidence(market, d1, Some(d1_atr))?);
    let w1_atr = wilder_atr(w1, W1_ATR_PERIOD)?;
    out.extend(ma_evidence(d1, w1, Some(d1_atr), w1_atr)?);
    Ok(out)
}

/// The move away from the pivot at `idx`, in raw ticks: to the next opposite
/// confirmed pivot, or — for the latest one — to the farthest extreme since.
fn pivot_reaction(swings: &[ConfirmedSwing], bars: &[Bar], idx: usize) -> Option<f64> {
    use crate::structure::swings::SwingKind;
    let k = swings.iter().position(|s| s.swing.idx == idx)?;
    let pivot = swings[k].swing;
    let next = swings[k + 1..].iter().find(|s| s.swing.kind != pivot.kind);
    let far = match next {
        Some(s) => s.swing.price.raw(),
        None => {
            let after = &bars[idx + 1..];
            match pivot.kind {
                SwingKind::Low => after.iter().map(|b| b.high().raw()).max()?,
                SwingKind::High => after.iter().map(|b| b.low().raw()).min()?,
            }
        }
    };
    Some((far - pivot.price.raw()).abs() as f64)
}

/// E2: the profile's POC, value-area edges and nodes. `window` names the
/// window (`since_swing`, `base`, `60s`) in the labels; `age_bars` is the
/// window's length in bars of `tf`.
pub fn profile_evidence(
    tf: PivotTimeframe,
    levels: &ProfileLevels,
    window: &str,
    tf_atr: Option<AtrValue>,
    age_bars: Option<u32>,
) -> Vec<Evidence> {
    let node = |kind: EvidenceKind, n: &VolumeNode, tag: &str| Evidence {
        tf,
        kind,
        lo: n.low,
        // a bin's upper edge is exclusive: its last tick is the box's top
        hi: Fixed::new(n.high.raw() - 1, n.high.scale()).unwrap_or(n.high),
        tf_atr,
        touches: 0,
        reaction_atr: None,
        state: None,
        age_bars,
        slope_ppm: None,
        label: format!("{tag}:{window}"),
    };
    let mut out = vec![node(EvidenceKind::Poc, &levels.poc, "POC")];
    out.push(Evidence::point(
        tf,
        EvidenceKind::Vah,
        levels.vah,
        tf_atr,
        age_bars,
        format!("VAH:{window}"),
    ));
    out.push(Evidence::point(
        tf,
        EvidenceKind::Val,
        levels.val,
        tf_atr,
        age_bars,
        format!("VAL:{window}"),
    ));
    for n in &levels.hvn {
        if n.bin != levels.poc.bin {
            out.push(node(EvidenceKind::Hvn, n, "HVN"));
        }
    }
    for n in &levels.lvn {
        out.push(node(EvidenceKind::Lvn, n, "LVN"));
    }
    out
}

/// E3: the volume-weighted mean typical price `(H + L + C) / 3` of the bars
/// from `anchor_ns` on (inclusive), as a price at the bars' scale rounded half
/// to even. `Ok(None)` without volume since the anchor.
pub fn anchored_vwap(bars: &[Bar], anchor_ns: i64) -> Result<Option<Price>, KernelError> {
    check_series(bars)?;
    let mut num: i128 = 0;
    let mut den: i128 = 0;
    let mut scale = None;
    for b in bars.iter().filter(|b| b.ts_ns() >= anchor_ns) {
        scale = Some(b.price_scale());
        let typical3 =
            i128::from(b.high().raw()) + i128::from(b.low().raw()) + i128::from(b.close().raw());
        let v = i128::from(b.volume());
        num = num
            .checked_add(typical3.checked_mul(v).ok_or(KernelError::Overflow)?)
            .ok_or(KernelError::Overflow)?;
        den = den.checked_add(v).ok_or(KernelError::Overflow)?;
    }
    let (Some(scale), true) = (scale, den > 0) else {
        return Ok(None);
    };
    let d = den * 3;
    let (q, r) = (num / d, num % d);
    let rounded = if 2 * r > d || (2 * r == d && q % 2 == 1) {
        q + 1
    } else {
        q
    };
    let raw = i64::try_from(rounded).map_err(|_| KernelError::Overflow)?;
    Ok(Some(Fixed::new(raw, scale)?))
}

/// A point level as evidence (an anchored VWAP, a level the caller derived).
pub fn point_evidence(
    tf: PivotTimeframe,
    kind: EvidenceKind,
    price: Price,
    tf_atr: Option<AtrValue>,
    age_bars: Option<u32>,
    label: impl Into<String>,
) -> Evidence {
    Evidence::point(tf, kind, price, tf_atr, age_bars, label)
}

/// Bars a 52-week high spans.
pub const BARS_52W: usize = 252;

/// E4 from completed daily bars of `market`, as of the last one: that day's
/// high/low/close (`prior_day_*`, the levels the next session sees), the
/// previous calendar week's and month's (the last bar's own week and month
/// are still forming), the edges of every gap not filled since, the 52-week
/// high and the highest high of the bars given.
pub fn period_evidence(
    market: MarketId,
    d1: &[Bar],
    d1_atr: Option<AtrValue>,
) -> Result<Vec<Evidence>, KernelError> {
    check_series(d1)?;
    let Some(last) = d1.last() else {
        return Ok(Vec::new());
    };
    let n = d1.len();
    let tz = market_tz(market);
    let date = |b: &Bar| local_datetime(b.ts_ns(), tz).date_naive();
    let tf = PivotTimeframe::D1;
    let mut out = Vec::new();
    let mut push = |kind, price: Price, age: usize, label: String| {
        out.push(Evidence::point(
            tf,
            kind,
            price,
            d1_atr,
            u32::try_from(age).ok(),
            label,
        ));
    };
    push(
        EvidenceKind::PriorHigh,
        last.high(),
        0,
        "prior_day_high".into(),
    );
    push(
        EvidenceKind::PriorLow,
        last.low(),
        0,
        "prior_day_low".into(),
    );
    push(
        EvidenceKind::PriorClose,
        last.close(),
        0,
        "prior_day_close".into(),
    );

    let last_date = date(last);
    for (name, key) in [
        ("week", period_key_week as fn(NaiveDate) -> (i32, u32)),
        ("month", period_key_month as fn(NaiveDate) -> (i32, u32)),
    ] {
        let current = key(last_date);
        // the newest complete period before the current one
        let mut end = None;
        for i in (0..n).rev() {
            if key(date(&d1[i])) != current {
                end = Some(i);
                break;
            }
        }
        if let Some(end) = end {
            let prev = key(date(&d1[end]));
            let mut start = end;
            while start > 0 && key(date(&d1[start - 1])) == prev {
                start -= 1;
            }
            let span = &d1[start..=end];
            let hi = span.iter().map(|b| b.high().raw()).max().unwrap_or(0);
            let lo = span.iter().map(|b| b.low().raw()).min().unwrap_or(0);
            let scale = last.price_scale();
            let age = n - 1 - end;
            push(
                EvidenceKind::PriorHigh,
                Fixed::new(hi, scale)?,
                age,
                format!("prior_{name}_high"),
            );
            push(
                EvidenceKind::PriorLow,
                Fixed::new(lo, scale)?,
                age,
                format!("prior_{name}_low"),
            );
            push(
                EvidenceKind::PriorClose,
                d1[end].close(),
                age,
                format!("prior_{name}_close"),
            );
        }
    }

    // unfilled gaps: bar i opened a gap against bar i-1 that no bar since closed
    for i in 1..n {
        let (prev, bar) = (&d1[i - 1], &d1[i]);
        let after = &d1[i + 1..];
        if bar.low().raw() > prev.high().raw() {
            let floor = prev.high().raw();
            if after.iter().all(|b| b.low().raw() > floor) {
                push(
                    EvidenceKind::GapEdge,
                    prev.high(),
                    n - 1 - i,
                    format!("gap_up_{}_lower", date(bar)),
                );
                push(
                    EvidenceKind::GapEdge,
                    bar.low(),
                    n - 1 - i,
                    format!("gap_up_{}_upper", date(bar)),
                );
            }
        } else if bar.high().raw() < prev.low().raw() {
            let ceiling = prev.low().raw();
            if after.iter().all(|b| b.high().raw() < ceiling) {
                push(
                    EvidenceKind::GapEdge,
                    bar.high(),
                    n - 1 - i,
                    format!("gap_down_{}_lower", date(bar)),
                );
                push(
                    EvidenceKind::GapEdge,
                    prev.low(),
                    n - 1 - i,
                    format!("gap_down_{}_upper", date(bar)),
                );
            }
        }
    }

    let max_at = |span: &[Bar], offset: usize| {
        span.iter()
            .enumerate()
            // equal highs: the latest bar that reached it (its age is the freshest)
            .max_by(|(ia, a), (ib, b)| a.high().raw().cmp(&b.high().raw()).then(ia.cmp(ib)))
            .map(|(i, b)| (offset + i, b.high()))
    };
    if n >= BARS_52W
        && let Some((i, high)) = max_at(&d1[n - BARS_52W..], n - BARS_52W)
    {
        push(EvidenceKind::High52w, high, n - 1 - i, "high_52w".into());
    }
    if let Some((i, high)) = max_at(d1, 0) {
        push(
            EvidenceKind::HighAllTime,
            high,
            n - 1 - i,
            "high_all_time".into(),
        );
    }
    Ok(out)
}

fn period_key_week(d: NaiveDate) -> (i32, u32) {
    let w = d.iso_week();
    (w.year(), w.week())
}

fn period_key_month(d: NaiveDate) -> (i32, u32) {
    (d.year(), d.month())
}

/// Bars a moving average's slope is measured over.
pub const MA_SLOPE_BARS: usize = 5;

/// The moving averages of E5: `(timeframe, EMA?, period)`.
pub const MA_SET: [(PivotTimeframe, bool, usize); 7] = [
    (PivotTimeframe::D1, true, 10),
    (PivotTimeframe::D1, true, 21),
    (PivotTimeframe::D1, false, 50),
    (PivotTimeframe::D1, false, 150),
    (PivotTimeframe::D1, false, 200),
    (PivotTimeframe::W1, false, 10),
    (PivotTimeframe::W1, false, 30),
];

/// E5: each average of [`MA_SET`] that has enough bars, as a point level at
/// its current value (rounded half to even to the bars' scale) with its slope
/// over [`MA_SLOPE_BARS`] bars in ppm (`None` while too short).
pub fn ma_evidence(
    d1: &[Bar],
    w1: &[Bar],
    d1_atr: Option<AtrValue>,
    w1_atr: Option<AtrValue>,
) -> Result<Vec<Evidence>, KernelError> {
    check_series(d1)?;
    check_series(w1)?;
    let mut out = Vec::new();
    for (tf, ema, period) in MA_SET {
        let (bars, atr) = match tf {
            PivotTimeframe::W1 => (w1, w1_atr),
            _ => (d1, d1_atr),
        };
        let Some(last) = bars.last() else { continue };
        let closes: Vec<Price> = bars.iter().map(Bar::close).collect();
        let value_at = |end: usize| -> Result<Option<f64>, KernelError> {
            if ema {
                Ok(ema_series(&closes[..end], period)?
                    .last()
                    .copied()
                    .flatten())
            } else {
                sma(&closes[..end], period)
            }
        };
        let Some(now) = value_at(closes.len())? else {
            continue;
        };
        let before = if closes.len() > MA_SLOPE_BARS {
            value_at(closes.len() - MA_SLOPE_BARS)?
        } else {
            None
        };
        let unit = scale_factor(last.price_scale());
        let raw = (now * unit).round_ties_even();
        if !raw.is_finite() {
            return Err(KernelError::NonFinite("moving average"));
        }
        let mut e = Evidence::point(
            tf,
            EvidenceKind::MovingAverage,
            Fixed::new(raw as i64, last.price_scale())?,
            atr,
            None,
            format!(
                "{}{}{}",
                tf.code(),
                if ema { ":EMA" } else { ":SMA" },
                period
            ),
        );
        e.slope_ppm = before
            .filter(|b| *b > 0.0)
            .map(|b| ((now - b) / b * 1e6).round() as i64);
        out.push(e);
    }
    Ok(out)
}

// ── trend quality (STR-32 §0-2 PB-PULL "추세 품질") ──────────────────────────

/// A timeframe's swing structure: its last confirmed high against the one
/// before, and its last confirmed low against the one before.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum SwingStructure {
    /// Higher high, higher low.
    HhHl,
    /// Higher high, lower (or equal) low.
    HhLl,
    /// Lower (or equal) high, higher low.
    LhHl,
    /// Lower (or equal) high, lower (or equal) low.
    LhLl,
}

impl SwingStructure {
    /// Wire code.
    pub const fn code(self) -> &'static str {
        match self {
            SwingStructure::HhHl => "HH_HL",
            SwingStructure::HhLl => "HH_LL",
            SwingStructure::LhHl => "LH_HL",
            SwingStructure::LhLl => "LH_LL",
        }
    }

    /// Its share of a rising trend: both higher 1, one of the two 0.5, none 0
    /// [U, preregistered].
    pub const fn score(self) -> f64 {
        match self {
            SwingStructure::HhHl => 1.0,
            SwingStructure::HhLl | SwingStructure::LhHl => 0.5,
            SwingStructure::LhLl => 0.0,
        }
    }
}

/// One timeframe's structure, or how many pivots it is short of one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct TfStructure {
    /// The structure, once two highs and two lows are confirmed.
    pub structure: Option<SwingStructure>,
    /// Confirmed highs found, at most 2.
    pub highs: usize,
    /// Confirmed lows found, at most 2.
    pub lows: usize,
}

/// The swing structure of `bars` on `tf` with the shared pivot table.
pub fn swing_structure(tf: PivotTimeframe, bars: &[Bar]) -> Result<TfStructure, KernelError> {
    let swings = detect_confirmed_swings(bars, &pivot_params(tf), None)?;
    let last_two = |kind: SwingKind| -> Vec<i64> {
        let mut prices: Vec<i64> = swings
            .iter()
            .rev()
            .filter(|s| s.swing.kind == kind)
            .take(2)
            .map(|s| s.swing.price.raw())
            .collect();
        prices.reverse();
        prices
    };
    let (highs, lows) = (last_two(SwingKind::High), last_two(SwingKind::Low));
    let structure = match (highs.as_slice(), lows.as_slice()) {
        ([h0, h1], [l0, l1]) => Some(match (h1 > h0, l1 > l0) {
            (true, true) => SwingStructure::HhHl,
            (true, false) => SwingStructure::HhLl,
            (false, true) => SwingStructure::LhHl,
            (false, false) => SwingStructure::LhLl,
        }),
        _ => None,
    };
    Ok(TfStructure {
        structure,
        highs: highs.len(),
        lows: lows.len(),
    })
}

/// Trend quality as of the last completed day: the D1 and W1 swing
/// structures and the moving averages' slopes.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct TrendQuality {
    /// D1 structure.
    pub d1: TfStructure,
    /// W1 structure (completed weeks).
    pub w1: TfStructure,
    /// Each moving average of [`MA_SET`] with a slope: its label and the
    /// slope in ppm over [`MA_SLOPE_BARS`] bars.
    pub slopes: Vec<(String, i64)>,
    /// The mean of the components present — the D1 structure's score, the
    /// W1 structure's score, the share of rising averages — [U, equal
    /// weights, preregistered]; `None` when none is present.
    pub quality: Option<f64>,
}

/// [`TrendQuality`] from completed `d1` and `w1` bars and the moving-average
/// evidence of [`ma_evidence`] over the same bars.
pub fn trend_quality(
    d1: &[Bar],
    w1: &[Bar],
    moving_averages: &[Evidence],
) -> Result<TrendQuality, KernelError> {
    let d1s = swing_structure(PivotTimeframe::D1, d1)?;
    let w1s = swing_structure(PivotTimeframe::W1, w1)?;
    let slopes: Vec<(String, i64)> = moving_averages
        .iter()
        .filter(|e| e.kind == EvidenceKind::MovingAverage)
        .filter_map(|e| e.slope_ppm.map(|ppm| (e.label.clone(), ppm)))
        .collect();
    let mut parts = Vec::new();
    parts.extend(d1s.structure.map(SwingStructure::score));
    parts.extend(w1s.structure.map(SwingStructure::score));
    if !slopes.is_empty() {
        let rising = slopes.iter().filter(|(_, ppm)| *ppm > 0).count();
        parts.push(rising as f64 / slopes.len() as f64);
    }
    let quality = (!parts.is_empty()).then(|| parts.iter().sum::<f64>() / parts.len() as f64);
    Ok(TrendQuality {
        d1: d1s,
        w1: w1s,
        slopes,
        quality,
    })
}

// ── zone hold score (STR-32 §0-3 2 "구간 대 압력") ──────────────────────────

/// Rule label of the hold score.
pub const HOLD_RULE: &str = "zone-hold.v0";
/// Band strength at which the strength term reaches 1 − 1/e [U, preregistered]:
/// one D1 zone tested three times is 4.5.
pub const HOLD_STRENGTH_SCALE: f64 = 6.0;
/// Bars of the approach (volume and momentum) [U].
pub const HOLD_APPROACH_BARS: usize = 5;
/// Bars of the volume baseline before the approach [U].
pub const HOLD_BASELINE_BARS: usize = 20;
/// Approach RVOL at which the volume pressure is full (1 = none) [U].
pub const HOLD_FULL_RVOL: f64 = 3.0;
/// Approach move, in D1 ATRs, at which the momentum pressure is full [U].
pub const HOLD_FULL_MOMENTUM_ATR: f64 = 3.0;

/// What presses on a band from the daily lane (module "zone hold score"):
/// each `None` when its window is short — left out, never a neutral value.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct HoldInputs {
    /// [`TrendQuality::quality`] of the day: rising structure in `[0, 1]`.
    pub trend_quality: Option<f64>,
    /// Mean volume of the last [`HOLD_APPROACH_BARS`] bars over the mean of
    /// the [`HOLD_BASELINE_BARS`] before them.
    pub approach_rvol: Option<f64>,
    /// Close now minus the close [`HOLD_APPROACH_BARS`] bars ago, in D1 ATRs
    /// (positive = up).
    pub momentum_atr: Option<f64>,
}

/// [`HoldInputs`] of completed daily `d1` bars with the day's ATR and trend
/// quality.
pub fn hold_inputs(
    d1: &[Bar],
    d1_atr: AtrValue,
    trend_quality: Option<f64>,
) -> Result<HoldInputs, KernelError> {
    check_series(d1)?;
    let n = d1.len();
    let approach_rvol = if n >= HOLD_APPROACH_BARS + HOLD_BASELINE_BARS {
        let approach = avg_volume(&d1[n - HOLD_APPROACH_BARS..], HOLD_APPROACH_BARS)?;
        let baseline = avg_volume(
            &d1[n - HOLD_APPROACH_BARS - HOLD_BASELINE_BARS..n - HOLD_APPROACH_BARS],
            HOLD_BASELINE_BARS,
        )?;
        match (approach, baseline) {
            (Some(approach), Some(baseline)) if baseline > 0.0 => Some(approach / baseline),
            _ => None,
        }
    } else {
        None
    };
    let atr = d1_atr.stat();
    let momentum_atr = if n > HOLD_APPROACH_BARS && atr > 0.0 {
        let unit = scale_factor(d1[n - 1].price_scale());
        let moved = (d1[n - 1].close().raw() - d1[n - 1 - HOLD_APPROACH_BARS].close().raw()) as f64;
        Some(moved / unit / atr)
    } else {
        None
    };
    Ok(HoldInputs {
        trend_quality,
        approach_rvol,
        momentum_atr,
    })
}

/// The pressure toward a band on `side` of the price in `[0, 1]`: the mean
/// of the present terms — the trend against it (a support: `1 − quality`, a
/// resistance: `quality`), the approach volume `(rvol − 1) / (full − 1)` and
/// the move toward it in ATRs over the full move, each clamped to `[0, 1]`
/// [U, equal weights]. `None` without any term, or for a band the price is
/// inside (no side).
pub fn side_pressure(inputs: &HoldInputs, side: BandSide) -> Option<f64> {
    let toward = match side {
        BandSide::Below => -1.0,
        BandSide::Above => 1.0,
        BandSide::Inside => return None,
    };
    let mut terms = Vec::new();
    terms.extend(inputs.trend_quality.map(|q| match side {
        BandSide::Below => 1.0 - q,
        _ => q,
    }));
    terms.extend(
        inputs
            .approach_rvol
            .map(|rvol| ((rvol - 1.0) / (HOLD_FULL_RVOL - 1.0)).clamp(0.0, 1.0)),
    );
    terms.extend(
        inputs
            .momentum_atr
            .map(|moved| (toward * moved / HOLD_FULL_MOMENTUM_ATR).clamp(0.0, 1.0)),
    );
    (!terms.is_empty()).then(|| terms.iter().sum::<f64>() / terms.len() as f64)
}

/// The hold score of a band of `strength` under `pressure`, in `[0, 1]`:
/// `(1 − e^(−strength / scale) − pressure + 1) / 2` — above one half the
/// band outweighs what presses on it (a bounce is the main scenario), below
/// it the pressure wins (a break) [U]. `None` without a pressure.
pub fn hold_score(strength: f64, pressure: Option<f64>) -> Option<f64> {
    let strength = 1.0 - (-strength.max(0.0) / HOLD_STRENGTH_SCALE).exp();
    pressure.map(|pressure| ((strength - pressure + 1.0) / 2.0).clamp(0.0, 1.0))
}
