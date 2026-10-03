//! Frequency summary of one event group ([`EDGE_STATS_RULE`]).
//!
//! # Rate
//!
//! `rate = HIT / n`, `n` = the resolved events (`HIT` + `FAIL` + `TIMEOUT`).
//! `AMBIGUOUS` and `CENSORED` are counted and shown, never folded into either
//! side of the rate.
//!
//! # Effective sample size
//!
//! Events of one group overlap: one zone retested twice, two retests whose
//! label windows overlap, many instruments reacting on one session. The
//! summary carries `n_eff` beside the raw `n` (IN-0088):
//!
//! * `cluster` — the caller's within-instrument cluster (same anchor or
//!   overlapping windows, [`overlap_clusters`](crate::edge::events::overlap_clusters)),
//!   made unique across instruments by the caller;
//! * `cross_cluster` — (market scope) the event's session date.
//!
//! The variance of the rate is the cluster-robust (sandwich) estimate
//! `V_c = Σ_g (Σ_{i∈g} (y_i − p))² / n²` per clustering; with two clusterings
//! the two-way form `V = V_a + V_b − V_ab` (Cameron–Gelbach–Miller, `ab` = the
//! intersection cells), floored at `max(V_a, V_b)`. `n_eff = p(1 − p) / V`,
//! capped at `n`. With `p` at 0 or 1 the variance carries no information and
//! `n_eff` = the number of distinct clusters (the smaller count with two).
//!
//! # Sample rule and interval
//!
//! * `n_eff < 10` → `NO_ESTIMATE`: no rate, no interval (counts only);
//! * `n_eff < 30` → `LOW_SAMPLE`: rate and interval with a warning;
//! * otherwise `OK`.
//!
//! The interval is Wilson's score interval at 95 % (`z = 1.959963984540054`)
//! on `(p, n_eff)`.
//!
//! # Stability, years, recent
//!
//! * halves — the resolved events in time order (day, then input order),
//!   split at `⌊n / 2⌋`; each half is estimated with the same rule. `stable` =
//!   both halves estimable and `|p₁ − p₂| / √(p₁q₁/n₁ + p₂q₂/n₂) < z` (the
//!   halves' `n_eff`); `null` when either half has no estimate;
//! * years — the same estimate per calendar year of the event date;
//! * recent — the events on or after the day of the scope's
//!   [`RECENT_SESSIONS`]-th most recent session ([`recent_cutoff`]); `null`
//!   when the scope has fewer sessions.
//!
//! Distributions are type-7 quantiles (25/50/75): bars to `HIT`, bars to
//! `FAIL`, and MFE / MAE in ATRs over the resolved events.

use std::collections::BTreeMap;

use chrono::{DateTime, Datelike, Utc};
use serde::{Deserialize, Serialize};

use crate::edge::events::{CensorReason, Outcome};

/// Rule version of the summary (bump on any change of a formula or threshold).
pub const EDGE_STATS_RULE: &str = "edge-stats.2026-10-03.1";
/// Two-sided 95 % normal quantile.
pub const Z95: f64 = 1.959_963_984_540_054;
/// Below this effective sample no rate is estimated.
pub const MIN_ESTIMATE: f64 = 10.0;
/// Below this effective sample a rate carries a low-sample warning.
pub const MIN_RELIABLE: f64 = 30.0;
/// Sessions of the recent window.
pub const RECENT_SESSIONS: usize = 250;

/// Wilson score interval of `hits` out of `n` (both may be fractional — an
/// effective sample), clamped to `[0, 1]`; `None` for `n <= 0` or
/// `hits ∉ [0, n]`.
pub fn wilson_interval(hits: f64, n: f64, z: f64) -> Option<(f64, f64)> {
    if !(n.is_finite() && hits.is_finite() && z.is_finite()) || n <= 0.0 {
        return None;
    }
    if hits < 0.0 || hits > n {
        return None;
    }
    let p = hits / n;
    let z2 = z * z;
    let denom = 1.0 + z2 / n;
    let center = (p + z2 / (2.0 * n)) / denom;
    let half = z * (p * (1.0 - p) / n + z2 / (4.0 * n * n)).sqrt() / denom;
    Some(((center - half).max(0.0), (center + half).min(1.0)))
}

/// The sample rule's verdict.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SampleStatus {
    /// `n_eff < 10`: no rate.
    NoEstimate,
    /// `10 <= n_eff < 30`: rate with a warning.
    LowSample,
    /// `n_eff >= 30`.
    Ok,
}

