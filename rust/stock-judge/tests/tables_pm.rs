//! The pm table (`strategies/judge/pm.toml`, design appendix B) on hand-traced subjects: the V4
//! ladder of a lot that is no playbook lot (the open Shadow lots), the playbook variants, the
//! refusal codes of an add that was asked for and refused (and none where the row does not
//! apply), and compose's V4 rule that a tick whose raise moved the stop adds nothing.

mod common;

use std::collections::BTreeMap;

use common::{PM, Spelled, catalogue, chain_row, independent_rows, num, pattern};
use stock_domain::numeric::Price;
use stock_judge::machines::{Pm, PmState};
use stock_judge::{
    AtomMatrix, ComposeOrder, Machine, MachineDecisions, MatrixInput, RaiseContext, Subject, Table,
    Verb, compose_add, decide_batch, settle,
};
use stock_strategy::eval::{Column, ColumnInput};

/// | atom | 0 V4 | 1 V4 | 2 V4 | 3 PULL | 4 V4 (no ⑥.5) | 5 PULL | 6 PULL | 7 PULL | 8 PULL | 9 PULL | 10 PULL |
/// |---|---|---|---|---|---|---|---|---|---|---|---|
/// | playbook_lot | F | F | F | T | F | T | T | T | T | T | T |
/// | human_manual_lot | F | F | F | F | F | F | F | F | F | F | F |
/// | reverse_signal_fires | T | F | F | F | F | F | F | F | F | F | F |
/// | structure_raise_ready | T | T | F | F | F | F | F | F | F | F | F |
/// | breakeven_raise_ready | F | T | F | F | F | F | F | F | F | F | F |
/// | pyramid_enabled | T | T | T | T | F | F | F | F | T | T | T |
/// | sleeve_swing | T | T | T | T | T | T | T | T | T | T | T |
/// | adds_lt_max | T | T | T | T | T | T | T | T | T | T | T |
/// | stop_ge_avg | T | T | F | T | T | F | F | F | T | T | T |
/// | new_high_close_and_mark | T | T | T | T | T | T | T | T | T | T | T |
/// | overheat_known | T | T | T | T | T | T | T | T | T | T | T |
/// | add_qty_ge_1 | T | T | T | T | T | T | T | T | T | T | T |
/// | projected_stop_lt_mark | T | T | T | T | T | T | T | T | T | T | T |
/// | pb_risk_defined | F | F | F | T | F | T | T | T | T | T | T |
/// | protected_zone_frozen | F | F | F | T | F | T | T | F | F | F | F |
/// | m5_reclaim_protected | F | F | F | T | F | T | F | F | F | F | F |
/// | zone_raise_gt_stop | F | F | F | T | F | T | T | F | F | F | F |
/// | zone_raise_ge_true_be | F | F | F | T | F | F | F | F | F | F | F |
/// | m5_reclaim_protected_failed | F | F | F | F | F | F | T | F | F | F | F |
/// | pb_add_pullback_high_break | F | F | F | T | F | F | F | F | T | F | F |
/// | pullback_high_broken | — | — | — | T | — | — | — | — | T | — | — |
/// | adds_lt_pb_max | F | F | F | T | F | F | F | F | T | T | T |
/// | tp1_guard_or_waived | F | F | F | T | F | F | F | T | F | T | F |
/// | pullback_since_last_add_or_tp1 | F | F | F | T | F | F | F | F | T | T | T |
/// | price_clear_of_upper_limit | F | F | F | T | F | F | F | F | T | T | T |
/// | room_over_stop | F | F | F | T | F | F | F | F | T | T | T |
/// | add_keeps_average_under_stop | F | F | F | T | F | F | F | F | T | T | T |
/// | wide_up_bars_3 | F | F | F | F | F | F | F | F | F | F | F |
/// | held_brk_setup_fired | F | F | F | F | F | F | F | F | F | T | T |
/// | profile_swing | F | F | F | T | F | T | T | T | T | T | T |
/// | profile_day | F | F | F | F | F | F | F | F | F | F | F |
/// | d1_close / overheat_line | 100 / 110 | 100 / 110 | 100 / 110 | 100 / 110 | 100 / 110 | 100 / 110 | 100 / 110 | 120 / 110 | 100 / 110 | 100 / 110 | 100 / 110 |
/// | trigger_close / protected_zone_hi | — | — | — | 105 / 102 | — | 103 / 101 | — / 101 | — | — | — | — |
/// | tick_rvol / rvol_min | — | — | — | 2 / 1 | — | — | — | — | 2 / 1 | — | — |
fn tick() -> (Vec<Subject<Pm>>, MatrixInput) {
    let subjects = (0..11)
        .map(|_| Subject {
            state: PmState::Live,
            event: Some("bar".to_owned()),
        })
        .collect();
    let all = "TTTTTTTTTTT";
    let columns = ColumnInput::new(
        11,
        [
            ("playbook_lot", pattern("FFFTFTTTTTT")),
            ("human_manual_lot", pattern("FFFFFFFFFFF")),
            // FIX-1025 H6: none of these lots is on the V2 tranche pin.
            ("pyramid_rule_v1", pattern(all)),
            ("reverse_signal_fires", pattern("TFFFFFFFFFF")),
            ("structure_raise_ready", pattern("TTFFFFFFFFF")),
            ("breakeven_raise_ready", pattern("FTFFFFFFFFF")),
            ("pyramid_enabled", pattern("TTTTFFFFTTT")),
            ("sleeve_swing", pattern(all)),
            ("adds_lt_max", pattern(all)),
            ("stop_ge_avg", pattern("TTFTTFFFTTT")),
            ("new_high_close_and_mark", pattern(all)),
            ("overheat_known", pattern(all)),
            ("add_qty_ge_1", pattern(all)),
            ("projected_stop_lt_mark", pattern(all)),
            ("pb_risk_defined", pattern("FFFTFTTTTTT")),
            ("protected_zone_frozen", pattern("FFFTFTTFFFF")),
            ("m5_reclaim_protected", pattern("FFFTFTFFFFF")),
            ("zone_raise_gt_stop", pattern("FFFTFTTFFFF")),
            ("zone_raise_ge_true_be", pattern("FFFTFFFFFFF")),
            ("m5_reclaim_protected_failed", pattern("FFFFFFTFFFF")),
            ("pb_add_pullback_high_break", pattern("FFFTFFFFTFF")),
            ("pullback_high_broken", pattern("---T----T--")),
            ("adds_lt_pb_max", pattern("FFFTFFFFTTT")),
            ("tp1_guard_or_waived", pattern("FFFTFFFTFTF")),
            ("pullback_since_last_add_or_tp1", pattern("FFFTFFFFTTT")),
            ("price_clear_of_upper_limit", pattern("FFFTFFFFTTT")),
            ("room_over_stop", pattern("FFFTFFFFTTT")),
            ("add_keeps_average_under_stop", pattern("FFFTFFFFTTT")),
            ("wide_up_bars_3", pattern("FFFFFFFFFFF")),
            ("held_brk_setup_fired", pattern("FFFFFFFFFTT")),
            // FLOW-1018 §1-7 '프로필': every playbook lot here is a swing lot.
            ("profile_swing", pattern("FFFTFTTTTTT")),
            // FIX-1025 H4: every lot here has its legs done and filled (the support raise may
            // fire).
            ("legs_done", pattern(all)),
            ("legs_filled", pattern(all)),
            ("profile_day", pattern("FFFFFFFFFFF")),
            (
                "d1_close",
                Column::Number(vec![
                    num(100),
                    num(100),
                    num(100),
                    num(100),
                    num(100),
                    num(100),
                    num(100),
                    num(120),
                    num(100),
                    num(100),
                    num(100),
                ]),
            ),
            ("overheat_line", Column::Number(vec![num(110); 11])),
            (
                "trigger_close",
                Column::Number(vec![
                    None,
                    None,
                    None,
                    num(105),
                    None,
                    num(103),
                    None,
                    None,
                    None,
                    None,
                    None,
                ]),
            ),
            (
                "protected_zone_hi",
                Column::Number(vec![
                    None,
                    None,
                    None,
                    num(102),
                    None,
                    num(101),
                    num(101),
                    None,
                    None,
                    None,
                    None,
                ]),
            ),
            (
                "tick_rvol",
                Column::Number(vec![
                    None,
                    None,
                    None,
                    num(2),
                    None,
                    None,
                    None,
                    None,
                    num(2),
                    None,
                    None,
                ]),
            ),
            ("rvol_min", Column::Number(vec![num(1); 11])),
        ],
    )
    .expect("columns");
    (
        subjects,
        MatrixInput {
            columns,
            causes: BTreeMap::new(),
        },
    )
}

