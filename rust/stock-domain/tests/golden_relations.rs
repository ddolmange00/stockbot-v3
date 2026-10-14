//! Golden: `relations.v1` row rules (DAT-24 → DAT-19~21 sources).
//!
//! Each refusal is one way a published relationship could be written into the
//! lake as something it is not — a seventh relation kind invented at an
//! adapter, a bare identifier that silently merges two numbering systems, a raw
//! ticker in the instrument column, a projection whose digest does not match,
//! a date-only availability that names no market, an edge filed under another
//! source's or another year's partition, a quarterly source's edge filed under
//! a year or under a quarter its report date is after — with the accepting row
//! beside it.

use sha2::{Digest, Sha256};
use stock_domain::canonical::{
    RelationKind, RelationRow, date32_from_iso, relation_period_end, relation_period_year,
    relations_batch, validate_partition, validate_relation_row, validate_relations_batch,
};
use stock_domain::error::DomainError;
use stock_domain::lake;

const ATTRS: &str = r#"{"filing_accession":"0000320193-25-000079","related_name":"Hon Hai"}"#;
/// 2026-10-03T00:00:00Z.
const RELEASED: i64 = 1_791_000_000_000_000_000;

fn digest(text: &str) -> Vec<u8> {
    Sha256::digest(text.as_bytes()).to_vec()
}

