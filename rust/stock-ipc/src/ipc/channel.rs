//! Physically separate channel state and bounded, nonblocking outbound admission.

use std::collections::VecDeque;

use crate::error::IpcError;

use super::{
    DecodeEvent, DecoderState, Frame, FrameDecoder, Handshake, Health, MAX_FRAME_BYTES, Session,
    SessionEvent, encode,
};

/// Wire channel discriminator; an adapter binds a separate pipe to each.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Channel {
    /// Runtime/execution control; never discarded on overload.
    Execution,
    /// Surface telemetry; its slow-consumer bound cannot block execution.
    Telemetry,
}

impl Channel {
    /// Stable byte discriminator in the v1 header.
    pub const fn code(self) -> u8 {
        match self {
            Self::Execution => 1,
            Self::Telemetry => 2,
        }
    }

    /// Refuse unknown codes; never route unknown traffic to execution.
    pub fn from_code(code: u8) -> Result<Self, IpcError> {
        match code {
            1 => Ok(Self::Execution),
            2 => Ok(Self::Telemetry),
            _ => Err(IpcError::UnknownChannel { code }),
        }
    }

    /// Payload cap; the fixed header is additional to this bound.
    pub const fn max_frame_bytes(self) -> u32 {
        match self {
            Self::Execution => MAX_FRAME_BYTES[0],
            Self::Telemetry => MAX_FRAME_BYTES[1],
        }
    }
}

mod sealed {
    pub trait Sealed {}
}

/// Sealed type-level channel binding: users cannot define a third channel.
pub trait ChannelKind: sealed::Sealed + Clone + std::fmt::Debug + PartialEq + Eq {
    /// Wire channel owned by this type.
    const CHANNEL: Channel;
}

/// Execution-only decoder/session/queue marker.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Execution;
/// Telemetry-only decoder/session/queue marker.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Telemetry;
impl sealed::Sealed for Execution {}
impl sealed::Sealed for Telemetry {}
impl ChannelKind for Execution {
    const CHANNEL: Channel = Channel::Execution;
}
impl ChannelKind for Telemetry {
    const CHANNEL: Channel = Channel::Telemetry;
}

/// One channel's connection, session and outbound storage. Frame count and the
/// per-frame byte cap bound storage; admission never waits or evicts an entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChannelTransport<C: ChannelKind> {
    decoder: FrameDecoder<C>,
    session: Session<C>,
    outbound: VecDeque<Frame>,
    capacity: usize,
}

impl<C: ChannelKind> ChannelTransport<C> {
    /// Validate capacity, session identity and explicit timeout.
    pub fn new(
        session_id: impl Into<String>,
        capacity: usize,
        half_frame_timeout_ns: i64,
    ) -> Result<Self, IpcError> {
        if capacity == 0 {
            return Err(IpcError::InvalidCapacity);
        }
        Ok(Self {
            decoder: FrameDecoder::new(half_frame_timeout_ns)?,
            session: Session::new(session_id)?,
            outbound: VecDeque::new(),
            capacity,
        })
    }

    /// Read-only state; mutation goes through this channel's admission gates.
    pub fn session(&self) -> &Session<C> {
        &self.session
    }
    /// Read-only incremental decoder for diagnostics.
    pub fn decoder(&self) -> &FrameDecoder<C> {
        &self.decoder
    }
    /// Current queue occupancy.
    pub fn queued(&self) -> usize {
        self.outbound.len()
    }
    /// Independent queue limit.
    pub fn capacity(&self) -> usize {
        self.capacity
    }
    /// Exchange value for this physical channel.
    pub fn handshake(&self) -> Handshake {
        self.session.handshake()
    }

    /// Successful new handshake resets framing only. Queued frames and sequence
    /// watermarks survive; peer ack does not silently erase queued work.
    pub fn connect(&mut self, peer: &Handshake) -> Result<(), IpcError> {
        self.session.connect(peer)?;
        self.decoder.reset();
        Ok(())
    }

    /// Preserve outbound work and sequence history while closing admission.
    pub fn disconnected(&mut self, now_ns: i64) {
        self.session.disconnected(now_ns);
    }

