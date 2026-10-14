//! The write request bodies and their validation — built and checked here,
//! before anything is sent. This module sends nothing; the sender is
//! `crate::order` (feature `order-submit`).
//!
//! Every rule below is the spec's, refused locally so a request Toss would
//! refuse (or, worse, silently truncate) never leaves:
//!
//! | rule | source |
//! |---|---|
//! | `clientOrderId` 1–36 of `[A-Za-z0-9_-]` | `OrderCreateRequest…clientOrderId` `maxLength`/`pattern` |
//! | `quantity` a positive integer; a fraction (≤ 6 places) only on a US `MARKET` `SELL` | `…quantity` description, 400 `fractional-quantity-scale-exceeded` |
//! | `orderAmount` only on a US `MARKET` order | `OrderCreateAmountBased` |
//! | `price` required for `LIMIT`, forbidden for `MARKET` | `…price` description |
//! | KR price a whole number of won; US price ≤ 4 places under $1, ≤ 2 from $1 ("그 이하 자릿수는 절삭" — refused here instead of truncated there) | `…price` description |
//! | `CLS` only US + `LIMIT`; `OPG` only KR | `…timeInForce` description |
//! | modify: KR `quantity` required (positive integer), US `quantity` forbidden | `OrderModifyRequest` |
//! | conditional: `expireDate` `YYYY-MM-DD`; SINGLE one leg, OCO/OTO two legs and `LIMIT` only; OCO both `SELL` with `first` trigger above `second`; OTO `first` `BUY`, `second` `SELL` | `#/paths/~1api~1v1~1conditional-orders/post/description` |
//! | `confirmHighValueOrder` sent only when the caller passes it | `…confirmHighValueOrder` (who passes what: below) |
//!
//! `confirmHighValueOrder` — the spec: "1억원 이상의 주문 시 `true`가 아니면
//! `400 confirm-high-value-required`", with no side qualifier — is the
//! caller's to state; this crate never defaults it. The caller's rule is
//! `STAGE-BOUNDARIES.md` §9-3: a risk-reducing order (an exit, a protective
//! `SELL`) and a backup conditional always `true`, so an exit is never refused
//! for it; an automatic new-risk order `true`, the owner's declared per-order
//! cap being the acknowledgment of its size; a human new-risk order the
//! human command's own flag.
//!
//! Two local rules are stricter than the spec and say so: a `clientOrderId` is
//! **required** here (the spec makes it optional; without it there is no
//! idempotent re-request and no UNKNOWN recovery), and a conditional order's
//! quantity is a whole number (the spec documents no fractional conditional
//! order). An `orderAmount` is held to two places (USD cents) — `[U]`, the spec
//! states no scale for it.
//!
//! Quantities and prices are written normalized (`"10"`, never `"10.0"`), so
//! the same intent always produces the same body: a re-request inside the
//! idempotency window must not differ, or Toss answers
//! `422 idempotency-key-conflict`.

use serde_json::{Map, Value};

use crate::error::TossError;
use crate::model::{ConditionalOrderType, MarketCountry, OrderType, Side, TimeInForce};
use crate::value::TossDecimal;

/// The largest fractional-quantity scale (US market sell).
pub const MAX_FRACTIONAL_QUANTITY_SCALE: u8 = 6;

fn invalid(field: &'static str, reason: impl Into<String>) -> TossError {
    TossError::InvalidRequest {
        field,
        reason: reason.into(),
    }
}

/// A validated `clientOrderId`: the idempotency key (10 minutes,
/// [`crate::reconcile::IDEMPOTENCY_WINDOW`]).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ClientOrderId(String);

impl ClientOrderId {
    /// `maxLength`.
    pub const MAX_LEN: usize = 36;

    /// Checks `raw` against the spec: 1 to 36 of `[A-Za-z0-9_-]`.
    ///
    /// # Errors
    ///
    /// [`TossError::InvalidRequest`] (field `clientOrderId`).
    pub fn new(raw: &str) -> Result<ClientOrderId, TossError> {
        if raw.is_empty() {
            return Err(invalid("clientOrderId", "must not be empty"));
        }
        if raw.len() > ClientOrderId::MAX_LEN {
            return Err(invalid(
                "clientOrderId",
                format!(
                    "{} characters, at most {}",
                    raw.len(),
                    ClientOrderId::MAX_LEN
                ),
            ));
        }
        if !raw
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        {
            return Err(invalid("clientOrderId", "only A-Z, a-z, 0-9, '-' and '_'"));
        }
        Ok(ClientOrderId(raw.to_string()))
    }

