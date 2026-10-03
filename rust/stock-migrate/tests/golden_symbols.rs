//! Golden: `symbols bootstrap` and the `bars --symbol-master` adapter.
//!
//! The universe documents here are byte-for-byte the shape of the real files
//! (`data/state/kis_sector_master.json`, `data/state/us_universe_master.json`),
//! written out by hand so the parser is tested against the producer's spelling
//! rather than against `serde_json::to_string` of its own structs. No test
//! reads the repository's `data/` directory.

mod common;

use common::{Bar, TempRoot, chart_series};
use stock_domain::market::MarketId;
use stock_migrate::bars::{self, BarsOptions, FileStatus};
use stock_migrate::symbols::{self, BootstrapOptions};
use stock_symbol::master::SymbolMaster;
use stock_symbol::resolver::{Resolution, ResolveQuery, Resolver};
use stock_symbol::venue::Venue;

/// 2026-09-20T15:04:00.562137+00:00, the KR snapshot instant.
const KR_FETCHED_NS: i64 = 1_789_916_640_562_137_000;

/// The KR sector master, exactly as `kis_sector_master.json` is written.
fn kr_universe() -> String {
    r#"{
  "version": 1,
  "fetched_at_utc": "2026-09-20T15:04:00.562137+00:00",
  "asof": "20260921",
  "markets": {
    "KOSPI": {
      "000020": ["동화약품", "ST", "0027", "0009", "0000"],
      "005930": ["삼성전자", "ST", "0013", "0000", "0000"],
      "005935": ["삼성전자우", "PS", "0013", "0000", "0000"]
    },
    "KOSDAQ": {
      "000250": ["삼천당제약", "ST", "1009", "1024", "0000"]
    }
  }
}
"#
    .to_string()
}

/// The US universe file, exactly as `us_universe_master.json` is written.
fn us_universe() -> String {
    r#"{
  "schema_version": "us_universe_master.v1",
  "source": "nasdaqtrader_symbol_directory",
  "source_date": "20260920",
  "filter_revision": "common_stock_name_markers.v3",
  "fetched_at_utc": "2026-09-20T07:23:21.191959+00:00",
  "counts": {"raw": 3, "kept": 3},
  "korean_names": {"status": "OBSERVED", "source": "kis_public_overseas_symbol_master"},
  "symbols": [
    {"symbol": "AAPL", "name": "Apple Inc.", "name_ko": "애플", "name_en": "APPLE INC", "exchange": "NASDAQ"},
    {"symbol": "IBM", "name": "International Business Machines", "name_ko": "IBM", "name_en": "IBM", "exchange": "NYSE"},
    {"symbol": "XYZQ", "name": "Unlisted Test", "name_ko": "", "name_en": "", "exchange": "LSE"}
  ]
}
"#
    .to_string()
}

fn bootstrap(root: &TempRoot, name: &str, text: &str, market: MarketId) -> BootstrapOptions {
    root.write(name, text);
    BootstrapOptions::new(&root.join(name), market)
}

