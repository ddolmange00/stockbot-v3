//! Golden: `symbols listing-dates` — the revision the bootstrap left open.
//!
//! The bootstrap opens every window at the universe snapshot instant (the file
//! has no listing date), so anything dated before it resolves `UNKNOWN` — on
//! 2026-10-03 every DS005 filing of 10-01/10-02. A `symbol_listing_dates.v1`
//! document reopens each KR window at the listing date with one
//! `MAPPING_CORRECTED` event per ticker; the id, venue and ticker stay the same.

mod common;

use common::TempRoot;
use stock_domain::market::MarketId;
use stock_migrate::MigrateError;
use stock_migrate::symbols::{self, BootstrapOptions, ListingDatesOptions};
use stock_symbol::event::EventKind;
use stock_symbol::resolver::{Resolution, ResolveQuery, Resolver};
use stock_symbol::venue::Venue;

/// 2026-09-20T15:04:00.562137+00:00, the KR snapshot instant.
const KR_FETCHED_NS: i64 = 1_789_916_640_562_137_000;
/// 1975-06-11 00:00 KST.
const SAMSUNG_LISTED_NS: i64 = 171_644_400_000_000_000;

fn kr_universe() -> &'static str {
    r#"{
  "version": 1,
  "fetched_at_utc": "2026-09-20T15:04:00.562137+00:00",
  "asof": "20260921",
  "markets": {
    "KOSPI": {
      "000020": ["동화약품", "ST", "0027", "0009", "0000"],
      "005930": ["삼성전자", "ST", "0013", "0000", "0000"]
    },
    "KOSDAQ": {
      "000250": ["삼천당제약", "ST", "1009", "1024", "0000"]
    }
  }
}
"#
}

fn listing_dates(revision: &str) -> String {
    format!(
        r#"{{
  "schema_version": "symbol_listing_dates.v1",
  "market": "KR",
  "source_id": "krx_openapi:isu_base_info",
  "source_revision": "{revision}",
  "fetched_at_utc": "2026-10-03T11:00:00+00:00",
  "rows": [
    {{"symbol": "005930", "venue": "KRX", "listing_date": "1975-06-11"}},
    {{"symbol": "000020", "venue": "KOSPI", "listing_date": "1976-03-24"}},
    {{"symbol": "000250", "venue": "KOSDAQ", "listing_date": "2000-07-28"}},
    {{"symbol": "999999", "venue": "KRX", "listing_date": "2010-01-04"}},
    {{"symbol": "000020", "venue": "KRX", "listing_date": "1976-03-24"}},
    {{"symbol": "035720", "venue": "NAS", "listing_date": "2000-07-28"}}
  ],
  "skipped": [{{"symbol": "005935", "reason": "not an ordinary share"}}]
}}
"#
    )
}

/// A committed KR ledger of three bootstrapped ids.
fn bootstrapped(tag: &str) -> (TempRoot, TempRoot, stock_migrate::retention::ApprovalToken) {
    let root = TempRoot::new(tag);
    let lake = TempRoot::new(&format!("{tag}-lake"));
    root.write("kis_sector_master.json", kr_universe());
    root.write("approval.txt", "APPROVED-BY-OWNER 2026-10-03\n");
    let approval =
        stock_migrate::retention::read_approval(&root.join("approval.txt")).expect("approval");
    let mut options = BootstrapOptions::new(&root.join("kis_sector_master.json"), MarketId::Kr);
    options.apply = true;
    options.lake_root = Some(lake.path().to_path_buf());
    let (report, _) = symbols::run(&options, Some(&approval)).expect("bootstrap");
    assert_eq!((report.minted, report.generation), (3, Some(1)));
    (root, lake, approval)
}

fn options(root: &TempRoot, lake: &TempRoot, doc: &str, apply: bool) -> ListingDatesOptions {
    root.write("listing_dates.json", doc);
    ListingDatesOptions {
        from: root.join("listing_dates.json"),
        market: MarketId::Kr,
        provider_id: "kis".to_string(),
        lake_root: lake.path().to_path_buf(),
        apply,
    }
}

fn resolve(lake: &TempRoot, symbol: &str, at_ns: i64) -> Resolution {
    let master = symbols::load_master(lake.path(), MarketId::Kr).expect("ledger loads");
    master.resolve(&ResolveQuery::at_venue("kis", Venue::Krx, symbol, at_ns))
}

#[test]
fn before_the_revision_a_pre_snapshot_instant_is_unknown() {
    let (_root, lake, _approval) = bootstrapped("listing-before");
    assert_eq!(
        resolve(&lake, "005930", KR_FETCHED_NS - 1),
        Resolution::Unknown
    );
    assert!(matches!(
        resolve(&lake, "005930", KR_FETCHED_NS),
        Resolution::Resolved { .. }
    ));
}

