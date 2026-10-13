//! The entry-policy counterfactual arms (`composition::counterfactual`,
//! `STRATEGY.md` §15 U5, `runtime.sqlite` generation 14): the daily-bar fill
//! rule, the §7-1 lattice over sessions, the three arms of one candidate, the
//! censoring rules, the immutable ledger and the summary a reader shows.
//!
//! Every expected figure is worked out by hand in the test's comment: KRW at
//! scale 0, the 2026 KR schedule (commission 0.015 % both sides, tax 0.20 %
//! on the sell, MARKET slippage 5 bp a side), tick 10 between 5 000 and
//! 20 000, the canonical §7-1 thresholds.

#[path = "support/world.rs"]
mod world;

use std::collections::BTreeSet;

use chrono::{NaiveDate, TimeZone};
use rusqlite::Connection;
use serde_json::{Value, json};
use stock_data::bar::Bar;
use stock_data::cost::KrCostModel;
use stock_domain::market::MarketId;
use stock_domain::numeric::{Fixed, Money, Price};
use stock_execution::FeeSchedule;
use stock_host::composition::counterfactual::{
    ARMS_GENERATOR_VERSION, ArmKind, ArmLabel, ArmLeg, ArmPlan, ArmRecord, ArmRow, ArmStatus,
    CandidateArms, LegBasis, RunnerEntry, RunnerLot, label_arms, summarize,
};
use stock_host::composition::valuation::ForwardBar;
use stock_host::service::HostError;
use stock_position::StrategyParams;
use stock_runtime::lifecycle::ServiceKind;
use world::*;

fn p(raw: i64) -> Price {
    Price::new(raw, 0).unwrap()
}

/// `hh:mm` KST of `date` as ns.
fn kst(date: &str, h: u32, m: u32) -> i64 {
    let date = NaiveDate::parse_from_str(date, "%Y-%m-%d").unwrap();
    chrono::FixedOffset::east_opt(9 * 3_600)
        .unwrap()
        .from_local_datetime(&date.and_hms_opt(h, m, 0).unwrap())
        .unwrap()
        .timestamp_nanos_opt()
        .unwrap()
}

/// The session of `date` as a completed daily bar, knowable at 15:40 KST.
fn session(date: &str, open: i64, high: i64, low: i64, close: i64) -> ForwardBar {
    ForwardBar {
        bar: Bar::new(kst(date, 9, 0), p(open), p(high), p(low), p(close), 1_000).unwrap(),
        available_at_ns: kst(date, 15, 40),
    }
}

fn plan() -> ArmPlan {
    ArmPlan {
        entry: p(10_200),
        stop: p(9_700),
        target: None,
    }
}

fn fees() -> FeeSchedule {
    FeeSchedule::Kr(KrCostModel::default_2026().unwrap())
}

fn slippage() -> Fixed {
    Fixed::new(5, 4).unwrap()
}

/// Labels the candidate discovered at 10-05 10:00 KST (scenario ready then).
fn arms(
    bars: &[ForwardBar],
    runner: &RunnerEntry,
    discovered_at_ns: i64,
    market_newest_ns: Option<i64>,
) -> Vec<(ArmKind, ArmLabel)> {
    let params = StrategyParams::canonical().unwrap();
    let fees = fees();
    let none = BTreeSet::new();
    let input = CandidateArms {
        candidate_id: "S04_SWING_BREAKOUT:KR:005930:c1",
        instrument_id: "KR:005930",
        strategy_id: "S04_SWING_BREAKOUT",
        package_version: "1.1.0",
        discovery_axis: "STRUCTURAL",
        market: MarketId::Kr,
        discovered_at_ns,
        ready_at_ns: discovered_at_ns,
        plan: Ok(plan()),
        params: Some(&params),
        fees: &fees,
        slippage: slippage(),
        notional_cap: Some((200_000, 5_000)),
        bars,
        market_newest_ns,
        runner,
        written: &none,
        playbook: None,
    };
    label_arms(&input, kst("2026-12-31", 12, 0))
}

