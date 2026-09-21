//! IN-0052 acceptance through framing + session composition, with atomic errors.

use stock_runtime::IpcError;
use stock_runtime::ipc::{
    Channel, ChannelTransport, DecoderState, Execution, Frame, Handshake, Health, MAX_FRAME_BYTES,
    PROTOCOL_VERSION, Session, SessionEvent, Transport, encode,
};

fn handshake(ack: u64) -> Handshake {
    Handshake::new("session-a", ack, PROTOCOL_VERSION).unwrap()
}
fn frame(seq: u64, payload: &[u8]) -> Frame {
    Frame::new(Channel::Execution, seq, payload).unwrap()
}
fn connected() -> ChannelTransport<Execution> {
    let mut channel = ChannelTransport::new("session-a", 4, 100).unwrap();
    channel.connect(&handshake(0)).unwrap();
    channel
}
fn feed(channel: &mut ChannelTransport<Execution>, seq: u64) -> Vec<SessionEvent> {
    channel.push(&encode(&frame(seq, b"opaque")), 0)
}

#[test]
fn handshake_serde_round_trip_denies_unknown_missing_and_invalid_fields() {
    let value = handshake(42);
    let wire = serde_json::to_string(&value).unwrap();
    assert_eq!(serde_json::from_str::<Handshake>(&wire).unwrap(), value);
    assert_eq!(value.session_id(), "session-a");
    assert_eq!(value.last_acked_seq(), 42);
    assert_eq!(value.protocol_version(), PROTOCOL_VERSION);
    for bad in [
        r#"{"session_id":"session-a","last_acked_seq":0,"protocol_version":1,"ignored":true}"#,
        r#"{"session_id":"session-a","protocol_version":1}"#,
        r#"{"session_id":" ","last_acked_seq":0,"protocol_version":1}"#,
        r#"{"session_id":"session-a","last_acked_seq":0,"protocol_version":2}"#,
        r#"{"session_id":"session-a","last_acked_seq":-1,"protocol_version":1}"#,
    ] {
        assert!(serde_json::from_str::<Handshake>(bad).is_err(), "{bad}");
    }
}

#[test]
fn constructors_reject_blank_identity_zero_capacity_and_nonpositive_timeout() {
    assert_eq!(
        Session::<Execution>::new(" \n"),
        Err(IpcError::InvalidSessionId)
    );
    assert_eq!(
        Transport::new("session-a", 0, 1, 1),
        Err(IpcError::InvalidCapacity)
    );
    assert_eq!(
        Transport::new("session-a", 1, 0, 1),
        Err(IpcError::InvalidCapacity)
    );
    assert_eq!(
        Transport::new("session-a", 1, 1, 0),
        Err(IpcError::InvalidTimeout)
    );
    assert_eq!(
        Handshake::new("session-a", 0, 2),
        Err(IpcError::VersionMismatch {
            expected: 1,
            got: 2
        })
    );
}

#[test]
fn traffic_before_handshake_and_while_disconnected_changes_nothing() {
    let mut c = ChannelTransport::<Execution>::new("session-a", 1, 100).unwrap();
    for disconnect in [false, true] {
        if disconnect {
            c.disconnected(20);
        }
        let before = c.clone();
        assert_eq!(c.enqueue(b"intent"), Err(IpcError::NotConnected));
        assert_eq!(c.pop_outbound(), Err(IpcError::NotConnected));
        assert_eq!(
            feed(&mut c, 1),
            vec![SessionEvent::Reject(IpcError::NotConnected)]
        );
        assert_eq!(c.ack(0), Err(IpcError::NotConnected));
        assert_eq!(c, before);
    }
}

#[test]
fn duplicate_frame_is_dropped_counted_and_never_delivered_twice() {
    let mut c = connected();
    assert!(matches!(
        feed(&mut c, 1).as_slice(),
        [SessionEvent::Frame(_)]
    ));
    for count in 1..=100 {
        assert_eq!(feed(&mut c, 1), vec![SessionEvent::Duplicate { seq: 1 }]);
        assert_eq!(c.session().duplicate_count(), count);
        assert_eq!(c.session().last_received_seq(), 1);
    }
    assert_eq!(c.session().last_acked_seq(), 0);
}

