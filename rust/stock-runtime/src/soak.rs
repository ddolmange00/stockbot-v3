//! Pure IMP-90 sample reduction. All times, counters and evidence come from the
//! caller. A fixture report is never evidence of an actual five-day host run.
//! Counters are cumulative across process restarts, not process-local deltas.
//!
//! The two accumulators here, [`LatencyHistogram`] and [`LatencyRing`], are
//! pure in the same sense: they are handed durations and never read a clock,
//! so the collector that feeds them owns every instant.

use std::collections::{BTreeMap, BTreeSet};

use crate::release::{EvidenceRef, ReleaseBundleIdentity};
use crate::restore::RestoreDrillReport;
use crate::sla::{MeasuredMetrics, SlaMetric};

/// Required uninterrupted observation window, in monotonic nanoseconds.
pub const FIVE_DAYS_NS: u64 = 5 * 24 * 60 * 60 * 1_000_000_000;
const MAX_SAMPLE_GAP_NS: u64 = 300 * 1_000_000_000;

/// Invalid or incomplete evidence cannot produce a successful report.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum SoakError {
    /// A named field/contract was not satisfied.
    #[error("invalid soak evidence: {0}")]
    Invalid(String),
    /// The content identity changed, regardless of its display label.
    #[error("foreign release in soak evidence")]
    ForeignRelease,
}

/// Whether measurements came from a fixture or a host collector.
#[derive(Copy, Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum SampleOrigin {
    /// Synthetic input; cannot establish elapsed real-world operation.
    OfflineFixture,
    /// Caller-supplied host measurements; authenticity remains the collector's duty.
    RecordedHost,
}

/// Evidence required before a window can be evaluated (IMP-90 §10).
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize)]
pub enum SoakPrerequisite {
    /// Targeted fault suite executed successfully.
    FaultSuite,
    /// Resource benchmark executed successfully.
    ResourceBenchmark,
    /// Legacy trading path cannot produce orders during the run.
    LegacyPathOff,
    /// Metrics and alerts were exercised.
    MetricsAndAlerts,
    /// Log retention covers the entire run.
    LogRetention,
    /// Restart recovery was exercised.
    RestartRecovery,
}

/// Declared budgets and fixed run identity, never inferred from the samples.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct SoakSpec {
    /// Unique run; resetting after an incident requires a new run.
    pub run_id: String,
    /// Exact artifact content identity.
    pub release_identity: ReleaseBundleIdentity,
    /// Collector host identity.
    pub host_fingerprint: String,
    /// Reboot changes this identity and invalidates the window.
    pub boot_id: String,
    /// Prevents synthetic samples being presented as host measurements.
    pub origin: SampleOrigin,
    /// Maximum cumulative position-management deadline misses.
    pub pm_deadline_budget: u64,
    /// Maximum cumulative execution deadline misses.
    pub execution_deadline_budget: u64,
    /// Allowed least-squares growth, MiB/hour, declared before collecting data.
    pub max_memory_slope_mib_per_hour: f64,
    /// Peak memory budget, independently of slope.
    pub max_rss_bytes: u64,
    /// Peak private-commit budget, independently of slope.
    pub max_private_commit_bytes: u64,
    /// Release-specific prerequisite evidence. References are not fetched here.
    pub prerequisites: BTreeMap<SoakPrerequisite, EvidenceRef>,
    /// The metrics the collector that took the samples actually produces
    /// (`stock_host::observability::Sampler::measured`). An acceptance axis
    /// judged from a count nobody took is not accepted
    /// ([`SoakSpec::unmeasured_axes`]): `IMP-90` forbids claiming a run was
    /// stable on metrics that did not exist.
    pub measured: MeasuredMetrics,
}

/// The acceptance axes [`SoakReport::reduce`] judges from a counted quantity,
/// each named by the SLA metric its producer is declared under.
///
/// A count of zero on one of these is a statement only when something was
/// counting. Duplicate orders, orphan workers and unexplained reconcile
/// divergences are `IMP-90` Acceptance lines, the two deadline counts are its
/// "PM/execution SLA budget", and an unexpected restart resets the window
/// (§13).
pub const COUNTED_ACCEPTANCE_AXES: [SlaMetric; 6] = [
    SlaMetric::DuplicateOrders,
    SlaMetric::Restarts,
    SlaMetric::OrphanCount,
    SlaMetric::ReconcileDivergences,
    SlaMetric::PmDeadlineMisses,
    SlaMetric::ExecutionDeadlineMisses,
];

impl SoakSpec {
    /// The counted acceptance axes the collector declared no producer for, in
    /// [`COUNTED_ACCEPTANCE_AXES`] order. A window with any of them can be
    /// reduced and reported, never accepted.
    pub fn unmeasured_axes(&self) -> Vec<SlaMetric> {
        COUNTED_ACCEPTANCE_AXES
            .into_iter()
            .filter(|metric| !self.measured.contains(*metric))
            .collect()
    }
}

