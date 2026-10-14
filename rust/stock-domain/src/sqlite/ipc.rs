//! Local transport evidence, validated by stock-ipc and independent of broker truth.
//!
//! Mutations require the caller's `WriterConnection::write_transaction` and
//! errors must propagate out of that closure. Include the domain effect in the
//! same transaction; hand frames to a relay only after that transaction commits.
//! No operation here sends, reconciles or performs semantic deduplication.

use rusqlite::{Connection, OptionalExtension, Transaction, params};

use crate::error::DomainError;

code_enum! {
    /// Closed storage vocabulary, mapped explicitly to the wire channel.
    pub enum Channel {
        /// Order intents and execution feedback.
        Execution => "EXECUTION",
        /// Telemetry traffic.
        Telemetry => "TELEMETRY",
        /// The runtime's second execution link, to the live accounts' execd
        /// (`plan/impl/STAGE-BOUNDARIES.md` §9-5): execution frames on the
        /// wire, its own session and outbox here. `runtime.sqlite` only
        /// (generation 27); `execution.sqlite` refuses it.
        ExecutionLive => "EXECUTION_LIVE",
    }
}

/// Validated correctness watermarks loaded from one local database.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionState {
    channel: Channel,
    session_id: String,
    last_sent_seq: u64,
    last_acked_seq: u64,
    peer_last_acked: u64,
    last_received_seq: u64,
    updated_at_ns: i64,
}

impl SessionState {
    /// Validate a value. Constructing one does not authorize nonzero bootstrap.
    pub fn new(
        channel: Channel,
        session_id: impl Into<String>,
        last_sent_seq: u64,
        last_acked_seq: u64,
        peer_last_acked: u64,
        last_received_seq: u64,
        updated_at_ns: i64,
    ) -> Result<Self, DomainError> {
        let session_id = session_id.into();
        identity(&session_id)?;
        timestamp(updated_at_ns)?;
        if peer_last_acked > last_sent_seq || last_acked_seq > last_received_seq {
            return Err(invalid("ack exceeds its direction's high-water"));
        }
        Ok(Self {
            channel,
            session_id,
            last_sent_seq,
            last_acked_seq,
            peer_last_acked,
            last_received_seq,
            updated_at_ns,
        })
    }

    /// Typed storage channel.
    pub fn channel(&self) -> Channel {
        self.channel
    }
    /// Stable channel-scoped identity.
    pub fn session_id(&self) -> &str {
        &self.session_id
    }
    /// Highest committed outgoing allocation.
    pub fn last_sent_seq(&self) -> u64 {
        self.last_sent_seq
    }
    /// Highest inbound sequence durably handled by the consumer.
    pub fn last_acked_seq(&self) -> u64 {
        self.last_acked_seq
    }
    /// Highest outbound sequence acknowledged by the peer.
    pub fn peer_last_acked(&self) -> u64 {
        self.peer_last_acked
    }
    /// Highest contiguous observed inbound sequence.
    pub fn last_received_seq(&self) -> u64 {
        self.last_received_seq
    }
    /// Caller-supplied last update time; sequence, not time, defines ordering.
    pub fn updated_at_ns(&self) -> i64 {
        self.updated_at_ns
    }
}

/// One unacknowledged outgoing frame. Wire identity is checked; payload is opaque.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutboxFrame {
    /// Channel owning this evidence.
    pub channel: Channel,
    /// Logical session owning this evidence.
    pub session_id: String,
    /// Unsigned transport sequence.
    pub seq: u64,
    /// Exact encoded frame, validated without copying or re-encoding by storage.
    pub frame: Vec<u8>,
    /// Caller-supplied creation time.
    pub created_at_ns: i64,
}

fn invalid(reason: &str) -> DomainError {
    DomainError::InvalidField {
        field: "ipc persistence".into(),
        reason: reason.into(),
    }
}

fn identity(id: &str) -> Result<(), DomainError> {
    if id.trim().is_empty() {
        return Err(invalid("blank session id"));
    }
    Ok(())
}

