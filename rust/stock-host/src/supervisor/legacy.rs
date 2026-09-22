//! Retired-daemon detection.
//!
//! `ARCHITECTURE.md` §9-1 condition 4 and `PLAN.md` OPS-17: *"재부팅 뒤 구 daemon
//! 자동 기동 = FAIL"*. Two independent questions are asked, because a machine
//! can fail either one on its own:
//!
//! 1. is a retired Python daemon running **right now** (process scan);
//! 2. is one wired to start itself again (autostart scan).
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
/// It is a WARN, not a FAIL: refusing to boot because some process on the
/// machine declined inspection would make the platform unstartable for a reason
/// the operator cannot act on.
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
    /// Interpreters whose command line could not be read. WARN only.
    pub candidates: Vec<LegacyCandidate>,
    /// Autostart entries carrying a marker. Non-empty is a FAIL.
    pub autostart: Vec<LegacyAutostart>,
    /// Directories that were scanned.
    pub autostart_dirs: Vec<PathBuf>,
    /// Non-fatal scan failures, verbatim.
    pub errors: Vec<String>,
}

impl LegacyScan {
    /// Whether the scan refuses a boot.
    pub fn is_fail(&self) -> bool {
        !self.daemons.is_empty() || !self.autostart.is_empty()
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
        format!(
            "legacy trading daemons must be retired before the platform starts: [{}] [{}]",
            processes.join("; "),
            autostart.join("; ")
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
fn default_autostart_dirs() -> Vec<PathBuf> {
    match std::env::var_os("APPDATA") {
        Some(appdata) => vec![
            PathBuf::from(appdata)
                .join("Microsoft")
                .join("Windows")
                .join("Start Menu")
                .join("Programs")
                .join("Startup"),
        ],
        None => Vec::new(),
    }
}

/// Autostart entries larger than this are not read into memory.
const AUTOSTART_FILE_LIMIT: u64 = 1024 * 1024;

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
    let directories = if config.legacy_autostart_dirs.is_empty() {
        default_autostart_dirs()
    } else {
        config.legacy_autostart_dirs.clone()
    };
    for directory in &directories {
        scan_autostart(directory, &config.legacy_markers, &mut scan);
    }
    scan.autostart_dirs = directories;
    scan
}

#[cfg(test)]
mod tests {
    use super::*;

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
