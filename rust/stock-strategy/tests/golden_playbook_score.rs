//! `stock_strategy::playbook::score` (STR-32 §0-2, rule `playbook_score.2026-10-18.9`, the
//! literature priors of `docs/research/2026-10-13-weight-priors-literature.md`): the tables, the
//! normalizations, the score → grade → tier arithmetic, and one worked card per scored playbook.
//! Every expected value is an integer (ppm), recomputed by a replica of the kernel and worked out
//! in the comments.

use std::cmp::Ordering;

use stock_domain::market::MarketId;
use stock_strategy::playbook::Playbook;
use stock_strategy::playbook::score::{
    self, BRK, BRK_PB, COVERAGE_CAP_PPM, Grade, IndicatorStatus, MOM, Norm, PULL, REV,
    RegimeBucket, SCORE_RULE, SCORE_RULE_V2, SCORE_RULE_V3, SCORE_RULE_V4, ScoreCard, ScoreTables,
    all_tables, all_tables_v2, all_tables_v3, allocation_order, group_of, table, table_in,
    table_v2, table_v3,
};

const PPM: u32 = 1_000_000;

fn card(playbook: Playbook, inputs: &[(&str, Option<f64>)]) -> ScoreCard {
    score::score(playbook, inputs).expect("a table")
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

/// Group weights of `rows`, in table order.
fn group_weights(rows: &[score::Indicator]) -> Vec<(&'static str, u32)> {
    let mut groups: Vec<(&'static str, u32)> = Vec::new();
    for row in rows {
        match groups.iter_mut().find(|(group, _)| *group == row.group) {
            Some((_, weight)) => *weight += row.weight_ppm,
            None => groups.push((row.group, row.weight_ppm)),
        }
    }
    groups
}

fn weight(rows: &[score::Indicator], id: &str) -> Option<u32> {
    rows.iter()
        .find(|row| row.id == id)
        .map(|row| row.weight_ppm)
}

#[test]
fn rule_pin() {
    assert_eq!(SCORE_RULE, "playbook_score.2026-10-18.9");
}

/// Every table — 5 playbooks × (base + 4 regime sets) — sums to exactly 10⁶, with every row
/// weighted, ids unique, no group over 0.25 (§4-0-1) and no market-regime row (§4-0-2).
#[test]
fn every_table_sums_to_one() {
    let tables = all_tables();
    // PB-RET reads PB-BRK-PB's five, PB-EVT has none.
    assert_eq!(tables.len(), 6 * 5);
    for (playbook, bucket, rows) in tables {
        let at = format!("{} {:?}", playbook.code(), bucket.map(RegimeBucket::code));
        let sum: u32 = rows.iter().map(|row| row.weight_ppm).sum();
        assert_eq!(sum, PPM, "{at}");
        assert!(rows.iter().all(|row| row.weight_ppm > 0), "{at}");
        for (i, a) in rows.iter().enumerate() {
            assert!(rows[i + 1..].iter().all(|b| b.id != a.id), "{at} {}", a.id);
        }
        for (group, total) in group_weights(rows) {
            assert!(total <= 250_000, "{at} {group} {total}");
        }
        assert_eq!(
            weight(rows, score::REGIME_INDEX_VS_SMA200_PCT),
            None,
            "{at}"
        );
    }
}

/// §4-1's base groups, and §4-2's moves where the doc bolds them.
#[test]
fn group_weights_are_the_priors() {
    assert_eq!(
        group_weights(&BRK),
        [
            ("rvol_tod", 150_000),
            ("base_quality", 120_000),
            ("relative_strength", 220_000),
            ("trend_quality", 70_000),
            ("breadth", 80_000),
            ("close_location", 40_000),
            ("pivot_distance", 120_000),
            ("sector_heat", 200_000),
        ]
    );
    assert_eq!(
        group_weights(&BRK_PB),
        [
            ("breakout_volume", 150_000),
            ("pullback_volume_dryup", 80_000),
            ("pullback_depth", 200_000),
            ("relative_strength", 150_000),
            ("trend_quality", 100_000),
            ("reclaim_strength", 70_000),
            ("breadth", 50_000),
            ("sector_heat", 200_000),
        ]
    );
    assert_eq!(
        group_weights(&PULL),
        [
            ("zone_strength", 200_000),
            ("trend_quality", 220_000),
            ("pullback_volume_dryup", 70_000),
            ("no_news_window", 40_000),
            ("relative_strength", 150_000),
            ("resistance_room", 60_000),
            ("breadth", 60_000),
            ("sector_heat", 200_000),
        ]
    );
    assert_eq!(
        group_weights(&REV),
        [
            ("capitulation_volume", 250_000),
            ("reclaim_strength", 120_000),
            ("zone_strength", 160_000),
            ("no_news_window", 100_000),
            ("breadth", 80_000),
            ("relative_strength", 60_000),
            ("trend_quality", 80_000),
            ("sector_heat", 150_000),
        ]
    );
    assert_eq!(
        group_weights(&MOM),
        [
            ("catalyst", 250_000),
            ("rvol_tod", 120_000),
            ("rank_change", 60_000),
            ("sector_leader", 120_000),
            ("vwap_position", 150_000),
            ("relative_strength", 100_000),
            ("sector_heat", 200_000),
        ]
    );
    // The two §4-1 groups whose rows disagree: the largest row absorbs.
    assert_eq!(weight(&BRK_PB, "rs_3m_vs_market_pp"), Some(82_000));
    assert_eq!(weight(&REV, "sector_return_today_pct"), Some(61_000));

    let set = |playbook, bucket| table_in(playbook, Some(bucket)).expect("a set");
    let groups = |playbook, bucket| group_weights(set(playbook, bucket));
    let group = |playbook, bucket, name: &str| {
        groups(playbook, bucket)
            .into_iter()
            .find(|(group, _)| *group == name)
            .map(|(_, total)| total)
    };
    // PB-BRK: RS up in an uptrend, pivot distance up where the trend is not.
    assert_eq!(
        group(Playbook::Brk, RegimeBucket::Uptrend, "relative_strength"),
        Some(250_000)
    );
    assert_eq!(
        group(Playbook::Brk, RegimeBucket::Range, "pivot_distance"),
        Some(150_000)
    );
    // The doc's breakout volume stays 0.150 in a range (§5-6: the 0.35 example not adopted).
    assert_eq!(
        group(Playbook::Brk, RegimeBucket::Range, "rvol_tod"),
        Some(150_000)
    );
    // A set splits a group in §4-1's ratios: RS 0.190 over 77 : 55 : 88.
    let range = set(Playbook::Brk, RegimeBucket::Range);
    assert_eq!(weight(range, "rs_3m_vs_market_pp"), Some(66_500));
    assert_eq!(weight(range, "rs_3m_vs_sector_pp"), Some(47_500));
    assert_eq!(weight(range, "high52w_nearness"), Some(76_000));
    // PB-PULL downtrend: 52w nearness fixed at 0.060, the rest of RS halved.
    let down = set(Playbook::Pull, RegimeBucket::Downtrend);
    assert_eq!(weight(down, "high52w_nearness"), Some(60_000));
    assert_eq!(weight(down, "rs_3m_vs_market_pp"), Some(51_500));
    assert_eq!(weight(down, "rs_3m_vs_sector_pp"), Some(51_500));
    // PB-REV: capitulation at its 0.25 cap where reversals pay, 0.22 elsewhere.
    assert_eq!(
        group(Playbook::Rev, RegimeBucket::HighVol, "capitulation_volume"),
        Some(250_000)
    );
    assert_eq!(
        group(Playbook::Rev, RegimeBucket::Uptrend, "capitulation_volume"),
        Some(220_000)
    );
    // PB-MOM: the catalyst at the cap in every set.
    for bucket in [
        RegimeBucket::Uptrend,
        RegimeBucket::Range,
        RegimeBucket::Downtrend,
        RegimeBucket::HighVol,
    ] {
        assert_eq!(group(Playbook::Mom, bucket, "catalyst"), Some(250_000));
    }
    // No regime is the base table.
    assert_eq!(table_in(Playbook::Brk, None), table(Playbook::Brk));
}

#[test]
fn ret_reads_brk_pb_and_evt_has_no_table() {
    // §4-6 (lead decision): a retest is PB-BRK-PB's structure.
    for bucket in [
        None,
        Some(RegimeBucket::Uptrend),
        Some(RegimeBucket::Range),
        Some(RegimeBucket::Downtrend),
        Some(RegimeBucket::HighVol),
    ] {
        assert_eq!(
            table_in(Playbook::Ret, bucket),
            table_in(Playbook::BrkPb, bucket)
        );
    }
    let ret = card(Playbook::Ret, &[("breakout_volume_multiple", Some(2.0))]);
    assert_eq!(ret.playbook, Playbook::Ret);
    assert_eq!(ret.score_ppm, Some(PPM));
    // PB-EVT: no card, the caller keeps the base risk.
    assert!(table(Playbook::Evt).is_none());
    assert!(score::score(Playbook::Evt, &[]).is_none());
}

#[test]
fn all_unknown_is_b_without_a_score() {
    for playbook in [
        Playbook::Brk,
        Playbook::BrkPb,
        Playbook::Ret,
        Playbook::Pull,
        Playbook::Rev,
        Playbook::Mom,
    ] {
        // Nothing supplied.
        let empty = card(playbook, &[]);
        assert_eq!(empty.score_ppm, None);
        assert_eq!(empty.score, None);
        assert_eq!(empty.coverage_ppm, 0);
        // Coverage 0: no score, no grade to read — D, said (rule .8).
        assert_eq!(empty.grade, Grade::D);
        assert!(!empty.scored() && !empty.enters());
        assert!(empty.coverage_low);
        assert_eq!(empty.risk_tier_ppm, 500_000);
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
        assert_eq!(unknown.grade, Grade::D);
        assert!(!unknown.scored());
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
fn coverage_under_half_is_recorded_not_graded() {
    // Every known row at f = 1. rvol 150 + RS 77 + 55 + 52w 88 + breadth 80 + close 40 = 490k
    // < 500k: recorded `coverage_low`, the grade the score's — A (rule .8, lead 46 C2 review 4;
    // was the forced B); add the W1 trend (20k, rule .7): 510k, A, not low.
    let mut inputs = vec![
        ("rvol_tod", Some(2.0)),
        ("rs_3m_vs_market_pp", Some(20.0)),
        ("rs_3m_vs_sector_pp", Some(10.0)),
        ("high52w_nearness", Some(1.0)),
        ("breadth_above_sma50_pct", Some(70.0)),
        ("breakout_close_location", Some(1.0)),
    ];
    let under = card(Playbook::Brk, &inputs);
    assert_eq!(under.coverage_ppm, 490_000);
    assert!(under.coverage_ppm < COVERAGE_CAP_PPM);
    assert_eq!(under.score_ppm, Some(PPM));
    assert_eq!(under.grade, Grade::A);
    assert!(under.coverage_low);
    assert_eq!(under.risk_tier_ppm, 1_250_000);

    inputs.push(("trend_w1_hh_hl", Some(1.0)));
    let at = card(Playbook::Brk, &inputs);
    assert_eq!(at.coverage_ppm, 510_000);
    assert_eq!(at.score_ppm, Some(PPM));
    assert_eq!(at.grade, Grade::A);
    assert!(!at.coverage_low);
    assert_eq!(at.risk_tier_ppm, 1_250_000);

    // A low score under half coverage is its own grade: rvol alone (150_000) at 1.0× is 0 → D.
    let low = card(Playbook::Brk, &[("rvol_tod", Some(1.0))]);
    assert_eq!(low.coverage_ppm, 150_000);
    assert_eq!(low.score_ppm, Some(0));
    assert_eq!(low.grade, Grade::D);
    assert!(low.scored() && !low.enters());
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

    // End to end on PB-BRK, all sixteen rows known: base ×3 (120k) and the pivot distance at
    // the 3 % cap (120k) at f = 0, sector RS 0.8 → f 0.9 (100k × 0.9 = 90k), every other row
    // f = 1: 1,000k − 240k − 10k = 750_000 exactly → A.
    let mut inputs = vec![
        ("rvol_tod", Some(3.0)),
        ("base_contractions", Some(1.0)),
        ("base_last_contraction_pct", Some(15.0)),
        ("base_volume_dryup_ratio", Some(1.0)),
        ("rs_3m_vs_market_pp", Some(20.0)),
        ("rs_3m_vs_sector_pp", Some(10.0)),
        ("high52w_nearness", Some(1.0)),
        ("trend_sma50_slope_pct", Some(5.0)),
        ("trend_w1_hh_hl", Some(1.0)),
        ("tiers_alignment_rank", Some(3.0)),
        ("breadth_above_sma50_pct", Some(70.0)),
        ("breakout_close_location", Some(1.0)),
        ("entry_pivot_distance_pct", Some(3.0)),
        ("sector_rs_strength", Some(0.8)),
        ("sector_return_today_pct", Some(5.0)),
        ("sector_hot_count", Some(3.0)),
    ];
    let at = card(Playbook::Brk, &inputs);
    assert_eq!(at.coverage_ppm, PPM);
    assert_eq!(f_of(&at, "sector_rs_strength"), Some(900_000));
    assert_eq!(at.score_ppm, Some(750_000));
    assert_eq!(at.grade, Grade::A);

    // 0.79999 → t = 0.899995, f 899_995 (× 100_000 = 89_999.5k): Σ = 749_999.5k → ⌊⌋
    // 749_999 → B.
    let at_sector = inputs
        .iter()
        .position(|(id, _)| *id == "sector_rs_strength")
        .expect("the sector RS row");
    inputs[at_sector] = ("sector_rs_strength", Some(0.799_99));
    let below = card(Playbook::Brk, &inputs);
    assert_eq!(f_of(&below, "sector_rs_strength"), Some(899_995));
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
        assert_eq!(BRK[0].norm.f_ppm(bad), None);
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
    // Only rvol is known, 6× on the Band's fall: 1 − 0.7 × (6 − 5)/(10 − 5) = 0.86; coverage
    // 120_000, recorded low → the score's grade, A (rule .8).
    assert_eq!(c.score_ppm, Some(860_000));
    assert_eq!(c.coverage_ppm, 120_000);
    assert_eq!(c.grade, Grade::A);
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
fn every_linear_normalization_is_monotone_and_spans_zero_to_one() {
    for (_, _, rows) in all_tables() {
        for row in rows {
            let Norm::Linear { zero_at, one_at } = row.norm else {
                continue;
            };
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

/// §4-4's tent (Norm::Band): 0 at or under 1.0×, up to 1 at 1.5×, 1 through 5×, down to 0.3 at
/// 10× and 0.3 beyond — on the breakout and PB-MOM volume rows; PB-MOM's change rises 3 → 8 %,
/// holds to 15 % and falls to 0.3 at 30 % [U].
#[test]
fn band_is_a_tent_with_a_plateau() {
    let rvol = BRK
        .iter()
        .find(|row| row.id == "rvol_tod")
        .expect("rvol")
        .norm;
    assert_eq!(
        rvol,
        Norm::Band {
            zero_at: 1.0,
            full_from: 1.5,
            full_to: 5.0,
            floor_at: 10.0,
            floor_ppm: 300_000,
        }
    );
    for (raw, f) in [
        (0.5, 0),
        (1.0, 0),
        (1.25, 500_000),
        (1.5, PPM),
        (3.0, PPM),
        (5.0, PPM),
        (7.5, 650_000),
        (10.0, 300_000),
        (50.0, 300_000),
    ] {
        assert_eq!(rvol.f_ppm(raw), Some(f), "{raw}");
    }
    // Rising, flat, falling, flat — never above 1, never under the floor past the plateau.
    let mut previous = 0;
    for step in 0..=1_200 {
        let raw = f64::from(step) / 100.0;
        let f = rvol.f_ppm(raw).expect("finite");
        if raw <= 5.0 {
            assert!(f >= previous, "not rising at {raw}");
        } else {
            assert!(
                f <= previous && f >= 300_000,
                "not falling to the floor at {raw}"
            );
        }
        previous = f;
    }
    assert!(rvol.higher_is_better());
    for (playbook, _, rows) in all_tables() {
        for row in rows {
            let banded = matches!(row.norm, Norm::Band { .. });
            // Rule .7: the tiers rank is a band on PB-PULL and PB-BRK-PB (PULLBACK_IN_UPTREND
            // full, ALIGNED_UP half), linear on PB-BRK.
            let expected = row.id == "rvol_tod"
                || (playbook == Playbook::Mom && row.id == "intraday_change_pct")
                || (row.id == "tiers_alignment_rank" && playbook != Playbook::Brk);
            assert_eq!(banded, expected, "{} {}", playbook.code(), row.id);
        }
    }
    let change = MOM
        .iter()
        .find(|row| row.id == "intraday_change_pct")
        .expect("change")
        .norm;
    for (raw, f) in [
        (3.0, 0),
        (5.5, 500_000),
        (8.0, PPM),
        (15.0, PPM),
        (30.0, 300_000),
    ] {
        assert_eq!(change.f_ppm(raw), Some(f), "{raw}");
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
    let inputs = [
        ("rvol_tod", Some(1.25)), // Band rise (1.25−1)/(1.5−1) = 0.5 × 150_000 =  75_000
        ("base_contractions", Some(4.0)), // 1.0                               ×  30_000 =  30_000
        ("base_last_contraction_pct", Some(9.0)), // (9−15)/(3−15) = 0.5               ×  60_000 =  30_000
        ("base_volume_dryup_ratio", None),        // unknown, out of both sums (30_000)
        ("rs_3m_vs_market_pp", Some(20.0)), // 1.0                               ×  77_000 =  77_000
        ("rs_3m_vs_sector_pp", Some(5.0)),  // 0.5                               ×  55_000 =  27_500
        ("high52w_nearness", Some(0.85)),   // (0.85−0.7)/(1−0.7) = 0.5          ×  88_000 =  44_000
        ("breadth_above_sma50_pct", Some(50.0)), // 0.5                               ×  80_000 =  40_000
        ("breakout_close_location", Some(0.75)), // 0.5                               ×  40_000 =  20_000
        ("entry_pivot_distance_pct", Some(0.0)), // at the pivot = 1.0                × 120_000 = 120_000
    ];
    let c = card(Playbook::Brk, &inputs);
    // Trend ×3 (70_000) and sector heat ×3 (200_000) not supplied, out of both sums.
    // Σ w·f = 463_500 (×10⁶), Σ w = 700_000 → 0.662142… → 662_142 → B.
    assert_eq!(f_of(&c, "rvol_tod"), Some(500_000));
    assert_eq!(f_of(&c, "high52w_nearness"), Some(500_000));
    assert_eq!(
        status_of(&c, "base_volume_dryup_ratio"),
        IndicatorStatus::Unknown
    );
    assert_eq!(
        status_of(&c, "sector_rs_strength"),
        IndicatorStatus::NotSupplied
    );
    assert_eq!(c.score_ppm, Some(662_142));
    assert_eq!(c.coverage_ppm, 700_000);
    assert_eq!(c.grade, Grade::B);
    assert_eq!(c.risk_tier_ppm, 1_000_000);
    assert_eq!(c.rule, SCORE_RULE);
    assert_eq!(c.playbook, Playbook::Brk);
    assert_eq!(c.score, Some(0.662_142));

    // The same readings in a RANGE set (§4-2: pivot distance 0.150, base 0.140, RS 0.190):
    // Σ w·f = 483_250, Σ w = 715_000 → 675_874.
    let range =
        score::score_in(Playbook::Brk, Some(RegimeBucket::Range), &inputs, &[]).expect("a set");
    assert_eq!(range.score_ppm, Some(675_874));
    assert_eq!(range.coverage_ppm, 715_000);
}

#[test]
fn worked_pb_brk_pb() {
    let c = card(
        Playbook::BrkPb,
        &[
            ("breakout_volume_multiple", Some(2.0)), // 2.0× = the 1.4→2.0 anchor's 1.0  × 150_000 = 150_000
            ("pullback_volume_ratio", Some(0.7)), // (0.7−1)/(0.4−1) = 0.5             ×  80_000 =  40_000
            ("pullback_depth_atr", Some(1.5)), // (1.5−2.5)/(0.5−2.5) = 0.5         × 120_000 =  60_000
            ("pullback_holds_breakout_low", Some(1.0)), // held                              ×  80_000 =  80_000
            ("rs_3m_vs_market_pp", Some(10.0)), // 0.5                               ×  82_000 =  41_000
            // rs_3m_vs_sector_pp not supplied (68_000 out of both sums)
            ("trend_d1_hh_hl", Some(1.0)), // 1.0                               ×  20_000 =  20_000
            ("tiers_alignment_rank", Some(2.0)), // PULLBACK_IN_UPTREND = the peak 1.0 ×  20_000 =  20_000
            ("m5_reclaim_strength_atr", Some(0.25)), // 0.25                              ×  70_000 =  17_500
            ("breadth_above_sma50_pct", Some(50.0)), // 0.5                               ×  50_000 =  25_000
        ],
    );
    // SMA50 slope (60_000) and sector heat ×3 (200_000) not supplied either.
    // Σ w·f = 453_500, Σ w = 672_000 → 0.674851… → 674_851 → B.
    assert_eq!(
        status_of(&c, "rs_3m_vs_sector_pp"),
        IndicatorStatus::NotSupplied
    );
    assert_eq!(f_of(&c, "pullback_volume_ratio"), Some(500_000));
    assert_eq!(c.score_ppm, Some(674_851));
    assert_eq!(c.coverage_ppm, 672_000);
    assert_eq!(c.grade, Grade::B);
}

#[test]
fn worked_pb_pull() {
    let c = card(
        Playbook::Pull,
        &[
            ("zone_evidence_count", Some(4.0)),     // 1.0  ×  70_000 =  70_000
            ("zone_timeframe_count", Some(2.0)),    // 0.5  ×  70_000 =  35_000
            ("zone_hold_at_e", Some(0.5)),          // 0.5  ×  60_000 =  30_000
            ("trend_d1_hh_hl", Some(1.0)),          // 1.0  ×  33_000 =  33_000
            ("tiers_alignment_rank", Some(3.0)),    // ALIGNED_UP 0.5 × 33_000 = 16_500
            ("trend_w1_hh_hl", Some(0.0)),          // 0    ×  66_000 =       0
            ("trend_sma50_slope_pct", Some(2.5)),   // 0.5  ×  88_000 =  44_000
            ("pullback_volume_ratio", Some(0.4)),   // 1.0  ×  70_000 =  70_000
            ("no_news_window", Some(1.0)),          // 1.0  ×  40_000 =  40_000
            ("rs_3m_vs_market_pp", Some(f64::NAN)), // non-finite, out (45_000)
            ("rs_3m_vs_sector_pp", Some(10.0)),     // 1.0  ×  45_000 =  45_000
            ("next_resistance_r", Some(2.0)),       // 0.5  ×  60_000 =  30_000
        ],
    );
    // 52w nearness (60_000), breadth (60_000) and sector heat ×3 (200_000) not supplied.
    // Σ w·f = 413_500, Σ w = 635_000 → 0.651181… → 651_181 → B.
    assert_eq!(
        status_of(&c, "rs_3m_vs_market_pp"),
        IndicatorStatus::NonFinite
    );
    assert_eq!(f_of(&c, "trend_w1_hh_hl"), Some(0));
    assert_eq!(f_of(&c, "tiers_alignment_rank"), Some(500_000));
    assert_eq!(c.score_ppm, Some(651_181));
    assert_eq!(c.coverage_ppm, 635_000);
    assert_eq!(c.grade, Grade::B);
    assert_eq!(c.apply_tier(400), 400);
}

#[test]
fn worked_pb_rev() {
    let c = card(
        Playbook::Rev,
        &[
            ("capitulation_volume_multiple", Some(2.75)), // (2.75−1.5)/(4−1.5) = 0.5 × 250_000 = 125_000
            ("m5_reclaim_strength_atr", Some(1.0)), // 1.0                      × 120_000 = 120_000
            ("zone_evidence_count", Some(2.5)),     // (2.5−1)/(4−1) = 0.5      ×  80_000 =  40_000
            ("zone_timeframe_count", Some(1.0)),    // 0                        ×  80_000 =       0
            ("no_news_window", None),               // unknown (100_000)
            ("breadth_above_sma50_pct", None),      // unknown (80_000)
            ("rs_3m_vs_market_pp", Some(0.0)),      // 0                        ×  30_000 =       0
            ("rs_3m_vs_sector_pp", Some(0.0)),      // 0                        ×  30_000 =       0
            ("trend_w1_hh_hl", Some(0.0)),          // 0                        ×  80_000 =       0
        ],
    );
    // Sector heat ×3 not supplied (150_000 out of both sums).
    // Σ w·f = 285_000, Σ w = 670_000 → 0.425373… → 425_373 → C.
    assert_eq!(c.score_ppm, Some(425_373));
    assert_eq!(c.coverage_ppm, 670_000);
    assert_eq!(c.grade, Grade::C);
    assert!(!c.coverage_low);
    assert_eq!(c.risk_tier_ppm, 750_000);
}

#[test]
fn worked_pb_mom() {
    let c = card(
        Playbook::Mom,
        &[
            ("catalyst_today", Some(1.0)), // 1.0                         × 250_000 = 250_000
            ("rvol_tod", Some(7.5)),       // Band fall 1 − 0.7 × 0.5 = 0.65 × 120_000 =  78_000
            ("intraday_rank", Some(1.0)),  // the top = 1.0               ×  30_000 =  30_000
            ("intraday_change_pct", Some(5.5)), // Band rise (5.5−3)/(8−3) = 0.5 ×  30_000 =  15_000
            ("sector_leader_rank", Some(3.0)), // (3−5)/(1−5) = 0.5           × 120_000 =  60_000
            ("vwap_position_sigma", Some(0.5)), // 0.5                         × 150_000 =  75_000
            ("high52w_nearness", Some(0.85)), // 0.5                         ×  50_000 =  25_000
            ("rs_3m_vs_market_pp", Some(10.0)), // 0.5                         ×  50_000 =  25_000
            ("sector_return_today_pct", Some(5.0)), // 5 % = 1.0                   ×  80_000 =  80_000
            ("sector_hot_count", Some(1.5)), // 1.5/3 = 0.5                 ×  50_000 =  25_000
            ("sector_rs_strength", Some(-0.1)), // (−0.1+1)/2 = 0.45           ×  70_000 =  31_500
        ],
    );
    // Σ w·f = 694_500, Σ w = 1_000_000 → 694_500 → B.
    assert_eq!(f_of(&c, "rvol_tod"), Some(650_000));
    assert_eq!(f_of(&c, "sector_rs_strength"), Some(450_000));
    assert_eq!(c.score_ppm, Some(694_500));
    assert_eq!(c.coverage_ppm, PPM);
    assert_eq!(c.coverage, 1.0);
    assert_eq!(c.grade, Grade::B);
    assert!(c.unrecognized.is_empty());
}

/// ec's §15 card reads a row's group from its id alone (`score::group_of`): every table states
/// one group per id, and `group_of` gives it; an id no table reads has none.
#[test]
fn every_id_has_one_group() {
    let mut seen: std::collections::BTreeMap<&str, &str> = std::collections::BTreeMap::new();
    for (playbook, bucket, rows) in all_tables() {
        for row in rows {
            let group = *seen.entry(row.id).or_insert(row.group);
            assert_eq!(
                group, row.group,
                "{} is {group} in one table and {} in {playbook:?} {bucket:?}",
                row.id, row.group
            );
            assert_eq!(group_of(row.id), Some(row.group));
        }
    }
    assert_eq!(group_of("no_such_row"), None);
}

/// SB-64: a record row is no table's row, is never reported unrecognized, and leaves the score
/// and the coverage as they are (weight 0).
#[test]
fn record_rows_are_never_scored() {
    for (playbook, bucket, rows) in all_tables() {
        for (id, _) in score::RECORD_ROWS {
            assert!(
                !rows.iter().any(|row| row.id == id),
                "{id} is a row of {playbook:?} {bucket:?}"
            );
        }
    }
    let base = score::score(Playbook::Pull, &[("trend_d1_hh_hl", Some(1.0))]).expect("a table");
    let with = score::score(
        Playbook::Pull,
        &[
            ("trend_d1_hh_hl", Some(1.0)),
            ("sector_index_intraday_pct", Some(2.5)),
            ("book_age_ms", None),
        ],
    )
    .expect("a table");
    assert_eq!(with.score_ppm, base.score_ppm);
    assert_eq!(with.coverage_ppm, base.coverage_ppm);
    assert!(with.unrecognized.is_empty(), "{:?}", with.unrecognized);
    assert_eq!(score::record_scale("short_volume_ratio"), Some(6));
    assert_eq!(score::record_scale("trend_d1_hh_hl"), None);
}

/// FIX-1025 C6(a): every V2 table — one per playbook, PB-EVT's included — sums to exactly 10⁶,
/// its groups (the setup's key indicators) at equal weight (10⁶ ÷ the groups, one ppm of
/// remainder at most), every row weighted, ids unique, each id in the one group it has under V1,
/// and its story weight `w` a share under 1.
#[test]
fn every_v2_table_sums_to_one_at_equal_group_weights() {
    assert_eq!(SCORE_RULE_V2, "playbook_score.2026-10-25.10");
    let tables = all_tables_v2();
    assert_eq!(tables.len(), Playbook::ALL.len());
    for (playbook, table) in tables {
        let at = playbook.code();
        let sum: u32 = table.rows.iter().map(|row| row.weight_ppm).sum();
        assert_eq!(sum, PPM, "{at}");
        assert!(table.rows.iter().all(|row| row.weight_ppm > 0), "{at}");
        for (i, a) in table.rows.iter().enumerate() {
            assert!(
                table.rows[i + 1..].iter().all(|b| b.id != a.id),
                "{at} {}",
                a.id
            );
            assert_eq!(group_of(a.id), Some(a.group), "{at} {}", a.id);
        }
        let groups = group_weights(table.rows);
        let most = groups
            .iter()
            .map(|(_, weight)| *weight)
            .max()
            .expect("a group");
        let least = groups
            .iter()
            .map(|(_, weight)| *weight)
            .min()
            .expect("a group");
        assert!(most - least <= 1, "{at}: {groups:?}");
        assert!(table.w_story_ppm > 0 && table.w_story_ppm < PPM, "{at}");
    }
    // PB-RET reads PB-BRK-PB's table, as under V1; PB-EVT has one: the catalyst's freshness, the
    // day's volume surge and the gap held.
    assert!(std::ptr::eq(
        table_v2(Playbook::Ret),
        table_v2(Playbook::BrkPb)
    ));
    let evt: Vec<&str> = table_v2(Playbook::Evt)
        .rows
        .iter()
        .map(|row| row.id)
        .collect();
    assert_eq!(evt, ["catalyst_today", "rvol_tod", "vwap_position_sigma"]);
}

/// FIX-1025 C6(b): the table set follows the package's pin — none is the frozen V1 (its rules,
/// its regime tables, no PB-EVT table), V2 one table per playbook for every regime.
#[test]
fn the_table_set_follows_its_pin() {
    assert_eq!(ScoreTables::default(), ScoreTables::V1);
    assert_eq!(ScoreTables::of_pin(None), ScoreTables::V1);
    assert_eq!(ScoreTables::of_rule(SCORE_RULE), ScoreTables::V1);
    assert_eq!(ScoreTables::of_rule(SCORE_RULE_V2), ScoreTables::V2);
    assert_eq!(ScoreTables::V1.rule(), SCORE_RULE);
    assert_eq!(ScoreTables::V2.rule(), SCORE_RULE_V2);
    assert_eq!(
        ScoreTables::V1.story_rule(),
        stock_strategy::playbook::story::STORY_RULE
    );
    assert_eq!(
        ScoreTables::V2.story_rule(),
        stock_strategy::playbook::story::STORY_RULE_V2
    );
    assert!(ScoreTables::V1.table(Playbook::Evt, None).is_none());
    for playbook in Playbook::ALL {
        for bucket in [None, Some(RegimeBucket::Range)] {
            assert_eq!(
                ScoreTables::V1.table(playbook, bucket),
                table_in(playbook, bucket)
            );
            assert_eq!(
                ScoreTables::V2.table(playbook, bucket),
                Some(table_v2(playbook).rows)
            );
        }
    }
}

/// FIX-1025 C6(a): a V2 card reads the stock's own story at its table's `w` — PB-PULL (`w` 0.30)
/// with `S = 0` in force reads `C = 0.7 × P`; PB-EVT (`w` 0.50) is scored at all, `C = 0.5 × P`.
/// The V1 card of the same readings is the unversioned call's.
#[test]
fn a_v2_card_reads_the_stock_story_at_its_table_w() {
    use stock_strategy::playbook::story::{
        ADVERSE_CLEAR, EARN_GROWTH, QUALITY, SMART_MONEY_UD, STORY_RULE_V2, StoryContext,
    };
    // Four of the stock's seven items known at f = 0: coverage 0.5, in force, `S = 0`.
    let story: Vec<(&str, &'static str, u32)> = vec![
        (EARN_GROWTH, "TEST", 0),
        (QUALITY, "TEST", 0),
        (ADVERSE_CLEAR, "TEST", 0),
        (SMART_MONEY_UD, "TEST", 0),
    ];
    let pull: Vec<(&str, &'static str, u32)> = vec![("trend_d1_hh_hl", "TEST", 800_000)];
    let v2 = score::score_combined_in(
        ScoreTables::V2,
        MarketId::Kr,
        Playbook::Pull,
        Some(RegimeBucket::Range),
        (&[], &pull),
        (&[], &story),
    )
    .expect("a V2 table");
    assert_eq!(v2.rule, SCORE_RULE_V2);
    let s = v2.story.as_ref().expect("the story beside it");
    assert_eq!(s.rule, STORY_RULE_V2);
    assert_eq!(s.context, StoryContext::Stock);
    assert_eq!(s.w_ppm, 300_000);
    assert_eq!(s.coverage_ppm, 500_000);
    assert!(s.in_force());
    assert_eq!(v2.playbook_score_ppm, Some(800_000));
    assert_eq!(v2.score_ppm, Some(560_000));
    assert_eq!(
        v2.grade_story.as_ref().expect("the grade card").context,
        StoryContext::Grade
    );

    let evt: Vec<(&str, &'static str, u32)> = vec![("catalyst_today", "TEST", 1_000_000)];
    assert!(
        score::score_combined_in(
            ScoreTables::V1,
            MarketId::Kr,
            Playbook::Evt,
            None,
            (&[], &evt),
            (&[], &story)
        )
        .is_none()
    );
    let evt = score::score_combined_in(
        ScoreTables::V2,
        MarketId::Kr,
        Playbook::Evt,
        None,
        (&[], &evt),
        (&[], &story),
    )
    .expect("PB-EVT's V2 table");
    assert_eq!(evt.story.as_ref().expect("story").w_ppm, 500_000);
    assert_eq!(evt.playbook_score_ppm, Some(1_000_000));
    assert_eq!(evt.score_ppm, Some(500_000));

    let v1 = score::score_combined_in(
        ScoreTables::V1,
        MarketId::Kr,
        Playbook::Pull,
        None,
        (&[], &pull),
        (&[], &story),
    );
    assert_eq!(
        v1,
        score::score_combined(Playbook::Pull, None, (&[], &pull), (&[], &story))
    );
    assert_eq!(v1.expect("a V1 table").rule, SCORE_RULE);
}

/// The V3 set (2026-10-26): every table sums to 10⁶ at equal groups, one group per id; PB-PULL and
/// PB-BRK-PB (PB-RET) read the SMA200 extension where V2 read the 3-month RS, PB-BRK keeps the
/// 52-week nearness alone, PB-REV / PB-MOM / PB-EVT are V2's.
#[test]
fn every_v3_table_sums_to_one_and_the_pullbacks_read_the_extension() {
    assert_eq!(SCORE_RULE_V3, "playbook_score.2026-10-26.11");
    for (playbook, table) in all_tables_v3() {
        let at = playbook.code();
        let sum: u32 = table.rows.iter().map(|row| row.weight_ppm).sum();
        assert_eq!(sum, PPM, "{at}");
        for (i, a) in table.rows.iter().enumerate() {
            assert!(table.rows[i + 1..].iter().all(|b| b.id != a.id), "{at}");
            assert_eq!(group_of(a.id), Some(a.group), "{at} {}", a.id);
        }
        let groups = group_weights(table.rows);
        let most = groups.iter().map(|(_, w)| *w).max().expect("a group");
        let least = groups.iter().map(|(_, w)| *w).min().expect("a group");
        assert!(most - least <= 1, "{at}: {groups:?}");
        let ids: Vec<&str> = table.rows.iter().map(|row| row.id).collect();
        assert!(!ids.contains(&"rs_3m_vs_market_pp"), "{at}");
        assert!(!ids.contains(&"rs_3m_vs_sector_pp"), "{at}");
    }
    for playbook in [Playbook::Pull, Playbook::BrkPb, Playbook::Ret] {
        let row = table_v3(playbook)
            .rows
            .iter()
            .find(|row| row.id == score::SMA200_EXTENSION_PCT)
            .expect("the extension row");
        // 0 at −10 %, 1 from 0 through 15 %, 0 again from 35 %.
        assert_eq!(row.norm.f_ppm(-10.0), Some(0));
        assert_eq!(row.norm.f_ppm(0.0), Some(PPM));
        assert_eq!(row.norm.f_ppm(15.0), Some(PPM));
        assert_eq!(row.norm.f_ppm(25.0), Some(500_000));
        assert_eq!(row.norm.f_ppm(40.0), Some(0));
    }
    assert!(
        table_v3(Playbook::Brk)
            .rows
            .iter()
            .any(|row| row.id == "high52w_nearness")
    );
    for playbook in [Playbook::Rev, Playbook::Mom, Playbook::Evt] {
        assert!(std::ptr::eq(table_v3(playbook), table_v2(playbook)));
    }
    for bucket in [None, Some(RegimeBucket::Range)] {
        assert_eq!(
            ScoreTables::V3.table(Playbook::Pull, bucket),
            Some(table_v3(Playbook::Pull).rows)
        );
    }
}

/// The V3 set counts an unknown row at 0.5 with its weight (정민님 10-26 "모르는건 중립"): PB-PULL
/// with one row known (`trend_d1_hh_hl` 41,667 at 0.8) reads
/// `P = ⌊(41,667 × 0.8 + 958,333 × 0.5) × 10⁶ / 10⁶⌋ = 512,500` (V2 would read 800,000 on that
/// row alone), coverage 41,667, every other row still `UNKNOWN`/`NOT_SUPPLIED` on the card. KR's
/// story with earnings growth known at 1 reads `S = ⌊(166,667 + 833,333 × 0.5)⌋ = 583,333`, in
/// force at that coverage, `C = ⌊0.3 × 583,333 + 0.7 × 512,500⌋ = 533,749` — grade C. No known
/// row at all is no score.
#[test]
fn a_v3_card_counts_the_unknown_rows_neutral() {
    use stock_strategy::playbook::story::{
        EARN_GROWTH, EARN_SURPRISE, SMART_MONEY_NET, STORY_RULE_V3, StoryContext,
    };
    let pull: Vec<(&str, &'static str, u32)> = vec![("trend_d1_hh_hl", "TEST", 800_000)];
    let none: Vec<(&str, &'static str, u32)> = Vec::new();
    let card = score::score_combined_in(
        ScoreTables::V3,
        MarketId::Kr,
        Playbook::Pull,
        None,
        (&[("no_news_window", None)], &pull),
        (&[], &none),
    )
    .expect("a V3 table");
    assert_eq!(card.rule, SCORE_RULE_V3);
    assert_eq!(card.playbook_score_ppm, Some(512_500));
    assert_eq!(card.coverage_ppm, 41_667);
    assert_eq!(card.score_ppm, Some(512_500), "no story item known: C = P");
    assert_eq!(status_of(&card, "no_news_window"), IndicatorStatus::Unknown);
    assert_eq!(
        status_of(&card, "zone_hold_at_e"),
        IndicatorStatus::NotSupplied
    );
    assert_eq!(
        f_of(&card, "no_news_window"),
        None,
        "the card shows no made-up f"
    );
    let v2 = score::score_combined_in(
        ScoreTables::V2,
        MarketId::Kr,
        Playbook::Pull,
        None,
        (&[], &pull),
        (&[], &none),
    )
    .expect("a V2 table");
    assert_eq!(
        v2.playbook_score_ppm,
        Some(800_000),
        "V2 still renormalizes"
    );

    let story: Vec<(&str, &'static str, u32)> = vec![(EARN_GROWTH, "TEST", 1_000_000)];
    let card = score::score_combined_in(
        ScoreTables::V3,
        MarketId::Kr,
        Playbook::Pull,
        None,
        (&[], &pull),
        (
            &[(EARN_SURPRISE, Some(50.0)), (SMART_MONEY_NET, Some(20.0))],
            &story,
        ),
    )
    .expect("a V3 table");
    let s = card.story.as_ref().expect("the story");
    assert_eq!(s.rule, STORY_RULE_V3);
    assert_eq!(s.context, StoryContext::StockKrV3);
    assert_eq!(s.score_ppm, Some(583_333));
    assert!(s.in_force(), "a V3 story with a score is in force");
    assert!(
        s.per_item
            .iter()
            .all(|item| item.id != EARN_SURPRISE && item.id != SMART_MONEY_NET),
        "KR's V3 story reads neither the surprise nor the net buying"
    );
    assert_eq!(card.score_ppm, Some(533_749));
    assert_eq!(card.grade, Grade::C);

    let us = score::score_combined_in(
        ScoreTables::V3,
        MarketId::Us,
        Playbook::Pull,
        None,
        (&[], &pull),
        (&[], &story),
    )
    .expect("a V3 table");
    let s = us.story.as_ref().expect("the story");
    assert_eq!(s.context, StoryContext::StockUsV3);
    assert!(s.per_item.iter().any(|item| item.id == EARN_SURPRISE));
    assert!(s.per_item.iter().all(|item| item.id != SMART_MONEY_NET));
    // The grade card beside it is the US's own grade table (`stock-grade.2026-11-03.1`).
    assert_eq!(
        us.grade_story.as_ref().expect("the grade card").context,
        StoryContext::GradeUs
    );

    let blank = score::score_combined_in(
        ScoreTables::V3,
        MarketId::Kr,
        Playbook::Pull,
        None,
        (&[], &none),
        (&[], &none),
    )
    .expect("a V3 table");
    assert_eq!(
        blank.score_ppm, None,
        "no known row: no score, neutral or not"
    );
    assert_eq!(blank.grade, Grade::D);
}

/// The V4 set (2026-10-29, the grade diagnosis's G2): V3's tables row for row, unknown neutral,
/// and the stock story without the up/down volume — KR earnings growth and quality 1/2 · the
/// catalyst and the adverse filings 1/2; US earnings growth and quality 1/3 · the surprise 1/3 ·
/// the catalyst and the adverse filings 1/3. A PB-PULL card (`trend_d1_hh_hl` f 0.8, the rest
/// neutral: `P = 512,500`) with earnings growth known at 1 and the up/down volume supplied at 1.5
/// (f 1 if it were read): US `S = ⌊166,667 + 833,333 × 0.5⌋ = 583,333`, `C = ⌊0.3 × 583,333 +
/// 0.7 × 512,500⌋ = 533,749`; KR `S = 250,000 + 750,000 × 0.5 = 625,000`, `C = 546,250`.
#[test]
fn the_v4_set_reads_v3s_tables_and_a_story_without_the_up_down_volume() {
    use stock_strategy::playbook::story::{
        ADVERSE_CLEAR, CATALYST_FILING, EARN_GROWTH, EARN_SURPRISE, QUALITY, SMART_MONEY_UD,
        STORY_RULE_V4, StoryContext,
    };
    assert_eq!(SCORE_RULE_V4, "playbook_score.2026-10-29.12");
    assert_eq!(STORY_RULE_V4, "story.2026-10-29.6");
    assert_eq!(ScoreTables::of_rule(SCORE_RULE_V4), ScoreTables::V4);
    assert_eq!(ScoreTables::V4.rule(), SCORE_RULE_V4);
    assert_eq!(ScoreTables::V4.story_rule(), STORY_RULE_V4);
    assert_eq!(ScoreTables::V4.unknown_rule(), score::UnknownRule::Neutral);
    for playbook in Playbook::ALL {
        for bucket in [None, Some(RegimeBucket::HighVol)] {
            assert_eq!(
                ScoreTables::V4.table(playbook, bucket),
                ScoreTables::V3.table(playbook, bucket),
                "{playbook:?}"
            );
        }
    }
    let weights = |context: StoryContext| {
        context
            .table()
            .iter()
            .map(|row| (row.id, row.weight_ppm))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        weights(StoryContext::StockKrV4),
        [
            (EARN_GROWTH, 250_000),
            (QUALITY, 250_000),
            (CATALYST_FILING, 250_000),
            (ADVERSE_CLEAR, 250_000)
        ]
    );
    assert_eq!(
        weights(StoryContext::StockUsV4),
        [
            (EARN_GROWTH, 166_667),
            (QUALITY, 166_667),
            (EARN_SURPRISE, 333_333),
            (CATALYST_FILING, 166_667),
            (ADVERSE_CLEAR, 166_666)
        ]
    );
    let pull: Vec<(&str, &'static str, u32)> = vec![("trend_d1_hh_hl", "TEST", 800_000)];
    let story: Vec<(&str, &'static str, u32)> = vec![(EARN_GROWTH, "TEST", 1_000_000)];
    for (market, context, s_ppm, c_ppm) in [
        (MarketId::Us, StoryContext::StockUsV4, 583_333, 533_749),
        (MarketId::Kr, StoryContext::StockKrV4, 625_000, 546_250),
    ] {
        let card = score::score_combined_in(
            ScoreTables::V4,
            market,
            Playbook::Pull,
            None,
            (&[], &pull),
            (&[(SMART_MONEY_UD, Some(1.5))], &story),
        )
        .expect("a V4 table");
        assert_eq!(card.rule, SCORE_RULE_V4);
        assert_eq!(card.playbook_score_ppm, Some(512_500));
        let s = card.story.as_ref().expect("the story");
        assert_eq!((s.rule, s.context), (STORY_RULE_V4, context));
        assert!(s.in_force(), "a V4 story with a score is in force");
        assert!(s.per_item.iter().all(|item| item.id != SMART_MONEY_UD));
        assert_eq!(s.score_ppm, Some(s_ppm), "{market:?}");
        assert_eq!(card.score_ppm, Some(c_ppm), "{market:?}");
    }
}
