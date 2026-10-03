//! Native append integrity and publication causality; no source dates grant availability.
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use stock_analysis::{
    docstore,
    knowledge::{self, EXISTING, PREPARED, PUBLISHED, SPEC},
};
use stock_lake::layout;

struct Temp(PathBuf);
static TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(0);
impl Temp {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "stock-analysis-knowledge-{}-{}-{}",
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
const ID: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const EVENT: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
fn row(content: &str, phase: &str, now: i64) -> knowledge::KnowledgeEvent {
    let text = format!(
        "{{\r\n\t\"schema_version\":\"knowledge_item.v1\",\"item_id\":\"{ID}\",\"kind\":\"SYMBOL_THESIS\",\"symbol\":\"NVDA\",\"title\":\"reference\",\"content\":\"{content}\",\"source\":\"fixture\",\"registered_at\":\"unknown\"}}\r\n"
    );
    knowledge::event(text, EVENT, phase, "fixture", now).unwrap()
}

#[test]
fn old_raw_preparation_and_publication_are_distinct_and_retry_cannot_change_input() {
    let temp = Temp::new();
    let old = row("original", EXISTING, 10);
    let prepared = row("corrected", PREPARED, 10);
    knowledge::put(&temp.0, vec![old.clone(), prepared.clone()], 10).unwrap();
    let published = row("corrected", PUBLISHED, 20);
    knowledge::put(&temp.0, vec![published.clone()], 20).unwrap();
    let all = knowledge::history(&temp.0, "SYMBOL_THESIS", ID, None).unwrap();
    assert_eq!(all.len(), 3);
    assert!(all.contains(&old) && all.contains(&prepared) && all.contains(&published));
    assert!(
        knowledge::history(&temp.0, "SYMBOL_THESIS", ID, Some(9))
            .unwrap()
            .is_empty()
    );
    assert!(
        !knowledge::history(&temp.0, "SYMBOL_THESIS", ID, Some(10))
            .unwrap()
            .iter()
            .any(|r| r.phase == PUBLISHED)
    );
    assert_eq!(
        knowledge::put(&temp.0, vec![row("corrected", PUBLISHED, 99)], 99).unwrap()[0].unchanged,
        1
    );
    assert_eq!(
        knowledge::history(&temp.0, "SYMBOL_THESIS", ID, None).unwrap(),
        all
    );
    assert!(knowledge::put(&temp.0, vec![row("forged", PREPARED, 30)], 30).is_err());
    let mut tampered = row("corrected", PREPARED, 30);
    tampered.document_sha256 = "fake".into();
    assert!(knowledge::put(&temp.0, vec![tampered], 30).is_err());
}

#[test]
fn uncommitted_same_batch_future_or_foreign_preparation_cannot_attest_publication() {
    let temp = Temp::new();
    assert!(knowledge::put(&temp.0, vec![row("new", PUBLISHED, 20)], 20).is_err());
    assert!(
        knowledge::put(
            &temp.0,
            vec![row("new", PREPARED, 10), row("new", PUBLISHED, 20)],
            20
        )
        .is_err()
    );
    knowledge::put(&temp.0, vec![row("new", PREPARED, 30)], 30).unwrap();
    assert!(knowledge::put(&temp.0, vec![row("new", PUBLISHED, 20)], 20).is_err());
    assert!(knowledge::put(&temp.0, vec![row("different", PUBLISHED, 40)], 40).is_err());
    assert!(knowledge::put(&temp.0, vec![row("new", PUBLISHED, 40)], 39).is_err());
    knowledge::put(&temp.0, vec![row("new", PUBLISHED, 40)], 40).unwrap();
    let mut backwards = row("another attempt", PREPARED, 35);
    backwards.event_id = "dddddddddddddddddddddddddddddddd".into();
    assert!(knowledge::put(&temp.0, vec![backwards], 45).is_err());
}

#[test]
fn duplicate_identity_headers_and_unsafe_paths_cannot_enter_the_archive() {
    let original = row("input", PREPARED, 10).document;
    let duplicate = original.replace(
        "\"kind\":",
        "\"item_id\":\"ffffffffffffffffffffffffffffffff\",\"kind\":",
    );
    assert!(knowledge::event(duplicate, EVENT, PREPARED, "fixture", 10).is_err());
    assert!(
        knowledge::event(
            original.clone() + " trailing",
            EVENT,
            PREPARED,
            "fixture",
            10
        )
        .is_err()
    );
    assert!(knowledge::event(original, EVENT, PREPARED, "../writer", 10).is_err());
    assert!(
        knowledge::history(
            std::path::Path::new("unused"),
            "SYMBOL_THESIS",
            "../unsafe",
            None
        )
        .is_err()
    );
    assert!(knowledge::history(std::path::Path::new("unused"), "UNKNOWN", ID, None).is_err());
}

#[test]
fn compact_capture_reads_a_bucket_once_filters_future_and_keeps_private_current_heads() {
    let temp = Temp::new();
    knowledge::put(&temp.0, vec![row("version A", PREPARED, 10)], 10).unwrap();
    knowledge::put(&temp.0, vec![row("version A", PUBLISHED, 20)], 20).unwrap();
    let second = "cccccccccccccccccccccccccccccccc";
    let absent = "eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee";
    assert_eq!(
        knowledge::partition("SYMBOL_THESIS", ID).unwrap(),
        knowledge::partition("SYMBOL_THESIS", second).unwrap()
    );
    assert_eq!(
        knowledge::partition("SYMBOL_THESIS", ID).unwrap(),
        knowledge::partition("SYMBOL_THESIS", absent).unwrap()
    );
    let text = row("future preparation", PREPARED, 30)
        .document
        .replace(ID, second);
    knowledge::put(
        &temp.0,
        vec![knowledge::event(text, EVENT, PREPARED, "fixture", 30).unwrap()],
        30,
    )
    .unwrap();
    let ids = vec![
        ("SYMBOL_THESIS".into(), second.into()),
        ("SYMBOL_THESIS".into(), ID.into()),
        ("SYMBOL_THESIS".into(), absent.into()),
    ];
    let captured = knowledge::reference_capture(&temp.0, &ids, 25).unwrap();
    assert_eq!(captured.partitions_read, 1);
    assert!(captured.reference_items[0].latest_events.is_empty());
    assert_eq!(captured.current_items[0].latest_events[0].phase, PREPARED);
    assert_eq!(
        captured.reference_items[1].latest_events[0].phase,
        PUBLISHED
    );
    assert_eq!(
        captured.reference_items[1].preparations[0].observed_at_ns,
        10
    );
    assert!(captured.reference_items[2].latest_events.is_empty());
    assert!(captured.current_items[2].latest_events.is_empty());
    let text = serde_json::to_string(&captured).unwrap();
    assert!(!text.contains("version A") && !text.contains("\"document\":"));
    assert!(knowledge::reference_capture(&temp.0, &[ids[0].clone(), ids[0].clone()], 25).is_err());
    let part = knowledge::partition("SYMBOL_THESIS", ID).unwrap();
    let pointer = layout::partition_dir(&temp.0, SPEC.dataset, &part)
        .unwrap()
        .join("CURRENT");
    std::fs::write(pointer, "corrupt").unwrap();
    assert!(knowledge::reference_capture(&temp.0, &ids, 0).is_err());
}

#[test]
fn corrupted_pointer_foreign_partition_and_orphan_publication_fail_closed() {
    let temp = Temp::new();
    let prepared = row("new", PREPARED, 10);
    let part = knowledge::partition(&prepared.kind, &prepared.item_id).unwrap();
    knowledge::put(&temp.0, vec![prepared.clone()], 10).unwrap();
    let dir = layout::partition_dir(&temp.0, SPEC.dataset, &part).unwrap();
    std::fs::write(dir.join("CURRENT"), "broken").unwrap();
    assert!(knowledge::history(&temp.0, "SYMBOL_THESIS", ID, None).is_err());
    assert!(knowledge::put(&temp.0, vec![row("new", PUBLISHED, 20)], 20).is_err());
    let foreign = Temp::new();
    let other = knowledge::partition("SYMBOL_THESIS", "ccccccccccccccccccccccccccccccc1").unwrap();
    assert_ne!(part, other);
    docstore::append(&foreign.0, &SPEC, &other, vec![prepared], 10).unwrap();
    assert!(
        knowledge::history(
            &foreign.0,
            "SYMBOL_THESIS",
            "ccccccccccccccccccccccccccccccc1",
            None
        )
        .is_err()
    );
    let orphan = Temp::new();
    docstore::append(&orphan.0, &SPEC, &part, vec![row("new", PUBLISHED, 20)], 20).unwrap();
    assert!(knowledge::history(&orphan.0, "SYMBOL_THESIS", ID, None).is_err());
    assert!(knowledge::history(&orphan.0, "SYMBOL_THESIS", ID, Some(19)).is_err());
}
