//! Runtime kernel goldens (`plan/impl/IMP-40-LIFECYCLE.md` §2/§3,
//! `plan/OPS.md` OPS-15, `aibrain/intake/IN-0021.md`, `IN-0042.md`).
//!
//! The rows that are worth pinning here are the ones a reviewer cannot check by
//! reading: that a full P0 queue loses **nothing** (proved by draining it and
//! counting every envelope back), that coalescing never replaces a revision a
//! decision snapshot is standing on, that a deferred scan is handed back rather
//! than discarded, and that the drain order does not depend on the order things
//! were pushed in (proved by shuffling the same tape a hundred times).

use stock_domain::instrument::InstrumentId;
use stock_domain::time::{OrderingKey, Pit4};
use stock_runtime::error::RuntimeError;
use stock_runtime::event::{EngineEvent, EventId, EventPayloadKind, SourceRevision};
use stock_runtime::pressure::{
    ONE_PPM, Permits, PressureGate, PressureInput, PressureLevel, PressureThresholds,
};
use stock_runtime::queue::{
    Admit, BackpressureReason, BoundedQueue, CAPACITY_EXECUTION, CAPACITY_HOT_MARKET,
    CAPACITY_POSITION, CAPACITY_SAFETY, CAPACITY_SCAN, CoalesceIdentity, DuplicateKind, Overload,
    OverloadPolicy, PriorityClass, QueuePolicy,
};
use stock_runtime::schedule::{Scheduler, StarvationBudget};

// ── fixtures ─────────────────────────────────────────────────────────────────

/// The payload is opaque to this crate, so the goldens use the simplest value
/// that can still be distinguished after a round trip.
type Payload = u64;

fn pit() -> Pit4 {
    Pit4::new(1, 2, 3, 4).expect("pit")
}

fn instrument(code: &str) -> InstrumentId {
    InstrumentId::new(code).expect("instrument")
}

fn ordering(class: PriorityClass, seq: u64, stable_id: &str) -> OrderingKey {
    OrderingKey {
        engine_delivery_seq: seq,
        priority_class: class.as_u8(),
        source_seq: seq,
        stable_id: stable_id.to_string(),
    }
}

/// Builds an envelope whose ordering key depends on `seq` **only**. The event
/// id is deliberately kept out of the key: `IN-0021` freezes the schedule to
/// the ordering key, so a fixture that derived one from the other could not
/// tell the two apart.
fn event(
    kind: EventPayloadKind,
    seq: u64,
    id: &str,
    revision: u64,
    payload: Payload,
) -> EngineEvent<Payload> {
    EngineEvent::new(
        EventId::new(id).expect("event id"),
        kind,
        ordering(kind.priority_class(), seq, &format!("SEQ-{seq:06}")),
        pit(),
        SourceRevision::new(revision),
        payload,
    )
    .expect("event")
}

fn safety(seq: u64) -> EngineEvent<Payload> {
    event(EventPayloadKind::Human, seq, &format!("H-{seq:06}"), 1, seq)
}

fn execution(seq: u64) -> EngineEvent<Payload> {
    event(
        EventPayloadKind::Execution,
        seq,
        &format!("X-{seq:06}"),
        1,
        seq,
    )
}

fn position(seq: u64) -> EngineEvent<Payload> {
    event(EventPayloadKind::Timer, seq, &format!("T-{seq:06}"), 1, seq)
}

fn market(seq: u64, revision: u64, payload: Payload) -> EngineEvent<Payload> {
    event(
        EventPayloadKind::Market,
        seq,
        &format!("M-{seq:06}"),
        revision,
        payload,
    )
}

fn scan(seq: u64) -> EngineEvent<Payload> {
    event(
        EventPayloadKind::Candidate,
        seq,
        &format!("C-{seq:06}"),
        1,
        seq,
    )
}

fn identity(code: &str, stream: &str) -> CoalesceIdentity {
    CoalesceIdentity::new(instrument(code), stream).expect("coalesce identity")
}

/// xorshift64 — a deterministic shuffle source, so "shuffled 100 times" is the
/// same hundred permutations on every machine and every run.
struct Rng(u64);

impl Rng {
    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    fn shuffle<T>(&mut self, items: &mut [T]) {
        for i in (1..items.len()).rev() {
            let j = (self.next_u64() % (i as u64 + 1)) as usize;
            items.swap(i, j);
        }
    }
}

fn drain_ids(queue: &mut BoundedQueue<Payload>) -> Vec<String> {
    let mut ids = Vec::new();
    while let Some(event) = queue.pop() {
        ids.push(event.event_id().as_str().to_string());
    }
    ids
}

// ── §2 envelope ──────────────────────────────────────────────────────────────

#[test]
fn payload_kind_to_priority_class_table_is_exhaustive() {
    let table: Vec<(&str, &str)> = EventPayloadKind::ALL
        .into_iter()
        .map(|kind| (kind.code(), kind.priority_class().code()))
        .collect();
    assert_eq!(
        table,
        vec![
            ("MARKET", "P3_HOT_MARKET"),
            ("CANDIDATE", "P4_SCAN"),
            ("SCENARIO", "P2_POSITION"),
            ("HUMAN", "P0_SAFETY"),
            ("EXECUTION", "P1_EXECUTION"),
            ("CAPABILITY", "P0_SAFETY"),
            ("TIMER", "P2_POSITION"),
        ]
    );
    // P5 research is a separate process (`IMP-40` §3): no payload kind reaches it.
    assert!(
        EventPayloadKind::ALL
            .into_iter()
            .all(|kind| kind.priority_class() != PriorityClass::Research)
    );
}

#[test]
fn contract_codes_round_trip_and_reject_unknown() {
    for kind in EventPayloadKind::ALL {
        assert_eq!(EventPayloadKind::from_code(kind.code()), Ok(kind));
    }
    for class in PriorityClass::ALL {
        assert_eq!(PriorityClass::from_code(class.code()), Ok(class));
    }
    assert_eq!(
        EventPayloadKind::from_code("MARKET_DELTA"),
        Err(RuntimeError::UnknownCode("MARKET_DELTA".to_string()))
    );
    assert_eq!(
        PriorityClass::from_code("P6"),
        Err(RuntimeError::UnknownCode("P6".to_string()))
    );
}

#[test]
fn blank_event_id_is_refused() {
    assert!(matches!(
        EventId::new("   "),
        Err(RuntimeError::InvalidField { .. })
    ));
    assert!(matches!(
        EventId::new(""),
        Err(RuntimeError::InvalidField { .. })
    ));
    assert_eq!(EventId::new("EVT-1").expect("id").as_str(), "EVT-1");
}

#[test]
fn ordering_key_priority_class_must_match_the_payload_kind() {
    // A HUMAN event carrying a P4 ordering key would sort behind the scan
    // backlog it was sent to interrupt.
    let mismatched = EngineEvent::new(
        EventId::new("H-1").expect("id"),
        EventPayloadKind::Human,
        ordering(PriorityClass::Scan, 1, "H-1"),
        pit(),
        SourceRevision::new(0),
        7u64,
    );
    assert_eq!(
        mismatched,
        Err(RuntimeError::PriorityClassMismatch {
            kind: "HUMAN",
            expected: 0,
            found: 4,
        })
    );
}

