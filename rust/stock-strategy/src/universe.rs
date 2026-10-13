//! `STRATEGY.md` §2 KR universe floors — pure, no clock and no I/O: the
//! market-cap floor (500억 since owner decision 2026-10-12 14:1x,
//! [`GATE_MIN_MARKET_CAP_KRW`]; the recalibration cohort keeps 1,000억), the liquidity floor — **fixed at 10억 since owner
//! decision 2026-10-12 14:0x** ([`OWNER_FIXED_FLOOR_KRW`]; the monthly
//! recalibration below is still computed and recorded beside it, not applied)
//! — and the predicate a discovery applies. The
//! designation exclusions (관리·투자위험·경고·정리매매·거래정지) are
//! `stock_data::kr_status`'s; the host joins the three
//! (`stock-host` `composition/universe.rs`).
//!
//! # The recalibration — the legacy rule, verbatim
//!
//! `stockbot/markets/kr/sources/krx_universe.py` (2026-09-06 "L1 유동성 하한
//! 재교정", `STRATEGY.md` §2 "20세션 거래대금 분위 0.6513 재교정, 클램프 [10억,
//! 50억], 넓히기만"; the 2026-09 value 28.07억 is this rule's output on
//! 2026-08-04 … 09-01):
//!
//! * **Samples** ([`collect_samples`], `collect_liquidity_samples`): the
//!   newest sessions first, at most `3 × lookback` of them; a session whose
//!   cross-section holds fewer than [`MIN_CROSS_SECTION`] instruments, or no
//!   cap-eligible instrument with an official traded value, is skipped and
//!   counted; [`LOOKBACK_SESSIONS`] usable sessions end the walk.
//! * **Cohort** ([`eligible_turnovers`]): the instruments of the session whose
//!   market cap is at least [`MIN_MARKET_CAP_KRW`], their official traded
//!   value (KRX `ACC_TRDVAL` — never `close × volume`), positive and finite.
//! * **Estimator** ([`compute_liquidity_floor`]): the median over the usable
//!   sessions of each session's [`QUANTILE`] quantile (linear interpolation,
//!   `statistics.quantiles` "inclusive"); fewer than [`MIN_SAMPLE_SESSIONS`]
//!   usable sessions is the fixed floor ([`FloorBasis::FixedFallback`]); the
//!   value is clamped to [[`CLAMP_LOW_KRW`], [`FIXED_FLOOR_KRW`]].
//! * **When** ([`anchor_session`], `liquidity_floor_needs_refresh`): the
//!   legacy ledger was recomputed by the first scan that saw a session of a
//!   new month — over the samples ending at that session. A decision reads
//!   the floor of the samples ending at the **first session of the month of
//!   the latest completed session it knows**: the same value for a whole
//!   month, and the same value a replay of the instant reads.
//!
//! Every number here is the legacy's constant; nothing is re-estimated.
//!
//! # The applied value (owner decision 2026-10-12 14:0x)
//!
//! 정민님: the KR judging floor goes from 50억 to 10억 so the 10–50억 tier can be bought (R2,
//! `docs/research/2026-10-12-r1-r2-surge-watchlist/RESULTS.md`: the tier selects as well; an
//! order of 1,000만 is 0.48 % of its median 20-session traded value). [`compute_liquidity_floor`]
//! applies [`OWNER_FIXED_FLOOR_KRW`] whatever the samples say — basis
//! [`FloorBasis::OwnerFixed`] — and keeps the recalibrated quantile in `raw_quantile_krw` (the
//! floor widens only: 10억 is the old clamp's bottom). The §5-1 X-1 intraday floor is not this value: since 2026-10-05 it is its own regular-session
//! recalibration (`x1_floor.rs`, `legacy_liquidity_floor` over regular-session turnover) and stays
//! so — the owner's 10억 is a full-day number for the §2 universe gate. Since owner decision
//! 2026-10-13 05:0x (review A A3-1) the gate compares it with the **mean official traded value of
//! the 20 completed sessions** through the as-of session (R2's measure; a day of dried-up trading
//! before a move no longer drops a name — the 10-12 movers), not one day's
//! (`stock-host` `universe_gate.rs`; fewer than 20 known sessions = not judged).

