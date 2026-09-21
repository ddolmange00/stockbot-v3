//! Golden: canonical source-row rules for `fundamentals.v1`, `events.v1` and
//! `corporate_actions.v1` (S8 E-5c, GPT-PROPOSAL-0004 §1~§6).
//!
//! Every test here is one machine-invalid condition of GPT-PROPOSAL-0004 §5
//! plus the accepting case beside it, so a rule that stops being enforced fails
//! here rather than at a provider months later. The accepting rows are the GPT
//! contract samples themselves, copied verbatim into
//! `tests/fixtures/canonical/` — a rule that rejects the document's own example
//! is a rule that was read wrong.

use std::path::Path;

use serde_json::Value;

use stock_domain::canonical::{
    AvailabilityPolicy, CorporateActionKind, CorporateActionRecordKind, CorporateActionRow,
    EventRow, FiscalKind, FundamentalsRow, corporate_actions_batch, date32_from_iso, date32_to_iso,
    events_batch, fundamentals_batch, validate_corporate_action_row, validate_event_row,
    validate_events_batch, validate_fundamentals_row,
};
use stock_domain::error::DomainError;

// ── fixtures ───────────────────────────────────────────────────────────────

fn fixture(name: &str) -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/canonical")
        .join(name);
    let text = std::fs::read_to_string(&path).expect("fixture file");
    serde_json::from_str(&text).expect("fixture json")
}

fn dart() -> Value {
    fixture("fundamentals-dart-v1.json")["normalized"].clone()
}

fn sec() -> Value {
    fixture("events-sec-v1.json")["normalized"].clone()
}

fn split_raw() -> Value {
    fixture("corporate-action-split-v1.json")["normalized"]["raw_event"].clone()
}

fn split_factor() -> Value {
    fixture("corporate-action-split-v1.json")["normalized"]["adjustment_factor"].clone()
}

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key]
        .as_str()
        .unwrap_or_else(|| panic!("{key} is text"))
}

fn opt_text<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value[key].as_str()
}

fn int(value: &Value, key: &str) -> i64 {
    value[key]
        .as_i64()
        .unwrap_or_else(|| panic!("{key} is an integer"))
}

fn opt_int(value: &Value, key: &str) -> Option<i64> {
    value[key].as_i64()
}

fn opt_date(value: &Value, key: &str) -> Option<i32> {
    value[key]
        .as_str()
        .map(|iso| date32_from_iso(iso).expect("iso date"))
}

fn date(value: &Value, key: &str) -> i32 {
    opt_date(value, key).unwrap_or_else(|| panic!("{key} is a date"))
}

fn fundamentals_row(value: &Value) -> FundamentalsRow<'_> {
    FundamentalsRow {
        fact_id: text(value, "fact_id"),
        instrument_id: text(value, "instrument_id"),
        fiscal_start: opt_date(value, "fiscal_start"),
        fiscal_end: date(value, "fiscal_end"),
        fiscal_kind: text(value, "fiscal_kind"),
        metric_id: text(value, "metric_id"),
        source_metric_id: text(value, "source_metric_id"),
        value_raw: opt_int(value, "value_raw"),
        value_scale: opt_int(value, "value_scale").map(|scale| scale as u8),
        unit: text(value, "unit"),
        currency: opt_text(value, "currency"),
        source_id: text(value, "source_id"),
        source_revision: text(value, "source_revision"),
        occurred_at_ns: opt_int(value, "occurred_at_ns"),
        available_at_ns: opt_int(value, "available_at_ns"),
        available_date: opt_date(value, "available_date"),
        availability_policy: text(value, "availability_policy"),
        ingested_at_ns: int(value, "ingested_at_ns"),
        quality: text(value, "quality"),
        revision: int(value, "revision") as u32,
        supersedes: opt_text(value, "supersedes"),
        source_filing_id: text(value, "source_filing_id"),
        source_form: opt_text(value, "source_form"),
        source_fy: opt_int(value, "source_fy").map(|year| year as i32),
        source_fp: opt_text(value, "source_fp"),
    }
}

