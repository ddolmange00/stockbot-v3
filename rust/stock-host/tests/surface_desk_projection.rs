//! The Rust desk projection (`legacy_import::desk_projection`) against the Python projection it
//! replaced (`stockbot.surface.desk_sections.reference`, deleted in STR-25), frozen in
//! `tests/fixtures/desk_projection/expected.json` by `gen_expected.py` on the inputs in
//! `tests/fixtures/desk_projection/sources/`.
//!
//! * every projected section equals the Python section (three cases: the full inputs at two
//!   cutoffs ten days apart, and an empty root with an empty store);
//! * the digest and the nine read models built from the store + projection equal those built
//!   from a legacy export that carries the Python sections;
//! * a changed source re-projects its section only; the store heartbeat re-dates cutoff-dated
//!   sections; a damaged cache is that section's `BROKEN`, not the others'.
//!
//! `sector_flow` has no Python projection to match: it was a frozen section until its producer
//! came back (`scripts/ops/data_jobs/sector_flow.py`), and is projected here from the live
//! snapshot (`sources/observe/sector_flow_snapshot_KR.json`, dated like the frozen row it replaces
//! so the `briefing_session` anchors still equal the Python ones). It is checked on its own
//! ([`the_live_sector_flow_snapshot_replaces_the_frozen_row`]).

#[path = "support/legacy_repo.rs"]
mod legacy_repo;

use std::path::{Path, PathBuf};

use legacy_repo::{FixedProcess, LegacyRepo};
use rusqlite::{Connection, params};
use serde_json::{Map, Value, json};
use stock_host::legacy_import::desk_projection::macro_release::YAHOO_RETIRED_NOTE;
use stock_host::legacy_import::desk_projection::{DEFAULT_SOURCE, RETIRED};
use stock_host::legacy_import::desk_sections::REL_PATH;
use stock_host::legacy_import::py::parse_iso_text;
use stock_host::legacy_import::{Importer, SourceId, SourceStatus};
use stock_host::surface_http::briefing::{self, NameIndex, View};
use stock_host::surface_http::market_context::LakeFeatures;
use stock_host::surface_http::models::{self, Context, ModelOutput};

/// The Python reference's default envelope `source`.
const PYTHON_SOURCE: &str = "stockbot.surface.desk_sections";
/// The Python night axis' source, from when it read Yahoo (the frozen reference's spelling).
const PYTHON_NIGHT_SOURCE: &str = "binance+hyperliquid+yahoo+kis";
/// The collector's night axis source since the Yahoo reads went (`desk_collect::night`).
const NIGHT_SOURCE: &str = "binance+hyperliquid+kis";
/// The section projected from the live producer since it left `FROZEN` (no Python projection).
const SECTOR_FLOW: &str = "sector_flow";
/// The USD/KRW axis (memo 2026-10-12 §1.3) — newer than the frozen Python reference, like
/// `sector_flow` the Rust projection's own.
const FX_LIVE: &str = "fx_live";
/// Retired with the Bybit reads (2026-10-18, Bybit's terms of service §6.3(k) bar automated
/// retrieval): the frozen Python reference still carries the section and its `section_health`
/// entry; the Rust projection has neither.
const TOKENIZED_MARKETS: &str = "tokenized_markets";
/// Why `kr_macro_calendar` shows no Bank of Korea MPC meeting (9e0bd2692, 2026-10-18: the
/// hand-declared BOK table) — newer than the frozen Python reference, which has no BOK cache and
/// no such field: like `fx_live`, the Rust projection's own.
const BOK_MPC_BLANK_REASON: &str = "bok_mpc_blank_reason";

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/desk_projection")
}

