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
        "INPUT_PARTIAL{input=session_activity}",
        "INPUT_STALE{input=bars_m1,as_of=1760000000000000000}",
        "INPUT_STALE{input=bars_m1,as_of=2026-10-14T02:00:00Z}",
        "INPUT_CONFLICT{input=market_event}",
        "INPUT_UNREADABLE{input=structure_setups}",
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
    let stale = ReasonRef::parse_text(
        feature(),
        "INPUT_STALE{input=bars_m1,as_of=1760000000000000000}",
    )
    .expect("stale");
    assert_eq!(
        stale.args["as_of"],
        serde_json::json!(1_760_000_000_000_000_000_i64)
    );
}

/// The judgment layer's record of a sell that went through an undecided condition, one per
/// atom and cause (lead 6e 10-14): the cause is a plain code, its input beside it.
#[test]
fn the_judge_record_reads_back() {
    let judge = Owner::from_id("judge").expect("the judge owner");
    let text = "UNKNOWN_PASSED{row=g20,atom=after_h_breach,cause=INPUT_MISSING,input=bars_m1}";
    let parsed = ReasonRef::parse_text(judge, text).expect("registered");
    assert_eq!(parsed.to_string(), text);
    assert!(ReasonRef::parse_text(judge, "UNKNOWN_PASSED{row=g20,atom=x}").is_none());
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
        // a stale input says since when (no blanket 'late')
        "INPUT_STALE{input=bars_m1}",
    ] {
        assert!(ReasonRef::parse_text(feature(), text).is_none(), "{text}");
    }
}
