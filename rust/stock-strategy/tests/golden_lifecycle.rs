//! Golden tests for the lifecycle kernel (`src/lifecycle`).
//!
//! The four axes of `plan/impl/IMP-CODE-RULES.md` §11:
//!
//! * **happy path** — discovery → observing → scenario → entry steps on the
//!   declared-only S04 package, the scenario built field by field from the IR
//!   and the facts, `WATCH → ARMED → TRIGGERED` in two separate steps, then the
//!   entry moves `TRIGGERED → ORDER_PENDING → ACTIVE` and both releases;
//! * **boundary** — the whole 5 × 5 entry table, instants equal to and one
//!   before every floor, expiry equal to and one after creation and
//!   attachment, prices equal to and one tick beyond the long geometry;
//! * **malformed / missing** — every refusal of the registry, the factory and
//!   the step; undecidable inputs are never `Arm` or `Trigger`;
//! * **restart / duplicate** — `CLOSED` is never revived, a signal no later
//!   than the last close is the old hit, epochs continue after a restore, a
//!   snapshot restores to the same registry in any order, contradictory
//!   snapshots are refused, the same input steps the same way, one instant has
//!   one decision, an order replayed under its intent changes nothing.

use std::collections::BTreeMap;
use std::sync::LazyLock;

use stock_domain::candidate::{CandidateId, CandidateState, CandidateTerminalReason};
use stock_domain::discovery::DiscoveryAxis;
use stock_domain::entry::EntryState;
use stock_domain::error::DomainError;
use stock_domain::instrument::InstrumentId;
use stock_domain::numeric::Fixed;
use stock_domain::quality::Quality;
use stock_domain::scenario::{Horizon, InvalidationKind, ScenarioEnvelope};
use stock_domain::time::Pit4;
use stock_strategy::compile;
use stock_strategy::eval::{
    EntryPrograms, EvalContext, EvalInput, InputSlot, QualityOrMissing, UndecidableReason, Value,
};
use stock_strategy::ir::{CompileContext, NormalizedStrategyIr, RawInvalidation};
use stock_strategy::lifecycle::{
    CandidateRecordWire, CandidateRegistry, CandidateTerminalWire, DecisionMark, DiscoverySignal,
    EntryAction, EntryMove, EntryStep, FIRST_EPOCH, FIRST_SCENARIO_REVISION, LifecycleError,
    OrderMark, ScenarioFacts, ScenarioRefusal, WaitReason, on_candidate_ready,
    on_candidate_revised, step_entry,
};
use stock_strategy::registry::capability::{self, CapabilityRegistry};

// ----------------------------------------------------------------- fixtures

/// `include_str!` embeds the checkout's bytes, which may be CRLF.
fn lf(source: &str) -> String {
    source.replace("\r\n", "\n")
}

static CAPABILITIES: LazyLock<CapabilityRegistry> = LazyLock::new(capability::builtin);

fn compile_ir(source: &str) -> NormalizedStrategyIr {
    let ctx = CompileContext::builtin("0.1.0", "0.1.0", 1_758_400_000_000_000_000)
        .expect("the builtin registries build");
    match compile(source, &ctx) {
        Ok(compiled) => compiled.frozen.ir,
        Err(error) => panic!(
            "declared-only fixture must compile: {} {error}",
            error.code()
        ),
    }
}

/// The two declared-only accept fixtures, compiled through the whole pipeline.
static S04: LazyLock<NormalizedStrategyIr> = LazyLock::new(|| {
    compile_ir(&lf(include_str!(
        "fixtures/accept/S04_SWING_BREAKOUT_declared_only.toml"
    )))
});
static ACC: LazyLock<NormalizedStrategyIr> = LazyLock::new(|| {
    compile_ir(&lf(include_str!(
        "fixtures/accept/ACC_HIDDEN_GEM_declared_only.toml"
    )))
});

/// S04's three guards: `close > zone_hi`, `close > zone_hi AND volume > 0`,
/// `close < zone_lo`.
static S04_PROGRAMS: LazyLock<EntryPrograms> = LazyLock::new(|| {
    EntryPrograms::compile(&S04.entry, &EvalContext::from_ir(&S04, &CAPABILITIES))
        .expect("the declared-only S04 guards compile")
});

const SAMSUNG: &str = "KRX:005930";
const SCOPE: &str = "BREAKOUT_BASE";
const T0: i64 = 1_790_000_000_000_000_000;

/// Four strictly ordered clocks ending at `decision_ns`.
fn pit(decision_ns: i64) -> Pit4 {
    Pit4::new(
        decision_ns - 3,
        decision_ns - 2,
        decision_ns - 1,
        decision_ns,
    )
    .expect("pit4")
}

fn signal(scope: &str, horizon: Horizon, decision_ns: i64) -> DiscoverySignal {
    DiscoverySignal::new(
        InstrumentId::new(SAMSUNG).expect("instrument"),
        scope,
        horizon,
        pit(decision_ns),
    )
    .expect("signal")
}

fn s04_id(epoch: u32) -> CandidateId {
    CandidateId::new(
        SAMSUNG,
        "S04_SWING_BREAKOUT",
        "1.0.0",
        SCOPE,
        Horizon::Days,
        epoch,
    )
    .expect("candidate id")
}

fn fixed(raw: i64) -> Fixed {
    Fixed::new(raw, 0).expect("scale 0")
}

fn s04_facts() -> ScenarioFacts {
    ScenarioFacts {
        scenario_id: "SCN-S04-1".to_string(),
        entry_price: fixed(10_100),
        stop_price: Some(fixed(9_800)),
        target_price: Some(fixed(12_000)),
        expiry_at_ns: T0 + 1_000,
        structure_floor: None,
        ladder_legs: Vec::new(),
        anchor_observed_at_ns: None,
        support: None,
        support: None,
    }
}

/// Discovers one S04 candidate of `scope` at `at_ns` and observes it there.
fn observe(registry: &mut CandidateRegistry, scope: &str, at_ns: i64) -> CandidateId {
    let id = registry
        .discover(
            &signal(scope, Horizon::Days, at_ns),
            &S04.identity,
            DiscoveryAxis::Structural,
        )
        .expect("discover")
        .candidate_id;
    registry
        .advance(&id, CandidateState::Observing, at_ns)
        .expect("observe");
    id
}

/// A registry holding one S04 candidate advanced to `OBSERVING` at `T0`.
fn observing() -> (CandidateRegistry, CandidateId) {
    let mut registry = CandidateRegistry::new();
    let id = observe(&mut registry, SCOPE, T0);
    (registry, id)
}

/// `observing()` carried to `SCENARIO_READY` at `T0`.
fn ready() -> (CandidateRegistry, CandidateId) {
    let (mut registry, id) = observing();
    let record = registry.get(&id).expect("record");
    let scenario = on_candidate_ready(record, &s04_facts(), &S04).expect("scenario");
    registry
        .attach_scenario(&id, scenario, T0)
        .expect("scenario ready");
    (registry, id)
}

fn slot(value: Option<i64>, quality: Quality) -> InputSlot {
    InputSlot {
        value: value.map(|raw| Value::Number(fixed(raw))),
        quality,
    }
}

/// The S04 guard input: every slot `HEALTHY` unless it is `None`, which
/// leaves the slot out entirely.
fn input(close: i64, volume: i64, zone_hi: Option<i64>, zone_lo: Option<i64>) -> EvalInput {
    let mut slots = vec![
        ("close", slot(Some(close), Quality::Healthy)),
        ("volume", slot(Some(volume), Quality::Healthy)),
    ];
    if let Some(hi) = zone_hi {
        slots.push(("zone_hi", slot(Some(hi), Quality::Healthy)));
    }
    if let Some(lo) = zone_lo {
        slots.push(("zone_lo", slot(Some(lo), Quality::Healthy)));
    }
    EvalInput::new(slots).expect("valid input")
}

