//! End to end on a synthetic lake: bars + staged inputs → ingest → compute → commit → read.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use arrow::array::{ArrayRef, Int64Array, RecordBatch, StringArray, UInt8Array, UInt32Array};
use chrono::{Datelike, NaiveDate, Weekday};
use serde_json::{Value, json};
use stock_analysis::bars::load_d1;
use stock_analysis::compute::{
    self, Inputs, commit_outputs, lake_closes, read_periods, read_references,
};
use stock_analysis::ingest::{ingest_periods, ingest_reference};
use stock_analysis::read::{Snapshot, merge_deep, periods_for};
use stock_analysis::staging::{
    PeriodReceipt, PeriodRow, ReferenceRow, period_batch, period_rows, read_staging,
};
use stock_analysis::time::{date32, market_tz};
use stock_domain::arrow_schema::{Timeframe, bars_schema};
use stock_lake::analysis_schema::{
    PERIOD_NUMBER_COLUMNS, REFERENCE_NUMBER_COLUMNS, REFERENCE_TEXT_COLUMNS,
};
use stock_lake::commit::{CommitRequest, commit_partition};

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> TempDir {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let path = std::env::temp_dir().join(format!("sa-{tag}-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&path).expect("temp dir");
        TempDir(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const DAY_NS: i64 = 86_400_000_000_000;

fn sessions(n: usize) -> Vec<NaiveDate> {
    let mut out = Vec::new();
    let mut day = NaiveDate::from_ymd_opt(2025, 6, 2).expect("date");
    while out.len() < n {
        if !matches!(day.weekday(), Weekday::Sat | Weekday::Sun) {
            out.push(day);
        }
        day = day.succ_opt().expect("next");
    }
    out
}

/// `(id, closes)` → committed `bars.v1` month partitions (KR session open 09:00 KST = 00:00 UTC).
fn write_bars(lake: &Path, series: &[(&str, Vec<i64>)], days: &[NaiveDate]) {
    write_market_bars(lake, "KR", series, days);
}

fn write_market_bars(lake: &Path, market: &str, series: &[(&str, Vec<i64>)], days: &[NaiveDate]) {
    let mut months: BTreeMap<String, Vec<(String, i64, i64)>> = BTreeMap::new();
    for (id, closes) in series {
        for (day, close) in days.iter().zip(closes) {
            let ts = if market == "KR" {
                i64::from(date32(*day)) * DAY_NS
            } else {
                day.and_hms_opt(9, 30, 0)
                    .expect("open")
                    .and_local_timezone(market_tz(market).expect("tz"))
                    .single()
                    .expect("local open")
                    .timestamp_nanos_opt()
                    .expect("ns")
            };
            months
                .entry(format!("{:04}-{:02}", day.year(), day.month()))
                .or_default()
                .push(((*id).to_string(), ts, *close));
        }
    }
    for (month, rows) in months {
        let n = rows.len();
        let col = |f: &dyn Fn(&(String, i64, i64)) -> i64| -> ArrayRef {
            Arc::new(Int64Array::from_iter_values(rows.iter().map(f)))
        };
        let columns: Vec<ArrayRef> = vec![
            Arc::new(StringArray::from_iter_values(
                rows.iter().map(|r| r.0.clone()),
            )),
            Arc::new(StringArray::from_iter_values(std::iter::repeat_n(
                market, n,
            ))),
            col(&|r| r.1),
            col(&|r| r.2),
            col(&|r| r.2 + r.2 / 50),
            col(&|r| r.2 - r.2 / 50),
            col(&|r| r.2),
            Arc::new(UInt8Array::from_iter_values(std::iter::repeat_n(0u8, n))),
            col(&|_| 1000),
            Arc::new(Int64Array::from(vec![None::<i64>; n])),
            col(&|r| r.1 + 8 * 3_600_000_000_000),
            Arc::new(StringArray::from_iter_values(std::iter::repeat_n(
                "HEALTHY", n,
            ))),
            Arc::new(StringArray::from_iter_values(std::iter::repeat_n(
                "krx_openapi",
                n,
            ))),
            Arc::new(UInt32Array::from_iter_values(std::iter::repeat_n(0u32, n))),
        ];
        let batch = RecordBatch::try_new(Arc::new(bars_schema(Timeframe::D1)), columns)
            .expect("bars batch");
        commit_partition(&CommitRequest {
            root: lake,
            dataset: "bars",
            partition: &format!("market={market}/tf=D1/period={month}"),
            batches: &[batch],
            schema_version: "bars.v1",
            key_columns: &["instrument_id", "ts_ns", "revision"],
            expected_prev: 0,
            writer_id: "test",
            source_revisions: &["id-scheme:raw".to_string()],
            heartbeat_rows: None,
        })
        .expect("commit bars");
    }
}

fn reference(
    symbol: &str,
    source: &str,
    day: NaiveDate,
    texts: &[(&str, &str)],
    numbers: &[(&str, f64)],
) -> ReferenceRow {
    ReferenceRow {
        instrument_id: symbol.into(),
        market: "KR".into(),
        as_of_date: date32(day),
        source_id: source.into(),
        source_revision: format!("{source}:{day}:{symbol}"),
        texts: REFERENCE_TEXT_COLUMNS
            .iter()
            .map(|c| {
                texts
                    .iter()
                    .find(|(k, _)| k == c)
                    .map(|(_, v)| (*v).to_string())
            })
            .collect(),
        numbers: REFERENCE_NUMBER_COLUMNS
            .iter()
            .map(|c| numbers.iter().find(|(k, _)| k == c).map(|(_, v)| *v))
            .collect(),
        available_at_ns: None,
        shares_basis: None,
        shares_as_of: None,
        equity_as_of: None,
        fiscal_month: None,
        ingested_at_ns: 1,
        quality: "HEALTHY".into(),
        revision: 0,
    }
}

fn annual(symbol: &str, year: i32, net_income: f64, equity: f64) -> PeriodRow {
    let mut numbers = vec![None; PERIOD_NUMBER_COLUMNS.len()];
    let set = |numbers: &mut Vec<Option<f64>>, name: &str, v: f64| {
        let i = PERIOD_NUMBER_COLUMNS
            .iter()
            .position(|c| *c == name)
            .expect("column");
        numbers[i] = Some(v);
    };
    set(&mut numbers, "net_income", net_income);
    set(&mut numbers, "total_equity", equity);
    set(&mut numbers, "revenue", net_income * 10.0);
    set(&mut numbers, "operating_profit", net_income * 1.5);
    set(&mut numbers, "roa_pct", net_income / 100.0);
    PeriodRow {
        instrument_id: symbol.into(),
        market: "KR".into(),
        period: format!("{year}FY"),
        period_type: "ANNUAL".into(),
        fiscal_year: year,
        fiscal_quarter: None,
        statement_scope: "CONSOLIDATED".into(),
        currency: "KRW".into(),
        unit: 1,
        income_basis: Some("ANNUAL".into()),
        cash_flow_basis: Some("ANNUAL".into()),
        flow_receipt: None,
        cash_flow_derivation: None,
        coverage: 0.5,
        proxy_fields: vec![],
        numbers,
        source_id: "opendart_multi_account".into(),
        source_revision: format!("dartmulti:{symbol}:{year}"),
        available_date: Some(date32(
            NaiveDate::from_ymd_opt(year + 1, 3, 20).expect("date"),
        )),
        ingested_at_ns: 2,
        quality: "HEALTHY".into(),
        revision: 0,
    }
}

fn receipt_fixture() -> Value {
    serde_json::from_str(include_str!("fixtures/fundamental_receipts.json"))
        .expect("provider fixture")
}

fn export_valuation_fixture(name: &str, documents: &[serde_json::Map<String, Value>]) {
    if let Some(root) = std::env::var_os("SB6_NATIVE_VALUATION_FIXTURE_DIR") {
        let root = PathBuf::from(root);
        assert!(
            root.starts_with(std::env::temp_dir()),
            "fixture output must be isolated"
        );
        assert!(root.is_dir(), "caller owns the fixture directory");
        std::fs::write(
            root.join(name),
            serde_json::to_vec(documents).expect("fixture JSON"),
        )
        .expect("fixture write");
    }
}

/// Rows generated by the actual Python provider normalizers and period_row writer.
fn fixture_staging(tmp: &Path, market: &str, legacy: bool) -> Vec<PeriodRow> {
    let fixture = receipt_fixture();
    fixture_staging_from(tmp, market, legacy, &fixture)
}

fn fixture_staging_from(tmp: &Path, market: &str, legacy: bool, fixture: &Value) -> Vec<PeriodRow> {
    let cases: Vec<_> = fixture["cases"]
        .as_array()
        .expect("cases")
        .iter()
        .filter(|c| c["row"]["market"] == market)
        .collect();
    let columns: Vec<_> = cases[0]["row"]
        .as_object()
        .expect("row")
        .keys()
        .filter(|k| {
            !legacy || !k.starts_with("flow_receipt") && !k.starts_with("cash_flow_derivation")
        })
        .cloned()
        .collect();
    let path = tmp.join(format!("{market}-{legacy}.sqlite"));
    let conn = rusqlite::Connection::open(&path).expect("staging");
    let mut reference_columns = vec![
        "instrument_id",
        "market",
        "as_of_date",
        "source_id",
        "source_revision",
        "available_at_ns",
        "ingested_at_ns",
        "quality",
    ];
    reference_columns.extend(REFERENCE_TEXT_COLUMNS);
    reference_columns.extend(REFERENCE_NUMBER_COLUMNS);
    conn.execute(
        &format!(
            "CREATE TABLE reference_rows ({})",
            reference_columns.join(", ")
        ),
        [],
    )
    .expect("reference ddl");
    conn.execute(
        &format!("CREATE TABLE period_rows ({})", columns.join(", ")),
        [],
    )
    .expect("period ddl");
    for case in cases {
        let values: Vec<rusqlite::types::Value> = columns
            .iter()
            .map(|k| match &case["row"][k] {
                Value::Null => rusqlite::types::Value::Null,
                Value::String(s) => rusqlite::types::Value::Text(s.clone()),
                Value::Number(n) => n.as_i64().map_or_else(
                    || rusqlite::types::Value::Real(n.as_f64().expect("number")),
                    rusqlite::types::Value::Integer,
                ),
                _ => panic!("scalar staging column"),
            })
            .collect();
        conn.execute(
            &format!(
                "INSERT INTO period_rows ({}) VALUES ({})",
                columns.join(", "),
                vec!["?"; columns.len()].join(", ")
            ),
            rusqlite::params_from_iter(values),
        )
        .expect("insert");
    }
    drop(conn);
    read_staging(&path, market)
        .expect("native staging reader")
        .1
}

#[test]
fn original_account_durations_exclusions_and_both_pins_survive_native_pipeline() {
    let tmp = TempDir::new("piotroski-periods");
    let fixture: Value =
        serde_json::from_str(include_str!("fixtures/piotroski_account_periods.json"))
            .expect("actual provider fixture");
    let canonical = tmp.0.join("canonical");
    let lake = tmp.0.join("analysis");
    let days = sessions(500);
    let expected = fixture["expected"].as_array().expect("expected");
    let series: Vec<_> = expected
        .iter()
        .map(|case| {
            (
                case["symbol"].as_str().expect("symbol"),
                vec![10_000; days.len()],
            )
        })
        .collect();
    write_market_bars(&canonical, "US", &series, &days);
    let rows = fixture_staging_from(&tmp.0, "US", false, &fixture);
    let original: Vec<_> = rows.iter().map(|r| r.flow_receipt.clone()).collect();
    ingest_periods(&lake, "US", &rows).expect("original periods");
    let bars = load_d1(&canonical, "US", 26).expect("bars");
    let inputs = Inputs {
        market: "US",
        bars: &bars,
        references: vec![],
        periods: read_periods(&lake, "US").expect("periods"),
        benchmark: BTreeMap::new(),
        benchmark_kosdaq: BTreeMap::new(),
        computed_at_ns: (i64::from(date32(*days.last().expect("last"))) + 1) * DAY_NS,
        statements: Default::default(),
    };
    let output = compute::compute(&inputs).expect("compute");
    // The version stage 1 commits (`compute::commit_outputs`, `analysis_universe.v4` since RPT-FYE
    // 7d1d32dce added `fiscal_month`).
    assert_eq!(
        output.universe.schema().as_ref(),
        &stock_lake::analysis_schema::analysis_universe_schema_v4()
    );
    let old_schema = stock_lake::analysis_schema::analysis_universe_schema_v2();
    let old_columns = old_schema
        .fields()
        .iter()
        .map(|f| {
            output
                .universe
                .column_by_name(f.name())
                .expect("v2 field")
                .clone()
        })
        .collect();
    let old = RecordBatch::try_new(Arc::new(old_schema), old_columns).expect("old v2 batch");
    let part = format!(
        "market=US/date={}",
        days.last().expect("last").format("%Y-%m-%d")
    );
    let old_generation = commit_partition(&CommitRequest {
        root: &lake,
        dataset: "analysis_universe",
        partition: &part,
        batches: &[old],
        schema_version: "analysis_universe.v2",
        key_columns: &["instrument_id", "as_of_date"],
        expected_prev: 0,
        writer_id: "test",
        source_revisions: &["id-scheme:raw".into()],
        heartbeat_rows: None,
    })
    .expect("original v2 generation");
    let dir = lake.join("analysis_universe").join(&part);
    let manifest_path = stock_lake::layout::manifest_path(&dir, old_generation.generation());
    let original_manifest = std::fs::read(&manifest_path).expect("original manifest");
    let original_files: Vec<_> = old_generation
        .files()
        .iter()
        .map(|f| {
            let path = dir
                .join(stock_lake::layout::generation_dir_name(
                    old_generation.generation(),
                ))
                .join(f.path());
            let bytes = std::fs::read(&path).expect("original parquet");
            (path, bytes)
        })
        .collect();
    let old_doc = Snapshot::load(&lake, "US")
        .expect("v2 load")
        .expect("snapshot")
        .document("PIO1")
        .expect("valid v2")
        .expect("document");
    assert!(old_doc["piotroski"]["rule_version"].is_null());
    assert!(old_doc["piotroski"]["component_reasons"].is_null());
    commit_outputs(&lake, "US", output, &[]).expect("commit");
    assert_eq!(
        std::fs::read(&manifest_path).expect("unchanged manifest"),
        original_manifest
    );
    for (path, bytes) in original_files {
        assert_eq!(std::fs::read(path).expect("unchanged parquet"), bytes);
    }
    let snap = Snapshot::load(&lake, "US")
        .expect("load")
        .expect("snapshot");
    // The desk's census (DESK-1101-RUN P3-3): the snapshot counts itself alive with the bytes of
    // its kept batches (other tests may hold more at once).
    assert!(snap.held_bytes() > 0 && snap.held_period_rows() > 0);
    let (alive, bytes) = stock_analysis::read::live_snapshots();
    assert!(alive >= 1 && bytes >= snap.held_bytes());
    let mut documents = vec![];
    for case in expected {
        let doc = snap
            .document(case["symbol"].as_str().expect("symbol"))
            .expect("valid")
            .expect("present");
        let actual = &doc["piotroski"];
        let want = &case["snapshot"];
        if want.is_null() {
            assert!(actual.is_null(), "{}", case["case"]);
            assert!(
                doc["missing_capabilities"]
                    .as_array()
                    .expect("missing")
                    .contains(&case["blank_reason"])
            );
        } else {
            for name in [
                "f_score",
                "coverage",
                "components",
                "missing_components",
                "component_reasons",
                "cfo_proxy_used",
                "rule_version",
                "period_basis",
                "fundamentals_revision",
                "prior_fundamentals_revision",
            ] {
                assert_eq!(actual[name], want[name], "{} {name}", case["case"]);
            }
            let evidence = doc["evidence"]["sections"]
                .as_array()
                .expect("sections")
                .iter()
                .find(|s| s["section"] == "fundamentals")
                .expect("source");
            assert!(
                evidence["member_revisions"]
                    .as_array()
                    .expect("pins")
                    .contains(&actual["fundamentals_revision"])
            );
            assert!(
                evidence["member_revisions"]
                    .as_array()
                    .expect("pins")
                    .contains(&actual["prior_fundamentals_revision"])
            );
        }
        documents.push(doc);
    }
    export_valuation_fixture("piotroski_account_period_documents.json", &documents);
    assert_eq!(
        read_periods(&lake, "US")
            .expect("unchanged")
            .iter()
            .map(|r| r.flow_receipt.clone())
            .collect::<Vec<_>>(),
        original
    );

    // Corrupt exclusions cannot be served as a complete score or silently disappear.
    let mut damaged = compute::compute(&inputs).expect("compute");
    let index = damaged
        .universe
        .schema()
        .index_of("piotroski_component_reasons")
        .expect("reasons");
    let mut columns = damaged.universe.columns().to_vec();
    columns[index] = Arc::new(StringArray::from(vec![
        Some("[]");
        damaged.universe.num_rows()
    ]));
    damaged.universe =
        RecordBatch::try_new(damaged.universe.schema(), columns).expect("tampered batch");
    commit_outputs(&lake, "US", damaged, &[]).expect("isolated corrupt generation");
    let bad = Snapshot::load(&lake, "US")
        .expect("load")
        .expect("snapshot");
    assert!(bad.document("PIO1").is_err());
    assert!(bad.document("PIO0").expect("valid unaffected").is_some());
}

#[test]
fn selected_provider_receipts_survive_native_staging_parquet_and_stage1_document() {
    let tmp = TempDir::new("receipt-pipeline");
    let lake = tmp.0.join("analysis");
    for market in ["US", "KR"] {
        let original = fixture_staging(&tmp.0, market, false);
        let expected = if market == "US" { 11 } else { 2 };
        assert_eq!(original.len(), expected);
        let batch = period_batch(&original).expect("receipt batch");
        assert!(batch.schema().index_of("flow_receipt").is_ok());
        assert_eq!(period_rows(&batch).expect("decode batch"), original);
        let first = ingest_periods(&lake, market, &original).expect("commit receipt rows");
        assert_eq!(first.added, expected);
        let reloaded = read_periods(&lake, market).expect("committed receipt rows");
        for row in &original {
            assert!(reloaded.iter().any(|r| r == row));
        }
        assert_eq!(
            ingest_periods(&lake, market, &original)
                .expect("same input")
                .added,
            0
        );
    }
    // Actual compute → committed universe → serving projection preserves both source proofs.
    let canonical = tmp.0.join("canonical");
    let days = sessions(500);
    for market in ["KR", "US"] {
        let periods = read_periods(&lake, market).expect("periods");
        let symbols: std::collections::BTreeSet<_> =
            periods.iter().map(|r| r.instrument_id.as_str()).collect();
        let series: Vec<_> = symbols
            .iter()
            .map(|s| (*s, vec![10_000; days.len()]))
            .collect();
        write_market_bars(&canonical, market, &series, &days);
        let bars = load_d1(&canonical, market, 26).expect("bars");
        let inputs = Inputs {
            market,
            bars: &bars,
            references: vec![],
            periods,
            benchmark: BTreeMap::new(),
            benchmark_kosdaq: BTreeMap::new(),
            computed_at_ns: (i64::from(date32(*days.last().expect("last"))) + 1) * DAY_NS,
            statements: Default::default(),
        };
        let out = compute::compute(&inputs).expect("compute");
        commit_outputs(&lake, market, out, &[]).expect("universe commit");
        let snapshot = Snapshot::load(&lake, market)
            .expect("snapshot")
            .expect("rows");
        // The snapshot decodes a symbol's period rows when asked: the rows, in the order,
        // that decoding the whole committed dataset up front gave.
        let committed = read_periods(&lake, market).expect("periods");
        let mut grouped: BTreeMap<&str, Vec<&PeriodRow>> = BTreeMap::new();
        for row in &committed {
            grouped
                .entry(row.instrument_id.as_str())
                .or_default()
                .push(row);
        }
        // A few instruments' read gives the same rows, in the same order, of every instrument.
        let symbols: Vec<&str> = grouped.keys().copied().collect();
        let (_, picked) = periods_for(&lake, market, Some(symbols.as_slice()))
            .expect("periods_for")
            .expect("committed");
        let (_, every) = periods_for(&lake, market, None)
            .expect("periods_for")
            .expect("committed");
        for (symbol, eager) in &grouped {
            assert_eq!(
                picked[*symbol].iter().collect::<Vec<_>>(),
                *eager,
                "{market} {symbol}"
            );
            assert_eq!(
                every[*symbol].iter().collect::<Vec<_>>(),
                *eager,
                "{market} {symbol}"
            );
        }
        for (symbol, eager) in &grouped {
            let lazy = snapshot.periods_of(symbol).expect("decode on request");
            if snapshot.document(symbol).expect("document").is_none() {
                // Not in the universe: the snapshot keeps no rows of it, as before.
                assert!(lazy.is_empty(), "{market} {symbol}");
                continue;
            }
            assert_eq!(lazy.iter().collect::<Vec<_>>(), *eager, "{market} {symbol}");
        }
        assert!(
            snapshot
                .periods_of("NOT-IN-UNIVERSE")
                .expect("none")
                .is_empty()
        );
        for original in receipt_fixture()["cases"]
            .as_array()
            .expect("cases")
            .iter()
            .filter(|c| c["row"]["market"] == market)
        {
            let doc = snapshot
                .document(original["row"]["instrument_id"].as_str().expect("symbol"))
                .expect("valid")
                .expect("document");
            let displayed = doc["financial_periods"]
                .as_array()
                .expect("periods")
                .iter()
                .find(|p| p["period"] == original["period"]["period"])
                .expect("selected period");
            assert_eq!(
                displayed["cash_flow_derivation"],
                original["period"]["cash_flow_derivation"]
            );
            assert_eq!(
                displayed["flow_receipt"],
                original["period"]["flow_receipt"]
            );
            assert_eq!(
                displayed["operating_cash_flow"],
                original["period"]["operating_cash_flow"]
            );
        }
        if market == "US" {
            let evaluations = snapshot
                .metric_evaluations("ANNUAL_MIX")
                .expect("evaluations");
            let margin = evaluations["metrics"]
                .as_array()
                .expect("metrics")
                .iter()
                .find(|m| m["metric"] == "operating_margin_pct")
                .expect("margin");
            assert!(margin["value"].is_null());
            assert_eq!(margin["status"], "NOT_READY");
            assert!(
                margin["blank_reason"]
                    .as_str()
                    .is_some_and(|s| s.contains("기간 불일치"))
            );
        }
        // The snapshot keeps none of the period rows: it reads them from the generation it was
        // loaded at when a document is built (DESK-1101-RUN P3-3, 11-04) — with that generation's
        // files moved away it cannot answer, and says so; put back, it answers as before. (A
        // fresh snapshot: one that read a symbol keeps its rows for the next documents.)
        let (symbol, eager) = grouped
            .iter()
            .find(|(symbol, _)| snapshot.document(symbol).expect("document").is_some())
            .map(|(symbol, eager)| ((*symbol).to_string(), eager.clone()))
            .expect("a symbol of the universe with periods");
        let snapshot = Snapshot::load(&lake, market)
            .expect("snapshot")
            .expect("rows");
        let generation = snapshot.generations.2.expect("periods committed");
        let dir = lake
            .join("fundamental_periods")
            .join(format!("market={market}"))
            .join(format!("gen-{generation}"));
        let aside = dir.with_extension("aside");
        std::fs::rename(&dir, &aside).expect("move the generation aside");
        let refused = snapshot.periods_of(&symbol);
        std::fs::rename(&aside, &dir).expect("put it back");
        assert!(refused.is_err(), "{market} {symbol}: rows held in memory");
        let read = snapshot.periods_of(&symbol).expect("read again");
        assert_eq!(read.iter().collect::<Vec<_>>(), eager, "{market} {symbol}");
        // Read once, the rows are kept for the next documents: moved aside again, they answer.
        std::fs::rename(&dir, &aside).expect("move the generation aside");
        let kept = snapshot.periods_of(&symbol);
        std::fs::rename(&aside, &dir).expect("put it back");
        assert_eq!(
            kept.expect("kept").iter().collect::<Vec<_>>(),
            eager,
            "{market} {symbol}"
        );
    }
}

#[test]
fn periods_with_unknown_or_future_filing_date_are_not_admitted_to_past_judgments() {
    let known = annual("KNOWN", 2025, 20.0, 100.0);
    let cutoff = known.available_date.expect("filed");
    let mut unknown = known.clone();
    unknown.period = "unknown".into();
    unknown.available_date = None;
    let mut future = known.clone();
    future.period = "future".into();
    future.available_date = Some(cutoff + 1);
    let selected = compute::select_periods_for(&[&unknown, &future, &known], cutoff);
    assert_eq!(selected, [&known]);
    assert!(compute::select_periods_for(&[&unknown, &future, &known], cutoff - 1).is_empty());
}

#[test]
fn valuation_pins_annual_income_quarter_equity_and_actual_share_reference_separately() {
    let tmp = TempDir::new("valuation-pins");
    let canonical = tmp.0.join("canonical");
    let lake = tmp.0.join("analysis");
    let days = sessions(500);
    write_bars(&canonical, &[("VALUE", vec![10_000; days.len()])], &days);
    let last = *days.last().expect("last");
    let mut income = annual("VALUE", 2025, 20.0, 100.0);
    let mut balance = income.clone();
    balance.period = "2026Q2".into();
    balance.period_type = "QUARTERLY".into();
    balance.fiscal_year = 2026;
    balance.fiscal_quarter = Some(2);
    balance.source_revision = "dart-full:quarter-equity".into();
    let equity = PERIOD_NUMBER_COLUMNS
        .iter()
        .position(|n| *n == "total_equity")
        .expect("equity");
    balance.numbers[equity] = Some(400.0);
    // G4: the PER is the last close over the fiscal year's EPS (10,000 / 2 = 5,000), the PBR the
    // close over the latest balance sheet's equity per listed share (10,000 / (400 / 1,000)).
    let eps = PERIOD_NUMBER_COLUMNS
        .iter()
        .position(|n| *n == "eps")
        .expect("eps");
    income.numbers[eps] = Some(2.0);
    income.source_revision = "dart-full:annual-income".into();
    ingest_periods(&lake, "KR", &[income, balance]).expect("periods");
    let shares = reference(
        "VALUE",
        "krx_openapi_daily",
        last,
        &[],
        &[("listed_shares", 1000.0)],
    );
    ingest_reference(&lake, "KR", &[shares]).expect("reference");
    let bars = load_d1(&canonical, "KR", 26).expect("bars");
    let inputs = Inputs {
        market: "KR",
        bars: &bars,
        references: read_references(
            &lake,
            "KR",
            &compute::reference_months(date32(last), date32(last) + 1),
        )
        .expect("refs"),
        periods: read_periods(&lake, "KR").expect("periods"),
        benchmark: BTreeMap::new(),
        benchmark_kosdaq: BTreeMap::new(),
        computed_at_ns: (i64::from(date32(last)) + 1) * DAY_NS,
        statements: Default::default(),
    };
    let output = compute::compute(&inputs).expect("compute");
    let legacy_schema = stock_lake::analysis_schema::analysis_universe_schema_v1();
    let legacy_columns = legacy_schema
        .fields()
        .iter()
        .map(|f| {
            output
                .universe
                .column_by_name(f.name())
                .expect("legacy column")
                .clone()
        })
        .collect();
    let legacy =
        RecordBatch::try_new(Arc::new(legacy_schema), legacy_columns).expect("legacy batch");
    let partition = format!("market=KR/date={}", last.format("%Y-%m-%d"));
    let original = commit_partition(&CommitRequest {
        root: &lake,
        dataset: "analysis_universe",
        partition: &partition,
        batches: &[legacy],
        schema_version: "analysis_universe.v1",
        key_columns: &["instrument_id", "as_of_date"],
        expected_prev: 0,
        writer_id: "test",
        source_revisions: &["id-scheme:raw".into()],
        heartbeat_rows: None,
    })
    .expect("v1 commit");
    let partition_dir = lake.join("analysis_universe").join(&partition);
    let manifest_path = stock_lake::layout::manifest_path(&partition_dir, original.generation());
    let manifest_bytes = std::fs::read(&manifest_path).expect("v1 manifest");
    let original_files: Vec<_> = original
        .files()
        .iter()
        .map(|file| {
            let path = partition_dir
                .join(stock_lake::layout::generation_dir_name(
                    original.generation(),
                ))
                .join(file.path());
            let bytes = std::fs::read(&path).expect("v1 parquet");
            (path, bytes)
        })
        .collect();
    let old = Snapshot::load(&lake, "KR")
        .expect("v1 load")
        .expect("v1 snapshot")
        .document("VALUE")
        .expect("valid")
        .expect("v1 document");
    assert!(old["valuation"]["input_receipt"].is_null());
    assert_eq!(old["valuation"]["per"], 5_000.0);
    commit_outputs(&lake, "KR", output, &[]).expect("v2 commit");
    assert_eq!(
        std::fs::read(&manifest_path).expect("v1 unchanged"),
        manifest_bytes
    );
    for (path, bytes) in original_files {
        assert_eq!(std::fs::read(path).expect("v1 file unchanged"), bytes);
    }
    let snapshot = Snapshot::load(&lake, "KR")
        .expect("snapshot")
        .expect("some");
    let document = snapshot
        .document("VALUE")
        .expect("valid")
        .expect("document");
    let val = &document["valuation"];
    assert_eq!(val["per"].as_f64(), Some(5_000.0));
    assert_eq!(val["pbr"].as_f64(), Some(25_000.0));
    assert_eq!(val["bps"].as_f64(), Some(0.4));
    let retained = &val["input_receipt"]["receipt"];
    assert_eq!(
        retained["metrics"]["per"]["method"],
        "PRICE_OVER_ANNUAL_EPS"
    );
    assert_eq!(
        retained["metrics"]["per"]["inputs"][0]["source_revision"],
        "dart-full:annual-income"
    );
    assert_eq!(
        retained["metrics"]["pbr"]["method"],
        "PRICE_OVER_BOOK_PER_SHARE"
    );
    assert_eq!(
        retained["metrics"]["pbr"]["inputs"][0]["source_revision"],
        "dart-full:quarter-equity"
    );
    assert_eq!(
        retained["metrics"]["bps"]["inputs"][1]["source_id"],
        "krx_openapi_daily"
    );
    assert_eq!(
        retained["metrics"]["bps"]["inputs"][1]["shares_basis_state"],
        "NOT_PRESERVED_BY_REFERENCE_V1"
    );
    assert_eq!(
        val["fundamentals_revision"],
        format!(
            "valuation_inputs:{}",
            val["input_receipt"]["sha256"].as_str().expect("sha")
        )
    );
    let source = val["input_receipt"]["source_utf8"]
        .as_str()
        .expect("source");
    let sha = val["input_receipt"]["sha256"].as_str().expect("sha");
    assert!(
        stock_analysis::valuation_inputs::decode(
            source,
            sha,
            "OTHER",
            "KR",
            &[("per", Some(5_000.0))]
        )
        .is_err()
    );
    assert!(
        stock_analysis::valuation_inputs::decode(source, sha, "VALUE", "KR", &[("per", Some(1.0))])
            .is_err()
    );
    assert!(
        stock_analysis::valuation_inputs::decode(
            &(source.to_string() + " "),
            sha,
            "VALUE",
            "KR",
            &[]
        )
        .is_err()
    );
    export_valuation_fixture("normal.json", &[document]);
}

#[test]
fn original_sec_share_metadata_survives_staging_schema_upgrade_and_native_valuation() {
    let tmp = TempDir::new("reference-metadata");
    let lake = tmp.0.join("analysis");
    let canonical = tmp.0.join("canonical");
    let fixture: Value =
        serde_json::from_str(include_str!("fixtures/reference_metadata_inputs.json"))
            .expect("actual Python producer");
    fixture_staging(&tmp.0, "US", true);
    let staging = tmp.0.join("US-true.sqlite");
    let conn = rusqlite::Connection::open(&staging).expect("staging");
    for name in ["shares_basis", "shares_as_of", "equity_as_of"] {
        conn.execute(
            &format!("ALTER TABLE reference_rows ADD COLUMN {name} TEXT"),
            [],
        )
        .expect("metadata DDL");
    }
    let cases = fixture["cases"].as_array().expect("cases");
    let columns: Vec<_> = cases[0]["row"]
        .as_object()
        .expect("row")
        .keys()
        .cloned()
        .collect();
    let insert = format!(
        "INSERT OR REPLACE INTO reference_rows ({}) VALUES ({})",
        columns.join(", "),
        vec!["?"; columns.len()].join(", ")
    );
    let write = |version: &str| {
        conn.execute("DELETE FROM reference_rows", [])
            .expect("replace isolated staging rows");
        for case in cases {
            let values: Vec<rusqlite::types::Value> = columns
                .iter()
                .map(|name| match &case[version][name] {
                    Value::Null => rusqlite::types::Value::Null,
                    Value::String(s) => rusqlite::types::Value::Text(s.clone()),
                    Value::Number(n) => n.as_i64().map_or_else(
                        || rusqlite::types::Value::Real(n.as_f64().expect("number")),
                        rusqlite::types::Value::Integer,
                    ),
                    _ => panic!("scalar source"),
                })
                .collect();
            conn.execute(&insert, rusqlite::params_from_iter(values))
                .expect("original row write");
        }
    };
    write("legacy_row");
    let legacy = read_staging(&staging, "US").expect("legacy staged").0;
    assert!(legacy.iter().all(|r| !r.has_valuation_metadata()));
    let first = ingest_reference(&lake, "US", &legacy).expect("v1 ingest");
    let partition_dir = lake.join("instrument_reference").join(&first[0].partition);
    let first_generation = first[0].generation.expect("v1 gen");
    let first_manifest = stock_lake::layout::manifest_path(&partition_dir, first_generation);
    let original_manifest = std::fs::read(&first_manifest).expect("v1 bytes");
    let old_manifest: Value = serde_json::from_slice(&original_manifest).expect("manifest");
    assert_eq!(old_manifest["schema_version"], "instrument_reference.v1");
    let old_files: Vec<_> = old_manifest["files"]
        .as_array()
        .expect("files")
        .iter()
        .map(|f| {
            let path = partition_dir
                .join(stock_lake::layout::generation_dir_name(first_generation))
                .join(f["path"].as_str().expect("path"));
            let bytes = std::fs::read(&path).expect("v1 parquet");
            (path, bytes)
        })
        .collect();
    write("row");
    let current = read_staging(&staging, "US").expect("metadata staged").0;
    assert!(current.iter().all(ReferenceRow::has_valuation_metadata));
    let upgraded = ingest_reference(&lake, "US", &current).expect("v2 ingest");
    assert_eq!(upgraded[0].restated, 2);
    let new_manifest: Value = serde_json::from_slice(
        &std::fs::read(stock_lake::layout::manifest_path(
            &partition_dir,
            upgraded[0].generation.expect("v2 gen"),
        ))
        .expect("new manifest"),
    )
    .expect("new JSON");
    assert_eq!(new_manifest["schema_version"], "instrument_reference.v2");
    assert_eq!(
        std::fs::read(&first_manifest).expect("v1 untouched"),
        original_manifest
    );
    for (path, bytes) in old_files {
        assert_eq!(std::fs::read(path).expect("v1 stays"), bytes);
    }
    assert_eq!(
        ingest_reference(&lake, "US", &current).expect("rerun")[0].added,
        0
    );
    let mut references = read_references(&lake, "US", &["2027-04".into()]).expect("lake metadata");
    for (symbol, field) in [("FUTURE_EQUITY", "equity"), ("FUTURE_SHARES", "shares")] {
        let mut row = current[0].clone();
        row.instrument_id = symbol.into();
        row.source_revision = format!("future:{symbol}");
        if field == "equity" {
            row.equity_as_of = Some(date32(NaiveDate::from_ymd_opt(2100, 1, 1).expect("date")));
        } else {
            row.shares_as_of = Some(date32(NaiveDate::from_ymd_opt(2100, 1, 1).expect("date")));
        }
        references.push(row);
    }
    let days = sessions(500);
    let last = *days.last().expect("last");
    let series = [
        "SOURCE_WAVG",
        "SOURCE_COMMON",
        "FUTURE_EQUITY",
        "FUTURE_SHARES",
    ]
    .map(|s| (s, vec![100; days.len()]));
    write_market_bars(&canonical, "US", &series, &days);
    let bars = load_d1(&canonical, "US", 26).expect("bars");
    let inputs = Inputs {
        market: "US",
        bars: &bars,
        references,
        periods: vec![],
        benchmark: BTreeMap::new(),
        benchmark_kosdaq: BTreeMap::new(),
        computed_at_ns: (i64::from(date32(last)) + 1) * DAY_NS,
        statements: Default::default(),
    };
    commit_outputs(
        &lake,
        "US",
        compute::compute(&inputs).expect("compute"),
        &[],
    )
    .expect("computed");
    let snapshot = Snapshot::load(&lake, "US")
        .expect("load")
        .expect("snapshot");
    let mut documents = Vec::new();
    for (symbol, basis) in [
        ("SOURCE_WAVG", "SEC_DILUTED_WAVG"),
        ("SOURCE_COMMON", "SEC_COMMON_OUTSTANDING"),
    ] {
        let doc = snapshot.document(symbol).expect("valid").expect("document");
        assert_eq!(doc["valuation"]["bps"], 40.0);
        assert_eq!(doc["valuation"]["pbr"], 2.5);
        assert_eq!(doc["valuation"]["shares_basis"], basis);
        let nodes = &doc["valuation"]["input_receipt"]["receipt"]["metrics"]["bps"]["inputs"];
        assert_eq!(nodes[0]["field_as_of"], "2025-06-30");
        assert_eq!(nodes[1]["field_as_of"], "2025-09-30");
        assert_eq!(nodes[1]["shares_basis"], basis);
        documents.push(doc);
    }
    for symbol in ["FUTURE_EQUITY", "FUTURE_SHARES"] {
        let doc = snapshot.document(symbol).expect("valid").expect("held");
        assert!(doc["valuation"]["pbr"].is_null() && doc["valuation"]["bps"].is_null());
        assert!(
            doc["valuation"]["input_receipt"]["receipt"]["metrics"]["pbr"]["reason"]
                .as_str()
                .is_some_and(|s| s.contains("판단 기준일 이후"))
        );
    }
    export_valuation_fixture("reference-metadata.json", &documents);
    // A valid Parquet generation with a substituted display denominator still fails at read.
    let mut corrupt = compute::compute(&inputs).expect("same inputs");
    let index = corrupt
        .universe
        .schema()
        .index_of("valuation_bps_shares")
        .expect("shares column");
    let mut columns = corrupt.universe.columns().to_vec();
    columns[index] = Arc::new(arrow::array::Float64Array::from(vec![
        Some(999.0);
        corrupt
            .universe
            .num_rows()
    ]));
    corrupt.universe =
        RecordBatch::try_new(corrupt.universe.schema(), columns).expect("shape valid");
    let bad_root = tmp.0.join("corrupt-view");
    commit_outputs(&bad_root, "US", corrupt, &[]).expect("integrity-valid substituted display");
    let bad = Snapshot::load(&bad_root, "US")
        .expect("load")
        .expect("some");
    assert!(bad.document("SOURCE_WAVG").is_err());
    assert!(
        bad.document("NOT_LISTED")
            .expect("absence differs from corruption")
            .is_none()
    );
    for (symbol, reason) in [
        ("SOURCE_WAVG", "share denominator differs"),
        ("NOT_LISTED", "not in US"),
    ] {
        let result = std::process::Command::new(env!("CARGO_BIN_EXE_stock-analysis"))
            .args(["show", "--market", "US", "--symbol", symbol, "--lake-root"])
            .arg(&bad_root)
            .output()
            .expect("isolated read-only CLI");
        assert_eq!(result.status.code(), Some(2));
        assert!(
            String::from_utf8(result.stderr)
                .expect("stderr")
                .contains(reason)
        );
    }
}

#[test]
fn us_valuation_uses_book_row_shares_only_and_keeps_currency_unknowns() {
    let tmp = TempDir::new("valuation-us");
    let canonical = tmp.0.join("canonical");
    let lake = tmp.0.join("analysis");
    let days = sessions(500);
    let last = *days.last().expect("last");
    let cases = [
        ("CAP_ONLY", Some("USD"), Some("USD"), None),
        ("BOOK_SHARES", Some("USD"), Some("USD"), Some(10.0)),
        ("FOREIGN_BOOK", Some("EUR"), Some("USD"), Some(10.0)),
        ("UNKNOWN_BOOK", None, Some("USD"), Some(10.0)),
        ("UNKNOWN_CAP", Some("USD"), None, None),
    ];
    let series: Vec<_> = cases.iter().map(|c| (c.0, vec![100; days.len()])).collect();
    write_market_bars(&canonical, "US", &series, &days);
    let mut refs = Vec::new();
    for (symbol, currency, cap_currency, shares) in cases {
        let mut book_values = vec![("book_equity", 400.0)];
        if let Some(shares) = shares {
            book_values.push(("listed_shares", shares));
        }
        let book_text: Vec<_> = currency.map(|c| vec![("currency", c)]).unwrap_or_default();
        let cap_text: Vec<_> = cap_currency
            .map(|c| vec![("currency", c)])
            .unwrap_or_default();
        let mut rows = vec![
            reference(
                symbol,
                "sec_companyfacts_book",
                last,
                &book_text,
                &book_values,
            ),
            reference(
                symbol,
                "sec_facts_compact",
                last,
                &book_text,
                &[("listed_shares", 999.0), ("ttm_net_income", 20.0)],
            ),
            reference(
                symbol,
                stock_analysis::compute::US_CAP_SOURCE,
                last,
                &cap_text,
                &[("market_cap", 1000.0)],
            ),
        ];
        for row in &mut rows {
            row.market = "US".into();
        }
        refs.extend(rows);
    }
    ingest_reference(&lake, "US", &refs).expect("refs");
    let bars = load_d1(&canonical, "US", 26).expect("bars");
    let inputs = Inputs {
        market: "US",
        bars: &bars,
        references: refs,
        periods: Vec::new(),
        benchmark: BTreeMap::new(),
        benchmark_kosdaq: BTreeMap::new(),
        computed_at_ns: (i64::from(date32(last)) + 1) * DAY_NS,
        statements: Default::default(),
    };
    commit_outputs(
        &lake,
        "US",
        compute::compute(&inputs).expect("compute"),
        &[],
    )
    .expect("commit");
    let snapshot = Snapshot::load(&lake, "US")
        .expect("snapshot")
        .expect("some");
    let cap = snapshot
        .document("CAP_ONLY")
        .expect("valid")
        .expect("cap only");
    assert_eq!(cap["valuation"]["per"], 50.0);
    assert_eq!(cap["valuation"]["pbr"], 2.5);
    assert!(cap["valuation"]["bps"].is_null());
    assert!(cap["valuation"]["shares_outstanding"].is_null());
    assert_eq!(cap["valuation"].get("shares_basis"), Some(&Value::Null));
    assert_eq!(
        cap["valuation"]["input_receipt"]["receipt"]["metrics"]["pbr"]["method"],
        "MARKET_CAP_OVER_BOOK_EQUITY"
    );
    let shared = snapshot
        .document("BOOK_SHARES")
        .expect("valid")
        .expect("book shares");
    assert_eq!(shared["valuation"]["bps"], 40.0);
    assert_eq!(shared["valuation"]["pbr"], 2.5);
    assert_eq!(shared["valuation"]["shares_outstanding"], 10.0);
    assert_eq!(shared["valuation"]["shares_basis"], "sec_companyfacts_book");
    assert_eq!(
        shared["valuation"]["input_receipt"]["receipt"]["metrics"]["bps"]["inputs"][1]["source_id"],
        "sec_companyfacts_book"
    );
    for symbol in ["FOREIGN_BOOK", "UNKNOWN_BOOK", "UNKNOWN_CAP"] {
        let held = snapshot.document(symbol).expect("valid").expect("held");
        assert!(held["valuation"]["per"].is_null());
        assert!(held["valuation"]["pbr"].is_null());
        assert!(held["valuation"]["bps"].is_null());
        assert!(held["valuation"]["shares_outstanding"].is_null());
        assert!(
            held["valuation"]["input_receipt"]["receipt"]["metrics"]["pbr"]["reason"]
                .as_str()
                .is_some_and(|s| s.contains("통화"))
        );
    }
}

#[test]
fn native_currency_conflict_and_scaled_denominator_overflow_are_not_normal_values() {
    let tmp = TempDir::new("valuation-invalid");
    let canonical = tmp.0.join("canonical");
    let lake = tmp.0.join("analysis");
    let days = sessions(500);
    let mut currency = annual("FOREIGN", 2025, 20.0, 100.0);
    currency.currency = "EUR".into();
    let mut overflow = annual("OVERFLOW", 2025, 20.0, 100.0);
    overflow.unit = 1000;
    for name in ["net_income", "total_equity"] {
        let index = PERIOD_NUMBER_COLUMNS
            .iter()
            .position(|n| *n == name)
            .expect("column");
        overflow.numbers[index] = Some(1e308);
    }
    let mut unknown = annual("UNKNOWN_SCOPE", 2025, 20.0, 100.0);
    unknown.statement_scope = "UNKNOWN".into();
    // Each case files an EPS, so its blank is the guard's, never a missing EPS; the overflow's is
    // so small that the close over it leaves the range (the PER reads the EPS, not the income).
    let eps = PERIOD_NUMBER_COLUMNS
        .iter()
        .position(|n| *n == "eps")
        .expect("eps");
    currency.numbers[eps] = Some(2.0);
    overflow.numbers[eps] = Some(1e-320);
    unknown.numbers[eps] = Some(2.0);
    let periods = vec![currency, overflow, unknown];
    let last = *days.last().expect("last");
    let series: Vec<_> = periods
        .iter()
        .map(|p| (p.instrument_id.as_str(), vec![10_000; days.len()]))
        .collect();
    write_bars(&canonical, &series, &days);
    let references: Vec<_> = periods
        .iter()
        .map(|p| {
            reference(
                &p.instrument_id,
                "krx_openapi_daily",
                last,
                &[],
                &[("listed_shares", 1000.0)],
            )
        })
        .collect();
    ingest_periods(&lake, "KR", &periods).expect("periods");
    ingest_reference(&lake, "KR", &references).expect("refs");
    let bars = load_d1(&canonical, "KR", 26).expect("bars");
    let inputs = Inputs {
        market: "KR",
        bars: &bars,
        references,
        periods,
        benchmark: BTreeMap::new(),
        benchmark_kosdaq: BTreeMap::new(),
        computed_at_ns: (i64::from(date32(last)) + 1) * DAY_NS,
        statements: Default::default(),
    };
    commit_outputs(
        &lake,
        "KR",
        compute::compute(&inputs).expect("compute"),
        &[],
    )
    .expect("commit");
    let snapshot = Snapshot::load(&lake, "KR")
        .expect("snapshot")
        .expect("some");
    let mut export = Vec::new();
    for (symbol, reason) in [
        ("FOREIGN", "통화 불일치"),
        ("OVERFLOW", "산술 범위"),
        ("UNKNOWN_SCOPE", "범위 미확인"),
    ] {
        let doc = snapshot.document(symbol).expect("valid").expect("document");
        for metric in ["per", "pbr", "bps"] {
            assert!(doc["valuation"][metric].is_null());
        }
        let per = &doc["valuation"]["input_receipt"]["receipt"]["metrics"]["per"];
        assert_eq!(per["state"], "NOT_READY");
        assert!(per["reason"].as_str().is_some_and(|s| s.contains(reason)));
        assert!(per["inputs"].as_array().is_some_and(|i| !i.is_empty()));
        export.push(doc);
    }
    export_valuation_fixture("invalid.json", &export);
}

#[test]
fn receipt_schema_upgrade_keeps_v1_generation_and_legacy_unknowns() {
    let tmp = TempDir::new("receipt-upgrade");
    let lake = tmp.0.join("analysis");
    let old = fixture_staging(&tmp.0, "US", true);
    assert!(old.iter().all(|r| !r.has_receipts()));
    let old_batch = period_batch(&old).expect("v1");
    assert!(old_batch.schema().index_of("flow_receipt").is_err());
    assert_eq!(period_rows(&old_batch).expect("v1 read"), old);
    let first = ingest_periods(&lake, "US", &old).expect("legacy commit");
    let partition = stock_analysis::ingest::periods_partition("US");
    let old_manifest = stock_lake::layout::manifest_path(
        &lake.join("fundamental_periods").join(&partition),
        first.generation.expect("gen"),
    );
    let before = std::fs::read(&old_manifest).expect("old manifest");
    let manifest: Value = serde_json::from_slice(&before).expect("manifest");
    let original_files: Vec<_> = manifest["files"]
        .as_array()
        .expect("files")
        .iter()
        .map(|f| {
            let path = lake
                .join("fundamental_periods")
                .join(&partition)
                .join(stock_lake::layout::generation_dir_name(
                    first.generation.expect("gen"),
                ))
                .join(f["path"].as_str().expect("file path"));
            let bytes = std::fs::read(&path).expect("old parquet");
            (path, bytes)
        })
        .collect();
    assert_eq!(
        serde_json::from_slice::<Value>(&before).expect("manifest")["schema_version"],
        "fundamental_periods.v1"
    );
    let current = fixture_staging(&tmp.0, "US", false);
    let second = ingest_periods(&lake, "US", &current).expect("upgrade");
    assert_eq!(second.restated, current.len());
    let upgraded = read_periods(&lake, "US").expect("v2 committed");
    assert_eq!(upgraded.len(), old.len() + current.len());
    assert_eq!(
        upgraded.iter().filter(|r| r.has_receipts()).count(),
        current.len()
    );
    assert_eq!(std::fs::read(&old_manifest).expect("old stays"), before);
    for (path, bytes) in original_files {
        assert_eq!(std::fs::read(path).expect("old parquet stays"), bytes);
    }
    assert_eq!(
        ingest_periods(&lake, "US", &current).expect("rerun").added,
        0
    );
}

#[test]
fn source_hash_period_binding_and_cash_difference_corruption_are_rejected() {
    let tmp = TempDir::new("receipt-corrupt");
    for market in ["US", "KR"] {
        let original = fixture_staging(&tmp.0, market, false);
        let row = original
            .iter()
            .find(|r| r.fiscal_quarter == Some(2))
            .expect("Q2");
        let (receipt, name) = if market == "US" {
            (
                row.flow_receipt.as_ref().expect("SEC receipt"),
                "flow_receipt",
            )
        } else {
            (
                row.cash_flow_derivation.as_ref().expect("KR receipt"),
                "cash_flow_derivation",
            )
        };
        assert!(
            PeriodReceipt::from_source(
                receipt.source().to_string() + " ",
                receipt.sha256().into(),
                name
            )
            .is_err()
        );
        assert!(PeriodReceipt::from_source(receipt.source().into(), "0".repeat(64), name).is_err());
        let mut bad = row.clone();
        bad.currency = "BAD".into();
        assert!(period_batch(&[bad]).is_err());
        let mut bad = row.clone();
        let index = PERIOD_NUMBER_COLUMNS
            .iter()
            .position(|n| *n == "operating_cash_flow")
            .expect("cfo");
        bad.numbers[index] = Some(123.0);
        assert!(period_batch(&[bad]).is_err());
        assert!(row.validate_receipts().is_ok());
    }
}

#[test]
fn stage1_pipeline_end_to_end() {
    let tmp = TempDir::new("pipeline");
    let canonical = tmp.0.join("lake/canonical");
    let analysis = tmp.0.join("lake/analysis");
    let days = sessions(300);
    let flat: Vec<i64> = (0..300).map(|i| 10_000 + (i % 7) * 10).collect();
    // A 2:1 split at session 200: the close halves (outside the ±30 % daily limit).
    let split: Vec<i64> = (0..300)
        .map(|i| if i < 200 { 20_000 + i * 2 } else { 10_000 + i })
        .collect();
    let bench: Vec<i64> = (0..300).map(|i| 2_500 + (i % 11) * 3).collect();
    write_bars(
        &canonical,
        &[("AAA", flat), ("BBB", split), ("KOSPI", bench)],
        &days,
    );

    let last = *days.last().expect("sessions");
    let refs = vec![
        reference(
            "AAA",
            "kis_sector_master",
            last,
            &[
                ("name", "에이"),
                ("sector", "전기·전자"),
                ("board", "KOSPI"),
            ],
            &[],
        ),
        reference(
            "BBB",
            "kis_sector_master",
            last,
            &[("name", "비"), ("sector", "전기·전자"), ("board", "KOSPI")],
            &[],
        ),
        reference(
            "AAA",
            "krx_openapi_daily",
            last,
            &[("name", "에이")],
            &[("listed_shares", 1_000_000.0), ("market_cap", 1.0e10)],
        ),
        reference(
            "BBB",
            "krx_openapi_daily",
            last,
            &[("name", "비")],
            &[("listed_shares", 2_000_000.0)],
        ),
    ];
    let mut periods = vec![
        annual("AAA", 2024, 1.0e8, 5.0e9),
        annual("AAA", 2025, 2.0e8, 5.0e9),
        annual("BBB", 2025, -1.0e8, 1.0e9),
    ];
    // The filed EPS = net income ÷ listed shares here (G4: the PER is the close over the EPS).
    let eps = PERIOD_NUMBER_COLUMNS
        .iter()
        .position(|n| *n == "eps")
        .expect("eps");
    for (period, value) in periods.iter_mut().zip([100.0, 200.0, -50.0]) {
        period.numbers[eps] = Some(value);
    }
    let r = ingest_reference(&analysis, "KR", &refs).expect("ingest reference");
    assert_eq!(r.iter().map(|p| p.added).sum::<usize>(), 4);
    let p = ingest_periods(&analysis, "KR", &periods).expect("ingest periods");
    assert_eq!(p.added, 3);
    // Re-ingesting the same facts adds nothing; a restated value is a new revision.
    assert_eq!(
        ingest_periods(&analysis, "KR", &periods)
            .expect("again")
            .added,
        0
    );
    let mut restated = periods.clone();
    restated[0].coverage = 0.6;
    let again = ingest_periods(&analysis, "KR", &restated).expect("restate");
    assert_eq!((again.added, again.restated, again.rows), (1, 1, 4));

    let tz = market_tz("KR").expect("tz");
    let bars = load_d1(&canonical, "KR", 26).expect("bars");
    let computed_at = (i64::from(date32(last)) + 1) * DAY_NS;
    let inputs = Inputs {
        market: "KR",
        bars: &bars,
        references: read_references(
            &analysis,
            "KR",
            &compute::reference_months(date32(last), date32(last) + 1),
        )
        .expect("refs"),
        periods: read_periods(&analysis, "KR").expect("periods"),
        benchmark: lake_closes(&bars, tz, "KOSPI"),
        benchmark_kosdaq: BTreeMap::new(),
        computed_at_ns: computed_at,
        statements: Default::default(),
    };
    let out = compute::compute(&inputs).expect("compute");
    assert_eq!(out.as_of_date, date32(last));
    assert_eq!(
        out.universe.num_rows(),
        2,
        "the benchmark is not an instrument of the universe"
    );
    assert_eq!(
        out.evaluations.num_rows(),
        2 * stock_analysis::evaluate::METRICS.len()
    );
    let reports = commit_outputs(&analysis, "KR", out, &[]).expect("commit");
    assert!(reports.iter().all(|r| r.written));
    // The same inputs again: nothing new is written.
    let again = compute::compute(&inputs).expect("compute again");
    assert!(
        commit_outputs(&analysis, "KR", again, &[])
            .expect("commit again")
            .iter()
            .all(|r| !r.written)
    );

    let snap = Snapshot::load(&analysis, "KR")
        .expect("load")
        .expect("snapshot");
    let a = snap.document("AAA").expect("valid").expect("AAA");
    let b = snap.document("BBB").expect("valid").expect("BBB");
    // AAA: market cap = close × KRX listed shares; PER = close / FY2025 EPS and PBR = close /
    // (equity / listed shares) — here the same numbers as cap / net income and cap / equity.
    let close = a["market_snapshot"]["price"].as_f64().expect("close");
    let cap = a["identity"]["market_cap_krw"].as_f64().expect("cap");
    assert!((cap - close * 1_000_000.0).abs() < 1e-6);
    assert!((a["valuation"]["per"].as_f64().expect("per") - cap / 2.0e8).abs() < 1e-9);
    assert!((a["valuation"]["pbr"].as_f64().expect("pbr") - cap / 5.0e9).abs() < 1e-9);
    assert_eq!(a["technicals"]["series_break_date"], Value::Null);
    // BBB: bars before the split are not used, and the cut is stated.
    assert_eq!(b["technicals"]["bar_count"].as_i64(), Some(100));
    assert_eq!(
        b["technicals"]["series_break_date"].as_str(),
        Some(days[200].format("%Y-%m-%d").to_string().as_str())
    );
    let price_section = b["evidence"]["sections"]
        .as_array()
        .expect("sections")
        .iter()
        .find(|s| s["section"] == "price_bars")
        .cloned()
        .expect("price_bars");
    assert!(
        price_section["blank_reason"]
            .as_str()
            .is_some_and(|r| r.contains("불연속"))
    );
    // A loss: no PER, and the reason says why.
    assert_eq!(b["valuation"]["per"], Value::Null);
    assert!(
        b["valuation"]["blank_reason"]
            .as_str()
            .is_some_and(|r| r.contains("0 이하"))
    );
    // Deep sections are declared, not left silent.
    let news = b["evidence"]["sections"]
        .as_array()
        .expect("sections")
        .iter()
        .find(|s| s["section"] == "news")
        .cloned()
        .expect("news");
    assert_eq!(news["health"], "UNSUPPORTED");
    let evals = snap.metric_evaluations("AAA").expect("evaluations");
    assert_eq!(evals["metrics"].as_array().map(Vec::len), Some(13));
    assert_eq!(evals["metrics"][0]["metric"], "per");
    // Two instruments in the sector is under the minimum sample: NOT_READY with the reason.
    assert_eq!(evals["metrics"][0]["sector"]["status"], "NOT_READY");

    // Laying a deep analysis over stage 1.
    let deep_old = json!({
        "analysis_id": "analysis_deep",
        "revision": "company_analysis:stock_analyze_once.v1",
        "pit_cutoff": "2025-06-10T00:00:00+00:00",
        "evidence": {"pit_cutoff": "2025-06-10T00:00:00+00:00", "sections": [
            {"section": "news", "health": "LIVE", "source": "naver"},
            {"section": "price_bars", "health": "LIVE", "source": "kis"}]},
        "identity": {"symbol": "AAA", "market": "KR", "name": "에이", "ceo_name": "대표"},
        "market_snapshot": {"price": 1.0, "price_as_of": "2025-06-10T00:00:00+00:00"},
        "valuation": {"price": 1.0, "per": 99.0, "pbr": 99.0, "kis_reference_pbr": 1.5},
        "news": [{"title": "기사"}],
        "financial_periods": [{"period": "2026FY", "period_type": "ANNUAL", "fiscal_year": 2026}],
    });
    let (merged, report) = merge_deep(deep_old.as_object().expect("object"), &a);
    assert!(report.price_from_stage1 && !report.financials_from_stage1);
    assert_eq!(merged["news"], deep_old["news"], "deep sections kept");
    assert_eq!(merged["identity"]["ceo_name"], "대표");
    assert_eq!(merged["market_snapshot"]["price"].as_f64(), Some(close));
    assert_eq!(
        merged["financial_periods"], deep_old["financial_periods"],
        "newer deep statements kept"
    );
    assert!(
        merged["analysis_id"]
            .as_str()
            .is_some_and(|id| id.starts_with("analysis_deep+"))
    );
    let mut deep_new = deep_old.clone();
    deep_new["market_snapshot"]["price_as_of"] = json!("2099-01-01T00:00:00+00:00");
    let (kept, report) = merge_deep(deep_new.as_object().expect("object"), &a);
    assert!(!report.price_from_stage1);
    assert_eq!(kept["market_snapshot"]["price"].as_f64(), Some(1.0));
    // G4: the valuation is stage 1's even under a newer deep price; the deep's vendor reference
    // rides along.
    for doc in [&merged, &kept] {
        assert_eq!(doc["valuation"]["price"], a["valuation"]["price"]);
        assert_eq!(doc["valuation"]["per"], a["valuation"]["per"]);
        assert_eq!(doc["valuation"]["kis_reference_pbr"].as_f64(), Some(1.5));
    }
    assert_eq!(
        kept["analysis_id"], "analysis_deep",
        "nothing taken: the deep id stands"
    );
}

// ── the price basis (DAT-13) ────────────────────────────────────────────────

/// `instrument`'s `analysis_universe` row: `(bar_count, series_break_date, bar_revision)`.
fn universe_row(batch: &RecordBatch, instrument: &str) -> (i32, Option<i32>, Option<String>) {
    use arrow::array::{Array, Date32Array, Int32Array};
    let column = |name: &str| batch.column_by_name(name).expect(name).clone();
    let ids = column("instrument_id");
    let ids = ids.as_any().downcast_ref::<StringArray>().expect("ids");
    let at = (0..ids.len())
        .find(|i| ids.value(*i) == instrument)
        .expect("instrument row");
    let count = column("bar_count");
    let count = count.as_any().downcast_ref::<Int32Array>().expect("count");
    let cut = column("series_break_date");
    let cut = cut.as_any().downcast_ref::<Date32Array>().expect("cut");
    let revision = column("bar_revision");
    let revision = revision
        .as_any()
        .downcast_ref::<StringArray>()
        .expect("rev");
    (
        count.value(at),
        cut.is_valid(at).then(|| cut.value(at)),
        revision
            .is_valid(at)
            .then(|| revision.value(at).to_string()),
    )
}

/// The KR session date of a bar labelled at 00:00 UTC (09:00 KST).
fn date32_of(ts_ns: i64) -> i32 {
    i32::try_from(ts_ns.div_euclid(DAY_NS)).expect("date")
}

/// Stage 1 reads each lane on its price basis (`compute` module doc, "Series break"): a
/// ledger whose rows reach no lane leaves both output batches bit for bit as before; a
/// knowable 2:1 split of `BBB` joins its history — no cut, every session counted, the factor
/// revision in `bar_revision` — while `AAA`'s row does not move; before the split's row was
/// received (PIT) `BBB` is cut at the split exactly as without a ledger.
#[test]
fn stage1_reads_each_lane_on_its_price_basis() {
    use stock_analysis::edge::MarketBasis;
    use stock_analysis::price_basis::{self, BasisLineage, Ledger};
    use stock_data::adjust::{Knowable, Ratio, RawAction};
    use stock_domain::canonical::CorporateActionKind;
    use stock_domain::market::MarketId;
    use stock_domain::quality::Quality;

    let tmp = TempDir::new("pipeline-basis");
    let canonical = tmp.0.join("lake/canonical");
    let days = sessions(300);
    let flat: Vec<i64> = (0..300).map(|i| 10_000 + (i % 7) * 10).collect();
    // A 2:1 split at session 200, exactly halving: 20 000 + 2i before, 10 000 + i after.
    let split: Vec<i64> = (0..300)
        .map(|i| if i < 200 { 20_000 + i * 2 } else { 10_000 + i })
        .collect();
    let bench: Vec<i64> = (0..300).map(|i| 2_500 + (i % 11) * 3).collect();
    write_bars(
        &canonical,
        &[("AAA", flat), ("BBB", split), ("KOSPI", bench)],
        &days,
    );
    let last = *days.last().expect("sessions");
    let tz = market_tz("KR").expect("tz");
    let bars = load_d1(&canonical, "KR", 26).expect("bars");
    let computed_at = (i64::from(date32(last)) + 1) * DAY_NS;
    let inputs = Inputs {
        market: "KR",
        bars: &bars,
        references: Vec::new(),
        periods: Vec::new(),
        benchmark: lake_closes(&bars, tz, "KOSPI"),
        benchmark_kosdaq: BTreeMap::new(),
        computed_at_ns: computed_at,
        statements: Default::default(),
    };
    let plain = compute::compute(&inputs).expect("compute");

    let split_row = |instrument: &str, known_ns: i64| RawAction {
        action_row_id: format!("dart:split:{instrument}:r0"),
        action_id: format!("dart:split:{instrument}"),
        instrument_id: instrument.into(),
        kind: CorporateActionKind::Split,
        ex_date: Some(date32(days[200])),
        record_date: None,
        ratio: Some(Ratio::new(2, 1).expect("ratio")),
        cash: None,
        knowable: Knowable::At(known_ns),
        ingested_at_ns: known_ns,
        source_id: "dart_ds005".into(),
        source_revision: "dart_ds005:fixture".into(),
        revision: 0,
        supersedes: None,
        quality: Quality::Healthy,
    };
    let dates: Vec<Vec<i32>> = bars
        .series
        .values()
        .map(|lane| lane.iter().map(|b| date32_of(b.ts_ns)).collect())
        .collect();
    let basis = |ledger: Ledger| MarketBasis {
        market: MarketId::Kr,
        ledger,
        lineage: BasisLineage::of([]),
        sessions: price_basis::observed_sessions(dates.iter().map(Vec::as_slice)),
        as_of: price_basis::as_of(MarketId::Kr, computed_at),
    };
    let known = i64::from(date32(days[150])) * DAY_NS;

    // Rows that reach no lane: the run as it was, bit for bit.
    let elsewhere = Ledger::from_parts(
        vec![split_row("KR-000000999", known)],
        vec![("ZZZ".into(), "KR-000000999".into(), 0, None)],
    );
    let unreached = compute::compute_with(&inputs, &basis(elsewhere)).expect("compute");
    assert_eq!(unreached.universe, plain.universe);
    assert_eq!(unreached.evaluations, plain.evaluations);

    // The split's factor knowable: one series.
    let ledger = |known_ns: i64| {
        Ledger::from_parts(
            vec![split_row("KR-000000002", known_ns)],
            vec![("BBB".into(), "KR-000000002".into(), 0, None)],
        )
    };
    let joined = compute::compute_with(&inputs, &basis(ledger(known))).expect("compute");
    let (count, cut, revision) = universe_row(&joined.universe, "BBB");
    assert_eq!((count, cut), (300, None));
    let (plain_count, plain_cut, plain_revision) = universe_row(&plain.universe, "BBB");
    assert_eq!(
        (plain_count, plain_cut),
        (100, Some(date32(days[200]))),
        "without a ledger the split cuts"
    );
    assert_ne!(revision, plain_revision, "the factor revision is named");
    assert_eq!(
        universe_row(&joined.universe, "AAA"),
        universe_row(&plain.universe, "AAA")
    );

    // PIT: the row received after the run reads the cut.
    let late = compute::compute_with(&inputs, &basis(ledger(computed_at + 1))).expect("compute");
    assert_eq!(late.universe, plain.universe);
    assert_eq!(late.evaluations, plain.evaluations);
}

/// DAT-13c's receipt-day horizon in stage 1: `BBB`'s sessions before a 2:1 split are a
/// provider's adjusted history (a migrated source) fetched on the ex-date — already on the new
/// basis, at the post-split prices — and its sessions from the ex-date the exchange's prints.
/// Read through the day it was received, no factor applies: the run is the run of the same
/// bars with no ledger. Taken as adjusted only through its last bar (received each session),
/// the factor halves it a second time and the run differs.
#[test]
fn stage1_reads_a_provider_history_through_the_day_it_was_received() {
    use stock_analysis::bars::BarsLoad;
    use stock_analysis::edge::MarketBasis;
    use stock_analysis::price_basis::{self, BasisLineage, Ledger};
    use stock_data::adjust::{Knowable, Ratio, RawAction};
    use stock_domain::canonical::CorporateActionKind;
    use stock_domain::market::MarketId;
    use stock_domain::quality::Quality;

    const MIGRATED: &str = "legacy_kis_adjusted";
    let tmp = TempDir::new("pipeline-receipt");
    let canonical = tmp.0.join("lake/canonical");
    let days = sessions(300);
    let flat: Vec<i64> = (0..300).map(|i| 10_000 + (i % 7) * 10).collect();
    // The post-split basis throughout: 10 000 + i.
    let adjusted: Vec<i64> = (0..300).map(|i| 10_000 + i).collect();
    let bench: Vec<i64> = (0..300).map(|i| 2_500 + (i % 11) * 3).collect();
    write_bars(
        &canonical,
        &[("AAA", flat), ("BBB", adjusted), ("KOSPI", bench)],
        &days,
    );
    let last = *days.last().expect("sessions");
    let tz = market_tz("KR").expect("tz");
    let ex = date32(days[200]);
    // `BBB` before the ex-date: the migrated source, received at 11:00 KST on `received(i)`.
    let load = |received: &dyn Fn(usize) -> i32| -> BarsLoad {
        let mut bars = load_d1(&canonical, "KR", 26).expect("bars");
        let source = u16::try_from(bars.sources.len()).expect("source index");
        bars.sources.push(MIGRATED.to_string());
        let lane = bars.series.get_mut("BBB").expect("BBB");
        for (i, bar) in lane.iter_mut().enumerate().take(200) {
            bar.source = source;
            bar.available_ns = i64::from(received(i)) * DAY_NS + 2 * 3_600_000_000_000;
        }
        bars
    };
    let computed_at = (i64::from(date32(last)) + 1) * DAY_NS;
    fn inputs_of(bars: &BarsLoad, tz: chrono_tz::Tz, computed_at_ns: i64) -> Inputs<'_> {
        Inputs {
            market: "KR",
            bars,
            references: Vec::new(),
            periods: Vec::new(),
            benchmark: lake_closes(bars, tz, "KOSPI"),
            benchmark_kosdaq: BTreeMap::new(),
            computed_at_ns,
            statements: Default::default(),
        }
    }

    let known = i64::from(date32(days[150])) * DAY_NS;
    let ledger = Ledger::from_parts(
        vec![RawAction {
            action_row_id: "dart:split:BBB:r0".into(),
            action_id: "dart:split:BBB".into(),
            instrument_id: "KR-000000002".into(),
            kind: CorporateActionKind::Split,
            ex_date: Some(ex),
            record_date: None,
            ratio: Some(Ratio::new(2, 1).expect("ratio")),
            cash: None,
            knowable: Knowable::At(known),
            ingested_at_ns: known,
            source_id: "dart_ds005".into(),
            source_revision: "dart_ds005:fixture".into(),
            revision: 0,
            supersedes: None,
            quality: Quality::Healthy,
        }],
        vec![("BBB".into(), "KR-000000002".into(), 0, None)],
    );
    let basis = |bars: &BarsLoad| {
        let dates: Vec<Vec<i32>> = bars
            .series
            .values()
            .map(|lane| lane.iter().map(|b| date32_of(b.ts_ns)).collect())
            .collect();
        MarketBasis {
            market: MarketId::Kr,
            ledger: ledger.clone(),
            lineage: BasisLineage::of([MIGRATED.to_string()]),
            sessions: price_basis::observed_sessions(dates.iter().map(Vec::as_slice)),
            as_of: price_basis::as_of(MarketId::Kr, computed_at),
        }
    };

    let on_ex_day = load(&|_| ex);
    let unledgered = compute::compute(&inputs_of(&on_ex_day, tz, computed_at)).expect("compute");
    let read = compute::compute_with(&inputs_of(&on_ex_day, tz, computed_at), &basis(&on_ex_day))
        .expect("compute");
    // `BBB`'s price figures: (bar count, break date, close, sma240, 52-week high and low).
    let figures = |batch: &RecordBatch| {
        use arrow::array::{Array, Float64Array};
        let ids = batch.column_by_name("instrument_id").expect("ids");
        let ids = ids.as_any().downcast_ref::<StringArray>().expect("ids");
        let at = (0..ids.len())
            .find(|i| ids.value(*i) == "BBB")
            .expect("BBB");
        let float = |name: &str| {
            let column = batch.column_by_name(name).expect(name);
            let column = column.as_any().downcast_ref::<Float64Array>().expect(name);
            column.is_valid(at).then(|| column.value(at))
        };
        let (count, cut, _) = universe_row(batch, "BBB");
        (
            count,
            cut,
            [
                float("close"),
                float("sma240"),
                float("high_252"),
                float("low_252"),
            ],
        )
    };
    assert_eq!(figures(&read.universe).0, 300);
    assert_eq!(figures(&read.universe), figures(&unledgered.universe));

    let each_day = load(&|i| date32(days[i]));
    let unledgered = compute::compute(&inputs_of(&each_day, tz, computed_at)).expect("compute");
    let twice = compute::compute_with(&inputs_of(&each_day, tz, computed_at), &basis(&each_day))
        .expect("compute");
    assert_ne!(
        figures(&twice.universe).2,
        figures(&unledgered.universe).2,
        "adjusted only through its last bar, the factor applies again"
    );
}

/// The stage-1 valuation states the latest fiscal year's leverage (lead 6e ②: the valuation has one
/// producer, the deep analysis no longer writes it): net debt in the currency (the period's unit
/// applied) and interest coverage — the period's own, else operating profit over the cash interest
/// paid; an older year's figures are not taken.
#[test]
fn stage1_valuation_states_the_latest_annual_leverage() {
    let tmp = TempDir::new("stage1-leverage");
    let canonical = tmp.0.join("canonical");
    let lake = tmp.0.join("analysis");
    let days = sessions(500);
    write_bars(
        &canonical,
        &[
            ("LEVER", vec![10_000; days.len()]),
            ("OWNCOV", vec![10_000; days.len()]),
        ],
        &days,
    );
    let last = *days.last().expect("last");
    let column = |name: &str| {
        PERIOD_NUMBER_COLUMNS
            .iter()
            .position(|n| *n == name)
            .expect("column")
    };
    // Operating profit 30 (`annual`: 1.5 × net income), in millions.
    let mut lever = annual("LEVER", 2025, 20.0, 100.0);
    lever.unit = 1_000_000;
    lever.numbers[column("net_debt")] = Some(-5.0);
    lever.numbers[column("interest_paid")] = Some(-2.0);
    let mut older = annual("LEVER", 2024, 10.0, 90.0);
    older.numbers[column("net_debt")] = Some(99.0);
    older.numbers[column("interest_coverage")] = Some(1.0);
    let mut own = annual("OWNCOV", 2025, 20.0, 100.0);
    own.numbers[column("interest_paid")] = Some(3.0);
    own.numbers[column("interest_coverage")] = Some(7.5);
    ingest_periods(&lake, "KR", &[lever, older, own]).expect("periods");
    let shares = |symbol: &str| {
        reference(
            symbol,
            "krx_openapi_daily",
            last,
            &[],
            &[("listed_shares", 1000.0)],
        )
    };
    ingest_reference(&lake, "KR", &[shares("LEVER"), shares("OWNCOV")]).expect("reference");
    let bars = load_d1(&canonical, "KR", 26).expect("bars");
    let inputs = Inputs {
        market: "KR",
        bars: &bars,
        references: read_references(
            &lake,
            "KR",
            &compute::reference_months(date32(last), date32(last) + 1),
        )
        .expect("refs"),
        periods: read_periods(&lake, "KR").expect("periods"),
        benchmark: BTreeMap::new(),
        benchmark_kosdaq: BTreeMap::new(),
        computed_at_ns: (i64::from(date32(last)) + 1) * DAY_NS,
        statements: Default::default(),
    };
    let output = compute::compute(&inputs).expect("compute");
    commit_outputs(&lake, "KR", output, &[]).expect("commit");
    let snapshot = Snapshot::load(&lake, "KR")
        .expect("snapshot")
        .expect("some");
    let valuation = |symbol: &str| {
        snapshot.document(symbol).expect("valid").expect("document")["valuation"].clone()
    };
    let lever = valuation("LEVER");
    assert_eq!(lever["net_debt"].as_f64(), Some(-5_000_000.0));
    assert_eq!(lever["interest_coverage"].as_f64(), Some(15.0));
    let own = valuation("OWNCOV");
    assert_eq!(own["interest_coverage"].as_f64(), Some(7.5));
    assert!(own["net_debt"].is_null());
}

// ── the score request path's scoped stage-1 read (`score_formulas::peers`) ──────────────────

/// A stored deep analysis of `symbol`: the score fixture under that instrument and market cap.
fn deep_document(symbol: &str, analysis_id: &str, market_cap: f64) -> String {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../stock-host/tests/fixtures/analysis/sources/company_analysis/KR_005930.json"
    );
    let text = std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{path}: {e}"));
    let mut doc: Value = serde_json::from_str(&text).expect("fixture");
    doc["identity"]["symbol"] = json!(symbol);
    doc["evidence"]["symbol"] = json!(symbol);
    doc["identity"]["market_cap_krw"] = json!(market_cap);
    doc["analysis_id"] = json!(analysis_id);
    serde_json::to_string(&doc).expect("text")
}

#[test]
fn a_scoped_stage1_read_lays_documents_and_peers_as_the_full_snapshot() {
    use stock_analysis::deep;
    use stock_analysis::score_formulas::batch::Layer;
    use stock_analysis::score_formulas::peers::{self, Refresh};

    let tmp = TempDir::new("scoped");
    let canonical = tmp.0.join("lake/canonical");
    let analysis = tmp.0.join("lake/analysis");
    let days = sessions(300);
    let flat: Vec<i64> = (0..300).map(|i| 10_000 + (i % 7) * 10).collect();
    let rising: Vec<i64> = (0..300).map(|i| 20_000 + i * 2).collect();
    let bench: Vec<i64> = (0..300).map(|i| 2_500 + (i % 11) * 3).collect();
    write_bars(
        &canonical,
        &[("AAA", flat), ("BBB", rising), ("KOSPI", bench)],
        &days,
    );
    let last = *days.last().expect("sessions");
    let refs = vec![
        reference(
            "AAA",
            "kis_sector_master",
            last,
            &[
                ("name", "에이"),
                ("sector", "전기·전자"),
                ("board", "KOSPI"),
            ],
            &[],
        ),
        reference(
            "BBB",
            "kis_sector_master",
            last,
            &[("name", "비"), ("sector", "전기·전자"), ("board", "KOSPI")],
            &[],
        ),
        reference(
            "AAA",
            "krx_openapi_daily",
            last,
            &[("name", "에이")],
            &[("listed_shares", 1_000_000.0), ("market_cap", 1.0e10)],
        ),
    ];
    let periods = vec![
        annual("AAA", 2024, 1.0e8, 5.0e9),
        annual("AAA", 2025, 2.0e8, 5.0e9),
        annual("BBB", 2025, -1.0e8, 1.0e9),
    ];
    ingest_reference(&analysis, "KR", &refs).expect("ingest reference");
    ingest_periods(&analysis, "KR", &periods).expect("ingest periods");
    let tz = market_tz("KR").expect("tz");
    let bars = load_d1(&canonical, "KR", 26).expect("bars");
    let inputs = Inputs {
        market: "KR",
        bars: &bars,
        references: read_references(
            &analysis,
            "KR",
            &compute::reference_months(date32(last), date32(last) + 1),
        )
        .expect("refs"),
        periods: read_periods(&analysis, "KR").expect("periods"),
        benchmark: lake_closes(&bars, tz, "KOSPI"),
        benchmark_kosdaq: BTreeMap::new(),
        computed_at_ns: (i64::from(date32(last)) + 1) * DAY_NS,
        statements: Default::default(),
    };
    let out = compute::compute(&inputs).expect("compute");
    commit_outputs(&analysis, "KR", out, &[]).expect("commit");

    // The scoped snapshot holds the named instruments' documents exactly, under the same key.
    let full = Snapshot::load(&analysis, "KR")
        .expect("load")
        .expect("snapshot");
    for named in [vec!["AAA"], vec!["BBB", "AAA"], vec!["aaa"]] {
        let ids: Vec<String> = named.iter().map(|id| (*id).to_string()).collect();
        let scoped = Snapshot::load_for(&analysis, "KR", &ids)
            .expect("load")
            .expect("snapshot");
        assert_eq!(scoped.key_text(), full.key_text());
        for id in &ids {
            let held = scoped.document(id).expect("valid");
            assert!(held.is_some(), "{id}");
            assert_eq!(held, full.document(id).expect("valid"), "{id}");
        }
    }
    let only = Snapshot::load_for(&analysis, "KR", &["AAA".to_string()])
        .expect("load")
        .expect("snapshot");
    assert_eq!(
        only.document("BBB").expect("valid"),
        None,
        "an instrument not named is not held"
    );

    // Deep analyses of both, the peers kept over the full snapshot; BBB analysed again. The
    // refresh lays BBB over the scoped snapshot — the peers equal a full read's.
    let report = deep::put(
        &analysis,
        "KR",
        vec![
            deep_document("AAA", "aaa-1", 1.0e12),
            deep_document("BBB", "bbb-1", 2.0e12),
        ],
        "test",
        10,
    )
    .expect("put");
    assert!(report.refused.is_empty(), "{:?}", report.refused);
    let whole = || Layer::load(&analysis, "KR", None).expect("layer");
    let (kept, _) = peers::build(&analysis, "KR", &whole(), &[]).expect("build");
    assert_eq!(kept.stage1.as_deref(), Some(full.key_text().as_str()));
    assert_eq!(kept.summaries().len(), 2);
    deep::put(
        &analysis,
        "KR",
        vec![deep_document("BBB", "bbb-2", 3.0e12)],
        "test",
        20,
    )
    .expect("put again");
    let asked = vec!["AAA".to_string()];
    let found = peers::for_request(&analysis, "KR", &asked, Ok(Some(kept)), false, &Layer::load)
        .expect("request");
    assert!(
        matches!(found.refresh, Refresh::Buckets { relaid: 1, .. }),
        "{:?}",
        found.refresh
    );
    let (fresh, _) = peers::build(&analysis, "KR", &whole(), &[]).expect("build again");
    assert_eq!(found.artifact, fresh);
    // The requested document laid over the scoped layer is the full layer's.
    let text = found.rows["AAA"].document.clone();
    assert_eq!(
        found.layer.lay("AAA", text.clone()),
        whole().lay("AAA", text)
    );
}

/// The revisions of `doc`'s financial periods its `fundamentals` section does not pin (its
/// revision and members), as the score contract reads them (`contract.rs` `Pins`).
fn unpinned_periods(doc: &serde_json::Map<String, Value>) -> Vec<String> {
    let section = doc["evidence"]["sections"]
        .as_array()
        .expect("sections")
        .iter()
        .find(|s| s["section"] == "fundamentals")
        .expect("fundamentals");
    assert!(
        matches!(section["health"].as_str(), Some("LIVE" | "STALE")),
        "a usable section: {section}"
    );
    let mut pins: Vec<&str> = section["member_revisions"]
        .as_array()
        .map(|members| members.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    pins.extend(section["revision"].as_str());
    doc["financial_periods"]
        .as_array()
        .expect("periods")
        .iter()
        .filter_map(|p| p["source_revision"].as_str())
        .filter(|revision| !pins.contains(revision))
        .map(str::to_string)
        .collect()
}

/// A stage-1 document's fundamentals section pins every period it states, so a deep analysis
/// laid over a stage 1 holding a newer period — which takes stage 1's periods and that section
/// together (`merge_deep`) — still has each period pinned. 2026-10-29/30: 6 KR and 12 US laid
/// documents were refused "financial period revision is not pinned by usable evidence", the
/// section naming only Piotroski's annual pair and the valuation input, not a quarter or a third
/// year.
#[test]
fn a_newer_stage1_brings_its_periods_pinned() {
    let tmp = TempDir::new("stage1-pins");
    let canonical = tmp.0.join("canonical");
    let lake = tmp.0.join("analysis");
    let days = sessions(500);
    write_bars(&canonical, &[("PINS", vec![10_000; days.len()])], &days);
    let last = *days.last().expect("last");
    let prior = annual("PINS", 2024, 10.0, 100.0);
    let current = annual("PINS", 2025, 20.0, 100.0);
    let mut quarter = annual("PINS", 2026, 6.0, 120.0);
    quarter.period = "2026Q1".into();
    quarter.period_type = "QUARTERLY".into();
    quarter.fiscal_quarter = Some(1);
    quarter.source_revision = "dart-full:PINS:2026Q1".into();
    quarter.available_date = Some(date32(NaiveDate::from_ymd_opt(2026, 5, 15).expect("date")));
    ingest_periods(&lake, "KR", &[prior, current, quarter]).expect("periods");
    let shares = reference(
        "PINS",
        "krx_openapi_daily",
        last,
        &[],
        &[("listed_shares", 1000.0)],
    );
    ingest_reference(&lake, "KR", &[shares]).expect("reference");
    let bars = load_d1(&canonical, "KR", 26).expect("bars");
    let inputs = Inputs {
        market: "KR",
        bars: &bars,
        references: read_references(
            &lake,
            "KR",
            &compute::reference_months(date32(last), date32(last) + 1),
        )
        .expect("refs"),
        periods: read_periods(&lake, "KR").expect("periods"),
        benchmark: BTreeMap::new(),
        benchmark_kosdaq: BTreeMap::new(),
        computed_at_ns: (i64::from(date32(last)) + 1) * DAY_NS,
        statements: Default::default(),
    };
    let output = compute::compute(&inputs).expect("compute");
    commit_outputs(&lake, "KR", output, &[]).expect("commit");
    let stage1 = Snapshot::load(&lake, "KR")
        .expect("load")
        .expect("snapshot")
        .document("PINS")
        .expect("valid")
        .expect("PINS");
    let revisions: Vec<&str> = stage1["financial_periods"]
        .as_array()
        .expect("periods")
        .iter()
        .filter_map(|p| p["source_revision"].as_str())
        .collect();
    assert_eq!(revisions.len(), 3, "two years and a quarter: {revisions:?}");
    assert!(revisions.contains(&"dart-full:PINS:2026Q1"));
    assert_eq!(unpinned_periods(&stage1), Vec::<String>::new());

    // A deep analysis whose statements end at 2023 takes stage 1's newer periods and section.
    let deep = json!({
        "analysis_id": "analysis_deep",
        "revision": "company_analysis:stock_analyze_once.v1",
        "pit_cutoff": "2026-01-10T00:00:00+00:00",
        "evidence": {"pit_cutoff": "2026-01-10T00:00:00+00:00", "sections": [
            {"section": "fundamentals", "health": "LIVE", "source": "opendart_full_financial",
             "revision": "deep-fundamentals", "member_revisions": ["deep:2023FY"]}]},
        "identity": {"symbol": "PINS", "market": "KR", "name": "핀"},
        "financial_periods": [{"period": "2023FY", "period_type": "ANNUAL", "fiscal_year": 2023,
                               "source_revision": "deep:2023FY"}],
    });
    let (merged, report) = merge_deep(deep.as_object().expect("object"), &stage1);
    assert!(report.financials_from_stage1);
    assert_eq!(merged["financial_periods"], stage1["financial_periods"]);
    assert_eq!(unpinned_periods(&merged), Vec::<String>::new());
}
