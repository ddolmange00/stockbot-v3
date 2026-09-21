//! Trial registry / purge-embargo / labelling goldens
//! (`plan/impl/IMP-70-VALIDATION.md` §1, §2, §4, §13, `PLAN.md` S8 §G).
//!
//! The rows worth pinning here are the ones a reviewer cannot check by reading:
//! that a re-registered specification cannot move the multiplicity count, that
//! every §1 axis — including the four provenance axes `IN-0087` and `IN-0083`
//! froze (label generator version, label price basis, RNG algorithm version,
//! stream partition version) — actually reaches the digest, that purge
//! removes a training interval whose *label window* reaches into a test window
//! even though the interval itself ends before it, that the answer does not
//! depend on the order the intervals arrived in, and that a bar touching both
//! target and stop stays [`LabelOutcome::Ambiguous`] instead of being resolved
//! by a convention.
//!
//! The digest assertion is a literal computed by this crate and pinned here, so
//! a change to the framing fails loudly instead of quietly renaming every
//! historical trial.

use std::collections::BTreeSet;

use stock_domain::numeric::{Fixed, Price};
use stock_runtime::error::TrialError;
use stock_runtime::trial::{
    BarStatus, CensorReason, DataRole, ExecutionSpecHash, HoldoutId, IntervalMeta,
    LABEL_GENERATOR_VERSION, LabelBar, LabelOutcome, LabelPriceBasis, LabelSide, LabelSpec,
    PackagePin, PackagePinWire, PurgeEmbargoSpec, PurgeReason, TimeRange, TimeRangeWire,
    TrialRegistry, TrialSpec, TrialSpecDraft, TrialSpecHash, label, purge,
};

// ── fixtures ─────────────────────────────────────────────────────────────────

/// 64 lower-case hex characters, distinguishable at a glance in a failure.
fn hex64(c: char) -> String {
    core::iter::repeat_n(c, 64).collect()
}

/// One nanosecond-denominated day, the unit every interval fixture is built in.
const DAY: i64 = 86_400_000_000_000;

/// Epoch nanoseconds of `days` days.
const fn days(days: i64) -> i64 {
    days * DAY
}

fn draft() -> TrialSpecDraft {
    TrialSpecDraft {
        trial_id: "trial-0001".to_string(),
        hypothesis_id: "hyp-kr-orb".to_string(),
        parent_strategy_version: Some("v1.2.0".to_string()),
        strategy_package: PackagePinWire {
            strategy_package_id: "pkg-W27".to_string(),
            package_hash: hex64('a'),
            package_version: "3.1.0".to_string(),
        },
        universe_snapshot: "univ-2026-09-01".to_string(),
        data_generations: vec!["gen-bars-7".to_string(), "gen-news-2".to_string()],
        calendar_revision: "cal-r4".to_string(),
        corporate_action_revision: "ca-r9".to_string(),
        feature_revision: "feat-r12".to_string(),
        label_generator_version: LABEL_GENERATOR_VERSION.to_string(),
        label_price_basis: LabelPriceBasis::Adjusted,
        pm_policy_version: "pm-2.0".to_string(),
        capital_policy_version: "cap-1.4".to_string(),
        execution_model_version: "exec-0.9".to_string(),
        cost_model_version: "cost-1.1".to_string(),
        random_seed: Some(42),
        rng_algorithm_version: Some("chacha20.v1".to_string()),
        stream_partition_version: Some("stream.v1".to_string()),
        data_window: TimeRangeWire {
            start_ns: days(1_000),
            end_ns: days(1_400),
        },
        holdout_id: Some("holdout-2026H1".to_string()),
        preregistered_change_axis: "entry_threshold".to_string(),
        variants_tested: 7,
    }
}

fn spec() -> TrialSpec {
    TrialSpec::try_from(draft()).expect("trial spec")
}

fn price(raw: i64) -> Price {
    Fixed::new(raw, 2).expect("price")
}

fn bar(high: i64, low: i64, close: i64) -> LabelBar {
    LabelBar::new(price(high), price(low), price(close), BarStatus::Trading).expect("bar")
}

fn bar_status(high: i64, low: i64, close: i64, status: BarStatus) -> LabelBar {
    LabelBar::new(price(high), price(low), price(close), status).expect("bar")
}

/// The provenance every §13 golden labels under: this crate's own generator,
/// on corporate-action adjusted prices (`IN-0087`).
fn label_spec() -> LabelSpec {
    LabelSpec::new(LABEL_GENERATOR_VERSION, LabelPriceBasis::Adjusted).expect("label spec")
}

/// [`label`] under [`label_spec`], keeping just the outcome — the stamp itself
/// is pinned by `label_stamps_the_spec_that_produced_it`.
fn outcome_of(
    path: &[LabelBar],
    entry: Price,
    target: Price,
    stop: Price,
    side: LabelSide,
) -> Result<LabelOutcome, TrialError> {
    label(path, entry, target, stop, side, &label_spec()).map(|labelled| labelled.outcome())
}

fn train(start: i64, end: i64, horizon: i64) -> IntervalMeta {
    IntervalMeta::new(DataRole::Train, days(start), days(end), days(horizon))
        .expect("train interval")
}

fn test_window(start: i64, end: i64, horizon: i64) -> IntervalMeta {
    IntervalMeta::new(DataRole::Test, days(start), days(end), days(horizon)).expect("test interval")
}

/// horizon 1 day, embargo 3 days — both stated, neither a percentage (§4).
fn policy() -> PurgeEmbargoSpec {
    PurgeEmbargoSpec::new(
        "purge_embargo.kr.v1",
        days(1),
        days(3),
        "KR regular session, T+2 settlement; embargo covers the settlement tail",
    )
    .expect("purge/embargo spec")
}

// ── §1 TrialSpec: construction refusals ──────────────────────────────────────

#[test]
fn trial_spec_accepts_a_complete_specification() {
    let spec = spec();
    assert_eq!(spec.trial_id().as_str(), "trial-0001");
    assert_eq!(spec.data_generations().len(), 2);
    assert_eq!(spec.strategy_package().package_hash(), hex64('a'));
    assert_eq!(spec.data_window().start_ns(), days(1_000));
    assert_eq!(spec.random_seed(), Some(42));
    assert_eq!(spec.variants_tested(), 7);
    assert_eq!(
        spec.label_generator_version().as_str(),
        LABEL_GENERATOR_VERSION
    );
    assert_eq!(spec.label_price_basis(), LabelPriceBasis::Adjusted);
    assert_eq!(
        spec.rng_algorithm_version().map(|v| v.as_str()),
        Some("chacha20.v1")
    );
    assert_eq!(
        spec.stream_partition_version().map(|v| v.as_str()),
        Some("stream.v1")
    );
}

#[test]
fn trial_spec_rejects_empty_data_generations() {
    let mut draft = draft();
    draft.data_generations.clear();
    assert!(matches!(
        TrialSpec::try_from(draft),
        Err(TrialError::InvalidField { field, .. }) if field == "trial_spec.data_generations"
    ));
}

#[test]
fn trial_spec_rejects_a_blank_data_generation() {
    let mut draft = draft();
    draft.data_generations = vec!["gen-bars-7".to_string(), "   ".to_string()];
    assert!(matches!(
        TrialSpec::try_from(draft),
        Err(TrialError::InvalidField { field, .. }) if field == "trial_spec.data_generations[]"
    ));
}

