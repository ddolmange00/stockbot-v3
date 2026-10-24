//! The runner's display valuation (`composition::valuation`, `runtime.sqlite`
//! generation 10): which observation is the mark, what a lot is worth at it
//! net of the hypothetical close, the 52-week range from completed daily bars,
//! the account NAV, the No-Trade forward outcome's refusal to look ahead, and
//! the runtime writer's heartbeat, publication and outcome rows.
//!
//! Every expected figure is worked out by hand in the test's comment.

#[path = "support/world.rs"]
mod world;

use std::collections::{BTreeMap, BTreeSet};

use chrono::{NaiveDate, TimeZone};
use rusqlite::Connection;
use serde_json::{Value, json};
use stock_data::bar::Bar;
use stock_data::cost::{KrCostModel, UsCostModel};
use stock_domain::candidate::CandidateId;
use stock_domain::discovery::DiscoveryAxis;
use stock_domain::exec_mode::ExecutionMode;
use stock_domain::instrument::InstrumentId;
use stock_domain::market::MarketId;
use stock_domain::numeric::{Money, Price, Qty};
use stock_domain::quality::Quality;
use stock_domain::scenario::{
    Horizon, Invalidation, InvalidationKind, ScenarioCoordinates, ScenarioEnvelope,
};
use stock_domain::time::Pit4;
use stock_execution::{FeeSchedule, LotId, PreflightQuote};
use stock_host::composition::valuation::{
    ForwardBar, ForwardLabel, ForwardPlan, MarkSource, NoTradeLabel, OUTCOME_GENERATOR_VERSION,
    OUTCOME_HORIZON_SESSIONS, Observation, ValuationSnapshot, WEEK52_SESSIONS, account_row,
    choose_mark, instrument_row, label_forward, lot_figures, lot_row, refused_plan,
};
use stock_host::execution::{
    CandidateCommit, CapitalView, CrashPoint, KillView, OpenLot, TickCommit,
};
use stock_host::service::HostError;
use stock_runtime::lifecycle::ServiceKind;
use stock_runtime::no_trade::{
    Counterfactual, ForwardOutcome, NoTradeReason, NoTradeRecord, NoTradeRecordDraft,
};
use stock_runtime::trial::PackagePin;
use stock_strategy::ir::RawIdentity;
use stock_strategy::lifecycle::{CandidateRegistry, DiscoverySignal};
use world::*;

const SEC: i64 = 1_000_000_000;
const NOW: i64 = 1_000_000 * SEC;
const TOLERANCE: i64 = 30 * SEC;

fn p(raw: i64, scale: u8) -> Price {
    Price::new(raw, scale).unwrap()
}

fn seen(source: MarkSource, raw: i64, scale: u8, as_of_ns: i64, quality: Quality) -> Observation {
    Observation {
        source,
        price: p(raw, scale),
        as_of_ns,
        quality,
    }
}

// ── the mark ────────────────────────────────────────────────────────────────

/// Both fresh: the book's mid is the mark (the Shadow result's precedence), and
/// the mid floors — (10 550 + 10 561) / 2 = 10 555.5 → 10 555.
#[test]
fn a_fresh_book_is_the_mark_before_a_fresh_print() {
    let quote = PreflightQuote::new(
        p(10_550, 0),
        p(10_561, 0),
        Qty::new(10, 0).unwrap(),
        Qty::new(10, 0).unwrap(),
        NOW - SEC,
        Quality::Healthy,
    )
    .unwrap();
    let book = Observation::book(quote).unwrap();
    assert_eq!(book.price, p(10_555, 0));
    let mark = choose_mark(
        "KR:005930",
        MarketId::Kr,
        &[
            book,
            seen(
                MarkSource::Trade,
                10_560,
                0,
                NOW - 2 * SEC,
                Quality::Healthy,
            ),
        ],
        NOW,
        TOLERANCE,
    )
    .unwrap();
    assert_eq!(mark.source, MarkSource::BookMid);
    assert_eq!(mark.price, "10555");
    assert!(!mark.stale);
    assert_eq!(mark.age_ns, SEC);
    assert_eq!(mark.observations.len(), 2, "every observation is recorded");
}