/// Run-wide monotonically increasing counters; a restart cannot erase history.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SoakCounters {
    /// Position-management deadline misses since run start.
    pub pm_deadline_misses: u64,
    /// Execution deadline misses since run start.
    pub execution_deadline_misses: u64,
    /// Repeated logical orders, including ambiguous repeated sends.
    pub duplicate_orders: u64,
    /// Unexpected process restarts since run start.
    pub restarts: u64,
    /// Reconnect attempts since run start.
    pub reconnects: u64,
    /// Unexplained reconciliation divergences since run start.
    pub reconcile_divergences: u64,
}

impl SoakCounters {
    fn values(&self) -> [u64; 6] {
        [
            self.pm_deadline_misses,
            self.execution_deadline_misses,
            self.duplicate_orders,
            self.restarts,
            self.reconnects,
            self.reconcile_divergences,
        ]
    }
}

/// Run-wide cumulative work counts (`IN-0011` §18 "events/sec", `plan/OPS.md`
/// OPS-15 THROUGHPUT): what the runtime decided, handed to execution and was
/// told filled since the run began. Counts, not a latency — the §2-b
/// THROUGHPUT latency (`UNIVERSE_SCAN_LATENCY_NS`) is a different quantity and
/// these never stand in for it.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ThroughputCounters {
    /// Decisions committed: execution plans and no-trade records.
    pub decisions: u64,
    /// Order intents admitted and handed to execution.
    pub intents: u64,
    /// Broker fills received and booked.
    pub fills: u64,
}

impl ThroughputCounters {
    fn values(&self) -> [u64; 3] {
        [self.decisions, self.intents, self.fills]
    }
}

/// Incident classes with an explicit, computed reset policy.
#[derive(Copy, Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum SoakIncidentKind {
    /// Unexpected process exit or restart.
    ProcessCrash,
    /// Unexplained memory growth.
    MemoryGrowth,
    /// Repeated logical order.
    DuplicateOrder,
    /// Durable state corruption.
    StateCorruption,
    /// SLA budget exhausted.
    DeadlineBudget,
    /// Broker truth and durable state disagree without explanation.
    ReconcileDivergence,
    /// Explained, bounded operational event; does not reset the window.
    ExplainedOperational,
}

impl SoakIncidentKind {
    /// Safety failures always reset; caller labels cannot override this policy.
    pub const fn requires_reset(self) -> bool {
        !matches!(self, Self::ExplainedOperational)
    }
}

/// One incident with alert and investigation evidence.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SoakIncident {
    /// Unique incident id in this run.
    pub id: String,
    /// Monotonic occurrence timestamp, inside the containing sample interval.
    pub at_monotonic_ns: u64,
    /// Reset policy is derived from this class.
    pub kind: SoakIncidentKind,
    /// Alert receipt and investigation evidence; cannot be empty.
    pub evidence_refs: Vec<String>,
}

/// Required measurement row. Missing/unknown JSON fields are errors, never zero.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SoakSample {
    /// Provenance recorded with the measurement; must match the run declaration.
    pub origin: SampleOrigin,
    /// Run the collector measured.
    pub run_id: String,
    /// Canonical release digest measured by the collector.
    pub release_identity: String,
    /// Collector host identity.
    pub host_fingerprint: String,
    /// Collector boot identity.
    pub boot_id: String,
    /// Contiguous sample number, starting at zero.
    pub sequence: u64,
    /// Monotonic time; wall jumps cannot lengthen a soak.
    pub monotonic_ns: u64,
    /// Recorded wall time/PIT metadata, never used for duration or slope.
    pub wall_time_ns: i64,
    /// Health accompanies wall time even during jumps.
    pub clock_healthy: bool,
    /// Resident working set bytes.
    pub rss_bytes: u64,
    /// Private committed bytes.
    pub private_commit_bytes: u64,
    /// Host/process resource gauges from the same observation.
    pub gauges: ResourceGauges,
    /// `ARCHITECTURE.md` §2-b POSITION and REACTION latency over the interval
    /// that ends at this sample. Required like every other field: a row written
    /// before these axes existed is refused rather than read as "nothing was
    /// observed", which it never said.
    pub semantic: SemanticLatencies,
    /// Run-wide counters, preserved across restarts.
    pub counters: SoakCounters,
    /// Run-wide work counts, or `None` when the collector had no producer for
    /// them. Required like every other field: `null` says "not counted", an
    /// absent key is refused.
    pub throughput: Option<ThroughputCounters>,
    /// Per-stage durations over the interval that ends at this sample, by
    /// stage name, or `None` when the collector times no stage. A stage that
    /// did not run in the interval is absent from the map, never a zero.
    pub stages: Option<BTreeMap<String, LatencyHistogram>>,
    /// Orphans observed now; the reducer retains the maximum, not just the last.
    pub orphan_count: u64,
    /// Incidents first reported in this interval.
    pub incidents: Vec<SoakIncident>,
    /// Per-sample collector evidence, required even when every counter is zero.
    pub evidence_refs: Vec<String>,
}

