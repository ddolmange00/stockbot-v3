//! Sector relative strength — the Rust port of `stockbot/market_data/sector_rs.py`.
//!
//! A **cross-sectional context** signal, not a per-stock chart pattern: given
//! every universe member's sector, market cap and N-day return, it computes each
//! sector's cap-weighted return, subtracts the whole market's cap-weighted return
//! to get relative strength (RS), ranks the sectors and flags the strongest as
//! LEADING / the weakest as LAGGING. A candidate is later tagged with its *own*
//! sector's RS — "is my sector leading the tape?".
//!
//! Leadership is a **relative rank** inside the day's cross-section, so there is
//! no absolute threshold to tune. Honest input handling is carried over intact:
//! non-finite caps/returns are skipped, sectors under `min_members` are dropped
//! from the output (but still count towards the market benchmark), and with too
//! few ranked sectors nothing is flagged while RS is still reported.
//!
//! Two details of the Python original are load-bearing and reproduced exactly:
//!
//! * grouping preserves **first-appearance order** (a Python `dict`), which is
//!   the tie-break of the stable sort below — hence the ordered vector here
//!   rather than a `HashMap`;
//! * the quantile cut uses Python's `round`, i.e. **banker's rounding**
//!   (`round_ties_even`), so `round(2.5) == 2`. `f64::round` would give 3 and
//!   silently widen the LEADING band.
//!
//! Pure: no I/O. This module owns grouping / cap-weighting / ranking maths only.

use core::cmp::Ordering;
use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::error::KernelError;

/// Cuts controlling which sectors qualify and how wide the leading/lagging bands
/// are — the Python `SectorRsParams` dataclass.
///
/// Fields are private so the `__post_init__` checks (each quantile strictly
/// inside `(0, 1)`, and their sum at most `1.0`) cannot be bypassed.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct SectorRsParams {
    min_members: usize,
    min_sectors_for_rank: usize,
    leading_quantile: f64,
    lagging_quantile: f64,
}

impl SectorRsParams {
    /// Builds params, refusing a quantile outside `(0, 1)` and a pair that would
    /// routinely overlap (`leading + lagging > 1.0`).
    ///
    /// Per-rank exclusivity is still enforced in [`compute_sector_rs_map`]; this
    /// check rejects the obviously wrong configuration at the boundary too.
    pub fn new(
        min_members: usize,
        min_sectors_for_rank: usize,
        leading_quantile: f64,
        lagging_quantile: f64,
    ) -> Result<SectorRsParams, KernelError> {
        for (name, q) in [
            ("leading_quantile", leading_quantile),
            ("lagging_quantile", lagging_quantile),
        ] {
            if !(q.is_finite() && q > 0.0 && q < 1.0) {
                return Err(KernelError::InvalidParameter {
                    name,
                    reason: format!("must be in (0, 1), got {q}"),
                });
            }
        }
        if leading_quantile + lagging_quantile > 1.0 {
            return Err(KernelError::InvalidParameter {
                name: "leading_quantile",
                reason: format!(
                    "leading_quantile + lagging_quantile must be <= 1.0, got {}",
                    leading_quantile + lagging_quantile
                ),
            });
        }
        Ok(SectorRsParams {
            min_members,
            min_sectors_for_rank,
            leading_quantile,
            lagging_quantile,
        })
    }

    /// Sectors with fewer qualifying members are dropped from the output (noise).
    pub const fn min_members(self) -> usize {
        self.min_members
    }

    /// Fewer ranked sectors than this and nothing is flagged leading/lagging.
    pub const fn min_sectors_for_rank(self) -> usize {
        self.min_sectors_for_rank
    }

    /// Strongest fraction of sectors by RS that is flagged LEADING.
    pub const fn leading_quantile(self) -> f64 {
        self.leading_quantile
    }

    /// Weakest fraction of sectors by RS that is flagged LAGGING.
    pub const fn lagging_quantile(self) -> f64 {
        self.lagging_quantile
    }
}

