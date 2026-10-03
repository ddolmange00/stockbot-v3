//! Golden: feed sequence FSM (`plan/DAT.md`, IN-0022).
//!
//! Contiguous stream, gap → buffer → snapshot → replay → healthy, a snapshot
//! that does not close the hole, duplicate drops, backward → CONFLICTED and the
//! reconnect-with-reset recovery, a source with no sequence at all, staleness
//! that does not erase the sequence state, and the bounded buffer.

use stock_feed::error::FeedError;
use stock_feed::sequence::{
    MAX_BUFFERED_DELTAS, SeqState, SeqTracker, SequenceCheckpoint, Transition,
};

const STALE_AFTER_NS: i64 = 5_000;

fn tracker() -> SeqTracker {
    SeqTracker::new(STALE_AFTER_NS, MAX_BUFFERED_DELTAS).expect("valid tolerance and capacity")
}

#[test]
fn checkpointed_sequence_phases_preserve_the_next_actual_transition() {
    for phase in 0..9 {
        let mut original = tracker();
        if phase > 0 {
            original.on_tick(1_000).unwrap();
        }
        if phase > 1 {
            original.on_snapshot(Some(1), 100, 1_100).unwrap();
            original.on_delta(Some(101), 1_200).unwrap();
        }
        if phase > 2 {
            original.on_delta(Some(103), 1_300).unwrap();
        }
        match phase {
            4 => {
                original.on_tick(7_000).unwrap();
            }
            5 => {
                original.drain_buffered();
            }
            6 => {
                original.on_delta(Some(90), 1_400).unwrap();
            }
            7 => {
                original.on_delta(None, 1_400).unwrap();
            }
            8 => {
                original.on_delta(None, 1_400).unwrap();
                original.on_delta(Some(90), 1_500).unwrap();
            }
            _ => {}
        }
        let saved = original.checkpoint(8_000).unwrap();
        let saved: SequenceCheckpoint =
            serde_json::from_slice(&serde_json::to_vec(&saved).unwrap()).unwrap();
        let mut restored =
            SeqTracker::restore_checkpoint(&saved, STALE_AFTER_NS, MAX_BUFFERED_DELTAS, 8_000)
                .unwrap();
        assert_eq!(restored.state(), original.state(), "phase {phase}");
        assert_eq!(restored.healthy_intervals(), original.healthy_intervals());
        assert_eq!(restored.on_tick(8_001), original.on_tick(8_001));
        assert_eq!(
            restored.on_delta(None, 8_002),
            original.on_delta(None, 8_002)
        );
        assert_eq!(
            restored.on_delta(Some(104), 8_003),
            original.on_delta(Some(104), 8_003)
        );
        assert_eq!(
            restored.on_snapshot(Some(2), 102, 8_004),
            original.on_snapshot(Some(2), 102, 8_004)
        );
        assert_eq!(
            restored.checkpoint(8_004).unwrap(),
            original.checkpoint(8_004).unwrap()
        );
    }
}

#[test]
fn sequence_checkpoint_rejects_invalid_proof_and_configuration() {
    let mut original = synced(100, 1_000);
    original.on_delta(Some(103), 1_100).unwrap();
    let saved = original.checkpoint(2_000).unwrap();
    let value = serde_json::to_value(&saved).unwrap();
    let mut cases = Vec::new();
    let mut bad = value.clone();
    bad["buffer"] = serde_json::json!([103, 103]);
    cases.push(bad);
    let mut bad = value.clone();
    bad["clock"] = serde_json::json!(3_000);
    cases.push(bad);
    let mut bad = value.clone();
    bad["phase"]["Gap"]["expected"] = serde_json::json!(105);
    cases.push(bad);
    let mut bad = value.clone();
    bad["healthy_intervals"] = serde_json::json!(1);
    cases.push(bad);
    let mut bad = value.clone();
    bad["stale_since_ns"] = serde_json::json!(1_500);
    cases.push(bad);
    let mut bad = value.clone();
    bad["clock"] = serde_json::Value::Null;
    cases.push(bad);
    for value in cases {
        let bad: SequenceCheckpoint = serde_json::from_value(value).unwrap();
        assert!(matches!(
            SeqTracker::restore_checkpoint(&bad, STALE_AFTER_NS, MAX_BUFFERED_DELTAS, 2_000),
            Err(FeedError::SequenceCheckpointCorrupt(_))
        ));
    }
    assert!(
        SeqTracker::restore_checkpoint(&saved, STALE_AFTER_NS + 1, MAX_BUFFERED_DELTAS, 2_000)
            .is_err()
    );
    assert!(
        SeqTracker::restore_checkpoint(&saved, STALE_AFTER_NS, MAX_BUFFERED_DELTAS + 1, 2_000)
            .is_err()
    );
    assert!(
        SeqTracker::restore_checkpoint(&saved, STALE_AFTER_NS, MAX_BUFFERED_DELTAS, 1_999).is_err()
    );
    assert_eq!(original.checkpoint(2_000).unwrap(), saved);
    let healthy = synced(100, 1_000).checkpoint(2_000).unwrap();
    let mut bad = serde_json::to_value(&healthy).unwrap();
    bad["healthy_intervals"] = serde_json::json!(101);
    let bad: SequenceCheckpoint = serde_json::from_value(bad).unwrap();
    assert!(
        SeqTracker::restore_checkpoint(&bad, STALE_AFTER_NS, MAX_BUFFERED_DELTAS, 2_000).is_err()
    );
}

