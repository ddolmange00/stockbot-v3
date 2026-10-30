//! Golden: the KR intraday investor poll (`stock_stream::investor_intraday`, DESK-1018 §5.1)
//! against a scripted quote API — no socket, no credential, no KIS endpoint.
//!
//! What is pinned: a sweep asks the first `MAX_TARGETS` targets once each on the three TRs, with
//! the KIS official examples' parameters (`koreainvestment/open-trading-api` `examples_llm/
//! domestic_stock`, read 2026-10-18), and a failed call writes no row; the day is one partition;
//! the same slot answered again changes nothing, a changed one is the next revision; a restarted
//! writer continues the committed generation.

mod common;

use std::collections::VecDeque;

use serde_json::{Value, json};
use stock_domain::market::MarketId;
use stock_stream::config::SessionSpec;
use stock_stream::error::StreamError;
use stock_stream::investor_intraday::{
    ESTIMATE_ENDPOINT, FOREIGN_MEMBER_ENDPOINT, INVESTOR_INTRADAY_DATASET, InvestorIntradayPoll,
    InvestorIntradayWriter, InvestorSource, MAX_TARGETS, PROGRAM_ENDPOINT, investor_commit_units,
    investor_partition, parse_answer, read_committed_investor_intraday,
    read_committed_investor_intraday_of, rows_as_of,
};
use stock_stream::rest::RestStats;
use stock_stream::tape::QuoteApi;

const SECOND: i64 = 1_000_000_000;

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
    SessionSpec::resolve(MarketId::Kr, "2026-10-19", true, false).expect("session")
}

/// 2026-10-19 10:16:00 KST.
fn t0(session: &SessionSpec) -> i64 {
    session.midnight_ns() + (10 * 3_600 + 16 * 60) * SECOND
}

fn estimate() -> Value {
    json!({"rt_cd": "0", "output2": [
        {"bsop_hour_gb": "1", "frgn_fake_ntby_qty": "-12000", "orgn_fake_ntby_qty": "8000",
         "sum_fake_ntby_qty": "-4000"}
    ]})
}

fn foreign(net: &str) -> Value {
    json!({"rt_cd": "0", "output": [
        {"bsop_hour": "101500", "stck_prpr": "71200", "acml_vol": "5000000",
         "frgn_seln_vol": "40000", "frgn_shnu_vol": "52000", "glob_ntby_qty": net,
         "frgn_ntby_qty_icdc": "300"}
    ]})
}

fn program() -> Value {
    json!({"rt_cd": "0", "output": [
        {"bsop_hour": "101500", "whol_smtn_seln_vol": "120000", "whol_smtn_shnu_vol": "150000",
         "whol_smtn_ntby_qty": "30000", "whol_smtn_ntby_tr_pbmn": "2136"}
    ]})
}

#[tokio::test]
async fn a_sweep_asks_each_target_on_the_three_trs_and_a_failed_call_writes_nothing() {
    let session = kr_session();
    let mut api = Scripted {
        answers: VecDeque::from([
            Ok(estimate()),
            Ok(foreign("12000")),
            Err(StreamError::Rest {
                reason: "EGW00201".to_string(),
            }),
        ]),
        now: t0(&session),
        calls: Vec::new(),
    };
    let mut poll = InvestorIntradayPoll::new(session.clone());
    let units = poll
        .sweep(&mut api, &["005930".to_string(), "005930".to_string()])
        .await
        .expect("sweep");
    // One target once (the duplicate is asked once), three TRs.
    let trs: Vec<&str> = api.calls.iter().map(|(_, tr, _)| tr.as_str()).collect();
    assert_eq!(
        trs,
        [
            ESTIMATE_ENDPOINT.1,
            FOREIGN_MEMBER_ENDPOINT.1,
            PROGRAM_ENDPOINT.1
        ]
    );
    assert_eq!(
        api.calls[1].2,
        [
            ("FID_COND_MRKT_DIV_CODE".to_string(), "J".to_string()),
            ("FID_INPUT_ISCD".to_string(), "005930".to_string()),
            ("FID_INPUT_ISCD_2".to_string(), "99999".to_string()),
        ]
    );
    assert_eq!(
        api.calls[0].2,
        [("MKSC_SHRN_ISCD".to_string(), "005930".to_string())]
    );
    let [unit] = units.as_slice() else {
        panic!("one unit a day: {units:?}");
    };
    assert_eq!(
        unit.partition,
        investor_partition(MarketId::Kr, "2026-10-19").expect("partition")
    );
    // Three estimate investors + one foreign-member row; the failed program call wrote none.
    assert_eq!(unit.rows.len(), 4);
    let view = poll.view();
    assert_eq!((view.sweeps, view.calls, view.failed), (1, 2, 1));
    assert!(
        view.errors[0].starts_with("005930/PROGRAM:"),
        "{:?}",
        view.errors
    );
}

#[tokio::test]
async fn a_sweep_asks_at_most_the_tape_head() {
    let session = kr_session();
    let mut api = Scripted {
        answers: VecDeque::new(),
        now: t0(&session),
        calls: Vec::new(),
    };
    let targets: Vec<String> = (0..MAX_TARGETS + 5).map(|i| format!("{:06}", i)).collect();
    let mut poll = InvestorIntradayPoll::new(session);
    poll.sweep(&mut api, &targets).await.expect("sweep");
    assert_eq!(api.calls.len(), MAX_TARGETS * 3);
    assert_eq!(poll.view().last_left_out, 5);
}