    /// The key.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Checks a symbol: the spec's `^[A-Za-z0-9.\-]+$`; KR a KRX short code —
/// six of digits and upper-case letters, a digit first (`005930`, `0047N0`).
///
/// # Errors
///
/// [`TossError::InvalidRequest`] (field `symbol`).
pub fn validate_symbol(market: &MarketCountry, symbol: &str) -> Result<(), TossError> {
    if symbol.is_empty()
        || !symbol
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
    {
        return Err(invalid("symbol", "must match ^[A-Za-z0-9.\\-]+$"));
    }
    match market {
        MarketCountry::Kr => {
            let bytes = symbol.as_bytes();
            let ok = bytes.len() == 6
                && bytes[0].is_ascii_digit()
                && bytes
                    .iter()
                    .all(|b| b.is_ascii_digit() || b.is_ascii_uppercase());
            if ok {
                Ok(())
            } else {
                Err(invalid("symbol", "a KR symbol is a six-character KRX code"))
            }
        }
        MarketCountry::Us => Ok(()),
        MarketCountry::Unknown(_) => Err(invalid("market", "market must be KR or US")),
    }
}

/// Checks an order (or trigger) price of `market`: positive; KR a whole
/// number of won; US at most four places under $1 and two from $1.
///
/// # Errors
///
/// [`TossError::InvalidRequest`] (field `field`).
pub fn validate_price(
    market: &MarketCountry,
    price: &TossDecimal,
    field: &'static str,
) -> Result<(), TossError> {
    if !price.is_positive() {
        return Err(invalid(field, "must be positive"));
    }
    match market {
        MarketCountry::Kr if !price.is_integer() => {
            Err(invalid(field, "a KR price is a whole number of won"))
        }
        MarketCountry::Kr => Ok(()),
        MarketCountry::Us => {
            let below_one = price.cmp_value(&TossDecimal::from_int(1)).is_lt();
            let max_places = if below_one { 4 } else { 2 };
            if price.fraction_digits() > max_places {
                Err(invalid(
                    field,
                    format!(
                        "a US price {} $1 has at most {max_places} decimal places",
                        if below_one { "under" } else { "from" }
                    ),
                ))
            } else {
                Ok(())
            }
        }
        MarketCountry::Unknown(_) => Err(invalid("market", "market must be KR or US")),
    }
}

fn known_side(side: &Side, field: &'static str) -> Result<(), TossError> {
    if side.is_known() {
        Ok(())
    } else {
        Err(invalid(field, "must be BUY or SELL"))
    }
}

fn known_order_type(order_type: &OrderType) -> Result<(), TossError> {
    if order_type.is_known() {
        Ok(())
    } else {
        Err(invalid("orderType", "must be LIMIT or MARKET"))
    }
}

/// `price` against `orderType`: required for `LIMIT`, forbidden for `MARKET`.
fn limit_price(
    market: &MarketCountry,
    order_type: &OrderType,
    price: Option<&TossDecimal>,
    field: &'static str,
) -> Result<Option<TossDecimal>, TossError> {
    match (order_type, price) {
        (OrderType::Limit, Some(price)) => {
            validate_price(market, price, field)?;
            Ok(Some(price.normalized()))
        }
        (OrderType::Limit, None) => Err(invalid(field, "required for a LIMIT order")),
        (OrderType::Market, None) => Ok(None),
        (OrderType::Market, Some(_)) => Err(invalid(field, "must be absent for a MARKET order")),
        (OrderType::Unknown(_), _) => Err(invalid("orderType", "must be LIMIT or MARKET")),
    }
}

fn whole_quantity(quantity: &TossDecimal, field: &'static str) -> Result<TossDecimal, TossError> {
    if !quantity.is_positive() || !quantity.is_integer() {
        return Err(invalid(field, "must be a positive whole number"));
    }
    Ok(quantity.normalized())
}

fn put(map: &mut Map<String, Value>, key: &str, value: impl Into<Value>) {
    map.insert(key.to_string(), value.into());
}

fn put_decimal(map: &mut Map<String, Value>, key: &str, value: &TossDecimal) {
    put(map, key, value.to_string());
}

/// How much to order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OrderSize {
    /// `quantity` (shares).
    Quantity(TossDecimal),
    /// `orderAmount` (USD) — US `MARKET` only.
    Amount(TossDecimal),
}

/// A new order, as the caller states it (validated by
/// [`OrderCreateRequest::new`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewOrder {
    /// The symbol's market (the body has none; the rules depend on it).
    pub market: MarketCountry,
    /// The idempotency key — the intent's deterministic key.
    pub client_order_id: ClientOrderId,
    /// 종목 심볼.
    pub symbol: String,
    /// 주문 방향.
    pub side: Side,
    /// 호가 유형.
    pub order_type: OrderType,
    /// 주문 유효 조건; `None` sends none (Toss's default is `DAY`).
    pub time_in_force: Option<TimeInForce>,
    /// 수량 or 금액.
    pub size: OrderSize,
    /// 지정가 (`LIMIT` only).
    pub price: Option<TossDecimal>,
    /// `confirmHighValueOrder`, sent only when `Some` — the caller's
    /// statement by `STAGE-BOUNDARIES.md` §9-3 (module doc), never a default
    /// here.
    pub confirm_high_value_order: Option<bool>,
}

