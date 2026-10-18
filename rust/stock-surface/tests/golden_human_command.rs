//! `HumanCommand` intake and authorisation goldens
//! (`plan/impl/IMP-60-HUMAN-OPS.md` §3, §4, Acceptance "stale HumanCommand
//! reject" / "double click idempotent", `plan/OPS.md` IN-0037/IN-0093).
//!
//! The rows worth pinning are the ones a reviewer cannot check by reading:
//! that the two intake refusals happen in §3's order rather than whichever one
//! a refactor puts first, that a hundred clicks leave one row, that each of the
//! five §4 axes is individually load-bearing, that a risk-reducing command
//! still cannot move without an authenticated actor, and that every refused
//! call leaves the book exactly as it was.
//!
//! The last sections are the hostile half: the TTL elapsing and the target
//! moving *after* intake wrote the durable row, a confirmation collected from
//! another actor, and evidence stamped in the future or before the command it
//! claims to authorise. Each of those passed before the checks existed, so each
//! is pinned by the outcome *and* by the absence of a `DISPATCHED` entry — a
//! refusal that still handed the command to the runtime would satisfy the
//! outcome alone.
//!
//! "A stale revision is answered per class" pins the other direction, which is
//! the dangerous one: IN-0037 requires protection commands to be handled
//! fail-safe under stale state, so every kill, pause, reconcile, exit and trim
//! is asserted to *survive* a revision that moved, against a fixture per
//! command, and to leave the [`StaleObserved`] audit behind when it does.
//! Refusing a brake because the screen aged is the failure mode those fixtures
//! exist to catch.

use stock_domain::human::HumanCommandState;
use stock_surface::command::{
    ActorAuth, ActorId, ApprovalEvent, ApprovalId, AuthMethod, CommandId, CommandLedger,
    CommandOutcome, CommandRecord, EntityId, EntityKind, EntityRef, ExplicitConfirm, HumanCommand,
    HumanCommandKind, HumanPayload, NeutralCommand, RejectReason, Rejection, RiskApproval,
    RiskClass, RiskIncreasing, RiskReducing, StaleObserved, StaleStage, StateRefresh, authorize,
};
use stock_surface::error::SurfaceError;

// ── fixtures ─────────────────────────────────────────────────────────────────

/// One second in nanoseconds.
const SECOND: i64 = 1_000_000_000;

/// When every fixture command is issued.
const ISSUED_AT: i64 = 1_700_000_000 * SECOND;

/// TTL every fixture command carries (IN-0037 `expires_at`).
const TTL: i64 = 30 * SECOND;

/// The revision every fixture command was built against.
const REVISION: u64 = 7;

fn actor() -> ActorId {
    ActorId::new("owner").expect("actor")
}

fn target() -> EntityRef {
    EntityRef::new(
        EntityKind::Position,
        EntityId::new("KR-005930-lot-1").expect("entity id"),
    )
    .expect("target")
}

fn command_with(id: &str, kind: HumanCommandKind, revision: u64) -> HumanCommand {
    HumanCommand::new(
        CommandId::new(id).expect("command id"),
        actor(),
        kind,
        target(),
        revision,
        ISSUED_AT,
        ISSUED_AT + TTL,
        HumanPayload::empty(),
    )
    .expect("command")
}

fn reduce_command() -> HumanCommand {
    command_with(
        "cmd-1",
        HumanCommandKind::RiskReducing(RiskReducing::Reduce),
        REVISION,
    )
}

fn add_command() -> HumanCommand {
    command_with(
        "cmd-2",
        HumanCommandKind::RiskIncreasing(RiskIncreasing::Add),
        REVISION,
    )
}

fn auth_for(actor: &ActorId) -> ActorAuth {
    ActorAuth::new(
        actor.clone(),
        AuthMethod::WindowsSid,
        "S-1-5-21-0-0-0-1001",
        ISSUED_AT,
    )
    .expect("actor auth")
}

/// §4 evidence with the five axes individually switchable.
///
/// Order: state refresh, expected revision, confirm, actor auth, approval.
fn evidence(axes: [bool; 5], revision: u64) -> RiskApproval {
    let mut approval = RiskApproval::none();
    if axes[0] {
        approval =
            approval.with_state_refresh(StateRefresh::new(revision, ISSUED_AT).expect("refresh"));
    }
    if axes[1] {
        approval = approval.with_expected_revision(revision);
    }
    if axes[2] {
        approval =
            approval.with_confirm(ExplicitConfirm::new(actor(), ISSUED_AT).expect("confirm"));
    }
    if axes[3] {
        approval = approval.with_actor_auth(auth_for(&actor()));
    }
    if axes[4] {
        approval = approval.with_approval(
            ApprovalEvent::new(
                ApprovalId::new("appr-1").expect("approval id"),
                actor(),
                ISSUED_AT,
            )
            .expect("approval"),
        );
    }
    approval
}

fn full_evidence() -> RiskApproval {
    evidence([true; 5], REVISION)
}

// ── §3 intake order ──────────────────────────────────────────────────────────

#[test]
fn intake_accepts_a_live_command_in_received() {
    let mut ledger = CommandLedger::new();
    let verdict = ledger
        .intake(reduce_command(), ISSUED_AT + SECOND, REVISION)
        .expect("intake");

    assert!(verdict.is_first());
    assert_eq!(verdict.state(), HumanCommandState::Received);
    assert_eq!(ledger.entries().len(), 1);
    let record = ledger
        .record(&CommandId::new("cmd-1").expect("id"))
        .expect("record");
    assert_eq!(record.state(), HumanCommandState::Received);
    assert_eq!(record.rejection(), None);
    assert_eq!(record.applied_at_ns(), None);
}

#[test]
fn intake_rejects_an_expired_command() {
    let mut ledger = CommandLedger::new();
    let verdict = ledger
        .intake(reduce_command(), ISSUED_AT + TTL + 1, REVISION)
        .expect("intake");

    assert_eq!(verdict.state(), HumanCommandState::Rejected);
    assert_eq!(
        verdict.outcome().rejection().map(Rejection::reason),
        Some(RejectReason::Expired)
    );
    // The refusal is durable: `human_commands` keeps REJECTED rows.
    assert_eq!(ledger.entries().len(), 1);
}

