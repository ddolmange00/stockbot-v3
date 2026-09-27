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
use stock_analysis::read::{Snapshot, merge_deep};
use stock_analysis::staging::{PeriodRow, ReferenceRow};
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
    let mut months: BTreeMap<String, Vec<(String, i64, i64)>> = BTreeMap::new();
    for (id, closes) in series {
        for (day, close) in days.iter().zip(closes) {
            let ts = i64::from(date32(*day)) * DAY_NS;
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
            Arc::new(StringArray::from_iter_values(std::iter::repeat_n("KR", n))),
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
            partition: &format!("market=KR/tf=D1/period={month}"),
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
    let periods = vec![
        annual("AAA", 2024, 1.0e8, 5.0e9),
        annual("AAA", 2025, 2.0e8, 5.0e9),
        annual("BBB", 2025, -1.0e8, 1.0e9),
    ];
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
    let a = snap.document("AAA").expect("AAA");
    let b = snap.document("BBB").expect("BBB");
    // AAA: market cap = close × KRX listed shares, PER = cap / 2025 net income, PBR = cap / equity.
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
    assert_eq!(
        kept["analysis_id"], "analysis_deep",
        "nothing taken: the deep id stands"
    );
}
