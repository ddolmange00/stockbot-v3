//! IN-0052 framing fixtures: malformed or partial input emits zero frames.

use stock_runtime::IpcError;
use stock_runtime::ipc::{
    Channel, DecodeEvent, DecoderState, Execution, Frame, FrameDecoder, HEADER_BYTES,
    MAX_FRAME_BYTES, PROTOCOL_VERSION, Telemetry, encode,
};

fn frame(seq: u64, payload: &[u8]) -> Frame {
    Frame::new(Channel::Execution, seq, payload).unwrap()
}

fn decoder() -> FrameDecoder<Execution> {
    FrameDecoder::new(100).unwrap()
}

#[test]
fn wire_layout_and_crc_match_independent_zlib_fixture() {
    // Python struct.pack('>IHBQ', 9, 1, 1, 1), zlib.crc32(prefix+b'123456789').
    let expected = hex::decode("000000090001010000000000000001e36630c7313233343536373839").unwrap();
    let value = frame(1, b"123456789");
    assert_eq!(encode(&value), expected);
    assert_eq!(
        decoder().push(&expected, 0),
        vec![DecodeEvent::Frame(value)]
    );
}

#[test]
fn half_frame_in_one_byte_pieces_emits_only_when_complete() {
    let value = frame(1, b"opaque protobuf bytes");
    let wire = encode(&value);
    let mut d = decoder();
    for (index, byte) in wire.iter().enumerate() {
        let events = d.push(&[*byte], index as i64);
        if index + 1 == wire.len() {
            assert_eq!(events, vec![DecodeEvent::Frame(value.clone())]);
        } else {
            assert!(events.is_empty());
            assert_eq!(d.buffered(), &wire[..=index]);
        }
    }
    assert!(d.buffered().is_empty());
}

#[test]
fn half_frame_timeout_discards_and_isolates_even_when_tail_arrives() {
    let wire = encode(&frame(1, b"payload"));
    for tail in [&[][..], &wire[1..]] {
        let mut d = decoder();
        assert!(d.push(&wire[..1], 10).is_empty());
        assert!(d.push(&[], 109).is_empty());
        assert_eq!(
            d.push(tail, 110),
            vec![DecodeEvent::Reject(IpcError::HalfFrameTimeout)]
        );
        assert!(d.buffered().is_empty());
        assert_eq!(d.state(), DecoderState::Poisoned);
        assert_eq!(
            d.push(&wire, 111),
            vec![DecodeEvent::Reject(IpcError::ConnectionIsolated)]
        );
    }
}

#[test]
fn half_frame_timeout_is_not_extended_by_trickled_bytes() {
    let wire = encode(&frame(1, b"payload"));
    let mut d = decoder();
    assert!(d.push(&wire[..1], 0).is_empty());
    assert!(d.push(&wire[1..2], 99).is_empty());
    assert_eq!(
        d.push(&wire[2..], 100),
        vec![DecodeEvent::Reject(IpcError::HalfFrameTimeout)]
    );
}

#[test]
fn next_partial_frame_gets_its_own_start_time() {
    let first = frame(1, b"first");
    let next = frame(2, b"next");
    let first_wire = encode(&first);
    let next_wire = encode(&next);
    let mut d = decoder();
    assert!(d.push(&first_wire[..1], 0).is_empty());
    let mut middle = first_wire[1..].to_vec();
    middle.extend_from_slice(&next_wire[..1]);
    assert_eq!(d.push(&middle, 90), vec![DecodeEvent::Frame(first)]);
    assert_eq!(d.push(&next_wire[1..], 189), vec![DecodeEvent::Frame(next)]);
}

#[test]
fn oversized_length_is_rejected_from_prefix_before_payload_allocation() {
    for len in [MAX_FRAME_BYTES[0] + 1, u32::MAX] {
        let mut d = decoder();
        assert_eq!(
            d.push(&len.to_be_bytes(), 0),
            vec![DecodeEvent::Reject(IpcError::Oversized {
                len: u64::from(len),
                max: MAX_FRAME_BYTES[0],
            })]
        );
        assert!(d.buffered().is_empty());
        assert_eq!(d.state(), DecoderState::Poisoned);
    }
}

#[test]
fn version_mismatch_rejects_and_preserves_previous_partial_buffer() {
    let mut wire = encode(&frame(1, b"payload"));
    wire[4..6].copy_from_slice(&(PROTOCOL_VERSION + 1).to_be_bytes());
    assert_atomic_reject(
        &wire,
        IpcError::VersionMismatch {
            expected: PROTOCOL_VERSION,
            got: PROTOCOL_VERSION + 1,
        },
    );
}

#[test]
fn corrupt_crc_payload_and_sequence_all_reject() {
    for index in [7, 15, HEADER_BYTES] {
        let mut wire = encode(&frame(1, b"payload"));
        wire[index] ^= 1;
        assert_atomic_reject(&wire, IpcError::Corrupt);
    }
}

#[test]
fn unknown_channel_rejects_without_fallback() {
    let mut wire = encode(&frame(1, b"payload"));
    wire[6] = 255;
    assert_atomic_reject(&wire, IpcError::UnknownChannel { code: 255 });
}

#[test]
fn valid_other_channel_is_rejected_by_bound_decoder() {
    let wire = encode(&Frame::new(Channel::Telemetry, 1, b"payload").unwrap());
    assert_atomic_reject(
        &wire,
        IpcError::ChannelMismatch {
            expected: 1,
            got: 2,
        },
    );
}

