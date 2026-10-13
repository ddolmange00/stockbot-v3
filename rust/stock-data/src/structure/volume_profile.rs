//! Volume-at-price profile (매물대) — the shared accumulation kernel of the
//! STR-32 §1-1 level engine (evidence E2) and of the intraday developing
//! profile (`plan/impl/STR-32-playbooks.md` §1-1, WP4a / WP3b).
//!
//! One pure, integer kernel serves both consumers:
//!
//! * the level engine's windows (since the last major swing, the setup's base,
//!   the last 60 sessions) are [`Profile::merge`]s of per-session profiles;
//! * the developing profile of the running session is one [`Profile`] anchored
//!   at the session start, fed [`Profile::add_bar`] once per completed `M1` bar.
//!
//! [`profile_levels`] reads the point of control, the value area and the
//! high/low-volume nodes off either. It is `O(bins × smooth)` and pure, so a
//! caller may call it after every bar instead of caching it.
//!
//! # Grid
//!
//! A bin is a fixed price width at the bars' own scale ([`ProfileGrid`]). Bin
//! `i` covers the raw ticks `[i × bin, (i + 1) × bin)`: the index is
//! `floor(raw / bin)`, anchored at price zero, so two profiles on one grid line
//! up bin for bin and merge without any re-cutting. [`ProfileGrid::for_window`]
//! is the spec's width rule — the smallest multiple of the window's largest
//! tick that is at least `D1-ATR / 20` ([`ATR_BIN_DIVISOR`]). The tick is the
//! current exchange table (`crate::tick`), also for older sessions: the grid
//! is a measuring width, never an order price.
//!
//! # Distribution
//!
//! A bar's volume is spread **evenly over every bin its `[low, high]` touches**,
//! in integers so the profile's total is exactly the bars' total and the result
//! never depends on summation order:
//!
//! * every touched bin gets `volume / n` (`n` = bins touched);
//! * the `volume % n` left over goes one unit at a time to the touched bins
//!   nearest the bin of the close, the lower bin first at equal distance;
//! * a bar with `high == low` (common on `M1`) lands **entirely in one bin**;
//! * a zero-volume bar moves the profile's clock and bar count, never its range.
//!
//! A `D1` bar spread this way is the proxy profile of a stretch with no minute
//! bars (US history, for one). Such a profile carries [`VpSource::D1Proxy`] and
//! its levels the quality flag [`VP_FROM_D1`]; a merge keeps the coarsest
//! source of its members.
//!
//! # Clock
//!
//! Bars are appended strictly in time: [`Profile::add_bar`] refuses a bar not
//! after the last one, [`Profile::merge`] a profile that does not start after
//! this one ends. A profile therefore never counts a bar twice, and a profile
//! built from `bars[..k]` is the same whatever came after `k` — the kernel
//! reads only the bars it is handed.
//!
//! # Levels
//!
//! * **POC** — the bin with the most volume; at a tie the one nearest the
//!   middle of the profile's range, then the lower one.
//! * **Value area** — grown from the POC one bin at a time, taking the larger
//!   neighbour (at equal volume the nearer to the POC, then the lower), until
//!   `covered × 10⁶ ≥ total × value_area_ppm`. `VAL` is the lower edge of its
//!   lowest bin, `VAH` the upper (exclusive) edge of its highest.
//! * **HVN** — local maxima of the centred moving mean of `2·smooth + 1` bins
//!   (truncated at the edges; a plateau counts once, at its lower middle bin)
//!   whose mean is at least `hvn_min_ppm` of the highest mean.
//! * **LVN** — between two neighbouring HVNs, the lowest mean (its first run,
//!   lower middle bin) when it is at most `lvn_max_ppm` of the smaller of the
//!   two. The thinning tails beyond the outermost HVNs are not nodes.
//!
//! Every threshold is a preregistered prior on [`VpParams`] (`[U]` until the
//! forward measurement), never tuned on outcomes. All comparisons are integer
//! cross-multiplications; no float enters.

use serde::Serialize;
use stock_domain::market::MarketId;
use stock_domain::numeric::{Fixed, Price, RoundMode};

