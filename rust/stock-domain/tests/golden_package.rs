//! `PositionPin` as a canonical validated value (`GPT-AUTO-CHECK-8c-0006`
//! P1-3).
//!
//! The pin is the provenance netting, fill attribution and the lot book copy
//! verbatim into persistent lot ownership, so every rule that makes it a fact
//! rather than a string bag has to hold at the one door it enters by
//! ([`PositionPin::new`]) — including when that door is serde.
//!
//! Three layers:
//!
//! 1. **Construction** — each of the eight axes rejected blank, and
//!    `package_hash` rejected in every shape that is not a sha256 digest.
//! 2. **Wire** — the serialized document is unchanged (field names and order
//!    are `strategies/schema/strategy_package.v1.json` `$defs.position_pin`),
//!    round-trips, and a hand-written document is validated on the way in
//!    rather than trusted.
//! 3. **Comparison** — [`PositionPin::differences`] names exactly the axes that
//!    moved, in [`POSITION_PIN_FIELDS`] order.

use stock_domain::error::DomainError;
use stock_domain::package::{POSITION_PIN_FIELDS, PositionPin};

/// The one shape `package_hash` accepts: 64 lower-case hex characters, which is
/// what `stock_domain::package::package_hash` emits.
const HASH: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

/// The eight axes of a well-formed pin, in declaration order, as `new` takes
/// them.
fn axes() -> [String; 8] {
    [
        "S04_SWING_BREAKOUT@1.0.0".to_string(),
        HASH.to_string(),
        "1.0.0".to_string(),
        "SCN-77".to_string(),
        String::new(), // placeholder: scenario_revision is a u32, see `pin_from`
        "pm.swing.v1".to_string(),
        "ENT-9".to_string(),
        "S04_SWING_BREAKOUT".to_string(),
    ]
}

/// Builds a pin from [`axes`], with `revision` for the one numeric axis.
fn pin_from(axes: [String; 8], revision: u32) -> Result<PositionPin, DomainError> {
    let [
        package_id,
        hash,
        version,
        scenario,
        _,
        policy,
        decision,
        owner,
    ] = axes;
    PositionPin::new(
        package_id, hash, version, scenario, revision, policy, decision, owner,
    )
}

fn pin() -> PositionPin {
    pin_from(axes(), 3).expect("well-formed pin")
}

// ── construction ─────────────────────────────────────────────────────────────

/// The happy path, and the accessors that replaced the public fields.
#[test]
fn a_well_formed_pin_reads_back_every_axis() {
    let pin = pin();
    assert_eq!(pin.strategy_package_id(), "S04_SWING_BREAKOUT@1.0.0");
    assert_eq!(pin.package_hash(), HASH);
    assert_eq!(pin.package_version(), "1.0.0");
    assert_eq!(pin.scenario_id(), "SCN-77");
    assert_eq!(pin.originating_scenario_revision(), 3);
    assert_eq!(pin.position_policy_version(), "pm.swing.v1");
    assert_eq!(pin.entry_decision_id(), "ENT-9");
    assert_eq!(pin.management_owner_strategy(), "S04_SWING_BREAKOUT");
}

/// Every textual axis is required. Before P1-3 only the owner was checked, so a
/// pin could carry a blank package version or entry decision into a lot that
/// can never be migrated away from it.
///
/// The blank forms are all three a caller produces: empty, spaces, a tab — the
/// check is `trim`, not `is_empty`.
#[test]
fn every_textual_axis_is_rejected_blank() {
    for (index, field) in POSITION_PIN_FIELDS.into_iter().enumerate() {
        if field == "scenario_revision" {
            continue;
        }
        for blank in ["", "   ", "\t"] {
            let mut bad = axes();
            bad[index] = blank.to_string();
            match pin_from(bad, 3) {
                // The hash axis has the stricter rule and answers with it.
                Err(DomainError::InvalidField { field: named, .. }) if field == "package_hash" => {
                    assert_eq!(named, "position_pin.package_hash");
                }
                Err(DomainError::MissingField(named)) => {
                    assert_eq!(named, format!("position_pin.{field}"));
                }
                other => panic!("{field} = {blank:?} was accepted: {other:?}"),
            }
        }
    }
}

/// `scenario_revision` has no blank form and `0` is a legitimate first
/// revision, so the numeric axis is taken as given — stated here so that
/// "u32 unchecked" is a decision on the record and not an omission.
#[test]
fn scenario_revision_zero_is_a_revision_not_a_missing_value() {
    assert_eq!(
        pin_from(axes(), 0)
            .expect("revision 0 is valid")
            .originating_scenario_revision(),
        0
    );
}