/// A validated `POST /api/v1/orders` body (`OrderCreateRequest`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OrderCreateRequest {
    market: MarketCountry,
    client_order_id: ClientOrderId,
    symbol: String,
    side: Side,
    order_type: OrderType,
    time_in_force: Option<TimeInForce>,
    size: OrderSize,
    price: Option<TossDecimal>,
    confirm_high_value_order: Option<bool>,
}

impl OrderCreateRequest {
    /// Validates `order` (module doc).
    ///
    /// # Errors
    ///
    /// [`TossError::InvalidRequest`] naming the first field that breaks a rule.
    pub fn new(order: &NewOrder) -> Result<OrderCreateRequest, TossError> {
        let market = &order.market;
        validate_symbol(market, &order.symbol)?;
        known_side(&order.side, "side")?;
        known_order_type(&order.order_type)?;
        let us_market = *market == MarketCountry::Us && order.order_type == OrderType::Market;
        let size = match &order.size {
            OrderSize::Quantity(quantity) => {
                if !quantity.is_positive() {
                    return Err(invalid("quantity", "must be positive"));
                }
                if !quantity.is_integer() {
                    if !(us_market && order.side == Side::Sell) {
                        return Err(invalid(
                            "quantity",
                            "a fractional quantity is allowed only on a US MARKET SELL (buy by orderAmount)",
                        ));
                    }
                    if quantity.fraction_digits() > MAX_FRACTIONAL_QUANTITY_SCALE {
                        return Err(invalid("quantity", "at most 6 decimal places"));
                    }
                }
                OrderSize::Quantity(quantity.normalized())
            }
            OrderSize::Amount(amount) => {
                if !us_market {
                    return Err(invalid("orderAmount", "an amount order is US MARKET only"));
                }
                if !amount.is_positive() {
                    return Err(invalid("orderAmount", "must be positive"));
                }
                if amount.fraction_digits() > 2 {
                    return Err(invalid(
                        "orderAmount",
                        "at most 2 decimal places (USD cents)",
                    ));
                }
                OrderSize::Amount(amount.normalized())
            }
        };
        let price = limit_price(market, &order.order_type, order.price.as_ref(), "price")?;
        match &order.time_in_force {
            None | Some(TimeInForce::Day) => {}
            Some(TimeInForce::Cls) => {
                if !(*market == MarketCountry::Us && order.order_type == OrderType::Limit) {
                    return Err(invalid("timeInForce", "CLS is US LIMIT only"));
                }
            }
            Some(TimeInForce::Opg) => {
                if *market != MarketCountry::Kr {
                    return Err(invalid("timeInForce", "OPG is KR only"));
                }
            }
            Some(TimeInForce::Unknown(_)) => {
                return Err(invalid("timeInForce", "must be DAY, CLS or OPG"));
            }
        }
        Ok(OrderCreateRequest {
            market: market.clone(),
            client_order_id: order.client_order_id.clone(),
            symbol: order.symbol.clone(),
            side: order.side.clone(),
            order_type: order.order_type.clone(),
            time_in_force: order.time_in_force.clone(),
            size,
            price,
            confirm_high_value_order: order.confirm_high_value_order,
        })
    }

    /// The JSON body.
    pub fn body_json(&self) -> Value {
        let mut map = Map::new();
        put(&mut map, "clientOrderId", self.client_order_id.as_str());
        put(&mut map, "symbol", self.symbol.as_str());
        put(&mut map, "side", self.side.as_str());
        put(&mut map, "orderType", self.order_type.as_str());
        if let Some(tif) = &self.time_in_force {
            put(&mut map, "timeInForce", tif.as_str());
        }
        match &self.size {
            OrderSize::Quantity(quantity) => put_decimal(&mut map, "quantity", quantity),
            OrderSize::Amount(amount) => put_decimal(&mut map, "orderAmount", amount),
        }
        if let Some(price) = &self.price {
            put_decimal(&mut map, "price", price);
        }
        if let Some(confirm) = self.confirm_high_value_order {
            put(&mut map, "confirmHighValueOrder", confirm);
        }
        Value::Object(map)
    }

    /// The JSON body as sent.
    pub fn body(&self) -> String {
        self.body_json().to_string()
    }

    /// The market the request was validated for.
    pub const fn market(&self) -> &MarketCountry {
        &self.market
    }