use crate::adjust::ratio::Ratio;
use crate::bar::{Bar, check_series};
use crate::error::KernelError;
use crate::indicators::AtrValue;
use crate::tick::tick_size;

/// Default value-area share: 70 % of the profile's volume, in parts per million.
pub const VALUE_AREA_PPM: u32 = 700_000;

/// The bin is at least `D1-ATR / ATR_BIN_DIVISOR` wide (§1-1 E2).
pub const ATR_BIN_DIVISOR: i64 = 20;

/// Quality flag of levels read off a profile built (wholly or partly) from
/// `D1` bars.
pub const VP_FROM_D1: &str = "VP_FROM_D1";

/// Most bins one profile may span. A wider range means a bin far too narrow
/// for the prices it is fed — refused, never allocated.
pub const MAX_BINS: i64 = 1_000_000;

const PPM: u128 = 1_000_000;

/// The bars a profile was built from. Ordered fine to coarse: a merge keeps
/// the greatest.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
pub enum VpSource {
    /// One-minute bars.
    M1,
    /// Five-minute bars.
    M5,
    /// Fifteen-minute bars (an intraday developing profile read off the
    /// `M15` lane when no finer one is kept, `structure::intraday_bands`).
    M15,
    /// Daily bars spread over their range: a proxy, flagged [`VP_FROM_D1`].
    D1Proxy,
}

impl VpSource {
    /// Wire code.
    pub const fn code(self) -> &'static str {
        match self {
            VpSource::M1 => "M1",
            VpSource::M5 => "M5",
            VpSource::M15 => "M15",
            VpSource::D1Proxy => "D1_PROXY",
        }
    }
}

/// A fixed bin width at one price scale; bin `i` covers raw ticks
/// `[i × bin, (i + 1) × bin)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
pub struct ProfileGrid {
    bin: i64,
    price_scale: u8,
}

impl ProfileGrid {
    /// A grid `bin` wide, at `bin`'s scale. Refuses a non-positive width.
    pub fn new(bin: Fixed) -> Result<ProfileGrid, KernelError> {
        if bin.raw() <= 0 {
            return Err(KernelError::InvalidParameter {
                name: "bin",
                reason: format!("bin width must be positive, got {}", bin.raw()),
            });
        }
        Ok(ProfileGrid {
            bin: bin.raw(),
            price_scale: bin.scale(),
        })
    }

    /// The §1-1 width for a window whose highest price is `high`: the smallest
    /// multiple of `market`'s tick at `high` (the window's largest tick — both
    /// tick tables rise with the price) that is at least `atr / 20`, the ATR
    /// rounded up to a tick delta first.
    pub fn for_window(
        market: MarketId,
        high: Price,
        atr: AtrValue,
    ) -> Result<ProfileGrid, KernelError> {
        if atr.price_scale() != high.scale() {
            return Err(KernelError::MixedScale {
                left: high.scale(),
                right: atr.price_scale(),
            });
        }
        let tick = tick_size(market, high)?.raw();
        let atr_raw = atr.to_price_delta(RoundMode::Up)?.raw();
        let floor = ceil_div(atr_raw, ATR_BIN_DIVISOR).max(1);
        let bin = ceil_div(floor, tick)
            .checked_mul(tick)
            .ok_or(KernelError::Overflow)?;
        ProfileGrid::new(Fixed::new(bin, high.scale())?)
    }

    /// The grid of one session's stored profile (`volume_profiles.v1`): the
    /// market tick at the session's high — the finest legal grid of its
    /// prices. A window grid ([`ProfileGrid::for_window`]: a multiple of the
    /// tick at a high at least as high) is a whole multiple of it, because both
    /// markets' tick tables step by whole multiples (KR 1·5·10·50·100·500·1000,
    /// US 0.0001·0.01), so a window rebins its sessions exactly.
    pub fn for_session(market: MarketId, session_high: Price) -> Result<ProfileGrid, KernelError> {
        ProfileGrid::new(tick_size(market, session_high)?)
    }