impl SampleStatus {
    /// Wire code.
    pub const fn code(self) -> &'static str {
        match self {
            SampleStatus::NoEstimate => "NO_ESTIMATE",
            SampleStatus::LowSample => "LOW_SAMPLE",
            SampleStatus::Ok => "OK",
        }
    }

    /// The status of a wire code.
    pub fn from_code(code: &str) -> Option<SampleStatus> {
        [
            SampleStatus::NoEstimate,
            SampleStatus::LowSample,
            SampleStatus::Ok,
        ]
        .into_iter()
        .find(|s| s.code() == code)
    }

    /// The verdict for an effective sample.
    pub fn of(n_eff: f64) -> SampleStatus {
        if n_eff.is_nan() || n_eff < MIN_ESTIMATE {
            SampleStatus::NoEstimate
        } else if n_eff < MIN_RELIABLE {
            SampleStatus::LowSample
        } else {
            SampleStatus::Ok
        }
    }
}

/// One event as the summary reads it.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Observation {
    /// Label.
    pub outcome: Outcome,
    /// Censoring reason, for `CENSORED`.
    pub censor: Option<CensorReason>,
    /// Event date (days since 1970-01-01, market-local).
    pub day: i32,
    /// Within-instrument overlap cluster, unique across instruments.
    pub cluster: u64,
    /// Cross-sectional cluster (market scope: the event date), if any.
    pub cross_cluster: Option<u64>,
    /// Bars from the event bar to the resolution.
    pub bars_to_outcome: Option<u32>,
    /// MFE in ATRs.
    pub mfe_atr: Option<f64>,
    /// MAE in ATRs.
    pub mae_atr: Option<f64>,
}

/// A rate under the sample rule.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Estimate {
    /// Resolved events.
    pub n: u32,
    /// `HIT` among them.
    pub hits: u32,
    /// Effective sample size (`None` when `n = 0`).
    pub n_eff: Option<f64>,
    /// Distinct within-instrument clusters.
    pub clusters: u32,
    /// `hits / n` — `None` under `NO_ESTIMATE`.
    pub rate: Option<f64>,
    /// Wilson 95 % lower bound on `(rate, n_eff)`.
    pub ci_lo: Option<f64>,
    /// Wilson 95 % upper bound.
    pub ci_hi: Option<f64>,
    /// Sample rule verdict.
    pub status: SampleStatus,
}

impl Estimate {
    /// An estimate of no event.
    pub const EMPTY: Estimate = Estimate {
        n: 0,
        hits: 0,
        n_eff: None,
        clusters: 0,
        rate: None,
        ci_lo: None,
        ci_hi: None,
        status: SampleStatus::NoEstimate,
    };
}

/// 25th / 50th / 75th percentiles (type 7).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Quartiles {
    /// 25th percentile.
    pub p25: f64,
    /// Median.
    pub p50: f64,
    /// 75th percentile.
    pub p75: f64,
}

/// Type-7 quartiles of the finite values (`None` without any).
pub fn quartiles(values: impl IntoIterator<Item = f64>) -> Option<Quartiles> {
    let mut v: Vec<f64> = values.into_iter().filter(|x| x.is_finite()).collect();
    if v.is_empty() {
        return None;
    }
    v.sort_by(f64::total_cmp);
    let q = |p: f64| {
        let h = (v.len() - 1) as f64 * p;
        let lo = h.floor() as usize;
        let hi = h.ceil() as usize;
        v[lo] + (h - lo as f64) * (v[hi] - v[lo])
    };
    Some(Quartiles {
        p25: q(0.25),
        p50: q(0.5),
        p75: q(0.75),
    })
}

/// One calendar year's estimate.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct YearEstimate {
    /// Calendar year of the event dates.
    pub year: i32,
    /// The estimate.
    pub estimate: Estimate,
}

