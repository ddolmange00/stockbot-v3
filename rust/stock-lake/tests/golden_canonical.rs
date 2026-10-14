//! Golden: the three canonical **source** datasets bound to the lake
//! (S8 E-5c) — `fundamentals.v1`, `events.v1`, `corporate_actions.v1`.
//!
//! Two bindings are proven here, and they are different claims:
//!
//! * a `schema_version` resolves to the Arrow schema the batch is compared
//!   against, so a commit round-trips byte for byte through Parquet;
//! * a dataset's **row rules** run before anything is encoded, so a row that
//!   violates `stock_domain::canonical` never becomes a generation. The refusal
//!   names the batch, the row and the column.

mod common;

use std::sync::Arc;

use arrow::array::{RecordBatch, StringArray};
use common::{STALE_LOCK_NS, TempRoot};
use sha2::{Digest, Sha256};
use stock_domain::canonical::{
    CorporateActionRow, EventRow, FundamentalsRow, corporate_actions_batch, date32_from_iso,
    events_batch, fundamentals_batch,
};
use stock_lake::commit::{CommitRequest, collapse_rows, commit_partition};
use stock_lake::error::LakeError;
use stock_lake::reader::{Verify, read_partition};
use stock_lake::{layout, schema};

const NO_REVISIONS: [String; 0] = [];
const WRITER: &str = "ingest-canonical";

/// 2026-03-31 09:30 UTC, well after the fixture's fiscal end.
const INGESTED_NS: i64 = 1_774_949_400_000_000_000;

fn day(iso: &str) -> i32 {
    date32_from_iso(iso).expect("iso date")
}

fn commit(
    root: &std::path::Path,
    dataset: &str,
    partition: &str,
    schema_version: &str,
    key_columns: &[&str],
    batch: &RecordBatch,
) -> Result<u64, LakeError> {
    let batches = [batch.clone()];
    let request = CommitRequest {
        root,
        dataset,
        partition,
        batches: &batches,
        schema_version,
        key_columns,
        expected_prev: 0,
        writer_id: WRITER,
        source_revisions: &NO_REVISIONS,
        heartbeat_rows: None,
    };
    commit_partition(&request).map(|manifest| manifest.generation())
}

fn committed_generation(root: &std::path::Path, dataset: &str, partition: &str) -> Option<u64> {
    let dir = layout::partition_dir(root, dataset, partition).expect("partition path");
    layout::read_current(&dir).expect("CURRENT")
}

/// Asserts a refused commit and that the partition stayed empty.
#[track_caller]
fn refused(result: Result<u64, LakeError>, field_fragment: &str) {
    match result {
        Err(LakeError::InvalidArgument { field, reason }) => assert!(
            field.contains(field_fragment),
            "expected a refusal naming {field_fragment}, got {field}: {reason}"
        ),
        other => panic!("expected InvalidArgument for {field_fragment}, got {other:?}"),
    }
}

// ── fundamentals ───────────────────────────────────────────────────────────

fn fundamentals_rows() -> RecordBatch {
    let row = FundamentalsRow {
        fact_id: "fact:fictional-dart-2025-fy-revenue:r0",
        instrument_id: "KR-000000123",
        fiscal_start: Some(day("2025-01-01")),
        fiscal_end: day("2025-12-31"),
        fiscal_kind: "FY",
        metric_id: "FS.REVENUE",
        source_metric_id: "ifrs-full_Revenue",
        value_raw: Some(123_456_789_000),
        value_scale: Some(0),
        unit: "KRW",
        currency: Some("KRW"),
        source_id: "DART_XBRL:fictional-v1",
        source_revision: "sha256:1111",
        occurred_at_ns: None,
        available_at_ns: None,
        available_date: Some(day("2026-03-31")),
        availability_policy: "NEXT_SESSION",
        ingested_at_ns: INGESTED_NS,
        quality: "HEALTHY",
        revision: 0,
        supersedes: None,
        source_filing_id: "20999999999999",
        source_form: Some("ANNUAL_REPORT"),
        source_fy: Some(2025),
        source_fp: Some("FY"),
    };
    let restated = FundamentalsRow {
        fact_id: "fact:fictional-dart-2025-fy-revenue:r1",
        value_raw: Some(123_400_000_000),
        source_revision: "sha256:2222",
        revision: 1,
        supersedes: Some("fact:fictional-dart-2025-fy-revenue:r0"),
        ..row.clone()
    };
    fundamentals_batch(&[row, restated]).expect("valid fundamentals rows")
}

