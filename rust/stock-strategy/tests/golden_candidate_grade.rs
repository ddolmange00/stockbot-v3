//! `stock_data::screen` and `stock_strategy::candidate_grade` against the
//! legacy Python answers (`fixtures/candidate_grade_parity.json`, regenerated
//! by `fixtures/gen_candidate_grade_parity.py` from the real functions), and
//! the grade/source assembly against hand-built screens.

use std::collections::BTreeMap;

use serde_json::Value;
use stock_data::bar::Bar;
use stock_data::quant::candidate_grade::{Grade, GradeAxis};
use stock_data::screen::confluence::{ConfluenceZone, ScanBar};
use stock_data::screen::rs_rating::{RsRating, rs_ratings, weighted_return};
use stock_data::screen::screeners::{
    ALL_SCREENERS, KR_LIMIT_UP_MCAP_CAP, KR_THEME_TURNOVER_FLOOR, MEGA_MULTIDAY, SEPA_STAGE2,
    STARTER_SCREENERS, ScreenContext, ScreenerVerdict, TagBook, evaluate, evaluate_in, tags,
};
use stock_data::screen::trend_state::{TrendState, trend_state};
use stock_data::screen::trend_template::{TrendTemplate, TrendTemplateGrade, trend_template};
use stock_data::sector_rs::{SectorMemberReturn, SectorRsLookup, SectorRsParams, SectorRsSignal};
use stock_domain::numeric::Price;
use stock_strategy::accumulate;
use stock_strategy::candidate_grade::{
    AxisOutcome, AxisState, EngineScreen, FactorReading, ReferenceReading, RsReading, ScreenFacts,
    ScreenInputs, SectorReading, ZoneReading, grade_candidate, sector_reading_of,
};
use stock_strategy::swing_ladder::StarterGrade;

fn fixture() -> Value {
    serde_json::from_str(include_str!("fixtures/candidate_grade_parity.json")).expect("fixture")
}

/// A legacy float written as its `repr` (the generator's `_exact`), parsed
/// correctly rounded — bit for bit.
fn exact(value: &Value) -> Option<f64> {
    value.as_str().map(|text| text.parse().expect("float text"))
}

const DAY: i64 = 86_400_000_000_000;

fn bars(rows: &Value) -> Vec<Bar> {
    rows.as_array()
        .expect("rows")
        .iter()
        .enumerate()
        .map(|(i, row)| {
            let v = |k: usize| row[k].as_i64().expect("int");
            let p = |k: usize| Price::new(v(k), 0).expect("price");
            Bar::new(i as i64 * DAY, p(0), p(1), p(2), p(3), v(4)).expect("bar")
        })
        .collect()
}

#[test]
fn trend_template_and_state_reproduce_the_legacy() {
    let fixture = fixture();
    let cases = fixture["series"].as_array().expect("series");
    assert!(cases.len() >= 10);
    for case in cases {
        let name = case["name"].as_str().expect("name");
        let d1 = bars(&case["bars"]);
        let ours = trend_template(&d1).expect("template");
        match case["trend_template"].as_object() {
            None => assert_eq!(ours, None, "{name}"),
            Some(theirs) => {
                let ours = ours.expect(name);
                let grade = match ours.grade {
                    TrendTemplateGrade::Pass => "PASS",
                    TrendTemplateGrade::Near => "NEAR",
                    TrendTemplateGrade::Fail => "FAIL",
                };
                assert_eq!(grade, theirs["grade"].as_str().expect("grade"), "{name}");
                assert_eq!(
                    i64::from(ours.criteria_met),
                    theirs["criteria_met"].as_i64().expect("met"),
                    "{name}"
                );
            }
        }
        let state = trend_state(&d1).expect("state").map(|s| match s {
            TrendState::Uptrend => "UPTREND",
            TrendState::Downtrend => "DOWNTREND",
            TrendState::Sideways => "SIDEWAYS",
        });
        assert_eq!(state, case["trend_state"].as_str(), "{name}");
        let closes: Vec<f64> = d1.iter().map(|b| b.close().raw() as f64).collect();
        assert_eq!(
            weighted_return(&closes),
            exact(&case["weighted_return"]),
            "{name}"
        );
    }
}

