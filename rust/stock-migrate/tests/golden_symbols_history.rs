//! Golden: `symbols history` — every security the KR daily board printed gets
//! an id and its listed windows (IN-0086 PIT universe).
//!
//! A synthetic lake: three months of 2012 KR D1 with a whole-board coverage
//! marker on every session, a ledger bootstrapped from a 2026 universe, and a
//! `kr_listing_history.v1` document of month-start base-info snapshots.
//!
//! | code   | board presence                     | document                     | expected |
//! |--------|------------------------------------|------------------------------|----------|
//! | 005930 | every session                      | ISIN, listed 1975-06-11      | existing id reopened at 1975-06-11 |
//! | 035720 | every session                      | (none)                       | existing id reopened at the first session |
//! | 015760 | Jan, then Mar (Feb absent)         | Jan ISIN A, Mar ISIN B       | two ids — the code was reused |
//! | 222220 | Jan 2–13, then Mar                 | one ISIN in Jan and Mar      | one id, `LISTED`+`DELISTED`, `RELISTED` |
//! | 111110 | Jan 2–20, halted (NO_TRADE) 9–10   | ISIN, 주권                    | delisted id, class `STOCK` to its delisting |
//! | 330590 | every session                      | ISIN, 부동산투자회사           | listed id, class unstated |
//! | KOSPI  | index rows                         | —                            | not a board code |

mod common;

use std::sync::Arc;

use arrow::array::{Int64Array, RecordBatch, StringArray, UInt8Array, UInt32Array};
use chrono::{Datelike, NaiveDate, Weekday};
use common::TempRoot;
use stock_domain::arrow_schema::{Timeframe, bars_schema};
use stock_domain::market::MarketId;
use stock_lake::commit::{CommitRequest, commit_partition};
use stock_migrate::MigrateError;
use stock_migrate::history::{self, HistoryOptions};
use stock_migrate::symbols::{self, BootstrapOptions};
use stock_symbol::CanonicalId;
use stock_symbol::class::InstrumentClass;
use stock_symbol::event::EventKind;
use stock_symbol::resolver::{Resolution, ResolveQuery, Resolver};
use stock_symbol::venue::Venue;

const KST_S: i64 = 9 * 3_600;

fn universe() -> &'static str {
    r#"{
  "version": 1,
  "fetched_at_utc": "2026-09-20T15:04:00.562137+00:00",
  "asof": "20260921",
  "markets": {
    "KOSPI": {"005930": ["삼성전자", "ST", "0013", "0000", "0000"]},
    "KOSDAQ": {"035720": ["카카오", "ST", "1009", "1024", "0000"]}
  }
}
"#
}

fn doc(fetched: &str) -> String {
    format!(
        r#"{{
  "schema_version": "kr_listing_history.v1",
  "market": "KR",
  "source_id": "krx_openapi:isu_base_info",
  "source_revision": "2026-10-04:feedfacecafe0001",
  "fetched_at_utc": "{fetched}",
  "snapshots": ["2012-01-02", "2012-02-01", "2012-03-01"],
  "observations": [
    {{"isin": "KR7005930003", "symbol": "005930", "name": "삼성전자", "boards": ["KOSPI"], "list_date": "1975-06-11",
      "security_group": "주권", "share_kind": "보통주", "first_snapshot": "2012-01-02", "last_snapshot": "2012-03-01", "snapshots_seen": 3}},
    {{"isin": "KR7015760002", "symbol": "015760", "name": "옛회사", "boards": ["KOSPI"], "list_date": "1989-08-25",
      "security_group": "주권", "share_kind": "보통주", "first_snapshot": "2012-01-02", "last_snapshot": "2012-01-02", "snapshots_seen": 1}},
    {{"isin": "KR7015760101", "symbol": "015760", "name": "새회사", "boards": ["KOSPI"], "list_date": "2012-03-01",
      "security_group": "주권", "share_kind": "보통주", "first_snapshot": "2012-03-01", "last_snapshot": "2012-03-01", "snapshots_seen": 1}},
    {{"isin": "KR7111110001", "symbol": "111110", "name": "폐지사", "boards": ["KOSDAQ"], "list_date": "2005-05-05",
      "security_group": "주권", "share_kind": "보통주", "first_snapshot": "2012-01-02", "last_snapshot": "2012-01-02", "snapshots_seen": 1}},
    {{"isin": "KR7222220001", "symbol": "222220", "name": "재상장사", "boards": ["KOSDAQ"], "list_date": "2008-08-08",
      "security_group": "주권", "share_kind": "보통주", "first_snapshot": "2012-01-02", "last_snapshot": "2012-03-01", "snapshots_seen": 2}},
    {{"isin": "KR7330590007", "symbol": "330590", "name": "리츠", "boards": ["KOSPI"], "list_date": "2011-10-30",
      "security_group": "부동산투자회사", "share_kind": "보통주", "first_snapshot": "2012-01-02", "last_snapshot": "2012-03-01", "snapshots_seen": 3}}
  ],
  "skipped": [],
  "source_revisions": []
}}
"#
    )
}

