//! Golden: the book's end-of-second rows in the lake (`quotes.v2`,
//! `stock_stream::quotes`).
//!
//! Books enter through `Pipeline::on_frame` exactly as the collector hands
//! them over — the recorded `H0STASP0` pack read in place from
//! `stock-provider/tests/fixtures/feed/`, and lines built on its layout where
//! a case needs a book the pack does not hold — and leave through
//! `QuoteWriter` into real lake generations, read back with
//! `read_committed_quotes`.
//!
//! What this file proves:
//!
//! * a row is the last book of its second, with that book's own clocks, and a
//!   second without a book writes nothing;
//! * a locked, crossed, one-sided or empty book is a row labelled with its
//!   condition — an absent side is NULL in both its columns, never `0` — and
//!   the conditions without a usable quote are counted;
//! * a quiet second closes one quote SLA after its end and not a nanosecond
//!   earlier, and a book for a closed second is late: counted, never written;
//! * a restart between seconds writes the bytes an uninterrupted run writes,
//!   and a restart inside a second appends a revision instead of overwriting;
//! * a row that breaks the `quotes.v2` contract is refused, not written;
//! * without `persist_quotes` nothing is held;
//! * a print is the book of a name off the book feed, once the collector has
//!   stated the book set — never of a name on it (FIX-1021 §2-5).

mod common;

use stock_domain::lake::INTRADAY_DEFAULT_BUCKETS;
use stock_domain::market::MarketId;
use stock_lake::manifest::GenerationManifest;
use stock_provider::kis::fields::{QUOTE_FIELDS, index_of};
use stock_provider::quote::QuoteQualityKind;
use stock_stream::StreamError;
use stock_stream::config::SessionSpec;
use stock_stream::pipeline::{DEFAULT_QUOTE_SLA_NS, FrameOutcome, Pipeline, PipelineConfig};
use stock_stream::quotes::{
    LadderLevel, QUOTES_V3, QuoteCommitUnit, QuoteRow, QuoteWriter, quotes_partition,
    read_committed_quotes, read_committed_quotes_of,
};

use common::{TempRoot, provider_fixture_lines};

const SECOND: i64 = 1_000_000_000;
const MS: i64 = 1_000_000;
const SESSION_DATE: &str = "2026-09-21";
/// 09:30:00 exchange-local, as seconds past local midnight.
const OPEN_OFFSET_S: i64 = 9 * 3_600 + 30 * 60;

fn session() -> SessionSpec {
    SessionSpec::resolve(MarketId::Kr, SESSION_DATE, true, false).expect("KR session resolves")
}

/// A pipeline that persists books and hands over every closed row at once
/// (`batch_rows` 1), so a close is visible the moment it happens.
fn pipeline() -> Pipeline {
    Pipeline::new(PipelineConfig {
        persist_quotes: true,
        batch_rows: 1,
        ..PipelineConfig::for_session(session())
    })
    .expect("pipeline builds")
}

/// `09:30:SS` on the session date, as an epoch instant.
fn at(seconds_past_open: i64) -> i64 {
    session().midnight_ns() + (OPEN_OFFSET_S + seconds_past_open) * SECOND
}

/// `HHMMSS` of `09:30:00 + seconds_past_open`.
fn hhmmss(seconds_past_open: i64) -> String {
    let t = OPEN_OFFSET_S + seconds_past_open;
    format!("{:02}{:02}{:02}", t / 3_600, t / 60 % 60, t % 60)
}

/// One `H0STASP0` record on the fixture pack's layout with the symbol, the
/// time and both ladders replaced; levels past the given ones are the venue's
/// zero padding. Columns are found by name in the official field list.
fn book_line(symbol: &str, time: &str, bids: &[(i64, i64)], asks: &[(i64, i64)]) -> String {
    let template = provider_fixture_lines("kis_h0stasp0_3.txt")
        .first()
        .expect("fixture line")
        .clone();
    let (head, payload) = template.rsplit_once('|').expect("frame has a payload");
    let mut fields: Vec<String> = payload.split('^').map(str::to_string).collect();
    let mut set = |name: &str, value: String| fields[index_of(&QUOTE_FIELDS, name)] = value;
    set("MKSC_SHRN_ISCD", symbol.to_string());
    set("BSOP_HOUR", time.to_string());
    for level in 0..10 {
        let (bid, bid_size) = bids.get(level).copied().unwrap_or((0, 0));
        let (ask, ask_size) = asks.get(level).copied().unwrap_or((0, 0));
        set(&format!("BIDP{}", level + 1), bid.to_string());
        set(&format!("BIDP_RSQN{}", level + 1), bid_size.to_string());
        set(&format!("ASKP{}", level + 1), ask.to_string());
        set(&format!("ASKP_RSQN{}", level + 1), ask_size.to_string());
    }
    format!("{head}|{}", fields.join("^"))
}

/// A one-level book of `symbol` at `09:30:SS`.
fn book(symbol: &str, second: i64, bid: (i64, i64), ask: (i64, i64)) -> String {
    book_line(symbol, &hhmmss(second), &[bid], &[ask])
}

