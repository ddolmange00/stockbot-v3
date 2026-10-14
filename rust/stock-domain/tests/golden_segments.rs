//! Golden: `segments.v1` row rules (one filing's segment/product breakdown).
//!
//! Each refusal is one way a filed breakdown could be written into the lake as
//! something it is not — an amount without its currency, a percentage with no
//! scale, a member that states no figure at all, a raw ticker in the identity
//! column, a date-only DART filing claimed as an exact instant, a row filed
//! under another source's or another fiscal year's partition — with the
//! accepting rows beside it: a KR DART table row (date-only, amount + the share
//! the table prints) and a US XBRL dimensional fact (acceptance instant, amount
//! only).

use sha2::{Digest, Sha256};
use stock_domain::canonical::{
    SegmentBasis, SegmentRow, SegmentScope, date32_from_iso, segments_batch, validate_partition,
    validate_segment_row, validate_segments_batch,
};
use stock_domain::error::DomainError;
use stock_domain::lake;

const ATTRS: &str = r#"{"table":"II.3 매출 현황","unit":"백만원"}"#;
/// 2026-10-03T04:00:00Z (13:00 in Seoul).
const RELEASED: i64 = 1_791_000_000_000_000_000;

fn digest(text: &str) -> Vec<u8> {
    Sha256::digest(text.as_bytes()).to_vec()
}

fn day(iso: &str) -> i32 {
    date32_from_iso(iso).expect("iso date")
}

/// A KR business-report table row: the receipt date only, the amount in KRW
/// and the share exactly as the table prints it (21.57%).
fn kr_row<'a>(digest: &'a [u8]) -> SegmentRow<'a> {
    SegmentRow {
        segment_row_id: "dart_business_tables:20260312000456:KR-000000593:dram:0",
        source_id: "dart_business_tables",
        source_revision: "dart:document:20260312000456:9f2c",
        instrument_id: "KR-000000593",
        filing_id: "20260312000456",
        form: "사업보고서",
        fiscal_kind: "FY",
        fiscal_start: day("2025-01-01"),
        fiscal_end: day("2025-12-31"),
        scope: "CONSOLIDATED",
        basis: "DISCLOSED_TABLE",
        axis: "매출 현황|부문|품목",
        member_raw: "반도체|DRAM",
        segment_name: "DRAM",
        metric_id: "매출액",
        value_raw: Some(64_351_000_000_000),
        value_scale: Some(0),
        currency: Some("KRW"),
        share_raw: Some(2157),
        share_scale: Some(2),
        available_at_ns: None,
        available_date: Some(day("2026-03-12")),
        availability_policy: "NEXT_SESSION",
        ingested_at_ns: RELEASED,
        revision: 0,
        supersedes: None,
        attrs_json: ATTRS,
        attrs_sha256: digest,
        quality: "HEALTHY",
    }
}

/// A US XBRL dimensional fact: the SEC acceptance instant and the amount only
/// — the filing states no percentage, so none is stored.
fn us_row<'a>(digest: &'a [u8]) -> SegmentRow<'a> {
    SegmentRow {
        segment_row_id: "sec_xbrl_segments:0000320193-25-000079:iphone:0",
        source_id: "sec_xbrl_segments",
        source_revision: "sec:companyfacts:0000320193:7a1e",
        instrument_id: "US-000000015",
        filing_id: "0000320193-25-000079",
        form: "10-K",
        fiscal_kind: "FY",
        fiscal_start: day("2024-09-29"),
        fiscal_end: day("2025-09-27"),
        scope: "CONSOLIDATED",
        basis: "XBRL_DIMENSION",
        axis: "srt:ProductOrServiceAxis",
        member_raw: "aapl:IPhoneMember",
        segment_name: "iPhone",
        metric_id: "us-gaap:RevenueFromContractWithCustomerExcludingAssessedTax",
        value_raw: Some(209_586_000_000),
        value_scale: Some(0),
        currency: Some("USD"),
        share_raw: None,
        share_scale: None,
        available_at_ns: Some(RELEASED - 3_600_000_000_000),
        available_date: None,
        availability_policy: "EXACT",
        ingested_at_ns: RELEASED + 5_000_000_000,
        revision: 0,
        supersedes: None,
        attrs_json: ATTRS,
        attrs_sha256: digest,
        quality: "HEALTHY",
    }
}

