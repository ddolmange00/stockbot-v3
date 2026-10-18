//! The Rust N-PORT port against the Python oracle, row by row: the fixture zip
//! (`tests/fixtures/sec_nport/`, a 39-submission cut of SEC's real 2026q3 data set) staged,
//! its edges made, and each compared with `expected.json` (the unchanged Python provider on
//! the same zip and resolver — `gen_expected.py`) column by column; then the filing-quarter
//! commit: first write, a known release, a re-observation and a revision; then the filings'
//! parts (`nport_contributions.v1`), summed by the reader's rule, against every Python
//! `us_nport__*` aggregate row (the per-data-set sums they replace), and their commit; then the
//! desk's read models (`stock_analysis::nport_models`) over both committed datasets, and the
//! sector positioning (`stock_analysis::nport_sector`) computed from them and read back.

use std::collections::{BTreeMap, HashMap};
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::{Value, json};
use stock_analysis::nport::{DecimalSum, Filing, Part, aggregate, latest_filings, read_parts};
use stock_analysis::nport_models::{
    Exact, Lakes, Measured, NportIndex, SharesOutstanding, fund_quarters, fund_view,
    load_fund_edges, load_fund_view, load_overlap, load_stock_holders, shares_outstanding,
    stock_holders,
};
use stock_analysis::nport_sector::{SectorDecl, SectorInputs, Taxonomy, compute, load_sector_flow};
use stock_analysis::relations_lake::edge_id;
use stock_domain::canonical::{
    NPORT_CONTRIBUTIONS_DATASET, RELATIONS_DATASET, date32_to_iso, relations_batch,
    validate_partition,
};
use stock_filings::nport_contributions::{
    ContributionRow, commit_contributions, contributions, holding_tickers, stage_resolution,
};
use stock_filings::sec_nport::{
    EdgeRow, Quarter, Stamps, class_tickers, commit_quarter, edge_quarters, edges, load,
    relation_row, release_revision, resolve_funds, series_ticker_map, stage_funds,
};
use stock_lake::reader::{Verify, read_partition};

const FIXTURE: &str = "tests/fixtures/sec_nport";
/// The fixture's receipt and the data set's `Last-Modified` (`gen_expected.py`).
const RECEIVED_NS: i64 = 1_791_662_449_169_156_400;
const LAST_MODIFIED_NS: i64 = 1_791_389_601_000_000_000;
const DATA_SET: Quarter = (2026, 3);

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
        .join(FIXTURE)
        .join(name)
}

fn json_file(name: &str) -> Value {
    serde_json::from_str(&std::fs::read_to_string(fixture(name)).expect("fixture")).expect("json")
}

/// `{"same": {...}, "columns": [...], "rows": [[...]]}` → one object a row.
fn table(value: &Value) -> Vec<serde_json::Map<String, Value>> {
    let same = value["same"].as_object().expect("same");
    let columns: Vec<&str> = value["columns"]
        .as_array()
        .expect("columns")
        .iter()
        .map(|c| c.as_str().expect("column"))
        .collect();
    value["rows"]
        .as_array()
        .expect("rows")
        .iter()
        .map(|row| {
            let mut object = same.clone();
            for (column, cell) in columns.iter().zip(row.as_array().expect("row")) {
                object.insert((*column).to_string(), cell.clone());
            }
            object
        })
        .collect()
}

fn map_of(value: &Value) -> HashMap<String, String> {
    value
        .as_object()
        .expect("map")
        .iter()
        .map(|(k, v)| (k.clone(), v.as_str().expect("id").to_string()))
        .collect()
}

/// The fund id `resolver.json` gives the fund class ticker `ticker` (canonical, `US-#########`, as
/// the symbol master mints it — `canonical_ids.py`).
fn fund_id(ticker: &str) -> String {
    map_of(&json_file("resolver.json")["funds"])
        .remove(ticker)
        .unwrap_or_else(|| panic!("{ticker}: no resolved fund"))
}

/// The instrument id `resolver.json` gives the holding ticker `ticker`.
fn holding_id(ticker: &str) -> String {
    map_of(&json_file("resolver.json")["holdings"])
        .remove(ticker)
        .unwrap_or_else(|| panic!("{ticker}: no resolved holding"))
}

/// Every resolved id's ticker — the answer the desk's `tickers` reads from the symbol master; an id
/// names one instrument, a fund's or a holding's.
fn ticker_names() -> HashMap<String, String> {
    let resolver = json_file("resolver.json");
    let mut names = HashMap::new();
    for side in ["funds", "holdings"] {
        for (ticker, id) in map_of(&resolver[side]) {
            assert!(names.insert(id, ticker).is_none(), "an id resolved twice");
        }
    }
    names
}

