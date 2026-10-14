//! The zone machine's four tables (`strategies/judge/zone_*.toml`, design appendix A) on
//! hand-traced subjects: the breakout, a rejection on the bar that first touches the band (D1 -
//! the flag is set before the decision), the weak rejection's trail, a new watch, the machine
//! idle without X and H, a strong rejection while a sell works (r3w), no watch on a retest's bar;
//! the take-profit retried and given up; the zone add; the retest's skip+note without M1 and no
//! retest on a breakout's bar (the tag's one event a bar, lead 10-14 Q2); only the protective set
//! ranks above the zone's take-profit (Q4, I1).

mod common;

use std::collections::BTreeMap;

use common::{COMPOSE, Spelled, catalogue, chain_row, num, pattern};
use stock_judge::machines::{
    ZoneAdd, ZoneAddState as AddState, ZoneResist as Resist, ZoneResistState as ResistState,
    ZoneSupport as Support, ZoneSupportState as SupportState, ZoneTp as TakeProfit,
    ZoneTpState as TpState,
};
use stock_judge::{
    AtomMatrix, ComposeOrder, Machine, MatrixInput, Outcome, Subject, Table, Verb, check_sets,
    decide_batch, machine_states,
};
use stock_strategy::eval::{Column, ColumnInput};

const RESIST: &str = include_str!("../../../strategies/judge/zone_resist.toml");
const SUPPORT: &str = include_str!("../../../strategies/judge/zone_support.toml");
const ADD: &str = include_str!("../../../strategies/judge/zone_add.toml");
const TP: &str = include_str!("../../../strategies/judge/zone_tp.toml");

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
    let tp = Table::<TakeProfit>::load(TP, &catalogue, &Spelled).expect("tp");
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
    order
        .check_rows(
            TakeProfit::ID,
            tp.rows()
                .iter()
                .map(|r| (r.id.as_str(), r.actions.as_slice())),
        )
        .expect("tp ranked");
    // The resistance side sets the other three sub-machines: each target is loaded.
    let machines: BTreeMap<String, Vec<String>> = [
        machine_states::<Resist>(),
        machine_states::<Support>(),
        machine_states::<ZoneAdd>(),
        machine_states::<TakeProfit>(),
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
    // under 97 → a strong rejection (5 >= 4.159) above the average (99 > 90) on the same bar.
    assert_eq!(chain_row(&out[1]), "r3");
    // 2: a rejection with no strength known → weak → the trail raise.
    assert_eq!(chain_row(&out[2]), "r5");
    // 3: idle, res1 after the fill, not the support, 99 >= 98 near, 99 and 99 under 100 → watch.
    assert_eq!(chain_row(&out[3]), "r8");
    // 4: no X / H → the zone machine does nothing, whatever the bar.
    assert_eq!(chain_row(&out[4]), "r0");
    // 5: subject 1's strong rejection while a sell works → recorded and weakened, no sell.
    assert_eq!(chain_row(&out[5]), "r3w");
    if let Outcome::Decided(decision) = &out[5].chain {
        assert!(
            decision
                .actions
                .iter()
                .all(|action| !matches!(action.verb, Verb::SellDiscretionary | Verb::Set))
        );
    }
    // 6: subject 3's watch on a bar the broken band's retest fires → no watch (Q2).
    assert_eq!(chain_row(&out[6]), "default");
}

/// Lead 10-14 (Q4, I1): the only sells compose ranks above the zone's take-profit are the
/// protective set — a bar whose chosen sell is a zone row had no other exit decided above it, as
/// the tag's zone take-profit returned before any other exit was judged.
#[test]
fn only_the_protective_set_ranks_above_the_zone_take_profit() {
    let order = ComposeOrder::load(COMPOSE).expect("compose");
    let sells: Vec<String> = order.sells().iter().map(ToString::to_string).collect();
    let first = sells
        .iter()
        .position(|row| row.starts_with("zone."))
        .expect("a zone sell");
    assert_eq!(
        sells[..first],
        [
            "exit.x1",
            "exit.x2e",
            "exit.x2",
            "exit.x3",
            "extended.e3",
            "exit.x4"
        ]
    );
    assert_eq!(sells[first..first + 2], ["zone.resist.r3", "zone.tp.t2"]);
}

#[test]
fn the_take_profit_add_and_retest_follow_the_traced_subjects() {
    let catalogue = catalogue();
    let tp = Table::<TakeProfit>::load(TP, &catalogue, &Spelled).expect("tp");
    let subjects = vec![
        Subject {
            state: TpState::Pending,
            event: bar(),
        },
        Subject {
            state: TpState::Pending,
            event: bar(),
        },
        Subject {
            state: TpState::Pending,
            event: bar(),
        },
    ];
    let tick = input(
        3,
        vec![
            ("sell_working", pattern("FFT")),
            ("trigger_close", numbers(&[Some(95), Some(90), Some(95)])),
            ("avg_price", numbers(&[Some(90); 3])),
        ],
    );
    let atoms = AtomMatrix::build(&catalogue, &tick, &tp.predicates()).expect("atoms");
    let out = decide_batch(&tp, &subjects, &atoms).expect("decided");
    // 95 > 90 → sell again; 90 not above 90 → given up; a working sell → done.
    assert_eq!(chain_row(&out[0]), "t2");
    assert_eq!(chain_row(&out[1]), "t3");
    assert_eq!(chain_row(&out[2]), "t1");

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
    ];
    let tick = input(
        2,
        vec![
            ("adds_taken_since_pending", pattern("FF")),
            ("trigger_close", numbers(&[Some(105), Some(99)])),
            ("support_band_lo", numbers(&[Some(100); 2])),
        ],
    );
    let atoms = AtomMatrix::build(&catalogue, &tick, &add.predicates()).expect("atoms");
    let out = decide_batch(&add, &subjects, &atoms).expect("decided");
    // 105 > 100 → still pending, asks; 99 under the support low → cleared.
    assert_eq!(chain_row(&out[0]), "a2b");
    assert_eq!(chain_row(&out[1]), "a1");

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