fn us_book(second: i64) -> String {
    use stock_provider::kis::fields::OVERSEAS_QUOTE_FIELDS;
    let mut fields = vec!["0".to_string(); OVERSEAS_QUOTE_FIELDS.len()];
    let mut set = |name: &str, value: &str| {
        fields[index_of(&OVERSEAS_QUOTE_FIELDS, name)] = value.to_string();
    };
    set("symb", "AAPL");
    set("zdiv", "4");
    set("xymd", "20260921");
    set("xhms", &hhmmss(second));
    set("kymd", "20260921");
    set("khms", "223010");
    set("bvol", "1200");
    set("avol", "900");
    set("pbid1", "193.4500");
    set("vbid1", "300");
    set("pask1", "193.4700");
    set("vask1", "200");
    format!("0|HDFSASP0|1|{}", fields.join("^"))
}

#[test]
fn a_book_from_another_market_never_becomes_the_latest_quote() {
    let us = SessionSpec::resolve(MarketId::Us, SESSION_DATE, true, false).unwrap();
    let received = us.midnight_ns() + (OPEN_OFFSET_S + 10) * SECOND + 50 * MS;
    for (market, line, id) in [
        (MarketId::Kr, us_book(10), "AAPL"),
        (
            MarketId::Us,
            book("005930", 10, (70_000, 5), (70_010, 6)),
            "005930",
        ),
    ] {
        for persist_quotes in [false, true] {
            let target = SessionSpec::resolve(market, SESSION_DATE, true, false).unwrap();
            let mut config = PipelineConfig::for_session(target);
            config.persist_quotes = persist_quotes;
            let mut pipeline = Pipeline::new(config).unwrap();
            feed(&mut pipeline, &line, received);
            let id = stock_domain::instrument::InstrumentId::new(id).unwrap();
            assert!(
                pipeline.latest_quote(&id).is_none(),
                "foreign book is not a {market:?} fact"
            );
            assert_eq!(pipeline.counters().market_mismatch, 1);
            assert_eq!(pipeline.counters().quotes, 0);
            assert!(
                pipeline
                    .take_ready_quotes(received, true)
                    .unwrap()
                    .is_empty()
            );
            assert!(pipeline.checkpoint(received).is_ok());
        }
    }
}

#[test]
fn checkpointed_us_books_keep_open_closed_and_late_seconds() {
    let us = SessionSpec::resolve(MarketId::Us, SESSION_DATE, true, false).unwrap();
    let mut config = PipelineConfig::for_session(us.clone());
    config.persist_quotes = true;
    let at_us = |second| us.midnight_ns() + (OPEN_OFFSET_S + second) * SECOND;
    let mut original = Pipeline::new(config.clone()).unwrap();
    for second in [10, 11] {
        feed(&mut original, &us_book(second), at_us(second) + 50 * MS);
    }
    let capture = at_us(11) + 50 * MS;
    let saved = original.checkpoint(capture).unwrap();
    let mut bad = serde_json::to_value(&saved).unwrap();
    bad["quote_seconds"]["open"][0]["quality"] = serde_json::json!("STALE");
    let bad: stock_stream::pipeline::PipelineCheckpoint = serde_json::from_value(bad).unwrap();
    assert!(
        Pipeline::restore_checkpoint(&bad, config.clone(), capture).is_err(),
        "book second cannot fabricate stale quality independently of its original receipt"
    );
    let saved = serde_json::from_slice(&serde_json::to_vec(&saved).unwrap()).unwrap();
    let mut resumed = Pipeline::restore_checkpoint(&saved, config.clone(), capture).unwrap();
    assert_eq!(
        resumed.take_ready_quotes(capture, true).unwrap(),
        original.take_ready_quotes(capture, true).unwrap()
    );
    for second in [10, 12] {
        // A changed past book bypasses content dedup and must still be late.
        let line = us_book(second).replace("193.4700", "193.4800");
        let now = at_us(12) + 50 * MS;
        assert_eq!(
            resumed.on_frame(&line, now).unwrap(),
            original.on_frame(&line, now).unwrap()
        );
    }
    assert_eq!(original.counters().quotes_late, 1);
    assert_eq!(
        resumed.checkpoint(at_us(12) + 50 * MS).unwrap(),
        original.checkpoint(at_us(12) + 50 * MS).unwrap()
    );
    assert_eq!(
        resumed.take_ready_quotes(at_us(15), true).unwrap(),
        original.take_ready_quotes(at_us(15), true).unwrap()
    );
}

/// Feeds one book frame received at `received_ns`; it must be accepted.
fn feed(pipeline: &mut Pipeline, line: &str, received_ns: i64) {
    let outcome = pipeline
        .on_frame(line, received_ns)
        .expect("book frame is handled");
    assert!(
        matches!(
            outcome,
            FrameOutcome::Data {
                records: 1,
                accepted: 1,
                ..
            }
        ),
        "{outcome:?}"
    );
}

/// Commits every unit; the manifests in commit order.
fn commit(writer: &mut QuoteWriter, units: &[QuoteCommitUnit]) -> Vec<GenerationManifest> {
    units
        .iter()
        .map(|unit| writer.commit(unit).expect("commit succeeds"))
        .collect()
}