#[test]
fn the_pm_table_follows_the_traced_subjects() {
    let catalogue = catalogue();
    let table = Table::<Pm>::load(PM, &catalogue, &Spelled).expect("pm");
    assert!(stock_judge::property::findings(&table, &catalogue).is_empty());
    let order = ComposeOrder::load(common::COMPOSE).expect("compose");
    order
        .check_rows(
            Pm::ID,
            table
                .rows()
                .iter()
                .map(|row| (row.id.as_str(), row.actions.as_slice())),
        )
        .expect("ranked");
    let (subjects, input) = tick();
    let atoms = AtomMatrix::build(&catalogue, &input, &table.predicates()).expect("atoms");
    let out = decide_batch(&table, &subjects, &atoms).expect("decided");

    // 0: V4 - the reverse signal and the structure raise both true (compose sells).
    assert_eq!(independent_rows(&out[0]), ["v1", "v2", "v4"]);
    // 1: V4 - both raise stages and the structural add.
    assert_eq!(independent_rows(&out[1]), ["v2", "v3", "v4"]);
    // 2: V4 - the add asked and refused on the stop under the average.
    assert!(independent_rows(&out[2]).is_empty());
    assert_eq!(
        out[2].refusals,
        [("v4".to_owned(), "stop_below_average".to_owned())]
    );
    // 3: a PM-PULL lot - the support-confirmed true break-even (FLOW-1018 §1-6) and the
    // pullback-high add with the pyramid guard held (FLOW-1018 §1-7: past TP1, a pullback since,
    // not overheated, clear of the upper limit, room over the stop, the average kept under it);
    // the V4 rows do not apply, and nothing is recorded refused for them.
    assert_eq!(independent_rows(&out[3]), ["b1s_true", "b5_pull"]);
    assert!(out[3].refusals.is_empty());
    // 4: a V4 lot whose market does not pyramid, nothing else true: nothing (an ACCUMULATE lot
    //    is the bar scheduler's hold, not a pm row).
    assert!(independent_rows(&out[4]).is_empty());
    assert_eq!(chain_row(&out[4]), "default");
    // 5: a PM-PULL lot whose support-confirmed level is under the average plus the round trip:
    // the structural raise, never the true break-even (the two rows exclude each other).
    assert_eq!(independent_rows(&out[5]), ["b1s_struct"]);
    // 6: a PM-PULL lot whose protected zone's M5 reclaim was invalidated (FLOW-1018 §1-6): the
    // retirement row alone - no support-confirmed raise.
    assert_eq!(independent_rows(&out[6]), ["b1f"]);
    // 7: a PM-PULL lot past TP1 whose D1 close 120 is over the overheat line 110 (FLOW-1018 §1-7
    // G-8): the overheat tighten.
    assert_eq!(independent_rows(&out[7]), ["b6_heat"]);
    // 8: a PM-PULL lot whose pullback-high add fires before TP1 (the guard not set, FLOW-1018
    // §1-7 pyramid guard 1): refused, and the refusal named.
    assert!(independent_rows(&out[8]).is_empty());
    assert_eq!(
        out[8].refusals,
        [("b5_pull".to_owned(), "pyramid_before_tp1".to_owned())]
    );
    // 9: a PM-PULL lot whose own breakout signal fired (its instrument's STRUCTURE.SETUPS, FLOW-1018
    // §1-8) past TP1 with the pyramid guard held: the held breakout add - the pullback-high add's
    // trigger did not fire.
    assert_eq!(independent_rows(&out[9]), ["b5_held_brk"]);
    assert!(out[9].refusals.is_empty());
    // 10: the same signal before TP1: refused, the guard's code named - the signal never buys
    // around the guard.
    assert!(independent_rows(&out[10]).is_empty());
    assert_eq!(
        out[10].refusals,
        [("b5_held_brk".to_owned(), "pyramid_before_tp1".to_owned())]
    );
}

