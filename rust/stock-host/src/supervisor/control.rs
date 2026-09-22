//! File request markers — the only channel between `stockctl <verb>` and the
//! running supervisor.
//!
//! The services speak one protocol and it is stdin/stdout
//! (`local.rs::commands`), which only their parent holds. A second `stockctl`
//! process therefore cannot talk to them at all; it talks to the supervisor.
//! That link reuses this project's existing surface pattern —
//! `stockbot/surface/surface_requests.py`, `ARCHITECTURE.md` "표면→코어 = 요청
//! 마커 파일" — instead of opening a new socket or pipe.
//!
//! The directory is `<state-dir>/control`. Markers are consumed in filename
//! order, which is issue order because the name starts with a zero-padded
//! nanosecond timestamp. A consumed marker is renamed into `control/done`, a
//! refused one into `control/rejected`; nothing is deleted, so an operator can
//! see what was asked and what was refused.

use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// What an operator asked the supervisor to do.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ControlRequest {
    /// Publish a fresh health snapshot.
    Health,
    /// Drain both services.
    Drain,
    /// Drain, settle pending work, stop both services and the supervisor.
    Stop,
}

impl ControlRequest {
    /// Stable contract string.
    pub const fn code(self) -> &'static str {
        match self {
            ControlRequest::Health => "HEALTH",
            ControlRequest::Drain => "DRAIN",
            ControlRequest::Stop => "STOP",
        }
    }
}

/// One marker file's contents.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ControlMarker {
    /// The request.
    pub request: ControlRequest,
    /// When the operator issued it, Unix nanoseconds, measured not assumed.
    pub issued_at_ns: i64,
}

/// A marker the supervisor refused to act on.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct RejectedMarker {
    /// File name inside the control directory.
    pub name: String,
    /// Why it was refused.
    pub error: String,
}

/// Largest marker the supervisor will read.
const MARKER_LIMIT: u64 = 4096;

/// `<state-dir>/control`.
pub fn directory(state_dir: &Path) -> PathBuf {
    state_dir.join("control")
}

/// Writes a marker and returns its path.
///
/// # Errors
///
/// The OS error from creating the control directory or the marker.
pub fn submit(state_dir: &Path, request: ControlRequest, now_ns: i64) -> io::Result<PathBuf> {
    let directory = directory(state_dir);
    std::fs::create_dir_all(&directory)?;
    // Timestamp first so filename order is issue order; pid and a retry counter
    // only break ties between two operators in the same nanosecond.
    for attempt in 0..64_u32 {
        let path = directory.join(format!(
            "{now_ns:020}-{}-{attempt}.json",
            std::process::id()
        ));
        let marker = ControlMarker {
            request,
            issued_at_ns: now_ns,
        };
        let body = serde_json::to_vec(&marker).map_err(io::Error::other)?;
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(mut file) => {
                use std::io::Write;
                file.write_all(&body)?;
                file.sync_all()?;
                return Ok(path);
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    }
    Err(io::Error::other("could not create a unique control marker"))
}

fn retire(path: &Path, directory: &Path, folder: &str) -> io::Result<()> {
    let target = directory.join(folder);
    std::fs::create_dir_all(&target)?;
    let name = path
        .file_name()
        .ok_or_else(|| io::Error::other("control marker has no file name"))?;
    let destination = target.join(name);
    // A retried name from an earlier run must not block the move.
    if destination.try_exists()? {
        std::fs::remove_file(&destination)?;
    }
    std::fs::rename(path, destination)
}

/// Reads and retires every pending marker, in filename order.
///
/// Markers are only ever read from `<state-dir>/control`. A directory entry
/// that is a symbolic link, a reparse point or a directory is refused without
/// being opened: following one would let a link inside the state directory
/// redirect the supervisor to a file its operator never wrote.
///
/// # Errors
///
/// The OS error from reading the control directory. Per-entry failures are
/// returned as [`RejectedMarker`], not as an error.
pub fn poll(state_dir: &Path) -> io::Result<(Vec<ControlMarker>, Vec<RejectedMarker>)> {
    let directory = directory(state_dir);
    let entries = match std::fs::read_dir(&directory) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Ok((Vec::new(), Vec::new()));
        }
        Err(error) => return Err(error),
    };
    let mut paths = Vec::new();
    for entry in entries {
        let entry = entry?;
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        paths.push(path);
    }
    paths.sort();
    let mut accepted = Vec::new();
    let mut rejected = Vec::new();
    for path in paths {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let read = (|| -> Result<ControlMarker, String> {
            // symlink_metadata does not traverse: this is the link itself.
            let metadata =
                std::fs::symlink_metadata(&path).map_err(|error| format!("stat: {error}"))?;
            if metadata.file_type().is_symlink() || !metadata.file_type().is_file() {
                return Err(
                    "control markers must be regular files inside <state-dir>/control".to_string(),
                );
            }
            if metadata.len() > MARKER_LIMIT {
                return Err(format!(
                    "marker is {} bytes, limit {MARKER_LIMIT}",
                    metadata.len()
                ));
            }
            let bytes = std::fs::read(&path).map_err(|error| format!("read: {error}"))?;
            serde_json::from_slice::<ControlMarker>(&bytes)
                .map_err(|error| format!("parse: {error}"))
        })();
        match read {
            Ok(marker) => {
                accepted.push(marker);
                if let Err(error) = retire(&path, &directory, "done") {
                    rejected.push(RejectedMarker {
                        name,
                        error: format!("retire: {error}"),
                    });
                }
            }
            Err(error) => {
                // A marker that cannot be moved aside would be re-read forever,
                // so the move failure is reported next to the refusal reason.
                let moved = retire(&path, &directory, "rejected")
                    .err()
                    .map(|error| format!("; retire: {error}"))
                    .unwrap_or_default();
                rejected.push(RejectedMarker {
                    name,
                    error: format!("{error}{moved}"),
                });
            }
        }
    }
    Ok((accepted, rejected))
}
