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
