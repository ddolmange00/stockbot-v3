//! The importer thread: poll the legacy files, rebuild the read models,
//! publish a new snapshot only when its content changed, and invalidate.
//!
//! Requests never parse the export: they read the last [`Published`] bytes
//! from the [`Store`]. (A session-report body is the one read made at request
//! time — [`Store::report`] builds it and keeps the last eight in an LRU; when
//! the index or the AI commentary date changes, the tick builds the latest
//! brief of each kind ahead, so the first request after a new brief is served
//! from memory.) The thread re-evaluates the models on every tick even when no
//! file changed, because several rules are clocks, not files — the export's
//! 5-minute staleness, a live value's 5-minute age, the worker session's age,
//! the watchdog check's age, VIX's 36 hours, a kill switch's
//! `auto_release_at`, a scan's `scan_freshness`, a candidate file's
//! `expires_at`, the KST date (today's trade-event partition, the calendar's
//! `today_kst`) — and the runner's liveness is a process-table fact. A tick
//! that only moves a clock-only field (`ModelOutput::volatile`, i.e.
//! `surface_snapshot.age_sec`) publishes nothing, so `age_sec` is the age *at*
//! `generated_at` and the ETag stays put until something a reader acts on
//! changes.
//!
//! The thread also keeps the alert onset memory (`models::Context::memory`)
//! and the symbol dictionary index ([`NameIndex`], rebuilt when a master changes).
//!
//! Every tick runs under `catch_unwind`, and the thread records when it last
//! finished one ([`ImporterStatus`], the wall clock at the tick's end — a long
//! import does not age the last completed tick); the health handler reads that
//! at request time, so a stopped importer is reported even though it can no
//! longer publish anything itself.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, RwLock};
use std::thread;
use std::time::{Duration, SystemTime};

use serde_json::Value;

use super::account_toss::{self, TossReader};
use super::atlas::{self, Atlas, AtlasIndex};
use super::briefing::{self, AiDate, NameIndex, View};
use super::discover::{self, DiscoverFiles};
use super::envelope::{Effort, Published, SourceFile, canonical_json, content_id_of, stable_key};
use super::hub::Hub;
use super::market_context::{self, LakeFeatures};
use super::models::{self, Context, HealthFacts, ModelOutput, OnsetMemory};
use super::runtime::{self, RuntimeConfig, RuntimeRead};
use super::semantic::{SemanticOverlay, SemanticReader};
use super::session_briefs::{self, SessionBriefs};
use super::system_ext::{self, SystemReader};
use crate::legacy_import::reports::{Catalog, ReportEntry};
use crate::legacy_import::rules::OsProcessQuery;
use crate::legacy_import::universe::UniverseItem;
use crate::legacy_import::{FileMeta, Importer, Outcome, SourceId, system_time_us};

/// Session-report bodies kept built (plan/UI.md §15: LRU 8).
pub const REPORT_CACHE: usize = 8;

/// Wall clock, µs since the Unix epoch (0 if the clock is before 1970).
pub fn now_us() -> i64 {
    system_time_us(SystemTime::now()).unwrap_or(0)
}

/// The universe indices a search runs over, with their `source.files`.
#[derive(Debug)]
pub struct Universe {
    /// KR index.
    pub kr: Outcome<Vec<UniverseItem>>,
    /// US index.
    pub us: Outcome<Vec<UniverseItem>>,
    /// `source.files` of both masters.
    pub files: Vec<SourceFile>,
}

/// The health model as the importer last built it (`ws` and `importer` are
/// added per request).
#[derive(Debug)]
pub struct HealthCore {
    /// `data` without `ws`/`importer`.
    pub data: Value,
    /// Every source's `source.files` entry.
    pub files: Vec<SourceFile>,
}

/// Whether the importer thread is running and when it last finished a tick.
#[derive(Debug, Default)]
pub struct ImporterStatus {
    running: AtomicBool,
    last_tick_us: AtomicI64,
}

impl ImporterStatus {
    /// `(thread running, last completed tick in µs — 0 before the first)`.
    pub fn read(&self) -> (bool, i64) {
        (
            self.running.load(Ordering::Acquire),
            self.last_tick_us.load(Ordering::Acquire),
        )
    }

    fn ticked(&self, at_us: i64) {
        self.last_tick_us.store(at_us, Ordering::Release);
    }
}

/// Marks the importer stopped however its loop ends, a panic included.
struct RunningGuard<'a>(&'a ImporterStatus);

impl Drop for RunningGuard<'_> {
    fn drop(&mut self) {
        self.0.running.store(false, Ordering::Release);
    }
}

/// One published read model: its schema and its last snapshot.
#[derive(Debug)]
struct Slot {
    schema: &'static str,
    kind: &'static str,
    published: RwLock<Arc<Published>>,
    /// When the importer last published it (µs; 0 = not yet).
    published_at_us: AtomicI64,
}

/// A model republished within this long of its previous snapshot is live
/// ([`Effort::Live`]).
pub const LIVE_WINDOW_US: i64 = 60_000_000;
/// The importer's interval while nobody reads the desk ([`Store::idle`]):
/// the files are polled and the models rebuilt this often instead of every
/// `--poll-ms`; the first request or WebSocket after a quiet spell wakes it.
pub const IDLE_POLL: Duration = Duration::from_secs(5);
/// No request and no WebSocket client for this long = idle.
pub const IDLE_AFTER_US: i64 = 30_000_000;
/// The export models that read neither the runner nor a per-tick fact —
/// the calendar, the event radar and the screener (together ~50 ms a build,
/// 2026-09-29). They are rebuilt when an input the importer watches changed
/// (an export file, a master, a semantic overlay) and otherwise every
/// [`STEADY_EVERY_US`] (their clock rules — a stale export, a KST date — and
/// the screener's unpolled files are then at most that late).
const STEADY_MODELS: [Model; 3] = [Model::Calendar, Model::EventRadar, Model::Screener];
/// The longest a steady model goes without a rebuild.
pub const STEADY_EVERY_US: i64 = 10_000_000;
/// How often the US scan names' last daily closes are looked up again (the
/// lake commits daily bars once a session).
pub const US_CLOSES_EVERY_US: i64 = 60_000_000;

