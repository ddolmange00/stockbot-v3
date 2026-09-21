//! Per-channel ordered delivery, explicit replay ambiguity and cumulative acks.

use std::marker::PhantomData;

use serde::{Deserialize, Serialize};

use crate::error::IpcError;

use super::{ChannelKind, Frame, PROTOCOL_VERSION};

/// Validated reconnect exchange. Deserialization rejects unknown fields too.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "HandshakeWire")]
pub struct Handshake {
    session_id: String,
    last_acked_seq: u64,
    protocol_version: u16,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct HandshakeWire {
    session_id: String,
    last_acked_seq: u64,
    protocol_version: u16,
}

impl TryFrom<HandshakeWire> for Handshake {
    type Error = IpcError;

    fn try_from(wire: HandshakeWire) -> Result<Self, Self::Error> {
        Self::new(wire.session_id, wire.last_acked_seq, wire.protocol_version)
    }
}

impl Handshake {
    /// Validate identity/version. Sequence zero means nothing acknowledged yet.
    pub fn new(
        session_id: impl Into<String>,
        last_acked_seq: u64,
        protocol_version: u16,
    ) -> Result<Self, IpcError> {
        let session_id = session_id.into();
        if session_id.trim().is_empty() {
            return Err(IpcError::InvalidSessionId);
        }
        if protocol_version != PROTOCOL_VERSION {
            return Err(IpcError::VersionMismatch {
                expected: PROTOCOL_VERSION,
                got: protocol_version,
            });
        }
        Ok(Self {
            session_id,
            last_acked_seq,
            protocol_version,
        })
    }

    /// Shared stable session identity, scoped independently to each channel.
    pub fn session_id(&self) -> &str {
        &self.session_id
    }
    /// Highest contiguous inbound sequence durably handled by the sender.
    pub fn last_acked_seq(&self) -> u64 {
        self.last_acked_seq
    }
    /// Validated protocol version.
    pub fn protocol_version(&self) -> u16 {
        self.protocol_version
    }
}

/// Observable connection fact; risk policy is outside this module.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Health {
    /// Initial state: a handshake is required before admitting work.
    AwaitingHandshake,
    /// Authenticated adapter has completed the session exchange.
    Connected,
    /// Disconnection with the first caller-supplied observation time retained.
    Disconnected {
        /// Injected nanosecond timestamp.
        since: i64,
    },
    /// Protocol violation; explicit new connection/handshake required.
    Isolated,
}

/// Session outcomes, preserving ambiguous payloads for consumer ledger checks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SessionEvent {
    /// New in-order transport message. Still requires domain/semantic validation.
    Frame(Frame),
    /// Replayed after reconnect: never an ordinary delivery or implicit ack.
    AmbiguousReplay {
        /// Sequence requiring idempotency reconciliation.
        seq: u64,
        /// Retained opaque bytes for the consumer's IN-0053 ledger check.
        frame: Frame,
    },
    /// Already seen in this connection; dropped and counted.
    Duplicate {
        /// Evidence reference is this sequence together with session/channel.
        seq: u64,
    },
    /// Rejected without delivering any payload.
    Reject(IpcError),
}

/// Independent duplex sequence/ack state for one typed channel.
///
/// `last_sent_seq` counts frames allocated to the outbound handoff, not confirmed
/// remote receipt. `last_acked_seq` is the consumer's durable inbound high-water
/// mark, advertised in our handshake; `peer_last_acked` acknowledges our outbound
/// direction. Receive high-water is separate, so acking undelivered data fails.
/// On reconnect both previously received data (including lost acknowledgements)
/// and seq <= peer_last_acked are conservatively classified as ambiguous.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Session<C: ChannelKind> {
    session_id: String,
    last_sent_seq: u64,
    last_acked_seq: u64,
    peer_last_acked: u64,
    last_received_seq: u64,
    connection_received_seq: u64,
    replay_through: u64,
    duplicate_count: u64,
    has_connected: bool,
    health: Health,
    channel: PhantomData<C>,
}

impl<C: ChannelKind> Session<C> {
    /// A new logical session starts with zero watermarks and no connection.
    pub fn new(session_id: impl Into<String>) -> Result<Self, IpcError> {
        let handshake = Handshake::new(session_id, 0, PROTOCOL_VERSION)?;
        Ok(Self {
            session_id: handshake.session_id,
            last_sent_seq: 0,
            last_acked_seq: 0,
            peer_last_acked: 0,
            last_received_seq: 0,
            connection_received_seq: 0,
            replay_through: 0,
            duplicate_count: 0,
            has_connected: false,
            health: Health::AwaitingHandshake,
            channel: PhantomData,
        })
    }

    /// Stable retained logical identity.
    pub fn session_id(&self) -> &str {
        &self.session_id
    }
    /// Highest locally allocated outbound sequence.
    pub fn last_sent_seq(&self) -> u64 {
        self.last_sent_seq
    }
    /// Highest consumer-acknowledged inbound sequence.
    pub fn last_acked_seq(&self) -> u64 {
        self.last_acked_seq
    }
    /// Highest outbound sequence acknowledged by the peer.
    pub fn peer_last_acked(&self) -> u64 {
        self.peer_last_acked
    }
    /// Highest contiguous inbound sequence observed, including ambiguity.
    pub fn last_received_seq(&self) -> u64 {
        self.last_received_seq
    }
    /// Dropped duplicates, saturating at u64::MAX rather than wrapping.
    pub fn duplicate_count(&self) -> u64 {
        self.duplicate_count
    }
    /// Current connection fact.
    pub fn health(&self) -> Health {
        self.health
    }

