//! Golden: the VI poll (`stock_stream::vi`) against a scripted quote API — no
//! socket, no credential, no KIS endpoint.
//!
//! What is pinned: the legacy `_vi_active` rule over `vi_cls_code` /
//! `ovtm_vi_cls_code` (the Python branch table, `tests/unit/test_entry_confirm.py`)
//! outside the regular session, and `vi_cls_code` alone inside it (an
//! overtime code never holds a regular-session entry, both codes kept raw);
//! an `inquire-price` answer of the shape the 2026-06-01 paper probe read
//! (`tests/unit/test_stock_status.py`, the 005930 answer) becomes a row
//! received at its receipt; a sweep polls each target once and a failed call
//! writes no row; the targets are the KR lots, orders and ready candidates in
//! the allocator's order; the period stretches so the poll never asks for more
//! than its share of the pacer; and the rows commit as snapshots a restarted
//! writer continues.

mod common;

use std::collections::{BTreeMap, VecDeque};
use std::time::Duration;

use serde_json::{Value, json};
use stock_data::calendar::session::{LocalMinute, SessionHours};
use stock_domain::instrument::InstrumentId;
use stock_domain::market::MarketId;
use stock_feed::alloc::{Demand, DemandReason, NO_URGENCY};
use stock_stream::config::SessionSpec;
use stock_stream::error::StreamError;
use stock_stream::hot_demand::{PRIORITY_OBSERVING, PRIORITY_SCENARIO_READY};
use stock_stream::rest::RestStats;
use stock_stream::tape::{QuoteApi, TapeEvent};
use stock_stream::vi::{
    KR_PRICE_PATH, KR_PRICE_TR, VI_CALLS_PER_SEC, VI_MAX_AGE_NS, VI_POLL_PERIOD, VI_SOURCE_ID,
    VI_STATE_DATASET, VI_SWEEP_BUDGET, VI_SWEEP_CALLS, ViCommitUnit, ViObserved, ViPoll, ViRow,
    ViSessionPhase, ViTargets, ViWriter, kr_standard_phase, parse_kr_vi, parse_kr_vi_in,
    read_committed_vi, run as vi_run, vi_commit_units, vi_partition, vi_period, vi_session_phase,
    vi_state_of, vi_sweep_targets, vi_targets,
};
use tokio::sync::{mpsc, watch};

const SECOND: i64 = 1_000_000_000;
/// 2026-09-28 10:00:00 KST.
const T0: i64 = 1_790_557_200 * SECOND;

/// One call as the API saw it: path, TR and the query parameters.
type Call = (String, String, Vec<(String, String)>);

/// A scripted quote API: answers in order (an `Err` is a failed call), and
/// advances its clock 100 ms a call (`step`).
struct Scripted {
    answers: VecDeque<Result<Value, StreamError>>,
    now: i64,
    /// How far one call advances the clock.
    step: i64,
    calls: Vec<Call>,
    /// Per call, whether it was asked in a priority turn.
    priority: Vec<bool>,
}

impl Scripted {
    fn new(answers: impl IntoIterator<Item = Result<Value, StreamError>>) -> Scripted {
        Scripted {
            answers: answers.into_iter().collect(),
            now: T0,
            step: SECOND / 10,
            calls: Vec::new(),
            priority: Vec::new(),
        }
    }

    /// The same API answering one call every `step` ns — a shared client
    /// answering slower than the poll's share.
    fn answering_every(self, step: i64) -> Scripted {
        Scripted { step, ..self }
    }

    /// The instrument each call asked for, in order.
    fn asked(&self) -> Vec<&str> {
        self.calls
            .iter()
            .map(|(_, _, params)| params[1].1.as_str())
            .collect()
    }

    /// Records one call and takes its scripted answer.
    fn answer(
        &mut self,
        path: &str,
        tr_id: &str,
        params: &[(&str, &str)],
        priority: bool,
    ) -> Result<Value, StreamError> {
        self.priority.push(priority);
        self.calls.push((
            path.to_string(),
            tr_id.to_string(),
            params
                .iter()
                .map(|(key, value)| ((*key).to_string(), (*value).to_string()))
                .collect(),
        ));
        self.now += self.step;
        self.answers.pop_front().unwrap_or_else(|| {
            Err(StreamError::Rest {
                reason: "nothing scripted".to_string(),
            })
        })
    }
}

impl QuoteApi for Scripted {
    fn get(
        &mut self,
        path: &str,
        tr_id: &str,
        params: &[(&str, &str)],
    ) -> impl std::future::Future<Output = Result<Value, StreamError>> + Send {
        std::future::ready(self.answer(path, tr_id, params, false))
    }

    fn get_priority(
        &mut self,
        path: &str,
        tr_id: &str,
        params: &[(&str, &str)],
    ) -> impl std::future::Future<Output = Result<Value, StreamError>> + Send {
        std::future::ready(self.answer(path, tr_id, params, true))
    }

    fn now_ns(&self) -> Result<i64, StreamError> {
        Ok(self.now)
    }

    fn stats(&self) -> RestStats {
        RestStats::default()
    }
}

