//! The desk sections projected by Rust from their sources (STR-25 S2).
//!
//! Until `desk_sections.v2` the Python desk job (`scripts/ops/data_jobs/desk_sections.py`)
//! recomputed these sections every two minutes and stored them; [`super::desk_sections`] read
//! them back. The job now only *collects* — the market-data axes write their durable files under
//! `data/state`, and the network axes, the job's own facts and the XKRX holiday table go to the
//! store's `observation` rows — and this module builds every section the desk reads from those
//! sources itself, with the legacy export's projection rules ported from
//! `stockbot/surface/desk_sections/readers.py` (parity: `tests/surface_desk_projection.rs`
//! against `stockbot.surface.desk_sections.reference`):
//!
//! | section | source |
//! |---|---|
//! | `kr_market_news`, `watchlist_news`, `kr_earnings`, `kr_macro_calendar`, `open_gap_forecast` | their `data/state` JSON cache ([`files`]) |
//! | `us_market` | `us_market_brief.json` + the `us_futures`/`us_realtime` observations |
//! | `macro_release_analysis` | `macro_releases.sqlite3` ([`macro_release`]) |
//! | `public_figure_posts` | `public_figure_posts.sqlite3` + `public_figure_digest_cache/` ([`figures`]) |
//! | `market_flows`, `briefing_session` | `market_context_fallback.json` + `sector_flow` + the frozen scan/sector RS sections |
//! | `sector_flow` | `data/observe/sector_flow_snapshot_KR.json` (`sector_flow.v1`, live producer `scripts/ops/data_jobs/sector_flow.py`), judged against `briefing_session.session_date` ([`files::sector_flow`]) |
//! | `market_briefs` | the brief store index (`reports`, body-checked) + the `kr_calendar` observation |
//! | `system` | `kill_switch.json`, `entry_pause.json` + the `job_facts` observation (dated by its `fetched_at_utc` only, [`OWN_TIME_ONLY`]) |
//! | `kr_index_live`, `kr_night_live`, `fx_live`, `tokenized_markets`, `external_position_consensus` | their observation (the collected axis value) |
//! | `producer_roots`, `section_health` | the job's resolved roots and every published section |
//!
//! [`holdings`] is the one projection here that is not a desk section: the runner's own holdings
//! joined with the event caches (`ui.runtime_holding_events.v1`, built on request by
//! `surface_http::runtime::holding_events`, because the holdings are the runner adapter's read).
//!
//! Each section carries the legacy export's envelope (`health`/`source`/`as_of`/`error_code`)
//! with this module as the default `source`; a section without a time of its own is dated by the
//! store's heartbeat downstream ([`super::desk_sections`]), as before — except [`OWN_TIME_ONLY`].
//!
//! **Incremental.** Each JSON cache is parsed again only when its length/mtime change; the macro
//! ledger is parsed once per (database, WAL) version and its section recomputed when that version
//! or the minute changes (its 90/45-day windows move with time); the figure section likewise over
//! the post store and the digest cache listing. Every other section is a small recomputation from
//! cached inputs. A section is reported changed only when its value differs.
//!
//! Read-only: files are read whole and closed before parsing, the two SQLite stores are opened
//! `SQLITE_OPEN_READ_ONLY`, nothing is written.

pub mod figures;
pub mod files;
pub mod holdings;
pub mod macro_release;
pub mod pyv;

use std::collections::BTreeMap;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::Path;

use serde_json::{Map, Value, json};

use self::files::{FileCache, JsonRead};
use self::pyv::{get, str_or_empty};
use super::py::{kst_date, py_str, py_strip, truthy};
use super::reports::{self, Catalog, HeadCache};
use super::surface::Section;
use super::{FileMeta, Outcome};

/// One cache-backed section: key, file, projection, and whether it is minute-keyed.
type CacheSection = (
    &'static str,
    &'static str,
    fn(&JsonRead, i64) -> Value,
    bool,
);

/// The `source` the envelope stamps on a projected section without one of its own.
pub const DEFAULT_SOURCE: &str = "stock_host::legacy_import::desk_projection";

/// The sections this module projects.
pub const PROJECTED: [&str; 20] = [
    "system",
    "producer_roots",
    "market_briefs",
    "briefing_session",
    "market_flows",
    "us_market",
    "kr_market_news",
    "watchlist_news",
    "macro_release_analysis",
    "public_figure_posts",
    "open_gap_forecast",
    "kr_index_live",
    "kr_night_live",
    "fx_live",
    "tokenized_markets",
    "external_position_consensus",
    "kr_earnings",
    "kr_macro_calendar",
    "section_health",
    "sector_flow",
];

/// The sections seeded once from the last legacy export (their producer is retired).
///
/// `sector_flow` left this list when its producer came back (`scripts/ops/data_jobs/sector_flow.py`,
/// d20d5bf6): a `LEGACY_FROZEN` row of that name still in the store is no longer imported
/// ([`super::desk_sections::import_store`] reads only these names) — the projection owns the name.
pub const FROZEN: [&str; 11] = [
    "positions",
    "auto",
    "watchlist",
    "candidates",
    "sector_rs",
    "market_flow_analysis",
    "intake_funnel",
    "watchlist_disclosures",
    "external_context_features",
    "benchmark_race",
    "interpretation",
];

