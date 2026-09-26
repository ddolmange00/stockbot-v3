//! Golden: a legacy daily bar whose snapshot precedes its own session's
//! completion is never written (`INCOMPLETE_SESSION`), and `--supersede`
//! replaces a generation written before that rule — only when the dropped rows
//! are the whole difference, previewed by a dry run, without deleting a file.
//!
//! Expected instants are literal epoch nanoseconds computed independently of
//! this code (`datetime(…, ZoneInfo("America/New_York"))`).

mod common;

use std::sync::Arc;

use arrow::array::{Int64Array, RecordBatch, StringArray, UInt8Array, UInt32Array};
use common::{Bar, TempRoot, chart_series, list_files};
use stock_domain::arrow_schema::{Timeframe, bars_schema};
use stock_domain::market::MarketId;
use stock_migrate::bars::{
    BarsOptions, FileStatus, INCOMPLETE_SESSION, KEY_COLUMNS, PartitionStatus, session_close_ns,
};

/// 2026-09-18 15:00 EDT — an hour before that date's US close.
const US_INTRADAY_AS_OF: &str = "2026-09-18T19:00:00+00:00";
const US_INTRADAY_AS_OF_NS: i64 = 1_789_758_000_000_000_000;
/// 2026-09-17 09:30 EDT.
const US_2026_09_17_NS: i64 = 1_789_651_800_000_000_000;
/// 2026-09-18 09:30 EDT.
const US_2026_09_18_NS: i64 = 1_789_738_200_000_000_000;
/// 2026-09-18 16:00 EDT.
const US_2026_09_18_CLOSE_NS: i64 = 1_789_761_600_000_000_000;
/// 2026-11-27 13:00 EST — the day after Thanksgiving closes early.
const US_2026_11_27_EARLY_CLOSE_NS: i64 = 1_795_802_400_000_000_000;
/// 2026-09-18 15:30 KST.
const KR_2026_09_18_CLOSE_NS: i64 = 1_789_713_000_000_000_000;

const PARTITION: &str = "market=US/tf=D1/period=2026-09";

fn date(text: &str) -> chrono::NaiveDate {
    chrono::NaiveDate::parse_from_str(text, "%Y-%m-%d").expect("date")
}

fn options(observe: &TempRoot, lake: &TempRoot) -> BarsOptions {
    BarsOptions::new(observe.path(), lake.path())
}

/// `US_AAPL_1d.json` snapshotted at 15:00 EDT on 2026-09-18: the 17th is
/// complete, the 18th is not.
fn us_intraday_file(root: &TempRoot) {
    root.write(
        "chart_series/US_AAPL_1d.json",
        &chart_series(
            "bars_us0001",
            "US",
            "AAPL",
            "kis_us_daily_history",
            US_INTRADAY_AS_OF,
            Some(0),
            &[
                Bar {
                    date: "2026-09-17",
                    open: 160.5,
                    high: 162.0,
                    low: 159.25,
                    close: 161.0,
                    volume: 1000.0,
                },
                Bar {
                    date: "2026-09-18",
                    open: 165.25,
                    high: 166.88,
                    low: 165.12,
                    close: 166.77,
                    volume: 2000.0,
                },
            ],
        ),
    );
}

/// One row as the pre-rule migration wrote it: `(ts_ns, open, high, low,
/// close, volume)` at scale 2, available at [`US_INTRADAY_AS_OF_NS`].
type LegacyRow = (i64, i64, i64, i64, i64, i64);

/// The intraday file's two rows, as the pre-rule migration wrote them.
const LEGACY_ROWS: [LegacyRow; 2] = [
    (US_2026_09_17_NS, 16_050, 16_200, 15_925, 16_100, 1000),
    (US_2026_09_18_NS, 16_525, 16_688, 16_512, 16_677, 2000),
];