#[test]
fn new_sequence_with_identical_payload_or_late_revision_is_delivered() {
    let mut c = connected();
    for (seq, payload) in [
        (1, b"revision-2".as_slice()),
        (2, b"revision-2"),
        (3, b"revision-1"),
    ] {
        let value = frame(seq, payload);
        assert_eq!(c.push(&encode(&value), 0), vec![SessionEvent::Frame(value)]);
    }
    assert_eq!(c.session().duplicate_count(), 0);
}

#[test]
fn reconnect_replay_is_ambiguous_preserves_payload_and_requires_consumer_ack() {
    let mut c = connected();
    for seq in 1..=2 {
        c.enqueue(b"outgoing").unwrap();
        c.pop_outbound().unwrap();
        feed(&mut c, seq);
    }
    c.ack(2).unwrap();
    c.disconnected(10);
    assert_eq!(c.handshake().last_acked_seq(), 2);
    c.connect(&handshake(2)).unwrap();
    assert_eq!(c.session().peer_last_acked(), 2);
    for seq in 1..=2 {
        assert_eq!(
            feed(&mut c, seq),
            vec![SessionEvent::AmbiguousReplay {
                seq,
                frame: frame(seq, b"opaque")
            }]
        );
        assert_eq!(feed(&mut c, seq), vec![SessionEvent::Duplicate { seq }]);
    }
    assert!(matches!(
        feed(&mut c, 3).as_slice(),
        [SessionEvent::Frame(_)]
    ));
    assert_eq!(c.session().last_acked_seq(), 2);
    c.ack(3).unwrap();
    assert_eq!(c.handshake().last_acked_seq(), 3);
}

#[test]
fn lost_ack_replay_is_ambiguous_even_when_peer_watermark_is_zero() {
    let mut c = connected();
    feed(&mut c, 1);
    assert_eq!(c.session().last_acked_seq(), 0);
    c.disconnected(1);
    c.connect(&handshake(0)).unwrap();
    assert!(matches!(
        feed(&mut c, 1).as_slice(),
        [SessionEvent::AmbiguousReplay { seq: 1, .. }]
    ));
    assert_eq!(c.session().last_acked_seq(), 0);
    c.ack(1).unwrap();
}

#[test]
fn peer_acked_reconnect_boundary_is_ambiguous_but_never_hides_unseen_gaps() {
    let mut c = connected();
    c.enqueue(b"outgoing-1").unwrap();
    c.enqueue(b"outgoing-2").unwrap();
    c.disconnected(1);
    c.connect(&handshake(2)).unwrap();
    let mut gap = c.clone();
    assert_eq!(
        feed(&mut gap, 2),
        vec![SessionEvent::Reject(IpcError::SequenceGap {
            expected: 1,
            got: 2
        })]
    );
    assert!(matches!(
        feed(&mut c, 1).as_slice(),
        [SessionEvent::AmbiguousReplay { seq: 1, .. }]
    ));
    assert!(matches!(
        feed(&mut c, 2).as_slice(),
        [SessionEvent::AmbiguousReplay { seq: 2, .. }]
    ));
    assert!(matches!(
        feed(&mut c, 3).as_slice(),
        [SessionEvent::Frame(_)]
    ));
}

#[test]
fn sequence_gap_isolates_and_preserves_watermarks_until_reconnect() {
    let mut c = connected();
    feed(&mut c, 1);
    assert_eq!(
        feed(&mut c, 3),
        vec![SessionEvent::Reject(IpcError::SequenceGap {
            expected: 2,
            got: 3
        })]
    );
    assert_eq!(c.session().last_received_seq(), 1);
    assert_eq!(c.session().health(), Health::Isolated);
    assert_eq!(c.decoder().state(), DecoderState::Poisoned);
    assert_eq!(
        feed(&mut c, 2),
        vec![SessionEvent::Reject(IpcError::ConnectionIsolated)]
    );
    assert_eq!(c.enqueue(b"blocked"), Err(IpcError::ConnectionIsolated));
    c.connect(&handshake(0)).unwrap();
    assert!(matches!(
        feed(&mut c, 2).as_slice(),
        [SessionEvent::Frame(_)]
    ));
}

