//! Feed sequence tracking (`plan/DAT.md`, IN-0022).
//!
//! A delta stream is only usable while it is provably contiguous. This FSM
//! keeps that proof and refuses to fake it. The verdicts are the ones IN-0022
//! names — *duplicate → idempotent drop, backward → CONFLICTED, missing →
//! GAP_DETECTED, reconnect → snapshot-then-delta, no sequence → declared*:
//!
//! * `seq == last + 1` — apply, and the stream stays [`SeqState::Healthy`];
//! * `seq > last + 1` — a hole. The delta is **not** applied; the state becomes
//!   [`SeqState::GapDetected`] and every later delta is buffered. Continuing to
//!   apply deltas across a hole is how a book silently diverges from the venue;
//! * `seq == last` — a duplicate, dropped idempotently;
//! * `seq < last` — the source contradicted its own ordering:
//!   [`SeqState::Conflicted`]. Nothing is applied and nothing is buffered from
//!   then on, because the numbering itself is no longer evidence of anything.
//!   Only a snapshot gets out;
//! * `seq == None` — the source carries no sequence at all, so integrity cannot
//!   be asserted: [`SeqState::DegradedNoSequence`], and de-duplication falls
//!   back to the content fingerprint in [`crate::dedup`];
//! * a reconnect is **not** a recovery. Health returns only through
//!   [`SeqTracker::on_snapshot`]: the snapshot supplies the baseline, buffered
//!   deltas above it are replayed in order, and only a contiguous replay gets
//!   back to `Healthy`. A hole in the replay reopens the gap;
//! * nothing heard for `stale_after_ns` — [`SeqState::Stale`], carrying the
//!   instant the silence crossed the tolerance, not the instant we noticed, and
//!   the sequence state it is covering (silence never erases a gap).
//!
//! A fresh tracker starts in [`SeqState::Resyncing`] with no snapshot revision:
//! with no baseline, the first delta has nothing to be contiguous with, so it
//! is buffered until a snapshot arrives.
//!
//! **Leaving `Conflicted`**: call [`SeqTracker::drain_buffered`] first — those
//! sequence numbers belong to the numbering that was contradicted — and then
//! `on_snapshot`. The snapshot may legally be *below* the sequence already
//! applied in this state, because a source that restarted its counter is
//! exactly what `Conflicted` means.
//!
//! [`SeqTracker::healthy_intervals`] counts the contiguous applies accumulated
//! since the stream last entered `Healthy`, so the capability layer above can
//! require a run of successes (hysteresis) before it restores `HEALTHY`.
//!
//! These states are runtime transients of one feed; they are **not** the
//! `STRATEGY.md` §9 datum-quality vocabulary. The caller maps them onto
//! `Quality` when it publishes capability state.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::advance_clock;
use crate::error::FeedError;

/// Default cap on out-of-order deltas held while a gap is open.
///
/// Reached only when a hole never closes. Dropping the oldest buffered delta
/// would hide the gap the buffer exists to close, so the tracker reports
/// [`FeedError::BufferOverflow`] and the caller tears the stream down and
/// resyncs from a snapshot.
pub const MAX_BUFFERED_DELTAS: usize = 65_536;

/// Publicly observable state of one sequenced feed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SeqState {
    /// Contiguous through `last_seq`.
    Healthy {
        /// Highest sequence applied.
        last_seq: u64,
    },
    /// A hole was observed; deltas are being buffered, not applied.
    GapDetected {
        /// Sequence that should have arrived.
        expected: u64,
        /// Sequence that did.
        received: u64,
    },
    /// The source sent a sequence below one it had already delivered. Its
    /// ordering is self-contradictory, so nothing is applied or buffered until
    /// a snapshot re-anchors the stream (IN-0022 `backward → CONFLICTED`).
    Conflicted {
        /// Highest sequence applied before the contradiction.
        last: u64,
        /// Most recent backward sequence received.
        received: u64,
        /// How many backward sequences have been seen since.
        count: u64,
    },
    /// Waiting for a snapshot to re-establish the baseline. Also the state of a
    /// tracker that has never had one.
    Resyncing {
        /// Revision of the snapshot in force, if one has been applied.
        snapshot_rev: Option<u64>,
        /// Deltas held above the baseline.
        buffered: usize,
    },
    /// The source sends no sequence numbers, so gaps are undetectable here.
    DegradedNoSequence,
    /// Nothing has been received for longer than the tolerance. The sequence
    /// state underneath is preserved: going quiet does not close a gap.
    Stale {
        /// Instant the silence crossed `stale_after_ns`.
        since_ns: i64,
        /// What the sequence state was when the silence began.
        underlying: Box<SeqState>,
    },
}

