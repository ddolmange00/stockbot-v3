//! Golden 3 (S8A spec §3, §8-2.4, §9-1 capital): authoring policy and runtime
//! request are different contracts.
//!
//! A `strategy.toml` declares *how* to size (policy references). The concrete
//! loss amount depends on entry price, invalidation geometry, quantity and
//! account state, so it can only exist per scenario instance (IN-0012 P0-3).

use stock_domain::capital::{CapitalPolicy, CapitalRequest, CapitalRequestBody};
use stock_domain::error::DomainError;
use stock_domain::numeric::Fixed;
use stock_domain::scenario::Horizon;

fn money(raw: i64) -> Fixed {
    Fixed::new(raw, 0).expect("scale 0")
}

fn risk_body() -> CapitalRequestBody {
    CapitalRequestBody::risk_based(Some(money(150_000)), 3).expect("loss defined")
}

/// STRATEGY.md:140 requires the request to declare planned tranches,
/// loss-at-invalidation, horizon, capital occupancy and exposure.
fn request(body: CapitalRequestBody) -> Result<CapitalRequest, DomainError> {
    CapitalRequest::new(
        "SCN-77".to_string(),
        3,
        Horizon::Weeks,
        money(2_000_000),
        money(2_000_000),
        body,
    )
}

// ---------------------------------------------------------------- authoring

#[test]
fn authoring_policy_carries_references_never_money() {
    let policy =
        CapitalPolicy::risk_based("risk.budget.v1", "tranche.ladder.v1", "loss.structural.v1")
            .expect("refs present");
    let json = serde_json::to_string(&policy).expect("serializable");
    assert!(json.contains("RISK_BASED"), "{json}");
    assert!(
        !json.contains("loss_at_invalidation"),
        "a package must not declare a concrete loss: {json}"
    );
    assert_eq!(policy.kind_code(), "RISK_BASED");
}

#[test]
fn authoring_policy_rejects_blank_references() {
    assert!(matches!(
        CapitalPolicy::risk_based("", "tranche.ladder.v1", "loss.structural.v1"),
        Err(DomainError::MissingField(_))
    ));
    assert!(matches!(
        CapitalPolicy::risk_based("risk.budget.v1", "  ", "loss.structural.v1"),
        Err(DomainError::MissingField(_))
    ));
    assert!(matches!(
        CapitalPolicy::risk_based("risk.budget.v1", "tranche.ladder.v1", ""),
        Err(DomainError::MissingField(_))
    ));
    assert!(matches!(
        CapitalPolicy::target_weight(250, ""),
        Err(DomainError::MissingField(_))
    ));
    assert!(matches!(
        CapitalPolicy::fixed_notional(""),
        Err(DomainError::MissingField(_))
    ));
}

#[test]
fn authoring_policy_refuses_money_and_unknown_fields_through_serde() {
    let with_money = r#"{"kind":"RISK_BASED","risk_budget_policy_ref":"r",
        "tranche_policy_ref":"t","loss_definition_ref":"l",
        "loss_at_invalidation":{"raw":1,"scale":0}}"#;
    assert!(serde_json::from_str::<CapitalPolicy>(with_money).is_err());

    let blank = r#"{"kind":"FIXED_NOTIONAL","notional_policy_ref":""}"#;
    assert!(serde_json::from_str::<CapitalPolicy>(blank).is_err());

    let ok = r#"{"kind":"TARGET_WEIGHT","target_weight_bps":250,
        "accumulation_plan_ref":"acc.v1"}"#;
    let parsed: CapitalPolicy = serde_json::from_str(ok).expect("valid policy");
    assert_eq!(parsed.kind_code(), "TARGET_WEIGHT");
}

// ------------------------------------------------------------------ runtime

#[test]
fn runtime_request_is_bound_to_a_scenario_revision() {
    let req = request(risk_body()).expect("valid");
    assert_eq!(req.scenario_id, "SCN-77");
    assert_eq!(req.scenario_revision, 3);
    assert_eq!(req.kind_code(), "RISK_BASED");

    assert!(matches!(
        CapitalRequest::new(
            String::new(),
            1,
            Horizon::Weeks,
            money(1),
            money(1),
            risk_body()
        ),
        Err(DomainError::MissingField(_))
    ));
}

#[test]
fn runtime_request_declares_horizon_occupancy_and_exposure() {
    let req = request(risk_body()).expect("valid");
    assert_eq!(req.horizon, Horizon::Weeks);
    assert_eq!(req.requested_capital.raw(), 2_000_000);
    assert_eq!(req.exposure_notional.raw(), 2_000_000);

    for (capital, exposure) in [(-1_i64, 0_i64), (0, -1)] {
        assert!(
            matches!(
                CapitalRequest::new(
                    "SCN-1".to_string(),
                    1,
                    Horizon::Days,
                    money(capital),
                    money(exposure),
                    risk_body()
                ),
                Err(DomainError::InvalidField { .. })
            ),
            "capital {capital} / exposure {exposure} must be refused"
        );
    }
}

#[test]
fn risk_based_without_loss_definition_is_rejected() {
    assert!(matches!(
        CapitalRequestBody::risk_based(None, 3),
        Err(DomainError::MissingLossDefinition)
    ));
}

#[test]
fn risk_based_with_zero_tranches_is_rejected() {
    assert!(matches!(
        CapitalRequestBody::risk_based(Some(money(150_000)), 0),
        Err(DomainError::InvalidTranches)
    ));
}