/// Which read model (the order of `Store::models`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Model {
    /// `ui.safety.v1`.
    Safety,
    /// `ui.index_strip.v1`.
    IndexStrip,
    /// `ui.symbol_dictionary.v1`.
    Dictionary,
    /// `ui.briefing.v1`.
    Briefing,
    /// `ui.sector_flow.v1`.
    SectorFlow,
    /// `ui.calendar.v1`.
    Calendar,
    /// `ui.event_radar.v1`.
    EventRadar,
    /// `ui.automation.v1`.
    Automation,
    /// `ui.candidate_row.v1`, `view=top5`.
    CandidatesTop5,
    /// `ui.candidate_row.v1`, `view=full`.
    CandidatesFull,
    /// `ui.session_report_index.v1`.
    SessionReports,
    /// `ui.market_context.v1` — market-scope features from the lake (DAT-22).
    MarketContext,
    /// `ui.runtime_auto.v1`, KR (plan/UI.md §16).
    RuntimeAutoKr,
    /// `ui.runtime_auto.v1`, US.
    RuntimeAutoUs,
    /// `ui.runtime_account.v1`, KR.
    RuntimeAccountKr,
    /// `ui.runtime_account.v1`, US.
    RuntimeAccountUs,
    /// `ui.runtime_health.v1`.
    RuntimeSystem,
    /// `ui.discover.v1`, KR (plan/UI.md §17).
    DiscoverKr,
    /// `ui.discover.v1`, US.
    DiscoverUs,
    /// `ui.watchlist.v1`.
    Watchlist,
    /// `ui.screener.v1`.
    Screener,
    /// `ui.account.v1` — the Toss account (plan/UI.md §20).
    Account,
    /// `ui.data_health.v1` (§20).
    DataHealth,
    /// `ui.log_tail.v1` (§20).
    LogTail,
    /// `ui.market_map.v1`, KR (plan/UI.md §21).
    AtlasMapKr,
    /// `ui.market_map.v1`, US.
    AtlasMapUs,
    /// `ui.knowledge.v1`.
    AtlasKnowledge,
    /// `ui.report_library.v1`.
    AtlasLibrary,
    /// `ui.sector_tree.v1` (plan/UI.md §21.1).
    AtlasSectors,
    /// `ui.sector_graph.v1`, KR (plan/UI.md §21.2).
    AtlasGraphKr,
    /// `ui.sector_graph.v1`, US.
    AtlasGraphUs,
}

impl Model {
    const ALL: [Model; 31] = [
        Model::Safety,
        Model::IndexStrip,
        Model::Dictionary,
        Model::Briefing,
        Model::SectorFlow,
        Model::Calendar,
        Model::EventRadar,
        Model::Automation,
        Model::CandidatesTop5,
        Model::CandidatesFull,
        Model::SessionReports,
        Model::MarketContext,
        Model::RuntimeAutoKr,
        Model::RuntimeAutoUs,
        Model::RuntimeAccountKr,
        Model::RuntimeAccountUs,
        Model::RuntimeSystem,
        Model::DiscoverKr,
        Model::DiscoverUs,
        Model::Watchlist,
        Model::Screener,
        Model::Account,
        Model::DataHealth,
        Model::LogTail,
        Model::AtlasMapKr,
        Model::AtlasMapUs,
        Model::AtlasKnowledge,
        Model::AtlasLibrary,
        Model::AtlasSectors,
        Model::AtlasGraphKr,
        Model::AtlasGraphUs,
    ];

    /// `(invalidation topic, schema)`. The two candidate views are separate
    /// topics (§15 review): a change to the full list alone does not make the
    /// board refetch its top five.
    const fn identity(self) -> (&'static str, &'static str) {
        match self {
            Model::Safety => ("safety", models::SAFETY),
            Model::IndexStrip => ("index_strip", models::INDEX_STRIP),
            Model::Dictionary => ("symbols", models::SYMBOL_DICTIONARY),
            Model::Briefing => ("briefing", briefing::BRIEFING),
            Model::SectorFlow => ("sector_flow", briefing::SECTOR_FLOW),
            Model::Calendar => ("calendar", briefing::CALENDAR),
            Model::EventRadar => ("event_radar", briefing::EVENT_RADAR),
            Model::Automation => ("automation", briefing::AUTOMATION),
            Model::CandidatesTop5 => ("candidates_top5", briefing::CANDIDATE_ROW),
            Model::CandidatesFull => ("candidates_full", briefing::CANDIDATE_ROW),
            Model::SessionReports => ("session_reports", briefing::SESSION_REPORT_INDEX),
            Model::MarketContext => ("market_context", market_context::MARKET_CONTEXT),
            Model::RuntimeAutoKr => ("runtime_auto_kr", runtime::RUNTIME_AUTO),
            Model::RuntimeAutoUs => ("runtime_auto_us", runtime::RUNTIME_AUTO),
            Model::RuntimeAccountKr => ("runtime_account_kr", runtime::RUNTIME_ACCOUNT),
            Model::RuntimeAccountUs => ("runtime_account_us", runtime::RUNTIME_ACCOUNT),
            Model::RuntimeSystem => ("runtime_system", runtime::RUNTIME_HEALTH),
            Model::DiscoverKr => ("discover_kr", discover::DISCOVER),
            Model::DiscoverUs => ("discover_us", discover::DISCOVER),
            Model::Watchlist => ("watchlist", discover::WATCHLIST),
            Model::Screener => ("screener", discover::SCREENER),
            Model::Account => ("account", account_toss::ACCOUNT),
            Model::DataHealth => ("data_health", system_ext::DATA_HEALTH),
            Model::LogTail => ("system_logs", system_ext::LOG_TAIL),
            Model::AtlasMapKr => ("atlas_map_kr", atlas::MARKET_MAP),
            Model::AtlasMapUs => ("atlas_map_us", atlas::MARKET_MAP),
            Model::AtlasKnowledge => ("atlas_knowledge", atlas::KNOWLEDGE),
            Model::AtlasLibrary => ("atlas_library", atlas::REPORT_LIBRARY),
            Model::AtlasSectors => ("atlas_sectors", atlas::SECTOR_TREE),
            Model::AtlasGraphKr => ("atlas_graph_kr", atlas::graph::SECTOR_GRAPH),
            Model::AtlasGraphUs => ("atlas_graph_us", atlas::graph::SECTOR_GRAPH),
        }
    }

