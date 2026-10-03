//! Golden: `features.v1` bound to the lake (`plan/DAT.md` DAT-22).
//!
//! Market-scope feature rows (`MKT:KR`, `MKT:US`) are what the collector jobs
//! write — VKOSPI, market breadth, the CNN fear-greed index — and what the runner
//! reads under `MKT:<market>`. Proven here:
//!
//! * a commit round-trips through Parquet into the partition
//!   `stock_domain::lake::market_features_partition` names (UTC month of `ts_ns`);
//! * the row rules of `stock_domain::feature_rows` run at the commit boundary,
//!   including for batches that never went through the Rust builder, and the
//!   refusal names the row (its position across every batch) and the column;
//! * the cross-row rules of one commit (one key = one value, one feature version =
//!   one kind) and the append-only rule between generations;
//! * an instrument-scope row (canonical id, `<set>__<name>` feature id) lives in
//!   `market=<M>/scope=INSTRUMENT/set=<set>/period=<YYYY-MM>` (DAT-24).

mod common;

use std::sync::Arc;

use arrow::array::{
    ArrayRef, Float64Array, Int32Array, Int64Array, RecordBatch, StringArray, UInt8Array,
};
use common::TempRoot;
use stock_domain::arrow_schema::features_schema;
use stock_domain::feature_rows::{
    FeatureRow, MAX_INSTANT_NS, features_batch, is_feature_id, validate_features_append,
};
use stock_domain::lake::{
    FEATURES_DATASET, MARKET_SCOPE_KR, MARKET_SCOPE_US, feature_set_of,
    instrument_features_partition, is_feature_set, market_features_partition, market_scope_id,
    utc_month_label,
};
use stock_domain::market::MarketId;
use stock_lake::commit::{CommitRequest, commit_partition};
use stock_lake::error::LakeError;
use stock_lake::reader::{Verify, read_partition};
use stock_lake::{layout, schema};

const KEY: [&str; 4] = ["instrument_id", "ts_ns", "feature_id", "feature_version"];
const NO_REVISIONS: [String; 0] = [];
const WRITER: &str = "ingest-market-context";

/// 2026-09-24 01:30:00 UTC = 10:30 KST.
const TS: i64 = 1_790_213_400_000_000_000;
/// Two seconds later — the collector's receipt time.
const RECEIVED: i64 = 1_790_213_402_000_000_000;
/// 2026-09-30 23:30:00 UTC = 2026-10-01 08:30 KST: still September in UTC.
const TS_MONTH_END: i64 = 1_790_811_000_000_000_000;
/// 2026-10-01 00:30:00 UTC.
const TS_OCTOBER: i64 = 1_790_814_600_000_000_000;