/// The health of every [`FROZEN`] section, whatever the seed (or the legacy export) stamped on it:
/// its producer is retired, so its rows are a 2026-10-03 snapshot, not an observation. The desk
/// shows it as such (`plan/UI.md` §15 section state, glossary `status.RETIRED_PRODUCER`) and never
/// as `LIVE`/`STALE` — a retired section is not late, it has no producer.
pub const RETIRED_PRODUCER: &str = "RETIRED_PRODUCER";

/// Whether `name` is one of the [`FROZEN`] sections (its producer retired).
pub fn is_frozen(name: &str) -> bool {
    FROZEN.contains(&name)
}

/// Why a [`FROZEN`] section is not shown as current, in words (no status codes).
pub fn retired_reason(name: &str) -> String {
    let what = match name {
        "positions" | "auto" => {
            "구 Python 러너 자동매매 요약(러너 요약은 자동매매 페이지 ui.runtime_auto.v1)"
        }
        "watchlist" => "구 Python 관심종목 목록(data/state/watchlist.json, 쓰기 경로 legacy 전용)",
        "candidates" | "intake_funnel" => "구 Python 국장 표시 스캔",
        "sector_rs" => "구 Python 스캔의 국장 섹터 RS",
        "market_flow_analysis" => "구 Python 스캔의 섹터 수급·수급 분석",
        "watchlist_disclosures" => "구 Python 관심종목 공시 수집",
        "external_context_features" | "benchmark_race" | "interpretation" => {
            "구 Python 표면 export"
        }
        _ => "구 Python 생산자",
    };
    format!("{what} 생산자 퇴역(STR-25) — 2026-10-03 동결본이며 현재 관측이 아님")
}

/// The two metadata blocks the envelope never stamps.
pub const UNENVELOPED: [&str; 2] = ["producer_roots", "section_health"];

/// The sections dated only by a time of their own, never by the store heartbeat
/// ([`super::desk_sections`]): `system` is the Python job's facts as of its run
/// (`job_facts.fetched_at_utc`). The heartbeat is moved by any writer of the store (the Rust
/// collector too), so a stopped job would read as fresh; without that time the section has none
/// (lead 46 2026-10-14, ec/02).
pub const OWN_TIME_ONLY: [&str; 1] = ["system"];

/// The export's `_SURFACE_SECTION_KEYS` order (`section_health`).
const HEALTH_ORDER: [&str; 28] = [
    "system",
    "positions",
    "auto",
    "watchlist",
    "candidates",
    "market_briefs",
    "briefing_session",
    "sector_rs",
    "sector_flow",
    "market_flow_analysis",
    "market_flows",
    "intake_funnel",
    "us_market",
    "kr_market_news",
    "watchlist_news",
    "macro_release_analysis",
    "public_figure_posts",
    "open_gap_forecast",
    "kr_index_live",
    "kr_night_live",
    "watchlist_disclosures",
    "external_context_features",
    "tokenized_markets",
    "external_position_consensus",
    "benchmark_race",
    "kr_earnings",
    "kr_macro_calendar",
    "interpretation",
];

/// The legacy export's reason for a network axis no run has fetched yet.
const NO_NETWORK: &str = "one-shot durable surface refresh did not request network enrichment";
const MARKET_BRIEF_HISTORY_DELIVERY: &str = "DURABLE_STORE_ONLY";
const MINUTE_US: i64 = 60_000_000;

/// What the projection reads besides the files under `state_dir`.
pub struct Inputs<'a> {
    /// `<root>/data/state`.
    pub state_dir: &'a Path,
    /// `<root>/data/observe` (the live sector flow snapshot).
    pub observe_dir: &'a Path,
    /// The poll instant, µs since the epoch.
    pub now_us: i64,
    /// The frozen sections, as digested.
    pub frozen: &'a BTreeMap<String, Section>,
    /// The store's observations, parsed.
    pub observations: &'a BTreeMap<String, Value>,
    /// Bumped whenever an observation changes (the key of the sections built from them).
    pub observations_generation: u64,
    /// `readers._layer_population` over the frozen sections: (state layer, observe layer) —
    /// the watchlist rows and the scan count, counted on the stored payloads.
    pub populations: (u64, u64),
    /// `kill_switch.json` (the importer's slot).
    pub kill_switch: &'a Outcome<Value>,
    /// `entry_pause.json` (the importer's slot).
    pub entry_pause: &'a Outcome<Value>,
    /// The brief store index (the importer's slot).
    pub briefs: &'a Outcome<Catalog>,
    /// The brief store slot's import generation.
    pub briefs_generation: u64,
    /// The brief store's verdict cache (body checks are cached there).
    pub brief_heads: &'a mut HeadCache,
}

