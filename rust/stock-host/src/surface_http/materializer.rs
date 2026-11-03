//! The importer thread: poll the legacy files, rebuild the read models,
//! publish a new snapshot only when its content changed, and invalidate.
//!
//! Requests never parse the export: they read the last [`Published`] bytes
//! from the [`Store`]. (A session-report body is the one read made at request
//! time — [`Store::report`] builds it and keeps the last eight in an LRU; when
//! the index or the AI commentary date changes, the tick builds the latest
//! brief of each kind ahead, so the first request after a new brief is served
//! from memory.) The thread re-evaluates the clock-driven export models on every tick even when
//! no file changed, because several rules are clocks, not files — the export's
//! 5-minute staleness, a live value's 5-minute age, the worker session's age,
//! the watchdog check's age, VIX's 36 hours, a kill switch's
//! `auto_release_at`, the board flows' `scan_freshness`, the KST date (today's trade-event partition, the calendar's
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
//!
//! # Change gate
//!
//! A tick reads a source again only when its change marker moved, and rebuilds a model fed by
//! the runner's rows only when one of its inputs did (DESK-1101 P3-1, measured 2026-11-01 with
//! every market closed: the desk read 108 MB/s and a tick took a median 1.9 s — `runtime_read`
//! 540 ms, `calendar_lists` 667 ms, `publish` 319 ms — reading the runner's two ~240 MB stores
//! whole on every poll because a heartbeat row had moved):
//!
//! | input | marker | on a move |
//! |---|---|---|
//! | `runtime.sqlite`, `execution.sqlite` of each state directory | the tables of the pages the commits since the last look wrote, from the write-ahead log (`change_gate::WalWatch`, "# Tables") | pages of rows the read restates or does not read only (the runtime's heartbeat and tick mark, the writer leases, the IPC session, the free list, an `execution.sqlite` table other than `orders` and `fills`): the last read's facts stand, the restated rows and the health documents are read again (`runtime::Reread::Liveness`); `runtime.sqlite` `alerts` besides: those too (`Reread::Alerts`); `orders` or `fills`: the `runtime.sqlite` facts stand (`Reread::Execution`); any other `runtime.sqlite` page, a schema or generation change, a reset or truncated log: read whole — and once more on the next tick (a commit is in the log a moment before a reader sees it). A checkpoint of a log read through moves nothing |
//! | the shadow configs, the paper opening ledger, each market's session date | stamps, the date | read whole |
//! | the clock | [`RUNTIME_KEEP_MAX_US`] | read whole (the read's windows move with time) |
//! | the export, the masters, the semantic overlays, the §17 files | the importer's change flags, the discover fingerprint | `FedKey::export` |
//! | the marks: `live_view.v2.sqlite`, `live_sweep.v1.sqlite` (and their logs), `hot_demand.v1.json` | stamps | `FedKey::marks` |
//! | the broker book: `paper_venue_status.json`, `paper_account_status.json` | the document's values without its instants (`change_gate::values_digest`) | `FedKey::broker` |
//! | the lake's daily closes | the daily watcher's move count (`InstrumentReads::daily_moves`) | `FedKey::daily` |
//!
//! The models fed by the runner's rows and the marks (`FED_MODELS`: the runner's auto and account
//! models, the candidate lists, 시장 후보) and the calendar's runner lists are built on every tick
//! while either market is in session, as before. While both markets are `CLOSED` (the
//! deployment's calendars) one is built only when its `FedKey` moved, and at least every
//! [`FED_CLOCK_EVERY_US`] for the clocks it carries (ages, staleness verdicts): a quote or a broker
//! read that stopped is said stale at most that late — never hidden — and an observation that
//! moved only its instants is shown at most that late (older than it is, never newer). A runner
//! topic ([`RATE_LIMITED`]) is not built while its republish is held, since that build would be
//! discarded. The data board's junk census (a window over the day records) is computed again when
//! the runner's stores moved or [`JUNK_EVERY_US`] passed. A model kept is neither built, joined
//! nor published, and its `source.files` of the last build stand in the health model's rows. The
//! runner's liveness — `ui.safety.v1` and the data board's collector rows on every tick,
//! `ui.runtime_health.v1` whenever its republish is not held — is built from rows read on that
//! tick, so a runner or a store that stopped reads stopped as before. [`GateStats`] counts every
//! decision, and the thread writes one `IMPORTER_GATE` line a minute to the serve log with those
//! counts and the ticks' times.

use std::collections::BTreeMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, RwLock};
use std::thread;
use std::time::{Duration, SystemTime};

use serde_json::Value;

use super::account_toss::{self, TossReader};
use super::atlas::{self, Atlas, AtlasIndex};
use super::blocking::Parts;
use super::briefing::{self, NameIndex, View};
use super::change_gate::{Commits, Profile, Stamp, WalWatch, stamp, values_digest};
use super::discover::{self, DiscoverFiles};
use super::envelope::{Effort, Published, SourceFile, canonical_json, content_id_of, stable_key};
use super::hub::Hub;
use super::macro_panel;
use super::market_context::{self, LakeFeatures};
use super::market_direction;
use super::models::{self, Context, HealthFacts, ModelOutput, OnsetMemory};
use super::read_cache::{RUNTIME_KEYS, ReadCache, RuntimeAnswers};
use super::runtime::{self, Reread, RuntimeConfig, RuntimeRead};
use super::semantic::{SemanticOverlay, SemanticReader};
use super::session_briefs::{self, SessionBriefs};
use super::system_ext::{self, SystemReader};
use crate::legacy_import::reports::{Catalog, ReportEntry};
use crate::legacy_import::rules::OsProcessQuery;
use crate::legacy_import::universe::UniverseItem;
use crate::legacy_import::{FileMeta, Importer, Outcome, SourceId, system_time_us};

pub mod census;
pub mod saved;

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

/// Whether the importer thread is running, when it last finished a tick, and when the tick now
/// running began.
#[derive(Debug, Default)]
pub struct ImporterStatus {
    running: AtomicBool,
    last_tick_us: AtomicI64,
    /// When the latest tick began, µs (0 before the first): later than `last_tick_us` while
    /// that tick runs.
    tick_started_us: AtomicI64,
    /// How long the last completed tick took, µs (0 before the first).
    last_tick_took_us: AtomicI64,
}

impl ImporterStatus {
    /// `(thread running, last completed tick in µs — 0 before the first)`.
    pub fn read(&self) -> (bool, i64) {
        (
            self.running.load(Ordering::Acquire),
            self.last_tick_us.load(Ordering::Acquire),
        )
    }

    /// The tick a reader sees: `(last completed, began of the latest, last one's duration)`, µs.
    fn ticks(&self) -> TickClock {
        TickClock {
            completed_us: self.last_tick_us.load(Ordering::Acquire),
            started_us: self.tick_started_us.load(Ordering::Acquire),
            took_us: self.last_tick_took_us.load(Ordering::Acquire),
        }
    }

    fn started(&self, at_us: i64) {
        self.tick_started_us.store(at_us, Ordering::Release);
    }

    /// A tick that panicked is no tick running: a crash loop restamps a start every interval
    /// and never completes, so without this it would read alive for good.
    fn aborted(&self) {
        self.tick_started_us
            .store(self.last_tick_us.load(Ordering::Acquire), Ordering::Release);
    }

    fn ticked(&self, at_us: i64) {
        let started = self.tick_started_us.load(Ordering::Acquire);
        if started > 0 && at_us >= started {
            self.last_tick_took_us
                .store(at_us - started, Ordering::Release);
        }
        self.last_tick_us.store(at_us, Ordering::Release);
    }
}

/// The importer's tick instants as [`ImporterStatus`] last stamped them, µs (0 = never).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TickClock {
    /// When the last tick completed (the wall clock at its end).
    pub completed_us: i64,
    /// When the latest tick began — after `completed_us` while it runs.
    pub started_us: i64,
    /// How long the last completed tick took.
    pub took_us: i64,
}

/// Whether a running importer is alive at `now_us` (`importer.alive`): a tick completed within
/// `window_us`, or a tick is running now that began within its own budget — `window_us`, or twice
/// the last completed tick's measured duration when that is longer. A tick that takes 40 s
/// (2026-10-26: the runner read models at 12–38 s each) is the importer working, not dead — the
/// completed-tick window alone read it dead for most of every such tick; a tick still running at
/// twice what the last one took is stuck and reads dead.
pub fn importer_alive(clock: TickClock, window_us: i64, now_us: i64) -> bool {
    let completed = clock.completed_us > 0 && now_us - clock.completed_us <= window_us;
    let running = clock.started_us > 0 && clock.started_us > clock.completed_us;
    let budget_us = window_us.max(clock.took_us.saturating_mul(2));
    completed || (running && now_us - clock.started_us <= budget_us)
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
    /// When the snapshot a start restored was published by an earlier process (µs; 0 = none
    /// restored — [`saved`]): served, marked, until the first tick publishes.
    saved_at_us: AtomicI64,
}

/// A model republished within this long of its previous snapshot is live
/// ([`Effort::Live`]).
pub const LIVE_WINDOW_US: i64 = 60_000_000;
/// The runner topics ([`RATE_LIMITED`]) are republished at most this often: a change within it
/// waits for the next tick past it (never dropped — the key still differs then). 2026-10-22: the
/// desk republished `runtime_auto_us` (1 MB), `runtime_auto_kr` (0.55 MB), the accounts and the
/// system on every pass (~2.7 s) — their marks and ages move every tick — and every open desk
/// re-downloaded and re-parsed them each time ("응답 없음").
pub const RUNTIME_REPUBLISH_MIN_US: i64 = 5_000_000;
/// Whether a changed `model` last published at `last_us` waits ([`RUNTIME_REPUBLISH_MIN_US`]).
fn republish_held(model: Model, last_us: i64, now_us: i64) -> bool {
    RATE_LIMITED.contains(&model)
        && last_us > 0
        && now_us.saturating_sub(last_us) < RUNTIME_REPUBLISH_MIN_US
}

/// Whether a gated model is built this tick, past the first tick ([`Materializer::gated_due`]):
/// `last` = its last build's key and instant (`None` = never built), `published_at_us` = its last
/// publish. A runner topic whose republish is held is not built (the build would be discarded);
/// otherwise a model is built unless both markets are closed (`quiet`), it is fed by the runner
/// ([`FED_MODELS`]), its key did not move and its clock ([`FED_CLOCK_EVERY_US`]) is not due.
fn gate_due(
    model: Model,
    last: Option<(&FedKey, i64)>,
    key: &FedKey,
    quiet: bool,
    published_at_us: i64,
    now_us: i64,
) -> bool {
    let Some((last_key, built_at)) = last else {
        return true;
    };
    if republish_held(model, published_at_us, now_us) {
        return false;
    }
    if !quiet || !FED_MODELS.contains(&model) {
        return true;
    }
    last_key != key || !(0..FED_CLOCK_EVERY_US).contains(&now_us.saturating_sub(built_at))
}

/// The topics [`RUNTIME_REPUBLISH_MIN_US`] holds.
const RATE_LIMITED: [Model; 5] = [
    Model::RuntimeAutoKr,
    Model::RuntimeAutoUs,
    Model::RuntimeAccountKr,
    Model::RuntimeAccountUs,
    Model::RuntimeSystem,
];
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
/// [`STEADY_EVERY_US`] (their clock rules — a stale export, a KST date —,
/// the screener's unpolled files and its 꿀종목 rows' runner status are then
/// at most that late).
const STEADY_MODELS: [Model; 3] = [Model::Calendar, Model::EventRadar, Model::Screener];
/// The longest a steady model goes without a rebuild.
pub const STEADY_EVERY_US: i64 = 10_000_000;

