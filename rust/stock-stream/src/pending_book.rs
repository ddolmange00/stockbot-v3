//! Pending-entry books: a REST book every few seconds for each of the
//! runner's `PENDING_ENTRY` candidates the socket does not carry.
//!
//! ```text
//!  hot_demand.v1 (runtime) ─▶ collector: allocate ── PENDING_ENTRY claims the
//!                                │                    socket did not grant
//!                                ▼ watch (on change)
//!  pending_book::run ── each target every pending_book_period ── FHKST01010200 /
//!     │  (the tape's KisRest, shared: one pacer)                  HHDFS76200100
//!     ▼                                                                │
//!  TapeEvent::Rows (books only) ─▶ the session's one QuoteWriter ─▶ lake quotes/…
//! ```
//!
//! # Why
//!
//! The runner decides a ready candidate's entry at every view — each minute
//! of the tape — and sizes it only on a book at most `quote_max_age_ns`
//! (30 s) old (`stock_host` `composition/plan.rs`) — for a REST row, judged
//! from its receipt since the owner decision of 2026-10-08 (`stock_host`
//! `composition/quotes.rs`, "Which clock the age is judged on"); the
//! measurement below was taken on the book's own event time, before it. The socket's book is that fresh while the
//! instrument trades; the REST tape's book (`crate::tape`, "The REST book")
//! is taken once a quarter hour, so a candidate off the socket that triggers
//! at minute `k` of the quarter is sized on a book at least `k` minutes old
//! and refused `STALE`. Measured 2026-09-29/30 (KR, the instruments that
//! traded in each of the two minutes before the fetch): the socket's book was
//! over 30 s old at the quarter-hour plus 5 s in 1–4 % of cases, the REST
//! book at its own receipt in 7–8 %; at any later minute of the quarter the
//! REST book is over the tolerance by construction.
//!
//! The runner names the candidates whose entry it is deciding
//! (`PENDING_ENTRY`, `stock_host::composition::hot_set`, "Pending entries"),
//! and the allocator gives them the socket first after the open positions and
//! working orders. This module covers the ones that still did not fit.
//!
//! # What a row says — nothing invented
//!
//! A row is [`crate::tape::fetch_book`]'s: `occurred_at_ns` is the book's own
//! last change (`aspr_acpt_hour` / `dymd`+`dhms`), `available`/`ingested`
//! its receipt. Polling more often makes a changed book knowable sooner. A
//! book equal to the last one this poll emitted for the instrument
//! (`QuoteRow::same_book`, receipt aside) is not restated: the socket does not
//! restate an unchanged book either, and every emitted row costs its partition
//! a new generation. So a quiet book's freshness at the reader (its receipt,
//! owner decision 2026-10-08) is that of the poll that first returned it — a
//! re-poll that found it unchanged is not recorded and does not make it
//! younger.
//!
//! # Which instruments, how often, on what budget
//!
//! [`pending_book_targets`]: the session's demands whose strongest claim is
//! `PENDING_ENTRY` and that the allocation did not subscribe (refused or
//! cooled), with a wire identity (a US one with its venue), in the
//! allocator's order. Desk and operator claims are never `PENDING_ENTRY`, so
//! a collector without the runner's demand — the standalone desk collector,
//! or no `hot_demand.v1` — has no target and makes no call. Without
//! `--rest-tape` there is no REST client at all, and without `--quotes` no
//! quote writer (the tape takes no boundary book either): the poll does not
//! run.
//!
//! Each target is polled once every [`pending_book_period`]: [`PENDING_BOOK_PERIOD`]
//! (10 s), stretched to `ceil(targets / PENDING_BOOK_CALLS_PER_SEC)` seconds
//! when the targets are many, so this poll asks for at most
//! [`PENDING_BOOK_CALLS_PER_SEC`] (2) calls a second on average. A target new
//! to the set is polled at once. Only inside the regular session (the
//! planner refuses an entry outside it).
//!
//! The calls go through the tape's own client ([`crate::rest::SharedRest`]):
//! the one pacer at the tape's `rate_per_sec` (8/s in the deployment) bounds
//! the tape, the VI poll and this poll together — no new budget is opened:
//!
//! | spender (one quote app key, 20 calls/s summed over every process) | rate |
//! |---|---|
//! | this process's pacer: tape + VI poll + this poll | ≤ 8/s — VI ≤ 4/s, this poll ≤ 2/s, the tape the rest |
//! | the desk's live view (its own pacer) | ≤ 3/s |
//! | the Python data jobs, when they run | ≈ 14/s each (already over the key, absorbed by `EGW00201` back-off) |
//!
//! When the pacer is saturated (the quarter-hour boundary's book burst) the
//! calls queue and a book is fetched later; its event time is still its own.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use serde::Serialize;
use stock_domain::market::MarketId;
use stock_feed::alloc::{Demand, DemandReason};
use tokio::sync::{mpsc, watch};

