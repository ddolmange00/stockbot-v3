//! The read models the desk last published, saved for its next start (DESK-1101-RUN P3-2, the
//! owner's "첫 화면 저장본 즉시"): a desk start answered nothing but health until its first tick
//! had built each model (11-02: 369 s; 11-03: 184.6 s — `IMPORTER_FIRST_TICK`). Now the snapshot
//! each model last had is kept in `data/state/desk_models.sqlite` and, at the next start whose
//! model has the same contract, served until the first tick publishes the model again — marked as
//! what it is: the route answers with `X-Stock-Served: stale`, its age and `저장본 · <시각>`
//! (`server::note_request`), as every kept answer is marked.
//!
//! **What is saved.** A model's snapshot as published — its envelope, id and instant, unchanged
//! — at most once every [`SAVE_EVERY_US`] a model (the runner topics republish every few seconds:
//! a saved copy minutes old serves a start as well as one seconds old, without writing a megabyte
//! a few times a minute), by a thread of its own: the importer hands it over without waiting
//! ([`Saver::offer`]; a full queue drops the offer — the next publish offers again).
//!
//! **What is served.** A snapshot saved under the model's contract as this executable has it
//! ([`contract`]: the schema and a digest of what pins the document — the producer goldens its
//! tests hold it to, or its builder's source where no golden pins it), in this executable's
//! envelope ([`envelope_shape`]). A document of another shape may not be what the page reads
//! (2026-11-01: the page's parser refused one, "형식 불일치"); a model whose document moved moves
//! its golden (the tests fail until it is regenerated) and so its contract. The executable itself
//! is no part of it: until 11-04 the key was the executable's length and modified time, so every
//! install (daily) was another build and no saved copy was served after one — exactly the start it
//! is for. A file that cannot be read or is of another format serves none and says why on stderr;
//! the start goes on as before.
//!
//! If a saved copy is served whose document the page's parser still refuses (a shape the goldens
//! do not exercise), that topic shows the parse error until the first tick publishes the model:
//! the publish's invalidation makes the page read it again (`worker.ts` refetches a topic whose
//! snapshot id moved, whatever its last error).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, TrySendError};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use rusqlite::{Connection, params};
use serde_json::Value;

use super::Model;
use crate::surface_http::envelope::{Effort, Published};

/// The file, below `data/state`.
pub const FILE: &str = "desk_models.sqlite";

/// The file's format (`PRAGMA user_version`): another one is emptied. 2 = keyed by the model's
/// contract (11-04); 1 = by the executable.
const FORMAT: i64 = 2;

/// A model is saved at most this often (µs).
pub const SAVE_EVERY_US: i64 = 300_000_000;

/// How often the saver writes what is due.
const LOOK_EVERY: Duration = Duration::from_secs(10);

/// Offers the saver's queue holds (past them an offer is dropped).
const QUEUE: usize = 256;

const DDL: &str = "CREATE TABLE IF NOT EXISTS saved_model (
  topic           TEXT    NOT NULL PRIMARY KEY,
  schema          TEXT    NOT NULL,
  contract        TEXT    NOT NULL,
  snapshot_id     TEXT    NOT NULL,
  generated_at    TEXT    NOT NULL,
  published_at_us INTEGER NOT NULL,
  body            BLOB    NOT NULL
) STRICT;";

/// A producer golden, below `tests/fixtures` (compiled in: the contract is what the tests pin).
macro_rules! golden {
    ($path:literal) => {
        include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/",
            $path
        )) as &[u8]
    };
}

/// A builder's source, below `src/surface_http` (the contract of a model no golden pins).
macro_rules! source {
    ($path:literal) => {
        include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/src/surface_http/",
            $path
        )) as &[u8]
    };
}

