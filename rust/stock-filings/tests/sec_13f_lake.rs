//! The SEC 13F and fails-to-deliver producers through the analysis lake to their readers
//! (`stock_analysis::sec_13f::ownership`, `stock_analysis::sec_ftd::symbol_balances`), on the former
//! Python fixtures (`tests/fixtures/sec_13f/`, `gen_fixtures.py`) — the acceptance values are the Python
//! tests' (`tests/unit/test_sec_13f.py` before the port): 250 shares before the amendments and 290
//! after, published through 2026-05-22, QoQ 170/150/20 over 75 % of the previous filers.

use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use stock_analysis::sec_13f::{Window, ownership, window_release};
use stock_analysis::sec_ftd::{Half, commit_half, half_release, symbol_balances};
use stock_filings::sec_13f::{Staged, commit_window, stage};

static SEQUENCE: AtomicU64 = AtomicU64::new(0);

/// A self-removing scratch directory.
struct Scratch(PathBuf);

impl Scratch {
    fn new(tag: &str) -> Scratch {
        let path = std::env::temp_dir()
            .join("stock-filings-tests")
            .join(format!(
                "{tag}-{}-{}",
                std::process::id(),
                SEQUENCE.fetch_add(1, Ordering::Relaxed)
            ));
        std::fs::create_dir_all(&path).expect("scratch");
        Scratch(path)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
}

fn at(iso: &str) -> i64 {
    chrono::DateTime::parse_from_rfc3339(iso)
        .expect("instant")
        .timestamp_nanos_opt()
        .expect("ns")
}

fn staged(zip: &Path, scratch: &Path) -> Staged {
    let mut archive = zip::ZipArchive::new(File::open(zip).expect("zip")).expect("archive");
    stage(&mut archive, scratch).expect("stage")
}

/// Stages and commits one data set; returns its window and release.
fn commit(lake: &Path, scratch: &Path, zip: &Path) -> (Window, String) {
    let name = zip.file_name().and_then(|n| n.to_str()).expect("name");
    let window = Window::of_file_name(name).expect("window");
    let revision = stock_analysis::sec_13f::release_revision(window, &"ab".repeat(32));
    let mut one = staged(zip, &scratch.join(window.label()));
    commit_window(
        lake,
        window,
        &revision,
        at("2026-10-15T00:00:00Z"),
        &mut one,
        false,
    )
    .expect("commit");
    (window, revision)
}

#[test]
fn the_python_fixture_stages_commits_and_reads_back() {
    let scratch = Scratch::new("sec13f-fixture");
    let lake = scratch.0.join("lake");
    let zip = fixture("sec_13f/01mar2026-31may2026_form13f.zip");
    let mut one = staged(&zip, &scratch.0.join("stage"));
    assert_eq!(one.filings.len(), 6);
    assert_eq!((one.lines, one.staged), (8, 7));
    assert_eq!(one.rejected.put_call, 1);
    assert_eq!(one.rejected.unknown_accession, 0);
    let window = Window::of_file_name("01mar2026-31may2026_form13f.zip").expect("window");
    let revision = stock_analysis::sec_13f::release_revision(window, &"cd".repeat(32));
    let write = commit_window(&lake, window, &revision, 7, &mut one, false).expect("commit");
    // AAPL's six reports and OTHER0000's one.
    assert_eq!(write.holdings, 7);
    assert!(write.filings_generation.is_some());
    assert_eq!(
        window_release(&lake, window).expect("release").as_deref(),
        Some(revision.as_str())
    );

    let after = ownership(&lake, "037833100", at("2026-05-31T23:59:59Z")).expect("read");
    let snapshot = after.snapshot.expect("snapshot");
    assert_eq!(snapshot.report_period, "2026-03-31");
    assert_eq!(snapshot.manager_count, 3);
    assert_eq!(snapshot.reported_shares, 290.0);
    assert_eq!(snapshot.reported_value_usd, Some(58_000.0));
    assert_eq!(snapshot.published_through, "2026-05-22T00:00:00+00:00");
    assert!(snapshot.withheld_periods.is_empty());
    assert_eq!(after.windows.len(), 1);

    let before = ownership(&lake, "037833100", at("2026-05-19T23:59:59Z")).expect("read");
    assert_eq!(before.snapshot.expect("snapshot").reported_shares, 250.0);

    // The same release again: every bucket already holds it, the filings write nothing new.
    let mut again = staged(&zip, &scratch.0.join("again"));
    let write = commit_window(&lake, window, &revision, 8, &mut again, false).expect("again");
    assert_eq!(write.written, 0);
    assert_eq!(write.held, write.buckets);

    assert!(ownership(&lake, "AAPL", at("2026-05-31T00:00:00Z")).is_err());
    let none = ownership(&lake, "594918104", at("2026-05-31T23:59:59Z")).expect("read");
    assert_eq!(none.snapshot, None);
}

#[test]
fn two_windows_compare_the_quarters() {
    let scratch = Scratch::new("sec13f-qoq");
    let lake = scratch.0.join("lake");
    commit(
        &lake,
        &scratch.0,
        &fixture("sec_13f/qoq/01dec2025-28feb2026_form13f.zip"),
    );
    commit(
        &lake,
        &scratch.0,
        &fixture("sec_13f/qoq/01mar2026-31may2026_form13f.zip"),
    );
    let read = ownership(&lake, "037833100", at("2026-05-31T23:59:59Z")).expect("read");
    let s = read.snapshot.expect("snapshot");
    assert_eq!(s.previous_report_period.as_deref(), Some("2025-12-31"));
    assert_eq!(s.comparison_manager_count, Some(3));
    assert_eq!(s.comparison_coverage_pct, Some(75.0));
    assert_eq!(s.comparable_current_shares, Some(170.0));
    assert_eq!(s.comparable_previous_shares, Some(150.0));
    assert_eq!(s.comparable_shares_change, Some(20.0));
    assert_eq!(read.windows.len(), 2);
    // A cutoff before the March–May window opened reads the December–February one alone.
    let early = ownership(&lake, "037833100", at("2026-02-28T12:00:00Z")).expect("read");
    let e = early.snapshot.expect("snapshot");
    assert_eq!(e.report_period, "2025-12-31");
    assert_eq!(e.previous_report_period, None);
    assert_eq!(early.windows.len(), 1);
}

#[test]
fn ftd_balances_are_read_from_the_half_available_by_the_cutoff() {
    use stock_filings::sec_ftd::parse;

    let scratch = Scratch::new("secftd");
    let lake = scratch.0.join("lake");
    let bytes = std::fs::read(fixture("sec_ftd/cnsfails202607a.zip")).expect("zip");
    let parsed = parse(&bytes).expect("parse");
    assert_eq!((parsed.members, parsed.lines, parsed.skipped), (1, 5, 1));
    let half = Half::of_file_name("cnsfails202607a.zip").expect("half");
    let revision = stock_analysis::sec_ftd::release_revision(half, &"ef".repeat(32));
    let available = at("2026-07-20T00:00:00Z");
    commit_half(
        &lake,
        half,
        &revision,
        available,
        available + 5,
        parsed.rows,
    )
    .expect("commit");
    assert_eq!(
        half_release(&lake, half).expect("release"),
        Some((revision, available))
    );

    let read = symbol_balances(&lake, " aapl ", at("2026-08-13T00:00:00Z"), 365, 24)
        .expect("read")
        .expect("visible");
    assert_eq!(read.halves, 1);
    assert_eq!(read.as_of_ns, available);
    let link = read.cusip.expect("link");
    assert_eq!(link.cusip, "037833100");
    assert_eq!(link.settlement_date, "2026-07-02");
    assert_eq!(link.earlier_cusips, vec!["037999999".to_string()]);
    assert_eq!(read.rows.len(), 3);
    assert_eq!(read.rows[0].settlement_date, "2026-07-02");
    assert_eq!(read.rows[0].quantity, 900);

    // Before the file was published nothing is visible; within it, only the settlements before the
    // cutoff's day.
    assert_eq!(
        symbol_balances(&lake, "AAPL", available - 1, 365, 24).expect("read"),
        None
    );
    let mid = symbol_balances(&lake, "AAPL", at("2026-07-20T12:00:00Z"), 365, 24)
        .expect("read")
        .expect("visible");
    assert_eq!(mid.rows.len(), 3);
}