/// Supporting gauges from IMP-90 §11; all required, with explicit units.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResourceGauges {
    /// CPU utilization in parts per million of allocated capacity.
    pub cpu_ppm: u32,
    /// Pending event count.
    pub queue_depth: u64,
    /// Arrow buffer bytes.
    pub arrow_bytes: u64,
    /// Cache bytes.
    pub cache_bytes: u64,
    /// Open handles.
    pub open_handles: u64,
    /// Threads and tasks.
    pub threads_and_tasks: u64,
    /// Provider requests in this interval.
    pub provider_requests: u64,
    /// Active logical subscriptions.
    pub websocket_subscriptions: u64,
    /// SQLite WAL bytes, or `None` when the collector could not read them. A
    /// missing WAL file is a real zero (SQLite removes it on a clean
    /// checkpoint); a state directory that could not be read is not.
    pub wal_bytes: Option<u64>,
    /// Parquet bytes.
    pub parquet_bytes: u64,
    /// Decision latency p95, nanoseconds.
    pub decision_p95_ns: u64,
    /// Decision latency p99, nanoseconds.
    pub decision_p99_ns: u64,
}

/// Which latency quantile a caller asks a [`LatencyHistogram`] for.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Quantile {
    /// Nearest-rank 95th percentile.
    P95,
    /// Nearest-rank 99th percentile.
    P99,
}

impl Quantile {
    /// One observation in `per` may rank above the quantile.
    const fn per(self) -> u64 {
        match self {
            Quantile::P95 => 20,
            Quantile::P99 => 100,
        }
    }
}

/// The 1-based nearest rank of a quantile over `n` observations:
/// `n − ⌊n / per⌋`, which is `⌈q·n⌉`. The one rank rule every percentile in
/// this module uses, so "p95" means one thing across all of them.
const fn nearest_rank(n: u64, per: u64) -> u64 {
    n - n / per
}

/// Nearest-rank quantile of an ascending, non-empty series.
fn nearest_in_sorted(sorted: &[u64], quantile: Quantile) -> u64 {
    let n = sorted.len();
    sorted[n - n / quantile.per() as usize - 1]
}

/// Sub-buckets per power of two in a [`LatencyHistogram`].
const SUB_BUCKET_BITS: u32 = 4;
const SUB_BUCKETS: u64 = 1 << SUB_BUCKET_BITS;
/// Values below this are a bucket of their own, one nanosecond wide.
const EXACT_BELOW: u64 = 2 * SUB_BUCKETS;

/// Layout tag every serialized [`LatencyHistogram`] carries. A histogram
/// written under another bucket rule is refused rather than read with the
/// wrong bucket widths; changing the rule changes this string.
pub const LATENCY_HISTOGRAM_LAYOUT: &str = "log2_sub16.v1";

/// The bucket a duration falls in.
///
/// Durations below 32 ns are exact. Above that every power of two
/// `[2^k, 2^(k+1))` is cut into 16 equal buckets, so a bucket is at most
/// `1/16` as wide as its own lower bound. Integer arithmetic only: the same
/// duration lands in the same bucket on every host, and 976 buckets cover
/// every `u64`.
fn bucket_of(value_ns: u64) -> u16 {
    if value_ns < EXACT_BELOW {
        return value_ns as u16;
    }
    let msb = 63 - value_ns.leading_zeros();
    let shift = msb - SUB_BUCKET_BITS;
    ((u64::from(shift) + 1) * SUB_BUCKETS + ((value_ns >> shift) - SUB_BUCKETS)) as u16
}

/// Smallest duration in a bucket.
fn bucket_lower(bucket: u16) -> u64 {
    let bucket = u64::from(bucket);
    if bucket < EXACT_BELOW {
        return bucket;
    }
    (SUB_BUCKETS + bucket % SUB_BUCKETS) << (bucket / SUB_BUCKETS - 1)
}

/// Largest duration in a bucket — the value a quantile reports.
fn bucket_upper(bucket: u16) -> u64 {
    let lower = bucket_lower(bucket);
    let bucket = u64::from(bucket);
    if bucket < EXACT_BELOW {
        return lower;
    }
    lower + ((1_u64 << (bucket / SUB_BUCKETS - 1)) - 1)
}

