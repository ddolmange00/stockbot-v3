//! The runner read models, kept between requests and recomputed only when the runner's stores
//! moved (FIX-1021 B1: "거의 모든 페이지가 응답이 없다", 2026-10-21).
//!
//! Every request-time runner read (`ui.runtime_portfolio.v1`, `ui.alert_feed.v1`,
//! `ui.lists.v1`, the paper pages, …) was computed afresh on every poll over a
//! 5 GB runtime database: on 2026-10-21 the portfolio took a median 40 s (350 slow calls), the
//! alert feed 42 s (274), the review 75 s (up to 66 min), and the three held all 24 `reads`
//! permits, so every other page answered `DESK_BUSY`. Each poll started one more computation
//! of an answer the last poll had just computed over the same rows.
//!
//! A [`ReadCache`] keeps the last answer of each request key (the route and its normalized
//! query) with the [`Version`] it was computed over:
//!
//! - **Same version, or younger than `min_age`** — the kept answer, at once, no permit.
//! - **The runner's stores moved** (`Version::runner`: the journal, tape, no-trade, execution
//!   and valuation markers of every deployment, [`super::runtime::read::change_marks`]) — the
//!   kept answer at once (stale while it revalidates, [`Served::Stale`] with its age) and *one*
//!   recomputation in the background; a request meanwhile gets the kept answer too. A key never
//!   has two computations.
//! - **Older than `max_age`** (the key went unasked, or its recomputations failed or are slow)
//!   — the kept answer at once, marked [`Served::Stale`] with its age, and the recomputation in
//!   the background (FIX-1025 E20: a request never waits on a kept answer — the 6 s wait was
//!   the desk's response floor). On 2026-10-22 a request got a 19-minute-old portfolio with
//!   nothing saying so; the stale mark says so now.
//! - **The owner's own ledgers moved** (`Version::owner`: the mute and interest ledgers) — the
//!   request waits for the recomputation: an owner's write is never answered by the read from
//!   before it.
//! - **No answer kept** — the first request computes (on the pool, detached from its client)
//!   and every request of the key that arrives meanwhile waits for that one answer.
//!
//! A recomputation that gives no answer to keep (a busy pool, a panic, an answer `refused`
//! names) leaves the kept answer in place, and every stale serve of it carries that failure
//! ([`Staleness::failure`]) until a recomputation lands — an older answer is never served as if
//! its refresh had worked.
//!
//! The version is read before the computation starts and kept with its answer, so a write that
//! lands during a computation moves the version again. [`ReadCache::get_lazy`] reads the runner's
//! markers only when the answer depends on them: an answer younger than `min_age` stands whatever
//! they say, so a request inside it reads the owner's stamps alone (2026-10-31: the markers cost
//! 50–150 ms a request over the runtime database, and the desk asks about twenty keys a poll, all
//! answered kept). A key the desk has not asked for longest
//! goes when the cache is full. Nothing here judges or merges: an answer is served whole, as
//! computed.

use std::collections::HashMap;
use std::hash::Hash;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use tokio::sync::watch;

use super::blocking::{Denied, Pool};
use super::envelope::Published;
use super::runtime::Refused;

/// A runner read request: its schema and its query pairs, sorted by name, the last value of a
/// repeated name kept (`server::runtime_read_with`).
pub type RuntimeKey = (&'static str, Vec<(String, String)>);

/// The runner read models kept (`Store::runtime_answers`).
pub type RuntimeAnswers = ReadCache<RuntimeKey, Result<Published, Refused>>;

/// Request keys the runner read models keep at most (a bound on memory: an answer is at most
/// 1 MB, `envelope::MAX_BODY_BYTES`; the desk polls about twenty).
pub const RUNTIME_KEYS: usize = 48;

/// What an answer was computed over.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Version {
    /// The runner's stores' change markers: a move refreshes in the background.
    pub runner: Vec<i64>,
    /// The owner's ledgers' stamps: a move is waited for.
    pub owner: Vec<i64>,
}