/// The key of the inputs a heavy section was last computed from: an unchanged key skips the
/// section entirely (no recomputation, no copy, no comparison — the last output stands).
#[derive(Debug, Default)]
struct Memo(Option<u64>);

impl Memo {
    /// Whether the section must be computed (and records `key` as computed).
    fn due(&mut self, key: u64, have_output: bool) -> bool {
        if have_output && self.0 == Some(key) {
            return false;
        }
        self.0 = Some(key);
        true
    }
}

fn key_of(parts: &impl Hash) -> u64 {
    let mut hasher = DefaultHasher::new();
    parts.hash(&mut hasher);
    hasher.finish()
}

/// A SQLite store's version: the database file's and its WAL's length/mtime.
type StoreVersion = (Option<FileMeta>, Option<FileMeta>);

/// The projection's caches and its last output.
#[derive(Debug, Default)]
pub struct Projector {
    files: FileCache,
    ledger: Option<(StoreVersion, macro_release::Ledger)>,
    macro_section: Memo,
    posts: Option<(StoreVersion, Result<Vec<Value>, String>)>,
    figures_section: Memo,
    /// The sections memoised by the version of their inputs (the cache files, the observations,
    /// the brief index); the macro and figure sections have their own.
    memos: BTreeMap<&'static str, Memo>,
    sections: BTreeMap<String, Value>,
}

impl Projector {
    /// The last projection, by section.
    pub fn sections(&self) -> &BTreeMap<String, Value> {
        &self.sections
    }

    /// Forgets the last output (the digest it was folded into is gone); the input caches stay.
    pub fn forget_output(&mut self) {
        self.sections.clear();
        self.macro_section = Memo::default();
        self.figures_section = Memo::default();
        self.memos.clear();
    }

    /// Whether `name` must be recomputed for inputs keyed `key` (an unchanged key keeps the
    /// last output untouched).
    fn due(&mut self, name: &'static str, key: u64) -> bool {
        let have = self.sections.contains_key(name);
        self.memos.entry(name).or_default().due(key, have)
    }

    /// Projects every section; returns the names whose value changed.
    pub fn project(&mut self, inputs: Inputs<'_>) -> Vec<String> {
        let projected = self.compute(inputs);
        let mut changed = Vec::new();
        for (name, value) in projected {
            if self.sections.get(&name) != Some(&value) {
                changed.push(name.clone());
                self.sections.insert(name, value);
            }
        }
        changed
    }

    fn read(
        &mut self,
        state_dir: &Path,
        name: &str,
    ) -> (Option<FileMeta>, std::sync::Arc<JsonRead>) {
        self.files.read(&state_dir.join(name))
    }