fn timestamp(now: i64) -> Result<(), DomainError> {
    if now < 0 {
        return Err(invalid("negative timestamp"));
    }
    Ok(())
}

// Both write admission and snapshot loading must bind metadata to the exact
// bytes. Wire layout, limits and integrity belong exclusively to stock-ipc;
// storage adds only the equality check against its unsigned sequence key.
fn validate_frame(channel: Channel, seq: u64, bytes: &[u8]) -> Result<(), DomainError> {
    let wire_channel = match channel {
        Channel::Execution | Channel::ExecutionLive => stock_ipc::Channel::Execution,
        Channel::Telemetry => stock_ipc::Channel::Telemetry,
    };
    let header = stock_ipc::FrameHeader::decode_exact(wire_channel, bytes)
        .map_err(|error| invalid(&format!("invalid outbox frame: {error}")))?;
    if header.seq != seq {
        return Err(invalid("outbox sequence does not match encoded frame"));
    }
    Ok(())
}

/// Fixed-width unsigned encoding; SQLite BLOB comparison is unsigned order.
pub fn encode_sequence(seq: u64) -> [u8; 8] {
    seq.to_be_bytes()
}

/// Reject damaged storage; never truncate, wrap or treat corruption as zero.
pub fn decode_sequence(bytes: &[u8]) -> Result<u64, DomainError> {
    Ok(u64::from_be_bytes(
        bytes
            .try_into()
            .map_err(|_| invalid("sequence BLOB must be 8 bytes"))?,
    ))
}

/// Load a checkpoint, validating stored sessions and transport identities.
/// `None` means genuinely uninitialized, never a damaged or orphaned row.
pub fn load_session(
    conn: &Connection,
    channel: Channel,
) -> Result<Option<SessionState>, DomainError> {
    Ok(load_snapshot(conn, channel, false)?.0)
}

/// The connection-scoped record of how far this connection has already read
/// each session's acknowledged frames back and found them sound (`TEMP`, so a
/// reopened database — a restart — starts from nothing and reads every
/// retained frame again).
///
/// An acknowledged frame is never replayed and never changes: the outbox keeps
/// it as transport evidence. Re-reading the whole prefix on every checkpoint
/// read is what the watermark avoids — measured 2026-09-29, execd's
/// `execution.sqlite` held 101,203 frames (33.5 MB); each read walked all of
/// them (~0.3 s, several per loop step, inside the write transactions the
/// lease keeper waits behind) and execd's loop grew to 4–10 s until its lease
/// health fenced it (`LEASE_HEALTH_FAILED`, ten restarts, stack FAILED at
/// 00:39 KST). It lives in the caller's transaction: a snapshot whose
/// transaction rolls back leaves the watermark where it was.
const VERIFIED_DDL: &str = "CREATE TEMP TABLE IF NOT EXISTS ipc_outbox_verified (
    channel    TEXT NOT NULL,
    session_id TEXT NOT NULL,
    through    BLOB NOT NULL,
    PRIMARY KEY (channel, session_id)
)";

