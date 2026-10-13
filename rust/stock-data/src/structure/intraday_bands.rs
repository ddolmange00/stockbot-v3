//! The level engine's intraday evidence and anchored VWAPs (STR-32 §1-1 "장중 레벨" and E3,
//! `plan/impl/TRADING-PIPELINE.md` §5-1; lead 46 2026-10-13 design, af).
//!
//! # Intraday evidence ([`intraday_evidence`])
//!
//! Read from the finest lane the caller keeps for the session — `M1`, else `M5`, else `M15`
//! ([`IntradayInput::src`]); the resolution is stated on every label (`@M1`, `@M5`, `@M15`) and in
//! [`IntradayLevels::resolution`] (`INTRA_FROM_M5`, `INTRA_FROM_M15`), never hidden. Every item is
//! an `M15` evidence point (the intraday band tier) with the `M15` ATR as its own tolerance:
//!
//! * the session VWAP and its ±1σ / ±2σ bands (`intraday_levels::session_vwap`), each rounded
//!   half to even onto the price scale ([`EvidenceKind::SessionVwap`], [`EvidenceKind::VwapBand`]);
//! * the developing profile's POC, VAH and VAL (`volume_profile::session_profile` and
//!   `profile_levels` over the same bars, labelled `dev`; its HVN/LVN stay out of the intraday
//!   tier);
//! * the opening ranges of 5, 15 and 30 minutes (`intraday_levels::opening_range`), complete ones
//!   only ([`EvidenceKind::OpeningRange`]); a range still forming, or narrower than the lane's bar,
//!   is named, never stated;
//! * of the `M15` lane's swing-depth breaks (`market_structure::build_market_structure` with the
//!   `M15` pivot thresholds of [`pivot_params`]), the latest of each direction whose level no close
//!   since has crossed back ([`EvidenceKind::StructureBreak`], `BOS_UP`, `CHOCH_DOWN`, …). The
//!   structure is causal: a pivot is known from its confirming bar and a break at the breaking bar's
//!   close, so nothing here reads a bar after the last one handed in;
//! * the premarket high and low (US) the caller read, as [`EvidenceKind::PriorHigh`] /
//!   [`EvidenceKind::PriorLow`] labelled `pm_high` / `pm_low`.
//!
//! The prior day's high, low and close are the daily evidence's (`level_engine::period_evidence`),
//! already in every refold. Whatever cannot be read is in [`IntradayLevels::missing`] with its
//! code.
//!
//! # Anchored VWAP ([`VwapSums`], [`vwap_anchors`])
//!
//! The volume-weighted mean price from an anchor session's open through the last bar. A session is
//! summed as the volume-at-price a stored session profile holds — each bar's volume spread evenly
//! over its range, so a bar adds `(high + low) / 2 × volume` and a stored profile `Σ bin low ×
//! volume` (a one-tick bin's low is its price) — the same arithmetic for a stored profile, a
//! session's lane bars and, for a session no profile is stored for, its daily bar (a proxy the
//! caller counts). Exact integers until the one rounding, half to even.
//!
//! Anchors ([`vwap_anchors`], over completed daily bars): the latest confirmed `D1` swing low and
//! high, the latest confirmed `W1` swing low and high (the day of the week's extreme), and the
//! latest day that opened outside the previous day's range and whose gap no bar since has filled.
//! The breakout day and the disclosure day are the caller's (it holds those facts).

use serde::Serialize;
use stock_domain::market::MarketId;
use stock_domain::numeric::{Fixed, Price};

use crate::bar::{Bar, check_series};
use crate::error::KernelError;
use crate::indicators::AtrValue;
use crate::intraday_levels::{opening_range, session_vwap};
use crate::structure::fvg::Bias;
use crate::structure::level_engine::{Evidence, EvidenceKind, profile_evidence};
use crate::structure::market_structure::{Depth, StructureParams, build_market_structure};
use crate::structure::swings::{
    PivotTimeframe, SwingKind, SwingParams, detect_confirmed_swings, pivot_params,
};
use crate::structure::volume_profile::{
    Profile, VpParams, VpSource, profile_levels, session_profile,
};

