//! The OPS-15 producer against the real operating system and a real
//! `runtime.sqlite`.
//!
//! Nothing here is `#[ignore]`d and nothing asserts "it did not crash": the
//! process axes are read from this test process, the WAL size is compared with
//! the file on disk, and the persistence round trip goes through the same SQL
//! the runtime writer executes.
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use stock_domain::error::DomainError;
use stock_domain::sqlite::{self, WriterConnection, WriterId};
use stock_host::observability::{
    HEALTH_DIR, LATENCY_WINDOW, Measured, OsProbe, ProcessMemory, ProcessProbe,
    SAMPLE_RETENTION_NS, SLA_FILE, Sampler, SlaAlerter, paper_manual_intervention, store,
};
use stock_host::service::{ClockHealth, ClockSyncStatus, ExternalClock, Snapshot, Time};
use stock_runtime::alert::{
    AlertPolicy, AlertState, COOLDOWN_NS_V2, Delivery, DeliveryReason, EvidenceRef, Severity,
    SuppressionReason,
};
use stock_runtime::lifecycle::{PendingWork, ServiceKind, ServiceState};
use stock_runtime::sla::{
    MeasuredMetrics, SlaAxis, SlaBudget, SlaGap, SlaMetric, SlaReport, SlaStatus, SlaVerdict,
    evaluate,
};
use stock_runtime::soak::{
    LatencyHistogram, ResourceGauges, SampleOrigin, SemanticLatencies, SoakCounters,
    SoakIncidentKind, SoakSample,
};

const MINUTE_NS: u64 = 60_000_000_000;
const MIB: u64 = 1_048_576;
const IDENTITY: &str = "1234567890abcdef1234567890abcdef1234567890abcdef1234567890abcdef";

/// A temporary state directory, removed on drop.
struct Scratch(PathBuf);

