//! `plan/OPS.md` OPS-15 runtime SLA verdicts over IMP-90 samples.
//!
//! The goldens are written against one rule: a number nobody compared must not
//! read as a pass. Every `NOT_MEASURED` branch is exercised with its own gap,
//! and every boundary is checked at the limit, one above it and one below.
use std::collections::BTreeMap;

use stock_runtime::sla::*;
use stock_runtime::soak::{
    LatencyHistogram, MemorySummary, ResourceGauges, SampleOrigin, SemanticLatencies, SoakCounters,
    SoakError, SoakSample,
};

const MINUTE: u64 = 60_000_000_000;
const MS: u64 = 1_000_000;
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
        evidence_refs: vec![format!("soak-sample:sla-window:{sequence}")],
    }
}

fn window(len: u64) -> Vec<SoakSample> {
    (0..len).map(sample).collect()
}

/// A histogram of `values`.
fn histogram(values: impl IntoIterator<Item = u64>) -> LatencyHistogram {
    let mut histogram = LatencyHistogram::EMPTY;
    for value in values {
        histogram.record(value);
    }
    histogram
}

/// What a quantile reports for `value`: the top of its bucket.
fn top(value: u64) -> i64 {
    i64::try_from(histogram([value]).p95_ns().expect("one observation")).expect("in range")
}

/// One interval of twenty observations, nineteen at `p95` and one at `p99`, so
/// the 19th smallest is the p95 and the 20th the p99 — each reported as the
/// top of its bucket. Checked here so no golden rests on a fixture that says
/// something else.
fn interval(p95: u64, p99: u64) -> LatencyHistogram {
    let latency = histogram(std::iter::repeat_n(p95, 19).chain([p99]));
    assert_eq!(latency.observations(), 20);
    assert_eq!(
        (latency.p95_ns(), latency.p99_ns()),
        (Some(top(p95) as u64), Some(top(p99) as u64))
    );
    latency
}

/// The four §2-b workload metrics, in report order.
const SEMANTIC: [SlaMetric; 4] = [
    SlaMetric::PositionIntentP95Ns,
    SlaMetric::PositionIntentP99Ns,
    SlaMetric::ReactionP95Ns,
    SlaMetric::ReactionP99Ns,
];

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

/// The published contract: seven keys, in this order, under this schema tag.
#[test]
fn the_published_shape_is_the_documented_contract() {
    let report = evaluate(&window(10), &SlaBudget::v1(), &MeasuredMetrics::all(), 77).unwrap();
    let json = serde_json::to_string(&report).unwrap();
    // Key order is read off the serialized bytes: serde_json::Value sorts its
    // keys, so a Value round trip cannot witness the file's own order.
    assert_in_order(
        &json,
        &[
            "schema",
            "generated_at_ns",
            "verdicts",
            "memory",
            "throughput",
            "stages",
            "samples",
        ],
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
        vec![
            "generated_at_ns",
            "memory",
            "samples",
            "schema",
            "stages",
            "throughput",
            "verdicts"
        ],
        "exactly seven top-level keys"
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
            "latest_breach",
            "producer",
        ],
    );
    assert_eq!(value["schema"], "sla_report.v5");
    // Nothing in this window counted work or timed a stage: null, not zero.
    assert_eq!(value["throughput"], serde_json::Value::Null);
    assert_eq!(value["stages"], serde_json::Value::Null);
    assert_eq!(value["verdicts"][0]["producer"], serde_json::Value::Null);
    assert_eq!(value["verdicts"][0]["latest_breach"], false);
    assert_eq!(value["verdicts"][0]["axis"], "POSITION");
    assert_eq!(value["verdicts"][0]["metric"], "POSITION_INTENT_P95_NS");
    assert_eq!(value["verdicts"][0]["status"], "NOT_MEASURED");
    assert_eq!(value["verdicts"][0]["gap"], "NO_OBSERVATIONS");
    assert_eq!(value["verdicts"][4]["metric"], "UNIVERSE_SCAN_LATENCY_NS");
    assert_eq!(value["verdicts"][4]["gap"], "NO_PRODUCER");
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

// --------------------------------------------------------------- the stages