    /// Our exchange value, usable before connecting or after disconnecting.
    pub fn handshake(&self) -> Handshake {
        Handshake {
            session_id: self.session_id.clone(),
            last_acked_seq: self.last_acked_seq,
            protocol_version: PROTOCOL_VERSION,
        }
    }

    /// Validate a new connection's exchange before changing any state.
    /// A live connection cannot restart its duplicate/replay window.
    pub fn connect(&mut self, peer: &Handshake) -> Result<(), IpcError> {
        if peer.session_id != self.session_id {
            return Err(IpcError::SessionMismatch);
        }
        if self.health == Health::Connected {
            return Err(IpcError::AlreadyConnected);
        }
        check_ack(
            self.peer_last_acked,
            peer.last_acked_seq,
            self.last_sent_seq,
        )?;
        self.peer_last_acked = peer.last_acked_seq;
        self.replay_through = if self.has_connected {
            self.last_received_seq.max(self.peer_last_acked)
        } else {
            0
        };
        self.connection_received_seq = 0;
        self.has_connected = true;
        self.health = Health::Connected;
        Ok(())
    }

    /// Record disconnect without resetting identity, acks or sequence allocation.
    pub fn disconnected(&mut self, now_ns: i64) {
        if !matches!(self.health, Health::Disconnected { .. }) {
            self.health = Health::Disconnected { since: now_ns };
        }
    }

    pub(super) fn isolate(&mut self) {
        self.health = Health::Isolated;
    }

    pub(super) fn require_connected(&self) -> Result<(), IpcError> {
        match self.health {
            Health::Connected => Ok(()),
            Health::Isolated => Err(IpcError::ConnectionIsolated),
            _ => Err(IpcError::NotConnected),
        }
    }

    /// Allocate a strictly increasing sequence, then copy a validated payload.
    /// Err leaves all watermarks unchanged; sequence exhaustion never wraps.
    pub fn send(&mut self, payload: &[u8]) -> Result<Frame, IpcError> {
        self.require_connected()?;
        let seq = self
            .last_sent_seq
            .checked_add(1)
            .ok_or(IpcError::SequenceExhausted)?;
        let frame = Frame::new(C::CHANNEL, seq, payload)?;
        self.last_sent_seq = seq;
        Ok(frame)
    }

    /// Cumulative inbound ack, only after consumer validation/persistence.
    /// Acking ambiguity asserts its idempotency check has finished.
    pub fn ack(&mut self, seq: u64) -> Result<(), IpcError> {
        self.require_connected()?;
        check_ack(self.last_acked_seq, seq, self.last_received_seq)?;
        self.last_acked_seq = seq;
        Ok(())
    }

    /// Apply a live cumulative acknowledgement from the peer.
    pub fn acknowledge_peer(&mut self, seq: u64) -> Result<(), IpcError> {
        self.require_connected()?;
        check_ack(self.peer_last_acked, seq, self.last_sent_seq)?;
        self.peer_last_acked = seq;
        Ok(())
    }

    /// Enforce receive order. Fatal rejects change only isolation; duplicates
    /// change only their counter. No payload-content deduplication is performed.
    pub fn receive(&mut self, frame: Frame) -> SessionEvent {
        if let Err(reason) = self.require_connected() {
            return SessionEvent::Reject(reason);
        }
        if frame.header().channel != C::CHANNEL {
            self.isolate();
            return SessionEvent::Reject(IpcError::ChannelMismatch {
                expected: C::CHANNEL.code(),
                got: frame.header().channel.code(),
            });
        }
        let seq = frame.header().seq;
        if seq <= self.connection_received_seq {
            self.duplicate_count = self.duplicate_count.saturating_add(1);
            return SessionEvent::Duplicate { seq };
        }
        // A reconnect may begin at any already-seen seq; after its first frame,
        // the new physical stream must be contiguous too. Never skip unseen seqs.
        let starting_replay = self.connection_received_seq == 0 && seq <= self.last_received_seq;
        let base = if self.connection_received_seq == 0 {
            self.last_received_seq
        } else {
            self.connection_received_seq
        };
        if !starting_replay {
            let Some(expected) = base.checked_add(1) else {
                self.isolate();
                return SessionEvent::Reject(IpcError::SequenceExhausted);
            };
            if seq != expected {
                self.isolate();
                return SessionEvent::Reject(IpcError::SequenceGap { expected, got: seq });
            }
        }
        self.connection_received_seq = seq;
        self.last_received_seq = self.last_received_seq.max(seq);
        if seq <= self.replay_through {
            SessionEvent::AmbiguousReplay { seq, frame }
        } else {
            SessionEvent::Frame(frame)
        }
    }
}

fn check_ack(previous: u64, got: u64, last: u64) -> Result<(), IpcError> {
    if got < previous {
        return Err(IpcError::AckRegression { previous, got });
    }
    if got > last {
        return Err(IpcError::AckBeyondSequence { last, got });
    }
    Ok(())
}
