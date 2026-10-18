//! Contract tests over the spec's own examples (`tests/fixtures/*.json`, each
//! entry carrying its `openapi.json` / `asyncapi.json` pointer): every success
//! example decodes into the model and re-encodes to the same JSON, every
//! error example maps to its code and fate, the request examples are what
//! the request builders write, and the realtime frames parse. Pure: no
//! feature, no socket.

use std::collections::HashMap;
use std::fmt::Debug;
use std::path::Path;

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use stock_broker_toss::auth::parse_issue_response;
use stock_broker_toss::endpoint::Operation;
use stock_broker_toss::error::{SubmitFate, TossError, codes, decode_result, error_from_response};
use stock_broker_toss::model::{
    Account, BuyingPowerResponse, Commission, ConditionalOrderCreateResponse,
    ConditionalOrderDetailResponse, ConditionalOrderResponse, ConditionalOrderType,
    ExchangeRateResponse, HoldingsOverview, MarketCountry, Order, OrderEventKind,
    OrderOperationResponse, OrderResponse, OrderStatus, OrderType, OrderbookResponse,
    PaginatedConditionalOrderResponse, PaginatedOrderResponse, PriceLimitResponse, PriceResponse,
    RateChangeType, SellableQuantityResponse, Side, TimeInForce, single_brokerage_account,
};
use stock_broker_toss::pacing::RateHeaders;
use stock_broker_toss::realtime::{
    Frame, PING, SERVER_SHUTDOWN, Subscription, declaration, parse_frame,
};
use stock_broker_toss::reconcile::{
    Match, MatchWindow, OrderAttempt, match_order, match_order_within, ordered_at_ns,
    resend_is_idempotent,
};
use stock_broker_toss::request::{
    CANCEL_BODY, ClientOrderId, ConditionLeg, ConditionalOrderCreateRequest,
    ConditionalOrderModifyRequest, ConditionalOrderSpec, NewOrder, OrderChange, OrderCreateRequest,
    OrderModifyRequest, OrderSize,
};
use stock_broker_toss::value::TossDecimal;

fn fixture(name: &str) -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(format!("{name}.json"));
    serde_json::from_slice(&std::fs::read(&path).expect("fixture")).expect("fixture json")
}

/// `(example name, pointer, body)` of every example of `status`.
fn examples(name: &str, status: &str) -> Vec<(String, String, Value)> {
    let doc = fixture(name);
    let entries = doc["responses"][status]
        .as_object()
        .unwrap_or_else(|| panic!("{name} has no {status}"));
    entries
        .iter()
        .map(|(key, entry)| {
            (
                key.clone(),
                entry["pointer"].as_str().expect("pointer").to_string(),
                entry["body"].clone(),
            )
        })
        .collect()
}

fn example(name: &str, status: &str, key: &str) -> Value {
    fixture(name)["responses"][status][key]["body"].clone()
}

fn d(raw: &str) -> TossDecimal {
    TossDecimal::parse(raw).expect(raw)
}

fn operation_of(doc: &Value) -> Operation {
    let id = doc["operation"].as_str().expect("operation");
    Operation::ALL
        .into_iter()
        .find(|op| op.operation_id() == id)
        .unwrap_or_else(|| panic!("{id} is not implemented"))
}

/// Decodes `{"result": …}` into `T`, re-encodes it and requires the very same
/// JSON back: no field dropped, no decimal digit changed, no null invented.
fn round_trip<T: DeserializeOwned + Serialize + PartialEq + Debug>(
    op: Operation,
    pointer: &str,
    body: &Value,
) -> T {
    let bytes = serde_json::to_vec(body).expect("bytes");
    let decoded: T = decode_result(op, &bytes).unwrap_or_else(|e| panic!("{pointer}: {e}"));
    let encoded = serde_json::to_value(&decoded).expect("encode");
    assert_eq!(&encoded, &body["result"], "{pointer}");
    let again: T = serde_json::from_value(encoded).expect("decode again");
    assert_eq!(again, decoded, "{pointer}");
    decoded
}

/// Every 200 example of `name`, round-tripped, by example name (the fixture
/// maps iterate in key order, so nothing here relies on position).
fn round_trip_all<T: DeserializeOwned + Serialize + PartialEq + Debug>(
    name: &str,
) -> HashMap<String, T> {
    let op = operation_of(&fixture(name));
    examples(name, "200")
        .iter()
        .map(|(key, pointer, body)| (key.clone(), round_trip::<T>(op, pointer, body)))
        .collect()
}

