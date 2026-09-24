//! The OPS-15 producer: the code that actually reads the operating system.
//!
//! `stock_runtime::soak` reduces [`SoakSample`] rows and `stock_runtime::sla`
//! compares them against a budget. Both are pure, and until this module existed
//! nothing produced a row for them: the five-day soak, the SLA verdicts and the
//! `IMP-90` §11 metric list were a reducer with no input.
//!
//! What it measures, and what it refuses to:
//!
//! | axis | source |
//! |---|---|
//! | `rss_bytes` | `K32GetProcessMemoryInfo` → `WorkingSetSize` |
//! | `private_commit_bytes` | `K32GetProcessMemoryInfo` → `PrivateUsage` |
//! | `open_handles` | `GetProcessHandleCount` |
//! | `threads_and_tasks` | `Thread32First`/`Thread32Next` filtered to this pid |
//! | `cpu_ppm` | `GetProcessTimes` kernel+user delta ÷ wall delta ÷ logical CPUs |
//! | `wal_bytes` | `<state-dir>/*.sqlite-wal` file sizes, summed; `null` when the directory or a file could not be read |
//! | `queue_depth` | [`Snapshot::pending`] + [`Snapshot::unacked_frames`] |
//! | `decision_p95_ns` / `decision_p99_ns` | nearest-rank over a fixed ring of **host service-loop step** durations |
//! | `semantic.position` / `semantic.reaction` | [`Sampler::note_position`] / [`Sampler::note_reaction`]: one latency histogram per interval of the §2-b workload durations the runner times on the engine's monotonic clock — every observation counted, none dropped |
//! | `clock_healthy` | [`Snapshot::clock`] — the OPS-17 verdict: local wall/monotonic self-consistency AND an in-budget, current authoritative (SNTP) offset |
//! | everything else | **not measured** — see below |
//!
//! The two host percentiles are the host loop and nothing else. They are
//! published under `stock_runtime::sla::SlaAxis::Host`, never as §2-b's
//! POSITION, REACTION or THROUGHPUT: those are three different causal workloads
//! (position change → intent, market change → candidate re-evaluation,
//! whole-universe processing). POSITION and REACTION have their own entry
//! points and their own histograms; an interval in which nobody timed them is
//! published as unobserved, and its verdict is `NOT_MEASURED` with
//! `NO_OBSERVATIONS` — which is every interval until the runner calls them.
//! THROUGHPUT has no entry point and reports `NO_PRODUCER`.
//!
//! `arrow_bytes`, `cache_bytes`, `parquet_bytes`, `provider_requests`,
//! `websocket_subscriptions`, `orphan_count` and the THROUGHPUT latency have no
//! producer in this process yet. The gauges are reported as zero because
//! [`ResourceGauges`] has no optional field — and that zero is never left
//! silent: the first sample of a run records one [`SoakIncident`] per
//! unmeasured axis ([`SoakIncidentKind::ExplainedOperational`], so it does not
//! reset the soak window), and [`Sampler::measured`] leaves those metrics out of
//! the set [`stock_runtime::sla::evaluate`] is willing to compare. An axis
//! nobody produces reports `NOT_MEASURED`, not `PASS`.
//!
//! A *failed* reading is treated the same way and separately: when
//! `K32GetProcessMemoryInfo` returns `FALSE`, the sample carries
//! `rss_bytes = 0` **and** an incident naming the failure, and
//! `stock_runtime::soak::SoakReport::reduce` refuses a window containing it.
//! That is the intended outcome: a soak whose collector stopped working is not
//! a soak that passed.
//!
//! On non-Windows the probe compiles and reports every process axis as
//! unavailable, so the crate builds and the tests state the platform gap
//! instead of hiding it.
//!
//! # Published file contract
//!
//! [`Sampler::publish`] writes `<state-dir>/health/sla.json` by writing a
//! temporary file in the same directory and renaming it over the destination,
//! so a reader never sees a half-written report. The top-level shape is fixed
//! (`stock_runtime::sla::SLA_REPORT_SCHEMA`):
//!
//! ```json
//! {
//!   "schema": "sla_report.v3",
//!   "generated_at_ns": 1750000000000000000,
//!   "verdicts": [ { "axis": "MEMORY", "metric": "RSS_BYTES", "status": "PASS",
//!                   "observed": 104857600, "budget": 209715200,
//!                   "gap": null, "evidence_ref": "soak-sample:run:12",
//!                   "latest_breach": false } ],
//!   "memory": { "rss": { "peak_bytes": 0, "p95_bytes": 0,
//!                        "slope_mib_per_hour": 0.0 },
//!               "private_commit": null },
//!   "samples": 120
//! }
//! ```
//!
//! The file is the published health evidence for an operator or a later
//! surface; no binary in this workspace reads it back today. `status` is never
//! absent and never inferred: a metric that was not compared says
//! `NOT_MEASURED` with a named `gap`.
//!
//! # Wiring
//!
//! This module holds no loop and no clock of its own. The executable's tick
//! calls [`Sampler::observe`] with the time it already sampled, the
//! [`Snapshot`] it already computed and how long the tick took; when a sample
//! comes back it persists it and republishes the report. The SQL is
//! [`store`], the `DurableExecution` methods that use it are
//! `service/durable/telemetry.rs`, and the alert side is [`SlaAlerter`].

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use rusqlite::{Connection, OptionalExtension, Transaction, params};
use stock_domain::error::DomainError;
use stock_runtime::alert::{
    AlertLedger, AlertPolicy, AlertRecord, Delivery, EvidenceRef, Fingerprint, RaiseOutcome,
    Severity,
};
use stock_runtime::sla::{MeasuredMetrics, SlaMetric, SlaReport, SlaStatus, SlaVerdict};
use stock_runtime::soak::{
    LatencyHistogram, LatencyRing, ResourceGauges, SampleOrigin, SemanticLatencies, SoakCounters,
    SoakIncident, SoakIncidentKind, SoakSample,
};

use crate::service::{HostError, Result, Snapshot, Time};

/// Directory, relative to the state directory, that the health file lives in.
pub const HEALTH_DIR: &str = "health";
/// Published SLA report file name.
pub const SLA_FILE: &str = "sla.json";

