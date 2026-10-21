//! The execution-notice websocket (feature `net`): one connection, one
//! subscription of the account's notice TR (`H0STCNI9` KR, `H0GSCNI9` US —
//! [`PaperMarket::notice_tr`]); the paper websocket host is the same for both.
//!
//! [`watch_notices`] is the probe's observation tool — a bounded watch window,
//! no reconnect, no backpressure channel. [`run_session`] is the session execd
//! runs (through `net::service`): unbounded, every event handed to the caller
//! as it arrives, ended by the server or a stop flag; the caller reconnects and
//! records the gap. Both answer `PINGPONG` with a pong of the same bytes (as
//! `stock-stream`'s session and `kis_auth.py:698-701` do) and answer a
//! websocket ping.

use std::time::Duration;

use futures_util::sink::SinkExt;
use futures_util::stream::StreamExt;
use serde::Serialize;
use tokio::time::{Instant, timeout};
use tokio_tungstenite::tungstenite::error::ProtocolError;
use tokio_tungstenite::tungstenite::{Bytes, Error as WsError, Message};

use crate::error::KisError;
use crate::host;
use crate::market::PaperMarket;
use crate::notice::{
    ApprovalKey, ControlFrame, ExecutionNotice, NoticeCipher, is_data_frame, parse_control_frame,
    parse_data_frame, subscribe_message,
};
use crate::secret::SecretString;

use super::KisPaperClient;

/// Ceiling on the TCP connect plus the websocket handshake.
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// The subscribe acknowledgement, without its key material.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct AckSummary {
    /// `rt_cd == "0"`.
    pub accepted: bool,
    /// `msg_cd`.
    pub msg_cd: Option<String>,
    /// `msg1`.
    pub msg: Option<String>,
    /// `header.encrypt`.
    pub encrypt: Option<String>,
    /// Whether the AES key/iv arrived.
    pub cipher_received: bool,
}

/// What one watch window saw.
#[derive(Clone, Debug, Serialize)]
pub struct NoticeWatch {
    /// The URL connected to.
    pub url: String,
    /// Seconds watched.
    pub window_secs: u64,
    /// The subscribe acknowledgement, if one came.
    pub ack: Option<AckSummary>,
    /// Text frames received.
    pub text_frames: u64,
    /// `PINGPONG` keepalives answered.
    pub pingpongs: u64,
    /// Data lines that failed to decrypt or parse (reasons below).
    pub undecodable: u64,
    /// Fixed reasons of the failures, de-duplicated.
    pub undecodable_reasons: Vec<String>,
    /// Decoded notices (account fields are not serialized).
    pub notices: Vec<ExecutionNotice>,
    /// Whether the server closed the connection inside the window.
    pub closed_by_server: bool,
    /// Why the watch ended before its window when receiving failed: the
    /// failure's category ([`receive_error_kind`]). `None` when the window ran
    /// out or the server closed. Everything above is what came before it.
    pub receive_error: Option<String>,
    /// Milliseconds from the subscribe message to the end of the watch.
    pub ended_after_ms: u64,
    /// The last frame received: its kind and when, after the subscribe.
    pub last_frame: Option<LastFrame>,
}

/// One received frame's kind and time, for telling apart "dropped right after
/// the subscribe", "after the ack" and "after a keepalive".
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct LastFrame {
    /// `ack`, `pingpong`, `data`, `control`, `undecodable`, `ping`, `pong`,
    /// `binary`, `close` or `frame`.
    pub kind: &'static str,
    /// Milliseconds after the subscribe message.
    pub after_ms: u64,
}

fn millis_since(start: Instant) -> u64 {
    u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX)
}

/// The category of a websocket receive failure: the tungstenite variant, with
/// the I/O error kind or the protocol violation named. Fixed words and numbers
/// only, never frame bytes or key material. The categories follow
/// `stock-stream`'s `session::ws_category`, finer where a receive failure needs
/// it (paper probe 2026-10-12: the notice socket failed with an unnamed
/// receive error right after the subscribe).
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

/// Gets an approval key from `client` and watches the paper notice channel
/// for `window`.
///
/// # Errors
///
/// [`KisError::Approval`]/[`KisError::Transport`] from the approval exchange,
/// [`KisError::HostNotPaper`] and [`KisError::WebSocket`] when the socket
/// cannot be opened or written. A failure while receiving is not an error: the
/// watch comes back with what it saw and [`NoticeWatch::receive_error`].
pub async fn watch_notices(
    client: &mut KisPaperClient,
    hts_id: &SecretString,
    window: Duration,
) -> Result<NoticeWatch, KisError> {
    let approval = client.approval_key().await?;
    let url = host::paper_notice_ws_url();
    host::check_paper_ws_url(&url)?;
    watch_at(&url, &approval, hts_id, client.market(), window).await
}

