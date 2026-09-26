//! The KIS realtime websocket session: connect, subscribe, receive, reconnect.
//!
//! ```text
//!  targets (watch)                      events (bounded mpsc)
//!        │                                        ▲
//!        ▼                                        │
//!   ┌──────────────────────────────────────────────────────┐
//!   │ KisWsSession::run                                    │
//!   │   connect ─▶ subscribe diff (gap) ─▶ recv loop       │
//!   │        ▲                               │             │
//!   │        └──── ReconnectTracker ◀────────┘ close/error │
//!   └──────────────────────────────────────────────────────┘
//! ```
//!
//! # What this module decides, and what it does not
//!
//! It owns the socket and nothing else. A received text frame is forwarded
//! verbatim to the event channel; parsing, aggregation and persistence are
//! [`crate::pipeline`]'s. The only frame it answers itself is `PINGPONG`, which
//! is a transport keepalive rather than market data.
//!
//! # A frame is carried, never printed
//!
//! The payload travels as [`RedactedFrame`], whose `Debug` and `Display` are a
//! TR id, a length and a digest. A KIS control acknowledgement can carry
//! `body.output.key` / `iv` (the AES material of the account notice channel),
//! so a derived `Debug` on the event enum would put key material into the first
//! `{:?}` anyone writes — including the one `tracing` writes for a dropped
//! event. [`RedactedFrame::as_str`] is the single way to read the bytes.
//!
//! # Backpressure, never a drop
//!
//! The event channel is bounded ([`IMP-CODE-RULES`] §8 forbids
//! `unbounded_channel`). When it is full the session **waits** and counts the
//! wait in [`SessionMetrics::backpressure_waits`]; it never discards a frame,
//! because a dropped frame is a bar that silently loses volume. If the consumer
//! is gone entirely the session stops with
//! [`StreamError::EventChannelClosed`] rather than reading into a void.
//!
//! # Reconnect policy
//!
//! `1, 2, 4, 8, 16, 30` seconds, then 30 forever ([`plan/S8.md`] §E). The
//! counter resets only after a session that stayed up for
//! [`BackoffPolicy::stable_after`] — resetting on every successful *connect*
//! would turn an accept-then-drop server into a hot loop.
//!
//! # A silent socket is a dead socket
//!
//! TCP does not notice a peer that stopped talking, and the KIS feed sends a
//! `PINGPONG` on its own schedule, so a connection that has delivered nothing
//! for [`SessionConfig::liveness_timeout`] (default 60 s) is closed and
//! reconnected rather than held open. Without that a half-open connection looks
//! healthy while every HOT instrument silently goes unwatched. `connect_async`
//! is likewise bounded by [`SessionConfig::connect_timeout`].
//!
//! # A fresh approval per connection
//!
//! [`ApprovalSource`] is asked for a key on **every** connect, as the Python
//! reference implementation does: an approval key has a lifetime and a
//! reconnect after a long outage must not present a stale one.
//!
//! [`IMP-CODE-RULES`]: https://example.invalid
//! [`plan/S8.md`]: https://example.invalid

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use futures_util::sink::SinkExt;
use futures_util::stream::{SplitSink, StreamExt};
use serde::Serialize;
use tokio::net::TcpStream;
use tokio::sync::{mpsc, watch};
use tokio::time::{Instant, timeout};
use tokio_tungstenite::tungstenite::{Bytes, Message};
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};

use crate::auth::{ApprovalKey, approval_key};
use crate::config::SecretString;
use crate::error::StreamError;

/// Delay between two subscribe requests on one connection.
///
/// KIS drops a client that bursts its subscription set; the Python reference
/// implementation spaces them by 50 ms and that value is carried over.
pub const DEFAULT_SUBSCRIBE_GAP: Duration = Duration::from_millis(50);

/// How long a silent socket is tolerated before the loop takes an idle turn.
///
/// Not a disconnect: the turn exists so a target change is noticed and so the
/// pipeline can advance its staleness clock on a quiet market.
pub const DEFAULT_RECV_TIMEOUT: Duration = Duration::from_secs(5);

/// Reconnect delays in seconds (`plan/S8.md` §E).
pub const DEFAULT_BACKOFF_SECS: [u64; 6] = [1, 2, 4, 8, 16, 30];

/// A session that stayed up this long is treated as healthy, so the next
/// failure starts the ladder from the bottom again.
pub const DEFAULT_STABLE_AFTER: Duration = Duration::from_secs(60);

/// Silence after which an open connection is treated as dead.
///
/// The KIS feed sends a `PINGPONG` keepalive well inside this window even when
/// no instrument prints, so a minute of nothing is a broken connection rather
/// than a quiet market.
pub const DEFAULT_LIVENESS_TIMEOUT: Duration = Duration::from_secs(60);

/// Ceiling on the TCP connect plus websocket handshake.
pub const DEFAULT_CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// `tr_type` of a subscribe request.
pub const TR_TYPE_SUBSCRIBE: &str = "1";
/// `tr_type` of an unsubscribe request.
pub const TR_TYPE_UNSUBSCRIBE: &str = "2";
/// `tr_id` KIS uses for its transport keepalive.
pub const PINGPONG_TR_ID: &str = "PINGPONG";

