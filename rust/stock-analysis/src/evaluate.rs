//! Metric verdicts — a rule-for-rule port of `stockbot/analysis/metric_evaluations.py`
//! (`RULE_VERSION` below is that module's; the golden `tests/metric_evaluations_golden.rs`
//! replays the Python module's own outputs).
//!
//! * group = same market, same `sector`; sample = instruments with a value, self included; a
//!   sample under [`MIN_SECTOR_SAMPLE`] is `NOT_READY` with its reason.
//! * percentile = (peers below + half the peers equal) ÷ (sample − 1) × 100, rounded to one
//!   decimal the way Python's `round(x, 1)` rounds (half-to-even on the exact binary value).
//! * position HIGH ≥ 66.67 · LOW ≤ 33.33 · else MIDDLE; verdict by the metric's direction.
//! * own history = the annual periods' values in fiscal-year order, at least three, the latest
//!   of which must be the period the value came from.
//! * PER/PBR ≤ 0 are left out of comparisons.
//!
//! Peers are grouped by sector once ([`SectorIndex`]), so one evaluation reads its sector's
//! values instead of the whole market — the result is the same as the Python scan.

use std::collections::HashMap;

/// `metric_evaluations.RULE_VERSION`.
pub const RULE_VERSION: &str = "metric-eval.2026-09-27.1";
/// Smallest sector sample that is compared.
pub const MIN_SECTOR_SAMPLE: usize = 8;
/// Fewest annual values an own-history comparison needs.
pub const MIN_SELF_SAMPLE: usize = 3;
/// Percentile at or above which a value is HIGH.
pub const HIGH_AT: f64 = 66.67;
/// Percentile at or below which a value is LOW.
pub const LOW_AT: f64 = 33.33;
/// The reason of a metric that has no past series in the stored analysis.
pub const NO_HISTORY: &str = "과거 시계열 없음 — 분석 정본은 최신 한 값만 저장";

/// Which end of the scale is favourable.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    /// A high value is favourable.
    Higher,
    /// A low value is favourable.
    Lower,
    /// No favourable end (size, volatility, price position).
    None,
}

impl Direction {
    /// The wire code.
    pub const fn code(self) -> &'static str {
        match self {
            Direction::Higher => "HIGHER_IS_FAVORABLE",
            Direction::Lower => "LOWER_IS_FAVORABLE",
            Direction::None => "NONE",
        }
    }
}

/// One metric's rule.
#[derive(Clone, Copy, Debug)]
pub struct MetricSpec {
    /// Metric key.
    pub key: &'static str,
    /// Unit (`currency` = the observation's own currency).
    pub unit: &'static str,
    /// Favourable direction.
    pub direction: Direction,
    /// The metric has an annual history.
    pub has_history: bool,
    /// Values ≤ 0 are left out of comparisons.
    pub positive_only: bool,
}

/// `metric_evaluations.METRICS`, same order.
pub const METRICS: [MetricSpec; 13] = [
    MetricSpec {
        key: "per",
        unit: "x",
        direction: Direction::Lower,
        has_history: false,
        positive_only: true,
    },
    MetricSpec {
        key: "pbr",
        unit: "x",
        direction: Direction::Lower,
        has_history: false,
        positive_only: true,
    },
    MetricSpec {
        key: "roa_pct",
        unit: "pct",
        direction: Direction::Higher,
        has_history: true,
        positive_only: false,
    },
    MetricSpec {
        key: "operating_margin_pct",
        unit: "pct",
        direction: Direction::Higher,
        has_history: true,
        positive_only: false,
    },
    MetricSpec {
        key: "gross_margin_pct",
        unit: "pct",
        direction: Direction::Higher,
        has_history: true,
        positive_only: false,
    },
    MetricSpec {
        key: "revenue_yoy_pct",
        unit: "pct",
        direction: Direction::Higher,
        has_history: true,
        positive_only: false,
    },
    MetricSpec {
        key: "debt_ratio_pct",
        unit: "pct",
        direction: Direction::Lower,
        has_history: true,
        positive_only: false,
    },
    MetricSpec {
        key: "current_ratio_pct",
        unit: "pct",
        direction: Direction::Higher,
        has_history: true,
        positive_only: false,
    },
    MetricSpec {
        key: "interest_coverage",
        unit: "x",
        direction: Direction::Higher,
        has_history: true,
        positive_only: false,
    },
    MetricSpec {
        key: "piotroski_f_score",
        unit: "score",
        direction: Direction::Higher,
        has_history: false,
        positive_only: false,
    },
    MetricSpec {
        key: "drawdown_from_close_pct",
        unit: "pct",
        direction: Direction::None,
        has_history: false,
        positive_only: false,
    },
    MetricSpec {
        key: "market_cap",
        unit: "currency",
        direction: Direction::None,
        has_history: false,
        positive_only: false,
    },
    MetricSpec {
        key: "realized_vol_annual_pct",
        unit: "pct",
        direction: Direction::None,
        has_history: false,
        positive_only: false,
    },
];

