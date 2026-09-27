//! `filing_documents.v1` · `filing_digests.v1` · `provider_cache.v1` — the stores the deep producer
//! writes, and the conversion of the old `dart_analysis_cache` files.

use std::path::{Path, PathBuf};

use serde_json::json;
use stock_analysis::{filings, provider_cache};

const SECOND: i64 = 1_000_000_000;

struct Temp(PathBuf);

impl Temp {
    fn new(tag: &str) -> Temp {
        let dir = std::env::temp_dir().join(format!(
            "stock-analysis-filings-{tag}-{}-{}",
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

    fn cache(&self) -> PathBuf {
        let dir = self.data().join(filings::LEGACY_CACHE_DIR);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn write(path: &Path, text: &str) {
    std::fs::write(path, text).unwrap();
}

#[test]
fn receipts_partition_by_month_and_bucket() {
    assert_eq!(
        filings::receipt_date("20260515001095").unwrap().0,
        "2026-05"
    );
    assert!(filings::receipt_date("2026051500109").is_err());
    assert!(filings::receipt_date("20261315001095").is_err());
    assert!(filings::receipt_date("../../x").is_err());
    let partition = filings::document_partition("KR", "20260515001095").unwrap();
    assert!(partition.starts_with("market=KR/bucket="), "{partition}");
    assert_eq!(partition.len(), "market=KR/bucket=0000".len());
    assert_eq!(
        filings::digest_partition("KR", "20260515001095").unwrap(),
        "market=KR/month=2026-05"
    );
    assert!(filings::document_partition("JP", "20260515001095").is_err());
}

#[test]
fn documents_are_appended_and_the_newest_matching_revision_is_read() {
    let t = Temp::new("docs");
    let lake = t.lake();
    let receipt = "20260515001095".to_string();
    let first = filings::document_row(
        "KR",
        &receipt,
        "parser.v1",
        Some("aa".into()),
        "<p>v1</p>".into(),
        "test",
        SECOND,
    )
    .unwrap();
    let report = filings::put_documents(&lake, vec![first.clone()], SECOND).unwrap();
    assert_eq!((report.added, report.unchanged), (1, 0));
    let again = filings::put_documents(&lake, vec![first], 2 * SECOND).unwrap();
    assert_eq!((again.added, again.unchanged), (0, 1));
    let second = filings::document_row(
        "KR",
        &receipt,
        "parser.v2",
        Some("aa".into()),
        "<p>v2</p>".into(),
        "test",
        3 * SECOND,
    )
    .unwrap();
    filings::put_documents(&lake, vec![second], 3 * SECOND).unwrap();

    let wanted = vec![receipt.clone(), "20260516000001".to_string()];
    let newest = filings::get_documents(&lake, "KR", &wanted, None).unwrap();
    assert_eq!(newest[&receipt].document, "<p>v2</p>");
    assert_eq!(newest.len(), 1, "an absent receipt is absent");
    let pinned = filings::get_documents(&lake, "KR", &wanted, Some("parser.v1")).unwrap();
    assert_eq!(pinned[&receipt].document, "<p>v1</p>");
    assert_eq!(pinned[&receipt].source_path, "producer:test");
}

#[test]
fn digests_keep_every_record_and_read_the_latest_written() {
    let t = Temp::new("digests");
    let lake = t.lake();
    let record = |model: &str| {
        json!({
            "schema_version": "filing_llm_digest.v1", "receipt_no": "20260515001095",
            "source_doc_fingerprint": "1332c1e21817ea9f", "model": model,
            "prompt_revision": "filing_digest.v1", "created_at_utc": "2026-09-05T05:39:39+00:00",
            "status": "PRODUCED", "digest": {"summary": "요약", "keywords": ["a"]},
            "reject_reason": null,
        })
        .to_string()
    };
    let a = filings::digest_row("KR", record("m1"), "producer:test".into(), None, SECOND).unwrap();
    let b =
        filings::digest_row("KR", record("m2"), "producer:test".into(), None, 2 * SECOND).unwrap();
    assert_eq!(a.model.as_deref(), Some("m1"));
    assert_eq!(
        a.digest.as_deref(),
        Some(r#"{"keywords":["a"],"summary":"요약"}"#)
    );
    filings::put_digests(&lake, vec![a, b], 2 * SECOND).unwrap();
    let got = filings::get_digests(&lake, "KR", &["20260515001095".to_string()]).unwrap();
    assert_eq!(got["20260515001095"].model.as_deref(), Some("m2"));
    assert!(filings::digest_row("KR", "{}".into(), "x".into(), None, 1).is_err());
}

#[test]
fn old_document_and_digest_files_convert_and_verify() {
    let t = Temp::new("convert");
    let cache = t.cache();
    let html = "<?xml version=\"1.0\"?>\r\n<DOCUMENT>본문 \"인용\"</DOCUMENT>";
    let doc = json!({
        "receipt_no": "20260515001095", "parser_revision": "dart_document_metrics.v2",
        "source_sha256": "1b4a", "html": html,
    });
    write(
        &cache.join("doc_html_20260515001095.json"),
        &serde_json::to_string_pretty(&doc).unwrap(),
    );
    // Another field the old cache carried is kept (as `extra`).
    let odd = json!({
        "receipt_no": "20250313000639", "parser_revision": "p", "html": "x", "note": 1,
    });
    write(
        &cache.join("doc_html_20250313000639.json"),
        &odd.to_string(),
    );
    // Refused: the name says one receipt, the record another; not a receipt.
    write(
        &cache.join("doc_html_20260101000001.json"),
        &json!({"receipt_no": "20260101000002", "parser_revision": "p", "html": "x"}).to_string(),
    );
    write(&cache.join("doc_html_notareceipt.json"), "{}");
    let digest = "{\r\n  \"schema_version\": \"filing_llm_digest.v1\",\r\n  \"receipt_no\": \"20260515001095\",\r\n  \"model\": \"gemma\"\r\n}\r\n";
    write(&cache.join("llm_digest_20260515001095.json"), digest);
    // Not a filing file: left to the provider cache.
    write(&cache.join("financial_00126380_2024.json"), "{\"a\": 1}");

    let (data, lake) = (t.data(), t.lake());
    let before = filings::verify(&data, &lake, "KR").unwrap();
    assert_eq!(before.refused.len(), 5, "{:?}", before.refused);

    let report = filings::convert(&data, &lake, "KR").unwrap();
    assert_eq!(
        (
            report.document_files,
            report.digest_files,
            report.added,
            report.refused.len()
        ),
        (3, 1, 3, 2),
        "{:?}",
        report.refused
    );
    let again = filings::convert(&data, &lake, "KR").unwrap();
    assert_eq!((again.added, again.unchanged), (0, 3));

    let after = filings::verify(&data, &lake, "KR").unwrap();
    let not_in: Vec<&str> = after.refused.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(
        not_in,
        ["doc_html_notareceipt.json", "doc_html_20260101000001.json"]
    );

    let docs = filings::get_documents(
        &lake,
        "KR",
        &["20260515001095".into(), "20250313000639".into()],
        None,
    )
    .unwrap();
    let row = &docs["20260515001095"];
    assert_eq!(row.document, html, "document text byte for byte");
    assert_eq!(row.source_sha256.as_deref(), Some("1b4a"));
    assert_eq!(row.extra, None);
    assert!(row.source_file_sha256.is_some() && row.source_mtime_ns.is_some());
    assert_eq!(
        docs["20250313000639"].extra.as_deref(),
        Some(r#"{"note":1}"#)
    );
    let digests = filings::get_digests(&lake, "KR", &["20260515001095".into()]).unwrap();
    assert_eq!(digests["20260515001095"].record, digest, "record verbatim");
}

#[test]
fn the_provider_cache_replaces_a_key_and_converts_the_rest_of_the_old_cache() {
    let t = Temp::new("cache");
    let lake = t.lake();
    assert_eq!(
        provider_cache::kind_of("financial_00126380_2024_11011_CFS"),
        "financial"
    );
    assert_eq!(provider_cache::kind_of("corp_codes"), "corp_codes");
    assert_eq!(
        provider_cache::kind_of("business_report_x"),
        "business_report"
    );
    assert!(provider_cache::cache_partition("dart", "../x").is_err());

    let key = "governance_00126380_hyslrSttus_2024".to_string();
    let first = provider_cache::entry("dart", &key, "{\"v\":1}".into(), "test", SECOND).unwrap();
    let report = provider_cache::put(&lake, vec![first.clone()], SECOND).unwrap();
    assert_eq!((report.added, report.replaced), (1, 0));
    assert_eq!(
        provider_cache::put(&lake, vec![first], SECOND)
            .unwrap()
            .unchanged,
        1
    );
    let second =
        provider_cache::entry("dart", &key, "{\"v\":2}".into(), "test", 2 * SECOND).unwrap();
    assert_eq!(
        provider_cache::put(&lake, vec![second], 2 * SECOND)
            .unwrap()
            .replaced,
        1
    );
    let got =
        provider_cache::get(&lake, "dart", &[key.clone(), "governance_absent".into()]).unwrap();
    assert_eq!(got[&key].record, "{\"v\":2}");
    assert_eq!(got.len(), 1);

    let cache = t.cache();
    write(
        &cache.join("financial_00126380_2024.json"),
        "{\r\n  \"a\": 1\r\n}\r\n",
    );
    write(&cache.join("corp_codes.json"), "{\"date\": \"20260927\"}");
    write(&cache.join("doc_html_20260515001095.json"), "{}"); // the filings converter's
    write(&cache.join("disclosures_broken.json"), "{not json");
    let data = t.data();
    let report = provider_cache::convert(&data, &lake).unwrap();
    assert_eq!(
        (report.files, report.added, report.refused.len()),
        (3, 2, 1),
        "{:?}",
        report.refused
    );
    assert_eq!(report.kinds["financial"].0, 1);
    let verify = provider_cache::verify(&data, &lake).unwrap();
    assert_eq!(
        verify.refused.len(),
        1,
        "only the broken file: {:?}",
        verify.refused
    );
    let got = provider_cache::get(&lake, "dart", &["financial_00126380_2024".into()]).unwrap();
    assert_eq!(
        got["financial_00126380_2024"].record,
        "{\r\n  \"a\": 1\r\n}\r\n"
    );
}
