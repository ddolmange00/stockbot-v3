//! Golden: `chart_series/*_1d.json` → `bars.v1` Parquet.
//!
//! The fixture is three documents that cover the four decisions the converter
//! has to get right: a KR file at scale 0 with `gap_count = 0`, a US file at
//! scale 2 with `gap_count > 0`, and a file whose prices need five decimals.
//! The expected timestamps are written as literal epoch nanoseconds, computed
//! independently of this code (`zoneinfo`, `datetime(…, ZoneInfo("Asia/Seoul"))`),
//! so a change in the session table or in the timezone plumbing fails here
//! instead of silently re-dating every bar in the lake.

mod common;

use common::{Bar, TempRoot, chart_series, list_files};
use stock_domain::market::MarketId;
use stock_migrate::bars::{
    BarsOptions, FileStatus, PartitionStatus, REPORT_FILE, session_open_ns, write_report,
};

/// 2026-09-17 09:00:00 KST.
const KR_2026_09_17_NS: i64 = 1_789_603_200_000_000_000;
/// 2026-09-18 09:00:00 KST.
const KR_2026_09_18_NS: i64 = 1_789_689_600_000_000_000;
/// 2026-09-18 09:30:00 EDT.
const US_2026_09_18_NS: i64 = 1_789_738_200_000_000_000;
/// 2026-11-20 09:30:00 EST — the same wall clock, a different UTC offset.
const US_2026_11_20_NS: i64 = 1_795_185_000_000_000_000;

const KR_AS_OF: &str = "2026-09-18T06:40:53.882800+00:00";
const US_AS_OF: &str = "2026-09-19T00:10:00+00:00";

/// Writes the three-document fixture and returns the observe root.
fn fixture() -> TempRoot {
    let root = TempRoot::new("bars");
    root.write(
        "chart_series/KR_000100_1d.json",
        &chart_series(
            "bars_kr0001",
            "KR",
            "000100",
            "kis_daily@membership=20260918_daily_history",
            KR_AS_OF,
            Some(0),
            &[
                Bar {
                    date: "2026-09-17",
                    open: 77800.0,
                    high: 78200.0,
                    low: 77000.0,
                    close: 77500.0,
                    volume: 140552.0,
                },
                Bar {
                    date: "2026-09-18",
                    open: 78000.0,
                    high: 78300.0,
                    low: 75900.0,
                    close: 75900.0,
                    volume: 476000.0,
                },
            ],
        ),
    );
    root.write(
        "chart_series/US_AAPL_1d.json",
        &chart_series(
            "bars_us0001",
            "US",
            "AAPL",
            "kis_us_daily_history",
            US_AS_OF,
            Some(3),
            &[Bar {
                date: "2026-09-18",
                open: 165.25,
                high: 166.88,
                low: 165.12,
                close: 166.77,
                volume: 51218209.0,
            }],
        ),
    );
    root.write(
        "chart_series/KR_000200_1d.json",
        &chart_series(
            "bars_kr0002",
            "KR",
            "000200",
            "kis_daily",
            KR_AS_OF,
            Some(0),
            &[Bar {
                date: "2026-09-18",
                open: 1.00001,
                high: 1.00009,
                low: 1.00001,
                close: 1.00007,
                volume: 10.0,
            }],
        ),
    );
    root
}

fn options(observe: &TempRoot, lake: &TempRoot) -> BarsOptions {
    BarsOptions::new(observe.path(), lake.path())
}

#[test]
fn the_session_open_is_the_bar_timestamp_in_both_markets() {
    use chrono::NaiveDate;
    let day = |text: &str| NaiveDate::parse_from_str(text, "%Y-%m-%d").expect("civil date");
    assert_eq!(
        session_open_ns(MarketId::Kr, day("2026-09-18")).expect("kr open"),
        KR_2026_09_18_NS
    );
    assert_eq!(
        session_open_ns(MarketId::Us, day("2026-09-18")).expect("us open"),
        US_2026_09_18_NS,
        "09:30 ET in daylight saving time"
    );
    assert_eq!(
        session_open_ns(MarketId::Us, day("2026-11-20")).expect("us open"),
        US_2026_11_20_NS,
        "09:30 ET in standard time — the offset moves, the wall clock does not"
    );
}