#[test]
fn envelope_exposes_every_declared_field() {
    let envelope = event(EventPayloadKind::Scenario, 42, "S-42", 9, 1234);
    assert_eq!(envelope.event_id().as_str(), "S-42");
    assert_eq!(envelope.kind(), EventPayloadKind::Scenario);
    assert_eq!(envelope.ordering().engine_delivery_seq, 42);
    assert_eq!(envelope.pit(), &pit());
    assert_eq!(envelope.source_revision(), SourceRevision::new(9));
    assert_eq!(envelope.payload(), &1234);
    assert_eq!(envelope.priority_class(), PriorityClass::Position);
    assert_eq!(envelope.ordering().stable_id, "SEQ-000042");
    assert_eq!(
        envelope.ordering().priority_class,
        PriorityClass::Position.as_u8()
    );
    assert_eq!(envelope.into_payload(), 1234);
}

// ── §3 capacities and policies ───────────────────────────────────────────────

#[test]
fn queue_capacities_and_policies_match_imp40_section3() {
    assert_eq!(CAPACITY_SAFETY, 256);
    assert_eq!(CAPACITY_EXECUTION, 1024);
    assert_eq!(CAPACITY_POSITION, 2048);
    assert_eq!(CAPACITY_HOT_MARKET, 8192);
    assert_eq!(CAPACITY_SCAN, 4096);

    let table: Vec<(&str, QueuePolicy)> = PriorityClass::ALL
        .into_iter()
        .map(|class| (class.code(), QueuePolicy::for_class(class)))
        .collect();
    assert_eq!(
        table,
        vec![
            (
                "P0_SAFETY",
                QueuePolicy::InProcess {
                    capacity_messages: 256,
                    overload: OverloadPolicy::Backpressure
                }
            ),
            (
                "P1_EXECUTION",
                QueuePolicy::InProcess {
                    capacity_messages: 1024,
                    overload: OverloadPolicy::Backpressure
                }
            ),
            (
                "P2_POSITION",
                QueuePolicy::InProcess {
                    capacity_messages: 2048,
                    overload: OverloadPolicy::Backpressure
                }
            ),
            (
                "P3_HOT_MARKET",
                QueuePolicy::InProcess {
                    capacity_messages: 8192,
                    overload: OverloadPolicy::Coalesce
                }
            ),
            (
                "P4_SCAN",
                QueuePolicy::InProcess {
                    capacity_messages: 4096,
                    overload: OverloadPolicy::Defer
                }
            ),
            ("P5_RESEARCH", QueuePolicy::OutOfProcess),
        ]
    );
}

#[test]
fn p0_to_p2_have_no_discard_policy_at_all() {
    for class in [
        PriorityClass::Safety,
        PriorityClass::Execution,
        PriorityClass::Position,
    ] {
        let policy = QueuePolicy::for_class(class);
        assert_eq!(policy.overload(), Some(OverloadPolicy::Backpressure));
        assert!(!policy.may_discard(), "{class} must not be able to discard");
    }
    assert!(QueuePolicy::for_class(PriorityClass::HotMarket).may_discard());
    assert!(!QueuePolicy::for_class(PriorityClass::Scan).may_discard());
}

#[test]
fn research_class_has_no_in_process_queue() {
    assert_eq!(
        QueuePolicy::for_class(PriorityClass::Research),
        QueuePolicy::OutOfProcess
    );
    assert_eq!(
        QueuePolicy::for_class(PriorityClass::Research).overload(),
        None
    );
    let refused = BoundedQueue::<Payload>::for_class(PriorityClass::Research)
        .err()
        .expect("P5 has no in-process queue");
    assert_eq!(refused, RuntimeError::OutOfProcess("P5_RESEARCH"));
    let scheduler: Scheduler<Payload> =
        Scheduler::new(StarvationBudget::new(4).expect("budget")).expect("scheduler");
    assert!(scheduler.queue(PriorityClass::Research).is_none());
    assert!(scheduler.queue_stats(PriorityClass::Research).is_none());
}

#[test]
fn zero_capacity_is_refused() {
    assert!(matches!(
        BoundedQueue::<Payload>::with_capacity(PriorityClass::Safety, 0, None),
        Err(RuntimeError::InvalidField { .. })
    ));
    assert!(matches!(
        BoundedQueue::<Payload>::with_capacity(PriorityClass::Safety, 8, Some(0)),
        Err(RuntimeError::InvalidField { .. })
    ));
    assert!(BoundedQueue::<Payload>::with_capacity(PriorityClass::Safety, 1, Some(1)).is_ok());
}

// ── P0~P2: backpressure, zero loss ───────────────────────────────────────────

#[test]
fn full_safety_queue_backpressures_and_loses_nothing() {
    let mut queue =
        BoundedQueue::<Payload>::for_class(PriorityClass::Safety).expect("safety queue");
    for seq in 0..CAPACITY_SAFETY as u64 {
        assert_eq!(queue.push(safety(seq), 0), Ok(Admit::Queued));
    }
    assert_eq!(queue.len(), CAPACITY_SAFETY);

    // Every further push is refused and hands the envelope back unchanged.
    let mut returned = Vec::new();
    for seq in CAPACITY_SAFETY as u64..CAPACITY_SAFETY as u64 + 32 {
        let refused = queue
            .push(safety(seq), 0)
            .expect_err("a full safety queue must refuse");
        match refused {
            Overload::Backpressure { event, reason } => {
                assert_eq!(reason, BackpressureReason::QueueFull);
                returned.push(event);
            }
            other => panic!("expected backpressure, got {other:?}"),
        }
    }

    let stats = queue.stats();
    assert_eq!(stats.dropped, 0, "P0 must never discard");
    assert_eq!(stats.coalesced, 0);
    assert_eq!(stats.stale_dropped, 0);
    assert_eq!(stats.deferred, 0);
    assert_eq!(stats.backpressured, 32);
    assert_eq!(stats.high_water, CAPACITY_SAFETY);

    // Zero loss, proved by accounting: everything queued comes back out, and
    // everything refused is still held by the caller.
    let drained = drain_ids(&mut queue);
    assert_eq!(drained.len(), CAPACITY_SAFETY);
    assert_eq!(returned.len(), 32);
    let mut all: Vec<String> = drained;
    all.extend(returned.iter().map(|e| e.event_id().as_str().to_string()));
    all.sort();
    all.dedup();
    assert_eq!(all.len(), CAPACITY_SAFETY + 32);
}

#[test]
fn execution_and_position_queues_backpressure_without_dropping() {
    for (class, capacity, make) in [
        (
            PriorityClass::Execution,
            CAPACITY_EXECUTION,
            execution as fn(u64) -> EngineEvent<Payload>,
        ),
        (
            PriorityClass::Position,
            CAPACITY_POSITION,
            position as fn(u64) -> EngineEvent<Payload>,
        ),
    ] {
        let mut queue = BoundedQueue::<Payload>::for_class(class).expect("queue");
        for seq in 0..capacity as u64 {
            assert_eq!(queue.push(make(seq), 0), Ok(Admit::Queued));
        }
        let refused = queue.push(make(capacity as u64), 0).expect_err("full");
        assert!(matches!(
            refused,
            Overload::Backpressure {
                reason: BackpressureReason::QueueFull,
                ..
            }
        ));
        assert_eq!(queue.stats().dropped, 0);
        assert_eq!(queue.stats().coalesced, 0);
        assert_eq!(queue.stats().stale_dropped, 0);
        assert_eq!(drain_ids(&mut queue).len(), capacity);
    }
}