/// What one input did to the tracker.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Transition {
    /// Contiguous delta; applied.
    Applied {
        /// Sequence applied.
        seq: u64,
    },
    /// Held above the baseline because the stream is gapped or has no baseline.
    Buffered {
        /// Sequence buffered.
        seq: u64,
    },
    /// A hole opened; the delta that exposed it was buffered, not applied.
    GapOpened {
        /// Sequence that should have arrived.
        expected: u64,
        /// Sequence that did.
        received: u64,
    },
    /// Duplicate sequence, or any delta arriving while the stream is
    /// `Conflicted`; neither applied nor buffered.
    Dropped {
        /// Sequence dropped.
        seq: u64,
    },
    /// A sequence below one already applied. The stream is now `Conflicted`.
    Backward {
        /// Highest sequence applied before the contradiction.
        last: u64,
        /// Sequence that arrived.
        received: u64,
    },
    /// The delta carried no sequence number.
    NoSequence,
    /// A snapshot restored the baseline and the buffer replayed contiguously.
    Resynced {
        /// Highest sequence applied after the replay.
        last_seq: u64,
        /// Buffered deltas re-applied on top of the snapshot.
        replayed: usize,
    },
    /// A snapshot was applied but the buffer above it is still not contiguous.
    GapReopened {
        /// Sequence that should follow the replay.
        expected: u64,
        /// Lowest buffered sequence above the hole.
        received: u64,
    },
    /// The silence crossed the tolerance.
    StaleDetected {
        /// Instant the silence crossed `stale_after_ns`.
        since_ns: i64,
    },
    /// Nothing changed (a tick inside tolerance, or a repeat of a known state).
    Unchanged,
}

/// Internal phase, kept apart from staleness so that going quiet does not erase
/// what is known about the sequence. Every variant carries its own baseline, so
/// "healthy but no sequence applied" is not representable.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
enum Phase {
    /// No baseline yet.
    Init,
    /// Contiguous through `last_seq`.
    Healthy { last_seq: u64 },
    /// Hole observed above `baseline`.
    Gap {
        baseline: u64,
        expected: u64,
        received: u64,
    },
    /// The numbering contradicted itself.
    Conflicted {
        last: u64,
        received: u64,
        count: u64,
    },
    /// Snapshot in force, buffer not yet contiguous or not yet arrived.
    Resync {
        snapshot_rev: Option<u64>,
        baseline: Option<u64>,
    },
    /// Source sends no sequence numbers.
    NoSeq { baseline: Option<u64> },
}

impl Phase {
    /// Highest sequence proven applied in this phase.
    const fn baseline(self) -> Option<u64> {
        match self {
            Phase::Init => None,
            Phase::Healthy { last_seq } => Some(last_seq),
            Phase::Gap { baseline, .. } => Some(baseline),
            Phase::Conflicted { last, .. } => Some(last),
            Phase::Resync { baseline, .. } | Phase::NoSeq { baseline } => baseline,
        }
    }
}

/// Sequence integrity tracker for one feed.
#[derive(Clone, Debug)]
pub struct SeqTracker {
    stale_after_ns: i64,
    max_buffered: usize,
    phase: Phase,
    buffer: BTreeSet<u64>,
    snapshot_rev: Option<u64>,
    last_event_ns: Option<i64>,
    watch_since_ns: Option<i64>,
    stale_since_ns: Option<i64>,
    healthy_intervals: u64,
    clock: Option<i64>,
}

/// Sequence proof at a capture boundary. Deserialization does not construct
/// a tracker; [`SeqTracker::restore_checkpoint`] validates the entire state.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SequenceCheckpoint {
    schema: String,
    captured_at_ns: i64,
    stale_after_ns: i64,
    max_buffered: usize,
    phase: Phase,
    buffer: Vec<u64>,
    snapshot_rev: Option<u64>,
    last_event_ns: Option<i64>,
    watch_since_ns: Option<i64>,
    stale_since_ns: Option<i64>,
    healthy_intervals: u64,
    clock: Option<i64>,
}