/// Ids are handed out in sorted provider-symbol order, the window opens at the
/// snapshot instant the document itself carries, and nothing is invented.
#[test]
fn a_kr_universe_becomes_one_listed_event_per_ordinary_share() {
    let root = TempRoot::new("symbols-kr");
    let options = bootstrap(
        &root,
        "kis_sector_master.json",
        &kr_universe(),
        MarketId::Kr,
    );
    let (report, master) = symbols::run(&options, None).expect("bootstrap runs");

    assert_eq!(report.schema_version, "symbols_bootstrap_report.v1");
    assert!(report.dry_run);
    assert_eq!(report.generation, None);
    assert_eq!(report.market, "KR");
    assert_eq!(report.provider_id, "kis");
    assert_eq!(report.period, "2026");
    assert_eq!(report.source_revision, "kis_sector_master@20260921");
    assert_eq!(
        report.valid_from_ns, KR_FETCHED_NS,
        "the window opens at the document's own fetched_at_utc, never at an invented IPO day"
    );

    // Sorted symbol order decides the numbers, so the assignment is reproducible.
    let assigned: Vec<(&str, &str, &str)> = report
        .assignments
        .iter()
        .map(|a| {
            (
                a.symbol.as_str(),
                a.instrument_id.as_str(),
                a.venue.as_str(),
            )
        })
        .collect();
    assert_eq!(
        assigned,
        vec![
            ("000020", "KR-000000000", "KRX"),
            ("000250", "KR-000000001", "KRX"),
            ("005930", "KR-000000002", "KRX"),
        ]
    );
    assert_eq!(report.minted, 3);

    // The preferred share is reported, not dropped: a silent omission would
    // read as "the universe has three securities".
    assert_eq!(report.skipped_count, 1);
    assert_eq!(report.skipped[0].symbol, "005935");
    assert!(
        report.skipped[0].reason.contains("\"PS\""),
        "{:?}",
        report.skipped
    );
    assert!(!report.is_clean());

    // The master it built answers the question the pipeline will ask.
    let resolved = master.resolve(&ResolveQuery::at_venue(
        "kis",
        Venue::Krx,
        "005930",
        KR_FETCHED_NS,
    ));
    assert_eq!(
        resolved.instrument().map(|id| id.as_str().to_string()),
        Some("KR-000000002".to_string())
    );
    // Before the snapshot instant nothing is claimed, because nothing was
    // observed.
    assert_eq!(
        master.resolve(&ResolveQuery::at_venue(
            "kis",
            Venue::Krx,
            "005930",
            KR_FETCHED_NS - 1
        )),
        Resolution::Unknown
    );
    // Every id carries why it exists; an opaque id without that is unauditable.
    assert_eq!(master.mints().len(), 3);
    assert!(master.mints()[0].reason.contains("universe bootstrap"));
    assert_eq!(
        master.mints()[0].source_revision,
        "kis_sector_master@20260921"
    );
}

/// The US file maps each row's exchange to a venue, and a venue this master
/// does not know is a reported skip rather than a guessed listing.
#[test]
fn a_us_universe_maps_each_exchange_to_its_venue() {
    let root = TempRoot::new("symbols-us");
    let options = bootstrap(
        &root,
        "us_universe_master.json",
        &us_universe(),
        MarketId::Us,
    );
    let (report, master) = symbols::run(&options, None).expect("bootstrap runs");

    let assigned: Vec<(&str, &str, &str, &str)> = report
        .assignments
        .iter()
        .map(|a| {
            (
                a.symbol.as_str(),
                a.instrument_id.as_str(),
                a.venue.as_str(),
                a.name.as_str(),
            )
        })
        .collect();
    assert_eq!(
        assigned,
        vec![
            ("AAPL", "US-000000000", "NAS", "APPLE INC"),
            ("IBM", "US-000000001", "NYS", "IBM"),
        ]
    );
    assert_eq!(report.period, "2026");
    assert_eq!(
        report.source_revision,
        "nasdaqtrader_symbol_directory@20260920#common_stock_name_markers.v3"
    );
    assert_eq!(report.skipped_count, 1);
    assert_eq!(report.skipped[0].symbol, "XYZQ");
    assert!(
        report.skipped[0].reason.contains("LSE"),
        "{:?}",
        report.skipped
    );

    // The venue is part of the lookup, so the NYSE ticker is not found on NASDAQ.
    let fetched_ns = report.valid_from_ns;
    assert!(
        master
            .resolve(&ResolveQuery::at_venue(
                "kis",
                Venue::Nys,
                "IBM",
                fetched_ns
            ))
            .instrument()
            .is_some()
    );
    assert_eq!(
        master.resolve(&ResolveQuery::at_venue(
            "kis",
            Venue::Nas,
            "IBM",
            fetched_ns
        )),
        Resolution::Unknown
    );
}

/// A producer that changed the document's shape is a loud refusal, not a
/// bootstrap that quietly ignored the new column.
#[test]
fn a_changed_universe_contract_is_refused() {
    let root = TempRoot::new("symbols-refuse");

    let extra = kr_universe().replace("\"version\": 1,", "\"version\": 1,\n  \"extra\": 1,");
    let options = bootstrap(&root, "extra.json", &extra, MarketId::Kr);
    assert!(
        symbols::run(&options, None).is_err(),
        "an unknown field is refused"
    );

    let bumped = kr_universe().replace("\"version\": 1,", "\"version\": 2,");
    let options = bootstrap(&root, "bumped.json", &bumped, MarketId::Kr);
    assert!(
        symbols::run(&options, None).is_err(),
        "an unknown version is refused"
    );

    let wrong_schema = us_universe().replace("us_universe_master.v1", "us_universe_master.v2");
    let options = bootstrap(&root, "v2.json", &wrong_schema, MarketId::Us);
    assert!(symbols::run(&options, None).is_err());

    // A US document parsed as KR does not half-succeed.
    let options = bootstrap(&root, "cross.json", &us_universe(), MarketId::Kr);
    assert!(symbols::run(&options, None).is_err());
}

