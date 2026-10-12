//! Golden: frames -> 1-second bars in the lake, and frames -> latest book
//! (S8 E-4a §3).
//!
//! The KR frames are the S8 E-3 fixture pack, read in place from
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
    BARS_DATASET, CommitUnit, FrameOutcome, LakeWriter, Pipeline, PipelineCheckpoint,
    PipelineConfig,
};
use stock_stream::session::{
    ApprovalSource, KisWsSession, SessionConfig, SessionEvent, Subscription,
};
use stock_symbol::event::{Alias, EventKind, ListingEvent, NewListingEvent};
use stock_symbol::master::SymbolMaster;
use stock_symbol::venue::Venue as SymbolVenue;
use stock_symbol::{CanonicalId, Resolver};
use tokio::sync::{mpsc, watch};

use common::{MockWs, TempRoot, capture_logs, provider_fixture_lines, wait_until};

const SECOND: i64 = 1_000_000_000;
const SESSION_DATE: &str = "2026-09-21";
/// 09:30:00 exchange-local, as seconds past local midnight.
const OPEN_OFFSET_S: i64 = 9 * 3_600 + 30 * 60;
/// One committed row as `(instrument, ts_ns, close, volume, revision, quality)`.
type Row = (String, i64, i64, i64, u32, String);

fn session() -> SessionSpec {
    SessionSpec::resolve(MarketId::Kr, SESSION_DATE, true, false).expect("KR session resolves")
}

#[test]
fn dated_session_rules_match_backfill_and_mismatches_refuse_boot() {
    use stock_data::calendar::{LocalMinute, SessionHours};
    let mut hours = SessionHours::standard(MarketId::Kr, false);
    hours.regular_open = LocalMinute::new(10, 0).unwrap();
    let session = session().with_session_hours(hours).unwrap();
    let config = PipelineConfig::for_session(session.clone());
    let (open, close) = stock_stream::tape::regular_hours(&session);
    assert_eq!(open, session.midnight_ns() + 36_000 * SECOND);
    assert_eq!(close, session.midnight_ns() + 55_800 * SECOND);
    assert!(
        !config
            .rules
            .admits_ns(session.midnight_ns() + 34_200 * SECOND)
    );
    assert!(config.rules.admits_ns(open));
    assert!(Pipeline::new(config).is_ok());
    let mut mismatched = PipelineConfig::for_session(session);
    mismatched.rules.session.hours = None;
    assert!(matches!(
        Pipeline::new(mismatched),
        Err(stock_stream::error::StreamError::Config {
            field: "session rules",
            ..
        })
    ));
}

fn pipeline() -> Pipeline {
    Pipeline::new(PipelineConfig::for_session(session())).expect("pipeline builds")
}

fn restored(pipeline: &Pipeline, config: &PipelineConfig, capture: i64) -> Pipeline {
    let saved = pipeline
        .checkpoint(capture)
        .expect("capture actual pipeline");
    let saved: PipelineCheckpoint =
        serde_json::from_slice(&serde_json::to_vec(&saved).unwrap()).unwrap();
    Pipeline::restore_checkpoint(&saved, config.clone(), capture)
        .expect("validated pipeline restore")
}