#[test]
fn sequence_checkpoint_keeps_buffer_overflow_and_staleness_without_erasing_a_gap() {
    let mut original = SeqTracker::new(STALE_AFTER_NS, 1).unwrap();
    original.on_snapshot(Some(1), 100, 1_000).unwrap();
    original.on_delta(Some(102), 1_100).unwrap();
    assert_eq!(
        original.on_delta(Some(103), 1_200),
        Err(FeedError::BufferOverflow { capacity: 1 })
    );
    original.on_tick(7_000).unwrap();
    let saved = original.checkpoint(7_000).unwrap();
    let mut restored = SeqTracker::restore_checkpoint(&saved, STALE_AFTER_NS, 1, 7_000).unwrap();
    assert_eq!(restored.state(), original.state());
    assert_eq!(
        restored.on_snapshot(Some(2), 101, 7_001),
        original.on_snapshot(Some(2), 101, 7_001)
    );
    assert_eq!(
        restored.checkpoint(7_001).unwrap(),
        original.checkpoint(7_001).unwrap()
    );
}

/// A tracker already synchronised at `last_seq`.
fn synced(last_seq: u64, at_ns: i64) -> SeqTracker {
    let mut tracker = tracker();
    assert_eq!(
        tracker.on_snapshot(Some(1), last_seq, at_ns),
        Ok(Transition::Resynced {
            last_seq,
            replayed: 0
        })
    );
    tracker
}

/// A fresh tracker has no baseline, so deltas wait for a snapshot.
#[test]
fn a_cold_tracker_buffers_until_a_snapshot_arrives() {
    let mut tracker = tracker();
    assert_eq!(
        tracker.state(),
        SeqState::Resyncing {
            snapshot_rev: None,
            buffered: 0
        }
    );

    assert_eq!(
        tracker.on_delta(Some(101), 1_000),
        Ok(Transition::Buffered { seq: 101 })
    );
    assert_eq!(tracker.applied_seq(), None, "no baseline, nothing applied");
    assert_eq!(
        tracker.state(),
        SeqState::Resyncing {
            snapshot_rev: None,
            buffered: 1
        }
    );

    assert_eq!(
        tracker.on_snapshot(Some(7), 100, 1_100),
        Ok(Transition::Resynced {
            last_seq: 101,
            replayed: 1
        })
    );
    assert_eq!(tracker.state(), SeqState::Healthy { last_seq: 101 });
    assert_eq!(tracker.snapshot_rev(), Some(7));
}

/// Contiguous deltas advance the stream and build up the healthy run.
#[test]
fn contiguous_deltas_stay_healthy() {
    let mut tracker = synced(100, 1_000);
    assert_eq!(tracker.healthy_intervals(), 0);

    for (offset, seq) in [101_u64, 102, 103].into_iter().enumerate() {
        assert_eq!(
            tracker.on_delta(Some(seq), 1_100 + offset as i64),
            Ok(Transition::Applied { seq })
        );
    }
    assert_eq!(tracker.state(), SeqState::Healthy { last_seq: 103 });
    assert_eq!(
        tracker.healthy_intervals(),
        3,
        "the capability layer reads this for its hysteresis"
    );
    assert_eq!(tracker.buffered_len(), 0);
}

