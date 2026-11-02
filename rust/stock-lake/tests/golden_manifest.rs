//! Golden: manifest validation.
//!
//! The corpus in `tests/fixtures/manifest/` was produced by the GPT audit
//! channel (`aibrain/intake/gpt auto check/samples/s8e/manifest/`) and is read
//! from disk rather than rebuilt in code, so the verdicts are judged against
//! bytes this crate did not write. The first `source_revisions` entry of each
//! fixture is its expected verdict tag; `source_revisions` itself stays an
//! uninterpreted list of strings at runtime — nothing in `src/` looks at the
//! `fixture:` prefix.
//!
//! Two of the tags (`EXPECT_REJECT_FILE_CHECKSUM`, `EXPECT_REJECT_ROW_COUNT`)
//! name rules a manifest cannot decide on its own: the manifest is well formed
//! and only disagrees with the Parquet file it points at. Those are proven by
//! planting the fixture's own bad value on a real committed generation and
//! watching the production refusal layers — the reader and the retry verifier —
//! catch it.

mod common;

use std::fs;
use std::path::{Path, PathBuf};

use common::{
    DATASET, PARTITION, SCHEMA_VERSION, TempRoot, bar, bars_batch, partition_dir, request,
};
use stock_lake::commit::commit_partition;
use stock_lake::error::LakeError;
use stock_lake::manifest::{FileEntry, GenerationManifest, ManifestDraft};
use stock_lake::reader::{QuarantineReason, Verify, read_partition};
use stock_lake::{layout, schema};

const NO_REVISIONS: [String; 0] = [];

fn fixture_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("manifest")
}

fn fixture_bytes(name: &str) -> Vec<u8> {
    fs::read(fixture_dir().join(name)).expect("fixture file")
}

/// `source_revisions[0]` of a fixture, without the `fixture:` prefix.
fn verdict_tag(bytes: &[u8]) -> String {
    let value: serde_json::Value = serde_json::from_slice(bytes).expect("fixture is json");
    value["source_revisions"][0]
        .as_str()
        .expect("verdict tag")
        .strip_prefix("fixture:")
        .expect("verdict tag is prefixed with 'fixture:'")
        .to_string()
}

fn fixture_hint(bytes: &[u8], key: &str) -> String {
    let value: serde_json::Value = serde_json::from_slice(bytes).expect("fixture is json");
    value["source_revisions"]
        .as_array()
        .expect("source_revisions")
        .iter()
        .filter_map(|entry| entry.as_str())
        .find_map(|entry| entry.strip_prefix(&format!("fixture:{key}=")))
        .unwrap_or_else(|| panic!("fixture carries a {key} hint"))
        .to_string()
}

/// Every fixture is judged, and the judgement matches its tag.
#[test]
fn gpt_fixture_corpus_is_judged_as_tagged() {
    let mut seen = Vec::new();
    let mut entries: Vec<_> = fs::read_dir(fixture_dir())
        .expect("fixture dir")
        .map(|entry| entry.expect("fixture entry").path())
        .collect();
    entries.sort();

    for path in entries {
        let name = path
            .file_name()
            .expect("file name")
            .to_string_lossy()
            .into_owned();
        let bytes = fs::read(&path).expect("fixture file");
        let tag = verdict_tag(&bytes);
        let parsed = GenerationManifest::try_from(bytes.as_slice());

        match tag.as_str() {
            "EXPECT_ACCEPT" => {
                let manifest = parsed.unwrap_or_else(|err| panic!("{name} must parse: {err}"));
                assert_eq!(
                    manifest.source_revisions()[0],
                    format!("fixture:{tag}"),
                    "source_revisions survives as plain strings"
                );
                manifest
                    .check_schema_known()
                    .unwrap_or_else(|err| panic!("{name} schema must be known: {err}"));
                manifest
                    .check_supersedes(Some(manifest.generation() - 1))
                    .unwrap_or_else(|err| panic!("{name} must supersede: {err}"));
            }
            "EXPECT_REJECT_DUPLICATE_PATH" => {
                let err = parsed.expect_err("duplicate path must be refused");
                assert!(
                    matches!(&err, LakeError::ManifestJson { reason, .. } if reason.contains("duplicate file path")),
                    "{name}: {err}"
                );
            }
            "EXPECT_REJECT_UNKNOWN_SCHEMA" => {
                // Structurally fine; refused by the reader compatibility matrix.
                let manifest = parsed.unwrap_or_else(|err| panic!("{name} must parse: {err}"));
                let err = manifest
                    .check_schema_known()
                    .expect_err("unknown schema version must be refused");
                assert!(
                    matches!(&err, LakeError::UnknownSchemaVersion { schema_version, .. } if schema_version == "bars.v999"),
                    "{name}: {err}"
                );
            }
            "EXPECT_REJECT_GENERATION_REGRESSION" => {
                let manifest = parsed.unwrap_or_else(|err| panic!("{name} must parse: {err}"));
                let current: u64 = fixture_hint(&bytes, "current_committed_generation")
                    .parse()
                    .expect("generation hint is numeric");
                let err = manifest
                    .check_supersedes(Some(current))
                    .expect_err("a generation behind CURRENT must be refused");
                assert!(
                    matches!(
                        err,
                        LakeError::GenerationRegression {
                            generation: 41,
                            current: Some(42)
                        }
                    ),
                    "{name}: {err}"
                );
            }
            "EXPECT_REJECT_FILE_CHECKSUM" | "EXPECT_REJECT_ROW_COUNT" => {
                // Well formed on its own; the disagreement is with the file, and
                // the dedicated tests below plant these very values on a real
                // Parquet to show the production layers refusing them.
                parsed.unwrap_or_else(|err| panic!("{name} must parse: {err}"));
            }
            other => panic!("{name}: unhandled verdict tag {other}"),
        }
        seen.push(name);
    }

    assert_eq!(
        seen.len(),
        7,
        "the GPT corpus is 7 fixtures, found {seen:?}"
    );
}

