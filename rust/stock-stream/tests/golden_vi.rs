//! Golden: the VI poll (`stock_stream::vi`) against a scripted quote API — no
//! socket, no credential, no KIS endpoint.
//!
//! What is pinned: the legacy `_vi_active` rule over `vi_cls_code` /
//! `ovtm_vi_cls_code` (the Python branch table, `tests/unit/test_entry_confirm.py`);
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
    VI_STATE_DATASET, ViCommitUnit, ViObserved, ViPoll, ViRow, ViWriter, parse_kr_vi,
    read_committed_vi, vi_commit_units, vi_partition, vi_period, vi_state_of, vi_targets,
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

/// The legacy branch table (`test_vi_parser_*`): `N` both = clear, a non-`N`
/// regular or after-hours code = in force, neither present or both blank =
/// unknown (never clear), a lowercase `n` = clear.
#[test]
fn the_legacy_vi_rule_reads_the_two_codes() {
    let cases = [
        (Some("N"), Some("N"), ViObserved::Clear),
        (Some("1"), Some("N"), ViObserved::Active),
        (Some("N"), Some("2"), ViObserved::Active),
        (None, None, ViObserved::Unreadable),
        (Some(""), Some("  "), ViObserved::Unreadable),
        (Some("n"), None, ViObserved::Clear),
        (None, Some("N"), ViObserved::Clear),
    ];
    for (vi, ovtm, expected) in cases {
        assert_eq!(vi_state_of(vi, ovtm), expected, "{vi:?} / {ovtm:?}");
    }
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
            vi_cls_code: Some("N".into()),
            ovtm_vi_cls_code: None,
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
        ]),
        now: T0,
        calls: Vec::new(),
    };
    let mut poll = ViPoll::new(kr_session(), 16);
    let targets = vec!["005930".to_string(), "000660".into(), "035720".into()];
    let units = poll.sweep(&mut api, &targets).await.expect("sweep");

    assert_eq!(api.calls.len(), 3);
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
        ],
        "the failed 000660 has no row: its last row ages"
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
        (3, 2, 1, 1, 1)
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
}
