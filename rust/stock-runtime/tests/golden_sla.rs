//! `plan/OPS.md` OPS-15 runtime SLA verdicts over IMP-90 samples.
//!
//! The goldens are written against one rule: a number nobody compared must not
//! read as a pass. Every `NOT_MEASURED` branch is exercised with its own gap,
//! and every boundary is checked at the limit, one above it and one below.
use stock_runtime::sla::*;
use stock_runtime::soak::{
    MemorySummary, ResourceGauges, SampleOrigin, SoakCounters, SoakError, SoakSample,
};

const MINUTE: u64 = 60_000_000_000;
const MIB: u64 = 1_048_576;
const IDENTITY: &str = "1234567890abcdef1234567890abcdef1234567890abcdef1234567890abcdef";

fn sample(sequence: u64) -> SoakSample {
    SoakSample {
        origin: SampleOrigin::RecordedHost,
        run_id: "sla-window".into(),
        release_identity: IDENTITY.into(),
        host_fingerprint: "test-host".into(),
        boot_id: "test-boot".into(),
        sequence,
        monotonic_ns: sequence * MINUTE,
        wall_time_ns: 1_000 + sequence as i64 * MINUTE as i64,
        clock_healthy: true,
        rss_bytes: 100 * MIB,
        private_commit_bytes: 200 * MIB,
        gauges: ResourceGauges::default(),
        counters: SoakCounters::default(),
        orphan_count: 0,
        incidents: vec![],
        evidence_refs: vec![format!("soak-sample:sla-window:{sequence}")],
    }
}

fn window(len: u64) -> Vec<SoakSample> {
    (0..len).map(sample).collect()
}

fn find(report: &SlaReport, metric: SlaMetric) -> &SlaVerdict {
    report
        .verdicts
        .iter()
        .find(|verdict| verdict.metric == metric)
        .expect("every metric has exactly one verdict")
}

// ---------------------------------------------------------------- the budget

/// The only numbers `v1` fixes are the four the canon states as zero. Anything
/// else would be a threshold nobody derived.
#[test]
fn v1_fixes_only_the_four_zero_tolerance_counts() {
    let budget = SlaBudget::v1();
    let fixed: Vec<_> = SlaMetric::ALL
        .into_iter()
        .filter(|metric| budget.limit(*metric).is_some())
        .collect();
    assert_eq!(
        fixed,
        vec![
            SlaMetric::DuplicateOrders,
            SlaMetric::Restarts,
            SlaMetric::OrphanCount,
            SlaMetric::ReconcileDivergences,
        ],
        "IMP-90 Acceptance fixes these four at zero and no other number"
    );
    for metric in fixed {
        assert_eq!(budget.limit(metric), Some(0), "{}", metric.code());
    }
}

/// Every metric belongs to exactly one axis, and all six axes are covered.
#[test]
fn every_metric_maps_to_one_of_the_six_axes() {
    let mut seen: Vec<SlaAxis> = SlaMetric::ALL.into_iter().map(SlaMetric::axis).collect();
    seen.sort_unstable();
    seen.dedup();
    assert_eq!(
        seen,
        vec![
            SlaAxis::Position,
            SlaAxis::Reaction,
            SlaAxis::Throughput,
            SlaAxis::Host,
            SlaAxis::Memory,
            SlaAxis::Durability,
        ]
    );
    let codes: Vec<&str> = SlaMetric::ALL.into_iter().map(SlaMetric::code).collect();
    let mut unique = codes.clone();
    unique.sort_unstable();
    unique.dedup();
    assert_eq!(codes.len(), unique.len(), "metric codes must be unique");
}

// -------------------------------------------------- NOT_MEASURED is not PASS

