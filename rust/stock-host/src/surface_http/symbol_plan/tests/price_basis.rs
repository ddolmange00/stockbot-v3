//! The plan reads the runner's price basis (module doc, "Price basis"): a
//! lane a ledger row reaches is planned on its DAT-13 view, through the
//! runner's functions (`scenario::lanes_on_basis`).
//!
//! The fixture is the breakout lane twice: `twin`, the series that never
//! split, and `raw`, the same series as a raw board stores it across a 2:1
//! split [`EX_FROM_END`] sessions before the end — inside the ATR's 14 — the
//! bars before the ex-date at twice the price and half the volume, the weeks
//! rolled from those bars as the bar store rolls its weekly lane.
//!
//! * The split known: the plan over `raw` on the book is the plan over
//!   `twin` (every block but `basis.price_basis`), and the lanes are the
//!   twin's days and weeks.
//! * The same `raw` without a book (the stored series, what this module read
//!   before) plans something else — the check that the view engaged.
//! * A row received after the request: the view cuts at the ex-date, the plan
//!   reads only the bars after the cut (no factor from the future).
//! * A book whose ledger reaches another ticker: the lanes are the stored
//!   lanes, bit for bit.

use std::collections::{BTreeMap, HashMap};

use stock_analysis::price_basis::{self, BasisLineage, Ledger};
use stock_data::adjust::{Knowable, Ratio, RawAction};
use stock_data::resample::{SessionPolicy, SessionResampleSpec, resample_sessions};
use stock_domain::canonical::CorporateActionKind;
use stock_domain::quality::Quality;

use super::*;
use crate::composition::derive_basis::PriceBasisBook;
use crate::surface_http::scenario::{ADJUSTED_VIEW, STORED_LANE, lanes_on_basis};

const TICKER: &str = "000001";
const INSTRUMENT_ID: &str = "KR-000000001";
/// The ex-date's distance from the lane's end, in sessions.
const EX_FROM_END: usize = 5;

/// `path` with every volume doubled — the twin's volumes stay whole after the
/// raw board halves them before the ex-date —, from its first Monday: a lane
/// of whole weeks, which the store's weekly lane and a view's weeks both read
/// whole (a view leaves a partial first week out, `derive.rs`).
fn twin_bars() -> Vec<Bar> {
    let mut path = breakout_path(1);
    for volume in &mut path.volumes {
        *volume *= 2;
    }
    let all = bars(&path, MarketId::Kr, 0, WICK);
    let monday = all
        .iter()
        .position(|bar| {
            local_datetime(bar.ts_ns(), market_tz(MarketId::Kr))
                .date_naive()
                .weekday()
                .num_days_from_monday()
                == 0
        })
        .unwrap();
    all[monday..].to_vec()
}

/// `twin` as a raw board stores it across a 2:1 split at `ex`.
fn raw_across(twin: &[Bar], ex: usize) -> Vec<Bar> {
    twin.iter()
        .enumerate()
        .map(|(i, bar)| {
            if i >= ex {
                return *bar;
            }
            let twice = |p: Fixed| Fixed::new(p.raw() * 2, p.scale()).unwrap();
            Bar::new(
                bar.ts_ns(),
                twice(bar.open()),
                twice(bar.high()),
                twice(bar.low()),
                twice(bar.close()),
                bar.volume() / 2,
            )
            .unwrap()
        })
        .collect()
}

/// The completed weeks of `d1` before its last bar's week, rolled as the bar
/// store rolls its weekly lane.
fn weeks(d1: &[Bar], cal: &dyn MarketCalendar) -> Vec<Bar> {
    let last = d1.last().unwrap();
    let date = local_datetime(last.ts_ns(), market_tz(MarketId::Kr)).date_naive();
    let week = session_interval(Timeframe::W1, cal, date).unwrap().unwrap();
    let before = &d1[..d1.partition_point(|bar| bar.ts_ns() < week.start_ns)];
    let spec = SessionResampleSpec {
        source_tf: Timeframe::D1,
        target_tf: Timeframe::W1,
        session_policy: SessionPolicy::RegularOnly,
    };
    resample_sessions(before, &spec, cal, week.start_ns)
        .unwrap()
        .bars()
        .iter()
        .map(|week| week.bar())
        .collect()
}

