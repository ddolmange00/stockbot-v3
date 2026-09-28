//! Read-only file caches for the stage-6 read models (`system_ext` and the
//! other file readers): a file, or every matching file of a directory, re-read
//! only when its `(length, mtime)` changed — the legacy importer's rule
//! ([`crate::legacy_import`] "Re-import on change only"), kept apart from its
//! fixed [`crate::legacy_import::SourceId`] table so the health model's source
//! list does not change.
//!
//! Same boundary: every file is read whole and closed before it is parsed
//! ([`read_whole`]); a Windows sharing violation keeps the previous import
//! (contention, not damage); nothing is created or written.

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};

use crate::legacy_import::py::rfc3339_micros;
use crate::legacy_import::{FileMeta, Outcome, SourceStatus, is_contention, read_whole};

use super::envelope::SourceFile;

/// One file and its last import.
#[derive(Debug)]
pub struct CachedFile<T> {
    /// Repository-relative (or absolute) path, `/`-separated for display.
    pub rel: String,
    path: PathBuf,
    /// The last import.
    pub outcome: Outcome<T>,
    /// Length/mtime of the imported version.
    pub meta: Option<FileMeta>,
    seen: Option<FileMeta>,
    polled: bool,
}

impl<T> CachedFile<T> {
    /// A file at `root/rel`. Nothing is read until [`CachedFile::poll`].
    pub fn new(root: &Path, rel: &str) -> CachedFile<T> {
        CachedFile {
            rel: rel.to_string(),
            path: root.join(rel),
            outcome: Outcome::Missing,
            meta: None,
            seen: None,
            polled: false,
        }
    }

    /// A file at an absolute path (shown as given).
    pub fn at(path: PathBuf) -> CachedFile<T> {
        CachedFile {
            rel: path.display().to_string().replace('\\', "/"),
            path,
            outcome: Outcome::Missing,
            meta: None,
            seen: None,
            polled: false,
        }
    }

    fn named(path: PathBuf, rel: String) -> CachedFile<T> {
        CachedFile {
            rel,
            path,
            outcome: Outcome::Missing,
            meta: None,
            seen: None,
            polled: false,
        }
    }

    /// The file on disk.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Points the cache at another file (a newer dated log); the next poll reads it.
    pub fn retarget(&mut self, root: &Path, rel: &str) {
        if self.rel != rel {
            self.rel = rel.to_string();
            self.path = root.join(rel);
            self.seen = None;
            self.polled = false;
        }
    }

    /// Stats the file and re-reads it when it changed. Returns whether the
    /// outcome changed.
    pub fn poll(&mut self, parse: impl FnOnce(&[u8]) -> Result<T, String>) -> bool {
        let name = self.rel.rsplit('/').next().unwrap_or(&self.rel).to_string();
        let meta = match std::fs::metadata(&self.path) {
            Ok(metadata) if metadata.is_dir() => {
                return self.settle(Outcome::Unreadable(format!("{name} 은 폴더임")), None);
            }
            Ok(metadata) => FileMeta::of(&metadata),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return self.settle(Outcome::Missing, None);
            }
            Err(error) if is_contention(&error) => return false,
            Err(error) => {
                return self.settle(Outcome::Unreadable(format!("{name}: {error}")), None);
            }
        };
        if self.polled && self.seen == Some(meta) {
            return false;
        }
        let (meta, bytes) = match read_whole(&self.path) {
            Ok(read) => read,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return self.settle(Outcome::Missing, None);
            }
            Err(error) if is_contention(&error) => return false,
            Err(error) => {
                return self.settle(Outcome::Unreadable(format!("{name}: {error}")), None);
            }
        };
        let parsed = parse(&bytes);
        drop(bytes);
        self.seen = Some(meta);
        let outcome = match parsed {
            Ok(value) => Outcome::Loaded(value),
            Err(reason) => Outcome::Unreadable(format!("{name}: {reason}")),
        };
        self.polled = true;
        self.outcome = outcome;
        self.meta = Some(meta);
        true
    }

    fn settle(&mut self, outcome: Outcome<T>, meta: Option<FileMeta>) -> bool {
        let same = self.polled
            && match (&self.outcome, &outcome) {
                (Outcome::Missing, Outcome::Missing) => true,
                (Outcome::Unreadable(a), Outcome::Unreadable(b)) => a == b,
                _ => false,
            };
        self.polled = true;
        self.seen = None;
        self.meta = meta;
        if same {
            return false;
        }
        self.outcome = outcome;
        true
    }

    /// The `source.files[]` entry; `missing` says what an absent file means.
    pub fn source_file(&self, name: &'static str, missing: &str) -> SourceFile {
        let (status, blank_reason) = match &self.outcome {
            Outcome::Missing => (SourceStatus::Missing, Some(missing.to_string())),
            Outcome::Unreadable(reason) => (SourceStatus::Unreadable, Some(reason.clone())),
            Outcome::Loaded(_) => (SourceStatus::Ok, None),
        };
        SourceFile {
            name,
            path: self.rel.clone(),
            mtime: self
                .meta
                .and_then(|meta| meta.modified_us)
                .and_then(rfc3339_micros),
            status,
            blank_reason,
        }
    }

    /// Modification time of the imported version, µs.
    pub fn modified_us(&self) -> Option<i64> {
        self.meta.and_then(|meta| meta.modified_us)
    }
}