#[test]
fn a_coalesce_identity_does_not_give_a_safety_queue_a_discard_path() {
    // Negative control for "P0~P2 는 drop API 자체가 없다": handing the safety
    // queue the very argument that makes P3 coalesce changes nothing.
    let mut queue =
        BoundedQueue::<Payload>::with_capacity(PriorityClass::Safety, 2, None).expect("queue");
    let id = identity("KRX:005930", "KILL");
    assert_eq!(
        queue.push_coalescible(safety(1), 0, id.clone()),
        Ok(Admit::Queued)
    );
    assert_eq!(
        queue.push_coalescible(safety(2), 0, id.clone()),
        Ok(Admit::Queued)
    );
    let refused = queue
        .push_coalescible(safety(3), 0, id)
        .expect_err("full safety queue");
    assert!(matches!(
        refused,
        Overload::Backpressure {
            reason: BackpressureReason::QueueFull,
            ..
        }
    ));
    assert_eq!(queue.stats().dropped, 0);
    assert_eq!(queue.stats().coalesced, 0);
    assert_eq!(queue.len(), 2);
}

#[test]
fn an_envelope_of_another_class_is_refused() {
    let mut queue = BoundedQueue::<Payload>::for_class(PriorityClass::Safety).expect("queue");
    let refused = queue.push(market(1, 1, 1), 0).expect_err("wrong class");
    match refused {
        Overload::WrongClass { event, expected } => {
            assert_eq!(expected, PriorityClass::Safety);
            assert_eq!(event.priority_class(), PriorityClass::HotMarket);
        }
        other => panic!("expected WrongClass, got {other:?}"),
    }
    assert!(queue.is_empty());
}

#[test]
fn an_identical_event_is_refused_as_a_replay() {
    let mut queue = BoundedQueue::<Payload>::for_class(PriorityClass::Position).expect("queue");
    assert_eq!(queue.push(position(7), 0), Ok(Admit::Queued));
    let refused = queue.push(position(7), 0).expect_err("duplicate");
    match refused {
        Overload::Duplicate { event, kind } => {
            assert_eq!(kind, DuplicateKind::Replay);
            assert_eq!(event.event_id().as_str(), "T-000007");
        }
        other => panic!("expected Duplicate, got {other:?}"),
    }
    assert_eq!(queue.len(), 1);
    assert_eq!(queue.stats().duplicate, 1);
    assert_eq!(queue.stats().dropped, 0);
}

#[test]
fn two_events_at_one_ordering_key_are_refused_as_ambiguous() {
    // `IN-0021`: the same-priority order is the ordering key alone. A second
    // event at one causal position therefore has no defined place, and giving
    // it one from the event id would both invent a second scheduler axis and
    // let an upstream duplicate through as two ordinary events.
    let mut queue = BoundedQueue::<Payload>::for_class(PriorityClass::Position).expect("queue");
    let first = event(EventPayloadKind::Timer, 7, "T-A", 1, 10);
    let second = event(EventPayloadKind::Timer, 7, "T-B", 1, 20);
    assert_eq!(first.ordering(), second.ordering());
    assert_ne!(first.event_id(), second.event_id());

    assert_eq!(queue.push(first, 0), Ok(Admit::Queued));
    let refused = queue.push(second, 0).expect_err("ambiguous ordering key");
    match refused {
        Overload::Duplicate { event, kind } => {
            assert_eq!(kind, DuplicateKind::Ambiguous);
            assert_eq!(event.event_id().as_str(), "T-B", "handed back unchanged");
            assert_eq!(*event.payload(), 20);
        }
        other => panic!("expected Duplicate, got {other:?}"),
    }
    assert_eq!(queue.len(), 1, "queue length is unchanged");
    assert_eq!(queue.stats().duplicate, 1);
    assert_eq!(queue.stats().dropped, 0);
    assert_eq!(*queue.peek().expect("head").payload(), 10);
}

#[test]
fn pop_order_follows_the_ordering_key_only() {
    // The event ids sort the exact opposite way to the ordering keys, and they
    // are pushed in a third order again.
    let mut queue = BoundedQueue::<Payload>::for_class(PriorityClass::Position).expect("queue");
    for (seq, id, payload) in [(20u64, "T-mmm", 2u64), (30, "T-aaa", 3), (10, "T-zzz", 1)] {
        assert_eq!(
            queue.push(event(EventPayloadKind::Timer, seq, id, 1, payload), 0),
            Ok(Admit::Queued)
        );
    }
    let mut served = Vec::new();
    while let Some(event) = queue.pop() {
        served.push((*event.payload(), event.event_id().as_str().to_string()));
    }
    assert_eq!(
        served,
        vec![
            (1, "T-zzz".to_string()),
            (2, "T-mmm".to_string()),
            (3, "T-aaa".to_string()),
        ]
    );
}

#[test]
fn changing_only_the_event_id_cannot_change_the_schedule() {
    // Same tape, same ordering keys, different identity strings — and the rows
    // are pushed in the reverse order on the third run.
    fn drain_payloads(ids: [&str; 4], reversed: bool) -> Vec<Payload> {
        let mut queue = BoundedQueue::<Payload>::for_class(PriorityClass::Position).expect("queue");
        let mut rows: Vec<(u64, &str)> = ids
            .iter()
            .enumerate()
            .map(|(index, id)| ((index as u64 + 1) * 10, *id))
            .collect();
        if reversed {
            rows.reverse();
        }
        for (seq, id) in rows {
            assert_eq!(
                queue.push(event(EventPayloadKind::Timer, seq, id, 1, seq), 0),
                Ok(Admit::Queued)
            );
        }
        let mut payloads = Vec::new();
        while let Some(event) = queue.pop() {
            payloads.push(*event.payload());
        }
        payloads
    }

    let expected = vec![10, 20, 30, 40];
    assert_eq!(drain_payloads(["a", "b", "c", "d"], false), expected);
    assert_eq!(drain_payloads(["z", "y", "x", "w"], false), expected);
    assert_eq!(drain_payloads(["z", "y", "x", "w"], true), expected);
    assert_eq!(drain_payloads(["0", "ZZZ", "aaa", "~"], true), expected);
}

// ── P3: coalesce ─────────────────────────────────────────────────────────────

