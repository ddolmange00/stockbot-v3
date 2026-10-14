//! The realtime connection (feature `net`): the authenticated handshake and
//! one supervised `personal:order` session — the KIS notice session's shape
//! (`stock-broker-kis` `net::notice::run_session`): no reconnect here, every
//! event handed to the caller as it arrives, ended by the server, an error or
//! a stop flag; the caller reconnects with backoff and re-reads
//! `GET /api/v1/orders` for the gap.
//!
//! # The handshake without a TLS websocket stack
//!
//! The workspace's `tokio-tungstenite` has no TLS feature (`rust/Cargo.toml`:
//! ws:// only), and this crate adds no dependency. The `wss://` handshake is
//! therefore an HTTP/1.1 `GET https://openapi-ws.tossinvest.com/ws/v1` through
//! the workspace's `reqwest` (rustls) with `Connection: Upgrade`, `Upgrade:
//! websocket`, `Sec-WebSocket-Version: 13`, a fresh `Sec-WebSocket-Key` and the
//! bearer token; a `101` whose `Sec-WebSocket-Accept` is the key's RFC 6455
//! digest hands its upgraded connection to
//! `tokio_tungstenite::WebSocketStream::from_raw_socket` as a client. The
//! client used is dedicated: HTTP/1.1 only, redirects never followed, a
//! connect timeout and no total timeout (the stream outlives the request).
//!
//! The token goes in the handshake header only — never in a URL, a log or an
//! error.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use futures_util::sink::SinkExt;
use futures_util::stream::StreamExt;
use tokio::time::{Instant, timeout};
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::error::ProtocolError;
use tokio_tungstenite::tungstenite::handshake::client::generate_key;
use tokio_tungstenite::tungstenite::handshake::derive_accept_key;
use tokio_tungstenite::tungstenite::protocol::Role;
use tokio_tungstenite::tungstenite::{Error as WsError, Message};

use super::{
    ErrorFrame, Frame, KEEPALIVE_INTERVAL, OrderEvent, PING, SERVER_SHUTDOWN, Subscription,
    SubscriptionsAck, declaration, order_topic, parse_frame,
};
use crate::error::TossError;
use crate::host::WS_HANDSHAKE_URL;
use crate::secret::SecretString;

/// Ceiling on the connect plus the handshake.
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// How often a session looks at its `stop` flag and its keepalive clock while
/// the socket is quiet.
pub const SESSION_POLL: Duration = Duration::from_millis(500);

/// An open realtime connection.
pub type RealtimeSocket = WebSocketStream<reqwest::Upgraded>;

/// The category of a websocket receive failure: the tungstenite variant, with
/// the I/O kind or the protocol violation named — fixed words only (the KIS
/// notice client's `receive_error_kind`).
#[must_use]
pub fn receive_error_kind(error: &WsError) -> String {
    match error {
        WsError::ConnectionClosed => "connection closed".to_string(),
        WsError::AlreadyClosed => "already closed".to_string(),
        WsError::Io(io) => format!("io {:?}", io.kind()),
        WsError::Tls(_) => "tls".to_string(),
        WsError::Capacity(_) => "capacity".to_string(),
        WsError::Protocol(protocol) => format!("protocol {}", protocol_kind(protocol)),
        WsError::WriteBufferFull(_) => "write buffer full".to_string(),
        WsError::Utf8(_) => "invalid utf-8".to_string(),
        WsError::AttackAttempt => "attack attempt".to_string(),
        WsError::Url(_) => "url".to_string(),
        WsError::Http(response) => format!("http handshake {}", response.status().as_u16()),
        WsError::HttpFormat(_) => "http format".to_string(),
    }
}

fn protocol_kind(error: &ProtocolError) -> String {
    match error {
        ProtocolError::ResetWithoutClosingHandshake => {
            "reset without closing handshake".to_string()
        }
        ProtocolError::ReceivedAfterClosing => "received after closing".to_string(),
        ProtocolError::SendAfterClosing => "send after closing".to_string(),
        ProtocolError::InvalidCloseSequence => "invalid close sequence".to_string(),
        ProtocolError::NonZeroReservedBits => "non-zero reserved bits".to_string(),
        ProtocolError::MaskedFrameFromServer => "masked frame from server".to_string(),
        ProtocolError::FragmentedControlFrame => "fragmented control frame".to_string(),
        ProtocolError::ControlFrameTooBig => "control frame too big".to_string(),
        ProtocolError::UnknownControlFrameType(op) => format!("unknown control frame type {op}"),
        ProtocolError::UnknownDataFrameType(op) => format!("unknown data frame type {op}"),
        ProtocolError::UnexpectedContinueFrame => "unexpected continue frame".to_string(),
        ProtocolError::ExpectedFragment(_) => "expected fragment".to_string(),
        ProtocolError::InvalidOpcode(op) => format!("invalid opcode {op}"),
        _ => "other".to_string(),
    }
}

fn ws(stage: &'static str) -> TossError {
    TossError::WebSocket { stage }
}