fn row(labels: &[(ArmKind, ArmLabel)], arm: ArmKind) -> &ArmRow {
    match labels.iter().find(|(kind, _)| *kind == arm) {
        Some((_, ArmLabel::Labeled(row))) => row,
        other => panic!("{arm:?} is not labelled: {other:?}"),
    }
}

fn label(labels: &[(ArmKind, ArmLabel)], arm: ArmKind) -> &ArmLabel {
    &labels.iter().find(|(kind, _)| *kind == arm).unwrap().1
}

// ── IMMEDIATE ───────────────────────────────────────────────────────────────

/// Discovered 10-05 10:00 (in the session): the next session to open is
/// 10-06. Fill = 10 000 × 1.0005 = 10 005 → tick up 10 010. 1R unit U =
/// 1 000 × (10 200 − 9 700) = 500 000; risk 310 a share → 1 612 shares.
/// 10-07's low 9 650 takes the stop: 9 700 × 0.9995 = 9 695.15 → 9 695 → tick
/// down 9 690.
///
/// cost 10 010 × 1 612 = 16 136 120 · proceeds 9 690 × 1 612 = 15 620 280 ·
/// gross −515 840. Fees: buy 0.015 % = 2 420.418 → 2 421; sell 2 343.042 +
/// 31 240.56 = 33 583.602 → 33 584; total 36 005. Net −551 845 →
/// ⌊−551 845 × 10 000 / 500 000⌋ = −11 037 bp; gross −10 317 bp. MFE
/// (10 100 − 10 010) / 310 = 2 903 bp, MAE (9 650 − 10 010) / 310 → −11 613 bp.
#[test]
fn immediate_enters_at_the_next_open_and_the_stop_takes_it_net_of_costs() {
    let bars = [
        session("2026-10-05", 10_100, 10_150, 10_050, 10_100),
        session("2026-10-06", 10_000, 10_100, 9_950, 10_050),
        session("2026-10-07", 9_800, 9_850, 9_650, 9_700),
    ];
    let labels = arms(&bars, &RunnerEntry::Waiting, kst("2026-10-05", 10, 0), None);
    let immediate = row(&labels, ArmKind::Immediate);
    let doc = &immediate.doc;
    assert_eq!(immediate.status, ArmStatus::Closed);
    assert_eq!(doc["reason"], "PROTECTIVE_STOP");
    assert_eq!(doc["entry_basis"], "NEXT_SESSION_OPEN");
    assert_eq!(doc["legs"][0]["date"], "2026-10-06");
    assert_eq!(doc["legs"][0]["price"], "10010");
    assert_eq!(doc["shares"], 1_612);
    assert_eq!(doc["exits"][0]["price"], "9690");
    assert_eq!(doc["cost"], "16136120");
    assert_eq!(doc["proceeds"], "15620280");
    assert_eq!(doc["fees"], "36005");
    assert_eq!(doc["net"], "-551845");
    assert_eq!(doc["r_net_bp"], -11_037);
    assert_eq!(doc["r_gross_bp"], -10_317);
    assert_eq!(doc["mfe_r_bp"], 2_903);
    assert_eq!(doc["mae_r_bp"], -11_613);
    assert_eq!(doc["budget_1r"], "500000");
    assert_eq!(doc["sessions"], 2);
    assert_eq!(doc["precision_tier"], "BAR_ONLY");
    assert_eq!(immediate.observed_at_ns, kst("2026-10-07", 15, 40));
    assert!(immediate.observed_at_ns > immediate.decided_at_ns);
    // The starter third waits for the runner's answer; the runner's arm is
    // not in yet.
    assert_eq!(*label(&labels, ArmKind::StarterOnly), ArmLabel::Pending);
    assert_eq!(*label(&labels, ArmKind::ActiveRule), ArmLabel::Pending);
}

/// Discovered before the open (08:00): that same session's open is the
/// entry; discovered in the session, the next one's.
#[test]
fn the_entry_session_is_the_first_to_open_after_the_decision() {
    let bars = [
        session("2026-10-05", 10_000, 10_100, 9_950, 10_050),
        session("2026-10-06", 10_500, 10_600, 10_400, 10_500),
        session("2026-10-07", 9_800, 9_850, 9_650, 9_700),
    ];
    let before = arms(&bars, &RunnerEntry::Waiting, kst("2026-10-05", 8, 0), None);
    assert_eq!(
        row(&before, ArmKind::Immediate).doc["legs"][0]["date"],
        "2026-10-05"
    );
    let during = arms(&bars, &RunnerEntry::Waiting, kst("2026-10-05", 9, 30), None);
    assert_eq!(
        row(&during, ArmKind::Immediate).doc["legs"][0]["date"],
        "2026-10-06"
    );
}