/// Re-seals the committed manifest of `generation` with one file entry replaced.
fn replant(root: &Path, generation: u64, sha256: &str, rows: u64) -> GenerationManifest {
    let original = stock_lake::reader::read_manifest_at(root, DATASET, PARTITION, generation)
        .expect("committed manifest");
    let entry = &original.files()[0];
    let tampered = GenerationManifest::seal(ManifestDraft {
        dataset: original.dataset().to_string(),
        partition: original.partition().to_string(),
        generation: original.generation(),
        schema_version: original.schema_version().to_string(),
        files: vec![FileEntry::new(entry.path(), sha256, rows, entry.bytes()).expect("entry")],
        committed_at_ns: original.committed_at_ns(),
        source_revisions: original.source_revisions().to_vec(),
        writer_id: original.writer_id().to_string(),
    })
    .expect("re-seal");
    tampered
        .validate()
        .expect("the tampered manifest is internally valid — that is the point");
    fs::write(
        layout::manifest_path(&partition_dir(root), generation),
        tampered.to_json_bytes().expect("bytes"),
    )
    .expect("rewrite manifest");
    tampered
}

/// `EXPECT_REJECT_FILE_CHECKSUM`, using the fixture's own digest, against a real
/// Parquet file.
#[test]
fn fixture_file_checksum_is_refused_by_the_production_layers() {
    let fixture = fixture_bytes("invalid_checksum_mismatch.json");
    let wrong_sha = GenerationManifest::try_from(fixture.as_slice())
        .expect("fixture parses")
        .files()[0]
        .sha256()
        .to_string();

    let root = TempRoot::new("manifest-checksum");
    let batches = [bars_batch(&[bar("KRX:005930", 1, 70_000, 0)])];
    let committed = commit_partition(&request(
        root.path(),
        &batches,
        0,
        "ingest-kr",
        &NO_REVISIONS,
    ))
    .expect("commit");
    let real_rows = committed.files()[0].rows();
    replant(root.path(), 1, &wrong_sha, real_rows);

    // Reader: the digest on disk is not the one recorded.
    let outcome = read_partition(root.path(), DATASET, PARTITION, Verify::Sha256).expect("read");
    assert!(outcome.batches.is_empty());
    assert_eq!(outcome.quarantined.len(), 1);
    assert!(
        matches!(
            &outcome.quarantined[0].reason,
            QuarantineReason::ChecksumMismatch { expected, .. } if *expected == wrong_sha
        ),
        "{:?}",
        outcome.quarantined[0]
    );

    // Retry verifier: the same disagreement blocks "that commit already landed".
    // The recorded digest is not the one this commit produces, so the retry is
    // refused and its bytes are kept rather than silently accepted.
    let err = commit_partition(&request(
        root.path(),
        &batches,
        0,
        "ingest-kr",
        &NO_REVISIONS,
    ))
    .expect_err("a manifest that disagrees with the file cannot answer a retry");
    let LakeError::RetryContentMismatch {
        generation,
        reason,
        quarantined,
    } = &err
    else {
        panic!("expected RetryContentMismatch, got {err}");
    };
    assert_eq!(*generation, 1);
    assert!(reason.contains(&wrong_sha), "{reason}");
    assert!(quarantined.is_some());
}

