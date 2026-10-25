//! Bounded retention of broker-truth restatement receipts (`runtime.sqlite`
//! generation 13, `execution.sqlite` generation 7).
//!
//! Every restatement frame of broker truth leaves one `idempotency_keys` row
//! in execd's file and one in the runtime's, and nothing removed them: 2.76 M
//! rows a file on the 2026-10-01 copy. Past the acknowledged-outbox retention
//! (one trading day, FIX-1025 B9; seven days before) both peers now delete
//! them in short chunks, and the order chain's own receipts of a terminal
//! order with them. These goldens run the real frames both ways — `Wire::BrokerCash`,
//! the class's one frame execd still sends since FIX-1025 A11 stopped the
//! per-pair `ExecutionTruth` frames: the expired receipts go in both files,
//! every other receipt class stays, the runtime's newest answer is untouched,
//! and a duplicate of a frame still in flight is still recognised — before
//! and after both peers restart.
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use rusqlite::Connection;
use stock_domain::market::MarketId;
use stock_domain::numeric::Money;
use stock_domain::quality::Quality;
use stock_domain::sqlite::LeasePolicy;
use stock_host::execution::BrokerCashObservation;
use stock_host::safety::Compatibility;
use stock_host::service::{HostService, Request, Time};
use stock_ipc::{Channel, Frame, FrameHeader, HEADER_BYTES, PROTOCOL_VERSION};
use stock_runtime::lifecycle::ServiceKind as K;

/// 2026-09-22T00:00:00Z: a wall reading far enough from the epoch that a
/// one-day cutoff is a real instant.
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
    /// One broker cash answer, `cash` won orderable, observed now — each its
    /// own frame (named by its account and instant).
    fn restate(&mut self, cash: i64) {
        let now = self.now();
        assert!(
            self.execd
                .publish_broker_cash(observation(cash, now), now)
                .unwrap()
        );
        self.pump();
    }
}

const ACCOUNT: &str = "KR-PAPER-1";