impl Default for SectorRsParams {
    /// `min_members=3`, `min_sectors_for_rank=3`, quantiles `0.33` — the Python
    /// dataclass defaults.
    fn default() -> SectorRsParams {
        SectorRsParams {
            min_members: 3,
            min_sectors_for_rank: 3,
            leading_quantile: 0.33,
            lagging_quantile: 0.33,
        }
    }
}

/// One universe member's sector membership, market cap and N-day return (%).
///
/// `market_cap_krw` is `f64` and stays `f64`: it is only ever a **weight** in a
/// weighted average here, never a settlement or reconciliation amount, so
/// `IMP-CODE-RULES.md` §3 is satisfied. Converting it to integer units would
/// also move the weighted-average rounding away from the Python original and
/// break parity.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SectorMemberReturn {
    /// Venue symbol of the member.
    pub symbol: String,
    /// Sector this member is classified into.
    pub sector: String,
    /// Market capitalisation used as the weight.
    pub market_cap_krw: f64,
    /// N-day return in percent (e.g. `+3.2`).
    pub return_pct: f64,
}

impl SectorMemberReturn {
    /// Convenience constructor for the common `&str` call site.
    pub fn new(
        symbol: &str,
        sector: &str,
        market_cap_krw: f64,
        return_pct: f64,
    ) -> SectorMemberReturn {
        SectorMemberReturn {
            symbol: symbol.to_string(),
            sector: sector.to_string(),
            market_cap_krw,
            return_pct,
        }
    }
}

/// One sector's relative-strength row — the Python `SectorRsSignal` dataclass.
///
/// A plain value object with no invariant of its own (as in Python), so the
/// fields are public and a test can build a hostile row for
/// [`normalize_sector_strength`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SectorRsSignal {
    /// Sector name.
    pub sector: String,
    /// The sector's cap-weighted N-day return, %.
    pub cap_weighted_return_pct: f64,
    /// The whole cross-section's cap-weighted return, %.
    pub market_return_pct: f64,
    /// `cap_weighted_return_pct - market_return_pct`.
    pub rs_pct: f64,
    /// 1 = strongest RS among the ranked sectors.
    pub rank: usize,
    /// Number of ranked sectors in this cross-section.
    pub n_sectors: usize,
    /// Qualifying members this row was computed from.
    pub member_count: usize,
    /// Flagged as one of the strongest sectors.
    pub is_leading: bool,
    /// Flagged as one of the weakest sectors (never also leading).
    pub is_lagging: bool,
}

/// The per-sector RS table, in rank order (1 = strongest).
///
/// Stands in for the Python `dict[str, SectorRsSignal]`, whose insertion order
/// *was* the rank order; keeping a vector preserves that determinism, which a
/// `HashMap` would lose.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SectorRsMap {
    rows: Vec<SectorRsSignal>,
}

impl SectorRsMap {
    /// The row for `sector`, or `None` when the sector was dropped or absent.
    pub fn get(&self, sector: &str) -> Option<&SectorRsSignal> {
        self.rows.iter().find(|r| r.sector == sector)
    }

    /// Every row, rank ascending (1 = strongest) — the Python
    /// `SectorRsLookup.sector_signals()` ordering.
    pub fn signals(&self) -> &[SectorRsSignal] {
        &self.rows
    }

    /// Number of ranked sectors.
    pub fn len(&self) -> usize {
        self.rows.len()
    }

    /// Whether the cross-section produced no ranked sector at all.
    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }
}

