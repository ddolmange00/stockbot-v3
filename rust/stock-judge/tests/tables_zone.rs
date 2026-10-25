//! The zone machine's three tables (`strategies/judge/zone_*.toml`, design appendix A) on
//! hand-traced subjects: the breakout, a rejection on the bar that first touches the band (D1 -
//! the flag is set before the decision) - strong or weak, a sell working or not, one record-only
//! row (FLOW-1018 §1-7(g)) - a new watch, the machine idle without X and H, no watch on a
//! retest's bar; the zone add; the retest's skip+note without M1 and no retest on a breakout's
//! bar (the tag's one event a bar, lead 10-14 Q2); no zone row sells.

mod common;

use std::collections::BTreeMap;

use common::{COMPOSE, Spelled, catalogue, chain_row, num, pattern};
use stock_judge::machines::{
    ZoneAdd, ZoneAddState as AddState, ZoneResist as Resist, ZoneResistState as ResistState,
    ZoneSupport as Support, ZoneSupportState as SupportState,
};
use stock_judge::{
    AtomMatrix, ComposeOrder, Machine, MatrixInput, Outcome, Subject, Table, Verb, check_sets,
    decide_batch, machine_states,
};
use stock_strategy::eval::{Column, ColumnInput};

const RESIST: &str = include_str!("../../../strategies/judge/zone_resist.toml");
const SUPPORT: &str = include_str!("../../../strategies/judge/zone_support.toml");
const ADD: &str = include_str!("../../../strategies/judge/zone_add.toml");

fn bar() -> Option<String> {
    Some("bar".to_owned())
}

fn numbers(values: &[Option<i64>]) -> Column {
    Column::Number(values.iter().map(|value| value.and_then(num)).collect())
}

fn input(subjects: usize, columns: Vec<(&str, Column)>) -> MatrixInput {
    MatrixInput {
        columns: ColumnInput::new(subjects, columns).expect("columns"),
        causes: BTreeMap::new(),
    }
}

#[test]
fn the_zone_tables_load_and_every_sell_raise_and_add_is_ranked() {
    let catalogue = catalogue();
    let order = ComposeOrder::load(COMPOSE).expect("compose");
    let resist = Table::<Resist>::load(RESIST, &catalogue, &Spelled).expect("resist");
    let support = Table::<Support>::load(SUPPORT, &catalogue, &Spelled).expect("support");
    let add = Table::<ZoneAdd>::load(ADD, &catalogue, &Spelled).expect("add");
    order
        .check_rows(
            Resist::ID,
            resist
                .rows()
                .iter()
                .map(|r| (r.id.as_str(), r.actions.as_slice())),
        )
        .expect("resist ranked");
    order
        .check_rows(
            Support::ID,
            support
                .rows()
                .iter()
                .map(|r| (r.id.as_str(), r.actions.as_slice())),
        )
        .expect("support ranked");
    order
        .check_rows(
            ZoneAdd::ID,
            add.rows()
                .iter()
                .map(|r| (r.id.as_str(), r.actions.as_slice())),
        )
        .expect("add ranked");
    // The resistance side sets the other two sub-machines: each target is loaded.
    let machines: BTreeMap<String, Vec<String>> = [
        machine_states::<Resist>(),
        machine_states::<Support>(),
        machine_states::<ZoneAdd>(),
    ]
    .into_iter()
    .collect();
    check_sets(
        &machines,
        Resist::ID,
        resist
            .rows()
            .iter()
            .map(|r| (r.id.as_str(), r.actions.as_slice())),
    )
    .expect("resist's set targets are loaded");
}

