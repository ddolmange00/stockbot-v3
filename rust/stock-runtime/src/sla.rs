//! Pure runtime SLA budgets and verdicts (`plan/OPS.md` OPS-15, OPS-17
//! "RSS/CPU/IO/network 회귀 예산", `ARCHITECTURE.md` §2-b SLA three axes,
//! `aibrain/intake/IN-0011.md` §18, `plan/impl/IMP-90-FAULT-SOAK.md` §11~§13).
//!
//! [`crate::soak`] answers "did a five-day window hold?" after the fact. This
//! module answers the question the running host has to answer every few
//! minutes: **against the declared budget, where does the process stand right
//! now?** It reads the same [`SoakSample`] rows, reuses [`MemorySummary`] and
//! [`LatencyHistogram`] for every reduction, and adds nothing but the
//! comparison.
//!
//! Four rules shape it:
//!
//! * **`NOT_MEASURED` is not `PASS`.** A budget nobody fixed, a window too
//!   short to regress, a gauge whose producer is not wired, a workload that
//!   never ran in the window — each is its own [`SlaStatus::NotMeasured`] with a
//!   named [`SlaGap`]. Nothing here can turn "we did not look" into "it was
//!   fine", and zero observations are never a latency of zero.
//! * **No invented numbers.** Every limit says where it came from.
//!   [`SlaBudget::v1`] carries only the limits the canon fixes: `IMP-90`
//!   Acceptance's four zero-tolerance counts (duplicate order, orphan,
//!   unexplained reconcile divergence, unexpected restart — the same four
//!   [`crate::soak::SoakFailure`] already refuses). [`SlaBudget::v2`] pins the
//!   host loop, memory and WAL from a measured idle baseline.
//!   [`SlaBudget::v3`] adds the two §2-b workload latencies as declared,
//!   unmeasured priors `[U]` derived from the host tick and the bar cadence,
//!   and the zero deadline-miss rule `IN-0097` states. Anything else stays
//!   `None` with a `NOT_FIXED` note: `ARCHITECTURE.md` §2-b fixes SLA numbers
//!   after benchmarking, and a plausible-looking constant with no derivation is
//!   a number nobody derived.
//! * **Which axes have a producer is an input, not a guess.** [`evaluate`]
//!   takes a [`MeasuredMetrics`] set from the collector. A counter that is
//!   structurally zero because nothing increments it reports `NOT_MEASURED`,
//!   never a clean `PASS` against a zero budget.
//! * **One workload, one axis.** §2-b's THROUGHPUT, REACTION and POSITION are
//!   three different causal workloads — whole-universe processing, market
//!   change → candidate re-evaluation, position change → intent. No percentile
//!   of the host's own service loop is any of them, so that loop has its own
//!   axis ([`SlaAxis::Host`]). POSITION and REACTION read their own latency
//!   histograms from [`SoakSample::semantic`] and are judged on the window's
//!   merged histogram, so every observation weighs the same; THROUGHPUT has no
//!   series at all and stays [`SlaStatus::NotMeasured`] until something times a
//!   full pass.
//!
//! Purity is the crate's: no clock, no I/O. `generated_at_ns` arrives as an
//! argument, the same way every other instant in this crate does.
//!
//! The published shape is [`SLA_REPORT_SCHEMA`]; its file contract lives with
//! the host collector that writes it (`stock_host::observability`).

use std::collections::{BTreeMap, BTreeSet};

use crate::soak::{
    LatencyHistogram, MemorySummary, Quantile, SoakError, SoakSample, ThroughputCounters,
};

/// Schema tag of the published report. Changing any field changes this string.
///
/// `v3`: POSITION and REACTION each carry a p95 and a p99 metric judged on the
/// window's merged latency histogram ([`SoakSample::semantic`]), a window in
/// which such a workload never ran reports the `NO_OBSERVATIONS` gap, and every
/// verdict says whether the latest interval itself breaks its budget
/// ([`SlaVerdict::latest_breach`]). An older reader would meet metric codes, a
/// gap and a field it does not know, which is why the tag moved.
///
/// `v4`: every verdict names the producer its value came from
/// ([`SlaVerdict::producer`]), and the report carries the window's work counts
/// ([`SlaReport::throughput`]) and per-stage latencies ([`SlaReport::stages`]).
/// No budget and no verdict rule changed.
///
/// `v5`: every stage carries its tail beside the two quantiles
/// ([`SlaStage::max_ns`]). No budget and no verdict rule changed.
pub const SLA_REPORT_SCHEMA: &str = "sla_report.v5";

/// Hours a daily drift projection covers.
const HOURS_PER_DAY: i64 = 24;
/// One mebibyte, the unit [`MemorySummary::slope_mib_per_hour`] is stated in.
const MIB: f64 = 1_048_576.0;

/// The three §2-b service axes, the host loop they run on, and the two resource
/// axes underneath.
///
/// `ARCHITECTURE.md` §2-b names THROUGHPUT, REACTION and POSITION. `IN-0011`
/// §18 adds the two that decide whether those three keep holding for five days:
/// memory and durable state. [`SlaAxis::Host`] is the sixth and is not a §2-b
/// axis at all: it is the service loop the other five are observed from, and it
/// exists so that loop's latency is never reported as one of the three causal
/// workloads.
#[derive(
    Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
pub enum SlaAxis {
    /// Position change → intent. Ahead of a full scan (§2-b).
    #[serde(rename = "POSITION")]
    Position,
    /// Market change → candidate re-evaluation (§2-b).
    #[serde(rename = "REACTION")]
    Reaction,
    /// Whole-universe processing (§2-b).
    #[serde(rename = "THROUGHPUT")]
    Throughput,
    /// The host service loop itself: how long one `HostService::step` takes and
    /// how much work it is holding. Infrastructure, not a §2-b workload.
    #[serde(rename = "HOST")]
    Host,
    /// RSS, private commit and their drift (`IN-0011` §18, `IMP-90` §12).
    #[serde(rename = "MEMORY")]
    Memory,
    /// Durable state and the counts that must stay at zero (`IMP-90` Acceptance).
    #[serde(rename = "DURABILITY")]
    Durability,
}

impl SlaAxis {
    /// Stable contract string.
    pub const fn code(self) -> &'static str {
        match self {
            SlaAxis::Position => "POSITION",
            SlaAxis::Reaction => "REACTION",
            SlaAxis::Throughput => "THROUGHPUT",
            SlaAxis::Host => "HOST",
            SlaAxis::Memory => "MEMORY",
            SlaAxis::Durability => "DURABILITY",
        }
    }
}

/// How a metric is compared with its budget.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum MetricKind {
    /// Sampled level: peak and nearest-rank p95 both matter, so a breach the
    /// p95 absorbs is a [`SlaStatus::Warn`] rather than a failure.
    Gauge,
    /// Least-squares growth over the window. One number, pass or fail.
    Slope,
    /// Run-wide cumulative count. The last sample is the run total, and any
    /// excess over the budget is a failure — a duplicate order that the p95
    /// absorbs is still a duplicate order.
    Counter,
    /// A §2-b workload's latency, one [`LatencyHistogram`] per interval. The
    /// window is judged on the merged histogram, so every observation weighs the
    /// same whichever interval it fell in: `observed` is the window's quantile
    /// and a breach of it fails. An interval whose own quantile broke the
    /// budget while the window's held is a [`SlaStatus::Warn`]. Intervals in
    /// which the workload never ran add nothing; a window in which it never ran
    /// at all is [`SlaGap::NoObservations`].
    Quantile,
}