#[test]
fn expiry_is_checked_before_revision() {
    // Both wrong. §3 runs expiry first, so the operator is told the command
    // timed out rather than being sent to re-read a screen that would not have
    // helped. The command is a REDUCE, so the order is load-bearing twice
    // over: IN-0037 waives the revision check for it, and a dead TTL refuses
    // it anyway.
    let mut ledger = CommandLedger::new();
    let verdict = ledger
        .intake(reduce_command(), ISSUED_AT + TTL + 1, REVISION + 99)
        .expect("intake");

    assert_eq!(
        verdict.outcome().rejection().map(Rejection::reason),
        Some(RejectReason::Expired)
    );
}

#[test]
fn intake_at_the_expiry_instant_is_still_live() {
    // §3 says `now > expires_at`, not `>=`.
    let mut ledger = CommandLedger::new();
    let verdict = ledger
        .intake(reduce_command(), ISSUED_AT + TTL, REVISION)
        .expect("intake");

    assert_eq!(verdict.state(), HumanCommandState::Received);
}

// ── idempotency ──────────────────────────────────────────────────────────────

#[test]
fn double_click_is_idempotent() {
    let mut ledger = CommandLedger::new();
    let first = ledger
        .intake(reduce_command(), ISSUED_AT + SECOND, REVISION)
        .expect("first intake");

    for attempt in 1..100 {
        let repeat = ledger
            .intake(reduce_command(), ISSUED_AT + SECOND + attempt, REVISION)
            .expect("resend");
        assert!(!repeat.is_first(), "resend {attempt} was treated as new");
        assert_eq!(repeat.outcome(), first.outcome());
    }

    assert_eq!(ledger.len(), 1);
    assert_eq!(ledger.entries().len(), 1, "a resend appended a row");
}

#[test]
fn a_resent_rejection_replays_the_same_rejection() {
    let mut ledger = CommandLedger::new();
    let first = ledger
        .intake(reduce_command(), ISSUED_AT + TTL + 1, REVISION)
        .expect("first intake");
    // A reconnect resends it inside the window it no longer has; the verdict
    // is the one already recorded, not a fresh evaluation.
    let repeat = ledger
        .intake(reduce_command(), ISSUED_AT + TTL + 2, REVISION)
        .expect("resend");

    assert_eq!(repeat.outcome(), first.outcome());
    assert!(!repeat.is_first());
    assert_eq!(ledger.entries().len(), 1);
}

#[test]
fn a_resend_after_dispatch_still_replays_the_intake_verdict() {
    let mut ledger = CommandLedger::new();
    let first = ledger
        .intake(reduce_command(), ISSUED_AT + SECOND, REVISION)
        .expect("intake");
    ledger
        .dispatch(
            &CommandId::new("cmd-1").expect("id"),
            &full_evidence(),
            ISSUED_AT + 2 * SECOND,
            REVISION,
        )
        .expect("dispatch");

    let repeat = ledger
        .intake(reduce_command(), ISSUED_AT + 3 * SECOND, REVISION)
        .expect("resend");

    assert_eq!(repeat.outcome(), first.outcome());
    assert_eq!(
        ledger
            .record(&CommandId::new("cmd-1").expect("id"))
            .map(|record| record.state()),
        Some(HumanCommandState::Dispatched),
        "the row moved on even though intake replays its own verdict"
    );
    assert_eq!(ledger.entries().len(), 2);
}

#[test]
fn one_id_cannot_carry_two_different_commands() {
    let mut ledger = CommandLedger::new();
    ledger
        .intake(reduce_command(), ISSUED_AT + SECOND, REVISION)
        .expect("intake");

    let impostor = command_with(
        "cmd-1",
        HumanCommandKind::RiskIncreasing(RiskIncreasing::Add),
        REVISION,
    );
    let error = ledger
        .intake(impostor, ISSUED_AT + SECOND, REVISION)
        .expect_err("conflict");

    assert!(matches!(
        error,
        SurfaceError::CommandConflict { ref command_id } if command_id == "cmd-1"
    ));
    assert_eq!(ledger.entries().len(), 1, "a conflict wrote to the book");
    assert_eq!(
        ledger
            .record(&CommandId::new("cmd-1").expect("id"))
            .map(|record| record.command().kind()),
        Some(HumanCommandKind::RiskReducing(RiskReducing::Reduce))
    );
}

// ── error atomicity ──────────────────────────────────────────────────────────

#[test]
fn a_command_from_the_future_leaves_the_book_untouched() {
    let mut ledger = CommandLedger::new();
    let error = ledger
        .intake(reduce_command(), ISSUED_AT - 1, REVISION)
        .expect_err("clock incident");

    assert!(matches!(error, SurfaceError::InvalidField { .. }));
    assert!(ledger.is_empty());
    assert_eq!(ledger.entries().len(), 0);
}

#[test]
fn a_non_positive_now_leaves_the_book_untouched() {
    let mut ledger = CommandLedger::new();
    assert!(ledger.intake(reduce_command(), 0, REVISION).is_err());
    assert!(ledger.is_empty());
    assert_eq!(ledger.entries().len(), 0);
}

#[test]
fn an_illegal_transition_leaves_the_book_untouched() {
    let mut ledger = CommandLedger::new();
    ledger
        .intake(reduce_command(), ISSUED_AT + SECOND, REVISION)
        .expect("intake");
    let id = CommandId::new("cmd-1").expect("id");

    let error = ledger
        .apply(&id, ISSUED_AT + 2 * SECOND)
        .expect_err("apply before dispatch");

    assert!(matches!(
        error,
        SurfaceError::IllegalTransition {
            from: HumanCommandState::Received,
            to: HumanCommandState::Applied,
        }
    ));
    assert_eq!(ledger.entries().len(), 1);
    assert_eq!(
        ledger.record(&id).map(|record| record.state()),
        Some(HumanCommandState::Received)
    );
}

// ── durable-before-action ────────────────────────────────────────────────────

#[test]
fn nothing_dispatches_without_a_received_row() {
    let mut ledger = CommandLedger::new();
    let id = CommandId::new("never-received").expect("id");

    let error = ledger
        .dispatch(&id, &full_evidence(), ISSUED_AT, REVISION)
        .expect_err("no row");
    assert!(matches!(error, SurfaceError::UnknownCommand(ref got) if got == "never-received"));

    let error = ledger.apply(&id, ISSUED_AT).expect_err("no row");
    assert!(matches!(error, SurfaceError::UnknownCommand(_)));

    let error = ledger
        .reject(
            &id,
            Rejection::new(RejectReason::StaleCommand, "gone").expect("rejection"),
            ISSUED_AT,
        )
        .expect_err("no row");
    assert!(matches!(error, SurfaceError::UnknownCommand(_)));
}