/// How long a kept answer stands.
#[derive(Clone, Copy, Debug)]
pub struct Freshness {
    /// Younger than this, an answer stands whatever moved in the runner's stores (one
    /// recomputation per key at most this often while the runner writes every tick).
    pub min_age: Duration,
    /// Older than this, an answer is recomputed even when no marker moved (in the background:
    /// the request gets the kept answer, marked stale).
    pub max_age: Duration,
}

/// Why a kept answer was served though it is not current.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Staleness {
    /// Since its computation started (the time its rows are as of).
    pub age: Duration,
    /// What the last recomputation since the kept answer gave instead of an answer (a busy
    /// pool, a panic, a refused read), if one failed.
    pub failure: Option<String>,
}

/// How a request was answered.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Served {
    /// The kept answer, current.
    Fresh,
    /// The kept answer while (or because) its recomputation has not landed.
    Stale(Staleness),
    /// An answer computed for this request (or the flight it joined).
    Computed,
}

/// One answer as the requests of a flight see it: none while it runs.
type Landed<V> = Option<Result<Arc<V>, Denied>>;

struct Kept<V> {
    value: Arc<V>,
    version: Version,
    /// When its computation started.
    at: Instant,
}

struct Flight<V> {
    answer: watch::Receiver<Landed<V>>,
    owner: Vec<i64>,
}

struct Slot<V> {
    kept: Option<Kept<V>>,
    flight: Option<Flight<V>>,
    asked: Instant,
    /// The last recomputation that gave nothing to keep, and why (cleared by one that does).
    failure: Option<String>,
}

/// The kept answers by request key (module doc).
pub struct ReadCache<K, V> {
    slots: Mutex<HashMap<K, Slot<V>>>,
    cap: usize,
}

impl<K, V> std::fmt::Debug for ReadCache<K, V> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let len = self
            .slots
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .len();
        f.debug_struct("ReadCache")
            .field("keys", &len)
            .field("cap", &self.cap)
            .finish()
    }
}

/// What a request does once it looked at its key.
enum Step<V> {
    Answer(Arc<V>, Served),
    Wait(watch::Receiver<Landed<V>>, bool),
}

/// Why `refused` would not keep `value`: an answer that is no answer (a busy database).
pub type Refusal<V> = fn(&V) -> Option<String>;