#[test]
fn a_dry_run_plans_every_partition_and_writes_nothing_to_the_lake() {
    let observe = fixture();
    let lake = TempRoot::new("bars-lake-dry");
    let report = stock_migrate::bars::run(&options(&observe, &lake)).expect("run");

    assert!(report.dry_run);
    assert_eq!((report.files_ok, report.files_skipped), (2, 1));
    assert_eq!(report.rows_total, 3);
    assert_eq!(report.mismatches, 0);
    assert!(report.is_clean());

    // One D1 partition is one month, so 2026-09-17 and 2026-09-18 of the same
    // market share a generation instead of owning a directory each.
    let partitions: Vec<&str> = report
        .partitions
        .iter()
        .map(|partition| partition.partition.as_str())
        .collect();
    assert_eq!(
        partitions,
        vec![
            "market=KR/tf=D1/period=2026-09",
            "market=US/tf=D1/period=2026-09",
        ]
    );
    let kr = &report.partitions[0];
    assert_eq!((kr.period.as_str(), kr.dates, kr.rows), ("2026-09", 2, 2));
    let us = &report.partitions[1];
    assert_eq!((us.period.as_str(), us.dates, us.rows), ("2026-09", 1, 1));
    assert!(
        report
            .partitions
            .iter()
            .all(|partition| partition.status == PartitionStatus::Planned
                && partition.generation.is_none())
    );
    // The lineage names the legacy store **and** the id spelling: a generation
    // that does not say which scheme it holds is one a later reader has to
    // guess about (GPT-PROPOSAL-0003 §1).
    assert_eq!(
        report.partitions[0].source_revisions,
        vec![
            "id-scheme:raw".to_string(),
            "legacy-chart-series:bars_kr0001".to_string()
        ]
    );
    assert_eq!(report.id_scheme, "raw");
    assert_eq!(report.symbol_master, None);
    assert_eq!(report.unresolved_files, 0);
    assert!(
        list_files(lake.path()).is_empty(),
        "a dry run must leave the lake untouched, found {:?}",
        list_files(lake.path())
    );
}

#[test]
fn scale_quality_and_skip_reasons_are_reported_per_file() {
    let observe = fixture();
    let lake = TempRoot::new("bars-lake-files");
    let report = stock_migrate::bars::run(&options(&observe, &lake)).expect("run");

    let kr = &report.files[0];
    assert_eq!(kr.path, "chart_series/KR_000100_1d.json");
    assert_eq!(kr.status, FileStatus::Ok);
    assert_eq!(kr.price_scale, Some(0), "KRW prints are whole won");
    assert_eq!(kr.quality.as_deref(), Some("HEALTHY"));
    assert_eq!(kr.bars, 2);
    assert_eq!(kr.session.as_deref(), Some("KRX_REGULAR"));

    let skipped = &report.files[1];
    assert_eq!(skipped.path, "chart_series/KR_000200_1d.json");
    assert_eq!(skipped.status, FileStatus::Skipped);
    let reason = skipped
        .reason
        .as_deref()
        .expect("a skip carries its reason");
    assert!(
        reason.contains("price scale 5") && reason.contains("maximum 4"),
        "{reason}"
    );
    assert_eq!(skipped.bars, 0);

    let us = &report.files[2];
    assert_eq!(us.path, "chart_series/US_AAPL_1d.json");
    assert_eq!(us.status, FileStatus::Ok);
    assert_eq!(us.price_scale, Some(2));
    assert_eq!(
        us.quality.as_deref(),
        Some("DEGRADED"),
        "gap_count > 0 is not HEALTHY"
    );
    assert_eq!(us.gap_count, Some(3));
}

