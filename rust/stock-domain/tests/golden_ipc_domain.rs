//! Golden (S8A spec §9-1 IPC, IN-0012 P0-4): every cross-process message is
//! validated before it reaches an execution path.
//!
//! Protobuf proto3 cannot express "required", so a wire message can arrive with
//! empty strings, `UNSPECIFIED` enums, missing nested messages and non-positive
//! quantities. `ipc_domain` is the only sanctioned door in; the negative cases
//! below are the ones that would otherwise become an order.

use stock_domain::error::DomainError;
use stock_domain::exec_mode::ExecutionMode;
use stock_domain::execution::OrderState;
use stock_domain::ipc;
use stock_domain::ipc_domain::{
    FillEventV1, HeartbeatV1, HumanCommandV1, OrderIntentV1, PositionEventV1, StateTransitionV1,
};
use stock_domain::market::MarketId;
use stock_domain::sqlite::WriterId;
use stock_domain::time::OrderingKey;

const HASH: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

fn fixed(raw: i64, scale: u32) -> ipc::Fixed {
    ipc::Fixed {
        raw: Some(raw),
        scale: Some(scale),
    }
}

fn pit() -> ipc::Pit4 {
    ipc::Pit4 {
        occurred_at_ns: Some(10),
        available_at_ns: Some(20),
        ingested_at_ns: Some(30),
        decision_at_ns: Some(40),
    }
}

fn ordering() -> ipc::OrderingKey {
    ipc::OrderingKey {
        engine_delivery_seq: 42,
        priority_class: 1,
        source_seq: 7,
        stable_id: "INT-0001".to_string(),
    }
}

fn intent() -> ipc::OrderIntent {
    ipc::OrderIntent {
        intent_id: "INT-0001".to_string(),
        idempotency_key: "KR-CASH:005930:INT-0001".to_string(),
        account_id: "KR-CASH".to_string(),
        market: "KR".to_string(),
        instrument_id: "KRX:005930".to_string(),
        side: ipc::Side::Buy as i32,
        kind: ipc::OrderKind::Limit as i32,
        qty: Some(fixed(12, 0)),
        limit_price: Some(fixed(71_500, 0)),
        scenario_id: "SCN-77".to_string(),
        scenario_revision: 3,
        strategy_package_id: "S04_SWING_BREAKOUT@1.0.0".to_string(),
        package_hash: HASH.to_string(),
        entry_decision_id: "ENT-9".to_string(),
        execution_mode: "SHADOW".to_string(),
        pit: Some(pit()),
        ordering: Some(ordering()),
    }
}

fn fill() -> ipc::FillEvent {
    ipc::FillEvent {
        fill_id: "F-1".to_string(),
        order_id: "ORD-1".to_string(),
        intent_id: "INT-0001".to_string(),
        account_id: "KR-CASH".to_string(),
        instrument_id: "KRX:005930".to_string(),
        side: ipc::Side::Buy as i32,
        qty: Some(fixed(5, 0)),
        price: Some(fixed(71_500, 0)),
        fee: Some(fixed(12, 0)),
        order_state: "PARTIAL".to_string(),
        pit: Some(pit()),
        ordering: Some(ordering()),
    }
}

fn position() -> ipc::PositionEvent {
    ipc::PositionEvent {
        position_id: "POS-1".to_string(),
        account_id: "KR-CASH".to_string(),
        instrument_id: "KRX:005930".to_string(),
        qty: Some(fixed(12, 0)),
        avg_price: Some(fixed(71_500, 0)),
        management_owner_strategy: "S04_SWING_BREAKOUT".to_string(),
        originating_scenario_id: "SCN-77".to_string(),
        originating_scenario_revision: 3,
        pit: Some(pit()),
        ordering: Some(ordering()),
    }
}

fn human() -> ipc::HumanCommand {
    ipc::HumanCommand {
        command_id: "HC-1".to_string(),
        kind: "WATCH_ADD".to_string(),
        issued_by: "owner".to_string(),
        issued_at_ns: 100,
        payload_json: "{}".to_string(),
        ordering: Some(ordering()),
    }
}

fn heartbeat() -> ipc::Heartbeat {
    ipc::Heartbeat {
        writer: "STOCK_RUNTIME".to_string(),
        pid: 4242,
        sent_at_ns: 100,
        sequence: 9,
        execution_mode: "SHADOW".to_string(),
    }
}

