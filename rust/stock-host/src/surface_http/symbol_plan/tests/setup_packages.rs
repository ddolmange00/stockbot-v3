//! Review G-01 (2026-10-13): the deployed set's packages all pin
//! `SETUP_SCENARIO_FACTORY_V1`, so the plan (`ui.symbol_plan.v1`) and the
//! scenario route (`ui.scenario_request.v1`, through `scenario::answer_over`)
//! must show the runner's own scenario — E · X · H, expiry, package, scope —
//! read across every scenario package of the active set, and, without one,
//! say why from the runner's facts. Never a recomputed (or a refused)
//! breakout scenario in a setup package's name.
//!
//! Assertion tests (no golden): (a) one setup package with a runner
//! candidate, (b) two packages with candidates — the scenario on the second
//! member, (c) no runner scenario (no candidate · a closed one · one still
//! observing · the runner unreadable · not read), and the factory gate of
//! `scenario::evaluate` itself.

use std::collections::BTreeMap;

use stock_strategy::ir::RuntimeState;
use stock_strategy::registry::store::{ActiveMember, ActiveSet};
use stock_strategy::{compile_and_lower, load_spkg};

use super::*;

const S04_151: &str =
    include_str!("../../../../../../strategies/packages/S04_SWING_BREAKOUT/1.5.1/strategy.toml");
const S10_101: &str =
    include_str!("../../../../../../strategies/packages/S10_WYCKOFF_SPRING/1.0.1/strategy.toml");

const S12_170: &str = include_str!(
    "../../../../../../strategies/packages/S12_STRUCTURE_PULLBACK/1.7.0/strategy.toml"
);

const S04_ID: &str = "S04_SWING_BREAKOUT";
const S10_ID: &str = "S10_WYCKOFF_SPRING";
const S04_SCOPE: &str = "D1_SETUP_A2_BOX_BREAKOUT_T2";
const S10_SCOPE: &str = "D1_SETUP_E1_SPRING_T3";
/// 2026-09-25 (Fri) 15:30 KST + 5 trading days.
const EXPIRY: &str = "2026-10-02T06:30:00.000000Z";
/// Sooner than [`EXPIRY`] — first in the runner's order.
const EXPIRY_SOONER: &str = "2026-09-30T06:30:00.000000Z";

/// `source` compiled and re-verified the way activation does.
fn verified(source: &str) -> stock_strategy::VerifiedPackage {
    let source = source.replace("\r\n", "\n");
    let ctx = crate::packages::context(1_758_400_000_000_000_000).expect("context");
    let (_, artifacts) = compile_and_lower(&source, &ctx).expect("the package compiles");
    load_spkg(&artifacts.spkg_pb, &ctx).expect("the artifact proves its source")
}

/// The runner's active set of `sources`, every member active.
fn active(sources: &[&str]) -> ActiveSet {
    let members = sources
        .iter()
        .map(|source| {
            let verified = verified(source);
            (
                verified.compiled.frozen.ir.identity.strategy_id.clone(),
                ActiveMember {
                    package_id: verified.compiled.package_hash.clone(),
                    runtime_state: RuntimeState::Active,
                    verified,
                },
            )
        })
        .collect();
    ActiveSet {
        revision: 1,
        held: Default::default(),
        members,
    }
}

/// `ui.runtime_instrument.v1` `data` as `bot::read_detailed` publishes it:
/// the runner read, the instrument tracked, its open and closed rows.
fn runtime_data(open: Vec<Value>, closed: Vec<Value>) -> Value {
    json!({
        "runtime_source": {"status": "READY", "blank_reason": null},
        "tracked": true, "tracked_blank_reason": null,
        "open": open,
        "closed": closed,
    })
}

/// A setup candidate row (`runtime::candidate_row`), with the scenario the
/// runner froze — `(E, X, H, expiry)` — or none yet.
fn setup_row(
    strategy: &str,
    version: &str,
    scope: &str,
    state: &str,
    scenario: Option<(&str, &str, &str, &str)>,
) -> Value {
    json!({
        "candidate_id": format!("KRX:000001:{strategy}:{scope}:1"),
        "instrument_id": "KRX:000001",
        "strategy_id": strategy,
        "strategy_version": version,
        "structural_scope": scope,
        "horizon": "DAYS",
        "state": state,
        "entry_state": if scenario.is_some() { json!("WATCH") } else { Value::Null },
        "last_why_not": null,
        "family": null,
        "scenario": scenario.map(|(entry, x, h, expiry)| json!({
            "scenario_id": format!("{strategy}:{scope}:1"),
            "revision": 1,
            "entry": entry,
            "stop": h,
            "target": null,
            "structure_floor": x,
            "wait_label": "BREAKOUT_WAIT",
            "expiry_at": expiry,
            "invalidation": [
                {"kind": "PRICE_STOP", "spec": "invalidation_line_close_break"},
                {"kind": "PRICE_STOP", "spec": "hard_stop_intraday_touch"},
            ],
        })),
        "terminal_reason": null,
        "ended_at": null,
    })
}