/// The latency of one workload over one sample interval, as a histogram of
/// every observation in it — `ARCHITECTURE.md` §2-b POSITION or REACTION,
/// `IMP-90` §11 "decision latency p95/p99".
///
/// A histogram and not a pair of percentiles, for two reasons:
///
/// * **Nothing is dropped.** Every observation lands in a bucket, so the count
///   and the quantiles describe the same set however many observations an
///   interval holds. A bounded list of recent values would keep the count and
///   lose the old slow ones — a pass read off a sample that forgot its breach.
/// * **Intervals merge.** A window's quantile is the quantile of the merged
///   histograms, so an interval with a thousand observations weighs a thousand
///   times one with a single observation. A percentile of per-interval
///   percentiles cannot do that.
///
/// The price is resolution, bounded and on the safe side: a quantile reports
/// the largest duration of the bucket the rank falls in, which overstates the
/// true value by less than 1/16 (6.25 %, inside 2^(1/8) ≈ 9.05 %) and never
/// understates it. An interval in which the workload never ran is the empty
/// histogram: no observation, no quantile, never a zero.
///
/// The counts are private; a value is built by [`LatencyHistogram::record`]
/// and [`LatencyHistogram::merge`], or read back from JSON through the checks
/// of [`LatencyHistogramWire`].
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "LatencyHistogramWire", into = "LatencyHistogramWire")]
pub struct LatencyHistogram {
    counts: BTreeMap<u16, u64>,
}

impl LatencyHistogram {
    /// The interval in which the workload never ran.
    pub const EMPTY: LatencyHistogram = LatencyHistogram {
        counts: BTreeMap::new(),
    };

    /// Counts one duration, nanoseconds. The caller owns the clock.
    pub fn record(&mut self, elapsed_ns: u64) {
        let count = self.counts.entry(bucket_of(elapsed_ns)).or_insert(0);
        *count = count.saturating_add(1);
    }

    /// Adds every observation of `other`. Order-free: merging A then B equals
    /// merging B then A, bucket by bucket.
    pub fn merge(&mut self, other: &LatencyHistogram) {
        for (&bucket, &count) in &other.counts {
            let held = self.counts.entry(bucket).or_insert(0);
            *held = held.saturating_add(count);
        }
    }

    /// Every observation counted.
    pub fn observations(&self) -> u64 {
        self.counts
            .values()
            .fold(0_u64, |total, count| total.saturating_add(*count))
    }

    /// Whether nothing was observed.
    pub fn is_empty(&self) -> bool {
        self.counts.is_empty()
    }

    /// The nearest-rank quantile: the largest duration of the bucket holding
    /// the `⌈q·n⌉`-th observation. `None` when nothing was observed.
    pub fn quantile(&self, quantile: Quantile) -> Option<u64> {
        let rank = nearest_rank(self.observations(), quantile.per());
        let mut seen = 0_u64;
        self.counts.iter().find_map(|(&bucket, &count)| {
            seen = seen.saturating_add(count);
            (seen >= rank).then(|| bucket_upper(bucket))
        })
    }

    /// Nearest-rank p95, nanoseconds; `None` when nothing was observed.
    pub fn p95_ns(&self) -> Option<u64> {
        self.quantile(Quantile::P95)
    }

    /// Nearest-rank p99, nanoseconds; `None` when nothing was observed.
    pub fn p99_ns(&self) -> Option<u64> {
        self.quantile(Quantile::P99)
    }

    /// The largest duration of the highest non-empty bucket, nanoseconds —
    /// the bound every observation is at or under, read on the quantiles' rule:
    /// it overstates the true maximum by less than 1/16 and never understates
    /// it. `None` when nothing was observed.
    pub fn max_ns(&self) -> Option<u64> {
        self.counts
            .keys()
            .next_back()
            .map(|&bucket| bucket_upper(bucket))
    }

    /// An upper bound of the time every observation took together: each
    /// observation counted at the largest duration of its bucket, so the bound
    /// overstates the true total by less than 1/16 and never understates it.
    /// Saturates at `u64::MAX`. Zero for the empty histogram.
    pub fn upper_total_ns(&self) -> u64 {
        self.counts.iter().fold(0_u64, |total, (&bucket, &count)| {
            total.saturating_add(bucket_upper(bucket).saturating_mul(count))
        })
    }

    /// `(lowest, highest, count)` of every non-empty bucket, ascending.
    pub fn buckets(&self) -> impl Iterator<Item = (u64, u64, u64)> + '_ {
        self.counts
            .iter()
            .map(|(&bucket, &count)| (bucket_lower(bucket), bucket_upper(bucket), count))
    }
}

/// Serde form of [`LatencyHistogram`]: the layout tag, the total, and the
/// non-empty buckets as `[lowest duration, count]`. Every field is re-validated
/// on the way in.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LatencyHistogramWire {
    /// [`LATENCY_HISTOGRAM_LAYOUT`].
    pub layout: String,
    /// Every observation in the interval; the sum of the bucket counts.
    pub observations: u64,
    /// `[lowest duration of the bucket, count]`, ascending, counts ≥ 1.
    pub buckets: Vec<(u64, u64)>,
}

