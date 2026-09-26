use stock_ipc::session::SessionCheckpoint;
use stock_ipc::{
    Channel, ChannelKind, DecodeEvent, Execution, Frame, FrameDecoder, FrameHeader, Handshake,
    Health, IpcError, PROTOCOL_VERSION, Session, SessionEvent, Telemetry, encode,
};

#[test]
fn checkpoint_is_usable_by_an_external_consumer_without_connection_state() {
    let mut session = Session::<Execution>::new("persisted").unwrap();
    session.connect(&session.handshake()).unwrap();
    session.send(b"intent").unwrap();
    let checkpoint = session.checkpoint();
    assert_eq!(checkpoint.session_id(), "persisted");
    assert_eq!(checkpoint.last_sent_seq(), 1);
    assert!(Session::<Telemetry>::restore(checkpoint.clone()).is_err());
    let restored = Session::<Execution>::restore(checkpoint.clone()).unwrap();
    assert_eq!(restored.health(), Health::AwaitingHandshake);
    assert_eq!(restored.checkpoint(), checkpoint);
}

#[test]
fn exact_wire_validation_preserves_identity_and_rejects_non_frames() {
    for channel in [Channel::Execution, Channel::Telemetry] {
        for seq in [1, (1_u64 << 63) - 1, 1_u64 << 63, u64::MAX] {
            for payload in [&b""[..], &b"\0\xff\r\nexact"[..]] {
                let frame = Frame::new(channel, seq, payload).unwrap();
                let bytes = encode(&frame);
                assert_eq!(
                    FrameHeader::decode_exact(channel, &bytes).unwrap(),
                    *frame.header()
                );
                for end in 0..bytes.len() {
                    assert!(FrameHeader::decode_exact(channel, &bytes[..end]).is_err());
                }
                let mut trailing = bytes.clone();
                trailing.push(0);
                assert!(FrameHeader::decode_exact(channel, &trailing).is_err());
                assert!(FrameHeader::decode_exact(channel, &bytes.repeat(2)).is_err());
                for index in 0..bytes.len() {
                    let mut damaged = bytes.clone();
                    damaged[index] ^= 0x80;
                    assert!(
                        FrameHeader::decode_exact(channel, &damaged).is_err(),
                        "byte {index}"
                    );
                }
                let other = if channel == Channel::Execution {
                    Channel::Telemetry
                } else {
                    Channel::Execution
                };
                assert!(matches!(
                    FrameHeader::decode_exact(other, &bytes),
                    Err(IpcError::ChannelMismatch { .. })
                ));
            }
        }
        let cap = channel.max_frame_bytes() as usize;
        let bytes = encode(&Frame::new(channel, 1, &vec![0xff; cap]).unwrap());
        assert!(FrameHeader::decode_exact(channel, &bytes).is_ok());
        let mut oversized = bytes;
        oversized[..4].copy_from_slice(&((cap + 1) as u32).to_be_bytes());
        assert!(matches!(
            FrameHeader::decode_exact(channel, &oversized),
            Err(IpcError::Oversized { .. })
        ));
    }
}

#[test]
fn exact_and_streaming_validation_share_the_same_wire_contract() {
    fn check<C: ChannelKind>(bytes: &[u8]) {
        let exact = FrameHeader::decode_exact(C::CHANNEL, bytes);
        // Exercise the same bytes both whole and split through the header.
        for chunk_size in [1, 7, bytes.len().max(1)] {
            let mut decoder = FrameDecoder::<C>::new(100).unwrap();
            let events = bytes
                .chunks(chunk_size)
                .flat_map(|chunk| decoder.push(chunk, 1))
                .collect::<Vec<_>>();
            match exact {
                Ok(header) => {
                    let [DecodeEvent::Frame(frame)] = events.as_slice() else {
                        panic!("exact validation accepted but streaming did not: {events:?}");
                    };
                    assert_eq!(*frame.header(), header);
                    assert_eq!(encode(frame), bytes);
                    assert!(decoder.buffered().is_empty());
                }
                Err(_) => assert!(
                    !matches!(events.as_slice(), [DecodeEvent::Frame(_)])
                        || !decoder.buffered().is_empty(),
                    "exact validation rejected a complete streaming frame"
                ),
            }
        }
    }

    for channel in [Channel::Execution, Channel::Telemetry] {
        let valid = encode(&Frame::new(channel, u64::MAX, b"\0\xffexact").unwrap());
        let mut cases = vec![valid.clone(), valid.repeat(2)];
        let mut trailing = valid.clone();
        trailing.push(0);
        cases.push(trailing);
        for end in 0..valid.len() {
            cases.push(valid[..end].to_vec());
        }
        for index in 0..valid.len() {
            for bit in 0..8 {
                let mut damaged = valid.clone();
                damaged[index] ^= 1 << bit;
                cases.push(damaged);
            }
        }
        for bytes in cases {
            check::<Execution>(&bytes);
            check::<Telemetry>(&bytes);
        }
    }
}

