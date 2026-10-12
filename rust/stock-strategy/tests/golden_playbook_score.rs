//! `stock_strategy::playbook::score` (STR-32 §0-2, rule `playbook_score.2026-10-13.3`):
//! the tables, the normalizations, the score → grade → tier arithmetic, and one
//! hand-computed card per scored playbook. Every expected value is an integer
//! (ppm) worked out in the comments.

use std::cmp::Ordering;

use stock_strategy::playbook::Playbook;
use stock_strategy::playbook::score::{
    self, BRK, BRK_PB, COVERAGE_CAP_PPM, Grade, IndicatorStatus, MOM, Norm, PULL, REV, SCORE_RULE,
    ScoreCard, allocation_order, table,
};

const PPM: u32 = 1_000_000;

fn card(playbook: Playbook, inputs: &[(&str, Option<f64>)]) -> ScoreCard {
    score::score(playbook, inputs).expect("a §0-2 table")
}

fn f_of(card: &ScoreCard, id: &str) -> Option<u32> {
    card.per_indicator
        .iter()
        .find(|row| row.id == id)
        .expect("row")
        .f_ppm
}

fn status_of(card: &ScoreCard, id: &str) -> IndicatorStatus {
    card.per_indicator
        .iter()
        .find(|row| row.id == id)
        .expect("row")
        .status
}

