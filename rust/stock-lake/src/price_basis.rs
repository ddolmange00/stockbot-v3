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
//! [`migration_lineage`] reads that, under three rules:
//!
//! 1. **A migration generation's migrated sources are the ones it introduced.**
//!    A generation is a full partition snapshot, so a migration commit into a
//!    partition that already holds raw prints (`kis_overseas_dailyprice`,
//!    `tiingo_eod`, a KRX board source) carries those rows along. Its migrated
//!    sources are the `source_id`s present in its rows and **absent from the
//!    rows of the generation committed just before it**. Generation numbers are
//!    sequential (a commit publishes `expected_prev + 1` only), so that is
//!    `g - 1`; the first generation of a partition has no predecessor and every
//!    source in it is introduced. A row of the current generation whose
//!    `source_id` some migration generation introduced is migrated history; any
//!    other row is a raw print.
//! 2. **Unreadable is never guessed.** A migration generation whose files do not
//!    verify, or whose predecessor's files do not, is recorded in
//!    [`MigrationLineage::unreadable`]; nothing is inferred from a partial
//!    predecessor.
//! 3. **Every legacy entry must be explained.** Each `legacy-chart-series:`
//!    entry a readable manifest holds must have been added by a migration
//!    generation this walk recognised — its manifest and its predecessor's both
//!    readable. One that was not (its migration generation, or the one before
//!    it, has no manifest any more; or it arrived in a generation that also
//!    added non-migration entries) makes the lineage unreadable at the first
//!    generation that holds it. A collected migration generation therefore
//!    turns the basis **unknown**, never raw.
//!
//! [`crate::compaction::gc`] keeps what these rules read
//! ([`lineage_generations`]): a migration generation and the one before it are
//! never collected, so on a lake gc maintains rule 3 does not fire. A consumer
//! that caches a lineage by the partition's committed generation stays correct:
//! the walk reads only generations `<= CURRENT`, which a commit never changes
//! and gc no longer removes from the lineage. One that keeps the walk itself
//! ([`LineageWalk`]) reads only the generations committed since when `CURRENT`
//! moves.

use std::collections::{BTreeMap, BTreeSet};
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
    /// `source_id`s those generations introduced: in their rows and not in the
    /// rows of the generation before each (module doc, rule 1).
    pub migrated_sources: BTreeSet<String>,
    /// Generations whose part of the lineage could not be read, with why
    /// (module doc, rules 2 and 3).
    pub unreadable: Vec<(u64, String)>,
}

