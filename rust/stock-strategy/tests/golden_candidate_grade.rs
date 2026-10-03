//! `stock_data::screen` and `stock_strategy::candidate_grade` against the
//! legacy Python answers (`fixtures/candidate_grade_parity.json`, regenerated
//! by `fixtures/gen_candidate_grade_parity.py` from the real functions), and
//! the grade/source assembly against hand-built screens.

use std::collections::BTreeMap;

use serde_json::Value;
use stock_data::bar::Bar;
use stock_data::quant::candidate_grade::{Grade, GradeAxis};
use stock_data::screen::rs_rating::{RsRating, rs_ratings, weighted_return};
use stock_data::screen::screeners::{
    MEGA_MULTIDAY, SEPA_STAGE2, STARTER_SCREENERS, ScreenerVerdict, TagBook, evaluate, tags,
};
use stock_data::screen::trend_state::{TrendState, trend_state};
use stock_data::screen::trend_template::{TrendTemplate, TrendTemplateGrade, trend_template};
use stock_domain::numeric::Price;
use stock_strategy::accumulate;
use stock_strategy::candidate_grade::{
    AxisState, RsReading, ScoreInput, ScreenFacts, grade_candidate, score_swing_breakout,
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
const DECIDED: [&str; 13] = [
    tags::STOCK_TREND_UPTREND,
    tags::VOLUME_DRYUP_PULLBACK,
    tags::FUND_QUALITY_STRONG,
    tags::REVERSAL_CONFIRMED,
    tags::RS_LEADER,
    tags::TREND_TEMPLATE_PASS,
    tags::VCP,
    tags::MOMENTUM_52W,
    tags::VOLUME_MONEY_SURGE,
    tags::OVERHEAD_SUPPLY_CLEAR,
    tags::OVERHEAD_SUPPLY_LIGHT,
    tags::LIMIT_UP_FAR,
    tags::LIMIT_UP_MID,
];

#[test]
fn fully_decided_screeners_reproduce_the_legacy_receipts() {
    let fixture = fixture();
    let cases = fixture["screeners"].as_array().expect("screeners");
    assert!(cases.len() >= 40);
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
    // VOLUME_SUPPORT, OVERHEAD_NOT_HEAVY and UPSIDE_ROOM have no producer.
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

#[test]
fn playbook_score_reproduces_score_playbook() {
    let fixture = fixture();
    let cases = fixture["playbook"].as_array().expect("playbook");
    assert!(cases.len() >= 100);
    for case in cases {
        let input = ScoreInput {
            price: case["price"].as_f64(),
            atr: case["atr"].as_f64(),
            trigger: case["trigger"].as_f64(),
            rvol: case["rvol"].as_f64(),
            trend_template: case["trend_template"].as_str().map(|g| match g {
                "PASS" => TrendTemplateGrade::Pass,
                "NEAR" => TrendTemplateGrade::Near,
                _ => TrendTemplateGrade::Fail,
            }),
            momentum_52w: case["momentum_52w"].as_bool(),
            rs_rating: case["rs_rating"].as_u64().map(|r| r as u32),
        };
        let ours = score_swing_breakout(&input);
        assert_eq!(ours.score, case["score"].as_f64(), "{case}");
        let theirs = case["axes"].as_array().unwrap();
        assert_eq!(ours.axes.len(), theirs.len());
        for (axis, t) in ours.axes.iter().zip(theirs) {
            assert_eq!(
                axis.state == AxisState::Scored,
                t["scored"].as_bool().unwrap(),
                "{case}"
            );
            assert_eq!(axis.score, t["score"].as_f64(), "{case}");
        }
    }
}

// ── the assembly ─────────────────────────────────────────────────────────────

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

fn screen(tt: TrendTemplateGrade, rs: RsReading, layer: bool) -> ScreenFacts {
    ScreenFacts {
        as_of_bar_ns: 0,
        close: 10_000.0,
        atr: Some(250.0),
        rvol: Some(2.0),
        trend_template: Some(template(tt)),
        trend_state: Some(TrendState::Uptrend),
        momentum_52w: Some(true),
        rs,
        screener_layer: layer,
    }
}

#[test]
fn a_sepa_leader_with_a_strong_playbook_is_a_and_a_starter_source() {
    let report = grade_candidate(
        &screen(TrendTemplateGrade::Pass, rated(92), true),
        Some(10_100.0),
        None,
    );
    // base 100 · distance (2 − 0.4)/2 = 80 · rvol 20 · template 100 · RS (92−1)/98.
    let rs = (92.0 - 1.0) / 98.0 * 100.0;
    let mean = (100.0 + 80.0 + 20.0 + 100.0 + rs) / 5.0;
    let score = report.playbook.score.expect("five scored axes");
    assert!((score - mean).abs() <= 0.005, "{score} vs {mean}");
    assert_eq!(report.grade, Grade::A);
    assert_eq!(
        report.axes_hit,
        vec![
            GradeAxis::ScreenerHit,
            GradeAxis::Leadership,
            GradeAxis::PlaybookScore
        ]
    );
    assert!(!report.a_reachable);
    assert_eq!(report.starter_grade(), Some(StarterGrade::A));
    assert_eq!(report.source_eligible, Some(true));
    assert_eq!(report.source_tags, vec!["SCREENER_SEPA_STAGE2".to_owned()]);
    // Two axes have no producer at all, and are said to be missing.
    let missing: Vec<GradeAxis> = report.axes_missing.iter().map(|m| m.axis).collect();
    assert_eq!(
        missing,
        vec![GradeAxis::CandidateTypes, GradeAxis::SupportConfluence]
    );
}

#[test]
fn a_non_leader_is_a_floor_grade_and_the_starter_reads_unknown() {
    let report = grade_candidate(
        &screen(TrendTemplateGrade::Pass, rated(60), true),
        Some(10_100.0),
        Some(accumulate::Grade::C),
    );
    assert_ne!(report.grade, Grade::A);
    assert!(report.a_reachable);
    assert_eq!(report.starter_grade(), None);
    // SEPA and MEGA die at RS_LEADER; SWING_QUALITY passes its uptrend gate,
    // cannot judge the next four, and dies at RS_LEADER too: every source is
    // decided against.
    assert_eq!(report.source_eligible, Some(false));
    assert!(report.source_tags.is_empty());
    assert!(report.screeners.iter().all(|s| {
        s.receipt
            .as_deref()
            .is_some_and(|r| r.ends_with("_DIED_AT_RS_LEADER"))
    }));
}

#[test]
fn hidden_gem_a_is_a_source_on_its_own() {
    let report = grade_candidate(
        &screen(TrendTemplateGrade::Near, rated(60), true),
        None,
        Some(accumulate::Grade::A),
    );
    assert_eq!(report.source_tags, vec!["HIDDEN_GEM".to_owned()]);
    assert_eq!(report.source_eligible, Some(true));
}

#[test]
fn without_a_cross_section_the_sources_are_unknown() {
    let mut facts = screen(TrendTemplateGrade::Pass, RsReading::NotProduced, false);
    facts.momentum_52w = Some(false);
    let report = grade_candidate(&facts, Some(10_000.0), Some(accumulate::Grade::B));
    assert_eq!(report.source_eligible, None);
    assert!(report.screeners.iter().all(|s| s.verdict.is_none()));
    let missing: Vec<GradeAxis> = report.axes_missing.iter().map(|m| m.axis).collect();
    assert!(missing.contains(&GradeAxis::ScreenerHit) && missing.contains(&GradeAxis::Leadership));
    // Distance 100 · rvol 20 · template 100: three scored axes, a score.
    assert_eq!(report.playbook.scored_axes(), 3);
    assert_eq!(report.playbook.score, Some(73.33));
    assert_eq!(report.grade, Grade::C);
    assert_eq!(report.starter_grade(), None);
}