fn get<'a, T>(all: &'a HashMap<String, T>, key: &str) -> &'a T {
    all.get(key).unwrap_or_else(|| panic!("no example {key}"))
}

#[test]
fn every_success_example_decodes_and_re_encodes_unchanged() {
    let holdings: HashMap<String, HoldingsOverview> = round_trip_all("get_holdings");
    assert_eq!(holdings.len(), 5);
    let with = get(&holdings, "withHoldings");
    assert_eq!(with.items.len(), 2);
    assert_eq!(with.items[0].symbol, "005930");
    assert_eq!(
        with.items[1].market_value.amount_after_cost.to_string(),
        "1771.43"
    );
    assert_eq!(
        with.total_purchase_amount
            .usd
            .map(|v| v.to_string())
            .as_deref(),
        Some("1553")
    );
    assert!(get(&holdings, "emptyHoldings").items.is_empty());
    assert_eq!(get(&holdings, "filteredByUsSymbol").items[0].cost.tax, None);

    let power: HashMap<String, BuyingPowerResponse> = round_trip_all("get_buying_power");
    assert_eq!(get(&power, "usd").cash_buying_power.to_string(), "3500.5");
    let sellable: HashMap<String, SellableQuantityResponse> =
        round_trip_all("get_sellable_quantity");
    assert_eq!(get(&sellable, "us").sellable_quantity.to_string(), "5.5");
    let commissions: HashMap<String, Vec<Commission>> = round_trip_all("get_commissions");
    assert_eq!(
        get(&commissions, "standard")[0].commission_rate.to_string(),
        "0.00015"
    );
    assert_eq!(get(&commissions, "unlimited")[1].end_date, None);

    let pages: HashMap<String, PaginatedOrderResponse> = round_trip_all("get_orders");
    let pending = get(&pages, "pendingMixed");
    assert!(!pending.has_next && pending.next_cursor.is_none());
    assert_eq!(pending.orders[1].status, OrderStatus::PartialFilled);
    let completed = get(&pages, "completedWithNextPage");
    assert!(completed.has_next && completed.next_cursor.is_some());
    assert!(get(&pages, "empty").orders.is_empty());

    let orders: HashMap<String, Order> = round_trip_all("get_order");
    let rejected = get(&orders, "rejected");
    assert_eq!(rejected.status, OrderStatus::Rejected);
    assert_eq!(rejected.quantity.to_string(), "0.5");
    assert_eq!(rejected.price, None);
    assert_eq!(
        get(&orders, "krLimitFilled").execution.filled_at.as_deref(),
        Some("2026-03-28T09:31:15+09:00")
    );

    let created: HashMap<String, OrderResponse> = round_trip_all("create_order");
    let created = get(&created, "example");
    assert_eq!(created.client_order_id.as_deref(), Some("my-order-001"));
    let modified: HashMap<String, OrderOperationResponse> = round_trip_all("modify_order");
    let cancelled: HashMap<String, OrderOperationResponse> = round_trip_all("cancel_order");
    assert_ne!(
        get(&modified, "example").order_id,
        created.order_id,
        "a modify issues a new orderId"
    );
    assert_ne!(
        get(&cancelled, "example").order_id,
        created.order_id,
        "a cancel issues a new orderId"
    );

    let conditional: HashMap<String, ConditionalOrderCreateResponse> =
        round_trip_all("create_conditional_order");
    assert_eq!(
        get(&conditional, "example").conditional_order_id,
        "gaZIG-dYMWil8AAXyPmlRg"
    );
    let conditional_pages: HashMap<String, PaginatedConditionalOrderResponse> =
        round_trip_all("get_conditional_orders");
    let first = &get(&conditional_pages, "example").conditional_orders[0];
    assert_eq!(first.order_kind, ConditionalOrderType::Oco);
    assert_eq!(
        first
            .second
            .as_ref()
            .and_then(|leg| leg.order_price)
            .map(|p| p.to_string())
            .as_deref(),
        Some("294.5")
    );
    let detail: HashMap<String, ConditionalOrderDetailResponse> =
        round_trip_all("get_conditional_order");
    let detail = get(&detail, "example");
    assert_eq!(detail.market, MarketCountry::Kr);
    let reissued: HashMap<String, ConditionalOrderResponse> =
        round_trip_all("modify_conditional_order");
    assert_ne!(
        get(&reissued, "example").conditional_order_id,
        detail.conditional_order_id
    );

    let limits: HashMap<String, PriceLimitResponse> = round_trip_all("get_price_limit");
    assert_eq!(
        get(&limits, "usStock").upper_limit_price,
        None,
        "US: no price limit"
    );
    let rates: HashMap<String, ExchangeRateResponse> = round_trip_all("get_exchange_rate");
    let up = get(&rates, "usdToKrwUp");
    assert_eq!(
        (up.mid_rate.to_string().as_str(), up.rate_change_type),
        ("1375", RateChangeType::Up)
    );
    assert_eq!(get(&rates, "usdToKrwDown").basis_point.to_string(), "-19.6");
    let prices: HashMap<String, Vec<PriceResponse>> = round_trip_all("get_prices");
    assert_eq!(get(&prices, "usStock")[0].last_price.to_string(), "185.70");
    let books: HashMap<String, OrderbookResponse> = round_trip_all("get_orderbook");
    let kr_book = get(&books, "krStock");
    // The example lists asks high to low although the schema says low to high.
    assert_eq!(
        kr_book.best_ask().map(|e| e.price.to_string()).as_deref(),
        Some("72100")
    );
    assert_eq!(
        kr_book.best_bid().map(|e| e.price.to_string()).as_deref(),
        Some("72000")
    );
}

