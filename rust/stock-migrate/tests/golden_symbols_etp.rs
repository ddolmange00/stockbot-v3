//! Golden: exchange-traded products join the symbol master beside the stocks,
//! each id with a stated class.
//!
//! The documents are written out by hand in the producers' spelling
//! (`etp_universe.v1` from `refresh_us_etp_master` / `refresh_kr_etp_master`,
//! the KR sector master as `kis_sector_master.json` writes it). No test reads
//! the repository's `data/` directory.

mod common;

use common::TempRoot;
use stock_domain::market::MarketId;
use stock_migrate::symbols::{self, BootstrapOptions};
use stock_symbol::arrow_io::{self, CommitLedger};
use stock_symbol::class::InstrumentClass;
use stock_symbol::event::{Alias, EventKind, ListingEvent, NewListingEvent};
use stock_symbol::id::CanonicalId;
use stock_symbol::master::SymbolMaster;
use stock_symbol::resolver::{Resolution, ResolveQuery, Resolver};
use stock_symbol::venue::Venue;

/// 2026-09-20T15:04:00.562137+00:00 — the KR stock snapshot instant.
const KR_STOCK_NS: i64 = 1_789_916_640_562_137_000;
/// 2026-09-21T22:40:00+00:00 — the KR product snapshot instant.
const KR_ETP_NS: i64 = 1_790_030_400_000_000_000;

fn kr_stocks() -> String {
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
    .to_string()
}

/// The KR product document as `refresh_kr_etp_master` writes it: KIS master
/// groups `EF` → ETF and `EN` → ETN, codes exactly as the master spells them.
fn kr_etps() -> String {
    r#"{
  "schema_version": "etp_universe.v1",
  "market": "KR",
  "source": "kis_master_mst",
  "source_date": "20260922",
  "filter_revision": "kis_group_ef_en.v1",
  "fetched_at_utc": "2026-09-21T22:40:00+00:00",
  "counts": {"raw": 6, "kept": 3},
  "symbols": [
    {"symbol": "069500", "name": "KODEX 200", "exchange": "KOSPI", "instrument_class": "ETF"},
    {"symbol": "Q500023", "name": "신한 콩 선물 ETN(H)", "exchange": "KOSPI", "instrument_class": "ETN"},
    {"symbol": "0000D0", "name": "TIGER 엔비디아미국채커버드콜밸런스(합성)", "exchange": "KOSPI", "instrument_class": "ETF"},
    {"symbol": "005930", "name": "삼성전자", "exchange": "KOSPI", "instrument_class": "STOCK"},
    {"symbol": "123456", "name": "어떤 ELW", "exchange": "KOSPI", "instrument_class": "ELW"},
    {"symbol": "SPY", "name": "SPDR S&P 500", "exchange": "ARCA", "instrument_class": "ETP"}
  ]
}
"#
    .to_string()
}

fn us_stocks() -> String {
    r#"{
  "schema_version": "us_universe_master.v1",
  "source": "nasdaqtrader_symbol_directory",
  "source_date": "20260920",
  "filter_revision": "common_stock_name_markers.v3",
  "fetched_at_utc": "2026-09-20T07:23:21.191959+00:00",
  "counts": {"raw": 2, "kept": 2},
  "korean_names": {"status": "OBSERVED"},
  "symbols": [
    {"symbol": "AAPL", "name": "Apple Inc.", "name_ko": "애플", "name_en": "APPLE INC", "exchange": "NASDAQ"},
    {"symbol": "IBM", "name": "International Business Machines", "name_ko": "", "name_en": "IBM", "exchange": "NYSE"}
  ]
}
"#
    .to_string()
}

