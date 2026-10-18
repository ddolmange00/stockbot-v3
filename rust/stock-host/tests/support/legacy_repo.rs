//! A throw-away repository root laid out the way the legacy importer reads it,
//! filled from the synthetic files in `tests/fixtures/legacy/sources/`.
//!
//! The fixtures are stored flat because the repository `.gitignore` ignores
//! every `data/` and `.run/` directory; the layout is rebuilt here from
//! [`SourceId::rel_path`], the same table the importer reads.
#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use stock_host::legacy_import::{KR_LEDGER_DIR, SourceId, US_LEDGER_DIR};

/// `tests/fixtures/legacy`.
pub fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/legacy")
}

/// The fixture file behind each source; the control requests, the dated
/// ledgers and the report store are directories.
pub fn fixture_name(source: SourceId) -> &'static str {
    match source {
        SourceId::ControlRequests => "control_requests",
        SourceId::RunnerPid => "trade_runner.pid",
        SourceId::KrTradeEvents => "kr_trade_events",
        SourceId::UsTradeEvents => "us_trade_events",
        SourceId::MarketBriefs => "market_briefs",
        other => other.file_name(),
    }
}

/// Where a directory-backed source's files go (`None` for a single file).
pub fn directory_of(source: SourceId) -> Option<&'static str> {
    match source {
        SourceId::ControlRequests | SourceId::MarketBriefs => Some(source.rel_path()),
        SourceId::KrTradeEvents => Some(KR_LEDGER_DIR),
        SourceId::UsTradeEvents => Some(US_LEDGER_DIR),
        _ => None,
    }
}

fn copy_tree(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}

/// A temporary repository root, removed on drop.
pub struct LegacyRepo(PathBuf);

impl LegacyRepo {
    /// An empty root (every source missing).
    pub fn empty(tag: &str) -> LegacyRepo {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "legacy-repo-{tag}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&path).unwrap();
        LegacyRepo(path)
    }

    /// A root with every fixture in place.
    pub fn full(tag: &str) -> LegacyRepo {
        let repo = LegacyRepo::empty(tag);
        for source in SourceId::ALL {
            repo.install(source);
        }
        repo.install_session_briefs();
        repo.install_config();
        repo
    }

    /// Copies the declared configuration files a read outside the importer's source table needs
    /// (`sources/<file>` → `config/<file>`): `atlas_taxonomy.v1.json`, a verbatim copy of the
    /// repository's — the US sector and industry names and the KR field → sector map the
    /// analysis, briefing and semantic models read (tri2 2026-10-18: without it they were
    /// `UNJUDGEABLE` here).
    pub fn install_config(&self) {
        let name = "atlas_taxonomy.v1.json";
        let to = self.0.join("config").join(name);
        std::fs::create_dir_all(to.parent().unwrap()).unwrap();
        std::fs::copy(fixtures().join("sources").join(name), to).unwrap();
    }

    /// Copies `sources/session_briefs` (the per-market session briefs,
    /// `gen_session_briefs.py`) to `data/state/session_briefs` — a store read
    /// outside the importer's source table (`surface_http::session_briefs`).
    pub fn install_session_briefs(&self) {
        let from = fixtures().join("sources").join("session_briefs");
        if from.is_dir() {
            copy_tree(
                &from,
                &self.0.join(stock_host::surface_http::session_briefs::DIR),
            );
        }
    }

    /// Copies the fixture of `source` into place. The export's
    /// `producer_roots.state_dir_resolved` is rewritten to this root's real
    /// state directory, so the §14 path check sees the same installation.
    pub fn install(&self, source: SourceId) {
        let from = fixtures().join("sources").join(fixture_name(source));
        let to = self.path(source);
        std::fs::create_dir_all(to.parent().unwrap()).unwrap();
        if from.is_dir() {
            copy_tree(&from, &to);
        } else if source == SourceId::SurfaceSnapshot {
            let text = std::fs::read_to_string(&from).unwrap();
            let mut document: serde_json::Value = serde_json::from_str(&text).unwrap();
            document["producer_roots"]["state_dir_resolved"] =
                serde_json::Value::String(self.state_dir().display().to_string());
            std::fs::write(&to, serde_json::to_string_pretty(&document).unwrap()).unwrap();
        } else {
            std::fs::copy(&from, &to).unwrap();
        }
    }

    /// `<root>/data/state`, created, canonical (what the server compares).
    pub fn state_dir(&self) -> PathBuf {
        let dir = self.0.join("data").join("state");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::canonicalize(dir).unwrap()
    }

    /// Rewrites the export through `edit`.
    pub fn edit_snapshot(&self, edit: impl FnOnce(&mut serde_json::Value)) {
        let path = self.path(SourceId::SurfaceSnapshot);
        let mut document: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        edit(&mut document);
        std::fs::write(&path, serde_json::to_string_pretty(&document).unwrap()).unwrap();
    }

    /// Replaces `source` with `bytes`.
    pub fn write(&self, source: SourceId, bytes: impl AsRef<[u8]>) {
        let to = self.path(source);
        std::fs::create_dir_all(to.parent().unwrap()).unwrap();
        std::fs::write(to, bytes).unwrap();
    }

    /// Removes `source`.
    pub fn remove(&self, source: SourceId) {
        let path = self.path(source);
        if path.is_dir() {
            std::fs::remove_dir_all(path).unwrap();
        } else if path.exists() {
            std::fs::remove_file(path).unwrap();
        }
    }

    /// Where `source` lives under this root (the directory of a
    /// directory-backed source).
    pub fn path(&self, source: SourceId) -> PathBuf {
        self.0
            .join(directory_of(source).unwrap_or(source.rel_path()))
    }

    /// The root.
    pub fn root(&self) -> &Path {
        &self.0
    }
}

impl Drop for LegacyRepo {
    fn drop(&mut self) {
        assert_eq!(self.0.parent(), Some(std::env::temp_dir().as_path()));
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// `2026-09-23T03:02:00Z` — two minutes after the fixture export.
pub fn now_a() -> i64 {
    stock_host::legacy_import::py::parse_iso_text("2026-09-23T03:02:00Z").unwrap()
}

/// `2026-09-25T00:00:00Z` — the export is stale, the kill switch auto-released.
pub fn now_b() -> i64 {
    stock_host::legacy_import::py::parse_iso_text("2026-09-25T00:00:00Z").unwrap()
}

use stock_host::legacy_import::rules::{ProcessQuery, ProcessState};

/// A process table answer fixed by the test (no real process is asked).
pub struct FixedProcess {
    /// What `state` answers (`None` = the query fails).
    pub state: Option<ProcessState>,
    /// What `command_line` answers (`None` = an access error).
    pub command: Option<String>,
}

impl FixedProcess {
    /// The PID is not a live process.
    pub fn gone() -> FixedProcess {
        FixedProcess {
            state: Some(ProcessState::Gone),
            command: None,
        }
    }

    /// The PID is a live process started with `command`.
    pub fn running(command: &str) -> FixedProcess {
        FixedProcess {
            state: Some(ProcessState::Alive),
            command: Some(command.to_string()),
        }
    }
}

impl ProcessQuery for FixedProcess {
    fn state(&self, _pid: u32) -> std::io::Result<ProcessState> {
        self.state
            .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::Unsupported, "no answer"))
    }

    fn command_line(&self, _pid: u32) -> std::io::Result<String> {
        self.command
            .clone()
            .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::PermissionDenied, "denied"))
    }
}
