//! `stock_strategy::playbook::story` and the combined score (`plan/impl/FLOW-1018.md` §1-3, T1.3;
//! rules `story.2026-10-18.3`, `playbook_score.2026-10-18.9`): the context tables, the story score
//! over its known items, `C = w·S + (1 − w)·P` only while the story is in force, the moved row
//! counted once, the grade and the threshold read on `C`, and one run's columns as items.

use std::collections::BTreeMap;

use stock_domain::market::MarketId;
use stock_strategy::playbook::Playbook;
use stock_strategy::playbook::score::{Grade, IndicatorStatus, NO_NEWS_WINDOW, score_combined};
use stock_strategy::playbook::story::{
    ADVERSE_CLEAR, CATALYST_FILING, EARN_GROWTH, EARN_SURPRISE, INSIDER_TREASURY, ITEMS, NEWS_TONE,
    NEWS_TONE_RULE_CODE, QUALITY, SMART_MONEY_NET, SMART_MONEY_UD, STORY_RULE, StoryContext,
    THEME_LEAD, grade_story, news_tone_net, readings, story,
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
    assert_eq!(STORY_RULE, "story.2026-10-18.3");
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
    // G2 strategy audit M5: the grade's own table — every item of it once, summing to one, weighing
    // no candidate, never a playbook's context. `stock-grade.2026-10-29.2`: no up/down volume (the
    // V2 / V3 stock stories keep it), the rest in 10-18's ratios 20 : 15 : 15 : 15 : 10 : 15.
    let grade = StoryContext::Grade.table();
    assert_eq!(grade.iter().map(|row| row.weight_ppm).sum::<u32>(), PPM);
    let weights: Vec<(&str, u32)> = grade.iter().map(|row| (row.id, row.weight_ppm)).collect();
    assert_eq!(
        weights,
        [
            (EARN_GROWTH, 222_222),
            (EARN_SURPRISE, 166_667),
            (CATALYST_FILING, 166_667),
            (THEME_LEAD, 166_667),
            (SMART_MONEY_NET, 111_111),
            (NEWS_TONE, 166_666)
        ]
    );
    assert!(!grade.iter().any(|row| row.id == SMART_MONEY_UD));
    assert!(
        [
            StoryContext::StockKrV3,
            StoryContext::StockUsV3,
            StoryContext::Stock
        ]
        .iter()
        .all(|context| context.table().iter().any(|row| row.id == SMART_MONEY_UD))
    );
    assert_eq!(StoryContext::Grade.w_story_ppm(), 0);
    assert!(!StoryContext::ALL.contains(&StoryContext::Grade));
    // `stock-grade.2026-11-03.1` (정민님 2026-11-03): the US's own table — the news halved, the
    // other five in KR's ratios, 8 : 6 : 6 : 6 : 4 : 3 over 33; KR's stays.
    assert_eq!(StoryContext::grade(MarketId::Kr), StoryContext::Grade);
    assert_eq!(StoryContext::grade(MarketId::Us), StoryContext::GradeUs);
    let us = StoryContext::GradeUs.table();
    assert_eq!(us.iter().map(|row| row.weight_ppm).sum::<u32>(), PPM);
    let weights: Vec<(&str, u32)> = us.iter().map(|row| (row.id, row.weight_ppm)).collect();
    assert_eq!(
        weights,
        [
            (EARN_GROWTH, 242_424),
            (EARN_SURPRISE, 181_818),
            (CATALYST_FILING, 181_818),
            (THEME_LEAD, 181_818),
            (SMART_MONEY_NET, 121_212),
            (NEWS_TONE, 90_910)
        ]
    );
    assert_eq!(StoryContext::GradeUs.code(), "GRADE_US");
    assert_eq!(StoryContext::GradeUs.w_story_ppm(), 0);
    assert!(!StoryContext::ALL.contains(&StoryContext::GradeUs));
}