/// Commits generation 1 of the US 2026-09 partition holding `rows`: what a
/// migration run before the incomplete-session rule left in the lake.
fn legacy_generation(lake: &TempRoot, rows: &[LegacyRow]) {
    let n = rows.len();
    let ints = |pick: fn(&LegacyRow) -> i64| -> Arc<Int64Array> {
        Arc::new(rows.iter().map(|row| Some(pick(row))).collect())
    };
    let batch = RecordBatch::try_new(
        Arc::new(bars_schema(Timeframe::D1)),
        vec![
            Arc::new(StringArray::from(vec!["AAPL"; n])),
            Arc::new(StringArray::from(vec!["US"; n])),
            ints(|row| row.0),
            ints(|row| row.1),
            ints(|row| row.2),
            ints(|row| row.3),
            ints(|row| row.4),
            Arc::new(UInt8Array::from(vec![2_u8; n])),
            ints(|row| row.5),
            Arc::new(Int64Array::from(vec![None::<i64>; n])),
            Arc::new(Int64Array::from(vec![US_INTRADAY_AS_OF_NS; n])),
            Arc::new(StringArray::from(vec!["HEALTHY"; n])),
            Arc::new(StringArray::from(vec!["kis_us_daily_history"; n])),
            Arc::new(UInt32Array::from(vec![0_u32; n])),
        ],
    )
    .expect("batch");
    let revisions = vec![
        "legacy-chart-series:bars_us0001".to_string(),
        stock_symbol::id_scheme_marker("raw"),
    ];
    stock_lake::commit::commit_partition(&stock_lake::commit::CommitRequest {
        root: lake.path(),
        dataset: "bars",
        partition: PARTITION,
        batches: std::slice::from_ref(&batch),
        schema_version: stock_lake::schema::BARS_V1,
        key_columns: &KEY_COLUMNS,
        expected_prev: 0,
        writer_id: stock_migrate::TOOL_ID,
        source_revisions: &revisions,
        heartbeat_rows: None,
    })
    .expect("legacy generation");
}

#[test]
fn the_session_close_is_the_one_a_daily_bar_completes_at() {
    assert_eq!(
        session_close_ns(MarketId::Us, date("2026-09-18")),
        Ok(US_2026_09_18_CLOSE_NS)
    );
    assert_eq!(
        session_close_ns(MarketId::Us, date("2026-11-27")),
        Ok(US_2026_11_27_EARLY_CLOSE_NS)
    );
    assert_eq!(
        session_close_ns(MarketId::Kr, date("2026-09-18")),
        Ok(KR_2026_09_18_CLOSE_NS)
    );
}

/// A snapshot taken before a date's session completed holds that date's bar
/// unfinished: it is never written and the file counts it. A US snapshot after
/// the 13:00 early close and a KR one after 15:30 keep their bars; a file with
/// nothing but unfinished bars is skipped.
#[test]
fn a_bar_whose_snapshot_precedes_its_session_close_is_never_written() {
    let root = TempRoot::new("bars-incomplete");
    us_intraday_file(&root);
    root.write(
        "chart_series/US_MSFT_1d.json",
        &chart_series(
            "bars_us0002",
            "US",
            "MSFT",
            "kis_us_daily_history",
            // 2026-11-27 13:30 EST: after that day's early close.
            "2026-11-27T18:30:00+00:00",
            Some(0),
            &[Bar {
                date: "2026-11-27",
                open: 400.0,
                high: 401.0,
                low: 399.0,
                close: 400.5,
                volume: 10.0,
            }],
        ),
    );
    root.write(
        "chart_series/US_NVDA_1d.json",
        &chart_series(
            "bars_us0003",
            "US",
            "NVDA",
            "kis_us_daily_history",
            // 2026-09-08 04:10 EDT, before that date's session even opened.
            "2026-09-08T08:10:00+00:00",
            Some(0),
            &[Bar {
                date: "2026-09-08",
                open: 120.0,
                high: 121.0,
                low: 119.0,
                close: 120.5,
                volume: 10.0,
            }],
        ),
    );
    root.write(
        "chart_series/KR_000100_1d.json",
        &chart_series(
            "bars_kr0001",
            "KR",
            "000100",
            "kis_daily",
            // 2026-09-18 15:40:53 KST.
            "2026-09-18T06:40:53.882800+00:00",
            Some(0),
            &[Bar {
                date: "2026-09-18",
                open: 78000.0,
                high: 78300.0,
                low: 75900.0,
                close: 75900.0,
                volume: 476000.0,
            }],
        ),
    );
    let lake = TempRoot::new("bars-lake-incomplete");
    let report = stock_migrate::bars::run(&options(&root, &lake)).expect("run");

    let file = |path: &str| {
        report
            .files
            .iter()
            .find(|file| file.path == path)
            .unwrap_or_else(|| panic!("{path}"))
    };
    let aapl = file("chart_series/US_AAPL_1d.json");
    assert_eq!(aapl.status, FileStatus::Ok);
    assert_eq!((aapl.bars, aapl.incomplete_sessions), (1, 1));
    assert_eq!(aapl.incomplete_dates, ["2026-09-18"]);
    assert_eq!(aapl.price_scale, Some(2), "the file's scale is every bar's");
    let msft = file("chart_series/US_MSFT_1d.json");
    assert_eq!((msft.bars, msft.incomplete_sessions), (1, 0));
    let kr = file("chart_series/KR_000100_1d.json");
    assert_eq!((kr.bars, kr.incomplete_sessions), (1, 0));
    let nvda = file("chart_series/US_NVDA_1d.json");
    assert_eq!(nvda.status, FileStatus::Skipped);
    assert!(
        nvda.reason
            .as_deref()
            .is_some_and(|reason| reason.starts_with(INCOMPLETE_SESSION)),
        "{:?}",
        nvda.reason
    );
    assert_eq!(report.incomplete_sessions, 1, "NVDA's is a skipped file");
    let september = report
        .partitions
        .iter()
        .find(|p| p.partition == PARTITION)
        .expect("september");
    assert_eq!((september.rows, september.incomplete_sessions), (1, 1));
    assert_eq!(
        september.source_revisions,
        ["id-scheme:raw", "legacy-chart-series:bars_us0001"]
    );
}