/// How many host service-loop steps the step ring keeps.
///
/// At the 50 ms tick, `IMP-90` §11's longest sample interval (five minutes) is
/// 6 000 steps and the 60 s interval this host samples at is 1 200. 4 096 is the
/// power of two nearest to the five-minute count, one 32 KiB allocation of
/// `u64`s, and covers 204.8 s of steps — every step since the previous 60 s
/// sample and the ones before it. A nearest-rank p99 over 4 096 steps has 40
/// above it (`⌊4 096 / 100⌋`), enough for the percentile to mean something.
/// The §2-b workload latencies are histograms and keep every observation; this
/// window bounds only the host step.
pub const LATENCY_WINDOW: usize = 4_096;

/// Default retention horizon for [`store::prune_before`]: seven days.
///
/// Derived, not chosen: `stock_runtime::soak::FIVE_DAYS_NS` is the window an
/// acceptance run must cover uninterrupted, so the series has to outlive five
/// days of samples plus the time it takes to reduce and archive them. Seven
/// days is the next whole week; anything shorter could delete a sample the
/// report it belongs to still needs.
pub const SAMPLE_RETENTION_NS: i64 = 7 * 24 * 60 * 60 * 1_000_000_000;

/// A reading, or the named reason there is none. Never a zero standing in for
/// a failure.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Measured<T> {
    /// The value the operating system reported.
    Value(T),
    /// No value: the axis has no producer, or the query failed.
    Unavailable(&'static str),
}

impl<T> Measured<T> {
    /// The value, if there is one.
    pub fn value(self) -> Option<T> {
        match self {
            Measured::Value(value) => Some(value),
            Measured::Unavailable(_) => None,
        }
    }

    /// The reason there is no value, if there is none.
    pub const fn gap(&self) -> Option<&'static str> {
        match self {
            Measured::Value(_) => None,
            Measured::Unavailable(reason) => Some(reason),
        }
    }
}

/// Working set and private commit from one observation of the process.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProcessMemory {
    /// Resident working set, bytes.
    pub rss_bytes: u64,
    /// Private committed memory, bytes.
    pub private_commit_bytes: u64,
}

/// The operating-system queries the sampler needs.
///
/// A trait, so a test can inject a failing probe and assert that the failure is
/// recorded rather than rounded to zero. There is exactly one production
/// implementation, [`OsProbe`].
pub trait ProcessProbe {
    /// Working set and private commit of this process.
    fn memory(&self) -> Measured<ProcessMemory>;
    /// Open kernel handles held by this process.
    fn open_handles(&self) -> Measured<u64>;
    /// OS threads belonging to this process.
    fn threads(&self) -> Measured<u64>;
    /// Cumulative kernel + user CPU time of this process, nanoseconds.
    fn cpu_time_ns(&self) -> Measured<u64>;
    /// Logical processors the CPU share is measured against.
    fn logical_cpus(&self) -> Measured<u32>;
}

/// The real process queries.
#[derive(Clone, Copy, Debug, Default)]
pub struct OsProbe;

#[cfg(windows)]
mod windows_probe {
    use super::{Measured, OsProbe, ProcessMemory, ProcessProbe};
    use windows_sys::Win32::Foundation::{CloseHandle, FILETIME, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next,
    };
    use windows_sys::Win32::System::ProcessStatus::{
        K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
    };
    use windows_sys::Win32::System::Threading::{
        GetCurrentProcess, GetCurrentProcessId, GetProcessHandleCount, GetProcessTimes,
    };

    /// FILETIME counts 100-nanosecond intervals.
    const FILETIME_NS: u64 = 100;

    fn filetime_ns(value: FILETIME) -> u64 {
        (u64::from(value.dwHighDateTime) << 32 | u64::from(value.dwLowDateTime)) * FILETIME_NS
    }

    impl ProcessProbe for OsProbe {
        fn memory(&self) -> Measured<ProcessMemory> {
            let mut counters = PROCESS_MEMORY_COUNTERS_EX {
                cb: u32::try_from(size_of::<PROCESS_MEMORY_COUNTERS_EX>()).unwrap_or(0),
                ..Default::default()
            };
            // SAFETY: a pseudo-handle to this process, a `cb` that matches the
            // struct actually passed, and a pointer to a live local. The EX
            // layout extends the base one, which is what the API contract asks
            // for when `cb` names the larger size.
            let ok = unsafe {
                K32GetProcessMemoryInfo(
                    GetCurrentProcess(),
                    (&raw mut counters).cast::<PROCESS_MEMORY_COUNTERS>(),
                    counters.cb,
                )
            };
            if ok == 0 {
                return Measured::Unavailable("K32GetProcessMemoryInfo failed");
            }
            Measured::Value(ProcessMemory {
                rss_bytes: counters.WorkingSetSize as u64,
                private_commit_bytes: counters.PrivateUsage as u64,
            })
        }

        fn open_handles(&self) -> Measured<u64> {
            let mut count = 0u32;
            // SAFETY: pseudo-handle plus a pointer to a live local u32.
            let ok = unsafe { GetProcessHandleCount(GetCurrentProcess(), &raw mut count) };
            if ok == 0 {
                return Measured::Unavailable("GetProcessHandleCount failed");
            }
            Measured::Value(u64::from(count))
        }