    /// Bin width in raw ticks.
    pub const fn bin(&self) -> i64 {
        self.bin
    }

    /// Scale of the prices the grid cuts.
    pub const fn price_scale(&self) -> u8 {
        self.price_scale
    }

    /// The bin holding `price`. Refuses a non-positive price or another scale.
    pub fn index_of(&self, price: Price) -> Result<i64, KernelError> {
        self.check_scale(price.scale())?;
        if price.raw() <= 0 {
            return Err(KernelError::InvalidParameter {
                name: "price",
                reason: format!("a profile price must be positive, got {}", price.raw()),
            });
        }
        Ok(self.index_raw(price.raw()))
    }

    /// Lower (inclusive) edge of bin `index`.
    pub fn bin_low(&self, index: i64) -> Result<Price, KernelError> {
        let raw = index.checked_mul(self.bin).ok_or(KernelError::Overflow)?;
        Ok(Fixed::new(raw, self.price_scale)?)
    }

    /// Upper (exclusive) edge of bin `index`: the lower edge of the next bin.
    pub fn bin_high(&self, index: i64) -> Result<Price, KernelError> {
        self.bin_low(index.checked_add(1).ok_or(KernelError::Overflow)?)
    }

    fn index_raw(&self, raw: i64) -> i64 {
        raw.div_euclid(self.bin)
    }

    fn check_scale(&self, scale: u8) -> Result<(), KernelError> {
        if scale != self.price_scale {
            return Err(KernelError::MixedScale {
                left: self.price_scale,
                right: scale,
            });
        }
        Ok(())
    }
}

/// Volume at price on one [`ProfileGrid`] (module doc).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Profile {
    grid: ProfileGrid,
    source: VpSource,
    /// Index of `vol[0]`; meaningless while `vol` is empty.
    first_bin: i64,
    vol: Vec<u64>,
    bars: u64,
    first_ns: Option<i64>,
    last_ns: Option<i64>,
}

impl Profile {
    /// An empty profile on `grid`, to be fed bars of `source`.
    pub const fn new(grid: ProfileGrid, source: VpSource) -> Profile {
        Profile {
            grid,
            source,
            first_bin: 0,
            vol: Vec::new(),
            bars: 0,
            first_ns: None,
            last_ns: None,
        }
    }

    /// A stored session profile rebuilt (a `volume_profiles.v1` row read back):
    /// `volumes` from bin `first_bin` up on `grid`, `bars` bars from `first_ns`
    /// to `last_ns`. Refused: a range past [`MAX_BINS`], `last_ns` before
    /// `first_ns`.
    pub fn from_stored(
        grid: ProfileGrid,
        source: VpSource,
        first_bin: i64,
        volumes: Vec<u64>,
        bars: u64,
        first_ns: i64,
        last_ns: i64,
    ) -> Result<Profile, KernelError> {
        if volumes.len() as i64 > MAX_BINS {
            return Err(KernelError::InvalidParameter {
                name: "volumes",
                reason: format!("{} bins (max {MAX_BINS})", volumes.len()),
            });
        }
        if last_ns < first_ns {
            return Err(KernelError::InvalidParameter {
                name: "last_ns",
                reason: format!("last bar {last_ns} is before the first {first_ns}"),
            });
        }
        Ok(Profile {
            grid,
            source,
            first_bin,
            vol: volumes,
            bars,
            first_ns: Some(first_ns),
            last_ns: Some(last_ns),
        })
    }

    /// The grid.
    pub const fn grid(&self) -> ProfileGrid {
        self.grid
    }

    /// The coarsest source among the bars and profiles folded in.
    pub const fn source(&self) -> VpSource {
        self.source
    }

    /// Index of the lowest bin held (`None` while no volume landed).
    pub fn first_bin(&self) -> Option<i64> {
        (!self.vol.is_empty()).then_some(self.first_bin)
    }

    /// Volume per bin from [`Profile::first_bin`] up.
    pub fn volumes(&self) -> &[u64] {
        &self.vol
    }