#[test]
fn a_rejected_intake_cannot_be_dispatched() {
    let mut ledger = CommandLedger::new();
    ledger
        .intake(reduce_command(), ISSUED_AT + TTL + 1, REVISION)
        .expect("intake");
    let id = CommandId::new("cmd-1").expect("id");

    let error = ledger
        .dispatch(&id, &full_evidence(), ISSUED_AT + TTL + 2, REVISION)
        .expect_err("terminal");

    assert!(matches!(
        error,
        SurfaceError::IllegalTransition {
            from: HumanCommandState::Rejected,
            to: HumanCommandState::Dispatched,
        }
    ));
}

#[test]
fn a_command_cannot_be_dispatched_twice() {
    let mut ledger = CommandLedger::new();
    ledger
        .intake(reduce_command(), ISSUED_AT + SECOND, REVISION)
        .expect("intake");
    let id = CommandId::new("cmd-1").expect("id");
    ledger
        .dispatch(&id, &full_evidence(), ISSUED_AT + 2 * SECOND, REVISION)
        .expect("dispatch");

    let error = ledger
        .dispatch(&id, &full_evidence(), ISSUED_AT + 3 * SECOND, REVISION)
        .expect_err("second dispatch");

    assert!(matches!(
        error,
        SurfaceError::IllegalTransition {
            from: HumanCommandState::Dispatched,
            to: HumanCommandState::Dispatched,
        }
    ));
    assert_eq!(ledger.entries().len(), 2);
}

#[test]
fn an_applied_command_is_terminal() {
    let mut ledger = CommandLedger::new();
    ledger
        .intake(reduce_command(), ISSUED_AT + SECOND, REVISION)
        .expect("intake");
    let id = CommandId::new("cmd-1").expect("id");
    ledger
        .dispatch(&id, &full_evidence(), ISSUED_AT + 2 * SECOND, REVISION)
        .expect("dispatch");
    ledger.apply(&id, ISSUED_AT + 3 * SECOND).expect("apply");

    assert_eq!(
        ledger.record(&id).and_then(|record| record.applied_at_ns()),
        Some(ISSUED_AT + 3 * SECOND)
    );
    assert!(ledger.apply(&id, ISSUED_AT + 4 * SECOND).is_err());
    assert!(
        ledger
            .reject(
                &id,
                Rejection::new(RejectReason::StaleCommand, "too late").expect("rejection"),
                ISSUED_AT + 4 * SECOND,
            )
            .is_err()
    );
    assert_eq!(ledger.entries().len(), 3);
}

#[test]
fn the_entry_log_records_every_transition_in_order() {
    let mut ledger = CommandLedger::new();
    ledger
        .intake(reduce_command(), ISSUED_AT + SECOND, REVISION)
        .expect("intake");
    let id = CommandId::new("cmd-1").expect("id");
    ledger
        .dispatch(&id, &full_evidence(), ISSUED_AT + 2 * SECOND, REVISION)
        .expect("dispatch");
    ledger.apply(&id, ISSUED_AT + 3 * SECOND).expect("apply");

    let states: Vec<(Option<HumanCommandState>, HumanCommandState)> = ledger
        .entries()
        .iter()
        .map(|entry| (entry.from, entry.to))
        .collect();
    assert_eq!(
        states,
        vec![
            (None, HumanCommandState::Received),
            (
                Some(HumanCommandState::Received),
                HumanCommandState::Dispatched
            ),
            (
                Some(HumanCommandState::Dispatched),
                HumanCommandState::Applied
            ),
        ]
    );
}

// ── §4 evidence ──────────────────────────────────────────────────────────────

#[test]
fn risk_increasing_needs_all_five_axes() {
    let kind = HumanCommandKind::RiskIncreasing(RiskIncreasing::Add);
    assert!(authorize(kind, &full_evidence()).is_ok());

    let expected = [
        (0, RejectReason::MissingStateRefresh),
        (1, RejectReason::MissingExpectedRevision),
        (2, RejectReason::MissingConfirm),
        (3, RejectReason::MissingActorAuth),
        (4, RejectReason::MissingApproval),
    ];
    for (axis, reason) in expected {
        let mut axes = [true; 5];
        axes[axis] = false;
        let rejection = authorize(kind, &evidence(axes, REVISION)).expect_err("missing axis");
        assert_eq!(rejection.reason(), reason, "axis {axis}");
        assert!(!rejection.detail().is_empty());
    }
}

#[test]
fn every_risk_increasing_command_needs_the_same_five() {
    for kind in [
        RiskIncreasing::Add,
        RiskIncreasing::NewEntry,
        RiskIncreasing::KillRelease,
        RiskIncreasing::ResumeNewRisk,
        RiskIncreasing::LiveEnable,
    ] {
        let kind = HumanCommandKind::RiskIncreasing(kind);
        assert_eq!(kind.risk_class(), RiskClass::Increasing);
        assert!(authorize(kind, &evidence([true, true, true, true, false], REVISION)).is_err());
        assert!(authorize(kind, &full_evidence()).is_ok());
    }
}

#[test]
fn risk_reducing_needs_an_authenticated_actor_and_nothing_else() {
    for kind in PROTECTION {
        let kind = HumanCommandKind::RiskReducing(kind);
        assert_eq!(kind.risk_class(), RiskClass::Reducing);

        let rejection = authorize(kind, &RiskApproval::none()).expect_err("no audit");
        assert_eq!(rejection.reason(), RejectReason::MissingActorAuth);

        // Nothing but the audit anchor: a kill must not wait on a
        // countersignature (`IMP-60` §4).
        let audit_only = evidence([false, false, false, true, false], REVISION);
        assert!(authorize(kind, &audit_only).is_ok());
    }
}

#[test]
fn neutral_commands_are_still_recorded_against_an_actor() {
    for kind in [NeutralCommand::Note, NeutralCommand::Acknowledge] {
        let kind = HumanCommandKind::Neutral(kind);
        assert_eq!(kind.risk_class(), RiskClass::Neutral);
        assert_eq!(
            authorize(kind, &RiskApproval::none())
                .expect_err("no actor")
                .reason(),
            RejectReason::MissingActorAuth
        );
        assert!(
            authorize(
                kind,
                &evidence([false, false, false, true, false], REVISION)
            )
            .is_ok()
        );
    }
}

