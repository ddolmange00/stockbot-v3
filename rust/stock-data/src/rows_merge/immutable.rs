//! Immutable-event merge — the port of `jobs/ingest_events.py` `merge_rows` (SEC events).
//!
//! Key = `(source_id, source_event_id, event_kind)`. A replayed key must carry the same content in
//! every column it names except `ingested_at_ns` (Python `!=` per column) — the first receipt stays;
//! a different content is refused (`RuntimeError("immutable SEC event identity has conflicting
//! content")`). A new key is added. Of a key the committed generation holds twice, the **last** read
//! is the one compared. The snapshot is sorted by `(available_at_ns, key)`, stable.

use std::cmp::Ordering;
use std::collections::HashMap;

use super::MergeError;
use super::scalar::Scalar;

/// The column the comparison skips (the receipt instant of a replay differs by nature).
pub const IGNORED: &str = "ingested_at_ns";

/// One row: its key, every column it names (in the row's own order), and the sort instant.
#[derive(Clone, Debug, PartialEq)]
pub struct ImmutableRow {
    /// `(source_id, source_event_id, event_kind)`.
    pub key: (String, String, String),
    /// `row.items()`.
    pub items: Vec<(String, Scalar)>,
    /// `available_at_ns`.
    pub available_at_ns: Scalar,
}

/// Where a snapshot row comes from (the caller's own row object).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImmutableSlot {
    /// `existing[i]`.
    Existing(usize),
    /// `incoming[i]`.
    Incoming(usize),
}

/// The merge outcome.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ImmutableMerged {
    /// The whole snapshot, sorted.
    pub rows: Vec<ImmutableSlot>,
    /// Rows added.
    pub added: usize,
}

/// `merge_rows(existing, incoming)` of the SEC events job.
///
/// # Errors
///
/// A replay with different content ([`MergeError::Runtime`]), a replayed column the committed row
/// lacks ([`MergeError::MissingColumn`]), an `available_at_ns` Python could not have sorted
/// ([`MergeError::Type`]).
pub fn merge_immutable(
    existing: &[ImmutableRow],
    incoming: &[ImmutableRow],
) -> Result<ImmutableMerged, MergeError> {
    let mut known: HashMap<&(String, String, String), ImmutableSlot> = HashMap::new();
    for (i, row) in existing.iter().enumerate() {
        known.insert(&row.key, ImmutableSlot::Existing(i));
    }
    let row_of = |slot: ImmutableSlot| match slot {
        ImmutableSlot::Existing(i) => &existing[i],
        ImmutableSlot::Incoming(i) => &incoming[i],
    };
    let mut out = ImmutableMerged {
        rows: (0..existing.len()).map(ImmutableSlot::Existing).collect(),
        added: 0,
    };
    for (i, row) in incoming.iter().enumerate() {
        if let Some(previous) = known.get(&row.key).copied() {
            let previous = row_of(previous);
            for (name, value) in &row.items {
                if name == IGNORED {
                    continue;
                }
                let held = previous
                    .items
                    .iter()
                    .find(|(n, _)| n == name)
                    .map(|(_, v)| v)
                    .ok_or_else(|| MergeError::MissingColumn(name.clone()))?;
                if held != value {
                    return Err(MergeError::Runtime(
                        "immutable SEC event identity has conflicting content".to_string(),
                    ));
                }
            }
            continue;
        }
        out.rows.push(ImmutableSlot::Incoming(i));
        known.insert(&row.key, ImmutableSlot::Incoming(i));
        out.added += 1;
    }
    let mut failed = false;
    out.rows.sort_by(|a, b| {
        let (x, y) = (row_of(*a), row_of(*b));
        match x.available_at_ns.py_cmp(&y.available_at_ns) {
            Some(Ordering::Equal) => x.key.cmp(&y.key),
            Some(order) => order,
            None => {
                failed = true;
                Ordering::Equal
            }
        }
    });
    if failed {
        return Err(MergeError::Type(
            "'<' not supported between the rows' available_at_ns".to_string(),
        ));
    }
    Ok(out)
}
