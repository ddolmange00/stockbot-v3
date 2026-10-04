//! The execution-notice websocket (feature `net`): one connection, one
//! `H0STCNI9` subscription, a bounded watch window.
//!
//! This is the probe's observation tool, not a supervised session: no
//! reconnect, no backpressure channel. It answers `PINGPONG` with a pong of the
//! same bytes (as `stock-stream`'s session and `kis_auth.py:698-701` do) and
//! answers a websocket ping. The supervised notice session that feeds execd's
//! UNKNOWN recovery belongs to U3.

use std::time::Duration;

use futures_util::sink::SinkExt;
use futures_util::stream::StreamExt;
use serde::Serialize;
use tokio::time::{Instant, timeout};
use tokio_tungstenite::tungstenite::{Bytes, Message};

use crate::error::KisError;
use crate::host;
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
}

/// Gets an approval key from `client` and watches the paper notice channel
/// for `window`.
///
/// # Errors
///
/// [`KisError::Approval`]/[`KisError::Transport`] from the approval exchange,
/// [`KisError::HostNotPaper`] and [`KisError::WebSocket`] when the socket
/// cannot be opened or written.
pub async fn watch_notices(
    client: &mut KisPaperClient,
    hts_id: &SecretString,
    window: Duration,
) -> Result<NoticeWatch, KisError> {
    let approval = client.approval_key().await?;
    let url = host::paper_notice_ws_url();
    host::check_paper_ws_url(&url)?;
    watch_at(&url, &approval, hts_id, window).await
}

/// The socket part of [`watch_notices`], against an already checked URL.
pub(crate) async fn watch_at(
    url: &str,
    approval: &ApprovalKey,
    hts_id: &SecretString,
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
    sink.send(Message::text(subscribe_message(approval, hts_id)))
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
    };
    let mut cipher: Option<NoticeCipher> = None;
    let deadline = Instant::now() + window;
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
            Ok(Some(Err(_))) => {
                return Err(KisError::WebSocket { stage: "receiving" });
            }
            Ok(Some(Ok(message))) => message,
        };
        match message {
            Message::Text(text) => {
                watch.text_frames += 1;
                let raw = text.as_str();
                if is_data_frame(raw) {
                    match parse_data_frame(raw, cipher.as_ref()) {
                        Ok(notices) => watch.notices.extend(notices),
                        Err(error) => note_undecodable(&mut watch, &error),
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
                        watch.pingpongs += 1;
                    }
                    Ok(ControlFrame::Ack(ack)) => {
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
                    Err(error) => note_undecodable(&mut watch, &error),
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
