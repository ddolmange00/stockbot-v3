//! P0: original bytes survive corrections; archive time does not become source availability.
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use stock_analysis::artifacts::{self, SPEC};
use stock_lake::layout;

struct Temp(PathBuf);
/// Parallel tests in one process can read the same clock value (macOS: whole microseconds):
/// the sequence keeps their lakes apart (Mac n21 — one test's drop removed the other's lake).
static TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(0);
impl Temp {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "stock-analysis-artifact-history-{}-{}-{}",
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

const NOW: i64 = 1_759_363_200_000_000_000; // 2025-10-02, after the fixture's source cutoff.
fn row(title: &str, mode: &str, now: i64) -> artifacts::ArtifactRow {
    let text = format!(
        "{{\r\n  \"schema_version\":\"company_research_advice.v1\",\"market\":\"KR\",\"symbol\":\"042700\",\"execution_authority\":\"RESEARCH_ONLY\",\"eligible_for_live\":false,\"order_calls\":0,\"source_analysis_id\":\"original-source\",\"source_analysis_revision\":\"rule.v1\",\"source_pit_cutoff\":\"2025-09-30T12:00:00Z\",\"headline\":\"{title}\",\"original_input\":[0,null,false,0.0,-0.0]}}\r\n"
    );
    artifacts::artifact_row(
        text,
        "KR",
        "042700",
        "COMPANY_RESEARCH",
        mode,
        "fixture",
        now,
    )
    .unwrap()
}

#[test]
fn original_and_corrected_judgments_keep_exact_bytes_first_capture_and_unknowns() {
    let temp = Temp::new();
    let old = row("original false risk", "LATEST_BEFORE_REPLACEMENT", NOW);
    let new = row(
        "corrected explanation",
        "GENERATED_BEFORE_PUBLICATION",
        NOW + 1,
    );
    artifacts::put(&temp.0, vec![old.clone()], NOW).unwrap();
    artifacts::put(&temp.0, vec![new.clone()], NOW + 1).unwrap();
    assert_eq!(
        artifacts::history(&temp.0, "KR", "042700", None, None).unwrap(),
        vec![old.clone(), new.clone()]
    );
    let retry = row(
        "original false risk",
        "GENERATED_BEFORE_PUBLICATION",
        NOW + 99,
    );
    assert_eq!(
        artifacts::put(&temp.0, vec![retry], NOW + 99).unwrap()[0].unchanged,
        1
    );
    assert_eq!(
        artifacts::history(&temp.0, "KR", "042700", None, Some(NOW)).unwrap(),
        vec![old]
    );
    assert!(
        artifacts::history(&temp.0, "KR", "042700", None, Some(NOW - 1))
            .unwrap()
            .is_empty()
    );
    assert!(
        artifacts::history(&temp.0, "US", "042700", None, None)
            .unwrap()
            .is_empty()
    );
    assert!(
        artifacts::history(
            &temp.0,
            "KR",
            "042700",
            Some("COMPANY_DECISION_PACKET"),
            None
        )
        .unwrap()
        .is_empty()
    );
}

#[test]
fn corrupt_committed_history_is_an_error_not_an_empty_replacement_base() {
    let temp = Temp::new();
    let old = row("old", "LATEST_BEFORE_REPLACEMENT", NOW);
    artifacts::put(&temp.0, vec![old.clone()], NOW).unwrap();
    let path =
        layout::partition_dir(&temp.0, SPEC.dataset, &artifacts::partition(&old).unwrap()).unwrap();
    std::fs::write(path.join("CURRENT"), "broken-generation").unwrap();
    assert!(artifacts::history(&temp.0, "KR", "042700", None, None).is_err());
    assert!(
        artifacts::put(
            &temp.0,
            vec![row("new", "GENERATED_BEFORE_PUBLICATION", NOW + 1)],
            NOW + 1
        )
        .is_err()
    );
}

#[test]
fn mutated_metadata_future_cutoff_or_execution_authority_cannot_enter_history() {
    let temp = Temp::new();
    let mut bad = row("bad", "GENERATED_BEFORE_PUBLICATION", NOW);
    bad.document_sha256 = "fake".into();
    assert!(artifacts::put(&temp.0, vec![bad], NOW).is_err());
    let source = row("input", "GENERATED_BEFORE_PUBLICATION", NOW).document;
    for bad in [
        source.replace("RESEARCH_ONLY", "EXECUTION"),
        source.replace("2025-09-30", "2030-09-30"),
        source.replace("\"KR\"", "\"US\""),
    ] {
        assert!(
            artifacts::artifact_row(
                bad,
                "KR",
                "042700",
                "COMPANY_RESEARCH",
                "GENERATED_BEFORE_PUBLICATION",
                "fixture",
                NOW
            )
            .is_err()
        );
    }
    assert!(artifacts::history(&temp.0, "KR", "042700", Some("UNKNOWN_KIND"), None).is_err());
    assert!(artifacts::history(&temp.0, "KR", "../042700", None, None).is_err());
    assert!(artifacts::history(&temp.0, "KR", "042700", None, Some(-1)).is_err());
}

#[test]
fn valid_source_document_in_the_wrong_partition_is_not_a_matching_history() {
    let temp = Temp::new();
    let old = row("wrong month", "LATEST_BEFORE_REPLACEMENT", NOW);
    let partition = artifacts::partition(&old)
        .unwrap()
        .replace("month=2025-09", "month=2025-08");
    stock_analysis::docstore::append(&temp.0, &SPEC, &partition, vec![old], NOW).unwrap();
    assert!(artifacts::history(&temp.0, "KR", "042700", None, None).is_err());
}