#[test]
fn fundamentals_commit_and_read_round_trip() {
    let root = TempRoot::new("canonical-fundamentals");
    let partition = "market=KR/period=2025";
    let batch = fundamentals_rows();

    let generation = commit(
        root.path(),
        "fundamentals",
        partition,
        schema::FUNDAMENTALS_V1,
        &["fact_id"],
        &batch,
    )
    .expect("commit");
    assert_eq!(generation, 1);

    let outcome =
        read_partition(root.path(), "fundamentals", partition, Verify::Sha256).expect("read");
    assert_eq!(outcome.generation, 1);
    assert!(outcome.quarantined.is_empty());
    assert_eq!(outcome.batches.len(), 1);
    // Both revisions survive: a restatement appends, so the reader sees the
    // lineage and picks the latest as an explicit query policy.
    assert_eq!(outcome.batches[0], batch);
}

#[test]
fn fundamentals_rows_are_validated_before_anything_is_encoded() {
    let root = TempRoot::new("canonical-fundamentals-reject");
    let partition = "market=KR/period=2025";
    let valid = fundamentals_rows();

    // A batch assembled outside `fundamentals_batch` (a Python producer, a
    // migration) reaches the lake unchecked, so the lake checks it: the
    // availability policy is rewritten to claim an instant the row does not
    // have.
    let mut columns = valid.columns().to_vec();
    let policy_index = valid
        .schema()
        .index_of("availability_policy")
        .expect("column");
    columns[policy_index] = Arc::new(StringArray::from(vec!["EXACT", "EXACT"]));
    let tampered = RecordBatch::try_new(valid.schema(), columns).expect("batch");

    refused(
        commit(
            root.path(),
            "fundamentals",
            partition,
            schema::FUNDAMENTALS_V1,
            &["fact_id"],
            &tampered,
        ),
        "rows[0].availability_policy",
    );
    assert_eq!(
        committed_generation(root.path(), "fundamentals", partition),
        None,
        "a refused commit leaves no generation"
    );
}

// ── events ─────────────────────────────────────────────────────────────────

fn events_rows() -> RecordBatch {
    let payload = r#"{"form":"8-K","item":"2.02","summary":"fictional earnings release"}"#;
    let digest = Sha256::digest(payload.as_bytes()).to_vec();
    let second_payload = r#"{"form":"8-K","item":"5.02","summary":"fictional officer change"}"#;
    let second_digest = Sha256::digest(second_payload.as_bytes()).to_vec();

    let filing = EventRow {
        event_id: "event:fictional-sec-0000123456-26-000001:r0",
        instrument_id: Some("US-000000456"),
        source_id: "sec_edgar",
        source_event_id: "0000123456-26-000001",
        event_kind: "MATERIAL_EVENT",
        source_event_kind: Some("8-K:2.02"),
        occurred_at_ns: Some(1_784_743_200_000_000_000),
        available_at_ns: Some(1_784_744_100_000_000_000),
        available_date: Some(day("2026-07-22")),
        availability_policy: "EXACT",
        ingested_at_ns: 1_784_744_115_000_000_000,
        revision: 0,
        supersedes: None,
        payload_json: payload,
        payload_sha256: &digest,
        quality: "HEALTHY",
    };
    let second = EventRow {
        event_id: "event:fictional-sec-0000123456-26-000002:r0",
        source_event_id: "0000123456-26-000002",
        source_event_kind: Some("8-K:5.02"),
        payload_json: second_payload,
        payload_sha256: &second_digest,
        ..filing.clone()
    };
    events_batch(&[filing, second]).expect("valid event rows")
}