/// The US product document as `refresh_us_etp_master` writes it: NASDAQ
/// directory `ETF = Y`, which does not split fund from note — so `ETP`.
fn us_etps() -> String {
    r#"{
  "schema_version": "etp_universe.v1",
  "market": "US",
  "source": "nasdaqtrader_symbol_directory",
  "source_date": "20260921",
  "filter_revision": "nasdaqtrader_etf_flag.v1",
  "fetched_at_utc": "2026-09-21T12:30:00+00:00",
  "counts": {"etp_kept": 3},
  "symbols": [
    {"symbol": "SPY", "name": "SPDR S&P 500 ETF Trust", "exchange": "ARCA", "instrument_class": "ETP"},
    {"symbol": "QQQ", "name": "Invesco QQQ Trust, Series 1", "exchange": "NASDAQ", "instrument_class": "ETP"},
    {"symbol": "IEXE", "name": "Some IEX Product", "exchange": "IEX", "instrument_class": "ETP"}
  ]
}
"#
    .to_string()
}

fn options(root: &TempRoot, name: &str, text: &str, market: MarketId) -> BootstrapOptions {
    root.write(name, text);
    BootstrapOptions::new(&root.join(name), market)
}

fn applied(
    root: &TempRoot,
    ledger: &TempRoot,
    name: &str,
    text: &str,
    market: MarketId,
) -> (symbols::BootstrapReport, SymbolMaster) {
    let approval =
        stock_migrate::retention::read_approval(&root.join("approval.txt")).expect("approval");
    let mut options = options(root, name, text, market);
    options.apply = true;
    options.lake_root = Some(ledger.path().to_path_buf());
    symbols::run(&options, Some(&approval)).expect("applies")
}

fn id(text: &str) -> CanonicalId {
    CanonicalId::parse(text).expect("canonical id")
}

/// Products are minted **after** the highest id the ledger holds, the stock
/// ids do not move, and every id — stock or product — states its class.
#[test]
fn a_product_document_adds_ids_after_the_stocks_and_states_each_class() {
    let root = TempRoot::new("etp-kr");
    let ledger = TempRoot::new("etp-kr-ledger");
    root.write("approval.txt", "APPROVED-BY-OWNER 2026-10-03\n");

    let (stocks, _) = applied(
        &root,
        &ledger,
        "kis_sector_master.json",
        &kr_stocks(),
        MarketId::Kr,
    );
    assert_eq!(stocks.minted, 3);
    assert_eq!(
        stocks.minted_by_class.get("STOCK"),
        Some(&3),
        "{:?}",
        stocks.minted_by_class
    );

    let (etps, master) = applied(
        &root,
        &ledger,
        "kr_etp_master.json",
        &kr_etps(),
        MarketId::Kr,
    );
    assert_eq!(etps.resumed_after.as_deref(), Some("KR-000000002"));
    let assigned: Vec<(&str, &str, &str)> = etps
        .assignments
        .iter()
        .map(|a| {
            (
                a.symbol.as_str(),
                a.instrument_id.as_str(),
                a.instrument_class.as_str(),
            )
        })
        .collect();
    // Sorted symbol order decides the numbers, after the committed maximum.
    assert_eq!(
        assigned,
        vec![
            ("0000D0", "KR-000000003", "ETF"),
            ("069500", "KR-000000004", "ETF"),
            ("Q500023", "KR-000000005", "ETN"),
        ]
    );
    assert_eq!(
        etps.source_revision,
        "kis_master_mst@20260922#kis_group_ef_en.v1"
    );
    assert_eq!(etps.valid_from_ns, KR_ETP_NS);

    // A stock row, an unknown class and a foreign venue are reported, never
    // minted: the product document cannot hand a share a product's provenance.
    let reasons: Vec<(&str, &str)> = etps
        .skipped
        .iter()
        .map(|entry| (entry.symbol.as_str(), entry.reason.as_str()))
        .collect();
    assert_eq!(reasons.len(), 3, "{reasons:?}");
    assert!(reasons[0].0 == "005930" && reasons[0].1.contains("STOCK"));
    assert!(reasons[1].0 == "123456" && reasons[1].1.contains("ELW"));
    assert!(reasons[2].0 == "SPY" && reasons[2].1.contains("ARCA"));

    // The stock ids did not move.
    let samsung = master.resolve(&ResolveQuery::at_venue(
        "kis",
        Venue::Krx,
        "005930",
        KR_ETP_NS,
    ));
    assert_eq!(
        samsung.instrument().map(CanonicalId::as_str),
        Some("KR-000000002")
    );
    // The product resolves like any listing.
    let kodex = master.resolve(&ResolveQuery::any_venue("kis", "069500", KR_ETP_NS));
    assert_eq!(
        kodex.instrument().map(CanonicalId::as_str),
        Some("KR-000000004")
    );

    // The committed ledger states the class of every id.
    let reloaded = symbols::load_master(ledger.path(), MarketId::Kr).expect("loads");
    assert_eq!(
        reloaded.events().len(),
        12,
        "six ids, a listing and a class each"
    );
    let class_of = |text: &str| reloaded.instrument_classes("kis", &id(text), KR_ETP_NS);
    assert_eq!(class_of("KR-000000002"), vec![InstrumentClass::Stock]);
    assert_eq!(class_of("KR-000000004"), vec![InstrumentClass::Etf]);
    assert_eq!(class_of("KR-000000005"), vec![InstrumentClass::Etn]);

    // A scan over the master that asks for stocks never meets a product.
    let stocks_now = reloaded.instruments_of_class("kis", InstrumentClass::Stock, KR_ETP_NS);
    assert_eq!(
        stocks_now
            .iter()
            .map(CanonicalId::as_str)
            .collect::<Vec<_>>(),
        vec!["KR-000000000", "KR-000000001", "KR-000000002"]
    );
    let funds = reloaded.instruments_of_class("kis", InstrumentClass::Etf, KR_ETP_NS);
    assert_eq!(
        funds.iter().map(CanonicalId::as_str).collect::<Vec<_>>(),
        vec!["KR-000000003", "KR-000000004"]
    );

    // A class code is not a ticker: the resolver never answers with a class
    // record.
    assert_eq!(
        reloaded.resolve(&ResolveQuery::any_venue("kis", "ETF", KR_ETP_NS)),
        Resolution::Unknown
    );

    // Re-running the product document mints nothing and adds nothing.
    let (again, _) = applied(
        &root,
        &ledger,
        "kr_etp_master.json",
        &kr_etps(),
        MarketId::Kr,
    );
    assert_eq!(again.minted, 0);
    assert!(again.classified.is_empty());
    assert_eq!(again.already_classified, 3);
    assert_eq!(again.generation, etps.generation);
}

