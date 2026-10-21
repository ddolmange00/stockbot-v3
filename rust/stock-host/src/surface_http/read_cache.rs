//! The runner read models, kept between requests and recomputed only when the runner's stores
//! moved (FIX-1021 B1: "거의 모든 페이지가 응답이 없다", 2026-10-21).
//!
//! Every request-time runner read (`ui.runtime_portfolio.v1`, `ui.runtime_review.v1`,
//! `ui.alert_feed.v1`, `ui.lists.v1`, the paper pages, …) was computed afresh on every poll over a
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
//! - **Not replaced for `max_age`** (the key went unasked, or its recomputations failed or are
//!   slow) — the request starts the recomputation and waits for it up to `wait`; past that it
//!   gets the kept answer marked [`Served::Stale`] with its age and `waited`. On 2026-10-22 a
//!   request got a 19-minute-old portfolio with nothing saying so.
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
//! lands during a computation moves the version again. A key the desk has not asked for longest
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
    /// Older than this, an answer is recomputed even when no marker moved; not replaced for this
    /// long, the request waits for its recomputation (up to `wait`).
    pub max_age: Duration,
    /// How long a request waits for the recomputation of an answer not replaced for `max_age`
    /// before it is served the kept one, marked stale.
    pub wait: Duration,
}

/// Why a kept answer was served though it is not current.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Staleness {
    /// Since its computation started (the time its rows are as of).
    pub age: Duration,
    /// The request waited `Freshness::wait` for the recomputation, which did not land in time.
    pub waited: bool,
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
    /// When it was kept.
    landed: Instant,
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
    /// Wait for the recomputation up to `Freshness::wait`, else serve the kept answer stale.
    Bounded(watch::Receiver<Landed<V>>, Arc<V>, Staleness),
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
        let mut work = Some(work);
        loop {
            let step = self.step(pool, route, &key, &version, freshness, refused, &mut work);
            let (mut answer, own) = match step {
                Step::Answer(value, served) => return (Ok(value), served),
                Step::Wait(answer, own) => (answer, own),
                Step::Bounded(mut answer, kept, mut staleness) => {
                    let landed =
                        tokio::time::timeout(freshness.wait, answer.wait_for(Option::is_some))
                            .await;
                    match landed {
                        Ok(Ok(seen)) => match seen.clone() {
                            Some(Ok(value)) => match refused(&value) {
                                None => return (Ok(value), Served::Computed),
                                Some(why) => staleness.failure = Some(why),
                            },
                            Some(Err(denied)) => staleness.failure = Some(denied.reason()),
                            None => {}
                        },
                        // The flight's task went without an answer.
                        Ok(Err(_)) => {}
                        Err(_) => staleness.waited = true,
                    }
                    return (Ok(kept), Served::Stale(staleness));
                }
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
            let unreplaced = kept.landed.elapsed() >= freshness.max_age;
            if slot.flight.is_none()
                && let Some(work) = work.take()
            {
                slot.flight =
                    Some(self.start(pool, route, key.clone(), version.clone(), refused, work));
            }
            let staleness = Staleness {
                age,
                waited: false,
                failure: slot.failure.clone(),
            };
            if unreplaced && let Some(flight) = &slot.flight {
                return Step::Bounded(flight.answer.clone(), value, staleness);
            }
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
                        landed: Instant::now(),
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
        wait: Duration::from_secs(5),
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
            matches!(&served, Served::Stale(s) if !s.waited && s.failure.is_none()),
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

    /// An answer younger than `min_age` stands while the runner's markers move; one not replaced
    /// for `max_age` is recomputed even when none moved, and the request waits for it.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn min_and_max_age_bound_the_recomputations() {
        let cache: Arc<ReadCache<&'static str, u32>> = Arc::new(ReadCache::new(8));
        let calm = Freshness {
            min_age: Duration::from_secs(600),
            max_age: Duration::from_secs(900),
            wait: Duration::from_secs(5),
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
            wait: Duration::from_secs(5),
        };
        let old = cache
            .get(pool(), "t", "k", expired, || version(1, 0), |_| None, || 3)
            .await;
        assert_eq!((*old.0.ok().unwrap(), old.1), (3, Served::Computed));
    }

    /// 2026-10-22: a request got a 19-minute-old portfolio. An answer not replaced for `max_age`
    /// is not served at once: the request waits for its recomputation; one that does not land
    /// within `wait` gets the kept answer marked stale, with its age.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_old_answer_waits_for_its_recomputation_up_to_the_bound() {
        let cache: Arc<ReadCache<&'static str, u32>> = Arc::new(ReadCache::new(8));
        let short = Freshness {
            min_age: Duration::ZERO,
            max_age: Duration::from_millis(40),
            wait: Duration::from_secs(5),
        };
        let first = cache
            .get(pool(), "t", "k", short, || version(1, 0), |_| None, || 1)
            .await;
        assert_eq!((*first.0.ok().unwrap(), first.1), (1, Served::Computed));
        tokio::time::sleep(Duration::from_millis(60)).await;
        // the stores did not move, the answer is just old: the request gets the new one
        let fresh = cache
            .get(pool(), "t", "k", short, || version(1, 0), |_| None, || 2)
            .await;
        assert_eq!((*fresh.0.ok().unwrap(), fresh.1), (2, Served::Computed));
        tokio::time::sleep(Duration::from_millis(60)).await;
        let bounded = Freshness {
            wait: Duration::from_millis(50),
            ..short
        };
        let slow = cache
            .get(
                pool(),
                "t",
                "k",
                bounded,
                || version(1, 0),
                |_| None,
                || {
                    std::thread::sleep(Duration::from_millis(400));
                    3
                },
            )
            .await;
        assert_eq!(*slow.0.ok().unwrap(), 2);
        match slow.1 {
            Served::Stale(staleness) => {
                assert!(staleness.waited);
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
    /// says why until one lands; one waited for that fails says so at once.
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
        // an old answer whose awaited recomputation is refused: served stale with the reason
        let expired = Freshness {
            max_age: Duration::ZERO,
            ..FRESH
        };
        let waited = cache
            .get(pool(), "t", "k", expired, || version(3, 0), refused, || -2)
            .await;
        assert_eq!(*waited.0.ok().unwrap(), 1);
        assert!(
            matches!(&waited.1, Served::Stale(s)
                if !s.waited && s.failure.as_deref() == Some("RUNTIME_READ_RETRY busy")),
            "{:?}",
            waited.1
        );
        settle(Arc::clone(&cache)).await;
        // a recomputation that lands clears it
        let ok = cache
            .get(pool(), "t", "k", expired, || version(3, 0), refused, || 7)
            .await;
        assert_eq!((*ok.0.ok().unwrap(), ok.1), (7, Served::Computed));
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
