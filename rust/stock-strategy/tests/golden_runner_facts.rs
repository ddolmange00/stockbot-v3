//! Golden: the runner's display facts (`runner_sector_rs.v1`, `runner_structure_zone.v1`,
//! `runtime.sqlite` generation 17) — a published section reads back as the very sector reading
//! a grade of its session carries, its member rows follow the section's own lookup, each
//! document refuses what its table refuses, and the vocabulary is the DDL's.

use std::collections::BTreeMap;

use stock_data::sector_rs::{SectorMemberReturn, SectorRsLookup, SectorRsParams};
use stock_domain::numeric::Fixed;
use stock_strategy::candidate_grade::{SectorReading, sector_reading_of};
use stock_strategy::runner_facts::{
    MemberReading, RUNNER_SECTOR_RS_SCHEMA, RUNNER_STRUCTURE_ZONE_SCHEMA, RunnerSectorRsDoc,
    RunnerZoneDoc, SectionBasis, SectionParams, SectionStatus, SectorMemberRow, SectorRow,
    WHY_SECTOR_BELOW_FLOOR, ZONES_CAPABILITY, ZoneBand, member_rows,
};

const T0: i64 = 1_759_500_000_000_000_000;

/// Three ranked sectors and one below the member floor; caps and returns as the section reads.
fn members() -> Vec<SectorMemberReturn> {
    vec![
        SectorMemberReturn::new("KR:005930", "전기·전자", 4.0e14, 6.0),
        SectorMemberReturn::new("KR:000660", "전기·전자", 1.2e14, 9.5),
        SectorMemberReturn::new("KR:009150", "전기·전자", 1.5e13, 2.0),
        SectorMemberReturn::new("KR:005380", "운송장비", 5.0e13, -1.5),
        SectorMemberReturn::new("KR:000270", "운송장비", 4.0e13, 0.5),
        SectorMemberReturn::new("KR:012330", "운송장비", 2.0e13, -3.0),
        SectorMemberReturn::new("KR:105560", "금융", 3.0e13, 1.0),
        SectorMemberReturn::new("KR:055550", "금융", 2.5e13, 2.5),
        SectorMemberReturn::new("KR:086790", "금융", 2.0e13, 0.0),
        SectorMemberReturn::new("KR:051910", "화학", 3.0e13, 4.0),
        SectorMemberReturn::new("KR:011170", "화학", 1.0e13, -2.0),
    ]
}

fn left_out() -> BTreeMap<String, &'static str> {
    BTreeMap::from([
        ("KR:035720".to_owned(), "시총 없음"),
        ("KR:035420".to_owned(), "섹터 분류 없음"),
    ])
}

fn section(market: &str) -> (RunnerSectorRsDoc, SectorRsLookup) {
    let members = members();
    let lookup = SectorRsLookup::new(&members, SectorRsParams::default());
    let us = market == "US";
    let doc = RunnerSectorRsDoc {
        schema: RUNNER_SECTOR_RS_SCHEMA.to_owned(),
        market: market.to_owned(),
        status: SectionStatus::Built,
        basis: SectionBasis::BenchmarkSession,
        why: None,
        as_of_ns: T0,
        computed_at_ns: T0 + 3_600_000_000_000,
        published_at_ns: T0 + 3_660_000_000_000,
        params: SectionParams::of(SectorRsParams::default(), 21),
        universe: 20,
        with_bar: members.len() + left_out().len(),
        members: members.len(),
        left_out: left_out().len(),
        sectors: lookup
            .sector_signals()
            .iter()
            .map(|signal| SectorRow::of(signal, members.len(), us))
            .collect(),
    };
    (doc, lookup)
}

