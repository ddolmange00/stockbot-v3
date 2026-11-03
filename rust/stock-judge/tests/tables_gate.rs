//! The gate machine (`strategies/judge/gate.toml`, map I: one chain, the class decides which
//! rows apply) on hand-traced requests: a protective sell held for a working sell (cancel
//! first) or outside matching; a discretionary sell without a usable quote; a reduce with no
//! quote passing; a pyramid with no book; a leg in the VI resume; unread truth leaving the
//! request undecided; the ledger's silent wait with its escalation; a raise outside the manage
//! window; entries held for truth (a starter never), refused once the hold ran out, passing from
//! a held state, passing whatever their quote, VI and market event say (FIX-1021 §2-4: no entry
//! row reads them), in the regular session or its pre-open order window.

mod common;

use std::collections::BTreeMap;

use common::{Spelled, catalogue, chain_row, independent_rows, num, pattern};
use stock_judge::machines::{Gate, GateState};
use stock_judge::{
    AtomMatrix, ComposeOrder, Machine, MatrixInput, Outcome, Subject, Table, decide_batch,
};
use stock_strategy::eval::{Column, ColumnInput};

const GATE: &str = include_str!("../../../strategies/judge/gate.toml");

fn codes(values: &[Option<&str>]) -> Column {
    Column::Code(
        values
            .iter()
            .map(|value| value.map(str::to_owned))
            .collect(),
    )
}

fn decision_actions(decisions: &stock_judge::Decisions<Gate>) -> Vec<String> {
    match &decisions.chain {
        Outcome::Decided(decision) => decision
            .actions
            .iter()
            .map(|action| format!("{:?}({})", action.verb, action.args.join(", ")))
            .collect(),
        Outcome::Unjudged { .. } => Vec::new(),
    }
}

fn next(decisions: &stock_judge::Decisions<Gate>) -> Option<GateState> {
    match &decisions.chain {
        Outcome::Decided(decision) => Some(decision.next),
        Outcome::Unjudged { .. } => None,
    }
}

#[test]
fn the_gate_table_loads_ranks_nothing_and_has_no_unreachable_row() {
    let catalogue = catalogue();
    let order = ComposeOrder::load(common::COMPOSE).expect("compose");
    let gate = Table::<Gate>::load(GATE, &catalogue, &Spelled).expect("gate");
    order
        .check_rows(
            Gate::ID,
            gate.rows()
                .iter()
                .map(|r| (r.id.as_str(), r.actions.as_slice())),
        )
        .expect("gate holds, it sells, raises and adds nothing");
    assert!(stock_judge::property::findings(&gate, &catalogue).is_empty());
}

/// | # | class | state | event | facts | row |
/// |---|---|---|---|---|---|
/// | 0 | P | Requested | request | a sell working | g17p: cancel first, EXIT_WORKING |
/// | 1 | P | Requested | request | outside matching | g5o: SESSION_CLOSED |
/// | 2 | D | Requested | request | quote ABSENT | g15d: QUOTE_UNUSABLE |
/// | 3 | R | Requested | request | quote ABSENT | passes (an absent quote holds no limit) |
/// | 4 | A pyramid | Requested | request | no book, unquoted adds off | g15p: QUOTE_UNUSABLE |
/// | 5 | A leg | Requested | request | VI RESUMING | g16a: VI_ACTIVE |
/// | 6 | D | Requested | request | truth unread | undecided at g11 (held, the cause kept) |
/// | 7 | P | Requested | request | ledger 0 | g20p: waits; g20x escalates LEDGER_BEHIND |
/// | 8 | S | Requested | request | outside the manage window | g5s: SESSION_CLOSED |
/// | 9 | E | Requested | request | truth LAPSED, hold open | g11h → HeldTruth |
/// | 10 | E | HeldTruth | request | truth LAPSED, hold ran out | g11e1: TRUTH_LAPSED → Requested |
/// | 11 | E | Requested | request | quote AHEAD | passes (no entry row reads the quote) |
/// | 12 | E starter | Requested | request | truth LAPSED | g11e1 (a starter is never held) |
/// | 13 | E | HeldTruth | request | all clear | pass → Requested |
/// | 14 | E | Requested | request | VI ACTIVE | passes (no entry row reads VI) |
/// | 15 | E | Requested | request | market event 20 min old | passes (nor the market event) |
/// | 16 | E | Requested | request | quote ABSENT, not a replay | passes |
#[test]
fn every_class_stops_at_its_gate_as_traced() {
    let catalogue = catalogue();
    let gate = Table::<Gate>::load(GATE, &catalogue, &Spelled).expect("gate");
    let states = [
        GateState::Requested,
        GateState::Requested,
        GateState::Requested,
        GateState::Requested,
        GateState::Requested,
        GateState::Requested,
        GateState::Requested,
        GateState::Requested,
        GateState::Requested,
        GateState::Requested,
        GateState::HeldTruth,
        GateState::Requested,
        GateState::Requested,
        GateState::HeldTruth,
        GateState::Requested,
        GateState::Requested,
        GateState::Requested,
    ];
    let subjects = states
        .iter()
        .map(|state| Subject {
            state: *state,
            event: Some("request".to_owned()),
        })
        .collect::<Vec<_>>();
    let matched = Some("MATCHED");
    let lapsed = Some("LAPSED");
    let usable = Some("USABLE");
    let absent = Some("ABSENT");
    let clear = Some("CLEAR");
    let columns = vec![
        ("class_protective", pattern("TTFFFFFTF FFFFFFFF")),
        ("class_discretionary", pattern("FFTFFFTFF FFFFFFFF")),
        ("class_reduce", pattern("FFFTFFFFF FFFFFFFF")),
        ("class_raise", pattern("FFFFFFFFT FFFFFFFF")),
        ("class_add", pattern("FFFFTTFFF FFFFFFFF")),
        ("class_pyramid", pattern("FFFFTFFFF FFFFFFFF")),
        ("class_entry", pattern("FFFFFFFFF TTTTTTTT")),
        ("class_starter", pattern("FFFFFFFFF FFFTFFFF")),
        ("in_starter_band", pattern("FFFFFFFFF FFFTFFFF")),
        ("manage_window", pattern("TTTTTTTTF TTTTTTTT")),
        ("matching_window", pattern("TFTTTTTTT TTTTTTTT")),
        ("add_window_open", pattern("TTTTTTTTT TTTTTTTT")),
        ("lot_open_or_reducing", pattern("TTTTTTTTT TTTTTTTT")),
        ("session_regular", pattern("TTTTTTTTT TTTTTTTT")),
        ("session_known", pattern("TTTTTTTTT TTTTTTTT")),
        ("decision_data_actionable", pattern("TTTTTTTTT TTTTTTTT")),
        ("entry_hold_window_open", pattern("FFFFFFFFF TFFTTFFF")),
        ("risk_sizing", pattern("TTTTTTTTT TTTTTTTT")),
        ("scenario_has_stop", pattern("TTTTTTTTT TTTTTTTT")),
        (
            "market_event_age_ns",
            Column::Number(
                (0..17)
                    .map(|i| num(if i == 15 { 1_200 } else { 1 }))
                    .collect(),
            ),
        ),
        ("market_stale_ns", Column::Number(vec![num(900); 17])),
        ("replay_mode", pattern("FFFFFFFFF FFFFFFFF")),
        ("sell_working", pattern("TFFFFFFFF FFFFFFFF")),
        ("ledger_lt_qty", pattern("FFFFFFFTF FFFFFFFF")),
        ("ledger_le_zero", pattern("FFFFFFFTF FFFFFFFF")),
        // A11 read clear for every subject (2e28e2e4c: disclosure_blocked / _unknown are defined
        // over this code; unread, they hold new risk - g13a / g13ea).
        ("disclosure_gate", codes(&[clear; 17])),
        (
            "truth_state",
            codes(&[
                matched, matched, matched, matched, matched, matched, None, matched, matched,
                lapsed, lapsed, matched, lapsed, matched, matched, matched, matched,
            ]),
        ),
        (
            "quote_state",
            codes(&[
                usable,
                usable,
                absent,
                absent,
                absent,
                usable,
                usable,
                usable,
                usable,
                usable,
                usable,
                Some("AHEAD"),
                usable,
                usable,
                usable,
                usable,
                absent,
            ]),
        ),
        (
            "vi_state",
            codes(&[
                clear,
                clear,
                clear,
                clear,
                clear,
                Some("RESUMING"),
                clear,
                clear,
                clear,
                clear,
                clear,
                clear,
                clear,
                clear,
                Some("ACTIVE"),
                clear,
                clear,
            ]),
        ),
    ];
    let input = MatrixInput {
        columns: ColumnInput::new(17, columns).expect("columns"),
        causes: BTreeMap::new(),
    };
    let atoms = AtomMatrix::build(&catalogue, &input, &gate.predicates()).expect("atoms");
    let out = decide_batch(&gate, &subjects, &atoms).expect("decided");

    let rows: Vec<String> = out.iter().map(chain_row).collect();
    assert_eq!(
        rows,
        [
            "g17p",
            "g5o",
            "g15d",
            "default",
            "g15p",
            "g16a",
            "UNJUDGED:g11",
            "g20p",
            "g5s",
            "g11h",
            "g11e1",
            "default",
            "g11e1",
            "pass",
            "default",
            "default",
            "default"
        ]
    );
    assert_eq!(
        decision_actions(&out[0]),
        ["Cancel(PROTECT_CANCEL_FIRST)", "Hold(EXIT_WORKING)"]
    );
    assert_eq!(decision_actions(&out[2]), ["Hold(QUOTE_UNUSABLE)"]);
    assert_eq!(independent_rows(&out[7]), ["g20x"]);
    assert!(decision_actions(&out[7]).is_empty());
    assert_eq!(next(&out[9]), Some(GateState::HeldTruth));
    assert!(decision_actions(&out[9]).is_empty());
    assert_eq!(next(&out[10]), Some(GateState::Requested));
    assert_eq!(decision_actions(&out[10]), ["Record(TRUTH_LAPSED)"]);
    assert_eq!(next(&out[13]), Some(GateState::Requested));
}