/// A book past the tolerance, or one its producer called STALE however young,
/// gives way to a fresh print.
#[test]
fn a_stale_book_gives_way_to_a_fresh_print() {
    for book in [
        seen(
            MarkSource::BookMid,
            10_555,
            0,
            NOW - 60 * SEC,
            Quality::Healthy,
        ),
        seen(MarkSource::BookMid, 10_555, 0, NOW - SEC, Quality::Stale),
    ] {
        let mark = choose_mark(
            "KR:005930",
            MarketId::Kr,
            &[
                book,
                seen(
                    MarkSource::Trade,
                    10_600,
                    0,
                    NOW - 5 * SEC,
                    Quality::Healthy,
                ),
            ],
            NOW,
            TOLERANCE,
        )
        .unwrap();
        assert_eq!(mark.source, MarkSource::Trade);
        assert_eq!(mark.price, "10600");
        assert!(!mark.stale);
    }
}

/// Nothing fresh: the newest observation is the mark and it says it is stale;
/// a weekend's mark is the last session's close, said to be one; an as-of in
/// the future is never fresh; no observation is no mark.
#[test]
fn with_nothing_fresh_the_newest_is_the_mark_and_says_stale() {
    let mark = choose_mark(
        "KR:005930",
        MarketId::Kr,
        &[
            seen(
                MarkSource::BookMid,
                10_555,
                0,
                NOW - 90 * SEC,
                Quality::Healthy,
            ),
            seen(
                MarkSource::Trade,
                10_600,
                0,
                NOW - 40 * SEC,
                Quality::Healthy,
            ),
            seen(
                MarkSource::D1Close,
                10_500,
                0,
                NOW - 20 * 3_600 * SEC,
                Quality::Healthy,
            ),
        ],
        NOW,
        TOLERANCE,
    )
    .unwrap();
    assert_eq!(
        (mark.source, mark.stale, mark.age_ns),
        (MarkSource::Trade, true, 40 * SEC)
    );
    let weekend = choose_mark(
        "US:AAPL",
        MarketId::Us,
        &[seen(
            MarkSource::D1Close,
            23_150,
            2,
            NOW - 60 * 3_600 * SEC,
            Quality::Healthy,
        )],
        NOW,
        TOLERANCE,
    )
    .unwrap();
    assert_eq!(
        (weekend.source, weekend.price.as_str(), weekend.stale),
        (MarkSource::D1Close, "231.50", true)
    );
    let future = choose_mark(
        "KR:005930",
        MarketId::Kr,
        &[seen(
            MarkSource::Trade,
            10_600,
            0,
            NOW + SEC,
            Quality::Healthy,
        )],
        NOW,
        TOLERANCE,
    )
    .unwrap();
    assert!(future.stale, "an observation from the future is not fresh");
    assert_eq!(
        choose_mark("KR:005930", MarketId::Kr, &[], NOW, TOLERANCE),
        None
    );
}

// ── the lot ─────────────────────────────────────────────────────────────────

fn lot(instrument: &str, shares: i64, avg: Price, cost: Money, entry_fee: Money) -> OpenLot {
    OpenLot {
        position_id: format!("ACCT:{instrument}"),
        lot_id: LotId::new(format!("lot-{instrument}")).unwrap(),
        instrument_id: InstrumentId::new(instrument).unwrap(),
        qty: Qty::new(shares, 0).unwrap(),
        avg_cost: avg,
        cost_basis: cost,
        entry_fee_basis: entry_fee,
        pin: pin("W01"),
        position_revision: 1,
        opened_at_ns: NOW - 3_600 * SEC,
        opened_by_fill_ids: Vec::new(),
    }
}