const SAFETY: &[&[u8]] = &[
    golden!("legacy/golden/safety_now_a.json"),
    golden!("legacy/golden/safety_now_b.json"),
    golden!("runtime/golden/safety_runner_rust.json"),
    golden!("runtime/golden/safety_runner_stopped.json"),
];
const INDEX_STRIP: &[&[u8]] = &[
    golden!("legacy/golden/index_strip_now_a.json"),
    golden!("legacy/golden/index_strip_now_b.json"),
];
const DICTIONARY: &[&[u8]] = &[golden!("legacy/golden/symbol_dictionary.json")];
const BRIEFING: &[&[u8]] = &[
    golden!("legacy/golden/briefing_now_a.json"),
    golden!("legacy/golden/session_briefs_now_a.json"),
    golden!("legacy/golden/session_briefs_now_b.json"),
];
const SECTOR_FLOW: &[&[u8]] = &[golden!("legacy/golden/sector_flow_now_a.json")];
const CALENDAR: &[&[u8]] = &[
    golden!("legacy/golden/calendar_now_a.json"),
    golden!("semantic/golden/calendar_semantic_now_a.json"),
];
const EVENT_RADAR: &[&[u8]] = &[
    golden!("legacy/golden/event_radar_now_a.json"),
    golden!("semantic/golden/event_radar_semantic_now_a.json"),
];
const AUTOMATION: &[&[u8]] = &[golden!("legacy/golden/automation_now_a.json")];
// The candidate goldens are the export's shell; the runner's rows are joined by `discover.rs`
// (`apply_runner_candidates`), which no golden of these two pins.
const CANDIDATES_TOP5: &[&[u8]] = &[
    golden!("legacy/golden/candidates_top5_now_a.json"),
    source!("discover.rs"),
];
const CANDIDATES_FULL: &[&[u8]] = &[
    golden!("legacy/golden/candidates_full_now_b.json"),
    source!("discover.rs"),
];
const SESSION_REPORTS: &[&[u8]] = &[golden!("legacy/golden/session_report_index.json")];
const MARKET_CONTEXT: &[&[u8]] = &[golden!("legacy/golden/market_context_now_a.json")];
const RUNTIME_AUTO_KR: &[&[u8]] = &[
    golden!("runtime/golden/runtime_auto_kr.json"),
    golden!("commands/golden/runtime_auto_kr_unreadable.json"),
];
const RUNTIME_AUTO_US: &[&[u8]] = &[golden!("runtime/golden/runtime_auto_us.json")];
const RUNTIME_ACCOUNT_KR: &[&[u8]] = &[golden!("runtime/golden/runtime_account_kr.json")];
const RUNTIME_ACCOUNT_US: &[&[u8]] = &[golden!("runtime/golden/runtime_account_us.json")];
const RUNTIME_SYSTEM: &[&[u8]] = &[golden!("runtime/golden/runtime_health.json")];
const DISCOVER_KR: &[&[u8]] = &[golden!("discover/golden/discover_kr.json")];
const DISCOVER_US: &[&[u8]] = &[golden!("discover/golden/discover_us.json")];
const SCREENER: &[&[u8]] = &[golden!("discover/golden/screener.json")];
const ACCOUNT: &[&[u8]] = &[golden!("stage6/golden/account_now_a.json")];
const DATA_HEALTH: &[&[u8]] = &[golden!("stage6/golden/data_health_now_a.json")];
const LOG_TAIL: &[&[u8]] = &[golden!("stage6/golden/log_tail_now_a.json")];
const ATLAS_MAP_KR: &[&[u8]] = &[golden!("atlas/golden/market_map_kr.json")];
const ATLAS_MAP_US: &[&[u8]] = &[golden!("atlas/golden/market_map_us.json")];
const ATLAS_KNOWLEDGE: &[&[u8]] = &[golden!("atlas/golden/knowledge.json")];
const ATLAS_LIBRARY: &[&[u8]] = &[golden!("atlas/golden/report_library.json")];
const ATLAS_SECTORS: &[&[u8]] = &[golden!("atlas/golden/sector_tree.json")];
const ATLAS_GRAPH_KR: &[&[u8]] = &[golden!("atlas/golden/sector_graph_kr.json")];
const ATLAS_GRAPH_US: &[&[u8]] = &[golden!("atlas/golden/sector_graph_us.json")];
// No golden pins these: their builder's source stands for their contract (any edit is another).
const ATLAS_INTRADAY: &[&[u8]] = &[source!("atlas/intraday.rs")];
const MACRO_PANEL: &[&[u8]] = &[source!("macro_panel.rs")];
const MARKET_DIRECTION: &[&[u8]] = &[source!("market_direction.rs")];