// Checkpoints and evidence must come from one SQLite snapshot, including when
// the public read API is used outside a writer transaction. Mutations already
// hold BEGIN IMMEDIATE; reuse it rather than opening a nested transaction.
//
// Every read proves, each on an index: every `(channel, session_id)` present
// names a stored session (one seek per distinct key); no frame lies past its
// session's last allocation and no acknowledged frame past the peer's
// watermark; the acknowledged frames this connection has not read yet (all of
// them, the first time) carry valid bytes, clocks and order; and the
// unacknowledged frames are exactly `peer_last_acked + 1 ..= last_sent_seq`,
// each with valid bytes and clocks.
fn load_snapshot(
    conn: &Connection,
    channel: Channel,
    include_frames: bool,
) -> Result<(Option<SessionState>, Vec<OutboxFrame>), DomainError> {
    if conn.is_autocommit() {
        let tx = conn.unchecked_transaction()?;
        let result = load_snapshot(&tx, channel, include_frames)?;
        tx.commit()?;
        return Ok(result);
    }
    let sessions = load_sessions(conn)?;
    check_identities(conn, &sessions)?;
    conn.execute_batch(VERIFIED_DDL)?;
    let mut frames = Vec::new();
    for state in &sessions {
        let verified = verified_through(conn, state)?;
        check_acknowledged(conn, state, verified)?;
        check_unacknowledged(conn, state, channel, include_frames, &mut frames)?;
        if verified != Some(state.peer_last_acked) {
            conn.execute(
                "INSERT OR REPLACE INTO temp.ipc_outbox_verified (channel, session_id, through)
                 VALUES (?1, ?2, ?3)",
                params![
                    state.channel.code(),
                    state.session_id,
                    encode_sequence(state.peer_last_acked)
                ],
            )?;
        }
    }
    let found = sessions.into_iter().find(|state| state.channel == channel);
    Ok((found, frames))
}

fn load_sessions(conn: &Connection) -> Result<Vec<SessionState>, DomainError> {
    let mut stmt = conn.prepare(
        "SELECT channel, session_id, last_sent_seq, last_acked_seq,
        peer_last_acked, last_received_seq, updated_at_ns FROM ipc_session_state",
    )?;
    let mut rows = stmt.query([])?;
    let mut sessions: Vec<SessionState> = Vec::new();
    while let Some(row) = rows.next()? {
        let stored = Channel::from_code(&row.get::<_, String>(0)?)?;
        let state = SessionState::new(
            stored,
            row.get::<_, String>(1)?,
            decode_sequence(&row.get::<_, Vec<u8>>(2)?)?,
            decode_sequence(&row.get::<_, Vec<u8>>(3)?)?,
            decode_sequence(&row.get::<_, Vec<u8>>(4)?)?,
            decode_sequence(&row.get::<_, Vec<u8>>(5)?)?,
            row.get(6)?,
        )?;
        if sessions.iter().any(|s| s.channel == stored) {
            return Err(invalid("duplicate channel checkpoint"));
        }
        sessions.push(state);
    }
    Ok(sessions)
}

