//! Bounded retention of broker-truth restatement receipts (`runtime.sqlite`
//! generation 13, `execution.sqlite` generation 7).
//!
//! Every `Wire::ExecutionTruth` frame leaves one `idempotency_keys` row in
//! execd's file and one in the runtime's, and nothing removed them: 2.76 M
//! rows a file on the 2026-10-01 copy. Past the acknowledged-outbox retention
//! (seven days) both peers now delete them in short chunks — that class and no
//! other. These goldens run the real frames both ways: the expired receipts go
//! in both files, every other receipt class stays, the truth itself is
//! untouched, and a duplicate of a frame still in flight is still recognised —
//! before and after both peers restart.
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use rusqlite::Connection;
use stock_domain::instrument::InstrumentId;
use stock_domain::numeric::Qty;
use stock_domain::sqlite::LeasePolicy;
use stock_host::execution::{ObservationScope, ReconcileObservation};
use stock_host::safety::Compatibility;
use stock_host::service::{HostService, Request, Time};
use stock_ipc::{Channel, Frame, FrameHeader, HEADER_BYTES, PROTOCOL_VERSION};
use stock_runtime::lifecycle::ServiceKind as K;

/// 2026-09-22T00:00:00Z: a wall reading far enough from the epoch that a
/// seven-day cutoff is a real instant.
const BASE: i64 = 1_790_035_200_000_000_000;
const DAY: i64 = 86_400_000_000_000;

/// The wall clock reads `wall` days after [`BASE`]; the monotonic frame only
/// ever steps by one, so the lease is never what moves.
fn at(step: i64, wall_days: i64) -> Time {
    Time {
        monotonic_ns: step,
        unix_ns: BASE + wall_days * DAY + step,
    }
}

fn policy() -> LeasePolicy {
    LeasePolicy::new(1_000, 100, 10).unwrap()
}

fn compatibility() -> Compatibility {
    Compatibility {
        release_identity: "a".repeat(64),
        runtime_schema: stock_domain::sqlite::RUNTIME_SCHEMA_VERSION,
        execution_schema: stock_domain::sqlite::EXECUTION_SCHEMA_VERSION,
        protocol: PROTOCOL_VERSION,
    }
}

struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "stock-host-receipt-retention-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }
    fn open(&self, kind: K, now: Time) -> HostService {
        stock_host::safety::select_rust(&self.0, &self.0).unwrap();
        let mut host = HostService::open(&self.0, kind, "test-session", now, policy(), 80).unwrap();
        host.select_release(compatibility()).unwrap();
        host
    }
    fn db(&self, kind: K) -> Connection {
        Connection::open(self.0.join(if kind == K::Runtime {
            "runtime.sqlite"
        } else {
            "execution.sqlite"
        }))
        .unwrap()
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct Pair {
    runtime: HostService,
    execd: HostService,
    step: i64,
    wall_days: i64,
}
impl Pair {
    fn now(&mut self) -> Time {
        self.step += 1;
        at(self.step, self.wall_days)
    }
    fn connect(&mut self) {
        let now = self.now();
        let rh = self.runtime.begin_connection(now).unwrap();
        let eh = self.execd.begin_connection(now).unwrap();
        self.runtime.receive_frame(eh, now).unwrap();
        self.execd.receive_frame(rh, now).unwrap();
    }
    /// Every committed frame both ways until both outboxes are empty.
    fn pump(&mut self) {
        for _ in 0..16 {
            let now = self.now();
            let mut moved = false;
            for frame in self.runtime.replay(now).unwrap() {
                moved = true;
                if let Some(ack) = self.execd.receive_frame(frame, now).unwrap() {
                    self.runtime.receive_frame(ack, now).unwrap();
                }
            }
            for frame in self.execd.replay(now).unwrap() {
                moved = true;
                if let Some(ack) = self.runtime.receive_frame(frame, now).unwrap() {
                    self.execd.receive_frame(ack, now).unwrap();
                }
            }
            if !moved {
                return;
            }
        }
        panic!("execution frames never settled");
    }
    fn restate(&mut self, id: &str) {
        let now = self.now();
        self.execd
            .reconcile_execution(observation(id, now), now)
            .unwrap();
        self.pump();
    }
}

/// A matched flat answer. Consecutive ones alternate their listing scope (odd
/// and even names): each is a new answer, never a repeat of the last, so each
/// is its own full `ExecutionTruth` frame.
fn observation(id: &str, now: Time) -> ReconcileObservation {
    let odd = id
        .bytes()
        .last()
        .is_some_and(|digit| (digit - b'0') % 2 == 1);
    ReconcileObservation {
        observation_id: id.into(),
        account_id: "KR-ACCT-1".into(),
        instrument_id: InstrumentId::new("KR:005930").unwrap(),
        observed_at_ns: now.unix_ns,
        valid_until_ns: now.unix_ns + 15_000_000_000,
        position_qty: Some(Qty::new(0, 0).unwrap()),
        orders: Vec::new(),
        scope: if odd {
            ObservationScope::AllOrders
        } else {
            ObservationScope::OpenOrders
        },
    }
}

/// `(EXECUTION_TRUTH receipts, other receipts)` of one file.
fn receipts(db: &Connection) -> (i64, i64) {
    let count = |sql: &str| db.query_row(sql, [], |r| r.get::<_, i64>(0)).unwrap();
    (
        count("SELECT count(*) FROM idempotency_keys WHERE outcome='EXECUTION_TRUTH'"),
        count("SELECT count(*) FROM idempotency_keys WHERE outcome IS NOT 'EXECUTION_TRUTH'"),
    )
}

fn truth(db: &Connection) -> (String, String, String) {
    db.query_row(
        "SELECT observation_id, state, evidence_json FROM execution_truth \
         WHERE account_id='KR-ACCT-1' AND instrument_id='KR:005930'",
        [],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )
    .unwrap()
}

/// The last truth frame execd committed, exactly as it went out.
fn last_truth_frame(db: &Connection) -> Frame {
    let bytes: Vec<u8> = db
        .query_row(
            "SELECT frame FROM ipc_outbox WHERE channel='EXECUTION' ORDER BY seq DESC LIMIT 1",
            [],
            |r| r.get(0),
        )
        .unwrap();
    let header = FrameHeader::decode_exact(Channel::Execution, &bytes).unwrap();
    Frame::new(Channel::Execution, header.seq, &bytes[HEADER_BYTES..]).unwrap()
}

#[test]
fn expired_restatement_receipts_go_in_both_files_and_replay_stays_idempotent() {
    let dir = Temp::new();
    let mut pair = Pair {
        runtime: dir.open(K::Runtime, at(0, 0)),
        execd: dir.open(K::Execd, at(0, 0)),
        step: 0,
        wall_days: 0,
    };
    pair.connect();
    // A receipt of another class, in both files: a human reconcile request.
    let now = pair.now();
    pair.runtime
        .request(
            Request::Reconcile {
                request_id: "keep-1".into(),
            },
            now,
        )
        .unwrap();
    pair.pump();
    pair.restate("obs-1");
    pair.restate("obs-2");
    let (runtime_db, execd_db) = (dir.db(K::Runtime), dir.db(K::Execd));
    let other = (receipts(&runtime_db).1, receipts(&execd_db).1);
    assert!(other.0 >= 1 && other.1 >= 1, "{other:?}");
    assert_eq!(receipts(&runtime_db).0, 2);
    assert_eq!(receipts(&execd_db).0, 2);

    // Eight days on, one more restatement: its receive (runtime) and its
    // acknowledgement (execd) each prune what is past seven days.
    pair.wall_days = 8;
    pair.restate("obs-3");
    assert_eq!(
        receipts(&runtime_db),
        (1, other.0),
        "runtime: only obs-3's stays"
    );
    assert_eq!(
        receipts(&execd_db),
        (1, other.1),
        "execd: only obs-3's stays"
    );
    let (id, state, evidence) = truth(&runtime_db);
    assert_eq!((id.as_str(), state.as_str()), ("obs-3", "MATCHED"));
    assert_eq!(truth(&execd_db).0, "obs-3");

    // A duplicate of the frame still in flight is a duplicate, not a new
    // truth and not corruption: the receipt it is checked against is there.
    let duplicate = last_truth_frame(&execd_db);
    let now = pair.now();
    assert!(pair.runtime.receive_frame(duplicate.clone(), now).is_ok());
    assert_eq!(
        truth(&runtime_db),
        (id.clone(), state.clone(), evidence.clone())
    );
    assert_eq!(receipts(&runtime_db), (1, other.0));

    // Both peers restart: nothing is replayed that was acknowledged, the
    // truth recovers from the file, and the same duplicate is still one.
    drop(pair);
    let mut pair = Pair {
        runtime: dir.open(K::Runtime, at(100, 8)),
        execd: dir.open(K::Execd, at(100, 8)),
        step: 100,
        wall_days: 8,
    };
    pair.connect();
    let now = pair.now();
    assert!(pair.execd.replay(now).unwrap().is_empty());
    assert!(pair.runtime.replay(now).unwrap().is_empty());
    let now = pair.now();
    assert!(pair.runtime.receive_frame(duplicate, now).is_ok());
    assert_eq!(truth(&runtime_db).0, "obs-3");
    assert_eq!(receipts(&runtime_db), (1, other.0));
    // And the next restatement flows as before.
    pair.restate("obs-4");
    let (id, state, _) = truth(&runtime_db);
    assert_eq!((id.as_str(), state.as_str()), ("obs-4", "MATCHED"));
    assert_eq!(receipts(&runtime_db), (2, other.0));
    assert_eq!(receipts(&execd_db), (2, other.1));
    assert!(!pair.runtime.snapshot().fenced && !pair.execd.snapshot().fenced);
}

/// A backlog deletes in chunks — one per receive or acknowledgement — and the
/// receipts inside the retention are never touched.
#[test]
fn a_backlog_drains_in_chunks_and_keeps_what_is_inside_retention() {
    let dir = Temp::new();
    let mut pair = Pair {
        runtime: dir.open(K::Runtime, at(0, 0)),
        execd: dir.open(K::Execd, at(0, 0)),
        step: 0,
        wall_days: 0,
    };
    pair.connect();
    pair.restate("obs-0");
    // A backlog the size of five chunks in the runtime's file, written as the
    // old build left it: past retention, plus one day-old receipt inside it.
    let runtime_db = dir.db(K::Runtime);
    runtime_db.execute_batch("BEGIN").unwrap();
    for n in 0..10_000 {
        runtime_db
            .execute(
                "INSERT INTO idempotency_keys(idempotency_key,scope,request_hash,outcome,created_at_ns) \
                 VALUES (?1,'stock-host.reconcile.v1',?2,'EXECUTION_TRUTH',?3)",
                rusqlite::params![
                    format!("stock-host.reconcile.v1:truth:old-{n}"),
                    "0".repeat(64),
                    BASE - DAY + n
                ],
            )
            .unwrap();
    }
    runtime_db
        .execute(
            "INSERT INTO idempotency_keys(idempotency_key,scope,request_hash,outcome,created_at_ns) \
             VALUES ('stock-host.reconcile.v1:truth:recent','stock-host.reconcile.v1',?1,'EXECUTION_TRUTH',?2)",
            rusqlite::params!["0".repeat(64), BASE + 7 * DAY],
        )
        .unwrap();
    runtime_db.execute_batch("COMMIT").unwrap();
    let truths = |db: &Connection| receipts(db).0;
    assert_eq!(truths(&runtime_db), 10_002);

    pair.wall_days = 8;
    let mut left = Vec::new();
    for n in 1..=6 {
        pair.restate(&format!("obs-{n}"));
        left.push(truths(&runtime_db));
    }
    // obs-0 and the 10,000 old ones go 2,000 a receive; each restatement adds one.
    assert_eq!(left, vec![8_003, 6_004, 4_005, 2_006, 7, 7]);
    let kept: i64 = runtime_db
        .query_row(
            "SELECT count(*) FROM idempotency_keys WHERE idempotency_key='stock-host.reconcile.v1:truth:recent'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(kept, 1, "a receipt inside the retention is never pruned");
}
