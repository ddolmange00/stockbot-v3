//! IBD Relative Strength Rating 1–99 — `compute_rs_ratings`
//! (`stockbot/strategies/signals/factors/rs_rating.py`, `RsRatingParams`
//! defaults) and the pool it is ranked in (`KrxRsRatingProvider`,
//! `stockbot/markets/kr/sources/krx_rs_provider.py`).
//!
//! * **Score** ([`weighted_return`]): `2·Q1 + Q2 + Q3 + Q4` with
//!   `Qi = close[-1] / close[-lbᵢ] − 1`, `lb = 63 / 126 / 189 / 252` bars; a
//!   base that is not a finite positive number makes that quarter `0`. Fewer
//!   than 252 closes, or a last close that is not finite: no score. The float
//!   arithmetic is the legacy's, in its order.
//! * **Rating** ([`rs_ratings`]): the score's self-inclusive percentile in the
//!   distribution of every scored member, `round_half_even(below/n · 99)`
//!   clamped to `[1, 99]` ([`crate::factor::percentile_rank`]); `≥ 80` =
//!   `RS_LEADER`, `≤ 20` = `RS_LAGGARD`. Fewer than [`MIN_SYMBOLS`] scored
//!   members, or every score equal, is no map at all ([`RsMapMiss`]) — never a
//!   fabricated 99 for everyone.
//! * **Pool** ([`liquid_pool`]): the [`TOP_N`] most liquid members by the
//!   as-of session's traded value, descending, ties by id ascending; a member
//!   without a traded value sinks below every member with one.

use std::collections::BTreeMap;

use serde::Serialize;

use crate::factor::percentile_rank;

/// `q1_lb`, `q2_lb`, `q3_lb`, `q4_lb`.
pub const LOOKBACKS: [usize; 4] = [63, 126, 189, 252];
/// `q1_weight`.
pub const Q1_WEIGHT: f64 = 2.0;
/// `leader_pct`.
pub const LEADER_PCT: u32 = 80;
/// `laggard_pct`.
pub const LAGGARD_PCT: u32 = 20;
/// `min_symbols`.
pub const MIN_SYMBOLS: usize = 20;
/// `KrxRsRatingProvider.top_n`.
pub const TOP_N: usize = 500;

/// The legacy tags.
pub const TAG_RS_LEADER: &str = "RS_LEADER";
pub const TAG_RS_LAGGARD: &str = "RS_LAGGARD";

/// `compute_weighted_return` over `closes` (completed, oldest first).
pub fn weighted_return(closes: &[f64]) -> Option<f64> {
    let n = closes.len();
    if n < LOOKBACKS[3] {
        return None;
    }
    let last = closes[n - 1];
    if !last.is_finite() {
        return None;
    }
    let ret = |lb: usize| -> f64 {
        let base = closes[n - lb];
        if !base.is_finite() || base <= 0.0 {
            0.0
        } else {
            last / base - 1.0
        }
    };
    let (q1, q2, q3, q4) = (
        ret(LOOKBACKS[0]),
        ret(LOOKBACKS[1]),
        ret(LOOKBACKS[2]),
        ret(LOOKBACKS[3]),
    );
    Some(Q1_WEIGHT * q1 + q2 + q3 + q4)
}

/// One member's rating.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct RsRating {
    /// 1–99.
    pub rating: u32,
    /// The raw four-quarter score.
    pub weighted_score: f64,
    pub is_leader: bool,
    pub is_laggard: bool,
}

/// Why a cross-section has no map.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "code", rename_all = "SCREAMING_SNAKE_CASE")]
pub enum RsMapMiss {
    /// Fewer than [`MIN_SYMBOLS`] members could be scored.
    TooFewSymbols { scored: usize },
    /// Every score is equal: the percentile would make everyone a leader.
    ZeroDispersion { scored: usize },
    /// The pool's market-cap floor has no input (the KR value master snapshot
    /// is not knowable): no pool, so no map — never a pool without the floor.
    PoolInputMissing,
}

/// `compute_rs_ratings`: every member with a score, rated against the others.
///
/// # Errors
///
/// [`RsMapMiss`] when the cross-section cannot rank.
pub fn rs_ratings<K: Ord + Clone>(
    closes: &BTreeMap<K, Vec<f64>>,
) -> Result<BTreeMap<K, RsRating>, RsMapMiss> {
    let mut scores: BTreeMap<K, f64> = BTreeMap::new();
    for (key, series) in closes {
        if let Some(score) = weighted_return(series)
            && score.is_finite()
        {
            scores.insert(key.clone(), score);
        }
    }
    if scores.len() < MIN_SYMBOLS {
        return Err(RsMapMiss::TooFewSymbols {
            scored: scores.len(),
        });
    }
    let distribution: Vec<f64> = scores.values().copied().collect();
    let max = distribution
        .iter()
        .copied()
        .fold(f64::NEG_INFINITY, f64::max);
    let min = distribution.iter().copied().fold(f64::INFINITY, f64::min);
    if max == min {
        return Err(RsMapMiss::ZeroDispersion {
            scored: scores.len(),
        });
    }
    Ok(scores
        .into_iter()
        .map(|(key, score)| {
            let rating = percentile_rank(score, &distribution);
            (
                key,
                RsRating {
                    rating,
                    weighted_score: score,
                    is_leader: rating >= LEADER_PCT,
                    is_laggard: rating <= LAGGARD_PCT,
                },
            )
        })
        .collect())
}

/// The `n` most liquid members (module doc, "Pool"): `turnover` is the
/// as-of session's traded value at one money scale, `None` when unknown.
pub fn liquid_pool<K: Ord + Clone>(members: &[(K, Option<i128>)], n: usize) -> Vec<K> {
    let mut ranked: Vec<&(K, Option<i128>)> = members.iter().collect();
    ranked.sort_by(|(ka, ta), (kb, tb)| match (ta, tb) {
        (Some(a), Some(b)) => b.cmp(a).then_with(|| ka.cmp(kb)),
        (Some(_), None) => core::cmp::Ordering::Less,
        (None, Some(_)) => core::cmp::Ordering::Greater,
        (None, None) => ka.cmp(kb),
    });
    ranked
        .into_iter()
        .take(n)
        .map(|(key, _)| key.clone())
        .collect()
}
