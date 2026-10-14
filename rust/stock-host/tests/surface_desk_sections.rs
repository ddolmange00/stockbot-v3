//! The desk section store (`data/observe/desk_sections.sqlite`, `desk_sections.v2`) as the
//! source of the export digest (`legacy_import::desk_sections`): the frozen sections and the
//! collector's observations it carries. The projected sections' parity with the Python
//! projection is `tests/surface_desk_projection.rs`.
//!
//! Store rules: rows newer than the last import only, the heartbeat dating cutoff-dated
//! sections, removals, a replaced store reloaded whole, a store that exists but is not readable
//! (or is not v2) is `UNREADABLE` (never the old file), a seeded store without a run is `STALE`.

#[path = "support/legacy_repo.rs"]
mod legacy_repo;

use legacy_repo::{FixedProcess, LegacyRepo, now_a};
use rusqlite::{Connection, params};
use serde_json::{Value, json};
use stock_host::legacy_import::desk_sections::REL_PATH;
use stock_host::legacy_import::{Importer, SourceId, SourceStatus};
use stock_host::surface_http::models::{self, Context};
use stock_host::surface_http::runtime::{RuntimeConfig, RuntimeRead};
use stock_host::surface_http::system_ext::{self, SystemReader};

fn create_store(path: &std::path::Path, schema: &str) -> Connection {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let conn = Connection::open(path).unwrap();
    conn.execute_batch(
        "PRAGMA journal_mode=DELETE;
         CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
         CREATE TABLE section (name TEXT PRIMARY KEY, payload TEXT NOT NULL,
             content_hash TEXT NOT NULL, revision INTEGER NOT NULL,
             written_at_utc TEXT NOT NULL, origin TEXT NOT NULL);
         CREATE TABLE observation (name TEXT PRIMARY KEY, payload TEXT NOT NULL,
             content_hash TEXT NOT NULL, revision INTEGER NOT NULL, fetched_at_utc TEXT NOT NULL);",
    )
    .unwrap();
    put_meta(&conn, "schema", schema);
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
         VALUES (?1, ?2, 'h', ?3, 't', 'LEGACY_FROZEN')
         ON CONFLICT(name) DO UPDATE SET payload = excluded.payload, revision = excluded.revision",
        params![name, payload.to_string(), revision],
    )
    .unwrap();
}

fn put_observation(conn: &Connection, name: &str, payload: &Value, revision: i64) {
    conn.execute(
        "INSERT INTO observation(name, payload, content_hash, revision, fetched_at_utc)
         VALUES (?1, ?2, 'h', ?3, 't')
         ON CONFLICT(name) DO UPDATE SET payload = excluded.payload, revision = excluded.revision",
        params![name, payload.to_string(), revision],
    )
    .unwrap();
}

fn imported(repo: &LegacyRepo) -> Importer {
    let mut importer = Importer::new(repo.root());
    importer.poll_at(now_a());
    importer
}

/// The Python job's facts as of its run `at` (`fetched_at_utc`; `None` = a job that states no
/// time).
fn facts(mode: &str, at: Option<&str>) -> Value {
    json!({"schema": "desk_job_facts.v1", "mode": mode, "env": "prod",
           "order_capability": {"status": "DISABLED", "reason": "SHADOW_READ_ONLY"},
           "fetched_at_utc": at})
}