use chrono::NaiveDate;
use serde::Serialize;

/// `KR_MIN_MARKET_CAP_KRW`: 1,000억 — the recalibration's cohort ([`eligible_turnovers`], read by
/// the recorded legacy floor and by the X-1 regular-session floor), no longer the gate's floor.
pub const MIN_MARKET_CAP_KRW: f64 = 100_000_000_000.0;
/// The §2 gate's market-cap floor since owner decision 2026-10-12 14:1x: 500억 (R2-b,
/// `docs/research/2026-10-12-r1-r2-surge-watchlist/RESULTS.md` — no sign of weaker selection
/// under 1,000억; cap approximated there). [`kr_universe`] reads it.
pub const GATE_MIN_MARKET_CAP_KRW: f64 = 50_000_000_000.0;
/// Rule id of the §2 gate's floors (cap 500억, liquidity [`OWNER_FIXED_FLOOR_KRW`] against the
/// [`GATE_TURNOVER_SESSIONS`]-session mean official traded value, owner 2026-10-13 05:0x).
pub const KR_UNIVERSE_RULE: &str = "kr_universe.cap-500eok.liquidity-10eok-mean20.2026-10-13";
/// The completed sessions the gate's traded value is the mean of (owner 2026-10-13 05:0x).
pub const GATE_TURNOVER_SESSIONS: usize = 20;
/// The fewest known sessions a mean is judged on (lead 46 2026-10-13: a new listing is often a
/// mover): from this many to [`GATE_TURNOVER_SESSIONS`] the mean of the known ones, fewer is
/// not judged.
pub const GATE_TURNOVER_MIN_SESSIONS: usize = 5;
/// `KR_MIN_TURNOVER_KRW`: the fixed floor (50억) and the clamp's top.
pub const FIXED_FLOOR_KRW: f64 = 5_000_000_000.0;
/// `KR_MEASUREMENT_MIN_TURNOVER_KRW`: the clamp's bottom (10억).
pub const CLAMP_LOW_KRW: f64 = 1_000_000_000.0;
/// `KR_LIQUIDITY_FLOOR_QUANTILE`: the quantile 50억 sat at in 2026-01.
pub const QUANTILE: f64 = 0.6513;
/// `KR_LIQUIDITY_LOOKBACK_DAYS`.
pub const LOOKBACK_SESSIONS: usize = 20;
/// `KR_LIQUIDITY_MIN_SAMPLE_DAYS`.
pub const MIN_SAMPLE_SESSIONS: usize = 10;
/// `KR_LIQUIDITY_MIN_CROSS_SECTION`.
pub const MIN_CROSS_SECTION: usize = 500;
/// The applied floor since owner decision 2026-10-12 14:0x: 10억, fixed (module doc).
pub const OWNER_FIXED_FLOOR_KRW: f64 = 1_000_000_000.0;
/// Rule id of this reading (stamped beside the value it gives).
pub const LIQUIDITY_FLOOR_RULE: &str = "kr_liquidity_floor.owner-fixed-10eok.2026-10-12";

/// Where an applied floor comes from (`FLOOR_BASIS_*`, the legacy codes).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum FloorBasis {
    /// The quantile, inside the clamp.
    QuantileRecalibrated,
    /// The quantile under 10억: raised to it.
    QuantileClampedLow,
    /// The quantile over 50억: lowered to it (the floor only widens).
    QuantileClampedHigh,
    /// Too few usable sessions, or a non-finite quantile: the fixed 50억.
    FixedFallback,
    /// Owner decision 2026-10-12: 10억 whatever the samples say (the quantile is recorded).
    OwnerFixed,
}

impl FloorBasis {
    /// The legacy code (`turnover_floor_basis`).
    pub const fn code(self) -> &'static str {
        match self {
            FloorBasis::QuantileRecalibrated => "quantile_recalibrated",
            FloorBasis::QuantileClampedLow => "quantile_clamped_low",
            FloorBasis::QuantileClampedHigh => "quantile_clamped_high",
            FloorBasis::FixedFallback => "fixed_fallback",
            FloorBasis::OwnerFixed => "owner_fixed_10eok",
        }
    }
}

