//! Request-time blocking work, bounded (lead 2026-10-15: the installed desk wedged overnight).
//!
//! The desk computes many reads on request — the runner's state models, the analysis pages, the
//! outlook, the session reports, the logos, the page's own files — each on tokio's blocking pool.
//! A browser gives up on a request after 10 s (`REQUEST_TIMEOUT_MS`) and polls again on its next
//! tick, but the blocking task of the request it dropped runs on to its end. Once a read path runs
//! past the client's patience, each poll leaves one more task running, the pool grows to tokio's
//! 512 threads, and every later request — the page shell `/` included — queues behind them,
//! unanswered. The installed desk at 01:15 2026-10-15 held 517 threads and answered nothing within
//! 40 s; after its restart `/api/v1/runtime/paper-accounts` and `/api/v1/runtime/review` each ran
//! past 30 s while it warmed (2.5 s once warm), which is how such a backlog starts.
//!
//! So every kind of request-time work takes a permit before its task starts and hands it back when
//! the task ends — not when the request is dropped, so an abandoned read still counts against its
//! pool — and a request that cannot get a permit within its pool's wait is refused
//! `503 DESK_BUSY` with `Retry-After`: the client's own retry rule backs off, and nothing queues
//! without bound. The page shell and its files have their own pool, so the desk always loads and
//! says it is busy instead of hanging. A task that runs past [`SLOW`], and a refusal (at most one a
//! minute a pool), is written to `data/state/logs/desk/serve-<KST date>.log` with its route, so the
//! path that filled a pool is named the next time.
//!
//! # The heavy pool and shared flights (desk saturation 2026-10-19)
//!
//! On 2026-10-19 the report data (`company_report_sections`, 17–27 s a call) and a herd of
//! identical `ui.lists.v1` reads (24 at once, each 12–30 s, all ending within the same 0.3 s) held
//! all 24 `reads` permits; the lists page then answered `DESK_BUSY` and showed "연결 안 됨". Two
//! rules since:
//!
//! - **The instrument page's heavy reads have their own pool** ([`heavy`]: the overview, the chart,
//!   the plan, the outlook and the report data) with a short wait, so they never hold a permit a
//!   light route (lists, runtime, alert feed, health) needs, and a full heavy pool answers
//!   `503 DESK_BUSY` within two seconds instead of queueing.
//! - **Identical concurrent requests share one computation** ([`Pool::run_shared`] over a
//!   [`Flights`] keyed by the normalized request): the first starts the work — detached from its
//!   request, so a client that gives up does not strand the others — and every request that
//!   arrives while it runs waits for that answer without taking a permit. A client retry of a
//!   slow read joins the running one instead of starting a second.

use std::collections::HashMap;
use std::fs::OpenOptions;
use std::hash::Hash;
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, LazyLock, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use axum::http::{HeaderValue, StatusCode, header};
use axum::response::Response;
use serde_json::{Map, Value, json};
use tokio::sync::{Semaphore, watch};

use super::server::json_error;

/// A task that runs this long is written to the log with its route.
pub const SLOW: Duration = Duration::from_secs(10);
/// A read traced by [`Parts`] that runs this long is written to the log with its parts.
pub const SLOW_PARTS: Duration = Duration::from_millis(1_000);
/// How long a refused client waits before asking again, seconds.
const RETRY_AFTER_S: &str = "5";

/// One kind of request-time work and its permits.
pub struct Pool {
    name: &'static str,
    word: &'static str,
    size: usize,
    wait: Duration,
    permits: Arc<Semaphore>,
    /// Unix seconds of the last refusal written to the log.
    busy_logged_s: AtomicI64,
}

/// Why the work gave no answer.
#[derive(Clone, Copy)]
pub enum Denied {
    /// No permit came within the pool's wait.
    Busy(&'static Pool),
    /// The task panicked.
    Panicked,
}

impl Pool {
    pub(crate) fn new(name: &'static str, word: &'static str, size: usize, wait: Duration) -> Pool {
        Pool {
            name,
            word,
            size,
            wait,
            permits: Arc::new(Semaphore::new(size)),
            busy_logged_s: AtomicI64::new(0),
        }
    }

