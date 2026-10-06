//! Goldens: the tail (`composition::lake_tail::LakeTailSource`) over a lake the
//! collector's own writer (`stock_stream::pipeline::LakeWriter`) commits to
//! while the tail reads it — the day's `S1` bucket partitions, generation after
//! generation, each a snapshot of the day so far.
//!
//! The day is Tuesday 2026-09-22 (KST). `KRX:005930` lands in bucket 03 and
//! `KRX:000660` in bucket 02 of the collector's sixteen; every row is received
//! when it becomes knowable unless a test says otherwise, as the pipeline
//! stamps a bar it closed itself.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use chrono::{Datelike, FixedOffset, NaiveDate, TimeZone, Weekday};
use stock_data::calendar::{MarketCalendar, TradingDaySet};
use stock_domain::arrow_schema::Timeframe;
use stock_domain::lake::{INTRADAY_DEFAULT_BUCKETS, bars_partition_bucketed};
use stock_domain::market::MarketId;
use stock_host::composition::lake_tail::{LakeTailSource, TAIL_PROBE_NS};
use stock_host::composition::{
    IngestClock, LakeReplaySource, MarketSource, RuntimeInput, SourceError,
};
use stock_host::service::Time;
use stock_lake::layout;
use stock_provider::orchestrator::registry::ProviderId;
use stock_stream::facts::NormalizedFact;
use stock_stream::pipeline::{BarRow, CommitUnit, LakeWriter, SOURCE_ID};

const NS: i64 = 1_000_000_000;
const MS: i64 = 1_000_000;
const ROUTE: &str = "kr-s1";
const PROVIDER: &str = "KIS_WS";
/// Bucket 03.
const A: &str = "KRX:005930";
/// Bucket 02.
const B: &str = "KRX:000660";
/// Bucket 08.
const C: &str = "KRX:035420";

struct Temp(PathBuf);