#[test]
fn hot_market_coalesce_keeps_the_latest_value() {
    let mut queue =
        BoundedQueue::<Payload>::with_capacity(PriorityClass::HotMarket, 3, None).expect("queue");
    let samsung = identity("KRX:005930", "TRADE");
    let hynix = identity("KRX:000660", "TRADE");
    let naver = identity("KRX:035420", "TRADE");

    assert_eq!(
        queue.push_coalescible(market(10, 1, 1_000), 0, samsung.clone()),
        Ok(Admit::Queued)
    );
    assert_eq!(
        queue.push_coalescible(market(20, 1, 2_000), 0, hynix),
        Ok(Admit::Queued)
    );
    assert_eq!(
        queue.push_coalescible(market(30, 1, 3_000), 0, naver),
        Ok(Admit::Queued)
    );
    // Full: the newer Samsung tick supersedes the older one.
    assert_eq!(
        queue.push_coalescible(market(40, 2, 1_111), 0, samsung),
        Ok(Admit::Coalesced)
    );

    assert_eq!(queue.len(), 3);
    assert_eq!(queue.stats().coalesced, 1);
    assert_eq!(queue.stats().dropped, 1);
    assert_eq!(queue.stats().backpressured, 0);

    let mut payloads = Vec::new();
    while let Some(event) = queue.pop() {
        payloads.push(*event.payload());
    }
    assert_eq!(payloads, vec![2_000, 3_000, 1_111]);
}

#[test]
fn hot_market_coalesce_preserves_a_pinned_revision() {
    let mut queue =
        BoundedQueue::<Payload>::with_capacity(PriorityClass::HotMarket, 2, None).expect("queue");
    let samsung = identity("KRX:005930", "TRADE");
    let hynix = identity("KRX:000660", "TRADE");

    assert_eq!(
        queue.push_coalescible(market(10, 77, 1_000), 0, samsung.clone()),
        Ok(Admit::Queued)
    );
    assert_eq!(
        queue.push_coalescible(market(20, 1, 2_000), 0, hynix),
        Ok(Admit::Queued)
    );

    // A decision snapshot is standing on Samsung revision 77.
    queue.pin_revision(&instrument("KRX:005930"), SourceRevision::new(77));
    assert_eq!(queue.pinned().len(), 1);

    let refused = queue
        .push_coalescible(market(30, 78, 1_111), 0, samsung.clone())
        .expect_err("a pinned revision must not be coalesced away");
    assert!(matches!(
        refused,
        Overload::Backpressure {
            reason: BackpressureReason::PinnedRevision,
            ..
        }
    ));
    assert_eq!(queue.stats().coalesced, 0);
    assert_eq!(queue.stats().dropped, 0);
    assert_eq!(*queue.peek().expect("head").payload(), 1_000);

    // Once the decision is complete the pin is released and coalescing resumes.
    assert!(queue.release_revision(&instrument("KRX:005930"), SourceRevision::new(77)));
    assert!(queue.pinned().is_empty());
    assert_eq!(
        queue.push_coalescible(market(40, 78, 1_222), 0, samsung),
        Ok(Admit::Coalesced)
    );
    assert_eq!(queue.stats().dropped, 1);
}

#[test]
fn hot_market_coalesce_refuses_to_replace_a_newer_value_with_a_stale_one() {
    // GPT-AUTO-CHECK-0006 repro: capacity 1, a fresh tick queued, an older one
    // delivered late by a reconnect. "최신값 coalesce" means the latest value
    // survives, not the last one to arrive.
    let mut queue =
        BoundedQueue::<Payload>::with_capacity(PriorityClass::HotMarket, 1, None).expect("queue");
    let samsung = identity("KRX:005930", "TRADE");
    assert_eq!(
        queue.push_coalescible(market(20, 2, 2_000), 0, samsung.clone()),
        Ok(Admit::Queued)
    );
    assert_eq!(
        queue.push_coalescible(market(10, 1, 1_000), 0, samsung),
        Ok(Admit::Superseded),
        "a stale tick must not overwrite a newer one"
    );

    let stats = queue.stats();
    assert_eq!(stats.coalesced, 0);
    assert_eq!(stats.stale_dropped, 1);
    assert_eq!(stats.dropped, 1);
    assert_eq!(stats.backpressured, 0);
    assert_eq!(queue.len(), 1);

    let head = queue.pop().expect("head");
    assert_eq!(head.source_revision(), SourceRevision::new(2));
    assert_eq!(*head.payload(), 2_000);
    assert_eq!(head.ordering().engine_delivery_seq, 20);
}

#[test]
fn hot_market_coalesce_breaks_a_revision_tie_by_ordering_key() {
    let samsung = identity("KRX:005930", "TRADE");

    // same revision, lower ordering key: still stale
    let mut queue =
        BoundedQueue::<Payload>::with_capacity(PriorityClass::HotMarket, 1, None).expect("queue");
    assert_eq!(
        queue.push_coalescible(market(20, 5, 2_000), 0, samsung.clone()),
        Ok(Admit::Queued)
    );
    assert_eq!(
        queue.push_coalescible(market(10, 5, 1_000), 0, samsung.clone()),
        Ok(Admit::Superseded)
    );
    assert_eq!(*queue.peek().expect("head").payload(), 2_000);
    assert_eq!(queue.stats().stale_dropped, 1);

    // same revision, higher ordering key: fresher, so it replaces
    assert_eq!(
        queue.push_coalescible(market(30, 5, 3_000), 0, samsung),
        Ok(Admit::Coalesced)
    );
    assert_eq!(*queue.peek().expect("head").payload(), 3_000);
    assert_eq!(queue.stats().coalesced, 1);
    assert_eq!(queue.stats().dropped, 2);
}

#[test]
fn hot_market_coalesce_survives_a_reconnect_storm() {
    // Whatever order the ticks arrive in, the one value left is the newest.
    let samsung = identity("KRX:005930", "TRADE");
    for seed in 1..=50u64 {
        let mut rng = Rng(seed);
        let mut revisions: Vec<u64> = (1..=8).collect();
        rng.shuffle(&mut revisions);

        let mut queue = BoundedQueue::<Payload>::with_capacity(PriorityClass::HotMarket, 1, None)
            .expect("queue");
        for revision in &revisions {
            let outcome = queue.push_coalescible(
                market(revision * 10, *revision, revision * 1_000),
                0,
                samsung.clone(),
            );
            assert!(
                matches!(
                    outcome,
                    Ok(Admit::Queued) | Ok(Admit::Coalesced) | Ok(Admit::Superseded)
                ),
                "seed {seed}: {outcome:?}"
            );
        }

        let stats = queue.stats();
        assert_eq!(stats.backpressured, 0, "seed {seed}");
        assert_eq!(stats.coalesced + stats.stale_dropped, 7, "seed {seed}");
        assert_eq!(stats.dropped, stats.coalesced + stats.stale_dropped);
        assert_eq!(queue.len(), 1);
        let head = queue.pop().expect("head");
        assert_eq!(
            head.source_revision(),
            SourceRevision::new(8),
            "seed {seed}: the newest revision must be the survivor"
        );
        assert_eq!(*head.payload(), 8_000);
    }
}