/// FIX-1021 A3: an entry goes in the regular session and in its pre-open order window (KR from
/// 08:30, the US pre-market — the resting limit for the coming session); outside both, and with
/// the session closing, it is refused.
///
/// | # | regular | pre-open orders | a minute on regular | row |
/// |---|---|---|---|---|
/// | 0 | F | T | F | passes |
/// | 1 | F | F | F | g5e2: SESSION_NOT_REGULAR |
/// | 2 | T | F | T | passes |
/// | 3 | T | F | F | g5e1: SESSION_CLOSING |
#[test]
fn an_entry_goes_in_the_regular_session_and_its_pre_open_window() {
    let catalogue = catalogue();
    let gate = Table::<Gate>::load(GATE, &catalogue, &Spelled).expect("gate");
    let subjects = (0..4)
        .map(|_| Subject {
            state: GateState::Requested,
            event: Some("request".to_owned()),
        })
        .collect::<Vec<_>>();
    let all = |code: &str| codes(&[Some(code); 4]);
    let columns = vec![
        ("class_entry", pattern("TTTT")),
        ("session_known", pattern("TTTT")),
        ("session_regular", pattern("FFTT")),
        ("pre_open_orders", pattern("TFFF")),
        ("add_window_open", pattern("FFTF")),
        ("risk_sizing", pattern("TTTT")),
        ("scenario_has_stop", pattern("TTTT")),
        ("truth_state", all("MATCHED")),
        ("disclosure_gate", all("CLEAR")),
    ];
    let input = MatrixInput {
        columns: ColumnInput::new(4, columns).expect("columns"),
        causes: BTreeMap::new(),
    };
    let atoms = AtomMatrix::build(&catalogue, &input, &gate.predicates()).expect("atoms");
    let out = decide_batch(&gate, &subjects, &atoms).expect("decided");
    let rows: Vec<String> = out.iter().map(chain_row).collect();
    assert_eq!(rows, ["default", "g5e2", "default", "g5e1"]);
    assert_eq!(decision_actions(&out[1]), ["Record(SESSION_NOT_REGULAR)"]);
}

/// §9-5 (lead 6e 10-14): a live account's frames held while the live execd's outbox takes none
/// (`account_frames_held`) - every request that sends a frame stops at g4l (LIVE_OUTBOX_FULL), a
/// protective sell included, before its session; a raise sends none and goes on to its own rows;
/// with the frames going, the same protective sell passes.
///
/// | # | class | frames held | row |
/// |---|---|---|---|
/// | 0 | P | T | g4l: LIVE_OUTBOX_FULL |
/// | 1 | D | T | g4l |
/// | 2 | R | T | g4l |
/// | 3 | A leg | T | g4l |
/// | 4 | S | T | default |
/// | 5 | P | F | default |
#[test]
fn a_full_live_outbox_holds_every_request_that_sends_a_frame() {
    let catalogue = catalogue();
    let gate = Table::<Gate>::load(GATE, &catalogue, &Spelled).expect("gate");
    let subjects = vec![
        Subject {
            state: GateState::Requested,
            event: Some("request".to_owned()),
        };
        6
    ];
    let matched = Some("MATCHED");
    let usable = Some("USABLE");
    let clear = Some("CLEAR");
    let columns = vec![
        ("class_protective", pattern("TFFFFT")),
        ("class_discretionary", pattern("FTFFFF")),
        ("class_reduce", pattern("FFTFFF")),
        ("class_add", pattern("FFFTFF")),
        ("class_raise", pattern("FFFFTF")),
        ("account_frames_held", pattern("TTTTTF")),
        ("manage_window", pattern("TTTTTT")),
        ("matching_window", pattern("TTTTTT")),
        ("add_window_open", pattern("TTTTTT")),
        ("lot_open_or_reducing", pattern("TTTTTT")),
        ("session_regular", pattern("TTTTTT")),
        ("session_known", pattern("TTTTTT")),
        ("decision_data_actionable", pattern("TTTTTT")),
        ("market_event_age_ns", Column::Number(vec![num(1); 6])),
        ("market_stale_ns", Column::Number(vec![num(900); 6])),
        ("truth_state", codes(&[matched; 6])),
        ("quote_state", codes(&[usable; 6])),
        ("vi_state", codes(&[clear; 6])),
    ];
    let input = MatrixInput {
        columns: ColumnInput::new(6, columns).expect("columns"),
        causes: BTreeMap::new(),
    };
    let atoms = AtomMatrix::build(&catalogue, &input, &gate.predicates()).expect("atoms");
    let out = decide_batch(&gate, &subjects, &atoms).expect("decided");
    let rows: Vec<String> = out.iter().map(chain_row).collect();
    assert_eq!(rows, ["g4l", "g4l", "g4l", "g4l", "default", "default"]);
    for decided in &out[..4] {
        assert_eq!(decision_actions(decided), ["Hold(LIVE_OUTBOX_FULL)"]);
    }
}