    /// Runs `work` on the blocking pool once a permit is held; the permit goes back when `work`
    /// returns, whether or not anyone still waits for its answer. `route` names the work in the
    /// log.
    ///
    /// # Errors
    ///
    /// [`Denied::Busy`] when no permit came within the pool's wait; [`Denied::Panicked`] when the
    /// task panicked.
    pub async fn run<T, F>(&'static self, route: &'static str, work: F) -> Result<T, Denied>
    where
        F: FnOnce() -> T + Send + 'static,
        T: Send + 'static,
    {
        let permit = match tokio::time::timeout(
            self.wait,
            Arc::clone(&self.permits).acquire_owned(),
        )
        .await
        {
            Ok(Ok(permit)) => permit,
            _ => {
                self.note_busy(route);
                return Err(Denied::Busy(self));
            }
        };
        let pool = self.name;
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            let started = Instant::now();
            let out = work();
            let took = started.elapsed();
            if took >= SLOW {
                write_log(json!({
                    "event": "SLOW",
                    "pool": pool,
                    "route": route,
                    "ms": u64::try_from(took.as_millis()).unwrap_or(u64::MAX),
                }));
            }
            out
        })
        .await
        .map_err(|_| Denied::Panicked)
    }

    /// [`Pool::run`] shared by identical concurrent requests (module doc): the first request of
    /// `key` starts `work` on a detached task — its answer reaches the others even when its own
    /// client has gone — and a request of the same key that arrives before the work ends waits
    /// for that answer, without a permit, instead of computing it again. The key is let go when
    /// the work ends, so a later request computes afresh (nothing is kept here).
    ///
    /// # Errors
    ///
    /// As [`Pool::run`], the same for every request of the flight.
    pub async fn run_shared<K, T, F>(
        &'static self,
        flights: &'static Flights<K, T>,
        key: K,
        route: &'static str,
        work: F,
    ) -> Result<Arc<T>, Denied>
    where
        K: Eq + Hash + Clone + Send + 'static,
        T: Send + Sync + 'static,
        F: FnOnce() -> T + Send + 'static,
    {
        let mut answer = flights.join_or_start(key, |key| {
            let (tx, rx) = watch::channel(None);
            tokio::spawn(async move {
                // Let go of the key however the task ends (after the answer is sent).
                let _landing = Landing {
                    flights,
                    key: Some(key),
                };
                let out = self.run(route, work).await.map(Arc::new);
                tx.send_replace(Some(out));
            });
            rx
        });
        let shared = match answer.wait_for(Option::is_some).await {
            Ok(seen) => seen.clone(),
            Err(_) => None,
        };
        shared.unwrap_or(Err(Denied::Panicked))
    }

    /// Permits held now.
    pub fn in_use(&self) -> usize {
        self.size.saturating_sub(self.permits.available_permits())
    }

    fn note_busy(&self, route: &'static str) {
        let now_s = chrono::Utc::now().timestamp();
        let last = self.busy_logged_s.load(Ordering::Relaxed);
        if now_s.saturating_sub(last) < 60
            || self
                .busy_logged_s
                .compare_exchange(last, now_s, Ordering::Relaxed, Ordering::Relaxed)
                .is_err()
        {
            return;
        }
        write_log(json!({
            "event": "BUSY",
            "pool": self.name,
            "route": route,
            "permits": self.size,
            "in_use": self.in_use(),
        }));
    }
}

/// One flight's answer: none while the work runs.
type Answer<T> = Option<Result<Arc<T>, Denied>>;

/// The requests computing now, by key ([`Pool::run_shared`]): one entry per running work, let go
/// when it ends — never an answer kept past it.
pub struct Flights<K, T> {
    held: Mutex<HashMap<K, watch::Receiver<Answer<T>>>>,
}

impl<K: Eq + Hash + Clone, T> Flights<K, T> {
    /// No flight.
    pub fn new() -> Flights<K, T> {
        Flights {
            held: Mutex::new(HashMap::new()),
        }
    }

    /// Works running now.
    pub fn in_flight(&self) -> usize {
        self.held
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .len()
    }

    /// The running flight of `key`, or the one `start` starts. The lock is held while `start`
    /// runs, so a flight that ends at once is let go only after it was entered.
    fn join_or_start(
        &self,
        key: K,
        start: impl FnOnce(K) -> watch::Receiver<Answer<T>>,
    ) -> watch::Receiver<Answer<T>> {
        let mut held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(running) = held.get(&key) {
            return running.clone();
        }
        let started = start(key.clone());
        held.insert(key, started.clone());
        started
    }