        fn threads(&self) -> Measured<u64> {
            // SAFETY: documented constructor; the returned handle is checked
            // against INVALID_HANDLE_VALUE before use and closed exactly once.
            let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) };
            if snapshot == INVALID_HANDLE_VALUE {
                return Measured::Unavailable("CreateToolhelp32Snapshot failed");
            }
            // SAFETY: GetCurrentProcessId takes no arguments and cannot fail.
            let pid = unsafe { GetCurrentProcessId() };
            let mut entry = THREADENTRY32 {
                dwSize: u32::try_from(size_of::<THREADENTRY32>()).unwrap_or(0),
                ..Default::default()
            };
            // SAFETY: a live snapshot handle and a pointer to a live local whose
            // dwSize is set as the API requires.
            let mut more = unsafe { Thread32First(snapshot, &raw mut entry) } != 0;
            let mut threads = 0u64;
            while more {
                if entry.th32OwnerProcessID == pid {
                    threads += 1;
                }
                entry.dwSize = u32::try_from(size_of::<THREADENTRY32>()).unwrap_or(0);
                // SAFETY: same handle and local as above; the loop ends when the
                // enumeration does.
                more = unsafe { Thread32Next(snapshot, &raw mut entry) } != 0;
            }
            // SAFETY: the handle came from CreateToolhelp32Snapshot, is still
            // valid, and is not used after this call.
            unsafe { CloseHandle(snapshot) };
            if threads == 0 {
                // The calling thread is always in its own process's snapshot, so
                // zero means the enumeration failed rather than that the process
                // has no threads.
                return Measured::Unavailable("thread enumeration returned no own threads");
            }
            Measured::Value(threads)
        }

        fn cpu_time_ns(&self) -> Measured<u64> {
            let mut created = FILETIME::default();
            let mut exited = FILETIME::default();
            let mut kernel = FILETIME::default();
            let mut user = FILETIME::default();
            // SAFETY: pseudo-handle plus four pointers to live locals.
            let ok = unsafe {
                GetProcessTimes(
                    GetCurrentProcess(),
                    &raw mut created,
                    &raw mut exited,
                    &raw mut kernel,
                    &raw mut user,
                )
            };
            if ok == 0 {
                return Measured::Unavailable("GetProcessTimes failed");
            }
            Measured::Value(filetime_ns(kernel).saturating_add(filetime_ns(user)))
        }

        fn logical_cpus(&self) -> Measured<u32> {
            match std::thread::available_parallelism() {
                Ok(count) => Measured::Value(u32::try_from(count.get()).unwrap_or(u32::MAX)),
                Err(_) => Measured::Unavailable("available_parallelism failed"),
            }
        }
    }
}

#[cfg(not(windows))]
mod other_probe {
    use super::{Measured, OsProbe, ProcessMemory, ProcessProbe};

    /// The trading host is Windows (`ARCHITECTURE.md` §2-b). Elsewhere the
    /// process axes are stated as unavailable rather than guessed, so the crate
    /// builds and the gap is visible in the report.
    const GAP: &str = "process memory probe is implemented for Windows only";

    impl ProcessProbe for OsProbe {
        fn memory(&self) -> Measured<ProcessMemory> {
            Measured::Unavailable(GAP)
        }
        fn open_handles(&self) -> Measured<u64> {
            Measured::Unavailable(GAP)
        }
        fn threads(&self) -> Measured<u64> {
            Measured::Unavailable(GAP)
        }
        fn cpu_time_ns(&self) -> Measured<u64> {
            Measured::Unavailable(GAP)
        }
        fn logical_cpus(&self) -> Measured<u32> {
            match std::thread::available_parallelism() {
                Ok(count) => Measured::Value(u32::try_from(count.get()).unwrap_or(u32::MAX)),
                Err(_) => Measured::Unavailable("available_parallelism failed"),
            }
        }
    }
}

/// The axes nothing in this process produces yet, with the incident id suffix
/// each reports itself under.
///
/// The first six are [`ResourceGauges`] fields that are structurally zero. The
/// last is `ARCHITECTURE.md` §2-b's THROUGHPUT workload: it has no gauge at
/// all, and it is on this list so that every run carries the evidence that it
/// was **not observed** — the alternative being that a reader assumes the host
/// loop's percentiles stood in for it, which is exactly what they must never
/// do. POSITION and REACTION are not here: they have a producer
/// ([`Sampler::note_position`], [`Sampler::note_reaction`]) and every sample
/// says for itself whether anything was timed.
const UNWIRED_AXES: [&str; 7] = [
    "arrow_bytes",
    "cache_bytes",
    "parquet_bytes",
    "provider_requests",
    "websocket_subscriptions",
    "orphan_count",
    "universe_scan_latency",
];

/// The OPS-15 collector: one per process, driven by the executable's tick.
pub struct Sampler {
    state_dir: PathBuf,
    run_id: String,
    release_identity: String,
    host_fingerprint: String,
    boot_id: String,
    interval_ns: u64,
    sequence: u64,
    last_sample_mono_ns: Option<i64>,
    /// Host service-loop steps: a sliding window, never emptied.
    host_step: LatencyRing,
    /// §2-b POSITION latencies of the current interval.
    position: LatencyHistogram,
    /// §2-b REACTION latencies of the current interval.
    reaction: LatencyHistogram,
    counters: SoakCounters,
    cpu: Option<(u64, i64)>,
    execution_connected: bool,
    reported_gaps: BTreeSet<String>,
    memory_available: bool,
    probe: Box<dyn ProcessProbe + Send>,
}

impl Sampler {
    /// A collector for one run, reading the real process.
    ///
    /// `state_dir` is where `*.sqlite-wal` lives and where
    /// [`Sampler::publish`] writes; `interval_ns` is the `IMP-90` §11 sampling
    /// period ("매 1~5분"). The first [`Sampler::observe`] always produces a
    /// sample; every later one waits out the interval.
    ///
    /// # Errors
    ///
    /// [`HostError::Contract`] for a blank identity axis or a zero interval. A
    /// sample with a blank `run_id` cannot be reduced, and an interval of zero
    /// would make every tick a sample.
    pub fn new(
        state_dir: &Path,
        run_id: &str,
        release_identity: &str,
        host_fingerprint: &str,
        boot_id: &str,
        interval_ns: u64,
    ) -> Result<Sampler> {
        Sampler::with_probe(
            state_dir,
            run_id,
            release_identity,
            host_fingerprint,
            boot_id,
            interval_ns,
            Box::new(OsProbe),
        )
    }

    /// [`Sampler::new`] with an injected probe, for exercising a failed reading.
    ///
    /// # Errors
    ///
    /// As [`Sampler::new`].
    pub fn with_probe(
        state_dir: &Path,
        run_id: &str,
        release_identity: &str,
        host_fingerprint: &str,
        boot_id: &str,
        interval_ns: u64,
        probe: Box<dyn ProcessProbe + Send>,
    ) -> Result<Sampler> {
        if run_id.trim().is_empty()
            || release_identity.trim().is_empty()
            || host_fingerprint.trim().is_empty()
            || boot_id.trim().is_empty()
            || interval_ns == 0
        {
            return Err(HostError::Contract(
                "sampler needs a run, release, host, boot and a non-zero interval",
            ));
        }
        let host_step = LatencyRing::new(LATENCY_WINDOW)
            .map_err(|_| HostError::Contract("latency ring needs a non-zero capacity"))?;
        Ok(Sampler {
            state_dir: state_dir.to_path_buf(),
            run_id: run_id.to_string(),
            release_identity: release_identity.to_string(),
            host_fingerprint: host_fingerprint.to_string(),
            boot_id: boot_id.to_string(),
            interval_ns,
            sequence: 0,
            last_sample_mono_ns: None,
            host_step,
            position: LatencyHistogram::EMPTY,
            reaction: LatencyHistogram::EMPTY,
            counters: SoakCounters::default(),
            cpu: None,
            execution_connected: false,
            reported_gaps: BTreeSet::new(),
            memory_available: true,
            probe,
        })
    }