#[test]
fn trial_spec_rejects_a_reversed_data_window() {
    let mut draft = draft();
    draft.data_window = TimeRangeWire {
        start_ns: days(1_400),
        end_ns: days(1_000),
    };
    assert_eq!(
        TrialSpec::try_from(draft),
        Err(TrialError::InvalidRange {
            start_ns: days(1_400),
            end_ns: days(1_000),
        })
    );
}

#[test]
fn trial_spec_rejects_an_empty_data_window() {
    assert!(matches!(
        TimeRange::new(days(7), days(7)),
        Err(TrialError::InvalidRange { .. })
    ));
}

#[test]
fn trial_spec_rejects_zero_variants_tested() {
    let mut draft = draft();
    draft.variants_tested = 0;
    assert!(matches!(
        TrialSpec::try_from(draft),
        Err(TrialError::InvalidField { field, .. }) if field == "trial_spec.variants_tested"
    ));
}

/// Whitespace only — blank for every axis that carries a string.
fn blank() -> String {
    "  ".to_string()
}

#[test]
fn trial_spec_rejects_a_blank_axis() {
    let axes: Vec<(&str, Mutation)> = vec![
        (
            "trial_spec.trial_id",
            Box::new(|d: &mut TrialSpecDraft| d.trial_id = blank()),
        ),
        (
            "trial_spec.hypothesis_id",
            Box::new(|d: &mut TrialSpecDraft| d.hypothesis_id = blank()),
        ),
        (
            "trial_spec.universe_snapshot",
            Box::new(|d: &mut TrialSpecDraft| d.universe_snapshot = blank()),
        ),
        (
            "trial_spec.calendar_revision",
            Box::new(|d: &mut TrialSpecDraft| d.calendar_revision = blank()),
        ),
        (
            "trial_spec.corporate_action_revision",
            Box::new(|d: &mut TrialSpecDraft| d.corporate_action_revision = blank()),
        ),
        (
            "trial_spec.feature_revision",
            Box::new(|d: &mut TrialSpecDraft| d.feature_revision = blank()),
        ),
        (
            "trial_spec.label_generator_version",
            Box::new(|d: &mut TrialSpecDraft| d.label_generator_version = blank()),
        ),
        (
            "trial_spec.pm_policy_version",
            Box::new(|d: &mut TrialSpecDraft| d.pm_policy_version = blank()),
        ),
        (
            "trial_spec.capital_policy_version",
            Box::new(|d: &mut TrialSpecDraft| d.capital_policy_version = blank()),
        ),
        (
            "trial_spec.execution_model_version",
            Box::new(|d: &mut TrialSpecDraft| d.execution_model_version = blank()),
        ),
        (
            "trial_spec.cost_model_version",
            Box::new(|d: &mut TrialSpecDraft| d.cost_model_version = blank()),
        ),
        (
            "trial_spec.preregistered_change_axis",
            Box::new(|d: &mut TrialSpecDraft| d.preregistered_change_axis = blank()),
        ),
        (
            "trial_spec.rng_algorithm_version",
            Box::new(|d: &mut TrialSpecDraft| d.rng_algorithm_version = Some(blank())),
        ),
        (
            "trial_spec.stream_partition_version",
            Box::new(|d: &mut TrialSpecDraft| d.stream_partition_version = Some(blank())),
        ),
    ];
    for (name, mutate) in axes {
        let mut draft = draft();
        mutate(&mut draft);
        match TrialSpec::try_from(draft) {
            Err(TrialError::InvalidField { field, .. }) => assert_eq!(field, name),
            other => panic!("{name} was not refused: {other:?}"),
        }
    }
}

/// `IN-0083`: seed, RNG algorithm and stream partition are one declaration. A
/// seeded run with no named algorithm cannot be reproduced (Rust's `StdRng` is
/// explicitly non-portable), and a stochastic run with no seed is not promotion
/// evidence at all — so every partial combination is refused, in Rust and on
/// the wire.
#[test]
fn trial_spec_refuses_a_partly_declared_stochastic_run() {
    let partial: Vec<(&str, Mutation)> = vec![
        (
            "seed only",
            Box::new(|d: &mut TrialSpecDraft| {
                d.rng_algorithm_version = None;
                d.stream_partition_version = None;
            }),
        ),
        (
            "algorithm only",
            Box::new(|d: &mut TrialSpecDraft| {
                d.random_seed = None;
                d.stream_partition_version = None;
            }),
        ),
        (
            "partition only",
            Box::new(|d: &mut TrialSpecDraft| {
                d.random_seed = None;
                d.rng_algorithm_version = None;
            }),
        ),
        (
            "seed and algorithm, no partition",
            Box::new(|d: &mut TrialSpecDraft| d.stream_partition_version = None),
        ),
        (
            "seed and partition, no algorithm",
            Box::new(|d: &mut TrialSpecDraft| d.rng_algorithm_version = None),
        ),
        (
            "algorithm and partition, no seed",
            Box::new(|d: &mut TrialSpecDraft| d.random_seed = None),
        ),
    ];
    for (name, mutate) in partial {
        let mut draft = draft();
        mutate(&mut draft);
        match TrialSpec::try_from(draft) {
            Err(TrialError::InvalidField { field, reason }) => {
                assert_eq!(field, "trial_spec.random_seed", "{name}");
                assert!(reason.contains("IN-0083"), "{name}: {reason}");
            }
            other => panic!("{name} was not refused: {other:?}"),
        }
    }

    let mut none = draft();
    none.random_seed = None;
    none.rng_algorithm_version = None;
    none.stream_partition_version = None;
    let deterministic = TrialSpec::try_from(none).expect("a deterministic trial declares none");
    assert!(deterministic.random_seed().is_none());
    assert!(deterministic.rng_algorithm_version().is_none());
    assert!(deterministic.stream_partition_version().is_none());
}

/// A manifest is how a partly declared stochastic run would actually arrive, so
/// the same `IN-0083` refusal has to survive JSON.
#[test]
fn the_wire_refuses_a_partly_declared_stochastic_run() {
    for absent in [
        vec!["random_seed"],
        vec!["rng_algorithm_version"],
        vec!["stream_partition_version"],
        vec!["random_seed", "rng_algorithm_version"],
        vec!["random_seed", "stream_partition_version"],
        vec!["rng_algorithm_version", "stream_partition_version"],
    ] {
        let mut value: serde_json::Value = serde_json::to_value(spec()).expect("serialize");
        for key in &absent {
            value
                .as_object_mut()
                .expect("object")
                .insert((*key).to_string(), serde_json::Value::Null);
        }
        let err = serde_json::from_value::<TrialSpec>(value)
            .expect_err("a partly declared stochastic run must be refused on the wire");
        assert!(err.to_string().contains("random_seed"), "{absent:?}: {err}");
    }

    // All three absent is the deterministic trial, and it deserializes.
    let mut value: serde_json::Value = serde_json::to_value(spec()).expect("serialize");
    for key in [
        "random_seed",
        "rng_algorithm_version",
        "stream_partition_version",
    ] {
        value
            .as_object_mut()
            .expect("object")
            .insert(key.to_string(), serde_json::Value::Null);
    }
    let deterministic: TrialSpec = serde_json::from_value(value).expect("deterministic trial");
    assert!(deterministic.random_seed().is_none());
}