/// One realtime feed to hold open: a TR id and its key.
///
/// A KR instrument needs two of these (`H0STCNT0` for KRX and `H0NXCNT0` for
/// NXT), which is why the unit of subscription is this pair and not an
/// instrument.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Subscription {
    /// KIS TR id, e.g. `H0STCNT0`.
    pub tr_id: String,
    /// TR key: the 6-digit KRX code, or `D<venue><symbol>` overseas.
    pub tr_key: String,
}

impl Subscription {
    /// Builds a subscription, refusing blank parts.
    pub fn new(
        tr_id: impl Into<String>,
        tr_key: impl Into<String>,
    ) -> Result<Subscription, StreamError> {
        let tr_id = tr_id.into();
        let tr_key = tr_key.into();
        if tr_id.trim().is_empty() || tr_key.trim().is_empty() {
            return Err(StreamError::UnsupportedTarget {
                reason: "tr_id and tr_key must both be non-blank".to_string(),
            });
        }
        Ok(Subscription { tr_id, tr_key })
    }
}

/// Whether a request opens or closes a feed.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum SubscribeAction {
    /// Open the feed (`tr_type = 1`).
    Subscribe,
    /// Close the feed (`tr_type = 2`).
    Unsubscribe,
}

impl SubscribeAction {
    /// The `tr_type` string KIS expects.
    pub const fn tr_type(self) -> &'static str {
        match self {
            SubscribeAction::Subscribe => TR_TYPE_SUBSCRIBE,
            SubscribeAction::Unsubscribe => TR_TYPE_UNSUBSCRIBE,
        }
    }
}

#[derive(Serialize)]
struct PayloadHeader<'a> {
    approval_key: &'a str,
    custtype: &'a str,
    tr_type: &'a str,
    #[serde(rename = "content-type")]
    content_type: &'a str,
}

#[derive(Serialize)]
struct PayloadInput<'a> {
    tr_id: &'a str,
    tr_key: &'a str,
}

#[derive(Serialize)]
struct PayloadBody<'a> {
    input: PayloadInput<'a>,
}

#[derive(Serialize)]
struct SubscribePayload<'a> {
    header: PayloadHeader<'a>,
    body: PayloadBody<'a>,
}

/// Builds the JSON a subscribe/unsubscribe request is sent as.
///
/// Shape and key order are the KIS sample's, as carried by the Python
/// reference implementation: a `header` holding the approval key, `custtype`
/// `P`, the `tr_type` and `content-type: utf-8`, and a `body.input` naming the
/// feed. Key order is pinned by the struct field order, not by a map, so the
/// bytes on the wire are reproducible.
pub fn subscribe_payload(
    approval: &ApprovalKey,
    action: SubscribeAction,
    subscription: &Subscription,
) -> Result<String, StreamError> {
    let payload = SubscribePayload {
        header: PayloadHeader {
            approval_key: approval.expose(),
            custtype: "P",
            tr_type: action.tr_type(),
            content_type: "utf-8",
        },
        body: PayloadBody {
            input: PayloadInput {
                tr_id: &subscription.tr_id,
                tr_key: &subscription.tr_key,
            },
        },
    };
    serde_json::to_string(&payload).map_err(|_| StreamError::Config {
        field: "subscribe payload",
        reason: "could not be serialized".to_string(),
    })
}

/// A frame payload that cannot be printed by accident.
///
/// Holds the text verbatim for the pipeline and renders as
/// `frame(tr=H0STCNT0, len=214, sha=1f4c9a02)` for a human.
#[derive(Clone, PartialEq, Eq)]
pub struct RedactedFrame {
    payload: String,
}

impl RedactedFrame {
    /// Wraps a received payload.
    pub fn new(payload: impl Into<String>) -> RedactedFrame {
        RedactedFrame {
            payload: payload.into(),
        }
    }

    /// The payload. The only read path; every call site is a place the bytes
    /// can escape.
    pub fn as_str(&self) -> &str {
        &self.payload
    }

    /// Bytes in the payload.
    pub fn len(&self) -> usize {
        self.payload.len()
    }

    /// Whether the payload is empty.
    pub fn is_empty(&self) -> bool {
        self.payload.is_empty()
    }

    /// Short digest of the payload, for correlating log lines.
    pub fn digest(&self) -> String {
        crate::short_digest(self.payload.as_bytes())
    }

    /// TR id, read from the wire header only.
    ///
    /// A realtime line is `flag|tr_id|count|payload`; a control acknowledgement
    /// is JSON and is reported as `<json>` rather than parsed, because parsing
    /// it here to print a field is how the rest of the body reaches a log.
    pub fn tr_id(&self) -> &str {
        if self.payload.trim_start().starts_with('{') {
            return "<json>";
        }
        let mut parts = self.payload.splitn(4, '|');
        match (parts.next(), parts.next()) {
            (Some(_flag), Some(tr_id)) if !tr_id.is_empty() => tr_id,
            _ => "<unknown>",
        }
    }
}

