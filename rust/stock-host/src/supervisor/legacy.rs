//! Retired-daemon detection.
//!
//! `ARCHITECTURE.md` §9-1 condition 4 and `PLAN.md` OPS-17: *"재부팅 뒤 구 daemon
//! 자동 기동 = FAIL"*. Two independent questions are asked, because a machine
//! can fail either one on its own:
//!
//! 1. is a retired Python daemon running **right now** (process scan);
//! 2. is one wired to start itself again (autostart scan over the Startup
//!    folder and the Task Scheduler store).
//!
//! Neither question may be answered "no" from evidence that was not read. A
//! process that refused inspection and a store that could not be enumerated
//! both leave the scan incomplete, and an incomplete scan refuses the boot
//! ([`LegacyScan::is_fail`]).
//!
//! Neither question is answered by image name alone. Killing or refusing on
//! `python.exe` is exactly the unconditional sweep `stock_runtime::reaper`
//! forbids, and the desk boot shortcut (`stock_desk.py --boot`) is a legitimate
//! Python process on this machine. The judgement is therefore on the
//! **command line**, against the explicit marker list in
//! [`Config::legacy_markers`](super::config::Config::legacy_markers), and the
//! desk boot shortcut matches none of them.
//!
//! Matched command lines are never stored or published: `IMP-CODE-RULES` §9
//! keeps argument vectors out of anything an operator surface can read. Only
//! the pid, the image name and the marker that matched are reported.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::attestation::{self, Attestation, FileIdentity, SealedFile};
use super::config::Config;
use super::os;

/// A running process whose command line carries a retired-daemon marker.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct LegacyProcess {
    /// Operating-system process id.
    pub pid: u32,
    /// Base image name.
    pub image: String,
    /// Which configured marker matched.
    pub marker: String,
}

/// A process that looks like an interpreter but would not answer.
///
/// Unresolved evidence, not a pass: nothing here says the process is *not* a
/// retired daemon, so `PLAN.md` OPS-17's *"재부팅 뒤 구 daemon 자동 기동 =
/// FAIL"* cannot be discharged while one exists. The operator resolves it the
/// same way either answer would be acted on — stop the process, run the
/// supervisor with rights that can read its command line, or narrow
/// [`Config::legacy_process_images`](super::config::Config::legacy_process_images)
/// so the image is not inspected at all.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct LegacyCandidate {
    /// Operating-system process id.
    pub pid: u32,
    /// Base image name.
    pub image: String,
    /// Why the command line could not be read.
    pub error: String,
}

/// An autostart entry that would bring a retired daemon back.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct LegacyAutostart {
    /// Entry path inside a scanned autostart directory.
    pub path: PathBuf,
    /// Which configured marker matched.
    pub marker: String,
}

/// How an administrator's seal was judged against this scan.
///
/// Published as `legacy.attested` so an operator can tell the three cases
/// apart: nothing needed sealing, a seal accounted for what could not be read,
/// or a seal exists and no longer applies.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(tag = "status", rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Attested {
    /// Every definition was read directly; no seal was consulted.
    #[default]
    NotNeeded,
    /// The seal accounts for exactly the definitions this account was refused.
    Matched {
        /// The sealed document that was read.
        path: PathBuf,
        /// When the administrator sealed it, Unix nanoseconds.
        attested_at_ns: i64,
        /// How many refused definitions it accounted for.
        files: usize,
    },
    /// Definitions were refused and no seal has been taken.
    Absent {
        /// Where `stockctl legacy-attest` would write one.
        path: PathBuf,
        /// How many definitions went unread.
        files: usize,
    },
    /// A seal exists and does not account for what this scan observed.
    Mismatch {
        /// Why it does not apply.
        reason: String,
    },
}

/// Result of one scan.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
pub struct LegacyScan {
    /// Confirmed retired daemons. Non-empty is a FAIL.
    pub daemons: Vec<LegacyProcess>,
    /// Interpreters whose command line could not be read. Non-empty is
    /// unresolved evidence, and therefore not green.
    pub candidates: Vec<LegacyCandidate>,
    /// Autostart entries carrying a marker. Non-empty is a FAIL.
    pub autostart: Vec<LegacyAutostart>,
    /// Autostart stores that were scanned, including the scheduled-task store.
    pub autostart_dirs: Vec<PathBuf>,
    /// How the administrator's seal was judged, when the scheduled-task store
    /// was part of this scan's surface.
    pub attested: Attested,
    /// Scan failures, verbatim. Non-empty means a store was not enumerated, so
    /// the scan is incomplete and therefore not green.
    pub errors: Vec<String>,
}