fn price(raw: i64) -> Price {
    Price::new(raw, 0).expect("price")
}

/// Subject 1 composed: the structure raise (100) and break-even (100) tie → the structure row;
/// it moves the stop (90), so the V4 lot's structural add is suppressed this tick.
#[test]
fn a_v4_tick_whose_raise_moves_the_stop_adds_nothing() {
    let catalogue = catalogue();
    let table = Table::<Pm>::load(PM, &catalogue, &Spelled).expect("pm");
    let order = ComposeOrder::load(common::COMPOSE).expect("compose");
    let (subjects, input) = tick();
    let atoms = AtomMatrix::build(&catalogue, &input, &table.predicates()).expect("atoms");
    let out = decide_batch(&table, &subjects, &atoms).expect("decided");
    let machines = [MachineDecisions::of(&out[1], PmState::Live)];
    let levels = |name: &str| match name {
        "hl_less_cushion" | "breakeven" => Some(price(100)),
        _ => None,
    };
    let align = |level: Price| Some(level);
    let context = RaiseContext {
        mark: Some(price(120)),
        stop: Some(price(90)),
        level: &levels,
        align: &align,
    };
    let settled = settle(&order, &machines, &context).expect("settled");
    assert_eq!(settled.raise.as_ref().expect("a raise").row.row, "v2");
    assert!(settled.raise_moves_stop);
    let asks = settled.asks.clone();
    let plan = compose_add(&order, settled, asks, false).expect("plan");
    assert!(plan.add.is_none());
    assert_eq!(plan.suppressed_adds.len(), 1);
}