    /// The idempotency key.
    pub const fn client_order_id(&self) -> &ClientOrderId {
        &self.client_order_id
    }

    /// The symbol.
    pub fn symbol(&self) -> &str {
        &self.symbol
    }

    /// The side.
    pub const fn side(&self) -> &Side {
        &self.side
    }

    /// The order type.
    pub const fn order_type(&self) -> &OrderType {
        &self.order_type
    }

    /// The time in force Toss applies (`DAY` when none is sent).
    pub fn effective_time_in_force(&self) -> TimeInForce {
        self.time_in_force.clone().unwrap_or(TimeInForce::Day)
    }

    /// The size, normalized.
    pub const fn size(&self) -> &OrderSize {
        &self.size
    }

    /// The limit price, normalized.
    pub const fn price(&self) -> Option<&TossDecimal> {
        self.price.as_ref()
    }
}

/// A modify, as the caller states it (validated by [`OrderModifyRequest::new`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OrderChange {
    /// The order's market.
    pub market: MarketCountry,
    /// 변경할 호가 유형.
    pub order_type: OrderType,
    /// 변경할 수량 — KR required, US forbidden.
    pub quantity: Option<TossDecimal>,
    /// 변경할 가격 (`LIMIT` only).
    pub price: Option<TossDecimal>,
    /// `confirmHighValueOrder`, sent only when `Some`.
    pub confirm_high_value_order: Option<bool>,
}

/// A validated `POST /api/v1/orders/{orderId}/modify` body.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OrderModifyRequest {
    order_type: OrderType,
    quantity: Option<TossDecimal>,
    price: Option<TossDecimal>,
    confirm_high_value_order: Option<bool>,
}

impl OrderModifyRequest {
    /// Validates `change` (module doc).
    ///
    /// # Errors
    ///
    /// [`TossError::InvalidRequest`] naming the first field that breaks a rule.
    pub fn new(change: &OrderChange) -> Result<OrderModifyRequest, TossError> {
        known_order_type(&change.order_type)?;
        let quantity = match (&change.market, &change.quantity) {
            (MarketCountry::Kr, Some(quantity)) => Some(whole_quantity(quantity, "quantity")?),
            (MarketCountry::Kr, None) => {
                return Err(invalid("quantity", "required on a KR modify"));
            }
            (MarketCountry::Us, None) => None,
            (MarketCountry::Us, Some(_)) => {
                return Err(invalid(
                    "quantity",
                    "a US modify changes the price only (us-modify-quantity-not-supported)",
                ));
            }
            (MarketCountry::Unknown(_), _) => {
                return Err(invalid("market", "market must be KR or US"));
            }
        };
        let price = limit_price(
            &change.market,
            &change.order_type,
            change.price.as_ref(),
            "price",
        )?;
        Ok(OrderModifyRequest {
            order_type: change.order_type.clone(),
            quantity,
            price,
            confirm_high_value_order: change.confirm_high_value_order,
        })
    }

    /// The JSON body.
    pub fn body_json(&self) -> Value {
        let mut map = Map::new();
        put(&mut map, "orderType", self.order_type.as_str());
        if let Some(quantity) = &self.quantity {
            put_decimal(&mut map, "quantity", quantity);
        }
        if let Some(price) = &self.price {
            put_decimal(&mut map, "price", price);
        }
        if let Some(confirm) = self.confirm_high_value_order {
            put(&mut map, "confirmHighValueOrder", confirm);
        }
        Value::Object(map)
    }

    /// The JSON body as sent.
    pub fn body(&self) -> String {
        self.body_json().to_string()
    }
}

/// The cancel body: `{}` (`requestBody` optional, schema `object`, example
/// `{}` — `#/paths/~1api~1v1~1orders~1{orderId}~1cancel/post/requestBody`).
pub const CANCEL_BODY: &str = "{}";

/// One leg of a conditional order (`ConditionRequest`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConditionLeg {
    /// 매매 유형.
    pub order_side: Side,
    /// 감시 가격.
    pub trigger_price: TossDecimal,
    /// 지정가 (`LIMIT` only).
    pub order_price: Option<TossDecimal>,
}

/// A conditional order, as the caller states it: create (with `symbol` and a
/// `client_order_id`) or modify (without — the id names the order).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConditionalOrderSpec {
    /// The symbol's market.
    pub market: MarketCountry,
    /// SINGLE / OCO / OTO.
    pub kind: ConditionalOrderType,
    /// 매매 수량 (그룹 공통).
    pub quantity: TossDecimal,
    /// 호가유형 (그룹 공통).
    pub order_type: OrderType,
    /// 만료일 `YYYY-MM-DD` (오늘로부터 최대 1년 — checked by Toss).
    pub expire_date: String,
    /// 첫번째 감시 조건.
    pub first: ConditionLeg,
    /// 두번째 감시 조건 (OCO/OTO).
    pub second: Option<ConditionLeg>,
    /// `confirmHighValueOrder`, sent only when `Some`.
    pub confirm_high_value_order: Option<bool>,
}

