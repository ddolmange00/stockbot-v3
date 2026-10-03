//! Which bars of a partition are migrated provider history (DAT-13 seam).
//!
//! The canonical D1 lake holds two price meanings side by side: the legacy
//! chart series that `stock-migrate` imported (provider-adjusted — only
//! `adjusted: true` series were migrated) and the exchange prints the daily
//! ingest adds (raw). A `bars.v1` row has no column for the difference, but the
//! generation lineage records it: the migration commit is the generation whose
//! **new** `source_revisions` entries are `legacy-chart-series:<bar_set_id>`
//! (plus the `id-scheme:` marker) and nothing else; every later ingest
//! generation adds `coverage:` / `bar-status:` entries of its own and carries
//! the legacy entries over unchanged.
//!
//! [`migration_lineage`] reads that: the migration generations of a partition
//! and the `source_id`s of the rows they committed. A row of the current
//! generation whose `source_id` is one of those is migrated history; any other
//! row is a raw print. A migration generation whose files are gone (collected)
//! cannot answer, and says so in [`MigrationLineage::unreadable`] — the caller
//! must then treat those rows' basis as unknown rather than guess.

use std::collections::BTreeSet;
use std::path::Path;

use arrow::array::{Array, StringArray};

use crate::error::LakeError;
use crate::layout;
use crate::reader::{Verify, read_generation, read_manifest_at};

/// Lineage prefix `stock-migrate` writes for every migrated chart series.
pub const LEGACY_LINEAGE_PREFIX: &str = "legacy-chart-series:";
/// The id-scheme marker every generation carries (`stock_symbol::id_scheme_marker`).
pub const ID_SCHEME_PREFIX: &str = "id-scheme:";

/// What a partition's lineage says about migrated history.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MigrationLineage {
    /// Generation committed at `CURRENT`.
    pub current: u64,
    /// Generations that introduced migrated history.
    pub migration_generations: Vec<u64>,
    /// `source_id`s of the rows those generations committed.
    pub migrated_sources: BTreeSet<String>,
    /// Migration generations that could not be read, with why.
    pub unreadable: Vec<(u64, String)>,
}

impl MigrationLineage {
    /// `Some(true)` = migrated, `Some(false)` = raw print, `None` = cannot tell
    /// (a migration generation was unreadable and the source is not known).
    pub fn is_migrated(&self, source_id: &str) -> Option<bool> {
        if self.migrated_sources.contains(source_id) {
            Some(true)
        } else if self.unreadable.is_empty() {
            Some(false)
        } else {
            None
        }
    }
}

/// Whether a generation whose lineage is `current`, following one whose
/// lineage was `previous`, is a migration commit: it adds at least one
/// [`LEGACY_LINEAGE_PREFIX`] entry and nothing but those and id-scheme markers.
pub fn is_migration_generation(previous: &[String], current: &[String]) -> bool {
    let before: BTreeSet<&str> = previous.iter().map(String::as_str).collect();
    let added: Vec<&str> = current
        .iter()
        .map(String::as_str)
        .filter(|entry| !before.contains(entry))
        .collect();
    added
        .iter()
        .any(|entry| entry.starts_with(LEGACY_LINEAGE_PREFIX))
        && added.iter().all(|entry| {
            entry.starts_with(LEGACY_LINEAGE_PREFIX) || entry.starts_with(ID_SCHEME_PREFIX)
        })
}

/// Walks every generation's manifest of one partition and reads the rows of
/// its migration generations. Read-only.
pub fn migration_lineage(
    root: &Path,
    dataset: &str,
    partition: &str,
) -> Result<MigrationLineage, LakeError> {
    let dir = layout::partition_dir(root, dataset, partition)?;
    let current = layout::read_current(&dir)?.ok_or_else(|| LakeError::NotCommitted {
        dataset: dataset.to_string(),
        partition: partition.to_string(),
    })?;
    let mut lineage = MigrationLineage {
        current,
        ..MigrationLineage::default()
    };
    let mut previous: Vec<String> = Vec::new();
    for generation in 1..=current {
        let manifest = match read_manifest_at(root, dataset, partition, generation) {
            Ok(manifest) => manifest,
            // A generation that never published (a refused commit leaves no
            // manifest) is not part of the lineage.
            Err(LakeError::ManifestMissing { .. }) => continue,
            Err(err) => return Err(err),
        };
        let entries = manifest.source_revisions().to_vec();
        if is_migration_generation(&previous, &entries) {
            lineage.migration_generations.push(generation);
            let outcome = read_generation(root, dataset, partition, generation, Verify::Sha256)?;
            if !outcome.quarantined.is_empty() {
                lineage.unreadable.push((
                    generation,
                    outcome
                        .quarantined
                        .iter()
                        .map(|q| format!("{}: {}", q.path, q.reason))
                        .collect::<Vec<_>>()
                        .join("; "),
                ));
            }
            for batch in &outcome.batches {
                let column = batch
                    .column_by_name("source_id")
                    .and_then(|array| array.as_any().downcast_ref::<StringArray>())
                    .ok_or_else(|| LakeError::InvalidManifest {
                        reason: format!(
                            "{dataset}/{partition} generation {generation} has no Utf8 source_id \
                             column"
                        ),
                    })?;
                for index in 0..column.len() {
                    if column.is_valid(index) {
                        lineage
                            .migrated_sources
                            .insert(column.value(index).to_string());
                    }
                }
            }
        }
        previous = entries;
    }
    Ok(lineage)
}

/// `period=…` partitions of `dataset/market=<market>` that have a committed
/// generation, ascending — e.g. the year partitions of `corporate_actions`.
pub fn committed_periods(
    root: &Path,
    dataset: &str,
    market: &str,
) -> Result<Vec<String>, LakeError> {
    let base = layout::partition_dir(root, dataset, &format!("market={market}"))?;
    let mut out = Vec::new();
    for (name, is_dir) in layout::list_dir(&base)? {
        if !is_dir || !name.starts_with("period=") {
            continue;
        }
        let partition = format!("market={market}/{name}");
        let dir = layout::partition_dir(root, dataset, &partition)?;
        if layout::read_current(&dir)?.is_some() {
            out.push(partition);
        }
    }
    out.sort();
    Ok(out)
}