fn partition(instrument: &str) -> String {
    quotes_partition(
        MarketId::Kr,
        SESSION_DATE,
        instrument,
        INTRADAY_DEFAULT_BUCKETS,
    )
    .expect("partition")
}

/// Every committed row of `instrument`, in manifest order.
fn committed(root: &std::path::Path, instrument: &str) -> Vec<QuoteRow> {
    read_committed_quotes(root, &partition(instrument))
        .expect("the partition reads back")
        .expect("something is committed")
        .rows
        .into_iter()
        .filter(|row| row.instrument_id == instrument)
        .collect()
}

/// A committed `NORMAL` book of 005930, with its receipt as both delivery
/// clocks.
fn normal_row(second: i64, bid: (i64, i64), ask: (i64, i64), received_ns: i64) -> QuoteRow {
    QuoteRow {
        instrument_id: "005930".to_string(),
        market: "KR".to_string(),
        venue: "KRX".to_string(),
        ts_ns: at(second),
        occurred_at_ns: at(second),
        bid_price: Some(bid.0),
        bid_size: Some(bid.1),
        ask_price: Some(ask.0),
        ask_size: Some(ask.1),
        price_scale: Some(0),
        quality: QuoteQualityKind::Normal,
        pit_available_at_ns: received_ns,
        ingested_at_ns: received_ns,
        source_id: "kis-ws".to_string(),
        revision: 0,
        // A one-level book: the other four levels are the venue's zero padding.
        bid_depth: Some(bid.1),
        ask_depth: Some(ask.1),
        // quotes.v3: the ten-level ladder, the first level stated, the rest empty.
        ladder: Some(
            (0..10)
                .map(|k| match k {
                    0 => LadderLevel {
                        bid_price: Some(bid.0),
                        bid_size: Some(bid.1),
                        ask_price: Some(ask.0),
                        ask_size: Some(ask.1),
                    },
                    _ => LadderLevel {
                        bid_price: None,
                        bid_size: None,
                        ask_price: None,
                        ask_size: None,
                    },
                })
                .collect(),
        ),
    }
}

#[test]
fn a_row_is_the_last_book_of_its_second() {
    let root = TempRoot::new("quotes-end-of-second");
    let mut pipeline = pipeline();
    let mut writer = QuoteWriter::new(root.path(), "golden-quotes");

    // 09:30:10 — two books; the second is the book at the end of the second.
    feed(
        &mut pipeline,
        &book("005930", 10, (69_990, 120), (70_010, 125)),
        at(10) + 50 * MS,
    );
    feed(
        &mut pipeline,
        &book("005930", 10, (70_000, 80), (70_010, 90)),
        at(10) + 600 * MS,
    );
    assert!(
        pipeline
            .take_ready_quotes(at(10) + 600 * MS, false)
            .expect("take")
            .is_empty(),
        "09:30:10 is still open"
    );

    // Nothing at 09:30:11. The first book of 09:30:12 closes 09:30:10.
    feed(
        &mut pipeline,
        &book("005930", 12, (70_010, 50), (70_020, 60)),
        at(12) + 40 * MS,
    );
    let units = pipeline
        .take_ready_quotes(at(12) + 40 * MS, false)
        .expect("take");
    assert_eq!(units.len(), 1);
    assert_eq!(units[0].partition, partition("005930"));
    let manifests = commit(&mut writer, &units);
    assert_eq!(manifests[0].schema_version(), QUOTES_V3);
    assert_eq!(
        manifests[0].source_revisions(),
        [
            "id-scheme:raw".to_string(),
            format!("kis-ws:H0STASP0:{SESSION_DATE}")
        ],
        "provenance names the feed, the session and the id spelling"
    );
    assert!(
        units[0]
            .partition
            .starts_with(&format!("market=KR/tf=S1/date={SESSION_DATE}/bucket=")),
        "the bars' S1 layout below the dataset: {}",
        units[0].partition
    );

    // The shutdown flush closes 09:30:12.
    let units = pipeline
        .take_ready_quotes(at(12) + 100 * MS, true)
        .expect("flush");
    commit(&mut writer, &units);

    assert_eq!(
        committed(root.path(), "005930"),
        vec![
            normal_row(10, (70_000, 80), (70_010, 90), at(10) + 600 * MS),
            normal_row(12, (70_010, 50), (70_020, 60), at(12) + 40 * MS),
        ],
        "one row per second with a book: the last book of 09:30:10 with its own receipt, \
         nothing for 09:30:11"
    );
    let counters = pipeline.counters();
    assert_eq!(counters.quotes, 3);
    assert_eq!(counters.quote_rows_closed, 2);
    assert_eq!(counters.quotes_late, 0);
}