    /// Volume in bin `index` (0 outside the range held).
    pub fn volume_at(&self, index: i64) -> u64 {
        index
            .checked_sub(self.first_bin)
            .and_then(|i| usize::try_from(i).ok())
            .and_then(|i| self.vol.get(i).copied())
            .unwrap_or(0)
    }

    /// Bars folded in, zero-volume bars included.
    pub const fn bars(&self) -> u64 {
        self.bars
    }

    /// Timestamp of the first bar folded in.
    pub const fn first_ns(&self) -> Option<i64> {
        self.first_ns
    }

    /// Timestamp of the last bar folded in.
    pub const fn last_ns(&self) -> Option<i64> {
        self.last_ns
    }

    /// Sum of every bin: exactly the volume of the bars folded in (a
    /// [`Profile::rescale`] aside, which rounds per bin).
    pub fn total_volume(&self) -> u128 {
        self.vol.iter().map(|&v| u128::from(v)).sum()
    }

    /// Folds one bar in (module doc, "Distribution"). On `Err` the profile is
    /// unchanged.
    pub fn add_bar(&mut self, bar: &Bar) -> Result<(), KernelError> {
        self.grid.check_scale(bar.price_scale())?;
        if let Some(last) = self.last_ns
            && bar.ts_ns() <= last
        {
            return Err(KernelError::InvalidParameter {
                name: "bar",
                reason: format!(
                    "bar at {} is not after the profile's last bar at {last}",
                    bar.ts_ns()
                ),
            });
        }
        let lo = self.grid.index_of(bar.low())?;
        let hi = self.grid.index_of(bar.high())?;
        let anchor = self.grid.index_of(bar.close())?;
        let volume = u64::try_from(bar.volume())
            .map_err(|_| KernelError::InvalidBar(format!("negative volume {}", bar.volume())))?;
        if volume > 0 {
            self.spread(lo, hi, anchor, volume)?;
        }
        self.bars += 1;
        if self.first_ns.is_none() {
            self.first_ns = Some(bar.ts_ns());
        }
        self.last_ns = Some(bar.ts_ns());
        Ok(())
    }

    /// [`Profile::add_bar`] over `bars` (one scale, strictly ascending). All or
    /// nothing: on `Err` the profile is unchanged.
    pub fn accumulate(&mut self, bars: &[Bar]) -> Result<(), KernelError> {
        check_series(bars)?;
        let mut next = self.clone();
        for bar in bars {
            next.add_bar(bar)?;
        }
        *self = next;
        Ok(())
    }

    /// Folds in `other`, a profile on the same grid that starts after this one
    /// ends (an empty profile on either side always fits). The source becomes
    /// the coarser of the two. On `Err` the profile is unchanged.
    pub fn merge(&mut self, other: &Profile) -> Result<(), KernelError> {
        if other.grid != self.grid {
            return Err(KernelError::InvalidParameter {
                name: "other",
                reason: format!(
                    "grids differ: bin {} at scale {} vs bin {} at scale {} (rebin first)",
                    self.grid.bin, self.grid.price_scale, other.grid.bin, other.grid.price_scale
                ),
            });
        }
        if let (Some(last), Some(first)) = (self.last_ns, other.first_ns)
            && first <= last
        {
            return Err(KernelError::InvalidParameter {
                name: "other",
                reason: format!(
                    "profile starting at {first} does not follow this one ending at {last}"
                ),
            });
        }
        if let Some(lo) = other.first_bin() {
            let hi = lo + other.vol.len() as i64 - 1;
            self.check_room(lo, hi, other.vol.iter().copied().max().unwrap_or(0))?;
            self.ensure(lo, hi)?;
            for (k, &v) in other.vol.iter().enumerate() {
                let slot = self.slot(lo + k as i64);
                self.vol[slot] += v;
            }
        }
        self.source = self.source.max(other.source);
        self.bars += other.bars;
        if self.first_ns.is_none() {
            self.first_ns = other.first_ns;
        }
        if other.last_ns.is_some() {
            self.last_ns = other.last_ns;
        }
        Ok(())
    }

