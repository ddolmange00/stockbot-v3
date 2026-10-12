//! Golden 4 (S8A spec §3, §8-2.1, §10-1 scenario): the scenario envelope.
//!
//! `STRATEGY.md:195` makes a scenario an immutable, versioned object carrying
//! `scenario_id · revision · originating candidate_id · horizon · 좌표 6축 ·
//! policy_version`, with strengthen/weaken/invalidate recorded as revision
//! events. `STRATEGY.md:187` names the six coordinates: entry, stop, target,
//! invalidation (price + vocabulary), wait label, expiry — target may be absent
//! (trail mode) and ACCUMULATE has no price stop.

use stock_domain::candidate::CandidateId;
use stock_domain::error::DomainError;
use stock_domain::numeric::Fixed;
use stock_domain::scenario::{
    Horizon, Invalidation, InvalidationKind, ScenarioCoordinates, ScenarioEnvelope,
    ScenarioRevisionKind,
};

fn price(raw: i64) -> Fixed {
    Fixed::new(raw, 0).expect("scale 0")
}

fn candidate() -> CandidateId {
    CandidateId::new(
        "KRX:005930",
        "S04_SWING_BREAKOUT",
        "1.0.0",
        "DAILY_BASE",
        Horizon::Weeks,
        1,
    )
    .expect("valid identity")
}

fn coordinates(stop: Option<i64>, target: Option<i64>) -> ScenarioCoordinates {
    ScenarioCoordinates::new(
        price(71_500),
        stop.map(price),
        target.map(price),
        "AWAIT_RETEST_HOLD".to_string(),
        1_800_000_000_000_000_000,
    )
    .expect("valid coordinates")
}

fn envelope(
    coordinates: ScenarioCoordinates,
    invalidation: Vec<Invalidation>,
) -> Result<ScenarioEnvelope, DomainError> {
    ScenarioEnvelope::new(
        "SCN-1".to_string(),
        1,
        candidate(),
        Horizon::Weeks,
        "ENTITY 005930 HORIZON WEEKS STRUCTURE RANGE_STATE".to_string(),
        vec!["RETEST_HOLD".to_string()],
        coordinates,
        invalidation,
        "pm.swing.v1".to_string(),
        vec!["pm.swing.v1".to_string()],
    )
}

fn price_stop_invalidation() -> Vec<Invalidation> {
    vec![Invalidation {
        kind: InvalidationKind::PriceStop,
        spec: "close below base_low".to_string(),
    }]
}

fn acc_invalidations() -> Vec<Invalidation> {
    vec![
        Invalidation {
            kind: InvalidationKind::Thesis,
            spec: "HBM capex guidance cut".to_string(),
        },
        Invalidation {
            kind: InvalidationKind::CapitalPlan,
            spec: "tranche budget exhausted".to_string(),
        },
        Invalidation {
            kind: InvalidationKind::DataValidity,
            spec: "delisting or bar coverage loss".to_string(),
        },
    ]
}

// ------------------------------------------------------------- coordinates

#[test]
fn coordinates_carry_the_six_axes() {
    let coords = coordinates(Some(68_000), Some(79_000));
    assert_eq!(coords.entry().raw(), 71_500);
    assert_eq!(coords.stop().expect("stop").raw(), 68_000);
    assert_eq!(coords.target().expect("target").raw(), 79_000);
    assert_eq!(coords.wait_label(), "AWAIT_RETEST_HOLD");
    assert_eq!(coords.expiry_at_ns(), 1_800_000_000_000_000_000);

    // The sixth axis (invalidation) lives on the envelope, because a revision
    // owns the whole invalidation vocabulary, not one price.
    let env = envelope(coords, price_stop_invalidation()).expect("valid");
    assert_eq!(env.invalidation().len(), 1);
}

/// `target` absent is trail mode, which the queue gate explicitly allows.
#[test]
fn target_may_be_absent_for_trail_mode() {
    let coords = coordinates(Some(68_000), None);
    assert!(coords.target().is_none());
    assert!(envelope(coords, price_stop_invalidation()).is_ok());
}

/// One broken-coordinate case; a named struct keeps the table readable.
#[derive(Debug)]
struct BadCoords {
    entry: i64,
    stop: Option<i64>,
    target: Option<i64>,
    wait: &'static str,
    expiry_at_ns: i64,
    why: &'static str,
}

#[test]
fn coordinates_reject_non_positive_or_blank_axes() {
    const EXPIRY: i64 = 1_800_000_000_000_000_000;
    let good = BadCoords {
        entry: 71_500,
        stop: Some(68_000),
        target: None,
        wait: "AWAIT",
        expiry_at_ns: EXPIRY,
        why: "baseline",
    };
    let cases = [
        BadCoords {
            entry: 0,
            why: "entry must be positive",
            ..good
        },
        BadCoords {
            entry: -1,
            why: "entry must not be negative",
            ..good
        },
        BadCoords {
            stop: Some(0),
            why: "a declared stop must be positive",
            ..good
        },
        BadCoords {
            target: Some(0),
            why: "a declared target must be positive",
            ..good
        },
        BadCoords {
            wait: "   ",
            why: "wait label must not be blank",
            ..good
        },
        BadCoords {
            expiry_at_ns: 0,
            why: "expiry is one of the six axes",
            ..good
        },
    ];
    for case in cases {
        assert!(
            ScenarioCoordinates::new(
                price(case.entry),
                case.stop.map(price),
                case.target.map(price),
                case.wait.to_string(),
                case.expiry_at_ns,
            )
            .is_err(),
            "{}: {case:?}",
            case.why
        );
    }
}