fn event_row<'a>(value: &'a Value, digest: &'a [u8]) -> EventRow<'a> {
    EventRow {
        event_id: text(value, "event_id"),
        instrument_id: opt_text(value, "instrument_id"),
        source_id: text(value, "source_id"),
        source_event_id: text(value, "source_event_id"),
        event_kind: text(value, "event_kind"),
        source_event_kind: opt_text(value, "source_event_kind"),
        occurred_at_ns: opt_int(value, "occurred_at_ns"),
        available_at_ns: opt_int(value, "available_at_ns"),
        available_date: opt_date(value, "available_date"),
        availability_policy: text(value, "availability_policy"),
        ingested_at_ns: int(value, "ingested_at_ns"),
        revision: int(value, "revision") as u32,
        supersedes: opt_text(value, "supersedes"),
        payload_json: text(value, "payload_json"),
        payload_sha256: digest,
        quality: text(value, "quality"),
    }
}

fn digest_of(value: &Value) -> Vec<u8> {
    hex::decode(text(value, "payload_sha256")).expect("hex digest")
}

fn action_row(value: &Value) -> CorporateActionRow<'_> {
    CorporateActionRow {
        action_row_id: text(value, "action_row_id"),
        action_id: text(value, "action_id"),
        record_kind: text(value, "record_kind"),
        instrument_id: text(value, "instrument_id"),
        action_kind: text(value, "action_kind"),
        ex_date: opt_date(value, "ex_date"),
        record_date: opt_date(value, "record_date"),
        pay_date: opt_date(value, "pay_date"),
        ratio_num: opt_int(value, "ratio_num"),
        ratio_den: opt_int(value, "ratio_den"),
        cash_amount_raw: opt_int(value, "cash_amount_raw"),
        cash_amount_scale: opt_int(value, "cash_amount_scale").map(|scale| scale as u8),
        currency: opt_text(value, "currency"),
        announced_at_ns: opt_int(value, "announced_at_ns"),
        effective_at_ns: opt_int(value, "effective_at_ns"),
        available_at_ns: opt_int(value, "available_at_ns"),
        available_date: opt_date(value, "available_date"),
        availability_policy: text(value, "availability_policy"),
        ingested_at_ns: int(value, "ingested_at_ns"),
        factor_price_num: opt_int(value, "factor_price_num"),
        factor_price_den: opt_int(value, "factor_price_den"),
        factor_qty_num: opt_int(value, "factor_qty_num"),
        factor_qty_den: opt_int(value, "factor_qty_den"),
        factor_policy_version: opt_text(value, "factor_policy_version"),
        derived_from_action_id: opt_text(value, "derived_from_action_id"),
        source_id: text(value, "source_id"),
        source_revision: text(value, "source_revision"),
        revision: int(value, "revision") as u32,
        supersedes: opt_text(value, "supersedes"),
        quality: text(value, "quality"),
    }
}

/// Asserts the refusal names the column an operator has to fix.
#[track_caller]
fn refused(result: Result<(), DomainError>, expected_field: &str) {
    match result {
        Err(DomainError::InvalidField { field, reason }) => {
            assert_eq!(field, expected_field, "reason was: {reason}");
        }
        other => panic!("expected InvalidField {expected_field}, got {other:?}"),
    }
}

// ── contract vocabulary ────────────────────────────────────────────────────

#[test]
fn canonical_codes_are_pinned() {
    assert_eq!(
        FiscalKind::ALL.map(FiscalKind::code).to_vec(),
        vec!["FY", "Q", "H", "TTM"]
    );
    assert_eq!(
        AvailabilityPolicy::ALL
            .map(AvailabilityPolicy::code)
            .to_vec(),
        vec!["EXACT", "NEXT_SESSION"]
    );
    assert_eq!(
        CorporateActionRecordKind::ALL
            .map(CorporateActionRecordKind::code)
            .to_vec(),
        vec!["RAW_EVENT", "ADJUSTMENT_FACTOR"]
    );
    assert_eq!(
        CorporateActionKind::ALL
            .map(CorporateActionKind::code)
            .to_vec(),
        vec![
            "SPLIT",
            "REVERSE_SPLIT",
            "DIVIDEND",
            "RIGHTS",
            "MERGER",
            "RENAME",
            "DELIST"
        ]
    );
}