/// One quantity compared against one budget.
#[derive(
    Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
pub enum SlaMetric {
    /// Position change → intent latency, nearest-rank p95 of the window's
    /// merged histogram, nanoseconds (§2-b POSITION, [`SoakSample::semantic`]).
    #[serde(rename = "POSITION_INTENT_P95_NS")]
    PositionIntentP95Ns,
    /// Position change → intent latency, window p99, nanoseconds.
    #[serde(rename = "POSITION_INTENT_P99_NS")]
    PositionIntentP99Ns,
    /// Market change → candidate re-evaluation latency, nearest-rank p95 of the
    /// window's merged histogram, nanoseconds (§2-b REACTION).
    #[serde(rename = "REACTION_P95_NS")]
    ReactionP95Ns,
    /// Market change → candidate re-evaluation latency, window p99,
    /// nanoseconds.
    #[serde(rename = "REACTION_P99_NS")]
    ReactionP99Ns,
    /// Whole-universe processing time, nanoseconds (§2-b THROUGHPUT).
    ///
    /// No series, because [`SoakSample`] carries no such observation: nothing
    /// times a full-universe pass yet. It is declared so the axis reports
    /// `NOT_MEASURED` with a named gap instead of borrowing a number from
    /// another workload.
    #[serde(rename = "UNIVERSE_SCAN_LATENCY_NS")]
    UniverseScanLatencyNs,
    /// Nearest-rank p95 of the per-sample host service-loop step, nanoseconds.
    #[serde(rename = "HOST_STEP_P95_NS")]
    HostStepP95Ns,
    /// Nearest-rank p95 of the per-sample host service-loop p99, nanoseconds.
    #[serde(rename = "HOST_STEP_P99_NS")]
    HostStepP99Ns,
    /// Pending host work at the sampling instant (broker-side orders, capital
    /// reservations, unacknowledged frames), events.
    #[serde(rename = "QUEUE_DEPTH")]
    QueueDepth,
    /// Resident working set, bytes.
    #[serde(rename = "RSS_BYTES")]
    RssBytes,
    /// Private committed memory, bytes.
    #[serde(rename = "PRIVATE_COMMIT_BYTES")]
    PrivateCommitBytes,
    /// Least-squares RSS growth, bytes per hour.
    #[serde(rename = "RSS_SLOPE_BYTES_PER_HOUR")]
    RssSlopeBytesPerHour,
    /// Least-squares private-commit growth, bytes per hour.
    #[serde(rename = "PRIVATE_COMMIT_SLOPE_BYTES_PER_HOUR")]
    PrivateCommitSlopeBytesPerHour,
    /// RSS slope projected over 24 hours, bytes (`IN-0011` §18 "24h drift").
    #[serde(rename = "RSS_24H_DRIFT_BYTES")]
    Rss24hDriftBytes,
    /// Private-commit slope projected over 24 hours, bytes.
    #[serde(rename = "PRIVATE_COMMIT_24H_DRIFT_BYTES")]
    PrivateCommit24hDriftBytes,
    /// SQLite write-ahead log on disk, bytes.
    #[serde(rename = "WAL_BYTES")]
    WalBytes,
    /// Repeated logical orders since run start.
    #[serde(rename = "DUPLICATE_ORDERS")]
    DuplicateOrders,
    /// Unexpected process restarts since run start.
    #[serde(rename = "RESTARTS")]
    Restarts,
    /// Orphan children observed at the sampling instant.
    #[serde(rename = "ORPHAN_COUNT")]
    OrphanCount,
    /// Unexplained reconciliation divergences since run start.
    #[serde(rename = "RECONCILE_DIVERGENCES")]
    ReconcileDivergences,
    /// Position-management deadline misses since run start.
    #[serde(rename = "PM_DEADLINE_MISSES")]
    PmDeadlineMisses,
    /// Execution deadline misses since run start.
    #[serde(rename = "EXECUTION_DEADLINE_MISSES")]
    ExecutionDeadlineMisses,
}

impl SlaMetric {
    /// Every metric, in report order. The order is the JSON order.
    pub const ALL: [SlaMetric; 21] = [
        SlaMetric::PositionIntentP95Ns,
        SlaMetric::PositionIntentP99Ns,
        SlaMetric::ReactionP95Ns,
        SlaMetric::ReactionP99Ns,
        SlaMetric::UniverseScanLatencyNs,
        SlaMetric::HostStepP95Ns,
        SlaMetric::HostStepP99Ns,
        SlaMetric::QueueDepth,
        SlaMetric::RssBytes,
        SlaMetric::PrivateCommitBytes,
        SlaMetric::RssSlopeBytesPerHour,
        SlaMetric::PrivateCommitSlopeBytesPerHour,
        SlaMetric::Rss24hDriftBytes,
        SlaMetric::PrivateCommit24hDriftBytes,
        SlaMetric::WalBytes,
        SlaMetric::DuplicateOrders,
        SlaMetric::Restarts,
        SlaMetric::OrphanCount,
        SlaMetric::ReconcileDivergences,
        SlaMetric::PmDeadlineMisses,
        SlaMetric::ExecutionDeadlineMisses,
    ];

    /// Which axis this metric belongs to.
    pub const fn axis(self) -> SlaAxis {
        match self {
            SlaMetric::PositionIntentP95Ns | SlaMetric::PositionIntentP99Ns => SlaAxis::Position,
            SlaMetric::ReactionP95Ns | SlaMetric::ReactionP99Ns => SlaAxis::Reaction,
            SlaMetric::UniverseScanLatencyNs => SlaAxis::Throughput,
            SlaMetric::HostStepP95Ns | SlaMetric::HostStepP99Ns | SlaMetric::QueueDepth => {
                SlaAxis::Host
            }
            SlaMetric::RssBytes
            | SlaMetric::PrivateCommitBytes
            | SlaMetric::RssSlopeBytesPerHour
            | SlaMetric::PrivateCommitSlopeBytesPerHour
            | SlaMetric::Rss24hDriftBytes
            | SlaMetric::PrivateCommit24hDriftBytes => SlaAxis::Memory,
            SlaMetric::WalBytes
            | SlaMetric::DuplicateOrders
            | SlaMetric::Restarts
            | SlaMetric::OrphanCount
            | SlaMetric::ReconcileDivergences
            | SlaMetric::PmDeadlineMisses
            | SlaMetric::ExecutionDeadlineMisses => SlaAxis::Durability,
        }
    }