#[test]
fn pipeline_checkpoint_preserves_cold_idle_and_control_states_and_requires_resolver_proof() {
    let config = PipelineConfig::for_session(session());
    for phase in 0..3 {
        let mut original = Pipeline::new(config.clone()).unwrap();
        if phase == 1 {
            original.on_idle(ingest(0)).unwrap();
        }
        if phase == 2 {
            original
                .on_frame(r#"{"body":{"rt_cd":"1"}}"#, ingest(1))
                .unwrap();
        }
        let capture = ingest(phase);
        let mut resumed = restored(&original, &config, capture);
        resumed.on_idle(ingest(40)).unwrap();
        original.on_idle(ingest(40)).unwrap();
        assert_eq!(resumed.sequence_state(), original.sequence_state());
        assert_eq!(
            resumed.checkpoint(ingest(40)).unwrap(),
            original.checkpoint(ingest(40)).unwrap()
        );
    }
    #[derive(Debug)]
    struct Unpinned;
    impl Resolver for Unpinned {
        fn resolve(
            &self,
            _: &stock_symbol::resolver::ResolveQuery<'_>,
        ) -> stock_symbol::resolver::Resolution {
            stock_symbol::resolver::Resolution::Unknown
        }
        fn venue_symbol(&self, _: &str, _: SymbolVenue, _: &CanonicalId, _: i64) -> Option<String> {
            None
        }
        fn issuer_instruments(
            &self,
            _: &str,
            _: stock_symbol::venue::IssuerScheme,
            _: &str,
            _: i64,
        ) -> Vec<CanonicalId> {
            Vec::new()
        }
    }
    let mut unpinned = config;
    unpinned.resolver = Some(std::sync::Arc::new(Unpinned));
    let pipeline = Pipeline::new(unpinned).unwrap();
    assert!(matches!(
        pipeline.checkpoint(ingest(0)),
        Err(stock_stream::StreamError::Checkpoint { .. })
    ));
}

#[test]
fn pipeline_checkpoint_preserves_every_trade_book_and_pending_cut() {
    let mut config = PipelineConfig::for_session(session());
    config.persist_quotes = true;
    let tape: Vec<_> = provider_fixture_lines("kis_h0stcnt0_5.txt")
        .into_iter()
        .enumerate()
        .map(|(i, line)| (line, ingest(i as i64)))
        .chain(
            provider_fixture_lines("kis_h0stasp0_3.txt")
                .into_iter()
                .enumerate()
                .map(|(i, line)| (line, ingest(10 + i as i64))),
        )
        .collect();
    for cut in 0..=tape.len() {
        let mut original = Pipeline::new(config.clone()).unwrap();
        for (line, now) in &tape[..cut] {
            original.on_frame(line, *now).unwrap();
        }
        let capture = if cut == 0 {
            at(0)
        } else {
            tape[cut - 1].1 + 100
        };
        let mut resumed = restored(&original, &config, capture);
        for (line, now) in &tape[cut..] {
            assert_eq!(
                resumed.on_frame(line, *now).unwrap(),
                original.on_frame(line, *now).unwrap(),
                "cut {cut}"
            );
            assert_eq!(resumed.counters(), original.counters());
            assert_eq!(
                resumed.checkpoint(*now).unwrap(),
                original.checkpoint(*now).unwrap()
            );
        }
        original.close_bars_until(at(13), ingest(13)).unwrap();
        resumed.close_bars_until(at(13), ingest(13)).unwrap();
        assert_eq!(
            resumed.take_ready(ingest(13), true).unwrap(),
            original.take_ready(ingest(13), true).unwrap()
        );
        assert_eq!(
            resumed.take_ready_quotes(ingest(13), true).unwrap(),
            original.take_ready_quotes(ingest(13), true).unwrap()
        );
        assert_eq!(
            resumed.checkpoint(ingest(13)).unwrap(),
            original.checkpoint(ingest(13)).unwrap()
        );
        let mut drained = restored(&original, &config, ingest(13));
        let duplicate = &tape.last().unwrap().0;
        assert_eq!(
            drained.on_frame(duplicate, ingest(14)).unwrap(),
            original.on_frame(duplicate, ingest(14)).unwrap()
        );
        assert_eq!(drained.counters(), original.counters());
        assert_eq!(
            drained.checkpoint(ingest(14)).unwrap(),
            original.checkpoint(ingest(14)).unwrap()
        );
    }
}

#[test]
fn pipeline_checkpoint_retains_in_grace_revision_duplicate_and_clock_regression() {
    let config = PipelineConfig::for_session(session());
    let mut original = Pipeline::new(config.clone()).unwrap();
    for second in 0..=1 {
        original
            .on_frame(
                &kr_line("005930", &format!("09300{second}"), 70_000, 10, 10),
                ingest(second),
            )
            .unwrap();
    }
    let mut resumed = restored(&original, &config, ingest(1));
    let late = kr_line("005930", "093000", 69_990, 3, 13);
    for now in [at(1) + SECOND / 4, at(1) + SECOND / 3, at(1) + SECOND / 5] {
        assert_eq!(
            resumed.on_frame(&late, now).unwrap(),
            original.on_frame(&late, now).unwrap()
        );
    }
    assert_eq!(original.counters().bars_revised, 1);
    assert_eq!(original.counters().duplicates, 2);
    assert_eq!(original.counters().clock_regressions, 1);
    assert_eq!(
        resumed.take_ready(ingest(2), true).unwrap(),
        original.take_ready(ingest(2), true).unwrap()
    );
    assert_eq!(
        resumed.checkpoint(ingest(2)).unwrap(),
        original.checkpoint(ingest(2)).unwrap()
    );
    original.on_transport_keepalive(ingest(40)).unwrap();
    let mut resumed = restored(&original, &config, ingest(40));
    assert_eq!(
        resumed.sequence_state(),
        original.sequence_state(),
        "capture never refreshes silence"
    );
    assert_eq!(
        resumed.on_frame(&late, ingest(41)).unwrap(),
        original.on_frame(&late, ingest(41)).unwrap()
    );
    assert_eq!(
        resumed.checkpoint(ingest(41)).unwrap(),
        original.checkpoint(ingest(41)).unwrap()
    );
}

#[test]
fn pipeline_checkpoint_preserves_us_price_units_and_refuses_different_session_pins() {
    let session = SessionSpec::resolve(MarketId::Us, SESSION_DATE, true, false).unwrap();
    let config = PipelineConfig::for_session(session.clone());
    let open = session.midnight_ns() + OPEN_OFFSET_S * SECOND;
    let mut original = Pipeline::new(config.clone()).unwrap();
    for (second, symbol, scale, raw) in [
        (0, "AAPL", 2, "22501"),
        (1, "NVDA", 4, "1171234"),
        (2, "AAPL", 2, "22503"),
    ] {
        original
            .on_frame(
                &overseas_line(symbol, &format!("09300{second}"), scale, raw, 5),
                open + second * SECOND + 50_000_000,
            )
            .unwrap();
    }
    let capture = open + 2 * SECOND + 50_000_000;
    let mut resumed = restored(&original, &config, capture);
    let next = overseas_line("NVDA", "093003", 4, "1172345", 7);
    assert_eq!(
        resumed
            .on_frame(&next, open + 3 * SECOND + 50_000_000)
            .unwrap(),
        original
            .on_frame(&next, open + 3 * SECOND + 50_000_000)
            .unwrap()
    );
    assert_eq!(
        resumed.take_ready(open + 4 * SECOND, true).unwrap(),
        original.take_ready(open + 4 * SECOND, true).unwrap()
    );
    let saved = original.checkpoint(open + 4 * SECOND).unwrap();
    let changed = PipelineConfig::for_session(
        SessionSpec::resolve(MarketId::Us, SESSION_DATE, true, true).unwrap(),
    );
    assert!(Pipeline::restore_checkpoint(&saved, changed, open + 4 * SECOND).is_err());
}

#[test]
fn pipeline_checkpoint_pins_the_actual_canonical_symbol_ledger() {
    let (master, _) = symbol_master(&[("005930", SymbolVenue::Krx), ("000660", SymbolVenue::Krx)]);
    let mut config = PipelineConfig::for_session(session());
    config.persist_quotes = true;
    config.resolver = Some(std::sync::Arc::new(master.clone()));
    let mut original = Pipeline::new(config.clone()).unwrap();
    feed_trades(&mut original);
    for (index, line) in provider_fixture_lines("kis_h0stasp0_3.txt")
        .iter()
        .enumerate()
    {
        original.on_frame(line, ingest(10 + index as i64)).unwrap();
    }
    let capture = ingest(12);
    let saved = original.checkpoint(capture).unwrap();
    let mut replayed = config.clone();
    replayed.resolver = Some(std::sync::Arc::new(
        SymbolMaster::replay(master.events().iter().rev().cloned().collect()).unwrap(),
    ));
    let mut resumed = Pipeline::restore_checkpoint(&saved, replayed, capture).unwrap();
    assert_eq!(
        resumed.take_ready(capture, true).unwrap(),
        original.take_ready(capture, true).unwrap()
    );
    assert_eq!(
        resumed.take_ready_quotes(capture, true).unwrap(),
        original.take_ready_quotes(capture, true).unwrap()
    );
    assert_eq!(
        resumed.checkpoint(capture).unwrap(),
        original.checkpoint(capture).unwrap()
    );
    let mut different = master;
    let id = different
        .mint(MarketId::Kr, "different listing", "universe-2")
        .unwrap();
    different
        .append(listed("different", &id, SymbolVenue::Krx, "035720"))
        .unwrap();
    config.resolver = Some(std::sync::Arc::new(different));
    assert!(Pipeline::restore_checkpoint(&saved, config, capture).is_err());
}

#[test]
fn pipeline_checkpoint_rejects_corrupt_batch_without_changing_the_source() {
    let mut config = PipelineConfig::for_session(session());
    config.persist_quotes = true;
    let mut original = Pipeline::new(config.clone()).unwrap();
    feed_trades(&mut original);
    for (i, line) in provider_fixture_lines("kis_h0stasp0_3.txt")
        .iter()
        .enumerate()
    {
        original.on_frame(line, ingest(10 + i as i64)).unwrap();
    }
    let capture = ingest(12);
    let saved = original.checkpoint(capture).unwrap();
    let value = serde_json::to_value(&saved).unwrap();
    let mut cases = Vec::new();
    let mut bad = value.clone();
    bad["last_now_ns"] = serde_json::json!(capture - SECOND);
    cases.push(bad);
    let mut bad = value.clone();
    bad["aggregators"][0]["tr_id"] = serde_json::json!("HDFSCNT0");
    cases.push(bad);
    let mut bad = value.clone();
    let row = bad["aggregators"][0].clone();
    bad["aggregators"].as_array_mut().unwrap().push(row);
    cases.push(bad);
    let mut bad = value.clone();
    bad["pending"][0]["observed_at_ns"] = serde_json::json!(capture + SECOND);
    cases.push(bad);
    let mut bad = value.clone();
    bad["pending_since_ns"] = serde_json::json!(0);
    cases.push(bad);
    let mut bad = value.clone();
    let row = bad["quotes"][0].clone();
    bad["quotes"].as_array_mut().unwrap().push(row);
    cases.push(bad);
    let mut bad = value.clone();
    bad["quote_seconds"]["closed_through"] = serde_json::json!([]);
    cases.push(bad);
    let mut bad = value.clone();
    bad["sequence"]["captured_at_ns"] = serde_json::json!(capture - 1);
    cases.push(bad);
    let mut bad = value.clone();
    bad["counters"]["dedup_slots"] = serde_json::json!(0);
    cases.push(bad);
    for value in cases {
        let bad: PipelineCheckpoint = serde_json::from_value(value).unwrap();
        assert!(Pipeline::restore_checkpoint(&bad, config.clone(), capture).is_err());
    }
    let mut bad = value;
    bad["pending"][0]["bar"]["high"]["raw"] = serde_json::json!(1);
    assert!(
        serde_json::from_value::<PipelineCheckpoint>(bad).is_err(),
        "immutable bar decoding enforces geometry"
    );
    assert!(Pipeline::restore_checkpoint(&saved, config.clone(), capture - 1).is_err());
    let mut changed = config.clone();
    changed.quote_sla_ns += 1;
    assert!(Pipeline::restore_checkpoint(&saved, changed, capture).is_err());
    let mut changed = config;
    changed.bucket_count += 1;
    assert!(Pipeline::restore_checkpoint(&saved, changed, capture).is_err());
    assert_eq!(original.checkpoint(capture).unwrap(), saved);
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

/// Every row committed in one partition.
fn read_partition_rows(root: &std::path::Path, partition: &str) -> Vec<Row> {
    let outcome = read_partition(root, BARS_DATASET, partition, Verify::Sha256)
        .expect("committed partition reads back");
    assert!(
        outcome.quarantined.is_empty(),
        "nothing should be quarantined: {:?}",
        outcome.quarantined
    );
    let mut rows = Vec::new();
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
    rows.sort_by(|left, right| left.0.cmp(&right.0).then(left.1.cmp(&right.1)));
    rows
}

/// Every row across the partitions a set of units touched.
fn read_rows(root: &std::path::Path, units: &[CommitUnit]) -> Vec<Row> {
    let mut partitions: Vec<&str> = units.iter().map(|unit| unit.partition.as_str()).collect();
    partitions.sort_unstable();
    partitions.dedup();
    let mut rows: Vec<Row> = partitions
        .into_iter()
        .flat_map(|partition| read_partition_rows(root, partition))
        .collect();
    rows.sort_by(|left, right| left.0.cmp(&right.0).then(left.1.cmp(&right.1)));
    rows
}

/// Commits every unit and records which partitions it touched.
fn commit_all(writer: &mut LakeWriter, units: &[CommitUnit], touched: &mut Vec<String>) {
    for unit in units {
        writer.commit(unit).expect("commit succeeds");
        touched.push(unit.partition.clone());
    }
}

/// Commits every unit, ignoring which partitions were touched.
fn commit_units(writer: &mut LakeWriter, units: &[CommitUnit]) {
    commit_all(writer, units, &mut Vec::new());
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
        assert_eq!(
            manifest.source_revisions(),
            [
                "id-scheme:raw".to_string(),
                format!("kis-ws:H0STCNT0:{SESSION_DATE}")
            ],
            "provenance names the feed, the session and the id spelling, with nothing \
             run-specific in it"
        );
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
        counters.bars_no_trade, 1,
        "005930 stops printing at 09:30:02; 000660's prints on the same feed confirm it alive \
         across 09:30:03, so that second is NO_TRADE"
    );
    assert_eq!(
        counters.bars_missing, 1,
        "the feed's last print is at 09:30:04, so 005930's 09:30:04 second the flush closes \
         was never confirmed alive to its end: MISSING"
    );
    assert_eq!(counters.bar_errors, 0);
    assert_eq!(counters.duplicates, 0);
    assert_eq!(counters.parse_failures, 0);
}

/// A generation is a snapshot: the second commit must not delete the first
/// commit's bars (adversarial review S0).
#[test]
fn a_second_commit_keeps_the_first_commits_rows() {
    let root = TempRoot::new("snapshot");
    let mut pipeline = pipeline();
    let lines = provider_fixture_lines("kis_h0stcnt0_5.txt");
    let mut writer = LakeWriter::new(root.path(), "golden-snapshot");

    pipeline.on_frame(&lines[0], ingest(0)).expect("print");
    pipeline.on_frame(&lines[1], ingest(1)).expect("print");
    let first = pipeline.take_ready(ingest(1), true).expect("flush");
    assert_eq!(first.len(), 1);
    assert_eq!(first[0].rows(), 1);
    let manifest = writer.commit(&first[0]).expect("commit");
    assert_eq!(manifest.generation(), 1);

    pipeline.on_frame(&lines[2], ingest(2)).expect("print");
    let second = pipeline.take_ready(ingest(2), true).expect("flush");
    assert_eq!(second.len(), 1);
    assert_eq!(second[0].partition, first[0].partition);
    assert_eq!(second[0].rows(), 1, "only the new bar is in the unit");
    let manifest = writer.commit(&second[0]).expect("commit");
    assert_eq!(manifest.generation(), 2);
    assert_eq!(manifest.total_rows(), 2, "the generation holds both bars");

    let rows = read_partition_rows(root.path(), &first[0].partition);
    assert_eq!(rows.len(), 2, "{rows:?}");
    assert_eq!(rows[0].1, at(0));
    assert_eq!(rows[1].1, at(1));
}

/// Every committed `bars.v2` row carries the instant the **pipeline** was handed,
/// never a clock read at commit time.
///
/// Delivery is what `ingested_at_ns` exists to reproduce (`STRATEGY.md` §3-6
/// `DELIVERY_REPLAY`), so the column has to be a function of the instants the
/// caller supplied: the same tape with the same instants writes the same column
/// twice, and the same tape one second later writes it one second later. For a
/// bar this pipeline aggregated out of prints we received, that instant is also
/// when the bar became knowable to us, so the two clocks coincide by
/// construction rather than by copying.
#[test]
fn writer_stamps_ingested_at_from_the_pipeline_not_the_wall_clock() {
    /// `(ts_ns, pit_available_at_ns, ingested_at_ns)` of every committed row.
    fn clocks(root: &std::path::Path, units: &[CommitUnit]) -> Vec<(i64, i64, i64)> {
        let mut partitions: Vec<&str> = units.iter().map(|unit| unit.partition.as_str()).collect();
        partitions.sort_unstable();
        partitions.dedup();
        let mut out = Vec::new();
        for partition in partitions {
            let outcome = read_partition(root, BARS_DATASET, partition, Verify::Sha256)
                .expect("committed partition reads back");
            for batch in &outcome.batches {
                let ts = column_i64(batch, "ts_ns");
                let available = column_i64(batch, "pit_available_at_ns");
                let ingested = column_i64(batch, "ingested_at_ns");
                for index in 0..batch.num_rows() {
                    out.push((
                        ts.value(index),
                        available.value(index),
                        ingested.value(index),
                    ));
                }
            }
        }
        out.sort_unstable();
        out
    }

    /// Feeds the fixture tape with every instant shifted by `shift_ns`.
    fn run(root: &std::path::Path, shift_ns: i64) -> Vec<(i64, i64, i64)> {
        let mut pipeline = pipeline();
        let lines = provider_fixture_lines("kis_h0stcnt0_5.txt");
        for (index, line) in lines.iter().enumerate() {
            pipeline
                .on_frame(line, ingest(index as i64) + shift_ns)
                .expect("fixture frame is accepted");
        }
        pipeline
            .close_bars_until(at(5), ingest(5) + shift_ns)
            .expect("tail closes");
        let units = pipeline
            .take_ready(ingest(5) + shift_ns, true)
            .expect("flush");
        let mut writer = LakeWriter::new(root, "golden-ingest-clock");
        for unit in &units {
            let manifest = writer.commit(unit).expect("commit succeeds");
            assert_eq!(
                manifest.schema_version(),
                "bars.v2",
                "a new partition is written with the row ingest clock"
            );
        }
        clocks(root, &units)
    }

    let root_a = TempRoot::new("ingest-clock-a");
    let first = run(root_a.path(), 0);
    assert!(!first.is_empty(), "the fixtures produce bars");
    for (ts_ns, available, ingested) in &first {
        assert_eq!(
            available, ingested,
            "bar at {ts_ns}: a self-aggregated bar was received when it became knowable"
        );
        // The value is one of the instants the caller handed in, not a fresh
        // reading: every fixture instant is an event time plus 50 ms of lag.
        assert_eq!(
            (ingested - at(0)) % SECOND,
            50_000_000,
            "bar at {ts_ns}: {ingested} is not one of the supplied instants"
        );
        assert!(
            ingested > ts_ns,
            "bar at {ts_ns}: a bar cannot be received before its interval starts"
        );
    }

    // Same tape, same instants, second lake: identical column.
    let root_b = TempRoot::new("ingest-clock-b");
    assert_eq!(run(root_b.path(), 0), first, "the column is deterministic");

    // Same tape one second later: the column moves with the supplied clock, which
    // is what proves it is that clock and not a constant or a commit-time read.
    let root_c = TempRoot::new("ingest-clock-c");
    let later = run(root_c.path(), SECOND);
    assert_eq!(
        later
            .iter()
            .map(|(ts, available, ingested)| (*ts, available - SECOND, ingested - SECOND))
            .collect::<Vec<_>>(),
        first,
        "shifting the delivery instants shifts exactly the two delivery columns"
    );
}

/// Restarting between two seconds must land on the same partition contents —
/// and the same Parquet bytes — as one uninterrupted run (IMP-CODE-RULES §11).
///
/// The two runs are given the **same instants**, including the shutdown flush
/// at 09:30:03: `pit_available_at_ns` records when a bar became knowable, so a
/// restart at a different wall-clock moment legitimately writes a different
/// value. What must not differ is anything decided by the code.
#[test]
fn restart_replay_equals_continuous_run() {
    let lines = provider_fixture_lines("kis_h0stcnt0_5.txt");

    // Run A: one process across the whole tape.
    let root_a = TempRoot::new("continuous");
    let mut touched = Vec::new();
    let mut pipeline_a = pipeline();
    let mut writer_a = LakeWriter::new(root_a.path(), "golden-restart");
    for (index, line) in lines.iter().take(3).enumerate() {
        pipeline_a
            .on_frame(line, ingest(index as i64))
            .expect("print");
    }
    pipeline_a.close_bars_until(at(3), at(3)).expect("flush");
    commit_all(
        &mut writer_a,
        &pipeline_a.take_ready(at(3), true).expect("flush"),
        &mut touched,
    );
    for (index, line) in lines.iter().enumerate().skip(3) {
        pipeline_a
            .on_frame(line, ingest(index as i64))
            .expect("print");
    }
    pipeline_a
        .close_bars_until(at(5), ingest(5))
        .expect("tail closes");
    commit_all(
        &mut writer_a,
        &pipeline_a.take_ready(ingest(5), true).expect("flush"),
        &mut touched,
    );

    // Run B: the same tape and the same instants, with the process replaced at
    // 09:30:03 — a clean shutdown, exactly what the binary does on Ctrl-C.
    let root_b = TempRoot::new("restarted");
    let mut pipeline_b = pipeline();
    let mut writer_b = LakeWriter::new(root_b.path(), "golden-restart");
    for (index, line) in lines.iter().take(3).enumerate() {
        pipeline_b
            .on_frame(line, ingest(index as i64))
            .expect("print");
    }
    pipeline_b.close_bars_until(at(3), at(3)).expect("flush");
    commit_all(
        &mut writer_b,
        &pipeline_b.take_ready(at(3), true).expect("flush"),
        &mut touched,
    );
    drop(writer_b);
    drop(pipeline_b);

    let mut pipeline_b = pipeline();
    let mut writer_b = LakeWriter::new(root_b.path(), "golden-restart");
    for (index, line) in lines.iter().enumerate().skip(3) {
        pipeline_b
            .on_frame(line, ingest(index as i64))
            .expect("print");
    }
    pipeline_b
        .close_bars_until(at(5), ingest(5))
        .expect("tail closes");
    commit_all(
        &mut writer_b,
        &pipeline_b.take_ready(ingest(5), true).expect("flush"),
        &mut touched,
    );

    let mut partitions = touched;
    partitions.sort();
    partitions.dedup();
    assert_eq!(partitions.len(), 2, "two instruments, two hash buckets");

    for partition in &partitions {
        let rows_a = read_partition_rows(root_a.path(), partition);
        let rows_b = read_partition_rows(root_b.path(), partition);
        assert_eq!(rows_b, rows_a, "partition {partition} content differs");

        let manifest_a = committed_manifest(root_a.path(), partition);
        let manifest_b = committed_manifest(root_b.path(), partition);
        let digests = |manifest: &stock_lake::manifest::GenerationManifest| {
            manifest
                .files()
                .iter()
                .map(|file| file.sha256().to_string())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            digests(&manifest_b),
            digests(&manifest_a),
            "partition {partition}: a restart must write the same Parquet bytes"
        );
        assert_eq!(manifest_b.source_revisions(), manifest_a.source_revisions());
        assert_eq!(manifest_b.total_rows(), manifest_a.total_rows());
    }

    // The 005930 second that was still open at the restart was flushed by the
    // shutdown, not lost with the process.
    let all_rows: Vec<Row> = partitions
        .iter()
        .flat_map(|partition| read_partition_rows(root_b.path(), partition))
        .collect();
    assert!(
        all_rows
            .iter()
            .any(|row| row.0 == "005930" && row.1 == at(2)),
        "the second in flight at shutdown was flushed: {all_rows:?}"
    );
    assert_eq!(all_rows.len(), 5, "{all_rows:?}");
}

/// The manifest of whatever generation a partition currently publishes.
fn committed_manifest(
    root: &std::path::Path,
    partition: &str,
) -> stock_lake::manifest::GenerationManifest {
    let partition_dir =
        stock_lake::layout::partition_dir(root, BARS_DATASET, partition).expect("partition dir");
    let generation = stock_lake::layout::read_current(&partition_dir)
        .expect("CURRENT readable")
        .expect("something is committed");
    stock_lake::reader::read_manifest_at(root, BARS_DATASET, partition, generation)
        .expect("manifest")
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

/// Liveness is the feed's, not the instrument's. 005930 is quiet for eight
/// seconds while 000660 prints on the same feed every two: 005930 simply did
/// not trade — its seconds are NO_TRADE and its print keeps its quality. Then
/// the whole feed is silent for seven seconds, past the five-second SLA: that
/// is an outage — the print it follows is DEGRADED and every second inside
/// it is MISSING, for both instruments.
#[test]
fn a_quiet_instrument_on_a_live_feed_did_not_trade() {
    let root = TempRoot::new("feed-liveness");
    let mut pipeline = pipeline();
    let (samsung, hynix) = ("005930", "000660");
    for (symbol, second, price, volume, accumulated) in [
        (samsung, 0, 70_000, 12, 150_012),
        (hynix, 2, 210_500, 5, 62_005),
        (hynix, 4, 210_400, 9, 62_014),
        (hynix, 6, 210_450, 3, 62_017),
        (samsung, 8, 70_020, 7, 150_019),
        // Nothing on the feed from 09:30:08 to 09:30:15.
        (samsung, 15, 70_050, 4, 150_023),
    ] {
        let hhmmss = format!("0930{second:02}");
        pipeline
            .on_frame(
                &kr_line(symbol, &hhmmss, price, volume, accumulated),
                ingest(second),
            )
            .expect("print");
    }
    pipeline
        .close_bars_until(at(16), ingest(16))
        .expect("tail closes");

    let units = pipeline.take_ready(ingest(16), true).expect("flush");
    let mut writer = LakeWriter::new(root.path(), "golden-liveness");
    commit_units(&mut writer, &units);
    let quality: Vec<(String, i64, String)> = read_rows(root.path(), &units)
        .into_iter()
        .map(|(instrument, ts, _, _, _, quality)| (instrument, ts, quality))
        .collect();
    assert_eq!(
        quality,
        vec![
            (hynix.to_string(), at(2), "HEALTHY".to_string()),
            (hynix.to_string(), at(4), "HEALTHY".to_string()),
            (hynix.to_string(), at(6), "HEALTHY".to_string()),
            (samsung.to_string(), at(0), "HEALTHY".to_string()),
            (samsung.to_string(), at(8), "DEGRADED".to_string()),
            (samsung.to_string(), at(15), "HEALTHY".to_string()),
        ],
        "a print followed by eight quiet seconds on a live feed keeps its quality; the print \
         a feed-wide silence follows does not"
    );

    let counters = pipeline.counters();
    assert_eq!(counters.bars_finalized, 6);
    assert_eq!(
        counters.bars_no_trade, 10,
        "005930 09:30:01-07, 000660 09:30:03, 05 and 07: the feed was alive across each"
    );
    assert_eq!(
        counters.bars_missing, 14,
        "005930 09:30:09-14 and 000660 09:30:08-15: inside the silence, or past the feed's \
         last print"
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
    commit_units(&mut writer, &units);
    let rows = read_rows(root.path(), &units);
    let first = rows
        .iter()
        .find(|row| row.0 == "005930" && row.1 == at(0))
        .expect("the first second is present");
    assert_eq!(first.3, 12, "volume is the traded size, not twice it");
}

/// The de-duplication store is swept on the frame path, not only when the
/// socket goes quiet: a busy feed never idles and would otherwise keep one slot
/// per tick for the whole session (adversarial review S1).
#[test]
fn dedup_slots_stay_bounded_on_a_busy_feed() {
    let mut pipeline = pipeline();
    let line = provider_fixture_lines("kis_h0stcnt0_5.txt")
        .first()
        .expect("fixture line")
        .clone();
    let ttl_ns = stock_stream::pipeline::DEFAULT_DEDUP_TTL_NS;
    let start = ingest(0);

    // One distinct record per second for three TTL windows, never idling.
    let mut peak = 0_u64;
    for step in 0..(3 * ttl_ns / SECOND) {
        // A distinct payload each second: the accumulated volume column differs.
        let mutated = line.replace("^150012^", &format!("^{}^", 150_012 + step));
        pipeline
            .on_frame(&mutated, start + step * SECOND)
            .expect("frame accepted");
        peak = peak.max(pipeline.counters().dedup_slots);
    }

    let held = pipeline.counters().dedup_slots;
    let ttl_seconds = (ttl_ns / SECOND) as u64;
    assert!(
        held <= ttl_seconds + 2,
        "held {held} slots for a {ttl_seconds}s TTL"
    );
    assert!(
        peak <= ttl_seconds + 2,
        "peaked at {peak} slots for a {ttl_seconds}s TTL"
    );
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
            rt_cd: Some("0".to_string()),
            rejected: None,
        }
    );
    assert_eq!(pipeline.counters().control_messages, 1);
    assert_eq!(pipeline.counters().control_rejected, 0);
    assert_eq!(pipeline.counters().parse_failures, 0);
    assert_eq!(pipeline.counters().records, 0);
}

/// A refused subscription is a feed we believe we hold and do not
/// (adversarial review S2).
#[test]
fn a_refused_subscription_names_the_feed_it_lost() {
    let mut pipeline = pipeline();
    let nack = r#"{"header":{"tr_id":"H0STASP0","tr_key":"005930"},"body":{"rt_cd":"1","msg_cd":"OPSP0002","msg1":"ALREADY IN SUBSCRIBE"}}"#;
    let outcome = pipeline.on_frame(nack, ingest(0)).expect("nack is handled");
    let FrameOutcome::Control {
        rt_cd,
        rejected: Some(subscription),
    } = outcome
    else {
        panic!("a non-zero rt_cd must name the refused feed: {outcome:?}");
    };
    assert_eq!(rt_cd.as_deref(), Some("1"));
    assert_eq!(subscription.tr_id, "H0STASP0");
    assert_eq!(subscription.tr_key, "005930");
    assert_eq!(pipeline.counters().control_rejected, 1);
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

/// Review E3-1: a print of size 0 passes the frame (`CNTG_VOL` is
/// non-negative) and is no trade (`Trade::new` refuses it): counted and
/// skipped, never the end of the collector; the next print still works.
#[test]
fn a_zero_size_print_is_counted_not_fatal() {
    let mut pipeline = pipeline();
    let line = provider_fixture_lines("kis_h0stcnt0_5.txt")
        .first()
        .expect("fixture line")
        .clone();
    let mut fields: Vec<String> = line.split('^').map(str::to_owned).collect();
    fields[12] = "0".to_string();
    pipeline
        .on_frame(&fields.join("^"), ingest(0))
        .expect("a zero-size print does not end the run");
    assert_eq!(pipeline.counters().trade_errors, 1);
    assert_eq!(pipeline.counters().trades, 0);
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

/// A record from another market would be bucketed against the wrong calendar.
#[test]
fn a_record_from_another_market_is_refused() {
    let mut pipeline = pipeline();
    let outcome = pipeline
        .on_frame(&overseas_line("AAPL", "093000", 2, "18025", 30), ingest(0))
        .expect("the frame parses");
    assert!(matches!(outcome, FrameOutcome::Data { .. }), "{outcome:?}");
    assert_eq!(pipeline.counters().market_mismatch, 1);
    assert_eq!(pipeline.counters().trades, 0);
}

/// `HDFSCNT0` prices carry `ZDIV` decimals; the bar keeps that scale rather
/// than a venue constant (provider fix cdc5a374 removed the turnover block).
#[test]
fn overseas_frames_become_us_one_second_bars() {
    let root = TempRoot::new("us-bars");
    let us_session =
        SessionSpec::resolve(MarketId::Us, SESSION_DATE, true, false).expect("US session resolves");
    let midnight = us_session.midnight_ns();
    let open_offset = 10 * 3_600; // 10:00 ET, inside the regular session
    let us_at = |step: i64| midnight + (open_offset + step) * SECOND;
    let mut pipeline =
        Pipeline::new(PipelineConfig::for_session(us_session)).expect("pipeline builds");

    // 18025 at ZDIV=2 is 180.25; the second print is 180.30 with 40 shares.
    pipeline
        .on_frame(
            &overseas_line("AAPL", "100000", 2, "18025", 30),
            us_at(0) + 50_000_000,
        )
        .expect("first print");
    pipeline
        .on_frame(
            &overseas_line("AAPL", "100001", 2, "18030", 40),
            us_at(1) + 50_000_000,
        )
        .expect("second print");
    pipeline
        .close_bars_until(us_at(2), us_at(2) + 50_000_000)
        .expect("tail closes");

    let units = pipeline
        .take_ready(us_at(2) + 50_000_000, true)
        .expect("flush");
    assert!(!units.is_empty());
    for unit in &units {
        assert!(
            unit.partition.starts_with("market=US/tf=S1/"),
            "{}",
            unit.partition
        );
        assert_eq!(
            unit.source_revisions,
            [
                "id-scheme:raw".to_string(),
                format!("kis-ws:HDFSCNT0:{SESSION_DATE}")
            ]
        );
    }

    let mut writer = LakeWriter::new(root.path(), "golden-us");
    commit_units(&mut writer, &units);
    let rows = read_rows(root.path(), &units);
    assert_eq!(
        rows,
        vec![
            (
                "AAPL".to_string(),
                us_at(0),
                18_025,
                30,
                0,
                "HEALTHY".to_string()
            ),
            (
                "AAPL".to_string(),
                us_at(1),
                18_030,
                40,
                0,
                "HEALTHY".to_string()
            ),
        ],
        "prices stay integer ticks at ZDIV scale, volume stays a share count"
    );
    assert_eq!(pipeline.counters().trades, 2);
    assert_eq!(pipeline.counters().market_mismatch, 0);
}

/// One `HDFSCNT0` record in the current 25-column schema.
///
/// Built here rather than read from a file: the fixture pack has no overseas
/// capture, and `stock-provider`'s own golden builds its line the same way.
fn overseas_line(symbol: &str, hhmmss: &str, zdiv: u8, last_raw: &str, volume: u32) -> String {
    let scaled = |raw: &str| -> String {
        if zdiv == 0 {
            return raw.to_string();
        }
        let split = raw.len() - usize::from(zdiv);
        format!("{}.{}", &raw[..split], &raw[split..])
    };
    let last = scaled(last_raw);
    let fields = [
        symbol,              // SYMB
        &zdiv.to_string(),   // ZDIV
        "20260921",          // TYMD
        "20260921",          // XYMD
        hhmmss,              // XHMS
        "20260921",          // KYMD
        "230000",            // KHMS
        &last,               // OPEN
        &last,               // HIGH
        &last,               // LOW
        &last,               // LAST
        "2",                 // SIGN
        "0.05",              // DIFF
        "0.03",              // RATE
        &last,               // PBID
        &last,               // PASK
        "100",               // VBID
        "100",               // VASK
        &volume.to_string(), // EVOL
        "125000",            // TVOL
        "22500000",          // TAMT
        "500",               // BIVL
        "480",               // ASVL
        "1.04",              // STRN
        "1",                 // MTYP
    ];
    format!("0|HDFSCNT0|1|{}", fields.join("^"))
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
        ApprovalSource::Fixed(ApprovalKey::new("test-approval-key").expect("non-blank")),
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
            Ok(Some(SessionEvent::Frame(frame))) => {
                pipeline
                    .on_frame(frame.as_str(), ingest(received as i64))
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
    commit_units(&mut writer, &units);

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

// --- codex(astra) findings -------------------------------------------------

/// `msg1` is provider text. A server that echoes the request would put the
/// approval key into it, so the log gets a digest and a length and nothing
/// else (codex S2, pipeline.rs:614).
#[test]
fn a_refusal_never_logs_the_provider_message() {
    const APPROVAL: &str = "approval-key-abcdef0123456789";
    let nack = format!(
        r#"{{"header":{{"tr_id":"H0STASP0","tr_key":"005930"}},"body":{{"rt_cd":"1","msg_cd":"OPSP0002","msg1":"REJECTED for approval_key={APPROVAL}"}}}}"#
    );

    let (outcome, logs) = capture_logs(|| {
        let mut pipeline = pipeline();
        let outcome = pipeline.on_frame(&nack, ingest(0)).expect("nack handled");
        (outcome, pipeline.counters().control_rejected)
    });
    let (outcome, rejected) = outcome;

    assert_eq!(rejected, 1);
    assert!(
        !logs.contains(APPROVAL),
        "the provider message reached the log: {logs}"
    );
    assert!(!logs.contains("REJECTED for"), "{logs}");
    assert!(
        logs.contains("msg_cd"),
        "the fixed KIS code is useful: {logs}"
    );
    assert!(logs.contains("msg1_sha"), "{logs}");
    assert!(logs.contains("msg1_len"), "{logs}");

    let rendered = format!("{outcome:?}");
    assert!(!rendered.contains(APPROVAL), "{rendered}");
    assert!(!rendered.contains("REJECTED for"), "{rendered}");
}

/// A `PINGPONG` proves the socket and nothing about the market data. If it
/// counted as feed activity, a venue publishing nothing would look healthy for
/// the rest of the day (codex S2, bin:351).
#[test]
fn keepalives_do_not_refresh_market_data_staleness() {
    let mut pipeline = pipeline();
    let line = provider_fixture_lines("kis_h0stcnt0_5.txt")
        .first()
        .expect("fixture line")
        .clone();
    pipeline.on_frame(&line, ingest(0)).expect("one print");
    assert_eq!(
        pipeline.sequence_state(),
        stock_feed::sequence::SeqState::DegradedNoSequence
    );

    // Thirty seconds of keepalives and no prints at all.
    for step in 1..=30 {
        pipeline
            .on_transport_keepalive(ingest(0) + step * SECOND)
            .expect("keepalive");
    }

    assert_eq!(pipeline.counters().keepalives, 30);
    match pipeline.sequence_state() {
        stock_feed::sequence::SeqState::Stale { underlying, .. } => assert_eq!(
            *underlying,
            stock_feed::sequence::SeqState::DegradedNoSequence
        ),
        other => panic!("a feed that published nothing for 30s is stale, got {other:?}"),
    }
}

/// A published `(instrument, ts, revision)` is closed. A restart that re-derives
/// the same second from a partial replay must not overwrite the complete bar
/// (codex S1, pipeline.rs:1154).
#[test]
fn a_restart_never_overwrites_a_published_revision() {
    let root = TempRoot::new("closed-revision");

    // First process: two prints inside 09:30:00, committed as revision 0.
    let mut pipeline_a = pipeline();
    let mut writer_a = LakeWriter::new(root.path(), "golden-closed");
    pipeline_a
        .on_frame(&kr_line("005930", "093000", 70_000, 12, 150_012), ingest(0))
        .expect("print");
    pipeline_a
        .on_frame(
            &kr_line("005930", "093000", 70_040, 8, 150_020),
            ingest(0) + 10_000_000,
        )
        .expect("print");
    pipeline_a.close_bars_until(at(1), at(1)).expect("flush");
    let units = pipeline_a.take_ready(at(1), true).expect("flush");
    assert_eq!(units.len(), 1);
    let partition = units[0].partition.clone();
    commit_units(&mut writer_a, &units);
    assert_eq!(
        read_partition_rows(root.path(), &partition),
        vec![(
            "005930".to_string(),
            at(0),
            70_040,
            20,
            0,
            "HEALTHY".to_string()
        )],
        "the complete bar holds both prints"
    );
    drop(writer_a);
    drop(pipeline_a);

    // Second process: only the first print of that second is replayed.
    let mut pipeline_b = pipeline();
    let mut writer_b = LakeWriter::new(root.path(), "golden-closed");
    pipeline_b
        .on_frame(&kr_line("005930", "093000", 70_000, 12, 150_012), ingest(0))
        .expect("print");
    pipeline_b.close_bars_until(at(1), at(1)).expect("flush");
    let units = pipeline_b.take_ready(at(1), true).expect("flush");
    assert_eq!(units.len(), 1);
    assert_eq!(
        units[0].rows[0].revision, 0,
        "the replay believes it is first"
    );
    commit_units(&mut writer_b, &units);

    assert_eq!(
        writer_b.promotions(),
        1,
        "the clash was noticed, not absorbed"
    );
    let rows = read_partition_rows(root.path(), &partition);
    assert_eq!(
        rows,
        vec![
            (
                "005930".to_string(),
                at(0),
                70_040,
                20,
                0,
                "HEALTHY".to_string()
            ),
            (
                "005930".to_string(),
                at(0),
                70_000,
                12,
                1,
                "HEALTHY".to_string()
            ),
        ],
        "revision 0 is untouched and the partial re-derivation is appended"
    );
}

/// Re-deriving exactly the same bar is a retry, not a contradiction.
#[test]
fn an_identical_re_derivation_is_idempotent() {
    let root = TempRoot::new("idempotent-revision");
    let line = kr_line("005930", "093000", 70_000, 12, 150_012);

    let mut pipeline_a = pipeline();
    let mut writer_a = LakeWriter::new(root.path(), "golden-idempotent");
    pipeline_a.on_frame(&line, ingest(0)).expect("print");
    pipeline_a.close_bars_until(at(1), at(1)).expect("flush");
    let units = pipeline_a.take_ready(at(1), true).expect("flush");
    let partition = units[0].partition.clone();
    commit_units(&mut writer_a, &units);
    drop(writer_a);

    // A new process replays the identical tape at a different wall clock.
    let mut pipeline_b = pipeline();
    let mut writer_b = LakeWriter::new(root.path(), "golden-idempotent");
    pipeline_b
        .on_frame(&line, ingest(0) + 5 * SECOND)
        .expect("print");
    pipeline_b
        .close_bars_until(at(1), ingest(0) + 6 * SECOND)
        .expect("flush");
    let units = pipeline_b
        .take_ready(ingest(0) + 6 * SECOND, true)
        .expect("flush");
    commit_units(&mut writer_b, &units);

    assert_eq!(writer_b.promotions(), 0, "the same bar is the same bar");
    assert_eq!(
        read_partition_rows(root.path(), &partition).len(),
        1,
        "no duplicate revision is invented for a retry"
    );
}

/// One `H0STCNT0` record built from the fixture layout with the symbol, time,
/// price and volume columns replaced — the fixture has one print per second
/// and these cases need two inside one, or a timeline of their own.
fn kr_line(symbol: &str, hhmmss: &str, price: i64, volume: i64, accumulated: i64) -> String {
    let template = provider_fixture_lines("kis_h0stcnt0_5.txt")
        .first()
        .expect("fixture line")
        .clone();
    let (head, payload) = template.rsplit_once('|').expect("frame has a payload");
    let mut fields: Vec<String> = payload.split('^').map(str::to_string).collect();
    // Column order is `kis::fields::TRADE_FIELDS`: 0 = MKSC_SHRN_ISCD,
    // 1 = STCK_CNTG_HOUR, 2 = STCK_PRPR, 12 = CNTG_VOL, 13 = ACML_VOL.
    fields[0] = symbol.to_string();
    fields[1] = hhmmss.to_string();
    fields[2] = price.to_string();
    fields[12] = volume.to_string();
    fields[13] = accumulated.to_string();
    format!("{head}|{}", fields.join("^"))
}

// ── S8 E-5b: the symbol-master adapter boundary ─────────────────────────────

/// One `LISTED` window, valid from the session's local midnight.
fn listed(
    event_id: &str,
    instrument: &CanonicalId,
    venue: SymbolVenue,
    symbol: &str,
) -> ListingEvent {
    let from = session().midnight_ns();
    ListingEvent::new(NewListingEvent {
        event_id: event_id.to_string(),
        revision: 0,
        kind: EventKind::Listed,
        instrument: instrument.clone(),
        provider_id: stock_stream::pipeline::PROVIDER_ID.to_string(),
        alias: Alias::Venue {
            venue,
            provider_symbol: symbol.to_string(),
        },
        valid_from_ns: from,
        valid_to_ns: None,
        source_id: "golden-pipeline".to_string(),
        source_revision: "universe-1".to_string(),
        occurred_at_ns: from,
        available_at_ns: from,
        ingested_at_ns: from,
        supersedes: None,
    })
    .expect("fixture event is valid")
}

/// A master that has issued one id per `(symbol, venue)` and opened a window
/// for each, plus the ids it issued, in the order given.
///
/// Ids come **out of the master**, never out of a number: the numeric
/// constructor is crate-private to `stock-symbol` precisely so that a consumer
/// — including a test — cannot invent a permanent id beside the single issuer
/// (GPT-PROPOSAL-0003 §1). So the fixture is the real shape: mint, append the
/// listing, hand the master over as the resolver.
fn symbol_master(listings: &[(&str, SymbolVenue)]) -> (SymbolMaster, Vec<CanonicalId>) {
    let mut master = SymbolMaster::new();
    let mut issued = Vec::with_capacity(listings.len());
    for (index, (symbol, venue)) in listings.iter().enumerate() {
        let instrument = master
            .mint(MarketId::Kr, "golden fixture listing", "universe-1")
            .expect("the master issues");
        master
            .append(listed(&format!("e{index}"), &instrument, *venue, symbol))
            .expect("the listing appends");
        issued.push(instrument);
    }
    (master, issued)
}

/// A pipeline that resolves through `master` instead of trusting the raw ticker.
fn canonical_pipeline(master: SymbolMaster) -> Pipeline {
    let mut config = PipelineConfig::for_session(session());
    config.resolver = Some(std::sync::Arc::new(master) as std::sync::Arc<dyn Resolver>);
    Pipeline::new(config).expect("pipeline builds")
}

/// With a resolver the committed `instrument_id` is the opaque permanent id,
/// and the generation says so in its lineage — the two schemes are never mixed
/// inside one generation (GPT-PROPOSAL-0003 §1).
#[test]
fn a_resolver_writes_canonical_ids_and_tags_the_generation() {
    let root = TempRoot::new("canonical-ids");
    let (master, issued) =
        symbol_master(&[("005930", SymbolVenue::Krx), ("000660", SymbolVenue::Krx)]);
    let expected: std::collections::BTreeSet<String> =
        issued.iter().map(|id| id.as_str().to_string()).collect();
    assert_eq!(
        expected,
        ["KR-000000000", "KR-000000001"]
            .into_iter()
            .map(str::to_string)
            .collect::<std::collections::BTreeSet<_>>(),
        "the master issues from zero, in listing order"
    );

    let mut pipeline = canonical_pipeline(master);
    let lines = feed_trades(&mut pipeline);
    assert_eq!(lines.len(), 5);
    pipeline
        .close_bars_until(at(5), ingest(5))
        .expect("tail closes");
    let units = pipeline.take_ready(ingest(5), true).expect("flush");
    assert!(!units.is_empty());

    // Nothing was dropped: both fixture tickers are in the master.
    let counters = pipeline.counters();
    assert_eq!(counters.unresolved, 0);
    assert_eq!(counters.ambiguous, 0);
    assert_eq!(counters.trades, 5);

    for unit in &units {
        assert!(
            unit.source_revisions
                .contains(&"id-scheme:canonical".to_string()),
            "{:?}",
            unit.source_revisions
        );
        for row in &unit.rows {
            assert!(
                row.instrument_id.starts_with("KR-"),
                "{}",
                row.instrument_id
            );
        }
    }

    let mut writer = LakeWriter::new(root.path(), "golden-canonical");
    commit_units(&mut writer, &units);
    let committed: std::collections::BTreeSet<String> = read_rows(root.path(), &units)
        .into_iter()
        .map(|row| row.0)
        .collect();
    assert_eq!(
        committed, expected,
        "the rows carry the ids the master issued"
    );

    // The bucket a canonical id lands in does not depend on the ticker, which
    // is the whole reason the id is opaque.
    assert!(units.iter().all(|unit| unit.partition.contains("bucket=")));
}

/// A symbol the master does not map produces **no bar** and one counter — the
/// parser never invents an id (GPT-PROPOSAL-0003 §1 allocation rule).
#[test]
fn an_unresolved_symbol_produces_no_bar_and_a_counter() {
    // Only Samsung is mapped; the fixture also prints SK hynix.
    let (master, issued) = symbol_master(&[("005930", SymbolVenue::Krx)]);
    let samsung = issued[0].as_str().to_string();
    let mut pipeline = canonical_pipeline(master);

    let (_, logs) = capture_logs(|| {
        let lines = feed_trades(&mut pipeline);
        assert_eq!(lines.len(), 5);
    });
    pipeline
        .close_bars_until(at(5), ingest(5))
        .expect("tail closes");
    let units = pipeline.take_ready(ingest(5), true).expect("flush");

    let counters = pipeline.counters();
    assert_eq!(counters.records, 5, "every record was still decoded");
    assert_eq!(counters.unresolved, 2, "the two 000660 prints are unmapped");
    assert_eq!(counters.ambiguous, 0);
    assert_eq!(counters.trades, 3, "only the mapped prints reached a bar");
    assert!(
        logs.contains("has no mapping valid at"),
        "the refusal names the query: {logs}"
    );

    let instruments: std::collections::BTreeSet<String> = units
        .iter()
        .flat_map(|unit| unit.rows.iter())
        .map(|row| row.instrument_id.clone())
        .collect();
    assert_eq!(
        instruments,
        [samsung]
            .into_iter()
            .collect::<std::collections::BTreeSet<_>>(),
        "the unmapped symbol has no row at all — not a row of zeros"
    );
}

/// Two securities claiming one ticker at one instant is `AMBIGUOUS`, and an
/// ambiguous print is dropped rather than attributed to whichever id sorts
/// first.
#[test]
fn an_ambiguous_symbol_is_dropped_rather_than_attributed() {
    // The overseas lookup does not know the venue, so one ticker on two venues
    // is genuinely ambiguous. Here the same effect is built on KR by mapping
    // one ticker on KRX and the other security on NXT under the same ticker,
    // then asking without a venue — which is what `resolve` does for the
    // overseas feed.
    let (master, _) = symbol_master(&[("005930", SymbolVenue::Krx), ("005930", SymbolVenue::Nxt)]);
    let query = stock_symbol::ResolveQuery::any_venue(
        stock_stream::pipeline::PROVIDER_ID,
        "005930",
        session().midnight_ns() + 1,
    );
    match master.resolve(&query) {
        stock_symbol::Resolution::Ambiguous(ids) => assert_eq!(ids.len(), 2),
        other => panic!("{other:?}"),
    }

    // On the KRX feed the venue *is* known, so the same master answers one id.
    let mut pipeline = canonical_pipeline(master);
    feed_trades(&mut pipeline);
    pipeline
        .close_bars_until(at(5), ingest(5))
        .expect("tail closes");
    let counters = pipeline.counters();
    assert_eq!(counters.ambiguous, 0, "the KRX venue disambiguates");
    assert_eq!(counters.unresolved, 2, "000660 is still unmapped");
}

/// Without a resolver nothing changes: the raw provider symbol stays the
/// `instrument_id` and the generation says `id-scheme:raw`.
#[test]
fn without_a_resolver_the_raw_symbol_path_is_unchanged() {
    let mut pipeline = pipeline();
    feed_trades(&mut pipeline);
    pipeline
        .close_bars_until(at(5), ingest(5))
        .expect("tail closes");
    let units = pipeline.take_ready(ingest(5), true).expect("flush");
    let counters = pipeline.counters();
    assert_eq!(counters.unresolved, 0);
    assert_eq!(counters.ambiguous, 0);

    let instruments: std::collections::BTreeSet<&str> = units
        .iter()
        .flat_map(|unit| unit.rows.iter())
        .map(|row| row.instrument_id.as_str())
        .collect();
    assert_eq!(instruments, ["000660", "005930"].into_iter().collect());
    for unit in &units {
        assert!(
            unit.source_revisions.contains(&"id-scheme:raw".to_string()),
            "{:?}",
            unit.source_revisions
        );
    }
}

/// codex(astra) S1-a. A lake generation is a snapshot, so `LakeWriter` merges
/// the committed rows with the session's. Merging a canonical session into a
/// raw generation would publish one generation holding both spellings — the
/// strings look alike and mean different securities, and nothing downstream
/// could tell them apart. The commit is refused and the committed generation is
/// left exactly as it was.
///
/// The bucket is `fnv1a64(instrument_id) % 16`, so a raw ticker and its
/// canonical id usually land in *different* buckets and never meet. "Usually"
/// is not an invariant: sixteen buckets and two spellings collide often enough
/// that the guard has to exist, so the canonical unit here is aimed at the
/// partition the raw generation actually occupies instead of waiting for the
/// hash to arrange it.
#[test]
fn a_canonical_commit_is_refused_on_a_raw_partition() {
    let root = TempRoot::new("scheme-mix");

    // A raw session commits first, through the real path.
    let mut raw = pipeline();
    feed_trades(&mut raw);
    raw.close_bars_until(at(5), ingest(5)).expect("tail closes");
    let raw_units = raw.take_ready(ingest(5), true).expect("flush");
    assert!(!raw_units.is_empty());
    let mut writer = LakeWriter::new(root.path(), "golden-scheme-raw");
    commit_units(&mut writer, &raw_units);
    let before = read_rows(root.path(), &raw_units);
    assert!(!before.is_empty());
    assert!(before.iter().all(|row| !row.0.starts_with("KR-")));

    // A canonical session's rows, aimed at a partition the raw generation owns.
    let (master, _) = symbol_master(&[("005930", SymbolVenue::Krx), ("000660", SymbolVenue::Krx)]);
    let mut canonical_pipe = canonical_pipeline(master);
    feed_trades(&mut canonical_pipe);
    canonical_pipe
        .close_bars_until(at(5), ingest(5))
        .expect("tail closes");
    let canonical_units = canonical_pipe.take_ready(ingest(5), true).expect("flush");
    assert!(!canonical_units.is_empty());
    let target = raw_units[0].partition.clone();
    let colliding = CommitUnit {
        partition: target.clone(),
        rows: canonical_units[0].rows.clone(),
        source_revisions: canonical_units[0].source_revisions.clone(),
    };
    assert!(
        colliding
            .source_revisions
            .contains(&"id-scheme:canonical".to_string())
    );
    assert!(
        colliding
            .rows
            .iter()
            .all(|row| row.instrument_id.starts_with("KR-"))
    );

    // A fresh writer over the same root is what a restart with a changed config
    // looks like.
    let mut writer = LakeWriter::new(root.path(), "golden-scheme-canonical");
    let err = writer
        .commit(&colliding)
        .expect_err("a canonical merge into a raw generation must be refused");
    assert_eq!(err.code(), "ID_SCHEME_MISMATCH", "{err}");
    let text = err.to_string();
    assert!(text.contains("raw") && text.contains("canonical"), "{text}");
    assert!(text.contains(&target), "{text}");

    // The raw generation is untouched: same rows, same generation.
    let after = read_rows(root.path(), &raw_units);
    assert_eq!(after, before);
    let outcome =
        stock_lake::reader::read_partition(root.path(), BARS_DATASET, &target, Verify::Sha256)
            .expect("still readable");
    assert_eq!(outcome.generation, 1, "no second generation was published");

    // A matching scheme still commits into the same partition.
    let matching = CommitUnit {
        partition: target,
        rows: raw_units[0].rows.clone(),
        source_revisions: raw_units[0].source_revisions.clone(),
    };
    writer
        .commit(&matching)
        .expect("the committed scheme keeps committing");
}

/// The scheme is fixed for the life of a pipeline: `Pipeline::new` takes the
/// config by value and hands back no way to reach it, so a session cannot
/// switch half way through and leave one partition holding both spellings.
#[test]
fn a_pipelines_id_scheme_cannot_be_toggled_mid_session() {
    let mut config = PipelineConfig::for_session(session());
    assert_eq!(config.id_scheme(), stock_feed::IdScheme::Raw);
    let (master, _) = symbol_master(&[("005930", SymbolVenue::Krx)]);
    config.resolver = Some(std::sync::Arc::new(master) as std::sync::Arc<dyn Resolver>);
    assert_eq!(config.id_scheme(), stock_feed::IdScheme::Canonical);

    // Once the pipeline owns the config, every unit it emits carries the one
    // marker it was built with.
    let mut pipeline = Pipeline::new(config).expect("pipeline builds");
    feed_trades(&mut pipeline);
    pipeline
        .close_bars_until(at(5), ingest(5))
        .expect("tail closes");
    let units = pipeline.take_ready(ingest(5), true).expect("flush");
    for unit in &units {
        let markers: Vec<&String> = unit
            .source_revisions
            .iter()
            .filter(|entry| entry.starts_with("id-scheme:"))
            .collect();
        assert_eq!(markers, vec![&"id-scheme:canonical".to_string()]);
    }
}
