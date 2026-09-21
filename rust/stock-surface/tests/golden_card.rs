//! Human read model goldens (`plan/impl/IMP-60-HUMAN-OPS.md` §5).
//!
//! The rule under test is one sentence: an axis the read model does not know
//! stays unknown. A missing axis is reported by
//! [`HumanCard::completeness`], a stale one keeps its value *and* its age, an
//! empty why-not list is a fact rather than an absence, and an empty
//! capability report is an absence rather than a clean bill of health.
//!
//! The last tests close the loop with `IMP-60` §3/IN-0037: the revision an
//! operator's command must echo comes from the card they were looking at. A
//! command built from a card of the previous revision is `STALE_COMMAND` — and
//! an *exit* built from that same superseded card is carried out anyway, with
//! the waiver recorded, because IN-0037 handles protection commands fail-safe
//! under stale state.

use std::collections::BTreeMap;

use stock_domain::execution::OrderState;
use stock_domain::human::HumanCommandState;
use stock_domain::numeric::Fixed;
use stock_domain::quality::Quality;
use stock_surface::card::{
    BrokerOrderStates, BrokerOrderView, CapabilityFreshness, CapabilityReport, CapitalDenial,
    CapitalDenials, CardAxis, CardField, DecisionReason, FeedSeq, HumanCard, HumanCardDraft,
    PackageRef, ProtectionCoverage, ReadModelStamp, ReleaseBundleId, ScenarioRef, StateSnapshot,
    WhyNot, WhyNotEntry,
};
use stock_surface::command::{
    ActorId, CommandId, CommandLedger, CommandOutcome, EntityId, EntityKind, EntityRef,
    HumanCommand, HumanCommandKind, HumanPayload, NeutralCommand, RejectReason, Rejection,
    RiskReducing, StaleStage,
};
use stock_surface::error::SurfaceError;

/// One second in nanoseconds.
const SECOND: i64 = 1_000_000_000;

/// When the fixture card is rendered.
const RENDERED_AT: i64 = 1_700_000_000 * SECOND;

/// Tolerance every fresh fixture axis is observed inside.
const TOLERANCE: i64 = 5 * SECOND;

/// Entity revision on the fixture card.
const REVISION: u64 = 7;

fn hex64(c: char) -> String {
    core::iter::repeat_n(c, 64).collect()
}

fn subject() -> EntityRef {
    EntityRef::new(
        EntityKind::Position,
        EntityId::new("KR-005930-lot-1").expect("entity id"),
    )
    .expect("subject")
}

/// A card where every axis is fresh.
fn draft() -> HumanCardDraft {
    let fresh = RENDERED_AT - SECOND;
    HumanCardDraft {
        subject: subject(),
        rendered_at_ns: RENDERED_AT,
        state: CardAxis::observe(
            StateSnapshot::new("OPEN", REVISION).expect("state"),
            fresh,
            RENDERED_AT,
            TOLERANCE,
        )
        .expect("state axis"),
        package: CardAxis::observe(
            PackageRef::new("pkg-W27", "3.1.0", hex64('a')).expect("package"),
            fresh,
            RENDERED_AT,
            TOLERANCE,
        )
        .expect("package axis"),
        scenario: CardAxis::observe(
            ScenarioRef::new("scn-1", 3).expect("scenario"),
            fresh,
            RENDERED_AT,
            TOLERANCE,
        )
        .expect("scenario axis"),
        decision_reason: CardAxis::observe(
            DecisionReason::new("ENTER_LIMIT_PULLBACK", None).expect("reason"),
            fresh,
            RENDERED_AT,
            TOLERANCE,
        )
        .expect("reason axis"),
        why_not: CardAxis::observe(WhyNot::new(Vec::new()), fresh, RENDERED_AT, TOLERANCE)
            .expect("why-not axis"),
        data_quality: CardAxis::observe(capability_report(), fresh, RENDERED_AT, TOLERANCE)
            .expect("data quality axis"),
        capital_denial: CardAxis::observe(
            CapitalDenials::new(Vec::new()),
            fresh,
            RENDERED_AT,
            TOLERANCE,
        )
        .expect("capital axis"),
        broker_order_state: CardAxis::observe(
            BrokerOrderStates::new(vec![
                BrokerOrderView::new("ord-1", OrderState::Partial).expect("order"),
            ]),
            fresh,
            RENDERED_AT,
            TOLERANCE,
        )
        .expect("broker axis"),
        protection_coverage: CardAxis::observe(
            ProtectionCoverage::new(qty(10), qty(10)).expect("coverage"),
            fresh,
            RENDERED_AT,
            TOLERANCE,
        )
        .expect("protection axis"),
        last_contiguous_feed_seq: CardAxis::observe(
            FeedSeq::new(9_001),
            fresh,
            RENDERED_AT,
            TOLERANCE,
        )
        .expect("feed axis"),
        last_update: CardAxis::observe(
            ReadModelStamp { revision: 42 },
            fresh,
            RENDERED_AT,
            TOLERANCE,
        )
        .expect("update axis"),
        release_bundle_id: ReleaseBundleId::new("bundle-2026-09-21").expect("bundle"),
    }
}

