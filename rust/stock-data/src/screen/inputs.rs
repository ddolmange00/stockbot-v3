//! The seven screener input tags the Rust runner reads but had no producer for
//! (`screeners.rs` [`super::screeners::tags`]): `FUND_QUALITY_STRONG`,
//! `SUE_EARNINGS_PREMIUM`, `SUPPLY_FOREIGN_INST_STREAK`, `SUPPLY_ACCELERATING`,
//! `SHORT_COVER_CANDIDATE` (here), `THEME_CLUSTER_MEMBER` /
//! `THEME_LEADER_CANDIDATE` (no source — [`THEME_SOURCE_MISSING`]).
//!
//! Each kernel is a port of the legacy producer that emitted the tag, with the
//! legacy thresholds unchanged:
//!
//! | tag | legacy producer | rule |
//! |---|---|---|
//! | `FUND_QUALITY_STRONG` | `signals/enrich/fundamentals.py` `fundamentals_vote` | Piotroski F ≥ 7 with ≥ 7 of 9 criteria evaluable |
//! | `SUE_EARNINGS_PREMIUM` | same, over `signals/fundamentals/sue_pead.py` `compute_sue` | SUE grade `strong_premium`/`moderate_premium` (SUE > 1.5), never on the surprise-% fallback |
//! | `SUPPLY_FOREIGN_INST_STREAK` · `SUPPLY_ACCELERATING` | `signals/enrich/flow.py` `supply_flow_vote` over `flow_signals/supply_flow.py` | foreign **and** institution net > 0 on the last ≥ 3 sessions; the latest combined net above the mean of the streak's earlier days |
//! | `SHORT_COVER_CANDIDATE` | `signals/enrich/flow.py` `short_interest_vote` over `flow_signals/short_interest.py` | short-balance ratio fell ≥ 30 % against 5 observations back |
//!
//! # Three states, stricter than the legacy where the legacy guessed
//!
//! The legacy read one bag of tags, so "the producer could not tell" and "the
//! producer said no" were the same missing tag. The Rust screen keeps three
//! states ([`TagState`]); a kernel here answers `Absent` only when its rule was
//! evaluated on enough data and said no, and `Unknown` (with a reason) when
//! the data could not decide — too few criteria, too short an EPS history, a
//! surprise-% fallback, flows or balances older than the legacy staleness
//! limit, fewer than two balance observations. Where the legacy emitted no tag
//! on such data the screen now says *undecided* instead of *no*; it never says
//! *yes* on data the legacy would not have tagged.
//!
//! Nothing here reads a clock, a file or the environment: the caller chooses
//! which rows were knowable (PIT) and passes the decision date.

use super::pyf::py_sum;
pub use super::screeners::TagState;

/// `fundamentals_vote(strong_f=7)`.
pub const FUND_STRONG_F: i32 = 7;
/// `fundamentals_vote(min_coverage=7)`.
pub const FUND_MIN_COVERAGE: i32 = 7;

/// `SupplyFlowParams.min_streak`.
pub const SUPPLY_MIN_STREAK: usize = 3;
/// `flow._SUPPLY_MAX_STALE_DAYS`: flows older than this many calendar days
/// before the decision date are not used (T+1 measured + holiday buffer).
pub const SUPPLY_MAX_STALE_DAYS: i32 = 6;

/// `ShortInterestParams.lookback_days` — observations back, not calendar days.
pub const SHORT_LOOKBACK: usize = 5;
/// `ShortInterestParams.cover_drop_threshold`.
pub const SHORT_COVER_DROP: f64 = 0.30;
/// `ShortInterestParams.surge_threshold`.
pub const SHORT_SURGE: f64 = 0.30;
/// `flow._SHORT_MAX_STALE_DAYS` (T+6 measured on the KRX balance + holiday buffer).
pub const SHORT_MAX_STALE_DAYS: i32 = 12;

/// The legacy theme tags were news-title keyword clusters of the scan's own
/// candidates (`market_context/theme_cluster.py`, titles from the Naver news
/// crawl, which `plan/DAT.md` DAT-24 excludes), and `STRATEGY.md` §3-6 names
/// `data/knowledge/theme_taxonomy.v1` (DAT-18), which does not exist. No
/// producer here: both theme tags stay `Unknown` with this reason.
pub const THEME_SOURCE_MISSING: &str = "THEME_SOURCE_MISSING";

