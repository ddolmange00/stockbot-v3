//! `events.v1` merge — the port of `python/stockbot_io/normalize/events.py` `merge_events`.
//!
//! Per source identity `(source_id, source_event_id, event_kind)` the committed generation's latest
//! revision is the reference (the highest `revision`; of equal revisions the first read):
//!
//! 1. no committed row → the incoming row as it is;
//! 2. the same `payload_sha256` → a re-observation, nothing written;
//! 3. the regress policy says the new payload is less complete → held, a line in `held`;
//! 4. otherwise the next revision: the incoming row with `revision = latest + 1`,
//!    `supersedes = latest.event_id`, `event_id = <source>:<id>:<kind>:<revision>`.
//!
//! A row added in this batch is the latest for the rows after it. Committed rows are never changed.
//! The snapshot is sorted by `(available_date or "", available_at_ns or 0, identity, revision)`,
//! stable — equal keys keep the committed-then-incoming order.

use std::collections::HashMap;

/// `dart_major_reports.PRESENT` — the detail status a DART row has when its details were fetched.
pub const DETAIL_PRESENT: &str = "PRESENT";

/// The columns the merge reads from one row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EventRow {
    /// `source_id`.
    pub source_id: String,
    /// `source_event_id`.
    pub source_event_id: String,
    /// `event_kind`.
    pub event_kind: String,
    /// `revision`.
    pub revision: i64,
    /// `payload_sha256`.
    pub payload_sha256: String,
    /// `event_id`.
    pub event_id: String,
    /// `available_date` (`None` = an exact instant row).
    pub available_date: Option<String>,
    /// `available_at_ns` (`None` = a date-only row).
    pub available_at_ns: Option<i64>,
    /// `payload_json`'s `detail_status` when it is a string — read only for [`Regress::DartDetailStatus`].
    pub detail_status: Option<String>,
}

/// When a changed payload is **not** a correction.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Regress {
    /// Every changed payload is the next revision.
    Never,
    /// `dart_major_reports.regresses`: the committed row had its details (`PRESENT`) and the new one
    /// does not — a temporary gap (or a superseded filing), kept as it was.
    DartDetailStatus,
}

/// Where a snapshot row comes from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EventSlot {
    /// `existing[i]` (copied).
    Existing(usize),
    /// `incoming[i]` (copied) — a new identity.
    Incoming(usize),
    /// `incoming[i]` with the three revision columns replaced.
    Revised {
        /// Index into the incoming rows.
        incoming: usize,
        /// The new `revision`.
        revision: i64,
        /// `supersedes` = the previous latest's `event_id`.
        supersedes: String,
        /// The new `event_id`.
        event_id: String,
    },
}

/// The merge outcome.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EventsMerged {
    /// The whole snapshot, sorted.
    pub rows: Vec<EventSlot>,
    /// The rows this batch added, in arrival order (the same slots as in `rows`).
    pub added: Vec<EventSlot>,
    /// Re-observations dropped.
    pub reobserved: usize,
    /// `event_id`s of the new revisions, in arrival order.
    pub revised: Vec<String>,
    /// `"<event_id>: 새 응답이 덜 온전하다 — 커밋된 판본 유지"` per held row.
    pub held: Vec<String>,
}

/// `event_id_of`.
pub fn event_id_of(
    source_id: &str,
    source_event_id: &str,
    event_kind: &str,
    revision: i64,
) -> String {
    format!("{source_id}:{source_event_id}:{event_kind}:{revision}")
}

struct Latest {
    revision: i64,
    payload_sha256: String,
    event_id: String,
    detail_status: Option<String>,
}

fn regresses(policy: Regress, previous: &Latest, incoming: &EventRow) -> bool {
    match policy {
        Regress::Never => false,
        Regress::DartDetailStatus => {
            previous.detail_status.as_deref() == Some(DETAIL_PRESENT)
                && incoming.detail_status.as_deref() != Some(DETAIL_PRESENT)
        }
    }
}

/// `merge_events(existing, incoming, regresses=…)`.
pub fn merge_events(existing: &[EventRow], incoming: &[EventRow], policy: Regress) -> EventsMerged {
    let mut latest: HashMap<(&str, &str, &str), Latest> = HashMap::new();
    for row in existing {
        let key = (
            row.source_id.as_str(),
            row.source_event_id.as_str(),
            row.event_kind.as_str(),
        );
        if latest
            .get(&key)
            .is_none_or(|held| row.revision > held.revision)
        {
            latest.insert(
                key,
                Latest {
                    revision: row.revision,
                    payload_sha256: row.payload_sha256.clone(),
                    event_id: row.event_id.clone(),
                    detail_status: row.detail_status.clone(),
                },
            );
        }
    }
    let mut out = EventsMerged {
        rows: (0..existing.len()).map(EventSlot::Existing).collect(),
        ..EventsMerged::default()
    };
    for (i, row) in incoming.iter().enumerate() {
        let key = (
            row.source_id.as_str(),
            row.source_event_id.as_str(),
            row.event_kind.as_str(),
        );
        let slot = match latest.get(&key) {
            None => EventSlot::Incoming(i),
            Some(previous) if previous.payload_sha256 == row.payload_sha256 => {
                out.reobserved += 1;
                continue;
            }
            Some(previous) if regresses(policy, previous, row) => {
                out.held.push(format!(
                    "{}: 새 응답이 덜 온전하다 — 커밋된 판본 유지",
                    previous.event_id
                ));
                continue;
            }
            Some(previous) => {
                let revision = previous.revision + 1;
                let event_id = event_id_of(key.0, key.1, key.2, revision);
                out.revised.push(event_id.clone());
                EventSlot::Revised {
                    incoming: i,
                    revision,
                    supersedes: previous.event_id.clone(),
                    event_id,
                }
            }
        };
        let (revision, event_id) = match &slot {
            EventSlot::Revised {
                revision, event_id, ..
            } => (*revision, event_id.clone()),
            _ => (row.revision, row.event_id.clone()),
        };
        latest.insert(
            key,
            Latest {
                revision,
                payload_sha256: row.payload_sha256.clone(),
                event_id,
                detail_status: row.detail_status.clone(),
            },
        );
        out.rows.push(slot.clone());
        out.added.push(slot);
    }
    let sort_key = |slot: &EventSlot| {
        let (row, revision) = match slot {
            EventSlot::Existing(i) => (&existing[*i], existing[*i].revision),
            EventSlot::Incoming(i) => (&incoming[*i], incoming[*i].revision),
            EventSlot::Revised {
                incoming: i,
                revision,
                ..
            } => (&incoming[*i], *revision),
        };
        (
            row.available_date.clone().unwrap_or_default(),
            row.available_at_ns.unwrap_or(0),
            row.source_id.clone(),
            row.source_event_id.clone(),
            row.event_kind.clone(),
            revision,
        )
    };
    out.rows.sort_by_cached_key(sort_key);
    out
}