#[test]
fn trial_spec_rejects_a_package_hash_that_is_not_a_digest() {
    let mut draft = draft();
    draft.strategy_package.package_hash = "ABCD".to_string();
    assert!(matches!(
        TrialSpec::try_from(draft),
        Err(TrialError::InvalidField { field, .. })
            if field == "trial_spec.strategy_package.package_hash"
    ));
}

#[test]
fn trial_spec_rejects_a_blank_optional_axis_but_accepts_its_absence() {
    let mut blank = draft();
    blank.holdout_id = Some(" ".to_string());
    assert!(matches!(
        TrialSpec::try_from(blank),
        Err(TrialError::InvalidField { field, .. }) if field == "trial_spec.holdout_id"
    ));

    let mut absent = draft();
    absent.holdout_id = None;
    absent.parent_strategy_version = None;
    // The stochastic triple is absent as a whole (`IN-0083`).
    absent.random_seed = None;
    absent.rng_algorithm_version = None;
    absent.stream_partition_version = None;
    let spec = TrialSpec::try_from(absent).expect("optional axes may be absent");
    assert!(spec.holdout_id().is_none());
    assert!(spec.parent_strategy_version().is_none());
    assert!(spec.random_seed().is_none());
    assert!(spec.rng_algorithm_version().is_none());
    assert!(spec.stream_partition_version().is_none());
}

// ── §1 TrialSpec: wire ───────────────────────────────────────────────────────

#[test]
fn trial_spec_round_trips_through_json() {
    let spec = spec();
    let json = serde_json::to_string(&spec).expect("serialize");
    let back: TrialSpec = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(back, spec);
    assert_eq!(TrialSpecHash::derive(&back), TrialSpecHash::derive(&spec));
}

#[test]
fn trial_spec_rejects_an_unknown_wire_field() {
    let spec = spec();
    let mut value: serde_json::Value =
        serde_json::from_str(&serde_json::to_string(&spec).expect("serialize")).expect("value");
    value
        .as_object_mut()
        .expect("object")
        .insert("profit_target".to_string(), serde_json::json!("moon"));
    let err =
        serde_json::from_value::<TrialSpec>(value).expect_err("unknown field must be refused");
    assert!(
        err.to_string().contains("profit_target"),
        "unexpected error: {err}"
    );
}

#[test]
fn trial_spec_wire_refusals_survive_deserialization() {
    let spec = spec();
    let mut value: serde_json::Value =
        serde_json::from_str(&serde_json::to_string(&spec).expect("serialize")).expect("value");
    value
        .as_object_mut()
        .expect("object")
        .insert("variants_tested".to_string(), serde_json::json!(0));
    let err = serde_json::from_value::<TrialSpec>(value).expect_err("must be refused");
    assert!(
        err.to_string().contains("variants_tested"),
        "unexpected error: {err}"
    );
}

// ── §1 TrialSpecHash ─────────────────────────────────────────────────────────

/// Pinned digest of [`draft`]. Recomputing it by hand is the point: if the
/// framing, the field order or the rule id changes, this literal must change
/// with it, deliberately.
///
/// Verified against an independent implementation of the framing rule (not by
/// copying what the crate printed): `sha256` of
/// `trial_spec_hash.v2\n` followed by one `field=<len>:<value>\n` line per axis
/// in §1 order, optional axes framed `-` / `+<len>:<value>`, the dataset
/// generations preceded by their count.
///
/// `v2` is `v1` plus the four provenance axes (`IN-0087` label generator
/// version and price basis, `IN-0083` RNG algorithm version and stream
/// partition version), so a `v1` digest and a `v2` digest can never collide.
const PINNED_TRIAL_SPEC_HASH: &str =
    "0efe23b01a88fbfab770d2b44ac0e35d6c173c1e3a28c12eed98052dd22589e2";

#[test]
fn trial_spec_hash_pinned_digest() {
    assert_eq!(
        TrialSpecHash::derive(&spec()).as_str(),
        PINNED_TRIAL_SPEC_HASH
    );
}

#[test]
fn trial_spec_hash_is_stable_across_equal_specs() {
    assert_eq!(
        TrialSpecHash::derive(&spec()),
        TrialSpecHash::derive(&spec())
    );
}

/// One single-axis edit to a [`TrialSpecDraft`].
type Mutation = Box<dyn Fn(&mut TrialSpecDraft)>;

