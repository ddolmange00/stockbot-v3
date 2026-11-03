//! Golden: the KRX opening call's expected-price poll (`stock_stream::open_auction`, FIX-1025 D4)
//! against a scripted quote API — no socket, no credential, no KIS endpoint.
//!
//! What is pinned: the window is 5 min 30 s to 30 s before the regular open on a KR trading day
//! only; an `FHKST01010200` answer of KIS's own field list (the fixture: names from KIS's example,
//! values illustrative — not a recorded answer) becomes a row received at its receipt, the book's
//! change kept from `output1`, the call's strings verbatim; a `0`, a missing field, a missing
//! `output2` or a word is no estimate — never a price — and an `output2` array of one reads as its
//! element; a KR tape cycle inside the window asks each `held_due` target once (division `J`) and
//! no other, and asks nothing outside it; and the rows commit as snapshots a restarted writer
//! continues.

mod common;

use std::collections::VecDeque;

use serde_json::{Value, json};
use stock_domain::market::MarketId;
use stock_stream::config::SessionSpec;
use stock_stream::error::StreamError;
use stock_stream::open_auction::{
    OPEN_AUCTION_DATASET, OPEN_AUCTION_SOURCE_ID, OpenAuctionRow, OpenAuctionState,
    OpenAuctionWriter, estimate_of, open_auction_commit_units, open_auction_partition,
    open_auction_window, parse_kr_open_auction, polls_at, read_committed_open_auction,
};
use stock_stream::rest::RestStats;
use stock_stream::tape::{KR_BOOK_TR, QuoteApi, Tape, TapeBatch, TapeTarget};
use tokio::sync::mpsc;

const SECOND: i64 = 1_000_000_000;

/// The KIS field list's answer (module doc).
const FIELD_LIST: &str = include_str!("fixtures/kis_fhkst01010200_open_auction.json");

fn field_list() -> Value {
    serde_json::from_str(FIELD_LIST).expect("fixture")
}

/// A scripted quote API: answers in order, each for its TR; an unscripted call fails.
struct Scripted {
    answers: VecDeque<(&'static str, Value)>,
    now: i64,
    calls: Vec<(String, Vec<(String, String)>)>,
}

impl Scripted {
    fn new(now: i64) -> Scripted {
        Scripted {
            answers: VecDeque::new(),
            now,
            calls: Vec::new(),
        }
    }
}

impl QuoteApi for Scripted {
    fn get(
        &mut self,
        _path: &str,
        tr_id: &str,
        params: &[(&str, &str)],
    ) -> impl std::future::Future<Output = Result<Value, StreamError>> + Send {
        self.calls.push((
            tr_id.to_string(),
            params
                .iter()
                .map(|(key, value)| ((*key).to_string(), (*value).to_string()))
                .collect(),
        ));
        self.now += SECOND / 10;
        let scripted = self.answers.front().is_some_and(|(tr, _)| *tr == tr_id);
        let answer = match scripted.then(|| self.answers.pop_front()).flatten() {
            Some((_, body)) => Ok(body),
            None => Err(StreamError::Rest {
                reason: format!("no answer scripted for {tr_id}"),
            }),
        };
        std::future::ready(answer)
    }

    fn now_ns(&self) -> Result<i64, StreamError> {
        Ok(self.now)
    }

