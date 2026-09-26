//! Per-channel ordered delivery, explicit replay ambiguity and cumulative acks.

use std::marker::PhantomData;

use serde::{Deserialize, Serialize};

use crate::error::IpcError;

use super::{Channel, ChannelKind, Frame, PROTOCOL_VERSION};

/// Durable correctness watermarks only; no physical connection survives restart.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "SessionCheckpointWire")]
pub struct SessionCheckpoint {
    #[serde(serialize_with = "serialize_checkpoint_channel")]
    channel: Channel,
    session_id: String,
    last_sent_seq: u64,
    last_acked_seq: u64,
    peer_last_acked: u64,
    last_received_seq: u64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SessionCheckpointWire {
    channel: u8,
    session_id: String,
    last_sent_seq: u64,
    last_acked_seq: u64,
    peer_last_acked: u64,
    last_received_seq: u64,
}

impl TryFrom<SessionCheckpointWire> for SessionCheckpoint {
    type Error = IpcError;

    fn try_from(wire: SessionCheckpointWire) -> Result<Self, Self::Error> {
        Self::new(
            Channel::from_code(wire.channel)?,
            wire.session_id,
            wire.last_sent_seq,
            wire.last_acked_seq,
            wire.peer_last_acked,
            wire.last_received_seq,
        )
    }
}

fn serialize_checkpoint_channel<S: serde::Serializer>(
    channel: &Channel,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    serializer.serialize_u8(channel.code())
}

impl SessionCheckpoint {
    /// Persisted channel identity.
    pub fn channel(&self) -> Channel {
        self.channel
    }
    /// Stable logical session identity.
    pub fn session_id(&self) -> &str {
        &self.session_id
    }
    /// Highest allocated outbound sequence.
    pub fn last_sent_seq(&self) -> u64 {
        self.last_sent_seq
    }
    /// Highest durably handled inbound sequence.
    pub fn last_acked_seq(&self) -> u64 {
        self.last_acked_seq
    }
    /// Highest peer-acknowledged outbound sequence.
    pub fn peer_last_acked(&self) -> u64 {
        self.peer_last_acked
    }
    /// Highest contiguous inbound sequence observed.
    pub fn last_received_seq(&self) -> u64 {
        self.last_received_seq
    }

    /// Validate stored high-waters. `u64::MAX` is legal; allocation then stops.
    pub fn new(
        channel: Channel,
        session_id: impl Into<String>,
        last_sent_seq: u64,
        last_acked_seq: u64,
        peer_last_acked: u64,
        last_received_seq: u64,
    ) -> Result<Self, IpcError> {
        let identity = Handshake::new(session_id, last_acked_seq, PROTOCOL_VERSION)?;
        check_ack(0, peer_last_acked, last_sent_seq)?;
        check_ack(0, last_acked_seq, last_received_seq)?;
        Ok(Self {
            channel,
            session_id: identity.session_id,
            last_sent_seq,
            last_acked_seq,
            peer_last_acked,
            last_received_seq,
        })
    }
}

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
    /// Highest inbound sequence this process has delivered (or restored as
    /// already acknowledged). A restored `last_received_seq` above it was seen
    /// by a process that no longer exists, so it is not ackable until it is
    /// re-delivered here (GPT-AUTO-CHECK B-0033).
    delivered_seq: u64,
    replay_through: u64,
    duplicate_count: u64,
    has_connected: bool,
    health: Health,
    channel: PhantomData<C>,
}

impl<C: ChannelKind> Session<C> {
    /// Snapshot transport correctness state for durable storage.
    pub fn checkpoint(&self) -> SessionCheckpoint {
        SessionCheckpoint {
            channel: C::CHANNEL,
            session_id: self.session_id.clone(),
            last_sent_seq: self.last_sent_seq,
            last_acked_seq: self.last_acked_seq,
            peer_last_acked: self.peer_last_acked,
            last_received_seq: self.last_received_seq,
        }
    }

