//! Golden: `policies::focus` — `STRATEGY.md` §4-1 집중관찰 구간, the pure half.
//!
//! The lot of every case: entry 1,500, stop (`H`) 1,400, `X` 1,450, R 100,
//! entry ATR 30, band `0.3 ATR` = 9.

use stock_domain::numeric::Price;
use stock_position::policies::focus::{
    FocusEvent, FocusLevel, LevelKind, NextTakeProfit, Observation, anticipatory_streak, band,
    focus_events, in_zone, kinds_near, next_focus, next_take_profit,
};
use stock_position::{LadderStage, Ratio, Tp1Anchor};

fn px(raw: i64) -> Price {
    Price::new(raw, 0).expect("price")
}

fn levels() -> Vec<FocusLevel> {
    vec![
        FocusLevel {
            kind: LevelKind::TakeProfit,
            price: px(1_600),
        },
        FocusLevel {
            kind: LevelKind::Ladder,
            price: px(1_470),
        },
        FocusLevel {
            kind: LevelKind::Invalidation,
            price: px(1_450),
        },
        FocusLevel {
            kind: LevelKind::HardStop,
            price: px(1_400),
        },
    ]
}

#[test]
fn the_band_is_the_atr_multiple_rounded_up() {
    let three_tenths = Ratio::new(3, 10).expect("ratio");
    assert_eq!(band(three_tenths, px(30)).expect("band"), 9);
    assert_eq!(band(three_tenths, px(31)).expect("band"), 10, "9.3 → 10");
}

#[test]
fn a_zone_is_both_sides_of_the_level_inclusive() {
    for (price, inside) in [
        (1_390, false),
        (1_391, true),
        (1_400, true),
        (1_409, true),
        (1_410, false),
    ] {
        assert_eq!(in_zone(px(1_400), 9, px(price)), inside, "{price}");
    }
}

#[test]
fn the_kinds_near_a_price_come_in_section_4_1_order() {
    assert_eq!(
        kinds_near(&levels(), 9, px(1_405)).expect("near"),
        vec![LevelKind::HardStop]
    );
    // X's zone is 1,441 … 1,459 and the leg's 1,461 … 1,479: 1,459 is in the
    // first, 1,460 in neither.
    assert_eq!(
        kinds_near(&levels(), 9, px(1_459)).expect("near"),
        vec![LevelKind::Invalidation]
    );
    assert!(
        kinds_near(&levels(), 9, px(1_460))
            .expect("near")
            .is_empty()
    );
    // A wider band overlaps two zones: reported in LevelKind order, not
    // level order.
    assert_eq!(
        kinds_near(&levels(), 15, px(1_460)).expect("near"),
        vec![LevelKind::Invalidation, LevelKind::Ladder]
    );
    assert_eq!(
        kinds_near(&levels(), 9, px(1_595)).expect("near"),
        vec![LevelKind::TakeProfit]
    );
    let other_scale = [FocusLevel {
        kind: LevelKind::HardStop,
        price: Price::new(140_000, 2).expect("price"),
    }];
    assert!(kinds_near(&other_scale, 9, px(1_400)).is_err());
}

#[test]
fn a_print_only_enters_and_a_close_enters_and_leaves() {
    let stop = [LevelKind::HardStop];
    assert_eq!(
        next_focus(&[], Observation::Mark, &stop),
        vec![LevelKind::HardStop]
    );
    assert_eq!(
        next_focus(&stop, Observation::Mark, &[]),
        vec![LevelKind::HardStop],
        "a print never leaves"
    );
    assert_eq!(
        next_focus(&stop, Observation::Mark, &[LevelKind::Invalidation]),
        vec![LevelKind::HardStop, LevelKind::Invalidation]
    );
    assert!(next_focus(&stop, Observation::Close, &[]).is_empty());
    assert_eq!(
        next_focus(&stop, Observation::Close, &[LevelKind::Invalidation]),
        vec![LevelKind::Invalidation]
    );
}

#[test]
fn focus_events_are_exits_then_entries() {
    assert_eq!(
        focus_events(
            &[LevelKind::HardStop, LevelKind::Ladder],
            &[LevelKind::Invalidation, LevelKind::Ladder]
        ),
        vec![
            (FocusEvent::Exit, LevelKind::HardStop),
            (FocusEvent::Enter, LevelKind::Invalidation),
        ]
    );
    assert!(focus_events(&[LevelKind::Ladder], &[LevelKind::Ladder]).is_empty());
    assert_eq!(FocusEvent::Enter.code(), "FOCUS_ENTER");
    assert_eq!(FocusEvent::Exit.code(), "FOCUS_EXIT");
}

/// ① inside `X`'s zone: a close in the zone below `X` extends, anything else
/// resets.
#[test]
fn the_anticipatory_streak_counts_in_zone_closes_below_x() {
    let x = px(1_450);
    assert_eq!(anticipatory_streak(0, px(1_445), x, true), 1);
    assert_eq!(anticipatory_streak(2, px(1_449), x, true), 3);
    assert_eq!(anticipatory_streak(2, px(1_450), x, true), 0, "at X");
    assert_eq!(
        anticipatory_streak(2, px(1_440), x, false),
        0,
        "out of zone"
    );
    assert_eq!(anticipatory_streak(u32::MAX, px(1_445), x, true), u32::MAX);
}

#[test]
fn the_take_profit_ahead_follows_the_stage() {
    let tp = NextTakeProfit {
        entry: px(1_500),
        per_share_risk: px(100),
        tp1_r: Ratio::new(1, 1).expect("ratio"),
        tp1_anchor: Tp1Anchor::RMultiple,
        target_at_entry: None,
        tp2_r: Ratio::new(2, 1).expect("ratio"),
    };
    assert_eq!(
        next_take_profit(LadderStage::InitialRisk, &tp).expect("tp1"),
        Some(px(1_600))
    );
    assert_eq!(
        next_take_profit(LadderStage::Tp1Locked, &tp).expect("tp2"),
        Some(px(1_700))
    );
    assert_eq!(
        next_take_profit(LadderStage::Runner, &tp).expect("none"),
        None
    );
    let anchored = NextTakeProfit {
        tp1_anchor: Tp1Anchor::StructureTarget,
        target_at_entry: Some(px(1_560)),
        ..tp
    };
    assert_eq!(
        next_take_profit(LadderStage::InitialRisk, &anchored).expect("tp1"),
        Some(px(1_560)),
        "the effective TP1"
    );
}
