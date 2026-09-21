//! `FINAL_UNTOUCHED` open-ledger goldens (`plan/impl/IMP-70-VALIDATION.md` §2,
//! `STRATEGY.md` §11, `plan/MEA.md` MEA-15, `PLAN.md` S8 §G).
//!
//! The rows worth pinning are the ones a reviewer cannot check by reading: that
//! a refused opening leaves every earlier opening exactly where it was, that an
//! opening stamped before the last one is refused rather than sorted into
//! place, that each of the four watched axes burns the holdout **on its own**,
//! that the burn is read over every opening and not just the last, and that a
//! promotion refuses for a named reason instead of a boolean.

use stock_runtime::error::TrialError;
use stock_runtime::holdout::{
    AccessPurpose, Actor, HoldoutAccess, HoldoutAccessWire, HoldoutLedger, HoldoutStatus,
    OpenBudget, OpenBudgetWire, ResultRef, VERSION_AXES, VersionTuple, VersionTupleWire,
};
use stock_runtime::trial::{
    CostModelVersion, FeatureRevision, HoldoutId, PolicyVersion, StrategyVersion,
};

// ── fixtures ─────────────────────────────────────────────────────────────────

/// One nanosecond-denominated day, the unit every instant fixture is built in.
const DAY: i64 = 86_400_000_000_000;

/// Epoch nanoseconds of `days` days.
const fn days(days: i64) -> i64 {
    days * DAY
}

fn holdout() -> HoldoutId {
    HoldoutId::new("holdout-2026H1").expect("holdout id")
}

/// The four watched axes. Each argument is a distinct axis so a test can move
/// exactly one of them.
fn tuple(strategy: &str, feature: &str, pm: &str, cost: &str) -> VersionTuple {
    VersionTuple::new(
        StrategyVersion::new(strategy).expect("strategy version"),
        FeatureRevision::new(feature).expect("feature revision"),
        PolicyVersion::new(pm).expect("pm policy version"),
        CostModelVersion::new(cost).expect("cost model version"),
    )
}

fn baseline() -> VersionTuple {
    tuple("v1.2.0", "feat-r12", "pm-2.0", "cost-1.1")
}

fn access(opened_at_ns: i64, versions: VersionTuple) -> HoldoutAccess {
    HoldoutAccess::new(
        holdout(),
        opened_at_ns,
        Actor::new("owner").expect("actor"),
        versions,
        AccessPurpose::new("promotion check for pkg-W27").expect("purpose"),
        ResultRef::new("result://trial-0001/untouched").expect("result ref"),
    )
}

fn budget(max_opens: u32) -> OpenBudget {
    OpenBudget::new(max_opens).expect("open budget")
}

// ── append-only ──────────────────────────────────────────────────────────────

/// §2's ledger keeps every opening, in the order it happened.
#[test]
fn three_openings_are_three_rows_in_order() {
    let mut ledger = HoldoutLedger::new();
    for day in [10, 11, 12] {
        ledger
            .open(access(days(day), baseline()), budget(3))
            .expect("open");
    }

    let rows = ledger.accesses(&holdout());
    assert_eq!(ledger.open_count(&holdout()), 3);
    assert_eq!(
        rows.iter()
            .map(HoldoutAccess::opened_at_ns)
            .collect::<Vec<_>>(),
        vec![days(10), days(11), days(12)]
    );
}

/// The budget refuses the opening past the limit, and the openings that already
/// happened stay recorded — `STRATEGY.md` §11 *결과 삭제 금지*.
#[test]
fn opening_past_the_budget_is_refused_and_earlier_rows_survive() {
    let mut ledger = HoldoutLedger::new();
    ledger
        .open(access(days(10), baseline()), budget(2))
        .expect("first open");
    ledger
        .open(access(days(11), baseline()), budget(2))
        .expect("second open");
    let before = ledger.accesses(&holdout()).to_vec();

    let refused = ledger
        .open(access(days(12), baseline()), budget(2))
        .expect_err("third open must be refused");

    assert_eq!(
        refused,
        TrialError::HoldoutExhausted {
            holdout_id: "holdout-2026H1".to_string(),
            max_opens: 2,
            recorded: 2,
        }
    );
    assert_eq!(ledger.accesses(&holdout()), before.as_slice());
    assert_eq!(ledger.open_count(&holdout()), 2);
}