/// The full summary of one group (module doc).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EdgeSummary {
    /// Every event, resolved or not.
    pub events: u32,
    /// `TIMEOUT` among the resolved.
    pub timeouts: u32,
    /// `FAIL` among the resolved.
    pub fails: u32,
    /// `AMBIGUOUS` (excluded from the rate).
    pub ambiguous: u32,
    /// `CENSORED` (excluded from the rate).
    pub censored: u32,
    /// `CENSORED` per reason, in [`CensorReason::ALL`] order.
    pub censored_by: [u32; 4],
    /// The whole sample.
    pub overall: Estimate,
    /// Earlier and later half.
    pub halves: [Estimate; 2],
    /// Both halves agree (module doc); `None` when either has no estimate.
    pub stable: Option<bool>,
    /// Per calendar year, ascending.
    pub years: Vec<YearEstimate>,
    /// First day of the recent window, `None` when the scope has fewer
    /// sessions than [`RECENT_SESSIONS`].
    pub recent_from_day: Option<i32>,
    /// The recent window's estimate.
    pub recent: Option<Estimate>,
    /// Bars to `HIT`.
    pub bars_to_hit: Option<Quartiles>,
    /// Bars to `FAIL`.
    pub bars_to_fail: Option<Quartiles>,
    /// MFE in ATRs over the resolved events.
    pub mfe_atr: Option<Quartiles>,
    /// MAE in ATRs over the resolved events.
    pub mae_atr: Option<Quartiles>,
    /// Earliest event date.
    pub first_day: Option<i32>,
    /// Latest event date.
    pub last_day: Option<i32>,
}

/// Calendar year of a day number (days since 1970-01-01).
pub fn year_of(day: i32) -> Option<i32> {
    DateTime::<Utc>::from_timestamp(i64::from(day) * 86_400, 0).map(|d| d.date_naive().year())
}

/// The first day of the recent window: the [`RECENT_SESSIONS`]-th most recent
/// of `session_days` (any order, duplicates allowed); `None` with fewer
/// sessions.
pub fn recent_cutoff(session_days: impl IntoIterator<Item = i32>) -> Option<i32> {
    let mut days: Vec<i32> = session_days.into_iter().collect();
    days.sort_unstable();
    days.dedup();
    (days.len() >= RECENT_SESSIONS).then(|| days[days.len() - RECENT_SESSIONS])
}

/// Cluster-robust variance of the mean of the hit indicator around `p` for
/// one clustering: per cluster the residual sum `hits − members · p` (counts,
/// so the result does not depend on the input order).
fn cluster_variance<K: Ord + Copy>(rows: impl Iterator<Item = (bool, K)>, p: f64, n: f64) -> f64 {
    let mut cells: BTreeMap<K, (u64, u64)> = BTreeMap::new();
    for (hit, key) in rows {
        let cell = cells.entry(key).or_insert((0, 0));
        cell.0 += u64::from(hit);
        cell.1 += 1;
    }
    cells
        .values()
        .map(|&(h, t)| {
            let e = h as f64 - t as f64 * p;
            e * e
        })
        .sum::<f64>()
        / (n * n)
}

/// `x` snapped to the nearest integer when within float noise of it — an
/// effective sample of independent events is exactly `n`, not `n − 1e-15`.
fn snap(x: f64) -> f64 {
    let r = x.round();
    if (x - r).abs() <= 1e-9 * x.abs().max(1.0) {
        r
    } else {
        x
    }
}

/// The estimate of resolved observations (module doc).
pub fn estimate(resolved: &[&Observation]) -> Estimate {
    let n = resolved.len();
    if n == 0 {
        return Estimate::EMPTY;
    }
    let hits = resolved
        .iter()
        .filter(|o| o.outcome == Outcome::Hit)
        .count();
    let p = hits as f64 / n as f64;
    let two_way = resolved.iter().all(|o| o.cross_cluster.is_some());
    let distinct = |keys: Vec<u64>| {
        let mut k = keys;
        k.sort_unstable();
        k.dedup();
        k.len()
    };
    let clusters_a = distinct(resolved.iter().map(|o| o.cluster).collect());
    let clusters_b = if two_way {
        distinct(resolved.iter().filter_map(|o| o.cross_cluster).collect())
    } else {
        clusters_a
    };
    let n_f = n as f64;
    let hit = |o: &&Observation| o.outcome == Outcome::Hit;
    let n_eff = if p > 0.0 && p < 1.0 {
        let va = cluster_variance(resolved.iter().map(|o| (hit(o), o.cluster)), p, n_f);
        let v = if two_way {
            let cross = |o: &&Observation| o.cross_cluster.unwrap_or(0);
            let vb = cluster_variance(resolved.iter().map(|o| (hit(o), cross(o))), p, n_f);
            let vab = cluster_variance(
                resolved.iter().map(|o| (hit(o), (o.cluster, cross(o)))),
                p,
                n_f,
            );
            (va + vb - vab).max(va).max(vb)
        } else {
            va
        };
        if v > 0.0 {
            snap((p * (1.0 - p) / v).min(n_f))
        } else {
            n_f
        }
    } else {
        clusters_a.min(clusters_b) as f64
    };
    let status = SampleStatus::of(n_eff);
    let (rate, ci) = if status == SampleStatus::NoEstimate {
        (None, None)
    } else {
        (Some(p), wilson_interval(p * n_eff, n_eff, Z95))
    };
    Estimate {
        n: u32::try_from(n).unwrap_or(u32::MAX),
        hits: u32::try_from(hits).unwrap_or(u32::MAX),
        n_eff: Some(n_eff),
        clusters: u32::try_from(clusters_a).unwrap_or(u32::MAX),
        rate,
        ci_lo: ci.map(|c| c.0),
        ci_hi: ci.map(|c| c.1),
        status,
    }
}