fn field_of(err: DomainError) -> String {
    match err {
        DomainError::InvalidField { field, .. } => field,
        other => panic!("expected an InvalidField refusal, got {other:?}"),
    }
}

#[test]
fn the_scope_and_basis_vocabularies_are_closed() {
    assert_eq!(
        SegmentScope::ALL.map(SegmentScope::code),
        ["CONSOLIDATED", "SEPARATE"]
    );
    assert_eq!(
        SegmentBasis::ALL.map(SegmentBasis::code),
        [
            "XBRL_DIMENSION",
            "DISCLOSED_TABLE",
            "OPERATING_SEGMENT_NOTE"
        ]
    );
}

#[test]
fn a_dart_table_row_is_accepted_date_only_with_its_stated_share() {
    let sha = digest(ATTRS);
    let row = kr_row(&sha);
    validate_segment_row(&row).expect("a KR table row: amount, currency and printed share");
    let batch = segments_batch(&[row]).expect("one row");
    validate_partition(
        "segments",
        "source=dart_business_tables/period=2025",
        &[batch],
    )
    .expect("its own source and fiscal year");
}

#[test]
fn an_xbrl_fact_is_accepted_at_its_acceptance_instant_without_a_share() {
    let sha = digest(ATTRS);
    let row = us_row(&sha);
    validate_segment_row(&row).expect("a US dimensional fact: amount only, exact instant");
    let batch = segments_batch(&[row]).expect("one row");
    validate_partition("segments", "source=sec_xbrl_segments/period=2025", &[batch])
        .expect("its own source and fiscal year");
}

/// A share-only row (the table prints a percentage but no amount) is a figure
/// too, and states no currency.
#[test]
fn a_share_only_row_is_accepted_without_a_currency() {
    let sha = digest(ATTRS);
    let row = SegmentRow {
        value_raw: None,
        value_scale: None,
        currency: None,
        ..kr_row(&sha)
    };
    validate_segment_row(&row).expect("the printed share alone");
}

#[test]
fn refusals_name_the_offending_column() {
    let sha = digest(ATTRS);
    let base = kr_row(&sha);
    let wrong_digest = digest("{}");
    let cases: Vec<(SegmentRow<'_>, &str)> = vec![
        (
            SegmentRow {
                segment_row_id: " ",
                ..base.clone()
            },
            "segment_row_id",
        ),
        (
            SegmentRow {
                source_id: "Dart-Tables",
                ..base.clone()
            },
            "source_id",
        ),
        (
            SegmentRow {
                source_revision: "",
                ..base.clone()
            },
            "source_revision",
        ),
        (
            SegmentRow {
                instrument_id: "005930",
                ..base.clone()
            },
            "instrument_id",
        ),
        (
            SegmentRow {
                filing_id: " ",
                ..base.clone()
            },
            "filing_id",
        ),
        (
            SegmentRow {
                form: "",
                ..base.clone()
            },
            "form",
        ),
        (
            SegmentRow {
                fiscal_kind: "YEAR",
                ..base.clone()
            },
            "fiscal_kind",
        ),
        (
            SegmentRow {
                fiscal_start: day("2026-01-01"),
                ..base.clone()
            },
            "fiscal_start",
        ),
        (
            SegmentRow {
                scope: "COMBINED",
                ..base.clone()
            },
            "scope",
        ),
        (
            SegmentRow {
                basis: "TABLE",
                ..base.clone()
            },
            "basis",
        ),
        (
            SegmentRow {
                axis: "",
                ..base.clone()
            },
            "axis",
        ),
        (
            SegmentRow {
                member_raw: " ",
                ..base.clone()
            },
            "member_raw",
        ),
        (
            SegmentRow {
                segment_name: "",
                ..base.clone()
            },
            "segment_name",
        ),
        (
            SegmentRow {
                metric_id: "",
                ..base.clone()
            },
            "metric_id",
        ),
        (
            SegmentRow {
                value_scale: None,
                ..base.clone()
            },
            "value_scale",
        ),
        (
            SegmentRow {
                currency: None,
                ..base.clone()
            },
            "currency",
        ),
        (
            SegmentRow {
                currency: Some("krw"),
                ..base.clone()
            },
            "currency",
        ),
        (
            SegmentRow {
                value_raw: None,
                value_scale: None,
                ..base.clone()
            },
            "currency",
        ),
        (
            SegmentRow {
                share_scale: None,
                ..base.clone()
            },
            "share_scale",
        ),
        (
            SegmentRow {
                value_raw: None,
                value_scale: None,
                currency: None,
                share_raw: None,
                share_scale: None,
                ..base.clone()
            },
            "value_raw",
        ),
        (
            SegmentRow {
                attrs_sha256: &wrong_digest,
                ..base.clone()
            },
            "attrs_sha256",
        ),
        (
            SegmentRow {
                quality: "FINE",
                ..base.clone()
            },
            "quality",
        ),
        (
            SegmentRow {
                availability_policy: "EXACT",
                ..base.clone()
            },
            "availability_policy",
        ),
        (
            SegmentRow {
                available_date: Some(day("2026-10-05")),
                ..base.clone()
            },
            "available_date",
        ),
        (
            SegmentRow {
                revision: 1,
                supersedes: None,
                ..base.clone()
            },
            "supersedes",
        ),
    ];
    for (row, column) in cases {
        let err = validate_segment_row(&row).expect_err(column);
        assert_eq!(field_of(err), column);
    }
}

