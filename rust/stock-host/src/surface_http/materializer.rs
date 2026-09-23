//! The importer thread: poll the legacy files, rebuild the read models,
//! publish a new snapshot only when its content changed, and invalidate.
//!
//! Requests never parse anything: they read the last [`Published`] bytes from
//! the [`Store`]. The thread re-evaluates the models on every tick even when no
//! file changed, because several rules are clocks, not files — the export's
//! 5-minute staleness, a live value's 5-minute age, the worker session's age,
//! the watchdog check's age, VIX's 36 hours and a kill switch's
//! `auto_release_at` — and the runner's liveness is a process-table fact. A
//! tick that only moves a clock-only field (`ModelOutput::volatile`, i.e.
//! `surface_snapshot.age_sec`) publishes nothing, so `age_sec` is the age *at*
//! `generated_at` and the ETag stays put until something a reader acts on
//! changes.
//!
//! Every tick runs under `catch_unwind`, and the thread records when it last
//! finished one ([`ImporterStatus`]); the health handler reads that at request
//! time, so a stopped importer is reported even though it can no longer
//! publish anything itself.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, PoisonError, RwLock};
use std::thread;
use std::time::{Duration, SystemTime};

use serde_json::Value;

use super::envelope::{Effort, Published, SourceFile, stable_key};
use super::hub::Hub;
use super::models::{self, Context, HealthFacts, ModelOutput};
use crate::legacy_import::rules::OsProcessQuery;
use crate::legacy_import::universe::UniverseItem;
use crate::legacy_import::{Importer, Outcome, SourceId, system_time_us};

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

/// The published read models every request reads.
#[derive(Debug)]
pub struct Store {
    safety: RwLock<Arc<Published>>,
    index_strip: RwLock<Arc<Published>>,
    dictionary: RwLock<Arc<Published>>,
    health: RwLock<Arc<HealthCore>>,
    universe: RwLock<Arc<Universe>>,
    status: ImporterStatus,
    poll: Duration,
}

fn read<T>(slot: &RwLock<Arc<T>>) -> Arc<T> {
    Arc::clone(&slot.read().unwrap_or_else(PoisonError::into_inner))
}

fn write<T>(slot: &RwLock<Arc<T>>, value: T) {
    *slot.write().unwrap_or_else(PoisonError::into_inner) = Arc::new(value);
}

fn empty(schema: &'static str) -> RwLock<Arc<Published>> {
    // Replaced by the first tick, which runs before the socket accepts.
    RwLock::new(Arc::new(Published::build(
        schema,
        &Value::Null,
        &[],
        0,
        String::new(),
        Effort::Dynamic,
    )))
}

impl Store {
    fn new(poll: Duration) -> Store {
        Store {
            safety: empty(models::SAFETY),
            index_strip: empty(models::INDEX_STRIP),
            dictionary: empty(models::SYMBOL_DICTIONARY),
            health: RwLock::new(Arc::new(HealthCore {
                data: Value::Null,
                files: Vec::new(),
            })),
            universe: RwLock::new(Arc::new(Universe {
                kr: Outcome::Missing,
                us: Outcome::Missing,
                files: Vec::new(),
            })),
            status: ImporterStatus::default(),
            poll,
        }
    }

    /// `ui.safety.v1`.
    pub fn safety(&self) -> Arc<Published> {
        read(&self.safety)
    }

    /// `ui.index_strip.v1`.
    pub fn index_strip(&self) -> Arc<Published> {
        read(&self.index_strip)
    }

    /// `ui.symbol_dictionary.v1`.
    pub fn dictionary(&self) -> Arc<Published> {
        read(&self.dictionary)
    }

    /// The health model's importer-built part.
    pub fn health(&self) -> Arc<HealthCore> {
        read(&self.health)
    }

    /// The universe the search reads.
    pub fn universe(&self) -> Arc<Universe> {
        read(&self.universe)
    }