impl TryFrom<LatencyHistogramWire> for LatencyHistogram {
    type Error = SoakError;

    /// # Errors
    ///
    /// [`SoakError::Invalid`] for another layout, a bucket boundary this layout
    /// does not have, buckets out of order or repeated, an empty bucket, or a
    /// total that is not the sum of the buckets.
    fn try_from(wire: LatencyHistogramWire) -> Result<Self, Self::Error> {
        if wire.layout != LATENCY_HISTOGRAM_LAYOUT {
            return Err(SoakError::Invalid(format!(
                "latency histogram: layout {:?} is not {LATENCY_HISTOGRAM_LAYOUT}",
                wire.layout
            )));
        }
        let mut counts = BTreeMap::new();
        let mut total = 0_u64;
        let mut previous: Option<u64> = None;
        for (lower, count) in wire.buckets {
            let bucket = bucket_of(lower);
            if bucket_lower(bucket) != lower {
                return Err(SoakError::Invalid(format!(
                    "latency histogram: {lower} ns is not a bucket boundary"
                )));
            }
            if previous.is_some_and(|previous| previous >= lower) {
                return Err(SoakError::Invalid(
                    "latency histogram: buckets out of order or repeated".into(),
                ));
            }
            if count == 0 {
                return Err(SoakError::Invalid(
                    "latency histogram: an empty bucket is not written".into(),
                ));
            }
            total = total.checked_add(count).ok_or_else(|| {
                SoakError::Invalid("latency histogram: bucket counts overflow".into())
            })?;
            counts.insert(bucket, count);
            previous = Some(lower);
        }
        if total != wire.observations {
            return Err(SoakError::Invalid(format!(
                "latency histogram: {} observations declared, {total} in the buckets",
                wire.observations
            )));
        }
        Ok(LatencyHistogram { counts })
    }
}

impl From<LatencyHistogram> for LatencyHistogramWire {
    fn from(histogram: LatencyHistogram) -> Self {
        LatencyHistogramWire {
            layout: LATENCY_HISTOGRAM_LAYOUT.to_string(),
            observations: histogram.observations(),
            buckets: histogram
                .counts
                .iter()
                .map(|(&bucket, &count)| (bucket_lower(bucket), count))
                .collect(),
        }
    }
}

/// The two `ARCHITECTURE.md` §2-b workloads the host times end to end, each over
/// the interval that ends at its sample.
///
/// THROUGHPUT — whole-universe processing — has no slot: nothing times it yet,
/// and [`crate::sla`] reports its metric `NO_PRODUCER` rather than let it borrow
/// one of these.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SemanticLatencies {
    /// Position change → intent (§2-b POSITION).
    pub position: LatencyHistogram,
    /// Market change → candidate re-evaluation (§2-b REACTION).
    pub reaction: LatencyHistogram,
}

impl SemanticLatencies {
    /// Neither workload ran in the interval.
    pub const UNOBSERVED: SemanticLatencies = SemanticLatencies {
        position: LatencyHistogram::EMPTY,
        reaction: LatencyHistogram::EMPTY,
    };
}

/// The host service-loop window behind [`ResourceGauges::decision_p95_ns`] and
/// [`ResourceGauges::decision_p99_ns`]: the last `capacity` step durations.
///
/// Bounded because every queue and cache is (`IMP-40` §3). Once full, each new
/// step replaces the oldest, and the quantiles are exact over what is held — a
/// sliding window over recent steps, read at every sample and never emptied.
/// The §2-b workloads do not use it: an interval's workload latency must count
/// every observation, which is what [`LatencyHistogram`] is for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LatencyRing {
    retained: Vec<u64>,
    next: usize,
    capacity: usize,
}

impl LatencyRing {
    /// An empty ring that holds at most `capacity` durations.
    ///
    /// # Errors
    ///
    /// [`SoakError::Invalid`] for a capacity of zero: a ring that can hold
    /// nothing has no quantile to give.
    pub fn new(capacity: usize) -> Result<LatencyRing, SoakError> {
        if capacity == 0 {
            return Err(SoakError::Invalid(
                "a latency ring needs room for one observation".into(),
            ));
        }
        Ok(LatencyRing {
            retained: Vec::with_capacity(capacity),
            next: 0,
            capacity,
        })
    }

    /// Records one duration, nanoseconds. The caller owns the clock.
    pub fn note(&mut self, elapsed_ns: u64) {
        if self.retained.len() < self.capacity {
            self.retained.push(elapsed_ns);
            return;
        }
        self.retained[self.next] = elapsed_ns;
        self.next = (self.next + 1) % self.capacity;
    }

