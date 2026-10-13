//! P0: regenerated scores retain the original receipt before publishing the new one.
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use stock_analysis::deep::{bucket_of, deep_partition};
use stock_analysis::docstore;
use stock_analysis::scores::{self, SCORE_HISTORY_SPEC, SCORES_SPEC, ScoreRow};
use stock_lake::layout;

struct Temp(PathBuf);
/// Parallel tests in one process can read the same clock value (macOS: whole microseconds):
/// the sequence keeps their lakes apart (Mac n21 — one test's drop removed the other's lake).
static TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(0);
impl Temp {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "stock-analysis-score-history-{}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn row(version: &str, now: i64) -> ScoreRow {
    let document = serde_json::json!({
        "schema": "company_analysis_scores.v1", "market": "KR", "symbol": "042700",
        "formula_revision": version, "analysis": {"analysis_id": "immutable-analysis-1", "file_sha256": "original-input"},
        "horizon_decision_scores": {"schema_version": version, "scores": {
            "SWING": {"score": if version == "old" { 59.9 } else { 72.1 },
                "caps": if version == "old" { vec!["false-audit-header"] } else { vec![] } }
        }}
    }).to_string();
    scores::score_row(document, "KR", "producer:score-test".into(), now).unwrap()
}

#[test]
fn legacy_receipt_and_regenerated_version_are_both_readable_after_replacement() {
    let temp = Temp::new();
    let partition = deep_partition("KR", bucket_of("042700"));
    let old = row("old", 1);
    // Simulate a pre-upgrade cache without manufacturing a past history receipt.
    docstore::upsert(&temp.0, &SCORES_SPEC, &partition, vec![old.clone()], 1).unwrap();
    assert!(scores::history(&temp.0, "KR", "042700").unwrap().is_empty());
    let new = row("new", 2);
    let report = scores::put(&temp.0, "KR", vec![new.clone()], 2).unwrap();
    assert_eq!(report[0].replaced, 1);
    assert_eq!(
        scores::get(&temp.0, "KR", "042700").unwrap(),
        Some(new.clone())
    );
    assert_eq!(scores::all(&temp.0, "KR").unwrap()["042700"], new);
    assert_eq!(
        scores::history(&temp.0, "KR", "042700").unwrap(),
        vec![old.clone(), new.clone()]
    );
    let repeat = scores::put(&temp.0, "KR", vec![new.clone()], 3).unwrap();
    assert_eq!(repeat[0].unchanged, 1);
    assert_eq!(
        scores::history(&temp.0, "KR", "042700").unwrap(),
        vec![old, new]
    );
    assert!(scores::history(&temp.0, "US", "042700").unwrap().is_empty());
}

#[test]
fn failed_archive_read_never_replaces_the_current_receipt() {
    let temp = Temp::new();
    let old = row("old", 1);
    scores::put(&temp.0, "KR", vec![old.clone()], 1).unwrap();
    let partition = deep_partition("KR", bucket_of("042700"));
    let archive_dir =
        layout::partition_dir(&temp.0, SCORE_HISTORY_SPEC.dataset, &partition).unwrap();
    std::fs::write(archive_dir.join("CURRENT"), "corrupt-generation").unwrap();
    assert!(scores::put(&temp.0, "KR", vec![row("new", 2)], 2).is_err());
    assert_eq!(scores::get(&temp.0, "KR", "042700").unwrap(), Some(old));
}