impl core::fmt::Debug for RedactedFrame {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(
            f,
            "frame(tr={}, len={}, sha={})",
            self.tr_id(),
            self.len(),
            self.digest()
        )
    }
}

impl core::fmt::Display for RedactedFrame {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        core::fmt::Debug::fmt(self, f)
    }
}

/// Returns the frame verbatim when it is a KIS `PINGPONG` keepalive.
///
/// A realtime data frame is `flag|tr_id|count|payload` and never parses as
/// JSON, so this check is exact rather than heuristic.
pub fn heartbeat_frame(raw: &str) -> Option<&str> {
    let value: serde_json::Value = serde_json::from_str(raw).ok()?;
    let tr_id = value.get("header")?.get("tr_id")?.as_str()?;
    (tr_id == PINGPONG_TR_ID).then_some(raw)
}

/// A KIS acknowledgement of a subscribe/unsubscribe request, reduced to the
/// three fields this crate reads: the feed it names (`header.tr_id`,
/// `header.tr_key` — ours, we sent them), whether it was accepted
/// (`body.rt_cd == "0"`) and the fixed `body.msg_cd`. `msg1` is provider text
/// and the rest of the body can carry key material (`output.key`/`iv`); neither
/// is read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ack {
    /// Feed the acknowledgement names.
    pub subscription: Subscription,
    /// `rt_cd == "0"`.
    pub accepted: bool,
    /// `msg_cd`, when present.
    pub msg_cd: Option<String>,
}

/// Reads a control frame as an [`Ack`]. `None` for market data, a
/// `PINGPONG`, or a control frame that names no feed or carries no `rt_cd`.
pub fn parse_ack(raw: &str) -> Option<Ack> {
    if !raw.trim_start().starts_with('{') {
        return None;
    }
    let value: serde_json::Value = serde_json::from_str(raw).ok()?;
    let text = |parent: &str, name: &str| -> Option<String> {
        value.get(parent)?.get(name)?.as_str().map(str::to_string)
    };
    let tr_id = text("header", "tr_id")?;
    if tr_id == PINGPONG_TR_ID {
        return None;
    }
    let subscription = Subscription::new(tr_id, text("header", "tr_key")?).ok()?;
    let rt_cd = text("body", "rt_cd")?;
    Some(Ack {
        subscription,
        accepted: rt_cd == "0",
        msg_cd: text("body", "msg_cd"),
    })
}

/// What one connection holds, by acknowledgement (GPT-AUTO-CHECK B-0016).
///
/// A request that was **sent** changes nothing here but the pending queue; a
/// feed is held only once KIS accepted its subscribe, and stops being held only
/// once KIS accepted its unsubscribe. A refused unsubscribe therefore leaves
/// the feed held and its slot taken — which is what the server may well still
/// be carrying.
///
/// Acknowledgements are matched to requests per feed in the order the requests
/// went out: the socket is ordered and KIS answers each request once.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WireState {
    held: BTreeSet<Subscription>,
    pending: BTreeMap<Subscription, VecDeque<SubscribeAction>>,
}

impl WireState {
    /// An empty connection.
    pub fn new() -> WireState {
        WireState::default()
    }

    /// Feeds held by acknowledgement.
    pub fn held(&self) -> &BTreeSet<Subscription> {
        &self.held
    }

    /// Requests sent and not yet acknowledged.
    pub fn pending(&self) -> usize {
        self.pending.values().map(VecDeque::len).sum()
    }

    /// Whether the feed will be held once every pending request is answered
    /// as asked.
    fn heading_to_hold(&self, subscription: &Subscription) -> bool {
        match self.pending.get(subscription).and_then(VecDeque::back) {
            Some(SubscribeAction::Subscribe) => true,
            Some(SubscribeAction::Unsubscribe) => false,
            None => self.held.contains(subscription),
        }
    }

    /// The requests that move this connection to `wanted`: unsubscribes, then
    /// subscribes, each sorted. A feed already on its way to the wanted state
    /// is not asked for twice.
    pub fn plan(&self, wanted: &BTreeSet<Subscription>) -> (Vec<Subscription>, Vec<Subscription>) {
        let releases: BTreeSet<Subscription> = self
            .held
            .iter()
            .chain(self.pending.keys())
            .filter(|subscription| {
                !wanted.contains(*subscription) && self.heading_to_hold(subscription)
            })
            .cloned()
            .collect();
        let claims: Vec<Subscription> = wanted
            .iter()
            .filter(|subscription| !self.heading_to_hold(subscription))
            .cloned()
            .collect();
        (releases.into_iter().collect(), claims)
    }

    /// Records a request written to the socket.
    pub fn sent(&mut self, action: SubscribeAction, subscription: &Subscription) {
        self.pending
            .entry(subscription.clone())
            .or_default()
            .push_back(action);
    }