    /// `source.kind`: the runner adapter's models are `RUNTIME`, the rest the
    /// legacy importer's.
    const fn kind(self) -> &'static str {
        match self {
            Model::RuntimeAutoKr
            | Model::RuntimeAutoUs
            | Model::RuntimeAccountKr
            | Model::RuntimeAccountUs
            | Model::RuntimeSystem => runtime::SOURCE_KIND,
            // The scan export joined with the runner's own facts (§17).
            Model::DiscoverKr | Model::DiscoverUs | Model::Watchlist => discover::JOINED_KIND,
            _ => super::envelope::SOURCE_KIND,
        }
    }

    /// The discover model of `market` (`KR`/`US`).
    pub fn discover(market: &str) -> Option<Model> {
        match market {
            "KR" => Some(Model::DiscoverKr),
            "US" => Some(Model::DiscoverUs),
            _ => None,
        }
    }

    /// The runner auto model of `market` (`KR`/`US`).
    pub fn runtime_auto(market: &str) -> Option<Model> {
        match market {
            "KR" => Some(Model::RuntimeAutoKr),
            "US" => Some(Model::RuntimeAutoUs),
            _ => None,
        }
    }

    /// The atlas graph model of `market` (plan/UI.md §21.2).
    pub fn atlas_graph(market: &str) -> Option<Model> {
        match market {
            "KR" => Some(Model::AtlasGraphKr),
            "US" => Some(Model::AtlasGraphUs),
            _ => None,
        }
    }

    /// The atlas map model of `market` (plan/UI.md §21).
    pub fn atlas_map(market: &str) -> Option<Model> {
        match market {
            "KR" => Some(Model::AtlasMapKr),
            "US" => Some(Model::AtlasMapUs),
            _ => None,
        }
    }

    /// The runner account model of `market`.
    pub fn runtime_account(market: &str) -> Option<Model> {
        match market {
            "KR" => Some(Model::RuntimeAccountKr),
            "US" => Some(Model::RuntimeAccountUs),
            _ => None,
        }
    }
}

/// A built body's key: the brief file's path, length and mtime, and the AI
/// commentary date its `ai` block was judged against.
pub type ReportKey = (PathBuf, FileMeta, AiDate);

/// The built bodies, most recent first.
type ReportEntries = Vec<(ReportKey, Arc<Published>)>;

/// The last [`REPORT_CACHE`] session-report bodies built, most recent first,
/// keyed by [`ReportKey`]: a rewritten file, or a new AI commentary date, is
/// a new key. Only a body that was read and passed its checks is kept — a
/// refused body and a read that failed are built again on the next request.
#[derive(Debug, Default)]
pub struct ReportCache {
    entries: Mutex<ReportEntries>,
}

impl ReportCache {
    fn lock(&self) -> MutexGuard<'_, ReportEntries> {
        self.entries.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The cached body, moved to the front.
    pub fn get(&self, key: &ReportKey) -> Option<Arc<Published>> {
        let mut entries = self.lock();
        let index = entries.iter().position(|(known, _)| known == key)?;
        let entry = entries.remove(index);
        let published = Arc::clone(&entry.1);
        entries.insert(0, entry);
        Some(published)
    }

    /// Caches a body, evicting the least recently used past [`REPORT_CACHE`].
    pub fn put(&self, key: ReportKey, published: Arc<Published>) {
        let mut entries = self.lock();
        entries.retain(|(known, _)| *known != key);
        entries.insert(0, (key, published));
        entries.truncate(REPORT_CACHE);
    }

    /// Cached bodies.
    pub fn len(&self) -> usize {
        self.lock().len()
    }

    /// Whether nothing is cached.
    pub fn is_empty(&self) -> bool {
        self.lock().is_empty()
    }
}

/// Builds one `ui.session_report.v1` envelope: `Ok((envelope, keep))` —
/// `keep` when the body was read and passed (a refused body is served with
/// `data: null` but not kept) — or `Err` for a read that failed.
pub fn build_report(
    entry: &ReportEntry,
    ai: &AiDate,
    now_us: i64,
) -> Result<(Published, bool), String> {
    let (data, files) = briefing::report_body(entry, ai)?;
    let keep = !data.is_null();
    let published = Published::build(
        briefing::SESSION_REPORT,
        &data,
        &files,
        now_us,
        String::new(),
        Effort::Published,
    );
    Ok((published, keep))
}

