//! `ARCHITECTURE.md` §2-b POSITION/REACTION latency in the IMP-90 sample row
//! (`plan/OPS.md` OPS-15, `plan/impl/IMP-90-FAULT-SOAK.md` §11).
//!
//! Four rules, each pinned at its boundary and at the step past it:
//!
//! * **Every observation counts.** An interval's latency is a histogram of all
//!   of it; nothing is dropped however many observations arrive, so the count
//!   and the quantiles always describe the same set.
//! * **The bucket rule is fixed and on the safe side.** Below 32 ns every
//!   duration is its own bucket; above, sixteen buckets per power of two, so a
//!   quantile reports the top of its bucket — never below the truth, and less
//!   than 1/16 above it.
//! * **Intervals merge in any order.** A window's quantile is the quantile of
//!   the merged histograms, whatever order they are merged in.
//! * **The row states it or is refused.** A sample without `semantic`, or with
//!   a histogram that contradicts itself, does not decode.
use stock_runtime::soak::{
    LATENCY_HISTOGRAM_LAYOUT, LatencyHistogram, LatencyRing, Quantile, ResourceGauges,
    SampleOrigin, SemanticLatencies, SoakCounters, SoakError, SoakSample,
};

const IDENTITY: &str = "1234567890abcdef1234567890abcdef1234567890abcdef1234567890abcdef";
const IDLE_BASELINE: &str = include_str!("fixtures/sla_idle_baseline_2026-09-22.json");

fn sample(sequence: u64, semantic: SemanticLatencies) -> SoakSample {
    SoakSample {
        origin: SampleOrigin::RecordedHost,
        run_id: "semantic-run".into(),
        release_identity: IDENTITY.into(),
        host_fingerprint: "test-host".into(),
        boot_id: "test-boot".into(),
        sequence,
        monotonic_ns: sequence * 60_000_000_000,
        wall_time_ns: 1_000 + sequence as i64 * 60_000_000_000,
        clock_healthy: true,
        rss_bytes: 1_048_576,
        private_commit_bytes: 1_048_576,
        gauges: ResourceGauges::default(),
        semantic,
        counters: SoakCounters::default(),
        throughput: None,
        stages: None,
        orphan_count: 0,
        incidents: vec![],
        evidence_refs: vec![format!("soak-sample:semantic-run:{sequence}")],
    }
}

/// A histogram of `values`, recorded in the given order.
fn histogram(values: impl IntoIterator<Item = u64>) -> LatencyHistogram {
    let mut histogram = LatencyHistogram::EMPTY;
    for value in values {
        histogram.record(value);
    }
    histogram
}

/// `(lowest, highest)` of the one bucket `value` falls in.
fn bucket(value: u64) -> (u64, u64) {
    let (lower, upper, count) = histogram([value]).buckets().next().expect("one bucket");
    assert_eq!(count, 1);
    (lower, upper)
}

// ------------------------------------------------------------ the bucket rule

/// Below 32 ns every duration is exact; from 32 on, a power of two is cut into
/// sixteen equal buckets.
#[test]
fn small_durations_are_exact_and_larger_ones_share_sixteen_buckets_per_octave() {
    for value in 0..32 {
        assert_eq!(bucket(value), (value, value), "{value} ns is exact");
    }
    // [32, 64): sixteen buckets two wide; [64, 128): four wide.
    assert_eq!(bucket(32), (32, 33));
    assert_eq!(bucket(33), (32, 33));
    assert_eq!(bucket(34), (34, 35));
    assert_eq!(bucket(63), (62, 63));
    assert_eq!(bucket(64), (64, 67));
    assert_eq!(bucket(127), (124, 127));
    assert_eq!(bucket(128), (128, 135));
    // The top bucket ends at the largest duration there is.
    assert_eq!(bucket(u64::MAX).1, u64::MAX);
    assert_eq!(bucket(u64::MAX).0, 31 << 59);
}