#[test]
fn a_published_section_reads_back_as_the_grade_reads_it() {
    for market in ["KR", "US"] {
        let (doc, lookup) = section(market);
        doc.validate()
            .expect("a section as the grade book holds it");
        assert_eq!(
            doc.sectors.len(),
            3,
            "화학 has two members, under the floor of three"
        );
        // Every member whose sector is ranked: the reading the grade derives from the
        // section's own row is the one the published row gives back.
        for member in members() {
            let Some(signal) = lookup.get_sector_rs(&member.symbol) else {
                assert_eq!(member.sector, "화학");
                assert!(doc.reading(&member.sector).is_none());
                continue;
            };
            let grade = sector_reading_of(signal, members().len(), market == "US");
            assert_eq!(
                doc.reading(&member.sector),
                Some(grade.clone()),
                "{market} {}",
                member.symbol
            );
            // And through a JSON round trip, as the desk and the runner's tests read it.
            let back: RunnerSectorRsDoc =
                serde_json::from_str(&serde_json::to_string(&doc).unwrap()).unwrap();
            assert_eq!(back.reading(&member.sector), Some(grade));
        }
    }
    // The KR floor ranks from two sectors, the US one from three: three ranked sectors give
    // both a percentile.
    let (kr, _) = section("KR");
    assert_eq!(kr.sectors[0].pctile, Some(100.0));
    assert_eq!(kr.sectors[2].pctile, Some(0.0));
}

#[test]
fn the_section_document_is_the_table_s_json_authority() {
    let (doc, _) = section("KR");
    let json = serde_json::to_value(&doc).unwrap();
    let keys: Vec<&str> = json
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(
        keys,
        [
            "as_of_ns",
            "basis",
            "computed_at_ns",
            "left_out",
            "market",
            "members",
            "params",
            "published_at_ns",
            "schema",
            "sectors",
            "status",
            "universe",
            "why",
            "with_bar"
        ]
    );
    assert_eq!(json["status"], "BUILT");
    assert_eq!(json["basis"], "BENCHMARK_SESSION");
    assert_eq!(
        serde_json::to_value(SectionBasis::GradeLastHeld).unwrap(),
        "GRADE_LAST_HELD"
    );
    assert!(json["why"].is_null());
    let row: Vec<&str> = json["sectors"][0]
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(
        row,
        [
            "cap_weighted_return_pct",
            "is_lagging",
            "is_leading",
            "market_return_pct",
            "member_count",
            "n_sectors",
            "pctile",
            "rank",
            "rs_pct",
            "sector"
        ]
    );
    assert_eq!(
        serde_json::from_value::<RunnerSectorRsDoc>(json).unwrap(),
        doc
    );
}

#[test]
fn a_section_refuses_what_its_table_refuses() {
    let (built, _) = section("KR");
    let no_map = RunnerSectorRsDoc {
        status: SectionStatus::NoMap,
        why: Some("섹터 소속 스냅샷 없음(이 시각에 알 수 있는 분류 없음)".to_owned()),
        members: 0,
        left_out: 0,
        sectors: Vec::new(),
        ..built.clone()
    };
    no_map.validate().expect("a NO_MAP section with why");
    let cases: Vec<(RunnerSectorRsDoc, &str)> = vec![
        (
            RunnerSectorRsDoc {
                why: None,
                ..no_map.clone()
            },
            "says why",
        ),
        (
            RunnerSectorRsDoc {
                sectors: built.sectors.clone(),
                ..no_map.clone()
            },
            "ranks nothing",
        ),
        (
            RunnerSectorRsDoc {
                why: Some("x".into()),
                ..built.clone()
            },
            "no why",
        ),
        (
            RunnerSectorRsDoc {
                computed_at_ns: T0 - 1,
                ..built.clone()
            },
            "as_of <= computed_at",
        ),
        (
            RunnerSectorRsDoc {
                published_at_ns: built.computed_at_ns - 1,
                ..built.clone()
            },
            "computed_at <= published_at",
        ),
        (
            RunnerSectorRsDoc {
                left_out: 0,
                ..built.clone()
            },
            "a member or left out",
        ),
        (
            RunnerSectorRsDoc {
                universe: 1,
                ..built.clone()
            },
            "than the universe",
        ),
        (
            RunnerSectorRsDoc {
                market: "JP".into(),
                ..built.clone()
            },
            "KR or US",
        ),
        (
            RunnerSectorRsDoc {
                schema: "runner_sector_rs.v2".into(),
                ..built.clone()
            },
            "schema",
        ),
    ];
    for (doc, fragment) in cases {
        let refused = doc.validate().expect_err(fragment);
        assert!(refused.contains(fragment), "{fragment}: {refused}");
    }
    let mut swapped = built.clone();
    swapped.sectors.swap(0, 1);
    assert!(swapped.validate().unwrap_err().contains("ranks 1..=n"));
    let mut tampered = built.clone();
    tampered.sectors[1].pctile = Some(51.0);
    assert!(
        tampered
            .validate()
            .unwrap_err()
            .contains("percentile is the grade's")
    );
    let mut both = built;
    both.sectors[0].is_lagging = true;
    assert!(
        both.validate()
            .unwrap_err()
            .contains("both leading and lagging")
    );
}