#[test]
fn an_issued_by_string_is_not_authentication() {
    // The command claims `owner`; the authenticated session belongs to someone
    // else. Everything §4 asks for is present, and it is still refused.
    let mut ledger = CommandLedger::new();
    ledger
        .intake(add_command(), ISSUED_AT + SECOND, REVISION)
        .expect("intake");
    let id = CommandId::new("cmd-2").expect("id");

    let other = ActorId::new("someone-else").expect("actor");
    let evidence = full_evidence().with_actor_auth(auth_for(&other));
    let outcome = ledger
        .dispatch(&id, &evidence, ISSUED_AT + 2 * SECOND, REVISION)
        .expect("dispatch");

    assert_eq!(
        outcome.rejection().map(Rejection::reason),
        Some(RejectReason::ActorMismatch)
    );
    assert_eq!(
        ledger.record(&id).map(|record| record.state()),
        Some(HumanCommandState::Rejected)
    );
}

#[test]
fn the_refresh_must_be_of_the_revision_the_command_carries() {
    let mut ledger = CommandLedger::new();
    ledger
        .intake(add_command(), ISSUED_AT + SECOND, REVISION)
        .expect("intake");
    let id = CommandId::new("cmd-2").expect("id");

    let stale_refresh = full_evidence()
        .with_state_refresh(StateRefresh::new(REVISION - 1, ISSUED_AT).expect("refresh"));
    let outcome = ledger
        .dispatch(&id, &stale_refresh, ISSUED_AT + 2 * SECOND, REVISION)
        .expect("dispatch");

    assert_eq!(
        outcome.rejection().map(Rejection::reason),
        Some(RejectReason::StateRefreshRevisionMismatch)
    );
}

#[test]
fn the_approval_must_name_the_revision_the_command_carries() {
    let mut ledger = CommandLedger::new();
    ledger
        .intake(add_command(), ISSUED_AT + SECOND, REVISION)
        .expect("intake");
    let id = CommandId::new("cmd-2").expect("id");

    let wrong_revision = full_evidence().with_expected_revision(REVISION + 1);
    let outcome = ledger
        .dispatch(&id, &wrong_revision, ISSUED_AT + 2 * SECOND, REVISION)
        .expect("dispatch");

    assert_eq!(
        outcome.rejection().map(Rejection::reason),
        Some(RejectReason::ExpectedRevisionMismatch)
    );
}

#[test]
fn a_refused_dispatch_is_recorded_not_lost() {
    let mut ledger = CommandLedger::new();
    ledger
        .intake(add_command(), ISSUED_AT + SECOND, REVISION)
        .expect("intake");
    let id = CommandId::new("cmd-2").expect("id");

    let outcome = ledger
        .dispatch(&id, &RiskApproval::none(), ISSUED_AT + 2 * SECOND, REVISION)
        .expect("dispatch");

    assert!(matches!(outcome, CommandOutcome::Rejected(_)));
    let record = ledger.record(&id).expect("record");
    assert_eq!(record.state(), HumanCommandState::Rejected);
    assert_eq!(
        record.rejection().map(Rejection::reason),
        Some(RejectReason::MissingStateRefresh)
    );
    assert_eq!(ledger.entries().len(), 2);
    assert_eq!(
        record.intake().state(),
        HumanCommandState::Received,
        "the intake judgement is preserved beside the final state"
    );
}

#[test]
fn a_fully_evidenced_risk_increase_dispatches() {
    let mut ledger = CommandLedger::new();
    ledger
        .intake(add_command(), ISSUED_AT + SECOND, REVISION)
        .expect("intake");
    let id = CommandId::new("cmd-2").expect("id");

    let outcome = ledger
        .dispatch(&id, &full_evidence(), ISSUED_AT + 2 * SECOND, REVISION)
        .expect("dispatch");

    assert_eq!(
        outcome,
        CommandOutcome::Accepted(HumanCommandState::Dispatched)
    );
}

// ── construction and vocabulary ──────────────────────────────────────────────

#[test]
fn a_command_without_a_live_window_is_malformed() {
    let build = |expires_at_ns: i64| {
        HumanCommand::new(
            CommandId::new("cmd-x").expect("id"),
            actor(),
            HumanCommandKind::Neutral(NeutralCommand::Note),
            target(),
            REVISION,
            ISSUED_AT,
            expires_at_ns,
            HumanPayload::empty(),
        )
    };
    assert!(build(ISSUED_AT).is_err());
    assert!(build(ISSUED_AT - 1).is_err());
    assert!(build(0).is_err());
    assert!(build(ISSUED_AT + 1).is_ok());
}

#[test]
fn a_blank_actor_or_id_is_refused() {
    assert!(CommandId::new("   ").is_err());
    assert!(ActorId::new("").is_err());
    assert!(EntityId::new("\t").is_err());
}

#[test]
fn command_codes_are_stable() {
    let codes: Vec<&str> = HumanCommandKind::ALL.iter().map(|k| k.code()).collect();
    assert_eq!(
        codes,
        vec![
            "ADD",
            "NEW_ENTRY",
            "KILL_RELEASE",
            "RESUME_NEW_RISK",
            "LIVE_ENABLE",
            "KILL_SCOPE_RELEASE",
            "ORDER_CANCEL",
            "ORDER_MODIFY",
            "REDUCE",
            "EXIT",
            "KILL_ACTIVATE",
            "PAUSE_NEW_RISK",
            "REQUEST_RECONCILE",
            "DRAIN",
            "STOP",
            "KILL_SCOPE_ACTIVATE",
            "LIVE_DISABLE",
            "STOP_RAISE",
            "TP_LINE",
            "LOT_LINES",
            "NOTE",
            "ACKNOWLEDGE",
        ]
    );
    for kind in HumanCommandKind::ALL {
        assert_eq!(HumanCommandKind::from_code(kind.code()), Ok(kind));
    }
    assert!(matches!(
        HumanCommandKind::from_code("FLATTEN_EVERYTHING"),
        Err(SurfaceError::UnknownCode(_))
    ));
}

#[test]
fn a_blank_rejection_detail_is_refused() {
    assert!(Rejection::new(RejectReason::Expired, " ").is_err());
}

#[test]
fn a_command_round_trips_through_json() {
    let command = add_command();
    let json = serde_json::to_string(&command).expect("serialize");
    let back: HumanCommand = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(back, command);
    assert!(json.contains("\"kind\":\"ADD\""));
}

#[test]
fn a_json_command_with_a_dead_ttl_is_refused_at_the_boundary() {
    let command = add_command();
    let json = serde_json::to_string(&command).expect("serialize");
    let forged = json.replace(
        &format!("\"expires_at_ns\":{}", ISSUED_AT + TTL),
        &format!("\"expires_at_ns\":{ISSUED_AT}"),
    );
    assert!(serde_json::from_str::<HumanCommand>(&forged).is_err());
}

