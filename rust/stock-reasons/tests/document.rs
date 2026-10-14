//! The registry's generated table and the desk dictionary.
//!
//! `ui/desk/src/lib/generated/reasons.v1.json` is the committed copy of
//! [`stock_reasons::registry_document`]; the desk reads it at build time. This test keeps the
//! two equal — `STOCK_REASONS_UPDATE=1` rewrites the file after a registry edit.

use std::collections::BTreeSet;
use std::path::PathBuf;

use stock_reasons::{NoTradeCode, Owner, Reason, Registry, knows, parse_legacy, registry_document};

fn desk_copy() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../ui/desk/src/lib/generated/reasons.v1.json")
}

#[test]
fn desk_dictionary_equals_the_registry() {
    let mut text = serde_json::to_string_pretty(&registry_document()).expect("document serializes");
    text.push('\n');
    let path = desk_copy();
    if std::env::var_os("STOCK_REASONS_UPDATE").is_some() {
        std::fs::write(&path, &text).expect("write the desk copy");
        return;
    }
    let committed = std::fs::read_to_string(&path)
        .expect("the desk copy exists (STOCK_REASONS_UPDATE=1 writes it)");
    assert_eq!(
        committed.replace("\r\n", "\n"),
        text,
        "reasons.v1.json is stale — rerun with STOCK_REASONS_UPDATE=1"
    );
}

#[test]
fn every_reason_parses_back_to_itself() {
    let mut seen = BTreeSet::new();
    for r in Reason::all() {
        assert!(
            seen.insert((r.owner(), r.code())),
            "(owner, code) twice: {} {}",
            r.owner().id(),
            r.code()
        );
        assert_eq!(
            Reason::parse(r.owner(), r.code()),
            Some(r),
            "{}:{}",
            r.owner().id(),
            r.code()
        );
        for alias in r.entry().aliases {
            assert_eq!(Reason::parse(r.owner(), alias), Some(r), "alias {alias}");
        }
        assert!(!r.ko().is_empty());
    }
    for o in Owner::ALL {
        assert_eq!(Owner::from_id(o.id()), Some(o));
    }
    assert_eq!(Owner::from_id("no_such_owner"), None);
}

#[test]
fn no_trade_codes_keep_the_contract_order() {
    // IMP-70 §15 · stock-runtime NoTradeReason::ALL — aggregation walks this order.
    let order = [
        "DATA_NOT_READY",
        "FAMILY_MISMATCH",
        "ENTRY_NOT_TRIGGERED",
        "SAFETY_DENY",
        "CAPITAL_DENY",
        "LIQUIDITY_DENY",
        "EXPIRED",
        "COMPETING_OPPORTUNITY",
        "THESIS_INVALIDATED",
    ];
    assert_eq!(NoTradeCode::ALL.map(NoTradeCode::code), order);
    for c in NoTradeCode::ALL {
        assert_eq!(NoTradeCode::from_code(c.code()), Some(c));
        assert_eq!(Reason::from(c).code(), c.code());
        assert_eq!(Reason::from(c).owner(), Owner::NoTrade);
        assert_eq!(
            serde_json::to_value(c).expect("serializes"),
            serde_json::json!(c.code())
        );
    }
    assert_eq!(
        NoTradeCode::from_code("UNKNOWN_REASON"),
        None,
        "unknown input is None, never a default"
    );
}

#[test]
fn the_code_catalogue_refuses_what_it_does_not_hold() {
    assert!(knows("judge", "UNJUDGED"));
    assert!(knows("judge", "PROPERTY_5"));
    assert!(knows("no_trade", "SAFETY_DENY"));
    assert!(
        !knows("judge", "SAFETY_DENY"),
        "a code of another owner is not this owner's without same_as"
    );
    assert!(!knows("judge", "NOT_A_CODE"));
    assert!(!knows("not_an_owner", "UNJUDGED"));
    assert_eq!(
        Registry.lookup("feature", "INPUT_STALE"),
        Reason::parse(Owner::Feature, "INPUT_STALE")
    );
    assert!(Registry.knows("report", "REPORT_EXPIRED"));
}

#[test]
fn composed_strings_split_into_reason_and_detail() {
    let (r, tail) = parse_legacy(
        Owner::Report,
        "REPORT_ENGINE_AUTH_FAILED: 401 invalid x-api-key",
    )
    .expect("registered");
    assert_eq!(r.code(), "REPORT_ENGINE_AUTH_FAILED");
    assert_eq!(tail, Some("401 invalid x-api-key"));
    let (r, tail) = parse_legacy(Owner::Report, "REPORT_NONE").expect("registered");
    assert_eq!((r.code(), tail), ("REPORT_NONE", None));
    assert!(parse_legacy(Owner::Report, "NOPE: x").is_none());
}

#[test]
fn input_state_rows_name_their_input() {
    let doc = registry_document();
    let inputs: BTreeSet<&str> = doc.inputs.iter().map(|i| i.id).collect();
    for r in doc
        .reasons
        .iter()
        .filter(|r| r.family == Some("input_state"))
    {
        assert!(r.input_state.is_some(), "{}:{}", r.owner, r.code);
        assert!(
            r.input.is_some_and(|i| inputs.contains(i))
                || r.args.iter().any(|a| a.name == "input" && a.ty == "input"),
            "{}:{}",
            r.owner,
            r.code
        );
    }
}