    /// Applies an acknowledgement and returns the request it answers, or
    /// `None` when nothing was pending for that feed (an unsolicited or
    /// duplicate acknowledgement changes nothing).
    pub fn acknowledge(&mut self, ack: &Ack) -> Option<SubscribeAction> {
        let queue = self.pending.get_mut(&ack.subscription)?;
        let action = queue.pop_front()?;
        if queue.is_empty() {
            self.pending.remove(&ack.subscription);
        }
        match (action, ack.accepted) {
            (SubscribeAction::Subscribe, true) => {
                self.held.insert(ack.subscription.clone());
            }
            (SubscribeAction::Unsubscribe, true) => {
                self.held.remove(&ack.subscription);
            }
            // Refused subscribe: never held. Refused unsubscribe: still held.
            (_, false) => {}
        }
        Some(action)
    }
}

/// Where a connection gets its approval key.
///
/// An enum rather than a trait object: there are exactly two cases, and a
/// boxed future in the reconnect path would buy nothing but indirection.
#[derive(Debug)]
pub enum ApprovalSource {
    /// A key supplied by the caller. Used by the golden tests, and by any
    /// caller that already holds one.
    Fixed(ApprovalKey),
    /// Re-issued from KIS on every connect.
    Kis(KisApproval),
}

impl ApprovalSource {
    /// Obtains a key for one connection.
    pub async fn issue(&self) -> Result<ApprovalKey, StreamError> {
        match self {
            ApprovalSource::Fixed(key) => Ok(key.clone()),
            ApprovalSource::Kis(issuer) => issuer.issue().await,
        }
    }
}

/// The live approval exchange. Holds the app key pair for the process
/// lifetime; both are [`SecretString`], so a `{:?}` of this struct is inert.
#[derive(Debug)]
pub struct KisApproval {
    client: reqwest::Client,
    rest_base: String,
    app_key: SecretString,
    app_secret: SecretString,
}

impl KisApproval {
    /// Binds a client and a REST host to one app key pair.
    pub fn new(
        client: reqwest::Client,
        rest_base: impl Into<String>,
        app_key: SecretString,
        app_secret: SecretString,
    ) -> KisApproval {
        KisApproval {
            client,
            rest_base: rest_base.into(),
            app_key,
            app_secret,
        }
    }

    /// Requests one approval key.
    pub async fn issue(&self) -> Result<ApprovalKey, StreamError> {
        approval_key(
            &self.client,
            &self.rest_base,
            &self.app_key,
            &self.app_secret,
        )
        .await
    }
}

/// What the session tells its consumer.
///
/// Deliberately **not** `#[non_exhaustive]`: a new event must break every
/// consumer's `match` so it is handled, not absorbed by a wildcard.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SessionEvent {
    /// The socket is open.
    Connected,
    /// A subscribe or unsubscribe request was sent. Sent is not held: the feed
    /// changes hands only on its [`SessionEvent::Acknowledged`].
    Requested {
        /// Open or close.
        action: SubscribeAction,
        /// Feed the request names.
        subscription: Subscription,
    },
    /// KIS answered a request this connection sent, matched to it by the feed
    /// it names and the order the requests went out in. The acknowledgement
    /// frame itself is also forwarded as a [`SessionEvent::Frame`] first.
    ///
    /// * subscribe accepted — the feed is held from now on;
    /// * subscribe refused — it was never held; the caller degrades the
    ///   instrument and re-plans, the session does not retry by itself;
    /// * unsubscribe accepted — the slot is free from now on;
    /// * unsubscribe refused — the feed is **still held** as far as this
    ///   connection can tell, and its slot is not free. The session closes the
    ///   connection and reconnects, so the new connection holds exactly the
    ///   targets and nothing the server may still be carrying for the old one
    ///   (GPT-AUTO-CHECK B-0016).
    Acknowledged {
        /// The request being answered.
        action: SubscribeAction,
        /// Feed it names.
        subscription: Subscription,
        /// `rt_cd == "0"`.
        accepted: bool,
        /// KIS `msg_cd`, a fixed code vocabulary (`OPSP0000`, …) — never
        /// `msg1`, which is provider text.
        msg_cd: Option<String>,
    },
    /// A market-data frame. The payload is carried, not printable.
    Frame(RedactedFrame),
    /// A `PINGPONG` keepalive was answered.
    Heartbeat,
    /// The receive timeout elapsed with the socket still open.
    Idle,
    /// The connection ended.
    Disconnected {
        /// Category of the ending, never provider text.
        category: String,
    },
    /// A reconnect is scheduled.
    Reconnecting {
        /// 1-based ordinal of the reconnect this delay precedes, within the
        /// current ladder.
        attempt: usize,
        /// Delay before the next connect.
        delay: Duration,
    },
}

/// Counters a supervisor can read while the session runs.
#[derive(Debug, Default)]
pub struct SessionMetrics {
    frames_forwarded: AtomicU64,
    heartbeats: AtomicU64,
    backpressure_waits: AtomicU64,
    connects: AtomicU64,
    reconnects: AtomicU64,
    requests_sent: AtomicU64,
    held: AtomicU64,
    pending: AtomicU64,
    refused: AtomicU64,
}