fn day(y: i32, m: u32, d: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(y, m, d).unwrap()
}

/// 00:00 KST of `date`, UTC ns.
fn kst_midnight(date: NaiveDate) -> i64 {
    (date.and_hms_opt(0, 0, 0).unwrap().and_utc().timestamp() - KST_S) * 1_000_000_000
}

/// The 09:00 KST open of `date` (the D1 bar label), UTC ns.
fn open_ns(date: NaiveDate) -> i64 {
    kst_midnight(date) + KST_S * 1_000_000_000
}

/// Weekdays of Jan–Mar 2012: the synthetic sessions.
fn sessions() -> Vec<NaiveDate> {
    let mut out = Vec::new();
    let mut d = day(2012, 1, 2);
    while d <= day(2012, 3, 30) {
        if !matches!(d.weekday(), Weekday::Sat | Weekday::Sun) {
            out.push(d);
        }
        d = d.succ_opt().unwrap();
    }
    out
}

/// Whether `code` is on the board (bar or NO_TRADE) on `date`, and whether it
/// traded.
fn presence(code: &str, d: NaiveDate) -> Option<bool> {
    let (jan, mar) = (d.month() == 1, d.month() == 3);
    match code {
        "005930" | "035720" | "330590" => Some(true),
        "015760" => (jan || mar).then_some(true),
        "222220" => (d <= day(2012, 1, 13) || mar).then_some(true),
        "111110" if d <= day(2012, 1, 20) => Some(!(d == day(2012, 1, 9) || d == day(2012, 1, 10))),
        _ => None,
    }
}

const CODES: [&str; 6] = ["005930", "035720", "015760", "222220", "111110", "330590"];

fn commit_month(lake: &TempRoot, month: u32) {
    let days: Vec<NaiveDate> = sessions()
        .into_iter()
        .filter(|d| d.month() == month)
        .collect();
    let mut ids = Vec::new();
    let mut ts = Vec::new();
    let mut sources = Vec::new();
    let mut lineage = vec!["id-scheme:raw".to_string()];
    for d in &days {
        lineage.push(format!(
            "coverage:D1:{}:krx_openapi:ALL",
            d.format("%Y-%m-%d")
        ));
        for code in CODES {
            match presence(code, *d) {
                Some(true) => {
                    ids.push(code.to_string());
                    ts.push(open_ns(*d));
                    sources.push("krx_openapi".to_string());
                }
                Some(false) => lineage.push(format!(
                    "bar-status:D1:{}:NO_TRADE:{code}",
                    d.format("%Y-%m-%d")
                )),
                None => {}
            }
        }
        ids.push("KOSPI".to_string());
        ts.push(open_ns(*d));
        sources.push("kis_index_daily".to_string());
    }
    let n = ids.len();
    let price = Int64Array::from(vec![10_000_i64; n]);
    let batch = RecordBatch::try_new(
        Arc::new(bars_schema(Timeframe::D1)),
        vec![
            Arc::new(StringArray::from(ids)),
            Arc::new(StringArray::from(vec!["KR"; n])),
            Arc::new(Int64Array::from(ts.clone())),
            Arc::new(price.clone()),
            Arc::new(price.clone()),
            Arc::new(price.clone()),
            Arc::new(price),
            Arc::new(UInt8Array::from(vec![0_u8; n])),
            Arc::new(Int64Array::from(vec![100_i64; n])),
            Arc::new(Int64Array::from(vec![Some(1_000_000_i64); n])),
            Arc::new(Int64Array::from(
                ts.iter()
                    .map(|t| t + 8 * 3_600 * 1_000_000_000)
                    .collect::<Vec<_>>(),
            )),
            Arc::new(StringArray::from(vec!["HEALTHY"; n])),
            Arc::new(StringArray::from(sources)),
            Arc::new(UInt32Array::from(vec![0_u32; n])),
        ],
    )
    .expect("batch");
    let partition = format!("market=KR/tf=D1/period=2012-{month:02}");
    commit_partition(&CommitRequest {
        root: lake.path(),
        dataset: "bars",
        partition: &partition,
        batches: std::slice::from_ref(&batch),
        schema_version: "bars.v1",
        key_columns: &["instrument_id", "ts_ns", "revision"],
        expected_prev: 0,
        writer_id: "test",
        source_revisions: &lineage,
        heartbeat_rows: None,
    })
    .expect("commit bars");
}

struct Fixture {
    root: TempRoot,
    lake: TempRoot,
    approval: stock_migrate::retention::ApprovalToken,
}