/// Why a tag is `Unknown`.
pub mod reasons {
    /// No two consecutive annual periods passed the Piotroski gate, or none
    /// of the nine criteria was evaluable.
    pub const NO_SCORE: &str = "PIOTROSKI_NO_SCORE";
    /// Fewer than [`super::FUND_MIN_COVERAGE`] criteria evaluable.
    pub const LOW_COVERAGE: &str = "PIOTROSKI_LOW_COVERAGE";
    /// Fewer than three EPS points, or fewer than four (the standardized SUE
    /// needs two historical changes).
    pub const SHORT_EPS_HISTORY: &str = "SUE_EPS_HISTORY_SHORT";
    /// The historical changes have zero spread — only the surprise-% fallback
    /// exists, which the legacy never tagged.
    pub const SUE_FALLBACK: &str = "SUE_FALLBACK_ONLY";
    /// No flow rows for the instrument.
    pub const NO_FLOWS: &str = "FLOWS_MISSING";
    /// The newest flow row is older than [`super::SUPPLY_MAX_STALE_DAYS`].
    pub const FLOWS_STALE: &str = "FLOWS_STALE";
    /// No balance rows.
    pub const NO_BALANCE: &str = "SHORT_BALANCE_MISSING";
    /// The newest balance row is older than [`super::SHORT_MAX_STALE_DAYS`].
    pub const BALANCE_STALE: &str = "SHORT_BALANCE_STALE";
    /// Fewer than two observations, or a non-positive / non-finite base.
    pub const BALANCE_SHORT: &str = "SHORT_BALANCE_HISTORY_SHORT";
}

/// One tag's answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TagVerdict {
    /// The screen's state.
    pub state: TagState,
    /// Why it is `Unknown`; `None` when decided.
    pub reason: Option<&'static str>,
}

impl TagVerdict {
    /// Decided: present or absent.
    pub const fn decided(present: bool) -> TagVerdict {
        TagVerdict {
            state: if present {
                TagState::Present
            } else {
                TagState::Absent
            },
            reason: None,
        }
    }

    /// Undecided, for `reason`.
    pub const fn unknown(reason: &'static str) -> TagVerdict {
        TagVerdict {
            state: TagState::Unknown,
            reason: Some(reason),
        }
    }
}

// ── FUND_QUALITY_STRONG ─────────────────────────────────────────────────────

/// `FUND_QUALITY_STRONG` from a Piotroski F-Score and its coverage
/// (`stock_analysis::piotroski::score`); `None` = no score.
pub fn fund_quality_strong(score: Option<(i32, i32)>) -> TagVerdict {
    match score {
        None => TagVerdict::unknown(reasons::NO_SCORE),
        Some((_, coverage)) if coverage < FUND_MIN_COVERAGE => {
            TagVerdict::unknown(reasons::LOW_COVERAGE)
        }
        Some((f_score, _)) => TagVerdict::decided(f_score >= FUND_STRONG_F),
    }
}

// ── SUE_EARNINGS_PREMIUM ────────────────────────────────────────────────────

/// `SueParams` (defaults).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SueParams {
    /// Fewest EPS points (`min_quarters`).
    pub min_points: usize,
    /// `strong_premium_sue`.
    pub strong_premium: f64,
    /// `moderate_premium_sue`.
    pub moderate_premium: f64,
    /// `weak_premium_sue`.
    pub weak_premium: f64,
    /// `weak_drift_sue`.
    pub weak_drift: f64,
    /// `moderate_drift_sue`.
    pub moderate_drift: f64,
}

impl Default for SueParams {
    fn default() -> SueParams {
        SueParams {
            min_points: 3,
            strong_premium: 2.0,
            moderate_premium: 1.5,
            weak_premium: 1.0,
            weak_drift: -1.5,
            moderate_drift: -2.0,
        }
    }
}

/// `SueResult` (the fields a tag reads).
#[derive(Clone, Debug, PartialEq)]
pub struct Sue {
    /// `actual / std(historical)`; `None` on the fallback.
    pub value: Option<f64>,
    /// `strong_premium` … `strong_drift`; `_fallback` names never tag.
    pub grade: &'static str,
    /// The latest year-on-year EPS change.
    pub latest_surprise: f64,
    /// `std(historical)`; `None` on the fallback.
    pub std: Option<f64>,
    /// EPS points used.
    pub points: usize,
    /// No spread among the historical changes.
    pub fallback: bool,
}