/// A bar knowable only before the decision is never read: the 10-06 bar
/// stamped as available at 10-05 09:00 is outside the path, so the entry is
/// 10-07's open.
#[test]
fn a_bar_knowable_before_the_decision_is_not_read() {
    let mut early = session("2026-10-06", 9_000, 9_100, 8_000, 9_000);
    early.available_at_ns = kst("2026-10-05", 9, 0);
    let bars = [early, session("2026-10-07", 10_000, 10_100, 9_950, 10_050)];
    let labels = arms(&bars, &RunnerEntry::Waiting, kst("2026-10-05", 10, 0), None);
    assert_eq!(*label(&labels, ArmKind::Immediate), ArmLabel::Pending);
}

/// An open at or below the plan's stop is no entry (0 R); a fill whose stop
/// is wider than 8 % is no entry either.
#[test]
fn no_entry_below_the_stop_or_past_the_width_cap() {
    let gap = [session("2026-10-06", 9_700, 9_800, 9_600, 9_750)];
    let labels = arms(&gap, &RunnerEntry::Waiting, kst("2026-10-05", 10, 0), None);
    let immediate = row(&labels, ArmKind::Immediate);
    assert_eq!(immediate.status, ArmStatus::NotEntered);
    assert_eq!(immediate.doc["reason"], "OPEN_AT_OR_BELOW_STOP");
    assert_eq!(immediate.doc["r_net_bp"], 0);
    // 10 700 → 10 710 fill; (10 710 − 9 700) / 10 710 = 9.4 % > 8 %.
    let wide = [session("2026-10-06", 10_700, 10_800, 10_600, 10_750)];
    let labels = arms(&wide, &RunnerEntry::Waiting, kst("2026-10-05", 10, 0), None);
    assert_eq!(
        row(&labels, ArmKind::Immediate).doc["reason"],
        "STOP_TOO_WIDE"
    );
}

/// The planner's notional cap binds the immediate 1R as it binds a real
/// entry: an open of 9 900 fills at 9 904.95 → 9 905 → tick 9 910, risk 210 →
/// ⌊500 000 / 210⌋ = 2 380 shares by risk, but the cap is 40 × 1R of
/// notional: ⌊500 000 × 200 000 / (5 000 × 9 910)⌋ = 2 018 shares.
#[test]
fn the_notional_cap_binds_the_immediate_entry() {
    let bars = [session("2026-10-06", 9_900, 10_000, 9_850, 9_950)];
    let labels = arms(&bars, &RunnerEntry::Waiting, kst("2026-10-05", 10, 0), None);
    assert_eq!(*label(&labels, ArmKind::Immediate), ArmLabel::Pending);
    let bars = [
        session("2026-10-06", 9_900, 10_000, 9_850, 9_950),
        session("2026-10-07", 9_800, 9_850, 9_650, 9_700),
    ];
    let labels = arms(&bars, &RunnerEntry::Waiting, kst("2026-10-05", 10, 0), None);
    let doc = &row(&labels, ArmKind::Immediate).doc;
    assert_eq!(doc["legs"][0]["price"], "9910");
    assert_eq!(doc["shares"], 2_018);
    assert_eq!(
        doc["notional_cap_x1r"],
        json!({"num": 200_000, "den": 5_000})
    );
}