/// Replaced by the next generation only under `--supersede`, previewed by a
/// dry run, and generation 1 stays on disk.
#[test]
fn supersede_replaces_a_generation_that_differs_only_by_the_dropped_sessions() {
    let root = TempRoot::new("bars-supersede");
    us_intraday_file(&root);
    let lake = TempRoot::new("bars-lake-supersede");
    legacy_generation(&lake, &LEGACY_ROWS);

    // Without the flag the retry rule refuses, and says what would fix it; the
    // lake keeps generation 1 current (its refused retry is quarantined, the
    // lake's own bookkeeping).
    let mut opts = options(&root, &lake);
    opts.apply = true;
    let refused = stock_migrate::bars::run(&opts).expect("run");
    let partition = &refused.partitions[0];
    assert_eq!(partition.status, PartitionStatus::Mismatch);
    assert_eq!(partition.generation, None);
    let detail = partition.detail.as_deref().expect("detail");
    assert!(
        detail.contains("retry") && detail.contains("--supersede"),
        "{detail}"
    );
    let before = list_files(lake.path());
    assert!(
        !before.iter().any(|file| file.contains("gen-2")),
        "{before:?}"
    );

    // A dry run with the flag says what --apply would do and writes nothing.
    let mut opts = options(&root, &lake);
    opts.supersede = true;
    let preview = stock_migrate::bars::run(&opts).expect("dry run");
    let partition = &preview.partitions[0];
    assert_eq!(partition.status, PartitionStatus::Planned);
    assert_eq!(partition.superseded_generation, Some(1));
    assert!(preview.is_clean());
    assert_eq!(list_files(lake.path()), before);

    // Applied: generation 2 holds the plan; generation 1's files remain.
    opts.apply = true;
    let applied = stock_migrate::bars::run(&opts).expect("apply");
    let partition = &applied.partitions[0];
    assert_eq!(
        partition.status,
        PartitionStatus::Verified,
        "{partition:#?}"
    );
    assert_eq!(
        (partition.superseded_generation, partition.generation),
        (Some(1), Some(2))
    );
    let after = list_files(lake.path());
    assert!(
        before.iter().all(|file| after.contains(file)),
        "no file of generation 1 is removed: {before:?} -> {after:?}"
    );
    let outcome =
        stock_lake::read_partition(lake.path(), "bars", PARTITION, stock_lake::Verify::Sha256)
            .expect("read back");
    assert_eq!((outcome.generation, outcome.num_rows()), (2, 1));

    // Again: the committed generation is the plan, so the ordinary retry.
    let again = stock_migrate::bars::run(&opts).expect("re-run");
    let partition = &again.partitions[0];
    assert_eq!(
        (
            partition.status,
            partition.superseded_generation,
            partition.generation
        ),
        (PartitionStatus::Verified, None, Some(2))
    );
    assert_eq!(list_files(lake.path()), after);
}

/// Any difference but the dropped rows — a changed price, a row the run
/// neither plans nor drops — is refused, previewed or applied, and nothing is
/// written.
#[test]
fn supersede_refuses_any_other_difference() {
    let root = TempRoot::new("bars-supersede-refused");
    us_intraday_file(&root);
    let mut changed = LEGACY_ROWS.to_vec();
    changed[0].4 = 16_101;
    // 2026-09-16 09:30 EDT: a row the source does not hold.
    let mut extra = LEGACY_ROWS.to_vec();
    extra.insert(0, (US_2026_09_17_NS - 86_400_000_000_000, 1, 1, 1, 1, 1));
    for (tag, rows) in [("price", changed), ("extra", extra)] {
        let lake = TempRoot::new(&format!("bars-lake-supersede-{tag}"));
        legacy_generation(&lake, &rows);
        let before = list_files(lake.path());
        for apply in [false, true] {
            let mut opts = options(&root, &lake);
            opts.supersede = true;
            opts.apply = apply;
            let report = stock_migrate::bars::run(&opts).expect("run");
            let partition = &report.partitions[0];
            assert_eq!(partition.status, PartitionStatus::Mismatch, "{tag}");
            assert_eq!(partition.generation, None);
            let detail = partition.detail.as_deref().expect("detail");
            assert!(detail.starts_with("--supersede refused"), "{tag}: {detail}");
            assert_eq!(list_files(lake.path()), before, "{tag}: nothing written");
        }
    }
}
