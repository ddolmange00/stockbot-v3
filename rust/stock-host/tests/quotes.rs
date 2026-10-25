//! Golden: the runner's book from the lake — `composition::quotes::LakeQuotes`
//! over the `quotes` dataset that `stock-stream --quotes` commits
//! (`stock_stream::quotes`).
//!
//! Every partition read here is a real lake generation written by the
//! collector's own writer (`QuoteWriter`). The last case is the production path
//! end to end — the recorded `H0STASP0` pack and lines built on its layout,
//! through the pipeline into committed partitions, then asked at a sequence of
//! instants — and leaves its answers for review in
//! `<CARGO_TARGET_TMPDIR>/quotes/lake_quotes.jsonl`.
//!
//! What this file proves:
//!
//! * no look-ahead: a row received after the instant asked is never the
//!   answer, and an instant asked out of order is answered as of itself;
//! * a socket book's answer carries its own event time as its as-of, a REST
//!   snapshot's its query's receipt — both keep the event time
//!   (`event_at_ns`) — and the book's quality (`NORMAL` → `HEALTHY`, `STALE` → `STALE`, `LOCKED` → `DEGRADED`),
//!   and a crossed, one-sided or empty book is no quote — never the book
//!   before it;
//! * an instrument without rows, a day without a partition and another day's
//!   rows are no quote;
//! * a generation committed after the first read is read once it moves.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::json;
use stock_domain::lake::INTRADAY_DEFAULT_BUCKETS;
use stock_domain::market::MarketId;
use stock_domain::quality::Quality;
use stock_execution::PreflightQuote;
use stock_host::composition::quotes::LakeQuotes;
use stock_host::composition::runner::QuoteSource;
use stock_provider::kis::fields::{QUOTE_FIELDS, index_of};
use stock_provider::quote::QuoteQualityKind;
use stock_stream::config::SessionSpec;
use stock_stream::pipeline::{Pipeline, PipelineConfig};
use stock_stream::quotes::{
    QuoteCommitUnit, QuoteRow, QuoteWriter, quotes_partition, read_committed_quotes,
};

const SECOND: i64 = 1_000_000_000;
const MS: i64 = 1_000_000;
const DATE: &str = "2026-09-21";
/// 09:30:00 exchange-local, as seconds past local midnight.
const OPEN_OFFSET_S: i64 = 9 * 3_600 + 30 * 60;
const SAMSUNG: &str = "005930";
const HYNIX: &str = "000660";

fn session() -> SessionSpec {
    SessionSpec::resolve(MarketId::Kr, DATE, true, false).expect("KR session resolves")
}

/// `09:30:SS` KST on the session date, as an epoch instant.
fn at(seconds_past_open: i64) -> i64 {
    session().midnight_ns() + (OPEN_OFFSET_S + seconds_past_open) * SECOND
}

// ── lake ────────────────────────────────────────────────────────────────────

struct Temp(PathBuf);