// ── the handoff re-checks §3 (IN-0037) ───────────────────────────────────────

/// When the fixtures hand a command to the runtime.
const DISPATCH_AT: i64 = ISSUED_AT + 2 * SECOND;

/// A ledger holding one `RECEIVED` risk-increasing command, plus its id.
fn received_add() -> (CommandLedger, CommandId) {
    let mut ledger = CommandLedger::new();
    ledger
        .intake(add_command(), ISSUED_AT + SECOND, REVISION)
        .expect("intake");
    (ledger, CommandId::new("cmd-2").expect("id"))
}

/// §4 evidence with every timestamp chosen and the confirming actor named.
///
/// Stamp order: state refresh, confirm, actor auth, approval.
fn evidence_stamped(stamps: [i64; 4], confirm_actor: &ActorId) -> RiskApproval {
    RiskApproval::none()
        .with_state_refresh(StateRefresh::new(REVISION, stamps[0]).expect("refresh"))
        .with_expected_revision(REVISION)
        .with_confirm(ExplicitConfirm::new(confirm_actor.clone(), stamps[1]).expect("confirm"))
        .with_actor_auth(
            ActorAuth::new(
                actor(),
                AuthMethod::WindowsSid,
                "S-1-5-21-0-0-0-1001",
                stamps[2],
            )
            .expect("actor auth"),
        )
        .with_approval(
            ApprovalEvent::new(
                ApprovalId::new("appr-1").expect("approval id"),
                actor(),
                stamps[3],
            )
            .expect("approval"),
        )
}

/// Whether the book ever moved this command into the runtime's hands.
fn ever_dispatched(ledger: &CommandLedger) -> bool {
    ledger
        .entries()
        .iter()
        .any(|entry| entry.to == HumanCommandState::Dispatched)
}

#[test]
fn a_command_that_expires_before_the_handoff_is_refused_at_the_handoff() {
    // Intake accepted it inside the window; the TTL then elapsed while the row
    // sat in RECEIVED. The handoff is the moment that matters.
    let (mut ledger, id) = received_add();

    let outcome = ledger
        .dispatch(&id, &full_evidence(), ISSUED_AT + TTL + 1, REVISION)
        .expect("dispatch");

    assert_eq!(
        outcome.rejection().map(Rejection::reason),
        Some(RejectReason::Expired)
    );
    assert_eq!(
        ledger.record(&id).map(|record| record.state()),
        Some(HumanCommandState::Rejected)
    );
    assert!(
        !ever_dispatched(&ledger),
        "an expired command reached the runtime"
    );
    assert_eq!(ledger.entries().len(), 2, "the refusal is a durable row");
}

#[test]
fn a_handoff_at_the_expiry_instant_is_still_live() {
    // `now > expires_at`, not `>=` — the same boundary intake uses.
    let (mut ledger, id) = received_add();

    let outcome = ledger
        .dispatch(&id, &full_evidence(), ISSUED_AT + TTL, REVISION)
        .expect("dispatch");

    assert_eq!(
        outcome,
        CommandOutcome::Accepted(HumanCommandState::Dispatched)
    );
}

#[test]
fn a_target_that_moves_between_intake_and_the_handoff_is_stale() {
    // A risk-increasing command (ADD). IN-0037: the revision the runtime would
    // act against is not the one the operator read, and re-interpreting the
    // command against the new state is exactly what is forbidden. The waiver
    // the protection commands get does not reach this class — see
    // `the_handoff_waives_a_stale_revision_for_every_protection_command`.
    let (mut ledger, id) = received_add();

    let outcome = ledger
        .dispatch(&id, &full_evidence(), DISPATCH_AT, REVISION + 1)
        .expect("dispatch");

    assert_eq!(
        outcome.rejection().map(Rejection::reason),
        Some(RejectReason::StaleCommand)
    );
    assert_eq!(
        ledger.record(&id).map(|record| record.state()),
        Some(HumanCommandState::Rejected)
    );
    assert!(
        !ever_dispatched(&ledger),
        "a stale command reached the runtime"
    );
}

#[test]
fn the_handoff_checks_expiry_before_revision() {
    // Same order as §3 intake, so the two copies of the check cannot disagree
    // about which refusal an operator is shown.
    let (mut ledger, id) = received_add();

    let outcome = ledger
        .dispatch(&id, &full_evidence(), ISSUED_AT + TTL + 1, REVISION + 99)
        .expect("dispatch");

    assert_eq!(
        outcome.rejection().map(Rejection::reason),
        Some(RejectReason::Expired)
    );
}

// ── §4 evidence belongs to this actor, at a time that has happened ───────────

#[test]
fn a_confirmation_from_somebody_else_does_not_authorise_the_command() {
    // Command and credential both say `owner`; the confirm click came from
    // another session. Dual control lives in approval_event.approver, not in
    // mixing one person's confirm into another's command.
    let (mut ledger, id) = received_add();
    let other = ActorId::new("different-actor").expect("actor");

    let outcome = ledger
        .dispatch(
            &id,
            &evidence_stamped([ISSUED_AT; 4], &other),
            DISPATCH_AT,
            REVISION,
        )
        .expect("dispatch");

    let rejection = outcome.rejection().expect("rejection");
    assert_eq!(rejection.reason(), RejectReason::ActorMismatch);
    assert!(
        rejection.detail().contains("explicit_confirm.actor"),
        "the refusal must name the axis: {}",
        rejection.detail()
    );
    assert_eq!(
        ledger.record(&id).map(|record| record.state()),
        Some(HumanCommandState::Rejected)
    );
    assert!(
        !ever_dispatched(&ledger),
        "a foreign confirm reached the runtime"
    );
}

#[test]
fn future_dated_evidence_never_authorises_a_dispatch() {
    // Every §4 timestamp stamped 100s ahead of a handoff at T0+2s: a clock
    // incident or a forged field, never an authorisation (IN-0014).
    let future = ISSUED_AT + 100 * SECOND;
    let (mut ledger, id) = received_add();
    let outcome = ledger
        .dispatch(
            &id,
            &evidence_stamped([future; 4], &actor()),
            DISPATCH_AT,
            REVISION,
        )
        .expect("dispatch");
    assert_eq!(
        outcome.rejection().map(Rejection::reason),
        Some(RejectReason::FutureEvidence)
    );
    assert!(!ever_dispatched(&ledger));

    // Each of the four axes is individually load-bearing.
    for axis in 0..4 {
        let mut stamps = [ISSUED_AT; 4];
        stamps[axis] = DISPATCH_AT + 1;
        let (mut ledger, id) = received_add();
        let outcome = ledger
            .dispatch(
                &id,
                &evidence_stamped(stamps, &actor()),
                DISPATCH_AT,
                REVISION,
            )
            .expect("dispatch");
        assert_eq!(
            outcome.rejection().map(Rejection::reason),
            Some(RejectReason::FutureEvidence),
            "axis {axis} one nanosecond ahead of the handoff was accepted"
        );
    }
}

