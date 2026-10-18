//! `purge-naver` (terms K1 §2.4): Python-identical documents, the fixture lake purged and
//! re-pointed under the partition locks, the superseded generations swept after the reader
//! window, a second run that finds nothing, and the receipt. Every document is synthetic
//! (`tests/fixtures/news_purge/gen_news_purge_golden.py`).

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use stock_analysis::deep::{
    self, DEEP_SPEC, DeepRow, ExpectedParent, bucket_of, deep_partition, legacy_partition,
};
use stock_analysis::docstore::{self, DocRow};
use stock_analysis::news_purge::{
    self, DeepReport, RepointIndex, Request, ScoreDataset, Verdict, refusal,
};
use stock_analysis::scores::{self, ScoreRow};
use stock_lake::{PartitionLock, layout};

const SECOND: i64 = 1_000_000_000;
const GOLDEN: &str = include_str!("fixtures/news_purge/news_purge_golden.json");
/// The cut-off the fixtures are cut at (all in-scope cut-offs are August / early September).
const STORED_BEFORE: &str = "2026-09-27T00:00:00+09:00";

struct Temp(PathBuf);

impl Temp {
    fn new(tag: &str) -> Temp {
        let dir = std::env::temp_dir().join(format!(
            "stock-analysis-news-purge-{tag}-{}-{}",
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

fn ns(text: &str) -> i64 {
    chrono::DateTime::parse_from_rfc3339(text)
        .unwrap()
        .timestamp_nanos_opt()
        .unwrap()
}

fn now() -> i64 {
    layout::now_ns().unwrap()
}

/// One golden document.
#[derive(Clone, Debug)]
struct Golden {
    symbol: String,
    pit_cutoff: String,
    stored_text: String,
    analysis_id: String,
    expected_text: Option<String>,
    expected_analysis_id: Option<String>,
    expected_items: Option<usize>,
    expected_members: Option<usize>,
    expected_activity: Option<usize>,
}

fn golden() -> (i64, HashMap<String, Golden>) {
    let value: Value = serde_json::from_str(GOLDEN).unwrap();
    assert_eq!(value["rule"], news_purge::RULE);
    assert_eq!(value["source"], news_purge::SOURCE);
    let docs = value["docs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| {
            let s = |k: &str| d[k].as_str().map(str::to_string);
            (
                s("name").unwrap(),
                Golden {
                    symbol: s("symbol").unwrap(),
                    pit_cutoff: s("pit_cutoff").unwrap(),
                    stored_text: s("stored_text").unwrap(),
                    analysis_id: s("analysis_id").unwrap(),
                    expected_text: s("expected_text"),
                    expected_analysis_id: s("expected_analysis_id"),
                    expected_items: d["expected_items"].as_u64().map(|n| n as usize),
                    expected_members: d["expected_members"].as_u64().map(|n| n as usize),
                    expected_activity: d["expected_activity"].as_u64().map(|n| n as usize),
                },
            )
        })
        .collect();
    (ns(value["at"].as_str().unwrap()), docs)
}

/// Per-article ids of the source anywhere in a document: `naver_news_<24 hex>` (the Python
/// evidence revision) and `naver_<24 hex>` (a `company_news.v1` KR item key).
fn article_ids(value: &Value) -> usize {
    match value {
        Value::String(s) => usize::from(
            s.strip_prefix("naver_news_")
                .or_else(|| s.strip_prefix("naver_"))
                .is_some_and(|hex| {
                    hex.len() == 24
                        && hex
                            .bytes()
                            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
                }),
        ),
        Value::Array(items) => items.iter().map(article_ids).sum(),
        Value::Object(map) => map.values().map(article_ids).sum(),
        _ => 0,
    }
}

fn sha256(text: &str) -> String {
    docstore::sha256_hex(text.as_bytes())
}

#[test]
fn golden_documents_are_purged_byte_for_byte_as_the_python_producer_writes_them() {
    let (at, docs) = golden();
    assert_eq!(docs.len(), 9);
    for (name, g) in &docs {
        if name != "E" {
            // The id rule on the originals (D is stored with CRLF line ends).
            assert_eq!(
                news_purge::content_analysis_id(&g.stored_text).as_deref(),
                Some(g.analysis_id.as_str()),
                "{name}"
            );
        }
        let verdict = news_purge::purge_document(&g.stored_text, &g.analysis_id, at);
        match name.as_str() {
            "C" => assert_eq!(verdict, Verdict::NoItems),
            "E" => assert_eq!(verdict, Verdict::Refused(refusal::ID_SERIALIZER_MISMATCH)),
            // In scope or not is the caller's clock; the document itself purges like the rest.
            "B" => match verdict {
                Verdict::Purged {
                    text,
                    analysis_id,
                    items,
                    ..
                } => {
                    assert_eq!(items, 2);
                    assert_eq!(news_purge::content_analysis_id(&text), Some(analysis_id));
                }
                other => panic!("B: {other:?}"),
            },
            _ => match verdict {
                Verdict::Purged {
                    text,
                    analysis_id,
                    items,
                    parts,
                } => {
                    assert_eq!(Some(&text), g.expected_text.as_ref(), "{name} text");
                    assert_eq!(
                        Some(&analysis_id),
                        g.expected_analysis_id.as_ref(),
                        "{name} id"
                    );
                    assert_eq!(Some(items), g.expected_items, "{name} items");
                    assert_eq!(Some(parts.members), g.expected_members, "{name} ids");
                    assert_eq!(parts.activity, g.expected_activity, "{name} activity");
                    assert!(!text.contains('\r'), "{name}: the producer's LF form");
                    assert!(text.contains(&news_purge::marker_of(&parts, at)));
                    // No title, URL, per-article id or headline reading of the source is left;
                    // the other source's item stays.
                    let doc: Value = serde_json::from_str(&text).unwrap();
                    let news = doc["news"].as_array().unwrap();
                    assert!(news.iter().all(|n| n["source"] != news_purge::SOURCE));
                    assert!(
                        !text.contains(&format!("https://example.com/synthetic/{}/0", g.symbol))
                    );
                    assert_eq!(news.len(), usize::from(name.starts_with('A')));
                    // The sections whose payload went say so; the other source's stays LIVE.
                    for section in doc["evidence"]["sections"].as_array().unwrap() {
                        if section["source"] == news_purge::SOURCE {
                            assert!(section.get("member_revisions").is_none(), "{name}");
                            assert_eq!(section["health"], news_purge::PURGED_HEALTH, "{name}");
                            assert_eq!(
                                section["blank_reason"],
                                format!("{}(2026-10-18)", news_purge::PURGED_ARTICLES)
                            );
                        } else if name == "F" {
                            assert_eq!(section["health"], news_purge::PURGED_HEALTH);
                            assert_eq!(
                                section["blank_reason"],
                                format!("{}(2026-10-18)", news_purge::PURGED_ACTIVITY)
                            );
                        } else {
                            assert_eq!(section["health"], "LIVE", "{name}");
                        }
                    }
                    assert!(doc.get("news_activity").is_none(), "{name}");
                    assert_eq!(article_ids(&doc), 0, "{name}: no per-article id left");
                    assert_eq!(news_purge::source_parts(&text), Ok(Default::default()));
                }
                other => panic!("{name}: {other:?}"),
            },
        }
    }
    // The marker: the release form when only `news` went, with the fields otherwise; the release
    // base's earlier marker on G stays beside the second one.
    let g = &docs["G"];
    let g_text = g.expected_text.as_ref().unwrap();
    assert_eq!(g_text.matches("news_purged:NAVER_K1_21D:").count(), 2);
    assert!(g_text.contains(":count=0:fields=evidence_members.2:at=2026-10-18T11:00:00Z"));
    assert!(
        docs["F"]
            .expected_text
            .as_ref()
            .unwrap()
            .contains(":count=0:fields=news_activity.2:")
    );
    assert!(
        docs["A"]
            .expected_text
            .as_ref()
            .unwrap()
            .contains(":count=3:fields=news.3,evidence_members.3:")
    );
    // A US `news_activity` (Finnhub) is not this rule's: a document with only that has nothing.
    let us = docs["F"]
        .stored_text
        .replace("\"market\": \"KR\"", "\"market\": \"US\"");
    assert_eq!(news_purge::source_parts(&us), Ok(Default::default()));
    // A text the producer did not write (here: re-serialised by serde) is refused, not rewritten.
    let a = &docs["A"];
    let reformatted =
        serde_json::to_string(&serde_json::from_str::<Value>(&a.stored_text).unwrap()).unwrap();
    assert_eq!(
        news_purge::purge_document(&reformatted, &a.analysis_id, at),
        Verdict::Refused(refusal::SERIALIZER_ROUNDTRIP_MISMATCH)
    );
}

/// The rows of the fixture lake as stored, by golden name.
struct Fixture {
    rows: HashMap<String, DeepRow>,
    score_written: [i64; 3],
}

fn row(g: &Golden, imported_at_ns: i64) -> DeepRow {
    deep::document_row(
        g.stored_text.clone(),
        "KR",
        None,
        "producer:fixture".into(),
        None,
        imported_at_ns,
    )
    .unwrap()
}

fn score_doc(symbol: &str, analysis_id: &str, file_sha: &str, generated: &str) -> String {
    serde_json::to_string_pretty(&json!({
        "schema": "company_analysis_scores.v1", "market": "KR", "symbol": symbol,
        "generated_at_utc": generated, "formula_revision": "fixture-formula",
        "analysis": {"analysis_id": analysis_id, "revision": "r", "evidence_set_id": "e",
                     "pit_cutoff": "p", "file_sha256": file_sha},
        "financial_comparison": {"analysis_id": analysis_id, "rows": []},
        "horizon_decision_scores": {"analysis_id": analysis_id, "scores": {"SWING": {"score": 61.5}},
            "filing_surface": {"schema_version": "filing_surface.v1", "analysis_id": analysis_id, "items": []}},
        "investment_sleeves": [],
        "metric_evaluations": {"digest": "0123456789abcdef"},
    }))
    .unwrap()
        + "\n"
}

/// The score batch's form: the laid pair beside the deep text's hash (`document_sha256` = the
/// text laid over stage 1 — the fixture lake has none, so the deep text laid alone).
fn rust_score_doc(
    symbol: &str,
    analysis_id: &str,
    file_sha: &str,
    laid_sha: &str,
    generated: &str,
) -> String {
    serde_json::to_string_pretty(&json!({
        "schema": "company_analysis_scores.v1", "market": "KR", "symbol": symbol,
        "generated_at_utc": generated, "formula_revision": "fixture-formula",
        "analysis": {"analysis_id": analysis_id, "revision": "r", "evidence_set_id": "e",
                     "pit_cutoff": "p", "file_sha256": file_sha, "document_sha256": laid_sha},
        "financial_comparison": {"analysis_id": analysis_id, "rows": []},
        "horizon_decision_scores": {"analysis_id": analysis_id, "scores": {"SWING": {"score": 61.5}},
            "filing_surface": {"schema_version": "filing_surface.v1", "analysis_id": analysis_id, "items": []}},
        "investment_sleeves": [],
        "metric_evaluations": {"digest": "0123456789abcdef"},
    }))
    .unwrap()
        + "\n"
}

/// sha256 of `text` laid as the score batch lays it with no stage 1 (`read::lay_over`).
fn laid_sha(symbol: &str, text: &str) -> String {
    sha256(&stock_analysis::read::lay_over(None, symbol, text.to_string()).unwrap())
}

/// A receipt scored over an earlier stage-1 row: its laid id is `<deep id>+<stage-1 id>`.
const STAGE1_ID: &str = "universe:2026-08-10";

fn score(symbol: &str, of: &DeepRow, generated: &str, written: i64) -> ScoreRow {
    scores::score_row(
        score_doc(symbol, &of.analysis_id, &of.source_sha256, generated),
        "KR",
        "analysis_scores".into(),
        written,
    )
    .unwrap()
}

fn build(lake: &Path, docs: &HashMap<String, Golden>) -> Fixture {
    let clock = |name: &str, hours: i64| ns(&docs[name].pit_cutoff) + hours * 3_600 * SECOND;
    let mut rows = HashMap::new();
    for (name, hours) in [
        ("A", 1),
        ("A2", 2),
        ("B0", 1),
        ("B", 1),
        ("C", 1),
        ("D", 1),
        ("E", 1),
        ("F", 1),
        ("G", 1),
    ] {
        rows.insert(name.to_string(), row(&docs[name], clock(name, hours)));
    }
    let report = deep::put_rows(lake, "KR", rows.values().cloned().collect(), now()).unwrap();
    assert_eq!(report.added, 9);
    // The first layout holds copies of two of them.
    docstore::append::<DeepRow>(
        lake,
        &DEEP_SPEC,
        &legacy_partition("KR"),
        vec![rows["A"].clone(), rows["D"].clone()],
        now(),
    )
    .unwrap();
    // 900001 scored on A, then on A2 (A's receipt goes to the history); B and E scored once.
    let written = [now() - 3 * SECOND, now() - 2 * SECOND, now() - SECOND];
    let on_a = scores::score_row(
        score_doc(
            "900001",
            &format!("{}+{STAGE1_ID}", rows["A"].analysis_id),
            &rows["A"].source_sha256,
            "t1",
        ),
        "KR",
        "analysis_scores".into(),
        written[0],
    )
    .unwrap();
    scores::put(lake, "KR", vec![on_a], written[0]).unwrap();
    let on_a2 = scores::score_row(
        rust_score_doc(
            "900001",
            &rows["A2"].analysis_id,
            &rows["A2"].source_sha256,
            &laid_sha("900001", &rows["A2"].document),
            "t2",
        ),
        "KR",
        "analysis_scores".into(),
        written[1],
    )
    .unwrap();
    scores::put(lake, "KR", vec![on_a2], written[1]).unwrap();
    scores::put(
        lake,
        "KR",
        vec![
            score("900002", &rows["B"], "t3", written[2]),
            score("900005", &rows["E"], "t3", written[2]),
        ],
        written[2],
    )
    .unwrap();
    Fixture {
        rows,
        score_written: written,
    }
}

fn request(lake: &Path, at_ns: i64) -> Request {
    Request {
        lake: lake.to_path_buf(),
        market: "KR".into(),
        stored_before_ns: ns(STORED_BEFORE),
        at_ns,
        now_ns: now(),
        ahead_ns: 0,
    }
}

fn generation(lake: &Path, dataset: &str, partition: &str) -> Option<u64> {
    layout::read_current(&layout::partition_dir(lake, dataset, partition).unwrap()).unwrap()
}

fn gen_dirs(lake: &Path, dataset: &str, partition: &str) -> Vec<String> {
    let dir = layout::partition_dir(lake, dataset, partition).unwrap();
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .filter_map(Result::ok)
        .map(|e| e.file_name().to_string_lossy().to_string())
        .filter(|n| n.starts_with("gen-"))
        .collect();
    names.sort();
    names
}

fn generations_of(lake: &Path) -> Vec<(String, Option<u64>)> {
    let mut out = Vec::new();
    for dataset in [
        "analysis_deep",
        "analysis_scores",
        "analysis_scores_history",
    ] {
        for bucket in 0..deep::DEEP_BUCKETS {
            let partition = deep_partition("KR", bucket);
            out.push((
                format!("{dataset}/{partition}"),
                generation(lake, dataset, &partition),
            ));
        }
    }
    out.push((
        "legacy".into(),
        generation(lake, "analysis_deep", &legacy_partition("KR")),
    ));
    out
}

fn index_of(report: &DeepReport) -> RepointIndex {
    RepointIndex::new(&report.entries)
}

#[test]
fn a_fixture_lake_is_purged_repointed_swept_and_a_second_run_finds_nothing() {
    let temp = Temp::new("lake");
    let lake = temp.lake();
    let (at, docs) = golden();
    let fixture = build(&lake, &docs);
    let req = request(&lake, at);

    // Dry run: the counts, nothing written.
    let before = generations_of(&lake);
    let plan = news_purge::purge_deep(&req, false).unwrap();
    let (buckets, legacy) = plan.before();
    assert_eq!(
        (buckets.rows, buckets.rows_with_items, buckets.items),
        (9, 6, 3 + 3 + 2 + 2 + 5 + 1)
    );
    // F holds a KR news_activity, G only the evidence ids the release-base purge left.
    assert_eq!(
        (
            buckets.rows_with_any,
            buckets.rows_with_activity,
            buckets.rows_with_members
        ),
        (8, 1, 7)
    );
    assert_eq!(
        (buckets.in_scope_rows, buckets.in_scope_items),
        (7, 3 + 3 + 2 + 5 + 1)
    );
    assert_eq!(
        (buckets.in_scope_members, buckets.in_scope_activities),
        (3 + 3 + 2 + 5 + 1 + 2, 1)
    );
    assert_eq!(
        (legacy.rows, legacy.in_scope_rows, legacy.in_scope_items),
        (2, 2, 8)
    );
    assert_eq!(plan.entries.len(), 6 + 2);
    let refused: Vec<_> = plan
        .refused()
        .into_iter()
        .map(|r| (r.instrument.clone(), r.reason.clone()))
        .collect();
    assert_eq!(
        refused,
        vec![(
            "900005".to_string(),
            refusal::ID_SERIALIZER_MISMATCH.to_string()
        )]
    );
    let (scores_plan, _) =
        news_purge::repoint_scores(&req, ScoreDataset::Current, &index_of(&plan), false).unwrap();
    let (history_plan, _) =
        news_purge::repoint_scores(&req, ScoreDataset::History, &index_of(&plan), false).unwrap();
    assert_eq!(scores_plan.iter().map(|p| p.repointed).sum::<usize>(), 1);
    assert_eq!(history_plan.iter().map(|p| p.repointed).sum::<usize>(), 2);
    assert_eq!(generations_of(&lake), before, "a dry run writes nothing");

    // Commit.
    let done = news_purge::purge_deep(&req, true).unwrap();
    assert!(done.error.is_none());
    assert_eq!(
        done.entries, plan.entries,
        "the commit purges what the plan said"
    );
    let (scores_done, e1) =
        news_purge::repoint_scores(&req, ScoreDataset::Current, &index_of(&done), true).unwrap();
    let (history_done, e2) =
        news_purge::repoint_scores(&req, ScoreDataset::History, &index_of(&done), true).unwrap();
    assert!(e1.is_none() && e2.is_none());
    assert_eq!(scores_done.iter().map(|p| p.repointed).sum::<usize>(), 1);
    assert_eq!(history_done.iter().map(|p| p.repointed).sum::<usize>(), 2);

    let expected = |name: &str| {
        (
            docs[name].expected_analysis_id.clone().unwrap(),
            docs[name].expected_text.clone().unwrap(),
        )
    };
    // The current analysis of 900001 is still the A2 revision — its purged form.
    let (a2_id, a2_text) = expected("A2");
    let current = deep::get(&lake, "KR", "900001", None).unwrap().unwrap();
    assert_eq!(
        (current.analysis_id.as_str(), current.document.as_str()),
        (a2_id.as_str(), a2_text.as_str())
    );
    assert_eq!(current.imported_at_ns, fixture.rows["A2"].imported_at_ns);
    assert_eq!(current.pit_cutoff_ns, fixture.rows["A2"].pit_cutoff_ns);
    let (a_id, a_text) = expected("A");
    assert_eq!(
        deep::get(&lake, "KR", "900001", Some(a_id.as_str()))
            .unwrap()
            .unwrap()
            .document,
        a_text
    );
    for old in ["A", "A2", "B0", "D", "F", "G"] {
        let symbol = &docs[old].symbol;
        assert!(
            deep::get(&lake, "KR", symbol, Some(docs[old].analysis_id.as_str()))
                .unwrap()
                .is_none(),
            "{old} is gone"
        );
    }
    // Inside the window, without the source, refused: as they were.
    for kept in ["B", "C", "E"] {
        let symbol = &docs[kept].symbol;
        let row = deep::get(&lake, "KR", symbol, Some(docs[kept].analysis_id.as_str()))
            .unwrap()
            .unwrap();
        assert_eq!(row, fixture.rows[kept], "{kept}");
    }
    assert_eq!(
        deep::get(&lake, "KR", "900004", None)
            .unwrap()
            .unwrap()
            .document,
        expected("D").1
    );
    // The first layout: the same purged documents, so the conversion check still holds.
    let (_, legacy_rows) =
        docstore::read::<DeepRow>(&lake, &DEEP_SPEC, &legacy_partition("KR")).unwrap();
    let mut legacy_ids: Vec<_> = legacy_rows.iter().map(|r| r.analysis_id.clone()).collect();
    legacy_ids.sort();
    let mut want = vec![a_id.clone(), expected("D").0];
    want.sort();
    assert_eq!(legacy_ids, want);
    let verify = deep::verify(&temp.data(), &lake, "KR").unwrap();
    assert!(verify.legacy_missing.is_empty() && verify.corrupt_rows.is_empty());

    // A publication pinned on the purged current source holds; one pinned on the old source is
    // refused as ANALYSIS_SOURCE_CHANGED (the in-flight case), never served.
    let new_sha = sha256(&a2_text);
    drop(
        deep::lock_current_source(
            &lake,
            "KR",
            "900001",
            &ExpectedParent {
                analysis_id: &a2_id,
                document_sha256: &new_sha,
            },
        )
        .unwrap(),
    );
    let stale = deep::lock_current_source(
        &lake,
        "KR",
        "900001",
        &ExpectedParent {
            analysis_id: &docs["A2"].analysis_id,
            document_sha256: &fixture.rows["A2"].source_sha256,
        },
    );
    assert!(
        stale
            .unwrap_err()
            .to_string()
            .contains("ANALYSIS_SOURCE_CHANGED")
    );

    // The score pins follow; nothing else in them moved, no receipt was added.
    let score_now = scores::get(&lake, "KR", "900001").unwrap().unwrap();
    assert_eq!(score_now.analysis_id.as_deref(), Some(a2_id.as_str()));
    assert_eq!(score_now.document.matches(a2_id.as_str()).count(), 4);
    assert!(
        score_now
            .document
            .contains(&format!("\"file_sha256\": \"{new_sha}\""))
    );
    assert!(!score_now.document.contains(&docs["A2"].analysis_id));
    assert!(
        !score_now
            .document
            .contains(&fixture.rows["A2"].source_sha256)
    );
    assert_eq!(score_now.written_at_ns, fixture.score_written[1]);
    // The laid pair follows too: the batch reads this score as unchanged (no recomputation).
    assert_eq!(
        score_now.document,
        rust_score_doc(
            "900001",
            &a2_id,
            &new_sha,
            &laid_sha("900001", &a2_text),
            "t2"
        )
    );
    assert!(
        !score_now
            .document
            .contains(&laid_sha("900001", &docs["A2"].stored_text))
    );
    let history = scores::history(&lake, "KR", "900001").unwrap();
    assert_eq!(history.len(), 2);
    // The receipt laid over an earlier stage-1 row: `<new deep id>+<stage-1 id>`.
    assert_eq!(
        history[0].document,
        score_doc(
            "900001",
            &format!("{a_id}+{STAGE1_ID}"),
            &sha256(&a_text),
            "t1"
        )
    );
    assert_eq!(history[1], score_now);
    assert_eq!(
        scores::get(&lake, "KR", "900002")
            .unwrap()
            .unwrap()
            .document,
        score_doc(
            "900002",
            &docs["B"].analysis_id,
            &fixture.rows["B"].source_sha256,
            "t3"
        )
    );
    assert_eq!(
        scores::get(&lake, "KR", "900005")
            .unwrap()
            .unwrap()
            .document,
        score_doc(
            "900005",
            &docs["E"].analysis_id,
            &fixture.rows["E"].source_sha256,
            "t3"
        )
    );

    // The superseded generations: kept for readers, collected once superseded for the window.
    let a_partition = deep_partition("KR", bucket_of("900001"));
    let legacy = legacy_partition("KR");
    assert_eq!(
        gen_dirs(&lake, "analysis_deep", &a_partition),
        vec!["gen-1", "gen-2"]
    );
    let early = news_purge::sweep_deep(&lake, "KR", now(), true).unwrap();
    assert!(early.iter().all(|p| p.collected.is_empty()));
    assert!(
        early
            .iter()
            .any(|p| p.partition == a_partition && p.retained_in_grace == vec![1])
    );
    let late = news_purge::sweep_deep(&lake, "KR", now() + 61 * SECOND, true).unwrap();
    assert!(
        late.iter()
            .any(|p| p.partition == a_partition && p.collected == vec![1])
    );
    assert!(
        late.iter()
            .any(|p| p.partition == legacy && p.collected == vec![1])
    );
    assert_eq!(
        gen_dirs(&lake, "analysis_deep", &a_partition),
        vec!["gen-2"]
    );
    assert_eq!(gen_dirs(&lake, "analysis_deep", &legacy), vec!["gen-2"]);
    // The first layout's directory holds the bucket partitions: they are untouched.
    assert_eq!(generation(&lake, "analysis_deep", &a_partition), Some(2));
    // No superseded generation of any analysis partition still holds a purged document.
    for partition in news_purge::deep_partitions(&lake, "KR").unwrap() {
        assert_eq!(
            gen_dirs(&lake, "analysis_deep", &partition).len(),
            1,
            "{partition}"
        );
    }

    // Again: nothing in scope but the refused row, nothing committed.
    let settled = generations_of(&lake);
    let again = news_purge::purge_deep(&request(&lake, at + SECOND), true).unwrap();
    assert!(again.entries.is_empty());
    assert_eq!(again.refused().len(), 1);
    let (s, _) =
        news_purge::repoint_scores(&req, ScoreDataset::Current, &index_of(&again), true).unwrap();
    let (h, _) =
        news_purge::repoint_scores(&req, ScoreDataset::History, &index_of(&again), true).unwrap();
    assert_eq!(s.iter().chain(&h).map(|p| p.repointed).sum::<usize>(), 0);
    assert_eq!(generations_of(&lake), settled);
}

#[test]
fn a_held_partition_lock_stops_the_commit_and_a_rerun_finishes_it() {
    let temp = Temp::new("lock");
    let lake = temp.lake();
    let (at, docs) = golden();
    build(&lake, &docs);
    let held_partition = deep_partition("KR", bucket_of("900004"));
    let held = PartitionLock::acquire(
        &layout::partition_dir(&lake, "analysis_deep", &held_partition).unwrap(),
        "another-writer",
        std::time::Duration::from_millis(10),
    )
    .unwrap();
    let req = request(&lake, at);
    let report = news_purge::purge_deep(&req, true).unwrap();
    let error = report.error.clone().unwrap();
    assert!(error.starts_with(&held_partition), "{error}");
    assert_eq!(generation(&lake, "analysis_deep", &held_partition), Some(1));
    assert!(report.entries.iter().all(|e| e.partition != held_partition));
    assert!(
        deep::get(&lake, "KR", "900004", Some(docs["D"].analysis_id.as_str()))
            .unwrap()
            .is_some()
    );
    drop(held);
    // The rerun reaches the rest; what the first run purged is out of scope now.
    let rerun = news_purge::purge_deep(&req, true).unwrap();
    assert!(rerun.error.is_none());
    assert!(rerun.entries.iter().any(|e| e.instrument == "900004"));
    assert!(rerun.entries.iter().all(|e| !report.entries.contains(e)));
    assert_eq!(
        deep::get(&lake, "KR", "900004", None)
            .unwrap()
            .unwrap()
            .analysis_id,
        docs["D"].expected_analysis_id.clone().unwrap()
    );
}

#[test]
fn a_cut_off_inside_the_window_is_refused() {
    let temp = Temp::new("window");
    let now = now();
    let req = Request {
        lake: temp.lake(),
        market: "KR".into(),
        stored_before_ns: now - 20 * 86_400 * SECOND,
        at_ns: now - now.rem_euclid(SECOND),
        now_ns: now,
        ahead_ns: 0,
    };
    let error = req.check().unwrap_err().to_string();
    assert!(error.contains("STORED_BEFORE_TOO_RECENT"), "{error}");
    assert!(news_purge::purge_deep(&req, false).is_err());
    let ok = Request {
        stored_before_ns: now - news_purge::RETENTION_NS,
        ..req.clone()
    };
    assert!(ok.check().is_ok());
    // `ahead` lets the cut reach that much into the window, and no further, and at most a day.
    let hour = 3_600 * SECOND;
    let ahead = Request {
        stored_before_ns: now - news_purge::RETENTION_NS + hour,
        ahead_ns: hour,
        ..req
    };
    assert!(ahead.check().is_ok());
    assert_eq!(ahead.latest_cut_ns(), now - news_purge::RETENTION_NS + hour);
    let past = Request {
        stored_before_ns: now - news_purge::RETENTION_NS + hour + SECOND,
        ..ahead.clone()
    };
    assert!(
        past.check()
            .unwrap_err()
            .to_string()
            .contains("STORED_BEFORE_TOO_RECENT")
    );
    let too_far = Request {
        ahead_ns: news_purge::MAX_AHEAD_NS + SECOND,
        ..ahead.clone()
    };
    assert!(
        too_far
            .check()
            .unwrap_err()
            .to_string()
            .contains("AHEAD_OUT_OF_RANGE")
    );
    let negative = Request {
        ahead_ns: -hour,
        ..ahead
    };
    assert!(negative.check().is_err());
}

fn cli_args(temp: &Temp, extra: &[&str]) -> Vec<String> {
    ["--market", "KR", "--data-root"]
        .iter()
        .map(|s| s.to_string())
        .chain([temp.data().display().to_string()])
        .chain(extra.iter().map(|s| s.to_string()))
        .collect()
}

fn read_json(path: &Path) -> Value {
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

#[test]
fn ahead_moves_the_cut_by_at_most_the_run_interval() {
    let temp = Temp::new("ahead");
    let lake = temp.lake();
    let (_, docs) = golden();
    let b = &docs["B"];
    let hour = 3_600 * SECOND;
    deep::put_rows(&lake, "KR", vec![row(b, ns(&b.pit_cutoff) + hour)], now()).unwrap();
    // The clock of a daily run that comes one hour before B turns 21 days old.
    let clock = ns(&b.pit_cutoff) + news_purge::RETENTION_NS - hour;
    let out = temp.0.join("ahead.json");
    let out_text = out.display().to_string();
    let dry = |extra: &[&str]| {
        let mut args = vec!["--mode", "dry-run", "--json", out_text.as_str()];
        args.extend_from_slice(extra);
        news_purge::cli(&cli_args(&temp, &args), clock)
    };
    // Without ahead B is inside the window: nothing in scope.
    assert_eq!(dry(&["--stored-before", "now-21d"]), 0);
    let plain = read_json(&out);
    assert_eq!(
        plain["analysis_deep"]["before"]["buckets"]["in_scope_rows"],
        0
    );
    assert_eq!(plain["ahead_s"], 0);
    // With the run interval ahead (2h), `now-21d` reads against now + 2h: B is purged by this
    // run, not left to the next one, which would come too late.
    assert_eq!(dry(&["--stored-before", "now-21d", "--ahead", "2h"]), 0);
    let ahead = read_json(&out);
    assert_eq!(
        ahead["analysis_deep"]["before"]["buckets"]["in_scope_rows"],
        1
    );
    assert_eq!(ahead["analysis_deep"]["purged_rows"], 1);
    assert_eq!(ahead["ahead"], "2h");
    assert_eq!(ahead["ahead_s"], 7_200);
    assert_eq!(
        ahead["stored_before"],
        stock_analysis::time::iso_utc(clock + 2 * hour - news_purge::RETENTION_NS)
    );
    // An explicit cut one hour into the window: refused without ahead, allowed by 1h, refused by
    // 59m; ahead is at most 24h and written in h/m/s.
    let into = stock_analysis::time::iso_utc(clock - news_purge::RETENTION_NS + hour);
    assert_eq!(dry(&["--stored-before", &into]), 2);
    assert_eq!(dry(&["--stored-before", &into, "--ahead", "1h"]), 0);
    assert_eq!(dry(&["--stored-before", &into, "--ahead", "59m"]), 2);
    assert_eq!(dry(&["--stored-before", "now-21d", "--ahead", "25h"]), 2);
    assert_eq!(dry(&["--stored-before", "now-21d", "--ahead", "1d"]), 1);
    assert_eq!(dry(&["--stored-before", "now-21d", "--ahead", "-1h"]), 1);
}

#[test]
fn a_commit_with_nothing_to_do_writes_nothing_and_exits_0() {
    let temp = Temp::new("quiet");
    let lake = temp.lake();
    let (_, docs) = golden();
    // Inside the window (B) and without the source (C): nothing in scope, nothing refused.
    let rows = vec![
        row(&docs["B"], ns(&docs["B"].pit_cutoff) + SECOND),
        row(&docs["C"], ns(&docs["C"].pit_cutoff) + SECOND),
    ];
    deep::put_rows(&lake, "KR", rows, now()).unwrap();
    let before = generations_of(&lake);
    let receipt = temp.0.join("state/k1_purge/quiet.json");
    let receipt_text = receipt.display().to_string();
    let args = cli_args(
        &temp,
        &[
            "--stored-before",
            STORED_BEFORE,
            "--mode",
            "commit",
            "--json",
            &receipt_text,
        ],
    );
    assert_eq!(news_purge::cli(&args, now()), 0);
    assert!(!receipt.exists() && !receipt.parent().unwrap().exists());
    assert_eq!(generations_of(&lake), before);
}

#[test]
fn the_command_plans_commits_with_a_receipt_and_sweeps() {
    let temp = Temp::new("cli");
    let lake = temp.lake();
    let (_, docs) = golden();
    build(&lake, &docs);
    let receipt = temp.0.join("state/k1_purge/analysis_deep_kr-test.json");
    let args = |mode: &str, json: &Path| -> Vec<String> {
        vec![
            "--market".to_string(),
            "KR".to_string(),
            "--data-root".to_string(),
            temp.data().display().to_string(),
            "--stored-before".to_string(),
            STORED_BEFORE.to_string(),
            "--mode".to_string(),
            mode.to_string(),
            "--json".to_string(),
            json.display().to_string(),
        ]
    };
    let before = generations_of(&lake);
    let plan_path = temp.0.join("plan.json");
    // 4 = done, but E (its id is not its content address) is refused and listed.
    assert_eq!(news_purge::cli(&args("dry-run", &plan_path), now()), 4);
    assert_eq!(generations_of(&lake), before);
    let plan: Value = serde_json::from_slice(&std::fs::read(&plan_path).unwrap()).unwrap();
    assert_eq!(plan["status"], "dry_run");
    assert_eq!(plan["analysis_deep"]["map"]["entries_count"], 8);
    // 900001's A2, 900004's D, 900006's F, 900007's G (900002's current analysis B is inside
    // the window).
    assert_eq!(plan["analysis_deep"]["map"]["current_analyses"], 4);
    assert_eq!(plan["analysis_deep"]["purged_activities"], 1);
    assert_eq!(plan["analysis_scores"]["repointed"], 1);
    assert_eq!(plan["analysis_scores_history"]["repointed"], 2);

    assert_eq!(news_purge::cli(&args("commit", &receipt), now()), 4);
    let done: Value = serde_json::from_slice(&std::fs::read(&receipt).unwrap()).unwrap();
    assert_eq!(done["status"], "committed");
    assert_eq!(done["schema"], news_purge::RECEIPT_SCHEMA);
    assert_eq!(done["analysis_deep"]["purged_rows"], 8);
    assert_eq!(
        done["analysis_deep"]["before"]["buckets"]["in_scope_rows"],
        7
    );
    assert_eq!(
        done["analysis_deep"]["after"]["buckets"]["rows_with_members"],
        2
    );
    assert_eq!(
        done["analysis_deep"]["after"]["buckets"]["in_scope_rows"],
        1
    );
    assert_eq!(
        done["analysis_deep"]["after"]["first_layout"]["in_scope_rows"],
        0
    );
    assert_eq!(done["analysis_scores"]["repointed"], 1);
    assert_eq!(done["analysis_scores_history"]["repointed"], 2);
    let entries = done["analysis_deep"]["map"]["entries"].as_array().unwrap();
    assert!(
        entries
            .iter()
            .all(|e| e["old_analysis_id"] != e["new_analysis_id"])
    );

    // The same command again: nothing left to purge and every pin already re-pointed — nothing
    // is written, the receipt included (4 only because E is still refused).
    let settled = generations_of(&lake);
    let first = std::fs::read(&receipt).unwrap();
    assert_eq!(news_purge::cli(&args("commit", &receipt), now()), 4);
    assert_eq!(generations_of(&lake), settled);
    assert_eq!(std::fs::read(&receipt).unwrap(), first);

    // A later analysis of 900001 stored before the cut (synthetic, built from A): a run into a
    // new receipt with the first as --prior purges it and carries the first run's pairs.
    let a = &docs["A"];
    let revised = a.stored_text.replacen(
        "company_analysis:synthetic.v1\"",
        "company_analysis:synthetic.v3\"",
        1,
    );
    assert_ne!(revised, a.stored_text);
    let a3_id = news_purge::content_analysis_id(&revised).unwrap();
    let a3 = revised.replacen(&a.analysis_id, &a3_id, 1);
    let a3_row = deep::document_row(
        a3,
        "KR",
        None,
        "producer:fixture".into(),
        None,
        ns(&a.pit_cutoff) + 3 * 3_600 * SECOND,
    )
    .unwrap();
    deep::put_rows(&lake, "KR", vec![a3_row], now()).unwrap();
    let second = temp.0.join("state/k1_purge/analysis_deep_kr-test-2.json");
    let mut with_prior = args("commit", &second);
    with_prior.extend(["--prior".to_string(), receipt.display().to_string()]);
    assert_eq!(news_purge::cli(&with_prior, now()), 4);
    let next = read_json(&second);
    assert_eq!(next["status"], "committed");
    assert_eq!(next["analysis_deep"]["map"]["entries_count"], 1);
    assert_eq!(
        next["analysis_deep"]["map"]["entries"][0]["old_analysis_id"],
        a3_id.as_str()
    );
    assert_eq!(
        next["analysis_deep"]["map"]["prior_entries"]
            .as_array()
            .unwrap()
            .len(),
        8
    );
    // A dry run or a gc report never replaces a commit receipt.
    let kept = std::fs::read(&receipt).unwrap();
    assert_eq!(news_purge::cli(&args("dry-run", &receipt), now()), 1);
    assert_eq!(news_purge::cli(&args("gc", &receipt), now()), 1);
    assert_eq!(std::fs::read(&receipt).unwrap(), kept);

    // gc right away waits for the reader window (4); past it, the old generations go (0).
    let gc_path = temp.0.join("gc.json");
    assert_eq!(news_purge::cli(&args("gc", &gc_path), now()), 4);
    assert_eq!(
        news_purge::cli(&args("gc", &gc_path), now() + 61 * SECOND),
        0
    );
    let gc: Value = serde_json::from_slice(&std::fs::read(&gc_path).unwrap()).unwrap();
    let collected: usize = gc["partitions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["collected"].as_array().unwrap().len())
        .sum();
    assert!(collected >= 2, "{gc}");
    // Usage errors.
    assert_eq!(news_purge::cli(&["--market".into(), "XX".into()], now()), 1);
    assert_eq!(news_purge::cli(&args("commit", &receipt)[..8], now()), 1);
}

#[test]
fn an_unchanged_partition_is_not_rewritten() {
    let temp = Temp::new("unchanged");
    let lake = temp.lake();
    let (_, docs) = golden();
    let row = row(&docs["C"], ns(&docs["C"].pit_cutoff) + SECOND);
    let partition = deep_partition("KR", bucket_of("900003"));
    deep::put_rows(&lake, "KR", vec![row.clone()], now()).unwrap();
    let outcome =
        docstore::rewrite::<DeepRow>(&lake, &DEEP_SPEC, &partition, now(), "x:y", |rows| {
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0].key(), row.key());
            Ok(0)
        })
        .unwrap();
    assert_eq!((outcome.generation, outcome.replaced), (Some(1), 0));
    assert_eq!(gen_dirs(&lake, "analysis_deep", &partition), vec!["gen-1"]);
}

#[test]
fn a_retired_partition_is_skipped() {
    let temp = Temp::new("retired");
    let lake = temp.lake();
    let (at, docs) = golden();
    build(&lake, &docs);
    // The first layout retired (its rows moved to the buckets): named reads and commits refuse
    // it, so the purge passes it by, buckets purged as before.
    let legacy = legacy_partition("KR");
    let successor = deep_partition("KR", bucket_of("900001"));
    stock_lake::retire::retire_partition(&stock_lake::retire::RetireRequest {
        root: &lake,
        dataset: "analysis_deep",
        partition: &legacy,
        generation: 1,
        successors: std::slice::from_ref(&successor),
        cause: stock_lake::retire::RetireCause::Moved,
        writer_id: "test",
        reason: "fixture",
        now_ns: now(),
    })
    .unwrap();
    assert!(
        !news_purge::deep_partitions(&lake, "KR")
            .unwrap()
            .contains(&legacy)
    );
    let done = news_purge::purge_deep(&request(&lake, at), true).unwrap();
    assert!(done.error.is_none());
    assert_eq!(done.entries.len(), 6);
    assert!(done.entries.iter().all(|e| e.partition != legacy));
    assert_eq!(generation(&lake, "analysis_deep", &legacy), Some(1));
    assert!(
        news_purge::sweep_deep(&lake, "KR", now() + 61 * SECOND, true)
            .unwrap()
            .iter()
            .all(|p| p.partition != legacy)
    );
}

/// The Rust KR producer's own document (`tests/fixtures/company_kr/005930.json`, LF as it
/// writes it): it meets the purge's preconditions and loses its `news_activity`, nothing else.
#[test]
fn the_rust_kr_producer_document_loses_its_news_activity() {
    let text = include_str!("fixtures/company_kr/005930.json").replace("\r\n", "\n");
    let doc: Value = serde_json::from_str(&text).unwrap();
    let id = doc["analysis_id"].as_str().unwrap().to_string();
    // The block lists the recent and the base window's headlines (the producer's count, not a
    // number pinned here — the golden is regenerated whenever the producer changes).
    let listed = doc["news_activity"]["items"].as_array().unwrap().len();
    assert!(listed > 0);
    let at = ns("2026-10-19T00:00:00Z");
    match news_purge::purge_document(&text, &id, at) {
        Verdict::Purged {
            text: out,
            analysis_id,
            items,
            parts,
        } => {
            assert_eq!((items, parts.members, parts.activity), (0, 0, Some(listed)));
            let purged: Value = serde_json::from_str(&out).unwrap();
            assert!(purged.get("news_activity").is_none());
            assert_eq!(article_ids(&purged), 0);
            assert_eq!(
                news_purge::content_analysis_id(&out),
                Some(analysis_id.clone())
            );
            assert!(out.contains(&format!(
                ":count=0:fields=news_activity.{listed}:at=2026-10-19T00:00:00Z"
            )));
            // The section that pinned the block says it went (its revision kept); everything
            // else as it was.
            let revision = doc["news_activity"]["source_revision"].clone();
            let mut rest = doc.clone();
            rest.as_object_mut().unwrap().remove("news_activity");
            let mut emptied = 0;
            for section in rest["evidence"]["sections"].as_array_mut().unwrap() {
                if section["revision"] == revision {
                    section["health"] = json!(news_purge::PURGED_HEALTH);
                    section["blank_reason"] =
                        json!(format!("{}(2026-10-19)", news_purge::PURGED_ACTIVITY));
                    emptied += 1;
                }
            }
            assert_eq!(emptied, 1);
            let mut back = purged.clone();
            back["analysis_id"] = doc["analysis_id"].clone();
            back["missing_capabilities"].as_array_mut().unwrap().pop();
            assert_eq!(back, rest);
            assert_eq!(
                news_purge::purge_document(&out, &analysis_id, at),
                Verdict::NoItems
            );
        }
        other => panic!("{other:?}"),
    }
}