/// `EXPECT_REJECT_ROW_COUNT`, using the fixture's own off-by-one, against a real
/// Parquet file.
#[test]
fn fixture_row_count_is_refused_by_the_reader() {
    let fixture = fixture_bytes("invalid_rows_mismatch.json");
    let claimed = GenerationManifest::try_from(fixture.as_slice())
        .expect("fixture parses")
        .files()[0]
        .rows();
    let actual: u64 = fixture_hint(&fixture, "actual_rows")
        .parse()
        .expect("numeric");
    assert_eq!(actual - claimed, 1, "the fixture is an off-by-one");

    let root = TempRoot::new("manifest-rows");
    let batches = [bars_batch(&[
        bar("KRX:005930", 1, 70_000, 0),
        bar("KRX:000660", 1, 180_000, 0),
    ])];
    let committed = commit_partition(&request(
        root.path(),
        &batches,
        0,
        "ingest-kr",
        &NO_REVISIONS,
    ))
    .expect("commit");
    assert_eq!(committed.total_rows(), 2);
    let sha = committed.files()[0].sha256().to_string();
    replant(root.path(), 1, &sha, committed.total_rows() - 1);

    let outcome = read_partition(root.path(), DATASET, PARTITION, Verify::Sha256).expect("read");
    assert!(outcome.batches.is_empty());
    assert_eq!(
        outcome.quarantined[0].reason,
        QuarantineReason::RowCountMismatch {
            expected: 1,
            actual: 2
        }
    );
}

/// An edited manifest body no longer matches its own digest.
#[test]
fn tampered_body_fails_the_self_digest() {
    let text = String::from_utf8(fixture_bytes("valid_bars_d1_gen42.json")).expect("utf8");
    let tampered = text.replace("\"rows\":8500", "\"rows\":8499");
    assert_ne!(tampered, text, "the replacement must actually happen");

    let err = GenerationManifest::try_from(tampered.as_bytes())
        .expect_err("an edited body must not validate");
    assert!(
        matches!(&err, LakeError::ManifestJson { reason, .. } if reason.contains("checksum mismatch")),
        "{err}"
    );
}

/// An unknown field is a different contract, not a field to ignore.
#[test]
fn unknown_field_is_refused() {
    let text = String::from_utf8(fixture_bytes("valid_bars_d1_gen42.json")).expect("utf8");
    let with_extra = text.replace(
        "{\"source_revisions\"",
        "{\"compression\":\"zstd\",\"source_revisions\"",
    );
    assert_ne!(with_extra, text);

    let err = GenerationManifest::try_from(with_extra.as_bytes()).expect_err("unknown field");
    assert!(
        matches!(&err, LakeError::ManifestJson { reason, .. } if reason.contains("compression")),
        "{err}"
    );
}

/// Deserialization goes through `validate()`, so a structurally impossible
/// manifest cannot be constructed from JSON either.
#[test]
fn deserialization_cannot_skip_validation() {
    let draft = ManifestDraft {
        dataset: "bars".to_string(),
        partition: PARTITION.to_string(),
        generation: 1,
        schema_version: SCHEMA_VERSION.to_string(),
        files: vec![FileEntry::new("part-0000.parquet", "a".repeat(64), 5, 9).expect("entry")],
        committed_at_ns: 1,
        source_revisions: vec![],
        writer_id: "ingest-kr".to_string(),
    };
    let sealed = GenerationManifest::seal(draft).expect("seal");
    let json = String::from_utf8(sealed.to_json_bytes().expect("bytes")).expect("utf8");

    // generation 0 in the JSON: the digest no longer matches either, but the
    // structural rule is what must fire first.
    let zeroed = json.replace("\"generation\": 1", "\"generation\": 0");
    assert_ne!(zeroed, json);
    let err = GenerationManifest::try_from(zeroed.as_bytes()).expect_err("generation 0");
    assert!(
        matches!(&err, LakeError::ManifestJson { reason, .. } if reason.contains("generation must be >= 1")),
        "{err}"
    );

    // And a file entry with zero rows.
    let emptied = json.replace("\"rows\": 5", "\"rows\": 0");
    let err = GenerationManifest::try_from(emptied.as_bytes()).expect_err("zero rows");
    assert!(
        matches!(&err, LakeError::ManifestJson { reason, .. } if reason.contains("0 rows")),
        "{err}"
    );
}

