//! The desk section store (`data/observe/desk_sections.sqlite`, `desk_sections.v1`) as the
//! source of the export digest (`legacy_import::desk_sections`).
//!
//! Parity: the same export written the way the Python job writes it — one row per top-level
//! section, `as_of` left out where the export's envelope used its cutoff — gives the same
//! digest, and the same read models, as the export file. Plus the store-only rules: rows
//! newer than the last import only, the heartbeat dating cutoff-dated sections, removals, a
//! store that exists but is not readable is `UNREADABLE` (never the old file).

#[path = "support/legacy_repo.rs"]
mod legacy_repo;

use legacy_repo::{FixedProcess, LegacyRepo, now_a};
use rusqlite::{Connection, params};
use serde_json::{Map, Value, json};
use stock_host::legacy_import::desk_sections::REL_PATH;
use stock_host::legacy_import::{Importer, SourceId, SourceStatus};
use stock_host::surface_http::briefing::{self, NameIndex, View};
use stock_host::surface_http::models::{self, Context, ModelOutput};

/// The two metadata blocks the export never envelopes.
const UNENVELOPED: [&str; 2] = ["producer_roots", "section_health"];

/// The fixture export as the Python export writes it: every object section carries an
/// `as_of` (its own time, else the export cutoff — `_finalize_surface_snapshot`).
fn enveloped_export(repo: &LegacyRepo) -> Map<String, Value> {
    repo.edit_snapshot(|document| {
        let cutoff = document["generated_at_utc"].clone();
        for (name, section) in document.as_object_mut().unwrap() {
            if UNENVELOPED.contains(&name.as_str()) {
                continue;
            }
            if let Some(section) = section.as_object_mut()
                && !section.get("as_of").is_some_and(Value::is_string)
            {
                section.insert("as_of".into(), cutoff.clone());
            }
        }
    });
    let text = std::fs::read_to_string(repo.path(SourceId::SurfaceSnapshot)).unwrap();
    serde_json::from_str::<Value>(&text)
        .unwrap()
        .as_object()
        .unwrap()
        .clone()
}

fn create_store(path: &std::path::Path) -> Connection {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let conn = Connection::open(path).unwrap();
    conn.execute_batch(
        "PRAGMA journal_mode=DELETE;
         CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
         CREATE TABLE section (name TEXT PRIMARY KEY, payload TEXT NOT NULL,
             content_hash TEXT NOT NULL, revision INTEGER NOT NULL,
             written_at_utc TEXT NOT NULL, origin TEXT NOT NULL);
         CREATE TABLE axis_fetch (name TEXT PRIMARY KEY, fetched_at_utc TEXT NOT NULL);",
    )
    .unwrap();
    conn
}

fn put_meta(conn: &Connection, key: &str, value: &str) {
    conn.execute(
        "INSERT INTO meta(key, value) VALUES (?1, ?2)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        params![key, value],
    )
    .unwrap();
}

fn put_section(conn: &Connection, name: &str, payload: &Value, revision: i64) {
    conn.execute(
        "INSERT INTO section(name, payload, content_hash, revision, written_at_utc, origin)
         VALUES (?1, ?2, 'h', ?3, 't', 'DESK_JOB')
         ON CONFLICT(name) DO UPDATE SET payload = excluded.payload, revision = excluded.revision",
        params![name, payload.to_string(), revision],
    )
    .unwrap();
}

/// Writes `export` as the Python job would: rows per section, the cutoff `as_of` left out.
fn store_from_export(repo: &LegacyRepo, export: &Map<String, Value>) {
    let conn = create_store(&repo.root().join(REL_PATH));
    let cutoff = export["generated_at_utc"].clone();
    put_meta(&conn, "schema", "desk_sections.v1");
    put_meta(&conn, "store_id", "store-a");
    put_meta(&conn, "revision", "1");
    put_meta(&conn, "surface_schema", export["schema_version"].as_str().unwrap());
    put_meta(&conn, "generated_at_utc", cutoff.as_str().unwrap());
    for (name, value) in export {
        if matches!(name.as_str(), "schema_version" | "generated_at_utc") {
            continue;
        }
        let mut payload = value.clone();
        if let Some(section) = payload.as_object_mut()
            && section.get("as_of") == Some(&cutoff)
        {
            section.remove("as_of");
        }
        put_section(&conn, name, &payload, 1);
    }
}