#[test]
fn every_book_condition_is_a_labelled_row() {
    let root = TempRoot::new("quotes-conditions");
    let mut pipeline = pipeline();
    // The recorded pack: LOCKED 005930 09:30:10, CROSSED 005930 09:30:11,
    // ONE_SIDED 000660 09:30:12.
    for (index, line) in provider_fixture_lines("kis_h0stasp0_3.txt")
        .iter()
        .enumerate()
    {
        feed(&mut pipeline, line, at(10 + index as i64) + 50 * MS);
    }
    // 000660 at 09:30:13: nothing on either side (a halt).
    feed(
        &mut pipeline,
        &book_line("000660", &hhmmss(13), &[], &[]),
        at(13) + 50 * MS,
    );
    let units = pipeline
        .take_ready_quotes(at(13) + 50 * MS, true)
        .expect("flush");
    commit(&mut QuoteWriter::new(root.path(), "golden-quotes"), &units);

    type Top = (
        i64,
        QuoteQualityKind,
        Option<(i64, i64)>,
        Option<(i64, i64)>,
        Option<u8>,
    );
    let top = |rows: Vec<QuoteRow>| -> Vec<Top> {
        rows.into_iter()
            .map(|row| {
                let side = |price: Option<i64>, size: Option<i64>| match (price, size) {
                    (Some(price), Some(size)) => Some((price, size)),
                    (None, None) => None,
                    other => panic!("a side is in both columns or neither: {other:?}"),
                };
                (
                    row.ts_ns,
                    row.quality,
                    side(row.bid_price, row.bid_size),
                    side(row.ask_price, row.ask_size),
                    row.price_scale,
                )
            })
            .collect()
    };
    assert_eq!(
        top(committed(root.path(), "005930")),
        vec![
            (
                at(10),
                QuoteQualityKind::Locked,
                Some((70_000, 125)),
                Some((70_000, 120)),
                Some(0)
            ),
            (
                at(11),
                QuoteQualityKind::Crossed,
                Some((70_010, 130)),
                Some((70_000, 118)),
                Some(0)
            ),
        ],
        "the published prices are kept and labelled, never repaired"
    );
    assert_eq!(
        top(committed(root.path(), "000660")),
        vec![
            (
                at(12),
                QuoteQualityKind::OneSided,
                Some((210_400, 42)),
                None,
                Some(0)
            ),
            (at(13), QuoteQualityKind::Empty, None, None, None),
        ],
        "an absent side is NULL, and an empty book has no price scale either — never a zero"
    );
    let counters = pipeline.counters();
    assert_eq!(counters.quotes_crossed, 1);
    assert_eq!(counters.quotes_one_sided, 1);
    assert_eq!(counters.quotes_empty, 1);
    assert_eq!(counters.quote_rows_closed, 4);
}

#[test]
fn a_quiet_second_closes_one_quote_sla_after_it_ends() {
    let mut pipeline = pipeline();
    feed(
        &mut pipeline,
        &book("005930", 10, (70_000, 80), (70_010, 90)),
        at(10) + 50 * MS,
    );

    let close = at(11) + DEFAULT_QUOTE_SLA_NS;
    assert!(
        pipeline
            .take_ready_quotes(close - 1, false)
            .expect("take")
            .is_empty(),
        "a nanosecond short of one SLA past its end, 09:30:10 is still open"
    );
    let units = pipeline.take_ready_quotes(close, false).expect("take");
    let rows: Vec<&QuoteRow> = units.iter().flat_map(|unit| &unit.rows).collect();
    assert_eq!(rows.len(), 1, "one SLA past its end, the second closes");
    assert_eq!(rows[0].ts_ns, at(10));

    // A book of 09:30:10 still arriving after the close is late.
    feed(
        &mut pipeline,
        &book("005930", 10, (70_000, 70), (70_010, 90)),
        close + 100 * MS,
    );
    assert_eq!(pipeline.counters().quotes_late, 1);
    assert!(
        pipeline
            .take_ready_quotes(close + 200 * MS, true)
            .expect("flush")
            .is_empty(),
        "a late book never becomes a row: the closed one may already have been read"
    );
}

/// A one-level book of 005930: `(09:30:SS, (bid, size), (ask, size))`.
type Book = (i64, (i64, i64), (i64, i64));

#[test]
fn a_restart_between_seconds_writes_the_bytes_of_an_uninterrupted_run() {
    let books: [Book; 4] = [
        (10, (69_990, 100), (70_010, 100)),
        (11, (70_000, 100), (70_010, 100)),
        (12, (70_010, 100), (70_020, 100)),
        (13, (70_000, 100), (70_020, 100)),
    ];
    let received = |second: i64| at(second) + 50 * MS;
    let feed_and_commit = |pipeline: &mut Pipeline,
                           writer: &mut QuoteWriter,
                           books: &[Book],
                           flush_at: i64|
     -> Option<GenerationManifest> {
        let mut last = None;
        for (second, bid, ask) in books {
            feed(
                pipeline,
                &book("005930", *second, *bid, *ask),
                received(*second),
            );
            let units = pipeline
                .take_ready_quotes(received(*second), false)
                .expect("take");
            last = commit(writer, &units).pop().or(last);
        }
        let units = pipeline.take_ready_quotes(flush_at, true).expect("flush");
        commit(writer, &units).pop().or(last)
    };

    // A: one process across all four seconds.
    let root_a = TempRoot::new("quotes-continuous");
    let manifest_a = feed_and_commit(
        &mut pipeline(),
        &mut QuoteWriter::new(root_a.path(), "golden-quotes"),
        &books,
        at(14),
    )
    .expect("committed");

    // B: the same books at the same instants, the process replaced between
    // 09:30:11 and 09:30:12 — a clean shutdown flushes 09:30:11.
    let root_b = TempRoot::new("quotes-restarted");
    feed_and_commit(
        &mut pipeline(),
        &mut QuoteWriter::new(root_b.path(), "golden-quotes"),
        &books[..2],
        at(11) + 500 * MS,
    )
    .expect("committed");
    let manifest_b = feed_and_commit(
        &mut pipeline(),
        &mut QuoteWriter::new(root_b.path(), "golden-quotes"),
        &books[2..],
        at(14),
    )
    .expect("committed");

    assert_eq!(committed(root_b.path(), "005930").len(), 4);
    assert_eq!(
        committed(root_b.path(), "005930"),
        committed(root_a.path(), "005930")
    );
    let digests = |manifest: &GenerationManifest| {
        manifest
            .files()
            .iter()
            .map(|file| file.sha256().to_string())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        digests(&manifest_b),
        digests(&manifest_a),
        "a restart between seconds writes the same Parquet bytes"
    );
    assert_eq!(manifest_b.source_revisions(), manifest_a.source_revisions());
    assert_eq!(manifest_b.total_rows(), manifest_a.total_rows());
}