/// What pins `model`'s document ([`contract`]).
fn pins(model: Model) -> &'static [&'static [u8]] {
    match model {
        Model::Safety => SAFETY,
        Model::IndexStrip => INDEX_STRIP,
        Model::Dictionary => DICTIONARY,
        Model::Briefing => BRIEFING,
        Model::SectorFlow => SECTOR_FLOW,
        Model::Calendar => CALENDAR,
        Model::EventRadar => EVENT_RADAR,
        Model::Automation => AUTOMATION,
        Model::CandidatesTop5 => CANDIDATES_TOP5,
        Model::CandidatesFull => CANDIDATES_FULL,
        Model::SessionReports => SESSION_REPORTS,
        Model::MarketContext => MARKET_CONTEXT,
        Model::RuntimeAutoKr => RUNTIME_AUTO_KR,
        Model::RuntimeAutoUs => RUNTIME_AUTO_US,
        Model::RuntimeAccountKr => RUNTIME_ACCOUNT_KR,
        Model::RuntimeAccountUs => RUNTIME_ACCOUNT_US,
        Model::RuntimeSystem => RUNTIME_SYSTEM,
        Model::DiscoverKr => DISCOVER_KR,
        Model::DiscoverUs => DISCOVER_US,
        Model::Screener => SCREENER,
        Model::Account => ACCOUNT,
        Model::DataHealth => DATA_HEALTH,
        Model::LogTail => LOG_TAIL,
        Model::AtlasMapKr => ATLAS_MAP_KR,
        Model::AtlasMapUs => ATLAS_MAP_US,
        Model::AtlasKnowledge => ATLAS_KNOWLEDGE,
        Model::AtlasLibrary => ATLAS_LIBRARY,
        Model::AtlasSectors => ATLAS_SECTORS,
        Model::AtlasGraphKr => ATLAS_GRAPH_KR,
        Model::AtlasGraphUs => ATLAS_GRAPH_US,
        Model::AtlasIntradayKr | Model::AtlasIntradayUs => ATLAS_INTRADAY,
        Model::MacroPanel => MACRO_PANEL,
        Model::MarketDirection => MARKET_DIRECTION,
    }
}

/// FNV-1a, 64 bit (stable across toolchains, unlike `DefaultHasher`).
const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;

fn fnv(state: u64, bytes: &[u8]) -> u64 {
    bytes
        .iter()
        .fold(state, |h, b| (h ^ u64::from(*b)).wrapping_mul(FNV_PRIME))
}

/// The contract of a document of `schema` pinned by `texts`: `<schema>#<digest>` — the texts'
/// bytes without carriage returns (a checkout's line endings are no contract), each preceded by
/// its length.
fn contract_of(schema: &str, texts: &[&[u8]]) -> String {
    let mut h = fnv(FNV_OFFSET, schema.as_bytes());
    for text in texts {
        let kept: Vec<u8> = text.iter().copied().filter(|b| *b != b'\r').collect();
        h = fnv(h, &(kept.len() as u64).to_le_bytes());
        h = fnv(h, &kept);
    }
    format!("{schema}#{h:016x}")
}

/// `model`'s contract as this executable has it: its schema and the digest of what pins its
/// document ([`pins`]) — computed once a process.
pub fn contract(model: Model) -> String {
    static CONTRACTS: OnceLock<HashMap<&'static str, String>> = OnceLock::new();
    let known = CONTRACTS.get_or_init(|| {
        Model::ALL
            .into_iter()
            .map(|m| (m.topic(), contract_of(m.identity().1, pins(m))))
            .collect()
    });
    known
        .get(model.topic())
        .cloned()
        .unwrap_or_else(|| contract_of(model.identity().1, pins(model)))
}

/// The envelope's shape: its keys and its `source` block's keys, sorted (`None` = not an
/// envelope).
fn envelope_shape(body: &[u8]) -> Option<(Vec<String>, Vec<String>)> {
    let value: Value = serde_json::from_slice(body).ok()?;
    let keys = |v: &Value| -> Option<Vec<String>> {
        let mut keys: Vec<String> = v.as_object()?.keys().cloned().collect();
        keys.sort();
        Some(keys)
    };
    Some((keys(&value)?, keys(value.get("source")?)?))
}