/// An empty window reports nothing rather than failing, and nothing is a pass.
#[test]
fn an_empty_window_measures_nothing() {
    let report = evaluate(&[], &SlaBudget::v1(), &MeasuredMetrics::all(), 42).unwrap();
    assert_eq!(report.samples, 0);
    assert_eq!(report.memory, SlaMemory::default());
    assert_eq!(report.verdicts.len(), SlaMetric::ALL.len());
    for verdict in &report.verdicts {
        assert_eq!(verdict.status, SlaStatus::NotMeasured, "{verdict:?}");
        assert_eq!(verdict.gap, Some(SlaGap::WindowTooShort), "{verdict:?}");
        assert_eq!(verdict.observed, None);
    }
    assert_eq!(report.status(), SlaStatus::NotMeasured);
}

/// One sample is a point, not a window: no p95 and no regression exist.
#[test]
fn a_single_sample_is_too_short_to_regress() {
    let report = evaluate(&window(1), &SlaBudget::v1(), &MeasuredMetrics::all(), 1).unwrap();
    assert_eq!(report.samples, 1);
    assert_eq!(report.memory.rss, None);
    for metric in SlaMetric::ALL {
        assert_eq!(find(&report, metric).gap, Some(SlaGap::WindowTooShort));
    }
}

/// Two samples sharing one instant leave the slope's denominator at zero. That
/// is a measurement gap, not a slope of zero.
#[test]
fn two_samples_at_one_instant_do_not_produce_a_zero_slope() {
    let mut samples = window(2);
    samples[1].monotonic_ns = samples[0].monotonic_ns + 1;
    assert!(MemorySummary::over(&samples, |s| s.rss_bytes).is_some());

    samples[1].monotonic_ns = samples[0].monotonic_ns;
    let refused = evaluate(&samples, &SlaBudget::v1(), &MeasuredMetrics::all(), 1);
    assert!(
        matches!(refused, Err(SoakError::Invalid(_))),
        "a window whose monotonic time does not advance is refused: {refused:?}"
    );
}

/// A counter with no producer is zero for a structural reason, so it cannot
/// pass a zero budget.
#[test]
fn a_counter_without_a_producer_is_not_measured_even_against_a_zero_budget() {
    let measured = MeasuredMetrics::none()
        .with(SlaMetric::RssBytes)
        .with(SlaMetric::PrivateCommitBytes);
    let report = evaluate(&window(10), &SlaBudget::v1(), &measured, 1).unwrap();

    let duplicate = find(&report, SlaMetric::DuplicateOrders);
    assert_eq!(duplicate.status, SlaStatus::NotMeasured);
    assert_eq!(duplicate.gap, Some(SlaGap::NoProducer));
    assert_eq!(duplicate.budget, Some(0), "the budget is still reported");
    assert_eq!(duplicate.observed, None, "nothing was read");
    assert_eq!(
        report.axis_status(SlaAxis::Durability),
        SlaStatus::NotMeasured
    );
}

/// A wired counter at zero against a zero budget is a real pass, and its
/// evidence is the sample that carried the total.
#[test]
fn a_wired_counter_at_zero_passes_with_evidence() {
    let report = evaluate(&window(10), &SlaBudget::v1(), &MeasuredMetrics::all(), 1).unwrap();
    let duplicate = find(&report, SlaMetric::DuplicateOrders);
    assert_eq!(duplicate.status, SlaStatus::Pass);
    assert_eq!(duplicate.observed, Some(0));
    assert_eq!(
        duplicate.evidence_ref.as_deref(),
        Some("soak-sample:sla-window:9"),
        "the run total lives in the last sample"
    );
}

/// A budget the canon has not fixed is `BUDGET_NOT_FIXED`, and the observation
/// is still reported so a benchmark can read it.
#[test]
fn an_unfixed_budget_reports_the_observation_without_a_verdict() {
    let report = evaluate(&window(10), &SlaBudget::v1(), &MeasuredMetrics::all(), 1).unwrap();
    let rss = find(&report, SlaMetric::RssBytes);
    assert_eq!(rss.status, SlaStatus::NotMeasured);
    assert_eq!(rss.gap, Some(SlaGap::BudgetNotFixed));
    assert_eq!(rss.budget, None);
    assert_eq!(rss.observed, Some((100 * MIB) as i64));
    assert!(rss.evidence_ref.is_some());
}

