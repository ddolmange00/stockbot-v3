//! The realtime websocket (`asyncapi.json` 1.2.2): the subscription
//! declaration, the frame reader, and — with feature `net` — the connection
//! (`session`).
//!
//! # The protocol (asyncapi `#/channels/connection/description`)
//!
//! * `wss://openapi-ws.tossinvest.com/ws/v1`, handshake `Authorization: Bearer
//!   {access_token}` (`401` token, `403` IP not allowed, `503`). Authenticated
//!   once at the handshake: the token expiring later does not drop the
//!   connection.
//! * Subscriptions are **declared**, not added: one JSON array per text frame
//!   is the whole current subscription set (full replace; `[]` clears).
//!   `personal:order` takes the account's `accountSeq` **as a string** in
//!   `codes` ([`declaration`]).
//! * Frames are told apart by top-level `type`: `subscriptions` (the ack, with
//!   `rejected[]`), `message` (+ `topic`), `error` (a whole declaration
//!   refused, or `server-shutdown` just before a deploy closes the socket),
//!   `pong` ([`parse_frame`]).
//! * Keepalive: the server closes a connection it has not **received**
//!   anything on for 180 s — data it sends does not count — so a text `PING`
//!   goes every [`KEEPALIVE_INTERVAL`] (60 s, the recommended interval).
//! * Limits: 2 connections per account (a third drops the oldest), 100 topics
//!   per connection, 5 declarations per second.
//! * `realtime-order` is lossless **within one connection** only, and the
//!   server drops a client that stops reading for 2 s: the reader must hand
//!   events off without blocking, and after any reconnect the caller re-reads
//!   `GET /api/v1/orders` — the events of the gap are never redelivered.
//! * `data.order` is the `GET /api/v1/orders/{orderId}` shape without
//!   `execution.filledAt` ([`crate::model::OrderExecution::filled_at`]).

use serde::Deserialize;
use serde_json::{Map, Value};

use crate::error::TossError;
use crate::model::{MarketCountry, Order, OrderEventKind};

#[cfg(feature = "net")]
pub mod session;

/// The keepalive text frame (upper case, not JSON).
pub const PING: &str = "PING";
/// How often [`PING`] is sent.
pub const KEEPALIVE_INTERVAL: std::time::Duration = std::time::Duration::from_secs(60);
/// Topics per connection (`codes` summed over the declaration).
pub const MAX_TOPICS_PER_CONNECTION: usize = 100;
/// Concurrent connections per account.
pub const MAX_CONNECTIONS_PER_ACCOUNT: usize = 2;
/// The topic prefix of the order channel: `personal:order:{accountSeq}`.
pub const ORDER_TOPIC_PREFIX: &str = "personal:order:";
/// The error frame code sent before a deploy closes the connection.
pub const SERVER_SHUTDOWN: &str = "server-shutdown";

/// One entry of a declaration.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Subscription {
    /// `personal:order` — the account's own order events.
    PersonalOrder {
        /// `accountSeq` (sent as a string).
        account_seq: i64,
    },
    /// `trade:kr` / `trade:us`.
    Trade {
        /// The market of every symbol.
        market: MarketCountry,
        /// Symbols, spelled as the stock master spells them.
        symbols: Vec<String>,
    },
    /// `orderbook:kr` / `orderbook:us`.
    Orderbook {
        /// The market of every symbol.
        market: MarketCountry,
        /// Symbols.
        symbols: Vec<String>,
    },
}

/// The full key of the order topic of `account_seq`.
pub fn order_topic(account_seq: i64) -> String {
    format!("{ORDER_TOPIC_PREFIX}{account_seq}")
}

fn market_suffix(market: &MarketCountry) -> Result<&'static str, TossError> {
    match market {
        MarketCountry::Kr => Ok("kr"),
        MarketCountry::Us => Ok("us"),
        MarketCountry::Unknown(_) => Err(TossError::InvalidRequest {
            field: "type",
            reason: "a market subscription is KR or US".to_string(),
        }),
    }
}