/// A validated conditional-order body.
#[derive(Clone, Debug, PartialEq, Eq)]
struct ConditionalBody {
    kind: ConditionalOrderType,
    quantity: TossDecimal,
    order_type: OrderType,
    expire_date: String,
    first: ConditionLeg,
    second: Option<ConditionLeg>,
    confirm_high_value_order: Option<bool>,
}

fn validate_leg(
    market: &MarketCountry,
    order_type: &OrderType,
    leg: &ConditionLeg,
    fields: [&'static str; 3],
) -> Result<ConditionLeg, TossError> {
    let [side_field, trigger_field, price_field] = fields;
    known_side(&leg.order_side, side_field)?;
    validate_price(market, &leg.trigger_price, trigger_field)?;
    let order_price = limit_price(market, order_type, leg.order_price.as_ref(), price_field)?;
    Ok(ConditionLeg {
        order_side: leg.order_side.clone(),
        trigger_price: leg.trigger_price.normalized(),
        order_price,
    })
}

fn validate_expire_date(raw: &str) -> Result<(), TossError> {
    let shaped = raw.len() == 10 && chrono::NaiveDate::parse_from_str(raw, "%Y-%m-%d").is_ok();
    if shaped {
        Ok(())
    } else {
        Err(invalid("expireDate", "must be YYYY-MM-DD"))
    }
}

impl ConditionalBody {
    fn new(spec: &ConditionalOrderSpec) -> Result<ConditionalBody, TossError> {
        if !spec.kind.is_known() {
            return Err(invalid("type", "must be SINGLE, OCO or OTO"));
        }
        known_order_type(&spec.order_type)?;
        let quantity = whole_quantity(&spec.quantity, "quantity")?;
        validate_expire_date(&spec.expire_date)?;
        let first = validate_leg(
            &spec.market,
            &spec.order_type,
            &spec.first,
            ["first.orderSide", "first.triggerPrice", "first.orderPrice"],
        )?;
        let second = match &spec.second {
            Some(leg) => Some(validate_leg(
                &spec.market,
                &spec.order_type,
                leg,
                [
                    "second.orderSide",
                    "second.triggerPrice",
                    "second.orderPrice",
                ],
            )?),
            None => None,
        };
        match (&spec.kind, &second) {
            (ConditionalOrderType::Single, None) => {}
            (ConditionalOrderType::Single, Some(_)) => {
                return Err(invalid(
                    "second",
                    "a SINGLE conditional order has one condition",
                ));
            }
            (ConditionalOrderType::Oco | ConditionalOrderType::Oto, None) => {
                return Err(invalid("second", "OCO and OTO need two conditions"));
            }
            (ConditionalOrderType::Oco, Some(second)) => {
                if spec.order_type != OrderType::Limit {
                    return Err(invalid("orderType", "OCO is LIMIT only"));
                }
                if first.order_side != Side::Sell || second.order_side != Side::Sell {
                    return Err(invalid("first.orderSide", "both OCO conditions are SELL"));
                }
                if first.trigger_price.cmp_value(&second.trigger_price).is_le() {
                    return Err(invalid(
                        "first.triggerPrice",
                        "an OCO first trigger is above the second",
                    ));
                }
            }
            (ConditionalOrderType::Oto, Some(second)) => {
                if spec.order_type != OrderType::Limit {
                    return Err(invalid("orderType", "OTO is LIMIT only"));
                }
                if first.order_side != Side::Buy || second.order_side != Side::Sell {
                    return Err(invalid("first.orderSide", "OTO is first BUY, then SELL"));
                }
            }
            (ConditionalOrderType::Unknown(_), _) => {
                return Err(invalid("type", "must be SINGLE, OCO or OTO"));
            }
        }
        Ok(ConditionalBody {
            kind: spec.kind.clone(),
            quantity,
            order_type: spec.order_type.clone(),
            expire_date: spec.expire_date.clone(),
            first,
            second,
            confirm_high_value_order: spec.confirm_high_value_order,
        })
    }

    fn put_into(&self, map: &mut Map<String, Value>) {
        let leg = |leg: &ConditionLeg| {
            let mut out = Map::new();
            put(&mut out, "orderSide", leg.order_side.as_str());
            put_decimal(&mut out, "triggerPrice", &leg.trigger_price);
            if let Some(price) = &leg.order_price {
                put_decimal(&mut out, "orderPrice", price);
            }
            Value::Object(out)
        };
        put(map, "type", self.kind.as_str());
        put_decimal(map, "quantity", &self.quantity);
        put(map, "orderType", self.order_type.as_str());
        put(map, "expireDate", self.expire_date.as_str());
        put(map, "first", leg(&self.first));
        if let Some(second) = &self.second {
            put(map, "second", leg(second));
        }
        if let Some(confirm) = self.confirm_high_value_order {
            put(map, "confirmHighValueOrder", confirm);
        }
    }
}

/// A validated `POST /api/v1/conditional-orders` body.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConditionalOrderCreateRequest {
    client_order_id: ClientOrderId,
    symbol: String,
    body: ConditionalBody,
}

