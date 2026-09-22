//! Pure IMP-90 sample reduction. All times, counters and evidence come from the
//! caller. A fixture report is never evidence of an actual five-day host run.
//! Counters are cumulative across process restarts, not process-local deltas.

use std::collections::{BTreeMap, BTreeSet};

use crate::release::{EvidenceRef, ReleaseBundleIdentity};
use crate::restore::RestoreDrillReport;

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
    /// Run-wide counters, preserved across restarts.
    pub counters: SoakCounters,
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
    /// SQLite WAL bytes.
    pub wal_bytes: u64,
    /// Parquet bytes.
    pub parquet_bytes: u64,
    /// Decision latency p95, nanoseconds.
    pub decision_p95_ns: u64,
    /// Decision latency p99, nanoseconds.
    pub decision_p99_ns: u64,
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
            p95_bytes: sorted[sorted.len() - sorted.len() / 20 - 1],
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
        let result = if !failures.is_empty() {
            SoakResult::ResetRequired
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