#[test]
fn only_newer_rows_are_read_and_the_heartbeat_redates_cutoff_sections() {
    let repo = LegacyRepo::empty("desk-incremental");
    let conn = create_store(&repo.root().join(REL_PATH), "desk_sections.v2");
    put_meta(&conn, "store_id", "store-a");
    put_meta(&conn, "revision", "1");
    put_meta(&conn, "surface_schema", "surface_snapshot.v1");
    put_meta(&conn, "generated_at_utc", "2026-09-23T03:00:00+00:00");
    put_section(
        &conn,
        "positions",
        &json!({"rows": [], "health": "LIVE"}),
        1,
    );
    put_section(
        &conn,
        "sector_rs",
        &json!({"sectors": [], "as_of": "2026-09-22"}),
        1,
    );
    // A retired scan section the store still holds (③, lead 6e 2026-10-14): no longer
    // frozen, so never imported.
    put_section(
        &conn,
        "candidates",
        &json!({"items": [], "count": 0, "as_of": "2026-09-22"}),
        1,
    );
    put_observation(
        &conn,
        "job_facts",
        &facts("shadow", Some("2026-09-23T02:58:00+00:00")),
        1,
    );

    let mut importer = Importer::new(repo.root());
    assert!(
        importer
            .poll_at(now_a())
            .contains(SourceId::SurfaceSnapshot)
    );
    let digest = importer.sources.surface.outcome.loaded().unwrap();
    // A frozen section without a time of its own: dated by the heartbeat.
    assert_eq!(
        digest.section("positions").unwrap().as_of,
        Some(json!("2026-09-23T03:00:00+00:00"))
    );
    // `system` is dated by the job's own time only (`OWN_TIME_ONLY`), never the heartbeat.
    assert_eq!(
        digest.section("system").unwrap().as_of,
        Some(json!("2026-09-23T02:58:00+00:00"))
    );
    assert_eq!(
        digest.section("sector_rs").unwrap().as_of,
        Some(json!("2026-09-22"))
    );
    assert!(digest.section("candidates").is_none());
    assert_eq!(digest.field("system", "mode"), Some(&json!("shadow")));
    // The metadata blocks are never dated.
    assert!(digest.section("section_health").unwrap().as_of.is_none());
    // A frozen section's producer is retired: its index entry says so, not the seed's health.
    assert_eq!(
        digest.field("section_health", "positions"),
        Some(&json!("RETIRED_PRODUCER"))
    );

    // Unchanged store and sources: nothing re-imported.
    assert!(
        !importer
            .poll_at(now_a())
            .contains(SourceId::SurfaceSnapshot)
    );

    // A heartbeat-only run (another writer: the Python job did not run) re-dates the
    // cutoff-dated sections and nothing else — `system` keeps the job's time.
    std::thread::sleep(std::time::Duration::from_millis(20));
    put_meta(&conn, "generated_at_utc", "2026-09-23T03:02:00+00:00");
    assert!(
        importer
            .poll_at(now_a())
            .contains(SourceId::SurfaceSnapshot)
    );
    let digest = importer.sources.surface.outcome.loaded().unwrap();
    assert_eq!(
        digest.generated_at_utc,
        Some(json!("2026-09-23T03:02:00+00:00"))
    );
    assert_eq!(
        digest.section("positions").unwrap().as_of,
        Some(json!("2026-09-23T03:02:00+00:00"))
    );
    assert_eq!(
        digest.section("system").unwrap().as_of,
        Some(json!("2026-09-23T02:58:00+00:00"))
    );
    assert_eq!(
        digest.section("sector_rs").unwrap().as_of,
        Some(json!("2026-09-22"))
    );

    // A newer observation re-projects (the job's next run moves `system` to its time); a
    // removed frozen row leaves the digest.
    std::thread::sleep(std::time::Duration::from_millis(20));
    put_observation(
        &conn,
        "job_facts",
        &facts("live", Some("2026-09-23T03:04:00+00:00")),
        2,
    );
    conn.execute("DELETE FROM section WHERE name = 'sector_rs'", [])
        .unwrap();
    put_meta(&conn, "revision", "2");
    assert!(
        importer
            .poll_at(now_a())
            .contains(SourceId::SurfaceSnapshot)
    );
    let digest = importer.sources.surface.outcome.loaded().unwrap();
    assert_eq!(digest.field("system", "mode"), Some(&json!("live")));
    assert_eq!(
        digest.section("system").unwrap().as_of,
        Some(json!("2026-09-23T03:04:00+00:00"))
    );
    assert!(digest.section("sector_rs").is_none());
    assert!(digest.field("section_health", "sector_rs").is_none());

    // A replaced store (another store_id) is reloaded whole.
    std::thread::sleep(std::time::Duration::from_millis(20));
    put_meta(&conn, "store_id", "store-b");
    put_meta(&conn, "revision", "1");
    assert!(
        importer
            .poll_at(now_a())
            .contains(SourceId::SurfaceSnapshot)
    );
    let digest = importer.sources.surface.outcome.loaded().unwrap();
    assert_eq!(digest.field("system", "mode"), Some(&json!("live")));
    assert!(digest.section("positions").is_some());
    assert!(digest.section("section_health").is_some());
}