impl LegacyScan {
    /// Whether any part of the machine went unobserved.
    ///
    /// An interpreter that refused inspection and an autostart store that could
    /// not be enumerated are the same fact: this scan cannot say a retired
    /// daemon is absent. `stockctl health` publishes it as
    /// `legacy_scan_incomplete`.
    pub fn is_incomplete(&self) -> bool {
        !self.candidates.is_empty() || !self.errors.is_empty()
    }

    /// Whether the scan refuses a boot.
    ///
    /// Unknown is not green (`GPT-AUTO-CHECK-0056` P0-6): a boot that proceeded
    /// on an incomplete scan would publish `SERVING` while the one question
    /// stage 95 asks — is a retired daemon running or wired to return — has no
    /// answer.
    pub fn is_fail(&self) -> bool {
        !self.daemons.is_empty() || !self.autostart.is_empty() || self.is_incomplete()
    }

    /// One line naming why, for an operator.
    pub fn refusal(&self) -> String {
        let processes = self
            .daemons
            .iter()
            .map(|d| format!("pid {} {} matches {}", d.pid, d.image, d.marker))
            .collect::<Vec<_>>();
        let autostart = self
            .autostart
            .iter()
            .map(|a| format!("{} matches {}", a.path.display(), a.marker))
            .collect::<Vec<_>>();
        let unresolved = self
            .candidates
            .iter()
            .map(|c| format!("pid {} {} unreadable: {}", c.pid, c.image, c.error))
            .chain(self.errors.iter().cloned())
            .collect::<Vec<_>>();
        format!(
            "legacy trading daemons must be retired and their absence observed before the \
             platform starts: daemons [{}] autostart [{}] unresolved [{}]",
            processes.join("; "),
            autostart.join("; "),
            unresolved.join("; ")
        )
    }
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty()
        && haystack.len() >= needle.len()
        && haystack.windows(needle.len()).any(|w| w == needle)
}

/// A `.lnk` stores its arguments as UTF-16, a `.cmd` as bytes. Both encodings
/// are searched so neither file type needs a format parser.
fn file_carries(bytes: &[u8], marker: &str) -> bool {
    if contains(bytes, marker.as_bytes()) {
        return true;
    }
    let wide: Vec<u8> = marker
        .encode_utf16()
        .flat_map(|unit| unit.to_le_bytes())
        .collect();
    contains(bytes, &wide)
}

/// Per-user Startup folder, when the environment names one.
///
/// An environment without `APPDATA` does not have an empty Startup folder; it
/// has one this process cannot locate, which is recorded rather than skipped.
fn default_autostart_dirs(scan: &mut LegacyScan) -> Vec<PathBuf> {
    match std::env::var_os("APPDATA") {
        Some(appdata) => vec![
            PathBuf::from(appdata)
                .join("Microsoft")
                .join("Windows")
                .join("Start Menu")
                .join("Programs")
                .join("Startup"),
        ],
        None => {
            scan.errors
                .push("startup folder: APPDATA is not set, so it was not located".to_string());
            Vec::new()
        }
    }
}

/// Where Task Scheduler stores one XML definition per registered task.
///
/// This is the store, not a query tool: reading it is how the scheduled-task
/// half of OPS-17's autostart question is answered without spawning
/// `schtasks`/PowerShell. `legacy_task_store` names it explicitly for a test
/// platform or an unusual installation; otherwise it is this machine's own.
///
/// On a default Windows installation some definitions are readable only with
/// administrator rights, and a denial is never read as "no task found": the
/// definition is either accounted for by an administrator's seal
/// ([`super::attestation`]) or recorded as a scan error, which
/// [`LegacyScan::is_fail`] refuses.
pub fn task_store_path(config: &Config) -> Option<PathBuf> {
    config.legacy_task_store.clone().or_else(|| {
        std::env::var_os("SystemRoot")
            .map(|root| PathBuf::from(root).join("System32").join("Tasks"))
    })
}

fn task_store(config: &Config, scan: &mut LegacyScan) -> Option<PathBuf> {
    let located = task_store_path(config);
    if located.is_none() {
        scan.errors.push(
            "scheduled tasks: SystemRoot is not set, so the task store was not located".to_string(),
        );
    }
    located
}

/// Autostart entries larger than this are not read into memory.
const AUTOSTART_FILE_LIMIT: u64 = 1024 * 1024;

/// Task folders nest one directory per Task Scheduler folder.
const TASK_STORE_DEPTH: usize = 8;

/// Upper bound on files read from the task store in one scan, so a supervisor
/// tick stays finite whatever the machine holds.
const TASK_STORE_ENTRIES: usize = 4096;