#[test]
fn reconnect_replay_stream_cannot_skip_between_old_sequences() {
    let mut c = connected();
    for seq in 1..=3 {
        feed(&mut c, seq);
    }
    c.disconnected(1);
    c.connect(&handshake(0)).unwrap();
    assert!(matches!(
        feed(&mut c, 1).as_slice(),
        [SessionEvent::AmbiguousReplay { .. }]
    ));
    assert_eq!(
        feed(&mut c, 3),
        vec![SessionEvent::Reject(IpcError::SequenceGap {
            expected: 2,
            got: 3
        })]
    );
}

#[test]
fn session_mismatch_and_live_rehandshake_are_atomic() {
    let mut c = connected();
    feed(&mut c, 1);
    let other = Handshake::new("another-session", 0, PROTOCOL_VERSION).unwrap();
    let before = c.clone();
    assert_eq!(c.connect(&other), Err(IpcError::SessionMismatch));
    assert_eq!(c.connect(&handshake(0)), Err(IpcError::AlreadyConnected));
    assert_eq!(c, before);
    c.disconnected(1);
    let before = c.clone();
    assert_eq!(c.connect(&other), Err(IpcError::SessionMismatch));
    assert_eq!(c, before);
}

#[test]
fn local_and_peer_ack_regressions_and_future_acks_are_atomic() {
    let mut c = connected();
    feed(&mut c, 1);
    c.enqueue(b"outgoing").unwrap();
    c.ack(1).unwrap();
    c.acknowledge_peer(1).unwrap();
    let before = c.clone();
    for peer in [false, true] {
        let result = if peer {
            c.acknowledge_peer(0)
        } else {
            c.ack(0)
        };
        assert_eq!(
            result,
            Err(IpcError::AckRegression {
                previous: 1,
                got: 0
            })
        );
        let result = if peer {
            c.acknowledge_peer(2)
        } else {
            c.ack(2)
        };
        assert_eq!(result, Err(IpcError::AckBeyondSequence { last: 1, got: 2 }));
        assert_eq!(c, before);
    }
    c.ack(1).unwrap();
    c.acknowledge_peer(1).unwrap();
    assert_eq!(c, before);
    c.disconnected(1);
    let before = c.clone();
    assert_eq!(
        c.connect(&handshake(0)),
        Err(IpcError::AckRegression {
            previous: 1,
            got: 0
        })
    );
    assert_eq!(
        c.connect(&handshake(2)),
        Err(IpcError::AckBeyondSequence { last: 1, got: 2 })
    );
    assert_eq!(c, before);
}

#[test]
fn execution_backpressure_and_bad_payload_never_drop_or_allocate_sequence() {
    let mut c = ChannelTransport::<Execution>::new("session-a", 1, 100).unwrap();
    c.connect(&handshake(0)).unwrap();
    assert_eq!(c.enqueue(b"first"), Ok(1));
    let before = c.clone();
    assert_eq!(
        c.enqueue(b"second"),
        Err(IpcError::Backpressure { capacity: 1 })
    );
    assert_eq!(c, before);
    assert_eq!(c.pop_outbound().unwrap(), Some(encode(&frame(1, b"first"))));
    let before = c.clone();
    assert!(matches!(
        c.enqueue(&vec![0; MAX_FRAME_BYTES[0] as usize + 1]),
        Err(IpcError::Oversized { .. })
    ));
    assert_eq!(c, before);
    assert_eq!(c.enqueue(b"second"), Ok(2));
    assert_eq!(
        c.pop_outbound().unwrap(),
        Some(encode(&frame(2, b"second")))
    );
    assert_eq!(c.pop_outbound(), Ok(None));
}

