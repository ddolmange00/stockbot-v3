//! `stock_strategy::playbook::story` and the combined score (`plan/impl/FLOW-1018.md` §1-3, T1.3;
//! rules `story.2026-10-18.1`, `playbook_score.2026-10-18.9`): the context tables, the story score
//! over its known items, `C = w·S + (1 − w)·P` only while the story is in force, the moved row
//! counted once, the grade and the threshold read on `C`, and one run's columns as items.

use std::collections::BTreeMap;

use stock_domain::market::MarketId;
use stock_strategy::playbook::Playbook;
use stock_strategy::playbook::score::{Grade, IndicatorStatus, NO_NEWS_WINDOW, score_combined};
use stock_strategy::playbook::story::{
    ADVERSE_CLEAR, CATALYST_FILING, EARN_GROWTH, INSIDER_TREASURY, ITEMS, NEWS_SURGE, QUALITY,
    SMART_MONEY_NET, SMART_MONEY_UD, STORY_RULE, StoryContext, THEME_LEAD, readings, story,
};
use stock_strategy::policy_params::PPM;

type Inputs<'a> = Vec<(&'a str, Option<f64>)>;
type States<'a> = Vec<(&'a str, &'static str, u32)>;

/// PB-PULL's `P` known on one row at `f` (a state, every other row unsupplied): `P = f`.
fn pull_p(f_ppm: u32) -> States<'static> {
    vec![("trend_d1_hh_hl", "TEST", f_ppm)]
}

#[test]
fn context_table_rows_sum_to_one() {
    assert_eq!(STORY_RULE, "story.2026-10-18.1");
    for context in StoryContext::ALL {
        let table = context.table();
        let sum: u32 = table.iter().map(|row| row.weight_ppm).sum();
        assert_eq!(sum, PPM, "{context:?}");
        let mut ids: Vec<&str> = table.iter().map(|row| row.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), table.len(), "{context:?}: an item twice");
        assert!(ids.iter().all(|id| ITEMS.contains(id)), "{context:?}");
        assert!(context.w_story_ppm() < PPM);
    }
    assert_eq!(StoryContext::of(Playbook::Mom), StoryContext::Breakout);
    assert_eq!(StoryContext::of(Playbook::Pull), StoryContext::Pullback);
    assert_eq!(StoryContext::of(Playbook::Rev), StoryContext::Reversal);
    assert_eq!(StoryContext::of(Playbook::Evt), StoryContext::Event);
}

/// `S` reads the known items alone: PB-PULL's earnings growth +50 % (f 1, w 0.25) and a warn filing
/// (adverse clear 0, w 0.15) — `S = 0.25 / 0.40 = 0.625`, coverage 0.40, not in force.
#[test]
fn story_score_is_known_items_only() {
    let card = story(
        StoryContext::Pullback,
        &[
            (EARN_GROWTH, Some(50.0)),
            (ADVERSE_CLEAR, Some(0.0)),
            (NEWS_SURGE, None),
        ],
        &[],
    );
    assert_eq!(card.score_ppm, Some(625_000));
    assert_eq!(card.coverage_ppm, 400_000);
    assert!(!card.in_force());
    let unknown = card
        .per_item
        .iter()
        .filter(|item| item.f_ppm.is_none())
        .count();
    assert_eq!(unknown, 5, "five pullback items unknown");
}

/// Coverage under 0.5: `C = P`, the story recorded beside it.
#[test]
fn story_coverage_under_half_leaves_the_combined_score_at_p() {
    let story_items: Inputs = vec![(EARN_GROWTH, Some(0.0)), (ADVERSE_CLEAR, Some(1.0))];
    let card = score_combined(
        Playbook::Pull,
        None,
        (&[], &pull_p(800_000)),
        (&story_items, &[]),
    )
    .expect("a table");
    assert_eq!(card.playbook_score_ppm, Some(800_000));
    assert_eq!(card.score_ppm, Some(800_000));
    assert_eq!(card.grade, Grade::A);
    let story = card.story.as_ref().expect("the story beside it");
    assert_eq!(story.coverage_ppm, 400_000);
    assert!(!story.in_force());
}