/// Touch is not a fill. 10-07 closes at TP1 = 10 010 + 310 = 10 320 with its
/// high at exactly 10 320: the lattice asks, the session only touched it,
/// nothing sells. 10-08 trades through: 644 (= ⌊1 612 × 2/5⌋) at 10 320, the
/// stop to break-even 10 010. 10-09's low 9 990 takes the rest: 10 010 ×
/// 0.9995 = 10 004.995 → 10 004 → tick 10 000, 968 shares.
///
/// proceeds 6 646 080 + 9 680 000 = 16 326 080 · cost 16 136 120 · gross
/// 189 960. Fees: buy 2 421; TP 996.912 + 13 292.16 → 14 290; stop 1 452 +
/// 19 360 = 20 812; total 37 523. Net 152 437 → 3 048 bp; gross 3 799 bp.
#[test]
fn a_take_profit_fills_only_through_its_limit() {
    let bars = [
        session("2026-10-06", 10_000, 10_100, 9_950, 10_050),
        session("2026-10-07", 10_100, 10_320, 10_050, 10_320),
        session("2026-10-08", 10_350, 10_500, 10_330, 10_450),
        session("2026-10-09", 10_200, 10_250, 9_990, 10_100),
    ];
    let labels = arms(&bars, &RunnerEntry::Waiting, kst("2026-10-05", 10, 0), None);
    let doc = &row(&labels, ArmKind::Immediate).doc;
    assert_eq!(doc["exits"].as_array().unwrap().len(), 2, "{doc}");
    assert_eq!(
        doc["exits"][0],
        json!({"date": "2026-10-08", "price": "10320", "qty": 644, "cause": "TAKE_PROFIT_1"})
    );
    assert_eq!(
        doc["exits"][1],
        json!({"date": "2026-10-09", "price": "10000", "qty": 968, "cause": "PROTECTIVE_STOP"})
    );
    assert_eq!(doc["fees"], "37523");
    assert_eq!(doc["net"], "152437");
    assert_eq!(doc["r_net_bp"], 3_048);
    assert_eq!(doc["r_gross_bp"], 3_799);
}

// ── the runner's arms ───────────────────────────────────────────────────────

fn runner_lot() -> RunnerLot {
    let starter = ArmLeg {
        at_ns: kst("2026-10-06", 10, 30),
        price: p(10_000),
        qty: 111,
        basis: LegBasis::RunnerFill,
    };
    let main = ArmLeg {
        at_ns: kst("2026-10-08", 11, 0),
        price: p(10_500),
        qty: 68,
        basis: LegBasis::RunnerFill,
    };
    RunnerLot {
        position_id: "KR-ACCT-1:lot:starter:c1@1".into(),
        package_version: "1.1.0".into(),
        legs: vec![starter, main],
        starter_legs: Some(vec![starter]),
        stop: p(9_700),
        budget_1r: Money::new(100_000, 0).unwrap(),
        atr: None,
        target: None,
    }
}

/// The runner's starter (111 @ 10 000, 10-06) and main (68 @ 10 500, 10-08),
/// the lot's 1R 100 000.
///
/// STARTER_ONLY — 111 shares, risk 300: 10-08 closes 10 500 ≥ TP1 10 300
/// with the high 10 560 through it → 44 at 10 300, stop to 10 000; 10-09's
/// low 9 650 → 10 000 × 0.9995 → 9 995 → tick 9 990, 67 shares. Proceeds
/// 453 200 + 669 330 = 1 122 530, cost 1 110 000, gross 12 530; fees 167 +
/// (67.98 + 906.4 → 975) + (100.3995 + 1 338.66 → 1 440) = 2 582; net 9 948
/// → 994 bp of the plan's 1R.
///
/// ACTIVE_RULE — both legs: on 10-08 the main joins (179 shares, cost
/// 1 824 000, average ⌈10 189.94⌉ = 10 190, risk 490); the close 10 500 is
/// under TP1 10 680, MFE (10 560 − 10 190) = 370 ≥ 0.75 R (367.5) arms
/// break-even: stop 10 190. 10-09's low takes it: 10 190 × 0.9995 →
/// 10 184 → tick 10 180 × 179 = 1 822 220. Gross −1 780; fees 167 + 108 +
/// (273.333 + 3 644.44 → 3 918) = 4 193; net −5 973 → −598 bp.
#[test]
fn the_runner_arms_follow_its_own_fills_under_the_same_lattice() {
    let bars = [
        session("2026-10-06", 9_990, 10_050, 9_950, 10_020),
        session("2026-10-07", 10_030, 10_200, 10_000, 10_150),
        session("2026-10-08", 10_200, 10_560, 10_180, 10_500),
        session("2026-10-09", 10_400, 10_420, 9_650, 9_700),
    ];
    let runner = RunnerEntry::Filled(runner_lot());
    let labels = arms(&bars, &runner, kst("2026-10-05", 10, 0), None);
    let starter = row(&labels, ArmKind::StarterOnly);
    assert_eq!(starter.doc["entry_basis"], "RUNNER_STARTER_FILLS");
    assert_eq!(starter.doc["package_version"], "1.1.0");
    assert_eq!(starter.doc["budget_basis"], "LOT_INITIAL_RISK_1R");
    assert_eq!(starter.doc["proceeds"], "1122530");
    assert_eq!(starter.doc["fees"], "2582");
    assert_eq!(starter.doc["r_net_bp"], 994);
    let active = row(&labels, ArmKind::ActiveRule);
    assert_eq!(active.doc["entry_basis"], "RUNNER_FILLS");
    assert_eq!(active.doc["shares"], 179);
    assert_eq!(active.doc["exits"][0]["price"], "10180");
    assert_eq!(active.doc["fees"], "4193");
    assert_eq!(active.doc["r_net_bp"], -598);
    assert_eq!(active.doc["reason"], "PROTECTIVE_STOP");
}

