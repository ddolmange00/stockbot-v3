//! `features.v1` first-receipt merge — the port of `jobs/ingest_market_context.py` `merge_rows`.
//!
//! Key = `(instrument_id, ts_ns, feature_id, feature_version)`. The committed rows stay as they are
//! (of a key the committed generation holds twice, the **last** read is the one compared). An
//! incoming row with a new key is added; one whose value columns (`value_kind`, `value`, `value_raw`,
//! `value_scale`, `quality`) all equal the known row's is a re-observation; any other is a conflict
//! line and is not written — committed rows are never rewritten (the lake binding refuses that too).
//! The snapshot is sorted by `(feature_id, ts_ns)`, stable.

use std::collections::HashMap;

use crate::bars_ingest::pyrepr::float_repr;

/// The columns the merge reads from one row.
#[derive(Clone, Debug, PartialEq)]
pub struct FeatureRow {
    /// `instrument_id`.
    pub instrument_id: String,
    /// `ts_ns`.
    pub ts_ns: i64,
    /// `feature_id`.
    pub feature_id: String,
    /// `feature_version`.
    pub feature_version: String,
    /// `value_kind`.
    pub value_kind: String,
    /// `value` (float kinds).
    pub value: Option<f64>,
    /// `value_raw` (fixed kinds).
    pub value_raw: Option<i64>,
    /// `value_scale`.
    pub value_scale: Option<i64>,
    /// `quality`.
    pub quality: String,
}

impl FeatureRow {
    fn same_value(&self, other: &FeatureRow) -> bool {
        // `None == None`, `nan != nan` — Python's `==` on the column values.
        let value = match (self.value, other.value) {
            (None, None) => true,
            (Some(a), Some(b)) => a == b,
            _ => false,
        };
        self.value_kind == other.value_kind
            && value
            && self.value_raw == other.value_raw
            && self.value_scale == other.value_scale
            && self.quality == other.quality
    }

    /// `_value_text`: `repr(value)`, else `"<raw>e-<scale>"`, else the quality.
    pub fn value_text(&self) -> String {
        if let Some(value) = self.value {
            return float_repr(value);
        }
        if let Some(raw) = self.value_raw {
            let scale = self
                .value_scale
                .map_or_else(|| "None".to_string(), |s| s.to_string());
            return format!("{raw}e-{scale}");
        }
        self.quality.clone()
    }
}

/// Where a snapshot row comes from (the caller's own row object, not a copy).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FeatureSlot {
    /// `existing[i]`.
    Existing(usize),
    /// `incoming[i]`.
    Incoming(usize),
}

/// The merge outcome.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FeaturesMerged {
    /// The whole snapshot, sorted.
    pub rows: Vec<FeatureSlot>,
    /// Indices of the incoming rows added, in arrival order.
    pub added: Vec<usize>,
    /// Re-observations dropped.
    pub reobserved: usize,
    /// `"<feature_id> @ <ts_ns>: 첫 수신 <old> 유지 — 새 값 <new> 은 쓰지 않음"`, in arrival order.
    pub conflicts: Vec<String>,
}

/// `merge_rows(existing, incoming)`.
pub fn merge_features(existing: &[FeatureRow], incoming: &[FeatureRow]) -> FeaturesMerged {
    let key = |r: &FeatureRow| {
        (
            r.instrument_id.clone(),
            r.ts_ns,
            r.feature_id.clone(),
            r.feature_version.clone(),
        )
    };
    let mut known: HashMap<(String, i64, String, String), FeatureSlot> = HashMap::new();
    for (i, row) in existing.iter().enumerate() {
        known.insert(key(row), FeatureSlot::Existing(i));
    }
    let mut out = FeaturesMerged {
        rows: (0..existing.len()).map(FeatureSlot::Existing).collect(),
        ..FeaturesMerged::default()
    };
    let row_of = |slot: FeatureSlot| match slot {
        FeatureSlot::Existing(i) => &existing[i],
        FeatureSlot::Incoming(i) => &incoming[i],
    };
    for (i, row) in incoming.iter().enumerate() {
        let k = key(row);
        match known.get(&k).copied() {
            None => {
                out.rows.push(FeatureSlot::Incoming(i));
                out.added.push(i);
                known.insert(k, FeatureSlot::Incoming(i));
            }
            Some(first) if row_of(first).same_value(row) => out.reobserved += 1,
            Some(first) => out.conflicts.push(format!(
                "{} @ {}: 첫 수신 {} 유지 — 새 값 {} 은 쓰지 않음",
                row.feature_id,
                row.ts_ns,
                row_of(first).value_text(),
                row.value_text()
            )),
        }
    }
    out.rows.sort_by(|a, b| {
        let (x, y) = (row_of(*a), row_of(*b));
        (x.feature_id.as_str(), x.ts_ns).cmp(&(y.feature_id.as_str(), y.ts_ns))
    });
    out
}
