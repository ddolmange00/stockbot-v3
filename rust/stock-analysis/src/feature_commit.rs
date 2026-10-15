//! A Rust writer of `features.v1` (`lake/features/features`, `plan/DAT.md` DAT-22/24):
//! owned rows in, one commit per partition out, merged onto the committed generation
//! exactly as the Python collectors merge (`stockbot_io.jobs._open_commit.merge_feature_rows`):
//!
//! * a key already committed keeps its first receipt — an identical resend is a
//!   re-observation, a different value is a conflict that is counted and not written
//!   (`features.v1` cannot restate an instant);
//! * the next generation holds every committed row unchanged
//!   ([`stock_domain::feature_rows::validate_features_append`] runs before the commit);
//! * nothing new → no commit.
//!
//! The row rules themselves ([`stock_domain::feature_rows`]) run in
//! [`stock_domain::feature_rows::features_batch`] and again at the lake's commit boundary.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use arrow::array::RecordBatch;
use stock_domain::feature_rows::{
    FeatureRow, feature_rows, features_batch, validate_features_append,
};
use stock_domain::lake::{FEATURES_DATASET, utc_month_label};
use stock_lake::commit::{CommitRequest, commit_partition};
use stock_lake::schema::FEATURES_V1;

use crate::error::{Result, invalid};
use crate::ingest::read_committed;

/// Key columns of `features.v1`.
pub const FEATURES_KEY: [&str; 4] = ["instrument_id", "ts_ns", "feature_id", "feature_version"];

/// One owned `features.v1` row.
#[derive(Clone, Debug, PartialEq)]
pub struct OwnedFeature {
    /// Canonical id or `MKT:<M>`.
    pub instrument_id: String,
    /// The instant the value describes.
    pub ts_ns: i64,
    /// `[a-z0-9_]+` (instrument scope: `<set>__<name>`).
    pub feature_id: String,
    /// Meaning version.
    pub feature_version: &'static str,
    /// `QTY` · `STAT` · ….
    pub value_kind: &'static str,
    /// Float value (`STAT`/`RATIO`/`PROB`).
    pub value: Option<f64>,
    /// Integer value (`QTY`/`PRICE`/`MONEY`).
    pub value_raw: Option<i64>,
    /// Scale of `value_raw`.
    pub value_scale: Option<u8>,
    /// Observations behind the value.
    pub sample_n: Option<i32>,
    /// When it became knowable.
    pub available_at_ns: i64,
    /// `HEALTHY` · `DEGRADED` · `MISSING` · `UNSUPPORTED`.
    pub quality: &'static str,
}

impl OwnedFeature {
    /// A `QTY` integer at scale 0.
    pub fn qty(
        instrument_id: &str,
        ts_ns: i64,
        feature_id: String,
        value: i64,
        available_at_ns: i64,
        quality: &'static str,
    ) -> OwnedFeature {
        OwnedFeature {
            instrument_id: instrument_id.to_string(),
            ts_ns,
            feature_id,
            feature_version: "1.0.0",
            value_kind: "QTY",
            value: None,
            value_raw: Some(value),
            value_scale: Some(0),
            sample_n: Some(1),
            available_at_ns,
            quality,
        }
    }

    /// A `STAT` float.
    pub fn stat(
        instrument_id: &str,
        ts_ns: i64,
        feature_id: String,
        value: f64,
        available_at_ns: i64,
        quality: &'static str,
    ) -> OwnedFeature {
        OwnedFeature {
            instrument_id: instrument_id.to_string(),
            ts_ns,
            feature_id,
            feature_version: "1.0.0",
            value_kind: "STAT",
            value: Some(value),
            value_raw: None,
            value_scale: None,
            sample_n: Some(1),
            available_at_ns,
            quality,
        }
    }

    /// A float of a `value`-stored kind (`RATIO` · `STAT` · `PROB`).
    pub fn float(
        instrument_id: &str,
        ts_ns: i64,
        feature_id: String,
        value_kind: &'static str,
        value: f64,
        available_at_ns: i64,
        quality: &'static str,
    ) -> OwnedFeature {
        OwnedFeature {
            value_kind,
            ..OwnedFeature::stat(
                instrument_id,
                ts_ns,
                feature_id,
                value,
                available_at_ns,
                quality,
            )
        }
    }

    /// A `PRICE` as `value_raw` = `round(price × 10^scale)` at `scale`.
    pub fn price(
        instrument_id: &str,
        ts_ns: i64,
        feature_id: String,
        price: f64,
        scale: u8,
        available_at_ns: i64,
        quality: &'static str,
    ) -> OwnedFeature {
        OwnedFeature {
            value_kind: "PRICE",
            value_raw: Some((price * 10f64.powi(i32::from(scale))).round() as i64),
            value_scale: Some(scale),
            ..OwnedFeature::qty(
                instrument_id,
                ts_ns,
                feature_id,
                0,
                available_at_ns,
                quality,
            )
        }
    }

    /// A row stating that the value could not be decided (`MISSING`, no value).
    pub fn missing(
        instrument_id: &str,
        ts_ns: i64,
        feature_id: String,
        value_kind: &'static str,
        available_at_ns: i64,
    ) -> OwnedFeature {
        OwnedFeature {
            instrument_id: instrument_id.to_string(),
            ts_ns,
            feature_id,
            feature_version: "1.0.0",
            value_kind,
            value: None,
            value_raw: None,
            value_scale: None,
            sample_n: None,
            available_at_ns,
            quality: "MISSING",
        }
    }