/// `(cap-weighted return %, total market cap)` over finite, positive-cap members;
/// `None` when nothing qualified.
///
/// Members with a non-finite cap, a non-positive cap or a non-finite return are
/// **skipped**, never coerced to zero. The accumulation runs left to right, in
/// the caller's order, so the floating-point result matches Python bit for bit.
pub fn cap_weighted_return(members: &[SectorMemberReturn]) -> Option<(f64, f64)> {
    let mut total_w = 0.0f64;
    let mut acc = 0.0f64;
    for m in members {
        if !m.market_cap_krw.is_finite() || m.market_cap_krw <= 0.0 || !m.return_pct.is_finite() {
            continue;
        }
        total_w += m.market_cap_krw;
        acc += m.market_cap_krw * m.return_pct;
    }
    if total_w <= 0.0 {
        return None;
    }
    Some((acc / total_w, total_w))
}

/// Cross-section of members → the ranked per-sector RS table.
///
/// The benchmark is the cap-weighted return over **all** usable members,
/// including members of sub-`min_members` sectors that get no output row. Each
/// sector's RS is its cap-weighted return minus that benchmark; sectors are
/// ranked by RS descending and the top/bottom quantiles flagged LEADING/LAGGING
/// (mutually exclusive). Empty or degenerate input → an empty table.
///
/// Because the benchmark is the full market while tiny sectors are dropped from
/// the output, the cap-weighted RS of the output rows is not exactly zero-sum.
/// That is intentional — RS is measured against the whole market, not against
/// the ranked subset — and a constant benchmark cannot change the ranking.
pub fn compute_sector_rs_map(
    members: &[SectorMemberReturn],
    params: SectorRsParams,
) -> SectorRsMap {
    let Some((market_return, _total_cap)) = cap_weighted_return(members) else {
        return SectorRsMap::default();
    };

    // Group by sector, preserving first-appearance order (Python dict order).
    // The sector count is small (tens), so the linear probe is cheaper than
    // pulling in an order-preserving map.
    let mut order: Vec<&str> = Vec::new();
    let mut groups: Vec<Vec<SectorMemberReturn>> = Vec::new();
    for m in members {
        match order.iter().position(|s| *s == m.sector.as_str()) {
            Some(i) => groups[i].push(m.clone()),
            None => {
                order.push(m.sector.as_str());
                groups.push(vec![m.clone()]);
            }
        }
    }

    // (sector, cap_weighted_return, usable member count) for qualifying sectors.
    let mut rows: Vec<(&str, f64, usize)> = Vec::new();
    for (sector, mem) in order.iter().zip(groups.iter()) {
        let usable: Vec<SectorMemberReturn> = mem
            .iter()
            .filter(|x| {
                x.market_cap_krw.is_finite() && x.market_cap_krw > 0.0 && x.return_pct.is_finite()
            })
            .cloned()
            .collect();
        if usable.len() < params.min_members() {
            continue;
        }
        let Some((agg, _)) = cap_weighted_return(&usable) else {
            continue;
        };
        rows.push((sector, agg, usable.len()));
    }
    if rows.is_empty() {
        return SectorRsMap::default();
    }

    // Descending by RS. `Vec::sort_by` is stable and `reverse=True` in Python is
    // stable too (it does *not* reverse ties), so equal RS keeps input order.
    rows.sort_by(|a, b| {
        (b.1 - market_return)
            .partial_cmp(&(a.1 - market_return))
            .unwrap_or(Ordering::Equal)
    });

    let n = rows.len();
    let rankable = n >= params.min_sectors_for_rank();
    let lead_cut = if rankable {
        quantile_cut(n, params.leading_quantile())
    } else {
        0
    };
    let lag_cut = if rankable {
        quantile_cut(n, params.lagging_quantile())
    } else {
        0
    };

    let mut out = Vec::with_capacity(n);
    for (i, (sector, sret, count)) in rows.into_iter().enumerate() {
        let rank = i + 1;
        let is_leading = rankable && rank <= lead_cut;
        // `&& !is_leading` guarantees exclusivity even under odd quantile configs.
        let is_lagging = rankable && rank > n.saturating_sub(lag_cut) && !is_leading;
        out.push(SectorRsSignal {
            sector: sector.to_string(),
            cap_weighted_return_pct: sret,
            market_return_pct: market_return,
            rs_pct: sret - market_return,
            rank,
            n_sectors: n,
            member_count: count,
            is_leading,
            is_lagging,
        });
    }
    SectorRsMap { rows: out }
}

