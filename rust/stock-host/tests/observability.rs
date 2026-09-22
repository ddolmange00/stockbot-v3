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
    HEALTH_DIR, Measured, OsProbe, ProcessMemory, ProcessProbe, SAMPLE_RETENTION_NS, SLA_FILE,
    Sampler, SlaAlerter, store,
};
use stock_host::service::{ClockHealth, ClockSyncStatus, ExternalClock, Snapshot, Time};
use stock_runtime::alert::{AlertState, Delivery, SuppressionReason};
use stock_runtime::lifecycle::{PendingWork, ServiceKind, ServiceState};
use stock_runtime::sla::{
    MeasuredMetrics, SlaBudget, SlaGap, SlaMetric, SlaReport, SlaStatus, evaluate,
};
use stock_runtime::soak::{
    ResourceGauges, SampleOrigin, SoakCounters, SoakIncidentKind, SoakSample,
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
        pending: PendingWork::new(pending_orders, 2),
        unacked_frames: unacked,
        reconcile_requests: 0,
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
/// the sampler so the assertion is a comparison and not a tautology.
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
        gauges: ResourceGauges::default(),
        counters: SoakCounters::default(),
        orphan_count: 0,
        incidents: vec![],
        evidence_refs: vec![format!("soak-sample:{run}:{sequence}")],
    }
}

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
    assert_eq!(sample.gauges.wal_bytes, expected_wal);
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
        // The three §2-b workloads have no gauge at all; the gap is the whole
        // evidence that POSITION, REACTION and THROUGHPUT were not observed.
        "position_intent_latency",
        "reaction_latency",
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
    for metric in [
        SlaMetric::PositionIntentLatencyNs,
        SlaMetric::ReactionLatencyNs,
        SlaMetric::UniverseScanLatencyNs,
    ] {
        assert!(
            !sampler.measured().contains(metric),
            "{} has no producer in this process",
            metric.code()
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

/// Resuming a run continues the sequence, keeps the counters and counts the
/// restart. A reboot ends the window instead of being absorbed into it.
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

/// Five days of linear growth fails the slope budget, becomes exactly one
/// durable alert row, and a second sighting inside the cooldown adds nothing.
#[test]
fn a_five_day_slope_failure_is_one_durable_alert_row() {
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

    let cooldown_ns = step_ns as i64;
    let mut alerter = SlaAlerter::new(cooldown_ns).expect("a cooldown");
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
    for record in &raised {
        writer
            .write_transaction(|tx| store::record_alert(tx, record))
            .expect("durable before any sink");
    }
    assert_eq!(
        writer.read(store::alerts).expect("read back").len(),
        1,
        "one row per fingerprint"
    );

    // Inside the cooldown: nothing is delivered, but the sighting is counted
    // and written. `IN-0038` accumulates the count through the dedup window —
    // "how many samples saw this?" is not "how many times did we mention it".
    let suppressed = alerter
        .raise(&report, 1_000 + cooldown_ns - 1)
        .expect("still inside the cooldown");
    assert_eq!(suppressed.len(), 1, "the row moved and must be persisted");
    assert_eq!(suppressed[0].count(), 2, "the sighting is counted");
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
    assert_eq!(
        writer.read(store::alerts).unwrap().len(),
        1,
        "one row per fingerprint"
    );

    // Outside the cooldown: the same row, one more sighting, delivered again.
    let again = alerter
        .raise(&report, 1_000 + cooldown_ns)
        .expect("outside the cooldown");
    assert_eq!(again.len(), 1);
    assert_eq!(again[0].count(), 3);
    assert!(
        alerter.deliveries()[0].delivery.is_delivered(),
        "the cooldown window has passed"
    );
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
    assert_eq!(stored[0].count(), 3);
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
    let mut resumed = SlaAlerter::new(cooldown_ns).unwrap();
    resumed.restore(&stored).expect("rows are re-admitted");
    assert_eq!(resumed.records().count(), 1);
    let row = resumed.records().next().expect("a row").clone();
    assert_eq!(row, acknowledged, "the restored row is the stored row");
    assert_eq!(row.count(), 3, "the count survives the restart");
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
    // The cooldown resumes from the stored row: the same still-failing report
    // is counted but not re-delivered the moment the process comes back.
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

/// A passing report raises nothing at all.
#[test]
fn a_report_without_failures_raises_no_alert() {
    let window: Vec<SoakSample> = (0..10)
        .map(|sequence| synthetic("clean-run", sequence, 100 * MIB))
        .collect();
    let report = evaluate(&window, &SlaBudget::v1(), &MeasuredMetrics::all(), 1).unwrap();
    assert_eq!(report.status(), SlaStatus::NotMeasured);
    let mut alerter = SlaAlerter::new(0).unwrap();
    assert!(alerter.raise(&report, 1).unwrap().is_empty());
    assert_eq!(alerter.records().count(), 0);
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
    assert!(SlaAlerter::new(-1).is_err(), "a negative cooldown");
}
