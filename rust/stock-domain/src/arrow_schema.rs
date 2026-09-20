//! Arrow schemas for the canonical columnar layer (`ARCHITECTURE.md` §6).
//!
//! These are the in-memory canonical representation and, via Parquet, the
//! on-disk one. Two rules show up in every schema:
//!
//! * prices are `Int64` tick raw values with a companion `price_scale`, never
//!   `Float64`;
//! * a value that may genuinely be absent is `nullable` and is accompanied by a
//!   `quality` column, so `MISSING` is never written as `0`.

use std::collections::HashMap;

use arrow::datatypes::{DataType, Field, Schema};

code_enum! {
    /// Bar timeframe.
    ///
    /// Matches the playbook TF roles of `STRATEGY.md` §3-5 — swing runs 60m
    /// primary, 1D/1W context and 15m/30m trigger. The 4h bar was retired in the
    /// v2 answer key, so it is deliberately absent.
    pub enum Timeframe {
        /// One second (HOT stream aggregation).
        S1 => "S1",
        /// One minute.
        M1 => "M1",
        /// Five minutes.
        M5 => "M5",
        /// Fifteen minutes (trigger TF).
        M15 => "M15",
        /// Thirty minutes (trigger TF).
        M30 => "M30",
        /// One hour (swing primary TF).
        H1 => "H1",
        /// One day (context TF).
        D1 => "D1",
        /// One week (context TF).
        W1 => "W1",
    }
}

/// OHLCV bars for one timeframe.
///
/// `tf` is recorded in schema metadata under `timeframe`; the field layout is
/// identical across timeframes so one reader handles all of them.
pub fn bars_schema(tf: Timeframe) -> Schema {
    let fields = vec![
        Field::new("instrument_id", DataType::Utf8, false),
        Field::new("market", DataType::Utf8, false),
        Field::new("ts_ns", DataType::Int64, false),
        Field::new("open", DataType::Int64, false),
        Field::new("high", DataType::Int64, false),
        Field::new("low", DataType::Int64, false),
        Field::new("close", DataType::Int64, false),
        Field::new("price_scale", DataType::UInt8, false),
        Field::new("volume", DataType::Int64, false),
        // Not every provider reports traded value; absent stays absent.
        Field::new("turnover", DataType::Int64, true),
        Field::new("pit_available_at_ns", DataType::Int64, false),
        Field::new("quality", DataType::Utf8, false),
        Field::new("source_id", DataType::Utf8, false),
        // Bar identity = instrument/market/tf/interval/revision (IMP-50 §8): a late
        // tick inside the grace window re-issues the same interval as revision+1;
        // the same `ts_ns` can therefore carry more than one row and readers pick
        // the highest revision. Never overwrite a row that a decision already read.
        Field::new("revision", DataType::UInt32, false),
    ];
    let metadata = HashMap::from([("timeframe".to_string(), tf.code().to_string())]);
    Schema::new_with_metadata(fields, metadata)
}

/// Long-format feature values.
///
/// `value_kind` ([`crate::feature::FeatureValueKind`]) decides which value column
/// carries the number: `RATIO`/`STAT`/`PROB` use `value`, while `PRICE`/`MONEY`/
/// `QTY` use the integer pair `value_raw` + `value_scale` and leave `value` NULL.
/// A price-unit feature stored as `f64` can round differently in live and replay
/// and the drift reaches an order price (IN-0012 P1-3). The `feature_id -> kind`
/// registry and its compile-time check belong to the strategy compiler (S8 C).
///
/// Every value column is nullable: a feature that could not be computed is `NULL`
/// with a `quality` of `MISSING`/`UNSUPPORTED`, never `0.0`.
pub fn features_schema() -> Schema {
    Schema::new(vec![
        Field::new("instrument_id", DataType::Utf8, false),
        Field::new("ts_ns", DataType::Int64, false),
        Field::new("feature_id", DataType::Utf8, false),
        Field::new("feature_version", DataType::Utf8, false),
        Field::new("value_kind", DataType::Utf8, false),
        Field::new("value", DataType::Float64, true),
        Field::new("value_raw", DataType::Int64, true),
        Field::new("value_scale", DataType::UInt8, true),
        Field::new("sample_n", DataType::Int32, true),
        Field::new("confidence", DataType::Float64, true),
        Field::new("available_at_ns", DataType::Int64, false),
        Field::new("quality", DataType::Utf8, false),
    ])
}

/// Candidate registry history. Display and measurement only — never an order signal.
///
/// `strategy_version`, `structural_scope`, `horizon` and `discovery_epoch` are
/// projected out of the candidate id (all six identity elements of
/// `STRATEGY.md:151`) so a scan can group discovery cycles without re-parsing
/// strings. `terminal_reason` and
/// `ended_at_engine_ns` are NULL while the candidate is live; once it closes they
/// are what lets replay and "why no trade" reconstruct the expiry instead of
/// finding a deleted row (IN-0013). `ended_at_engine_ns` is the **ENGINE** clock
/// — when the runtime judged the candidate over, not when the market moved.
pub fn candidates_schema() -> Schema {
    Schema::new(vec![
        Field::new("candidate_id", DataType::Utf8, false),
        Field::new("instrument_id", DataType::Utf8, false),
        Field::new("market", DataType::Utf8, false),
        Field::new("strategy_id", DataType::Utf8, false),
        Field::new("strategy_version", DataType::Utf8, false),
        Field::new("structural_scope", DataType::Utf8, false),
        Field::new("horizon", DataType::Utf8, false),
        Field::new("discovery_epoch", DataType::UInt32, false),
        Field::new("state", DataType::Utf8, false),
        Field::new("family", DataType::Utf8, false),
        Field::new("discovery_axis", DataType::Utf8, false),
        Field::new("created_at_ns", DataType::Int64, false),
        Field::new("revision", DataType::UInt32, false),
        Field::new("terminal_reason", DataType::Utf8, true),
        Field::new("ended_at_engine_ns", DataType::Int64, true),
    ])
}

/// Durable decision transitions (`ARCHITECTURE.md` §8 event sourcing).
///
/// `ordering_seq` is the causal engine sequence; the four `pit_*` columns keep
/// the decision reconstructible from what was knowable at the time.
pub fn decisions_schema() -> Schema {
    Schema::new(vec![
        Field::new("decision_id", DataType::Utf8, false),
        Field::new("kind", DataType::Utf8, false),
        Field::new("instrument_id", DataType::Utf8, false),
        Field::new("scenario_id", DataType::Utf8, false),
        Field::new("scenario_revision", DataType::UInt32, false),
        Field::new("ordering_seq", DataType::UInt64, false),
        Field::new("pit_occurred_at_ns", DataType::Int64, false),
        Field::new("pit_available_at_ns", DataType::Int64, false),
        Field::new("pit_ingested_at_ns", DataType::Int64, false),
        Field::new("pit_decision_at_ns", DataType::Int64, false),
        Field::new("fingerprint", DataType::Utf8, false),
        Field::new("payload_json", DataType::Utf8, false),
    ])
}