/// A `Date32` is a day count, and a day count that is off by one puts a filing
/// in the wrong fiscal period. Checked against known calendar anchors and
/// round-tripped across a leap day.
#[test]
fn date32_conversion_is_calendar_exact() {
    assert_eq!(date32_from_iso("1970-01-01").expect("epoch"), 0);
    assert_eq!(date32_from_iso("2026-03-31").expect("iso"), 20_543);
    assert_eq!(date32_to_iso(20_543), "2026-03-31");
    for iso in [
        "1969-12-31",
        "2000-02-29",
        "2024-02-29",
        "2025-12-31",
        "2026-01-01",
        "2026-08-17",
    ] {
        let days = date32_from_iso(iso).expect("iso");
        assert_eq!(date32_to_iso(days), iso, "{iso}");
    }
    // 2026 is not a leap year and February never has 30 days: a shape-only
    // check would accept both and silently shift the period.
    for bad in [
        "2026-02-29",
        "2026-02-30",
        "2026-13-01",
        "2026-00-10",
        "20260331",
        "2026-3-31",
        "",
    ] {
        assert!(
            matches!(date32_from_iso(bad), Err(DomainError::InvalidDate)),
            "{bad:?} must be refused"
        );
    }
}

// ── fundamentals ───────────────────────────────────────────────────────────

/// The GPT sample: a DART annual filing with a receipt **date** and no time.
#[test]
fn fundamentals_sample_is_accepted() {
    let value = dart();
    let row = fundamentals_row(&value);
    assert_eq!(row.available_at_ns, None);
    assert_eq!(row.availability_policy, "NEXT_SESSION");
    assert_eq!(row.value_raw, Some(123_456_789_000));
    validate_fundamentals_row(&row).expect("the contract sample must validate");
    fundamentals_batch(&[row]).expect("sample batch");
}

#[test]
fn fundamentals_identity_and_vocabulary_are_closed() {
    let value = dart();

    let mut row = fundamentals_row(&value);
    row.fact_id = "   ";
    refused(validate_fundamentals_row(&row), "fact_id");

    // An unresolved provider ticker is the failure the canonical id exists to
    // prevent — it joins to nothing and nobody notices.
    let mut row = fundamentals_row(&value);
    row.instrument_id = "005930";
    refused(validate_fundamentals_row(&row), "instrument_id");

    let mut row = fundamentals_row(&value);
    row.fiscal_kind = "ANNUAL";
    refused(validate_fundamentals_row(&row), "fiscal_kind");

    let mut row = fundamentals_row(&value);
    row.quality = "OK";
    refused(validate_fundamentals_row(&row), "quality");

    let mut row = fundamentals_row(&value);
    row.availability_policy = "IMMEDIATE";
    refused(validate_fundamentals_row(&row), "availability_policy");

    let mut row = fundamentals_row(&value);
    row.source_filing_id = "";
    refused(validate_fundamentals_row(&row), "source_filing_id");

    // Absent is NULL; an empty string is a claim that the form is named "".
    let mut row = fundamentals_row(&value);
    row.source_form = Some("");
    refused(validate_fundamentals_row(&row), "source_form");
}

#[test]
fn fundamentals_values_stay_exact_decimals() {
    let value = dart();

    let mut row = fundamentals_row(&value);
    row.value_scale = None;
    refused(validate_fundamentals_row(&row), "value_scale");

    let mut row = fundamentals_row(&value);
    row.value_raw = None;
    refused(validate_fundamentals_row(&row), "value_raw");

    let mut row = fundamentals_row(&value);
    row.value_raw = None;
    row.value_scale = None;
    refused(validate_fundamentals_row(&row), "value_raw");

    let mut row = fundamentals_row(&value);
    row.value_scale = Some(19);
    refused(validate_fundamentals_row(&row), "value_scale");

    // A monetary fact states its currency as its unit; "KRW value in USD" is
    // two different numbers.
    let mut row = fundamentals_row(&value);
    row.currency = Some("USD");
    refused(validate_fundamentals_row(&row), "currency");

    let mut row = fundamentals_row(&value);
    row.currency = Some("krw");
    refused(validate_fundamentals_row(&row), "currency");

    // A share count has no currency, and that is not a missing value.
    let mut row = fundamentals_row(&value);
    row.unit = "SHARES";
    row.currency = None;
    row.metric_id = "FS.SHARES_OUTSTANDING";
    validate_fundamentals_row(&row).expect("a non-monetary unit needs no currency");
}