/// A notice that affects no single security: `instrument_id` NULL, and therefore
/// `market=GLOBAL` — the one partition a KR or US scan does not have to open.
fn marketwide_rows() -> RecordBatch {
    let payload = r#"{"notice":"fictional market holiday"}"#;
    let digest = Sha256::digest(payload.as_bytes()).to_vec();
    let notice = EventRow {
        event_id: "event:fictional-market-notice:r0",
        instrument_id: None,
        source_id: "exchange_notice",
        source_event_id: "fictional-notice-1",
        event_kind: "MARKET_NOTICE",
        source_event_kind: None,
        occurred_at_ns: Some(1_784_743_200_000_000_000),
        available_at_ns: Some(1_784_744_100_000_000_000),
        available_date: Some(day("2026-07-22")),
        availability_policy: "EXACT",
        ingested_at_ns: 1_784_744_115_000_000_000,
        revision: 0,
        supersedes: None,
        payload_json: payload,
        payload_sha256: &digest,
        quality: "HEALTHY",
    };
    events_batch(&[notice]).expect("valid marketwide row")
}

#[test]
fn events_commit_and_read_round_trip() {
    let root = TempRoot::new("canonical-events");
    let partition = "market=US/source=sec_edgar/period=2026";
    let batch = events_rows();

    let generation = commit(
        root.path(),
        "events",
        partition,
        schema::EVENTS_V1,
        &["event_id"],
        &batch,
    )
    .expect("commit");
    assert_eq!(generation, 1);

    let outcome = read_partition(root.path(), "events", partition, Verify::Sha256).expect("read");
    assert_eq!(outcome.generation, 1);
    assert_eq!(outcome.batches[0], batch);
}

#[test]
fn event_payload_must_match_its_digest_at_the_lake_boundary() {
    let root = TempRoot::new("canonical-events-reject");
    let partition = "market=US/source=sec_edgar/period=2026";
    let valid = events_rows();

    let mut columns = valid.columns().to_vec();
    let payload_index = valid.schema().index_of("payload_json").expect("column");
    columns[payload_index] = Arc::new(StringArray::from(vec![
        r#"{"form":"8-K","item":"2.02","summary":"edited after hashing"}"#,
        r#"{"notice":"fictional market holiday"}"#,
    ]));
    let tampered = RecordBatch::try_new(valid.schema(), columns).expect("batch");

    refused(
        commit(
            root.path(),
            "events",
            partition,
            schema::EVENTS_V1,
            &["event_id"],
            &tampered,
        ),
        "rows[0].payload_sha256",
    );
    assert_eq!(committed_generation(root.path(), "events", partition), None);
}

// ── corporate actions ──────────────────────────────────────────────────────

fn corporate_action_rows() -> RecordBatch {
    let raw = CorporateActionRow {
        action_row_id: "ca-row:fictional-split:r0:raw",
        action_id: "ca:fictional-split-2026",
        record_kind: "RAW_EVENT",
        instrument_id: "US-000000789",
        action_kind: "SPLIT",
        ex_date: Some(day("2026-08-17")),
        record_date: Some(day("2026-08-14")),
        pay_date: None,
        ratio_num: Some(2),
        ratio_den: Some(1),
        cash_amount_raw: None,
        cash_amount_scale: None,
        currency: None,
        announced_at_ns: Some(1_785_868_200_000_000_000),
        effective_at_ns: Some(1_786_955_400_000_000_000),
        available_at_ns: Some(1_785_868_200_000_000_000),
        available_date: Some(day("2026-08-04")),
        availability_policy: "EXACT",
        ingested_at_ns: 1_785_868_210_000_000_000,
        factor_price_num: None,
        factor_price_den: None,
        factor_qty_num: None,
        factor_qty_den: None,
        factor_policy_version: None,
        derived_from_action_id: None,
        source_id: "US_CA_SOURCE:fictional-v1",
        source_revision: "sha256:2222",
        revision: 0,
        supersedes: None,
        quality: "HEALTHY",
    };
    let factor = CorporateActionRow {
        action_row_id: "ca-row:fictional-split:r0:factor",
        record_kind: "ADJUSTMENT_FACTOR",
        factor_price_num: Some(1),
        factor_price_den: Some(2),
        factor_qty_num: Some(2),
        factor_qty_den: Some(1),
        factor_policy_version: Some("split-rational-v1"),
        derived_from_action_id: Some("ca:fictional-split-2026"),
        source_id: "CANONICAL_CA_DERIVER:fictional-v1",
        source_revision: "input:ca-row:fictional-split:r0:raw",
        ingested_at_ns: 1_785_868_220_000_000_000,
        ..raw.clone()
    };
    corporate_actions_batch(&[raw, factor]).expect("valid corporate-action rows")
}