/// The runner never filled and the candidate ended: ACTIVE_RULE is
/// NOT_ENTERED at 0 R, observed at the end; STARTER_ONLY then takes a third
/// of IMMEDIATE (⌈1 612 / 3⌉ = 538 shares).
#[test]
fn a_candidate_the_runner_never_filled_is_zero_r_and_the_starter_is_a_third() {
    let bars = [
        session("2026-10-06", 10_000, 10_100, 9_950, 10_050),
        session("2026-10-07", 9_800, 9_850, 9_650, 9_700),
    ];
    let ended = kst("2026-10-07", 15, 0);
    let runner = RunnerEntry::NotEntered("HORIZON_EXPIRED".into(), ended);
    let labels = arms(&bars, &runner, kst("2026-10-05", 10, 0), None);
    let active = row(&labels, ArmKind::ActiveRule);
    assert_eq!(active.status, ArmStatus::NotEntered);
    assert_eq!(active.doc["reason"], "HORIZON_EXPIRED");
    assert_eq!(active.doc["r_net_bp"], 0);
    assert_eq!(active.observed_at_ns, ended);
    let starter = row(&labels, ArmKind::StarterOnly);
    assert_eq!(starter.doc["entry_basis"], "NEXT_SESSION_OPEN_THIRD");
    assert_eq!(starter.doc["shares"], 538);
}

// ── censoring ───────────────────────────────────────────────────────────────

/// Never forced to a result (IN-0087): a 27-day hole in the instrument's
/// sessions is SERIES_GAP; its bars ending while the market's go on 30 days
/// more is DATA_ENDED; neither carries an R.
#[test]
fn a_broken_series_or_ended_data_is_censored_without_r() {
    let gap = [
        session("2026-10-06", 10_000, 10_100, 9_950, 10_050),
        session("2026-11-02", 10_100, 10_200, 10_000, 10_150),
    ];
    let labels = arms(&gap, &RunnerEntry::Waiting, kst("2026-10-05", 10, 0), None);
    let immediate = row(&labels, ArmKind::Immediate);
    assert_eq!(immediate.status, ArmStatus::Censored);
    assert_eq!(immediate.doc["reason"], "SERIES_GAP");
    assert_eq!(immediate.doc["r_net_bp"], Value::Null);
    assert_eq!(immediate.doc["net"], Value::Null);

    let short = [session("2026-10-06", 10_000, 10_100, 9_950, 10_050)];
    let running = arms(
        &short,
        &RunnerEntry::Waiting,
        kst("2026-10-05", 10, 0),
        None,
    );
    assert_eq!(*label(&running, ArmKind::Immediate), ArmLabel::Pending);
    let ended = arms(
        &short,
        &RunnerEntry::Waiting,
        kst("2026-10-05", 10, 0),
        Some(kst("2026-11-06", 9, 0)),
    );
    let immediate = row(&ended, ArmKind::Immediate);
    assert_eq!(immediate.status, ArmStatus::Censored);
    assert_eq!(immediate.doc["reason"], "DATA_ENDED");
}