/// The plan of `ir` (`strategy_id`) over the breakout bars, for `runner`.
fn plan(strategy_id: &str, ir: &NormalizedStrategyIr, runner: &RunnerView) -> Value {
    let cal = calendar(MarketId::Kr);
    let d1 = bars(&breakout_path(1), MarketId::Kr, 0, WICK);
    compose(&PlanInput {
        market: MarketId::Kr,
        strategy_id,
        ir,
        d1: &d1,
        w1: &[],
        calendar: &cal,
        now_ns: at_ns("2026-09-25", 9),
        runner,
        market_edge: &Ok(None),
        active_version: None,
    })
}

/// The scenario route's `data` over the breakout bars for `set` and `runner`.
fn route(set: &ActiveSet, runner: Option<&RunnerView>) -> Value {
    let cal = calendar(MarketId::Kr);
    let d1 = bars(&breakout_path(1), MarketId::Kr, 0, WICK);
    scenario::answer_over(
        &identity(MarketId::Kr, "000001", Some(true)),
        set,
        MarketId::Kr,
        &d1,
        &[],
        &cal,
        at_ns("2026-09-25", 9),
        runner,
    )
}

fn summary_texts(data: &Value) -> Vec<String> {
    data["summary"]
        .as_array()
        .unwrap()
        .iter()
        .map(|line| line["text"].as_str().unwrap().to_string())
        .collect()
}

/// The request-time evaluation of a setup package keeps the bars' facts
/// (detectors, the live detection, levels) and builds no breakout scenario:
/// `SCENARIO_NOT_RECOMPUTED`, never the factory's `UNSUPPORTED_SCENARIO_FACTORY`
/// refusal, nor S04's "no detection" sentence.
#[test]
fn a_setup_package_is_not_recomputed_and_keeps_the_daily_facts() {
    let ir = ir(S04_151);
    assert!(!scenario::recomputes(&ir));
    assert!(scenario::recomputes(&ir_of_breakout()));
    let cal = calendar(MarketId::Kr);
    let d1 = bars(&breakout_path(1), MarketId::Kr, 0, WICK);
    let out = scenario::evaluate(&Evaluation {
        market: MarketId::Kr,
        ir: &ir,
        d1: &d1,
        w1: &[],
        calendar: &cal,
        now_ns: at_ns("2026-09-25", 9),
    });
    assert_eq!(out["status"], "NO_SCENARIO", "{out:#}");
    assert_eq!(out["verdict"]["code"], scenario::SCENARIO_NOT_RECOMPUTED);
    assert_eq!(out["scenario"], Value::Null);
    assert_eq!(out["detectors"].as_array().unwrap().len(), 2);
    assert!(out["detection"].is_object(), "{out:#}");
    assert!(out["levels"].is_object());
    assert_eq!(out["sizing"]["chase_cap_bp"], Value::Null);
    let reason = out["verdict"]["reason"].as_str().unwrap();
    assert!(reason.contains("S04_SWING_BREAKOUT 1.5.1"), "{reason}");
    assert!(!reason.contains("거부"), "{reason}");
}

/// The breakout factory package the recomputation stays for (S04 1.3.0).
fn ir_of_breakout() -> NormalizedStrategyIr {
    ir(S04_130)
}

