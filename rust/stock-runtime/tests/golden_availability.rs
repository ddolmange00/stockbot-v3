//! Training-row availability goldens (`plan/impl/IMP-70-VALIDATION.md` §3,
//! `IN-0087`, `plan/MEA.md` MEA-15, `PLAN.md` S8 §G).
//!
//! The rows worth pinning are the boundary and the plural: that a row whose
//! feature or label lands *exactly on* the cutoff is trainable and one
//! nanosecond later is not, that a row breaking both §3 conditions reports both
//! instead of the first one found, that the immature-label refusal carries
//! `IN-0087`'s own reason code, and that a selection keeps the caller's row
//! order so two callers with the same rows get the same answer.

use stock_runtime::availability::{
    AvailabilityBreach, RowAvailability, RowAvailabilityDraft, select_trainable,
};
use stock_runtime::error::TrialError;

// ── fixtures ─────────────────────────────────────────────────────────────────

/// One nanosecond-denominated day, the unit every instant fixture is built in.
const DAY: i64 = 86_400_000_000_000;

/// Epoch nanoseconds of `days` days.
const fn days(days: i64) -> i64 {
    days * DAY
}

/// The cutoff every fixture below is checked against.
const CUTOFF: i64 = days(1_000);

/// A row that is comfortably knowable by [`CUTOFF`].
fn draft() -> RowAvailabilityDraft {
    RowAvailabilityDraft {
        feature_available_at_max_ns: days(990),
        label_window_start_ns: days(991),
        label_window_end_ns: days(996),
        label_available_at_ns: days(997),
        training_cutoff_ns: CUTOFF,
    }
}

fn row(draft: RowAvailabilityDraft) -> RowAvailability {
    RowAvailability::try_from(draft).expect("row availability")
}

// ── the two §3 conditions ────────────────────────────────────────────────────

/// The happy row: everything it states was knowable by the cutoff.
#[test]
fn a_knowable_row_is_trainable() {
    assert_eq!(row(draft()).check(CUTOFF), Ok(()));
}

/// `feature_available_at_max <= training_cutoff` is inclusive at the boundary
/// and refuses one nanosecond past it.
#[test]
fn feature_boundary_is_the_cutoff_itself() {
    let at_cutoff = row(RowAvailabilityDraft {
        feature_available_at_max_ns: CUTOFF,
        ..draft()
    });
    assert_eq!(at_cutoff.check(CUTOFF), Ok(()));

    let one_ns_late = row(RowAvailabilityDraft {
        feature_available_at_max_ns: CUTOFF + 1,
        ..draft()
    });
    let violation = one_ns_late
        .check(CUTOFF)
        .expect_err("one ns past the cutoff");
    assert_eq!(
        violation.breaches(),
        [AvailabilityBreach::FeatureAfterCutoff {
            feature_available_at_max_ns: CUTOFF + 1,
            training_cutoff_ns: CUTOFF,
        }]
    );
    assert_eq!(violation.codes(), vec!["FEATURE_AFTER_CUTOFF"]);
    assert_eq!(violation.breaches()[0].overshoot_ns(), 1);
}

/// `label_available_at <= training_cutoff` is inclusive at the boundary, and
/// one nanosecond past it is `IN-0087`'s immature label.
#[test]
fn label_boundary_is_the_cutoff_itself() {
    let at_cutoff = row(RowAvailabilityDraft {
        label_available_at_ns: CUTOFF,
        ..draft()
    });
    assert_eq!(at_cutoff.check(CUTOFF), Ok(()));

    let one_ns_late = row(RowAvailabilityDraft {
        label_available_at_ns: CUTOFF + 1,
        ..draft()
    });
    let violation = one_ns_late.check(CUTOFF).expect_err("immature label");
    assert_eq!(
        violation.breaches(),
        [AvailabilityBreach::LabelAfterCutoff {
            label_available_at_ns: CUTOFF + 1,
            training_cutoff_ns: CUTOFF,
        }]
    );
    assert_eq!(violation.codes(), vec!["LABEL_IMMATURE"]);
}