impl Temp {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "host-quotes-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).expect("scratch directory");
        Self(path)
    }

    fn root(&self) -> &Path {
        &self.0
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        assert_eq!(self.0.parent(), Some(std::env::temp_dir().as_path()));
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn partition(instrument: &str) -> String {
    quotes_partition(MarketId::Kr, DATE, instrument, INTRADAY_DEFAULT_BUCKETS).expect("partition")
}

/// A KRX book row of `instrument` for `09:30:SS`, received at `received_ns`.
fn row(
    instrument: &str,
    second: i64,
    received_ns: i64,
    bid: Option<(i64, i64)>,
    ask: Option<(i64, i64)>,
    quality: QuoteQualityKind,
) -> QuoteRow {
    QuoteRow {
        instrument_id: instrument.to_string(),
        market: "KR".to_string(),
        venue: "KRX".to_string(),
        ts_ns: at(second),
        occurred_at_ns: at(second),
        bid_price: bid.map(|(price, _)| price),
        bid_size: bid.map(|(_, size)| size),
        ask_price: ask.map(|(price, _)| price),
        ask_size: ask.map(|(_, size)| size),
        price_scale: (bid.is_some() || ask.is_some()).then_some(0),
        quality,
        pit_available_at_ns: received_ns,
        ingested_at_ns: received_ns,
        source_id: "kis-ws".to_string(),
        revision: 0,
        bid_depth: None,
        ask_depth: None,
        ladder: None,
    }
}

/// A `NORMAL` one-level book of `instrument` received 50 ms into its second.
fn normal(instrument: &str, second: i64, bid: (i64, i64), ask: (i64, i64)) -> QuoteRow {
    row(
        instrument,
        second,
        at(second) + 50 * MS,
        Some(bid),
        Some(ask),
        QuoteQualityKind::Normal,
    )
}

/// Commits `rows`, one unit per partition, through the collector's writer.
fn commit(writer: &mut QuoteWriter, rows: Vec<QuoteRow>) {
    let mut units: Vec<QuoteCommitUnit> = Vec::new();
    for row in rows {
        let partition = partition(&row.instrument_id);
        match units.iter_mut().find(|unit| unit.partition == partition) {
            Some(unit) => unit.rows.push(row),
            None => units.push(QuoteCommitUnit {
                partition,
                rows: vec![row],
                source_revisions: vec![
                    "id-scheme:raw".to_string(),
                    format!("kis-ws:H0STASP0:{DATE}"),
                ],
            }),
        }
    }
    for unit in &units {
        writer.commit(unit).expect("commit succeeds");
    }
}

/// `(bid, ask, bid size, ask size, as-of, quality)` of an answer.
type Top = (i64, i64, i64, i64, i64, Quality);

fn top(quote: Option<PreflightQuote>) -> Option<Top> {
    quote.map(|quote| {
        (
            quote.bid().raw(),
            quote.ask().raw(),
            quote.bid_size().raw(),
            quote.ask_size().raw(),
            quote.as_of_ns(),
            quote.quality(),
        )
    })
}

fn ask(quotes: &mut LakeQuotes, instrument: &str, at_ns: i64) -> Option<Top> {
    top(quotes
        .quote(MarketId::Kr, instrument, at_ns)
        .expect("the lake answers"))
}

// ── the reader ──────────────────────────────────────────────────────────────

#[test]
fn a_row_received_after_the_instant_is_never_the_answer() {
    let lake = Temp::new();
    let mut writer = QuoteWriter::new(lake.root(), "host-quotes");
    let later = row(
        SAMSUNG,
        11,
        at(11) + 300 * MS,
        Some((70_010, 60)),
        Some((70_020, 70)),
        QuoteQualityKind::Normal,
    );
    commit(
        &mut writer,
        vec![normal(SAMSUNG, 10, (70_000, 80), (70_010, 90)), later],
    );
    let first = Some((70_000, 70_010, 80, 90, at(10), Quality::Healthy));
    let second = Some((70_010, 70_020, 60, 70, at(11), Quality::Healthy));

    let mut quotes = LakeQuotes::new(lake.root());
    assert_eq!(
        ask(&mut quotes, SAMSUNG, at(10) + 50 * MS - 1),
        None,
        "a nanosecond before the first book was received there is no book"
    );
    assert_eq!(ask(&mut quotes, SAMSUNG, at(10) + 50 * MS), first);
    assert_eq!(
        ask(&mut quotes, SAMSUNG, at(11) + 300 * MS - 1),
        first,
        "09:30:11's book was received 300 ms into its second, after this instant"
    );
    assert_eq!(ask(&mut quotes, SAMSUNG, at(11) + 300 * MS), second);
    assert_eq!(
        ask(&mut quotes, SAMSUNG, at(11)),
        first,
        "asked out of order, the answer is as of the instant asked, not the last answer"
    );
}

#[test]
fn the_book_condition_decides_the_answer() {
    let lake = Temp::new();
    let mut writer = QuoteWriter::new(lake.root(), "host-quotes");
    let fresh = |second: i64| at(second) + 50 * MS;
    commit(
        &mut writer,
        vec![
            normal(SAMSUNG, 10, (70_000, 80), (70_010, 90)),
            row(
                SAMSUNG,
                11,
                fresh(11),
                Some((70_010, 40)),
                Some((70_010, 50)),
                QuoteQualityKind::Locked,
            ),
            row(
                SAMSUNG,
                12,
                fresh(12),
                Some((70_020, 40)),
                Some((70_010, 50)),
                QuoteQualityKind::Crossed,
            ),
            normal(SAMSUNG, 13, (70_000, 80), (70_010, 90)),
            row(
                SAMSUNG,
                14,
                fresh(14),
                None,
                Some((70_010, 50)),
                QuoteQualityKind::OneSided,
            ),
            normal(SAMSUNG, 15, (70_000, 80), (70_010, 90)),
            row(SAMSUNG, 16, fresh(16), None, None, QuoteQualityKind::Empty),
            // Delivered 2.5 s after its event: the collector labels it STALE.
            row(
                SAMSUNG,
                17,
                at(17) + 2_500 * MS,
                Some((70_000, 80)),
                Some((70_010, 90)),
                QuoteQualityKind::Stale,
            ),
        ],
    );

    let mut quotes = LakeQuotes::new(lake.root());
    let book = |second: i64, quality: Quality| Some((70_000, 70_010, 80, 90, at(second), quality));
    assert_eq!(
        ask(&mut quotes, SAMSUNG, fresh(10)),
        book(10, Quality::Healthy)
    );
    assert_eq!(
        ask(&mut quotes, SAMSUNG, fresh(11)),
        Some((70_010, 70_010, 40, 50, at(11), Quality::Degraded)),
        "a locked book is a quote below contract"
    );
    assert_eq!(
        ask(&mut quotes, SAMSUNG, fresh(12)),
        None,
        "a crossed book is no quote — and not the locked book before it"
    );
    assert_eq!(
        ask(&mut quotes, SAMSUNG, fresh(13)),
        book(13, Quality::Healthy)
    );
    assert_eq!(
        ask(&mut quotes, SAMSUNG, fresh(14)),
        None,
        "one side is no quote"
    );
    assert_eq!(
        ask(&mut quotes, SAMSUNG, fresh(15)),
        book(15, Quality::Healthy)
    );
    assert_eq!(
        ask(&mut quotes, SAMSUNG, fresh(16)),
        None,
        "an empty book folds into no quote"
    );
    assert_eq!(
        ask(&mut quotes, SAMSUNG, at(17) + 2_500 * MS - 1),
        None,
        "until the stale book is received the empty one is the newest"
    );
    assert_eq!(
        ask(&mut quotes, SAMSUNG, at(17) + 2_500 * MS),
        book(17, Quality::Stale),
        "the delivery the collector judged stale stays stale; its as-of is its own event time"
    );
}

#[test]
fn no_rows_no_partition_and_another_day_are_no_quote() {
    let lake = Temp::new();
    let mut quotes = LakeQuotes::new(lake.root());
    assert_eq!(
        ask(&mut quotes, SAMSUNG, at(10)),
        None,
        "nothing is committed at all"
    );

    let mut writer = QuoteWriter::new(lake.root(), "host-quotes");
    commit(
        &mut writer,
        vec![normal(SAMSUNG, 10, (70_000, 80), (70_010, 90))],
    );
    assert_eq!(
        ask(&mut quotes, "035720", at(12)),
        None,
        "an instrument the collector never wrote"
    );
    let today = ask(&mut quotes, SAMSUNG, at(12));
    assert!(today.is_some());
    assert_eq!(
        ask(&mut quotes, SAMSUNG, at(12) + 24 * 3_600 * SECOND),
        None,
        "the next day has no partition; yesterday's book is not today's quote"
    );
    assert_eq!(
        ask(&mut quotes, SAMSUNG, at(12)),
        today,
        "the day asked is the day read"
    );
}

#[test]
fn a_later_generation_is_read_once_it_moves() {
    let lake = Temp::new();
    let mut writer = QuoteWriter::new(lake.root(), "host-quotes");
    commit(
        &mut writer,
        vec![normal(SAMSUNG, 10, (70_000, 80), (70_010, 90))],
    );
    let mut quotes = LakeQuotes::new(lake.root());
    assert_eq!(
        ask(&mut quotes, SAMSUNG, at(10) + 100 * MS).map(|top| top.4),
        Some(at(10))
    );

    commit(
        &mut writer,
        vec![normal(SAMSUNG, 11, (70_010, 60), (70_020, 70))],
    );
    assert_eq!(
        ask(&mut quotes, SAMSUNG, at(11) + 100 * MS),
        Some((70_010, 70_020, 60, 70, at(11), Quality::Healthy)),
        "the new generation is read at the next instant asked"
    );
}

/// The two clocks of an answer: `(as_of_ns, event_at_ns)` — the freshness the
/// tolerance judges, and the book's own event time.
fn clocks(quotes: &mut LakeQuotes, instrument: &str, at_ns: i64) -> Option<(i64, i64)> {
    quotes
        .quote(MarketId::Kr, instrument, at_ns)
        .expect("the lake answers")
        .map(|quote| (quote.as_of_ns(), quote.event_at_ns()))
}

/// Owner decision 2026-10-08 ("REST 호가 신선도 기준 = 조회 시각 기준으로
/// 변경"): a REST snapshot (the tape's `kis-rest` row) is fresh from its
/// query's receipt, and keeps the book's last change as its event time; a
/// socket row with the very same clocks stays on its event time.
#[test]
fn a_rest_snapshot_is_fresh_from_its_query_and_keeps_its_event_time() {
    let lake = Temp::new();
    let mut writer = QuoteWriter::new(lake.root(), "host-quotes");
    // A thin name's book last changed at 09:30:00 and was queried 100 s later.
    let queried = at(100) + 40 * MS;
    let mut rest = row(
        SAMSUNG,
        0,
        queried,
        Some((70_000, 80)),
        Some((70_010, 90)),
        QuoteQualityKind::Normal,
    );
    rest.source_id = stock_stream::tape::TAPE_SOURCE_ID.to_string();
    assert_eq!(rest.source_id, "kis-rest");
    // The same clocks on a socket row (`kis-ws`).
    let socket = row(
        HYNIX,
        0,
        queried,
        Some((120_000, 10)),
        Some((120_500, 10)),
        QuoteQualityKind::Normal,
    );
    commit(&mut writer, vec![rest, socket]);
    let mut quotes = LakeQuotes::new(lake.root());

    assert_eq!(
        clocks(&mut quotes, SAMSUNG, queried - 1),
        None,
        "before its query's receipt the snapshot is not knowable"
    );
    assert_eq!(
        clocks(&mut quotes, SAMSUNG, queried),
        Some((queried, at(0))),
        "REST: fresh from the query, the event time recorded as it was"
    );
    assert_eq!(
        clocks(&mut quotes, SAMSUNG, queried + 45 * SECOND),
        Some((queried, at(0))),
        "a later instant ages the snapshot from its query, never from the instant asked"
    );
    assert_eq!(
        clocks(&mut quotes, HYNIX, queried),
        Some((at(0), at(0))),
        "the socket's book keeps event-time freshness"
    );
    // The rest of the answer is the book's, as for any row.
    assert_eq!(
        ask(&mut quotes, SAMSUNG, queried),
        Some((70_000, 70_010, 80, 90, queried, Quality::Healthy))
    );
}

/// FIX-1025 D3: a quiet socket book and a REST snapshot of the same unchanged book share its
/// last-change second (`aspr_acpt_hour`, the US `dhms`) and revision; the snapshot, received
/// later, is the answer from its receipt — fresh from its query — while the socket row alone
/// answers before it.
#[test]
fn a_rest_snapshot_of_a_quiet_socket_book_is_the_later_look() {
    let lake = Temp::new();
    let mut writer = QuoteWriter::new(lake.root(), "host-quotes");
    let socket = normal(SAMSUNG, 0, (70_000, 80), (70_010, 90));
    let queried = at(40) + 40 * MS;
    let mut rest = row(
        SAMSUNG,
        0,
        queried,
        Some((70_000, 80)),
        Some((70_010, 90)),
        QuoteQualityKind::Normal,
    );
    rest.source_id = stock_stream::tape::TAPE_SOURCE_ID.to_string();
    commit(&mut writer, vec![socket, rest]);
    let mut quotes = LakeQuotes::new(lake.root());

    assert_eq!(
        clocks(&mut quotes, SAMSUNG, queried - 1),
        Some((at(0), at(0))),
        "before the query only the socket's book is knowable, aged from its event"
    );
    assert_eq!(
        clocks(&mut quotes, SAMSUNG, queried),
        Some((queried, at(0))),
        "the later look at the same book answers, fresh from its query"
    );
    // Read afresh (an earlier instant re-reads the generation): the same answer.
    let mut fresh = LakeQuotes::new(lake.root());
    assert_eq!(
        clocks(&mut fresh, SAMSUNG, queried + 10 * SECOND),
        Some((queried, at(0)))
    );
}

// ── production path ─────────────────────────────────────────────────────────

/// The recorded `H0STASP0` pack, read in place.
fn recorded_lines() -> Vec<String> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../stock-provider/tests/fixtures/feed/kis_h0stasp0_3.txt");
    fs::read_to_string(&path)
        .expect("fixture pack")
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(str::to_string)
        .collect()
}