impl Scratch {
    fn new(tag: &str) -> Scratch {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock after epoch")
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "stock-host-observability-{tag}-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&path).expect("scratch directory");
        Scratch(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }

    /// The single runtime writer on this directory's `runtime.sqlite`, at the
    /// generation that carries the observability tables.
    fn runtime_writer(&self) -> WriterConnection {
        sqlite::open_with_wal(
            &self.0.join("runtime.sqlite"),
            WriterId::StockRuntime,
            sqlite::RUNTIME_DDL,
            sqlite::RUNTIME_SCHEMA_VERSION,
            sqlite::durability_for(WriterId::StockRuntime),
        )
        .expect("a fresh runtime.sqlite opens at the current generation")
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// One second of tolerated wall/monotonic divergence and an authoritative time
/// source that agrees, healthy or not.
fn clock(healthy: bool) -> ClockHealth {
    ClockHealth {
        offset_ns: if healthy { 250 } else { 4_000_000_000 },
        budget_ns: 1_000_000_000,
        local_healthy: healthy,
        status: ClockSyncStatus::Healthy,
        external: Some(ExternalClock {
            source: "127.0.0.1:123".to_string(),
            offset_ns: 120,
            rtt_ns: 900_000,
            age_ns: 1_000_000,
        }),
        skew_budget_ns: 1_000_000_000,
        max_age_ns: 300_000_000_000,
        sync_fault: None,
        healthy,
    }
}

fn snapshot(execution_connected: bool, pending_orders: u32, unacked: u64) -> Snapshot {
    Snapshot {
        service: ServiceKind::Runtime,
        lifecycle_state: ServiceState::Ready,
        missing: vec![],
        readiness: vec![],
        fenced: false,
        fault: None,
        broker_write_capable: false,
        new_risk_blocked: false,
        clock: clock(true),
        execution_connected,
        broker_truth_healthy: true,
        dirty_restart: false,
        host_safety_verified: true,
        release_identity: None,
        lease_token: 1,
        next_shutdown_step: None,
        shutdown_hold: None,
        pending: PendingWork::new(pending_orders, 2),
        unacked_frames: unacked,
        reconcile_requests: 0,
        storage_integrity: None,
        duplicate_orders: 0,
        reconcile_divergences: 0,
        driver_stall: None,
        live_execution_connected: None,
    }
}

fn sampler(scratch: &Scratch, interval_ns: u64) -> Sampler {
    Sampler::new(
        scratch.path(),
        "observability-run",
        IDENTITY,
        "test-host",
        "test-boot",
        interval_ns,
    )
    .expect("a sampler with a complete identity")
}

/// Bytes in every `*.sqlite-wal` under `directory`, computed independently of
/// the sampler so the assertion is a comparison and not a tautology. Only the
/// Windows measurement golden reads it.
#[cfg(windows)]
fn wal_bytes(directory: &Path) -> u64 {
    std::fs::read_dir(directory)
        .expect("state directory")
        .flatten()
        .filter(|entry| {
            entry
                .file_name()
                .to_str()
                .is_some_and(|name| name.ends_with(".sqlite-wal"))
        })
        .map(|entry| entry.metadata().expect("wal metadata").len())
        .sum()
}

/// A probe whose every process query fails, for proving a failed reading is
/// recorded rather than rounded to zero.
struct BrokenProbe;

impl ProcessProbe for BrokenProbe {
    fn memory(&self) -> Measured<ProcessMemory> {
        Measured::Unavailable("injected memory failure")
    }
    fn open_handles(&self) -> Measured<u64> {
        Measured::Unavailable("injected handle failure")
    }
    fn threads(&self) -> Measured<u64> {
        Measured::Unavailable("injected thread failure")
    }
    fn cpu_time_ns(&self) -> Measured<u64> {
        Measured::Unavailable("injected cpu failure")
    }
    fn logical_cpus(&self) -> Measured<u32> {
        Measured::Unavailable("injected topology failure")
    }
}

fn synthetic(run: &str, sequence: u64, rss_bytes: u64) -> SoakSample {
    SoakSample {
        origin: SampleOrigin::RecordedHost,
        run_id: run.to_string(),
        release_identity: IDENTITY.into(),
        host_fingerprint: "test-host".into(),
        boot_id: "test-boot".into(),
        sequence,
        monotonic_ns: sequence * MINUTE_NS,
        wall_time_ns: 1_000_000 + sequence as i64 * MINUTE_NS as i64,
        clock_healthy: true,
        rss_bytes,
        private_commit_bytes: 200 * MIB,
        // A collector that read the WAL and found none: a real zero.
        gauges: ResourceGauges {
            wal_bytes: Some(0),
            ..ResourceGauges::default()
        },
        semantic: SemanticLatencies::UNOBSERVED,
        counters: SoakCounters::default(),
        throughput: None,
        stages: None,
        orphan_count: 0,
        incidents: vec![],
        evidence_refs: vec![format!("soak-sample:{run}:{sequence}")],
    }
}

/// An instant on the sampler's clock, `monotonic_ns` after its origin.
fn at(monotonic_ns: i64) -> Time {
    Time {
        monotonic_ns,
        unix_ns: 1_700_000_000_000_000_000 + monotonic_ns,
    }
}

/// The one verdict a report holds for `metric`.
fn find(report: &SlaReport, metric: SlaMetric) -> &SlaVerdict {
    report
        .verdicts
        .iter()
        .find(|verdict| verdict.metric == metric)
        .expect("every metric has exactly one verdict")
}

/// A histogram of `values`, for comparing what the collector recorded.
fn histogram(values: impl IntoIterator<Item = u64>) -> LatencyHistogram {
    let mut histogram = LatencyHistogram::EMPTY;
    for value in values {
        histogram.record(value);
    }
    histogram
}

/// The four §2-b workload metrics the sampler produces.
const SEMANTIC: [SlaMetric; 4] = [
    SlaMetric::PositionIntentP95Ns,
    SlaMetric::PositionIntentP99Ns,
    SlaMetric::ReactionP95Ns,
    SlaMetric::ReactionP99Ns,
];

// ------------------------------------------------------------- real measurement

/// The process axes are read from this process, and the WAL gauge equals the
/// file on disk.
#[cfg(windows)]
#[test]
fn the_sampler_reads_this_process_and_the_wal_on_disk() {
    let scratch = Scratch::new("measure");
    let writer = scratch.runtime_writer();
    let expected_wal = wal_bytes(scratch.path());
    assert!(
        expected_wal > 0,
        "opening runtime.sqlite in WAL mode and applying the DDL writes a WAL"
    );

    let mut sampler = sampler(&scratch, MINUTE_NS);
    let sample = sampler
        .observe(
            Time {
                monotonic_ns: 1_000,
                unix_ns: 1_700_000_000_000_000_000,
            },
            &snapshot(true, 3, 4),
            250_000,
        )
        .expect("the first observation always samples");

    assert!(sample.rss_bytes > 0, "working set: {}", sample.rss_bytes);
    assert!(
        sample.private_commit_bytes > 0,
        "private commit: {}",
        sample.private_commit_bytes
    );
    assert!(
        sample.gauges.open_handles > 0,
        "handles: {}",
        sample.gauges.open_handles
    );
    assert!(
        sample.gauges.threads_and_tasks > 0,
        "threads: {}",
        sample.gauges.threads_and_tasks
    );
    assert_eq!(sample.gauges.wal_bytes, Some(expected_wal));
    // pending_orders 3 + capital_reservations 2 + unacked 4.
    assert_eq!(sample.gauges.queue_depth, 9);
    assert_eq!(sample.gauges.decision_p95_ns, 250_000);
    assert_eq!(sample.gauges.decision_p99_ns, 250_000);
    assert_eq!(sample.origin, SampleOrigin::RecordedHost);
    assert_eq!(sample.run_id, "observability-run");
    assert_eq!(sample.sequence, 0);
    assert_eq!(
        sample.evidence_refs,
        vec!["soak-sample:observability-run:0"]
    );
    assert!(sample.clock_healthy);
    // The connection came up during this sample, and that is a reconnect.
    assert_eq!(sample.counters.reconnects, 1);
    // The first CPU reading has no interval to divide by, and says so.
    assert_eq!(sample.gauges.cpu_ppm, 0);
    assert!(
        sample
            .incidents
            .iter()
            .any(|incident| incident.id.contains("cpu_ppm")),
        "the missing first CPU interval is on the record: {:?}",
        sample.incidents
    );
    drop(writer);
}

/// Off Windows every process axis is stated as unavailable rather than guessed.
#[cfg(not(windows))]
#[test]
fn the_process_probe_states_its_platform_gap() {
    assert!(OsProbe.memory().gap().is_some());
    assert!(OsProbe.open_handles().gap().is_some());
    assert!(OsProbe.threads().gap().is_some());
    assert!(OsProbe.cpu_time_ns().gap().is_some());
}

/// The probe is available on every platform this crate builds for; on Windows it
/// returns readings.
#[cfg(windows)]
#[test]
fn the_os_probe_answers_every_query() {
    assert!(OsProbe.memory().value().is_some());
    assert!(OsProbe.open_handles().value().is_some_and(|v| v > 0));
    assert!(OsProbe.threads().value().is_some_and(|v| v > 0));
    assert!(OsProbe.cpu_time_ns().value().is_some());
    assert!(OsProbe.logical_cpus().value().is_some_and(|v| v > 0));
}

/// `clock_healthy` is the host's OPS-17 verdict, not a sign test.
///
/// The sample used to write `now.unix_ns > 0`, which calls any positive
/// instant healthy — including a clock that is hours out of step with the
/// monotonic one. The host measures the skew and blocks new risk on it, and the
/// soak row records that same fact so a five-day window cannot be certified as
/// having run on a clock nobody checked.
#[test]
fn a_skewed_clock_is_recorded_as_unhealthy_however_positive_it_is() {
    let scratch = Scratch::new("clock");
    let mut sampler = sampler(&scratch, MINUTE_NS);
    let at = |monotonic_ns: i64| Time {
        monotonic_ns,
        unix_ns: 1_700_000_000_000_000_000 + monotonic_ns,
    };
    let mut degraded = snapshot(true, 0, 0);
    degraded.clock = clock(false);
    let sample = sampler
        .observe(at(0), &degraded, 100)
        .expect("first sample");
    assert!(sample.wall_time_ns > 0, "the instant itself is positive");
    assert!(
        !sample.clock_healthy,
        "a positive but skewed clock is not a healthy clock"
    );

    let healthy = sampler
        .observe(at(MINUTE_NS as i64), &snapshot(true, 0, 0), 100)
        .expect("second sample");
    assert!(healthy.clock_healthy);
}

/// A tick inside the interval feeds the latency ring and produces no sample.
#[test]
fn an_observation_inside_the_interval_produces_no_sample() {
    let scratch = Scratch::new("interval");
    let mut sampler = sampler(&scratch, MINUTE_NS);
    let at = |monotonic_ns: i64| Time {
        monotonic_ns,
        unix_ns: 1_700_000_000_000_000_000 + monotonic_ns,
    };
    assert!(sampler.observe(at(0), &snapshot(false, 0, 0), 10).is_some());
    assert_eq!(sampler.sequence(), 1);

    for elapsed in [1, MINUTE_NS as i64 - 1] {
        assert!(
            sampler
                .observe(at(elapsed), &snapshot(false, 0, 0), 10)
                .is_none(),
            "{elapsed} ns after the first sample is inside the interval"
        );
    }
    assert_eq!(sampler.sequence(), 1, "no sample was produced");

    let second = sampler
        .observe(at(MINUTE_NS as i64), &snapshot(false, 0, 0), 10)
        .expect("exactly one interval later");
    assert_eq!(second.sequence, 1);
    assert_eq!(sampler.interval_ns(), MINUTE_NS);
}

/// A failed reading is an incident and a measurement gap, never a passing zero.
#[test]
fn a_failed_reading_becomes_an_incident_and_a_measurement_gap() {
    let scratch = Scratch::new("broken");
    let mut sampler = Sampler::with_probe(
        scratch.path(),
        "broken-run",
        IDENTITY,
        "test-host",
        "test-boot",
        MINUTE_NS,
        Box::new(BrokenProbe),
    )
    .expect("a sampler with an injected probe");

    let sample = sampler
        .observe(
            Time {
                monotonic_ns: 0,
                unix_ns: 1_700_000_000_000_000_000,
            },
            &snapshot(false, 0, 0),
            5_000,
        )
        .expect("a sample is still produced");

    assert_eq!(sample.rss_bytes, 0, "the reading failed");
    assert_eq!(sample.private_commit_bytes, 0);
    let memory_incident = sample
        .incidents
        .iter()
        .find(|incident| incident.id.contains("process_memory"))
        .expect("the failure is on the record");
    assert_eq!(memory_incident.kind, SoakIncidentKind::ExplainedOperational);
    assert!(
        memory_incident
            .evidence_refs
            .iter()
            .any(|reference| reference.contains("injected memory failure")),
        "{memory_incident:?}"
    );
    for axis in ["open_handles", "threads_and_tasks", "cpu_ppm"] {
        assert!(
            sample.incidents.iter().any(|i| i.id.contains(axis)),
            "{axis} failure is on the record: {:?}",
            sample.incidents
        );
    }

    // And the gap survives into the verdict: neither the gauge nor its slope is
    // compared, because there is nothing to compare.
    let measured = sampler.measured();
    assert!(!measured.contains(SlaMetric::RssBytes));
    assert!(!measured.contains(SlaMetric::RssSlopeBytesPerHour));
    assert!(measured.contains(SlaMetric::WalBytes));

    let mut window = vec![sample];
    window.push(
        sampler
            .observe(
                Time {
                    monotonic_ns: MINUTE_NS as i64,
                    unix_ns: 1_700_000_060_000_000_000,
                },
                &snapshot(false, 0, 0),
                5_000,
            )
            .expect("a second sample"),
    );
    let budget = SlaBudget {
        max_rss_bytes: Some(MIB),
        ..SlaBudget::v1()
    };
    let report = evaluate(&window, &budget, &MeasuredMetrics::all(), 1).unwrap();
    let rss = report
        .verdicts
        .iter()
        .find(|verdict| verdict.metric == SlaMetric::RssBytes)
        .expect("a verdict per metric");
    assert_eq!(rss.status, SlaStatus::NotMeasured);
    assert_eq!(rss.gap, Some(SlaGap::GaugeUnavailable));
}

/// The axes nothing produces report themselves once per run, not once per
/// sample: a five-day series must not carry 1 440 copies of the same note.
#[test]
fn an_unwired_axis_reports_itself_once_per_run() {
    let scratch = Scratch::new("unwired");
    let mut sampler = sampler(&scratch, MINUTE_NS);
    let at = |monotonic_ns: i64| Time {
        monotonic_ns,
        unix_ns: 1_700_000_000_000_000_000 + monotonic_ns,
    };
    let first = sampler
        .observe(at(0), &snapshot(false, 0, 0), 100)
        .expect("first sample");
    for axis in [
        "arrow_bytes",
        "cache_bytes",
        "parquet_bytes",
        "provider_requests",
        "websocket_subscriptions",
        "orphan_count",
        // THROUGHPUT has no gauge at all; the gap is the whole evidence that
        // it was not observed.
        "universe_scan_latency",
    ] {
        assert!(
            first.incidents.iter().any(|i| i.id.contains(axis)),
            "{axis} is declared unmeasured: {:?}",
            first.incidents
        );
        assert!(
            sampler.measured().iter().all(|metric| !metric
                .code()
                .eq_ignore_ascii_case(&axis.to_ascii_uppercase())),
            "{axis} is not in the measured set"
        );
    }
    assert!(
        !sampler
            .measured()
            .contains(SlaMetric::UniverseScanLatencyNs),
        "THROUGHPUT has no producer in this process"
    );
    // POSITION and REACTION have one: they are measured, and no sample calls
    // them unwired — each sample states its own observation count instead.
    for metric in SEMANTIC {
        assert!(sampler.measured().contains(metric), "{}", metric.code());
    }
    for axis in ["position", "reaction"] {
        assert!(
            !first.incidents.iter().any(|i| i.id.contains(axis)),
            "{axis} has a producer and is not declared unmeasured: {:?}",
            first.incidents
        );
    }
    let second = sampler
        .observe(at(MINUTE_NS as i64), &snapshot(false, 0, 0), 100)
        .expect("second sample");
    assert!(
        !second
            .incidents
            .iter()
            .any(|i| i.id.contains("arrow_bytes")),
        "a declared gap is not repeated: {:?}",
        second.incidents
    );
    // Every incident id is unique inside a run: SoakReport::reduce refuses a
    // repeat.
    let mut ids: Vec<&str> = first
        .incidents
        .iter()
        .chain(second.incidents.iter())
        .map(|incident| incident.id.as_str())
        .collect();
    let total = ids.len();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), total, "incident ids collide");
}

// ------------------------------------------------- §2-b POSITION and REACTION

/// POSITION and REACTION are published per interval: what was noted between
/// two samples is published by the second and only by it, and an interval
/// nobody timed says so instead of reporting a zero.
#[test]
fn workload_latencies_are_published_per_interval() {
    let scratch = Scratch::new("semantic");
    let mut sampler = sampler(&scratch, MINUTE_NS);

    // Notes before the first sample belong to the first interval.
    for ms in 1..=20 {
        sampler.note_position(ms * 1_000_000);
    }
    sampler.note_reaction(700_000_000);
    let first = sampler
        .observe(at(0), &snapshot(false, 0, 0), 100)
        .expect("first sample");
    assert_eq!(
        first.semantic.position,
        histogram((1..=20).map(|ms| ms * 1_000_000)),
        "every note of the interval, exactly as recorded"
    );
    assert_eq!(first.semantic.position.observations(), 20);
    assert_eq!(first.semantic.reaction, histogram([700_000_000]));
    // The host percentile is the tick, not a workload latency.
    assert_eq!(first.gauges.decision_p95_ns, 100);

    // A note inside the interval waits for the interval's own sample.
    sampler.note_reaction(5);
    assert!(
        sampler
            .observe(at(1), &snapshot(false, 0, 0), 100)
            .is_none()
    );
    sampler.note_reaction(9);
    let second = sampler
        .observe(at(MINUTE_NS as i64), &snapshot(false, 0, 0), 100)
        .expect("second sample");
    assert_eq!(
        second.semantic.position,
        LatencyHistogram::EMPTY,
        "nobody timed POSITION in this interval"
    );
    assert_eq!(second.semantic.reaction, histogram([5, 9]));
    assert_eq!(
        (
            second.semantic.reaction.p95_ns(),
            second.semantic.reaction.p99_ns()
        ),
        (Some(9), Some(9)),
        "durations below 32 ns are exact"
    );

    let third = sampler
        .observe(at(2 * MINUTE_NS as i64), &snapshot(false, 0, 0), 100)
        .expect("third sample");
    assert_eq!(third.semantic, SemanticLatencies::UNOBSERVED);
}

/// The same notes give the same sample, in whatever order they arrived.
#[test]
fn workload_quantiles_are_deterministic() {
    let scratch = Scratch::new("determinism");
    let values: Vec<u64> = (0..500u64).map(|i| (i * 7_919) % 1_000_003).collect();
    let run = |order: &[u64]| {
        let mut sampler = sampler(&scratch, MINUTE_NS);
        for value in order {
            sampler.note_reaction(*value);
            sampler.note_position(*value / 2);
        }
        sampler
            .observe(at(0), &snapshot(false, 0, 0), 100)
            .expect("a sample")
            .semantic
    };
    let forward = run(&values);
    let reversed: Vec<u64> = values.iter().rev().copied().collect();
    assert_eq!(run(&reversed), forward);
    assert_eq!(run(&values), forward, "same notes, same sample");
    assert_eq!(forward.reaction.observations(), 500);
    assert_eq!(forward.position.observations(), 500);
}

/// Every observation of an interval counts, however many arrive: 41 slow ones
/// among thousands of fast ones keep the p99 slow at exactly the counts where a
/// bounded list of `LATENCY_WINDOW` recent values would have started
/// forgetting them and reported a pass.
#[test]
fn a_workload_interval_never_forgets_a_slow_observation() {
    let scratch = Scratch::new("never-forgets");
    let slow = 10_000_000_000_u64;
    let fast = 1_000_000_u64;
    let slow_top = histogram([slow]).p99_ns();
    for extra in [0, 1, 2] {
        let mut sampler = sampler(&scratch, MINUTE_NS);
        for _ in 0..41 {
            sampler.note_position(slow);
        }
        for _ in 0..LATENCY_WINDOW - 41 + extra {
            sampler.note_position(fast);
        }
        let sample = sampler
            .observe(at(0), &snapshot(false, 0, 0), 100)
            .expect("a sample");
        assert_eq!(
            sample.semantic.position.observations(),
            (LATENCY_WINDOW + extra) as u64,
            "every observation is counted"
        );
        // p99 rank = n − ⌊n / 100⌋: with 41 slow at the top it is a slow one.
        assert_eq!(
            sample.semantic.position.p99_ns(),
            slow_top,
            "{extra} past the old bound, the slow observations are all still there"
        );
    }
}

/// The runtime today: nothing calls `note_position` or `note_reaction`, so
/// under the budget the executable evaluates, both workloads are NOT_MEASURED
/// with NO_OBSERVATIONS — never PASS. Timing one POSITION event is the next
/// boundary: then POSITION is compared and REACTION still is not.
#[test]
fn an_untimed_workload_is_not_measured_under_the_production_budget() {
    let scratch = Scratch::new("untimed");
    let mut sampler = sampler(&scratch, MINUTE_NS);
    let mut window: Vec<SoakSample> = (0..3)
        .map(|minute| {
            sampler
                .observe(at(minute * MINUTE_NS as i64), &snapshot(false, 0, 0), 100)
                .expect("a sample")
        })
        .collect();
    let measured = sampler.measured();
    let report = evaluate(&window, &SlaBudget::v3(), &measured, 1).unwrap();
    for metric in SEMANTIC {
        let verdict = find(&report, metric);
        assert_eq!(verdict.status, SlaStatus::NotMeasured, "{verdict:?}");
        assert_eq!(verdict.gap, Some(SlaGap::NoObservations), "{verdict:?}");
        assert!(verdict.budget.is_some(), "the v3 budget is reported");
    }
    assert_eq!(
        find(&report, SlaMetric::UniverseScanLatencyNs).gap,
        Some(SlaGap::NoProducer)
    );
    for axis in [SlaAxis::Position, SlaAxis::Reaction, SlaAxis::Throughput] {
        assert_eq!(report.axis_status(axis), SlaStatus::NotMeasured);
    }

    sampler.note_position(3_000_000);
    window.push(
        sampler
            .observe(at(3 * MINUTE_NS as i64), &snapshot(false, 0, 0), 100)
            .expect("a sample"),
    );
    let report = evaluate(&window, &SlaBudget::v3(), &measured, 1).unwrap();
    assert_eq!(report.axis_status(SlaAxis::Position), SlaStatus::Pass);
    assert_eq!(
        report.axis_status(SlaAxis::Reaction),
        SlaStatus::NotMeasured
    );
}

/// RESTARTS has no producer in a collector no supervisor parents (every boot
/// is its own sample series, so the process cannot count its own restarts),
/// and the run-wide counts none while no runtime tally is absorbed: every
/// sample carries a structural zero. Under the budget the executable evaluates
/// each is NOT_MEASURED with NO_PRODUCER beside the canon's zero budget —
/// never a PASS. The wired cases are `tests/safety_counters.rs`.
#[test]
fn restarts_are_not_measured_until_something_counts_them() {
    let scratch = Scratch::new("restarts");
    let mut sampler = sampler(&scratch, MINUTE_NS);
    assert!(!sampler.measured().contains(SlaMetric::Restarts));
    let window: Vec<SoakSample> = (0..3)
        .map(|minute| {
            sampler
                .observe(at(minute * MINUTE_NS as i64), &snapshot(true, 0, 0), 100)
                .expect("a sample")
        })
        .collect();
    assert!(window.iter().all(|sample| sample.counters.restarts == 0));
    let report = evaluate(&window, &SlaBudget::v3(), &sampler.measured(), 1).unwrap();
    let restarts = find(&report, SlaMetric::Restarts);
    assert_eq!(restarts.status, SlaStatus::NotMeasured, "{restarts:?}");
    assert_eq!(restarts.gap, Some(SlaGap::NoProducer), "{restarts:?}");
    assert_eq!(restarts.observed, None);
    assert_eq!(restarts.budget, Some(0));
    // No run-wide counter is declared measured, and no durability verdict can
    // pass on a zero nobody counted.
    for metric in [
        SlaMetric::DuplicateOrders,
        SlaMetric::Restarts,
        SlaMetric::OrphanCount,
        SlaMetric::ReconcileDivergences,
        SlaMetric::PmDeadlineMisses,
        SlaMetric::ExecutionDeadlineMisses,
    ] {
        assert!(!sampler.measured().contains(metric), "{}", metric.code());
        assert_ne!(find(&report, metric).status, SlaStatus::Pass);
    }
}

/// Samples round-trip through the store byte for byte, runs do not leak into
/// each other, a second sample under one sequence number is refused, the series
/// cannot be rewritten, and retention prunes by wall time.
#[test]
fn samples_round_trip_and_prune_by_retention() {
    let scratch = Scratch::new("store");
    let mut writer = scratch.runtime_writer();

    let samples: Vec<SoakSample> = (0..5)
        .map(|sequence| synthetic("store-run", sequence, 100 * MIB + sequence * MIB))
        .collect();
    for sample in &samples {
        writer
            .write_transaction(|tx| store::record_sample(tx, sample))
            .expect("append");
    }

    let restored = writer
        .read(|conn| store::samples_since(conn, "store-run", 0))
        .expect("read back");
    assert_eq!(restored, samples, "the rows are the samples, byte for byte");

    let tail = writer
        .read(|conn| store::samples_since(conn, "store-run", samples[3].wall_time_ns))
        .expect("read back the tail");
    assert_eq!(tail.len(), 2, "wall time selects the tail inclusively");
    assert_eq!(tail[0].sequence, 3);

    let other_run = writer
        .read(|conn| store::samples_since(conn, "another-run", 0))
        .expect("read back another run");
    assert!(other_run.is_empty(), "runs do not leak into each other");

    let latest = writer
        .read(|conn| store::latest_sample(conn, "store-run"))
        .expect("latest")
        .expect("a stored sample");
    assert_eq!(latest.sequence, 4);
    assert!(
        writer
            .read(|conn| store::latest_sample(conn, "empty-run"))
            .expect("latest of an empty run")
            .is_none()
    );

    // A second sample under one sequence number is refused, not overwritten.
    let refused = writer.write_transaction(|tx| store::record_sample(tx, &samples[2]));
    assert!(
        matches!(refused, Err(DomainError::Sqlite(_))),
        "duplicate (run_id, sequence): {refused:?}"
    );

    // UPDATE is refused by the table's own trigger: a measurement series is
    // append-only even to its own writer.
    let rewrite = writer.write_transaction(|tx| {
        tx.execute("UPDATE soak_samples SET sample_json = '{}'", [])
            .map_err(DomainError::from)
    });
    assert!(rewrite.is_err(), "soak_samples is immutable: {rewrite:?}");

    let pruned = writer
        .prune(samples[2].wall_time_ns)
        .expect("retention deletes the head");
    assert_eq!(pruned, 2);
    let remaining = writer
        .read(|conn| store::samples_since(conn, "store-run", 0))
        .expect("read back");
    assert_eq!(
        remaining.iter().map(|s| s.sequence).collect::<Vec<_>>(),
        vec![2, 3, 4]
    );

    // The default horizon is at least the five-day acceptance window.
    assert!(SAMPLE_RETENTION_NS >= stock_runtime::soak::FIVE_DAYS_NS as i64);
}

/// A convenience so the retention assertion above reads as one call.
trait Prune {
    fn prune(&mut self, before_ns: i64) -> Result<usize, DomainError>;
}

impl Prune for WriterConnection {
    fn prune(&mut self, before_ns: i64) -> Result<usize, DomainError> {
        self.write_transaction(|tx| store::prune_before(tx, before_ns))
    }
}

/// The observability schema belongs to `runtime.sqlite` and to no other file.
#[test]
fn the_observability_schema_is_the_runtime_writers_alone() {
    assert!(sqlite::RUNTIME_DDL.contains("CREATE TABLE IF NOT EXISTS soak_samples"));
    assert!(sqlite::RUNTIME_DDL.contains("CREATE TABLE IF NOT EXISTS alerts"));
    assert!(!sqlite::EXECUTION_DDL.contains("soak_samples"));
    assert!(!sqlite::EXECUTION_DDL.contains("CREATE TABLE IF NOT EXISTS alerts"));
    assert!(!sqlite::HUMAN_DDL.contains("soak_samples"));
    assert_eq!(sqlite::OBSERVABILITY_DDL.matches("CREATE TABLE").count(), 2);
}

// ----------------------------------------------------------------- publishing

/// The published file is the documented contract and is replaced whole.
#[test]
fn publish_writes_the_documented_contract_atomically() {
    let scratch = Scratch::new("publish");
    let sampler = sampler(&scratch, MINUTE_NS);
    let window: Vec<SoakSample> = (0..10)
        .map(|sequence| synthetic("publish-run", sequence, 100 * MIB))
        .collect();
    let report = evaluate(&window, &SlaBudget::v1(), &sampler.measured(), 4_242).unwrap();

    let path = sampler
        .publish(scratch.path(), &report)
        .expect("the report is published");
    assert_eq!(path, scratch.path().join(HEALTH_DIR).join(SLA_FILE));

    let bytes = std::fs::read(&path).expect("the published file");
    let text = String::from_utf8(bytes).expect("utf-8");
    let restored: SlaReport = serde_json::from_str(&text).expect("the file is a report");
    assert_eq!(restored, report);
    assert!(restored.is_current_schema());
    let value: serde_json::Value = serde_json::from_str(&text).unwrap();
    for key in ["schema", "generated_at_ns", "verdicts", "memory", "samples"] {
        assert!(value.get(key).is_some(), "{key} is part of the contract");
    }
    assert_eq!(value["samples"], 10);

    // Publishing again replaces the file and leaves no temporary behind.
    let second = evaluate(&window, &SlaBudget::v1(), &sampler.measured(), 5_555).unwrap();
    sampler.publish(scratch.path(), &second).expect("republish");
    let restored: SlaReport =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(restored.generated_at_ns, 5_555);
    let leftovers: Vec<_> = std::fs::read_dir(scratch.path().join(HEALTH_DIR))
        .unwrap()
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name != SLA_FILE)
        .collect();
    assert!(
        leftovers.is_empty(),
        "temporary files left behind: {leftovers:?}"
    );
}

