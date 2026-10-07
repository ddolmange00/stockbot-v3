//! `symbols us-history --apply` on a temp lake: the committed bootstrap rows
//! stay byte-for-byte, the new generation is gen + the derived events, and the
//! dry run and the apply carry the same event-set sha256 (DAT-30 P3).

mod common;

use std::sync::Arc;

use arrow::array::{ArrayRef, Int64Array, StringArray};
use arrow::datatypes::{DataType, Field, Schema};
use arrow::record_batch::RecordBatch;
use chrono::NaiveDate;
use common::TempRoot;
use stock_domain::market::MarketId;
use stock_migrate::us_history::{self, Options};
use stock_symbol::arrow_io::{self, CommitLedger};
use stock_symbol::event::{Alias, EventKind, ListingEvent, NewListingEvent};
use stock_symbol::id::CanonicalId;
use stock_symbol::resolver::{ResolveQuery, Resolver};
use stock_symbol::venue::Venue;

fn et(day: &str) -> i64 {
    // EDT dates only in this fixture (July–October).
    NaiveDate::parse_from_str(day, "%Y-%m-%d")
        .unwrap()
        .and_hms_opt(4, 0, 0)
        .unwrap()
        .and_utc()
        .timestamp_nanos_opt()
        .unwrap()
}

fn write_parquet(path: &std::path::Path, columns: &[(&str, Vec<Option<&str>>)], received: i64) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let rows = columns[0].1.len();
    let mut fields: Vec<Field> = columns
        .iter()
        .map(|(n, _)| Field::new(*n, DataType::Utf8, true))
        .collect();
    fields.push(Field::new("received_at_ns", DataType::Int64, true));
    let mut arrays: Vec<ArrayRef> = columns
        .iter()
        .map(|(_, v)| Arc::new(StringArray::from(v.clone())) as ArrayRef)
        .collect();
    arrays.push(Arc::new(Int64Array::from(vec![received; rows])));
    let batch = RecordBatch::try_new(Arc::new(Schema::new(fields)), arrays).unwrap();
    let file = std::fs::File::create(path).unwrap();
    let mut writer = parquet::arrow::ArrowWriter::try_new(file, batch.schema(), None).unwrap();
    writer.write(&batch).unwrap();
    writer.close().unwrap();
}

fn snapshot(source: &std::path::Path, day: &str, rows: &[(&str, &str, &str)]) {
    let tickers: Vec<Option<&str>> = rows.iter().map(|r| Some(r.0)).collect();
    let figis: Vec<Option<&str>> = rows.iter().map(|r| Some(r.1)).collect();
    let ciks: Vec<Option<&str>> = rows.iter().map(|r| Some(r.2)).collect();
    write_parquet(
        &source.join("snapshots").join(format!("date={day}.parquet")),
        &[
            ("ticker", tickers),
            ("primary_exchange", vec![Some("XNYS"); rows.len()]),
            ("type", vec![Some("CS"); rows.len()]),
            ("cik", ciks),
            ("composite_figi", figis.clone()),
            ("share_class_figi", figis),
        ],
        et("2026-10-07"),
    );
}