/// | # | state | init | fresh | m15 close | hi | lo | lo-buffer | lo-approach | trigger close | m15 high | touched before | started | strength | avg | rvol | res1 | support band |
/// |---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
/// | 0 | Touched | T | T | 105 | 104 | 100 | 97 | 98 | 105 | 105 | T | T | 5 | 90 | 2 | — | — |
/// | 1 | Watching | T | T | 95 | 104 | 100 | 97 | 98 | 99 | 100 | F | T | 5 | 90 | 2 | — | — |
/// | 2 | Touched | T | T | 95 | 104 | 100 | 97 | 98 | 96 | 96 | T | T | — | 90 | 2 | — | — |
/// | 3 | Idle | T | F | — | 104 | 100 | 97 | 98 | 99 | 99 | F | F | — | 90 | — | ready, 10 > 5 | not it |
/// | 4 | Touched | F | T | 105 | 104 | 100 | 97 | 98 | 105 | 105 | T | T | 5 | 90 | 2 | — | — |
/// | 5 | Watching | T | T | 95 | 104 | 100 | 97 | 98 | 99 | 100 | F | T | 5 | 90 | 2 | — | — | (a sell works) |
/// | 6 | Idle | T | F | — | 104 | 100 | 97 | 98 | 99 | 99 | F | F | — | 90 | — | ready, 10 > 5 | not it | (the broken band's retest fires) |
#[test]
fn the_resistance_side_follows_the_traced_subjects() {
    let catalogue = catalogue();
    let resist = Table::<Resist>::load(RESIST, &catalogue, &Spelled).expect("resist");
    let subjects = [
        ResistState::Touched,
        ResistState::Watching,
        ResistState::Touched,
        ResistState::Idle,
        ResistState::Touched,
        ResistState::Watching,
        ResistState::Idle,
    ]
    .into_iter()
    .map(|state| Subject {
        state,
        event: bar(),
    })
    .collect::<Vec<_>>();
    let input = input(
        7,
        vec![
            ("zone_init_ready", pattern("TTTTFTT")),
            ("m15_fresh", pattern("TTTFTTF")),
            (
                "m15_close",
                numbers(&[
                    Some(105),
                    Some(95),
                    Some(95),
                    None,
                    Some(105),
                    Some(95),
                    None,
                ]),
            ),
            ("band_hi", numbers(&[Some(104); 7])),
            ("band_lo", numbers(&[Some(100); 7])),
            ("band_lo_less_buffer", numbers(&[Some(97); 7])),
            ("band_lo_less_approach", numbers(&[Some(98); 7])),
            (
                "trigger_close",
                numbers(&[
                    Some(105),
                    Some(99),
                    Some(96),
                    Some(99),
                    Some(105),
                    Some(99),
                    Some(99),
                ]),
            ),
            (
                "m15_high_since_judged",
                numbers(&[
                    Some(105),
                    Some(100),
                    Some(96),
                    Some(99),
                    Some(105),
                    Some(100),
                    Some(99),
                ]),
            ),
            ("touched_memory", pattern("TFTFTFF")),
            ("machine_started", pattern("TTTFTTF")),
            (
                "band_strength",
                numbers(&[Some(5), Some(5), None, None, Some(5), Some(5), None]),
            ),
            (
                "tp_min_strength",
                Column::Number(vec![
                    Some(
                        stock_domain::numeric::Fixed::new(4159, 3).expect("4.159")
                    );
                    7
                ]),
            ),
            ("avg_price", numbers(&[Some(90); 7])),
            (
                "tick_rvol",
                numbers(&[Some(2), Some(2), Some(2), None, Some(2), Some(2), None]),
            ),
            (
                "rvol_min",
                Column::Number(vec![
                    Some(
                        stock_domain::numeric::Fixed::new(15, 1).expect("1.5")
                    );
                    7
                ]),
            ),
            ("res1_ready", pattern("---T--T")),
            (
                "res1_occurred_ns",
                numbers(&[None, None, None, Some(10), None, None, Some(10)]),
            ),
            ("first_fill_ns", numbers(&[Some(5); 7])),
            ("band_is_support", pattern("FFFFFFF")),
            ("sell_working", pattern("FFFFFTF")),
            ("support_awaiting_retest", pattern("FFFFFFT")),
            ("m5_reclaim_band", pattern("------T")),
        ],
    );
    let atoms = AtomMatrix::build(&catalogue, &input, &resist.predicates()).expect("atoms");
    let out = decide_batch(&resist, &subjects, &atoms).expect("decided");

    // 0: 105 > 104 with RVOL 2 >= 1.5 → the breakout: Idle, the support set to the band.
    assert_eq!(chain_row(&out[0]), "r1");
    if let Outcome::Decided(decision) = &out[0].chain {
        assert_eq!(decision.next, ResistState::Idle);
        assert!(decision.actions.iter().any(|action| action.verb == Verb::Set
            && action.args == ["zone.support", "Broken"]));
    }
    // 1: watching, untouched before; this bar's M15 high 100 touches lo 100 and the close 95 is
    // under 97 → the rejection on the same bar (a strong band, 5 >= 4.159, over the average):
    // recorded and weakened, nothing sold (FLOW-1018 §1-7(g)).
    assert_eq!(chain_row(&out[1]), "r3");
    // 2: a rejection with no strength known → the same row, no trail raise.
    assert_eq!(chain_row(&out[2]), "r3");
    for subject in [1, 2] {
        if let Outcome::Decided(decision) = &out[subject].chain {
            assert_eq!(decision.next, ResistState::Idle);
            assert!(
                decision
                    .actions
                    .iter()
                    .all(|action| matches!(action.verb, Verb::Record | Verb::Emit)),
                "{subject}: a rejection only records"
            );
        }
    }
    // 3: idle, res1 after the fill, not the support, 99 >= 98 near, 99 and 99 under 100 → watch.
    assert_eq!(chain_row(&out[3]), "r8");
    // 4: no X / H → the zone machine does nothing, whatever the bar.
    assert_eq!(chain_row(&out[4]), "r0");
    // 5: subject 1's rejection while a sell works → the same record-only row.
    assert_eq!(chain_row(&out[5]), "r3");
    // 6: subject 3's watch on a bar the broken band's retest fires → no watch (Q2).
    assert_eq!(chain_row(&out[6]), "default");
}

