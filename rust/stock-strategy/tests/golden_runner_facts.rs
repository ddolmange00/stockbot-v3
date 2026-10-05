//! Golden: the runner's display facts (`runner_sector_rs.v1`, `runner_structure_zone.v1`,
//! `runner_session_floor.v1`, `runtime.sqlite` generation 17) — a published section reads back
//! as the very sector reading a grade of its session carries, its member rows follow the
//! section's own lookup, a session floor is the very X-1 floor the session's inputs carry, each
//! document refuses what its table refuses, and the vocabulary is the DDL's.

use std::collections::BTreeMap;

use chrono::NaiveDate;
use stock_data::sector_rs::{SectorMemberReturn, SectorRsLookup, SectorRsParams};
use stock_domain::market::MarketId;
use stock_domain::numeric::Fixed;
use stock_strategy::candidate_grade::{SectorReading, sector_reading_of};
use stock_strategy::runner_facts::{
    FloorStatus, MemberReading, RUNNER_SECTOR_RS_SCHEMA, RUNNER_SESSION_FLOOR_SCHEMA,
    RUNNER_STRUCTURE_ZONE_SCHEMA, RunnerSectorRsDoc, RunnerSessionFloorDoc, RunnerZoneDoc,
    SectionBasis, SectionParams, SectionStatus, SectorMemberRow, SectorRow, WHY_SECTOR_BELOW_FLOOR,
    ZONES_CAPABILITY, ZoneBand, member_rows,
};
use stock_strategy::x1_floor::{X1Basis, X1Floor, X1FloorReading, X1NotReady};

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
    for status in [FloorStatus::Ready, FloorStatus::NotReady] {
        let code = serde_json::to_value(status).unwrap();
        assert!(
            ddl.contains(&format!("'{}'", code.as_str().unwrap())),
            "{code}"
        );
    }
    assert!(ddl.contains("status IN ('READY', 'NOT_READY')"));
    assert!(ddl.contains(&format!(
        "'{RUNNER_SESSION_FLOOR_SCHEMA}' IS json_extract(floor_json, '$.schema')"
    )));
    // Every document field the table mirrors is one the document has.
    let fields = serde_json::to_value(kr_floor()).unwrap();
    for field in [
        "market",
        "session",
        "instrument_id",
        "status",
        "value",
        "basis",
        "regular_share",
        "raw_quantile",
        "sample_sessions",
        "skipped_sessions",
        "as_of_ns",
        "computed_at_ns",
        "published_at_ns",
        "why",
    ] {
        assert!(
            ddl.contains(&format!("json_extract(floor_json, '$.{field}')"))
                || ddl.contains(&format!("json_type(floor_json, '$.{field}')")),
            "the DDL reads {field}"
        );
        assert!(fields.get(field).is_some(), "the document has {field}");
    }
    // A Rated reading is what the section gives; nothing here invents an Unranked one.
    let (doc, _) = section("KR");
    assert!(matches!(
        doc.reading("전기·전자"),
        Some(SectorReading::Rated { .. })
    ));
}

// ── session floors ──────────────────────────────────────────────────────────

fn date(text: &str) -> NaiveDate {
    text.parse().expect("date")
}

/// The session 2026-10-05 opens at `T0` (as of), the runner sets its inputs a
/// second later.
const OPEN: i64 = T0;
const SET: i64 = T0 + 1_000_000_000;

/// KR's set floor for 2026-10-05: the clamped-in cohort quantile over 14
/// cross-sections ending at the October anchor.
fn kr_reading() -> X1Floor {
    X1Floor::Ready(X1FloorReading {
        value: 2_480_000_000.0,
        basis: X1Basis::RegularQuantileRecalibrated,
        raw_quantile: Some(2_480_000_000.0),
        regular_share: None,
        sample_sessions: 14,
        sample_first: Some(date("2026-09-10")),
        sample_last: Some(date("2026-10-02")),
        skipped_sessions: 1,
    })
}

fn kr_floor() -> RunnerSessionFloorDoc {
    RunnerSessionFloorDoc::of(
        MarketId::Kr,
        date("2026-10-05"),
        None,
        &kr_reading(),
        Some(date("2026-10-01")),
        OPEN,
        SET,
    )
}

/// NVDA's set floor: $10M × its 0.43 median regular volume share.
fn us_floor() -> RunnerSessionFloorDoc {
    let reading = X1Floor::Ready(X1FloorReading {
        value: 4_300_000.0,
        basis: X1Basis::RegularVolumeShareOfThreshold,
        raw_quantile: None,
        regular_share: Some(0.43),
        sample_sessions: 20,
        sample_first: Some(date("2026-09-08")),
        sample_last: Some(date("2026-10-03")),
        skipped_sessions: 0,
    });
    RunnerSessionFloorDoc::of(
        MarketId::Us,
        date("2026-10-05"),
        Some("US:NVDA"),
        &reading,
        None,
        OPEN,
        SET,
    )
}