#[test]
fn a_refresh_or_confirm_older_than_the_command_is_refused() {
    // The two axes that exist only for this command: a screen read before the
    // command was issued is not the refresh the operator acted on, and a click
    // that predates the command confirmed something else.
    for axis in 0..2 {
        let mut stamps = [ISSUED_AT; 4];
        stamps[axis] = ISSUED_AT - 1;
        let (mut ledger, id) = received_add();
        let outcome = ledger
            .dispatch(
                &id,
                &evidence_stamped(stamps, &actor()),
                DISPATCH_AT,
                REVISION,
            )
            .expect("dispatch");
        assert_eq!(
            outcome.rejection().map(Rejection::reason),
            Some(RejectReason::EvidencePrecedesCommand),
            "axis {axis} gathered before the command was accepted"
        );
        assert!(!ever_dispatched(&ledger));
    }
}

#[test]
fn evidence_inside_the_causal_window_dispatches() {
    // Refresh and confirm between issue and handoff. The session was
    // authenticated and the approval granted beforehand — the normal order,
    // and neither carries a lower bound §4 does not state.
    let (mut ledger, id) = received_add();
    let evidence = evidence_stamped(
        [
            ISSUED_AT + SECOND,
            DISPATCH_AT,
            ISSUED_AT - SECOND,
            ISSUED_AT - 10 * SECOND,
        ],
        &actor(),
    );

    let outcome = ledger
        .dispatch(&id, &evidence, DISPATCH_AT, REVISION)
        .expect("dispatch");

    assert_eq!(
        outcome,
        CommandOutcome::Accepted(HumanCommandState::Dispatched)
    );
}

// ── a stale revision is answered per class (IN-0037) ─────────────────────────

/// The commands IN-0037's fail-safe clause covers: *"보호/축소 명령은 stale
/// 상황에서도 가능한 범위에서 fail-safe 처리하되 결과를 명확히 기록한다"*.
const PROTECTION: [RiskReducing; 12] = [
    RiskReducing::Reduce,
    RiskReducing::Exit,
    RiskReducing::KillActivate,
    RiskReducing::PauseNewRisk,
    RiskReducing::RequestReconcile,
    RiskReducing::Drain,
    RiskReducing::Stop,
    RiskReducing::KillScopeActivate,
    RiskReducing::LiveDisable,
    RiskReducing::StopRaise,
    RiskReducing::TpLine,
    RiskReducing::LotLines,
];

/// The commands that add exposure or remove a brake — no waiver.
const INCREASING: [RiskIncreasing; 8] = [
    RiskIncreasing::Add,
    RiskIncreasing::NewEntry,
    RiskIncreasing::KillRelease,
    RiskIncreasing::ResumeNewRisk,
    RiskIncreasing::LiveEnable,
    RiskIncreasing::KillScopeRelease,
    RiskIncreasing::OrderCancel,
    RiskIncreasing::OrderModify,
];

/// The commands that move no risk — nothing to be fail-safe about.
const NEUTRAL: [NeutralCommand; 2] = [NeutralCommand::Note, NeutralCommand::Acknowledge];

/// The revision the target actually carries while the operator's screen still
/// shows `REVISION`.
const MOVED: u64 = REVISION + 1;

/// The audit anchor a risk-reducing command needs, and nothing else.
fn audit_only() -> RiskApproval {
    evidence([false, false, false, true, false], REVISION)
}

/// The id every fixture in this section uses.
fn stale_id() -> CommandId {
    CommandId::new("cmd-stale").expect("id")
}

/// A ledger holding one `RECEIVED` command of `kind`, taken in against the
/// revision it expected.
fn received(kind: HumanCommandKind) -> CommandLedger {
    let mut ledger = CommandLedger::new();
    ledger
        .intake(
            command_with("cmd-stale", kind, REVISION),
            ISSUED_AT + SECOND,
            REVISION,
        )
        .expect("intake");
    ledger
}

#[test]
fn the_waived_set_is_exactly_the_risk_reducing_class() {
    // The predicate the two revision checks read. Pinning it here means a new
    // command cannot join or leave the fail-safe set unnoticed.
    for kind in HumanCommandKind::ALL {
        assert_eq!(
            kind.fail_safe_when_stale(),
            kind.risk_class() == RiskClass::Reducing,
            "{kind} disagrees with its own risk class"
        );
    }
    assert!(HumanCommandKind::RiskReducing(RiskReducing::KillActivate).fail_safe_when_stale());
    assert!(!HumanCommandKind::RiskIncreasing(RiskIncreasing::KillRelease).fail_safe_when_stale());
}

#[test]
fn intake_waives_a_stale_revision_for_every_protection_command() {
    // The safety-critical direction: a harmless revision change between the
    // screen read and the click must not turn a brake into a refusal.
    for kind in PROTECTION {
        let kind = HumanCommandKind::RiskReducing(kind);
        let mut ledger = CommandLedger::new();
        let verdict = ledger
            .intake(
                command_with("cmd-stale", kind, REVISION),
                ISSUED_AT + SECOND,
                MOVED,
            )
            .expect("intake");

        assert_eq!(
            verdict.state(),
            HumanCommandState::Received,
            "{kind} was refused because the target had moved"
        );
        assert_eq!(verdict.outcome().rejection(), None, "{kind}");

        let stale = verdict
            .stale()
            .expect("the waiver must be recorded")
            .clone();
        assert_eq!(stale.stage(), StaleStage::Intake);
        assert_eq!(stale.expected_revision(), REVISION);
        assert_eq!(stale.current_revision(), MOVED);
        assert_eq!(stale.at_ns(), ISSUED_AT + SECOND);
        assert_eq!(
            verdict.outcome(),
            &CommandOutcome::AcceptedStale {
                state: HumanCommandState::Received,
                stale: stale.clone(),
            }
        );

        // The audit is on the row and on the append-only entry, not only in
        // the value handed back to the caller.
        let record = ledger.record(&stale_id()).expect("record");
        assert_eq!(record.stale_observed(), std::slice::from_ref(&stale));
        assert_eq!(ledger.entries()[0].stale.as_ref(), Some(&stale));
        assert_eq!(ledger.entries()[0].reason, None);
    }
}