#[test]
fn accounts_decode_without_printing_the_number() {
    let op = Operation::GetAccounts;
    let body = example("get_accounts", "200", "brokerageAccount");
    let accounts: Vec<Account> =
        decode_result(op, &serde_json::to_vec(&body).expect("bytes")).expect("accounts");
    assert_eq!(accounts[0].account_seq, 1);
    assert!(!format!("{accounts:?}").contains("12345678901"));
    assert_eq!(single_brokerage_account(&accounts), Ok(1));
    let empty: Vec<Account> = decode_result(
        op,
        &serde_json::to_vec(&example("get_accounts", "200", "emptyAccounts")).expect("bytes"),
    )
    .expect("empty");
    assert!(single_brokerage_account(&empty).is_err());
}

fn rate_of(entry: &Value) -> RateHeaders {
    let headers: HashMap<String, String> = entry["headers"]
        .as_object()
        .map(|map| {
            map.iter()
                .map(|(k, v)| {
                    (
                        k.to_ascii_lowercase(),
                        v.as_str().unwrap_or_default().to_string(),
                    )
                })
                .collect()
        })
        .unwrap_or_default();
    RateHeaders::from_lookup(|name| headers.get(name).map(String::as_str))
}

const ALL_FIXTURES: [&str; 20] = [
    "issue_oauth2_token",
    "get_accounts",
    "get_holdings",
    "get_buying_power",
    "get_sellable_quantity",
    "get_commissions",
    "get_orders",
    "get_order",
    "create_order",
    "modify_order",
    "cancel_order",
    "create_conditional_order",
    "get_conditional_orders",
    "get_conditional_order",
    "cancel_conditional_order",
    "modify_conditional_order",
    "get_price_limit",
    "get_prices",
    "get_orderbook",
    "get_exchange_rate",
];