/// A reported quantile is never below the truth and less than 1/16 above it —
/// inside the 2^(1/8) ≈ 9.05 % the layout promises.
#[test]
fn a_bucket_top_overstates_a_duration_by_less_than_one_sixteenth() {
    let mut value = 1_u64;
    let mut checked = 0;
    while value < u64::MAX / 3 {
        for probe in [value - 1, value, value + 1, value + value / 2] {
            let (lower, upper) = bucket(probe);
            assert!(
                lower <= probe && probe <= upper,
                "{probe} outside [{lower}, {upper}]"
            );
            if probe >= 32 {
                assert!(
                    u128::from(upper - probe) * 16 < u128::from(probe),
                    "{probe} reported as {upper}"
                );
            } else {
                assert_eq!(upper, probe);
            }
            checked += 1;
        }
        value = value * 3 + 1;
    }
    assert!(checked > 100, "the sweep ran: {checked}");
}

/// The budgets of `SlaBudget::v3` sit inside buckets; the last bucket wholly
/// inside each budget and the one that straddles it are pinned here, because
/// they are where a verdict turns.
#[test]
fn the_v3_budgets_fall_inside_these_buckets() {
    for (budget, straddling, last_inside) in [
        (100_000_000, (96_468_992, 100_663_295), 96_468_991),
        (250_000_000, (243_269_632, 251_658_239), 243_269_631),
        (1_000_000_000, (973_078_528, 1_006_632_959), 973_078_527),
        (2_000_000_000, (1_946_157_056, 2_013_265_919), 1_946_157_055),
    ] {
        assert_eq!(bucket(budget), straddling, "{budget}");
        assert_eq!(bucket(last_inside).1, last_inside, "{budget}");
        assert_eq!(bucket(last_inside + 1), straddling, "{budget}");
    }
}

// ---------------------------------------------------------------- quantiles

/// Nearest rank over every observation, whatever order they arrived in; an
/// empty interval has no quantile.
#[test]
fn quantiles_are_nearest_rank_over_every_observation() {
    assert_eq!(LatencyHistogram::EMPTY.observations(), 0);
    assert_eq!(LatencyHistogram::EMPTY.p95_ns(), None);
    assert_eq!(LatencyHistogram::EMPTY.p99_ns(), None);
    assert!(LatencyHistogram::EMPTY.is_empty());

    let ascending = histogram(1..=100);
    let descending = histogram((1..=100).rev());
    // 37 is coprime with 100, so this visits every value exactly once.
    let strided = histogram((0..100).map(|i| (i * 37) % 100 + 1));
    assert_eq!(ascending, descending);
    assert_eq!(ascending, strided);
    assert_eq!(ascending.observations(), 100);
    // The 95th of 100 is 95, the top of bucket [92, 95]; the 99th is 99, the
    // top of [96, 99].
    assert_eq!(ascending.p95_ns(), Some(95));
    assert_eq!(ascending.p99_ns(), Some(99));

    // Below twenty observations the nearest-rank p95 is the largest: a small
    // interval is judged by its worst observation.
    let small = histogram([3, 9, 4]);
    assert_eq!(small.quantile(Quantile::P95), Some(9));
    assert_eq!(small.quantile(Quantile::P99), Some(9));
}

/// Nothing is dropped: 41 slow observations among 4 056 fast ones set the p99,
/// and one more fast observation — the one a 4 096-entry ring would have made
/// room for by forgetting a slow one — leaves it where it is.
#[test]
fn slow_observations_are_never_forgotten_to_make_room() {
    let slow = 10_000_000_000_u64;
    let fast = 1_000_000_u64;
    for extra in [0, 1, 2] {
        let mut interval = histogram(std::iter::repeat_n(slow, 41));
        for _ in 0..4_055 + extra {
            interval.record(fast);
        }
        assert_eq!(interval.observations(), 4_096 + extra);
        // p99 rank = n − ⌊n / 100⌋; with 41 slow at the top it is a slow one.
        assert_eq!(interval.p99_ns(), Some(bucket(slow).1), "extra {extra}");
    }
}