#[test]
fn a_restart_inside_a_second_appends_a_revision() {
    let root = TempRoot::new("quotes-closed-revision");
    // One process: its books, flushed by its shutdown, committed.
    let run = |lines: &[(String, i64)]| -> u64 {
        let mut pipeline = pipeline();
        let mut writer = QuoteWriter::new(root.path(), "golden-quotes");
        for (line, received_ns) in lines {
            feed(&mut pipeline, line, *received_ns);
        }
        let units = pipeline.take_ready_quotes(at(11), true).expect("flush");
        commit(&mut writer, &units);
        writer.promotions()
    };

    let first = book("005930", 10, (70_000, 80), (70_010, 90));
    assert_eq!(run(&[(first.clone(), at(10) + 100 * MS)]), 0);
    // The same book seen again by the next process (a re-subscribe snapshot):
    // the same fact, the first receipt stands.
    assert_eq!(
        run(&[(first, at(10) + 700 * MS)]),
        0,
        "the same book is not a correction"
    );
    // The book changed later in that second, after the first shutdown.
    let later = book("005930", 10, (70_000, 30), (70_010, 90));
    assert_eq!(
        run(&[(later, at(10) + 900 * MS)]),
        1,
        "the clash was noticed, not absorbed"
    );

    let mut revised = normal_row(10, (70_000, 30), (70_010, 90), at(10) + 900 * MS);
    revised.revision = 1;
    assert_eq!(
        committed(root.path(), "005930"),
        vec![
            normal_row(10, (70_000, 80), (70_010, 90), at(10) + 100 * MS),
            revised,
        ],
        "revision 0 is untouched and the later book is appended"
    );
}

#[test]
fn a_row_that_breaks_the_contract_is_refused() {
    let root = TempRoot::new("quotes-contract");
    let good = normal_row(10, (70_000, 80), (70_010, 90), at(10) + 50 * MS);
    let unit = |row: QuoteRow| QuoteCommitUnit {
        partition: partition("005930"),
        rows: vec![row],
        source_revisions: vec!["id-scheme:raw".to_string()],
    };
    let mut writer = QuoteWriter::new(root.path(), "golden-quotes");

    let mut inverted = good.clone();
    inverted.bid_price = Some(70_010);
    let mut half_side = good.clone();
    half_side.ask_size = None;
    let mut zero_level = good.clone();
    zero_level.bid_size = Some(0);
    let mut received_first = good.clone();
    received_first.pit_available_at_ns = at(10) - 1;
    let mut outside_second = good.clone();
    outside_second.occurred_at_ns = at(11);
    let mut empty_with_scale = good.clone();
    empty_with_scale.quality = QuoteQualityKind::Empty;
    empty_with_scale.bid_price = None;
    empty_with_scale.bid_size = None;
    empty_with_scale.ask_price = None;
    empty_with_scale.ask_size = None;
    for (case, row) in [
        ("NORMAL with bid >= ask", inverted),
        ("a side in one column", half_side),
        ("a zero-size level", zero_level),
        ("available before it occurred", received_first),
        ("occurred outside its second", outside_second),
        ("an empty book with a price scale", empty_with_scale),
    ] {
        assert!(
            matches!(writer.commit(&unit(row)), Err(StreamError::QuoteRow { .. })),
            "{case} must be refused"
        );
    }
    assert!(
        read_committed_quotes(root.path(), &partition("005930"))
            .expect("reads")
            .is_none(),
        "nothing was written"
    );
    writer.commit(&unit(good)).expect("the row itself is fine");
}

#[test]
fn without_persist_quotes_no_book_is_held() {
    let mut pipeline =
        Pipeline::new(PipelineConfig::for_session(session())).expect("pipeline builds");
    for (index, line) in provider_fixture_lines("kis_h0stasp0_3.txt")
        .iter()
        .enumerate()
    {
        feed(&mut pipeline, line, at(10 + index as i64) + 50 * MS);
    }
    assert!(
        pipeline
            .take_ready_quotes(at(20), true)
            .expect("flush")
            .is_empty(),
        "a pipeline nobody drains holds no rows"
    );
    let counters = pipeline.counters();
    assert_eq!(counters.quotes, 3, "the books still reach the latest book");
    assert_eq!(counters.quote_rows_closed, 0);
}