    fn compute(&mut self, inputs: Inputs<'_>) -> BTreeMap<String, Value> {
        let Inputs {
            state_dir,
            observe_dir,
            now_us,
            frozen,
            observations,
            observations_generation,
            populations,
            kill_switch,
            entry_pause,
            briefs,
            briefs_generation,
            brief_heads,
        } = inputs;
        let frozen_field = |section: &str, key: &str| -> Option<Value> {
            frozen
                .get(section)
                .filter(|s| s.is_object)
                .and_then(|s| s.get(key))
                .cloned()
        };
        let mut out: BTreeMap<String, Value> = BTreeMap::new();

        // ── the board context: the stored index-cache fallback ──
        let (_, fallback) = self.read(state_dir, "market_context_fallback.json");
        let context = files::market_context(&fallback);
        let freshness = json!(files::scan_freshness(
            frozen_field("candidates", "created_at_utc").as_ref(),
            now_us
        ));
        let flows = files::market_flows(&context, &freshness);
        let sector_rs_date = match frozen_field("sector_rs", "ref_date") {
            Some(value) if truthy(&value) => Some(value),
            _ => frozen_field("sector_rs", "asof"),
        };
        // The live sector flow snapshot: one of the session anchors, then judged against the session.
        let (_, sector_flow_read) = self.files.read(&observe_dir.join(files::SECTOR_FLOW_FILE));
        let mut sector_flow = files::sector_flow(&sector_flow_read);
        let sector_flow_date = sector_flow
            .get("data_date")
            .filter(|v| v.is_string())
            .cloned();
        let session = files::briefing_session(
            &context,
            frozen_field("candidates", "trading_date").as_ref(),
            &flows,
            sector_flow_date.as_ref(),
            sector_rs_date.as_ref(),
            frozen_field("intake_funnel", "trading_date").as_ref(),
        );
        files::judge_sector_flow(
            &mut sector_flow,
            session.get("session_date").and_then(Value::as_str),
        );
        let session_date = match session.get("session_date") {
            Some(Value::String(date)) if !date.is_empty() => date.clone(),
            _ => kst_date(now_us).unwrap_or_default(),
        };

        // ── the collected network axes ──
        let observed = |name: &str| {
            observations
                .get(name)
                .filter(|value| truthy(value))
                .cloned()
        };
        let job_facts = observations
            .get("job_facts")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        let (us_meta, us_daily) = self.read(
            state_dir,
            crate::desk_collect::us_market_brief::US_MARKET_BRIEF_FILE,
        );
        let realtime = observations
            .get("us_realtime")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        let mut us_live = Map::new();
        us_live.insert(
            "futures_live".into(),
            observed("us_futures").unwrap_or_else(|| not_requested(NO_NETWORK)),
        );
        for key in ["index_live", "sectors_live"] {
            us_live.insert(
                key.into(),
                realtime
                    .get(key)
                    .filter(|value| truthy(value))
                    .cloned()
                    .unwrap_or_else(|| not_requested(NO_NETWORK)),
            );
        }
        if self.due("us_market", key_of(&(us_meta, observations_generation))) {
            out.insert(
                "us_market".into(),
                files::merge_us_market(files::us_market_daily(&us_daily), us_live),
            );
        }
        out.insert(
            "kr_index_live".into(),
            observed("kr_index_live").unwrap_or_else(|| {
                let mut blank = not_requested(NO_NETWORK);
                if let Some(map) = blank.as_object_mut() {
                    map.remove("status");
                }
                json!({"status": "NOT_REQUESTED", "index": blank, "kosdaq": blank, "sectors": blank})
            }),
        );
        out.insert(
            "kr_night_live".into(),
            observed("kr_night_live")
                .unwrap_or_else(|| kr_night_blank(NO_NETWORK, "NOT_REQUESTED")),
        );
        out.insert(
            "fx_live".into(),
            observed("fx_live").unwrap_or_else(|| fx_blank(NO_NETWORK, "NOT_REQUESTED")),
        );
        out.insert(
            "tokenized_markets".into(),
            observed("tokenized_markets")
                .unwrap_or_else(|| tokenized_blank(NO_NETWORK, "NOT_REQUESTED")),
        );
        out.insert(
            "external_position_consensus".into(),
            observed("external_position_consensus")
                .unwrap_or_else(|| stock_whale_blank(NO_NETWORK, "NOT_REQUESTED")),
        );

        // ── control facts ──
        out.insert(
            "system".into(),
            system_section(kill_switch, entry_pause, &job_facts, now_us),
        );
        let briefs_key = key_of(&(briefs_generation, &session_date, observations_generation));
        if self.due("market_briefs", briefs_key) {
            let (section, transient) = market_briefs_section(
                briefs,
                brief_heads,
                &session_date,
                observations.get("kr_calendar"),
            );
            if transient {
                // A body not readable this tick is retried on the next one.
                self.memos.remove("market_briefs");
            }
            out.insert("market_briefs".into(), section);
        }
        out.insert("briefing_session".into(), session);
        out.insert("market_flows".into(), flows);
        out.insert("sector_flow".into(), sector_flow);

        // ── one cache each ──
        let minute = now_us.div_euclid(MINUTE_US);
        let caches: [CacheSection; 5] = [
            (
                "kr_market_news",
                crate::desk_collect::kr_market_news::KR_MARKET_NEWS_FILE,
                |read, _| files::kr_market_news(read),
                false,
            ),
            (
                "watchlist_news",
                "watchlist_news.json",
                |read, _| files::watchlist_news(read),
                false,
            ),
            (
                "kr_earnings",
                crate::desk_collect::kr_earnings::KR_EARNINGS_CALENDAR_FILE,
                |read, _| files::kr_earnings(read),
                false,
            ),
            // The 45-day window moves with the clock.
            (
                "kr_macro_calendar",
                "kr_macro_calendar.json",
                files::kr_macro_calendar,
                true,
            ),
            (
                "open_gap_forecast",
                crate::desk_collect::market_data::OPEN_GAP_FORECAST_FILE,
                |read, _| files::open_gap_forecast(read),
                false,
            ),
        ];
        for (name, file, project, timed) in caches {
            let (meta, read) = self.read(state_dir, file);
            let key = key_of(&(meta, if timed { minute } else { 0 }));
            if self.due(name, key) {
                out.insert(name.to_string(), project(&read, now_us));
            }
        }

        // ── the two stores ──
        let ledger_version = macro_release::ledger_version(state_dir);
        let ledger = match ledger_version {
            None => {
                self.ledger = None;
                None
            }
            Some(version) => {
                if self
                    .ledger
                    .as_ref()
                    .is_none_or(|(cached, _)| *cached != version)
                {
                    let read =
                        macro_release::read_ledger(&state_dir.join(macro_release::STORE_FILENAME));
                    self.ledger = Some((version, read));
                }
                self.ledger.as_ref().map(|(_, ledger)| ledger)
            }
        };
        let macro_key = key_of(&(ledger_version, minute));
        let have = self.sections.contains_key("macro_release_analysis");
        if self.macro_section.due(macro_key, have) {
            out.insert(
                "macro_release_analysis".into(),
                macro_release::section(ledger, now_us),
            );
        }
        let posts_path = state_dir.join(figures::STORE_FILENAME);
        let posts_version = std::fs::metadata(&posts_path).ok().map(|meta| {
            let wal = std::fs::metadata(state_dir.join(format!("{}-wal", figures::STORE_FILENAME)))
                .ok()
                .map(|m| FileMeta::of(&m));
            (Some(FileMeta::of(&meta)), wal)
        });
        match posts_version {
            None => self.posts = None,
            Some(version) => {
                if self
                    .posts
                    .as_ref()
                    .is_none_or(|(cached, _)| *cached != version)
                {
                    self.posts = Some((version, figures::read_posts(&posts_path)));
                }
            }
        }
        let cache_listing = listing(&state_dir.join(figures::CACHE_DIRNAME));
        let figures_key = key_of(&(posts_version, cache_listing, minute));
        let have = self.sections.contains_key("public_figure_posts");
        if self.figures_section.due(figures_key, have) {
            let posts = self.posts.as_ref().map(|(_, posts)| posts);
            out.insert(
                "public_figure_posts".into(),
                figures::section(posts, &mut self.files, state_dir, now_us),
            );
        }

        // ── envelope, roots, health ──
        for (name, section) in out.iter_mut() {
            if let Some(map) = section.as_object_mut() {
                stamp_envelope(map, name);
            }
        }
        out.insert(
            "producer_roots".into(),
            producer_roots(populations, &job_facts),
        );
        let previous = &self.sections;
        let health =
            section_health_index(frozen, |name| out.get(name).or_else(|| previous.get(name)));
        out.insert("section_health".into(), health);
        out
    }
}