/// Whether two estimates agree (module doc); `None` when either has no rate.
pub fn halves_agree(a: &Estimate, b: &Estimate) -> Option<bool> {
    let (p1, p2) = (a.rate?, b.rate?);
    let (n1, n2) = (a.n_eff?, b.n_eff?);
    let se = (p1 * (1.0 - p1) / n1 + p2 * (1.0 - p2) / n2).sqrt();
    if se > 0.0 {
        Some((p1 - p2).abs() / se < Z95)
    } else {
        Some(p1 == p2)
    }
}

fn count(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

/// The summary of one group's observations (any order; module doc).
pub fn summarize(observations: &[Observation], recent_from_day: Option<i32>) -> EdgeSummary {
    let mut resolved: Vec<(usize, &Observation)> = observations
        .iter()
        .enumerate()
        .filter(|(_, o)| o.outcome.is_resolved())
        .collect();
    // Time order; ties by content, so the split does not depend on the input order.
    resolved.sort_by(|(i, a), (j, b)| {
        (
            a.day,
            a.cross_cluster,
            a.cluster,
            a.outcome,
            a.bars_to_outcome,
        )
            .cmp(&(
                b.day,
                b.cross_cluster,
                b.cluster,
                b.outcome,
                b.bars_to_outcome,
            ))
            .then(i.cmp(j))
    });
    let resolved: Vec<&Observation> = resolved.into_iter().map(|(_, o)| o).collect();
    let of = |o: Outcome| observations.iter().filter(|x| x.outcome == o).count();
    let mut censored_by = [0u32; 4];
    for (slot, reason) in censored_by.iter_mut().zip(CensorReason::ALL) {
        *slot = count(
            observations
                .iter()
                .filter(|o| o.outcome == Outcome::Censored && o.censor == Some(reason))
                .count(),
        );
    }
    let half = resolved.len() / 2;
    let halves = [estimate(&resolved[..half]), estimate(&resolved[half..])];
    let mut by_year: BTreeMap<i32, Vec<&Observation>> = BTreeMap::new();
    for o in &resolved {
        if let Some(year) = year_of(o.day) {
            by_year.entry(year).or_default().push(o);
        }
    }
    let recent = recent_from_day.map(|from| {
        let window: Vec<&Observation> =
            resolved.iter().copied().filter(|o| o.day >= from).collect();
        estimate(&window)
    });
    let pick = |o: Outcome| {
        quartiles(
            resolved
                .iter()
                .filter(|x| x.outcome == o)
                .filter_map(|x| x.bars_to_outcome.map(f64::from)),
        )
    };
    EdgeSummary {
        events: count(observations.len()),
        timeouts: count(of(Outcome::Timeout)),
        fails: count(of(Outcome::Fail)),
        ambiguous: count(of(Outcome::Ambiguous)),
        censored: count(of(Outcome::Censored)),
        censored_by,
        overall: estimate(&resolved),
        stable: halves_agree(&halves[0], &halves[1]),
        halves,
        years: by_year
            .into_iter()
            .map(|(year, obs)| YearEstimate {
                year,
                estimate: estimate(&obs),
            })
            .collect(),
        recent_from_day,
        recent,
        bars_to_hit: pick(Outcome::Hit),
        bars_to_fail: pick(Outcome::Fail),
        mfe_atr: quartiles(resolved.iter().filter_map(|o| o.mfe_atr)),
        mae_atr: quartiles(resolved.iter().filter_map(|o| o.mae_atr)),
        first_day: observations.iter().map(|o| o.day).min(),
        last_day: observations.iter().map(|o| o.day).max(),
    }
}