impl ConditionalOrderCreateRequest {
    /// Validates a new conditional order (module doc).
    ///
    /// # Errors
    ///
    /// [`TossError::InvalidRequest`] naming the first field that breaks a rule.
    pub fn new(
        symbol: &str,
        client_order_id: &ClientOrderId,
        spec: &ConditionalOrderSpec,
    ) -> Result<ConditionalOrderCreateRequest, TossError> {
        validate_symbol(&spec.market, symbol)?;
        Ok(ConditionalOrderCreateRequest {
            client_order_id: client_order_id.clone(),
            symbol: symbol.to_string(),
            body: ConditionalBody::new(spec)?,
        })
    }

    /// The JSON body.
    pub fn body_json(&self) -> Value {
        let mut map = Map::new();
        put(&mut map, "symbol", self.symbol.as_str());
        put(&mut map, "clientOrderId", self.client_order_id.as_str());
        self.body.put_into(&mut map);
        Value::Object(map)
    }

    /// The JSON body as sent.
    pub fn body(&self) -> String {
        self.body_json().to_string()
    }

    /// The idempotency key.
    pub const fn client_order_id(&self) -> &ClientOrderId {
        &self.client_order_id
    }
}

/// A validated `POST /api/v1/conditional-orders/{id}/modify` body. The modify
/// replaces the whole order: every condition to keep must be passed again.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConditionalOrderModifyRequest {
    body: ConditionalBody,
}

impl ConditionalOrderModifyRequest {
    /// Validates the replacement (module doc).
    ///
    /// # Errors
    ///
    /// [`TossError::InvalidRequest`] naming the first field that breaks a rule.
    pub fn new(spec: &ConditionalOrderSpec) -> Result<ConditionalOrderModifyRequest, TossError> {
        Ok(ConditionalOrderModifyRequest {
            body: ConditionalBody::new(spec)?,
        })
    }

    /// The JSON body.
    pub fn body_json(&self) -> Value {
        let mut map = Map::new();
        self.body.put_into(&mut map);
        Value::Object(map)
    }

    /// The JSON body as sent.
    pub fn body(&self) -> String {
        self.body_json().to_string()
    }
}

