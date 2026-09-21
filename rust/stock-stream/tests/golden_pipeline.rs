//! Golden: frames -> 1-second bars in the lake, and frames -> latest book
//! (S8 E-4a §3).
//!
//! The frames are the S8 E-3 fixture pack, read in place from
//! `stock-provider/tests/fixtures/feed/`. One case drives them through the mock
//! websocket server so the whole path — socket, bounded channel, pipeline,
//! Parquet commit, reader — is exercised; the rest feed the pipeline directly,
//! because a socket adds nothing to a question about bar values.

mod common;

use std::time::Duration;

use arrow::array::{Array, Int64Array, StringArray, UInt32Array};
use stock_domain::instrument::InstrumentId;
use stock_domain::market::MarketId;
use stock_lake::reader::{Verify, read_partition};
use stock_provider::quote::QuoteQualityKind;
use stock_stream::auth::ApprovalKey;
use stock_stream::config::SessionSpec;
use stock_stream::pipeline::{
    BARS_DATASET, CommitUnit, FrameOutcome, LakeWriter, Pipeline, PipelineConfig,
};
use stock_stream::session::{KisWsSession, SessionConfig, SessionEvent, Subscription};
use tokio::sync::{mpsc, watch};

use common::{MockWs, TempRoot, provider_fixture_lines, wait_until};

const SECOND: i64 = 1_000_000_000;
const SESSION_DATE: &str = "2026-09-21";
/// 09:30:00 exchange-local, as seconds past local midnight.
const OPEN_OFFSET_S: i64 = 9 * 3_600 + 30 * 60;

fn session() -> SessionSpec {
    SessionSpec::resolve(MarketId::Kr, SESSION_DATE, true, false).expect("KR session resolves")
}

fn pipeline() -> Pipeline {
    Pipeline::new(PipelineConfig::kr(session())).expect("pipeline builds")
}

/// `HH:MM:SS` on the session date, as an epoch instant.
fn at(seconds_past_open: i64) -> i64 {
    session().midnight_ns() + (OPEN_OFFSET_S + seconds_past_open) * SECOND
}

/// Ingest instant for an event: 50 ms of delivery lag.
fn ingest(seconds_past_open: i64) -> i64 {
    at(seconds_past_open) + 50_000_000
}

/// Feeds the five trade fixture lines, one per second from 09:30:00.
fn feed_trades(pipeline: &mut Pipeline) -> Vec<String> {
    let lines = provider_fixture_lines("kis_h0stcnt0_5.txt");
    for (index, line) in lines.iter().enumerate() {
        let outcome = pipeline
            .on_frame(line, ingest(index as i64))
            .expect("fixture frame is accepted");
        assert!(
            matches!(outcome, FrameOutcome::Data { records: 1, .. }),
            "line {index}: {outcome:?}"
        );
    }
    lines
}

fn column_i64<'a>(batch: &'a arrow::array::RecordBatch, name: &str) -> &'a Int64Array {
    batch
        .column_by_name(name)
        .expect("column present")
        .as_any()
        .downcast_ref::<Int64Array>()
        .expect("Int64 column")
}

fn column_str<'a>(batch: &'a arrow::array::RecordBatch, name: &str) -> &'a StringArray {
    batch
        .column_by_name(name)
        .expect("column present")
        .as_any()
        .downcast_ref::<StringArray>()
        .expect("Utf8 column")
}

/// Every committed row as `(instrument, ts_ns, close, volume, revision, quality)`.
fn read_rows(
    root: &std::path::Path,
    units: &[CommitUnit],
) -> Vec<(String, i64, i64, i64, u32, String)> {
    let mut rows = Vec::new();
    for unit in units {
        let outcome = read_partition(root, BARS_DATASET, &unit.partition, Verify::Sha256)
            .expect("committed partition reads back");
        assert!(
            outcome.quarantined.is_empty(),
            "nothing should be quarantined: {:?}",
            outcome.quarantined
        );
        for batch in &outcome.batches {
            let instrument = column_str(batch, "instrument_id");
            let ts = column_i64(batch, "ts_ns");
            let close = column_i64(batch, "close");
            let volume = column_i64(batch, "volume");
            let quality = column_str(batch, "quality");
            let revision = batch
                .column_by_name("revision")
                .expect("revision column")
                .as_any()
                .downcast_ref::<UInt32Array>()
                .expect("UInt32 column");
            for index in 0..batch.num_rows() {
                rows.push((
                    instrument.value(index).to_string(),
                    ts.value(index),
                    close.value(index),
                    volume.value(index),
                    revision.value(index),
                    quality.value(index).to_string(),
                ));
            }
        }
    }
    rows.sort_by(|left, right| left.0.cmp(&right.0).then(left.1.cmp(&right.1)));
    rows
}