#[test]
fn corporate_actions_commit_and_read_round_trip() {
    let root = TempRoot::new("canonical-ca");
    let partition = "market=US/period=2026";
    let batch = corporate_action_rows();

    let generation = commit(
        root.path(),
        "corporate_actions",
        partition,
        schema::CORPORATE_ACTIONS_V1,
        &["action_row_id"],
        &batch,
    )
    .expect("commit");
    assert_eq!(generation, 1);

    let outcome =
        read_partition(root.path(), "corporate_actions", partition, Verify::Sha256).expect("read");
    assert_eq!(outcome.generation, 1);
    // Both layers land in one partition, so a factor is never one directory
    // away from the terms it was derived from.
    assert_eq!(outcome.batches[0], batch);
    assert_eq!(outcome.batches[0].num_rows(), 2);
}

#[test]
fn a_factor_without_its_parent_never_becomes_a_generation() {
    let root = TempRoot::new("canonical-ca-reject");
    let partition = "market=US/period=2026";
    let valid = corporate_action_rows();

    let mut columns = valid.columns().to_vec();
    let parent_index = valid
        .schema()
        .index_of("derived_from_action_id")
        .expect("column");
    columns[parent_index] = Arc::new(StringArray::from(vec![None::<&str>, None]));
    let tampered = RecordBatch::try_new(valid.schema(), columns).expect("batch");

    refused(
        commit(
            root.path(),
            "corporate_actions",
            partition,
            schema::CORPORATE_ACTIONS_V1,
            &["action_row_id"],
            &tampered,
        ),
        "rows[1].derived_from_action_id",
    );
    assert_eq!(
        committed_generation(root.path(), "corporate_actions", partition),
        None
    );

    // Recovery has nothing to undo: the refusal happened before any bytes were
    // written.
    let report = stock_lake::recover(root.path(), "corporate_actions", partition, STALE_LOCK_NS)
        .expect("recover");
    assert!(report.is_clean(), "{report:?}");
}

// ── registry ───────────────────────────────────────────────────────────────

#[test]
fn the_three_datasets_resolve_to_their_arrow_contracts() {
    for (dataset, version, columns) in [
        ("fundamentals", schema::FUNDAMENTALS_V1, 25),
        ("events", schema::EVENTS_V1, 16),
        ("corporate_actions", schema::CORPORATE_ACTIONS_V1, 30),
        ("relations", schema::RELATIONS_V1, 22),
        ("segments", schema::SEGMENTS_V1, 29),
    ] {
        let resolved = schema::expected_schema(dataset, version).expect("registered dataset");
        assert_eq!(resolved.fields().len(), columns, "{dataset}");
        assert_eq!(schema::known_versions(dataset), Some([version].as_slice()));
        // An unknown version is refused, not guessed at.
        assert!(schema::expected_schema(dataset, "v2").is_err(), "{dataset}");
    }
}

/// Datasets without declared row rules are unaffected: `validate_rows` is a
/// per-dataset binding, not a global pass that would have to know every schema.
/// `features` declares rules (`stock_domain::feature_rows`, `golden_features.rs`),
/// so the same bars batch addressed to it is refused rather than waved through.
#[test]
fn datasets_without_row_rules_are_untouched() {
    let bars = common::bars_batch(&[common::bar("KRX:005930", 1, 70_000, 0)]);
    let partition = "market=KR/tf=D1/date=2026-09-20";
    schema::validate_rows("bars", partition, std::slice::from_ref(&bars))
        .expect("bars has no canonical row rules");
    assert!(
        schema::validate_rows("features", partition, &[bars]).is_err(),
        "a batch without the features columns is refused"
    );
}

// ── codex(astra) 검수 반영 ──────────────────────────────────────────────────