#[test]
fn an_unknown_gap_count_is_degraded_not_healthy() {
    let root = TempRoot::new("bars-gap-null");
    root.write(
        "chart_series/KR_000300_1d.json",
        &chart_series(
            "bars_kr0003",
            "KR",
            "000300",
            "kis_daily",
            KR_AS_OF,
            None,
            &[Bar {
                date: "2026-09-18",
                open: 100.0,
                high: 120.0,
                low: 90.0,
                close: 110.0,
                volume: 5.0,
            }],
        ),
    );
    let lake = TempRoot::new("bars-lake-gap");
    let report = stock_migrate::bars::run(&options(&root, &lake)).expect("run");
    assert_eq!(report.files[0].gap_count, None);
    assert_eq!(report.files[0].quality.as_deref(), Some("DEGRADED"));
}

#[test]
fn applying_commits_verifies_and_is_idempotent_on_re_run() {
    let observe = fixture();
    let lake = TempRoot::new("bars-lake-apply");
    let mut opts = options(&observe, &lake);
    opts.apply = true;

    let first = stock_migrate::bars::run(&opts).expect("first apply");
    assert!(!first.dry_run);
    assert_eq!(first.mismatches, 0, "{:#?}", first.partitions);
    assert!(
        first
            .partitions
            .iter()
            .all(|partition| partition.status == PartitionStatus::Verified
                && partition.generation == Some(1)
                && partition.bytes.is_some_and(|bytes| bytes > 0))
    );

    let files = list_files(lake.path());
    assert!(
        files.contains(&"bars/market=KR/tf=D1/period=2026-09/CURRENT".to_string()),
        "{files:?}"
    );
    assert!(
        !files.iter().any(|path| path.contains("date=")),
        "a D1 partition is a month; no date= directory may exist: {files:?}"
    );

    // Both trading dates of the month are in the one generation, and each row
    // carries its own session open rather than midnight: read it back through
    // the lake's own reader rather than trusting the report.
    let outcome = stock_lake::read_partition(
        lake.path(),
        "bars",
        "market=KR/tf=D1/period=2026-09",
        stock_lake::Verify::Sha256,
    )
    .expect("read back");
    assert_eq!(outcome.num_rows(), 2);
    let timestamps = outcome.batches[0]
        .column_by_name("ts_ns")
        .and_then(|column| {
            column
                .as_any()
                .downcast_ref::<arrow::array::Int64Array>()
                .cloned()
        })
        .expect("ts_ns column");
    assert_eq!(
        (0..timestamps.len())
            .map(|index| timestamps.value(index))
            .collect::<Vec<_>>(),
        vec![KR_2026_09_17_NS, KR_2026_09_18_NS]
    );

    // Re-running the same conversion must recognise its own work: the lake's
    // retry path verifies the committed bytes instead of writing generation 2.
    let second = stock_migrate::bars::run(&opts).expect("second apply");
    assert_eq!(second.mismatches, 0, "{:#?}", second.partitions);
    assert!(
        second
            .partitions
            .iter()
            .all(|partition| partition.generation == Some(1)),
        "the generation must not move on a re-run"
    );
    assert_eq!(
        list_files(lake.path()),
        files,
        "a re-run must not add a single file to the lake"
    );
}

/// A month is the partition, so bars either side of a month boundary are two
/// generations and the exact date survives as `ts_ns` in the row.
#[test]
fn bars_split_at_the_month_boundary_and_nowhere_else() {
    let root = TempRoot::new("bars-month-boundary");
    root.write(
        "chart_series/KR_000700_1d.json",
        &chart_series(
            "bars_kr0007",
            "KR",
            "000700",
            "kis_daily",
            // Taken after the last bar's session (2026-10-01 15:30 KST).
            "2026-10-01T06:40:00+00:00",
            Some(0),
            &[
                Bar {
                    date: "2026-09-29",
                    open: 100.0,
                    high: 110.0,
                    low: 90.0,
                    close: 105.0,
                    volume: 11.0,
                },
                Bar {
                    date: "2026-09-30",
                    open: 105.0,
                    high: 115.0,
                    low: 95.0,
                    close: 110.0,
                    volume: 12.0,
                },
                Bar {
                    date: "2026-10-01",
                    open: 110.0,
                    high: 120.0,
                    low: 100.0,
                    close: 115.0,
                    volume: 13.0,
                },
            ],
        ),
    );
    let lake = TempRoot::new("bars-lake-month");
    let mut opts = options(&root, &lake);
    opts.apply = true;
    let report = stock_migrate::bars::run(&opts).expect("run");
    assert_eq!(report.mismatches, 0, "{:#?}", report.partitions);

    let placed: Vec<(&str, &str, u64, u64)> = report
        .partitions
        .iter()
        .map(|p| (p.partition.as_str(), p.period.as_str(), p.dates, p.rows))
        .collect();
    assert_eq!(
        placed,
        vec![
            ("market=KR/tf=D1/period=2026-09", "2026-09", 2, 2),
            ("market=KR/tf=D1/period=2026-10", "2026-10", 1, 1),
        ]
    );
}