/// The US level-1 book (`HDFSASP0`, the 16 official columns) takes the same
/// path into `quotes.v1`: one row per second, `market=US`, priced at the
/// frame's own `zdiv` rather than at the KRX whole-won scale, with the US TR
/// named in the generation's provenance.
#[test]
fn a_us_level_one_book_is_a_quotes_row_at_its_own_scale() {
    let root = TempRoot::new("quotes-us-level-one");
    let us = SessionSpec::resolve(MarketId::Us, SESSION_DATE, true, false).expect("US session");
    let mut pipeline = Pipeline::new(PipelineConfig {
        persist_quotes: true,
        batch_rows: 1,
        ..PipelineConfig::for_session(us.clone())
    })
    .expect("pipeline builds");
    let at_us =
        |seconds_past_open: i64| us.midnight_ns() + (OPEN_OFFSET_S + seconds_past_open) * SECOND;
    let line = us_book(10);
    let received = at_us(10) + 50 * MS;
    feed(&mut pipeline, &line, received);

    let mut writer = QuoteWriter::new(root.path(), "golden-quotes-us");
    let units = pipeline
        .take_ready_quotes(received + 100 * MS, true)
        .expect("flush");
    let manifests = commit(&mut writer, &units);
    assert_eq!(
        manifests[0].source_revisions(),
        [
            "id-scheme:raw".to_string(),
            format!("kis-ws:HDFSASP0:{SESSION_DATE}")
        ]
    );
    let partition = quotes_partition(MarketId::Us, SESSION_DATE, "AAPL", INTRADAY_DEFAULT_BUCKETS)
        .expect("partition");
    assert!(partition.starts_with("market=US/"), "{partition}");
    let rows = read_committed_quotes(root.path(), &partition)
        .expect("reads back")
        .expect("committed")
        .rows;
    assert_eq!(
        rows,
        vec![QuoteRow {
            instrument_id: "AAPL".to_string(),
            market: "US".to_string(),
            venue: "OVERSEAS".to_string(),
            ts_ns: at_us(10),
            occurred_at_ns: at_us(10),
            bid_price: Some(1_934_500),
            bid_size: Some(300),
            ask_price: Some(1_934_700),
            ask_size: Some(200),
            price_scale: Some(4),
            quality: QuoteQualityKind::Normal,
            pit_available_at_ns: received,
            ingested_at_ns: received,
            source_id: "kis-ws".to_string(),
            revision: 0,
            // A level-one book publishes no depth.
            bid_depth: None,
            ask_depth: None,
            ladder: None,
        }]
    );
}

/// `quotes.v2`: a ten-level book's row carries the sums of its first five
/// levels per side — the sixth level on is not summed — and the order-book
/// imbalance of the row is the legacy `compute_obi` of those five levels.
#[test]
fn a_deep_book_row_carries_its_top_five_depth() {
    use stock_data::order_book::{ObiParams, compute_obi, obi_from_depth};

    let root = TempRoot::new("quotes-depth");
    let mut pipeline = pipeline();
    let mut writer = QuoteWriter::new(root.path(), "golden-quotes");
    let bids: Vec<(i64, i64)> = (0..10).map(|i| (70_000 - 10 * i, 100 + 10 * i)).collect();
    let asks: Vec<(i64, i64)> = (0..10).map(|i| (70_010 + 10 * i, 50 + i)).collect();
    feed(
        &mut pipeline,
        &book_line("005930", &hhmmss(20), &bids, &asks),
        at(20) + 10 * MS,
    );
    let units = pipeline.take_ready_quotes(at(22), true).expect("take");
    commit(&mut writer, &units);
    let rows = committed(root.path(), "005930");
    assert_eq!(rows.len(), 1);
    let (bid, ask) = (rows[0].bid_depth, rows[0].ask_depth);
    assert_eq!(bid, Some(100 + 110 + 120 + 130 + 140));
    assert_eq!(ask, Some(50 + 51 + 52 + 53 + 54));
    let sizes = |side: &[(i64, i64)]| side.iter().map(|l| l.1 as f64).collect::<Vec<_>>();
    let params = ObiParams::default();
    assert_eq!(
        obi_from_depth(bid.unwrap() as f64, ask.unwrap() as f64, params),
        compute_obi(&sizes(&bids), &sizes(&asks), params)
    );
}