/// A directory's file names with their length/mtime (the digest cache's version).
fn listing(dir: &Path) -> Vec<(String, Option<FileMeta>)> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out: Vec<(String, Option<FileMeta>)> = entries
        .filter_map(Result::ok)
        .map(|entry| {
            (
                entry.file_name().to_string_lossy().into_owned(),
                entry.metadata().ok().map(|m| FileMeta::of(&m)),
            )
        })
        .collect();
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

/// `build.not_requested(reason)`.
fn not_requested(reason: &str) -> Value {
    json!({"status": "NOT_REQUESTED", "rows": [], "fetched_at_utc": null, "source": null,
           "blank_reason": reason})
}

/// `live_axes._kr_night_blank(reason, status=...)`.
fn kr_night_blank(reason: &str, status: &str) -> Value {
    json!({
        "schema": "kr_night_live.v1", "status": status, "tokenized": [], "gdr": [],
        "night_futures": {"blank_reason": reason}, "index_perp": null,
        "fear_greed": {"score": null, "label": "판정불가", "available_count": 0,
                       "component_count": 0, "components": [], "blank_reason": reason},
        "usdkrw": null, "usdkrw_blank_reason": reason,
        "source": "binance+hyperliquid+yahoo+kis", "fetched_at_utc": null, "as_of": null,
        "blank_reason": reason,
    })
}

/// `live_axes._fx_blank(reason, status=...)`.
fn fx_blank(reason: &str, status: &str) -> Value {
    json!({
        "schema": "fx_live.v1", "status": status, "symbol": "KRW=X", "usdkrw": null,
        "prev_close": null, "change": null, "change_pct": null, "market_time_utc": null,
        "fetched_at_utc": null, "source": "yahoo:KRW=X", "blank_reason": reason,
    })
}

/// `live_axes._tokenized_markets_blank(reason, status=...)`.
fn tokenized_blank(reason: &str, status: &str) -> Value {
    json!({
        "schema": "tokenized_markets.v1", "status": status, "as_of": null,
        "source": "Bybit public market API", "rows": [],
        "counts": {"BYBIT_XSTOCK_SPOT": 0, "BYBIT_TRADFI_PERP": 0}, "errors": [],
        "blank_reason": reason,
    })
}

/// `live_axes._stock_whale_blank(reason, status=...)`.
fn stock_whale_blank(reason: &str, status: &str) -> Value {
    json!({
        "schema": "external_position_consensus.v1", "status": status, "as_of": null,
        "source": "Hyperliquid public leaderboard + xyz clearinghouseState",
        "source_type": "HL_HIP3_PERP", "rows": [], "registered_symbols": [],
        "unmapped_symbols": [], "attempted_wallets": 0, "successful_wallets": 0,
        "errors": [], "blank_reason": reason,
        "disclaimer": "주식 연동 perp 포지션 프록시이며 원주 주주 거래가 아닙니다.",
    })
}