#[test]
fn a_stale_tick_is_dropped_before_the_pin_is_consulted() {
    // The pin protects a queued revision from being *replaced*. A stale
    // incoming tick was never going to replace it, so it is discarded quietly
    // rather than reported as backpressure the producer should retry.
    let mut queue =
        BoundedQueue::<Payload>::with_capacity(PriorityClass::HotMarket, 1, None).expect("queue");
    let samsung = identity("KRX:005930", "TRADE");
    assert_eq!(
        queue.push_coalescible(market(20, 77, 2_000), 0, samsung.clone()),
        Ok(Admit::Queued)
    );
    queue.pin_revision(&instrument("KRX:005930"), SourceRevision::new(77));

    assert_eq!(
        queue.push_coalescible(market(10, 76, 1_000), 0, samsung.clone()),
        Ok(Admit::Superseded),
        "stale incoming: dropped quietly, not backpressured"
    );
    assert_eq!(queue.stats().backpressured, 0);
    assert_eq!(queue.stats().stale_dropped, 1);

    // A genuinely newer tick still hits the pin.
    let refused = queue
        .push_coalescible(market(30, 78, 3_000), 0, samsung)
        .expect_err("the pinned revision still cannot be replaced");
    assert!(matches!(
        refused,
        Overload::Backpressure {
            reason: BackpressureReason::PinnedRevision,
            ..
        }
    ));
    assert_eq!(*queue.peek().expect("head").payload(), 2_000);
}

#[test]
fn an_older_tick_queued_alongside_does_not_become_the_coalesce_victim() {
    // With room to spare nothing is discarded, so two ticks of one stream can
    // sit in the queue at once. The later coalesce must give way from the
    // freshest of them, not from whichever was indexed last.
    let mut queue =
        BoundedQueue::<Payload>::with_capacity(PriorityClass::HotMarket, 2, None).expect("queue");
    let samsung = identity("KRX:005930", "TRADE");
    assert_eq!(
        queue.push_coalescible(market(30, 3, 3_000), 0, samsung.clone()),
        Ok(Admit::Queued)
    );
    assert_eq!(
        queue.push_coalescible(market(10, 1, 1_000), 0, samsung.clone()),
        Ok(Admit::Queued),
        "there is room, so the out-of-order tick is simply kept"
    );

    // Now full. An older tick than the freshest queued one is refused as stale.
    assert_eq!(
        queue.push_coalescible(market(20, 2, 2_000), 0, samsung.clone()),
        Ok(Admit::Superseded)
    );
    // A newer one gives way from revision 3, leaving revision 1 untouched.
    assert_eq!(
        queue.push_coalescible(market(40, 4, 4_000), 0, samsung),
        Ok(Admit::Coalesced)
    );

    let mut payloads = Vec::new();
    while let Some(event) = queue.pop() {
        payloads.push(*event.payload());
    }
    assert_eq!(payloads, vec![1_000, 4_000]);
}

#[test]
fn hot_market_without_a_coalesce_identity_backpressures() {
    let mut queue =
        BoundedQueue::<Payload>::with_capacity(PriorityClass::HotMarket, 1, None).expect("queue");
    assert_eq!(queue.push(market(10, 1, 1), 0), Ok(Admit::Queued));
    let refused = queue.push(market(20, 1, 2), 0).expect_err("full");
    assert!(matches!(
        refused,
        Overload::Backpressure {
            reason: BackpressureReason::QueueFull,
            ..
        }
    ));
    assert_eq!(queue.stats().dropped, 0);
}

// ── P4: defer ────────────────────────────────────────────────────────────────

#[test]
fn scan_defer_hands_the_evicted_event_back() {
    let mut queue =
        BoundedQueue::<Payload>::with_capacity(PriorityClass::Scan, 3, None).expect("queue");
    for seq in [10u64, 20, 30] {
        assert_eq!(queue.push(scan(seq), 0), Ok(Admit::Queued));
    }
    match queue
        .push(scan(40), 0)
        .expect("defer admits the newer scan")
    {
        Admit::Deferred(evicted) => {
            assert_eq!(evicted.event_id().as_str(), "C-000010");
            assert_eq!(*evicted.payload(), 10);
        }
        other => panic!("expected Deferred, got {other:?}"),
    }
    assert_eq!(queue.stats().deferred, 1);
    assert_eq!(queue.stats().dropped, 0, "defer must not discard");
    assert_eq!(
        drain_ids(&mut queue),
        vec!["C-000020", "C-000030", "C-000040"]
    );
}

#[test]
fn scan_defer_refuses_when_the_incoming_event_is_the_oldest() {
    let mut queue =
        BoundedQueue::<Payload>::with_capacity(PriorityClass::Scan, 2, None).expect("queue");
    assert_eq!(queue.push(scan(20), 0), Ok(Admit::Queued));
    assert_eq!(queue.push(scan(30), 0), Ok(Admit::Queued));
    let refused = queue.push(scan(5), 0).expect_err("the stalest scan waits");
    match refused {
        Overload::Deferred { event } => assert_eq!(event.event_id().as_str(), "C-000005"),
        other => panic!("expected Deferred, got {other:?}"),
    }
    assert_eq!(queue.stats().deferred, 1);
    assert_eq!(queue.stats().dropped, 0);
    assert_eq!(drain_ids(&mut queue), vec!["C-000020", "C-000030"]);
}

// ── bytes and metrics ────────────────────────────────────────────────────────

#[test]
fn byte_budget_rejects_oversized_and_accounts_exactly() {
    let mut queue = BoundedQueue::<Payload>::with_capacity(PriorityClass::Position, 10, Some(100))
        .expect("queue");
    assert_eq!(queue.capacity_bytes(), Some(100));
    assert_eq!(queue.push(position(1), 60), Ok(Admit::Queued));

    let refused = queue.push(position(2), 50).expect_err("byte budget");
    assert!(matches!(
        refused,
        Overload::Backpressure {
            reason: BackpressureReason::ByteBudget,
            ..
        }
    ));
    let refused = queue.push(position(3), 101).expect_err("oversized");
    assert!(matches!(
        refused,
        Overload::Backpressure {
            reason: BackpressureReason::Oversized,
            ..
        }
    ));

    assert_eq!(queue.push(position(4), 40), Ok(Admit::Queued));
    let stats = queue.stats();
    assert_eq!(stats.depth, 2);
    assert_eq!(stats.bytes_depth, 100);
    assert_eq!(stats.bytes_high_water, 100);
    assert_eq!(stats.backpressured, 2);
    assert_eq!(stats.dropped, 0);

    queue.pop();
    assert_eq!(queue.stats().bytes_depth, 40);
    assert_eq!(queue.stats().bytes_high_water, 100);
}

#[test]
fn queue_metrics_are_exact() {
    let mut queue =
        BoundedQueue::<Payload>::with_capacity(PriorityClass::HotMarket, 2, None).expect("queue");
    let samsung = identity("KRX:005930", "QUOTE");
    assert_eq!(
        queue.push_coalescible(market(10, 1, 1), 7, samsung.clone()),
        Ok(Admit::Queued)
    );
    assert_eq!(queue.push(market(20, 1, 2), 5), Ok(Admit::Queued));
    assert_eq!(
        queue.push_coalescible(market(30, 1, 3), 9, samsung),
        Ok(Admit::Coalesced)
    );
    let _ = queue.push(market(40, 1, 4), 1).expect_err("full");
    let _ = queue.push(market(20, 1, 2), 5).expect_err("duplicate");

    let stats = queue.stats();
    assert_eq!(stats.depth, 2);
    assert_eq!(stats.high_water, 2);
    assert_eq!(stats.bytes_depth, 14);
    assert_eq!(stats.bytes_high_water, 14);
    assert_eq!(stats.coalesced, 1);
    assert_eq!(stats.stale_dropped, 0);
    assert_eq!(stats.dropped, 1);
    assert_eq!(stats.deferred, 0);
    assert_eq!(stats.backpressured, 1);
    assert_eq!(stats.duplicate, 1);
}