fn qty(units: i64) -> Fixed {
    Fixed::new(units, 0).expect("qty")
}

fn capability_report() -> CapabilityReport {
    let mut entries = BTreeMap::new();
    entries.insert(
        "kr_l1".to_string(),
        CapabilityFreshness::new(Quality::Healthy, Some(120 * 1_000_000)).expect("healthy"),
    );
    entries.insert(
        "us_options".to_string(),
        CapabilityFreshness::new(Quality::Unsupported, None).expect("unsupported"),
    );
    CapabilityReport::new(entries).expect("report")
}

// ── absence stays absence ────────────────────────────────────────────────────

#[test]
fn a_complete_card_reports_nothing_missing() {
    let card = HumanCard::new(draft()).expect("card");
    let completeness = card.completeness();
    assert!(completeness.is_complete());
    assert!(completeness.missing.is_empty());
    assert!(completeness.stale.is_empty());
    assert_eq!(card.expected_revision(), Some(REVISION));
    assert_eq!(card.last_update_age_ns(), Some(SECOND));
}

#[test]
fn a_missing_axis_is_named_not_defaulted() {
    let mut draft = draft();
    draft.scenario = CardAxis::missing(Quality::Missing).expect("missing");
    draft.capital_denial = CardAxis::missing(Quality::Conflicted).expect("conflicted");
    let card = HumanCard::new(draft).expect("card");

    let completeness = card.completeness();
    assert_eq!(
        completeness.missing,
        vec![CardField::Scenario, CardField::CapitalDenial]
    );
    assert!(completeness.stale.is_empty());
    assert!(!completeness.is_complete());

    // Nothing invented an empty scenario or a zero denial in its place.
    assert_eq!(card.scenario().value(), None);
    assert_eq!(card.capital_denial().value(), None);
    assert_eq!(
        card.capital_denial().absence().map(|a| a.quality()),
        Some(Quality::Conflicted)
    );
}

#[test]
fn a_missing_state_axis_yields_no_expected_revision() {
    let mut draft = draft();
    draft.state = CardAxis::missing(Quality::Missing).expect("missing");
    let card = HumanCard::new(draft).expect("card");

    // `0` would make every command look current; `None` makes the caller deal
    // with not knowing.
    assert_eq!(card.expected_revision(), None);
}

#[test]
fn a_present_quality_code_cannot_describe_an_absence() {
    for quality in [Quality::Healthy, Quality::Degraded, Quality::Stale] {
        assert!(
            CardAxis::<FeedSeq>::missing(quality).is_err(),
            "{quality} was accepted as an absence"
        );
    }
    for quality in [Quality::Missing, Quality::Unsupported, Quality::Conflicted] {
        assert!(CardAxis::<FeedSeq>::missing(quality).is_ok());
    }
}