#[test]
fn every_error_example_maps_to_its_code() {
    let mut mapped = 0;
    for name in ALL_FIXTURES {
        let doc = fixture(name);
        let op = operation_of(&doc);
        for (status_text, entries) in doc["responses"].as_object().expect("responses") {
            let status: u16 = status_text.parse().expect("status");
            if (200..300).contains(&status) {
                continue;
            }
            for (key, entry) in entries.as_object().expect("entries") {
                let body = &entry["body"];
                if body.is_null() {
                    continue; // documented without an example body
                }
                let pointer = entry["pointer"].as_str().expect("pointer");
                let bytes = serde_json::to_vec(body).expect("bytes");
                if op == Operation::IssueOAuth2Token && status != 429 {
                    let error = parse_issue_response(status, &bytes, 0).expect_err(pointer);
                    assert_eq!(error.code(), body["error"].as_str(), "{pointer}");
                    mapped += 1;
                    continue;
                }
                let error = error_from_response(op, status, &rate_of(entry), Some("hdr"), &bytes);
                let code = body["error"]["code"].as_str().expect("code");
                assert_eq!(error.code(), Some(code), "{name} {status} {key}");
                assert_eq!(error.http_status(), Some(status), "{pointer}");
                if status == 429 {
                    match &error {
                        TossError::RateLimited {
                            retry_after_s,
                            limit,
                            remaining,
                            reset_s,
                            group,
                            ..
                        } => {
                            assert_eq!(
                                (*retry_after_s, *limit, *remaining, *reset_s),
                                (Some(1), Some(10), Some(0), Some(1)),
                                "{pointer}"
                            );
                            assert_eq!(*group, op.group());
                        }
                        other => panic!("{pointer}: {other:?}"),
                    }
                } else {
                    match &error {
                        TossError::Http { request_id, .. } => {
                            assert_eq!(request_id.as_deref(), body["error"]["requestId"].as_str());
                        }
                        other => panic!("{pointer}: {other:?}"),
                    }
                }
                // The message is masked: an eleven-digit account number never survives.
                assert!(!error.to_string().contains("12345678901"));
                mapped += 1;
            }
        }
    }
    assert!(mapped > 80, "{mapped} error examples");
}

#[test]
fn the_order_error_examples_carry_their_hints_and_fates() {
    let error = |name: &str, status: u16, key: &str| {
        let doc = fixture(name);
        let entry = &doc["responses"][status.to_string()][key];
        error_from_response(
            operation_of(&doc),
            status,
            &rate_of(entry),
            None,
            &serde_json::to_vec(&entry["body"]).expect("bytes"),
        )
    };
    let tick = error("create_order", 400, "invalidTickSize");
    let hint = tick.tick_hint().expect("tick hint");
    assert_eq!(hint.tick_size, d("100"));
    assert_eq!(hint.nearest_prices, vec![d("50100"), d("50200")]);
    assert_eq!(hint.field.as_deref(), Some("price"));
    assert_eq!(tick.submit_fate(), SubmitFate::Refused);
    let conditional_tick = error("create_conditional_order", 400, "invalidTickSize");
    assert_eq!(
        conditional_tick.tick_hint().expect("hint").field.as_deref(),
        Some("first.orderPrice")
    );

    let confirm = error("create_order", 400, "confirmHighValueRequired");
    assert!(confirm.is(400, codes::CONFIRM_HIGH_VALUE_REQUIRED));
    let limit = confirm.amount_limit().expect("limit");
    assert_eq!(
        (limit.amount, limit.currency.as_deref()),
        (d("100000000"), Some("KRW"))
    );

    let in_progress = error("create_order", 409, "requestInProgress");
    assert!(in_progress.is(409, codes::REQUEST_IN_PROGRESS));
    assert_eq!(in_progress.submit_fate(), SubmitFate::Unknown);
    let opposite = error("create_order", 409, "oppositePendingOrderExists");
    assert_eq!(opposite.submit_fate(), SubmitFate::Refused);
    let conflict = error("create_order", 422, "idempotencyKeyConflict");
    assert_eq!(conflict.submit_fate(), SubmitFate::Unknown);
    let poor = error("create_order", 422, "insufficientBuyingPower");
    assert!(poor.is(422, codes::INSUFFICIENT_BUYING_POWER));
    assert_eq!(poor.submit_fate(), SubmitFate::Refused);
    let closed = error("create_order", 422, "outsideOrderHours");
    assert_eq!(closed.retry_after_at(), Some("2026-01-02T09:00:00+09:00"));
    let cap = error("create_order", 422, "maxOrderAmountExceeded");
    assert_eq!(cap.amount_limit().expect("cap").amount, d("3000000000"));
    let maintenance = error("create_order", 500, "maintenance");
    assert_eq!(maintenance.retry_after_seconds(), Some(600));
    assert_eq!(maintenance.submit_fate(), SubmitFate::Unknown);
    let limited = error("create_order", 429, "example");
    assert_eq!(limited.retry_after_seconds(), Some(1));
    assert_eq!(limited.submit_fate(), SubmitFate::Refused);

    let processing = error("modify_order", 409, "alreadyProcessing");
    assert_eq!(processing.retry_after_seconds(), Some(1));
    assert_eq!(processing.submit_fate(), SubmitFate::Refused);
    let filled = error("cancel_order", 409, "alreadyFilled");
    assert!(filled.is(409, codes::ALREADY_FILLED));
    let us_quantity = error("modify_order", 400, "usModifyQuantityNotSupported");
    assert_eq!(us_quantity.data_field(), Some("quantity"));
    let revoked = error("get_orders", 401, "tokenRevoked");
    assert!(revoked.is_token_rejected());
}