/// A healthy cash answer of [`ACCOUNT`].
fn observation(cash: i64, now: Time) -> BrokerCashObservation {
    let cash = Money::new(cash, 0).unwrap();
    BrokerCashObservation {
        account_id: ACCOUNT.to_owned(),
        market: MarketId::Kr,
        venue: "KIS_PAPER".to_owned(),
        orderable_cash: Some(cash),
        deposit: Some(cash),
        as_of_ns: Some(now.unix_ns),
        observed_at_ns: now.unix_ns,
        valid_until_ns: now.unix_ns + 60_000_000_000,
        source_tr: "VTTC8908R".to_owned(),
        quality: Quality::Healthy,
        daily_new_risk_sent: None,
        reason: None,
        balance: None,
        reads: None,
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

/// The runtime's newest cash answer of [`ACCOUNT`]: `(orderable raw, observed at)`.
fn cash(runtime: &HostService) -> (i64, i64) {
    let observation = runtime.broker_cash(ACCOUNT).expect("an answer");
    (
        observation.orderable_cash.expect("orderable").raw(),
        observation.observed_at_ns,
    )
}

/// The last frame execd committed, exactly as it went out.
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
    pair.restate(1);
    pair.restate(2);
    let (runtime_db, execd_db) = (dir.db(K::Runtime), dir.db(K::Execd));
    let other = (receipts(&runtime_db).1, receipts(&execd_db).1);
    assert!(other.0 >= 1 && other.1 >= 1, "{other:?}");
    assert_eq!(receipts(&runtime_db).0, 2);
    assert_eq!(receipts(&execd_db).0, 2);

    // Eight days on, one more restatement: its receive (runtime) and its
    // acknowledgement (execd) each prune what is past a day.
    pair.wall_days = 8;
    pair.restate(3);
    assert_eq!(
        receipts(&runtime_db),
        (1, other.0),
        "runtime: only the third's stays"
    );
    assert_eq!(
        receipts(&execd_db),
        (1, other.1),
        "execd: only the third's stays"
    );
    let third = cash(&pair.runtime);
    assert_eq!(third.0, 3);

    // A duplicate of the frame still in flight is a duplicate, not a new
    // answer and not corruption: the receipt it is checked against is there.
    let duplicate = last_truth_frame(&execd_db);
    let now = pair.now();
    assert!(pair.runtime.receive_frame(duplicate.clone(), now).is_ok());
    assert_eq!(cash(&pair.runtime), third);
    assert_eq!(receipts(&runtime_db), (1, other.0));

    // Both peers restart: nothing is replayed that was acknowledged, and the
    // same duplicate is still one.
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
    assert_eq!(receipts(&runtime_db), (1, other.0));
    // And the next restatement flows as before.
    pair.restate(4);
    assert_eq!(cash(&pair.runtime).0, 4);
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
    pair.restate(10);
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
            rusqlite::params!["0".repeat(64), BASE + 8 * DAY - DAY / 2],
        )
        .unwrap();
    runtime_db.execute_batch("COMMIT").unwrap();
    let truths = |db: &Connection| receipts(db).0;
    assert_eq!(truths(&runtime_db), 10_002);

    pair.wall_days = 8;
    let mut left = Vec::new();
    for n in 1..=6 {
        pair.restate(10 + n);
        left.push(truths(&runtime_db));
    }
    // The first answer and the 10,000 old ones go 2,000 a receive; each
    // restatement adds one.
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

/// FIX-1025 B9: the order chain's own receipts — an intent's, an execution
/// event's, a cancel attempt's — go past the retention once their order is
/// terminal; a working order's stay whatever their age, and so does anything
/// inside the retention.
#[test]
fn a_terminal_orders_chain_receipts_go_after_a_day_and_a_working_orders_stay() {
    let dir = Temp::new();
    let mut pair = Pair {
        runtime: dir.open(K::Runtime, at(0, 0)),
        execd: dir.open(K::Execd, at(0, 0)),
        step: 0,
        wall_days: 0,
    };
    pair.connect();
    let runtime_db = dir.db(K::Runtime);
    let receipt = |key: &str, at_ns: i64| {
        runtime_db
            .execute(
                "INSERT INTO idempotency_keys(idempotency_key,scope,request_hash,outcome,created_at_ns)                  VALUES (?1,'stock-host.reconcile.v1',?2,'EXECUTION_EVENT',?3)",
                rusqlite::params![format!("stock-host.reconcile.v1:{key}"), "0".repeat(64), at_ns],
            )
            .unwrap();
    };
    for (intent, state) in [("int-done", "FILLED"), ("int-open", "ACK")] {
        runtime_db
            .execute(
                "INSERT INTO execution_intents VALUES (?1,'KR-PAPER-1','KR:005930','{}',?2,NULL,0)",
                rusqlite::params![intent, format!("{{\"state\":\"{state}\"}}")],
            )
            .unwrap();
        runtime_db
            .execute(
                "INSERT INTO execution_events(event_id,intent_id,event_json,occurred_at_ns)                  VALUES (?1,?2,'{}',0)",
                rusqlite::params![format!("{intent}:ack"), intent],
            )
            .unwrap();
        receipt(&format!("intent:{intent}"), BASE);
        receipt(&format!("event:{intent}:ack"), BASE);
        receipt(&format!("cancel:{intent}:1"), BASE);
    }
    // Inside the retention: kept though its order is terminal.
    receipt("cancel:int-done:2", BASE + 8 * DAY - DAY / 2);

    pair.wall_days = 8;
    pair.restate(1);
    let mut stmt = runtime_db
        .prepare(
            "SELECT substr(idempotency_key, 25) FROM idempotency_keys              WHERE idempotency_key LIKE 'stock-host.reconcile.v1:%:int-%'                 OR idempotency_key LIKE 'stock-host.reconcile.v1:%:int-%:%'              ORDER BY idempotency_key",
        )
        .unwrap();
    let left: Vec<String> = stmt
        .query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(
        left,
        [
            "cancel:int-done:2",
            "cancel:int-open:1",
            "event:int-open:ack",
            "intent:int-open",
        ],
        "the terminal order's old receipts are gone"
    );
    assert!(!pair.runtime.snapshot().fenced && !pair.execd.snapshot().fenced);
}