    /// The run this collector is sampling.
    pub fn run_id(&self) -> &str {
        &self.run_id
    }

    /// The sampling period, nanoseconds.
    pub const fn interval_ns(&self) -> u64 {
        self.interval_ns
    }

    /// How many samples this collector has produced in this process.
    pub const fn sequence(&self) -> u64 {
        self.sequence
    }

    /// The metrics this collector actually produces.
    ///
    /// Hand this to [`stock_runtime::sla::evaluate`]: everything outside it
    /// reports `NOT_MEASURED` with `NO_PRODUCER` instead of passing on a zero
    /// nobody wrote. `WAL_BYTES` is in it because the reading exists; a sample
    /// whose WAL could not be read carries no reading, and the window it is in
    /// reports `GAUGE_UNAVAILABLE` rather than a zero.
    ///
    /// No run-wide counter is in the set. Nothing in this process counts
    /// `restarts`: every process boot is its own sample series (`session:boot`,
    /// `local.rs`), so a restart ends one series and begins the next instead of
    /// incrementing a counter inside either, and the supervisor's own restart
    /// count is not wired here. The deadline, duplicate-order and
    /// reconcile-divergence counters have entry points below but no caller yet.
    /// Each reads zero because nobody counted, and a zero nobody counted must
    /// not pass a zero budget.
    ///
    /// POSITION and REACTION are in the set because this collector has their
    /// producer — [`Sampler::note_position`] and [`Sampler::note_reaction`] —
    /// and every sample states how many observations its interval had. A window
    /// nobody timed them in therefore reports `NOT_MEASURED` with
    /// `NO_OBSERVATIONS`, never a pass. `UNIVERSE_SCAN_LATENCY_NS` is not in the
    /// set and cannot be: [`SoakSample`] has no series for it. The host loop's
    /// own percentiles are `HOST_STEP_*`, on `SlaAxis::Host`, and are never
    /// offered as a substitute for any of the three.
    pub fn measured(&self) -> MeasuredMetrics {
        let mut measured = MeasuredMetrics::none()
            .with(SlaMetric::PositionIntentP95Ns)
            .with(SlaMetric::PositionIntentP99Ns)
            .with(SlaMetric::ReactionP95Ns)
            .with(SlaMetric::ReactionP99Ns)
            .with(SlaMetric::HostStepP95Ns)
            .with(SlaMetric::HostStepP99Ns)
            .with(SlaMetric::QueueDepth)
            .with(SlaMetric::WalBytes);
        if self.memory_available {
            measured = measured
                .with(SlaMetric::RssBytes)
                .with(SlaMetric::PrivateCommitBytes)
                .with(SlaMetric::RssSlopeBytesPerHour)
                .with(SlaMetric::PrivateCommitSlopeBytesPerHour)
                .with(SlaMetric::Rss24hDriftBytes)
                .with(SlaMetric::PrivateCommit24hDriftBytes);
        }
        measured
    }

    /// Times one §2-b POSITION event: a position change reaching its intent.
    ///
    /// `elapsed_ns` is the difference of two **engine monotonic** instants — the
    /// change arriving and the intent leaving. A wall-clock difference is not a
    /// duration: it jumps with every clock correction (`IMP-90` §8), and the
    /// wall clock is evidence beside a sample, never the number in it.
    ///
    /// The observation lands in the current interval's histogram; the next
    /// sample publishes it and starts the interval over. However many arrive,
    /// every one is counted.
    pub fn note_position(&mut self, elapsed_ns: u64) {
        self.position.record(elapsed_ns);
    }

    /// Times one §2-b REACTION event: a market change reaching the candidate
    /// re-evaluation it triggers. The clock rule of [`Sampler::note_position`]
    /// applies unchanged.
    pub fn note_reaction(&mut self, elapsed_ns: u64) {
        self.reaction.record(elapsed_ns);
    }

    /// Records that a position-management deadline was missed.
    ///
    /// The four counters below have no caller in this slice; they exist so the
    /// producer that lands next has somewhere to report to, and until then
    /// [`Sampler::measured`] keeps their metrics out of the comparison.
    pub fn note_pm_deadline_miss(&mut self) {
        self.counters.pm_deadline_misses = self.counters.pm_deadline_misses.saturating_add(1);
    }

    /// Records that an execution deadline was missed.
    pub fn note_execution_deadline_miss(&mut self) {
        self.counters.execution_deadline_misses =
            self.counters.execution_deadline_misses.saturating_add(1);
    }

    /// Records a repeated logical order.
    pub fn note_duplicate_order(&mut self) {
        self.counters.duplicate_orders = self.counters.duplicate_orders.saturating_add(1);
    }

    /// Records an unexplained reconciliation divergence.
    pub fn note_reconcile_divergence(&mut self) {
        self.counters.reconcile_divergences = self.counters.reconcile_divergences.saturating_add(1);
    }

    /// The run-wide counters as they stand.
    pub const fn counters(&self) -> &SoakCounters {
        &self.counters
    }