/// A trigger refused for its score is released `WATCH_BELOW_THRESHOLD` by its row (H9, M12 - no
/// prefix read); a starter's score refusal is its sizing family's (`CAPITAL_DENY`, written
/// STARTER_REFUSED by the effector).
///
/// | # | request | score | row |
/// |---|---|---|---|
/// | 0 | trigger | coverage low | g19c1 |
/// | 1 | trigger | under the threshold | g19c2 |
/// | 2 | starter | under the threshold (CAPITAL_DENY) | g19e2 |
#[test]
fn a_score_refusal_releases_its_trigger_watch_below_threshold() {
    let catalogue = catalogue();
    let gate = Table::<Gate>::load(GATE, &catalogue, &Spelled).expect("gate");
    let subjects = (0..3)
        .map(|_| Subject {
            state: GateState::Requested,
            event: Some("request".to_owned()),
        })
        .collect::<Vec<_>>();
    let all = |code: &str| codes(&[Some(code), Some(code), Some(code)]);
    let columns = vec![
        ("class_entry", pattern("TTT")),
        ("class_starter", pattern("FFT")),
        ("in_starter_band", pattern("FFT")),
        ("session_regular", pattern("TTT")),
        ("session_known", pattern("TTT")),
        ("add_window_open", pattern("TTT")),
        ("market_event_age_ns", Column::Number(vec![num(1); 3])),
        ("market_stale_ns", Column::Number(vec![num(900); 3])),
        ("risk_sizing", pattern("TTT")),
        ("scenario_has_stop", pattern("TTT")),
        ("truth_state", all("MATCHED")),
        ("quote_state", all("USABLE")),
        ("vi_state", all("CLEAR")),
        ("disclosure_gate", all("CLEAR")),
        ("entry_score_coverage_low", pattern("TFF")),
        ("entry_score_below_threshold", pattern("FTT")),
        ("entry_size_capital_deny", pattern("TTT")),
    ];
    let input = MatrixInput {
        columns: ColumnInput::new(3, columns).expect("columns"),
        causes: BTreeMap::new(),
    };
    let atoms = AtomMatrix::build(&catalogue, &input, &gate.predicates()).expect("atoms");
    let out = decide_batch(&gate, &subjects, &atoms).expect("decided");
    let rows: Vec<String> = out.iter().map(chain_row).collect();
    assert_eq!(rows, ["g19c1", "g19c2", "g19e2"]);
    assert_eq!(
        decision_actions(&out[0]),
        [
            "Record(SCORE_COVERAGE_LOW)",
            "ReleaseTrigger(WATCH_BELOW_THRESHOLD)"
        ]
    );
    assert_eq!(decision_actions(&out[2]), ["Record(CAPITAL_DENY)"]);
}

/// FIX-1025 C2 (정민님 2026-10-25 "매매 등급도 A,B등급만"): a trigger whose card is over the threshold
/// but graded outside the entry grades is refused at g19c4 (`GATE_GRADE_NOT_ADMITTED`), one of a
/// graded package with no score table at g19c5 (`GATE_GRADE_UNGRADED`) — both released
/// `WATCH_GRADE_NOT_ADMITTED`; a starter is not judged by either row (its sizing reads its card:
/// `CAPITAL_DENY`, written STARTER_REFUSED by the effector).
///
/// | # | request | grade | row |
/// |---|---|---|---|
/// | 0 | trigger | C under A·B | g19c4 |
/// | 1 | trigger | no score table | g19c5 |
/// | 2 | starter | C (its sizing refuses: CAPITAL_DENY) | g19e2 |
#[test]
fn a_grade_outside_the_entry_grades_or_none_releases_its_trigger_watch_grade_not_admitted() {
    let catalogue = catalogue();
    let gate = Table::<Gate>::load(GATE, &catalogue, &Spelled).expect("gate");
    let subjects = (0..3)
        .map(|_| Subject {
            state: GateState::Requested,
            event: Some("request".to_owned()),
        })
        .collect::<Vec<_>>();
    let all = |code: &str| codes(&[Some(code), Some(code), Some(code)]);
    let columns = vec![
        ("class_entry", pattern("TTT")),
        ("class_starter", pattern("FFT")),
        ("in_starter_band", pattern("FFT")),
        ("session_regular", pattern("TTT")),
        ("session_known", pattern("TTT")),
        ("add_window_open", pattern("TTT")),
        ("market_event_age_ns", Column::Number(vec![num(1); 3])),
        ("market_stale_ns", Column::Number(vec![num(900); 3])),
        ("risk_sizing", pattern("TTT")),
        ("scenario_has_stop", pattern("TTT")),
        ("truth_state", all("MATCHED")),
        ("quote_state", all("USABLE")),
        ("vi_state", all("CLEAR")),
        ("disclosure_gate", all("CLEAR")),
        ("entry_score_coverage_low", pattern("FFF")),
        ("entry_score_below_threshold", pattern("FFF")),
        ("entry_grade_not_admitted", pattern("TFT")),
        ("entry_grade_ungraded", pattern("FTF")),
        ("entry_size_capital_deny", pattern("TTT")),
    ];
    let input = MatrixInput {
        columns: ColumnInput::new(3, columns).expect("columns"),
        causes: BTreeMap::new(),
    };
    let atoms = AtomMatrix::build(&catalogue, &input, &gate.predicates()).expect("atoms");
    let out = decide_batch(&gate, &subjects, &atoms).expect("decided");
    let rows: Vec<String> = out.iter().map(chain_row).collect();
    assert_eq!(rows, ["g19c4", "g19c5", "g19e2"]);
    assert_eq!(
        decision_actions(&out[0]),
        [
            "Record(GATE_GRADE_NOT_ADMITTED)",
            "ReleaseTrigger(WATCH_GRADE_NOT_ADMITTED)"
        ]
    );
    assert_eq!(
        decision_actions(&out[1]),
        [
            "Record(GATE_GRADE_UNGRADED)",
            "ReleaseTrigger(WATCH_GRADE_NOT_ADMITTED)"
        ]
    );
    assert_eq!(next(&out[0]), Some(GateState::Requested));
    assert_eq!(decision_actions(&out[2]), ["Record(CAPITAL_DENY)"]);
}

/// 정민님 2026-10-28 ("S,A급 종목 골라서 들어가게 하자 … B등급은 굳이"): a trigger whose card enters on a
/// stock graded outside the admitted stock grades (B, C, ungraded) is refused at g19c6
/// (`GATE_STOCK_GRADE_NOT_ADMITTED`), released `WATCH_GRADE_NOT_ADMITTED`; an S or A stock passes
/// the row (the sizing decides: here `CAPITAL_DENY`, the last row's); a starter is not judged by it.
///
/// | # | request | stock grade | row |
/// |---|---|---|---|
/// | 0 | trigger | B (not admitted) | g19c6 |
/// | 1 | trigger | A (admitted) | g19e2 |
/// | 2 | starter | B (its sizing) | g19e2 |
#[test]
fn a_stock_grade_outside_the_admitted_grades_is_refused_at_g19c6() {
    let catalogue = catalogue();
    let gate = Table::<Gate>::load(GATE, &catalogue, &Spelled).expect("gate");
    let subjects = (0..3)
        .map(|_| Subject {
            state: GateState::Requested,
            event: Some("request".to_owned()),
        })
        .collect::<Vec<_>>();
    let all = |code: &str| codes(&[Some(code), Some(code), Some(code)]);
    let columns = vec![
        ("class_entry", pattern("TTT")),
        ("class_starter", pattern("FFT")),
        ("in_starter_band", pattern("FFT")),
        ("session_regular", pattern("TTT")),
        ("session_known", pattern("TTT")),
        ("add_window_open", pattern("TTT")),
        ("market_event_age_ns", Column::Number(vec![num(1); 3])),
        ("market_stale_ns", Column::Number(vec![num(900); 3])),
        ("risk_sizing", pattern("TTT")),
        ("scenario_has_stop", pattern("TTT")),
        ("truth_state", all("MATCHED")),
        ("quote_state", all("USABLE")),
        ("vi_state", all("CLEAR")),
        ("disclosure_gate", all("CLEAR")),
        ("entry_score_coverage_low", pattern("FFF")),
        ("entry_score_below_threshold", pattern("FFF")),
        ("entry_grade_not_admitted", pattern("FFF")),
        ("entry_grade_ungraded", pattern("FFF")),
        ("entry_stock_grade_not_admitted", pattern("TFT")),
        ("entry_size_capital_deny", pattern("TTT")),
    ];
    let input = MatrixInput {
        columns: ColumnInput::new(3, columns).expect("columns"),
        causes: BTreeMap::new(),
    };
    let atoms = AtomMatrix::build(&catalogue, &input, &gate.predicates()).expect("atoms");
    let out = decide_batch(&gate, &subjects, &atoms).expect("decided");
    let rows: Vec<String> = out.iter().map(chain_row).collect();
    assert_eq!(rows, ["g19c6", "g19e2", "g19e2"]);
    assert_eq!(
        decision_actions(&out[0]),
        [
            "Record(GATE_STOCK_GRADE_NOT_ADMITTED)",
            "ReleaseTrigger(WATCH_GRADE_NOT_ADMITTED)"
        ]
    );
    assert_eq!(next(&out[0]), Some(GateState::Requested));
}