/// The fixture staged, the funds resolved, every edge of the data set's quarter.
struct Staged {
    _scratch: Scratch,
    db: rusqlite::Connection,
    holdings: HashMap<String, String>,
}

fn staged() -> (Staged, stock_filings::sec_nport::LoadReport, usize, usize) {
    let scratch = Scratch::new("nport-stage");
    let db = rusqlite::Connection::open(scratch.0.join("nport_2026q3.sqlite")).expect("db");
    let mut archive =
        zip::ZipArchive::new(File::open(fixture("2026q3_sample_nport.zip")).expect("zip"))
            .expect("archive");
    let report = load(&mut archive, &db).expect("staged");
    let series = series_ticker_map(&json_file("company_tickers_mf.json")).expect("mf");
    let resolver = json_file("resolver.json");
    let funds = resolve_funds(&series, &map_of(&resolver["funds"]));
    stage_funds(&db, &funds).expect("funds");
    (
        Staged {
            _scratch: scratch,
            db,
            holdings: map_of(&resolver["holdings"]),
        },
        report,
        class_tickers(&series).len(),
        funds.len(),
    )
}

fn all_edges(staged: &Staged) -> (Vec<EdgeRow>, stock_filings::sec_nport::EdgeReport) {
    let mut out = Vec::new();
    let report = edges(&staged.db, DATA_SET, DATA_SET, &staged.holdings, |chunk| {
        out.extend(chunk);
        Ok(())
    })
    .expect("edges");
    (out, report)
}

fn stamps() -> Stamps {
    let (stamps, from_last_modified) = Stamps::of(RECEIVED_NS, Some(LAST_MODIFIED_NS));
    assert!(from_last_modified);
    stamps
}

/// One edge as `expected.json` spells a relations row (attrs by digest).
fn as_json(edge: &EdgeRow) -> serde_json::Map<String, Value> {
    let id = edge_id("sec_nport", &edge.source_edge_id, 0);
    let row = relation_row(edge, &id, 0, None, stamps());
    let value = json!({
        "attrs_sha256": hex::encode(row.attrs_sha256),
        "availability_policy": row.availability_policy,
        "available_at_ns": row.available_at_ns,
        "available_date": row.available_date,
        "dst_instrument_id": row.dst_instrument_id,
        "dst_node": row.dst_node,
        "edge_id": row.edge_id,
        "ingested_at_ns": row.ingested_at_ns,
        "occurred_at_ns": row.occurred_at_ns,
        "period": row.period,
        "quality": row.quality,
        "relation_kind": row.relation_kind,
        "revision": row.revision,
        "source_edge_id": row.source_edge_id,
        "source_id": row.source_id,
        "source_relation_kind": row.source_relation_kind,
        "src_instrument_id": row.src_instrument_id,
        "src_node": row.src_node,
        "supersedes": row.supersedes,
        "weight_raw": row.weight_raw,
        "weight_scale": row.weight_scale,
    });
    value.as_object().expect("object").clone()
}

#[test]
fn the_staging_counts_are_the_pythons() {
    let (_staged, report, class_tickers, funds) = staged();
    // expected.json notes: 제출 39 · 승자 37 · 보유 행 4261 · 앞선 제출 2건 · 클래스 티커 84 · 펀드 32.
    assert_eq!(report.submissions, 39);
    assert_eq!(report.winners, 37);
    assert_eq!(report.losers, 2);
    assert_eq!(report.holding_rows, 4_261);
    assert_eq!(report.bad_dates, 0);
    assert_eq!(class_tickers, 84);
    assert_eq!(funds, 32);
    let notes = json_file("expected.json")["notes"].clone();
    let notes: Vec<&str> = notes
        .as_array()
        .expect("notes")
        .iter()
        .map(|n| n.as_str().expect("note"))
        .collect();
    assert!(notes.contains(&"sec_nport: 제출 39 · 승자 37 · 보유 행 4261"));
}