    /// Stable contract string.
    pub const fn code(self) -> &'static str {
        match self {
            SlaMetric::PositionIntentP95Ns => "POSITION_INTENT_P95_NS",
            SlaMetric::PositionIntentP99Ns => "POSITION_INTENT_P99_NS",
            SlaMetric::ReactionP95Ns => "REACTION_P95_NS",
            SlaMetric::ReactionP99Ns => "REACTION_P99_NS",
            SlaMetric::UniverseScanLatencyNs => "UNIVERSE_SCAN_LATENCY_NS",
            SlaMetric::HostStepP95Ns => "HOST_STEP_P95_NS",
            SlaMetric::HostStepP99Ns => "HOST_STEP_P99_NS",
            SlaMetric::QueueDepth => "QUEUE_DEPTH",
            SlaMetric::RssBytes => "RSS_BYTES",
            SlaMetric::PrivateCommitBytes => "PRIVATE_COMMIT_BYTES",
            SlaMetric::RssSlopeBytesPerHour => "RSS_SLOPE_BYTES_PER_HOUR",
            SlaMetric::PrivateCommitSlopeBytesPerHour => "PRIVATE_COMMIT_SLOPE_BYTES_PER_HOUR",
            SlaMetric::Rss24hDriftBytes => "RSS_24H_DRIFT_BYTES",
            SlaMetric::PrivateCommit24hDriftBytes => "PRIVATE_COMMIT_24H_DRIFT_BYTES",
            SlaMetric::WalBytes => "WAL_BYTES",
            SlaMetric::DuplicateOrders => "DUPLICATE_ORDERS",
            SlaMetric::Restarts => "RESTARTS",
            SlaMetric::OrphanCount => "ORPHAN_COUNT",
            SlaMetric::ReconcileDivergences => "RECONCILE_DIVERGENCES",
            SlaMetric::PmDeadlineMisses => "PM_DEADLINE_MISSES",
            SlaMetric::ExecutionDeadlineMisses => "EXECUTION_DEADLINE_MISSES",
        }
    }

    const fn kind(self) -> MetricKind {
        match self {
            SlaMetric::PositionIntentP95Ns
            | SlaMetric::PositionIntentP99Ns
            | SlaMetric::ReactionP95Ns
            | SlaMetric::ReactionP99Ns => MetricKind::Quantile,
            SlaMetric::UniverseScanLatencyNs
            | SlaMetric::HostStepP95Ns
            | SlaMetric::HostStepP99Ns
            | SlaMetric::QueueDepth
            | SlaMetric::RssBytes
            | SlaMetric::PrivateCommitBytes
            | SlaMetric::WalBytes => MetricKind::Gauge,
            SlaMetric::RssSlopeBytesPerHour
            | SlaMetric::PrivateCommitSlopeBytesPerHour
            | SlaMetric::Rss24hDriftBytes
            | SlaMetric::PrivateCommit24hDriftBytes => MetricKind::Slope,
            SlaMetric::DuplicateOrders
            | SlaMetric::Restarts
            | SlaMetric::OrphanCount
            | SlaMetric::ReconcileDivergences
            | SlaMetric::PmDeadlineMisses
            | SlaMetric::ExecutionDeadlineMisses => MetricKind::Counter,
        }
    }

    /// The series this metric reduces, or `None` when there is none.
    ///
    /// `None` has three causes: a derived metric (slope, drift) is computed from
    /// the series it derives from; a latency reads a histogram through
    /// [`SlaMetric::latency`]; and a metric with no producer — THROUGHPUT — has
    /// no series at all and reports [`SlaGap::NoProducer`]. The last case is why
    /// this is not an exhaustive match: a metric can only pass once a real
    /// observation carries it.
    ///
    /// Read only after [`SlaMetric::readable`] held for every sample, so a
    /// failed reading never reaches a series as a zero.
    fn series(self) -> Option<fn(&SoakSample) -> u64> {
        Some(match self {
            SlaMetric::HostStepP95Ns => |s: &SoakSample| s.gauges.decision_p95_ns,
            SlaMetric::HostStepP99Ns => |s: &SoakSample| s.gauges.decision_p99_ns,
            SlaMetric::QueueDepth => |s: &SoakSample| s.gauges.queue_depth,
            SlaMetric::RssBytes => |s: &SoakSample| s.rss_bytes,
            SlaMetric::PrivateCommitBytes => |s: &SoakSample| s.private_commit_bytes,
            // Every sample passed `readable`, which requires a reading here.
            SlaMetric::WalBytes => |s: &SoakSample| s.gauges.wal_bytes.unwrap_or(0),
            SlaMetric::DuplicateOrders => |s: &SoakSample| s.counters.duplicate_orders,
            SlaMetric::Restarts => |s: &SoakSample| s.counters.restarts,
            SlaMetric::OrphanCount => |s: &SoakSample| s.orphan_count,
            SlaMetric::ReconcileDivergences => |s: &SoakSample| s.counters.reconcile_divergences,
            SlaMetric::PmDeadlineMisses => |s: &SoakSample| s.counters.pm_deadline_misses,
            SlaMetric::ExecutionDeadlineMisses => {
                |s: &SoakSample| s.counters.execution_deadline_misses
            }
            _ => return None,
        })
    }

    /// The histogram a [`MetricKind::Quantile`] metric reads and the quantile
    /// it takes, or `None` for every other metric.
    fn latency(self) -> Option<(IntervalLatency, Quantile)> {
        Some(match self {
            SlaMetric::PositionIntentP95Ns => (position_latency as IntervalLatency, Quantile::P95),
            SlaMetric::PositionIntentP99Ns => (position_latency as IntervalLatency, Quantile::P99),
            SlaMetric::ReactionP95Ns => (reaction_latency as IntervalLatency, Quantile::P95),
            SlaMetric::ReactionP99Ns => (reaction_latency as IntervalLatency, Quantile::P99),
            _ => return None,
        })
    }

    /// Whether one sample carries a usable reading for this metric.
    ///
    /// A resident set or private commit of zero bytes is a failed reading, and
    /// so is a WAL size the collector could not read. Any such sample makes the
    /// whole window a measurement gap for the metric: downgrading a failed
    /// reading to a passing zero is the silent zero this module refuses.
    fn readable(self, sample: &SoakSample) -> bool {
        if self == SlaMetric::WalBytes {
            return sample.gauges.wal_bytes.is_some();
        }
        self.axis() != SlaAxis::Memory
            || (sample.rss_bytes != 0 && sample.private_commit_bytes != 0)
    }

    /// Whether this metric is a statistic of the whole window that moves as the
    /// window slides — a slope, a drift, a latency quantile — rather than a
    /// level or a count that changes only when something happens. Its value
    /// differs at nearly every sample, so an alert keeps it out of the evidence
    /// it accumulates.
    pub const fn is_window_statistic(self) -> bool {
        matches!(self.kind(), MetricKind::Slope | MetricKind::Quantile)
    }
}

/// Reads one interval's latency histogram out of a sample.
type IntervalLatency = fn(&SoakSample) -> &LatencyHistogram;

fn position_latency(sample: &SoakSample) -> &LatencyHistogram {
    &sample.semantic.position
}

fn reaction_latency(sample: &SoakSample) -> &LatencyHistogram {
    &sample.semantic.reaction
}

/// Where a verdict stands.
///
/// Declaration order is the triage order, and `NOT_MEASURED` sits **above**
/// `PASS` on purpose: a report whose measured axes all pass and whose remaining
/// axes were never compared summarises as `NOT_MEASURED`, never as `PASS`. A
/// real failure still outranks both.
#[derive(
    Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