    /// Nearest-rank p95 and p99 of the durations held, or `None` when the
    /// ring holds none.
    pub fn quantiles(&self) -> Option<(u64, u64)> {
        if self.retained.is_empty() {
            return None;
        }
        let mut sorted = self.retained.clone();
        sorted.sort_unstable();
        Some((
            nearest_in_sorted(&sorted, Quantile::P95),
            nearest_in_sorted(&sorted, Quantile::P99),
        ))
    }
}

/// Regression over every sample, plus nearest-rank p95 and peak.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct MemorySummary {
    /// Maximum observed bytes.
    pub peak_bytes: u64,
    /// Nearest-rank 95th percentile, bytes.
    pub p95_bytes: u64,
    /// Ordinary least-squares slope against elapsed monotonic hours, MiB/hour.
    pub slope_mib_per_hour: f64,
}

impl MemorySummary {
    /// Peak, nearest-rank p95 and least-squares slope of one `u64` series.
    ///
    /// The series is chosen by `bytes`, so the same reduction serves RSS,
    /// private commit and every other [`ResourceGauges`] axis
    /// ([`crate::sla`] reads latency, queue depth and WAL bytes through it
    /// rather than writing a second p95).
    ///
    /// `None` when the window cannot carry a regression at all: fewer than two
    /// samples, or two or more samples that all share one instant. Both leave
    /// the slope's denominator at zero, and a `NaN` slope reported as a number
    /// is exactly the silent-zero this crate refuses. Callers turn it into a
    /// refusal ([`SoakReport::reduce`]) or a `NOT_MEASURED` verdict
    /// ([`crate::sla::evaluate`]).
    pub fn over(samples: &[SoakSample], bytes: impl Fn(&SoakSample) -> u64) -> Option<Self> {
        if samples.len() < 2 {
            return None;
        }
        let mut sorted: Vec<_> = samples.iter().map(&bytes).collect();
        sorted.sort_unstable();
        let n = samples.len() as f64;
        // Subtract the u64 epoch BEFORE conversion; long uptime cannot erase small intervals.
        let x = |s: &SoakSample| {
            (s.monotonic_ns - samples[0].monotonic_ns) as f64 / 3_600_000_000_000.0
        };
        let mean_x = samples.iter().map(x).sum::<f64>() / n;
        let mean_y = samples
            .iter()
            .map(|s| bytes(s) as f64 / 1_048_576.0)
            .sum::<f64>()
            / n;
        let numerator: f64 = samples
            .iter()
            .map(|s| (x(s) - mean_x) * (bytes(s) as f64 / 1_048_576.0 - mean_y))
            .sum();
        let denominator: f64 = samples.iter().map(|s| (x(s) - mean_x).powi(2)).sum();
        if denominator == 0.0 {
            return None;
        }
        Some(MemorySummary {
            peak_bytes: sorted[sorted.len() - 1],
            p95_bytes: nearest_in_sorted(&sorted, Quantile::P95),
            slope_mib_per_hour: numerator / denominator,
        })
    }
}

/// Failed acceptance axes, including reset-causing incidents.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub enum SoakFailure {
    /// A safety incident requires a new run/window.
    Incident(String),
    /// RSS or private-commit growth exceeds the declared budget.
    MemoryGrowth,
    /// Peak RSS or private commit exceeds its declared budget.
    MemoryPeak,
    /// PM/execution deadline budget exceeded.
    DeadlineBudget,
    /// A duplicate order was observed.
    DuplicateOrder,
    /// Unexpected restart was observed.
    Restart,
    /// Orphans were observed at any point.
    Orphan,
    /// Unexplained reconciliation divergence was observed.
    ReconcileDivergence,
    /// Clock metadata was unhealthy; the run cannot establish healthy PIT.
    ClockUnhealthy,
}

/// Acceptance of supplied evidence, never an assertion that a collector ran.
#[derive(Copy, Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub enum SoakResult {
    /// Recorded-host evidence satisfies the window; collector authenticity is external.
    WindowSatisfied,
    /// Synthetic coverage satisfies the budgets, but cannot pass a production soak.
    FixtureWindowSatisfied,
    /// Valid observations, but less than five days of contiguous coverage.
    Incomplete,
    /// Valid observations, but at least one counted acceptance axis had no
    /// producer ([`SoakReport::unmeasured`]): however long the window, a zero
    /// nobody counted cannot be accepted.
    NotMeasured,
    /// Safety/budget failure; retain evidence and begin a fresh run after repair.
    ResetRequired,
}

/// Reducer-produced report; deserialization cannot manufacture a trusted pass.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct SoakReport {
    spec: SoakSpec,
    started_at_ns: i64,
    ended_at_ns: i64,
    elapsed_ns: u64,
    sample_count: usize,
    rss: MemorySummary,
    private_commit: MemorySummary,
    counters: SoakCounters,
    max_orphan_count: u64,
    incidents: Vec<SoakIncident>,
    failures: Vec<SoakFailure>,
    unmeasured: Vec<SlaMetric>,
    result: SoakResult,
    evidence_refs: Vec<EvidenceRef>,
}