/// The published read models every request reads.
#[derive(Debug)]
pub struct Store {
    models: Vec<Slot>,
    health: RwLock<Arc<HealthCore>>,
    universe: RwLock<Arc<Universe>>,
    reports: RwLock<Arc<Option<Catalog>>>,
    /// The AI commentary date of the last tick's export.
    ai: RwLock<Arc<AiDate>>,
    bodies: ReportCache,
    status: ImporterStatus,
    poll: Duration,
    /// The symbol dictionary index (request-time runner reads join names).
    names: RwLock<Arc<NameIndex>>,
    /// What the runner adapter reads (plan/UI.md §16).
    runtime: RuntimeConfig,
    /// The repository root and the instrument read caches (plan/UI.md §19).
    instrument: super::analysis::InstrumentReads,
    /// What an atlas relations request reads (plan/UI.md §21).
    atlas: RwLock<Arc<AtlasIndex>>,
    /// The semantic overlays of the last tick (plan/UI.md §24) — the
    /// instrument page joins them at request time.
    semantic: RwLock<Arc<SemanticOverlay>>,
    /// When a request last reached the server (µs, [`Store::touch`]).
    last_request_us: AtomicI64,
    /// Wakes the importer out of its wait: a request after a quiet spell, stop.
    wake: (Mutex<bool>, Condvar),
}

fn read<T>(slot: &RwLock<Arc<T>>) -> Arc<T> {
    Arc::clone(&slot.read().unwrap_or_else(PoisonError::into_inner))
}

fn write<T>(slot: &RwLock<Arc<T>>, value: T) {
    *slot.write().unwrap_or_else(PoisonError::into_inner) = Arc::new(value);
}

impl Store {
    fn new(poll: Duration, runtime: RuntimeConfig, root: &Path) -> Store {
        Store {
            models: Model::ALL
                .into_iter()
                .map(|model| {
                    let (_, schema) = model.identity();
                    // Replaced by the first tick, which runs before the socket accepts.
                    Slot {
                        schema,
                        kind: model.kind(),
                        published: RwLock::new(Arc::new(Published::build_kind(
                            model.kind(),
                            schema,
                            &Value::Null,
                            &[],
                            0,
                            String::new(),
                            Effort::Dynamic,
                        ))),
                        published_at_us: AtomicI64::new(0),
                    }
                })
                .collect(),
            health: RwLock::new(Arc::new(HealthCore {
                data: Value::Null,
                files: Vec::new(),
            })),
            universe: RwLock::new(Arc::new(Universe {
                kr: Outcome::Missing,
                us: Outcome::Missing,
                files: Vec::new(),
            })),
            reports: RwLock::new(Arc::new(None)),
            ai: RwLock::new(Arc::new(AiDate::Unknown(
                "임포터가 아직 한 번도 틱을 마치지 못함".to_string(),
            ))),
            bodies: ReportCache::default(),
            status: ImporterStatus::default(),
            poll,
            names: RwLock::new(Arc::new(NameIndex::default())),
            instrument: super::analysis::InstrumentReads::new(root)
                .with_live_state(runtime.state_dirs.first().cloned()),
            runtime,
            atlas: RwLock::new(Atlas::new(Path::new("")).index()),
            semantic: RwLock::new(Arc::new(SemanticOverlay::default())),
            last_request_us: AtomicI64::new(0),
            wake: (Mutex::new(false), Condvar::new()),
        }
    }

    /// A request reached the server at `now_us`; the first one after a quiet
    /// spell ([`IDLE_AFTER_US`]) wakes the importer, so the next snapshot is
    /// built now rather than at the end of the idle interval.
    pub fn touch(&self, now_us: i64) {
        let before = self.last_request_us.swap(now_us, Ordering::AcqRel);
        if now_us.saturating_sub(before) >= IDLE_AFTER_US {
            self.wake();
        }
    }

    /// Wakes the importer out of its wait (a request after a quiet spell, stop).
    pub fn wake(&self) {
        let (flag, signal) = &self.wake;
        *flag.lock().unwrap_or_else(PoisonError::into_inner) = true;
        signal.notify_all();
    }

