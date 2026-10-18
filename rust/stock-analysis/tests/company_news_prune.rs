//! `stock_analysis::company_news::prune` over a real lake (Naver Search API terms K1 — no item kept
//! past 21 days): the expired items leave the current generation, and the older generations that
//! still hold them are collected by the lake's gc after the commit (the one just superseded kept
//! for a reader); a partition left with no row is reported, not emptied.

use std::path::PathBuf;

use chrono::{DateTime, Datelike, Utc};
use stock_analysis::company_news::{
    ITEM, KR, OK, commit, naver_item, naver_read_row, partition, prune, read_partition,
};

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

fn utc(ns: i64) -> DateTime<Utc> {
    DateTime::<Utc>::from_timestamp_nanos(ns)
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

/// The expired item leaves the partition; the first generation (holding it) is collected, the one
/// the prune superseded is kept for a reader; the read rows stay.
#[test]
fn prune_drops_the_expired_items_and_collects_the_generations_that_held_them() {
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
    // The prune, two minutes after the commits (past the lake's 60 s grace).
    let report = prune(lake, wall + 2 * MINUTE_NS, true, None).expect("prune");
    assert_eq!(report.expired, 1);
    assert_eq!(report.rewritten, vec![name.clone()]);
    assert!(report.would_empty.is_empty());
    assert_eq!(report.commits[0].generation, 3);
    assert_eq!(report.collected, vec![(name.clone(), vec![1])]);
    assert_eq!(report.kept_for_readers, vec![(name, 2)]);
    assert!(report.gc_errors.is_empty());
    let rows = read_partition(lake, KR, &month, bucket).expect("read");
    assert_eq!(rows.len(), 1);
    assert!(
        rows.iter().all(|r| r.row_kind != ITEM),
        "no Naver item is left"
    );
}

/// A partition whose every row is past the window — items of a month no read of the bucket fell
/// in — is reported (`would_empty`), not emptied: the lake refuses an empty commit and a
/// retirement names successors (the K1 residue the lead decides on).
#[test]
fn a_partition_of_expired_items_only_is_reported_not_emptied() {
    let dir = temp("empty");
    let lake = dir.0.as_path();
    let wall = wall_ns();
    let published = published_before(wall);
    let ticker = "000660";
    let item = naver_item(
        ticker,
        "KR-000000660",
        "SK하이닉스",
        "Thu, 01 Oct 2026 09:10:00 +0900",
        published,
        "SK하이닉스 급락",
        "d",
        "https://news.example.com/2",
        published + MINUTE_NS,
        published + MINUTE_NS,
    );
    commit(lake, vec![item]).expect("commit");
    let (month, bucket, name) = month_bucket(ticker, published);
    let dry = prune(lake, wall + 2 * MINUTE_NS, false, None).expect("dry run");
    assert_eq!(dry.would_empty, vec![name.clone()]);
    let done = prune(lake, wall + 2 * MINUTE_NS, true, None).expect("prune");
    assert_eq!(done.would_empty, vec![name]);
    assert!(done.commits.is_empty() && done.collected.is_empty());
    assert_eq!(
        read_partition(lake, KR, &month, bucket)
            .expect("read")
            .len(),
        1
    );
    // A floor after the item's first storage leaves it to the owner's decision (not counted).
    let floored = prune(lake, wall + 2 * MINUTE_NS, true, Some(wall)).expect("floored");
    assert_eq!((floored.expired, floored.would_empty.len()), (0, 0));
}