#[test]
fn fixture_trades_become_one_second_bars_in_the_lake() {
    let root = TempRoot::new("bars");
    let mut pipeline = pipeline();
    feed_trades(&mut pipeline);
    // Close the tail: 09:30:05 is past every fixture print.
    pipeline
        .close_bars_until(at(5), ingest(5))
        .expect("tail closes");

    let units = pipeline.take_ready(ingest(5), true).expect("flush");
    assert!(!units.is_empty(), "the fixtures produce bars");

    let mut writer = LakeWriter::new(root.path(), "golden-pipeline");
    for unit in &units {
        let manifest = writer.commit(unit).expect("commit succeeds");
        assert_eq!(
            manifest.generation(),
            1,
            "first generation of the partition"
        );
        assert_eq!(manifest.source_revisions(), unit.source_revisions);
        for revision in manifest.source_revisions() {
            assert!(
                revision.starts_with(&format!("kis-ws:H0STCNT0:{SESSION_DATE}:")),
                "{revision}"
            );
        }
    }

    let rows = read_rows(root.path(), &units);
    assert_eq!(
        rows,
        vec![
            (
                "000660".to_string(),
                at(3),
                210_500,
                5,
                0,
                "HEALTHY".to_string()
            ),
            (
                "000660".to_string(),
                at(4),
                210_400,
                9,
                0,
                "HEALTHY".to_string()
            ),
            (
                "005930".to_string(),
                at(0),
                70_000,
                12,
                0,
                "HEALTHY".to_string()
            ),
            (
                "005930".to_string(),
                at(1),
                70_010,
                8,
                0,
                "HEALTHY".to_string()
            ),
            (
                "005930".to_string(),
                at(2),
                69_990,
                20,
                0,
                "HEALTHY".to_string()
            ),
        ],
        "one bar per traded second, values straight from the fixture columns"
    );

    let counters = pipeline.counters();
    assert_eq!(counters.frames, 5);
    assert_eq!(counters.trades, 5);
    assert_eq!(counters.bars_finalized, 5, "five traded seconds");
    assert_eq!(counters.bars_revised, 0);
    assert_eq!(
        counters.bars_missing, 2,
        "005930 stops printing at 09:30:02; the two seconds the flush closes after it were          never confirmed alive, so they are MISSING"
    );
    assert_eq!(counters.bars_no_trade, 0);
    assert_eq!(counters.duplicates, 0);
    assert_eq!(counters.parse_failures, 0);
}

#[test]
fn quiet_seconds_are_unknown_not_zero() {
    let mut pipeline = pipeline();
    let line = provider_fixture_lines("kis_h0stcnt0_5.txt")
        .first()
        .expect("at least one fixture line")
        .clone();
    pipeline.on_frame(&line, ingest(0)).expect("first print");
    // Two silent seconds inside the feed SLA, then the flush.
    pipeline
        .close_bars_until(at(3), ingest(3))
        .expect("tail closes");

    let counters = pipeline.counters();
    assert_eq!(
        counters.bars_finalized, 1,
        "only the traded second is a bar"
    );
    // Liveness is measured in *event* time and the last event is 09:30:00, so
    // the two seconds after it were never confirmed alive. MISSING is the
    // honest answer; a zero-volume bar would claim the market stood still.
    assert_eq!(counters.bars_missing, 2);
    assert_eq!(counters.bars_no_trade, 0);

    let units = pipeline.take_ready(ingest(3), true).expect("flush");
    let rows: usize = units.iter().map(CommitUnit::rows).sum();
    assert_eq!(
        rows, 1,
        "a priceless second is counted, never written as zeros"
    );
}