#[test]
fn a_dry_run_reports_one_correction_per_ticker_and_writes_nothing() {
    let (root, lake, _approval) = bootstrapped("listing-dry");
    let report =
        symbols::revise_listing_dates(&options(&root, &lake, &listing_dates("r1"), false), None)
            .expect("dry run");
    assert!(report.dry_run && report.generation.is_none());
    assert_eq!(report.period, "2026");
    let corrected: Vec<(&str, &str, &str)> = report
        .corrections
        .iter()
        .map(|c| (c.symbol.as_str(), c.listing_date.as_str(), c.venue.as_str()))
        .collect();
    assert_eq!(
        corrected,
        [
            ("000020", "1976-03-24", "KRX"),
            ("000250", "2000-07-28", "KRX"),
            ("005930", "1975-06-11", "KRX"),
        ],
        "both KRX boards are one venue; the KOSDAQ spelling maps to it"
    );
    let samsung = &report.corrections[2];
    assert_eq!(samsung.valid_from_ns, SAMSUNG_LISTED_NS);
    assert_eq!(samsung.previous_valid_from_ns, KR_FETCHED_NS);
    assert_eq!(
        samsung.supersedes,
        "bootstrap:KR:kis_sector_master@20260921:005930"
    );
    assert_eq!(samsung.event_id, "listing-date:KR:r1:005930");
    let skipped: Vec<&str> = report.skipped.iter().map(|s| s.symbol.as_str()).collect();
    assert_eq!(skipped, ["000020", "035720", "999999"]);
    assert!(report.skipped.iter().any(|s| s.reason.contains("twice")));
    assert!(
        report
            .skipped
            .iter()
            .any(|s| s.reason.contains("not a KR venue"))
    );
    assert!(
        report
            .skipped
            .iter()
            .any(|s| s.reason.contains("no mapping"))
    );
    assert_eq!(report.source_skipped.len(), 1);
    assert_eq!(
        resolve(&lake, "005930", KR_FETCHED_NS - 1),
        Resolution::Unknown
    );
}

#[test]
fn applied_the_same_id_resolves_from_the_listing_date() {
    let (root, lake, approval) = bootstrapped("listing-apply");
    let before = match resolve(&lake, "005930", KR_FETCHED_NS) {
        Resolution::Resolved { instrument, .. } => instrument,
        other => panic!("{other:?}"),
    };
    let refused =
        symbols::revise_listing_dates(&options(&root, &lake, &listing_dates("r1"), true), None)
            .expect_err("apply needs the approval");
    assert!(
        matches!(refused, MigrateError::ApprovalRefused { .. }),
        "{refused:?}"
    );

    let report = symbols::revise_listing_dates(
        &options(&root, &lake, &listing_dates("r1"), true),
        Some(&approval),
    )
    .expect("apply");
    assert_eq!((report.corrections.len(), report.generation), (3, Some(2)));

    for (at, expected) in [
        (SAMSUNG_LISTED_NS - 1, None),
        (SAMSUNG_LISTED_NS, Some(&before)),
        (KR_FETCHED_NS - 1, Some(&before)),
        (KR_FETCHED_NS + 1, Some(&before)),
    ] {
        let found = resolve(&lake, "005930", at);
        assert_eq!(found.instrument(), expected, "at {at}");
    }
    let master = symbols::load_master(lake.path(), MarketId::Kr).expect("ledger loads");
    assert!(master.is_superseded("bootstrap:KR:kis_sector_master@20260921:005930"));
    let correction = master
        .events()
        .iter()
        .find(|e| e.event_id() == "listing-date:KR:r1:005930")
        .expect("committed");
    assert_eq!(correction.kind(), EventKind::MappingCorrected);
    assert_eq!(correction.revision(), 1);
    assert_eq!(
        correction.pit().available_at_ns(),
        correction.pit().ingested_at_ns()
    );
    assert_eq!(
        master
            .highest_issued(MarketId::Kr)
            .map(|id| id.as_str().to_string()),
        Some("KR-000000002".to_string()),
        "no id is minted"
    );

    // A rerun — same or newer document — finds every window already open.
    let again = symbols::revise_listing_dates(
        &options(&root, &lake, &listing_dates("r2"), true),
        Some(&approval),
    )
    .expect("rerun");
    assert_eq!(
        (
            again.corrections.len(),
            again.already_open,
            again.generation
        ),
        (0, 3, None)
    );
}

#[test]
fn us_listing_dates_are_refused() {
    let (root, lake, _approval) = bootstrapped("listing-us");
    let mut us = options(&root, &lake, &listing_dates("r1"), false);
    us.market = MarketId::Us;
    let err = symbols::revise_listing_dates(&us, None).expect_err("US is refused");
    assert!(err.to_string().contains("ticker-history"), "{err}");
}