/// `v1` over a clean fully-wired window summarises as `NOT_MEASURED`: four
/// passing counts do not make an SLA statement about latency or memory.
#[test]
fn four_passing_counts_do_not_summarise_as_pass() {
    let report = evaluate(&window(10), &SlaBudget::v1(), &MeasuredMetrics::all(), 1).unwrap();
    assert_eq!(report.status(), SlaStatus::NotMeasured);
    for axis in [
        SlaAxis::Position,
        SlaAxis::Reaction,
        SlaAxis::Throughput,
        SlaAxis::Host,
        SlaAxis::Memory,
        SlaAxis::Durability,
    ] {
        assert_eq!(
            report.axis_status(axis),
            SlaStatus::NotMeasured,
            "{}: DURABILITY too, because WAL bytes and the two deadline budgets              are NOT_FIXED and four passing counts do not cover the axis",
            axis.code()
        );
    }
    for metric in [
        SlaMetric::DuplicateOrders,
        SlaMetric::Restarts,
        SlaMetric::OrphanCount,
        SlaMetric::ReconcileDivergences,
    ] {
        assert_eq!(
            find(&report, metric).status,
            SlaStatus::Pass,
            "{}",
            metric.code()
        );
    }
}

/// A resident set of zero bytes is a failed reading. The memory axis says so
/// instead of passing a zero against any ceiling.
#[test]
fn a_zero_resident_set_is_a_gauge_gap_not_a_passing_zero() {
    let mut samples = window(10);
    samples[4].rss_bytes = 0;
    let budget = SlaBudget {
        max_rss_bytes: Some(1),
        ..SlaBudget::v1()
    };
    let report = evaluate(&samples, &budget, &MeasuredMetrics::all(), 1).unwrap();
    for metric in SlaMetric::ALL
        .into_iter()
        .filter(|m| m.axis() == SlaAxis::Memory)
    {
        let verdict = find(&report, metric);
        assert_eq!(verdict.status, SlaStatus::NotMeasured, "{verdict:?}");
        assert_eq!(verdict.gap, Some(SlaGap::GaugeUnavailable), "{verdict:?}");
    }
    assert_eq!(
        find(&report, SlaMetric::DuplicateOrders).status,
        SlaStatus::Pass,
        "an unrelated axis keeps its verdict"
    );
}

// ------------------------------------------------------------- the boundaries

/// A gauge exactly at its budget passes; one nanosecond over it does not.
#[test]
fn a_gauge_at_its_budget_passes_and_one_over_does_not() {
    let mut samples = window(10);
    for sample in &mut samples {
        sample.gauges.decision_p95_ns = 5_000;
        sample.gauges.decision_p99_ns = 5_000;
    }
    let at = SlaBudget {
        max_host_step_p95_ns: Some(5_000),
        ..SlaBudget::v1()
    };
    let report = evaluate(&samples, &at, &MeasuredMetrics::all(), 1).unwrap();
    let verdict = find(&report, SlaMetric::HostStepP95Ns);
    assert_eq!(verdict.status, SlaStatus::Pass);
    assert_eq!(verdict.observed, Some(5_000));
    assert_eq!(verdict.budget, Some(5_000));

    let under = SlaBudget {
        max_host_step_p95_ns: Some(4_999),
        ..SlaBudget::v1()
    };
    let report = evaluate(&samples, &under, &MeasuredMetrics::all(), 1).unwrap();
    assert_eq!(
        find(&report, SlaMetric::HostStepP95Ns).status,
        SlaStatus::Fail,
        "every sample is over the budget, so the p95 is too"
    );
}