/// The §0-2 weights, per indicator group, in table order.
fn group_weights(playbook: Playbook) -> Vec<(&'static str, u32)> {
    let mut groups: Vec<(&'static str, u32)> = Vec::new();
    for row in table(playbook).expect("table") {
        match groups.iter_mut().find(|(group, _)| *group == row.group) {
            Some((_, weight)) => *weight += row.weight_ppm,
            None => groups.push((row.group, row.weight_ppm)),
        }
    }
    groups
}

#[test]
fn rule_pin() {
    assert_eq!(SCORE_RULE, "playbook_score.2026-10-13.3");
}

#[test]
fn every_table_sums_to_one() {
    for playbook in Playbook::ALL {
        let Some(rows) = table(playbook) else {
            continue;
        };
        let sum: u32 = rows.iter().map(|row| row.weight_ppm).sum();
        assert_eq!(sum, PPM, "{}", playbook.code());
        assert!(
            rows.iter().all(|row| row.weight_ppm > 0),
            "{}",
            playbook.code()
        );
    }
}

#[test]
fn group_weights_are_the_section_0_2_table() {
    assert_eq!(
        group_weights(Playbook::Brk),
        [
            ("rvol_tod", 250_000),
            ("base_quality", 200_000),
            ("relative_strength", 200_000),
            ("regime_breadth", 150_000),
            ("close_location", 100_000),
            ("pivot_distance", 100_000),
        ]
    );
    assert_eq!(
        group_weights(Playbook::BrkPb),
        [
            ("breakout_volume", 250_000),
            ("pullback_volume_dryup", 200_000),
            ("relative_strength", 200_000),
            ("pullback_depth", 150_000),
            ("reclaim_strength", 100_000),
            ("regime", 100_000),
        ]
    );
    assert_eq!(
        group_weights(Playbook::Pull),
        [
            ("zone_strength", 300_000),
            ("trend_quality", 200_000),
            ("pullback_volume_dryup", 150_000),
            ("relative_strength", 150_000),
            ("resistance_room", 100_000),
            ("regime", 100_000),
        ]
    );
    assert_eq!(
        group_weights(Playbook::Rev),
        [
            ("capitulation_volume", 300_000),
            ("reclaim_strength", 200_000),
            ("zone_strength", 200_000),
            ("regime_breadth", 150_000),
            ("relative_strength", 150_000),
        ]
    );
    assert_eq!(
        group_weights(Playbook::Mom),
        [
            ("rvol_tod", 250_000),
            ("rank_change", 200_000),
            ("sector_leader", 200_000),
            ("catalyst", 200_000),
            ("vwap_position", 150_000),
        ]
    );
}

#[test]
fn ids_are_unique_within_a_table() {
    for rows in [&BRK[..], &BRK_PB[..], &PULL[..], &REV[..], &MOM[..]] {
        for (i, a) in rows.iter().enumerate() {
            assert!(rows[i + 1..].iter().all(|b| b.id != a.id), "{}", a.id);
        }
    }
}

#[test]
fn ret_and_evt_have_no_table() {
    // §0-2 writes no table for them: no card, the caller keeps the base risk.
    assert!(table(Playbook::Ret).is_none());
    assert!(table(Playbook::Evt).is_none());
    assert!(score::score(Playbook::Ret, &[("rvol_tod", Some(3.0))]).is_none());
    assert!(score::score(Playbook::Evt, &[]).is_none());
}

#[test]
fn all_unknown_is_b_without_a_score() {
    for playbook in [
        Playbook::Brk,
        Playbook::BrkPb,
        Playbook::Pull,
        Playbook::Rev,
        Playbook::Mom,
    ] {
        // Nothing supplied.
        let empty = card(playbook, &[]);
        assert_eq!(empty.score_ppm, None);
        assert_eq!(empty.score, None);
        assert_eq!(empty.coverage_ppm, 0);
        // Coverage 0 < 0.5: the base risk, said (§0-2 amended).
        assert_eq!(empty.grade, Grade::B);
        assert!(empty.coverage_low);
        assert_eq!(empty.risk_tier_ppm, 1_000_000);
        assert!(
            empty
                .per_indicator
                .iter()
                .all(|row| row.status == IndicatorStatus::NotSupplied && row.f_ppm.is_none())
        );

        // Every row supplied as unknown.
        let unknown: Vec<(&str, Option<f64>)> = table(playbook)
            .unwrap()
            .iter()
            .map(|row| (row.id, None))
            .collect();
        let unknown = card(playbook, &unknown);
        assert_eq!(unknown.score_ppm, None);
        assert_eq!(unknown.grade, Grade::B);
        assert!(unknown.coverage_low);
        assert!(
            unknown
                .per_indicator
                .iter()
                .all(|row| row.status == IndicatorStatus::Unknown)
        );
    }
}

#[test]
fn coverage_under_half_is_the_base_grade_b() {
    // PB-BRK, f = 1 on rvol (250k) + regime (75k) + breadth (75k) + close (100k):
    // coverage exactly 500_000, not under the cap — score 1.0, grade A.
    let half = [
        ("rvol_tod", Some(3.0)),
        ("regime_index_vs_sma200_pct", Some(5.0)),
        ("breadth_above_sma50_pct", Some(70.0)),
        ("breakout_close_location", Some(1.0)),
    ];
    let at = card(Playbook::Brk, &half);
    assert_eq!(at.coverage_ppm, COVERAGE_CAP_PPM);
    assert_eq!(at.score_ppm, Some(PPM));
    assert_eq!(at.grade, Grade::A);
    assert!(!at.coverage_low);
    assert_eq!(at.risk_tier_ppm, 1_250_000);

    // Without the close location: coverage 400_000 < 500_000 — score 1.0, but
    // the base grade B (§0-2 amended: too little is known to raise or cut).
    let under = card(Playbook::Brk, &half[..3]);
    assert_eq!(under.coverage_ppm, 400_000);
    assert_eq!(under.score_ppm, Some(PPM));
    assert_eq!(under.grade, Grade::B);
    assert!(under.coverage_low);
    assert_eq!(under.risk_tier_ppm, 1_000_000);

    // A low score under half coverage is B too: a quarter known cuts nothing.
    let low = card(Playbook::Brk, &[("rvol_tod", Some(1.0))]);
    assert_eq!(low.coverage_ppm, 250_000);
    assert_eq!(low.score_ppm, Some(0));
    assert_eq!(low.grade, Grade::B);
    assert!(low.coverage_low);
}

#[test]
fn grade_boundaries() {
    for (score_ppm, grade) in [
        (1_000_000, Grade::A),
        (750_000, Grade::A),
        (749_999, Grade::B),
        (550_000, Grade::B),
        (549_999, Grade::C),
        (350_000, Grade::C),
        (349_999, Grade::D),
        (0, Grade::D),
    ] {
        assert_eq!(Grade::of_score_ppm(score_ppm), grade, "{score_ppm}");
    }
    assert_eq!(
        [Grade::A, Grade::B, Grade::C, Grade::D].map(Grade::tier_ppm),
        [1_250_000, 1_000_000, 750_000, 500_000]
    );

    // End to end on PB-BRK, all rows known: f = 1 on rvol, RS ×2, regime, breadth, close
    // (250 + 100 + 100 + 75 + 75 + 100 = 700k), base ×3 = 0, pivot distance 2.5 % → f 0.5
    // (50k): 750_000 exactly → A.
    let mut inputs = vec![
        ("rvol_tod", Some(3.0)),
        ("base_contractions", Some(1.0)),
        ("base_last_contraction_pct", Some(15.0)),
        ("base_volume_dryup_ratio", Some(1.0)),
        ("rs_3m_vs_market_pp", Some(20.0)),
        ("rs_3m_vs_sector_pp", Some(10.0)),
        ("regime_index_vs_sma200_pct", Some(5.0)),
        ("breadth_above_sma50_pct", Some(70.0)),
        ("breakout_close_location", Some(1.0)),
        ("entry_pivot_distance_pct", Some(2.5)),
    ];
    let at = card(Playbook::Brk, &inputs);
    assert_eq!(at.coverage_ppm, PPM);
    assert_eq!(at.score_ppm, Some(750_000));
    assert_eq!(at.grade, Grade::A);

    // 2.50001 % → t = 0.499998, f 499_998: Σ = 749_999.8k → ⌊⌋ 749_999 → B.
    inputs[9] = ("entry_pivot_distance_pct", Some(2.500_01));
    let below = card(Playbook::Brk, &inputs);
    assert_eq!(f_of(&below, "entry_pivot_distance_pct"), Some(499_998));
    assert_eq!(below.score_ppm, Some(749_999));
    assert_eq!(below.grade, Grade::B);
}

#[test]
fn non_finite_inputs_are_unknown_and_flagged() {
    let base = [
        ("rvol_tod", Some(2.0)),
        ("breakout_close_location", Some(1.0)),
    ];
    let clean = card(Playbook::Brk, &base);
    for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        let mut inputs = base.to_vec();
        inputs.push(("rs_3m_vs_market_pp", Some(bad)));
        let flagged = card(Playbook::Brk, &inputs);
        let row = flagged
            .per_indicator
            .iter()
            .find(|row| row.id == "rs_3m_vs_market_pp")
            .unwrap();
        assert_eq!(row.status, IndicatorStatus::NonFinite);
        assert_eq!(row.raw, None);
        assert_eq!(row.f_ppm, None);
        assert_eq!(row.f, None);
        // Excluded from score and coverage alike: the card equals the one without it.
        assert_eq!(flagged.score_ppm, clean.score_ppm);
        assert_eq!(flagged.coverage_ppm, clean.coverage_ppm);
        assert_eq!(flagged.grade, clean.grade);
        assert!(flagged.score.is_none_or(f64::is_finite));
        assert!(flagged.coverage.is_finite());
    }
    for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert_eq!(
            Norm::Linear {
                zero_at: 0.0,
                one_at: 1.0
            }
            .f_ppm(bad),
            None
        );
    }
}

