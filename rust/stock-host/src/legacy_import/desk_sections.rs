//! Reader of the desk section store `data/observe/desk_sections.sqlite` (`desk_sections.v2`)
//! and assembly of the export digest from it and the Rust projection.
//!
//! The Python job `scripts/ops/data_jobs/desk_sections.py` collects; it no longer projects
//! (`stockbot/surface/desk_sections/store.py`). The store carries:
//!
//! * `section` rows — the sections whose producer is retired, seeded once from the last legacy
//!   export ([`desk_projection::FROZEN`]). Each `payload` is the section exactly as the export
//!   carried it and is digested with the export's per-section rules ([`surface::parse_section`]).
//! * `observation` rows — what only the collector can observe: the network axes, the job's own
//!   facts and the XKRX holiday table. They feed [`desk_projection`].
//! * `meta` — `schema`, `store_id`, `revision` and `generated_at_utc` (the collector's heartbeat).
//!
//! Every other section of the digest ([`desk_projection::PROJECTED`]) is projected here from its
//! sources on every poll ([`desk_projection::Projector`], incremental), so the same
//! [`SurfaceDigest`] — and every read model downstream — is built without a Python projection.
//!
//! * **Read-only.** Opened `SQLITE_OPEN_READ_ONLY` (the store uses a rollback journal, so a reader
//!   creates no `-shm`/`-wal` file); rows are copied out inside one short read transaction and
//!   parsed after the connection is closed.
//! * **Incremental.** `meta.revision` is bumped once per collector publish that changed a row and
//!   each row carries the revision that wrote it: only rows newer than the last import are read.
//!   A new `store_id` or a lower revision (store replaced) reloads everything.
//! * **Export cutoff.** A section without a time of its own is dated by `meta.generated_at_utc`
//!   (the export's `_section_as_of` fallback) — except the two metadata blocks the export never
//!   enveloped (`producer_roots`, `section_health`) and the sections dated by their own time only
//!   ([`desk_projection::OWN_TIME_ONLY`]: `system`, the job's facts as of `fetched_at_utc`). The
//!   heartbeat is moved by every writer of the store, so it cannot say that the Python job ran.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::time::Duration;

use rusqlite::{Connection, OpenFlags};
use serde_json::Value;

use super::Outcome;
use super::desk_projection::{self, Inputs, Projector};
use super::reports::{Catalog, HeadCache};
use super::surface::{self, Section, SurfaceDigest};

/// `desk_sections.v2`.
pub const STORE_SCHEMA: &str = "desk_sections.v2";
/// Repository-relative path of the store.
pub const REL_PATH: &str = "data/observe/desk_sections.sqlite";

/// What the last import of the store established, and the projection's state.
#[derive(Debug, Default)]
pub struct DeskState {
    /// `meta.store_id` of the imported store.
    pub store_id: Option<String>,
    /// `meta.revision` imported.
    pub revision: i64,
    /// `meta.generated_at_utc` imported.
    pub generated_at_utc: Option<String>,
    /// The frozen sections, digested.
    frozen: BTreeMap<String, Section>,
    /// The observations, parsed.
    observations: BTreeMap<String, Value>,
    /// Bumped whenever an observation is added, replaced or removed.
    observations_generation: u64,
    /// The frozen watchlist's row count and the frozen scan's count (`_layer_population`).
    populations: BTreeMap<String, u64>,
    /// Sections dated by the export cutoff (no `as_of` of their own).
    cutoff_dated: BTreeSet<String>,
    /// The Rust projection.
    projector: Projector,
}

impl DeskState {
    /// The projected sections (the values before digesting).
    pub fn projected(&self) -> &BTreeMap<String, Value> {
        self.projector.sections()
    }
}

/// One read of the store: meta and the rows newer than `after`.
struct Read {
    meta: BTreeMap<String, String>,
    sections: Vec<(String, String)>,
    section_names: BTreeSet<String>,
    observations: Vec<(String, String)>,
    observation_names: BTreeSet<String>,
    full: bool,
}