#[test]
fn intake_refuses_a_stale_revision_for_every_risk_increasing_command() {
    // IN-0037's own sentence, unchanged for the class it was written about.
    for kind in INCREASING {
        let kind = HumanCommandKind::RiskIncreasing(kind);
        let mut ledger = CommandLedger::new();
        let verdict = ledger
            .intake(
                command_with("cmd-stale", kind, REVISION),
                ISSUED_AT + SECOND,
                MOVED,
            )
            .expect("intake");

        assert_eq!(
            verdict.outcome().rejection().map(Rejection::reason),
            Some(RejectReason::StaleCommand),
            "{kind} was waived through a revision it never saw"
        );
        assert_eq!(verdict.state(), HumanCommandState::Rejected);
        assert_eq!(verdict.stale(), None, "a refusal is not a waiver");
        assert!(
            ledger
                .record(&stale_id())
                .expect("record")
                .stale_observed()
                .is_empty()
        );
    }
}

#[test]
fn intake_refuses_a_stale_revision_for_a_neutral_command() {
    // A note or an acknowledgement protects nothing, so the fail-safe clause
    // does not reach it and the plain §3 refusal stands.
    for kind in NEUTRAL {
        let kind = HumanCommandKind::Neutral(kind);
        let mut ledger = CommandLedger::new();
        let verdict = ledger
            .intake(
                command_with("cmd-stale", kind, REVISION),
                ISSUED_AT + SECOND,
                MOVED,
            )
            .expect("intake");

        assert_eq!(
            verdict.outcome().rejection().map(Rejection::reason),
            Some(RejectReason::StaleCommand),
            "{kind}"
        );
        assert_eq!(verdict.stale(), None);
    }
}

#[test]
fn the_handoff_waives_a_stale_revision_for_every_protection_command() {
    // Same waiver at the second check: the target moved while the RECEIVED row
    // waited, and the brake still reaches the runtime.
    for kind in PROTECTION {
        let kind = HumanCommandKind::RiskReducing(kind);
        let mut ledger = received(kind);

        let outcome = ledger
            .dispatch(&stale_id(), &audit_only(), DISPATCH_AT, MOVED)
            .expect("dispatch");

        assert_eq!(
            outcome,
            CommandOutcome::AcceptedStale {
                state: HumanCommandState::Dispatched,
                stale: StaleObserved::new(StaleStage::Dispatch, REVISION, MOVED, DISPATCH_AT)
                    .expect("stale"),
            },
            "{kind} was blocked at the handoff by a revision that moved"
        );
        assert!(ever_dispatched(&ledger), "{kind} never reached the runtime");

        let record = ledger.record(&stale_id()).expect("record");
        assert_eq!(record.stale_observed().len(), 1, "{kind}");
        assert_eq!(
            record.stale_observed()[0].stage(),
            StaleStage::Dispatch,
            "intake saw the revision it expected; only the handoff waived one"
        );
        assert_eq!(ledger.entries()[0].stale, None);
        assert_eq!(ledger.entries()[1].stale.as_ref(), outcome.stale());
    }
}

#[test]
fn the_handoff_refuses_a_stale_revision_for_a_neutral_command() {
    let mut ledger = received(HumanCommandKind::Neutral(NeutralCommand::Acknowledge));

    let outcome = ledger
        .dispatch(&stale_id(), &audit_only(), DISPATCH_AT, MOVED)
        .expect("dispatch");

    assert_eq!(
        outcome.rejection().map(Rejection::reason),
        Some(RejectReason::StaleCommand)
    );
    assert!(!ever_dispatched(&ledger));
    assert_eq!(outcome.stale(), None);
}

#[test]
fn an_expired_protection_command_is_expired_even_when_it_is_also_stale() {
    // Order preserved at both checks. IN-0037 waives *stale* state; it names no
    // command that may still run after its own TTL closed, so the waiver never
    // rescues a dead window.
    let mut ledger = CommandLedger::new();
    let verdict = ledger
        .intake(
            command_with(
                "cmd-stale",
                HumanCommandKind::RiskReducing(RiskReducing::KillActivate),
                REVISION,
            ),
            ISSUED_AT + TTL + 1,
            MOVED,
        )
        .expect("intake");
    assert_eq!(
        verdict.outcome().rejection().map(Rejection::reason),
        Some(RejectReason::Expired)
    );
    assert_eq!(verdict.stale(), None);

    let mut ledger = received(HumanCommandKind::RiskReducing(RiskReducing::KillActivate));
    let outcome = ledger
        .dispatch(&stale_id(), &audit_only(), ISSUED_AT + TTL + 1, MOVED)
        .expect("dispatch");
    assert_eq!(
        outcome.rejection().map(Rejection::reason),
        Some(RejectReason::Expired)
    );
    assert!(!ever_dispatched(&ledger));
    assert!(
        ledger
            .record(&stale_id())
            .expect("record")
            .stale_observed()
            .is_empty(),
        "an expired command's revision was never compared, so nothing was waived"
    );
}

#[test]
fn a_waived_kill_still_needs_its_authenticated_actor() {
    // §4 is untouched by the waiver: the revision check is relaxed, the audit
    // anchor is not (`IMP-60` §4 "audit 필수"). And the waiver that was granted
    // on the way to the refusal is still recorded — both facts, not one.
    let mut ledger = received(HumanCommandKind::RiskReducing(RiskReducing::KillActivate));

    let outcome = ledger
        .dispatch(&stale_id(), &RiskApproval::none(), DISPATCH_AT, MOVED)
        .expect("dispatch");

    assert_eq!(
        outcome.rejection().map(Rejection::reason),
        Some(RejectReason::MissingActorAuth)
    );
    assert!(!ever_dispatched(&ledger));

    let record = ledger.record(&stale_id()).expect("record");
    assert_eq!(record.state(), HumanCommandState::Rejected);
    assert_eq!(record.stale_observed().len(), 1);
    assert_eq!(record.stale_observed()[0].stage(), StaleStage::Dispatch);
    assert_eq!(
        ledger.entries()[1].reason,
        Some(RejectReason::MissingActorAuth)
    );
    assert!(
        ledger.entries()[1].stale.is_some(),
        "the entry that refused the command hid the waiver it granted first"
    );
}