/// An `inquire-price` answer of the probe's shape (the 005930 answer of
/// 2026-06-01, `tests/unit/test_stock_status.py`), with the two VI codes as
/// given; `None` leaves the field out.
fn answer(vi: Option<&str>, ovtm: Option<&str>) -> Value {
    let mut output = json!({
        "iscd_stat_cls_code": "55",
        "mrkt_warn_cls_code": "00",
        "sltr_yn": "N",
        "temp_stop_yn": "N",
        "mang_issu_cls_code": "N",
        "ssts_yn": "Y",
        "short_over_yn": "N",
        "stck_prpr": "341250",
    });
    if let Some(vi) = vi {
        output["vi_cls_code"] = json!(vi);
    }
    if let Some(ovtm) = ovtm {
        output["ovtm_vi_cls_code"] = json!(ovtm);
    }
    json!({"rt_cd": "0", "msg_cd": "MCA00000", "msg1": "정상처리 되었습니다.", "output": output})
}

fn kr_session() -> SessionSpec {
    SessionSpec::resolve(MarketId::Kr, "2026-09-28", true, false).expect("session")
}

/// Outside the regular session, the legacy branch table
/// (`test_vi_parser_*`): `N` both = clear, a non-`N` regular or after-hours
/// code = in force, neither present or both blank = unknown (never clear), a
/// lowercase `n` = clear. Inside it, only `vi_cls_code` counts: an overtime
/// code neither holds (a non-`N` one) nor vouches (an `N` one with the
/// regular code missing — unknown, not clear).
#[test]
fn the_vi_rule_reads_the_codes_of_the_phase() {
    use ViObserved::{Active, Clear, Unreadable};
    // (vi, ovtm, outside the regular session, inside it)
    let cases = [
        (Some("N"), Some("N"), Clear, Clear),
        (Some("1"), Some("N"), Active, Active),
        (Some("N"), Some("2"), Active, Clear),
        (None, None, Unreadable, Unreadable),
        (Some(""), Some("  "), Unreadable, Unreadable),
        (Some("n"), None, Clear, Clear),
        (None, Some("N"), Clear, Unreadable),
        (None, Some("2"), Active, Unreadable),
        (Some("2"), Some("2"), Active, Active),
    ];
    for (vi, ovtm, outside, regular) in cases {
        assert_eq!(
            vi_state_of(vi, ovtm, ViSessionPhase::OutsideRegular),
            outside,
            "outside: {vi:?} / {ovtm:?}"
        );
        assert_eq!(
            vi_state_of(vi, ovtm, ViSessionPhase::Regular),
            regular,
            "regular: {vi:?} / {ovtm:?}"
        );
    }
}

/// The phase of an instant: the session's `[regular_open, session_complete)`
/// on a trading day is regular — 09:00:00 in, 15:29:59 in, 15:30:00 out,
/// 08:59:59 out, 17:31 (an after-market VI's hour) out; a dated late open
/// moves the boundary; a non-trading day is never regular. Without a session,
/// the KR standard hours of the instant's Seoul date.
#[test]
fn the_phase_is_the_sessions_regular_hours() {
    let session = kr_session();
    let at = |h: i64, m: i64, s: i64| session.midnight_ns() + ((h * 60 + m) * 60 + s) * SECOND;
    let cases = [
        ((8, 59, 59), ViSessionPhase::OutsideRegular),
        ((9, 0, 0), ViSessionPhase::Regular),
        ((10, 0, 0), ViSessionPhase::Regular),
        ((15, 29, 59), ViSessionPhase::Regular),
        ((15, 30, 0), ViSessionPhase::OutsideRegular),
        ((17, 31, 15), ViSessionPhase::OutsideRegular),
    ];
    for ((h, m, s), expected) in cases {
        assert_eq!(
            vi_session_phase(&session, at(h, m, s)),
            expected,
            "{h}:{m}:{s}"
        );
        assert_eq!(
            kr_standard_phase(at(h, m, s)).expect("phase"),
            expected,
            "{h}:{m}:{s}"
        );
    }
    assert_eq!(T0, at(10, 0, 0), "T0 is 10:00 KST");

    let late = SessionHours {
        open_auction: LocalMinute::new(9, 0).expect("minute"),
        regular_open: LocalMinute::new(10, 0).expect("minute"),
        close_auction: LocalMinute::new(16, 20).expect("minute"),
        session_complete: LocalMinute::new(16, 30).expect("minute"),
        after_hours: LocalMinute::new(16, 40).expect("minute"),
        ..session.hours()
    };
    let late_session = kr_session().with_session_hours(late).expect("hours");
    assert_eq!(
        vi_session_phase(&late_session, at(9, 30, 0)),
        ViSessionPhase::OutsideRegular
    );
    assert_eq!(
        vi_session_phase(&late_session, at(16, 0, 0)),
        ViSessionPhase::Regular
    );
    let holiday = SessionSpec::resolve(MarketId::Kr, "2026-09-28", false, false).expect("s");
    assert_eq!(
        vi_session_phase(&holiday, at(10, 0, 0)),
        ViSessionPhase::OutsideRegular
    );
}