#[test]
fn duplicate_frames_are_counted_and_not_aggregated_twice() {
    let root = TempRoot::new("dedup");
    let mut pipeline = pipeline();
    let lines = provider_fixture_lines("kis_h0stcnt0_5.txt");

    // Replay every line twice at the same instant: a retransmit, not a trade.
    for (index, line) in lines.iter().enumerate() {
        pipeline
            .on_frame(line, ingest(index as i64))
            .expect("first sighting");
        let repeat = pipeline
            .on_frame(line, ingest(index as i64))
            .expect("retransmit");
        assert_eq!(
            repeat,
            FrameOutcome::Data {
                records: 1,
                accepted: 0,
                bar_events: 0
            },
            "line {index} was already seen"
        );
    }
    pipeline
        .close_bars_until(at(5), ingest(5))
        .expect("tail closes");

    let counters = pipeline.counters();
    assert_eq!(counters.frames, 10);
    assert_eq!(counters.records, 10);
    assert_eq!(counters.duplicates, 5);
    assert_eq!(
        counters.trades, 5,
        "a retransmit never reaches an aggregator"
    );

    let units = pipeline.take_ready(ingest(5), true).expect("flush");
    let mut writer = LakeWriter::new(root.path(), "golden-dedup");
    for unit in &units {
        writer.commit(unit).expect("commit succeeds");
    }
    let rows = read_rows(root.path(), &units);
    let first = rows
        .iter()
        .find(|row| row.0 == "005930" && row.1 == at(0))
        .expect("the first second is present");
    assert_eq!(first.3, 12, "volume is the traded size, not twice it");
}

#[test]
fn book_frames_become_the_latest_normalized_quote() {
    let mut pipeline = pipeline();
    for (index, line) in provider_fixture_lines("kis_h0stasp0_3.txt")
        .iter()
        .enumerate()
    {
        pipeline
            .on_frame(line, ingest(10 + index as i64))
            .expect("book frame is accepted");
    }

    let counters = pipeline.counters();
    assert_eq!(counters.quotes, 3);
    assert_eq!(counters.quotes_rejected, 0);
    assert_eq!(counters.bars_finalized, 0, "a book is not a print");

    let samsung = InstrumentId::new("005930").expect("id");
    let book = pipeline.latest_quote(&samsung).expect("book published");
    assert_eq!(
        book.quality().kind(),
        QuoteQualityKind::Crossed,
        "the later of the two 005930 frames wins, and it crosses"
    );

    let hynix = InstrumentId::new("000660").expect("id");
    let book = pipeline.latest_quote(&hynix).expect("book published");
    assert_eq!(book.quality().kind(), QuoteQualityKind::OneSided);
    assert!(book.ask().is_none(), "the padded side stays absent");
    assert!(book.bid().is_some());

    let unseen = InstrumentId::new("035720").expect("id");
    assert!(
        pipeline.latest_quote(&unseen).is_none(),
        "an instrument with no frame has no book, not an empty one"
    );
}

#[test]
fn subscribe_acknowledgements_are_not_market_data() {
    let mut pipeline = pipeline();
    let ack = r#"{"header":{"tr_id":"H0STCNT0","tr_key":"005930"},"body":{"rt_cd":"0","msg_cd":"OPSP0000","msg1":"SUBSCRIBE SUCCESS"}}"#;
    let outcome = pipeline.on_frame(ack, ingest(0)).expect("ack is handled");
    assert_eq!(
        outcome,
        FrameOutcome::Control {
            rt_cd: Some("0".to_string())
        }
    );
    assert_eq!(pipeline.counters().control_messages, 1);
    assert_eq!(pipeline.counters().parse_failures, 0);
    assert_eq!(pipeline.counters().records, 0);
}

#[test]
fn a_malformed_line_is_counted_not_fatal() {
    let mut pipeline = pipeline();
    let outcome = pipeline
        .on_frame("0|H0STCNT0|1|005930^093000", ingest(0))
        .expect("a short payload does not end the run");
    assert!(
        matches!(outcome, FrameOutcome::Rejected { .. }),
        "{outcome:?}"
    );
    assert_eq!(pipeline.counters().parse_failures, 1);

    // The next good frame still works: one bad line does not poison the stream.
    let line = provider_fixture_lines("kis_h0stcnt0_5.txt")
        .first()
        .expect("fixture line")
        .clone();
    pipeline.on_frame(&line, ingest(0)).expect("good frame");
    assert_eq!(pipeline.counters().trades, 1);
}