/// Every distinct `(channel, session_id)` in the outbox names a stored
/// session: one index seek per distinct key, never a walk of the frames.
fn check_identities(conn: &Connection, sessions: &[SessionState]) -> Result<(), DomainError> {
    let mut first = conn.prepare(
        "SELECT channel, session_id FROM ipc_outbox ORDER BY channel, session_id LIMIT 1",
    )?;
    let mut same_channel = conn.prepare(
        "SELECT session_id FROM ipc_outbox WHERE channel = ?1 AND session_id > ?2
         ORDER BY session_id LIMIT 1",
    )?;
    let mut next_channel = conn.prepare(
        "SELECT channel, session_id FROM ipc_outbox WHERE channel > ?1
         ORDER BY channel, session_id LIMIT 1",
    )?;
    let mut key: Option<(String, String)> = first
        .query_row([], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?;
    while let Some((code, id)) = key {
        let stored = Channel::from_code(&code)?;
        if !sessions
            .iter()
            .any(|s| s.channel == stored && s.session_id == id)
        {
            return Err(invalid("orphaned outbox identity"));
        }
        key = match same_channel
            .query_row(params![code, id], |r| r.get::<_, String>(0))
            .optional()?
        {
            Some(next) => Some((code, next)),
            None => next_channel
                .query_row(params![code], |r| Ok((r.get(0)?, r.get(1)?)))
                .optional()?,
        };
    }
    Ok(())
}

/// How far this connection has read `state`'s acknowledged frames; `None`
/// when it never has. A watermark above the stored one (the checkpoint moved
/// back under it) is read as never.
fn verified_through(conn: &Connection, state: &SessionState) -> Result<Option<u64>, DomainError> {
    let through: Option<Vec<u8>> = conn
        .query_row(
            "SELECT through FROM temp.ipc_outbox_verified WHERE channel = ?1 AND session_id = ?2",
            params![state.channel.code(), state.session_id],
            |r| r.get(0),
        )
        .optional()?;
    Ok(match through {
        Some(bytes) => {
            Some(decode_sequence(&bytes)?).filter(|through| *through <= state.peer_last_acked)
        }
        None => None,
    })
}

/// No frame past the last allocation, no acknowledged frame past the peer's
/// watermark, and every acknowledged frame above `verified` (all of them when
/// `None`) with valid bytes, clocks and strictly rising sequence.
fn check_acknowledged(
    conn: &Connection,
    state: &SessionState,
    verified: Option<u64>,
) -> Result<(), DomainError> {
    let code = state.channel.code();
    let id = state.session_id.as_str();
    let beyond_sent = conn
        .prepare_cached(
            "SELECT 1 FROM ipc_outbox WHERE channel = ?1 AND session_id = ?2 AND seq > ?3 LIMIT 1",
        )?
        .exists(params![code, id, encode_sequence(state.last_sent_seq)])?;
    let acked_beyond_peer = conn
        .prepare_cached(
            "SELECT 1 FROM ipc_outbox WHERE channel = ?1 AND session_id = ?2 AND seq > ?3
             AND acked_at_ns IS NOT NULL LIMIT 1",
        )?
        .exists(params![code, id, encode_sequence(state.peer_last_acked)])?;
    if beyond_sent || acked_beyond_peer {
        return Err(invalid("contradictory outbox sequence or acknowledgement"));
    }
    // The first read of a connection starts below every sequence: a damaged
    // key (a short BLOB) sorts there too and is read, not skipped.
    let mut stmt = conn.prepare_cached(match verified {
        Some(_) => {
            "SELECT seq, frame, created_at_ns, acked_at_ns FROM ipc_outbox
             WHERE channel = ?1 AND session_id = ?2 AND seq > ?3 AND seq <= ?4 ORDER BY seq"
        }
        None => {
            "SELECT seq, frame, created_at_ns, acked_at_ns FROM ipc_outbox
             WHERE channel = ?1 AND session_id = ?2 AND seq <= ?4 ORDER BY seq"
        }
    })?;
    let mut rows = match verified {
        Some(through) => stmt.query(params![
            code,
            id,
            encode_sequence(through),
            encode_sequence(state.peer_last_acked)
        ])?,
        None => stmt.query(params![
            code,
            id,
            Option::<Vec<u8>>::None,
            encode_sequence(state.peer_last_acked)
        ])?,
    };
    let mut previous = verified.unwrap_or(0);
    while let Some(row) = rows.next()? {
        let seq = decode_sequence(&row.get::<_, Vec<u8>>(0)?)?;
        let frame: Vec<u8> = row.get(1)?;
        validate_frame(state.channel, seq, &frame)?;
        timestamp(row.get(2)?)?;
        let acked_at_ns: Option<i64> = row.get(3)?;
        if let Some(acked) = acked_at_ns {
            timestamp(acked)?;
        }
        // An unacknowledged frame at or below the watermark contradicts it;
        // the tail read reports it too, this keeps the order check whole.
        if seq <= previous || seq > state.peer_last_acked || acked_at_ns.is_none() {
            return Err(invalid("contradictory outbox sequence or acknowledgement"));
        }
        previous = seq;
    }
    Ok(())
}

/// The unacknowledged frames (the partial index `ix_ipc_outbox_unacked`) are
/// exactly `peer_last_acked + 1 ..= last_sent_seq`, each with valid bytes and
/// clocks; `channel`'s are handed back when `include_frames`.
fn check_unacknowledged(
    conn: &Connection,
    state: &SessionState,
    channel: Channel,
    include_frames: bool,
    frames: &mut Vec<OutboxFrame>,
) -> Result<(), DomainError> {
    let mut stmt = conn.prepare_cached(
        "SELECT seq, frame, created_at_ns FROM ipc_outbox
         WHERE channel = ?1 AND session_id = ?2 AND acked_at_ns IS NULL ORDER BY seq",
    )?;
    let mut rows = stmt.query(params![state.channel.code(), state.session_id])?;
    let mut previous = 0_u64;
    let mut replay_through = state.peer_last_acked;
    while let Some(row) = rows.next()? {
        let seq = decode_sequence(&row.get::<_, Vec<u8>>(0)?)?;
        let frame: Vec<u8> = row.get(1)?;
        validate_frame(state.channel, seq, &frame)?;
        let created_at_ns = row.get(2)?;
        timestamp(created_at_ns)?;
        if seq <= previous || seq > state.last_sent_seq || seq <= state.peer_last_acked {
            return Err(invalid("contradictory outbox sequence or acknowledgement"));
        }
        previous = seq;
        if replay_through.checked_add(1) != Some(seq) {
            return Err(invalid("incomplete required replay interval"));
        }
        replay_through = seq;
        if include_frames && state.channel == channel {
            frames.push(OutboxFrame {
                channel,
                session_id: state.session_id.clone(),
                seq,
                frame,
                created_at_ns,
            });
        }
    }
    if replay_through != state.last_sent_seq {
        return Err(invalid("incomplete required replay interval"));
    }
    Ok(())
}

fn required(conn: &Connection, channel: Channel, id: &str) -> Result<SessionState, DomainError> {
    identity(id)?;
    let state =
        load_session(conn, channel)?.ok_or_else(|| invalid("session is not initialized"))?;
    if state.session_id != id {
        return Err(invalid("session id mismatch"));
    }
    Ok(state)
}

/// Initialize at zero only. Existing identity is stable, and corruption is fatal.
pub fn initialize(
    tx: &Transaction<'_>,
    channel: Channel,
    id: &str,
    now_ns: i64,
) -> Result<SessionState, DomainError> {
    identity(id)?;
    timestamp(now_ns)?;
    if let Some(state) = load_session(tx, channel)? {
        if state.session_id != id {
            return Err(invalid("session id mismatch"));
        }
        return Ok(state);
    }
    let state = SessionState::new(channel, id, 0, 0, 0, 0, now_ns)?;
    tx.execute("INSERT INTO ipc_session_state
        (channel, session_id, last_sent_seq, last_acked_seq, peer_last_acked, last_received_seq, updated_at_ns)
        VALUES (?1, ?2, ?3, ?3, ?3, ?3, ?4)", params![channel.code(), id, encode_sequence(0), now_ns])?;
    Ok(state)
}

/// Atomically allocate exactly n+1 with its encoded frame in the caller's domain
/// transaction. A commit failure leaves both checkpoint and outbox unchanged.
pub fn enqueue(
    tx: &Transaction<'_>,
    channel: Channel,
    id: &str,
    seq: u64,
    frame: &[u8],
    now_ns: i64,
) -> Result<(), DomainError> {
    timestamp(now_ns)?;
    let state = required(tx, channel, id)?;
    let next = state
        .last_sent_seq
        .checked_add(1)
        .ok_or_else(|| invalid("sequence exhausted"))?;
    if seq != next {
        return Err(invalid("outbound sequence must be exactly last_sent + 1"));
    }
    validate_frame(channel, seq, frame)?;
    tx.execute(
        "INSERT INTO ipc_outbox (channel, session_id, seq, frame, created_at_ns)
        VALUES (?1, ?2, ?3, ?4, ?5)",
        params![channel.code(), id, encode_sequence(seq), frame, now_ns],
    )?;
    tx.execute(
        "UPDATE ipc_session_state SET last_sent_seq = ?3, updated_at_ns = ?4
        WHERE channel = ?1 AND session_id = ?2",
        params![channel.code(), id, encode_sequence(seq), now_ns],
    )?;
    Ok(())
}

/// Persist cumulative peer ACK and mark its outbox prefix in the same transaction.
/// Repeating an ACK is a no-op, retaining the first acknowledgement timestamps.
pub fn acknowledge_peer(
    tx: &Transaction<'_>,
    channel: Channel,
    id: &str,
    ack: u64,
    now_ns: i64,
) -> Result<(), DomainError> {
    timestamp(now_ns)?;
    let state = required(tx, channel, id)?;
    if ack < state.peer_last_acked || ack > state.last_sent_seq {
        return Err(invalid("peer ACK regression or beyond last_sent"));
    }
    if ack == state.peer_last_acked {
        return Ok(());
    }
    tx.execute(
        "UPDATE ipc_outbox SET acked_at_ns = ?4
        WHERE channel = ?1 AND session_id = ?2 AND seq <= ?3 AND acked_at_ns IS NULL",
        params![channel.code(), id, encode_sequence(ack), now_ns],
    )?;
    tx.execute(
        "UPDATE ipc_session_state SET peer_last_acked = ?3, updated_at_ns = ?4
        WHERE channel = ?1 AND session_id = ?2",
        params![channel.code(), id, encode_sequence(ack), now_ns],
    )?;
    Ok(())
}

/// Deletes at most `limit` outbox frames the peer acknowledged before `acked_before_ns`, oldest
/// first, and returns how many. An acknowledged frame is never sent again and nothing reads its
/// bytes after the connection's first checkpoint read (a restart re-reads the ones that remain:
/// strictly rising, not contiguous); the unacknowledged tail is never touched. Semantic
/// de-duplication lives in `idempotency_keys`, not here.
pub fn prune_acknowledged(
    tx: &Transaction<'_>,
    acked_before_ns: i64,
    limit: u32,
) -> Result<usize, DomainError> {
    timestamp(acked_before_ns)?;
    Ok(tx.execute(
        "DELETE FROM ipc_outbox WHERE (channel, session_id, seq) IN (
            SELECT channel, session_id, seq FROM ipc_outbox
            WHERE acked_at_ns IS NOT NULL AND acked_at_ns < ?1
            ORDER BY acked_at_ns, channel, session_id, seq LIMIT ?2)",
        params![acked_before_ns, limit],
    )?)
}

/// Commit receive/consumer-ACK progress alongside the domain effect. Outbound
/// watermarks must match storage: only enqueue/acknowledge_peer may advance them.
/// Missing sessions and every watermark regression are errors.
pub fn persist_inbound(tx: &Transaction<'_>, checkpoint: &SessionState) -> Result<(), DomainError> {
    let old = required(tx, checkpoint.channel, &checkpoint.session_id)?;
    if checkpoint.last_sent_seq != old.last_sent_seq
        || checkpoint.peer_last_acked != old.peer_last_acked
        || checkpoint.last_acked_seq < old.last_acked_seq
        || checkpoint.last_received_seq < old.last_received_seq
    {
        return Err(invalid(
            "inbound checkpoint regresses or changes outbound watermarks",
        ));
    }
    tx.execute("UPDATE ipc_session_state SET last_acked_seq = ?3, last_received_seq = ?4, updated_at_ns = ?5
        WHERE channel = ?1 AND session_id = ?2", params![checkpoint.channel.code(), checkpoint.session_id,
        encode_sequence(checkpoint.last_acked_seq), encode_sequence(checkpoint.last_received_seq), checkpoint.updated_at_ns])?;
    Ok(())
}

/// Reload committed pending frames in strict unsigned order, preserving bytes.
pub fn load_unacked(
    conn: &Connection,
    channel: Channel,
    id: &str,
) -> Result<Vec<OutboxFrame>, DomainError> {
    identity(id)?;
    let (state, frames) = load_snapshot(conn, channel, true)?;
    let state = state.ok_or_else(|| invalid("session is not initialized"))?;
    if state.session_id != id {
        return Err(invalid("session id mismatch"));
    }
    Ok(frames)
}