/// The US directory flags products without splitting fund from note, so the
/// class is `ETP`; the exchange still decides the venue, and a venue the master
/// does not know is a reported skip.
#[test]
fn us_products_take_the_etp_class_and_their_own_venue() {
    let root = TempRoot::new("etp-us");
    let ledger = TempRoot::new("etp-us-ledger");
    root.write("approval.txt", "APPROVED-BY-OWNER 2026-10-03\n");
    applied(
        &root,
        &ledger,
        "us_universe_master.json",
        &us_stocks(),
        MarketId::Us,
    );
    let (etps, master) = applied(
        &root,
        &ledger,
        "us_etp_master.json",
        &us_etps(),
        MarketId::Us,
    );

    let assigned: Vec<(&str, &str, &str, &str)> = etps
        .assignments
        .iter()
        .map(|a| {
            (
                a.symbol.as_str(),
                a.instrument_id.as_str(),
                a.venue.as_str(),
                a.instrument_class.as_str(),
            )
        })
        .collect();
    assert_eq!(
        assigned,
        vec![
            ("QQQ", "US-000000002", "NAS", "ETP"),
            ("SPY", "US-000000003", "ARCA", "ETP"),
        ]
    );
    assert_eq!(etps.skipped.len(), 1);
    assert_eq!(etps.skipped[0].symbol, "IEXE");
    let at = etps.valid_from_ns;
    assert_eq!(
        master
            .resolve(&ResolveQuery::any_venue("kis", "SPY", at))
            .instrument()
            .map(CanonicalId::as_str),
        Some("US-000000003")
    );
    assert_eq!(
        master.instruments_of_class("kis", InstrumentClass::Stock, at),
        vec![id("US-000000000"), id("US-000000001")]
    );
}

