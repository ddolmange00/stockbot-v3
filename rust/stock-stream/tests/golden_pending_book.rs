//! Golden: the pending-entry book poll (`stock_stream::pending_book`) against
//! a scripted quote API — no socket, no credential, no KIS endpoint.
//!
//! What is pinned: the targets are the `PENDING_ENTRY` claims the socket did
//! not take, nearest first, and nothing else — no runner demand (the desk's
//! claims alone) is no target and no call; a sweep takes each due target's
//! book with the tape's own TR and parser, emits a changed book, does not
//! restate an unchanged one and writes nothing for a failed call; and the run
//! polls each target once per period, a period that holds the poll to its
//! share of the pacer however many targets there are.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};
use stock_domain::instrument::InstrumentId;
use stock_domain::market::MarketId;
use stock_feed::alloc::{Demand, DemandReason, NO_URGENCY};
use stock_stream::config::SessionSpec;
use stock_stream::error::StreamError;
use stock_stream::hot::{HotConfig, HotSet};
use stock_stream::pending_book::{
    PENDING_BOOK_CALLS_PER_SEC, PENDING_BOOK_PERIOD, PendingBooks, pending_book_period,
    pending_book_targets, run,
};
use stock_stream::quotes::quotes_partition;
use stock_stream::rest::RestStats;
use stock_stream::tape::{KR_BOOK_PATH, KR_BOOK_TR, QuoteApi, TapeEvent, TapeTarget};
use tokio::sync::{mpsc, watch};

const SECOND: i64 = 1_000_000_000;
/// 2026-09-28 10:00:00 KST.
const T0: i64 = 1_790_557_200 * SECOND;

/// One call as the API saw it: path, TR and the query parameters.
type Call = (String, String, Vec<(String, String)>);

#[derive(Default)]
struct Script {
    answers: VecDeque<Result<Value, StreamError>>,
    /// Answered when the script is empty (the run tests' steady book).
    fallback: Option<Value>,
    now: i64,
    calls: Vec<Call>,
}

/// A scripted quote API shared with the test: answers in order (an `Err` is
/// a failed call), the clock 100 ms further a call.
#[derive(Clone)]
struct Scripted(Arc<Mutex<Script>>);

impl Scripted {
    fn new(answers: Vec<Result<Value, StreamError>>, fallback: Option<Value>) -> Scripted {
        Scripted(Arc::new(Mutex::new(Script {
            answers: answers.into(),
            fallback,
            now: T0,
            calls: Vec::new(),
        })))
    }

    fn calls(&self) -> Vec<Call> {
        self.0.lock().expect("script").calls.clone()
    }
}

impl QuoteApi for Scripted {
    fn get(
        &mut self,
        path: &str,
        tr_id: &str,
        params: &[(&str, &str)],
    ) -> impl std::future::Future<Output = Result<Value, StreamError>> + Send {
        let mut script = self.0.lock().expect("script");
        script.calls.push((
            path.to_string(),
            tr_id.to_string(),
            params
                .iter()
                .map(|(key, value)| ((*key).to_string(), (*value).to_string()))
                .collect(),
        ));
        script.now += SECOND / 10;
        let answer = match script.answers.pop_front() {
            Some(answer) => answer,
            None => script.fallback.clone().ok_or_else(|| StreamError::Rest {
                reason: "nothing scripted".to_string(),
            }),
        };
        std::future::ready(answer)
    }

    fn now_ns(&self) -> Result<i64, StreamError> {
        Ok(self.0.lock().expect("script").now)
    }

    fn stats(&self) -> RestStats {
        RestStats::default()
    }
}

/// An `FHKST01010200` answer: the top of book, accepted at `hhmmss`.
fn book(bid: u32, ask: u32, hhmmss: &str) -> Value {
    json!({"rt_cd": "0", "output1": {
        "bidp1": bid.to_string(), "askp1": ask.to_string(),
        "bidp_rsqn1": "40", "askp_rsqn1": "30",
        "aspr_acpt_hour": hhmmss
    }})
}

fn kr_session() -> SessionSpec {
    SessionSpec::resolve(MarketId::Kr, "2026-09-28", true, false).expect("session")
}