#[test]
fn a_session_floor_is_the_floor_the_session_s_inputs_carry() {
    let kr = kr_floor();
    assert_eq!(kr.validate(), Ok(()));
    assert_eq!(
        (
            kr.schema.as_str(),
            kr.market.as_str(),
            kr.instrument_id.as_deref()
        ),
        (RUNNER_SESSION_FLOOR_SCHEMA, "KR", None)
    );
    assert_eq!(kr.status, FloorStatus::Ready);
    assert_eq!(kr.value, Some(2_480_000_000.0));
    assert_eq!(kr.basis.as_deref(), Some("regular_quantile_recalibrated"));
    assert_eq!((kr.sample_sessions, kr.skipped_sessions), (14, 1));
    assert_eq!(kr.anchor, Some(date("2026-10-01")));
    // Published at its setting until a publisher stamps its own instant.
    assert_eq!(
        (kr.as_of_ns, kr.computed_at_ns, kr.published_at_ns),
        (OPEN, SET, SET)
    );

    let us = us_floor();
    assert_eq!(us.validate(), Ok(()));
    assert_eq!(us.instrument_id.as_deref(), Some("US:NVDA"));
    assert_eq!(us.regular_share, Some(0.43));
    assert_eq!(
        us.basis.as_deref(),
        Some("regular_volume_share_of_threshold")
    );

    // Not set: why, with what was read, and no figure.
    let unset = RunnerSessionFloorDoc::of(
        MarketId::Us,
        date("2026-10-05"),
        Some("US:AAPL"),
        &X1Floor::NotReady(X1NotReady {
            reason: "9 usable sessions of the regular share, fewer than 10 (2 skipped)".to_owned(),
            sample_sessions: 9,
            skipped_sessions: 2,
        }),
        None,
        OPEN,
        SET,
    );
    assert_eq!(unset.validate(), Ok(()));
    assert_eq!(unset.status, FloorStatus::NotReady);
    assert_eq!((unset.value, unset.basis.as_deref()), (None, None));
    assert_eq!((unset.sample_sessions, unset.skipped_sessions), (9, 2));
    assert!(unset.why.as_deref().unwrap().contains("fewer than 10"));

    // The table's JSON authority: it reads back as itself, the session as the
    // exchange's date.
    for doc in [kr, us, unset] {
        let text = serde_json::to_string(&doc).unwrap();
        let back: RunnerSessionFloorDoc = serde_json::from_str(&text).unwrap();
        assert_eq!(back, doc);
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&text).unwrap()["session"],
            "2026-10-05"
        );
    }
}

#[test]
fn a_session_floor_refuses_what_its_table_refuses() {
    let refuses = |doc: RunnerSessionFloorDoc, fragment: &str| {
        let error = doc.validate().expect_err(fragment);
        assert!(error.contains(fragment), "{error} ∌ {fragment}");
    };
    refuses(
        RunnerSessionFloorDoc {
            schema: "runner_session_floor.v0".to_owned(),
            ..kr_floor()
        },
        "schema",
    );
    refuses(
        RunnerSessionFloorDoc {
            instrument_id: Some("KR:005930".to_owned()),
            ..kr_floor()
        },
        "KR one per session",
    );
    refuses(
        RunnerSessionFloorDoc {
            instrument_id: None,
            ..us_floor()
        },
        "US one per instrument",
    );
    refuses(
        RunnerSessionFloorDoc {
            anchor: Some(date("2026-10-01")),
            ..us_floor()
        },
        "anchor",
    );
    refuses(
        RunnerSessionFloorDoc {
            computed_at_ns: OPEN - 1,
            ..kr_floor()
        },
        "as_of <= computed_at",
    );
    refuses(
        RunnerSessionFloorDoc {
            published_at_ns: SET - 1,
            ..kr_floor()
        },
        "computed_at <= published_at",
    );
    refuses(
        RunnerSessionFloorDoc {
            why: Some("x".to_owned()),
            ..kr_floor()
        },
        "a set floor has no why",
    );
    for value in [None, Some(0.0), Some(f64::NAN), Some(f64::INFINITY)] {
        refuses(
            RunnerSessionFloorDoc {
                value,
                ..kr_floor()
            },
            "positive and finite",
        );
    }
    refuses(
        RunnerSessionFloorDoc {
            basis: Some("regular_volume_share_of_threshold".to_owned()),
            ..kr_floor()
        },
        "its market's basis",
    );
    refuses(
        RunnerSessionFloorDoc {
            basis: Some("regular_quantile_recalibrated".to_owned()),
            ..us_floor()
        },
        "its market's basis",
    );
    refuses(
        RunnerSessionFloorDoc {
            regular_share: Some(1.2),
            ..us_floor()
        },
        "share in (0, 1]",
    );
    refuses(
        RunnerSessionFloorDoc {
            regular_share: Some(0.4),
            ..kr_floor()
        },
        "KR its quantile",
    );
    refuses(
        RunnerSessionFloorDoc {
            sample_first: Some(date("2026-10-03")),
            ..kr_floor()
        },
        "the sessions it read",
    );
    let unset = || RunnerSessionFloorDoc {
        status: FloorStatus::NotReady,
        value: None,
        basis: None,
        raw_quantile: None,
        sample_first: None,
        sample_last: None,
        why: Some("fewer than 10 usable cross-sections".to_owned()),
        ..kr_floor()
    };
    assert_eq!(unset().validate(), Ok(()));
    refuses(
        RunnerSessionFloorDoc {
            why: None,
            ..unset()
        },
        "says why",
    );
    refuses(
        RunnerSessionFloorDoc {
            value: Some(2.0e9),
            ..unset()
        },
        "carries no figure",
    );
}