/// In force (coverage 0.525) with `S = 0`: PB-PULL `C = 0.3 × 0 + 0.7 × P`. `P` 0.80 (A) reads C
/// 0.56 (B); `P` 0.45 (C) reads C 0.315 — under the 0.35 threshold: no entry, on `C`.
#[test]
fn grade_threshold_reads_the_combined_score() {
    let zero_story: Inputs = vec![
        (EARN_GROWTH, Some(0.0)),
        (ADVERSE_CLEAR, Some(0.0)),
        (SMART_MONEY_UD, Some(1.0)),
    ];
    let card = |p: u32| {
        score_combined(Playbook::Pull, None, (&[], &pull_p(p)), (&zero_story, &[]))
            .expect("a table")
    };
    let a = card(800_000);
    assert!(a.story.as_ref().expect("story").in_force());
    assert_eq!(a.playbook_score_ppm, Some(800_000));
    assert_eq!(a.score_ppm, Some(560_000));
    assert_eq!(a.grade, Grade::B);
    let c = card(450_000);
    assert_eq!(c.score_ppm, Some(315_000));
    assert_eq!(c.grade, Grade::D);
    assert!(!c.enters());
    assert_eq!(c.risk_tier_ppm, Grade::D.tier_ppm());
}

/// `C ≤ 1` in every context: both scores at 1 give exactly 1.
#[test]
fn combined_score_never_exceeds_one() {
    for (playbook, items) in [
        (
            Playbook::Brk,
            vec![
                (EARN_GROWTH, Some(99.0)),
                (THEME_LEAD, Some(0.0)),
                (SMART_MONEY_UD, Some(9.0)),
            ],
        ),
        (
            Playbook::Pull,
            vec![
                (EARN_GROWTH, Some(99.0)),
                (ADVERSE_CLEAR, Some(1.0)),
                (SMART_MONEY_UD, Some(9.0)),
            ],
        ),
        (
            Playbook::Rev,
            vec![(QUALITY, Some(1.0)), (INSIDER_TREASURY, Some(1.0))],
        ),
    ] {
        let p: States = match playbook {
            Playbook::Pull => pull_p(PPM),
            _ => vec![("rs_3m_vs_market_pp", "TEST", PPM)],
        };
        let card = score_combined(playbook, None, (&[], &p), (&items, &[])).expect("a table");
        assert!(
            card.story.as_ref().expect("story").in_force(),
            "{playbook:?}"
        );
        assert_eq!(card.score_ppm, Some(PPM), "{playbook:?}");
    }
}

/// `no_news_window` is counted once: in `S` (as `adverse_clear`) while the story is in force and
/// that item known — out of `P`'s sums — and in `P` otherwise.
#[test]
fn no_news_window_counts_once_in_s_not_p() {
    let p_inputs: Inputs = vec![(NO_NEWS_WINDOW, Some(1.0))];
    let in_force: Inputs = vec![
        (EARN_GROWTH, Some(50.0)),
        (ADVERSE_CLEAR, Some(1.0)),
        (SMART_MONEY_UD, Some(1.5)),
    ];
    let status = |card: &stock_strategy::playbook::score::ScoreCard| {
        card.per_indicator
            .iter()
            .find(|row| row.id == NO_NEWS_WINDOW)
            .map(|row| row.status)
            .expect("the row")
    };
    let moved = score_combined(
        Playbook::Pull,
        None,
        (&p_inputs, &pull_p(500_000)),
        (&in_force, &[]),
    )
    .expect("a table");
    assert_eq!(
        status(&moved),
        IndicatorStatus::CountedInStory(ADVERSE_CLEAR)
    );
    assert_eq!(
        moved.playbook_score_ppm,
        Some(500_000),
        "P without the moved row"
    );

    let weak: Inputs = vec![(ADVERSE_CLEAR, Some(1.0))];
    let kept = score_combined(
        Playbook::Pull,
        None,
        (&p_inputs, &pull_p(500_000)),
        (&weak, &[]),
    )
    .expect("a table");
    assert_eq!(status(&kept), IndicatorStatus::Known);
    assert!(
        kept.playbook_score_ppm > Some(500_000),
        "P with the row at f 1"
    );
    assert_eq!(kept.score_ppm, kept.playbook_score_ppm);
}