/// DESK-1101 I-4 (정민님 2026-11-01 "종목 최종후보 오르면 그날 매매"): a trigger whose card cleared the
/// stock grade but that the AI selection made `WATCH` or `REJECT` is refused at g19c7
/// (`GATE_AI_NOT_FINAL`), released `WATCH_GRADE_NOT_ADMITTED`; a final candidate — or one the AI
/// gave no verdict, which the host states false — passes the row (the sizing decides: here
/// `CAPITAL_DENY`); a starter is not judged by it (its sizing reads its card).
///
/// | # | request | AI selection | row |
/// |---|---|---|---|
/// | 0 | trigger | WATCH / REJECT | g19c7 |
/// | 1 | trigger | FINAL or no verdict | g19e2 |
/// | 2 | starter | not final (its sizing) | g19e2 |
#[test]
fn a_card_the_ai_selection_did_not_make_final_is_refused_at_g19c7() {
    let catalogue = catalogue();
    let gate = Table::<Gate>::load(GATE, &catalogue, &Spelled).expect("gate");
    let subjects = (0..3)
        .map(|_| Subject {
            state: GateState::Requested,
            event: Some("request".to_owned()),
        })
        .collect::<Vec<_>>();
    let all = |code: &str| codes(&[Some(code), Some(code), Some(code)]);
    let columns = vec![
        ("class_entry", pattern("TTT")),
        ("class_starter", pattern("FFT")),
        ("in_starter_band", pattern("FFT")),
        ("session_regular", pattern("TTT")),
        ("session_known", pattern("TTT")),
        ("add_window_open", pattern("TTT")),
        ("market_event_age_ns", Column::Number(vec![num(1); 3])),
        ("market_stale_ns", Column::Number(vec![num(900); 3])),
        ("risk_sizing", pattern("TTT")),
        ("scenario_has_stop", pattern("TTT")),
        ("truth_state", all("MATCHED")),
        ("quote_state", all("USABLE")),
        ("vi_state", all("CLEAR")),
        ("disclosure_gate", all("CLEAR")),
        ("entry_score_coverage_low", pattern("FFF")),
        ("entry_score_below_threshold", pattern("FFF")),
        ("entry_grade_not_admitted", pattern("FFF")),
        ("entry_grade_ungraded", pattern("FFF")),
        ("entry_stock_grade_not_admitted", pattern("FFF")),
        ("entry_ai_not_final", pattern("TFT")),
        ("entry_size_capital_deny", pattern("TTT")),
    ];
    let input = MatrixInput {
        columns: ColumnInput::new(3, columns).expect("columns"),
        causes: BTreeMap::new(),
    };
    let atoms = AtomMatrix::build(&catalogue, &input, &gate.predicates()).expect("atoms");
    let out = decide_batch(&gate, &subjects, &atoms).expect("decided");
    let rows: Vec<String> = out.iter().map(chain_row).collect();
    assert_eq!(rows, ["g19c7", "g19e2", "g19e2"]);
    assert_eq!(
        decision_actions(&out[0]),
        [
            "Record(GATE_AI_NOT_FINAL)",
            "ReleaseTrigger(WATCH_GRADE_NOT_ADMITTED)"
        ]
    );
    assert_eq!(next(&out[0]), Some(GateState::Requested));
}

/// OVERHAUL-1103 O-18 (정민님 2026-11-03 "3년 고점 대비 −54 % 초과 하락 또는 영업이익 적자면 D3 신규 진입
/// 없음"): a trigger whose card cleared the AI selection but whose new D3 entry the D3 filter hits
/// is refused at g19c10 (`GATE_D3_FILTER_HIT`), released `WATCH_D3_FILTER_HIT`; a clear or undecided
/// filter — which the host states false — passes the row (the sizing decides: here
/// `CAPITAL_DENY`); a starter is not judged by it.
///
/// | # | request | D3 filter | row |
/// |---|---|---|---|
/// | 0 | trigger | hit | g19c10 |
/// | 1 | trigger | clear, undecided or not read | g19e2 |
/// | 2 | starter | hit (its sizing) | g19e2 |
#[test]
fn a_new_d3_entry_the_d3_filter_hits_is_refused_at_g19c10() {
    let catalogue = catalogue();
    let gate = Table::<Gate>::load(GATE, &catalogue, &Spelled).expect("gate");
    let subjects = (0..3)
        .map(|_| Subject {
            state: GateState::Requested,
            event: Some("request".to_owned()),
        })
        .collect::<Vec<_>>();
    let all = |code: &str| codes(&[Some(code), Some(code), Some(code)]);
    let columns = vec![
        ("class_entry", pattern("TTT")),
        ("class_starter", pattern("FFT")),
        ("in_starter_band", pattern("FFT")),
        ("session_regular", pattern("TTT")),
        ("session_known", pattern("TTT")),
        ("add_window_open", pattern("TTT")),
        ("market_event_age_ns", Column::Number(vec![num(1); 3])),
        ("market_stale_ns", Column::Number(vec![num(900); 3])),
        ("risk_sizing", pattern("TTT")),
        ("scenario_has_stop", pattern("TTT")),
        ("truth_state", all("MATCHED")),
        ("quote_state", all("USABLE")),
        ("vi_state", all("CLEAR")),
        ("disclosure_gate", all("CLEAR")),
        ("entry_score_coverage_low", pattern("FFF")),
        ("entry_score_below_threshold", pattern("FFF")),
        ("entry_grade_not_admitted", pattern("FFF")),
        ("entry_grade_ungraded", pattern("FFF")),
        ("entry_stock_grade_not_admitted", pattern("FFF")),
        ("entry_ai_not_final", pattern("FFF")),
        ("entry_d3_filter_hit", pattern("TFT")),
        ("entry_size_capital_deny", pattern("TTT")),
    ];
    let input = MatrixInput {
        columns: ColumnInput::new(3, columns).expect("columns"),
        causes: BTreeMap::new(),
    };
    let atoms = AtomMatrix::build(&catalogue, &input, &gate.predicates()).expect("atoms");
    let out = decide_batch(&gate, &subjects, &atoms).expect("decided");
    let rows: Vec<String> = out.iter().map(chain_row).collect();
    assert_eq!(rows, ["g19c10", "g19e2", "g19e2"]);
    assert_eq!(
        decision_actions(&out[0]),
        [
            "Record(GATE_D3_FILTER_HIT)",
            "ReleaseTrigger(WATCH_D3_FILTER_HIT)"
        ]
    );
    assert_eq!(next(&out[0]), Some(GateState::Requested));
}

