//! Golden 8 (S8A spec §3, §9-1 features/lake): Arrow schema field snapshots and
//! the lake partition layout.

use arrow::datatypes::{DataType, Schema};
use stock_domain::arrow_schema::{
    Timeframe, bars_schema, candidates_schema, decisions_schema, features_schema,
    symbol_master_schema,
};
use stock_domain::error::DomainError;
use stock_domain::lake;
use stock_domain::market::MarketId;

fn snapshot(schema: &Schema) -> Vec<(String, DataType, bool)> {
    schema
        .fields()
        .iter()
        .map(|f| (f.name().to_string(), f.data_type().clone(), f.is_nullable()))
        .collect()
}

fn names(schema: &Schema) -> Vec<String> {
    schema.fields().iter().map(|f| f.name().clone()).collect()
}

#[test]
fn bars_schema_snapshot() {
    let schema = bars_schema(Timeframe::D1);
    assert_eq!(
        snapshot(&schema),
        vec![
            ("instrument_id".into(), DataType::Utf8, false),
            ("market".into(), DataType::Utf8, false),
            ("ts_ns".into(), DataType::Int64, false),
            ("open".into(), DataType::Int64, false),
            ("high".into(), DataType::Int64, false),
            ("low".into(), DataType::Int64, false),
            ("close".into(), DataType::Int64, false),
            ("price_scale".into(), DataType::UInt8, false),
            ("volume".into(), DataType::Int64, false),
            ("turnover".into(), DataType::Int64, true),
            ("pit_available_at_ns".into(), DataType::Int64, false),
            ("quality".into(), DataType::Utf8, false),
            ("source_id".into(), DataType::Utf8, false),
            ("revision".into(), DataType::UInt32, false),
        ]
    );
}

#[test]
fn bars_schema_records_its_timeframe_in_metadata() {
    for tf in Timeframe::ALL {
        let schema = bars_schema(tf);
        assert_eq!(
            schema.metadata().get("timeframe").map(String::as_str),
            Some(tf.code())
        );
        // Field layout does not depend on the timeframe.
        assert_eq!(names(&schema), names(&bars_schema(Timeframe::D1)));
    }
}

#[test]
fn prices_are_integer_ticks_never_floats() {
    let schema = bars_schema(Timeframe::M5);
    for column in ["open", "high", "low", "close"] {
        let field = schema.field_with_name(column).expect("column present");
        assert_eq!(field.data_type(), &DataType::Int64, "{column}");
    }
}

/// A price-unit feature stored as `f64` re-introduces the rounding drift the
/// numeric contract exists to prevent, so the value kind travels with the row
/// and price-like kinds use the integer pair (IN-0012 P1-3).
#[test]
fn features_schema_snapshot() {
    assert_eq!(
        snapshot(&features_schema()),
        vec![
            ("instrument_id".into(), DataType::Utf8, false),
            ("ts_ns".into(), DataType::Int64, false),
            ("feature_id".into(), DataType::Utf8, false),
            ("feature_version".into(), DataType::Utf8, false),
            ("value_kind".into(), DataType::Utf8, false),
            ("value".into(), DataType::Float64, true),
            ("value_raw".into(), DataType::Int64, true),
            ("value_scale".into(), DataType::UInt8, true),
            ("sample_n".into(), DataType::Int32, true),
            ("confidence".into(), DataType::Float64, true),
            ("available_at_ns".into(), DataType::Int64, false),
            ("quality".into(), DataType::Utf8, false),
        ]
    );
}

#[test]
fn candidates_schema_snapshot() {
    assert_eq!(
        snapshot(&candidates_schema()),
        vec![
            ("candidate_id".into(), DataType::Utf8, false),
            ("instrument_id".into(), DataType::Utf8, false),
            ("market".into(), DataType::Utf8, false),
            ("strategy_id".into(), DataType::Utf8, false),
            ("strategy_version".into(), DataType::Utf8, false),
            ("structural_scope".into(), DataType::Utf8, false),
            ("horizon".into(), DataType::Utf8, false),
            ("discovery_epoch".into(), DataType::UInt32, false),
            ("state".into(), DataType::Utf8, false),
            ("family".into(), DataType::Utf8, false),
            ("discovery_axis".into(), DataType::Utf8, false),
            ("created_at_ns".into(), DataType::Int64, false),
            ("revision".into(), DataType::UInt32, false),
            ("terminal_reason".into(), DataType::Utf8, true),
            ("ended_at_engine_ns".into(), DataType::Int64, true),
        ]
    );
}

