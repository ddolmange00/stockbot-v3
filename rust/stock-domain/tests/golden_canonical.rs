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
    date32_year, events_batch, fundamentals_batch, validate_corporate_action_row,
    validate_event_row, validate_events_batch, validate_fundamentals_row, validate_partition,
    visit_corporate_action_rows,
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
            "DELIST",
            "BONUS_ISSUE",
            "CAPITAL_REDUCTION",
            "SPINOFF"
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
    assert_eq!(date32_to_iso(20_543).expect("in range"), "2026-03-31");
    for iso in [
        "1969-12-31",
        "2000-02-29",
        "2024-02-29",
        "2025-12-31",
        "2026-01-01",
        "2026-08-17",
    ] {
        let days = date32_from_iso(iso).expect("iso");
        assert_eq!(date32_to_iso(days).expect("in range"), iso, "{iso}");
        assert_eq!(
            date32_year(days).expect("in range"),
            iso[..4].parse::<i32>().expect("year"),
            "{iso}"
        );
    }

    // A `Date32` is any i32, but `YYYY-MM-DD` can only state a four-digit year:
    // `i32::MAX` days is year 5,881,580, and the era shift used to convert it
    // overflowed i32 before this was checked (codex S3).
    for out_of_range in [i32::MAX, i32::MIN, 3_000_000, -800_000] {
        assert!(
            matches!(date32_to_iso(out_of_range), Err(DomainError::InvalidDate)),
            "{out_of_range} must be refused, not wrapped"
        );
        assert!(date32_year(out_of_range).is_err(), "{out_of_range}");
    }
    // The boundaries themselves round-trip.
    for edge in ["0001-01-01", "9999-12-31"] {
        let days = date32_from_iso(edge).expect("iso");
        assert_eq!(date32_to_iso(days).expect("in range"), edge);
    }
    assert!(date32_to_iso(date32_from_iso("9999-12-31").expect("iso") + 1).is_err());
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

    // A tender offer is a real corporate action that the closed list does not
    // name. Refusing it is the point: an adapter inventing a canonical label is
    // how one action ends up with two names.
    let mut row = action_row(&value);
    row.action_kind = "TENDER_OFFER";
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

/// DAT-13 kinds. KR 코나아이 무상증자 (DART 20260914000031): 14,563,291 common
/// shares before, 7,079,265 new — issuer ratio 21,642,556 / 14,563,291, while a
/// holder is entitled to 0.5 per share (treasury shares get none). The price
/// factor follows the issuer ratio exactly; the quantity factor is the account
/// layer's number and is not pinned to it.
#[test]
fn bonus_issue_and_reduction_factors_follow_the_issuer_ratio() {
    let raw_value = split_raw();
    let factor_value = split_factor();
    let (after, before) = (21_642_556_i64, 14_563_291_i64);

    let mut raw = action_row(&raw_value);
    raw.action_kind = "BONUS_ISSUE";
    raw.ratio_num = Some(after);
    raw.ratio_den = Some(before);
    validate_corporate_action_row(&raw).expect("bonus issue RAW_EVENT");

    // A date-only notice (the KSD schedule before its ratio is read) is a fact too.
    let mut row = raw.clone();
    row.ratio_num = None;
    row.ratio_den = None;
    validate_corporate_action_row(&row).expect("a bonus issue may arrive without its ratio");

    // Direction: a bonus issue adds shares.
    let mut row = raw.clone();
    row.ratio_num = Some(before);
    row.ratio_den = Some(after);
    refused(validate_corporate_action_row(&row), "ratio_num");

    let mut factor = action_row(&factor_value);
    factor.action_kind = "BONUS_ISSUE";
    factor.ratio_num = Some(after);
    factor.ratio_den = Some(before);
    factor.factor_price_num = Some(before);
    factor.factor_price_den = Some(after);
    factor.factor_qty_num = Some(3);
    factor.factor_qty_den = Some(2);
    validate_corporate_action_row(&factor)
        .expect("price = reciprocal of the issuer ratio, quantity = holder entitlement");

    let mut row = factor.clone();
    row.factor_price_num = Some(2);
    row.factor_price_den = Some(3);
    refused(validate_corporate_action_row(&row), "factor_price_num");

    let mut row = factor.clone();
    row.ratio_num = None;
    row.ratio_den = None;
    refused(validate_corporate_action_row(&row), "ratio_num");

    // KR STX 감자 (DART 20260916000539): 170,546,312 → 1,483,953 shares.
    let mut raw = action_row(&raw_value);
    raw.action_kind = "CAPITAL_REDUCTION";
    raw.ratio_num = Some(1_483_953);
    raw.ratio_den = Some(170_546_312);
    validate_corporate_action_row(&raw).expect("reduction RAW_EVENT");
    let mut row = raw.clone();
    row.ratio_num = Some(170_546_312);
    row.ratio_den = Some(1_483_953);
    refused(validate_corporate_action_row(&row), "ratio_num");

    let mut factor = action_row(&factor_value);
    factor.action_kind = "CAPITAL_REDUCTION";
    factor.ratio_num = Some(1_483_953);
    factor.ratio_den = Some(170_546_312);
    factor.factor_price_num = Some(170_546_312);
    factor.factor_price_den = Some(1_483_953);
    factor.factor_qty_num = None;
    factor.factor_qty_den = None;
    validate_corporate_action_row(&factor).expect("reduction factor");
}