/// Both conditions broken: both are reported, feature condition first.
#[test]
fn both_conditions_are_reported_together() {
    let late = row(RowAvailabilityDraft {
        feature_available_at_max_ns: CUTOFF + 5,
        label_window_start_ns: CUTOFF + 6,
        label_window_end_ns: CUTOFF + 7,
        label_available_at_ns: CUTOFF + 8,
        training_cutoff_ns: CUTOFF,
    });

    let violation = late.check(CUTOFF).expect_err("both conditions");
    assert_eq!(
        violation.codes(),
        vec!["FEATURE_AFTER_CUTOFF", "LABEL_IMMATURE"]
    );
    assert_eq!(
        violation.to_string(),
        "FEATURE_AFTER_CUTOFF, LABEL_IMMATURE"
    );
    assert_eq!(
        violation
            .breaches()
            .iter()
            .map(|breach| breach.overshoot_ns())
            .collect::<Vec<_>>(),
        vec![5, 8]
    );
}

/// The row carries §3's fifth axis, and `check` answers about the cutoff it was
/// handed — the row's own value is provenance, never a silent substitute.
#[test]
fn the_row_carries_its_own_cutoff_and_check_uses_the_one_it_is_given() {
    let prepared = row(draft());
    assert_eq!(prepared.training_cutoff_ns(), CUTOFF);
    assert_eq!(prepared.check(prepared.training_cutoff_ns()), Ok(()));

    let earlier_fold = days(995);
    let violation = prepared.check(earlier_fold).expect_err("earlier fold");
    assert_eq!(violation.codes(), vec!["LABEL_IMMATURE"]);
}

// ── constructor invariants ───────────────────────────────────────────────────

/// A label window may be a single instant: start, end and availability all
/// equal is a degenerate window, not a malformed one.
#[test]
fn a_zero_length_label_window_is_accepted() {
    let instant = days(995);
    let degenerate = row(RowAvailabilityDraft {
        label_window_start_ns: instant,
        label_window_end_ns: instant,
        label_available_at_ns: instant,
        ..draft()
    });

    assert_eq!(degenerate.label_window_start_ns(), instant);
    assert_eq!(degenerate.label_window_end_ns(), instant);
    assert_eq!(degenerate.label_available_at_ns(), instant);
}

/// A label window that runs backwards names no window at all.
#[test]
fn a_reversed_label_window_is_refused() {
    let refused = RowAvailability::try_from(RowAvailabilityDraft {
        label_window_start_ns: days(996),
        label_window_end_ns: days(995),
        ..draft()
    })
    .expect_err("reversed window");

    assert_eq!(
        refused,
        TrialError::InvalidField {
            field: "row_availability.label_window_end_ns".to_string(),
            reason: "must not precede label_window_start_ns".to_string(),
        }
    );
}

/// A label cannot be a fact before the window it summarises has ended.
#[test]
fn a_label_available_before_its_window_ends_is_refused() {
    let refused = RowAvailability::try_from(RowAvailabilityDraft {
        label_available_at_ns: days(995),
        ..draft()
    })
    .expect_err("label before its window ends");

    assert_eq!(
        refused,
        TrialError::InvalidField {
            field: "row_availability.label_available_at_ns".to_string(),
            reason: "must not precede label_window_end_ns".to_string(),
        }
    );
}

/// A negative feature availability is not an instant this system records.
#[test]
fn a_negative_feature_availability_is_refused() {
    let refused = RowAvailability::try_from(RowAvailabilityDraft {
        feature_available_at_max_ns: -1,
        ..draft()
    })
    .expect_err("negative feature availability");

    assert_eq!(
        refused,
        TrialError::InvalidField {
            field: "row_availability.feature_available_at_max_ns".to_string(),
            reason: "must not be negative".to_string(),
        }
    );
}

/// §3 states no relation between the cutoff and the rest, so a row whose label
/// resolves long after its cutoff is constructable — and refused by `check`,
/// which is where that judgement belongs.
#[test]
fn a_cutoff_before_the_label_window_is_constructable_and_refused_by_check() {
    let future_label = row(RowAvailabilityDraft {
        feature_available_at_max_ns: days(890),
        training_cutoff_ns: days(900),
        ..draft()
    });

    assert_eq!(future_label.training_cutoff_ns(), days(900));
    assert_eq!(
        future_label.check(days(900)).expect_err("immature").codes(),
        vec!["LABEL_IMMATURE"]
    );
}

