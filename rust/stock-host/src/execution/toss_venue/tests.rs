//! The venue's pure rules (`toss_venue`): decimals, identities, the spec's
//! request rules. The venue against execd's book is
//! `stock-host/tests/toss_venue.rs`.

use super::*;

#[test]
fn toss_decimals_restate_exactly_or_not_at_all() {
    let price = TossDec::new(7_150_000, 2); // 71500.00
    assert_eq!(price.units_at(0), Some(71_500));
    assert_eq!(price.to_fixed(0).map(|p| p.raw()), Some(71_500));
    assert_eq!(
        TossDec::new(150_255, 3).units_at(2),
        None,
        "15.0255 at 2 places"
    );
    assert_eq!(
        TossDec::new(150_255, 3).floor_fixed(2).map(|p| p.raw()),
        Some(15_025)
    );
    assert_eq!(TossDec::new(1_000, 3).normalized(), TossDec::new(1, 0));
    assert_eq!(TossDec::new(15_025, 2).to_text(), "150.25");
    assert_eq!(TossDec::new(5, 3).to_text(), "0.005");
    assert_eq!(TossDec::new(70_000, 0).to_text(), "70000");
    assert_eq!(TossDec::new(1_000, 2).to_text(), "10");
    assert_eq!(
        TossDec::of_fixed(Fixed::new(1_500, 2).unwrap()),
        TossDec::new(15, 0)
    );
}

#[test]
fn the_client_order_id_is_the_spec_shape_and_the_same_for_the_same_key() {
    let a = client_order_id("IDEM-KR-LIVE-1:W01:intent-0001");
    assert_eq!(a.len(), CLIENT_ORDER_ID_LEN);
    assert!(a.starts_with(CLIENT_ORDER_ID_PREFIX));
    assert!(
        a.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'),
        "{a}"
    );
    assert_eq!(a, client_order_id("IDEM-KR-LIVE-1:W01:intent-0001"));
    assert_ne!(a, client_order_id("IDEM-KR-LIVE-1:W01:intent-0002"));
}

#[test]
fn broker_and_fill_ids_round_trip() {
    let order = "0d5QIHjmtksbsmM-hBRAgP-ExI8iodGm9fAR5txelPfnMM8XQ_swoJdwL5RpGWMo";
    let named = broker_order_id(order);
    assert_eq!(toss_order_id(&named), Some(order));
    assert_eq!(toss_order_id("kis-paper:20261012:0000032341"), None);
    assert_eq!(toss_order_id("toss:"), None);
    assert_eq!(
        fill_id(order, Qty::new(10, 0).unwrap()),
        format!("toss:{order}:10")
    );
}

#[test]
fn the_spec_time_in_force_rules() {
    assert!(tif_rule(MarketId::Kr, TossOrderType::Limit, TossTif::Day).is_ok());
    assert!(tif_rule(MarketId::Us, TossOrderType::Market, TossTif::Day).is_ok());
    assert!(tif_rule(MarketId::Us, TossOrderType::Limit, TossTif::Cls).is_ok());
    assert!(tif_rule(MarketId::Us, TossOrderType::Market, TossTif::Cls).is_err());
    assert!(tif_rule(MarketId::Kr, TossOrderType::Limit, TossTif::Cls).is_err());
    assert!(tif_rule(MarketId::Kr, TossOrderType::Market, TossTif::Opg).is_ok());
    assert!(tif_rule(MarketId::Us, TossOrderType::Limit, TossTif::Opg).is_err());
    assert_eq!(toss_tif(TimeInForce::Day), Ok(TossTif::Day));
    assert!(toss_tif(TimeInForce::Ioc).is_err());
    assert!(toss_tif(TimeInForce::Fok).is_err());
    assert_eq!(toss_tif(TimeInForce::Opg), Ok(TossTif::Opg));
    assert_eq!(toss_tif(TimeInForce::Cls), Ok(TossTif::Cls));
}

#[test]
fn prices_off_the_spec_grid_are_refused_never_truncated() {
    let price = |raw: i64, scale: u8| Price::new(raw, scale).unwrap();
    assert!(price_expressible(MarketId::Kr, price(71_500, 0)));
    assert!(
        price_expressible(MarketId::Kr, price(7_150_000, 2)),
        "71500.00 is whole won"
    );
    assert!(!price_expressible(MarketId::Kr, price(7_150_050, 2)));
    assert!(price_expressible(MarketId::Us, price(15_025, 2)));
    assert!(
        !price_expressible(MarketId::Us, price(150_255, 3)),
        "three places from $1"
    );
    assert!(price_expressible(MarketId::Us, price(5_123, 4)), "$0.5123");
    assert!(
        !price_expressible(MarketId::Us, price(51_234, 5)),
        "five places under $1"
    );
    assert!(!price_expressible(MarketId::Us, price(0, 2)));
}

