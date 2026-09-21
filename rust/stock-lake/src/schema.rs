//! Schema-version registry and the reader compatibility rule (IN-0014 P0-5:
//! *"manifest 에 dataset/schema_version · additive/breaking evolution 규칙 +
//! reader compatibility matrix · migration 중 mixed read 는 명시 허용/거부"*).
//!
//! A `schema_version` string is not a label a writer chooses; it **resolves to
//! an Arrow schema** from `stock_domain::arrow_schema`, and both the writer and
//! the reader compare the data against it. Without that binding, `bars.v1` means
//! whatever the writer happened to hand in, and a column dropped upstream would
//! travel all the way to a scanner before anyone noticed.
//!
//! | dataset | version | Arrow contract |
//! |---|---|---|
//! | `bars` | `bars.v1` | [`bars_schema`] (`Timeframe::D1`) |
//! | `features` | `features.v1` | [`features_schema`] |
//! | `candidates` | `candidates.v1` | [`candidates_schema`] |
//! | `decisions` | `decisions.v1` | [`decisions_schema`] |
//! | `symbol_master` | `symbol_master.v1` | [`symbol_master_schema`] |
//!
//! Adding a version here is the deliberate act that makes a migration readable;
//! it is not something a writer can do by writing a new string into a manifest.

use arrow::datatypes::Schema;
use stock_domain::arrow_schema::{
    Timeframe, bars_schema, candidates_schema, decisions_schema, features_schema,
    symbol_master_schema,
};

use crate::error::LakeError;

/// OHLCV bars, first contract.
pub const BARS_V1: &str = "bars.v1";
/// Long-format features, first contract.
pub const FEATURES_V1: &str = "features.v1";
/// Candidate registry history, first contract.
pub const CANDIDATES_V1: &str = "candidates.v1";
/// Decision transitions, first contract.
pub const DECISIONS_V1: &str = "decisions.v1";
/// Symbol-master ledger, first contract (S8 E-5b, `stock-symbol`).
pub const SYMBOL_MASTER_V1: &str = "symbol_master.v1";

/// Datasets this build can read or write, with every version it understands.
pub const KNOWN: [(&str, &[&str]); 5] = [
    ("bars", &[BARS_V1]),
    ("features", &[FEATURES_V1]),
    ("candidates", &[CANDIDATES_V1]),
    ("decisions", &[DECISIONS_V1]),
    ("symbol_master", &[SYMBOL_MASTER_V1]),
];

/// Versions this build understands for `dataset`, or `None` for an unknown
/// dataset.
pub fn known_versions(dataset: &str) -> Option<&'static [&'static str]> {
    KNOWN
        .iter()
        .find(|(name, _)| *name == dataset)
        .map(|(_, versions)| *versions)
}

/// The Arrow schema a `dataset`/`schema_version` pair is contracted to hold.
///
/// The bar timeframe is **not** part of the returned schema's identity: the
/// field layout is identical for every timeframe and the timeframe itself lives
/// in the partition path (`tf=D1`), so only `bars_schema`'s field list is the
/// contract here.
pub fn expected_schema(dataset: &str, schema_version: &str) -> Result<Schema, LakeError> {
    let Some(versions) = known_versions(dataset) else {
        return Err(LakeError::UnknownSchemaVersion {
            dataset: dataset.to_string(),
            schema_version: schema_version.to_string(),
            known: format!(
                "dataset is not in the registry (known: {})",
                KNOWN
                    .iter()
                    .map(|(name, _)| *name)
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        });
    };
    match (dataset, schema_version) {
        ("bars", BARS_V1) => Ok(bars_schema(Timeframe::D1)),
        ("features", FEATURES_V1) => Ok(features_schema()),
        ("candidates", CANDIDATES_V1) => Ok(candidates_schema()),
        ("decisions", DECISIONS_V1) => Ok(decisions_schema()),
        ("symbol_master", SYMBOL_MASTER_V1) => Ok(symbol_master_schema()),
        _ => Err(LakeError::UnknownSchemaVersion {
            dataset: dataset.to_string(),
            schema_version: schema_version.to_string(),
            known: versions.join(", "),
        }),
    }
}

/// Fail-closed compatibility check used wherever the data itself is not at hand.
pub fn check_schema_version(dataset: &str, schema_version: &str) -> Result<(), LakeError> {
    expected_schema(dataset, schema_version).map(|_| ())
}

/// Field-by-field comparison (name, type, nullability).
///
/// Schema *metadata* is deliberately excluded. `bars_schema` carries the
/// timeframe there, and the timeframe is already decided by the partition path
/// (`tf=D1`); binding a commit to the `ARROW:schema` key-value encoding on top
/// of that would make an arrow upgrade look like data corruption.
pub fn compare_fields(expected: &Schema, found: &Schema, context: &str) -> Result<(), LakeError> {
    if expected.fields().len() != found.fields().len() {
        return Err(LakeError::SchemaMismatch {
            reason: format!(
                "{context}: expected {} columns {:?}, found {} columns {:?}",
                expected.fields().len(),
                expected
                    .fields()
                    .iter()
                    .map(|f| f.name().as_str())
                    .collect::<Vec<_>>(),
                found.fields().len(),
                found
                    .fields()
                    .iter()
                    .map(|f| f.name().as_str())
                    .collect::<Vec<_>>()
            ),
        });
    }
    for (want, got) in expected.fields().iter().zip(found.fields().iter()) {
        if want.name() != got.name()
            || want.data_type() != got.data_type()
            || want.is_nullable() != got.is_nullable()
        {
            return Err(LakeError::SchemaMismatch {
                reason: format!(
                    "{context}: expected {} {:?} nullable={}, found {} {:?} nullable={}",
                    want.name(),
                    want.data_type(),
                    want.is_nullable(),
                    got.name(),
                    got.data_type(),
                    got.is_nullable()
                ),
            });
        }
    }
    Ok(())
}
