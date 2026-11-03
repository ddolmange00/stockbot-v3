//! The read models the desk last published, saved for its next start (DESK-1101-RUN P3-2, the
//! owner's "첫 화면 저장본 즉시"): a desk start answered nothing but health until its first tick
//! had built each model (11-02: 369 s; 11-03: 184.6 s — `IMPORTER_FIRST_TICK`). Now the snapshot
//! each model last had is kept in `data/state/desk_models.sqlite` and, at the next start of the same
//! build, served until the first tick publishes the model again — marked as what it is: the route
//! answers with `X-Stock-Served: stale`, its age and `저장본 · <시각>` (`server::note_request`), as
//! every kept answer is marked.
//!
//! **What is saved.** A model's snapshot as published — its envelope, id and instant, unchanged
//! — at most once every [`SAVE_EVERY_US`] a model (the runner topics republish every few seconds:
//! a saved copy minutes old serves a start as well as one seconds old, without writing a megabyte
//! a few times a minute), by a thread of its own: the importer hands it over without waiting
//! ([`Saver::offer`]; a full queue drops the offer — the next publish offers again).
//!
//! **What is served.** Only a snapshot of this build ([`build_id`]: the executable's length and
//! modified time, the models' topics and schemas) whose schema is the model's: a snapshot of
//! another build may not be what this desk's page reads (2026-11-01: the page's parser refused a
//! document of another shape, "형식 불일치"), so after an install the first start serves none.
//! A file that cannot be read or is of another format serves none and says why on stderr; the
//! start goes on as before.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, TrySendError};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use rusqlite::{Connection, params};

use super::Model;
use crate::surface_http::envelope::Published;

/// The file, below `data/state`.
pub const FILE: &str = "desk_models.sqlite";

/// The file's format (`PRAGMA user_version`): another one is emptied.
const FORMAT: i64 = 1;

/// A model is saved at most this often (µs).
pub const SAVE_EVERY_US: i64 = 300_000_000;

/// How often the saver writes what is due.
const LOOK_EVERY: Duration = Duration::from_secs(10);

/// Offers the saver's queue holds (past them an offer is dropped).
const QUEUE: usize = 256;

const DDL: &str = "CREATE TABLE IF NOT EXISTS saved_model (
  topic           TEXT    NOT NULL PRIMARY KEY,
  schema          TEXT    NOT NULL,
  build           TEXT    NOT NULL,
  snapshot_id     TEXT    NOT NULL,
  generated_at    TEXT    NOT NULL,
  published_at_us INTEGER NOT NULL,
  body            BLOB    NOT NULL
) STRICT;";

/// One model's snapshot as published, and when.
#[derive(Clone, Debug)]
pub struct Saved {
    /// The model.
    pub model: Model,
    /// Its snapshot.
    pub published: Arc<Published>,
    /// When it was published (µs).
    pub published_at_us: i64,
}

/// `data/state/desk_models.sqlite` below the repository `root`.
pub fn path(root: &Path) -> PathBuf {
    root.join("data").join("state").join(FILE)
}

/// This build: the executable's length and modified time, and every model's topic and schema.
pub fn build_id() -> String {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    match std::env::current_exe().and_then(std::fs::metadata) {
        Ok(meta) => {
            meta.len().hash(&mut hasher);
            meta.modified()
                .ok()
                .and_then(|at| at.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|since| since.as_nanos())
                .hash(&mut hasher);
        }
        Err(error) => error.to_string().hash(&mut hasher),
    }
    for model in Model::ALL {
        model.identity().hash(&mut hasher);
    }
    format!("{:016x}", hasher.finish())
}

/// Opens (creating) the file at `path` in its format; another format is emptied.
fn open(path: &Path) -> rusqlite::Result<Connection> {
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let conn = Connection::open(path)?;
    conn.busy_timeout(Duration::from_secs(2))?;
    let format: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if format != FORMAT {
        conn.execute_batch("DROP TABLE IF EXISTS saved_model;")?;
        conn.pragma_update(None, "user_version", FORMAT)?;
    }
    conn.execute_batch(DDL)?;
    Ok(conn)
}

/// The saved snapshots at `path` this build can serve (`build`, [`build_id`]): of a model this
/// build has, at its schema. A file that does not read gives none, and the reason.
pub fn load(path: &Path, build: &str) -> (Vec<Saved>, Option<String>) {
    if !path.is_file() {
        return (Vec::new(), None);
    }
    let read = || -> rusqlite::Result<Vec<Saved>> {
        let conn = open(path)?;
        let mut stmt = conn.prepare(
            "SELECT topic, schema, build, snapshot_id, generated_at, published_at_us, body \
             FROM saved_model",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, i64>(5)?,
                r.get::<_, Vec<u8>>(6)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (topic, schema, saved_by, snapshot_id, generated_at, at, body) = row?;
            let Some(model) = Model::ALL.into_iter().find(|m| m.topic() == topic) else {
                continue;
            };
            let (_, model_schema) = model.identity();
            if saved_by != build || schema != model_schema || at <= 0 {
                continue;
            }
            out.push(Saved {
                model,
                published: Arc::new(Published::saved(
                    model_schema,
                    snapshot_id,
                    generated_at,
                    body,
                )),
                published_at_us: at,
            });
        }
        Ok(out)
    };
    match read() {
        Ok(saved) => (saved, None),
        Err(error) => (
            Vec::new(),
            Some(format!("{} 를 읽지 못함 — {error}", path.display())),
        ),
    }
}

