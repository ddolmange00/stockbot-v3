//! Golden (CLEAN-5): the two core-screen datasets of the analysis lake — the field list, types and
//! nullability a writer and a reader of `core_screen.v1` / `core_screen_rows.v1` agree on, and
//! that both versions resolve through the registry.

use arrow::datatypes::DataType;
use stock_lake::analysis_schema::{
    CORE_SCREEN_DATASET, CORE_SCREEN_ROWS_DATASET, CORE_SCREEN_ROWS_V1, CORE_SCREEN_V1,
    core_screen_rows_schema_v1, core_screen_schema_v1,
};
use stock_lake::schema;

fn shape(schema: &arrow::datatypes::Schema) -> Vec<(String, String, bool)> {
    schema
        .fields()
        .iter()
        .map(|f| {
            let kind = match f.data_type() {
                DataType::Utf8 => "utf8".to_string(),
                DataType::Date32 => "date32".to_string(),
                DataType::Int32 => "i32".to_string(),
                DataType::Int64 => "i64".to_string(),
                DataType::Float64 => "f64".to_string(),
                DataType::List(item) => format!(
                    "list<{}>",
                    match item.data_type() {
                        DataType::Utf8 => "utf8",
                        DataType::Float64 => "f64",
                        _ => "?",
                    }
                ),
                other => format!("{other:?}"),
            };
            (f.name().clone(), kind, f.is_nullable())
        })
        .collect()
}

fn expect(rows: &[(&str, &str, bool)]) -> Vec<(String, String, bool)> {
    rows.iter()
        .map(|(n, k, null)| ((*n).to_string(), (*k).to_string(), *null))
        .collect()
}

#[test]
fn core_screen_head_shape() {
    assert_eq!(
        shape(&core_screen_schema_v1()),
        expect(&[
            ("market", "utf8", false),
            ("trading_date", "date32", false),
            ("generated_at_utc", "utf8", false),
            ("price_asof", "utf8", false),
            ("value_asof", "utf8", false),
            ("sector_asof", "utf8", false),
            ("momentum_start", "utf8", false),
            ("momentum_end", "utf8", false),
            ("universe_count", "i32", false),
            ("ranked_count", "i32", false),
            ("top_n", "i32", false),
            ("head_json", "utf8", false),
            ("exclusions_json", "utf8", false),
            ("document_sha256", "utf8", false),
            ("written_at_ns", "i64", false),
        ])
    );
}

#[test]
fn core_screen_rows_shape() {
    assert_eq!(
        shape(&core_screen_rows_schema_v1()),
        expect(&[
            ("market", "utf8", false),
            ("trading_date", "date32", false),
            ("rank", "i32", false),
            ("symbol", "utf8", false),
            ("name", "utf8", false),
            ("board", "utf8", false),
            ("sector", "utf8", false),
            ("sector_code", "utf8", false),
            ("percentile_basis", "utf8", false),
            ("sector_group_size", "i32", false),
            ("composite_score", "f64", false),
            ("family_names", "list<utf8>", true),
            ("family_scores", "list<f64>", true),
            ("axis_names", "list<utf8>", true),
            ("axis_percentiles", "list<f64>", true),
            ("axis_values", "list<f64>", true),
            ("market_cap_100m", "i64", true),
            ("median_turnover_krw", "f64", true),
            ("close", "f64", true),
            ("close_date", "utf8", false),
            ("fiscal_period_end", "utf8", false),
            ("months_accumulated", "i32", true),
            ("flags", "list<utf8>", true),
            ("blank_reasons", "list<utf8>", true),
            ("row_market", "utf8", true),
            ("exchange", "utf8", true),
            ("market_cap_usd", "f64", true),
            ("median_dollar_volume_usd", "f64", true),
            ("total_equity_asof", "utf8", true),
            ("shares_asof", "utf8", true),
            ("document_sha256", "utf8", false),
        ])
    );
}

#[test]
fn both_versions_resolve_through_the_registry() {
    assert_eq!(
        schema::known_versions(CORE_SCREEN_DATASET),
        Some([CORE_SCREEN_V1].as_slice())
    );
    assert_eq!(
        schema::known_versions(CORE_SCREEN_ROWS_DATASET),
        Some([CORE_SCREEN_ROWS_V1].as_slice())
    );
    assert_eq!(
        schema::expected_schema(CORE_SCREEN_DATASET, CORE_SCREEN_V1).expect("head"),
        core_screen_schema_v1()
    );
    assert_eq!(
        schema::expected_schema(CORE_SCREEN_ROWS_DATASET, CORE_SCREEN_ROWS_V1).expect("rows"),
        core_screen_rows_schema_v1()
    );
}