/// A one-level `H0STASP0` book on the pack's layout: symbol, time and both
/// ladders replaced by column name, the other levels the venue's zero padding.
fn book_line(symbol: &str, second: i64, bid: (i64, i64), ask: (i64, i64)) -> String {
    let template = recorded_lines().remove(0);
    let (head, payload) = template.rsplit_once('|').expect("frame has a payload");
    let mut fields: Vec<String> = payload.split('^').map(str::to_string).collect();
    let mut set = |name: &str, value: String| fields[index_of(&QUOTE_FIELDS, name)] = value;
    let time = OPEN_OFFSET_S + second;
    set("MKSC_SHRN_ISCD", symbol.to_string());
    set(
        "BSOP_HOUR",
        format!("{:02}{:02}{:02}", time / 3_600, time / 60 % 60, time % 60),
    );
    for level in 1..=10 {
        let (bid, bid_size, ask, ask_size) = if level == 1 {
            (bid.0, bid.1, ask.0, ask.1)
        } else {
            (0, 0, 0, 0)
        };
        set(&format!("BIDP{level}"), bid.to_string());
        set(&format!("BIDP_RSQN{level}"), bid_size.to_string());
        set(&format!("ASKP{level}"), ask.to_string());
        set(&format!("ASKP_RSQN{level}"), ask_size.to_string());
    }
    format!("{head}|{}", fields.join("^"))
}

