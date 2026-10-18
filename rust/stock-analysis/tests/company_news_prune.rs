//! `stock_analysis::company_news::prune` over a real lake (Naver Search API terms K1 — no item kept
//! past 21 days; lead 2026-10-18): the expired items leave the current generation, a partition
//! left with no row is retired under the terms and read as holding none, and in the same run —
//! the lake's reader grace after the last write — every older generation that held them is
//! collected; a later item of a retired month is kept in the next month, once. Every item is judged
//! a job interval ahead (the next run's clock), whenever it was stored.

use std::path::{Path, PathBuf};

use chrono::{DateTime, Datelike, TimeZone, Utc};
use stock_analysis::company_news::{
    ITEM, KR, KR_KEEP_DAYS, KR_PRUNE_INTERVAL_NS, OK, PRUNE_WRITER, commit, naver_item,
    naver_read_row, partition, prune, read_instrument, read_partition, terms_retired,
};
use stock_lake::analysis_schema::COMPANY_NEWS_DATASET;
use stock_lake::compaction::{DEFAULT_MIN_GRACE_NS, GcRequest, gc_retired};
use stock_lake::retire::{RetireCause, RetireRequest, read_marker, retire_partition};

const DAY_NS: i64 = 86_400_000_000_000;
const MINUTE_NS: i64 = 60_000_000_000;