/// GPT-AUTO-CHECK B-0033: a checkpoint of `last_acked = 50`, `last_received =
/// 100`. The frames 51..99 were seen by a process that no longer exists; this
/// one has handled none of them. A replay that starts at 100 would let a
/// cumulative ack of 100 cover them, and 51..99 would then count as duplicates
/// and never be handled at all. The restored replay must start no later than
/// 51, and nothing above what this process was delivered can be acknowledged.
#[test]
fn restored_replay_starts_at_the_first_unacknowledged_frame() {
    let checkpoint =
        SessionCheckpoint::new(Channel::Execution, "persisted", 0, 50, 0, 100).unwrap();
    let frame = |seq: u64| Frame::new(Channel::Execution, seq, b"work").unwrap();
    let peer = Handshake::new("persisted", 0, PROTOCOL_VERSION).unwrap();

    let mut skipping = Session::<Execution>::restore(checkpoint.clone()).unwrap();
    skipping.connect(&peer).unwrap();
    assert_eq!(
        skipping.ack(100),
        Err(IpcError::AckBeyondSequence { last: 50, got: 100 }),
        "nothing past the durable ack was delivered to this process"
    );
    assert_eq!(
        skipping.receive(frame(100)),
        SessionEvent::Reject(IpcError::SequenceGap {
            expected: 51,
            got: 100
        })
    );
    assert_eq!(skipping.health(), Health::Isolated);
    assert_eq!(skipping.last_acked_seq(), 50);

    let mut session = Session::<Execution>::restore(checkpoint).unwrap();
    session.connect(&peer).unwrap();
    for seq in 51..=100 {
        assert!(matches!(
            session.receive(frame(seq)),
            SessionEvent::AmbiguousReplay { .. }
        ));
        assert_eq!(
            session.ack(seq + 1),
            Err(IpcError::AckBeyondSequence {
                last: seq,
                got: seq + 1
            })
        );
    }
    session.ack(100).unwrap();
    assert!(matches!(
        session.receive(frame(101)),
        SessionEvent::Frame(_)
    ));
    assert_eq!(session.duplicate_count(), 0);
}

#[test]
fn restored_handshake_rejects_ack_regression_and_overrun_without_changing_checkpoint() {
    for sent in [2, 1_u64 << 63, u64::MAX] {
        let cp =
            SessionCheckpoint::new(Channel::Execution, "persisted", sent, 0, sent - 1, 0).unwrap();
        let mut session = Session::<Execution>::restore(cp.clone()).unwrap();
        assert_eq!(
            session.send(b"before handshake"),
            Err(IpcError::NotConnected)
        );
        let mut bad = vec![
            Handshake::new("other", sent, PROTOCOL_VERSION).unwrap(),
            Handshake::new("persisted", sent - 2, PROTOCOL_VERSION).unwrap(),
        ];
        if let Some(overrun) = sent.checked_add(1) {
            bad.push(Handshake::new("persisted", overrun, PROTOCOL_VERSION).unwrap());
        }
        for handshake in bad {
            assert!(session.connect(&handshake).is_err());
            assert_eq!(session.checkpoint(), cp);
            assert_eq!(session.health(), Health::AwaitingHandshake);
        }
        session
            .connect(&Handshake::new("persisted", sent, PROTOCOL_VERSION).unwrap())
            .unwrap();
        assert_eq!(session.peer_last_acked(), sent);
        if sent == u64::MAX {
            assert_eq!(session.send(b"exhausted"), Err(IpcError::SequenceExhausted));
        } else {
            assert_eq!(session.send(b"next").unwrap().header().seq, sent + 1);
        }
    }
}