#[test]
fn spinoff_factor_is_the_retained_value_and_moves_no_quantity() {
    let raw_value = split_raw();
    let factor_value = split_factor();

    let mut raw = action_row(&raw_value);
    raw.action_kind = "SPINOFF";
    raw.ratio_num = Some(6);
    raw.ratio_den = Some(10);
    validate_corporate_action_row(&raw).expect("spin-off RAW_EVENT");
    let mut row = raw.clone();
    row.ratio_num = Some(11);
    refused(validate_corporate_action_row(&row), "ratio_num");

    let mut factor = action_row(&factor_value);
    factor.action_kind = "SPINOFF";
    factor.ratio_num = Some(6);
    factor.ratio_den = Some(10);
    factor.factor_price_num = Some(3);
    factor.factor_price_den = Some(5);
    factor.factor_qty_num = None;
    factor.factor_qty_den = None;
    validate_corporate_action_row(&factor).expect("price factor = retained ratio");

    let mut row = factor.clone();
    row.factor_price_num = Some(5);
    row.factor_price_den = Some(3);
    refused(validate_corporate_action_row(&row), "factor_price_num");

    let mut row = factor.clone();
    row.factor_qty_num = Some(1);
    row.factor_qty_den = Some(1);
    refused(validate_corporate_action_row(&row), "factor_qty_num");
}