pub enum SlaStatus {
    /// Every observation is inside the budget.
    #[serde(rename = "PASS")]
    Pass,
    /// Nothing was compared. Explicitly **not** a pass.
    #[serde(rename = "NOT_MEASURED")]
    NotMeasured,
    /// The summary statistic holds but at least one observation broke the
    /// budget. Something to look at before it becomes a failure.
    #[serde(rename = "WARN")]
    Warn,
    /// The budget is exceeded.
    #[serde(rename = "FAIL")]
    Fail,
}

impl SlaStatus {
    /// Stable contract string.
    pub const fn code(self) -> &'static str {
        match self {
            SlaStatus::NotMeasured => "NOT_MEASURED",
            SlaStatus::Pass => "PASS",
            SlaStatus::Warn => "WARN",
            SlaStatus::Fail => "FAIL",
        }
    }

    /// The more serious of two statuses, in `PASS < NOT_MEASURED < WARN < FAIL`
    /// order.
    pub fn worst(self, other: SlaStatus) -> SlaStatus {
        if self > other { self } else { other }
    }
}

/// Why a verdict is [`SlaStatus::NotMeasured`].
#[derive(Copy, Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum SlaGap {
    /// The canon fixes no number for this metric yet (`NOT_FIXED`).
    #[serde(rename = "BUDGET_NOT_FIXED")]
    BudgetNotFixed,
    /// Fewer than two samples, or two samples sharing one instant: the window
    /// cannot carry a regression.
    #[serde(rename = "WINDOW_TOO_SHORT")]
    WindowTooShort,
    /// The collector declared no producer for this metric.
    #[serde(rename = "NO_PRODUCER")]
    NoProducer,
    /// A producer exists and the window is long enough, but the workload never
    /// ran in it: no interval carries a latency. Zero observations are not a
    /// latency of zero, so there is nothing to compare.
    #[serde(rename = "NO_OBSERVATIONS")]
    NoObservations,
    /// A producer exists but reported an impossible value (a resident set of
    /// zero bytes), so the series is a measurement gap, not a reading.
    #[serde(rename = "GAUGE_UNAVAILABLE")]
    GaugeUnavailable,
}

/// The metrics whose producer is actually wired in the collector that took
/// these samples.
///
/// Without it a `0` in [`crate::soak::SoakCounters`] is ambiguous: it could mean
/// "no duplicate order happened" or "nothing counts duplicate orders yet". The
/// collector knows which, so the collector says so, and [`evaluate`] reports
/// [`SlaGap::NoProducer`] for everything outside the set.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(transparent)]
pub struct MeasuredMetrics(BTreeSet<SlaMetric>);

impl MeasuredMetrics {
    /// Nothing is measured.
    pub fn none() -> MeasuredMetrics {
        MeasuredMetrics(BTreeSet::new())
    }

    /// Every metric has a producer. For fixtures and for reducing a window that
    /// was collected by a fully wired build.
    pub fn all() -> MeasuredMetrics {
        MeasuredMetrics(SlaMetric::ALL.into_iter().collect())
    }

    /// Declares one metric measured.
    #[must_use]
    pub fn with(mut self, metric: SlaMetric) -> MeasuredMetrics {
        self.0.insert(metric);
        self
    }

    /// Whether this metric has a producer.
    pub fn contains(&self, metric: SlaMetric) -> bool {
        self.0.contains(&metric)
    }

    /// The declared metrics, in [`SlaMetric`] order.
    pub fn iter(&self) -> impl Iterator<Item = SlaMetric> + '_ {
        self.0.iter().copied()
    }
}

/// The declared limits. `None` means the canon fixes no number yet.
///
/// Every field is public because a budget is a declaration, not a computed
/// value: an operator pins a number after a benchmark and the report compares
/// against it. What the type refuses to do is invent one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SlaBudget {
    /// POSITION: position change → intent, per-interval p95, nanoseconds.
    pub max_position_intent_p95_ns: Option<u64>,
    /// POSITION: per-interval p99, nanoseconds.
    pub max_position_intent_p99_ns: Option<u64>,
    /// REACTION: market change → candidate re-evaluation, per-interval p95,
    /// nanoseconds.
    pub max_reaction_p95_ns: Option<u64>,
    /// REACTION: per-interval p99, nanoseconds.
    pub max_reaction_p99_ns: Option<u64>,
    /// HOST: service-loop step p95, nanoseconds.
    pub max_host_step_p95_ns: Option<u64>,
    /// HOST: service-loop step p99, nanoseconds.
    pub max_host_step_p99_ns: Option<u64>,
    /// HOST: pending host work, events.
    pub max_queue_depth: Option<u64>,
    /// MEMORY: resident working set, bytes.
    pub max_rss_bytes: Option<u64>,
    /// MEMORY: private committed memory, bytes.
    pub max_private_commit_bytes: Option<u64>,
    /// MEMORY: least-squares growth, bytes per hour. Applies to RSS and to
    /// private commit alike.
    pub max_memory_slope_bytes_per_hour: Option<i64>,
    /// MEMORY: 24-hour projection of that slope, bytes.
    pub max_24h_drift_bytes: Option<i64>,
    /// DURABILITY: write-ahead log on disk, bytes.
    pub max_wal_bytes: Option<u64>,
    /// DURABILITY: repeated logical orders.
    pub max_duplicate_orders: Option<u64>,
    /// DURABILITY: unexpected process restarts.
    pub max_restarts: Option<u64>,
    /// DURABILITY: orphan children.
    pub max_orphan_count: Option<u64>,
    /// DURABILITY: unexplained reconciliation divergences.
    pub max_reconcile_divergences: Option<u64>,
    /// DURABILITY: position-management deadline misses.
    pub max_pm_deadline_misses: Option<u64>,
    /// DURABILITY: execution deadline misses.
    pub max_execution_deadline_misses: Option<u64>,
}