/// Checks a path id (`orderId`, `conditionalOrderId`): the opaque tokens Toss
/// issues are URL-safe base64 (`[A-Za-z0-9_-]`, every example); anything else
/// is refused rather than escaped into a path.
///
/// # Errors
///
/// [`TossError::InvalidRequest`] (field `field`).
pub fn validate_path_id(id: &str, field: &'static str) -> Result<(), TossError> {
    if !id.is_empty()
        && id.len() <= 256
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        Ok(())
    } else {
        Err(invalid(field, "an id is 1-256 of [A-Za-z0-9_-]"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(raw: &str) -> TossDecimal {
        TossDecimal::parse(raw).expect(raw)
    }

    fn key() -> ClientOrderId {
        ClientOrderId::new("intent-0001").expect("key")
    }

    fn kr_limit_buy() -> NewOrder {
        NewOrder {
            market: MarketCountry::Kr,
            client_order_id: key(),
            symbol: "005930".to_string(),
            side: Side::Buy,
            order_type: OrderType::Limit,
            time_in_force: None,
            size: OrderSize::Quantity(d("10")),
            price: Some(d("70000")),
            confirm_high_value_order: None,
        }
    }

    #[test]
    fn client_order_id_rules() {
        assert!(ClientOrderId::new(&"a".repeat(36)).is_ok());
        assert!(ClientOrderId::new(&"a".repeat(37)).is_err());
        assert!(ClientOrderId::new("").is_err());
        assert!(ClientOrderId::new("my-order_001").is_ok());
        for bad in ["a b", "a.b", "a/b", "주문", "a:b"] {
            assert!(ClientOrderId::new(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn symbols() {
        validate_symbol(&MarketCountry::Kr, "005930").expect("kr");
        validate_symbol(&MarketCountry::Kr, "0047N0").expect("kr alnum");
        for bad in ["5930", "00593A0", "a05930", "0047n0", "N00470"] {
            assert!(validate_symbol(&MarketCountry::Kr, bad).is_err(), "{bad}");
        }
        validate_symbol(&MarketCountry::Us, "BRK.B").expect("us");
        assert!(validate_symbol(&MarketCountry::Us, "BRK/B").is_err());
        assert!(validate_symbol(&MarketCountry::Us, "").is_err());
    }

    #[test]
    fn prices() {
        validate_price(&MarketCountry::Kr, &d("70000"), "price").expect("kr");
        validate_price(&MarketCountry::Kr, &d("70000.00"), "price").expect("kr scale");
        assert!(validate_price(&MarketCountry::Kr, &d("294.5"), "price").is_err());
        validate_price(&MarketCountry::Us, &d("185.5"), "price").expect("us");
        assert!(validate_price(&MarketCountry::Us, &d("185.555"), "price").is_err());
        validate_price(&MarketCountry::Us, &d("0.1234"), "price").expect("penny");
        assert!(validate_price(&MarketCountry::Us, &d("0.12345"), "price").is_err());
        assert!(validate_price(&MarketCountry::Us, &d("0"), "price").is_err());
    }

    #[test]
    fn create_bodies_are_normalized_and_confirm_is_opt_in() {
        let request = OrderCreateRequest::new(&kr_limit_buy()).expect("valid");
        assert_eq!(
            request.body_json(),
            serde_json::json!({"clientOrderId":"intent-0001","symbol":"005930","side":"BUY",
                "orderType":"LIMIT","quantity":"10","price":"70000"})
        );
        let mut scaled = kr_limit_buy();
        scaled.size = OrderSize::Quantity(d("10.000"));
        scaled.price = Some(d("70000.0"));
        assert_eq!(
            OrderCreateRequest::new(&scaled).expect("valid").body(),
            request.body(),
            "the same intent, the same body"
        );
        let mut confirmed = kr_limit_buy();
        confirmed.confirm_high_value_order = Some(true);
        assert_eq!(
            OrderCreateRequest::new(&confirmed)
                .expect("valid")
                .body_json()["confirmHighValueOrder"],
            true
        );
    }

    #[test]
    fn fractional_and_amount_rules() {
        let us_sell = NewOrder {
            market: MarketCountry::Us,
            symbol: "AAPL".to_string(),
            side: Side::Sell,
            order_type: OrderType::Market,
            size: OrderSize::Quantity(d("0.5")),
            price: None,
            ..kr_limit_buy()
        };
        OrderCreateRequest::new(&us_sell).expect("US market sell 0.5");
        let mut six = us_sell.clone();
        six.size = OrderSize::Quantity(d("0.123456"));
        OrderCreateRequest::new(&six).expect("six places");
        let mut seven = us_sell.clone();
        seven.size = OrderSize::Quantity(d("0.1234567"));
        assert!(OrderCreateRequest::new(&seven).is_err());
        let mut buy = us_sell.clone();
        buy.side = Side::Buy;
        assert!(OrderCreateRequest::new(&buy).is_err(), "fractional buy");
        let mut limit = us_sell.clone();
        limit.order_type = OrderType::Limit;
        limit.price = Some(d("185.5"));
        assert!(OrderCreateRequest::new(&limit).is_err(), "fractional limit");
        let mut kr = kr_limit_buy();
        kr.size = OrderSize::Quantity(d("1.5"));
        assert!(OrderCreateRequest::new(&kr).is_err(), "fractional KR");
        let mut amount = us_sell.clone();
        amount.side = Side::Buy;
        amount.size = OrderSize::Amount(d("100.5"));
        OrderCreateRequest::new(&amount).expect("US market amount");
        let mut kr_amount = kr_limit_buy();
        kr_amount.size = OrderSize::Amount(d("100"));
        assert!(OrderCreateRequest::new(&kr_amount).is_err(), "KR amount");
        let mut zero = kr_limit_buy();
        zero.size = OrderSize::Quantity(d("0"));
        assert!(OrderCreateRequest::new(&zero).is_err());
    }

    #[test]
    fn price_and_time_in_force_rules() {
        let mut market_with_price = kr_limit_buy();
        market_with_price.order_type = OrderType::Market;
        assert!(OrderCreateRequest::new(&market_with_price).is_err());
        let mut limit_without = kr_limit_buy();
        limit_without.price = None;
        assert!(OrderCreateRequest::new(&limit_without).is_err());
        let mut cls_kr = kr_limit_buy();
        cls_kr.time_in_force = Some(TimeInForce::Cls);
        assert!(OrderCreateRequest::new(&cls_kr).is_err());
        let mut opg_kr = kr_limit_buy();
        opg_kr.time_in_force = Some(TimeInForce::Opg);
        OrderCreateRequest::new(&opg_kr).expect("OPG KR");
        let loc = NewOrder {
            market: MarketCountry::Us,
            symbol: "AAPL".to_string(),
            time_in_force: Some(TimeInForce::Cls),
            price: Some(d("185.5")),
            ..kr_limit_buy()
        };
        OrderCreateRequest::new(&loc).expect("LOC");
        let mut opg_us = loc.clone();
        opg_us.time_in_force = Some(TimeInForce::Opg);
        assert!(OrderCreateRequest::new(&opg_us).is_err());
        let mut unknown = kr_limit_buy();
        unknown.side = Side::Unknown("HOLD".to_string());
        assert!(OrderCreateRequest::new(&unknown).is_err());
    }

    #[test]
    fn modify_rules() {
        let kr = OrderChange {
            market: MarketCountry::Kr,
            order_type: OrderType::Limit,
            quantity: Some(d("15")),
            price: Some(d("71000")),
            confirm_high_value_order: None,
        };
        assert_eq!(
            OrderModifyRequest::new(&kr).expect("kr").body_json(),
            serde_json::json!({"orderType":"LIMIT","quantity":"15","price":"71000"})
        );
        let mut kr_without = kr.clone();
        kr_without.quantity = None;
        assert!(OrderModifyRequest::new(&kr_without).is_err());
        let mut kr_fraction = kr.clone();
        kr_fraction.quantity = Some(d("1.5"));
        assert!(OrderModifyRequest::new(&kr_fraction).is_err());
        let us = OrderChange {
            market: MarketCountry::Us,
            quantity: None,
            price: Some(d("185.5")),
            ..kr.clone()
        };
        assert_eq!(
            OrderModifyRequest::new(&us).expect("us").body_json(),
            serde_json::json!({"orderType":"LIMIT","price":"185.5"})
        );
        let mut us_with = us.clone();
        us_with.quantity = Some(d("1"));
        assert!(OrderModifyRequest::new(&us_with).is_err());
    }

    #[test]
    fn conditional_rules() {
        let single = ConditionalOrderSpec {
            market: MarketCountry::Kr,
            kind: ConditionalOrderType::Single,
            quantity: d("100"),
            order_type: OrderType::Market,
            expire_date: "2026-09-10".to_string(),
            first: ConditionLeg {
                order_side: Side::Sell,
                trigger_price: d("295"),
                order_price: None,
            },
            second: None,
            confirm_high_value_order: None,
        };
        let request =
            ConditionalOrderCreateRequest::new("005930", &key(), &single).expect("single");
        assert_eq!(
            request.body_json(),
            serde_json::json!({"symbol":"005930","type":"SINGLE","quantity":"100","orderType":"MARKET",
                "clientOrderId":"intent-0001","expireDate":"2026-09-10",
                "first":{"orderSide":"SELL","triggerPrice":"295"}})
        );
        let mut bad_date = single.clone();
        bad_date.expire_date = "2026-9-10".to_string();
        assert!(ConditionalOrderModifyRequest::new(&bad_date).is_err());
        let oco = ConditionalOrderSpec {
            kind: ConditionalOrderType::Oco,
            order_type: OrderType::Limit,
            first: ConditionLeg {
                order_side: Side::Sell,
                trigger_price: d("305"),
                order_price: Some(d("305")),
            },
            second: Some(ConditionLeg {
                order_side: Side::Sell,
                trigger_price: d("295"),
                order_price: Some(d("295")),
            }),
            ..single.clone()
        };
        ConditionalOrderModifyRequest::new(&oco).expect("oco");
        let mut inverted = oco.clone();
        inverted.first.trigger_price = d("290");
        assert!(ConditionalOrderModifyRequest::new(&inverted).is_err());
        let mut oco_market = oco.clone();
        oco_market.order_type = OrderType::Market;
        assert!(ConditionalOrderModifyRequest::new(&oco_market).is_err());
        let mut oto = oco.clone();
        oto.kind = ConditionalOrderType::Oto;
        assert!(
            ConditionalOrderModifyRequest::new(&oto).is_err(),
            "OTO first is BUY"
        );
        oto.first.order_side = Side::Buy;
        ConditionalOrderModifyRequest::new(&oto).expect("oto");
        let mut single_two = single.clone();
        single_two.second = oco.second.clone();
        assert!(ConditionalOrderModifyRequest::new(&single_two).is_err());
    }

    #[test]
    fn path_ids() {
        validate_path_id(
            "0d5QIHjmtksbsmM-hBRAgP-ExI8iodGm9fAR5txelPfnMM8XQ_swoJdwL5RpGWMo",
            "orderId",
        )
        .expect("spec example");
        for bad in ["", "a/b", "a?b", "../x", "a b"] {
            assert!(validate_path_id(bad, "orderId").is_err(), "{bad}");
        }
    }
}
