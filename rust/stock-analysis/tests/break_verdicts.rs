//! Fact-checked break verdicts as a view input (owner decision 2026-10-10,
//! `stock_data::adjust::view` "Remaining breaks"):
//!
//! * **the verification queue** — `adjust_check::measure` lists a US break no factor explains
//!   and no verdict covers as pending (with its volume and traded-value multiples, priority
//!   only), counts a `REAL_MOVE` one as explained and a `DATA_ERROR` one as a remaining cut,
//!   and `write_pending_parquet` writes the queue highest multiple first;
//! * **through the lake** — a `break_verdicts.v1` row reaches a lane no corporate-action row
//!   reaches (the symbol master's ticker windows of the verdict's id), the ledger key moves
//!   with the dataset's generation so the shared cache reads it again, and the lane's view is
//!   pending before the check and continuous (or cut, for a data error) after it.

use std::path::PathBuf;

use stock_analysis::adjust_check::{MeasureInputs, measure, write_pending_parquet};
use stock_analysis::bars::{BarsLoad, RawBar};
use stock_analysis::price_basis::{self, BasisCache};
use stock_data::adjust::{
    AsOf, BreakVerdict, BreakVerdictKind, CutReason, FlagReason, ReplayMode, ResolveConfig,
};
use stock_data::bar::Bar;
use stock_domain::canonical::{BreakVerdictRow, break_verdict_id, break_verdicts_batch};
use stock_domain::market::MarketId;
use stock_domain::numeric::Price;
use stock_lake::commit::{CommitRequest, commit_partition};