#[test]
fn recorded_books_reach_the_runner_through_the_lake() {
    let lake = Temp::new();
    let mut pipeline = Pipeline::new(PipelineConfig {
        persist_quotes: true,
        ..PipelineConfig::for_session(session())
    })
    .expect("pipeline");

    // The recorded pack, 50 ms after each event: LOCKED 005930 09:30:10,
    // CROSSED 005930 09:30:11, ONE_SIDED 000660 09:30:12. Then two normal
    // books and one delivered 2.5 s late, past the collector's quote SLA.
    let mut frames: Vec<(String, i64)> = recorded_lines()
        .into_iter()
        .enumerate()
        .map(|(index, line)| (line, at(10 + index as i64) + 50 * MS))
        .collect();
    frames.push((
        book_line(SAMSUNG, 13, (70_010, 50), (70_020, 60)),
        at(13) + 50 * MS,
    ));
    frames.push((
        book_line(HYNIX, 14, (210_300, 30), (210_400, 20)),
        at(14) + 50 * MS,
    ));
    frames.push((
        book_line(SAMSUNG, 15, (70_000, 40), (70_010, 45)),
        at(15) + 2_500 * MS,
    ));
    for (line, received_ns) in &frames {
        pipeline
            .on_frame(line, *received_ns)
            .expect("a book frame is handled");
    }
    let units = pipeline
        .take_ready_quotes(at(18), true)
        .expect("the shutdown flush");
    let mut writer = QuoteWriter::new(lake.root(), "stock-stream-golden");
    let mut artifact = Vec::new();
    for unit in &units {
        let manifest = writer.commit(unit).expect("commit succeeds");
        let committed = read_committed_quotes(lake.root(), &unit.partition)
            .expect("reads back")
            .expect("committed");
        artifact.push(json!({
            "partition": unit.partition,
            "generation": manifest.generation(),
            "schema_version": manifest.schema_version(),
            "rows": committed.rows.iter().map(|row| json!({
                "instrument_id": row.instrument_id,
                "ts_ns": row.ts_ns,
                "quality": row.quality.code(),
                "bid": [row.bid_price, row.bid_size],
                "ask": [row.ask_price, row.ask_size],
                "pit_available_at_ns": row.pit_available_at_ns,
                "revision": row.revision,
            })).collect::<Vec<_>>(),
        }));
    }
    assert_eq!(pipeline.counters().quote_rows_closed, 6);

    let questions: [(&str, i64, Option<Top>, &str); 10] = [
        (
            SAMSUNG,
            at(10) + 49 * MS,
            None,
            "before the first book arrived",
        ),
        (
            SAMSUNG,
            at(10) + 50 * MS,
            Some((70_000, 70_000, 125, 120, at(10), Quality::Degraded)),
            "the recorded locked book",
        ),
        (
            SAMSUNG,
            at(11) + 50 * MS,
            None,
            "the recorded crossed book is no quote, not the locked one before it",
        ),
        (HYNIX, at(12) + 50 * MS, None, "the recorded one-sided book"),
        (
            SAMSUNG,
            at(13) + 50 * MS,
            Some((70_010, 70_020, 50, 60, at(13), Quality::Healthy)),
            "a normal book",
        ),
        (
            HYNIX,
            at(14) + 50 * MS,
            Some((210_300, 210_400, 30, 20, at(14), Quality::Healthy)),
            "a normal book on the other instrument",
        ),
        (
            SAMSUNG,
            at(15) + 2_000 * MS,
            Some((70_010, 70_020, 50, 60, at(13), Quality::Healthy)),
            "the late book is not received yet; the 09:30:13 book is the newest, aging",
        ),
        (
            SAMSUNG,
            at(15) + 2_500 * MS,
            Some((70_000, 70_010, 40, 45, at(15), Quality::Stale)),
            "the late book, judged stale on arrival",
        ),
        (
            HYNIX,
            at(17),
            Some((210_300, 210_400, 30, 20, at(14), Quality::Healthy)),
            "a quiet book keeps its own as-of: the tolerance judges its age",
        ),
        ("035720", at(17), None, "an instrument never subscribed"),
    ];
    let mut quotes = LakeQuotes::new(lake.root());
    for (instrument, at_ns, expected, why) in questions {
        let answer = ask(&mut quotes, instrument, at_ns);
        artifact.push(json!({
            "instrument": instrument,
            "at_ns": at_ns,
            "answer": answer.map(|(bid, ask, bid_size, ask_size, as_of_ns, quality)| json!({
                "bid": bid,
                "ask": ask,
                "bid_size": bid_size,
                "ask_size": ask_size,
                "as_of_ns": as_of_ns,
                "quality": quality.code(),
            })),
            "why": why,
        }));
        assert_eq!(answer, expected, "{instrument} at {at_ns}: {why}");
    }

    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("quotes");
    fs::create_dir_all(&dir).expect("artifact directory");
    let text: Vec<String> = artifact.iter().map(serde_json::Value::to_string).collect();
    fs::write(dir.join("lake_quotes.jsonl"), text.join("\n") + "\n").expect("artifact written");
}