/// One spike the p95 absorbs is a warning. A breach the p95 does not absorb is
/// a failure.
#[test]
fn a_transient_gauge_breach_warns_and_a_sustained_one_fails() {
    let mut samples = window(20);
    for sample in &mut samples {
        sample.gauges.queue_depth = 10;
    }
    samples[7].gauges.queue_depth = 900;
    let budget = SlaBudget {
        max_queue_depth: Some(100),
        ..SlaBudget::v1()
    };
    let report = evaluate(&samples, &budget, &MeasuredMetrics::all(), 1).unwrap();
    let verdict = find(&report, SlaMetric::QueueDepth);
    assert_eq!(verdict.status, SlaStatus::Warn);
    assert_eq!(verdict.observed, Some(900), "the peak is what is reported");
    assert_eq!(
        verdict.evidence_ref.as_deref(),
        Some("soak-sample:sla-window:7"),
        "the evidence is the sample that produced the peak"
    );
    assert_eq!(report.axis_status(SlaAxis::Host), SlaStatus::Warn);
    assert_eq!(
        report.axis_status(SlaAxis::Throughput),
        SlaStatus::NotMeasured,
        "queue depth is the host's own backlog, never whole-universe throughput"
    );

    for sample in &mut samples {
        sample.gauges.queue_depth = 900;
    }
    let report = evaluate(&samples, &budget, &MeasuredMetrics::all(), 1).unwrap();
    assert_eq!(find(&report, SlaMetric::QueueDepth).status, SlaStatus::Fail);
}

/// A duplicate order is never a warning, however rare it is. Counters compare
/// the run total, not a percentile.
#[test]
fn one_duplicate_order_in_a_long_window_still_fails() {
    let mut samples = window(50);
    for sample in samples.iter_mut().skip(49) {
        sample.counters.duplicate_orders = 1;
    }
    let report = evaluate(&samples, &SlaBudget::v1(), &MeasuredMetrics::all(), 1).unwrap();
    let verdict = find(&report, SlaMetric::DuplicateOrders);
    assert_eq!(verdict.status, SlaStatus::Fail);
    assert_eq!(verdict.observed, Some(1));
    assert_eq!(report.status(), SlaStatus::Fail);
    assert_eq!(
        report.failures().map(|v| v.metric).collect::<Vec<_>>(),
        vec![SlaMetric::DuplicateOrders]
    );
}

// ------------------------------------------------------------- slope and drift

/// A rising resident set fails a pinned slope budget, and the 24-hour drift is
/// exactly 24 times the hourly slope.
#[test]
fn linear_growth_fails_the_slope_and_drift_budgets() {
    // 1 MiB per sample, one sample per minute = 60 MiB/hour.
    let mut samples = window(60);
    for (index, sample) in samples.iter_mut().enumerate() {
        sample.rss_bytes = 100 * MIB + index as u64 * MIB;
    }
    let per_hour = 60 * MIB as i64;
    let budget = SlaBudget {
        max_memory_slope_bytes_per_hour: Some(per_hour - 1),
        max_24h_drift_bytes: Some(24 * per_hour),
        ..SlaBudget::v1()
    };
    let report = evaluate(&samples, &budget, &MeasuredMetrics::all(), 1).unwrap();

    let slope = find(&report, SlaMetric::RssSlopeBytesPerHour);
    assert_eq!(slope.status, SlaStatus::Fail);
    assert_eq!(slope.observed, Some(per_hour));

    let drift = find(&report, SlaMetric::Rss24hDriftBytes);
    assert_eq!(drift.status, SlaStatus::Pass, "exactly at the drift budget");
    assert_eq!(drift.observed, Some(24 * per_hour));

    // Private commit is flat, so its own slope passes the same budget.
    assert_eq!(
        find(&report, SlaMetric::PrivateCommitSlopeBytesPerHour).status,
        SlaStatus::Pass
    );
    // Least-squares over an exactly linear series lands within a few ULPs.
    let slope_mib = report.memory.rss.expect("regression").slope_mib_per_hour;
    assert!((slope_mib - 60.0).abs() < 1e-9, "{slope_mib}");
}

/// A shrinking series has a negative slope and passes any non-negative budget;
/// rounding never turns a decline into growth.
#[test]
fn a_falling_series_reports_a_negative_slope() {
    let mut samples = window(60);
    for (index, sample) in samples.iter_mut().enumerate() {
        sample.rss_bytes = 200 * MIB - index as u64 * MIB;
    }
    let budget = SlaBudget {
        max_memory_slope_bytes_per_hour: Some(0),
        ..SlaBudget::v1()
    };
    let report = evaluate(&samples, &budget, &MeasuredMetrics::all(), 1).unwrap();
    let slope = find(&report, SlaMetric::RssSlopeBytesPerHour);
    assert_eq!(slope.status, SlaStatus::Pass);
    assert_eq!(slope.observed, Some(-60 * MIB as i64));
}