#[test]
fn sequence_state_reports_the_absence_of_sequence_numbers() {
    let mut pipeline = pipeline();
    assert!(
        matches!(
            pipeline.sequence_state(),
            stock_feed::sequence::SeqState::Resyncing { .. }
        ),
        "a tracker with no baseline starts in Resyncing"
    );

    let line = provider_fixture_lines("kis_h0stcnt0_5.txt")
        .first()
        .expect("fixture line")
        .clone();
    pipeline.on_frame(&line, ingest(0)).expect("first print");
    assert_eq!(
        pipeline.sequence_state(),
        stock_feed::sequence::SeqState::DegradedNoSequence,
        "KIS frames carry no sequence, so gap detection is unavailable and says so"
    );

    // Silence past the tolerance is Stale, and the underlying state is kept.
    pipeline
        .on_idle(ingest(0) + 30 * SECOND)
        .expect("idle turn");
    match pipeline.sequence_state() {
        stock_feed::sequence::SeqState::Stale { underlying, .. } => assert_eq!(
            *underlying,
            stock_feed::sequence::SeqState::DegradedNoSequence
        ),
        other => panic!("expected Stale, got {other:?}"),
    }
}

#[tokio::test]
async fn frames_replayed_over_the_socket_reach_the_lake() {
    let root = TempRoot::new("e2e");
    let mut server = MockWs::start().await;

    let config = SessionConfig {
        subscribe_gap: Duration::from_millis(1),
        recv_timeout: Duration::from_millis(50),
        ..SessionConfig::new(server.url()).expect("session config")
    };
    let session_task = KisWsSession::new(
        config,
        ApprovalKey::new("test-approval-key").expect("non-blank"),
    );
    let metrics = session_task.metrics();

    let (_targets_tx, targets_rx) = watch::channel(vec![
        Subscription::new("H0STCNT0", "005930").expect("subscription"),
    ]);
    let (events_tx, mut events_rx) = mpsc::channel(64);
    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    tokio::spawn(session_task.run(targets_rx, events_tx, shutdown_rx));

    // Wait for the subscribe so the replay is not sent into a closed socket.
    let subscribe = server.next_text().await.expect("subscribe request");
    assert!(subscribe.contains("\"tr_id\":\"H0STCNT0\""), "{subscribe}");

    let lines = provider_fixture_lines("kis_h0stcnt0_5.txt");
    for line in &lines {
        server.push(line.clone());
    }

    let mut pipeline = pipeline();
    let mut received = 0_usize;
    while received < lines.len() {
        match tokio::time::timeout(Duration::from_secs(5), events_rx.recv()).await {
            Ok(Some(SessionEvent::Frame(line))) => {
                pipeline
                    .on_frame(&line, ingest(received as i64))
                    .expect("replayed frame is accepted");
                received += 1;
            }
            Ok(Some(_)) => {}
            Ok(None) => panic!("the session stopped before the replay finished"),
            Err(_) => panic!("timed out after {received} of {} frames", lines.len()),
        }
    }
    let _ = shutdown_tx.send(true);

    pipeline
        .close_bars_until(at(5), ingest(5))
        .expect("tail closes");
    let units = pipeline.take_ready(ingest(5), true).expect("flush");
    let mut writer = LakeWriter::new(root.path(), "golden-e2e");
    for unit in &units {
        writer.commit(unit).expect("commit succeeds");
    }

    let rows = read_rows(root.path(), &units);
    assert_eq!(rows.len(), 5, "{rows:?}");
    assert_eq!(metrics.frames_forwarded(), 5);
    assert_eq!(
        metrics.backpressure_waits(),
        0,
        "a 64-slot channel drained by the test never needed to wait"
    );
    assert!(
        wait_until(|| server.connections() >= 1, Duration::from_secs(1)).await,
        "the session connected exactly once"
    );
}

#[test]
fn a_second_commit_advances_the_generation() {
    let root = TempRoot::new("generations");
    let mut pipeline = pipeline();
    let lines = provider_fixture_lines("kis_h0stcnt0_5.txt");
    let mut writer = LakeWriter::new(root.path(), "golden-generations");

    // First flush: the two 005930 bars that close naturally.
    pipeline.on_frame(&lines[0], ingest(0)).expect("print");
    pipeline.on_frame(&lines[1], ingest(1)).expect("print");
    let first = pipeline.take_ready(ingest(1), true).expect("flush");
    assert_eq!(first.len(), 1);
    let manifest = writer.commit(&first[0]).expect("commit");
    assert_eq!(manifest.generation(), 1);

    // Second flush into the same partition must compare-and-swap onto gen 1.
    pipeline.on_frame(&lines[2], ingest(2)).expect("print");
    let second = pipeline.take_ready(ingest(2), true).expect("flush");
    assert_eq!(second.len(), 1);
    assert_eq!(second[0].partition, first[0].partition);
    let manifest = writer.commit(&second[0]).expect("commit");
    assert_eq!(manifest.generation(), 2);
}