    /// Waits `interval` or until [`Store::wake`], whichever is first.
    fn wait(&self, interval: Duration) {
        let (flag, signal) = &self.wake;
        let deadline = std::time::Instant::now() + interval;
        let mut woken = flag.lock().unwrap_or_else(PoisonError::into_inner);
        while !*woken {
            let now = std::time::Instant::now();
            if now >= deadline {
                break;
            }
            woken = signal
                .wait_timeout(woken, deadline - now)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
        *woken = false;
    }

    /// Nobody reads the desk: no WebSocket client and no request for
    /// [`IDLE_AFTER_US`].
    pub fn idle(&self, clients: usize, now_us: i64) -> bool {
        clients == 0
            && now_us.saturating_sub(self.last_request_us.load(Ordering::Acquire)) >= IDLE_AFTER_US
    }

    /// The semantic overlays the last tick read (plan/UI.md §24).
    pub fn semantic(&self) -> Arc<SemanticOverlay> {
        read(&self.semantic)
    }

    /// The atlas index the last tick built (plan/UI.md §21).
    pub fn atlas(&self) -> Arc<AtlasIndex> {
        read(&self.atlas)
    }

    /// The symbol dictionary index the last tick built.
    pub fn names(&self) -> Arc<NameIndex> {
        read(&self.names)
    }

    /// What the runner adapter reads.
    pub fn runtime_config(&self) -> &RuntimeConfig {
        &self.runtime
    }

    /// The instrument reads (plan/UI.md §19): repository root and caches.
    pub fn instrument(&self) -> &super::analysis::InstrumentReads {
        &self.instrument
    }

    fn slot(&self, model: Model) -> &Slot {
        // `models` is built from `Model::ALL`, in that order.
        let index = Model::ALL
            .iter()
            .position(|known| *known == model)
            .unwrap_or_default();
        &self.models[index]
    }

    /// The last published snapshot of `model`.
    pub fn model(&self, model: Model) -> Arc<Published> {
        read(&self.slot(model).published)
    }

    /// `ui.safety.v1`.
    pub fn safety(&self) -> Arc<Published> {
        self.model(Model::Safety)
    }

    /// `ui.index_strip.v1`.
    pub fn index_strip(&self) -> Arc<Published> {
        self.model(Model::IndexStrip)
    }

    /// `ui.symbol_dictionary.v1`.
    pub fn dictionary(&self) -> Arc<Published> {
        self.model(Model::Dictionary)
    }

    /// The health model's importer-built part.
    pub fn health(&self) -> Arc<HealthCore> {
        read(&self.health)
    }

    /// The universe the search reads.
    pub fn universe(&self) -> Arc<Universe> {
        read(&self.universe)
    }

    /// The session-report index a report request resolves against (`None`
    /// while the store is missing or unreadable).
    pub fn reports(&self) -> Arc<Option<Catalog>> {
        read(&self.reports)
    }

    /// The AI commentary date a report body is judged against.
    pub fn ai_date(&self) -> Arc<AiDate> {
        read(&self.ai)
    }

    fn report_key(&self, entry: &ReportEntry) -> ReportKey {
        (entry.path.clone(), entry.meta, (*self.ai_date()).clone())
    }

    /// The kept body of `entry`, when there is one for the current AI date.
    pub fn cached_report(&self, entry: &ReportEntry) -> Option<Arc<Published>> {
        self.bodies.get(&self.report_key(entry))
    }

    /// The body of `entry`: kept, or built now (and kept when it passed).
    /// `Err` is a read that failed — contention, a vanished file — not kept.
    pub fn report(&self, entry: &ReportEntry) -> Result<Arc<Published>, String> {
        let key = self.report_key(entry);
        if let Some(kept) = self.bodies.get(&key) {
            return Ok(kept);
        }
        let (published, keep) = build_report(entry, &key.2, now_us())?;
        let published = Arc::new(published);
        if keep {
            self.bodies.put(key, Arc::clone(&published));
        }
        Ok(published)
    }

    /// The kept bodies (diagnostics and tests).
    pub fn report_cache(&self) -> &ReportCache {
        &self.bodies
    }

    /// `importer{alive, last_tick_at}`: alive while the thread runs and has
    /// finished a tick within three intervals — of the idle interval
    /// ([`IDLE_POLL`]) when that is longer than the poll: a request that
    /// ends a quiet spell asks before the importer it just woke has ticked.
    pub fn importer_status(&self, now_us: i64) -> (bool, Option<i64>) {
        let (running, last_tick_us) = self.status.read();
        let window_us =
            i64::try_from((self.poll.max(IDLE_POLL) * 3).as_micros()).unwrap_or(i64::MAX);
        let last = (last_tick_us > 0).then_some(last_tick_us);
        let alive = running && last.is_some_and(|at| now_us - at <= window_us);
        (alive, last)
    }
}

/// Process facts the health model reports.
#[derive(Clone, Debug)]
pub struct ProcessFacts {
    /// Bound address.
    pub bind: String,
    /// Start time, µs since epoch.
    pub started_at_us: i64,
    /// Poll interval.
    pub poll: Duration,
    /// Static asset directory.
    pub assets: PathBuf,
    /// The Rust deployments the runner adapter reads (plan/UI.md §16).
    pub runtime: RuntimeConfig,
}

/// What one tick published.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TickReport {
    /// Topics invalidated this tick, with the new `snapshot_id`.
    pub invalidated: Vec<(&'static str, String)>,
}

/// The importer thread's state.
pub struct Materializer {
    importer: Importer,
    lake: LakeFeatures,
    store: Arc<Store>,
    hub: Arc<Hub>,
    facts: ProcessFacts,
    names: Arc<NameIndex>,
    onsets: OnsetMemory,
    atlas: Atlas,
    first: bool,
    /// The steady export models ([`STEADY_MODELS`]): when they were last
    /// built, and each one's `source.files` of that build.
    steady: (i64, String, Vec<(Model, Vec<SourceFile>)>),
    /// The US scan names' last completed daily closes (the lake's month
    /// index) — gathered at most every [`US_CLOSES_EVERY_US`] or when the
    /// scan's names change: `(when, names, closes)`.
    us_closes: (
        i64,
        Vec<String>,
        std::collections::BTreeMap<String, (String, String)>,
    ),
    /// The repository root (the §17 files the importer does not poll).
    root: PathBuf,
    /// The latest core screens and tag-edge reports (§17).
    discover_files: DiscoverFiles,
    /// The Toss account store (plan/UI.md §20, `data/state/toss_account.sqlite`).
    toss: TossReader,
    /// The system page's lake, log and state files (§20).
    system: SystemReader,
    /// The market-specific session briefs (§15 note 2026-09-27).
    session_briefs: SessionBriefs,
    /// The reference-data producers' files (§23): the symbol dictionary and
    /// the sector-flow additions.
    refdata: super::refdata::RefFiles,
    /// The semantic producers' overlay files (plan/UI.md §24).
    semantic: SemanticReader,
}

impl Materializer {
    /// A materializer over the repository at `root`; the runner PID is asked
    /// of the OS through the read-only [`OsProcessQuery`]. Nothing is read
    /// until [`Materializer::tick`].
    pub fn new(root: &Path, hub: Arc<Hub>, facts: ProcessFacts) -> Materializer {
        Materializer {
            importer: Importer::new(root),
            lake: LakeFeatures::new(root),
            store: Arc::new(Store::new(facts.poll, facts.runtime.clone(), root)),
            hub,
            facts,
            names: Arc::new(NameIndex::default()),
            onsets: OnsetMemory::new(),
            atlas: Atlas::new(root),
            first: true,
            steady: (0, String::new(), Vec::new()),
            us_closes: (0, Vec::new(), std::collections::BTreeMap::new()),
            root: root.to_path_buf(),
            discover_files: DiscoverFiles::default(),
            toss: TossReader::new(root),
            system: SystemReader::new(root),
            session_briefs: SessionBriefs::new(root),
            refdata: super::refdata::RefFiles::new(root),
            semantic: SemanticReader::new(root),
        }
    }