/// A partition committed under `quotes.v1` reads with `None` depths, and the
/// next commit rewrites the whole partition as `quotes.v2` — the old rows keep
/// `NULL` depths, the new ones carry theirs.
#[test]
fn a_quotes_v1_partition_is_read_and_rewritten_as_v2() {
    use std::sync::Arc;

    use arrow::array::{ArrayRef, Int64Array, RecordBatch, StringArray, UInt8Array, UInt32Array};
    use stock_lake::commit::{CommitRequest, commit_partition};
    use stock_lake::schema::quotes_schema_v1;
    use stock_stream::quotes::{QUOTES_COMMIT_KEY, QUOTES_DATASET, QUOTES_V1};

    let root = TempRoot::new("quotes-v1-upgrade");
    let old = normal_row(5, (69_990, 10), (70_010, 20), at(5) + MS);
    let columns: Vec<ArrayRef> = vec![
        Arc::new(StringArray::from(vec![old.instrument_id.clone()])),
        Arc::new(StringArray::from(vec![old.market.clone()])),
        Arc::new(StringArray::from(vec![old.venue.clone()])),
        Arc::new(Int64Array::from(vec![old.ts_ns])),
        Arc::new(Int64Array::from(vec![old.occurred_at_ns])),
        Arc::new(Int64Array::from(vec![old.bid_price])),
        Arc::new(Int64Array::from(vec![old.bid_size])),
        Arc::new(Int64Array::from(vec![old.ask_price])),
        Arc::new(Int64Array::from(vec![old.ask_size])),
        Arc::new(UInt8Array::from(vec![old.price_scale])),
        Arc::new(StringArray::from(vec![old.quality.code()])),
        Arc::new(Int64Array::from(vec![old.pit_available_at_ns])),
        Arc::new(Int64Array::from(vec![old.ingested_at_ns])),
        Arc::new(StringArray::from(vec![old.source_id.clone()])),
        Arc::new(UInt32Array::from(vec![old.revision])),
    ];
    let batch = RecordBatch::try_new(Arc::new(quotes_schema_v1()), columns).unwrap();
    let revisions = vec!["id-scheme:raw".to_string()];
    commit_partition(&CommitRequest {
        root: root.path(),
        dataset: QUOTES_DATASET,
        partition: &partition("005930"),
        batches: &[batch],
        schema_version: QUOTES_V1,
        key_columns: &QUOTES_COMMIT_KEY,
        expected_prev: 0,
        writer_id: "golden-v1",
        source_revisions: &revisions,
        heartbeat_rows: None,
    })
    .expect("a v1 generation commits");
    let v1 = committed(root.path(), "005930");
    assert_eq!(
        v1,
        vec![QuoteRow {
            bid_depth: None,
            ask_depth: None,
            ladder: None,
            ..old.clone()
        }]
    );

    let mut pipeline = pipeline();
    let mut writer = QuoteWriter::new(root.path(), "golden-quotes");
    feed(
        &mut pipeline,
        &book("005930", 30, (70_000, 7), (70_010, 9)),
        at(30) + MS,
    );
    let units = pipeline.take_ready_quotes(at(32), true).unwrap();
    let manifests = commit(&mut writer, &units);
    assert_eq!(manifests.last().unwrap().schema_version(), QUOTES_V3);
    let rows = committed(root.path(), "005930");
    assert_eq!(rows.len(), 2);
    assert_eq!((rows[0].bid_depth, rows[0].ask_depth), (None, None));
    assert_eq!((rows[1].bid_depth, rows[1].ask_depth), (Some(7), Some(9)));
}

/// FIX-1021 §2-5: a name the collector carries on the trade feed alone takes its book from its
/// prints — `BIDP1`/`BIDP_RSQN1`, `ASKP1`/`ASKP_RSQN1` as a one-level row — once the collector has
/// stated which names the book feed carries; a name on the book feed takes none from its prints
/// (one source a name), and before the book set is stated no print is a book.
#[test]
fn a_print_is_the_book_of_a_name_off_the_book_feed() {
    let trades = provider_fixture_lines("kis_h0stcnt0_5.txt");
    let samsung = stock_domain::instrument::InstrumentId::new("005930").expect("id");
    let received = at(0) + 200 * MS;

    let mut unstated = pipeline();
    unstated.on_frame(&trades[0], received).expect("handled");
    assert_eq!(unstated.counters().quotes, 0, "no book set stated");
    assert!(unstated.latest_quote(&samsung).is_none());

    let mut on_book = pipeline();
    on_book.set_book_symbols(&std::collections::BTreeSet::from(["005930".to_string()]));
    on_book.on_frame(&trades[0], received).expect("handled");
    assert_eq!(on_book.counters().quotes, 0, "its book is the book feed's");

    let mut off_book = pipeline();
    off_book.set_book_symbols(&std::collections::BTreeSet::from(["000660".to_string()]));
    off_book.on_frame(&trades[0], received).expect("handled");
    let book = off_book.latest_quote(&samsung).expect("the print's book");
    assert_eq!(
        (
            book.bid()
                .map(|level| (level.price().raw(), level.size().raw())),
            book.ask()
                .map(|level| (level.price().raw(), level.size().raw()))
        ),
        (Some((70_000, 980)), Some((70_010, 1_200)))
    );
    let rows: Vec<QuoteRow> = off_book
        .take_ready_quotes(at(2), true)
        .expect("flush")
        .into_iter()
        .flat_map(|unit| unit.rows)
        .collect();
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(
        (
            rows[0].instrument_id.as_str(),
            rows[0].bid_price,
            rows[0].bid_size,
            rows[0].ask_price,
            rows[0].ask_size,
            rows[0].ts_ns
        ),
        (
            "005930",
            Some(70_000),
            Some(980),
            Some(70_010),
            Some(1_200),
            at(0)
        )
    );
}

/// The pid the leftover lock below records: no process of this test has it.
const DEAD_WRITER_PID: u32 = 4_000_000_001;