#[test]
fn decisions_schema_snapshot() {
    assert_eq!(
        snapshot(&decisions_schema()),
        vec![
            ("decision_id".into(), DataType::Utf8, false),
            ("kind".into(), DataType::Utf8, false),
            ("instrument_id".into(), DataType::Utf8, false),
            ("scenario_id".into(), DataType::Utf8, false),
            ("scenario_revision".into(), DataType::UInt32, false),
            ("ordering_seq".into(), DataType::UInt64, false),
            ("pit_occurred_at_ns".into(), DataType::Int64, false),
            ("pit_available_at_ns".into(), DataType::Int64, false),
            ("pit_ingested_at_ns".into(), DataType::Int64, false),
            ("pit_decision_at_ns".into(), DataType::Int64, false),
            ("fingerprint".into(), DataType::Utf8, false),
            ("payload_json".into(), DataType::Utf8, false),
        ]
    );
}

/// The symbol-master ledger (S8 E-5b). One row is one immutable mapping event;
/// the market is the namespace of `instrument_id` rather than a column that
/// could contradict it, and only the two genuinely-absent facts are nullable.
#[test]
fn symbol_master_schema_snapshot() {
    assert_eq!(
        snapshot(&symbol_master_schema()),
        vec![
            ("event_id".into(), DataType::Utf8, false),
            ("revision".into(), DataType::UInt32, false),
            ("kind".into(), DataType::Utf8, false),
            ("record_kind".into(), DataType::Utf8, false),
            ("instrument_id".into(), DataType::Utf8, false),
            ("provider_id".into(), DataType::Utf8, false),
            ("namespace".into(), DataType::Utf8, false),
            ("alias".into(), DataType::Utf8, false),
            ("valid_from_ns".into(), DataType::Int64, false),
            ("valid_to_ns".into(), DataType::Int64, true),
            ("source_id".into(), DataType::Utf8, false),
            ("source_revision".into(), DataType::Utf8, false),
            ("occurred_at_ns".into(), DataType::Int64, false),
            ("available_at_ns".into(), DataType::Int64, false),
            ("ingested_at_ns".into(), DataType::Int64, false),
            ("supersedes".into(), DataType::Utf8, true),
        ]
    );
    // A ticker is a time-boxed alias, so the window is the fact and "still
    // current" is NULL, not an instant far in the future.
    let schema = symbol_master_schema();
    assert!(
        schema
            .field_with_name("valid_to_ns")
            .expect("column present")
            .is_nullable()
    );
    // The permanent id is the only identity column; a `market` column would be
    // a second statement of what `KR-…`/`US-…` already says.
    assert!(schema.field_with_name("market").is_err());
}

#[test]
fn lake_roots_match_the_target_layout() {
    assert_eq!(lake::LAKE_RAW, "lake/raw");
    assert_eq!(lake::LAKE_CANONICAL, "lake/canonical");
    assert_eq!(lake::LAKE_FEATURES, "lake/features");
    assert_eq!(lake::DECISIONS, "decisions");
    assert_eq!(lake::OUTCOMES, "outcomes");
    assert_eq!(lake::STATE, "state");
    assert_eq!(lake::STRATEGY_REGISTRY, "strategy_registry");
    assert_eq!(lake::KNOWLEDGE, "knowledge");
    assert_eq!(lake::ARCHIVE_LEGACY_JSON, "archive/legacy_json");
}

/// The common scan is "one date, one timeframe, the whole universe". A symbol
/// directory would make that open 8,500 directories and re-create the tiny-file
/// problem the lake exists to remove (IN-0012 P0-1).
#[test]
fn bars_partition_has_no_symbol_directory() {
    let path = lake::bars_partition(MarketId::Kr, Timeframe::D1, "2026-09-20").expect("iso date");
    assert_eq!(path, "lake/canonical/bars/market=KR/tf=D1/period=2026-09");
    assert!(!path.contains("symbol="));
    assert_eq!(
        lake::bars_partition(MarketId::Us, Timeframe::W1, "2026-09-19").expect("iso date"),
        "lake/canonical/bars/market=US/tf=W1/period=2026"
    );
    assert_eq!(
        lake::bars_partition(MarketId::Kr, Timeframe::M5, "2026-09-20").expect("iso date"),
        "lake/canonical/bars/market=KR/tf=M5/date=2026-09-20"
    );
}