#[test]
fn duplicate_and_unrecognized_inputs_surface() {
    let c = card(
        Playbook::Mom,
        &[
            ("catalyst_today", Some(1.0)),
            ("catalyst_today", Some(0.0)),
            ("rvol_tod", Some(6.0)),
            ("rvol_todd", Some(6.0)),
            ("base_contractions", Some(3.0)),
            ("rvol_todd", Some(1.0)),
        ],
    );
    assert_eq!(status_of(&c, "catalyst_today"), IndicatorStatus::Duplicate);
    assert_eq!(status_of(&c, "rvol_tod"), IndicatorStatus::Known);
    assert_eq!(c.unrecognized, ["base_contractions", "rvol_todd"]);
    // Only rvol is known: score 1.0, coverage 250_000 → the base grade B.
    assert_eq!(c.score_ppm, Some(PPM));
    assert_eq!(c.coverage_ppm, 250_000);
    assert_eq!(c.grade, Grade::B);
    assert!(c.coverage_low);
}

#[test]
fn input_order_does_not_matter() {
    let mut inputs = vec![
        ("rvol_tod", Some(4.0)),
        ("intraday_rank", Some(1.0)),
        ("intraday_change_pct", Some(9.0)),
        ("sector_leader_rank", Some(3.0)),
        ("catalyst_today", Some(1.0)),
        ("vwap_position_sigma", Some(0.5)),
    ];
    let forward = card(Playbook::Mom, &inputs);
    inputs.reverse();
    assert_eq!(card(Playbook::Mom, &inputs), forward);
}