/// The probe's answer is a clear row at its receipt; a non-`N` code is a row
/// in force; an answer without the fields (or without `output`) is an
/// unreadable row, written so the reader sees it answered and said nothing.
#[test]
fn an_inquire_price_answer_becomes_a_row_at_its_receipt() {
    let clear = parse_kr_vi(&answer(Some("N"), None), "005930", T0).expect("row");
    assert_eq!(
        clear,
        ViRow {
            instrument_id: "005930".into(),
            market: "KR".into(),
            ts_ns: T0,
            session_phase: ViSessionPhase::Regular,
            vi_cls_code: Some("N".into()),
            ovtm_vi_cls_code: None,
            stck_prpr: Some("341250".into()),
            stck_sdpr: None,
            stck_mxpr: None,
            stck_llam: None,
            state: ViObserved::Clear,
            pit_available_at_ns: T0,
            ingested_at_ns: T0,
            source_id: VI_SOURCE_ID.into(),
            revision: 0,
        }
    );
    let active = parse_kr_vi(&answer(Some(" 1 "), Some("N")), "005930", T0).expect("row");
    assert_eq!(active.state, ViObserved::Active);
    assert_eq!(active.vi_cls_code.as_deref(), Some("1"), "kept, trimmed");
    let silent = parse_kr_vi(&answer(None, None), "005930", T0).expect("row");
    assert_eq!(silent.state, ViObserved::Unreadable);
    let empty = parse_kr_vi(&json!({"rt_cd": "0"}), "005930", T0).expect("row");
    assert_eq!(empty.state, ViObserved::Unreadable);

    // The row contract: a state the codes do not say is refused.
    let lying = ViRow {
        state: ViObserved::Clear,
        ..active.clone()
    };
    assert!(lying.check().is_err());

    // An after-market code in a 10:00 answer: kept raw, not counted.
    let overtime = parse_kr_vi(&answer(Some("N"), Some("2")), "005930", T0).expect("row");
    assert_eq!(
        (
            overtime.session_phase,
            overtime.state,
            overtime.ovtm_vi_cls_code.as_deref()
        ),
        (ViSessionPhase::Regular, ViObserved::Clear, Some("2"))
    );
    // The same answer at 17:31 counts it, as the legacy rule did.
    let evening = T0 + (7 * 3600 + 31 * 60) * SECOND;
    let after = parse_kr_vi(&answer(Some("N"), Some("2")), "005930", evening).expect("row");
    assert_eq!(
        (after.session_phase, after.state),
        (ViSessionPhase::OutsideRegular, ViObserved::Active)
    );
    // The phase is the row's: a regular verdict stamped outside is refused,
    // and the explicit-phase parser is what the sweep calls.
    let misplaced = ViRow {
        session_phase: ViSessionPhase::OutsideRegular,
        ..overtime.clone()
    };
    assert!(misplaced.check().is_err());
    assert_eq!(
        parse_kr_vi_in(
            &answer(Some("N"), Some("2")),
            "005930",
            T0,
            ViSessionPhase::OutsideRegular
        )
        .expect("row")
        .state,
        ViObserved::Active
    );
    // The price is kept verbatim (trimmed) — or absent, never invented.
    let mut priced = answer(Some("N"), None);
    priced["output"]["stck_prpr"] = json!(" 70100 ");
    assert_eq!(
        parse_kr_vi(&priced, "005930", T0)
            .expect("row")
            .stck_prpr
            .as_deref(),
        Some("70100")
    );
    priced["output"]["stck_prpr"] = json!(70100);
    assert_eq!(
        parse_kr_vi(&priced, "005930", T0).expect("row").stck_prpr,
        None
    );
    let blank = ViRow {
        stck_prpr: Some(" 1 ".into()),
        ..clear.clone()
    };
    assert!(blank.check().is_err());
    let us = ViRow {
        market: "US".into(),
        ..clear
    };
    assert!(us.check().is_err(), "VI is a KRX state");
}

/// One sweep polls every target once with `inquire-price` (`J`, the short
/// code); a failed call writes no row and is counted with its error, and the
/// sweep goes on; the rows are grouped into the instruments' partitions.
#[tokio::test]
async fn a_sweep_polls_each_target_once_and_a_failed_call_writes_no_row() {
    let mut api = Scripted::new([
        Ok(answer(Some("N"), Some("N"))),
        Err(StreamError::Rest {
            reason: "FHKST01010100: HTTP 500 rt_cd=- msg_cd=-".into(),
        }),
        Ok(answer(Some("2"), Some("N"))),
        Ok(answer(Some("N"), Some("1"))),
    ]);
    let mut poll = ViPoll::new(kr_session(), 16);
    let targets = vec![
        "005930".to_string(),
        "000660".into(),
        "035720".into(),
        "051910".into(),
    ];
    let units = poll
        .sweep(&mut api, &ViTargets::unprotected(targets.clone()))
        .await
        .expect("sweep");

    assert_eq!(api.calls.len(), 4);
    for (call, ticker) in api.calls.iter().zip(&targets) {
        assert_eq!(call.0, KR_PRICE_PATH);
        assert_eq!(call.1, KR_PRICE_TR);
        assert_eq!(
            call.2,
            vec![
                ("FID_COND_MRKT_DIV_CODE".to_string(), "J".to_string()),
                ("FID_INPUT_ISCD".to_string(), ticker.clone()),
            ]
        );
    }
    let rows: Vec<&ViRow> = units.iter().flat_map(|unit| &unit.rows).collect();
    let mut states: Vec<(&str, ViObserved, i64)> = rows
        .iter()
        .map(|row| (row.instrument_id.as_str(), row.state, row.ts_ns))
        .collect();
    states.sort();
    assert_eq!(
        states,
        [
            ("005930", ViObserved::Clear, T0 + SECOND / 10),
            ("035720", ViObserved::Active, T0 + 3 * SECOND / 10),
            ("051910", ViObserved::Clear, T0 + 4 * SECOND / 10),
        ],
        "the failed 000660 has no row: its last row ages; 051910's overtime code \
         does not hold a 10:00 answer"
    );
    for row in &rows {
        assert_eq!(row.session_phase, ViSessionPhase::Regular);
    }
    assert!(
        rows.iter()
            .any(|row| row.ovtm_vi_cls_code.as_deref() == Some("1")),
        "kept raw"
    );
    for unit in &units {
        for row in &unit.rows {
            assert_eq!(
                unit.partition,
                vi_partition(MarketId::Kr, "2026-09-28", &row.instrument_id, 16).expect("p")
            );
        }
        assert!(
            unit.partition
                .starts_with("market=KR/tf=S1/date=2026-09-28/bucket=")
        );
    }
    let view = poll.view();
    assert_eq!(
        (
            view.targets,
            view.polls,
            view.failed,
            view.active,
            view.sweeps
        ),
        (4, 3, 1, 1, 1)
    );
    assert_eq!(view.errors.len(), 1);
    assert!(view.errors[0].starts_with("000660: "));
    assert_eq!(view.period_ms, 10_000);
}