/// Whether a SQLite error is a writer holding the lock (retry next tick).
pub fn is_busy(error: &rusqlite::Error) -> bool {
    matches!(
        error.sqlite_error_code(),
        Some(rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked)
    )
}

fn names(tx: &rusqlite::Transaction<'_>, table: &str) -> rusqlite::Result<BTreeSet<String>> {
    let mut stmt = tx.prepare(&format!("SELECT name FROM {table}"))?;
    stmt.query_map([], |row| row.get(0))?.collect()
}

fn rows_after(
    tx: &rusqlite::Transaction<'_>,
    table: &str,
    after: i64,
) -> rusqlite::Result<Vec<(String, String)>> {
    let mut stmt = tx.prepare(&format!(
        "SELECT name, payload FROM {table} WHERE revision > ?1"
    ))?;
    stmt.query_map([after], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect()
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
    if meta.get("schema").map(String::as_str) != Some(STORE_SCHEMA) {
        tx.finish()?;
        return Ok(Read {
            meta,
            sections: Vec::new(),
            section_names: BTreeSet::new(),
            observations: Vec::new(),
            observation_names: BTreeSet::new(),
            full: true,
        });
    }
    let revision: i64 = meta
        .get("revision")
        .and_then(|value| value.parse().ok())
        .unwrap_or(0);
    let full = state.store_id.as_deref() != meta.get("store_id").map(String::as_str)
        || revision < state.revision;
    let after = if full { -1 } else { state.revision };
    let sections = rows_after(&tx, "section", after)?;
    let observations = rows_after(&tx, "observation", after)?;
    // Every current name: a row the producer removed leaves the digest too.
    let section_names = names(&tx, "section")?;
    let observation_names = names(&tx, "observation")?;
    tx.finish()?;
    drop(conn);
    Ok(Read {
        meta,
        sections,
        section_names,
        observations,
        observation_names,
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

/// Imports the store at `path` (the rows newer than the last import) into `state`; returns
/// whether anything changed. The digest's frozen sections are updated in place.
pub fn import_store(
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
        let mut projector = std::mem::take(&mut state.projector);
        projector.forget_output();
        *state = DeskState {
            projector,
            ..DeskState::default()
        };
        digest.sections.clear();
    }
    let mut changed =
        read.full || generated != state.generated_at_utc || revision != state.revision;
    // Frozen rows: only the retired-producer sections (a projected name is the projection's).
    let frozen_names: BTreeSet<&str> = desk_projection::FROZEN.iter().copied().collect();
    let gone: Vec<String> = state
        .frozen
        .keys()
        .filter(|name| !read.section_names.contains(*name))
        .cloned()
        .collect();
    for name in gone {
        state.populations.remove(&name);
        state.frozen.remove(&name);
        state.cutoff_dated.remove(&name);
        digest.sections.remove(&name);
        changed = true;
    }
    for (name, payload) in &read.sections {
        if !frozen_names.contains(name.as_str()) {
            continue;
        }
        let section = surface::parse_section(name, payload.as_bytes()).map_err(|error| {
            ImportError::Unreadable(format!("desk_sections.sqlite section {name}: {error}"))
        })?;
        mark_dated(state, name, &section);
        // The layer populations count the stored list itself (a non-object row counts too).
        let counted = match name.as_str() {
            "watchlist" => Some("rows"),
            "candidates" => Some("count"),
            _ => None,
        };
        if let Some(key) = counted {
            let value: Value = serde_json::from_str(payload).unwrap_or(Value::Null);
            state
                .populations
                .insert(name.clone(), desk_projection::population(&value, key));
        }
        digest.sections.insert(name.clone(), section.clone());
        state.frozen.insert(name.clone(), section);
        changed = true;
    }
    let before = state.observations.len();
    state
        .observations
        .retain(|name, _| read.observation_names.contains(name));
    if state.observations.len() != before || !read.observations.is_empty() {
        state.observations_generation += 1;
    }
    for (name, payload) in &read.observations {
        let value: Value = serde_json::from_str(payload).map_err(|error| {
            ImportError::Unreadable(format!("desk_sections.sqlite observation {name}: {error}"))
        })?;
        state.observations.insert(name.clone(), value);
        changed = true;
    }
    digest.is_object = true;
    digest.schema_version = read.meta.get("surface_schema").cloned().map(Value::String);
    digest.generated_at_utc = generated.clone().map(Value::String);
    state.store_id = read.meta.get("store_id").cloned();
    state.revision = revision;
    state.generated_at_utc = generated;
    Ok(changed)
}

fn mark_dated(state: &mut DeskState, name: &str, section: &Section) {
    if section.as_of.is_none()
        && section.is_object
        && !desk_projection::UNENVELOPED.contains(&name)
        && !desk_projection::OWN_TIME_ONLY.contains(&name)
    {
        state.cutoff_dated.insert(name.to_string());
    } else {
        state.cutoff_dated.remove(name);
    }
}

/// What the projection reads from the rest of the importer.
pub struct ProjectionSources<'a> {
    /// `<root>/data/state`.
    pub state_dir: &'a Path,
    /// `<root>/data/observe`.
    pub observe_dir: &'a Path,
    /// The poll instant.
    pub now_us: i64,
    /// `kill_switch.json`.
    pub kill_switch: &'a Outcome<Value>,
    /// `entry_pause.json`.
    pub entry_pause: &'a Outcome<Value>,
    /// The brief store index.
    pub briefs: &'a Outcome<Catalog>,
    /// The brief store slot's import generation (bumped when the index changes).
    pub briefs_generation: u64,
    /// The brief store verdict cache.
    pub brief_heads: &'a mut HeadCache,
}

/// Projects the sections and folds the changed ones into `digest`; returns whether anything
/// changed. Then dates every cutoff-dated section by the store heartbeat.
pub fn project(
    state: &mut DeskState,
    digest: &mut SurfaceDigest,
    sources: ProjectionSources<'_>,
    store_changed: bool,
) -> bool {
    let changed = state.projector.project(Inputs {
        state_dir: sources.state_dir,
        observe_dir: sources.observe_dir,
        now_us: sources.now_us,
        frozen: &state.frozen,
        observations: &state.observations,
        observations_generation: state.observations_generation,
        populations: (
            state.populations.get("watchlist").copied().unwrap_or(0),
            state.populations.get("candidates").copied().unwrap_or(0),
        ),
        kill_switch: sources.kill_switch,
        entry_pause: sources.entry_pause,
        briefs: sources.briefs,
        briefs_generation: sources.briefs_generation,
        brief_heads: sources.brief_heads,
    });
    for name in &changed {
        let Some(value) = state.projector.sections().get(name) else {
            continue;
        };
        // A projected value is a JSON object built here; the digest rules cannot refuse it.
        let section = surface::section_from_value(name, value).unwrap_or_default();
        mark_dated(state, name, &section);
        digest.sections.insert(name.clone(), section);
    }
    if !changed.is_empty() || store_changed {
        date_by_cutoff(state, digest);
    }
    !changed.is_empty()
}

fn date_by_cutoff(state: &DeskState, digest: &mut SurfaceDigest) {
    match &state.generated_at_utc {
        Some(cutoff) => {
            for name in &state.cutoff_dated {
                if let Some(section) = digest.sections.get_mut(name) {
                    surface::fill_as_of(name, section, Value::String(cutoff.clone()));
                }
            }
        }
        None => {
            for name in &state.cutoff_dated {
                if let Some(section) = digest.sections.get_mut(name) {
                    section.as_of = None;
                    section.fields.remove("as_of");
                }
            }
        }
    }
}