/// The control facts: kill switch (fail-safe ACTIVE, auto-release honoured), entry pause and
/// the collector's mode, env and redacted order-gate verdict (`reference.system_section`), with
/// the time the job stated them (`job_facts.fetched_at_utc`, the section's own `as_of` —
/// [`OWN_TIME_ONLY`]; null with `fetched_at_utc_blank_reason` when the job has not stated one).
fn system_section(
    kill: &Outcome<Value>,
    pause: &Outcome<Value>,
    job_facts: &Map<String, Value>,
    now_us: i64,
) -> Value {
    let kill_active = super::rules::kill_active(kill, now_us);
    let kill_reason = if kill_active {
        kill.loaded()
            .and_then(Value::as_object)
            .and_then(|raw| raw.get("reason"))
            .filter(|reason| !reason.is_null())
            .map_or(Value::Null, |reason| json!(py_str(reason)))
    } else {
        Value::Null
    };
    let pause_reason = pause
        .loaded()
        .and_then(Value::as_object)
        .filter(|raw| raw.get("active") == Some(&Value::Bool(true)))
        .and_then(|raw| raw.get("reason"))
        .filter(|reason| !reason.is_null())
        .map_or(Value::Null, |reason| json!(py_str(reason)));
    let fetched = get(job_facts, "fetched_at_utc");
    let timed = fetched
        .as_str()
        .is_some_and(|text| !py_strip(text).is_empty());
    let mut section = json!({
        "kill_switch_active": kill_active,
        "kill_switch_reason": kill_reason,
        "entry_paused": super::rules::pause_active(pause),
        "entry_pause_reason": pause_reason,
        "order_capability": get(job_facts, "order_capability"),
        "mode": get(job_facts, "mode"),
        "env": get(job_facts, "env"),
        "fetched_at_utc": fetched,
        "error": null,
    });
    if !timed {
        section["fetched_at_utc_blank_reason"] = system_time_blank(job_facts);
    }
    section
}

/// Why `system` has no time of its own: the Python desk job has not published its facts, or the
/// facts it published state no run time (a row written before 2026-10-14, and no run of the job
/// since). Never the store heartbeat's time ([`OWN_TIME_ONLY`]).
fn system_time_blank(job_facts: &Map<String, Value>) -> Value {
    use crate::surface_http::blank;
    if job_facts.is_empty() {
        return blank::not_ready(
            "파이썬 desk 수집 작업(desk_sections.py)이 job_facts 를 아직 게시하지 않음 — 모드·환경·주문 가능 여부를 말한 실행 시각이 없음",
            None,
            None,
            "",
        );
    }
    if let Some(stated) = job_facts.get("fetched_at_utc").filter(|v| !v.is_null()) {
        return blank::unjudgeable(
            format!(
                "job_facts 의 실행 시각(fetched_at_utc)이 시각 문자열이 아님 — 원문 「{stated}」"
            ),
            "desk_sections.sqlite observation job_facts.fetched_at_utc",
            "형식 오류",
        );
    }
    blank::unjudgeable(
        "job_facts 에 실행 시각(fetched_at_utc)이 없음 — 시각을 남기기 전(2026-10-14 이전) desk_sections.py 가 쓴 행이고, 그 뒤 새 판으로 돈 실행이 없음",
        "desk_sections.sqlite observation job_facts.fetched_at_utc",
        "시각 없음",
    )
}

/// `readers._kr_confirmed_non_trading_session(date)` from the collected XKRX holiday table: an
/// ad-hoc closure, or a date inside the session bounds that is not a session. Unknown (no table,
/// out of bounds, not a date) is never a holiday.
fn non_trading(calendar: Option<&Map<String, Value>>, date: &str) -> bool {
    let Some(calendar) =
        calendar.filter(|c| c.get("status").and_then(Value::as_str) == Some("OBSERVED"))
    else {
        return false;
    };
    let listed = |key: &str| {
        calendar
            .get(key)
            .and_then(Value::as_array)
            .is_some_and(|days| days.iter().any(|day| day.as_str() == Some(date)))
    };
    if listed("ad_hoc_closures") {
        return true;
    }
    let Ok(day) = chrono::NaiveDate::parse_from_str(date, "%Y-%m-%d") else {
        return false;
    };
    let bound = |key: &str| {
        calendar
            .get(key)
            .and_then(Value::as_str)
            .and_then(|text| chrono::NaiveDate::parse_from_str(text, "%Y-%m-%d").ok())
    };
    let (Some(first), Some(last)) = (bound("first_session"), bound("last_session")) else {
        return false;
    };
    if day < first || day > last {
        return false;
    }
    use chrono::Datelike;
    if day.weekday().num_days_from_monday() < 5 {
        listed("closed_weekdays")
    } else {
        !listed("open_weekend_days")
    }
}

