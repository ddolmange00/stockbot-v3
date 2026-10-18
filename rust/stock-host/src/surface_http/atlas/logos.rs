//! Instrument logos for the 관계망 (`plan/UI.md` §21.2): images a separate job
//! fetched **once** from public, key-less image hosts and stored as bytes in
//! one SQLite file (`data/state/instrument_logos.sqlite`, schema
//! [`LOGO_SCHEMA`]). No file per instrument, no JSON.
//!
//! **No collector exists any more.** The job that wrote the store
//! (`scripts/ops/data_jobs/instrument_logos.py`: Naver's stock-logo CDN
//! `ssl.pstatic.net` for KR and US, then Parqet's `assets.parqet.com` for US;
//! never scheduled) was removed on 2026-10-18 — lead decision: a commercial
//! source whose terms do not explicitly permit our automated use is removed
//! (`docs/research/2026-10-18-source-terms-addendum.md` A3: no Naver clause
//! covers the image CDN, and the logos are the issuers' marks; D10: no terms
//! for the Parqet CDN, its user terms allow use "nur für eigene Zwecke" and
//! bar storing the services "auf Datenträgern"). The stored file stays
//! (owner decision): each row's `source` and `source_url` say where its image
//! came from, and nothing adds to it.
//!
//! The surface only reads it: the set of instruments that have a logo (looked
//! at when the file's size or mtime moves, at most every [`POLL_US`]) goes into
//! the graph model as a flag, and `GET /api/v1/atlas/logo` serves one image.
//! An instrument without a logo is drawn as a monogram by the desk — that is
//! presentation, never a claim about the instrument.
//!
//! The job accepted only PNG and sanitised SVG (no script, no event handler, no
//! external reference); the route still serves them with a sandboxing
//! `Content-Security-Policy` and `nosniff`, so a stored SVG opened directly
//! cannot run anything under the desk's origin.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use rusqlite::{Connection, OpenFlags, OptionalExtension};

/// `meta.schema` of the logo store.
pub const LOGO_SCHEMA: &str = "instrument_logos.v1";
/// The store, relative to the repository root.
pub const LOGO_DB: &str = "data/state/instrument_logos.sqlite";
/// How often the store's stamp is looked at (µs).
pub const POLL_US: i64 = 60_000_000;
/// Largest image served (bytes) — the job refused larger ones.
pub const MAX_BYTES: usize = 64 * 1024;

/// `(market, code)` pairs that have a logo.
pub type LogoSet = HashSet<(String, String)>;

/// One stored image.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Logo {
    /// `image/png` · `image/svg+xml`.
    pub content_type: String,
    /// The bytes.
    pub bytes: Vec<u8>,
    /// Hex sha256 of the bytes (the `ETag`).
    pub sha256: String,
}

/// The logo store as the importer thread sees it.
#[derive(Debug)]
pub struct LogoStore {
    path: PathBuf,
    stamp: Option<(u64, std::time::SystemTime)>,
    last_poll_us: Option<i64>,
    /// Instruments with a logo (empty when the store is missing or unreadable).
    pub set: Arc<LogoSet>,
    /// Why there are none (`None` = the store was read).
    pub blank_reason: Option<String>,
}

fn open(path: &Path) -> Result<Connection, String> {
    let connection = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|e| e.to_string())?;
    let schema: Option<String> = connection
        .query_row("SELECT value FROM meta WHERE key = 'schema'", [], |r| {
            r.get(0)
        })
        .optional()
        .map_err(|e| e.to_string())?;
    if schema.as_deref() != Some(LOGO_SCHEMA) {
        return Err(format!(
            "meta.schema 가 {LOGO_SCHEMA} 이 아님({})",
            schema.unwrap_or_else(|| "없음".to_string())
        ));
    }
    Ok(connection)
}

fn read_set(path: &Path) -> Result<LogoSet, String> {
    let connection = open(path)?;
    let mut statement = connection
        .prepare("SELECT market, code FROM logos")
        .map_err(|e| e.to_string())?;
    let rows = statement
        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<LogoSet, _>>()
        .map_err(|e| e.to_string())
}

impl LogoStore {
    /// A store under the repository `root`; nothing is read until [`LogoStore::refresh`].
    pub fn new(root: &Path) -> LogoStore {
        LogoStore {
            path: root.join(LOGO_DB),
            stamp: None,
            last_poll_us: None,
            set: Arc::new(LogoSet::new()),
            blank_reason: Some("로고 저장소를 아직 읽지 않음".to_string()),
        }
    }

    /// Re-reads the set when the file's size or mtime moved; whether it changed.
    pub fn refresh(&mut self, now_us: i64) -> bool {
        if self
            .last_poll_us
            .is_some_and(|last| now_us >= last && now_us - last < POLL_US)
        {
            return false;
        }
        self.last_poll_us = Some(now_us);
        let stamp = std::fs::metadata(&self.path)
            .ok()
            .and_then(|m| Some((m.len(), m.modified().ok()?)));
        if stamp.is_some() && stamp == self.stamp {
            return false;
        }
        self.stamp = stamp;
        let (set, blank) = if stamp.is_none() {
            (
                LogoSet::new(),
                Some(format!(
                    "로고 저장소 없음({LOGO_DB} — 수집 작업은 2026-10-18 폐지(약관 미확인) · 남은 파일만 읽음) — 이니셜로 표시"
                )),
            )
        } else {
            match read_set(&self.path) {
                Ok(set) => (set, None),
                Err(reason) => (
                    LogoSet::new(),
                    Some(format!("로고 저장소를 읽지 못함 — {reason}")),
                ),
            }
        };
        let changed = *self.set != set || self.blank_reason != blank;
        self.set = Arc::new(set);
        self.blank_reason = blank;
        changed
    }
}

/// One logo of the store under `root` (`Ok(None)` = none stored).
pub fn fetch(root: &Path, market: &str, code: &str) -> Result<Option<Logo>, String> {
    let path = root.join(LOGO_DB);
    if !path.is_file() {
        return Ok(None);
    }
    let connection = open(&path)?;
    connection
        .query_row(
            "SELECT content_type, bytes, sha256 FROM logos WHERE market = ?1 AND code = ?2",
            [market, code],
            |r| {
                Ok(Logo {
                    content_type: r.get(0)?,
                    bytes: r.get(1)?,
                    sha256: r.get(2)?,
                })
            },
        )
        .optional()
        .map_err(|e| e.to_string())
        .map(|logo| {
            logo.filter(|l| {
                l.bytes.len() <= MAX_BYTES
                    && matches!(l.content_type.as_str(), "image/png" | "image/svg+xml")
            })
        })
}