impl SequenceCheckpoint {
    /// Receipt boundary used when this proof was captured.
    pub const fn captured_at_ns(&self) -> i64 {
        self.captured_at_ns
    }

    fn validate(&self) -> Result<(), FeedError> {
        let invalid = |why: &str| FeedError::SequenceCheckpointCorrupt(why.into());
        if self.schema != "feed_sequence.v1"
            || self.captured_at_ns < 0
            || self.stale_after_ns <= 0
            || self.max_buffered == 0
            || self.buffer.len() > self.max_buffered
            || self.buffer.windows(2).any(|pair| pair[0] >= pair[1])
        {
            return Err(invalid(
                "invalid schema, configuration or buffered sequence",
            ));
        }
        let stamps = [self.last_event_ns, self.watch_since_ns, self.stale_since_ns];
        if self
            .clock
            .is_some_and(|clock| clock < 0 || clock > self.captured_at_ns)
            || stamps
                .into_iter()
                .flatten()
                .any(|at| at < 0 || self.clock.is_none_or(|clock| at > clock))
            || self.clock.is_some() != self.watch_since_ns.is_some()
            || self
                .last_event_ns
                .is_some_and(|event| self.watch_since_ns.is_none_or(|watch| event < watch))
        {
            return Err(invalid("invalid clock or activity memory"));
        }
        if let Some(stale) = self.stale_since_ns {
            let deadline = self
                .last_event_ns
                .or(self.watch_since_ns)
                .and_then(|reference| reference.checked_add(self.stale_after_ns));
            if deadline != Some(stale) || self.healthy_intervals != 0 {
                return Err(invalid("stale proof differs from silence deadline"));
            }
        }
        if !matches!(self.phase, Phase::Init) && self.last_event_ns.is_none() {
            return Err(invalid("sequence phase lacks an actual activity"));
        }
        if !matches!(self.phase, Phase::Healthy { .. }) && self.healthy_intervals != 0 {
            return Err(invalid("nonhealthy phase has a clean run"));
        }
        match self.phase {
            Phase::Init
                if self.snapshot_rev.is_some()
                    || self.last_event_ns.is_some()
                    || !self.buffer.is_empty() =>
            {
                Err(invalid("initial phase has sequence proof"))
            }
            Phase::Healthy { last_seq }
                if !self.buffer.is_empty() || self.healthy_intervals > last_seq =>
            {
                Err(invalid(
                    "healthy phase has buffered deltas or impossible clean count",
                ))
            }
            Phase::Gap {
                baseline,
                expected,
                received,
            } if baseline.checked_add(1) != Some(expected)
                || received <= expected
                || self.buffer.iter().any(|seq| *seq <= baseline) =>
            {
                Err(invalid("invalid gap proof"))
            }
            Phase::Conflicted {
                last,
                received,
                count,
            } if received >= last || count == 0 => Err(invalid("invalid backward-sequence proof")),
            Phase::Resync { snapshot_rev, .. } if snapshot_rev != self.snapshot_rev => {
                Err(invalid("resync revision differs from snapshot proof"))
            }
            // NoSeq retains its baseline and buffer: absence of numbering
            // cannot erase the gap that preceded it.
            _ => Ok(()),
        }
    }
}

impl SeqTracker {
    /// Captures without treating capture time as feed activity.
    pub fn checkpoint(&self, captured_at_ns: i64) -> Result<SequenceCheckpoint, FeedError> {
        let saved = SequenceCheckpoint {
            schema: "feed_sequence.v1".into(),
            captured_at_ns,
            stale_after_ns: self.stale_after_ns,
            max_buffered: self.max_buffered,
            phase: self.phase,
            buffer: self.buffer.iter().copied().collect(),
            snapshot_rev: self.snapshot_rev,
            last_event_ns: self.last_event_ns,
            watch_since_ns: self.watch_since_ns,
            stale_since_ns: self.stale_since_ns,
            healthy_intervals: self.healthy_intervals,
            clock: self.clock,
        };
        saved.validate()?;
        Ok(saved)
    }