fn transition() -> ipc::StateTransition {
    ipc::StateTransition {
        entity_kind: "ORDER".to_string(),
        entity_id: "ORD-1".to_string(),
        from_state: "SUBMITTED".to_string(),
        to_state: "ACK".to_string(),
        reason: "broker ack".to_string(),
        fingerprint: HASH.to_string(),
        pit: Some(pit()),
        ordering: Some(ordering()),
    }
}

// ------------------------------------------------------------------ positive

#[test]
fn a_well_formed_order_intent_converts_to_typed_fields() {
    let typed = OrderIntentV1::try_from(intent()).expect("valid");
    assert_eq!(typed.market, MarketId::Kr);
    assert_eq!(typed.execution_mode, ExecutionMode::Shadow);
    assert_eq!(typed.instrument_id.as_str(), "KRX:005930");
    assert_eq!(typed.qty.raw(), 12);
    assert_eq!(typed.limit_price.expect("limit").raw(), 71_500);
    assert_eq!(typed.pit.decision_at_ns(), 40);
    assert_eq!(typed.ordering.engine_delivery_seq, 42);
}

#[test]
fn a_market_order_has_no_limit_price() {
    let mut market = intent();
    market.kind = ipc::OrderKind::Market as i32;
    market.limit_price = None;
    let typed = OrderIntentV1::try_from(market).expect("valid");
    assert!(typed.limit_price.is_none());
}

#[test]
fn the_other_five_messages_convert() {
    let fill = FillEventV1::try_from(fill()).expect("valid");
    assert_eq!(fill.order_state, OrderState::Partial);
    assert_eq!(fill.fee.raw(), 12);

    let position = PositionEventV1::try_from(position()).expect("valid");
    assert_eq!(position.originating_scenario_revision, 3);

    let human = HumanCommandV1::try_from(human()).expect("valid");
    assert_eq!(human.kind, "WATCH_ADD");

    let heartbeat = HeartbeatV1::try_from(heartbeat()).expect("valid");
    assert_eq!(heartbeat.writer, WriterId::StockRuntime);
    assert_eq!(heartbeat.execution_mode, ExecutionMode::Shadow);

    let transition = StateTransitionV1::try_from(transition()).expect("valid");
    assert_eq!(transition.to_state, "ACK");
}

/// A flat position is a real event; a zero-quantity *order* is not.
#[test]
fn a_closed_position_may_report_zero_quantity() {
    let mut flat = position();
    flat.qty = Some(fixed(0, 0));
    assert!(PositionEventV1::try_from(flat).is_ok());
}

#[test]
fn ordering_key_converts_and_rejects_an_empty_stable_id() {
    let good = OrderingKey::try_from(ordering()).expect("valid");
    assert_eq!(good.stable_id, "INT-0001");

    let mut blank = ordering();
    blank.stable_id = String::new();
    assert!(matches!(
        OrderingKey::try_from(blank),
        Err(DomainError::InvalidField { .. })
    ));

    // priority_class is uint32 on the wire but u8 in the domain.
    let mut wide = ordering();
    wide.priority_class = 300;
    assert!(matches!(
        OrderingKey::try_from(wide),
        Err(DomainError::InvalidField { .. })
    ));
}

// ------------------------------------------------------------------ negative

#[test]
fn negative_1_empty_intent_id_is_refused() {
    let mut bad = intent();
    bad.intent_id = String::new();
    assert!(matches!(
        OrderIntentV1::try_from(bad),
        Err(DomainError::InvalidField { .. })
    ));
}

#[test]
fn negative_2_empty_idempotency_key_is_refused() {
    let mut bad = intent();
    bad.idempotency_key = "   ".to_string();
    assert!(OrderIntentV1::try_from(bad).is_err());
}

#[test]
fn negative_3_empty_account_id_is_refused() {
    let mut bad = intent();
    bad.account_id = String::new();
    assert!(OrderIntentV1::try_from(bad).is_err());
}

#[test]
fn negative_4_unknown_market_is_refused() {
    let mut bad = intent();
    bad.market = "JP".to_string();
    assert!(matches!(
        OrderIntentV1::try_from(bad),
        Err(DomainError::UnknownCode(_))
    ));
}

#[test]
fn negative_5_unknown_execution_mode_is_refused() {
    let mut bad = intent();
    bad.execution_mode = "YOLO".to_string();
    assert!(matches!(
        OrderIntentV1::try_from(bad),
        Err(DomainError::UnknownCode(_))
    ));
}

