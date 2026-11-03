//! Golden: the same scenario through the runner's planner (`composition::plan`
//! `plan_starters`) and through `ui.symbol_plan.v1` agree field by field —
//! S04 1.3.0 (the §4-1 X/H plan) and S04 1.1.0 (the §5-2 starter ladder).
//!
//! The plan is composed first over the breakout bars, with the runner's own
//! candidate (graded A, Family F02); its reported starter inputs (the starter
//! limit, the supports below it, the ATR on the price grid) and coordinates
//! (trigger, `H`, `X`) are then handed to the runner exactly as `runner.rs`
//! hands a starter to the planner — the quote's ask at the starter limit, the
//! account at the plan's reference NAV, every sizing axis neutral, no ADV.
//! The runner must grant the starter, and its plan must be the screen's:
//!
//! | 1.3.0 field | runner | plan |
//! |---|---|---|
//! | starter limit · shares | the `LIMIT BUY` intent | `ladder.starter.limit` · `STARTER` row `qty_ref` |
//! | main · legs (price, shares) | `StarterPlan.rungs` | `MAIN` row `price_to`/`qty_ref` · `LEG*` rows `price`/`qty_ref` |
//! | 1R | `StarterPlan.budget_1r` | `x_plan.budget_1r` |
//! | X · Σq · Σqp · Σq(p − H) | the `CAPITAL_DECISION` link's `x_line` `planned_qty` `planned_notional` `planned_risk` | `invalidation_model.x` · `x_plan.planned_qty` `planned_notional` `planned_risk` |
//!
//! 1.1.0's screen plans the unit ladder (shares as the §5-2 rule, no account):
//! the starter limit, the main entry's limit and every leg's price agree.

use std::collections::{BTreeMap, BTreeSet};

use stock_data::calendar::SessionState;
use stock_data::cost::KrCostModel;
use stock_domain::candidate::{CandidateId, CandidateState};
use stock_domain::discovery::DiscoveryAxis;
use stock_domain::entry::EntryState;
use stock_domain::exec_mode::ExecutionMode;
use stock_domain::numeric::{Money, Qty};
use stock_domain::quality::Quality;
use stock_domain::scenario::{
    Horizon, Invalidation, InvalidationKind, ScenarioCoordinates, ScenarioEnvelope,
};
use stock_domain::time::Pit4;
use stock_execution::{AccountKey, FeeSchedule, PreflightQuote};
use stock_position::RungKind;
use stock_position::arbitration::{AccountId, AccountSnapshot};
use stock_runtime::event::EventId;
use stock_runtime::tape::StepKind;
use stock_strategy::ir::{CompileContext, RuntimeState};
use stock_strategy::lifecycle::{CandidateRecordWire, CandidateRegistry};
use stock_strategy::registry::store::{ActiveMember, ActiveSet};
use stock_strategy::swing_ladder::StarterGrade;
use stock_strategy::{compile_and_lower, load_spkg};

use super::*;
use crate::composition::plan::{
    InstrumentFacts, MacroDial, PlanAccount, PlanMarket, PlanPolicy, SetupCapital, SizingContext,
    StarterBatch, StarterDraft, StarterInput, plan_starters, starter_draft,
};
use crate::execution::KillView;

const ACCOUNT: &str = "KR-ACCT-1";
const INSTRUMENT: &str = "KRX:000001";
const NS: i64 = 1_000_000_000;
const DAY: i64 = 24 * 60 * 60 * NS;

/// 2026-09-22 10:00 KST (a Tuesday).
const AT: i64 = 1_790_038_800 * NS;

/// `S04_SWING_BREAKOUT@version`, compiled and re-verified the way activation
/// does, as the runner's active set.
fn active(source: &str) -> ActiveSet {
    let source = source.replace("\r\n", "\n");
    let ctx = CompileContext::builtin("0.1.0", "0.1.0", 1_758_400_000_000_000_000)
        .expect("the builtin registries");
    let (_, artifacts) = compile_and_lower(&source, &ctx).expect("S04 compiles");
    let verified = load_spkg(&artifacts.spkg_pb, &ctx).expect("the artifact proves its source");
    ActiveSet {
        revision: 1,
        held: Default::default(),
        members: BTreeMap::from([(
            "S04_SWING_BREAKOUT".to_owned(),
            ActiveMember {
                package_id: verified.compiled.package_hash.clone(),
                runtime_state: RuntimeState::Active,
                verified,
            },
        )]),
    }
}