/// (a) One setup package, the runner's candidate with a scenario: the plan is
/// that scenario — E, X, H, expiry as the runner froze them — with no chase
/// band, no recomputed ladder and no refusal; the scenario route answers the
/// same record (`RUNNER_SCENARIO`) with the package and scope.
/// OVERHAUL-1103 O-27: S12 1.7.0 judges the X close break in KR only — the plan of a KR candidate
/// states the close break as before; a US one's invalidation list says 무효선 없음 — 손절선만(미장)
/// on the close-break row (no price, not the runner's judgement), its §4-1 block has no
/// EXIT_BY_AVG exits and says the hard stop alone. The hard stop row stays.
#[test]
fn a_us_candidate_of_a_kr_only_close_break_has_no_invalidation_line() {
    let ir = ir(S12_170);
    let scope = "D1_SETUP_C7_FIB_618_RETRACE_T4";
    for (market, scale, prices, judged) in [
        (MarketId::Kr, 0, ("10000", "9550", "9480"), true),
        (MarketId::Us, 2, ("100.00", "95.50", "94.80"), false),
    ] {
        let row = setup_row(
            "S12_STRUCTURE_PULLBACK",
            "1.7.0",
            scope,
            "SCENARIO_READY",
            Some((prices.0, prices.1, prices.2, EXPIRY)),
        );
        let data = runtime_data(vec![row], Vec::new());
        let runner = RunnerView::from_read(&data, &BTreeMap::new(), &["S12_STRUCTURE_PULLBACK"]);
        let cal = calendar(market);
        let d1 = bars(&breakout_path(1), market, scale, WICK);
        let out = compose(&PlanInput {
            market,
            strategy_id: "S12_STRUCTURE_PULLBACK",
            ir: &ir,
            d1: &d1,
            w1: &[],
            calendar: &cal,
            now_ns: at_ns("2026-09-25", 9),
            runner: &runner,
            market_edge: &Ok(None),
            active_version: None,
        });
        let model = &out["invalidation_model"];
        assert_eq!(model["close_break"], judged, "{market:?}: {model:#}");
        let close = out["invalidation"]
            .as_array()
            .expect("the invalidation list")
            .iter()
            .find(|i| i["spec"] == "invalidation_line_close_break")
            .expect("the close-break row");
        let stop = out["invalidation"]
            .as_array()
            .expect("the invalidation list")
            .iter()
            .find(|i| i["spec"] == "hard_stop_intraday_touch")
            .expect("the hard stop row");
        assert_eq!(stop["evaluated_by_runner"], true, "{market:?}");
        if judged {
            assert_ne!(close["text"], NO_CLOSE_BREAK, "{market:?}");
            assert_eq!(model["exits"].as_array().map(Vec::len), Some(2));
        } else {
            assert_eq!(close["text"], NO_CLOSE_BREAK);
            assert_eq!(close["evaluated_by_runner"], false);
            assert_eq!(close["price"], Value::Null);
            assert_eq!(close["price_blank_reason"]["code"], "NOT_APPLICABLE");
            assert_eq!(model["exits"], json!([]));
            assert!(
                model["text"]
                    .as_str()
                    .is_some_and(|text| text.starts_with(NO_CLOSE_BREAK)),
                "{model:#}"
            );
        }
    }
}