/// The same documents over the same ledger give the same ids, byte for byte.
#[test]
fn the_product_bootstrap_is_deterministic() {
    let root = TempRoot::new("etp-determinism");
    let ledger = TempRoot::new("etp-determinism-ledger");
    root.write("approval.txt", "APPROVED-BY-OWNER 2026-10-03\n");
    applied(
        &root,
        &ledger,
        "kis_sector_master.json",
        &kr_stocks(),
        MarketId::Kr,
    );
    let mut dry = options(&root, "kr_etp_master.json", &kr_etps(), MarketId::Kr);
    dry.lake_root = Some(ledger.path().to_path_buf());
    let (first, _) = symbols::run(&dry, None).expect("dry run");
    let (second, _) = symbols::run(&dry, None).expect("dry run");
    assert!(first.dry_run);
    assert_eq!(
        serde_json::to_string(&first).expect("serializes"),
        serde_json::to_string(&second).expect("serializes")
    );
    // The dry run wrote nothing: the ledger still holds the stocks only.
    let reloaded = symbols::load_master(ledger.path(), MarketId::Kr).expect("loads");
    assert_eq!(reloaded.events().len(), 6);
}

/// Ids minted before classes existed get their class from the next stock
/// document, from the start of their earliest listing window, and keep their
/// numbers; a second run finds them classified.
#[test]
fn ids_from_before_classes_are_classified_without_moving() {
    let root = TempRoot::new("etp-legacy");
    let ledger = TempRoot::new("etp-legacy-ledger");
    root.write("approval.txt", "APPROVED-BY-OWNER 2026-10-03\n");

    // The 2026-10-03 ledger: `LISTED` windows only, one of them reopened at its
    // listing date by a later correction.
    let listed = |event_id: &str, instrument: &str, symbol: &str| {
        ListingEvent::new(NewListingEvent {
            event_id: event_id.to_string(),
            revision: 0,
            kind: EventKind::Listed,
            instrument: id(instrument),
            provider_id: "kis".to_string(),
            alias: Alias::Venue {
                venue: Venue::Krx,
                provider_symbol: symbol.to_string(),
            },
            valid_from_ns: KR_STOCK_NS,
            valid_to_ns: None,
            source_id: "universe-bootstrap".to_string(),
            source_revision: "kis_sector_master@20260921".to_string(),
            occurred_at_ns: KR_STOCK_NS,
            available_at_ns: KR_STOCK_NS,
            ingested_at_ns: KR_STOCK_NS,
            supersedes: None,
        })
        .expect("event")
    };
    let listing_day = 1_000_000_000_000_000_000; // 2001-09-09
    let corrected = ListingEvent::new(NewListingEvent {
        event_id: "listing-date:KR:x:005930".to_string(),
        revision: 1,
        kind: EventKind::MappingCorrected,
        instrument: id("KR-000000002"),
        provider_id: "kis".to_string(),
        alias: Alias::Venue {
            venue: Venue::Krx,
            provider_symbol: "005930".to_string(),
        },
        valid_from_ns: listing_day,
        valid_to_ns: None,
        source_id: "krx".to_string(),
        source_revision: "x".to_string(),
        occurred_at_ns: listing_day,
        available_at_ns: KR_STOCK_NS + 1,
        ingested_at_ns: KR_STOCK_NS + 1,
        supersedes: Some("bootstrap:KR:kis_sector_master@20260921:005930".to_string()),
    })
    .expect("event");
    let events = vec![
        listed(
            "bootstrap:KR:kis_sector_master@20260921:000020",
            "KR-000000000",
            "000020",
        ),
        listed(
            "bootstrap:KR:kis_sector_master@20260921:000250",
            "KR-000000001",
            "000250",
        ),
        listed(
            "bootstrap:KR:kis_sector_master@20260921:005930",
            "KR-000000002",
            "005930",
        ),
        corrected,
    ];
    arrow_io::commit(&CommitLedger {
        root: ledger.path(),
        market: MarketId::Kr,
        period: "2026",
        events: &events,
        writer_id: "stock-migrate",
        source_revisions: &["id-scheme:canonical".to_string()],
        expected_prev: 0,
    })
    .expect("legacy ledger commits");

    // The next day's stock document: same securities, a later instant.
    let next = kr_stocks()
        .replace(
            "2026-09-20T15:04:00.562137+00:00",
            "2026-09-21T22:40:00+00:00",
        )
        .replace("20260921", "20260922");
    let (report, master) = applied(&root, &ledger, "kis_next.json", &next, MarketId::Kr);
    assert_eq!(report.minted, 0, "every ticker already has its id");
    let classified: Vec<(&str, &str, i64)> = report
        .classified
        .iter()
        .map(|c| (c.symbol.as_str(), c.instrument_id.as_str(), c.valid_from_ns))
        .collect();
    assert_eq!(
        classified,
        vec![
            ("000020", "KR-000000000", KR_STOCK_NS),
            ("000250", "KR-000000001", KR_STOCK_NS),
            // From the reopened window, not from the snapshot that named it.
            ("005930", "KR-000000002", listing_day),
        ]
    );
    assert_eq!(report.classified_by_class.get("STOCK"), Some(&3));
    assert_eq!(
        master.instrument_classes("kis", &id("KR-000000002"), listing_day),
        vec![InstrumentClass::Stock]
    );

    let (again, _) = applied(&root, &ledger, "kis_next.json", &next, MarketId::Kr);
    assert!(again.classified.is_empty());
    assert_eq!(again.already_classified, 3);
    assert_eq!(again.generation, report.generation);
}