/// `--apply` without an approval token mints nothing.
#[test]
fn applying_without_an_owner_approval_mints_nothing() {
    let root = TempRoot::new("symbols-approval");
    let lake = TempRoot::new("symbols-approval-lake");
    let mut options = bootstrap(
        &root,
        "kis_sector_master.json",
        &kr_universe(),
        MarketId::Kr,
    );
    options.apply = true;
    options.lake_root = Some(lake.path().to_path_buf());

    let err = symbols::run(&options, None).expect_err("apply needs an approval token");
    assert!(
        matches!(err, stock_migrate::MigrateError::ApprovalRefused { .. }),
        "{err:?}"
    );
    assert!(
        common::list_files(lake.path()).is_empty(),
        "a refused apply must leave the lake untouched"
    );
}

/// Applied, the ledger is a committed generation the converter can resolve
/// against, and the legacy chart cache then writes canonical ids.
#[test]
fn an_applied_ledger_lets_the_bars_converter_write_canonical_ids() {
    let root = TempRoot::new("symbols-apply");
    let ledger = TempRoot::new("symbols-apply-ledger");
    let observe = TempRoot::new("symbols-apply-observe");
    let lake = TempRoot::new("symbols-apply-lake");
    let out = TempRoot::new("symbols-apply-out");

    root.write("approval.txt", "APPROVED-BY-OWNER 2026-09-21\n");
    let approval =
        stock_migrate::retention::read_approval(&root.join("approval.txt")).expect("approval");

    let mut options = bootstrap(
        &root,
        "kis_sector_master.json",
        &kr_universe(),
        MarketId::Kr,
    );
    options.apply = true;
    options.lake_root = Some(ledger.path().to_path_buf());
    let (bootstrap_report, _) = symbols::run(&options, Some(&approval)).expect("bootstrap applies");
    assert_eq!(bootstrap_report.generation, Some(1));
    assert!(!bootstrap_report.dry_run);
    let written = symbols::write_report(&bootstrap_report, out.path()).expect("report writes");
    assert_eq!(
        written.file_name().and_then(|name| name.to_str()),
        Some("symbols_bootstrap_report.v1.json")
    );

    // The committed ledger reloads into the same master.
    let periods = symbols::committed_periods(ledger.path(), MarketId::Kr).expect("periods");
    assert_eq!(periods, vec!["2026".to_string()]);
    let reloaded = symbols::load_master(ledger.path(), MarketId::Kr).expect("loads");
    // Three ids, each a `LISTED` window plus its `CLASSIFIED` record.
    assert_eq!(reloaded.events().len(), 6);

    // Two legacy files: one the ledger knows, one it does not.
    let bars_after_snapshot = [
        Bar {
            date: "2026-09-22",
            open: 70000.0,
            high: 71000.0,
            low: 69500.0,
            close: 70500.0,
            volume: 1000.0,
        },
        Bar {
            date: "2026-09-23",
            open: 70500.0,
            high: 71500.0,
            low: 70000.0,
            close: 71000.0,
            volume: 1100.0,
        },
    ];
    observe.write(
        "chart_series/KR_005930_1d.json",
        &chart_series(
            "bars_kr_005930",
            "KR",
            "005930",
            "kis_daily",
            "2026-09-24T06:40:00+00:00",
            Some(0),
            &bars_after_snapshot,
        ),
    );
    observe.write(
        "chart_series/KR_999999_1d.json",
        &chart_series(
            "bars_kr_999999",
            "KR",
            "999999",
            "kis_daily",
            "2026-09-24T06:40:00+00:00",
            Some(0),
            &bars_after_snapshot,
        ),
    );

    let mut options = BarsOptions::new(observe.path(), lake.path());
    options.symbol_master = Some(ledger.path().to_path_buf());
    let report = bars::run(&options).expect("conversion runs");

    assert_eq!(report.id_scheme, "canonical");
    assert_eq!(
        report.symbol_master.as_deref(),
        Some(ledger.path().display().to_string().as_str())
    );
    assert_eq!(report.files_ok, 1);
    assert_eq!(report.files_skipped, 1);
    assert_eq!(report.unresolved_files, 1);

    let ok = report
        .files
        .iter()
        .find(|file| file.status == FileStatus::Ok)
        .expect("one file converted");
    assert_eq!(ok.symbol.as_deref(), Some("005930"));
    assert_eq!(
        ok.instrument_id.as_deref(),
        Some("KR-000000002"),
        "the row is written under the opaque id, not the ticker"
    );

    let skipped = report
        .files
        .iter()
        .find(|file| file.status == FileStatus::Skipped)
        .expect("one file skipped");
    assert_eq!(skipped.symbol.as_deref(), Some("999999"));
    assert_eq!(skipped.instrument_id, None);
    let reason = skipped.reason.as_deref().unwrap_or_default();
    assert!(reason.starts_with("symbol master: "), "{reason}");
    assert!(reason.contains("no mapping valid at"), "{reason}");

    // The planned partition states the id spelling, so the canonical rows can
    // never be mistaken for the raw-symbol generation.
    assert_eq!(report.partitions.len(), 1);
    assert!(
        report.partitions[0]
            .source_revisions
            .contains(&"id-scheme:canonical".to_string()),
        "{:?}",
        report.partitions[0].source_revisions
    );

    // Dry run by default: the bars lake is still untouched.
    assert!(report.dry_run);
    assert!(common::list_files(lake.path()).is_empty());
}