/// FLOW-1018 §1-1 (T1.1, lead 10-18 — "잡주 거르개를 못 넘으면 등급 무관 진입 없음"): a trigger
/// and a starter of an instrument the junk filter holds for now are refused at g12j
/// (`JUNK_ENTRY_BLOCKED`, the junk owner's code), whatever the score; an entry the filter does
/// not hold for (a pass, or a filter not judged — the host states false) goes on to its other
/// gates.
#[test]
fn an_entry_of_a_stock_turned_junk_is_refused() {
    let catalogue = catalogue();
    let gate = Table::<Gate>::load(GATE, &catalogue, &Spelled).expect("gate");
    let subjects = (0..3)
        .map(|_| Subject {
            state: GateState::Requested,
            event: Some("request".to_owned()),
        })
        .collect::<Vec<_>>();
    let all = |code: &str| codes(&[Some(code), Some(code), Some(code)]);
    let columns = vec![
        ("class_entry", pattern("TTT")),
        ("class_starter", pattern("FTF")),
        ("in_starter_band", pattern("FTF")),
        ("session_regular", pattern("TTT")),
        ("session_known", pattern("TTT")),
        ("add_window_open", pattern("TTT")),
        ("market_event_age_ns", Column::Number(vec![num(1); 3])),
        ("market_stale_ns", Column::Number(vec![num(900); 3])),
        ("risk_sizing", pattern("TTT")),
        ("scenario_has_stop", pattern("TTT")),
        ("truth_state", all("MATCHED")),
        ("quote_state", all("USABLE")),
        ("vi_state", all("CLEAR")),
        ("disclosure_gate", all("CLEAR")),
        ("instrument_held", pattern("FFF")),
        ("instrument_working", pattern("FFF")),
        ("instrument_claimed_earlier", pattern("FFF")),
        ("entry_rebuy_above_exit", pattern("FFF")),
        ("entry_junk_now", pattern("TTF")),
        ("entry_score_coverage_low", pattern("FFF")),
        ("entry_score_below_threshold", pattern("FFF")),
        ("entry_size_capital_deny", pattern("TTT")),
    ];
    let input = MatrixInput {
        columns: ColumnInput::new(3, columns).expect("columns"),
        causes: BTreeMap::new(),
    };
    let atoms = AtomMatrix::build(&catalogue, &input, &gate.predicates()).expect("atoms");
    let out = decide_batch(&gate, &subjects, &atoms).expect("decided");
    for i in [0, 1] {
        assert_eq!(chain_row(&out[i]), "g12j", "subject {i}");
        assert_eq!(decision_actions(&out[i]), ["Record(JUNK_ENTRY_BLOCKED)"]);
        assert_eq!(next(&out[i]), Some(GateState::Requested));
    }
    assert_ne!(
        chain_row(&out[2]),
        "g12j",
        "a stock the filter does not hold for"
    );
    assert!(
        !decision_actions(&out[2]).contains(&"Record(JUNK_ENTRY_BLOCKED)".to_owned()),
        "{:?}",
        decision_actions(&out[2])
    );
}

/// FLOW-1018 §1-1 (G2 strategy audit H3, lead 10-18): a held lot of an instrument a junk rule
/// holds for now adds nothing — every add request (main entry, ladder leg, pyramid) holds at
/// g12ja (`JUNK_ENTRY_BLOCKED`, `hold(NEW_RISK_BLOCKED)`); without the hold it goes on; a raise
/// and a sell never read it.
#[test]
fn a_held_lots_add_of_a_stock_turned_junk_holds() {
    let catalogue = catalogue();
    let gate = Table::<Gate>::load(GATE, &catalogue, &Spelled).expect("gate");
    let subjects = (0..4)
        .map(|_| Subject {
            state: GateState::Requested,
            event: Some("request".to_owned()),
        })
        .collect::<Vec<_>>();
    let all = |code: &str| codes(&[Some(code), Some(code), Some(code), Some(code)]);
    let columns = vec![
        // Held open lots in a session whose every earlier gate passes: an add of a lot not open
        // is held earlier (g2o, EXIT_WORKING), one outside its window (g5a) or on stale truth
        // (g11) too — the order is the table's, the junk hold comes after them.
        ("lot_open_or_reducing", pattern("TTTT")),
        ("session_regular", pattern("TTTT")),
        ("session_known", pattern("TTTT")),
        ("add_window_open", pattern("TTTT")),
        ("manage_window", pattern("TTTT")),
        ("matching_window", pattern("TTTT")),
        ("decision_data_actionable", pattern("TTTT")),
        ("market_event_age_ns", Column::Number(vec![num(1); 4])),
        ("market_stale_ns", Column::Number(vec![num(900); 4])),
        ("truth_state", all("MATCHED")),
        ("quote_state", all("USABLE")),
        ("vi_state", all("CLEAR")),
        ("disclosure_gate", all("CLEAR")),
        ("class_add", pattern("TTFF")),
        ("class_pyramid", pattern("FFFF")),
        ("class_raise", pattern("FFTF")),
        ("class_discretionary", pattern("FFFT")),
        ("class_protective", pattern("FFFF")),
        ("class_reduce", pattern("FFFF")),
        ("class_entry", pattern("FFFF")),
        ("add_junk_now", pattern("TFTT")),
    ];
    let input = MatrixInput {
        columns: ColumnInput::new(4, columns).expect("columns"),
        causes: BTreeMap::new(),
    };
    let atoms = AtomMatrix::build(&catalogue, &input, &gate.predicates()).expect("atoms");
    let out = decide_batch(&gate, &subjects, &atoms).expect("decided");
    assert_eq!(chain_row(&out[0]), "g12ja");
    assert_eq!(decision_actions(&out[0]), ["Hold(NEW_RISK_BLOCKED)"]);
    for (i, decided) in out.iter().enumerate().skip(1) {
        assert_ne!(chain_row(decided), "g12ja", "subject {i}");
    }
}

/// 정민님 2026-11-01 (DESK-1101 P0-4b): a held lot's machine buy on a stock its strategy's grades do
/// not admit holds at g19c6a (`GATE_STOCK_GRADE_NOT_ADMITTED`, `hold(NEW_RISK_BLOCKED)`); an
/// admitted one goes on; a raise, a protective sell and a discretionary one are never held by it,
/// whatever the atom says.
///
/// | # | request | graded out | row |
/// |---|---|---|---|
/// | 0 | A leg | T | g19c6a: NEW_RISK_BLOCKED |
/// | 1 | A leg | F | not g19c6a |
/// | 2 | S | T | not g19c6a |
/// | 3 | P | T | not g19c6a |
/// | 4 | D | T | not g19c6a |
#[test]
fn a_held_lots_add_of_a_stock_graded_out_holds_and_no_sell_or_raise_does() {
    let catalogue = catalogue();
    let gate = Table::<Gate>::load(GATE, &catalogue, &Spelled).expect("gate");
    let subjects = (0..5)
        .map(|_| Subject {
            state: GateState::Requested,
            event: Some("request".to_owned()),
        })
        .collect::<Vec<_>>();
    let all = |code: &str| codes(&[Some(code); 5]);
    let columns = vec![
        // Held open lots in a session whose every earlier gate passes (the junk test's set).
        ("lot_open_or_reducing", pattern("TTTTT")),
        ("session_regular", pattern("TTTTT")),
        ("session_known", pattern("TTTTT")),
        ("add_window_open", pattern("TTTTT")),
        ("manage_window", pattern("TTTTT")),
        ("matching_window", pattern("TTTTT")),
        ("decision_data_actionable", pattern("TTTTT")),
        ("market_event_age_ns", Column::Number(vec![num(1); 5])),
        ("market_stale_ns", Column::Number(vec![num(900); 5])),
        ("truth_state", all("MATCHED")),
        ("quote_state", all("USABLE")),
        ("vi_state", all("CLEAR")),
        ("disclosure_gate", all("CLEAR")),
        ("class_add", pattern("TTFFF")),
        ("class_pyramid", pattern("FFFFF")),
        ("class_raise", pattern("FFTFF")),
        ("class_protective", pattern("FFFTF")),
        ("class_discretionary", pattern("FFFFT")),
        ("class_reduce", pattern("FFFFF")),
        ("class_entry", pattern("FFFFF")),
        ("add_stock_grade_not_admitted", pattern("TFTTT")),
    ];
    let input = MatrixInput {
        columns: ColumnInput::new(5, columns).expect("columns"),
        causes: BTreeMap::new(),
    };
    let atoms = AtomMatrix::build(&catalogue, &input, &gate.predicates()).expect("atoms");
    let out = decide_batch(&gate, &subjects, &atoms).expect("decided");
    assert_eq!(chain_row(&out[0]), "g19c6a");
    assert_eq!(decision_actions(&out[0]), ["Hold(NEW_RISK_BLOCKED)"]);
    for (i, decided) in out.iter().enumerate().skip(1) {
        assert_ne!(chain_row(decided), "g19c6a", "subject {i}");
    }
}