#[test]
fn a_setup_factory_candidate_is_the_runners_scenario() {
    let ir = ir(S04_151);
    let row = setup_row(
        S04_ID,
        "1.5.1",
        S04_SCOPE,
        "SCENARIO_READY",
        Some(("10000", "9550", "9480", EXPIRY)),
    );
    let data = runtime_data(vec![row], Vec::new());
    let runner = RunnerView::from_read(&data, &BTreeMap::new(), &[S04_ID]);
    assert_eq!(runner.strategy_id(), Some(S04_ID));
    assert!(runner.scenario().is_some());

    let out = plan(S04_ID, &ir, &runner);
    assert_eq!(out["status"], "PLAN", "{out:#}");
    assert_eq!(out["status_reason"]["code"], Value::Null);
    assert_eq!(out["basis"]["coordinates"], "RUNNER_CANDIDATE");
    assert_eq!(out["now"]["scenario"]["source"], "RUNNER_CANDIDATE");
    assert_eq!(out["now"]["scenario"]["code"], RUNNER_SCENARIO);
    assert_eq!(out["now"]["scenario"]["state"], "BELOW_TRIGGER");
    assert_eq!(out["wait"]["trigger"], "10000");
    assert_eq!(out["wait"]["chase_limit"], Value::Null);
    assert_eq!(out["wait"]["arm_price"], Value::Null);
    assert_eq!(out["stop"]["price"], "9480");
    assert_eq!(out["stop"]["basis"], "HARD_STOP");
    assert_eq!(out["invalidation_model"]["x"], "9550");
    assert_eq!(
        out["invalidation_model"]["x_source"],
        "RUNNER_STRUCTURE_FLOOR"
    );
    assert_eq!(out["expiry"]["at"], EXPIRY);
    assert_eq!(out["ladder"]["model"], SETUP_LADDER);
    assert_eq!(out["ladder"]["rows"], json!([]));
    assert!(out["ladder"]["blank_reason"].is_string());
    assert_eq!(out["package"]["plan_model"], SETUP_LADDER);
    assert_eq!(out["package"]["strategy_id"], S04_ID);
    assert_eq!(out["package"]["version"], "1.5.1");
    let candidates = out["now"]["runner"]["candidates"].as_array().unwrap();
    assert_eq!(candidates.len(), 1);
    assert_eq!(candidates[0]["structural_scope"], S04_SCOPE);
    assert_eq!(candidates[0]["scenario"]["structure_floor"], "9550");
    assert_eq!(candidates[0]["scenario"]["expired"], false);
    // FIX-1025 gaps sweep: the setup ladder's cell says why on itself, no gaps note.
    assert!(
        out["ladder"]["blank_reason"].is_string(),
        "{}",
        out["ladder"]
    );
    assert!(
        !out["gaps"]
            .as_array()
            .unwrap()
            .iter()
            .any(|g| g["field"] == "ladder")
    );
    // FIX-1025 C2: only a `SETUP_V2` package grades its entries (`plan.rs` `ungraded`); 1.5.1's
    // factory is the first setup factory, so with no card the runner refuses nothing for it.
    let grade_codes: Vec<&str> = out["against"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|a| a["code"].as_str())
        .filter(|code| code.contains("GRADE_"))
        .collect();
    assert!(grade_codes.is_empty(), "{}", out["against"]);
    let summary = summary_texts(&out);
    assert!(
        summary[0].starts_with("지금: 러너 셋업 시나리오 대기"),
        "{summary:?}"
    );
    // G1: the package's id and version are their own fields, never in the sentence.
    assert!(!summary[0].contains("S04_SWING_BREAKOUT"), "{summary:?}");
    assert_eq!(out["package"]["strategy_id"], "S04_SWING_BREAKOUT");
    assert_eq!(out["package"]["version"], "1.5.1");
    for text in &summary {
        assert!(!text.contains("거부"), "{text}");
        assert!(!text.contains("돌파 대기"), "{text}");
        assert!(!text.contains("추격 상한"), "{text}");
    }
    assert_sentences(&out);

    let set = active(&[S04_151]);
    let answer = route(&set, Some(&runner));
    assert_eq!(answer["status"], "SCENARIO", "{answer:#}");
    assert_eq!(answer["verdict"]["code"], RUNNER_SCENARIO);
    let s = &answer["scenario"];
    assert_eq!(s["kind"], RUNNER_SCENARIO);
    assert_eq!(s["entry"], "10000");
    assert_eq!(s["floor"], "9550");
    assert_eq!(s["stop"], "9480");
    assert_eq!(s["stop_basis"], "HARD_STOP");
    assert_eq!(s["structural_scope"], S04_SCOPE);
    assert_eq!(s["strategy_version"], "1.5.1");
    assert_eq!(s["expiry_at"], EXPIRY);
    assert_eq!(s["expired"], false);
    assert_eq!(s["state"], "BELOW_TRIGGER");
    assert_eq!(s["risk_per_share"], "520");
    assert_eq!(s["stop_width_bp"], 520);
    assert_eq!(s["entry_distance_bp"], 40);
    assert_eq!(s["take_profit"]["tp1"], Value::Null);
    assert_eq!(answer["gates"], json!([]));
    assert_eq!(answer["package"]["strategy_id"], S04_ID);
    assert_eq!(answer["package"]["selection"], scenario::SELECTED_BY_RUNNER);
    assert_eq!(answer["package"]["pinned_version"], "1.5.1");
    assert_eq!(
        answer["package"]["scenario_factory"],
        "SETUP_SCENARIO_FACTORY_V1@1.0.0"
    );
    assert_eq!(
        answer["runner_scenarios"]["verdict"]["code"],
        RUNNER_SCENARIO
    );
    assert_eq!(
        answer["runner_scenarios"]["candidates"][0]["scenario"]["stop"],
        "9480"
    );
    // The bars' daily facts ride along.
    assert_eq!(answer["detectors"].as_array().unwrap().len(), 2);
    assert_eq!(answer["read_only"]["bot_candidate"], false);
}