    /// The same volume on a grid `bin` wide, which must be a whole multiple of
    /// this grid's width at the same scale: bins are summed, never split.
    pub fn rebin(&self, bin: Fixed) -> Result<Profile, KernelError> {
        let grid = ProfileGrid::new(bin)?;
        self.grid.check_scale(grid.price_scale)?;
        if grid.bin % self.grid.bin != 0 {
            return Err(KernelError::InvalidParameter {
                name: "bin",
                reason: format!(
                    "bin {} is not a whole multiple of the profile's bin {}",
                    grid.bin, self.grid.bin
                ),
            });
        }
        let k = grid.bin / self.grid.bin;
        let mut out = self.empty_like(grid);
        if let Some(lo) = self.first_bin() {
            let hi = lo + self.vol.len() as i64 - 1;
            out.ensure(lo.div_euclid(k), hi.div_euclid(k))?;
            for (j, &v) in self.vol.iter().enumerate() {
                let slot = out.slot((lo + j as i64).div_euclid(k));
                out.vol[slot] = out.vol[slot].checked_add(v).ok_or(KernelError::Overflow)?;
            }
        }
        Ok(out)
    }

    /// The profile carried across a corporate action onto `grid`: every price
    /// × `multiplier`, every volume ÷ `multiplier` (the convention of
    /// `adjust::view`, turnover-preserving), both rounded half to even.
    ///
    /// Each old bin is re-spread like a bar whose `[low, high]` is the bin's
    /// first and last raw tick carried across, its leftover units nearest the
    /// carried middle. The total moves by the per-bin rounding of the volume
    /// only.
    pub fn rescale(&self, multiplier: Ratio, grid: ProfileGrid) -> Result<Profile, KernelError> {
        self.grid.check_scale(grid.price_scale)?;
        let scale = self.grid.price_scale;
        let volume_factor = multiplier.recip();
        let mut out = self.empty_like(grid);
        let Some(lo) = self.first_bin() else {
            return Ok(out);
        };
        for (j, &v) in self.vol.iter().enumerate() {
            if v == 0 {
                continue;
            }
            let index = lo + j as i64;
            let low_raw = index
                .checked_mul(self.grid.bin)
                .ok_or(KernelError::Overflow)?;
            let high_raw = low_raw
                .checked_add(self.grid.bin - 1)
                .ok_or(KernelError::Overflow)?;
            let new_low = multiplier.apply(low_raw, scale, scale)?;
            let new_high = multiplier.apply(high_raw, scale, scale)?;
            let volume = i64::try_from(v).map_err(|_| KernelError::Overflow)?;
            let new_volume = u64::try_from(volume_factor.apply(volume, 0, 0)?)
                .map_err(|_| KernelError::Overflow)?;
            if new_volume == 0 {
                continue;
            }
            let anchor = grid.index_raw(new_low + (new_high - new_low) / 2);
            out.spread(
                grid.index_raw(new_low),
                grid.index_raw(new_high),
                anchor,
                new_volume,
            )?;
        }
        Ok(out)
    }

    fn empty_like(&self, grid: ProfileGrid) -> Profile {
        Profile {
            grid,
            source: self.source,
            first_bin: 0,
            vol: Vec::new(),
            bars: self.bars,
            first_ns: self.first_ns,
            last_ns: self.last_ns,
        }
    }

    /// Integer even spread of `volume` over bins `lo..=hi`, the remainder
    /// nearest `anchor` (lower first). Checks before it writes.
    fn spread(&mut self, lo: i64, hi: i64, anchor: i64, volume: u64) -> Result<(), KernelError> {
        let n = u64::try_from(hi - lo + 1).map_err(|_| KernelError::Overflow)?;
        let share = volume / n;
        let mut rest = volume % n;
        self.check_room(lo, hi, share + u64::from(rest > 0))?;
        self.ensure(lo, hi)?;
        if share > 0 {
            for index in lo..=hi {
                let slot = self.slot(index);
                self.vol[slot] += share;
            }
        }
        // `anchor` lies in `lo..=hi` (a close between low and high, a carried
        // middle), and `rest < n`, so the rings below always run out first.
        if rest > 0 {
            let slot = self.slot(anchor);
            self.vol[slot] += 1;
            rest -= 1;
        }
        let mut distance = 1i64;
        while rest > 0 {
            for index in [anchor - distance, anchor + distance] {
                if rest > 0 && (lo..=hi).contains(&index) {
                    let slot = self.slot(index);
                    self.vol[slot] += 1;
                    rest -= 1;
                }
            }
            distance += 1;
        }
        Ok(())
    }