/// Python `max(1, round(n * q))`.
///
/// `round_ties_even` is Python's `round`: half goes to the even neighbour, so
/// `round(2.5) == 2`. `f64::round` rounds half away from zero and would return
/// 3, widening the band by one sector — a real behavioural difference, pinned by
/// a test.
pub(crate) fn quantile_cut(n: usize, q: f64) -> usize {
    let raw = (n as f64 * q).round_ties_even();
    // `q` is validated into `(0, 1)`, so `raw` lies in `[0, n]`; the saturating
    // cast is a belt-and-braces guard, not a silent clamp of real input.
    let cut = if raw <= 0.0 { 0 } else { raw as usize };
    cut.max(1)
}

/// Symbol → its sector's RS row, built once per scan from the cross-section.
///
/// Implements the `SectorRsProvider` seam. Unknown symbol, or a symbol whose
/// sector was dropped for having too few members, → `None`.
#[derive(Clone, Debug)]
pub struct SectorRsLookup {
    by_symbol: HashMap<String, String>,
    map: SectorRsMap,
}

impl SectorRsLookup {
    /// Builds the lookup. A repeated symbol keeps its **last** sector, matching
    /// the Python dict comprehension.
    pub fn new(members: &[SectorMemberReturn], params: SectorRsParams) -> SectorRsLookup {
        let mut by_symbol = HashMap::with_capacity(members.len());
        for m in members {
            by_symbol.insert(m.symbol.clone(), m.sector.clone());
        }
        SectorRsLookup {
            by_symbol,
            map: compute_sector_rs_map(members, params),
        }
    }

    /// The RS row of `symbol`'s sector, or `None`.
    pub fn get_sector_rs(&self, symbol: &str) -> Option<&SectorRsSignal> {
        let sector = self.by_symbol.get(symbol)?;
        self.map.get(sector)
    }

    /// The full per-sector RS table this scan computed, rank ascending.
    ///
    /// Read-only accessor for the surface export: the table was always built and
    /// then discarded with the provider; persisting it lets the dashboard show
    /// what the scanner already measured without recomputing anything.
    pub fn sector_signals(&self) -> &[SectorRsSignal] {
        self.map.signals()
    }

    /// The underlying table.
    pub fn map(&self) -> &SectorRsMap {
        &self.map
    }
}

/// `SectorRsSignal` → sector strength in `[-1, 1]`, or `None`.
///
/// Rank-based linear normalisation: `strength = 1 - 2·(rank-1)/(n-1)`, so rank 1
/// (strongest) is `+1`, rank `n` (weakest) is `-1` and the middle is `0`. Being
/// rank-based rather than RS-magnitude-based makes it market-neutral,
/// scale-independent and deterministic.
///
/// `None` below the *default* [`SectorRsParams::min_sectors_for_rank`] — the same
/// floor that gates `is_leading`/`is_lagging`, so a sector cannot receive full
/// ±1 strength in a cross-section too small to flag it (demote-only). Note the
/// Python original also reads the **default** here, not the params the table was
/// built with; that is preserved.
pub fn normalize_sector_strength(signal: Option<&SectorRsSignal>) -> Option<f64> {
    let s = signal?;
    normalize_rank_strength(s.rank, s.n_sectors)
}

/// [`normalize_sector_strength`] of a sector ranked `rank` of `n_sectors` —
/// for a reader that kept the rank and the count but not the signal (the
/// §3-3 grade's `SectorReading::Rated`).
pub fn normalize_rank_strength(rank: usize, n_sectors: usize) -> Option<f64> {
    let (n, r) = (n_sectors, rank);
    if n < SectorRsParams::default().min_sectors_for_rank() || r < 1 || r > n {
        return None;
    }
    Some(1.0 - 2.0 * (r - 1) as f64 / (n - 1) as f64)
}