/// Every timeframe has exactly one grain, and the path key says which: `date=`
/// for a single trading day, `period=` for a span. Two spellings of "the
/// partition's time" is how a reader ends up globbing for a directory that was
/// never written (GPT-PROPOSAL-0003 §3).
#[test]
fn every_timeframe_declares_its_partition_grain() {
    use lake::PartitionGrain;

    let expected = [
        (Timeframe::S1, PartitionGrain::Day, "date=2026-09-19"),
        (Timeframe::M1, PartitionGrain::Day, "date=2026-09-19"),
        (Timeframe::M5, PartitionGrain::Day, "date=2026-09-19"),
        (Timeframe::M15, PartitionGrain::Day, "date=2026-09-19"),
        (Timeframe::M30, PartitionGrain::Day, "date=2026-09-19"),
        (Timeframe::H1, PartitionGrain::Day, "date=2026-09-19"),
        (Timeframe::D1, PartitionGrain::Month, "period=2026-09"),
        (Timeframe::W1, PartitionGrain::Year, "period=2026"),
    ];
    assert_eq!(
        expected.len(),
        Timeframe::ALL.len(),
        "a new timeframe needs a grain here, not a default"
    );
    for (tf, grain, segment) in expected {
        let period = lake::bars_period(tf, "2026-09-19").expect("iso date");
        assert_eq!(period.grain, grain, "{}", tf.code());
        assert_eq!(period.segment(), segment, "{}", tf.code());
        // The partition builder uses the same truncation — no second spelling.
        assert!(
            lake::bars_partition(MarketId::Kr, tf, "2026-09-19")
                .expect("iso date")
                .ends_with(segment),
            "{}",
            tf.code()
        );
    }
    assert_eq!(PartitionGrain::Day.code(), "DAY");
    assert_eq!(PartitionGrain::Month.code(), "MONTH");
    assert_eq!(PartitionGrain::Year.code(), "YEAR");
    assert_eq!(PartitionGrain::Day.key(), "date");
    assert_eq!(PartitionGrain::Month.key(), "period");
    assert_eq!(PartitionGrain::Year.key(), "period");
}

/// Truncation is calendar truncation, not arithmetic on a day count: the last
/// day of a month, the last day of a year and a leap day all land in the period
/// that contains them.
#[test]
fn period_truncation_holds_at_month_year_and_leap_boundaries() {
    let month = |date: &str| {
        lake::bars_period(Timeframe::D1, date)
            .expect("iso date")
            .label
    };
    let year = |date: &str| {
        lake::bars_period(Timeframe::W1, date)
            .expect("iso date")
            .label
    };

    assert_eq!(month("2026-01-01"), "2026-01");
    assert_eq!(month("2026-01-31"), "2026-01");
    assert_eq!(month("2026-02-01"), "2026-02");
    assert_eq!(month("2026-12-31"), "2026-12");
    assert_eq!(month("2027-01-01"), "2027-01");
    // 2024 is a leap year: 02-29 exists and belongs to February, not to March.
    assert_eq!(month("2024-02-29"), "2024-02");
    assert_eq!(month("2024-03-01"), "2024-03");

    assert_eq!(year("2026-01-01"), "2026");
    assert_eq!(year("2026-12-31"), "2026");
    assert_eq!(year("2027-01-01"), "2027");
    assert_eq!(year("2024-02-29"), "2024");

    // Every trading day of one month is one partition, and the neighbouring
    // month is a different one.
    let september =
        lake::bars_partition(MarketId::Kr, Timeframe::D1, "2026-09-01").expect("iso date");
    for day in ["2026-09-02", "2026-09-15", "2026-09-30"] {
        assert_eq!(
            lake::bars_partition(MarketId::Kr, Timeframe::D1, day).expect("iso date"),
            september,
            "{day}"
        );
    }
    assert_ne!(
        lake::bars_partition(MarketId::Kr, Timeframe::D1, "2026-10-01").expect("iso date"),
        september
    );
}

/// A `D1` month or a `W1` year is already one bounded directory. Bucketing it
/// would multiply the directory count the coarser grain removed, so the request
/// is refused rather than quietly served as a day partition.
#[test]
fn low_frequency_timeframes_refuse_buckets() {
    for tf in [Timeframe::D1, Timeframe::W1] {
        let err = lake::bars_partition_bucketed(
            MarketId::Kr,
            tf,
            "2026-09-20",
            "005930",
            lake::INTRADAY_DEFAULT_BUCKETS,
        )
        .expect_err("a low-frequency bucket request must be refused");
        match err {
            DomainError::InvalidField { field, reason } => {
                assert_eq!(field, "buckets");
                assert!(reason.contains(tf.code()), "{reason}");
            }
            other => panic!("{}: {other:?}", tf.code()),
        }
    }
    // Intraday is unchanged.
    assert!(
        lake::bars_partition_bucketed(
            MarketId::Kr,
            Timeframe::M1,
            "2026-09-20",
            "005930",
            lake::INTRADAY_DEFAULT_BUCKETS
        )
        .is_ok()
    );
}