/// `readers.build_market_briefs_section(state_dir, session_date=...)` over the brief store index.
fn market_briefs_section(
    briefs: &Outcome<Catalog>,
    heads: &mut HeadCache,
    session_date: &str,
    calendar: Option<&Value>,
) -> (Value, bool) {
    let calendar = calendar.and_then(Value::as_object);
    let catalog = match briefs {
        Outcome::Unreadable(reason) => {
            return (
                json!({
                    "status": "BROKEN", "session_date": session_date, "kinds": {},
                    "non_trading_session": non_trading(calendar, session_date),
                    "non_trading_dates": [],
                    "errors": [{"file": "<catalog>", "error": super::py::py_clip(reason, 300)}],
                }),
                false,
            );
        }
        Outcome::Missing => Catalog::default(),
        Outcome::Loaded(catalog) => catalog.clone(),
    };
    let (entries, errors) = reports::verified(&catalog, heads);
    let transient = errors
        .iter()
        .any(|(_, reason)| reason.starts_with(reports::TRANSIENT_REASON));
    let mut kinds = Map::new();
    let mut current_count = 0;
    for kind in reports::KINDS {
        let mut history: Vec<&&reports::ReportEntry> = entries
            .iter()
            .filter(|entry| entry.head.kind == kind)
            .collect();
        // `catalog.briefs` order: (data_cutoff as written, sequence), then the file path.
        history.sort_by(|a, b| {
            (&a.head.data_cutoff_raw, a.head.sequence, &a.path).cmp(&(
                &b.head.data_cutoff_raw,
                b.head.sequence,
                &b.path,
            ))
        });
        let items = history
            .iter()
            .filter(|entry| entry.head.session_date == session_date)
            .count();
        current_count += items;
        let last = history.last();
        kinds.insert(
            kind.to_string(),
            json!({
                "status": if items > 0 { "PRODUCED" } else { "NOT_PRODUCED" },
                // The brief bodies are counted, not carried (the digest keeps the count).
                "items": vec![json!({}); items],
                "last_successful_at": last.map(|entry| entry.head.data_cutoff_raw.clone()),
                "last_successful_session_date": last.map(|entry| entry.head.session_date.clone()),
            }),
        );
    }
    let mut dates: Vec<&str> = entries
        .iter()
        .map(|entry| entry.head.session_date.as_str())
        .collect();
    dates.sort_unstable();
    dates.dedup();
    let available: Vec<&str> = dates[dates.len().saturating_sub(30)..].to_vec();
    let has_errors = !errors.is_empty();
    let status = match (current_count > 0, has_errors) {
        (true, true) => "PARTIAL",
        (false, true) => "BROKEN",
        (true, false) => "VALID",
        (false, false) => "EMPTY",
    };
    let section = json!({
        "status": status,
        "session_date": session_date,
        "kinds": kinds,
        "available_dates": available,
        "non_trading_session": non_trading(calendar, session_date),
        "non_trading_dates": available.iter().filter(|day| non_trading(calendar, day)).collect::<Vec<_>>(),
        "history_delivery": MARKET_BRIEF_HISTORY_DELIVERY,
        "errors": errors.iter().map(|(file, error)| json!({"file": file, "error": error})).collect::<Vec<_>>(),
        "blank_reason": if status == "EMPTY" { json!("선택 거래일 브리핑 미생성.") } else { Value::Null },
    });
    (section, transient)
}

/// `common._section_health(section)` → (health, derived error code).
pub fn section_health(section: &Map<String, Value>) -> (&'static str, Option<&'static str>) {
    let upper = |key: &str| py_strip(&str_or_empty(section.get(key))).to_uppercase();
    let status = upper("status");
    let freshness = upper("freshness");
    let has_errors = section.get("error").is_some_and(truthy)
        || matches!(section.get("errors"), Some(Value::Array(errors)) if !errors.is_empty());
    let has_rows = ["rows", "items", "top", "watching", "entered"]
        .iter()
        .any(|key| matches!(section.get(*key), Some(Value::Array(rows)) if !rows.is_empty()));
    if has_errors {
        return (
            "BROKEN",
            Some(if has_rows {
                "SECTION_PARTIAL_ERROR"
            } else {
                "SECTION_ERROR"
            }),
        );
    }
    if matches!(
        status.as_str(),
        "BROKEN" | "ERROR" | "FAILED" | "PERMISSION_DENIED"
    ) {
        let code = if status == "PERMISSION_DENIED" {
            "PERMISSION_DENIED"
        } else {
            "SECTION_ERROR"
        };
        return ("BROKEN", Some(code));
    }
    if matches!(status.as_str(), "PARTIAL" | "DEGRADED") {
        return ("PARTIAL", None);
    }
    if status == "SOURCE_DATE_MISMATCH" {
        return ("PARTIAL", Some("SECTION_SOURCE_DATE_MISMATCH"));
    }
    if status == "PENDING" {
        return ("PENDING", None);
    }
    if status == "EMPTY" {
        return ("EMPTY", None);
    }
    if status == "MISSING" {
        return ("UNSUPPORTED", Some("SECTION_UNSUPPORTED"));
    }
    if status == "INSUFFICIENT_SAMPLE" {
        return ("PENDING", Some("SECTION_INSUFFICIENT_SAMPLE"));
    }
    if freshness == "STALE" || status == "STALE" {
        return ("STALE", None);
    }
    if status.starts_with("UNAVAILABLE")
        || matches!(
            status.as_str(),
            "UNSUPPORTED" | "NOT_SUPPORTED" | "NOT_WIRED" | "NOT_REQUESTED" | "NOT_CONFIGURED"
        )
    {
        return ("UNSUPPORTED", Some("SECTION_UNSUPPORTED"));
    }
    ("LIVE", None)
}