/// An opening stamped before the last recorded one is refused, not reordered.
#[test]
fn opened_at_regression_is_refused() {
    let mut ledger = HoldoutLedger::new();
    ledger
        .open(access(days(11), baseline()), budget(5))
        .expect("first open");

    let refused = ledger
        .open(access(days(10), baseline()), budget(5))
        .expect_err("backwards instant must be refused");

    assert_eq!(
        refused,
        TrialError::HoldoutAccessRegression {
            holdout_id: "holdout-2026H1".to_string(),
            opened_at_ns: days(10),
            previous_ns: days(11),
        }
    );
    assert_eq!(ledger.open_count(&holdout()), 1);
}

/// Two openings may share an instant: timestamp resolution is not causality.
#[test]
fn equal_instants_are_accepted() {
    let mut ledger = HoldoutLedger::new();
    ledger
        .open(access(days(11), baseline()), budget(5))
        .expect("first open");
    ledger
        .open(access(days(11), baseline()), budget(5))
        .expect("second open at the same instant");

    assert_eq!(ledger.open_count(&holdout()), 2);
}

/// A spent holdout refuses a further row however it is stamped — the budget is
/// checked before the instant.
#[test]
fn budget_is_checked_before_the_instant() {
    let mut ledger = HoldoutLedger::new();
    ledger
        .open(access(days(11), baseline()), budget(1))
        .expect("first open");

    let refused = ledger
        .open(access(days(10), baseline()), budget(1))
        .expect_err("spent holdout must refuse");

    assert!(matches!(refused, TrialError::HoldoutExhausted { .. }));
}

/// A budget of zero openings is a holdout no promotion could ever cite.
#[test]
fn zero_budget_is_refused() {
    let refused = OpenBudget::new(0).expect_err("zero budget must be refused");
    assert_eq!(
        refused,
        TrialError::InvalidField {
            field: "open_budget.max_opens".to_string(),
            reason: "must permit at least one opening".to_string(),
        }
    );
}

/// Ledgers are per holdout id: one holdout's openings never spend another's
/// budget, and iteration is in id order.
#[test]
fn holdouts_are_independent_and_iterate_in_id_order() {
    let second = HoldoutId::new("holdout-2025H2").expect("holdout id");
    let mut ledger = HoldoutLedger::new();
    ledger
        .open(access(days(10), baseline()), budget(1))
        .expect("first holdout");
    ledger
        .open(
            HoldoutAccess::new(
                second.clone(),
                days(9),
                Actor::new("owner").expect("actor"),
                baseline(),
                AccessPurpose::new("promotion check").expect("purpose"),
                ResultRef::new("result://trial-0002/untouched").expect("result ref"),
            ),
            budget(1),
        )
        .expect("second holdout");

    assert_eq!(
        ledger.holdouts().map(HoldoutId::as_str).collect::<Vec<_>>(),
        vec!["holdout-2025H2", "holdout-2026H1"]
    );
    assert_eq!(ledger.open_count(&second), 1);
}

// ── status ───────────────────────────────────────────────────────────────────

/// No opening recorded: the holdout is still final.
#[test]
fn never_opened_is_untouched() {
    let ledger = HoldoutLedger::new();
    assert_eq!(
        ledger.status(&holdout(), &baseline()),
        HoldoutStatus::Untouched
    );
}

/// Opened, nothing moved: still the same evidence.
#[test]
fn unchanged_axes_stay_opened() {
    let mut ledger = HoldoutLedger::new();
    ledger
        .open(access(days(10), baseline()), budget(2))
        .expect("first open");
    ledger
        .open(access(days(12), baseline()), budget(2))
        .expect("second open");

    assert_eq!(
        ledger.status(&holdout(), &baseline()),
        HoldoutStatus::Opened {
            count: 2,
            last_opened_at_ns: days(12),
        }
    );
}