    /// Refuses an add of up to `add` per bin over `lo..=hi` that would
    /// overflow a bin or widen the profile past [`MAX_BINS`].
    fn check_room(&self, lo: i64, hi: i64, add: u64) -> Result<(), KernelError> {
        let (new_lo, new_hi) = match self.first_bin() {
            Some(first) => (first.min(lo), (first + self.vol.len() as i64 - 1).max(hi)),
            None => (lo, hi),
        };
        if new_hi - new_lo + 1 > MAX_BINS {
            return Err(KernelError::InvalidParameter {
                name: "bin",
                reason: format!(
                    "profile would span {} bins (max {MAX_BINS}): bin {} too narrow",
                    new_hi - new_lo + 1,
                    self.grid.bin
                ),
            });
        }
        for index in lo..=hi {
            if self.volume_at(index).checked_add(add).is_none() {
                return Err(KernelError::Overflow);
            }
        }
        Ok(())
    }

    /// Grows `vol` with empty bins so it covers `lo..=hi`.
    fn ensure(&mut self, lo: i64, hi: i64) -> Result<(), KernelError> {
        if self.vol.is_empty() {
            let len = usize::try_from(hi - lo + 1).map_err(|_| KernelError::Overflow)?;
            self.first_bin = lo;
            self.vol = vec![0; len];
            return Ok(());
        }
        if lo < self.first_bin {
            let grow = usize::try_from(self.first_bin - lo).map_err(|_| KernelError::Overflow)?;
            self.vol.splice(0..0, std::iter::repeat_n(0, grow));
            self.first_bin = lo;
        }
        let last = self.first_bin + self.vol.len() as i64 - 1;
        if hi > last {
            let grow = usize::try_from(hi - last).map_err(|_| KernelError::Overflow)?;
            self.vol.extend(std::iter::repeat_n(0, grow));
        }
        Ok(())
    }

    fn slot(&self, index: i64) -> usize {
        (index - self.first_bin) as usize
    }
}

/// One session's profile from its regular-session bars, oldest first, on the
/// [`ProfileGrid::for_session`] grid of their high. `Ok(None)` without bars.
/// The bars are the regular session only (owner 2026-10-12 15:1x: the kernels'
/// volume is the regular session's) — the caller leaves the extended hours out.
pub fn session_profile(
    market: MarketId,
    source: VpSource,
    bars: &[Bar],
) -> Result<Option<Profile>, KernelError> {
    check_series(bars)?;
    let Some(high) = bars.iter().map(Bar::high).max_by_key(|p| p.raw()) else {
        return Ok(None);
    };
    let mut profile = Profile::new(ProfileGrid::for_session(market, high)?, source);
    profile.accumulate(bars)?;
    Ok(Some(profile))
}

/// Preregistered thresholds of [`profile_levels`] (`[U]` priors, module doc).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
pub struct VpParams {
    /// Value-area share, parts per million (`1..=1_000_000`).
    pub value_area_ppm: u32,
    /// Half-width of the moving mean the nodes are read off (0 = raw bins).
    pub smooth_bins: u32,
    /// An HVN's mean is at least this share of the highest mean (ppm).
    pub hvn_min_ppm: u32,
    /// An LVN's mean is at most this share of the smaller neighbouring HVN's
    /// mean (ppm).
    pub lvn_max_ppm: u32,
}

impl Default for VpParams {
    fn default() -> Self {
        VpParams {
            value_area_ppm: VALUE_AREA_PPM,
            smooth_bins: 2,
            hvn_min_ppm: 200_000,
            lvn_max_ppm: 500_000,
        }
    }
}