// ── the ledger ──────────────────────────────────────────────────────────────

/// A row is written once: a second write of the same arm is skipped, an
/// UPDATE or DELETE is refused by the table, and a row observed at its
/// decision is refused before the transaction without fencing the writer.
#[test]
fn an_arm_is_written_once_and_never_rewritten() {
    let mut world = World::new();
    let bars = [
        session("2026-10-06", 10_000, 10_100, 9_950, 10_050),
        session("2026-10-07", 9_800, 9_850, 9_650, 9_700),
    ];
    let labels = arms(&bars, &RunnerEntry::Waiting, kst("2026-10-05", 10, 0), None);
    let immediate = row(&labels, ArmKind::Immediate).clone();
    let mut early = immediate.clone();
    early.observed_at_ns = early.decided_at_ns;
    assert!(matches!(
        world.runtime().record_counterfactual_arms(&[early]),
        Err(HostError::Contract(_))
    ));
    assert!(!world.runtime().snapshot().fenced);
    assert_eq!(
        world
            .runtime()
            .record_counterfactual_arms(std::slice::from_ref(&immediate))
            .unwrap(),
        1
    );
    assert_eq!(
        world
            .runtime()
            .record_counterfactual_arms(std::slice::from_ref(&immediate))
            .unwrap(),
        0
    );
    let written = world.runtime().counterfactual_arms_written(0).unwrap();
    assert_eq!(
        written.get(immediate.candidate_id.as_str()).cloned(),
        Some(BTreeSet::from([ArmKind::Immediate]))
    );
    let db: Connection = world.db(ServiceKind::Runtime);
    let (generator, status): (String, String) = db
        .query_row(
            "SELECT generator_version, status FROM counterfactual_arm",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(
        (generator.as_str(), status.as_str()),
        (ARMS_GENERATOR_VERSION, "CLOSED")
    );
    assert!(
        db.execute("UPDATE counterfactual_arm SET status = 'CENSORED'", [])
            .is_err()
    );
    assert!(db.execute("DELETE FROM counterfactual_arm", []).is_err());
    assert!(!world.runtime().snapshot().fenced);
}

// ── the summary ─────────────────────────────────────────────────────────────

fn record(i: usize, arm: ArmKind, r: Option<i64>, status: ArmStatus) -> ArmRecord {
    ArmRecord {
        candidate_id: format!("c{i}"),
        arm,
        market: "KR".into(),
        instrument_id: format!("KR:{i:06}"),
        strategy_id: "S04_SWING_BREAKOUT".into(),
        package_version: "1.1.0".into(),
        discovery_axis: "STRUCTURAL".into(),
        date: NaiveDate::from_ymd_opt(2026, 1, 1).unwrap() + chrono::Days::new(i as u64),
        status,
        reason: "PROTECTIVE_STOP".into(),
        entry_basis: "NEXT_SESSION_OPEN".into(),
        r_net_bp: r,
    }
}

/// `n` independent candidates (one instrument and one date each):
/// IMMEDIATE beats ACTIVE_RULE by 1 R in `a_wins` of them, loses by 0.5 R in
/// the rest.
fn paired(n: usize, a_wins: usize) -> Vec<ArmRecord> {
    let mut out = Vec::new();
    for i in 0..n {
        let (a, b) = if i < a_wins { (10_000, 0) } else { (-5_000, 0) };
        out.push(record(i, ArmKind::Immediate, Some(a), ArmStatus::Closed));
        out.push(record(
            i,
            ArmKind::ActiveRule,
            Some(b),
            ArmStatus::NotEntered,
        ));
    }
    out
}

fn immediate_vs_active(summary: &Value) -> &Value {
    &summary["totals"][0]["comparisons"][0]
}

/// 12 independent pairs, 8 won by IMMEDIATE: n_eff = 12 → a rate with its
/// Wilson interval and the under-30 warning, no verdict. Wilson(8, 12) =
/// (0.391, 0.862) → "67% (95% CI 39–86%)". R sums: 8 × 1 R and 4 × 0.5 R.
#[test]
fn a_rate_is_shown_only_with_its_n_and_interval() {
    let summary = summarize(&paired(12, 8));
    let c = immediate_vs_active(&summary);
    assert_eq!(c["pair"], "IMMEDIATE_VS_ACTIVE_RULE");
    assert_eq!(c["paired"], 12);
    assert_eq!(c["a_better_r_sum_bp"], 80_000);
    assert_eq!(c["b_better_r_sum_bp"], 20_000);
    assert_eq!(c["rate"]["status"], "LOW_SAMPLE");
    assert_eq!(c["rate"]["n_eff"], 12.0);
    let text = c["text"].as_str().unwrap();
    assert!(text.contains("짝 12건(유효 12.0"), "{text}");
    assert!(text.contains("67% (95% CI 39–86%)"), "{text}");
    assert!(
        text.contains("대기로 놓친 R +8.00R") && text.contains("대기로 피한 R +2.00R"),
        "{text}"
    );
    assert_eq!(c["verdict"]["status"], "INSUFFICIENT_SAMPLE");
    assert_eq!(c["verdict"]["text"], "판정 보류 — 유효 표본 12.0/30");
}

/// Under 10 effective pairs no rate at all — the sentence says so.
#[test]
fn under_ten_effective_pairs_no_rate_is_estimated() {
    let summary = summarize(&paired(6, 5));
    let c = immediate_vs_active(&summary);
    assert_eq!(c["rate"]["status"], "NO_ESTIMATE");
    assert_eq!(c["rate"]["rate"], Value::Null);
    let text = c["text"].as_str().unwrap();
    assert!(text.contains("표본 부족 — 비율 추정 안 함"), "{text}");
    assert!(
        !text.contains('%'),
        "no percentage without N and CI: {text}"
    );
}

/// 40 independent pairs, 30 won by IMMEDIATE: the waiting rule missed more R
/// than it avoided (30 R vs 5 R) — WAITING_COSTLY, a warning, display only.
/// A censored arm takes its pair out and is counted.
#[test]
fn the_verdict_fires_past_thirty_effective_pairs() {
    let mut records = paired(40, 30);
    records.push(record(99, ArmKind::Immediate, None, ArmStatus::Censored));
    records.push(record(
        99,
        ArmKind::ActiveRule,
        Some(0),
        ArmStatus::NotEntered,
    ));
    let summary = summarize(&records);
    let c = immediate_vs_active(&summary);
    assert_eq!(c["paired"], 40);
    assert_eq!(c["censored_excluded"], 1);
    assert_eq!(c["verdict"]["code"], "WAITING_COSTLY");
    assert_eq!(c["verdict"]["status"], "FIRED");
    assert_eq!(c["verdict"]["severity"], "WARN");
    let arms = &summary["totals"][0]["arms"];
    assert_eq!(arms[0]["arm"], "IMMEDIATE");
    assert_eq!(arms[0]["censored"], 1);
    assert_eq!(arms[0]["r_net"]["n"], 40, "the censored arm has no R");
    assert_eq!(arms[1]["not_entered"], 41);
    assert_eq!(
        summary["groups"][0]["key"],
        "KR|S04_SWING_BREAKOUT|STRUCTURAL"
    );
}

/// The stored document reads back into the summary's record.
#[test]
fn a_stored_document_reads_back_into_the_summary() {
    let bars = [
        session("2026-10-06", 10_000, 10_100, 9_950, 10_050),
        session("2026-10-07", 9_800, 9_850, 9_650, 9_700),
    ];
    let labels = arms(&bars, &RunnerEntry::Waiting, kst("2026-10-05", 10, 0), None);
    let record = ArmRecord::from_doc(&row(&labels, ArmKind::Immediate).doc).unwrap();
    assert_eq!(record.arm, ArmKind::Immediate);
    assert_eq!(record.r_net_bp, Some(-11_037));
    assert_eq!(record.date, NaiveDate::from_ymd_opt(2026, 10, 5).unwrap());
    assert_eq!(record.discovery_axis, "STRUCTURAL");
}