/// One applied floor and its lineage (the legacy `LiquidityFloor`).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LiquidityFloor {
    /// The floor applied, KRW.
    pub value_krw: f64,
    pub basis: FloorBasis,
    /// The quantile before the clamp; `None` = not computed.
    pub raw_quantile_krw: Option<f64>,
    /// Usable sessions read.
    pub sample_sessions: usize,
    pub sample_first: Option<NaiveDate>,
    pub sample_last: Option<NaiveDate>,
    /// Sessions skipped (partial cross-section, no official traded value).
    pub skipped_sessions: usize,
    /// Median cohort size over the usable sessions.
    pub cohort_median: Option<f64>,
}

/// One instrument of one session's cross-section: its official traded value
/// and its market cap, KRW (`None` = not known).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CrossRow {
    pub turnover: Option<f64>,
    pub market_cap: Option<f64>,
}

/// `quantile_of_sorted`: the `q` quantile of ascending `values`, linear
/// interpolation; `None` for no value.
pub fn quantile_of_sorted(values: &[f64], q: f64) -> Option<f64> {
    let n = values.len();
    match n {
        0 => None,
        1 => Some(values[0]),
        _ => {
            let q = q.clamp(0.0, 1.0);
            let pos = q * (n - 1) as f64;
            let lo = pos.floor();
            let hi = pos.ceil();
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let (lo_i, hi_i) = (lo as usize, hi as usize);
            if lo_i == hi_i {
                Some(values[lo_i])
            } else {
                Some(values[lo_i] + (values[hi_i] - values[lo_i]) * (pos - lo))
            }
        }
    }
}

/// `eligible_turnovers`: the cap-eligible instruments' official traded
/// values, ascending.
pub fn eligible_turnovers(cross: &[CrossRow]) -> Vec<f64> {
    let mut out: Vec<f64> = cross
        .iter()
        .filter_map(|row| {
            let turnover = row.turnover.filter(|t| t.is_finite() && *t > 0.0)?;
            row.market_cap
                .filter(|cap| cap.is_finite() && *cap >= MIN_MARKET_CAP_KRW)
                .map(|_| turnover)
        })
        .collect();
    out.sort_by(f64::total_cmp);
    out
}

/// `collect_liquidity_samples` over `newest_first` sessions (at most
/// `3 × LOOKBACK_SESSIONS` are read): the usable samples oldest first, and
/// the sessions skipped.
pub fn collect_samples<I>(newest_first: I) -> (Vec<(NaiveDate, Vec<f64>)>, usize)
where
    I: IntoIterator<Item = (NaiveDate, Vec<CrossRow>)>,
{
    let mut samples = Vec::new();
    let mut skipped = 0;
    for (date, cross) in newest_first.into_iter().take(3 * LOOKBACK_SESSIONS) {
        if cross.len() < MIN_CROSS_SECTION {
            skipped += 1;
            continue;
        }
        let turnovers = eligible_turnovers(&cross);
        if turnovers.is_empty() {
            skipped += 1;
            continue;
        }
        samples.push((date, turnovers));
        if samples.len() >= LOOKBACK_SESSIONS {
            break;
        }
    }
    samples.reverse();
    (samples, skipped)
}

/// The median of `values` (the legacy `_median`): `None` for none.
pub(crate) fn median(mut values: Vec<f64>) -> Option<f64> {
    values.retain(|v| v.is_finite());
    if values.is_empty() {
        return None;
    }
    values.sort_by(f64::total_cmp);
    let mid = values.len() / 2;
    Some(if values.len() % 2 == 1 {
        values[mid]
    } else {
        f64::midpoint(values[mid - 1], values[mid])
    })
}

/// The applied floor (module doc, "The applied value"): [`OWNER_FIXED_FLOOR_KRW`], basis
/// [`FloorBasis::OwnerFixed`], with the legacy recalibration's lineage (`raw_quantile_krw`,
/// samples) kept for the record. `samples` oldest first.
pub fn compute_liquidity_floor(
    samples: &[(NaiveDate, Vec<f64>)],
    skipped: usize,
) -> LiquidityFloor {
    LiquidityFloor {
        value_krw: OWNER_FIXED_FLOOR_KRW,
        basis: FloorBasis::OwnerFixed,
        ..legacy_liquidity_floor(samples, skipped)
    }
}