/// Rule label of this module (bump on any change of a rule).
pub const INTRADAY_BANDS_RULE: &str = "intraday-bands.2026-10-13.1";

/// The opening-range widths read, minutes.
pub const OPENING_RANGE_MINUTES: [i64; 3] = [5, 15, 30];

const MINUTE_NS: i64 = 60_000_000_000;

/// What [`intraday_evidence`] reads.
#[derive(Clone, Copy, Debug)]
pub struct IntradayInput<'a> {
    /// The market (tick grid of the developing profile).
    pub market: MarketId,
    /// The lane read: [`VpSource::M1`], [`VpSource::M5`] or [`VpSource::M15`].
    pub src: VpSource,
    /// One bar of that lane, ns.
    pub bar_ns: i64,
    /// That lane's completed bars of the session, oldest first, one scale.
    pub session: &'a [Bar],
    /// The session's regular open.
    pub session_start_ns: i64,
    /// The end of the last completed bar handed in (when the answer is knowable).
    pub through_ns: i64,
    /// The `M15` lane's completed bars through `through_ns` (structure), oldest first.
    pub m15: &'a [Bar],
    /// The premarket `(high, low)` the caller read (US); `None` when it has none.
    pub premarket: Option<(Price, Price)>,
    /// Whether the market has a premarket the caller should have read (US).
    pub premarket_expected: bool,
    /// The `M15` ATR — every item's own tolerance; `None` in warm-up.
    pub tf_atr: Option<AtrValue>,
}

/// What [`intraday_evidence`] gives.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct IntradayLevels {
    /// The evidence, `M15` points.
    pub evidence: Vec<Evidence>,
    /// `INTRA_FROM_M5` / `INTRA_FROM_M15` when the lane is coarser than `M1`.
    pub resolution: Option<&'static str>,
    /// What could not be read: `(code, detail)`.
    pub missing: Vec<(&'static str, String)>,
}

/// The lane's label suffix.
fn tag(src: VpSource) -> &'static str {
    match src {
        VpSource::M1 => "M1",
        VpSource::M5 => "M5",
        VpSource::M15 => "M15",
        VpSource::D1Proxy => "D1",
    }
}

/// A statistic as a price at `scale`, rounded half to even.
fn price_of(value: f64, scale: u8) -> Result<Price, KernelError> {
    let raw = (value * 10f64.powi(i32::from(scale))).round_ties_even();
    if !raw.is_finite() || raw.abs() >= i64::MAX as f64 {
        return Err(KernelError::InvalidParameter {
            name: "price",
            reason: format!("{value} is not a price"),
        });
    }
    Ok(Fixed::new(raw as i64, scale)?)
}

