//! Restart, rollback, unsigned order and fail-closed transport storage goldens.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, params};
use stock_domain::error::DomainError;
use stock_domain::sqlite::ipc::{self, Channel, SessionState};
use stock_domain::sqlite::{self, WriterConnection, WriterId};
use stock_ipc::session::SessionCheckpoint;
use stock_ipc::{
    ChannelKind, DecodeEvent, Execution, Frame, FrameDecoder, FrameHeader, Handshake,
    PROTOCOL_VERSION, Session, SessionEvent, Telemetry, encode,
};

/// `RUNTIME_DDL` as generation 28 had it, and the generation-28 files generation 29 dropped
/// (`tests/fixtures/runtime_ddl_28.sql`, `migrations/frozen/`): the upgrades below start from
/// generations before 29.
const RUNTIME_DDL_28: &str = include_str!("fixtures/runtime_ddl_28.sql");
const RUNNER_CANDIDATE_LISTS_DDL_28: &str =
    include_str!("../migrations/frozen/runner_candidate_lists_28.sql");
const CANDIDATE_SCENARIO_HISTORY_DDL_28: &str =
    include_str!("../migrations/frozen/candidate_scenario_history_25.sql");
const RESEARCH_ATTEMPT_DDL_28: &str = include_str!("../migrations/frozen/research_attempt_18.sql");
const CANDIDATE_TAG_DDL_28: &str = include_str!("../migrations/frozen/candidate_tags_15.sql");
const COUNTERFACTUAL_DDL_28: &str = include_str!("../migrations/frozen/counterfactual_14.sql");
const TRUTH_CHECKPOINT_DDL_28: &str = include_str!("../migrations/frozen/truth_checkpoint_12.sql");

const WRITERS: [WriterId; 2] = [WriterId::StockRuntime, WriterId::StockExecd];
const ID: &str = "stable-session";

fn wire_channel(channel: Channel) -> stock_ipc::Channel {
    match channel {
        Channel::Execution | Channel::ExecutionLive => stock_ipc::Channel::Execution,
        Channel::Telemetry => stock_ipc::Channel::Telemetry,
    }
}

/// The channels `writer`'s file admits: the runtime's every one, execd's all
/// but `EXECUTION_LIVE` (the runtime's second link; an execd holds one).
fn channels(writer: WriterId) -> Vec<Channel> {
    Channel::ALL
        .into_iter()
        .filter(|channel| writer == WriterId::StockRuntime || *channel != Channel::ExecutionLive)
        .collect()
}

fn encoded(channel: Channel, seq: u64, payload: &[u8]) -> Vec<u8> {
    encode(&Frame::new(wire_channel(channel), seq, payload).unwrap())
}

/// Parallel test threads share the pid, and a coarse clock (microseconds on
/// macOS) can hand two of them the same timestamp, so the in-process counter
/// is what keeps every scratch file distinct.
static SCRATCH_SEQ: AtomicU64 = AtomicU64::new(0);

struct Scratch(PathBuf);
impl Scratch {
    fn new() -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let seq = SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed);
        Self(std::env::temp_dir().join(format!(
            "stock-ipc-persistence-{}-{nanos}-{seq}.sqlite",
            std::process::id()
        )))
    }
    fn open(&self, writer: WriterId) -> WriterConnection {
        let (ddl, version) = match writer {
            WriterId::StockRuntime => (sqlite::RUNTIME_DDL, sqlite::RUNTIME_SCHEMA_VERSION),
            WriterId::StockExecd => (sqlite::EXECUTION_DDL, sqlite::EXECUTION_SCHEMA_VERSION),
            _ => unreachable!(),
        };
        sqlite::open_with_wal(
            &self.0,
            writer,
            ddl,
            version,
            sqlite::durability_for(writer),
        )
        .unwrap()
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        for suffix in ["", "-wal", "-shm"] {
            let mut path = self.0.clone().into_os_string();
            path.push(suffix);
            let _ = std::fs::remove_file(PathBuf::from(path));
        }
    }
}

fn initialize(db: &mut WriterConnection, channel: Channel) {
    db.write_transaction(|tx| ipc::initialize(tx, channel, ID, 1))
        .unwrap();
}
fn state(db: &WriterConnection, channel: Channel) -> SessionState {
    db.read(|conn| ipc::load_session(conn, channel))
        .unwrap()
        .unwrap()
}
fn pending(db: &WriterConnection, channel: Channel) -> Vec<ipc::OutboxFrame> {
    db.read(|conn| ipc::load_unacked(conn, channel, ID))
        .unwrap()
}

#[test]
fn unsigned_sequence_blobs_sort_and_roundtrip_across_signed_boundary() {
    let expected = [0, 1, (1_u64 << 63) - 1, 1_u64 << 63, u64::MAX];
    for writer in WRITERS {
        let scratch = Scratch::new();
        let mut db = scratch.open(writer);
        db.write_transaction(|tx| {
            tx.execute_batch(
                "CREATE TEMP TABLE seq_order (seq BLOB NOT NULL CHECK(length(seq)=8)) STRICT",
            )?;
            for seq in expected.into_iter().rev() {
                let bytes = ipc::encode_sequence(seq);
                assert_eq!(ipc::decode_sequence(&bytes)?, seq);
                tx.execute("INSERT INTO seq_order VALUES (?1)", [bytes])?;
            }
            Ok(())
        })
        .unwrap();
        db.read(|conn| {
            let mut stmt = conn.prepare("SELECT seq FROM seq_order ORDER BY seq")?;
            let bytes = stmt
                .query_map([], |r| r.get::<_, Vec<u8>>(0))?
                .collect::<Result<Vec<_>, _>>()?;
            let actual = bytes
                .iter()
                .map(|v| ipc::decode_sequence(v))
                .collect::<Result<Vec<_>, _>>()?;
            assert_eq!(actual, expected);
            Ok(())
        })
        .unwrap();
        for bytes in [vec![], vec![0; 7], vec![0; 9]] {
            assert!(ipc::decode_sequence(&bytes).is_err());
        }
    }
}

#[test]
fn initialization_is_zero_only_and_identity_is_stable_per_channel() {
    for writer in WRITERS {
        let scratch = Scratch::new();
        let mut db = scratch.open(writer);
        assert!(Channel::from_code("OTHER").is_err());
        for channel in channels(writer) {
            let nonzero = SessionState::new(channel, ID, 0, 1, 0, 1, 2).unwrap();
            assert!(
                db.write_transaction(|tx| ipc::persist_inbound(tx, &nonzero))
                    .is_err()
            );
            assert!(
                db.write_transaction(|tx| ipc::initialize(tx, channel, " \t", 1))
                    .is_err()
            );
            assert!(
                db.read(|c| ipc::load_session(c, channel))
                    .unwrap()
                    .is_none()
            );
            initialize(&mut db, channel);
            let zero = state(&db, channel);
            assert_eq!(zero, SessionState::new(channel, ID, 0, 0, 0, 0, 1).unwrap());
            assert_eq!(
                db.write_transaction(|tx| ipc::initialize(tx, channel, ID, 99))
                    .unwrap(),
                zero
            );
            assert!(
                db.write_transaction(|tx| ipc::initialize(tx, channel, "replacement", 2))
                    .is_err()
            );
            assert_eq!(state(&db, channel), zero);
        }
        assert!(SessionState::new(Channel::Execution, ID, 0, 0, 1, 0, 1).is_err());
        assert!(SessionState::new(Channel::Execution, ID, 0, 1, 0, 0, 1).is_err());
    }
}