/// The whole recovery path: hole, buffering, snapshot, ordered replay, healthy.
#[test]
fn gap_then_snapshot_replays_the_buffer_back_to_healthy() {
    let mut tracker = synced(100, 1_000);
    assert_eq!(
        tracker.on_delta(Some(101), 1_100),
        Ok(Transition::Applied { seq: 101 })
    );

    assert_eq!(
        tracker.on_delta(Some(105), 1_200),
        Ok(Transition::GapOpened {
            expected: 102,
            received: 105
        })
    );
    assert_eq!(
        tracker.state(),
        SeqState::GapDetected {
            expected: 102,
            received: 105
        }
    );
    assert_eq!(tracker.healthy_intervals(), 0, "the healthy run is broken");

    // Deltas keep arriving out of order; none of them is applied.
    assert_eq!(
        tracker.on_delta(Some(106), 1_300),
        Ok(Transition::Buffered { seq: 106 })
    );
    assert_eq!(
        tracker.on_delta(Some(102), 1_400),
        Ok(Transition::Buffered { seq: 102 }),
        "even the contiguous delta waits: applying it would splice over the hole"
    );
    assert_eq!(
        tracker.applied_seq(),
        Some(101),
        "blind continue across a gap is forbidden"
    );
    assert_eq!(tracker.buffered_len(), 3);

    assert_eq!(
        tracker.on_snapshot(Some(2), 104, 1_500),
        Ok(Transition::Resynced {
            last_seq: 106,
            replayed: 2
        }),
        "102 is inside the snapshot; 105 and 106 replay in order"
    );
    assert_eq!(tracker.state(), SeqState::Healthy { last_seq: 106 });
    assert_eq!(tracker.buffered_len(), 0);
    assert_eq!(
        tracker.on_delta(Some(107), 1_600),
        Ok(Transition::Applied { seq: 107 })
    );
}

/// A snapshot that lands below the buffered run leaves the gap open.
#[test]
fn a_snapshot_that_does_not_close_the_hole_reopens_the_gap() {
    let mut tracker = synced(100, 1_000);
    tracker.on_delta(Some(101), 1_100).expect("applied");
    tracker.on_delta(Some(105), 1_200).expect("gap");
    tracker.on_delta(Some(106), 1_300).expect("buffered");

    assert_eq!(
        tracker.on_snapshot(Some(2), 102, 1_400),
        Ok(Transition::GapReopened {
            expected: 103,
            received: 105
        })
    );
    assert_eq!(
        tracker.state(),
        SeqState::GapDetected {
            expected: 103,
            received: 105
        }
    );
    assert_eq!(tracker.applied_seq(), Some(102));
    assert_eq!(tracker.buffered_len(), 2, "105 and 106 are still waiting");

    // A second, newer snapshot finally covers the hole.
    assert_eq!(
        tracker.on_snapshot(Some(3), 104, 1_500),
        Ok(Transition::Resynced {
            last_seq: 106,
            replayed: 2
        })
    );
    assert_eq!(tracker.state(), SeqState::Healthy { last_seq: 106 });
}

/// A snapshot with no revision keeps the revision already in force.
#[test]
fn an_unversioned_snapshot_does_not_launder_the_revision() {
    let mut tracker = synced(100, 1_000);
    assert_eq!(tracker.snapshot_rev(), Some(1));

    assert_eq!(
        tracker.on_snapshot(None, 110, 1_100),
        Ok(Transition::Resynced {
            last_seq: 110,
            replayed: 0
        })
    );
    assert_eq!(
        tracker.snapshot_rev(),
        Some(1),
        "an unversioned snapshot must not erase what we knew"
    );
    assert!(matches!(
        tracker.on_snapshot(Some(0), 110, 1_200),
        Err(FeedError::SnapshotRevisionBackward {
            previous: 1,
            received: 0
        })
    ));
}

/// Duplicates are dropped idempotently.
#[test]
fn duplicate_sequences_are_dropped() {
    let mut tracker = synced(100, 1_000);
    tracker.on_delta(Some(101), 1_100).expect("applied");

    assert_eq!(
        tracker.on_delta(Some(101), 1_200),
        Ok(Transition::Dropped { seq: 101 })
    );
    assert_eq!(tracker.state(), SeqState::Healthy { last_seq: 101 });

    // A duplicate of an already buffered delta is dropped too.
    tracker.on_delta(Some(105), 1_400).expect("gap");
    assert_eq!(
        tracker.on_delta(Some(105), 1_500),
        Ok(Transition::Dropped { seq: 105 })
    );
    assert_eq!(tracker.buffered_len(), 1);
}