/// Opens the realtime connection with `token` (module doc).
///
/// # Errors
///
/// [`TossError::WebSocketHandshake`] for a status other than `101` (`401`
/// token, `403` IP not allowed, `503`), [`TossError::WebSocket`] for a
/// connection that cannot be made, a timeout or a wrong accept key.
pub async fn connect(token: &SecretString) -> Result<RealtimeSocket, TossError> {
    let http = reqwest::Client::builder()
        .http1_only()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(CONNECT_TIMEOUT)
        .build()
        .map_err(|_| ws("building the handshake client"))?;
    let key = generate_key();
    let response = timeout(
        CONNECT_TIMEOUT,
        http.get(WS_HANDSHAKE_URL)
            .header("authorization", format!("Bearer {}", token.expose()))
            .header("connection", "Upgrade")
            .header("upgrade", "websocket")
            .header("sec-websocket-version", "13")
            .header("sec-websocket-key", key.as_str())
            .send(),
    )
    .await
    .map_err(|_| ws("handshake timed out"))?
    .map_err(|_| ws("handshake request failed"))?;
    let status = response.status().as_u16();
    if status != 101 {
        return Err(TossError::WebSocketHandshake {
            http_status: status,
        });
    }
    let expected = derive_accept_key(key.as_bytes());
    let accept_matches = response
        .headers()
        .get("sec-websocket-accept")
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value == expected);
    if !accept_matches {
        return Err(ws("handshake accept key mismatch"));
    }
    let upgraded = timeout(CONNECT_TIMEOUT, response.upgrade())
        .await
        .map_err(|_| ws("upgrade timed out"))?
        .map_err(|_| ws("upgrading the connection"))?;
    Ok(WebSocketStream::from_raw_socket(upgraded, Role::Client, None).await)
}

/// What a supervised order session reports while it runs.
#[derive(Clone, Debug)]
pub enum SessionEvent {
    /// The declaration's ack (`rejected[]` included).
    Subscribed(SubscriptionsAck),
    /// One order event.
    Order(Box<OrderEvent>),
    /// An error frame (a refused declaration, `server-shutdown`, …).
    ServerError(ErrorFrame),
    /// A frame that could not be read (the fixed reason only).
    Undecodable(String),
}

/// Why a supervised session ended without an error.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum SessionEnd {
    /// The server closed the connection.
    ClosedByServer,
    /// The server announced a deploy (`server-shutdown`): reconnect and
    /// declare again.
    ServerShutdown,
    /// `stop` was raised.
    Stopped,
}

/// One supervised `personal:order` session for `account_seq` over `socket`:
/// declares the subscription, sends [`PING`] every [`KEEPALIVE_INTERVAL`],
/// answers a websocket ping, and reports every ack, order event, error frame
/// and unreadable frame to `on_event` until the server closes, `stop` is
/// raised or the subscription is refused.
///
/// `on_event` must not block: the server drops a reader that stalls for two
/// seconds, and the events of the gap are never redelivered.
///
/// # Errors
///
/// [`TossError::WebSocket`] when the socket cannot be written or the
/// subscription is refused (ack `rejected` or an error frame for the
/// declaration), [`TossError::WebSocketReceive`] (with the failure's category)
/// when it cannot be read, [`TossError::InvalidRequest`] for a declaration
/// this crate refuses to build.
pub async fn run_order_session(
    mut socket: RealtimeSocket,
    account_seq: i64,
    stop: &AtomicBool,
    mut on_event: impl FnMut(SessionEvent),
) -> Result<SessionEnd, TossError> {
    let topic = order_topic(account_seq);
    let declare = declaration(
        &[Subscription::PersonalOrder { account_seq }],
        Some("order"),
    )?;
    socket
        .send(Message::text(declare))
        .await
        .map_err(|_| ws("sending the declaration"))?;
    let (mut sink, mut stream) = socket.split();
    let mut last_ping = Instant::now();
    loop {
        if stop.load(Ordering::Acquire) {
            let _ = sink.send(Message::Close(None)).await;
            return Ok(SessionEnd::Stopped);
        }
        if last_ping.elapsed() >= KEEPALIVE_INTERVAL {
            sink.send(Message::text(PING))
                .await
                .map_err(|_| ws("sending the keepalive"))?;
            last_ping = Instant::now();
        }
        let message = match timeout(SESSION_POLL, stream.next()).await {
            Err(_) => continue,
            Ok(None) => return Ok(SessionEnd::ClosedByServer),
            Ok(Some(Err(error))) => {
                return Err(TossError::WebSocketReceive {
                    kind: receive_error_kind(&error),
                });
            }
            Ok(Some(Ok(message))) => message,
        };
        match message {
            Message::Text(text) => match parse_frame(text.as_str()) {
                Ok(Frame::Subscriptions(ack)) => {
                    let refused = ack.rejected.iter().any(|entry| entry.target == topic)
                        || !ack.subscribed.contains(&topic);
                    on_event(SessionEvent::Subscribed(ack));
                    if refused {
                        let _ = sink.send(Message::Close(None)).await;
                        return Err(ws("the personal:order subscription was not confirmed"));
                    }
                }
                Ok(Frame::Order(event)) => on_event(SessionEvent::Order(event)),
                Ok(Frame::Error(frame)) => {
                    let shutdown = frame.code == SERVER_SHUTDOWN;
                    on_event(SessionEvent::ServerError(frame));
                    if shutdown {
                        return Ok(SessionEnd::ServerShutdown);
                    }
                    // The only declaration of this session was refused whole.
                    let _ = sink.send(Message::Close(None)).await;
                    return Err(ws("the declaration was refused"));
                }
                Ok(Frame::Pong | Frame::MarketData { .. } | Frame::Other { .. }) => {}
                Err(error) => on_event(SessionEvent::Undecodable(error.to_string())),
            },
            Message::Ping(payload) => {
                sink.send(Message::Pong(payload))
                    .await
                    .map_err(|_| ws("answering ping"))?;
            }
            Message::Close(_) => return Ok(SessionEnd::ClosedByServer),
            Message::Binary(_) | Message::Pong(_) | Message::Frame(_) => {}
        }
    }
}