// --------------------------------------------------------- durable-before-notify

/// Five days of linear growth fails the slope budget and becomes exactly one
/// durable alert row. The next report fails for as long as the window
/// remembers the growth, and nothing is raised again: a slope has no latest
/// interval of its own, so a verdict that stayed FAIL is the health file's to
/// show. The row names the metric and its budget, not a value that moves with
/// every sample.
#[test]
fn a_five_day_slope_failure_is_one_durable_alert_row_raised_once() {
    let scratch = Scratch::new("alert");
    let mut writer = scratch.runtime_writer();

    // One sample every five minutes for five days, growing 1 MiB per hour.
    let step_ns = 5 * MINUTE_NS;
    let count = stock_runtime::soak::FIVE_DAYS_NS / step_ns + 1;
    let window: Vec<SoakSample> = (0..count)
        .map(|sequence| {
            let mut sample = synthetic("soak-run", sequence, 0);
            sample.monotonic_ns = sequence * step_ns;
            sample.wall_time_ns = 1_000_000 + sequence as i64 * step_ns as i64;
            sample.rss_bytes = 100 * MIB + sequence * MIB / 12;
            sample
        })
        .collect();
    assert_eq!(
        window[window.len() - 1].monotonic_ns - window[0].monotonic_ns,
        stock_runtime::soak::FIVE_DAYS_NS
    );

    let budget = SlaBudget {
        // A leak budget of 512 KiB/hour against roughly 1 MiB/hour of growth.
        max_memory_slope_bytes_per_hour: Some(512 * 1_024),
        ..SlaBudget::v1()
    };
    let report = evaluate(&window, &budget, &MeasuredMetrics::all(), 1_000).unwrap();
    let failures: Vec<SlaMetric> = report.failures().map(|verdict| verdict.metric).collect();
    assert_eq!(failures, vec![SlaMetric::RssSlopeBytesPerHour]);
    assert_eq!(report.status(), SlaStatus::Fail);

    let mut alerter = SlaAlerter::new();
    let raised = alerter
        .raise(&report, 1_000)
        .expect("the failure is raised");
    assert_eq!(raised.len(), 1);
    assert_eq!(raised[0].count(), 1);
    assert_eq!(raised[0].state(), AlertState::Open);
    assert_eq!(
        raised[0].fingerprint().as_str(),
        "sla.MEMORY.RSS_SLOPE_BYTES_PER_HOUR"
    );
    assert_eq!(
        alerter.deliveries()[0].delivery,
        Delivery::Deliver(DeliveryReason::First)
    );
    assert_eq!(
        raised[0].evidence_refs()[0].as_str(),
        "sla:RSS_SLOPE_BYTES_PER_HOUR:budget=524288",
        "a slope moves with every sample and stays out of the evidence"
    );
    for record in &raised {
        writer
            .write_transaction(|tx| store::record_alert(tx, record))
            .expect("durable before any sink");
    }

    // The next sample's report still fails; nothing is raised or persisted.
    for later in [1_000 + MINUTE_NS as i64, 1_000 + COOLDOWN_NS_V2] {
        assert!(
            alerter.raise(&report, later).expect("raise").is_empty(),
            "a FAIL the window only remembers is not raised again"
        );
        assert!(alerter.deliveries().is_empty());
    }
    let stored = writer.read(store::alerts).expect("read back");
    assert_eq!(stored.len(), 1, "one row per fingerprint");
    assert_eq!(stored[0].count(), 1);
}