#[test]
fn every_normalization_is_monotone_and_spans_zero_to_one() {
    for rows in [&BRK[..], &BRK_PB[..], &PULL[..], &REV[..], &MOM[..]] {
        for row in rows {
            let Norm::Linear { zero_at, one_at } = row.norm;
            assert_ne!(zero_at, one_at, "{}", row.id);
            assert_eq!(row.norm.f_ppm(zero_at), Some(0), "{}", row.id);
            assert_eq!(row.norm.f_ppm(one_at), Some(PPM), "{}", row.id);
            assert_eq!(row.norm.higher_is_better(), one_at > zero_at, "{}", row.id);

            let lo = zero_at.min(one_at);
            let span = (one_at - zero_at).abs();
            let mut previous: Option<u32> = None;
            for step in 0..=400 {
                let raw = lo - span + 3.0 * span * f64::from(step) / 400.0;
                let f = row.norm.f_ppm(raw).expect("finite");
                assert!(f <= PPM, "{} {raw}", row.id);
                if let Some(previous) = previous {
                    if row.norm.higher_is_better() {
                        assert!(f >= previous, "{} not rising at {raw}", row.id);
                    } else {
                        assert!(f <= previous, "{} not falling at {raw}", row.id);
                    }
                }
                previous = Some(f);
            }
            // Clamped beyond both anchors.
            let (far_low, far_high) = (lo - 100.0 * span, lo + 100.0 * span);
            let (at_low, at_high) = if row.norm.higher_is_better() {
                (0, PPM)
            } else {
                (PPM, 0)
            };
            assert_eq!(row.norm.f_ppm(far_low), Some(at_low), "{}", row.id);
            assert_eq!(row.norm.f_ppm(far_high), Some(at_high), "{}", row.id);
        }
    }
}

#[test]
fn tiers_apply_to_the_base() {
    let tiered = |grade: Grade| ScoreCard {
        grade,
        risk_tier_ppm: grade.tier_ppm(),
        ..card(Playbook::Pull, &[])
    };
    // PB-PULL ladder, base NAV 4 % = 400 bp: A 5 % · B 4 % · C 3 % · D 2 % (§0-2).
    assert_eq!(
        [Grade::A, Grade::B, Grade::C, Grade::D].map(|g| tiered(g).apply_tier(400)),
        [500, 400, 300, 200]
    );
    // Floors: 250 bp × 1.25 = 312.5 → 312; × 0.75 = 187.5 → 187.
    assert_eq!(tiered(Grade::A).apply_tier(250), 312);
    assert_eq!(tiered(Grade::C).apply_tier(250), 187);
    // No overflow at the top of the base's range.
    assert_eq!(
        tiered(Grade::A).apply_tier(u32::MAX),
        u64::from(u32::MAX) * 5 / 4
    );
}

#[test]
fn allocation_is_grade_then_score() {
    let mut a = card(Playbook::Brk, &[("rvol_tod", Some(3.0))]);
    a.grade = Grade::A;
    a.score_ppm = Some(760_000);
    let mut b_high = a.clone();
    b_high.grade = Grade::B;
    b_high.score_ppm = Some(740_000);
    let mut b_low = b_high.clone();
    b_low.score_ppm = Some(600_000);
    let d_none = card(Playbook::Brk, &[]);
    let mut d_some = d_none.clone();
    d_some.score_ppm = Some(100_000);

    let mut cards = vec![
        d_none.clone(),
        b_low.clone(),
        d_some.clone(),
        a.clone(),
        b_high.clone(),
    ];
    cards.sort_by(allocation_order);
    assert_eq!(cards, [a, b_high, b_low, d_some, d_none.clone()]);
    assert_eq!(allocation_order(&d_none, &d_none), Ordering::Equal);
}