/// One run's columns as items (t1.md's table): a turnaround is f 1, a fall in revenue caps f at
/// 0.5, no positive filing / no theme / no cash quality are known zeros, one positive insider part
/// is 1, KR reads the net buying and US the 13F change, a missing column passes its cause.
#[test]
fn a_runs_columns_become_the_items() {
    let run = |cols: &[(&str, Result<f64, &str>)], market: MarketId| {
        let cols: BTreeMap<String, Result<f64, String>> = cols
            .iter()
            .map(|(field, value)| ((*field).to_owned(), value.map_err(str::to_owned)))
            .collect();
        readings(market, |field| {
            cols.get(field)
                .cloned()
                .unwrap_or_else(|| Err("INPUT_MISSING".to_owned()))
        })
    };
    let r = run(
        &[
            ("eg_turnaround", Ok(1.0)),
            ("eg_oi_yoy_pct", Err("BASE_NOT_POSITIVE")),
            ("cf_count", Ok(0.0)),
            ("tl_themes", Ok(0.0)),
            ("q_cash_quality", Ok(0.0)),
            ("it_treasury_60d", Ok(0.0)),
            ("it_insider_net", Ok(1200.0)),
            ("sm_net20_adv_pct", Ok(8.0)),
            ("sm_13f_change_pct", Err("SOURCE_NOT_ACTIVE")),
            ("ac_clear", Ok(1.0)),
        ],
        MarketId::Kr,
    );
    assert!(r.states.contains(&(EARN_GROWTH, "TURNAROUND", PPM)));
    assert!(r.states.contains(&(THEME_LEAD, "NOT_IN_THEME", 0)));
    for (item, raw) in [
        (CATALYST_FILING, 0.0),
        (QUALITY, 0.0),
        (INSIDER_TREASURY, 1.0),
        (SMART_MONEY_NET, 8.0),
        (ADVERSE_CLEAR, 1.0),
    ] {
        assert!(
            r.inputs.contains(&(item, Some(raw))),
            "{item}: {:?}",
            r.inputs
        );
    }
    assert!(r.causes.contains(&(NEWS_SURGE, "INPUT_MISSING".to_owned())));

    let r = run(
        &[
            ("eg_turnaround", Ok(0.0)),
            ("eg_oi_yoy_pct", Ok(40.0)),
            ("eg_rev_yoy_pct", Ok(-3.0)),
            ("cf_count", Ok(2.0)),
            ("cf_severity", Ok(30.0)),
            ("cf_age", Ok(2.0)),
            ("q_cash_quality", Ok(1.0)),
            ("q_ey_pctile", Ok(0.5)),
            ("it_treasury_60d", Err("WINDOW_SHORT")),
            ("it_insider_net", Err("INSIDER_KIND_UNSPLIT")),
            ("sm_net20_adv_pct", Ok(8.0)),
            ("sm_13f_change_pct", Err("SOURCE_NOT_ACTIVE")),
        ],
        MarketId::Us,
    );
    // 40 % on 0 → 50 is f 0.8, capped at 0.5 by the fall in revenue.
    assert!(r.states.contains(&(EARN_GROWTH, "REVENUE_DOWN", 500_000)));
    assert!(
        r.inputs.contains(&(CATALYST_FILING, Some(18.0))),
        "30 × 3 / 5"
    );
    assert!(r.inputs.contains(&(QUALITY, Some(0.8))));
    assert!(
        r.causes
            .contains(&(INSIDER_TREASURY, "WINDOW_SHORT".to_owned()))
    );
    assert!(
        r.causes
            .contains(&(SMART_MONEY_NET, "SOURCE_NOT_ACTIVE".to_owned())),
        "US reads the 13F"
    );
}