/// IN-0022: a backward sequence is CONFLICTED, not a drop.
#[test]
fn a_backward_sequence_conflicts_the_stream() {
    let mut tracker = synced(100, 1_000);
    tracker.on_delta(Some(101), 1_100).expect("applied");
    assert_eq!(tracker.healthy_intervals(), 1);

    assert_eq!(
        tracker.on_delta(Some(42), 1_200),
        Ok(Transition::Backward {
            last: 101,
            received: 42
        })
    );
    assert_eq!(
        tracker.state(),
        SeqState::Conflicted {
            last: 101,
            received: 42,
            count: 1
        }
    );
    assert_eq!(tracker.healthy_intervals(), 0);

    // Nothing is applied and nothing is buffered while the numbering is
    // self-contradictory.
    assert_eq!(
        tracker.on_delta(Some(102), 1_300),
        Ok(Transition::Dropped { seq: 102 })
    );
    assert_eq!(
        tracker.on_delta(Some(43), 1_400),
        Ok(Transition::Backward {
            last: 101,
            received: 43
        })
    );
    assert_eq!(
        tracker.state(),
        SeqState::Conflicted {
            last: 101,
            received: 43,
            count: 2
        }
    );
    assert_eq!(tracker.applied_seq(), Some(101));
    assert_eq!(
        tracker.buffered_len(),
        0,
        "a conflicted stream buffers nothing"
    );
}

/// A reconnect where the source restarts its counter: conflicted, drained,
/// then re-anchored by a snapshot below the old sequence.
#[test]
fn a_reconnect_that_resets_the_sequence_recovers_through_a_snapshot() {
    let mut tracker = synced(500, 1_000);
    tracker.on_delta(Some(501), 1_100).expect("applied");
    tracker.on_delta(Some(505), 1_200).expect("gap");
    assert_eq!(tracker.buffered_len(), 1);

    // Reconnect: the venue starts numbering again from 1.
    assert_eq!(
        tracker.on_delta(Some(1), 1_300),
        Ok(Transition::Backward {
            last: 501,
            received: 1
        })
    );
    assert!(matches!(tracker.state(), SeqState::Conflicted { .. }));

    // The buffered 505 belongs to the numbering that was contradicted; the
    // caller takes it rather than letting it silently disappear.
    assert_eq!(tracker.drain_buffered(), vec![505]);

    // A snapshot below the old applied sequence is legal here, and only here.
    assert_eq!(
        tracker.on_snapshot(Some(2), 3, 1_400),
        Ok(Transition::Resynced {
            last_seq: 3,
            replayed: 0
        })
    );
    assert_eq!(tracker.state(), SeqState::Healthy { last_seq: 3 });
    assert_eq!(
        tracker.on_delta(Some(4), 1_500),
        Ok(Transition::Applied { seq: 4 })
    );
    assert_eq!(tracker.healthy_intervals(), 1);
}

/// A source with no sequence numbers cannot claim integrity.
#[test]
fn a_source_without_sequence_numbers_is_degraded() {
    let mut tracker = synced(100, 1_000);
    tracker.on_delta(Some(101), 1_100).expect("applied");

    assert_eq!(tracker.on_delta(None, 1_200), Ok(Transition::NoSequence));
    assert_eq!(tracker.state(), SeqState::DegradedNoSequence);
    assert_eq!(tracker.healthy_intervals(), 0);

    // Numbering resumes: nothing says what was missed while it was absent, so
    // a reconnect is not a recovery.
    assert_eq!(
        tracker.on_delta(Some(102), 1_300),
        Ok(Transition::Buffered { seq: 102 })
    );
    assert_eq!(
        tracker.state(),
        SeqState::Resyncing {
            snapshot_rev: Some(1),
            buffered: 1
        }
    );
    assert_eq!(tracker.applied_seq(), Some(101));

    assert_eq!(
        tracker.on_snapshot(Some(2), 101, 1_400),
        Ok(Transition::Resynced {
            last_seq: 102,
            replayed: 1
        })
    );
}

/// Silence past the tolerance is stale, dated when it crossed, and it does not
/// erase what is known about the sequence.
#[test]
fn silence_past_the_tolerance_is_stale() {
    let mut tracker = synced(100, 1_000);
    tracker.on_delta(Some(101), 2_000).expect("applied");

    assert_eq!(tracker.on_tick(6_000), Ok(Transition::Unchanged));
    assert_eq!(tracker.state(), SeqState::Healthy { last_seq: 101 });

    assert_eq!(
        tracker.on_tick(7_000),
        Ok(Transition::StaleDetected { since_ns: 7_000 }),
        "stale since last_event + tolerance, not since we noticed"
    );
    assert_eq!(
        tracker.state(),
        SeqState::Stale {
            since_ns: 7_000,
            underlying: Box::new(SeqState::Healthy { last_seq: 101 })
        }
    );
    assert_eq!(
        tracker.on_tick(9_000),
        Ok(Transition::Unchanged),
        "already stale; the instant it started does not move"
    );

    // The feed comes back. What was known about the sequence survived the
    // silence, so the contiguous delta applies and the healthy run restarts.
    assert_eq!(
        tracker.on_delta(Some(102), 9_500),
        Ok(Transition::Applied { seq: 102 })
    );
    assert_eq!(tracker.state(), SeqState::Healthy { last_seq: 102 });
    assert_eq!(tracker.healthy_intervals(), 1);
}