impl MigrationLineage {
    /// `Some(true)` = migrated, `Some(false)` = raw print, `None` = cannot tell
    /// (part of the lineage was unreadable and the source is not known).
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

/// The generations gc must keep so [`migration_lineage`] can still answer:
/// every migration generation and the generation just before it.
///
/// `lineages` = every generation that still has a manifest, with its
/// `source_revisions` (`None` = the manifest could not be read). A generation
/// whose predecessor is absent or unreadable cannot be shown **not** to be a
/// migration commit when it holds a legacy entry the nearest earlier readable
/// generation does not — it is kept as well.
pub fn lineage_generations(lineages: &BTreeMap<u64, Option<Vec<String>>>) -> BTreeSet<u64> {
    let mut keep = BTreeSet::new();
    let mut nearest: &[String] = &[];
    for (&generation, entries) in lineages {
        let Some(entries) = entries.as_deref() else {
            continue;
        };
        let previous: Option<&[String]> = if generation <= 1 {
            Some(&[])
        } else {
            lineages
                .get(&(generation - 1))
                .and_then(|entries| entries.as_deref())
        };
        match previous {
            Some(previous) => {
                if is_migration_generation(previous, entries) {
                    keep.insert(generation);
                    if generation > 1 {
                        keep.insert(generation - 1);
                    }
                }
            }
            None => {
                let before: BTreeSet<&str> = nearest.iter().map(String::as_str).collect();
                if entries.iter().any(|entry| {
                    entry.starts_with(LEGACY_LINEAGE_PREFIX) && !before.contains(entry.as_str())
                }) {
                    keep.insert(generation);
                }
            }
        }
        nearest = entries;
    }
    keep
}

/// The `source_id`s of one generation's rows, and what did not verify
/// (`None` = the generation was read whole).
fn generation_sources(
    root: &Path,
    dataset: &str,
    partition: &str,
    generation: u64,
) -> Result<(BTreeSet<String>, Option<String>), LakeError> {
    let outcome = read_generation(root, dataset, partition, generation, Verify::Sha256)?;
    let quarantined = (!outcome.quarantined.is_empty()).then(|| {
        outcome
            .quarantined
            .iter()
            .map(|q| format!("{}: {}", q.path, q.reason))
            .collect::<Vec<_>>()
            .join("; ")
    });
    let mut sources = BTreeSet::new();
    for batch in &outcome.batches {
        let column = batch
            .column_by_name("source_id")
            .and_then(|array| array.as_any().downcast_ref::<StringArray>())
            .ok_or_else(|| LakeError::InvalidManifest {
                reason: format!(
                    "{dataset}/{partition} generation {generation} has no Utf8 source_id column"
                ),
            })?;
        for index in 0..column.len() {
            if column.is_valid(index) && !sources.contains(column.value(index)) {
                sources.insert(column.value(index).to_string());
            }
        }
    }
    Ok((sources, quarantined))
}

/// Walks every generation's manifest of one partition and reads the rows of
/// its migration generations and of the generation before each (module doc).
/// Read-only. A reader that asks again after the partition moved continues a
/// kept walk instead ([`LineageWalk::resume`]).
pub fn migration_lineage(
    root: &Path,
    dataset: &str,
    partition: &str,
) -> Result<MigrationLineage, LakeError> {
    Ok(LineageWalk::new()
        .resume(root, dataset, partition)?
        .into_lineage())
}

/// A [`migration_lineage`] walk a reader keeps, to continue it when the
/// partition's `CURRENT` moves: the lineage of generations `1..=walked` and the
/// state the walk carries from one generation to the next (2026-10-30: a KR `D1`
/// month at generation 508, about 49 commits a day, 71.8 MB of manifests — the
/// walk from generation 1 after each commit cost the desk's first stock page
/// 9–12 s).
///
/// A walk read through generation `N` and continued from `N + 1` reads what one
/// walk from generation 1 reads, because what it carries is all that the later
/// generations are read against — the lineage of generation `N` (or that it had
/// no manifest), the legacy entries explained and reported so far, and the rows
/// of the last migration generation read — and generations `1..=N` say what they
/// said: a published manifest and the files it lists are never rewritten, and
/// gc collects a generation by renaming its manifest to a tombstone, so a
/// generation that went is seen. [`LineageWalk::resume`] lists the partition's
/// manifests once and walks from generation 1 again when the generations `<= N`
/// that have a manifest are not the ones the walk read (a tombstone since, or a
/// manifest back), or when `CURRENT` is below `N`.
#[derive(Clone, Debug)]
pub struct LineageWalk {
    /// The lineage of generations `1..=lineage.current` (`0` = none walked).
    lineage: MigrationLineage,
    /// Lineage of the last generation walked; `None` = it had no manifest.
    previous: Option<Vec<String>>,
    /// Legacy entries a recognised migration generation added (rule 3).
    explained: BTreeSet<String>,
    /// Legacy entries already reported as unexplained.
    reported: BTreeSet<String>,
    /// The rows of the last migration generation read: the predecessor of the
    /// next generation when that one is a migration generation too.
    last_read: Option<(u64, BTreeSet<String>, Option<String>)>,
    /// Generations walked that had no manifest.
    missing: BTreeSet<u64>,
}

impl Default for LineageWalk {
    fn default() -> Self {
        LineageWalk::new()
    }
}

impl LineageWalk {
    /// A walk that has read nothing.
    pub fn new() -> LineageWalk {
        LineageWalk {
            lineage: MigrationLineage::default(),
            previous: Some(Vec::new()),
            explained: BTreeSet::new(),
            reported: BTreeSet::new(),
            last_read: None,
            missing: BTreeSet::new(),
        }
    }

    /// The last generation walked (`0` = none).
    pub fn walked(&self) -> u64 {
        self.lineage.current
    }

    /// The lineage of the generations walked.
    pub fn lineage(&self) -> &MigrationLineage {
        &self.lineage
    }

    /// The lineage of the generations walked, taken.
    pub fn into_lineage(self) -> MigrationLineage {
        self.lineage
    }