/// The intraday evidence of one session (module doc).
pub fn intraday_evidence(input: &IntradayInput<'_>) -> Result<IntradayLevels, KernelError> {
    check_series(input.session)?;
    check_series(input.m15)?;
    if input.bar_ns <= 0 {
        return Err(KernelError::InvalidParameter {
            name: "bar_ns",
            reason: format!("a positive bar width, got {}", input.bar_ns),
        });
    }
    let tf = PivotTimeframe::M15;
    let src = tag(input.src);
    let mut out = IntradayLevels {
        resolution: match input.src {
            VpSource::M1 => None,
            VpSource::M5 => Some("INTRA_FROM_M5"),
            VpSource::M15 => Some("INTRA_FROM_M15"),
            VpSource::D1Proxy => {
                return Err(KernelError::InvalidParameter {
                    name: "src",
                    reason: "a daily proxy is not an intraday lane".to_owned(),
                });
            }
        },
        ..IntradayLevels::default()
    };
    let point = |kind: EvidenceKind, price: Price, label: String| {
        Evidence::point(tf, kind, price, input.tf_atr, None, label)
    };
    let session: Vec<Bar> = input
        .session
        .iter()
        .filter(|bar| bar.ts_ns() >= input.session_start_ns)
        .copied()
        .collect();
    if let Some(scale) = session.first().map(Bar::price_scale) {
        // VWAP and bands.
        match session_vwap(&session, input.session_start_ns)? {
            Some(v) => {
                out.evidence.push(point(
                    EvidenceKind::SessionVwap,
                    price_of(v.vwap, scale)?,
                    format!("VWAP@{src}"),
                ));
                for (value, name) in [
                    (v.upper_1, "VWAP+1σ"),
                    (v.lower_1, "VWAP-1σ"),
                    (v.upper_2, "VWAP+2σ"),
                    (v.lower_2, "VWAP-2σ"),
                ] {
                    let price = price_of(value, scale)?;
                    if price.raw() > 0 {
                        out.evidence.push(point(
                            EvidenceKind::VwapBand,
                            price,
                            format!("{name}@{src}"),
                        ));
                    }
                }
            }
            None => out.missing.push((
                "VWAP_NO_VOLUME",
                format!("{} bars, no volume", session.len()),
            )),
        }
        // Developing profile.
        match session_profile(input.market, input.src, &session)?
            .map(|profile: Profile| profile_levels(&profile, &VpParams::default()))
            .transpose()?
            .flatten()
        {
            Some(levels) => out.evidence.extend(
                profile_evidence(tf, &levels, &format!("dev@{src}"), input.tf_atr, None)
                    .into_iter()
                    .filter(|e| {
                        matches!(
                            e.kind,
                            EvidenceKind::Poc | EvidenceKind::Vah | EvidenceKind::Val
                        )
                    }),
            ),
            None => out
                .missing
                .push(("DEV_PROFILE_NO_VOLUME", format!("{} bars", session.len()))),
        }
        // Opening ranges.
        for minutes in OPENING_RANGE_MINUTES {
            let width = minutes * MINUTE_NS;
            if input.bar_ns > width {
                out.missing
                    .push(("OR_FINER_THAN_LANE", format!("OR{minutes} < one {src} bar")));
                continue;
            }
            match opening_range(&session, input.session_start_ns, width, input.through_ns)? {
                Some(range) if range.complete => {
                    out.evidence.push(point(
                        EvidenceKind::OpeningRange,
                        range.high,
                        format!("OR{minutes}H@{src}"),
                    ));
                    out.evidence.push(point(
                        EvidenceKind::OpeningRange,
                        range.low,
                        format!("OR{minutes}L@{src}"),
                    ));
                }
                Some(_) => out
                    .missing
                    .push(("OR_FORMING", format!("OR{minutes} still forming"))),
                None => out.missing.push((
                    "OR_NO_BARS",
                    format!("no {src} bar in the first {minutes} minutes"),
                )),
            }
        }
    } else {
        out.missing.push((
            "NO_SESSION_BARS",
            format!("no completed {src} bar of the session yet"),
        ));
    }
    // M15 structure.
    let breaks = structure_breaks(input.m15)?;
    if breaks.is_empty() {
        out.missing.push((
            "M15_NO_LIVE_BREAK",
            format!(
                "{} M15 bars: no swing break whose level still holds",
                input.m15.len()
            ),
        ));
    }
    for (price, label) in breaks {
        out.evidence
            .push(point(EvidenceKind::StructureBreak, price, label));
    }
    // Premarket.
    match input.premarket {
        Some((high, low)) => {
            out.evidence
                .push(point(EvidenceKind::PriorHigh, high, "pm_high".to_owned()));
            out.evidence
                .push(point(EvidenceKind::PriorLow, low, "pm_low".to_owned()));
        }
        None if input.premarket_expected => out.missing.push((
            "PREMARKET_NO_PRINTS",
            "no premarket print of the session reached the runner".to_owned(),
        )),
        None => {}
    }
    Ok(out)
}