impl SlaBudget {
    /// The budget the current canon actually fixes.
    ///
    /// Four counts are zero, and they are quoted rather than chosen:
    /// `IMP-90` Acceptance reads "duplicate order 0 / orphan worker 0 /
    /// unexplained reconcile divergence 0", and §13 makes an unexpected restart
    /// reset the window — the same four axes
    /// [`crate::soak::SoakReport::reduce`] already treats as failures at any
    /// non-zero value.
    ///
    /// Everything else is `None` = **NOT_FIXED**:
    ///
    /// * `max_rss_bytes`, `max_private_commit_bytes`, `max_wal_bytes` —
    ///   `IN-0011` §18 lists RSS, private commit and 24h drift as things to
    ///   measure and fixes no ceiling. §19's 2.1 GB is a measurement of the
    ///   *legacy Python runner*, not a budget for this one.
    /// * `max_host_step_p95_ns`, `max_host_step_p99_ns`, `max_queue_depth` —
    ///   the host loop had not been benchmarked when `v1` was written; `v2`
    ///   fixes them from a measured idle baseline.
    /// * `max_memory_slope_bytes_per_hour`, `max_24h_drift_bytes` — `IMP-90`
    ///   §12 forbids "linear unbounded growth" while explicitly allowing a
    ///   bounded cache sawtooth, which is a shape, not a number.
    /// * `max_position_intent_*`, `max_reaction_*`,
    ///   `max_pm_deadline_misses`, `max_execution_deadline_misses` — `v3`
    ///   declares them.
    ///
    /// The verdicts those produce are [`SlaStatus::NotMeasured`] with
    /// [`SlaGap::BudgetNotFixed`], which is the honest answer until `OPS-15`
    /// closes with real benchmark numbers.
    pub const fn v1() -> SlaBudget {
        SlaBudget {
            max_position_intent_p95_ns: None,
            max_position_intent_p99_ns: None,
            max_reaction_p95_ns: None,
            max_reaction_p99_ns: None,
            max_host_step_p95_ns: None,
            max_host_step_p99_ns: None,
            max_queue_depth: None,
            max_rss_bytes: None,
            max_private_commit_bytes: None,
            max_memory_slope_bytes_per_hour: None,
            max_24h_drift_bytes: None,
            max_wal_bytes: None,
            max_duplicate_orders: Some(0),
            max_restarts: Some(0),
            max_orphan_count: Some(0),
            max_reconcile_divergences: Some(0),
            max_pm_deadline_misses: None,
            max_execution_deadline_misses: None,
        }
    }

    /// Budget pinned from the 2026-09-22 idle baseline (owner decision: benchmark,
    /// then fix). Evidence = `docs/research/2026-09-22-sla-idle-baseline/` and the
    /// fixture `tests/fixtures/sla_idle_baseline_2026-09-22.json` (debug build,
    /// runtime+execd under `stockctl`, 10 min, 11 samples, no market feed).
    ///
    /// | axis | measured idle | budget | margin rule |
    /// |---|---|---|---|
    /// | step p95 | ≤ 0.86 ms | 10 ms | a step above 1/5 of the 50 ms tick starts starving the lease heartbeat |
    /// | step p99 | ≤ 2.7 ms | 25 ms | half a tick |
    /// | queue depth | 0 | 64 | the host's execution admission bound (`MAX_UNACKED`) |
    /// | RSS | ≤ 12.3 MiB | 512 MiB | one quarter of the retired Python runner's 2.1 GB (IN-0011 §19) |
    /// | private commit | ≤ 3.2 MiB | 512 MiB | same |
    /// | WAL | ≤ 1.6 MiB | 64 MiB | forty times the idle high-water mark |
    ///
    /// Slope and 24h drift stay `None`: ten minutes cannot measure a day, so they
    /// are fixed only by a ≥24 h run. The four zero-tolerance counts are canon.
    /// The two §2-b workload latencies and the deadline counts are `v3`'s.
    pub const fn v2() -> SlaBudget {
        SlaBudget {
            max_position_intent_p95_ns: None,
            max_position_intent_p99_ns: None,
            max_reaction_p95_ns: None,
            max_reaction_p99_ns: None,
            max_host_step_p95_ns: Some(10_000_000),
            max_host_step_p99_ns: Some(25_000_000),
            max_queue_depth: Some(64),
            max_rss_bytes: Some(512 * 1024 * 1024),
            max_private_commit_bytes: Some(512 * 1024 * 1024),
            max_memory_slope_bytes_per_hour: None,
            max_24h_drift_bytes: None,
            max_wal_bytes: Some(64 * 1024 * 1024),
            max_duplicate_orders: Some(0),
            max_restarts: Some(0),
            max_orphan_count: Some(0),
            max_reconcile_divergences: Some(0),
            max_pm_deadline_misses: None,
            max_execution_deadline_misses: None,
        }
    }

    /// `v2` plus the two §2-b workloads the host can now time and the deadline
    /// rule `IN-0097` states outright (owner decision 2026-09-24: the best
    /// theoretical values now, calibration later).
    ///
    /// | metric | budget | derivation |
    /// |---|---|---|
    /// | POSITION p95 | 100 ms | 2× the 50 ms host tick (`stock-host/src/local.rs` `TICK`) |
    /// | POSITION p99 | 250 ms | 5× the host tick |
    /// | REACTION p95 | 1 s | the S1 bar interval: a re-evaluation slower than bars arrive grows its queue without bound |
    /// | REACTION p99 | 2 s | two S1 bar intervals |
    /// | PM deadline misses | 0 | `IN-0097`: "PM/execution deadline 초과는 평균이 좋아도 FAIL" |
    /// | execution deadline misses | 0 | same |
    ///
    /// The four latencies are **priors, not measurements** `[U]`: they are
    /// derived from the host's own cadence and the bar cadence, not from a
    /// market-hours run, and nothing may call them calibrated until the
    /// `OPS-15` live-load benchmark has replaced them. The two zeros are a rule,
    /// not a benchmark: one miss fails however good every latency is.
    pub const fn v3() -> SlaBudget {
        SlaBudget {
            max_position_intent_p95_ns: Some(100_000_000),
            max_position_intent_p99_ns: Some(250_000_000),
            max_reaction_p95_ns: Some(1_000_000_000),
            max_reaction_p99_ns: Some(2_000_000_000),
            max_pm_deadline_misses: Some(0),
            max_execution_deadline_misses: Some(0),
            ..SlaBudget::v2()
        }
    }

    /// The limit for one metric, as an `i64` (slopes and drifts are signed).
    ///
    /// Unsigned limits above [`i64::MAX`] saturate; at byte and nanosecond
    /// scale that is 292 years and 8 exbibytes, so the clamp cannot change a
    /// real verdict.
    pub fn limit(&self, metric: SlaMetric) -> Option<i64> {
        let unsigned = |value: Option<u64>| value.map(saturating_i64);
        match metric {
            SlaMetric::PositionIntentP95Ns => unsigned(self.max_position_intent_p95_ns),
            SlaMetric::PositionIntentP99Ns => unsigned(self.max_position_intent_p99_ns),
            SlaMetric::ReactionP95Ns => unsigned(self.max_reaction_p95_ns),
            SlaMetric::ReactionP99Ns => unsigned(self.max_reaction_p99_ns),
            // THROUGHPUT has no field: a budget is a number compared against an
            // observation, and until a full-universe pass is timed there is
            // nothing to compare. It reports NO_PRODUCER.
            SlaMetric::UniverseScanLatencyNs => None,
            SlaMetric::HostStepP95Ns => unsigned(self.max_host_step_p95_ns),
            SlaMetric::HostStepP99Ns => unsigned(self.max_host_step_p99_ns),
            SlaMetric::QueueDepth => unsigned(self.max_queue_depth),
            SlaMetric::RssBytes => unsigned(self.max_rss_bytes),
            SlaMetric::PrivateCommitBytes => unsigned(self.max_private_commit_bytes),
            SlaMetric::RssSlopeBytesPerHour | SlaMetric::PrivateCommitSlopeBytesPerHour => {
                self.max_memory_slope_bytes_per_hour
            }
            SlaMetric::Rss24hDriftBytes | SlaMetric::PrivateCommit24hDriftBytes => {
                self.max_24h_drift_bytes
            }
            SlaMetric::WalBytes => unsigned(self.max_wal_bytes),
            SlaMetric::DuplicateOrders => unsigned(self.max_duplicate_orders),
            SlaMetric::Restarts => unsigned(self.max_restarts),
            SlaMetric::OrphanCount => unsigned(self.max_orphan_count),
            SlaMetric::ReconcileDivergences => unsigned(self.max_reconcile_divergences),
            SlaMetric::PmDeadlineMisses => unsigned(self.max_pm_deadline_misses),
            SlaMetric::ExecutionDeadlineMisses => unsigned(self.max_execution_deadline_misses),
        }
    }
}