impl SessionMetrics {
    /// Feeds the open connection holds — acknowledged subscribes, less
    /// acknowledged unsubscribes. `0` while disconnected.
    pub fn held(&self) -> u64 {
        self.held.load(Ordering::Relaxed)
    }

    /// Requests sent on the open connection and not yet acknowledged.
    pub fn pending(&self) -> u64 {
        self.pending.load(Ordering::Relaxed)
    }

    /// Requests KIS refused, over the life of the session.
    pub fn refused(&self) -> u64 {
        self.refused.load(Ordering::Relaxed)
    }

    /// Market-data frames handed to the consumer.
    pub fn frames_forwarded(&self) -> u64 {
        self.frames_forwarded.load(Ordering::Relaxed)
    }

    /// `PINGPONG` frames answered.
    pub fn heartbeats(&self) -> u64 {
        self.heartbeats.load(Ordering::Relaxed)
    }

    /// How often the session had to wait for channel capacity. Non-zero means
    /// the consumer is slower than the feed — nothing was dropped.
    pub fn backpressure_waits(&self) -> u64 {
        self.backpressure_waits.load(Ordering::Relaxed)
    }

    /// Successful connects, including the first.
    pub fn connects(&self) -> u64 {
        self.connects.load(Ordering::Relaxed)
    }

    /// Scheduled reconnects.
    pub fn reconnects(&self) -> u64 {
        self.reconnects.load(Ordering::Relaxed)
    }

    /// Subscribe and unsubscribe requests written to the socket.
    pub fn requests_sent(&self) -> u64 {
        self.requests_sent.load(Ordering::Relaxed)
    }

    fn bump(counter: &AtomicU64) {
        counter.fetch_add(1, Ordering::Relaxed);
    }
}

/// Reconnect ladder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BackoffPolicy {
    steps: Vec<Duration>,
    stable_after: Duration,
}

impl BackoffPolicy {
    /// Builds a ladder. The step list must be non-empty; the last step repeats
    /// forever, which is what bounds the delay.
    pub fn new(steps: Vec<Duration>, stable_after: Duration) -> Result<BackoffPolicy, StreamError> {
        if steps.is_empty() {
            return Err(StreamError::Config {
                field: "backoff steps",
                reason: "must contain at least one delay".to_string(),
            });
        }
        Ok(BackoffPolicy {
            steps,
            stable_after,
        })
    }

    /// `1, 2, 4, 8, 16, 30` seconds with a 60 s stability window.
    pub fn kis_default() -> BackoffPolicy {
        BackoffPolicy {
            steps: DEFAULT_BACKOFF_SECS
                .iter()
                .map(|secs| Duration::from_secs(*secs))
                .collect(),
            stable_after: DEFAULT_STABLE_AFTER,
        }
    }

    /// Delay for a 0-based attempt index, saturating at the last step.
    pub fn delay(&self, attempt: usize) -> Duration {
        let index = attempt.min(self.steps.len() - 1);
        self.steps[index]
    }

    /// How long a connection must last to be called stable.
    pub const fn stable_after(&self) -> Duration {
        self.stable_after
    }
}

/// Where the ladder currently stands.
///
/// Split out of the async loop so the sequence is testable without a socket:
/// this is the whole reconnect *policy*, and [`KisWsSession`] only sleeps for
/// what it returns.
#[derive(Clone, Debug)]
pub struct ReconnectTracker {
    policy: BackoffPolicy,
    attempt: usize,
}

impl ReconnectTracker {
    /// Starts at the bottom of the ladder.
    pub fn new(policy: BackoffPolicy) -> ReconnectTracker {
        ReconnectTracker { policy, attempt: 0 }
    }

    /// Delay to wait after a connection that lasted `session_duration`.
    ///
    /// A session at or beyond [`BackoffPolicy::stable_after`] resets the ladder
    /// **before** the delay is taken, so a long-lived connection that finally
    /// drops reconnects in one second.
    pub fn next_delay(&mut self, session_duration: Duration) -> Duration {
        if session_duration >= self.policy.stable_after {
            self.attempt = 0;
        }
        let delay = self.policy.delay(self.attempt);
        self.attempt = self.attempt.saturating_add(1);
        delay
    }

    /// Attempts taken since the last reset.
    pub const fn attempt(&self) -> usize {
        self.attempt
    }
}

/// Everything the session needs that is not a credential.
#[derive(Clone, Debug)]
pub struct SessionConfig {
    /// `ws://` endpoint ([`crate::config::KisEnv::ws_url`], or a test server).
    pub ws_url: String,
    /// Delay between two subscription requests.
    pub subscribe_gap: Duration,
    /// Silence tolerated before an idle turn.
    pub recv_timeout: Duration,
    /// Silence after which the connection is considered dead and reconnected.
    pub liveness_timeout: Duration,
    /// Ceiling on connect plus handshake.
    pub connect_timeout: Duration,
    /// Reconnect ladder.
    pub backoff: BackoffPolicy,
}