/// One pass over the scheduled-task store.
///
/// Three outcomes are kept apart on purpose. A definition whose bytes were read
/// has a verdict. A definition whose bytes were refused has only the identity
/// the directory enumeration gave, and is the one thing an administrator's seal
/// may account for. Anything else — a directory that would not enumerate, a
/// definition past an inspection bound, a last-write time the OS would not
/// state — is an error no seal can cover, because the store itself went
/// unobserved there.
#[derive(Debug, Default)]
pub struct TaskStoreWalk {
    /// Definitions whose bytes were read, sealed-document shaped.
    pub read: Vec<SealedFile>,
    /// Definitions whose bytes were refused.
    pub unreadable: Vec<FileIdentity>,
    /// Parts of the store that went unobserved.
    pub errors: Vec<String>,
}

/// Walks the scheduled-task store once.
///
/// Task definitions have no file extension and sit under one directory per task
/// folder, so unlike [`scan_autostart`] this walk is recursive and inspects
/// every regular file it finds. A missing store is an error: a store that
/// cannot be enumerated is unknown, never empty.
pub fn walk_task_store(root: &Path, markers: &[String]) -> TaskStoreWalk {
    let mut walk = TaskStoreWalk::default();
    let mut pending = vec![(root.to_path_buf(), 0_usize)];
    let mut seen = 0_usize;
    while let Some((directory, depth)) = pending.pop() {
        let entries = match std::fs::read_dir(&directory) {
            Ok(entries) => entries,
            Err(error) => {
                walk.errors
                    .push(format!("scheduled tasks {}: {error}", directory.display()));
                continue;
            }
        };
        for entry in entries {
            let entry = match entry {
                Ok(entry) => entry,
                Err(error) => {
                    walk.errors
                        .push(format!("scheduled tasks {}: {error}", directory.display()));
                    continue;
                }
            };
            let path = entry.path();
            // Answered from the enumeration data rather than by opening the
            // file, which is why it is available on exactly the definitions
            // whose bytes are refused.
            let metadata = match entry.metadata() {
                Ok(metadata) => metadata,
                Err(error) => {
                    walk.errors
                        .push(format!("scheduled tasks {}: {error}", path.display()));
                    continue;
                }
            };
            if metadata.is_dir() {
                if depth + 1 > TASK_STORE_DEPTH {
                    walk.errors.push(format!(
                        "scheduled tasks {}: nested deeper than {TASK_STORE_DEPTH}",
                        path.display()
                    ));
                    continue;
                }
                pending.push((path, depth + 1));
                continue;
            }
            if !metadata.is_file() {
                continue;
            }
            seen += 1;
            if seen > TASK_STORE_ENTRIES {
                walk.errors.push(format!(
                    "scheduled tasks {}: more than {TASK_STORE_ENTRIES} definitions; the scan \
                     stopped before reading them all",
                    root.display()
                ));
                return walk;
            }
            if metadata.len() > AUTOSTART_FILE_LIMIT {
                walk.errors.push(format!(
                    "scheduled tasks {}: exceeds the inspection bound",
                    path.display()
                ));
                continue;
            }
            let modified_unix_ns = match modified_unix_ns(&metadata) {
                Some(modified) => modified,
                None => {
                    walk.errors.push(format!(
                        "scheduled tasks {}: the OS would not state a last-write time",
                        path.display()
                    ));
                    continue;
                }
            };
            let identity = FileIdentity {
                path: path.clone(),
                size_bytes: metadata.len(),
                modified_unix_ns,
            };
            let bytes = match std::fs::read(&path) {
                Ok(bytes) => bytes,
                // Not an error and not a pass: this is the definition an
                // administrator's seal may account for.
                Err(_) => {
                    walk.unreadable.push(identity);
                    continue;
                }
            };
            walk.read.push(SealedFile {
                path,
                size_bytes: identity.size_bytes,
                modified_unix_ns,
                sha256: hex::encode(Sha256::digest(&bytes)),
                marker: markers
                    .iter()
                    .find(|marker| file_carries(&bytes, marker))
                    .cloned(),
            });
        }
    }
    walk
}

/// Last write time in Unix nanoseconds, or `None` when the OS would not answer
/// or the answer does not fit. Sealing binds this value, so an unstated one
/// must fail rather than default.
fn modified_unix_ns(metadata: &std::fs::Metadata) -> Option<i64> {
    let modified = metadata.modified().ok()?;
    let since = modified.duration_since(std::time::UNIX_EPOCH).ok()?;
    i64::try_from(since.as_nanos()).ok()
}