    fn land(&self, key: &K) {
        self.held
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(key);
    }
}

impl<K: Eq + Hash + Clone, T> Default for Flights<K, T> {
    fn default() -> Flights<K, T> {
        Flights::new()
    }
}

/// Lets a flight's key go when its task ends, also by a panic.
struct Landing<K: Eq + Hash + Clone + 'static, T: 'static> {
    flights: &'static Flights<K, T>,
    key: Option<K>,
}

impl<K: Eq + Hash + Clone + 'static, T: 'static> Drop for Landing<K, T> {
    fn drop(&mut self) {
        if let Some(key) = self.key.take() {
            self.flights.land(&key);
        }
    }
}

impl Denied {
    /// The refusal as one Korean line (no code — the screen shows it, FIX-1025 E13), for a cache
    /// that keeps serving an older answer to say why its recomputation gave none (`read_cache`).
    pub fn reason(&self) -> String {
        match self {
            Denied::Busy(pool) => format!(
                "데스크 서버가 바쁨 — {} 작업 {}개가 모두 도는 중",
                pool.word, pool.size
            ),
            Denied::Panicked => "계산 작업이 중간에 실패함".to_string(),
        }
    }

    /// The answer to the client: `503 DESK_BUSY` with `Retry-After`, or `500 DESK_TASK_FAILED`.
    pub fn response(&self) -> Response {
        match self {
            Denied::Busy(pool) => {
                let mut response = json_error(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "DESK_BUSY",
                    &format!(
                        "데스크 서버가 바쁨 — {} 작업 {}개가 모두 도는 중, {RETRY_AFTER_S}초 뒤 다시",
                        pool.word, pool.size
                    ),
                );
                response
                    .headers_mut()
                    .insert(header::RETRY_AFTER, HeaderValue::from_static(RETRY_AFTER_S));
                response
            }
            Denied::Panicked => json_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "DESK_TASK_FAILED",
                "요청 작업이 중간에 실패함",
            ),
        }
    }
}

/// Reads computed on request (GET): the runner's state, analysis, outlook, reports, logos.
pub fn reads() -> &'static Pool {
    static POOL: LazyLock<Pool> =
        LazyLock::new(|| Pool::new("reads", "조회", 24, Duration::from_secs(3)));
    &POOL
}

/// The instrument page's heavy reads (module doc): the overview, the chart, the plan, the outlook
/// and the report data — apart from [`reads`], so a light route never waits behind them, and
/// refused within two seconds when every permit is held (no 20-second queue).
pub fn heavy() -> &'static Pool {
    static POOL: LazyLock<Pool> =
        LazyLock::new(|| Pool::new("heavy", "종목 화면 조회", 6, Duration::from_secs(2)));
    &POOL
}

/// Writes on request (POST): commands, analysis and report requests — and the command
/// surface's own GET (its controls come from the tick, `command::TickNow`), kept off [`reads`].
pub fn writes() -> &'static Pool {
    static POOL: LazyLock<Pool> =
        LazyLock::new(|| Pool::new("writes", "요청 처리", 4, Duration::from_secs(10)));
    &POOL
}

/// The page shell and its files, kept apart so the desk always loads.
pub fn assets() -> &'static Pool {
    static POOL: LazyLock<Pool> =
        LazyLock::new(|| Pool::new("assets", "화면 파일", 8, Duration::from_secs(10)));
    &POOL
}

static LOG_DIR: OnceLock<PathBuf> = OnceLock::new();

/// Where the slow-task and refusal lines go (`serve` start; unset = nowhere).
pub fn set_log_dir(dir: PathBuf) {
    let _ = LOG_DIR.set(dir);
}

/// Appends one JSON line to today's (KST) log; a failure to write is dropped — the log never
/// fails a request. Also the desk's once-a-minute `OPEN_CENSUS` sink (`crate::open_census`) and the tick's
/// `IMPORTER_GATE` line (`super::materializer`).
pub(crate) fn write_log(mut line: Value) {
    let Some(dir) = LOG_DIR.get() else {
        return;
    };
    let now = chrono::Utc::now();
    let kst = now + chrono::Duration::hours(9);
    if let Value::Object(map) = &mut line {
        map.insert("at".into(), Value::String(now.to_rfc3339()));
    }
    if std::fs::create_dir_all(dir).is_err() {
        return;
    }
    let path = dir.join(format!("serve-{}.log", kst.format("%Y-%m-%d")));
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(file, "{line}");
    }
}