use crate::config::SessionSpec;
use crate::error::StreamError;
use crate::hot::{HotSet, HotUpdate};
use crate::quotes::{QuoteCommitUnit, QuoteRow};
use crate::tape::{
    QuoteApi, TapeBatch, TapeEvent, TapeTarget, book_units, fetch_book, regular_hours,
};

/// The interval between two polls of one target when the targets are few.
pub const PENDING_BOOK_PERIOD: Duration = Duration::from_secs(10);

/// Calls a second this poll may spend on average (module doc, "budget"): a
/// quarter of the deployment's 8/s pacer.
pub const PENDING_BOOK_CALLS_PER_SEC: u32 = 2;

/// Errors kept in the view.
const MAX_ERRORS: usize = 5;

/// The interval between two polls of one target over `targets` instruments:
/// [`PENDING_BOOK_PERIOD`], or `ceil(targets / PENDING_BOOK_CALLS_PER_SEC)`
/// seconds when that is longer.
pub fn pending_book_period(targets: usize) -> Duration {
    let rate = u64::from(PENDING_BOOK_CALLS_PER_SEC.max(1));
    let targets = u64::try_from(targets).unwrap_or(u64::MAX);
    PENDING_BOOK_PERIOD.max(Duration::from_secs(targets.div_ceil(rate)))
}

/// The instruments to poll (module doc, "Which instruments"): every demand
/// whose strongest claim is `PENDING_ENTRY` and that `update` did not
/// subscribe, with a wire identity, in the allocator's order, each once.
pub fn pending_book_targets(
    hot: &HotSet,
    demands: &[Demand],
    update: &HotUpdate,
) -> Vec<TapeTarget> {
    let mut strongest: BTreeMap<&str, u8> = BTreeMap::new();
    for demand in demands {
        let rank = strongest
            .entry(demand.instrument_id.as_str())
            .or_insert(u8::MAX);
        *rank = (*rank).min(demand.reason.rank());
    }
    let granted: BTreeSet<&str> = update
        .allocation
        .subscribed
        .iter()
        .map(|subscription| subscription.instrument_id.as_str())
        .collect();
    let unsupported: BTreeSet<&str> = update
        .unsupported
        .iter()
        .map(|unsupported| unsupported.instrument_id.as_str())
        .collect();
    let mut order: Vec<(u64, i64, &str)> = demands
        .iter()
        .filter(|demand| demand.reason == DemandReason::PendingEntry)
        .filter(|demand| {
            let ticker = demand.instrument_id.as_str();
            strongest.get(ticker) == Some(&DemandReason::PendingEntry.rank())
                && !granted.contains(ticker)
                && !unsupported.contains(ticker)
        })
        .map(|demand| {
            (
                demand.urgency,
                demand.requested_at_ns,
                demand.instrument_id.as_str(),
            )
        })
        .collect();
    order.sort_unstable();
    let mut targets: Vec<TapeTarget> = Vec::new();
    for (_, _, ticker) in order {
        if targets.iter().any(|target| target.instrument_id == ticker) {
            continue;
        }
        let us_venue = hot.us_venue(ticker);
        if hot.market() == MarketId::Us && us_venue.is_none() {
            continue;
        }
        targets.push(TapeTarget {
            instrument_id: ticker.to_string(),
            us_venue,
            ws_held: false,
            book_due: true,
            held_due: false,
            imminent: true,
        });
    }
    targets
}