    /// Builds a tracker only under the caller's active configuration. The next
    /// real event/tick judges silence; restoring is not a successful delta.
    pub fn restore_checkpoint(
        saved: &SequenceCheckpoint,
        stale_after_ns: i64,
        max_buffered: usize,
        now_ns: i64,
    ) -> Result<Self, FeedError> {
        let mut restored = Self::new(stale_after_ns, max_buffered)?;
        saved.validate()?;
        if saved.stale_after_ns != stale_after_ns
            || saved.max_buffered != max_buffered
            || now_ns < saved.captured_at_ns
        {
            return Err(FeedError::SequenceCheckpointCorrupt(
                "configuration or capture boundary differs".into(),
            ));
        }
        restored.phase = saved.phase;
        restored.buffer = saved.buffer.iter().copied().collect();
        restored.snapshot_rev = saved.snapshot_rev;
        restored.last_event_ns = saved.last_event_ns;
        restored.watch_since_ns = saved.watch_since_ns;
        restored.stale_since_ns = saved.stale_since_ns;
        restored.healthy_intervals = saved.healthy_intervals;
        restored.clock = saved.clock;
        Ok(restored)
    }
    /// Builds a tracker that calls the feed stale after `stale_after_ns` of
    /// silence and holds at most `max_buffered` out-of-order deltas
    /// ([`MAX_BUFFERED_DELTAS`] is the usual value).
    ///
    /// A zero or negative tolerance would make every feed stale at once, and a
    /// zero buffer could not hold the delta that exposes a gap; both are
    /// refused.
    pub fn new(stale_after_ns: i64, max_buffered: usize) -> Result<SeqTracker, FeedError> {
        if stale_after_ns <= 0 {
            return Err(FeedError::InvalidStaleAfter(stale_after_ns));
        }
        if max_buffered == 0 {
            return Err(FeedError::InvalidBufferCapacity(max_buffered));
        }
        Ok(SeqTracker {
            stale_after_ns,
            max_buffered,
            phase: Phase::Init,
            buffer: BTreeSet::new(),
            snapshot_rev: None,
            last_event_ns: None,
            watch_since_ns: None,
            stale_since_ns: None,
            healthy_intervals: 0,
            clock: None,
        })
    }

    /// Silence tolerance in nanoseconds.
    pub const fn stale_after_ns(&self) -> i64 {
        self.stale_after_ns
    }

    /// Cap on out-of-order deltas held while a gap is open.
    pub const fn max_buffered(&self) -> usize {
        self.max_buffered
    }

    /// Latest real tracker event/tick, used to validate a containing checkpoint.
    pub const fn clock_ns(&self) -> Option<i64> {
        self.clock
    }

    /// Current state. Staleness overlays the sequence phase and carries it, so
    /// a gap is still visible while the feed is quiet.
    pub fn state(&self) -> SeqState {
        let underlying = self.phase_state();
        match self.stale_since_ns {
            Some(since_ns) => SeqState::Stale {
                since_ns,
                underlying: Box::new(underlying),
            },
            None => underlying,
        }
    }

    /// Highest sequence applied, if a baseline exists.
    pub const fn applied_seq(&self) -> Option<u64> {
        self.phase.baseline()
    }

    /// Revision of the snapshot currently in force.
    pub const fn snapshot_rev(&self) -> Option<u64> {
        self.snapshot_rev
    }

    /// Deltas held above the baseline.
    pub fn buffered_len(&self) -> usize {
        self.buffer.len()
    }

    /// Contiguous applies accumulated since the stream last entered `Healthy`.
    ///
    /// Reset to `0` on entry to `Healthy` and on every departure from it, so a
    /// capability layer that wants "three clean intervals before I call this
    /// HEALTHY again" can read this directly.
    pub const fn healthy_intervals(&self) -> u64 {
        self.healthy_intervals
    }