    /// Observes one tick, and produces a sample once per interval.
    ///
    /// Every call feeds `tick_elapsed_ns` into the host step ring, so the
    /// percentiles cover every tick rather than only the sampled ones. A sample
    /// also closes the two §2-b workload histograms: its `semantic` field is the
    /// interval since the previous sample, and the next interval starts empty.
    /// The returned sample is the caller's to persist and reduce; nothing is
    /// written here.
    pub fn observe(
        &mut self,
        now: Time,
        snapshot: &Snapshot,
        tick_elapsed_ns: u64,
    ) -> Option<SoakSample> {
        self.host_step.note(tick_elapsed_ns);
        // A connection that comes back after going away is a reconnect.
        if snapshot.execution_connected && !self.execution_connected {
            self.counters.reconnects = self.counters.reconnects.saturating_add(1);
        }
        self.execution_connected = snapshot.execution_connected;

        if let Some(previous) = self.last_sample_mono_ns {
            let elapsed = now.monotonic_ns.checked_sub(previous)?;
            if u64::try_from(elapsed).unwrap_or(0) < self.interval_ns {
                return None;
            }
        }
        // Monotonic time that does not advance would make the window
        // uninterpretable; a sample is skipped rather than backdated.
        if now.monotonic_ns < 0 || now.unix_ns < 0 {
            return None;
        }
        // The ring was fed at the top of this call, so it holds this tick at
        // least; an empty ring would be no sample, never a zero percentile.
        let (p95, p99) = self.host_step.quantiles()?;
        let mut incidents = Vec::new();
        let memory = self.probe.memory();
        self.memory_available = memory.gap().is_none();
        let handles = self.probe.open_handles();
        let threads = self.probe.threads();
        let cpu_ppm = self.cpu_ppm(now.monotonic_ns);
        let wal = self.wal_bytes();

        let mut gap = |axis: &str, reason: &str, incidents: &mut Vec<SoakIncident>| {
            let key = format!("{axis}:{reason}");
            if !self.reported_gaps.insert(key) {
                return;
            }
            incidents.push(SoakIncident {
                id: format!("{}:gap:{}:{}", self.run_id, axis, self.sequence),
                at_monotonic_ns: u64::try_from(now.monotonic_ns).unwrap_or(0),
                // An unmeasured axis is an explained operational gap, so it does
                // not reset the soak clock. It is still on the record, and the
                // metric it belongs to reports NOT_MEASURED.
                kind: SoakIncidentKind::ExplainedOperational,
                evidence_refs: vec![format!("sampler:{axis}:{reason}")],
            });
        };
        for (axis, reading) in [
            ("process_memory", memory.gap()),
            ("open_handles", handles.gap()),
            ("threads_and_tasks", threads.gap()),
            ("cpu_ppm", cpu_ppm.gap()),
            ("wal_bytes", wal.gap()),
        ] {
            if let Some(reason) = reading {
                gap(axis, reason, &mut incidents);
            }
        }
        for axis in UNWIRED_AXES {
            gap(axis, "no producer in this process", &mut incidents);
        }

        let semantic = SemanticLatencies {
            position: std::mem::take(&mut self.position),
            reaction: std::mem::take(&mut self.reaction),
        };
        let sample = SoakSample {
            origin: SampleOrigin::RecordedHost,
            run_id: self.run_id.clone(),
            release_identity: self.release_identity.clone(),
            host_fingerprint: self.host_fingerprint.clone(),
            boot_id: self.boot_id.clone(),
            sequence: self.sequence,
            monotonic_ns: u64::try_from(now.monotonic_ns).unwrap_or(0),
            wall_time_ns: now.unix_ns,
            // The host's own OPS-17 verdict, not a sign test: `unix_ns > 0`
            // called a badly skewed positive clock healthy. `Snapshot::clock`
            // conjoins two axes — the wall reading against the monotonic
            // projection of the lease anchor, and the offset an authoritative
            // time source measured — and it is the same fact that blocks new
            // risk. An unmeasured or stale external source records as unhealthy
            // here, which is what makes a stably wrong machine visible in the
            // soak evidence instead of certifying itself.
            clock_healthy: snapshot.clock.healthy,
            rss_bytes: memory.value().map_or(0, |m| m.rss_bytes),
            private_commit_bytes: memory.value().map_or(0, |m| m.private_commit_bytes),
            gauges: ResourceGauges {
                cpu_ppm: cpu_ppm.value().unwrap_or(0),
                queue_depth: queue_depth(snapshot),
                arrow_bytes: 0,
                cache_bytes: 0,
                open_handles: handles.value().unwrap_or(0),
                threads_and_tasks: threads.value().unwrap_or(0),
                provider_requests: 0,
                websocket_subscriptions: 0,
                wal_bytes: wal.value(),
                parquet_bytes: 0,
                // The `ResourceGauges` field names predate the axis split; what
                // the ring holds is the host service-loop step, which is what
                // `SlaMetric::HostStepP95Ns`/`HostStepP99Ns` compare.
                decision_p95_ns: p95,
                decision_p99_ns: p99,
            },
            semantic,
            counters: self.counters.clone(),
            orphan_count: 0,
            incidents,
            evidence_refs: vec![format!("soak-sample:{}:{}", self.run_id, self.sequence)],
        };
        self.sequence += 1;
        self.last_sample_mono_ns = Some(now.monotonic_ns);
        Some(sample)
    }

    /// Writes `<state-dir>/health/sla.json` atomically.
    ///
    /// The temporary file is created in the destination directory so the rename
    /// stays on one volume, and the rename replaces the previous report in one
    /// step: a reader either sees the old report or the new one.
    ///
    /// # Errors
    ///
    /// [`HostError::Io`] when the directory cannot be created or the file
    /// cannot be written or renamed; [`HostError::Json`] when the report cannot
    /// be serialized.
    pub fn publish(&self, state_dir: &Path, report: &SlaReport) -> Result<PathBuf> {
        let directory = state_dir.join(HEALTH_DIR);
        std::fs::create_dir_all(&directory)?;
        let destination = directory.join(SLA_FILE);
        let temporary = directory.join(format!("{SLA_FILE}.{}.tmp", std::process::id()));
        std::fs::write(&temporary, serde_json::to_vec(report)?)?;
        // std::fs::rename replaces an existing file on every platform this
        // crate builds for, which is exactly the publish semantics wanted.
        std::fs::rename(&temporary, &destination)?;
        Ok(destination)
    }