/// Fifty targets: 32 at the head, 8 of the 18 behind it a sweep.
fn fifty() -> Vec<String> {
    (0..50).map(|i| format!("{:06}", 100 + i)).collect()
}

fn ids(units: &[ViCommitUnit]) -> Vec<String> {
    let mut ids: Vec<String> = units
        .iter()
        .flat_map(|unit| unit.rows.iter().map(|row| row.instrument_id.clone()))
        .collect();
    ids.sort();
    ids
}

/// The head is handed over as soon as it has answered, asked in the shared
/// client's priority turns; the tail is asked in normal turns and its rows ride
/// the next head's hand-over; what is held at the end is handed over then.
#[tokio::test]
async fn the_head_is_handed_over_first_and_the_tail_rides_the_next_head() {
    let targets = fifty();
    let plan = ViTargets::unprotected(targets.clone());
    let mut api = Scripted::new((0..80).map(|_| Ok(answer(Some("N"), Some("N")))));
    let mut poll = ViPoll::new(kr_session(), 16);

    let head = poll.sweep_head(&mut api, &plan).await.expect("head");
    assert_eq!(
        ids(&head),
        targets[..32],
        "the head alone, before the tail is asked"
    );
    assert_eq!(api.calls.len(), 32);
    assert!(
        api.priority.iter().all(|priority| *priority),
        "the head's turns are priority"
    );
    assert_eq!(poll.view().head_ms, 3_200, "32 calls of 100 ms");

    poll.sweep_tail(&mut api).await.expect("tail");
    assert_eq!(api.calls.len(), 40);
    assert!(
        api.priority[32..].iter().all(|priority| !priority),
        "the tail's are normal"
    );
    let view = poll.view();
    assert_eq!(
        (view.sweeps, view.head, view.tail, view.polled),
        (1, 32, 18, 40)
    );
    assert_eq!(view.last_sweep_ms, 4_000);

    // The next head hands over its own rows and the tail the last sweep held.
    let next = poll.sweep_head(&mut api, &plan).await.expect("head 2");
    let mut want: Vec<String> = targets[..40].to_vec();
    want.sort();
    assert_eq!(ids(&next), want);
    let tail_rows: Vec<i64> = next
        .iter()
        .flat_map(|unit| &unit.rows)
        .filter(|row| targets[32..40].contains(&row.instrument_id))
        .map(|row| row.ts_ns)
        .collect();
    assert!(
        tail_rows.iter().all(|ts| *ts <= T0 + 40 * SECOND / 10),
        "the held rows keep their own receipt"
    );
    poll.sweep_tail(&mut api).await.expect("tail 2");
    assert_eq!(ids(&poll.take_held().expect("held")), targets[40..48]);
    assert!(poll.take_held().expect("empty").is_empty());
    // A whole sweep returns every row it answered.
    let mut api = Scripted::new((0..40).map(|_| Ok(answer(Some("N"), Some("N")))));
    let mut poll = ViPoll::new(kr_session(), 16);
    let all = poll.sweep(&mut api, &plan).await.expect("sweep");
    assert_eq!(ids(&all).len(), 40);
}

/// The poll's run hands the head over, then the health, and on a stop the
/// tail rows it still holds — nothing answered is lost.
#[tokio::test(start_paused = true)]
async fn a_stop_hands_over_the_held_tail() {
    let targets = fifty();
    let api = Scripted::new((0..40).map(|_| Ok(answer(Some("N"), Some("N")))));
    let (events_tx, mut events) = mpsc::channel(16);
    let (_plan, plan) = watch::channel(ViTargets::unprotected(targets.clone()));
    let (stop, stop_rx) = watch::channel(false);
    let task = tokio::spawn(vi_run(
        api,
        ViPoll::new(kr_session(), 16),
        plan,
        events_tx,
        stop_rx,
    ));
    match events.recv().await {
        Some(TapeEvent::Vi(units)) => assert_eq!(ids(&units), targets[..32]),
        other => panic!("first the head: {other:?}"),
    }
    match events.recv().await {
        Some(TapeEvent::ViView(view)) => {
            assert_eq!((view.head, view.polled, view.head_ms), (32, 40, 3_200));
        }
        other => panic!("then the health: {other:?}"),
    }
    stop.send(true).expect("stop");
    match events.recv().await {
        Some(TapeEvent::Vi(units)) => assert_eq!(ids(&units), targets[32..40]),
        other => panic!("the held tail on the stop: {other:?}"),
    }
    assert!(events.recv().await.is_none(), "and nothing after");
    task.await.expect("join").expect("run");
}