/// A package is a content address (`STRATEGY.md` §3-5), and the registry
/// stores `package_id = package_hash` (`migrations/registry.sql`). Anything
/// that is not the sha256 digest shape is refused here rather than becoming
/// permanent lot provenance.
#[test]
fn the_package_hash_must_be_a_sha256_digest() {
    let cases = [
        ("hash-1", "a human label"),
        ("", "the empty string"),
        (
            "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef0",
            "65 characters",
        ),
        (
            "0123456789ABCDEF0123456789abcdef0123456789abcdef0123456789abcdef",
            "upper-case hex",
        ),
        (
            "0123456789abcdefg123456789abcdef0123456789abcdef0123456789abcde",
            "a non-hex letter",
        ),
        (
            " 123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
            "a leading space",
        ),
    ];
    for (hash, why) in cases {
        let mut bad = axes();
        bad[1] = hash.to_string();
        match pin_from(bad, 3) {
            Err(DomainError::InvalidField { field, reason }) => {
                assert_eq!(field, "position_pin.package_hash", "{why}");
                assert_eq!(reason, "must be 64 lower-case hex characters", "{why}");
            }
            other => panic!("{why} was accepted: {other:?}"),
        }
    }
}

/// The length boundary from both sides: 63 is refused, 64 is accepted.
#[test]
fn a_digest_one_character_short_is_refused() {
    let mut bad = axes();
    bad[1] = "0".repeat(63);
    assert!(matches!(
        pin_from(bad, 3),
        Err(DomainError::InvalidField { .. })
    ));
    let mut ok = axes();
    ok[1] = "0".repeat(64);
    assert!(pin_from(ok, 3).is_ok());
}

// ── wire ─────────────────────────────────────────────────────────────────────

/// The serialized document did not change when the fields became private:
/// the same eight names in the same order, which is what
/// `strategies/schema/strategy_package.v1.json` `$defs.position_pin` and the
/// Python conformance tests read.
#[test]
fn the_wire_document_is_the_frozen_field_list_in_order() {
    let json = serde_json::to_string(&pin()).expect("serializable");
    assert_eq!(
        json,
        concat!(
            r#"{"strategy_package_id":"S04_SWING_BREAKOUT@1.0.0","#,
            r#""package_hash":"0123456789abcdef0123456789abcdef"#,
            r#"0123456789abcdef0123456789abcdef","#,
            r#""package_version":"1.0.0","scenario_id":"SCN-77","#,
            r#""scenario_revision":3,"position_policy_version":"pm.swing.v1","#,
            r#""entry_decision_id":"ENT-9","#,
            r#""management_owner_strategy":"S04_SWING_BREAKOUT"}"#,
        )
    );
    assert_eq!(
        serde_json::from_str::<PositionPin>(&json).expect("round trip"),
        pin()
    );
}

/// Deserialization is not a second door: a hand-written document runs the same
/// constructor, so a ledger row rewritten to hold a label instead of a digest
/// is refused on the way back in.
#[test]
fn a_hand_written_document_is_validated_not_trusted() {
    let json = serde_json::to_string(&pin()).expect("serializable");

    let mislabelled = json.replace(HASH, "hash-1");
    assert_ne!(mislabelled, json, "the replacement must actually apply");
    assert!(serde_json::from_str::<PositionPin>(&mislabelled).is_err());

    for field in POSITION_PIN_FIELDS {
        if field == "scenario_revision" || field == "package_hash" {
            continue;
        }
        let blanked = blank_field(&json, field);
        assert_ne!(blanked, json, "{field}: the replacement must apply");
        assert!(
            serde_json::from_str::<PositionPin>(&blanked).is_err(),
            "{field} arrived blank through serde"
        );
    }
}

/// Blanks one string field of a serialized pin, leaving the rest alone.
fn blank_field(json: &str, field: &str) -> String {
    let key = format!("\"{field}\":\"");
    let start = json.find(&key).expect("field present") + key.len();
    let end = start + json[start..].find('"').expect("closing quote");
    format!("{}{}", &json[..start], &json[end..])
}

/// An unknown key is a document this crate did not write: accepting it would
/// let a writer smuggle a field the pin does not model past the validator.
#[test]
fn an_unknown_field_is_refused() {
    let json = serde_json::to_string(&pin()).expect("serializable");
    let extended = json.replace(
        r#""management_owner_strategy""#,
        r#""advisory_owner":"S99","management_owner_strategy""#,
    );
    assert_ne!(extended, json, "the replacement must actually apply");
    assert!(serde_json::from_str::<PositionPin>(&extended).is_err());
}

// ── comparison ───────────────────────────────────────────────────────────────

/// [`PositionPin::differences`] is what `stock_execution::lot` refuses a pin
/// migration with. It must name every axis that moved and nothing else.
#[test]
fn differences_names_exactly_the_axes_that_moved() {
    let base = pin();
    assert!(base.differences(&pin()).is_empty());

    for (index, field) in POSITION_PIN_FIELDS.into_iter().enumerate() {
        let moved = if field == "scenario_revision" {
            pin_from(axes(), 4).expect("other revision")
        } else {
            let mut other = axes();
            other[index] = if field == "package_hash" {
                "a".repeat(64)
            } else {
                format!("{}-moved", other[index])
            };
            pin_from(other, 3).expect("other pin")
        };
        assert_eq!(base.differences(&moved), vec![field]);
    }

    let mut both = axes();
    both[1] = "a".repeat(64);
    both[6] = "ENT-10".to_string();
    assert_eq!(
        base.differences(&pin_from(both, 3).expect("other pin")),
        vec!["package_hash", "entry_decision_id"],
        "reported in POSITION_PIN_FIELDS order"
    );
}