/// A marketwide notice commits to `market=GLOBAL`, and only there.
#[test]
fn marketwide_events_round_trip_in_their_own_partition() {
    let root = TempRoot::new("canonical-events-global");
    let partition = "market=GLOBAL/source=exchange_notice/period=2026";
    let batch = marketwide_rows();

    let generation = commit(
        root.path(),
        "events",
        partition,
        schema::EVENTS_V1,
        &["event_id"],
        &batch,
    )
    .expect("commit");
    assert_eq!(generation, 1);
    let outcome = read_partition(root.path(), "events", partition, Verify::Sha256).expect("read");
    assert_eq!(outcome.batches[0], batch);

    // The same rows addressed to a market partition are refused: `market=US`
    // claims every row inside it is a US instrument.
    refused(
        commit(
            root.path(),
            "events",
            "market=US/source=exchange_notice/period=2026",
            schema::EVENTS_V1,
            &["event_id"],
            &batch,
        ),
        "events.rows[0].available_date",
    );
}

/// A partition path is a claim about the rows inside it. Nothing downstream
/// re-derives the market or the year, so a mis-addressed commit would hide the
/// rows in a directory that market's reader never opens.
#[test]
fn rows_must_belong_to_the_partition_they_are_addressed_to() {
    let root = TempRoot::new("canonical-partition");
    let cases: [(&str, &str, &str, &RecordBatch, &str); 3] = [
        (
            "fundamentals",
            schema::FUNDAMENTALS_V1,
            "fact_id",
            &fundamentals_rows(),
            "market=US/period=2025",
        ),
        (
            "events",
            schema::EVENTS_V1,
            "event_id",
            &events_rows(),
            "market=US/source=sec_edgar/period=2025",
        ),
        (
            "corporate_actions",
            schema::CORPORATE_ACTIONS_V1,
            "action_row_id",
            &corporate_action_rows(),
            "market=KR/period=2026",
        ),
    ];
    for (dataset, version, key, batch, wrong) in cases {
        refused(
            commit(root.path(), dataset, wrong, version, &[key], batch),
            &format!("{dataset}.rows[0]"),
        );
        assert_eq!(
            committed_generation(root.path(), dataset, wrong),
            None,
            "{dataset}"
        );
    }
}

/// IN-0053 dedup is a property of the **commit**, not of one batch: a writer
/// that puts the two conflicting rows in different batches must not slip past.
#[test]
fn the_event_dedup_key_spans_every_batch_of_one_commit() {
    let root = TempRoot::new("canonical-events-cross-batch");
    let partition = "market=US/source=sec_edgar/period=2026";

    let payload = r#"{"form":"8-K","item":"2.02","summary":"fictional earnings release"}"#;
    let digest = Sha256::digest(payload.as_bytes()).to_vec();
    let other = r#"{"form":"8-K","item":"2.02","summary":"different"}"#;
    let other_digest = Sha256::digest(other.as_bytes()).to_vec();

    let first = EventRow {
        event_id: "event:fictional-sec-0000123456-26-000001:r0",
        instrument_id: Some("US-000000456"),
        source_id: "sec_edgar",
        source_event_id: "0000123456-26-000001",
        event_kind: "MATERIAL_EVENT",
        source_event_kind: Some("8-K:2.02"),
        occurred_at_ns: Some(1_784_743_200_000_000_000),
        available_at_ns: Some(1_784_744_100_000_000_000),
        available_date: Some(day("2026-07-22")),
        availability_policy: "EXACT",
        ingested_at_ns: 1_784_744_115_000_000_000,
        revision: 0,
        supersedes: None,
        payload_json: payload,
        payload_sha256: &digest,
        quality: "HEALTHY",
    };
    let conflicting = EventRow {
        event_id: "event:fictional-sec-0000123456-26-000001:r0:dup",
        payload_json: other,
        payload_sha256: &other_digest,
        ..first.clone()
    };

    let batches = [
        events_batch(&[first]).expect("valid"),
        events_batch(&[conflicting]).expect("valid on its own"),
    ];
    let request = CommitRequest {
        root: root.path(),
        dataset: "events",
        partition,
        batches: &batches,
        schema_version: schema::EVENTS_V1,
        key_columns: &["event_id"],
        expected_prev: 0,
        writer_id: WRITER,
        source_revisions: &NO_REVISIONS,
        heartbeat_rows: None,
    };
    // Row positions are counted across the request, so the second batch's first
    // row is `rows[1]`.
    refused(
        commit_partition(&request).map(|manifest| manifest.generation()),
        "events.rows[1].payload_sha256",
    );
    assert_eq!(committed_generation(root.path(), "events", partition), None);
}