fn price(raw: i64) -> Price {
    Price::new(raw, 0).expect("price")
}

fn pit(at: i64) -> Pit4 {
    Pit4::new(at, at, at, at).expect("pit")
}

/// The screen's plan of `source` for the runner's candidate on the breakout.
fn screen(source: &str, froze: Option<(Option<&str>, &str)>) -> Value {
    let ir = ir(source);
    let d1 = bars(&breakout_path(1), MarketId::Kr, 0, WICK);
    let now_ns = at_ns("2026-09-25", 9);
    let runner = runner_on(&ir, MarketId::Kr, &d1, now_ns, froze);
    let data = run(&Case {
        market: MarketId::Kr,
        ir: &ir,
        d1,
        runner,
        market_edge: Ok(None),
        now_ns,
        active_version: None,
    });
    assert_eq!(data["status"], "PLAN", "{data:#}");
    assert_eq!(data["basis"]["coordinates"], "RUNNER_CANDIDATE");
    data
}

/// The runner's starter plan for the screen's scenario and starter inputs,
/// on an account of `nav`.
fn runner_plan(source: &str, version: &str, data: &Value, nav: i64) -> StarterBatch {
    let active = active(source);
    let candidate = CandidateId::new(
        INSTRUMENT,
        "S04_SWING_BREAKOUT",
        version,
        "BASE",
        Horizon::Days,
        1,
    )
    .expect("candidate");
    let trigger = raw(&data["wait"]["trigger"]);
    let stop = raw(&data["stop"]["price"]);
    let mut coordinates = ScenarioCoordinates::new(
        price(trigger),
        Some(price(stop)),
        None,
        "await_break_accept".to_owned(),
        AT + 5 * DAY,
    )
    .expect("coordinates");
    if let Some(x) = data["invalidation_model"]["x"].as_str() {
        coordinates = coordinates
            .with_structure_floor(price(x.parse().unwrap()))
            .expect("X above H");
    }
    let envelope = ScenarioEnvelope::new(
        "SCN-1".to_owned(),
        1,
        candidate.clone(),
        Horizon::Days,
        String::new(),
        Vec::new(),
        coordinates,
        vec![Invalidation {
            kind: InvalidationKind::PriceStop,
            spec: "invalidation_line_close_break".to_owned(),
        }],
        "1.0.0".to_owned(),
        Vec::new(),
    )
    .expect("scenario");
    let starter = &data["ladder"]["starter"];
    let limit = raw(&starter["limit"]);
    let supports: Vec<i128> = starter["supports_below"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s.as_str().unwrap().parse().unwrap())
        .collect();
    let atr: Option<i128> = starter["atr"].as_str().map(|s| s.parse().unwrap());
    let mut seq = 0;
    let fact = EventId::new(format!("fact:kr-s1:{INSTRUMENT}:{AT}:0:ab")).expect("fact");
    let draft = starter_draft(
        &candidate,
        &envelope,
        &active,
        vec![fact],
        9,
        pit(AT),
        &mut seq,
    )
    .expect("the starter's prefix");
    let starters = [StarterDraft {
        draft,
        price: price(limit),
        price_quality: Quality::Healthy,
        price_at_ns: AT - NS,
        supports_below: supports,
        supports_absent: None,
        atr,
        grade: Some(StarterGrade::A),
        source_eligible: Some(true),
    }];
    let registry = CandidateRegistry::restore(vec![CandidateRecordWire {
        id: candidate,
        state: CandidateState::ScenarioReady,
        discovery_axis: DiscoveryAxis::Structural,
        created: pit(AT - DAY),
        revision: 6,
        observing_at_ns: Some(AT - DAY),
        scenario: Some(envelope),
        ready_at_ns: Some(AT - DAY),
        entry: Some(EntryState::Watch),
        last_step_at_ns: Some(AT - NS),
        decision: None,
        last_why_not: None,
        order: None,
        terminal: None,
    }])
    .expect("registry");
    let quote = PreflightQuote::new(
        price(limit - 10),
        price(limit),
        Qty::new(1_000, 0).unwrap(),
        Qty::new(1_000, 0).unwrap(),
        AT - NS,
        Quality::Healthy,
    )
    .expect("quote");
    let market = PlanMarket {
        instruments: BTreeMap::from([(
            INSTRUMENT.to_owned(),
            InstrumentFacts {
                market: MarketId::Kr,
                session: Some(SessionState::Regular),
                last_market_event_ns: Some(AT - NS),
                quote: Some(quote),
                adv_turnover: None,
                sector: None,
                family: Some(Family::F02BreakoutContinuation),
                hidden_gem_grade: None,
                sizing: SizingContext::default(),
                macro_window: MacroDial::Inactive,
                session_after_lead: Some(SessionState::Regular),
                pre_open_orders: false,
                price_band: Err(crate::composition::plan::NO_REFERENCE_CLOSE),
                broker_band: None,
                zones: Err("NO_CONFLUENCE_FACT"),
                zones_as_of_ns: None,
            },
        )]),
        held_sectors: BTreeMap::new(),
        rebuy: BTreeMap::new(),
        cooldown: BTreeMap::new(),
        junk: BTreeMap::new(),
    };
    let account = PlanAccount {
        account: AccountKey::new(ACCOUNT, MarketId::Kr).expect("account"),
        snapshot: AccountSnapshot::new(
            AccountId::new(ACCOUNT).expect("account id"),
            7,
            Money::new(nav, 0).unwrap(),
            Money::new(0, 0).unwrap(),
            Vec::new(),
        )
        .expect("snapshot"),
        kill: KillView::Absent,
        kill_scopes: Default::default(),
        paused: false,
        clock_blocks_new_risk: false,
        draining: false,
        occupied_instruments: BTreeSet::new(),
        registered_intents: BTreeSet::new(),
        capital_base_evidence: Vec::new(),
    };
    let policy = PlanPolicy::v1(
        FeeSchedule::Kr(KrCostModel::default_2026().expect("KR fees")),
        60 * NS,
    )
    .expect("policy");
    // The gate table's inputs: the same quote, market event, broker truth and a clear A11 window
    // in the feature layer's shape (`plan::GateInput`).
    let judgment = crate::composition::plan::Judgment::boot().expect("the shipped tables boot");
    let mut sources = stock_features::Sources::default();
    sources.set_quote_max_age_ns(policy.quote_max_age_ns);
    sources.set_broker_truth([(
        MarketId::Kr,
        INSTRUMENT.to_owned(),
        stock_features::TruthStamp {
            state: "MATCHED".to_owned(),
            observed_ns: AT - NS,
            valid_until_ns: AT + 60 * NS,
        },
    )]);
    sources.set_quote(
        MarketId::Kr,
        INSTRUMENT,
        stock_features::QuoteObservation {
            quality: quote.quality(),
            as_of_ns: quote.as_of_ns(),
        },
    );
    sources.set_market_event(MarketId::Kr, INSTRUMENT, AT - NS);
    sources.set_sessions(
        MarketId::Kr,
        vec![(AT - 3 * DAY, AT - 3 * DAY + NS), (AT - NS, AT + NS)],
    );
    let date = stock_data::calendar::session::local_datetime(
        AT,
        stock_data::calendar::session::market_tz(MarketId::Kr),
    )
    .date_naive();
    sources.set_disclosures(
        MarketId::Kr,
        INSTRUMENT,
        stock_features::DisclosureSource {
            feed: stock_features::DisclosureFeed::Snapshot {
                id: "KR/fixture".to_owned(),
                feed: stock_strategy::accumulate::Input::Present(
                    stock_strategy::accumulate::Feed {
                        complete_from: date
                            .checked_sub_days(chrono::Days::new(400))
                            .expect("a date"),
                        complete_through: date,
                        records: Vec::new(),
                        quality: Quality::Healthy,
                    },
                ),
            },
            polled: Vec::new(),
        },
    );
    plan_starters(
        &StarterInput {
            starters: &starters,
            candidates: &registry,
            active: &active,
            account: &account,
            market: &market,
            policy: &policy,
            mode: ExecutionMode::Shadow,
            at: pit(AT),
            frame_budget: 64,
            started: &BTreeSet::new(),
            setup: SetupCapital::none(),
        },
        &crate::composition::plan::GateInput {
            judgment: &judgment,
            sources: &sources,
            holds: None,
        },
        &mut seq,
    )
    .expect("the starters plan")
}