#[test]
fn one_member_figure_has_one_row_per_revision_and_lineage_is_one_step() {
    let sha = digest(ATTRS);
    let first = kr_row(&sha);
    // An amended report restates the figure under a new filing id: the same
    // logical row, the next revision.
    let restated = SegmentRow {
        segment_row_id: "dart_business_tables:20260401000789:KR-000000593:dram:1",
        filing_id: "20260401000789",
        value_raw: Some(64_400_000_000_000),
        available_date: Some(day("2026-04-01")),
        revision: 1,
        supersedes: Some(first.segment_row_id),
        ..kr_row(&sha)
    };
    let both = segments_batch(&[first.clone(), restated.clone()]).expect("a restatement in order");
    validate_segments_batch(&both).expect("valid lineage");

    // The parent-only statement of the same member is another logical row.
    let separate = SegmentRow {
        segment_row_id: "dart_business_tables:20260312000456:KR-000000593:dram:separate:0",
        scope: "SEPARATE",
        ..kr_row(&sha)
    };
    segments_batch(&[first.clone(), separate]).expect("consolidated and separate side by side");

    let twin = SegmentRow {
        segment_row_id: "dart_business_tables:other:0",
        ..kr_row(&sha)
    };
    let batch_err = segments_batch(&[first.clone(), twin]).expect_err("two rows, one revision");
    assert!(field_of(batch_err).ends_with("revision"));

    let other_member = SegmentRow {
        member_raw: "반도체|NAND",
        ..restated.clone()
    };
    let err = segments_batch(&[first.clone(), other_member]).expect_err("another member");
    assert!(field_of(err).ends_with("supersedes"));

    let skipped = SegmentRow {
        segment_row_id: "dart_business_tables:20260401000789:KR-000000593:dram:2",
        revision: 2,
        ..restated
    };
    let err = segments_batch(&[first, skipped]).expect_err("revision 2 over 0");
    assert!(field_of(err).ends_with("supersedes"));
}

#[test]
fn partitions_are_keyed_by_source_and_the_fiscal_end_year() {
    assert_eq!(
        lake::segments_partition("dart_business_tables", "2025-12-31").expect("day"),
        "lake/canonical/segments/source=dart_business_tables/period=2025"
    );
    assert_eq!(
        lake::segments_partition("sec_xbrl_segments", "2026-03-31").expect("day"),
        "lake/canonical/segments/source=sec_xbrl_segments/period=2026"
    );
    assert_eq!(
        lake::segments_partition_segment("sec_xbrl_segments", 2025).expect("year"),
        "source=sec_xbrl_segments/period=2025"
    );
    assert!(lake::segments_partition("Bad-Source", "2025-12-31").is_err());
    for bad in ["2025", "2025-12", "2025-02-30", "2025/12/31"] {
        assert!(
            lake::segments_partition("dart_business_tables", bad).is_err(),
            "{bad}"
        );
    }

    let sha = digest(ATTRS);
    let batch = segments_batch(&[kr_row(&sha)]).expect("one row");
    for wrong in [
        "source=dart_business_tables/period=2026",
        "source=sec_xbrl_segments/period=2025",
        "market=KR/period=2025",
    ] {
        let err =
            validate_partition("segments", wrong, std::slice::from_ref(&batch)).expect_err(wrong);
        assert!(field_of(err).ends_with("fiscal_end"), "{wrong}");
    }
}