/// Generation 0 means "never committed"; it cannot also be a committed
/// generation.
#[test]
fn generation_zero_is_refused() {
    let draft = ManifestDraft {
        dataset: "bars".to_string(),
        partition: PARTITION.to_string(),
        generation: 0,
        schema_version: SCHEMA_VERSION.to_string(),
        files: vec![FileEntry::new("part-0000.parquet", "0".repeat(64), 1, 1).expect("entry")],
        committed_at_ns: 1,
        source_revisions: vec![],
        writer_id: "ingest-kr".to_string(),
    };
    let err = GenerationManifest::seal(draft).expect_err("generation 0");
    assert!(
        matches!(&err, LakeError::InvalidManifest { reason } if reason.contains("generation must be >= 1")),
        "{err}"
    );
}

/// A committed file with zero rows, zero bytes, a malformed digest or a path
/// with a separator is refused at construction.
#[test]
fn file_entry_contract() {
    let digest = "a".repeat(64);
    let ok = FileEntry::new("part-0000.parquet", digest.clone(), 1, 1).expect("valid entry");
    assert_eq!(ok.path(), "part-0000.parquet");
    assert_eq!(ok.sha256(), digest);
    assert_eq!(ok.rows(), 1);
    assert_eq!(ok.bytes(), 1);

    for (path, sha, rows, bytes, what) in [
        ("part-0000.parquet", digest.clone(), 0, 1, "zero rows"),
        ("part-0000.parquet", digest.clone(), 1, 0, "zero bytes"),
        ("part-0000.parquet", "A".repeat(64), 1, 1, "uppercase hex"),
        ("part-0000.parquet", "a".repeat(63), 1, 1, "short digest"),
        ("../escape.parquet", digest.clone(), 1, 1, "path traversal"),
        ("gen-1/part.parquet", digest.clone(), 1, 1, "path separator"),
    ] {
        assert!(
            FileEntry::new(path, sha, rows, bytes).is_err(),
            "{what} must be refused"
        );
    }
}

/// A manifest with no files would make "committed" and "empty" the same state.
#[test]
fn empty_file_list_is_refused() {
    let draft = ManifestDraft {
        dataset: "bars".to_string(),
        partition: PARTITION.to_string(),
        generation: 1,
        schema_version: SCHEMA_VERSION.to_string(),
        files: vec![],
        committed_at_ns: 1,
        source_revisions: vec![],
        writer_id: "ingest-kr".to_string(),
    };
    let err = GenerationManifest::seal(draft).expect_err("empty file list");
    assert!(
        matches!(&err, LakeError::InvalidManifest { reason } if reason.contains("at least one file")),
        "{err}"
    );
}

/// Seal -> bytes -> parse is lossless, and the digest is stable across the trip.
#[test]
fn seal_round_trips_through_json() {
    let draft = ManifestDraft {
        dataset: "bars".to_string(),
        partition: PARTITION.to_string(),
        generation: 9,
        schema_version: SCHEMA_VERSION.to_string(),
        files: vec![
            FileEntry::new("part-0000.parquet", "b".repeat(64), 10, 20).expect("entry"),
            FileEntry::new("part-0001.parquet", "c".repeat(64), 30, 40).expect("entry"),
        ],
        committed_at_ns: 1_790_000_000_000_000_000,
        source_revisions: vec!["krx:rev-1".to_string()],
        writer_id: "ingest-kr".to_string(),
    };
    let sealed = GenerationManifest::seal(draft).expect("seal");
    let bytes = sealed.to_json_bytes().expect("bytes");
    let parsed = GenerationManifest::try_from(bytes.as_slice()).expect("parse");
    assert_eq!(parsed, sealed);
    assert_eq!(parsed.total_rows(), 40);
    assert_eq!(parsed.total_bytes(), 60);
}

/// The digest scheme is the one the GPT corpus was generated against: sha256 of
/// the compact JSON of the eight body fields in declaration order. If this ever
/// changes, every manifest already on disk stops validating, so it is pinned.
#[test]
fn digest_scheme_matches_the_external_corpus() {
    let manifest =
        GenerationManifest::try_from(fixture_bytes("valid_bars_d1_gen42.json").as_slice())
            .expect("fixture parses");
    assert_eq!(
        manifest.manifest_sha256(),
        "675296df89dc51919cb111c32af87e3e3a744bea8e5819a77ca428eefd81c872"
    );
}