#[test]
fn trial_spec_hash_moves_for_every_axis() {
    let base = TrialSpecHash::derive(&spec());
    let mutations: Vec<(&str, Mutation)> = vec![
        (
            "trial_id",
            Box::new(|d: &mut TrialSpecDraft| d.trial_id = "trial-0002".to_string()),
        ),
        (
            "hypothesis_id",
            Box::new(|d: &mut TrialSpecDraft| d.hypothesis_id = "hyp-us-vwap".to_string()),
        ),
        (
            "parent_strategy_version",
            Box::new(|d: &mut TrialSpecDraft| {
                d.parent_strategy_version = Some("v1.3.0".to_string())
            }),
        ),
        (
            "parent_strategy_version_absent",
            Box::new(|d: &mut TrialSpecDraft| d.parent_strategy_version = None),
        ),
        (
            "strategy_package_id",
            Box::new(|d: &mut TrialSpecDraft| {
                d.strategy_package.strategy_package_id = "pkg-W28".to_string()
            }),
        ),
        (
            "package_hash",
            Box::new(|d: &mut TrialSpecDraft| d.strategy_package.package_hash = hex64('b')),
        ),
        (
            "package_version",
            Box::new(|d: &mut TrialSpecDraft| {
                d.strategy_package.package_version = "3.1.1".to_string()
            }),
        ),
        (
            "universe_snapshot",
            Box::new(|d: &mut TrialSpecDraft| d.universe_snapshot = "univ-2026-09-02".to_string()),
        ),
        (
            "data_generations_value",
            Box::new(|d: &mut TrialSpecDraft| {
                d.data_generations = vec!["gen-bars-8".to_string(), "gen-news-2".to_string()]
            }),
        ),
        (
            "data_generations_order",
            Box::new(|d: &mut TrialSpecDraft| {
                d.data_generations = vec!["gen-news-2".to_string(), "gen-bars-7".to_string()]
            }),
        ),
        (
            "data_generations_count",
            Box::new(|d: &mut TrialSpecDraft| d.data_generations = vec!["gen-bars-7".to_string()]),
        ),
        (
            "calendar_revision",
            Box::new(|d: &mut TrialSpecDraft| d.calendar_revision = "cal-r5".to_string()),
        ),
        (
            "corporate_action_revision",
            Box::new(|d: &mut TrialSpecDraft| d.corporate_action_revision = "ca-r10".to_string()),
        ),
        (
            "feature_revision",
            Box::new(|d: &mut TrialSpecDraft| d.feature_revision = "feat-r13".to_string()),
        ),
        (
            "pm_policy_version",
            Box::new(|d: &mut TrialSpecDraft| d.pm_policy_version = "pm-2.1".to_string()),
        ),
        (
            "capital_policy_version",
            Box::new(|d: &mut TrialSpecDraft| d.capital_policy_version = "cap-1.5".to_string()),
        ),
        (
            "execution_model_version",
            Box::new(|d: &mut TrialSpecDraft| d.execution_model_version = "exec-1.0".to_string()),
        ),
        (
            "cost_model_version",
            Box::new(|d: &mut TrialSpecDraft| d.cost_model_version = "cost-1.2".to_string()),
        ),
        (
            "label_generator_version",
            Box::new(|d: &mut TrialSpecDraft| {
                d.label_generator_version = "target_before_stop.v2".to_string()
            }),
        ),
        (
            "label_price_basis",
            Box::new(|d: &mut TrialSpecDraft| d.label_price_basis = LabelPriceBasis::Raw),
        ),
        (
            "random_seed",
            Box::new(|d: &mut TrialSpecDraft| d.random_seed = Some(43)),
        ),
        (
            "rng_algorithm_version",
            Box::new(|d: &mut TrialSpecDraft| {
                d.rng_algorithm_version = Some("pcg64.v1".to_string())
            }),
        ),
        (
            "stream_partition_version",
            Box::new(|d: &mut TrialSpecDraft| {
                d.stream_partition_version = Some("stream.v2".to_string())
            }),
        ),
        (
            "stochastic_triple_absent",
            Box::new(|d: &mut TrialSpecDraft| {
                d.random_seed = None;
                d.rng_algorithm_version = None;
                d.stream_partition_version = None;
            }),
        ),
        (
            "data_window_start",
            Box::new(|d: &mut TrialSpecDraft| d.data_window.start_ns = days(1_001)),
        ),
        (
            "data_window_end",
            Box::new(|d: &mut TrialSpecDraft| d.data_window.end_ns = days(1_401)),
        ),
        (
            "holdout_id",
            Box::new(|d: &mut TrialSpecDraft| d.holdout_id = Some("holdout-2026H2".to_string())),
        ),
        (
            "holdout_id_absent",
            Box::new(|d: &mut TrialSpecDraft| d.holdout_id = None),
        ),
        (
            "preregistered_change_axis",
            Box::new(|d: &mut TrialSpecDraft| {
                d.preregistered_change_axis = "stop_distance".to_string()
            }),
        ),
        (
            "variants_tested",
            Box::new(|d: &mut TrialSpecDraft| d.variants_tested = 8),
        ),
    ];

    let mut seen = BTreeSet::new();
    seen.insert(base.as_str().to_string());
    for (name, mutate) in mutations {
        let mut draft = draft();
        mutate(&mut draft);
        let hash = TrialSpecHash::derive(&TrialSpec::try_from(draft).expect(name));
        assert_ne!(hash, base, "{name} did not reach the digest");
        assert!(
            seen.insert(hash.as_str().to_string()),
            "{name} collided with another axis"
        );
    }
}

#[test]
fn trial_spec_hash_framing_resists_separator_smuggling() {
    let mut left = draft();
    left.trial_id = "a=1".to_string();
    left.hypothesis_id = "b".to_string();
    let mut right = draft();
    right.trial_id = "a".to_string();
    right.hypothesis_id = "1=b".to_string();
    assert_ne!(
        TrialSpecHash::derive(&TrialSpec::try_from(left).expect("left")),
        TrialSpecHash::derive(&TrialSpec::try_from(right).expect("right"))
    );
}

#[test]
fn trial_spec_hash_parse_rejects_a_non_digest() {
    assert!(matches!(
        TrialSpecHash::parse("not-a-hash"),
        Err(TrialError::InvalidField { field, .. }) if field == "trial_spec_hash"
    ));
    assert!(TrialSpecHash::parse(hex64('c')).is_ok());
}

// ── §1 TrialRegistry ─────────────────────────────────────────────────────────

#[test]
fn registering_the_same_spec_twice_does_not_add_a_trial() {
    let mut registry = TrialRegistry::new();
    let first = registry.register(spec());
    assert!(first.first);
    assert!(first.new_row);
    assert_eq!(first.count_distinct, 1);

    let again = registry.register(spec());
    assert!(!again.first, "a re-run is not a new independent trial");
    assert!(!again.new_row, "nor a new row");
    assert_eq!(again.count_distinct, 1);
    assert_eq!(registry.distinct_trials(), 1);
    assert_eq!(registry.rows(), 1);
    assert_eq!(
        registry.variants_tested_total(),
        7,
        "variants must not be double counted either"
    );
}

/// A spec that changes an execution axis is another replay, so another trial.
#[test]
fn a_differing_spec_is_a_new_trial() {
    let mut registry = TrialRegistry::new();
    registry.register(spec());
    let mut other = draft();
    other.cost_model_version = "cost-1.2".to_string();
    other.variants_tested = 5;
    let second = registry.register(TrialSpec::try_from(other).expect("second spec"));
    assert!(second.first);
    assert!(second.new_row);
    assert_eq!(second.count_distinct, 2);
    assert_eq!(registry.distinct_trials(), 2);
    assert_eq!(registry.rows(), 2);
    assert_eq!(registry.variants_tested_total(), 12);
}

/// GPT-AUTO-CHECK-0020 P0-1: a new `trial_id` on the same execution is a new
/// audit row, not a new independent trial.
#[test]
fn a_new_trial_id_alone_is_the_same_execution() {
    let mut registry = TrialRegistry::new();
    registry.register(spec());
    let mut renamed = draft();
    renamed.trial_id = "trial-0002".to_string();
    let renamed = TrialSpec::try_from(renamed).expect("spec");
    assert_ne!(
        TrialSpecHash::derive(&renamed),
        TrialSpecHash::derive(&spec()),
        "the row is another row"
    );
    assert_eq!(
        renamed.execution_hash(),
        spec().execution_hash(),
        "the replay is the same replay"
    );

    let second = registry.register(renamed.clone());
    assert!(!second.first, "N must not move");
    assert!(second.new_row, "the audit ledger keeps both declarations");
    assert_eq!(second.count_distinct, 1);
    assert_eq!(registry.distinct_trials(), 1);
    assert_eq!(registry.rows(), 2);
    assert_eq!(registry.variants_tested_total(), 7);
    assert_eq!(
        registry.lineage(&spec().execution_hash()),
        Some(
            [
                TrialSpecHash::derive(&spec()),
                TrialSpecHash::derive(&renamed)
            ]
            .as_slice()
        )
    );
}

/// GPT-AUTO-CHECK-0020 P0-2/P0-3: a revised `variants_tested` on the same
/// execution neither mints a trial nor is summed with the earlier declaration.
#[test]
fn variants_tested_alone_does_not_mint_a_trial_and_is_not_summed() {
    let mut registry = TrialRegistry::new();
    registry.register(spec());
    for (declared, expected_total) in [(9_u32, 9_u64), (2, 9), (9, 9)] {
        let mut revised = draft();
        revised.variants_tested = declared;
        let result = registry.register(TrialSpec::try_from(revised).expect("spec"));
        assert!(!result.first, "variants_tested={declared}");
        assert_eq!(result.count_distinct, 1);
        assert_eq!(registry.distinct_trials(), 1);
        assert_eq!(
            registry.variants_tested_total(),
            expected_total,
            "the largest declaration stands once, variants_tested={declared}"
        );
    }
    assert_eq!(registry.rows(), 3, "7, 9 and 2 are three declarations");
}