impl SessionConfig {
    /// Defaults for a KIS endpoint.
    pub fn new(ws_url: impl Into<String>) -> Result<SessionConfig, StreamError> {
        let ws_url = ws_url.into();
        if ws_url.trim().is_empty() {
            return Err(StreamError::Config {
                field: "ws_url",
                reason: "must not be blank".to_string(),
            });
        }
        Ok(SessionConfig {
            ws_url,
            subscribe_gap: DEFAULT_SUBSCRIBE_GAP,
            recv_timeout: DEFAULT_RECV_TIMEOUT,
            liveness_timeout: DEFAULT_LIVENESS_TIMEOUT,
            connect_timeout: DEFAULT_CONNECT_TIMEOUT,
            backoff: BackoffPolicy::kis_default(),
        })
    }
}

/// Why one connection ended.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Outcome {
    /// The caller asked the session to stop.
    Shutdown,
    /// The connection ended and a reconnect is due.
    Closed(String),
}

type WsSink = SplitSink<WebSocketStream<MaybeTlsStream<TcpStream>>, Message>;

/// The websocket session.
#[derive(Debug)]
pub struct KisWsSession {
    config: SessionConfig,
    approval: ApprovalSource,
    metrics: Arc<SessionMetrics>,
}

impl KisWsSession {
    /// Binds a config to an approval source.
    pub fn new(config: SessionConfig, approval: ApprovalSource) -> KisWsSession {
        KisWsSession {
            config,
            approval,
            metrics: Arc::new(SessionMetrics::default()),
        }
    }

    /// Shared counters; clone before `run` consumes the session.
    pub fn metrics(&self) -> Arc<SessionMetrics> {
        Arc::clone(&self.metrics)
    }

    /// Runs until `shutdown` flips to `true` or a channel owner disappears.
    ///
    /// `targets` is the live subscription set: every change is applied to the
    /// open connection as a diff, so an instrument that stays HOT is never
    /// re-subscribed and never loses a tick to a reconnect.
    pub async fn run(
        self,
        mut targets: watch::Receiver<Vec<Subscription>>,
        events: mpsc::Sender<SessionEvent>,
        mut shutdown: watch::Receiver<bool>,
    ) -> Result<(), StreamError> {
        let mut tracker = ReconnectTracker::new(self.config.backoff.clone());
        loop {
            if *shutdown.borrow() {
                return Ok(());
            }
            let wanted = targets.borrow().clone();
            if wanted.is_empty() {
                // Nothing is HOT: hold the socket closed rather than keeping an
                // empty subscription open, and wake on the next change.
                tokio::select! {
                    changed = shutdown.changed() => {
                        if changed.is_err() {
                            return Ok(());
                        }
                    }
                    changed = targets.changed() => {
                        if changed.is_err() {
                            return Ok(());
                        }
                    }
                }
                continue;
            }

            let started = Instant::now();
            let outcome = self
                .serve_once(&mut targets, &events, &mut shutdown, wanted)
                .await;
            let lifetime = started.elapsed();

            let category = match outcome {
                Ok(Outcome::Shutdown) => return Ok(()),
                Ok(Outcome::Closed(category)) => category,
                Err(StreamError::EventChannelClosed) => {
                    return Err(StreamError::EventChannelClosed);
                }
                // A refused or unobtainable approval is a credential problem,
                // not a transport blip: retrying it on a ladder would hammer
                // the auth endpoint and hide the misconfiguration.
                Err(
                    err @ (StreamError::ApprovalStatus { .. }
                    | StreamError::ApprovalMissingKey
                    | StreamError::ApprovalTransport { .. }),
                ) => return Err(err),
                Err(err) => err.code().to_string(),
            };
            tracing::warn!(category = %category, "kis websocket disconnected");
            self.emit(&events, SessionEvent::Disconnected { category })
                .await?;

            let delay = tracker.next_delay(lifetime);
            // Reported after the ladder moved, so `attempt` is the ordinal of
            // the reconnect this delay precedes (1 = the first retry).
            let attempt = tracker.attempt();
            SessionMetrics::bump(&self.metrics.reconnects);
            tracing::info!(
                attempt,
                delay_ms = delay.as_millis() as u64,
                "reconnect scheduled"
            );
            self.emit(&events, SessionEvent::Reconnecting { attempt, delay })
                .await?;

            tokio::select! {
                () = tokio::time::sleep(delay) => {}
                changed = shutdown.changed() => {
                    // Either the owner asked to stop or it is gone; both end the run.
                    let _ = changed;
                    return Ok(());
                }
            }
        }
    }