/// The maximum is the top of the highest non-empty bucket, on the quantiles'
/// rule: never below the slowest observation and less than 1/16 above it. One
/// slow observation among thousands is the maximum while the p99 stays fast;
/// merging keeps the slowest in any order; an interval nobody timed has none.
#[test]
fn the_maximum_is_the_top_of_the_highest_bucket() {
    assert_eq!(LatencyHistogram::EMPTY.max_ns(), None);
    // Exact below 32 ns.
    assert_eq!(histogram([3, 9, 4]).max_ns(), Some(9));
    // 100 falls in [100, 103]: the top, not the value.
    assert_eq!(bucket(100), (100, 103));
    assert_eq!(histogram(1..=100).max_ns(), Some(103));
    assert_eq!(histogram([u64::MAX]).max_ns(), Some(u64::MAX));

    let slow = 10_000_000_000_u64;
    let fast = 1_000_000_u64;
    let mut interval = histogram(std::iter::repeat_n(fast, 4_096));
    interval.record(slow);
    assert_eq!(interval.p99_ns(), Some(bucket(fast).1));
    assert_eq!(interval.max_ns(), Some(bucket(slow).1));

    let a = histogram([5, 50, 500]);
    let b = histogram([7, 9_999_999_999]);
    let mut ab = a.clone();
    ab.merge(&b);
    let mut ba = b;
    ba.merge(&a);
    assert_eq!(ab.max_ns(), Some(bucket(9_999_999_999).1));
    assert_eq!(ab.max_ns(), ba.max_ns());
    let mut with_empty = ab.clone();
    with_empty.merge(&LatencyHistogram::EMPTY);
    assert_eq!(with_empty.max_ns(), ab.max_ns());
}

// ---------------------------------------------------------------- merging

/// Merging is order-free and equals recording everything into one histogram.
#[test]
fn merging_is_order_free_and_equals_one_recording() {
    let a = histogram([5, 50, 500, 5_000_000]);
    let b = histogram([7, 70, 700_000]);
    let c = histogram([5, 9_999_999_999]);
    let merged = |order: [&LatencyHistogram; 3]| {
        let mut window = LatencyHistogram::EMPTY;
        for part in order {
            window.merge(part);
        }
        window
    };
    let abc = merged([&a, &b, &c]);
    assert_eq!(abc, merged([&c, &a, &b]));
    assert_eq!(abc, merged([&b, &c, &a]));
    assert_eq!(
        abc,
        histogram([5, 50, 500, 5_000_000, 7, 70, 700_000, 5, 9_999_999_999])
    );
    assert_eq!(abc.observations(), 9);
    let mut with_empty = abc.clone();
    with_empty.merge(&LatencyHistogram::EMPTY);
    assert_eq!(with_empty, abc, "an interval nobody timed adds nothing");
}

// ------------------------------------------------------------------ the wire