/// (b) Two scenario packages with candidates: the second member's (S10)
/// carries the scenario, the first member's (S04) is still observing. Both
/// answers take the S10 scenario and its package — never `.first()` of the
/// set — and list both candidates.
#[test]
fn two_packages_with_candidates_are_both_read() {
    let s10 = ir(S10_101);
    let observing = setup_row(S04_ID, "1.5.1", S04_SCOPE, "OBSERVING", None);
    let ready = setup_row(
        S10_ID,
        "1.0.1",
        S10_SCOPE,
        "SCENARIO_READY",
        Some(("9900", "9500", "9430", EXPIRY_SOONER)),
    );
    // The runner's order: the scenario (expiry soonest) first, then the row
    // without one.
    let data = runtime_data(vec![ready, observing], Vec::new());
    let runner = RunnerView::from_read(&data, &BTreeMap::new(), &[S04_ID, S10_ID]);
    assert_eq!(runner.strategy_id(), Some(S10_ID));
    assert_eq!(runner.candidates.as_ref().map(Vec::len), Some(2));

    let set = active(&[S04_151, S10_101]);
    let packages = scenario::scenario_packages(&set);
    assert_eq!(packages.len(), 2);
    assert_eq!(packages[0].0, S04_ID, "BTreeMap order: S04 first");
    let (selection, chosen) =
        scenario::select_package(&packages, runner.strategy_id()).expect("a package");
    assert_eq!(selection, scenario::SELECTED_BY_RUNNER);
    assert_eq!(chosen.0, S10_ID);

    let answer = route(&set, Some(&runner));
    assert_eq!(answer["status"], "SCENARIO", "{answer:#}");
    assert_eq!(answer["package"]["strategy_id"], S10_ID);
    assert_eq!(answer["package"]["others"], 1);
    assert_eq!(answer["scenario"]["entry"], "9900");
    assert_eq!(answer["scenario"]["floor"], "9500");
    assert_eq!(answer["scenario"]["stop"], "9430");
    assert_eq!(answer["scenario"]["structural_scope"], S10_SCOPE);
    assert_eq!(answer["scenario"]["state"], "AT_OR_ABOVE_TRIGGER");
    let listed = answer["runner_scenarios"]["candidates"].as_array().unwrap();
    assert_eq!(listed.len(), 2);
    assert_eq!(listed[0]["strategy_id"], S10_ID);
    assert_eq!(listed[1]["strategy_id"], S04_ID);
    assert_eq!(listed[1]["scenario"], Value::Null);
    let considered = answer["package"]["scenario_packages"].as_array().unwrap();
    assert_eq!(considered.len(), 2);
    assert!(
        considered
            .iter()
            .all(|p| p["recomputed_on_request"] == false)
    );

    let out = plan(S10_ID, &s10, &runner);
    assert_eq!(out["status"], "PLAN", "{out:#}");
    assert_eq!(out["basis"]["coordinates"], "RUNNER_CANDIDATE");
    assert_eq!(out["package"]["strategy_id"], S10_ID);
    assert_eq!(out["wait"]["trigger"], "9900");
    assert_eq!(out["stop"]["price"], "9430");
    assert_eq!(
        out["now"]["runner"]["candidates"].as_array().unwrap().len(),
        2
    );
    // The account line and the summary agree: the runner holds candidates.
    assert_eq!(
        out["basis"]["account"]["text"],
        "러너 후보 있음 — 이 계획의 수량은 참조 계좌의 것, 러너 실계좌 수량은 '러너 게이트 지금'"
    );
    assert!(summary_texts(&out)[0].contains("러너 후보 시나리오 준비"));
}