// ── determinism ──────────────────────────────────────────────────────────────

#[test]
fn pop_order_is_the_ordering_key_whatever_the_push_order_was() {
    let build = || {
        (0..64u64)
            .map(|i| position(1_000 - i * 7))
            .collect::<Vec<_>>()
    };
    let mut reference = BoundedQueue::<Payload>::for_class(PriorityClass::Position).expect("queue");
    for event in build() {
        assert_eq!(reference.push(event, 0), Ok(Admit::Queued));
    }
    let expected = drain_ids(&mut reference);
    assert_eq!(expected.len(), 64);
    assert!(
        expected.windows(2).all(|pair| pair[0] < pair[1]),
        "pop order must be ascending by ordering key"
    );

    for seed in 1..=100u64 {
        let mut rng = Rng(seed);
        let mut events = build();
        rng.shuffle(&mut events);
        let mut queue = BoundedQueue::<Payload>::for_class(PriorityClass::Position).expect("queue");
        for event in events {
            assert_eq!(queue.push(event, 0), Ok(Admit::Queued));
        }
        assert_eq!(drain_ids(&mut queue), expected, "seed {seed}");
    }
}

// ── scheduler ────────────────────────────────────────────────────────────────

fn mixed_tape() -> Vec<EngineEvent<Payload>> {
    let mut tape = Vec::new();
    for seq in 0..8u64 {
        tape.push(safety(100 + seq));
        tape.push(execution(200 + seq));
        tape.push(position(300 + seq));
        tape.push(market(400 + seq, 1, seq));
        tape.push(scan(500 + seq));
    }
    tape
}

#[test]
fn scheduler_drains_in_strict_priority_order() {
    let mut scheduler: Scheduler<Payload> =
        Scheduler::new(StarvationBudget::never()).expect("scheduler");
    let mut tape = mixed_tape();
    tape.reverse();
    for event in tape {
        assert_eq!(scheduler.push(event, 0), Ok(Admit::Queued));
    }
    assert_eq!(scheduler.len(), 40);

    let served = scheduler.drain();
    let classes: Vec<PriorityClass> = served.iter().map(|(class, _)| *class).collect();
    let mut expected = Vec::new();
    for class in PriorityClass::IN_PROCESS {
        expected.extend(std::iter::repeat_n(class, 8));
    }
    assert_eq!(classes, expected);
    assert!(scheduler.is_empty());

    // and inside each class, ascending sequence key
    let safety_ids: Vec<&str> = served
        .iter()
        .filter(|(class, _)| *class == PriorityClass::Safety)
        .map(|(_, event)| event.event_id().as_str())
        .collect();
    assert_eq!(safety_ids.first(), Some(&"H-000100"));
    assert_eq!(safety_ids.last(), Some(&"H-000107"));
}

#[test]
fn scheduler_order_does_not_depend_on_push_order() {
    let reference = {
        let mut scheduler: Scheduler<Payload> =
            Scheduler::new(StarvationBudget::new(3).expect("budget")).expect("scheduler");
        for event in mixed_tape() {
            assert_eq!(scheduler.push(event, 0), Ok(Admit::Queued));
        }
        scheduler
            .drain()
            .into_iter()
            .map(|(class, event)| (class, event.event_id().as_str().to_string()))
            .collect::<Vec<_>>()
    };

    for seed in 1..=100u64 {
        let mut rng = Rng(seed ^ 0x9E37_79B9_7F4A_7C15);
        let mut tape = mixed_tape();
        rng.shuffle(&mut tape);
        let mut scheduler: Scheduler<Payload> =
            Scheduler::new(StarvationBudget::new(3).expect("budget")).expect("scheduler");
        for event in tape {
            assert_eq!(scheduler.push(event, 0), Ok(Admit::Queued));
        }
        let served: Vec<(PriorityClass, String)> = scheduler
            .drain()
            .into_iter()
            .map(|(class, event)| (class, event.event_id().as_str().to_string()))
            .collect();
        assert_eq!(served, reference, "seed {seed}");
    }
}

#[test]
fn starvation_budget_forces_one_service_after_the_bound() {
    // The budget rearranges P3 and P4 relative to each other, and only while
    // P0~P2 are idle. Five hot-market updates and one scan, nothing above them.
    let mut scheduler: Scheduler<Payload> =
        Scheduler::new(StarvationBudget::new(2).expect("budget")).expect("scheduler");
    for seq in 0..5u64 {
        assert_eq!(scheduler.push(market(seq, 1, seq), 0), Ok(Admit::Queued));
    }
    assert_eq!(scheduler.push(scan(900), 0), Ok(Admit::Queued));

    let classes: Vec<PriorityClass> = std::iter::from_fn(|| scheduler.next())
        .map(|(class, _)| class)
        .collect();
    assert_eq!(
        classes,
        vec![
            PriorityClass::HotMarket,
            PriorityClass::HotMarket,
            PriorityClass::Scan,
            PriorityClass::HotMarket,
            PriorityClass::HotMarket,
            PriorityClass::HotMarket,
        ]
    );

    let stats = scheduler.starvation();
    assert_eq!(stats.forced_services[PriorityClass::Scan.index()], 1);
    assert_eq!(stats.forced_services[PriorityClass::HotMarket.index()], 0);
    assert_eq!(stats.max_wait_events[PriorityClass::Scan.index()], 2);
    assert_eq!(stats.services[PriorityClass::HotMarket.index()], 5);
    assert_eq!(stats.services[PriorityClass::Scan.index()], 1);
}

#[test]
fn a_never_budget_keeps_strict_priority_and_still_measures_the_wait() {
    let mut scheduler: Scheduler<Payload> =
        Scheduler::new(StarvationBudget::never()).expect("scheduler");
    for seq in 0..5u64 {
        assert_eq!(scheduler.push(safety(seq), 0), Ok(Admit::Queued));
    }
    assert_eq!(scheduler.push(scan(900), 0), Ok(Admit::Queued));

    let classes: Vec<PriorityClass> = scheduler.drain().into_iter().map(|(c, _)| c).collect();
    assert_eq!(
        classes,
        vec![
            PriorityClass::Safety,
            PriorityClass::Safety,
            PriorityClass::Safety,
            PriorityClass::Safety,
            PriorityClass::Safety,
            PriorityClass::Scan,
        ]
    );
    let stats = scheduler.starvation();
    assert_eq!(stats.forced_services, [0; PriorityClass::COUNT]);
    assert_eq!(stats.max_wait_events[PriorityClass::Scan.index()], 5);
}