fn fixture(tag: &str) -> Fixture {
    let root = TempRoot::new(tag);
    let lake = TempRoot::new(&format!("{tag}-lake"));
    root.write("kis_sector_master.json", universe());
    root.write("history.json", &doc("2026-10-04T03:00:00+00:00"));
    root.write("approval.txt", "APPROVED-BY-OWNER 2026-10-04\n");
    let approval =
        stock_migrate::retention::read_approval(&root.join("approval.txt")).expect("approval");
    let mut boot = BootstrapOptions::new(&root.join("kis_sector_master.json"), MarketId::Kr);
    boot.apply = true;
    boot.lake_root = Some(lake.path().to_path_buf());
    symbols::run(&boot, Some(&approval)).expect("bootstrap");
    for month in 1..=3 {
        commit_month(&lake, month);
    }
    Fixture {
        root,
        lake,
        approval,
    }
}

fn options(f: &Fixture, with_doc: bool, apply: bool) -> HistoryOptions {
    HistoryOptions {
        market: MarketId::Kr,
        provider_id: "kis".to_string(),
        lake_root: f.lake.path().to_path_buf(),
        listing_history: with_doc.then(|| f.root.join("history.json")),
        observed_at_ns: (!with_doc).then_some(1_791_082_800_000_000_000),
        apply,
    }
}

fn resolve(master: &impl Resolver, code: &str, at: NaiveDate) -> Option<CanonicalId> {
    let query = ResolveQuery::at_venue("kis", Venue::Krx, code, open_ns(at));
    match master.resolve(&query) {
        Resolution::Resolved { instrument, .. } => Some(instrument),
        Resolution::Unknown => None,
        other => panic!("{code} at {at}: {other:?}"),
    }
}

#[test]
fn with_the_listing_history_every_board_security_gets_its_windows() {
    let f = fixture("history-doc");
    let before = symbols::load_master(f.lake.path(), MarketId::Kr).unwrap();
    let samsung = resolve(&before, "005930", day(2026, 10, 1)).unwrap();
    assert_eq!(
        resolve(&before, "005930", day(2012, 1, 3)),
        None,
        "bootstrap window is 2026"
    );

    let dry = history::run(&options(&f, true, false), None).expect("dry run");
    assert!(dry.dry_run && dry.generation.is_none());
    assert_eq!(dry.codes, 6);
    assert_eq!(
        dry.not_board_codes.get("KOSPI"),
        Some(&(sessions().len() as u64))
    );
    assert_eq!(dry.minted, 5, "{:#?}", dry.assignments);
    assert_eq!(dry.extensions.len(), 2);
    // The bootstrap stated each id's class from its snapshot window; the class
    // moves back with the listing.
    assert!(
        dry.extensions.iter().all(|e| e.class_reopened),
        "{:?}",
        dry.extensions
    );
    assert_eq!(dry.minted_by_class.get("STOCK"), Some(&4));
    assert_eq!(dry.minted_by_class.get("UNSTATED"), Some(&1));
    assert!(dry.skipped.is_empty(), "{:?}", dry.skipped);
    let reuse: Vec<_> = dry
        .code_reuse
        .iter()
        .map(|r| (r.symbol.as_str(), r.basis.as_str()))
        .collect();
    assert_eq!(reuse, vec![("015760", "ISIN")]);
    let relisted = dry
        .assignments
        .iter()
        .find(|a| a.symbol == "222220")
        .unwrap();
    assert_eq!(
        relisted
            .windows
            .iter()
            .map(|w| w.kind.as_str())
            .collect::<Vec<_>>(),
        vec!["LISTED", "RELISTED"]
    );
    // Start-censored + document = the listing date; the board's first day otherwise.
    let censored = relisted.windows[0].clone();
    assert!(censored.opened_at_listing_date);
    assert_eq!(censored.valid_from_ns, kst_midnight(day(2008, 8, 8)));
    assert_eq!(
        relisted.windows[1].valid_from_ns,
        kst_midnight(day(2012, 3, 1))
    );
    let gone = dry
        .assignments
        .iter()
        .find(|a| a.symbol == "111110")
        .unwrap();
    assert_eq!(
        gone.windows[0].valid_to_ns,
        Some(kst_midnight(day(2012, 1, 21)))
    );
    // Nothing written by the dry run.
    let still = symbols::load_master(f.lake.path(), MarketId::Kr).unwrap();
    assert_eq!(still.events().len(), before.events().len());

    let applied = history::run(&options(&f, true, true), Some(&f.approval)).expect("apply");
    assert_eq!(applied.generation, Some(2));
    let master = symbols::load_master(f.lake.path(), MarketId::Kr).unwrap();

    // The existing id now reaches back to its listing date; the id did not change.
    assert_eq!(
        resolve(&master, "005930", day(2012, 1, 3)),
        Some(samsung.clone())
    );
    assert_eq!(
        resolve(&master, "005930", day(1980, 1, 3)),
        Some(samsung.clone())
    );
    assert_eq!(
        master.instrument_classes("kis", &samsung, open_ns(day(1980, 1, 3))),
        vec![InstrumentClass::Stock]
    );
    // Kakao has no document row: reopened at its first board session only.
    assert!(resolve(&master, "035720", day(2012, 1, 2)).is_some());
    assert_eq!(resolve(&master, "035720", day(2011, 12, 30)), None);

    // Ticker reuse: two securities, two ids, nothing in between.
    let old = resolve(&master, "015760", day(2012, 1, 10)).unwrap();
    let new = resolve(&master, "015760", day(2012, 3, 10)).unwrap();
    assert_ne!(old, new);
    assert_eq!(resolve(&master, "015760", day(2012, 2, 15)), None);

    // Delisted, relisted, halted days inside a window.
    let delisted = resolve(&master, "111110", day(2012, 1, 9)).unwrap();
    assert_eq!(resolve(&master, "111110", day(2012, 1, 23)), None);
    let relist = resolve(&master, "222220", day(2012, 1, 5)).unwrap();
    assert_eq!(resolve(&master, "222220", day(2012, 2, 10)), None);
    assert_eq!(resolve(&master, "222220", day(2012, 3, 5)), Some(relist));

    // Class: stated by the document's security group, closed at the delisting.
    assert_eq!(
        master.instrument_classes("kis", &delisted, open_ns(day(2012, 1, 9))),
        vec![InstrumentClass::Stock]
    );
    assert!(
        master
            .instrument_classes("kis", &delisted, open_ns(day(2012, 2, 1)))
            .is_empty()
    );
    let reit = resolve(&master, "330590", day(2012, 1, 9)).unwrap();
    assert!(
        master
            .instrument_classes("kis", &reit, open_ns(day(2012, 1, 9)))
            .is_empty()
    );
    assert!(
        master
            .events()
            .iter()
            .any(|e| e.kind() == EventKind::Delisted && e.instrument() == &delisted)
    );

    // A rerun of the same evidence adds nothing.
    let again = history::run(&options(&f, true, true), Some(&f.approval)).expect("rerun");
    assert_eq!((again.events, again.minted, again.generation), (0, 0, None));
    assert_eq!(again.already_mapped_runs, again.runs);
}