/// A breach that is still happening — a level over its budget at every sample —
/// is raised at every sample: one durable row whose count moves every time,
/// delivered once per cooldown, restored exactly after a restart, and never
/// deleted.
#[test]
fn a_breach_still_happening_is_one_row_counted_every_sample() {
    let scratch = Scratch::new("still");
    let mut writer = scratch.runtime_writer();
    let window: Vec<SoakSample> = (0..10)
        .map(|sequence| synthetic("still-run", sequence, 100 * MIB))
        .collect();
    let budget = SlaBudget {
        max_rss_bytes: Some(MIB),
        ..SlaBudget::v1()
    };
    let report = evaluate(&window, &budget, &MeasuredMetrics::all(), 1_000).unwrap();
    let rss = find(&report, SlaMetric::RssBytes);
    assert_eq!(rss.status, SlaStatus::Fail);
    assert!(rss.latest_breach, "the latest sample is over the budget");

    let mut alerter = SlaAlerter::new();
    let cooldown_ns = alerter.policy().cooldown_ns();
    assert_eq!(cooldown_ns, COOLDOWN_NS_V2);
    let raised = alerter.raise(&report, 1_000).expect("raised");
    assert_eq!(raised.len(), 1);
    assert_eq!(
        raised[0]
            .evidence_refs()
            .iter()
            .map(EvidenceRef::as_str)
            .collect::<Vec<_>>(),
        vec![
            "sla:RSS_BYTES:observed=104857600:budget=1048576",
            "soak-sample:still-run:0"
        ],
        "a level's peak is a value worth naming, and the first sighting names its sample"
    );
    for record in &raised {
        writer
            .write_transaction(|tx| store::record_alert(tx, record))
            .expect("durable before any sink");
    }

    // Inside the cooldown: nothing is delivered, but the sighting is counted
    // and written. `IN-0038` accumulates the count through the dedup window —
    // "how many samples saw this?" is not "how many times did we mention it".
    let suppressed = alerter
        .raise(&report, 1_000 + cooldown_ns - 1)
        .expect("still inside the cooldown");
    assert_eq!(suppressed.len(), 1, "the row moved and must be persisted");
    assert_eq!(suppressed[0].count(), 2, "the sighting is counted");
    assert_eq!(
        suppressed[0].evidence_refs().len(),
        2,
        "a recurrence adds no reference"
    );
    assert_eq!(
        alerter
            .deliveries()
            .iter()
            .map(|outcome| outcome.delivery.clone())
            .collect::<Vec<Delivery>>(),
        vec![Delivery::Suppressed(SuppressionReason::WithinCooldown)],
        "dedup suppressed the re-delivery"
    );
    for record in &suppressed {
        writer
            .write_transaction(|tx| store::record_alert(tx, record))
            .expect("durable before any sink");
    }

    // A cooldown after the last delivery: the same row, delivered again.
    let again = alerter
        .raise(&report, 1_000 + cooldown_ns)
        .expect("outside the cooldown");
    assert_eq!(again.len(), 1);
    assert_eq!(again[0].count(), 3);
    assert!(alerter.deliveries()[0].delivery.is_delivered());
    assert_eq!(again[0].alert_id(), raised[0].alert_id());
    assert_eq!(
        again[0].first_seen_ns(),
        raised[0].first_seen_ns(),
        "the first sighting does not move"
    );
    writer
        .write_transaction(|tx| store::record_alert(tx, &again[0]))
        .expect("advance the row");
    let stored = writer.read(store::alerts).expect("read back");
    assert_eq!(stored.len(), 1, "a storm is one row");
    assert_eq!(stored[0], again[0], "the row round trips");

    // An operator acknowledges the row, and that decision is durable.
    let acknowledged = {
        let mut ledger = stock_runtime::alert::AlertLedger::new();
        ledger
            .admit(stored[0].clone())
            .expect("load the stored row");
        ledger
            .transition(stored[0].alert_id(), AlertState::Acked)
            .expect("ack");
        ledger
            .bind_incident(
                stored[0].alert_id(),
                &stock_runtime::alert::IncidentId::new("INC-2026-09-22-01").expect("incident"),
            )
            .expect("bind");
        ledger.get(stored[0].alert_id()).expect("row").clone()
    };
    writer
        .write_transaction(|tx| store::record_alert(tx, &acknowledged))
        .expect("durable operator state");
    let stored = writer.read(store::alerts).expect("read back");
    assert_eq!(stored, vec![acknowledged.clone()]);

    // A restart restores the row exactly: count, state and incident binding.
    let mut resumed = SlaAlerter::new();
    resumed.restore(&stored).expect("rows are re-admitted");
    assert_eq!(resumed.records().count(), 1);
    let row = resumed.records().next().expect("a row").clone();
    assert_eq!(row, acknowledged, "the restored row is the stored row");
    assert_eq!(
        row.state(),
        AlertState::Acked,
        "an acknowledged alert does not come back unacknowledged"
    );
    assert_eq!(
        row.incident_id().map(|id| id.as_str()),
        Some("INC-2026-09-22-01"),
        "the incident binding survives the restart"
    );
    // The breach is still happening, so the restarted alerter raises it; the
    // cadence resumes from the stored row's last sighting, so it is counted
    // and not re-delivered the moment the process comes back.
    let resumed_rows = resumed
        .raise(&report, row.last_seen_ns() + cooldown_ns - 1)
        .expect("inside the resumed cooldown");
    assert_eq!(resumed_rows.len(), 1);
    assert_eq!(resumed_rows[0].count(), 4);
    assert_eq!(
        resumed.deliveries()[0].delivery,
        Delivery::Suppressed(SuppressionReason::WithinCooldown),
        "a restart does not manufacture a delivery"
    );

    // Deleting an alert is refused: a failed delivery has nowhere to turn into a
    // lost alert.
    let deleted = writer.write_transaction(|tx| {
        tx.execute("DELETE FROM alerts", [])
            .map_err(DomainError::from)
    });
    assert!(deleted.is_err(), "alerts is immutable: {deleted:?}");

    // So is rewriting the first sighting or lowering the count.
    let rewritten = writer.write_transaction(|tx| {
        tx.execute("UPDATE alerts SET count = 1", [])
            .map_err(DomainError::from)
    });
    assert!(rewritten.is_err(), "count only rises: {rewritten:?}");
}