fn assert_atomic_reject(wire: &[u8], reason: IpcError) {
    let mut d = decoder();
    assert!(d.push(&wire[..2], 0).is_empty());
    let before = d.buffered().to_vec();
    assert_eq!(d.push(&wire[2..], 1), vec![DecodeEvent::Reject(reason)]);
    assert_eq!(d.buffered(), before);
    assert_eq!(d.state(), DecoderState::Poisoned);
}

#[test]
fn poisoned_stays_poisoned_until_reset_and_never_scans() {
    let good = frame(1, b"valid");
    let mut bad = encode(&good);
    bad[15] ^= 1;
    bad.extend_from_slice(&encode(&good));
    let mut d = decoder();
    assert_eq!(
        d.push(&bad, 0),
        vec![DecodeEvent::Reject(IpcError::Corrupt)]
    );
    let before = d.clone();
    for input in [&[][..], &encode(&good)] {
        assert_eq!(
            d.push(input, 1),
            vec![DecodeEvent::Reject(IpcError::ConnectionIsolated)]
        );
        assert_eq!(d, before);
    }
    d.reset();
    assert_eq!(d.push(&encode(&good), -1), vec![DecodeEvent::Frame(good)]);
}

#[test]
fn later_bad_frame_rolls_back_whole_push_and_keeps_original_half_frame() {
    let first = encode(&frame(1, b"first"));
    let mut bad = encode(&frame(2, b"bad"));
    bad[15] ^= 1;
    let mut d = decoder();
    assert!(d.push(&first[..2], 0).is_empty());
    let before = d.buffered().to_vec();
    let mut rest = first[2..].to_vec();
    rest.extend_from_slice(&bad);
    assert_eq!(
        d.push(&rest, 1),
        vec![DecodeEvent::Reject(IpcError::Corrupt)]
    );
    assert_eq!(d.buffered(), before);
}

#[test]
fn encode_decode_round_trip_one_through_64_frames_all_chunk_sizes() {
    for count in 1..=64 {
        let frames: Vec<_> = (1..=count)
            .map(|seq| frame(seq, &vec![seq as u8; seq as usize % 13]))
            .collect();
        let bytes: Vec<_> = frames.iter().flat_map(encode).collect();
        let expected: Vec<_> = frames.into_iter().map(DecodeEvent::Frame).collect();
        for chunk_size in [1, 2, 7, HEADER_BYTES, 31, bytes.len()] {
            let mut d = decoder();
            let actual: Vec<_> = bytes
                .chunks(chunk_size)
                .flat_map(|chunk| d.push(chunk, 0))
                .collect();
            assert_eq!(actual, expected, "count={count}, chunk_size={chunk_size}");
            assert!(d.buffered().is_empty());
        }
    }
}

#[test]
fn frame_caps_include_exact_boundary_and_channels_have_different_limits() {
    assert!(MAX_FRAME_BYTES[0] < MAX_FRAME_BYTES[1]);
    let mut execution = decoder();
    let mut telemetry = FrameDecoder::<Telemetry>::new(100).unwrap();
    for channel in [Channel::Execution, Channel::Telemetry] {
        let max = channel.max_frame_bytes();
        let payload = vec![42; max as usize];
        let value = Frame::new(channel, u64::MAX, &payload).unwrap();
        let wire = encode(&value);
        assert_eq!(wire.len(), HEADER_BYTES + max as usize);
        let actual = match channel {
            Channel::Execution => execution.push(&wire, 0),
            Channel::Telemetry => telemetry.push(&wire, 0),
        };
        assert_eq!(actual, vec![DecodeEvent::Frame(value)]);
        assert_eq!(
            Frame::new(channel, 1, &vec![0; max as usize + 1]),
            Err(IpcError::Oversized {
                len: u64::from(max) + 1,
                max,
            })
        );
    }
}

#[test]
fn invalid_timeout_and_zero_sequence_are_refused() {
    for timeout in [0, -1, i64::MIN] {
        assert_eq!(
            FrameDecoder::<Execution>::new(timeout),
            Err(IpcError::InvalidTimeout)
        );
    }
    assert_eq!(
        Frame::new(Channel::Execution, 0, &[]),
        Err(IpcError::Corrupt)
    );
    let mut wire = encode(&frame(1, &[]));
    wire[7..15].fill(0);
    assert_atomic_reject(&wire, IpcError::Corrupt);
}

#[test]
fn time_regression_is_atomic_and_full_i64_range_does_not_overflow() {
    let wire = encode(&frame(1, b"payload"));
    let mut d = decoder();
    assert!(d.push(&wire[..1], 10).is_empty());
    let before = d.clone();
    assert_eq!(
        d.push(&wire[1..], 9),
        vec![DecodeEvent::Reject(IpcError::TimeRegression {
            previous: 10,
            got: 9
        })]
    );
    assert_eq!(d, before);
    assert_eq!(d.push(&wire[1..], 11).len(), 1);
    d.reset();
    assert!(d.push(&wire[..1], i64::MIN).is_empty());
    assert_eq!(
        d.push(&[], i64::MAX),
        vec![DecodeEvent::Reject(IpcError::HalfFrameTimeout)]
    );
}