    /// Feeds one delta.
    ///
    /// `seq` is `None` for sources that do not number their messages.
    pub fn on_delta(&mut self, seq: Option<u64>, now_ns: i64) -> Result<Transition, FeedError> {
        advance_clock(&mut self.clock, now_ns)?;
        self.mark_activity(now_ns);

        let Some(seq) = seq else {
            self.leave_healthy();
            self.phase = Phase::NoSeq {
                baseline: self.phase.baseline(),
            };
            return Ok(Transition::NoSequence);
        };

        match self.phase {
            // A contradicted numbering is not evidence any more. Nothing is
            // applied and nothing is buffered until a snapshot re-anchors it.
            Phase::Conflicted {
                last,
                received: _,
                count,
            } => {
                if seq < last {
                    self.phase = Phase::Conflicted {
                        last,
                        received: seq,
                        count: count.saturating_add(1),
                    };
                    return Ok(Transition::Backward {
                        last,
                        received: seq,
                    });
                }
                return Ok(Transition::Dropped { seq });
            }
            // Numbering resumed after a stretch without it. Nothing says what
            // was missed meanwhile, so a snapshot is required.
            Phase::NoSeq { baseline } => {
                self.phase = Phase::Resync {
                    snapshot_rev: self.snapshot_rev,
                    baseline,
                };
                return self.buffer_delta(seq);
            }
            Phase::Init => {
                self.phase = Phase::Resync {
                    snapshot_rev: self.snapshot_rev,
                    baseline: None,
                };
                return self.buffer_delta(seq);
            }
            Phase::Healthy { .. } | Phase::Gap { .. } | Phase::Resync { .. } => {}
        }

        let Some(last) = self.phase.baseline() else {
            // Resyncing with no baseline: a delta cannot be proven contiguous
            // with anything, so it waits for a snapshot.
            return self.buffer_delta(seq);
        };
        if seq < last {
            self.leave_healthy();
            self.phase = Phase::Conflicted {
                last,
                received: seq,
                count: 1,
            };
            return Ok(Transition::Backward {
                last,
                received: seq,
            });
        }
        if seq == last {
            return Ok(Transition::Dropped { seq });
        }

        let expected = last
            .checked_add(1)
            .ok_or(FeedError::Overflow("sequence successor"))?;
        match self.phase {
            Phase::Healthy { .. } if seq == expected => {
                self.phase = Phase::Healthy { last_seq: seq };
                self.healthy_intervals = self.healthy_intervals.saturating_add(1);
                Ok(Transition::Applied { seq })
            }
            Phase::Healthy { .. } => {
                self.leave_healthy();
                self.phase = Phase::Gap {
                    baseline: last,
                    expected,
                    received: seq,
                };
                self.buffer_delta(seq)?;
                Ok(Transition::GapOpened {
                    expected,
                    received: seq,
                })
            }
            // Gap open or resyncing: everything above the baseline waits,
            // including the delta that would have been contiguous. Applying it
            // would splice across the hole.
            _ => self.buffer_delta(seq),
        }
    }

    /// Feeds a snapshot: the baseline the buffered deltas are replayed onto.
    ///
    /// `snapshot_rev` of `None` means the source does not version its
    /// snapshots; it never clears a revision already recorded.
    ///
    /// Returns [`Transition::Resynced`] when the replay was contiguous and the
    /// stream is healthy again, or [`Transition::GapReopened`] when the buffer
    /// still has a hole above the snapshot.
    pub fn on_snapshot(
        &mut self,
        snapshot_rev: Option<u64>,
        last_seq_in_snapshot: u64,
        now_ns: i64,
    ) -> Result<Transition, FeedError> {
        // Validate before anything moves, so a refused snapshot changes nothing.
        if let (Some(previous), Some(received)) = (self.snapshot_rev, snapshot_rev)
            && received < previous
        {
            return Err(FeedError::SnapshotRevisionBackward { previous, received });
        }
        let conflicted = matches!(self.phase, Phase::Conflicted { .. });
        if !conflicted
            && let Some(applied) = self.phase.baseline()
            && last_seq_in_snapshot < applied
        {
            // Outside `Conflicted` this would roll the book backwards. Inside
            // it, a restarted counter is the very thing being recovered from.
            return Err(FeedError::StaleSnapshot {
                snapshot_last_seq: last_seq_in_snapshot,
                applied_seq: applied,
            });
        }
        advance_clock(&mut self.clock, now_ns)?;
        self.mark_activity(now_ns);
        self.leave_healthy();

        if let Some(rev) = snapshot_rev {
            self.snapshot_rev = Some(rev);
        }
        self.phase = Phase::Resync {
            snapshot_rev: self.snapshot_rev,
            baseline: Some(last_seq_in_snapshot),
        };

        // Everything at or below the snapshot is already inside it.
        self.buffer.retain(|seq| *seq > last_seq_in_snapshot);

        let mut cursor = last_seq_in_snapshot;
        let mut replayed = 0_usize;
        loop {
            let next = cursor
                .checked_add(1)
                .ok_or(FeedError::Overflow("sequence replay cursor"))?;
            if !self.buffer.remove(&next) {
                break;
            }
            cursor = next;
            replayed += 1;
        }

        match self.buffer.iter().next().copied() {
            None => {
                self.phase = Phase::Healthy { last_seq: cursor };
                self.healthy_intervals = 0;
                Ok(Transition::Resynced {
                    last_seq: cursor,
                    replayed,
                })
            }
            Some(next) => {
                let expected = cursor
                    .checked_add(1)
                    .ok_or(FeedError::Overflow("sequence replay cursor"))?;
                self.phase = Phase::Gap {
                    baseline: cursor,
                    expected,
                    received: next,
                };
                Ok(Transition::GapReopened {
                    expected,
                    received: next,
                })
            }
        }
    }