/// Timing (the 5a slot's measurement ②, lead 97 2026-10-11; not a gate): what the gate
/// preview's own book reader costs on a real KR `quotes` lake, **read-only**.
/// `STOCK_TIMING_LAKE` = the canonical lake root, `STOCK_TIMING_DATE` = a session the
/// collector finished — its final generations are the day's largest, so the numbers are an
/// upper bound of any instant that day; unset, the test only says so. Each bucket's committed
/// generation is decoded the way `LakeQuotes` decodes one when it moved or when an instrument
/// is new to it (`read_committed_quotes`: SHA-256 verified, every row checked) — one bucket,
/// and every bucket in turn, as a run whose candidates span them all after the collector
/// committed — then `LakeQuotes` is asked (book and VI, as the preview asks) for up to 128 of
/// the day's instruments after its last row: cold, where each instrument new to its bucket
/// re-reads it, and again a second later, nothing moved. Debug build.
#[test]
#[ignore = "timing: --ignored --nocapture"]
fn timing_lake_quotes_decode() {
    use std::time::{Duration, Instant};
    let (Ok(root), Ok(date)) = (
        std::env::var("STOCK_TIMING_LAKE"),
        std::env::var("STOCK_TIMING_DATE"),
    ) else {
        println!("TIMING skipped: STOCK_TIMING_LAKE and STOCK_TIMING_DATE are not set");
        return;
    };
    let root = PathBuf::from(root);
    let day = root.join(format!("quotes/market=KR/tf=S1/date={date}"));
    let mut buckets: Vec<String> = fs::read_dir(&day)
        .unwrap_or_else(|error| panic!("{}: {error}", day.display()))
        .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
        .filter(|name| name.starts_with("bucket="))
        .collect();
    buckets.sort();
    let mut decodes: Vec<Duration> = Vec::new();
    let mut instruments: Vec<String> = Vec::new();
    let mut last_known = i64::MIN;
    for bucket in &buckets {
        let partition = format!("market=KR/tf=S1/date={date}/{bucket}");
        let t = Instant::now();
        let committed = read_committed_quotes(&root, &partition)
            .unwrap_or_else(|error| panic!("{partition}: {error}"));
        let took = t.elapsed();
        let Some(committed) = committed else {
            println!("TIMING {partition}: nothing committed");
            continue;
        };
        let mut mine: Vec<&str> = committed
            .rows
            .iter()
            .map(|row| row.instrument_id.as_str())
            .collect();
        mine.sort_unstable();
        mine.dedup();
        println!(
            "TIMING {bucket} generation {} rows {} instruments {} quarantined {} decode {took:?}",
            committed.generation,
            committed.rows.len(),
            mine.len(),
            committed.quarantined.len()
        );
        if let Some(first) = mine.first() {
            let expected =
                quotes_partition(MarketId::Kr, &date, first, INTRADAY_DEFAULT_BUCKETS).unwrap();
            assert_eq!(
                partition, expected,
                "the bucket rule names {first}'s partition"
            );
        }
        instruments.extend(mine.iter().map(|id| (*id).to_string()));
        last_known = committed
            .rows
            .iter()
            .map(|row| row.pit_available_at_ns)
            .fold(last_known, i64::max);
        decodes.push(took);
    }
    assert!(
        !decodes.is_empty(),
        "no committed bucket below {}",
        day.display()
    );
    let all: Duration = decodes.iter().sum();
    let mut sorted = decodes.clone();
    sorted.sort_unstable();
    println!(
        "TIMING {} buckets decoded in turn {all:?}; one bucket median {:?}, largest {:?}",
        sorted.len(),
        sorted[sorted.len() / 2],
        sorted[sorted.len() - 1]
    );
    instruments.sort();
    instruments.dedup();
    let seen = instruments.len();
    instruments.truncate(128);
    let at_ns = last_known + SECOND;
    let mut quotes = LakeQuotes::new(root.as_path());
    let mut ask = |at_ns: i64| {
        let t = Instant::now();
        let mut two_sided = 0;
        for instrument in &instruments {
            let quote = quotes
                .quote(MarketId::Kr, instrument, at_ns)
                .unwrap_or_else(|error| panic!("{instrument}: {error}"));
            two_sided += usize::from(quote.is_some());
            std::hint::black_box(quotes.vi(MarketId::Kr, instrument, at_ns));
        }
        (t.elapsed(), two_sided)
    };
    let (cold, two_sided) = ask(at_ns);
    let (again, _) = ask(at_ns + SECOND);
    println!(
        "TIMING LakeQuotes {} of the day's {seen} instruments after its last row: cold {cold:?} \
         ({two_sided} two-sided), again a second later {again:?}",
        instruments.len()
    );
}

