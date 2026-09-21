/// Pure IPC construction, framing, session and queue refusals (IN-0052).
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum IpcError {
    /// A timeout must be explicitly supplied and strictly positive.
    #[error("half-frame timeout must be positive")]
    InvalidTimeout,
    /// Each channel needs a nonzero bounded queue.
    #[error("IPC queue capacity must be positive")]
    InvalidCapacity,
    /// Session identity cannot be blank.
    #[error("IPC session id must not be blank")]
    InvalidSessionId,
    /// Length exceeds this channel's payload budget.
    #[error("IPC payload length {len} exceeds {max}")]
    Oversized {
        /// Declared or supplied payload bytes.
        len: u64,
        /// Maximum payload bytes.
        max: u32,
    },
    /// Unsupported protocol, with no version fallback.
    #[error("IPC protocol version {got} is unsupported (expected {expected})")]
    VersionMismatch {
        /// Supported version.
        expected: u16,
        /// Received version.
        got: u16,
    },
    /// Integrity failure or invalid zero sequence.
    #[error("corrupt IPC frame")]
    Corrupt,
    /// Unknown wire channel code.
    #[error("unknown IPC channel {code}")]
    UnknownChannel {
        /// Received discriminator.
        code: u8,
    },
    /// A valid channel code arrived on the other channel's connection.
    #[error("IPC channel mismatch: expected {expected}, got {got}")]
    ChannelMismatch {
        /// Bound channel code.
        expected: u8,
        /// Received channel code.
        got: u8,
    },
    /// A partial frame expired and was discarded.
    #[error("IPC half-frame timeout")]
    HalfFrameTimeout,
    /// Explicit reset/reconnect is required after rejection.
    #[error("IPC connection isolated")]
    ConnectionIsolated,
    /// No successful handshake on this connection.
    #[error("IPC connection requires handshake")]
    NotConnected,
    /// A live connection cannot renegotiate its replay window.
    #[error("IPC handshake already established")]
    AlreadyConnected,
    /// Peer identity differs from the retained session identity.
    #[error("IPC session mismatch")]
    SessionMismatch,
    /// A hole in the per-channel sequence isolates the connection.
    #[error("IPC sequence gap: expected {expected}, got {got}")]
    SequenceGap {
        /// Required next sequence.
        expected: u64,
        /// Received sequence.
        got: u64,
    },
    /// Sequence allocation may never wrap.
    #[error("IPC sequence exhausted")]
    SequenceExhausted,
    /// Local or peer acknowledgement moved backwards.
    #[error("IPC ack regressed from {previous} to {got}")]
    AckRegression {
        /// Previous cumulative acknowledgement.
        previous: u64,
        /// Proposed acknowledgement.
        got: u64,
    },
    /// Cannot acknowledge data that was never received/sent.
    #[error("IPC ack {got} exceeds sequence {last}")]
    AckBeyondSequence {
        /// Highest known sequence in that direction.
        last: u64,
        /// Proposed acknowledgement.
        got: u64,
    },
    /// Queue admission refused without dropping or allocating a sequence.
    #[error("IPC backpressure at capacity {capacity}")]
    Backpressure {
        /// Independent capacity of the affected channel.
        capacity: usize,
    },
    /// Injected decoder time cannot run backwards.
    #[error("IPC time regressed from {previous} to {got}")]
    TimeRegression {
        /// Last accepted observation.
        previous: i64,
        /// New observation.
        got: i64,
    },
}