/// proto3 defaults every enum to 0, so `UNSPECIFIED` is what an *unset* field
/// looks like — it must never be read as BUY.
#[test]
fn negative_6_unspecified_side_is_refused() {
    let mut bad = intent();
    bad.side = ipc::Side::Unspecified as i32;
    assert!(OrderIntentV1::try_from(bad).is_err());

    let mut bad_fill = fill();
    bad_fill.side = ipc::Side::Unspecified as i32;
    assert!(FillEventV1::try_from(bad_fill).is_err());
}

#[test]
fn negative_7_unspecified_order_kind_is_refused() {
    let mut bad = intent();
    bad.kind = ipc::OrderKind::Unspecified as i32;
    assert!(OrderIntentV1::try_from(bad).is_err());
}

#[test]
fn negative_8_non_positive_order_quantity_is_refused() {
    for raw in [0, -1] {
        let mut bad = intent();
        bad.qty = Some(fixed(raw, 0));
        assert!(
            OrderIntentV1::try_from(bad).is_err(),
            "qty {raw} must be refused"
        );
    }
    let mut bad_fill = fill();
    bad_fill.qty = Some(fixed(0, 0));
    assert!(FillEventV1::try_from(bad_fill).is_err());
}

#[test]
fn negative_9_non_positive_limit_price_is_refused() {
    let mut bad = intent();
    bad.limit_price = Some(fixed(0, 0));
    assert!(OrderIntentV1::try_from(bad).is_err());

    let mut negative_fill_price = fill();
    negative_fill_price.price = Some(fixed(-1, 0));
    assert!(FillEventV1::try_from(negative_fill_price).is_err());
}

#[test]
fn negative_10_a_limit_order_without_a_price_is_refused() {
    let mut bad = intent();
    bad.limit_price = None;
    assert!(matches!(
        OrderIntentV1::try_from(bad),
        Err(DomainError::MissingField(_))
    ));

    // ... and a market order that carries one is equally wrong.
    let mut contradictory = intent();
    contradictory.kind = ipc::OrderKind::Market as i32;
    assert!(OrderIntentV1::try_from(contradictory).is_err());
}

#[test]
fn negative_11_malformed_package_hash_is_refused() {
    for hash in [
        "",
        "abc",
        &"A".repeat(64),
        &"g".repeat(64),
        &"0".repeat(63),
        &"0".repeat(65),
    ] {
        let mut bad = intent();
        bad.package_hash = hash.to_string();
        assert!(
            OrderIntentV1::try_from(bad).is_err(),
            "{hash:?} must be refused"
        );
    }
}

#[test]
fn negative_12_missing_pit_or_ordering_is_refused() {
    let mut no_pit = intent();
    no_pit.pit = None;
    assert!(matches!(
        OrderIntentV1::try_from(no_pit),
        Err(DomainError::MissingField(_))
    ));

    let mut no_ordering = intent();
    no_ordering.ordering = None;
    assert!(matches!(
        OrderIntentV1::try_from(no_ordering),
        Err(DomainError::MissingField(_))
    ));

    let mut look_ahead = intent();
    look_ahead.pit = Some(ipc::Pit4 {
        occurred_at_ns: Some(40),
        available_at_ns: Some(20),
        ingested_at_ns: Some(30),
        decision_at_ns: Some(40),
    });
    assert!(matches!(
        OrderIntentV1::try_from(look_ahead),
        Err(DomainError::PitOrderViolation)
    ));
}

#[test]
fn negative_13_unknown_order_state_on_a_fill_is_refused() {
    let mut bad = fill();
    bad.order_state = "ALMOST_FILLED".to_string();
    assert!(matches!(
        FillEventV1::try_from(bad),
        Err(DomainError::UnknownCode(_))
    ));
}