/// SB-64: a `quotes.v3` row's ladder survives the commit, and the depth reading
/// sums five and ten levels, states the imbalances at scale 6 (half to even) and
/// the spread in ticks; a row without a ladder says so.
#[test]
fn the_book_depth_reads_the_ladder_of_the_newest_book() {
    use stock_host::composition::quotes::{BOOK_NO_LADDER, IMBALANCE_SCALE};
    use stock_stream::quotes::LadderLevel;
    let lake = Temp::new();
    let mut writer = QuoteWriter::new(lake.root(), "host-quotes");
    let mut book = normal(SAMSUNG, 10, (70_000, 10), (70_100, 20));
    book.ladder = Some(
        (0..10_i64)
            .map(|k| LadderLevel {
                bid_price: Some(70_000 - 100 * k),
                bid_size: Some(10 * (k + 1)),
                ask_price: Some(70_100 + 100 * k),
                ask_size: Some(20 * (k + 1)),
            })
            .collect(),
    );
    commit(
        &mut writer,
        vec![book, normal(HYNIX, 10, (250_000, 5), (250_500, 6))],
    );
    let mut quotes = LakeQuotes::new(lake.root());
    let depth = quotes
        .book_depth(MarketId::Kr, SAMSUNG, at(10) + 50 * MS)
        .expect("the lake answers")
        .expect("a book");
    assert_eq!(
        (
            depth.bid_sum5,
            depth.ask_sum5,
            depth.bid_sum10,
            depth.ask_sum10
        ),
        (Some(150), Some(300), Some(550), Some(1_100))
    );
    // (150 − 300) / 450 = −0.3333333…; (550 − 1 100) / 1 650 the same
    let third = stock_domain::numeric::Fixed::new(-333_333, IMBALANCE_SCALE).expect("fixed");
    assert_eq!(
        (depth.imbalance5, depth.imbalance10),
        (Some(third), Some(third))
    );
    // 70 000 → 70 100 at a 100-won tick
    assert_eq!(depth.spread_ticks, Some(1));
    assert_eq!(
        depth.bids[9].map(|(p, q)| (p.raw(), q)),
        Some((69_100, 100))
    );
    assert_eq!(depth.asks[0].map(|(p, q)| (p.raw(), q)), Some((70_100, 20)));
    assert_eq!((depth.as_of_ns, depth.cause), (at(10), None));
    // a row without a ladder: the top's spread, no sums, the cause named
    let flat = quotes
        .book_depth(MarketId::Kr, HYNIX, at(10) + 50 * MS)
        .expect("the lake answers")
        .expect("a book");
    assert_eq!(
        (flat.bid_sum5, flat.spread_ticks, flat.cause),
        (None, Some(1), Some(BOOK_NO_LADDER))
    );
}
