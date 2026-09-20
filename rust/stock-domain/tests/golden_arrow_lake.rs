//! Golden 8 (S8A spec §3, §9-1 features/lake): Arrow schema field snapshots and
//! the lake partition layout.

use arrow::datatypes::{DataType, Schema};
use stock_domain::arrow_schema::{
    Timeframe, bars_schema, candidates_schema, decisions_schema, features_schema,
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
    assert_eq!(path, "lake/canonical/bars/market=KR/tf=D1/date=2026-09-20");
    assert!(!path.contains("symbol="));
    assert_eq!(
        lake::bars_partition(MarketId::Us, Timeframe::W1, "2026-09-19").expect("iso date"),
        "lake/canonical/bars/market=US/tf=W1/date=2026-09-19"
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
    }
}