/// One input per `EntryOutcome`, zones at 95 / 100.
fn outcome_inputs() -> [(&'static str, EvalInput); 5] {
    [
        ("Invalidated", input(90, 10, Some(100), Some(95))),
        ("Undecidable", input(105, 10, Some(100), None)),
        ("Inert", input(100, 10, Some(100), Some(95))),
        ("Armed", input(105, 0, Some(100), Some(95))),
        ("Triggered", input(105, 10, Some(100), Some(95))),
    ]
}

fn step(state: EntryState, input: &EvalInput) -> Result<EntryStep, LifecycleError> {
    step_entry(state, &S04.entry, &S04_PROGRAMS, input)
}

// ----------------------------------------------------------------- registry

#[test]
fn discovery_opens_the_first_epoch_and_one_open_candidate_per_identity() {
    let mut registry = CandidateRegistry::new();
    let first = registry
        .discover(
            &signal(SCOPE, Horizon::Days, T0),
            &S04.identity,
            DiscoveryAxis::Structural,
        )
        .expect("discover");
    assert_eq!(first.candidate_id, s04_id(FIRST_EPOCH));
    assert_eq!(
        first.candidate_id.as_str(),
        "KRX:005930:S04_SWING_BREAKOUT@1.0.0:BREAKOUT_BASE:DAYS:1"
    );
    assert_eq!(
        (first.from, first.to, first.at_ns, first.revision),
        (None, CandidateState::Discovered, T0, 0)
    );
    let record = registry.get(&first.candidate_id).expect("record");
    assert_eq!(record.discovery_axis(), DiscoveryAxis::Structural);
    assert_eq!(record.created(), pit(T0));
    assert_eq!(record.entry(), None);
    assert_eq!(record.observing_at_ns(), None);
    assert_eq!(record.decision(), None);

    // The same identity again is the candidate already watched.
    let again = registry.discover(
        &signal(SCOPE, Horizon::Days, T0 + 1),
        &S04.identity,
        DiscoveryAxis::Structural,
    );
    assert_eq!(
        again,
        Err(LifecycleError::AlreadyOpen {
            candidate_id: first.candidate_id.as_str().to_string()
        })
    );
    assert_eq!(again.unwrap_err().code(), "ALREADY_OPEN");

    // Another scope or another horizon is another identity.
    let scope = registry
        .discover(
            &signal("RANGE_TOP", Horizon::Days, T0),
            &S04.identity,
            DiscoveryAxis::Structural,
        )
        .expect("another scope");
    let horizon = registry
        .discover(
            &signal(SCOPE, Horizon::Weeks, T0),
            &S04.identity,
            DiscoveryAxis::Structural,
        )
        .expect("another horizon");
    assert_eq!(scope.candidate_id.discovery_epoch(), FIRST_EPOCH);
    assert_eq!(horizon.candidate_id.discovery_epoch(), FIRST_EPOCH);
    assert_eq!(registry.len(), 3);
    assert_eq!(registry.open_for_instrument(SAMSUNG).len(), 3);
    assert!(registry.open_for_instrument("KRX:000660").is_empty());
}

#[test]
fn a_signal_takes_the_candidate_id_part_rule() {
    let instrument = || InstrumentId::new(SAMSUNG).expect("instrument");
    for scope in ["", "   ", "A:B", "A@B"] {
        let refused = DiscoverySignal::new(instrument(), scope, Horizon::Days, pit(T0));
        assert_eq!(
            refused.map(|_| ()).map_err(|error| error.code()),
            Err("INVALID_SIGNAL"),
            "{scope:?}"
        );
    }
    let mut registry = CandidateRegistry::new();
    let bad_identity = stock_strategy::ir::RawIdentity {
        strategy_id: "S04:X".to_string(),
        version: "1.0.0".to_string(),
    };
    let refused = registry.discover(
        &signal(SCOPE, Horizon::Days, T0),
        &bad_identity,
        DiscoveryAxis::Structural,
    );
    assert_eq!(
        refused,
        Err(LifecycleError::Domain(DomainError::InvalidCandidateId))
    );
    assert!(registry.is_empty());
}

#[test]
fn the_candidate_moves_one_step_at_a_time() {
    let mut registry = CandidateRegistry::new();
    let id = registry
        .discover(
            &signal(SCOPE, Horizon::Days, T0),
            &S04.identity,
            DiscoveryAxis::Structural,
        )
        .expect("discover")
        .candidate_id;

    // Two moves need data a bare advance does not have.
    for to in [CandidateState::ScenarioReady, CandidateState::Closed] {
        let refused = registry.advance(&id, to, T0).unwrap_err();
        assert_eq!(refused.code(), "TRANSITION_NEEDS_INPUT", "{to}");
    }
    // No self-loop, and no scenario before observation.
    assert_eq!(
        registry
            .advance(&id, CandidateState::Discovered, T0)
            .unwrap_err()
            .code(),
        "ILLEGAL_TRANSITION"
    );
    let scenario = || {
        let mut other = CandidateRegistry::new();
        let other_id = observe(&mut other, SCOPE, T0);
        on_candidate_ready(other.get(&other_id).expect("record"), &s04_facts(), &S04)
            .expect("scenario")
    };
    assert_eq!(
        registry
            .attach_scenario(&id, scenario(), T0)
            .unwrap_err()
            .code(),
        "ILLEGAL_TRANSITION"
    );

    let observed = registry
        .advance(&id, CandidateState::Observing, T0 + 1)
        .expect("observe");
    assert_eq!(
        (observed.from, observed.to, observed.revision),
        (
            Some(CandidateState::Discovered),
            CandidateState::Observing,
            1
        )
    );
    assert_eq!(
        registry.get(&id).expect("record").observing_at_ns(),
        Some(T0 + 1)
    );
    // No rewind.
    assert_eq!(
        registry
            .advance(&id, CandidateState::Discovered, T0 + 1)
            .unwrap_err()
            .code(),
        "ILLEGAL_TRANSITION"
    );
    let ready = registry
        .attach_scenario(&id, scenario(), T0 + 2)
        .expect("ready");
    assert_eq!(
        (ready.to, ready.revision, ready.at_ns),
        (CandidateState::ScenarioReady, 2, T0 + 2)
    );
    let record = registry.get(&id).expect("record");
    assert_eq!(record.entry(), Some(EntryState::Watch));
    assert_eq!(record.ready_at_ns(), Some(T0 + 2));
    assert_eq!(
        record.scenario_ref().map(|r| (r.scenario_id, r.revision)),
        Some(("SCN-S04-1".to_string(), FIRST_SCENARIO_REVISION))
    );
}

#[test]
fn a_closed_candidate_is_never_revived_and_the_next_discovery_is_a_new_epoch() {
    let (mut registry, id) = ready();
    let closed = registry
        .close(&id, CandidateTerminalReason::ThesisInvalidated, T0 + 5)
        .expect("close");
    assert_eq!(
        (closed.from, closed.to),
        (Some(CandidateState::ScenarioReady), CandidateState::Closed)
    );
    let frozen = registry.get(&id).expect("record").clone();
    assert_eq!(
        frozen.terminal(),
        Some((CandidateTerminalReason::ThesisInvalidated, T0 + 5))
    );
    assert!(registry.open_for_instrument(SAMSUNG).is_empty());

    // Every mutation of the closed record is refused, and it stays as it was.
    let step_from_watch =
        step(EntryState::Watch, &input(105, 0, Some(100), Some(95))).expect("step");
    let refusals = [
        registry
            .advance(&id, CandidateState::Observing, T0 + 6)
            .map(|_| ()),
        registry
            .apply_entry_step(&id, &step_from_watch, T0 + 6)
            .map(|_| ()),
        registry
            .note_why_not(&id, "ENTRY_NOT_TRIGGERED")
            .map(|_| ()),
        registry.note_decision(&id, T0 + 6, "read"),
        registry
            .close(&id, CandidateTerminalReason::Superseded, T0 + 6)
            .map(|_| ()),
    ];
    for refused in refusals {
        assert_eq!(
            refused.map_err(|error| error.code()),
            Err("CANDIDATE_CLOSED")
        );
    }
    assert_eq!(registry.get(&id), Some(&frozen));

    // The next discovery of the identity is a new candidate, epoch max + 1.
    let second = registry
        .discover(
            &signal(SCOPE, Horizon::Days, T0 + 7),
            &S04.identity,
            DiscoveryAxis::Structural,
        )
        .expect("rediscover");
    assert_eq!(second.candidate_id, s04_id(2));
    registry
        .close(
            &second.candidate_id,
            CandidateTerminalReason::StructureLost,
            T0 + 8,
        )
        .expect("close from DISCOVERED");
    let third = registry
        .discover(
            &signal(SCOPE, Horizon::Days, T0 + 9),
            &S04.identity,
            DiscoveryAxis::Structural,
        )
        .expect("rediscover");
    assert_eq!(third.candidate_id, s04_id(3));
    assert_eq!(registry.get(&id), Some(&frozen));
    assert_eq!(registry.len(), 3);
}

/// A signal knowable no later than the identity's last close is the old hit
/// delivered again: refused, before and after a restore. One nanosecond later
/// is a new cycle.
#[test]
fn a_signal_no_later_than_the_last_close_is_the_old_hit() {
    let (mut registry, id) = ready();
    registry
        .close(&id, CandidateTerminalReason::HorizonExpired, T0 + 5)
        .expect("close");
    let identity = "KRX:005930:S04_SWING_BREAKOUT@1.0.0:BREAKOUT_BASE:DAYS".to_string();
    for at in [T0, T0 + 5] {
        let refused = registry.discover(
            &signal(SCOPE, Horizon::Days, at),
            &S04.identity,
            DiscoveryAxis::Structural,
        );
        assert_eq!(
            refused,
            Err(LifecycleError::SignalPredatesClose {
                identity: identity.clone(),
                signal_at_ns: at,
                closed_at_ns: T0 + 5,
            })
        );
        assert_eq!(refused.unwrap_err().code(), "SIGNAL_PREDATES_CLOSE");
    }
    // Another scope is another identity, whatever its instant.
    registry
        .discover(
            &signal("RANGE_TOP", Horizon::Days, T0),
            &S04.identity,
            DiscoveryAxis::Structural,
        )
        .expect("another identity");

    // The restored registry remembers the close.
    let mut restored = CandidateRegistry::restore(registry.records()).expect("restore");
    assert_eq!(
        restored
            .discover(
                &signal(SCOPE, Horizon::Days, T0 + 5),
                &S04.identity,
                DiscoveryAxis::Structural,
            )
            .unwrap_err()
            .code(),
        "SIGNAL_PREDATES_CLOSE"
    );
    let next = restored
        .discover(
            &signal(SCOPE, Horizon::Days, T0 + 6),
            &S04.identity,
            DiscoveryAxis::Structural,
        )
        .expect("a new cycle");
    assert_eq!(next.candidate_id, s04_id(2));
}

#[test]
fn instants_never_precede_the_floor() {
    let (mut registry, id) = observing();
    let registry_copy = registry.clone();
    // Creation is the floor of every move: one before refuses, equal passes.
    let early = registry.close(&id, CandidateTerminalReason::Superseded, T0 - 1);
    assert_eq!(
        early,
        Err(LifecycleError::InstantRegression {
            candidate_id: id.as_str().to_string(),
            at_ns: T0 - 1,
            floor_ns: T0,
        })
    );
    assert_eq!(registry, registry_copy, "a refusal changes nothing");
    let scenario = on_candidate_ready(registry.get(&id).expect("record"), &s04_facts(), &S04)
        .expect("scenario");
    assert_eq!(
        registry
            .attach_scenario(&id, scenario.clone(), T0 - 1)
            .unwrap_err()
            .code(),
        "INSTANT_REGRESSION"
    );
    registry
        .attach_scenario(&id, scenario, T0 + 10)
        .expect("ready at T0 + 10");

    // Readiness is the floor of an entry step.
    let arm = step(EntryState::Watch, &input(105, 0, Some(100), Some(95))).expect("arm");
    assert_eq!(
        registry
            .apply_entry_step(&id, &arm, T0 + 9)
            .unwrap_err()
            .code(),
        "INSTANT_REGRESSION"
    );
    assert_eq!(
        registry.apply_entry_step(&id, &arm, T0 + 10),
        Ok(EntryState::Armed)
    );
    // The last step is the floor of the next one; an equal instant is allowed.
    let stay = step(EntryState::Armed, &input(105, 0, Some(100), Some(95))).expect("stay");
    assert_eq!(
        registry.apply_entry_step(&id, &stay, T0 + 10),
        Ok(EntryState::Armed)
    );
    assert_eq!(
        registry
            .apply_entry_step(&id, &stay, T0 + 9)
            .unwrap_err()
            .code(),
        "INSTANT_REGRESSION"
    );
    assert_eq!(registry.get(&id).expect("record").floor_ns(), T0 + 10);
    // A decision raises the floor too.
    registry
        .note_decision(&id, T0 + 12, "read-a")
        .expect("decided");
    assert_eq!(registry.get(&id).expect("record").floor_ns(), T0 + 12);
    assert_eq!(
        registry
            .apply_entry_step(&id, &stay, T0 + 11)
            .unwrap_err()
            .code(),
        "INSTANT_REGRESSION"
    );
    assert_eq!(
        registry
            .close(&id, CandidateTerminalReason::HorizonExpired, T0 + 11)
            .unwrap_err()
            .code(),
        "INSTANT_REGRESSION"
    );
    registry
        .close(&id, CandidateTerminalReason::HorizonExpired, T0 + 12)
        .expect("close at the floor");
}

#[test]
fn an_entry_step_starts_where_the_record_is() {
    let (mut registry, id) = ready();
    let revision = registry.get(&id).expect("record").revision();
    let from_armed = step(EntryState::Armed, &input(105, 10, Some(100), Some(95))).expect("step");
    assert_eq!(
        registry.apply_entry_step(&id, &from_armed, T0 + 1),
        Err(LifecycleError::EntryStateMismatch {
            candidate_id: id.as_str().to_string(),
            current: EntryState::Watch,
            step_from: EntryState::Armed,
        })
    );
    // A wait that stays is bookkeeping, a move is a revision.
    let wait = step(EntryState::Watch, &input(100, 10, Some(100), Some(95))).expect("wait");
    registry.apply_entry_step(&id, &wait, T0 + 1).expect("wait");
    let record = registry.get(&id).expect("record");
    assert_eq!(
        (record.revision(), record.last_step_at_ns()),
        (revision, Some(T0 + 1))
    );
    let arm = step(EntryState::Watch, &input(105, 0, Some(100), Some(95))).expect("arm");
    registry.apply_entry_step(&id, &arm, T0 + 2).expect("arm");
    assert_eq!(registry.get(&id).expect("record").revision(), revision + 1);

    // An OBSERVING record has no entry state to step, decide or mark.
    let (mut registry, id) = observing();
    assert_eq!(
        registry.apply_entry_step(&id, &arm, T0).unwrap_err().code(),
        "NO_ENTRY"
    );
    assert_eq!(
        registry
            .note_why_not(&id, "DATA_NOT_READY")
            .unwrap_err()
            .code(),
        "NO_ENTRY"
    );
    assert_eq!(
        registry.note_decision(&id, T0, "read").unwrap_err().code(),
        "NO_ENTRY"
    );
    let unknown = s04_id(9);
    assert_eq!(
        registry
            .advance(&unknown, CandidateState::Observing, T0)
            .unwrap_err()
            .code(),
        "UNKNOWN_CANDIDATE"
    );
}

#[test]
fn the_why_not_marker_changes_only_on_a_new_code() {
    let (mut registry, id) = ready();
    assert_eq!(registry.note_why_not(&id, "DATA_NOT_READY"), Ok(true));
    assert_eq!(registry.note_why_not(&id, "DATA_NOT_READY"), Ok(false));
    assert_eq!(registry.note_why_not(&id, "ENTRY_NOT_TRIGGERED"), Ok(true));
    assert_eq!(registry.note_why_not(&id, "DATA_NOT_READY"), Ok(true));
    assert_eq!(
        registry.get(&id).expect("record").last_why_not(),
        Some("DATA_NOT_READY")
    );
    assert_eq!(
        registry.note_why_not(&id, "  ").unwrap_err().code(),
        "BLANK_WHY_NOT"
    );
}

/// One instant has one decision: the same read again is the same decision,
/// another read at that instant is a conflict; a blank read and an instant
/// before the floor are refused; a later instant replaces the mark.
#[test]
fn one_instant_has_one_decision() {
    let (mut registry, id) = ready();
    registry
        .note_decision(&id, T0 + 1, "read-a")
        .expect("first");
    registry
        .note_decision(&id, T0 + 1, "read-a")
        .expect("the same decision again");
    assert_eq!(
        registry.note_decision(&id, T0 + 1, "read-b"),
        Err(LifecycleError::DecisionConflict {
            candidate_id: id.as_str().to_string(),
            at_ns: T0 + 1,
        })
    );
    assert_eq!(
        registry.note_decision(&id, T0 + 2, " ").unwrap_err().code(),
        "BLANK_DECISION_READ"
    );
    assert_eq!(
        registry
            .note_decision(&id, T0, "read-c")
            .unwrap_err()
            .code(),
        "INSTANT_REGRESSION"
    );
    assert_eq!(
        registry.get(&id).expect("record").decision(),
        Some(&DecisionMark {
            at_ns: T0 + 1,
            read: "read-a".to_string(),
        })
    );
    registry
        .note_decision(&id, T0 + 2, "read-b")
        .expect("later");
    assert_eq!(
        registry.get(&id).expect("record").decision(),
        Some(&DecisionMark {
            at_ns: T0 + 2,
            read: "read-b".to_string(),
        })
    );
}

#[test]
fn attach_refuses_an_envelope_that_is_not_the_candidates() {
    let (mut registry, id) = observing();
    // A second candidate of another scope, and its scenario.
    let other = observe(&mut registry, "RANGE_TOP", T0);
    let foreign = on_candidate_ready(registry.get(&other).expect("record"), &s04_facts(), &S04)
        .expect("scenario");
    assert_eq!(
        registry.attach_scenario(&id, foreign, T0),
        Err(LifecycleError::ScenarioMismatch {
            candidate_id: id.as_str().to_string(),
            reason: "the scenario names another candidate",
        })
    );
    assert_eq!(
        registry.get(&id).expect("record").state(),
        CandidateState::Observing
    );
}

/// A scenario is attached strictly before its expiry, and no two open
/// candidates hold one scenario id; a closed holder frees it.
#[test]
fn a_scenario_is_attached_before_its_expiry_under_a_free_id() {
    let (mut registry, id) = observing();
    let scenario = on_candidate_ready(registry.get(&id).expect("record"), &s04_facts(), &S04)
        .expect("scenario");
    let expiry = T0 + 1_000;
    for at in [expiry, expiry + 1] {
        assert_eq!(
            registry.attach_scenario(&id, scenario.clone(), at),
            Err(LifecycleError::AlreadyExpired {
                candidate_id: id.as_str().to_string(),
                expiry_at_ns: expiry,
                at_ns: at,
            })
        );
    }
    assert_eq!(
        registry.get(&id).expect("record").state(),
        CandidateState::Observing
    );
    registry
        .attach_scenario(&id, scenario, expiry - 1)
        .expect("one ns before the expiry");

    // A second candidate may not take the same scenario id while it is open.
    let other = observe(&mut registry, "RANGE_TOP", T0);
    let same_id = on_candidate_ready(registry.get(&other).expect("record"), &s04_facts(), &S04)
        .expect("scenario");
    let refused = registry
        .attach_scenario(&other, same_id.clone(), T0 + 1)
        .unwrap_err();
    assert_eq!(
        refused,
        LifecycleError::DuplicateScenarioId {
            scenario_id: "SCN-S04-1".to_string(),
            holder: id.as_str().to_string(),
        }
    );
    assert_eq!(refused.code(), "DUPLICATE_SCENARIO_ID");
    registry
        .close(&id, CandidateTerminalReason::Superseded, expiry - 1)
        .expect("close the holder");
    registry
        .attach_scenario(&other, same_id, expiry - 1)
        .expect("the id is free once its holder closed");
}

// ----------------------------------------------------------------- snapshot

/// A registry with one record in every shape: a closed epoch, an open
/// scenario-ready one with bookkeeping, a discovered and an observing one.
fn populated() -> CandidateRegistry {
    let (mut registry, id) = ready();
    registry
        .close(&id, CandidateTerminalReason::HorizonExpired, T0 + 3)
        .expect("close epoch 1");
    let second = observe(&mut registry, SCOPE, T0 + 4);
    let facts = ScenarioFacts {
        scenario_id: "SCN-S04-2".to_string(),
        expiry_at_ns: T0 + 5_000,
        ..s04_facts()
    };
    let scenario =
        on_candidate_ready(registry.get(&second).expect("record"), &facts, &S04).expect("scenario");
    registry
        .attach_scenario(&second, scenario, T0 + 5)
        .expect("ready");
    let arm = step(EntryState::Watch, &input(105, 0, Some(100), Some(95))).expect("arm");
    registry
        .apply_entry_step(&second, &arm, T0 + 6)
        .expect("arm");
    registry
        .note_decision(&second, T0 + 6, "read-1")
        .expect("decided");
    registry
        .note_why_not(&second, "ENTRY_NOT_TRIGGERED")
        .expect("marker");
    registry
        .discover(
            &signal("RANGE_TOP", Horizon::Days, T0 + 7),
            &S04.identity,
            DiscoveryAxis::Structural,
        )
        .expect("discovered");
    let observed = registry
        .discover(
            &signal(SCOPE, Horizon::Weeks, T0 + 7),
            &S04.identity,
            DiscoveryAxis::Structural,
        )
        .expect("discover")
        .candidate_id;
    registry
        .advance(&observed, CandidateState::Observing, T0 + 8)
        .expect("observe");
    registry
}

#[test]
fn a_snapshot_restores_to_the_same_registry_in_any_order() {
    let registry = populated();
    let records = registry.records();
    assert_eq!(records.len(), 4);
    let ids: Vec<&str> = records.iter().map(|record| record.id.as_str()).collect();
    let mut sorted = ids.clone();
    sorted.sort_unstable();
    assert_eq!(ids, sorted, "records() is in id-text order");

    let mut reversed = records.clone();
    reversed.reverse();
    let mut rotated = records.clone();
    rotated.rotate_left(1);
    for permutation in [records.clone(), reversed, rotated] {
        let restored = CandidateRegistry::restore(permutation).expect("restore");
        assert_eq!(restored, registry);
        assert_eq!(restored.records(), records);
    }

    // The wire survives JSON unchanged, bookkeeping included.
    let json = serde_json::to_string(&records).expect("serialize");
    let parsed: Vec<CandidateRecordWire> = serde_json::from_str(&json).expect("parse");
    assert_eq!(parsed, records);
    let second = parsed
        .iter()
        .find(|record| record.id == s04_id(2))
        .expect("epoch 2");
    assert_eq!(second.observing_at_ns, Some(T0 + 4));
    assert_eq!(
        second.decision,
        Some(DecisionMark {
            at_ns: T0 + 6,
            read: "read-1".to_string(),
        })
    );
    assert_eq!(
        CandidateRegistry::restore(parsed).expect("restore"),
        registry
    );
}

#[test]
fn a_restored_registry_continues_where_the_snapshot_stopped() {
    let mut restored = CandidateRegistry::restore(populated().records()).expect("restore");
    // The open epoch 2 still holds the identity...
    assert_eq!(
        restored
            .discover(
                &signal(SCOPE, Horizon::Days, T0 + 9),
                &S04.identity,
                DiscoveryAxis::Structural,
            )
            .unwrap_err()
            .code(),
        "ALREADY_OPEN"
    );
    // ...its scenario id is still held...
    let other = observe(&mut restored, "FLAG", T0 + 9);
    let same_id = ScenarioFacts {
        scenario_id: "SCN-S04-2".to_string(),
        expiry_at_ns: T0 + 5_000,
        ..s04_facts()
    };
    let scenario = on_candidate_ready(restored.get(&other).expect("record"), &same_id, &S04)
        .expect("scenario");
    assert_eq!(
        restored
            .attach_scenario(&other, scenario, T0 + 9)
            .unwrap_err()
            .code(),
        "DUPLICATE_SCENARIO_ID"
    );
    // ...its decision is still the floor...
    assert_eq!(
        restored
            .note_decision(&s04_id(2), T0 + 6, "read-2")
            .unwrap_err()
            .code(),
        "DECISION_CONFLICT"
    );
    // ...and once it closes, the next epoch is 3, never a revived 1.
    restored
        .close(&s04_id(2), CandidateTerminalReason::Superseded, T0 + 9)
        .expect("close");
    let next = restored
        .discover(
            &signal(SCOPE, Horizon::Days, T0 + 10),
            &S04.identity,
            DiscoveryAxis::Structural,
        )
        .expect("rediscover");
    assert_eq!(next.candidate_id, s04_id(3));
}

#[test]
fn a_contradictory_snapshot_is_refused() {
    let records = populated().records();
    let find = |epoch: u32| {
        records
            .iter()
            .find(|record| record.id == s04_id(epoch))
            .expect("record")
            .clone()
    };
    let closed = find(1);
    let ready = find(2);
    let observing = records
        .iter()
        .find(|record| record.state == CandidateState::Observing)
        .expect("observing")
        .clone();
    // Another open SCENARIO_READY candidate holding epoch 2's scenario id.
    let twin = {
        let mut registry = CandidateRegistry::new();
        let id = observe(&mut registry, "RANGE_TOP", T0 + 4);
        let facts = ScenarioFacts {
            scenario_id: "SCN-S04-2".to_string(),
            expiry_at_ns: T0 + 5_000,
            ..s04_facts()
        };
        let scenario =
            on_candidate_ready(registry.get(&id).expect("record"), &facts, &S04).expect("scenario");
        registry
            .attach_scenario(&id, scenario, T0 + 5)
            .expect("ready");
        registry.records().remove(0)
    };
    let reopened_closed = |ready: &CandidateRecordWire| CandidateRecordWire {
        state: CandidateState::Closed,
        terminal: Some(CandidateTerminalWire {
            reason: CandidateTerminalReason::Superseded,
            at_ns: T0 + 9,
        }),
        revision: ready.revision + 1,
        ..ready.clone()
    };
    let fields_mismatch = "INVALID_RECORD: the fields do not match the state (observing instant, scenario, terminal reason)";

    let cases: Vec<(&str, Vec<CandidateRecordWire>, &str)> = vec![
        (
            "one id twice",
            vec![ready.clone(), ready.clone()],
            "DUPLICATE_RECORD",
        ),
        (
            "two open candidates of one identity",
            vec![
                ready.clone(),
                CandidateRecordWire {
                    state: CandidateState::ScenarioReady,
                    terminal: None,
                    ..closed.clone()
                },
            ],
            "INVALID_RECORD: two open candidates share one identity",
        ),
        (
            "an open epoch older than a closed one",
            vec![
                CandidateRecordWire {
                    state: CandidateState::ScenarioReady,
                    terminal: None,
                    ..closed.clone()
                },
                reopened_closed(&ready),
            ],
            "INVALID_RECORD: an open candidate is older than a closed epoch of its identity",
        ),
        (
            "an open epoch discovered no later than its identity closed",
            vec![
                closed.clone(),
                CandidateRecordWire {
                    created: pit(T0 + 3),
                    ..ready.clone()
                },
            ],
            "INVALID_RECORD: an open candidate was discovered no later than its identity last closed",
        ),
        (
            "two open candidates of one scenario id",
            vec![ready.clone(), twin],
            "INVALID_RECORD: two open candidates share one scenario id",
        ),
        (
            "SCENARIO_READY without its scenario",
            vec![CandidateRecordWire {
                scenario: None,
                ready_at_ns: None,
                entry: None,
                last_why_not: None,
                last_step_at_ns: None,
                decision: None,
                ..ready.clone()
            }],
            fields_mismatch,
        ),
        (
            "OBSERVING with an entry state",
            vec![CandidateRecordWire {
                entry: Some(EntryState::Watch),
                ..observing.clone()
            }],
            fields_mismatch,
        ),
        (
            "OBSERVING without its observing instant",
            vec![CandidateRecordWire {
                observing_at_ns: None,
                ..observing.clone()
            }],
            fields_mismatch,
        ),
        (
            "CLOSED without a reason",
            vec![CandidateRecordWire {
                terminal: None,
                ..closed.clone()
            }],
            fields_mismatch,
        ),
        (
            "a reason on an open record",
            vec![CandidateRecordWire {
                terminal: Some(CandidateTerminalWire {
                    reason: CandidateTerminalReason::Superseded,
                    at_ns: T0 + 9,
                }),
                ..ready.clone()
            }],
            fields_mismatch,
        ),
        (
            "a scenario without its ready instant",
            vec![CandidateRecordWire {
                ready_at_ns: None,
                ..ready.clone()
            }],
            "INVALID_RECORD: a scenario, its ready instant and an entry state come together",
        ),
        (
            "a scenario without an observation",
            vec![CandidateRecordWire {
                observing_at_ns: None,
                ..ready.clone()
            }],
            "INVALID_RECORD: a scenario follows observation",
        ),
        (
            "a decision without an entry state",
            vec![CandidateRecordWire {
                decision: Some(DecisionMark {
                    at_ns: T0 + 8,
                    read: "read".to_string(),
                }),
                ..observing.clone()
            }],
            "INVALID_RECORD: entry steps, decisions and why_not markers exist only with an entry state",
        ),
        (
            "an entry that left WATCH without a step",
            vec![CandidateRecordWire {
                last_step_at_ns: None,
                ..ready.clone()
            }],
            "INVALID_RECORD: an entry that left WATCH was stepped",
        ),
        (
            "a blank why_not",
            vec![CandidateRecordWire {
                last_why_not: Some(" ".to_string()),
                ..ready.clone()
            }],
            "INVALID_RECORD: a why_not code must not be blank",
        ),
        (
            "a blank decision read",
            vec![CandidateRecordWire {
                decision: Some(DecisionMark {
                    at_ns: T0 + 6,
                    read: " ".to_string(),
                }),
                ..ready.clone()
            }],
            "INVALID_RECORD: a decision read must not be blank",
        ),
        (
            "another candidate's scenario",
            vec![CandidateRecordWire {
                scenario: closed.scenario.clone(),
                ..ready.clone()
            }],
            "INVALID_RECORD: the scenario names another candidate",
        ),
        (
            "a scenario expiring no later than the creation",
            vec![CandidateRecordWire {
                created: pit(T0 + 5_000),
                ..ready.clone()
            }],
            "INVALID_RECORD: the scenario expires no later than the candidate was created",
        ),
        (
            "an observation before the creation",
            vec![CandidateRecordWire {
                observing_at_ns: Some(T0 + 3),
                ..ready.clone()
            }],
            "INVALID_RECORD: observation precedes the candidate's creation",
        ),
        (
            "readiness before the observation",
            vec![CandidateRecordWire {
                ready_at_ns: Some(T0 + 3),
                ..ready.clone()
            }],
            "INVALID_RECORD: the scenario precedes the candidate's observation",
        ),
        (
            "a step before readiness",
            vec![CandidateRecordWire {
                last_step_at_ns: Some(T0 + 4),
                ..ready.clone()
            }],
            "INVALID_RECORD: an entry step precedes the candidate's scenario",
        ),
        (
            "a decision before readiness",
            vec![CandidateRecordWire {
                decision: Some(DecisionMark {
                    at_ns: T0 + 4,
                    read: "read".to_string(),
                }),
                ..ready.clone()
            }],
            "INVALID_RECORD: a decision precedes the candidate's scenario",
        ),
        (
            "a close before the last step",
            vec![CandidateRecordWire {
                state: CandidateState::Closed,
                terminal: Some(CandidateTerminalWire {
                    reason: CandidateTerminalReason::Superseded,
                    at_ns: T0 + 5,
                }),
                ..ready.clone()
            }],
            "INVALID_RECORD: the close precedes the candidate's last instant",
        ),
        (
            "an OBSERVING revision that skips its move",
            vec![CandidateRecordWire {
                revision: 0,
                ..observing.clone()
            }],
            "INVALID_RECORD: the revision does not count the moves the record shows",
        ),
        (
            "a DISCOVERED revision that counts a move it never made",
            vec![CandidateRecordWire {
                state: CandidateState::Discovered,
                observing_at_ns: None,
                ..observing.clone()
            }],
            "INVALID_RECORD: the revision does not count the moves the record shows",
        ),
        (
            "an ARMED revision below its moves",
            vec![CandidateRecordWire {
                revision: 2,
                ..ready.clone()
            }],
            "INVALID_RECORD: the revision does not count the moves the record shows",
        ),
        (
            "epoch 0",
            vec![CandidateRecordWire {
                id: s04_id(0),
                ..observing.clone()
            }],
            "INVALID_RECORD: discovery epochs start at FIRST_EPOCH",
        ),
        (
            "ORDER_PENDING without its intent",
            vec![CandidateRecordWire {
                entry: Some(EntryState::OrderPending),
                revision: 5,
                ..ready.clone()
            }],
            "INVALID_RECORD: an order intent is carried exactly at ORDER_PENDING and ACTIVE",
        ),
        (
            "an intent on an ARMED record",
            vec![CandidateRecordWire {
                order: Some(order_mark("INT-1", T0 + 6)),
                revision: 4,
                ..ready.clone()
            }],
            "INVALID_RECORD: an order intent is carried exactly at ORDER_PENDING and ACTIVE",
        ),
        (
            "a blank intent",
            vec![CandidateRecordWire {
                entry: Some(EntryState::OrderPending),
                order: Some(order_mark(" ", T0 + 6)),
                revision: 5,
                ..ready.clone()
            }],
            "INVALID_RECORD: an order intent id must not be blank",
        ),
        (
            "an order before readiness",
            vec![CandidateRecordWire {
                entry: Some(EntryState::OrderPending),
                order: Some(order_mark("INT-1", T0 + 4)),
                revision: 5,
                ..ready.clone()
            }],
            "INVALID_RECORD: the order precedes the candidate's scenario",
        ),
        (
            "a last step before the order",
            vec![CandidateRecordWire {
                entry: Some(EntryState::OrderPending),
                order: Some(order_mark("INT-1", T0 + 7)),
                revision: 5,
                ..ready.clone()
            }],
            "INVALID_RECORD: the last entry step precedes the order",
        ),
        (
            "an order at the scenario's expiry",
            vec![CandidateRecordWire {
                entry: Some(EntryState::OrderPending),
                order: Some(order_mark("INT-1", T0 + 5_000)),
                last_step_at_ns: Some(T0 + 5_000),
                revision: 5,
                ..ready.clone()
            }],
            "INVALID_RECORD: the order was placed at or after the scenario's expiry",
        ),
        (
            "readiness at the scenario's expiry",
            vec![CandidateRecordWire {
                ready_at_ns: Some(T0 + 5_000),
                last_step_at_ns: Some(T0 + 5_000),
                decision: None,
                ..ready.clone()
            }],
            "INVALID_RECORD: the scenario was attached at or after its expiry",
        ),
        (
            "a TRIGGERED revision that counts one entry move",
            vec![CandidateRecordWire {
                entry: Some(EntryState::Triggered),
                revision: 3,
                ..ready.clone()
            }],
            "INVALID_RECORD: the revision does not count the moves the record shows",
        ),
        (
            "an ORDER_PENDING revision below its moves",
            vec![CandidateRecordWire {
                entry: Some(EntryState::OrderPending),
                order: Some(order_mark("INT-1", T0 + 6)),
                revision: 4,
                ..ready.clone()
            }],
            "INVALID_RECORD: the revision does not count the moves the record shows",
        ),
        (
            "an ACTIVE revision below its moves",
            vec![CandidateRecordWire {
                entry: Some(EntryState::Active),
                order: Some(order_mark("INT-1", T0 + 6)),
                revision: 5,
                ..ready.clone()
            }],
            "INVALID_RECORD: the revision does not count the moves the record shows",
        ),
        (
            "two candidates share one order intent",
            vec![
                CandidateRecordWire {
                    entry: Some(EntryState::OrderPending),
                    order: Some(order_mark("INT-1", T0 + 6)),
                    revision: 5,
                    ..ready.clone()
                },
                CandidateRecordWire {
                    entry: Some(EntryState::OrderPending),
                    order: Some(order_mark("INT-1", T0 + 1)),
                    last_step_at_ns: Some(T0 + 1),
                    revision: 6,
                    ..closed.clone()
                },
            ],
            "INVALID_RECORD: two candidates share one order intent",
        ),
    ];
    for (case, wires, expected) in cases {
        let refused = match CandidateRegistry::restore(wires) {
            Ok(_) => "restored".to_string(),
            Err(LifecycleError::InvalidRecord { reason, .. }) => {
                format!("INVALID_RECORD: {reason}")
            }
            Err(other) => other.code().to_string(),
        };
        assert_eq!(refused, expected, "{case}");
    }
    // The shapes the refusals were built from restore on their own, and an
    // ORDER_PENDING or ACTIVE record restores with the intent it was ordered
    // under and a revision that counts every entry move it took.
    CandidateRegistry::restore(vec![closed, ready.clone(), observing]).expect("valid");
    // ORDER_PENDING and ACTIVE are three and four entry moves past WATCH.
    for (entry, revision) in [(EntryState::OrderPending, 5), (EntryState::Active, 6)] {
        CandidateRegistry::restore(vec![CandidateRecordWire {
            entry: Some(entry),
            order: Some(order_mark("INT-1", T0 + 6)),
            revision,
            ..ready.clone()
        }])
        .expect("an ordered entry restores with its intent");
    }
}

fn order_mark(intent_id: &str, at_ns: i64) -> OrderMark {
    OrderMark {
        intent_id: intent_id.to_string(),
        at_ns,
    }
}

// ----------------------------------------------------------------- scenario

#[test]
fn the_scenario_takes_every_field_from_the_ir_or_a_fact() {
    let (registry, id) = observing();
    let envelope = on_candidate_ready(registry.get(&id).expect("record"), &s04_facts(), &S04)
        .expect("scenario");
    assert_eq!(envelope.scenario_id(), "SCN-S04-1");
    assert_eq!(envelope.revision(), FIRST_SCENARIO_REVISION);
    assert_eq!(envelope.candidate_id(), &id);
    assert_eq!(envelope.horizon(), Horizon::Days);
    assert_eq!(envelope.market_sentence(), "");
    assert_eq!(
        envelope.entry_opportunities(),
        ["breakout_immediate", "retest_queue"]
    );
    let coordinates = envelope.coordinates();
    assert_eq!(coordinates.entry(), fixed(10_100));
    assert_eq!(coordinates.stop(), Some(fixed(9_800)));
    assert_eq!(coordinates.target(), Some(fixed(12_000)));
    assert_eq!(coordinates.wait_label(), "await_break_accept");
    assert_eq!(coordinates.expiry_at_ns(), T0 + 1_000);
    let clauses: Vec<(InvalidationKind, &str)> = envelope
        .invalidation()
        .iter()
        .map(|clause| (clause.kind, clause.spec.as_str()))
        .collect();
    assert_eq!(
        clauses,
        [
            (InvalidationKind::PriceStop, "trigger_level_break_intraday"),
            (InvalidationKind::PriceStop, "structure_break_intraday"),
            (InvalidationKind::Thesis, "rvol_collapse"),
        ]
    );
    assert_eq!(envelope.policy_version(), "1.0.0");
    assert_eq!(envelope.policy_refs(), ["SWING_SCENARIO_FACTORY_V1@1.0.0"]);
}

/// An `OBSERVING` ACC candidate: `MONTHS`, no declared stop.
fn acc_observing() -> (CandidateRegistry, CandidateId) {
    let mut registry = CandidateRegistry::new();
    let id = registry
        .discover(
            &signal("QUALITY_BASE", Horizon::Months, T0),
            &ACC.identity,
            DiscoveryAxis::Quality,
        )
        .expect("discover")
        .candidate_id;
    registry
        .advance(&id, CandidateState::Observing, T0)
        .expect("observe");
    (registry, id)
}

#[test]
fn a_declared_coordinate_needs_its_fact_and_an_absent_one_takes_none() {
    let (registry, id) = observing();
    let record = registry.get(&id).expect("record");
    let no_stop = ScenarioFacts {
        stop_price: None,
        ..s04_facts()
    };
    assert_eq!(
        on_candidate_ready(record, &no_stop, &S04),
        Err(ScenarioRefusal::FactMissing {
            label: "base_low".to_string()
        })
    );
    let no_target = ScenarioFacts {
        target_price: None,
        ..s04_facts()
    };
    assert_eq!(
        on_candidate_ready(record, &no_target, &S04),
        Err(ScenarioRefusal::FactMissing {
            label: "r_multiple_ladder".to_string()
        })
    );

    // ACC declares no stop: none is accepted, one supplied is refused.
    let (acc_registry, acc_id) = acc_observing();
    let acc_record = acc_registry.get(&acc_id).expect("record");
    let acc_facts = ScenarioFacts {
        scenario_id: "SCN-ACC-1".to_string(),
        stop_price: None,
        ..s04_facts()
    };
    let envelope =
        on_candidate_ready(acc_record, &acc_facts, &ACC).expect("no stop, THESIS clauses");
    assert_eq!(envelope.coordinates().stop(), None);
    let with_stop = ScenarioFacts {
        stop_price: Some(fixed(9_000)),
        ..acc_facts.clone()
    };
    let refused = on_candidate_ready(acc_record, &with_stop, &ACC).unwrap_err();
    assert_eq!(
        refused,
        ScenarioRefusal::FactUndeclared { coordinate: "stop" }
    );
    assert_eq!(refused.code(), "FACT_UNDECLARED");
    // A structure level is the stop's own: none without a stop.
    let floor_without_stop = ScenarioFacts {
        structure_floor: Some(fixed(9_500)),
        ladder_legs: Vec::new(),
        anchor_observed_at_ns: None,
        ..acc_facts.clone()
    };
    assert_eq!(
        on_candidate_ready(acc_record, &floor_without_stop, &ACC),
        Err(ScenarioRefusal::FactUndeclared {
            coordinate: "structure_floor"
        })
    );

    // Beside the stop it is carried into the envelope, strictly above it.
    let floored = ScenarioFacts {
        structure_floor: Some(fixed(9_900)),
        ladder_legs: Vec::new(),
        anchor_observed_at_ns: None,
        ..s04_facts()
    };
    let envelope = on_candidate_ready(record, &floored, &S04).expect("a floored scenario");
    assert_eq!(envelope.coordinates().structure_floor(), Some(fixed(9_900)));
    let at_the_stop = ScenarioFacts {
        structure_floor: Some(fixed(9_800)),
        ladder_legs: Vec::new(),
        anchor_observed_at_ns: None,
        ..s04_facts()
    };
    assert_eq!(
        on_candidate_ready(record, &at_the_stop, &S04)
            .unwrap_err()
            .code(),
        "DOMAIN_REFUSED"
    );
}

/// Long only: a stop strictly below the entry and a target strictly above
/// it, compared as numbers across scales.
#[test]
fn the_long_geometry_is_stop_below_entry_below_target() {
    let (registry, id) = observing();
    let record = registry.get(&id).expect("record");
    let stop_refusal = Err(ScenarioRefusal::DegenerateGeometry {
        reason: "the stop is not below the entry",
    });
    let target_refusal = Err(ScenarioRefusal::DegenerateGeometry {
        reason: "the target is not above the entry",
    });
    let with = |stop: Fixed, target: Fixed| ScenarioFacts {
        stop_price: Some(stop),
        target_price: Some(target),
        ..s04_facts()
    };
    let at = |raw: i64, scale: u8| Fixed::new(raw, scale).expect("fixed");
    let cases = [
        (
            "stop at the entry",
            with(fixed(10_100), fixed(12_000)),
            &stop_refusal,
        ),
        (
            "stop above the entry",
            with(fixed(10_200), fixed(12_000)),
            &stop_refusal,
        ),
        (
            "stop at the entry, another scale",
            with(at(1_010_000, 2), fixed(12_000)),
            &stop_refusal,
        ),
        (
            "target at the entry",
            with(fixed(9_800), fixed(10_100)),
            &target_refusal,
        ),
        (
            "target below the entry",
            with(fixed(9_800), fixed(10_000)),
            &target_refusal,
        ),
    ];
    for (case, facts, expected) in cases {
        let refused = on_candidate_ready(record, &facts, &S04).map(|_| ());
        assert_eq!(&refused, expected, "{case}");
    }
    assert_eq!(
        on_candidate_ready(record, &with(fixed(10_100), fixed(12_000)), &S04)
            .unwrap_err()
            .code(),
        "DEGENERATE_GEOMETRY"
    );
    // One tick inside on both sides, at another scale, is a scenario.
    let tight = with(at(1_009_999, 2), at(1_010_001, 2));
    assert!(on_candidate_ready(record, &tight, &S04).is_ok());

    // Without a stop only the target is checked.
    let (acc_registry, acc_id) = acc_observing();
    let acc_record = acc_registry.get(&acc_id).expect("record");
    let acc_facts = |target: i64| ScenarioFacts {
        scenario_id: "SCN-ACC-1".to_string(),
        stop_price: None,
        target_price: Some(fixed(target)),
        ..s04_facts()
    };
    assert_eq!(
        on_candidate_ready(acc_record, &acc_facts(10_100), &ACC).map(|_| ()),
        target_refusal
    );
    assert!(on_candidate_ready(acc_record, &acc_facts(10_101), &ACC).is_ok());
}

#[test]
fn the_domain_rules_refuse_what_the_envelope_cannot_be() {
    let (registry, id) = observing();
    let record = registry.get(&id).expect("record");
    let zero_entry = ScenarioFacts {
        entry_price: fixed(0),
        ..s04_facts()
    };
    assert!(matches!(
        on_candidate_ready(record, &zero_entry, &S04),
        Err(ScenarioRefusal::Domain(DomainError::InvalidField { .. }))
    ));

    // No invalidation at all.
    let mut empty = S04.clone();
    empty.scenario.invalidation.clear();
    assert_eq!(
        on_candidate_ready(record, &s04_facts(), &empty),
        Err(ScenarioRefusal::Domain(DomainError::EmptyInvalidation))
    );

    // No stop and nothing but PRICE_STOP clauses invalidates on nothing.
    let (acc_registry, acc_id) = acc_observing();
    let mut price_only = ACC.clone();
    price_only.scenario.invalidation = vec![RawInvalidation {
        kind: InvalidationKind::PriceStop,
        spec: "close_below_base".to_string(),
    }];
    let acc_facts = ScenarioFacts {
        scenario_id: "SCN-ACC-1".to_string(),
        stop_price: None,
        ..s04_facts()
    };
    let refused = on_candidate_ready(
        acc_registry.get(&acc_id).expect("record"),
        &acc_facts,
        &price_only,
    )
    .unwrap_err();
    assert!(matches!(
        refused,
        ScenarioRefusal::Domain(DomainError::InvalidField { ref field, .. })
            if field == "scenario.invalidation"
    ));
    assert_eq!(refused.code(), "DOMAIN_REFUSED");
}

#[test]
fn the_scenario_belongs_to_the_candidate_and_outlives_its_creation() {
    // Not yet observed.
    let mut registry = CandidateRegistry::new();
    let id = registry
        .discover(
            &signal(SCOPE, Horizon::Days, T0),
            &S04.identity,
            DiscoveryAxis::Structural,
        )
        .expect("discover")
        .candidate_id;
    assert_eq!(
        on_candidate_ready(registry.get(&id).expect("record"), &s04_facts(), &S04),
        Err(ScenarioRefusal::NotObserving {
            state: CandidateState::Discovered
        })
    );

    let (registry, id) = observing();
    let record = registry.get(&id).expect("record");
    assert_eq!(
        on_candidate_ready(record, &s04_facts(), &ACC).map_err(|refusal| refusal.code()),
        Err("PACKAGE_MISMATCH")
    );
    let mut weeks = S04.clone();
    weeks.scenario.horizon = Horizon::Weeks;
    assert_eq!(
        on_candidate_ready(record, &s04_facts(), &weeks),
        Err(ScenarioRefusal::HorizonMismatch {
            candidate: Horizon::Days,
            package: Horizon::Weeks,
        })
    );
    let blank = ScenarioFacts {
        scenario_id: " ".to_string(),
        ..s04_facts()
    };
    assert_eq!(
        on_candidate_ready(record, &blank, &S04),
        Err(ScenarioRefusal::BlankScenarioId)
    );
    // Expiry: equal to the creation instant refuses, one after passes.
    let at_creation = ScenarioFacts {
        expiry_at_ns: T0,
        ..s04_facts()
    };
    assert_eq!(
        on_candidate_ready(record, &at_creation, &S04),
        Err(ScenarioRefusal::ExpiryNotAfterCreation {
            expiry_at_ns: T0,
            created_at_ns: T0,
        })
    );
    let after = ScenarioFacts {
        expiry_at_ns: T0 + 1,
        ..s04_facts()
    };
    assert!(on_candidate_ready(record, &after, &S04).is_ok());
}

// ----------------------------------------------------------------- entry

/// What a cell of the entry table holds.
#[derive(Debug, PartialEq, Eq)]
enum Cell {
    Invalidate(EntryState),
    DataNotReady(EntryState),
    NotTriggered(EntryState),
    Disarmed(EntryState),
    Arm(EntryState),
    Trigger(EntryState),
    NotSteppable,
}

fn cell(result: Result<EntryStep, LifecycleError>) -> Cell {
    match result {
        Err(LifecycleError::NotSteppable(_)) => Cell::NotSteppable,
        Err(other) => panic!("unexpected refusal {other}"),
        Ok(step) => match step.action() {
            EntryAction::Invalidate => Cell::Invalidate(step.to()),
            EntryAction::Wait(WaitReason::DataNotReady(_)) => Cell::DataNotReady(step.to()),
            EntryAction::Wait(WaitReason::NotTriggered) => Cell::NotTriggered(step.to()),
            EntryAction::Wait(WaitReason::Disarmed) => Cell::Disarmed(step.to()),
            EntryAction::Arm => Cell::Arm(step.to()),
            EntryAction::Trigger => Cell::Trigger(step.to()),
        },
    }
}

/// The module-doc table: state × (Invalidated, Undecidable, Inert, Armed,
/// Triggered).
#[test]
fn the_entry_table_is_total() {
    use Cell::{Arm, DataNotReady, Disarmed, Invalidate, NotSteppable, NotTriggered, Trigger};
    use EntryState::{Active, Armed, OrderPending, Triggered, Watch};
    let expected: BTreeMap<&str, [Cell; 5]> = BTreeMap::from([
        (
            "WATCH",
            [
                Invalidate(Watch),
                DataNotReady(Watch),
                NotTriggered(Watch),
                Arm(Armed),
                Arm(Armed),
            ],
        ),
        (
            "ARMED",
            [
                Invalidate(Watch),
                DataNotReady(Armed),
                Disarmed(Watch),
                NotTriggered(Armed),
                Trigger(Triggered),
            ],
        ),
        (
            "TRIGGERED",
            [
                NotSteppable,
                NotSteppable,
                NotSteppable,
                NotSteppable,
                NotSteppable,
            ],
        ),
        (
            "ORDER_PENDING",
            [
                NotSteppable,
                NotSteppable,
                NotSteppable,
                NotSteppable,
                NotSteppable,
            ],
        ),
        (
            "ACTIVE",
            [
                NotSteppable,
                NotSteppable,
                NotSteppable,
                NotSteppable,
                NotSteppable,
            ],
        ),
    ]);
    let mut cells = 0;
    for state in [Watch, Armed, Triggered, OrderPending, Active] {
        let row = &expected[state.code()];
        for (column, (outcome, input)) in outcome_inputs().iter().enumerate() {
            assert_eq!(cell(step(state, input)), row[column], "{state} x {outcome}");
            cells += 1;
        }
    }
    assert_eq!(cells, 25);
    // Every move the table makes is a domain edge.
    for (from, to) in [(Watch, Armed), (Armed, Triggered), (Armed, Watch)] {
        assert!(from.can_transition(to), "{from} -> {to}");
    }
}

#[test]
fn undecidable_is_never_arm_or_trigger() {
    let healthy = |raw| slot(Some(raw), Quality::Healthy);
    // Each input would trigger if the missing or unhealthy slot were healthy.
    let cases: Vec<(&str, Vec<(&str, InputSlot)>)> = vec![
        (
            "zone_lo missing",
            vec![
                ("close", healthy(105)),
                ("volume", healthy(10)),
                ("zone_hi", healthy(100)),
            ],
        ),
        (
            "close stale",
            vec![
                ("close", slot(Some(105), Quality::Stale)),
                ("volume", healthy(10)),
                ("zone_hi", healthy(100)),
                ("zone_lo", healthy(95)),
            ],
        ),
        (
            "zone_hi without a value",
            vec![
                ("close", healthy(105)),
                ("volume", healthy(10)),
                ("zone_hi", slot(None, Quality::Healthy)),
                ("zone_lo", healthy(95)),
            ],
        ),
        (
            "volume conflicted",
            vec![
                ("close", healthy(105)),
                ("volume", slot(Some(10), Quality::Conflicted)),
                ("zone_hi", healthy(100)),
                ("zone_lo", healthy(95)),
            ],
        ),
        ("nothing supplied", Vec::new()),
    ];
    for (case, slots) in cases {
        let input = EvalInput::new(slots).expect("input");
        for state in [EntryState::Watch, EntryState::Armed] {
            let step = step(state, &input).expect("step");
            assert!(
                matches!(
                    step.action(),
                    EntryAction::Wait(WaitReason::DataNotReady(_))
                ),
                "{case} from {state}: {:?}",
                step.action()
            );
            assert_eq!(step.to(), state, "{case}: nothing moves");
        }
    }
}

#[test]
fn a_data_wait_names_each_undecided_input_once_in_order() {
    // `close` feeds all three guards and `zone_hi` two of them: each is one
    // reason, sorted by identifier.
    let input = EvalInput::new(vec![
        ("volume", slot(Some(10), Quality::Healthy)),
        ("zone_lo", slot(Some(95), Quality::Healthy)),
        ("close", slot(Some(105), Quality::Stale)),
    ])
    .expect("input");
    let step = step(EntryState::Watch, &input).expect("step");
    let EntryAction::Wait(WaitReason::DataNotReady(reasons)) = step.action() else {
        panic!("a data wait, got {:?}", step.action());
    };
    assert_eq!(
        reasons,
        &[
            UndecidableReason {
                input: "close".to_string(),
                quality_or_missing: QualityOrMissing::Unhealthy(Quality::Stale),
            },
            UndecidableReason {
                input: "zone_hi".to_string(),
                quality_or_missing: QualityOrMissing::NotSupplied,
            },
        ]
    );
}

#[test]
fn watch_triggered_arms_and_the_second_step_triggers() {
    let triggering = input(105, 10, Some(100), Some(95));
    let first = step(EntryState::Watch, &triggering).expect("first step");
    assert_eq!(
        (first.from(), first.to(), first.action()),
        (EntryState::Watch, EntryState::Armed, &EntryAction::Arm)
    );
    let second = step(first.to(), &triggering).expect("second step");
    assert_eq!(
        (second.from(), second.to(), second.action()),
        (
            EntryState::Armed,
            EntryState::Triggered,
            &EntryAction::Trigger
        )
    );
    // Both steps read the same verdicts: the second is a separate step, not a
    // different decision.
    assert_eq!(first.decision(), second.decision());
}

#[test]
fn a_guard_refusal_is_never_a_verdict() {
    // `close` typed NUMBER by the guards, carried as CODE.
    let input = EvalInput::new(vec![
        (
            "close",
            InputSlot {
                value: Some(Value::Code("105".to_string())),
                quality: Quality::Healthy,
            },
        ),
        ("volume", slot(Some(10), Quality::Healthy)),
        ("zone_hi", slot(Some(100), Quality::Healthy)),
        ("zone_lo", slot(Some(95), Quality::Healthy)),
    ])
    .expect("input");
    let refused = step(EntryState::Watch, &input).unwrap_err();
    assert!(matches!(refused, LifecycleError::Eval(_)));
    assert_eq!(refused.code(), "EVAL_REFUSED");
    // From a state the scan does not step, nothing is evaluated at all.
    assert_eq!(
        step(EntryState::Triggered, &input),
        Err(LifecycleError::NotSteppable(EntryState::Triggered))
    );
}

#[test]
fn the_same_input_steps_the_same_way_in_any_slot_order() {
    let forward = input(105, 0, Some(100), Some(95));
    let backward = EvalInput::new(vec![
        ("zone_lo", slot(Some(95), Quality::Healthy)),
        ("zone_hi", slot(Some(100), Quality::Healthy)),
        ("volume", slot(Some(0), Quality::Healthy)),
        ("close", slot(Some(105), Quality::Healthy)),
    ])
    .expect("input");
    for state in [EntryState::Watch, EntryState::Armed] {
        let once = step(state, &forward).expect("step");
        assert_eq!(step(state, &forward).expect("again"), once);
        assert_eq!(step(state, &backward).expect("permuted"), once);
    }
}

/// `ScenarioEnvelope` round-trips through serde (the snapshot carries it).
#[test]
fn the_snapshot_scenario_is_the_validated_envelope() {
    let (registry, id) = ready();
    let wire = registry.records();
    let scenario: &ScenarioEnvelope = wire[0].scenario.as_ref().expect("scenario");
    assert_eq!(scenario.candidate_id(), &id);
    let json = serde_json::to_string(scenario).expect("serialize");
    let parsed: ScenarioEnvelope = serde_json::from_str(&json).expect("parse");
    assert_eq!(&parsed, scenario);
}

// ------------------------------------------------------------ entry moves

/// `ready()` stepped to `TRIGGERED`: armed at `T0 + 1`, triggered at `T0 + 2`
/// (revision 4, floor `T0 + 2`, scenario expiry `T0 + 1_000`).
fn triggered() -> (CandidateRegistry, CandidateId) {
    let (mut registry, id) = ready();
    let triggering = input(105, 10, Some(100), Some(95));
    let arm = step(EntryState::Watch, &triggering).expect("arm");
    registry.apply_entry_step(&id, &arm, T0 + 1).expect("armed");
    let trigger = step(EntryState::Armed, &triggering).expect("trigger");
    registry
        .apply_entry_step(&id, &trigger, T0 + 2)
        .expect("triggered");
    (registry, id)
}

/// `triggered()` ordered under `INT-1` at `T0 + 3` (revision 5).
fn ordered() -> (CandidateRegistry, CandidateId) {
    let (mut registry, id) = triggered();
    registry
        .mark_ordered(&id, T0 + 3, "INT-1")
        .expect("ordered");
    (registry, id)
}

fn entry_move(
    id: &CandidateId,
    from: EntryState,
    to: EntryState,
    at_ns: i64,
    revision: u32,
) -> EntryMove {
    EntryMove {
        candidate_id: id.clone(),
        from,
        to,
        at_ns,
        revision,
    }
}

/// The four moves, each on its own path, record what the table says: the
/// state, the revision, the step instant, the intent and the why_not marker.
#[test]
fn the_entry_moves_after_the_trigger_are_the_domain_edges() {
    let (mut registry, id) = triggered();
    assert_eq!(registry.get(&id).expect("record").revision(), 4);

    // TRIGGERED -> ORDER_PENDING, then the first fill.
    assert_eq!(
        registry.mark_ordered(&id, T0 + 3, "INT-1"),
        Ok(entry_move(
            &id,
            EntryState::Triggered,
            EntryState::OrderPending,
            T0 + 3,
            5
        ))
    );
    let record = registry.get(&id).expect("record");
    assert_eq!(record.entry(), Some(EntryState::OrderPending));
    assert_eq!(record.order(), Some(&order_mark("INT-1", T0 + 3)));
    assert_eq!(record.last_step_at_ns(), Some(T0 + 3));
    assert_eq!(record.floor_ns(), T0 + 3);
    assert_eq!(
        registry.mark_active(&id, T0 + 4),
        Ok(entry_move(
            &id,
            EntryState::OrderPending,
            EntryState::Active,
            T0 + 4,
            6
        ))
    );
    let record = registry.get(&id).expect("record");
    assert_eq!(record.entry(), Some(EntryState::Active));
    assert_eq!(
        record.order(),
        Some(&order_mark("INT-1", T0 + 3)),
        "the intent stays with the filled entry"
    );
    assert_eq!(record.state(), CandidateState::ScenarioReady);

    // TRIGGERED -> WATCH after a refusal: the reason is the why_not marker.
    let (mut refused, id) = triggered();
    assert_eq!(
        refused.release_trigger(&id, T0 + 3, "CAPITAL_DENY"),
        Ok(entry_move(
            &id,
            EntryState::Triggered,
            EntryState::Watch,
            T0 + 3,
            5
        ))
    );
    let record = refused.get(&id).expect("record");
    assert_eq!(record.entry(), Some(EntryState::Watch));
    assert_eq!(record.order(), None);
    assert_eq!(record.last_why_not(), Some("CAPITAL_DENY"));
    assert_eq!(refused.note_why_not(&id, "CAPITAL_DENY"), Ok(false));

    // ORDER_PENDING -> WATCH when the order ended unfilled: the intent leaves.
    let (mut unfilled, id) = ordered();
    assert_eq!(
        unfilled.release_order(&id, T0 + 4, "ORDER_REJECTED"),
        Ok(entry_move(
            &id,
            EntryState::OrderPending,
            EntryState::Watch,
            T0 + 4,
            6
        ))
    );
    let record = unfilled.get(&id).expect("record");
    assert_eq!(record.entry(), Some(EntryState::Watch));
    assert_eq!(record.order(), None);
    assert_eq!(record.last_why_not(), Some("ORDER_REJECTED"));

    // Every move is an edge of the domain table.
    for (from, to) in [
        (EntryState::Triggered, EntryState::OrderPending),
        (EntryState::Triggered, EntryState::Watch),
        (EntryState::OrderPending, EntryState::Active),
        (EntryState::OrderPending, EntryState::Watch),
    ] {
        assert!(from.can_transition(to), "{from} -> {to}");
    }
}

type Move = fn(&mut CandidateRegistry, &CandidateId) -> Result<EntryMove, LifecycleError>;

/// A registry holding one S04 candidate at `state`.
fn at_entry(state: EntryState) -> (CandidateRegistry, CandidateId) {
    match state {
        EntryState::Watch => ready(),
        EntryState::Armed => {
            let (mut registry, id) = ready();
            let arm = step(EntryState::Watch, &input(105, 0, Some(100), Some(95))).expect("arm");
            registry.apply_entry_step(&id, &arm, T0 + 1).expect("armed");
            (registry, id)
        }
        EntryState::Triggered => triggered(),
        EntryState::OrderPending => ordered(),
        EntryState::Active => {
            let (mut registry, id) = ordered();
            registry.mark_active(&id, T0 + 4).expect("active");
            (registry, id)
        }
    }
}

/// Each move from each of the five entry states: exactly one state admits a
/// move, every other one is refused and changes nothing.
#[test]
fn each_entry_move_starts_from_exactly_one_state() {
    let moves: [(&str, Move, EntryState); 4] = [
        (
            "mark_ordered",
            |registry, id| registry.mark_ordered(id, T0 + 10, "INT-2"),
            EntryState::Triggered,
        ),
        (
            "release_trigger",
            |registry, id| registry.release_trigger(id, T0 + 10, "SAFETY_DENY"),
            EntryState::Triggered,
        ),
        (
            "mark_active",
            |registry, id| registry.mark_active(id, T0 + 10),
            EntryState::OrderPending,
        ),
        (
            "release_order",
            |registry, id| registry.release_order(id, T0 + 10, "ORDER_CANCELLED"),
            EntryState::OrderPending,
        ),
    ];
    let mut admitted = 0;
    for state in EntryState::ALL {
        for (name, make, from) in &moves {
            let (mut registry, id) = at_entry(state);
            let before = registry.clone();
            let result = make(&mut registry, &id);
            if state == *from {
                let made = result.unwrap_or_else(|error| panic!("{name} from {state}: {error}"));
                assert_eq!((made.from, made.at_ns), (state, T0 + 10), "{name}");
                admitted += 1;
                continue;
            }
            let refused = result.expect_err(name);
            // Ordering an entry already ordered is the second-intent refusal;
            // every other wrong state is a mismatch.
            let expected = if *name == "mark_ordered" && state == EntryState::OrderPending {
                LifecycleError::IntentConflict {
                    candidate_id: id.as_str().to_string(),
                    held: "INT-1".to_string(),
                    offered: "INT-2".to_string(),
                }
            } else {
                LifecycleError::EntryStateMismatch {
                    candidate_id: id.as_str().to_string(),
                    current: state,
                    step_from: *from,
                }
            };
            assert_eq!(refused, expected, "{name} from {state}");
            assert_eq!(
                registry, before,
                "{name} from {state}: a refusal changes nothing"
            );
        }
    }
    assert_eq!(admitted, 4);
}

/// The intent id is a stable key: the same intent again returns the recorded
/// move and changes nothing, another intent is a conflict, a blank one is
/// refused.
#[test]
fn mark_ordered_is_idempotent_under_its_intent_only() {
    let (mut registry, id) = triggered();
    let blank = registry.mark_ordered(&id, T0 + 3, "  ");
    assert_eq!(
        blank,
        Err(LifecycleError::BlankIntent {
            candidate_id: id.as_str().to_string()
        })
    );
    assert_eq!(blank.unwrap_err().code(), "BLANK_INTENT");
    let first = registry
        .mark_ordered(&id, T0 + 3, "INT-1")
        .expect("ordered");
    let settled = registry.clone();
    // A replay, at a later or an earlier instant, is the recorded move.
    for replay_at in [T0 + 9, T0] {
        assert_eq!(
            registry.mark_ordered(&id, replay_at, "INT-1"),
            Ok(first.clone())
        );
        assert_eq!(registry, settled, "a replay changes nothing");
    }
    let conflict = registry.mark_ordered(&id, T0 + 9, "INT-2");
    assert_eq!(
        conflict,
        Err(LifecycleError::IntentConflict {
            candidate_id: id.as_str().to_string(),
            held: "INT-1".to_string(),
            offered: "INT-2".to_string(),
        })
    );
    assert_eq!(conflict.unwrap_err().code(), "INTENT_CONFLICT");
    assert_eq!(registry, settled);
    // The first fill has no key: a second call is refused, and so is ordering
    // once the order filled.
    registry.mark_active(&id, T0 + 4).expect("active");
    assert_eq!(
        registry.mark_active(&id, T0 + 5).unwrap_err().code(),
        "ENTRY_STATE_MISMATCH"
    );
    assert_eq!(
        registry
            .mark_ordered(&id, T0 + 5, "INT-1")
            .unwrap_err()
            .code(),
        "ENTRY_STATE_MISMATCH"
    );
}

/// No order is placed at or after the scenario's expiry; the fill of an order
/// placed before it, and a release, may come after it.
#[test]
fn an_order_is_never_placed_on_an_expired_scenario() {
    let expiry = T0 + 1_000;
    let (mut registry, id) = triggered();
    let settled = registry.clone();
    for at in [expiry, expiry + 1] {
        assert_eq!(
            registry.mark_ordered(&id, at, "INT-1"),
            Err(LifecycleError::AlreadyExpired {
                candidate_id: id.as_str().to_string(),
                expiry_at_ns: expiry,
                at_ns: at,
            })
        );
        assert_eq!(registry, settled);
    }
    registry
        .mark_ordered(&id, expiry - 1, "INT-1")
        .expect("one ns before the expiry");
    registry
        .mark_active(&id, expiry + 1_000)
        .expect("a fill after the expiry");

    let (mut late, id) = triggered();
    late.release_trigger(&id, expiry + 1, "CAPITAL_DENY")
        .expect("a release after the expiry");
}

/// Every move takes an instant at or after the record's floor, and the
/// release instant is the floor of the evaluation that may arm again.
#[test]
fn entry_moves_never_precede_the_floor() {
    let (mut registry, id) = triggered();
    assert_eq!(
        registry.mark_ordered(&id, T0 + 1, "INT-1"),
        Err(LifecycleError::InstantRegression {
            candidate_id: id.as_str().to_string(),
            at_ns: T0 + 1,
            floor_ns: T0 + 2,
        })
    );
    registry
        .mark_ordered(&id, T0 + 2, "INT-1")
        .expect("an equal instant is allowed");
    registry
        .note_decision(&id, T0 + 5, "read-5")
        .expect("decided");
    for refused in [
        registry.mark_active(&id, T0 + 4),
        registry.release_order(&id, T0 + 4, "ORDER_CANCELLED"),
    ] {
        assert_eq!(refused.unwrap_err().code(), "INSTANT_REGRESSION");
    }
    registry
        .mark_active(&id, T0 + 5)
        .expect("the floor itself is allowed");

    let (mut released, id) = triggered();
    released
        .release_trigger(&id, T0 + 5, "CAPITAL_DENY")
        .expect("released");
    let arm = step(EntryState::Watch, &input(105, 10, Some(100), Some(95))).expect("arm");
    assert_eq!(
        released
            .apply_entry_step(&id, &arm, T0 + 4)
            .unwrap_err()
            .code(),
        "INSTANT_REGRESSION"
    );
    assert_eq!(
        released.apply_entry_step(&id, &arm, T0 + 5),
        Ok(EntryState::Armed)
    );
}

/// A released entry is back at `WATCH`: the triggering data arms it and only a
/// second, separate step triggers it — the trigger is never simply retried.
#[test]
fn a_released_entry_arms_and_triggers_again() {
    let (mut registry, id) = triggered();
    registry
        .release_trigger(&id, T0 + 3, "COMPETING_OPPORTUNITY")
        .expect("released");
    let triggering = input(105, 10, Some(100), Some(95));
    let again = step(EntryState::Watch, &triggering).expect("step");
    assert_eq!(again.action(), &EntryAction::Arm);
    assert_eq!(
        registry.apply_entry_step(&id, &again, T0 + 4),
        Ok(EntryState::Armed)
    );
    let trigger = step(EntryState::Armed, &triggering).expect("step");
    assert_eq!(
        registry.apply_entry_step(&id, &trigger, T0 + 5),
        Ok(EntryState::Triggered)
    );
    // Seven lifecycle moves: observe, scenario, arm, trigger, release, arm,
    // trigger.
    assert_eq!(registry.get(&id).expect("record").revision(), 7);
    registry
        .mark_ordered(&id, T0 + 6, "INT-2")
        .expect("the new trigger orders");
}

/// A release needs a reason; a record without an entry state, a `CLOSED`
/// record and an unknown id take no entry move.
#[test]
fn entry_moves_need_an_entry_a_reason_and_a_live_record() {
    let (mut registry, id) = triggered();
    let settled = registry.clone();
    for refused in [
        registry.release_trigger(&id, T0 + 3, " "),
        registry.release_order(&id, T0 + 3, ""),
    ] {
        assert_eq!(
            refused,
            Err(LifecycleError::BlankWhyNot {
                candidate_id: id.as_str().to_string()
            })
        );
    }
    assert_eq!(registry, settled);

    let (mut observing, id) = observing();
    let moves = [
        observing.mark_ordered(&id, T0, "INT-1"),
        observing.release_trigger(&id, T0, "CAPITAL_DENY"),
        observing.mark_active(&id, T0),
        observing.release_order(&id, T0, "ORDER_REJECTED"),
    ];
    for refused in moves {
        assert_eq!(refused.unwrap_err().code(), "NO_ENTRY");
    }

    let (mut closed, id) = ordered();
    closed
        .close(&id, CandidateTerminalReason::Superseded, T0 + 5)
        .expect("close");
    let frozen = closed.clone();
    let moves = [
        closed.mark_ordered(&id, T0 + 6, "INT-1"),
        closed.release_trigger(&id, T0 + 6, "CAPITAL_DENY"),
        closed.mark_active(&id, T0 + 6),
        closed.release_order(&id, T0 + 6, "ORDER_REJECTED"),
    ];
    for refused in moves {
        assert_eq!(refused.unwrap_err().code(), "CANDIDATE_CLOSED");
    }
    assert_eq!(closed, frozen, "a CLOSED record is never revived");
    assert_eq!(
        closed.get(&id).expect("record").order(),
        Some(&order_mark("INT-1", T0 + 3)),
        "the closed record keeps the intent it was ordered under"
    );
    CandidateRegistry::restore(closed.records()).expect("a closed ordered record restores");

    let unknown = s04_id(9);
    assert_eq!(
        closed.mark_active(&unknown, T0).unwrap_err().code(),
        "UNKNOWN_CANDIDATE"
    );
}

/// Ordered and active records survive the snapshot; a record without an order
/// writes no `order` key, so a snapshot taken before the field existed reads
/// as it did.
#[test]
fn ordered_records_survive_the_snapshot() {
    let (mut registry, active) = ordered();
    registry.mark_active(&active, T0 + 4).expect("active");
    let pending = observe(&mut registry, "RANGE_TOP", T0);
    let facts = ScenarioFacts {
        scenario_id: "SCN-S04-RANGE".to_string(),
        ..s04_facts()
    };
    let scenario = on_candidate_ready(registry.get(&pending).expect("record"), &facts, &S04)
        .expect("scenario");
    registry
        .attach_scenario(&pending, scenario, T0)
        .expect("ready");
    let triggering = input(105, 10, Some(100), Some(95));
    for (from, at) in [(EntryState::Watch, T0 + 1), (EntryState::Armed, T0 + 2)] {
        let moved = step(from, &triggering).expect("step");
        registry
            .apply_entry_step(&pending, &moved, at)
            .expect("step");
    }
    registry
        .mark_ordered(&pending, T0 + 3, "INT-9")
        .expect("ordered");

    let records = registry.records();
    assert_eq!(
        CandidateRegistry::restore(records.clone()).expect("restore"),
        registry
    );
    let json = serde_json::to_string(&records).expect("serialize");
    let parsed: Vec<CandidateRecordWire> = serde_json::from_str(&json).expect("parse");
    assert_eq!(parsed, records);
    assert_eq!(
        CandidateRegistry::restore(parsed).expect("restore"),
        registry
    );
    assert!(json.contains("\"order\""));

    // An unordered record's JSON has no `order` key, and parses without one.
    let (plain, _) = ready();
    let plain_records = plain.records();
    let plain_json = serde_json::to_string(&plain_records).expect("serialize");
    assert!(!plain_json.contains("\"order\""));
    let parsed: Vec<CandidateRecordWire> = serde_json::from_str(&plain_json).expect("parse");
    assert_eq!(parsed, plain_records);
}

/// One order intent belongs to one candidate: another candidate's `mark_ordered`
/// under it is refused while any record holds it, closed records included; a
/// release takes it off its record and out of the index.
#[test]
fn an_order_intent_belongs_to_one_candidate() {
    let (mut registry, first) = ordered();
    let second = observe(&mut registry, "RANGE_TOP", T0);
    let facts = ScenarioFacts {
        scenario_id: "SCN-S04-RANGE".to_string(),
        ..s04_facts()
    };
    let scenario =
        on_candidate_ready(registry.get(&second).expect("record"), &facts, &S04).expect("scenario");
    registry
        .attach_scenario(&second, scenario, T0)
        .expect("ready");
    let triggering = input(105, 10, Some(100), Some(95));
    for (from, at) in [(EntryState::Watch, T0 + 1), (EntryState::Armed, T0 + 2)] {
        let moved = step(from, &triggering).expect("step");
        registry
            .apply_entry_step(&second, &moved, at)
            .expect("step");
    }
    let settled = registry.clone();
    let refused = registry.mark_ordered(&second, T0 + 3, "INT-1");
    assert_eq!(
        refused,
        Err(LifecycleError::DuplicateIntent {
            intent_id: "INT-1".to_string(),
            holder: first.as_str().to_string(),
        })
    );
    assert_eq!(refused.unwrap_err().code(), "DUPLICATE_INTENT");
    assert_eq!(registry, settled, "a refusal changes nothing");

    // A closed holder still holds it.
    registry
        .close(&first, CandidateTerminalReason::Superseded, T0 + 4)
        .expect("close");
    assert_eq!(
        registry
            .mark_ordered(&second, T0 + 4, "INT-1")
            .unwrap_err()
            .code(),
        "DUPLICATE_INTENT"
    );
    // The restored registry knows it too.
    let mut restored = CandidateRegistry::restore(registry.records()).expect("restore");
    assert_eq!(
        restored
            .mark_ordered(&second, T0 + 4, "INT-1")
            .unwrap_err()
            .code(),
        "DUPLICATE_INTENT"
    );
    restored
        .mark_ordered(&second, T0 + 4, "INT-2")
        .expect("another intent orders");

    // A release frees it.
    let (mut released, holder) = ordered();
    released
        .release_order(&holder, T0 + 4, "ORDER_REJECTED")
        .expect("released");
    let other = observe(&mut released, "RANGE_TOP", T0);
    let scenario =
        on_candidate_ready(released.get(&other).expect("record"), &facts, &S04).expect("scenario");
    released
        .attach_scenario(&other, scenario, T0)
        .expect("ready");
    for (from, at) in [(EntryState::Watch, T0 + 1), (EntryState::Armed, T0 + 2)] {
        let moved = step(from, &triggering).expect("step");
        released.apply_entry_step(&other, &moved, at).expect("step");
    }
    released
        .mark_ordered(&other, T0 + 5, "INT-1")
        .expect("a released intent is free");
}

/// A trigger and an order clear the why_not marker, so capital's first refusal
/// after a re-trigger is a new code even when it repeats the last cycle's; an
/// arm does not clear it.
#[test]
fn a_trigger_and_an_order_clear_the_why_not_marker() {
    let (mut registry, id) = ready();
    registry
        .note_why_not(&id, "ENTRY_NOT_TRIGGERED")
        .expect("marker");
    let triggering = input(105, 10, Some(100), Some(95));
    let arm = step(EntryState::Watch, &triggering).expect("arm");
    registry.apply_entry_step(&id, &arm, T0 + 1).expect("armed");
    assert_eq!(
        registry.get(&id).expect("record").last_why_not(),
        Some("ENTRY_NOT_TRIGGERED"),
        "an arm keeps the marker"
    );
    let trigger = step(EntryState::Armed, &triggering).expect("trigger");
    registry
        .apply_entry_step(&id, &trigger, T0 + 2)
        .expect("triggered");
    assert_eq!(registry.get(&id).expect("record").last_why_not(), None);

    // Refused, re-armed and re-triggered: the same refusal is a new code.
    registry
        .release_trigger(&id, T0 + 3, "CAPITAL_DENY")
        .expect("released");
    let again = step(EntryState::Watch, &triggering).expect("arm");
    registry
        .apply_entry_step(&id, &again, T0 + 4)
        .expect("armed");
    assert_eq!(
        registry.get(&id).expect("record").last_why_not(),
        Some("CAPITAL_DENY")
    );
    registry
        .apply_entry_step(&id, &trigger, T0 + 5)
        .expect("triggered");
    assert_eq!(registry.get(&id).expect("record").last_why_not(), None);
    assert_eq!(registry.note_why_not(&id, "CAPITAL_DENY"), Ok(true));

    // An order clears it as well.
    registry
        .mark_ordered(&id, T0 + 6, "INT-1")
        .expect("ordered");
    assert_eq!(registry.get(&id).expect("record").last_why_not(), None);
}

/// TRADING-PIPELINE §7-3 (lead 46 2026-10-13): a `WATCH` candidate's scenario is revised to its
/// next revision — the same scenario, the candidate still `SCENARIO_READY` at `WATCH` — and the
/// revision survives a snapshot. A candidate that is not ready has nothing to revise; another
/// scenario's envelope, or the same revision twice, is refused.
#[test]
fn a_watch_scenario_is_revised_to_its_next_revision() {
    let (mut registry, id) = ready();
    let revised = ScenarioFacts {
        entry_price: fixed(10_200),
        stop_price: Some(fixed(9_900)),
        ..s04_facts()
    };
    let next = on_candidate_revised(registry.get(&id).expect("record"), &revised, &S04)
        .expect("a revision");
    assert_eq!(next.revision(), FIRST_SCENARIO_REVISION + 1);

    let (unready, unready_id) = observing();
    assert_eq!(
        on_candidate_revised(unready.get(&unready_id).expect("record"), &revised, &S04)
            .expect_err("nothing to revise")
            .code(),
        "NOT_REVISABLE"
    );

    let foreign = ScenarioFacts {
        scenario_id: "SCN-OTHER".to_string(),
        ..revised.clone()
    };
    let foreign =
        on_candidate_revised(registry.get(&id).expect("record"), &foreign, &S04).expect("built");
    assert_eq!(
        registry
            .revise_scenario(&id, foreign, T0 + 1)
            .expect_err("another scenario")
            .code(),
        "SCENARIO_MISMATCH"
    );

    let moved = registry
        .revise_scenario(&id, next.clone(), T0 + 1)
        .expect("revised");
    assert_eq!(
        (moved.from, moved.to),
        (
            Some(CandidateState::ScenarioReady),
            CandidateState::ScenarioReady
        )
    );
    let record = registry.get(&id).expect("record");
    assert_eq!(record.scenario().map(ScenarioEnvelope::revision), Some(2));
    assert_eq!(
        record
            .scenario()
            .map(|scenario| scenario.coordinates().entry()),
        Some(fixed(10_200))
    );
    assert_eq!(record.entry(), Some(EntryState::Watch));
    assert_eq!(
        registry
            .revise_scenario(&id, next, T0 + 2)
            .expect_err("not the current one + 1")
            .code(),
        "SCENARIO_MISMATCH"
    );

    let restored = CandidateRegistry::restore(registry.records()).expect("restore");
    assert_eq!(restored, registry);

    // runtime.sqlite generation 25 (lead 46): the document the durable tick writes reads back
    // the same, and its scenario is what `candidate_record_document_history_is_kept` admits — the
    // same scenario id, the revision one more than the record held before.
    let json = serde_json::to_string(&registry.records()).expect("serialize");
    let parsed: Vec<CandidateRecordWire> = serde_json::from_str(&json).expect("parse");
    assert_eq!(parsed, registry.records());
    let document: serde_json::Value = serde_json::from_str(&json).expect("a document");
    let scenario = &document[0]["scenario"];
    assert_eq!(scenario["revision"], FIRST_SCENARIO_REVISION + 1);
    assert_eq!(scenario["scenario_id"], s04_facts().scenario_id.as_str());
    // Replay: the restored registry revised again from the same facts is the same registry.
    let (mut replayed, replayed_id) = ready();
    let again = on_candidate_revised(replayed.get(&replayed_id).expect("record"), &revised, &S04)
        .expect("a revision");
    replayed
        .revise_scenario(&replayed_id, again, T0 + 1)
        .expect("revised");
    assert_eq!(replayed, registry);
}