/// Writes `saved` to the file at `path` (one transaction), each under `build`.
pub fn write(path: &Path, build: &str, saved: &[Saved]) -> rusqlite::Result<()> {
    let mut conn = open(path)?;
    let tx = conn.transaction()?;
    {
        let mut stmt = tx.prepare(
            "INSERT OR REPLACE INTO saved_model \
             (topic, schema, build, snapshot_id, generated_at, published_at_us, body) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        )?;
        for one in saved {
            stmt.execute(params![
                one.model.topic(),
                one.published.schema,
                build,
                one.published.snapshot_id,
                one.published.generated_at,
                one.published_at_us,
                &one.published.body[..],
            ])?;
        }
    }
    tx.commit()
}

/// The saving thread's door ([`Saver::start`]).
#[derive(Debug)]
pub struct Saver {
    queue: Mutex<Option<SyncSender<Saved>>>,
}

impl Saver {
    /// A thread saving what is offered to the file at `path` under `build` — each model at most
    /// once every [`SAVE_EVERY_US`], what is due written every [`LOOK_EVERY`]; `None` when no
    /// thread starts.
    pub fn start(path: PathBuf, build: String) -> Option<Saver> {
        let (queue, offers) = std::sync::mpsc::sync_channel(QUEUE);
        std::thread::Builder::new()
            .name("desk-saved-models".to_string())
            .spawn(move || save_loop(&path, &build, &offers))
            .ok()?;
        Some(Saver {
            queue: Mutex::new(Some(queue)),
        })
    }

    /// Offers `saved` without waiting (a full queue drops it: the next publish offers again).
    pub fn offer(&self, saved: Saved) {
        let queue = self.queue.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(queue) = queue.as_ref()
            && let Err(TrySendError::Disconnected(_)) = queue.try_send(saved)
        {
            eprintln!("stock-surface: saved models — the saving thread is gone");
        }
    }
}

/// The saving thread: the newest offer of each model kept, written when due.
fn save_loop(path: &Path, build: &str, offers: &Receiver<Saved>) {
    let mut pending: HashMap<&'static str, Saved> = HashMap::new();
    let mut written: HashMap<&'static str, i64> = HashMap::new();
    let mut looked = Instant::now();
    loop {
        match offers.recv_timeout(LOOK_EVERY) {
            Ok(saved) => {
                pending.insert(saved.model.topic(), saved);
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        if looked.elapsed() < LOOK_EVERY {
            continue;
        }
        looked = Instant::now();
        let due: Vec<&'static str> = pending
            .iter()
            .filter(|(topic, saved)| {
                written
                    .get(*topic)
                    .is_none_or(|at| saved.published_at_us.saturating_sub(*at) >= SAVE_EVERY_US)
            })
            .map(|(topic, _)| *topic)
            .collect();
        if due.is_empty() {
            continue;
        }
        let batch: Vec<Saved> = due.iter().filter_map(|t| pending.remove(t)).collect();
        match write(path, build, &batch) {
            Ok(()) => {
                for saved in &batch {
                    written.insert(saved.model.topic(), saved.published_at_us);
                }
            }
            Err(error) => eprintln!(
                "stock-surface: saved models — {} not written: {error}",
                path.display()
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::surface_http::envelope::Effort;
    use serde_json::json;

    /// A snapshot written is read back by the same build as it was published — envelope, id,
    /// instant — and not by another build, nor for a schema the model no longer has; a file of
    /// another format is emptied.
    #[test]
    fn a_saved_snapshot_is_served_back_to_the_same_build_only() {
        let dir = std::env::temp_dir().join(format!("desk-saved-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let file = path(&dir);
        let model = Model::Safety;
        let (_, schema) = model.identity();
        let published = Arc::new(Published::build(
            schema,
            &json!({"state": "OK"}),
            &[],
            1_793_000_000_000_000,
            String::new(),
            Effort::Dynamic,
        ));
        let saved = Saved {
            model,
            published: Arc::clone(&published),
            published_at_us: 1_793_000_000_000_000,
        };
        write(&file, "build-a", &[saved]).unwrap();
        let (back, why) = load(&file, "build-a");
        assert!(why.is_none(), "{why:?}");
        assert_eq!(back.len(), 1);
        assert_eq!(back[0].model, model);
        assert_eq!(back[0].published_at_us, 1_793_000_000_000_000);
        assert_eq!(back[0].published.body, published.body);
        assert_eq!(back[0].published.snapshot_id, published.snapshot_id);
        assert_eq!(back[0].published.generated_at, published.generated_at);
        assert!(load(&file, "build-b").0.is_empty(), "another build");
        // A schema the model no longer has.
        Connection::open(&file)
            .unwrap()
            .execute("UPDATE saved_model SET schema = 'ui.old.v0'", [])
            .unwrap();
        assert!(load(&file, "build-a").0.is_empty(), "another schema");
        // Another format: emptied.
        Connection::open(&file)
            .unwrap()
            .pragma_update(None, "user_version", 99)
            .unwrap();
        assert!(load(&file, "build-a").0.is_empty());
        let rows: i64 = Connection::open(&file)
            .unwrap()
            .query_row("SELECT count(*) FROM saved_model", [], |r| r.get(0))
            .unwrap();
        assert_eq!(rows, 0);
        assert_eq!(build_id(), build_id());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