/// Job facts that state no time (a job before 2026-10-14) leave `system` without a time — never
/// the heartbeat's, which any writer moves — and say why, up to the system page's section list.
#[test]
fn a_system_without_the_jobs_time_is_undated_not_dated_by_the_heartbeat() {
    let repo = LegacyRepo::empty("desk-system-undated");
    let conn = create_store(&repo.root().join(REL_PATH), "desk_sections.v2");
    put_meta(&conn, "store_id", "store-a");
    put_meta(&conn, "revision", "1");
    put_meta(&conn, "surface_schema", "surface_snapshot.v1");
    put_meta(&conn, "generated_at_utc", "2026-09-23T03:00:00+00:00");
    put_section(
        &conn,
        "positions",
        &json!({"rows": [], "health": "LIVE"}),
        1,
    );
    put_observation(&conn, "job_facts", &facts("shadow", None), 1);
    let importer = imported(&repo);
    let digest = importer.sources.surface.outcome.loaded().unwrap();
    assert_eq!(digest.field("system", "mode"), Some(&json!("shadow")));
    assert_eq!(digest.section("system").unwrap().as_of, None);
    let why = digest
        .field("system", "fetched_at_utc_blank_reason")
        .cloned()
        .expect("the reason the system section has no time");
    assert_eq!(why["code"], "UNJUDGEABLE");
    assert_eq!(
        why["input"],
        "desk_sections.sqlite observation job_facts.fetched_at_utc"
    );
    assert_eq!(
        digest.section("positions").unwrap().as_of,
        Some(json!("2026-09-23T03:00:00+00:00"))
    );
    // The system page's section list carries that reason, not a bare "no time".
    let read = RuntimeRead::poll(
        &RuntimeConfig {
            state_dirs: Vec::new(),
            shadow_configs: Vec::new(),
        },
        now_a(),
    );
    let mut reader = SystemReader::new(repo.root());
    reader.poll(now_a());
    let health = system_ext::data_health(&reader, &importer, &read);
    let rows = health.data["sections"]["rows"].as_array().unwrap();
    let system = rows.iter().find(|row| row["name"] == "system").unwrap();
    assert_eq!(system["as_of"], Value::Null);
    assert_eq!(system["as_of_blank_reason"], why);
    let positions = rows.iter().find(|row| row["name"] == "positions").unwrap();
    assert!(positions["as_of"].is_string());
}

#[test]
fn a_store_that_cannot_be_read_is_unreadable_not_the_old_file() {
    for schema in ["desk_sections.v0", "desk_sections.v1"] {
        let repo = LegacyRepo::full("desk-unreadable");
        // The legacy export is still there; the store's presence decides.
        drop(create_store(&repo.root().join(REL_PATH), schema));
        let importer = imported(&repo);
        let state = importer.file_state(SourceId::SurfaceSnapshot);
        assert_eq!(state.status, SourceStatus::Unreadable, "{schema}");
        assert_eq!(state.path, REL_PATH);
        assert!(state.reason.unwrap().contains(schema));
    }

    // A seeded store without a run yet has no export time: STALE, never fresh.
    let fresh = LegacyRepo::full("desk-seeded");
    fresh.remove(SourceId::SurfaceSnapshot);
    let conn = create_store(&fresh.root().join(REL_PATH), "desk_sections.v2");
    put_meta(&conn, "store_id", "s");
    put_meta(&conn, "revision", "1");
    put_meta(&conn, "surface_schema", "surface_snapshot.v1");
    put_section(
        &conn,
        "candidates",
        &json!({"items": [], "as_of": "2026-09-25T07:00:00+00:00"}),
        1,
    );
    drop(conn);
    let importer = imported(&fresh);
    let safety = models::safety(&Context::new(&importer, &FixedProcess::gone(), now_a()));
    assert_eq!(safety.data["surface_snapshot"]["status"], "STALE");
    assert_eq!(safety.data["surface_snapshot"]["as_of"], Value::Null);
    // No collector facts yet: mode/env/order capability are unknown, never assumed.
    assert_eq!(safety.data["mode"], Value::Null);
    assert_eq!(safety.data["order_capability"], Value::Null);
}