    /// Borrow payload so refusal cannot take ownership or drop producer work.
    /// Queue fullness is `Backpressure` in either channel, with no shared lock,
    /// capacity, sequence allocation or retry loop.
    pub fn enqueue(&mut self, payload: &[u8]) -> Result<u64, IpcError> {
        self.session.require_connected()?;
        if self.outbound.len() == self.capacity {
            return Err(IpcError::Backpressure {
                capacity: self.capacity,
            });
        }
        let frame = self.session.send(payload)?;
        let seq = frame.header().seq;
        self.outbound.push_back(frame);
        Ok(seq)
    }

    /// Hand off encoded bytes to the adapter. It must retain partial-write
    /// offsets/durable replay data until receipt is confirmed by the peer.
    pub fn pop_outbound(&mut self) -> Result<Option<Vec<u8>>, IpcError> {
        self.session.require_connected()?;
        Ok(self.outbound.pop_front().map(|frame| encode(&frame)))
    }

    /// Consumer's durable cumulative inbound ack.
    pub fn ack(&mut self, seq: u64) -> Result<(), IpcError> {
        self.session.ack(seq)
    }
    /// Peer cumulative outbound ack received on the live connection.
    pub fn acknowledge_peer(&mut self, seq: u64) -> Result<(), IpcError> {
        self.session.acknowledge_peer(seq)
    }

    /// Decode/order a whole call atomically. No events from this call escape if
    /// any frame is corrupt, on the wrong channel, or has a sequence gap.
    pub fn push(&mut self, bytes: &[u8], now_ns: i64) -> Vec<SessionEvent> {
        if let Err(reason) = self.session.require_connected() {
            return vec![SessionEvent::Reject(reason)];
        }
        let mut decoder = self.decoder.clone();
        let decoded = decoder.push(bytes, now_ns);
        let mut session = self.session.clone();
        let mut events = Vec::new();
        for event in decoded {
            let event = match event {
                DecodeEvent::Frame(frame) => session.receive(frame),
                DecodeEvent::Reject(reason) => {
                    if decoder.state() == DecoderState::Poisoned {
                        self.session.isolate();
                    }
                    self.decoder = decoder;
                    return vec![SessionEvent::Reject(reason)];
                }
            };
            if let SessionEvent::Reject(reason) = event {
                self.session.isolate();
                self.decoder.isolate();
                return vec![SessionEvent::Reject(reason)];
            }
            events.push(event);
        }
        self.decoder = decoder;
        self.session = session;
        events
    }
}

/// Two independent typed transports; telemetry overload/poisoning never changes
/// execution health or storage. No generic mutable channel map can alias them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Transport {
    execution: ChannelTransport<Execution>,
    telemetry: ChannelTransport<Telemetry>,
}

impl Transport {
    /// Set independent capacities and a caller-specified half-frame timeout.
    pub fn new(
        session_id: impl Into<String>,
        execution_capacity: usize,
        telemetry_capacity: usize,
        half_frame_timeout_ns: i64,
    ) -> Result<Self, IpcError> {
        let session_id = session_id.into();
        Ok(Self {
            execution: ChannelTransport::new(
                session_id.clone(),
                execution_capacity,
                half_frame_timeout_ns,
            )?,
            telemetry: ChannelTransport::new(
                session_id,
                telemetry_capacity,
                half_frame_timeout_ns,
            )?,
        })
    }
    /// Execution connection and its state.
    pub fn execution(&self) -> &ChannelTransport<Execution> {
        &self.execution
    }
    /// Execution mutation, statically unable to access telemetry storage.
    pub fn execution_mut(&mut self) -> &mut ChannelTransport<Execution> {
        &mut self.execution
    }
    /// Telemetry connection and its state.
    pub fn telemetry(&self) -> &ChannelTransport<Telemetry> {
        &self.telemetry
    }
    /// Telemetry mutation, statically unable to access execution storage.
    pub fn telemetry_mut(&mut self) -> &mut ChannelTransport<Telemetry> {
        &mut self.telemetry
    }
    /// Execution health for the runtime/execd consumer; telemetry is diagnostic.
    pub fn health(&self) -> Health {
        self.execution.session.health()
    }
    /// Observe loss of both connections, preserving each first disconnect time.
    pub fn disconnected(&mut self, now_ns: i64) {
        self.execution.disconnected(now_ns);
        self.telemetry.disconnected(now_ns);
    }
}