    /// CPU share since the previous reading, in parts per million of all
    /// logical processors.
    ///
    /// The first call has no previous reading and reports that rather than a
    /// zero: a share needs two instants.
    fn cpu_ppm(&mut self, now_mono_ns: i64) -> Measured<u32> {
        let cpus = match self.probe.logical_cpus() {
            Measured::Value(cpus) if cpus > 0 => u64::from(cpus),
            Measured::Value(_) => return Measured::Unavailable("no logical processors reported"),
            Measured::Unavailable(reason) => return Measured::Unavailable(reason),
        };
        let cpu_time_ns = match self.probe.cpu_time_ns() {
            Measured::Value(value) => value,
            Measured::Unavailable(reason) => return Measured::Unavailable(reason),
        };
        let previous = self.cpu.replace((cpu_time_ns, now_mono_ns));
        let Some((previous_cpu_ns, previous_mono_ns)) = previous else {
            return Measured::Unavailable("first reading has no interval to divide by");
        };
        let wall = now_mono_ns.saturating_sub(previous_mono_ns);
        let Ok(wall) = u64::try_from(wall) else {
            return Measured::Unavailable("monotonic clock went backwards");
        };
        if wall == 0 {
            return Measured::Unavailable("zero-length interval");
        }
        let used = cpu_time_ns.saturating_sub(previous_cpu_ns);
        let ppm = used.saturating_mul(1_000_000) / wall / cpus;
        Measured::Value(u32::try_from(ppm.min(1_000_000)).unwrap_or(1_000_000))
    }

    /// Bytes currently in every `*.sqlite-wal` beside the state databases.
    ///
    /// A missing WAL is a real zero — SQLite removes it on a clean checkpoint —
    /// but a state directory that cannot be read is a gap, not a zero.
    fn wal_bytes(&self) -> Measured<u64> {
        let Ok(entries) = std::fs::read_dir(&self.state_dir) else {
            return Measured::Unavailable("state directory could not be read");
        };
        let mut total = 0u64;
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            if !name.ends_with(".sqlite-wal") {
                continue;
            }
            match entry.metadata() {
                Ok(metadata) => total = total.saturating_add(metadata.len()),
                Err(_) => return Measured::Unavailable("a WAL file could not be measured"),
            }
        }
        Measured::Value(total)
    }
}

/// Pending engine work at the sampling instant.
///
/// Everything the host knows it still owes: broker-side orders, capital it has
/// reserved and frames the peer has not acknowledged. Coalesced into one number
/// because `IMP-90` §11's axis is "queue depth"; the constituents stay readable
/// in the health snapshot beside it.
fn queue_depth(snapshot: &Snapshot) -> u64 {
    u64::from(snapshot.pending.pending_orders)
        .saturating_add(u64::from(snapshot.pending.capital_reservations))
        .saturating_add(snapshot.unacked_frames)
}

/// Raises durable alerts for failing SLA verdicts, under the kernel's
/// `IN-0038` policy.
///
/// `stock_runtime::alert::AlertLedger` gives one row per root-cause fingerprint
/// with an accumulating `count` and no delete, and
/// `stock_runtime::alert::AlertPolicy` decides what is *delivered* about each
/// sighting — cooldown, escalation step and storm budget. This type owns
/// neither: it turns a failing `SlaVerdict` into a fingerprint and an evidence
/// reference, hands it to the kernel and hands the touched rows back for the
/// caller to persist.
///
/// A sighting is an **edge**, not a sample. The report is a 24-hour window, and
/// a verdict stays FAIL for as long as the window remembers the breach: one
/// duplicate order keeps `DUPLICATE_ORDERS` failing all day. Raising every
/// sample would turn that single event into a sighting a minute — re-delivered
/// every cooldown and escalated to `PAGING` within the hour as if it were a
/// cause that would not clear. So a verdict is raised when it **becomes** FAIL,
/// and afterwards only while its latest interval itself breaks the budget
/// ([`stock_runtime::sla::SlaVerdict::latest_breach`]): a level still over, a
/// count that rose again, an interval whose own latency is over. The window's
/// lasting FAIL is the health file's to show, not the alert's to repeat.
///
/// There is no sink. `plan/OPS.md` OPS-17 is explicit that Telegram is a sink
/// and that a delivery failure may not delete the row, so this type produces
/// the rows and the executable delivers them afterwards.
#[derive(Default)]
pub struct SlaAlerter {
    ledger: AlertLedger,
    deliveries: Vec<RaiseOutcome>,
    /// Each metric's status in the previous report, for telling a verdict that
    /// became FAIL from one that stayed FAIL. A restart starts it empty, as it
    /// starts the sample window empty.
    previous: BTreeMap<SlaMetric, SlaStatus>,
}

impl SlaAlerter {
    /// An alerter under the kernel's default delivery policy — `AlertPolicy`'s
    /// `v2`: ten-minute cooldown and storm windows, a 30-minute escalation step,
    /// ten new causes per window.
    ///
    /// The cooldown is the policy's, not the sampling interval's: the SLA is
    /// evaluated every sample, and a breach still happening at every one of
    /// them is counted at every one but delivered at most once per cooldown.
    pub fn new() -> SlaAlerter {
        SlaAlerter::default()
    }

    /// An alerter under an explicit policy.
    pub fn with_policy(policy: AlertPolicy) -> SlaAlerter {
        SlaAlerter {
            ledger: AlertLedger::with_policy(policy),
            ..SlaAlerter::default()
        }
    }

    /// The delivery policy this alerter applies.
    pub const fn policy(&self) -> &AlertPolicy {
        self.ledger.policy()
    }

    /// The root-cause fingerprint of one failing verdict.
    ///
    /// Axis and metric, and nothing else: a cause that keeps failing is one row
    /// however many samples observe it, and two different metrics never collide
    /// on one row.
    pub fn fingerprint(verdict: &SlaVerdict) -> String {
        format!("sla.{}.{}", verdict.axis.code(), verdict.metric.code())
    }