/// A fractional slope rounds away from zero, so sub-MiB growth cannot round
/// down into a clean pass against a zero budget.
#[test]
fn fractional_growth_does_not_round_down_into_a_pass() {
    let mut samples = window(4);
    samples[3].rss_bytes += 1;
    let budget = SlaBudget {
        max_memory_slope_bytes_per_hour: Some(0),
        ..SlaBudget::v1()
    };
    let report = evaluate(&samples, &budget, &MeasuredMetrics::all(), 1).unwrap();
    let slope = find(&report, SlaMetric::RssSlopeBytesPerHour);
    assert_eq!(slope.status, SlaStatus::Fail);
    assert!(
        slope.observed.is_some_and(|value| value >= 1),
        "{:?} must not round to zero",
        slope.observed
    );
}

// -------------------------------------------------------------- refusals

/// Samples from two runs are not one window; a slope across the seam would be
/// arithmetic on unrelated processes.
#[test]
fn a_window_stitched_from_two_runs_is_refused() {
    let mut samples = window(4);
    samples[2].run_id = "another-run".into();
    assert!(matches!(
        evaluate(&samples, &SlaBudget::v1(), &MeasuredMetrics::all(), 1),
        Err(SoakError::Invalid(_))
    ));

    let mut samples = window(4);
    samples[2].boot_id = "after-reboot".into();
    assert!(matches!(
        evaluate(&samples, &SlaBudget::v1(), &MeasuredMetrics::all(), 1),
        Err(SoakError::Invalid(_))
    ));

    let mut samples = window(4);
    samples[2].host_fingerprint = "another-host".into();
    assert!(matches!(
        evaluate(&samples, &SlaBudget::v1(), &MeasuredMetrics::all(), 1),
        Err(SoakError::Invalid(_))
    ));

    let mut samples = window(4);
    samples[2].origin = SampleOrigin::OfflineFixture;
    assert!(matches!(
        evaluate(&samples, &SlaBudget::v1(), &MeasuredMetrics::all(), 1),
        Err(SoakError::Invalid(_))
    ));
}

/// Two releases in one window is the same refusal `SoakReport::reduce` makes.
#[test]
fn a_window_spanning_two_releases_is_a_foreign_release() {
    let mut samples = window(4);
    samples[3].release_identity = "b".repeat(64);
    assert_eq!(
        evaluate(&samples, &SlaBudget::v1(), &MeasuredMetrics::all(), 1),
        Err(SoakError::ForeignRelease)
    );
}

/// A negative production instant is refused rather than stored.
#[test]
fn a_negative_generated_at_is_refused() {
    assert!(matches!(
        evaluate(&window(4), &SlaBudget::v1(), &MeasuredMetrics::all(), -1),
        Err(SoakError::Invalid(_))
    ));
}

// --------------------------------------------------------------- the wire