#[test]
fn the_create_body_states_every_field_and_no_account() {
    let order = TossNewOrder {
        client_order_id: client_order_id("k"),
        market: MarketId::Kr,
        symbol: "005930".to_string(),
        side: Side::Buy,
        order_type: TossOrderType::Limit,
        tif: TossTif::Day,
        quantity: Qty::new(10, 0).unwrap(),
        price: Some(Price::new(7_150_000, 2).unwrap()),
        confirm_high_value: None,
    };
    let body = order.body();
    assert!(
        body.get("confirmHighValueOrder").is_none(),
        "sent only when stated"
    );
    assert_eq!(body["symbol"], "005930");
    assert_eq!(body["side"], "BUY");
    assert_eq!(body["orderType"], "LIMIT");
    assert_eq!(body["timeInForce"], "DAY");
    assert_eq!(body["quantity"], "10");
    assert_eq!(body["price"], "71500", "normalized, never `71500.00`");
    assert_eq!(body["clientOrderId"], client_order_id("k"));
    let text = body.to_string();
    assert!(!text.contains("account"), "{text}");
    let market = TossNewOrder {
        order_type: TossOrderType::Market,
        price: None,
        ..order
    };
    assert!(market.body().get("price").is_none());
}

#[test]
fn an_unknown_order_status_is_never_claimed_working_or_not() {
    assert_eq!(TossOrderStatus::Pending.is_working(), Some(true));
    assert_eq!(TossOrderStatus::Canceled.is_working(), Some(false));
    assert_eq!(
        TossOrderStatus::Unknown("SOMETHING_NEW".into()).is_working(),
        None
    );
}

/// CRIT-2 (safety audit 2026-10-14): a refusal of an in-window re-ask is the
/// key's first result only when it is a business code Toss replays; a 401 on the
/// re-ask's own token, a 403, a 404, a 429 or a 5xx says nothing of the first
/// request.
#[test]
fn only_a_business_refusal_of_a_reask_is_the_first_result() {
    for status in [400, 409, 422] {
        assert!(first_result_refusal(status), "{status}");
    }
    for status in [401, 403, 404, 408, 429, 500, 502, 503, 0] {
        assert!(!first_result_refusal(status), "{status}");
    }
}

/// Safety audit LOW (b): a disabled venue's status states the ledger's ON as
/// read, not always `OFF`.
#[test]
fn a_disabled_venue_states_the_ledgers_on() {
    let disabled = LiveVenueStatus::disabled("KR-LIVE-1", "LIVE_CLIENT_ABSENT", "no client");
    assert_eq!(disabled.approval, "OFF");
    let on = disabled.clone().with_approval(&LiveApprovalRead::On {
        command_id: "CMD-ON".to_string(),
        actor: "owner".to_string(),
        approved_at_ns: 7,
    });
    assert_eq!(on.approval, "ON");
    assert_eq!(on.approval_code, None);
    assert_eq!(on.approval_command_id.as_deref(), Some("CMD-ON"));
    assert_eq!(on.approval_since_ns, Some(7));
    assert_eq!(on.state, LIVE_VENUE_DISABLED, "still disabled");
    let unreadable = disabled.with_approval(&LiveApprovalRead::Unreadable {
        reason: "locked".to_string(),
    });
    assert_eq!(unreadable.approval, "UNREADABLE");
    assert_eq!(
        unreadable.approval_code,
        Some(super::super::live_approval::LIVE_APPROVAL_UNREADABLE)
    );
    assert_eq!(unreadable.approval_command_id, None);
    // An ON for another declaration reads OFF, and says why.
    let changed = LiveVenueStatus::disabled("KR-LIVE-1", "LIVE_CLIENT_ABSENT", "no client")
        .with_approval(&LiveApprovalRead::Off {
            command_id: Some("CMD-ON".to_string()),
            revoked_at_ns: None,
            code: Some(crate::live_config::LIVE_APPROVAL_DECLARATION_CHANGED),
        });
    assert_eq!(changed.approval, "OFF");
    assert_eq!(
        changed.approval_code,
        Some(crate::live_config::LIVE_APPROVAL_DECLARATION_CHANGED)
    );
}