    /// The store requests read.
    pub fn store(&self) -> Arc<Store> {
        Arc::clone(&self.store)
    }

    /// Publishes `output` as `model` when its stable content changed; returns
    /// the new id. The model is serialized once for its key and its body. A
    /// model that was last published less than [`LIVE_WINDOW_US`] ago is live
    /// (runner facts, marks): its snapshot is compressed only when a client
    /// asks for it ([`Effort::Live`]); a model that rarely changes is
    /// compressed now, at the high quality, as before.
    fn publish(&self, model: Model, output: &ModelOutput, now_us: i64) -> Option<String> {
        let slot = self.store.slot(model);
        let data_json = canonical_json(&output.data);
        let key = if output.volatile.is_empty() {
            content_id_of(&data_json, &output.files)
        } else {
            stable_key(&output.data, &output.files, output.volatile)
        };
        if read(&slot.published).stable_key == key {
            return None;
        }
        let last = slot.published_at_us.swap(now_us, Ordering::AcqRel);
        let live = last > 0 && now_us.saturating_sub(last) < LIVE_WINDOW_US;
        let published = Published::build_prepared(
            slot.kind,
            slot.schema,
            &output.data,
            data_json,
            &output.files,
            now_us,
            key,
            if live {
                Effort::Live
            } else {
                Effort::Published
            },
        );
        let id = published.snapshot_id.clone();
        write(&slot.published, published);
        Some(id)
    }