/// A KR book stating a 2:1 split of `ticker` ex on `ex_ns`'s day, received
/// at `known_ns`, every bar of `lane` a raw print.
fn book(ticker: &str, lane: &[Bar], ex_ns: i64, known_ns: i64) -> PriceBasisBook {
    let row = RawAction {
        action_row_id: format!("fixture:{INSTRUMENT_ID}:split:r0"),
        action_id: format!("fixture:{INSTRUMENT_ID}:split"),
        instrument_id: INSTRUMENT_ID.into(),
        kind: CorporateActionKind::Split,
        ex_date: Some(price_basis::bar_date(MarketId::Kr, ex_ns)),
        record_date: None,
        ratio: Some(Ratio::new(2, 1).unwrap()),
        cash: None,
        knowable: Knowable::At(known_ns),
        ingested_at_ns: known_ns,
        source_id: "kis_ksd".into(),
        source_revision: "kis_ksd:fixture".into(),
        revision: 0,
        supersedes: None,
        quality: Quality::Healthy,
    };
    let ledger = Ledger::from_parts(
        vec![row],
        vec![(ticker.to_string(), INSTRUMENT_ID.to_string(), 0, None)],
    );
    let sources: HashMap<String, BTreeMap<i32, String>> = HashMap::from([(
        ticker.to_string(),
        lane.iter()
            .map(|bar| {
                (
                    price_basis::bar_date(MarketId::Kr, bar.ts_ns()),
                    "krx_openapi".to_string(),
                )
            })
            .collect(),
    )]);
    PriceBasisBook::from_parts(MarketId::Kr, ledger, BasisLineage::of([]), sources)
}

fn plan(ir: &NormalizedStrategyIr, d1: &[Bar], w1: &[Bar], now_ns: i64) -> Value {
    let cal = calendar(MarketId::Kr);
    compose(&PlanInput {
        market: MarketId::Kr,
        strategy_id: "S04_SWING_BREAKOUT",
        ir,
        d1,
        w1,
        calendar: &cal,
        now_ns,
        runner: &untracked(),
        market_edge: &Ok(None),
        active_version: None,
    })
}

#[test]
fn a_split_inside_the_atr_window_is_planned_on_the_runners_view() {
    let ir = ir(S04_100);
    let cal = calendar(MarketId::Kr);
    let twin = twin_bars();
    let ex = twin.len() - EX_FROM_END;
    let raw = raw_across(&twin, ex);
    let (twin_w1, raw_w1) = (weeks(&twin, &cal), weeks(&raw, &cal));
    assert_ne!(twin_w1, raw_w1, "the split moves the stored weeks");
    let now_ns = at_ns("2026-09-25", 9);
    let known = twin[ex].ts_ns() - 86_400_000_000_000;
    let book = book(TICKER, &raw, twin[ex].ts_ns(), known);

    let lanes = lanes_on_basis(&raw, &raw_w1, &book, (MarketId::Kr, TICKER), &cal, now_ns);
    assert_eq!(lanes.basis["code"], ADJUSTED_VIEW, "{}", lanes.basis);
    assert_eq!(lanes.basis["bars_before_cut"], 0);
    assert_eq!(lanes.d1, twin, "the view is the series that never split");
    assert_eq!(lanes.w1, twin_w1, "the view's weeks are the twin's");

    let on_view = plan(&ir, &lanes.d1, &lanes.w1, now_ns);
    let on_twin = plan(&ir, &twin, &twin_w1, now_ns);
    assert_eq!(on_view, on_twin);
    assert_eq!(on_view["status"], "PLAN", "{}", on_view["status_reason"]);
    let stored = plan(&ir, &raw, &raw_w1, now_ns);
    assert_ne!(
        stored["stop"], on_view["stop"],
        "the stored series plans another stop — the view engaged"
    );
}

#[test]
fn a_row_received_after_the_request_cuts_at_the_ex_date() {
    let cal = calendar(MarketId::Kr);
    let twin = twin_bars();
    let ex = twin.len() - EX_FROM_END;
    let raw = raw_across(&twin, ex);
    let raw_w1 = weeks(&raw, &cal);
    let now_ns = at_ns("2026-09-25", 9);
    let book = book(TICKER, &raw, twin[ex].ts_ns(), now_ns + 1);

    let lanes = lanes_on_basis(&raw, &raw_w1, &book, (MarketId::Kr, TICKER), &cal, now_ns);
    assert_eq!(lanes.basis["code"], ADJUSTED_VIEW, "{}", lanes.basis);
    assert_eq!(lanes.basis["bars_before_cut"], ex);
    assert_eq!(
        lanes.d1,
        raw[ex..],
        "only the bars after the cut, as stored"
    );
    assert!(lanes.w1.is_empty(), "no whole week after the cut");
}

#[test]
fn a_lane_no_row_reaches_is_the_stored_lane() {
    let cal = calendar(MarketId::Kr);
    let twin = twin_bars();
    let ex = twin.len() - EX_FROM_END;
    let raw = raw_across(&twin, ex);
    let raw_w1 = weeks(&raw, &cal);
    let now_ns = at_ns("2026-09-25", 9);
    let book = book("000099", &raw, twin[ex].ts_ns(), 0);

    let lanes = lanes_on_basis(&raw, &raw_w1, &book, (MarketId::Kr, TICKER), &cal, now_ns);
    assert_eq!(lanes.basis["code"], STORED_LANE);
    assert_eq!(lanes.basis["reached"], false);
    assert_eq!(lanes.d1, raw);
    assert_eq!(lanes.w1, raw_w1);
}