/// FLOW-1018 §1-5 rule 4 (lead 10-18 decision B): the absorption add — a playbook lot whose trim
/// filled and whose instrument's absorption reclaim fired raises to the reclaim's floor and asks
/// the add, once a filing, each refusal named; a trim that did not fill, an add already taken for
/// the filing, or a reclaim judged before the trim's day asks nothing. A person's lot (lead 10-18:
/// the system adds no risk to it) asks no add at all — a PB_PULL lot with F4 fired and its trim
/// filled gets neither the absorption add nor a pyramid add, and a person's lot with no playbook
/// (V4-managed) no structural add; neither records a refusal.
///
/// | atom | 0 | 1 | 2 | 3 | 4 | 5 person | 6 person V4 |
/// |---|---|---|---|---|---|---|---|
/// | playbook_lot | T | T | T | T | T | T | F |
/// | human_manual_lot | F | F | F | F | F | T | T |
/// | held_absorb_fired | T | T | T | T | T | T | — |
/// | absorb_reclaim_after_trim | T | T | T | T | F | T | — |
/// | adverse_trim_filled | T | T | F | T | T | T | — |
/// | absorb_add_taken_for_filing | F | F | F | T | F | F | — |
/// | adds_lt_pb_max | T | T | T | T | T | T | — |
/// | absorb_add_price_gt_stop | T | T | T | T | T | T | — |
/// | absorb_add_within_initial_r | T | F | T | T | T | T | — |
/// | pyramid_enabled · sleeve_swing · stop_ge_avg · overheat_known · add_qty_ge_1 · projected_stop_lt_mark | — | — | — | — | — | T | T |
/// | pb_add_pullback_high_break · held_brk_setup_fired · the rest of the pyramid guard | — | — | — | — | — | T | — |
/// | adds_lt_max · new_high_close_and_mark | — | — | — | — | — | — | T |
#[test]
fn the_absorption_add_follows_the_filled_trim_and_the_reclaim() {
    let catalogue = catalogue();
    let table = Table::<Pm>::load(PM, &catalogue, &Spelled).expect("pm");
    let subjects: Vec<Subject<Pm>> = (0..7)
        .map(|_| Subject {
            state: PmState::Live,
            event: Some("bar".to_owned()),
        })
        .collect();
    // Subject 5's pyramid rows (b5_pull, b5_held_brk) and subject 6's structural add (v4) would
    // all hold but for the person's lot.
    let person = "-----T-";
    let persons = "-----TT";
    let v4 = "------T";
    let columns = ColumnInput::new(
        7,
        [
            ("playbook_lot", pattern("TTTTTTF")),
            ("human_manual_lot", pattern("FFFFFTT")),
            ("pyramid_rule_v1", pattern("TTTTTTT")),
            ("held_absorb_fired", pattern("TTTTTT-")),
            ("absorb_reclaim_after_trim", pattern("TTTTFT-")),
            ("adverse_trim_filled", pattern("TTFTTT-")),
            ("absorb_add_taken_for_filing", pattern("FFFTFF-")),
            ("adds_lt_pb_max", pattern("TTTTTT-")),
            // FLOW-1018 §1-7 '프로필': the absorption add is a swing lot's.
            ("profile_swing", pattern("TTTTTT-")),
            ("absorb_add_price_gt_stop", pattern("TTTTTT-")),
            ("absorb_add_within_initial_r", pattern("TFTTTT-")),
            ("pyramid_enabled", pattern(persons)),
            ("sleeve_swing", pattern(persons)),
            ("stop_ge_avg", pattern(persons)),
            ("overheat_known", pattern(persons)),
            ("add_qty_ge_1", pattern(persons)),
            ("projected_stop_lt_mark", pattern(persons)),
            ("pb_add_pullback_high_break", pattern(person)),
            ("held_brk_setup_fired", pattern(person)),
            ("pullback_high_broken", pattern(person)),
            ("tp1_guard_or_waived", pattern(person)),
            ("pullback_since_last_add_or_tp1", pattern(person)),
            ("price_clear_of_upper_limit", pattern(person)),
            ("room_over_stop", pattern(person)),
            ("add_keeps_average_under_stop", pattern(person)),
            ("adds_lt_max", pattern(v4)),
            ("new_high_close_and_mark", pattern(v4)),
            (
                "d1_close",
                Column::Number(vec![None, None, None, None, None, num(100), num(100)]),
            ),
            (
                "overheat_line",
                Column::Number(vec![None, None, None, None, None, num(110), num(110)]),
            ),
            (
                "tick_rvol",
                Column::Number(vec![None, None, None, None, None, num(2), None]),
            ),
            (
                "rvol_min",
                Column::Number(vec![None, None, None, None, None, num(1), None]),
            ),
        ],
    )
    .expect("columns");
    let input = MatrixInput {
        columns,
        causes: BTreeMap::new(),
    };
    let atoms = AtomMatrix::build(&catalogue, &input, &table.predicates()).expect("atoms");
    let out = decide_batch(&table, &subjects, &atoms).expect("decided");
    assert_eq!(independent_rows(&out[0]), ["b7_absorb"]);
    assert!(out[0].refusals.is_empty());
    assert!(independent_rows(&out[1]).is_empty());
    assert_eq!(
        out[1].refusals,
        [(
            "b7_absorb".to_owned(),
            "absorb_add_over_initial_r".to_owned()
        )]
    );
    for i in [2, 3, 4, 5, 6] {
        assert!(independent_rows(&out[i]).is_empty(), "{i}");
        assert!(out[i].refusals.is_empty(), "{i}");
    }
}