/// Expected: `execution_spec_hash.v2` over the execution axes of `draft()`,
/// verified against the same independent implementation of the framing rule.
const PINNED_EXECUTION_SPEC_HASH: &str =
    "6b860de3ebdf4f6209cb0d1b9a16e94407848f828493caf04acf3e1b99fa2179";

#[test]
fn execution_spec_hash_pinned_digest() {
    assert_eq!(spec().execution_hash().as_str(), PINNED_EXECUTION_SPEC_HASH);
    assert_ne!(
        spec().execution_hash().as_str(),
        PINNED_TRIAL_SPEC_HASH,
        "the two identities are framed under different rule ids"
    );
    assert_eq!(
        ExecutionSpecHash::parse(PINNED_EXECUTION_SPEC_HASH).expect("parse"),
        spec().execution_hash()
    );
    assert!(ExecutionSpecHash::parse("not-a-digest").is_err());
}

/// `STRATEGY.md` §11 splits a trial into the execution specification and the
/// overfitting lineage. Only the former moves the execution hash.
#[test]
fn execution_spec_hash_moves_for_execution_axes_only() {
    let base = spec().execution_hash();
    let lineage: Vec<(&str, Mutation)> = vec![
        (
            "trial_id",
            Box::new(|d: &mut TrialSpecDraft| d.trial_id = "trial-0002".to_string()),
        ),
        (
            "hypothesis_id",
            Box::new(|d: &mut TrialSpecDraft| d.hypothesis_id = "hyp-us-vwap".to_string()),
        ),
        (
            "parent_strategy_version",
            Box::new(|d: &mut TrialSpecDraft| d.parent_strategy_version = None),
        ),
        (
            "holdout_id",
            Box::new(|d: &mut TrialSpecDraft| d.holdout_id = None),
        ),
        (
            "preregistered_change_axis",
            Box::new(|d: &mut TrialSpecDraft| {
                d.preregistered_change_axis = "stop_distance".to_string()
            }),
        ),
        (
            "variants_tested",
            Box::new(|d: &mut TrialSpecDraft| d.variants_tested = 8),
        ),
    ];
    for (axis, mutate) in &lineage {
        let mut d = draft();
        mutate(&mut d);
        let mutated = TrialSpec::try_from(d).expect("spec");
        assert_eq!(mutated.execution_hash(), base, "lineage axis {axis}");
        assert_ne!(
            TrialSpecHash::derive(&mutated),
            TrialSpecHash::derive(&spec()),
            "row hash still moves for {axis}"
        );
    }

    let execution: Vec<(&str, Mutation)> = vec![
        (
            "strategy_package_id",
            Box::new(|d: &mut TrialSpecDraft| {
                d.strategy_package.strategy_package_id = "pkg-W28".to_string()
            }),
        ),
        (
            "package_hash",
            Box::new(|d: &mut TrialSpecDraft| d.strategy_package.package_hash = hex64('b')),
        ),
        (
            "package_version",
            Box::new(|d: &mut TrialSpecDraft| {
                d.strategy_package.package_version = "3.1.1".to_string()
            }),
        ),
        (
            "universe_snapshot",
            Box::new(|d: &mut TrialSpecDraft| d.universe_snapshot = "univ-2026-09-02".to_string()),
        ),
        (
            "data_generations_order",
            Box::new(|d: &mut TrialSpecDraft| {
                d.data_generations = vec!["gen-news-2".to_string(), "gen-bars-7".to_string()]
            }),
        ),
        (
            "data_generations_count",
            Box::new(|d: &mut TrialSpecDraft| d.data_generations = vec!["gen-bars-7".to_string()]),
        ),
        (
            "calendar_revision",
            Box::new(|d: &mut TrialSpecDraft| d.calendar_revision = "cal-r5".to_string()),
        ),
        (
            "corporate_action_revision",
            Box::new(|d: &mut TrialSpecDraft| d.corporate_action_revision = "ca-r10".to_string()),
        ),
        (
            "feature_revision",
            Box::new(|d: &mut TrialSpecDraft| d.feature_revision = "feat-r13".to_string()),
        ),
        (
            "pm_policy_version",
            Box::new(|d: &mut TrialSpecDraft| d.pm_policy_version = "pm-2.1".to_string()),
        ),
        (
            "capital_policy_version",
            Box::new(|d: &mut TrialSpecDraft| d.capital_policy_version = "cap-1.5".to_string()),
        ),
        (
            "execution_model_version",
            Box::new(|d: &mut TrialSpecDraft| d.execution_model_version = "exec-1.0".to_string()),
        ),
        (
            "cost_model_version",
            Box::new(|d: &mut TrialSpecDraft| d.cost_model_version = "cost-1.2".to_string()),
        ),
        (
            "label_generator_version",
            Box::new(|d: &mut TrialSpecDraft| {
                d.label_generator_version = "target_before_stop.v2".to_string()
            }),
        ),
        (
            "label_price_basis",
            Box::new(|d: &mut TrialSpecDraft| d.label_price_basis = LabelPriceBasis::Raw),
        ),
        (
            "random_seed",
            Box::new(|d: &mut TrialSpecDraft| d.random_seed = Some(43)),
        ),
        (
            "rng_algorithm_version",
            Box::new(|d: &mut TrialSpecDraft| {
                d.rng_algorithm_version = Some("pcg64.v1".to_string())
            }),
        ),
        (
            "stream_partition_version",
            Box::new(|d: &mut TrialSpecDraft| {
                d.stream_partition_version = Some("stream.v2".to_string())
            }),
        ),
        (
            "stochastic_triple_absent",
            Box::new(|d: &mut TrialSpecDraft| {
                d.random_seed = None;
                d.rng_algorithm_version = None;
                d.stream_partition_version = None;
            }),
        ),
        (
            "data_window.start",
            Box::new(|d: &mut TrialSpecDraft| d.data_window.start_ns = days(1_001)),
        ),
        (
            "data_window.end",
            Box::new(|d: &mut TrialSpecDraft| d.data_window.end_ns = days(1_401)),
        ),
    ];
    let mut seen = std::collections::BTreeSet::new();
    seen.insert(base.clone());
    for (axis, mutate) in &execution {
        let mut d = draft();
        mutate(&mut d);
        let hash = TrialSpec::try_from(d).expect("spec").execution_hash();
        assert_ne!(hash, base, "execution axis {axis}");
        assert!(
            seen.insert(hash),
            "execution axis {axis} collides with another"
        );
    }
}

#[test]
fn registry_lookup_returns_the_registered_spec() {
    let mut registry = TrialRegistry::new();
    registry.register(spec());
    let hash = TrialSpecHash::derive(&spec());
    assert!(registry.contains(&hash));
    assert_eq!(registry.get(&hash), Some(&spec()));
    assert_eq!(registry.iter().count(), 1);

    let absent = TrialSpecHash::parse(hex64('d')).expect("hash");
    assert!(!registry.contains(&absent));
    assert_eq!(registry.get(&absent), None);
}

// ── §4 purge / embargo ───────────────────────────────────────────────────────