fn read_json(path: &Path) -> Value {
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn expected() -> Value {
    read_json(&fixtures().join("expected.json"))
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

/// `<root>/data/state` from `sources/state`, with the two SQLite stores built from their JSON
/// rows exactly as `gen_expected.py` builds them, and `<root>/data/observe` from
/// `sources/observe` (the live sector flow snapshot — not a `gen_expected.py` input).
fn install_state(root: &Path) {
    let sources = fixtures().join("sources");
    let state = root.join("data").join("state");
    copy_tree(&sources.join("state"), &state);
    copy_tree(&sources.join("observe"), &root.join("data").join("observe"));
    let macro_db = Connection::open(state.join("macro_releases.sqlite3")).unwrap();
    macro_db
        .execute_batch(
            "CREATE TABLE macro_release_snapshots (event_id TEXT NOT NULL,
               captured_at_utc TEXT NOT NULL, source_type TEXT NOT NULL,
               payload_json TEXT NOT NULL, raw_sha256 TEXT NOT NULL,
               PRIMARY KEY (event_id, captured_at_utc, source_type));",
        )
        .unwrap();
    for row in read_json(&sources.join("macro_release_snapshots.json"))
        .as_array()
        .unwrap()
    {
        let row: Vec<&str> = row
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect();
        macro_db
            .execute(
                "INSERT INTO macro_release_snapshots VALUES (?1, ?2, ?3, ?4, ?5)",
                params![row[0], row[1], row[2], row[3], row[4]],
            )
            .unwrap();
    }
    drop(macro_db);
    let figures = Connection::open(state.join("public_figure_posts.sqlite3")).unwrap();
    figures
        .execute_batch(
            "CREATE TABLE public_figure_posts (post_id TEXT PRIMARY KEY, person_id TEXT NOT NULL,
               published_at_utc TEXT NOT NULL, collected_at_utc TEXT NOT NULL,
               source_url TEXT NOT NULL, raw_title TEXT, raw_excerpt TEXT,
               raw_sha256 TEXT NOT NULL, mapped_symbols_json TEXT NOT NULL,
               interpretation_json TEXT, payload_json TEXT NOT NULL);",
        )
        .unwrap();
    for post in read_json(&sources.join("public_figure_posts.json"))
        .as_array()
        .unwrap()
    {
        let column = |key: &str| post.get(key).and_then(Value::as_str).map(str::to_string);
        figures
            .execute(
                "INSERT INTO public_figure_posts VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
                params![
                    column("post_id"),
                    column("person_id"),
                    column("published_at_utc"),
                    column("collected_at_utc"),
                    column("source_url"),
                    column("raw_title"),
                    column("raw_excerpt"),
                    column("raw_sha256"),
                    column("mapped_symbols_json"),
                    column("interpretation_json"),
                    column("payload_json"),
                ],
            )
            .unwrap();
    }
}