const DAY_NS: i64 = 86_400_000_000_000;
const HOUR_NS: i64 = 3_600_000_000_000;
/// 2026-01-05 (a Monday) as days since 1970-01-01.
const START: i64 = 20_458;

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> TempDir {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let path = std::env::temp_dir().join(format!("sa-bv-{tag}-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&path).expect("temp dir");
        TempDir(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// `n` US weekdays labelled 15:00 UTC (a New York morning — the session's own date); from
/// `drop_at` on every price is 0.45× (a −55 % day nothing in the ledger explains), and the
/// volume of that day is 10×.
fn walk(n: usize, drop_at: Option<usize>) -> Vec<RawBar> {
    let mut out = Vec::with_capacity(n);
    let mut day = START;
    for i in 0..n {
        while (day + 3).rem_euclid(7) >= 5 {
            day += 1;
        }
        let base = 10_000 + i64::try_from(i % 7).expect("small") * 10;
        let (num, den) = if drop_at.is_some_and(|at| i >= at) {
            (45, 100)
        } else {
            (1, 1)
        };
        let close = base * num / den;
        out.push(RawBar {
            ts_ns: day * DAY_NS + 15 * HOUR_NS,
            open: close,
            high: close + 20,
            low: close - 20,
            close,
            volume: if drop_at == Some(i) { 10_000 } else { 1_000 },
            official_value: None,
            available_ns: day * DAY_NS + 23 * HOUR_NS,
            revision: 1,
            scale: 2,
            source: 0,
        });
        day += 1;
    }
    out
}

fn session(bars: &[RawBar], index: usize) -> i32 {
    i32::try_from(bars[index].ts_ns / DAY_NS).expect("date32")
}

fn verdict(id: &str, day: i32, kind: BreakVerdictKind, at: i64) -> BreakVerdict {
    BreakVerdict {
        verdict_id: format!("US:{id}:{day}:r0"),
        instrument_id: id.to_string(),
        ticker: String::new(), // not an IDENTITY_CHANGE: the lane filter does not read it
        session_date: day,
        kind,
        available_at_ns: at,
        ingested_at_ns: at,
        revision: 0,
    }
}

#[test]
fn the_queue_lists_only_the_us_breaks_no_verdict_covers() {
    let pending = walk(60, Some(40));
    let real = walk(60, Some(30));
    let error = walk(60, Some(20));
    let checked_at = (START + 200) * DAY_NS;
    let verdicts = vec![
        verdict(
            "US-000000002",
            session(&real, 30),
            BreakVerdictKind::RealMove,
            checked_at,
        ),
        verdict(
            "US-000000003",
            session(&error, 20),
            BreakVerdictKind::DataError,
            checked_at,
        ),
    ];
    let mut load = BarsLoad {
        sources: vec!["kis_overseas_dailyprice".to_string()],
        ..BarsLoad::default()
    };
    for (symbol, bars) in [("AAA", pending), ("BBB", real), ("CCC", error)] {
        load.series.insert(symbol.to_string(), bars);
    }
    let instrument_of = |symbol: &str, _at: i64| -> Option<String> {
        match symbol {
            "AAA" => Some("US-000000001".to_string()),
            "BBB" => Some("US-000000002".to_string()),
            "CCC" => Some("US-000000003".to_string()),
            _ => None,
        }
    };
    let raw_print = |_source: &str| Some(false);
    let report = measure(
        &load,
        &MeasureInputs {
            market: MarketId::Us,
            migrated: &raw_print,
            instrument_of: &instrument_of,
            actions: &[],
            verdicts: &verdicts,
            as_of: AsOf {
                at_ns: checked_at,
                market_date: i32::try_from(START + 200).expect("date"),
                mode: ReplayMode::Delivery,
            },
            config: ResolveConfig::default(),
            sample_limit: 5,
        },
    )
    .expect("measure");

    assert_eq!(report.stored_breaks.total, 3);
    // REAL_MOVE: continuous, explained by its verdict.
    assert_eq!(report.explained.total, 1);
    assert_eq!(report.verdicts_applied.get("REAL_MOVE"), Some(&1));
    // DATA_ERROR: the one remaining cut.
    assert_eq!(
        report.remaining_by_reason.get("VERIFIED_DATA_ERROR"),
        Some(&1),
        "{:?}",
        report.remaining_by_reason
    );
    assert!(!report.remaining_by_reason.contains_key("UNEXPLAINED_BREAK"));
    // The unchecked one: flagged, queued, never cut.
    assert_eq!(
        report.flagged_by_reason.get("PENDING_VERIFICATION"),
        Some(&1)
    );
    assert_eq!(report.pending.len(), 1);
    let queued = &report.pending[0];
    assert_eq!(queued.symbol, "AAA");
    assert_eq!(queued.instrument_id.as_deref(), Some("US-000000001"));
    assert_eq!(queued.session, i32::try_from(START).expect("d") + 56);
    assert!((queued.close_ratio - 0.45).abs() < 0.01, "{queued:?}");
    assert_eq!(queued.prev_source, "kis_overseas_dailyprice");
    assert!((queued.vol_x20.expect("multiple") - 10.0).abs() < 1e-9);
    assert!(queued.tv_x20.expect("multiple") > 4.0);

    // The queue file: one row, priority 1, the session as a date.
    let dir = TempDir::new("queue");
    let path = dir.0.join("US.pending.parquet");
    write_pending_parquet(&report.pending, "US", &report.as_of_date, &path).expect("write");
    let file = std::fs::File::open(&path).expect("queue file");
    let reader = parquet::arrow::arrow_reader::ParquetRecordBatchReaderBuilder::try_new(file)
        .expect("parquet")
        .build()
        .expect("reader");
    let rows: usize = reader.map(|batch| batch.expect("batch").num_rows()).sum();
    assert_eq!(rows, 1);
    assert!(!path.with_extension("parquet.tmp").exists());
}

fn kernel(raw: &[RawBar]) -> (Vec<Bar>, Vec<i32>) {
    raw.iter()
        .map(|b| {
            let p = |v: i64| Price::new(v, b.scale).expect("price");
            (
                Bar::new(
                    b.ts_ns,
                    p(b.open),
                    p(b.high),
                    p(b.low),
                    p(b.close),
                    b.volume,
                )
                .expect("bar"),
                i32::try_from(b.ts_ns / DAY_NS).expect("date32"),
            )
        })
        .unzip()
}

fn row<'a>(
    id: &'a str,
    instrument: &'a str,
    day: i32,
    verdict: &'a str,
    checked: i64,
    revision: u32,
    supersedes: Option<&'a str>,
) -> BreakVerdictRow<'a> {
    BreakVerdictRow {
        verdict_id: id,
        market: "US",
        instrument_id: instrument,
        ticker: "ABVX",
        id_resolved_at: "SESSION",
        session_date: day,
        verdict,
        evidence_url: "https://example.com/abvx",
        evidence_kind: "news",
        evidence_summary: "fixture",
        confidence: "HIGH",
        checker: "fixture",
        notes: None,
        source_id: "fact_check",
        source_revision: "fixture",
        checked_at_ns: checked,
        available_at_ns: checked,
        ingested_at_ns: checked,
        revision,
        supersedes,
    }
}

#[test]
fn a_lake_verdict_reaches_a_lane_no_action_row_reaches() {
    use stock_symbol::arrow_io::{self, CommitLedger};
    use stock_symbol::{Alias, EventKind, ListingEvent, NewListingEvent, SymbolMaster, Venue};

    let lake = TempDir::new("lake");
    let root = lake.0.as_path();
    let empty_key = price_basis::ledger_key(root, MarketId::Us).expect("key");
    assert!(empty_key.0.is_empty() && empty_key.1.is_empty() && empty_key.2.is_empty());

    // The symbol master: one US id listed on NASDAQ as ABVX from 2026-01-01.
    let from_ns = (START - 4) * DAY_NS;
    let mut master = SymbolMaster::new();
    let id = master
        .mint(MarketId::Us, "fixture", "fixture-rev")
        .expect("mint");
    let event = ListingEvent::new(NewListingEvent {
        event_id: "nas-abvx".into(),
        revision: 0,
        kind: EventKind::Listed,
        instrument: id.clone(),
        provider_id: "kis".into(),
        alias: Alias::Venue {
            venue: Venue::Nas,
            provider_symbol: "ABVX".into(),
        },
        valid_from_ns: from_ns,
        valid_to_ns: None,
        source_id: "symbol-master-fixture".into(),
        source_revision: "universe-1".into(),
        occurred_at_ns: from_ns,
        available_at_ns: from_ns,
        ingested_at_ns: from_ns,
        supersedes: None,
    })
    .expect("listing");
    arrow_io::commit(&CommitLedger {
        root,
        market: MarketId::Us,
        period: "2026",
        events: &[event],
        writer_id: "break-verdicts-test",
        source_revisions: &[stock_symbol::id_scheme_marker("canonical")],
        expected_prev: 0,
    })
    .expect("symbol master committed");

    let raw = walk(60, Some(40));
    let day = session(&raw, 40);
    let checked = (START + 100) * DAY_NS;
    let iso = stock_domain::canonical::date32_to_iso(day).expect("iso");
    let first = break_verdict_id("US", id.as_str(), &iso, 0);
    let commit = |rows: &[BreakVerdictRow<'_>], prev: u64| {
        commit_partition(&CommitRequest {
            root,
            dataset: "break_verdicts",
            partition: "market=US/period=2026",
            batches: &[break_verdicts_batch(rows).expect("batch")],
            schema_version: stock_lake::schema::BREAK_VERDICTS_V1,
            key_columns: &["verdict_id"],
            expected_prev: prev,
            writer_id: "break-verdicts-test",
            source_revisions: &["fixture".to_string()],
            heartbeat_rows: None,
        })
        .expect("verdicts committed")
    };
    let real = row(&first, id.as_str(), day, "REAL_MOVE", checked, 0, None);
    commit(std::slice::from_ref(&real), 0);

    let verdicts = price_basis::read_break_verdicts(root, MarketId::Us).expect("verdicts");
    assert_eq!(verdicts.len(), 1);
    assert_eq!(verdicts[0].kind, BreakVerdictKind::RealMove);
    let key = price_basis::ledger_key(root, MarketId::Us).expect("key");
    assert!(key.0.is_empty(), "no corporate_actions");
    assert_eq!(key.1.len(), 1, "the verdict partition");
    assert_eq!(key.2.len(), 1, "the master is read for the verdict's id");

    let ledger = BasisCache::global()
        .ledger(root, MarketId::Us)
        .expect("ledger");
    assert!(ledger.is_empty(), "no action row: no bar basis to read");
    assert_eq!(ledger.verdict_count(), 1);
    assert!(ledger.unmapped.is_empty());
    let (bars, days) = kernel(&raw);
    let last = bars.last().expect("bars").ts_ns();
    assert!(ledger.reaches("ABVX", last));
    assert!(ledger.for_ticker("ABVX", last).is_none());
    assert!(!ledger.reaches("ABVX", from_ns - 1), "before the window");

    let view_at = |ledger: &price_basis::Ledger, at: i64| {
        price_basis::view(
            "ABVX",
            MarketId::Us,
            &bars,
            &days,
            None,
            ledger,
            &[],
            &price_basis::as_of(MarketId::Us, at),
        )
        .expect("view")
    };
    let before = view_at(&ledger, checked - 1);
    assert!(before.cuts.is_empty());
    assert_eq!(before.flags.len(), 1);
    assert_eq!(before.flags[0].reason, FlagReason::PendingVerification);
    let after = view_at(&ledger, checked);
    assert!(after.cuts.is_empty() && after.flags.is_empty());
    assert_eq!(after.verdicts.len(), 1);

    // A re-check (revision 1, DATA_ERROR) moves the generation: the cache reads it again.
    let second = break_verdict_id("US", id.as_str(), &iso, 1);
    let recheck = row(
        &second,
        id.as_str(),
        day,
        "DATA_ERROR",
        checked + DAY_NS,
        1,
        Some(&first),
    );
    commit(&[real.clone(), recheck], 1);
    let reread = BasisCache::global()
        .ledger(root, MarketId::Us)
        .expect("ledger");
    assert_eq!(reread.verdict_count(), 2);
    let between = view_at(&reread, checked);
    assert!(between.cuts.is_empty(), "the re-check is not knowable yet");
    let cut = view_at(&reread, checked + DAY_NS);
    assert_eq!(cut.cuts.len(), 1);
    assert_eq!(
        cut.cuts[0].reason,
        CutReason::VerifiedDataError {
            verdict_id: second.clone()
        }
    );
}

/// An `IDENTITY_CHANGE` reaches only the lane it was checked on (5a reader_cut.md §3): two
/// lanes of one id — the GOLD-era lane and today's B lane — and the GOLD-era boundary never
/// cuts the B lane. A `REAL_MOVE` still follows the id to its lane, as before.
#[test]
fn an_identity_change_reaches_only_the_lane_it_names() {
    let id = "US-000000592";
    let make = |verdict_id: &str, ticker: &str, kind: BreakVerdictKind| BreakVerdict {
        verdict_id: verdict_id.to_string(),
        instrument_id: id.to_string(),
        ticker: ticker.to_string(),
        session_date: 20_000,
        kind,
        available_at_ns: 0,
        ingested_at_ns: 0,
        revision: 0,
    };
    let ledger = price_basis::Ledger::from_parts(
        Vec::new(),
        vec![
            ("GOLD".to_string(), id.to_string(), 0, Some(100)),
            ("B".to_string(), id.to_string(), 100, None),
        ],
    )
    .with_verdicts(vec![
        make("gold-boundary", "GOLD", BreakVerdictKind::IdentityChange),
        make("b-boundary", "B", BreakVerdictKind::IdentityChange),
        make("gold-move", "GOLD", BreakVerdictKind::RealMove),
    ]);
    let (found, verdicts) = ledger
        .verdicts_for_ticker("B", 200)
        .expect("the B lane reaches the id");
    assert_eq!(found, id);
    let ids: Vec<&str> = verdicts.iter().map(|v| v.verdict_id.as_str()).collect();
    assert_eq!(ids, vec!["b-boundary", "gold-move"]);
    let (_, gold) = ledger
        .verdicts_for_ticker("GOLD", 50)
        .expect("the GOLD lane reaches the id");
    let ids: Vec<&str> = gold.iter().map(|v| v.verdict_id.as_str()).collect();
    assert_eq!(ids, vec!["gold-boundary", "gold-move"]);
}