/// Where one read's time went, part by part (lead 2026-10-22: the instrument page's plan, drawer,
/// overview, outlook and chart reads took 0.8–58 s on an idle machine, the same request fast on
/// one call and slow on the next, and the [`SLOW`] line names only the route). A read makes one
/// at its start, marks each step as it ends ([`Parts::mark`]: the time since the previous mark)
/// and notes what a step found ([`Parts::note`]: a cache hit, a section); when it is dropped — at
/// the read's end, an early return or a `?` alike — a read that took at least [`SLOW_PARTS`]
/// writes one `SLOW_PARTS` line with its route, its subject, the total, each part's milliseconds
/// (`order` = the parts in the order they ran; `rest` = after the last mark) and the notes. A fast
/// read writes nothing. Observation only: it reads the clock (`Instant`) and never changes,
/// delays or fails the read.
pub struct Parts {
    route: &'static str,
    subject: String,
    started: Instant,
    /// The previous mark (the start before the first).
    last: Instant,
    /// Each part's time, in the order first marked; a part marked again adds to its time.
    parts: Vec<(&'static str, Duration)>,
    /// What the steps found, by key (a key noted again keeps the last value).
    notes: Vec<(&'static str, Value)>,
}

impl Parts {
    /// Starts the clock of one read of `route` about `subject` (e.g. `US:AAPL`).
    pub fn new(route: &'static str, subject: String) -> Parts {
        let now = Instant::now();
        Parts {
            route,
            subject,
            started: now,
            last: now,
            parts: Vec::new(),
            notes: Vec::new(),
        }
    }

    /// Ends the part `part`: the time since the previous mark (or the start) is its time.
    pub fn mark(&mut self, part: &'static str) {
        let now = Instant::now();
        let took = now.saturating_duration_since(self.last);
        self.last = now;
        match self.parts.iter_mut().find(|(name, _)| *name == part) {
            Some((_, sum)) => *sum += took,
            None => self.parts.push((part, took)),
        }
    }

    /// Notes a fact of the read beside its parts (e.g. whether a cache answered).
    pub fn note(&mut self, key: &'static str, value: Value) {
        match self.notes.iter_mut().find(|(name, _)| *name == key) {
            Some((_, held)) => *held = value,
            None => self.notes.push((key, value)),
        }
    }

    /// The `SLOW_PARTS` line of the read so far, or `None` while it is under [`SLOW_PARTS`].
    fn line(&self) -> Option<Value> {
        let now = Instant::now();
        let total = now.saturating_duration_since(self.started);
        if total < SLOW_PARTS {
            return None;
        }
        let mut parts = Map::new();
        let mut order = Vec::with_capacity(self.parts.len() + 1);
        for (name, took) in &self.parts {
            parts.insert((*name).to_string(), json!(millis(*took)));
            order.push(json!(name));
        }
        parts.insert(
            "rest".to_string(),
            json!(millis(now.saturating_duration_since(self.last))),
        );
        order.push(json!("rest"));
        let notes: Map<String, Value> = self
            .notes
            .iter()
            .map(|(key, value)| ((*key).to_string(), value.clone()))
            .collect();
        Some(json!({
            "event": "SLOW_PARTS",
            "route": self.route,
            "subject": self.subject,
            "ms": millis(total),
            "parts": parts,
            "order": order,
            "notes": notes,
        }))
    }
}

impl Drop for Parts {
    fn drop(&mut self) {
        // Never write while a panic unwinds: the log must not turn a failed read into an abort.
        if std::thread::panicking() {
            return;
        }
        if let Some(line) = self.line() {
            write_log(line);
        }
    }
}

/// Whole milliseconds of `took`.
fn millis(took: Duration) -> u64 {
    u64::try_from(took.as_millis()).unwrap_or(u64::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A pool hands out its permits, refuses past them within its wait, and gets a permit back
    /// when the task ends — also when nobody awaits its answer any more.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_pool_refuses_past_its_permits_and_frees_them_when_the_work_ends() {
        static POOL: LazyLock<Pool> =
            LazyLock::new(|| Pool::new("test", "시험", 1, Duration::from_millis(50)));
        let (release, hold) = std::sync::mpsc::channel::<()>();
        let held = tokio::spawn(POOL.run("held", move || {
            let _ = hold.recv();
            7
        }));
        // Let the first task take the one permit.
        while POOL.in_use() == 0 {
            tokio::task::yield_now().await;
        }
        let refused = POOL.run("second", || 8).await;
        assert!(matches!(refused, Err(Denied::Busy(_))));
        assert_eq!(
            Denied::Busy(&POOL).response().status(),
            StatusCode::SERVICE_UNAVAILABLE
        );
        // The awaiting request goes away; the task still holds its permit until it ends.
        held.abort();
        assert_eq!(POOL.in_use(), 1);
        release.send(()).unwrap();
        while POOL.in_use() == 1 {
            tokio::task::yield_now().await;
        }
        assert!(matches!(POOL.run("third", || 9).await, Ok(9)));
    }

    /// Identical concurrent requests share one computation: the requests that arrive while it
    /// runs take no permit and get the same answer; the first request's client going away does
    /// not strand them; another key computes apart; after the work ends the key is let go and the
    /// next request computes afresh.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn identical_requests_share_one_computation() {
        use std::sync::atomic::AtomicUsize;
        static POOL: LazyLock<Pool> =
            LazyLock::new(|| Pool::new("flight", "시험", 2, Duration::from_millis(50)));
        static FLIGHTS: LazyLock<Flights<String, usize>> = LazyLock::new(Flights::new);
        static RUNS: AtomicUsize = AtomicUsize::new(0);
        let (release, hold) = std::sync::mpsc::channel::<()>();
        let first = tokio::spawn(POOL.run_shared(
            LazyLock::force(&FLIGHTS),
            "KR:005930".to_owned(),
            "t",
            move || {
                let _ = hold.recv();
                RUNS.fetch_add(1, Ordering::SeqCst) + 1
            },
        ));
        while POOL.in_use() == 0 {
            tokio::task::yield_now().await;
        }
        assert_eq!(FLIGHTS.in_flight(), 1);
        let joiners: Vec<_> = (0..5)
            .map(|_| {
                tokio::spawn(POOL.run_shared(
                    LazyLock::force(&FLIGHTS),
                    "KR:005930".to_owned(),
                    "t",
                    || RUNS.fetch_add(1, Ordering::SeqCst) + 100,
                ))
            })
            .collect();
        // The joiners hold no permit: the pool of two still has one free.
        tokio::time::sleep(Duration::from_millis(20)).await;
        assert_eq!(POOL.in_use(), 1);
        assert_eq!(FLIGHTS.in_flight(), 1);
        // Another key is its own computation.
        let other = POOL
            .run_shared(LazyLock::force(&FLIGHTS), "US:AAPL".to_owned(), "t", || 42)
            .await;
        assert!(matches!(other, Ok(ref v) if **v == 42));
        // The first request's client goes away; the work goes on and its answer reaches the rest.
        first.abort();
        release.send(()).unwrap();
        let mut answers = Vec::new();
        for joiner in joiners {
            answers.push(joiner.await.unwrap().ok().unwrap());
        }
        assert!(answers.iter().all(|v| **v == 1));
        assert!(answers.windows(2).all(|w| Arc::ptr_eq(&w[0], &w[1])));
        assert_eq!(RUNS.load(Ordering::SeqCst), 1);
        while FLIGHTS.in_flight() != 0 {
            tokio::task::yield_now().await;
        }
        // Nothing is kept past the work: the next request computes again.
        let again = POOL
            .run_shared(
                LazyLock::force(&FLIGHTS),
                "KR:005930".to_owned(),
                "t",
                || RUNS.fetch_add(1, Ordering::SeqCst) + 1,
            )
            .await;
        assert!(matches!(again, Ok(ref v) if **v == 2));
    }

    /// A flight refused for want of a permit is refused for every request of it, at once, and
    /// lets its key go.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_refused_flight_refuses_all_of_its_requests() {
        static POOL: LazyLock<Pool> =
            LazyLock::new(|| Pool::new("refuse", "시험", 1, Duration::from_millis(50)));
        static FLIGHTS: LazyLock<Flights<u8, u8>> = LazyLock::new(Flights::new);
        let (release, hold) = std::sync::mpsc::channel::<()>();
        let held = tokio::spawn(POOL.run("held", move || {
            let _ = hold.recv();
        }));
        while POOL.in_use() == 0 {
            tokio::task::yield_now().await;
        }
        let a = tokio::spawn(POOL.run_shared(LazyLock::force(&FLIGHTS), 1, "t", || 1));
        let b = tokio::spawn(POOL.run_shared(LazyLock::force(&FLIGHTS), 1, "t", || 2));
        assert!(matches!(a.await.unwrap(), Err(Denied::Busy(_))));
        assert!(matches!(b.await.unwrap(), Err(Denied::Busy(_))));
        while FLIGHTS.in_flight() != 0 {
            tokio::task::yield_now().await;
        }
        release.send(()).unwrap();
        held.await.unwrap().ok().unwrap();
        assert!(
            matches!(POOL.run_shared(LazyLock::force(&FLIGHTS), 1, "t", || 3).await, Ok(ref v) if **v == 3)
        );
    }