/// KR, 30 shares bought at 10 560 (cost 316 800, entry fee 10), marked at
/// 10 555: value 316 650, gross −150. The hypothetical close pays commission
/// 0.015% (47.4975) and 증권거래세 0.20% (633.3) = 680.7975 → 681 at the
/// won's scale, rounded up as the Shadow venue charges; net = −150 − 10 − 681
/// = −841, which on a 1R of 5 000 is −1 682 bp.
///
/// US, 10 shares at 150.00 (cost 1 500.00, entry fee 3.75), marked at 155.25:
/// value 1 552.50, gross 52.50; commission 0.25% (3.88125) + SEC 0.00206%
/// (0.0319815) + TAF 10 × 0.000195 (0.00195) = 3.9151815 → 3.92; net =
/// 52.50 − 3.75 − 3.92 = 44.83.
#[test]
fn the_lot_is_valued_at_the_mark_net_of_the_hypothetical_close() {
    let kr_fees = FeeSchedule::Kr(KrCostModel::default_2026().unwrap());
    let kr_lot = lot("KR:005930", 30, p(10_560, 0), money(316_800), money(10));
    let figures = lot_figures(&kr_lot, p(10_555, 0), &kr_fees, 0).unwrap();
    assert_eq!(
        (
            figures.market_value,
            figures.unrealized_gross,
            figures.close_fee,
            figures.unrealized_net
        ),
        (316_650, -150, 681, -841)
    );
    let mark = choose_mark(
        "KR:005930",
        MarketId::Kr,
        &[seen(MarkSource::BookMid, 10_555, 0, NOW, Quality::Healthy)],
        NOW,
        TOLERANCE,
    )
    .unwrap();
    let (row, _) = lot_row(
        &kr_lot,
        "ACCT",
        MarketId::Kr,
        0,
        &kr_fees,
        Some(money(5_000)),
        Some(&mark),
        NOW,
    );
    assert_eq!(row.scope, "LOT");
    assert_eq!(row.doc["unrealized_net"], "-841");
    assert_eq!(row.doc["r_multiple_bp"], -1_682);
    assert_eq!(
        row.doc["close_fee_basis"],
        "HYPOTHETICAL_FULL_CLOSE_AT_MARK"
    );
    assert_eq!(row.doc["published_at_ns"], NOW);

    let us_fees = FeeSchedule::Us(UsCostModel::default_2026().unwrap());
    let us_lot = lot(
        "US:AAPL",
        10,
        p(15_000, 2),
        Money::new(150_000, 2).unwrap(),
        Money::new(375, 2).unwrap(),
    );
    let us = lot_figures(&us_lot, p(15_525, 2), &us_fees, 2).unwrap();
    assert_eq!(
        (
            us.scale,
            us.market_value,
            us.unrealized_gross,
            us.close_fee,
            us.unrealized_net
        ),
        (2, 155_250, 5_250, 392, 4_483)
    );

    // No mark, no figure — and no 1R, no R multiple, each with its code.
    let (bare, figures) = lot_row(&kr_lot, "ACCT", MarketId::Kr, 0, &kr_fees, None, None, NOW);
    assert_eq!(figures, None);
    assert_eq!(bare.doc["missing"], "NO_MARK");
    assert_eq!(bare.doc["unrealized_net"], Value::Null);
    let (no_r, _) = lot_row(
        &kr_lot,
        "ACCT",
        MarketId::Kr,
        0,
        &kr_fees,
        None,
        Some(&mark),
        NOW,
    );
    assert_eq!(
        (
            no_r.doc["r_multiple_bp"].clone(),
            no_r.doc["r_missing"].clone()
        ),
        (Value::Null, json!("NO_1R"))
    );
}

fn view(cash: i64, reserved: i64, deployed: i64, fee_basis: i64) -> CapitalView {
    CapitalView {
        account_id: "ACCT".into(),
        market: MarketId::Kr,
        scale: 0,
        opening: money(10_000_000),
        cash_available: money(cash),
        hard_reserved: money(reserved),
        deployed: money(deployed),
        open_fee_basis: money(fee_basis),
        realized_pnl: money(0),
        deployed_by_instrument: BTreeMap::new(),
        pending_buy_by_instrument: BTreeMap::new(),
        account_revision: 1,
        kill: KillView::Absent,
        paused: false,
        clock_blocks_new_risk: false,
        draining: false,
        fresh_instruments: BTreeSet::new(),
        broker_truth: Default::default(),
        broker_equity: None,
        occupied_instruments: BTreeSet::new(),
        registered_intents: BTreeSet::new(),
        kill_scopes: Default::default(),
    }
}