#[test]
fn enqueue_is_contiguous_unique_and_exact() {
    for writer in WRITERS {
        let scratch = Scratch::new();
        let mut db = scratch.open(writer);
        for channel in channels(writer) {
            initialize(&mut db, channel);
            for seq in [0, 2] {
                assert!(
                    db.write_transaction(|tx| {
                        ipc::enqueue(
                            tx,
                            channel,
                            ID,
                            seq,
                            &encoded(channel, seq.max(1), b"bad"),
                            2,
                        )
                    })
                    .is_err()
                );
            }
            let bytes = encoded(channel, 1, b"\0\xffexact");
            db.write_transaction(|tx| ipc::enqueue(tx, channel, ID, 1, &bytes, 2))
                .unwrap();
            for seq in [1, 3] {
                assert!(
                    db.write_transaction(|tx| {
                        ipc::enqueue(tx, channel, ID, seq, &encoded(channel, seq, b"bad"), 3)
                    })
                    .is_err()
                );
            }
            assert_eq!(pending(&db, channel)[0].frame, bytes);
            assert_eq!(state(&db, channel).last_sent_seq(), 1);
        }
    }
}

#[test]
fn injected_error_and_actual_commit_failure_roll_back_checkpoint_and_outbox() {
    for writer in WRITERS {
        let scratch = Scratch::new();
        let mut db = scratch.open(writer);
        let channel = Channel::Execution;
        initialize(&mut db, channel);
        db.write_transaction(|tx| {
            tx.execute_batch("CREATE TABLE commit_parent(id INTEGER PRIMARY KEY);
                CREATE TABLE commit_guard(id INTEGER REFERENCES commit_parent(id) DEFERRABLE INITIALLY DEFERRED);
                CREATE TABLE outgoing_effect(id INTEGER PRIMARY KEY)")?;
            Ok(())
        }).unwrap();
        let before = state(&db, channel);
        let injected: Result<(), DomainError> = db.write_transaction(|tx| {
            tx.execute("INSERT INTO outgoing_effect VALUES (1)", [])?;
            ipc::enqueue(tx, channel, ID, 1, &encoded(channel, 1, b"intent"), 2)?;
            Err(DomainError::InvalidTransition)
        });
        assert!(matches!(injected, Err(DomainError::InvalidTransition)));
        assert_eq!(state(&db, channel), before);
        assert!(pending(&db, channel).is_empty());
        assert_eq!(
            db.read(|c| Ok(
                c.query_row("SELECT count(*) FROM outgoing_effect", [], |r| r
                    .get::<_, i64>(0))?
            ))
            .unwrap(),
            0
        );
        let failed_commit = db.write_transaction(|tx| {
            tx.execute("INSERT INTO outgoing_effect VALUES (1)", [])?;
            ipc::enqueue(tx, channel, ID, 1, &encoded(channel, 1, b"intent"), 2)?;
            tx.execute("INSERT INTO commit_guard VALUES (99)", [])?;
            Ok(()) // The closure succeeds; COMMIT fails its deferred FK check.
        });
        assert!(matches!(failed_commit, Err(DomainError::Sqlite(_))));
        assert_eq!(state(&db, channel), before);
        assert!(pending(&db, channel).is_empty());
        assert_eq!(
            db.read(|c| Ok(
                c.query_row("SELECT count(*) FROM outgoing_effect", [], |r| r
                    .get::<_, i64>(0))?
            ))
            .unwrap(),
            0
        );
        db.write_transaction(|tx| {
            tx.execute("INSERT INTO outgoing_effect VALUES (1)", [])?;
            ipc::enqueue(tx, channel, ID, 1, &encoded(channel, 1, b"intent"), 2)
        })
        .unwrap();
        drop(db);
        let db = scratch.open(writer);
        assert_eq!(state(&db, channel).last_sent_seq(), 1);
        assert_eq!(pending(&db, channel).len(), 1);
        assert_eq!(
            db.read(|c| Ok(
                c.query_row("SELECT count(*) FROM outgoing_effect", [], |r| r
                    .get::<_, i64>(0))?
            ))
            .unwrap(),
            1
        );
    }
}

#[test]
fn restart_reloads_committed_unacked_frames_byte_identically() {
    for writer in WRITERS {
        let scratch = Scratch::new();
        let mut db = scratch.open(writer);
        let mut expected = Vec::new();
        for channel in channels(writer) {
            initialize(&mut db, channel);
            let bytes = [
                encoded(channel, 1, b""),
                encoded(channel, 2, b"\0\x80\xff\r\nframe"),
                encoded(
                    channel,
                    3,
                    &vec![0xff; wire_channel(channel).max_frame_bytes() as usize],
                ),
            ];
            db.write_transaction(|tx| {
                for (index, frame) in bytes.iter().enumerate() {
                    ipc::enqueue(tx, channel, ID, index as u64 + 1, frame, 2)?;
                }
                Ok(())
            })
            .unwrap();
            assert_eq!(
                pending(&db, channel)
                    .iter()
                    .map(|f| &f.frame)
                    .collect::<Vec<_>>(),
                bytes.iter().collect::<Vec<_>>()
            );
            db.write_transaction(|tx| ipc::acknowledge_peer(tx, channel, ID, 1, 3))
                .unwrap();
            expected.push((channel, bytes, pending(&db, channel)));
        }
        drop(db);
        let db = scratch.open(writer);
        for (channel, bytes, before) in expected {
            let replay = pending(&db, channel);
            assert_eq!(replay, before);
            assert_eq!(
                replay.iter().map(|f| &f.frame).collect::<Vec<_>>(),
                bytes[1..].iter().collect::<Vec<_>>()
            );
            let checkpoint = state(&db, channel);
            assert_eq!(checkpoint.last_sent_seq(), 3);
            assert_eq!(checkpoint.peer_last_acked(), 1);
            match channel {
                Channel::Execution | Channel::ExecutionLive => {
                    replay_after_restart::<Execution>(&checkpoint, &replay)
                }
                Channel::Telemetry => replay_after_restart::<Telemetry>(&checkpoint, &replay),
            }
        }
    }
}

fn replay_after_restart<C: ChannelKind>(stored: &SessionState, replay: &[ipc::OutboxFrame]) {
    let checkpoint = SessionCheckpoint::new(
        wire_channel(stored.channel()),
        stored.session_id(),
        stored.last_sent_seq(),
        stored.last_acked_seq(),
        stored.peer_last_acked(),
        stored.last_received_seq(),
    )
    .unwrap();
    let mut sender = Session::<C>::restore(checkpoint).unwrap();
    sender
        .connect(&Handshake::new(ID, 1, PROTOCOL_VERSION).unwrap())
        .unwrap();
    assert_eq!(sender.send(b"next allocation").unwrap().header().seq, 4);

    // Peer handled seq 1, observed seq 2 before crashing, and never saw seq 3.
    let mut peer =
        Session::<C>::restore(SessionCheckpoint::new(C::CHANNEL, ID, 0, 1, 0, 2).unwrap()).unwrap();
    peer.connect(&Handshake::new(ID, 0, PROTOCOL_VERSION).unwrap())
        .unwrap();
    let mut decoder = FrameDecoder::<C>::new(100).unwrap();
    for row in replay {
        let events = row
            .frame
            .chunks(4093)
            .flat_map(|chunk| decoder.push(chunk, 1))
            .collect::<Vec<_>>();
        let [DecodeEvent::Frame(frame)] = events.as_slice() else {
            panic!("stored bytes must replay as exactly one frame: {events:?}");
        };
        assert_eq!(frame.header().channel, wire_channel(row.channel));
        assert_eq!(frame.header().seq, row.seq);
        assert_eq!(encode(frame), row.frame);
        let event = peer.receive(frame.clone());
        if row.seq == 2 {
            assert_eq!(
                event,
                SessionEvent::AmbiguousReplay {
                    seq: 2,
                    frame: frame.clone()
                }
            );
        } else {
            assert_eq!(event, SessionEvent::Frame(frame.clone()));
        }
    }
    assert!(decoder.buffered().is_empty());
    assert_eq!(peer.last_received_seq(), 3);
}

#[test]
fn cumulative_ack_is_scoped_monotonic_idempotent_and_keeps_audit_rows() {
    for writer in WRITERS {
        let scratch = Scratch::new();
        let mut db = scratch.open(writer);
        for channel in channels(writer) {
            initialize(&mut db, channel);
            db.write_transaction(|tx| {
                for seq in 1..=3 {
                    ipc::enqueue(
                        tx,
                        channel,
                        ID,
                        seq,
                        &encoded(channel, seq, &[seq as u8]),
                        2,
                    )?;
                }
                Ok(())
            })
            .unwrap();
        }
        let channel = Channel::Execution;
        assert!(
            db.write_transaction(|tx| ipc::acknowledge_peer(tx, channel, "wrong-session", 2, 3))
                .is_err()
        );
        assert_eq!(pending(&db, channel).len(), 3);
        db.write_transaction(|tx| ipc::acknowledge_peer(tx, channel, ID, 2, 3))
            .unwrap();
        let once = state(&db, channel);
        db.write_transaction(|tx| ipc::acknowledge_peer(tx, channel, ID, 2, 99))
            .unwrap();
        assert_eq!(state(&db, channel), once);
        for ack in [1, 4] {
            assert!(
                db.write_transaction(|tx| ipc::acknowledge_peer(tx, channel, ID, ack, 4))
                    .is_err()
            );
        }
        assert_eq!(
            pending(&db, channel)
                .iter()
                .map(|r| r.seq)
                .collect::<Vec<_>>(),
            [3]
        );
        assert_eq!(pending(&db, Channel::Telemetry).len(), 3);
        db.read(|conn| {
            let mut stmt = conn.prepare(
                "SELECT acked_at_ns FROM ipc_outbox WHERE channel='EXECUTION' ORDER BY seq",
            )?;
            let acks = stmt
                .query_map([], |r| r.get::<_, Option<i64>>(0))?
                .collect::<Result<Vec<_>, _>>()?;
            assert_eq!(acks, [Some(3), Some(3), None]);
            Ok(())
        })
        .unwrap();
        drop(db);
        let db = scratch.open(writer);
        assert_eq!(state(&db, channel).peer_last_acked(), 2);
        assert_eq!(pending(&db, channel)[0].seq, 3);
    }
}

#[test]
fn inbound_effect_and_checkpoint_commit_or_roll_back_together() {
    for writer in WRITERS {
        let scratch = Scratch::new();
        let mut db = scratch.open(writer);
        let channel = Channel::Execution;
        initialize(&mut db, channel);
        db.write_transaction(|tx| {
            tx.execute_batch("CREATE TABLE effect_sentinel (seq INTEGER PRIMARY KEY)")?;
            Ok(())
        })
        .unwrap();
        let next = SessionState::new(channel, ID, 0, 1, 0, 1, 2).unwrap();
        let failed: Result<(), DomainError> = db.write_transaction(|tx| {
            tx.execute("INSERT INTO effect_sentinel VALUES (1)", [])?;
            ipc::persist_inbound(tx, &next)?;
            Err(DomainError::InvalidTransition)
        });
        assert!(failed.is_err());
        assert_eq!(state(&db, channel).last_received_seq(), 0);
        assert_eq!(
            db.read(|c| Ok(
                c.query_row("SELECT count(*) FROM effect_sentinel", [], |r| r
                    .get::<_, i64>(0))?
            ))
            .unwrap(),
            0
        );
        db.write_transaction(|tx| {
            tx.execute("INSERT INTO effect_sentinel VALUES (1)", [])?;
            ipc::persist_inbound(tx, &next)
        })
        .unwrap();
        drop(db);
        let db = scratch.open(writer);
        assert_eq!(state(&db, channel), next);
        assert_eq!(
            db.read(|c| Ok(
                c.query_row("SELECT count(*) FROM effect_sentinel", [], |r| r
                    .get::<_, i64>(0))?
            ))
            .unwrap(),
            1
        );
    }
}

#[test]
fn inbound_cannot_regress_any_watermark_or_bypass_outbound_evidence() {
    for writer in WRITERS {
        let scratch = Scratch::new();
        let mut db = scratch.open(writer);
        let channel = Channel::Execution;
        initialize(&mut db, channel);
        let current = SessionState::new(channel, ID, 1, 1, 1, 2, 4).unwrap();
        db.write_transaction(|tx| {
            ipc::enqueue(tx, channel, ID, 1, &encoded(channel, 1, b"intent"), 2)?;
            ipc::acknowledge_peer(tx, channel, ID, 1, 3)?;
            ipc::persist_inbound(tx, &current)
        })
        .unwrap();
        for (sent, acked, peer, received) in [
            (0, 1, 0, 2),
            (1, 0, 1, 2),
            (1, 1, 0, 2),
            (1, 1, 1, 1),
            (2, 1, 1, 2),
        ] {
            let bad = SessionState::new(channel, ID, sent, acked, peer, received, 5).unwrap();
            assert!(
                db.write_transaction(|tx| ipc::persist_inbound(tx, &bad))
                    .is_err()
            );
            assert_eq!(state(&db, channel), current);
        }
        let wrong = SessionState::new(channel, "other", 1, 2, 1, 2, 5).unwrap();
        assert!(
            db.write_transaction(|tx| ipc::persist_inbound(tx, &wrong))
                .is_err()
        );
    }
}

#[test]
fn corrupt_checkpoints_and_outbox_are_errors_never_empty_initialization() {
    let corruptions = [
        "UPDATE ipc_session_state SET last_sent_seq=X'01'",
        "UPDATE ipc_session_state SET last_acked_seq=X'01'",
        "UPDATE ipc_session_state SET peer_last_acked=X'01'",
        "UPDATE ipc_session_state SET last_received_seq=X'01'",
        "UPDATE ipc_session_state SET session_id='   '",
        "UPDATE ipc_session_state SET session_id=char(9)",
        "UPDATE ipc_session_state SET channel='OTHER'",
        "UPDATE ipc_session_state SET peer_last_acked=X'0000000000000002'",
        "UPDATE ipc_session_state SET peer_last_acked=X'0000000000000001'",
        "UPDATE ipc_session_state SET last_sent_seq=X'0000000000000000'",
        "UPDATE ipc_session_state SET last_sent_seq=X'0000000000000002'",
        "UPDATE ipc_session_state SET updated_at_ns=-1",
        "UPDATE ipc_session_state SET last_acked_seq=X'0000000000000001'",
        "UPDATE ipc_outbox SET seq=X'01'",
        "UPDATE ipc_outbox SET seq=X'0000000000000000'",
        "UPDATE ipc_outbox SET seq=X'0000000000000002'",
        "UPDATE ipc_outbox SET session_id='other-session'",
        "UPDATE ipc_outbox SET channel='OTHER'",
        "UPDATE ipc_outbox SET acked_at_ns=3",
        "UPDATE ipc_outbox SET acked_at_ns=-1",
        "UPDATE ipc_outbox SET created_at_ns=-1",
        "DELETE FROM ipc_session_state",
    ];
    for writer in WRITERS {
        for sql in corruptions {
            let scratch = Scratch::new();
            let mut db = scratch.open(writer);
            let channel = Channel::Execution;
            initialize(&mut db, channel);
            db.write_transaction(|tx| {
                ipc::enqueue(tx, channel, ID, 1, &encoded(channel, 1, b"retained"), 2)
            })
            .unwrap();
            let raw = Connection::open(&scratch.0).unwrap();
            raw.execute_batch("PRAGMA ignore_check_constraints=ON; PRAGMA foreign_keys=OFF")
                .unwrap();
            raw.execute_batch(sql).unwrap();
            let before: String = raw
                .query_row("SELECT hex(seq) || session_id FROM ipc_outbox", [], |r| {
                    r.get(0)
                })
                .unwrap();
            drop(db);
            let mut db = scratch.open(writer);
            assert!(
                db.read(|c| ipc::load_session(c, channel)).is_err(),
                "{writer}: {sql}"
            );
            assert!(
                db.read(|c| ipc::load_unacked(c, channel, ID)).is_err(),
                "{sql}"
            );
            assert!(
                db.write_transaction(|tx| ipc::initialize(tx, channel, ID, 3))
                    .is_err(),
                "{sql}"
            );
            assert_eq!(
                raw.query_row("SELECT hex(seq) || session_id FROM ipc_outbox", [], |r| {
                    r.get::<_, String>(0)
                })
                .unwrap(),
                before
            );
        }
    }
}

#[test]
fn storage_constraints_and_writer_fence_apply_to_ipc_mutations() {
    for writer in WRITERS {
        let scratch = Scratch::new();
        let mut old = scratch.open(writer);
        initialize(&mut old, Channel::Execution);
        assert_eq!(
            old.read(|c| Ok(c.query_row("PRAGMA synchronous", [], |r| r.get::<_, i64>(0))?))
                .unwrap(),
            2,
            "every writer commits FULL: {writer:?} carries irreversible command/receipt evidence"
        );
        for column in [
            "last_sent_seq",
            "last_acked_seq",
            "peer_last_acked",
            "last_received_seq",
        ] {
            for value in ["X'00'", "1"] {
                assert!(
                    old.write_transaction(|tx| {
                        tx.execute(
                            &format!("UPDATE ipc_session_state SET {column}={value}"),
                            [],
                        )?;
                        Ok(())
                    })
                    .is_err()
                );
            }
        }
        let new = scratch.open(writer);
        assert!(matches!(
            old.write_transaction(|tx| ipc::enqueue(tx, Channel::Execution, ID, 1, b"stale", 2)),
            Err(DomainError::LeaseLost)
        ));
        assert!(pending(&new, Channel::Execution).is_empty());
        assert_eq!(state(&new, Channel::Execution).last_sent_seq(), 0);
    }
}

#[test]
fn duplicate_evidence_is_rejected_even_when_storage_constraints_are_bypassed() {
    for writer in WRITERS {
        let scratch = Scratch::new();
        let mut db = scratch.open(writer);
        let channel = Channel::Execution;
        initialize(&mut db, channel);
        db.write_transaction(|tx| {
            ipc::enqueue(tx, channel, ID, 1, &encoded(channel, 1, b"duplicate"), 2)
        })
        .unwrap();
        // The real schema prevents duplicates before commit.
        assert!(
            db.write_transaction(|tx| {
                tx.execute("INSERT INTO ipc_outbox SELECT * FROM ipc_outbox", [])?;
                Ok(())
            })
            .is_err()
        );
        drop(db);
        let raw = Connection::open(&scratch.0).unwrap();
        raw.execute_batch(
            "CREATE TABLE damaged_outbox AS SELECT * FROM ipc_outbox;
            INSERT INTO damaged_outbox SELECT * FROM ipc_outbox;
            DROP TABLE ipc_outbox; ALTER TABLE damaged_outbox RENAME TO ipc_outbox;",
        )
        .unwrap();
        drop(raw);
        let db = scratch.open(writer);
        assert!(db.read(|c| ipc::load_session(c, channel)).is_err());
        assert!(db.read(|c| ipc::load_unacked(c, channel, ID)).is_err());
    }
}

#[test]
fn every_watermark_persists_max_and_ack_orders_across_signed_boundary() {
    for writer in WRITERS {
        for anchor in [(1_u64 << 63) - 2, u64::MAX - 2] {
            let scratch = Scratch::new();
            let mut db = scratch.open(writer);
            let channel = Channel::Execution;
            initialize(&mut db, channel);
            // Seed only peer-ACK-proven history; the required suffix is contiguous.
            db.write_transaction(|tx| {
                tx.execute(
                    "UPDATE ipc_session_state SET last_sent_seq=?1, peer_last_acked=?1",
                    [ipc::encode_sequence(anchor)],
                )?;
                Ok(())
            })
            .unwrap();
            for seq in [anchor + 1, anchor + 2] {
                db.write_transaction(|tx| {
                    ipc::enqueue(tx, channel, ID, seq, &encoded(channel, seq, b"unsigned"), 2)
                })
                .unwrap();
            }
            drop(db);
            let mut db = scratch.open(writer);
            assert_eq!(
                pending(&db, channel)
                    .iter()
                    .map(|r| r.seq)
                    .collect::<Vec<_>>(),
                [anchor + 1, anchor + 2]
            );
            let before = state(&db, channel);
            let failed: Result<(), DomainError> = db.write_transaction(|tx| {
                ipc::acknowledge_peer(tx, channel, ID, anchor + 1, 3)?;
                Err(DomainError::InvalidTransition)
            });
            assert!(failed.is_err());
            assert_eq!(state(&db, channel), before);
            assert_eq!(pending(&db, channel).len(), 2);
            db.write_transaction(|tx| ipc::acknowledge_peer(tx, channel, ID, anchor + 1, 3))
                .unwrap();
            assert_eq!(
                pending(&db, channel)
                    .iter()
                    .map(|r| r.seq)
                    .collect::<Vec<_>>(),
                [anchor + 2]
            );
            assert!(
                db.write_transaction(|tx| ipc::acknowledge_peer(tx, channel, ID, anchor, 4))
                    .is_err()
            );
            if anchor + 2 == u64::MAX {
                assert!(
                    db.write_transaction(|tx| ipc::enqueue(tx, channel, ID, 0, b"wrap", 5))
                        .is_err()
                );
                assert_eq!(pending(&db, channel).len(), 1);
            }
            let max = SessionState::new(channel, ID, anchor + 2, u64::MAX, anchor + 2, u64::MAX, 5)
                .unwrap();
            db.write_transaction(|tx| {
                ipc::acknowledge_peer(tx, channel, ID, anchor + 2, 4)?;
                ipc::persist_inbound(tx, &max)
            })
            .unwrap();
            drop(db);
            let db = scratch.open(writer);
            assert_eq!(state(&db, channel), max);
            assert!(pending(&db, channel).is_empty());
        }
    }
}

#[test]
fn peer_ack_rollback_keeps_watermark_and_all_audit_timestamps_unchanged() {
    for writer in WRITERS {
        let scratch = Scratch::new();
        let mut db = scratch.open(writer);
        let channel = Channel::Execution;
        initialize(&mut db, channel);
        db.write_transaction(|tx| {
            ipc::enqueue(tx, channel, ID, 1, &encoded(channel, 1, b"intent"), 2)
        })
        .unwrap();
        let before = state(&db, channel);
        let failed: Result<(), DomainError> = db.write_transaction(|tx| {
            ipc::acknowledge_peer(tx, channel, ID, 1, 3)?;
            Err(DomainError::InvalidTransition)
        });
        assert!(failed.is_err());
        assert_eq!(state(&db, channel), before);
        assert_eq!(pending(&db, channel).len(), 1);
    }
}

#[test]
fn gpt_0032_rejects_metadata_execution_one_with_telemetry_ninety_nine_bytes() {
    let frame = [
        0, 0, 0, 7, 0, 1, 2, 0, 0, 0, 0, 0, 0, 0, 99, 247, 69, 132, 7, 0, 255, 101, 120, 97, 99,
        116,
    ];
    assert_eq!(
        FrameHeader::decode_exact(stock_ipc::Channel::Telemetry, &frame)
            .unwrap()
            .seq,
        99
    );
    for writer in WRITERS {
        let scratch = Scratch::new();
        let mut db = scratch.open(writer);
        initialize(&mut db, Channel::Execution);
        assert!(
            db.write_transaction(|tx| ipc::enqueue(tx, Channel::Execution, ID, 1, &frame, 2))
                .is_err(),
            "GPT-0032 P0-1: contradictory encoded identity was committed"
        );
        assert_eq!(state(&db, Channel::Execution).last_sent_seq(), 0);
        assert!(pending(&db, Channel::Execution).is_empty());
    }
}

#[test]
fn gpt_0032_rejects_restart_with_deleted_middle_of_required_replay_interval() {
    let frames = [
        [
            0, 0, 0, 7, 0, 1, 1, 0, 0, 0, 0, 0, 0, 0, 1, 76, 67, 151, 51, 0, 255, 101, 120, 97, 99,
            116,
        ],
        [
            0, 0, 0, 7, 0, 1, 1, 0, 0, 0, 0, 0, 0, 0, 2, 194, 204, 144, 208, 0, 255, 101, 120, 97,
            99, 116,
        ],
        [
            0, 0, 0, 7, 0, 1, 1, 0, 0, 0, 0, 0, 0, 0, 3, 14, 102, 144, 78, 0, 255, 101, 120, 97,
            99, 116,
        ],
    ];
    for writer in WRITERS {
        let scratch = Scratch::new();
        let mut db = scratch.open(writer);
        initialize(&mut db, Channel::Execution);
        db.write_transaction(|tx| {
            for (index, frame) in frames.iter().enumerate() {
                ipc::enqueue(tx, Channel::Execution, ID, index as u64 + 1, frame, 2)?;
            }
            Ok(())
        })
        .unwrap();
        drop(db);
        let raw = Connection::open(&scratch.0).unwrap();
        raw.execute(
            "DELETE FROM ipc_outbox WHERE seq=?1",
            [ipc::encode_sequence(2)],
        )
        .unwrap();
        drop(raw);
        let db = scratch.open(writer);
        let checkpoint = db.read(|c| ipc::load_session(c, Channel::Execution));
        let replay = db.read(|c| ipc::load_unacked(c, Channel::Execution, ID));
        assert!(
            checkpoint.is_err() && replay.is_err(),
            "GPT-0032 P0-2: checkpoint={checkpoint:?}, replay={replay:?}"
        );
    }
}

#[test]
fn restart_requires_every_sequence_above_peer_ack_including_both_endpoints() {
    for writer in WRITERS {
        for ack in 0..=3 {
            for deleted in 1..=3 {
                let scratch = Scratch::new();
                let mut db = scratch.open(writer);
                let channel = Channel::Execution;
                initialize(&mut db, channel);
                db.write_transaction(|tx| {
                    for seq in 1..=3 {
                        ipc::enqueue(tx, channel, ID, seq, &encoded(channel, seq, b"interval"), 2)?;
                    }
                    ipc::acknowledge_peer(tx, channel, ID, ack, 3)
                })
                .unwrap();
                drop(db);
                let raw = Connection::open(&scratch.0).unwrap();
                raw.execute(
                    "DELETE FROM ipc_outbox WHERE seq=?1",
                    [ipc::encode_sequence(deleted)],
                )
                .unwrap();
                drop(raw);
                let mut db = scratch.open(writer);
                let checkpoint = db.read(|c| ipc::load_session(c, channel));
                let replay = db.read(|c| ipc::load_unacked(c, channel, ID));
                if deleted <= ack {
                    // Only cumulative peer ACK proves a prefix needs no replay.
                    assert_eq!(checkpoint.unwrap().unwrap().peer_last_acked(), ack);
                    assert_eq!(
                        replay.unwrap().iter().map(|f| f.seq).collect::<Vec<_>>(),
                        ((ack + 1)..=3).collect::<Vec<_>>()
                    );
                } else {
                    assert!(
                        checkpoint.is_err() && replay.is_err(),
                        "ack={ack}, deleted={deleted}"
                    );
                    assert!(
                        db.write_transaction(|tx| ipc::initialize(tx, channel, ID, 4))
                            .is_err()
                    );
                    assert!(
                        db.write_transaction(|tx| ipc::enqueue(
                            tx,
                            channel,
                            ID,
                            4,
                            &encoded(channel, 4, b"next"),
                            4
                        ))
                        .is_err()
                    );
                    // A later ACK must never launder missing evidence.
                    assert!(
                        db.write_transaction(|tx| ipc::acknowledge_peer(tx, channel, ID, 3, 4))
                            .is_err()
                    );
                    let inbound = SessionState::new(channel, ID, 3, 1, ack, 1, 4).unwrap();
                    assert!(
                        db.write_transaction(|tx| ipc::persist_inbound(tx, &inbound))
                            .is_err()
                    );
                    assert_eq!(
                        db.read(|c| Ok(c.query_row(
                            "SELECT peer_last_acked FROM ipc_session_state",
                            [],
                            |r| r.get::<_, Vec<u8>>(0)
                        )?))
                        .unwrap(),
                        ipc::encode_sequence(ack)
                    );
                }
            }
        }
    }
}

#[test]
fn empty_replay_is_legal_only_when_peer_ack_equals_last_sent() {
    for writer in WRITERS {
        for high in [0, 1, (1_u64 << 63) - 1, 1_u64 << 63, u64::MAX] {
            for ack in [0, high] {
                let scratch = Scratch::new();
                let mut db = scratch.open(writer);
                initialize(&mut db, Channel::Execution);
                db.write_transaction(|tx| {
                    tx.execute(
                        "UPDATE ipc_session_state SET last_sent_seq=?1, peer_last_acked=?2",
                        params![ipc::encode_sequence(high), ipc::encode_sequence(ack)],
                    )?;
                    Ok(())
                })
                .unwrap();
                drop(db);
                let db = scratch.open(writer);
                let checkpoint = db.read(|c| ipc::load_session(c, Channel::Execution));
                let replay = db.read(|c| ipc::load_unacked(c, Channel::Execution, ID));
                assert_eq!(checkpoint.is_ok(), ack == high, "high={high}, ack={ack}");
                assert_eq!(replay.is_ok(), ack == high, "high={high}, ack={ack}");
            }
        }
    }
}

#[test]
fn checkpoint_and_replay_reads_respect_one_snapshot_without_committing_callers_work() {
    for writer in WRITERS {
        let scratch = Scratch::new();
        let mut db = scratch.open(writer);
        let channel = Channel::Execution;
        initialize(&mut db, channel);
        db.write_transaction(|tx| {
            ipc::enqueue(tx, channel, ID, 1, &encoded(channel, 1, b"snapshot"), 2)
        })
        .unwrap();
        db.read(|conn| {
            let tx = conn.unchecked_transaction()?;
            // Pin the caller's read snapshot before an independent writer deletes.
            tx.query_row("SELECT last_sent_seq FROM ipc_session_state", [], |r| {
                r.get::<_, Vec<u8>>(0)
            })?;
            let raw = Connection::open(&scratch.0)?;
            raw.execute("DELETE FROM ipc_outbox", [])?;
            assert_eq!(ipc::load_session(&tx, channel)?.unwrap().last_sent_seq(), 1);
            assert_eq!(ipc::load_unacked(&tx, channel, ID)?.len(), 1);
            assert!(!tx.is_autocommit());
            tx.commit()?;
            assert!(ipc::load_session(conn, channel).is_err());
            assert!(conn.is_autocommit());
            assert!(ipc::load_unacked(conn, channel, ID).is_err());
            assert!(conn.is_autocommit());
            Ok(())
        })
        .unwrap();
    }
}

/// A connection's first checkpoint read walks every retained acknowledged frame
/// (2,764,608 frames / 916 MB in execd's file on 2026-10-01, 30–41 s on a cold
/// cache). Taken under a read snapshot it holds no write lock — the lease keeper
/// beside it commits at once — and the watermark it commits spares the next read,
/// the one inside the opening write transaction, that walk. Only an acknowledged
/// frame changed behind the watermark tells the two reads apart: a connection
/// without it walks every frame again and refuses.
#[test]
fn first_checkpoint_walk_under_a_read_snapshot_takes_no_write_lock_and_leaves_its_watermark() {
    for writer in WRITERS {
        let scratch = Scratch::new();
        let mut db = scratch.open(writer);
        let channel = Channel::Execution;
        initialize(&mut db, channel);
        db.write_transaction(|tx| {
            for seq in 1..=3 {
                ipc::enqueue(
                    tx,
                    channel,
                    ID,
                    seq,
                    &encoded(channel, seq, &[seq as u8]),
                    2,
                )?;
            }
            ipc::acknowledge_peer(tx, channel, ID, 2, 10)
        })
        .unwrap();
        drop(db);
        let mut db = scratch.open(writer);
        let keeper = Connection::open(&scratch.0).unwrap();
        keeper.busy_timeout(std::time::Duration::ZERO).unwrap();
        db.read(|conn| {
            let tx = conn.unchecked_transaction()?;
            assert_eq!(
                ipc::load_session(&tx, channel)?.unwrap().peer_last_acked(),
                2
            );
            keeper.execute_batch(
                "BEGIN IMMEDIATE;
                 UPDATE writer_lease SET heartbeat_ns = heartbeat_ns + 1;
                 COMMIT;",
            )?;
            tx.commit()?;
            Ok(())
        })
        .unwrap();
        keeper
            .execute(
                "UPDATE ipc_outbox SET frame = ?1 WHERE seq = ?2",
                params![b"rewritten".to_vec(), ipc::encode_sequence(1).to_vec()],
            )
            .unwrap();
        let state = db
            .write_transaction(|tx| ipc::initialize(tx, channel, ID, 20))
            .unwrap();
        assert_eq!((state.peer_last_acked(), state.last_sent_seq()), (2, 3));
        drop(db);
        let db = scratch.open(writer);
        assert!(db.read(|conn| ipc::load_session(conn, channel)).is_err());
    }
}

fn hostile_encoded_frames() -> Vec<Vec<u8>> {
    // Frozen valid v1 execution/1 bytes, independent of the encoder under test.
    let valid = vec![
        0, 0, 0, 7, 0, 1, 1, 0, 0, 0, 0, 0, 0, 0, 1, 76, 67, 151, 51, 0, 255, 101, 120, 97, 99, 116,
    ];
    assert_eq!(valid, encoded(Channel::Execution, 1, b"\0\xffexact"));
    let mut bad = vec![
        // Valid CRCs: channel mismatch, sequence mismatch, and both together.
        encoded(Channel::Telemetry, 1, b"\0\xffexact"),
        encoded(Channel::Execution, 2, b"\0\xffexact"),
        encoded(Channel::Telemetry, 99, b"\0\xffexact"),
        valid.repeat(2),
    ];
    let mut trailing = valid.clone();
    trailing.push(0);
    bad.push(trailing);
    for end in 0..valid.len() {
        bad.push(valid[..end].to_vec());
    }
    for index in 0..valid.len() {
        let mut damaged = valid.clone();
        damaged[index] ^= 0x80;
        bad.push(damaged);
    }
    bad
}

#[test]
fn invalid_wire_identity_or_corruption_rolls_back_the_domain_effect_before_commit() {
    for writer in WRITERS {
        let scratch = Scratch::new();
        let mut db = scratch.open(writer);
        let channel = Channel::Execution;
        initialize(&mut db, channel);
        db.write_transaction(|tx| {
            tx.execute_batch("CREATE TABLE rejected_effect(id INTEGER PRIMARY KEY)")?;
            Ok(())
        })
        .unwrap();
        let before = state(&db, channel);
        for (case, bytes) in hostile_encoded_frames().iter().enumerate() {
            assert!(
                db.write_transaction(|tx| {
                    tx.execute("INSERT INTO rejected_effect VALUES (1)", [])?;
                    ipc::enqueue(tx, channel, ID, 1, bytes, 2)
                })
                .is_err(),
                "hostile wire case {case}"
            );
            assert_eq!(state(&db, channel), before);
            assert!(pending(&db, channel).is_empty());
            assert_eq!(
                db.read(|c| Ok(c
                    .query_row("SELECT count(*) FROM rejected_effect", [], |r| r
                        .get::<_, i64>(0))?))
                    .unwrap(),
                0
            );
        }
    }
}

#[test]
fn restart_validates_actual_bytes_even_for_retained_acknowledged_audit_rows() {
    for writer in WRITERS {
        for ack in [0, 1] {
            for (case, bytes) in hostile_encoded_frames().iter().enumerate() {
                let scratch = Scratch::new();
                let mut db = scratch.open(writer);
                let channel = Channel::Execution;
                initialize(&mut db, channel);
                db.write_transaction(|tx| {
                    ipc::enqueue(tx, channel, ID, 1, &encoded(channel, 1, b"retained"), 2)?;
                    ipc::acknowledge_peer(tx, channel, ID, ack, 3)
                })
                .unwrap();
                drop(db);
                let raw = Connection::open(&scratch.0).unwrap();
                raw.execute("UPDATE ipc_outbox SET frame=?1", [bytes])
                    .unwrap();
                drop(raw);
                let mut db = scratch.open(writer);
                for requested in Channel::ALL {
                    assert!(
                        db.read(|c| ipc::load_session(c, requested)).is_err(),
                        "ack={ack}, case={case}"
                    );
                    assert!(
                        db.read(|c| ipc::load_unacked(c, requested, ID)).is_err(),
                        "ack={ack}, case={case}"
                    );
                }
                assert!(
                    db.write_transaction(|tx| ipc::acknowledge_peer(tx, channel, ID, 1, 4))
                        .is_err()
                );
            }
        }
    }
}

/// Owner decision 2026-09-29: acknowledged frames past retention are deleted, oldest first and
/// at most `limit` at a time; the unacknowledged tail is never touched and a restart still
/// validates what remains (acknowledged rows rise strictly, they need not be contiguous).
#[test]
fn pruning_deletes_only_acknowledged_frames_past_the_cutoff() {
    for writer in WRITERS {
        let scratch = Scratch::new();
        let mut db = scratch.open(writer);
        let channel = Channel::Execution;
        initialize(&mut db, channel);
        db.write_transaction(|tx| {
            for seq in 1..=5 {
                ipc::enqueue(
                    tx,
                    channel,
                    ID,
                    seq,
                    &encoded(channel, seq, &[seq as u8]),
                    2,
                )?;
            }
            ipc::acknowledge_peer(tx, channel, ID, 3, 10)?;
            ipc::acknowledge_peer(tx, channel, ID, 4, 100)
        })
        .unwrap();
        let seqs = |db: &WriterConnection| {
            db.read(|c| {
                let mut stmt = c.prepare("SELECT seq FROM ipc_outbox ORDER BY seq")?;
                let rows = stmt
                    .query_map([], |r| r.get::<_, Vec<u8>>(0))?
                    .collect::<Result<Vec<_>, _>>()?;
                Ok(rows
                    .iter()
                    .map(|b| ipc::decode_sequence(b).unwrap())
                    .collect::<Vec<_>>())
            })
            .unwrap()
        };
        assert_eq!(
            db.write_transaction(|tx| ipc::prune_acknowledged(tx, 50, 2))
                .unwrap(),
            2
        );
        assert_eq!(seqs(&db), [3, 4, 5]);
        assert_eq!(
            db.write_transaction(|tx| ipc::prune_acknowledged(tx, 50, 2))
                .unwrap(),
            1
        );
        assert_eq!(seqs(&db), [4, 5]);
        drop(db);
        let mut db = scratch.open(writer);
        assert_eq!(state(&db, channel).peer_last_acked(), 4);
        assert_eq!(
            pending(&db, channel)
                .iter()
                .map(|r| r.seq)
                .collect::<Vec<_>>(),
            [5]
        );
        assert_eq!(
            db.write_transaction(|tx| ipc::prune_acknowledged(tx, 1_000, 2_000))
                .unwrap(),
            1
        );
        assert_eq!(seqs(&db), [5]);
        drop(db);
        let db = scratch.open(writer);
        assert_eq!(
            pending(&db, channel)
                .iter()
                .map(|r| r.seq)
                .collect::<Vec<_>>(),
            [5]
        );
    }
}

/// Upgrade each peer from the preceding deployed schema without rewriting evidence.
/// The retention query must seek its cutoff without scanning or sorting the outbox.
#[test]
fn retention_upgrade_preserves_pending_evidence_and_uses_a_bounded_seek() {
    for writer in WRITERS {
        let scratch = Scratch::new();
        // The generation before the retention index: runtime 10 (generation 12's
        // truth checkpoint, generation 13's receipt index, generation 14's
        // counterfactual ledger, generation 15's candidate tags and generation
        // 17's runner display facts and candidate supersessions follow the
        // index), execution 5 (generation 7's receipt index follows it).
        let (previous, version) = match writer {
            WriterId::StockRuntime => (
                RUNTIME_DDL_28
                    .strip_suffix(RUNNER_CANDIDATE_LISTS_DDL_28)
                    .and_then(|ddl| ddl.strip_suffix(sqlite::JUDGE_VIEW_DDL))
                    .and_then(|ddl| ddl.strip_suffix(CANDIDATE_SCENARIO_HISTORY_DDL_28))
                    .and_then(|ddl| ddl.strip_suffix(sqlite::KILL_SCOPES_DDL))
                    .and_then(|ddl| ddl.strip_suffix(sqlite::RUNNER_CONFLUENCE_DDL))
                    .and_then(|ddl| ddl.strip_suffix(sqlite::LOT_ACTIONS_DDL))
                    .and_then(|ddl| ddl.strip_suffix(sqlite::NAV_POINT_DDL))
                    .and_then(|ddl| ddl.strip_suffix(sqlite::MANAGE_HOLD_DDL))
                    .and_then(|ddl| ddl.strip_suffix(RESEARCH_ATTEMPT_DDL_28))
                    .and_then(|ddl| ddl.strip_suffix(sqlite::CANDIDATE_SUPERSESSION_DDL))
                    .and_then(|ddl| ddl.strip_suffix(sqlite::RUNNER_FACTS_DDL))
                    .and_then(|ddl| ddl.strip_suffix(CANDIDATE_TAG_DDL_28))
                    .and_then(|ddl| ddl.strip_suffix(COUNTERFACTUAL_DDL_28))
                    .and_then(|ddl| ddl.strip_suffix(sqlite::RECEIPT_RETENTION_DDL))
                    .and_then(|ddl| ddl.strip_suffix(TRUTH_CHECKPOINT_DDL_28))
                    .and_then(|ddl| ddl.strip_suffix(sqlite::IPC_RETENTION_DDL))
                    .expect("additive indexes and checkpoint tables"),
                10,
            ),
            WriterId::StockExecd => (
                sqlite::EXECUTION_DDL
                    .strip_suffix(sqlite::RECEIPT_RETENTION_DDL)
                    .and_then(|ddl| ddl.strip_suffix(sqlite::IPC_RETENTION_DDL))
                    .expect("additive indexes"),
                5,
            ),
            _ => unreachable!(),
        };
        let mut db = sqlite::open_with_wal(
            &scratch.0,
            writer,
            previous,
            version,
            sqlite::durability_for(writer),
        )
        .unwrap();
        initialize(&mut db, Channel::Execution);
        db.write_transaction(|tx| {
            for seq in 1..=3 {
                ipc::enqueue(
                    tx,
                    Channel::Execution,
                    ID,
                    seq,
                    &encoded(Channel::Execution, seq, &[seq as u8]),
                    2,
                )?;
            }
            ipc::acknowledge_peer(tx, Channel::Execution, ID, 2, 10)
        })
        .unwrap();
        let pending_before = pending(&db, Channel::Execution);
        drop(db);
        let mut db = scratch.open(writer);
        assert_eq!(pending(&db, Channel::Execution), pending_before);
        db.read(|conn| {
            let mut stmt = conn.prepare(
                "EXPLAIN QUERY PLAN DELETE FROM ipc_outbox
                 WHERE (channel, session_id, seq) IN (
                   SELECT channel, session_id, seq FROM ipc_outbox
                   WHERE acked_at_ns IS NOT NULL AND acked_at_ns < ?1
                   ORDER BY acked_at_ns, channel, session_id, seq LIMIT ?2)",
            )?;
            let plan = stmt
                .query_map(params![50, 2], |row| row.get::<_, String>(3))?
                .collect::<Result<Vec<_>, _>>()?;
            assert!(
                plan.iter().any(|line| line.contains("COVERING INDEX")),
                "{plan:?}"
            );
            assert!(
                !plan
                    .iter()
                    .any(|line| line.contains("SCAN ipc_outbox") || line.contains("TEMP B-TREE")),
                "{plan:?}"
            );
            Ok(())
        })
        .unwrap();
        assert_eq!(
            db.write_transaction(|tx| ipc::prune_acknowledged(tx, 10, 2))
                .unwrap(),
            0
        );
        assert_eq!(
            db.write_transaction(|tx| ipc::prune_acknowledged(tx, 11, 1))
                .unwrap(),
            1
        );
        assert_eq!(pending(&db, Channel::Execution), pending_before);
    }
}

/// Runtime 12 → 13 and execution 6 → 7 add the restatement-receipt range index
/// and nothing else: every receipt — restatements and every other class — is
/// carried across unchanged, and the owner's chunked prune seeks the index in
/// deletion order instead of scanning or sorting the receipts.
#[test]
fn receipt_retention_upgrade_keeps_every_receipt_and_uses_a_bounded_seek() {
    for writer in WRITERS {
        let scratch = Scratch::new();
        let (previous, version) = match writer {
            WriterId::StockRuntime => (
                RUNTIME_DDL_28
                    .strip_suffix(RUNNER_CANDIDATE_LISTS_DDL_28)
                    .and_then(|ddl| ddl.strip_suffix(sqlite::JUDGE_VIEW_DDL))
                    .and_then(|ddl| ddl.strip_suffix(CANDIDATE_SCENARIO_HISTORY_DDL_28))
                    .and_then(|ddl| ddl.strip_suffix(sqlite::KILL_SCOPES_DDL))
                    .and_then(|ddl| ddl.strip_suffix(sqlite::RUNNER_CONFLUENCE_DDL))
                    .and_then(|ddl| ddl.strip_suffix(sqlite::LOT_ACTIONS_DDL))
                    .and_then(|ddl| ddl.strip_suffix(sqlite::NAV_POINT_DDL))
                    .and_then(|ddl| ddl.strip_suffix(sqlite::MANAGE_HOLD_DDL))
                    .and_then(|ddl| ddl.strip_suffix(RESEARCH_ATTEMPT_DDL_28))
                    .and_then(|ddl| ddl.strip_suffix(sqlite::CANDIDATE_SUPERSESSION_DDL))
                    .and_then(|ddl| ddl.strip_suffix(sqlite::RUNNER_FACTS_DDL))
                    .and_then(|ddl| ddl.strip_suffix(CANDIDATE_TAG_DDL_28))
                    .and_then(|ddl| ddl.strip_suffix(COUNTERFACTUAL_DDL_28))
                    .and_then(|ddl| ddl.strip_suffix(sqlite::RECEIPT_RETENTION_DDL))
                    .expect("additive index and ledgers"),
                12,
            ),
            WriterId::StockExecd => (
                sqlite::EXECUTION_DDL
                    .strip_suffix(sqlite::RECEIPT_RETENTION_DDL)
                    .expect("additive index"),
                6,
            ),
            _ => unreachable!(),
        };
        let mut db = sqlite::open_with_wal(
            &scratch.0,
            writer,
            previous,
            version,
            sqlite::durability_for(writer),
        )
        .unwrap();
        db.write_transaction(|tx| {
            for (key, outcome, at) in [
                ("stock-host.reconcile.v1:truth:a", "EXECUTION_TRUTH", 5_i64),
                ("stock-host.reconcile.v1:truth:b", "EXECUTION_TRUTH", 50),
                ("stock-host.reconcile.v1:intent:c", "EXECUTION_INTENT", 1),
                ("stock-host.reconcile.v1:keep", "RECONCILE_REQUESTED", 1),
            ] {
                tx.execute(
                    "INSERT INTO idempotency_keys(idempotency_key,scope,request_hash,outcome,created_at_ns) \
                     VALUES (?1,'stock-host.reconcile.v1','h',?2,?3)",
                    params![key, outcome, at],
                )?;
            }
            Ok(())
        })
        .unwrap();
        let rows = |db: &WriterConnection| {
            db.read(|c| {
                let mut stmt = c.prepare(
                    "SELECT idempotency_key, outcome, created_at_ns FROM idempotency_keys ORDER BY 1",
                )?;
                let rows = stmt
                    .query_map([], |r| {
                        Ok((
                            r.get::<_, String>(0)?,
                            r.get::<_, String>(1)?,
                            r.get::<_, i64>(2)?,
                        ))
                    })?
                    .collect::<Result<Vec<_>, _>>()?;
                Ok(rows)
            })
            .unwrap()
        };
        let before = rows(&db);
        drop(db);
        let db = scratch.open(writer);
        assert_eq!(
            rows(&db),
            before,
            "{writer:?}: the migration deletes nothing"
        );
        db.read(|conn| {
            let version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
            assert_eq!(
                version,
                match writer {
                    WriterId::StockRuntime => sqlite::RUNTIME_SCHEMA_VERSION,
                    _ => sqlite::EXECUTION_SCHEMA_VERSION,
                }
            );
            let mut stmt = conn.prepare(
                "EXPLAIN QUERY PLAN DELETE FROM idempotency_keys WHERE rowid IN (
                   SELECT rowid FROM idempotency_keys INDEXED BY ix_idempotency_truth_retention
                   WHERE outcome = 'EXECUTION_TRUTH' AND scope = 'stock-host.reconcile.v1'
                     AND created_at_ns < ?1
                   ORDER BY created_at_ns LIMIT ?2)",
            )?;
            let plan = stmt
                .query_map(params![10, 2], |row| row.get::<_, String>(3))?
                .collect::<Result<Vec<_>, _>>()?;
            assert!(
                plan.iter()
                    .any(|line| line.contains("ix_idempotency_truth_retention")),
                "{plan:?}"
            );
            assert!(
                !plan.iter().any(|line| line.contains("TEMP B-TREE")),
                "{plan:?}"
            );
            Ok(())
        })
        .unwrap();
    }
}