/// (c) No runner scenario: no candidate at all, a closed one, one still
/// observing, the runner unreadable, the runner not read. No scenario is
/// invented and the reason is the runner's.
#[test]
fn no_runner_scenario_says_why_from_the_runners_facts() {
    let ir = ir(S04_151);
    let set = active(&[S04_151]);
    let ids = [S04_ID];

    // No candidate.
    let none = RunnerView::from_read(
        &runtime_data(Vec::new(), Vec::new()),
        &BTreeMap::new(),
        &ids,
    );
    let out = plan(S04_ID, &ir, &none);
    assert_eq!(out["status"], "NO_PLAN", "{out:#}");
    assert_eq!(out["status_reason"]["code"], NO_RUNNER_CANDIDATE);
    assert_eq!(out["basis"]["coordinates"], Value::Null);
    assert_eq!(out["wait"]["trigger"], Value::Null);
    assert_eq!(out["stop"]["price"], Value::Null);
    assert_eq!(out["now"]["scenario"]["code"], NO_RUNNER_CANDIDATE);
    assert_eq!(out["now"]["runner"]["candidates"], json!([]));
    let summary = summary_texts(&out);
    assert!(
        summary[0].starts_with("지금: 러너 셋업 시나리오 없음"),
        "{summary:?}"
    );
    for text in &summary {
        assert!(!text.contains("거부"), "{text}");
        assert!(!text.contains("스윙 돌파"), "{text}");
    }
    assert_sentences(&out);
    let answer = route(&set, Some(&none));
    assert_eq!(answer["status"], "NO_SCENARIO", "{answer:#}");
    assert_eq!(answer["verdict"]["code"], NO_RUNNER_CANDIDATE);
    assert_eq!(answer["scenario"], Value::Null);
    assert_eq!(answer["package"]["selection"], scenario::SELECTED_FIRST);
    assert_eq!(answer["runner_scenarios"]["candidates"], json!([]));
    assert_eq!(answer["detectors"].as_array().unwrap().len(), 2);

    // The last candidate closed: its terminal reason.
    let mut closed = setup_row(S04_ID, "1.5.1", S04_SCOPE, "CLOSED", None);
    closed["terminal_reason"] = json!("STRUCTURE_LOST");
    closed["ended_at"] = json!("2026-09-24T06:30:00.000000Z");
    let ended = RunnerView::from_read(
        &runtime_data(Vec::new(), vec![closed]),
        &BTreeMap::new(),
        &ids,
    );
    let out = plan(S04_ID, &ir, &ended);
    assert_eq!(out["status"], "NO_PLAN");
    assert_eq!(out["status_reason"]["code"], RUNNER_CLOSED);
    // G1 (e2e5b7c4e): the terminal reason in the registry's words (candidate STRUCTURE_LOST
    // = "구조 이탈"), never the code.
    let reason = out["status_reason"]["reason"].as_str().unwrap();
    assert!(reason.contains("구조 이탈"), "{reason}");
    assert!(!reason.contains("STRUCTURE_LOST"), "{reason}");
    let answer = route(&set, Some(&ended));
    assert_eq!(answer["verdict"]["code"], RUNNER_CLOSED);

    // A candidate still observing: no scenario yet.
    let observing = RunnerView::from_read(
        &runtime_data(
            vec![setup_row(S04_ID, "1.5.1", S04_SCOPE, "OBSERVING", None)],
            Vec::new(),
        ),
        &BTreeMap::new(),
        &ids,
    );
    let out = plan(S04_ID, &ir, &observing);
    assert_eq!(out["status"], "NO_PLAN");
    assert_eq!(out["status_reason"]["code"], RUNNER_OBSERVING);
    assert_eq!(out["now"]["runner"]["state"], "OBSERVING");
    let answer = route(&set, Some(&observing));
    assert_eq!(answer["verdict"]["code"], RUNNER_OBSERVING);
    assert_eq!(answer["scenario"], Value::Null);

    // The runner unreadable: not ready, its reason.
    let unreadable = RunnerView::unavailable("UNREADABLE", "runtime.sqlite 를 열 수 없음".into());
    let out = plan(S04_ID, &ir, &unreadable);
    assert_eq!(out["status"], "NOT_READY", "{out:#}");
    assert_eq!(out["status_reason"]["code"], RUNNER_NOT_READY);
    assert_eq!(
        out["status_reason"]["reason"],
        "runtime.sqlite 를 열 수 없음"
    );
    let answer = route(&set, Some(&unreadable));
    assert_eq!(answer["status"], "NOT_READY");
    assert_eq!(answer["verdict"]["code"], RUNNER_NOT_READY);

    // The runner not read (the outlook): the setup package is not recomputed.
    let answer = route(&set, None);
    assert_eq!(answer["status"], "NO_SCENARIO");
    assert_eq!(answer["verdict"]["code"], scenario::SCENARIO_NOT_RECOMPUTED);
    assert_eq!(answer["runner_scenarios"]["status"], "NOT_READ");
    assert_eq!(answer["scenario"], Value::Null);

    // Another strategy's row (an accumulation candidate) is never the plan's.
    let acc = json!({"candidate_id": "X:ACC_HIDDEN_GEM:1", "strategy_id": "ACC_HIDDEN_GEM",
                     "state": "SCENARIO_READY", "scenario": {"entry": "1"}});
    let only_acc =
        RunnerView::from_read(&runtime_data(vec![acc], Vec::new()), &BTreeMap::new(), &ids);
    assert_eq!(only_acc.candidate, None);
    assert_eq!(only_acc.absent().1, NO_RUNNER_CANDIDATE);
}

// ── T1.4: the 1R rate is the runner's function (`plan::risk_rate_ppm`) ─────────────────────

/// `ir` with its risk budget swapped for `policy`, its tranche and loss policies kept (the V6
/// packages' switch, `tests/plan.rs` `on_tiers`).
fn on_budget(mut ir: NormalizedStrategyIr, policy: &str) -> NormalizedStrategyIr {
    let stock_domain::capital::CapitalPolicy::RiskBased {
        tranche_policy_ref,
        loss_definition_ref,
        ..
    } = &ir.capital_policy
    else {
        panic!("RISK_BASED");
    };
    let swapped = stock_domain::capital::CapitalPolicy::risk_based(
        policy,
        tranche_policy_ref,
        loss_definition_ref,
    )
    .expect("capital policy");
    ir.capital_policy = swapped;
    ir
}