/// The longest the tick keeps the runner's rows without reading its stores whole (module doc
/// "# Change gate"): the read's own windows (the timeline's three days of closed candidates, the
/// session's realized set) move with the clock.
pub const RUNTIME_KEEP_MAX_US: i64 = 300_000_000;
/// While both markets are closed, the longest a model fed by the runner's rows and the marks
/// ([`FED_MODELS`]) goes unbuilt when none of its markers moved: the ages and staleness verdicts
/// it carries are clocks.
pub const FED_CLOCK_EVERY_US: i64 = 30_000_000;
/// The longest the data board's junk census stands while the runner's stores did not move (its
/// window moves with the clock).
pub const JUNK_EVERY_US: i64 = 60_000_000;
/// The models built over the runner's rows and the marks, gated by [`FedKey`] while both markets
/// are closed (module doc "# Change gate").
const FED_MODELS: [Model; 8] = [
    Model::RuntimeAutoKr,
    Model::RuntimeAutoUs,
    Model::RuntimeAccountKr,
    Model::RuntimeAccountUs,
    Model::CandidatesTop5,
    Model::CandidatesFull,
    Model::DiscoverKr,
    Model::DiscoverUs,
];

/// What the change gate decided, counted since the importer started (module doc "# Change
/// gate"). Observation only.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GateStats {
    /// Ticks run.
    pub ticks: u64,
    /// Runner reads that kept every deployment's facts (the restated rows — and `alerts` when they
    /// moved — and the health documents read again).
    pub runtime_kept: u64,
    /// Runner reads that read a store again (whole or `execution.sqlite`), or restated an open
    /// order's reading that moved (`order readings`).
    pub runtime_read: u64,
    /// Why a store was read again, by reason (`pages`, `alerts`, `schema`, `main file`,
    /// `log reset`, `confirm`, `inputs`, `max age`, `first read`, `restate failed`, …).
    pub runtime_why: BTreeMap<&'static str, u64>,
    /// How many times a store's watch learned its tables' pages (`change_gate::WalWatch::learn`).
    pub learned: u64,
    /// The pages those learns walked (`change_gate::WalWatch::learned_pages`).
    pub learned_pages: u64,
    /// Builds of each gated model (the fed models and the runner topics), by topic.
    pub built: BTreeMap<&'static str, u64>,
    /// Ticks that kept each gated model unbuilt, by topic.
    pub kept: BTreeMap<&'static str, u64>,
    /// The calendar's runner lists: computed, kept.
    pub lists: (u64, u64),
    /// The data board's junk census: computed, kept.
    pub junk: (u64, u64),
}

impl GateStats {
    fn count(map: &mut BTreeMap<&'static str, u64>, key: &'static str) {
        *map.entry(key).or_default() += 1;
    }

    /// The counts since `before` (for the minute's log line).
    fn since(&self, before: &GateStats) -> Value {
        let delta = |now: &BTreeMap<&'static str, u64>, then: &BTreeMap<&'static str, u64>| {
            now.iter()
                .filter_map(|(key, n)| {
                    let moved = n - then.get(key).copied().unwrap_or(0);
                    (moved > 0).then(|| ((*key).to_string(), Value::from(moved)))
                })
                .collect::<serde_json::Map<String, Value>>()
        };
        serde_json::json!({
            "ticks": self.ticks - before.ticks,
            "runtime": {
                "kept": self.runtime_kept - before.runtime_kept,
                "read": self.runtime_read - before.runtime_read,
                "why": delta(&self.runtime_why, &before.runtime_why),
                "learned": self.learned - before.learned,
                "learned_pages": self.learned_pages - before.learned_pages,
            },
            "built": delta(&self.built, &before.built),
            "kept": delta(&self.kept, &before.kept),
            "lists": {"computed": self.lists.0 - before.lists.0, "kept": self.lists.1 - before.lists.1},
            "junk": {"computed": self.junk.0 - before.junk.0, "kept": self.junk.1 - before.junk.1},
        })
    }
}

/// One state directory's stores as the runner gate watches them.
#[derive(Debug)]
struct StoreWatch {
    state_dir: PathBuf,
    runtime: WalWatch,
    execution: WalWatch,
}

/// The runner read's change gate (module doc "# Change gate"): which stores of which deployment
/// a tick reads again, over the last read it keeps.
#[derive(Debug, Default)]
struct RuntimeGate {
    stores: Vec<StoreWatch>,
    /// The read's other inputs at the last read: the shadow configs' and each directory's opening
    /// ledger's stamps, each market's session date.
    inputs: (Vec<Option<Stamp>>, Vec<String>),
    /// The last read (taken by a tick, kept again at its end).
    read: Option<RuntimeRead>,
    /// When every deployment was last read whole, µs.
    whole_at_us: i64,
    /// Per deployment, what its last look saw move — read again on the next tick too.
    confirm: Vec<Reread>,
    /// Moves on every read that read a store again (the fed models' `FedKey::runtime`).
    generation: u64,
}

impl RuntimeGate {
    /// The read's inputs other than the stores (struct doc).
    fn inputs(config: &RuntimeConfig, now_ns: i64) -> (Vec<Option<Stamp>>, Vec<String>) {
        let mut stamps: Vec<Option<Stamp>> = config
            .shadow_configs
            .iter()
            .map(|path| stamp(path))
            .collect();
        stamps.extend(
            config
                .state_dirs
                .iter()
                .map(|dir| stamp(&dir.join(crate::shadow_config::PAPER_ACCOUNT_OPENINGS_FILE))),
        );
        let sessions = runtime::MARKETS
            .iter()
            .map(|market| {
                format!(
                    "{:?}",
                    runtime::account_pnl::session_today(config, market, now_ns)
                )
            })
            .collect();
        (stamps, sessions)
    }

    /// The runner read of this tick: what the stores' logs say moved is read again, the rest of
    /// the last read stands (module doc "# Change gate").
    fn poll(&mut self, config: &RuntimeConfig, now_us: i64, stats: &mut GateStats) -> RuntimeRead {
        let execution_db =
            |dir: &Path| crate::deploy::execd_state_dir(dir).join(runtime::read::EXECUTION_DB);
        let same_stores = self.stores.len() == config.state_dirs.len()
            && self
                .stores
                .iter()
                .zip(&config.state_dirs)
                .all(|(store, dir)| {
                    store.state_dir == *dir && store.execution.db() == execution_db(dir)
                });
        if !same_stores {
            self.stores = config
                .state_dirs
                .iter()
                .map(|dir| StoreWatch {
                    state_dir: dir.clone(),
                    runtime: WalWatch::new(&dir.join(runtime::read::RUNTIME_DB), Profile::Runtime),
                    execution: WalWatch::new(&execution_db(dir), Profile::Execution),
                })
                .collect();
            self.read = None;
            self.confirm.clear();
        }
        // Looked at before anything is read: a commit during the read is seen on the next look.
        // A look learns its store's tables when it has to (`change_gate` "# Tables").
        let learns = |stores: &[StoreWatch]| -> u64 {
            stores
                .iter()
                .map(|store| store.runtime.learns() + store.execution.learns())
                .sum()
        };
        let learned_pages = |stores: &[StoreWatch]| -> u64 {
            stores
                .iter()
                .map(|store| store.runtime.learned_pages() + store.execution.learned_pages())
                .sum()
        };
        let learned_before = learns(&self.stores);
        let pages_before = learned_pages(&self.stores);
        let looks: Vec<(Commits, Commits)> = self
            .stores
            .iter_mut()
            .map(|store| (store.runtime.look(), store.execution.look()))
            .collect();
        stats.learned += learns(&self.stores).saturating_sub(learned_before);
        stats.learned_pages += learned_pages(&self.stores).saturating_sub(pages_before);
        let inputs = Self::inputs(config, now_us.saturating_mul(1_000));
        let forced: Option<&'static str> = if self.read.is_none() {
            Some("first read")
        } else if inputs != self.inputs {
            Some("inputs")
        } else if now_us < self.whole_at_us
            || now_us.saturating_sub(self.whole_at_us) >= RUNTIME_KEEP_MAX_US
        {
            Some("max age")
        } else {
            None
        };
        let seen = |(on_runtime, on_execution): &(Commits, Commits)| {
            if on_runtime.moved() {
                Reread::Whole
            } else if on_execution.moved() {
                Reread::Execution
            } else if *on_runtime == Commits::Alerts {
                Reread::Alerts
            } else {
                Reread::Liveness
            }
        };
        let plan: Vec<Reread> = looks
            .iter()
            .enumerate()
            .map(|(index, look)| {
                if forced.is_some() {
                    return Reread::Whole;
                }
                let confirm = self.confirm.get(index).copied().unwrap_or(Reread::Liveness);
                seen(look).max(confirm)
            })
            .collect();
        for (index, look) in looks.iter().enumerate() {
            for commits in [look.0, look.1] {
                match commits {
                    Commits::Moved(why) => GateStats::count(&mut stats.runtime_why, why),
                    Commits::Alerts => GateStats::count(&mut stats.runtime_why, "alerts"),
                    Commits::Nothing | Commits::Liveness => {}
                }
            }
            if forced.is_none()
                && seen(look) == Reread::Liveness
                && self
                    .confirm
                    .get(index)
                    .is_some_and(|c| *c != Reread::Liveness)
            {
                GateStats::count(&mut stats.runtime_why, "confirm");
            }
        }
        if let Some(why) = forced {
            GateStats::count(&mut stats.runtime_why, why);
        }
        self.confirm = looks.iter().map(seen).collect();
        // The open orders' readings a restatement reads again (`read::restate_order_readings`):
        // the fed models carry them, so one that moved moves the generation.
        let readings = |read: Option<&RuntimeRead>| {
            read.map(|read| {
                read.deployments
                    .iter()
                    .map(|deployment| {
                        deployment
                            .facts
                            .as_ref()
                            .map(|facts| facts.order_readings.clone())
                    })
                    .collect::<Vec<_>>()
            })
        };
        let readings_before = readings(self.read.as_ref());
        let (read, done) = RuntimeRead::poll_reusing(config, now_us, self.read.take(), &plan);
        // A restatement that could not be made was read as an `execution.sqlite` move: counted
        // as a read, and named.
        for (planned, made) in plan.iter().zip(&done) {
            if planned != made {
                GateStats::count(&mut stats.runtime_why, "restate failed");
            }
        }
        let plan = done;
        // A restatement keeps the facts (`alerts` feed only `ui.runtime_health.v1`, built every
        // tick); an open order's reading that moved is a change of the fed models' rows.
        let restated = plan
            .iter()
            .all(|reread| matches!(reread, Reread::Liveness | Reread::Alerts));
        if restated && readings(Some(&read)) != readings_before {
            GateStats::count(&mut stats.runtime_why, "order readings");
            stats.runtime_read += 1;
            self.generation += 1;
        } else if restated {
            stats.runtime_kept += 1;
        } else {
            stats.runtime_read += 1;
            self.generation += 1;
        }
        if plan.iter().all(|reread| *reread == Reread::Whole) {
            self.whole_at_us = now_us;
        }
        self.inputs = inputs;
        read
    }

    /// Keeps `read` as the last read (the tick's end).
    fn keep(&mut self, read: RuntimeRead) {
        self.read = Some(read);
    }
}

/// What a model fed by the runner's rows and the marks was built over (module doc "# Change
/// gate"): equal keys and a clock not due keep the model while both markets are closed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct FedKey {
    /// The runner gate's generation (moves when a store was read again).
    runtime: u64,
    /// Moves when the export, a master, a semantic overlay or a §17 file moved.
    export: u64,
    /// The name index (a new index is a new allocation).
    names: usize,
    /// The marks' files: each state directory's live view and map sweep stores (and their logs)
    /// and the hot demand document.
    marks: Vec<Option<Stamp>>,
    /// The broker book: each directory's `paper_venue_status.json` and `paper_account_status.json`
    /// without their instants.
    broker: Vec<Option<u64>>,
    /// The lake's daily closes (the daily watcher's move count).
    daily: u64,
    /// The display-only USD/KRW the account model's combined view reads (from the strip).
    fx: u64,
}