#[test]
fn fundamentals_fiscal_period_must_be_ordered() {
    let value = dart();
    let mut row = fundamentals_row(&value);
    row.fiscal_start = Some(row.fiscal_end + 1);
    refused(validate_fundamentals_row(&row), "fiscal_start");

    // A period of one day is legal; a period that ends before it starts is not.
    let mut row = fundamentals_row(&value);
    row.fiscal_start = Some(row.fiscal_end);
    validate_fundamentals_row(&row).expect("start == end");
}

/// The DAT-11 rule in executable form: a source that gives a date and no time
/// may not be stamped as an instant.
#[test]
fn fundamentals_availability_refuses_fabricated_instants() {
    let value = dart();
    let day = date32_from_iso("2026-03-31").expect("iso");
    let midnight = i64::from(day) * 86_400 * 1_000_000_000;

    let mut row = fundamentals_row(&value);
    row.available_at_ns = Some(midnight);
    row.availability_policy = "EXACT";
    refused(validate_fundamentals_row(&row), "available_at_ns");

    // One nanosecond past midnight is a real instant the source could have
    // given, so the rule is about the fabricated value, not about the column.
    let mut row = fundamentals_row(&value);
    row.available_at_ns = Some(midnight + 1);
    row.availability_policy = "EXACT";
    row.ingested_at_ns = midnight + 2;
    validate_fundamentals_row(&row).expect("a genuine instant is accepted");

    // Exact instant declared NEXT_SESSION, and date-only declared EXACT: both
    // make the policy column disagree with the data.
    let mut row = fundamentals_row(&value);
    row.available_at_ns = Some(midnight + 1);
    refused(validate_fundamentals_row(&row), "availability_policy");

    let mut row = fundamentals_row(&value);
    row.availability_policy = "EXACT";
    refused(validate_fundamentals_row(&row), "availability_policy");

    // Neither an instant nor a date = no statement of when it became public.
    let mut row = fundamentals_row(&value);
    row.available_date = None;
    refused(validate_fundamentals_row(&row), "available_at_ns");
}

#[test]
fn fundamentals_pit_order_is_enforced() {
    let value = dart();
    let base = fundamentals_row(&value);

    let mut row = base.clone();
    row.available_at_ns = Some(base.ingested_at_ns + 1);
    row.available_date = None;
    row.availability_policy = "EXACT";
    refused(validate_fundamentals_row(&row), "available_at_ns");

    let mut row = base.clone();
    row.available_at_ns = Some(base.ingested_at_ns - 10);
    row.available_date = None;
    row.availability_policy = "EXACT";
    row.occurred_at_ns = Some(base.ingested_at_ns - 5);
    refused(validate_fundamentals_row(&row), "occurred_at_ns");

    let mut row = base.clone();
    row.occurred_at_ns = Some(base.ingested_at_ns + 1);
    refused(validate_fundamentals_row(&row), "occurred_at_ns");
}

#[test]
fn fundamentals_revisions_are_append_only() {
    let value = dart();
    let base = fundamentals_row(&value);

    let mut row = base.clone();
    row.supersedes = Some("fact:earlier:r0");
    refused(validate_fundamentals_row(&row), "supersedes");

    let mut row = base.clone();
    row.revision = 1;
    refused(validate_fundamentals_row(&row), "supersedes");

    let mut row = base.clone();
    row.revision = 1;
    row.supersedes = Some(base.fact_id);
    refused(validate_fundamentals_row(&row), "supersedes");

    // A restatement: new row id, revision + 1, pointing at what it replaces.
    let mut row = base.clone();
    row.fact_id = "fact:fictional-dart-2025-fy-revenue:r1";
    row.revision = 1;
    row.supersedes = Some(base.fact_id);
    validate_fundamentals_row(&row).expect("a restatement appends");
}