/// NAV = cash + reserved + Σ value, only when every open lot has a mark: cash
/// 9 683 190, reserved 0, the KR lot's 316 650 → 9 999 840; after its close
/// fee 681 → 9 999 159. A second, unmarked lot withdraws the figure.
#[test]
fn the_account_nav_is_stated_only_when_every_lot_is_marked() {
    let fees = FeeSchedule::Kr(KrCostModel::default_2026().unwrap());
    let kr_lot = lot("KR:005930", 30, p(10_560, 0), money(316_800), money(10));
    let figures = lot_figures(&kr_lot, p(10_555, 0), &fees, 0).unwrap();
    let account = view(9_683_190, 0, 316_800, 10);
    let row = account_row(&account, &[(Some(figures), false)], NOW);
    assert_eq!(row.doc["book_at_cost"], "10000000");
    assert_eq!(row.doc["nav_mark"], "9999840");
    assert_eq!(row.doc["nav_after_close_fees"], "9999159");
    assert_eq!(row.doc["unrealized_net"], "-841");
    assert_eq!(row.doc["missing"], Value::Null);
    let partial = account_row(&account, &[(Some(figures), false), (None, false)], NOW);
    assert_eq!(partial.doc["nav_mark"], Value::Null);
    assert_eq!(partial.doc["missing"], "LOT_WITHOUT_MARK");
    assert_eq!(partial.doc["lots_without_mark"], 1);
    // No lot at all is a NAV of cash and reservations — a fact, not a gap.
    let flat = account_row(&view(10_000_000, 0, 0, 0), &[], NOW);
    assert_eq!(flat.doc["nav_mark"], "10000000");
}

// ── the 52-week range ───────────────────────────────────────────────────────

fn daily(day: i64, high: i64, low: i64, close: i64) -> Bar {
    Bar::new(
        1_700_000_000 * SEC + day * 86_400 * SEC,
        p(close, 0),
        p(high, 0),
        p(low, 0),
        p(close, 0),
        1_000,
    )
    .unwrap()
}

/// 260 completed daily bars: the first eight carry a 99 000 high and a 1 000
/// low that are older than 252 sessions and must not count. In the window the
/// high is 12 000 (session 200) and the low 9 000 (session 100); a mark of
/// 11 400 is (11 400 − 9 000) / 3 000 = 8 000 bp. A mark above the range is
/// above 10 000 bp — the intraday mark never moves the daily high.
#[test]
fn the_52_week_range_reads_the_last_252_completed_daily_bars_only() {
    let bars: Vec<Bar> = (0..260)
        .map(|day| match day {
            0..=7 => daily(day, 99_000, 1_000, 10_000),
            100 => daily(day, 10_100, 9_000, 10_000),
            200 => daily(day, 12_000, 10_000, 11_000),
            _ => daily(day, 10_500, 9_500, 10_000),
        })
        .collect();
    let mark = |raw: i64| {
        choose_mark(
            "KR:005930",
            MarketId::Kr,
            &[seen(MarkSource::Trade, raw, 0, NOW, Quality::Healthy)],
            NOW,
            TOLERANCE,
        )
        .unwrap()
    };
    let row = instrument_row("KR:005930", MarketId::Kr, &bars, Some(&mark(11_400)), NOW);
    let week52 = &row.doc["week52"];
    assert_eq!(week52["sessions"], WEEK52_SESSIONS);
    assert_eq!(week52["complete"], true);
    assert_eq!(
        (week52["high"].clone(), week52["low"].clone()),
        (json!("12000"), json!("9000"))
    );
    assert_eq!(week52["position_bp"], 8_000);
    assert_eq!(week52["basis"], "COMPLETED_D1");
    let above = instrument_row("KR:005930", MarketId::Kr, &bars, Some(&mark(13_500)), NOW);
    assert_eq!(
        above.doc["week52"]["high"], "12000",
        "the mark is not a daily high"
    );
    assert_eq!(above.doc["week52"]["position_bp"], 15_000);
    let short = instrument_row("KR:005930", MarketId::Kr, &bars[250..], None, NOW);
    assert_eq!(short.doc["week52"]["complete"], false);
    assert_eq!(short.doc["week52"]["position_missing"], "NO_MARK");
    let none = instrument_row("KR:005930", MarketId::Kr, &[], None, NOW);
    assert_eq!(none.doc["missing"], "NO_COMPLETED_D1");
}

