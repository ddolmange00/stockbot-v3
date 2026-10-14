//! Golden 8 (S8A spec §3, §9-1 features/lake): Arrow schema field snapshots and
//! the lake partition layout.

use arrow::datatypes::{DataType, Schema};
use stock_domain::arrow_schema::{
    Timeframe, bars_schema, bars_schema_v2, candidates_schema, corporate_actions_schema,
    decisions_schema, events_schema, features_schema, fundamentals_schema, relations_schema,
    segments_schema, symbol_master_schema,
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

/// `bars.v2` = `bars.v1` + the row's own ingest clock, appended last.
///
/// The column is what makes `DELIVERY_REPLAY` (`STRATEGY.md` §3-6) possible for
/// bars: without it the only recorded receipt instant is the generation
/// manifest's commit, which is one number for every row of the generation.
#[test]
fn bars_v2_snapshot_appends_the_row_ingest_clock() {
    let v1 = snapshot(&bars_schema(Timeframe::D1));
    let v2 = snapshot(&bars_schema_v2(Timeframe::D1));
    assert_eq!(v2[..v1.len()], v1[..], "the v1 columns are untouched");
    assert_eq!(
        v2[v1.len()..],
        [("ingested_at_ns".to_string(), DataType::Int64, false)],
        "exactly one column is added, and it is NOT NULL"
    );
    // The timeframe still travels in metadata rather than in the field list.
    for tf in Timeframe::ALL {
        let schema = bars_schema_v2(tf);
        assert_eq!(
            schema.metadata().get("timeframe").map(String::as_str),
            Some(tf.code())
        );
        assert_eq!(names(&schema), names(&bars_schema_v2(Timeframe::D1)));
    }
}

/// The two bar clocks are different facts, so neither version folds them into
/// one column: `pit_available_at_ns` is when the datum became knowable and
/// `ingested_at_ns` is when we received it.
#[test]
fn both_bar_clocks_are_required_columns_in_v2() {
    let schema = bars_schema_v2(Timeframe::S1);
    for column in ["pit_available_at_ns", "ingested_at_ns"] {
        let field = schema.field_with_name(column).expect("column present");
        assert_eq!(field.data_type(), &DataType::Int64, "{column}");
        assert!(!field.is_nullable(), "{column} may not be absent");
    }
    // v1 says nothing about receipt — absent, not nullable-and-empty.
    assert!(
        bars_schema(Timeframe::S1)
            .field_with_name("ingested_at_ns")
            .is_err()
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

/// Canonical fundamentals (S8 E-5c). Long format: one metric fact per row, an
/// exact integer pair for the value, and the three source clocks with a
/// **nullable** `available_at_ns` — the DART case is a date without a time, and
/// a non-nullable instant column would force it to be invented.
#[test]
fn fundamentals_schema_snapshot() {
    assert_eq!(
        snapshot(&fundamentals_schema()),
        vec![
            ("fact_id".into(), DataType::Utf8, false),
            ("instrument_id".into(), DataType::Utf8, false),
            ("fiscal_start".into(), DataType::Date32, true),
            ("fiscal_end".into(), DataType::Date32, false),
            ("fiscal_kind".into(), DataType::Utf8, false),
            ("metric_id".into(), DataType::Utf8, false),
            ("source_metric_id".into(), DataType::Utf8, false),
            ("value_raw".into(), DataType::Int64, true),
            ("value_scale".into(), DataType::UInt8, true),
            ("unit".into(), DataType::Utf8, false),
            ("currency".into(), DataType::Utf8, true),
            ("source_id".into(), DataType::Utf8, false),
            ("source_revision".into(), DataType::Utf8, false),
            ("occurred_at_ns".into(), DataType::Int64, true),
            ("available_at_ns".into(), DataType::Int64, true),
            ("available_date".into(), DataType::Date32, true),
            ("availability_policy".into(), DataType::Utf8, false),
            ("ingested_at_ns".into(), DataType::Int64, false),
            ("quality".into(), DataType::Utf8, false),
            ("revision".into(), DataType::UInt32, false),
            ("supersedes".into(), DataType::Utf8, true),
            ("source_filing_id".into(), DataType::Utf8, false),
            ("source_form".into(), DataType::Utf8, true),
            ("source_fy".into(), DataType::Int32, true),
            ("source_fp".into(), DataType::Utf8, true),
        ]
    );
}

/// Canonical events (S8 E-5c). `instrument_id` is nullable because a marketwide
/// notice has no single subject; `payload_sha256` is fixed 32 bytes so the
/// IN-0053 dedup comparison is a byte comparison, not a string one.
#[test]
fn events_schema_snapshot() {
    assert_eq!(
        snapshot(&events_schema()),
        vec![
            ("event_id".into(), DataType::Utf8, false),
            ("instrument_id".into(), DataType::Utf8, true),
            ("source_id".into(), DataType::Utf8, false),
            ("source_event_id".into(), DataType::Utf8, false),
            ("event_kind".into(), DataType::Utf8, false),
            ("source_event_kind".into(), DataType::Utf8, true),
            ("occurred_at_ns".into(), DataType::Int64, true),
            ("available_at_ns".into(), DataType::Int64, true),
            ("available_date".into(), DataType::Date32, true),
            ("availability_policy".into(), DataType::Utf8, false),
            ("ingested_at_ns".into(), DataType::Int64, false),
            ("revision".into(), DataType::UInt32, false),
            ("supersedes".into(), DataType::Utf8, true),
            ("payload_json".into(), DataType::Utf8, false),
            (
                "payload_sha256".into(),
                DataType::FixedSizeBinary(32),
                false
            ),
            ("quality".into(), DataType::Utf8, false),
        ]
    );
}

/// Canonical corporate actions (S8 E-5c). Layers 1 and 2 in one dataset,
/// separated by `record_kind`; every ratio and factor is an exact integer pair.
#[test]
fn corporate_actions_schema_snapshot() {
    assert_eq!(
        snapshot(&corporate_actions_schema()),
        vec![
            ("action_row_id".into(), DataType::Utf8, false),
            ("action_id".into(), DataType::Utf8, false),
            ("record_kind".into(), DataType::Utf8, false),
            ("instrument_id".into(), DataType::Utf8, false),
            ("action_kind".into(), DataType::Utf8, false),
            ("ex_date".into(), DataType::Date32, true),
            ("record_date".into(), DataType::Date32, true),
            ("pay_date".into(), DataType::Date32, true),
            ("ratio_num".into(), DataType::Int64, true),
            ("ratio_den".into(), DataType::Int64, true),
            ("cash_amount_raw".into(), DataType::Int64, true),
            ("cash_amount_scale".into(), DataType::UInt8, true),
            ("currency".into(), DataType::Utf8, true),
            ("announced_at_ns".into(), DataType::Int64, true),
            ("effective_at_ns".into(), DataType::Int64, true),
            ("available_at_ns".into(), DataType::Int64, true),
            ("available_date".into(), DataType::Date32, true),
            ("availability_policy".into(), DataType::Utf8, false),
            ("ingested_at_ns".into(), DataType::Int64, false),
            ("factor_price_num".into(), DataType::Int64, true),
            ("factor_price_den".into(), DataType::Int64, true),
            ("factor_qty_num".into(), DataType::Int64, true),
            ("factor_qty_den".into(), DataType::Int64, true),
            ("factor_policy_version".into(), DataType::Utf8, true),
            ("derived_from_action_id".into(), DataType::Utf8, true),
            ("source_id".into(), DataType::Utf8, false),
            ("source_revision".into(), DataType::Utf8, false),
            ("revision".into(), DataType::UInt32, false),
            ("supersedes".into(), DataType::Utf8, true),
            ("quality".into(), DataType::Utf8, false),
        ]
    );
}

/// Relationship edges (DAT-24). The weight is an exact decimal pair like every
/// canonical number, the projection carries its digest, and the two instrument
/// columns are nullable because an unresolved counterparty is still an edge.
#[test]
fn relations_schema_snapshot() {
    assert_eq!(
        snapshot(&relations_schema()),
        vec![
            ("edge_id".into(), DataType::Utf8, false),
            ("source_id".into(), DataType::Utf8, false),
            ("source_edge_id".into(), DataType::Utf8, false),
            ("relation_kind".into(), DataType::Utf8, false),
            ("source_relation_kind".into(), DataType::Utf8, true),
            ("src_node".into(), DataType::Utf8, false),
            ("src_instrument_id".into(), DataType::Utf8, true),
            ("dst_node".into(), DataType::Utf8, false),
            ("dst_instrument_id".into(), DataType::Utf8, true),
            ("period".into(), DataType::Utf8, false),
            ("weight_raw".into(), DataType::Int64, true),
            ("weight_scale".into(), DataType::UInt8, true),
            ("occurred_at_ns".into(), DataType::Int64, true),
            ("available_at_ns".into(), DataType::Int64, true),
            ("available_date".into(), DataType::Date32, true),
            ("availability_policy".into(), DataType::Utf8, false),
            ("ingested_at_ns".into(), DataType::Int64, false),
            ("revision".into(), DataType::UInt32, false),
            ("supersedes".into(), DataType::Utf8, true),
            ("attrs_json".into(), DataType::Utf8, false),
            ("attrs_sha256".into(), DataType::FixedSizeBinary(32), false),
            ("quality".into(), DataType::Utf8, false),
        ]
    );
}

/// A filing's segment/product breakdown. The amount and the stated share are
/// both exact decimal pairs and both nullable (a row states one or both), the
/// fiscal period is a pair of non-null dates, and the projection carries its
/// digest like `relations`.
#[test]
fn segments_schema_snapshot() {
    assert_eq!(
        snapshot(&segments_schema()),
        vec![
            ("segment_row_id".into(), DataType::Utf8, false),
            ("source_id".into(), DataType::Utf8, false),
            ("source_revision".into(), DataType::Utf8, false),
            ("instrument_id".into(), DataType::Utf8, false),
            ("filing_id".into(), DataType::Utf8, false),
            ("form".into(), DataType::Utf8, false),
            ("fiscal_kind".into(), DataType::Utf8, false),
            ("fiscal_start".into(), DataType::Date32, false),
            ("fiscal_end".into(), DataType::Date32, false),
            ("scope".into(), DataType::Utf8, false),
            ("basis".into(), DataType::Utf8, false),
            ("axis".into(), DataType::Utf8, false),
            ("member_raw".into(), DataType::Utf8, false),
            ("segment_name".into(), DataType::Utf8, false),
            ("metric_id".into(), DataType::Utf8, false),
            ("value_raw".into(), DataType::Int64, true),
            ("value_scale".into(), DataType::UInt8, true),
            ("currency".into(), DataType::Utf8, true),
            ("share_raw".into(), DataType::Int64, true),
            ("share_scale".into(), DataType::UInt8, true),
            ("available_at_ns".into(), DataType::Int64, true),
            ("available_date".into(), DataType::Date32, true),
            ("availability_policy".into(), DataType::Utf8, false),
            ("ingested_at_ns".into(), DataType::Int64, false),
            ("revision".into(), DataType::UInt32, false),
            ("supersedes".into(), DataType::Utf8, true),
            ("attrs_json".into(), DataType::Utf8, false),
            ("attrs_sha256".into(), DataType::FixedSizeBinary(32), false),
            ("quality".into(), DataType::Utf8, false),
        ]
    );
}

/// `decision_at` is stamped by the consumer that makes a decision. A source row
/// that carried one would let `ingested_at` be copied into it and turn our
/// receipt time into "when we decided", which is exactly the leak PIT replay
/// exists to prevent (GPT-PROPOSAL-0004 §4).
#[test]
fn canonical_source_schemas_have_no_decision_clock() {
    for schema in [
        fundamentals_schema(),
        events_schema(),
        corporate_actions_schema(),
        relations_schema(),
        segments_schema(),
    ] {
        for column in ["decision_at", "decision_at_ns", "pit_decision_at_ns"] {
            assert!(
                schema.field_with_name(column).is_err(),
                "{column} must not be a canonical source column"
            );
        }
        // Every one of them carries the same availability triple.
        assert!(
            schema
                .field_with_name("available_at_ns")
                .expect("column present")
                .is_nullable()
        );
        schema
            .field_with_name("available_date")
            .expect("available_date column");
        schema
            .field_with_name("availability_policy")
            .expect("availability_policy column");
        assert!(
            !schema
                .field_with_name("ingested_at_ns")
                .expect("column present")
                .is_nullable()
        );
    }
}

/// Money and quantities stay exact integers in every canonical source dataset:
/// no `Float64` column exists to round a filing value or a dividend into a
/// different number.
#[test]
fn canonical_source_schemas_hold_no_floats() {
    for schema in [
        fundamentals_schema(),
        events_schema(),
        corporate_actions_schema(),
        relations_schema(),
        segments_schema(),
    ] {
        for field in schema.fields() {
            assert!(
                !matches!(field.data_type(), DataType::Float64 | DataType::Float32),
                "{} is a float",
                field.name()
            );
        }
    }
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

/// Extended-session minutes live in a dataset of their own, never under `bars/`
/// (where every reader takes a minute as the regular session); intraday only.
#[test]
fn extended_session_bars_have_their_own_dataset() {
    let path = lake::bars_ext_partition(MarketId::Kr, Timeframe::M1, "2026-10-02").expect("iso");
    assert_eq!(
        path,
        "lake/canonical/bars_ext/market=KR/tf=M1/date=2026-10-02"
    );
    assert!(!path.starts_with("lake/canonical/bars/"));
    assert_eq!(
        lake::bars_ext_partition(MarketId::Us, Timeframe::M1, "2026-10-02").expect("iso"),
        "lake/canonical/bars_ext/market=US/tf=M1/date=2026-10-02"
    );
    assert!(matches!(
        lake::bars_ext_partition(MarketId::Us, Timeframe::D1, "2026-10-02"),
        Err(DomainError::InvalidField { .. })
    ));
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

/// Canonical source partitions are **coarse**: one market, one year, no symbol
/// and no date directory. These datasets arrive a handful of rows at a time, so
/// a finer grain would spend a directory, a manifest and a `CURRENT` on a few
/// kilobytes — the tiny-file failure the lake exists to end
/// (GPT-PROPOSAL-0004 §4).
#[test]
fn canonical_source_partitions_are_market_and_year() {
    assert_eq!(
        lake::fundamentals_partition(MarketId::Kr, "2025-12-31").expect("iso date"),
        "lake/canonical/fundamentals/market=KR/period=2025"
    );
    assert_eq!(
        lake::events_partition(Some(MarketId::Us), "sec_edgar", "FILING_8K", "2026-07-22")
            .expect("iso date"),
        "lake/canonical/events/market=US/source=sec_edgar/period=2026"
    );
    assert_eq!(
        lake::corporate_actions_partition(MarketId::Us, "2026-08-17").expect("iso date"),
        "lake/canonical/corporate_actions/market=US/period=2026"
    );
    // A marketwide notice belongs to no market; filing it under KR or US would
    // make the other market's scan miss it.
    assert_eq!(
        lake::events_partition(None, "sec_edgar", "NOTICE", "2026-07-22").expect("iso date"),
        "lake/canonical/events/market=GLOBAL/source=sec_edgar/period=2026"
    );
    assert_eq!(lake::MARKETWIDE, "GLOBAL");

    for path in [
        lake::fundamentals_partition(MarketId::Kr, "2025-12-31").expect("iso date"),
        lake::events_partition(None, "sec_edgar", "NOTICE", "2026-07-22").expect("iso date"),
        lake::corporate_actions_partition(MarketId::Us, "2026-08-17").expect("iso date"),
    ] {
        assert!(!path.contains("symbol="), "{path}");
        assert!(!path.contains("date="), "{path}");
    }
}

/// `events.v1` is filed per source family between market and year
/// (DAT-24c): one collector's commit rewrites its own rows, not every other
/// source's year. A multi-feed dump source splits per kind, so a daily insider
/// delta does not rewrite the year's 13F holdings.
#[test]
fn events_partitions_are_market_source_family_and_year() {
    assert_eq!(lake::EVENTS_PER_KIND_SOURCES, ["luxalgo_mt"]);
    for (source, kind, family) in [
        ("dart_ds005", "MAJOR_REPORT", "dart_ds005"),
        ("massive_ca", "CORPORATE_ACTION", "massive_ca"),
        ("kis_vi", "VI_TRIGGER", "kis_vi"),
        (
            "luxalgo_mt",
            "INSTITUTIONAL_HOLDING",
            "luxalgo_mt_institutional_holding",
        ),
        (
            "luxalgo_mt",
            "INSIDER_TRANSACTION",
            "luxalgo_mt_insider_transaction",
        ),
    ] {
        assert_eq!(
            lake::events_source_family(source, kind).expect("path words"),
            family
        );
    }
    assert_eq!(
        lake::events_partition(
            Some(MarketId::Kr),
            "dart_ds005",
            "MAJOR_REPORT",
            "2026-10-02"
        )
        .expect("valid"),
        "lake/canonical/events/market=KR/source=dart_ds005/period=2026"
    );
    assert_eq!(
        lake::events_partition(
            Some(MarketId::Us),
            "luxalgo_mt",
            "INSTITUTIONAL_HOLDING",
            "2026-08-14"
        )
        .expect("valid"),
        "lake/canonical/events/market=US/source=luxalgo_mt_institutional_holding/period=2026"
    );
    assert_eq!(
        lake::events_partition(None, "luxalgo_mt", "FED_COMMUNICATION", "2026-09-30")
            .expect("valid"),
        "lake/canonical/events/market=GLOBAL/source=luxalgo_mt_fed_communication/period=2026"
    );
    // The grain is a year for every family: a correction re-delivered in the
    // next month must still find the revision it corrects.
    assert_eq!(
        lake::events_partition(
            Some(MarketId::Us),
            "luxalgo_mt",
            "INSIDER_TRANSACTION",
            "2026-01-02"
        )
        .expect("valid"),
        lake::events_partition(
            Some(MarketId::Us),
            "luxalgo_mt",
            "INSIDER_TRANSACTION",
            "2026-12-31"
        )
        .expect("valid"),
    );
    assert_eq!(
        lake::events_partition_segment("US", "massive_ca", "2026"),
        "market=US/source=massive_ca/period=2026"
    );

    // No escaping into a second spelling: a source id that is not a path word,
    // or a per-kind kind that is not upper snake case, has no partition.
    for (source, kind) in [
        ("sec_edgar:submissions", "FILING"),
        ("Dart", "MAJOR_REPORT"),
        ("", "MAJOR_REPORT"),
        ("luxalgo_mt", "insider"),
        ("luxalgo_mt", "INSIDER TRANSACTION"),
        ("luxalgo_mt", "_X"),
    ] {
        assert!(
            lake::events_partition(Some(MarketId::Us), source, kind, "2026-08-14").is_err(),
            "{source:?}/{kind:?}"
        );
    }
}

/// The caller always passes the row's own date and the truncation happens in
/// one place, exactly as it does for bars: a consumer that slices `&date[..4]`
/// itself is a second copy of the rule, and the day the two disagree the rows
/// land where no reader looks.
#[test]
fn canonical_period_truncates_the_callers_date() {
    use lake::PartitionGrain;

    for (date, label) in [
        ("2026-01-01", "2026"),
        ("2026-12-31", "2026"),
        ("2024-02-29", "2024"),
        ("2027-01-01", "2027"),
    ] {
        let period = lake::canonical_period(date).expect("iso date");
        assert_eq!(period.grain, PartitionGrain::Year, "{date}");
        assert_eq!(period.label, label, "{date}");
        assert_eq!(period.segment(), format!("period={label}"), "{date}");
    }

    // Every day of one year is one partition; the next year is another.
    let y2026 = lake::corporate_actions_partition(MarketId::Kr, "2026-01-02").expect("iso date");
    assert_eq!(
        lake::corporate_actions_partition(MarketId::Kr, "2026-12-30").expect("iso date"),
        y2026
    );
    assert_ne!(
        lake::corporate_actions_partition(MarketId::Kr, "2027-01-04").expect("iso date"),
        y2026
    );

    for bad in ["2026", "2026-9-20", "20260920", "", "abcd-ef-gh"] {
        assert!(
            matches!(lake::canonical_period(bad), Err(DomainError::InvalidDate)),
            "{bad:?} must be refused"
        );
        assert!(
            lake::fundamentals_partition(MarketId::Kr, bad).is_err(),
            "{bad:?}"
        );
        assert!(
            lake::events_partition(None, "sec_edgar", "NOTICE", bad).is_err(),
            "{bad:?}"
        );
        assert!(
            lake::corporate_actions_partition(MarketId::Us, bad).is_err(),
            "{bad:?}"
        );
    }
}