/// Index of `key` in [`METRICS`].
pub fn metric_index(key: &str) -> Option<usize> {
    METRICS.iter().position(|spec| spec.key == key)
}

/// One instrument's value of one metric, or why there is none.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Observation {
    /// The value.
    pub value: Option<f64>,
    /// Why there is no value.
    pub reason: Option<String>,
    /// When the value was known (RFC 3339 UTC, `…Z`).
    pub as_of: Option<String>,
    /// Period the value belongs to.
    pub period: Option<String>,
    /// Currency of a size value.
    pub unit: Option<String>,
}

impl Observation {
    /// A value.
    pub fn value(value: f64, as_of: Option<String>, period: Option<String>) -> Observation {
        Observation {
            value: Some(value),
            as_of,
            period,
            ..Observation::default()
        }
    }

    /// No value, and why.
    pub fn missing(
        reason: impl Into<String>,
        as_of: Option<String>,
        period: Option<String>,
    ) -> Observation {
        Observation {
            reason: Some(reason.into()),
            as_of,
            period,
            ..Observation::default()
        }
    }
}

/// One instrument as a comparison peer (`metric_evaluations.Peer`).
#[derive(Clone, Debug, PartialEq)]
pub struct Peer {
    /// Ticker.
    pub symbol: String,
    /// Sector label, `None` when unknown.
    pub sector: Option<String>,
    /// Analysis cutoff (RFC 3339 UTC).
    pub pit_cutoff: Option<String>,
    /// [`METRICS`]-ordered observations.
    pub observations: Vec<Observation>,
}

/// The same-sector block.
#[derive(Clone, Debug, PartialEq)]
pub struct SectorBlock {
    /// `READY` | `NOT_READY`.
    pub status: &'static str,
    /// Sector compared in.
    pub group: Option<String>,
    /// Instruments with a value, self included.
    pub sample: Option<usize>,
    /// Percentile (0–100, one decimal).
    pub percentile: Option<f64>,
    /// Rank from the top (1 = largest).
    pub rank_high: Option<usize>,
    /// Median of the sample.
    pub median: Option<f64>,
    /// `HIGH` | `MIDDLE` | `LOW`.
    pub position: Option<&'static str>,
    /// `FAVORABLE` | `NEUTRAL` | `UNFAVORABLE`.
    pub verdict: Option<&'static str>,
    /// Earliest peer cutoff.
    pub peer_as_of_min: Option<String>,
    /// Latest peer cutoff.
    pub peer_as_of_max: Option<String>,
    /// Why not ready.
    pub blank_reason: Option<String>,
}

/// The own-history block.
#[derive(Clone, Debug, PartialEq)]
pub struct SelfBlock {
    /// `READY` | `NOT_READY`.
    pub status: &'static str,
    /// Annual values found.
    pub sample: Option<usize>,
    /// Their period labels.
    pub periods: Vec<String>,
    /// Their values.
    pub values: Vec<f64>,
    /// Percentile of the latest among them.
    pub percentile: Option<f64>,
    /// Position of the latest.
    pub position: Option<&'static str>,
    /// Verdict of the latest.
    pub verdict: Option<&'static str>,
    /// Why not ready.
    pub blank_reason: Option<String>,
}

/// One metric's evaluation.
#[derive(Clone, Debug, PartialEq)]
pub struct MetricEvaluation {
    /// Metric key.
    pub metric: &'static str,
    /// Unit (a size metric carries the value's currency).
    pub unit: Option<String>,
    /// Direction code.
    pub direction: Direction,
    /// The instrument's value.
    pub value: Option<f64>,
    /// Its period.
    pub period: Option<String>,
    /// When it was known.
    pub as_of: Option<String>,
    /// `READY` when there is a value.
    pub status: &'static str,
    /// Why there is no value.
    pub blank_reason: Option<String>,
    /// Same-sector comparison.
    pub sector: SectorBlock,
    /// Own-history comparison.
    pub self_history: SelfBlock,
}

