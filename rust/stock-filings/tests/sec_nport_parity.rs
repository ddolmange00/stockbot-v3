//! The Rust N-PORT port against the Python oracle, row by row: the fixture zip
//! (`tests/fixtures/sec_nport/`, a 39-submission cut of SEC's real 2026q3 data set) staged,
//! its edges made, and each compared with `expected.json` (the unchanged Python provider on
//! the same zip and resolver — `gen_expected.py`) column by column; then the filing-quarter
//! commit: first write, a known release, a re-observation and a revision; then the filings'
//! parts (`nport_contributions.v1`), summed by the reader's rule, against every Python
//! `us_nport__*` aggregate row (the per-data-set sums they replace), and their commit.

use std::collections::{BTreeMap, HashMap};
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::{Value, json};
use stock_analysis::nport::{Filing, Part, aggregate, latest_filings};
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