impl FedKey {
    /// The files' markers of `config`'s state directories.
    fn files(config: &RuntimeConfig) -> (Vec<Option<Stamp>>, Vec<Option<u64>>) {
        use stock_stream::hot_demand::HOT_DEMAND_FILE;
        use stock_stream::live::store::LIVE_STORE_FILE;
        use stock_stream::live::sweep::SWEEP_STORE_FILE;
        let mut marks = Vec::new();
        let mut broker = Vec::new();
        for dir in &config.state_dirs {
            for name in [LIVE_STORE_FILE, SWEEP_STORE_FILE] {
                marks.push(stamp(&dir.join(name)));
                marks.push(stamp(&dir.join(format!("{name}-wal"))));
            }
            marks.push(stamp(&dir.join(HOT_DEMAND_FILE)));
            broker.push(values_digest(
                &crate::deploy::execd_state_dir(dir).join(crate::shadow_config::PAPER_STATUS_FILE),
            ));
            broker.push(values_digest(
                &dir.join(crate::shadow_config::PAPER_ACCOUNT_STATUS_FILE),
            ));
        }
        (marks, broker)
    }
}

/// A digest of a JSON value's text (the key's `fx`).
fn text_digest(value: &Value) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut state = std::collections::hash_map::DefaultHasher::new();
    value.to_string().hash(&mut state);
    state.finish()
}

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
    /// `ui.atlas_intraday.v1`, KR (the map's intraday change, memo 2026-10-12).
    AtlasIntradayKr,
    /// `ui.atlas_intraday.v1`, US.
    AtlasIntradayUs,
    /// `ui.macro_panel.v1` — rates, the dollar, volatility, crude, sector ETFs, KR industry
    /// indexes (DESK-1018 C5).
    MacroPanel,
    /// `ui.market_direction.v1` — the briefing's market direction verdict with its evidence and
    /// the K200 option volatility read (정민님 2026-10-27).
    MarketDirection,
}