#[test]
fn without_the_document_runs_are_split_and_no_class_is_stated() {
    let f = fixture("history-board-only");
    let report = history::run(&options(&f, false, false), None).expect("dry run");
    // 015760 ×2, 222220 ×2 (nothing joins its two runs), 111110, 330590.
    assert_eq!(report.minted, 6);
    assert_eq!(report.minted_by_class.get("UNSTATED"), Some(&6));
    // 222220's two runs are two ids without an ISIN to join them.
    let reuse: Vec<_> = report
        .code_reuse
        .iter()
        .map(|r| (r.symbol.as_str(), r.basis.as_str()))
        .collect();
    assert_eq!(
        reuse,
        vec![("015760", "NO_IDENTITY"), ("222220", "NO_IDENTITY")]
    );
    let samsung = report
        .extensions
        .iter()
        .find(|e| e.symbol == "005930")
        .unwrap();
    assert_eq!(samsung.valid_from_ns, kst_midnight(day(2012, 1, 2)));
}

#[test]
fn instants_and_markets_are_refused_before_anything_is_read() {
    let f = fixture("history-refusals");
    let mut both = options(&f, true, false);
    both.observed_at_ns = Some(1_791_082_800_000_000_000);
    assert!(matches!(
        history::run(&both, None),
        Err(MigrateError::InvalidArgument { .. })
    ));
    let mut neither = options(&f, false, false);
    neither.observed_at_ns = None;
    assert!(matches!(
        history::run(&neither, None),
        Err(MigrateError::InvalidArgument { .. })
    ));
    let mut us = options(&f, false, false);
    us.market = MarketId::Us;
    assert!(matches!(
        history::run(&us, None),
        Err(MigrateError::InvalidArgument { .. })
    ));
    // Observed before the newest committed event: the events would land inside
    // committed history.
    let mut stale = options(&f, false, false);
    stale.observed_at_ns = Some(1_789_000_000_000_000_000);
    assert!(history::run(&stale, None).is_err());
    // Apply without the ISIN evidence: refused (ids minted that way could never
    // be joined later).
    assert!(matches!(
        history::run(&options(&f, false, true), Some(&f.approval)),
        Err(MigrateError::InvalidArgument { .. })
    ));
    // Apply without the approval file.
    assert!(matches!(
        history::run(&options(&f, true, true), None),
        Err(MigrateError::ApprovalRefused { .. })
    ));
}