#[test]
fn fundamentals_batch_names_the_offending_row() {
    let value = dart();
    let good = fundamentals_row(&value);
    let mut bad = fundamentals_row(&value);
    bad.fact_id = "fact:second:r0";
    bad.instrument_id = "005930";
    refused(
        fundamentals_batch(&[good, bad]).map(|_| ()),
        "rows[1].instrument_id",
    );
}

// ── events ─────────────────────────────────────────────────────────────────

/// The GPT sample: an SEC 8-K with an exact acceptance instant.
#[test]
fn events_sample_is_accepted() {
    let value = sec();
    let digest = digest_of(&value);
    let row = event_row(&value, &digest);
    assert_eq!(row.availability_policy, "EXACT");
    assert_eq!(row.source_event_kind, Some("8-K:2.02"));
    validate_event_row(&row).expect("the contract sample must validate");
    events_batch(&[row]).expect("sample batch");
}

#[test]
fn events_identity_and_payload_are_bound() {
    let value = sec();
    let digest = digest_of(&value);

    let mut row = event_row(&value, &digest);
    row.source_event_id = "";
    refused(validate_event_row(&row), "source_event_id");

    let mut row = event_row(&value, &digest);
    row.event_kind = "  ";
    refused(validate_event_row(&row), "event_kind");

    let mut row = event_row(&value, &digest);
    row.event_kind = "MATERIAL EVENT";
    refused(validate_event_row(&row), "event_kind");

    // The digest is the evidence that this payload is the one that was hashed;
    // a payload edited after the fact must not keep the old digest.
    let mut row = event_row(&value, &digest);
    row.payload_json = r#"{"form":"8-K","item":"2.02","summary":"edited"}"#;
    refused(validate_event_row(&row), "payload_sha256");

    // A marketwide notice has no security, and that NULL is a fact.
    let mut row = event_row(&value, &digest);
    row.instrument_id = None;
    validate_event_row(&row).expect("marketwide event");

    let mut row = event_row(&value, &digest);
    row.instrument_id = Some("AAPL");
    refused(validate_event_row(&row), "instrument_id");
}

#[test]
fn events_availability_and_revision_follow_the_same_rules() {
    let value = sec();
    let digest = digest_of(&value);
    let base = event_row(&value, &digest);

    let mut row = base.clone();
    row.available_at_ns = Some(base.ingested_at_ns + 1);
    refused(validate_event_row(&row), "available_at_ns");

    let day = date32_from_iso("2026-07-22").expect("iso");
    let mut row = base.clone();
    row.available_at_ns = Some(i64::from(day) * 86_400 * 1_000_000_000);
    refused(validate_event_row(&row), "available_at_ns");

    let mut row = base.clone();
    row.revision = 2;
    refused(validate_event_row(&row), "supersedes");
}

/// IN-0053: the dedup key is source-scoped, and the same key with a different
/// payload is a conflict — never last-write-wins.
#[test]
fn events_dedup_key_conflict_is_refused() {
    let value = sec();
    let digest = digest_of(&value);
    let first = event_row(&value, &digest);

    let other_payload = r#"{"form":"8-K","item":"2.02","summary":"different"}"#;
    let other_digest = <sha2::Sha256 as sha2::Digest>::digest(other_payload.as_bytes()).to_vec();
    let mut second = event_row(&value, &other_digest);
    second.event_id = "event:fictional-sec-0000123456-26-000001:r0:dup";
    second.payload_json = other_payload;

    refused(
        events_batch(&[first.clone(), second]).map(|_| ()),
        "rows[1].payload_sha256",
    );

    // The same key with the same payload is idempotent, not a conflict: a
    // retried ingest must not be rejected for doing exactly the same thing.
    let mut same = event_row(&value, &digest);
    same.event_id = "event:fictional-sec-0000123456-26-000001:r0:retry";
    let batch = events_batch(&[first, same]).expect("identical payloads are idempotent");
    validate_events_batch(&batch).expect("round trip");
}