#[test]
fn bucketed_partitions_bound_the_directory_count() {
    let path = lake::bars_partition_bucketed(
        MarketId::Kr,
        Timeframe::M5,
        "2026-09-20",
        "KRX:005930",
        lake::INTRADAY_DEFAULT_BUCKETS,
    )
    .expect("iso date");
    let prefix = "lake/canonical/bars/market=KR/tf=M5/date=2026-09-20/bucket=";
    assert!(path.starts_with(prefix), "{path}");

    let bucket = &path[prefix.len()..];
    assert_eq!(bucket.len(), 2, "two digits, zero padded: {path}");
    let parsed: u16 = bucket.parse().expect("numeric bucket");
    assert!(parsed < lake::INTRADAY_DEFAULT_BUCKETS);

    // Same instrument always lands in the same bucket, on any day.
    assert_eq!(
        path,
        lake::bars_partition_bucketed(
            MarketId::Kr,
            Timeframe::M5,
            "2026-09-20",
            "KRX:005930",
            lake::INTRADAY_DEFAULT_BUCKETS
        )
        .expect("iso date")
    );
}

#[test]
fn bucketing_spreads_instruments_and_honours_the_bucket_bound() {
    let mut seen = std::collections::BTreeSet::new();
    for n in 0..200 {
        let instrument = format!("KRX:{n:06}");
        let path = lake::bars_partition_bucketed(
            MarketId::Kr,
            Timeframe::M1,
            "2026-09-20",
            &instrument,
            lake::INTRADAY_DEFAULT_BUCKETS,
        )
        .expect("iso date");
        seen.insert(path.rsplit("bucket=").next().expect("bucket").to_string());
    }
    assert_eq!(
        seen.len(),
        usize::from(lake::INTRADAY_DEFAULT_BUCKETS),
        "200 instruments should reach all {} buckets, saw {seen:?}",
        lake::INTRADAY_DEFAULT_BUCKETS
    );

    // One bucket is legal (degenerate) and 256 is the ceiling.
    assert!(
        lake::bars_partition_bucketed(MarketId::Kr, Timeframe::M1, "2026-09-20", "A", 1).is_ok()
    );
    assert!(
        lake::bars_partition_bucketed(MarketId::Kr, Timeframe::M1, "2026-09-20", "A", 256).is_ok()
    );
    for bad in [0_u16, 257, 1000] {
        assert!(
            matches!(
                lake::bars_partition_bucketed(MarketId::Kr, Timeframe::M1, "2026-09-20", "A", bad),
                Err(DomainError::InvalidField { .. })
            ),
            "{bad} buckets must be refused"
        );
    }
}

#[test]
fn compaction_constants_are_declared() {
    assert_eq!(lake::TARGET_ROW_GROUP_ROWS, 1_048_576);
    assert_eq!(lake::MIN_FILE_BYTES, 8 * 1024 * 1024);
    assert_eq!(lake::INTRADAY_DEFAULT_BUCKETS, 16);
}

/// A partition key that is not ISO `YYYY-MM-DD` would silently split one trading
/// day across two directories, so it is refused rather than formatted.
#[test]
fn partitions_refuse_non_iso_dates() {
    for bad in [
        "20260920",
        "2026-9-20",
        "2026/09/20",
        "2026-09-20T00:00:00Z",
        "",
        "abcd-ef-gh",
        "2026-09-2",
    ] {
        assert!(
            matches!(
                lake::bars_partition(MarketId::Kr, Timeframe::D1, bad),
                Err(DomainError::InvalidDate)
            ),
            "{bad:?} must be refused"
        );
        assert!(
            lake::bars_partition_bucketed(MarketId::Kr, Timeframe::M1, bad, "A", 16).is_err(),
            "{bad:?} must be refused"
        );
        // Truncating to a month or a year does not make a malformed date
        // acceptable — `"2026-9"` would truncate to a partition that is not the
        // one the trading date belongs to.
        assert!(
            matches!(
                lake::bars_period(Timeframe::D1, bad),
                Err(DomainError::InvalidDate)
            ),
            "{bad:?} must be refused"
        );
    }
}