fn edge<'a>(digest: &'a [u8]) -> RelationRow<'a> {
    RelationRow {
        edge_id: "sampoq_sc:0000320193-25-000079:3:0",
        source_id: "sampoq_sc",
        source_edge_id: "0000320193-25-000079:3",
        relation_kind: "SUPPLIER",
        source_relation_kind: Some("supplier"),
        src_node: "cik:0000320193",
        src_instrument_id: Some("US-000000015"),
        dst_node: "name:Hon Hai",
        dst_instrument_id: None,
        period: "2025-10-31",
        weight_raw: None,
        weight_scale: None,
        occurred_at_ns: None,
        available_at_ns: Some(RELEASED),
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
fn the_six_kinds_are_the_profile_vocabulary() {
    assert_eq!(
        RelationKind::ALL.map(RelationKind::code),
        [
            "CUSTOMER",
            "SUPPLIER",
            "PARTNER",
            "COMPETITOR",
            "STAKE",
            "OTHER"
        ]
    );
}

#[test]
fn a_published_edge_is_accepted_with_an_unresolved_counterparty() {
    let sha = digest(ATTRS);
    let row = edge(&sha);
    validate_relation_row(&row).expect("a disclosed supplier with an unlisted counterparty");
    let batch = relations_batch(&[row]).expect("one edge");
    validate_partition("relations", "source=sampoq_sc/period=2025", &[batch])
        .expect("its own source and year");
}

#[test]
fn an_exact_weight_and_a_text_network_node_pair_are_accepted() {
    let sha = digest("{}");
    let row = RelationRow {
        edge_id: "hp_tnic3:2023:001690:012141:0",
        source_id: "hp_tnic3",
        source_edge_id: "2023:001690:012141",
        relation_kind: "COMPETITOR",
        source_relation_kind: Some("TNIC3"),
        src_node: "gvkey:001690",
        src_instrument_id: None,
        dst_node: "gvkey:012141",
        dst_instrument_id: None,
        period: "2023",
        weight_raw: Some(812),
        weight_scale: Some(4),
        attrs_json: "{}",
        ..edge(&sha)
    };
    validate_relation_row(&row).expect("a scored pair of unresolved firms");
}

#[test]
fn refusals_name_the_offending_column() {
    let sha = digest(ATTRS);
    let base = edge(&sha);
    let wrong_digest = digest("{}");
    let cases: Vec<(RelationRow<'_>, &str)> = vec![
        (
            RelationRow {
                relation_kind: "VENDOR",
                ..base.clone()
            },
            "relation_kind",
        ),
        (
            RelationRow {
                dst_node: "Hon Hai",
                ..base.clone()
            },
            "dst_node",
        ),
        (
            RelationRow {
                src_node: "CIK:0000320193",
                ..base.clone()
            },
            "src_node",
        ),
        (
            RelationRow {
                src_instrument_id: Some("AAPL"),
                ..base.clone()
            },
            "src_instrument_id",
        ),
        (
            RelationRow {
                source_id: "Sampoq",
                ..base.clone()
            },
            "source_id",
        ),
        (
            RelationRow {
                attrs_sha256: &wrong_digest,
                ..base.clone()
            },
            "attrs_sha256",
        ),
        (
            RelationRow {
                period: "2025-13",
                ..base.clone()
            },
            "period",
        ),
        (
            RelationRow {
                weight_raw: Some(5),
                weight_scale: None,
                ..base.clone()
            },
            "weight_scale",
        ),
        (
            RelationRow {
                available_at_ns: Some(base.ingested_at_ns + 1),
                ..base.clone()
            },
            "available_at_ns",
        ),
        (
            RelationRow {
                revision: 1,
                supersedes: None,
                ..base.clone()
            },
            "supersedes",
        ),
    ];
    for (row, column) in cases {
        let err = validate_relation_row(&row).expect_err(column);
        assert_eq!(field_of(err), column);
    }
}

/// A date-only availability is a market's own date: an edge between two
/// unresolved nodes names no market, so it has to state an exact instant.
#[test]
fn a_date_only_edge_needs_a_resolved_node() {
    let sha = digest(ATTRS);
    let dated = RelationRow {
        available_at_ns: None,
        available_date: Some(date32_from_iso("2025-10-29").expect("iso")),
        availability_policy: "NEXT_SESSION",
        ..edge(&sha)
    };
    validate_relation_row(&dated).expect("the filer resolved: its market dates the filing");
    let orphan = RelationRow {
        src_instrument_id: None,
        ..dated
    };
    assert_eq!(
        field_of(validate_relation_row(&orphan).expect_err("no market")),
        "available_date"
    );
}

#[test]
fn one_logical_edge_has_one_row_per_revision_and_lineage_is_one_step() {
    let sha = digest(ATTRS);
    let first = edge(&sha);
    let restated = RelationRow {
        edge_id: "sampoq_sc:0000320193-25-000079:3:1",
        revision: 1,
        supersedes: Some(first.edge_id),
        ..edge(&sha)
    };
    relations_batch(&[first.clone(), restated.clone()]).expect("a restatement in order");
    let twin = RelationRow {
        edge_id: "sampoq_sc:other:0",
        ..edge(&sha)
    };
    let batch_err = relations_batch(&[first.clone(), twin]).expect_err("two rows, one revision");
    assert!(field_of(batch_err).ends_with("revision"));
    let skipped = RelationRow {
        edge_id: "sampoq_sc:0000320193-25-000079:3:2",
        revision: 2,
        supersedes: Some(first.edge_id),
        ..edge(&sha)
    };
    let err = relations_batch(&[first, skipped]).expect_err("revision 2 over 0");
    assert!(field_of(err).ends_with("supersedes"));
}

#[test]
fn a_quarterly_source_is_keyed_by_filing_quarter() {
    assert_eq!(lake::QUARTERLY_RELATION_SOURCES, ["sec_nport"]);
    assert_eq!(
        lake::relations_quarter_partition("sec_nport", 2026, 3).expect("quarter"),
        "lake/canonical/relations/source=sec_nport/period=2026q3"
    );
    assert_eq!(
        lake::relations_quarter_segment("sec_nport", 2025, 2).expect("quarter"),
        "source=sec_nport/period=2025q2"
    );
    for (year, quarter) in [(2026, 0), (2026, 5), (10_000, 1), (-1, 1)] {
        assert!(lake::relations_quarter_segment("sec_nport", year, quarter).is_err());
    }
    assert!(lake::relations_quarter_segment("hp_tnic3", 2026, 3).is_err());
    assert_eq!(
        lake::RelationsPeriod::parse("2026q3"),
        Some(lake::RelationsPeriod::Quarter {
            year: 2026,
            quarter: 3
        })
    );
    assert_eq!(
        lake::RelationsPeriod::parse("2026"),
        Some(lake::RelationsPeriod::Year(2026))
    );
    for bad in ["2026q0", "2026q5", "2026Q3", "26q3", "2026-q3", "2026q31"] {
        assert_eq!(lake::RelationsPeriod::parse(bad), None, "{bad}");
    }
    assert_eq!(lake::RelationsPeriod::Year(2026).label(), "2026");
}

#[test]
fn a_quarterly_row_is_filed_in_a_quarter_its_report_date_does_not_follow() {
    assert_eq!(
        relation_period_end("2026-06-30").expect("day"),
        (2026, 6, 30)
    );
    assert_eq!(
        relation_period_end("2026-06").expect("month"),
        (2026, 6, 31)
    );
    assert_eq!(relation_period_end("2026").expect("year"), (2026, 12, 31));
    let sha = digest(ATTRS);
    let held = RelationRow {
        edge_id: "sec_nport:301b92e1fdfb06d3266e0645:0",
        source_id: "sec_nport",
        source_edge_id: "0000101507-26-000158:175178883",
        relation_kind: "STAKE",
        source_relation_kind: Some("N-PORT holding"),
        src_node: "nport_series:S000004789",
        src_instrument_id: None,
        dst_node: "cusip:64966MQ44",
        period: "2026-06-30",
        ..edge(&sha)
    };
    let batch = relations_batch(&[held]).expect("one holding");
    for (partition, accepted) in [
        // Filed in the quarter after its report date (the usual case), or in
        // the quarter that ends on it.
        ("source=sec_nport/period=2026q3", true),
        ("source=sec_nport/period=2026q2", true),
        ("source=sec_nport/period=2027q1", true),
        // A report filed before its own date, a year partition, another source.
        ("source=sec_nport/period=2026q1", false),
        ("source=sec_nport/period=2026", false),
        ("source=sampoq_sc/period=2026q3", false),
    ] {
        assert_eq!(
            validate_partition("relations", partition, std::slice::from_ref(&batch)).is_ok(),
            accepted,
            "{partition}"
        );
    }
}

#[test]
fn partitions_are_keyed_by_source_and_the_period_year() {
    assert_eq!(
        lake::relations_partition("hp_tnic3", "2023").expect("year"),
        "lake/canonical/relations/source=hp_tnic3/period=2023"
    );
    // A quarterly source has no year partition: its edge's period does not
    // name the quarter it was filed in.
    assert!(lake::relations_partition("sec_nport", "2026-06-30").is_err());
    assert!(lake::relations_partition_segment("sec_nport", 2026).is_err());
    assert_eq!(relation_period_year("2026-06").expect("month"), 2026);
    for bad in ["26", "2026-6", "2026-02-30", "2026/06/30", "year"] {
        assert!(relation_period_year(bad).is_err(), "{bad}");
    }
    assert!(lake::relations_partition("Bad-Source", "2023").is_err());

    let sha = digest(ATTRS);
    let batch = relations_batch(&[edge(&sha)]).expect("one edge");
    validate_relations_batch(&batch).expect("valid");
    for wrong in [
        "source=sampoq_sc/period=2026",
        "source=hp_tnic3/period=2025",
        "market=US/period=2025",
    ] {
        assert!(
            validate_partition("relations", wrong, std::slice::from_ref(&batch)).is_err(),
            "{wrong} must be refused"
        );
    }
}