/// One metric compared against one budget.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SlaVerdict {
    /// The §2-b axis this verdict belongs to.
    pub axis: SlaAxis,
    /// The quantity that was compared.
    pub metric: SlaMetric,
    /// Where it stands.
    pub status: SlaStatus,
    /// What was observed, in the metric's unit. `None` when nothing was read.
    pub observed: Option<i64>,
    /// What was allowed, in the metric's unit. `None` when nothing was fixed.
    pub budget: Option<i64>,
    /// Why nothing was compared, when nothing was.
    pub gap: Option<SlaGap>,
    /// The collector evidence of the sample the verdict points at: the peak of
    /// a level, the last sample of a count, the worst interval of a latency.
    pub evidence_ref: Option<String>,
    /// Whether the most recent interval itself breaks the budget — the cause
    /// is happening now, not only remembered by the window. A level: its latest
    /// reading is over. A cumulative count: it rose in that interval while
    /// over. A latency: that interval's own quantile is over. A slope or drift
    /// has no interval of its own and never sets it; nor does a verdict that
    /// compared nothing.
    pub latest_breach: bool,
    /// Where the value comes from, as the collector declared it — the code
    /// path or operating-system call that decides the fact. `None` when the
    /// metric has no producer, or when its collector named none.
    pub producer: Option<String>,
}

/// The window's work counts ([`SoakSample::throughput`]): what the run
/// decided, handed to execution and was told filled between the first and the
/// last sample, and in the last interval alone.
///
/// Counts over a span, never a latency: §2-b THROUGHPUT's
/// `UNIVERSE_SCAN_LATENCY_NS` stays its own verdict.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SlaThroughput {
    /// Monotonic span between the first and the last sample, nanoseconds.
    pub window_ns: u64,
    /// Counts added between the first and the last sample.
    pub window: ThroughputCounters,
    /// Monotonic span of the last interval, nanoseconds.
    pub latest_interval_ns: u64,
    /// Counts added in the last interval.
    pub latest_interval: ThroughputCounters,
    /// The run totals at the last sample.
    pub run_total: ThroughputCounters,
}

/// One timed stage over the window: every interval's histogram merged.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SlaStage {
    /// The stage name the collector timed it under.
    pub stage: String,
    /// Observations in the window.
    pub observations: u64,
    /// Nearest-rank p95 of the merged histogram, nanoseconds.
    pub p95_ns: u64,
    /// Nearest-rank p99 of the merged histogram, nanoseconds.
    pub p99_ns: u64,
    /// The slowest observation's bound in the merged histogram
    /// ([`LatencyHistogram::max_ns`]), nanoseconds: the tail beside the two
    /// quantiles, on their rule — over the true maximum by less than 1/16,
    /// never under it. A stage's on/off rule that reads p95 and p99 (the gate
    /// preview's, `tick.preview`) sees how far the slowest one went.
    pub max_ns: u64,
    /// Upper bound of the time all observations took together
    /// ([`LatencyHistogram::upper_total_ns`]) — the cost the stages are ranked
    /// by.
    pub upper_total_ns: u64,
}

/// [`MemorySummary`] in the report's wire shape.
///
/// A separate struct rather than serializing [`MemorySummary`] directly:
/// `SoakReport` is deliberately serialize-only so a deserializer cannot
/// manufacture a trusted window, and this report has to round-trip for
/// `stockctl health`. The numbers are the ones `MemorySummary` computed; only
/// the shape is local.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MemoryAxis {
    /// Maximum observed bytes.
    pub peak_bytes: u64,
    /// Nearest-rank 95th percentile, bytes.
    pub p95_bytes: u64,
    /// Least-squares slope against elapsed monotonic hours, MiB/hour.
    pub slope_mib_per_hour: f64,
}

impl From<&MemorySummary> for MemoryAxis {
    fn from(summary: &MemorySummary) -> MemoryAxis {
        MemoryAxis {
            peak_bytes: summary.peak_bytes,
            p95_bytes: summary.p95_bytes,
            slope_mib_per_hour: summary.slope_mib_per_hour,
        }
    }
}

/// The two memory series, or `None` when the window cannot carry a regression.
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SlaMemory {
    /// Resident working set.
    pub rss: Option<MemoryAxis>,
    /// Private committed memory.
    pub private_commit: Option<MemoryAxis>,
}

/// The published verdict set — [`SLA_REPORT_SCHEMA`].
///
/// Field order is the JSON key order and the contract the health surface reads:
/// `schema`, `generated_at_ns`, `verdicts`, `memory`, `throughput`, `stages`,
/// `samples`.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SlaReport {
    /// [`SLA_REPORT_SCHEMA`].
    pub schema: String,
    /// When the report was produced, supplied by the caller.
    pub generated_at_ns: i64,
    /// One entry per [`SlaMetric`], in [`SlaMetric::ALL`] order.
    pub verdicts: Vec<SlaVerdict>,
    /// The two memory regressions behind the MEMORY verdicts.
    pub memory: SlaMemory,
    /// The window's work counts, or `None` when any sample of the window, or
    /// the window itself, cannot carry them: a sample whose collector had no
    /// throughput producer, or fewer than two samples.
    pub throughput: Option<SlaThroughput>,
    /// Every stage timed in the window, most costly first
    /// ([`SlaStage::upper_total_ns`], then name), or `None` when no sample of
    /// the window carried stage timings at all. An empty list is a collector
    /// that times stages and saw none run.
    pub stages: Option<Vec<SlaStage>>,
    /// How many samples were reduced.
    pub samples: usize,
}

impl SlaReport {
    /// Whether this report was written by a build that agrees on the schema.
    pub fn is_current_schema(&self) -> bool {
        self.schema == SLA_REPORT_SCHEMA
    }

    /// The worst status on one axis. An axis with no verdict at all is
    /// `NOT_MEASURED`, never `PASS`.
    pub fn axis_status(&self, axis: SlaAxis) -> SlaStatus {
        worst_of(
            self.verdicts
                .iter()
                .filter(|verdict| verdict.axis == axis)
                .map(|verdict| verdict.status),
        )
    }

    /// The worst status anywhere. An empty report is `NOT_MEASURED`.
    pub fn status(&self) -> SlaStatus {
        worst_of(self.verdicts.iter().map(|verdict| verdict.status))
    }

    /// Every failing verdict, in report order.
    pub fn failures(&self) -> impl Iterator<Item = &SlaVerdict> {
        self.verdicts
            .iter()
            .filter(|verdict| verdict.status == SlaStatus::Fail)
    }
}

