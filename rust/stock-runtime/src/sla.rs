//! Pure runtime SLA budgets and verdicts (`plan/OPS.md` OPS-15, OPS-17
//! "RSS/CPU/IO/network 회귀 예산", `ARCHITECTURE.md` §2-b SLA three axes,
//! `aibrain/intake/IN-0011.md` §18, `plan/impl/IMP-90-FAULT-SOAK.md` §11~§13).
//!
//! [`crate::soak`] answers "did a five-day window hold?" after the fact. This
//! module answers the question the running host has to answer every few
//! minutes: **against the declared budget, where does the process stand right
//! now?** It reads the same [`SoakSample`] rows, reuses [`MemorySummary`] for
//! every reduction, and adds nothing but the comparison.
//!
//! Three rules shape it:
//!
//! * **`NOT_MEASURED` is not `PASS`.** A budget nobody fixed, a window too
//!   short to regress, a gauge whose producer is not wired — each is its own
//!   [`SlaStatus::NotMeasured`] with a named [`SlaGap`]. Nothing here can turn
//!   "we did not look" into "it was fine".
//! * **No invented numbers.** [`SlaBudget::v1`] carries only the limits the
//!   canon actually fixes: `IMP-90` Acceptance's four zero-tolerance counts
//!   (duplicate order, orphan, unexplained reconcile divergence, unexpected
//!   restart — the same four [`crate::soak::SoakFailure`] already refuses).
//!   Every size and latency limit is `None` with a `NOT_FIXED` note, because
//!   `ARCHITECTURE.md` §2-b says in as many words that the SLA numbers are
//!   fixed after benchmarking, and `IN-0011` §18 lists the axes to measure
//!   without a single threshold. A plausible-looking constant here would be a
//!   number nobody derived.
//! * **Which axes have a producer is an input, not a guess.** [`evaluate`]
//!   takes a [`MeasuredMetrics`] set from the collector. A counter that is
//!   structurally zero because nothing increments it reports `NOT_MEASURED`,
//!   never a clean `PASS` against a zero budget.
//! * **One workload, one axis.** §2-b's THROUGHPUT, REACTION and POSITION are
//!   three different causal workloads — whole-universe processing, market
//!   change → candidate re-evaluation, position change → intent. No percentile
//!   of the host's own service loop is any of them, so that loop has its own
//!   axis ([`SlaAxis::Host`]) and each semantic axis carries its own metric,
//!   which stays [`SlaStatus::NotMeasured`] until a producer exists for it.
//!
//! Purity is the crate's: no clock, no I/O. `generated_at_ns` arrives as an
//! argument, the same way every other instant in this crate does.
//!
//! The published shape is `sla_report.v2`; its file contract lives with the
//! host collector that writes it (`stock_host::observability`).

use std::collections::BTreeSet;

use crate::soak::{MemorySummary, SoakError, SoakSample};

/// Schema tag of the published report. Changing any field changes this string.
///
/// `v2` is the correction of the axis semantics: the three metrics that used to
/// be published under POSITION, REACTION and THROUGHPUT are host service-loop
/// measurements and are published under [`SlaAxis::Host`], while the three
/// semantic axes carry their own metrics. A reader of a `v1` file would take
/// `DECISION_P95_NS`/`POSITION` as a statement about position handling, which it
/// never was.
pub const SLA_REPORT_SCHEMA: &str = "sla_report.v2";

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
}

/// One quantity compared against one budget.
#[derive(
    Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