fn imported(repo: &LegacyRepo) -> Importer {
    let mut importer = Importer::new(repo.root());
    importer.poll_at(now_a());
    importer
}

fn digest_text(importer: &Importer) -> String {
    format!("{:#?}", importer.sources.surface.outcome.loaded().expect("a digest"))
}

fn models_of(importer: &Importer) -> Vec<(&'static str, Value)> {
    let ctx = Context::new(importer, &FixedProcess::gone(), now_a());
    let s = &importer.sources;
    let names = NameIndex::build(&s.kr_master.outcome, &s.us_master.outcome);
    let view = View::new(&ctx, &names);
    let data = |output: ModelOutput| output.data;
    vec![
        ("safety", data(models::safety(&ctx))),
        ("index_strip", data(models::index_strip(&ctx))),
        ("briefing", data(briefing::briefing(&view))),
        ("sector_flow", data(briefing::sector_flow(&view))),
        ("calendar", data(briefing::calendar(&view))),
        ("event_radar", data(briefing::event_radar(&view))),
        ("automation", data(briefing::automation(&view))),
        ("candidates", data(briefing::candidates(&view, None))),
        ("report_index", data(briefing::report_index(&view))),
    ]
}

#[test]
fn the_store_gives_the_export_digest_and_read_models() {
    // One root (the export's producer_roots name its state directory): read the export,
    // then replace it by the store written from the same export and read again.
    let repo = LegacyRepo::full("desk-parity");
    let export = enveloped_export(&repo);
    let from_file = imported(&repo);
    let file_digest = digest_text(&from_file);
    let file_models = models_of(&from_file);
    repo.remove(SourceId::SurfaceSnapshot);
    store_from_export(&repo, &export);

    let from_store = imported(&repo);
    assert_eq!(
        from_store.file_state(SourceId::SurfaceSnapshot).status,
        SourceStatus::Ok
    );
    assert_eq!(from_store.file_state(SourceId::SurfaceSnapshot).path, REL_PATH);
    assert_eq!(digest_text(&from_store), file_digest);
    for ((name, left), (_, right)) in models_of(&from_store).into_iter().zip(file_models) {
        assert_eq!(left, right, "read model {name}");
    }
}