// ── the forward outcome ─────────────────────────────────────────────────────

/// 2026-09-22 (Tue) — `hh:mm` KST as ns.
fn kst(date: &str, h: u32, m: u32) -> i64 {
    let date = NaiveDate::parse_from_str(date, "%Y-%m-%d").unwrap();
    chrono::FixedOffset::east_opt(9 * 3_600)
        .unwrap()
        .from_local_datetime(&date.and_hms_opt(h, m, 0).unwrap())
        .unwrap()
        .timestamp_nanos_opt()
        .unwrap()
}

/// The session of `date` as a completed daily bar, knowable at 15:40 KST that
/// day unless stated otherwise.
fn session(date: &str, open: i64, high: i64, low: i64, close: i64) -> ForwardBar {
    ForwardBar {
        bar: Bar::new(
            kst(date, 9, 0),
            p(open, 0),
            p(high, 0),
            p(low, 0),
            p(close, 0),
            1_000,
        )
        .unwrap(),
        available_at_ns: kst(date, 15, 40),
    }
}

fn plan() -> ForwardPlan {
    ForwardPlan {
        entry: p(10_000, 0),
        stop: p(9_500, 0),
        target: Some(p(11_000, 0)),
    }
}

/// The hostile case. The refusal is at 10:00 on 09-22. That day's own daily
/// bar completes after the refusal and touches the target — it holds prices
/// from before the decision, so it must not count; a 09-23 bar stamped as
/// knowable before the refusal must not count either. The path starts on
/// 09-24: fill at the entry that day, target on 09-25 → WIN, (11 000 −
/// 10 000) / 500 = +2 R = 20 000 bp, observed when the 09-25 bar was knowable.
#[test]
fn the_forward_outcome_reads_only_sessions_after_the_decision() {
    let decided = kst("2026-09-22", 10, 0);
    let mut leaked = session("2026-09-23", 10_000, 12_000, 9_900, 11_500);
    leaked.available_at_ns = decided - SEC;
    let bars = vec![
        session("2026-09-22", 10_000, 12_000, 9_900, 11_500),
        leaked,
        session("2026-09-24", 9_900, 10_100, 9_800, 10_050),
        session("2026-09-25", 10_100, 11_200, 10_000, 11_100),
    ];
    let ForwardLabel::Labeled(outcome) = label_forward(MarketId::Kr, decided, plan(), &bars) else {
        panic!("decided on 09-25");
    };
    assert_eq!(outcome.r_multiple_bp(), 20_000);
    assert_eq!(outcome.observed_at_ns(), kst("2026-09-25", 15, 40));
    assert!(outcome.observed_at_ns() > decided);
    assert!(
        outcome
            .source_ref()
            .contains("outcome=WIN fill=2026-09-24 exit=2026-09-25@11000")
    );
    assert!(outcome.source_ref().contains("basis=GROSS_NO_FEES"));

    // Without the later sessions the only bars are the ones that must not be
    // read: nothing is decided yet.
    let early = label_forward(MarketId::Kr, decided, plan(), &bars[..2]);
    assert_eq!(early, ForwardLabel::Pending { sessions: 0 });
}