impl SoakReport {
    /// Validate an entire window before reducing it. No I/O or wall-clock reads.
    pub fn reduce(
        spec: SoakSpec,
        samples: &[SoakSample],
        restore: &RestoreDrillReport,
    ) -> Result<Self, SoakError> {
        if samples.len() < 2
            || spec.run_id.trim().is_empty()
            || spec.host_fingerprint.trim().is_empty()
            || spec.boot_id.trim().is_empty()
            || spec.max_rss_bytes == 0
            || spec.max_private_commit_bytes == 0
            || !spec.max_memory_slope_mib_per_hour.is_finite()
            || spec.max_memory_slope_mib_per_hour < 0.0
        {
            return Err(SoakError::Invalid("spec or fewer than two samples".into()));
        }
        for required in [
            SoakPrerequisite::FaultSuite,
            SoakPrerequisite::ResourceBenchmark,
            SoakPrerequisite::LegacyPathOff,
            SoakPrerequisite::MetricsAndAlerts,
            SoakPrerequisite::LogRetention,
            SoakPrerequisite::RestartRecovery,
        ] {
            if !spec.prerequisites.contains_key(&required) {
                return Err(SoakError::Invalid(format!(
                    "missing prerequisite {required:?}"
                )));
            }
        }
        if restore.release_identity() != &spec.release_identity {
            return Err(SoakError::ForeignRelease);
        }
        if !restore.passed() {
            return Err(SoakError::Invalid("restore drill failed".into()));
        }
        let mut refs = BTreeSet::new();
        let mut incident_ids = BTreeSet::new();
        let mut incidents = Vec::new();
        for (index, sample) in samples.iter().enumerate() {
            if sample.release_identity != spec.release_identity.as_str() {
                return Err(SoakError::ForeignRelease);
            }
            if sample.run_id != spec.run_id
                || sample.origin != spec.origin
                || sample.host_fingerprint != spec.host_fingerprint
                || sample.boot_id != spec.boot_id
                || sample.sequence != index as u64
                || sample.wall_time_ns < 0
                || sample.rss_bytes == 0
                || sample.private_commit_bytes == 0
                || sample.gauges.cpu_ppm > 1_000_000
                || sample.gauges.decision_p95_ns > sample.gauges.decision_p99_ns
            {
                return Err(SoakError::Invalid(format!(
                    "sample {index}: identity, sequence or gauges"
                )));
            }
            let previous = index.checked_sub(1).map(|i| &samples[i]);
            if let Some(previous) = previous {
                let gap = sample.monotonic_ns.checked_sub(previous.monotonic_ns);
                if !matches!(gap, Some(1..=MAX_SAMPLE_GAP_NS)) {
                    return Err(SoakError::Invalid(format!(
                        "sample {index}: missing/reversed coverage"
                    )));
                }
                if sample
                    .counters
                    .values()
                    .iter()
                    .zip(previous.counters.values())
                    .any(|(a, b)| *a < b)
                {
                    return Err(SoakError::Invalid(format!(
                        "sample {index}: counter history lost"
                    )));
                }
                if let (Some(now), Some(before)) = (&sample.throughput, &previous.throughput)
                    && now
                        .values()
                        .iter()
                        .zip(before.values())
                        .any(|(a, b)| *a < b)
                {
                    return Err(SoakError::Invalid(format!(
                        "sample {index}: throughput history lost"
                    )));
                }
            }
            collect_refs(&sample.evidence_refs, &mut refs)?;
            for incident in &sample.incidents {
                if incident.id.trim().is_empty()
                    || !incident_ids.insert(incident.id.clone())
                    || incident.at_monotonic_ns > sample.monotonic_ns
                    || incident.at_monotonic_ns
                        < previous.map_or(sample.monotonic_ns, |p| p.monotonic_ns)
                {
                    return Err(SoakError::Invalid("incident identity/time".into()));
                }
                collect_refs(&incident.evidence_refs, &mut refs)?;
                incidents.push(incident.clone());
            }
        }
        let first = &samples[0];
        let last = &samples[samples.len() - 1];
        let elapsed_ns = last.monotonic_ns - first.monotonic_ns;
        let summary = |bytes: fn(&SoakSample) -> u64| {
            MemorySummary::over(samples, bytes).ok_or_else(|| {
                SoakError::Invalid("memory regression needs two distinct instants".into())
            })
        };
        let rss = summary(|s| s.rss_bytes)?;
        let private_commit = summary(|s| s.private_commit_bytes)?;
        let max_orphan_count = samples.iter().map(|s| s.orphan_count).fold(0, u64::max);
        let mut failures: Vec<_> = incidents
            .iter()
            .filter(|i| i.kind.requires_reset())
            .map(|i| SoakFailure::Incident(i.id.clone()))
            .collect();
        for (failed, reason) in [
            (
                rss.slope_mib_per_hour > spec.max_memory_slope_mib_per_hour
                    || private_commit.slope_mib_per_hour > spec.max_memory_slope_mib_per_hour,
                SoakFailure::MemoryGrowth,
            ),
            (
                rss.peak_bytes > spec.max_rss_bytes
                    || private_commit.peak_bytes > spec.max_private_commit_bytes,
                SoakFailure::MemoryPeak,
            ),
            (
                last.counters.pm_deadline_misses > spec.pm_deadline_budget
                    || last.counters.execution_deadline_misses > spec.execution_deadline_budget,
                SoakFailure::DeadlineBudget,
            ),
            (
                last.counters.duplicate_orders > 0,
                SoakFailure::DuplicateOrder,
            ),
            (last.counters.restarts > 0, SoakFailure::Restart),
            (max_orphan_count > 0, SoakFailure::Orphan),
            (
                last.counters.reconcile_divergences > 0,
                SoakFailure::ReconcileDivergence,
            ),
            (
                samples.iter().any(|s| !s.clock_healthy),
                SoakFailure::ClockUnhealthy,
            ),
        ] {
            if failed {
                failures.push(reason);
            }
        }
        // A failure outranks an unmeasured axis: a positive count is evidence
        // whoever declared it. An unmeasured axis outranks a short window,
        // because more days cannot make it acceptable.
        let unmeasured = spec.unmeasured_axes();
        let result = if !failures.is_empty() {
            SoakResult::ResetRequired
        } else if !unmeasured.is_empty() {
            SoakResult::NotMeasured
        } else if elapsed_ns < FIVE_DAYS_NS {
            SoakResult::Incomplete
        } else if spec.origin == SampleOrigin::OfflineFixture {
            SoakResult::FixtureWindowSatisfied
        } else {
            SoakResult::WindowSatisfied
        };
        refs.extend(spec.prerequisites.values().cloned());
        refs.extend(restore.evidence_refs().iter().cloned());
        Ok(Self {
            spec,
            started_at_ns: first.wall_time_ns,
            ended_at_ns: last.wall_time_ns,
            elapsed_ns,
            sample_count: samples.len(),
            rss,
            private_commit,
            counters: last.counters.clone(),
            max_orphan_count,
            incidents,
            failures,
            unmeasured,
            result,
            evidence_refs: refs.into_iter().collect(),
        })
    }