fn demand(id: &str, reason: DemandReason, urgency: u64, at: i64) -> Demand {
    Demand {
        instrument_id: InstrumentId::new(id).expect("id"),
        reason,
        strategy_id: Some("S04".to_string()),
        requested_at_ns: at,
        weight: 1,
        urgency,
        socket: true,
    }
}

/// The poll follows the runner's claims that hold or can take new risk: lots,
/// orders and candidates whose scenario is ready — not an observing candidate,
/// not a claim without a readiness tier, not the desk's or an operator's; in
/// the allocator's order, each once; and nothing outside KR.
#[test]
fn vi_targets_are_the_kr_lots_orders_and_ready_candidates() {
    // The word as `HotDemandEntry::urgency` writes it: the tier in the top byte, the proximity
    // below it (the old `<< 32` layout let this test pass while the producer's tier was missed).
    let ready = |distance: u64| {
        (u64::from(PRIORITY_SCENARIO_READY) << 56)
            | (distance << stock_stream::hot_demand::URGENCY_PROXIMITY_SHIFT)
    };
    let observing = u64::from(PRIORITY_OBSERVING) << 56;
    let demands = [
        demand(
            "000100",
            DemandReason::EntryNearCandidate,
            ready(40),
            SECOND,
        ),
        demand(
            "000200",
            DemandReason::EntryNearCandidate,
            observing,
            SECOND,
        ),
        demand("000300", DemandReason::OpenPosition, NO_URGENCY, 3 * SECOND),
        demand("000400", DemandReason::PendingOrder, NO_URGENCY, 2 * SECOND),
        demand(
            "000500",
            DemandReason::EntryNearCandidate,
            ready(5),
            2 * SECOND,
        ),
        demand(
            "000600",
            DemandReason::EntryNearCandidate,
            NO_URGENCY,
            SECOND,
        ),
        demand("000700", DemandReason::OnDemandUi, NO_URGENCY, SECOND),
        // The desk's claim on an instrument nobody else claims.
        demand("000800", DemandReason::OpenPosition, NO_URGENCY, SECOND),
        // A second claim of a lot already listed.
        demand("000300", DemandReason::PendingOrder, NO_URGENCY, SECOND),
        // FIX-1021 §2-5: a ready candidate 1.5 ATR from its line has no socket, and is swept
        // after the nearer ones — the socket's distance order — not left out.
        Demand {
            socket: false,
            ..demand(
                "000900",
                DemandReason::EntryNearCandidate,
                ready(1_500),
                SECOND / 2,
            )
        },
    ];
    let targets = vi_targets(MarketId::Kr, &demands, &[7]);
    assert_eq!(
        targets.instruments,
        ["000300", "000400", "000500", "000100", "000900"]
    );
    assert_eq!(
        targets.protected, 1,
        "the lot in front; the working order right after it, inside the budget"
    );
    assert!(vi_targets(MarketId::Us, &demands, &[]).is_empty());
}

/// The period stays 10 s whatever the targets: a sweep asks at most 40 calls
/// (the VI share, 4/s), so a head target is never older than the reader's age
/// cap (three periods); before C1-3 the period stretched to targets / 4 s and
/// past 120 targets every reading was stale.
#[test]
fn the_period_holds_the_vi_share_and_never_stretches() {
    assert_eq!(VI_POLL_PERIOD, Duration::from_secs(10));
    assert_eq!(VI_CALLS_PER_SEC, 4);
    assert_eq!(VI_SWEEP_CALLS, 40);
    for targets in [0, 40, 41, 120, 500] {
        assert_eq!(vi_period(targets), Duration::from_secs(10), "{targets}");
    }
    assert_eq!(VI_MAX_AGE_NS, 30 * SECOND);
    assert_eq!(VI_SWEEP_BUDGET, Duration::from_secs(15));
    assert_eq!(
        i64::try_from(VI_SWEEP_BUDGET.as_nanos()).expect("ns") * 2,
        VI_MAX_AGE_NS,
        "half the reader's age cap"
    );
}

/// Past 40 targets a sweep polls the 32 at the head every time and 8 of the
/// tail by staleness (C1-3, lead 46 2026-10-13): a tail target never polled
/// comes first, then the one polled longest ago.
#[test]
fn a_sweep_past_the_share_polls_the_head_and_rotates_the_tail() {
    let targets: Vec<String> = (0..50).map(|i| format!("{:06}", 100 + i)).collect();
    let few = ViTargets::unprotected(targets[..40].to_vec());
    let plan = vi_sweep_targets(&few, &BTreeMap::new());
    assert_eq!(
        (plan.chosen.len(), plan.protected, plan.head, plan.tail),
        (40, 0, 40, 0)
    );

    let all = ViTargets::unprotected(targets.clone());
    let plan = vi_sweep_targets(&all, &BTreeMap::new());
    assert_eq!((plan.chosen.len(), plan.head, plan.tail), (40, 32, 18));
    assert_eq!(plan.chosen[..32], targets[..32]);
    assert_eq!(plan.chosen[32..], targets[32..40], "never polled: in order");
    // The first eight of the tail were polled; the next sweep takes the other ten's first eight.
    let polled_at: BTreeMap<String, i64> = targets[32..40]
        .iter()
        .map(|instrument| (instrument.clone(), SECOND))
        .collect();
    let next = vi_sweep_targets(&all, &polled_at);
    assert_eq!(next.chosen[32..], targets[40..48]);
}