/// A `schema_version` is not a label: it resolves to the Arrow schema the data
/// is compared against.
#[test]
fn schema_versions_resolve_to_arrow_schemas() {
    use stock_domain::arrow_schema::{
        Timeframe, bars_schema, bars_schema_v2, candidates_schema, decisions_schema,
        features_schema, symbol_master_schema,
    };

    for (dataset, version, expected) in [
        ("bars", schema::BARS_V1, bars_schema(Timeframe::D1)),
        ("bars", schema::BARS_V2, bars_schema_v2(Timeframe::D1)),
        ("features", schema::FEATURES_V1, features_schema()),
        ("candidates", schema::CANDIDATES_V1, candidates_schema()),
        ("decisions", schema::DECISIONS_V1, decisions_schema()),
        (
            "symbol_master",
            schema::SYMBOL_MASTER_V1,
            symbol_master_schema(),
        ),
    ] {
        let resolved = schema::expected_schema(dataset, version).expect("known contract");
        schema::compare_fields(&expected, &resolved, dataset).expect("same fields");
    }

    for (dataset, added) in [
        ("fundamental_periods", 4),
        ("analysis_universe", 4),
        ("instrument_reference", 3),
    ] {
        let versions = schema::KNOWN
            .iter()
            .find(|(name, _)| *name == dataset)
            .expect("catalog")
            .1;
        let mut expected_versions = vec![format!("{dataset}.v1"), format!("{dataset}.v2")];
        if dataset == "analysis_universe" {
            expected_versions.push(format!("{dataset}.v3"));
            expected_versions.push(format!("{dataset}.v4"));
        }
        if dataset == "instrument_reference" {
            expected_versions.push(format!("{dataset}.v3"));
        }
        assert_eq!(versions, expected_versions);
        let v1 = schema::expected_schema(dataset, versions[0]).expect("legacy");
        let v2 = schema::expected_schema(dataset, versions[1]).expect("current");
        assert_eq!(&v2.fields()[..v1.fields().len()], v1.fields().as_ref());
        assert_eq!(v2.fields().len(), v1.fields().len() + added);
        assert!(
            v2.fields()[v1.fields().len()..]
                .iter()
                .all(|f| f.is_nullable())
        );
        if dataset == "analysis_universe" {
            let v3 = schema::expected_schema(dataset, versions[2]).expect("account-period schema");
            assert_eq!(&v3.fields()[..v2.fields().len()], v2.fields().as_ref());
            assert_eq!(v3.fields().len(), v2.fields().len() + 5);
            assert!(
                v3.fields()[v2.fields().len()..]
                    .iter()
                    .all(|f| f.is_nullable())
            );
            // v4 (RPT-FYE 7d1d32dce): + fiscal_month Int32, nullable.
            let v4 = schema::expected_schema(dataset, versions[3]).expect("fiscal-month schema");
            assert_eq!(&v4.fields()[..v3.fields().len()], v3.fields().as_ref());
            assert_eq!(v4.fields().len(), v3.fields().len() + 1);
            assert!(v4.fields()[v3.fields().len()].is_nullable());
        }
        if dataset == "instrument_reference" {
            // v3 (RPT-FYE 7d1d32dce): + fiscal_month Int32, nullable.
            let v3 = schema::expected_schema(dataset, versions[2]).expect("fiscal-month schema");
            assert_eq!(&v3.fields()[..v2.fields().len()], v2.fields().as_ref());
            assert_eq!(v3.fields().len(), v2.fields().len() + 1);
            assert!(v3.fields()[v2.fields().len()].is_nullable());
        }
    }

    // The bar identity column of IMP-50-DATA.md §8 is part of the contract.
    let bars = schema::expected_schema("bars", schema::BARS_V1).expect("bars.v1");
    let revision = bars.field_with_name("revision").expect("revision column");
    assert_eq!(revision.data_type(), &arrow::datatypes::DataType::UInt32);
    assert!(!revision.is_nullable());

    // `bars.v2` is the same contract plus the row's own ingest clock, and both
    // versions stay resolvable: a partition is never rewritten into the other.
    let v1 = schema::expected_schema("bars", schema::BARS_V1).expect("bars.v1");
    let v2 = schema::expected_schema("bars", schema::BARS_V2).expect("bars.v2");
    assert_eq!(
        v2.fields().len(),
        v1.fields().len() + 1,
        "bars.v2 is additive"
    );
    let ingested = v2
        .field_with_name("ingested_at_ns")
        .expect("the row ingest clock");
    assert_eq!(ingested.data_type(), &arrow::datatypes::DataType::Int64);
    assert!(
        !ingested.is_nullable(),
        "a writer that does not know when it received a row writes bars.v1"
    );
    assert!(v1.field_with_name("ingested_at_ns").is_err());

    for (dataset, version) in [
        ("bars", "bars.v3"),
        ("bars", "features.v1"),
        ("bars", "quotes.v1"),
        // quotes.v3 resolves since SB-64 (the ten-level ladder); the next one is unknown.
        ("quotes", "quotes.v4"),
        ("quotes", "bars.v2"),
    ] {
        assert!(
            matches!(
                schema::expected_schema(dataset, version),
                Err(LakeError::UnknownSchemaVersion { .. })
            ),
            "{dataset}/{version} must be refused"
        );
    }
}