// ── selection ────────────────────────────────────────────────────────────────

/// A mixed batch: every index lands in exactly one list, both in the caller's
/// order, and each refusal keeps its own reason.
#[test]
fn selection_preserves_input_order_and_splits_every_row() {
    let rows = vec![
        row(draft()),
        row(RowAvailabilityDraft {
            feature_available_at_max_ns: CUTOFF + 1,
            ..draft()
        }),
        row(RowAvailabilityDraft {
            label_available_at_ns: CUTOFF + 2,
            ..draft()
        }),
        row(RowAvailabilityDraft {
            feature_available_at_max_ns: days(1),
            ..draft()
        }),
    ];

    let selection = select_trainable(&rows, CUTOFF);

    assert_eq!(selection.kept(), [0, 3]);
    assert_eq!(
        selection
            .rejected()
            .iter()
            .map(|(index, violation)| (*index, violation.codes()))
            .collect::<Vec<_>>(),
        vec![
            (1, vec!["FEATURE_AFTER_CUTOFF"]),
            (2, vec!["LABEL_IMMATURE"]),
        ]
    );
    assert_eq!(selection.violation(0), None);
    assert_eq!(
        selection.violation(2).map(|v| v.codes()),
        Some(vec!["LABEL_IMMATURE"])
    );
    assert_eq!(
        selection.kept().len() + selection.rejected().len(),
        rows.len()
    );
}

/// The same rows in a different order give the same per-row verdicts: a row's
/// fate never depends on its neighbours.
#[test]
fn selection_is_deterministic_and_row_local() {
    let trainable = row(draft());
    let immature = row(RowAvailabilityDraft {
        label_available_at_ns: CUTOFF + 2,
        ..draft()
    });

    let forwards = select_trainable(&[trainable, immature], CUTOFF);
    let backwards = select_trainable(&[immature, trainable], CUTOFF);
    let repeated = select_trainable(&[trainable, immature], CUTOFF);

    assert_eq!(forwards, repeated);
    assert_eq!(forwards.kept(), [0]);
    assert_eq!(backwards.kept(), [1]);
    assert_eq!(forwards.rejected()[0].1, backwards.rejected()[0].1);
}

/// An empty batch selects nothing and refuses nothing.
#[test]
fn an_empty_batch_selects_nothing() {
    let selection = select_trainable(&[], CUTOFF);

    assert!(selection.kept().is_empty());
    assert!(selection.rejected().is_empty());
}

// ── wire ─────────────────────────────────────────────────────────────────────

/// A row survives a JSON round trip unchanged, and comes back through the
/// constructor rather than a struct literal.
#[test]
fn row_survives_a_json_round_trip() {
    let original = row(draft());
    let json = serde_json::to_string(&original).expect("serialize");
    let back: RowAvailability = serde_json::from_str(&json).expect("deserialize");

    assert_eq!(back, original);
}

/// An unknown field is refused, not ignored.
#[test]
fn row_wire_refuses_unknown_fields() {
    let json = r#"{
        "feature_available_at_max_ns": 0,
        "label_window_start_ns": 1,
        "label_window_end_ns": 2,
        "label_available_at_ns": 3,
        "training_cutoff_ns": 4,
        "usable": true
    }"#;

    let refused = serde_json::from_str::<RowAvailability>(json).expect_err("unknown field");
    assert!(
        refused.to_string().contains("usable"),
        "unexpected message: {refused}"
    );
}

/// The constructor's invariants hold through serde too — the wire is not a way
/// around them.
#[test]
fn row_wire_enforces_the_constructor_invariants() {
    let json = r#"{
        "feature_available_at_max_ns": 0,
        "label_window_start_ns": 10,
        "label_window_end_ns": 5,
        "label_available_at_ns": 20,
        "training_cutoff_ns": 30
    }"#;

    let refused = serde_json::from_str::<RowAvailability>(json).expect_err("reversed window");
    assert!(
        refused
            .to_string()
            .contains("must not precede label_window_start_ns"),
        "unexpected message: {refused}"
    );
}