impl Model {
    const ALL: [Model; 34] = [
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
        Model::AtlasIntradayKr,
        Model::AtlasIntradayUs,
        Model::MacroPanel,
        Model::MarketDirection,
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
            Model::AtlasIntradayKr => ("atlas_intraday_kr", atlas::intraday::ATLAS_INTRADAY),
            Model::AtlasIntradayUs => ("atlas_intraday_us", atlas::intraday::ATLAS_INTRADAY),
            Model::MacroPanel => ("macro_panel", macro_panel::MACRO_PANEL),
            Model::MarketDirection => ("market_direction", market_direction::MARKET_DIRECTION),
        }
    }

    /// Its invalidation topic.
    pub const fn topic(self) -> &'static str {
        self.identity().0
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
            // The runner's own candidates (the discover list also names the core screen file).
            Model::DiscoverKr
            | Model::DiscoverUs
            | Model::CandidatesTop5
            | Model::CandidatesFull => runtime::SOURCE_KIND,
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

    /// The atlas intraday model of `market` (memo 2026-10-12 §10).
    pub fn atlas_intraday(market: &str) -> Option<Model> {
        match market {
            "KR" => Some(Model::AtlasIntradayKr),
            "US" => Some(Model::AtlasIntradayUs),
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

/// A built body's key: the brief file's path, length and mtime.
pub type ReportKey = (PathBuf, FileMeta);

/// The built bodies, most recent first.
type ReportEntries = Vec<(ReportKey, Arc<Published>)>;

/// The last [`REPORT_CACHE`] session-report bodies built, most recent first,
/// keyed by [`ReportKey`]: a rewritten file is a new key. Only a body that was read and passed its checks is kept — a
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
pub fn build_report(entry: &ReportEntry, now_us: i64) -> Result<(Published, bool), String> {
    let (data, files) = briefing::report_body(entry)?;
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
    /// The rotation bodies built over the atlas index (§21.3).
    rotations: atlas::rotation::Cache,
    /// The semantic overlays of the last tick (plan/UI.md §24) — the
    /// instrument page joins them at request time.
    semantic: RwLock<Arc<SemanticOverlay>>,
    /// The first tick has stated what the instrument page's request-time reads join from it —
    /// the names and the semantic overlay ([`Store::pages_ready`]).
    pages_ready: AtomicBool,
    /// When a request last reached the server (µs, [`Store::touch`]).
    last_request_us: AtomicI64,
    /// Wakes the importer out of its wait: a request after a quiet spell, stop.
    wake: (Mutex<bool>, Condvar),
    /// The runner read models kept between requests (FIX-1021 B1, [`super::read_cache`]).
    runtime_answers: Arc<RuntimeAnswers>,
    /// The calendar rows' release readings of the last calendar build (FIX-1021 B8): the list
    /// leaves them to `GET /api/v1/calendar/reading`.
    calendar_readings: RwLock<Arc<super::calendar_lists::Readings>>,
    /// The 꿀종목 rows of the last screener builds (2026-10-26; the last three since 11-03 —
    /// [`super::discover::KeptScreener`]): the published model leaves them to
    /// `GET /api/v1/screener/rows` ([`super::discover::take_rows`]).
    screener_rows: RwLock<Arc<super::discover::KeptScreener>>,
    /// Today's list moves of each market's last `ui.lists.v1` computation (2026-10-27): the
    /// answer leaves them to `GET /api/v1/lists/moves` ([`super::runtime::lists::take_moves`]).
    lists_moves: Mutex<BTreeMap<String, Arc<super::runtime::lists::KeptMoves>>>,
    /// What the command surface reads of each state directory, as the last tick read it
    /// (FIX-1025 E17, [`super::command::TickNow`]).
    command_now: RwLock<Arc<Vec<super::command::TickNow>>>,
}

fn read<T>(slot: &RwLock<Arc<T>>) -> Arc<T> {
    Arc::clone(&slot.read().unwrap_or_else(PoisonError::into_inner))
}

fn write<T>(slot: &RwLock<Arc<T>>, value: T) {
    *slot.write().unwrap_or_else(PoisonError::into_inner) = Arc::new(value);
}

impl Store {
    /// The repository root (`data/` below it) — a reader that opens a file on request (the order
    /// preview's broker view store).
    pub fn repo_root(&self) -> &std::path::Path {
        self.instrument.root()
    }

    fn new(poll: Duration, runtime: RuntimeConfig, root: &Path) -> Store {
        Store {
            models: Model::ALL
                .into_iter()
                .map(|model| {
                    let (_, schema) = model.identity();
                    // Replaced by the first tick, which publishes each model as it is built;
                    // until then a route reading it answers `IMPORTER_FIRST_TICK`
                    // (`server::first_tick_gate`).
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
                        saved_at_us: AtomicI64::new(0),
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
            bodies: ReportCache::default(),
            status: ImporterStatus::default(),
            poll,
            names: RwLock::new(Arc::new(NameIndex::default())),
            instrument: super::analysis::InstrumentReads::new(root)
                .with_live_state(runtime.state_dirs.first().cloned()),
            runtime,
            atlas: RwLock::new(Atlas::new(Path::new("")).index()),
            rotations: atlas::rotation::Cache::default(),
            semantic: RwLock::new(Arc::new(SemanticOverlay::default())),
            pages_ready: AtomicBool::new(false),
            last_request_us: AtomicI64::new(0),
            wake: (Mutex::new(false), Condvar::new()),
            runtime_answers: Arc::new(ReadCache::new(RUNTIME_KEYS)),
            calendar_readings: RwLock::new(Arc::new(super::calendar_lists::Readings::new())),
            screener_rows: RwLock::new(Arc::new(super::discover::KeptScreener::default())),
            lists_moves: Mutex::new(BTreeMap::new()),
            command_now: RwLock::new(Arc::new(Vec::new())),
        }
    }

    /// What the command surface reads of each state directory, as the last tick read it.
    pub fn command_now(&self) -> Arc<Vec<super::command::TickNow>> {
        read(&self.command_now)
    }

    /// One calendar row's release reading, comparison with the previous value and indicator
    /// history as the last calendar build read them (`None` = the build held no entry for that id).
    pub fn calendar_reading(&self, id: &str) -> Option<Value> {
        read(&self.calendar_readings).get(id)
    }

    /// The 꿀종목 rows of the screener build `wanted` names while it is kept, else of the last
    /// build ([`super::discover::KeptScreener::pick`]).
    pub fn screener_rows(&self, wanted: Option<&str>) -> Arc<super::discover::ScreenerRows> {
        read(&self.screener_rows).pick(wanted)
    }

    /// Today's list moves of `market`'s last `ui.lists.v1` computation
    /// ([`super::runtime::lists::KeptMoves`]; `None` before the first).
    pub fn lists_moves(&self, market: &str) -> Option<Arc<super::runtime::lists::KeptMoves>> {
        self.lists_moves
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(market)
            .cloned()
    }

    /// Keeps `moves` as `market`'s latest list moves.
    pub fn keep_lists_moves(&self, market: &str, moves: super::runtime::lists::KeptMoves) {
        self.lists_moves
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(market.to_owned(), Arc::new(moves));
    }

    /// The runner read models kept between requests ([`super::read_cache`]).
    pub fn runtime_answers(&self) -> &Arc<RuntimeAnswers> {
        &self.runtime_answers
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

    /// The rotation bodies kept built over the atlas index (§21.3).
    pub fn rotations(&self) -> &atlas::rotation::Cache {
        &self.rotations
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

    /// Whether `model` has been published (its slot holds a built snapshot, not the placeholder
    /// the store starts with): the first tick publishes each model as soon as it is built, and a
    /// route reading only published models answers once they are (`server::first_tick_gate`).
    pub fn published(&self, model: Model) -> bool {
        self.slot(model).published_at_us.load(Ordering::Acquire) > 0
    }

    /// When the snapshot `model`'s slot holds was published by an earlier process (µs) — `None`
    /// once this process published it, or when none was restored ([`saved`]).
    pub fn saved_at(&self, model: Model) -> Option<i64> {
        let slot = self.slot(model);
        let at = slot.saved_at_us.load(Ordering::Acquire);
        (at > 0 && slot.published_at_us.load(Ordering::Acquire) == 0).then_some(at)
    }

    /// Puts each of `saved` in its model's slot, unless the model was published already.
    fn restore(&self, saved: Vec<saved::Saved>) -> usize {
        let mut restored = 0;
        for one in saved {
            let slot = self.slot(one.model);
            if slot.published_at_us.load(Ordering::Acquire) > 0 {
                continue;
            }
            *slot
                .published
                .write()
                .unwrap_or_else(PoisonError::into_inner) = one.published;
            slot.saved_at_us
                .store(one.published_at_us, Ordering::Release);
            restored += 1;
        }
        restored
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

    fn report_key(entry: &ReportEntry) -> ReportKey {
        (entry.path.clone(), entry.meta)
    }

    /// The kept body of `entry`, when there is one.
    pub fn cached_report(&self, entry: &ReportEntry) -> Option<Arc<Published>> {
        self.bodies.get(&Self::report_key(entry))
    }

    /// The body of `entry`: kept, or built now (and kept when it passed).
    /// `Err` is a read that failed — contention, a vanished file — not kept.
    pub fn report(&self, entry: &ReportEntry) -> Result<Arc<Published>, String> {
        let key = Self::report_key(entry);
        if let Some(kept) = self.bodies.get(&key) {
            return Ok(kept);
        }
        let (published, keep) = build_report(entry, now_us())?;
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
    /// ends a quiet spell asks before the importer it just woke has ticked —
    /// or is in a tick that is not stuck ([`importer_alive`]).
    pub fn importer_status(&self, now_us: i64) -> (bool, Option<i64>) {
        let (running, last_tick_us) = self.status.read();
        let window_us =
            i64::try_from((self.poll.max(IDLE_POLL) * 3).as_micros()).unwrap_or(i64::MAX);
        let last = (last_tick_us > 0).then_some(last_tick_us);
        let alive = running && importer_alive(self.status.ticks(), window_us, now_us);
        (alive, last)
    }

    /// While no tick has completed (nothing published yet): how long the first one has run, µs
    /// (0 = not begun). `None` once the first tick landed.
    pub fn first_tick_running_us(&self, now_us: i64) -> Option<i64> {
        let ticks = self.status.ticks();
        (ticks.completed_us <= 0).then(|| {
            if ticks.started_us > 0 {
                now_us.saturating_sub(ticks.started_us).max(0)
            } else {
                0
            }
        })
    }

    /// Whether the instrument page's request-time reads have what they join from a tick: the
    /// names and the semantic overlay, stated early in the first tick (2026-10-29: the page waited
    /// 517 s on a first tick whose export models and atlas it never reads; the names landed at
    /// 8 s and the overlay at ~40 s). The atlas the head's related block reads states its own
    /// blank reason until the tick builds it ("임포터가 아직 한 번도 틱을 마치지 못함").
    pub fn pages_ready(&self) -> bool {
        self.pages_ready.load(Ordering::Acquire)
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

/// Unix seconds of the last importer tick traced by part ([`Materializer::tick`]).
static TICK_TRACED_S: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);

/// A [`Parts`] for this tick when none was traced in the last minute (2026-10-28: a tick took
/// 2-10 s at a 1 s poll — the importer ran back to back; one traced tick a minute names where its
/// time goes without a line a tick). Observation only.
fn tick_parts() -> Option<Parts> {
    use std::sync::atomic::Ordering;
    let now_s = self::now_us() / 1_000_000;
    let last = TICK_TRACED_S.load(Ordering::Relaxed);
    (now_s.saturating_sub(last) >= 60
        && TICK_TRACED_S
            .compare_exchange(last, now_s, Ordering::Relaxed, Ordering::Relaxed)
            .is_ok())
    .then(|| Parts::new("importer.tick", String::new()))
}

/// Ends `part` of a traced tick. In the first tick the heap after the part is said too, and kept
/// in the tick's `SLOW_PARTS` note `heap_mb_after` (DESK-1101-RUN P3-3: the desk's 5.2 GB heap is
/// held within minutes of a start, most of it by caches no census line names — the first tick
/// fills them part by part).
fn mark(parts: &mut Option<Parts>, part: &'static str) {
    if let Some(parts) = parts {
        parts.mark(part);
    }
    let primed_at = PRIME_STARTED_US.load(std::sync::atomic::Ordering::Relaxed);
    if primed_at > 0 {
        let heap_mb = crate::open_census::heap_live_bytes() / 1_000_000;
        eprintln!(
            "stock-surface: first tick — {part} done at {} ms · heap {heap_mb} MB",
            self::now_us().saturating_sub(primed_at) / 1_000
        );
        let mut after = FIRST_TICK_HEAP
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        after.push((part, heap_mb));
        if let Some(parts) = parts {
            parts.note(
                "heap_mb_after",
                Value::Object(
                    after
                        .iter()
                        .map(|(part, mb)| ((*part).to_string(), serde_json::json!(mb)))
                        .collect(),
                ),
            );
        }
    }
}

/// The heap after each part of the first tick, MB ([`mark`]).
static FIRST_TICK_HEAP: Mutex<Vec<(&'static str, usize)>> = Mutex::new(Vec::new());

/// When the first tick ([`Materializer::prime`]) began, µs; 0 outside it. While it runs every
/// part it finishes is said on stderr at once (2026-10-28: a first tick that never landed left no
/// line to say where it stood — the traced tick's line is written when the tick ends).
static PRIME_STARTED_US: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);

/// The importer's compressor thread: a snapshot published at [`Effort::Published`] is compressed
/// there, off the tick — the importer publishes the next model while it runs (2026-11-03: a
/// quality-10 brotli of a changed model of hundreds of KB took ~0.3 s of `publish` each, measured
/// 336 ms on the 659 KB dictionary). A request that asks before it is done is served its own
/// fast-quality variant and never waits for this one ([`Published::encoded_for_request`]); the
/// body and its id are the same either way. A snapshot replaced before its turn is skipped.
struct Compressor(Option<std::sync::mpsc::Sender<Arc<Published>>>);

impl Compressor {
    fn start() -> Compressor {
        let (queue, queued) = std::sync::mpsc::channel::<Arc<Published>>();
        let spawned = thread::Builder::new()
            .name("surface-compress".to_string())
            .spawn(move || {
                for published in queued {
                    // The slot holds a snapshot not yet replaced (and a request may); one held
                    // here alone was replaced before its turn.
                    if Arc::strong_count(&published) > 1 {
                        let _ = published.encoded();
                    }
                }
            });
        match spawned {
            Ok(_) => Compressor(Some(queue)),
            Err(error) => {
                eprintln!(
                    "stock-surface: compressor not started ({error}); published snapshots are compressed on the tick"
                );
                Compressor(None)
            }
        }
    }

    /// Compresses `published` off this thread when its effort is [`Effort::Published`] (here,
    /// when no compressor runs); a live snapshot is compressed on its first request, as before.
    fn hand(&self, published: &Arc<Published>) {
        if published.effort() != Effort::Published {
            return;
        }
        let queued = self
            .0
            .as_ref()
            .is_some_and(|queue| queue.send(Arc::clone(published)).is_ok());
        if !queued {
            let _ = published.encoded();
        }
    }
}

/// The importer thread's state.
pub struct Materializer {
    /// Compresses the published snapshots off the tick ([`Compressor`]).
    compressor: Compressor,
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
    /// The repository root (the §17 files the importer does not poll).
    root: PathBuf,
    /// The latest core screens, tag-edge reports and 꿀종목 runs (§17).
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
    /// The map sweep (memo 2026-10-12 §10): when the demand was last written,
    /// the store generation and session states the intraday models were last
    /// built over, when they were, and the tree the rotations were warmed for.
    sweep: SweepState,
    /// The macro panel's declared lane lists (DESK-1018 C5).
    macro_lists: macro_panel::Lists,
    /// The macro panel's KOSPI200 option chain reader (DESK-1018 §5.6, `options_chain.v1`).
    k200_options: super::options_chain::K200Options,
    /// The event radar's KR DART list reader (F25 BRIEF-BE, `dart_filings.v1`).
    kr_filings: super::brief_filings::KrFilings,
    /// The runner read's change gate (module doc "# Change gate").
    runtime_gate: RuntimeGate,
    /// Each gated model's last build ([`FED_MODELS`], [`RATE_LIMITED`]), by topic: the key it was
    /// built over, when, and its `source.files`.
    gated: BTreeMap<&'static str, (FedKey, i64, Vec<SourceFile>)>,
    /// `FedKey::export` and the §17 fingerprint it last moved on.
    export: (u64, String),
    /// The calendar's runner lists of the last computation: its key, when, the lists.
    lists: Option<(FedKey, i64, super::runtime::lists::Members)>,
    /// The data board's junk census of the last computation: the runner gate's generation, when,
    /// the block.
    junk: Option<(u64, i64, Value)>,
    /// What the gate decided ([`GateStats`]).
    stats: GateStats,
    /// The minute the next `IMPORTER_GATE` line covers: when it began (wall clock, µs), the counts
    /// then, each tick's milliseconds since.
    minute: (i64, GateStats, Vec<u32>),
    /// Saves each published snapshot for the next start ([`saved`]; `None` until
    /// [`Materializer::restore_saved`]).
    saver: Option<saved::Saver>,
}

/// What the materializer remembers of the map sweep between ticks.
#[derive(Debug, Default)]
struct SweepState {
    demand_written_us: Option<i64>,
    demand_tree: usize,
    generation: i64,
    sessions: (Option<String>, Option<String>),
    built_us: Option<i64>,
    warmed_tree: usize,
    /// The last snapshot read (the macro panel's today change reads it between sweeps).
    snapshot: Option<Arc<atlas::intraday::SweepSnapshot>>,
    /// The two models' statuses (KR, US) when they were last built ([`intraday_statuses`]).
    statuses: Option<[&'static str; 2]>,
    /// The atlas index they were last built over (held: its tree and graphs are compared by
    /// identity, and an index held cannot have its address reused).
    built_index: Option<Arc<atlas::AtlasIndex>>,
}

impl SweepState {
    /// Whether the intraday models are built at `now_us`: never built, the store's `generation`
    /// or a session moved, the atlas index is another than they were built over, a status turned
    /// over the kept snapshot ([`intraday_statuses`]), or the clock went back.
    fn intraday_due(
        &self,
        generation: i64,
        sessions: &(Option<String>, Option<String>),
        index: &atlas::AtlasIndex,
        now_us: i64,
    ) -> bool {
        let statuses = self
            .snapshot
            .as_deref()
            .map(|snap| intraday_statuses(snap, sessions, now_us.saturating_mul(1_000)));
        let same_index = self.built_index.as_ref().is_some_and(|built| {
            Arc::ptr_eq(&built.tree, &index.tree)
                && Arc::ptr_eq(&built.kr, &index.kr)
                && Arc::ptr_eq(&built.us, &index.us)
        });
        generation != self.generation
            || *sessions != self.sessions
            || !same_index
            || statuses != self.statuses
            || self.built_us.is_none_or(|at| now_us < at)
    }
}

/// How often the sweep demand is renewed (its lease is ten minutes).
const SWEEP_DEMAND_EVERY_US: i64 = stock_stream::live::sweep::SWEEP_DEMAND_RENEW_NS / 1_000;

/// The intraday models' statuses (KR, US) over `snap` at `now_ns` in `sessions` — all of the
/// clock the models read (`atlas::intraday::status`).
fn intraday_statuses(
    snap: &atlas::intraday::SweepSnapshot,
    sessions: &(Option<String>, Option<String>),
    now_ns: i64,
) -> [&'static str; 2] {
    [
        atlas::intraday::status(snap, "KR", sessions.0.as_deref(), now_ns).0,
        atlas::intraday::status(snap, "US", sessions.1.as_deref(), now_ns).0,
    ]
}

impl Materializer {
    /// The calendar's `WATCH` · `CANDIDATE` members (`calendar_lists`): the lists read's own
    /// placement of each market's open candidates, read for membership alone
    /// ([`super::runtime::lists::runner_members`] — the members
    /// [`super::runtime::lists::runner_lists`] states), venue symbols, or why the runner's records
    /// are not read.
    ///
    /// The lists' junk screen reads the runner's lake inputs of both markets: until they were read
    /// once ([`observed_tags::screen_loaded`]), that first read runs on its own thread and the
    /// lists say why they are not there — the tick does not wait for it (2026-11-03: the first
    /// tick's `calendar_lists` took 93 s of its 184 s on that read). `false` = an answer not to
    /// keep: the next tick asks again.
    ///
    /// [`observed_tags::screen_loaded`]: super::analysis::observed_tags::screen_loaded
    fn calendar_lists(&self, now_us: i64) -> (super::runtime::lists::Members, bool) {
        use super::analysis::observed_tags;
        use stock_domain::market::MarketId;
        let config = self.store.runtime_config();
        let reads = self.store.instrument();
        if config.configured() {
            let cold: Vec<MarketId> = [MarketId::Kr, MarketId::Us]
                .into_iter()
                .filter(|market| !observed_tags::screen_loaded(*market))
                .collect();
            if !cold.is_empty() {
                for market in &cold {
                    observed_tags::load_screen(reads.root(), *market);
                }
                let markets: Vec<&str> = cold.iter().map(|market| market.code()).collect();
                return (
                    Err(format!(
                        "워치·오늘 후보 목록 — 1차 거르개의 lake 입력({}) 첫 적재 중 · 적재되면 다음 틱에 채움",
                        markets.join("·")
                    )),
                    false,
                );
            }
        }
        let members = super::runtime::lists::runner_members(
            config,
            now_us.saturating_mul(1_000),
            Some(reads),
        );
        (members, true)
    }

    /// A materializer over the repository at `root`; the runner PID is asked
    /// of the OS through the read-only [`OsProcessQuery`]. Nothing is read
    /// until [`Materializer::tick`].
    pub fn new(root: &Path, hub: Arc<Hub>, facts: ProcessFacts) -> Materializer {
        Materializer {
            compressor: Compressor::start(),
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
            root: root.to_path_buf(),
            discover_files: DiscoverFiles::default(),
            toss: TossReader::new(root),
            system: SystemReader::new(root),
            session_briefs: SessionBriefs::new(root),
            refdata: super::refdata::RefFiles::new(root),
            semantic: SemanticReader::new(root),
            sweep: SweepState::default(),
            macro_lists: macro_panel::Lists::new(root),
            k200_options: super::options_chain::K200Options::new(root),
            kr_filings: super::brief_filings::KrFilings::new(root),
            runtime_gate: RuntimeGate::default(),
            gated: BTreeMap::new(),
            export: (0, String::new()),
            lists: None,
            junk: None,
            stats: GateStats::default(),
            minute: (0, GateStats::default(), Vec::new()),
            saver: None,
        }
    }

    /// The desk's start ([`saved`]): the snapshots last published of each model whose contract
    /// this executable has unchanged ([`saved::contract`] — the next install's too), put in their
    /// slots to be served (marked) until the first tick publishes each again, and the saving of
    /// every snapshot published from now on. Returns how many were restored and, when the file did
    /// not read, why.
    pub fn restore_saved(&mut self) -> (usize, Option<String>) {
        let path = saved::path(&self.root);
        let (found, why) = saved::load(&path);
        let restored = self.store.restore(found);
        self.saver = saved::Saver::start(path);
        (restored, why)
    }

    /// What the change gate decided since the start ([`GateStats`]).
    pub fn gate_stats(&self) -> &GateStats {
        &self.stats
    }

    /// Whether `model` is built this tick (module doc "# Change gate"): always on the first tick
    /// and before its first build; never while a runner topic's republish is held; while a market
    /// is in session (`quiet` false) or for a model not fed by the runner, always; else when its
    /// key moved or [`FED_CLOCK_EVERY_US`] passed.
    fn gated_due(&self, model: Model, key: &FedKey, quiet: bool, now_us: i64) -> bool {
        let last = self.gated.get(model.topic()).map(|(key, at, _)| (key, *at));
        let published_at = self
            .store
            .slot(model)
            .published_at_us
            .load(Ordering::Acquire);
        self.first || gate_due(model, last, key, quiet, published_at, now_us)
    }

    /// The stand-in of a gated model kept unbuilt: no data (it is not published), the last
    /// build's `source.files` (the health model's per-source rows read them).
    fn gated_kept(&self, model: Model) -> ModelOutput {
        ModelOutput {
            data: Value::Null,
            files: self
                .gated
                .get(model.topic())
                .map(|(_, _, files)| files.clone())
                .unwrap_or_default(),
            volatile: &[],
        }
    }

    /// The calendar's runner lists ([`Materializer::calendar_lists`]): while both markets are
    /// closed, the last computation's when its key did not move within [`FED_CLOCK_EVERY_US`].
    fn calendar_lists_gated(
        &mut self,
        key: &FedKey,
        quiet: bool,
        now_us: i64,
    ) -> super::runtime::lists::Members {
        if quiet
            && let Some((last, at, members)) = &self.lists
            && last == key
            && (0..FED_CLOCK_EVERY_US).contains(&now_us.saturating_sub(*at))
        {
            self.stats.lists.1 += 1;
            return members.clone();
        }
        let (members, keep) = self.calendar_lists(now_us);
        self.stats.lists.0 += 1;
        self.lists = keep.then(|| (key.clone(), now_us, members.clone()));
        members
    }

    /// The data board's junk census (`alert_feed::junk_health_block`, a window over the day
    /// records): the last computation's while the runner gate read no store and [`JUNK_EVERY_US`]
    /// did not pass.
    fn junk_census(&mut self, read: &RuntimeRead, now_us: i64) -> Value {
        let generation = self.runtime_gate.generation;
        if let Some((at_generation, at, block)) = &self.junk
            && *at_generation == generation
            && (0..JUNK_EVERY_US).contains(&now_us.saturating_sub(*at))
        {
            self.stats.junk.1 += 1;
            return block.clone();
        }
        let block = super::runtime::alert_feed::junk_health_block(
            &read.config,
            read.now_us.saturating_mul(1_000),
        );
        self.stats.junk.0 += 1;
        self.junk = Some((generation, now_us, block.clone()));
        block
    }

    /// One `IMPORTER_GATE` line a minute (wall clock): the ticks' milliseconds and what the gate
    /// decided over the minute. Observation only.
    fn log_minute(&mut self, took: Duration) {
        let now = self::now_us();
        let ms = u32::try_from(took.as_millis()).unwrap_or(u32::MAX);
        if self.minute.0 == 0 {
            self.minute = (now, self.stats.clone(), Vec::new());
        }
        self.minute.2.push(ms);
        let span_us = now.saturating_sub(self.minute.0);
        if span_us < 60_000_000 {
            return;
        }
        let mut sorted = std::mem::take(&mut self.minute.2);
        sorted.sort_unstable();
        let at = |q: usize| {
            sorted
                .get(sorted.len().saturating_sub(1) * q / 100)
                .copied()
        };
        super::blocking::write_log(serde_json::json!({
            "event": "IMPORTER_GATE",
            "window_s": span_us / 1_000_000,
            "tick_ms": {"n": sorted.len(), "p50": at(50), "p95": at(95), "max": sorted.last()},
            "gate": self.stats.since(&self.minute.1),
        }));
        self.minute = (now, self.stats.clone(), Vec::new());
    }

    /// The map sweep's part of a tick (memo 2026-10-12 §10): renews the sweep
    /// demand, rebuilds the intraday models when the store, the atlas index or
    /// a session moved or a status turned ([`intraday_statuses`]), and warms the
    /// default rotation bodies once per new tree, off this thread. `sessions` = each market's
    /// session state this tick ([`Materializer::session_states`]).
    fn sweep_tick(
        &mut self,
        now_us: i64,
        sessions: (Option<String>, Option<String>),
    ) -> Vec<(Model, ModelOutput)> {
        let index = self.atlas.index();
        let tree_id = Arc::as_ptr(&index.tree) as usize;
        let now_ns = now_us.saturating_mul(1_000);
        if self.sweep.warmed_tree != tree_id && !index.tree.fields.is_empty() {
            self.sweep.warmed_tree = tree_id;
            let store = Arc::clone(&self.store);
            let warm_index = Arc::clone(&index);
            // Off the importer thread: a cold rotation is ≈ 0.5 s a market (SB-20, c2), and the
            // request path is unchanged — a warmed body is a cache hit. Whether this removes the
            // first visit's cost depends on SB-20's cause (server compute vs the canvas).
            let spawned = std::thread::Builder::new()
                .name("atlas-rotation-warm".to_string())
                .spawn(move || super::server::warm_rotations(&store, &warm_index));
            if let Err(error) = spawned {
                eprintln!("stock-surface: rotation warmer not started: {error}");
            }
        }
        let Some(state_dir) = self.store.runtime_config().state_dirs.first().cloned() else {
            return Vec::new();
        };
        let demand_due = self.sweep.demand_tree != tree_id
            || self
                .sweep
                .demand_written_us
                .is_none_or(|at| now_us < at || now_us - at >= SWEEP_DEMAND_EVERY_US);
        if demand_due && !index.tree.fields.is_empty() {
            let demand = atlas::intraday::sweep_demand(&index, now_ns);
            match demand.write(&state_dir) {
                Ok(()) => {
                    self.sweep.demand_written_us = Some(now_us);
                    self.sweep.demand_tree = tree_id;
                }
                Err(error) => {
                    eprintln!(
                        "stock-surface: sweep demand not written ({error}); retried next tick"
                    );
                }
            }
        }
        let generation = atlas::intraday::generation(&state_dir);
        // What the models read of the clock is their status (LIVE turns STALE as the last stock
        // cycle ages past `STALE_CYCLES` cadences): they are built again when it turns, the store
        // or a session moves or the index they were built over changes — no longer every 30 s
        // regardless (DESK-1101-RUN P0-9 `sweep`: two whole reads and builds a minute through
        // the night for the same documents).
        if !self
            .sweep
            .intraday_due(generation, &sessions, &index, now_us)
        {
            return Vec::new();
        }
        // The market whose cycles have not moved keeps its rows (`read_snapshot_after`).
        let snapshot = Arc::new(atlas::intraday::read_snapshot_after(
            &state_dir,
            self.sweep.snapshot.as_deref(),
        ));
        self.sweep.generation = generation;
        self.sweep.built_us = Some(now_us);
        self.sweep.statuses = Some(intraday_statuses(&snapshot, &sessions, now_ns));
        self.sweep.built_index = Some(Arc::clone(&index));
        let out = vec![
            (
                Model::AtlasIntradayKr,
                atlas::intraday::model(&index, &snapshot, "KR", sessions.0.as_deref(), now_ns),
            ),
            (
                Model::AtlasIntradayUs,
                atlas::intraday::model(&index, &snapshot, "US", sessions.1.as_deref(), now_ns),
            ),
        ];
        self.sweep.sessions = sessions;
        self.sweep.snapshot = Some(snapshot);
        out
    }

    /// Each market's session state code at `now_ns` on the deployment's calendars (`KR`, `US`;
    /// `None` = the calendar cannot say — `NOT_READY`, never read as closed).
    fn session_states(&self, now_ns: i64) -> (Option<String>, Option<String>) {
        let (session_data, _) = super::market_session::read(self.store.runtime_config(), now_ns);
        let state_of = |market: &str| -> Option<String> {
            session_data["markets"]
                .as_array()?
                .iter()
                .find(|m| m["market"] == market)?["state"]
                .as_str()
                .map(str::to_string)
        };
        (state_of("KR"), state_of("US"))
    }

    /// The store requests read.
    pub fn store(&self) -> Arc<Store> {
        Arc::clone(&self.store)
    }

    /// Names the stack's logs the logs page tails ([`super::system_ext::StackLogs`], from
    /// `--stockctl-config`).
    pub fn set_stack_logs(&mut self, logs: super::system_ext::StackLogs) {
        self.system.set_stack_logs(logs);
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
        let last = slot.published_at_us.load(Ordering::Acquire);
        if republish_held(model, last, now_us) {
            return None;
        }
        let live = last > 0 && now_us.saturating_sub(last) < LIVE_WINDOW_US;
        let published = Arc::new(Published::build_unencoded(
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
        ));
        let id = published.snapshot_id.clone();
        *slot
            .published
            .write()
            .unwrap_or_else(PoisonError::into_inner) = Arc::clone(&published);
        // Stamped after the snapshot is in its slot: a reader that sees the stamp
        // ([`Store::published`]) reads the snapshot, never the placeholder. One writer: this
        // thread.
        slot.published_at_us.store(now_us, Ordering::Release);
        self.compressor.hand(&published);
        if let Some(saver) = &self.saver {
            saver.offer(saved::Saved {
                model,
                published: Arc::clone(&published),
                published_at_us: now_us,
            });
        }
        Some(id)
    }

    /// On the first tick ([`Materializer::prime`]): publishes `output` as `model` now and
    /// invalidates its topic at once, `said` keeping what was invalidated — a page waits for its
    /// own models, not for the slowest model of a cold tick (2026-10-29: every page but the stock
    /// page waited 207–517 s; the export models took 13–297 s of it and the atlas 104–163 s).
    /// Every model the first tick builds is published here, and its end publishes none again; any
    /// other tick publishes at its end, as before.
    fn publish_early(
        &self,
        early: bool,
        model: Model,
        output: &ModelOutput,
        now_us: i64,
        said: &mut Vec<(&'static str, String)>,
    ) {
        if !early {
            return;
        }
        if let Some(id) = self.publish(model, output, now_us) {
            self.hub.broadcast(model.topic(), &id);
            said.push((model.topic(), id));
        }
    }

    /// The joins of a built export model, before it is kept: the runner's facts on the safety
    /// model, the reference producers' sector-flow additions, the runner's own candidates (the
    /// Python scans are retired), the per-market session briefs on the briefing, and a fresh
    /// screener build's 꿀종목 rows, which leave the model for the paged route (named by their
    /// content, kept beside the two builds before; a kept build is `Null`).
    fn join(&self, model: Model, output: &mut ModelOutput, read: &RuntimeRead, now_us: i64) {
        match model {
            Model::Safety => super::safety::apply_runtime(output, read),
            Model::SectorFlow => self.refdata.augment_sector_flow(output),
            Model::CandidatesTop5 | Model::CandidatesFull => discover::apply_runner_candidates(
                output,
                read,
                &self.names,
                (model == Model::CandidatesTop5).then_some(briefing::TOP_CANDIDATES),
                Some(self.store.instrument()),
            ),
            Model::Briefing => session_briefs::apply(output, &self.session_briefs, now_us),
            Model::Screener if !output.data.is_null() => {
                let rows = super::discover::take_rows(&mut output.data);
                // `self::read`: the parameter `read` is the runtime read.
                let kept = self::read(&self.store.screener_rows).with(rows);
                write(&self.store.screener_rows, kept);
            }
            _ => {}
        }
    }

    /// One poll: re-import changed files, rebuild, publish, invalidate.
    ///
    /// Each model is marked as it is built (its topic, [`mark`]) and the atlas names its steps:
    /// the traced tick's line and the first tick's stderr say which model took the time. The first
    /// tick publishes each model as soon as it is built and joined
    /// ([`Materializer::publish_early`]).
    pub fn tick(&mut self, now_us: i64) -> TickReport {
        // The wall clock, as at the end ([`ImporterStatus::ticked`]): `now_us` may be a test's.
        self.store.status.started(self::now_us());
        let took = std::time::Instant::now();
        let mut parts = tick_parts();
        let early = self.first;
        // What the first tick invalidated as it published (already broadcast).
        let mut said: Vec<(&'static str, String)> = Vec::new();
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
        // The universe the search reads and the symbol dictionary, with the names they go with.
        let symbol_files = models::symbol_files(&self.importer);
        let dictionary = masters_changed.then(|| {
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
            dictionary
        });
        if let Some(dictionary) = &dictionary {
            self.publish_early(early, Model::Dictionary, dictionary, now_us, &mut said);
        }
        mark(&mut parts, "poll");
        self.lake.refresh(now_us);
        mark(&mut parts, "lake");
        // The core screens, tag edges and 꿀종목 runs the §17 models read.
        self.discover_files.refresh(&self.root);
        mark(&mut parts, "discover_files");
        // The runner adapter (plan/UI.md §16): read-only, every tick — what its stores' logs say
        // moved is read again, the rest of the last read stands (module doc "# Change gate");
        // with a deployment named, `runner` is the Rust runner's. The §17 models join the scan
        // export with it.
        // A traced tick notes where the runner read's time went, by step (`runtime_read_ms`).
        if parts.is_some() {
            runtime::collect_read_parts();
        }
        let runtime_read = self
            .runtime_gate
            .poll(&self.facts.runtime, now_us, &mut self.stats);
        if let Some(parts) = parts.as_mut() {
            let steps: serde_json::Map<String, Value> = runtime::take_read_parts()
                .into_iter()
                .map(|(step, took)| {
                    let ms = u64::try_from(took.as_millis()).unwrap_or(u64::MAX);
                    (step.to_string(), Value::from(ms))
                })
                .collect();
            parts.note("runtime_read_ms", Value::Object(steps));
        }
        mark(&mut parts, "runtime_read");
        // Both markets closed by the deployment's calendars (an unknown session is not closed):
        // the fed models wait for their markers (module doc "# Change gate").
        let sessions = self.session_states(now_us.saturating_mul(1_000));
        let quiet =
            sessions.0.as_deref() == Some("CLOSED") && sessions.1.as_deref() == Some("CLOSED");
        write(
            &self.store.command_now,
            super::command::TickNow::of(&runtime_read),
        );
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
        // The names (above) and the overlay are stated: the instrument page's request-time reads
        // may answer before the rest of a first tick lands (`server::first_tick_gate`).
        self.store.pages_ready.store(true, Ordering::Release);
        let semantic = self.semantic.overlay();
        let steady_age = now_us.saturating_sub(self.steady.0);
        let files_key = self.discover_files.fingerprint();
        let steady_due = self.first
            || changed.any()
            || masters_changed
            || semantic_changed
            || files_key != self.steady.1
            || !(0..STEADY_EVERY_US).contains(&steady_age);
        if self.first
            || changed.any()
            || masters_changed
            || semantic_changed
            || files_key != self.export.1
        {
            self.export.0 += 1;
            self.export.1.clone_from(&files_key);
        }
        // The system page's files are read first: the briefing's data-state line carries
        // the break verification counts the data model reads (one reader, one parse).
        self.system.poll(now_us);
        let break_counts = system_ext::break_verification_brief(&self.system);
        if steady_due {
            // A month's partition is decoded again only when its generation moved.
            self.kr_filings.refresh(now_us);
        }
        // The briefing's per-market session briefs (§15 note 2026-09-27) and the Toss account
        // store (re-read when a commit moved it), read before the models that join them.
        self.session_briefs.refresh();
        self.toss.poll();
        mark(&mut parts, "system");
        // What the fed models are built over (module doc "# Change gate"; the strip's USD/KRW is
        // added once the strip is built), the calendar's runner lists and the data board's junk
        // census — each read again only when its markers moved.
        let (marks, broker) = FedKey::files(&self.facts.runtime);
        let fed_key = FedKey {
            runtime: self.runtime_gate.generation,
            export: self.export.0,
            names: Arc::as_ptr(&self.names) as usize,
            marks,
            broker,
            daily: self.store.instrument().daily_moves(),
            fx: 0,
        };
        let lists = steady_due.then(|| self.calendar_lists_gated(&fed_key, quiet, now_us));
        if lists.is_some() {
            mark(&mut parts, "calendar_lists");
        }
        let junk = self.junk_census(&runtime_read, now_us);
        mark(&mut parts, "gate");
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
        // In the order they are published at the tick's end (the health model's per-source rows
        // take each source's first `source.files` entry in this order). The runner's and the
        // system page's models are built right after the strip they read (`ahead`) — on a first
        // tick they do not wait for the export models — and kept in their place after them.
        let mut built: Vec<(Model, ModelOutput)> = Vec::new();
        let mut ahead: Vec<(Model, ModelOutput)> = Vec::new();
        // The strip's SPY · QQQ · DIA small charts read the US lake `D1` closes the atlas held at
        // the previous tick (completed daily bars — one tick late is the same bars).
        let strip_atlas = self.atlas.index();
        // `night_moves`: the night axis's moves the market direction reads
        // (`briefing::night_moves`), taken from the same tick's view.
        let (onsets, night_moves, held, fed_key) = {
            let ctx = Context::with_memory(&self.importer, &OsProcessQuery, now_us, &self.onsets);
            let view = View::new(&ctx, &self.names)
                .with_semantic(&semantic)
                .with_break_verification(&break_counts)
                .with_kr_filings(&self.kr_filings);
            let night_moves = briefing::night_moves(&view);
            // A built model: joined, published at once on a first tick, kept, marked.
            let mut keep = |parts: &mut Option<Parts>,
                            into: &mut Vec<(Model, ModelOutput)>,
                            model: Model,
                            mut output: ModelOutput| {
                self.join(model, &mut output, &runtime_read, now_us);
                self.publish_early(early, model, &output, now_us, &mut said);
                into.push((model, output));
                mark(parts, model.topic());
            };
            keep(&mut parts, &mut built, Model::Safety, models::safety(&ctx));
            keep(
                &mut parts,
                &mut built,
                Model::IndexStrip,
                models::index_strip(
                    &ctx,
                    &self.lake,
                    strip_atlas.tree.series.get("US").map(|series| &**series),
                ),
            );
            // The display-only USD/KRW of the combined view is the rate the
            // market strip already shows (`ui.index_strip.v1` item `USDKRW`).
            let fx = built
                .iter()
                .find(|(model, _)| *model == Model::IndexStrip)
                .map_or_else(
                    || runtime::display::fx_from_strip(&Value::Null),
                    |(_, strip)| runtime::display::fx_from_strip(&strip.data),
                );
            let fed_key = FedKey {
                fx: text_digest(&fx),
                ..fed_key
            };
            // The gated models kept unbuilt this tick, each standing in with its last build's
            // `source.files` (module doc "# Change gate").
            let mut held: Vec<Model> = Vec::new();
            let mut hold =
                |parts: &mut Option<Parts>, into: &mut Vec<(Model, ModelOutput)>, model: Model| {
                    held.push(model);
                    into.push((model, self.gated_kept(model)));
                    mark(parts, model.topic());
                };
            let due = |model: Model| self.gated_due(model, &fed_key, quiet, now_us);
            for market in runtime::MARKETS {
                if let (Some(auto), Some(account)) =
                    (Model::runtime_auto(market), Model::runtime_account(market))
                {
                    let reads = Some(self.store.instrument());
                    if due(auto) {
                        keep(
                            &mut parts,
                            &mut ahead,
                            auto,
                            runtime::auto_reading(&runtime_read, market, &self.names, reads),
                        );
                    } else {
                        hold(&mut parts, &mut ahead, auto);
                    }
                    if due(account) {
                        keep(
                            &mut parts,
                            &mut ahead,
                            account,
                            runtime::account_with_fx(
                                &runtime_read,
                                market,
                                &self.names,
                                &fx,
                                reads,
                            ),
                        );
                    } else {
                        hold(&mut parts, &mut ahead, account);
                    }
                }
            }
            if due(Model::RuntimeSystem) {
                keep(
                    &mut parts,
                    &mut ahead,
                    Model::RuntimeSystem,
                    runtime::system(&runtime_read),
                );
            } else {
                hold(&mut parts, &mut ahead, Model::RuntimeSystem);
            }
            // Stage 6 (plan/UI.md §20): the Toss account and the system page's data and log
            // models (each file re-read only when it changed).
            keep(
                &mut parts,
                &mut ahead,
                Model::Account,
                account_toss::account(&self.toss, &self.names, now_us),
            );
            keep(
                &mut parts,
                &mut ahead,
                Model::DataHealth,
                system_ext::data_health_with(&self.system, &self.importer, &runtime_read, junk),
            );
            keep(
                &mut parts,
                &mut ahead,
                Model::LogTail,
                system_ext::log_tail(&self.system),
            );
            keep(
                &mut parts,
                &mut built,
                Model::Briefing,
                briefing::briefing(&view),
            );
            keep(
                &mut parts,
                &mut built,
                Model::SectorFlow,
                briefing::sector_flow(&view),
            );
            // `lists` is computed (or kept) exactly when the steady models are due.
            let calendar = if let Some(lists) = lists {
                let interest = super::calendar_lists::interest_members(&self.root);
                let members = super::calendar_lists::Members::of(&runtime_read, lists, interest);
                // OVERHAUL-1103 O-17: the members' earnings rows from the earnings files.
                let earnings = super::calendar_lists::EarningsRows::read(&self.root, &members);
                let (calendar, readings) =
                    super::calendar_lists::calendar(&view, &members, &earnings);
                // The rows' release readings, before the calendar is published: the reading
                // route reads them.
                write(&self.store.calendar_readings, readings);
                calendar
            } else {
                steady_kept(Model::Calendar)
            };
            keep(&mut parts, &mut built, Model::Calendar, calendar);
            keep(
                &mut parts,
                &mut built,
                Model::EventRadar,
                if steady_due {
                    briefing::event_radar(&view)
                } else {
                    steady_kept(Model::EventRadar)
                },
            );
            keep(
                &mut parts,
                &mut built,
                Model::Automation,
                briefing::automation(&view),
            );
            for (model, top) in [
                (Model::CandidatesTop5, Some(briefing::TOP_CANDIDATES)),
                (Model::CandidatesFull, None),
            ] {
                if due(model) {
                    keep(
                        &mut parts,
                        &mut built,
                        model,
                        briefing::candidates(&view, top),
                    );
                } else {
                    hold(&mut parts, &mut built, model);
                }
            }
            keep(
                &mut parts,
                &mut built,
                Model::SessionReports,
                briefing::report_index(&view),
            );
            // §17: the 시장 후보 page's models.
            for (model, market) in [(Model::DiscoverKr, "KR"), (Model::DiscoverUs, "US")] {
                if !due(model) {
                    hold(&mut parts, &mut built, model);
                    continue;
                }
                keep(
                    &mut parts,
                    &mut built,
                    model,
                    discover::discover(
                        &view,
                        &runtime_read,
                        &self.discover_files,
                        market,
                        Some(self.store.instrument()),
                    ),
                );
            }
            keep(
                &mut parts,
                &mut built,
                Model::Screener,
                if steady_due {
                    discover::screener(&view, &runtime_read, &self.discover_files)
                } else {
                    steady_kept(Model::Screener)
                },
            );
            keep(
                &mut parts,
                &mut built,
                Model::MarketContext,
                market_context::market_context(&self.lake, now_us),
            );
            (ctx.memory.clone(), night_moves, held, fed_key)
        };
        self.onsets = onsets;
        // The gated models built this tick: their key, instant and `source.files`.
        for (model, output) in built.iter().chain(ahead.iter()) {
            if !(FED_MODELS.contains(model) || RATE_LIMITED.contains(model)) {
                continue;
            }
            if held.contains(model) {
                GateStats::count(&mut self.stats.kept, model.topic());
            } else {
                GateStats::count(&mut self.stats.built, model.topic());
                self.gated.insert(
                    model.topic(),
                    (fed_key.clone(), now_us, output.files.clone()),
                );
            }
        }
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
        built.append(&mut ahead);
        mark(&mut parts, "export_models");
        // The atlas (plan/UI.md §21): republished only when its inputs moved.
        let atlas = self
            .atlas
            .tick_traced(now_us, &runtime_read, &self.names, &mut |part| {
                mark(&mut parts, part)
            });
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
                self.publish_early(early, model, &output, now_us, &mut said);
                built.push((model, output));
            }
        }
        mark(&mut parts, "atlas");
        for (model, output) in self.sweep_tick(now_us, sessions) {
            self.publish_early(early, model, &output, now_us, &mut said);
            built.push((model, output));
        }
        mark(&mut parts, "sweep");
        // DESK-1018 C5: the macro panel over the same readers — the lake features, the atlas
        // tree's D1 closes and the map sweep's last snapshot.
        self.macro_lists.refresh(now_us);
        self.k200_options.refresh(now_us);
        // The option months' last trading days are read on the deployment's KR calendar (the one
        // honey and the P&L sessions read — `--shadow-config`).
        let kr_calendar = super::outlook::shadow(&runtime_read.config).and_then(|(shadow, _)| {
            shadow
                .market_calendar(stock_domain::market::MarketId::Kr)
                .ok_or_else(|| {
                    "배포 설정에 KR 거래일 달력이 없음 — 국장을 거래하는 계좌 없음".to_string()
                })
        });
        let macro_index = self.atlas.index();
        let macro_panel = macro_panel::model(
            &macro_panel::Inputs {
                lake: &self.lake,
                index: &macro_index,
                sweep: self.sweep.snapshot.as_deref(),
                sessions: (
                    self.sweep.sessions.0.as_deref(),
                    self.sweep.sessions.1.as_deref(),
                ),
                lists: &self.macro_lists,
                options: &self.k200_options,
                kr_calendar: match &kr_calendar {
                    Ok(calendar) => Ok(&**calendar as &dyn stock_data::calendar::TradingDayVerdict),
                    Err(why) => Err(why.as_str()),
                },
            },
            now_us,
        );
        self.publish_early(early, Model::MacroPanel, &macro_panel, now_us, &mut said);
        built.push((Model::MacroPanel, macro_panel));
        mark(&mut parts, Model::MacroPanel.topic());
        // 정민님 2026-10-27: the market direction over the same readers — the lake features and the
        // atlas tree's benchmark D1 closes.
        let direction = market_direction::model(
            &market_direction::Inputs {
                lake: &self.lake,
                index: &macro_index,
                options: &self.k200_options,
                night: &night_moves,
            },
            now_us,
        );
        self.publish_early(early, Model::MarketDirection, &direction, now_us, &mut said);
        built.push((Model::MarketDirection, direction));
        mark(&mut parts, Model::MarketDirection.topic());
        // The first tick published each model as it was built: none is serialized again here; a
        // model kept unbuilt (a steady model not due, a gated model held) keeps its snapshot.
        // Each model's publish over 20 ms, by topic (a traced tick's `publish_ms` note — which
        // model's serialization the part's time was). Observation only.
        let mut publish_ms = serde_json::Map::new();
        for (model, output) in &built {
            if early || (!steady_due && STEADY_MODELS.contains(model)) || held.contains(model) {
                continue;
            }
            let started = std::time::Instant::now();
            if let Some(id) = self.publish(*model, output, now_us) {
                report.invalidated.push((model.topic(), id));
            }
            let ms = started.elapsed().as_millis();
            if ms >= 20 {
                publish_ms.insert(
                    model.topic().to_string(),
                    Value::from(u64::try_from(ms).unwrap_or(u64::MAX)),
                );
            }
        }
        if let Some(parts) = parts.as_mut()
            && !publish_ms.is_empty()
        {
            parts.note("publish_ms", Value::Object(publish_ms));
        }
        if !early
            && let Some(dictionary) = &dictionary
            && let Some(id) = self.publish(Model::Dictionary, dictionary, now_us)
        {
            report.invalidated.push((Model::Dictionary.topic(), id));
        }
        mark(&mut parts, "publish");
        if index_changed {
            self.prebuild_reports();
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
        // The read stands for the next tick's gate (module doc "# Change gate").
        self.runtime_gate.keep(runtime_read);
        self.stats.ticks += 1;
        self.log_minute(took.elapsed());
        self.first = false;
        for (topic, id) in &report.invalidated {
            self.hub.broadcast(topic, id);
        }
        // The first tick's own, said as each was published, come first.
        let late = std::mem::replace(&mut report.invalidated, said);
        report.invalidated.extend(late);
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

    /// Runs the first tick now and marks the importer running. The socket answers meanwhile:
    /// a route of published models answers once they are published (the first tick publishes
    /// each as it is built), every other `/api` route but health says `IMPORTER_FIRST_TICK` until
    /// it lands, and health says the first tick runs (`server::first_tick_gate`) — nothing
    /// unpublished is served and nothing waits on it.
    pub fn prime(&mut self) -> TickReport {
        self.store.status.running.store(true, Ordering::Release);
        let started = now_us();
        PRIME_STARTED_US.store(started, Ordering::Relaxed);
        // The atlas' lake decode starts now, beside the tick's other parts (`Atlas::warm_lake`).
        self.atlas.warm_lake(started);
        let report = self.tick(started);
        PRIME_STARTED_US.store(0, Ordering::Relaxed);
        eprintln!(
            "stock-surface: first tick landed in {} ms",
            now_us().saturating_sub(started) / 1_000
        );
        report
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
                        store.status.aborted();
                        eprintln!("stock-surface importer tick panicked; retrying next tick");
                    }
                }
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch_materializer(tag: &str) -> (PathBuf, Materializer) {
        let root = std::env::temp_dir().join(format!("materializer-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let facts = ProcessFacts {
            bind: "127.0.0.1:0".to_string(),
            started_at_us: 1,
            poll: Duration::from_secs(1),
            assets: root.join("assets"),
            runtime: RuntimeConfig::default(),
        };
        let materializer = Materializer::new(&root, Arc::new(Hub::default()), facts);
        (root, materializer)
    }

    /// DESK-1101-RUN P0-9 `sweep`: the intraday models are built when they were never built, the
    /// store or a session moved, the atlas index is another, a status turned (LIVE → STALE as the
    /// last stock cycle ages) or the clock went back — not every 30 s for the same documents.
    #[test]
    fn the_intraday_models_are_built_when_what_they_read_moves() {
        use stock_stream::live::sweep::{CycleRecord, StoredQuote, StoredStock, SweepTier};
        let index = Atlas::new(Path::new("")).index();
        let other = Atlas::new(Path::new("")).index();
        let finished = 1_700_000_000_000_000_000_i64;
        let mut snapshot = atlas::intraday::SweepSnapshot::default();
        snapshot.kr.stocks.insert(
            "005930".to_string(),
            StoredStock {
                quote: StoredQuote {
                    code: "005930".to_string(),
                    price: Some(100),
                    price_scale: 0,
                    prev_close: Some(99),
                    change_bp: Some(101),
                    volume: None,
                    turnover: None,
                    missing: Vec::new(),
                },
                cycle_id: 7,
                received_ns: finished,
            },
        );
        snapshot.kr.stock_cycle = Some(CycleRecord {
            id: 7,
            market: stock_domain::market::MarketId::Kr,
            tier: SweepTier::Stock,
            started_ns: finished - 1,
            finished_ns: finished,
            asked: 1,
            answered: 1,
            failed: 0,
            rate_limited: 0,
            quiet: false,
            basis: "b".to_string(),
            note: None,
        });
        let snapshot = Arc::new(snapshot);
        let sessions = (Some("REGULAR".to_string()), Some("CLOSED".to_string()));
        let built_at_us = finished / 1_000 + 1_000_000;
        let mut state = SweepState::default();
        assert!(
            state.intraday_due(7, &sessions, &index, built_at_us),
            "never built"
        );
        state.generation = 7;
        state.sessions = sessions.clone();
        state.built_us = Some(built_at_us);
        state.snapshot = Some(Arc::clone(&snapshot));
        state.statuses = Some(intraday_statuses(&snapshot, &sessions, built_at_us * 1_000));
        state.built_index = Some(Arc::clone(&index));
        assert_eq!(state.statuses, Some(["LIVE", "NOT_READY"]));
        // Minutes later, nothing moved and the KR cycle still fresh: not built.
        let stale_ns = atlas::intraday::STALE_CYCLES * atlas::intraday::cycle_ns("KR");
        let stale_after_us = (finished + stale_ns) / 1_000;
        for now_us in [
            built_at_us + 30_000_000,
            built_at_us + 120_000_000,
            stale_after_us,
        ] {
            assert!(
                !state.intraday_due(7, &sessions, &index, now_us),
                "{now_us}"
            );
        }
        // The KR status turns STALE: built.
        assert!(state.intraday_due(7, &sessions, &index, stale_after_us + 1));
        assert!(
            state.intraday_due(8, &sessions, &index, built_at_us + 1),
            "a cycle"
        );
        let closed = (Some("CLOSED".to_string()), Some("CLOSED".to_string()));
        assert!(
            state.intraday_due(7, &closed, &index, built_at_us + 1),
            "a session"
        );
        assert!(
            state.intraday_due(7, &sessions, &other, built_at_us + 1),
            "another index"
        );
        assert!(
            state.intraday_due(7, &sessions, &index, built_at_us - 1),
            "the clock went back"
        );
    }

    /// A start restores what the last one published of a model whose contract it has (`saved`):
    /// the snapshot is in its slot — body, id — and said saved with its instant until this process
    /// publishes the model, which replaces it; the published snapshot is saved for the next start.
    #[test]
    fn a_start_restores_the_saved_snapshots_until_the_model_is_published() {
        let (root, mut first) = scratch_materializer("saved");
        first.restore_saved();
        let output = ModelOutput {
            data: serde_json::json!({"state": "OK"}),
            files: Vec::new(),
            volatile: &[],
        };
        first.publish(Model::Safety, &output, 1_793_000_000_000_000);
        let published = first.store().model(Model::Safety);
        // The saver writes on its own thread; the test writes what it was offered at once.
        saved::write(
            &saved::path(&root),
            &[saved::Saved {
                model: Model::Safety,
                published: Arc::clone(&published),
                published_at_us: 1_793_000_000_000_000,
            }],
        )
        .unwrap();
        let facts = ProcessFacts {
            bind: "127.0.0.1:0".to_string(),
            started_at_us: 2,
            poll: Duration::from_secs(1),
            assets: root.join("assets"),
            runtime: RuntimeConfig::default(),
        };
        let mut second = Materializer::new(&root, Arc::new(Hub::default()), facts);
        let (restored, why) = second.restore_saved();
        assert_eq!((restored, why), (1, None));
        let store = second.store();
        assert!(!store.published(Model::Safety));
        assert_eq!(store.saved_at(Model::Safety), Some(1_793_000_000_000_000));
        assert_eq!(store.model(Model::Safety).body, published.body);
        assert_eq!(
            store.model(Model::Safety).snapshot_id,
            published.snapshot_id
        );
        assert_eq!(store.saved_at(Model::Briefing), None, "never saved");
        second.publish(Model::Safety, &output, 1_793_000_100_000_000);
        assert!(store.published(Model::Safety));
        assert_eq!(
            store.saved_at(Model::Safety),
            None,
            "published: no longer the saved one"
        );
        drop((first, second));
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A model reads unpublished until the importer publishes it, and published once its snapshot
    /// is in its slot (the first tick's per-model gate reads this, `server::first_tick_gate`); the
    /// same output again is no new snapshot (the first tick publishes early, then at its end).
    #[test]
    fn a_model_reads_published_once_its_snapshot_is_in_its_slot() {
        let (root, materializer) = scratch_materializer("published");
        let store = materializer.store();
        assert!(Model::ALL.iter().all(|model| !store.published(*model)));
        let output = ModelOutput {
            data: serde_json::json!({"rows": []}),
            files: Vec::new(),
            volatile: &[],
        };
        let id = materializer
            .publish(Model::Briefing, &output, 1_000)
            .expect("the first publish");
        assert!(store.published(Model::Briefing));
        assert!(!store.published(Model::Safety));
        assert_eq!(store.model(Model::Briefing).snapshot_id, id);
        assert!(
            materializer
                .publish(Model::Briefing, &output, 2_000)
                .is_none()
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// 2026-10-29: the first tick publishes each model as it is built. When it lands every model
    /// it invalidated is published under the id it said, and no topic is said twice.
    #[test]
    fn the_first_tick_publishes_and_says_each_model_once() {
        let (root, mut materializer) = scratch_materializer("first-tick");
        let store = materializer.store();
        let report = materializer.prime();
        assert!(!report.invalidated.is_empty());
        let mut topics: Vec<&str> = report.invalidated.iter().map(|(topic, _)| *topic).collect();
        topics.sort_unstable();
        let said = topics.len();
        topics.dedup();
        assert_eq!(topics.len(), said, "{:?}", report.invalidated);
        for (topic, id) in &report.invalidated {
            let model = *Model::ALL
                .iter()
                .find(|model| model.topic() == *topic)
                .unwrap_or_else(|| panic!("{topic} names no model"));
            assert!(store.published(model), "{topic}");
            assert_eq!(&store.model(model).snapshot_id, id, "{topic}");
        }
        // Every model the tick built is published (the end publishes none again): all but the
        // map sweep's, which needs a runner state directory.
        for model in Model::ALL {
            let swept = matches!(model, Model::AtlasIntradayKr | Model::AtlasIntradayUs);
            assert_eq!(store.published(model), !swept, "{}", model.topic());
            assert_eq!(topics.contains(&model.topic()), !swept, "{}", model.topic());
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    /// `importer.alive` (2026-10-26: it flipped every ~20 s while 40 s ticks completed): a tick
    /// completed within the window, or a tick running that began within the window or within
    /// twice the last tick's duration; a tick past that budget, or none for the window, is dead.
    #[test]
    fn the_importer_is_alive_through_a_long_tick_and_dead_when_one_is_stuck() {
        let s = 1_000_000;
        let window = 15 * s;
        let clock = |completed: i64, started: i64, took: i64| TickClock {
            completed_us: completed,
            started_us: started,
            took_us: took,
        };
        assert!(
            !importer_alive(TickClock::default(), window, 100 * s),
            "never ticked"
        );
        // The first tick (prime), running: alive within the window, dead past it.
        assert!(importer_alive(clock(0, 100 * s, 0), window, 110 * s));
        assert!(!importer_alive(clock(0, 100 * s, 0), window, 116 * s));
        // A 40 s tick completed at 100 s, the next began at 105 s.
        let long = clock(100 * s, 105 * s, 40 * s);
        for at in [100, 112, 115, 120, 130, 140, 150, 185] {
            assert!(importer_alive(long, window, at * s), "{at} s");
        }
        assert!(
            !importer_alive(long, window, 186 * s),
            "running past 2 × 40 s = stuck"
        );
        // A quick tick (2 s): its running budget is the window.
        let quick = clock(100 * s, 105 * s, 2 * s);
        assert!(importer_alive(quick, window, 120 * s));
        assert!(!importer_alive(quick, window, 121 * s));
        // Idle between ticks: the completed window alone.
        let idle = clock(100 * s, 90 * s, 2 * s);
        assert!(importer_alive(idle, window, 115 * s));
        assert!(!importer_alive(idle, window, 116 * s));
        // The status stamps: the start, then the end and the measured duration.
        let status = ImporterStatus::default();
        status.started(10 * s);
        assert_eq!(status.ticks(), clock(0, 10 * s, 0));
        status.ticked(50 * s);
        assert_eq!(status.ticks(), clock(50 * s, 10 * s, 40 * s));
        // A tick that panicked (a crash loop restamps a start every interval, never an end): no
        // tick running, so the completed window alone — dead past it.
        status.started(55 * s);
        status.aborted();
        assert!(importer_alive(status.ticks(), window, 65 * s));
        assert!(!importer_alive(status.ticks(), window, 66 * s));
    }

    /// The change gate's build rule (module doc "# Change gate"): a model never built is built; a
    /// runner topic whose republish is held is not built, in session or not; while a market is in
    /// session every other model is built on every tick; while both markets are closed a fed model
    /// is kept until one of its markers moves — each marker alone rebuilds it — or its clock is due
    /// (the time-only models still advance), and a model the runner does not feed is never kept.
    #[test]
    fn a_fed_model_waits_for_its_markers_only_while_both_markets_are_closed() {
        let s = 1_000_000;
        let at = 1_000 * s;
        let key = FedKey::default();
        let built = Some((&key, at));
        assert!(gate_due(Model::RuntimeAutoKr, None, &key, true, at, at + s));
        // In session.
        assert!(gate_due(
            Model::CandidatesFull,
            built,
            &key,
            false,
            0,
            at + s
        ));
        assert!(gate_due(
            Model::RuntimeAutoKr,
            built,
            &key,
            false,
            at - 10 * s,
            at + s
        ));
        // Republish held (published 2 s ago), in session or not; past the hold, built.
        assert!(!gate_due(
            Model::RuntimeAutoKr,
            built,
            &key,
            false,
            at,
            at + 2 * s
        ));
        assert!(!gate_due(
            Model::RuntimeAutoKr,
            built,
            &key,
            true,
            at,
            at + 2 * s
        ));
        assert!(!gate_due(
            Model::RuntimeSystem,
            built,
            &key,
            false,
            at,
            at + 2 * s
        ));
        assert!(gate_due(
            Model::RuntimeSystem,
            built,
            &key,
            true,
            at,
            at + 5 * s
        ));
        // Both closed, nothing moved: kept until the clock is due; a clock that went back is due.
        assert!(!gate_due(
            Model::DiscoverUs,
            built,
            &key,
            true,
            0,
            at + 29 * s
        ));
        assert!(gate_due(
            Model::DiscoverUs,
            built,
            &key,
            true,
            0,
            at + 30 * s
        ));
        assert!(gate_due(Model::DiscoverUs, built, &key, true, 0, at - s));
        // Each marker alone.
        let moved = [
            FedKey {
                runtime: 1,
                ..FedKey::default()
            },
            FedKey {
                export: 1,
                ..FedKey::default()
            },
            FedKey {
                names: 1,
                ..FedKey::default()
            },
            FedKey {
                marks: vec![None],
                ..FedKey::default()
            },
            FedKey {
                broker: vec![Some(7)],
                ..FedKey::default()
            },
            FedKey {
                daily: 1,
                ..FedKey::default()
            },
            FedKey {
                fx: 1,
                ..FedKey::default()
            },
        ];
        for moved in &moved {
            for model in FED_MODELS {
                assert!(
                    gate_due(model, built, moved, true, 0, at + s),
                    "{} {moved:?}",
                    model.topic()
                );
            }
        }
        // Not fed by the runner.
        for model in [Model::Safety, Model::DataHealth, Model::Briefing] {
            assert!(
                gate_due(model, built, &key, true, 0, at + s),
                "{}",
                model.topic()
            );
        }
    }

    /// The runner gate over directories with no stores yet: every tick after the first keeps (no
    /// store to read), nothing is said moved, and the first tick's read is counted once.
    #[test]
    fn the_runner_gate_counts_a_read_only_when_a_store_was_read() {
        let (root, _materializer) = scratch_materializer("gate-empty");
        let dir = root.join("state");
        std::fs::create_dir_all(&dir).unwrap();
        let config = RuntimeConfig {
            state_dirs: vec![dir.clone()],
            shadow_configs: Vec::new(),
        };
        let mut gate = RuntimeGate::default();
        let mut stats = GateStats::default();
        let s = 1_000_000;
        let read = gate.poll(&config, 10 * s, &mut stats);
        assert_eq!(read.deployments.len(), 1);
        gate.keep(read);
        assert_eq!((stats.runtime_read, stats.runtime_kept), (1, 0));
        // The first look of a missing store said moved: confirmed once.
        let read = gate.poll(&config, 11 * s, &mut stats);
        gate.keep(read);
        assert_eq!(
            (stats.runtime_read, stats.runtime_kept),
            (2, 0),
            "{stats:?}"
        );
        for n in 12..20 {
            let read = gate.poll(&config, n * s, &mut stats);
            gate.keep(read);
        }
        assert_eq!(
            (stats.runtime_read, stats.runtime_kept),
            (2, 8),
            "{stats:?}"
        );
        // The clock alone reads whole past the keep limit (the last whole read: the confirmation
        // at 11 s).
        let read = gate.poll(&config, 11 * s + RUNTIME_KEEP_MAX_US - 1, &mut stats);
        gate.keep(read);
        assert_eq!(stats.runtime_read, 2);
        let read = gate.poll(&config, 11 * s + RUNTIME_KEEP_MAX_US, &mut stats);
        gate.keep(read);
        assert_eq!(stats.runtime_read, 3);
        assert_eq!(stats.runtime_why.get("max age"), Some(&1));
        // A store appearing moves its stamp: read whole.
        std::fs::write(dir.join(runtime::read::RUNTIME_DB), b"").unwrap();
        let read = gate.poll(&config, 12 * s + RUNTIME_KEEP_MAX_US, &mut stats);
        gate.keep(read);
        assert_eq!(stats.runtime_read, 4, "{stats:?}");
        assert_eq!(stats.runtime_why.get("main file"), Some(&1), "{stats:?}");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A runner topic changed again within 5 s waits for the first tick past it; the first
    /// publish and every other model are not held.
    #[test]
    fn runner_topics_republish_at_most_every_five_seconds() {
        let at = 1_000_000_000;
        assert!(
            !republish_held(Model::RuntimeAutoUs, 0, at),
            "first publish"
        );
        assert!(republish_held(Model::RuntimeAutoUs, at, at + 2_700_000));
        assert!(republish_held(Model::RuntimeSystem, at, at + 4_999_999));
        assert!(!republish_held(Model::RuntimeAutoUs, at, at + 5_000_000));
        assert!(!republish_held(Model::Safety, at, at + 1));
        assert!(!republish_held(Model::Briefing, at, at + 1));
    }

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
        let key = |n: u64| {
            (
                PathBuf::from(format!("r{n}.json")),
                FileMeta {
                    len: n,
                    modified_us: Some(1),
                },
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
        // A rewritten file (another length or mtime) is another key.
        let (path, _) = key(2);
        let rewritten = (
            path,
            FileMeta {
                len: 99,
                modified_us: Some(1),
            },
        );
        assert!(cache.get(&rewritten).is_none());
        assert!(cache.get(&key(2)).is_some());
    }
}