    /// Verdict over supplied observations.
    pub const fn result(&self) -> SoakResult {
        self.result
    }
    /// Fixture versus recorded-host provenance, retained in the output.
    pub const fn origin(&self) -> SampleOrigin {
        self.spec.origin
    }
    /// Monotonic coverage, independent of wall-clock metadata.
    pub const fn elapsed_ns(&self) -> u64 {
        self.elapsed_ns
    }
    /// RSS peak/p95/regression.
    pub const fn rss(&self) -> &MemorySummary {
        &self.rss
    }
    /// Private-commit peak/p95/regression.
    pub const fn private_commit(&self) -> &MemorySummary {
        &self.private_commit
    }
    /// All failed safety/acceptance axes.
    pub fn failures(&self) -> &[SoakFailure] {
        &self.failures
    }
    /// Counted acceptance axes the collector had no producer for.
    pub fn unmeasured(&self) -> &[SlaMetric] {
        &self.unmeasured
    }
    /// Maximum orphans observed, including transient orphans.
    pub const fn max_orphan_count(&self) -> u64 {
        self.max_orphan_count
    }
    /// Run-wide deadline, duplicate-order, restart and reconnect counters.
    pub const fn counters(&self) -> &SoakCounters {
        &self.counters
    }
    /// All incidents, including explained operational events.
    pub fn incidents(&self) -> &[SoakIncident] {
        &self.incidents
    }
    /// Measurement, incident, prerequisite and restore evidence retained by the reducer.
    pub fn evidence_refs(&self) -> &[EvidenceRef] {
        &self.evidence_refs
    }
    /// Reuse under another build is refused.
    pub fn verify_release(&self, identity: &ReleaseBundleIdentity) -> Result<(), SoakError> {
        if identity != &self.spec.release_identity {
            return Err(SoakError::ForeignRelease);
        }
        Ok(())
    }
}

fn collect_refs(values: &[String], refs: &mut BTreeSet<EvidenceRef>) -> Result<(), SoakError> {
    if values.is_empty() {
        return Err(SoakError::Invalid("missing evidence refs".into()));
    }
    for value in values {
        refs.insert(EvidenceRef::new(value).map_err(|e| SoakError::Invalid(e.to_string()))?);
    }
    Ok(())
}