/// STRATEGY.md:195 records strengthen/weaken/invalidate as revision events, so
/// SCENARIO is a first-class transition domain alongside the four FSMs.
#[test]
fn all_seven_transition_domains_are_accepted() {
    let cases = [
        ("CANDIDATE", "OBSERVING", "SCENARIO_READY"),
        ("SCENARIO", "SCENARIO_STRENGTHENED", "SCENARIO_WEAKENED"),
        ("SCENARIO", "1", "2"),
        ("ENTRY", "ARMED", "TRIGGERED"),
        ("ORDER", "SUBMITTED", "ACK"),
        ("RECONCILE", "LAGGING", "MATCHED"),
        ("POSITION", "OPEN", "CLOSED"),
        ("CAPITAL", "PREPARED", "COMMITTED"),
    ];
    for (kind, from, to) in cases {
        let mut wire = transition();
        wire.entity_kind = kind.to_string();
        wire.from_state = from.to_string();
        wire.to_state = to.to_string();
        let typed = StateTransitionV1::try_from(wire)
            .unwrap_or_else(|err| panic!("{kind} {from}->{to} must convert: {err}"));
        assert_eq!(typed.entity_kind, kind);
    }

    // SCENARIO still refuses a state that is neither a revision event nor a number.
    let mut bogus = transition();
    bogus.entity_kind = "SCENARIO".to_string();
    bogus.from_state = "SCENARIO_UPDATED".to_string();
    bogus.to_state = "SCENARIO_WEAKENED".to_string();
    assert!(StateTransitionV1::try_from(bogus).is_err());
}

#[test]
fn negative_14_unknown_transition_states_are_refused() {
    let mut bad_entity = transition();
    bad_entity.entity_kind = "VIBES".to_string();
    assert!(StateTransitionV1::try_from(bad_entity).is_err());

    let mut bad_to = transition();
    bad_to.to_state = "ORDER_PENDING".to_string(); // an entry state, not an order state
    assert!(matches!(
        StateTransitionV1::try_from(bad_to),
        Err(DomainError::UnknownCode(_))
    ));

    let mut bad_fingerprint = transition();
    bad_fingerprint.fingerprint = "not-a-hash".to_string();
    assert!(StateTransitionV1::try_from(bad_fingerprint).is_err());

    // CAPITAL now has a vocabulary of its own (owner decision GPT-REPLY-8c-0002
    // Decision 2), so the retired generation-2 word no longer passes as "some
    // non-blank text" — a tape written with it would be unreadable by the enum
    // that is supposed to own it.
    let mut retired = transition();
    retired.entity_kind = "CAPITAL".to_string();
    retired.from_state = "RESERVED".to_string();
    retired.to_state = "CONSUMED".to_string();
    assert!(matches!(
        StateTransitionV1::try_from(retired),
        Err(DomainError::UnknownCode(_))
    ));

    // A reservation *class* is not a saga state: the two axes stay apart on the
    // tape as well as in storage.
    let mut wrong_axis = transition();
    wrong_axis.entity_kind = "CAPITAL".to_string();
    wrong_axis.from_state = "PREPARED".to_string();
    wrong_axis.to_state = "HARD_RESERVED".to_string();
    assert!(matches!(
        StateTransitionV1::try_from(wrong_axis),
        Err(DomainError::UnknownCode(_))
    ));

    // The order FSM's newest word is accepted on the same tape.
    let mut cancel_in_flight = transition();
    cancel_in_flight.entity_kind = "ORDER".to_string();
    cancel_in_flight.from_state = "ACK".to_string();
    cancel_in_flight.to_state = "PENDING_CANCEL".to_string();
    let typed = StateTransitionV1::try_from(cancel_in_flight).expect("PENDING_CANCEL converts");
    assert_eq!(typed.to_state, "PENDING_CANCEL");
}

#[test]
fn negative_15_bad_heartbeat_and_human_command_fields_are_refused() {
    let mut bad_writer = heartbeat();
    bad_writer.writer = "STOCK_WHATEVER".to_string();
    assert!(matches!(
        HeartbeatV1::try_from(bad_writer),
        Err(DomainError::UnknownCode(_))
    ));

    let mut zero_pid = heartbeat();
    zero_pid.pid = 0;
    assert!(HeartbeatV1::try_from(zero_pid).is_err());

    let mut no_issuer = human();
    no_issuer.issued_by = String::new();
    assert!(HumanCommandV1::try_from(no_issuer).is_err());

    let mut no_payload = human();
    no_payload.payload_json = String::new();
    assert!(HumanCommandV1::try_from(no_payload).is_err());

    let mut no_ordering = human();
    no_ordering.ordering = None;
    assert!(matches!(
        HumanCommandV1::try_from(no_ordering),
        Err(DomainError::MissingField(_))
    ));
}

#[test]
fn negative_16_out_of_contract_scale_on_the_wire_is_refused() {
    let mut bad = intent();
    bad.qty = Some(fixed(12, 19));
    assert!(matches!(
        OrderIntentV1::try_from(bad),
        Err(DomainError::InvalidScale)
    ));
}