#[test]
fn starvation_budget_never_preempts_a_pending_safety_event() {
    // `IN-0021`: "P0~P2 안전성은 침해하지 않는다". A safety event keeps arriving
    // while one scan waits, with the tightest budget there is. The scan is
    // passed over every single time and the only thing that grows is the
    // measured delay — which is exactly what IN-0021 asked the budget to be.
    let mut scheduler: Scheduler<Payload> =
        Scheduler::new(StarvationBudget::new(1).expect("budget")).expect("scheduler");
    assert_eq!(scheduler.push(scan(900), 0), Ok(Admit::Queued));

    let mut classes = Vec::new();
    for seq in 0..6u64 {
        assert_eq!(scheduler.push(safety(seq), 0), Ok(Admit::Queued));
        let (class, _) = scheduler.next().expect("something to serve");
        classes.push(class);
        assert_eq!(
            scheduler
                .queue_stats(PriorityClass::Scan)
                .expect("scan stats")
                .depth,
            1,
            "the scan is still waiting after {} services",
            seq + 1
        );
    }
    assert_eq!(classes, vec![PriorityClass::Safety; 6]);

    let stats = scheduler.starvation();
    assert_eq!(stats.forced_services, [0; PriorityClass::COUNT]);
    assert_eq!(stats.max_wait_events[PriorityClass::Safety.index()], 0);
    assert_eq!(stats.max_wait_events[PriorityClass::Scan.index()], 6);
    assert_eq!(stats.services[PriorityClass::Scan.index()], 0);

    // Only once P0 falls quiet does the scan get its turn — as the natural
    // choice, not as a forced one.
    let (class, _) = scheduler.next().expect("scan");
    assert_eq!(class, PriorityClass::Scan);
    assert_eq!(
        scheduler.starvation().forced_services,
        [0; PriorityClass::COUNT]
    );
    assert!(scheduler.is_empty());
}

#[test]
fn starvation_budget_never_preempts_pending_execution_or_position_events() {
    // The same gate for P1 and P2: a hot-market backlog that has long blown
    // through its budget still waits behind execution and position work.
    for make in [
        execution as fn(u64) -> EngineEvent<Payload>,
        position as fn(u64) -> EngineEvent<Payload>,
    ] {
        let mut scheduler: Scheduler<Payload> =
            Scheduler::new(StarvationBudget::new(1).expect("budget")).expect("scheduler");
        assert_eq!(scheduler.push(scan(900), 0), Ok(Admit::Queued));
        assert_eq!(scheduler.push(market(800, 1, 1), 0), Ok(Admit::Queued));
        for seq in 0..4u64 {
            assert_eq!(scheduler.push(make(seq), 0), Ok(Admit::Queued));
        }

        let classes: Vec<PriorityClass> = scheduler.drain().into_iter().map(|(c, _)| c).collect();
        let higher = classes[0];
        assert!(matches!(
            higher,
            PriorityClass::Execution | PriorityClass::Position
        ));
        // The four higher events all go first, although P4 blew through its
        // budget of 1 on the very first service. Only once P1/P2 is empty does
        // the budget get to rearrange P4 ahead of P3.
        assert_eq!(
            classes,
            vec![
                higher,
                higher,
                higher,
                higher,
                PriorityClass::Scan,
                PriorityClass::HotMarket,
            ]
        );
        let stats = scheduler.starvation();
        assert_eq!(stats.forced_services[higher.index()], 0);
        assert_eq!(stats.forced_services[PriorityClass::Scan.index()], 1);
        assert_eq!(stats.max_wait_events[higher.index()], 0);
        assert_eq!(stats.max_wait_events[PriorityClass::Scan.index()], 4);
        assert_eq!(stats.max_wait_events[PriorityClass::HotMarket.index()], 5);
    }
}

#[test]
fn scheduler_routes_by_class_and_exposes_each_queue() {
    let mut scheduler: Scheduler<Payload> =
        Scheduler::new(StarvationBudget::new(4).expect("budget")).expect("scheduler");
    assert_eq!(scheduler.push(market(10, 5, 1), 3), Ok(Admit::Queued));
    assert_eq!(
        scheduler
            .queue_stats(PriorityClass::HotMarket)
            .expect("stats")
            .depth,
        1
    );
    assert_eq!(
        scheduler
            .queue_stats(PriorityClass::Safety)
            .expect("stats")
            .depth,
        0
    );

    // Pinning goes through the queue the scheduler owns.
    scheduler
        .queue_mut(PriorityClass::HotMarket)
        .expect("queue")
        .pin_revision(&instrument("KRX:005930"), SourceRevision::new(5));
    assert_eq!(
        scheduler
            .queue(PriorityClass::HotMarket)
            .expect("queue")
            .pinned()
            .len(),
        1
    );
}

#[test]
fn scheduler_refuses_a_mis_slotted_queue() {
    let queues = [
        BoundedQueue::<Payload>::for_class(PriorityClass::Safety).expect("q"),
        BoundedQueue::<Payload>::for_class(PriorityClass::Position).expect("q"),
        BoundedQueue::<Payload>::for_class(PriorityClass::Execution).expect("q"),
        BoundedQueue::<Payload>::for_class(PriorityClass::HotMarket).expect("q"),
        BoundedQueue::<Payload>::for_class(PriorityClass::Scan).expect("q"),
    ];
    assert!(matches!(
        Scheduler::from_queues(StarvationBudget::never(), queues),
        Err(RuntimeError::InvalidField { .. })
    ));
}

// ── IN-0042 pressure ladder ──────────────────────────────────────────────────

fn thresholds() -> PressureThresholds {
    PressureThresholds::new(750_000, 900_000, 700_000, 900_000, 2, 3).expect("thresholds")
}

fn reading(rss: u64, budget: u64, free_disk: u64, floor: u64, queue_ppm: u32) -> PressureInput {
    PressureInput::new(rss, budget, free_disk, floor, queue_ppm).expect("pressure input")
}

#[test]
fn pressure_permits_never_widen_as_the_level_rises() {
    let normal = Permits::for_level(PressureLevel::Normal);
    let pressure = Permits::for_level(PressureLevel::Pressure);
    let critical = Permits::for_level(PressureLevel::Critical);

    assert!(pressure.is_no_wider_than(&normal));
    assert!(critical.is_no_wider_than(&pressure));
    assert!(critical.is_no_wider_than(&normal));
    assert!(!normal.is_no_wider_than(&critical));

    // the exact table of IN-0042 / OPS-15
    assert_eq!(
        normal.as_pairs().map(|(_, allowed)| allowed),
        [true, true, true, true, true, true, true, true, true]
    );
    assert_eq!(
        pressure.as_pairs().map(|(_, allowed)| allowed),
        [false, false, false, true, true, true, true, true, true]
    );
    assert_eq!(
        critical.as_pairs().map(|(_, allowed)| allowed),
        [false, false, false, true, true, true, false, true, true]
    );
    // what each level must keep no matter what
    for level in PressureLevel::ALL {
        let permits = Permits::for_level(level);
        assert!(permits.protection, "{level} must keep protection");
        assert!(permits.reconcile, "{level} must keep reconcile");
        assert!(permits.hot_market, "{level} must keep hot market");
        assert!(permits.position_management, "{level} must keep PM");
        assert!(permits.execution, "{level} must keep execution");
    }
    assert!(!critical.new_risk, "CRITICAL must stop new risk");
}