// ── staleness keeps the value ────────────────────────────────────────────────

#[test]
fn an_observation_past_tolerance_is_stale_and_keeps_its_value() {
    let axis = CardAxis::observe(
        FeedSeq::new(9_001),
        RENDERED_AT - 30 * SECOND,
        RENDERED_AT,
        TOLERANCE,
    )
    .expect("axis");

    assert!(axis.is_stale());
    assert_eq!(axis.value(), Some(&FeedSeq::new(9_001)));
    assert_eq!(axis.age_ns(), Some(30 * SECOND));
    assert!(!axis.is_missing());
}

#[test]
fn the_tolerance_boundary_is_still_present() {
    let axis = CardAxis::observe(
        FeedSeq::new(1),
        RENDERED_AT - TOLERANCE,
        RENDERED_AT,
        TOLERANCE,
    )
    .expect("axis");
    assert!(!axis.is_stale());
    assert_eq!(axis.age_ns(), None);

    let axis = CardAxis::observe(
        FeedSeq::new(1),
        RENDERED_AT - TOLERANCE - 1,
        RENDERED_AT,
        TOLERANCE,
    )
    .expect("axis");
    assert!(axis.is_stale());
}

#[test]
fn a_stale_axis_is_reported_beside_the_missing_ones() {
    let mut draft = draft();
    draft.data_quality = CardAxis::observe(
        capability_report(),
        RENDERED_AT - 60 * SECOND,
        RENDERED_AT,
        TOLERANCE,
    )
    .expect("stale axis");
    let card = HumanCard::new(draft).expect("card");

    let completeness = card.completeness();
    assert_eq!(completeness.stale, vec![CardField::DataQuality]);
    assert!(completeness.missing.is_empty());
    assert!(!completeness.is_complete());
    assert!(card.data_quality().value().is_some());
}

#[test]
fn an_observation_from_the_future_is_a_clock_incident() {
    assert!(CardAxis::observe(FeedSeq::new(1), RENDERED_AT + 1, RENDERED_AT, TOLERANCE).is_err());
    assert!(CardAxis::observe(FeedSeq::new(1), 0, RENDERED_AT, TOLERANCE).is_err());
    assert!(CardAxis::observe(FeedSeq::new(1), RENDERED_AT, RENDERED_AT, -1).is_err());
}

#[test]
fn an_axis_observed_after_the_card_was_rendered_is_refused() {
    let mut draft = draft();
    draft.rendered_at_ns = RENDERED_AT - 10 * SECOND;
    assert!(matches!(
        HumanCard::new(draft),
        Err(SurfaceError::InvalidField { .. })
    ));
}

#[test]
fn a_stale_age_that_does_not_follow_from_its_timestamps_is_refused() {
    // Build a card whose stale axis was aged against a different render time.
    let mut draft = draft();
    draft.last_update = CardAxis::observe(
        ReadModelStamp { revision: 42 },
        RENDERED_AT - 60 * SECOND,
        RENDERED_AT + 5 * SECOND,
        TOLERANCE,
    )
    .expect("axis aged against another clock");

    assert!(matches!(
        HumanCard::new(draft),
        Err(SurfaceError::InvalidField { .. })
    ));
}

// ── empty is not absent ──────────────────────────────────────────────────────

#[test]
fn an_empty_why_not_list_is_a_fact() {
    let card = HumanCard::new(draft()).expect("card");
    let why_not = card.why_not().value().expect("present");
    assert!(why_not.is_empty());
    assert!(!card.why_not().is_missing());
    assert!(!card.completeness().missing.contains(&CardField::WhyNot));
}