/// Stop first on a bar touching both (conservative), a gap below the stop exits
/// at the open, a never-reached entry is 0 R at the horizon, and a filled plan
/// with neither level is its close on the horizon's last session.
#[test]
fn ambiguity_gaps_and_the_horizon_are_read_conservatively() {
    let decided = kst("2026-09-22", 10, 0);
    let days = [
        "2026-09-23",
        "2026-09-24",
        "2026-09-25",
        "2026-09-28",
        "2026-09-29",
        "2026-09-30",
        "2026-10-01",
        "2026-10-02",
        "2026-10-05",
        "2026-10-06",
        "2026-10-07",
    ];
    let label = |bars: Vec<ForwardBar>| match label_forward(MarketId::Kr, decided, plan(), &bars) {
        ForwardLabel::Labeled(outcome) => outcome,
        other => panic!("{other:?}"),
    };
    // Fill on day 1, both levels on day 2 → stop first: −1 R.
    let ambiguous = label(vec![
        session(days[0], 9_900, 10_100, 9_800, 10_000),
        session(days[1], 10_000, 11_500, 9_400, 10_000),
    ]);
    assert_eq!(ambiguous.r_multiple_bp(), -10_000);
    assert!(ambiguous.source_ref().contains("AMBIGUOUS_STOP_FIRST"));
    // A gap below the stop exits at the open: (9 000 − 10 000) / 500 = −2 R.
    let gap = label(vec![
        session(days[0], 9_900, 10_100, 9_800, 10_000),
        session(days[1], 9_000, 9_200, 8_900, 9_100),
    ]);
    assert_eq!(gap.r_multiple_bp(), -20_000);
    // The entry never reached in ten sessions: 0 R, decided at the tenth.
    let flat: Vec<ForwardBar> = days
        .iter()
        .map(|d| session(d, 9_000, 9_200, 8_900, 9_100))
        .collect();
    let not_filled = label(flat.clone());
    assert_eq!(not_filled.r_multiple_bp(), 0);
    assert!(not_filled.source_ref().contains("NOT_FILLED"));
    assert_eq!(
        not_filled.observed_at_ns(),
        kst(days[OUTCOME_HORIZON_SESSIONS - 1], 15, 40),
        "the eleventh session is past the horizon"
    );
    // Nine of ten sessions: still pending.
    assert_eq!(
        label_forward(MarketId::Kr, decided, plan(), &flat[..9]),
        ForwardLabel::Pending { sessions: 9 }
    );
    // Filled, neither level for ten sessions: the tenth close, (10 200 −
    // 10 000) / 500 = +0.4 R.
    let mut drift: Vec<ForwardBar> = days
        .iter()
        .map(|d| session(d, 10_100, 10_300, 9_900, 10_200))
        .collect();
    drift[0] = session(days[0], 9_950, 10_050, 9_900, 10_000);
    let horizon = label(drift);
    assert_eq!(horizon.r_multiple_bp(), 4_000);
    assert!(horizon.source_ref().contains("HORIZON_CLOSE"));
}

fn scenario_at(id: &CandidateId, revision: u32, stop: Option<i64>) -> ScenarioEnvelope {
    ScenarioEnvelope::new(
        "scn-1".into(),
        revision,
        id.clone(),
        Horizon::Days,
        String::new(),
        vec!["BREAKOUT_RETEST".into()],
        ScenarioCoordinates::new(
            p(10_000, 0),
            stop.map(|s| p(s, 0)),
            Some(p(11_000, 0)),
            "M15 종가 돌파".into(),
            BASE_NS + 86_400 * SEC,
        )
        .unwrap(),
        vec![Invalidation {
            kind: InvalidationKind::Thesis,
            spec: "base lost".into(),
        }],
        "S04.pm.v1".into(),
        vec![],
    )
    .unwrap()
}

/// The refused plan is the scenario the candidate carried **at** the refusal:
/// one attached later, or revised since, is not it; without a stop there is
/// no 1R to measure in.
#[test]
fn a_scenario_attached_after_the_refusal_is_not_the_refused_plan() {
    let id = CandidateId::new("KR:005930", "S04", "1.0.0", "BASE", Horizon::Days, 1).unwrap();
    let decided = NOW;
    let first = scenario_at(&id, 1, Some(9_500));
    assert!(refused_plan(Some(&first), Some(decided), decided).is_ok());
    assert_eq!(
        refused_plan(Some(&first), Some(decided + 1), decided),
        Err("NO_SCENARIO_AT_DECISION")
    );
    assert_eq!(
        refused_plan(None, None, decided),
        Err("NO_SCENARIO_AT_DECISION")
    );
    assert_eq!(
        refused_plan(
            Some(&scenario_at(&id, 2, Some(9_500))),
            Some(decided),
            decided
        ),
        Err("SCENARIO_REVISED")
    );
    assert_eq!(
        refused_plan(Some(&scenario_at(&id, 1, None)), Some(decided), decided),
        Err("NO_STOP")
    );
}