/// The lots and working orders open every sweep's choice however recently they were
/// polled, and the rest of the head follows least recently polled first — the names a
/// budget-cut sweep left go before the ones it reached; more protected names than a
/// sweep's calls take every call.
#[test]
fn a_sweeps_choice_opens_with_the_protected_names() {
    let targets: Vec<String> = (0..50).map(|i| format!("{:06}", 100 + i)).collect();
    let three = ViTargets {
        instruments: targets.clone(),
        protected: 3,
    };
    let plan = vi_sweep_targets(&three, &BTreeMap::new());
    assert_eq!(
        (plan.chosen.len(), plan.protected, plan.head, plan.tail),
        (40, 3, 32, 18)
    );
    assert_eq!(plan.chosen[..32], targets[..32]);

    // The last sweep asked the protected names and the head up to 019 at 2 s; 020..031 were
    // asked at 1 s, the sweep before.
    let polled_at: BTreeMap<String, i64> = targets[..20]
        .iter()
        .map(|instrument| (instrument.clone(), 2 * SECOND))
        .chain(
            targets[20..32]
                .iter()
                .map(|instrument| (instrument.clone(), SECOND)),
        )
        .collect();
    let plan = vi_sweep_targets(&three, &polled_at);
    assert_eq!(plan.chosen[..3], targets[..3], "the protected names first");
    assert_eq!(
        plan.chosen[3..15],
        targets[20..32],
        "then the head names left"
    );
    assert_eq!(plan.chosen[15..32], targets[3..20]);
    assert_eq!(plan.chosen[32..], targets[32..40]);

    let crowded = ViTargets {
        instruments: targets.clone(),
        protected: 45,
    };
    let plan = vi_sweep_targets(&crowded, &BTreeMap::new());
    assert_eq!(
        (plan.chosen.len(), plan.protected, plan.head, plan.tail),
        (40, 40, 40, 5)
    );
    assert_eq!(plan.chosen, targets[..40]);
}

/// 2026-11-02: the shared client answered the poll about once every 1.5 s, a 40-call
/// sweep took a minute and a held name's row was older than the reader's 30 s most of
/// the session. The held and working names are asked first and handed over at once; past
/// them a sweep asks only inside its 15 s budget, so the next sweep — the protected names
/// again — comes 15 s later, and the head names it did not reach open the next one.
#[tokio::test]
async fn a_slow_sweep_asks_the_protected_names_first_and_ends_at_its_budget() {
    let targets: Vec<String> = (0..50).map(|i| format!("{:06}", 100 + i)).collect();
    let plan = ViTargets {
        instruments: targets.clone(),
        protected: 2,
    };
    let mut api = Scripted::new((0..40).map(|_| Ok(answer(Some("N"), Some("N")))))
        .answering_every(3 * SECOND / 2);
    let mut poll = ViPoll::new(kr_session(), 16);

    let protected = poll
        .sweep_protected(&mut api, &plan)
        .await
        .expect("protected");
    assert_eq!(
        api.asked(),
        ["000100", "000101"],
        "the protected names first"
    );
    assert!(api.priority.iter().all(|priority| *priority));
    assert_eq!(ids(&protected), targets[..2], "handed over at once");

    let head = poll.sweep_head(&mut api, &plan).await.expect("head");
    assert_eq!(
        ids(&head),
        targets[2..10],
        "asked while inside 15 s: 3 s of protected names, then 8 of 1.5 s"
    );
    poll.sweep_tail(&mut api).await.expect("tail");
    assert_eq!(api.calls.len(), 10, "past the budget the tail asks nothing");
    let view = poll.view();
    assert_eq!(
        (
            view.protected,
            view.head,
            view.polled,
            view.unasked,
            view.head_ms,
            view.ask_ms_avg
        ),
        (2, 32, 10, 30, 15_000, 1_500)
    );

    let again = poll.sweep_protected(&mut api, &plan).await.expect("again");
    assert_eq!(api.asked()[10..12], ["000100", "000101"]);
    let rows: Vec<(String, i64)> = again
        .iter()
        .flat_map(|unit| &unit.rows)
        .map(|row| (row.instrument_id.clone(), row.ts_ns))
        .collect();
    for (instrument, at) in rows {
        let before = protected
            .iter()
            .flat_map(|unit| &unit.rows)
            .find(|row| row.instrument_id == instrument)
            .expect("asked last sweep")
            .ts_ns;
        assert_eq!(at - before, 15 * SECOND, "{instrument}");
        assert!(at - before < VI_MAX_AGE_NS);
    }
    poll.sweep_head(&mut api, &plan).await.expect("head again");
    assert_eq!(
        api.asked()[12..20],
        targets[10..18],
        "the head names the last sweep left, first"
    );
}