#[test]
fn telemetry_flood_and_corruption_do_not_affect_execution_state() {
    let mut t = Transport::new("session-a", 2, 1, 100).unwrap();
    t.execution_mut().connect(&handshake(0)).unwrap();
    t.telemetry_mut().connect(&handshake(0)).unwrap();
    t.execution_mut().enqueue(b"intent").unwrap();
    let execution = t.execution().clone();
    assert_eq!(t.telemetry_mut().enqueue(b"snapshot"), Ok(1));
    let telemetry = t.telemetry().clone();
    for _ in 0..1000 {
        assert_eq!(
            t.telemetry_mut().enqueue(b"flood"),
            Err(IpcError::Backpressure { capacity: 1 })
        );
    }
    assert_eq!(t.telemetry(), &telemetry);
    assert_eq!(t.execution(), &execution);
    let telemetry_frame = Frame::new(Channel::Telemetry, 1, b"snapshot").unwrap();
    assert_eq!(
        t.telemetry_mut().pop_outbound().unwrap(),
        Some(encode(&telemetry_frame))
    );
    let mut bad = encode(&telemetry_frame);
    bad[15] ^= 1;
    assert_eq!(
        t.telemetry_mut().push(&bad, 0),
        vec![SessionEvent::Reject(IpcError::Corrupt)]
    );
    assert_eq!(t.execution(), &execution);
    assert_eq!(t.health(), Health::Connected);
    assert_eq!(
        t.execution_mut().pop_outbound().unwrap(),
        Some(encode(&frame(1, b"intent")))
    );
    assert!(matches!(
        feed(t.execution_mut(), 1).as_slice(),
        [SessionEvent::Frame(_)]
    ));
}

#[test]
fn disconnect_health_retains_first_time_and_reconnect_keeps_queue_and_sequences() {
    let mut t = Transport::new("session-a", 3, 1, 100).unwrap();
    t.execution_mut().connect(&handshake(0)).unwrap();
    t.execution_mut().enqueue(b"first").unwrap();
    t.disconnected(50);
    t.disconnected(70);
    assert_eq!(t.health(), Health::Disconnected { since: 50 });
    assert_eq!(
        t.telemetry().session().health(),
        Health::Disconnected { since: 50 }
    );
    t.execution_mut().connect(&handshake(0)).unwrap();
    assert_eq!(t.execution_mut().enqueue(b"second"), Ok(2));
    assert_eq!(
        t.execution_mut().pop_outbound().unwrap(),
        Some(encode(&frame(1, b"first")))
    );
    assert_eq!(
        t.execution_mut().pop_outbound().unwrap(),
        Some(encode(&frame(2, b"second")))
    );
}

#[test]
fn sequence_reject_rolls_back_batch_buffer_delivery_and_duplicate_count() {
    let mut c = connected();
    feed(&mut c, 1);
    let second = encode(&frame(2, b"second"));
    assert!(c.push(&second[..2], 0).is_empty());
    let mut tail = second[2..].to_vec();
    tail.extend_from_slice(&encode(&frame(2, b"second")));
    tail.extend_from_slice(&encode(&frame(4, b"gap")));
    assert_eq!(
        c.push(&tail, 1),
        vec![SessionEvent::Reject(IpcError::SequenceGap {
            expected: 3,
            got: 4
        })]
    );
    assert_eq!(c.decoder().buffered(), &second[..2]);
    assert_eq!(c.session().last_received_seq(), 1);
    assert_eq!(c.session().duplicate_count(), 0);
    assert_eq!(c.session().last_acked_seq(), 0);
}

#[test]
fn framing_reject_rolls_back_session_and_partial_bytes() {
    let mut c = connected();
    let first = encode(&frame(1, b"first"));
    let mut bad = encode(&frame(2, b"corrupt"));
    bad[15] ^= 1;
    assert!(c.push(&first[..2], 0).is_empty());
    let mut tail = first[2..].to_vec();
    tail.extend_from_slice(&bad);
    assert_eq!(
        c.push(&tail, 1),
        vec![SessionEvent::Reject(IpcError::Corrupt)]
    );
    assert_eq!(c.decoder().buffered(), &first[..2]);
    assert_eq!(c.session().last_received_seq(), 0);
}