fn bootstrap_event(ticker: &str, n: u32) -> ListingEvent {
    let at = et("2026-10-02");
    ListingEvent::new(NewListingEvent {
        event_id: format!("bootstrap:{ticker}"),
        revision: 0,
        kind: EventKind::Listed,
        instrument: CanonicalId::parse(format!("US-{n:09}")).unwrap(),
        provider_id: "kis".into(),
        alias: Alias::Venue {
            venue: Venue::Nys,
            provider_symbol: ticker.into(),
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
}

#[test]
fn apply_appends_history_in_front_of_an_unchanged_bootstrap() {
    let base = TempRoot::new("us-history-lake");
    // `<data>/lake/canonical`: the cuts land in `<data>/state/...`, inside the scratch directory.
    let lake_root = base.path().join("data").join("lake").join("canonical");
    std::fs::create_dir_all(&lake_root).unwrap();
    let source = TempRoot::new("us-history-source");
    let boot = vec![bootstrap_event("XYZ", 0), bootstrap_event("KEEP", 1)];
    arrow_io::commit(&CommitLedger {
        root: lake_root.as_path(),
        market: MarketId::Us,
        period: "2026",
        events: &boot,
        writer_id: "fixture",
        source_revisions: &[],
        expected_prev: 0,
    })
    .unwrap();
    let before = arrow_io::read(lake_root.as_path(), MarketId::Us, "2026")
        .unwrap()
        .events;

    for (day, first) in [
        ("2026-07-01", "SQ"),
        ("2026-08-01", "SQ"),
        ("2026-09-01", "XYZ"),
        ("2026-10-01", "XYZ"),
    ] {
        snapshot(
            source.path(),
            day,
            &[
                (first, "BBGBLK", "1512673"),
                ("KEEP", "BBGKEEP", "2"),
                ("GONE", "BBGGONE", "3"),
            ][..if day < "2026-09-01" { 3 } else { 2 }],
        );
    }
    write_parquet(
        &source.path().join("lists").join("inactive.parquet"),
        &[
            ("ticker", vec![Some("GONE")]),
            ("cik", vec![Some("3")]),
            ("composite_figi", vec![Some("BBGGONE")]),
            ("share_class_figi", vec![Some("BBGGONE")]),
            ("delisted_utc", vec![Some("2026-08-20T00:00:00Z")]),
        ],
        et("2026-10-07"),
    );
    write_parquet(
        &source.path().join("events").join("part-0000.parquet"),
        &[
            ("query_id", vec![Some("BBGBLK"), Some("BBGBLK")]),
            ("event_date", vec![Some("2026-08-21"), Some("2015-11-18")]),
            ("ticker", vec![Some("XYZ"), Some("SQ")]),
        ],
        et("2026-10-07"),
    );

    let options = |apply| Options {
        source: source.path().to_path_buf(),
        lake_root: lake_root.as_path().to_path_buf(),
        lane: None,
        lane_cuts: Some(source.path().join("cuts.csv")),
        apply,
    };
    source.write(
        "cuts.csv",
        "ticker,valid_from,reason\nGONE,2026-08-01,fixture\n",
    );
    let dry = us_history::run(&options(false), None).expect("dry run");
    assert!(
        us_history::run(&options(true), None).is_err(),
        "apply without approval is refused"
    );
    source.write("approval.txt", "APPROVED-BY-OWNER 2026-10-07\n");
    let approval = stock_migrate::retention::read_approval(&source.join("approval.txt")).unwrap();
    let applied = us_history::run(&options(true), Some(&approval)).expect("apply");
    assert_eq!(
        applied.events_sha256, dry.events_sha256,
        "staging and promotion write the same events"
    );
    assert_eq!(applied.generation, Some(2));
    assert_eq!(applied.counts["minted"], 1, "GONE");
    // The cuts ride the same report and are placed with the ledger, byte for byte.
    assert_eq!(dry.lane_cuts, vec!["GONE@2026-08-01".to_string()]);
    assert_eq!(dry.lane_cuts_sha256, applied.lane_cuts_sha256);
    let placed = base
        .path()
        .join("data/state/symbol_master/us_lane_cuts.csv");
    assert_eq!(
        std::fs::read(&placed).unwrap(),
        std::fs::read(source.join("cuts.csv")).unwrap()
    );

    let after = arrow_io::read(lake_root.as_path(), MarketId::Us, "2026")
        .unwrap()
        .events;
    for event in &before {
        assert!(
            after.contains(event),
            "{} changed or vanished",
            event.event_id()
        );
    }
    let master = stock_migrate::symbols::load_master(lake_root.as_path(), MarketId::Us).unwrap();
    let at = |t: &str, day: &str| {
        master
            .resolve(&ResolveQuery::any_venue(
                "kis",
                t,
                et(day) + 3_600_000_000_000,
            ))
            .instrument()
            .map(|i| i.as_str().to_string())
    };
    assert_eq!(at("SQ", "2026-07-15"), Some("US-000000000".into()));
    assert_eq!(at("XYZ", "2026-08-25"), Some("US-000000000".into()));
    assert_eq!(at("XYZ", "2026-10-05"), Some("US-000000000".into()));
    assert_eq!(at("KEEP", "2026-07-15"), Some("US-000000001".into()));
    let gone = at("GONE", "2026-08-19").expect("the minted id");
    assert!(gone.as_str() > "US-000000001");
    assert_eq!(at("GONE", "2026-08-20"), None);
}