/// The socket part of [`watch_notices`], against an already checked URL.
pub(crate) async fn watch_at(
    url: &str,
    approval: &ApprovalKey,
    hts_id: &SecretString,
    market: PaperMarket,
    window: Duration,
) -> Result<NoticeWatch, KisError> {
    let (socket, _) = timeout(CONNECT_TIMEOUT, tokio_tungstenite::connect_async(url))
        .await
        .map_err(|_| KisError::WebSocket {
            stage: "connect timed out",
        })?
        .map_err(|_| KisError::WebSocket {
            stage: "connect failed",
        })?;
    let (mut sink, mut stream) = socket.split();
    sink.send(Message::text(subscribe_message(approval, hts_id, market)))
        .await
        .map_err(|_| KisError::WebSocket {
            stage: "sending the subscribe message",
        })?;

    let mut watch = NoticeWatch {
        url: url.to_string(),
        window_secs: window.as_secs(),
        ack: None,
        text_frames: 0,
        pingpongs: 0,
        undecodable: 0,
        undecodable_reasons: Vec::new(),
        notices: Vec::new(),
        closed_by_server: false,
        receive_error: None,
        ended_after_ms: 0,
        last_frame: None,
    };
    let mut cipher: Option<NoticeCipher> = None;
    let started = Instant::now();
    let deadline = started + window;
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            break;
        }
        let message = match timeout(remaining, stream.next()).await {
            Err(_) => break,
            Ok(None) => {
                watch.closed_by_server = true;
                break;
            }
            Ok(Some(Err(error))) => {
                watch.receive_error = Some(receive_error_kind(&error));
                break;
            }
            Ok(Some(Ok(message))) => message,
        };
        let at = millis_since(started);
        let seen = |kind: &'static str| Some(LastFrame { kind, after_ms: at });
        watch.last_frame = seen(match &message {
            Message::Text(_) => "control",
            Message::Ping(_) => "ping",
            Message::Pong(_) => "pong",
            Message::Binary(_) => "binary",
            Message::Close(_) => "close",
            Message::Frame(_) => "frame",
        });
        match message {
            Message::Text(text) => {
                watch.text_frames += 1;
                let raw = text.as_str();
                if is_data_frame(raw) {
                    watch.last_frame = seen("data");
                    match parse_data_frame(raw, cipher.as_ref(), market) {
                        Ok(notices) => watch.notices.extend(notices),
                        Err(error) => note_undecodable(&mut watch, &error),
                    }
                    continue;
                }
                match parse_control_frame(raw) {
                    Ok(ControlFrame::PingPong) => {
                        watch.last_frame = seen("pingpong");
                        sink.send(Message::Pong(Bytes::from(raw.as_bytes().to_vec())))
                            .await
                            .map_err(|_| KisError::WebSocket {
                                stage: "answering PINGPONG",
                            })?;
                        watch.pingpongs += 1;
                    }
                    Ok(ControlFrame::Ack(ack)) => {
                        watch.last_frame = seen("ack");
                        watch.ack = Some(AckSummary {
                            accepted: ack.accepted,
                            msg_cd: ack.msg_cd.clone(),
                            msg: ack.msg.clone(),
                            encrypt: ack.encrypt.clone(),
                            cipher_received: ack.cipher.is_some(),
                        });
                        if ack.cipher.is_some() {
                            cipher = ack.cipher;
                        }
                    }
                    Ok(ControlFrame::Other) => {}
                    Err(error) => {
                        watch.last_frame = seen("undecodable");
                        note_undecodable(&mut watch, &error);
                    }
                }
            }
            Message::Ping(payload) => {
                sink.send(Message::Pong(payload))
                    .await
                    .map_err(|_| KisError::WebSocket {
                        stage: "answering ping",
                    })?;
            }
            Message::Close(_) => {
                watch.closed_by_server = true;
                break;
            }
            Message::Binary(_) | Message::Pong(_) | Message::Frame(_) => {}
        }
    }
    watch.ended_after_ms = millis_since(started);
    let _ = sink.send(Message::Close(None)).await;
    Ok(watch)
}

fn note_undecodable(watch: &mut NoticeWatch, error: &KisError) {
    watch.undecodable += 1;
    let reason = error.to_string();
    if !watch.undecodable_reasons.contains(&reason) {
        watch.undecodable_reasons.push(reason);
    }
}

/// What a supervised notice session reports while it runs ([`run_session`]).
#[derive(Clone, Debug)]
pub enum SessionEvent {
    /// The subscribe acknowledgement: whether KIS accepted it, its code and
    /// its message (`OPSP0017` `ERROR : htsid가잘못되었습니다` for a wrong HTS id,
    /// paper probe 2026-10-12; the server then dropped the socket 19 ms later).
    Subscribed {
        /// `rt_cd == "0"` and the AES material arrived.
        accepted: bool,
        /// `msg_cd`.
        msg_cd: Option<String>,
        /// `msg1`, as KIS sent it (no key material; the caller bounds it).
        msg: Option<String>,
    },
    /// One decoded notice.
    Notice(Box<ExecutionNotice>),
    /// A data line that failed to decrypt or parse (the fixed reason only).
    Undecodable(String),
}

