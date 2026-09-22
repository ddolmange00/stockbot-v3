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
/// `schtasks`/PowerShell. On a default Windows installation the directory is
/// readable only with administrator rights, and the denial is recorded as a
/// scan error — an unobservable store leaves the scan incomplete, which
/// [`LegacyScan::is_fail`] refuses, rather than passing as "no task found".
fn task_store(scan: &mut LegacyScan) -> Option<PathBuf> {
    match std::env::var_os("SystemRoot") {
        Some(root) => Some(PathBuf::from(root).join("System32").join("Tasks")),
        None => {
            scan.errors.push(
                "scheduled tasks: SystemRoot is not set, so the task store was not located"
                    .to_string(),
            );
            None
        }
    }
}

/// Autostart entries larger than this are not read into memory.
const AUTOSTART_FILE_LIMIT: u64 = 1024 * 1024;

/// Task folders nest one directory per Task Scheduler folder.
const TASK_STORE_DEPTH: usize = 8;

/// Upper bound on files read from the task store in one scan, so a supervisor
/// tick stays finite whatever the machine holds.
const TASK_STORE_ENTRIES: usize = 4096;

/// Walks the scheduled-task store, recording every marker it carries and every
/// part of it that could not be read.
///
/// Task definitions have no file extension and sit under one directory per task
/// folder, so unlike [`scan_autostart`] this walk is recursive and reads every
/// regular file it finds. Each refusal — including a missing store — becomes an
/// error entry: a store that cannot be enumerated is unknown, never empty.
fn scan_task_store(root: &Path, markers: &[String], scan: &mut LegacyScan) {
    let mut pending = vec![(root.to_path_buf(), 0_usize)];
    let mut read = 0_usize;
    while let Some((directory, depth)) = pending.pop() {
        let entries = match std::fs::read_dir(&directory) {
            Ok(entries) => entries,
            Err(error) => {
                scan.errors
                    .push(format!("scheduled tasks {}: {error}", directory.display()));
                continue;
            }
        };
        for entry in entries {
            let entry = match entry {
                Ok(entry) => entry,
                Err(error) => {
                    scan.errors
                        .push(format!("scheduled tasks {}: {error}", directory.display()));
                    continue;
                }
            };
            let path = entry.path();
            let metadata = match entry.metadata() {
                Ok(metadata) => metadata,
                Err(error) => {
                    scan.errors
                        .push(format!("scheduled tasks {}: {error}", path.display()));
                    continue;
                }
            };
            if metadata.is_dir() {
                if depth + 1 > TASK_STORE_DEPTH {
                    scan.errors.push(format!(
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
            read += 1;
            if read > TASK_STORE_ENTRIES {
                scan.errors.push(format!(
                    "scheduled tasks {}: more than {TASK_STORE_ENTRIES} definitions; the scan \
                     stopped before reading them all",
                    root.display()
                ));
                return;
            }
            if metadata.len() > AUTOSTART_FILE_LIMIT {
                scan.errors.push(format!(
                    "scheduled tasks {}: exceeds the inspection bound",
                    path.display()
                ));
                continue;
            }
            let bytes = match std::fs::read(&path) {
                Ok(bytes) => bytes,
                Err(error) => {
                    scan.errors
                        .push(format!("scheduled tasks {}: {error}", path.display()));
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
/// Never fails: an unreadable process or directory becomes a recorded error, so
/// a partial scan still reports the daemons it did find.
pub fn scan(config: &Config) -> LegacyScan {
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
    // An explicit `legacy_autostart_dirs` REPLACES this machine's default
    // stores, scheduled tasks included: the list is the whole scan surface, and
    // `autostart_dirs` publishes exactly what was looked at so a reader can see
    // which stores an operator's configuration left out.
    let declared = !config.legacy_autostart_dirs.is_empty();
    let mut directories = if declared {
        config.legacy_autostart_dirs.clone()
    } else {
        default_autostart_dirs(&mut scan)
    };
    for directory in &directories {
        scan_autostart(directory, &config.legacy_markers, &mut scan);
    }
    if !declared && let Some(tasks) = task_store(&mut scan) {
        scan_task_store(&tasks, &config.legacy_markers, &mut scan);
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
        let markers = Config::default().legacy_markers;
        let mut empty = LegacyScan::default();
        scan_task_store(&temp.0, &markers, &mut empty);
        assert!(empty.errors.is_empty(), "{empty:?}");
        assert!(empty.autostart.is_empty(), "{empty:?}");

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

        let mut scan = LegacyScan::default();
        scan_task_store(&temp.0, &markers, &mut scan);
        assert!(scan.errors.is_empty(), "{scan:?}");
        assert_eq!(scan.autostart.len(), 1, "{scan:?}");
        assert_eq!(scan.autostart[0].marker, "stockbot.app.runner");
        assert!(scan.autostart[0].path.ends_with("Resume Runner"));
        assert!(scan.is_fail());
    }

    /// A store this account cannot enumerate — which is the default Windows
    /// permission on `%SystemRoot%\System32\Tasks` — is unknown, never empty.
    #[test]
    fn an_unreadable_task_store_is_recorded_as_incomplete_not_as_empty() {
        let temp = Temp::new("tasks-missing");
        let absent = temp.0.join("never-installed");
        let mut scan = LegacyScan::default();
        scan_task_store(&absent, &Config::default().legacy_markers, &mut scan);
        assert_eq!(scan.autostart.len(), 0);
        assert_eq!(scan.errors.len(), 1, "{scan:?}");
        assert!(scan.errors[0].starts_with("scheduled tasks "), "{scan:?}");
        assert!(scan.is_incomplete());
        assert!(scan.is_fail());
    }

    /// The default scan surface includes the task store, so the question is
    /// asked on every machine rather than only where a configuration names it.
    #[test]
    fn the_default_scan_surface_includes_the_scheduled_task_store() {
        let mut located = LegacyScan::default();
        let store = task_store(&mut located);
        assert!(located.errors.is_empty(), "{located:?}");
        let store = store.expect("Windows always names SystemRoot");
        assert!(store.ends_with(Path::new("System32/Tasks")), "{store:?}");
        let observed = scan(&Config::default());
        assert!(observed.autostart_dirs.contains(&store), "{observed:?}");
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
