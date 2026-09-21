//! Length-prefixed, bounded framing with transactional incremental decoding.

use std::marker::PhantomData;

use crate::error::IpcError;

use super::channel::{Channel, ChannelKind};

/// Version of this transport layout (distinct from protobuf schema decoding).
pub const PROTOCOL_VERSION: u16 = 1;
/// Maximum payload bytes: execution, then telemetry. Header is additional.
pub const MAX_FRAME_BYTES: [u32; 2] = [64 * 1024, 1024 * 1024];
/// Fixed wire header: length + version + channel + sequence + CRC.
pub const HEADER_BYTES: usize = 19;
/// Wire refusals share the movable IPC error vocabulary.
pub type FrameReject = IpcError;

/// Immutable through a [`Frame`]; construction computes length and integrity.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FrameHeader {
    /// Supported transport version.
    pub version: u16,
    /// Bound physical channel.
    pub channel: Channel,
    /// Nonzero per-channel sequence.
    pub seq: u64,
    /// Payload byte count, excluding the header.
    pub len: u32,
    /// CRC-32/ISO-HDLC of header (excluding CRC) and payload.
    pub crc32: u32,
}

impl FrameHeader {
    /// Validate exactly one encoded frame without copying or re-encoding bytes.
    /// Checks the channel, version, size, nonzero sequence and checksum; partial
    /// frames, trailing bytes and concatenated frames are refused. The wire has
    /// no session ID: that identity remains owned by the handshake/checkpoint.
    pub fn decode_exact(channel: Channel, bytes: &[u8]) -> Result<Self, IpcError> {
        let header = read_header(channel, bytes)?;
        if bytes.len() != HEADER_BYTES + header.len as usize
            || checksum(&bytes[..15], &bytes[HEADER_BYTES..]) != header.crc32
        {
            return Err(IpcError::Corrupt);
        }
        Ok(header)
    }
}

fn read_header(expected: Channel, bytes: &[u8]) -> Result<FrameHeader, IpcError> {
    let b = bytes.get(..HEADER_BYTES).ok_or(IpcError::Corrupt)?;
    let len = u32::from_be_bytes([b[0], b[1], b[2], b[3]]);
    validate_len(expected, u64::from(len))?;
    let version = u16::from_be_bytes([b[4], b[5]]);
    if version != PROTOCOL_VERSION {
        return Err(IpcError::VersionMismatch {
            expected: PROTOCOL_VERSION,
            got: version,
        });
    }
    let channel = Channel::from_code(b[6])?;
    if channel != expected {
        return Err(IpcError::ChannelMismatch {
            expected: expected.code(),
            got: channel.code(),
        });
    }
    let seq = u64::from_be_bytes([b[7], b[8], b[9], b[10], b[11], b[12], b[13], b[14]]);
    if seq == 0 {
        return Err(IpcError::Corrupt);
    }
    Ok(FrameHeader {
        version,
        channel,
        seq,
        len,
        crc32: u32::from_be_bytes([b[15], b[16], b[17], b[18]]),
    })
}

/// A validated frame containing an uninterpreted payload.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frame {
    header: FrameHeader,
    payload: Vec<u8>,
}

impl Frame {
    /// Validate size/sequence before copying the payload; derive header values.
    pub fn new(channel: Channel, seq: u64, payload: &[u8]) -> Result<Self, IpcError> {
        validate_len(channel, payload.len() as u64)?;
        if seq == 0 {
            return Err(IpcError::Corrupt);
        }
        let mut header = FrameHeader {
            version: PROTOCOL_VERSION,
            channel,
            seq,
            len: payload.len() as u32,
            crc32: 0,
        };
        header.crc32 = checksum(&prefix(&header), payload);
        Ok(Self {
            header,
            payload: payload.to_vec(),
        })
    }

    /// Validated wire metadata.
    pub fn header(&self) -> &FrameHeader {
        &self.header
    }

    /// Opaque bytes; domain validation belongs to the consumer.
    pub fn payload(&self) -> &[u8] {
        &self.payload
    }
}

pub(super) fn validate_len(channel: Channel, len: u64) -> Result<(), IpcError> {
    let max = channel.max_frame_bytes();
    if len > u64::from(max) {
        return Err(IpcError::Oversized { len, max });
    }
    Ok(())
}

fn prefix(header: &FrameHeader) -> [u8; 15] {
    let mut bytes = [0; 15];
    bytes[..4].copy_from_slice(&header.len.to_be_bytes());
    bytes[4..6].copy_from_slice(&header.version.to_be_bytes());
    bytes[6] = header.channel.code();
    bytes[7..15].copy_from_slice(&header.seq.to_be_bytes());
    bytes
}

fn checksum(header: &[u8], payload: &[u8]) -> u32 {
    let mut crc = u32::MAX;
    for byte in header.iter().chain(payload) {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xedb8_8320 & 0_u32.wrapping_sub(crc & 1));
        }
    }
    !crc
}

/// Serialize a constructor-validated frame; no fallible encoding or protobuf.
pub fn encode(frame: &Frame) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(HEADER_BYTES + frame.payload.len());
    bytes.extend_from_slice(&prefix(&frame.header));
    bytes.extend_from_slice(&frame.header.crc32.to_be_bytes());
    bytes.extend_from_slice(&frame.payload);
    bytes
}