    async fn serve_once(
        &self,
        targets: &mut watch::Receiver<Vec<Subscription>>,
        events: &mpsc::Sender<SessionEvent>,
        shutdown: &mut watch::Receiver<bool>,
        wanted: Vec<Subscription>,
    ) -> Result<Outcome, StreamError> {
        let approval = self.approval.issue().await?;
        let (socket, _response) = timeout(
            self.config.connect_timeout,
            tokio_tungstenite::connect_async(self.config.ws_url.as_str()),
        )
        .await
        .map_err(|_| StreamError::WebSocket {
            category: "connect timed out".to_string(),
        })?
        .map_err(|err| StreamError::WebSocket {
            category: ws_category(&err),
        })?;
        SessionMetrics::bump(&self.metrics.connects);
        tracing::info!(url = %self.config.ws_url, "kis websocket connected");
        self.emit(events, SessionEvent::Connected).await?;

        let (mut sink, mut source) = socket.split();
        // A fresh connection holds nothing, whatever the previous one held.
        let mut wire = WireState::new();
        self.publish_wire(&wire);
        let mut last_inbound = Instant::now();
        let outcome = self
            .connected_loop(
                &approval,
                &mut sink,
                &mut source,
                &mut wire,
                targets,
                events,
                shutdown,
                wanted,
                &mut last_inbound,
            )
            .await;
        self.publish_wire(&WireState::new());
        outcome
    }

    #[allow(clippy::too_many_arguments)]
    async fn connected_loop(
        &self,
        approval: &ApprovalKey,
        sink: &mut WsSink,
        source: &mut futures_util::stream::SplitStream<WebSocketStream<MaybeTlsStream<TcpStream>>>,
        wire: &mut WireState,
        targets: &mut watch::Receiver<Vec<Subscription>>,
        events: &mpsc::Sender<SessionEvent>,
        shutdown: &mut watch::Receiver<bool>,
        wanted: Vec<Subscription>,
        last_inbound: &mut Instant,
    ) -> Result<Outcome, StreamError> {
        self.apply_targets(approval, sink, wire, &wanted, events)
            .await?;

        loop {
            tokio::select! {
                biased;

                changed = shutdown.changed() => {
                    let _ = changed;
                    return Ok(Outcome::Shutdown);
                }

                changed = targets.changed() => {
                    if changed.is_err() {
                        return Ok(Outcome::Shutdown);
                    }
                    let wanted = targets.borrow().clone();
                    self.apply_targets(approval, sink, wire, &wanted, events).await?;
                }

                received = timeout(self.config.recv_timeout, source.next()) => {
                    match received {
                        Err(_elapsed) => {
                            if last_inbound.elapsed() >= self.config.liveness_timeout {
                                // TCP has not noticed; we have. A half-open
                                // connection leaves every HOT instrument
                                // unwatched while looking healthy.
                                return Ok(Outcome::Closed("liveness timeout".to_string()));
                            }
                            self.emit(events, SessionEvent::Idle).await?;
                        }
                        Ok(None) => {
                            return Ok(Outcome::Closed("stream ended".to_string()));
                        }
                        Ok(Some(Err(err))) => {
                            return Ok(Outcome::Closed(ws_category(&err)));
                        }
                        Ok(Some(Ok(message))) => {
                            *last_inbound = Instant::now();
                            if let Some(outcome) =
                                self.handle_message(message, sink, wire, events).await?
                            {
                                return Ok(outcome);
                            }
                        }
                    }
                }
            }
        }
    }

    /// Mirrors a connection's wire state into the shared gauges.
    fn publish_wire(&self, wire: &WireState) {
        self.metrics
            .held
            .store(wire.held().len() as u64, Ordering::Relaxed);
        self.metrics
            .pending
            .store(wire.pending() as u64, Ordering::Relaxed);
    }

    /// Returns `Some` when the connection is over.
    async fn handle_message(
        &self,
        message: Message,
        sink: &mut WsSink,
        wire: &mut WireState,
        events: &mpsc::Sender<SessionEvent>,
    ) -> Result<Option<Outcome>, StreamError> {
        match message {
            Message::Text(text) => {
                let raw = text.as_str();
                if heartbeat_frame(raw).is_some() {
                    let echo = Bytes::from(raw.as_bytes().to_vec());
                    sink.send(Message::Pong(echo))
                        .await
                        .map_err(|err| StreamError::WebSocket {
                            category: ws_category(&err),
                        })?;
                    SessionMetrics::bump(&self.metrics.heartbeats);
                    self.emit(events, SessionEvent::Heartbeat).await?;
                    return Ok(None);
                }
                SessionMetrics::bump(&self.metrics.frames_forwarded);
                self.emit(events, SessionEvent::Frame(RedactedFrame::new(raw)))
                    .await?;
                let Some(ack) = parse_ack(raw) else {
                    return Ok(None);
                };
                let Some(action) = wire.acknowledge(&ack) else {
                    // Nothing pending for that feed: not an answer to us.
                    return Ok(None);
                };
                self.publish_wire(wire);
                if !ack.accepted {
                    SessionMetrics::bump(&self.metrics.refused);
                }
                self.emit(
                    events,
                    SessionEvent::Acknowledged {
                        action,
                        subscription: ack.subscription.clone(),
                        accepted: ack.accepted,
                        msg_cd: ack.msg_cd.clone(),
                    },
                )
                .await?;
                if action == SubscribeAction::Unsubscribe && !ack.accepted {
                    // The slot is not known to be free, so nothing this
                    // connection says about its capacity can be trusted. A new
                    // connection starts from nothing held.
                    tracing::warn!(
                        tr_id = %ack.subscription.tr_id,
                        tr_key = %ack.subscription.tr_key,
                        "KIS refused an unsubscribe; reconnecting to a known wire state"
                    );
                    return Ok(Some(Outcome::Closed("unsubscribe refused".to_string())));
                }
                Ok(None)
            }
            Message::Ping(payload) => {
                sink.send(Message::Pong(payload))
                    .await
                    .map_err(|err| StreamError::WebSocket {
                        category: ws_category(&err),
                    })?;
                Ok(None)
            }
            Message::Close(_) => Ok(Some(Outcome::Closed("server sent close".to_string()))),
            // A binary frame, a pong or a raw frame is not market data on this
            // feed. It is counted by neither path and deliberately not turned
            // into an event: inventing a `Frame` out of it would hand the
            // pipeline bytes it cannot parse.
            Message::Binary(_) | Message::Pong(_) | Message::Frame(_) => Ok(None),
        }
    }