#[test]
fn every_edge_is_the_python_row_column_by_column() {
    let (staged, ..) = staged();
    let quarters = edge_quarters(&staged.db, DATA_SET).expect("quarters");
    assert_eq!(quarters.keys().copied().collect::<Vec<_>>(), [DATA_SET]);
    let (rows, report) = all_edges(&staged);
    assert_eq!(report.series_with_holdings, 32);
    assert_eq!(report.bad_period, 0);
    assert_eq!(report.undated_filings, 0);

    let expected = json_file("expected.json");
    let wanted: BTreeMap<String, serde_json::Map<String, Value>> = table(&expected["relations"])
        .into_iter()
        .map(|row| (row["source_edge_id"].as_str().expect("id").to_string(), row))
        .collect();
    assert_eq!(rows.len(), 4_205);
    assert_eq!(wanted.len(), rows.len());
    let samples = expected["attrs_samples"].as_object().expect("samples");
    let mut seen = 0;
    for edge in &rows {
        if let Some(text) = samples.get(&edge.source_edge_id) {
            assert_eq!(
                edge.attrs_json,
                text.as_str().expect("attrs"),
                "{}",
                edge.source_edge_id
            );
            seen += 1;
        }
        let want = wanted
            .get(&edge.source_edge_id)
            .unwrap_or_else(|| panic!("{} is not a Python edge", edge.source_edge_id));
        let got = as_json(edge);
        for (column, value) in want {
            assert_eq!(
                got.get(column),
                Some(value),
                "{} {column}: {}",
                edge.source_edge_id,
                edge.attrs_json
            );
        }
        assert_eq!(edge.quarter, DATA_SET);
    }
    assert_eq!(seen, samples.len());

    // The rows the contract accepts, in the data set's filing-quarter partition.
    let ids: Vec<String> = rows
        .iter()
        .map(|e| edge_id("sec_nport", &e.source_edge_id, 0))
        .collect();
    let relation_rows: Vec<_> = rows
        .iter()
        .zip(&ids)
        .map(|(edge, id)| relation_row(edge, id, 0, None, stamps()))
        .collect();
    let batch = relations_batch(&relation_rows).expect("contract");
    validate_partition(
        RELATIONS_DATASET,
        "source=sec_nport/period=2026q3",
        std::slice::from_ref(&batch),
    )
    .expect("partition");
}

/// Commits the fixture's edges through `commit_quarter`, `edit` applied to each chunk.
fn commit(
    root: &Path,
    staged: &Staged,
    revision: &str,
    edit: impl Fn(&mut EdgeRow),
) -> stock_filings::sec_nport::QuarterWrite {
    commit_quarter(root, DATA_SET, revision, stamps(), false, false, |sink| {
        edges(
            &staged.db,
            DATA_SET,
            DATA_SET,
            &staged.holdings,
            |mut chunk| {
                chunk.iter_mut().for_each(&edit);
                sink(chunk)
            },
        )
        .map(|_| ())
    })
    .expect("commit")
}

#[test]
fn the_quarter_partition_is_written_once_and_revised_edge_by_edge() {
    let (staged, ..) = staged();
    let lake = Scratch::new("nport-lake");
    let first = release_revision(DATA_SET, "8cf6c45c44fe80feaaaa");
    let write = commit(&lake.0, &staged, &first, |_| {});
    assert_eq!(write.partition, "source=sec_nport/period=2026q3");
    assert_eq!((write.offered, write.added, write.held), (4_205, 4_205, 0));
    assert_eq!(write.generation, Some(1));

    // The same release again: the lineage names it — nothing read, nothing written.
    let again = commit(&lake.0, &staged, &first, |_| {});
    assert!(again.known_release);
    assert_eq!((again.held, again.generation), (4_205, None));

    // Another release with the same rows: every edge held, no generation.
    let second = release_revision(DATA_SET, "0000000000000000ffff");
    let same = commit(&lake.0, &staged, &second, |_| {});
    assert!(!same.known_release);
    assert_eq!((same.held, same.added, same.revised), (4_205, 0, 0));
    assert_eq!(same.generation, None);

    // One edge restated: its next revision supersedes the first.
    let target = "0000101507-26-000158:175178883";
    let third = release_revision(DATA_SET, "1111111111111111ffff");
    let revised = commit(&lake.0, &staged, &third, |edge| {
        if edge.source_edge_id == target {
            edge.weight = Some((1, 0));
        }
    });
    assert_eq!((revised.revised, revised.held), (1, 4_204));
    assert_eq!(revised.generation, Some(2));
    let read = read_partition(
        &lake.0,
        RELATIONS_DATASET,
        "source=sec_nport/period=2026q3",
        Verify::Sha256,
    )
    .expect("read");
    assert_eq!(read.num_rows(), 4_206);
    let mut found = None;
    for batch in &read.batches {
        stock_domain::canonical::visit_relation_rows(batch, |row| {
            if row.source_edge_id == target && row.revision == 1 {
                found = Some(row.supersedes.map(str::to_string));
            }
            Ok(())
        })
        .expect("rows");
    }
    assert_eq!(found, Some(Some(edge_id("sec_nport", target, 0))));
}

fn iso(days: i32) -> String {
    date32_to_iso(days).expect("date")
}

/// The fixture's parts (every ticker resolved through the fixture's map).
fn parts(staged: &Staged) -> Vec<ContributionRow> {
    let tickers = holding_tickers(&staged.db).expect("tickers");
    assert!(tickers.len() > staged.holdings.len() / 2);
    stage_resolution(&staged.db, &staged.holdings).expect("resolution");
    let mut out = Vec::new();
    let report = contributions(&staged.db, DATA_SET, DATA_SET, |chunk| {
        out.extend(chunk);
        Ok(())
    })
    .expect("parts");
    // 37 winners; the Python's 1,086 (ticker, report date) groups come from these parts.
    assert_eq!(report.filings, 37);
    assert_eq!(report.issuers, out.len() - 37);
    assert_eq!(report.undated, 0);
    out
}