/// Why a supervised session ended without an error.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum SessionEnd {
    /// The server closed the connection.
    ClosedByServer,
    /// `stop` was raised.
    Stopped,
}

/// How often a supervised session looks at its `stop` flag while the socket is
/// quiet.
pub const SESSION_POLL: Duration = Duration::from_millis(500);

/// One supervised execution-notice session for execd: connects to the paper
/// notice socket, subscribes `market`'s notice TR for `hts_id`, answers keepalives, and
/// reports every acknowledgement, notice and undecodable line to `on_event`
/// until the server closes the socket or `stop` is raised. No reconnect here:
/// the caller supervises (and records the gap a reconnect leaves).
///
/// # Errors
///
/// [`KisError::HostNotPaper`] for a URL off the paper host,
/// [`KisError::WebSocket`] when the socket cannot be opened or written, and
/// [`KisError::WebSocketReceive`] (with the failure's category) when it cannot
/// be read.
pub async fn run_session(
    url: &str,
    approval: &ApprovalKey,
    hts_id: &SecretString,
    market: PaperMarket,
    stop: &std::sync::atomic::AtomicBool,
    mut on_event: impl FnMut(SessionEvent),
) -> Result<SessionEnd, KisError> {
    host::check_paper_ws_url(url)?;
    session_at(url, approval, hts_id, market, stop, &mut on_event).await
}

/// The socket part of [`run_session`], against an already checked URL.
pub(crate) async fn session_at(
    url: &str,
    approval: &ApprovalKey,
    hts_id: &SecretString,
    market: PaperMarket,
    stop: &std::sync::atomic::AtomicBool,
    on_event: &mut impl FnMut(SessionEvent),
) -> Result<SessionEnd, KisError> {
    use std::sync::atomic::Ordering;
    let (socket, _) = timeout(CONNECT_TIMEOUT, tokio_tungstenite::connect_async(url))
        .await
        .map_err(|_| KisError::WebSocket {
            stage: "connect timed out",
        })?
        .map_err(|_| KisError::WebSocket {
            stage: "connect failed",
        })?;
    let (mut sink, mut stream) = socket.split();
    sink.send(Message::text(subscribe_message(approval, hts_id, market)))
        .await
        .map_err(|_| KisError::WebSocket {
            stage: "sending the subscribe message",
        })?;
    let mut cipher: Option<NoticeCipher> = None;
    loop {
        if stop.load(Ordering::Acquire) {
            let _ = sink.send(Message::Close(None)).await;
            return Ok(SessionEnd::Stopped);
        }
        let message = match timeout(SESSION_POLL, stream.next()).await {
            Err(_) => continue,
            Ok(None) => return Ok(SessionEnd::ClosedByServer),
            Ok(Some(Err(error))) => {
                return Err(KisError::WebSocketReceive {
                    kind: receive_error_kind(&error),
                });
            }
            Ok(Some(Ok(message))) => message,
        };
        match message {
            Message::Text(text) => {
                let raw = text.as_str();
                if is_data_frame(raw) {
                    match parse_data_frame(raw, cipher.as_ref(), market) {
                        Ok(notices) => {
                            for notice in notices {
                                on_event(SessionEvent::Notice(Box::new(notice)));
                            }
                        }
                        Err(error) => on_event(SessionEvent::Undecodable(error.to_string())),
                    }
                    continue;
                }
                match parse_control_frame(raw) {
                    Ok(ControlFrame::PingPong) => {
                        sink.send(Message::Pong(Bytes::from(raw.as_bytes().to_vec())))
                            .await
                            .map_err(|_| KisError::WebSocket {
                                stage: "answering PINGPONG",
                            })?;
                    }
                    Ok(ControlFrame::Ack(ack)) => {
                        let accepted = ack.accepted && (ack.cipher.is_some() || cipher.is_some());
                        if ack.cipher.is_some() {
                            cipher = ack.cipher;
                        }
                        on_event(SessionEvent::Subscribed {
                            accepted,
                            msg_cd: ack.msg_cd,
                            msg: ack.msg,
                        });
                    }
                    Ok(ControlFrame::Other) => {}
                    Err(error) => on_event(SessionEvent::Undecodable(error.to_string())),
                }
            }
            Message::Ping(payload) => {
                sink.send(Message::Pong(payload))
                    .await
                    .map_err(|_| KisError::WebSocket {
                        stage: "answering ping",
                    })?;
            }
            Message::Close(_) => return Ok(SessionEnd::ClosedByServer),
            Message::Binary(_) | Message::Pong(_) | Message::Frame(_) => {}
        }
    }
}