#[test]
fn risk_based_with_loss_definition_compiles() {
    match risk_body() {
        CapitalRequestBody::RiskBased {
            loss_at_invalidation,
            planned_tranches,
        } => {
            assert_eq!(loss_at_invalidation.raw(), 150_000);
            assert_eq!(planned_tranches, 3);
        }
        other => panic!("unexpected variant: {other:?}"),
    }
}

/// ACCUMULATE needs how much of the target is still open and how much is already
/// working, which only the runtime knows.
#[test]
fn target_weight_request_carries_progress_and_no_r_fields() {
    let body = CapitalRequestBody::TargetWeight {
        target_weight_bps: 250,
        accumulation_plan: "ACC_V1".to_string(),
        remaining_bps: 150,
        pending_qty: money(40),
    };
    let req = request(body).expect("valid");
    let json = serde_json::to_string(&req).expect("serializable");
    assert!(json.contains("TARGET_WEIGHT"), "{json}");
    assert!(json.contains("remaining_bps"), "{json}");
    assert!(!json.contains("loss_at_invalidation"), "{json}");
}

#[test]
fn unknown_fields_are_refused_on_every_runtime_variant() {
    let smuggled = r#"{"scenario_id":"SCN-1","scenario_revision":1,"horizon":"WEEKS",
        "requested_capital":{"raw":1,"scale":0},"exposure_notional":{"raw":1,"scale":0},
        "body":{"kind":"TARGET_WEIGHT","target_weight_bps":250,
        "accumulation_plan":"ACC_V1","remaining_bps":150,
        "pending_qty":{"raw":40,"scale":0},
        "loss_at_invalidation":{"raw":1,"scale":0}}}"#;
    assert!(serde_json::from_str::<CapitalRequest>(smuggled).is_err());
}

#[test]
fn fixed_notional_round_trips_through_serde() {
    let req = request(CapitalRequestBody::FixedNotional {
        notional: money(1_000_000),
    })
    .expect("valid");
    let json = serde_json::to_string(&req).expect("serializable");
    let back: CapitalRequest = serde_json::from_str(&json).expect("deserializable");
    assert_eq!(req, back);
    assert_eq!(req.kind_code(), "FIXED_NOTIONAL");
}

/// GPT-AUTO-CHECK-0001: the wire/storage path must enforce the same body
/// invariants as the constructor. A stored or IPC-delivered request that the
/// constructor would refuse is refused on deserialization too.
#[test]
fn body_invariants_are_enforced_on_the_wire() {
    let envelope = |body: &str| {
        format!(
            r#"{{"scenario_id":"SCN-1","scenario_revision":1,"horizon":"WEEKS",
            "requested_capital":{{"raw":1,"scale":0}},"exposure_notional":{{"raw":1,"scale":0}},
            "body":{body}}}"#
        )
    };
    let invalid = [
        // RISK_BASED with zero tranches
        r#"{"kind":"RISK_BASED","loss_at_invalidation":{"raw":150000,"scale":0},"planned_tranches":0}"#,
        // negative loss definition (would credit the account)
        r#"{"kind":"RISK_BASED","loss_at_invalidation":{"raw":-1,"scale":0},"planned_tranches":3}"#,
        // zero loss definition (1R denominator of zero)
        r#"{"kind":"RISK_BASED","loss_at_invalidation":{"raw":0,"scale":0},"planned_tranches":3}"#,
        // FIXED_NOTIONAL with negative notional
        r#"{"kind":"FIXED_NOTIONAL","notional":{"raw":-5,"scale":0}}"#,
        // blank accumulation plan
        r#"{"kind":"TARGET_WEIGHT","target_weight_bps":250,"accumulation_plan":"  ","remaining_bps":150,"pending_qty":{"raw":0,"scale":0}}"#,
        // remaining beyond target
        r#"{"kind":"TARGET_WEIGHT","target_weight_bps":250,"accumulation_plan":"ACC_V1","remaining_bps":251,"pending_qty":{"raw":0,"scale":0}}"#,
        // negative pending quantity
        r#"{"kind":"TARGET_WEIGHT","target_weight_bps":250,"accumulation_plan":"ACC_V1","remaining_bps":150,"pending_qty":{"raw":-1,"scale":0}}"#,
    ];
    for body in invalid {
        assert!(
            serde_json::from_str::<CapitalRequestBody>(body).is_err(),
            "body must be refused on its own: {body}"
        );
        assert!(
            serde_json::from_str::<CapitalRequest>(&envelope(body)).is_err(),
            "request must be refused: {body}"
        );
    }
    let ok = r#"{"kind":"RISK_BASED","loss_at_invalidation":{"raw":150000,"scale":0},"planned_tranches":3}"#;
    let parsed: CapitalRequest = serde_json::from_str(&envelope(ok)).expect("valid request");
    assert_eq!(parsed.body, risk_body());
}

/// A body assembled field-by-field in process is checked when it is bound to a
/// request, so bypassing `risk_based()` does not bypass the invariant.
#[test]
fn directly_built_invalid_body_is_refused_by_request_new() {
    let zero_tranches = CapitalRequestBody::RiskBased {
        loss_at_invalidation: money(150_000),
        planned_tranches: 0,
    };
    assert!(matches!(
        request(zero_tranches),
        Err(DomainError::InvalidTranches)
    ));
    let negative_notional = CapitalRequestBody::FixedNotional {
        notional: money(-1),
    };
    assert!(matches!(
        request(negative_notional),
        Err(DomainError::InvalidField { .. })
    ));
    assert!(matches!(
        CapitalRequestBody::risk_based(Some(money(0)), 3),
        Err(DomainError::InvalidField { .. })
    ));
}