    /// A read's parts keep the order they were first marked, a part marked again adds to its
    /// time, a note keeps its last value; a read under [`SLOW_PARTS`] gives no line, one past it
    /// gives the `SLOW_PARTS` line with its route, subject, total, parts (`rest` last) and notes.
    #[test]
    fn parts_keep_their_order_and_only_a_slow_read_gives_a_line() {
        let mut parts = Parts::new("t", "US:AAPL".to_owned());
        parts.mark("load");
        parts.mark("bars");
        parts.mark("load");
        parts.note("bars_cache", json!("MISS"));
        parts.note("bars_cache", json!("HIT"));
        let names: Vec<&str> = parts.parts.iter().map(|(name, _)| *name).collect();
        assert_eq!(names, ["load", "bars"]);
        assert!(parts.line().is_none());
        // The same read, started two seconds ago (no sleep: the clock is set back).
        let ago = Instant::now()
            .checked_sub(Duration::from_secs(2))
            .expect("a clock two seconds back");
        parts.started = ago;
        parts.last = ago;
        let line = parts
            .line()
            .expect("a read past the threshold gives its line");
        assert_eq!(line["event"], "SLOW_PARTS");
        assert_eq!(line["route"], "t");
        assert_eq!(line["subject"], "US:AAPL");
        assert!(line["ms"].as_u64().is_some_and(|ms| ms >= 2_000));
        assert_eq!(line["order"], json!(["load", "bars", "rest"]));
        assert!(line["parts"]["rest"].as_u64().is_some_and(|ms| ms >= 2_000));
        assert!(line["parts"]["load"].is_u64());
        assert_eq!(line["notes"], json!({"bars_cache": "HIT"}));
        // Back under the threshold, so its drop writes nothing even where a test set a log.
        parts.started = Instant::now();
        assert!(parts.line().is_none());
    }

    /// The heavy pool is apart from the reads: with every heavy permit held, a heavy request is
    /// refused within about two seconds, and a light read still answers at once.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_full_heavy_pool_never_holds_up_a_light_read() {
        let (release, hold) = std::sync::mpsc::channel::<()>();
        let hold = Arc::new(Mutex::new(hold));
        let mut held = Vec::new();
        for _ in 0..heavy().size {
            let hold = Arc::clone(&hold);
            held.push(tokio::spawn(heavy().run("held", move || {
                let _ = hold.lock().unwrap_or_else(PoisonError::into_inner).recv();
            })));
        }
        while heavy().in_use() < heavy().size {
            tokio::task::yield_now().await;
        }
        let started = Instant::now();
        let light = reads().run("light", || 5).await;
        assert!(matches!(light, Ok(5)));
        assert!(started.elapsed() < Duration::from_millis(500));
        let started = Instant::now();
        let refused = heavy().run("heavy", || 6).await;
        assert!(matches!(refused, Err(Denied::Busy(pool)) if pool.name == "heavy"));
        assert!(started.elapsed() < Duration::from_secs(4));
        for _ in 0..heavy().size {
            release.send(()).unwrap();
        }
        for task in held {
            let _ = task.await;
        }
    }
}