/// The latest swing-depth break of each direction on `m15` whose level no later close has crossed
/// back: `(level, label)` (module doc).
pub fn structure_breaks(m15: &[Bar]) -> Result<Vec<(Price, String)>, KernelError> {
    if m15.is_empty() {
        return Ok(Vec::new());
    }
    let params = StructureParams {
        swing: pivot_params(PivotTimeframe::M15),
        ..StructureParams::default()
    };
    let structure = build_market_structure(m15, None, m15.len(), Some(&params))?;
    let mut out = Vec::new();
    for direction in [Bias::Bull, Bias::Bear] {
        let Some(latest) = structure
            .breaks
            .iter()
            .rev()
            .find(|b| b.depth == Depth::Swing && b.direction == direction)
        else {
            continue;
        };
        let held = m15[latest.idx + 1..].iter().all(|bar| match direction {
            Bias::Bull => bar.close().raw() >= latest.level.raw(),
            Bias::Bear => bar.close().raw() <= latest.level.raw(),
        });
        if held {
            let side = match direction {
                Bias::Bull => "UP",
                Bias::Bear => "DOWN",
            };
            out.push((latest.level, format!("{}_{side}@M15", latest.kind.code())));
        }
    }
    Ok(out)
}

// ── anchored VWAP ────────────────────────────────────────────────────────────

/// Running sums of an anchored VWAP (module doc): `Σ 2 × price × volume` and `Σ volume`, at
/// one price scale.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct VwapSums {
    /// `Σ 2 × price × volume` (raw ticks × shares).
    pub num2: i128,
    /// `Σ volume`.
    pub volume: i128,
}

impl VwapSums {
    /// One bar: `(high + low) × volume` (its volume spread evenly over its range).
    pub fn add_bar(&mut self, bar: &Bar) -> Result<(), KernelError> {
        let mid2 = i128::from(bar.high().raw()) + i128::from(bar.low().raw());
        let volume = i128::from(bar.volume());
        self.num2 = self
            .num2
            .checked_add(mid2.checked_mul(volume).ok_or(KernelError::Overflow)?)
            .ok_or(KernelError::Overflow)?;
        self.volume = self
            .volume
            .checked_add(volume)
            .ok_or(KernelError::Overflow)?;
        Ok(())
    }

    /// One stored profile on its grid: `Σ 2 × bin low × volume`.
    pub fn add_profile(&mut self, profile: &Profile) -> Result<(), KernelError> {
        let Some(first) = profile.first_bin() else {
            return Ok(());
        };
        let bin = i128::from(profile.grid().bin());
        for (k, &v) in profile.volumes().iter().enumerate() {
            let low = (i128::from(first) + k as i128)
                .checked_mul(bin)
                .ok_or(KernelError::Overflow)?;
            let volume = i128::from(v);
            self.num2 = self
                .num2
                .checked_add((2 * low).checked_mul(volume).ok_or(KernelError::Overflow)?)
                .ok_or(KernelError::Overflow)?;
            self.volume = self
                .volume
                .checked_add(volume)
                .ok_or(KernelError::Overflow)?;
        }
        Ok(())
    }

    /// Both sums added.
    pub fn add(&mut self, other: VwapSums) -> Result<(), KernelError> {
        self.num2 = self
            .num2
            .checked_add(other.num2)
            .ok_or(KernelError::Overflow)?;
        self.volume = self
            .volume
            .checked_add(other.volume)
            .ok_or(KernelError::Overflow)?;
        Ok(())
    }

    /// The VWAP at `scale`, rounded half to even; `None` without volume.
    pub fn price(&self, scale: u8) -> Result<Option<Price>, KernelError> {
        if self.volume <= 0 {
            return Ok(None);
        }
        let den = 2 * self.volume;
        let (q, r) = (self.num2.div_euclid(den), self.num2.rem_euclid(den));
        let rounded = if 2 * r > den || (2 * r == den && q % 2 != 0) {
            q + 1
        } else {
            q
        };
        let raw = i64::try_from(rounded).map_err(|_| KernelError::Overflow)?;
        Ok(Some(Fixed::new(raw, scale)?))
    }
}