impl Temp {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "host-lake-tail-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).expect("scratch directory");
        Self(path)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        assert_eq!(self.0.parent(), Some(std::env::temp_dir().as_path()));
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn date(text: &str) -> NaiveDate {
    text.parse().expect("date")
}

/// `on` at `h:m:s` KST, ns.
fn kst(on: &str, h: u32, m: u32, s: u32) -> i64 {
    let on = date(on);
    FixedOffset::east_opt(9 * 3600)
        .expect("KST")
        .with_ymd_and_hms(on.year(), on.month(), on.day(), h, m, s)
        .single()
        .expect("a KST instant")
        .timestamp_nanos_opt()
        .expect("in range")
}

/// 2026-09-22 at `h:m:s` KST.
fn day(h: u32, m: u32, s: u32) -> i64 {
    kst("2026-09-22", h, m, s)
}

/// Unix ns, and an engine clock that started on 2026-09-20.
fn time(unix_ns: i64) -> Time {
    Time {
        unix_ns,
        monotonic_ns: unix_ns - kst("2026-09-20", 0, 0, 0),
    }
}

/// The KR session table over every weekday of September and October 2026.
fn calendar() -> Arc<dyn MarketCalendar + Send + Sync> {
    let (start, end) = (date("2026-09-01"), date("2026-10-31"));
    let open: BTreeSet<NaiveDate> = start
        .iter_days()
        .take_while(|day| *day <= end)
        .filter(|day| !matches!(day.weekday(), Weekday::Sat | Weekday::Sun))
        .collect();
    Arc::new(TradingDaySet::kr(open, (start, end), "lake-tail-golden").expect("calendar"))
}

/// The bucket partition `instrument`'s bars of the date of `ts` go to.
fn partition(instrument: &str, ts: i64) -> String {
    let on = FixedOffset::east_opt(9 * 3600)
        .expect("KST")
        .timestamp_nanos(ts)
        .date_naive()
        .to_string();
    let domain = bars_partition_bucketed(
        MarketId::Kr,
        Timeframe::S1,
        &on,
        instrument,
        INTRADAY_DEFAULT_BUCKETS,
    )
    .expect("bucketed partition");
    layout::from_domain_partition("bars", &domain).expect("below the dataset")
}

/// The traded second `ts` of `instrument` at revision `revision`, knowable and
/// received at `received`.
fn bar(instrument: &str, ts: i64, revision: u32, received: i64) -> BarRow {
    BarRow {
        instrument_id: instrument.to_string(),
        market: "KR".to_string(),
        ts_ns: ts,
        open: 10_000,
        high: 10_000 + i64::from(revision),
        low: 10_000,
        close: 10_000,
        price_scale: 0,
        volume: 100,
        turnover: None,
        pit_available_at_ns: received,
        quality: "HEALTHY".to_string(),
        source_id: SOURCE_ID.to_string(),
        revision,
        ingested_at_ns: Some(received),
    }
}

/// Commits `rows` through `writer`, one unit per partition — the collector's
/// flush: each partition's next generation holds its whole day so far.
fn commit(writer: &mut LakeWriter, rows: Vec<BarRow>) {
    let mut units: std::collections::BTreeMap<String, Vec<BarRow>> =
        std::collections::BTreeMap::new();
    for row in rows {
        units
            .entry(partition(&row.instrument_id, row.ts_ns))
            .or_default()
            .push(row);
    }
    for (partition, rows) in units {
        writer
            .commit(&CommitUnit {
                partition,
                rows,
                source_revisions: Vec::new(),
            })
            .expect("committed generation");
    }
}

fn tail(root: &Path) -> LakeTailSource {
    LakeTailSource::open(
        root,
        MarketId::Kr,
        ROUTE,
        ProviderId::new(PROVIDER).expect("provider"),
        calendar(),
    )
    .expect("a tail")
}

/// Every fact the tail hands out at `at`, after its probe of `at`.
fn drain(tail: &mut LakeTailSource, at: i64) -> Vec<NormalizedFact> {
    tail.refresh(time(at)).expect("the partitions read");
    taken(tail, at)
}

/// Every fact the tail hands out at `at`, without a probe.
fn taken(tail: &mut LakeTailSource, at: i64) -> Vec<NormalizedFact> {
    let mut facts = Vec::new();
    while let Some(input) = tail.next(time(at)).expect("next") {
        match input {
            RuntimeInput::Fact { fact } => facts.push(fact),
            other => panic!("a tail emitted {other:?}"),
        }
    }
    facts
}

/// `(instrument, event instant, revision)` of each fact — its identity.
fn ids(facts: &[NormalizedFact]) -> Vec<(String, i64, u32)> {
    facts
        .iter()
        .map(|fact| (fact.instrument.clone(), fact.occurred_at_ns, fact.revision))
        .collect()
}

/// The identity of the bar of second `ts` at `revision`: its event instant is
/// the second's end.
fn id(instrument: &str, ts: i64, revision: u32) -> (String, i64, u32) {
    (instrument.to_string(), ts + NS, revision)
}

// ── the day as it is committed ──────────────────────────────────────────────

/// Before the collector's first commit the day has no directory: nothing to
/// read and nothing wrong. Then every row of every bucket comes once, in the
/// order it became knowable across the buckets; a new generation of each
/// partition — the day so far again — hands out only the rows it added, and
/// only once its probe is due.
#[test]
fn the_day_before_its_first_commit_is_no_data_then_each_row_comes_once_in_availability_order() {
    let lake = Temp::new();
    let mut tail = tail(&lake.0);
    assert!(drain(&mut tail, day(8, 50, 0)).is_empty());
    assert_eq!(tail.date(), Some(date("2026-09-22")));

    let mut writer = LakeWriter::new(lake.0.clone(), "lake-tail-golden");
    commit(
        &mut writer,
        vec![
            bar(A, day(9, 0, 0), 0, day(9, 0, 1)),
            bar(A, day(9, 0, 1), 0, day(9, 0, 2)),
            bar(B, day(9, 0, 0), 0, day(9, 0, 1) + 500 * MS),
        ],
    );
    assert_ne!(partition(A, day(9, 0, 0)), partition(B, day(9, 0, 0)));
    let first = drain(&mut tail, day(9, 0, 5));
    assert_eq!(
        ids(&first),
        [
            id(A, day(9, 0, 0), 0),
            id(B, day(9, 0, 0), 0),
            id(A, day(9, 0, 1), 0),
        ],
        "availability order across the two buckets"
    );
    assert!(
        first
            .iter()
            .all(|fact| fact.route == ROUTE && fact.ingested_at_ns == fact.available_at_ns),
        "the rows' own receipt clock"
    );

    commit(
        &mut writer,
        vec![
            bar(A, day(9, 0, 2), 0, day(9, 0, 3)),
            bar(B, day(9, 0, 1), 0, day(9, 0, 2)),
        ],
    );
    assert!(
        drain(&mut tail, day(9, 0, 5) + TAIL_PROBE_NS - 1).is_empty(),
        "inside the probe interval the new generations are not read"
    );
    assert_eq!(
        ids(&drain(&mut tail, day(9, 0, 5) + TAIL_PROBE_NS)),
        [id(B, day(9, 0, 1), 0), id(A, day(9, 0, 2), 0)],
        "only what the new generations added"
    );
    assert!(
        drain(&mut tail, day(9, 0, 10)).is_empty(),
        "the same generations again hand out nothing"
    );
}

/// No fact leaves before its own ingest instant, and the order is receipt
/// order: a bar knowable first and received late does not hold back one
/// received before it (`DELIVERY_REPLAY`: ingest delay *and* order); two bars
/// received at one instant go by availability, then identity — the replay
/// source's rule, fact for fact.
#[test]
fn nothing_leaves_before_its_ingest_instant_and_the_order_is_receipt_order() {
    let lake = Temp::new();
    let mut late = bar(A, day(9, 0, 0), 0, day(9, 0, 9));
    late.pit_available_at_ns = day(9, 0, 5);
    // Received together at +9 s with the late bar, knowable later than it.
    let mut together = bar(C, day(9, 0, 2), 0, day(9, 0, 9));
    together.pit_available_at_ns = day(9, 0, 8);
    let mut writer = LakeWriter::new(lake.0.clone(), "lake-tail-golden");
    commit(
        &mut writer,
        vec![late, together, bar(B, day(9, 0, 1), 0, day(9, 0, 6))],
    );
    let mut tail = tail(&lake.0);
    let first = drain(&mut tail, day(9, 0, 7));
    assert_eq!(
        ids(&first),
        [id(B, day(9, 0, 1), 0)],
        "received at +6 s, not held behind a bar received at +9 s"
    );
    assert!(taken(&mut tail, day(9, 0, 9) - 1).is_empty());
    let at_receipt = taken(&mut tail, day(9, 0, 9));
    assert_eq!(
        ids(&at_receipt),
        [id(A, day(9, 0, 0), 0), id(C, day(9, 0, 2), 0)],
        "one receipt instant: availability, then identity"
    );
    assert_eq!(
        (at_receipt[0].available_at_ns, at_receipt[0].ingested_at_ns),
        (day(9, 0, 5), day(9, 0, 9)),
        "both clocks as the row recorded them"
    );
}

/// A correction of an earlier second is a new identity and comes when it is
/// knowable, after the later second it follows — exactly what a replay of the
/// partition's final generation emits.
#[test]
fn a_correction_comes_when_it_is_knowable_as_the_replay_emits_it() {
    let lake = Temp::new();
    let mut writer = LakeWriter::new(lake.0.clone(), "lake-tail-golden");
    let mut tail = tail(&lake.0);
    commit(
        &mut writer,
        vec![
            bar(A, day(9, 0, 0), 0, day(9, 0, 1)),
            bar(A, day(9, 0, 1), 0, day(9, 0, 2)),
        ],
    );
    let mut followed = drain(&mut tail, day(9, 0, 3));
    commit(
        &mut writer,
        vec![
            bar(A, day(9, 0, 0), 1, day(9, 0, 4)),
            bar(A, day(9, 0, 2), 0, day(9, 0, 4) + 500 * MS),
        ],
    );
    followed.extend(drain(&mut tail, day(9, 0, 5)));
    assert_eq!(
        ids(&followed),
        [
            id(A, day(9, 0, 0), 0),
            id(A, day(9, 0, 1), 0),
            id(A, day(9, 0, 0), 1),
            id(A, day(9, 0, 2), 0),
        ]
    );

    let mut replay = LakeReplaySource::open(
        &lake.0,
        &partition(A, day(9, 0, 0)),
        ROUTE,
        ProviderId::new(PROVIDER).expect("provider"),
        IngestClock::Row,
    )
    .expect("the final generation");
    let mut replayed = Vec::new();
    while let Some(RuntimeInput::Fact { fact }) = replay.next(time(day(9, 1, 0))).expect("next") {
        replayed.push(fact);
    }
    assert_eq!(followed, replayed, "fact for fact");
}

/// A restarted tail takes up after the facts the journal handed back — the
/// rest of the day, and a fact taken but never journaled (a crash before its
/// commit) comes again.
#[test]
fn a_restarted_tail_takes_up_after_the_facts_the_journal_handed_back() {
    let lake = Temp::new();
    let mut writer = LakeWriter::new(lake.0.clone(), "lake-tail-golden");
    commit(
        &mut writer,
        vec![
            bar(A, day(9, 0, 0), 0, day(9, 0, 1)),
            bar(B, day(9, 0, 0), 0, day(9, 0, 2)),
            bar(A, day(9, 0, 1), 0, day(9, 0, 3)),
        ],
    );
    let mut first = tail(&lake.0);
    let taken = drain(&mut first, day(9, 0, 4));
    assert_eq!(taken.len(), 3);
    commit(&mut writer, vec![bar(B, day(9, 0, 1), 0, day(9, 0, 5))]);

    // The journal holds the first two; the third was applied and never
    // committed.
    let mut restarted = tail(&lake.0);
    for fact in &taken[..2] {
        restarted.resume(fact);
    }
    assert_eq!(
        ids(&drain(&mut restarted, day(9, 0, 6))),
        [id(A, day(9, 0, 1), 0), id(B, day(9, 0, 1), 0)]
    );
}

// ── what cannot be read ─────────────────────────────────────────────────────

/// A generation with a file that does not verify is refused whole — none of
/// its rows — and named; a `bars.v1` generation, which never recorded a
/// receipt clock, likewise. Every other partition is read regardless; the
/// refused generation is not read again, and the writer's next generation of
/// the partition is.
#[test]
fn a_generation_that_cannot_be_read_is_refused_whole_and_read_again_once_it_moves() {
    let lake = Temp::new();
    let mut writer = LakeWriter::new(lake.0.clone(), "lake-tail-golden");
    commit(
        &mut writer,
        vec![
            bar(A, day(9, 0, 0), 0, day(9, 0, 1)),
            bar(B, day(9, 0, 0), 0, day(9, 0, 2)),
        ],
    );
    LakeWriter::without_row_ingest_clock(lake.0.clone(), "lake-tail-golden-v1")
        .commit(&CommitUnit {
            partition: partition(C, day(9, 0, 0)),
            rows: vec![bar(C, day(9, 0, 0), 0, day(9, 0, 1))],
            source_revisions: Vec::new(),
        })
        .expect("a bars.v1 generation");
    // One data file of bucket 03's generation 1, damaged.
    let damaged = layout::generation_dir(
        &layout::partition_dir(&lake.0, "bars", &partition(A, day(9, 0, 0))).expect("dir"),
        1,
    );
    let file = fs::read_dir(&damaged)
        .expect("generation files")
        .map(|entry| entry.expect("entry").path())
        .find(|path| path.extension().is_some_and(|ext| ext == "parquet"))
        .expect("a data file");
    let mut bytes = fs::read(&file).expect("bytes");
    let middle = bytes.len() / 2;
    bytes[middle] ^= 0xFF;
    fs::write(&file, bytes).expect("damaged");

    let mut tail = tail(&lake.0);
    let refused = tail
        .refresh(time(day(9, 0, 5)))
        .expect_err("two partitions are unread");
    let SourceError::Unread(unread) = refused else {
        panic!("{refused:?}")
    };
    assert_eq!(unread.len(), 2, "{unread:?}");
    assert!(
        unread[0].starts_with(&partition(A, day(9, 0, 0))) && unread[0].contains("did not verify"),
        "{unread:?}"
    );
    assert!(
        unread[1].starts_with(&partition(C, day(9, 0, 0)))
            && unread[1].contains("no per-row ingest clock"),
        "{unread:?}"
    );
    assert_eq!(
        ids(&taken(&mut tail, day(9, 0, 5))),
        [id(B, day(9, 0, 0), 0)],
        "the readable partition, and nothing of the refused ones"
    );
    assert!(
        drain(&mut tail, day(9, 0, 7)).is_empty(),
        "a refused generation is not read again"
    );

    // The collector's next commit rewrites every file of the partition.
    commit(&mut writer, vec![bar(A, day(9, 0, 1), 0, day(9, 0, 8))]);
    assert_eq!(
        ids(&drain(&mut tail, day(9, 0, 9))),
        [id(A, day(9, 0, 0), 0), id(A, day(9, 0, 1), 0)]
    );
}

// ── the next session ────────────────────────────────────────────────────────

/// Once the session is over the tail reads its date one last time — a row
/// committed late is still taken — and follows the next trading day's
/// partitions; it never goes back to a date it left. A tail first started
/// after the session reads that day before it moves on.
#[test]
fn the_tail_moves_to_the_next_session_once_this_one_is_over() {
    let lake = Temp::new();
    let mut writer = LakeWriter::new(lake.0.clone(), "lake-tail-golden");
    let mut tail = tail(&lake.0);
    commit(&mut writer, vec![bar(A, day(15, 19, 0), 0, day(15, 19, 1))]);
    assert_eq!(
        ids(&drain(&mut tail, day(15, 25, 0))),
        [id(A, day(15, 19, 0), 0)]
    );
    assert_eq!(tail.date(), Some(date("2026-09-22")));

    commit(
        &mut writer,
        vec![bar(A, day(15, 19, 59), 0, day(15, 20, 0))],
    );
    assert_eq!(
        ids(&drain(&mut tail, day(16, 0, 0))),
        [id(A, day(15, 19, 59), 0)],
        "the date's last read"
    );
    assert_eq!(tail.date(), Some(date("2026-09-23")));

    let next = kst("2026-09-23", 9, 0, 0);
    commit(
        &mut writer,
        vec![
            bar(A, next, 0, next + NS),
            bar(A, day(15, 19, 58), 0, day(16, 30, 0)),
        ],
    );
    assert_eq!(
        ids(&drain(&mut tail, next + 5 * NS)),
        [id(A, next, 0)],
        "the next day's bar, and nothing more of the day it left"
    );

    // A tail started after the session — a runtime restarted at 17:00 —
    // reads what that day committed before it moves on.
    let mut late = self::tail(&lake.0);
    assert_eq!(
        ids(&drain(&mut late, day(17, 0, 0))),
        [
            id(A, day(15, 19, 0), 0),
            id(A, day(15, 19, 59), 0),
            id(A, day(15, 19, 58), 0),
        ]
    );
    assert_eq!(late.date(), Some(date("2026-09-23")));
    assert_eq!(ids(&taken(&mut late, next + 5 * NS)), [id(A, next, 0)]);
}

// ── the minute tape ─────────────────────────────────────────────────────────

/// The minute tape's tail reads `bars_rest/market=KR/tf=M1/…` as the
/// collector's tape writer commits it: each row an `OHLCV.M1` fact ending a
/// minute after its label, under its own receipt clock; the prints' tail of
/// the same lake sees none of it, and the two provenances name their tapes.
#[test]
fn the_minute_tape_tail_reads_bars_rest_and_ends_each_bar_a_minute_later() {
    use stock_host::composition::lake_tail::TailTape;
    use stock_stream::tape::{TAPE_DATASET, TAPE_SOURCE_ID};

    let lake = Temp::new();
    let mut writer = LakeWriter::for_dataset(
        lake.0.clone(),
        "lake-tail-minutes",
        TAPE_DATASET,
        Timeframe::M1,
    );
    let minute = |instrument: &str, start: i64, received: i64| BarRow {
        source_id: TAPE_SOURCE_ID.to_string(),
        ..bar(instrument, start, 0, received)
    };
    let mut units: std::collections::BTreeMap<String, Vec<BarRow>> =
        std::collections::BTreeMap::new();
    for row in [
        minute(A, day(9, 0, 0), day(9, 1, 2)),
        minute(A, day(9, 1, 0), day(9, 2, 2)),
        minute(B, day(9, 0, 0), day(9, 1, 2) + 300 * MS),
    ] {
        let domain = bars_partition_bucketed(
            MarketId::Kr,
            Timeframe::M1,
            "2026-09-22",
            &row.instrument_id,
            INTRADAY_DEFAULT_BUCKETS,
        )
        .expect("bucketed partition");
        units
            .entry(layout::from_domain_partition("bars", &domain).expect("below the dataset"))
            .or_default()
            .push(row);
    }
    for (partition, rows) in units {
        assert!(partition.starts_with("market=KR/tf=M1/date=2026-09-22/bucket="));
        writer
            .commit(&CommitUnit {
                partition,
                rows,
                source_revisions: Vec::new(),
            })
            .expect("committed generation");
    }

    let mut minutes = LakeTailSource::open_tape(
        &lake.0,
        MarketId::Kr,
        "kr-m1",
        ProviderId::new("KIS_REST").expect("provider"),
        calendar(),
        TailTape::RestMinutes,
    )
    .expect("a minute tail");
    let facts = drain(&mut minutes, day(9, 2, 5));
    assert_eq!(
        ids(&facts),
        [
            (A.to_string(), day(9, 1, 0), 0),
            (B.to_string(), day(9, 1, 0), 0),
            (A.to_string(), day(9, 2, 0), 0),
        ],
        "each minute ends 60 s after its label, in receipt order"
    );
    assert!(facts.iter().all(|fact| fact.route == "kr-m1"
        && fact.provider.as_str() == "KIS_REST"
        && fact.ingested_at_ns == fact.available_at_ns));
    let provenance = minutes.provenance();
    assert_eq!(
        (provenance.dataset.as_str(), provenance.partition.as_str()),
        (TAPE_DATASET, "market=KR/tf=M1")
    );
    let pin = minutes.last_pin().expect("pinned");
    assert!(pin.address().starts_with("bars_rest/market=KR/tf=M1/"));

    // The prints' tail of the same lake: nothing — another dataset.
    let mut prints = tail(&lake.0);
    assert!(drain(&mut prints, day(9, 2, 5)).is_empty());
    assert_eq!(prints.provenance().partition, "market=KR/tf=S1");
    assert_eq!(prints.provenance().dataset, "bars");
}

/// Bucket 03, beside `A`.
const D: &str = "KRX:000050";

/// A row that cannot become a fact — here a second at price scale 5, finer
/// than the KR scale and the lake's finest — is its instrument's, not its
/// bucket's (`lake_tail.rs`, "Errors"): every generation rewrites the day, so
/// a bucket refused for it would stay refused all day. The instrument is
/// refused for the rest of the date and said once, naming it and why; none
/// of its rows is emitted after that — its series never resumes past a hole
/// — and the other instrument of the bucket reads on, this generation and
/// the next.
#[test]
fn a_row_that_cannot_become_a_fact_refuses_its_instrument_not_its_bucket() {
    assert_eq!(partition(A, day(9, 0, 0)), partition(D, day(9, 0, 0)));
    let lake = Temp::new();
    let mut writer = LakeWriter::new(lake.0.clone(), "lake-tail-golden");
    let mut finer = bar(D, day(9, 0, 1), 0, day(9, 0, 2));
    finer.price_scale = 5;
    commit(
        &mut writer,
        vec![
            bar(A, day(9, 0, 0), 0, day(9, 0, 1)),
            bar(A, day(9, 0, 1), 0, day(9, 0, 2)),
            bar(D, day(9, 0, 0), 0, day(9, 0, 1)),
            finer,
            bar(D, day(9, 0, 2), 0, day(9, 0, 3)),
        ],
    );
    let mut tail = tail(&lake.0);
    let said = tail
        .refresh(time(day(9, 0, 5)))
        .expect_err("the refusal is said");
    let SourceError::Unread(lines) = said else {
        panic!("{said:?}")
    };
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(
        lines[0].starts_with(&partition(A, day(9, 0, 0)))
            && lines[0].contains(&format!("{D} refused for the rest of 2026-09-22"))
            && lines[0].contains("finer than the KR price scale 0"),
        "{lines:?}"
    );
    assert_eq!(
        ids(&taken(&mut tail, day(9, 0, 5))),
        [id(A, day(9, 0, 0), 0), id(A, day(9, 0, 1), 0)],
        "the bucket's other instrument, and nothing of the refused one"
    );

    // The collector's next generation rewrites the day: the other instrument
    // reads on, the refused one stays refused, and nothing is said again.
    commit(
        &mut writer,
        vec![
            bar(A, day(9, 0, 2), 0, day(9, 0, 7)),
            bar(D, day(9, 0, 3), 0, day(9, 0, 7)),
        ],
    );
    assert_eq!(
        ids(&drain(&mut tail, day(9, 0, 9))),
        [id(A, day(9, 0, 2), 0)]
    );
}