/// Each of the four watched axes burns the holdout on its own, and reports
/// itself by name (`IMP-70` §2 *코드/feature/PM/cost*).
#[test]
fn each_axis_burns_the_holdout_alone() {
    let moved = [
        (
            "strategy_version",
            tuple("v1.3.0", "feat-r12", "pm-2.0", "cost-1.1"),
        ),
        (
            "feature_revision",
            tuple("v1.2.0", "feat-r13", "pm-2.0", "cost-1.1"),
        ),
        (
            "pm_policy_version",
            tuple("v1.2.0", "feat-r12", "pm-2.1", "cost-1.1"),
        ),
        (
            "cost_model_version",
            tuple("v1.2.0", "feat-r12", "pm-2.0", "cost-1.2"),
        ),
    ];
    assert_eq!(
        moved.iter().map(|(axis, _)| *axis).collect::<Vec<_>>(),
        VERSION_AXES.to_vec(),
        "the fixture must cover exactly the declared axes, in their order"
    );

    for (axis, current) in moved {
        let mut ledger = HoldoutLedger::new();
        ledger
            .open(access(days(10), baseline()), budget(1))
            .expect("open");

        assert_eq!(
            ledger.status(&holdout(), &current),
            HoldoutStatus::Burned {
                count: 1,
                changed_axes: vec![axis],
            },
            "{axis} alone must burn the holdout"
        );
    }
}

/// Several axes moved: every one is named, in the declared order.
#[test]
fn several_moved_axes_are_all_named_in_order() {
    let mut ledger = HoldoutLedger::new();
    ledger
        .open(access(days(10), baseline()), budget(1))
        .expect("open");

    assert_eq!(
        ledger.status(
            &holdout(),
            &tuple("v1.2.0", "feat-r13", "pm-2.0", "cost-1.2")
        ),
        HoldoutStatus::Burned {
            count: 1,
            changed_axes: vec!["feature_revision", "cost_model_version"],
        }
    );
}

/// The burn is read over every opening, not just the last: an axis that moved
/// after the first opening and was opened again afterwards still means the
/// first result was produced by something else.
#[test]
fn a_later_matching_opening_does_not_unburn_an_earlier_one() {
    let after = tuple("v1.3.0", "feat-r12", "pm-2.0", "cost-1.1");
    let mut ledger = HoldoutLedger::new();
    ledger
        .open(access(days(10), baseline()), budget(2))
        .expect("first open under the old strategy version");
    ledger
        .open(access(days(12), after.clone()), budget(2))
        .expect("second open under the new one");

    assert_eq!(
        ledger.status(&holdout(), &after),
        HoldoutStatus::Burned {
            count: 2,
            changed_axes: vec!["strategy_version"],
        }
    );
}

// ── promotion evidence ───────────────────────────────────────────────────────

/// Opened, unchanged, within the declared budget: the holdout backs a
/// promotion.
#[test]
fn promotion_evidence_accepts_an_opened_unchanged_holdout() {
    let mut ledger = HoldoutLedger::new();
    ledger
        .open(access(days(10), baseline()), budget(2))
        .expect("open");

    assert_eq!(ledger.promotion_evidence(&holdout(), &baseline()), Ok(()));
}

/// An untouched holdout is healthy and still no evidence: it produced no
/// result.
#[test]
fn promotion_evidence_refuses_an_untouched_holdout() {
    let ledger = HoldoutLedger::new();

    assert_eq!(
        ledger.promotion_evidence(&holdout(), &baseline()),
        Err(TrialError::HoldoutUntouched {
            holdout_id: "holdout-2026H1".to_string(),
        })
    );
}

/// A burned holdout refuses with the axes that burned it.
#[test]
fn promotion_evidence_refuses_a_burned_holdout() {
    let mut ledger = HoldoutLedger::new();
    ledger
        .open(access(days(10), baseline()), budget(1))
        .expect("open");

    assert_eq!(
        ledger.promotion_evidence(
            &holdout(),
            &tuple("v1.2.0", "feat-r12", "pm-2.1", "cost-1.1")
        ),
        Err(TrialError::HoldoutBurned {
            holdout_id: "holdout-2026H1".to_string(),
            changed_axes: vec!["pm_policy_version"],
        })
    );
}

/// Raising the ceiling after the fact buys more openings but not a promotion:
/// the tightest budget ever declared is what the evidence is measured against
/// (`IMP-70` §2 *제한 개봉*).
#[test]
fn promotion_evidence_refuses_a_budget_raised_after_the_fact() {
    let mut ledger = HoldoutLedger::new();
    ledger
        .open(access(days(10), baseline()), budget(2))
        .expect("first open under a budget of two");
    ledger
        .open(access(days(11), baseline()), budget(2))
        .expect("second open");
    ledger
        .open(access(days(12), baseline()), budget(5))
        .expect("third open, under a raised ceiling");

    assert_eq!(ledger.budget_floor(&holdout()), Some(2));
    assert_eq!(
        ledger.promotion_evidence(&holdout(), &baseline()),
        Err(TrialError::HoldoutExhausted {
            holdout_id: "holdout-2026H1".to_string(),
            max_opens: 2,
            recorded: 3,
        })
    );
}