#[test]
fn member_rows_follow_the_section_s_lookup() {
    let (doc, _) = section("KR");
    let mut members = members();
    // A repeated member keeps its last row, as the lookup does; a non-finite figure is absent.
    members.push(SectorMemberReturn::new(
        "KR:009150",
        "전기·전자",
        f64::NAN,
        2.0,
    ));
    let rows = member_rows(&members, &left_out());
    assert_eq!(
        rows.len(),
        13,
        "one row per instrument, members and left out"
    );
    assert!(
        rows.windows(2)
            .all(|w| w[0].instrument_id < w[1].instrument_id)
    );
    for row in &rows {
        row.validate().expect("a row the table takes");
    }
    let by_id = |id: &str| rows.iter().find(|row| row.instrument_id == id).unwrap();
    assert_eq!(by_id("KR:009150").market_cap, None);
    assert_eq!(by_id("KR:009150").return_pct, Some(2.0));
    assert_eq!(by_id("KR:035720").left_out.as_deref(), Some("시총 없음"));
    assert_eq!(by_id("KR:035720").sector, None);
    // What a row makes of its instrument in the section.
    match doc.member_reading(by_id("KR:005930")) {
        MemberReading::Rated(row) => assert_eq!(row.sector, "전기·전자"),
        other => panic!("a ranked sector, got {other:?}"),
    }
    assert_eq!(
        doc.member_reading(by_id("KR:051910")),
        MemberReading::Unranked(WHY_SECTOR_BELOW_FLOOR)
    );
    assert_eq!(
        doc.member_reading(by_id("KR:035420")),
        MemberReading::Unranked("섹터 분류 없음")
    );
    // The member rule.
    let bad = [
        SectorMemberRow {
            instrument_id: "KR:1".into(),
            sector: Some("화학".into()),
            return_pct: None,
            market_cap: None,
            left_out: Some("시총 없음".into()),
        },
        SectorMemberRow {
            instrument_id: "KR:2".into(),
            sector: None,
            return_pct: Some(1.0),
            market_cap: None,
            left_out: Some("시총 없음".into()),
        },
        SectorMemberRow {
            instrument_id: "KR:3".into(),
            sector: Some("화학".into()),
            return_pct: Some(f64::INFINITY),
            market_cap: None,
            left_out: None,
        },
    ];
    for row in bad {
        assert!(row.validate().is_err(), "{row:?}");
    }
}

fn price(raw: i64) -> Fixed {
    Fixed::new(raw, 0).unwrap()
}

fn zone_doc(zone: Option<ZoneBand>) -> RunnerZoneDoc {
    RunnerZoneDoc {
        schema: RUNNER_STRUCTURE_ZONE_SCHEMA.to_owned(),
        capability: ZONES_CAPABILITY.to_owned(),
        instrument_id: "KR:005930".to_owned(),
        market: "KR".to_owned(),
        route: "kr.structure.zones".to_owned(),
        provider: "DERIVED".to_owned(),
        occurred_at_ns: T0,
        available_at_ns: T0 + 1,
        ingested_at_ns: T0 + 2,
        revision: 0,
        quality: "HEALTHY".to_owned(),
        anchor: Some(price(71_500)),
        zone,
        published_at_ns: T0 + 3,
    }
}

