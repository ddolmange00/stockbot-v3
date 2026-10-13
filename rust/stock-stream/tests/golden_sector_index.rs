//! Golden: the KIS industry index poll (`stock_stream::sector_index`, SB-64) against a scripted
//! quote API — no socket, no credential, no KIS endpoint.
//!
//! What is pinned: a sweep asks every code once (`FHPUP02100000`, `U` + the code) and a failed call
//! writes no row; every answer is a row at its receipt with its values verbatim — the answer shape
//! of the 2026-10-13 probe (`data/state/logs/probe_sector_intraday/20261013T101423Z.jsonl`: code
//! `0005` answered `4681.47` / `-0.12`, 12 up · 30 down · 4 unchanged · 0 · 0); the day is one
//! partition; and the rows commit as snapshots a restarted writer continues (a published row is
//! never overwritten).

mod common;

use std::collections::VecDeque;

use serde_json::{Value, json};
use stock_domain::market::MarketId;
use stock_stream::config::SessionSpec;
use stock_stream::error::StreamError;
use stock_stream::rest::RestStats;
use stock_stream::sector_index::{
    COMPOSITE_CODES, KR_SECTOR_INDEX_CODES, SECTOR_INDEX_ENDPOINT, SECTOR_INDEX_SNAP_DATASET,
    SectorIndexPoll, SectorIndexRow, SectorIndexWriter, read_committed_sector_indexes,
    sector_index_commit_units, sector_index_partition,
};
use stock_stream::tape::QuoteApi;

const SECOND: i64 = 1_000_000_000;
/// 2026-09-28 10:00:00 KST.
const T0: i64 = 1_790_557_200 * SECOND;

/// One call as the API saw it: path, TR and the query parameters.
type Call = (String, String, Vec<(String, String)>);

/// Answers in order (an `Err` is a failed call); the clock advances 100 ms a call.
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

fn kr_session() -> SessionSpec {
    SessionSpec::resolve(MarketId::Kr, "2026-09-28", true, false).expect("session")
}

/// The probe's `0005` answer, its value replaced by `value`.
fn answer(value: &str) -> Value {
    json!({"rt_cd": "0", "msg_cd": "MCA00000", "output": {
        "bstp_nmix_prpr": value, "bstp_nmix_prdy_ctrt": "-0.12",
        "ascn_issu_cnt": "12", "down_issu_cnt": "30", "stnr_issu_cnt": "4",
        "uplm_issu_cnt": "0", "lslm_issu_cnt": "0"
    }})
}

#[tokio::test]
async fn a_sweep_asks_every_code_once_and_a_failed_call_writes_no_row() {
    let codes = vec!["0001".to_string(), "0013".to_string(), "1028".to_string()];
    let mut api = Scripted {
        answers: VecDeque::from(vec![
            Ok(answer("2500.10")),
            Err(StreamError::Rest {
                reason: "EGW00201".to_string(),
            }),
            Ok(answer("3125.40")),
        ]),
        now: T0,
        calls: Vec::new(),
    };
    let mut poll = SectorIndexPoll::with_codes(kr_session(), codes);
    let units = poll.sweep(&mut api).await.expect("sweep");
    assert_eq!(
        api.calls
            .iter()
            .map(|(path, tr, params)| (path.as_str(), tr.as_str(), params[1].1.as_str()))
            .collect::<Vec<_>>(),
        [
            (SECTOR_INDEX_ENDPOINT.0, SECTOR_INDEX_ENDPOINT.1, "0001"),
            (SECTOR_INDEX_ENDPOINT.0, SECTOR_INDEX_ENDPOINT.1, "0013"),
            (SECTOR_INDEX_ENDPOINT.0, SECTOR_INDEX_ENDPOINT.1, "1028"),
        ]
    );
    assert!(
        api.calls
            .iter()
            .all(|(_, _, params)| params[0]
                == ("FID_COND_MRKT_DIV_CODE".to_string(), "U".to_string()))
    );
    let [unit] = units.as_slice() else {
        panic!("one unit, got {}", units.len());
    };
    assert_eq!(
        unit.rows
            .iter()
            .map(|row| (
                row.index_id.as_str(),
                row.board.as_str(),
                row.index_value.as_deref(),
                row.ts_ns
            ))
            .collect::<Vec<_>>(),
        [
            ("KRIDX0001", "KOSPI", Some("2500.10"), T0 + SECOND / 10),
            ("KRIDX1028", "KOSDAQ", Some("3125.40"), T0 + 3 * SECOND / 10),
        ],
        "the failed 0013 call wrote no row"
    );
    let row = &unit.rows[1];
    assert_eq!(row.day_change_pct.as_deref(), Some("-0.12"));
    assert_eq!(
        (
            row.advancers.as_deref(),
            row.decliners.as_deref(),
            row.unchanged.as_deref(),
            row.limit_up.as_deref(),
            row.limit_down.as_deref()
        ),
        (Some("12"), Some("30"), Some("4"), Some("0"), Some("0"))
    );
    let view = poll.view();
    assert_eq!((view.sweeps, view.calls, view.failed), (1, 2, 1));
    assert_eq!(view.errors.len(), 1);
    assert!(view.errors[0].starts_with("0013:"), "{:?}", view.errors);
}