#[test]
fn a_double_clicked_stale_brake_replays_the_first_verdict() {
    // The target keeps moving under every resend. The answer is the one
    // already recorded — numbers included — and the book gains no second
    // waiver row.
    let kill = || {
        command_with(
            "cmd-stale",
            HumanCommandKind::RiskReducing(RiskReducing::KillActivate),
            REVISION,
        )
    };
    let mut ledger = CommandLedger::new();
    let first = ledger
        .intake(kill(), ISSUED_AT + SECOND, MOVED)
        .expect("first intake");

    for attempt in 1..10u64 {
        let repeat = ledger
            .intake(kill(), ISSUED_AT + SECOND + attempt as i64, MOVED + attempt)
            .expect("resend");
        assert!(!repeat.is_first(), "resend {attempt} was treated as new");
        assert_eq!(repeat.outcome(), first.outcome());
        assert_eq!(
            repeat.stale().map(StaleObserved::current_revision),
            Some(MOVED),
            "resend {attempt} re-evaluated the revision instead of replaying"
        );
    }

    assert_eq!(ledger.entries().len(), 1);
    assert_eq!(
        ledger
            .record(&stale_id())
            .expect("record")
            .stale_observed()
            .len(),
        1
    );
}

#[test]
fn a_twice_waived_command_keeps_both_waivers_through_apply() {
    // The target moved before the click and again before the handoff. The
    // command is carried out, and the finished APPLIED row still carries the
    // two revisions it ran against (IN-0037 "결과를 명확히 기록").
    let mut ledger = CommandLedger::new();
    ledger
        .intake(
            command_with(
                "cmd-stale",
                HumanCommandKind::RiskReducing(RiskReducing::Exit),
                REVISION,
            ),
            ISSUED_AT + SECOND,
            MOVED,
        )
        .expect("intake");
    ledger
        .dispatch(&stale_id(), &audit_only(), DISPATCH_AT, MOVED + 1)
        .expect("dispatch");
    ledger
        .apply(&stale_id(), ISSUED_AT + 3 * SECOND)
        .expect("apply");

    let record = ledger.record(&stale_id()).expect("record");
    assert_eq!(record.state(), HumanCommandState::Applied);
    assert_eq!(
        record.applied_at_ns(),
        Some(ISSUED_AT + 3 * SECOND),
        "the waiver did not cost the command its apply stamp"
    );
    let stages: Vec<StaleStage> = record
        .stale_observed()
        .iter()
        .map(StaleObserved::stage)
        .collect();
    assert_eq!(stages, vec![StaleStage::Intake, StaleStage::Dispatch]);
    assert_eq!(
        record.stale_observed()[1].current_revision(),
        MOVED + 1,
        "the second waiver recorded the revision intake saw"
    );
    assert_eq!(ledger.entries().len(), 3);
    assert_eq!(
        ledger.entries()[2].stale,
        None,
        "apply waives nothing of its own"
    );

    // The audit survives the wire: a row read back out of `human_commands`
    // still says the command ran on a revision nobody had looked at.
    let json = serde_json::to_string(record).expect("serialize");
    let back: CommandRecord = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(back.stale_observed(), record.stale_observed());
    assert_eq!(back.state(), HumanCommandState::Applied);
}

#[test]
fn a_waived_outcome_round_trips_through_json() {
    let outcome = CommandOutcome::AcceptedStale {
        state: HumanCommandState::Received,
        stale: StaleObserved::new(StaleStage::Intake, REVISION, MOVED, ISSUED_AT).expect("stale"),
    };
    let json = serde_json::to_string(&outcome).expect("serialize");
    assert!(json.contains("\"stage\":\"INTAKE\""), "{json}");

    let back: CommandOutcome = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(back, outcome);
}

#[test]
fn a_stale_row_that_waived_nothing_is_refused_at_the_boundary() {
    // A waiver record whose two revisions agree would put an exception in the
    // audit trail where none happened, and one stamped at the epoch is an
    // unset field wearing a timestamp.
    assert!(StaleObserved::new(StaleStage::Intake, REVISION, REVISION, ISSUED_AT).is_err());
    assert!(StaleObserved::new(StaleStage::Dispatch, REVISION, MOVED, 0).is_err());
    assert!(StaleObserved::new(StaleStage::Dispatch, REVISION, MOVED, ISSUED_AT).is_ok());

    let forged = format!(
        "{{\"stage\":\"DISPATCH\",\"expected_revision\":{REVISION},\
         \"current_revision\":{REVISION},\"at_ns\":{ISSUED_AT}}}"
    );
    assert!(serde_json::from_str::<StaleObserved>(&forged).is_err());
}

#[test]
fn stale_stage_codes_are_stable() {
    let codes: Vec<&str> = StaleStage::ALL.iter().map(|stage| stage.code()).collect();
    assert_eq!(codes, vec!["INTAKE", "DISPATCH"]);
    for stage in StaleStage::ALL {
        assert_eq!(StaleStage::from_code(stage.code()), Ok(stage));
    }
    assert!(matches!(
        StaleStage::from_code("APPLY"),
        Err(SurfaceError::UnknownCode(_))
    ));
}

#[test]
fn reject_reason_codes_are_stable() {
    // The class-aware stale handling added no reason: a waived command is not
    // refused, and a refused one still says STALE_COMMAND. RUNTIME_REFUSED is
    // the runtime's apply-time refusal of an otherwise valid command.
    let codes: Vec<&str> = RejectReason::ALL
        .iter()
        .map(|reason| reason.code())
        .collect();
    assert_eq!(
        codes,
        vec![
            "EXPIRED",
            "STALE_COMMAND",
            "MISSING_STATE_REFRESH",
            "STATE_REFRESH_REVISION_MISMATCH",
            "MISSING_EXPECTED_REVISION",
            "EXPECTED_REVISION_MISMATCH",
            "MISSING_CONFIRM",
            "MISSING_ACTOR_AUTH",
            "ACTOR_MISMATCH",
            "MISSING_APPROVAL",
            "FUTURE_EVIDENCE",
            "EVIDENCE_PRECEDES_COMMAND",
            "RUNTIME_REFUSED",
        ]
    );
    for reason in RejectReason::ALL {
        assert_eq!(RejectReason::from_code(reason.code()), Ok(reason));
    }
    assert!(matches!(
        RejectReason::from_code("BECAUSE_THE_UI_SAID_SO"),
        Err(SurfaceError::UnknownCode(_))
    ));
}