fn row(feature_id: &'static str) -> FeatureRow<'static> {
    FeatureRow {
        instrument_id: MARKET_SCOPE_KR,
        ts_ns: TS,
        feature_id,
        feature_version: "1.0.0",
        value_kind: "STAT",
        value: Some(18.52),
        value_raw: None,
        value_scale: None,
        sample_n: Some(1),
        confidence: None,
        available_at_ns: RECEIVED,
        quality: "HEALTHY",
    }
}

/// The partition below the dataset directory, as the lake takes it.
fn partition(market: MarketId, ts_ns: i64) -> String {
    let domain = market_features_partition(market, ts_ns).expect("positive instant");
    layout::from_domain_partition(FEATURES_DATASET, &domain).expect("lake/features prefix")
}

fn commit_all(
    root: &std::path::Path,
    partition: &str,
    batches: &[RecordBatch],
    expected_prev: u64,
) -> Result<u64, LakeError> {
    let request = CommitRequest {
        root,
        dataset: FEATURES_DATASET,
        partition,
        batches,
        schema_version: schema::FEATURES_V1,
        key_columns: &KEY,
        expected_prev,
        writer_id: WRITER,
        source_revisions: &NO_REVISIONS,
        heartbeat_rows: None,
    };
    commit_partition(&request).map(|manifest| manifest.generation())
}

fn commit(root: &std::path::Path, partition: &str, batch: &RecordBatch) -> Result<u64, LakeError> {
    commit_all(root, partition, std::slice::from_ref(batch), 0)
}

fn refused(result: Result<u64, LakeError>, field_fragment: &str) {
    match result {
        Err(LakeError::InvalidArgument { field, reason }) => assert!(
            field.contains(field_fragment),
            "expected a refusal naming {field_fragment}, got {field}: {reason}"
        ),
        other => panic!("expected InvalidArgument for {field_fragment}, got {other:?}"),
    }
}

fn refused_row(result: Result<RecordBatch, stock_domain::error::DomainError>, fragment: &str) {
    match result {
        Err(stock_domain::error::DomainError::InvalidField { field, reason }) => assert!(
            field.contains(fragment),
            "expected a refusal naming {fragment}, got {field}: {reason}"
        ),
        other => panic!("expected InvalidField for {fragment}, got {other:?}"),
    }
}

/// A batch built column by column — what a binding that skips the Rust builder
/// hands the lake.
fn raw_batch(quality: &str, value: Option<f64>) -> RecordBatch {
    let columns: Vec<ArrayRef> = vec![
        Arc::new(StringArray::from(vec![MARKET_SCOPE_KR])),
        Arc::new(Int64Array::from(vec![TS])),
        Arc::new(StringArray::from(vec!["kr_mkt_vkospi"])),
        Arc::new(StringArray::from(vec!["1.0.0"])),
        Arc::new(StringArray::from(vec!["STAT"])),
        Arc::new(Float64Array::from(vec![value])),
        Arc::new(Int64Array::from(vec![None::<i64>])),
        Arc::new(UInt8Array::from(vec![None::<u8>])),
        Arc::new(Int32Array::from(vec![Some(1)])),
        Arc::new(Float64Array::from(vec![None::<f64>])),
        Arc::new(Int64Array::from(vec![RECEIVED])),
        Arc::new(StringArray::from(vec![quality])),
    ];
    RecordBatch::try_new(Arc::new(features_schema()), columns).expect("contract batch")
}

fn read(root: &std::path::Path, partition: &str) -> Vec<RecordBatch> {
    read_partition(root, FEATURES_DATASET, partition, Verify::Sha256)
        .expect("read back")
        .batches
}

#[test]
fn market_scope_features_round_trip_in_their_month() {
    let root = TempRoot::new("features-round-trip");
    let program_net = FeatureRow {
        value_kind: "MONEY",
        value: None,
        value_raw: Some(-123_456_789_000),
        value_scale: Some(0),
        ..row("kr_flow_program_net")
    };
    let breadth = FeatureRow {
        value_kind: "QTY",
        value: None,
        value_raw: Some(311),
        value_scale: Some(0),
        ..row("kr_breadth_kospi_adv")
    };
    let close = FeatureRow {
        value_kind: "PRICE",
        value: None,
        value_raw: Some(708_092),
        value_scale: Some(2),
        ..row("kr_mkt_kospi_price")
    };
    let absent = FeatureRow {
        value: None,
        sample_n: None,
        quality: "MISSING",
        ..row("kr_mkt_pcr")
    };
    let batch = features_batch(&[row("kr_mkt_vkospi"), program_net, breadth, close, absent])
        .expect("valid rows");

    let partition = partition(MarketId::Kr, TS);
    assert_eq!(partition, "market=KR/scope=MARKET/period=2026-09");
    assert_eq!(
        market_features_partition(MarketId::Kr, TS).unwrap(),
        "lake/features/features/market=KR/scope=MARKET/period=2026-09"
    );
    assert_eq!(commit(root.path(), &partition, &batch).expect("commit"), 1);

    let outcome = read_partition(root.path(), FEATURES_DATASET, &partition, Verify::Sha256)
        .expect("read back");
    assert_eq!(outcome.generation, 1);
    assert!(outcome.quarantined.is_empty());
    assert_eq!(outcome.batches, vec![batch], "Parquet round trip is exact");
}

#[test]
fn the_period_is_the_utc_month_of_ts() {
    assert_eq!(utc_month_label(TS_MONTH_END).unwrap(), "2026-09");
    assert_eq!(utc_month_label(TS_OCTOBER).unwrap(), "2026-10");
    assert!(utc_month_label(0).is_err(), "zero is not an instant");
    assert_eq!(market_scope_id(MarketId::Us), MARKET_SCOPE_US);

    // 08:30 KST on 1 October is still September in UTC — the row goes there.
    let root = TempRoot::new("features-month");
    let late = features_batch(&[FeatureRow {
        ts_ns: TS_MONTH_END,
        available_at_ns: TS_MONTH_END,
        ..row("kr_mkt_vkospi")
    }])
    .expect("valid row");
    refused(
        commit(root.path(), &partition(MarketId::Kr, TS_OCTOBER), &late),
        "rows[0].ts_ns",
    );
    commit(root.path(), &partition(MarketId::Kr, TS_MONTH_END), &late).expect("its own month");
}

#[test]
fn the_market_of_the_id_is_the_market_of_the_partition() {
    let root = TempRoot::new("features-market");
    let us = features_batch(&[FeatureRow {
        instrument_id: MARKET_SCOPE_US,
        ..row("us_mkt_fear_greed_cnn")
    }])
    .expect("valid row");
    refused(
        commit(root.path(), &partition(MarketId::Kr, TS), &us),
        "rows[0].instrument_id",
    );
    commit(root.path(), &partition(MarketId::Us, TS), &us).expect("US partition");
}

/// The partition of one instrument-scope feature set, as the lake takes it.
fn set_partition(market: MarketId, set: &str, ts_ns: i64) -> String {
    let domain = instrument_features_partition(market, set, ts_ns).expect("valid set and instant");
    layout::from_domain_partition(FEATURES_DATASET, &domain).expect("lake/features prefix")
}

#[test]
fn instrument_scope_rows_live_in_their_market_set_and_month() {
    let root = TempRoot::new("features-instrument");
    let estimate = FeatureRow {
        instrument_id: "KR-000000123",
        ..row("kr_est__o2_r01_data1")
    };
    let batch = features_batch(&[estimate]).expect("a canonical id passes the row rules");
    let partition = set_partition(MarketId::Kr, "kr_est", TS);
    assert_eq!(
        partition,
        "market=KR/scope=INSTRUMENT/set=kr_est/period=2026-09"
    );
    assert_eq!(
        instrument_features_partition(MarketId::Kr, "kr_est", TS).unwrap(),
        "lake/features/features/market=KR/scope=INSTRUMENT/set=kr_est/period=2026-09"
    );
    assert_eq!(commit(root.path(), &partition, &batch).expect("commit"), 1);
    assert_eq!(read(root.path(), &partition), vec![batch.clone()]);

    // Not the market-scope directory, not another set, not another market or month.
    let other = TempRoot::new("features-instrument-wrong");
    refused(
        commit(other.path(), &partition_of_market(MarketId::Kr), &batch),
        "rows[0].feature_id",
    );
    refused(
        commit(
            other.path(),
            &set_partition(MarketId::Kr, "kr_pgm_stk", TS),
            &batch,
        ),
        "rows[0].feature_id",
    );
    refused(
        commit(
            other.path(),
            &set_partition(MarketId::Us, "kr_est", TS),
            &batch,
        ),
        "rows[0].instrument_id",
    );
    refused(
        commit(
            other.path(),
            &set_partition(MarketId::Kr, "kr_est", TS_OCTOBER),
            &batch,
        ),
        "rows[0].ts_ns",
    );
    // A market-scope id never goes into an instrument partition.
    let market = features_batch(&[row("kr_est__o2_r01_data1")]).expect("valid row");
    refused(
        commit(other.path(), &partition, &market),
        "rows[0].instrument_id",
    );
}

fn partition_of_market(market: MarketId) -> String {
    partition(market, TS)
}

#[test]
fn an_instrument_feature_id_names_exactly_one_set() {
    assert_eq!(feature_set_of("kr_est__o2_r01_data1"), Some("kr_est"));
    assert_eq!(feature_set_of("us_rank_vol__rank"), Some("us_rank_vol"));
    // No set, an empty name, a name that starts with the word separator, a malformed set: no home.
    for id in ["atr_14", "kr_est__", "__x", "_kr__x", "kr___x"] {
        assert_eq!(feature_set_of(id), None, "{id}");
    }
    // The first separator splits: set `kr`, name `est__x`.
    assert_eq!(feature_set_of("kr__est__x"), Some("kr"));
    assert!(is_feature_set("kr_pgm_stk") && !is_feature_set("kr__x") && !is_feature_set("Kr"));
    assert!(instrument_features_partition(MarketId::Kr, "bad set", TS).is_err());

    let root = TempRoot::new("features-instrument-no-set");
    let bare = features_batch(&[FeatureRow {
        instrument_id: "US-000000015",
        ..row("atr_14")
    }])
    .expect("row rules pass");
    refused(
        commit(root.path(), &set_partition(MarketId::Us, "atr", TS), &bare),
        "rows[0].feature_id",
    );
}

#[test]
fn identity_rules() {
    for bad in ["005930", "MKT:JP", "mkt:kr", "KRX:005930"] {
        refused_row(
            features_batch(&[FeatureRow {
                instrument_id: bad,
                ..row("kr_mkt_vkospi")
            }]),
            "rows[0].instrument_id",
        );
    }
    assert!(is_feature_id("kr_mkt_vkospi"));
    for bad in ["KR.MKT.VKOSPI", "kr-mkt", "", "kr mkt"] {
        assert!(!is_feature_id(bad), "{bad:?}");
        refused_row(features_batch(&[row_with_id(bad)]), "rows[0].feature_id");
    }
    // One version, one spelling: `01.0.0` would be a second key for `1.0.0`.
    for bad in [
        "1.0", "1.0.0.0", "+1.0.0", "v1.0.0", "1..0", "01.0.0", "1.00.0", "1.0.01",
    ] {
        refused_row(
            features_batch(&[FeatureRow {
                feature_version: bad,
                ..row("kr_mkt_vkospi")
            }]),
            "rows[0].feature_version",
        );
    }
    features_batch(&[FeatureRow {
        feature_version: "10.0.1",
        ..row("kr_mkt_vkospi")
    }])
    .expect("multi-digit parts without a leading zero");
}

fn row_with_id(id: &'static str) -> FeatureRow<'static> {
    FeatureRow {
        feature_id: id,
        ..row("placeholder")
    }
}

#[test]
fn one_value_column_per_kind() {
    let money = |raw: Option<i64>, scale: Option<u8>| FeatureRow {
        value_kind: "MONEY",
        value: None,
        value_raw: raw,
        value_scale: scale,
        ..row("kr_flow_program_net")
    };
    for (name, bad, column) in [
        (
            "STAT with value_raw",
            FeatureRow {
                value_raw: Some(1),
                value_scale: Some(0),
                ..row("kr_mkt_vkospi")
            },
            "value_raw",
        ),
        (
            "STAT with value_scale only",
            FeatureRow {
                value_scale: Some(0),
                ..row("kr_mkt_vkospi")
            },
            "value_scale",
        ),
        (
            "MONEY with value",
            FeatureRow {
                value_kind: "MONEY",
                value_raw: Some(1),
                value_scale: Some(0),
                ..row("kr_flow_program_net")
            },
            "value",
        ),
        ("MONEY without scale", money(Some(1), None), "value_scale"),
        ("MONEY scale without raw", money(None, Some(0)), "value_raw"),
        ("MONEY scale 19", money(Some(1), Some(19)), "value_scale"),
        (
            "PROB 1.5",
            FeatureRow {
                value_kind: "PROB",
                value: Some(1.5),
                ..row("kr_mkt_breadth_up_share")
            },
            "value",
        ),
        (
            "PROB below 0",
            FeatureRow {
                value_kind: "PROB",
                value: Some(-0.1),
                ..row("kr_mkt_breadth_up_share")
            },
            "value",
        ),
        (
            "NaN",
            FeatureRow {
                value: Some(f64::NAN),
                ..row("kr_mkt_vkospi")
            },
            "value",
        ),
        (
            "+inf",
            FeatureRow {
                value: Some(f64::INFINITY),
                ..row("kr_mkt_vkospi")
            },
            "value",
        ),
        (
            "-inf",
            FeatureRow {
                value: Some(f64::NEG_INFINITY),
                ..row("kr_mkt_vkospi")
            },
            "value",
        ),
        (
            "unknown kind",
            FeatureRow {
                value_kind: "PERCENT",
                ..row("kr_mkt_vkospi")
            },
            "value_kind",
        ),
    ] {
        match features_batch(&[bad]) {
            Err(stock_domain::error::DomainError::InvalidField { field, .. }) => {
                assert_eq!(field, format!("rows[0].{column}"), "{name}");
            }
            other => panic!("{name} must be refused, got {other:?}"),
        }
    }
    features_batch(&[FeatureRow {
        quality: "MISSING",
        sample_n: None,
        ..money(None, None)
    }])
    .expect("a fixed-point kind with no value at all is a MISSING row");
}

#[test]
fn quality_is_what_the_writer_states() {
    let degraded = FeatureRow {
        quality: "DEGRADED",
        ..row("kr_mkt_vkospi")
    };
    let unsupported = FeatureRow {
        value: None,
        sample_n: Some(0),
        quality: "UNSUPPORTED",
        ..row("kr_mkt_pcr")
    };
    features_batch(&[degraded, unsupported]).expect("both are writer statements");

    for (name, bad, column) in [
        (
            "value without HEALTHY/DEGRADED",
            FeatureRow {
                quality: "MISSING",
                ..row("kr_mkt_vkospi")
            },
            "quality",
        ),
        (
            "no value but HEALTHY",
            FeatureRow {
                value: None,
                ..row("kr_mkt_vkospi")
            },
            "quality",
        ),
        (
            "STALE",
            FeatureRow {
                quality: "STALE",
                ..row("kr_mkt_vkospi")
            },
            "quality",
        ),
        (
            "CONFLICTED",
            FeatureRow {
                value: None,
                quality: "CONFLICTED",
                ..row("kr_mkt_vkospi")
            },
            "quality",
        ),
        (
            "negative sample_n",
            FeatureRow {
                sample_n: Some(-1),
                ..row("kr_mkt_vkospi")
            },
            "sample_n",
        ),
        (
            "a value from zero observations",
            FeatureRow {
                sample_n: Some(0),
                ..row("kr_mkt_vkospi")
            },
            "sample_n",
        ),
        (
            "confidence 1.2",
            FeatureRow {
                confidence: Some(1.2),
                ..row("kr_mkt_vkospi")
            },
            "confidence",
        ),
        (
            "confidence NaN",
            FeatureRow {
                confidence: Some(f64::NAN),
                ..row("kr_mkt_vkospi")
            },
            "confidence",
        ),
    ] {
        match features_batch(&[bad]) {
            Err(stock_domain::error::DomainError::InvalidField { field, .. }) => {
                assert_eq!(field, format!("rows[0].{column}"), "{name}");
            }
            other => panic!("{name} must be refused, got {other:?}"),
        }
    }

    // The lake runs the same rules on a batch that skipped the builder.
    let root = TempRoot::new("features-quality");
    let partition = partition(MarketId::Kr, TS);
    refused(
        commit(root.path(), &partition, &raw_batch("STALE", Some(18.52))),
        "features.rows[0].quality",
    );
    refused(
        commit(root.path(), &partition, &raw_batch("HEALTHY", None)),
        "features.rows[0].quality",
    );
    commit(root.path(), &partition, &raw_batch("HEALTHY", Some(18.52)))
        .expect("a healthy value commits");
}

#[test]
fn clocks_are_nanosecond_instants_and_available_not_before_ts() {
    for (name, bad, column) in [
        (
            "available before ts",
            FeatureRow {
                available_at_ns: TS - 1,
                ..row("kr_mkt_vkospi")
            },
            "available_at_ns",
        ),
        (
            "ts in seconds",
            FeatureRow {
                ts_ns: 1_790_213_400,
                available_at_ns: 1_790_213_400,
                ..row("kr_mkt_vkospi")
            },
            "ts_ns",
        ),
        (
            "ts zero",
            FeatureRow {
                ts_ns: 0,
                ..row("kr_mkt_vkospi")
            },
            "ts_ns",
        ),
        (
            "available = unknown placeholder",
            FeatureRow {
                available_at_ns: i64::MAX,
                ..row("kr_mkt_vkospi")
            },
            "available_at_ns",
        ),
        (
            "available at the ceiling",
            FeatureRow {
                available_at_ns: MAX_INSTANT_NS,
                ..row("kr_mkt_vkospi")
            },
            "available_at_ns",
        ),
    ] {
        match features_batch(&[bad]) {
            Err(stock_domain::error::DomainError::InvalidField { field, .. }) => {
                assert_eq!(field, format!("rows[0].{column}"), "{name}");
            }
            other => panic!("{name} must be refused, got {other:?}"),
        }
    }
    features_batch(&[FeatureRow {
        available_at_ns: TS,
        ..row("kr_mkt_vkospi")
    }])
    .expect("available at the moment it describes");
}

#[test]
fn one_commit_one_value_per_key_and_one_kind_per_version() {
    // An identical resend is not a second fact: the builder accepts it and the lake
    // collapses it.
    let twice = features_batch(&[row("kr_mkt_vkospi"), row("kr_mkt_vkospi")])
        .expect("identical rows are one fact");
    assert_eq!(twice.num_rows(), 2);

    refused_row(
        features_batch(&[
            row("kr_mkt_vkospi"),
            FeatureRow {
                value: Some(19.0),
                ..row("kr_mkt_vkospi")
            },
        ]),
        "rows[1].key",
    );
    refused_row(
        features_batch(&[
            row("kr_mkt_vkospi"),
            FeatureRow {
                ts_ns: TS + 1,
                available_at_ns: RECEIVED + 1,
                value_kind: "RATIO",
                ..row("kr_mkt_vkospi")
            },
        ]),
        "rows[1].value_kind",
    );
    // -0.0 and 0.0 are two rows to the lake, so they are two values here too.
    refused_row(
        features_batch(&[
            FeatureRow {
                value: Some(0.0),
                ..row("kr_mkt_vkospi")
            },
            FeatureRow {
                value: Some(-0.0),
                ..row("kr_mkt_vkospi")
            },
        ]),
        "rows[1].key",
    );
}

#[test]
fn a_refusal_counts_rows_across_every_batch_of_the_commit() {
    let root = TempRoot::new("features-batches");
    let partition = partition(MarketId::Kr, TS);
    let first = features_batch(&[row("kr_mkt_vkospi")]).expect("valid");
    refused(
        commit_all(
            root.path(),
            &partition,
            &[first.clone(), raw_batch("STALE", Some(1.0))],
            0,
        ),
        "features.rows[1].quality",
    );
    let other = features_batch(&[FeatureRow {
        value: Some(19.0),
        ..row("kr_mkt_vkospi")
    }])
    .expect("valid on its own");
    refused(
        commit_all(root.path(), &partition, &[first, other], 0),
        "features.rows[1].key",
    );
}

#[test]
fn a_generation_keeps_every_committed_row() {
    let root = TempRoot::new("features-append");
    let partition = partition(MarketId::Kr, TS);
    let vkospi = row("kr_mkt_vkospi");
    let pcr = FeatureRow {
        value: Some(0.9),
        ..row("kr_mkt_pcr")
    };
    let first = features_batch(&[vkospi]).expect("valid");
    assert_eq!(commit(root.path(), &partition, &first).unwrap(), 1);
    let committed = read(root.path(), &partition);

    let merged = features_batch(&[vkospi, pcr]).expect("valid");
    validate_features_append(&committed, std::slice::from_ref(&merged))
        .expect("a superset keeps every committed row");

    let dropped = features_batch(&[pcr]).expect("valid");
    let changed = features_batch(&[FeatureRow {
        value: Some(19.0),
        ..vkospi
    }])
    .expect("valid");
    for (name, next) in [("dropped", dropped), ("changed", changed)] {
        match validate_features_append(&committed, std::slice::from_ref(&next)) {
            Err(stock_domain::error::DomainError::InvalidField { field, .. }) => {
                assert_eq!(field, "key", "{name}");
            }
            other => panic!("{name} must be refused, got {other:?}"),
        }
    }
    assert_eq!(
        commit_all(root.path(), &partition, &[merged], 1).unwrap(),
        2
    );
}