#[test]
fn purge_removes_overlap_and_embargo_and_keeps_the_rest() {
    // test window [100, 110] with a 2-day forward horizon → zone [100, 112].
    let test = [test_window(100, 110, 2)];
    let train = [
        train(80, 90, 2),   // 0 label window ends day 92 — clear of the zone
        train(95, 99, 5),   // 1 ends before the test but its label reaches day 104
        train(105, 108, 1), // 2 sits inside the test window
        train(113, 114, 1), // 3 starts inside the 3-day embargo
        train(116, 120, 1), // 4 past the embargo
    ];
    let result = purge(&train, &test, &policy()).expect("purge");
    assert_eq!(result.kept(), [0, 4]);
    assert_eq!(
        result.purged(),
        [
            (1, PurgeReason::OverlapsForwardHorizon),
            (2, PurgeReason::OverlapsForwardHorizon),
            (3, PurgeReason::WithinEmbargo),
        ]
    );
    assert_eq!(result.reason(1), Some(PurgeReason::OverlapsForwardHorizon));
    assert_eq!(result.reason(0), None);
}

#[test]
fn purge_is_order_independent() {
    let test = [test_window(100, 110, 2)];
    let ordered = [
        train(80, 90, 2),
        train(95, 99, 5),
        train(105, 108, 1),
        train(113, 114, 1),
        train(116, 120, 1),
    ];
    let shuffled = [ordered[4], ordered[2], ordered[0], ordered[3], ordered[1]];

    let straight = purge(&ordered, &test, &policy()).expect("purge");
    let mixed = purge(&shuffled, &test, &policy()).expect("purge");

    // Same verdict per interval, whatever position it arrived in.
    for (position, interval) in shuffled.iter().enumerate() {
        let original = ordered
            .iter()
            .position(|candidate| candidate == interval)
            .expect("interval");
        assert_eq!(
            mixed.reason(position),
            straight.reason(original),
            "interval {original} changed verdict when reordered"
        );
    }
    assert_eq!(mixed.kept().len(), straight.kept().len());
    assert_eq!(mixed.purged().len(), straight.purged().len());
    // Output is sorted by training index either way.
    assert!(mixed.kept().windows(2).all(|pair| pair[0] < pair[1]));
    assert!(mixed.purged().windows(2).all(|pair| pair[0].0 < pair[1].0));
}

#[test]
fn overlap_wins_over_embargo_whatever_the_test_order() {
    let candidate = [train(113, 114, 1)];
    let embargo_window = test_window(100, 110, 2); // zone ends day 112 → embargo
    let overlap_window = test_window(114, 118, 1); // zone [114, 119] → overlap

    let forward = purge(&candidate, &[embargo_window, overlap_window], &policy()).expect("purge");
    let backward = purge(&candidate, &[overlap_window, embargo_window], &policy()).expect("purge");
    assert_eq!(forward.reason(0), Some(PurgeReason::OverlapsForwardHorizon));
    assert_eq!(
        backward.reason(0),
        Some(PurgeReason::OverlapsForwardHorizon)
    );
}

#[test]
fn the_spec_horizon_is_a_floor_under_the_interval_metadata() {
    let test = [test_window(100, 110, 2)];
    let train = [train(116, 120, 1)];
    // With the 1-day policy horizon the zone ends day 112 and the interval is
    // clear of both zone and embargo.
    assert_eq!(purge(&train, &test, &policy()).expect("purge").kept(), [0]);

    // A 10-day versioned horizon widens the zone to day 120: the same interval
    // now overlaps. The larger of the two rules applies, so a policy revision
    // can only ever purge more.
    let wide = PurgeEmbargoSpec::new(
        "purge_embargo.kr.v2",
        days(10),
        days(3),
        "wider horizon for multi-week labels",
    )
    .expect("spec");
    assert_eq!(
        purge(&train, &test, &wide).expect("purge").reason(0),
        Some(PurgeReason::OverlapsForwardHorizon)
    );
}

#[test]
fn purge_with_no_test_window_keeps_everything() {
    let train = [train(80, 90, 2), train(105, 108, 1)];
    let result = purge(&train, &[], &policy()).expect("purge");
    assert_eq!(result.kept(), [0, 1]);
    assert!(result.purged().is_empty());
}

#[test]
fn purge_refuses_a_train_side_interval_that_is_not_trainable() {
    let holdout = IntervalMeta::new(DataRole::Holdout, days(80), days(90), days(1)).expect("meta");
    let err = purge(&[holdout], &[test_window(100, 110, 2)], &policy())
        .expect_err("a holdout is not training data");
    assert_eq!(
        err,
        TrialError::RoleMismatch {
            side: "train",
            found: DataRole::Holdout,
        }
    );
}

#[test]
fn purge_refuses_a_test_side_interval_that_is_trainable() {
    let err = purge(&[train(80, 90, 2)], &[train(100, 110, 2)], &policy())
        .expect_err("training data is not an evaluation window");
    assert_eq!(
        err,
        TrialError::RoleMismatch {
            side: "test",
            found: DataRole::Train,
        }
    );
}

#[test]
fn validation_and_holdout_are_valid_test_windows() {
    let train = [train(105, 108, 1)];
    for role in [DataRole::Validation, DataRole::Holdout, DataRole::Test] {
        let window = IntervalMeta::new(role, days(100), days(110), days(2)).expect("meta");
        assert_eq!(
            purge(&train, &[window], &policy())
                .expect("purge")
                .reason(0),
            Some(PurgeReason::OverlapsForwardHorizon),
            "{role} should behave as an evaluation window"
        );
    }
}

#[test]
fn purge_embargo_spec_refuses_an_unversioned_or_unexplained_policy() {
    assert!(matches!(
        PurgeEmbargoSpec::new(" ", days(1), days(3), "note"),
        Err(TrialError::InvalidField { field, .. }) if field == "purge_embargo_spec.version"
    ));
    assert!(matches!(
        PurgeEmbargoSpec::new("v1", days(1), days(3), "  "),
        Err(TrialError::InvalidField { field, .. }) if field == "purge_embargo_spec.structure_note"
    ));
    assert!(matches!(
        PurgeEmbargoSpec::new("v1", 0, days(3), "note"),
        Err(TrialError::InvalidField { field, .. }) if field == "purge_embargo_spec.horizon_ns"
    ));
    assert!(matches!(
        PurgeEmbargoSpec::new("v1", days(1), 0, "note"),
        Err(TrialError::InvalidField { field, .. }) if field == "purge_embargo_spec.embargo_ns"
    ));
}

#[test]
fn interval_meta_refuses_a_reversed_window_or_negative_horizon() {
    assert!(matches!(
        IntervalMeta::new(DataRole::Train, days(10), days(10), 0),
        Err(TrialError::InvalidRange { .. })
    ));
    assert!(matches!(
        IntervalMeta::new(DataRole::Train, days(10), days(11), -1),
        Err(TrialError::InvalidField { field, .. })
            if field == "interval_meta.forward_horizon_ns"
    ));
    let zero_horizon =
        IntervalMeta::new(DataRole::Train, days(10), days(11), 0).expect("zero horizon is legal");
    assert_eq!(zero_horizon.label_window_end_ns(), days(11));
}