/// Going quiet with a hole open keeps the hole visible.
#[test]
fn staleness_carries_the_sequence_state_it_covers() {
    let mut tracker = synced(100, 1_000);
    tracker.on_delta(Some(105), 2_000).expect("gap");

    assert_eq!(
        tracker.on_tick(7_000),
        Ok(Transition::StaleDetected { since_ns: 7_000 })
    );
    assert_eq!(
        tracker.state(),
        SeqState::Stale {
            since_ns: 7_000,
            underlying: Box::new(SeqState::GapDetected {
                expected: 101,
                received: 105
            })
        },
        "silence must not be mistaken for a closed gap"
    );
}

/// A feed that never delivers anything still goes stale.
#[test]
fn a_feed_that_never_delivers_goes_stale_from_the_first_tick() {
    let mut tracker = tracker();
    assert_eq!(tracker.on_tick(1_000), Ok(Transition::Unchanged));
    assert_eq!(
        tracker.on_tick(6_000),
        Ok(Transition::StaleDetected { since_ns: 6_000 })
    );
    assert!(matches!(tracker.state(), SeqState::Stale { .. }));
}

/// Draining hands the buffer over; it does not close the gap.
#[test]
fn draining_the_buffer_does_not_close_the_gap() {
    let mut tracker = synced(100, 1_000);
    tracker.on_delta(Some(101), 1_100).expect("applied");
    tracker.on_delta(Some(107), 1_200).expect("gap");
    tracker.on_delta(Some(105), 1_300).expect("buffered");
    tracker.on_delta(Some(106), 1_400).expect("buffered");

    assert_eq!(
        tracker.drain_buffered(),
        vec![105, 106, 107],
        "buffered deltas come back in sequence order"
    );
    assert_eq!(tracker.buffered_len(), 0);
    assert_eq!(
        tracker.state(),
        SeqState::GapDetected {
            expected: 102,
            received: 107
        },
        "an empty buffer is not a closed gap"
    );
}

/// The buffer is bounded, and hitting the bound is reported, never absorbed.
#[test]
fn the_delta_buffer_is_bounded() {
    let mut tracker = SeqTracker::new(STALE_AFTER_NS, 2).expect("valid capacity");
    tracker
        .on_snapshot(Some(1), 100, 1_000)
        .expect("synchronised");
    tracker.on_delta(Some(105), 1_100).expect("gap");
    tracker.on_delta(Some(106), 1_200).expect("buffered");

    assert_eq!(
        tracker.on_delta(Some(107), 1_300),
        Err(FeedError::BufferOverflow { capacity: 2 }),
        "dropping a buffered delta would hide the gap it is there to close"
    );
    assert_eq!(tracker.buffered_len(), 2);
    assert_eq!(tracker.max_buffered(), 2);
}

/// Impossible inputs are refused rather than approximated.
#[test]
fn impossible_inputs_are_refused() {
    assert!(matches!(
        SeqTracker::new(0, MAX_BUFFERED_DELTAS),
        Err(FeedError::InvalidStaleAfter(0))
    ));
    assert!(matches!(
        SeqTracker::new(STALE_AFTER_NS, 0),
        Err(FeedError::InvalidBufferCapacity(0))
    ));

    let mut tracker = synced(100, 1_000);
    assert!(matches!(
        tracker.on_delta(Some(101), 999),
        Err(FeedError::ClockWentBackward { .. })
    ));
    assert!(
        matches!(
            tracker.on_snapshot(Some(1), 50, 1_100),
            Err(FeedError::StaleSnapshot {
                snapshot_last_seq: 50,
                applied_seq: 100
            })
        ),
        "outside CONFLICTED an older snapshot would roll the book back"
    );
    assert_eq!(
        tracker.state(),
        SeqState::Healthy { last_seq: 100 },
        "a refused snapshot changed nothing"
    );
}