#[test]
fn rows_commit_as_snapshots_a_changed_slot_is_the_next_revision_and_a_restart_continues() {
    let root = common::TempRoot::new("investor_intraday");
    let session = kr_session();
    let at = t0(&session);
    let rows = |net: &str, received: i64| {
        parse_answer(
            InvestorSource::ForeignMember,
            &foreign(net),
            "005930",
            &session,
            received,
        )
        .expect("parsed")
    };
    let mut writer = InvestorIntradayWriter::new(root.path(), "investor-test");
    for unit in investor_commit_units(rows("12000", at), &session).expect("units") {
        assert!(writer.commit(&unit).expect("commit").is_some());
    }
    // The same slot answered again: nothing new, no commit.
    for unit in investor_commit_units(rows("12000", at + 300 * SECOND), &session).expect("units") {
        assert!(writer.commit(&unit).expect("commit").is_none());
    }
    let partition = investor_partition(MarketId::Kr, "2026-10-19").expect("partition");
    let read = |root: &std::path::Path| {
        read_committed_investor_intraday(root, &partition)
            .expect("read")
            .expect("committed")
    };
    assert_eq!(read(root.path()).rows.len(), 1);

    let mut restarted = InvestorIntradayWriter::new(root.path(), "investor-test-2");
    for unit in investor_commit_units(rows("15000", at + 600 * SECOND), &session).expect("units") {
        restarted.commit(&unit).expect("commit");
    }
    assert_eq!(restarted.revisions(), 1, "a changed answer of the slot");
    let last = read(root.path());
    assert_eq!(
        last.rows
            .iter()
            .map(|row| (row.net_qty.as_deref(), row.revision))
            .collect::<Vec<_>>(),
        [(Some("12000"), 0), (Some("15000"), 1)]
    );
    // As of before the change, the first answer; after it, the revision.
    let before = rows_as_of(&last.rows, at + 300 * SECOND);
    assert_eq!(before[0].net_qty.as_deref(), Some("12000"));
    let after = rows_as_of(&last.rows, at + 600 * SECOND);
    assert_eq!(after[0].net_qty.as_deref(), Some("15000"));
    assert!(
        root.path()
            .join(INVESTOR_INTRADAY_DATASET)
            .join(&partition)
            .is_dir()
    );
    // The program answer's amount is kept verbatim (unit unverified).
    let program_rows =
        parse_answer(InvestorSource::Program, &program(), "005930", &session, at).expect("parsed");
    assert_eq!(program_rows[0].net_amount.as_deref(), Some("2136"));
}

/// 2026-10-30 (the desk's flow panel): one instrument's rows of the session are exactly the rows
/// the whole read holds of it, in the same order, and as of any instant they are the whole
/// session's rows as of that instant cut to the instrument (`rows_as_of` keys hold the
/// instrument) — the panel reads only the instrument's.
#[test]
fn one_instruments_rows_are_the_whole_reads_and_read_as_of_the_same() {
    let root = common::TempRoot::new("investor_intraday_of");
    let session = kr_session();
    let at = t0(&session);
    let mut writer = InvestorIntradayWriter::new(root.path(), "investor-of");
    for (instrument, net, received) in [
        ("005930", "12000", at),
        ("000660", "-500", at),
        ("005930", "15000", at + 600 * SECOND),
        ("000660", "-700", at + 900 * SECOND),
        ("005930", "18000", at + 1_200 * SECOND),
    ] {
        let rows = parse_answer(
            InvestorSource::ForeignMember,
            &foreign(net),
            instrument,
            &session,
            received,
        )
        .expect("parsed");
        for unit in investor_commit_units(rows, &session).expect("units") {
            writer.commit(&unit).expect("commit");
        }
    }
    let partition = investor_partition(MarketId::Kr, "2026-10-19").expect("partition");
    let whole = read_committed_investor_intraday(root.path(), &partition)
        .expect("read")
        .expect("committed");
    for instrument in ["005930", "000660", "035420"] {
        let one = read_committed_investor_intraday_of(root.path(), &partition, instrument)
            .expect("read")
            .expect("committed");
        assert_eq!(one.generation, whole.generation);
        assert_eq!(one.source_revisions, whole.source_revisions);
        assert_eq!(one.quarantined, whole.quarantined);
        let expected: Vec<_> = whole
            .rows
            .iter()
            .filter(|row| row.instrument_id == instrument)
            .cloned()
            .collect();
        assert_eq!(one.rows, expected, "{instrument}");
        for as_of in [
            at,
            at + 600 * SECOND,
            at + 899 * SECOND,
            at + 900 * SECOND,
            at + 1_200 * SECOND,
        ] {
            let cut: Vec<_> = rows_as_of(&whole.rows, as_of)
                .into_iter()
                .filter(|row| row.instrument_id == instrument)
                .collect();
            assert_eq!(rows_as_of(&one.rows, as_of), cut, "{instrument} {as_of}");
        }
    }
}
