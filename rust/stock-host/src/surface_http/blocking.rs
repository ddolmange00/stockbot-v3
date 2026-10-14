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

use std::fs::OpenOptions;
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, LazyLock, OnceLock};
use std::time::{Duration, Instant};

use axum::http::{HeaderValue, StatusCode, header};
use axum::response::Response;
use serde_json::{Value, json};
use tokio::sync::Semaphore;

use super::server::json_error;

/// A task that runs this long is written to the log with its route.
pub const SLOW: Duration = Duration::from_secs(10);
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
pub enum Denied {
    /// No permit came within the pool's wait.
    Busy(&'static Pool),
    /// The task panicked.
    Panicked,
}

impl Pool {
    fn new(name: &'static str, word: &'static str, size: usize, wait: Duration) -> Pool {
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

impl Denied {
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

/// Writes on request (POST): commands, analysis and report requests.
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
/// fails a request.
fn write_log(mut line: Value) {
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
}
