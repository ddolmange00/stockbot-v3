//! The `stock-analysis scores` job (`score_formulas::batch`) over a temporary analysis lake: the
//! behaviour the retired Python job's tests pinned (`tests/unit/test_reference_data_jobs.py`, the
//! `analysis_scores` cases) — the input key skips an unchanged market and `force` never does, a
//! changed analysis is scored again and every receipt stays in the history, the stored document
//! rests on the laid text and the stored deep text, verdicts equal one read of the whole market, a
//! contract refusal is a counted failure, a stage 1 that moved fails the market without a key, the
//! request path scores only what it is asked, and a dry run writes nothing.
//!
//! The analyses are `rust/stock-host/tests/fixtures/analysis/sources/company_analysis/KR_005930.json`
//! under other symbols. No stage 1 is committed in these lakes, so every document is laid alone
//! (`read::deep_alone`: valuation null, `valuation_stage1_missing`).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::Value;
use stock_analysis::deep;
use stock_analysis::docstore::sha256_hex;
use stock_analysis::error::Result;
use stock_analysis::read;
use stock_analysis::score_formulas::batch::{self, Layer, Options, Outcome, Report};
use stock_analysis::score_formulas::{document, metric_evaluations};
use stock_analysis::scores;

const FIXTURE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../stock-host/tests/fixtures/analysis/sources/company_analysis/KR_005930.json"
);

/// 2026-10-14T00:00:00Z and later run clocks.
const T0: i64 = 1_760_400_000_000_000_000;
const MINUTE: i64 = 60_000_000_000;