/// Every file of one directory whose name passes a filter, each cached.
#[derive(Debug)]
pub struct CachedDir<T> {
    /// Repository-relative directory, `/`-separated.
    pub rel: String,
    dir: PathBuf,
    /// File name → its cache, in name order.
    pub files: BTreeMap<String, CachedFile<T>>,
    /// Why the directory itself could not be listed (`None` = listed or absent).
    pub listing_error: Option<String>,
    /// Whether the directory exists.
    pub present: bool,
}

impl<T> CachedDir<T> {
    /// The directory `root/rel`. Nothing is read until [`CachedDir::poll`].
    pub fn new(root: &Path, rel: &str) -> CachedDir<T> {
        CachedDir {
            rel: rel.to_string(),
            dir: root.join(rel),
            files: BTreeMap::new(),
            listing_error: None,
            present: false,
        }
    }

    /// Re-lists the directory (its stat) and re-reads the files that changed;
    /// files that disappeared are dropped. A listing refused by contention
    /// keeps the previous import. Returns whether anything changed.
    pub fn poll(
        &mut self,
        keep: impl Fn(&str) -> bool,
        parse: impl Fn(&[u8]) -> Result<T, String>,
    ) -> bool {
        let entries = match std::fs::read_dir(&self.dir) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                let changed =
                    self.present || !self.files.is_empty() || self.listing_error.is_some();
                self.present = false;
                self.files.clear();
                self.listing_error = None;
                return changed;
            }
            Err(error) if is_contention(&error) => return false,
            Err(error) => {
                let reason = format!("{}: {error}", self.rel);
                let changed = self.listing_error.as_deref() != Some(reason.as_str());
                self.listing_error = Some(reason);
                return changed;
            }
        };
        let mut changed = !self.present || self.listing_error.is_some();
        self.present = true;
        self.listing_error = None;
        let mut names = Vec::new();
        for entry in entries {
            let Ok(entry) = entry else {
                continue;
            };
            let name = entry.file_name().to_string_lossy().into_owned();
            if keep(&name) {
                names.push(name);
            }
        }
        let before = self.files.len();
        self.files.retain(|name, _| names.contains(name));
        changed |= self.files.len() != before;
        for name in names {
            let rel = format!("{}/{name}", self.rel);
            let path = self.dir.join(&name);
            let file = self
                .files
                .entry(name)
                .or_insert_with(|| CachedFile::named(path, rel));
            changed |= file.poll(&parse);
        }
        changed
    }

    /// The directory's `source.files[]` entry: `OK` when listed (files that
    /// could not be parsed are named in the reason — the rest are used),
    /// `MISSING` when absent, `UNREADABLE` when it could not be listed.
    pub fn source_file(&self, name: &'static str, missing: &str) -> SourceFile {
        let bad: Vec<String> = self
            .files
            .values()
            .filter_map(|file| match &file.outcome {
                Outcome::Unreadable(reason) => Some(reason.clone()),
                _ => None,
            })
            .collect();
        let (status, blank_reason) = if let Some(reason) = &self.listing_error {
            (SourceStatus::Unreadable, Some(reason.clone()))
        } else if !self.present {
            (SourceStatus::Missing, Some(missing.to_string()))
        } else if bad.is_empty() {
            (SourceStatus::Ok, None)
        } else {
            (
                SourceStatus::Ok,
                Some(format!(
                    "읽지 못한 파일 {}개 — {}",
                    bad.len(),
                    bad.join(" · ")
                )),
            )
        };
        SourceFile {
            name,
            path: self.rel.clone(),
            mtime: self
                .files
                .values()
                .filter_map(CachedFile::modified_us)
                .max()
                .and_then(rfc3339_micros),
            status,
            blank_reason,
        }
    }

    /// Every parsed file, in name order.
    pub fn loaded(&self) -> impl Iterator<Item = (&str, &T)> {
        self.files
            .iter()
            .filter_map(|(name, file)| file.outcome.loaded().map(|value| (name.as_str(), value)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("filecache-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn text(bytes: &[u8]) -> Result<String, String> {
        String::from_utf8(bytes.to_vec()).map_err(|error| error.to_string())
    }

    #[test]
    fn a_directory_follows_added_changed_and_removed_files() {
        let root = temp("dir");
        let mut dir: CachedDir<String> = CachedDir::new(&root, "d");
        assert!(
            !dir.poll(|_| true, text),
            "absent and never seen: no change"
        );
        assert_eq!(dir.source_file("d", "없음").status, SourceStatus::Missing);
        std::fs::create_dir_all(root.join("d")).unwrap();
        std::fs::write(root.join("d/a.json"), "a").unwrap();
        std::fs::write(root.join("d/b.txt"), "b").unwrap();
        assert!(dir.poll(|name| name.ends_with(".json"), text));
        assert_eq!(
            dir.loaded().collect::<Vec<_>>(),
            vec![("a.json", &"a".to_string())]
        );
        assert!(!dir.poll(|name| name.ends_with(".json"), text), "unchanged");
        std::fs::remove_file(root.join("d/a.json")).unwrap();
        assert!(dir.poll(|name| name.ends_with(".json"), text), "removed");
        assert_eq!(dir.loaded().count(), 0);
        assert_eq!(dir.source_file("d", "없음").status, SourceStatus::Ok);
        std::fs::remove_dir_all(&root).unwrap();
    }
}