/// FLOW-1018 §1-7 '구현 10-18 — 프로필' (정민님 2026-10-18): the profile's rows — the day lot's own
/// trail (PB-MOM's from the entry, the others' from TP1 or the surge), its fast break-even and its
/// surge's break-even, its intraday climax's low (G2 strategy audit L2); the swing lot's D1 trail
/// after TP1 only (none before TP1, a true break-even alone included — G2 strategy audit L1) and
/// its strong band's floor; a day lot's add refused by its profile, the swing lot's asked.
///
/// | atom | 0 day MOM | 1 day | 2 day | 3 swing | 4 swing | 5 day add | 6 swing add |
/// |---|---|---|---|---|---|---|---|
/// | profile_day | T | T | T | F | F | T | F |
/// | profile_swing | F | F | F | T | T | F | T |
/// | pm_variant_mom | T | F | F | F | F | F | F |
/// | legs_done | T | T | F | T | T | — | — |
/// | price_over_entry_plus_1atr | F | F | T | F | F | — | — |
/// | trail_swing_low_known | T | T | F | F | F | — | — |
/// | day_trail_started | F | T | F | — | — | — | — |
/// | day_structure_over_be | F | T | F | — | — | — | — |
/// | day_surge_seen | F | F | T | — | — | — | — |
/// | day_climax_seen | F | F | T | — | — | — | — |
/// | tp1_guard_or_waived · true_breakeven_done | — | — | — | T · F | F · T | T · — | T · — |
/// | d1_higher_low_known | — | — | — | T | T | — | — |
/// | band_breakout_floor_known | — | — | — | T | F | — | — |
/// | the pullback-high add and the pyramid guard | — | — | — | — | — | T | T |
#[test]
fn the_profile_rows_follow_the_traced_subjects() {
    let catalogue = catalogue();
    let table = Table::<Pm>::load(PM, &catalogue, &Spelled).expect("pm");
    let subjects: Vec<Subject<Pm>> = (0..7)
        .map(|_| Subject {
            state: PmState::Live,
            event: Some("bar".to_owned()),
        })
        .collect();
    let adds = "-----TT";
    let columns = ColumnInput::new(
        7,
        [
            ("playbook_lot", pattern("TTTTTTT")),
            ("human_manual_lot", pattern("FFFFFFF")),
            ("pyramid_rule_v1", pattern("TTTTTTT")),
            ("pb_risk_defined", pattern("TTTTTTT")),
            ("profile_day", pattern("TTTFFTF")),
            ("profile_swing", pattern("FFFTTFT")),
            ("pm_variant_mom", pattern("TFFFFFF")),
            ("legs_done", pattern("TTFTT--")),
            ("legs_filled", pattern("TTFTT--")),
            ("price_over_entry_plus_1atr", pattern("FFTFF--")),
            ("trail_swing_low_known", pattern("TTFFF--")),
            ("day_trail_started", pattern("FTF----")),
            ("day_structure_over_be", pattern("FTF----")),
            ("day_surge_seen", pattern("FFT----")),
            ("day_climax_seen", pattern("FFT----")),
            ("tp1_guard_or_waived", pattern("---TFTT")),
            ("true_breakeven_done", pattern("---FT--")),
            ("d1_higher_low_known", pattern("---TT--")),
            ("band_breakout_floor_known", pattern("---TF--")),
            ("pyramid_enabled", pattern(adds)),
            ("sleeve_swing", pattern(adds)),
            ("pb_add_pullback_high_break", pattern(adds)),
            ("pullback_high_broken", pattern(adds)),
            ("adds_lt_pb_max", pattern(adds)),
            ("pullback_since_last_add_or_tp1", pattern(adds)),
            ("overheat_known", pattern(adds)),
            ("price_clear_of_upper_limit", pattern(adds)),
            ("room_over_stop", pattern(adds)),
            ("stop_ge_avg", pattern(adds)),
            ("add_keeps_average_under_stop", pattern(adds)),
            ("add_qty_ge_1", pattern(adds)),
            ("projected_stop_lt_mark", pattern(adds)),
            (
                "d1_close",
                Column::Number(vec![None, None, None, None, None, num(100), num(100)]),
            ),
            (
                "overheat_line",
                Column::Number(vec![None, None, None, None, None, num(110), num(110)]),
            ),
            (
                "tick_rvol",
                Column::Number(vec![None, None, None, None, None, num(2), num(2)]),
            ),
            (
                "rvol_min",
                Column::Number(vec![None, None, None, None, None, num(1), num(1)]),
            ),
        ],
    )
    .expect("columns");
    let input = MatrixInput {
        columns,
        causes: BTreeMap::new(),
    };
    let atoms = AtomMatrix::build(&catalogue, &input, &table.predicates()).expect("atoms");
    let out = decide_batch(&table, &subjects, &atoms).expect("decided");
    // 0: a day PB-MOM lot - its own trail from the entry, no break-even wait.
    assert_eq!(independent_rows(&out[0]), ["b3m"]);
    // 1: a day lot past TP1 - the trail lane's swing low, and the fast break-even (its confirmed
    // low over the average plus the round trip).
    assert_eq!(independent_rows(&out[1]), ["b3d", "b8be"]);
    // 2: a day lot that surged - the break-even first (its third is the exit table's) - and
    // whose intraday climax latched: the climax bar's low (L2).
    assert_eq!(independent_rows(&out[2]), ["b8s", "b10d"]);
    // 3: a swing lot past TP1 - the D1 higher-low trail, and a strong band broken out of.
    assert_eq!(independent_rows(&out[3]), ["b3s", "b9_band"]);
    // 4: a swing lot before TP1 with a true break-even - no trail (L1: TP1 only; support and
    // structure meanwhile).
    assert!(independent_rows(&out[4]).is_empty());
    // 5: a day lot whose pullback-high add fires - no add, the profile named.
    assert!(independent_rows(&out[5]).is_empty());
    assert_eq!(
        out[5].refusals,
        [("b5_pull".to_owned(), "pyramid_day_profile".to_owned())]
    );
    // 6: the same add on a swing lot - asked.
    assert_eq!(independent_rows(&out[6]), ["b5_pull"]);
    assert!(out[6].refusals.is_empty());
}