/// The run hands the protected names' rows over before the head's, then the health.
#[tokio::test(start_paused = true)]
async fn the_run_hands_the_protected_names_over_before_the_head() {
    let targets = fifty();
    let api = Scripted::new((0..40).map(|_| Ok(answer(Some("N"), Some("N")))));
    let (events_tx, mut events) = mpsc::channel(16);
    let (_plan, plan) = watch::channel(ViTargets {
        instruments: targets.clone(),
        protected: 2,
    });
    let (stop, stop_rx) = watch::channel(false);
    let task = tokio::spawn(vi_run(
        api,
        ViPoll::new(kr_session(), 16),
        plan,
        events_tx,
        stop_rx,
    ));
    match events.recv().await {
        Some(TapeEvent::Vi(units)) => assert_eq!(ids(&units), targets[..2]),
        other => panic!("first the protected names: {other:?}"),
    }
    match events.recv().await {
        Some(TapeEvent::Vi(units)) => assert_eq!(ids(&units), targets[2..32]),
        other => panic!("then the head: {other:?}"),
    }
    match events.recv().await {
        Some(TapeEvent::ViView(view)) => {
            assert_eq!((view.protected, view.polled, view.unasked), (2, 40, 0));
        }
        other => panic!("then the health: {other:?}"),
    }
    stop.send(true).expect("stop");
    match events.recv().await {
        Some(TapeEvent::Vi(units)) => assert_eq!(ids(&units), targets[32..40]),
        other => panic!("the held tail on the stop: {other:?}"),
    }
    assert!(events.recv().await.is_none(), "and nothing after");
    task.await.expect("join").expect("run");
}

fn row(instrument: &str, at: i64, vi: &str) -> ViRow {
    parse_kr_vi(&answer(Some(vi), Some("N")), instrument, at).expect("row")
}

fn units(rows: Vec<ViRow>) -> Vec<ViCommitUnit> {
    vi_commit_units(rows, &kr_session(), 16).expect("units")
}

/// A generation is the partition's whole day: a second commit keeps the
/// first's rows, a restarted writer continues from the committed generation,
/// the same row again is a no-op and another row under a published key is
/// appended as the next revision.
#[test]
fn rows_commit_as_snapshots_and_a_restarted_writer_continues() {
    let root = common::TempRoot::new("vi");
    let mut writer = ViWriter::new(root.path(), "vi-test");
    for unit in units(vec![row("005930", T0, "N")]) {
        writer.commit(&unit).expect("commit");
    }
    for unit in units(vec![row("005930", T0 + 10 * SECOND, "1")]) {
        writer.commit(&unit).expect("commit");
    }
    let partition = vi_partition(MarketId::Kr, "2026-09-28", "005930", 16).expect("partition");
    let read = |root: &std::path::Path| {
        read_committed_vi(root, &partition)
            .expect("read")
            .expect("committed")
    };
    let first = read(root.path());
    assert_eq!(
        first
            .rows
            .iter()
            .map(|row| (row.ts_ns, row.state, row.revision))
            .collect::<Vec<_>>(),
        [
            (T0, ViObserved::Clear, 0),
            (T0 + 10 * SECOND, ViObserved::Active, 0)
        ]
    );
    assert!(
        first
            .source_revisions
            .contains(&format!("{VI_SOURCE_ID}:{KR_PRICE_TR}:2026-09-28"))
    );

    // A restart: a new writer seeds from the committed generation.
    let mut restarted = ViWriter::new(root.path(), "vi-test-2");
    let again = units(vec![
        row("005930", T0 + 10 * SECOND, "1"),
        row("005930", T0 + 20 * SECOND, "N"),
    ]);
    for unit in &again {
        restarted.commit(unit).expect("commit");
    }
    assert_eq!(restarted.promotions(), 0, "the same row again is a no-op");
    let contradicting = units(vec![row("005930", T0 + 20 * SECOND, "1")]);
    for unit in &contradicting {
        restarted.commit(unit).expect("commit");
    }
    assert_eq!(restarted.promotions(), 1);
    let last = read(root.path());
    assert_eq!(
        last.rows
            .iter()
            .map(|row| (row.ts_ns, row.state, row.revision))
            .collect::<Vec<_>>(),
        [
            (T0, ViObserved::Clear, 0),
            (T0 + 10 * SECOND, ViObserved::Active, 0),
            (T0 + 20 * SECOND, ViObserved::Clear, 0),
            (T0 + 20 * SECOND, ViObserved::Active, 1),
        ]
    );
    assert!(root.path().join(VI_STATE_DATASET).join(&partition).is_dir());
    for row in &last.rows {
        assert_eq!(row.session_phase, ViSessionPhase::Regular);
        assert_eq!(row.ovtm_vi_cls_code.as_deref(), Some("N"));
        assert_eq!(row.stck_prpr.as_deref(), Some("341250"));
    }
}