/// The poll's health, as the collector publishes it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct PendingBookView {
    /// Instruments in the current target set.
    pub targets: usize,
    /// Calls made, this session.
    pub polls: u64,
    /// Books emitted (changed since the last one emitted), this session.
    pub books: u64,
    /// Answers equal to the last book emitted, not restated.
    pub unchanged: u64,
    /// Answers without a usable event time (no row).
    pub without_time: u64,
    /// Failed calls (no row: the instrument's last book ages).
    pub failed: u64,
    /// The per-target interval in force, milliseconds.
    pub period_ms: u64,
    /// Up to five failing instruments with their error, safe to show.
    pub errors: Vec<String>,
}

/// The pending-entry book poll of one market session (module doc).
#[derive(Debug)]
pub struct PendingBooks {
    session: SessionSpec,
    buckets: u16,
    /// The last book emitted per instrument still targeted.
    last: BTreeMap<String, QuoteRow>,
    view: PendingBookView,
}

impl PendingBooks {
    /// A poll of `session`, writing into `buckets` bucket partitions.
    pub fn new(session: SessionSpec, buckets: u16) -> PendingBooks {
        PendingBooks {
            session,
            buckets,
            last: BTreeMap::new(),
            view: PendingBookView::default(),
        }
    }

    /// The session.
    pub const fn session(&self) -> &SessionSpec {
        &self.session
    }

    /// Health so far.
    pub fn view(&self) -> &PendingBookView {
        &self.view
    }

    /// One book of each of `due`, in order; the changed ones grouped into
    /// commit units. `targets` is the whole current set (the view's count and
    /// what the last-emitted memory keeps).
    ///
    /// # Errors
    ///
    /// Only a row that cannot be placed in a partition; a failed call is the
    /// instrument's, counted, and leaves no row.
    pub async fn sweep<A: QuoteApi>(
        &mut self,
        api: &mut A,
        targets: &[TapeTarget],
        due: &[TapeTarget],
    ) -> Result<Vec<QuoteCommitUnit>, StreamError> {
        self.last.retain(|instrument, _| {
            targets
                .iter()
                .any(|target| &target.instrument_id == instrument)
        });
        let mut errors: Vec<String> = Vec::new();
        let mut rows = Vec::new();
        for target in due {
            self.view.polls += 1;
            match fetch_book(api, &self.session, target).await {
                Ok(Some(row)) => {
                    let same = self
                        .last
                        .get(&target.instrument_id)
                        .is_some_and(|last| last.same_book(&row));
                    if same {
                        self.view.unchanged += 1;
                    } else {
                        self.view.books += 1;
                        self.last.insert(target.instrument_id.clone(), row.clone());
                        rows.push(row);
                    }
                }
                Ok(None) => self.view.without_time += 1,
                Err(error) => {
                    self.view.failed += 1;
                    tracing::warn!(
                        instrument = %target.instrument_id,
                        error = %error,
                        "pending-entry book poll failed"
                    );
                    if errors.len() < MAX_ERRORS {
                        errors.push(format!("{}: {error}", target.instrument_id));
                    }
                }
            }
        }
        if !due.is_empty() {
            self.view.errors = errors;
        }
        self.view.targets = targets.len();
        self.view.period_ms =
            u64::try_from(pending_book_period(targets.len()).as_millis()).unwrap_or(u64::MAX);
        book_units(&self.session, self.buckets, rows)
    }
}

/// The targets of `targets` not polled within `period` before `now`, in
/// order.
fn due_targets(
    targets: &[TapeTarget],
    polled: &BTreeMap<String, tokio::time::Instant>,
    period: Duration,
    now: tokio::time::Instant,
) -> Vec<TapeTarget> {
    targets
        .iter()
        .filter(|target| {
            polled
                .get(&target.instrument_id)
                .is_none_or(|at| now.saturating_duration_since(*at) >= period)
        })
        .cloned()
        .collect()
}