#[test]
fn a_zone_document_is_its_fact() {
    let band = ZoneBand {
        lo: price(69_000),
        hi: price(70_000),
        role: Some("SUPPORT".to_owned()),
    };
    let doc = zone_doc(Some(band.clone()));
    doc.validate().expect("a zone below the anchor");
    zone_doc(None)
        .validate()
        .expect("an anchor with no zone below it");
    let json = serde_json::to_value(&doc).unwrap();
    let keys: Vec<&str> = json
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(
        keys,
        [
            "anchor",
            "available_at_ns",
            "capability",
            "ingested_at_ns",
            "instrument_id",
            "market",
            "occurred_at_ns",
            "provider",
            "published_at_ns",
            "quality",
            "revision",
            "route",
            "schema",
            "zone"
        ]
    );
    assert_eq!(
        json["anchor"],
        serde_json::json!({"raw": 71_500, "scale": 0})
    );
    assert!(serde_json::to_value(zone_doc(None)).unwrap()["zone"].is_null());
    assert_eq!(serde_json::from_value::<RunnerZoneDoc>(json).unwrap(), doc);

    let inverted = zone_doc(Some(ZoneBand {
        lo: price(70_001),
        ..band.clone()
    }));
    assert!(inverted.validate().unwrap_err().contains("lower bound"));
    // Bounds on two scales are compared on one grid.
    let rescaled = zone_doc(Some(ZoneBand {
        hi: Fixed::new(6_950_000, 2).unwrap(),
        ..band.clone()
    }));
    rescaled.validate().expect("69 000 <= 69 500.00");
    let backwards = RunnerZoneDoc {
        ingested_at_ns: T0,
        ..zone_doc(None)
    };
    assert!(
        backwards
            .validate()
            .unwrap_err()
            .contains("occurred <= available")
    );
    let other = RunnerZoneDoc {
        capability: "STRUCTURE.BREAKOUT".into(),
        ..zone_doc(None)
    };
    assert!(other.validate().is_err());
    let blank_role = zone_doc(Some(ZoneBand {
        role: Some(String::new()),
        ..band.clone()
    }));
    assert!(blank_role.validate().unwrap_err().contains("role"));
    // A provider-fed fact may carry the band alone: published as it is.
    let band_only = RunnerZoneDoc {
        anchor: None,
        ..zone_doc(Some(ZoneBand { role: None, ..band }))
    };
    band_only.validate().expect("the band alone is a fact");
    assert!(serde_json::to_value(&band_only).unwrap()["anchor"].is_null());
    let empty = RunnerZoneDoc {
        anchor: None,
        ..zone_doc(None)
    };
    assert!(empty.validate().unwrap_err().contains("at least"));
}

#[test]
fn the_vocabulary_is_the_ddl_s() {
    let ddl = include_str!("../../stock-domain/migrations/runner_facts.sql");
    for status in [SectionStatus::Built, SectionStatus::NoMap] {
        let code = serde_json::to_value(status).unwrap();
        assert!(
            ddl.contains(&format!("'{}'", code.as_str().unwrap())),
            "{code}"
        );
    }
    assert!(ddl.contains("status IN ('BUILT', 'NO_MAP')"));
    assert!(ddl.contains(&format!(
        "'{RUNNER_SECTOR_RS_SCHEMA}' IS json_extract(map_json, '$.schema')"
    )));
    assert!(ddl.contains(&format!(
        "'{RUNNER_STRUCTURE_ZONE_SCHEMA}' IS json_extract(zone_json, '$.schema')"
    )));
    assert!(ddl.contains(&format!(
        "'{ZONES_CAPABILITY}' IS json_extract(zone_json, '$.capability')"
    )));
    // A Rated reading is what the section gives; nothing here invents an Unranked one.
    let (doc, _) = section("KR");
    assert!(matches!(
        doc.reading("전기·전자"),
        Some(SectorReading::Rated { .. })
    ));
}