/// The declaration frame: one JSON array, `{"id": …}` first when given.
///
/// # Errors
///
/// [`TossError::InvalidRequest`] for an entry without codes, a market other
/// than KR/US, or more than [`MAX_TOPICS_PER_CONNECTION`] topics.
pub fn declaration(subscriptions: &[Subscription], id: Option<&str>) -> Result<String, TossError> {
    let mut entries: Vec<Value> = Vec::new();
    if let Some(id) = id {
        let mut entry = Map::new();
        entry.insert("id".to_string(), Value::String(id.to_string()));
        entries.push(Value::Object(entry));
    }
    let mut topics = 0_usize;
    for subscription in subscriptions {
        let (kind, codes): (String, Vec<String>) = match subscription {
            Subscription::PersonalOrder { account_seq } => {
                ("personal:order".to_string(), vec![account_seq.to_string()])
            }
            Subscription::Trade { market, symbols } => {
                (format!("trade:{}", market_suffix(market)?), symbols.clone())
            }
            Subscription::Orderbook { market, symbols } => (
                format!("orderbook:{}", market_suffix(market)?),
                symbols.clone(),
            ),
        };
        if codes.is_empty() {
            return Err(TossError::InvalidRequest {
                field: "codes",
                reason: "a subscription needs at least one code".to_string(),
            });
        }
        topics += codes.len();
        let mut entry = Map::new();
        entry.insert("type".to_string(), Value::String(kind));
        entry.insert(
            "codes".to_string(),
            Value::Array(codes.into_iter().map(Value::String).collect()),
        );
        entries.push(Value::Object(entry));
    }
    if topics > MAX_TOPICS_PER_CONNECTION {
        return Err(TossError::InvalidRequest {
            field: "codes",
            reason: format!("{topics} topics, at most {MAX_TOPICS_PER_CONNECTION} per connection"),
        });
    }
    Ok(Value::Array(entries).to_string())
}

/// One refused entry of an ack.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct RejectedSubscription {
    /// The refused full key (`trade:us:NOPE`, `personal:order:3`).
    pub target: String,
    /// `stock-not-found` · `symbol-market-mismatch` · `account-not-found`.
    pub code: String,
    /// The broker's message.
    pub message: String,
}

/// The `subscriptions` ack, which arrives before any data.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct SubscriptionsAck {
    /// The declaration's `id`, echoed.
    #[serde(default)]
    pub id: Option<String>,
    /// Confirmed full keys.
    pub subscribed: Vec<String>,
    /// Refused entries (the rest are subscribed).
    pub rejected: Vec<RejectedSubscription>,
}

/// An `error` frame.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ErrorFrame {
    /// `wrong-format` · `no-type` · `invalid-type` · `no-codes` ·
    /// `too-many-topics` · `too-many` · `rate-limit-exceeded` ·
    /// `internal-error` · [`SERVER_SHUTDOWN`].
    pub code: String,
    /// The broker's message.
    pub message: String,
    /// The declaration's `id`, echoed.
    pub id: Option<String>,
}

/// One `personal:order` event.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OrderEvent {
    /// `data.event`.
    pub kind: OrderEventKind,
    /// `data.accountSeq` (a string on the wire), equal to the topic's.
    pub account_seq: i64,
    /// `data.order`.
    pub order: Order,
}

/// A received frame.
#[derive(Clone, Debug, PartialEq)]
pub enum Frame {
    /// The declaration ack.
    Subscriptions(SubscriptionsAck),
    /// An error frame.
    Error(ErrorFrame),
    /// The answer to [`PING`].
    Pong,
    /// A `personal:order` event.
    Order(Box<OrderEvent>),
    /// A `trade:*` / `orderbook:*` message (not modelled here).
    MarketData {
        /// The topic.
        topic: String,
        /// `data`, as sent.
        data: Value,
    },
    /// A frame `type` this crate does not know.
    Other {
        /// The `type`.
        frame_type: String,
    },
}

#[derive(Deserialize)]
struct OrderEventWire {
    event: OrderEventKind,
    #[serde(rename = "accountSeq")]
    account_seq: String,
    order: Order,
}

fn frame_error(reason: &str) -> TossError {
    TossError::Frame {
        reason: reason.to_string(),
    }
}