/// The legacy recalibration (module doc, "The recalibration"), no longer applied: kept so the
/// record shows what it would have said. `samples` oldest first.
pub fn legacy_liquidity_floor(samples: &[(NaiveDate, Vec<f64>)], skipped: usize) -> LiquidityFloor {
    let usable: Vec<&(NaiveDate, Vec<f64>)> =
        samples.iter().filter(|(_, v)| !v.is_empty()).collect();
    let cohort_median = median(usable.iter().map(|(_, v)| v.len() as f64).collect());
    let first = usable.first().map(|(d, _)| *d);
    let last = usable.last().map(|(d, _)| *d);
    let fixed = |raw: Option<f64>| LiquidityFloor {
        value_krw: FIXED_FLOOR_KRW,
        basis: FloorBasis::FixedFallback,
        raw_quantile_krw: raw,
        sample_sessions: usable.len(),
        sample_first: first,
        sample_last: last,
        skipped_sessions: skipped,
        cohort_median,
    };
    if usable.len() < MIN_SAMPLE_SESSIONS {
        return fixed(None);
    }
    let raw = median(
        usable
            .iter()
            .filter_map(|(_, v)| quantile_of_sorted(v, QUANTILE))
            .collect(),
    );
    let Some(raw) = raw.filter(|r| r.is_finite()) else {
        return fixed(None);
    };
    let (value_krw, basis) = if raw < CLAMP_LOW_KRW {
        (CLAMP_LOW_KRW, FloorBasis::QuantileClampedLow)
    } else if raw > FIXED_FLOOR_KRW {
        (FIXED_FLOOR_KRW, FloorBasis::QuantileClampedHigh)
    } else {
        (raw, FloorBasis::QuantileRecalibrated)
    };
    LiquidityFloor {
        value_krw,
        basis,
        raw_quantile_krw: Some(raw),
        sample_sessions: usable.len(),
        sample_first: first,
        sample_last: last,
        skipped_sessions: skipped,
        cohort_median,
    }
}

/// The session the floor of a decision is computed through (module doc,
/// "When"): the first session of the month of `latest` — the latest completed
/// session the decision knows — given that month's sessions up to `latest`,
/// ascending.
pub fn anchor_session(month_sessions_through_latest: &[NaiveDate]) -> Option<NaiveDate> {
    month_sessions_through_latest.first().copied()
}

/// The §2 verdict on one instrument.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub enum UniverseVerdict {
    /// Both floors pass.
    Pass,
    /// A floor fails: excluded.
    Below {
        /// `MARKET_CAP` or `LIQUIDITY`.
        floor: &'static str,
        value: f64,
        threshold: f64,
    },
    /// A floor's input is not known: not judged (never a pass).
    Unknown {
        /// What is missing.
        why: String,
    },
}

/// `passes_kr_universe` with the unknowns told apart: `market_cap` and
/// `turnover` (the as-of session's official traded value) in KRW, `floor` the
/// applied liquidity floor.
pub fn kr_universe(market_cap: Option<f64>, turnover: Option<f64>, floor: f64) -> UniverseVerdict {
    let Some(cap) = market_cap.filter(|c| c.is_finite()) else {
        return UniverseVerdict::Unknown {
            why: "시총 값 없음".to_owned(),
        };
    };
    if cap < GATE_MIN_MARKET_CAP_KRW {
        return UniverseVerdict::Below {
            floor: "MARKET_CAP",
            value: cap,
            threshold: GATE_MIN_MARKET_CAP_KRW,
        };
    }
    let Some(turnover) = turnover.filter(|t| t.is_finite()) else {
        return UniverseVerdict::Unknown {
            why: "20세션 평균 공식 거래대금 값 없음".to_owned(),
        };
    };
    if turnover < floor {
        return UniverseVerdict::Below {
            floor: "LIQUIDITY",
            value: turnover,
            threshold: floor,
        };
    }
    UniverseVerdict::Pass
}