/// One event delivered twice — a reconnect or a replay that generated another
/// `event_id` and stamped a later ingest instant — is one event (IN-0053): the
/// commit keeps the first receipt, and `collapse_rows` reports which copy it
/// folded into which. Whatever order the copies arrive in, the same one is
/// kept; the same identity with another payload is still a refused conflict.
#[test]
fn one_event_delivered_twice_is_one_event_and_the_fold_is_reported() {
    let root = TempRoot::new("canonical-events-redelivery");
    let partition = "market=US/source=sec_edgar/period=2026";
    let payload = r#"{"form":"8-K","item":"2.02","summary":"fictional earnings release"}"#;
    let digest = Sha256::digest(payload.as_bytes()).to_vec();
    let first = EventRow {
        event_id: "event:a",
        instrument_id: Some("US-000000456"),
        source_id: "sec_edgar",
        source_event_id: "0000123456-26-000001",
        event_kind: "MATERIAL_EVENT",
        source_event_kind: Some("8-K:2.02"),
        occurred_at_ns: Some(1_784_743_200_000_000_000),
        available_at_ns: Some(1_784_744_100_000_000_000),
        available_date: Some(day("2026-07-22")),
        availability_policy: "EXACT",
        ingested_at_ns: 1_784_744_115_000_000_000,
        revision: 0,
        supersedes: None,
        payload_json: payload,
        payload_sha256: &digest,
        quality: "HEALTHY",
    };
    let again = EventRow {
        event_id: "event:b",
        ingested_at_ns: first.ingested_at_ns + 1_000_000_000,
        ..first.clone()
    };

    for rows in [
        [first.clone(), again.clone()],
        [again.clone(), first.clone()],
    ] {
        let batches = [events_batch(&rows).expect("each row is valid")];
        let (folded, report) = collapse_rows("events", &batches).expect("folded");
        assert_eq!(folded.iter().map(RecordBatch::num_rows).sum::<usize>(), 1);
        assert_eq!(report.identical_rows, 0);
        assert_eq!(report.folded(), 1);
        assert_eq!(report.duplicate_events.len(), 1);
        assert_eq!(report.duplicate_events[0].kept_event_id, "event:a");
        assert_eq!(report.duplicate_events[0].dropped_event_id, "event:b");
    }

    let batches = [events_batch(&[again.clone(), first.clone()]).expect("valid")];
    let request = CommitRequest {
        root: root.path(),
        dataset: "events",
        partition,
        batches: &batches,
        schema_version: schema::EVENTS_V1,
        key_columns: &["event_id"],
        expected_prev: 0,
        writer_id: WRITER,
        source_revisions: &NO_REVISIONS,
        heartbeat_rows: None,
    };
    let manifest = commit_partition(&request).expect("one event");
    assert_eq!(
        manifest.total_rows(),
        1,
        "the redelivery is not a second event"
    );
    let outcome = read_partition(root.path(), "events", partition, Verify::Sha256).expect("read");
    let ids = outcome.batches[0]
        .column_by_name("event_id")
        .and_then(|column| column.as_any().downcast_ref::<StringArray>())
        .expect("event_id");
    assert_eq!(ids.value(0), "event:a", "the first receipt stands");

    // An exact repeat is counted as such.
    let batches = [events_batch(&[first.clone(), first.clone()]).expect("valid")];
    let (_, report) = collapse_rows("events", &batches).expect("folded");
    assert_eq!(
        (report.identical_rows, report.duplicate_events.len()),
        (1, 0)
    );

    // Same identity and revision, another payload: a conflict, not a copy.
    let other = r#"{"form":"8-K","item":"2.02","summary":"different"}"#;
    let other_digest = Sha256::digest(other.as_bytes()).to_vec();
    let conflicting = EventRow {
        event_id: "event:c",
        payload_json: other,
        payload_sha256: &other_digest,
        ..first.clone()
    };
    let batches = [
        events_batch(&[first]).expect("valid"),
        events_batch(&[conflicting]).expect("valid on its own"),
    ];
    let request = CommitRequest {
        root: root.path(),
        batches: &batches,
        expected_prev: 1,
        ..request
    };
    refused(
        commit_partition(&request).map(|manifest| manifest.generation()),
        "events.rows[1].payload_sha256",
    );
}