/// FLOW-1018 §1-9 (lead 10-18, the g17 Toss line): a held lot's planned buy — a ladder leg, the
/// main entry — beside its pair's working sell waits for the sell (g17t, `hold(EXIT_WORKING)`)
/// on a venue that refuses the pair's buy then (Toss, 409); on a venue that takes both it goes on,
/// and with no sell working nothing holds it.
///
/// | # | request | sell working | venue refuses | row |
/// |---|---|---|---|---|
/// | 0 | A leg | T | T | g17t: EXIT_WORKING |
/// | 1 | A leg | T | F | not g17t, not g17 |
/// | 2 | A leg | F | T | not g17t |
#[test]
fn a_planned_buy_beside_a_working_sell_waits_on_a_venue_that_refuses_both() {
    let catalogue = catalogue();
    let gate = Table::<Gate>::load(GATE, &catalogue, &Spelled).expect("gate");
    let subjects = (0..3)
        .map(|_| Subject {
            state: GateState::Requested,
            event: Some("request".to_owned()),
        })
        .collect::<Vec<_>>();
    let all = |code: &str| codes(&[Some(code), Some(code), Some(code)]);
    let columns = vec![
        // Held open lots in a session whose every earlier gate passes (as the junk test above).
        ("lot_open_or_reducing", pattern("TTT")),
        ("session_regular", pattern("TTT")),
        ("session_known", pattern("TTT")),
        ("add_window_open", pattern("TTT")),
        ("manage_window", pattern("TTT")),
        ("matching_window", pattern("TTT")),
        ("decision_data_actionable", pattern("TTT")),
        ("market_event_age_ns", Column::Number(vec![num(1); 3])),
        ("market_stale_ns", Column::Number(vec![num(900); 3])),
        ("truth_state", all("MATCHED")),
        ("quote_state", all("USABLE")),
        ("vi_state", all("CLEAR")),
        ("disclosure_gate", all("CLEAR")),
        ("class_add", pattern("TTT")),
        ("class_pyramid", pattern("FFF")),
        ("class_raise", pattern("FFF")),
        ("class_discretionary", pattern("FFF")),
        ("class_protective", pattern("FFF")),
        ("class_reduce", pattern("FFF")),
        ("class_entry", pattern("FFF")),
        ("sell_working", pattern("TTF")),
        ("venue_refuses_buy_beside_sell", pattern("TFT")),
    ];
    let input = MatrixInput {
        columns: ColumnInput::new(3, columns).expect("columns"),
        causes: BTreeMap::new(),
    };
    let atoms = AtomMatrix::build(&catalogue, &input, &gate.predicates()).expect("atoms");
    let out = decide_batch(&gate, &subjects, &atoms).expect("decided");
    assert_eq!(chain_row(&out[0]), "g17t");
    assert_eq!(decision_actions(&out[0]), ["Hold(EXIT_WORKING)"]);
    for (i, decided) in out.iter().enumerate().skip(1) {
        assert_ne!(chain_row(decided), "g17t", "subject {i}");
        assert_ne!(chain_row(decided), "g17", "subject {i}");
    }
}

/// G3 8th audit A-2 N-1 (lead 10-19): the system's partial sale (a reduce) waits out its cause's
/// refused sell (g18, `REISSUE_BACKOFF`) and a person's buy of the pair (g17b,
/// `HUMAN_BUY_WORKING`) as a discretionary exit does; without either it goes on.
///
/// | # | request | backoff | person's buy | row |
/// |---|---|---|---|---|
/// | 0 | R | T | F | g18 |
/// | 1 | R | F | T | g17b |
/// | 2 | R | F | F | neither |
#[test]
fn a_system_reduce_waits_out_its_backoff_and_a_persons_buy() {
    let catalogue = catalogue();
    let gate = Table::<Gate>::load(GATE, &catalogue, &Spelled).expect("gate");
    let subjects = (0..3)
        .map(|_| Subject {
            state: GateState::Requested,
            event: Some("request".to_owned()),
        })
        .collect::<Vec<_>>();
    let all = |code: &str| codes(&[Some(code), Some(code), Some(code)]);
    let columns = vec![
        ("lot_open_or_reducing", pattern("TTT")),
        ("session_regular", pattern("TTT")),
        ("session_known", pattern("TTT")),
        ("manage_window", pattern("TTT")),
        ("matching_window", pattern("TTT")),
        ("decision_data_actionable", pattern("TTT")),
        ("market_event_age_ns", Column::Number(vec![num(1); 3])),
        ("market_stale_ns", Column::Number(vec![num(900); 3])),
        ("truth_state", all("MATCHED")),
        ("quote_state", all("USABLE")),
        ("vi_state", all("CLEAR")),
        ("disclosure_gate", all("CLEAR")),
        ("class_reduce", pattern("TTT")),
        ("class_add", pattern("FFF")),
        ("class_pyramid", pattern("FFF")),
        ("class_raise", pattern("FFF")),
        ("class_discretionary", pattern("FFF")),
        ("class_protective", pattern("FFF")),
        ("class_entry", pattern("FFF")),
        ("reissue_backoff_holds", pattern("TFF")),
        ("human_buy_working", pattern("FTF")),
    ];
    let input = MatrixInput {
        columns: ColumnInput::new(3, columns).expect("columns"),
        causes: BTreeMap::new(),
    };
    let atoms = AtomMatrix::build(&catalogue, &input, &gate.predicates()).expect("atoms");
    let out = decide_batch(&gate, &subjects, &atoms).expect("decided");
    assert_eq!(chain_row(&out[0]), "g18");
    assert_eq!(decision_actions(&out[0]), ["Hold(REISSUE_BACKOFF)"]);
    assert_eq!(chain_row(&out[1]), "g17b");
    assert_eq!(decision_actions(&out[1]), ["Hold(HUMAN_BUY_WORKING)"]);
    assert_ne!(chain_row(&out[2]), "g18");
    assert_ne!(chain_row(&out[2]), "g17b");
}