fn rows_of<'v>(data: &'v Value, leg: &str) -> Vec<&'v Value> {
    data["ladder"]["rows"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r["leg"] == leg)
        .collect()
}

/// 1.3.0: the §4-1 plan on the screen is the runner's starter plan, share for
/// share, at the reference account — with legs (X frozen under the base:
/// starter, main and two legs, weights 3:2:2:2) and without (today's X at
/// the 9,950 zone: no leg fits between X and the starter — §4-1 / STR-27 M6:
/// the starter a third, the main entry at the trigger two thirds, never the
/// whole 1R at once).
#[test]
fn the_x_model_plan_is_the_runners_starter_plan() {
    let with_legs = screen(S04_130, Some((Some(FROZEN_X), FROZEN_H)));
    assert_eq!(
        with_legs["ladder"]["x_plan"]["tranches"], 4,
        "{:#}",
        with_legs["ladder"]
    );
    assert_x_parity(&with_legs);
    let alone = screen(S04_130, None);
    assert_eq!(
        alone["ladder"]["x_plan"]["tranches"], 2,
        "{:#}",
        alone["ladder"]
    );
    let shares: Vec<&str> = alone["ladder"]["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["share"].as_str().unwrap())
        .collect();
    assert_eq!(shares, ["33.3%", "66.7%"], "{:#}", alone["ladder"]);
    // Spread over the main entry, the plan no longer meets the notional cap
    // (the whole 1R at the starter did).
    assert_eq!(alone["ladder"]["x_plan"]["notional_capped"], false);
    assert_x_parity(&alone);
}

fn assert_x_parity(data: &Value) {
    assert_x_parity_of(S04_130, data);
}

/// S04 1.3.0 re-pinned to `SWING_INVALIDATION_LADDER_V2` (FIX-1025 H2).
fn s04_130_v2() -> String {
    let v2 = S04_130.replace("\r\n", "\n").replacen(
        r#"tranche_policy_ref = "SWING_INVALIDATION_LADDER_V1""#,
        r#"tranche_policy_ref = "SWING_INVALIDATION_LADDER_V2""#,
        1,
    );
    assert!(
        v2.contains(r#"tranche_policy_ref = "SWING_INVALIDATION_LADDER_V2""#),
        "the tranche pin must really be replaced"
    );
    v2
}

/// FIX-1025 H2 on the desk: a V2-pinned package is planned on the V2 geometry through the same
/// kernel call the runner makes — the screen's starter, main and legs are the runner's share for
/// share, the plan is not V1's, and the share rule says V2's.
#[test]
fn a_v2_pinned_x_plan_is_the_runners_v2_plan() {
    let v2 = s04_130_v2();
    let PlanModel::XModel(rules) = plan_model(&ir(&v2)) else {
        panic!("1.3.0 on V2 is still the X model");
    };
    assert_eq!(rules.geometry, LadderGeometry::V2);
    let froze = Some((Some(FROZEN_X), FROZEN_H));
    let on_v2 = screen(&v2, froze);
    assert_eq!(
        on_v2["ladder"]["refusal"],
        Value::Null,
        "{:#}",
        on_v2["ladder"]
    );
    assert_eq!(on_v2["ladder"]["share_rule"], X_SHARE_RULE_V2);
    assert_x_parity_of(&v2, &on_v2);
    let on_v1 = screen(S04_130, froze);
    assert_eq!(on_v1["ladder"]["share_rule"], X_SHARE_RULE);
    let rungs = |data: &Value| -> Vec<(String, String, i64)> {
        data["ladder"]["rows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| {
                (
                    r["leg"].as_str().unwrap_or_default().to_owned(),
                    r["price"].to_string(),
                    r["qty_ref"].as_i64().unwrap_or_default(),
                )
            })
            .collect()
    };
    assert_ne!(
        rungs(&on_v2),
        rungs(&on_v1),
        "V2 must not plan V1's ladder: {:#}",
        on_v2["ladder"]
    );
}

fn assert_x_parity_of(source: &str, data: &Value) {
    let nav = i64::try_from(REFERENCE_NAV).unwrap();
    let batch = runner_plan(source, "1.3.0", data, nav);
    let [grant] = batch.grants.as_slice() else {
        panic!("one grant: {:?}", batch.skipped);
    };
    let intent = &grant.plan.intents[0];
    let starter = rows_of(data, "STARTER")[0];
    assert_eq!(
        intent.limit().map(|p| p.raw()),
        Some(raw(&data["ladder"]["starter"]["limit"]))
    );
    assert_eq!(intent.qty().raw(), starter["qty_ref"].as_i64().unwrap());
    // The main entry and the legs, price and shares.
    let runner_rungs: Vec<(RungKind, i64, i64)> = grant
        .starter
        .rungs
        .iter()
        .map(|r| (r.kind, r.price.raw(), r.qty.raw()))
        .collect();
    let mut screen_rungs: Vec<(RungKind, i64, i64)> = Vec::new();
    for r in rows_of(data, "MAIN") {
        screen_rungs.push((
            RungKind::Main,
            raw(&r["price_to"]),
            r["qty_ref"].as_i64().unwrap(),
        ));
    }
    for leg in ["LEG2", "LEG3"] {
        for r in rows_of(data, leg) {
            screen_rungs.push((
                RungKind::Ladder,
                raw(&r["price"]),
                r["qty_ref"].as_i64().unwrap(),
            ));
        }
    }
    assert_eq!(runner_rungs, screen_rungs, "{:#}", data["ladder"]);
    // 1R and the plan's sums, on the CAPITAL_DECISION link.
    let plan = &data["ladder"]["x_plan"];
    assert_eq!(grant.starter.budget_1r.raw(), raw(&plan["budget_1r"]));
    let capital = batch
        .links
        .iter()
        .find(|l| l.item.kind() == StepKind::CapitalDecision)
        .expect("the capital decision");
    let numbers: BTreeMap<&str, i128> = capital
        .item
        .numeric()
        .iter()
        .map(|n| (n.label(), n.raw()))
        .collect();
    assert_eq!(
        numbers["x_line"],
        i128::from(raw(&data["invalidation_model"]["x"]))
    );
    assert_eq!(
        numbers["planned_qty"],
        i128::from(plan["planned_qty"].as_i64().unwrap())
    );
    assert_eq!(
        numbers["planned_notional"],
        i128::from(raw(&plan["planned_notional"]))
    );
    assert_eq!(
        numbers["planned_risk"],
        i128::from(raw(&plan["planned_risk"]))
    );
}

/// 1.3.0: a hard stop past the anchor's 8 % cap — 정민님 2026-11-03: no refusal on either side
/// (`STOP_TOO_WIDE` before). The runner plans the starter on its 1R and records `stop_over_cap` on
/// its capital link; the screen plans on the same inputs and flags it by the same comparison.
/// Within the cap neither records anything.
#[test]
fn the_x_model_width_record_is_the_runners() {
    let mut data = screen(S04_130, Some((Some(FROZEN_X), FROZEN_H)));
    let trigger = raw(&data["wait"]["trigger"]);
    let x = raw(&data["invalidation_model"]["x"]);
    // The widest H the 8 % cap passes — ceil(0.92 × trigger) up to the KRX
    // tick (10 at this price) — and one tick under it.
    let widest =
        ((trigger * 92).div_euclid(100) + i64::from((trigger * 92) % 100 != 0) + 9) / 10 * 10;
    let rules = match plan_model(&ir(S04_130)) {
        PlanModel::XModel(rules) => rules,
        _ => unreachable!(),
    };
    for (h, over) in [(widest, false), (widest - 10, true)] {
        assert!(h < x);
        assert_eq!(
            x_too_wide(price(trigger), price(h), rules.width_cap_ppm),
            over
        );
        data["stop"]["price"] = json!(h.to_string());
        let batch = runner_plan(S04_130, "1.3.0", &data, 20_000_000);
        let screen = x_plan(&XPlanInput {
            market: MarketId::Kr,
            trigger: price(trigger),
            hard_stop: price(h),
            x: Some(price(x)),
            starter_limit: price(raw(&data["ladder"]["starter"]["limit"])),
            main_limit: chase_limit(price(trigger), 300, MarketId::Kr),
            target: None,
            supports_below: &[],
            atr: None,
            rules,
            risk_ppm: 5_000,
            nav: 20_000_000,
            order_cap: None,
        });
        let screen = screen.unwrap_or_else(|refusal| panic!("h {h}: {refusal:?}"));
        let [grant] = batch.grants.as_slice() else {
            panic!("h {h}: one grant: {:?}", batch.skipped);
        };
        assert_eq!(
            i128::from(grant.starter.budget_1r.raw()),
            screen.budget_1r,
            "the whole 1R on both sides"
        );
        let capital = batch
            .links
            .iter()
            .find(|l| l.item.kind() == StepKind::CapitalDecision)
            .expect("the capital decision");
        let recorded = capital
            .item
            .numeric()
            .iter()
            .any(|n| n.label() == "stop_over_cap" && n.raw() == 1);
        assert_eq!(recorded, over, "h {h}");
    }
}

/// 1.1.0: the starter ladder on the screen is the runner's — the starter
/// limit, the main entry's limit and every leg's price (the screen plans the
/// unit ladder, so shares are the §5-2 rule, not an account's) on the stop
/// the runner froze under the base; and on today's stop, where no second
/// and third leg fit above it, both refuse the starter
/// `LADDER_LEGS_UNPLACEABLE`.
#[test]
fn the_starter_ladder_plan_is_the_runners_starter_ladder() {
    let refused = screen(S04_110, None);
    assert_eq!(
        refused["ladder"]["refusal"]["code"], "LADDER_LEGS_UNPLACEABLE",
        "{:#}",
        refused["ladder"]
    );
    let batch = runner_plan(S04_110, "1.1.0", &refused, 20_000_000);
    let [skip] = batch.skipped.as_slice() else {
        panic!("one skip: {:?}", batch.grants);
    };
    assert!(
        skip.detail.contains("LADDER_LEGS_UNPLACEABLE"),
        "{}",
        skip.detail
    );
    let data = screen(S04_110, Some((None, RUNNER_STOP)));
    assert_eq!(data["ladder"]["model"], "STARTER_LADDER");
    assert_eq!(data["ladder"]["refusal"], Value::Null);
    let batch = runner_plan(S04_110, "1.1.0", &data, 20_000_000);
    let [grant] = batch.grants.as_slice() else {
        panic!("one grant: {:?}", batch.skipped);
    };
    assert_eq!(
        grant.plan.intents[0].limit().map(|p| p.raw()),
        Some(raw(&data["ladder"]["starter"]["limit"]))
    );
    let runner_prices: Vec<(RungKind, i64)> = grant
        .starter
        .rungs
        .iter()
        .map(|r| (r.kind, r.price.raw()))
        .collect();
    let mut screen_prices: Vec<(RungKind, i64)> = rows_of(&data, "MAIN")
        .iter()
        .map(|r| (RungKind::Main, raw(&r["price_to"])))
        .collect();
    for leg in ["LEG2", "LEG3"] {
        for r in rows_of(&data, leg) {
            screen_prices.push((RungKind::Ladder, raw(&r["price"])));
        }
    }
    assert!(screen_prices.len() >= 2, "{:#}", data["ladder"]);
    assert_eq!(runner_prices, screen_prices, "{:#}", data["ladder"]);
}