// ── the runtime writer's rows ───────────────────────────────────────────────

fn runtime_db(world: &World) -> Connection {
    world.db(ServiceKind::Runtime)
}

/// One row per writer, restated in place: the sequence advances, the mode is
/// the runner's, the phase is the service's lifecycle state.
#[test]
fn the_heartbeat_is_one_row_restated_with_the_phase() {
    let mut world = World::new();
    for sequence in [1, 2] {
        let now = world.tick();
        world
            .runtime()
            .write_runtime_heartbeat(4_101, sequence, ExecutionMode::Shadow, now)
            .unwrap();
    }
    let phase = world.runtime().snapshot().lifecycle_state.code();
    let rows: Vec<(String, i64, i64, String, String)> = runtime_db(&world)
        .prepare("SELECT writer, pid, sequence, execution_mode, phase FROM runtime_heartbeat")
        .unwrap()
        .query_map([], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
        })
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    assert_eq!(
        rows,
        [(
            "STOCK_RUNTIME".to_string(),
            4_101,
            2,
            "SHADOW".to_string(),
            phase.to_string()
        )]
    );
    // execd owns no heartbeat row.
    let now = world.tick();
    assert!(matches!(
        world
            .execd()
            .write_runtime_heartbeat(1, 1, ExecutionMode::Shadow, now),
        Err(HostError::Contract(_))
    ));
}

/// A publication replaces the previous one whole: an instrument no longer in
/// the snapshot is gone, not left behind with an old instant.
#[test]
fn a_publication_replaces_the_last_one_whole() {
    let mut world = World::new();
    let mark = |instrument: &str, at: i64| {
        choose_mark(
            instrument,
            MarketId::Kr,
            &[seen(MarkSource::Trade, 1_000, 0, at, Quality::Healthy)],
            at,
            TOLERANCE,
        )
        .unwrap()
    };
    let now = world.tick();
    let snapshot = |instruments: &[&str], at: i64| ValuationSnapshot {
        published_at_ns: at,
        marks: instruments.iter().map(|i| mark(i, at)).collect(),
        rows: instruments
            .iter()
            .map(|i| instrument_row(i, MarketId::Kr, &[], None, at))
            .collect(),
        unplaced: Vec::new(),
        refusals: Vec::new(),
    };
    world
        .runtime()
        .publish_valuation(&snapshot(&["KR:005930", "KR:000660"], now.unix_ns))
        .unwrap();
    let later = world.tick();
    world
        .runtime()
        .publish_valuation(&snapshot(&["KR:005930"], later.unix_ns))
        .unwrap();
    let db = runtime_db(&world);
    let marks: Vec<(String, i64)> = db
        .prepare("SELECT instrument_id, published_at_ns FROM runtime_mark")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    assert_eq!(marks, [("KR:005930".to_string(), later.unix_ns)]);
    let rows: i64 = db
        .query_row("SELECT count(*) FROM runtime_valuation", [], |r| r.get(0))
        .unwrap();
    assert_eq!(rows, 1);
    assert!(!world.runtime().snapshot().fenced);
}

fn identity() -> RawIdentity {
    RawIdentity {
        strategy_id: "W01".into(),
        version: "1.0.0".into(),
    }
}

fn pit(at: i64) -> Pit4 {
    Pit4::new(at, at, at, at).unwrap()
}