struct Temp(PathBuf);

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn temp(tag: &str) -> Temp {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let dir = std::env::temp_dir().join(format!(
        "sa-news-prune-{tag}-{}-{nanos}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).expect("temp dir");
    Temp(dir)
}

fn wall_ns() -> i64 {
    i64::try_from(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("after the epoch")
            .as_nanos(),
    )
    .expect("in range")
}

/// The test's wait: no sleep — the clock asked for, never behind the wall clock the lake stamps
/// its commits with.
fn settle(until: i64) -> i64 {
    until.max(wall_ns())
}

fn utc(ns: i64) -> DateTime<Utc> {
    DateTime::<Utc>::from_timestamp_nanos(ns)
}

fn at(year: i32, month: u32, day: u32) -> i64 {
    Utc.with_ymd_and_hms(year, month, day, 0, 0, 0)
        .single()
        .and_then(|t| t.timestamp_nanos_opt())
        .expect("an instant")
}

/// A publication instant 25 days before `wall` whose UTC month is the month of the read a few
/// minutes later (the item and the read share a partition).
fn published_before(wall: i64) -> i64 {
    let mut at = wall - 25 * DAY_NS;
    while utc(at).month() != utc(at + 5 * MINUTE_NS).month() {
        at -= 10 * MINUTE_NS;
    }
    at
}

fn month_bucket(ticker: &str, at: i64) -> (String, u32, String) {
    let month = utc(at).format("%Y-%m").to_string();
    let bucket = stock_analysis::statements::bucket_of(ticker);
    let name = partition(KR, &month, bucket);
    (month, bucket, name)
}

fn partition_dir(lake: &Path, name: &str) -> PathBuf {
    stock_lake::layout::partition_dir(lake, COMPANY_NEWS_DATASET, name).expect("dir")
}

/// The generation directories left on disk.
fn generation_dirs(lake: &Path, name: &str) -> Vec<String> {
    let mut out: Vec<String> = std::fs::read_dir(partition_dir(lake, name))
        .expect("partition dir")
        .filter_map(|entry| {
            let entry = entry.ok()?;
            let name = entry.file_name().to_string_lossy().into_owned();
            (entry.path().is_dir() && name.starts_with(stock_lake::layout::GENERATION_PREFIX))
                .then_some(name)
        })
        .collect();
    out.sort();
    out
}

fn item_of(
    ticker: &str,
    title: &str,
    published: i64,
    received: i64,
) -> stock_analysis::company_news::NewsRow {
    naver_item(
        ticker,
        "KR-000000660",
        "SK하이닉스",
        "Thu, 01 Oct 2026 09:10:00 +0900",
        published,
        title,
        "d",
        "https://news.example.com/2",
        received,
        received,
    )
}

/// The expired item leaves the partition; in the same run every generation behind the new
/// `CURRENT` — the first (holding it), the one the prune superseded — is collected; the read rows
/// stay.
#[test]
fn prune_drops_the_expired_items_and_collects_every_generation_that_held_them_in_the_same_run() {
    let dir = temp("gc");
    let lake = dir.0.as_path();
    let wall = wall_ns();
    let published = published_before(wall);
    let read_at = published + MINUTE_NS;
    let day = utc(read_at).date_naive();
    let ticker = "005930";
    // Generation 1: the read and its item, stored while fresh.
    let read = naver_read_row(
        ticker,
        Some("KR-000000335"),
        Some("삼성전자"),
        day,
        Some(1),
        OK,
        read_at,
        read_at,
    );
    let item = naver_item(
        ticker,
        "KR-000000335",
        "삼성전자",
        "Thu, 01 Oct 2026 09:10:00 +0900",
        published,
        "삼성전자 수주",
        "d",
        "https://news.example.com/1",
        read_at,
        read_at,
    );
    let first = commit(lake, vec![read.clone(), item]).expect("commit 1");
    assert_eq!(first.len(), 1, "one partition");
    // Generation 2: the day read again (two items listed).
    let mut again = read;
    again.items = Some(2);
    again.last_seen_ns = read_at + MINUTE_NS;
    let second = commit(lake, vec![again]).expect("commit 2");
    assert_eq!(second[0].generation, 2);
    let (month, bucket, name) = month_bucket(ticker, read_at);
    let mut asked = Vec::new();
    let mut wait = |until: i64| {
        asked.push(until);
        settle(until)
    };
    let report = prune(lake, wall, true, &mut wait).expect("prune");
    assert_eq!(report.expired, 1);
    assert_eq!(report.rewritten, vec![name.clone()]);
    assert!(report.retired.is_empty());
    assert_eq!(report.commits[0].generation, 3);
    assert_eq!(report.collected, vec![(name.clone(), vec![1, 2])]);
    assert!(report.kept_for_readers.is_empty());
    assert!(report.gc_errors.is_empty());
    // The collection waited for the lake's reader grace after the commit.
    let last = asked.last().copied().expect("the collection's wait");
    assert!(last > wall + DEFAULT_MIN_GRACE_NS, "{last} after {wall}");
    assert!(report.collected_at_ns.is_some_and(|clock| clock >= last));
    assert_eq!(generation_dirs(lake, &name), ["gen-3"]);
    let rows = read_partition(lake, KR, &month, bucket).expect("read");
    assert_eq!(rows.len(), 1);
    assert!(
        rows.iter().all(|r| r.row_kind != ITEM),
        "no Naver item is left"
    );
}

/// A partition whose every row is past the window — items of a month no read of the bucket fell
/// in — is retired under the terms (no successor, the reason in the marker), read from then on
/// as holding none, and collected in the same run, `CURRENT` included: no Naver item is left on
/// disk. A dry run only names it; a run before the item is due leaves it alone.
#[test]
fn a_partition_of_expired_items_only_is_retired_under_the_terms_and_collected() {
    let dir = temp("empty");
    let lake = dir.0.as_path();
    let wall = wall_ns();
    let published = published_before(wall);
    let ticker = "000660";
    commit(
        lake,
        vec![item_of(
            ticker,
            "SK하이닉스 급락",
            published,
            published + MINUTE_NS,
        )],
    )
    .expect("commit");
    let (month, bucket, name) = month_bucket(ticker, published);

    let early = prune(lake, published + MINUTE_NS, true, &mut settle).expect("not yet due");
    assert_eq!((early.expired, early.retired.len()), (0, 0));
    // Nothing written: the collection runs at once and finds nothing behind CURRENT.
    assert!(early.collected.is_empty() && early.gc_errors.is_empty());
    assert!(early.kept_for_readers.is_empty());
    let dry = prune(lake, wall, false, &mut settle).expect("dry run");
    assert_eq!(dry.retired, vec![name.clone()]);
    assert!(dry.collected_at_ns.is_none() && dry.collected.is_empty());
    assert_eq!(
        read_partition(lake, KR, &month, bucket)
            .expect("read")
            .len(),
        1
    );

    let done = prune(lake, wall, true, &mut settle).expect("prune");
    assert_eq!(done.retired, vec![name.clone()]);
    assert!(done.commits.is_empty());
    assert_eq!(done.collected, vec![(name.clone(), vec![1])]);
    assert!(done.gc_errors.is_empty(), "{:?}", done.gc_errors);
    let marker = read_marker(&partition_dir(lake, &name))
        .expect("marker")
        .expect("retired");
    assert_eq!(marker.cause, RetireCause::TermsExpiry);
    assert!(marker.successors.is_empty());
    assert_eq!(marker.writer_id, PRUNE_WRITER);
    assert!(marker.reason.contains("K1"), "{}", marker.reason);
    assert!(terms_retired(lake, &name).expect("marker"));
    assert!(
        read_partition(lake, KR, &month, bucket)
            .expect("read")
            .is_empty()
    );
    assert!(
        generation_dirs(lake, &name).is_empty(),
        "no generation left"
    );
    assert!(!stock_lake::layout::current_path(&partition_dir(lake, &name)).exists());
    // Done is done: the next run reads nothing there and writes nothing.
    let next = prune(lake, wall, true, &mut settle).expect("again");
    assert_eq!(
        (next.partitions, next.expired, next.retired.len()),
        (0, 0, 0)
    );
}

/// A partition retired under the terms reads as holding none before the gc collected it (the
/// named read refuses, the marker says why) and after (no `CURRENT`); a partition retired because
/// its rows moved still refuses.
#[test]
fn a_terms_retirement_reads_as_holding_none_and_a_move_still_refuses() {
    let dir = temp("read");
    let lake = dir.0.as_path();
    let wall = wall_ns();
    let published = published_before(wall);
    let ticker = "000660";
    commit(
        lake,
        vec![item_of(
            ticker,
            "SK하이닉스 수주",
            published,
            published + MINUTE_NS,
        )],
    )
    .expect("commit");
    let (month, bucket, name) = month_bucket(ticker, published);
    let at = wall_ns();
    retire_partition(&RetireRequest {
        root: lake,
        dataset: COMPANY_NEWS_DATASET,
        partition: &name,
        generation: 1,
        successors: &[],
        cause: RetireCause::TermsExpiry,
        writer_id: PRUNE_WRITER,
        reason: "terms K1",
        now_ns: at,
    })
    .expect("retired");
    assert!(stock_lake::layout::current_path(&partition_dir(lake, &name)).is_file());
    assert!(
        read_partition(lake, KR, &month, bucket)
            .expect("before gc")
            .is_empty()
    );
    gc_retired(&GcRequest {
        root: lake,
        dataset: COMPANY_NEWS_DATASET,
        partition: &name,
        grace_ns: DEFAULT_MIN_GRACE_NS,
        min_grace_ns: DEFAULT_MIN_GRACE_NS,
        quarantine_grace_ns: DEFAULT_MIN_GRACE_NS,
        now_ns: at + 2 * DEFAULT_MIN_GRACE_NS,
        pinned: &[],
    })
    .expect("gc");
    assert!(!stock_lake::layout::current_path(&partition_dir(lake, &name)).exists());
    assert!(
        read_partition(lake, KR, &month, bucket)
            .expect("after gc")
            .is_empty()
    );

    let other = "005930";
    commit(
        lake,
        vec![item_of(
            other,
            "삼성전자 수주",
            published,
            published + MINUTE_NS,
        )],
    )
    .expect("commit");
    let (month, bucket, moved) = month_bucket(other, published);
    assert_ne!(moved, name, "another bucket");
    let successors = vec![partition(KR, "2099-01", bucket)];
    retire_partition(&RetireRequest {
        root: lake,
        dataset: COMPANY_NEWS_DATASET,
        partition: &moved,
        generation: 1,
        successors: &successors,
        cause: RetireCause::Moved,
        writer_id: PRUNE_WRITER,
        reason: "moved",
        now_ns: wall_ns(),
    })
    .expect("moved");
    assert!(read_partition(lake, KR, &month, bucket).is_err());
}

/// After its publication month's partition was retired under the terms, an item still inside
/// the window (a ticker of the bucket first read later) is kept in the next month — read once
/// over both months, and the same month on its next sighting; an item whose every month up to
/// its receipt was retired is refused, not dropped.
#[test]
fn an_item_of_a_retired_month_is_kept_in_the_next_month_once() {
    let dir = temp("reroute");
    let lake = dir.0.as_path();
    let ticker = "000660";
    let bucket = stock_analysis::statements::bucket_of(ticker);
    let september = partition(KR, "2026-09", bucket);
    let october = partition(KR, "2026-10", bucket);
    commit(
        lake,
        vec![item_of(
            ticker,
            "SK하이닉스 급락",
            at(2026, 9, 10),
            at(2026, 9, 20),
        )],
    )
    .expect("commit");
    let done = prune(lake, at(2026, 10, 5), true, &mut settle).expect("prune");
    assert_eq!(done.retired, vec![september.clone()]);
    assert!(terms_retired(lake, &september).expect("marker"));

    let late = item_of(ticker, "SK하이닉스 수주", at(2026, 9, 28), at(2026, 10, 6));
    let reports = commit(lake, vec![late.clone()]).expect("commit late");
    assert_eq!(reports.len(), 1);
    assert_eq!(reports[0].partition, october);
    assert!(
        read_partition(lake, KR, "2026-09", bucket)
            .expect("sep")
            .is_empty()
    );
    let months = ["2026-09".to_string(), "2026-10".to_string()];
    let rows = read_instrument(lake, KR, ticker, &months).expect("rows");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].item_key, late.item_key);

    let mut seen_again = late.clone();
    seen_again.available_at_ns = at(2026, 10, 7);
    seen_again.last_seen_ns = at(2026, 10, 7);
    seen_again.collected_at_ns = at(2026, 10, 7);
    let reports = commit(lake, vec![seen_again]).expect("commit again");
    assert_eq!(reports[0].partition, october);
    let rows = read_partition(lake, KR, "2026-10", bucket).expect("oct");
    assert_eq!(rows.len(), 1, "one item, not two");
    assert_eq!(
        (rows[0].available_at_ns, rows[0].last_seen_ns),
        (at(2026, 10, 6), at(2026, 10, 7))
    );

    // Received in September itself: no later month up to its receipt to keep it in.
    let refused = item_of(ticker, "SK하이닉스 공시", at(2026, 9, 15), at(2026, 9, 30));
    let err = commit(lake, vec![refused]).expect_err("refused");
    assert!(err.to_string().contains("retired under the terms"), "{err}");
}