/// FLOW-1018 §1-7(g): compose ranks no zone sell — a rejection takes no profit (zone.tp and
/// r3's sell retired), so a bar's sell is always an exit machine's or pm's.
#[test]
fn no_zone_row_sells() {
    let order = ComposeOrder::load(COMPOSE).expect("compose");
    assert!(
        order
            .sells()
            .iter()
            .all(|row| !row.to_string().starts_with("zone.")),
        "{:?}",
        order.sells()
    );
}

#[test]
fn the_add_and_retest_follow_the_traced_subjects() {
    let catalogue = catalogue();
    let add = Table::<ZoneAdd>::load(ADD, &catalogue, &Spelled).expect("add");
    let subjects = vec![
        Subject {
            state: AddState::PendingBreakout,
            event: bar(),
        },
        Subject {
            state: AddState::PendingRetest,
            event: bar(),
        },
        Subject {
            state: AddState::PendingBreakout,
            event: bar(),
        },
        Subject {
            state: AddState::PendingBreakout,
            event: bar(),
        },
        Subject {
            state: AddState::PendingBreakout,
            event: bar(),
        },
    ];
    let tick = input(
        5,
        vec![
            ("adds_taken_since_pending", pattern("FFFFF")),
            (
                "trigger_close",
                numbers(&[Some(105), Some(99), Some(105), Some(105), Some(105)]),
            ),
            ("support_band_lo", numbers(&[Some(100); 5])),
            // A person's lot (subject 3, lead 10-18): the system adds no risk to it.
            ("human_manual_lot", pattern("FFFTF")),
            // FIX-1025 H6: none of these lots is on the V2 tranche pin (its add is pm b5_pb).
            ("pyramid_rule_v1", pattern("TTTTT")),
            // FLOW-1018 §1-7 '구현 10-18 — 프로필': the zone's adds are a swing lot's — a day lot
            // (subject 4, everything else as subject 0) never pyramids.
            ("profile_swing", pattern("TTTTF")),
            // FLOW-1018 §1-7 pyramid guard: past TP1 (not subject 2), a pullback since, the D1
            // close 100 under the overheat line 110, clear of the upper limit, room over the stop,
            // an add that keeps the average under the stop.
            ("tp1_guard_or_waived", pattern("TTFTT")),
            ("pullback_since_last_add_or_tp1", pattern("TTTTT")),
            ("overheat_known", pattern("TTTTT")),
            ("d1_close", numbers(&[Some(100); 5])),
            ("overheat_line", numbers(&[Some(110); 5])),
            ("price_clear_of_upper_limit", pattern("TTTTT")),
            ("room_over_stop", pattern("TTTTT")),
            ("add_keeps_average_under_stop", pattern("TTTTT")),
        ],
    );
    let atoms = AtomMatrix::build(&catalogue, &tick, &add.predicates()).expect("atoms");
    let out = decide_batch(&add, &subjects, &atoms).expect("decided");
    // 105 > 100 → still pending, asks with the guard held; 99 under the support low → cleared;
    // 105 > 100 before TP1 → still pending, asks nothing until the guard holds; a person's lot
    // with the guard held → still pending, never asks; a day lot with the guard held → still
    // pending, never asks (no pyramid on the day profile).
    assert_eq!(chain_row(&out[0]), "a2b");
    assert_eq!(chain_row(&out[1]), "a1");
    assert_eq!(chain_row(&out[2]), "default");
    assert_eq!(chain_row(&out[3]), "default");
    assert_eq!(chain_row(&out[4]), "default", "a day lot never pyramids");

    let support = Table::<Support>::load(SUPPORT, &catalogue, &Spelled).expect("support");
    let subjects = vec![
        Subject {
            state: SupportState::Broken,
            event: bar(),
        },
        Subject {
            state: SupportState::Broken,
            event: bar(),
        },
        Subject {
            state: SupportState::Broken,
            event: bar(),
        },
    ];
    let tick = input(
        3,
        vec![
            ("m5_reclaim_band", pattern("-TT")),
            ("zone_watching", pattern("FTF")),
            ("m15_fresh", pattern("FTF")),
            ("m15_close", numbers(&[None, Some(105), None])),
            ("band_hi", numbers(&[None, Some(104), None])),
            ("tick_rvol", numbers(&[None, Some(2), None])),
            (
                "rvol_min",
                Column::Number(vec![
                    Some(
                        stock_domain::numeric::Fixed::new(15, 1).expect("1.5")
                    );
                    3
                ]),
            ),
        ],
    );
    let atoms = AtomMatrix::build(&catalogue, &tick, &support.predicates()).expect("atoms");
    let out = decide_batch(&support, &subjects, &atoms).expect("decided");
    // No M1 → the reclaim is unknown → skip+note: no retest, the cause noted.
    assert_eq!(chain_row(&out[0]), "default");
    assert!(atoms.noted().any(|(name, _)| name == "m5_reclaim_band"));
    // The watched band breaks out on this bar → its breakout goes first, no retest (Q2).
    assert_eq!(chain_row(&out[1]), "default");
    // Nothing watched → the reclaim is the retest.
    assert_eq!(chain_row(&out[2]), "s1");
}
