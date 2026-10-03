//! Reader of the desk section store `data/observe/desk_sections.sqlite` (`desk_sections.v1`).
//!
//! The Python job `scripts/ops/data_jobs/desk_sections.py` replaced the legacy 143 MB
//! `surface_snapshot.json` rewrite with one row per section, rewritten only when its content
//! changed (`stockbot/surface/desk_sections/store.py`). Each row's `payload` is the section
//! exactly as the export carried it under the same key, so this reader builds the same
//! [`SurfaceDigest`] the export parse built — section by section with
//! [`surface::parse_section`] — and every read model downstream is unchanged.
//!
//! * **Read-only.** Opened `SQLITE_OPEN_READ_ONLY` (the store uses a rollback journal, so a
//!   reader creates no `-shm`/`-wal` file); rows are copied out inside one short read
//!   transaction and parsed after the connection is closed.
//! * **Incremental.** `meta.revision` is bumped once per producer run that changed a row and
//!   each row carries the revision that wrote it: only rows newer than the last import are
//!   parsed. A new `store_id` or a lower revision (store replaced) reloads everything.
//! * **Export cutoff.** `meta.generated_at_utc` is the last run's cutoff (the export's
//!   `generated_at_utc`); a section without a time of its own is dated by it, as the export's
//!   `_section_as_of` fallback dated it — except the two metadata blocks the export never
//!   enveloped (`producer_roots`, `section_health`).

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::time::Duration;

use rusqlite::{Connection, OpenFlags};
use serde_json::Value;

use super::surface::{self, SurfaceDigest};

/// `desk_sections.v1`.
pub const STORE_SCHEMA: &str = "desk_sections.v1";
/// Repository-relative path of the store.
pub const REL_PATH: &str = "data/observe/desk_sections.sqlite";
/// Sections the export never enveloped (no `as_of` fallback).
const UNENVELOPED: [&str; 2] = ["producer_roots", "section_health"];

/// What the last import of the store established.
#[derive(Debug, Default, Clone)]
pub struct DeskState {
    /// `meta.store_id` of the imported store.
    pub store_id: Option<String>,
    /// `meta.revision` imported.
    pub revision: i64,
    /// `meta.generated_at_utc` imported.
    pub generated_at_utc: Option<String>,
    /// Sections dated by the export cutoff (no `as_of` of their own).
    cutoff_dated: BTreeSet<String>,
}

/// One read of the store: meta and the rows newer than `after`.
struct Read {
    meta: BTreeMap<String, String>,
    rows: Vec<(String, String, i64)>,
    names: BTreeSet<String>,
    full: bool,
}

/// Whether a SQLite error is a writer holding the lock (retry next tick).
pub fn is_busy(error: &rusqlite::Error) -> bool {
    matches!(
        error.sqlite_error_code(),
        Some(rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked)
    )
}

fn read(path: &Path, state: &DeskState) -> rusqlite::Result<Read> {
    let conn = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    conn.busy_timeout(Duration::from_millis(250))?;
    let tx = conn.unchecked_transaction()?;
    let meta: BTreeMap<String, String> = {
        let mut stmt = tx.prepare("SELECT key, value FROM meta")?;
        stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?
    };
    let revision: i64 = meta
        .get("revision")
        .and_then(|value| value.parse().ok())
        .unwrap_or(0);
    let full = state.store_id.as_deref() != meta.get("store_id").map(String::as_str)
        || revision < state.revision;
    let after = if full { -1 } else { state.revision };
    let rows = {
        let mut stmt =
            tx.prepare("SELECT name, payload, revision FROM section WHERE revision > ?1")?;
        stmt.query_map([after], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?
    };
    // Every current name: a section the producer removed leaves the digest too.
    let names: BTreeSet<String> = {
        let mut stmt = tx.prepare("SELECT name FROM section")?;
        stmt.query_map([], |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?
    };
    tx.finish()?;
    drop(conn);
    Ok(Read {
        meta,
        rows,
        names,
        full,
    })
}

/// Why an import did not happen.
#[derive(Debug)]
pub enum ImportError {
    /// A writer holds the lock — keep the previous import.
    Busy(String),
    /// The store cannot be read or is not this schema.
    Unreadable(String),
}

/// Imports the store at `path` into `digest` (in place), returning whether anything changed.
pub fn import(
    path: &Path,
    state: &mut DeskState,
    digest: &mut SurfaceDigest,
) -> Result<bool, ImportError> {
    let read = read(path, state).map_err(|error| {
        if is_busy(&error) {
            ImportError::Busy(error.to_string())
        } else {
            ImportError::Unreadable(format!("desk_sections.sqlite: {error}"))
        }
    })?;
    if read.meta.get("schema").map(String::as_str) != Some(STORE_SCHEMA) {
        return Err(ImportError::Unreadable(format!(
            "desk_sections.sqlite: schema {:?} is not {STORE_SCHEMA}",
            read.meta.get("schema")
        )));
    }
    let revision: i64 = read
        .meta
        .get("revision")
        .and_then(|value| value.parse().ok())
        .unwrap_or(0);
    let generated = read.meta.get("generated_at_utc").cloned();
    if read.full {
        *digest = SurfaceDigest::default();
        state.cutoff_dated.clear();
    }
    let mut changed = read.full || !read.rows.is_empty() || generated != state.generated_at_utc;
    let before = digest.sections.len();
    digest.sections.retain(|name, _| read.names.contains(name));
    state.cutoff_dated.retain(|name| read.names.contains(name));
    changed |= digest.sections.len() != before;
    digest.is_object = true;
    digest.schema_version = read.meta.get("surface_schema").cloned().map(Value::String);
    digest.generated_at_utc = generated.clone().map(Value::String);
    for (name, payload, _) in &read.rows {
        let section = surface::parse_section(name, payload.as_bytes()).map_err(|error| {
            ImportError::Unreadable(format!("desk_sections.sqlite section {name}: {error}"))
        })?;
        if section.as_of.is_none() && section.is_object && !UNENVELOPED.contains(&name.as_str()) {
            state.cutoff_dated.insert(name.clone());
        } else {
            state.cutoff_dated.remove(name);
        }
        digest.sections.insert(name.clone(), section);
        changed = true;
    }
    if let Some(cutoff) = &generated {
        for name in &state.cutoff_dated {
            if let Some(section) = digest.sections.get_mut(name) {
                surface::fill_as_of(name, section, Value::String(cutoff.clone()));
            }
        }
    } else {
        for name in &state.cutoff_dated {
            if let Some(section) = digest.sections.get_mut(name) {
                section.as_of = None;
                section.fields.remove("as_of");
            }
        }
    }
    state.store_id = read.meta.get("store_id").cloned();
    state.revision = revision;
    state.generated_at_utc = generated;
    Ok(changed)
}