/// S8 E-5b: the symbol-master ledger is a registered dataset, so a writer
/// cannot invent the version string and a reader cannot be handed a generation
/// whose columns this build does not know.
#[test]
fn the_symbol_master_dataset_is_registered() {
    assert_eq!(schema::SYMBOL_MASTER_V1, "symbol_master.v1");
    assert_eq!(
        schema::known_versions("bars"),
        Some(["bars.v1", "bars.v2"].as_slice()),
        "both bar versions are readable"
    );
    assert_eq!(
        schema::known_versions("symbol_master"),
        Some(["symbol_master.v1"].as_slice())
    );
    // Every dataset in the registry resolves, and nothing outside it does.
    // Adding a dataset is a deliberate edit in both places (S8 E-5c added the
    // three canonical source datasets).
    let datasets: Vec<&str> = schema::KNOWN.iter().map(|(name, _)| *name).collect();
    assert_eq!(
        datasets,
        vec![
            "bars",
            // Extended-session minutes (pre-/after-market), `bars` columns, never under `bars`.
            "bars_ext",
            // `stock_stream::tape`: the REST minute tape, `bars` columns.
            "bars_rest",
            // Its extended-session minutes, apart from `bars_ext` (the backfill's) and `bars_rest`.
            "bars_rest_ext",
            // Its NXT minutes (KR pre-/after-market, division `NX`), apart from every KRX bar.
            "bars_nxt",
            // What it received, per instrument: "nobody traded" apart from "not received yet".
            "bars_rest_coverage",
            "features",
            "candidates",
            "decisions",
            "symbol_master",
            "fundamentals",
            "events",
            "corporate_actions",
            // DAT-24: company relationship edges (canonical source dataset).
            "relations",
            // One filing's segment/product breakdown of a metric (canonical source dataset).
            "segments",
            // A session's official traded value beside its bar, keyed by ticker.
            "daily_values",
            "investor_flows",
            // Fact-checked verdicts on close-ratio breaks (owner 2026-10-10).
            "break_verdicts",
            // STR-32 §1-1 E2: regular-session volume at price per ticker and session.
            "volume_profiles",
            // The desk chart's CVD pane: session volume delta per ticker and method (owner 2026-10-18).
            "session_deltas",
            // DESK-1018 §5.6: the KOSPI200 option chain, daily (KRX) and intraday board (KIS) rows.
            "options_chain",
            // SB-54: SEC submissions read receipts (canonical source dataset).
            "sec_fetch_receipts",
            // N-PORT filings' parts per issuer ticker and per filing (lead 6e 2026-10-15).
            "nport_contributions",
            // Complete reads of a KST day's DART filing list (catalyst_today, lead 6e 2026-10-14).
            "dart_list_receipts",
            // The KR kernels' regular-session day (owner 2026-10-12).
            "regular_session_values",
            "quotes",
            // `stock_stream::flow`: per-second trade flow beside the quotes (SB-64).
            "trade_flow",
            // `stock_stream::large_prints`: the socket's large prints (DESK-1018 §5.2).
            "trade_prints_large",
            // `stock_stream::vi`: the polled KRX VI state (STRATEGY.md §5-1 X-3).
            "vi_state",
            // `stock_stream::open_auction`: the polled KRX opening-call expected price (FIX-1025 D4).
            "open_auction",
            // `stock_stream::ranks`: the polled KRX ranking lists (STR-32 §3 PB-MOM).
            "rank_snap",
            // `stock_stream::sector_index`: the polled KIS industry indexes (SB-64).
            "sector_index_snap",
            // `stock_stream::investor_intraday`: the polled KR intraday investor flow (DESK-1018 §5.1).
            "investor_intraday",
            // `stock_stream::credit_balance`: the daily per-stock margin balances (SB-64).
            "credit_balance",
            // `stock_stream::coverage`: what the collector's socket covered (SB-47).
            "stream_coverage",
            // `rust/stock-analysis` (plan/UI.md §19 stage 1): raw-ticker analysis datasets.
            "instrument_reference",
            "fundamental_periods",
            "analysis_universe",
            "analysis_evaluations",
            "analysis_deep",
            "filing_documents",
            "filing_digests",
            "provider_cache",
            "chart_series",
            "chart_latest",
            "analysis_scores",
            "analysis_scores_history",
            "analysis_artifacts",
            "knowledge_events",
            // MEA-16: display/research-only edge events and summaries.
            "edge_events",
            "edge_stats",
            // STR-29 / IMP-50 §19 B: the scan-setup base-rate ledger (research, weight 0).
            "setup_events",
            // CLEAN-5: the core screen head and its ranked rows (per-date JSON until 2026-10-04).
            "core_screen",
            "core_screen_rows",
            // MEA-5 / STR-25: the Rust-runner tag edge (legacy per-date JSON reports retired).
            "tag_edge_obs",
            "tag_edge_stats",
            // HIDDEN_GEM inputs: one immutable partition per producer run (per-run JSON until 2026-10-04).
            "acc_inputs",
            // plan/impl/COMPANY-REPORT.md: the instrument page's company reports.
            "company_report",
            // TRADING-PIPELINE §16 B: the missed-movers producer.
            "mover_capture",
            // DESK-1101 §4-9: the AI final selection measured.
            "ai_selection_outcome",
            // Owner 2026-11-03: every card the runner graded, A to D, with its breakdown.
            "card_day",
            // RPT-N1: the full financial statements.
            "statements",
            // RPT-N1: the SEC XBRL facts the US statements are made from.
            "sec_facts",
            // RPT-N3: the analysts' consensus.
            "consensus",
            // RPT-N5: who holds and trades the shares.
            "ownership",
            // RPT-N4: the KR bonds' dilution ledger.
            "dilution",
            // RPT-N6: what the company's own filings say could go wrong.
            "risk_factors",
            // N-PORT positioning by atlas sector and report quarter.
            "nport_sector_flow",
            // Every KR ETF's composition (KIS PDF).
            "kr_etf_holdings",
            // SEC Form 13F data sets: the holdings reports and their share positions.
            "sec_13f_filings",
            "sec_13f_holdings",
            // SEC fails-to-deliver daily balances.
            "sec_ftd_balances",
            // The US company news (Finnhub /company-news items and reads).
            "company_news",
            // The US official-sector records (ClinicalTrials.gov, openFDA, USAspending).
            "us_official_records",
            // The KR filings list (OpenDART list.json filings and reads).
            "dart_filings",
            // The US filings list (SEC submissions) and the filer reads (industry code, coverage).
            "sec_filings",
            "sec_filers",
            // The US filings' own files the company analysis reads (primary, index, EX-99).
            "sec_documents",
            // The structured Schedule 13D/G filings as their XML states them.
            "sec_schedule13"
        ]
    );
    schema::check_schema_version("symbol_master", schema::SYMBOL_MASTER_V1)
        .expect("the registered version resolves");
    // `bars_ext` holds exactly the `bars` contracts.
    assert_eq!(
        schema::known_versions("bars_ext"),
        Some(["bars.v1", "bars.v2"].as_slice())
    );
    for version in [schema::BARS_V1, schema::BARS_V2] {
        assert_eq!(
            schema::expected_schema("bars_ext", version).expect("bars_ext"),
            schema::expected_schema("bars", version).expect("bars")
        );
    }
    // `bars_rest_ext` is born with the receipt clock, like `bars_rest`.
    assert_eq!(
        schema::known_versions("bars_rest_ext"),
        Some(["bars.v2"].as_slice())
    );
    assert_eq!(
        schema::expected_schema("bars_rest_ext", schema::BARS_V2).expect("bars_rest_ext"),
        schema::expected_schema("bars", schema::BARS_V2).expect("bars")
    );
    // `bars_nxt` = the `bars_rest_ext` contract for the NXT minutes (the reader reuses it).
    assert_eq!(
        schema::known_versions("bars_nxt"),
        Some(["bars.v2"].as_slice())
    );
    assert_eq!(
        schema::expected_schema("bars_nxt", schema::BARS_V2).expect("bars_nxt"),
        schema::expected_schema("bars_rest_ext", schema::BARS_V2).expect("bars_rest_ext")
    );
    // The HOT stream's end-of-second book: its commit key is non-nullable and
    // a side the venue did not quote is NULL, never a zero level.
    assert_eq!(
        schema::known_versions("quotes"),
        Some(["quotes.v1", "quotes.v2", "quotes.v3"].as_slice())
    );
    // vi_state.v2 = vi_state.v1 + the answer's three nullable daily-limit
    // prices (D-5-BAND-VI).
    assert_eq!(
        schema::known_versions("vi_state"),
        Some(["vi_state.v1", "vi_state.v2"].as_slice())
    );
    let vi_v2 = schema::expected_schema("vi_state", schema::VI_STATE_V2).expect("vi_state.v2");
    let vi_v1 = schema::expected_schema("vi_state", schema::VI_STATE_V1).expect("vi_state.v1");
    assert_eq!(vi_v2.fields().len(), vi_v1.fields().len() + 3);
    for (index, field) in vi_v1.fields().iter().enumerate() {
        assert_eq!(
            vi_v2.field(index),
            field.as_ref(),
            "v1 columns first, unchanged"
        );
    }
    for name in ["stck_sdpr", "stck_mxpr", "stck_llam"] {
        let field = vi_v2.field_with_name(name).expect("limit column");
        assert!(field.is_nullable());
        assert_eq!(field.data_type(), &arrow::datatypes::DataType::Utf8);
    }
    // open_auction.v1: the expected price is a nullable whole-won Int64 beside its state code (a
    // zero or absent estimate is never a price), the answer's strings kept verbatim.
    assert_eq!(
        schema::known_versions("open_auction"),
        Some(["open_auction.v1"].as_slice())
    );
    let open =
        schema::expected_schema("open_auction", schema::OPEN_AUCTION_V1).expect("open_auction.v1");
    let price = open
        .field_with_name("expected_price")
        .expect("expected_price");
    assert!(price.is_nullable());
    assert_eq!(price.data_type(), &arrow::datatypes::DataType::Int64);
    let state = open.field_with_name("state").expect("state");
    assert!(!state.is_nullable());
    for name in [
        "antc_cnpr",
        "antc_vol",
        "antc_mkop_cls_code",
        "aspr_acpt_hour",
    ] {
        let field = open.field_with_name(name).expect("verbatim column");
        assert!(field.is_nullable());
        assert_eq!(field.data_type(), &arrow::datatypes::DataType::Utf8);
    }
    // quotes.v2 = quotes.v1 + the two nullable top-five depth sums.
    let v2 = schema::expected_schema("quotes", schema::QUOTES_V2).expect("quotes.v2");
    let v1 = schema::expected_schema("quotes", schema::QUOTES_V1).expect("quotes.v1");
    assert_eq!(v2.fields().len(), v1.fields().len() + 2);
    for depth in ["bid_depth", "ask_depth"] {
        let field = v2.field_with_name(depth).expect("depth column");
        assert!(field.is_nullable());
        assert_eq!(field.data_type(), &arrow::datatypes::DataType::Int64);
    }
    // quotes.v3 = quotes.v2 + the four nullable List<Int64> ladder columns (SB-64).
    let v3 = schema::expected_schema("quotes", schema::QUOTES_V3).expect("quotes.v3");
    assert_eq!(v3.fields().len(), v2.fields().len() + 4);
    for (index, field) in v2.fields().iter().enumerate() {
        assert_eq!(
            v3.field(index),
            field.as_ref(),
            "v2 columns first, unchanged"
        );
    }
    for name in [
        "bid_ladder_price",
        "bid_ladder_size",
        "ask_ladder_price",
        "ask_ladder_size",
    ] {
        let field = v3.field_with_name(name).expect("ladder column");
        assert!(field.is_nullable());
        assert!(matches!(
            field.data_type(),
            arrow::datatypes::DataType::List(_)
        ));
    }
    let quotes = schema::expected_schema("quotes", schema::QUOTES_V1).expect("quotes.v1");
    for key in ["instrument_id", "ts_ns", "revision"] {
        assert!(
            !quotes
                .field_with_name(key)
                .expect("key column")
                .is_nullable()
        );
    }
    for side in [
        "bid_price",
        "bid_size",
        "ask_price",
        "ask_size",
        "price_scale",
    ] {
        assert!(
            quotes
                .field_with_name(side)
                .expect("side column")
                .is_nullable()
        );
    }
    for (dataset, version) in [
        ("symbol_master", "symbol_master.v2"),
        ("symbol_master", "bars.v1"),
        ("symbols", "symbol_master.v1"),
    ] {
        assert!(
            matches!(
                schema::expected_schema(dataset, version),
                Err(LakeError::UnknownSchemaVersion { .. })
            ),
            "{dataset}/{version} must be refused"
        );
    }
    // The event id is the commit key, and it is non-nullable: a null key column
    // is what `commit_partition` refuses as `NullKey`.
    let resolved =
        schema::expected_schema("symbol_master", schema::SYMBOL_MASTER_V1).expect("known contract");
    let event_id = resolved.field_with_name("event_id").expect("key column");
    assert_eq!(event_id.data_type(), &arrow::datatypes::DataType::Utf8);
    assert!(!event_id.is_nullable());
}