/// The executable's loop, sample by sample: one duplicate order fails the
/// 24-hour window for the rest of the day, and it is raised once — when the
/// verdict becomes FAIL — not at every sample the window still remembers it,
/// which would re-deliver it every cooldown and page on it within the hour. A
/// second duplicate is new and raised again, without escalation: two events
/// ninety minutes apart are not a cause that will not clear.
#[test]
fn a_single_breach_is_raised_once_and_a_new_one_again() {
    let mut samples: Vec<SoakSample> = (0..120)
        .map(|sequence| synthetic("edge-run", sequence, 100 * MIB))
        .collect();
    for sample in samples.iter_mut().skip(10) {
        sample.counters.duplicate_orders = 1;
    }
    for sample in samples.iter_mut().skip(100) {
        sample.counters.duplicate_orders = 2;
    }
    let mut alerter = SlaAlerter::new();
    let mut raised_at = Vec::new();
    for end in 2..=samples.len() {
        let window = &samples[..end];
        let now = window[end - 1].wall_time_ns;
        let report = evaluate(window, &SlaBudget::v1(), &MeasuredMetrics::all(), now).unwrap();
        if !alerter.raise(&report, now).expect("raise").is_empty() {
            raised_at.push(end - 1);
        }
    }
    assert_eq!(raised_at, vec![10, 100]);
    let row = alerter.records().next().expect("a row");
    assert_eq!(row.count(), 2);
    assert_eq!(row.severity(), Severity::Critical, "not escalated");
}