/// Every stage the window timed, over its intervals' merged histograms: the
/// count, the two quantiles and the maximum (`sla_report.v5`, SB-11), each the
/// top of its bucket, most costly first. The maximum shows the one slow run the
/// quantiles cannot: 99 gate previews at 100 ms and one at 980 ms put both
/// quantiles at 100 ms and the maximum at the top of 980 ms's bucket — which
/// straddles 1 s, so a maximum read against the preview's 1 s errs on the safe
/// side.
#[test]
fn stages_carry_the_merged_quantiles_and_the_maximum() {
    let mut samples = window(4);
    for sample in &mut samples {
        sample.stages = Some(BTreeMap::new());
    }
    samples[1].stages = Some(BTreeMap::from([
        (
            "tick.preview".to_string(),
            histogram(std::iter::repeat_n(100 * MS, 99)),
        ),
        ("tick.commit".to_string(), histogram([2 * MS])),
    ]));
    samples[3].stages = Some(BTreeMap::from([(
        "tick.preview".to_string(),
        histogram([980 * MS]),
    )]));
    let report = evaluate(&samples, &SlaBudget::v3(), &MeasuredMetrics::all(), 1).unwrap();
    let stages = report.stages.as_ref().expect("the window timed stages");
    let at = |value: u64| top(value) as u64;
    assert_eq!(
        stages,
        &vec![
            SlaStage {
                stage: "tick.preview".to_string(),
                observations: 100,
                p95_ns: at(100 * MS),
                p99_ns: at(100 * MS),
                max_ns: at(980 * MS),
                upper_total_ns: 99 * at(100 * MS) + at(980 * MS),
            },
            SlaStage {
                stage: "tick.commit".to_string(),
                observations: 1,
                p95_ns: at(2 * MS),
                p99_ns: at(2 * MS),
                max_ns: at(2 * MS),
                upper_total_ns: at(2 * MS),
            },
        ]
    );
    // 980 ms's bucket reaches over 1 s; the last bucket wholly under it does not.
    assert_eq!(at(980 * MS), 1_006_632_959);
    assert!(at(973_078_527) < 1_000 * MS);
    // The published entry: these six keys, in this order.
    let entry = serde_json::to_string(&stages[0]).unwrap();
    assert_in_order(
        &entry,
        &[
            "stage",
            "observations",
            "p95_ns",
            "p99_ns",
            "max_ns",
            "upper_total_ns",
        ],
    );
    let value: serde_json::Value = serde_json::from_str(&entry).unwrap();
    assert_eq!(value.as_object().expect("an object").len(), 6, "{entry}");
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

/// The host verdicts of a report, for comparing two reports on that axis alone.
fn host_verdicts(report: &SlaReport) -> Vec<SlaVerdict> {
    report
        .verdicts
        .iter()
        .filter(|verdict| verdict.axis == SlaAxis::Host)
        .cloned()
        .collect()
}

/// `ARCHITECTURE.md` §2-b names three causal workloads, and a percentile of the
/// host's own service loop is none of them.
///
/// The golden holds the whole rule at once: POSITION and REACTION each carry
/// exactly their own two metrics and THROUGHPUT its one, none of them shares a
/// series with another or with the host loop, and none can be talked into a
/// `PASS` by anything but its own observations — not by declaring it measured,
/// not by a full window, not by a host loop comfortably inside its budget.
#[test]
fn semantic_sla_axes_are_independent_and_unobserved_is_not_measured() {
    let mut samples = window(20);
    for sample in &mut samples {
        // A host loop well inside the budget: 0.1 ms p95, 0.2 ms p99, empty
        // queue. None of this is evidence about the three workloads.
        sample.gauges.decision_p95_ns = 100_000;
        sample.gauges.decision_p99_ns = 200_000;
        sample.gauges.queue_depth = 0;
    }

    // `all()` is the most generous input there is: every metric declared
    // measured by the collector.
    let report = evaluate(&samples, &SlaBudget::v3(), &MeasuredMetrics::all(), 1).unwrap();

    for (axis, metrics) in [
        (
            SlaAxis::Position,
            vec![
                SlaMetric::PositionIntentP95Ns,
                SlaMetric::PositionIntentP99Ns,
            ],
        ),
        (
            SlaAxis::Reaction,
            vec![SlaMetric::ReactionP95Ns, SlaMetric::ReactionP99Ns],
        ),
    ] {
        assert_eq!(
            report
                .verdicts
                .iter()
                .filter(|v| v.axis == axis)
                .map(|v| v.metric)
                .collect::<Vec<_>>(),
            metrics,
            "{} carries its own two metrics and no other workload's",
            axis.code()
        );
        for metric in metrics {
            let verdict = find(&report, metric);
            assert_eq!(verdict.status, SlaStatus::NotMeasured, "{verdict:?}");
            assert_eq!(verdict.gap, Some(SlaGap::NoObservations), "{verdict:?}");
            assert_eq!(verdict.observed, None, "nothing observed it");
            assert!(verdict.budget.is_some(), "the v3 budget is still reported");
        }
        assert_eq!(report.axis_status(axis), SlaStatus::NotMeasured);
    }
    let throughput = find(&report, SlaMetric::UniverseScanLatencyNs);
    assert_eq!(throughput.axis, SlaAxis::Throughput);
    assert_eq!(throughput.gap, Some(SlaGap::NoProducer), "{throughput:?}");
    assert_eq!(throughput.budget, None, "nothing can be budgeted either");
    assert_eq!(
        report
            .verdicts
            .iter()
            .filter(|v| v.axis == SlaAxis::Throughput)
            .count(),
        1
    );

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

    // A catastrophic host loop moves the HOST axis and leaves the three alone.
    let mut broken_samples = samples.clone();
    for sample in &mut broken_samples {
        sample.gauges.decision_p95_ns = 10 * 60 * 1_000_000_000;
        sample.gauges.decision_p99_ns = 10 * 60 * 1_000_000_000;
        sample.gauges.queue_depth = 4_096;
    }
    let broken = evaluate(
        &broken_samples,
        &SlaBudget::v3(),
        &MeasuredMetrics::all(),
        1,
    )
    .unwrap();
    assert_eq!(broken.axis_status(SlaAxis::Host), SlaStatus::Fail);
    for metric in SEMANTIC {
        assert_eq!(find(&broken, metric).gap, Some(SlaGap::NoObservations));
    }
    assert_eq!(
        broken.axis_status(SlaAxis::Throughput),
        SlaStatus::NotMeasured
    );

    // A timed POSITION moves POSITION alone: REACTION is still unobserved, and
    // the HOST verdicts are exactly the ones the untimed window produced.
    for sample in &mut samples {
        sample.semantic.position = interval(10 * MS, 20 * MS);
    }
    let timed = evaluate(&samples, &SlaBudget::v3(), &MeasuredMetrics::all(), 1).unwrap();
    assert_eq!(timed.axis_status(SlaAxis::Position), SlaStatus::Pass);
    assert_eq!(timed.axis_status(SlaAxis::Reaction), SlaStatus::NotMeasured);
    assert_eq!(host_verdicts(&timed), host_verdicts(&report));
}

// ------------------------------------------- §2-b POSITION and REACTION

/// With a producer declared and a full window, a workload nobody timed is
/// `NOT_MEASURED` with its own gap — never `PASS`, never a latency of zero.
/// One observed interval anywhere is the next boundary: then it is compared.
#[test]
fn a_workload_nobody_timed_is_not_measured_and_one_interval_is_enough() {
    let report = evaluate(&window(10), &SlaBudget::v3(), &MeasuredMetrics::all(), 1).unwrap();
    for (metric, limit) in
        SEMANTIC
            .into_iter()
            .zip([100_000_000, 250_000_000, 1_000_000_000, 2_000_000_000])
    {
        let verdict = find(&report, metric);
        assert_eq!(verdict.status, SlaStatus::NotMeasured, "{verdict:?}");
        assert_eq!(verdict.gap, Some(SlaGap::NoObservations), "{verdict:?}");
        assert_eq!(verdict.observed, None);
        assert_eq!(verdict.budget, Some(limit), "{}", metric.code());
        assert_eq!(verdict.evidence_ref, None);
        assert!(!verdict.latest_breach);
    }

    let mut samples = window(10);
    samples[4].semantic.position = interval(MS, MS);
    let report = evaluate(&samples, &SlaBudget::v3(), &MeasuredMetrics::all(), 1).unwrap();
    let verdict = find(&report, SlaMetric::PositionIntentP95Ns);
    assert_eq!(verdict.status, SlaStatus::Pass);
    assert_eq!(verdict.observed, Some(top(MS)), "the top of 1 ms's bucket");
    assert_eq!(
        verdict.evidence_ref.as_deref(),
        Some("soak-sample:sla-window:4"),
        "the evidence is the interval that carried the observation"
    );
    assert_eq!(
        report.axis_status(SlaAxis::Reaction),
        SlaStatus::NotMeasured
    );
}

/// Each budget passes the last bucket wholly inside it and fails the next one;
/// a duration equal to the budget sits in the bucket that straddles it and
/// fails, because a quantile reports the top of its bucket and never less than
/// the truth. A breach of one quantile leaves the other alone.
#[test]
fn each_semantic_budget_turns_at_the_bucket_that_straddles_it() {
    let budget = SlaBudget::v3();
    let report_for = |position: LatencyHistogram, reaction: LatencyHistogram| {
        let mut samples = window(10);
        for sample in &mut samples {
            sample.semantic = SemanticLatencies {
                position: position.clone(),
                reaction: reaction.clone(),
            };
        }
        evaluate(&samples, &budget, &MeasuredMetrics::all(), 1).unwrap()
    };
    let quiet = || interval(MS, MS);
    let status = |report: &SlaReport, metric| find(report, metric).status;

    // POSITION p95 = 100 ms: [96 468 992, 100 663 295] straddles it.
    let inside = report_for(interval(96_468_991, 96_468_991), quiet());
    assert_eq!(
        status(&inside, SlaMetric::PositionIntentP95Ns),
        SlaStatus::Pass
    );
    assert_eq!(
        find(&inside, SlaMetric::PositionIntentP95Ns).observed,
        Some(96_468_991)
    );
    for over in [96_468_992, 100 * MS] {
        let report = report_for(interval(over, over), quiet());
        let verdict = find(&report, SlaMetric::PositionIntentP95Ns);
        assert_eq!(verdict.status, SlaStatus::Fail, "{over}");
        assert_eq!(verdict.observed, Some(100_663_295), "{over}");
        assert_eq!(
            status(&report, SlaMetric::PositionIntentP99Ns),
            SlaStatus::Pass
        );
    }

    // POSITION p99 = 250 ms: [243 269 632, 251 658 239] straddles it.
    let inside = report_for(interval(50 * MS, 243_269_631), quiet());
    assert_eq!(
        status(&inside, SlaMetric::PositionIntentP99Ns),
        SlaStatus::Pass
    );
    let over = report_for(interval(50 * MS, 243_269_632), quiet());
    assert_eq!(
        status(&over, SlaMetric::PositionIntentP99Ns),
        SlaStatus::Fail
    );
    assert_eq!(
        status(&over, SlaMetric::PositionIntentP95Ns),
        SlaStatus::Pass
    );

    // REACTION p95 = 1 s: [973 078 528, 1 006 632 959] straddles it.
    let inside = report_for(quiet(), interval(973_078_527, 973_078_527));
    assert_eq!(status(&inside, SlaMetric::ReactionP95Ns), SlaStatus::Pass);
    let over = report_for(quiet(), interval(973_078_528, 973_078_528));
    assert_eq!(status(&over, SlaMetric::ReactionP95Ns), SlaStatus::Fail);
    assert_eq!(status(&over, SlaMetric::ReactionP99Ns), SlaStatus::Pass);
    assert_eq!(
        over.axis_status(SlaAxis::Position),
        SlaStatus::Pass,
        "a REACTION breach is not a POSITION one"
    );

    // REACTION p99 = 2 s: [1 946 157 056, 2 013 265 919] straddles it.
    let inside = report_for(quiet(), interval(500 * MS, 1_946_157_055));
    assert_eq!(status(&inside, SlaMetric::ReactionP99Ns), SlaStatus::Pass);
    let over = report_for(quiet(), interval(500 * MS, 1_946_157_056));
    assert_eq!(status(&over, SlaMetric::ReactionP99Ns), SlaStatus::Fail);
    assert_eq!(status(&over, SlaMetric::ReactionP95Ns), SlaStatus::Pass);
}

/// An interval nobody timed is skipped, not read as zero: one slow interval
/// among nineteen quiet ones is the whole observed window, and it fails.
#[test]
fn unobserved_intervals_do_not_dilute_a_breach() {
    let mut samples = window(20);
    samples[7].semantic.position = interval(150 * MS, 150 * MS);
    let report = evaluate(&samples, &SlaBudget::v3(), &MeasuredMetrics::all(), 1).unwrap();
    let verdict = find(&report, SlaMetric::PositionIntentP95Ns);
    assert_eq!(verdict.status, SlaStatus::Fail, "{verdict:?}");
    assert_eq!(verdict.observed, Some(top(150 * MS)));
    assert_eq!(
        verdict.evidence_ref.as_deref(),
        Some("soak-sample:sla-window:7")
    );
}

/// The window is judged on its observations, not on its intervals. Nineteen
/// intervals of ten fast observations and one interval of slow ones: with ten
/// slow observations the window's p95 is still fast (a WARN for the slow
/// interval), with eleven it is slow and the window fails. A burst of a
/// thousand slow observations fails however many quiet intervals surround it
/// — a percentile of per-interval percentiles would have called it a warning.
#[test]
fn a_burst_is_weighed_by_its_observations_not_by_its_interval() {
    let fast = 50 * MS;
    let slow = 150 * MS;
    let window_with = |slow_observations: usize| {
        let mut samples = window(20);
        for sample in &mut samples {
            sample.semantic.position = histogram(std::iter::repeat_n(fast, 10));
        }
        samples[12].semantic.position = histogram(std::iter::repeat_n(slow, slow_observations));
        evaluate(&samples, &SlaBudget::v3(), &MeasuredMetrics::all(), 1).unwrap()
    };

    // 190 fast + 10 slow: rank ⌈0.95 · 200⌉ = 190 is fast.
    let absorbed = window_with(10);
    let verdict = find(&absorbed, SlaMetric::PositionIntentP95Ns);
    assert_eq!(verdict.status, SlaStatus::Warn, "{verdict:?}");
    assert_eq!(verdict.observed, Some(top(fast)), "the window's own p95");
    assert_eq!(
        verdict.evidence_ref.as_deref(),
        Some("soak-sample:sla-window:12"),
        "the evidence is the interval that broke the budget"
    );

    // 190 fast + 11 slow: rank ⌈0.95 · 201⌉ = 191 is slow.
    let broken = window_with(11);
    let verdict = find(&broken, SlaMetric::PositionIntentP95Ns);
    assert_eq!(verdict.status, SlaStatus::Fail, "{verdict:?}");
    assert_eq!(verdict.observed, Some(top(slow)));

    // The burst.
    let burst = window_with(1_000);
    assert_eq!(
        find(&burst, SlaMetric::PositionIntentP95Ns).status,
        SlaStatus::Fail
    );
}

/// A breach the window's observations absorb is a warning; one they do not
/// absorb is a failure.
#[test]
fn a_transient_semantic_breach_warns_and_a_sustained_one_fails() {
    let mut samples = window(20);
    for sample in &mut samples {
        sample.semantic.reaction = interval(500 * MS, 500 * MS);
    }
    samples[3].semantic.reaction = interval(1_500 * MS, 1_500 * MS);
    let report = evaluate(&samples, &SlaBudget::v3(), &MeasuredMetrics::all(), 1).unwrap();
    let verdict = find(&report, SlaMetric::ReactionP95Ns);
    assert_eq!(verdict.status, SlaStatus::Warn, "{verdict:?}");
    assert_eq!(
        verdict.observed,
        Some(top(500 * MS)),
        "the window's p95 held"
    );
    assert_eq!(
        verdict.evidence_ref.as_deref(),
        Some("soak-sample:sla-window:3"),
        "the interval that did not"
    );

    for sample in &mut samples {
        sample.semantic.reaction = interval(1_500 * MS, 1_500 * MS);
    }
    let report = evaluate(&samples, &SlaBudget::v3(), &MeasuredMetrics::all(), 1).unwrap();
    assert_eq!(
        find(&report, SlaMetric::ReactionP95Ns).status,
        SlaStatus::Fail
    );
}

/// `IN-0097`: "PM/execution deadline 초과는 평균이 좋아도 FAIL". Zero misses
/// pass; one miss of either kind fails the report while every latency is well
/// inside its budget.
#[test]
fn one_deadline_miss_fails_however_good_the_latency() {
    let mut samples = window(20);
    for sample in &mut samples {
        sample.semantic = SemanticLatencies {
            position: interval(MS, 2 * MS),
            reaction: interval(10 * MS, 20 * MS),
        };
    }
    let budget = SlaBudget::v3();
    let clean = evaluate(&samples, &budget, &MeasuredMetrics::all(), 1).unwrap();
    for metric in [
        SlaMetric::PmDeadlineMisses,
        SlaMetric::ExecutionDeadlineMisses,
    ] {
        let verdict = find(&clean, metric);
        assert_eq!(verdict.status, SlaStatus::Pass, "{verdict:?}");
        assert_eq!((verdict.observed, verdict.budget), (Some(0), Some(0)));
    }
    assert_eq!(clean.axis_status(SlaAxis::Position), SlaStatus::Pass);
    assert_eq!(clean.axis_status(SlaAxis::Reaction), SlaStatus::Pass);

    for metric in [
        SlaMetric::PmDeadlineMisses,
        SlaMetric::ExecutionDeadlineMisses,
    ] {
        let mut missed = samples.clone();
        // Cumulative counters: the run total lives in the last sample.
        let total = &mut missed[19].counters;
        match metric {
            SlaMetric::PmDeadlineMisses => total.pm_deadline_misses = 1,
            _ => total.execution_deadline_misses = 1,
        }
        let report = evaluate(&missed, &budget, &MeasuredMetrics::all(), 1).unwrap();
        let verdict = find(&report, metric);
        assert_eq!(verdict.status, SlaStatus::Fail, "{verdict:?}");
        assert_eq!(verdict.observed, Some(1));
        assert_eq!(report.status(), SlaStatus::Fail);
        assert_eq!(
            report.failures().map(|v| v.metric).collect::<Vec<_>>(),
            vec![metric],
            "the deadline count is the only failure"
        );
        assert_eq!(report.axis_status(SlaAxis::Position), SlaStatus::Pass);
    }
}

// -------------------------------------------------- the latest interval

/// `latest_breach` says whether the most recent interval itself breaks the
/// budget — the input an alert needs to tell a cause still happening from one
/// the 24-hour window only remembers.
#[test]
fn latest_breach_is_the_latest_interval_on_its_own() {
    let budget = SlaBudget {
        max_queue_depth: Some(100),
        ..SlaBudget::v3()
    };
    let breach = |samples: &[SoakSample], metric| {
        find(
            &evaluate(samples, &budget, &MeasuredMetrics::all(), 1).unwrap(),
            metric,
        )
        .latest_breach
    };

    // A level: its latest reading, whatever the window's peak.
    let mut samples = window(20);
    for sample in &mut samples {
        sample.gauges.queue_depth = 10;
    }
    samples[5].gauges.queue_depth = 900;
    assert!(
        !breach(&samples, SlaMetric::QueueDepth),
        "an old spike is remembered, not current"
    );
    samples[19].gauges.queue_depth = 101;
    assert!(breach(&samples, SlaMetric::QueueDepth));
    samples[19].gauges.queue_depth = 100;
    assert!(!breach(&samples, SlaMetric::QueueDepth), "at the budget");

    // A cumulative count: only if it rose in the latest interval.
    let mut samples = window(20);
    samples[19].counters.duplicate_orders = 1;
    assert!(breach(&samples, SlaMetric::DuplicateOrders), "0 → 1 now");
    let mut samples = window(20);
    for sample in samples.iter_mut().skip(10) {
        sample.counters.duplicate_orders = 1;
    }
    assert!(
        !breach(&samples, SlaMetric::DuplicateOrders),
        "one duplicate an hour ago is still failing the window, and is not new"
    );
    samples[19].counters.duplicate_orders = 2;
    assert!(breach(&samples, SlaMetric::DuplicateOrders), "1 → 2 now");

    // Orphans are observed afresh at every sample: still there is still a breach.
    let mut samples = window(20);
    for sample in samples.iter_mut().skip(10) {
        sample.orphan_count = 1;
    }
    assert!(breach(&samples, SlaMetric::OrphanCount));

    // A latency: the latest interval's own quantile; an interval nobody timed
    // says nothing.
    let mut samples = window(20);
    samples[3].semantic.position = interval(150 * MS, 150 * MS);
    assert!(!breach(&samples, SlaMetric::PositionIntentP95Ns));
    samples[19].semantic.position = interval(150 * MS, 150 * MS);
    assert!(breach(&samples, SlaMetric::PositionIntentP95Ns));

    // A slope has no interval of its own.
    let mut samples = window(60);
    for (index, sample) in samples.iter_mut().enumerate() {
        sample.rss_bytes = 100 * MIB + index as u64 * MIB;
    }
    let slope_budget = SlaBudget {
        max_memory_slope_bytes_per_hour: Some(0),
        ..SlaBudget::v3()
    };
    let report = evaluate(&samples, &slope_budget, &MeasuredMetrics::all(), 1).unwrap();
    let slope = find(&report, SlaMetric::RssSlopeBytesPerHour);
    assert_eq!(slope.status, SlaStatus::Fail);
    assert!(!slope.latest_breach);
}

// ------------------------------------------------------------ an unread WAL

/// A WAL size the collector could not read is a gap for the whole window, not
/// a zero that passes; a real zero (no WAL file) passes.
#[test]
fn an_unread_wal_is_a_gauge_gap_not_a_passing_zero() {
    let mut samples = window(10);
    let report = evaluate(&samples, &SlaBudget::v3(), &MeasuredMetrics::all(), 1).unwrap();
    let wal = find(&report, SlaMetric::WalBytes);
    assert_eq!(wal.status, SlaStatus::Pass, "a real zero");
    assert_eq!(wal.observed, Some(0));

    samples[6].gauges.wal_bytes = None;
    let report = evaluate(&samples, &SlaBudget::v3(), &MeasuredMetrics::all(), 1).unwrap();
    let wal = find(&report, SlaMetric::WalBytes);
    assert_eq!(wal.status, SlaStatus::NotMeasured, "{wal:?}");
    assert_eq!(wal.gap, Some(SlaGap::GaugeUnavailable));
    assert_eq!(wal.observed, None);
}

// ------------------------------------------ v2 and v3: the declared budgets

const IDLE_BASELINE: &str = include_str!("fixtures/sla_idle_baseline_2026-09-22.json");

/// The 2026-09-22 recording, read with explicit statements added: its
/// intervals timed neither §2-b workload, and nothing counted its work or
/// timed a stage (`throughput` and `stages` are `null`: not produced).
///
/// That statement is exact — nothing could time them when it was recorded —
/// and it is made here, in the golden, on purpose. The row shape itself refuses
/// the recording as stored (`golden_soak_semantic.rs`), because a row without
/// `semantic` does not say "nothing was observed" and the decoder will not say
/// it on the row's behalf. Its WAL readings are numbers and read as such.
fn idle_baseline_without_semantic_observations() -> Vec<SoakSample> {
    let mut rows: Vec<serde_json::Value> = serde_json::from_str(IDLE_BASELINE).expect("JSON");
    let unobserved = serde_json::to_value(SemanticLatencies::UNOBSERVED).expect("serialize");
    for row in &mut rows {
        let previous = row
            .as_object_mut()
            .expect("a row is an object")
            .insert("semantic".into(), unobserved.clone());
        assert_eq!(previous, None, "the recording predates the field");
        for field in ["throughput", "stages"] {
            let previous = row
                .as_object_mut()
                .expect("a row is an object")
                .insert(field.into(), serde_json::Value::Null);
            assert_eq!(previous, None, "the recording predates {field}");
        }
    }
    serde_json::from_value(serde_json::Value::Array(rows)).expect("the stated rows decode")
}

/// The gauges the 2026-09-22 recording carries real readings for. Which
/// metrics the host collector declares measured is pinned against
/// `Sampler::measured()` itself, in `stock-host` `tests/observability.rs`,
/// rather than against a copy of it here.
fn recorded_gauges() -> MeasuredMetrics {
    MeasuredMetrics::none()
        .with(SlaMetric::HostStepP95Ns)
        .with(SlaMetric::HostStepP99Ns)
        .with(SlaMetric::QueueDepth)
        .with(SlaMetric::WalBytes)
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
    // The workload latencies and the deadline counts are v3's.
    for metric in SEMANTIC.into_iter().chain([
        SlaMetric::PmDeadlineMisses,
        SlaMetric::ExecutionDeadlineMisses,
    ]) {
        assert_eq!(budget.limit(metric), None, "{metric:?}");
    }
}

/// `v3` is `v2` plus the four declared workload priors and the two zero
/// deadline counts — and nothing else moves.
#[test]
fn v3_is_v2_plus_the_workload_priors_and_zero_deadline_misses() {
    let budget = SlaBudget::v3();
    assert_eq!(budget.max_position_intent_p95_ns, Some(100_000_000));
    assert_eq!(budget.max_position_intent_p99_ns, Some(250_000_000));
    assert_eq!(budget.max_reaction_p95_ns, Some(1_000_000_000));
    assert_eq!(budget.max_reaction_p99_ns, Some(2_000_000_000));
    assert_eq!(budget.max_pm_deadline_misses, Some(0));
    assert_eq!(budget.max_execution_deadline_misses, Some(0));
    assert_eq!(
        SlaBudget {
            max_position_intent_p95_ns: None,
            max_position_intent_p99_ns: None,
            max_reaction_p95_ns: None,
            max_reaction_p99_ns: None,
            max_pm_deadline_misses: None,
            max_execution_deadline_misses: None,
            ..budget
        },
        SlaBudget::v2(),
        "every other limit is v2's"
    );
    assert_eq!(
        budget.limit(SlaMetric::UniverseScanLatencyNs),
        None,
        "THROUGHPUT is still not budgeted: nothing times it"
    );
}

/// The run the v2 budget was pinned from must pass it on every host gauge,
/// under v2 and under v3 alike: eleven real samples from runtime+execd under
/// stockctl (2026-09-22, debug build, idle). Day-scale axes stay NOT_MEASURED
/// because their budget is not fixed, never PASS. What the production
/// collector says about the rest of the report is its own golden
/// (`stock-host` `tests/observability.rs`).
#[test]
fn the_idle_baseline_run_passes_every_host_gauge_under_v2_and_v3() {
    let samples = idle_baseline_without_semantic_observations();
    assert_eq!(samples.len(), 11);
    let last = samples.last().unwrap().wall_time_ns;
    let v2 = evaluate(&samples, &SlaBudget::v2(), &recorded_gauges(), last).unwrap();
    let report = evaluate(&samples, &SlaBudget::v3(), &recorded_gauges(), last).unwrap();
    for metric in [
        SlaMetric::HostStepP95Ns,
        SlaMetric::HostStepP99Ns,
        SlaMetric::QueueDepth,
        SlaMetric::RssBytes,
        SlaMetric::PrivateCommitBytes,
        SlaMetric::WalBytes,
    ] {
        assert_eq!(find(&report, metric).status, SlaStatus::Pass, "{metric:?}");
        assert_eq!(find(&report, metric), find(&v2, metric), "{metric:?}");
    }
    for metric in [
        SlaMetric::RssSlopeBytesPerHour,
        SlaMetric::PrivateCommitSlopeBytesPerHour,
        SlaMetric::Rss24hDriftBytes,
        SlaMetric::PrivateCommit24hDriftBytes,
    ] {
        assert_ne!(find(&report, metric).status, SlaStatus::Pass, "{metric:?}");
    }
    assert_eq!(report.status(), SlaStatus::NotMeasured);
}