fn key(raw: &str) -> ClientOrderId {
    ClientOrderId::new(raw).expect("key")
}

/// A [`NewOrder`] from a request example's fields.
fn new_order(market: MarketCountry, body: &Value, client_order_id: &str) -> NewOrder {
    let text = |k: &str| body[k].as_str().map(str::to_string);
    let size = match (text("quantity"), text("orderAmount")) {
        (Some(q), None) => OrderSize::Quantity(d(&q)),
        (None, Some(a)) => OrderSize::Amount(d(&a)),
        other => panic!("{other:?}"),
    };
    NewOrder {
        market,
        client_order_id: key(client_order_id),
        symbol: text("symbol").expect("symbol"),
        side: Side::from_code(&text("side").expect("side")),
        order_type: OrderType::from_code(&text("orderType").expect("orderType")),
        time_in_force: text("timeInForce").map(|t| TimeInForce::from_code(&t)),
        size,
        price: text("price").map(|p| d(&p)),
        confirm_high_value_order: body["confirmHighValueOrder"].as_bool(),
    }
}

fn request_example(name: &str, key: &str) -> Value {
    fixture(name)["requests"][key]["body"].clone()
}

#[test]
fn the_request_builders_write_the_spec_examples() {
    for (key, market) in [
        ("krLimitBuy", MarketCountry::Kr),
        ("usMarketBuyAmount", MarketCountry::Us),
        ("usMarketSellFractionalQuantity", MarketCountry::Us),
        ("usLocBuy", MarketCountry::Us),
    ] {
        let mut example = request_example("create_order", key);
        // This crate always sends a key (module doc of `request`).
        let client_order_id = example["clientOrderId"]
            .as_str()
            .unwrap_or("intent-0001")
            .to_string();
        let request = OrderCreateRequest::new(&new_order(market, &example, &client_order_id))
            .unwrap_or_else(|e| panic!("{key}: {e}"));
        example["clientOrderId"] = Value::String(client_order_id);
        assert_eq!(request.body_json(), example, "{key}");
    }

    for (key, market) in [
        ("krModify", MarketCountry::Kr),
        ("usModify", MarketCountry::Us),
    ] {
        let example = request_example("modify_order", key);
        let change = OrderChange {
            market,
            order_type: OrderType::from_code(example["orderType"].as_str().expect("type")),
            quantity: example["quantity"].as_str().map(d),
            price: example["price"].as_str().map(d),
            confirm_high_value_order: None,
        };
        assert_eq!(
            OrderModifyRequest::new(&change).expect(key).body_json(),
            example,
            "{key}"
        );
    }

    assert_eq!(
        serde_json::from_str::<Value>(CANCEL_BODY).expect("json"),
        request_example("cancel_order", "example")
    );
}

fn leg(value: &Value) -> ConditionLeg {
    ConditionLeg {
        order_side: Side::from_code(value["orderSide"].as_str().expect("side")),
        trigger_price: d(value["triggerPrice"].as_str().expect("trigger")),
        order_price: value["orderPrice"].as_str().map(d),
    }
}

fn spec_of(body: &Value) -> ConditionalOrderSpec {
    ConditionalOrderSpec {
        market: MarketCountry::Kr,
        kind: ConditionalOrderType::from_code(body["type"].as_str().expect("type")),
        quantity: d(body["quantity"].as_str().expect("quantity")),
        order_type: OrderType::from_code(body["orderType"].as_str().expect("orderType")),
        expire_date: body["expireDate"].as_str().expect("expireDate").to_string(),
        first: leg(&body["first"]),
        second: body.get("second").map(leg),
        confirm_high_value_order: None,
    }
}