/// The clock runs one job interval ahead ([`KR_PRUNE_INTERVAL_NS`], the daily job): a run deletes
/// the item that would pass 21 days from its publication before the next run, keeps the one
/// exactly at that boundary until a run after it; a pass never stores an item already due.
#[test]
fn the_prune_judges_a_job_interval_ahead() {
    let dir = temp("interval");
    let lake = dir.0.as_path();
    let ticker = "005930";
    let published = at(2026, 9, 10);
    let received = published + MINUTE_NS;
    let read = naver_read_row(
        ticker,
        Some("KR-000000335"),
        Some("삼성전자"),
        utc(received).date_naive(),
        Some(2),
        OK,
        received,
        received,
    );
    let stays = item_of(ticker, "삼성전자 수주", published, received);
    let goes = item_of(ticker, "삼성전자 급락", published - 1, received);
    commit(lake, vec![read, stays.clone(), goes]).expect("commit");
    let (month, bucket, _) = month_bucket(ticker, published);
    let items = || -> Vec<String> {
        read_partition(lake, KR, &month, bucket)
            .expect("read")
            .into_iter()
            .filter(|r| r.row_kind == ITEM)
            .map(|r| r.item_key)
            .collect()
    };
    // The run whose next run falls exactly 21 days after `published`.
    let run = published + KR_KEEP_DAYS * DAY_NS - KR_PRUNE_INTERVAL_NS;
    let first = prune(lake, run, true, &mut settle).expect("prune");
    assert_eq!((first.expired, first.retired.len()), (1, 0));
    assert_eq!(items(), vec![stays.item_key.clone()]);
    let second = prune(lake, run + 1, true, &mut settle).expect("prune");
    assert_eq!(second.expired, 1);
    assert!(items().is_empty(), "the read row stays, no item");
    // A pass at that clock does not store it again.
    let again = item_of(ticker, "삼성전자 수주", published, run + 1);
    assert!(commit(lake, vec![again]).expect("commit").is_empty());
    assert!(items().is_empty());
}

