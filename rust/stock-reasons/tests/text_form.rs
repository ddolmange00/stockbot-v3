//! The text form of a reason (`CODE{name=value,…}`, the feature layer's causes — 8f 2026-10-14):
//! read as the row's argument types say, written back the same, refused when it is not that row.

use stock_reasons::{Owner, ReasonRef};

fn feature() -> Owner {
    Owner::from_id("feature").expect("the feature owner")
}

#[test]
fn the_feature_causes_read_and_write_back() {
    for text in [
        "INPUT_MISSING{input=bars_d1}",
        "INPUT_PARTIAL{input=session_activity,have=3,want=5}",
        "FEATURE_WARMUP{feature=atr_14,have=14,need=15}",
        "FEATURE_UNDEFINED{feature=market_event_age_ns,why=event_after_as_of}",
        "FEATURE_NOT_BUILT{feature=vwap_turnover_session}",
        "FEATURE_UNDEFINED",
    ] {
        let parsed = ReasonRef::parse_text(feature(), text).unwrap_or_else(|| panic!("{text}"));
        assert_eq!(parsed.to_string(), text);
    }
    let warmup = ReasonRef::parse_text(feature(), "FEATURE_WARMUP{feature=atr_14,have=14,need=15}")
        .expect("warmup");
    assert_eq!(warmup.args["have"], serde_json::json!(14));
    assert_eq!(warmup.args["feature"], serde_json::json!("atr_14"));
}

#[test]
fn not_the_row_is_refused() {
    for text in [
        "NO_SUCH_CODE{feature=x}",
        "FEATURE_WARMUP{feature=atr_14,have=14}",
        "FEATURE_WARMUP{feature=atr_14,have=fourteen,need=15}",
        "FEATURE_WARMUP{feature=atr_14,have=14,need=15,extra=1}",
        "FEATURE_NOT_BUILT{feature=a,feature=b}",
        "FEATURE_NOT_BUILT{feature=a",
        "FEATURE_NOT_BUILT{feature}",
        "INPUT_MISSING",
    ] {
        assert!(ReasonRef::parse_text(feature(), text).is_none(), "{text}");
    }
}