// ---- worked examples, one per scored playbook ----------------------------------------

#[test]
fn worked_pb_brk() {
    let c = card(
        Playbook::Brk,
        &[
            ("rvol_tod", Some(2.0)),          // (2−1)/(3−1) = 0.5   × 250_000 = 125_000
            ("base_contractions", Some(4.0)), // 1.0                 ×  66_667 =  66_667
            ("base_last_contraction_pct", Some(9.0)), // (9−15)/(3−15) = 0.5 ×  66_667 =  33_333.5
            ("base_volume_dryup_ratio", None), // unknown, out of both sums (66_666)
            ("rs_3m_vs_market_pp", Some(20.0)), // 1.0                 × 100_000 = 100_000
            ("rs_3m_vs_sector_pp", Some(5.0)), // 0.5                 × 100_000 =  50_000
            ("regime_index_vs_sma200_pct", Some(0.0)), // 0.5                 ×  75_000 =  37_500
            ("breadth_above_sma50_pct", Some(50.0)), // 0.5                 ×  75_000 =  37_500
            ("breakout_close_location", Some(0.75)), // 0.5                 × 100_000 =  50_000
            ("entry_pivot_distance_pct", Some(0.0)), // at the pivot = 1.0  × 100_000 = 100_000
        ],
    );
    // Σ w·f = 600_000.5 (×10⁶), Σ w = 933_334 → 0.642857… → 642_857 → B.
    assert_eq!(f_of(&c, "base_last_contraction_pct"), Some(500_000));
    assert_eq!(
        status_of(&c, "base_volume_dryup_ratio"),
        IndicatorStatus::Unknown
    );
    assert_eq!(c.score_ppm, Some(642_857));
    assert_eq!(c.coverage_ppm, 933_334);
    assert_eq!(c.grade, Grade::B);
    assert_eq!(c.risk_tier_ppm, 1_000_000);
    assert_eq!(c.rule, SCORE_RULE);
    assert_eq!(c.playbook, Playbook::Brk);
    assert_eq!(c.score, Some(0.642_857));
}

#[test]
fn worked_pb_brk_pb() {
    let c = card(
        Playbook::BrkPb,
        &[
            ("breakout_volume_multiple", Some(3.0)), // 1.0                       × 250_000 = 250_000
            ("pullback_volume_ratio", Some(0.7)), // (0.7−1)/(0.4−1) = 0.5     × 200_000 = 100_000
            ("rs_3m_vs_market_pp", Some(10.0)),   // 0.5                       × 100_000 =  50_000
            // rs_3m_vs_sector_pp not supplied (100_000 out of both sums)
            ("pullback_depth_atr", Some(1.5)), // (1.5−2.5)/(0.5−2.5) = 0.5 × 150_000 =  75_000
            ("m5_reclaim_strength_atr", Some(0.25)), // 0.25                      × 100_000 =  25_000
            ("regime_index_vs_sma200_pct", Some(5.0)), // 1.0                       × 100_000 = 100_000
        ],
    );
    // Σ w·f = 600_000, Σ w = 900_000 → 0.6666… → 666_666 → B.
    assert_eq!(
        status_of(&c, "rs_3m_vs_sector_pp"),
        IndicatorStatus::NotSupplied
    );
    assert_eq!(f_of(&c, "pullback_volume_ratio"), Some(500_000));
    assert_eq!(c.score_ppm, Some(666_666));
    assert_eq!(c.coverage_ppm, 900_000);
    assert_eq!(c.grade, Grade::B);
}