/// 16:00 New York of a report date (the Python's `us_close_label_ns`).
fn close_label_ns(report_date: &str) -> i64 {
    use chrono::TimeZone;
    let day = chrono::NaiveDate::parse_from_str(report_date, "%Y-%m-%d").expect("day");
    chrono_tz::America::New_York
        .from_local_datetime(&day.and_hms_opt(16, 0, 0).expect("16:00"))
        .single()
        .expect("one instant")
        .timestamp_nanos_opt()
        .expect("ns")
}

#[test]
fn the_parts_sum_to_every_python_aggregate_row() {
    let (staged, ..) = staged();
    let rows = parts(&staged);
    let at = stamps().available_at_ns;
    let filings: Vec<Filing> = rows
        .iter()
        .filter(|r| r.row_kind == "FILING")
        .map(|r| Filing {
            holder: r.holder_key.clone(),
            report_date: iso(r.report_date),
            filing_date: r.filing_date.map(iso),
            accession: r.accession.clone(),
            available_at_ns: at,
            holder_name: r.holder_name.clone(),
            fund_instrument_id: r.fund_instrument_id.clone(),
            net_assets: r.net_assets,
        })
        .collect();
    let issuer_parts: Vec<Part> = rows
        .iter()
        .filter(|r| r.row_kind == "ISSUER")
        .map(|r| Part {
            holder: r.holder_key.clone(),
            series_id: r.series_id.clone(),
            accession: r.accession.clone(),
            filing_date: r.filing_date.map(iso),
            report_date: iso(r.report_date),
            ticker: r.ticker.clone().expect("ticker"),
            instrument_id: r.instrument_id.clone(),
            holdings_n: r.holdings_n,
            shares: r.shares,
            value: r.value,
            available_at_ns: at,
        })
        .collect();
    let sums = aggregate(&issuer_parts, &latest_filings(&filings, i64::MAX));

    let expected = json_file("expected.json");
    let wanted: BTreeMap<(String, String, i64), serde_json::Map<String, Value>> =
        table(&expected["features"])
            .into_iter()
            .map(|row| {
                (
                    (
                        row["instrument_id"].as_str().expect("id").to_string(),
                        row["feature_id"].as_str().expect("feature").to_string(),
                        row["ts_ns"].as_i64().expect("ts"),
                    ),
                    row,
                )
            })
            .collect();
    assert_eq!(wanted.len(), 2_466);
    assert_eq!(sums.len() * 3, wanted.len());
    let mut missing = 0;
    for ((instrument, report_date), sum) in &sums {
        let ts = close_label_ns(report_date);
        let get = |feature: &str| {
            wanted
                .get(&(instrument.clone(), format!("us_nport__{feature}"), ts))
                .unwrap_or_else(|| panic!("{instrument} {report_date} {feature}: no Python row"))
        };
        let holders = get("fund_holders");
        assert_eq!(
            holders["value_raw"],
            json!(sum.holders),
            "{instrument} {report_date}"
        );
        assert_eq!(holders["sample_n"], json!(sum.holders));
        for (feature, (exact, count)) in
            [("balance_shares_sum", sum.shares), ("value_sum", sum.value)]
        {
            let row = get(feature);
            match exact {
                Some((raw, scale)) => {
                    assert_eq!(row["quality"], json!("HEALTHY"), "{instrument} {feature}");
                    assert_eq!(
                        (&row["value_raw"], &row["value_scale"], &row["sample_n"]),
                        (&json!(raw), &json!(scale), &json!(count)),
                        "{instrument} {report_date} {feature}"
                    );
                }
                None => {
                    missing += 1;
                    assert_eq!(row["quality"], json!("MISSING"), "{instrument} {feature}");
                    assert_eq!(row["value_raw"], Value::Null);
                    assert_eq!(row["sample_n"], Value::Null);
                }
            }
        }
    }
    assert_eq!(missing, 103);
}