    /// Raises every verdict that became FAIL, and every FAIL whose latest
    /// interval itself breaks its budget.
    ///
    /// Severity is `CRITICAL`: a breached SLA budget on the trading host is a
    /// live correctness concern (`IN-0038`'s "trading correctness or safety is
    /// affected now"), and `PAGING` is reserved for the operator-waking classes
    /// this module cannot judge — the policy still escalates *into* it when a
    /// breach keeps recurring.
    ///
    /// The evidence names the metric and its budget, plus the observed value
    /// when that value moves only when something happens (a level's peak, a
    /// count). A window statistic — a slope, a drift, a latency quantile —
    /// changes at nearly every sample and stays out, and so does the sample
    /// reference of a recurrence: the row's `count` and `last_seen_ns` already
    /// say it recurred, and a reference per sample would grow the row without
    /// bound for as long as the breach lasts.
    ///
    /// Returns every row the call touched, for the caller to persist **before**
    /// attempting any delivery: the verdict's own row, whose count moved even
    /// when the policy suppressed the message, and the storm summary row when a
    /// delivery collapsed into it. What should actually be sent is
    /// [`SlaAlerter::deliveries`].
    ///
    /// # Errors
    ///
    /// [`HostError::Lifecycle`] when a fingerprint, evidence reference or
    /// instant is refused by the kernel.
    pub fn raise(&mut self, report: &SlaReport, now_ns: i64) -> Result<Vec<AlertRecord>> {
        let mut raised = Vec::new();
        self.deliveries.clear();
        for verdict in &report.verdicts {
            let was = self.previous.insert(verdict.metric, verdict.status);
            if verdict.status != SlaStatus::Fail {
                continue;
            }
            let became_fail = was != Some(SlaStatus::Fail);
            if !became_fail && !verdict.latest_breach {
                continue;
            }
            let fingerprint = SlaAlerter::fingerprint(verdict);
            let budget = verdict.budget.unwrap_or_default();
            let named = match verdict.observed {
                Some(observed) if !verdict.metric.is_window_statistic() => format!(
                    "sla:{}:observed={observed}:budget={budget}",
                    verdict.metric.code()
                ),
                _ => format!("sla:{}:budget={budget}", verdict.metric.code()),
            };
            let mut evidence = vec![EvidenceRef::new(named)?];
            if became_fail && let Some(reference) = &verdict.evidence_ref {
                evidence.push(EvidenceRef::new(reference.clone())?);
            }
            let outcome: RaiseOutcome = self.ledger.raise(
                &Fingerprint::new(fingerprint)?,
                Severity::Critical,
                &evidence,
                now_ns,
            )?;
            if let Some(record) = self.ledger.get(&outcome.alert_id) {
                raised.push(record.clone());
            }
            if let Delivery::Storm {
                summary_alert_id, ..
            } = &outcome.delivery
                && let Some(summary) = self.ledger.get(summary_alert_id)
            {
                let summary = summary.clone();
                if !raised.contains(&summary) {
                    raised.push(summary);
                }
            }
            self.deliveries.push(outcome);
        }
        Ok(raised)
    }

    /// What the policy says should be sent about the most recent
    /// [`SlaAlerter::raise`], in the order the verdicts were read.
    ///
    /// The sink that reads it is not in this slice (`IN-0038`: "Telegram 은
    /// sink"), and the split is the point: the rows are already durable by the
    /// time anyone looks at this.
    pub fn deliveries(&self) -> &[RaiseOutcome] {
        &self.deliveries
    }

    /// Restores rows read back from `alerts` exactly as they were stored, so a
    /// restart continues the operator's evidence instead of re-deriving it.
    ///
    /// Each row is handed to [`AlertLedger::admit`], which takes the stored
    /// state, incident binding, severity, count, first/last sighting and
    /// evidence as they are. Replaying `count` sightings through
    /// `AlertLedger::raise` — what this used to do — manufactured sightings and
    /// lost exactly the axes an operator acts on: every row came back `OPEN`
    /// with no incident, and a single-sighting row took the last instant as its
    /// first.
    ///
    /// The cooldown, escalation and storm state come back with the rows,
    /// because `AlertPolicy` derives all three from `first_seen_ns`,
    /// `last_seen_ns` and the set of rows itself: a cause that is still failing
    /// is not re-delivered the moment the process comes back, and one that has
    /// been failing for an hour comes back at the step it had reached.
    ///
    /// # Errors
    ///
    /// [`HostError::Lifecycle`] when a row cannot be re-admitted by the kernel —
    /// a duplicate row in the read-back set, or one that contradicts itself.
    pub fn restore(&mut self, records: &[AlertRecord]) -> Result<()> {
        for record in records {
            self.ledger.admit(record.clone())?;
        }
        Ok(())
    }

    /// The rows this alerter holds, in id order.
    pub fn records(&self) -> impl Iterator<Item = &AlertRecord> {
        self.ledger.records()
    }
}

/// The SQL behind the observability tables.
///
/// Free functions over a `rusqlite` handle rather than methods on a connection
/// wrapper, so the runtime's single writer
/// (`crate::service::durable::DurableExecution`) drives them inside its own
/// `write_transaction` and no second writer is ever opened on
/// `runtime.sqlite`. The schema is
/// `stock_domain::sqlite::OBSERVABILITY_DDL`.
pub mod store {
    use super::{
        AlertRecord, Connection, DomainError, OptionalExtension, SoakSample, Transaction, params,
    };
    use stock_runtime::alert::AlertRecordWire;
    use stock_runtime::soak::SampleOrigin;

    fn invalid(error: impl std::fmt::Display) -> DomainError {
        DomainError::InvalidField {
            field: "host observability persistence".into(),
            reason: error.to_string(),
        }
    }

    const ORIGIN_RECORDED: &str = "RecordedHost";
    const ORIGIN_FIXTURE: &str = "OfflineFixture";