/// A level that broke its budget long enough to fail the window, then came back
/// under it: raised at every sample while it was over, and not once after —
/// although the window keeps failing on the samples it remembers.
#[test]
fn a_fail_the_window_only_remembers_is_not_raised_again() {
    let samples: Vec<SoakSample> = (0..40)
        .map(|sequence| {
            let rss = if sequence < 20 { 100 * MIB } else { 10 * MIB };
            synthetic("remembered-run", sequence, rss)
        })
        .collect();
    let budget = SlaBudget {
        max_rss_bytes: Some(50 * MIB),
        ..SlaBudget::v1()
    };
    let mut alerter = SlaAlerter::new();
    let mut raised_at = Vec::new();
    let mut last_status = SlaStatus::NotMeasured;
    for end in 2..=samples.len() {
        let window = &samples[..end];
        let now = window[end - 1].wall_time_ns;
        let report = evaluate(window, &budget, &MeasuredMetrics::all(), now).unwrap();
        last_status = find(&report, SlaMetric::RssBytes).status;
        if !alerter.raise(&report, now).expect("raise").is_empty() {
            raised_at.push(end - 1);
        }
    }
    assert_eq!(raised_at, (1..20).collect::<Vec<usize>>());
    assert_eq!(last_status, SlaStatus::Fail, "the window still fails");
}