/// `_grade_by_sue`.
fn grade_by_sue(sue: f64, p: &SueParams) -> &'static str {
    if sue > p.strong_premium {
        "strong_premium"
    } else if sue > p.moderate_premium {
        "moderate_premium"
    } else if sue > p.weak_premium {
        "weak_premium"
    } else if sue > -p.weak_premium {
        "noise"
    } else if sue > p.weak_drift {
        "weak_drift"
    } else if sue > p.moderate_drift {
        "moderate_drift"
    } else {
        "strong_drift"
    }
}

/// Sample standard deviation (`statistics.stdev`), two-pass. CPython computes
/// it exactly over fractions and rounds once; this is within a few ulps of
/// that, so a grade can differ only when SUE sits within ~1e-15 of a
/// threshold (pinned by `tests/golden_screen_inputs.rs`).
fn sample_stdev(values: &[f64]) -> f64 {
    let n = values.len();
    if n < 2 {
        return 0.0;
    }
    let mean = py_sum(values.iter().copied()) / n as f64;
    let ss = py_sum(values.iter().map(|v| (v - mean) * (v - mean)));
    (ss / (n - 1) as f64).sqrt()
}

/// `compute_sue`: same-period EPS **newest first** → SUE, `None` when fewer
/// than `min_points` finite points remain (non-finite points are dropped, as
/// in the legacy). The caller passes consecutive fiscal years only (the
/// legacy `eps_series_annual` stops at the first gap).
pub fn compute_sue(eps_newest_first: &[f64], p: &SueParams) -> Option<Sue> {
    let series: Vec<f64> = eps_newest_first
        .iter()
        .copied()
        .filter(|v| v.is_finite())
        .collect();
    if series.len() < p.min_points {
        return None;
    }
    let yoy: Vec<f64> = series.windows(2).map(|w| w[0] - w[1]).collect();
    if yoy.len() < 2 {
        return None;
    }
    let actual = yoy[0];
    let historical = &yoy[1..];
    let std = if historical.len() >= 2 {
        sample_stdev(historical)
    } else {
        0.0
    };
    if std == 0.0 || !std.is_finite() {
        return Some(Sue {
            value: None,
            grade: "fallback",
            latest_surprise: actual,
            std: None,
            points: series.len(),
            fallback: true,
        });
    }
    let value = actual / std;
    Some(Sue {
        value: Some(value),
        grade: grade_by_sue(value, p),
        latest_surprise: actual,
        std: Some(std),
        points: series.len(),
        fallback: false,
    })
}

/// `SUE_EARNINGS_PREMIUM` from [`compute_sue`]'s answer.
pub fn sue_premium(sue: Option<&Sue>) -> TagVerdict {
    match sue {
        None => TagVerdict::unknown(reasons::SHORT_EPS_HISTORY),
        Some(s) if s.fallback => {
            // Three points give one historical change: the legacy's zero
            // "std" there is a short history, not a flat one.
            if s.points < 4 {
                TagVerdict::unknown(reasons::SHORT_EPS_HISTORY)
            } else {
                TagVerdict::unknown(reasons::SUE_FALLBACK)
            }
        }
        Some(s) => TagVerdict::decided(matches!(s.grade, "strong_premium" | "moderate_premium")),
    }
}

// ── SUPPLY_FOREIGN_INST_STREAK · SUPPLY_ACCELERATING ────────────────────────

/// One session's net buying of foreigners and institutions, in one unit for
/// both (`InvestorFlowDay`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FlowDay {
    /// Session date (days since 1970-01-01).
    pub date: i32,
    /// Foreign net (+ buy).
    pub foreign: f64,
    /// Institution net (+ buy).
    pub institution: f64,
}

/// `SupplyFlowSignal`.
#[derive(Clone, Debug, PartialEq)]
pub struct SupplySignal {
    /// Trailing sessions with both nets > 0.
    pub combined_streak: usize,
    /// Trailing sessions with the foreign net > 0.
    pub foreign_streak: usize,
    /// Trailing sessions with the institution net > 0.
    pub inst_streak: usize,
    /// `Some` when the combined streak is ≥ 2.
    pub accelerating: Option<bool>,
    /// `combined_streak >= min_streak`.
    pub qualifies: bool,
    /// Date of the newest row.
    pub data_as_of: Option<i32>,
}

/// `_net`: a non-finite net counts as 0 (a gap never continues a streak).
fn net(v: f64) -> f64 {
    if v.is_finite() { v } else { 0.0 }
}

fn trailing(days: &[FlowDay], pred: impl Fn(&FlowDay) -> bool) -> usize {
    days.iter().rev().take_while(|d| pred(d)).count()
}