impl VpParams {
    fn validate(&self) -> Result<(), KernelError> {
        if self.value_area_ppm == 0 || u128::from(self.value_area_ppm) > PPM {
            return Err(KernelError::InvalidParameter {
                name: "value_area_ppm",
                reason: format!("must be in 1..=1000000, got {}", self.value_area_ppm),
            });
        }
        for (name, v) in [
            ("hvn_min_ppm", self.hvn_min_ppm),
            ("lvn_max_ppm", self.lvn_max_ppm),
        ] {
            if u128::from(v) > PPM {
                return Err(KernelError::InvalidParameter {
                    name,
                    reason: format!("must be at most 1000000, got {v}"),
                });
            }
        }
        Ok(())
    }
}

/// One bin singled out by [`profile_levels`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct VolumeNode {
    /// Bin index on the profile's grid.
    pub bin: i64,
    /// Lower (inclusive) edge.
    pub low: Price,
    /// Upper (exclusive) edge.
    pub high: Price,
    /// The bin's own volume.
    pub volume: u64,
    /// The bin's moving mean as a share of the highest mean, ppm (floor).
    pub strength_ppm: u32,
}

/// What [`profile_levels`] reads off a profile.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ProfileLevels {
    /// The profile's grid.
    pub grid: ProfileGrid,
    /// The profile's coarsest source.
    pub source: VpSource,
    /// Volume of the whole profile.
    pub total_volume: u128,
    /// Point of control.
    pub poc: VolumeNode,
    /// Value-area low: lower edge of its lowest bin.
    pub val: Price,
    /// Value-area high: upper (exclusive) edge of its highest bin.
    pub vah: Price,
    /// Volume inside the value area.
    pub value_area_volume: u128,
    /// High-volume nodes, ascending by price.
    pub hvn: Vec<VolumeNode>,
    /// Low-volume nodes, ascending by price.
    pub lvn: Vec<VolumeNode>,
}

impl ProfileLevels {
    /// Quality flags: [`VP_FROM_D1`] when a `D1` proxy went in.
    pub fn flags(&self) -> &'static [&'static str] {
        match self.source {
            VpSource::D1Proxy => &[VP_FROM_D1],
            VpSource::M1 | VpSource::M5 | VpSource::M15 => &[],
        }
    }
}

