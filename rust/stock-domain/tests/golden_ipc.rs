//! Golden 9 (S8A spec §3, §8-2.5, §9-1 numeric): Protobuf IPC round trip plus
//! the leaf conversions into validated domain types.
//! Whole-message validation lives in `golden_ipc_domain.rs`.

use prost::Message;
use stock_domain::error::DomainError;
use stock_domain::ipc::{self, OrderIntent, OrderKind, OrderingKey, Side};
use stock_domain::numeric::Fixed;
use stock_domain::time::Pit4;

fn wire_fixed(raw: i64, scale: u32) -> ipc::Fixed {
    ipc::Fixed {
        raw: Some(raw),
        scale: Some(scale),
    }
}

fn wire_pit(o: i64, a: i64, i: i64, d: i64) -> ipc::Pit4 {
    ipc::Pit4 {
        occurred_at_ns: Some(o),
        available_at_ns: Some(a),
        ingested_at_ns: Some(i),
        decision_at_ns: Some(d),
    }
}

fn intent() -> OrderIntent {
    OrderIntent {
        intent_id: "INT-0001".to_string(),
        idempotency_key: "KR-CASH:005930:INT-0001".to_string(),
        account_id: "KR-CASH".to_string(),
        market: "KR".to_string(),
        instrument_id: "KRX:005930".to_string(),
        side: Side::Buy as i32,
        kind: OrderKind::Limit as i32,
        qty: Some(wire_fixed(12, 0)),
        limit_price: Some(wire_fixed(71_500, 0)),
        scenario_id: "SCN-77".to_string(),
        scenario_revision: 3,
        strategy_package_id: "S04_SWING_BREAKOUT@1.0.0".to_string(),
        package_hash: "0".repeat(64),
        entry_decision_id: "ENT-9".to_string(),
        execution_mode: "SHADOW".to_string(),
        pit: Some(wire_pit(10, 20, 30, 40)),
        ordering: Some(OrderingKey {
            engine_delivery_seq: 42,
            priority_class: 1,
            source_seq: 7,
            stable_id: "INT-0001".to_string(),
        }),
    }
}

#[test]
fn order_intent_round_trips() {
    let original = intent();
    let mut buf = Vec::with_capacity(original.encoded_len());
    original.encode(&mut buf).expect("encode");
    let decoded = OrderIntent::decode(buf.as_slice()).expect("decode");
    assert_eq!(original, decoded);
    assert_eq!(decoded.side(), Side::Buy);
    assert_eq!(decoded.kind(), OrderKind::Limit);
    assert_eq!(decoded.ordering.expect("ordering").engine_delivery_seq, 42);
}

#[test]
fn absent_limit_price_stays_absent_and_is_not_zero() {
    let mut market_order = intent();
    market_order.kind = OrderKind::Market as i32;
    market_order.limit_price = None;

    let mut buf = Vec::new();
    market_order.encode(&mut buf).expect("encode");
    let decoded = OrderIntent::decode(buf.as_slice()).expect("decode");
    assert!(
        decoded.limit_price.is_none(),
        "a missing limit price must not decode as 0"
    );
}

/// A zero-valued tick is a real price; an omitted one is not. `optional` on the
/// wire keeps the two distinguishable after decode.
#[test]
fn an_omitted_tick_field_is_distinguishable_from_zero() {
    let explicit_zero = wire_fixed(0, 0);
    let mut buf = Vec::new();
    explicit_zero.encode(&mut buf).expect("encode");
    let decoded = ipc::Fixed::decode(buf.as_slice()).expect("decode");
    assert_eq!(decoded.raw, Some(0));

    let omitted = ipc::Fixed {
        raw: None,
        scale: None,
    };
    let mut buf = Vec::new();
    omitted.encode(&mut buf).expect("encode");
    assert_eq!(
        ipc::Fixed::decode(buf.as_slice()).expect("decode").raw,
        None
    );
}

#[test]
fn wire_fixed_converts_only_when_complete_and_in_range() {
    let good = Fixed::try_from(wire_fixed(71_500, 2)).expect("complete");
    assert_eq!(good.raw(), 71_500);
    assert_eq!(good.scale(), 2);

    assert!(matches!(
        Fixed::try_from(ipc::Fixed {
            raw: None,
            scale: Some(2)
        }),
        Err(DomainError::MissingField(_))
    ));
    assert!(matches!(
        Fixed::try_from(ipc::Fixed {
            raw: Some(1),
            scale: None
        }),
        Err(DomainError::MissingField(_))
    ));
    // The wire carries uint32; the domain contract is 0..=18 (numeric::MAX_SCALE).
    assert!(matches!(
        Fixed::try_from(wire_fixed(1, 19)),
        Err(DomainError::InvalidScale)
    ));
    assert!(matches!(
        Fixed::try_from(wire_fixed(1, 256)),
        Err(DomainError::InvalidScale)
    ));
    assert!(Fixed::try_from(wire_fixed(1, 18)).is_ok());
}

#[test]
fn wire_pit_goes_through_the_validating_constructor() {
    let good = Pit4::try_from(wire_pit(10, 20, 30, 40)).expect("ordered");
    assert_eq!(good.occurred_at_ns(), 10);

    assert!(matches!(
        Pit4::try_from(wire_pit(40, 20, 30, 40)),
        Err(DomainError::PitOrderViolation)
    ));
    assert!(matches!(
        Pit4::try_from(ipc::Pit4 {
            occurred_at_ns: Some(1),
            available_at_ns: Some(2),
            ingested_at_ns: Some(3),
            decision_at_ns: None,
        }),
        Err(DomainError::MissingField(_))
    ));
}