#[test]
fn a_why_not_entry_needs_a_gate_and_a_reason() {
    assert!(WhyNotEntry::new("", "liquidity too low").is_err());
    assert!(WhyNotEntry::new("LIQUIDITY", " ").is_err());
    let entry = WhyNotEntry::new("LIQUIDITY", "adv below floor").expect("entry");
    assert_eq!(entry.gate(), "LIQUIDITY");
}

#[test]
fn an_empty_capability_report_is_an_absence_not_a_clean_bill() {
    assert!(CapabilityReport::new(BTreeMap::new()).is_err());
}

#[test]
fn a_delivered_capability_must_state_its_age() {
    assert!(CapabilityFreshness::new(Quality::Healthy, None).is_err());
    assert!(CapabilityFreshness::new(Quality::Stale, None).is_err());
    // ... and an undelivered one has no age to state.
    assert!(CapabilityFreshness::new(Quality::Missing, Some(5)).is_err());
    assert!(CapabilityFreshness::new(Quality::Missing, None).is_ok());
    assert!(CapabilityFreshness::new(Quality::Degraded, Some(-1)).is_err());
}

// ── payload invariants ───────────────────────────────────────────────────────

#[test]
fn protection_cannot_cover_more_than_is_held() {
    assert!(ProtectionCoverage::new(qty(11), qty(10)).is_err());
    assert!(ProtectionCoverage::new(qty(-1), qty(10)).is_err());
    assert!(
        ProtectionCoverage::new(
            Fixed::new(10, 0).expect("a"),
            Fixed::new(100, 1).expect("b")
        )
        .is_err(),
        "two scales are not comparable"
    );

    let partial = ProtectionCoverage::new(qty(4), qty(10)).expect("coverage");
    assert!(!partial.is_full());
    assert!(
        ProtectionCoverage::new(qty(10), qty(10))
            .expect("coverage")
            .is_full()
    );
}

#[test]
fn a_capital_denial_cannot_grant_more_than_was_asked() {
    let money = |raw: i64| Fixed::new(raw, 0).expect("money");
    assert!(CapitalDenial::new("HEAT_CAP", money(1_000), money(1_001)).is_err());
    assert!(CapitalDenial::new("HEAT_CAP", money(0), money(0)).is_err());
    assert!(CapitalDenial::new(" ", money(1_000), money(0)).is_err());
    let denial = CapitalDenial::new("HEAT_CAP", money(1_000), money(250)).expect("denial");
    assert_eq!(denial.granted(), money(250));
}

#[test]
fn a_package_hash_must_be_a_content_address() {
    assert!(PackageRef::new("pkg", "1.0.0", "not-a-hash").is_err());
    assert!(PackageRef::new("pkg", "1.0.0", hex64('A')).is_err());
    assert!(PackageRef::new("", "1.0.0", hex64('a')).is_err());
    assert!(PackageRef::new("pkg", " ", hex64('a')).is_err());
    assert!(PackageRef::new("pkg", "1.0.0", hex64('f')).is_ok());
}

#[test]
fn a_decision_reason_detail_is_absent_or_real() {
    assert!(DecisionReason::new("REASON", Some(" ".to_string())).is_err());
    assert!(DecisionReason::new(" ", None).is_err());
    assert_eq!(
        DecisionReason::new("REASON", None)
            .expect("reason")
            .detail(),
        None
    );
}

#[test]
fn a_broker_order_view_carries_the_authoritative_state() {
    assert!(BrokerOrderView::new(" ", OrderState::Ack).is_err());
    let view = BrokerOrderView::new("ord-9", OrderState::PendingCancel).expect("view");
    assert_eq!(view.state(), OrderState::PendingCancel);
}

// ── wire ─────────────────────────────────────────────────────────────────────

#[test]
fn a_card_round_trips_through_json() {
    let mut draft = draft();
    draft.scenario = CardAxis::missing(Quality::Missing).expect("missing");
    let card = HumanCard::new(draft).expect("card");

    let json = serde_json::to_string(&card).expect("serialize");
    let back: HumanCard = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(back, card);
    assert!(json.contains("\"MISSING\""));
    assert!(json.contains("\"PRESENT\""));
}