/// Connection-level parser state; only explicit reset leaves `Poisoned`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DecoderState {
    /// Ready to accumulate bytes or emit a whole frame.
    Open,
    /// Refuses every subsequent push, even empty pushes.
    Poisoned,
}

/// Framing outcome, never a decoded domain event.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DecodeEvent {
    /// Complete, integrity-checked frame.
    Frame(Frame),
    /// A refusal; the current push emits no frames when any frame is rejected.
    Reject(FrameReject),
}

/// One typed connection's incremental parser. Buffer is at most one frame.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FrameDecoder<C: ChannelKind> {
    buffer: Vec<u8>,
    first_byte_ns: Option<i64>,
    last_now_ns: Option<i64>,
    half_frame_timeout_ns: i64,
    state: DecoderState,
    channel: PhantomData<C>,
}

impl<C: ChannelKind> FrameDecoder<C> {
    /// No implicit timeout: duration must be positive.
    pub fn new(half_frame_timeout_ns: i64) -> Result<Self, IpcError> {
        if half_frame_timeout_ns <= 0 {
            return Err(IpcError::InvalidTimeout);
        }
        Ok(Self {
            buffer: Vec::new(),
            first_byte_ns: None,
            last_now_ns: None,
            half_frame_timeout_ns,
            state: DecoderState::Open,
            channel: PhantomData,
        })
    }

    /// Current isolation state.
    pub fn state(&self) -> DecoderState {
        self.state
    }

    /// Retained partial bytes, exposed read-only for evidence/atomicity checks.
    pub fn buffered(&self) -> &[u8] {
        &self.buffer
    }

    /// Begin a fresh physical connection; forget partial bytes and its clock.
    pub fn reset(&mut self) {
        self.buffer.clear();
        self.first_byte_ns = None;
        self.last_now_ns = None;
        self.state = DecoderState::Open;
    }

    pub(super) fn isolate(&mut self) {
        self.state = DecoderState::Poisoned;
    }

    /// Append transactionally. Timeout expires at age >= configured duration.
    /// Fatal input leaves the pre-call buffer unchanged and poisons the parser.
    /// A timeout discards it and poisons; a time regression changes nothing.
    pub fn push(&mut self, bytes: &[u8], now_ns: i64) -> Vec<DecodeEvent> {
        if self.state == DecoderState::Poisoned {
            return vec![DecodeEvent::Reject(IpcError::ConnectionIsolated)];
        }
        if let Some(previous) = self.last_now_ns
            && now_ns < previous
        {
            return vec![DecodeEvent::Reject(IpcError::TimeRegression {
                previous,
                got: now_ns,
            })];
        }
        if let Some(start) = self.first_byte_ns
            && i128::from(now_ns) - i128::from(start) >= i128::from(self.half_frame_timeout_ns)
        {
            self.buffer.clear();
            self.first_byte_ns = None;
            self.isolate();
            return vec![DecodeEvent::Reject(IpcError::HalfFrameTimeout)];
        }
        let mut staged = self.clone();
        match staged.consume(bytes, now_ns) {
            Ok(events) => {
                staged.last_now_ns = Some(now_ns);
                *self = staged;
                events
            }
            Err(reason) => {
                self.isolate();
                vec![DecodeEvent::Reject(reason)]
            }
        }
    }

    fn consume(&mut self, mut bytes: &[u8], now_ns: i64) -> Result<Vec<DecodeEvent>, IpcError> {
        let mut events = Vec::new();
        while !bytes.is_empty() {
            if self.buffer.is_empty() {
                self.first_byte_ns = Some(now_ns);
            }
            // Read only the length prefix first, so malicious lengths are never
            // used for allocation. Thereafter retain at most one bounded frame.
            let target = if self.buffer.len() < 4 {
                4
            } else if self.buffer.len() < HEADER_BYTES {
                HEADER_BYTES
            } else {
                HEADER_BYTES + self.read_header()?.len as usize
            };
            let count = (target - self.buffer.len()).min(bytes.len());
            self.buffer.extend_from_slice(&bytes[..count]);
            bytes = &bytes[count..];
            if self.buffer.len() >= 4 {
                validate_len(C::CHANNEL, u64::from(self.read_len()))?;
            }
            if self.buffer.len() < HEADER_BYTES {
                continue;
            }
            let header = self.read_header()?;
            if self.buffer.len() < HEADER_BYTES + header.len as usize {
                continue;
            }
            let header = FrameHeader::decode_exact(C::CHANNEL, &self.buffer)?;
            let payload = &self.buffer[HEADER_BYTES..];
            events.push(DecodeEvent::Frame(Frame {
                header,
                payload: payload.to_vec(),
            }));
            self.buffer.clear();
            self.first_byte_ns = None;
        }
        Ok(events)
    }

    fn read_len(&self) -> u32 {
        u32::from_be_bytes([
            self.buffer[0],
            self.buffer[1],
            self.buffer[2],
            self.buffer[3],
        ])
    }

    fn read_header(&self) -> Result<FrameHeader, IpcError> {
        read_header(C::CHANNEL, &self.buffer)
    }
}