pub enum SlaMetric {
    /// Position change → intent latency, nanoseconds (§2-b POSITION).
    ///
    /// No [`SlaMetric::series`], because [`SoakSample`] carries no such
    /// observation: the workload that would produce it — a position change
    /// arriving, a management intent leaving — has no collector yet. It is
    /// declared so the axis reports `NOT_MEASURED` with a named gap instead of
    /// borrowing a number from another workload.
    #[serde(rename = "POSITION_INTENT_LATENCY_NS")]
    PositionIntentLatencyNs,
    /// Market change → candidate re-evaluation latency, nanoseconds (§2-b
    /// REACTION). No producer; see [`SlaMetric::PositionIntentLatencyNs`].
    #[serde(rename = "REACTION_LATENCY_NS")]
    ReactionLatencyNs,
    /// Whole-universe processing time, nanoseconds (§2-b THROUGHPUT). No
    /// producer; see [`SlaMetric::PositionIntentLatencyNs`].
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
    pub const ALL: [SlaMetric; 19] = [
        SlaMetric::PositionIntentLatencyNs,
        SlaMetric::ReactionLatencyNs,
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
            SlaMetric::PositionIntentLatencyNs => SlaAxis::Position,
            SlaMetric::ReactionLatencyNs => SlaAxis::Reaction,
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
            SlaMetric::PositionIntentLatencyNs => "POSITION_INTENT_LATENCY_NS",
            SlaMetric::ReactionLatencyNs => "REACTION_LATENCY_NS",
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
            SlaMetric::PositionIntentLatencyNs
            | SlaMetric::ReactionLatencyNs
            | SlaMetric::UniverseScanLatencyNs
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
    /// `None` has two causes and the verdict names both: a derived metric
    /// (slope, drift) is computed from the series it derives from, and a metric
    /// with no producer — the three §2-b workload latencies — has no series at
    /// all and reports [`SlaGap::NoProducer`]. The second case is why this is
    /// not an exhaustive match: a metric can only pass once a real observation
    /// carries it.
    fn series(self) -> Option<fn(&SoakSample) -> u64> {
        Some(match self {
            SlaMetric::HostStepP95Ns => |s: &SoakSample| s.gauges.decision_p95_ns,
            SlaMetric::HostStepP99Ns => |s: &SoakSample| s.gauges.decision_p99_ns,
            SlaMetric::QueueDepth => |s: &SoakSample| s.gauges.queue_depth,
            SlaMetric::RssBytes => |s: &SoakSample| s.rss_bytes,
            SlaMetric::PrivateCommitBytes => |s: &SoakSample| s.private_commit_bytes,
            SlaMetric::WalBytes => |s: &SoakSample| s.gauges.wal_bytes,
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
    /// * `max_pm_deadline_misses`, `max_execution_deadline_misses` — `IMP-90`
    ///   Acceptance says "PM/execution SLA budget PASS" and leaves the budget
    ///   to `OPS-15`/`IN-0097`, which is still open.
    ///
    /// The verdicts those produce are [`SlaStatus::NotMeasured`] with
    /// [`SlaGap::BudgetNotFixed`], which is the honest answer until `OPS-15`
    /// closes with real benchmark numbers.
    pub const fn v1() -> SlaBudget {
        SlaBudget {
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
    pub const fn v2() -> SlaBudget {
        SlaBudget {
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

    /// The limit for one metric, as an `i64` (slopes and drifts are signed).
    ///
    /// Unsigned limits above [`i64::MAX`] saturate; at byte and nanosecond
    /// scale that is 292 years and 8 exbibytes, so the clamp cannot change a
    /// real verdict.
    pub fn limit(&self, metric: SlaMetric) -> Option<i64> {
        let unsigned = |value: Option<u64>| value.map(|v| i64::try_from(v).unwrap_or(i64::MAX));
        match metric {
            // The three §2-b workloads have no field: a budget is a number
            // compared against an observation, and until each workload has a
            // producer there is nothing to compare. They report NO_PRODUCER.
            SlaMetric::PositionIntentLatencyNs
            | SlaMetric::ReactionLatencyNs
            | SlaMetric::UniverseScanLatencyNs => None,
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
    /// The collector evidence of the sample that produced `observed`.
    pub evidence_ref: Option<String>,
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

/// The published verdict set — `sla_report.v1`.
///
/// Field order is the JSON key order and the contract the health surface reads:
/// `schema`, `generated_at_ns`, `verdicts`, `memory`, `samples`.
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
/// Reuses [`MemorySummary::over`] for every reduction — peak, nearest-rank p95
/// and the least-squares slope are computed once, in [`crate::soak`], and this
/// module only compares them.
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
            verdict(
                metric,
                samples,
                budget,
                measured,
                rss.as_ref(),
                private_commit.as_ref(),
            )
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
        samples: samples.len(),
    })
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
    };
    if !measured.contains(metric) {
        return unmeasured(SlaGap::NoProducer, None);
    }
    // A window with no regression has no p95 and no slope either: one point
    // cannot characterise a budget over time.
    let (Some(rss), Some(private_commit)) = (rss, private_commit) else {
        return unmeasured(SlaGap::WindowTooShort, None);
    };
    // A resident set or private commit of zero bytes is a failed reading, not a
    // reading of zero. Downgrading it to a passing gauge is the silent zero.
    if samples
        .iter()
        .any(|s| s.rss_bytes == 0 || s.private_commit_bytes == 0)
        && axis == SlaAxis::Memory
    {
        return unmeasured(SlaGap::GaugeUnavailable, None);
    }
    let (observed, evidence_ref) = match metric.kind() {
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
            (bytes_per_hour(summary.slope_mib_per_hour, hours), None)
        }
        MetricKind::Counter => {
            // Cumulative: the last sample is the run total.
            let last = samples.len() - 1;
            let read = metric.series().map_or(0, |series| series(&samples[last]));
            (
                Some(i64::try_from(read).unwrap_or(i64::MAX)),
                samples[last].evidence_refs.first().cloned(),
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
            (Some(i64::try_from(peak).unwrap_or(i64::MAX)), evidence)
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
        };
    };
    let Some(observed_value) = observed else {
        return unmeasured(SlaGap::WindowTooShort, None);
    };
    let status = if observed_value <= limit {
        SlaStatus::Pass
    } else if metric.kind() == MetricKind::Gauge
        && metric
            .series()
            .and_then(|series| MemorySummary::over(samples, series))
            .is_some_and(|summary| i64::try_from(summary.p95_bytes).unwrap_or(i64::MAX) <= limit)
    {
        // The peak broke the budget and the p95 absorbed it: transient.
        SlaStatus::Warn
    } else {
        SlaStatus::Fail
    };
    SlaVerdict {
        axis,
        metric,
        status,
        observed,
        budget: Some(limit),
        gap: None,
        evidence_ref,
    }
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