/// One instrument's evaluation.
#[derive(Clone, Debug, PartialEq)]
pub struct Evaluation {
    /// Latest input cutoff (self + every peer read).
    pub as_of: Option<String>,
    /// Instruments in the market, self included.
    pub universe_count: usize,
    /// [`METRICS`]-ordered results.
    pub metrics: Vec<MetricEvaluation>,
}

/// Python `round(x, 1)`: nearest one-decimal value, ties to even on the exact binary value.
pub fn round1(x: f64) -> f64 {
    // Rust's `{:.1}` formats the exact decimal expansion rounded half-to-even — the same
    // correctly rounded result CPython's `round()` gets from its dtoa.
    format!("{x:.1}").parse().unwrap_or(x)
}

fn eligible(spec: &MetricSpec, obs: &Observation) -> Option<f64> {
    let value = obs.value?;
    if spec.positive_only && value <= 0.0 {
        return None;
    }
    Some(value)
}

/// `(percentile, rank from the top, sample)` — sample includes the value itself.
pub fn percentile(value: f64, others: &[f64]) -> (f64, usize, usize) {
    let less = others.iter().filter(|v| **v < value).count();
    let equal = others.iter().filter(|v| **v == value).count();
    let greater = others.len() - less - equal;
    let n = others.len() + 1;
    let pct = if n > 1 {
        (less as f64 + equal as f64 / 2.0) / (n - 1) as f64 * 100.0
    } else {
        50.0
    };
    (round1(pct), greater + 1, n)
}

fn position(pct: f64) -> &'static str {
    if pct >= HIGH_AT {
        "HIGH"
    } else if pct <= LOW_AT {
        "LOW"
    } else {
        "MIDDLE"
    }
}

fn verdict(direction: Direction, position: &str) -> Option<&'static str> {
    if direction == Direction::None {
        return None;
    }
    if position == "MIDDLE" {
        return Some("NEUTRAL");
    }
    let favorable = (position == "HIGH") == (direction == Direction::Higher);
    Some(if favorable {
        "FAVORABLE"
    } else {
        "UNFAVORABLE"
    })
}

fn median(values: &mut [f64]) -> f64 {
    values.sort_by(f64::total_cmp);
    let mid = values.len() / 2;
    if values.len() % 2 == 1 {
        values[mid]
    } else {
        (values[mid - 1] + values[mid]) / 2.0
    }
}

/// Peers grouped by sector: sector → indices into the peer slice.
#[derive(Debug, Default)]
pub struct SectorIndex {
    groups: HashMap<String, Vec<usize>>,
}

impl SectorIndex {
    /// Groups `peers` by sector (peers without a sector belong to no group).
    pub fn new(peers: &[Peer]) -> SectorIndex {
        let mut groups: HashMap<String, Vec<usize>> = HashMap::new();
        for (i, peer) in peers.iter().enumerate() {
            if let Some(sector) = &peer.sector {
                groups.entry(sector.clone()).or_default().push(i);
            }
        }
        SectorIndex { groups }
    }
}