/// The shape of this executable's envelope ([`envelope_shape`] of one it builds).
fn this_envelope() -> &'static Option<(Vec<String>, Vec<String>)> {
    static SHAPE: OnceLock<Option<(Vec<String>, Vec<String>)>> = OnceLock::new();
    SHAPE.get_or_init(|| {
        let sample = Published::build(
            "ui.envelope_shape.v1",
            &serde_json::json!({}),
            &[],
            1_000_000,
            String::new(),
            Effort::Dynamic,
        );
        envelope_shape(&sample.body)
    })
}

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

/// The saved snapshots at `path` this executable can serve: of a model it has, at its schema,
/// under its contract ([`contract`]), in its envelope. A file that does not read gives none, and
/// the reason.
pub fn load(path: &Path) -> (Vec<Saved>, Option<String>) {
    load_with(path, &contract)
}

/// [`load`] with the contracts `contract_of` states (a test's other install).
fn load_with(path: &Path, contract_of: &dyn Fn(Model) -> String) -> (Vec<Saved>, Option<String>) {
    if !path.is_file() {
        return (Vec::new(), None);
    }
    let read = || -> rusqlite::Result<Vec<Saved>> {
        let conn = open(path)?;
        let mut stmt = conn.prepare(
            "SELECT topic, schema, contract, snapshot_id, generated_at, published_at_us, body \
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
            let (topic, schema, saved_under, snapshot_id, generated_at, at, body) = row?;
            let Some(model) = Model::ALL.into_iter().find(|m| m.topic() == topic) else {
                continue;
            };
            let (_, model_schema) = model.identity();
            if saved_under != contract_of(model)
                || schema != model_schema
                || at <= 0
                || envelope_shape(&body).as_ref() != this_envelope().as_ref()
            {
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

/// Writes `saved` to the file at `path` (one transaction), each under its model's contract.
pub fn write(path: &Path, saved: &[Saved]) -> rusqlite::Result<()> {
    write_with(path, saved, &contract)
}

/// [`write`] under the contracts `contract_of` states (a test's earlier install).
fn write_with(
    path: &Path,
    saved: &[Saved],
    contract_of: &dyn Fn(Model) -> String,
) -> rusqlite::Result<()> {
    let mut conn = open(path)?;
    let tx = conn.transaction()?;
    {
        let mut stmt = tx.prepare(
            "INSERT OR REPLACE INTO saved_model \
             (topic, schema, contract, snapshot_id, generated_at, published_at_us, body) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        )?;
        for one in saved {
            stmt.execute(params![
                one.model.topic(),
                one.published.schema,
                contract_of(one.model),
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
    /// A thread saving what is offered to the file at `path` — each model at most once every
    /// [`SAVE_EVERY_US`], what is due written every [`LOOK_EVERY`]; `None` when no thread starts.
    pub fn start(path: PathBuf) -> Option<Saver> {
        let (queue, offers) = std::sync::mpsc::sync_channel(QUEUE);
        std::thread::Builder::new()
            .name("desk-saved-models".to_string())
            .spawn(move || save_loop(&path, &offers))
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
fn save_loop(path: &Path, offers: &Receiver<Saved>) {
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
        match write(path, &batch) {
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
    use serde_json::json;

    fn snapshot(model: Model, at_us: i64) -> Saved {
        let (_, schema) = model.identity();
        Saved {
            model,
            published: Arc::new(Published::build(
                schema,
                &json!({"state": "OK", "model": model.topic()}),
                &[],
                at_us,
                String::new(),
                Effort::Dynamic,
            )),
            published_at_us: at_us,
        }
    }

    fn scratch(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("desk-saved-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    /// The next install (another executable) whose model has the contract the saved copy was
    /// written under serves it — envelope, id, instant as published; a model whose contract moved
    /// (its golden regenerated) is not served, the others still are; nor is a copy of another
    /// schema, of another envelope or in a file of another format (emptied).
    #[test]
    fn a_saved_snapshot_is_served_to_the_next_install_while_its_contract_stands() {
        let dir = scratch("contract");
        let file = path(&dir);
        let at = 1_793_000_000_000_000;
        let safety = snapshot(Model::Safety, at);
        let auto = snapshot(Model::RuntimeAutoUs, at + 1);
        // The install that saved them: this executable's contracts.
        write(&file, &[safety.clone(), auto.clone()]).unwrap();
        // The next install, the contracts unchanged.
        let (back, why) = load(&file);
        assert!(why.is_none(), "{why:?}");
        assert_eq!(back.len(), 2);
        let served = back.iter().find(|s| s.model == Model::Safety).unwrap();
        assert_eq!(served.published_at_us, at);
        assert_eq!(served.published.body, safety.published.body);
        assert_eq!(served.published.snapshot_id, safety.published.snapshot_id);
        assert_eq!(served.published.generated_at, safety.published.generated_at);
        // The next install moved the runtime model's golden: that one is not served.
        let moved = |model: Model| {
            if model == Model::RuntimeAutoUs {
                contract_of(
                    model.identity().1,
                    &[b"{\"data\": {\"moved\": true}}".as_slice()],
                )
            } else {
                contract(model)
            }
        };
        let (back, _) = load_with(&file, &moved);
        let models: Vec<Model> = back.iter().map(|s| s.model).collect();
        assert_eq!(models, [Model::Safety], "the moved contract is not served");
        // Saved under the old executable key (another contract string): none.
        write_with(&file, std::slice::from_ref(&safety), &|_: Model| {
            "0123456789abcdef".to_string()
        })
        .unwrap();
        assert!(load(&file).0.iter().all(|s| s.model != Model::Safety));
        // Another envelope (a key this executable's envelope does not have): not served.
        let mut body: Value = serde_json::from_slice(&safety.published.body).unwrap();
        body["extra"] = json!(1);
        let other = Saved {
            published: Arc::new(Published::saved(
                safety.published.schema,
                safety.published.snapshot_id.clone(),
                safety.published.generated_at.clone(),
                serde_json::to_vec(&body).unwrap(),
            )),
            ..safety.clone()
        };
        write(&file, &[other]).unwrap();
        assert!(load(&file).0.iter().all(|s| s.model != Model::Safety));
        // A schema the model no longer has.
        write(&file, std::slice::from_ref(&safety)).unwrap();
        Connection::open(&file)
            .unwrap()
            .execute("UPDATE saved_model SET schema = 'ui.old.v0'", [])
            .unwrap();
        assert!(load(&file).0.is_empty(), "another schema");
        // Another format: emptied.
        Connection::open(&file)
            .unwrap()
            .pragma_update(None, "user_version", 1)
            .unwrap();
        assert!(load(&file).0.is_empty());
        let rows: i64 = Connection::open(&file)
            .unwrap()
            .query_row("SELECT count(*) FROM saved_model", [], |r| r.get(0))
            .unwrap();
        assert_eq!(rows, 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A contract is the schema and what pins the document, never the executable: the same in
    /// every call, apart between the two markets of one schema (their goldens differ), moved by a
    /// pinned text's change and not by its line endings.
    #[test]
    fn a_contract_is_what_pins_the_document() {
        for model in Model::ALL {
            let c = contract(model);
            assert_eq!(c, contract(model));
            assert!(c.starts_with(model.identity().1), "{c}");
            assert!(!pins(model).is_empty(), "{}", model.topic());
        }
        assert_ne!(
            contract(Model::RuntimeAutoKr),
            contract(Model::RuntimeAutoUs)
        );
        assert_ne!(contract(Model::AtlasMapKr), contract(Model::AtlasMapUs));
        let schema = "ui.safety.v1";
        assert_eq!(
            contract_of(schema, &[b"{\r\n  \"a\": 1\r\n}\r\n".as_slice()]),
            contract_of(schema, &[b"{\n  \"a\": 1\n}\n".as_slice()]),
            "line endings are no contract"
        );
        assert_ne!(
            contract_of(schema, &[b"{\"a\": 1}".as_slice()]),
            contract_of(schema, &[b"{\"a\": 2}".as_slice()])
        );
        assert_ne!(
            contract_of(schema, &[b"ab".as_slice(), b"c".as_slice()]),
            contract_of(schema, &[b"a".as_slice(), b"bc".as_slice()]),
            "the texts' bounds count"
        );
        // Every golden pinned is a JSON document (a path moved to another file would not be).
        for model in Model::ALL {
            for text in pins(model) {
                let json = serde_json::from_slice::<Value>(text);
                assert!(
                    json.is_ok() || std::str::from_utf8(text).is_ok_and(|t| t.contains("fn ")),
                    "{}",
                    model.topic()
                );
            }
        }
        assert!(this_envelope().is_some());
    }
}