    /// `importer{alive, last_tick_at}`: alive while the thread runs and has
    /// finished a tick within three poll intervals (at least 5 s).
    pub fn importer_status(&self, now_us: i64) -> (bool, Option<i64>) {
        let (running, last_tick_us) = self.status.read();
        let window_us = i64::try_from((self.poll * 3).max(Duration::from_secs(5)).as_micros())
            .unwrap_or(i64::MAX);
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
    store: Arc<Store>,
    hub: Arc<Hub>,
    facts: ProcessFacts,
    first: bool,
}

impl Materializer {
    /// A materializer over the repository at `root`; the runner PID is asked
    /// of the OS through the read-only [`OsProcessQuery`]. Nothing is read
    /// until [`Materializer::tick`].
    pub fn new(root: &Path, hub: Arc<Hub>, facts: ProcessFacts) -> Materializer {
        Materializer {
            importer: Importer::new(root),
            store: Arc::new(Store::new(facts.poll)),
            hub,
            facts,
            first: true,
        }
    }

    /// The store requests read.
    pub fn store(&self) -> Arc<Store> {
        Arc::clone(&self.store)
    }

    /// Publishes `output` when its stable content changed; returns the new id.
    fn publish(
        slot: &RwLock<Arc<Published>>,
        schema: &'static str,
        output: &ModelOutput,
        now_us: i64,
    ) -> Option<String> {
        let key = stable_key(&output.data, &output.files, output.volatile);
        if read(slot).stable_key == key {
            return None;
        }
        let published = Published::build(
            schema,
            &output.data,
            &output.files,
            now_us,
            key,
            Effort::Published,
        );
        let id = published.snapshot_id.clone();
        write(slot, published);
        Some(id)
    }

    /// One poll: re-import changed files, rebuild, publish, invalidate.
    pub fn tick(&mut self, now_us: i64) -> TickReport {
        let changed = self.importer.poll();
        let mut report = TickReport::default();
        let (safety, strip) = {
            let ctx = Context::new(&self.importer, &OsProcessQuery, now_us);
            (models::safety(&ctx), models::index_strip(&ctx))
        };
        if let Some(id) = Self::publish(&self.store.safety, models::SAFETY, &safety, now_us) {
            report.invalidated.push(("safety", id));
        }
        if let Some(id) =
            Self::publish(&self.store.index_strip, models::INDEX_STRIP, &strip, now_us)
        {
            report.invalidated.push(("index_strip", id));
        }
        let symbol_files = models::symbol_files(&self.importer);
        if self.first
            || changed.contains(SourceId::KisSectorMaster)
            || changed.contains(SourceId::UsUniverseMaster)
        {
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
            if let Some(id) = Self::publish(
                &self.store.dictionary,
                models::SYMBOL_DICTIONARY,
                &dictionary,
                now_us,
            ) {
                report.invalidated.push(("symbols", id));
            }
        }
        let files = models::health_files(&[&safety.files, &strip.files, &symbol_files]);
        let published = [
            self.store.safety(),
            self.store.index_strip(),
            self.store.dictionary(),
        ];
        let facts = HealthFacts {
            bind: &self.facts.bind,
            started_at_us: self.facts.started_at_us,
            pid: std::process::id(),
            poll_interval_ms: u64::try_from(self.facts.poll.as_millis()).unwrap_or(u64::MAX),
            assets: &self.facts.assets,
            read_models: published
                .iter()
                .map(|p| (p.schema, p.snapshot_id.clone(), p.generated_at.clone()))
                .collect(),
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
        self.store.status.ticked(now_us);
        report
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
                let slice = Duration::from_millis(50).min(poll);
                while !stop.load(Ordering::Relaxed) {
                    let mut waited = Duration::ZERO;
                    while waited < poll && !stop.load(Ordering::Relaxed) {
                        thread::sleep(slice);
                        waited += slice;
                    }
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