/// The published contract: five keys, in this order, under this schema tag.
#[test]
fn the_published_shape_is_the_documented_contract() {
    let report = evaluate(&window(10), &SlaBudget::v1(), &MeasuredMetrics::all(), 77).unwrap();
    let json = serde_json::to_string(&report).unwrap();
    // Key order is read off the serialized bytes: serde_json::Value sorts its
    // keys, so a Value round trip cannot witness the file's own order.
    assert_in_order(
        &json,
        &["schema", "generated_at_ns", "verdicts", "memory", "samples"],
    );
    let value: serde_json::Value = serde_json::from_str(&json).unwrap();
    let mut keys: Vec<&str> = value
        .as_object()
        .expect("an object")
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort_unstable();
    assert_eq!(
        keys,
        vec!["generated_at_ns", "memory", "samples", "schema", "verdicts"],
        "exactly five top-level keys"
    );
    assert_eq!(value["schema"], SLA_REPORT_SCHEMA);
    assert_eq!(value["generated_at_ns"], 77);
    assert_eq!(value["samples"], 10);
    assert!(report.is_current_schema());

    let verdict = serde_json::to_string(&report.verdicts[0]).unwrap();
    assert_in_order(
        &verdict,
        &[
            "axis",
            "metric",
            "status",
            "observed",
            "budget",
            "gap",
            "evidence_ref",
        ],
    );
    assert_eq!(value["verdicts"][0]["axis"], "POSITION");
    assert_eq!(value["verdicts"][0]["metric"], "POSITION_INTENT_LATENCY_NS");
    assert_eq!(value["verdicts"][0]["status"], "NOT_MEASURED");
    assert_eq!(value["verdicts"][0]["gap"], "NO_PRODUCER");
}

/// Asserts that `keys` appear in this order in the serialized bytes.
fn assert_in_order(json: &str, keys: &[&str]) {
    let mut cursor = 0;
    for key in keys {
        let needle = format!("\"{key}\":");
        let at = json[cursor..]
            .find(&needle)
            .unwrap_or_else(|| panic!("{needle} missing after byte {cursor} of {json}"));
        cursor += at + needle.len();
    }
}

/// Same input, same bytes, and the report survives a round trip. A health
/// surface that re-reads the file must see what was written.
#[test]
fn the_report_is_deterministic_and_round_trips() {
    let samples = window(30);
    let budget = SlaBudget {
        max_rss_bytes: Some(120 * MIB),
        max_host_step_p95_ns: Some(1),
        ..SlaBudget::v1()
    };
    let once = evaluate(&samples, &budget, &MeasuredMetrics::all(), 5).unwrap();
    let twice = evaluate(&samples, &budget, &MeasuredMetrics::all(), 5).unwrap();
    let first = serde_json::to_string(&once).unwrap();
    assert_eq!(first, serde_json::to_string(&twice).unwrap());

    let restored: SlaReport = serde_json::from_str(&first).unwrap();
    assert_eq!(restored, once);
    assert_eq!(serde_json::to_string(&restored).unwrap(), first);
}

/// An unknown key is refused rather than ignored, so a newer writer cannot be
/// read as if it agreed with this build.
#[test]
fn an_unknown_report_key_is_refused() {
    let report = evaluate(&window(4), &SlaBudget::v1(), &MeasuredMetrics::all(), 5).unwrap();
    let mut value = serde_json::to_value(&report).unwrap();
    value["future_axis"] = serde_json::json!(1);
    assert!(serde_json::from_value::<SlaReport>(value).is_err());

    let mut value = serde_json::to_value(&report).unwrap();
    value["verdicts"][0]["future_field"] = serde_json::json!(1);
    assert!(serde_json::from_value::<SlaReport>(value).is_err());
}