/// Lead int75 A (safety recheck HIGH, 10-19): a discretionary exit or a reduce decided while the
/// pair's working sell is a resting take-profit asks it to cancel first and holds (g17c); a
/// take-profit's own touch order never withdraws another (g17); a working sell that is no
/// take-profit holds as before (g17).
///
/// | # | request | take-profit resting | a take-profit | row |
/// |---|---|---|---|---|
/// | 0 | D | T | F | g17c: cancel first, EXIT_WORKING |
/// | 1 | R | T | F | g17c |
/// | 2 | R | T | T | g17 |
/// | 3 | D | F | F | g17 |
#[test]
fn a_decided_exit_withdraws_a_resting_take_profit_first() {
    let catalogue = catalogue();
    let gate = Table::<Gate>::load(GATE, &catalogue, &Spelled).expect("gate");
    let subjects = (0..4)
        .map(|_| Subject {
            state: GateState::Requested,
            event: Some("request".to_owned()),
        })
        .collect::<Vec<_>>();
    let all = |code: &str| codes(&[Some(code), Some(code), Some(code), Some(code)]);
    let columns = vec![
        ("lot_open_or_reducing", pattern("TTTT")),
        ("session_regular", pattern("TTTT")),
        ("session_known", pattern("TTTT")),
        ("manage_window", pattern("TTTT")),
        ("matching_window", pattern("TTTT")),
        ("decision_data_actionable", pattern("TTTT")),
        ("market_event_age_ns", Column::Number(vec![num(1); 4])),
        ("market_stale_ns", Column::Number(vec![num(900); 4])),
        ("truth_state", all("MATCHED")),
        ("quote_state", all("USABLE")),
        ("vi_state", all("CLEAR")),
        ("disclosure_gate", all("CLEAR")),
        ("class_discretionary", pattern("TFFT")),
        ("class_reduce", pattern("FTTF")),
        ("class_add", pattern("FFFF")),
        ("class_pyramid", pattern("FFFF")),
        ("class_raise", pattern("FFFF")),
        ("class_protective", pattern("FFFF")),
        ("class_entry", pattern("FFFF")),
        ("reissue_backoff_holds", pattern("FFFF")),
        ("human_buy_working", pattern("FFFF")),
        ("sell_working", pattern("TTTT")),
        ("take_profit_resting", pattern("TTTF")),
        ("request_is_take_profit", pattern("FFTF")),
    ];
    let input = MatrixInput {
        columns: ColumnInput::new(4, columns).expect("columns"),
        causes: BTreeMap::new(),
    };
    let atoms = AtomMatrix::build(&catalogue, &input, &gate.predicates()).expect("atoms");
    let out = decide_batch(&gate, &subjects, &atoms).expect("decided");
    assert_eq!(chain_row(&out[0]), "g17c");
    assert_eq!(
        decision_actions(&out[0]),
        ["Cancel(LADDER_TP_YIELDS_TO_EXIT)", "Hold(EXIT_WORKING)"]
    );
    assert_eq!(chain_row(&out[1]), "g17c");
    assert_eq!(chain_row(&out[2]), "g17");
    assert_eq!(decision_actions(&out[2]), ["Hold(EXIT_WORKING)"]);
    assert_eq!(chain_row(&out[3]), "g17");
}

/// The draft's standing first (plan.rs standing, gate 1; plan_starters 1-2):
///
/// | # | request | state | facts | row |
/// |---|---|---|---|---|
/// | 0 | trigger | HeldTruth | the draft went stale | g0h: released TRUTH_HOLD_ENDED → Requested |
/// | 1 | trigger | Requested | the draft went stale | g0a: skipped STALE_DRAFT |
/// | 2 | trigger | Requested | its intent registered | g0r: only marked ordered |
/// | 3 | starter | Requested | starter_standing refuses | g0s1: STARTER_STALE |
/// | 4 | trigger | HeldTruth | its intent registered | g0r: marked ordered, the hold dropped |
#[test]
fn a_draft_that_no_longer_stands_is_skipped_first() {
    let catalogue = catalogue();
    let gate = Table::<Gate>::load(GATE, &catalogue, &Spelled).expect("gate");
    let subjects = [
        GateState::HeldTruth,
        GateState::Requested,
        GateState::Requested,
        GateState::Requested,
        GateState::HeldTruth,
    ]
    .iter()
    .map(|state| Subject {
        state: *state,
        event: Some("request".to_owned()),
    })
    .collect::<Vec<_>>();
    let columns = vec![
        ("class_entry", pattern("TTTTT")),
        ("class_starter", pattern("FFFTF")),
        ("draft_stale", pattern("TTFFF")),
        ("intent_registered", pattern("FFTFT")),
        ("starter_stale", pattern("FFFTF")),
        ("in_starter_band", pattern("FFFTF")),
    ];
    let input = MatrixInput {
        columns: ColumnInput::new(5, columns).expect("columns"),
        causes: BTreeMap::new(),
    };
    let atoms = AtomMatrix::build(&catalogue, &input, &gate.predicates()).expect("atoms");
    let out = decide_batch(&gate, &subjects, &atoms).expect("decided");
    let rows: Vec<String> = out.iter().map(chain_row).collect();
    assert_eq!(rows, ["g0h", "g0a", "g0r", "g0s1", "g0r"]);
    assert_eq!(next(&out[4]), Some(GateState::Requested));
    assert_eq!(
        decision_actions(&out[0]),
        ["ReleaseTrigger(TRUTH_HOLD_ENDED)"]
    );
    assert_eq!(next(&out[0]), Some(GateState::Requested));
    assert!(decision_actions(&out[1]).is_empty());
}

/// Two refusals at once leave the tag's code (an entry's rows in the tag's order, lead 6e 10-14):
///
/// | # | facts | row |
/// |---|---|---|
/// | 0 | kill engaged (new risk blocked) and draining | g8be (the kill's, PlanAccount::block's order) |
/// | 1 | an unsupported risk budget and a closed session | g10b (the package before the session) |
/// | 2 | taken earlier this tick and no price stop | g12t: INSTRUMENT_TAKEN (the tag's gate 3) |
/// | 3 | taken earlier this tick and a quote to hold for | g12t (never held: the tag released it) |
/// | 4 | a starter taken by an earlier starter of its batch | g12t (`plan_starters`' gate 3) |
#[test]
fn two_refusals_at_once_leave_the_tags_code() {
    let catalogue = catalogue();
    let gate = Table::<Gate>::load(GATE, &catalogue, &Spelled).expect("gate");
    let subjects = (0..5)
        .map(|_| Subject {
            state: GateState::Requested,
            event: Some("request".to_owned()),
        })
        .collect::<Vec<_>>();
    let usable = Some("USABLE");
    let columns = vec![
        ("class_protective", pattern("FFFFF")),
        ("class_discretionary", pattern("FFFFF")),
        ("class_reduce", pattern("FFFFF")),
        ("class_raise", pattern("FFFFF")),
        ("class_add", pattern("FFFFF")),
        ("class_pyramid", pattern("FFFFF")),
        ("class_entry", pattern("TTTTT")),
        ("class_starter", pattern("FFFFT")),
        ("in_starter_band", pattern("FFFFT")),
        ("new_risk_blocked", pattern("TFFFF")),
        ("draining", pattern("TFFFF")),
        ("risk_budget_unsupported", pattern("FTFFF")),
        ("session_known", pattern("TTTTT")),
        ("session_regular", pattern("TFTTT")),
        ("add_window_open", pattern("TTTTT")),
        ("instrument_claimed_earlier", pattern("FFTTT")),
        ("risk_sizing", pattern("TTTTT")),
        ("scenario_has_stop", pattern("TTFTT")),
        ("truth_state", codes(&[Some("MATCHED"); 5])),
        ("market_event_age_ns", Column::Number(vec![num(1); 5])),
        ("market_stale_ns", Column::Number(vec![num(900); 5])),
        ("entry_hold_window_open", pattern("FFFTF")),
        (
            "quote_state",
            codes(&[usable, usable, usable, Some("STALE"), usable]),
        ),
        ("vi_state", codes(&[Some("CLEAR"); 5])),
    ];
    let input = MatrixInput {
        columns: ColumnInput::new(5, columns).expect("columns"),
        causes: BTreeMap::new(),
    };
    let atoms = AtomMatrix::build(&catalogue, &input, &gate.predicates()).expect("atoms");
    let out = decide_batch(&gate, &subjects, &atoms).expect("decided");
    let rows: Vec<String> = out.iter().map(chain_row).collect();
    assert_eq!(rows, ["g8be", "g10b", "g12t", "g12t", "g12t"]);
    assert_eq!(decision_actions(&out[2]), ["Record(INSTRUMENT_TAKEN)"]);
}