/// `compute_supply_flow_signal` over days **oldest first**.
pub fn supply_signal(days: &[FlowDay], min_streak: usize) -> SupplySignal {
    let combined = trailing(days, |d| net(d.foreign) > 0.0 && net(d.institution) > 0.0);
    let foreign = trailing(days, |d| net(d.foreign) > 0.0);
    let inst = trailing(days, |d| net(d.institution) > 0.0);
    let accelerating = (combined >= 2).then(|| {
        let window = &days[days.len() - combined..];
        let (prior, latest) = window.split_at(window.len() - 1);
        let latest = net(latest[0].foreign) + net(latest[0].institution);
        let prior_mean =
            py_sum(prior.iter().map(|d| net(d.foreign) + net(d.institution))) / prior.len() as f64;
        latest > prior_mean
    });
    SupplySignal {
        combined_streak: combined,
        foreign_streak: foreign,
        inst_streak: inst,
        accelerating,
        qualifies: combined >= min_streak,
        data_as_of: days.last().map(|d| d.date),
    }
}

/// The two supply tags for a decision on `decision_date`: `Unknown` without
/// rows or when the newest row is more than [`SUPPLY_MAX_STALE_DAYS`] old.
/// `SUPPLY_ACCELERATING` is absent when the combined streak is shorter than
/// two sessions (no streak can accelerate; the legacy reads the same).
pub fn supply_tags(signal: &SupplySignal, decision_date: i32) -> (TagVerdict, TagVerdict) {
    let Some(as_of) = signal.data_as_of else {
        let v = TagVerdict::unknown(reasons::NO_FLOWS);
        return (v, v);
    };
    if decision_date - as_of > SUPPLY_MAX_STALE_DAYS {
        let v = TagVerdict::unknown(reasons::FLOWS_STALE);
        return (v, v);
    }
    (
        TagVerdict::decided(signal.qualifies),
        TagVerdict::decided(signal.accelerating == Some(true)),
    )
}

// ── SHORT_COVER_CANDIDATE ───────────────────────────────────────────────────

/// One short-balance observation (`ShortBalanceDay`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BalanceDay {
    /// Observation date (days since 1970-01-01).
    pub date: i32,
    /// The balance measure the rule compares (KRX: balance ÷ listed shares in %).
    pub level: f64,
}

/// `ShortSignal` (the fields a tag reads).
#[derive(Clone, Debug, PartialEq)]
pub struct ShortSignal {
    /// `(current - prior) / prior`; `None` when it cannot be computed.
    pub rel_change: Option<f64>,
    /// `cover_drop >= cover threshold`.
    pub cover_meets: bool,
    /// `rel_change >= surge threshold`.
    pub surge_risk: bool,
    /// Date of the newest row.
    pub data_as_of: Option<i32>,
}

/// `compute_short_signal` over observations **oldest first**; `lookback`
/// counts observations (the legacy's index arithmetic).
pub fn short_signal(days: &[BalanceDay], lookback: usize) -> ShortSignal {
    let empty = ShortSignal {
        rel_change: None,
        cover_meets: false,
        surge_risk: false,
        data_as_of: days.last().map(|d| d.date),
    };
    let Some(latest) = days.last() else {
        return empty;
    };
    if !latest.level.is_finite() || days.len() < 2 {
        return empty;
    }
    let prior = days[days.len().saturating_sub(1 + lookback)].level;
    if !prior.is_finite() || prior <= 0.0 {
        return empty;
    }
    let rel = (latest.level - prior) / prior;
    ShortSignal {
        rel_change: Some(rel),
        cover_meets: -rel >= SHORT_COVER_DROP,
        surge_risk: rel >= SHORT_SURGE,
        data_as_of: Some(latest.date),
    }
}

/// `SHORT_COVER_CANDIDATE` for a decision on `decision_date`.
pub fn short_cover(signal: &ShortSignal, decision_date: i32) -> TagVerdict {
    let Some(as_of) = signal.data_as_of else {
        return TagVerdict::unknown(reasons::NO_BALANCE);
    };
    if decision_date - as_of > SHORT_MAX_STALE_DAYS {
        return TagVerdict::unknown(reasons::BALANCE_STALE);
    }
    match signal.rel_change {
        None => TagVerdict::unknown(reasons::BALANCE_SHORT),
        Some(_) => TagVerdict::decided(signal.cover_meets),
    }
}