#[test]
fn the_conditional_builders_write_the_spec_examples_and_refuse_its_fractional_won() {
    for key in ["single", "singleMarket", "oto"] {
        let example = request_example("create_conditional_order", key);
        let request = ConditionalOrderCreateRequest::new(
            example["symbol"].as_str().expect("symbol"),
            &ClientOrderId::new(example["clientOrderId"].as_str().expect("key")).expect("key"),
            &spec_of(&example),
        )
        .unwrap_or_else(|e| panic!("{key}: {e}"));
        assert_eq!(request.body_json(), example, "{key}");
    }
    // The spec's own OCO example sells 005930 (KR) at 294.5 — a fraction of a
    // won, which `ConditionRequest.orderPrice` forbids for KR ("정수 (원 단위)").
    // The builder keeps the documented rule and refuses it.
    let oco = request_example("create_conditional_order", "oco");
    let refused =
        ConditionalOrderCreateRequest::new("005930", &key("my-order-003"), &spec_of(&oco))
            .expect_err("fractional won");
    assert!(
        matches!(
            refused,
            TossError::InvalidRequest {
                field: "second.orderPrice",
                ..
            }
        ),
        "{refused:?}"
    );
    let modify = request_example("modify_conditional_order", "example");
    assert_eq!(
        ConditionalOrderModifyRequest::new(&spec_of(&modify))
            .expect("modify")
            .body_json(),
        modify
    );
}

#[test]
fn client_order_id_and_fraction_rules_hold_before_sending() {
    assert!(ClientOrderId::new(&"k".repeat(36)).is_ok());
    assert!(matches!(
        ClientOrderId::new(&"k".repeat(37)),
        Err(TossError::InvalidRequest {
            field: "clientOrderId",
            ..
        })
    ));
    assert!(ClientOrderId::new("intent:1").is_err());
    let example = request_example("create_order", "usMarketSellFractionalQuantity");
    let mut sell = new_order(MarketCountry::Us, &example, "intent-0002");
    assert!(OrderCreateRequest::new(&sell).is_ok());
    sell.side = Side::Buy;
    assert!(matches!(
        OrderCreateRequest::new(&sell),
        Err(TossError::InvalidRequest {
            field: "quantity",
            ..
        })
    ));
    let kr = new_order(MarketCountry::Kr, &example, "intent-0003");
    assert!(
        OrderCreateRequest::new(&kr).is_err(),
        "a KR symbol and a fraction"
    );
}

#[test]
fn the_realtime_examples_parse() {
    let doc = fixture("realtime");
    let frame = |key: &str| doc["frames"][key]["payload"].clone();
    match parse_frame(&frame("connection.subscriptionsAck").to_string()).expect("ack") {
        Frame::Subscriptions(ack) => {
            assert_eq!(ack.subscribed.len(), 4);
            assert!(ack.subscribed.contains(&"personal:order:3".to_string()));
            assert!(ack.rejected.is_empty());
            assert_eq!(ack.id.as_deref(), Some("req-1"));
        }
        other => panic!("{other:?}"),
    }
    match parse_frame(&frame("connection.subscriptionsAckPartialReject").to_string()).expect("ack")
    {
        Frame::Subscriptions(ack) => assert_eq!(ack.rejected[0].code, "stock-not-found"),
        other => panic!("{other:?}"),
    }
    match parse_frame(&frame("connection.errorFrame").to_string()).expect("error") {
        Frame::Error(error) => {
            assert_eq!(
                (error.code.as_str(), error.id.as_deref()),
                ("no-codes", Some("req-1"))
            );
        }
        other => panic!("{other:?}"),
    }
    match parse_frame(&frame("connection.serverShutdown").to_string()).expect("shutdown") {
        Frame::Error(error) => assert_eq!(error.code, SERVER_SHUTDOWN),
        other => panic!("{other:?}"),
    }
    assert_eq!(frame("connection.ping"), Value::String(PING.to_string()));
    assert_eq!(
        parse_frame(&frame("connection.pong").to_string()).expect("pong"),
        Frame::Pong
    );
    assert!(matches!(
        parse_frame(&frame("realtime-trade.tradeMessage").to_string()).expect("trade"),
        Frame::MarketData { ref topic, .. } if topic == "trade:us:AAPL"
    ));
    assert!(matches!(
        parse_frame(&frame("realtime-orderbook.orderbookMessage").to_string()).expect("book"),
        Frame::MarketData { .. }
    ));
    match parse_frame(&frame("realtime-order.orderMessage").to_string()).expect("order") {
        Frame::Order(event) => {
            assert_eq!(event.kind, OrderEventKind::Fill);
            assert_eq!(event.account_seq, 3);
            assert_eq!(event.order.status, OrderStatus::Filled);
            assert_eq!(event.order.execution.filled_quantity, d("10"));
            assert_eq!(
                event.order.execution.filled_at, None,
                "absent on the socket"
            );
            assert_eq!(event.order.ordered_at, "2026-06-23T09:30:00.000+09:00");
        }
        other => panic!("{other:?}"),
    }

    let declared = |subscriptions: &[Subscription], id: Option<&str>| {
        serde_json::from_str::<Value>(&declaration(subscriptions, id).expect("declaration"))
            .expect("json")
    };
    assert_eq!(
        declared(&[Subscription::PersonalOrder { account_seq: 3 }], None),
        doc["declarations"]["realtime-order.orderDeclare"]["payload"]
    );
    assert_eq!(
        declared(
            &[
                Subscription::Trade {
                    market: MarketCountry::Us,
                    symbols: vec!["AAPL".to_string(), "TSLA".to_string()],
                },
                Subscription::Trade {
                    market: MarketCountry::Kr,
                    symbols: vec!["005930".to_string()],
                },
            ],
            Some("req-1"),
        ),
        doc["declarations"]["realtime-trade.tradeDeclare"]["payload"]
    );
    assert_eq!(
        declared(
            &[Subscription::Orderbook {
                market: MarketCountry::Kr,
                symbols: vec!["005930".to_string(), "035420".to_string()],
            }],
            None,
        ),
        doc["declarations"]["realtime-orderbook.orderbookDeclare"]["payload"]
    );
}