fn sector_block(
    spec: &MetricSpec,
    k: usize,
    me: &Peer,
    obs: &Observation,
    peers: &[Peer],
    index: &SectorIndex,
    stamps: &mut Vec<String>,
) -> SectorBlock {
    let mut block = SectorBlock {
        status: "NOT_READY",
        group: me.sector.clone(),
        sample: None,
        percentile: None,
        rank_high: None,
        median: None,
        position: None,
        verdict: None,
        peer_as_of_min: None,
        peer_as_of_max: None,
        blank_reason: None,
    };
    let Some(mine) = eligible(spec, obs) else {
        block.blank_reason = Some(
            obs.reason
                .clone()
                .unwrap_or_else(|| "0 이하 값은 비교에서 뺌".to_string()),
        );
        return block;
    };
    let Some(sector) = &me.sector else {
        block.blank_reason = Some("섹터 없음 — 기업 정보에 섹터 칸 없음".to_string());
        return block;
    };
    let members = index.groups.get(sector).map_or(&[][..], Vec::as_slice);
    let mut others: Vec<f64> = Vec::new();
    let mut group_stamps: Vec<String> = Vec::new();
    for &i in members {
        let peer = &peers[i];
        if peer.symbol == me.symbol {
            continue;
        }
        let peer_obs = &peer.observations[k];
        let Some(value) = eligible(spec, peer_obs) else {
            continue;
        };
        // A size is compared only within its currency.
        if spec.key == "market_cap" && peer_obs.unit != obs.unit {
            continue;
        }
        others.push(value);
        if let Some(stamp) = &peer.pit_cutoff {
            group_stamps.push(stamp.clone());
        }
    }
    block.sample = Some(others.len() + 1);
    if others.len() + 1 < MIN_SECTOR_SAMPLE {
        block.blank_reason = Some(format!(
            "같은 섹터에 값 있는 종목 {}개 — 최소 {MIN_SECTOR_SAMPLE}개",
            others.len() + 1
        ));
        return block;
    }
    let (pct, rank, n) = percentile(mine, &others);
    let pos = position(pct);
    group_stamps.sort();
    let mut all = others.clone();
    all.push(mine);
    block.status = "READY";
    block.sample = Some(n);
    block.percentile = Some(pct);
    block.rank_high = Some(rank);
    block.median = Some(median(&mut all));
    block.position = Some(pos);
    block.verdict = verdict(spec.direction, pos);
    block.peer_as_of_min = group_stamps.first().cloned();
    block.peer_as_of_max = group_stamps.last().cloned();
    stamps.extend(group_stamps);
    block
}

fn self_block(spec: &MetricSpec, obs: &Observation, history: &[(String, f64)]) -> SelfBlock {
    let mut block = SelfBlock {
        status: "NOT_READY",
        sample: None,
        periods: Vec::new(),
        values: Vec::new(),
        percentile: None,
        position: None,
        verdict: None,
        blank_reason: None,
    };
    if !spec.has_history {
        block.blank_reason = Some(NO_HISTORY.to_string());
        return block;
    }
    if obs.value.is_none() {
        block.blank_reason = obs.reason.clone();
        return block;
    }
    block.periods = history.iter().map(|(label, _)| label.clone()).collect();
    block.values = history.iter().map(|(_, value)| *value).collect();
    block.sample = Some(history.len());
    let latest_matches = history
        .last()
        .is_some_and(|(label, _)| Some(label) == obs.period.as_ref());
    if history.len() < MIN_SELF_SAMPLE || !latest_matches {
        block.blank_reason = Some(format!(
            "연간 값 {}개 — 최소 {MIN_SELF_SAMPLE}개(최근 연도 포함)",
            history.len()
        ));
        return block;
    }
    let (latest_value, earlier) = (
        history[history.len() - 1].1,
        &block.values[..history.len() - 1],
    );
    let (pct, _, _) = percentile(latest_value, earlier);
    let pos = position(pct);
    block.status = "READY";
    block.percentile = Some(pct);
    block.position = Some(pos);
    block.verdict = verdict(spec.direction, pos);
    block
}

/// `metric_evaluations.evaluate` for `me` (which is also expected among `peers`).
///
/// `histories[k]` = the annual `(period label, value)` series of metric `k` in fiscal-year
/// order (only read for metrics with a history).
pub fn evaluate(
    me: &Peer,
    histories: &[Vec<(String, f64)>],
    peers: &[Peer],
    index: &SectorIndex,
) -> Evaluation {
    let mut stamps: Vec<String> = me.pit_cutoff.iter().cloned().collect();
    let mut metrics = Vec::with_capacity(METRICS.len());
    for (k, spec) in METRICS.iter().enumerate() {
        let obs = &me.observations[k];
        let sector = sector_block(spec, k, me, obs, peers, index, &mut stamps);
        let history = histories.get(k).map_or(&[][..], Vec::as_slice);
        let unit = if spec.unit == "currency" {
            obs.unit.clone()
        } else {
            Some(spec.unit.to_string())
        };
        metrics.push(MetricEvaluation {
            metric: spec.key,
            unit,
            direction: spec.direction,
            value: obs.value,
            period: obs.period.clone(),
            as_of: obs.as_of.clone(),
            status: if obs.value.is_some() {
                "READY"
            } else {
                "NOT_READY"
            },
            blank_reason: obs.reason.clone(),
            sector,
            self_history: self_block(spec, obs, history),
        });
    }
    let universe_count = peers.iter().filter(|p| p.symbol != me.symbol).count() + 1;
    Evaluation {
        as_of: stamps.into_iter().max(),
        universe_count,
        metrics,
    }
}
