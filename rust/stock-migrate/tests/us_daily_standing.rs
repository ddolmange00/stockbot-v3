//! `symbols us-daily --standing` (DAT-30 ④) on a scratch lake and archive:
//! resume after the last day taken in, gates, one generation per day, a held
//! day writes nothing, a dry run writes nothing to the ledger, a day whose
//! directory copy was replaced is skipped and named, a held day never is.

mod common;

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use arrow::array::{ArrayRef, StringArray};
use arrow::datatypes::{DataType, Field, Schema};
use arrow::record_batch::RecordBatch;
use chrono::NaiveDate;
use common::TempRoot;
use sha2::{Digest, Sha256};
use stock_domain::market::MarketId;
use stock_migrate::retention::{ApprovalToken, StandingApproval};
use stock_migrate::us_daily::{
    Basis, Caps, DIRECTORY_COPY_HELD, DIRECTORY_COPY_REPLACED, HOLD_MARKER, Options,
    SKIPPED_UNJUDGEABLE, SkippedDay, StandingOptions, run, run_standing,
};
use stock_symbol::arrow_io::{self, CommitLedger};
use stock_symbol::event::{Alias, EventKind, ListingEvent, NewListingEvent};
use stock_symbol::id::CanonicalId;
use stock_symbol::venue::Venue;

fn d(s: &str) -> NaiveDate {
    NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap()
}

fn ns(s: &str) -> i64 {
    d(s).and_hms_opt(16, 0, 0)
        .unwrap()
        .and_utc()
        .timestamp_nanos_opt()
        .unwrap()
}

fn gz(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut enc = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    enc.write_all(text.as_bytes()).unwrap();
    std::fs::write(path, enc.finish().unwrap()).unwrap();
}

const FILLERS: usize = 40;

/// A day's directory files: `(name, text, symbol lines)` — `directory` + 40 fillers on Nasdaq.
fn directory_files(directory: &[&str]) -> Vec<(&'static str, String, usize)> {
    let mut lines = vec!["Symbol|Security Name|Market Category".to_string()];
    lines.extend(directory.iter().map(|s| format!("{s}|{s} Inc|Q")));
    lines.extend((0..FILLERS).map(|i| format!("F{i:02}|Filler {i}|Q")));
    lines.push("File Creation Time: 1007202608:00|||".to_string());
    vec![
        (
            "nasdaqlisted.txt",
            lines.join("\n") + "\n",
            directory.len() + FILLERS,
        ),
        (
            "otherlisted.txt",
            "ACT Symbol|Security Name|Exchange\nFIX.A|Fixture A|N\nFile Creation Time: 1007202608:00|||\n"
                .to_string(),
            1,
        ),
    ]
}

fn sha(text: &str) -> String {
    hex::encode(Sha256::digest(text.as_bytes()))
}

/// One archived day as written before 2026-10-18: the directory files in the day folder.
fn archive_day(
    archive: &Path,
    date: &str,
    roster: &[(&str, &str)],
    directory: &[&str],
    ciks: &[(&str, u64)],
) {
    write_day(archive, date, roster, directory, ciks, Layout::Folder);
}

/// One archived day as `archive_us_identity` writes it now: the directory files only as the one
/// kept copy `<archive>/nasdaqtrader/` (replacing the previous day's), the day manifest keeping
/// their sha256 and symbol count (`LATEST_ONLY`).
fn archive_day_kept(
    archive: &Path,
    date: &str,
    roster: &[(&str, &str)],
    directory: &[&str],
    ciks: &[(&str, u64)],
) {
    write_day(archive, date, roster, directory, ciks, Layout::Kept);
}

/// One archived day while a held day's copy is protected (`archive_us_identity` with the hold
/// marker): the directory files are not kept anywhere, the day manifest says `kept: "HELD"`.
fn archive_day_held(
    archive: &Path,
    date: &str,
    roster: &[(&str, &str)],
    directory: &[&str],
    ciks: &[(&str, u64)],
    held: &str,
) {
    write_day(archive, date, roster, directory, ciks, Layout::Held(held));
}

/// Where a day's directory files go.
#[derive(Clone, Copy)]
enum Layout<'a> {
    /// In the day folder (archives written before 2026-10-18).
    Folder,
    /// The one kept copy, replacing the previous day's.
    Kept,
    /// Nowhere: the copy of the held day (this date) is protected.
    Held(&'a str),
}