/// `reference.stamp_envelope` (the export's `_finalize_surface_snapshot` stamp without the
/// cutoff `as_of` fallback) on an enveloped section.
fn stamp_envelope(section: &mut Map<String, Value>, name: &str) {
    if UNENVELOPED.contains(&name) {
        return;
    }
    let (health, derived) = section_health(section);
    section.insert("health".into(), json!(health));
    let source = ["source", "provider"]
        .iter()
        .find_map(|key| section.get(*key).filter(|v| truthy(v)).cloned())
        .unwrap_or_else(|| json!(DEFAULT_SOURCE));
    section.insert("source".into(), source);
    let own = [
        "as_of",
        "asof",
        "fetched_at_utc",
        "created_at_utc",
        "updated_at_utc",
        "data_cutoff",
        "pit_cutoff",
    ]
    .iter()
    .find_map(|key| {
        section
            .get(*key)
            .filter(|v| v.as_str().is_some_and(|text| !py_strip(text).is_empty()))
            .cloned()
    });
    match own {
        Some(own) => {
            section.insert("as_of".into(), own);
        }
        None => {
            section.remove("as_of");
        }
    }
    section.entry("blank_reason").or_insert(Value::Null);
    let code = match section.get("error_code") {
        Some(value) if truthy(value) => value.clone(),
        _ => json!(derived),
    };
    section.insert("error_code".into(), code);
}

/// `readers._section_population(section, key)`: a list's length or a non-negative integer.
pub fn population(section: &Value, key: &str) -> u64 {
    match section.get(key) {
        Some(Value::Array(rows)) => rows.len() as u64,
        Some(Value::Number(n)) => n.as_u64().unwrap_or(0),
        _ => 0,
    }
}

/// `reference.producer_roots_section`: the collector's resolved roots and the §14 state-layer
/// anomaly over the published sections (the watchlist and the scan are the frozen sections).
fn producer_roots(
    (state_total, observe_total): (u64, u64),
    job_facts: &Map<String, Value>,
) -> Value {
    let anomaly = (state_total == 0 && observe_total > 0).then(|| {
        format!(
            "state 계층 전 섹션 0건인데 observe 계층은 {observe_total}건 — state 루트 오해석 의심(워치리스트·시나리오·분석잡 원장을 확인하라)"
        )
    });
    json!({
        "state_dir_resolved": get(job_facts, "state_dir_resolved"),
        "observe_dir_resolved": get(job_facts, "observe_dir_resolved"),
        "ledger_dir_resolved": get(job_facts, "ledger_dir_resolved"),
        "cwd": get(job_facts, "cwd"),
        "state_dir_exists": get(job_facts, "state_dir_exists"),
        "state_population": state_total,
        "observe_population": observe_total,
        "entrypoint": get(job_facts, "entrypoint"),
        "state_layer_anomaly": anomaly,
    })
}

/// The health of a frozen section in the index: [`RETIRED_PRODUCER`], never the health the seed
/// stamped (that was the retired producer's verdict at seed time, not a current one).
fn frozen_health(_section: &Section) -> String {
    RETIRED_PRODUCER.to_string()
}

/// `reference.section_health_index`.
fn section_health_index<'a>(
    frozen: &BTreeMap<String, Section>,
    projected: impl Fn(&str) -> Option<&'a Value>,
) -> Value {
    let mut out = Map::new();
    for name in HEALTH_ORDER {
        if let Some(section) = projected(name).and_then(Value::as_object) {
            let health = match section.get("health") {
                Some(value) if truthy(value) => py_str(value),
                _ => section_health(section).0.to_string(),
            };
            out.insert(name.to_string(), json!(health));
        } else if let Some(section) = frozen.get(name).filter(|s| s.is_object) {
            out.insert(name.to_string(), json!(frozen_health(section)));
        }
    }
    Value::Object(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn health_follows_the_export_vocabulary() {
        let health = |value: Value| section_health(value.as_object().unwrap()).0;
        assert_eq!(
            health(json!({"status": "UNAVAILABLE_NO_APPROVED_MODEL"})),
            "UNSUPPORTED"
        );
        assert_eq!(health(json!({"status": "OK", "error": "x"})), "BROKEN");
        assert_eq!(health(json!({"status": " degraded "})), "PARTIAL");
        assert_eq!(health(json!({"freshness": "stale"})), "STALE");
        assert_eq!(health(json!({})), "LIVE");
    }

    #[test]
    fn a_holiday_is_confirmed_only_inside_the_table() {
        let calendar = json!({
            "status": "OBSERVED", "first_session": "2026-01-02", "last_session": "2027-10-01",
            "closed_weekdays": ["2026-09-24"], "open_weekend_days": [],
            "ad_hoc_closures": ["2026-06-03"],
        });
        let calendar = calendar.as_object();
        assert!(non_trading(calendar, "2026-09-24"));
        assert!(!non_trading(calendar, "2026-09-23"));
        assert!(non_trading(calendar, "2026-09-26")); // Saturday
        assert!(!non_trading(calendar, "2025-12-31")); // before the bounds: unknown
        assert!(non_trading(calendar, "2026-06-03"));
        assert!(!non_trading(None, "2026-09-26"));
    }
}
