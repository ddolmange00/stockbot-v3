//! Compose (design §3, §3-1): one sell by the compose order, protective first (I1 · I2); with
//! a sell no raise and no add; the highest raise below the mark, equal levels to the earlier
//! row; at most one add, none after a stop-moving raise where the axis says so; revisions from
//! the zone transitions; a sell, raise or add the order does not rank is property 2.

use std::collections::BTreeMap;

use stock_domain::numeric::Price;
use stock_judge::{
    Action, ComposeOrder, Decided, MachineDecisions, RaiseContext, RevisionKind, RowRef, Verb,
    check_sets, compose_add, settle,
};

const ORDER: &str = r#"
[compose]
version = "compose.test.1"
sell = ["exit.x1", "exit.x2", "exit.x3", "extended.e3", "exit.x4", "zone.resist.r3", "zone.resist.r10", "pm.v1", "exit.x5", "exit.x6", "exit.x7", "exit.x8"]
raise = ["pm.v2", "pm.v3", "zone.resist.r1", "zone.resist.r5", "invalid.brk_b2"]
add = ["zone.add.a2", "pm.b5", "pm.v4", "ladder.l12", "ladder.l9", "ladder.l11"]
strengthen = ["zone.resist.r1"]
weaken = ["zone.resist.r3", "zone.resist.r4", "zone.resist.r5"]
"#;

fn order() -> ComposeOrder {
    ComposeOrder::load(ORDER).expect("order")
}

fn row(text: &str) -> RowRef {
    RowRef::parse(text).expect("row")
}

fn act(verb: Verb, args: &[&str]) -> Action {
    Action {
        verb,
        args: args.iter().map(|arg| (*arg).to_owned()).collect(),
    }
}

fn decided(text: &str, actions: Vec<Action>, code: &str, protective: bool) -> Decided {
    Decided {
        row: row(text),
        actions,
        code: Some(code.to_owned()),
        protective,
    }
}

fn machine(name: &str, decided: Vec<Decided>) -> MachineDecisions {
    MachineDecisions {
        machine: name.to_owned(),
        decided,
        transition: None,
    }
}

fn price(raw: i64) -> Price {
    Price::new(raw, 0).expect("price")
}

/// Levels `hl` = 100, `be` = 100, `be_high` = 101, `far` = 300; mark 200, stop 90; the grid
/// keeps every level.
fn levels(name: &str) -> Option<Price> {
    match name {
        "hl" | "be" => Some(price(100)),
        "be_high" => Some(price(101)),
        "far" => Some(price(300)),
        _ => None,
    }
}

fn aligned(level: Price) -> Option<Price> {
    Some(level)
}

fn context() -> RaiseContext<'static> {
    RaiseContext {
        mark: Some(price(200)),
        stop: Some(price(90)),
        level: &levels,
        align: &aligned,
        filter_each: true,
    }
}

fn playbook_context() -> RaiseContext<'static> {
    RaiseContext {
        filter_each: false,
        ..context()
    }
}

/// I1: the stop breach (protective, `exit.x3`) wins over the strong zone rejection's take-profit
/// on the same tick; the take-profit is recorded superseded, and nothing raises or adds.
#[test]
fn a_protective_sell_wins_and_the_rest_is_superseded() {
    let machines = vec![
        machine(
            "zone.resist",
            vec![decided(
                "zone.resist.r3",
                vec![act(Verb::SellDiscretionary, &["TAKE_PROFIT"])],
                "PM_TP_ZONE_REJECT",
                false,
            )],
        ),
        machine(
            "exit",
            vec![decided(
                "exit.x3",
                vec![act(Verb::SellProtective, &[])],
                "PROTECTIVE_STOP",
                true,
            )],
        ),
        machine(
            "pm",
            vec![
                decided(
                    "pm.v2",
                    vec![act(Verb::RaiseStop, &["hl"])],
                    "STRUCTURE_BREAKEVEN",
                    false,
                ),
                decided(
                    "pm.v4",
                    vec![act(Verb::AskAdd, &["STRUCTURAL"])],
                    "PYRAMID",
                    false,
                ),
            ],
        ),
    ];
    let settled = settle(&order(), &machines, &context()).expect("settled");
    let sell = settled.sell.clone().expect("a sell");
    assert_eq!(sell.row, row("exit.x3"));
    assert_eq!(sell.action.verb, Verb::SellProtective);
    assert_eq!(
        settled.superseded,
        [(row("zone.resist.r3"), Some("PM_TP_ZONE_REJECT".to_owned()))]
    );
    assert!(settled.raise.is_none());
    assert!(settled.asks.is_empty());
    let plan = compose_add(&order(), settled, Vec::new(), true).expect("plan");
    assert!(plan.add.is_none());
}

