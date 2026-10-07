//! `symbols us-daily --standing` (DAT-30 ④) on a scratch lake and archive:
//! resume after the last day taken in, gates, one generation per day, a held
//! day writes nothing, a dry run writes nothing to the ledger.

mod common;

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use arrow::array::{ArrayRef, StringArray};
use arrow::datatypes::{DataType, Field, Schema};
use arrow::record_batch::RecordBatch;
use chrono::NaiveDate;
use common::TempRoot;
use stock_domain::market::MarketId;
use stock_migrate::retention::StandingApproval;
use stock_migrate::us_daily::{Basis, Caps, StandingOptions, run_standing};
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

/// One archived day: roster `(symbol, NASDAQ|NYSE)`, directory symbols (+ 40 fillers), SEC tickers.
fn archive_day(
    archive: &Path,
    date: &str,
    roster: &[(&str, &str)],
    directory: &[&str],
    ciks: &[(&str, u64)],
) {
    let folder = archive.join(format!("date={date}"));
    let mut lines = vec!["Symbol|Security Name|Market Category".to_string()];
    lines.extend(directory.iter().map(|s| format!("{s}|{s} Inc|Q")));
    lines.extend((0..FILLERS).map(|i| format!("F{i:02}|Filler {i}|Q")));
    lines.push("File Creation Time: 1007202608:00|||".to_string());
    gz(
        &folder.join("nasdaqlisted.txt.gz"),
        &(lines.join("\n") + "\n"),
    );
    gz(
        &folder.join("otherlisted.txt.gz"),
        "ACT Symbol|Security Name|Exchange\nFile Creation Time: 1007202608:00|||\n",
    );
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
        format!(r#"{{"schema": "us_identity_archive.v1", "date_et": "{date}", "sources": [{{"name": "x", "received_at_ns": {}}}], "missing": []}}"#, ns(date)),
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