/// Every raw field survives the lake: an after-market answer (both codes
/// counted, the overtime code non-`N`) and a regular one carrying the same
/// overtime code (kept, not counted) read back as written.
#[test]
fn the_raw_codes_and_the_phase_survive_the_lake() {
    let root = common::TempRoot::new("vi-raw");
    let mut writer = ViWriter::new(root.path(), "vi-test");
    let evening = T0 + (7 * 3600 + 31 * 60) * SECOND;
    let rows = vec![
        parse_kr_vi(&answer(Some("N"), Some("2")), "005930", T0).expect("row"),
        parse_kr_vi(&answer(None, Some("N")), "005930", T0 + SECOND).expect("row"),
        parse_kr_vi(&answer(Some("N"), Some("2")), "005930", evening).expect("row"),
    ];
    for unit in units(rows.clone()) {
        writer.commit(&unit).expect("commit");
    }
    let partition = vi_partition(MarketId::Kr, "2026-09-28", "005930", 16).expect("partition");
    let read = read_committed_vi(root.path(), &partition)
        .expect("read")
        .expect("committed");
    assert_eq!(read.rows, rows);
    assert_eq!(
        read.rows
            .iter()
            .map(|row| (row.session_phase, row.state))
            .collect::<Vec<_>>(),
        [
            (ViSessionPhase::Regular, ViObserved::Clear),
            (ViSessionPhase::Regular, ViObserved::Unreadable),
            (ViSessionPhase::OutsideRegular, ViObserved::Active),
        ]
    );
}

/// D-5-BAND-VI: a row keeps the answer's 기준가·상한가·하한가 verbatim
/// (trimmed), a commit writes `vi_state.v2` and reads them back; a
/// `vi_state.v1` generation already on disk (the collector before) reads with
/// none, and the next commit carries its rows into a `v2` generation.
#[test]
fn the_answers_daily_limits_are_kept_and_a_v1_day_reads_without_them() {
    use std::sync::Arc;

    use arrow::array::{ArrayRef, Int64Array, StringArray, UInt32Array};
    use arrow::record_batch::RecordBatch;
    use stock_lake::commit::{CommitRequest, commit_partition};
    use stock_lake::reader::read_manifest_at;
    use stock_lake::schema::{VI_STATE_V1, VI_STATE_V2, vi_state_schema_v1};
    use stock_stream::vi::VI_COMMIT_KEY;

    let mut body = answer(Some("N"), None);
    body["output"]["stck_sdpr"] = json!("71000");
    body["output"]["stck_mxpr"] = json!(" 92300 ");
    body["output"]["stck_llam"] = json!("49700");
    let priced = parse_kr_vi(&body, "005930", T0 + 10 * SECOND).expect("row");
    let limits = |row: &ViRow| {
        (
            row.stck_sdpr.clone(),
            row.stck_mxpr.clone(),
            row.stck_llam.clone(),
        )
    };
    let stated = (
        Some("71000".to_owned()),
        Some("92300".to_owned()),
        Some("49700".to_owned()),
    );
    assert_eq!(limits(&priced), stated);

    // A `v1` generation of the day, as the collector committed it before.
    let root = common::TempRoot::new("vi-v2");
    let partition = vi_partition(MarketId::Kr, "2026-09-28", "005930", 16).expect("partition");
    let old = row("005930", T0, "N");
    let text = |value: Option<String>| Arc::new(StringArray::from(vec![value])) as ArrayRef;
    let columns: Vec<ArrayRef> = vec![
        text(Some(old.instrument_id.clone())),
        text(Some(old.market.clone())),
        Arc::new(Int64Array::from(vec![old.ts_ns])),
        text(Some(old.session_phase.code().to_owned())),
        text(old.vi_cls_code.clone()),
        text(old.ovtm_vi_cls_code.clone()),
        text(old.stck_prpr.clone()),
        text(Some(old.state.code().to_owned())),
        Arc::new(Int64Array::from(vec![old.pit_available_at_ns])),
        Arc::new(Int64Array::from(vec![old.ingested_at_ns])),
        text(Some(old.source_id.clone())),
        Arc::new(UInt32Array::from(vec![old.revision])),
    ];
    let batch = RecordBatch::try_new(Arc::new(vi_state_schema_v1()), columns).expect("v1 batch");
    commit_partition(&CommitRequest {
        root: root.path(),
        dataset: VI_STATE_DATASET,
        partition: &partition,
        batches: &[batch],
        schema_version: VI_STATE_V1,
        key_columns: &VI_COMMIT_KEY,
        expected_prev: 0,
        writer_id: "vi-v1-collector",
        source_revisions: &["vi-v1-collector:2026-09-28".to_owned()],
        heartbeat_rows: None,
    })
    .expect("v1 commit");
    let v1 = read_committed_vi(root.path(), &partition)
        .expect("read")
        .expect("committed");
    assert_eq!(v1.rows.len(), 1);
    assert_eq!(
        limits(&v1.rows[0]),
        (None, None, None),
        "a v1 row states none"
    );

    // The v2 writer seeds from it and commits both rows as `vi_state.v2`.
    let mut writer = ViWriter::new(root.path(), "vi-v2-collector");
    for unit in units(vec![priced]) {
        writer.commit(&unit).expect("commit");
    }
    let v2 = read_committed_vi(root.path(), &partition)
        .expect("read")
        .expect("committed");
    let manifest = read_manifest_at(root.path(), VI_STATE_DATASET, &partition, v2.generation)
        .expect("manifest");
    assert_eq!(manifest.schema_version(), VI_STATE_V2);
    assert_eq!(
        v2.rows.iter().map(limits).collect::<Vec<_>>(),
        [(None, None, None), stated]
    );
}