fn target(id: &str) -> TapeTarget {
    TapeTarget {
        instrument_id: id.to_string(),
        us_venue: None,
        ws_held: false,
        book_due: true,
        held_due: false,
        imminent: true,
    }
}

fn demand(id: &str, reason: DemandReason, urgency: u64, at: i64) -> Demand {
    Demand {
        instrument_id: InstrumentId::new(id).expect("id"),
        reason,
        strategy_id: Some("S04".to_string()),
        requested_at_ns: at,
        weight: 1,
        urgency,
    }
}

/// The collector's KR HOT set: trade + book = 2 wire units an instrument.
fn kr_hot(limit: usize) -> HotSet {
    HotSet::new(
        HotConfig {
            include_nxt: false,
            include_quote: true,
            ..HotConfig::kr()
        },
        limit,
        0,
    )
    .expect("hot set")
}

/// Six wire units = three instruments: the lot and the two nearest pending
/// entries take the socket; the third pending entry is the poll's one target,
/// while the near candidate and the desk claim the socket refused are not —
/// their entry is not being decided.
#[test]
fn the_targets_are_the_pending_entries_the_socket_did_not_take() {
    let mut hot = kr_hot(6);
    let demands = [
        demand("000100", DemandReason::EntryNearCandidate, 5, SECOND),
        demand("000200", DemandReason::PendingEntry, 300, SECOND),
        demand("000300", DemandReason::PendingEntry, 20, SECOND),
        demand("000400", DemandReason::OpenPosition, NO_URGENCY, SECOND),
        demand("000500", DemandReason::PendingEntry, 10, SECOND),
        demand("000600", DemandReason::OnDemandUi, NO_URGENCY, SECOND),
    ];
    let update = hot.apply(&demands, T0).expect("allocation");
    let granted: Vec<&str> = update
        .allocation
        .subscribed
        .iter()
        .map(|subscription| subscription.instrument_id.as_str())
        .collect();
    assert_eq!(granted, ["000400", "000500", "000300"]);
    assert_eq!(
        pending_book_targets(&hot, &demands, &update),
        vec![target("000200")]
    );

    // No runner demand: the desk's claims alone are never a target.
    let mut hot = kr_hot(2);
    let desk = [
        demand("000600", DemandReason::OnDemandUi, NO_URGENCY, SECOND),
        demand("000700", DemandReason::OnDemandUi, NO_URGENCY, SECOND),
    ];
    let update = hot.apply(&desk, T0).expect("allocation");
    assert!(pending_book_targets(&hot, &desk, &update).is_empty());
    let update = hot.apply(&[], T0).expect("allocation");
    assert!(pending_book_targets(&hot, &[], &update).is_empty());
}

/// One sweep: each due target's book with the tape's TR (`J`, the short
/// code), a changed book emitted into its partition, an unchanged one not
/// restated, a failed call no row — counted each.
#[tokio::test]
async fn a_sweep_emits_changed_books_only_and_a_failed_call_writes_nothing() {
    let mut api = Scripted::new(
        vec![
            Ok(book(1010, 1011, "100000")),
            Err(StreamError::Rest {
                reason: "FHKST01010200: HTTP 500".into(),
            }),
            Ok(book(1010, 1011, "100000")),
            Ok(book(2000, 2005, "095959")),
        ],
        None,
    );
    let mut books = PendingBooks::new(kr_session(), 16);
    let targets = vec![target("005930"), target("000660")];
    let units = books
        .sweep(&mut api, &targets, &targets)
        .await
        .expect("first sweep");
    let rows: Vec<_> = units.iter().flat_map(|unit| &unit.rows).collect();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].instrument_id, "005930");
    assert_eq!(
        units[0].partition,
        quotes_partition(MarketId::Kr, "2026-09-28", "005930", 16).expect("partition")
    );
    assert_eq!(
        rows[0].occurred_at_ns,
        kr_session().midnight_ns() + 10 * 3_600 * SECOND,
        "the book's own acceptance time, never the receipt"
    );
    assert_eq!(rows[0].pit_available_at_ns, T0 + SECOND / 10);

    let units = books
        .sweep(&mut api, &targets, &targets)
        .await
        .expect("second sweep");
    let rows: Vec<_> = units.iter().flat_map(|unit| &unit.rows).collect();
    assert_eq!(rows.len(), 1, "005930's book did not change: not restated");
    assert_eq!(rows[0].instrument_id, "000660");

    for call in api.calls() {
        assert_eq!(
            (call.0.as_str(), call.1.as_str()),
            (KR_BOOK_PATH, KR_BOOK_TR)
        );
        assert_eq!(
            call.2[0],
            ("FID_COND_MRKT_DIV_CODE".to_string(), "J".to_string())
        );
    }
    let view = books.view();
    assert_eq!(
        (
            view.targets,
            view.polls,
            view.books,
            view.unchanged,
            view.failed
        ),
        (2, 4, 2, 1, 1)
    );
    assert!(view.errors.is_empty(), "the last sweep failed nothing");
    assert_eq!(view.period_ms, 10_000);
}