/// Reads one text frame.
///
/// # Errors
///
/// [`TossError::Frame`] with a fixed reason (never the frame's content) for
/// a frame that is not JSON, has no `type`, or whose known shape is broken —
/// an order event whose `accountSeq` is not its topic's included.
pub fn parse_frame(text: &str) -> Result<Frame, TossError> {
    let value: Value = serde_json::from_str(text).map_err(|_| frame_error("not JSON"))?;
    let Value::Object(mut map) = value else {
        return Err(frame_error("not a JSON object"));
    };
    let frame_type = map
        .get("type")
        .and_then(Value::as_str)
        .ok_or_else(|| frame_error("no type"))?
        .to_string();
    match frame_type.as_str() {
        "pong" => Ok(Frame::Pong),
        "subscriptions" => serde_json::from_value::<SubscriptionsAck>(Value::Object(map))
            .map(Frame::Subscriptions)
            .map_err(|_| frame_error("malformed subscriptions ack")),
        "error" => {
            let error = map
                .get("error")
                .filter(|e| e.is_object())
                .ok_or_else(|| frame_error("error frame without error"))?;
            let text = |key: &str| error.get(key).and_then(Value::as_str).map(str::to_string);
            Ok(Frame::Error(ErrorFrame {
                code: text("code").ok_or_else(|| frame_error("error frame without code"))?,
                message: text("message").unwrap_or_default(),
                id: map.get("id").and_then(Value::as_str).map(str::to_string),
            }))
        }
        "message" => {
            let topic = map
                .get("topic")
                .and_then(Value::as_str)
                .ok_or_else(|| frame_error("message without topic"))?
                .to_string();
            let data = map
                .remove("data")
                .ok_or_else(|| frame_error("message without data"))?;
            let Some(topic_seq) = topic.strip_prefix(ORDER_TOPIC_PREFIX) else {
                return Ok(Frame::MarketData { topic, data });
            };
            let wire: OrderEventWire = serde_json::from_value(data)
                .map_err(|_| frame_error("malformed personal:order data"))?;
            if wire.account_seq != topic_seq {
                return Err(frame_error(
                    "personal:order accountSeq differs from its topic",
                ));
            }
            let account_seq = wire
                .account_seq
                .parse::<i64>()
                .map_err(|_| frame_error("personal:order accountSeq is not an integer"))?;
            Ok(Frame::Order(Box::new(OrderEvent {
                kind: wire.event,
                account_seq,
                order: wire.order,
            })))
        }
        _ => Ok(Frame::Other { frame_type }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_order_declaration_carries_the_seq_as_a_string() {
        let text =
            declaration(&[Subscription::PersonalOrder { account_seq: 3 }], None).expect("decl");
        // asyncapi #/channels/realtime-order/messages/declare/examples/0/payload
        assert_eq!(
            serde_json::from_str::<Value>(&text).expect("json"),
            serde_json::json!([{"type":"personal:order","codes":["3"]}])
        );
        let with_id = declaration(
            &[Subscription::Trade {
                market: MarketCountry::Us,
                symbols: vec!["AAPL".to_string()],
            }],
            Some("req-1"),
        )
        .expect("decl");
        let parsed: Value = serde_json::from_str(&with_id).expect("json");
        assert_eq!(
            parsed,
            serde_json::json!([{"id":"req-1"},{"type":"trade:us","codes":["AAPL"]}])
        );
        assert!(
            declaration(
                &[Subscription::Orderbook {
                    market: MarketCountry::Kr,
                    symbols: Vec::new()
                }],
                None
            )
            .is_err()
        );
        let too_many = Subscription::Trade {
            market: MarketCountry::Kr,
            symbols: (0..101).map(|i| format!("{i:06}")).collect(),
        };
        assert!(declaration(&[too_many], None).is_err());
    }

    #[test]
    fn frames_are_told_apart_by_type() {
        assert_eq!(
            parse_frame(r#"{"type":"pong"}"#).expect("pong"),
            Frame::Pong
        );
        assert!(matches!(
            parse_frame(r#"{"type":"later-kind"}"#).expect("other"),
            Frame::Other { .. }
        ));
        for bad in ["PING", "[]", r#"{"no":"type"}"#] {
            assert!(parse_frame(bad).is_err(), "{bad}");
        }
        let mismatch = r#"{"type":"message","topic":"personal:order:3","data":{"event":"FILL","accountSeq":"4","order":{}}}"#;
        assert!(parse_frame(mismatch).is_err());
    }
}
