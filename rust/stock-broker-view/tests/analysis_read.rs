//! The buy-score freeze reads the instrument's current analysis and its stored scores from the
//! analysis lake (`analysis_deep` · `analysis_scores`), not from `data/observe` JSON files: a
//! matching score is current, a score of another analysis is not, nothing stored is no analysis,
//! and a lake that cannot be read is an error (never "no analysis").

use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use stock_broker_view::ledger::{AnalysisRead, read_analysis};

const NOW_NS: i64 = 1_790_000_000_000_000_000;

struct Temp(PathBuf);

impl Temp {
    fn new(tag: &str) -> Temp {
        let path =
            std::env::temp_dir().join(format!("broker-view-analysis-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Temp(path)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The desk's analysis fixtures (one KR analysis and the scores the producer computed for it).
fn source(folder: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../stock-host/tests/fixtures/analysis/sources")
        .join(folder)
        .join("KR_005930.json");
    std::fs::read_to_string(path).unwrap()
}

fn store_scores(lake: &Path, text: String) {
    let row =
        stock_analysis::scores::score_row(text, "KR", "producer:fixture".into(), NOW_NS).unwrap();
    stock_analysis::scores::put(lake, "KR", vec![row], NOW_NS).unwrap();
}

#[test]
fn freeze_reads_the_analysis_lake() {
    let temp = Temp::new("lake");
    let lake = temp.0.join("data").join(stock_analysis::ANALYSIS_LAKE);

    // Nothing stored: no analysis (the review keeps no score, entry style from no analysis).
    assert_eq!(
        read_analysis(&lake, "KR", "005930").unwrap(),
        AnalysisRead::default()
    );
    // A market the lake does not hold is no analysis, not an error.
    assert_eq!(
        read_analysis(&lake, "CRYPTO", "BTC").unwrap(),
        AnalysisRead::default()
    );

    let analysis_text = source("company_analysis");
    let analysis: Value = serde_json::from_str(&analysis_text).unwrap();
    let report =
        stock_analysis::deep::put(&lake, "KR", vec![analysis_text], "fixture", NOW_NS).unwrap();
    assert!(report.refused.is_empty(), "{:?}", report.refused);

    // The analysis without scores: present, its cutoff, no current score.
    let read = read_analysis(&lake, "KR", "005930").unwrap();
    assert!(read.present);
    assert_eq!(read.pit_cutoff.as_deref(), analysis["pit_cutoff"].as_str());
    assert_eq!(read.current, None);

    // The producer's scores of this analysis: the SWING score is current.
    let scores_text = source("company_analysis_scores");
    let scores: Value = serde_json::from_str(&scores_text).unwrap();
    assert_eq!(scores["analysis"]["analysis_id"], analysis["analysis_id"]);
    store_scores(&lake, scores_text.clone());
    let read = read_analysis(&lake, "KR", "005930").unwrap();
    let current = read.current.expect("scores of the current analysis");
    let swing = &scores["horizon_decision_scores"]["scores"]["SWING"];
    assert_eq!(current["score"], swing["score"]);
    assert_eq!(current["grade"], swing["grade"]);
    assert_eq!(current["horizon"], json!("SWING"));
    assert_eq!(current["analysis_id"], analysis["analysis_id"]);
    assert_eq!(current["analysis_revision"], analysis["revision"]);

    // Scores of another analysis are not current (nothing is frozen from them).
    let mut other = scores.clone();
    other["analysis"]["analysis_id"] = json!("analysis_other");
    store_scores(&lake, other.to_string());
    let read = read_analysis(&lake, "KR", "005930").unwrap();
    assert!(read.present);
    assert_eq!(read.current, None);

    // A score partition that cannot be read is an error, not "no analysis".
    let partition = lake
        .join("analysis_scores")
        .join(stock_analysis::deep::deep_partition(
            "KR",
            stock_analysis::deep::bucket_of("005930"),
        ));
    std::fs::write(partition.join("CURRENT"), b"not a generation").unwrap();
    let error = read_analysis(&lake, "KR", "005930").unwrap_err();
    assert!(error.starts_with("analysis lake:"), "{error}");
}