/// A document fetched before the newest committed event would put its events
/// inside committed history; the run refuses before anything is written, dry
/// run included.
#[test]
fn a_document_older_than_the_ledger_is_refused() {
    let root = TempRoot::new("etp-stale");
    let ledger = TempRoot::new("etp-stale-ledger");
    root.write("approval.txt", "APPROVED-BY-OWNER 2026-10-03\n");
    applied(
        &root,
        &ledger,
        "kr_etp_master.json",
        &kr_etps(),
        MarketId::Kr,
    );

    // The stock document is older than the committed product events.
    let mut dry = options(&root, "kis_sector_master.json", &kr_stocks(), MarketId::Kr);
    dry.lake_root = Some(ledger.path().to_path_buf());
    let err = symbols::run(&dry, None).expect_err("an older document is refused");
    assert!(err.to_string().contains("refetch"), "{err}");
}

/// A product document for the other market, or with a changed shape, is a
/// loud refusal.
#[test]
fn a_mismatched_product_document_is_refused() {
    let root = TempRoot::new("etp-refuse");
    let cross = options(&root, "kr_etp_master.json", &kr_etps(), MarketId::Us);
    assert!(symbols::run(&cross, None).is_err());

    let extra = kr_etps().replace(
        "\"market\": \"KR\",",
        "\"market\": \"KR\",\n  \"extra\": 1,",
    );
    let extra = options(&root, "extra.json", &extra, MarketId::Kr);
    assert!(symbols::run(&extra, None).is_err());
}