#[test]
fn a_partition_that_disagrees_with_the_lake_is_a_mismatch_not_an_overwrite() {
    let observe = fixture();
    let lake = TempRoot::new("bars-lake-conflict");
    let mut opts = options(&observe, &lake);
    opts.apply = true;
    let first = stock_migrate::bars::run(&opts).expect("first apply");
    assert_eq!(first.mismatches, 0);

    // Change one close price in the source and commit again: the lake refuses
    // the retry, and the run reports it rather than appending a generation.
    observe.write(
        "chart_series/US_AAPL_1d.json",
        &chart_series(
            "bars_us0001",
            "US",
            "AAPL",
            "kis_us_daily_history",
            US_AS_OF,
            Some(3),
            &[Bar {
                date: "2026-09-18",
                open: 165.25,
                high: 166.88,
                low: 165.12,
                close: 166.00,
                volume: 51218209.0,
            }],
        ),
    );
    let second = stock_migrate::bars::run(&opts).expect("second apply");
    assert_eq!(second.mismatches, 1);
    assert!(!second.is_clean());
    let us = second
        .partitions
        .iter()
        .find(|partition| partition.market == "US")
        .expect("us partition");
    assert_eq!(us.status, PartitionStatus::Mismatch);
    let detail = us.detail.as_deref().expect("a mismatch carries its detail");
    assert!(detail.contains("retry"), "{detail}");
    assert_eq!(us.generation, None, "nothing new was committed");
}

#[test]
fn filters_narrow_the_run_and_are_echoed_in_the_report() {
    let observe = fixture();
    let lake = TempRoot::new("bars-lake-filter");
    let mut opts = options(&observe, &lake);
    opts.market = Some(MarketId::Us);
    let report = stock_migrate::bars::run(&opts).expect("run");
    assert_eq!(report.market_filter.as_deref(), Some("US"));
    assert_eq!(report.files.len(), 1);
    assert_eq!(report.partitions.len(), 1);

    let mut opts = options(&observe, &lake);
    opts.since =
        Some(chrono::NaiveDate::parse_from_str("2026-09-18", "%Y-%m-%d").expect("civil date"));
    let report = stock_migrate::bars::run(&opts).expect("run");
    assert_eq!(report.since.as_deref(), Some("2026-09-18"));
    assert_eq!(report.rows_total, 2, "the 2026-09-17 bar is filtered out");
    assert!(
        report
            .partitions
            .iter()
            .all(|partition| partition.period == "2026-09" && partition.dates == 1),
        "{:#?}",
        report.partitions
    );

    let mut opts = options(&observe, &lake);
    opts.limit = Some(1);
    let report = stock_migrate::bars::run(&opts).expect("run");
    assert_eq!(report.files.len(), 1);
    assert_eq!(report.files[0].path, "chart_series/KR_000100_1d.json");
}