const SEC: i64 = 1_000_000_000;

#[test]
fn the_ten_minute_window_and_the_matcher_over_the_order_examples() {
    let sent = ordered_at_ns("2026-03-29T09:30:00+09:00").expect("instant");
    assert!(resend_is_idempotent(sent, sent + 539 * SEC));
    assert!(
        !resend_is_idempotent(sent, sent + 540 * SEC),
        "9 minutes: the margin"
    );
    assert!(!resend_is_idempotent(sent, sent + 600 * SEC));

    // The krLimitBuy example's attempt against the getOrders examples.
    let example = request_example("create_order", "krLimitBuy");
    let request = OrderCreateRequest::new(&new_order(MarketCountry::Kr, &example, "my-order-001"))
        .expect("request");
    let open = example_orders("pendingMixed");
    let closed = example_orders("completedWithNextPage");

    let attempt = OrderAttempt::of_request(&request, sent, sent);
    match match_order(&attempt, &open) {
        Match::Unique(order) => {
            assert_eq!(
                order.order_id,
                "bAGzNvMOOTa5Uy0xVzYNbxDJ3Qpobwau4jDF3hyZZGWbpHm7wha8CFZc7aXVOWAl"
            );
        }
        other => panic!("{other:?}"),
    }
    // A day later nothing in the window: None — which is not "absent".
    let next_day = OrderAttempt::of_request(&request, sent + 86_400 * SEC, sent + 86_400 * SEC);
    assert_eq!(match_order(&next_day, &open), Match::None);
    // The closed example is the same order shape a day earlier.
    let day_before = OrderAttempt::of_request(&request, sent - 86_400 * SEC, sent - 86_400 * SEC);
    assert!(matches!(
        match_order(&day_before, &closed),
        Match::Unique(_)
    ));
    // A window that spans both days sees two candidates: an operator's.
    let mut both = open.clone();
    both.extend(closed);
    let wide = MatchWindow {
        before_ns: 2 * 86_400 * SEC,
        after_ns: 2 * 86_400 * SEC,
    };
    match match_order_within(&attempt, &both, wide) {
        Match::Ambiguous(found) => assert_eq!(found.len(), 2),
        other => panic!("{other:?}"),
    }
}

fn example_orders(key: &str) -> Vec<Order> {
    let body = example("get_orders", "200", key);
    let page: PaginatedOrderResponse = decode_result(
        Operation::GetOrders,
        &serde_json::to_vec(&body).expect("bytes"),
    )
    .expect("page");
    page.orders
}