// ── corporate actions ──────────────────────────────────────────────────────

/// The GPT sample: one split told twice — the source's terms and the
/// deterministic factor derived from them.
#[test]
fn corporate_action_sample_is_accepted() {
    let raw_value = split_raw();
    let factor_value = split_factor();
    let raw = action_row(&raw_value);
    let factor = action_row(&factor_value);
    assert_eq!(raw.record_kind, "RAW_EVENT");
    assert_eq!(factor.record_kind, "ADJUSTMENT_FACTOR");
    assert_eq!(
        (factor.factor_qty_num, factor.factor_qty_den),
        (Some(2), Some(1))
    );
    assert_eq!(
        (factor.factor_price_num, factor.factor_price_den),
        (Some(1), Some(2))
    );
    validate_corporate_action_row(&raw).expect("raw sample");
    validate_corporate_action_row(&factor).expect("factor sample");
    corporate_actions_batch(&[raw, factor]).expect("both layers in one partition");
}

#[test]
fn corporate_action_vocabulary_is_closed() {
    let value = split_raw();

    let mut row = action_row(&value);
    row.record_kind = "FACTOR";
    refused(validate_corporate_action_row(&row), "record_kind");

    // SPINOFF is a real corporate action that the frozen list does not name.
    // Refusing it is the point: an adapter inventing a canonical label is how
    // one action ends up with two names.
    let mut row = action_row(&value);
    row.action_kind = "SPINOFF";
    refused(validate_corporate_action_row(&row), "action_kind");

    let mut row = action_row(&value);
    row.instrument_id = "FICT";
    refused(validate_corporate_action_row(&row), "instrument_id");
}

#[test]
fn corporate_action_ratios_are_positive_rationals() {
    let value = split_raw();

    let mut row = action_row(&value);
    row.ratio_den = Some(0);
    refused(validate_corporate_action_row(&row), "ratio_den");

    let mut row = action_row(&value);
    row.ratio_den = Some(-1);
    refused(validate_corporate_action_row(&row), "ratio_den");

    let mut row = action_row(&value);
    row.ratio_num = Some(0);
    refused(validate_corporate_action_row(&row), "ratio_num");

    let mut row = action_row(&value);
    row.ratio_den = None;
    refused(validate_corporate_action_row(&row), "ratio_den");

    // A split whose terms are missing states nothing at all.
    let mut row = action_row(&value);
    row.ratio_num = None;
    row.ratio_den = None;
    refused(validate_corporate_action_row(&row), "ratio_num");
}

#[test]
fn corporate_action_layers_do_not_mix() {
    let raw_value = split_raw();
    let factor_value = split_factor();

    let mut row = action_row(&raw_value);
    row.factor_qty_num = Some(2);
    row.factor_qty_den = Some(1);
    refused(validate_corporate_action_row(&row), "factor_price_num");

    let mut row = action_row(&raw_value);
    row.derived_from_action_id = Some("ca:fictional-split-2026");
    refused(
        validate_corporate_action_row(&row),
        "derived_from_action_id",
    );

    let mut row = action_row(&raw_value);
    row.factor_policy_version = Some("split-rational-v1");
    refused(validate_corporate_action_row(&row), "factor_policy_version");

    let mut row = action_row(&factor_value);
    row.derived_from_action_id = None;
    refused(
        validate_corporate_action_row(&row),
        "derived_from_action_id",
    );

    let mut row = action_row(&factor_value);
    row.factor_policy_version = None;
    refused(validate_corporate_action_row(&row), "factor_policy_version");

    let mut row = action_row(&factor_value);
    row.factor_price_num = None;
    row.factor_price_den = None;
    row.factor_qty_num = None;
    row.factor_qty_den = None;
    refused(validate_corporate_action_row(&row), "factor_price_num");

    let mut row = action_row(&factor_value);
    row.factor_qty_den = Some(0);
    refused(validate_corporate_action_row(&row), "factor_qty_den");

    let mut row = action_row(&factor_value);
    row.factor_price_num = Some(-1);
    refused(validate_corporate_action_row(&row), "factor_price_num");
}