#[test]
fn rs_ratings_reproduce_the_legacy_cross_section() {
    let fixture = fixture();
    let closes: BTreeMap<String, Vec<f64>> = fixture["rs"]["closes"]
        .as_object()
        .expect("closes")
        .iter()
        .map(|(k, v)| {
            (
                k.clone(),
                v.as_array()
                    .expect("series")
                    .iter()
                    .map(|c| c.as_i64().expect("int") as f64)
                    .collect(),
            )
        })
        .collect();
    let ours = rs_ratings(&closes).expect("map");
    let theirs = fixture["rs"]["ratings"].as_object().expect("ratings");
    assert_eq!(ours.len(), theirs.len());
    assert!(ours.values().any(|r| r.is_leader) && ours.values().any(|r| !r.is_leader));
    for (key, rating) in &ours {
        let t = &theirs[key];
        assert_eq!(
            i64::from(rating.rating),
            t["rating"].as_i64().unwrap(),
            "{key}"
        );
        assert_eq!(
            Some(rating.weighted_score),
            exact(&t["weighted_score"]),
            "{key}"
        );
        assert_eq!(rating.is_leader, t["is_leader"].as_bool().unwrap(), "{key}");
        assert_eq!(
            rating.is_laggard,
            t["is_laggard"].as_bool().unwrap(),
            "{key}"
        );
    }
}

#[test]
fn rs_map_refuses_a_thin_or_flat_cross_section() {
    let flat: BTreeMap<u32, Vec<f64>> = (0..25).map(|i| (i, vec![100.0; 260])).collect();
    assert!(rs_ratings(&flat).is_err());
    let thin: BTreeMap<u32, Vec<f64>> = (0..19)
        .map(|i| (i, (0..260).map(|d| 100.0 + f64::from(i * d)).collect()))
        .collect();
    assert!(rs_ratings(&thin).is_err());
}

/// Every condition tag the fixture draws from, decided present or absent.
const DECIDED: [&str; 26] = [
    tags::STOCK_TREND_UPTREND,
    tags::VOLUME_DRYUP_PULLBACK,
    tags::FUND_QUALITY_STRONG,
    tags::REVERSAL_CONFIRMED,
    tags::RS_LEADER,
    tags::TREND_TEMPLATE_PASS,
    tags::TREND_TEMPLATE_NEAR,
    tags::VCP,
    tags::MOMENTUM_52W,
    tags::VOLUME_MONEY_SURGE,
    tags::OVERHEAD_SUPPLY_CLEAR,
    tags::OVERHEAD_SUPPLY_LIGHT,
    tags::LIMIT_UP_FAR,
    tags::LIMIT_UP_MID,
    tags::LIMIT_UP_NEAR,
    tags::CLOSE_STRONG,
    tags::MPL_T1,
    tags::MPL_T2,
    tags::MPL_T3,
    tags::THEME_CLUSTER_MEMBER,
    tags::THEME_LEADER_CANDIDATE,
    tags::SUPPLY_STREAK,
    tags::SUPPLY_ACCEL,
    tags::SHORT_COVER,
    tags::SUE_PREMIUM,
    tags::SECTOR_LEADING,
];

