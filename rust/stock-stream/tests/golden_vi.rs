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

use std::collections::VecDeque;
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
use stock_stream::tape::QuoteApi;
use stock_stream::vi::{
    KR_PRICE_PATH, KR_PRICE_TR, VI_CALLS_PER_SEC, VI_MAX_AGE_NS, VI_POLL_PERIOD, VI_SOURCE_ID,
    VI_STATE_DATASET, ViCommitUnit, ViObserved, ViPoll, ViRow, ViSessionPhase, ViWriter,
    kr_standard_phase, parse_kr_vi, parse_kr_vi_in, read_committed_vi, vi_commit_units,
    vi_partition, vi_period, vi_session_phase, vi_state_of, vi_targets,
};

const SECOND: i64 = 1_000_000_000;
/// 2026-09-28 10:00:00 KST.
const T0: i64 = 1_790_557_200 * SECOND;

/// One call as the API saw it: path, TR and the query parameters.
type Call = (String, String, Vec<(String, String)>);

/// A scripted quote API: answers in order (an `Err` is a failed call), and
/// advances its clock 100 ms a call.
struct Scripted {
    answers: VecDeque<Result<Value, StreamError>>,
    now: i64,
    calls: Vec<Call>,
}

impl QuoteApi for Scripted {
    fn get(
        &mut self,
        path: &str,
        tr_id: &str,
        params: &[(&str, &str)],
    ) -> impl std::future::Future<Output = Result<Value, StreamError>> + Send {
        self.calls.push((
            path.to_string(),
            tr_id.to_string(),
            params
                .iter()
                .map(|(key, value)| ((*key).to_string(), (*value).to_string()))
                .collect(),
        ));
        self.now += SECOND / 10;
        let answer = self.answers.pop_front().unwrap_or_else(|| {
            Err(StreamError::Rest {
                reason: "nothing scripted".to_string(),
            })
        });
        std::future::ready(answer)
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
    let mut api = Scripted {
        answers: VecDeque::from([
            Ok(answer(Some("N"), Some("N"))),
            Err(StreamError::Rest {
                reason: "FHKST01010100: HTTP 500 rt_cd=- msg_cd=-".into(),
            }),
            Ok(answer(Some("2"), Some("N"))),
            Ok(answer(Some("N"), Some("1"))),
        ]),
        now: T0,
        calls: Vec::new(),
    };
    let mut poll = ViPoll::new(kr_session(), 16);
    let targets = vec![
        "005930".to_string(),
        "000660".into(),
        "035720".into(),
        "051910".into(),
    ];
    let units = poll.sweep(&mut api, &targets).await.expect("sweep");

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

/// The poll follows the runner's claims that hold or can take new risk: lots,
/// orders and candidates whose scenario is ready — not an observing candidate,
/// not a claim without a readiness tier, not the desk's or an operator's; in
/// the allocator's order, each once; and nothing outside KR.
#[test]
fn vi_targets_are_the_kr_lots_orders_and_ready_candidates() {
    let ready = |distance: u64| (u64::from(PRIORITY_SCENARIO_READY) << 32) | distance;
    let observing = u64::from(PRIORITY_OBSERVING) << 32;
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
    ];
    assert_eq!(
        vi_targets(MarketId::Kr, &demands, &[7]),
        ["000300", "000400", "000500", "000100"]
    );
    assert!(vi_targets(MarketId::Us, &demands, &[]).is_empty());
}

/// The period holds the poll to its share of the pacer: 10 s up to 40
/// targets, then a second per four, and the reader's age cap is three base
/// periods.
#[test]
fn the_period_stretches_to_hold_the_vi_share() {
    assert_eq!(VI_POLL_PERIOD, Duration::from_secs(10));
    assert_eq!(VI_CALLS_PER_SEC, 4);
    assert_eq!(vi_period(0), Duration::from_secs(10));
    assert_eq!(vi_period(40), Duration::from_secs(10));
    assert_eq!(vi_period(41), Duration::from_secs(11));
    assert_eq!(vi_period(80), Duration::from_secs(20));
    assert_eq!(vi_period(120), Duration::from_secs(30));
    assert_eq!(VI_MAX_AGE_NS, 30 * SECOND);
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