/// b0's `SETUP_TYPE_RISK_TIERS_V1` (T1.4) on a setup package: the plan's `package.risk_rate` and
/// the scenario route's `sizing` read the runner's own rate on the runner candidate's pair — its
/// type's base at grade B, before the sector role — and with no candidate pair (or a scope the
/// package's rule does not own) state no rate, never T-I by default; the flat package keeps its
/// 50 bp; an unknown policy is `UNSUPPORTED_RISK_BUDGET` naming both known policies, in a reason
/// (the plan's sentence names none).
#[test]
fn the_setup_type_rate_is_the_runners_on_the_pair() {
    let flat = ir(S04_151);
    let tiers = on_budget(ir(S04_151), SETUP_TYPE_RISK_TIERS_V1);
    let expected = crate::composition::plan::risk_rate_ppm(&tiers, S04_SCOPE, MarketId::Kr)
        .expect("the tier policy has a rate on the pair");
    assert!([15_000, 12_500, 10_000].contains(&expected), "{expected}");
    let row = setup_row(
        S04_ID,
        "1.5.1",
        S04_SCOPE,
        "SCENARIO_READY",
        Some(("10000", "9550", "9480", EXPIRY)),
    );
    let runner = RunnerView::from_read(
        &runtime_data(vec![row], Vec::new()),
        &BTreeMap::new(),
        &[S04_ID],
    );
    let none = RunnerView::from_read(
        &runtime_data(Vec::new(), Vec::new()),
        &BTreeMap::new(),
        &[S04_ID],
    );
    let rate_of = |ir: &NormalizedStrategyIr, runner: &RunnerView| {
        plan(S04_ID, ir, runner)["package"]["risk_rate"].clone()
    };

    let on_flat = rate_of(&flat, &runner);
    assert_eq!(on_flat["policy_id"], "NAV_RISK_0P5PCT_V1");
    assert_eq!(on_flat["policy_kind"], "FLAT");
    assert_eq!(on_flat["rate_ppm"], 5_000);
    assert_eq!(on_flat["flat_bp"], 50);
    assert_eq!(on_flat["structural_scope"], Value::Null);
    assert_eq!(
        crate::surface_http::blank::reasonless_nulls(&on_flat),
        Vec::<String>::new()
    );

    let on_pair = rate_of(&tiers, &runner);
    assert_eq!(on_pair["policy_id"], SETUP_TYPE_RISK_TIERS_V1);
    assert_eq!(on_pair["policy_kind"], "SETUP_TYPE_TIERS");
    assert_eq!(on_pair["rate_ppm"], expected);
    assert_eq!(on_pair["rate_bp"], expected / 100);
    assert_eq!(on_pair["setup_risk_base_ppm"], expected);
    assert_eq!(on_pair["flat_bp"], Value::Null);
    assert_eq!(on_pair["structural_scope"], S04_SCOPE);
    assert_eq!(on_pair["basis"], RISK_RATE_BASIS);
    assert_eq!(on_pair["basis_label"], "기준(등급 B · 역할 전)");
    // The type is the planner's own judgement (`plan::risk_rate`), its base the rate.
    let found = crate::composition::plan::risk_rate(&tiers, S04_SCOPE, MarketId::Kr).unwrap();
    let setup_type = found.setup_type.expect("the tier policy states the type");
    assert_eq!(setup_type.base_ppm(), u32::try_from(expected).unwrap());
    assert_eq!(on_pair["setup_risk_type"], setup_type_words(setup_type).0);
    assert_eq!(
        on_pair["setup_risk_type_name"],
        setup_type_words(setup_type).1
    );
    assert_eq!(on_pair["setup_risk_type_label"], setup_type.label());
    assert_eq!(on_flat["setup_risk_type"], Value::Null);
    assert_eq!(
        on_flat["setup_risk_type_blank_reason"]["code"],
        "NOT_APPLICABLE"
    );
    assert_eq!(
        on_flat["setup_risk_type_blank_reason"]["text"],
        "평평 정책 — 유형 없음"
    );
    assert_eq!(
        on_pair["known_policies"],
        json!(["NAV_RISK_0P5PCT_V1", SETUP_TYPE_RISK_TIERS_V1])
    );
    assert_eq!(
        crate::surface_http::blank::reasonless_nulls(&on_pair),
        Vec::<String>::new()
    );

    let no_pair = rate_of(&tiers, &none);
    assert_eq!(no_pair["policy_id"], SETUP_TYPE_RISK_TIERS_V1);
    assert_eq!(no_pair["rate_ppm"], Value::Null);
    assert_eq!(
        no_pair["rate_ppm_blank_reason"]["input"],
        "러너 후보 structural_scope"
    );
    assert_eq!(
        crate::surface_http::blank::reasonless_nulls(&no_pair),
        Vec::<String>::new()
    );
    assert_eq!(
        risk_rate(&tiers, Some("D1_BREAKOUT"), MarketId::Kr),
        Err(RiskRateGap::PairUnknown(
            SETUP_TYPE_RISK_TIERS_V1.to_string()
        ))
    );

    let unknown = on_budget(ir(S04_151), "NAV_RISK_9PCT_V1");
    let gap = risk_rate(&unknown, Some(S04_SCOPE), MarketId::Kr).unwrap_err();
    assert_eq!(
        gap,
        RiskRateGap::Unsupported("NAV_RISK_9PCT_V1".to_string())
    );
    let block = risk_rate_json(&Err(gap.clone()));
    let why = block["rate_ppm_blank_reason"]["text"].as_str().unwrap();
    assert!(
        why.starts_with("UNSUPPORTED_RISK_BUDGET")
            && why.contains("NAV_RISK_0P5PCT_V1")
            && why.contains(SETUP_TYPE_RISK_TIERS_V1),
        "{why}"
    );
    let words = risk_gap_words(&gap);
    assert!(
        !words.contains("NAV_RISK") && !words.contains("SETUP_TYPE"),
        "{words}"
    );

    // The scenario route's sizing: the same rate on the runner candidate's pair, none without.
    let mut set = active(&[S04_151]);
    set.members
        .get_mut(S04_ID)
        .expect("member")
        .verified
        .compiled
        .frozen
        .ir
        .capital_policy = tiers.capital_policy.clone();
    let answer = route(&set, Some(&runner));
    let sizing = &answer["sizing"];
    assert_eq!(
        sizing["risk_budget_ref"], SETUP_TYPE_RISK_TIERS_V1,
        "{sizing:#}"
    );
    assert_eq!(sizing["risk_budget_bp"], expected / 100);
    assert_eq!(sizing["risk_rate"]["structural_scope"], S04_SCOPE);
    assert_eq!(sizing.get("risk_budget_bp_blank_reason"), None);
    let answer = route(&set, Some(&none));
    let sizing = &answer["sizing"];
    assert_eq!(sizing["risk_budget_ref"], SETUP_TYPE_RISK_TIERS_V1);
    assert_eq!(sizing["risk_budget_bp"], Value::Null);
    assert_eq!(
        sizing["risk_budget_bp_blank_reason"]["input"],
        "러너 후보 structural_scope"
    );
    let answer = route(&active(&[S04_151]), Some(&runner));
    assert_eq!(answer["sizing"]["risk_budget_bp"], 50);
    assert_eq!(answer["sizing"]["risk_rate"]["policy_kind"], "FLAT");
}