/// I2: the failed breakout (protective column) wins over the lattice's discretionary sell.
#[test]
fn a_failed_breakout_wins_over_the_lattice_sell() {
    let machines = vec![
        machine(
            "pm",
            vec![decided(
                "pm.v1",
                vec![act(Verb::SellDiscretionary, &["EXIT"])],
                "REVERSE_SIGNAL",
                false,
            )],
        ),
        machine(
            "exit",
            vec![decided(
                "exit.x4",
                vec![act(Verb::SellProtective, &[])],
                "FAILED_BREAKOUT",
                true,
            )],
        ),
    ];
    let settled = settle(&order(), &machines, &context()).expect("settled");
    assert_eq!(settled.sell.expect("a sell").row, row("exit.x4"));
    assert_eq!(settled.superseded[0].0, row("pm.v1"));
}

/// The highest raise below the mark: equal levels go to the earlier row of the raise order
/// (structure before break-even); a strictly higher break-even wins; a level that cannot be
/// priced, or at or above the mark, is dropped.
#[test]
fn the_highest_raise_wins_and_equal_levels_go_to_the_earlier_row() {
    let tie = vec![machine(
        "pm",
        vec![
            decided(
                "pm.v3",
                vec![act(Verb::RaiseStop, &["be"])],
                "BREAKEVEN_ARM",
                false,
            ),
            decided(
                "pm.v2",
                vec![act(Verb::RaiseStop, &["hl"])],
                "STRUCTURE_BREAKEVEN",
                false,
            ),
        ],
    )];
    let settled = settle(&order(), &tie, &context()).expect("settled");
    let raise = settled.raise.expect("a raise");
    assert_eq!(raise.row, row("pm.v2"));
    assert_eq!(raise.level, price(100));
    assert!(settled.raise_moves_stop);

    let higher = vec![machine(
        "pm",
        vec![
            decided(
                "pm.v2",
                vec![act(Verb::RaiseStop, &["hl"])],
                "STRUCTURE_BREAKEVEN",
                false,
            ),
            decided(
                "pm.v3",
                vec![act(Verb::RaiseStop, &["be_high"])],
                "BREAKEVEN_ARM",
                false,
            ),
        ],
    )];
    assert_eq!(
        settle(&order(), &higher, &context())
            .expect("settled")
            .raise
            .expect("a raise")
            .row,
        row("pm.v3")
    );

    let dropped = vec![machine(
        "zone.resist",
        vec![
            decided(
                "zone.resist.r1",
                vec![act(Verb::RaiseStop, &["far"])],
                "PM_ZONE_BREAKOUT",
                false,
            ),
            decided(
                "zone.resist.r5",
                vec![act(Verb::RaiseStop, &["unpriced"])],
                "PM_ZONE_REJECT",
                false,
            ),
        ],
    )];
    let settled = settle(&order(), &dropped, &context()).expect("settled");
    assert!(settled.raise.is_none());
    assert_eq!(
        settled.dropped_raises,
        [
            (row("zone.resist.r1"), "NOT_BELOW_MARK"),
            (row("zone.resist.r5"), "LEVEL_UNKNOWN")
        ]
    );
}

/// The two mark filters: with an offer at 300 (above the mark 200) and one at 100, a V4 lot
/// raises to 100 (each filtered, then the highest); a playbook lot raises nothing (the highest,
/// 300, is not below the mark).
#[test]
fn the_mark_filter_is_the_axis_s() {
    let offers = vec![machine(
        "zone.resist",
        vec![
            decided(
                "zone.resist.r1",
                vec![act(Verb::RaiseStop, &["far"])],
                "PM_ZONE_BREAKOUT",
                false,
            ),
            decided(
                "zone.resist.r5",
                vec![act(Verb::RaiseStop, &["hl"])],
                "PM_ZONE_REJECT",
                false,
            ),
        ],
    )];
    let v4 = settle(&order(), &offers, &context()).expect("settled");
    assert_eq!(v4.raise.expect("a raise").level, price(100));
    let playbook = settle(&order(), &offers, &playbook_context()).expect("settled");
    assert!(playbook.raise.is_none());
    assert_eq!(
        playbook.dropped_raises,
        [(row("zone.resist.r1"), "NOT_BELOW_MARK")]
    );
}