/// A passing report raises nothing at all.
#[test]
fn a_report_without_failures_raises_no_alert() {
    let window: Vec<SoakSample> = (0..10)
        .map(|sequence| synthetic("clean-run", sequence, 100 * MIB))
        .collect();
    let report = evaluate(&window, &SlaBudget::v1(), &MeasuredMetrics::all(), 1).unwrap();
    assert_eq!(report.status(), SlaStatus::NotMeasured);
    let mut alerter = SlaAlerter::new();
    assert!(alerter.raise(&report, 1).unwrap().is_empty());
    assert_eq!(alerter.records().count(), 0);
}

/// The executable's alerter runs the kernel's default policy, v2: its cooldown
/// is ten minutes, not the one-minute interval the SLA is sampled at, so a
/// breach that persists through ten samples is delivered once, not ten times.
#[test]
fn the_host_alerter_runs_the_v2_policy() {
    let alerter = SlaAlerter::new();
    assert_eq!(alerter.policy(), &AlertPolicy::v2());
    assert_eq!(COOLDOWN_NS_V2, 10 * MINUTE_NS as i64);

    let window: Vec<SoakSample> = (0..10)
        .map(|sequence| synthetic("breach-run", sequence, 100 * MIB))
        .collect();
    let budget = SlaBudget {
        max_rss_bytes: Some(MIB),
        ..SlaBudget::v1()
    };
    let report = evaluate(&window, &budget, &MeasuredMetrics::all(), 1).unwrap();
    assert_eq!(
        report.failures().map(|v| v.metric).collect::<Vec<_>>(),
        vec![SlaMetric::RssBytes]
    );
    let mut alerter = SlaAlerter::new();
    let mut delivered = Vec::new();
    for minute in 0..=10 {
        let now = minute * MINUTE_NS as i64;
        alerter.raise(&report, now).expect("raise");
        if alerter.deliveries()[0].delivery.is_delivered() {
            delivered.push(minute);
        }
    }
    assert_eq!(delivered, vec![0, 10], "one delivery per ten-minute window");
    assert_eq!(alerter.records().next().expect("a row").count(), 11);
}

/// A sampler cannot be built without the identity a sample needs.
#[test]
fn an_incomplete_sampler_identity_is_refused() {
    let scratch = Scratch::new("identity");
    for (run, release, host, boot, interval) in [
        ("", IDENTITY, "h", "b", MINUTE_NS),
        ("r", "", "h", "b", MINUTE_NS),
        ("r", IDENTITY, " ", "b", MINUTE_NS),
        ("r", IDENTITY, "h", "", MINUTE_NS),
        ("r", IDENTITY, "h", "b", 0),
    ] {
        assert!(
            Sampler::new(scratch.path(), run, release, host, boot, interval).is_err(),
            "{run:?}/{release:?}/{host:?}/{boot:?}/{interval} must be refused"
        );
    }
}

// ------------------------------------------------ the production measured set

/// The real 2026-09-22 idle recording (runtime+execd under stockctl, debug
/// build), kept with the SLA goldens in `stock-runtime`.
const IDLE_BASELINE: &str =
    include_str!("../../stock-runtime/tests/fixtures/sla_idle_baseline_2026-09-22.json");