    fn stats(&self) -> RestStats {
        RestStats {
            calls: self.calls.len() as u64,
            ..RestStats::default()
        }
    }
}

fn kr_session() -> SessionSpec {
    SessionSpec::resolve(MarketId::Kr, "2026-09-28", true, false).expect("session")
}

/// Local `HH:MM:SS` of the session as Unix ns.
fn at(session: &SessionSpec, h: i64, m: i64, s: i64) -> i64 {
    session.midnight_ns() + ((h * 60 + m) * 60 + s) * SECOND
}

fn target(id: &str, held_due: bool) -> TapeTarget {
    TapeTarget {
        instrument_id: id.to_string(),
        us_venue: None,
        ws_held: false,
        book_due: true,
        held_due,
        exit_due: false,
        pre_open_due: false,
    }
}

/// The window is `[open − 5:30, open − 0:30)` on a KR trading day, nowhere else.
#[test]
fn the_window_is_five_and_a_half_to_half_a_minute_before_the_open() {
    let session = kr_session();
    assert_eq!(
        open_auction_window(&session),
        Some((at(&session, 8, 54, 30), at(&session, 8, 59, 30)))
    );
    assert!(!polls_at(&session, at(&session, 8, 54, 29)));
    assert!(polls_at(&session, at(&session, 8, 54, 30)));
    assert!(polls_at(&session, at(&session, 8, 55, 2)));
    assert!(polls_at(&session, at(&session, 8, 59, 29)));
    assert!(!polls_at(&session, at(&session, 8, 59, 30)));
    assert!(!polls_at(&session, at(&session, 9, 0, 2)));
    let closed = SessionSpec::resolve(MarketId::Kr, "2026-09-27", false, false).expect("session");
    assert_eq!(open_auction_window(&closed), None, "not a trading day");
    let us = SessionSpec::resolve(MarketId::Us, "2026-09-28", true, false).expect("session");
    assert_eq!(
        open_auction_window(&us),
        None,
        "the US reads its pre-market minutes"
    );
}

/// The field list's answer becomes one row at its receipt: the expected price in whole won, its
/// volume, the book's change from `output1`, the call's strings verbatim.
#[test]
fn an_answer_of_the_kis_field_list_becomes_a_row() {
    let session = kr_session();
    let received = at(&session, 8, 55, 2) + SECOND / 10;
    let row = parse_kr_open_auction(&field_list(), "005930", &session, received).expect("row");
    assert_eq!(
        row,
        OpenAuctionRow {
            instrument_id: "005930".to_string(),
            market: "KR".to_string(),
            ts_ns: received,
            state: OpenAuctionState::Estimate,
            expected_price: Some(71_500),
            expected_volume: Some(123_456),
            book_at_ns: Some(at(&session, 8, 55, 1)),
            antc_cnpr: Some("71500".to_string()),
            antc_vol: Some("123456".to_string()),
            antc_cntg_vrss: Some("-500".to_string()),
            antc_cntg_vrss_sign: Some("5".to_string()),
            antc_mkop_cls_code: Some("311".to_string()),
            stck_sdpr: Some("72000".to_string()),
            aspr_acpt_hour: Some("085501".to_string()),
            pit_available_at_ns: received,
            ingested_at_ns: received,
            source_id: OPEN_AUCTION_SOURCE_ID.to_string(),
            revision: 0,
        }
    );
    // A book stamped after the receipt is no event time of the book: dropped, the row kept.
    let early = at(&session, 8, 55, 0);
    let row = parse_kr_open_auction(&field_list(), "005930", &session, early).expect("row");
    assert_eq!((row.book_at_ns, row.expected_price), (None, Some(71_500)));
}

/// A zero, a missing field, a missing `output2` or a word states no price — the row says why,
/// and the price stays empty; an `output2` array of one is read as its element.
#[test]
fn zero_absent_and_words_are_no_estimate_never_a_price() {
    assert_eq!(
        estimate_of(Some("71500")),
        (OpenAuctionState::Estimate, Some(71_500))
    );
    assert_eq!(estimate_of(Some("0")), (OpenAuctionState::Zero, None));
    assert_eq!(estimate_of(None), (OpenAuctionState::Absent, None));
    assert_eq!(
        estimate_of(Some("-100")),
        (OpenAuctionState::NotNumeric, None)
    );
    assert_eq!(
        estimate_of(Some("71500.5")),
        (OpenAuctionState::NotNumeric, None)
    );
    assert_eq!(
        estimate_of(Some("abc")),
        (OpenAuctionState::NotNumeric, None)
    );

    let session = kr_session();
    let received = at(&session, 8, 56, 2);
    let with = |output2: Value| {
        let mut body = field_list();
        body["output2"] = output2;
        parse_kr_open_auction(&body, "005930", &session, received).expect("row")
    };
    let zero = with(json!({"antc_cnpr": "0", "antc_vol": "0"}));
    assert_eq!(
        (zero.state, zero.expected_price, zero.expected_volume),
        (OpenAuctionState::Zero, None, Some(0))
    );
    let blank = with(json!({"antc_cnpr": "  ", "stck_sdpr": "72000"}));
    assert_eq!(
        (blank.state, blank.expected_price, blank.antc_cnpr),
        (OpenAuctionState::Absent, None, None)
    );
    let array = with(json!([{"antc_cnpr": "70900", "antc_vol": "10"}]));
    assert_eq!(
        (array.state, array.expected_price),
        (OpenAuctionState::Estimate, Some(70_900))
    );
    let mut body = field_list();
    body.as_object_mut().expect("object").remove("output2");
    let none = parse_kr_open_auction(&body, "005930", &session, received).expect("row");
    assert_eq!(
        (none.state, none.expected_price, none.book_at_ns.is_some()),
        (OpenAuctionState::Absent, None, true),
        "the book still answered"
    );
    // A row claiming a price its string does not state breaks the contract.
    let forged = OpenAuctionRow {
        expected_price: Some(1),
        ..zero
    };
    assert!(forged.check().is_err());
}

async fn cycle_at(
    now: i64,
    targets: &[TapeTarget],
    answers: Vec<Value>,
) -> (Scripted, Vec<TapeBatch>) {
    let session = kr_session();
    let mut tape = Tape::new(session, 16, true);
    let mut api = Scripted::new(now);
    for answer in answers {
        api.answers.push_back((KR_BOOK_TR, answer));
    }
    let (sink, mut rows) = mpsc::channel(64);
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(50);
    tape.cycle(&mut api, targets, false, deadline, &sink)
        .await
        .expect("cycle");
    assert_eq!(
        tape.view().open_auction.polls,
        rows_len_hint(&api),
        "the view counts the answered calls"
    );
    drop(sink);
    let mut out = Vec::new();
    while let Some(batch) = rows.recv().await {
        out.push(batch);
    }
    (api, out)
}

/// The expected-price calls the scripted API answered.
fn rows_len_hint(api: &Scripted) -> u64 {
    api.calls.iter().filter(|(tr, _)| tr == KR_BOOK_TR).count() as u64
}

/// Inside the window a KR cycle asks each `held_due` target once (division `J`), not the others;
/// outside it, it asks for no expected price.
#[tokio::test]
async fn a_kr_cycle_inside_the_window_asks_each_held_target_once() {
    let session = kr_session();
    let targets = [target("005930", true), target("000660", false)];
    let (api, batches) = cycle_at(at(&session, 8, 55, 2), &targets, vec![field_list()]).await;
    let asked: Vec<&(String, Vec<(String, String)>)> = api
        .calls
        .iter()
        .filter(|(tr, _)| tr == KR_BOOK_TR)
        .collect();
    assert_eq!(asked.len(), 1, "one call, the held target's");
    assert_eq!(
        asked[0].1,
        vec![
            ("FID_COND_MRKT_DIV_CODE".to_string(), "J".to_string()),
            ("FID_INPUT_ISCD".to_string(), "005930".to_string()),
        ]
    );
    let rows: Vec<&OpenAuctionRow> = batches
        .iter()
        .flat_map(|batch| batch.open_auction.iter().flat_map(|unit| unit.rows.iter()))
        .collect();
    assert_eq!(rows.len(), 1);
    assert_eq!(
        (rows[0].instrument_id.as_str(), rows[0].expected_price),
        ("005930", Some(71_500))
    );
    assert!(
        batches
            .iter()
            .all(|batch| batch.bars.is_empty() && batch.quotes.is_empty()),
        "no KRX minute and no book before the open"
    );

    for now in [at(&session, 8, 53, 2), at(&session, 9, 0, 2)] {
        let (api, batches) = cycle_at(now, &targets, Vec::new()).await;
        assert!(
            api.calls.iter().all(|(tr, _)| tr != KR_BOOK_TR),
            "no expected-price call outside the window"
        );
        assert!(
            batches.iter().all(|batch| batch.open_auction.is_empty()),
            "no expected price outside the window"
        );
    }
}

/// A generation is the partition's whole morning: a second commit keeps the first's rows, a
/// restarted writer continues from the committed generation, the same row again is a no-op and
/// another row under a published key is appended as the next revision.
#[test]
fn rows_commit_as_snapshots_and_a_restarted_writer_continues() {
    let session = kr_session();
    let root = common::TempRoot::new("open-auction");
    let row = |at_ns: i64, price: &str| {
        let mut body = field_list();
        body["output2"]["antc_cnpr"] = json!(price);
        parse_kr_open_auction(&body, "005930", &session, at_ns).expect("row")
    };
    let units =
        |rows: Vec<OpenAuctionRow>| open_auction_commit_units(rows, &session, 16).expect("units");
    let (first, second) = (at(&session, 8, 55, 2), at(&session, 8, 56, 2));
    let mut writer = OpenAuctionWriter::new(root.path(), "open-auction-test");
    for unit in units(vec![row(first, "71500")]) {
        writer.commit(&unit).expect("commit");
    }
    for unit in units(vec![row(second, "0")]) {
        writer.commit(&unit).expect("commit");
    }
    let partition =
        open_auction_partition(MarketId::Kr, "2026-09-28", "005930", 16).expect("partition");
    assert!(partition.starts_with("market=KR/tf=S1/date=2026-09-28/bucket="));
    let read = || {
        read_committed_open_auction(root.path(), &partition)
            .expect("read")
            .expect("committed")
    };
    assert_eq!(
        read()
            .rows
            .iter()
            .map(|row| (row.ts_ns, row.state, row.expected_price, row.revision))
            .collect::<Vec<_>>(),
        [
            (first, OpenAuctionState::Estimate, Some(71_500), 0),
            (second, OpenAuctionState::Zero, None, 0),
        ]
    );
    assert!(
        read()
            .source_revisions
            .contains(&format!("{OPEN_AUCTION_SOURCE_ID}:{KR_BOOK_TR}:2026-09-28"))
    );
    assert!(
        root.path().join(OPEN_AUCTION_DATASET).is_dir(),
        "its own dataset"
    );

    let mut restarted = OpenAuctionWriter::new(root.path(), "open-auction-test-2");
    let third = at(&session, 8, 57, 2);
    for unit in units(vec![row(second, "0"), row(third, "70800")]) {
        restarted.commit(&unit).expect("commit");
    }
    assert_eq!(restarted.promotions(), 0, "the same row again is a no-op");
    for unit in units(vec![row(third, "70700")]) {
        restarted.commit(&unit).expect("commit");
    }
    assert_eq!(restarted.promotions(), 1);
    assert_eq!(
        read()
            .rows
            .iter()
            .map(|row| (row.ts_ns, row.expected_price, row.revision))
            .collect::<Vec<_>>(),
        [
            (first, Some(71_500), 0),
            (second, None, 0),
            (third, Some(70_800), 0),
            (third, Some(70_700), 1),
        ]
    );
}