#[test]
fn the_parts_are_written_once_and_ordered_by_instrument() {
    let (staged, ..) = staged();
    let lake = Scratch::new("nport-parts");
    let revision = release_revision(DATA_SET, "8cf6c45c44fe80feaaaa");
    let commit = |revision: &str| {
        commit_contributions(&lake.0, DATA_SET, revision, stamps(), false, |sink| {
            contributions(&staged.db, DATA_SET, DATA_SET, sink).map(|_| ())
        })
        .expect("commit")
    };
    stage_resolution(&staged.db, &staged.holdings).expect("resolution");
    let first = commit(&revision);
    assert_eq!(first.partition, "source=sec_nport/period=2026q3");
    assert_eq!((first.added, first.conflicts), (first.offered, 0));
    assert_eq!(first.generation, Some(1));
    assert!(commit(&revision).known_release);
    let other = commit(&release_revision(DATA_SET, "0000000000000000ffff"));
    assert_eq!(
        (other.held, other.added, other.generation),
        (first.offered, 0, None)
    );

    // FILING rows first, then ISSUER rows by instrument id, the unresolved last.
    let read = read_partition(
        &lake.0,
        NPORT_CONTRIBUTIONS_DATASET,
        "source=sec_nport/period=2026q3",
        Verify::Sha256,
    )
    .expect("read");
    let mut order: Vec<(String, Option<String>)> = Vec::new();
    for batch in &read.batches {
        stock_domain::canonical::visit_nport_contribution_rows(batch, |row| {
            order.push((
                row.row_kind.to_string(),
                row.instrument_id.map(str::to_string),
            ));
            Ok(())
        })
        .expect("rows");
    }
    assert_eq!(order.len(), first.offered);
    let ranks: Vec<(u8, u8, Option<String>)> = order
        .into_iter()
        .map(|(kind, id)| (u8::from(kind == "ISSUER"), u8::from(id.is_none()), id))
        .collect();
    assert!(ranks.windows(2).all(|w| w[0] <= w[1]), "not ordered");
}