#[test]
fn the_default_poll_asks_the_composites_and_the_46_industry_codes() {
    assert_eq!(COMPOSITE_CODES, ["0001", "1001"]);
    assert_eq!(KR_SECTOR_INDEX_CODES.len(), 46);
}

fn rows(value: &str, at: i64) -> Vec<SectorIndexRow> {
    vec![
        stock_stream::sector_index::parse_index_answer(&answer(value), "0013", at)
            .expect("parsed")
            .expect("a row"),
    ]
}

#[test]
fn rows_commit_as_snapshots_and_a_restarted_writer_continues() {
    let root = common::TempRoot::new("sector_index");
    let session = kr_session();
    let mut writer = SectorIndexWriter::new(root.path(), "sector-index-test");
    for at in [T0, T0 + 60 * SECOND] {
        for unit in sector_index_commit_units(rows("4681.47", at), &session).expect("units") {
            writer.commit(&unit).expect("commit");
        }
    }
    let partition = sector_index_partition(MarketId::Kr, "2026-09-28").expect("partition");
    let read = |root: &std::path::Path| {
        read_committed_sector_indexes(root, &partition)
            .expect("read")
            .expect("committed")
    };
    let first = read(root.path());
    assert_eq!(first.rows.len(), 2);
    assert!(first.quarantined.is_empty());

    let mut restarted = SectorIndexWriter::new(root.path(), "sector-index-test-2");
    for unit in sector_index_commit_units(rows("4681.47", T0 + 60 * SECOND), &session).expect("u") {
        restarted.commit(&unit).expect("commit");
    }
    assert_eq!(
        restarted.promotions(),
        0,
        "the same row again changes nothing"
    );
    for unit in sector_index_commit_units(rows("4690.00", T0 + 60 * SECOND), &session).expect("u") {
        restarted.commit(&unit).expect("commit");
    }
    assert_eq!(
        restarted.promotions(),
        1,
        "another value at the same receipt"
    );
    let last = read(root.path());
    assert_eq!(
        last.rows
            .iter()
            .map(|row| (row.ts_ns, row.index_value.as_deref(), row.revision))
            .collect::<Vec<_>>(),
        [
            (T0, Some("4681.47"), 0),
            (T0 + 60 * SECOND, Some("4681.47"), 0),
            (T0 + 60 * SECOND, Some("4690.00"), 1),
        ]
    );
    assert!(
        root.path()
            .join(SECTOR_INDEX_SNAP_DATASET)
            .join(&partition)
            .is_dir()
    );
}