#[test]
fn pressure_assess_reads_memory_queue_and_disk() {
    let t = thresholds();
    let gb = 1_000_000_000u64;
    assert_eq!(
        PressureLevel::assess(&reading(gb, 4 * gb, 100 * gb, 10 * gb, 0), &t),
        PressureLevel::Normal
    );
    // memory
    assert_eq!(
        PressureLevel::assess(&reading(3 * gb, 4 * gb, 100 * gb, 10 * gb, 0), &t),
        PressureLevel::Pressure
    );
    assert_eq!(
        PressureLevel::assess(&reading(38 * gb / 10, 4 * gb, 100 * gb, 10 * gb, 0), &t),
        PressureLevel::Critical
    );
    // queues
    assert_eq!(
        PressureLevel::assess(&reading(gb, 4 * gb, 100 * gb, 10 * gb, 700_000), &t),
        PressureLevel::Pressure
    );
    assert_eq!(
        PressureLevel::assess(&reading(gb, 4 * gb, 100 * gb, 10 * gb, 900_000), &t),
        PressureLevel::Critical
    );
    // disk: below 2× floor is PRESSURE, below the floor is CRITICAL
    assert_eq!(
        PressureLevel::assess(&reading(gb, 4 * gb, 15 * gb, 10 * gb, 0), &t),
        PressureLevel::Pressure
    );
    assert_eq!(
        PressureLevel::assess(&reading(gb, 4 * gb, 9 * gb, 10 * gb, 0), &t),
        PressureLevel::Critical
    );
    // a floor of zero disables the disk signal
    assert_eq!(
        PressureLevel::assess(&reading(gb, 4 * gb, 0, 0, 0), &t),
        PressureLevel::Normal
    );
    // ratio arithmetic is integer ppm
    assert_eq!(reading(1, 4, 0, 0, 0).rss_ratio_ppm(), 250_000);
    assert_eq!(reading(4, 4, 0, 0, 0).rss_ratio_ppm(), ONE_PPM);
}

#[test]
fn pressure_rises_at_once_and_recovers_only_after_hysteresis() {
    let mut gate = PressureGate::new(thresholds());
    let gb = 1_000_000_000u64;
    let calm = reading(gb, 4 * gb, 100 * gb, 10 * gb, 0);
    let hot = reading(3 * gb, 4 * gb, 100 * gb, 10 * gb, 0);

    assert_eq!(gate.level(), PressureLevel::Normal);
    let step = gate.observe(&hot);
    assert_eq!(step.level, PressureLevel::Pressure, "up is immediate");
    assert_eq!(step.assessed, PressureLevel::Pressure);
    assert!(!step.durable_flush_once);

    // recover_after = 3: two calm observations are not enough.
    for expected_calm in 1..=2u32 {
        let step = gate.observe(&calm);
        assert_eq!(step.level, PressureLevel::Pressure);
        assert_eq!(step.assessed, PressureLevel::Normal);
        assert_eq!(gate.calm_observations(), expected_calm);
    }
    let step = gate.observe(&calm);
    assert_eq!(step.level, PressureLevel::Normal);
    assert_eq!(gate.calm_observations(), 0);

    // a single hot sample in the middle of recovery resets the count
    gate.observe(&hot);
    gate.observe(&calm);
    gate.observe(&hot);
    assert_eq!(gate.calm_observations(), 0);
    assert_eq!(gate.level(), PressureLevel::Pressure);
}

#[test]
fn critical_steps_down_one_rung_at_a_time() {
    let mut gate = PressureGate::new(thresholds());
    let gb = 1_000_000_000u64;
    let calm = reading(gb, 4 * gb, 100 * gb, 10 * gb, 0);
    let critical = reading(gb, 4 * gb, 9 * gb, 10 * gb, 0);

    assert_eq!(gate.observe(&critical).level, PressureLevel::Critical);
    for _ in 0..3 {
        gate.observe(&calm);
    }
    assert_eq!(gate.level(), PressureLevel::Pressure);
    for _ in 0..3 {
        gate.observe(&calm);
    }
    assert_eq!(gate.level(), PressureLevel::Normal);
}

#[test]
fn the_durable_flush_fires_once_and_is_never_re_armed() {
    let mut gate = PressureGate::new(thresholds());
    let gb = 1_000_000_000u64;
    let calm = reading(gb, 4 * gb, 100 * gb, 10 * gb, 0);
    let critical = reading(gb, 4 * gb, 9 * gb, 10 * gb, 0);

    let step = gate.observe(&critical);
    assert_eq!(step.level, PressureLevel::Critical);
    assert!(step.durable_flush_once, "first CRITICAL entry flushes once");
    assert!(gate.durable_flush_fired());

    // staying in CRITICAL does not flush again
    assert!(!gate.observe(&critical).durable_flush_once);

    // recover all the way down, then go critical again: still no second flush
    for _ in 0..6 {
        gate.observe(&calm);
    }
    assert_eq!(gate.level(), PressureLevel::Normal);
    let step = gate.observe(&critical);
    assert_eq!(step.level, PressureLevel::Critical);
    assert!(
        !step.durable_flush_once,
        "IN-0042: no infinite flush loop on re-entry"
    );
}

#[test]
fn malformed_pressure_configuration_is_refused() {
    assert!(matches!(
        PressureInput::new(1, 0, 0, 0, 0),
        Err(RuntimeError::InvalidField { .. })
    ));
    assert!(matches!(
        PressureInput::new(1, 1, 0, 0, 1_000_001),
        Err(RuntimeError::InvalidField { .. })
    ));
    // PRESSURE must be reachable below CRITICAL
    assert!(matches!(
        PressureThresholds::new(900_000, 900_000, 700_000, 900_000, 2, 3),
        Err(RuntimeError::InvalidField { .. })
    ));
    assert!(matches!(
        PressureThresholds::new(750_000, 900_000, 950_000, 900_000, 2, 3),
        Err(RuntimeError::InvalidField { .. })
    ));
    assert!(matches!(
        PressureThresholds::new(750_000, 900_000, 700_000, 900_000, 0, 3),
        Err(RuntimeError::InvalidField { .. })
    ));
    assert!(matches!(
        PressureThresholds::new(750_000, 900_000, 700_000, 900_000, 2, 0),
        Err(RuntimeError::InvalidField { .. })
    ));
    assert!(matches!(
        PressureThresholds::new(0, 900_000, 700_000, 900_000, 2, 3),
        Err(RuntimeError::InvalidField { .. })
    ));
    assert!(matches!(
        PressureThresholds::new(750_000, 1_000_001, 700_000, 900_000, 2, 3),
        Err(RuntimeError::InvalidField { .. })
    ));
}

#[test]
fn a_blank_coalesce_key_is_refused() {
    assert!(matches!(
        CoalesceIdentity::new(instrument("KRX:005930"), "  "),
        Err(RuntimeError::InvalidField { .. })
    ));
    assert!(matches!(
        StarvationBudget::new(0),
        Err(RuntimeError::InvalidField { .. })
    ));
}