/// The read models over the committed fixture (edges and parts in one lake) against the
/// Python's rows: the fund view of the fixture's largest fund (five reports of one series filed
/// in one data set: the latest against the one before) and a stock's month-by-month holdings.
#[test]
fn the_models_read_the_committed_fixture() {
    let (staged, ..) = staged();
    let lake = Scratch::new("nport-models");
    let revision = release_revision(DATA_SET, "8cf6c45c44fe80feaaaa");
    commit(&lake.0, &staged, &revision, |_| {});
    stage_resolution(&staged.db, &staged.holdings).expect("resolution");
    commit_contributions(&lake.0, DATA_SET, &revision, stamps(), false, |sink| {
        contributions(&staged.db, DATA_SET, DATA_SET, sink).map(|_| ())
    })
    .expect("parts");
    let at = stamps().available_at_ns;
    let index = NportIndex::load(&lake.0).expect("index");
    assert_eq!(index.filings.len(), 37);
    assert!(index.gaps.is_empty(), "edges and parts both hold 2026q3");
    let names = ticker_names();
    let tickers = |id: &str| -> Option<String> { names.get(id).cloned() };
    let expected = json_file("expected.json");

    // The fund, from the Python's edges: each key's weights summed per report date.
    let fund_owned = fund_id("IPYSX");
    let fund = fund_owned.as_str();
    let quarters = fund_quarters(&index, fund, at).expect("the index names the fund");
    assert_eq!(quarters.into_iter().collect::<Vec<_>>(), ["2026q3"]);
    let edges = load_fund_edges(&lake.0, &index, fund, at).expect("edges");
    assert_eq!(edges.len(), 636);
    let view = fund_view(&index, fund, &edges, &tickers, at, 25);
    let relations = table(&expected["relations"]);
    let weights = |period: &str| -> BTreeMap<String, DecimalSum> {
        let mut out: BTreeMap<String, DecimalSum> = BTreeMap::new();
        for row in &relations {
            if row["src_instrument_id"] != json!(fund) || row["period"] != json!(period) {
                continue;
            }
            let key = row["dst_instrument_id"]
                .as_str()
                .or_else(|| row["dst_node"].as_str())
                .expect("key");
            let sum = out.entry(key.to_string()).or_default();
            if let (Some(raw), Some(scale)) =
                (row["weight_raw"].as_i64(), row["weight_scale"].as_u64())
            {
                sum.add_exact((raw, u8::try_from(scale).expect("scale")), 1);
            }
        }
        out
    };
    let (now, before) = (weights("2026-06-30"), weights("2026-03-31"));
    assert_eq!((now.len(), before.len()), (124, 119));
    let report_date = |r: &Option<stock_analysis::nport_models::ReportRef>| {
        r.as_ref().map(|r| r.report_date.clone())
    };
    assert_eq!(report_date(&view.report).as_deref(), Some("2026-06-30"));
    assert_eq!(
        report_date(&view.previous_report).as_deref(),
        Some("2026-03-31")
    );
    assert_eq!(view.holder_key.as_deref(), Some("nport_series:S000005794"));
    assert_eq!(view.ticker.as_deref(), Some("IPYSX"));
    assert!(view.holder_name.is_some());
    assert!(matches!(
        view.report.as_ref().expect("report").net_assets_usd,
        Measured::Known { .. }
    ));
    assert_eq!(view.holdings_n, 124);
    let new = now.keys().filter(|k| !before.contains_key(*k)).count() as i64;
    let exited = before.keys().filter(|k| !now.contains_key(*k)).count() as i64;
    assert_eq!((new, exited), (17, 12));
    let c = view.changes;
    assert_eq!(
        (c.new, c.exited, c.added + c.cut + c.unchanged, c.first_seen),
        (new, exited, 107, 0)
    );
    // The 25 largest by exact weight, then key.
    let lift = |(raw, scale): (i64, u8)| i128::from(raw) * 10_i128.pow(u32::from(18 - scale));
    let mut ranked: Vec<(&String, (i64, u8))> = now
        .iter()
        .map(|(key, sum)| (key, sum.exact().expect("a weight")))
        .collect();
    ranked.sort_by(|a, b| lift(b.1).cmp(&lift(a.1)).then_with(|| a.0.cmp(b.0)));
    let top: Vec<(String, Option<i64>, u8)> = view
        .top
        .iter()
        .map(|h| (h.key.clone(), h.weight_pct.raw, h.weight_pct.scale))
        .collect();
    let want: Vec<(String, Option<i64>, u8)> = ranked
        .iter()
        .take(25)
        .map(|(key, (raw, scale))| ((*key).clone(), Some(*raw), *scale))
        .collect();
    assert_eq!(top, want);
    assert_eq!(top[0].0, holding_id("TFDXX"));
    assert_eq!(view.top[0].ticker.as_deref(), Some("TFDXX"));
    // Σ of the 25 largest = 33.620148490354 (the Python Decimal sum).
    assert_eq!(
        (view.top_weight_sum_pct.raw, view.top_weight_sum_pct.scale),
        (Some(33_620_148_490_354), 12)
    );

    // The stock: month by month, every Python `us_nport__*` row of it.
    let stock_owned = holding_id("AVGO");
    let stock = stock_owned.as_str();
    let parts = read_parts(&lake.0, stock).expect("parts");
    let shares =
        shares_outstanding(&lake.0.join("no-analysis-lake"), "AVGO", at).expect("no partitions");
    assert_eq!(shares, None);
    let holders = stock_holders(
        &index,
        stock,
        &parts,
        SharesOutstanding::of(shares, Some("AVGO")),
        &tickers,
        at,
        100,
    );
    let month_of = |ts: i64| {
        chrono::DateTime::<chrono::Utc>::from_timestamp_nanos(ts)
            .with_timezone(&chrono_tz::America::New_York)
            .format("%Y-%m")
            .to_string()
    };
    type Cells = BTreeMap<String, (Option<i64>, u8, i64)>;
    let mut months: BTreeMap<String, Cells> = BTreeMap::new();
    for row in table(&expected["features"]) {
        if row["instrument_id"] != json!(stock) {
            continue;
        }
        months
            .entry(month_of(row["ts_ns"].as_i64().expect("ts")))
            .or_default()
            .insert(
                row["feature_id"].as_str().expect("feature").to_string(),
                (
                    row["value_raw"].as_i64(),
                    row["value_scale"]
                        .as_u64()
                        .map_or(0, |s| u8::try_from(s).expect("scale")),
                    row["sample_n"].as_i64().unwrap_or(0),
                ),
            );
    }
    let want: Vec<(String, i64, Exact, Exact)> = months
        .iter()
        .map(|(month, features)| {
            let exact = |name: &str| {
                let (raw, scale, n) = features[name];
                Exact { raw, scale, n }
            };
            (
                month.clone(),
                features["us_nport__fund_holders"].0.expect("holders"),
                exact("us_nport__balance_shares_sum"),
                exact("us_nport__value_sum"),
            )
        })
        .collect();
    let got: Vec<(String, i64, Exact, Exact)> = holders
        .by_report_month
        .iter()
        .map(|m| (m.report_month.clone(), m.holders, m.shares, m.value_usd))
        .collect();
    assert_eq!(got.len(), 3);
    assert_eq!(got, want);
    let current = holders.funds.iter().filter(|f| f.current.is_some()).count() as i64;
    assert_eq!(holders.summary.holders, current);
    assert!((1..=6).contains(&current), "{current}");
    assert!(matches!(
        holders.shares_outstanding,
        SharesOutstanding::Missing(_)
    ));
    assert!(
        holders.lag.starts_with("가장 늦은 보고일 "),
        "{}",
        holders.lag
    );

    // The routes' loaders hold only the filings they need and answer the same.
    let lakes = Lakes {
        canonical: &lake.0,
        analysis: &lake.0.join("no-analysis-lake"),
    };
    assert_eq!(
        load_fund_view(&lake.0, fund, &tickers, at, 25).expect("fund"),
        view
    );
    assert_eq!(
        load_stock_holders(lakes, stock, Some("AVGO"), &tickers, at, 100).expect("stock"),
        holders
    );
    assert_eq!(
        NportIndex::for_funds(&lake.0, &[fund])
            .expect("index")
            .filings
            .len(),
        5,
        "the fund's five reports"
    );
    let other = fund_id("UCAGX");
    let overlap = load_overlap(&lake.0, (fund, other.as_str()), &tickers, at, 25).expect("pair");
    assert_eq!(overlap.a.ticker.as_deref(), Some("IPYSX"));
    assert!(matches!(
        overlap.count_overlap,
        Measured::Known { value } if (0.0..=1.0).contains(&value)
    ));
    assert_eq!(overlap.common.len() as i64, overlap.common_n.min(25));
}