/// A correction of a row outside its commit must correct a committed row
/// (GPT B-0026): a revision 1 whose revision 0 no committed generation holds
/// is an orphan and never becomes a generation; one whose revision 0 is
/// committed is proven against it; a revision that skips a step, or names a
/// committed row of another fact, is refused.
#[test]
fn a_correction_must_correct_a_committed_row() {
    let root = TempRoot::new("canonical-supersedes-history");
    let partition = "market=KR/period=2025";
    let rows = fundamentals_rows();
    let original = rows.slice(0, 1);
    let restated = rows.slice(1, 1);
    let at = |batch: &RecordBatch, expected_prev: u64| {
        let batches = [batch.clone()];
        commit_partition(&CommitRequest {
            root: root.path(),
            dataset: "fundamentals",
            partition,
            batches: &batches,
            schema_version: schema::FUNDAMENTALS_V1,
            key_columns: &["fact_id"],
            expected_prev,
            writer_id: WRITER,
            source_revisions: &NO_REVISIONS,
            heartbeat_rows: None,
        })
        .map(|manifest| manifest.generation())
    };

    // Nothing committed: revision 1 corrects nothing.
    refused(at(&restated, 0), "fundamentals.rows[0].supersedes");
    assert_eq!(
        committed_generation(root.path(), "fundamentals", partition),
        None
    );

    // Revision 0 committed first, then its correction on its own.
    assert_eq!(at(&original, 0).expect("revision 0"), 1);
    assert_eq!(at(&restated, 1).expect("proven against generation 1"), 2);

    // Generation 2 holds revision 1 only: a revision 3 that supersedes it
    // skips a step.
    let mut columns = restated.columns().to_vec();
    let schema = restated.schema();
    columns[schema.index_of("fact_id").expect("column")] = Arc::new(StringArray::from(vec![
        "fact:fictional-dart-2025-fy-revenue:r3",
    ]));
    columns[schema.index_of("supersedes").expect("column")] = Arc::new(StringArray::from(vec![
        "fact:fictional-dart-2025-fy-revenue:r1",
    ]));
    columns[schema.index_of("revision").expect("column")] =
        Arc::new(arrow::array::UInt32Array::from(vec![3_u32]));
    let skipping = RecordBatch::try_new(schema.clone(), columns.clone()).expect("batch");
    refused(at(&skipping, 2), "fundamentals.rows[0].supersedes");

    // A revision 1 of another fact naming the committed row.
    columns[schema.index_of("revision").expect("column")] =
        Arc::new(arrow::array::UInt32Array::from(vec![2_u32]));
    columns[schema.index_of("metric_id").expect("column")] =
        Arc::new(StringArray::from(vec!["FS.NET_INCOME"]));
    let foreign = RecordBatch::try_new(schema, columns).expect("batch");
    refused(at(&foreign, 2), "fundamentals.rows[0].supersedes");
    assert_eq!(
        committed_generation(root.path(), "fundamentals", partition),
        Some(2),
        "no refused correction became a generation"
    );
}