/// FIX-1025 H4 (정민님 2026-10-25, APA 10-23): a raise that can land inside the planned legs'
/// band waits until the legs are filled or the price stands one D1 ATR over the average — a leg
/// written off before it rested is done but not filled (6: 028670 2026-10-26, its discarded leg 2
/// let `b1s_struct` lift the stop inside the band).
///
/// | atom | 0 day | 1 day | 2 swing | 3 swing | 4 support | 5 support | 6 support |
/// |---|---|---|---|---|---|---|---|
/// | profile_day / profile_swing | T / F | T / F | F / T | F / T | F / T | F / T | F / T |
/// | legs_done | F | F | F | F | F | T | T |
/// | legs_filled | F | F | F | F | F | T | F |
/// | price_over_entry_plus_1atr | F | T | F | T | F | F | F |
/// | trail_swing_low_known · day_structure_over_be | T · T | T · T | — | — | — | — | — |
/// | day_surge_seen · day_climax_seen | T · T | T · T | — | — | — | — | — |
/// | band_breakout_floor_known | — | — | T | T | — | — | — |
/// | the support-confirmed true break-even | — | — | — | — | T | T | T |
#[test]
fn a_raise_into_the_unfilled_legs_waits_for_the_legs_or_one_atr() {
    let catalogue = catalogue();
    let table = Table::<Pm>::load(PM, &catalogue, &Spelled).expect("pm");
    let subjects: Vec<Subject<Pm>> = (0..7)
        .map(|_| Subject {
            state: PmState::Live,
            event: Some("bar".to_owned()),
        })
        .collect();
    let support = "----TTT";
    let columns = ColumnInput::new(
        7,
        [
            ("playbook_lot", pattern("TTTTTTT")),
            ("human_manual_lot", pattern("FFFFFFF")),
            ("pb_risk_defined", pattern("TTTTTTT")),
            ("profile_day", pattern("TTFFFFF")),
            ("profile_swing", pattern("FFTTTTT")),
            ("pm_variant_mom", pattern("FFFFFFF")),
            ("legs_done", pattern("FFFFFTT")),
            ("legs_filled", pattern("FFFFFTF")),
            ("price_over_entry_plus_1atr", pattern("FTFTFFF")),
            ("trail_swing_low_known", pattern("TT-----")),
            ("day_structure_over_be", pattern("TT-----")),
            ("day_trail_started", pattern("FF-----")),
            ("day_surge_seen", pattern("TT-----")),
            ("day_climax_seen", pattern("TT-----")),
            ("band_breakout_floor_known", pattern("--TT---")),
            ("tp1_guard_or_waived", pattern("--FF---")),
            ("protected_zone_frozen", pattern(support)),
            ("m5_reclaim_protected", pattern(support)),
            ("zone_raise_gt_stop", pattern(support)),
            ("zone_raise_ge_true_be", pattern(support)),
            (
                "trigger_close",
                Column::Number(vec![None, None, None, None, num(105), num(105), num(105)]),
            ),
            (
                "protected_zone_hi",
                Column::Number(vec![None, None, None, None, num(102), num(102), num(102)]),
            ),
        ],
    )
    .expect("columns");
    let input = MatrixInput {
        columns,
        causes: BTreeMap::new(),
    };
    let atoms = AtomMatrix::build(&catalogue, &input, &table.predicates()).expect("atoms");
    let out = decide_batch(&table, &subjects, &atoms).expect("decided");
    // 0: a day lot, legs unfilled, the price under one ATR over the average: the break-evens and
    // the climax low wait.
    assert!(independent_rows(&out[0]).is_empty(), "{:?}", out[0]);
    // 1: the same lot one ATR up: they raise.
    assert_eq!(independent_rows(&out[1]), ["b8be", "b8s", "b10d"]);
    // 2/3: a swing lot's band floor - waits, then raises.
    assert!(independent_rows(&out[2]).is_empty(), "{:?}", out[2]);
    assert_eq!(independent_rows(&out[3]), ["b9_band"]);
    // 4/5: the support-confirmed break-even - waits with legs unfilled, raises once they are
    // filled.
    assert!(independent_rows(&out[4]).is_empty(), "{:?}", out[4]);
    assert_eq!(independent_rows(&out[5]), ["b1s_true"]);
    // 6: a leg discarded before it rested - done, not filled: the raise still waits.
    assert!(independent_rows(&out[6]).is_empty(), "{:?}", out[6]);
}