    /// Advances the clock without an event, to judge staleness.
    ///
    /// Staleness is measured from the last event, or — before any event — from
    /// the first instant the tracker was ticked, so a feed that never delivers
    /// anything still goes stale.
    pub fn on_tick(&mut self, now_ns: i64) -> Result<Transition, FeedError> {
        advance_clock(&mut self.clock, now_ns)?;
        if self.watch_since_ns.is_none() {
            self.watch_since_ns = Some(now_ns);
        }

        let Some(reference_ns) = self.last_event_ns.or(self.watch_since_ns) else {
            return Ok(Transition::Unchanged);
        };
        let since_ns = reference_ns
            .checked_add(self.stale_after_ns)
            .ok_or(FeedError::Overflow("sequence stale deadline"))?;
        if now_ns < since_ns {
            return Ok(Transition::Unchanged);
        }
        if self.stale_since_ns == Some(since_ns) {
            return Ok(Transition::Unchanged);
        }
        self.leave_healthy();
        self.stale_since_ns = Some(since_ns);
        Ok(Transition::StaleDetected { since_ns })
    }

    /// Hands the buffered sequences to the caller, ascending, and empties the
    /// buffer. The gap itself is not closed by draining: only a snapshot does
    /// that. This is also the documented first step out of `Conflicted`, where
    /// the buffered numbers belong to a numbering that has been contradicted.
    pub fn drain_buffered(&mut self) -> Vec<u64> {
        std::mem::take(&mut self.buffer).into_iter().collect()
    }

    /// Sequence state without the staleness overlay.
    fn phase_state(&self) -> SeqState {
        match self.phase {
            Phase::Init | Phase::Resync { .. } => SeqState::Resyncing {
                snapshot_rev: self.snapshot_rev,
                buffered: self.buffer.len(),
            },
            Phase::Healthy { last_seq } => SeqState::Healthy { last_seq },
            Phase::Gap {
                expected, received, ..
            } => SeqState::GapDetected { expected, received },
            Phase::Conflicted {
                last,
                received,
                count,
            } => SeqState::Conflicted {
                last,
                received,
                count,
            },
            Phase::NoSeq { .. } => SeqState::DegradedNoSequence,
        }
    }

    /// Records that something was heard, clearing any staleness.
    fn mark_activity(&mut self, now_ns: i64) {
        if self.watch_since_ns.is_none() {
            self.watch_since_ns = Some(now_ns);
        }
        self.last_event_ns = Some(now_ns);
        self.stale_since_ns = None;
    }

    /// Ends the current healthy run, if there is one.
    fn leave_healthy(&mut self) {
        if matches!(self.phase, Phase::Healthy { .. }) {
            self.healthy_intervals = 0;
        }
    }

    /// Buffers a delta above the baseline.
    fn buffer_delta(&mut self, seq: u64) -> Result<Transition, FeedError> {
        if self.buffer.contains(&seq) {
            return Ok(Transition::Dropped { seq });
        }
        if self.buffer.len() >= self.max_buffered {
            return Err(FeedError::BufferOverflow {
                capacity: self.max_buffered,
            });
        }
        self.buffer.insert(seq);
        Ok(Transition::Buffered { seq })
    }
}