#[test]
fn a_file_whose_content_contradicts_its_name_is_skipped() {
    let root = TempRoot::new("bars-name-clash");
    root.write(
        "chart_series/KR_999999_1d.json",
        &chart_series(
            "bars_kr9",
            "KR",
            "000999",
            "kis_daily",
            KR_AS_OF,
            Some(0),
            &[Bar {
                date: "2026-09-18",
                open: 100.0,
                high: 100.0,
                low: 100.0,
                close: 100.0,
                volume: 1.0,
            }],
        ),
    );
    let lake = TempRoot::new("bars-lake-name");
    let report = stock_migrate::bars::run(&options(&root, &lake)).expect("run");
    assert_eq!(report.files[0].status, FileStatus::Skipped);
    let reason = report.files[0].reason.as_deref().expect("reason");
    assert!(reason.contains("file name disagrees"), "{reason}");
}

#[test]
fn a_document_without_as_of_is_skipped_rather_than_given_a_timestamp() {
    let root = TempRoot::new("bars-no-as-of");
    let body = chart_series(
        "bars_kr4",
        "KR",
        "000400",
        "kis_daily",
        KR_AS_OF,
        Some(0),
        &[Bar {
            date: "2026-09-18",
            open: 100.0,
            high: 100.0,
            low: 100.0,
            close: 100.0,
            volume: 1.0,
        }],
    )
    .replace(&format!("  \"as_of\": \"{KR_AS_OF}\",\n"), "");
    root.write("chart_series/KR_000400_1d.json", &body);
    let lake = TempRoot::new("bars-lake-no-as-of");
    let report = stock_migrate::bars::run(&options(&root, &lake)).expect("run");
    assert_eq!(report.files[0].status, FileStatus::Skipped);
    let reason = report.files[0].reason.as_deref().expect("reason");
    assert!(reason.contains("as_of is absent"), "{reason}");
    assert!(report.partitions.is_empty());
}

#[test]
fn an_unparsable_document_is_a_skip_with_a_reason_not_a_failed_run() {
    let root = TempRoot::new("bars-broken");
    root.write("chart_series/KR_000500_1d.json", "{ this is not json");
    root.write(
        "chart_series/KR_000600_1d.json",
        &chart_series(
            "bars_kr6",
            "KR",
            "000600",
            "kis_daily",
            KR_AS_OF,
            Some(0),
            &[Bar {
                date: "2026-09-18",
                open: 100.0,
                high: 110.0,
                low: 100.0,
                close: 105.0,
                volume: 7.0,
            }],
        ),
    );
    let lake = TempRoot::new("bars-lake-broken");
    let report = stock_migrate::bars::run(&options(&root, &lake)).expect("run");
    assert_eq!((report.files_ok, report.files_skipped), (1, 1));
    let broken = &report.files[0];
    assert_eq!(broken.status, FileStatus::Skipped);
    assert!(
        broken
            .reason
            .as_deref()
            .is_some_and(|r| r.contains("invalid JSON")),
        "{:?}",
        broken.reason
    );
    assert_eq!(report.rows_total, 1, "the healthy file is still converted");
}

#[test]
fn the_report_lands_on_disk_under_its_contract_name() {
    let observe = fixture();
    let lake = TempRoot::new("bars-lake-report");
    let out = TempRoot::new("bars-out");
    let report = stock_migrate::bars::run(&options(&observe, &lake)).expect("run");
    let written = write_report(&report, out.path()).expect("write");
    assert_eq!(
        written.file_name().and_then(|n| n.to_str()),
        Some(REPORT_FILE)
    );
    let text = std::fs::read_to_string(&written).expect("read");
    assert!(text.contains("\"schema_version\": \"bars_migration_report.v4\""));
    // v4 counts the incomplete sessions it dropped.
    assert!(text.contains("\"incomplete_sessions\": 0"), "{text}");
    // v3 states the id spelling and the resolved identity of every file.
    assert!(text.contains("\"id_scheme\": \"raw\""), "{text}");
    assert!(text.contains("\"instrument_id\": \"000100\""), "{text}");
    // v2 names the period it owns; a `"date"` key would be v1's one-day shape.
    assert!(text.contains("\"period\": \"2026-09\""), "{text}");
    assert!(text.contains("\"dates\": 2"), "{text}");
    assert!(text.ends_with("\n"));
}