    /// One poll: re-import changed files, rebuild, publish, invalidate.
    pub fn tick(&mut self, now_us: i64) -> TickReport {
        let changed = self.importer.poll_at(now_us);
        let mut report = TickReport::default();
        let dictionary_changed = self.refdata.poll();
        let masters_changed = self.first
            || dictionary_changed
            || changed.contains(SourceId::KisSectorMaster)
            || changed.contains(SourceId::UsUniverseMaster);
        if masters_changed {
            let s = &self.importer.sources;
            self.names = Arc::new(
                NameIndex::build(&s.kr_master.outcome, &s.us_master.outcome)
                    .with_dictionary(self.refdata.dictionary()),
            );
            *self
                .store
                .names
                .write()
                .unwrap_or_else(PoisonError::into_inner) = Arc::clone(&self.names);
        }
        let index_changed = self.first || changed.contains(SourceId::MarketBriefs);
        if index_changed {
            write(
                &self.store.reports,
                self.importer
                    .sources
                    .market_briefs
                    .outcome
                    .loaded()
                    .cloned(),
            );
        }
        self.lake.refresh(now_us);
        self.discover_files.refresh(&self.root);
        // The runner adapter (plan/UI.md §16): read-only, every tick; with a
        // deployment named, `runner` is the Rust runner's. The §17 models join
        // the scan export with it.
        let runtime_read = RuntimeRead::poll(&self.facts.runtime, now_us);
        // The semantic overlays (plan/UI.md §24): re-read when a file changed,
        // joined onto the event radar and the calendar, and kept for the
        // instrument page's request-time join.
        let semantic_changed = self.semantic.poll();
        if semantic_changed {
            *self
                .store
                .semantic
                .write()
                .unwrap_or_else(PoisonError::into_inner) = self.semantic.overlay();
        }
        let semantic = self.semantic.overlay();
        let steady_age = now_us.saturating_sub(self.steady.0);
        let files_key = self.discover_files.fingerprint();
        let steady_due = self.first
            || changed.any()
            || masters_changed
            || semantic_changed
            || files_key != self.steady.1
            || !(0..STEADY_EVERY_US).contains(&steady_age);
        // A steady model not due keeps its snapshot; only its files stand in
        // (the health model's per-source rows read every model's files).
        let steady_kept = |model: Model| ModelOutput {
            data: Value::Null,
            files: self
                .steady
                .2
                .iter()
                .find(|(known, _)| *known == model)
                .map(|(_, files)| files.clone())
                .unwrap_or_default(),
            volatile: &[],
        };
        let (mut built, onsets, ai) = {
            let ctx = Context::with_memory(&self.importer, &OsProcessQuery, now_us, &self.onsets);
            let view = View::new(&ctx, &self.names).with_semantic(&semantic);
            let mut built: Vec<(Model, ModelOutput)> = vec![
                (Model::Safety, models::safety(&ctx)),
                (Model::IndexStrip, models::index_strip(&ctx)),
                (Model::Briefing, briefing::briefing(&view)),
                (Model::SectorFlow, briefing::sector_flow(&view)),
                (
                    Model::Calendar,
                    if steady_due {
                        briefing::calendar(&view)
                    } else {
                        steady_kept(Model::Calendar)
                    },
                ),
                (
                    Model::EventRadar,
                    if steady_due {
                        briefing::event_radar(&view)
                    } else {
                        steady_kept(Model::EventRadar)
                    },
                ),
                (Model::Automation, briefing::automation(&view)),
                (
                    Model::CandidatesTop5,
                    briefing::candidates(&view, Some(briefing::TOP_CANDIDATES)),
                ),
                (Model::CandidatesFull, briefing::candidates(&view, None)),
                (Model::SessionReports, briefing::report_index(&view)),
            ];
            // The US scan names' facts the candidate file lacks (§17,
            // 2026-09-29): the lake's last completed close, the atlas groups.
            let us_names = discover::us_scan_symbols(&view);
            let closes_age = now_us.saturating_sub(self.us_closes.0);
            let closes_every = if self.us_closes.2.len() < us_names.len() {
                STEADY_EVERY_US
            } else {
                US_CLOSES_EVERY_US
            };
            if us_names != self.us_closes.1 || !(0..closes_every).contains(&closes_age) {
                let closes =
                    super::analysis::chart::last_closes(self.store.instrument(), "US", &us_names);
                self.us_closes = (now_us, us_names.clone(), closes);
            }
            let atlas_now = self.atlas.index();
            let group_name = |groups: &[atlas::Group], index: usize| {
                groups
                    .get(index)
                    .filter(|g| g.name_status == "OK")
                    .and_then(|g| g.name.clone())
            };
            let us_groups = us_names
                .iter()
                .filter_map(|symbol| {
                    let graph = &atlas_now.us;
                    let node = graph.nodes.get(*graph.by_code.get(symbol)?)?;
                    Some((
                        symbol.clone(),
                        (
                            group_name(&graph.sectors, node.sector),
                            node.industry.and_then(|i| group_name(&graph.industries, i)),
                        ),
                    ))
                })
                .collect();
            let extras = discover::ScanExtras {
                us_close: self.us_closes.2.clone(),
                us_close_blank: Some(
                    "러너 기준가 없음 · lake 일봉 색인 준비 중이거나 이 종목의 완료 일봉 없음"
                        .to_string(),
                ),
                us_groups,
            };
            // §17: the scan head and funnel of `view=full` are reused.
            let stage4: Vec<(Model, ModelOutput)> = match built
                .iter()
                .find(|(model, _)| *model == Model::CandidatesFull)
            {
                Some((_, full)) => vec![
                    (
                        Model::DiscoverKr,
                        discover::discover(&view, full, &runtime_read, &self.discover_files, "KR"),
                    ),
                    (
                        Model::DiscoverUs,
                        discover::discover_with(
                            &view,
                            full,
                            &runtime_read,
                            &self.discover_files,
                            "US",
                            &extras,
                        ),
                    ),
                    (Model::Watchlist, discover::watchlist(&view, &runtime_read)),
                    (
                        Model::Screener,
                        if steady_due {
                            discover::screener(&view, &self.discover_files)
                        } else {
                            steady_kept(Model::Screener)
                        },
                    ),
                ],
                None => Vec::new(),
            };
            built.extend(stage4);
            (built, ctx.memory.clone(), briefing::ai_date(&view))
        };
        self.onsets = onsets;
        if steady_due {
            self.steady = (
                now_us,
                files_key,
                built
                    .iter()
                    .filter(|(model, _)| STEADY_MODELS.contains(model))
                    .map(|(model, output)| (*model, output.files.clone()))
                    .collect(),
            );
        }
        if let Some((_, flow)) = built
            .iter_mut()
            .find(|(model, _)| *model == Model::SectorFlow)
        {
            self.refdata.augment_sector_flow(flow);
        }
        built.push((
            Model::MarketContext,
            market_context::market_context(&self.lake, now_us),
        ));
        if let Some((_, safety)) = built.iter_mut().find(|(model, _)| *model == Model::Safety) {
            runtime::apply_runner(safety, &runtime_read);
        }
        // The briefing's per-market session briefs (§15 note 2026-09-27).
        self.session_briefs.refresh();
        if let Some((_, brief)) = built
            .iter_mut()
            .find(|(model, _)| *model == Model::Briefing)
        {
            session_briefs::apply(brief, &self.session_briefs, now_us);
        }
        // The display-only USD/KRW of the combined view is the rate the
        // market strip already shows (`ui.index_strip.v1` item `USDKRW`).
        let fx = built
            .iter()
            .find(|(model, _)| *model == Model::IndexStrip)
            .map_or_else(
                || runtime::display::fx_from_strip(&Value::Null),
                |(_, strip)| runtime::display::fx_from_strip(&strip.data),
            );
        for market in runtime::MARKETS {
            if let (Some(auto), Some(account)) =
                (Model::runtime_auto(market), Model::runtime_account(market))
            {
                built.push((auto, runtime::auto(&runtime_read, market, &self.names)));
                built.push((
                    account,
                    runtime::account_with_fx(&runtime_read, market, &self.names, &fx),
                ));
            }
        }
        built.push((Model::RuntimeSystem, runtime::system(&runtime_read)));
        // Stage 6 (plan/UI.md §20): the Toss account (its store re-read when a
        // commit moved it) and the system page's data and log models (each
        // file re-read only when it changed).
        self.toss.poll();
        built.push((
            Model::Account,
            account_toss::account(&self.toss, &self.names, now_us),
        ));
        self.system.poll(now_us);
        built.push((
            Model::DataHealth,
            system_ext::data_health(&self.system, &self.importer, &runtime_read),
        ));
        built.push((Model::LogTail, system_ext::log_tail(&self.system)));
        // The atlas (plan/UI.md §21): republished only when its inputs moved.
        let atlas = self.atlas.tick(now_us, &runtime_read, &self.names);
        *self
            .store
            .atlas
            .write()
            .unwrap_or_else(PoisonError::into_inner) = self.atlas.index();
        for (model, output) in [
            (Model::AtlasMapKr, atlas.map_kr),
            (Model::AtlasMapUs, atlas.map_us),
            (Model::AtlasKnowledge, atlas.knowledge),
            (Model::AtlasLibrary, atlas.library),
            (Model::AtlasSectors, atlas.sectors),
            (Model::AtlasGraphKr, atlas.graph_kr),
            (Model::AtlasGraphUs, atlas.graph_us),
        ] {
            if let Some(output) = output {
                built.push((model, output));
            }
        }
        for (model, output) in &built {
            if !steady_due && STEADY_MODELS.contains(model) {
                continue;
            }
            if let Some(id) = self.publish(*model, output, now_us) {
                report.invalidated.push((model.identity().0, id));
            }
        }
        let ai_changed = *self.store.ai_date() != ai;
        if ai_changed {
            write(&self.store.ai, ai);
        }
        if index_changed || ai_changed {
            self.prebuild_reports();
        }
        let symbol_files = models::symbol_files(&self.importer);
        if masters_changed {
            let s = &self.importer.sources;
            let universe = Universe {
                kr: s.kr_master.outcome.clone(),
                us: s.us_master.outcome.clone(),
                files: symbol_files.clone(),
            };
            let dictionary = ModelOutput {
                data: models::dictionary(&universe.kr, &universe.us),
                files: symbol_files.clone(),
                volatile: &[],
            };
            write(&self.store.universe, universe);
            if let Some(id) = self.publish(Model::Dictionary, &dictionary, now_us) {
                report.invalidated.push(("symbols", id));
            }
        }
        let mut groups: Vec<&[SourceFile]> =
            built.iter().map(|(_, output)| &output.files[..]).collect();
        groups.push(&symbol_files);
        let files = models::health_files(&groups);
        let facts = HealthFacts {
            bind: &self.facts.bind,
            started_at_us: self.facts.started_at_us,
            pid: std::process::id(),
            poll_interval_ms: u64::try_from(self.facts.poll.as_millis()).unwrap_or(u64::MAX),
            assets: &self.facts.assets,
            read_models: Model::ALL
                .iter()
                .map(|model| {
                    let published = self.store.model(*model);
                    (
                        published.schema,
                        published.snapshot_id.clone(),
                        published.generated_at.clone(),
                    )
                })
                .collect(),
            rust_authority: system_ext::rust_authority_marked(&self.root),
        };
        let health = models::health(&self.importer, &files, &facts);
        write(
            &self.store.health,
            HealthCore {
                data: health.data,
                files: health.files,
            },
        );
        self.first = false;
        for (topic, id) in &report.invalidated {
            self.hub.broadcast(topic, id);
        }
        // The wall clock at the end: `now_us` is when the tick began (or a
        // test's clock), and a long import must not age the last completed tick.
        self.store.status.ticked(self::now_us());
        report
    }