/// The measured set is part of the evidence, so it serializes too.
#[test]
fn the_measured_set_round_trips() {
    let measured = MeasuredMetrics::none()
        .with(SlaMetric::WalBytes)
        .with(SlaMetric::RssBytes);
    let json = serde_json::to_string(&measured).unwrap();
    assert_eq!(json, r#"["RSS_BYTES","WAL_BYTES"]"#);
    let restored: MeasuredMetrics = serde_json::from_str(&json).unwrap();
    assert_eq!(restored, measured);
    assert_eq!(
        restored.iter().collect::<Vec<_>>(),
        vec![SlaMetric::RssBytes, SlaMetric::WalBytes]
    );
    assert!(!restored.contains(SlaMetric::QueueDepth));
}

/// Triage order: a failure outranks everything, and an unmeasured axis outranks
/// a passing one.
#[test]
fn not_measured_outranks_pass_and_fail_outranks_everything() {
    assert_eq!(
        SlaStatus::Pass.worst(SlaStatus::NotMeasured),
        SlaStatus::NotMeasured
    );
    assert_eq!(
        SlaStatus::NotMeasured.worst(SlaStatus::Warn),
        SlaStatus::Warn
    );
    assert_eq!(SlaStatus::Warn.worst(SlaStatus::Fail), SlaStatus::Fail);
    assert_eq!(SlaStatus::Fail.worst(SlaStatus::Pass), SlaStatus::Fail);
    for status in [
        SlaStatus::Pass,
        SlaStatus::NotMeasured,
        SlaStatus::Warn,
        SlaStatus::Fail,
    ] {
        assert_eq!(status.worst(status), status);
    }
}

// ------------------------------------------- §2-b axes are three workloads

/// `ARCHITECTURE.md` §2-b names three causal workloads, and a percentile of the
/// host's own service loop is none of them.
///
/// The golden holds the whole rule at once: each of POSITION, REACTION and
/// THROUGHPUT has its own metric, none of those metrics shares a series with
/// another, and none can be talked into a `PASS` — not by declaring it measured,
/// not by a full window, not by a host loop that is comfortably inside its own
/// budget. The host loop reports separately, under its own axis, and says so.
#[test]
fn semantic_sla_axes_are_independent_and_unwired_is_not_measured() {
    let mut samples = window(20);
    for sample in &mut samples {
        // A host loop well inside the v2 budget: 0.1 ms p95, 0.2 ms p99, empty
        // queue. None of this is evidence about the three workloads.
        sample.gauges.decision_p95_ns = 100_000;
        sample.gauges.decision_p99_ns = 200_000;
        sample.gauges.queue_depth = 0;
    }

    // `all()` is the most generous input there is: every metric declared
    // measured by the collector.
    let report = evaluate(&samples, &SlaBudget::v2(), &MeasuredMetrics::all(), 1).unwrap();

    let semantic = [
        (SlaAxis::Position, SlaMetric::PositionIntentLatencyNs),
        (SlaAxis::Reaction, SlaMetric::ReactionLatencyNs),
        (SlaAxis::Throughput, SlaMetric::UniverseScanLatencyNs),
    ];
    for (axis, metric) in semantic {
        let verdict = find(&report, metric);
        assert_eq!(verdict.axis, axis, "{}", metric.code());
        assert_eq!(verdict.status, SlaStatus::NotMeasured, "{verdict:?}");
        assert_eq!(verdict.gap, Some(SlaGap::NoProducer), "{verdict:?}");
        assert_eq!(verdict.observed, None, "nothing observed it");
        assert_eq!(verdict.budget, None, "nothing can be budgeted either");
        assert_eq!(
            report.axis_status(axis),
            SlaStatus::NotMeasured,
            "{} is carried by exactly one metric, and it is unmeasured",
            axis.code()
        );
        assert_eq!(
            report.verdicts.iter().filter(|v| v.axis == axis).count(),
            1,
            "{} must not collect a metric from another workload",
            axis.code()
        );
    }

    // The host loop is measured, passes, and is on its own axis.
    for metric in [
        SlaMetric::HostStepP95Ns,
        SlaMetric::HostStepP99Ns,
        SlaMetric::QueueDepth,
    ] {
        let verdict = find(&report, metric);
        assert_eq!(verdict.axis, SlaAxis::Host, "{}", metric.code());
        assert_eq!(verdict.status, SlaStatus::Pass, "{verdict:?}");
    }
    assert_eq!(report.axis_status(SlaAxis::Host), SlaStatus::Pass);

    // And the whole report still refuses to summarise as PASS while three of its
    // six axes were never observed.
    assert_eq!(report.status(), SlaStatus::NotMeasured);

    // The three share no series with any other metric: giving the host loop a
    // catastrophic reading moves the HOST axis and leaves the three untouched.
    for sample in &mut samples {
        sample.gauges.decision_p95_ns = 10 * 60 * 1_000_000_000;
        sample.gauges.decision_p99_ns = 10 * 60 * 1_000_000_000;
        sample.gauges.queue_depth = 4_096;
    }
    let broken = evaluate(&samples, &SlaBudget::v2(), &MeasuredMetrics::all(), 1).unwrap();
    assert_eq!(broken.axis_status(SlaAxis::Host), SlaStatus::Fail);
    for (axis, metric) in semantic {
        assert_eq!(find(&broken, metric).status, SlaStatus::NotMeasured);
        assert_eq!(broken.axis_status(axis), SlaStatus::NotMeasured);
    }
}

// ------------------------------------------------ v2: the measured budget

const IDLE_BASELINE: &str = include_str!("fixtures/sla_idle_baseline_2026-09-22.json");

/// Exactly what the sampler in `stock-host` declares measured on a Windows host
/// with the process memory API available (no producer for the lake/provider
/// gauges, no deadline-miss producers yet).
fn host_measured() -> MeasuredMetrics {
    MeasuredMetrics::none()
        .with(SlaMetric::HostStepP95Ns)
        .with(SlaMetric::HostStepP99Ns)
        .with(SlaMetric::QueueDepth)
        .with(SlaMetric::WalBytes)
        .with(SlaMetric::Restarts)
        .with(SlaMetric::RssBytes)
        .with(SlaMetric::PrivateCommitBytes)
        .with(SlaMetric::RssSlopeBytesPerHour)
        .with(SlaMetric::PrivateCommitSlopeBytesPerHour)
        .with(SlaMetric::Rss24hDriftBytes)
        .with(SlaMetric::PrivateCommit24hDriftBytes)
}

#[test]
fn v2_pins_the_idle_baseline_budget_and_leaves_day_scale_axes_unfixed() {
    let budget = SlaBudget::v2();
    assert_eq!(budget.max_host_step_p95_ns, Some(10_000_000));
    assert_eq!(budget.max_host_step_p99_ns, Some(25_000_000));
    assert_eq!(budget.max_queue_depth, Some(64));
    assert_eq!(budget.max_rss_bytes, Some(512 * 1024 * 1024));
    assert_eq!(budget.max_private_commit_bytes, Some(512 * 1024 * 1024));
    assert_eq!(budget.max_wal_bytes, Some(64 * 1024 * 1024));
    // Ten minutes cannot fix a day: still declared, not invented.
    assert_eq!(budget.max_memory_slope_bytes_per_hour, None);
    assert_eq!(budget.max_24h_drift_bytes, None);
    // The canon's zero-tolerance counts are unchanged from v1.
    for metric in [
        SlaMetric::DuplicateOrders,
        SlaMetric::Restarts,
        SlaMetric::OrphanCount,
        SlaMetric::ReconcileDivergences,
    ] {
        assert_eq!(budget.limit(metric), Some(0), "{metric:?}");
    }
}

/// The run the budget was pinned from must pass it: eleven real samples from
/// runtime+execd under stockctl (2026-09-22, debug build, idle). Day-scale
/// axes stay NOT_MEASURED because their budget is not fixed, never PASS.
#[test]
fn the_idle_baseline_run_passes_v2_on_every_measured_axis() {
    let samples: Vec<SoakSample> = serde_json::from_str(IDLE_BASELINE).expect("fixture decodes");
    assert_eq!(samples.len(), 11);
    let last = samples.last().unwrap().wall_time_ns;
    let report = evaluate(&samples, &SlaBudget::v2(), &host_measured(), last).unwrap();
    for metric in [
        SlaMetric::HostStepP95Ns,
        SlaMetric::HostStepP99Ns,
        SlaMetric::QueueDepth,
        SlaMetric::RssBytes,
        SlaMetric::PrivateCommitBytes,
        SlaMetric::WalBytes,
        SlaMetric::Restarts,
    ] {
        assert_eq!(find(&report, metric).status, SlaStatus::Pass, "{metric:?}");
    }
    for metric in [
        SlaMetric::RssSlopeBytesPerHour,
        SlaMetric::PrivateCommitSlopeBytesPerHour,
        SlaMetric::Rss24hDriftBytes,
        SlaMetric::PrivateCommit24hDriftBytes,
    ] {
        assert_ne!(find(&report, metric).status, SlaStatus::Pass, "{metric:?}");
    }
}