    async fn apply_targets(
        &self,
        approval: &ApprovalKey,
        sink: &mut WsSink,
        wire: &mut WireState,
        wanted: &[Subscription],
        events: &mpsc::Sender<SessionEvent>,
    ) -> Result<(), StreamError> {
        let wanted: BTreeSet<Subscription> = wanted.iter().cloned().collect();
        // Releases first: a slot freed before a new claim asks for it is the
        // difference between a diff that fits under the KIS cap and one that
        // does not. What is held or pending is the connection's by
        // acknowledgement ([`WireState`]), never by what was sent.
        let (removals, additions) = wire.plan(&wanted);

        for subscription in removals {
            self.send_request(
                approval,
                sink,
                SubscribeAction::Unsubscribe,
                &subscription,
                events,
            )
            .await?;
            wire.sent(SubscribeAction::Unsubscribe, &subscription);
            self.publish_wire(wire);
        }
        for subscription in additions {
            self.send_request(
                approval,
                sink,
                SubscribeAction::Subscribe,
                &subscription,
                events,
            )
            .await?;
            wire.sent(SubscribeAction::Subscribe, &subscription);
            self.publish_wire(wire);
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    async fn send_request(
        &self,
        approval: &ApprovalKey,
        sink: &mut WsSink,
        action: SubscribeAction,
        subscription: &Subscription,
        events: &mpsc::Sender<SessionEvent>,
    ) -> Result<(), StreamError> {
        let payload = subscribe_payload(approval, action, subscription)?;
        sink.send(Message::text(payload))
            .await
            .map_err(|err| StreamError::WebSocket {
                category: ws_category(&err),
            })?;
        SessionMetrics::bump(&self.metrics.requests_sent);
        tracing::debug!(
            tr_id = %subscription.tr_id,
            tr_key = %subscription.tr_key,
            tr_type = action.tr_type(),
            "subscription request sent"
        );
        self.emit(
            events,
            SessionEvent::Requested {
                action,
                subscription: subscription.clone(),
            },
        )
        .await?;
        tokio::time::sleep(self.config.subscribe_gap).await;
        Ok(())
    }

    /// Sends an event, waiting for capacity rather than dropping it.
    async fn emit(
        &self,
        events: &mpsc::Sender<SessionEvent>,
        event: SessionEvent,
    ) -> Result<(), StreamError> {
        match events.try_send(event) {
            Ok(()) => Ok(()),
            Err(mpsc::error::TrySendError::Full(event)) => {
                SessionMetrics::bump(&self.metrics.backpressure_waits);
                events
                    .send(event)
                    .await
                    .map_err(|_| StreamError::EventChannelClosed)
            }
            Err(mpsc::error::TrySendError::Closed(_)) => Err(StreamError::EventChannelClosed),
        }
    }
}

/// Collapses a tungstenite error into one of this crate's own category
/// strings.
///
/// Deliberately lossy: `tungstenite::Error::Http` renders the response body and
/// `Error::Url` renders the URL, and neither belongs in a log next to a
/// credential exchange. The variant name is enough to act on; the detail lives
/// in the reconnect behaviour, not in the text.
pub fn ws_category(error: &tokio_tungstenite::tungstenite::Error) -> String {
    use tokio_tungstenite::tungstenite::Error;
    match error {
        Error::ConnectionClosed => "connection closed",
        Error::AlreadyClosed => "already closed",
        Error::Io(_) => "io",
        Error::Tls(_) => "tls",
        Error::Capacity(_) => "capacity",
        Error::Protocol(_) => "protocol",
        Error::WriteBufferFull(_) => "write buffer full",
        Error::Utf8(_) => "invalid utf-8",
        Error::AttackAttempt => "attack attempt",
        Error::Url(_) => "url",
        Error::Http(_) => "http handshake",
        Error::HttpFormat(_) => "http format",
    }
    .to_string()
}