#[test]
fn worked_pb_pull() {
    let c = card(
        Playbook::Pull,
        &[
            ("zone_evidence_count", Some(4.0)),     // 1.0  × 150_000 = 150_000
            ("zone_timeframe_count", Some(2.0)),    // 0.5  × 150_000 =  75_000
            ("trend_d1_hh_hl", Some(1.0)),          // 1.0  ×  66_667 =  66_667
            ("trend_w1_hh_hl", Some(0.0)),          // 0    ×  66_667 =       0
            ("trend_sma50_slope_pct", Some(2.5)),   // 0.5  ×  66_666 =  33_333
            ("pullback_volume_ratio", Some(0.4)),   // 1.0  × 150_000 = 150_000
            ("rs_3m_vs_market_pp", Some(f64::NAN)), // non-finite, out (75_000)
            ("rs_3m_vs_sector_pp", Some(10.0)),     // 1.0  ×  75_000 =  75_000
            ("next_resistance_r", Some(2.0)),       // 0.5  × 100_000 =  50_000
            ("regime_index_vs_sma200_pct", Some(-5.0)), // 0    × 100_000 =       0
        ],
    );
    // Σ w·f = 600_000, Σ w = 925_000 → 0.648648… → 648_648 → B.
    assert_eq!(
        status_of(&c, "rs_3m_vs_market_pp"),
        IndicatorStatus::NonFinite
    );
    assert_eq!(f_of(&c, "trend_w1_hh_hl"), Some(0));
    assert_eq!(c.score_ppm, Some(648_648));
    assert_eq!(c.coverage_ppm, 925_000);
    assert_eq!(c.grade, Grade::B);
    assert_eq!(c.apply_tier(400), 400);
}

#[test]
fn worked_pb_rev() {
    let c = card(
        Playbook::Rev,
        &[
            ("capitulation_volume_multiple", Some(2.75)), // (2.75−1.5)/(4−1.5) = 0.5 × 300_000 = 150_000
            ("m5_reclaim_strength_atr", Some(1.0)), // 1.0                      × 200_000 = 200_000
            ("zone_evidence_count", Some(2.5)),     // (2.5−1)/(4−1) = 0.5      × 100_000 =  50_000
            ("zone_timeframe_count", Some(1.0)),    // 0                        × 100_000 =       0
            ("regime_index_vs_sma200_pct", None),   // unknown (75_000)
            ("breadth_above_sma50_pct", None),      // unknown (75_000)
            ("rs_3m_vs_market_pp", Some(0.0)),      // 0                        ×  75_000 =       0
            ("rs_3m_vs_sector_pp", Some(0.0)),      // 0                        ×  75_000 =       0
        ],
    );
    // Σ w·f = 400_000, Σ w = 850_000 → 0.470588… → 470_588 → C.
    assert_eq!(c.score_ppm, Some(470_588));
    assert_eq!(c.coverage_ppm, 850_000);
    assert_eq!(c.grade, Grade::C);
    assert!(!c.coverage_low);
    assert_eq!(c.risk_tier_ppm, 750_000);
}

#[test]
fn worked_pb_mom() {
    let c = card(
        Playbook::Mom,
        &[
            ("rvol_tod", Some(4.0)),            // (4−2)/(6−2) = 0.5  × 250_000 = 125_000
            ("intraday_rank", Some(1.0)),       // the top = 1.0      × 100_000 = 100_000
            ("intraday_change_pct", Some(9.0)), // (9−3)/(15−3) = 0.5 × 100_000 =  50_000
            ("sector_leader_rank", Some(3.0)),  // (3−5)/(1−5) = 0.5  × 200_000 = 100_000
            ("catalyst_today", Some(1.0)),      // 1.0                × 200_000 = 200_000
            ("vwap_position_sigma", Some(0.5)), // 0.5                × 150_000 =  75_000
        ],
    );
    // Σ w·f = 650_000, Σ w = 1_000_000 → 650_000 → B.
    assert_eq!(c.score_ppm, Some(650_000));
    assert_eq!(c.coverage_ppm, PPM);
    assert_eq!(c.coverage, 1.0);
    assert_eq!(c.grade, Grade::B);
    assert!(c.unrecognized.is_empty());
}