    /// Restore watermarks, requiring a new handshake and idempotency on replay.
    pub fn restore(checkpoint: SessionCheckpoint) -> Result<Self, IpcError> {
        if checkpoint.channel != C::CHANNEL {
            return Err(IpcError::ChannelMismatch {
                expected: C::CHANNEL.code(),
                got: checkpoint.channel.code(),
            });
        }
        let mut session = Self::new(checkpoint.session_id)?;
        session.last_sent_seq = checkpoint.last_sent_seq;
        session.last_acked_seq = checkpoint.last_acked_seq;
        session.peer_last_acked = checkpoint.peer_last_acked;
        session.last_received_seq = checkpoint.last_received_seq;
        // Only what was durably acknowledged survives into this process.
        session.delivered_seq = checkpoint.last_acked_seq;
        // An empty prior connection has no correctness-relevant history.
        session.has_connected = checkpoint.last_sent_seq != 0 || checkpoint.last_received_seq != 0;
        Ok(session)
    }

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
            delivered_seq: 0,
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
        check_ack(self.last_acked_seq, seq, self.delivered_seq)?;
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
        // A reconnect may begin at an already-seen seq, but no later than the
        // first one not durably acknowledged: our handshake told the peer to
        // resend from `last_acked_seq + 1`, and a replay that starts above it
        // would let a cumulative ack cover frames this consumer never handled
        // (GPT-AUTO-CHECK B-0033). After the first frame the new physical
        // stream must be contiguous too. Never skip unseen seqs.
        let first_unacked = self.last_acked_seq.saturating_add(1);
        if self.connection_received_seq == 0
            && seq <= self.last_received_seq
            && seq > first_unacked
        {
            self.isolate();
            return SessionEvent::Reject(IpcError::SequenceGap {
                expected: first_unacked,
                got: seq,
            });
        }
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
        self.delivered_seq = self.delivered_seq.max(seq);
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

#[cfg(test)]
mod checkpoint_tests {
    use super::*;
    use crate::{Execution, Telemetry};

    #[test]
    fn checkpoint_roundtrip_restarts_with_handshake_and_ambiguous_replay() {
        let mut original = Session::<Execution>::new("stable").unwrap();
        original.connect(&original.handshake()).unwrap();
        original.send(b"intent").unwrap();
        original.acknowledge_peer(1).unwrap();
        let frame = Frame::new(Channel::Execution, 1, b"broker feedback").unwrap();
        assert!(matches!(
            original.receive(frame.clone()),
            SessionEvent::Frame(_)
        ));
        original.ack(1).unwrap();
        assert_eq!(
            original.receive(frame.clone()),
            SessionEvent::Duplicate { seq: 1 }
        );

        let checkpoint = original.checkpoint();
        let decoded = decode_fields(checkpoint_fields(&checkpoint)).unwrap();
        assert_eq!(decoded, checkpoint);
        let mut restored = Session::<Execution>::restore(decoded).unwrap();
        assert_eq!(restored.checkpoint(), checkpoint);
        assert_eq!(restored.health(), Health::AwaitingHandshake);
        assert_eq!(restored.connection_received_seq, 0);
        assert_eq!(restored.replay_through, 0);
        assert_eq!(restored.duplicate_count(), 0);
        assert_eq!(
            restored.send(b"before handshake"),
            Err(IpcError::NotConnected)
        );
        restored
            .connect(&Handshake::new("stable", 1, PROTOCOL_VERSION).unwrap())
            .unwrap();
        assert_eq!(
            restored.receive(frame.clone()),
            SessionEvent::AmbiguousReplay { seq: 1, frame }
        );
        assert_eq!(restored.send(b"next").unwrap().header().seq, 2);
    }

    #[test]
    fn unacknowledged_receive_survives_restart_as_ambiguity() {
        let checkpoint = SessionCheckpoint::new(Channel::Execution, "stable", 0, 0, 0, 2).unwrap();
        let mut restored = Session::<Execution>::restore(checkpoint).unwrap();
        restored.connect(&restored.handshake()).unwrap();
        for seq in 1..=2 {
            let frame = Frame::new(Channel::Execution, seq, b"unacked").unwrap();
            assert!(matches!(
                restored.receive(frame),
                SessionEvent::AmbiguousReplay { .. }
            ));
        }
        assert_eq!(restored.last_acked_seq(), 0);
    }

    #[test]
    fn checkpoint_rejects_channel_identity_and_impossible_acks() {
        let cp = SessionCheckpoint::new(Channel::Telemetry, "s", 0, 0, 0, 0).unwrap();
        assert!(matches!(
            Session::<Execution>::restore(cp),
            Err(IpcError::ChannelMismatch { .. })
        ));
        assert_eq!(
            SessionCheckpoint::new(Channel::Execution, " \t\n", 0, 0, 0, 0),
            Err(IpcError::InvalidSessionId)
        );
        assert!(matches!(
            SessionCheckpoint::new(Channel::Execution, "s", 1, 0, 2, 0),
            Err(IpcError::AckBeyondSequence { .. })
        ));
        assert!(matches!(
            SessionCheckpoint::new(Channel::Execution, "s", 0, 2, 0, 1),
            Err(IpcError::AckBeyondSequence { .. })
        ));
    }