/// A re-sent row is a restatement of the same fact, not a conflict: an exact
/// repeat is collapsed so a lost acknowledgement can be retried, while a row
/// that shares the key and differs anywhere is still a refused disagreement.
#[test]
fn exactly_identical_rows_collapse_and_differing_ones_do_not() {
    let root = TempRoot::new("canonical-collapse");
    let partition = "market=US/period=2026";
    let single = corporate_action_rows().slice(0, 1);

    let batches = [single.clone(), single.clone()];
    let request = CommitRequest {
        root: root.path(),
        dataset: "corporate_actions",
        partition,
        batches: &batches,
        schema_version: schema::CORPORATE_ACTIONS_V1,
        key_columns: &["action_row_id"],
        expected_prev: 0,
        writer_id: WRITER,
        source_revisions: &NO_REVISIONS,
        heartbeat_rows: None,
    };
    let manifest = commit_partition(&request).expect("an exact repeat is idempotent");
    assert_eq!(
        manifest.total_rows(),
        1,
        "the repeat is collapsed, not stored"
    );

    let outcome =
        read_partition(root.path(), "corporate_actions", partition, Verify::Sha256).expect("read");
    assert_eq!(outcome.batches[0].num_rows(), 1);

    // Same identity, different content: nothing says which one is true. On a
    // canonical dataset the logical-fact rule names it first, which is the more
    // specific reason.
    let mut columns = single.columns().to_vec();
    let quality = single.schema().index_of("quality").expect("column");
    columns[quality] = Arc::new(StringArray::from(vec!["DEGRADED"]));
    let altered = RecordBatch::try_new(single.schema(), columns).expect("batch");
    let conflicting = [single, altered];
    let request = CommitRequest {
        batches: &conflicting,
        ..request
    };
    refused(
        commit_partition(&request).map(|manifest| manifest.generation()),
        "corporate_actions.rows[1].revision",
    );

    // On a dataset without row rules the generic key check is what refuses it,
    // so the collapse did not weaken the duplicate guard.
    let bars_root = TempRoot::new("canonical-collapse-bars");
    let bars_partition = "market=KR/tf=D1/date=2026-09-20";
    let bar_batch = common::bars_batch(&[common::bar("KRX:005930", 1, 70_000, 0)]);
    let other_close = common::bars_batch(&[common::bar("KRX:005930", 1, 70_500, 0)]);
    let repeated = [bar_batch.clone(), bar_batch];
    let bars_request = CommitRequest {
        root: bars_root.path(),
        dataset: "bars",
        partition: bars_partition,
        batches: &repeated,
        schema_version: schema::BARS_V1,
        key_columns: &["instrument_id", "ts_ns", "revision"],
        expected_prev: 0,
        writer_id: WRITER,
        source_revisions: &NO_REVISIONS,
        heartbeat_rows: None,
    };
    assert_eq!(
        commit_partition(&bars_request)
            .expect("an exact repeat is idempotent")
            .total_rows(),
        1
    );
    let differing = [repeated[0].clone(), other_close];
    let bars_request = CommitRequest {
        batches: &differing,
        expected_prev: 1,
        ..bars_request
    };
    match commit_partition(&bars_request) {
        Err(LakeError::DuplicateKey { first, second, .. }) => {
            assert_eq!((first, second), (0, 1));
        }
        other => panic!("expected DuplicateKey, got {other:?}"),
    }
}

/// The digest proves the payload was not edited; it says nothing about what the
/// payload *is*. A payload that is not canonical compact JSON hashes differently
/// from the same content written by another adapter, and then one event is two.
#[test]
fn event_payloads_must_be_canonical_compact_json() {
    let root = TempRoot::new("canonical-events-json");
    let partition = "market=US/source=sec_edgar/period=2026";

    for (label, payload) in [
        ("not json", "8-K item 2.02"),
        ("not an object", r#"["8-K","2.02"]"#),
        ("pretty printed", "{\n  \"form\": \"8-K\"\n}"),
        ("unsorted keys", r#"{"item":"2.02","form":"8-K"}"#),
    ] {
        let digest = Sha256::digest(payload.as_bytes()).to_vec();
        let row = EventRow {
            event_id: "event:fictional-json:r0",
            instrument_id: Some("US-000000456"),
            source_id: "sec_edgar",
            source_event_id: "0000123456-26-000009",
            event_kind: "MATERIAL_EVENT",
            source_event_kind: None,
            occurred_at_ns: None,
            available_at_ns: Some(1_784_744_100_000_000_000),
            available_date: Some(day("2026-07-22")),
            availability_policy: "EXACT",
            ingested_at_ns: 1_784_744_115_000_000_000,
            revision: 0,
            supersedes: None,
            payload_json: payload,
            payload_sha256: &digest,
            quality: "HEALTHY",
        };
        // The contract crate accepts it — the digest does match these bytes.
        let batch = events_batch(&[row]).expect("digest is consistent");
        refused(
            commit(
                root.path(),
                "events",
                partition,
                schema::EVENTS_V1,
                &["event_id"],
                &batch,
            ),
            "events.rows[0].payload_json",
        );
        assert_eq!(
            committed_generation(root.path(), "events", partition),
            None,
            "{label}"
        );
    }
}