// ── the row itself ───────────────────────────────────────────────────────────

/// §2's `strategy_version` is the first axis of the recorded tuple, not a
/// second copy that could disagree with it.
#[test]
fn strategy_version_reads_back_from_the_recorded_tuple() {
    let row = access(days(10), baseline());

    assert_eq!(row.strategy_version(), baseline().strategy_version());
    assert_eq!(row.strategy_version().as_str(), "v1.2.0");
}

/// A row survives a JSON round trip unchanged, and comes back through the
/// constructor rather than a struct literal.
#[test]
fn access_survives_a_json_round_trip() {
    let row = access(days(10), baseline());
    let json = serde_json::to_string(&row).expect("serialize");
    let back: HoldoutAccess = serde_json::from_str(&json).expect("deserialize");

    assert_eq!(back, row);
}

/// An unknown field is refused, not ignored.
#[test]
fn access_wire_refuses_unknown_fields() {
    let json = r#"{
        "holdout_id": "holdout-2026H1",
        "opened_at_ns": 0,
        "actor": "owner",
        "versions": {
            "strategy_version": "v1.2.0",
            "feature_revision": "feat-r12",
            "pm_policy_version": "pm-2.0",
            "cost_model_version": "cost-1.1"
        },
        "purpose": "promotion check",
        "result_ref": "result://trial-0001/untouched",
        "approved": true
    }"#;

    let refused = serde_json::from_str::<HoldoutAccess>(json).expect_err("unknown field");
    assert!(
        refused.to_string().contains("approved"),
        "unexpected message: {refused}"
    );
}

/// Every §2 string field refuses a blank value through the wire, with the field
/// path that names it.
#[test]
fn access_wire_refuses_blank_fields() {
    let blanks = [
        ("holdout_id", "holdout_access.holdout_id"),
        ("actor", "holdout_access.actor"),
        ("purpose", "holdout_access.purpose"),
        ("result_ref", "holdout_access.result_ref"),
    ];

    for (field, path) in blanks {
        let mut wire = HoldoutAccessWire {
            holdout_id: "holdout-2026H1".to_string(),
            opened_at_ns: 0,
            actor: "owner".to_string(),
            versions: VersionTupleWire {
                strategy_version: "v1.2.0".to_string(),
                feature_revision: "feat-r12".to_string(),
                pm_policy_version: "pm-2.0".to_string(),
                cost_model_version: "cost-1.1".to_string(),
            },
            purpose: "promotion check".to_string(),
            result_ref: "result://trial-0001/untouched".to_string(),
        };
        match field {
            "holdout_id" => wire.holdout_id = "   ".to_string(),
            "actor" => wire.actor = String::new(),
            "purpose" => wire.purpose = "  ".to_string(),
            _ => wire.result_ref = String::new(),
        }

        assert_eq!(
            HoldoutAccess::try_from(wire).expect_err("blank must be refused"),
            TrialError::InvalidField {
                field: path.to_string(),
                reason: "must not be blank".to_string(),
            }
        );
    }
}

/// A blank version axis is refused with the axis it belongs to.
#[test]
fn version_tuple_wire_refuses_a_blank_axis() {
    let wire = VersionTupleWire {
        strategy_version: "v1.2.0".to_string(),
        feature_revision: " ".to_string(),
        pm_policy_version: "pm-2.0".to_string(),
        cost_model_version: "cost-1.1".to_string(),
    };

    assert_eq!(
        VersionTuple::try_from(wire).expect_err("blank axis must be refused"),
        TrialError::InvalidField {
            field: "holdout_access.versions.feature_revision".to_string(),
            reason: "must not be blank".to_string(),
        }
    );
}

/// A budget survives a JSON round trip and still refuses zero through it.
#[test]
fn budget_round_trips_and_refuses_zero_through_the_wire() {
    let json = serde_json::to_string(&budget(3)).expect("serialize");
    let back: OpenBudget = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(back.max_opens(), 3);

    assert_eq!(
        OpenBudget::try_from(OpenBudgetWire { max_opens: 0 }).expect_err("zero"),
        TrialError::InvalidField {
            field: "open_budget.max_opens".to_string(),
            reason: "must permit at least one opening".to_string(),
        }
    );
}
