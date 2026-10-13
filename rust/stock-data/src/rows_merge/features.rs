//! `features.v1` first-receipt merge — the port of `jobs/ingest_market_context.py` `merge_rows`.
//!
//! Key = `(instrument_id, ts_ns, feature_id, feature_version)`. The committed rows stay as they are
//! (of a key the committed generation holds twice, the **last** read is the one compared). An
//! incoming row with a new key is added; one whose value columns (`value_kind`, `value`, `value_raw`,
//! `value_scale`, `quality`) all equal the known row's is a re-observation; any other is a conflict
//! line and is not written — committed rows are never rewritten (the lake binding refuses that too).
//! The snapshot is sorted by `(feature_id, ts_ns)`, stable.
//!
//! The rule reads rows through [`FeatureLike`]: the callers' own rows ([`FeatureRow`], built from
//! Python dicts) or the rows of a committed generation borrowed from its Arrow arrays
//! (`stock_domain::feature_rows::FeatureRow`), so a 1M-row partition merges without an owned copy
//! (lead 46 2026-10-13 memory inventory #3).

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
    /// `_value_text`: `repr(value)`, else `"<raw>e-<scale>"`, else the quality.
    pub fn value_text(&self) -> String {
        value_text(self)
    }
}

/// The columns [`merge_features`] reads, from any row shape.
pub trait FeatureLike {
    /// `instrument_id`.
    fn instrument_id(&self) -> &str;
    /// `ts_ns`.
    fn ts_ns(&self) -> i64;
    /// `feature_id`.
    fn feature_id(&self) -> &str;
    /// `feature_version`.
    fn feature_version(&self) -> &str;
    /// `value_kind`.
    fn value_kind(&self) -> &str;
    /// `value`.
    fn value(&self) -> Option<f64>;
    /// `value_raw`.
    fn value_raw(&self) -> Option<i64>;
    /// `value_scale`.
    fn value_scale(&self) -> Option<i64>;
    /// `quality`.
    fn quality(&self) -> &str;
}

impl FeatureLike for FeatureRow {
    fn instrument_id(&self) -> &str {
        &self.instrument_id
    }
    fn ts_ns(&self) -> i64 {
        self.ts_ns
    }
    fn feature_id(&self) -> &str {
        &self.feature_id
    }
    fn feature_version(&self) -> &str {
        &self.feature_version
    }
    fn value_kind(&self) -> &str {
        &self.value_kind
    }
    fn value(&self) -> Option<f64> {
        self.value
    }
    fn value_raw(&self) -> Option<i64> {
        self.value_raw
    }
    fn value_scale(&self) -> Option<i64> {
        self.value_scale
    }
    fn quality(&self) -> &str {
        &self.quality
    }
}

impl FeatureLike for stock_domain::feature_rows::FeatureRow<'_> {
    fn instrument_id(&self) -> &str {
        self.instrument_id
    }
    fn ts_ns(&self) -> i64 {
        self.ts_ns
    }
    fn feature_id(&self) -> &str {
        self.feature_id
    }
    fn feature_version(&self) -> &str {
        self.feature_version
    }
    fn value_kind(&self) -> &str {
        self.value_kind
    }
    fn value(&self) -> Option<f64> {
        self.value
    }
    fn value_raw(&self) -> Option<i64> {
        self.value_raw
    }
    fn value_scale(&self) -> Option<i64> {
        self.value_scale.map(i64::from)
    }
    fn quality(&self) -> &str {
        self.quality
    }
}

/// Python's `==` on the value columns: `None == None`, `nan != nan`.
fn same_value(a: &impl FeatureLike, b: &impl FeatureLike) -> bool {
    let value = match (a.value(), b.value()) {
        (None, None) => true,
        (Some(x), Some(y)) => x == y,
        _ => false,
    };
    a.value_kind() == b.value_kind()
        && value
        && a.value_raw() == b.value_raw()
        && a.value_scale() == b.value_scale()
        && a.quality() == b.quality()
}

/// `_value_text`: `repr(value)`, else `"<raw>e-<scale>"`, else the quality.
pub fn value_text(row: &impl FeatureLike) -> String {
    if let Some(value) = row.value() {
        return float_repr(value);
    }
    if let Some(raw) = row.value_raw() {
        let scale = row
            .value_scale()
            .map_or_else(|| "None".to_string(), |s| s.to_string());
        return format!("{raw}e-{scale}");
    }
    row.quality().to_string()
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
pub fn merge_features<T: FeatureLike>(existing: &[T], incoming: &[T]) -> FeaturesMerged {
    fn key<T: FeatureLike>(r: &T) -> (&str, i64, &str, &str) {
        (
            r.instrument_id(),
            r.ts_ns(),
            r.feature_id(),
            r.feature_version(),
        )
    }
    let mut known: HashMap<(&str, i64, &str, &str), FeatureSlot> =
        HashMap::with_capacity(existing.len() + incoming.len());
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
            Some(first) if same_value(row_of(first), row) => out.reobserved += 1,
            Some(first) => out.conflicts.push(format!(
                "{} @ {}: 첫 수신 {} 유지 — 새 값 {} 은 쓰지 않음",
                row.feature_id(),
                row.ts_ns(),
                value_text(row_of(first)),
                value_text(row)
            )),
        }
    }
    out.rows.sort_by(|a, b| {
        let (x, y) = (row_of(*a), row_of(*b));
        (x.feature_id(), x.ts_ns()).cmp(&(y.feature_id(), y.ts_ns()))
    });
    out
}