/// The budget: a target is polled every 10 s while the targets are few, and
/// the period stretches with their number so the poll never averages more
/// than its two calls a second.
#[test]
fn the_period_holds_the_poll_to_its_share_of_the_pacer() {
    for targets in [1_usize, 5, 20, 21, 40, 137] {
        let period = pending_book_period(targets);
        assert!(period >= PENDING_BOOK_PERIOD);
        let rate = targets as f64 / period.as_secs_f64();
        assert!(
            rate <= f64::from(PENDING_BOOK_CALLS_PER_SEC),
            "{targets} targets at {period:?} = {rate}/s"
        );
    }
    assert_eq!(pending_book_period(137), Duration::from_secs(69));
}

/// Runs the poll over `plan` with a steady book until `events` sweeps were
/// reported, then stops it; returns the calls and the virtual instants of
/// the sweeps.
async fn run_for(plan: Vec<TapeTarget>, sweeps: usize) -> (Scripted, Vec<tokio::time::Instant>) {
    let api = Scripted::new(Vec::new(), Some(book(1010, 1011, "100000")));
    let (_plan_tx, plan_rx) = watch::channel(plan);
    let (events_tx, mut events) = mpsc::channel(64);
    let (shutdown, shutdown_rx) = watch::channel(false);
    let task = tokio::spawn(run(
        api.clone(),
        PendingBooks::new(kr_session(), 16),
        plan_rx,
        events_tx,
        shutdown_rx,
    ));
    let mut at = Vec::new();
    while at.len() < sweeps {
        match tokio::time::timeout(Duration::from_secs(600), events.recv()).await {
            Ok(Some(TapeEvent::PendingView(_))) => at.push(tokio::time::Instant::now()),
            Ok(Some(_)) => {}
            Ok(None) | Err(_) => break,
        }
    }
    shutdown.send(true).expect("running");
    task.await.expect("joined").expect("clean end");
    (api, at)
}

/// The run: with no target it makes no call at all (a collector without the
/// runner's pending entries spends nothing); with one it polls it at once and
/// then every 10 s; with forty, each sweep is spread over 20 s — two calls a
/// second.
#[tokio::test(start_paused = true)]
async fn the_run_polls_each_target_once_a_period_and_nothing_without_targets() {
    let (api, sweeps) = run_for(Vec::new(), 1).await;
    assert!(sweeps.is_empty());
    assert!(api.calls().is_empty(), "no target, no call");

    let (api, sweeps) = run_for(vec![target("005930")], 3).await;
    assert_eq!(api.calls().len(), 3);
    assert_eq!(sweeps[1] - sweeps[0], PENDING_BOOK_PERIOD);
    assert_eq!(sweeps[2] - sweeps[1], PENDING_BOOK_PERIOD);

    let many: Vec<TapeTarget> = (0..40)
        .map(|i| target(&format!("{:06}", 100 + i)))
        .collect();
    let (api, sweeps) = run_for(many, 2).await;
    assert_eq!(api.calls().len(), 80, "every target once a sweep");
    assert_eq!(sweeps[1] - sweeps[0], Duration::from_secs(20));
}