/// The collector's own measured set — `Sampler::measured()`, not a copy of it —
/// over the real idle recording, under the budget the executable evaluates.
/// Every host gauge passes; everything this collector does not produce, or
/// produced nothing for, is NOT_MEASURED with its own gap, never PASS.
///
/// The recording predates the §2-b rows, so it is read with one explicit
/// statement added: its intervals timed neither workload — exact, since
/// nothing could time them then. A fresh sampler has not failed a memory
/// reading, so its set is the one a Windows host with the process memory API
/// declares.
#[test]
fn the_production_measured_set_over_the_idle_baseline() {
    let scratch = Scratch::new("baseline");
    let measured = sampler(&scratch, MINUTE_NS).measured();
    let mut rows: Vec<serde_json::Value> = serde_json::from_str(IDLE_BASELINE).expect("JSON");
    let unobserved = serde_json::to_value(SemanticLatencies::UNOBSERVED).expect("serialize");
    for row in &mut rows {
        let previous = row
            .as_object_mut()
            .expect("a row is an object")
            .insert("semantic".into(), unobserved.clone());
        assert_eq!(previous, None, "the recording predates the field");
        // Nothing counted its work or timed a stage then: not produced.
        for field in ["throughput", "stages"] {
            let previous = row
                .as_object_mut()
                .expect("a row is an object")
                .insert(field.into(), serde_json::Value::Null);
            assert_eq!(previous, None, "the recording predates {field}");
        }
    }
    let samples: Vec<SoakSample> =
        serde_json::from_value(serde_json::Value::Array(rows)).expect("the stated rows decode");
    let last = samples.last().expect("eleven rows").wall_time_ns;
    let report = evaluate(&samples, &SlaBudget::v3(), &measured, last).unwrap();

    for metric in [
        SlaMetric::HostStepP95Ns,
        SlaMetric::HostStepP99Ns,
        SlaMetric::QueueDepth,
        SlaMetric::RssBytes,
        SlaMetric::PrivateCommitBytes,
        SlaMetric::WalBytes,
    ] {
        assert_eq!(find(&report, metric).status, SlaStatus::Pass, "{metric:?}");
    }
    for metric in SEMANTIC {
        let verdict = find(&report, metric);
        assert_eq!(verdict.status, SlaStatus::NotMeasured, "{verdict:?}");
        assert_eq!(verdict.gap, Some(SlaGap::NoObservations), "{verdict:?}");
    }
    for metric in [
        SlaMetric::DuplicateOrders,
        SlaMetric::Restarts,
        SlaMetric::OrphanCount,
        SlaMetric::ReconcileDivergences,
        SlaMetric::PmDeadlineMisses,
        SlaMetric::ExecutionDeadlineMisses,
        SlaMetric::UniverseScanLatencyNs,
    ] {
        let verdict = find(&report, metric);
        assert_eq!(verdict.status, SlaStatus::NotMeasured, "{verdict:?}");
        assert_eq!(verdict.gap, Some(SlaGap::NoProducer), "{verdict:?}");
        assert_eq!(verdict.observed, None, "a zero nobody counted is not read");
    }
    for metric in [
        SlaMetric::RssSlopeBytesPerHour,
        SlaMetric::PrivateCommitSlopeBytesPerHour,
        SlaMetric::Rss24hDriftBytes,
        SlaMetric::PrivateCommit24hDriftBytes,
    ] {
        assert_eq!(
            find(&report, metric).gap,
            Some(SlaGap::BudgetNotFixed),
            "{metric:?}"
        );
    }
    assert_eq!(report.status(), SlaStatus::NotMeasured);
}

// ---------------------------------------------------------------- the WAL

/// A state directory the collector cannot read is no WAL reading — `null` in
/// the sample, an incident on the record and a measurement gap in the verdict
/// — never a WAL of zero bytes. A readable directory without a WAL file is a
/// real zero.
#[test]
fn an_unreadable_state_directory_is_no_wal_reading() {
    let scratch = Scratch::new("wal");
    let missing = scratch.path().join("not-there");
    let mut blind = Sampler::new(
        &missing,
        "wal-run",
        IDENTITY,
        "test-host",
        "test-boot",
        MINUTE_NS,
    )
    .expect("a sampler");
    let first = blind
        .observe(at(0), &snapshot(false, 0, 0), 100)
        .expect("first sample");
    assert_eq!(first.gauges.wal_bytes, None);
    assert!(
        first.incidents.iter().any(|i| i.id.contains("wal_bytes")),
        "the failure is on the record: {:?}",
        first.incidents
    );
    let second = blind
        .observe(at(MINUTE_NS as i64), &snapshot(false, 0, 0), 100)
        .expect("second sample");
    let report = evaluate(&[first, second], &SlaBudget::v3(), &blind.measured(), 1).unwrap();
    let wal = find(&report, SlaMetric::WalBytes);
    assert_eq!(wal.status, SlaStatus::NotMeasured, "{wal:?}");
    assert_eq!(wal.gap, Some(SlaGap::GaugeUnavailable));

    let mut sighted = sampler(&scratch, MINUTE_NS);
    let sample = sighted
        .observe(at(0), &snapshot(false, 0, 0), 100)
        .expect("a sample");
    assert_eq!(
        sample.gauges.wal_bytes,
        Some(0),
        "no WAL file is a real zero"
    );
}

/// SB-48 3(b): the paper orders handed to an operator are an alert's
/// evidence as execd's status file lists them — only while execd's health
/// document is current, only for a venue that lists one, never from a file of
/// another schema.
#[test]
fn paper_orders_handed_to_an_operator_are_the_alerts_evidence() {
    let scratch = Scratch::new("paper-manual");
    let health = scratch.path().join(HEALTH_DIR);
    std::fs::create_dir_all(&health).expect("health directory");
    let write_health = |stale: bool| {
        let document = serde_json::json!({"supervisor": {"health_stale": stale}, "snapshot": {}});
        std::fs::write(
            health.join(stock_host::supervisor::health::file_name(
                ServiceKind::Execd,
            )),
            document.to_string(),
        )
        .expect("health document");
    };
    let write_status = |schema: &str, venues: serde_json::Value| {
        let document = serde_json::json!({
            "schema": schema, "produced_at_ns": 1, "producer": "stock-execd:1", "venues": venues,
        });
        std::fs::write(
            scratch
                .path()
                .join(stock_host::shadow_config::PAPER_STATUS_FILE),
            document.to_string(),
        )
        .expect("status file");
    };
    let schema = stock_host::shadow_config::PAPER_STATUS_SCHEMA;
    let one = serde_json::json!([{"account_id": "KR-PAPER-1", "manual_intervention": ["int-a"]}]);

    write_status(schema, one.clone());
    assert_eq!(
        paper_manual_intervention(scratch.path()),
        None,
        "no health document: no running execd speaks through the file"
    );
    write_health(false);
    assert_eq!(
        paper_manual_intervention(scratch.path()).as_deref(),
        Some("paper_manual:KR-PAPER-1=int-a")
    );
    write_status(
        schema,
        serde_json::json!([
            {"account_id": "KR-PAPER-1", "manual_intervention": ["int-a", "int-b"]},
            {"account_id": "US-PAPER-1", "manual_intervention": []},
        ]),
    );
    assert_eq!(
        paper_manual_intervention(scratch.path()).as_deref(),
        Some("paper_manual:KR-PAPER-1=int-a,int-b")
    );
    write_status(
        schema,
        serde_json::json!([{"account_id": "KR-PAPER-1", "manual_intervention": []}]),
    );
    assert_eq!(
        paper_manual_intervention(scratch.path()),
        None,
        "none listed"
    );
    write_status("paper_venue_status.v0", one.clone());
    assert_eq!(
        paper_manual_intervention(scratch.path()),
        None,
        "another schema"
    );
    write_status(schema, one);
    write_health(true);
    assert_eq!(
        paper_manual_intervention(scratch.path()),
        None,
        "a stale execd's file speaks for no running venue"
    );
}