/// The worst of a sequence of statuses; an empty sequence is `NOT_MEASURED`.
fn worst_of(statuses: impl Iterator<Item = SlaStatus>) -> SlaStatus {
    statuses
        .fold(None, |worst: Option<SlaStatus>, status| {
            Some(worst.map_or(status, |worst| worst.worst(status)))
        })
        .unwrap_or(SlaStatus::NotMeasured)
}

/// Compares a window of samples against the declared budget.
///
/// Reuses [`MemorySummary::over`] and [`LatencyHistogram`] for every reduction —
/// peak, nearest-rank quantiles and the least-squares slope are computed once,
/// in [`crate::soak`], and this module only compares them.
///
/// `measured` names the metrics whose producer exists; anything outside it is
/// [`SlaGap::NoProducer`], so a structurally-zero counter can never pass.
///
/// An empty window is a report of nothing, not an error: every verdict is
/// [`SlaStatus::NotMeasured`].
///
/// # Errors
///
/// [`SoakError::Invalid`] when `generated_at_ns` is negative, when the samples
/// do not all belong to one run/host/boot, or when their monotonic instants do
/// not strictly increase; [`SoakError::ForeignRelease`] when two samples name
/// different releases. A window stitched together from two runs is not a
/// window, and silently reducing it would report a slope across a gap.
pub fn evaluate(
    samples: &[SoakSample],
    budget: &SlaBudget,
    measured: &MeasuredMetrics,
    generated_at_ns: i64,
) -> Result<SlaReport, SoakError> {
    evaluate_with_producers(samples, budget, measured, &BTreeMap::new(), generated_at_ns)
}

/// [`evaluate`], with each measured metric's producer named on its verdict
/// ([`SlaVerdict::producer`]). A producer named for a metric outside
/// `measured` is not carried: an undeclared metric has no producer, whatever
/// the map says.
///
/// # Errors
///
/// As [`evaluate`].
pub fn evaluate_with_producers(
    samples: &[SoakSample],
    budget: &SlaBudget,
    measured: &MeasuredMetrics,
    producers: &BTreeMap<SlaMetric, String>,
    generated_at_ns: i64,
) -> Result<SlaReport, SoakError> {
    if generated_at_ns < 0 {
        return Err(SoakError::Invalid(
            "generated_at_ns must be a unix instant at or after the epoch".into(),
        ));
    }
    if let Some(first) = samples.first() {
        for (index, sample) in samples.iter().enumerate() {
            if sample.release_identity != first.release_identity {
                return Err(SoakError::ForeignRelease);
            }
            if sample.run_id != first.run_id
                || sample.host_fingerprint != first.host_fingerprint
                || sample.boot_id != first.boot_id
                || sample.origin != first.origin
            {
                return Err(SoakError::Invalid(format!(
                    "sample {index}: belongs to another run, host or boot"
                )));
            }
            if index > 0 && sample.monotonic_ns <= samples[index - 1].monotonic_ns {
                return Err(SoakError::Invalid(format!(
                    "sample {index}: monotonic time did not advance"
                )));
            }
        }
    }
    let rss = MemorySummary::over(samples, |s| s.rss_bytes);
    let private_commit = MemorySummary::over(samples, |s| s.private_commit_bytes);
    let verdicts = SlaMetric::ALL
        .into_iter()
        .map(|metric| {
            let mut verdict = verdict(
                metric,
                samples,
                budget,
                measured,
                rss.as_ref(),
                private_commit.as_ref(),
            );
            if measured.contains(metric) {
                verdict.producer = producers.get(&metric).cloned();
            }
            verdict
        })
        .collect();
    Ok(SlaReport {
        schema: SLA_REPORT_SCHEMA.to_string(),
        generated_at_ns,
        verdicts,
        memory: SlaMemory {
            rss: rss.as_ref().map(MemoryAxis::from),
            private_commit: private_commit.as_ref().map(MemoryAxis::from),
        },
        throughput: throughput(samples),
        stages: stages(samples),
        samples: samples.len(),
    })
}

/// The window's work counts: last minus first, last minus the one before it,
/// and the last sample's totals. `None` unless every sample carries counts and
/// there are two samples to subtract.
fn throughput(samples: &[SoakSample]) -> Option<SlaThroughput> {
    let [.., before, last] = samples else {
        return None;
    };
    let first = samples.first()?;
    if samples.iter().any(|sample| sample.throughput.is_none()) {
        return None;
    }
    let (first_counts, before_counts, last_counts) = (
        first.throughput.as_ref()?,
        before.throughput.as_ref()?,
        last.throughput.as_ref()?,
    );
    let delta = |from: &ThroughputCounters| ThroughputCounters {
        decisions: last_counts.decisions.saturating_sub(from.decisions),
        intents: last_counts.intents.saturating_sub(from.intents),
        fills: last_counts.fills.saturating_sub(from.fills),
    };
    Some(SlaThroughput {
        window_ns: last.monotonic_ns.saturating_sub(first.monotonic_ns),
        window: delta(first_counts),
        latest_interval_ns: last.monotonic_ns.saturating_sub(before.monotonic_ns),
        latest_interval: delta(before_counts),
        run_total: last_counts.clone(),
    })
}

/// Every stage's histograms merged over the window, most costly first.
fn stages(samples: &[SoakSample]) -> Option<Vec<SlaStage>> {
    let mut merged: BTreeMap<&str, LatencyHistogram> = BTreeMap::new();
    let mut timed = false;
    for sample in samples {
        let Some(stages) = &sample.stages else {
            continue;
        };
        timed = true;
        for (stage, histogram) in stages {
            merged.entry(stage.as_str()).or_default().merge(histogram);
        }
    }
    if !timed {
        return None;
    }
    let mut out: Vec<SlaStage> = merged
        .into_iter()
        .filter_map(|(stage, histogram)| {
            Some(SlaStage {
                stage: stage.to_string(),
                observations: histogram.observations(),
                p95_ns: histogram.p95_ns()?,
                p99_ns: histogram.p99_ns()?,
                max_ns: histogram.max_ns()?,
                upper_total_ns: histogram.upper_total_ns(),
            })
        })
        .collect();
    out.sort_by(|a, b| {
        b.upper_total_ns
            .cmp(&a.upper_total_ns)
            .then_with(|| a.stage.cmp(&b.stage))
    });
    Some(out)
}

/// How an observation over the budget is judged.
#[derive(Copy, Clone, Debug)]
enum Breach {
    /// Any excess fails: a count or a slope.
    Fails,
    /// `observed` is the worst sample of a level; the window's own p95 of the
    /// level tells a transient ([`SlaStatus::Warn`]) from a failure.
    AbsorbedBy(i64),
    /// `observed` is the window's event-weighted quantile and alone decides a
    /// failure; an interval whose own quantile broke the budget while the
    /// window held is a [`SlaStatus::Warn`].
    WorstInterval(i64),
}

/// What the most recent interval says on its own ([`SlaVerdict::latest_breach`]).
#[derive(Copy, Clone, Debug)]
enum Latest {
    /// Its reading, compared with the budget as it is.
    Reading(i64),
    /// A cumulative count: a breach only if it rose in that interval.
    Rise { now: i64, before: i64 },
    /// Nothing of its own to compare: a window statistic, or an interval in
    /// which the workload never ran.
    Nothing,
}