/// 2026-11-03 (정민님 "뉴스 비중 미장 줄이고"): a US grade on its four known items — growth,
/// surprise, filings at f 1, the news at f 0 (its 3-day tone all bad) — moves less on the news
/// than KR's table on the same readings: the news is 3/23 of the known weight, not 3/13.
#[test]
fn the_us_grade_weighs_the_news_at_half() {
    let inputs = vec![
        (EARN_GROWTH, Some(50.0)),
        (EARN_SURPRISE, Some(20.0)),
        (CATALYST_FILING, Some(30.0)),
        (NEWS_TONE, Some(-2.0)),
        (THEME_LEAD, None),
        (SMART_MONEY_NET, None),
    ];
    let us = grade_story(MarketId::Us, &inputs, &[]);
    let kr = grade_story(MarketId::Kr, &inputs, &[]);
    // US: ⌊(242,424 + 181,818 + 181,818) × 10⁶ / (that + 90,910)⌋ = ⌊606,060 × 10⁶ / 696,970⌋.
    assert_eq!(us.score_ppm, Some(869_563));
    // KR: (222,222 + 166,667 + 166,667) / (that + 166,666) = 555,556 / 722,222.
    assert_eq!(kr.score_ppm, Some(769_231));
}

/// G2 strategy audit M5: the grade reads the same readings on its own table, whatever the
/// candidate's context — a pullback's context weighs no news and no filing, the grade does.
#[test]
fn the_grade_card_is_the_same_for_every_context() {
    let inputs = vec![
        (EARN_GROWTH, Some(50.0)),
        (CATALYST_FILING, Some(30.0)),
        (NEWS_TONE, Some(2.0)),
        (THEME_LEAD, Some(0.1)),
    ];
    let grade = grade_story(MarketId::Kr, &inputs, &[]);
    assert_eq!(grade.context, StoryContext::Grade);
    // Known: growth 2/9 + filings, news and theme 1/6 each = 13/18 of the weight, every f 1.
    assert_eq!((grade.score_ppm, grade.coverage_ppm), (Some(PPM), 722_222));
    // The US's table (`stock-grade.2026-11-03.1`): the same items, the news at half its weight.
    let us = grade_story(MarketId::Us, &inputs, &[]);
    assert_eq!(us.context, StoryContext::GradeUs);
    assert_eq!((us.score_ppm, us.coverage_ppm), (Some(PPM), 696_970));
    let pullback = story(StoryContext::Pullback, &inputs, &[]);
    assert_ne!(
        pullback.coverage_ppm, grade.coverage_ppm,
        "the context weighs other items"
    );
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
            (NEWS_TONE, None),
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
    assert!(r.causes.contains(&(NEWS_TONE, "INPUT_MISSING".to_owned())));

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

/// FLOW-1018 §1-3 news (정민님 10-18 ②; G2 strategy audit M9): the item is the tone, not the count —
/// the last three days' good less bad headlines, no 60-day base; a surge of neutral headlines and no
/// headline at all are 0.5, more good is over it, more bad under; another tone rule or a count not
/// known leaves the item unknown with its cause — the 60-day columns are not read.
#[test]
fn the_news_item_is_the_tone_of_the_last_three_days() {
    let tone = |cols: &[(&str, Result<f64, &str>)]| {
        let cols: BTreeMap<String, Result<f64, String>> = cols
            .iter()
            .map(|(field, value)| ((*field).to_owned(), value.map_err(str::to_owned)))
            .collect();
        let r = readings(MarketId::Kr, |field| {
            cols.get(field)
                .cloned()
                .unwrap_or_else(|| Err("INPUT_MISSING".to_owned()))
        });
        let raw = r
            .inputs
            .iter()
            .find(|(item, _)| *item == NEWS_TONE)
            .map(|(_, raw)| *raw);
        let cause = r
            .causes
            .iter()
            .find(|(item, _)| *item == NEWS_TONE)
            .map(|(_, cause)| cause.clone());
        (raw.flatten(), cause)
    };
    let rule = NEWS_TONE_RULE_CODE as f64;
    let counts = |g3: f64, b3: f64, n3: f64, g60: f64, b60: f64| {
        vec![
            ("ns_tone_rule", Ok(rule)),
            ("ns_good_3d", Ok(g3)),
            ("ns_bad_3d", Ok(b3)),
            ("ns_neutral_3d", Ok(n3)),
            ("ns_good_60d", Ok(g60)),
            ("ns_bad_60d", Ok(b60)),
            ("ns_ratio", Ok(9.0)),
        ]
    };
    // Three good headlines, no bad: +3 (f 1), whatever the 60-day counts.
    assert_eq!(tone(&counts(3.0, 0.0, 0.0, 20.0, 0.0)), (Some(3.0), None));
    // Twenty neutral headlines (a surge of attention), one of each side: 0 — as many of each.
    assert_eq!(tone(&counts(1.0, 1.0, 20.0, 20.0, 20.0)), (Some(0.0), None));
    // No headline at all: a known 0 (f 0.5), not unknown.
    assert_eq!(tone(&counts(0.0, 0.0, 0.0, 0.0, 0.0)), (Some(0.0), None));
    // More bad than good.
    assert_eq!(tone(&counts(0.0, 4.0, 0.0, 0.0, 20.0)), (Some(-4.0), None));
    assert!((news_tone_net(2.0, 1.0) - 1.0).abs() < 1e-12);
    let full = |raw: f64| {
        story(StoryContext::Event, &[(NEWS_TONE, Some(raw))], &[])
            .per_item
            .iter()
            .find(|item| item.id == NEWS_TONE)
            .and_then(|item| item.f_ppm)
    };
    assert_eq!(full(2.0), Some(PPM), "all good");
    assert_eq!(full(0.0), Some(PPM / 2), "the usual tone");
    assert_eq!(full(-3.0), Some(0), "all bad");

    // The 60-day base not held changes nothing now; a recent count not known is unknown.
    let mut short = counts(3.0, 0.0, 0.0, 0.0, 0.0);
    short[4] = ("ns_good_60d", Err("NEWS_TONE_HISTORY_SHORT"));
    assert_eq!(tone(&short), (Some(3.0), None));
    let mut unread = counts(3.0, 0.0, 0.0, 0.0, 0.0);
    unread[2] = ("ns_bad_3d", Err("ROW_ABSENT"));
    assert_eq!(tone(&unread), (None, Some("ROW_ABSENT".to_owned())));
    let mut other = counts(3.0, 0.0, 0.0, 20.0, 0.0);
    other[0] = ("ns_tone_rule", Ok(rule + 1.0));
    assert_eq!(
        tone(&other),
        (None, Some("NEWS_TONE_RULE_OTHER".to_owned()))
    );
}

/// FIX-1025 C6(a): the stock's own story (the V2 tables' `S`) — earnings growth and quality, the
/// surprise, the smart money, the catalyst and the adverse filings, four at equal weight — summing
/// to 10⁶, never a candidate context, its `w` the caller's (the playbook table's column).
#[test]
fn the_stock_story_carries_its_tables_w() {
    use stock_strategy::playbook::story::{STORY_RULE_V2, stock_story};
    assert_eq!(STORY_RULE_V2, "story.2026-10-25.4");
    let table = StoryContext::Stock.table();
    let sum: u32 = table.iter().map(|row| row.weight_ppm).sum();
    assert_eq!(sum, PPM);
    let weight = |id: &str| {
        table
            .iter()
            .find(|row| row.id == id)
            .map(|row| row.weight_ppm)
    };
    assert_eq!(
        weight(EARN_GROWTH).zip(weight(QUALITY)).map(|(a, b)| a + b),
        Some(250_000)
    );
    assert_eq!(weight(EARN_SURPRISE), Some(250_000));
    assert_eq!(
        weight(SMART_MONEY_UD)
            .zip(weight(SMART_MONEY_NET))
            .map(|(a, b)| a + b),
        Some(250_000)
    );
    assert_eq!(
        weight(CATALYST_FILING)
            .zip(weight(ADVERSE_CLEAR))
            .map(|(a, b)| a + b),
        Some(250_000)
    );
    assert!(table.iter().all(|row| ITEMS.contains(&row.id)));
    assert!(!StoryContext::ALL.contains(&StoryContext::Stock));
    assert_eq!(StoryContext::Stock.code(), "STOCK");

    let card = stock_story(450_000, &[], &[]);
    assert_eq!(card.rule, STORY_RULE_V2);
    assert_eq!(card.context, StoryContext::Stock);
    assert_eq!(card.w_ppm, 450_000);
    // C = ⌊(0.45 × 1 + 0.55 × 0) × 10⁶⌋ — the card's own w.
    assert_eq!(card.combine(PPM, 0), 450_000);
    // A V1 context card weighs at its context's w, as before.
    assert_eq!(story(StoryContext::Pullback, &[], &[]).w_ppm, 300_000);
}

/// The V3 tables' stock story per market (2026-10-26): V2's items less the large holders' net
/// buying (KR SM20 −0.013 t −3.4 against same-day random names; US 13F never read) and, in KR,
/// less the EPS surprise (no estimate history) — each summing to 10⁶ at equal groups, never a
/// candidate context; an unknown item counts at 0.5 and the card is in force whenever it has a
/// score.
#[test]
fn the_v3_stock_story_drops_the_net_buying_and_counts_unknown_neutral() {
    use stock_strategy::playbook::story::{STORY_RULE_V3, stock_story_v3};
    assert_eq!(STORY_RULE_V3, "story.2026-10-26.5");
    for (context, code, groups) in [
        (StoryContext::StockKrV3, "STOCK_KR_V3", 3_u32),
        (StoryContext::StockUsV3, "STOCK_US_V3", 4),
    ] {
        let table = context.table();
        assert_eq!(table.iter().map(|row| row.weight_ppm).sum::<u32>(), PPM);
        assert!(table.iter().all(|row| ITEMS.contains(&row.id)));
        assert!(table.iter().all(|row| row.id != SMART_MONEY_NET), "{code}");
        let weight = |ids: &[&str]| -> u32 {
            table
                .iter()
                .filter(|row| ids.contains(&row.id))
                .map(|row| row.weight_ppm)
                .sum()
        };
        let share = PPM / groups;
        for group in [
            &[EARN_GROWTH, QUALITY][..],
            &[SMART_MONEY_UD],
            &[CATALYST_FILING, ADVERSE_CLEAR],
        ] {
            assert!(weight(group).abs_diff(share) <= 1, "{code} {group:?}");
        }
        assert!(!StoryContext::ALL.contains(&context));
        assert_eq!(context.code(), code);
        assert_eq!(context.w_story_ppm(), 0);
    }
    let kr = StoryContext::StockKrV3.table();
    assert!(kr.iter().all(|row| row.id != EARN_SURPRISE));
    let us = StoryContext::StockUsV3.table();
    assert_eq!(
        us.iter()
            .find(|row| row.id == EARN_SURPRISE)
            .map(|row| row.weight_ppm),
        Some(250_000)
    );

    // KR, the up/down volume known at 1 (1.5×): S = ⌊333,333 × 1 + 666,667 × 0.5⌋ = 666,666, in
    // force at coverage 333,333 (a V2 card would need 500,000).
    let card = stock_story_v3(
        MarketId::Kr,
        300_000,
        &[(SMART_MONEY_UD, Some(1.5)), (SMART_MONEY_NET, Some(20.0))],
        &[],
    );
    assert_eq!(card.rule, STORY_RULE_V3);
    assert_eq!(card.context, StoryContext::StockKrV3);
    assert_eq!(card.w_ppm, 300_000);
    assert_eq!(card.coverage_ppm, 333_333);
    assert_eq!(card.score_ppm, Some(666_666));
    assert!(card.in_force());
    assert!(card.per_item.iter().all(|item| item.id != SMART_MONEY_NET));
    // Nothing known: no score, out of force — C = P.
    let blank = stock_story_v3(MarketId::Us, 300_000, &[], &[]);
    assert_eq!(blank.context, StoryContext::StockUsV3);
    assert_eq!(blank.score_ppm, None);
    assert!(!blank.in_force());
}

/// The V4 stock story (2026-10-29, the grade diagnosis's G2): V3's items less the up/down volume —
/// KR earnings growth and quality 1/2 · the catalyst and the adverse filings 1/2, US earnings
/// growth and quality · the surprise · the catalyst and the adverse filings 1/3 each — summing to
/// 10⁶, never a candidate context, an unknown item at 0.5. The V3 stories keep the up/down volume
/// (the V3 packages' lots are scored as they were). KR with the quality known at 1 (cash quality,
/// the top earnings yield) and the up/down volume at 1.5: `S = ⌊250,000 + 750,000 × 0.5⌋ =
/// 625,000`, coverage 250,000 — the up/down volume read nowhere.
#[test]
fn the_v4_stock_story_drops_the_up_down_volume() {
    use stock_strategy::playbook::story::{STORY_RULE_V4, stock_story_v4};
    assert_eq!(STORY_RULE_V4, "story.2026-10-29.6");
    for (context, code, groups) in [
        (StoryContext::StockKrV4, "STOCK_KR_V4", 2_u32),
        (StoryContext::StockUsV4, "STOCK_US_V4", 3),
    ] {
        let table = context.table();
        assert_eq!(table.iter().map(|row| row.weight_ppm).sum::<u32>(), PPM);
        assert!(table.iter().all(|row| ITEMS.contains(&row.id)));
        assert!(
            table
                .iter()
                .all(|row| row.id != SMART_MONEY_UD && row.id != SMART_MONEY_NET),
            "{code}"
        );
        let weight = |ids: &[&str]| -> u32 {
            table
                .iter()
                .filter(|row| ids.contains(&row.id))
                .map(|row| row.weight_ppm)
                .sum()
        };
        let share = PPM / groups;
        for group in [
            &[EARN_GROWTH, QUALITY][..],
            &[CATALYST_FILING, ADVERSE_CLEAR],
        ] {
            assert!(weight(group).abs_diff(share) <= 1, "{code} {group:?}");
        }
        assert!(!StoryContext::ALL.contains(&context));
        assert_eq!(context.code(), code);
        assert_eq!(context.w_story_ppm(), 0);
    }
    assert!(
        StoryContext::StockKrV4
            .table()
            .iter()
            .all(|row| row.id != EARN_SURPRISE)
    );
    assert_eq!(
        StoryContext::StockUsV4
            .table()
            .iter()
            .find(|row| row.id == EARN_SURPRISE)
            .map(|row| row.weight_ppm),
        Some(333_333)
    );
    for context in [StoryContext::StockKrV3, StoryContext::StockUsV3] {
        assert!(context.table().iter().any(|row| row.id == SMART_MONEY_UD));
    }
    let card = stock_story_v4(
        MarketId::Kr,
        300_000,
        &[(SMART_MONEY_UD, Some(1.5))],
        &[(QUALITY, "TEST", PPM)],
    );
    assert_eq!(card.rule, STORY_RULE_V4);
    assert_eq!(card.context, StoryContext::StockKrV4);
    assert_eq!(card.w_ppm, 300_000);
    assert_eq!(card.coverage_ppm, 250_000);
    assert_eq!(card.score_ppm, Some(625_000));
    assert!(card.in_force());
    let blank = stock_story_v4(MarketId::Us, 300_000, &[], &[]);
    assert_eq!(blank.context, StoryContext::StockUsV4);
    assert_eq!(blank.score_ppm, None);
    assert!(!blank.in_force());
}

/// The company grade (꿀종목, 정민님 2026-10-26): the company items only — no up/down volume, no
/// net buying, no theme, no news — at equal groups summing to 10⁶, never a candidate context,
/// weighing nothing; an unknown item counts at 0.5. KR with the earnings growth a turnaround
/// (f 1) and the quality known at 0.9: `⌊333,333 × 1 + 333,334 × 0.9 + 333,333 × 0.5⌋ = 800,000`
/// — graded S (≥ 0.75), a 꿀종목; the quality at 0.3 instead: `599,999` — A, not one.
#[test]
fn the_company_grade_reads_the_company_items_only() {
    use stock_strategy::playbook::profile::StockGrade;
    use stock_strategy::playbook::story::{
        HONEY_EVIDENCE, HONEY_RULE, HONEY_RULE_V1, honey_card, honey_evidence_short,
    };
    assert_eq!(HONEY_RULE, "honey.2026-10-27.2");
    assert_eq!(HONEY_RULE_V1, "honey.2026-10-26.1");
    assert_eq!(HONEY_EVIDENCE, [EARN_GROWTH, QUALITY]);
    for (context, code) in [
        (StoryContext::HoneyKr, "HONEY_KR"),
        (StoryContext::HoneyUs, "HONEY_US"),
    ] {
        let table = context.table();
        assert_eq!(table.iter().map(|row| row.weight_ppm).sum::<u32>(), PPM);
        assert!(table.iter().all(|row| ITEMS.contains(&row.id)));
        for tape in [SMART_MONEY_UD, SMART_MONEY_NET, THEME_LEAD, NEWS_TONE] {
            assert!(table.iter().all(|row| row.id != tape), "{code}: {tape}");
        }
        let weight = |ids: &[&str]| -> u32 {
            table
                .iter()
                .filter(|row| ids.contains(&row.id))
                .map(|row| row.weight_ppm)
                .sum()
        };
        for group in [
            &[EARN_GROWTH, EARN_SURPRISE][..],
            &[QUALITY],
            &[CATALYST_FILING, INSIDER_TREASURY, ADVERSE_CLEAR],
        ] {
            assert!(weight(group).abs_diff(PPM / 3) <= 1, "{code} {group:?}");
        }
        assert!(!StoryContext::ALL.contains(&context));
        assert_eq!(context.code(), code);
        assert_eq!(context.w_story_ppm(), 0);
    }
    assert!(
        StoryContext::HoneyKr
            .table()
            .iter()
            .all(|row| row.id != EARN_SURPRISE)
    );

    let states = [(EARN_GROWTH, "TURNAROUND", PPM)];
    let card = honey_card(MarketId::Kr, &[(QUALITY, Some(0.9))], &states);
    assert_eq!(card.rule, HONEY_RULE);
    assert_eq!(card.context, StoryContext::HoneyKr);
    assert_eq!(card.w_ppm, 0);
    assert_eq!(card.score_ppm, Some(800_000));
    assert!(card.in_force());
    assert_eq!(StockGrade::of_score_ppm(800_000), StockGrade::S);
    let weaker = honey_card(MarketId::Kr, &[(QUALITY, Some(0.3))], &states);
    assert_eq!(weaker.score_ppm, Some(599_999));
    assert_eq!(StockGrade::of_score_ppm(599_999), StockGrade::A);
    // The tape's items are read by no company row.
    let tape = honey_card(MarketId::Us, &[(SMART_MONEY_UD, Some(1.5))], &[]);
    assert_eq!(tape.context, StoryContext::HoneyUs);
    assert_eq!(tape.score_ppm, None, "no company item known: no grade");

    // The evidence gate (honey.2026-10-27.2): graded only with both the earnings growth and the
    // cash quality known — the score is kept either way.
    assert_eq!(honey_evidence_short(&card), None);
    let no_growth = honey_card(MarketId::Kr, &[(QUALITY, Some(0.9))], &[]);
    assert!(no_growth.score_ppm.is_some(), "the score is still computed");
    assert_eq!(honey_evidence_short(&no_growth), Some(EARN_GROWTH));
    let no_quality = honey_card(MarketId::Kr, &[], &states);
    assert!(no_quality.score_ppm.is_some());
    assert_eq!(honey_evidence_short(&no_quality), Some(QUALITY));
}