    const fn origin_code(origin: SampleOrigin) -> &'static str {
        match origin {
            SampleOrigin::RecordedHost => ORIGIN_RECORDED,
            SampleOrigin::OfflineFixture => ORIGIN_FIXTURE,
        }
    }

    /// Appends one measurement row.
    ///
    /// # Errors
    ///
    /// [`DomainError`] when the sample cannot be serialized, when its wall time
    /// or monotonic time is negative, or when `(run_id, sequence)` already
    /// exists — a second sample under one sequence number is a collector fault,
    /// not something to overwrite.
    pub fn record_sample(tx: &Transaction<'_>, sample: &SoakSample) -> Result<(), DomainError> {
        if sample.wall_time_ns < 0 {
            return Err(invalid("sample wall time precedes the epoch"));
        }
        let monotonic = i64::try_from(sample.monotonic_ns)
            .map_err(|_| invalid("sample monotonic time does not fit a SQLite integer"))?;
        let sequence = i64::try_from(sample.sequence)
            .map_err(|_| invalid("sample sequence does not fit a SQLite integer"))?;
        let json = serde_json::to_string(sample).map_err(invalid)?;
        tx.execute(
            "INSERT INTO soak_samples \
             (run_id, sequence, wall_time_ns, monotonic_ns, origin, release_identity, boot_id, sample_json) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                sample.run_id,
                sequence,
                sample.wall_time_ns,
                monotonic,
                origin_code(sample.origin),
                sample.release_identity,
                sample.boot_id,
                json
            ],
        )?;
        Ok(())
    }

    /// Every sample of `run_id` at or after `from_ns` wall time, in sequence
    /// order — the order a window has to be in to be reduced.
    ///
    /// # Errors
    ///
    /// [`DomainError`] when a stored row cannot be parsed back into a sample,
    /// which is state corruption rather than an empty result.
    pub fn samples_since(
        conn: &Connection,
        run_id: &str,
        from_ns: i64,
    ) -> Result<Vec<SoakSample>, DomainError> {
        let mut statement = conn.prepare(
            "SELECT sample_json FROM soak_samples \
             WHERE run_id = ?1 AND wall_time_ns >= ?2 ORDER BY sequence",
        )?;
        let rows = statement.query_map(params![run_id, from_ns], |row| row.get::<_, String>(0))?;
        let mut samples = Vec::new();
        for row in rows {
            samples.push(serde_json::from_str(&row?).map_err(invalid)?);
        }
        Ok(samples)
    }

    /// The highest-sequence sample of `run_id`, or `None` for a run with none.
    ///
    /// Nothing in the runtime reads it today: every process boot is its own
    /// sample series (`local.rs`), so no sequence is resumed from the store.
    ///
    /// # Errors
    ///
    /// As [`samples_since`].
    pub fn latest_sample(
        conn: &Connection,
        run_id: &str,
    ) -> Result<Option<SoakSample>, DomainError> {
        let json: Option<String> = conn
            .query_row(
                "SELECT sample_json FROM soak_samples WHERE run_id = ?1 \
                 ORDER BY sequence DESC LIMIT 1",
                params![run_id],
                |row| row.get(0),
            )
            .optional()?;
        json.map(|json| serde_json::from_str(&json).map_err(invalid))
            .transpose()
    }

    /// Deletes samples older than `before_ns` wall time and reports how many.
    ///
    /// The retention path, and the only path that deletes: the table's trigger
    /// refuses `UPDATE`, so a pruned series can never be a rewritten one.
    ///
    /// # Errors
    ///
    /// [`DomainError`] from SQLite.
    pub fn prune_before(tx: &Transaction<'_>, before_ns: i64) -> Result<usize, DomainError> {
        Ok(tx.execute(
            "DELETE FROM soak_samples WHERE wall_time_ns < ?1",
            params![before_ns],
        )?)
    }

    /// Writes one alert row, or advances the one that already carries this
    /// fingerprint.
    ///
    /// `ON CONFLICT` rather than delete-and-insert: the row's identity and
    /// `first_seen_ns` survive, `count` and `last_seen_ns` move forward, and the
    /// table's trigger refuses any rewrite that would lose either. A storm of
    /// one cause is one row.
    ///
    /// # Errors
    ///
    /// [`DomainError`] when the record cannot be serialized or when SQLite
    /// refuses the write — including the trigger refusing a backwards count.
    pub fn record_alert(tx: &Transaction<'_>, record: &AlertRecord) -> Result<(), DomainError> {
        let wire = AlertRecordWire::from(record.clone());
        let evidence = serde_json::to_string(&wire.evidence_refs).map_err(invalid)?;
        let count = i64::try_from(wire.count)
            .map_err(|_| invalid("alert count does not fit a SQLite integer"))?;
        tx.execute(
            "INSERT INTO alerts \
             (alert_id, fingerprint, severity, incident_id, first_seen_ns, last_seen_ns, \
              count, state, evidence_json) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9) \
             ON CONFLICT(alert_id) DO UPDATE SET \
               severity = excluded.severity, \
               incident_id = excluded.incident_id, \
               last_seen_ns = excluded.last_seen_ns, \
               count = excluded.count, \
               state = excluded.state, \
               evidence_json = excluded.evidence_json",
            params![
                wire.alert_id,
                wire.fingerprint,
                wire.severity.code(),
                wire.incident_id,
                wire.first_seen_ns,
                wire.last_seen_ns,
                count,
                wire.state.code(),
                evidence
            ],
        )?;
        Ok(())
    }

    /// Every alert row, in id order.
    ///
    /// # Errors
    ///
    /// [`DomainError`] when a stored row is not one the kernel will re-admit.
    pub fn alerts(conn: &Connection) -> Result<Vec<AlertRecord>, DomainError> {
        let mut statement = conn.prepare(
            "SELECT alert_id, fingerprint, severity, incident_id, first_seen_ns, \
                    last_seen_ns, count, state, evidence_json \
             FROM alerts ORDER BY alert_id",
        )?;
        let rows = statement.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, Option<String>>(3)?,
                row.get::<_, i64>(4)?,
                row.get::<_, i64>(5)?,
                row.get::<_, i64>(6)?,
                row.get::<_, String>(7)?,
                row.get::<_, String>(8)?,
            ))
        })?;
        let mut records = Vec::new();
        for row in rows {
            let (alert_id, fingerprint, severity, incident_id, first, last, count, state, evidence) =
                row?;
            let wire = AlertRecordWire {
                alert_id,
                fingerprint,
                severity: stock_runtime::alert::Severity::from_code(&severity).map_err(invalid)?,
                incident_id,
                first_seen_ns: first,
                last_seen_ns: last,
                count: u64::try_from(count).map_err(|_| invalid("negative alert count"))?,
                state: stock_runtime::alert::AlertState::from_code(&state).map_err(invalid)?,
                evidence_refs: serde_json::from_str(&evidence).map_err(invalid)?,
            };
            records.push(AlertRecord::try_from(wire).map_err(invalid)?);
        }
        Ok(records)
    }
}

/// How many failing verdicts a report carries, for a caller deciding whether to
/// bother opening a write transaction.
pub fn failing_verdicts(report: &SlaReport) -> usize {
    report
        .verdicts
        .iter()
        .filter(|verdict| verdict.status == SlaStatus::Fail)
        .count()
}