/// One archived day: roster `(symbol, NASDAQ|NYSE)`, directory symbols (+ 40 fillers), SEC tickers.
fn write_day(
    archive: &Path,
    date: &str,
    roster: &[(&str, &str)],
    directory: &[&str],
    ciks: &[(&str, u64)],
    layout: Layout<'_>,
) {
    let folder = archive.join(format!("date={date}"));
    let files = directory_files(directory);
    let mut sources = vec![format!(
        r#"{{"name": "x", "received_at_ns": {}}}"#,
        ns(date)
    )];
    if matches!(layout, Layout::Kept) {
        let latest = archive.join("nasdaqtrader");
        if latest.exists() {
            std::fs::remove_dir_all(&latest).unwrap();
        }
        let mut entries = Vec::new();
        for (name, text, symbols) in &files {
            gz(&latest.join(format!("{name}.gz")), text);
            let entry = format!(
                r#""name": "{name}", "received_at_ns": {}, "bytes": {}, "sha256": "{}", "symbols": {symbols}"#,
                ns(date),
                text.len(),
                sha(text)
            );
            entries.push(format!("{{{entry}}}"));
            sources.push(format!(r#"{{{entry}, "kept": "LATEST_ONLY"}}"#));
        }
        std::fs::write(
            latest.join("manifest.json"),
            format!(
                r#"{{"schema": "nasdaqtrader_latest.v1", "date_et": "{date}", "files": [{}]}}"#,
                entries.join(", ")
            ),
        )
        .unwrap();
    } else if let Layout::Held(held) = layout {
        // Not kept: the archive protected the held day's copy; only the metadata stays.
        for (name, text, symbols) in &files {
            sources.push(format!(
                r#"{{"name": "{name}", "received_at_ns": {}, "bytes": {}, "sha256": "{}", "symbols": {symbols}, "kept": "HELD", "held_day": "{held}", "held_gates": "gate 5 runner universe: fixture"}}"#,
                ns(date),
                text.len(),
                sha(text)
            ));
        }
    } else {
        for (name, text, _) in &files {
            gz(&folder.join(format!("{name}.gz")), text);
        }
    }
    let symbols: Vec<String> = roster
        .iter()
        .map(|(s, x)| format!(r#"{{"symbol": "{s}", "name": "{s} Inc", "name_ko": "", "name_en": "{s}", "exchange": "{x}"}}"#))
        .collect();
    gz(
        &folder.join("us_universe_master.json.gz"),
        &format!(
            r#"{{"schema_version": "us_universe_master.v1", "source": "nasdaqtrader_symbol_directory", "source_date": "{}", "filter_revision": "fixture", "fetched_at_utc": "{date}T12:30:00+00:00", "counts": {{}}, "korean_names": {{}}, "symbols": [{}]}}"#,
            date.replace('-', ""),
            symbols.join(", ")
        ),
    );
    let tickers: Vec<String> = ciks
        .iter()
        .enumerate()
        .map(|(i, (t, c))| format!(r#""{i}": {{"cik_str": {c}, "ticker": "{t}", "title": "{t}"}}"#))
        .collect();
    gz(
        &folder.join("company_tickers.json.gz"),
        &format!("{{{}}}", tickers.join(", ")),
    );
    std::fs::write(
        folder.join("manifest.json"),
        format!(
            r#"{{"schema": "us_identity_archive.v{}", "date_et": "{date}", "sources": [{}], "missing": []}}"#,
            if matches!(layout, Layout::Folder) { 1 } else { 2 },
            sources.join(", ")
        ),
    )
    .unwrap();
}

/// Massive's delisted list for one day: `(ticker, delisted_utc)`.
fn inactive(lists: &Path, date: &str, rows: &[(&str, &str)]) {
    let path = lists.join(format!("date={date}")).join("inactive.parquet");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let schema = Arc::new(Schema::new(vec![
        Field::new("ticker", DataType::Utf8, true),
        Field::new("delisted_utc", DataType::Utf8, true),
    ]));
    let batch = RecordBatch::try_new(
        schema.clone(),
        vec![
            Arc::new(StringArray::from(
                rows.iter().map(|r| r.0).collect::<Vec<_>>(),
            )) as ArrayRef,
            Arc::new(StringArray::from(
                rows.iter().map(|r| r.1).collect::<Vec<_>>(),
            )) as ArrayRef,
        ],
    )
    .unwrap();
    let file = std::fs::File::create(&path).unwrap();
    let mut writer = parquet::arrow::ArrowWriter::try_new(file, schema, None).unwrap();
    writer.write(&batch).unwrap();
    writer.close().unwrap();
}

struct Fixture {
    _base: TempRoot,
    lake: PathBuf,
    options: StandingOptions,
}

/// Ledger gen-1: AAPL (NAS) 1, IBM (NYS) 2, OLDCO (NAS) 3 — taken in through archive day 10-06.
/// Archive 10-06: all three listed. Runner universe: AAPL, IBM.
fn fixture(tag: &str) -> Fixture {
    let base = TempRoot::new(tag);
    let lake = base.path().join("data").join("lake").join("canonical");
    std::fs::create_dir_all(&lake).unwrap();
    let at = ns("2026-10-02");
    let events: Vec<ListingEvent> = [
        ("AAPL", Venue::Nas, 1),
        ("IBM", Venue::Nys, 2),
        ("OLDCO", Venue::Nas, 3),
    ]
    .iter()
    .map(|(t, v, n)| {
        ListingEvent::new(NewListingEvent {
            event_id: format!("bootstrap:{t}"),
            revision: 0,
            kind: EventKind::Listed,
            instrument: CanonicalId::parse(format!("US-{n:09}")).unwrap(),
            provider_id: "kis".into(),
            alias: Alias::Venue {
                venue: *v,
                provider_symbol: (*t).into(),
            },
            valid_from_ns: at,
            valid_to_ns: None,
            source_id: "universe-bootstrap".into(),
            source_revision: "fixture".into(),
            occurred_at_ns: at,
            available_at_ns: at,
            ingested_at_ns: at,
            supersedes: None,
        })
        .unwrap()
    })
    .collect();
    arrow_io::commit(&CommitLedger {
        root: &lake,
        market: MarketId::Us,
        period: "2026",
        events: &events,
        writer_id: "fixture",
        source_revisions: &["us_identity_archive@2026-10-06".to_string()],
        expected_prev: 0,
    })
    .unwrap();
    let archive = base.path().join("archive");
    archive_day(
        &archive,
        "2026-10-06",
        &[("AAPL", "NASDAQ"), ("IBM", "NYSE"), ("OLDCO", "NASDAQ")],
        &["AAPL", "IBM", "OLDCO"],
        &[("AAPL", 320193), ("IBM", 51143), ("OLDCO", 999)],
    );
    let universe = base.path().join("universe");
    std::fs::create_dir_all(&universe).unwrap();
    std::fs::write(
        universe.join("US_LIQUIDITY_FLOOR@2026-10-01.json"),
        r#"{"members": [{"symbol": "AAPL"}, {"symbol": "IBM"}]}"#,
    )
    .unwrap();
    let options = StandingOptions {
        archive,
        lists_dir: Some(base.path().join("lists")),
        analysis_lake: None,
        kis_dictionary: None,
        lake_root: lake.clone(),
        daily_dir: base.path().join("daily"),
        universe_dir: universe,
    };
    Fixture {
        _base: base,
        lake,
        options,
    }
}

/// 10-07: OLDCO gone (Massive delisted 10-07), NEWCO listed.
fn ordinary_day(f: &Fixture) {
    archive_day(
        &f.options.archive,
        "2026-10-07",
        &[("AAPL", "NASDAQ"), ("IBM", "NYSE"), ("NEWCO", "NASDAQ")],
        &["AAPL", "IBM", "NEWCO"],
        &[("AAPL", 320193), ("IBM", 51143), ("NEWCO", 777)],
    );
    inactive(
        f.options.lists_dir.as_ref().unwrap(),
        "2026-10-07",
        &[("OLDCO", "2026-10-07T00:00:00Z")],
    );
}

fn standing(max_events: u64, max_closes: u64) -> StandingApproval {
    StandingApproval {
        date: d("2026-10-08"),
        scope: "symbols-us-daily".into(),
        expires: d("2027-01-08"),
        max_events,
        max_closes,
        line: "fixture standing approval".into(),
    }
}

fn generation(lake: &Path) -> u64 {
    arrow_io::current_generation(lake, MarketId::Us, "2026")
        .unwrap()
        .unwrap_or(0)
}

const CAPS: Caps = Caps {
    max_events: 50,
    max_closes: 20,
};

#[test]
fn a_dry_run_judges_the_next_day_and_writes_only_its_report() {
    let f = fixture("standing-dry");
    ordinary_day(&f);
    let reports = run_standing(&f.options, None, CAPS).unwrap();
    assert_eq!(reports.len(), 1);
    let r = &reports[0];
    assert_eq!((r.date.as_str(), r.result), ("2026-10-07", "DRY_RUN"));
    assert!(r.gates.iter().all(|g| g.ok), "{:?}", r.gates);
    let kinds: Vec<(&str, &str, Basis)> = r
        .items
        .iter()
        .map(|i| (i.kind, i.ticker.as_str(), i.basis))
        .collect();
    assert!(
        kinds.contains(&("DELISTED", "OLDCO", Basis::Massive)),
        "{kinds:?}"
    );
    assert!(
        kinds.contains(&("LISTED", "NEWCO", Basis::Roster)),
        "{kinds:?}"
    );
    assert_eq!(
        generation(&f.lake),
        1,
        "a dry run writes nothing to the ledger"
    );
    assert!(f.options.daily_dir.join("2026-10-07.json").is_file());
    // Still pending: a DRY_RUN report does not move the cursor.
    assert_eq!(
        run_standing(&f.options, None, CAPS).unwrap()[0].date,
        "2026-10-07"
    );
}

#[test]
fn under_the_standing_approval_a_passing_day_is_committed_and_the_run_catches_up() {
    let f = fixture("standing-apply");
    ordinary_day(&f);
    let approval = standing(50, 20);
    let reports = run_standing(&f.options, Some(&approval), CAPS).unwrap();
    assert_eq!(reports.len(), 1);
    assert_eq!(
        (reports[0].result, reports[0].generation),
        ("APPLIED", Some(2))
    );
    assert!(reports[0].gates.iter().any(|g| g.id == 6 && g.ok));
    assert_eq!(generation(&f.lake), 2);
    assert!(
        run_standing(&f.options, Some(&approval), CAPS)
            .unwrap()
            .is_empty(),
        "caught up"
    );
}

#[test]
fn over_a_cap_the_day_is_held_and_nothing_is_written() {
    let f = fixture("standing-cap");
    ordinary_day(&f);
    let reports = run_standing(&f.options, Some(&standing(50, 0)), CAPS).unwrap();
    assert_eq!(reports[0].result, "GATE_HOLD");
    assert!(
        reports[0].gates.iter().any(|g| g.id == 3 && !g.ok),
        "{:?}",
        reports[0].gates
    );
    assert_eq!(generation(&f.lake), 1);
}

#[test]
fn a_universe_name_closed_without_a_filing_or_massive_date_is_held() {
    // IBM leaves; its CIK now names IBMX — a rename by CIK pairing, no Massive date.
    let f = fixture("standing-universe");
    archive_day(
        &f.options.archive,
        "2026-10-07",
        &[("AAPL", "NASDAQ"), ("IBMX", "NYSE"), ("OLDCO", "NASDAQ")],
        &["AAPL", "IBMX", "OLDCO"],
        &[("AAPL", 320193), ("IBMX", 51143), ("OLDCO", 999)],
    );
    let reports = run_standing(&f.options, Some(&standing(50, 20)), CAPS).unwrap();
    let r = &reports[0];
    assert!(
        r.items
            .iter()
            .any(|i| i.kind == "RENAMED" && i.basis == Basis::CikPair),
        "{:?}",
        r.items
    );
    assert_eq!(r.result, "GATE_HOLD");
    let g5 = r.gates.iter().find(|g| g.id == 5).unwrap();
    assert!(!g5.ok && g5.detail.contains("IBM"), "{g5:?}");
    assert_eq!(generation(&f.lake), 1);
}

#[test]
fn a_day_without_the_previous_directory_is_held_at_gate_4() {
    let f = fixture("standing-complete");
    ordinary_day(&f);
    std::fs::remove_file(
        f.options
            .archive
            .join("date=2026-10-06")
            .join("nasdaqlisted.txt.gz"),
    )
    .unwrap();
    let r = &run_standing(&f.options, Some(&standing(50, 20)), CAPS).unwrap()[0];
    assert_eq!(r.result, "GATE_HOLD");
    assert!(r.gates.iter().any(|g| g.id == 4 && !g.ok), "{:?}", r.gates);
}

#[test]
fn without_a_day_taken_in_the_standing_run_refuses() {
    let f = fixture("standing-cursor");
    // A lake whose lineage names no archive day, and no daily report.
    std::fs::remove_dir_all(f.lake.join("symbol_master")).unwrap();
    let at = ns("2026-10-02");
    let event = ListingEvent::new(NewListingEvent {
        event_id: "bootstrap:AAPL".into(),
        revision: 0,
        kind: EventKind::Listed,
        instrument: CanonicalId::parse("US-000000001".to_string()).unwrap(),
        provider_id: "kis".into(),
        alias: Alias::Venue {
            venue: Venue::Nas,
            provider_symbol: "AAPL".into(),
        },
        valid_from_ns: at,
        valid_to_ns: None,
        source_id: "universe-bootstrap".into(),
        source_revision: "fixture".into(),
        occurred_at_ns: at,
        available_at_ns: at,
        ingested_at_ns: at,
        supersedes: None,
    })
    .unwrap();
    arrow_io::commit(&CommitLedger {
        root: &f.lake,
        market: MarketId::Us,
        period: "2026",
        events: &[event],
        writer_id: "fixture",
        source_revisions: &["bootstrap".to_string()],
        expected_prev: 0,
    })
    .unwrap();
    ordinary_day(&f);
    let err = run_standing(&f.options, None, CAPS).unwrap_err();
    assert!(err.to_string().contains("one-shot"), "{err}");
}

/// 10-07 as written now: OLDCO gone (Massive delisted 10-07), NEWCO listed; the directory only in
/// the kept copy.
fn ordinary_day_kept(f: &Fixture) {
    archive_day_kept(
        &f.options.archive,
        "2026-10-07",
        &[("AAPL", "NASDAQ"), ("IBM", "NYSE"), ("NEWCO", "NASDAQ")],
        &["AAPL", "IBM", "NEWCO"],
        &[("AAPL", 320193), ("IBM", 51143), ("NEWCO", 777)],
    );
    inactive(
        f.options.lists_dir.as_ref().unwrap(),
        "2026-10-07",
        &[("OLDCO", "2026-10-07T00:00:00Z")],
    );
}

#[test]
fn a_day_is_judged_from_the_kept_copy_of_its_date() {
    let f = fixture("standing-kept");
    ordinary_day_kept(&f);
    let day = f.options.archive.join("date=2026-10-07");
    assert!(!day.join("nasdaqlisted.txt.gz").exists());
    let r = &run_standing(&f.options, None, CAPS).unwrap()[0];
    assert_eq!((r.date.as_str(), r.result), ("2026-10-07", "DRY_RUN"));
    assert!(r.gates.iter().all(|g| g.ok), "{:?}", r.gates);
    // Gate ④ against the old-layout 10-06 folder's files: 3 + 40 + 1 symbol lines on both days.
    let g4 = r.gates.iter().find(|g| g.id == 4).unwrap();
    assert!(g4.detail.starts_with("directory 44 vs 44"), "{g4:?}");
    let kinds: Vec<(&str, &str, Basis)> = r
        .items
        .iter()
        .map(|i| (i.kind, i.ticker.as_str(), i.basis))
        .collect();
    assert!(
        kinds.contains(&("DELISTED", "OLDCO", Basis::Massive)),
        "{kinds:?}"
    );
    assert!(
        kinds.contains(&("LISTED", "NEWCO", Basis::Roster)),
        "{kinds:?}"
    );
    // A kept copy whose bytes are not the ones the day recorded is refused, not read.
    gz(
        &f.options
            .archive
            .join("nasdaqtrader")
            .join("otherlisted.txt.gz"),
        "ACT Symbol|Security Name|Exchange\nFile Creation Time: 1007202608:00|||\n",
    );
    let err = run_standing(&f.options, None, CAPS).unwrap_err();
    assert!(err.to_string().contains("sha256"), "{err}");
}

#[test]
fn a_day_whose_kept_copy_was_replaced_is_skipped_and_named_until_a_later_day_is_judged() {
    let f = fixture("standing-kept-moved");
    ordinary_day_kept(&f);
    // The next day's archive replaced the copy before 10-07 was judged.
    let roster = [("AAPL", "NASDAQ"), ("IBM", "NYSE"), ("NEWCO", "NASDAQ")];
    let directory = ["AAPL", "IBM", "NEWCO"];
    let ciks = [("AAPL", 320193), ("IBM", 51143), ("NEWCO", 777)];
    archive_day_kept(&f.options.archive, "2026-10-08", &roster, &directory, &ciks);
    let approval = standing(50, 20);
    let reports = run_standing(&f.options, Some(&approval), CAPS).unwrap();
    assert_eq!(reports.len(), 2, "10-07 skipped, the run went on to 10-08");
    let skipped = &reports[0];
    assert_eq!(
        (skipped.date.as_str(), skipped.result, skipped.cause),
        (
            "2026-10-07",
            SKIPPED_UNJUDGEABLE,
            Some(DIRECTORY_COPY_REPLACED)
        )
    );
    let detail = skipped.cause_detail.clone().unwrap();
    assert!(
        detail.contains("kept nasdaqtrader copy is of 2026-10-08"),
        "{detail}"
    );
    assert!(f.options.daily_dir.join("2026-10-07.json").is_file());
    // 10-08 is judged against the last judged day (10-06), never the skipped one.
    let next = &reports[1];
    assert_eq!(
        (next.date.as_str(), next.result),
        ("2026-10-08", "APPLIED"),
        "{:?}",
        next.gates
    );
    assert_eq!(
        next.skipped_days,
        vec![SkippedDay {
            date: "2026-10-07".into(),
            cause: DIRECTORY_COPY_REPLACED.into(),
            detail,
        }]
    );
    let g4 = next.gates.iter().find(|g| g.id == 4).unwrap();
    assert!(
        g4.ok && g4.detail.starts_with("directory 44 vs 44"),
        "{g4:?}"
    );
    // OLDCO left on 10-07 (unjudged) and is absent on 10-08: one judged day of absence, pending.
    assert_eq!(next.pending_absence, vec!["OLDCO US-000000003".to_string()]);
    assert!(
        next.items
            .iter()
            .any(|i| i.kind == "LISTED" && i.ticker == "NEWCO"),
        "{:?}",
        next.items
    );
    assert_eq!(generation(&f.lake), 2);
    assert!(
        run_standing(&f.options, Some(&approval), CAPS)
            .unwrap()
            .is_empty(),
        "the cursor moved past the skipped day"
    );
    // 10-09: the second judged day of absence closes OLDCO, dated at the first judged one; the
    // skipped day is no longer named once a later day was judged.
    archive_day_kept(&f.options.archive, "2026-10-09", &roster, &directory, &ciks);
    let third = &run_standing(&f.options, Some(&approval), CAPS).unwrap()[0];
    assert_eq!(
        (third.date.as_str(), third.result),
        ("2026-10-09", "APPLIED"),
        "{:?}",
        third.gates
    );
    assert!(third.skipped_days.is_empty());
    let closed = third
        .items
        .iter()
        .find(|i| i.ticker == "OLDCO")
        .expect("OLDCO closed");
    assert_eq!(
        (
            closed.basis,
            closed.evidence.as_str(),
            closed.effective.as_str()
        ),
        (
            Basis::Absent2d,
            "absent:2026-10-08+2026-10-09",
            "2026-10-08"
        )
    );
    // A one-shot for the skipped day is refused: it has no directory.
    let one = Options {
        archive: f.options.archive.clone(),
        day: Some(d("2026-10-07")),
        inactive: None,
        evidence: None,
        analysis_lake: None,
        kis_dictionary: None,
        lake_root: f.lake.clone(),
        apply: false,
        daily_dir: None,
    };
    let err = run(&one, None).unwrap_err();
    assert!(
        err.to_string()
            .contains("holds no nasdaqlisted/otherlisted"),
        "{err}"
    );
}

#[test]
fn a_day_held_at_a_gate_stays_held_when_its_copy_moves_on() {
    // 10-07 (kept copy): IBM leaves, its CIK now names IBMX — held at gate ⑤.
    let f = fixture("standing-kept-held");
    let roster = [("AAPL", "NASDAQ"), ("IBMX", "NYSE"), ("OLDCO", "NASDAQ")];
    let directory = ["AAPL", "IBMX", "OLDCO"];
    let ciks = [("AAPL", 320193), ("IBMX", 51143), ("OLDCO", 999)];
    archive_day_kept(&f.options.archive, "2026-10-07", &roster, &directory, &ciks);
    let approval = standing(50, 20);
    let first = &run_standing(&f.options, Some(&approval), CAPS).unwrap()[0];
    assert_eq!(first.result, "GATE_HOLD");
    let g5 = first.gates.iter().find(|g| g.id == 5).unwrap();
    assert!(
        !g5.ok && g5.detail.contains("IBM") && g5.detail.contains("Form 25"),
        "{g5:?}"
    );
    // 10-08 replaces the copy: 10-07 can no longer be judged, and is still not skipped.
    archive_day_kept(&f.options.archive, "2026-10-08", &roster, &directory, &ciks);
    let reports = run_standing(&f.options, Some(&approval), CAPS).unwrap();
    assert_eq!(reports.len(), 1, "the run stops at the held day");
    let r = &reports[0];
    assert_eq!((r.date.as_str(), r.result), ("2026-10-07", "GATE_HOLD"));
    assert!(
        r.gates[0].id == 4
            && !r.gates[0].ok
            && r.gates[0].detail.contains("held at a gate before")
            && r.gates[0].detail.contains("gate 5"),
        "{:?}",
        r.gates
    );
    // The earlier hold's report stays the record of why the day is held.
    let kept: serde_json::Value = serde_json::from_slice(
        &std::fs::read(f.options.daily_dir.join("2026-10-07.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(kept["result"], "GATE_HOLD");
    assert!(
        kept["gates"]
            .as_array()
            .unwrap()
            .iter()
            .any(|g| g["id"] == 5 && g["ok"] == false),
        "{kept}"
    );
    assert_eq!(generation(&f.lake), 1);
}

#[test]
fn an_absence_closes_on_the_second_day_from_the_previous_days_report() {
    // OLDCO leaves roster and directory on 10-07 with no Massive date and no CIK pairing.
    let f = fixture("standing-kept-absent");
    let roster = [("AAPL", "NASDAQ"), ("IBM", "NYSE"), ("NEWCO", "NASDAQ")];
    let directory = ["AAPL", "IBM", "NEWCO"];
    let ciks = [("AAPL", 320193), ("IBM", 51143), ("NEWCO", 777)];
    archive_day_kept(&f.options.archive, "2026-10-07", &roster, &directory, &ciks);
    let approval = standing(50, 20);
    let first = &run_standing(&f.options, Some(&approval), CAPS).unwrap()[0];
    assert_eq!(first.result, "APPLIED", "{:?}", first.gates);
    assert_eq!(
        first.pending_absence,
        vec!["OLDCO US-000000003".to_string()]
    );
    assert!(
        first.items.iter().all(|i| i.ticker != "OLDCO"),
        "not closed"
    );
    // 10-08: still absent; the 10-07 folder no longer has a directory, its report does.
    archive_day_kept(&f.options.archive, "2026-10-08", &roster, &directory, &ciks);
    // Without the previous report there is no evidence: still pending (the safe direction).
    let report_0807 = f.options.daily_dir.join("2026-10-07.json");
    let aside = f.options.daily_dir.join("aside.json.off");
    std::fs::rename(&report_0807, &aside).unwrap();
    let blind = &run_standing(&f.options, None, CAPS).unwrap()[0];
    assert_eq!(
        (blind.date.as_str(), blind.result),
        ("2026-10-08", "DRY_RUN")
    );
    assert_eq!(
        blind.pending_absence,
        vec!["OLDCO US-000000003".to_string()]
    );
    std::fs::rename(&aside, &report_0807).unwrap();
    let second = &run_standing(&f.options, Some(&approval), CAPS).unwrap()[0];
    assert_eq!(second.result, "APPLIED", "{:?}", second.gates);
    assert!(second.pending_absence.is_empty());
    let closed = second
        .items
        .iter()
        .find(|i| i.ticker == "OLDCO")
        .expect("OLDCO closed");
    assert_eq!(
        (
            closed.kind,
            closed.basis,
            closed.evidence.as_str(),
            closed.effective.as_str()
        ),
        (
            "DELISTED",
            Basis::Absent2d,
            "absent:2026-10-07+2026-10-08",
            "2026-10-07"
        )
    );
    // Gate ④'s previous count came from the 10-07 manifest (its files went with the kept copy).
    let g4 = second.gates.iter().find(|g| g.id == 4).unwrap();
    assert!(
        g4.ok && g4.detail.starts_with("directory 44 vs 44"),
        "{g4:?}"
    );
    assert_eq!(generation(&f.lake), 3);
}

/// The hold marker the standing run writes beside the kept copy.
fn hold_marker(f: &Fixture) -> Option<serde_json::Value> {
    std::fs::read(f.options.archive.join(HOLD_MARKER))
        .ok()
        .map(|b| serde_json::from_slice(&b).unwrap())
}

#[test]
fn a_held_days_copy_is_protected_and_the_days_behind_it_are_skipped_until_it_is_resolved() {
    // 10-07 (kept copy): IBM leaves, its CIK now names IBMX — held at gate ⑤.
    let f = fixture("standing-held-protected");
    let roster = [("AAPL", "NASDAQ"), ("IBMX", "NYSE"), ("OLDCO", "NASDAQ")];
    let directory = ["AAPL", "IBMX", "OLDCO"];
    let ciks = [("AAPL", 320193), ("IBMX", 51143), ("OLDCO", 999)];
    archive_day_kept(&f.options.archive, "2026-10-07", &roster, &directory, &ciks);
    let approval = standing(50, 20);
    let first = run_standing(&f.options, Some(&approval), CAPS).unwrap();
    assert_eq!(
        (first.len(), first[0].result),
        (1, "GATE_HOLD"),
        "{first:?}"
    );
    let marker = hold_marker(&f).expect("the hold marker is written with the hold");
    assert_eq!(
        (marker["schema"].as_str(), marker["date_et"].as_str()),
        (Some("nasdaqtrader_hold.v1"), Some("2026-10-07"))
    );
    assert!(marker["failed_gates"].as_str().unwrap().contains("gate 5"));
    assert!(
        marker["resolve"]
            .as_str()
            .unwrap()
            .contains("--day 2026-10-07"),
        "{marker}"
    );
    // 10-08: the archive kept 10-07's copy and did not keep 10-08's directory.
    archive_day_held(
        &f.options.archive,
        "2026-10-08",
        &roster,
        &directory,
        &ciks,
        "2026-10-07",
    );
    let second = run_standing(&f.options, Some(&approval), CAPS).unwrap();
    assert_eq!(second.len(), 2, "{second:?}");
    let held = &second[0];
    assert_eq!(
        (held.date.as_str(), held.result),
        ("2026-10-07", "GATE_HOLD")
    );
    assert!(
        held.gates.iter().any(|g| g.id == 5 && !g.ok),
        "judged again from its intact copy: {:?}",
        held.gates
    );
    let behind = &second[1];
    assert_eq!(
        (behind.date.as_str(), behind.result, behind.cause),
        ("2026-10-08", SKIPPED_UNJUDGEABLE, Some(DIRECTORY_COPY_HELD))
    );
    let why = behind.cause_detail.clone().unwrap();
    assert!(
        why.contains("2026-10-07 was held at a gate") && why.contains("gate 5"),
        "{why}"
    );
    assert_eq!(generation(&f.lake), 1);
    // The skip does not move the cursor: the held day is still the next one judged.
    assert_eq!(
        run_standing(&f.options, Some(&approval), CAPS).unwrap()[0].date,
        "2026-10-07"
    );
    // Resolved by the one-shot: committed, the marker goes, the archive may replace the copy again.
    let one = Options {
        archive: f.options.archive.clone(),
        day: Some(d("2026-10-07")),
        inactive: None,
        evidence: None,
        analysis_lake: None,
        kis_dictionary: None,
        lake_root: f.lake.clone(),
        apply: true,
        daily_dir: Some(f.options.daily_dir.clone()),
    };
    let token = ApprovalToken {
        date: d("2026-10-08"),
        line: "APPROVED-BY-OWNER 2026-10-08".into(),
    };
    assert_eq!(run(&one, Some(&token)).unwrap().result, "APPLIED");
    assert!(hold_marker(&f).is_none(), "released by the one-shot");
    assert_eq!(generation(&f.lake), 2);
    // The next standing run passes over 10-08 as reported; 10-09 (copy replaced again) is judged
    // against 10-07 and names the skipped day.
    assert!(
        run_standing(&f.options, Some(&approval), CAPS)
            .unwrap()
            .is_empty()
    );
    archive_day_kept(&f.options.archive, "2026-10-09", &roster, &directory, &ciks);
    let third = run_standing(&f.options, Some(&approval), CAPS).unwrap();
    assert_eq!(third.len(), 1, "{third:?}");
    assert_eq!(
        (third[0].date.as_str(), third[0].result),
        ("2026-10-09", "NO_CHANGE"),
        "{:?}",
        third[0].gates
    );
    assert_eq!(
        third[0]
            .skipped_days
            .iter()
            .map(|s| (s.date.as_str(), s.cause.as_str()))
            .collect::<Vec<_>>(),
        [("2026-10-08", DIRECTORY_COPY_HELD)]
    );
}

#[test]
fn a_held_day_resolved_by_a_later_standing_run_releases_its_copy() {
    let f = fixture("standing-held-passes");
    let roster = [("AAPL", "NASDAQ"), ("IBMX", "NYSE"), ("OLDCO", "NASDAQ")];
    let directory = ["AAPL", "IBMX", "OLDCO"];
    let ciks = [("AAPL", 320193), ("IBMX", 51143), ("OLDCO", 999)];
    archive_day_kept(&f.options.archive, "2026-10-07", &roster, &directory, &ciks);
    let approval = standing(50, 20);
    assert_eq!(
        run_standing(&f.options, Some(&approval), CAPS).unwrap()[0].result,
        "GATE_HOLD"
    );
    assert!(hold_marker(&f).is_some());
    // IBM leaves the runner universe: gate ⑤ passes, the day is committed and released.
    std::fs::write(
        f.options
            .universe_dir
            .join("US_LIQUIDITY_FLOOR@2026-10-01.json"),
        r#"{"members": [{"symbol": "AAPL"}]}"#,
    )
    .unwrap();
    let reports = run_standing(&f.options, Some(&approval), CAPS).unwrap();
    assert_eq!(
        (reports.len(), reports[0].result),
        (1, "APPLIED"),
        "{reports:?}"
    );
    assert!(hold_marker(&f).is_none());
}

#[test]
fn an_unreadable_hold_marker_is_removed_by_a_run_that_ends_without_a_hold() {
    let f = fixture("standing-hold-unreadable");
    ordinary_day(&f);
    std::fs::write(f.options.archive.join(HOLD_MARKER), "{").unwrap();
    let reports = run_standing(&f.options, Some(&standing(50, 20)), CAPS).unwrap();
    assert_eq!(reports[0].result, "APPLIED", "{:?}", reports[0].gates);
    assert!(!f.options.archive.join(HOLD_MARKER).exists());
}