/// POC, value area and nodes of `profile` (module doc, "Levels"). `Ok(None)`
/// when no volume landed: an empty profile has no levels, never zero ones.
pub fn profile_levels(
    profile: &Profile,
    params: &VpParams,
) -> Result<Option<ProfileLevels>, KernelError> {
    params.validate()?;
    let total = profile.total_volume();
    let Some(first) = profile.first_bin() else {
        return Ok(None);
    };
    if total == 0 {
        return Ok(None);
    }
    let vol = &profile.vol;
    let len = vol.len();

    // POC: most volume; tie → nearest the range's middle (doubled to stay
    // integer), then lower.
    let middle2 = len as i64 - 1;
    let poc = (0..len)
        .max_by(|&a, &b| {
            vol[a]
                .cmp(&vol[b])
                .then_with(|| {
                    (2 * b as i64 - middle2)
                        .abs()
                        .cmp(&(2 * a as i64 - middle2).abs())
                })
                .then_with(|| b.cmp(&a))
        })
        .unwrap_or(0);

    // Value area.
    let target = total * u128::from(params.value_area_ppm);
    let (mut lo, mut hi) = (poc, poc);
    let mut covered = u128::from(vol[poc]);
    while covered * PPM < target {
        let below = (lo > 0).then(|| vol[lo - 1]);
        let above = (hi + 1 < len).then(|| vol[hi + 1]);
        let take_below = match (below, above) {
            (Some(b), Some(a)) if b != a => b > a,
            (Some(_), Some(_)) => (poc - (lo - 1)) <= (hi + 1 - poc),
            (Some(_), None) => true,
            (None, Some(_)) => false,
            (None, None) => break,
        };
        if take_below {
            lo -= 1;
            covered += u128::from(vol[lo]);
        } else {
            hi += 1;
            covered += u128::from(vol[hi]);
        }
    }

    // Moving means as (sum, count) pairs.
    let s = params.smooth_bins as usize;
    let mut prefix = Vec::with_capacity(len + 1);
    prefix.push(0u128);
    for &v in vol {
        prefix.push(prefix[prefix.len() - 1] + u128::from(v));
    }
    let means: Vec<(u128, u128)> = (0..len)
        .map(|i| {
            let a = i.saturating_sub(s);
            let b = (i + s).min(len - 1);
            (prefix[b + 1] - prefix[a], (b - a + 1) as u128)
        })
        .collect();
    let cmp = |x: (u128, u128), y: (u128, u128)| (x.0 * y.1).cmp(&(y.0 * x.1));
    let peak = means
        .iter()
        .copied()
        .max_by(|&x, &y| cmp(x, y))
        .unwrap_or((0, 1));
    let strength = |m: (u128, u128)| -> u32 {
        // floor(m / peak × 10⁶), at most 10⁶.
        let num = m.0 * peak.1 * PPM;
        let den = peak.0 * m.1;
        num.checked_div(den)
            .map_or(0, |q| u32::try_from(q.min(PPM)).unwrap_or(u32::MAX))
    };
    let node = |i: usize| -> Result<VolumeNode, KernelError> {
        let bin = first + i as i64;
        Ok(VolumeNode {
            bin,
            low: profile.grid.bin_low(bin)?,
            high: profile.grid.bin_high(bin)?,
            volume: vol[i],
            strength_ppm: strength(means[i]),
        })
    };

    // HVN: local maxima of the means (plateaus once, lower middle), at least
    // hvn_min_ppm of the peak.
    let mut hvn_at = Vec::new();
    let mut i = 0;
    while i < len {
        let mut j = i;
        while j + 1 < len && cmp(means[j + 1], means[i]).is_eq() {
            j += 1;
        }
        let left_lower = i == 0 || cmp(means[i - 1], means[i]).is_lt();
        let right_lower = j + 1 == len || cmp(means[j + 1], means[i]).is_lt();
        let tall =
            means[i].0 * peak.1 * PPM >= peak.0 * means[i].1 * u128::from(params.hvn_min_ppm);
        if left_lower && right_lower && tall && means[i].0 > 0 {
            hvn_at.push(i + (j - i) / 2);
        }
        i = j + 1;
    }

    // LVN: between neighbouring HVNs, the first run of the lowest mean.
    let mut lvn_at = Vec::new();
    for pair in hvn_at.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        if b <= a + 1 {
            continue;
        }
        let Some(low) = (a + 1..b).min_by(|&x, &y| cmp(means[x], means[y]).then(x.cmp(&y))) else {
            continue;
        };
        let mut end = low;
        while end + 1 < b && cmp(means[end + 1], means[low]).is_eq() {
            end += 1;
        }
        let smaller = if cmp(means[a], means[b]).is_le() {
            means[a]
        } else {
            means[b]
        };
        let shallow_enough = means[low].0 * smaller.1 * PPM
            <= smaller.0 * means[low].1 * u128::from(params.lvn_max_ppm);
        if shallow_enough {
            lvn_at.push(low + (end - low) / 2);
        }
    }

    Ok(Some(ProfileLevels {
        grid: profile.grid,
        source: profile.source,
        total_volume: total,
        poc: node(poc)?,
        val: profile.grid.bin_low(first + lo as i64)?,
        vah: profile.grid.bin_high(first + hi as i64)?,
        value_area_volume: covered,
        hvn: hvn_at.into_iter().map(&node).collect::<Result<_, _>>()?,
        lvn: lvn_at.into_iter().map(&node).collect::<Result<_, _>>()?,
    }))
}

/// `ceil(a / b)` for `a >= 0`, `b > 0`.
fn ceil_div(a: i64, b: i64) -> i64 {
    a / b + i64::from(a % b != 0)
}