impl<K, V> ReadCache<K, V>
where
    K: Eq + Hash + Clone + Send + 'static,
    V: Send + Sync + 'static,
{
    /// No key, at most `cap` kept.
    pub fn new(cap: usize) -> ReadCache<K, V> {
        ReadCache {
            slots: Mutex::new(HashMap::new()),
            cap: cap.max(1),
        }
    }

    /// The answer of `key` (module doc): `probe` reads the version (off the async threads, no
    /// permit), `work` computes on `pool` under `route`, `refused` names an answer not to keep
    /// (and why).
    ///
    /// # Errors
    ///
    /// [`Denied`] of the computation this request waited for (never of a background one, nor of
    /// one whose kept predecessor is served stale instead).
    #[allow(clippy::too_many_arguments)]
    pub async fn get<P, F>(
        self: &Arc<Self>,
        pool: &'static Pool,
        route: &'static str,
        key: K,
        freshness: Freshness,
        probe: P,
        refused: Refusal<V>,
        work: F,
    ) -> (Result<Arc<V>, Denied>, Served)
    where
        P: FnOnce() -> Version + Send + 'static,
        F: FnOnce() -> V + Send + 'static,
    {
        let Ok(version) = tokio::task::spawn_blocking(probe).await else {
            return (Err(Denied::Panicked), Served::Computed);
        };
        self.answer(pool, route, key, freshness, version, refused, work)
            .await
    }

    /// [`get`](Self::get) with the version read in two parts: `owner` (the owner's ledgers'
    /// stamps) on every request, `runner` (the runner's change markers) only when the answer
    /// depends on it — not for a kept answer younger than `min_age` over the same ledgers, which
    /// [`get`](Self::get) serves as current whatever the markers say. Same answers, same
    /// [`Served`], one marker read fewer per request inside `min_age`.
    ///
    /// # Errors
    ///
    /// [`get`](Self::get)'s.
    #[allow(clippy::too_many_arguments)]
    pub async fn get_lazy<O, R, F>(
        self: &Arc<Self>,
        pool: &'static Pool,
        route: &'static str,
        key: K,
        freshness: Freshness,
        owner: O,
        runner: R,
        refused: Refusal<V>,
        work: F,
    ) -> (Result<Arc<V>, Denied>, Served)
    where
        O: FnOnce() -> Vec<i64> + Send + 'static,
        R: FnOnce() -> Vec<i64> + Send + 'static,
        F: FnOnce() -> V + Send + 'static,
    {
        let Ok(owner) = tokio::task::spawn_blocking(owner).await else {
            return (Err(Denied::Panicked), Served::Computed);
        };
        if let Some(value) = self.standing(&key, &owner, freshness) {
            return (Ok(value), Served::Fresh);
        }
        let Ok(runner) = tokio::task::spawn_blocking(runner).await else {
            return (Err(Denied::Panicked), Served::Computed);
        };
        let version = Version { runner, owner };
        self.answer(pool, route, key, freshness, version, refused, work)
            .await
    }

    /// The kept answer of `key` when it is current whatever the runner's markers say: over the
    /// same ledgers and younger than both `min_age` and `max_age` ([`step`](Self::step)'s rule).
    fn standing(&self, key: &K, owner: &[i64], freshness: Freshness) -> Option<Arc<V>> {
        let mut slots = self.slots.lock().unwrap_or_else(PoisonError::into_inner);
        let slot = slots.get_mut(key)?;
        let kept = slot.kept.as_ref()?;
        let age = kept.at.elapsed();
        if kept.version.owner != owner || age >= freshness.min_age || age >= freshness.max_age {
            return None;
        }
        let value = Arc::clone(&kept.value);
        slot.asked = Instant::now();
        Some(value)
    }

    #[allow(clippy::too_many_arguments)]
    async fn answer<F>(
        self: &Arc<Self>,
        pool: &'static Pool,
        route: &'static str,
        key: K,
        freshness: Freshness,
        version: Version,
        refused: Refusal<V>,
        work: F,
    ) -> (Result<Arc<V>, Denied>, Served)
    where
        F: FnOnce() -> V + Send + 'static,
    {
        let mut work = Some(work);
        loop {
            let step = self.step(pool, route, &key, &version, freshness, refused, &mut work);
            let (mut answer, own) = match step {
                Step::Answer(value, served) => return (Ok(value), served),
                Step::Wait(answer, own) => (answer, own),
            };
            let landed = match answer.wait_for(Option::is_some).await {
                Ok(seen) => seen.clone(),
                Err(_) => None,
            };
            // A flight of the owner's ledgers before their last write is waited out, then the
            // key is looked at again (its answer is not this request's).
            if own || work.is_none() {
                return (landed.unwrap_or(Err(Denied::Panicked)), Served::Computed);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn step<F>(
        self: &Arc<Self>,
        pool: &'static Pool,
        route: &'static str,
        key: &K,
        version: &Version,
        freshness: Freshness,
        refused: Refusal<V>,
        work: &mut Option<F>,
    ) -> Step<V>
    where
        F: FnOnce() -> V + Send + 'static,
    {
        let mut slots = self.slots.lock().unwrap_or_else(PoisonError::into_inner);
        if !slots.contains_key(key) && slots.len() >= self.cap {
            let oldest = slots
                .iter()
                .filter(|(_, slot)| slot.flight.is_none())
                .min_by_key(|(_, slot)| slot.asked)
                .map(|(k, _)| k.clone());
            if let Some(oldest) = oldest {
                slots.remove(&oldest);
            }
        }
        let slot = slots.entry(key.clone()).or_insert_with(|| Slot {
            kept: None,
            flight: None,
            asked: Instant::now(),
            failure: None,
        });
        slot.asked = Instant::now();
        // A flight whose task went without landing (dropped unpolled at shutdown) is no flight.
        if slot
            .flight
            .as_ref()
            .is_some_and(|flight| flight.answer.has_changed().is_err())
        {
            slot.flight = None;
        }
        if let Some(kept) = &slot.kept
            && kept.version.owner == version.owner
        {
            let age = kept.at.elapsed();
            let current = age < freshness.max_age
                && (kept.version.runner == version.runner || age < freshness.min_age);
            let value = Arc::clone(&kept.value);
            if current {
                return Step::Answer(value, Served::Fresh);
            }
            if slot.flight.is_none()
                && let Some(work) = work.take()
            {
                slot.flight =
                    Some(self.start(pool, route, key.clone(), version.clone(), refused, work));
            }
            let staleness = Staleness {
                age,
                failure: slot.failure.clone(),
            };
            return Step::Answer(value, Served::Stale(staleness));
        }
        if let Some(flight) = &slot.flight {
            // A flight over the same ledgers is this request's answer; one from before the
            // owner's last write is waited out.
            return Step::Wait(flight.answer.clone(), flight.owner == version.owner);
        }
        match work.take() {
            Some(work) => {
                let flight = self.start(pool, route, key.clone(), version.clone(), refused, work);
                let answer = flight.answer.clone();
                slot.flight = Some(flight);
                Step::Wait(answer, true)
            }
            // This request's work already went to a flight that landed unkept: nothing to wait.
            None => Step::Wait(closed(), true),
        }
    }

    fn start<F>(
        self: &Arc<Self>,
        pool: &'static Pool,
        route: &'static str,
        key: K,
        version: Version,
        refused: Refusal<V>,
        work: F,
    ) -> Flight<V>
    where
        F: FnOnce() -> V + Send + 'static,
    {
        let (tx, rx) = watch::channel(None);
        let owner = version.owner.clone();
        let cache = Arc::clone(self);
        tokio::spawn(async move {
            // Made in the task, so a task dropped unpolled locks nothing here (a flight it leaves
            // behind is seen closed by the next request, `step`).
            let landing = Landing {
                cache,
                key: Some(key),
            };
            let started = Instant::now();
            let out = pool.run(route, work).await.map(Arc::new);
            match &out {
                Ok(value) => match refused(value) {
                    None => landing.keep(Kept {
                        value: Arc::clone(value),
                        version,
                        at: started,
                    }),
                    Some(why) => landing.fail(why),
                },
                Err(denied) => landing.fail(denied.reason()),
            }
            drop(landing);
            tx.send_replace(Some(out));
        });
        Flight { answer: rx, owner }
    }

    /// The kept answer of `key`, whatever its age (a reader that wants another model as of its
    /// last serve — `ui.lists.v1` reads the alert centre's feed so).
    pub fn peek(&self, key: &K) -> Option<Arc<V>> {
        self.slots
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(key)
            .and_then(|slot| slot.kept.as_ref())
            .map(|kept| Arc::clone(&kept.value))
    }

    /// Keys held now (kept or computing).
    pub fn len(&self) -> usize {
        self.slots
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .len()
    }

    /// Whether no key is held.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// A receiver whose sender is gone (its wait ends at once with no answer).
fn closed<V>() -> watch::Receiver<Landed<V>> {
    watch::channel(None).1
}

/// Lets a flight go when its task ends — by its answer or a panic — keeping its answer first.
struct Landing<K: Eq + Hash + Clone + Send + 'static, V: Send + Sync + 'static> {
    cache: Arc<ReadCache<K, V>>,
    key: Option<K>,
}

impl<K: Eq + Hash + Clone + Send + 'static, V: Send + Sync + 'static> Landing<K, V> {
    fn with_slot(&self, update: impl FnOnce(&mut Slot<V>)) {
        if let Some(key) = &self.key
            && let Some(slot) = self
                .cache
                .slots
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .get_mut(key)
        {
            update(slot);
        }
    }

    fn keep(&self, kept: Kept<V>) {
        self.with_slot(|slot| {
            slot.kept = Some(kept);
            slot.failure = None;
        });
    }

    fn fail(&self, why: String) {
        self.with_slot(|slot| slot.failure = Some(why));
    }
}

impl<K: Eq + Hash + Clone + Send + 'static, V: Send + Sync + 'static> Drop for Landing<K, V> {
    fn drop(&mut self) {
        if let Some(key) = self.key.take()
            && let Some(slot) = self
                .cache
                .slots
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .get_mut(&key)
        {
            slot.flight = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::LazyLock;
    use std::sync::atomic::{AtomicUsize, Ordering};

    const FRESH: Freshness = Freshness {
        min_age: Duration::ZERO,
        max_age: Duration::from_secs(600),
    };

    fn version(runner: i64, owner: i64) -> Version {
        Version {
            runner: vec![runner],
            owner: vec![owner],
        }
    }

    fn pool() -> &'static Pool {
        static POOL: LazyLock<Pool> =
            LazyLock::new(|| Pool::new("cache-test", "시험", 4, Duration::from_secs(5)));
        &POOL
    }

    /// One key asked 100 times at once with nothing kept is one computation, and every request
    /// gets that answer; asked 100 times more it is served kept — at once (p95 well under 50 ms)
    /// and without another computation.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_hundred_requests_of_one_key_are_one_computation() {
        static RUNS: AtomicUsize = AtomicUsize::new(0);
        let cache: Arc<ReadCache<&'static str, usize>> = Arc::new(ReadCache::new(8));
        let asks: Vec<_> = (0..100)
            .map(|_| {
                let cache = Arc::clone(&cache);
                tokio::spawn(async move {
                    cache
                        .get(
                            pool(),
                            "t",
                            "KR",
                            FRESH,
                            || version(1, 0),
                            |_| None,
                            || {
                                std::thread::sleep(Duration::from_millis(200));
                                RUNS.fetch_add(1, Ordering::SeqCst) + 1
                            },
                        )
                        .await
                })
            })
            .collect();
        for ask in asks {
            let (answer, _) = ask.await.unwrap();
            assert_eq!(*answer.ok().unwrap(), 1);
        }
        assert_eq!(RUNS.load(Ordering::SeqCst), 1);
        let mut took = Vec::new();
        for _ in 0..100 {
            let started = Instant::now();
            let (answer, served) = cache
                .get(
                    pool(),
                    "t",
                    "KR",
                    FRESH,
                    || version(1, 0),
                    |_| None,
                    || RUNS.fetch_add(1, Ordering::SeqCst) + 1,
                )
                .await;
            took.push(started.elapsed());
            assert_eq!(*answer.ok().unwrap(), 1);
            assert_eq!(served, Served::Fresh);
        }
        took.sort();
        assert!(took[94] < Duration::from_millis(50), "p95 {:?}", took[94]);
        assert_eq!(RUNS.load(Ordering::SeqCst), 1);
    }

    /// The runner's stores moved: the next request gets the kept answer at once and one
    /// recomputation starts; requests while it runs get the kept answer too and start none;
    /// once it lands the new answer is served, current.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_moved_version_serves_the_kept_answer_and_recomputes_once() {
        static RUNS: AtomicUsize = AtomicUsize::new(0);
        let cache: Arc<ReadCache<&'static str, usize>> = Arc::new(ReadCache::new(8));
        let ask = |runner: i64, hold: Option<std::sync::mpsc::Receiver<()>>| {
            let cache = Arc::clone(&cache);
            async move {
                cache
                    .get(
                        pool(),
                        "t",
                        "KR",
                        FRESH,
                        move || version(runner, 0),
                        |_| None,
                        move || {
                            if let Some(hold) = hold {
                                let _ = hold.recv();
                            }
                            RUNS.fetch_add(1, Ordering::SeqCst) + 1
                        },
                    )
                    .await
            }
        };
        let (first, served) = ask(1, None).await;
        assert_eq!((*first.ok().unwrap(), served), (1, Served::Computed));
        let (release, hold) = std::sync::mpsc::channel::<()>();
        let (stale, served) = ask(2, Some(hold)).await;
        assert_eq!(*stale.ok().unwrap(), 1);
        assert!(
            matches!(&served, Served::Stale(s) if s.failure.is_none()),
            "{served:?}"
        );
        for _ in 0..10 {
            let (again, served) = ask(2, None).await;
            assert_eq!(*again.ok().unwrap(), 1);
            assert!(matches!(served, Served::Stale(_)), "{served:?}");
        }
        release.send(()).unwrap();
        let fresh = loop {
            let (answer, served) = ask(2, None).await;
            if served == Served::Fresh {
                break *answer.ok().unwrap();
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        };
        assert_eq!(fresh, 2);
        assert_eq!(RUNS.load(Ordering::SeqCst), 2);
    }

    /// An answer younger than `min_age` stands while the runner's markers move; one older than
    /// `max_age` is recomputed even when none moved — in the background, the request served
    /// the kept answer at once.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn min_and_max_age_bound_the_recomputations() {
        let cache: Arc<ReadCache<&'static str, u32>> = Arc::new(ReadCache::new(8));
        let calm = Freshness {
            min_age: Duration::from_secs(600),
            max_age: Duration::from_secs(900),
        };
        let first = cache
            .get(pool(), "t", "k", calm, || version(1, 0), |_| None, || 1)
            .await;
        assert_eq!(first.1, Served::Computed);
        let moved = cache
            .get(pool(), "t", "k", calm, || version(9, 0), |_| None, || 2)
            .await;
        assert_eq!((*moved.0.ok().unwrap(), moved.1), (1, Served::Fresh));
        let expired = Freshness {
            min_age: Duration::ZERO,
            max_age: Duration::ZERO,
        };
        let old = cache
            .get(pool(), "t", "k", expired, || version(1, 0), |_| None, || 3)
            .await;
        assert_eq!(*old.0.ok().unwrap(), 1);
        assert!(matches!(old.1, Served::Stale(_)), "{:?}", old.1);
        let mut landed = 0;
        for _ in 0..200 {
            if let Some(kept) = cache.peek(&"k") {
                landed = *kept;
                if landed == 3 {
                    break;
                }
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        assert_eq!(landed, 3);
    }

    /// FIX-1025 E20 (the desk's 6 s floor): an old answer is served at once — marked stale with
    /// its age — while its slow recomputation runs in the background; it never waits.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_old_answer_is_served_at_once_while_it_recomputes() {
        let cache: Arc<ReadCache<&'static str, u32>> = Arc::new(ReadCache::new(8));
        let short = Freshness {
            min_age: Duration::ZERO,
            max_age: Duration::from_millis(40),
        };
        let first = cache
            .get(pool(), "t", "k", short, || version(1, 0), |_| None, || 1)
            .await;
        assert_eq!((*first.0.ok().unwrap(), first.1), (1, Served::Computed));
        tokio::time::sleep(Duration::from_millis(60)).await;
        let started = Instant::now();
        let slow = cache
            .get(
                pool(),
                "t",
                "k",
                short,
                || version(1, 0),
                |_| None,
                || {
                    std::thread::sleep(Duration::from_millis(400));
                    3
                },
            )
            .await;
        assert!(
            started.elapsed() < Duration::from_millis(200),
            "{:?}",
            started.elapsed()
        );
        assert_eq!(*slow.0.ok().unwrap(), 1);
        match slow.1 {
            Served::Stale(staleness) => {
                assert!(staleness.age >= Duration::from_millis(60), "{staleness:?}");
                assert_eq!(staleness.failure, None);
            }
            other => panic!("{other:?}"),
        }
        // the slow one lands and is served
        let mut landed = 0;
        for _ in 0..200 {
            let (answer, _) = cache
                .get(pool(), "t", "k", FRESH, || version(1, 0), |_| None, || 9)
                .await;
            landed = *answer.ok().unwrap();
            if landed == 3 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert_eq!(landed, 3);
    }

    /// A recomputation that gives nothing to keep leaves the kept answer, and every stale serve
    /// says why until one lands.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_failed_recomputation_is_surfaced_not_hidden() {
        let cache: Arc<ReadCache<&'static str, i32>> = Arc::new(ReadCache::new(8));
        let refused: Refusal<i32> = |v| (*v < 0).then(|| "RUNTIME_READ_RETRY busy".to_string());
        let settle = |cache: Arc<ReadCache<&'static str, i32>>| async move {
            while cache
                .slots
                .lock()
                .unwrap()
                .get("k")
                .is_some_and(|s| s.flight.is_some())
            {
                tokio::task::yield_now().await;
            }
        };
        let first = cache
            .get(pool(), "t", "k", FRESH, || version(1, 0), refused, || 1)
            .await;
        assert_eq!(*first.0.ok().unwrap(), 1);
        // the runner moved: the kept answer at once, a background recomputation that is refused
        let moved = cache
            .get(pool(), "t", "k", FRESH, || version(2, 0), refused, || -1)
            .await;
        assert!(matches!(&moved.1, Served::Stale(s) if s.failure.is_none()));
        settle(Arc::clone(&cache)).await;
        let after = cache
            .get(pool(), "t", "k", FRESH, || version(3, 0), refused, || -1)
            .await;
        assert_eq!(*after.0.ok().unwrap(), 1);
        match &after.1 {
            Served::Stale(staleness) => assert_eq!(
                staleness.failure.as_deref(),
                Some("RUNTIME_READ_RETRY busy")
            ),
            other => panic!("{other:?}"),
        }
        settle(Arc::clone(&cache)).await;
        // an old answer whose recomputation is refused again: served stale with the reason
        let expired = Freshness {
            max_age: Duration::ZERO,
            ..FRESH
        };
        let again = cache
            .get(pool(), "t", "k", expired, || version(3, 0), refused, || -2)
            .await;
        assert_eq!(*again.0.ok().unwrap(), 1);
        assert!(
            matches!(&again.1, Served::Stale(s)
                if s.failure.as_deref() == Some("RUNTIME_READ_RETRY busy")),
            "{:?}",
            again.1
        );
        settle(Arc::clone(&cache)).await;
        // a recomputation that lands clears it
        let _ = cache
            .get(pool(), "t", "k", expired, || version(3, 0), refused, || 7)
            .await;
        settle(Arc::clone(&cache)).await;
        assert_eq!(cache.peek(&"k").map(|v| *v), Some(7));
        assert!(
            cache
                .slots
                .lock()
                .unwrap()
                .get("k")
                .unwrap()
                .failure
                .is_none()
        );
    }

    /// `get_lazy` reads the runner's markers only once the answer depends on them: inside
    /// `min_age` not at all (served current, as `get` would whatever they said); past it a moved
    /// marker serves the kept answer stale and recomputes, an unmoved one serves it current; an
    /// owner write inside `min_age` is still waited for — with the markers read for its version.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_runner_markers_are_read_only_when_the_answer_depends_on_them() {
        static PROBES: AtomicUsize = AtomicUsize::new(0);
        let cache: Arc<ReadCache<&'static str, u32>> = Arc::new(ReadCache::new(8));
        let ask = |freshness: Freshness, runner: i64, owner: i64, value: u32| {
            let cache = Arc::clone(&cache);
            async move {
                cache
                    .get_lazy(
                        pool(),
                        "t",
                        "k",
                        freshness,
                        move || vec![owner],
                        move || {
                            PROBES.fetch_add(1, Ordering::SeqCst);
                            vec![runner]
                        },
                        |_| None,
                        move || value,
                    )
                    .await
            }
        };
        let settle = |cache: Arc<ReadCache<&'static str, u32>>| async move {
            while cache
                .slots
                .lock()
                .unwrap()
                .get("k")
                .is_some_and(|s| s.flight.is_some())
            {
                tokio::task::yield_now().await;
            }
        };
        let calm = Freshness {
            min_age: Duration::from_secs(600),
            max_age: Duration::from_secs(900),
        };
        // nothing kept: the markers are read (the computation's version)
        let first = ask(calm, 1, 0, 1).await;
        assert_eq!((*first.0.ok().unwrap(), first.1), (1, Served::Computed));
        assert_eq!(PROBES.load(Ordering::SeqCst), 1);
        // inside min_age: current without a marker read, though they moved
        for _ in 0..20 {
            let kept = ask(calm, 9, 0, 2).await;
            assert_eq!((*kept.0.ok().unwrap(), kept.1), (1, Served::Fresh));
        }
        assert_eq!(PROBES.load(Ordering::SeqCst), 1);
        // past min_age with unmoved markers: read, and current
        let unmoved = ask(FRESH, 1, 0, 3).await;
        assert_eq!((*unmoved.0.ok().unwrap(), unmoved.1), (1, Served::Fresh));
        assert_eq!(PROBES.load(Ordering::SeqCst), 2);
        // past min_age with moved markers: the kept answer stale, one recomputation
        let moved = ask(FRESH, 2, 0, 4).await;
        assert_eq!(*moved.0.ok().unwrap(), 1);
        assert!(matches!(moved.1, Served::Stale(_)), "{:?}", moved.1);
        settle(Arc::clone(&cache)).await;
        assert_eq!(cache.peek(&"k").map(|v| *v), Some(4));
        let now_current = ask(FRESH, 2, 0, 5).await;
        assert_eq!(
            (*now_current.0.ok().unwrap(), now_current.1),
            (4, Served::Fresh)
        );
        // an owner write inside min_age is waited for, its version read whole
        let before = PROBES.load(Ordering::SeqCst);
        let owned = ask(calm, 2, 1, 6).await;
        assert_eq!((*owned.0.ok().unwrap(), owned.1), (6, Served::Computed));
        assert_eq!(PROBES.load(Ordering::SeqCst), before + 1);
        // past max_age even inside min_age: stale and recomputed (never served as current)
        let expired = Freshness {
            min_age: Duration::from_secs(600),
            max_age: Duration::ZERO,
        };
        let old = ask(expired, 2, 1, 7).await;
        assert_eq!(*old.0.ok().unwrap(), 6);
        assert!(matches!(old.1, Served::Stale(_)), "{:?}", old.1);
    }

    /// The owner's ledgers moved: the request waits for the recomputation and gets the new answer.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_owner_write_is_waited_for() {
        let cache: Arc<ReadCache<&'static str, u32>> = Arc::new(ReadCache::new(8));
        let _ = cache
            .get(pool(), "t", "k", FRESH, || version(1, 0), |_| None, || 1)
            .await;
        let (answer, served) = cache
            .get(pool(), "t", "k", FRESH, || version(1, 1), |_| None, || 2)
            .await;
        assert_eq!((*answer.ok().unwrap(), served), (2, Served::Computed));
    }

    /// An answer `keep` refuses (a busy database) reaches its request but is not kept: the next
    /// request computes again; the cache holds at most `cap` keys, the least asked going first.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_unkept_answer_is_recomputed_and_the_cap_holds() {
        let cache: Arc<ReadCache<u32, i32>> = Arc::new(ReadCache::new(2));
        let busy = cache
            .get(
                pool(),
                "t",
                1,
                FRESH,
                || version(1, 0),
                |v| (*v < 0).then(|| "busy".to_string()),
                || -1,
            )
            .await;
        assert_eq!(*busy.0.ok().unwrap(), -1);
        while cache
            .slots
            .lock()
            .unwrap()
            .get(&1)
            .is_some_and(|s| s.flight.is_some())
        {
            tokio::task::yield_now().await;
        }
        assert!(cache.peek(&1).is_none());
        let ok = cache
            .get(
                pool(),
                "t",
                1,
                FRESH,
                || version(1, 0),
                |v| (*v < 0).then(|| "busy".to_string()),
                || 5,
            )
            .await;
        assert_eq!((*ok.0.ok().unwrap(), ok.1), (5, Served::Computed));
        for key in 2..5 {
            let _ = cache
                .get(
                    pool(),
                    "t",
                    key,
                    FRESH,
                    || version(1, 0),
                    |_| None,
                    move || 0,
                )
                .await;
            while cache
                .slots
                .lock()
                .unwrap()
                .values()
                .any(|s| s.flight.is_some())
            {
                tokio::task::yield_now().await;
            }
        }
        assert!(cache.len() <= 2);
        assert!(cache.peek(&1).is_none());
    }
}