/// FIX-1025 H6 (정민님 O16): a lot on the V2 tranche pin adds on a confirmed D1 pullback low while
/// the trend holds (`b5_pb`, the stop raised with it), each refusal named; a lot off the pin never
/// reads the row, and the older pyramid rows never read a pinned lot.
///
/// | atom | 0 V2 | 1 V2 | 2 V2 | 3 V2 | 4 V1 | 5 V2 day |
/// |---|---|---|---|---|---|---|
/// | pyramid_rule_v1 / pyramid_rule_v2 | F / T | F / T | F / T | F / T | T / F | F / T |
/// | pullback_low_confirmed | T | T | T | F | T | T |
/// | profile_swing | T | T | T | T | T | F |
/// | ema20_d1 / ema50_d1 / d1_close | 110 / 100 / 115 | 100 / 105 / 110 | 110 / 100 / 115 | 110 / 100 / 115 | 110 / 100 / 115 | 110 / 100 / 115 |
/// | pullback_stop_keeps_average | T | T | F | T | T | T |
/// | the older rows' guard (b5_pull) | T | T | T | T | T | T |
#[test]
fn a_pinned_lot_adds_on_a_confirmed_pullback_low_in_a_held_trend() {
    let catalogue = catalogue();
    let table = Table::<Pm>::load(PM, &catalogue, &Spelled).expect("pm");
    let row = table
        .rows()
        .iter()
        .find(|row| row.id == "b5_pb")
        .expect("b5_pb");
    // The stop goes with the add: raised to the pullback-low level first, then the add asked.
    assert_eq!(row.actions[0].verb, Verb::RaiseStop);
    assert_eq!(row.actions[0].args, ["pyramid_pullback_stop"]);
    assert_eq!(row.actions[1].verb, Verb::AskAdd);
    assert_eq!(row.actions[1].args, ["PM_ADD_PULLBACK_LOW"]);
    let subjects: Vec<Subject<Pm>> = (0..6)
        .map(|_| Subject {
            state: PmState::Live,
            event: Some("bar".to_owned()),
        })
        .collect();
    let all = "TTTTTT";
    let numbers = |values: [i64; 6]| Column::Number(values.into_iter().map(num).collect());
    let columns = ColumnInput::new(
        6,
        [
            ("playbook_lot", pattern(all)),
            ("human_manual_lot", pattern("FFFFFF")),
            ("pyramid_enabled", pattern(all)),
            ("sleeve_swing", pattern(all)),
            ("pyramid_rule_v1", pattern("FFFFTF")),
            ("pyramid_rule_v2", pattern("TTTTFT")),
            ("pullback_low_confirmed", pattern("TTTFTT")),
            ("profile_swing", pattern("TTTTTF")),
            ("profile_day", pattern("FFFFFT")),
            ("adds_lt_pb_max", pattern(all)),
            ("ema20_d1", numbers([110, 100, 110, 110, 110, 110])),
            ("ema50_d1", numbers([100, 105, 100, 100, 100, 100])),
            ("d1_close", numbers([115, 110, 115, 115, 115, 115])),
            ("price_clear_of_upper_limit", pattern(all)),
            ("pullback_stop_keeps_average", pattern("TTFTTT")),
            ("pullback_add_sized", pattern(all)),
            // The older rows' trigger and guard, all held: only the pin decides which reads them.
            ("pb_add_pullback_high_break", pattern(all)),
            ("pullback_high_broken", pattern(all)),
            ("tp1_guard_or_waived", pattern(all)),
            ("pullback_since_last_add_or_tp1", pattern(all)),
            ("overheat_known", pattern(all)),
            ("room_over_stop", pattern(all)),
            ("stop_ge_avg", pattern(all)),
            ("add_keeps_average_under_stop", pattern(all)),
            ("add_qty_ge_1", pattern(all)),
            ("projected_stop_lt_mark", pattern(all)),
            ("overheat_line", numbers([200; 6])),
            ("tick_rvol", numbers([2; 6])),
            ("rvol_min", numbers([1; 6])),
        ],
    )
    .expect("columns");
    let input = MatrixInput {
        columns,
        causes: BTreeMap::new(),
    };
    let atoms = AtomMatrix::build(&catalogue, &input, &table.predicates()).expect("atoms");
    let out = decide_batch(&table, &subjects, &atoms).expect("decided");
    // 0: the pullback-low add, alone - the pullback-high add is not a pinned lot's.
    assert_eq!(independent_rows(&out[0]), ["b5_pb"], "{:?}", out[0]);
    assert!(out[0].refusals.is_empty(), "{:?}", out[0].refusals);
    // 1: EMA20 under EMA50 - the trend is not held: refused, named.
    assert!(independent_rows(&out[1]).is_empty(), "{:?}", out[1]);
    assert_eq!(
        out[1].refusals,
        [("b5_pb".to_owned(), "pyramid_trend_broken".to_owned())]
    );
    // 2: at the raised stop the add would lift the average over it: refused, named.
    assert!(independent_rows(&out[2]).is_empty(), "{:?}", out[2]);
    assert_eq!(
        out[2].refusals,
        [(
            "b5_pb".to_owned(),
            "pyramid_lifts_average_over_stop".to_owned()
        )]
    );
    // 3: no confirmed low - nothing asked, nothing refused.
    assert!(independent_rows(&out[3]).is_empty(), "{:?}", out[3]);
    assert!(out[3].refusals.is_empty(), "{:?}", out[3].refusals);
    // 4: a lot off the pin - its own pullback-high add, never the pullback-low one.
    assert_eq!(independent_rows(&out[4]), ["b5_pull"], "{:?}", out[4]);
    assert!(out[4].refusals.is_empty(), "{:?}", out[4].refusals);
    // 5: a pinned day lot - no add, the profile named.
    assert!(independent_rows(&out[5]).is_empty(), "{:?}", out[5]);
    assert_eq!(
        out[5].refusals,
        [("b5_pb".to_owned(), "pyramid_day_profile".to_owned())]
    );
}