/// Builds one verdict. Every `NOT_MEASURED` branch names its own gap.
fn verdict(
    metric: SlaMetric,
    samples: &[SoakSample],
    budget: &SlaBudget,
    measured: &MeasuredMetrics,
    rss: Option<&MemorySummary>,
    private_commit: Option<&MemorySummary>,
) -> SlaVerdict {
    let axis = metric.axis();
    let limit = budget.limit(metric);
    let unmeasured = |gap: SlaGap, observed: Option<i64>| SlaVerdict {
        axis,
        metric,
        status: SlaStatus::NotMeasured,
        observed,
        budget: limit,
        gap: Some(gap),
        evidence_ref: None,
        latest_breach: false,
        producer: None,
    };
    if !measured.contains(metric) {
        return unmeasured(SlaGap::NoProducer, None);
    }
    // A window with no regression has no p95 and no slope either: one point
    // cannot characterise a budget over time.
    let (Some(rss), Some(private_commit)) = (rss, private_commit) else {
        return unmeasured(SlaGap::WindowTooShort, None);
    };
    if samples.iter().any(|sample| !metric.readable(sample)) {
        return unmeasured(SlaGap::GaugeUnavailable, None);
    }
    // Two samples at least: the regressions above exist.
    let last = &samples[samples.len() - 1];
    let before = &samples[samples.len() - 2];
    let (observed, evidence_ref, breach, latest) = match metric.kind() {
        MetricKind::Slope => {
            let summary = match metric {
                SlaMetric::RssSlopeBytesPerHour | SlaMetric::Rss24hDriftBytes => rss,
                _ => private_commit,
            };
            let hours = match metric {
                SlaMetric::Rss24hDriftBytes | SlaMetric::PrivateCommit24hDriftBytes => {
                    HOURS_PER_DAY
                }
                _ => 1,
            };
            (
                bytes_per_hour(summary.slope_mib_per_hour, hours),
                None,
                Breach::Fails,
                Latest::Nothing,
            )
        }
        MetricKind::Counter => {
            let Some(series) = metric.series() else {
                return unmeasured(SlaGap::NoProducer, None);
            };
            // Cumulative: the last sample is the run total. Orphans are the one
            // count observed afresh at each sample rather than accumulated.
            let now = saturating_i64(series(last));
            let latest = if metric == SlaMetric::OrphanCount {
                Latest::Reading(now)
            } else {
                Latest::Rise {
                    now,
                    before: saturating_i64(series(before)),
                }
            };
            (
                Some(now),
                last.evidence_refs.first().cloned(),
                Breach::Fails,
                latest,
            )
        }
        MetricKind::Gauge => {
            let Some(series) = metric.series() else {
                return unmeasured(SlaGap::NoProducer, None);
            };
            let Some(summary) = MemorySummary::over(samples, series) else {
                return unmeasured(SlaGap::WindowTooShort, None);
            };
            let peak = summary.peak_bytes;
            let evidence = samples
                .iter()
                .find(|sample| series(sample) == peak)
                .and_then(|sample| sample.evidence_refs.first().cloned());
            (
                Some(saturating_i64(peak)),
                evidence,
                Breach::AbsorbedBy(saturating_i64(summary.p95_bytes)),
                Latest::Reading(saturating_i64(series(last))),
            )
        }
        MetricKind::Quantile => {
            let Some((interval, quantile)) = metric.latency() else {
                return unmeasured(SlaGap::NoProducer, None);
            };
            // Merged, so an interval with a thousand observations weighs a
            // thousand times one with a single observation. An interval in
            // which the workload never ran adds nothing, and a window in which
            // it never ran at all is not a latency of zero.
            let mut window = LatencyHistogram::EMPTY;
            let mut worst: Option<(u64, &SoakSample)> = None;
            for sample in samples {
                let histogram = interval(sample);
                let Some(value) = histogram.quantile(quantile) else {
                    continue;
                };
                window.merge(histogram);
                if worst.is_none_or(|(held, _)| value > held) {
                    worst = Some((value, sample));
                }
            }
            let (Some(window_value), Some((worst_value, worst_sample))) =
                (window.quantile(quantile), worst)
            else {
                return unmeasured(SlaGap::NoObservations, None);
            };
            let latest = interval(last)
                .quantile(quantile)
                .map_or(Latest::Nothing, |value| {
                    Latest::Reading(saturating_i64(value))
                });
            (
                Some(saturating_i64(window_value)),
                worst_sample.evidence_refs.first().cloned(),
                Breach::WorstInterval(saturating_i64(worst_value)),
                latest,
            )
        }
    };
    let Some(limit) = limit else {
        return SlaVerdict {
            axis,
            metric,
            status: SlaStatus::NotMeasured,
            observed,
            budget: None,
            gap: Some(SlaGap::BudgetNotFixed),
            evidence_ref,
            latest_breach: false,
            producer: None,
        };
    };
    let Some(observed_value) = observed else {
        return unmeasured(SlaGap::WindowTooShort, None);
    };
    let status = match breach {
        _ if observed_value <= limit => match breach {
            // The window held; one interval of it did not.
            Breach::WorstInterval(worst) if worst > limit => SlaStatus::Warn,
            _ => SlaStatus::Pass,
        },
        // The peak broke the budget and the p95 absorbed it: transient.
        Breach::AbsorbedBy(p95) if p95 <= limit => SlaStatus::Warn,
        _ => SlaStatus::Fail,
    };
    let latest_breach = match latest {
        Latest::Reading(value) => value > limit,
        Latest::Rise { now, before } => now > limit && now > before,
        Latest::Nothing => false,
    };
    SlaVerdict {
        axis,
        metric,
        status,
        observed,
        budget: Some(limit),
        gap: None,
        evidence_ref,
        latest_breach,
        producer: None,
    }
}

/// An unsigned reading or limit in the report's signed unit, saturating at
/// [`i64::MAX`] for the reason [`SlaBudget::limit`] gives.
fn saturating_i64(value: u64) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

/// MiB/hour → bytes over `hours`, rounded to the nearest byte.
///
/// Nearest rather than away from zero: the least-squares slope of an exactly
/// linear series lands a few ULPs off the exact value, and `ceil` would report
/// a clean 60 MiB/hour as 62 914 561 bytes/hour — an invented byte in a number
/// an operator compares against a budget. The cost is that growth below half a
/// byte per hour reports as zero, which is 4 KiB a year and cannot be a leak.
///
/// `None` for a non-finite slope; the caller reports that as a measurement gap
/// rather than a number.
fn bytes_per_hour(slope_mib_per_hour: f64, hours: i64) -> Option<i64> {
    if !slope_mib_per_hour.is_finite() {
        return None;
    }
    let rounded = (slope_mib_per_hour * MIB * hours as f64).round();
    if rounded >= i64::MAX as f64 {
        return Some(i64::MAX);
    }
    if rounded <= i64::MIN as f64 {
        return Some(i64::MIN);
    }
    Some(rounded as i64)
}
