//! The writer lease's heartbeat, off the thread that writes.
//!
//! The service loop used to renew the lease inside [`super::HostService`]'s
//! guard, so the heartbeat ran only between two host calls. Anything that held
//! the loop longer than three heartbeat intervals — the Shadow runner's boot
//! over the full KR board, a heavy tick — aged a lease the process still held
//! and the next call fenced the writer (`LEASE_HEALTH_FAILED`, first real
//! cutover 2026-09-27). The keeper renews on its own thread and connection at
//! the policy's interval, whatever the loop is doing.
//!
//! It keeps every fencing rule the loop's heartbeat had
//! ([`stock_domain::sqlite::LeaseKeeper`]): the row must still name this role,
//! process and token and still be live, so a lease another writer took, a row
//! that was released, or one that already lapsed is never extended. That
//! refusal is terminal and the loop's next guard fences. A renewal the
//! database could not take (the loop holding a long write transaction) is
//! retried; if none lands for three intervals the guard fences on the age,
//! exactly as before.
//!
//! What the keeper does not change: a process whose loop is wedged keeps its
//! lease while it lives. It already kept the service directory's exclusive OS
//! lock (`HostService::open`), which no successor can pass either, so no
//! authority is added; the supervisor's health staleness is what judges a
//! wedged loop.
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use stock_domain::error::DomainError;
use stock_domain::sqlite::LeaseKeeper;

use super::{Clock, Time};

/// How soon a renewal the database refused for a transient reason (busy,
/// locked, I/O) is tried again. Well inside one heartbeat interval.
const RETRY: Duration = Duration::from_millis(250);

struct Shared {
    /// Monotonic instant (the service clock's frame) of the last renewal that
    /// committed.
    renewed_mono: AtomicI64,
    /// A renewal was refused for a reason no retry can cure: the lease is not
    /// ours, or it lapsed, or the clock refused it.
    lost: AtomicBool,
    stop: Mutex<bool>,
    wake: Condvar,
}

/// The running keeper of one service's lease.
pub(super) struct KeeperHandle {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

impl KeeperHandle {
    /// Starts renewing. `anchor` is the service's lease anchor and `clock` must
    /// sample the same monotonic frame as the service's own clock: every
    /// renewal stores the anchor's projection of the keeper's monotonic
    /// instant, the instant the service itself would have stored.
    pub(super) fn spawn(
        keeper: LeaseKeeper,
        mut clock: impl Clock + Send + 'static,
        anchor: Time,
        renewed_mono: i64,
    ) -> std::io::Result<Self> {
        let shared = Arc::new(Shared {
            renewed_mono: AtomicI64::new(renewed_mono),
            lost: AtomicBool::new(false),
            stop: Mutex::new(false),
            wake: Condvar::new(),
        });
        let interval = Duration::from_nanos(keeper.policy().heartbeat_ns().unsigned_abs());
        let thread = {
            let shared = Arc::clone(&shared);
            std::thread::Builder::new()
                .name("lease-keeper".to_owned())
                .spawn(move || run(&keeper, &mut clock, anchor, interval, &shared))?
        };
        Ok(Self {
            shared,
            thread: Some(thread),
        })
    }

    /// Monotonic instant of the last committed renewal.
    pub(super) fn renewed_mono(&self) -> i64 {
        self.shared.renewed_mono.load(Ordering::Acquire)
    }

    /// Whether a renewal was refused for good.
    pub(super) fn lost(&self) -> bool {
        self.shared.lost.load(Ordering::Acquire)
    }

    /// Stops renewing without waiting: at most the one renewal already under
    /// way may still commit, which moves the heartbeat once more — and only on
    /// a row that is still ours and live.
    pub(super) fn stop(&self) {
        if let Ok(mut stop) = self.shared.stop.lock() {
            *stop = true;
        }
        self.shared.wake.notify_all();
    }

    /// [`KeeperHandle::stop`], then waits for the thread: after this returns
    /// nothing renews the lease, in flight or not.
    pub(super) fn stop_and_join(&mut self) {
        self.stop();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for KeeperHandle {
    fn drop(&mut self) {
        // No join: dropping must not wait on a renewal's busy timeout.
        self.stop();
    }
}

fn run(
    keeper: &LeaseKeeper,
    clock: &mut impl Clock,
    anchor: Time,
    interval: Duration,
    shared: &Shared,
) {
    let mut wait = interval;
    loop {
        {
            let Ok(stop) = shared.stop.lock() else {
                return;
            };
            let Ok((stop, _)) = shared.wake.wait_timeout_while(stop, wait, |stop| !*stop) else {
                return;
            };
            if *stop {
                return;
            }
        }
        let Ok(now) = clock.sample() else {
            // No instant to renew at; the guard's age check judges the gap.
            wait = RETRY;
            continue;
        };
        let lease_ns = now
            .monotonic_ns
            .checked_sub(anchor.monotonic_ns)
            .and_then(|elapsed| anchor.unix_ns.checked_add(elapsed))
            .unwrap_or(i64::MAX);
        match keeper.renew_at(lease_ns) {
            Ok(()) => {
                shared
                    .renewed_mono
                    .fetch_max(now.monotonic_ns, Ordering::AcqRel);
                wait = interval;
            }
            Err(DomainError::LeaseLost | DomainError::SystemClock(_)) => {
                shared.lost.store(true, Ordering::Release);
                return;
            }
            Err(_) => wait = RETRY,
        }
    }
}