/// A read past the 21 days keeps its row — day, status, the name asked — with its derived cells
/// blanked (`items`, `window_from`: K1 2.3, lead 2026-10-19); a fresh read is left as it is; the
/// partition is rewritten, never retired for it.
#[test]
fn a_read_past_the_window_keeps_its_row_without_its_derived_cells() {
    let dir = temp("reads");
    let lake = dir.0.as_path();
    let ticker = "005930";
    let old_at = at(2026, 9, 2);
    let fresh_at = at(2026, 9, 28);
    let mut old = naver_read_row(
        ticker,
        Some("KR-000000335"),
        Some("삼성전자"),
        utc(old_at).date_naive(),
        Some(100),
        OK,
        old_at,
        old_at,
    );
    old.window_from = Some(stock_analysis::time::date32(utc(old_at).date_naive()));
    let fresh = naver_read_row(
        ticker,
        Some("KR-000000335"),
        Some("삼성전자"),
        utc(fresh_at).date_naive(),
        Some(7),
        OK,
        fresh_at,
        fresh_at,
    );
    commit(lake, vec![old, fresh]).expect("commit");
    let bucket = stock_analysis::statements::bucket_of(ticker);
    let dry = prune(lake, at(2026, 10, 1), false, &mut settle).expect("dry");
    assert_eq!((dry.reads_blanked, dry.expired), (1, 0));
    let done = prune(lake, at(2026, 10, 1), true, &mut settle).expect("prune");
    assert_eq!(done.reads_blanked, 1);
    assert!(done.retired.is_empty());
    assert_eq!(done.rewritten, vec![partition(KR, "2026-09", bucket)]);
    let rows = read_partition(lake, KR, "2026-09", bucket).expect("read");
    let read_of = |day: chrono::NaiveDate| {
        rows.iter()
            .find(|r| r.item_key == stock_analysis::company_news::read_key(day))
            .expect("the read")
    };
    let old = read_of(utc(old_at).date_naive());
    assert_eq!((old.items, old.window_from), (None, None));
    assert_eq!(old.status.as_deref(), Some(OK));
    assert_eq!(old.name_queried.as_deref(), Some("삼성전자"));
    assert_eq!(read_of(utc(fresh_at).date_naive()).items, Some(7));
    // Done is done: nothing left to blank.
    let again = prune(lake, at(2026, 10, 1), true, &mut settle).expect("again");
    assert_eq!(again.reads_blanked, 0);
}