/// What the scheduled-task store says, for whoever is asking.
///
/// The supervisor's scan and the cold-boot inventory both answer OPS-17's
/// scheduled-task question through this one function, so a platform started by
/// hand cannot be asked a weaker question than one started by `stockctl`.
pub struct TaskStoreObservation {
    /// Definitions carrying a retired-daemon marker, read or sealed. FAIL.
    pub autostart: Vec<LegacyAutostart>,
    /// Parts of the store that went unobserved and no seal accounts for.
    pub errors: Vec<String>,
    /// How the seal was judged.
    pub attested: Attested,
}

/// Observes `store`, consulting the seal in `state_dir` for whatever this
/// account was refused.
pub fn observe_task_store(
    store: &Path,
    markers: &[String],
    state_dir: &Path,
) -> TaskStoreObservation {
    let walk = walk_task_store(store, markers);
    let mut autostart: Vec<LegacyAutostart> = walk
        .read
        .iter()
        .filter_map(|file| {
            file.marker.as_ref().map(|marker| LegacyAutostart {
                path: file.path.clone(),
                marker: marker.clone(),
            })
        })
        .collect();
    let mut errors = walk.errors;
    if walk.unreadable.is_empty() {
        return TaskStoreObservation {
            autostart,
            errors,
            attested: Attested::NotNeeded,
        };
    }
    let seal = match attestation::read(state_dir) {
        Ok(Some(seal)) => seal,
        Ok(None) => {
            errors.push(format!(
                "scheduled tasks {}: {} definitions could not be read and {} does not exist; \
                 run `stockctl legacy-attest` once as an administrator",
                store.display(),
                walk.unreadable.len(),
                attestation::path(state_dir).display()
            ));
            return TaskStoreObservation {
                autostart,
                errors,
                attested: Attested::Absent {
                    path: attestation::path(state_dir),
                    files: walk.unreadable.len(),
                },
            };
        }
        Err(reason) => {
            errors.push(format!("scheduled tasks {}: {reason}", store.display()));
            return TaskStoreObservation {
                autostart,
                errors,
                attested: Attested::Mismatch { reason },
            };
        }
    };
    match seal.accounts_for(store, markers, &walk.unreadable) {
        Ok(accounted) => {
            // A sealed verdict that found a marker is published as the autostart
            // entry it is: the administrator read those bytes, so the answer is
            // known and it is a refusal, not an unknown.
            for file in accounted {
                if let Some(marker) = &file.marker {
                    autostart.push(LegacyAutostart {
                        path: file.path.clone(),
                        marker: marker.clone(),
                    });
                }
            }
            TaskStoreObservation {
                autostart,
                errors,
                attested: Attested::Matched {
                    path: attestation::path(state_dir),
                    attested_at_ns: seal.attested_at_ns,
                    files: walk.unreadable.len(),
                },
            }
        }
        Err(reason) => {
            errors.push(format!("scheduled tasks {}: {reason}", store.display()));
            TaskStoreObservation {
                autostart,
                errors,
                attested: Attested::Mismatch { reason },
            }
        }
    }
}

/// Reads every definition in `store` and seals what it read.
///
/// # Errors
///
/// One line naming how many definitions this process could not read, and the
/// first of them. Sealing a partial account would be the hidden allow list this
/// whole mechanism exists to avoid, so any refusal fails the whole operation.
pub fn seal_task_store(
    store: &Path,
    markers: &[String],
    now_ns: i64,
) -> Result<Attestation, String> {
    let walk = walk_task_store(store, markers);
    if !walk.errors.is_empty() {
        return Err(format!(
            "{} part(s) of {} went unobserved, so no seal was written: {}",
            walk.errors.len(),
            store.display(),
            walk.errors.join("; ")
        ));
    }
    if !walk.unreadable.is_empty() {
        let named: Vec<String> = walk
            .unreadable
            .iter()
            .take(5)
            .map(|file| file.path.display().to_string())
            .collect();
        return Err(format!(
            "{} of {} definition(s) under {} could not be read, so no seal was written; run this \
             as an administrator. First: {}",
            walk.unreadable.len(),
            walk.unreadable.len() + walk.read.len(),
            store.display(),
            named.join("; ")
        ));
    }
    Ok(Attestation::seal(store, markers, walk.read, now_ns))
}