// ---------------------------------------------------------------- envelope

#[test]
fn empty_invalidation_is_rejected() {
    assert!(matches!(
        envelope(coordinates(Some(68_000), None), vec![]),
        Err(DomainError::EmptyInvalidation)
    ));
}

/// A clause whose `spec` is blank is not machine-checkable, so it must not count
/// toward the ">= 1 invalidation" rule — on construction or on the wire.
#[test]
fn blank_invalidation_spec_is_rejected() {
    let blank = vec![Invalidation {
        kind: InvalidationKind::PriceStop,
        spec: "   ".to_string(),
    }];
    assert!(matches!(
        envelope(coordinates(Some(68_000), None), blank),
        Err(DomainError::MissingField(field)) if field == "scenario.invalidation.spec"
    ));
    let valid =
        envelope(coordinates(Some(68_000), None), price_stop_invalidation()).expect("valid");
    let smuggled = serde_json::to_string(&valid)
        .expect("serializable")
        .replace("close below base_low", "");
    assert!(serde_json::from_str::<ScenarioEnvelope>(&smuggled).is_err());
}

/// ACCUMULATE: `price_stop: NONE` is legal, but then the thesis / capital-plan /
/// data-validity axes must carry the invalidation instead.
#[test]
fn no_price_stop_requires_another_invalidation_axis() {
    let env =
        envelope(coordinates(None, None), acc_invalidations()).expect("ACC needs no price stop");
    assert!(env.coordinates().stop().is_none());
    assert_eq!(env.invalidation().len(), 3);
    assert!(
        !env.invalidation()
            .iter()
            .any(|i| i.kind == InvalidationKind::PriceStop)
    );
}

/// A scenario with no stop *and* only a price-stop clause invalidates on nothing.
#[test]
fn no_price_stop_with_only_a_price_stop_clause_is_refused() {
    assert!(matches!(
        envelope(coordinates(None, None), price_stop_invalidation()),
        Err(DomainError::InvalidField { .. })
    ));
}

#[test]
fn policy_version_is_required() {
    let result = ScenarioEnvelope::new(
        "SCN-1".to_string(),
        1,
        candidate(),
        Horizon::Weeks,
        "ENTITY 005930".to_string(),
        vec![],
        coordinates(Some(68_000), None),
        price_stop_invalidation(),
        "  ".to_string(),
        vec![],
    );
    assert!(matches!(result, Err(DomainError::MissingField(_))));
}

#[test]
fn envelope_exposes_every_versioned_field() {
    let env = envelope(
        coordinates(Some(68_000), Some(79_000)),
        price_stop_invalidation(),
    )
    .expect("valid");
    assert_eq!(env.scenario_id(), "SCN-1");
    assert_eq!(env.revision(), 1);
    assert_eq!(
        env.candidate_id().as_str(),
        "KRX:005930:S04_SWING_BREAKOUT@1.0.0:DAILY_BASE:WEEKS:1"
    );
    assert_eq!(env.horizon(), Horizon::Weeks);
    assert!(env.market_sentence().starts_with("ENTITY 005930"));
    assert_eq!(env.entry_opportunities(), ["RETEST_HOLD"]);
    assert_eq!(env.policy_version(), "pm.swing.v1");
    assert_eq!(env.policy_refs(), ["pm.swing.v1"]);
}

#[test]
fn an_invalid_envelope_cannot_be_deserialized() {
    let valid =
        envelope(coordinates(Some(68_000), None), price_stop_invalidation()).expect("valid");
    let json = serde_json::to_string(&valid).expect("serializable");
    let round: ScenarioEnvelope = serde_json::from_str(&json).expect("round trip");
    assert_eq!(round, valid);

    let no_invalidation = json.replace(
        &serde_json::to_string(valid.invalidation()).expect("serializable"),
        "[]",
    );
    assert!(
        serde_json::from_str::<ScenarioEnvelope>(&no_invalidation).is_err(),
        "serde must not build an envelope with zero invalidation clauses"
    );

    let blank_policy = json.replace("\"pm.swing.v1\",\"policy_refs\"", "\"\",\"policy_refs\"");
    assert_ne!(blank_policy, json, "the replacement must actually apply");
    assert!(serde_json::from_str::<ScenarioEnvelope>(&blank_policy).is_err());
}

