//! How often this process opens lake files, per dataset (DESK-1101-RUN P3-6).
//!
//! On 2026-11-01, a market-closed Sunday, the desk read 107.7 MB/s in 28.8 k reads a second and
//! the runner 49.3 MB/s (plan DESK-1101 S1), and nothing said which datasets those reads came
//! from. Every lake file this crate's readers open is counted here under its dataset — a
//! partition's `CURRENT`, the manifest it names, each data file a manifest lists, and the
//! whole-file digest pass of a data file this process has not sealed yet — so a long-running
//! process can write the counts of the last minute ([`OpenWindow::take`]) and the next live
//! session measures the rate instead of guessing it.
//!
//! An open is counted before it is tried, whatever it returns: a missing `CURRENT` is still one
//! trip to the file system. Counting is observation only — it never fails, delays or changes a
//! read — and this module starts no thread; the process that wants the counts asks for them.
//!
//! # The dataset of a path
//!
//! `<zone>/<dataset>` — the two directories above the partition's first `key=value` segment, e.g.
//! `canonical/bars` for `…/lake/canonical/bars/market=KR/tf=M1/date=2026-10-30/CURRENT` — then the
//! path's `market=` and `tf=` segments in order (`canonical/bars/market=KR/tf=M1`): the timeframe
//! is where the volume differs, and the other keys (`period=`, `date=`, `source=`, `bucket=`, …)
//! would make one label per partition. A path with no `key=value` segment is counted under
//! [`UNLABELLED`].

use std::collections::HashMap;
use std::path::{Component, Path};
use std::sync::{Mutex, OnceLock, PoisonError};

/// The label of a path that has no `key=value` partition segment.
pub const UNLABELLED: &str = "(unlabelled)";

/// The partition keys a label keeps (module docs).
const KEPT_KEYS: [&str; 2] = ["market", "tf"];

/// What was opened.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Open {
    /// A partition's `CURRENT` ([`crate::layout::read_current`]).
    Current,
    /// A generation manifest ([`crate::manifest::read_manifest`]).
    Manifest,
    /// A data file a manifest lists, opened to decode it (`reader::open_verified`).
    Data,
    /// A data file streamed whole through sha256 before it is decoded: the first read of the file
    /// in this process, or one whose length or modified time changed since. It reuses the data
    /// file's handle, so it is not a second open — it is the read volume.
    Digest,
}

const KINDS: usize = 4;

impl Open {
    fn slot(self) -> usize {
        match self {
            Open::Current => 0,
            Open::Manifest => 1,
            Open::Data => 2,
            Open::Digest => 3,
        }
    }
}

/// One dataset's opens.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DatasetOpens {
    /// `<zone>/<dataset>[/market=…][/tf=…]` (module docs).
    pub dataset: String,
    /// `CURRENT` reads.
    pub current: u64,
    /// Manifest reads.
    pub manifest: u64,
    /// Data file opens.
    pub data: u64,
    /// Whole-file digest passes (each one of the `data` opens).
    pub digest: u64,
}

impl DatasetOpens {
    /// Files opened: `current + manifest + data` (a digest pass is not an open of its own).
    pub fn files(&self) -> u64 {
        self.current
            .saturating_add(self.manifest)
            .saturating_add(self.data)
    }

    fn of(dataset: &str, counts: [u64; KINDS]) -> DatasetOpens {
        DatasetOpens {
            dataset: dataset.to_string(),
            current: counts[0],
            manifest: counts[1],
            data: counts[2],
            digest: counts[3],
        }
    }
}

type Counts = HashMap<String, [u64; KINDS]>;

fn counts() -> &'static Mutex<Counts> {
    static COUNTS: OnceLock<Mutex<Counts>> = OnceLock::new();
    COUNTS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn snapshot() -> Counts {
    counts()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
}

/// Counts one open of `path` (this crate's readers call it; a caller that opens a lake file
/// itself may too).
pub fn note(path: &Path, open: Open) {
    let label = dataset_label(path);
    let mut held = counts().lock().unwrap_or_else(PoisonError::into_inner);
    let slot = &mut held.entry(label).or_insert([0; KINDS])[open.slot()];
    *slot = slot.saturating_add(1);
}

/// Every dataset's opens since this process started, largest [`DatasetOpens::files`] first.
pub fn totals() -> Vec<DatasetOpens> {
    let mut out: Vec<DatasetOpens> = snapshot()
        .iter()
        .map(|(dataset, counts)| DatasetOpens::of(dataset, *counts))
        .collect();
    sort(&mut out);
    out
}

/// The opens between two calls of [`OpenWindow::take`] — a process's once-a-minute line.
#[derive(Debug)]
pub struct OpenWindow {
    seen: Counts,
}

impl OpenWindow {
    /// A window that starts now (opens before this call are not in its first take).
    pub fn new() -> OpenWindow {
        OpenWindow { seen: snapshot() }
    }