#[test]
fn acceptance_bad_fixtures_emit_zero_deliveries_through_transport() {
    let valid = encode(&frame(1, b"payload"));
    let mut version = valid.clone();
    version[5] = 2;
    let mut oversized = valid.clone();
    oversized[..4].copy_from_slice(&u32::MAX.to_be_bytes());
    let mut crc = valid.clone();
    crc[15] ^= 1;
    let mut unknown = valid.clone();
    unknown[6] = 0;
    for bad in [version, oversized, crc, unknown] {
        let mut c = connected();
        assert!(matches!(
            c.push(&bad, 0).as_slice(),
            [SessionEvent::Reject(_)]
        ));
        assert_eq!(c.session().last_received_seq(), 0);
        assert_eq!(
            c.push(&valid, 1),
            vec![SessionEvent::Reject(IpcError::ConnectionIsolated)]
        );
    }
}

#[test]
fn half_frame_transport_timeout_emits_zero_deliveries_and_resets_on_reconnect() {
    let mut c = connected();
    let first = frame(1, b"payload");
    let wire = encode(&first);
    for byte in &wire[..wire.len() - 1] {
        assert!(c.push(&[*byte], 0).is_empty());
    }
    assert_eq!(c.session().last_received_seq(), 0);
    assert_eq!(
        c.push(&wire[wire.len() - 1..], 99),
        vec![SessionEvent::Frame(first)]
    );
    let next = encode(&frame(2, b"next"));
    assert!(c.push(&next[..1], 100).is_empty());
    assert_eq!(
        c.push(&next[1..], 200),
        vec![SessionEvent::Reject(IpcError::HalfFrameTimeout)]
    );
    assert!(c.decoder().buffered().is_empty());
    assert_eq!(c.session().last_received_seq(), 1);
    c.connect(&handshake(0)).unwrap();
    assert!(matches!(
        c.push(&next, 0).as_slice(),
        [SessionEvent::Frame(_)]
    ));
}

#[test]
fn time_reject_preserves_whole_transport_without_isolating() {
    let mut c = connected();
    let wire = encode(&frame(1, b"payload"));
    assert!(c.push(&wire[..1], 20).is_empty());
    let before = c.clone();
    assert_eq!(
        c.push(&wire[1..], 19),
        vec![SessionEvent::Reject(IpcError::TimeRegression {
            previous: 20,
            got: 19
        })]
    );
    assert_eq!(c, before);
}

#[test]
fn duplex_sessions_exchange_real_handshakes_and_replay_without_redelivery() {
    let mut a = connected();
    let mut b = connected();
    for seq in 1..=3 {
        a.enqueue(b"intent").unwrap();
        b.enqueue(b"report").unwrap();
        let a_bytes = a.pop_outbound().unwrap().unwrap();
        let b_bytes = b.pop_outbound().unwrap().unwrap();
        assert!(matches!(
            a.push(&b_bytes, 0).as_slice(),
            [SessionEvent::Frame(_)]
        ));
        assert!(matches!(
            b.push(&a_bytes, 0).as_slice(),
            [SessionEvent::Frame(_)]
        ));
        a.ack(seq).unwrap();
        b.ack(seq).unwrap();
    }
    a.disconnected(1);
    b.disconnected(1);
    a.connect(&b.handshake()).unwrap();
    b.connect(&a.handshake()).unwrap();
    assert_eq!(a.session().peer_last_acked(), 3);
    assert_eq!(b.session().peer_last_acked(), 3);
    assert!(matches!(
        feed(&mut a, 3).as_slice(),
        [SessionEvent::AmbiguousReplay { seq: 3, .. }]
    ));
    assert!(matches!(
        feed(&mut b, 3).as_slice(),
        [SessionEvent::AmbiguousReplay { seq: 3, .. }]
    ));
    assert!(matches!(
        feed(&mut a, 4).as_slice(),
        [SessionEvent::Frame(_)]
    ));
}