#[test]
fn a_json_card_whose_axis_postdates_its_render_is_refused() {
    let card = HumanCard::new(draft()).expect("card");
    let json = serde_json::to_string(&card).expect("serialize");
    let forged = json.replace(
        &format!("\"rendered_at_ns\":{RENDERED_AT}"),
        &format!("\"rendered_at_ns\":{}", RENDERED_AT - 10 * SECOND),
    );
    assert!(serde_json::from_str::<HumanCard>(&forged).is_err());
}

// ── card → command ───────────────────────────────────────────────────────────

#[test]
fn a_command_built_from_the_card_on_screen_is_current() {
    let card = HumanCard::new(draft()).expect("card");
    let revision = card.expected_revision().expect("revision");
    let command = HumanCommand::new(
        CommandId::new("cmd-from-card").expect("id"),
        ActorId::new("owner").expect("actor"),
        HumanCommandKind::Neutral(NeutralCommand::Acknowledge),
        card.subject().clone(),
        revision,
        RENDERED_AT,
        RENDERED_AT + 30 * SECOND,
        HumanPayload::empty(),
    )
    .expect("command");

    let mut ledger = CommandLedger::new();
    let verdict = ledger
        .intake(command, RENDERED_AT + SECOND, REVISION)
        .expect("intake");
    assert_eq!(verdict.state(), HumanCommandState::Received);
}

#[test]
fn an_exit_built_from_a_superseded_card_is_still_carried_out() {
    // Same superseded screen, a command that reduces risk. Refusing it because
    // the card aged is the failure IN-0037's fail-safe clause forbids, so the
    // command is received and the revision it actually ran against is recorded.
    let card = HumanCard::new(draft()).expect("card");
    let command = HumanCommand::new(
        CommandId::new("exit-from-stale-card").expect("id"),
        ActorId::new("owner").expect("actor"),
        HumanCommandKind::RiskReducing(RiskReducing::Exit),
        card.subject().clone(),
        card.expected_revision().expect("revision"),
        RENDERED_AT,
        RENDERED_AT + 30 * SECOND,
        HumanPayload::empty(),
    )
    .expect("command");

    let mut ledger = CommandLedger::new();
    let verdict = ledger
        .intake(command, RENDERED_AT + SECOND, REVISION + 1)
        .expect("intake");

    assert_eq!(verdict.state(), HumanCommandState::Received);
    let stale = verdict.stale().expect("the waiver must be recorded");
    assert_eq!(stale.stage(), StaleStage::Intake);
    assert_eq!(stale.expected_revision(), REVISION);
    assert_eq!(stale.current_revision(), REVISION + 1);
}

#[test]
fn a_command_built_from_a_superseded_card_is_stale() {
    // The operator's screen still shows revision 7; the entity has moved to 8.
    let card = HumanCard::new(draft()).expect("card");
    let command = HumanCommand::new(
        CommandId::new("cmd-from-stale-card").expect("id"),
        ActorId::new("owner").expect("actor"),
        HumanCommandKind::Neutral(NeutralCommand::Acknowledge),
        card.subject().clone(),
        card.expected_revision().expect("revision"),
        RENDERED_AT,
        RENDERED_AT + 30 * SECOND,
        HumanPayload::empty(),
    )
    .expect("command");

    let mut ledger = CommandLedger::new();
    let verdict = ledger
        .intake(command, RENDERED_AT + SECOND, REVISION + 1)
        .expect("intake");

    assert!(matches!(verdict.outcome(), CommandOutcome::Rejected(_)));
    assert_eq!(
        verdict.outcome().rejection().map(Rejection::reason),
        Some(RejectReason::StaleCommand)
    );
}