/// A histogram round-trips as its layout, total and non-empty buckets.
#[test]
fn a_histogram_round_trips_in_its_documented_shape() {
    let interval = histogram([3, 3, 40, 1_000]);
    let json = serde_json::to_string(&interval).unwrap();
    assert_eq!(
        json,
        format!(
            r#"{{"layout":"{LATENCY_HISTOGRAM_LAYOUT}","observations":4,"buckets":[[3,2],[40,1],[992,1]]}}"#
        )
    );
    assert_eq!(
        serde_json::from_str::<LatencyHistogram>(&json).unwrap(),
        interval
    );
    let empty = serde_json::to_string(&LatencyHistogram::EMPTY).unwrap();
    assert_eq!(
        empty,
        format!(r#"{{"layout":"{LATENCY_HISTOGRAM_LAYOUT}","observations":0,"buckets":[]}}"#)
    );
    assert_eq!(
        serde_json::from_str::<LatencyHistogram>(&empty).unwrap(),
        LatencyHistogram::EMPTY
    );
}

/// A histogram that contradicts itself is refused at the door, each way on its
/// own.
#[test]
fn a_self_contradicting_histogram_is_refused() {
    let layout = LATENCY_HISTOGRAM_LAYOUT;
    let good = format!(r#"{{"layout":"{layout}","observations":3,"buckets":[[3,2],[40,1]]}}"#);
    assert!(serde_json::from_str::<LatencyHistogram>(&good).is_ok());
    for (json, why) in [
        (
            r#"{"layout":"log2_sub8.v1","observations":3,"buckets":[[3,2],[40,1]]}"#.to_string(),
            "another layout",
        ),
        (
            format!(r#"{{"layout":"{layout}","observations":3,"buckets":[[3,2],[41,1]]}}"#),
            "41 ns is not a bucket boundary",
        ),
        (
            format!(r#"{{"layout":"{layout}","observations":3,"buckets":[[40,1],[3,2]]}}"#),
            "buckets out of order",
        ),
        (
            format!(r#"{{"layout":"{layout}","observations":3,"buckets":[[3,1],[3,2]]}}"#),
            "a repeated bucket",
        ),
        (
            format!(r#"{{"layout":"{layout}","observations":2,"buckets":[[3,2],[40,0]]}}"#),
            "an empty bucket",
        ),
        (
            format!(r#"{{"layout":"{layout}","observations":4,"buckets":[[3,2],[40,1]]}}"#),
            "a total that is not the sum",
        ),
        (
            format!(r#"{{"layout":"{layout}","observations":0,"buckets":[],"p95_ns":null}}"#),
            "an unknown field",
        ),
        (
            r#"{"observations":0,"p95_ns":null,"p99_ns":null}"#.to_string(),
            "the percentile-pair shape",
        ),
    ] {
        assert!(
            serde_json::from_str::<LatencyHistogram>(&json).is_err(),
            "{why} must be refused: {json}"
        );
    }
    let refused = serde_json::from_str::<LatencyHistogram>(&format!(
        r#"{{"layout":"{layout}","observations":4,"buckets":[[3,2],[40,1]]}}"#
    ))
    .expect_err("a wrong total");
    assert!(
        refused
            .to_string()
            .contains("4 observations declared, 3 in the buckets"),
        "{refused}"
    );
}

/// The row states both workloads or it does not decode: a missing `semantic`,
/// a missing workload inside it, or an extra one is refused — never read as
/// "nothing was observed".
#[test]
fn a_row_without_its_semantic_axes_is_refused() {
    let row = sample(
        0,
        SemanticLatencies {
            position: histogram([1, 2, 3]),
            reaction: LatencyHistogram::EMPTY,
        },
    );
    let value = serde_json::to_value(&row).unwrap();
    assert_eq!(
        serde_json::from_value::<SoakSample>(value.clone()).unwrap(),
        row
    );

    let mut missing = value.clone();
    missing.as_object_mut().unwrap().remove("semantic");
    let refused = serde_json::from_value::<SoakSample>(missing).expect_err("no semantic");
    assert!(
        refused.to_string().contains("missing field `semantic`"),
        "{refused}"
    );

    let mut half = value.clone();
    half["semantic"].as_object_mut().unwrap().remove("reaction");
    assert!(serde_json::from_value::<SoakSample>(half).is_err());

    let mut extra = value.clone();
    extra["semantic"]["throughput"] = serde_json::to_value(LatencyHistogram::EMPTY).unwrap();
    assert!(serde_json::from_value::<SoakSample>(extra).is_err());

    // A WAL size the collector could not read is `null`, not zero, and a row
    // may say so.
    let mut unread = value;
    unread["gauges"]["wal_bytes"] = serde_json::Value::Null;
    let decoded = serde_json::from_value::<SoakSample>(unread).expect("a null WAL reading");
    assert_eq!(decoded.gauges.wal_bytes, None);
}

/// The real 2026-09-22 recording is in the pre-semantic shape, and it is
/// refused as stored: eleven rows that never said what they did not observe.
#[test]
fn the_pre_semantic_idle_baseline_recording_is_refused_as_stored() {
    let rows: Vec<serde_json::Value> = serde_json::from_str(IDLE_BASELINE).expect("JSON");
    assert_eq!(rows.len(), 11);
    assert!(rows.iter().all(|row| row.get("semantic").is_none()));
    let refused =
        serde_json::from_str::<Vec<SoakSample>>(IDLE_BASELINE).expect_err("the old shape");
    assert!(
        refused.to_string().contains("missing field `semantic`"),
        "{refused}"
    );
}

// ------------------------------------------------------ the host step window

/// The host step ring holds exactly its capacity, reading it does not empty
/// it, and the next step replaces the oldest.
#[test]
fn the_host_step_ring_is_a_bounded_sliding_window() {
    let mut ring = LatencyRing::new(3).expect("a ring");
    assert_eq!(ring.quantiles(), None);
    for value in [50, 1, 2] {
        ring.note(value);
    }
    assert_eq!(ring.quantiles(), Some((50, 50)), "all three are held");
    assert_eq!(ring.quantiles(), Some((50, 50)), "reading does not empty");
    ring.note(3);
    assert_eq!(ring.quantiles(), Some((3, 3)), "50 slid out");
    assert!(matches!(LatencyRing::new(0), Err(SoakError::Invalid(_))));
    assert!(LatencyRing::new(1).is_ok());
}