    /// The opens since the previous take (since [`OpenWindow::new`] for the first): only datasets
    /// with at least one, largest [`DatasetOpens::files`] first.
    pub fn take(&mut self) -> Vec<DatasetOpens> {
        let now = snapshot();
        let mut out = Vec::new();
        for (dataset, counts) in &now {
            let before = self.seen.get(dataset).copied().unwrap_or([0; KINDS]);
            let mut delta = [0; KINDS];
            for (slot, value) in delta.iter_mut().enumerate() {
                *value = counts[slot].saturating_sub(before[slot]);
            }
            if delta.iter().any(|value| *value > 0) {
                out.push(DatasetOpens::of(dataset, delta));
            }
        }
        sort(&mut out);
        self.seen = now;
        out
    }
}

impl Default for OpenWindow {
    fn default() -> OpenWindow {
        OpenWindow::new()
    }
}

fn sort(rows: &mut [DatasetOpens]) {
    rows.sort_by(|a, b| {
        b.files()
            .cmp(&a.files())
            .then_with(|| a.dataset.cmp(&b.dataset))
    });
}

/// The label of `path` (module docs).
pub fn dataset_label(path: &Path) -> String {
    let names: Vec<&str> = path
        .components()
        .filter_map(|component| match component {
            Component::Normal(name) => name.to_str(),
            _ => None,
        })
        .collect();
    let Some(first) = names.iter().position(|name| name.contains('=')) else {
        return UNLABELLED.to_string();
    };
    if first == 0 {
        return UNLABELLED.to_string();
    }
    let mut label = String::new();
    if first >= 2 {
        label.push_str(names[first - 2]);
        label.push('/');
    }
    label.push_str(names[first - 1]);
    for segment in &names[first..] {
        match segment.split_once('=') {
            Some((key, _)) if KEPT_KEYS.contains(&key) => {
                label.push('/');
                label.push_str(segment);
            }
            Some(_) => {}
            // Past the partition: `gen-42`, `_manifests`, `CURRENT`.
            None => break,
        }
    }
    label
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn path(parts: &[&str]) -> PathBuf {
        parts.iter().collect()
    }

    #[test]
    fn opens_label_keeps_zone_dataset_market_and_timeframe() {
        let current = path(&[
            "data",
            "lake",
            "canonical",
            "bars",
            "market=KR",
            "tf=M1",
            "date=2026-10-30",
            "CURRENT",
        ]);
        assert_eq!(dataset_label(&current), "canonical/bars/market=KR/tf=M1");
        let data = path(&[
            "data",
            "lake",
            "canonical",
            "bars",
            "market=US",
            "tf=D1",
            "period=2026-10",
            "gen-42",
            "part-0000.parquet",
        ]);
        assert_eq!(dataset_label(&data), "canonical/bars/market=US/tf=D1");
        let manifest = path(&[
            "lake",
            "features",
            "daily_values",
            "market=KR",
            "source=krx",
            "period=2026",
            "_manifests",
            "gen-0000000007.json",
        ]);
        assert_eq!(dataset_label(&manifest), "features/daily_values/market=KR");
    }

    #[test]
    fn opens_label_without_a_partition_key_is_unlabelled() {
        assert_eq!(
            dataset_label(&path(&["lake", "bars", "p", "CURRENT"])),
            UNLABELLED
        );
        assert_eq!(dataset_label(&path(&["market=KR", "CURRENT"])), UNLABELLED);
        // A dataset directly under the root still has its name, without a zone.
        assert_eq!(
            dataset_label(&path(&["bars", "market=KR", "CURRENT"])),
            "bars/market=KR"
        );
    }

    #[test]
    fn opens_window_takes_only_what_happened_since_the_last_take() {
        // A zone no other test uses: the counts are process-wide and tests run in parallel.
        let dir = path(&[
            "opens-window-test",
            "bars",
            "market=KR",
            "tf=M5",
            "date=2026-10-30",
        ]);
        note(&dir.join("CURRENT"), Open::Current);
        let mut window = OpenWindow::new();
        let mine = |rows: &[DatasetOpens]| {
            rows.iter()
                .find(|row| row.dataset == "opens-window-test/bars/market=KR/tf=M5")
                .cloned()
        };
        assert_eq!(
            mine(&window.take()),
            None,
            "an open before the window is not in it"
        );
        note(&dir.join("CURRENT"), Open::Current);
        note(
            &dir.join("_manifests").join("gen-0000000003.json"),
            Open::Manifest,
        );
        note(&dir.join("gen-3").join("part-0000.parquet"), Open::Data);
        note(&dir.join("gen-3").join("part-0000.parquet"), Open::Digest);
        note(&dir.join("gen-3").join("part-0001.parquet"), Open::Data);
        let row = mine(&window.take()).expect("this window's opens");
        assert_eq!(
            (row.current, row.manifest, row.data, row.digest, row.files()),
            (1, 1, 2, 1, 4)
        );
        assert_eq!(mine(&window.take()), None, "a quiet window lists nothing");
        let total = totals()
            .into_iter()
            .find(|row| row.dataset == "opens-window-test/bars/market=KR/tf=M5")
            .expect("in the totals");
        assert_eq!((total.current, total.files()), (2, 5));
    }
}