/// Gone for the dead writer; every other pid is a writer that started before
/// any lock here, which the breaker must leave alone.
fn test_liveness(pid: u32) -> stock_lake::HolderLiveness {
    if pid == DEAD_WRITER_PID {
        stock_lake::HolderLiveness::Gone
    } else {
        stock_lake::HolderLiveness::Alive { start_time_ns: 0 }
    }
}

/// 2026-10-23: a reboot killed the collector mid-commit and its `_lock` refused
/// every restart. A lock whose heartbeat has been silent a minute and whose pid
/// is gone is broken, the dead writer's encode residue removed, and the commit
/// lands.
#[test]
fn a_dead_writers_lock_does_not_stop_the_next_commit() {
    stock_lake::install_liveness_probe(test_liveness);
    let root = TempRoot::new("quotes-dead-lock");
    let mut pipeline = pipeline();
    let mut writer = QuoteWriter::new(root.path(), "golden-quotes");
    feed(
        &mut pipeline,
        &book("005930", 10, (70_000, 80), (70_010, 90)),
        at(10) + 600 * MS,
    );
    let units = pipeline
        .take_ready_quotes(at(12) + 100 * MS, true)
        .expect("flush");
    assert_eq!(units.len(), 1);

    let dir = stock_lake::layout::partition_dir(
        root.path(),
        stock_stream::quotes::QUOTES_DATASET,
        &units[0].partition,
    )
    .expect("partition dir");
    stock_lake::layout::create_dir_all(&dir).expect("partition");
    let now = stock_lake::layout::now_ns().expect("clock");
    std::fs::write(
        dir.join(stock_lake::layout::LOCK_FILE),
        serde_json::json!({
            "writer_id": "quotes",
            "pid": DEAD_WRITER_PID,
            "acquired_at_ns": now - 61 * SECOND,
            "heartbeat_ns": now - 60 * SECOND,
            "fence": 7,
        })
        .to_string(),
    )
    .expect("leftover lock");
    let residue = dir.join(stock_lake::layout::TEMP_DIR).join("quotes-1-2-3");
    std::fs::create_dir_all(&residue).expect("residue");
    std::fs::write(residue.join("part-0.parquet"), b"half").expect("half a file");

    commit(&mut writer, &units);
    assert!(!residue.exists(), "the dead writer's output is removed");
    assert!(
        !dir.join(stock_lake::layout::LOCK_FILE).exists(),
        "the commit released the lock it took"
    );
    assert_eq!(
        committed(root.path(), "005930"),
        vec![normal_row(
            10,
            (70_000, 80),
            (70_010, 90),
            at(10) + 600 * MS
        )]
    );
}

/// 2026-10-30 (the desk's flow panel): one instrument's committed books of a bucket are exactly
/// the rows the whole read holds of it, in the same order — the same generation, schema version,
/// provenance and quarantine report; an instrument the bucket does not hold reads as no rows.
#[test]
fn one_instruments_books_are_the_whole_reads() {
    let root = TempRoot::new("quotes-of");
    let first = "005930";
    let bucket = partition(first);
    let second = (1..10_000)
        .map(|n| format!("{n:06}"))
        .find(|code| code != first && partition(code) == bucket)
        .expect("a second instrument of the bucket");
    let mut rows = Vec::new();
    for (instrument, seconds) in [(first, [1, 2, 3]), (second.as_str(), [1, 4, 5])] {
        for second_past_open in seconds {
            rows.push(QuoteRow {
                instrument_id: instrument.to_string(),
                ..normal_row(
                    second_past_open,
                    (70_000, 10),
                    (70_100, 20),
                    at(second_past_open) + 10 * MS,
                )
            });
        }
    }
    rows.sort_by(|a, b| {
        (a.instrument_id.as_str(), a.ts_ns, a.revision).cmp(&(
            b.instrument_id.as_str(),
            b.ts_ns,
            b.revision,
        ))
    });
    let mut writer = QuoteWriter::new(root.path(), "golden-quotes-of");
    writer
        .commit(&QuoteCommitUnit {
            partition: bucket.clone(),
            rows,
            source_revisions: vec![
                "id-scheme:raw".to_string(),
                format!("kis-ws:H0STASP0:{SESSION_DATE}"),
            ],
        })
        .expect("commit");
    let whole = read_committed_quotes(root.path(), &bucket)
        .expect("read")
        .expect("committed");
    assert_eq!(whole.rows.len(), 6);
    for instrument in [first, second.as_str(), "999999"] {
        let one = read_committed_quotes_of(root.path(), &bucket, instrument)
            .expect("read")
            .expect("committed");
        assert_eq!(one.generation, whole.generation);
        assert_eq!(one.committed_at_ns, whole.committed_at_ns);
        assert_eq!(one.schema_version, whole.schema_version);
        assert_eq!(one.source_revisions, whole.source_revisions);
        assert_eq!(one.quarantined, whole.quarantined);
        let expected: Vec<QuoteRow> = whole
            .rows
            .iter()
            .filter(|row| row.instrument_id == instrument)
            .cloned()
            .collect();
        assert_eq!(one.rows, expected, "{instrument}");
    }
}