    fn borrowed(&self) -> FeatureRow<'_> {
        FeatureRow {
            instrument_id: &self.instrument_id,
            ts_ns: self.ts_ns,
            feature_id: &self.feature_id,
            feature_version: self.feature_version,
            value_kind: self.value_kind,
            value: self.value,
            value_raw: self.value_raw,
            value_scale: self.value_scale,
            sample_n: self.sample_n,
            confidence: None,
            available_at_ns: self.available_at_ns,
            quality: self.quality,
        }
    }
}

/// What one partition commit did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PartitionWrite {
    /// Partition below the dataset.
    pub partition: String,
    /// Rows offered.
    pub offered: usize,
    /// Rows added.
    pub added: usize,
    /// Keys already committed with the same value.
    pub reobserved: usize,
    /// Keys already committed with another value (first receipt kept).
    pub conflicts: usize,
    /// Of the rows added, those `DEGRADED` (a job manifest's `degraded_rows`).
    pub added_degraded: usize,
    /// The new generation, `None` when nothing was added (or dry run).
    pub generation: Option<u64>,
}

fn same(a: &FeatureRow<'_>, b: &FeatureRow<'_>) -> bool {
    let bits = |v: Option<f64>| v.map(f64::to_bits);
    a.value_kind == b.value_kind
        && bits(a.value) == bits(b.value)
        && a.value_raw == b.value_raw
        && a.value_scale == b.value_scale
        && a.sample_n == b.sample_n
        && bits(a.confidence) == bits(b.confidence)
        && a.available_at_ns == b.available_at_ns
        && a.quality == b.quality
}

/// Groups `rows` by partition (`partition_of`), merges each group onto the
/// committed generation under `features_root` (`…/lake/features`) and commits it
/// (module doc). `dry_run` merges and counts without committing.
///
/// # Errors
///
/// A row the contract refuses, an unreadable committed generation, or a refused
/// commit (a concurrent writer moved `CURRENT`: the next run merges again).
pub fn commit_features(
    features_root: &Path,
    rows: Vec<OwnedFeature>,
    partition_of: impl Fn(&OwnedFeature) -> Result<String>,
    writer_id: &str,
    source_revisions: &[String],
    dry_run: bool,
) -> Result<Vec<PartitionWrite>> {
    let mut groups: BTreeMap<String, Vec<OwnedFeature>> = BTreeMap::new();
    for row in rows {
        groups.entry(partition_of(&row)?).or_default().push(row);
    }
    let mut out = Vec::new();
    for (partition, incoming) in groups {
        let committed = read_committed(features_root, FEATURES_DATASET, &partition)?;
        let (prev, batches): (u64, Vec<RecordBatch>) = committed.unwrap_or((0, Vec::new()));
        let existing = feature_rows(&batches).map_err(|e| invalid(format!("{partition}: {e}")))?;
        let held: HashMap<(&str, i64, &str, &str), FeatureRow<'_>> = existing
            .iter()
            .map(|r| {
                (
                    (r.instrument_id, r.ts_ns, r.feature_id, r.feature_version),
                    *r,
                )
            })
            .collect();
        let mut report = PartitionWrite {
            partition: partition.clone(),
            offered: incoming.len(),
            ..PartitionWrite::default()
        };
        let mut seen: HashMap<(String, i64, String, &'static str), usize> = HashMap::new();
        let mut added: Vec<&OwnedFeature> = Vec::new();
        for row in &incoming {
            let b = row.borrowed();
            if let Some(first) =
                held.get(&(b.instrument_id, b.ts_ns, b.feature_id, b.feature_version))
            {
                if same(first, &b) {
                    report.reobserved += 1;
                } else {
                    report.conflicts += 1;
                }
                continue;
            }
            let key = (
                row.instrument_id.clone(),
                row.ts_ns,
                row.feature_id.clone(),
                row.feature_version,
            );
            match seen.get(&key) {
                Some(&i) if same(&added[i].borrowed(), &b) => report.reobserved += 1,
                Some(_) => report.conflicts += 1,
                None => {
                    seen.insert(key, added.len());
                    added.push(row);
                }
            }
        }
        report.added = added.len();
        report.added_degraded = added.iter().filter(|r| r.quality == "DEGRADED").count();
        if added.is_empty() || dry_run {
            out.push(report);
            continue;
        }
        let borrowed: Vec<FeatureRow<'_>> = added.iter().map(|r| r.borrowed()).collect();
        let new_batch =
            features_batch(&borrowed).map_err(|e| invalid(format!("{partition}: {e}")))?;
        let mut next = batches.clone();
        next.push(new_batch);
        validate_features_append(&batches, &next)
            .map_err(|e| invalid(format!("{partition}: {e}")))?;
        // Lineage = the committed generation's + this run's (as the Python collectors keep it).
        let mut lineage: Vec<String> = source_revisions.to_vec();
        if prev > 0 {
            let manifest = stock_lake::reader::read_manifest_at(
                features_root,
                FEATURES_DATASET,
                &partition,
                prev,
            )?;
            lineage.extend(manifest.source_revisions().iter().cloned());
        }
        lineage.sort();
        lineage.dedup();
        let source_revisions = &lineage[..];
        let manifest = commit_partition(&CommitRequest {
            root: features_root,
            dataset: FEATURES_DATASET,
            partition: &partition,
            batches: &next,
            schema_version: FEATURES_V1,
            key_columns: &FEATURES_KEY,
            expected_prev: prev,
            writer_id,
            source_revisions,
            heartbeat_rows: None,
        })?;
        report.generation = Some(manifest.generation());
        out.push(report);
    }
    Ok(out)
}

/// The UTC month label of `ts_ns` as this crate's error.
pub fn month_of(ts_ns: i64) -> Result<String> {
    utc_month_label(ts_ns).map_err(|e| invalid(e.to_string()))
}