#[test]
fn only_newer_rows_are_read_and_the_heartbeat_redates_cutoff_sections() {
    let repo = LegacyRepo::full("desk-incremental");
    repo.remove(SourceId::SurfaceSnapshot);
    let conn = create_store(&repo.root().join(REL_PATH));
    put_meta(&conn, "schema", "desk_sections.v1");
    put_meta(&conn, "store_id", "store-a");
    put_meta(&conn, "revision", "1");
    put_meta(&conn, "surface_schema", "surface_snapshot.v1");
    put_meta(&conn, "generated_at_utc", "2026-09-23T03:00:00+00:00");
    put_section(&conn, "system", &json!({"mode": "shadow", "health": "LIVE"}), 1);
    put_section(&conn, "kr_earnings", &json!({"rows": [], "as_of": "2026-09-22"}), 1);
    put_section(&conn, "section_health", &json!({"system": "LIVE", "kr_earnings": "LIVE"}), 1);

    let mut importer = Importer::new(repo.root());
    assert!(importer.poll_at(now_a()).contains(SourceId::SurfaceSnapshot));
    let digest = importer.sources.surface.outcome.loaded().unwrap();
    assert_eq!(
        digest.section("system").unwrap().as_of,
        Some(json!("2026-09-23T03:00:00+00:00"))
    );
    assert_eq!(digest.section("kr_earnings").unwrap().as_of, Some(json!("2026-09-22")));
    // The metadata block is never dated: no "as_of" entry joins the health index.
    assert_eq!(digest.section("section_health").unwrap().fields.len(), 2);

    // Unchanged file: nothing re-imported.
    assert!(!importer.poll_at(now_a()).contains(SourceId::SurfaceSnapshot));

    // A heartbeat-only run re-dates the cutoff-dated section and nothing else.
    std::thread::sleep(std::time::Duration::from_millis(20));
    put_meta(&conn, "generated_at_utc", "2026-09-23T03:02:00+00:00");
    assert!(importer.poll_at(now_a()).contains(SourceId::SurfaceSnapshot));
    let digest = importer.sources.surface.outcome.loaded().unwrap();
    assert_eq!(digest.generated_at_utc, Some(json!("2026-09-23T03:02:00+00:00")));
    assert_eq!(
        digest.section("system").unwrap().as_of,
        Some(json!("2026-09-23T03:02:00+00:00"))
    );
    assert_eq!(digest.section("kr_earnings").unwrap().as_of, Some(json!("2026-09-22")));

    // A newer row replaces its section; a removed row leaves the digest.
    std::thread::sleep(std::time::Duration::from_millis(20));
    put_section(&conn, "system", &json!({"mode": "live", "health": "LIVE"}), 2);
    conn.execute("DELETE FROM section WHERE name = 'kr_earnings'", []).unwrap();
    put_meta(&conn, "revision", "2");
    assert!(importer.poll_at(now_a()).contains(SourceId::SurfaceSnapshot));
    let digest = importer.sources.surface.outcome.loaded().unwrap();
    assert_eq!(digest.field("system", "mode"), Some(&json!("live")));
    assert!(digest.section("kr_earnings").is_none());

    // A replaced store (another store_id) is reloaded whole.
    std::thread::sleep(std::time::Duration::from_millis(20));
    put_meta(&conn, "store_id", "store-b");
    put_meta(&conn, "revision", "1");
    assert!(importer.poll_at(now_a()).contains(SourceId::SurfaceSnapshot));
    let digest = importer.sources.surface.outcome.loaded().unwrap();
    assert_eq!(digest.field("system", "mode"), Some(&json!("live")));
    assert!(digest.section("section_health").is_some());
}

#[test]
fn a_store_that_cannot_be_read_is_unreadable_not_the_old_file() {
    let repo = LegacyRepo::full("desk-unreadable");
    // The legacy export is still there; the store's presence decides.
    let conn = create_store(&repo.root().join(REL_PATH));
    put_meta(&conn, "schema", "desk_sections.v0");
    drop(conn);
    let importer = imported(&repo);
    let state = importer.file_state(SourceId::SurfaceSnapshot);
    assert_eq!(state.status, SourceStatus::Unreadable);
    assert_eq!(state.path, REL_PATH);
    assert!(state.reason.unwrap().contains("desk_sections.v0"));

    // A seeded store without a run yet has no export time: STALE, never fresh.
    let fresh = LegacyRepo::full("desk-seeded");
    fresh.remove(SourceId::SurfaceSnapshot);
    let conn = create_store(&fresh.root().join(REL_PATH));
    put_meta(&conn, "schema", "desk_sections.v1");
    put_meta(&conn, "store_id", "s");
    put_meta(&conn, "revision", "1");
    put_meta(&conn, "surface_schema", "surface_snapshot.v1");
    put_section(&conn, "candidates", &json!({"items": [], "as_of": "2026-09-25T07:00:00+00:00"}), 1);
    drop(conn);
    let importer = imported(&fresh);
    let safety = models::safety(&Context::new(&importer, &FixedProcess::gone(), now_a()));
    assert_eq!(safety.data["surface_snapshot"]["status"], "STALE");
    assert_eq!(safety.data["surface_snapshot"]["as_of"], Value::Null);
}