struct Temp(PathBuf);
static SEQUENCE: AtomicU64 = AtomicU64::new(0);
impl Temp {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "stock-analysis-scores-batch-{}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn lake(&self) -> PathBuf {
        self.0.join("lake").join("analysis")
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The fixture analysis as `symbol`'s, with its own `analysis_id`.
fn analysis(symbol: &str, analysis_id: &str) -> Value {
    let text = std::fs::read_to_string(FIXTURE).unwrap_or_else(|e| panic!("{FIXTURE}: {e}"));
    let mut doc: Value = serde_json::from_str(&text).unwrap();
    doc["identity"]["symbol"] = Value::from(symbol);
    doc["evidence"]["symbol"] = Value::from(symbol); // the contract ties them
    doc["analysis_id"] = Value::from(analysis_id);
    doc
}

/// Stores `doc` as the producer does (`deep::put`); returns the stored text.
fn store(lake: &Path, doc: &Value, now_ns: i64) -> String {
    let text = serde_json::to_string(doc).unwrap();
    let report = deep::put(lake, "KR", vec![text.clone()], "test", now_ns).unwrap();
    assert!(report.refused.is_empty(), "{:?}", report.refused);
    text
}

fn options(temp: &Temp, now_ns: i64, force: bool) -> Options {
    Options {
        data_root: temp.0.clone(),
        lake: temp.lake(),
        markets: vec!["KR".to_string()],
        symbols: None,
        commit: true,
        force,
        now_ns,
    }
}

/// One run with the real stage-1 reader; its report and log lines.
fn run(options: &Options) -> (Report, Vec<String>) {
    let mut lines: Vec<String> = Vec::new();
    let report = batch::run(options, &Layer::load, &mut |line: &str| {
        lines.push(line.to_string())
    });
    (report, lines)
}

fn counts(report: &Report) -> (usize, usize, usize) {
    (report.written, report.skipped, report.failed)
}

fn held_key(temp: &Temp) -> Option<Value> {
    let path = batch::batch_key_path(&temp.0, "KR");
    std::fs::read(path)
        .ok()
        .map(|bytes| serde_json::from_slice(&bytes).unwrap())
}

fn stored_score(temp: &Temp, symbol: &str) -> Option<Value> {
    scores::get(&temp.lake(), "KR", symbol)
        .unwrap()
        .map(|row| serde_json::from_str(&row.document).unwrap())
}

#[test]
fn an_unchanged_market_is_skipped_force_never_is_and_every_receipt_is_kept() {
    let temp = Temp::new();
    let lake = temp.lake();
    store(&lake, &analysis("005930", "analysis-a1"), T0);

    let (first, lines) = run(&options(&temp, T0 + MINUTE, false));
    assert_eq!(counts(&first), (1, 0, 0), "{lines:?}");
    assert_eq!(first.exit_code(), 0);
    assert!(
        lines
            .iter()
            .any(|l| l.starts_with("done 새로 씀 1 · 그대로 0 · 실패 0")),
        "{lines:?}"
    );
    let held = held_key(&temp).expect("the batch key");
    assert_eq!(held["failed"], 0);
    assert!(
        !held["key"]["deep_generations"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert_eq!(held["key"]["stage1"], Value::Null);
    assert_eq!(
        held["key"]["formula_revision"],
        document::formula_revision()
    );

    let (second, lines) = run(&options(&temp, T0 + 2 * MINUTE, false));
    assert_eq!(
        counts(&second),
        (0, 0, 0),
        "the skipped market reads nothing"
    );
    assert!(
        lines
            .iter()
            .any(|l| l.starts_with("KR 입력 변화 없음 — 건너뜀")),
        "{lines:?}"
    );

    // A new analysis of the instrument: the bucket's generation moves, the market is scored again.
    store(&lake, &analysis("005930", "analysis-a2"), T0 + 3 * MINUTE);
    let (third, lines) = run(&options(&temp, T0 + 4 * MINUTE, false));
    assert_eq!(counts(&third), (1, 0, 0), "{lines:?}");
    assert!(!lines.iter().any(|l| l.contains("입력 변화 없음")));

    // `force` reads the market whatever the key says and skips no document.
    let (fourth, lines) = run(&options(&temp, T0 + 5 * MINUTE, true));
    assert_eq!(counts(&fourth), (1, 0, 0), "{lines:?}");
    assert!(
        !lines.iter().any(|l| l.contains("입력 변화 없음")),
        "force never skips"
    );

    // Three documents written (first, after the new analysis, forced): three receipts, oldest first.
    let history = scores::history(&lake, "KR", "005930").unwrap();
    assert_eq!(history.len(), 3, "{history:?}");
    let stamps: Vec<Value> = history
        .iter()
        .map(|row| {
            serde_json::from_str::<Value>(&row.document).unwrap()["generated_at_utc"].clone()
        })
        .collect();
    let stamp = |ns: i64| Value::from(stock_analysis::time::iso_utc(ns));
    assert_eq!(
        stamps,
        vec![
            stamp(T0 + MINUTE),
            stamp(T0 + 4 * MINUTE),
            stamp(T0 + 5 * MINUTE)
        ]
    );
    let current = stored_score(&temp, "005930").unwrap();
    assert_eq!(current["generated_at_utc"], stamp(T0 + 5 * MINUTE));
    assert_eq!(current["analysis"]["analysis_id"], "analysis-a2");
}

#[test]
fn a_score_rests_on_the_laid_document_and_its_verdicts_on_the_whole_market() {
    let temp = Temp::new();
    let lake = temp.lake();
    let symbols = ["000660", "005930", "035420", "051910"];
    let mut texts = Vec::new();
    for (i, symbol) in symbols.iter().enumerate() {
        texts.push(store(
            &lake,
            &analysis(symbol, &format!("analysis-{symbol}")),
            T0 + i as i64,
        ));
    }
    let (report, lines) = run(&options(&temp, T0 + MINUTE, false));
    assert_eq!(counts(&report), (4, 0, 0), "{lines:?}");

    // The peers: every stored analysis laid alone (no stage 1), summarised.
    let laid: Vec<String> = symbols
        .iter()
        .zip(&texts)
        .map(|(symbol, text)| read::lay_over(None, symbol, text.clone()).unwrap())
        .collect();
    let docs: Vec<Value> = laid
        .iter()
        .map(|t| serde_json::from_str(t).unwrap())
        .collect();
    let peers: Vec<_> = docs.iter().map(metric_evaluations::summarize).collect();
    for (i, symbol) in symbols.iter().enumerate() {
        let score = stored_score(&temp, symbol).expect("a stored score");
        assert_eq!(score["schema"], document::SCHEMA);
        assert_eq!(score["market"], "KR");
        assert_eq!(score["symbol"], *symbol);
        let analysis = &score["analysis"];
        assert_eq!(analysis["file_sha256"], sha256_hex(texts[i].as_bytes()));
        assert_eq!(analysis["document_sha256"], sha256_hex(laid[i].as_bytes()));
        assert_eq!(analysis["analysis_id"], format!("analysis-{symbol}"));
        assert_eq!(analysis["pit_cutoff"], docs[i]["pit_cutoff"]);
        assert_eq!(score["decision_cutoff"], docs[i]["pit_cutoff"]);
        assert_eq!(score["formula_revision"], document::formula_revision());
        assert_eq!(
            score["financial_comparison_revision"],
            document::financial_comparison_revision()
        );
        assert!(score["financial_comparison"].is_object());
        assert!(score["horizon_decision_scores"].is_object());
        assert_eq!(
            score["investment_sleeves"].as_array().map(Vec::len),
            Some(3)
        );
        let want = metric_evaluations::evaluate(&docs[i], &peers);
        assert_eq!(score["metric_evaluations"], want, "{symbol}");
        assert_eq!(score["metric_evaluations"]["universe"]["count"], 4);
    }

    // Same inputs, the key removed: every document is skipped by its own fingerprints.
    std::fs::remove_file(batch::batch_key_path(&temp.0, "KR")).unwrap();
    let (again, lines) = run(&options(&temp, T0 + 2 * MINUTE, false));
    assert_eq!(counts(&again), (0, 4, 0), "{lines:?}");
}

#[test]
fn a_contract_refusal_is_a_counted_failure_and_a_skipped_market_keeps_it() {
    let temp = Temp::new();
    let lake = temp.lake();
    store(&lake, &analysis("005930", "analysis-ok"), T0);
    let mut broken = analysis("000660", "analysis-broken");
    broken["financial_periods"][0]["source_revision"] = Value::from("unpinned");
    store(&lake, &broken, T0 + 1);

    let (report, lines) = run(&options(&temp, T0 + MINUTE, false));
    assert_eq!(counts(&report), (1, 0, 1), "{lines:?}");
    assert_eq!(report.exit_code(), 3);
    assert!(
        lines.iter().any(|l| l
            == "KR_000660.json 계산 불가 — financial period revision is not pinned by usable evidence"),
        "{lines:?}"
    );
    assert!(stored_score(&temp, "000660").is_none());
    assert!(stored_score(&temp, "005930").is_some());
    assert_eq!(held_key(&temp).unwrap()["failed"], 1);

    // Nothing changed: the market is skipped and still exits 3 with the failure it had.
    let (again, lines) = run(&options(&temp, T0 + 2 * MINUTE, false));
    assert_eq!(counts(&again), (0, 0, 1), "{lines:?}");
    assert_eq!(again.exit_code(), 3);
}

#[test]
fn a_stage1_that_moved_fails_the_market_and_leaves_the_key_unwritten() {
    let temp = Temp::new();
    store(&temp.lake(), &analysis("005930", "analysis-a1"), T0);
    let moved = |_: &Path, _: &str, _: Option<&[String]>| -> Result<Layer> {
        Ok(Layer::without_rows(Some("2026-10-14:2:2:2".to_string())))
    };
    let mut lines: Vec<String> = Vec::new();
    let report = batch::run(
        &options(&temp, T0 + MINUTE, false),
        &moved,
        &mut |line: &str| lines.push(line.to_string()),
    );
    assert_eq!(counts(&report), (0, 0, 1), "{lines:?}");
    assert_eq!(report.exit_code(), 3);
    assert!(
        lines.iter().any(|l| l
            == "KR 1단 스냅숏이 읽는 동안 바뀜(None → 2026-10-14:2:2:2) — 다음 배치에서 다시 계산"),
        "{lines:?}"
    );
    assert!(
        held_key(&temp).is_none(),
        "the market's key stays unwritten"
    );
    assert!(stored_score(&temp, "005930").is_none());
}

#[test]
fn the_request_path_scores_only_what_it_is_asked() {
    let temp = Temp::new();
    let lake = temp.lake();
    store(&lake, &analysis("005930", "analysis-a1"), T0);
    store(&lake, &analysis("035420", "analysis-b1"), T0 + 1);
    let mut asked = options(&temp, T0 + MINUTE, false);
    asked.symbols = Some(vec!["005930".to_string(), "000660".to_string()]);

    let (report, lines) = run(&asked);
    assert_eq!(
        report.outcomes,
        vec![
            ("KR".to_string(), "005930".to_string(), Outcome::Written),
            ("KR".to_string(), "000660".to_string(), Outcome::Failed),
        ]
    );
    assert_eq!(report.exit_code(), 3);
    assert!(
        lines
            .iter()
            .any(|l| l == "KR_000660.json 정본 없음 — 점수 계산 건너뜀"),
        "{lines:?}"
    );
    assert!(stored_score(&temp, "005930").is_some());
    assert!(
        stored_score(&temp, "035420").is_none(),
        "only the asked instruments"
    );
    assert!(
        held_key(&temp).is_none(),
        "the request path keeps no batch key"
    );
    // Its verdicts compare against the whole market, as the batch's do.
    let score = stored_score(&temp, "005930").unwrap();
    assert_eq!(score["metric_evaluations"]["universe"]["count"], 2);

    asked.symbols = Some(vec!["005930".to_string()]);
    asked.now_ns = T0 + 2 * MINUTE;
    let (again, _) = run(&asked);
    assert_eq!(
        again.outcomes,
        vec![("KR".to_string(), "005930".to_string(), Outcome::Skipped)]
    );
    assert_eq!(again.exit_code(), 0);
}

#[test]
fn a_dry_run_counts_and_writes_nothing() {
    let temp = Temp::new();
    store(&temp.lake(), &analysis("005930", "analysis-a1"), T0);
    let mut dry = options(&temp, T0 + MINUTE, false);
    dry.commit = false;
    let (report, lines) = run(&dry);
    assert_eq!(counts(&report), (1, 0, 0), "{lines:?}");
    assert!(lines.iter().any(|l| l.contains("dry-run")), "{lines:?}");
    assert!(stored_score(&temp, "005930").is_none());
    assert!(
        scores::history(&temp.lake(), "KR", "005930")
            .unwrap()
            .is_empty()
    );
    assert!(held_key(&temp).is_none());
}