fn scan_autostart(directory: &Path, markers: &[String], scan: &mut LegacyScan) {
    let entries = match std::fs::read_dir(directory) {
        Ok(entries) => entries,
        // An absent Startup folder is the normal case on a clean machine.
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return,
        Err(error) => {
            scan.errors
                .push(format!("autostart {}: {error}", directory.display()));
            return;
        }
    };
    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(error) => {
                scan.errors
                    .push(format!("autostart {}: {error}", directory.display()));
                continue;
            }
        };
        let path = entry.path();
        let extension = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        if !matches!(extension.as_str(), "lnk" | "cmd" | "bat") {
            continue;
        }
        match entry.metadata() {
            Ok(metadata) if metadata.len() > AUTOSTART_FILE_LIMIT => continue,
            Ok(_) => {}
            Err(error) => {
                scan.errors
                    .push(format!("autostart {}: {error}", path.display()));
                continue;
            }
        }
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(error) => {
                scan.errors
                    .push(format!("autostart {}: {error}", path.display()));
                continue;
            }
        };
        for marker in markers {
            if file_carries(&bytes, marker) {
                scan.autostart.push(LegacyAutostart {
                    path: path.clone(),
                    marker: marker.clone(),
                });
                break;
            }
        }
    }
}

/// Scans processes and autostart directories once.
///
/// `state_dir` is where the administrator's seal lives; it is consulted only
/// for definitions this account is refused, and only through
/// [`observe_task_store`].
///
/// Never fails: an unreadable process or directory becomes a recorded error, so
/// a partial scan still reports the daemons it did find.
pub fn scan(config: &Config, state_dir: &Path) -> LegacyScan {
    let mut scan = LegacyScan::default();
    let me = std::process::id();
    match os::enumerate() {
        Ok(processes) => {
            for process in processes {
                let image = process.image.to_ascii_lowercase();
                if process.pid == me
                    || !config
                        .legacy_process_images
                        .iter()
                        .any(|prefix| image.starts_with(&prefix.to_ascii_lowercase()))
                {
                    continue;
                }
                match os::command_line(process.pid) {
                    Ok(line) => {
                        if let Some(marker) =
                            config.legacy_markers.iter().find(|m| line.contains(*m))
                        {
                            scan.daemons.push(LegacyProcess {
                                pid: process.pid,
                                image: process.image,
                                marker: marker.clone(),
                            });
                        }
                    }
                    // Already exited between enumeration and query: not a candidate.
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                    // A process that has since exited cannot be a running daemon, whatever
                    // the query said: the kernel tears its command line down before the
                    // process object goes away, so "this pid is gone" is the stronger fact.
                    Err(_) if matches!(os::identity(process.pid), Ok(os::Identity::Gone)) => {}
                    Err(error) => scan.candidates.push(LegacyCandidate {
                        pid: process.pid,
                        image: process.image,
                        error: error.to_string(),
                    }),
                }
            }
        }
        Err(error) => scan.errors.push(format!("process enumeration: {error}")),
    }
    // An explicit `legacy_autostart_dirs` relocates the Startup-folder half of
    // the scan and nothing else: the scheduled-task store is observed on every
    // scan whatever the configuration says (`GPT-AUTO-CHECK-0059` P0-2 — a
    // mandatory observation must not be suppressible by an optional override;
    // `legacy_task_store` may relocate it for a test platform, never skip it).
    // `autostart_dirs` publishes exactly what was looked at.
    let declared = !config.legacy_autostart_dirs.is_empty();
    let mut directories = if declared {
        config.legacy_autostart_dirs.clone()
    } else {
        default_autostart_dirs(&mut scan)
    };
    for directory in &directories {
        scan_autostart(directory, &config.legacy_markers, &mut scan);
    }
    if let Some(tasks) = task_store(config, &mut scan) {
        let observed = observe_task_store(&tasks, &config.legacy_markers, state_dir);
        scan.autostart.extend(observed.autostart);
        scan.errors.extend(observed.errors);
        scan.attested = observed.attested;
        directories.push(tasks);
    }
    scan.autostart_dirs = directories;
    scan
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A temporary directory that cleans itself up.
    struct Temp(PathBuf);
    impl Temp {
        fn new(tag: &str) -> Temp {
            use std::sync::atomic::{AtomicU64, Ordering};
            static NEXT: AtomicU64 = AtomicU64::new(0);
            let path = std::env::temp_dir().join(format!(
                "legacy-{tag}-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            std::fs::create_dir_all(&path).unwrap();
            Temp(path)
        }
    }
    impl Drop for Temp {
        fn drop(&mut self) {
            assert_eq!(self.0.parent(), Some(std::env::temp_dir().as_path()));
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// One store observation in the shape the supervisor publishes it, so the
    /// same `is_incomplete`/`is_fail` rules are what these tests assert.
    fn observation(store: &Path, markers: &[String], state_dir: &Path) -> LegacyScan {
        let observed = observe_task_store(store, markers, state_dir);
        LegacyScan {
            autostart: observed.autostart,
            errors: observed.errors,
            attested: observed.attested,
            autostart_dirs: vec![store.to_path_buf()],
            ..LegacyScan::default()
        }
    }

    /// `GPT-AUTO-CHECK-0056` P0-6: unknown evidence may not coexist with a
    /// green boot. Both shapes of unknown — a process that refused inspection
    /// and a store that could not be enumerated — are a refusal, and the
    /// refusal names them.
    #[test]
    fn unresolved_candidates_and_scan_errors_are_not_green() {
        let clean = LegacyScan::default();
        assert!(!clean.is_fail());
        assert!(!clean.is_incomplete());

        let mut unreadable_process = LegacyScan::default();
        unreadable_process.candidates.push(LegacyCandidate {
            pid: 4242,
            image: "python.exe".to_string(),
            error: "Access is denied. (os error 5)".to_string(),
        });
        assert!(unreadable_process.is_incomplete());
        assert!(
            unreadable_process.is_fail(),
            "an interpreter that refused inspection is not an interpreter that was cleared"
        );
        let refusal = unreadable_process.refusal();
        assert!(refusal.contains("pid 4242"), "{refusal}");
        assert!(refusal.contains("unresolved"), "{refusal}");

        let mut unreadable_store = LegacyScan::default();
        unreadable_store
            .errors
            .push("scheduled tasks C:\\Windows\\System32\\Tasks: Access is denied.".to_string());
        assert!(unreadable_store.is_incomplete());
        assert!(unreadable_store.is_fail());
        assert!(
            unreadable_store.refusal().contains("scheduled tasks"),
            "{}",
            unreadable_store.refusal()
        );
    }

    /// The scheduled-task store is read as a store, not queried through a tool:
    /// a marker inside a nested task definition is found in either encoding.
    #[test]
    fn the_scheduled_task_store_is_walked_and_its_markers_are_observed() {
        let temp = Temp::new("tasks");
        let state = Temp::new("tasks-state");
        let markers = Config::default().legacy_markers;
        let empty = observation(&temp.0, &markers, &state.0);
        assert!(empty.errors.is_empty(), "{empty:?}");
        assert!(empty.autostart.is_empty(), "{empty:?}");
        assert_eq!(empty.attested, Attested::NotNeeded);

        // Task Scheduler nests one directory per task folder and stores each
        // definition as an extension-less UTF-16 XML document.
        let folder = temp.0.join("Stockbot");
        std::fs::create_dir(&folder).unwrap();
        let definition: Vec<u8> =
            "<Task><Exec><Arguments>-m stockbot.app.runner</Arguments></Exec></Task>"
                .encode_utf16()
                .flat_map(u16::to_le_bytes)
                .collect();
        std::fs::write(folder.join("Resume Runner"), &definition).unwrap();
        std::fs::write(
            temp.0.join("Desk Boot"),
            b"<Task><Exec><Arguments>stock_desk.py --boot</Arguments></Exec></Task>".as_slice(),
        )
        .unwrap();

        let scan = observation(&temp.0, &markers, &state.0);
        assert!(scan.errors.is_empty(), "{scan:?}");
        assert_eq!(scan.autostart.len(), 1, "{scan:?}");
        assert_eq!(scan.autostart[0].marker, "stockbot.app.runner");
        assert!(scan.autostart[0].path.ends_with("Resume Runner"));
        assert!(scan.is_fail());
    }

    /// A store this account cannot enumerate — which is the default Windows
    /// permission on `%SystemRoot%\System32\Tasks` — is unknown, never empty,
    /// and no seal covers it: enumerating the store IS the observation.
    #[test]
    fn an_unreadable_task_store_is_recorded_as_incomplete_not_as_empty() {
        let temp = Temp::new("tasks-missing");
        let state = Temp::new("tasks-missing-state");
        let absent = temp.0.join("never-installed");
        let scan = observation(&absent, &Config::default().legacy_markers, &state.0);
        assert_eq!(scan.autostart.len(), 0);
        assert_eq!(scan.errors.len(), 1, "{scan:?}");
        assert!(scan.errors[0].starts_with("scheduled tasks "), "{scan:?}");
        assert_eq!(scan.attested, Attested::NotNeeded, "{scan:?}");
        assert!(scan.is_incomplete());
        assert!(scan.is_fail());

        // Sealing this store is refused for the same reason.
        let refused = seal_task_store(&absent, &Config::default().legacy_markers, 1)
            .expect_err("an unenumerable store cannot be sealed");
        assert!(refused.contains("went unobserved"), "{refused}");
    }

    /// The default scan surface includes this machine's own task store, so the
    /// question is asked everywhere rather than only where a configuration
    /// names one. The walk itself is exercised against an isolated store: a
    /// unit test does not read `%SystemRoot%\System32\Tasks`. Only Windows
    /// names `SystemRoot`, so the default half is asserted there; the
    /// configured store is honoured on every platform.
    #[test]
    fn the_default_scan_surface_includes_the_scheduled_task_store() {
        #[cfg(windows)]
        {
            let store =
                task_store_path(&Config::default()).expect("Windows always names SystemRoot");
            assert!(store.ends_with(Path::new("System32/Tasks")), "{store:?}");
        }

        let temp = Temp::new("tasks-surface");
        let state = Temp::new("tasks-surface-state");
        let config = Config {
            legacy_task_store: Some(temp.0.clone()),
            ..Config::default()
        };
        assert_eq!(task_store_path(&config), Some(temp.0.clone()));
        let observed = scan(&config, &state.0);
        assert!(observed.autostart_dirs.contains(&temp.0), "{observed:?}");
        assert_eq!(observed.attested, Attested::NotNeeded, "{observed:?}");
    }

    /// A file this process cannot open, produced without administrator rights
    /// by holding it with no sharing — the same shape as a scheduler-owned
    /// definition, which is a read refusal on a file the enumeration still
    /// describes.
    ///
    /// The returned handle IS the refusal: dropping it makes the file readable
    /// again, which is how these tests move between the two states.
    #[cfg(windows)]
    #[must_use]
    fn make_unreadable(path: &Path) -> std::fs::File {
        use std::os::windows::fs::OpenOptionsExt;
        std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(path)
            .expect("the definition exists")
    }

    /// `GPT-AUTO-CHECK-0056` P0-6 with the owner's decision of 2026-09-23: a
    /// definition this account cannot read is observed only through an
    /// administrator's seal, and the seal covers exactly what it sealed.
    #[cfg(windows)]
    #[test]
    fn attestation_matches_only_the_sealed_unreadable_set() {
        let store = Temp::new("tasks-attested");
        let state = Temp::new("tasks-attested-state");
        let markers = Config::default().legacy_markers;
        let folder = store.0.join("Microsoft");
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(
            store.0.join("Desk Boot"),
            b"<Task>stock_desk.py --boot</Task>",
        )
        .unwrap();
        std::fs::write(folder.join("Windows Update"), b"<Task>usoclient</Task>").unwrap();

        // An administrator reads everything and seals it.
        let sealed = seal_task_store(&store.0, &markers, 7).expect("every definition was readable");
        assert_eq!(sealed.files.len(), 2, "{sealed:?}");
        assert!(sealed.files.iter().all(|file| file.marker.is_none()));
        attestation::write(&state.0, &sealed).unwrap();

        // An ordinary account is refused one of them; the seal accounts for it.
        let refused = make_unreadable(&folder.join("Windows Update"));
        let observed = observation(&store.0, &markers, &state.0);
        assert!(observed.errors.is_empty(), "{observed:?}");
        assert!(!observed.is_incomplete(), "{observed:?}");
        assert!(!observed.is_fail(), "{observed:?}");
        assert_eq!(
            observed.attested,
            Attested::Matched {
                path: attestation::path(&state.0),
                attested_at_ns: 7,
                files: 1,
            },
            "{observed:?}"
        );

        // A definition that arrives afterwards is not in the seal.
        std::fs::write(folder.join("New Task"), b"<Task>whatever</Task>").unwrap();
        let also_refused = make_unreadable(&folder.join("New Task"));
        let grown = observation(&store.0, &markers, &state.0);
        assert!(grown.is_incomplete(), "{grown:?}");
        assert!(
            matches!(grown.attested, Attested::Mismatch { .. }),
            "{grown:?}"
        );
        assert!(
            grown.errors.iter().any(|error| error.contains("New Task")),
            "{grown:?}"
        );
        drop(also_refused);
        std::fs::remove_file(folder.join("New Task")).unwrap();

        // A sealed definition whose bytes changed is not the definition sealed.
        drop(refused);
        std::fs::write(
            folder.join("Windows Update"),
            b"<Task>usoclient /Serviced</Task>",
        )
        .unwrap();
        let refused = make_unreadable(&folder.join("Windows Update"));
        let serviced = observation(&store.0, &markers, &state.0);
        assert!(serviced.is_incomplete(), "{serviced:?}");
        assert!(
            serviced
                .errors
                .iter()
                .any(|error| error.contains("Windows Update")),
            "{serviced:?}"
        );
        drop(refused);

        // A seal whose document was edited is refused outright.
        let mut tampered = sealed.clone();
        tampered.files[0].modified_unix_ns += 1;
        attestation::write(&state.0, &tampered).unwrap();
        let refused = make_unreadable(&folder.join("Windows Update"));
        let broken = observation(&store.0, &markers, &state.0);
        assert!(broken.is_incomplete(), "{broken:?}");
        assert!(
            broken
                .errors
                .iter()
                .any(|error| error.contains("seal digest")),
            "{broken:?}"
        );
        drop(refused);

        // A seal whose verdict found a marker refuses the boot: the bytes were
        // read once, the answer is known, and the answer is a retired daemon.
        std::fs::write(
            folder.join("Windows Update"),
            b"<Task><Arguments>-m stockbot.app.runner</Arguments></Task>",
        )
        .unwrap();
        let carrying = seal_task_store(&store.0, &markers, 9).unwrap();
        attestation::write(&state.0, &carrying).unwrap();
        let refused = make_unreadable(&folder.join("Windows Update"));
        let marked = observation(&store.0, &markers, &state.0);
        assert!(!marked.is_incomplete(), "{marked:?}");
        assert!(marked.is_fail(), "{marked:?}");
        assert_eq!(marked.autostart.len(), 1, "{marked:?}");
        assert_eq!(marked.autostart[0].marker, "stockbot.app.runner");
        drop(refused);

        // No seal at all, with something unread, is the original refusal.
        std::fs::remove_file(attestation::path(&state.0)).unwrap();
        let refused = make_unreadable(&folder.join("Windows Update"));
        let bare = observation(&store.0, &markers, &state.0);
        assert!(bare.is_incomplete(), "{bare:?}");
        assert_eq!(
            bare.attested,
            Attested::Absent {
                path: attestation::path(&state.0),
                files: 1,
            },
            "{bare:?}"
        );
        assert!(
            bare.errors
                .iter()
                .any(|error| error.contains("legacy-attest")),
            "{bare:?}"
        );
        drop(refused);
    }

    /// Sealing is all-or-nothing: one definition this process cannot read and
    /// no document is written.
    #[cfg(windows)]
    #[test]
    fn legacy_attest_refuses_when_any_file_is_unreadable() {
        let store = Temp::new("tasks-seal-refused");
        let markers = Config::default().legacy_markers;
        std::fs::write(store.0.join("Readable"), b"<Task/>").unwrap();
        std::fs::write(store.0.join("Held"), b"<Task/>").unwrap();
        let held = make_unreadable(&store.0.join("Held"));
        let refused =
            seal_task_store(&store.0, &markers, 1).expect_err("a partial account is not a seal");
        assert!(refused.contains("1 of 2 definition(s)"), "{refused}");
        assert!(refused.contains("Held"), "{refused}");
        assert!(refused.contains("administrator"), "{refused}");
        drop(held);
        let sealed = seal_task_store(&store.0, &markers, 1).expect("all readable now");
        assert_eq!(sealed.files.len(), 2);
    }

    #[test]
    fn default_markers_name_the_retired_daemons_and_not_the_desk_boot() {
        let config = Config::default();
        for marker in [
            "stockbot.app.runner",
            "stock_analysis_worker",
            "us_shadow_runner",
            "us_order_runner",
        ] {
            assert!(
                config.legacy_markers.iter().any(|m| m == marker),
                "{marker} must be refused"
            );
        }
        assert!(
            !config
                .legacy_markers
                .iter()
                .any(|m| m.contains("stock_desk")),
            "the desk boot shortcut is not a trading daemon"
        );
        assert!(
            !config
                .legacy_markers
                .iter()
                .any(|m| "python.exe -m stock_desk --boot".contains(m.as_str())),
            "a desk boot command line must not match any marker"
        );
    }

    #[test]
    fn markers_are_found_in_both_byte_and_utf16_payloads() {
        let ansi = b"python -m stockbot.app.runner --live".to_vec();
        assert!(file_carries(&ansi, "stockbot.app.runner"));
        let wide: Vec<u8> = "C:\\py.exe -m stockbot.app.runner"
            .encode_utf16()
            .flat_map(|u| u.to_le_bytes())
            .collect();
        assert!(file_carries(&wide, "stockbot.app.runner"));
        assert!(!file_carries(&ansi, "us_order_runner"));
        let desk: Vec<u8> = "pythonw.exe stock_desk.py --boot"
            .encode_utf16()
            .flat_map(|u| u.to_le_bytes())
            .collect();
        for marker in Config::default().legacy_markers {
            assert!(!file_carries(&desk, &marker), "desk boot matched {marker}");
        }
    }
}
