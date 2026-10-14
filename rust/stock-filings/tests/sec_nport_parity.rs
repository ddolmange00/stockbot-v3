//! The Rust N-PORT port against the Python oracle, row by row: the fixture zip
//! (`tests/fixtures/sec_nport/`, a 39-submission cut of SEC's real 2026q3 data set) staged,
//! its edges made, and each compared with `expected.json` (the unchanged Python provider on
//! the same zip and resolver — `gen_expected.py`) column by column; then the filing-quarter
//! commit: first write, a known release, a re-observation and a revision.

use std::collections::{BTreeMap, HashMap};
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::{Value, json};
use stock_analysis::relations_lake::edge_id;
use stock_domain::canonical::{RELATIONS_DATASET, relations_batch, validate_partition};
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
    commit_quarter(root, DATA_SET, revision, stamps(), false, |sink| {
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