#[test]
fn data_role_codes_round_trip() {
    for role in DataRole::ALL {
        assert_eq!(DataRole::from_code(role.code()).expect("role"), role);
    }
    assert!(matches!(
        DataRole::from_code("FINAL_UNTOUCHED"),
        Err(TrialError::UnknownCode(code)) if code == "FINAL_UNTOUCHED"
    ));
}

// ── §13 label ────────────────────────────────────────────────────────────────

#[test]
fn label_reads_a_win_when_only_the_target_is_touched() {
    let path = [bar(10_600, 9_900, 10_550)];
    assert_eq!(
        outcome_of(
            &path,
            price(10_000),
            price(10_500),
            price(9_500),
            LabelSide::Long
        )
        .expect("label"),
        LabelOutcome::Win
    );
}

#[test]
fn label_reads_a_loss_when_only_the_stop_is_touched() {
    let path = [bar(10_100, 9_400, 9_450)];
    assert_eq!(
        outcome_of(
            &path,
            price(10_000),
            price(10_500),
            price(9_500),
            LabelSide::Long
        )
        .expect("label"),
        LabelOutcome::Loss
    );
}

#[test]
fn one_bar_touching_both_levels_is_ambiguous_not_a_win() {
    let path = [bar(10_600, 9_400, 10_000)];
    let outcome = outcome_of(
        &path,
        price(10_000),
        price(10_500),
        price(9_500),
        LabelSide::Long,
    )
    .expect("label");
    assert_eq!(
        outcome,
        LabelOutcome::Ambiguous,
        "intrabar order is unknowable from OHLC; §13 forbids forcing a win or a loss"
    );
    assert!(!outcome.is_resolved());
    assert_eq!(outcome.code(), "AMBIGUOUS");
}

#[test]
fn ambiguity_is_decided_per_bar_not_across_the_path() {
    // Target on bar 0, stop on bar 1: resolved, because no single bar touched
    // both.
    let path = [bar(10_600, 9_900, 10_550), bar(10_000, 9_400, 9_450)];
    assert_eq!(
        outcome_of(
            &path,
            price(10_000),
            price(10_500),
            price(9_500),
            LabelSide::Long
        )
        .expect("label"),
        LabelOutcome::Win
    );
}

#[test]
fn label_stops_at_the_first_deciding_bar() {
    let path = [
        bar(10_100, 9_900, 10_000), // neither
        bar(10_600, 9_900, 10_550), // target
        bar(10_000, 9_400, 9_450),  // would have been a loss
    ];
    assert_eq!(
        outcome_of(
            &path,
            price(10_000),
            price(10_500),
            price(9_500),
            LabelSide::Long
        )
        .expect("label"),
        LabelOutcome::Win
    );
}

#[test]
fn an_unfinished_path_is_censored_at_the_data_end() {
    let path = [bar(10_100, 9_600, 9_800), bar(10_200, 9_700, 10_100)];
    let outcome = outcome_of(
        &path,
        price(10_000),
        price(10_500),
        price(9_500),
        LabelSide::Long,
    )
    .expect("label");
    assert_eq!(outcome, LabelOutcome::Censored(CensorReason::DataEnd));
    assert!(!outcome.is_resolved());
    assert_eq!(outcome.code(), "CENSORED_DATA_END");
}

#[test]
fn a_halt_censors_the_path_even_when_the_bar_range_covers_the_target() {
    let path = [
        bar(10_100, 9_900, 10_000),
        bar_status(10_600, 9_400, 10_550, BarStatus::Halted),
    ];
    assert_eq!(
        outcome_of(
            &path,
            price(10_000),
            price(10_500),
            price(9_500),
            LabelSide::Long
        )
        .expect("label"),
        LabelOutcome::Censored(CensorReason::Halt),
        "a level touched while the instrument could not be traded is not a fill"
    );
}

#[test]
fn a_delisting_censors_the_path() {
    let path = [
        bar(10_100, 9_900, 10_000),
        bar_status(10_050, 9_950, 10_000, BarStatus::Delisted),
    ];
    let outcome = outcome_of(
        &path,
        price(10_000),
        price(10_500),
        price(9_500),
        LabelSide::Long,
    )
    .expect("label");
    assert_eq!(outcome, LabelOutcome::Censored(CensorReason::Delist));
    assert_eq!(outcome.code(), "CENSORED_DELIST");
}

#[test]
fn the_short_side_reads_the_levels_the_other_way_round() {
    let path = [bar(10_100, 9_400, 9_450)];
    assert_eq!(
        outcome_of(
            &path,
            price(10_000),
            price(9_500),
            price(10_500),
            LabelSide::Short
        )
        .expect("label"),
        LabelOutcome::Win
    );

    let stopped = [bar(10_600, 9_900, 10_550)];
    assert_eq!(
        outcome_of(
            &stopped,
            price(10_000),
            price(9_500),
            price(10_500),
            LabelSide::Short
        )
        .expect("label"),
        LabelOutcome::Loss
    );
}

#[test]
fn label_refuses_levels_on_the_wrong_side_of_the_entry() {
    let path = [bar(10_100, 9_900, 10_000)];
    assert!(matches!(
        outcome_of(&path, price(10_000), price(9_500), price(9_000), LabelSide::Long),
        Err(TrialError::InvalidField { field, .. }) if field == "label.target"
    ));
    assert!(matches!(
        outcome_of(&path, price(10_000), price(10_500), price(10_200), LabelSide::Long),
        Err(TrialError::InvalidField { field, .. }) if field == "label.stop"
    ));
    assert!(matches!(
        outcome_of(&path, price(10_000), price(10_500), price(11_000), LabelSide::Short),
        Err(TrialError::InvalidField { field, .. }) if field == "label.target"
    ));
    assert!(matches!(
        outcome_of(&path, price(10_000), price(9_500), price(9_000), LabelSide::Short),
        Err(TrialError::InvalidField { field, .. }) if field == "label.stop"
    ));
}

#[test]
fn label_refuses_an_empty_path() {
    assert!(matches!(
        outcome_of(&[], price(10_000), price(10_500), price(9_500), LabelSide::Long),
        Err(TrialError::InvalidField { field, .. }) if field == "label.path"
    ));
}

#[test]
fn label_refuses_prices_at_different_scales() {
    let path = [bar(10_600, 9_900, 10_550)];
    assert_eq!(
        outcome_of(
            &path,
            price(10_000),
            Fixed::new(105_000, 3).expect("target"),
            price(9_500),
            LabelSide::Long
        ),
        Err(TrialError::ScaleMismatch {
            field: "label.target".to_string(),
            expected: 2,
            found: 3,
        })
    );

    let rescaled = LabelBar::new(
        Fixed::new(106_000, 3).expect("high"),
        Fixed::new(99_000, 3).expect("low"),
        Fixed::new(105_500, 3).expect("close"),
        BarStatus::Trading,
    )
    .expect("bar");
    assert_eq!(
        outcome_of(
            &[rescaled],
            price(10_000),
            price(10_500),
            price(9_500),
            LabelSide::Long
        ),
        Err(TrialError::ScaleMismatch {
            field: "label.path[0]".to_string(),
            expected: 2,
            found: 3,
        })
    );
}