/// A forward outcome attaches to its refusal once, only after the decision;
/// the host lists a refusal for the generator only when its candidate carried
/// a scenario at the decision.
#[test]
fn a_forward_outcome_is_attached_once_and_only_after_its_decision() {
    let mut world = World::new();
    let t0 = BASE_NS - 6 * 3_600 * SEC;
    let mut registry = CandidateRegistry::new();
    let signal = |instrument: &str, at: i64| {
        DiscoverySignal::new(
            InstrumentId::new(instrument).unwrap(),
            "base-1",
            Horizon::Days,
            pit(at),
        )
        .unwrap()
    };
    let ready = registry
        .discover(
            &signal("KR:005930", t0),
            &identity(),
            DiscoveryAxis::Structural,
        )
        .unwrap()
        .candidate_id;
    registry
        .advance(
            &ready,
            stock_domain::candidate::CandidateState::Observing,
            t0 + SEC,
        )
        .unwrap();
    registry
        .attach_scenario(&ready, scenario_at(&ready, 1, Some(9_500)), t0 + 2 * SEC)
        .unwrap();
    let bare = registry
        .discover(
            &signal("KR:000660", t0),
            &identity(),
            DiscoveryAxis::Structural,
        )
        .unwrap()
        .candidate_id;
    let refusal = |id: &CandidateId, instrument: &str, at: i64| {
        NoTradeRecord::new(NoTradeRecordDraft {
            candidate_id: id.clone(),
            instrument_id: InstrumentId::new(instrument).unwrap(),
            decided_at: pit(at),
            counterfactual: Counterfactual::Policy,
            reasons: vec![NoTradeReason::EntryNotTriggered],
            evidence_refs: vec![format!("read_set:{at}")],
            data_quality: Quality::Healthy,
            strategy_package: PackagePin::new("W01", "b".repeat(64), "1.0.0").unwrap(),
            missing_condition: Some("can_trigger".into()),
            capital_denial: None,
            competing_opportunity: None,
            order_ref: None,
        })
        .unwrap()
    };
    let decided = t0 + 3 * SEC;
    let records = registry.records();
    let now = world.tick();
    world
        .runtime()
        .commit_tick(
            TickCommit {
                tick_seq: u64::try_from(now.monotonic_ns).unwrap(),
                issued_seq: 0,
                journal: vec![json!({"tick": 1, "source": "fixture"})],
                candidates: records
                    .into_iter()
                    .map(|record| CandidateCommit {
                        record,
                        expected_row_version: None,
                    })
                    .collect(),
                no_trades: vec![
                    refusal(&ready, "KR:005930", decided),
                    refusal(&bare, "KR:000660", decided),
                ],
                ..TickCommit::default()
            },
            ExecutionMode::Shadow,
            now,
            CrashPoint::None,
        )
        .unwrap();
    let listed = world.runtime().unlabeled_no_trades(0, 100).unwrap();
    assert_eq!(
        listed,
        [(ready.as_str().to_string(), decided)],
        "only the refusal with a plan"
    );

    let label = |observed: i64| NoTradeLabel {
        candidate_id: ready.as_str().to_string(),
        decided_at_ns: decided,
        generator_version: OUTCOME_GENERATOR_VERSION.to_string(),
        labeled_at_ns: decided + 10 * SEC,
        outcome: ForwardOutcome::new(observed, 20_000, "no_trade_forward_d1.v1 outcome=WIN")
            .unwrap(),
    };
    // Observed at the decision instant: refused before anything is written,
    // and the writer is not fenced for it.
    assert!(matches!(
        world.runtime().record_no_trade_outcomes(&[label(decided)]),
        Err(HostError::Contract(_))
    ));
    assert!(!world.runtime().snapshot().fenced);
    assert_eq!(
        world
            .runtime()
            .record_no_trade_outcomes(&[label(decided + SEC)])
            .unwrap(),
        1
    );
    assert_eq!(
        world
            .runtime()
            .record_no_trade_outcomes(&[label(decided + 2 * SEC)])
            .unwrap(),
        0,
        "a label is never rewritten"
    );
    assert!(
        world
            .runtime()
            .unlabeled_no_trades(0, 100)
            .unwrap()
            .is_empty()
    );
    let stored: String = runtime_db(&world)
        .query_row("SELECT label_json FROM no_trade_outcome", [], |r| r.get(0))
        .unwrap();
    let stored: Value = serde_json::from_str(&stored).unwrap();
    assert_eq!(stored["observed_at_ns"], decided + SEC);
}