/// The sector positioning over the committed fixture: AVGO placed in TECH (every other
/// instrument unplaced), TECH's value and holders per report quarter equal the Python's
/// `us_nport__value_sum` / `us_nport__fund_holders` rows of AVGO's report dates in that quarter
/// (each fund reports a quarter once); the computation's commit read back as of its instant.
#[test]
fn the_sector_positioning_sums_the_pythons_rows() {
    let (staged, ..) = staged();
    let lake = Scratch::new("nport-sector");
    let revision = release_revision(DATA_SET, "8cf6c45c44fe80feaaaa");
    commit(&lake.0, &staged, &revision, |_| {});
    stage_resolution(&staged.db, &staged.holdings).expect("resolution");
    commit_contributions(&lake.0, DATA_SET, &revision, stamps(), false, |sink| {
        contributions(&staged.db, DATA_SET, DATA_SET, sink).map(|_| ())
    })
    .expect("parts");
    let at = stamps().available_at_ns;
    let taxonomy = Taxonomy {
        schema: "atlas_taxonomy.v1".to_string(),
        version: "test".to_string(),
        sectors: vec![SectorDecl {
            id: "TECH".to_string(),
            name: "정보기술".to_string(),
            us_sector: Some("Technology".to_string()),
        }],
    };
    let sectors: HashMap<String, String> = [("AVGO".to_string(), "TECH".to_string())].into();
    let names = ticker_names();
    let tickers = |id: &str| -> Option<String> { names.get(id).cloned() };
    let avgo = holding_id("AVGO");
    let scratch = lake.0.join("scratch");
    let inputs = SectorInputs {
        canonical: &lake.0,
        taxonomy: &taxonomy,
        sectors: &sectors,
        tickers: &tickers,
        scratch: &scratch,
    };
    let computation = compute(&inputs, Some(at), 1)
        .expect("compute")
        .expect("filings");
    assert_eq!(computation.report.filings, 37);
    assert_eq!(computation.as_of_ns, at);
    assert_eq!(
        computation.report.unmapped + 1,
        computation.report.instruments
    );
    assert!(computation.report.parts > 0);
    assert!(
        std::fs::read_dir(&scratch)
            .expect("scratch")
            .next()
            .is_none(),
        "the staging file is removed"
    );

    // The Python's AVGO rows, summed per report quarter.
    let quarter_of = |ts: i64| {
        let day = chrono::DateTime::<chrono::Utc>::from_timestamp_nanos(ts)
            .with_timezone(&chrono_tz::America::New_York)
            .date_naive();
        use chrono::Datelike;
        format!("{}q{}", day.year(), day.month0() / 3 + 1)
    };
    let mut want: BTreeMap<String, (DecimalSum, i64)> = BTreeMap::new();
    for row in table(&json_file("expected.json")["features"]) {
        if row["instrument_id"] != json!(avgo) {
            continue;
        }
        let entry = want
            .entry(quarter_of(row["ts_ns"].as_i64().expect("ts")))
            .or_default();
        match row["feature_id"].as_str() {
            Some("us_nport__value_sum") => entry.0.add_exact(
                (
                    row["value_raw"].as_i64().expect("raw"),
                    u8::try_from(row["value_scale"].as_u64().expect("scale")).expect("scale"),
                ),
                row["sample_n"].as_i64().expect("n"),
            ),
            Some("us_nport__fund_holders") => entry.1 += row["value_raw"].as_i64().expect("n"),
            _ => {}
        }
    }
    assert_eq!(want.len(), 2, "2026q2 (two report dates) and 2026q3");

    // Committed to an analysis lake and read back as of the instant.
    let analysis = lake.0.join("analysis");
    let written = stock_analysis::nport_sector::commit(&analysis, &computation).expect("commit");
    assert!(written.written);
    assert!(
        !stock_analysis::nport_sector::commit(&analysis, &computation)
            .expect("again")
            .written,
        "the same content writes nothing"
    );
    let view = load_sector_flow(&analysis, at).expect("read");
    assert_eq!(view.missing, None);
    assert_eq!(view.computed.as_ref().map(|c| c.available_at_ns), Some(at));
    let tech = view
        .sectors
        .iter()
        .find(|s| s.sector == "TECH")
        .expect("TECH");
    for (quarter, (value, holders)) in &want {
        let point = tech
            .points
            .iter()
            .find(|p| &p.quarter == quarter)
            .unwrap_or_else(|| panic!("{quarter}"));
        assert_eq!(point.value_usd, Exact::of_sum(value), "{quarter}");
        assert_eq!(point.holders, *holders, "{quarter}");
    }
    assert!(view.unmapped.iter().any(|u| u.instruments > 0));
    assert_eq!(
        load_sector_flow(&analysis, at - 1)
            .expect("before")
            .missing
            .map(|m| m.missing),
        Some("NO_SECTOR_COMPUTATION"),
        "not knowable before its instant"
    );
}