/// The bootstrap is a pure function of the document: two runs agree, and a
/// master rebuilt from the events agrees with the one that minted them.
#[test]
fn the_bootstrap_is_deterministic() {
    let root = TempRoot::new("symbols-determinism");
    let options = bootstrap(
        &root,
        "kis_sector_master.json",
        &kr_universe(),
        MarketId::Kr,
    );

    let (first, first_master) = symbols::run(&options, None).expect("bootstrap runs");
    let (second, _) = symbols::run(&options, None).expect("bootstrap runs");
    assert_eq!(
        serde_json::to_string(&first).expect("serializes"),
        serde_json::to_string(&second).expect("serializes"),
        "two runs over the same document must produce byte-identical reports"
    );

    let replayed = SymbolMaster::replay(first_master.events().to_vec()).expect("the events replay");
    let render = |master: &SymbolMaster| -> Vec<String> {
        master
            .records()
            .map(|record| format!("{}|{}", record.instrument(), record.symbol()))
            .collect()
    };
    assert_eq!(render(&replayed), render(&first_master));
}

// ── codex(astra) S1-c: a second bootstrap does not re-issue ─────────────────

/// The 2027 snapshot of the same universe. Only the two stamps move; the
/// securities are the same ones, plus one genuinely new listing.
fn kr_universe_next_year() -> String {
    kr_universe()
        .replace(
            "\"fetched_at_utc\": \"2026-09-20T15:04:00.562137+00:00\"",
            "\"fetched_at_utc\": \"2027-09-20T15:04:00.562137+00:00\"",
        )
        .replace("\"asof\": \"20260921\"", "\"asof\": \"20270921\"")
        .replace(
            "\"000250\": [\"삼천당제약\", \"ST\", \"1009\", \"1024\", \"0000\"]",
            "\"000250\": [\"삼천당제약\", \"ST\", \"1009\", \"1024\", \"0000\"],\n      \
             \"900000\": [\"신규상장\", \"ST\", \"1009\", \"0000\", \"0000\"]",
        )
}

