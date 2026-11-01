//! `analysis_deep.v1` — the store the producers write, and the conversion of the old stores.

use std::path::{Path, PathBuf};

use serde_json::json;
use stock_analysis::deep::{self, DeepCache, DeepRow, bucket_of, deep_partition, legacy_partition};
use stock_analysis::docstore::{self, DocRow};
use stock_lake::layout;

const SECOND: i64 = 1_000_000_000;

struct Temp(PathBuf);

impl Temp {
    fn new(tag: &str) -> Temp {
        let dir = std::env::temp_dir().join(format!(
            "stock-analysis-deep-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        Temp(dir)
    }

    fn data(&self) -> PathBuf {
        self.0.join("data")
    }

    fn lake(&self) -> PathBuf {
        self.0.join("data/lake/analysis")
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn doc(market: &str, symbol: &str, analysis_id: &str, pit: &str) -> String {
    serde_json::to_string_pretty(&json!({
        "schema_version": "company_analysis.v1",
        "analysis_id": analysis_id,
        "revision": "company_analysis:test.v1",
        "pit_cutoff": pit,
        "identity": {"market": market, "symbol": symbol, "name": symbol},
        "news": [{"title": format!("{symbol} {analysis_id}")}],
    }))
    .unwrap()
        + "\n"
}

fn generations(lake: &Path, partition: &str) -> Vec<String> {
    let dir = layout::partition_dir(lake, "analysis_deep", partition).unwrap();
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .filter_map(Result::ok)
        .map(|e| e.file_name().to_string_lossy().to_string())
        .filter(|n| n.starts_with("gen-"))
        .collect();
    names.sort();
    names
}

#[test]
fn derived_publication_locks_the_exact_current_source_and_refuses_superseded_or_forged_pins() {
    let temp = Temp::new("source-publication");
    let lake = temp.lake();
    deep::put(
        &lake,
        "KR",
        vec![doc("KR", "005930", "original", "2026-09-01T00:00:00Z")],
        "fixture",
        SECOND,
    )
    .unwrap();
    let original = deep::get(&lake, "KR", "005930", None).unwrap().unwrap();
    let expected = deep::ExpectedParent {
        analysis_id: &original.analysis_id,
        document_sha256: &original.source_sha256,
    };
    let lock = deep::lock_current_source(&lake, "KR", "005930", &expected).unwrap();
    lock.verify().unwrap();
    lock.release().unwrap();
    let wrong = deep::ExpectedParent {
        analysis_id: &original.analysis_id,
        document_sha256: &"0".repeat(64),
    };
    assert!(
        deep::lock_current_source(&lake, "KR", "005930", &wrong)
            .unwrap_err()
            .to_string()
            .contains("ANALYSIS_SOURCE_CHANGED")
    );
    deep::put(
        &lake,
        "KR",
        vec![doc("KR", "005930", "correction", "2026-09-01T00:00:00Z")],
        "fixture",
        2 * SECOND,
    )
    .unwrap();
    assert!(
        deep::lock_current_source(&lake, "KR", "005930", &expected)
            .unwrap_err()
            .to_string()
            .contains("ANALYSIS_SOURCE_CHANGED")
    );
    assert!(
        deep::get(&lake, "KR", "005930", Some("original"))
            .unwrap()
            .is_some()
    );
    let latest = deep::get(&lake, "KR", "005930", None).unwrap().unwrap();
    let expected_latest = deep::ExpectedParent {
        analysis_id: &latest.analysis_id,
        document_sha256: &latest.source_sha256,
    };
    deep::lock_current_source(&lake, "KR", "005930", &expected_latest)
        .unwrap()
        .release()
        .unwrap();
}

#[test]
fn derived_publication_refuses_corrupt_source_columns_without_calling_them_a_changed_source() {
    let temp = Temp::new("source-publication-columns");
    let lake = temp.lake();
    deep::put(
        &lake,
        "US",
        vec![doc("US", "NVDA", "original", "2026-09-01T00:00:00Z")],
        "fixture",
        SECOND,
    )
    .unwrap();
    let original = deep::get(&lake, "US", "nvda", None).unwrap().unwrap();
    let expected = deep::ExpectedParent {
        analysis_id: &original.analysis_id,
        document_sha256: &original.source_sha256,
    };
    deep::lock_current_source(&lake, "US", "nvda", &expected)
        .unwrap()
        .release()
        .unwrap();
    let mut forged = original.clone();
    forged.source_sha256 = "0".repeat(64);
    docstore::upsert(
        &lake,
        &deep::DEEP_SPEC,
        &deep_partition("US", bucket_of("NVDA")),
        vec![forged],
        2 * SECOND,
    )
    .unwrap();
    let error = deep::lock_current_source(&lake, "US", "NVDA", &expected)
        .unwrap_err()
        .to_string();
    assert!(error.contains("columns differ"));
    assert!(!error.contains("ANALYSIS_SOURCE_CHANGED"));
}

#[test]
fn source_publication_and_restoration_choose_the_readers_same_batch_tie() {
    let temp = Temp::new("source-publication-tie");
    let lake = temp.lake();
    let pit = "2026-09-01T00:00:00Z";
    deep::put(
        &lake,
        "KR",
        vec![
            doc("KR", "005930", "first", pit),
            doc("KR", "005930", "second", pit),
        ],
        "fixture",
        SECOND,
    )
    .unwrap();
    let selected = deep::get(&lake, "KR", "005930", None).unwrap().unwrap();
    let expected = deep::ExpectedParent {
        analysis_id: &selected.analysis_id,
        document_sha256: &selected.source_sha256,
    };
    let publication = deep::lock_current_source(&lake, "KR", "005930", &expected)
        .and_then(|lock| lock.release().map_err(Into::into));
    let restoration = deep::put_if_current(
        &lake,
        "KR",
        doc("KR", "005930", "child", pit),
        "fixture",
        &expected,
        2 * SECOND,
    );
    assert!(
        publication.is_ok() && restoration.is_ok(),
        "publication={publication:?}, restoration={restoration:?}"
    );
    assert_eq!(
        deep::get(&lake, "KR", "005930", None)
            .unwrap()
            .unwrap()
            .analysis_id,
        "child"
    );
    for id in ["first", "second"] {
        assert!(
            deep::get(&lake, "KR", "005930", Some(id))
                .unwrap()
                .is_some()
        );
    }
}

#[test]
fn conditional_append_preserves_parent_retries_and_refuses_stale_or_wrong_hash() {
    let temp = Temp::new("conditional");
    let lake = temp.lake();
    let parent = doc("US", "NVDA", "parent", "2026-10-01T12:00:00Z");
    deep::put(&lake, "US", vec![parent.clone()], "fixture", SECOND).unwrap();
    let parent_row = deep::get(&lake, "US", "NVDA", None).unwrap().unwrap();
    let expected = deep::ExpectedParent {
        analysis_id: "parent",
        document_sha256: &parent_row.source_sha256,
    };
    let child = doc("US", "NVDA", "child", "2026-10-01T12:00:00Z");
    assert!(
        deep::put_if_current(&lake, "US", child.clone(), "fixture", &expected, SECOND).is_err()
    );
    let wrong_hash = deep::ExpectedParent {
        analysis_id: "parent",
        document_sha256: &"0".repeat(64),
    };
    assert!(
        deep::put_if_current(
            &lake,
            "US",
            child.clone(),
            "fixture",
            &wrong_hash,
            2 * SECOND
        )
        .is_err()
    );
    assert_eq!(
        deep::put_if_current(&lake, "US", child.clone(), "fixture", &expected, 2 * SECOND)
            .unwrap()
            .added,
        1
    );
    assert_eq!(
        deep::put_if_current(&lake, "US", child.clone(), "fixture", &expected, 3 * SECOND)
            .unwrap()
            .unchanged,
        1
    );
    assert_eq!(
        deep::get(&lake, "US", "NVDA", Some("parent"))
            .unwrap()
            .unwrap()
            .document,
        parent
    );
    deep::put(
        &lake,
        "US",
        vec![doc("US", "NVDA", "newer", "2026-10-01T13:00:00Z")],
        "fixture",
        4 * SECOND,
    )
    .unwrap();
    assert!(deep::put_if_current(&lake, "US", child, "fixture", &expected, 5 * SECOND).is_err());
    assert_eq!(deep::read_rows(&lake, "US").unwrap().len(), 3);
    assert_eq!(
        deep::get(&lake, "US", "NVDA", None)
            .unwrap()
            .unwrap()
            .analysis_id,
        "newer"
    );
}

#[test]
fn two_conditional_writers_cannot_both_publish_from_the_same_parent() {
    let temp = Temp::new("conditional-race");
    let lake = temp.lake();
    deep::put(
        &lake,
        "US",
        vec![doc("US", "NVDA", "parent", "2026-10-01T12:00:00Z")],
        "fixture",
        SECOND,
    )
    .unwrap();
    let digest = deep::get(&lake, "US", "NVDA", None)
        .unwrap()
        .unwrap()
        .source_sha256;
    let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
    let workers: Vec<_> = ["child-a", "child-b"]
        .into_iter()
        .map(|id| {
            let lake = lake.clone();
            let digest = digest.clone();
            let barrier = barrier.clone();
            std::thread::spawn(move || {
                barrier.wait();
                deep::put_if_current(
                    &lake,
                    "US",
                    doc("US", "NVDA", id, "2026-10-01T12:00:00Z"),
                    "fixture",
                    &deep::ExpectedParent {
                        analysis_id: "parent",
                        document_sha256: &digest,
                    },
                    2 * SECOND,
                )
            })
        })
        .collect();
    let results: Vec<_> = workers
        .into_iter()
        .map(|worker| worker.join().unwrap())
        .collect();
    assert_eq!(results.iter().filter(|result| result.is_ok()).count(), 1);
    assert_eq!(results.iter().filter(|result| result.is_err()).count(), 1);
    assert_eq!(deep::read_rows(&lake, "US").unwrap().len(), 2);
}

#[test]
fn put_appends_revisions_and_reads_the_newest() {
    let t = Temp::new("put");
    let lake = t.lake();
    let first = doc("KR", "005930", "a1", "2026-09-01T06:00:00+00:00");
    let report = deep::put(&lake, "KR", vec![first.clone()], "test", SECOND).unwrap();
    assert_eq!(
        (report.added, report.unchanged, report.refused.len()),
        (1, 0, 0)
    );
    assert_eq!(report.partitions.len(), 1);
    assert_eq!(
        report.partitions[0].partition,
        deep_partition("KR", bucket_of("005930"))
    );

    // The same document again adds nothing and commits nothing.
    let again = deep::put(&lake, "KR", vec![first.clone()], "test", 2 * SECOND).unwrap();
    assert_eq!((again.added, again.unchanged), (0, 1));
    assert_eq!(
        again.partitions[0].generation,
        report.partitions[0].generation
    );

    // A re-analysis is a new row; the earlier revision stays readable by id.
    let second = doc("KR", "005930", "a2", "2026-09-02T06:00:00+00:00");
    deep::put(&lake, "KR", vec![second.clone()], "test", 3 * SECOND).unwrap();
    let current = deep::get(&lake, "KR", "005930", None).unwrap().unwrap();
    assert_eq!(current.analysis_id, "a2");
    assert_eq!(current.document, second, "document stored byte for byte");
    assert_eq!(current.source_path, "producer:test");
    let pinned = deep::get(&lake, "KR", "005930", Some("a1"))
        .unwrap()
        .unwrap();
    assert_eq!(pinned.document, first);
    assert!(deep::get(&lake, "KR", "000660", None).unwrap().is_none());

    // Same cutoff (a refill of the same evidence): the later write is current.
    let refill = doc("KR", "005930", "a3", "2026-09-02T06:00:00+00:00");
    deep::put(&lake, "KR", vec![refill], "test", 4 * SECOND).unwrap();
    assert_eq!(
        deep::get(&lake, "KR", "005930", None)
            .unwrap()
            .unwrap()
            .analysis_id,
        "a3"
    );
    // An older cutoff written later does not displace the newer analysis.
    let older = doc("KR", "005930", "a0", "2026-08-01T06:00:00+00:00");
    deep::put(&lake, "KR", vec![older], "test", 5 * SECOND).unwrap();
    assert_eq!(
        deep::get(&lake, "KR", "005930", None)
            .unwrap()
            .unwrap()
            .analysis_id,
        "a3"
    );
    assert_eq!(deep::read_rows(&lake, "KR").unwrap().len(), 4);

    // The surface cache sees each commit.
    let cached = DeepCache::global()
        .get(&lake, "KR", "005930")
        .unwrap()
        .unwrap();
    assert_eq!(cached.pit_cutoff_ns, current.pit_cutoff_ns);
    assert!(cached.text.contains("\"a3\""));
    let newest = doc("KR", "005930", "a4", "2026-09-03T06:00:00+00:00");
    deep::put(&lake, "KR", vec![newest], "test", 6 * SECOND).unwrap();
    let cached = DeepCache::global()
        .get(&lake, "KR", "005930")
        .unwrap()
        .unwrap();
    assert!(cached.text.contains("\"a4\""));
    // The desk's census counts the held bucket's document and its text (other tests share the
    // process-wide cache: at least this one).
    let (buckets, docs, bytes) = DeepCache::global().census();
    assert!(buckets >= 1 && docs >= 1 && bytes >= cached.text.len());
}

#[test]
fn a_live_holders_lock_is_never_broken() {
    let t = Temp::new("lock");
    let lake = t.lake();
    let partition = deep_partition("KR", bucket_of("005930"));
    let dir = layout::partition_dir(&lake, "analysis_deep", &partition).unwrap();
    // A holder whose heartbeat is fresh (a writer mid-commit): the store waits, then refuses —
    // it breaks only a lock whose heartbeat went silent (a killed writer).
    let held = stock_lake::PartitionLock::acquire(&dir, "other", std::time::Duration::from_secs(1))
        .unwrap();
    let error = deep::put(
        &lake,
        "KR",
        vec![doc("KR", "005930", "a1", "2026-09-01T06:00:00+00:00")],
        "test",
        SECOND,
    )
    .unwrap_err();
    assert!(error.to_string().contains("locked"), "{error}");
    drop(held);
    let report = deep::put(
        &lake,
        "KR",
        vec![doc("KR", "005930", "a1", "2026-09-01T06:00:00+00:00")],
        "test",
        SECOND,
    )
    .unwrap();
    assert_eq!(report.added, 1);
}

#[test]
fn put_refuses_what_is_not_this_markets_analysis() {
    let t = Temp::new("refuse");
    let lake = t.lake();
    let report = deep::put(
        &lake,
        "KR",
        vec![
            doc("US", "NVDA", "u1", "2026-09-01T06:00:00+00:00"),
            "{not json".to_string(),
            json!({"schema_version": "company_analysis.v1"}).to_string(),
            doc("KR", "005930", "k1", "not a time"),
            doc("KR", "000660", "k2", "2026-09-01T06:00:00+00:00"),
        ],
        "test",
        SECOND,
    )
    .unwrap();
    assert_eq!(report.offered, 5);
    assert_eq!(report.added, 1);
    let refused: Vec<&str> = report.refused.iter().map(|(at, _)| at.as_str()).collect();
    assert_eq!(
        refused,
        [
            "documents[0]",
            "documents[1]",
            "documents[2]",
            "documents[3]"
        ]
    );
    assert!(deep::put(&lake, "JP", vec![], "test", SECOND).is_err());
}

#[test]
fn one_commit_per_bucket_and_superseded_generations_are_collected() {
    let t = Temp::new("buckets");
    let lake = t.lake();
    let symbols: Vec<String> = (0..200).map(|i| format!("{:06}", i * 37)).collect();
    let docs: Vec<String> = symbols
        .iter()
        .map(|s| doc("KR", s, &format!("id-{s}"), "2026-09-01T06:00:00+00:00"))
        .collect();
    let report = deep::put(&lake, "KR", docs, "test", SECOND).unwrap();
    assert_eq!(report.added, 200);
    let buckets: std::collections::BTreeSet<u32> = symbols.iter().map(|s| bucket_of(s)).collect();
    assert_eq!(report.partitions.len(), buckets.len());
    assert!(
        buckets.len() > 24,
        "symbols spread over the buckets: {}",
        buckets.len()
    );
    assert_eq!(deep::latest(&lake, "KR").unwrap().len(), 200);

    // Three more saves into one bucket: the generation just superseded stays, older ones past
    // the reader grace go (the clock is far past the commits' own time).
    let symbol = &symbols[0];
    let partition = deep_partition("KR", bucket_of(symbol));
    let far = i64::MAX / 2;
    for (i, pit) in ["2026-09-02", "2026-09-03", "2026-09-04"]
        .iter()
        .enumerate()
    {
        let text = doc(
            "KR",
            symbol,
            &format!("r{i}"),
            &format!("{pit}T06:00:00+00:00"),
        );
        let outcome = deep::put(&lake, "KR", vec![text], "test", far).unwrap();
        assert_eq!(outcome.partitions[0].gc_error, None);
    }
    let kept = generations(&lake, &partition);
    assert_eq!(kept.len(), 2, "current + the one it superseded: {kept:?}");
    assert_eq!(
        deep::get(&lake, "KR", symbol, None)
            .unwrap()
            .unwrap()
            .analysis_id,
        "r2"
    );
}

#[test]
fn convert_carries_the_json_files_and_the_first_layout_then_verifies() {
    let t = Temp::new("convert");
    let (data, lake) = (t.data(), t.lake());
    let folder = data.join("observe/company_analysis");
    std::fs::create_dir_all(&folder).unwrap();
    let samsung = doc("KR", "005930", "s1", "2026-09-01T06:00:00+00:00");
    std::fs::write(folder.join("KR_005930.json"), &samsung).unwrap();
    std::fs::write(
        folder.join("KR_000660.json"),
        doc("KR", "000660", "h1", "2026-09-01T06:00:00+00:00"),
    )
    .unwrap();
    // Refused: the name says one instrument, the document another; a US file is another market.
    std::fs::write(
        folder.join("KR_035420.json"),
        doc("KR", "000660", "x1", "2026-09-01T06:00:00+00:00"),
    )
    .unwrap();
    std::fs::write(
        folder.join("US_NVDA.json"),
        doc("US", "NVDA", "n1", "2026-09-01T06:00:00+00:00"),
    )
    .unwrap();
    // The first layout (one partition per market) holds an older revision of 005930.
    let legacy = deep::document_row(
        doc("KR", "005930", "s0", "2026-08-01T06:00:00+00:00"),
        "KR",
        None,
        "data/observe/company_analysis/KR_005930.json".into(),
        None,
        SECOND,
    )
    .unwrap();
    docstore::append::<DeepRow>(
        &lake,
        &deep::DEEP_SPEC,
        &legacy_partition("KR"),
        vec![legacy],
        SECOND,
    )
    .unwrap();

    let before = deep::verify(&data, &lake, "KR").unwrap();
    assert_eq!(before.files_in_lake.len(), 0);
    assert_eq!(before.legacy_missing.len(), 1);

    let report = deep::convert(&data, &lake, "KR", 2 * SECOND).unwrap();
    assert_eq!(
        (
            report.files,
            report.legacy_rows,
            report.added,
            report.refused.len(),
            report.rows
        ),
        (3, 1, 3, 1, 3)
    );
    let again = deep::convert(&data, &lake, "KR", 3 * SECOND).unwrap();
    assert_eq!((again.added, again.unchanged), (0, 3));

    let after = deep::verify(&data, &lake, "KR").unwrap();
    assert_eq!(after.files_in_lake.len(), 2);
    assert_eq!(after.files_not_in_lake, vec![folder.join("KR_035420.json")]);
    assert!(after.legacy_missing.is_empty());
    assert!(after.corrupt_rows.is_empty());
    let current = deep::get(&lake, "KR", "005930", None).unwrap().unwrap();
    assert_eq!(current.document, samsung);
    assert_eq!(
        current.source_path,
        "data/observe/company_analysis/KR_005930.json"
    );
    assert!(current.source_mtime_ns.is_some());
    assert!(
        deep::get(&lake, "KR", "005930", Some("s0"))
            .unwrap()
            .is_some()
    );
    assert_eq!(current.key(), "005930\u{1f}s1");
}

/// Memory inventory #8: a market read one bucket at a time, or a few symbols at a time, is the
/// map `latest` gives — each instrument's newer revision over its older one, every instrument in
/// its own bucket once.
#[test]
fn states_are_the_current_analyses_sections_without_the_documents() {
    let t = Temp::new("states");
    let lake = t.lake();
    let with_sections = |symbol: &str, id: &str, pit: &str, reason: &str| {
        serde_json::to_string(&json!({
            "schema_version": "company_analysis.v1",
            "analysis_id": id,
            "revision": "company_analysis:test.v1",
            "pit_cutoff": pit,
            "identity": {"market": "US", "symbol": symbol, "name": symbol},
            "evidence": {"sections": [
                {"section": "fundamentals", "source": "sec_edgar_companyfacts", "blank_reason": null},
                {"section": "fund_holdings", "source": "sec_nport", "blank_reason": reason},
                {"section": 7},
            ]},
        }))
        .unwrap()
    };
    deep::put(
        &lake,
        "US",
        vec![
            with_sections(
                "AAPL",
                "a1",
                "2026-09-01T20:00:00+00:00",
                "provider not configured",
            ),
            doc("US", "MSFT", "m1", "2026-09-01T20:00:00+00:00"),
        ],
        "test",
        SECOND,
    )
    .unwrap();
    deep::put(
        &lake,
        "US",
        vec![with_sections("AAPL", "a2", "2026-09-02T20:00:00+00:00", "")],
        "test",
        2 * SECOND,
    )
    .unwrap();
    let states = deep::states(&lake, "US").unwrap();
    let symbols: Vec<&str> = states.iter().map(|s| s.symbol.as_str()).collect();
    assert_eq!(symbols, ["AAPL", "MSFT"]);
    let aapl = &states[0];
    assert_eq!(aapl.analysis_id, "a2", "the current analysis");
    assert_eq!(aapl.pit_cutoff, "2026-09-02T20:00:00+00:00");
    assert_eq!(aapl.written_at_ns, 2 * SECOND);
    let sections = aapl.sections.as_ref().expect("an object");
    assert_eq!(sections.len(), 3);
    assert_eq!(sections[0].section.as_deref(), Some("fundamentals"));
    assert_eq!(
        sections[0].source.as_deref(),
        Some("sec_edgar_companyfacts")
    );
    assert_eq!(sections[0].blank_reason, None);
    assert_eq!(sections[1].blank_reason.as_deref(), Some(""));
    assert_eq!(
        sections[2].section.as_deref(),
        Some("7"),
        "a non-string as its JSON"
    );
    assert_eq!(
        states[1].sections,
        Some(Vec::new()),
        "no evidence = no sections"
    );
    assert_eq!(deep::section_states("[1, 2]"), None, "not an object");
    assert_eq!(deep::section_states("{"), None);
}

#[test]
fn bucket_and_symbol_reads_are_latest_in_parts() {
    let t = Temp::new("parts");
    let lake = t.lake();
    let symbols: Vec<String> = (0..60).map(|i| format!("{:06}", i * 53)).collect();
    let first: Vec<String> = symbols
        .iter()
        .map(|s| doc("KR", s, &format!("a-{s}"), "2026-09-01T06:00:00+00:00"))
        .collect();
    deep::put(&lake, "KR", first, "test", SECOND).unwrap();
    // A newer revision of every third instrument.
    let newer: Vec<String> = symbols
        .iter()
        .step_by(3)
        .map(|s| doc("KR", s, &format!("b-{s}"), "2026-09-02T06:00:00+00:00"))
        .collect();
    deep::put(&lake, "KR", newer, "test", 2 * SECOND).unwrap();

    let whole = deep::latest(&lake, "KR").unwrap();
    assert_eq!(whole.len(), 60);
    let mut parts = std::collections::BTreeMap::new();
    for bucket in 0..deep::DEEP_BUCKETS {
        for (symbol, row) in deep::latest_in_bucket(&lake, "KR", bucket).unwrap() {
            assert_eq!(bucket_of(&symbol), bucket);
            assert!(parts.insert(symbol, row).is_none());
        }
    }
    assert_eq!(parts, whole);
    // The index is the same rows' identities, without the documents.
    let index = deep::index(&lake, "KR").unwrap();
    assert_eq!(index.len(), whole.len());
    for identity in &index {
        let row = &whole[&identity.symbol];
        assert_eq!(
            (
                &identity.analysis_id,
                &identity.pit_cutoff,
                identity.written_at_ns
            ),
            (&row.analysis_id, &row.pit_cutoff, row.written_at_ns())
        );
    }

    let asked = [symbols[0].clone(), symbols[1].clone(), "999999".to_string()];
    let some = deep::latest_of(&lake, "KR", &asked).unwrap();
    assert_eq!(some.len(), 2, "a symbol with no analysis is absent");
    assert_eq!(some[&symbols[0]], whole[&symbols[0]]);
    assert_eq!(some[&symbols[0]].analysis_id, format!("b-{}", symbols[0]));
    assert_eq!(some[&symbols[1]].analysis_id, format!("a-{}", symbols[1]));
    assert!(deep::latest_in_bucket(&lake, "KR", deep::DEEP_BUCKETS).is_err());
}