/// The KR listed vehicles that are neither an ordinary share nor a product
/// wrapper (KIS master groups `RT`/`IF`/`DR`/`FS`/`MF`, lead 46 2026-10-13)
/// ride the same document: an id the board history minted without a class
/// gets its `CLASSIFIED` record alone, from its earliest window, and keeps its
/// number; an unmapped one is minted with its class.
#[test]
fn kr_listed_vehicles_state_their_class_from_the_kis_group() {
    let root = TempRoot::new("etp-vehicles");
    let ledger = TempRoot::new("etp-vehicles-ledger");
    root.write("approval.txt", "APPROVED-BY-OWNER 2026-10-03\n");

    // A REIT the board history minted with no class (KRX group 부동산투자회사).
    let reit = ListingEvent::new(NewListingEvent {
        event_id: "history:KR:293940".to_string(),
        revision: 0,
        kind: EventKind::Listed,
        instrument: id("KR-000000000"),
        provider_id: "kis".to_string(),
        alias: Alias::Venue {
            venue: Venue::Krx,
            provider_symbol: "293940".to_string(),
        },
        valid_from_ns: KR_STOCK_NS,
        valid_to_ns: None,
        source_id: "krx-board-appearance".to_string(),
        source_revision: "x".to_string(),
        occurred_at_ns: KR_STOCK_NS,
        available_at_ns: KR_STOCK_NS,
        ingested_at_ns: KR_STOCK_NS,
        supersedes: None,
    })
    .expect("event");
    arrow_io::commit(&CommitLedger {
        root: ledger.path(),
        market: MarketId::Kr,
        period: "2026",
        events: &[reit],
        writer_id: "stock-migrate",
        source_revisions: &["id-scheme:canonical".to_string()],
        expected_prev: 0,
    })
    .expect("history ledger commits");

    let document = r#"{
  "schema_version": "etp_universe.v1",
  "market": "KR",
  "source": "kis_master_mst",
  "source_date": "20260922",
  "filter_revision": "kis_group_ef_en_rt_if_dr_fs_mf.v1",
  "fetched_at_utc": "2026-09-21T22:40:00+00:00",
  "counts": {"raw": 5, "kept": 5},
  "symbols": [
    {"symbol": "088980", "name": "맥쿼리인프라", "exchange": "KOSPI", "instrument_class": "INFRA_FUND"},
    {"symbol": "094800", "name": "맵스리얼티", "exchange": "KOSPI", "instrument_class": "INVESTMENT_COMPANY"},
    {"symbol": "293940", "name": "신한알파리츠", "exchange": "KOSPI", "instrument_class": "REIT"},
    {"symbol": "900110", "name": "딥커머스", "exchange": "KOSDAQ", "instrument_class": "FOREIGN_SHARE"},
    {"symbol": "950130", "name": "엑세스바이오", "exchange": "KOSDAQ", "instrument_class": "DR"}
  ]
}
"#;
    let (report, master) = applied(&root, &ledger, "kr_etp_master.json", document, MarketId::Kr);
    assert_eq!(report.resumed_after.as_deref(), Some("KR-000000000"));
    let assigned: Vec<(&str, &str, &str)> = report
        .assignments
        .iter()
        .map(|a| {
            (
                a.symbol.as_str(),
                a.instrument_id.as_str(),
                a.instrument_class.as_str(),
            )
        })
        .collect();
    assert_eq!(
        assigned,
        vec![
            ("088980", "KR-000000001", "INFRA_FUND"),
            ("094800", "KR-000000002", "INVESTMENT_COMPANY"),
            ("900110", "KR-000000003", "FOREIGN_SHARE"),
            ("950130", "KR-000000004", "DR"),
        ]
    );
    let classified: Vec<(&str, &str, &str, i64)> = report
        .classified
        .iter()
        .map(|c| {
            (
                c.symbol.as_str(),
                c.instrument_id.as_str(),
                c.instrument_class.as_str(),
                c.valid_from_ns,
            )
        })
        .collect();
    assert_eq!(
        classified,
        vec![("293940", "KR-000000000", "REIT", KR_STOCK_NS)]
    );

    let class_of = |text: &str| master.instrument_classes("kis", &id(text), KR_ETP_NS);
    assert_eq!(class_of("KR-000000000"), vec![InstrumentClass::Reit]);
    assert_eq!(class_of("KR-000000001"), vec![InstrumentClass::InfraFund]);
    assert_eq!(
        class_of("KR-000000002"),
        vec![InstrumentClass::InvestmentCompany]
    );
    assert_eq!(
        class_of("KR-000000003"),
        vec![InstrumentClass::ForeignShare]
    );
    assert_eq!(
        class_of("KR-000000004"),
        vec![InstrumentClass::DepositaryReceipt]
    );
    // None of them is a stock to a scan over the master.
    assert!(
        master
            .instruments_of_class("kis", InstrumentClass::Stock, KR_ETP_NS)
            .is_empty()
    );
}