    /// Builds the latest brief of each kind for the current AI date (§15
    /// review: a first request measured 72.6 ms at p95), before the tick's
    /// invalidations go out — the client that refetches the index then finds
    /// the new brief built. A brief that cannot be read now is left to the
    /// request, which answers it as temporary.
    fn prebuild_reports(&self) {
        let catalog = self.store.reports();
        let Some(catalog) = catalog.as_ref() else {
            return;
        };
        for entry in catalog.latest_by_kind() {
            let _built = self.store.report(entry);
        }
    }

    /// Runs the first tick now, so nothing is served unpublished, and marks
    /// the importer running.
    pub fn prime(&mut self) -> TickReport {
        self.store.status.running.store(true, Ordering::Release);
        self.tick(now_us())
    }

    /// Runs [`Materializer::tick`] every `poll` on a dedicated thread until
    /// `stop` is set. The large export is parsed here, never on a request. A
    /// tick that panics is logged and the next one runs; the last completed
    /// tick is what `importer.last_tick_at` reports.
    pub fn spawn(mut self, stop: Arc<AtomicBool>) -> std::io::Result<thread::JoinHandle<()>> {
        let poll = self.facts.poll;
        let store = Arc::clone(&self.store);
        store.status.running.store(true, Ordering::Release);
        thread::Builder::new()
            .name("surface-importer".to_string())
            .spawn(move || {
                let _running = RunningGuard(&store.status);
                while !stop.load(Ordering::Relaxed) {
                    // Nobody reading: the idle interval; a request or a
                    // WebSocket client brings the poll interval back, and
                    // stop wakes the wait at once (no sleep slices).
                    let interval = if store.idle(self.hub.stats().clients, now_us()) {
                        poll.max(IDLE_POLL)
                    } else {
                        poll
                    };
                    store.wait(interval);
                    if stop.load(Ordering::Relaxed) {
                        break;
                    }
                    let now = now_us();
                    if catch_unwind(AssertUnwindSafe(|| self.tick(now))).is_err() {
                        eprintln!("stock-surface importer tick panicked; retrying next tick");
                    }
                }
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_report_cache_keeps_the_eight_most_recent() {
        let cache = ReportCache::default();
        let published = |n: u64| {
            Arc::new(Published::build(
                "x",
                &serde_json::json!(n),
                &[],
                0,
                String::new(),
                Effort::Dynamic,
            ))
        };
        let today = AiDate::Known("2026-09-23".to_string());
        let key = |n: u64| {
            (
                PathBuf::from(format!("r{n}.json")),
                FileMeta {
                    len: n,
                    modified_us: Some(1),
                },
                today.clone(),
            )
        };
        for n in 0..8 {
            cache.put(key(n), published(n));
        }
        assert_eq!(cache.len(), 8);
        assert!(cache.get(&key(0)).is_some(), "0 is now the most recent");
        cache.put(key(8), published(8));
        assert_eq!(cache.len(), REPORT_CACHE);
        assert!(cache.get(&key(1)).is_none(), "the least recent is evicted");
        assert!(cache.get(&key(0)).is_some());
        // A rewritten file (another length or mtime) is another key, and so
        // is another AI commentary date.
        let (path, _, ai) = key(2);
        let rewritten = (
            path.clone(),
            FileMeta {
                len: 99,
                modified_us: Some(1),
            },
            ai,
        );
        assert!(cache.get(&rewritten).is_none());
        let (_, meta, _) = key(2);
        let redated = (path, meta, AiDate::Known("2026-09-24".to_string()));
        assert!(cache.get(&redated).is_none());
        assert!(cache.get(&key(2)).is_some());
    }
}