/// A bootstrap of a later period reads **every** committed period before it
/// mints. Without that the counter restarts at 0 and next year's run hands
/// `KR-000000000` to a second security — a permanent id pointing at two things.
#[test]
fn a_later_bootstrap_carries_the_counter_forward_and_reuses_nothing() {
    let root = TempRoot::new("symbols-carry");
    let ledger = TempRoot::new("symbols-carry-ledger");
    root.write("approval.txt", "APPROVED-BY-OWNER 2026-09-21\n");
    let approval =
        stock_migrate::retention::read_approval(&root.join("approval.txt")).expect("approval");

    // 2026 first.
    let mut options = bootstrap(&root, "kis_2026.json", &kr_universe(), MarketId::Kr);
    options.apply = true;
    options.lake_root = Some(ledger.path().to_path_buf());
    let (first, _) = symbols::run(&options, Some(&approval)).expect("2026 applies");
    assert_eq!(first.period, "2026");
    assert_eq!(
        first.resumed_after, None,
        "an empty ledger resumes after nothing"
    );
    assert_eq!(first.minted, 3);
    let issued_2026: Vec<&str> = first
        .assignments
        .iter()
        .map(|a| a.instrument_id.as_str())
        .collect();
    assert_eq!(
        issued_2026,
        vec!["KR-000000000", "KR-000000001", "KR-000000002"]
    );

    // 2027 over the same ledger.
    let mut options = bootstrap(
        &root,
        "kis_2027.json",
        &kr_universe_next_year(),
        MarketId::Kr,
    );
    options.apply = true;
    options.lake_root = Some(ledger.path().to_path_buf());
    let (second, master) = symbols::run(&options, Some(&approval)).expect("2027 applies");

    assert_eq!(second.period, "2027");
    assert_eq!(
        second.resumed_after.as_deref(),
        Some("KR-000000002"),
        "minting resumes after the highest id the ledger ever handed out"
    );
    // Only the genuinely new listing gets an id.
    let issued_2027: Vec<(&str, &str)> = second
        .assignments
        .iter()
        .map(|a| (a.symbol.as_str(), a.instrument_id.as_str()))
        .collect();
    assert_eq!(issued_2027, vec![("900000", "KR-000000003")]);
    assert_eq!(second.minted, 1);

    // The three already-mapped tickers are reported skips, naming their id.
    let reused: Vec<&str> = second
        .skipped
        .iter()
        .filter(|entry| entry.reason.contains("already maps"))
        .map(|entry| entry.symbol.as_str())
        .collect();
    assert_eq!(reused, vec!["000020", "000250", "005930"]);
    assert!(
        second
            .skipped
            .iter()
            .any(|entry| entry.reason.contains("KR-000000000")),
        "{:?}",
        second.skipped
    );

    // No id was handed out twice, across both runs.
    let mut all: Vec<&str> = issued_2026;
    all.push("KR-000000003");
    let unique: std::collections::BTreeSet<&str> = all.iter().copied().collect();
    assert_eq!(unique.len(), all.len(), "an id is never reused");
    assert_eq!(
        master
            .highest_issued(MarketId::Kr)
            .map(|id| id.as_str().to_string()),
        Some("KR-000000003".to_string())
    );

    // Each period is its own partition and its own generation; 2026 did not
    // move when 2027 was written.
    let periods = symbols::committed_periods(ledger.path(), MarketId::Kr).expect("periods");
    assert_eq!(periods, vec!["2026".to_string(), "2027".to_string()]);
    let reloaded = symbols::load_master(ledger.path(), MarketId::Kr).expect("loads");
    // Four ids, each a `LISTED` window plus its `CLASSIFIED` record.
    assert_eq!(reloaded.events().len(), 8);
    assert_eq!(
        reloaded
            .highest_issued(MarketId::Kr)
            .map(|id| id.as_str().to_string()),
        Some("KR-000000003".to_string())
    );
    let ids: Vec<String> = reloaded
        .records()
        .filter(|record| record.venue().is_some())
        .map(|record| record.instrument().as_str().to_string())
        .collect();
    let unique: std::collections::BTreeSet<&String> = ids.iter().collect();
    assert_eq!(unique.len(), ids.len(), "one live listing record per id");
}

/// Re-running the **same** period is idempotent: nothing new is minted and the
/// commit goes down the lake's retry path instead of publishing a rewrite.
#[test]
fn re_running_the_same_period_mints_nothing() {
    let root = TempRoot::new("symbols-rerun");
    let ledger = TempRoot::new("symbols-rerun-ledger");
    root.write("approval.txt", "APPROVED-BY-OWNER 2026-09-21\n");
    let approval =
        stock_migrate::retention::read_approval(&root.join("approval.txt")).expect("approval");

    let mut options = bootstrap(
        &root,
        "kis_sector_master.json",
        &kr_universe(),
        MarketId::Kr,
    );
    options.apply = true;
    options.lake_root = Some(ledger.path().to_path_buf());

    let (first, _) = symbols::run(&options, Some(&approval)).expect("first apply");
    assert_eq!(first.minted, 3);
    assert_eq!(first.generation, Some(1));

    let (again, _) = symbols::run(&options, Some(&approval)).expect("second apply");
    assert_eq!(again.minted, 0, "everything is already mapped");
    assert_eq!(again.resumed_after.as_deref(), Some("KR-000000002"));
    assert_eq!(
        again.generation,
        Some(1),
        "identical bytes and lineage return the committed generation"
    );
    let reloaded = symbols::load_master(ledger.path(), MarketId::Kr).expect("loads");
    assert_eq!(
        reloaded.events().len(),
        6,
        "three listings and their three classes"
    );
}