    #[test]
    fn wire_rejects_unknown_fields_and_invalid_watermarks() {
        let cp = SessionCheckpoint::new(Channel::Execution, "s", 0, 0, 0, 0).unwrap();
        for (field, value) in [
            ("unexpected", WireValue::Number(0)),
            ("session_id", WireValue::Text("\t".into())),
            ("peer_last_acked", WireValue::Number(1)),
            ("last_acked_seq", WireValue::Number(1)),
            ("last_sent_seq", WireValue::Negative),
            ("channel", WireValue::Number(99)),
        ] {
            let mut bad = checkpoint_fields(&cp);
            bad.retain(|(key, _)| *key != field);
            bad.push((field, value));
            assert!(decode_fields(bad).is_err(), "{field}");
        }
    }

    #[test]
    fn max_watermarks_roundtrip_and_send_never_wraps() {
        let cp = SessionCheckpoint::new(
            Channel::Telemetry,
            "max",
            u64::MAX,
            u64::MAX,
            u64::MAX,
            u64::MAX,
        )
        .unwrap();
        let decoded = decode_fields(checkpoint_fields(&cp)).unwrap();
        let mut session = Session::<Telemetry>::restore(decoded).unwrap();
        session.connect(&session.handshake()).unwrap();
        assert_eq!(session.send(b"exhausted"), Err(IpcError::SequenceExhausted));
        assert_eq!(session.checkpoint(), cp);
        assert!(matches!(
            session.receive(Frame::new(Channel::Telemetry, u64::MAX, b"replay").unwrap()),
            SessionEvent::AmbiguousReplay { seq: u64::MAX, .. }
        ));
    }

    #[test]
    fn zero_checkpoint_does_not_need_empty_connection_history() {
        let mut original = Session::<Telemetry>::new("empty").unwrap();
        original.connect(&original.handshake()).unwrap();
        let mut restored = Session::<Telemetry>::restore(original.checkpoint()).unwrap();
        restored.connect(&restored.handshake()).unwrap();
        assert!(matches!(
            restored.receive(Frame::new(Channel::Telemetry, 1, b"first").unwrap()),
            SessionEvent::Frame(_)
        ));
    }

    // Exercise serde's actual validated/deny_unknown_fields deserializer using
    // its built-in value adapter; stock-ipc intentionally has no JSON dependency.
    enum WireValue {
        Text(String),
        Number(u64),
        Negative,
    }

    impl<'de> serde::de::IntoDeserializer<'de, serde::de::value::Error> for WireValue {
        type Deserializer = Self;
        fn into_deserializer(self) -> Self {
            self
        }
    }

    impl<'de> serde::Deserializer<'de> for WireValue {
        type Error = serde::de::value::Error;
        fn deserialize_any<V: serde::de::Visitor<'de>>(
            self,
            visitor: V,
        ) -> Result<V::Value, Self::Error> {
            match self {
                Self::Text(value) => visitor.visit_string(value),
                Self::Number(value) => visitor.visit_u64(value),
                Self::Negative => visitor.visit_i64(-1),
            }
        }
        serde::forward_to_deserialize_any! {
            bool i8 i16 i32 i64 u8 u16 u32 u64 f32 f64 char str string
            bytes byte_buf option unit unit_struct newtype_struct seq tuple
            tuple_struct map struct enum identifier ignored_any
        }
    }

    fn checkpoint_fields(cp: &SessionCheckpoint) -> Vec<(&'static str, WireValue)> {
        vec![
            ("channel", WireValue::Number(u64::from(cp.channel().code()))),
            ("session_id", WireValue::Text(cp.session_id().into())),
            ("last_sent_seq", WireValue::Number(cp.last_sent_seq())),
            ("last_acked_seq", WireValue::Number(cp.last_acked_seq())),
            ("peer_last_acked", WireValue::Number(cp.peer_last_acked())),
            (
                "last_received_seq",
                WireValue::Number(cp.last_received_seq()),
            ),
        ]
    }

    fn decode_fields(
        fields: Vec<(&str, WireValue)>,
    ) -> Result<SessionCheckpoint, serde::de::value::Error> {
        SessionCheckpoint::deserialize(serde::de::value::MapDeserializer::new(fields.into_iter()))
    }
}