#[test]
fn fully_decided_screeners_reproduce_the_legacy_receipts() {
    let fixture = fixture();
    let cases = fixture["screeners"].as_array().expect("screeners");
    assert!(cases.len() >= 120);
    let mut matched = [0usize; 13];
    for case in cases {
        let votes: Vec<&str> = case["votes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect();
        let mut book = TagBook::default();
        for tag in DECIDED {
            book.decide(tag, votes.contains(&tag));
        }
        book.decide(
            tags::LEVEL_CONFLUENCE_PREFIX,
            votes
                .iter()
                .any(|v| v.starts_with(tags::LEVEL_CONFLUENCE_PREFIX)),
        );
        let ctx = ScreenContext {
            turnover: case["turnover"].as_f64(),
            turnover_floor: Some(KR_THEME_TURNOVER_FLOOR),
            market_cap: case["market_cap"].as_f64(),
            market_cap_cap: Some(KR_LIMIT_UP_MCAP_CAP),
        };
        for (k, spec) in ALL_SCREENERS.iter().enumerate() {
            let ours = match evaluate_in(spec, &book, &ctx) {
                ScreenerVerdict::Match => {
                    matched[k] += 1;
                    "MATCH".to_owned()
                }
                ScreenerVerdict::DiedAt {
                    gate,
                    after_undecided,
                } => {
                    assert!(!after_undecided);
                    gate.to_owned()
                }
                other => panic!("decided book left {} undecided: {other:?}", spec.tag),
            };
            assert_eq!(
                Some(ours.as_str()),
                case["answers"][spec.tag].as_str(),
                "{} on {votes:?}",
                spec.tag
            );
        }
    }
    assert!(
        matched.iter().all(|n| *n > 0),
        "every screener matched somewhere: {matched:?}"
    );
}

#[test]
fn the_starter_screeners_answer_without_a_numeric_context() {
    let fixture = fixture();
    for case in fixture["screeners"].as_array().expect("screeners") {
        let votes: Vec<&str> = case["votes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect();
        let mut book = TagBook::default();
        for tag in DECIDED {
            book.decide(tag, votes.contains(&tag));
        }
        book.decide(
            tags::LEVEL_CONFLUENCE_PREFIX,
            votes
                .iter()
                .any(|v| v.starts_with(tags::LEVEL_CONFLUENCE_PREFIX)),
        );
        for spec in STARTER_SCREENERS {
            let ours = match evaluate(&spec, &book) {
                ScreenerVerdict::Match => "MATCH".to_owned(),
                ScreenerVerdict::DiedAt {
                    gate,
                    after_undecided,
                } => {
                    assert!(!after_undecided);
                    gate.to_owned()
                }
                other => panic!("decided book left {} undecided: {other:?}", spec.tag),
            };
            assert_eq!(
                Some(ours.as_str()),
                case["answers"][spec.tag].as_str(),
                "{} on {votes:?}",
                spec.tag
            );
        }
    }
}

#[test]
fn an_unknown_tag_never_matches_and_a_known_failure_still_decides() {
    let mut book = TagBook::default();
    book.decide(tags::TREND_TEMPLATE_PASS, true);
    assert_eq!(
        evaluate(&SEPA_STAGE2, &book),
        ScreenerVerdict::Undecided {
            gate: "RS_LEADER",
            undecided: vec!["RS_LEADER"],
        }
    );
    book.decide(tags::RS_LEADER, true);
    assert_eq!(evaluate(&SEPA_STAGE2, &book), ScreenerVerdict::Match);
    book.decide(tags::MOMENTUM_52W, true);
    // VOLUME_SUPPORT, OVERHEAD_NOT_HEAVY and UPSIDE_ROOM are not in the book.
    assert!(matches!(
        evaluate(&MEGA_MULTIDAY, &book),
        ScreenerVerdict::Undecided {
            gate: "VOLUME_SUPPORT",
            ..
        }
    ));
    let mut laggard = TagBook::default();
    laggard.decide(tags::TREND_TEMPLATE_PASS, true);
    laggard.decide(tags::RS_LEADER, false);
    assert_eq!(
        evaluate(&MEGA_MULTIDAY, &laggard),
        ScreenerVerdict::DiedAt {
            gate: "RS_LEADER",
            after_undecided: true,
        }
    );
}

fn template(grade: TrendTemplateGrade) -> TrendTemplate {
    let met = match grade {
        TrendTemplateGrade::Pass => 7,
        TrendTemplateGrade::Near => 5,
        TrendTemplateGrade::Fail => 2,
    };
    TrendTemplate {
        grade,
        criteria: core::array::from_fn(|i| i < met),
        criteria_met: met as u8,
    }
}

fn rated(rating: u32) -> RsReading {
    RsReading::Rated {
        rating: RsRating {
            rating,
            weighted_score: 0.5,
            is_leader: rating >= 80,
            is_laggard: rating <= 20,
        },
        pool: 500,
    }
}

fn factor(rating: Option<u32>, counter_trend_leader: bool) -> FactorReading {
    match rating {
        Some(rating) => FactorReading::Rated {
            rating,
            is_leader: rating >= 80,
            counter_trend_leader,
            counter_trend_rated: true,
            pool: 500,
        },
        None => FactorReading::Unrated { pool: 500 },
    }
}

fn zone(count: usize, at: f64) -> ConfluenceZone {
    ConfluenceZone {
        lo: at,
        hi: at + 10.0,
        center: at + 5.0,
        count,
    }
}

/// A ranked sector carrying `pctile`.
fn sector_rated(pctile: f64, is_leading: bool) -> SectorReading {
    SectorReading::Rated {
        sector: "S".into(),
        rank: 2,
        n_sectors: 3,
        rs_pct: 0.0,
        pctile: Some(pctile),
        is_leading,
        is_lagging: false,
        members: 9,
    }
}

/// A KR screen: close 10,000, ATR 250, RVOL 2, every engine decided, its
/// sector ranked mid-pack (percentile 50).
fn screen(tt: TrendTemplateGrade, rs: RsReading, present: &[&str]) -> ScreenFacts {
    ScreenFacts {
        as_of_bar_ns: 0,
        blank_reasons: std::collections::BTreeMap::new(),
        close: 10_000.0,
        scan: Some(ScanBar {
            open: 9_900.0,
            high: 10_050.0,
            low: 9_850.0,
            close: 10_000.0,
            prior_high: 9_950.0,
            prior_low: 9_700.0,
            prior_close: 9_900.0,
            atr: 250.0,
            rvol: 2.0,
        }),
        trend_template: Some(template(tt)),
        trend_state: Some(TrendState::Uptrend),
        momentum_52w: Some(present.contains(&tags::MOMENTUM_52W)),
        rs,
        residual: factor(Some(50), false),
        dynamic: factor(Some(50), false),
        sector: sector_rated(50.0, false),
        reference: ReferenceReading::default(),
        engines: Some(EngineScreen {
            present: present.iter().map(|t| (*t).to_owned()).collect(),
            undecided: Vec::new(),
            voted: Vec::new(),
            support_zone: ZoneReading::Decided {
                zone: Some(zone(2, 9_500.0)),
            },
            resistance_zone: ZoneReading::Decided {
                zone: Some(zone(3, 10_200.0)),
            },
        }),
        context: ScreenContext {
            turnover: Some(8e9),
            turnover_floor: Some(KR_THEME_TURNOVER_FLOOR),
            market_cap: None,
            market_cap_cap: Some(KR_LIMIT_UP_MCAP_CAP),
        },
        screener_layer: true,
        inputs: Default::default(),
    }
}

/// The playbook score of a candidate whose screen holds the fixture's facts
/// is the legacy `score_playbook` over them, all eight axes — the sector axis
/// from the `sector_rs_vote` of the case's KR sector signal.
#[test]
fn playbook_score_reproduces_score_playbook() {
    let fixture = fixture();
    let cases = fixture["playbook"].as_array().expect("playbook");
    assert!(cases.len() >= 200);
    for case in cases {
        let rating = |key: &str| case[key].as_u64().map(|r| r as u32);
        let mut present: Vec<String> = case["base"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t.as_str().unwrap().to_owned())
            .collect();
        if let Some(o) = case["overhead"].as_str() {
            present.push(format!("OVERHEAD_SUPPLY_{o}"));
        }
        let mut facts = screen(
            TrendTemplateGrade::Pass,
            RsReading::Unrated { pool: 500 },
            &[],
        );
        facts.trend_template = case["trend_template"].as_str().map(|g| {
            template(match g {
                "PASS" => TrendTemplateGrade::Pass,
                "NEAR" => TrendTemplateGrade::Near,
                _ => TrendTemplateGrade::Fail,
            })
        });
        facts.rs = match rating("rs_rating") {
            Some(r) => rated(r),
            None => RsReading::Unrated { pool: 500 },
        };
        facts.residual = factor(rating("residual_mom_rating"), false);
        facts.dynamic = factor(rating("dynamic_mom_rating"), false);
        facts.sector = match case["sector"].as_array() {
            None => SectorReading::Unranked { why: "test" },
            Some(signal) => {
                let int = |i: usize| signal[i].as_u64().unwrap() as usize;
                let flag = |i: usize| signal[i].as_bool().unwrap();
                sector_reading_of(
                    &SectorRsSignal {
                        sector: "S".into(),
                        cap_weighted_return_pct: 1.0,
                        market_return_pct: 0.5,
                        rs_pct: 0.5,
                        rank: int(0),
                        n_sectors: int(1),
                        member_count: 5,
                        is_leading: flag(2),
                        is_lagging: flag(3),
                    },
                    5,
                    false,
                )
            }
        };
        let scan = facts.scan.as_mut().unwrap();
        scan.close = case["price"].as_f64().unwrap();
        scan.atr = case["atr"].as_f64().unwrap();
        scan.rvol = case["rvol"].as_f64().unwrap_or(f64::NAN);
        let engines = facts.engines.as_mut().unwrap();
        engines.present = present;
        engines.resistance_zone = ZoneReading::Decided {
            zone: case["resistance_zone_count"]
                .as_u64()
                .map(|n| zone(n as usize, 10_200.0)),
        };
        let report = grade_candidate(&facts, case["trigger"].as_f64(), None);
        let ours = &report.playbook;
        assert_eq!(ours.score, case["score"].as_f64(), "{case}");
        assert_eq!(
            ours.range,
            (ours.score, ours.score),
            "nothing undecided: {case}"
        );
        let theirs = case["axes"].as_array().unwrap();
        assert_eq!(ours.axes.len(), theirs.len());
        for (axis, t) in ours.axes.iter().zip(theirs) {
            let state = match axis.state {
                AxisState::Scored => "scored",
                AxisState::AbsentData => "absent_data",
                AxisState::AbsentProducer => "absent_producer",
                AxisState::Undecided => "undecided",
            };
            assert_eq!(state, t["state"].as_str().unwrap(), "{case}");
            assert_eq!(axis.score, t["score"].as_f64(), "{case}");
        }
    }
}

// ── the assembly ─────────────────────────────────────────────────────────────

#[test]
fn a_sepa_leader_with_a_strong_playbook_is_a_and_a_starter_source() {
    let report = grade_candidate(
        &screen(TrendTemplateGrade::Pass, rated(92), &[tags::MOMENTUM_52W]),
        Some(10_100.0),
        None,
    );
    // base 100 · level strength 100 · distance (2 − 0.4)/2 = 80 · rvol 20 ·
    // template 100 · leadership mean of 92/50/50 · overhead absent · sector 50.
    let leadership = ((92.0 - 1.0) / 98.0 * 100.0 + 2.0 * (49.0 / 98.0 * 100.0)) / 3.0;
    let mean = (100.0 + 100.0 + 80.0 + 20.0 + 100.0 + leadership + 50.0) / 7.0;
    let score = report.playbook.score.expect("seven scored axes");
    assert!((score - mean).abs() <= 0.005, "{score} vs {mean}");
    assert_eq!(report.grade, Grade::A, "{report:#?}");
    // SEPA matched, the support zone holds, the leader is RS, the score passes.
    assert_eq!(
        report.axes_hit,
        vec![
            GradeAxis::ScreenerHit,
            GradeAxis::SupportConfluence,
            GradeAxis::Leadership,
            GradeAxis::PlaybookScore
        ]
    );
    assert!(!report.a_reachable);
    assert_eq!(report.starter_grade(), Some(StarterGrade::A));
    assert_eq!(report.source_eligible, Some(true));
    assert_eq!(report.source_tags, vec!["SCREENER_SEPA_STAGE2".to_owned()]);
    // The scan bar is a breakout and a pullback type, one short of the axis:
    // decided, not missing.
    assert_eq!(
        report.candidate_types,
        Some(vec!["SWING_BREAKOUT", "SWING_PULLBACK"])
    );
    assert!(report.axes_missing.is_empty(), "{:?}", report.axes_missing);
}

#[test]
fn a_counter_trend_leader_is_a_leader_too() {
    let mut facts = screen(TrendTemplateGrade::Near, rated(60), &[]);
    facts.residual = factor(Some(70), true);
    let report = grade_candidate(&facts, Some(10_100.0), None);
    assert!(report.axes_hit.contains(&GradeAxis::Leadership));
}

#[test]
fn a_non_leader_is_decided_against_and_unknown_inputs_keep_screeners_open() {
    let report = grade_candidate(
        &screen(TrendTemplateGrade::Pass, rated(60), &[]),
        Some(10_100.0),
        Some(accumulate::Grade::C),
    );
    assert_ne!(report.grade, Grade::A);
    // Every starter source dies at RS_LEADER (SWING_QUALITY at its first
    // decided failure): decided against.
    assert_eq!(report.source_eligible, Some(false));
    assert!(report.source_tags.is_empty());
    let leadership = report
        .axes_missing
        .iter()
        .find(|m| m.axis == GradeAxis::Leadership);
    assert!(leadership.is_none(), "rated and not a leader is a miss");
    // Supply / short / earnings / sector / theme screeners read tags the
    // runner has no producer for: SCREENER_HIT stays undecided.
    let screener = report
        .axes_missing
        .iter()
        .find(|m| m.axis == GradeAxis::ScreenerHit)
        .expect("screener axis undecided");
    assert_eq!(screener.outcome, AxisOutcome::Undecided);
    // Hits: support confluence and the playbook score (B); the undecided
    // screener axis could make it A, so the starter reads unknown.
    assert_eq!(report.grade, Grade::B);
    assert!(report.a_reachable);
    assert_eq!(report.starter_grade(), None);
    // Without the support zone the undecided axis cannot reach A: the starter
    // reads the decided floor.
    let mut thin = screen(TrendTemplateGrade::Pass, rated(60), &[]);
    thin.engines.as_mut().unwrap().support_zone = ZoneReading::Decided { zone: None };
    let report = grade_candidate(&thin, Some(10_100.0), None);
    assert_eq!(report.grade, Grade::C);
    assert!(!report.a_reachable);
    assert_eq!(report.starter_grade(), Some(StarterGrade::C));
}

#[test]
fn hidden_gem_a_is_a_source_on_its_own() {
    let report = grade_candidate(
        &screen(TrendTemplateGrade::Near, rated(60), &[]),
        None,
        Some(accumulate::Grade::A),
    );
    assert_eq!(report.source_tags, vec!["HIDDEN_GEM".to_owned()]);
    assert_eq!(report.source_eligible, Some(true));
}

#[test]
fn without_a_cross_section_or_engines_the_axes_stay_open() {
    let mut facts = screen(
        TrendTemplateGrade::Pass,
        RsReading::NoMap {
            miss: stock_data::screen::rs_rating::RsMapMiss::TooFewSymbols { scored: 3 },
        },
        &[],
    );
    facts.residual = FactorReading::NoMap { why: "test" };
    facts.dynamic = FactorReading::NoMap { why: "test" };
    facts.sector = SectorReading::NoMap { why: "test" };
    facts.engines = None;
    let report = grade_candidate(&facts, Some(10_000.0), Some(accumulate::Grade::B));
    assert_eq!(report.source_eligible, None);
    let open: Vec<GradeAxis> = report
        .axes_missing
        .iter()
        .filter(|m| m.outcome == AxisOutcome::Undecided)
        .map(|m| m.axis)
        .collect();
    assert!(open.contains(&GradeAxis::Leadership));
    assert!(open.contains(&GradeAxis::SupportConfluence));
    assert!(open.contains(&GradeAxis::ScreenerHit));
    // Distance 100 · rvol 20 · template 100 measured; base, level strength,
    // overhead, leadership and sector RS span a range around it.
    assert_eq!(report.playbook.scored_axes(), 3);
    assert_eq!(report.playbook.score, Some(73.33));
    let (lo, hi) = report.playbook.range;
    assert!(
        lo.unwrap() < 50.0 && hi.unwrap() > 50.0,
        "{:?}",
        report.playbook.range
    );
    assert!(report.a_reachable);
    assert_eq!(report.starter_grade(), None);
}

#[test]
fn an_undecided_money_floor_leaves_its_tags_and_zone_open() {
    let mut facts = screen(TrendTemplateGrade::Pass, rated(92), &[]);
    let engines = facts.engines.as_mut().unwrap();
    engines.undecided = vec![tags::VOLUME_MONEY_SURGE.to_owned()];
    engines.support_zone = ZoneReading::Undecided;
    let report = grade_candidate(&facts, Some(10_100.0), None);
    let support = report
        .axes_missing
        .iter()
        .find(|m| m.axis == GradeAxis::SupportConfluence)
        .expect("support undecided");
    assert_eq!(support.outcome, AxisOutcome::Undecided);
    // SEPA still matches on decided tags: the grade is A regardless.
    assert_eq!(report.grade, Grade::A);
}

// ── sector RS ────────────────────────────────────────────────────────────────

/// What each member reads of a sector cross-section is the legacy's: the KR
/// `sector_rs_vote` percentile and `SECTOR_LEADING`, the US
/// `_build_sector_rs_pctiles` percentile — over the same members (a blank
/// sector or a missing cap left out first), the kernel's rank and RS bit for
/// bit.
#[test]
fn sector_readings_reproduce_the_legacy_votes() {
    let fixture = fixture();
    let universes = fixture["sector"].as_array().expect("sector");
    assert!(!universes.is_empty());
    for universe in universes {
        let members = universe["members"].as_array().unwrap();
        let rows: Vec<SectorMemberReturn> = members
            .iter()
            .filter(|m| !m["sector"].as_str().unwrap().is_empty() && m["cap"].is_number())
            .map(|m| SectorMemberReturn {
                symbol: m["symbol"].as_str().unwrap().into(),
                sector: m["sector"].as_str().unwrap().into(),
                market_cap_krw: m["cap"].as_f64().unwrap(),
                return_pct: m["return_pct"].as_f64().unwrap(),
            })
            .collect();
        let lookup = SectorRsLookup::new(&rows, SectorRsParams::default());
        for member in members {
            let symbol = member["symbol"].as_str().unwrap();
            let signal = lookup.get_sector_rs(symbol);
            assert_eq!(
                signal.map(|s| s.rank as u64),
                member["rank"].as_u64(),
                "{member}"
            );
            let Some(signal) = signal else {
                assert!(member["kr_pctile"].is_null() && member["us_pctile"].is_null());
                continue;
            };
            assert_eq!(Some(signal.rs_pct), exact(&member["rs_pct"]), "{member}");
            for (us, key) in [(false, "kr_pctile"), (true, "us_pctile")] {
                let SectorReading::Rated {
                    pctile, is_leading, ..
                } = sector_reading_of(signal, rows.len(), us)
                else {
                    panic!("rated");
                };
                assert_eq!(pctile, exact(&member[key]), "{key} {member}");
                let tagged = member["kr_tags"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|t| t == "SECTOR_LEADING");
                assert_eq!(is_leading, tagged, "{member}");
            }
        }
    }
}

/// The DAT-24 input tags decide the screener gates they feed: without a row
/// a gate on them stays undecided (as before the producer); a decided row
/// matches or kills the screener there; a tag outside the five is never read
/// from the inputs.
#[test]
fn the_screener_input_tags_decide_their_gates() {
    let verdict = |inputs: &[(&str, bool)], screener: &str| {
        let mut facts = screen(TrendTemplateGrade::Pass, rated(60), &[]);
        facts.inputs = ScreenInputs {
            decided: inputs
                .iter()
                .map(|(tag, present)| ((*tag).to_owned(), *present))
                .collect(),
            undecided: BTreeMap::new(),
        };
        grade_candidate(&facts, Some(10_100.0), None)
            .screeners
            .into_iter()
            .find(|r| r.screener == screener)
            .and_then(|r| r.verdict)
            .expect("verdict")
    };
    const SUPPLY: &str = "SCREENER_SUPPLY_LEADER";
    assert!(matches!(
        verdict(&[], SUPPLY),
        ScreenerVerdict::Undecided {
            gate: "SUPPLY_STREAK",
            ..
        }
    ));
    // Not an RS leader (rating 60): the second gate needs the acceleration.
    assert_eq!(
        verdict(
            &[(tags::SUPPLY_STREAK, true), (tags::SUPPLY_ACCEL, true)],
            SUPPLY
        ),
        ScreenerVerdict::Match
    );
    assert!(matches!(
        verdict(
            &[(tags::SUPPLY_STREAK, true), (tags::SUPPLY_ACCEL, false)],
            SUPPLY
        ),
        ScreenerVerdict::DiedAt {
            gate: "RS_LEADER_OR_SUPPLY_ACCEL",
            ..
        }
    ));
    assert!(matches!(
        verdict(&[(tags::SUPPLY_STREAK, false)], SUPPLY),
        ScreenerVerdict::DiedAt {
            gate: "SUPPLY_STREAK",
            ..
        }
    ));
    const SQUEEZE: &str = "SCREENER_SHORT_SQUEEZE_SETUP";
    assert!(matches!(
        verdict(&[(tags::SHORT_COVER, false)], SQUEEZE),
        ScreenerVerdict::DiedAt {
            gate: "SHORT_COVER_FUEL",
            ..
        }
    ));
    // A tag the inputs do not own is ignored there (the chart's own reading
    // decides it).
    assert!(matches!(
        verdict(&[(tags::RS_LEADER, true)], SUPPLY),
        ScreenerVerdict::Undecided {
            gate: "SUPPLY_STREAK",
            ..
        }
    ));
}

/// `SCREENER_SECTOR_ROTATION_LEADER` reads `SECTOR_LEADING`: decided by a
/// built cross-section, open without one.
#[test]
fn the_sector_rotation_screener_reads_the_sector_reading() {
    let verdict = |sector: SectorReading| {
        let mut facts = screen(TrendTemplateGrade::Pass, rated(92), &[]);
        facts.sector = sector;
        grade_candidate(&facts, Some(10_100.0), None)
            .screeners
            .into_iter()
            .find(|r| r.screener == "SCREENER_SECTOR_ROTATION_LEADER")
            .and_then(|r| r.verdict)
            .expect("verdict")
    };
    assert_eq!(verdict(sector_rated(100.0, true)), ScreenerVerdict::Match);
    assert!(matches!(
        verdict(sector_rated(50.0, false)),
        ScreenerVerdict::DiedAt {
            gate: "SECTOR_LEADING",
            ..
        }
    ));
    assert!(matches!(
        verdict(SectorReading::Unranked { why: "test" }),
        ScreenerVerdict::DiedAt {
            gate: "SECTOR_LEADING",
            ..
        }
    ));
    assert!(matches!(
        verdict(SectorReading::NoMap { why: "test" }),
        ScreenerVerdict::Undecided {
            gate: "SECTOR_LEADING",
            ..
        }
    ));
    // Unranked is the legacy's decided 0; no map spans the whole axis.
    let axis = |sector: SectorReading| {
        let mut facts = screen(TrendTemplateGrade::Pass, rated(92), &[]);
        facts.sector = sector;
        grade_candidate(&facts, Some(10_100.0), None).playbook.range
    };
    let (lo, hi) = axis(SectorReading::NoMap { why: "test" });
    assert!(lo < hi, "{lo:?} {hi:?}");
    let (lo, hi) = axis(SectorReading::Unranked { why: "test" });
    assert_eq!(lo, hi);
}