/// Runs the poll of `books`' session until its regular session ends or
/// `shutdown` turns true: each target of `plan` once per
/// [`pending_book_period`], a target new to the plan at once, nothing while
/// the plan is empty or outside the regular session. Books go to `events` as
/// a books-only [`TapeEvent::Rows`]; the view after each sweep as
/// [`TapeEvent::PendingView`].
///
/// # Errors
///
/// A clock that cannot be read, a row that cannot be placed, or the
/// collector gone; a failed call is never fatal.
pub async fn run<A: QuoteApi + Send>(
    mut api: A,
    mut books: PendingBooks,
    mut plan: watch::Receiver<Vec<TapeTarget>>,
    events: mpsc::Sender<TapeEvent>,
    mut shutdown: watch::Receiver<bool>,
) -> Result<(), StreamError> {
    let (open_ns, close_ns) = regular_hours(books.session());
    let mut polled: BTreeMap<String, tokio::time::Instant> = BTreeMap::new();
    loop {
        let now_ns = api.now_ns()?;
        if now_ns >= close_ns {
            return Ok(());
        }
        let targets = plan.borrow_and_update().clone();
        polled.retain(|instrument, _| {
            targets
                .iter()
                .any(|target| &target.instrument_id == instrument)
        });
        let period = pending_book_period(targets.len());
        let started = tokio::time::Instant::now();
        let due = due_targets(&targets, &polled, period, started);
        if now_ns >= open_ns && !due.is_empty() {
            let units = {
                let sweep = books.sweep(&mut api, &targets, &due);
                tokio::pin!(sweep);
                tokio::select! {
                    units = &mut sweep => units?,
                    changed = shutdown.changed() => {
                        if changed.is_err() || *shutdown.borrow() {
                            return Ok(());
                        }
                        sweep.await?
                    }
                }
            };
            for target in &due {
                polled.insert(target.instrument_id.clone(), started);
            }
            if !units.is_empty() {
                events
                    .send(TapeEvent::Rows(TapeBatch {
                        quotes: units,
                        ..TapeBatch::default()
                    }))
                    .await
                    .map_err(|_| StreamError::EventChannelClosed)?;
            }
            events
                .send(TapeEvent::PendingView(books.view().clone()))
                .await
                .map_err(|_| StreamError::EventChannelClosed)?;
        }
        // Until the open, the next due target, or the end of the session
        // while nothing is targeted — whichever comes first; a plan change
        // wakes it earlier.
        let until_close = Duration::from_nanos(u64::try_from(close_ns - now_ns).unwrap_or(0));
        let wait = if now_ns < open_ns {
            Duration::from_nanos(u64::try_from(open_ns - now_ns).unwrap_or(0))
        } else {
            let now = tokio::time::Instant::now();
            targets
                .iter()
                .map(|target| {
                    polled
                        .get(&target.instrument_id)
                        .map_or(Duration::ZERO, |at| {
                            period.saturating_sub(now.saturating_duration_since(*at))
                        })
                })
                .min()
                .unwrap_or(until_close)
        };
        tokio::select! {
            () = tokio::time::sleep(wait.min(until_close)) => {}
            changed = plan.changed() => {
                if changed.is_err() {
                    // The collector dropped the plan: the session is over.
                    return Ok(());
                }
            }
            changed = shutdown.changed() => {
                if changed.is_err() || *shutdown.borrow() {
                    return Ok(());
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_period_stretches_to_hold_the_budget() {
        assert_eq!(pending_book_period(0), PENDING_BOOK_PERIOD);
        assert_eq!(pending_book_period(20), PENDING_BOOK_PERIOD);
        assert_eq!(pending_book_period(21), Duration::from_secs(11));
        assert_eq!(pending_book_period(60), Duration::from_secs(30));
    }
}