/// The invalidation axis's price, the setup's structural level: optional,
/// above the stop, absent from the document when absent — so every revision
/// written before it reads and writes byte for byte as it did — and refused
/// from a document as from a call.
#[test]
fn the_structure_floor_is_an_optional_level_above_the_stop() {
    let plain = coordinates(Some(68_000), None);
    assert_eq!(plain.structure_floor(), None);
    let plain_json = serde_json::to_value(&plain).expect("serializable");
    assert!(plain_json.get("structure_floor").is_none(), "{plain_json}");
    let before = serde_json::json!({
        "entry": serde_json::to_value(price(71_500)).expect("price"),
        "stop": serde_json::to_value(price(68_000)).expect("price"),
        "target": null,
        "wait_label": "AWAIT_RETEST_HOLD",
        "expiry_at_ns": 1_800_000_000_000_000_000_i64,
    });
    assert_eq!(plain_json, before, "the pre-field document");
    let read: ScenarioCoordinates = serde_json::from_value(before).expect("old document");
    assert_eq!(read, plain);

    let floored = plain
        .clone()
        .with_structure_floor(price(69_000))
        .expect("above the stop");
    assert_eq!(floored.structure_floor(), Some(price(69_000)));
    let json = serde_json::to_value(&floored).expect("serializable");
    assert_eq!(
        json["structure_floor"],
        serde_json::to_value(price(69_000)).expect("price")
    );
    let round: ScenarioCoordinates = serde_json::from_value(json.clone()).expect("round trip");
    assert_eq!(round, floored);

    for refused in [68_000, 67_000, 0] {
        assert!(
            plain.clone().with_structure_floor(price(refused)).is_err(),
            "{refused}"
        );
        let mut document = json.clone();
        document["structure_floor"] = serde_json::to_value(price(refused)).expect("price");
        assert!(
            serde_json::from_value::<ScenarioCoordinates>(document).is_err(),
            "{refused} from a document"
        );
    }
    // Without a stop (ACCUMULATE) a level only has to be a price.
    let no_stop = coordinates(None, Some(80_000));
    assert!(no_stop.with_structure_floor(price(60_000)).is_ok());
}

// ---------------------------------------------------------- revision events

#[test]
fn revision_event_vocabulary_is_pinned() {
    assert_eq!(
        ScenarioRevisionKind::ALL
            .iter()
            .map(|k| k.code())
            .collect::<Vec<_>>(),
        vec![
            "SCENARIO_STRENGTHENED",
            "SCENARIO_WEAKENED",
            "SCENARIO_INVALIDATED",
        ]
    );
    assert_eq!(
        ScenarioRevisionKind::from_code("SCENARIO_WEAKENED").expect("known"),
        ScenarioRevisionKind::Weakened
    );
    assert!(matches!(
        ScenarioRevisionKind::from_code("SCENARIO_UPDATED"),
        Err(DomainError::UnknownCode(_))
    ));
}

#[test]
fn horizon_and_invalidation_codes_are_stable() {
    assert_eq!(Horizon::Intraday.code(), "INTRADAY");
    assert_eq!(Horizon::Months.code(), "MONTHS");
    assert_eq!(InvalidationKind::PriceStop.code(), "PRICE_STOP");
    assert_eq!(InvalidationKind::DataValidity.code(), "DATA_VALIDITY");
}

/// STR-32 `PB-PULL`: the ladder's legs are optional — absent from the
/// document when empty, so every earlier revision reads as it did — one or
/// two, strictly descending under the entry 71,500 and strictly above the
/// structure floor 69,000, which must be set first.
#[test]
fn ladder_legs_descend_between_the_entry_and_the_floor() {
    let plain = coordinates(Some(68_000), None);
    assert!(plain.ladder_legs().is_empty());
    assert!(
        plain.clone().with_ladder_legs(vec![price(70_000)]).is_err(),
        "no floor yet"
    );
    let floored = plain
        .with_structure_floor(price(69_000))
        .expect("above the stop");
    let json = serde_json::to_value(&floored).expect("serializable");
    assert!(json.get("ladder_legs").is_none(), "{json}");

    let legged = floored
        .clone()
        .with_ladder_legs(vec![price(70_500), price(69_500)])
        .expect("two legs");
    assert_eq!(legged.ladder_legs(), &[price(70_500), price(69_500)]);
    let document = serde_json::to_value(&legged).expect("serializable");
    let round: ScenarioCoordinates = serde_json::from_value(document.clone()).expect("round trip");
    assert_eq!(round, legged);

    for refused in [
        vec![],
        vec![price(71_500)],
        vec![price(69_000)],
        vec![price(69_500), price(70_500)],
        vec![price(70_500), price(70_500)],
        vec![price(71_000), price(70_500), price(70_000)],
    ] {
        assert!(
            floored.clone().with_ladder_legs(refused.clone()).is_err(),
            "{refused:?}"
        );
        if !refused.is_empty() {
            let mut bad = document.clone();
            bad["ladder_legs"] = serde_json::to_value(&refused).expect("prices");
            assert!(
                serde_json::from_value::<ScenarioCoordinates>(bad).is_err(),
                "{refused:?} from a document"
            );
        }
    }
}