/// One add a tick, the first of the add order (the zone's over the variant's); none after a
/// raise that moved the stop where the axis says `add_after_raise = false` (a V4 lot).
#[test]
fn one_add_a_tick_and_none_after_a_stop_moving_raise_on_a_v4_lot() {
    let machines = vec![
        machine(
            "pm",
            vec![
                decided(
                    "pm.v2",
                    vec![act(Verb::RaiseStop, &["hl"])],
                    "STRUCTURE_BREAKEVEN",
                    false,
                ),
                decided(
                    "pm.b5",
                    vec![act(Verb::AskAdd, &["PM_ADD_PULLBACK_HIGH_BREAK"])],
                    "PM_ADD_PULLBACK_HIGH_BREAK",
                    false,
                ),
            ],
        ),
        machine(
            "zone.add",
            vec![decided(
                "zone.add.a2",
                vec![act(Verb::AskAdd, &["PM_ADD_ZONE_BREAKOUT"])],
                "PM_ADD_ZONE_BREAKOUT",
                false,
            )],
        ),
    ];
    let settled = settle(&order(), &machines, &context()).expect("settled");
    let asks = settled.asks.clone();
    let playbook = compose_add(&order(), settled.clone(), asks.clone(), true).expect("plan");
    assert_eq!(playbook.add.expect("an add").row, row("zone.add.a2"));
    assert_eq!(playbook.suppressed_adds, [(row("pm.b5"), "ONE_ADD_A_TICK")]);

    let v4 = compose_add(&order(), settled, asks, false).expect("plan");
    assert!(v4.add.is_none());
    assert_eq!(v4.suppressed_adds.len(), 2);
    assert!(
        v4.suppressed_adds
            .iter()
            .all(|(_, why)| *why == "RAISE_THIS_TICK")
    );
}

/// The zone breakout's transition strengthens the scenario; compose is its one writer.
#[test]
fn a_zone_breakout_transition_strengthens_the_scenario() {
    let mut zone = machine(
        "zone.resist",
        vec![decided(
            "zone.resist.r1",
            vec![act(Verb::RaiseStop, &["hl"])],
            "PM_ZONE_BREAKOUT",
            false,
        )],
    );
    zone.transition = Some(("Touched".to_owned(), "Idle".to_owned(), "r1".to_owned()));
    let settled = settle(&order(), &[zone], &context()).expect("settled");
    assert_eq!(
        settled.revisions,
        [(RevisionKind::Strengthen, row("zone.resist.r1"))]
    );
}

#[test]
fn an_action_the_order_does_not_rank_is_property_2() {
    let unranked = vec![machine(
        "exit",
        vec![decided(
            "exit.x99",
            vec![act(Verb::SellProtective, &[])],
            "X",
            true,
        )],
    )];
    let refused = settle(&order(), &unranked, &context()).expect_err("unranked");
    assert_eq!(refused.code(), "PROPERTY_2");

    let actions = [act(Verb::AskAdd, &["STRUCTURAL"])];
    let rows = [("x1", &actions[..])];
    assert_eq!(
        order()
            .check_rows("exit", rows)
            .expect_err("an add not ranked")
            .code(),
        "PROPERTY_2"
    );
    assert_eq!(
        ComposeOrder::load("[compose]\nversion = \"v\"\nsell = [\"exit.x1\", \"exit.x1\"]\n")
            .expect_err("twice")
            .code(),
        "TABLE_DOCUMENT"
    );
}

/// A `set` names a machine the table set loads and one of its states; a misspelt machine or
/// state refuses at load.
#[test]
fn a_set_names_a_loaded_machine_and_one_of_its_states() {
    let mut machines = BTreeMap::new();
    machines.insert(
        "zone.support".to_owned(),
        vec![
            "None".to_owned(),
            "Broken".to_owned(),
            "Retested".to_owned(),
        ],
    );
    let good = [act(Verb::Set, &["zone.support", "Broken"])];
    assert!(check_sets(&machines, "zone.resist", [("r1", &good[..])]).is_ok());
    let machine = [act(Verb::Set, &["zone.supprt", "Broken"])];
    assert!(check_sets(&machines, "zone.resist", [("r1", &machine[..])]).is_err());
    let state = [act(Verb::Set, &["zone.support", "Brokn"])];
    assert!(check_sets(&machines, "zone.resist", [("r1", &state[..])]).is_err());
}