/// `tests/fixtures/sec_nport/golden/<name>.json`: written when `STOCK_FILINGS_UPDATE_GOLDEN` is
/// set (scope it to the test's name), compared otherwise.
fn golden(name: &str, actual: &Value) {
    let path = fixture("golden").join(format!("{name}.json"));
    if std::env::var_os("STOCK_FILINGS_UPDATE_GOLDEN").is_some() {
        std::fs::create_dir_all(path.parent().expect("a parent")).expect("golden directory");
        std::fs::write(
            &path,
            serde_json::to_string_pretty(actual).expect("json") + "\n",
        )
        .expect("golden written");
        return;
    }
    let text = std::fs::read_to_string(&path).unwrap_or_else(|_| {
        panic!(
            "missing golden {} — run with STOCK_FILINGS_UPDATE_GOLDEN=1 and review it",
            path.display()
        )
    });
    let expected: Value = serde_json::from_str(&text).expect("golden json");
    assert_eq!(actual, &expected, "golden {name} differs");
}

/// The four desk responses' `data` over the fixture lake (the desk's parser fixtures, 84): the
/// stock holders of AVGO, the fund view of IPYSX, IPYSX × UCAGX, the sector positioning with
/// AVGO in TECH — each as of the data set's availability.
#[test]
fn the_desk_goldens_are_the_models_answers() {
    let (staged, ..) = staged();
    let lake = Scratch::new("nport-golden");
    let revision = release_revision(DATA_SET, "8cf6c45c44fe80feaaaa");
    commit(&lake.0, &staged, &revision, |_| {});
    stage_resolution(&staged.db, &staged.holdings).expect("resolution");
    commit_contributions(&lake.0, DATA_SET, &revision, stamps(), false, |sink| {
        contributions(&staged.db, DATA_SET, DATA_SET, sink).map(|_| ())
    })
    .expect("parts");
    let at = stamps().available_at_ns;
    let names = ticker_names();
    let tickers = |id: &str| -> Option<String> { names.get(id).cloned() };
    let (avgo, ipysx, ucagx) = (holding_id("AVGO"), fund_id("IPYSX"), fund_id("UCAGX"));
    let analysis = lake.0.join("analysis");
    let lakes = Lakes {
        canonical: &lake.0,
        analysis: &analysis,
    };
    let holders = load_stock_holders(lakes, &avgo, Some("AVGO"), &tickers, at, 100).expect("stock");
    golden(
        "stock_holders_avgo",
        &serde_json::to_value(&holders).expect("json"),
    );
    let fund = load_fund_view(&lake.0, &ipysx, &tickers, at, 25).expect("fund");
    golden("fund_ipysx", &serde_json::to_value(&fund).expect("json"));
    let overlap =
        load_overlap(&lake.0, (ipysx.as_str(), ucagx.as_str()), &tickers, at, 25).expect("pair");
    golden(
        "fund_overlap_ipysx_ucagx",
        &serde_json::to_value(&overlap).expect("json"),
    );
    let taxonomy = Taxonomy {
        schema: "atlas_taxonomy.v1".to_string(),
        version: "test".to_string(),
        sectors: vec![SectorDecl {
            id: "TECH".to_string(),
            name: "정보기술".to_string(),
            us_sector: Some("Technology".to_string()),
        }],
    };
    let sectors: HashMap<String, String> = [("AVGO".to_string(), "TECH".to_string())].into();
    let scratch = lake.0.join("scratch");
    let computation = compute(
        &SectorInputs {
            canonical: &lake.0,
            taxonomy: &taxonomy,
            sectors: &sectors,
            tickers: &tickers,
            scratch: &scratch,
        },
        Some(at),
        1,
    )
    .expect("compute")
    .expect("filings");
    let flow = stock_analysis::nport_sector::sector_flow(&computation.rows, at);
    golden("sector_flow", &serde_json::to_value(&flow).expect("json"));
}