/// The read side hands back exactly the rows that were committed, validated.
#[test]
fn committed_corporate_action_rows_read_back_in_order() {
    let raw_value = split_raw();
    let factor_value = split_factor();
    let batch = corporate_actions_batch(&[action_row(&raw_value), action_row(&factor_value)])
        .expect("batch");
    let mut seen = Vec::new();
    visit_corporate_action_rows(&batch, |row| {
        seen.push((row.action_row_id.to_string(), row.record_kind.to_string()));
        Ok(())
    })
    .expect("read back");
    assert_eq!(
        seen,
        vec![
            (
                "ca-row:fictional-split:r0:raw".to_string(),
                "RAW_EVENT".to_string()
            ),
            (
                "ca-row:fictional-split:r0:factor".to_string(),
                "ADJUSTMENT_FACTOR".to_string()
            ),
        ]
    );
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

// ── codex(astra) 검수 반영 ──────────────────────────────────────────────────

/// The metric registry is not frozen, so the unit carries the answer: a unit
/// shaped like an ISO-4217 code makes the fact monetary, and a monetary amount
/// whose currency is only implied is not something anyone can add up.
#[test]
fn a_currency_shaped_unit_requires_its_currency() {
    let value = dart();

    let mut row = fundamentals_row(&value);
    row.currency = None;
    refused(validate_fundamentals_row(&row), "currency");

    let mut row = fundamentals_row(&value);
    row.unit = "USD";
    row.currency = Some("USD");
    validate_fundamentals_row(&row).expect("a stated currency that matches its unit");

    // Units that are not currency-shaped stay currency-free.
    for unit in ["SHARES", "PURE", "RATIO", "COUNT"] {
        let mut row = fundamentals_row(&value);
        row.unit = unit;
        row.currency = None;
        validate_fundamentals_row(&row)
            .unwrap_or_else(|err| panic!("{unit} needs no currency: {err}"));
    }
}

/// A date-only row has no instants to order, so the ordering has to be checked
/// on the day both sides share. Without this the one shape that skips the PIT
/// check is exactly the shape DART produces.
#[test]
fn date_only_availability_is_still_ordered() {
    let value = dart();
    let base = fundamentals_row(&value);
    let available = base.available_date.expect("fixture is date-only");

    // Public after we received it.
    let mut row = base.clone();
    row.ingested_at_ns = i64::from(available - 1) * 86_400 * 1_000_000_000;
    refused(validate_fundamentals_row(&row), "available_date");

    // Ingested later the same day is fine — the grain is the day, not the hour.
    let mut row = base.clone();
    row.ingested_at_ns = i64::from(available) * 86_400 * 1_000_000_000;
    validate_fundamentals_row(&row).expect("same day");

    // Occurred after it was public.
    let mut row = base.clone();
    row.occurred_at_ns = Some(i64::from(available + 1) * 86_400 * 1_000_000_000);
    refused(validate_fundamentals_row(&row), "occurred_at_ns");

    let mut row = base.clone();
    row.occurred_at_ns = Some(i64::from(available - 3) * 86_400 * 1_000_000_000);
    validate_fundamentals_row(&row).expect("filed before it became public");
}

/// A DART receipt date is a Korean date, so the day both sides share is the
/// Korean day: a filing received at 00:30 KST on its receipt date is the same
/// day (the UTC day is the day before), one received at 23:30 KST the day
/// before is a day early, and an event at 01:00 KST the next day is a day
/// late even though the UTC day matches. A date-only row with no instrument
/// names no market whose date it is, and is refused.
#[test]
fn date_only_availability_is_ordered_on_the_markets_own_day() {
    const HOUR: i64 = 3_600 * 1_000_000_000;
    const DAY: i64 = 24 * HOUR;
    let value = dart();
    let base = fundamentals_row(&value);
    let available = base.available_date.expect("fixture is date-only");
    // 00:00 KST of the receipt date, as a UTC instant.
    let kst_midnight = i64::from(available) * DAY - 9 * HOUR;

    let mut row = base.clone();
    row.ingested_at_ns = kst_midnight + HOUR / 2;
    validate_fundamentals_row(&row).expect("00:30 KST is the receipt date in Korea");

    let mut row = base.clone();
    row.ingested_at_ns = kst_midnight - HOUR / 2;
    refused(validate_fundamentals_row(&row), "available_date");

    let mut row = base.clone();
    row.ingested_at_ns = kst_midnight + DAY + 2 * HOUR;
    row.occurred_at_ns = Some(kst_midnight + DAY + HOUR);
    refused(validate_fundamentals_row(&row), "occurred_at_ns");

    let mut row = base.clone();
    row.ingested_at_ns = kst_midnight + 10 * HOUR;
    row.occurred_at_ns = Some(kst_midnight + 8 * HOUR);
    validate_fundamentals_row(&row).expect("08:00 KST on the receipt date");

    // An event with no instrument: no market, no local date.
    let sec = sec();
    let digest = digest_of(&sec);
    let mut event = event_row(&sec, &digest);
    event.instrument_id = None;
    event.available_at_ns = None;
    event.available_date = Some(available);
    event.availability_policy = "NEXT_SESSION";
    event.occurred_at_ns = None;
    event.ingested_at_ns = kst_midnight + 10 * HOUR;
    refused(validate_event_row(&event), "available_date");
}

/// Two rows may not both claim to be the same logical fact at the same
/// revision: one of them is wrong and nothing in the file says which.
#[test]
fn one_logical_fact_has_one_row_per_revision() {
    let value = dart();
    let first = fundamentals_row(&value);

    let mut clash = fundamentals_row(&value);
    clash.fact_id = "fact:fictional-dart-2025-fy-revenue:r0:other-filing";
    clash.value_raw = Some(999);
    clash.source_filing_id = "20999999999998";
    refused(
        fundamentals_batch(&[first.clone(), clash]).map(|_| ()),
        "rows[1].revision",
    );

    // A different metric of the same filing is a different logical fact.
    let mut sibling = fundamentals_row(&value);
    sibling.fact_id = "fact:fictional-dart-2025-fy-opinc:r0";
    sibling.metric_id = "FS.OPERATING_INCOME";
    sibling.source_metric_id = "ifrs-full_OperatingIncomeLoss";
    fundamentals_batch(&[first, sibling]).expect("two metrics, two facts");
}

/// `supersedes` names a row, and when that row is in the same request the claim
/// is checkable: same logical fact, exactly one revision older.
#[test]
fn supersedes_must_point_at_the_previous_revision_of_the_same_fact() {
    let value = dart();
    let first = fundamentals_row(&value);

    // Right shape: r1 supersedes r0 of the same fact.
    let mut second = fundamentals_row(&value);
    second.fact_id = "fact:fictional-dart-2025-fy-revenue:r1";
    second.value_raw = Some(123_400_000_000);
    second.revision = 1;
    second.supersedes = Some(first.fact_id);
    fundamentals_batch(&[first.clone(), second.clone()]).expect("a restatement");

    // Different logical fact: a revenue revision may not supersede an income row.
    let mut other_fact = fundamentals_row(&value);
    other_fact.fact_id = "fact:fictional-dart-2025-fy-opinc:r0";
    other_fact.metric_id = "FS.OPERATING_INCOME";
    other_fact.source_metric_id = "ifrs-full_OperatingIncomeLoss";
    let mut wrong_parent = second.clone();
    wrong_parent.supersedes = Some(other_fact.fact_id);
    refused(
        fundamentals_batch(&[other_fact, wrong_parent]).map(|_| ()),
        "rows[1].supersedes",
    );

    // Skipped revision: r2 may not supersede r0.
    let mut skipped = second.clone();
    skipped.fact_id = "fact:fictional-dart-2025-fy-revenue:r2";
    skipped.revision = 2;
    skipped.supersedes = Some(first.fact_id);
    refused(
        fundamentals_batch(&[first, skipped]).map(|_| ()),
        "rows[1].supersedes",
    );

    // A target outside the request is not verifiable here and is not guessed at.
    let mut orphan = fundamentals_row(&value);
    orphan.fact_id = "fact:fictional-dart-2025-fy-revenue:r1";
    orphan.revision = 1;
    orphan.supersedes = Some("fact:committed-last-year:r0");
    fundamentals_batch(&[orphan]).expect("lineage outside the request is a lake-layer question");
}

/// The same lineage rule on the other two datasets.
#[test]
fn lineage_holds_for_events_and_corporate_actions() {
    let value = sec();
    let digest = digest_of(&value);
    let first = event_row(&value, &digest);
    let other_payload = r#"{"form":"8-K","item":"2.02","summary":"amended"}"#;
    let other_digest = <sha2::Sha256 as sha2::Digest>::digest(other_payload.as_bytes()).to_vec();
    let mut amended = event_row(&value, &other_digest);
    amended.event_id = "event:fictional-sec-0000123456-26-000001:r1";
    amended.payload_json = other_payload;
    amended.revision = 1;
    amended.supersedes = Some(first.event_id);
    events_batch(&[first.clone(), amended.clone()]).expect("an amended filing");

    let mut wrong_kind = amended.clone();
    wrong_kind.event_kind = "OTHER_EVENT";
    refused(
        events_batch(&[first, wrong_kind]).map(|_| ()),
        "rows[1].supersedes",
    );

    let raw_value = split_raw();
    let raw = action_row(&raw_value);
    let mut corrected = action_row(&raw_value);
    corrected.action_row_id = "ca-row:fictional-split:r1:raw";
    corrected.revision = 1;
    corrected.supersedes = Some(raw.action_row_id);
    corrected.ex_date = Some(date32_from_iso("2026-08-18").expect("iso"));
    corporate_actions_batch(&[raw.clone(), corrected.clone()]).expect("a corrected ex-date");

    // The factor layer is a different logical row than the raw layer.
    let mut cross_layer = corrected;
    cross_layer.record_kind = "ADJUSTMENT_FACTOR";
    cross_layer.derived_from_action_id = Some("ca:fictional-split-2026");
    cross_layer.factor_policy_version = Some("split-rational-v1");
    cross_layer.factor_qty_num = Some(2);
    cross_layer.factor_qty_den = Some(1);
    cross_layer.factor_price_num = Some(1);
    cross_layer.factor_price_den = Some(2);
    refused(
        corporate_actions_batch(&[raw, cross_layer]).map(|_| ()),
        "rows[1].supersedes",
    );
}

/// A split factor row without the parent ratio cannot be audited: the exactness
/// check has nothing to compare against and any factor would pass.
#[test]
fn a_split_factor_row_must_carry_its_parent_ratio() {
    let value = split_factor();

    let mut row = action_row(&value);
    row.ratio_num = None;
    row.ratio_den = None;
    refused(validate_corporate_action_row(&row), "ratio_num");

    // A non-split factor (a merger under a frozen policy) has no ratio rule.
    let mut row = action_row(&value);
    row.action_kind = "MERGER";
    row.ratio_num = None;
    row.ratio_den = None;
    validate_corporate_action_row(&row).expect("only split factors are ratio-derived");
}

/// A partition path claims what is inside it. Nothing else re-derives the market
/// or the year from the rows, so a mis-addressed commit would hide them in a
/// directory that market's reader never opens.
#[test]
fn rows_must_belong_to_the_partition_they_are_committed_to() {
    let fundamentals = fundamentals_batch(&[fundamentals_row(&dart())]).expect("valid");
    validate_partition(
        "fundamentals",
        "market=KR/period=2025",
        std::slice::from_ref(&fundamentals),
    )
    .expect("KR fact, fiscal year 2025");
    for wrong in [
        "market=US/period=2025",
        "market=KR/period=2026",
        "market=GLOBAL/period=2025",
    ] {
        assert!(
            validate_partition("fundamentals", wrong, std::slice::from_ref(&fundamentals)).is_err(),
            "{wrong}"
        );
    }

    let sec_value = sec();
    let digest = digest_of(&sec_value);
    // The fixture's source id is not a path word; an events row is filed under
    // its source family (DAT-24c), so the partition test names a filed source.
    let mut filed = event_row(&sec_value, &digest);
    filed.source_id = "sec_edgar";
    let events = events_batch(&[filed]).expect("valid");
    validate_partition(
        "events",
        "market=US/source=sec_edgar/period=2026",
        std::slice::from_ref(&events),
    )
    .expect("US event, source sec_edgar, availability year 2026");
    for wrong in [
        "market=GLOBAL/source=sec_edgar/period=2026",
        "market=US/source=massive_ca/period=2026",
        "market=US/source=sec_edgar/period=2025",
        // The retired layout (before DAT-24c) is not a partition any more.
        "market=US/period=2026",
    ] {
        assert!(
            validate_partition("events", wrong, std::slice::from_ref(&events)).is_err(),
            "{wrong}"
        );
    }
    // A source id with no path spelling has no partition at all.
    let unfiled = events_batch(&[event_row(&sec_value, &digest)]).expect("valid row");
    assert!(
        validate_partition(
            "events",
            "market=US/source=sec_edgar/period=2026",
            &[unfiled]
        )
        .is_err()
    );

    // A marketwide notice has no instrument, so it belongs to GLOBAL — and only
    // there.
    let mut notice = event_row(&sec_value, &digest);
    notice.event_id = "event:fictional-market-notice:r0";
    notice.instrument_id = None;
    notice.source_event_id = "fictional-notice-1";
    notice.source_id = "sec_edgar";
    let marketwide = events_batch(&[notice]).expect("valid");
    validate_partition(
        "events",
        "market=GLOBAL/source=sec_edgar/period=2026",
        std::slice::from_ref(&marketwide),
    )
    .expect("marketwide");
    assert!(
        validate_partition(
            "events",
            "market=US/source=sec_edgar/period=2026",
            &[marketwide]
        )
        .is_err()
    );

    // A per-kind source is filed by kind.
    let mut holding = event_row(&sec_value, &digest);
    holding.source_id = "luxalgo_mt";
    holding.event_kind = "INSTITUTIONAL_HOLDING";
    let holdings = events_batch(&[holding]).expect("valid");
    validate_partition(
        "events",
        "market=US/source=luxalgo_mt_institutional_holding/period=2026",
        std::slice::from_ref(&holdings),
    )
    .expect("per-kind family, availability year 2026");
    assert!(
        validate_partition(
            "events",
            "market=US/source=luxalgo_mt/period=2026",
            &[holdings]
        )
        .is_err()
    );

    let raw_value = split_raw();
    let actions = corporate_actions_batch(&[action_row(&raw_value)]).expect("valid");
    validate_partition(
        "corporate_actions",
        "market=US/period=2026",
        std::slice::from_ref(&actions),
    )
    .expect("ex-date year");
    assert!(validate_partition("corporate_actions", "market=US/period=2025", &[actions]).is_err());
}