/// The stop breach's request (exit x3, extended e3) after the session: a print that cannot be
/// acted on holds (mark_step: the matching window first, then the quality), a lot the lattice
/// cannot act on (no positive R) waits - each with the price fed to the reducer, which arms the
/// deadline - and a deadline's sell reads no print.
///
/// | # | request | matching | print actionable | no positive R | row |
/// |---|---|---|---|---|---|
/// | 0 | stop breach | T | F | F | g6p: DATA_NOT_ACTIONABLE |
/// | 1 | stop breach | F | F | F | g5o: SESSION_CLOSED |
/// | 2 | stop breach | T | T | T | g20i: waits |
/// | 3 | deadline | T | F | T | passes |
/// | 4 | stop breach | T | T | F | passes |
/// | 5 | stop breach | T | T | unknown | passes, the unknown noted (no unknown holds protection) |
#[test]
fn the_stop_breach_request_holds_its_print_after_the_session_and_waits_without_an_r() {
    let catalogue = catalogue();
    let gate = Table::<Gate>::load(GATE, &catalogue, &Spelled).expect("gate");
    let subjects = (0..6)
        .map(|_| Subject {
            state: GateState::Requested,
            event: Some("request".to_owned()),
        })
        .collect::<Vec<_>>();
    let columns = vec![
        ("class_protective", pattern("TTTTTT")),
        ("request_stop_breach", pattern("TTTFTT")),
        ("matching_window", pattern("TFTTTT")),
        ("decision_data_actionable", pattern("FFTFTT")),
        ("pm_no_positive_r", pattern("FFTTF-")),
    ];
    let input = MatrixInput {
        columns: ColumnInput::new(6, columns).expect("columns"),
        causes: BTreeMap::new(),
    };
    let atoms = AtomMatrix::build(&catalogue, &input, &gate.predicates()).expect("atoms");
    let out = decide_batch(&gate, &subjects, &atoms).expect("decided");
    let rows: Vec<String> = out.iter().map(chain_row).collect();
    assert_eq!(
        rows,
        ["g6p", "g5o", "g20i", "default", "default", "default"]
    );
    assert!(
        atoms
            .noted()
            .any(|(name, subject)| name == "pm_no_positive_r" && *subject == 5)
    );
    assert_eq!(decision_actions(&out[0]), ["Hold(DATA_NOT_ACTIONABLE)"]);
    assert!(decision_actions(&out[2]).is_empty());
}

/// Property 12 (lead 6e): a row a sell class reaches may hold on an unknown only with the
/// predicate's exit hold basis — the shipped gate's sell rows read truth_fresh and market_fresh
/// (the tag held those sells too) and nothing else that holds; a row reaching a sell class
/// through an unbased hold atom refuses the table, one reached by new risk alone does not.
#[test]
fn property_12_refuses_a_sell_held_by_an_unknown_the_tag_let_pass() {
    let catalogue = catalogue();
    let table = |when: &str| {
        format!(
            "[table]\nmachine = \"gate\"\nversion = \"t\"\nevents = [\"request\"]\n\
             classes = [\"class_protective\", \"class_add\"]\n\
             sell_classes = [\"class_protective\"]\n\n\
             [[row]]\nid = \"h\"\nevent = \"request\"\nwhen = \"{when}\"\n\n\
             [[row]]\nid = \"default\"\nwhen = \"TRUE\"\n"
        )
    };
    let refused = Table::<Gate>::load(
        &table("class_protective AND price_le_stop"),
        &catalogue,
        &Spelled,
    )
    .expect_err("an unbased hold atom on a protective sell");
    assert!(refused.to_string().contains("property 12"), "{refused}");
    Table::<Gate>::load(&table("class_add AND price_le_stop"), &catalogue, &Spelled)
        .expect("new risk may wait on an unknown");
}

/// Property 13 (AGENTS §2, lead 6e): a block of new risk never stops a protective exit — the
/// shipped gate's kill, block and drain rows are its adds', entries', discretionary sells' and
/// reduces' only; a row a protective request reaches through one refuses the table, the same row
/// reached by an add alone does not.
#[test]
fn property_13_refuses_a_protective_exit_stopped_by_a_block_of_new_risk() {
    let catalogue = catalogue();
    let table = |when: &str| {
        format!(
            "[table]\nmachine = \"gate\"\nversion = \"t\"\nevents = [\"request\"]\n\
             classes = [\"class_protective\", \"class_add\"]\n\
             protective_classes = [\"class_protective\"]\n\
             new_risk_blocks = [\"lot_kill_engaged\"]\n\n\
             [[row]]\nid = \"k\"\nevent = \"request\"\nwhen = \"{when}\"\n\
             do = [\"hold(NEW_RISK_BLOCKED)\"]\ncode = \"NEW_RISK_BLOCKED\"\n\n\
             [[row]]\nid = \"default\"\nwhen = \"TRUE\"\n"
        )
    };
    let refused = Table::<Gate>::load(
        &table("(class_protective OR class_add) AND lot_kill_engaged"),
        &catalogue,
        &Spelled,
    )
    .expect_err("a kill holding a protective exit");
    assert!(refused.to_string().contains("property 13"), "{refused}");
    Table::<Gate>::load(
        &table("class_add AND lot_kill_engaged"),
        &catalogue,
        &Spelled,
    )
    .expect("the kill holds an add");
    let gate = Table::<Gate>::load(GATE, &catalogue, &Spelled).expect("gate");
    assert_eq!(gate.protective_classes(), ["class_protective"]);
    assert!(
        gate.new_risk_blocks()
            .iter()
            .any(|atom| atom == "lot_kill_engaged")
    );
}

/// A human command for a lot already leaving (`request_binds_exit`, `protect_step`): the lot's
/// books and the session hold it as any protective request; the sell ceiling, the working sell,
/// the backoff and the ledger do not - it passes to the effector, which binds it to the working
/// exit. The same command for a lot not leaving waits for the working sell as before.
///
/// | # | binds | sell working | backoff | ledger 0 | ceiling 0 | matching | row |
/// |---|---|---|---|---|---|---|---|
/// | 0 | T | T | T | T | T | T | default (no LEDGER_BEHIND) |
/// | 1 | T | T | F | F | F | F | g5o: SESSION_CLOSED |
/// | 2 | F | T | F | F | F | T | g17p: cancel first, EXIT_WORKING |
#[test]
fn a_human_command_for_a_leaving_lot_passes_to_its_bind() {
    let catalogue = catalogue();
    let gate = Table::<Gate>::load(GATE, &catalogue, &Spelled).expect("gate");
    let subjects = vec![
        Subject {
            state: GateState::Requested,
            event: Some("request".to_owned()),
        };
        3
    ];
    let input = MatrixInput {
        columns: ColumnInput::new(
            3,
            [
                ("class_protective", pattern("TTT")),
                ("request_binds_exit", pattern("TTF")),
                ("sell_working", pattern("TTT")),
                ("reissue_backoff_holds", pattern("TFF")),
                ("ledger_lt_qty", pattern("TFF")),
                ("ledger_le_zero", pattern("TFF")),
                ("sell_ceiling_zero", pattern("TFF")),
                ("matching_window", pattern("TFT")),
                ("request_extended", pattern("FFF")),
                ("contradicted", pattern("FFF")),
                ("unknown_recovery", pattern("FFF")),
            ],
        )
        .expect("columns"),
        causes: BTreeMap::new(),
    };
    let atoms = AtomMatrix::build(&catalogue, &input, &gate.predicates()).expect("atoms");
    let out = decide_batch(&gate, &subjects, &atoms).expect("decided");
    let rows: Vec<String> = out.iter().map(chain_row).collect();
    assert_eq!(rows, ["default", "g5o", "g17p"]);
    assert!(independent_rows(&out[0]).is_empty());
}