/// `EXECUTION_LIVE` (STAGE-BOUNDARIES §9-5) is the runtime's second execution
/// link: its file keeps that session beside `EXECUTION`, each with its own
/// sequence, and its frames are execution frames on the wire. An execd's file
/// refuses it — an execd holds one link.
#[test]
fn the_live_link_is_the_runtimes_alone_and_its_own_session() {
    let scratch = Scratch::new();
    let mut db = scratch.open(WriterId::StockRuntime);
    initialize(&mut db, Channel::Execution);
    db.write_transaction(|tx| {
        ipc::initialize(tx, Channel::ExecutionLive, "stable-session.live", 1)
    })
    .unwrap();
    db.write_transaction(|tx| {
        ipc::enqueue(
            tx,
            Channel::Execution,
            ID,
            1,
            &encoded(Channel::Execution, 1, b"a"),
            2,
        )?;
        ipc::enqueue(
            tx,
            Channel::ExecutionLive,
            "stable-session.live",
            1,
            &encoded(Channel::ExecutionLive, 1, b"b"),
            2,
        )?;
        ipc::enqueue(
            tx,
            Channel::ExecutionLive,
            "stable-session.live",
            2,
            &encoded(Channel::ExecutionLive, 2, b"c"),
            2,
        )
    })
    .unwrap();
    assert_eq!(state(&db, Channel::Execution).last_sent_seq(), 1);
    let live = db
        .read(|conn| ipc::load_session(conn, Channel::ExecutionLive))
        .unwrap()
        .unwrap();
    assert_eq!(
        (live.session_id(), live.last_sent_seq()),
        ("stable-session.live", 2)
    );
    let frames = db
        .read(|conn| ipc::load_unacked(conn, Channel::ExecutionLive, "stable-session.live"))
        .unwrap();
    assert_eq!(
        frames.iter().map(|frame| frame.seq).collect::<Vec<_>>(),
        [1, 2]
    );
    assert_eq!(pending(&db, Channel::Execution).len(), 1);

    let scratch = Scratch::new();
    let mut db = scratch.open(WriterId::StockExecd);
    assert!(
        db.write_transaction(|tx| ipc::initialize(tx, Channel::ExecutionLive, ID, 1))
            .is_err(),
        "an execd's file has no second link"
    );
}