    /// This walk continued through the partition's `CURRENT` — what
    /// [`migration_lineage`] reads now (type doc). Reads `CURRENT`, lists the
    /// manifests once when generations were walked before, and reads only the
    /// manifests (and migration rows) of generations not walked yet. An error
    /// is [`migration_lineage`]'s; the walk is consumed by it, so a reader starts
    /// again from a new one.
    pub fn resume(
        self,
        root: &Path,
        dataset: &str,
        partition: &str,
    ) -> Result<LineageWalk, LakeError> {
        let dir = layout::partition_dir(root, dataset, partition)?;
        let current = layout::read_current(&dir)?.ok_or_else(|| LakeError::NotCommitted {
            dataset: dataset.to_string(),
            partition: partition.to_string(),
        })?;
        let mut walk = if self.walked() == 0
            || current < self.walked()
            || !self.reads_the_same(&dir)?
        {
            LineageWalk::new()
        } else {
            self
        };
        for generation in walk.walked() + 1..=current {
            walk.step(root, dataset, partition, generation)?;
        }
        walk.lineage.current = current;
        Ok(walk)
    }

    /// Whether the generations `1..=walked` that have a manifest now are the
    /// ones that had one when they were walked (one listing).
    fn reads_the_same(&self, dir: &Path) -> Result<bool, LakeError> {
        let walked = self.walked();
        let mut present: u64 = 0;
        for (name, _) in layout::list_dir(&dir.join(layout::MANIFEST_DIR))? {
            let Some(generation) = layout::parse_manifest_file(&name) else {
                continue;
            };
            if generation == 0 || generation > walked {
                continue;
            }
            if self.missing.contains(&generation) {
                return Ok(false);
            }
            present += 1;
        }
        Ok(present + self.missing.len() as u64 == walked)
    }

    /// Reads generation `generation` (the one after the last walked) into the
    /// walk (module doc).
    fn step(
        &mut self,
        root: &Path,
        dataset: &str,
        partition: &str,
        generation: u64,
    ) -> Result<(), LakeError> {
        let manifest = match read_manifest_at(root, dataset, partition, generation) {
            Ok(manifest) => manifest,
            // Every generation below CURRENT was published (sequential
            // numbering); a missing manifest was collected or lost. Rule 3
            // decides whether that matters.
            Err(LakeError::ManifestMissing { .. }) => {
                self.previous = None;
                self.missing.insert(generation);
                self.lineage.current = generation;
                return Ok(());
            }
            Err(err) => return Err(err),
        };
        let entries = manifest.source_revisions().to_vec();
        let lineage = &mut self.lineage;
        if let Some(before) = self.previous.as_deref()
            && is_migration_generation(before, &entries)
        {
            lineage.migration_generations.push(generation);
            let (sources, quarantined) = generation_sources(root, dataset, partition, generation)?;
            if let Some(why) = &quarantined {
                lineage.unreadable.push((generation, why.clone()));
            }
            if generation == 1 {
                lineage.migrated_sources.extend(sources.iter().cloned());
            } else {
                let prior = match self.last_read.take() {
                    Some((read, prior, why)) if read == generation - 1 => (prior, why),
                    _ => generation_sources(root, dataset, partition, generation - 1)?,
                };
                match prior {
                    (_, Some(why)) => lineage.unreadable.push((
                        generation,
                        format!(
                            "predecessor generation {} did not verify ({why}): what this \
                             migration generation introduced cannot be told",
                            generation - 1
                        ),
                    )),
                    (prior, None) => lineage
                        .migrated_sources
                        .extend(sources.difference(&prior).cloned()),
                }
            }
            let before: BTreeSet<&str> = before.iter().map(String::as_str).collect();
            self.explained.extend(
                entries
                    .iter()
                    .filter(|entry| {
                        entry.starts_with(LEGACY_LINEAGE_PREFIX) && !before.contains(entry.as_str())
                    })
                    .cloned(),
            );
            self.last_read = Some((generation, sources, quarantined));
        }
        let orphans: Vec<&String> = entries
            .iter()
            .filter(|entry| {
                entry.starts_with(LEGACY_LINEAGE_PREFIX)
                    && !self.explained.contains(entry.as_str())
                    && !self.reported.contains(entry.as_str())
            })
            .collect();
        if let Some(first) = orphans.first() {
            let why = if self.previous.is_none() {
                format!("generation {} has no manifest (collected?)", generation - 1)
            } else {
                "it was not added by a migration-only generation".to_string()
            };
            lineage.unreadable.push((
                generation,
                format!(
                    "{} legacy lineage entr{} ({first}{}) not introduced by a readable migration \
                     generation: {why}",
                    orphans.len(),
                    if orphans.len() == 1 { "y" } else { "ies" },
                    if orphans.len() > 1 { ", …" } else { "" },
                ),
            ));
            self.reported.extend(orphans.into_iter().cloned());
        }
        self.previous = Some(entries);
        lineage.current = generation;
        Ok(())
    }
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
