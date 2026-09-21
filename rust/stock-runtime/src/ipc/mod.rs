//! Pure IPC transport, intended to move into a dedicated crate when approved.
//! Only `crate::error` is shared with the runtime; payloads remain opaque bytes.
//!
//! IN-0052 requirements, verbatim, and their implementation:
//!
//! - "length-prefixed frame + max frame bytes + protocol version을 고정."
//!   — [`FrameHeader`], [`encode`], [`MAX_FRAME_BYTES`], [`PROTOCOL_VERSION`].
//! - "half-read/half-write는 완전 frame이 될 때까지 buffer하고 timeout 뒤 폐기."
//!   — [`FrameDecoder::push`]; even an empty push judges injected `now_ns`.
//! - "reconnect 뒤 session id/last-acked sequence를 교환하고 ambiguous message는
//!   재처리 전에 idempotency 검증."
//!   — [`Handshake`], [`Session::connect`], [`SessionEvent::AmbiguousReplay`].
//! - "oversized/unknown-version/corrupt frame은 connection 단위로 격리."
//!   — [`FrameReject`], [`DecoderState::Poisoned`], [`FrameDecoder::reset`].
//! - "execution intent 채널과 surface telemetry 채널을 분리해 UI flood가 주문 IPC를
//!   막지 않게 한다." — [`Transport`], [`Execution`], [`Telemetry`], each with
//!   its own typed decoder, session and bounded outbound queue.
//! - "pipe disconnect는 execd/runtime health에 반영하고 신규 risk 정책과 연결."
//!   — [`Transport::disconnected`], [`Health::Disconnected`]; risk wiring belongs
//!   to the consumer. [`Transport::health`] reports the execution connection.
//!
//! IMP-60 §7 authenticated/local ACL is an **adapter prerequisite**, not a claim
//! this pure machine can verify. The adapter must authenticate and bind each
//! physical pipe to its typed channel before exchanging handshakes or bytes.
//! No sockets, clocks, protobuf decoding, domain ordering or event dedup ledger
//! live here. Consumers validate through `stock-domain::ipc_domain`, preserve
//! IMP-40 §2 envelopes / IN-0021 OrderingKey, and apply the same IN-0053 semantic
//! idempotency ledger in replay and live. New revisions use new transport seqs;
//! equal payload bytes with different seqs are not transport duplicates.
//!
//! Local wire choices (SPEC_CONFLICT: source documents do not supply values):
//! - big-endian `[len:u32, version:u16, channel:u8, seq:u64, crc32:u32, payload]`;
//!   `len` counts payload bytes, with a fixed 19-byte header in addition;
//! - execution payload cap 64 KiB, telemetry 1 MiB: §7 calls execution messages
//!   "small control message" and separates telemetry from that pipe;
//! - CRC-32/ISO-HDLC over the header excluding its CRC field, then payload;
//!   detects corruption, **not authentication**;
//! - no timeout default: the caller must supply a positive nanosecond duration;
//! - §6 "per-client slow consumer limit": both queues reject at capacity with
//!   `Backpressure`, borrowing the existing queue vocabulary without importing
//!   runtime modules. Telemetry rejection is immediate and channel-local; no
//!   eviction creates transport sequence gaps. Borrowed admission inputs remain
//!   the producer's responsibility to retain/retry (execution never drops).
//!
//! Rejection atomicity: a `push` commits all frames or none. Fatal rejects only
//! change isolation, retaining the previous buffer and session watermarks.
//! Timeout is the specified exception: discard the partial buffer and isolate,
//! so a late tail cannot masquerade as a new frame. Reset/new handshake is
//! explicit; no scanning for a new header. Ordinary `Result::Err` transitions
//! leave state unchanged. Previously emitted events from earlier pushes stand.
//!
//! The injected timestamps must be nondecreasing within one decoder connection.
//! Disconnect/reconnect preserves sequence and ack watermarks; the adapter owns
//! durable outbox replay and partial-write offsets. Popping outbound bytes is a
//! handoff, not proof of remote receipt; only peer ack is receipt evidence.

pub mod channel;
pub mod frame;
pub mod session;

pub use channel::{Channel, ChannelKind, ChannelTransport, Execution, Telemetry, Transport};
pub use frame::{
    DecodeEvent, DecoderState, Frame, FrameDecoder, FrameHeader, FrameReject, HEADER_BYTES,
    MAX_FRAME_BYTES, PROTOCOL_VERSION, encode,
};
pub use session::{Handshake, Health, Session, SessionEvent};