/// One anchor of a VWAP: the index of its session in the daily bars and its label.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct VwapAnchor {
    /// `swing_low_d1`, `swing_high_d1`, `swing_low_w1`, `swing_high_w1`, `gap_day` (and the
    /// caller's `breakout_day`, `disclosure`).
    pub label: &'static str,
    /// Index of the anchor session in the daily bars.
    pub idx: usize,
}

/// [`vwap_anchors`]' answer: the anchors found, and `(kind, why)` for each anchor not found.
pub type VwapAnchors = (Vec<VwapAnchor>, Vec<(&'static str, String)>);

/// The swing and gap anchors over completed daily bars `d1` and the completed weeks `w1` before
/// the last day's week (module doc); what could not be found is in the second item.
pub fn vwap_anchors(d1: &[Bar], w1: &[Bar]) -> Result<VwapAnchors, KernelError> {
    check_series(d1)?;
    check_series(w1)?;
    let mut anchors = Vec::new();
    let mut missing = Vec::new();
    let latest = |bars: &[Bar], params: &SwingParams, kind: SwingKind| {
        detect_confirmed_swings(bars, params, None).map(|swings| {
            swings
                .iter()
                .rev()
                .find(|s| s.swing.kind == kind)
                .map(|s| s.swing.idx)
        })
    };
    for (kind, label) in [
        (SwingKind::Low, "swing_low_d1"),
        (SwingKind::High, "swing_high_d1"),
    ] {
        match latest(d1, &pivot_params(PivotTimeframe::D1), kind)? {
            Some(idx) => anchors.push(VwapAnchor { label, idx }),
            None => missing.push(("AVWAP_NO_PIVOT", format!("{label}: no confirmed pivot"))),
        }
    }
    for (kind, label) in [
        (SwingKind::Low, "swing_low_w1"),
        (SwingKind::High, "swing_high_w1"),
    ] {
        let Some(week) = latest(w1, &pivot_params(PivotTimeframe::W1), kind)? else {
            missing.push(("AVWAP_NO_PIVOT", format!("{label}: no confirmed pivot")));
            continue;
        };
        let from = w1[week].ts_ns();
        let to = w1.get(week + 1).map_or(i64::MAX, Bar::ts_ns);
        let days = d1
            .iter()
            .enumerate()
            .filter(|(_, bar)| bar.ts_ns() >= from && bar.ts_ns() < to);
        let day = match kind {
            SwingKind::Low => days.min_by_key(|(i, bar)| (bar.low().raw(), *i)),
            SwingKind::High => days.max_by_key(|(i, bar)| (bar.high().raw(), usize::MAX - *i)),
        };
        match day {
            Some((idx, _)) => anchors.push(VwapAnchor { label, idx }),
            None => missing.push((
                "AVWAP_ANCHOR_BEFORE_LANE",
                format!("{label}: its week is before the daily bars"),
            )),
        }
    }
    let gap = (1..d1.len()).rev().find(|&i| {
        let (prev, day) = (&d1[i - 1], &d1[i]);
        let after = &d1[i..];
        if day.open().raw() > prev.high().raw() {
            after.iter().all(|bar| bar.low().raw() > prev.high().raw())
        } else if day.open().raw() < prev.low().raw() {
            after.iter().all(|bar| bar.high().raw() < prev.low().raw())
        } else {
            false
        }
    });
    match gap {
        Some(idx) => anchors.push(VwapAnchor {
            label: "gap_day",
            idx,
        }),
        None => missing.push(("AVWAP_NO_GAP", "no unfilled gap day".to_owned())),
    }
    Ok((anchors, missing))
}