/// A `desk_sections.v2` store with the given frozen sections and observations.
fn write_store(
    root: &Path,
    frozen: &Map<String, Value>,
    observations: &Map<String, Value>,
    heartbeat: Option<&str>,
) -> Connection {
    let path = root.join(REL_PATH);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let conn = Connection::open(&path).unwrap();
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
    put_meta(&conn, "schema", "desk_sections.v2");
    put_meta(&conn, "store_id", "store-a");
    put_meta(&conn, "revision", "1");
    put_meta(&conn, "surface_schema", "surface_snapshot.v1");
    if let Some(heartbeat) = heartbeat {
        put_meta(&conn, "generated_at_utc", heartbeat);
    }
    for (name, payload) in frozen {
        put_row(&conn, "section", name, payload, 1);
    }
    for (name, payload) in observations {
        put_row(&conn, "observation", name, payload, 1);
    }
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

fn put_row(conn: &Connection, table: &str, name: &str, payload: &Value, revision: i64) {
    let extra = if table == "section" {
        "written_at_utc, origin) VALUES (?1, ?2, 'h', ?3, 't', 'LEGACY_FROZEN')"
    } else {
        "fetched_at_utc) VALUES (?1, ?2, 'h', ?3, 't')"
    };
    conn.execute(
        &format!(
            "INSERT INTO {table}(name, payload, content_hash, revision, {extra}
             ON CONFLICT(name) DO UPDATE SET payload = excluded.payload, revision = excluded.revision"
        ),
        params![name, payload.to_string(), revision],
    )
    .unwrap();
}

fn store_inputs(expected: &Value) -> (Map<String, Value>, Map<String, Value>) {
    let store = read_json(&fixtures().join("sources/store.json"));
    let frozen = store["frozen"].as_object().unwrap().clone();
    let mut observations = store["observations"].as_object().unwrap().clone();
    observations.insert("kr_calendar".into(), expected["kr_calendar"].clone());
    (frozen, observations)
}

/// `usable_consensus`'s missing-consensus sentence (`desk_projection::macro_release`).
const CONSENSUS_SOURCE_RETIRED: &str = "설문 예상치 없음 — 수집하는 설문 원천이 없음(ForexFactory 는 약관이 복제·재배포를 금지해 2026-10-18 에 멈춤)";

/// Replaces every string equal to `from` inside `value` with `to`.
fn replace_text(value: &mut Value, from: &str, to: &str) {
    match value {
        Value::String(text) if text == from => *text = to.to_string(),
        Value::Object(map) => map.values_mut().for_each(|v| replace_text(v, from, to)),
        Value::Array(items) => items.iter_mut().for_each(|v| replace_text(v, from, to)),
        _ => {}
    }
}

/// What the Python reference still states of the retired sections (FIX-1021 B6), taken out as
/// the Rust projection has none of it: their `section_health` entries, the state layer's
/// population (the retired watchlist's rows) and the sector RS anchor of the briefing session.
fn retire(name: &str, section: &mut Value) {
    let Some(map) = section.as_object_mut() else {
        return;
    };
    match name {
        "section_health" => {
            for retired in RETIRED {
                map.remove(retired);
            }
        }
        "producer_roots" => {
            map.remove("state_population");
        }
        "briefing_session" => {
            for key in ["anchor_dates", "source_dates"] {
                if let Some(anchors) = map.get_mut(key).and_then(Value::as_object_mut) {
                    anchors.remove("sector_rs");
                }
            }
            if let Some(stale) = map.get_mut("stale_sources").and_then(Value::as_array_mut) {
                stale.retain(|row| row["section"] != "sector_rs");
            }
        }
        _ => {}
    }
}

/// Removes `key` from every object inside `value`.
fn drop_key(value: &mut Value, key: &str) {
    match value {
        Value::Object(map) => {
            map.remove(key);
            map.values_mut().for_each(|v| drop_key(v, key));
        }
        Value::Array(items) => items.iter_mut().for_each(|v| drop_key(v, key)),
        _ => {}
    }
}

/// The fields whose Python spelling is platform or producer specific, made comparable: the
/// default envelope source, the brief bodies (the projection carries their count) and the
/// brief-store error paths (`\` on Windows Python).
/// The keys the open-gap section gained with the walk-forward job (2026-10-25); a snapshot of
/// the old shape projects them as `null`, the frozen Python reference has none.
const GAP_WALK_FORWARD_KEYS: [&str; 5] = [
    "target_session",
    "cutoff_at",
    "interval_level",
    "validation_summary",
    "model",
];

fn normalized(name: &str, section: &Value) -> Value {
    let mut section = section.clone();
    // `sector_flow` is the Rust projection's own (no Python counterpart): checked on its own.
    if name == "section_health"
        && let Some(map) = section.as_object_mut()
    {
        map.remove(SECTOR_FLOW);
        map.remove(FX_LIVE);
        map.remove(TOKENIZED_MARKETS);
    }
    if name == "kr_macro_calendar"
        && let Some(map) = section.as_object_mut()
    {
        map.remove(BOK_MPC_BLANK_REASON);
    }
    retire(name, &mut section);
    // Retired with the Yahoo reads (2026-10-18, Yahoo's Terms of Service §4 item 9): the US index
    // futures axis and the Samsung GDR list, which the frozen Python reference still carries; an
    // unobserved night axis is the collector's blank (`desk_collect::night::kr_night_blank`),
    // whose source no longer names Yahoo.
    // The Rust projection says beside a stored Yahoo-measured reaction that the source is retired
    // (`desk_projection::macro_release::YAHOO_RETIRED_NOTE`); the frozen reference predates it.
    if matches!(name, "macro_release_analysis" | "public_figure_posts") {
        drop_key(&mut section, "source_note");
    }
    // The walk-forward open-gap job (2026-10-25, `scripts/ops/data_jobs/open_gap_forecast.py`)
    // added the target session, cutoff, band level, validation line and model block; the frozen
    // reference predates them (checked by `files::tests` and `surface_briefing`).
    if name == "open_gap_forecast"
        && let Some(map) = section.as_object_mut()
    {
        for key in GAP_WALK_FORWARD_KEYS {
            map.remove(key);
        }
    }
    // No survey-consensus source is collected since 2026-10-18 (ForexFactory's terms forbid
    // copying its calendar): the missing-consensus sentence names that; the frozen reference
    // still says the bare "설문 예상치 없음".
    if name == "macro_release_analysis" {
        replace_text(&mut section, "설문 예상치 없음", CONSENSUS_SOURCE_RETIRED);
    }
    if let Some(map) = section.as_object_mut() {
        match name {
            "us_market" => {
                map.remove("futures_live");
            }
            "kr_night_live" => {
                map.remove("gdr");
                if map.get("source").and_then(Value::as_str) == Some(PYTHON_NIGHT_SOURCE) {
                    map.insert("source".into(), json!(NIGHT_SOURCE));
                }
            }
            _ => {}
        }
    }
    if let Some(map) = section.as_object_mut() {
        if map
            .get("source")
            .and_then(Value::as_str)
            .is_some_and(|s| s == DEFAULT_SOURCE || s == PYTHON_SOURCE)
        {
            map.insert("source".into(), json!("<default>"));
        }
        if name == "market_briefs" {
            if let Some(kinds) = map.get_mut("kinds").and_then(Value::as_object_mut) {
                for block in kinds.values_mut() {
                    if let Some(items) = block.get("items").and_then(Value::as_array) {
                        let count = items.len();
                        block["items"] = json!(count);
                    }
                }
            }
            if let Some(errors) = map.get_mut("errors").and_then(Value::as_array_mut) {
                for error in errors {
                    if let Some(file) = error.get("file").and_then(Value::as_str) {
                        error["file"] = json!(file.replace('\\', "/"));
                    }
                }
            }
        }
    }
    section
}

/// The first path where two values differ (for a readable failure).
fn first_difference(path: &str, left: &Value, right: &Value) -> Option<String> {
    match (left, right) {
        (Value::Object(a), Value::Object(b)) => {
            for key in a.keys().chain(b.keys()) {
                let (x, y) = (a.get(key), b.get(key));
                if x != y {
                    return match (x, y) {
                        (Some(x), Some(y)) => first_difference(&format!("{path}.{key}"), x, y),
                        _ => Some(format!("{path}.{key}: {x:?} != {y:?}")),
                    };
                }
            }
            None
        }
        (Value::Array(a), Value::Array(b)) if a.len() == b.len() => a
            .iter()
            .zip(b)
            .enumerate()
            .find_map(|(i, (x, y))| first_difference(&format!("{path}[{i}]"), x, y)),
        _ if left != right => Some(format!(
            "{path}: rust {} != python {}",
            truncate(left),
            truncate(right)
        )),
        _ => None,
    }
}

fn truncate(value: &Value) -> String {
    let text = value.to_string();
    if text.len() > 400 {
        format!(
            "{}…",
            &text[..text.char_indices().nth(400).map_or(text.len(), |(i, _)| i)]
        )
    } else {
        text
    }
}

fn projected_for(case: &Value, expected: &Value, tag: &str) -> (LegacyRepo, Importer) {
    let repo = LegacyRepo::empty(tag);
    let (frozen, observations) = store_inputs(expected);
    if case["state"] == "full" {
        install_state(repo.root());
    } else {
        std::fs::create_dir_all(repo.root().join("data").join("state")).unwrap();
    }
    let empty = Map::new();
    let with_store = case["with_store"].as_bool().unwrap();
    drop(write_store(
        repo.root(),
        if with_store { &frozen } else { &empty },
        if with_store { &observations } else { &empty },
        Some("2026-09-23T03:00:00+00:00"),
    ));
    let mut importer = Importer::new(repo.root());
    importer.poll_at(parse_iso_text(case["now"].as_str().unwrap()).unwrap());
    (repo, importer)
}

#[test]
fn every_projected_section_equals_the_python_projection() {
    let expected = expected();
    let mut failures = Vec::new();
    for (case_name, case) in expected["cases"].as_object().unwrap() {
        let (_repo, importer) = projected_for(case, &expected, &format!("desk-golden-{case_name}"));
        assert_eq!(
            importer.file_state(SourceId::SurfaceSnapshot).status,
            SourceStatus::Ok,
            "{case_name}: {:?}",
            importer.file_state(SourceId::SurfaceSnapshot).reason
        );
        let projected = importer.desk_projection();
        let python = case["sections"].as_object().unwrap();
        assert_eq!(
            projected
                .keys()
                .filter(|name| *name != SECTOR_FLOW && *name != FX_LIVE)
                .collect::<Vec<_>>(),
            python
                .keys()
                .filter(|name| *name != TOKENIZED_MARKETS)
                .collect::<Vec<_>>(),
            "{case_name}: section names"
        );
        for (name, want) in python.iter().filter(|(name, _)| *name != TOKENIZED_MARKETS) {
            let got = normalized(name, &projected[name]);
            let want = normalized(name, want);
            if let Some(difference) = first_difference(name, &got, &want) {
                failures.push(format!("{case_name}: {difference}"));
            }
        }
    }
    assert!(
        failures.is_empty(),
        "{} sections differ:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

/// The legacy export the Python job would have written from the same inputs: the Python sections
/// and the export cutoff dating every section without a time — none of the retired sections
/// (FIX-1021 B6: the store path reads none of them either).
///
/// `sector_flow` is no longer a frozen section: the export carries the section the projection
/// built (`sector_flow`, from the live snapshot) in place of the store's stale frozen row.
/// `tokenized_markets` (retired) is left out of the export and its `section_health`, as the
/// store path has neither.
fn python_export(
    expected: &Value,
    case: &str,
    cutoff: &str,
    state_dir: &Path,
    sector_flow: &Value,
    fx_live: &Value,
) -> Value {
    let mut document = Map::new();
    document.insert("schema_version".into(), json!("surface_snapshot.v1"));
    document.insert("generated_at_utc".into(), json!(cutoff));
    document.insert(SECTOR_FLOW.into(), sector_flow.clone());
    // fx_live is a section like the Python ones: the export dates it by the cutoff when it
    // carries no time of its own (the store path's `mark_dated` / `date_by_cutoff`).
    let mut fx_live = fx_live.clone();
    if let Some(map) = fx_live.as_object_mut()
        && !map.get("as_of").is_some_and(Value::is_string)
    {
        map.insert("as_of".into(), json!(cutoff));
    }
    document.insert(FX_LIVE.into(), fx_live);
    for (name, section) in expected["cases"][case]["sections"].as_object().unwrap() {
        if name == TOKENIZED_MARKETS {
            continue;
        }
        let mut section = section.clone();
        // The index as the Rust store path states it (no retired section).
        if name == "section_health"
            && let Some(map) = section.as_object_mut()
        {
            map.remove(TOKENIZED_MARKETS);
        }
        retire(name, &mut section);
        // No survey-consensus source is collected since 2026-10-18 (5b8ddf31a): the projection's
        // missing-consensus sentence names that, the frozen reference the bare one (`normalized`).
        if name == "macro_release_analysis" {
            replace_text(&mut section, "설문 예상치 없음", CONSENSUS_SOURCE_RETIRED);
        }
        // The open-gap projection's walk-forward keys (`GAP_WALK_FORWARD_KEYS`): `null` for this
        // snapshot of the old shape, as the projection writes them.
        if name == "open_gap_forecast"
            && let Some(map) = section.as_object_mut()
            && map.contains_key("forecast_pct")
        {
            for key in GAP_WALK_FORWARD_KEYS {
                map.insert(key.into(), Value::Null);
            }
        }
        if !matches!(name.as_str(), "producer_roots" | "section_health")
            && let Some(map) = section.as_object_mut()
            && !map.get("as_of").is_some_and(Value::is_string)
        {
            map.insert("as_of".into(), json!(cutoff));
        }
        document.insert(name.clone(), section);
    }
    let text = Value::Object(document).to_string().replace(
        "{state_dir}",
        &state_dir.display().to_string().replace('\\', "\\\\"),
    );
    serde_json::from_str(&text).unwrap()
}

fn models_of(importer: &Importer, now_us: i64) -> Vec<(&'static str, Value)> {
    let ctx = Context::new(importer, &FixedProcess::gone(), now_us);
    let s = &importer.sources;
    let names = NameIndex::build(&s.kr_master.outcome, &s.us_master.outcome);
    let view = View::new(&ctx, &names);
    // No lake under the fixture root (never refreshed): the same VIX and USD/KRW fallback blanks
    // on both paths.
    let lake = LakeFeatures::new(importer.root());
    let data = |output: ModelOutput| output.data;
    // The runner's KR interest (the materializer reads it from the runner's statements).
    let kr_interest = ["005930", "252990"].map(String::from);
    vec![
        ("safety", data(models::safety(&ctx))),
        ("index_strip", data(models::index_strip(&ctx, &lake, None))),
        ("briefing", data(briefing::briefing(&view))),
        ("sector_flow", data(briefing::sector_flow(&view))),
        ("calendar", data(briefing::calendar(&view, &kr_interest))),
        ("event_radar", data(briefing::event_radar(&view))),
        ("automation", data(briefing::automation(&view))),
        ("candidates", data(briefing::candidates(&view, None))),
        ("report_index", data(briefing::report_index(&view))),
    ]
}

#[test]
fn the_projection_gives_the_python_export_digest_and_read_models() {
    let expected = expected();
    let case = "full_a";
    let now = parse_iso_text(expected["cases"][case]["now"].as_str().unwrap()).unwrap();
    let cutoff = "2026-09-23T03:00:00+00:00";
    let repo = LegacyRepo::full("desk-projection-models");
    install_state(repo.root());
    let state_dir = repo.state_dir();
    // The store path: frozen rows + observations, everything else projected.
    // No legacy export while the store path is read (the store's presence decides anyway).
    let _ = std::fs::remove_file(repo.path(SourceId::SurfaceSnapshot));
    let (frozen, mut observations) = store_inputs(&expected);
    let facts = observations["job_facts"].to_string().replace(
        "{state_dir}",
        &state_dir.display().to_string().replace('\\', "\\\\"),
    );
    observations.insert("job_facts".into(), serde_json::from_str(&facts).unwrap());
    drop(write_store(
        repo.root(),
        &frozen,
        &observations,
        Some(cutoff),
    ));
    let mut from_store = Importer::new(repo.root());
    from_store.poll_at(now);
    assert_eq!(
        from_store.file_state(SourceId::SurfaceSnapshot).path,
        REL_PATH
    );
    let store_digest = format!(
        "{:#?}",
        from_store.sources.surface.outcome.loaded().unwrap()
    );
    let store_models = models_of(&from_store, now);
    let sector_flow = from_store.desk_projection()[SECTOR_FLOW].clone();
    let fx_live = from_store.desk_projection()[FX_LIVE].clone();
    // The legacy path: the export the Python job would have written (no store).
    std::fs::remove_file(repo.root().join(REL_PATH)).unwrap();
    let export = python_export(&expected, case, cutoff, &state_dir, &sector_flow, &fx_live);
    std::fs::write(repo.path(SourceId::SurfaceSnapshot), export.to_string()).unwrap();
    let mut from_file = Importer::new(repo.root());
    from_file.poll_at(now);
    let file_digest = format!("{:#?}", from_file.sources.surface.outcome.loaded().unwrap());
    let file_models = models_of(&from_file, now);
    // The digest keeps whole the sections whose projection carries the producer name as their
    // default source; the two producers differ by design — compare with it neutralised.
    // The note the projection sets beside a stored Yahoo-measured reaction (556de1ad3) and the
    // BOK MPC blank (9e0bd2692) have no counterpart in the frozen Python reference: dropped on
    // both sides, as the section parity test (`normalized`) does.
    let neutral = |text: &str| {
        text.replace(DEFAULT_SOURCE, "<default>")
            .replace(PYTHON_SOURCE, "<default>")
            .lines()
            .filter(|line| {
                !line.contains(YAHOO_RETIRED_NOTE) && !line.contains(BOK_MPC_BLANK_REASON)
            })
            .collect::<Vec<_>>()
            .join("\n")
    };
    assert_eq!(neutral(&store_digest), neutral(&file_digest), "digest");
    for ((name, mut left), (_, mut right)) in store_models.into_iter().zip(file_models) {
        for key in ["source_note", BOK_MPC_BLANK_REASON] {
            drop_key(&mut left, key);
            drop_key(&mut right, key);
        }
        let (left, right) = (neutral(&left.to_string()), neutral(&right.to_string()));
        assert_eq!(left, right, "read model {name}");
    }
}

#[test]
fn a_changed_source_reprojects_its_section_and_a_damaged_cache_breaks_only_its_own() {
    let expected = expected();
    let case = &expected["cases"]["full_a"];
    let (repo, mut importer) = projected_for(case, &expected, "desk-incremental-projection");
    let now = parse_iso_text(case["now"].as_str().unwrap()).unwrap();
    let before = importer.desk_projection().clone();
    // Nothing changed: no republish.
    assert!(!importer.poll_at(now).contains(SourceId::SurfaceSnapshot));
    // One cache rewritten: its section changes, the others stay.
    std::thread::sleep(std::time::Duration::from_millis(20));
    let news = repo.root().join("data/state/kr_market_news.json");
    std::fs::write(
        &news,
        json!({"schema": "kr_market_news.v1", "status": "OK", "generated_at_utc": "2026-09-23T03:01:00+00:00",
               "rows": [{"title": "새 기사", "url": "https://example.com/new"}]})
        .to_string(),
    )
    .unwrap();
    assert!(importer.poll_at(now).contains(SourceId::SurfaceSnapshot));
    let after = importer.desk_projection();
    assert_eq!(after["kr_market_news"]["rows"][0]["title"], "새 기사");
    for name in [
        "macro_release_analysis",
        "public_figure_posts",
        "us_market",
        "system",
    ] {
        assert_eq!(after[name], before[name], "{name}");
    }
    // A damaged cache is its own section's BROKEN.
    std::thread::sleep(std::time::Duration::from_millis(20));
    std::fs::write(&news, "{ not json").unwrap();
    importer.poll_at(now);
    let after = importer.desk_projection();
    assert_eq!(after["kr_market_news"]["status"], "BROKEN");
    assert_eq!(after["kr_market_news"]["health"], "BROKEN");
    assert_eq!(after["kr_earnings"], before["kr_earnings"]);
    let digest = importer.sources.surface.outcome.loaded().unwrap();
    assert_eq!(
        digest.section("kr_market_news").unwrap().health,
        Some(json!("BROKEN"))
    );
}

#[test]
fn the_heartbeat_dates_the_sections_without_a_time_of_their_own() {
    let expected = expected();
    let case = &expected["cases"]["full_a"];
    let (repo, mut importer) = projected_for(case, &expected, "desk-heartbeat-projection");
    let now = parse_iso_text(case["now"].as_str().unwrap()).unwrap();
    let digest = importer.sources.surface.outcome.loaded().unwrap();
    // `system` is dated by the job's own time (`job_facts.fetched_at_utc`, 02:58), not by the
    // store heartbeat (03:00) — `OWN_TIME_ONLY`: every writer of the store moves the heartbeat.
    let job_time = Some(json!("2026-09-23T02:58:00+00:00"));
    assert_eq!(digest.section("system").unwrap().as_of, job_time);
    // A section with its own time keeps it; `generated_at_utc` is not one of the envelope's
    // time keys, so the news cache is dated by the heartbeat like the export dated it.
    assert_eq!(
        digest.section("macro_release_analysis").unwrap().as_of,
        Some(case["sections"]["macro_release_analysis"]["as_of"].clone())
    );
    assert_eq!(
        digest.section("kr_market_news").unwrap().as_of,
        Some(json!("2026-09-23T03:00:00+00:00"))
    );
    std::thread::sleep(std::time::Duration::from_millis(20));
    let conn = Connection::open(repo.root().join(REL_PATH)).unwrap();
    put_meta(&conn, "generated_at_utc", "2026-09-23T03:02:00+00:00");
    drop(conn);
    assert!(importer.poll_at(now).contains(SourceId::SurfaceSnapshot));
    let digest = importer.sources.surface.outcome.loaded().unwrap();
    // A heartbeat-only move (another writer, the job did not run) re-dates the sections without
    // a time and leaves `system` at the job's own time.
    assert_eq!(
        digest.section("kr_market_news").unwrap().as_of,
        Some(json!("2026-09-23T03:02:00+00:00"))
    );
    assert_eq!(digest.section("system").unwrap().as_of, job_time);
    assert_eq!(
        digest.generated_at_utc,
        Some(json!("2026-09-23T03:02:00+00:00"))
    );
}

/// `ui.sector_flow.v1` `sector_flows` as the desk reads it at `now_us`.
fn sector_flows_model(importer: &Importer, now_us: i64) -> Value {
    let ctx = Context::new(importer, &FixedProcess::gone(), now_us);
    let names = NameIndex::build(
        &importer.sources.kr_master.outcome,
        &importer.sources.us_master.outcome,
    );
    let view = View::new(&ctx, &names);
    briefing::sector_flow(&view).data["sector_flows"].clone()
}

#[test]
fn the_live_sector_flow_snapshot_replaces_the_frozen_row() {
    let expected = expected();
    let case = &expected["cases"]["full_a"];
    let (repo, mut importer) = projected_for(case, &expected, "desk-sector-flow");
    let now = parse_iso_text(case["now"].as_str().unwrap()).unwrap();
    // The store still holds a `LEGACY_FROZEN` `sector_flow` row (`sources/store.json`, rows
    // "반도체"·"2차전지"): it is not imported; the section is the live snapshot's, rows whole.
    let store = read_json(&fixtures().join("sources/store.json"));
    assert!(store["frozen"].get(SECTOR_FLOW).is_some());
    assert!(!RETIRED.contains(&SECTOR_FLOW));
    let projected = &importer.desk_projection()[SECTOR_FLOW];
    let rows = projected["sectors"].as_array().unwrap();
    assert_eq!(rows.len(), 3);
    assert_eq!(
        rows.iter()
            .map(|row| (row["sector"].as_str().unwrap(), row["board"].clone()))
            .collect::<Vec<_>>(),
        [
            ("전기·전자", json!("KOSPI")),
            ("전기·전자", json!("KOSDAQ")),
            ("화학", Value::Null)
        ]
    );
    assert!(
        rows[2]["board_blank_reason"]
            .as_str()
            .unwrap()
            .contains("갈림")
    );
    // data_date 2026-09-19 < the completed session 2026-10-02: STALE, both dates in the reason.
    assert_eq!(projected["status"], "STALE");
    assert_eq!(projected["health"], "STALE");
    assert_eq!(projected["session_date"], "2026-10-02");
    assert!(
        projected["blank_reason"]
            .as_str()
            .unwrap()
            .contains("2026-09-19 < 완료된 국장 세션 2026-10-02")
    );
    let digest = importer.sources.surface.outcome.loaded().unwrap();
    assert_eq!(
        digest.field("section_health", SECTOR_FLOW),
        Some(&json!("STALE"))
    );
    assert_eq!(
        digest.field(SECTOR_FLOW, "sectors").unwrap()[1]["board"],
        "KOSDAQ"
    );
    assert_eq!(
        importer.desk_projection()["briefing_session"]["anchor_dates"][SECTOR_FLOW],
        "2026-09-19"
    );
    // The read model shows it as the live producer's, not a retired one.
    let model = sector_flows_model(&importer, now);
    assert_eq!(model["state"]["health"], "STALE");
    assert_eq!(model["freshness"], "stale");
    assert_eq!(model["sectors"][0]["board"], "KOSPI");
    assert_eq!(model["source_unit"], "KRW");

    // An old session recomputed just now (young `asof`): still STALE, and its freshness says
    // so too — the age of `asof` alone would have read `fresh` beside `STALE`.
    let path = repo
        .root()
        .join("data/observe/sector_flow_snapshot_KR.json");
    let mut current = read_json(&path);
    current["asof"] = json!("2026-09-23T02:50:00+00:00");
    std::thread::sleep(std::time::Duration::from_millis(20));
    std::fs::write(&path, current.to_string()).unwrap();
    assert!(importer.poll_at(now).contains(SourceId::SurfaceSnapshot));
    assert_eq!(importer.desk_projection()[SECTOR_FLOW]["health"], "STALE");
    let model = sector_flows_model(&importer, now);
    assert_eq!(model["state"]["health"], "STALE");
    assert_eq!(model["freshness"], "stale");

    // The session's own cross-section arrives: LIVE.
    current["data_date"] = json!("2026-10-02");
    current["asof"] = json!("2026-10-02T10:40:00+00:00");
    std::thread::sleep(std::time::Duration::from_millis(20));
    std::fs::write(&path, current.to_string()).unwrap();
    assert!(importer.poll_at(now).contains(SourceId::SurfaceSnapshot));
    let projected = &importer.desk_projection()[SECTOR_FLOW];
    assert_eq!(projected["status"], "VALID");
    assert_eq!(projected["health"], "LIVE");
    assert_eq!(projected["freshness"], "fresh");
    assert_eq!(sector_flows_model(&importer, now)["freshness"], "fresh");

    // Damaged: BROKEN with the reason, no rows.
    std::thread::sleep(std::time::Duration::from_millis(20));
    std::fs::write(&path, "{ not json").unwrap();
    importer.poll_at(now);
    let projected = &importer.desk_projection()[SECTOR_FLOW];
    assert_eq!(projected["health"], "BROKEN");
    assert_eq!(projected["sectors"], Value::Null);
    assert!(projected["error"].as_str().unwrap().contains("손상"));
    assert_eq!(sector_flows_model(&importer, now)["freshness"], "unknown");

    // Another schema: a contract violation, not rows shown as current.
    std::thread::sleep(std::time::Duration::from_millis(20));
    current["schema_version"] = json!("sector_flow.v2");
    std::fs::write(&path, current.to_string()).unwrap();
    importer.poll_at(now);
    assert_eq!(importer.desk_projection()[SECTOR_FLOW]["health"], "BROKEN");

    // No file at all (the empty root): PENDING with the reason, never an empty LIVE.
    let empty = &expected["cases"]["empty"];
    let (_repo, importer) = projected_for(empty, &expected, "desk-sector-flow-empty");
    let projected = &importer.desk_projection()[SECTOR_FLOW];
    assert_eq!(projected["status"], "PENDING");
    assert_eq!(projected["health"], "PENDING");
    assert_eq!(projected["sectors"], Value::Null);
    let model = sector_flows_model(&importer, now);
    assert_eq!(model["state"]["health"], "PENDING");
    assert_eq!(model["freshness"], "unknown");
    assert!(
        projected["blank_reason"]
            .as_str()
            .unwrap()
            .contains("아직 쓰지 않음")
    );
}

/// Measurement harness (not a contract test): projects a prepared repository root and writes
/// the sections and the first/second poll times as JSON.
///
/// `DESK_PROJECTION_ROOT=<root> DESK_PROJECTION_NOW=<rfc3339> DESK_PROJECTION_OUT=<file>
///  cargo test -p stock-host --test surface_desk_projection -- --ignored measure`
#[test]
#[ignore = "measurement harness; needs DESK_PROJECTION_ROOT/NOW/OUT"]
fn measure_a_prepared_root() {
    let root = std::env::var("DESK_PROJECTION_ROOT").expect("DESK_PROJECTION_ROOT");
    let now = std::env::var("DESK_PROJECTION_NOW").expect("DESK_PROJECTION_NOW");
    let now = parse_iso_text(&now).unwrap();
    let out = std::env::var("DESK_PROJECTION_OUT").expect("DESK_PROJECTION_OUT");
    let mut importer = Importer::new(&root);
    let started = std::time::Instant::now();
    importer.poll_at(now);
    let first_ms = started.elapsed().as_secs_f64() * 1000.0;
    let started = std::time::Instant::now();
    let changed = importer.poll_at(now).contains(SourceId::SurfaceSnapshot);
    let second_ms = started.elapsed().as_secs_f64() * 1000.0;
    let state = importer.file_state(SourceId::SurfaceSnapshot);
    let document = json!({
        "status": state.status.code(), "reason": state.reason,
        "first_poll_ms": first_ms, "second_poll_ms": second_ms, "second_poll_changed": changed,
        "sections": importer.desk_projection(),
    });
    std::fs::write(out, document.to_string()).unwrap();
}