#[test]
fn label_bar_refuses_an_impossible_bar() {
    assert!(matches!(
        LabelBar::new(price(9_000), price(9_500), price(9_200), BarStatus::Trading),
        Err(TrialError::InvalidField { field, .. }) if field == "label.bar.high"
    ));
    assert!(matches!(
        LabelBar::new(price(10_000), price(9_500), price(9_400), BarStatus::Trading),
        Err(TrialError::InvalidField { field, .. }) if field == "label.bar.close"
    ));
    assert!(matches!(
        LabelBar::new(
            price(10_000),
            Fixed::new(95_000, 3).expect("low"),
            price(9_900),
            BarStatus::Trading
        ),
        Err(TrialError::ScaleMismatch { field, .. }) if field == "label.bar.low"
    ));
}

#[test]
fn label_side_and_outcome_codes_are_stable() {
    for side in LabelSide::ALL {
        assert_eq!(LabelSide::from_code(side.code()).expect("side"), side);
    }
    assert!(matches!(
        LabelSide::from_code("BUY"),
        Err(TrialError::UnknownCode(code)) if code == "BUY"
    ));
    assert_eq!(LabelOutcome::Win.code(), "WIN");
    assert_eq!(LabelOutcome::Loss.code(), "LOSS");
    assert_eq!(
        LabelOutcome::Censored(CensorReason::Halt).code(),
        "CENSORED_HALT"
    );
    assert!(LabelOutcome::Win.is_resolved());
    assert!(LabelOutcome::Loss.is_resolved());
    for status in BarStatus::ALL {
        assert!(!status.code().is_empty());
    }
    for reason in [
        PurgeReason::OverlapsForwardHorizon,
        PurgeReason::WithinEmbargo,
    ] {
        assert!(!reason.code().is_empty());
    }
    assert_eq!(PurgeReason::ALL.len(), 2);
    assert_eq!(CensorReason::ALL.len(), 3);
}

/// Astra(codex) 2026-09-21 P2-4: `Fixed` carries a sign, a traded price does
/// not. A bar or a level at or below zero never reaches the win/loss population.
#[test]
fn label_refuses_non_positive_prices() {
    for (high, low, close) in [(-80, -95, -90), (10, 0, 5), (5, -1, 0)] {
        assert!(
            matches!(
                LabelBar::new(price(high), price(low), price(close), BarStatus::Trading),
                Err(TrialError::InvalidField { field, .. }) if field == "label.bar.low"
            ),
            "bar ({high}, {low}, {close})"
        );
    }
    let path = [bar(110, 90, 100)];
    for (entry, target, stop, field) in [
        (0, 10, -10, "label.entry"),
        (100, 110, 0, "label.stop"),
        (-100, -90, -110, "label.entry"),
    ] {
        assert!(
            matches!(
                outcome_of(&path, price(entry), price(target), price(stop), LabelSide::Long),
                Err(TrialError::InvalidField { field: got, .. }) if got == field
            ),
            "levels ({entry}, {target}, {stop})"
        );
    }
}

// ── §13 label provenance (IN-0087) ───────────────────────────────────────────

/// `IN-0087`: the outcome is traceable to the generator and price policy that
/// made it, whatever the outcome was.
#[test]
fn label_stamps_the_spec_that_produced_it() {
    let cases: [(&[LabelBar], LabelOutcome); 4] = [
        (&[bar(10_600, 9_900, 10_550)], LabelOutcome::Win),
        (&[bar(10_100, 9_400, 9_450)], LabelOutcome::Loss),
        (&[bar(10_600, 9_400, 10_000)], LabelOutcome::Ambiguous),
        (
            &[bar(10_100, 9_600, 9_800)],
            LabelOutcome::Censored(CensorReason::DataEnd),
        ),
    ];
    for basis in LabelPriceBasis::ALL {
        let spec = LabelSpec::new(LABEL_GENERATOR_VERSION, basis).expect("spec");
        for (path, expected) in cases {
            let labelled = label(
                path,
                price(10_000),
                price(10_500),
                price(9_500),
                LabelSide::Long,
                &spec,
            )
            .expect("label");
            assert_eq!(labelled.outcome(), expected, "{basis}");
            assert_eq!(labelled.spec(), &spec, "{basis}");
            assert_eq!(labelled.spec().price_basis(), basis);
            assert_eq!(
                labelled.spec().generator_version().as_str(),
                LABEL_GENERATOR_VERSION
            );
        }
    }
}

/// A version stamp is only provenance if it names the code that ran, so a spec
/// declaring another generator is refused rather than stamped.
#[test]
fn label_refuses_a_spec_naming_another_generator() {
    let path = [bar(10_600, 9_900, 10_550)];
    for other in [
        "target_before_stop.v2",
        "triple_barrier.v1",
        "TARGET_BEFORE_STOP.V1",
    ] {
        let spec = LabelSpec::new(other, LabelPriceBasis::Adjusted).expect("spec");
        assert!(
            matches!(
                label(&path, price(10_000), price(10_500), price(9_500), LabelSide::Long, &spec),
                Err(TrialError::InvalidField { field, .. }) if field == "label.spec.generator_version"
            ),
            "{other} was stamped instead of refused"
        );
    }
}

#[test]
fn label_spec_refuses_a_blank_generator_version() {
    assert!(matches!(
        LabelSpec::new("  ", LabelPriceBasis::Raw),
        Err(TrialError::InvalidField { field, .. }) if field == "label.spec.generator_version"
    ));
}

#[test]
fn label_price_basis_codes_round_trip() {
    for basis in LabelPriceBasis::ALL {
        assert_eq!(
            LabelPriceBasis::from_code(basis.code()).expect("basis"),
            basis
        );
        assert_eq!(basis.to_string(), basis.code());
    }
    assert_eq!(LabelPriceBasis::Raw.code(), "RAW");
    assert_eq!(LabelPriceBasis::Adjusted.code(), "ADJUSTED");
    assert!(matches!(
        LabelPriceBasis::from_code("UNADJUSTED"),
        Err(TrialError::UnknownCode(code)) if code == "UNADJUSTED"
    ));
    // The wire carries the same codes the hash frames.
    assert_eq!(
        serde_json::to_value(LabelPriceBasis::Adjusted).expect("json"),
        serde_json::json!("ADJUSTED")
    );
}

// ── vocabulary ───────────────────────────────────────────────────────────────

#[test]
fn package_pin_enforces_the_content_address() {
    assert!(matches!(
        PackagePin::new("pkg", "short", "1.0"),
        Err(TrialError::InvalidField { field, .. })
            if field == "trial_spec.strategy_package.package_hash"
    ));
    assert!(matches!(
        PackagePin::new(" ", hex64('a'), "1.0"),
        Err(TrialError::InvalidField { field, .. })
            if field == "trial_spec.strategy_package.strategy_package_id"
    ));
    let pin = PackagePin::new("pkg", hex64('a'), "1.0").expect("pin");
    assert_eq!(pin.strategy_package_id(), "pkg");
    assert_eq!(pin.package_version(), "1.0");
}

#[test]
fn identifiers_refuse_a_blank_value() {
    assert!(matches!(
        HoldoutId::new("   "),
        Err(TrialError::InvalidField { field, .. }) if field == "trial_spec.holdout_id"
    ));
    let id = HoldoutId::new("holdout-1").expect("id");
    assert_eq!(id.to_string(), "holdout-1");
}