/// The §4-1 plan sizes its reference 1R on the runner's rate: S04 1.3.0 (a breakout package, no
/// setup pair — T-I) on the setup-type policy plans 3 × the flat package's 1R (150 bp ÷ 50 bp),
/// and the scenario route's breakout `sizing` states the same rate.
#[test]
fn the_x_plan_budget_is_the_runners_rate() {
    let flat = ir(S04_130);
    let tiers = on_budget(ir(S04_130), SETUP_TYPE_RISK_TIERS_V1);
    let d1 = bars(&breakout_path(1), MarketId::Kr, 0, WICK);
    let now_ns = at_ns("2026-09-25", 9);
    let budget = |ir: &NormalizedStrategyIr| {
        let runner = runner_on(
            ir,
            MarketId::Kr,
            &d1,
            now_ns,
            Some((Some(FROZEN_X), FROZEN_H)),
        );
        let data = run(&Case {
            market: MarketId::Kr,
            ir,
            d1: d1.clone(),
            runner,
            market_edge: Ok(None),
            now_ns,
            active_version: None,
        });
        assert_eq!(data["package"]["plan_model"], "X_MODEL", "{data:#}");
        raw(&data["ladder"]["x_plan"]["budget_1r"])
    };
    assert_eq!(budget(&tiers), 3 * budget(&flat));
    let cal = calendar(MarketId::Kr);
    let sizing = scenario::evaluate(&Evaluation {
        market: MarketId::Kr,
        ir: &tiers,
        d1: &d1,
        w1: &[],
        calendar: &cal,
        now_ns,
    })["sizing"]
        .clone();
    assert_eq!(sizing["risk_budget_ref"], SETUP_TYPE_RISK_TIERS_V1);
    assert_eq!(sizing["risk_budget_bp"], 150);
    assert_eq!(sizing["risk_rate"]["setup_risk_base_ppm"], 15_000);
}