/// The factor of a split is an exact function of its ratio: quantity × 2/1 and
/// price × 1/2. A factor that is not that function is not a derivation.
#[test]
fn split_factors_must_be_the_exact_rational_of_the_ratio() {
    let value = split_factor();

    let mut row = action_row(&value);
    row.factor_qty_num = Some(3);
    refused(validate_corporate_action_row(&row), "factor_qty_num");

    let mut row = action_row(&value);
    row.factor_price_num = Some(2);
    row.factor_price_den = Some(1);
    refused(validate_corporate_action_row(&row), "factor_price_num");

    // Unreduced but equal rationals are the same number, so they pass.
    let mut row = action_row(&value);
    row.factor_qty_num = Some(4);
    row.factor_qty_den = Some(2);
    row.factor_price_num = Some(2);
    row.factor_price_den = Some(4);
    validate_corporate_action_row(&row).expect("4/2 is 2/1");
}

/// `UNKNOWN-DIVIDEND-FACTOR-POLICY`: a cash amount alone does not determine a
/// historical price factor, so the derived row is refused instead of guessed.
#[test]
fn cash_dividend_factor_rows_are_refused_until_the_policy_is_frozen() {
    let value = split_factor();
    let mut row = action_row(&value);
    row.action_kind = "DIVIDEND";
    refused(validate_corporate_action_row(&row), "record_kind");

    // The RAW_EVENT for the same dividend is the honest record and is accepted.
    let raw_value = split_raw();
    let mut row = action_row(&raw_value);
    row.action_kind = "DIVIDEND";
    row.ratio_num = None;
    row.ratio_den = None;
    row.cash_amount_raw = Some(1_250);
    row.cash_amount_scale = Some(2);
    row.currency = Some("USD");
    validate_corporate_action_row(&row).expect("a dividend RAW_EVENT is a fact");

    let mut row = action_row(&raw_value);
    row.action_kind = "DIVIDEND";
    row.ratio_num = None;
    row.ratio_den = None;
    row.cash_amount_raw = Some(1_250);
    row.cash_amount_scale = Some(2);
    refused(validate_corporate_action_row(&row), "currency");

    let mut row = action_row(&raw_value);
    row.action_kind = "DIVIDEND";
    row.ratio_num = None;
    row.ratio_den = None;
    row.cash_amount_raw = Some(1_250);
    row.currency = Some("USD");
    refused(validate_corporate_action_row(&row), "cash_amount_scale");
}

/// An ex-date before the announcement is a source surprise, not a schema error:
/// the evidence is kept, but it may not be asserted as `HEALTHY`.
#[test]
fn ex_date_before_announcement_is_evidence_not_a_deletion() {
    let value = split_raw();
    let base = action_row(&value);
    let announced = base.announced_at_ns.expect("sample has an announcement");

    let mut row = base.clone();
    row.ex_date = Some(date32_from_iso("2026-08-01").expect("iso"));
    refused(validate_corporate_action_row(&row), "quality");

    for quality in ["DEGRADED", "CONFLICTED"] {
        let mut row = base.clone();
        row.ex_date = Some(date32_from_iso("2026-08-01").expect("iso"));
        row.quality = quality;
        validate_corporate_action_row(&row)
            .unwrap_or_else(|err| panic!("{quality} evidence must be retained: {err}"));
    }

    // Ex-date on the announcement day itself is ordinary.
    let announced_day = announced.div_euclid(86_400 * 1_000_000_000) as i32;
    let mut row = base.clone();
    row.ex_date = Some(announced_day);
    validate_corporate_action_row(&row).expect("same-day ex date");
}

#[test]
fn corporate_action_batch_names_the_offending_row() {
    let raw_value = split_raw();
    let factor_value = split_factor();
    let raw = action_row(&raw_value);
    let mut factor = action_row(&factor_value);
    factor.factor_policy_version = None;
    refused(
        corporate_actions_batch(&[raw, factor]).map(|_| ()),
        "rows[1].factor_policy_version",
    );
}
