//! A candidate's entry on a view (S6 E1, judgment-layer design appendix G): a stepping package's
//! `WATCH` and `ARMED` candidates decided by the entry machine (`strategies/judge/entry.toml`) on
//! the `scan` event — the kernel table `step_entry` was at 96f3731d4, row for row
//! (`stock-judge` `tables_entry.rs`).
//!
//! ```text
//! subjects   one per candidate (subject): the scenario's E, X, H, ready and the detection, the
//!            pair and its support, the momentum anchor, the package's parameters
//! supply     the feature layer over the view's lanes (candidate_sources): the setup and
//!            momentum kernels (setup_arm, setup_fire, setup_x_broken, setup_hold_pressure,
//!            mom_arm, mom_fire, mom_x_broken), the session RVOL, the chase record
//! guards     each candidate's three guards on its EvalInput (super::assemble: a bar field, a
//!            fact, the breakout geometry, the kernels' cells through kernel_slot) →
//!            evaluate_entry; a refusal is that candidate's data wait (EVAL_REFUSED), never
//!            a verdict
//! machine    the entry table over the verdicts (entry_invalidate, entry_can_arm,
//!            entry_can_trigger: an undecidable verdict holds the row, the data wait), the
//!            readiness (entry_required_ready), the markers (entry_fire_held,
//!            entry_chase_exceeded) and the Family gate (entry_family_mismatch,
//!            entry_family_unresolved); an arm is decided again from ARMED on the same atoms
//! effector  the moves, the arm's link, the row or the draft, the weakening (plan_one)
//! ```
//!
//! A configuration the package cannot trade on refuses the package for the view, as the tag
//! did — a setup input on a package whose rule or scope names no pair (`SETUP_PAIR_UNKNOWN`), a
//! scenario or a package without its invalidation line, hard stop, buffer, cushion or anchor
//! (`SETUP_SCENARIO_INCOMPLETE`, `MOM_SCENARIO_INCOMPLETE`), a V2 pair without a setup playbook
//! (`PLAYBOOK_UNKNOWN`) (lead 6e 10-14 ⑤). A refusal of one candidate's numbers is that
//! candidate's (§7 F-7: one candidate's error never blinds the others): a kernel's leaves its cell
//! undecidable and its slot `MISSING`; the guard VM's (`evaluate_entry`'s `SCALE_OVERFLOW`, a
//! scale its comparison cannot reach) is its data wait, `DATA_NOT_READY` with the refusal as the
//! condition and `UNSUPPORTED` the quality — the value is there, the guard cannot use it. The
//! guard VM's other refusals at evaluation are the package's configuration (an input typed
//! otherwise than its guard reads it, programs not of the entry): `EVAL_REFUSED`, the package not
//! ready for the view. A lane the bar store cannot
//! serve reads empty for the feature layer; the bound lane still refuses `BAR_STORE_UNFIT`
//! (`super::own_bar`).

use std::collections::BTreeMap;

use stock_data::screen::setups::Timing;
use stock_data::structure::playbook_entry::Record;
use stock_data::structure::setup_entry;
use stock_domain::arrow_schema::Timeframe;
use stock_domain::candidate::CandidateId;
use stock_domain::entry::EntryState;
use stock_domain::market::MarketId;
use stock_domain::numeric::Fixed;
use stock_domain::quality::Quality;
use stock_domain::scenario::ScenarioCoordinates;
use stock_features::{
    AsOf, FeatureLayer, SessionActivity, SetupContext, Sources, Subject, SubjectAnchors, params,
};
use stock_judge::columns::{input_missing, input_unsupported};
use stock_judge::machines::{Entry, EntryState as Step};
use stock_judge::{Cell, Decisions, Machine, Outcome};
use stock_provider::orchestrator::health::worse_of;
use stock_runtime::no_trade::NoTradeReason;
use stock_strategy::eval::{EntryDecision, EvalError, InputSlot, Value, Verdict, evaluate_entry};
use stock_strategy::ir::{NormalizedCapabilityRequirement, NormalizedStrategyIr};
use stock_strategy::lifecycle::{CandidateRecord, ScenarioFactory};
use stock_strategy::playbook::{self, Playbook};
use stock_strategy::policy_params::{EntryHold, PositionPolicyParams, SwingLadderParams};
use stock_strategy::registry::capability::CapabilityId;
use stock_strategy::registry::policy::{DiscoveryKind, DiscoveryRule};

use super::super::derive::{SESSION_TURNOVER, SESSION_VOLUME, TICK_RVOL};
use super::super::manage::judge::{
    self, ENTRY_EVENT, FeatureRow, Judged, Judgment, Number, StateArm, Truth,
};
use super::super::manage::session_activity;
use super::super::runner::feature_sessions;
use super::{
    CandidatePlan, Context, ENTRY_CHASE_MARK, ENTRY_HELD_MARK, Finish, Guards, Judgement, MOM_ARM,
    MOM_FIRE, MOM_INPUTS, MOM_X_BROKEN, Package, PlanFailure, PreviewSource, ReadSet, SETUP_ARM,
    SETUP_FIRE, SETUP_HOLD, SETUP_INPUTS, SETUP_NEEDS_RVOL, SETUP_X_BROKEN, ScanError, arm_link,
    completed_lane, entry_intent, false_guard, family_refusal, invalidation_guard, marked_wait,
    missing, no_trade, own_bar, refused, undecidable_condition, undecidable_quality, wait,
    watch_dropped, weakened_link,
};

/// The feature layer's columns the guards' slots read beyond what the table reads
/// ([`judge::Family::features`]) — each kernel identifier is its column's name.
const KERNEL_COLUMNS: [&str; 8] = [
    SETUP_ARM,
    SETUP_FIRE,
    SETUP_X_BROKEN,
    PRESSURE,
    MOM_ARM,
    MOM_FIRE,
    MOM_X_BROKEN,
    TICK_RVOL_COLUMN,
];
/// The T4 hold's pressure (`setup_entry::hold_pressure`), whether the hold acts or not.
const PRESSURE: &str = "setup_hold_pressure";
/// The session RVOL column.
const TICK_RVOL_COLUMN: &str = "tick_rvol";
/// One day, ns: the sessions reach back to one at or before the earliest ready.
const DAY_NS: i64 = 86_400_000_000_000;

/// The entry table's rows the scan acts on.
const BLOCKED: &str = "blocked";
const INVALIDATE: &str = "invalidate";
const ARM: &str = "w_arm";
const TRIGGER: &str = "a_trigger";
const HELD: [&str; 3] = ["w_held", "a_held", "a_held_armed"];
const CHASED: [&str; 3] = ["w_chase", "a_chase", "a_chase_armed"];
const NOT_TRIGGERED: [&str; 3] = ["w_wait", "a_disarm", "a_wait"];
const FAMILY: [&str; 4] = [
    "w_family",
    "w_family_unresolved",
    "a_family",
    "a_family_unresolved",
];

/// The cause of a guard verdict read while nothing was evaluated (the package blocked: the
/// `blocked` row stops the chain before any reads it).
const NOT_EVALUATED: &str = "ENTRY_GUARDS_NOT_EVALUATED{reason=blocked}";

// ── the family ─────────────────────────────────────────────────────────────────────────────

/// What the Family gate says of the view's instrument (`super::family_refusal`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FamilyRead {
    Allowed,
    Mismatch,
    Unresolved,
}

/// One candidate on the view as the entry table's host arms read it (module doc).
pub(in crate::composition) struct CandidateCtx {
    /// What the feature layer reads of it.
    subject: Subject,
    /// Its guards' decision, or why there is none: the package's required capabilities blocked
    /// (nothing evaluated, `super`'s step 6), the guards refusing its numbers (`EVAL_REFUSED`).
    decision: Result<EntryDecision, String>,
    /// The blocked required capabilities (`super`'s condition); `None` = none blocked.
    blocked: Option<String>,
    /// The Family gate on the view.
    family: FamilyRead,
    /// [`Hold::acts`].
    hold_acts: bool,
    /// The package's `anticipatory_rvol_min` (a `SWING_LADDER` package's), ppm.
    rvol_min_ppm: Option<u32>,
}

impl judge::Family for CandidateCtx {
    fn features(machine: &str, event: &str) -> &'static [&'static str] {
        if machine == Entry::ID && event == ENTRY_EVENT {
            &KERNEL_COLUMNS
        } else {
            &[]
        }
    }

    fn supplied(name: &str) -> Option<Truth<Self>> {
        match name {
            // The tag's step 6: the contract judged once for the view; blocked = undecided, the
            // capabilities the cause.
            "entry_required_ready" => judge::truth(|c, _| match &c.blocked {
                None => Ok(true),
                Some(condition) => Err(condition.clone()),
            }),
            "entry_invalidate" => judge::truth(|c, _| verdict(c, EntryDecision::invalidate)),
            "entry_can_arm" => judge::truth(|c, _| verdict(c, EntryDecision::can_arm)),
            "entry_can_trigger" => judge::truth(|c, _| verdict(c, EntryDecision::can_trigger)),
            "entry_family_mismatch" => judge::truth(|c, _| Ok(c.family == FamilyRead::Mismatch)),
            "entry_family_unresolved" => {
                judge::truth(|c, _| Ok(c.family == FamilyRead::Unresolved))
            }
            _ => None,
        }
    }

    fn state(name: &str) -> Option<StateArm<Self>> {
        match name {
            // The T4 hold acts for the candidate (`entry_fire_held` reads it).
            "entry_hold_acts" => Some(StateArm::Truth(|c, _| Ok(c.hold_acts))),
            _ => None,
        }
    }

    fn param(name: &str) -> Option<Number<Self>> {
        match name {
            // The T4 hold's RVOL floor: the package's (`anticipatory_rvol_min_ppm`).
            "anticipatory_rvol_min" => judge::number(|c, _| {
                let ppm = c.rvol_min_ppm.ok_or_else(|| input_missing("package"))?;
                Fixed::new(i64::from(ppm), 6).map_err(|_| input_unsupported("package"))
            }),
            _ => None,
        }
    }
}

impl judge::FeatureSubject for CandidateCtx {
    fn subject(&self) -> Subject {
        self.subject.clone()
    }
}

/// A guard's verdict as a column: an undecidable one names its inputs, no decision its reason
/// (the table holds its row: the data wait).
fn verdict(ctx: &CandidateCtx, pick: fn(&EntryDecision) -> &Verdict) -> Cell<bool> {
    let decision = ctx.decision.as_ref().map_err(Clone::clone)?;
    match pick(decision) {
        Verdict::True => Ok(true),
        Verdict::False => Ok(false),
        Verdict::Undecidable(reasons) => Err(undecidable_condition(reasons)),
    }
}

// ── the subject ────────────────────────────────────────────────────────────────────────────

/// The package's discovery rule, when this build knows its pin.
fn rule_of(package: &Package) -> Option<DiscoveryRule> {
    package
        .ir
        .discovery
        .policy_ref
        .as_ref()
        .and_then(DiscoveryRule::of)
}

/// The feature layer's subject of `record` on `market`'s `instrument` (module doc): the
/// scenario's levels and instants, the setup context, the package's parameters. Never a refusal:
/// what the package or the scenario lacks is left out and the kernel names it; the refusals are
/// the guard slots', in the tag's order ([`kernel_slot`]).
pub(super) fn subject(
    package: &Package,
    record: &CandidateRecord,
    market: MarketId,
    instrument: &str,
) -> Subject {
    let ir = &package.ir;
    let scope = record.id().structural_scope();
    let coordinates = record.scenario().map(|scenario| scenario.coordinates());
    let rule = rule_of(package);
    let setup = setup_context(ir, scope, coordinates);
    let pair = setup.pair;
    let timing = setup.timing();
    let position = stock_strategy::position_policy_params(ir).ok();
    let mut values = BTreeMap::new();
    if let Some(model) = position
        .as_ref()
        .and_then(PositionPolicyParams::invalidation_model)
    {
        values.insert(
            params::INVALIDATION_BUFFER_BPS,
            i64::from(model.invalidation_confirm_buffer_bps()),
        );
        values.insert(
            params::CUSHION_PPM,
            i64::from(model.hard_stop_cushion_atr_ppm()),
        );
    }
    if let Some(PositionPolicyParams::Ladder(ladder)) = &position {
        // The governing T4 hold's zone, 1 ATR outside one (hold_verdict).
        let hold = pair
            .zip(timing)
            .and_then(|((setup, _), timing)| t4_hold(ir, ladder, (setup, timing), market));
        values.insert(
            params::ZONE_PPM,
            hold.map_or(1_000_000, |(_, zone)| i64::from(zone)),
        );
        values.insert(
            params::FALLING_CLOSES,
            i64::from(ladder.anticipatory_confirm_bars()),
        );
    }
    values.insert(
        params::CHASE_BP,
        rule.and_then(DiscoveryRule::entry_archetype)
            .map_or(0, |archetype| i64::from(archetype.cap_bp())),
    );
    Subject {
        market,
        instrument: instrument.to_owned(),
        session: None,
        anchors: SubjectAnchors {
            entry_e: coordinates.map(|coordinates| coordinates.entry()),
            x: coordinates.and_then(|coordinates| coordinates.structure_floor()),
            h: coordinates.and_then(|coordinates| coordinates.stop()),
            ready_ns: record.ready_at_ns(),
            detected_ns: Some(record.created().occurred_at_ns()),
            confirm_tf: ir.entry.confirm_tf,
            trigger_tf: Some(ir.entry.trigger_tf),
            ..SubjectAnchors::default()
        },
        params: values,
        setup: Some(setup),
        score: None,
    }
}

/// A candidate's setup as the feature layer reads it under the package `ir` (`SetupContext`):
/// its structural `scope`'s pair, its scenario's support (`coordinates`), the factory, the
/// momentum anchor, the price lane, the intraday momentum rule — one constructor for the scan's
/// subject and the planner's score card (`plan.rs` `card_of`).
pub(in crate::composition) fn setup_context(
    ir: &NormalizedStrategyIr,
    scope: &str,
    coordinates: Option<&ScenarioCoordinates>,
) -> SetupContext {
    let rule = ir.discovery.policy_ref.as_ref().and_then(DiscoveryRule::of);
    SetupContext {
        pair: rule.and_then(|rule| rule.pair_of_scope(scope)),
        scope: if DiscoveryRule::is_m15_scope(scope) {
            Timeframe::M15
        } else {
            Timeframe::D1
        },
        support: coordinates.and_then(playbook::support_of),
        has_support: coordinates.is_some_and(|coordinates| coordinates.support().is_some()),
        setup_v2: ScenarioFactory::of(ir) == Ok(ScenarioFactory::SetupV2),
        anchor_observed_ns: coordinates.and_then(|coordinates| coordinates.anchor_observed_at_ns()),
        price_tf: ir.entry.price_timeframe(),
        // An intraday momentum package's candidate is PB-MOM's with or without its anchor (the
        // tag's draft_playbook; 8f ce8674c0d).
        intraday_momentum: rule.is_some_and(|rule| rule.kind() == DiscoveryKind::IntradayMomentum),
    }
}

/// The T4 entry hold of one candidate (`plan/impl/STR-31-setups.md` v1.15-b §4; the tag's
/// `hold_of` / `hold_verdict` preconditions): its pair's timing — the support's first — is the
/// resting limit, in a `SWING_LADDER` package with a cushion, over a ready scenario whose `X` is
/// over its `H`.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Hold {
    /// The pressure is judged for the candidate: what a fire notes (`SETUP_PRESS`,
    /// `SETUP_HOLD_UNJUDGED`).
    judged: bool,
    /// A T4 hold that is `ON` governs the pair in the view's market ([`t4_hold`]): the pressure
    /// holds the fire back (`entry_hold_acts`); else it is only noted.
    acts: bool,
}

/// The T4 entry hold governing `(setup, timing)` in `market` under the package `ir` and its
/// ladder body, with its approach zone above `E` (ppm of D1 ATR): the package's `[entry]
/// t4_hold` on every T4 pair in both markets (FLOW-1018 §1-9, '좋은 자리 대기'), else a
/// `SWING_PM_V5` profile's own hold on the pairs it governs; `None` = no hold governs the pair
/// (the pressure is only noted). The compiler lets only one of the two be declared.
fn t4_hold(
    ir: &NormalizedStrategyIr,
    ladder: &SwingLadderParams,
    (setup, timing): (&str, Timing),
    market: MarketId,
) -> Option<(EntryHold, u32)> {
    if let (Some(hold), Some(zone)) = (ir.entry.t4_hold, ir.entry.t4_hold_zone_atr_ppm) {
        return (timing == Timing::LimitAtLine).then_some((hold, zone));
    }
    let profile = ladder
        .profile()
        .filter(|profile| profile.governs(setup, timing, market))?;
    Some((profile.entry_hold()?, profile.hold_zone_atr_ppm()?))
}

fn hold_of(package: &Package, record: &CandidateRecord, market: MarketId) -> Hold {
    let Some(rule) = rule_of(package) else {
        return Hold::default();
    };
    let Some((setup, pair_timing)) = rule.pair_of_scope(record.id().structural_scope()) else {
        return Hold::default();
    };
    let Some(scenario) = record.scenario() else {
        return Hold::default();
    };
    let coordinates = scenario.coordinates();
    let timing = playbook::support_of(coordinates).map_or(pair_timing, |(_, timing)| timing);
    if timing != Timing::LimitAtLine {
        return Hold::default();
    }
    let Ok(PositionPolicyParams::Ladder(ladder)) =
        stock_strategy::position_policy_params(&package.ir)
    else {
        return Hold::default();
    };
    let (Some(x), Some(h)) = (coordinates.structure_floor(), coordinates.stop()) else {
        return Hold::default();
    };
    if record.ready_at_ns().is_none()
        || ladder.v3().hard_stop_cushion_atr_ppm() == 0
        || x.raw() <= h.raw()
    {
        return Hold::default();
    }
    let acts = t4_hold(&package.ir, &ladder, (setup, timing), market)
        .is_some_and(|(hold, _)| hold == EntryHold::On);
    Hold { judged: true, acts }
}

/// The package's RVOL floor of the T4 hold, ppm: a `SWING_LADDER` package's
/// `anticipatory_rvol_min`.
fn rvol_min_ppm(package: &Package) -> Option<u32> {
    match stock_strategy::position_policy_params(&package.ir) {
        Ok(PositionPolicyParams::Ladder(ladder)) => Some(ladder.anticipatory_rvol_min_ppm()),
        _ => None,
    }
}

/// The session RVOL at or over the floor (the catalogue's `rvol_session_ge_anticipatory_min`,
/// for the guard slot and the notes the table does not read); `None` = either unknown.
fn rvol_at_least(row: &FeatureRow<'_>, floor_ppm: Option<u32>) -> Option<bool> {
    let rvol = row.number(TICK_RVOL_COLUMN)?;
    let floor = floor_ppm?;
    let scale = 10_i128.checked_pow(u32::from(rvol.scale()))?;
    Some(i128::from(rvol.raw()) * 1_000_000 >= i128::from(floor) * scale)
}

/// What the feature layer reads for the view's candidates (module doc): when the package's
/// guards read a kernel (`lanes`), their instrument's completed lanes — each candidate's price,
/// trigger and confirmation lane, `M15`, `M5` and `D1` — as the tag's kernels read them
/// (`super::completed_lane`: empty while warming up, reaching a refused session, or the store
/// cannot serve it); the session's activity; the market's sessions back to one at or before the
/// earliest ready (`runner::feature_sessions`). No calendar: no sessions, no activity — the
/// kernels say so (§7 F-11).
pub(super) fn candidate_sources(
    context: &Context<'_>,
    lanes: bool,
    subjects: &[Subject],
) -> Sources {
    let view = context.view;
    let market = view.market;
    let instrument = view.instrument.as_str();
    let now = context.at.decision_at_ns();
    let mut sources = Sources::default();
    if lanes {
        let mut timeframes = vec![Timeframe::D1, Timeframe::M15, Timeframe::M5];
        for subject in subjects {
            let own = [
                subject.anchors.trigger_tf,
                subject.anchors.confirm_tf,
                subject.setup.map(|setup| setup.price_tf),
            ];
            for timeframe in own.into_iter().flatten() {
                if !timeframes.contains(&timeframe) {
                    timeframes.push(timeframe);
                }
            }
        }
        for timeframe in timeframes {
            let held = completed_lane(context, timeframe).is_ok_and(|lane| !lane.is_empty());
            let lane = if held {
                context
                    .bars
                    .completed(instrument, timeframe)
                    .map(|bar| (*bar.bar, bar.provenance.occurred_at_ns))
                    .collect()
            } else {
                Vec::new()
            };
            sources.set_bars(market, instrument, timeframe, lane);
        }
    }
    if let Some(calendar) = context.calendar {
        let oldest = subjects
            .iter()
            .filter_map(|subject| subject.anchors.ready_ns)
            .min()
            .map(|ready| ready.saturating_sub(DAY_NS));
        sources.set_sessions(market, feature_sessions(calendar, market, now, oldest));
        if let Some((fact, quality)) = session_activity(view, calendar, now) {
            sources.set_session_activity(
                market,
                instrument,
                SessionActivity {
                    quality,
                    turnover: fact.values.get(SESSION_TURNOVER).copied(),
                    volume: fact.values.get(SESSION_VOLUME).copied(),
                    tick_rvol: fact.values.get(TICK_RVOL).copied(),
                    observed_ns: fact.occurred_at_ns,
                },
            );
        }
    }
    sources
}

// ── the guard slots ────────────────────────────────────────────────────────────────────────

/// What a candidate's kernel slots read of the feature layer ([`kernel_slot`]).
pub(super) struct Kernels<'a> {
    /// Its row of the supply.
    row: FeatureRow<'a>,
    /// The entry verdict's records (`SubjectExplanation::entry_records`).
    records: &'a [Record],
    /// Its T4 hold.
    hold: Hold,
    /// The package's RVOL floor, ppm.
    rvol_min_ppm: Option<u32>,
}

/// A setup pair's or a `PB-MOM` candidate's guard input (`super`'s module doc, "Guard inputs"):
/// the feature layer's kernel cell for the candidate behind the tag's gates, in the tag's order —
/// a configuration the package cannot trade on refuses it (module doc), a view whose own bar the
/// bound lane does not hold is `MISSING`, and a cell the feature layer could not give — the bars
/// cannot decide, a kernel refused the candidate's numbers — is `MISSING`. The T4 hold
/// (`setup_hold`) is the hold acting ∧ the pressure ∧ the session RVOL at the package's floor,
/// any of them unknown `FALSE` — never missing, so an unknown never holds a C3 entry back.
#[allow(clippy::too_many_arguments)]
pub(super) fn kernel_slot(
    package: &Package,
    identifier: &str,
    capability: &CapabilityId,
    timeframe: Timeframe,
    requirement: &NormalizedCapabilityRequirement,
    record: &CandidateRecord,
    context: &Context<'_>,
    quality: Quality,
    kernels: &Kernels<'_>,
    records: &mut Vec<Record>,
) -> Result<InputSlot, PlanFailure> {
    let scenario = record
        .scenario()
        .ok_or(PlanFailure::Fatal(ScanError::Internal(
            "a candidate-scoped input without the candidate's scenario",
        )))?;
    let coordinates = scenario.coordinates();
    let momentum = MOM_INPUTS.contains(&identifier);
    let mut setup = None;
    if !momentum {
        let rule = rule_of(package).ok_or_else(|| {
            refused(
                "SETUP_PAIR_UNKNOWN",
                format!("{identifier} on a package whose discovery rule this build does not know"),
            )
        })?;
        let scope = record.id().structural_scope();
        let (code, pair_timing) = rule.pair_of_scope(scope).ok_or_else(|| {
            refused(
                "SETUP_PAIR_UNKNOWN",
                format!(
                    "{identifier} on {scope}, which is no pair of {}",
                    rule.pin()
                ),
            )
        })?;
        // TRADING-PIPELINE §7-3: a support scenario fires by its own timing.
        let support = playbook::support_of(coordinates);
        let timing = support.map_or(pair_timing, |(_, timing)| timing);
        if identifier == SETUP_NEEDS_RVOL {
            return Ok(InputSlot {
                value: Some(Value::Bool(setup_entry::needs_rvol(timing))),
                quality: Quality::Healthy,
            });
        }
        setup = Some((code, timing, support.map(|(playbook, _)| playbook)));
    }
    let Some(latest) = own_bar(
        capability,
        timeframe,
        requirement,
        context.view,
        context.bars,
    )?
    else {
        return Ok(missing());
    };
    let incomplete = if momentum {
        "MOM_SCENARIO_INCOMPLETE"
    } else {
        "SETUP_SCENARIO_INCOMPLETE"
    };
    if coordinates.structure_floor().is_none() || coordinates.stop().is_none() {
        return Err(refused(
            incomplete,
            format!("{identifier} on a scenario without its invalidation line or hard stop"),
        ));
    }
    let position = stock_strategy::position_policy_params(&package.ir).ok();
    let model = position
        .as_ref()
        .and_then(PositionPolicyParams::invalidation_model);
    let cushion = model
        .map(|model| model.hard_stop_cushion_atr_ppm())
        .filter(|cushion| *cushion > 0);
    if model.is_none() || (momentum && cushion.is_none()) {
        return Err(refused(
            incomplete,
            format!("{identifier} on a package without the invalidation model"),
        ));
    }
    let table = ScenarioFactory::of(&package.ir) == Ok(ScenarioFactory::SetupV2);
    if momentum && identifier != MOM_X_BROKEN && coordinates.anchor_observed_at_ns().is_none() {
        return Err(refused(
            "MOM_SCENARIO_INCOMPLETE",
            format!("{identifier} on a scenario without its anchor"),
        ));
    }
    // STR-32 WP3: a V2 package arms and fires by its playbook's trigger table.
    if let Some((code, timing, support)) = setup
        && table
        && (identifier == SETUP_ARM || identifier == SETUP_FIRE)
    {
        if matches!(
            support.or_else(|| playbook::of_pair(code, timing)),
            Some(Playbook::Mom) | None
        ) {
            return Err(refused(
                "PLAYBOOK_UNKNOWN",
                format!("{code} {} has no setup playbook", timing.code()),
            ));
        }
        if cushion.is_none() {
            return Err(refused(
                "SETUP_SCENARIO_INCOMPLETE",
                "a V2 package without its hard_stop_cushion_atr",
            ));
        }
    }
    let value = if identifier == SETUP_HOLD {
        Some(
            kernels.hold.acts
                && kernels.row.truth(PRESSURE) == Some(true)
                && rvol_at_least(&kernels.row, kernels.rvol_min_ppm) == Some(true),
        )
    } else {
        kernels.row.truth(identifier)
    };
    let Some(value) = value else {
        return Ok(missing());
    };
    // CODEMAP A9: the table's records ride on the fire (a V2 setup's, PB-MOM's).
    if (identifier == SETUP_FIRE && table) || identifier == MOM_FIRE {
        records.extend(kernels.records.iter().copied());
    }
    Ok(InputSlot {
        value: Some(Value::Bool(value)),
        quality: worse_of(quality, latest.provenance.quality),
    })
}

/// Whether the T4 hold of any of `candidates` acts and is pressed on the view
/// (`super::ScanRuntime::entry_hold_pressed`): the pressure with the session RVOL at its
/// package's floor; what the feature layer cannot give is no pressure.
pub(super) fn hold_pressed(
    context: &Context<'_>,
    candidates: &[(&Package, &CandidateRecord)],
) -> bool {
    let market = context.view.market;
    let instrument = context.view.instrument.as_str();
    let acting: Vec<(&Package, &CandidateRecord)> = candidates
        .iter()
        .copied()
        .filter(|(package, record)| hold_of(package, record, market).acts)
        .collect();
    if acting.is_empty() {
        return false;
    }
    let subjects: Vec<Subject> = acting
        .iter()
        .map(|(package, record)| subject(package, record, market, instrument))
        .collect();
    let sources = candidate_sources(context, true, &subjects);
    let Ok(supply) = FeatureLayer::new(sources).supply(
        &[PRESSURE, TICK_RVOL_COLUMN],
        &subjects,
        AsOf::at(context.at.decision_at_ns()),
    ) else {
        return false;
    };
    acting.iter().enumerate().any(|(index, (package, _))| {
        let row = judge::row_of(&supply, index);
        row.truth(PRESSURE) == Some(true)
            && rvol_at_least(&row, rvol_min_ppm(package)) == Some(true)
    })
}

// ── the decisions ──────────────────────────────────────────────────────────────────────────

/// One candidate's guards, evaluated (`super`'s step 7).
struct Evaluated {
    /// The decision, or the guards' refusal (`EVAL_REFUSED: …`).
    decision: Result<EntryDecision, String>,
    /// The worst slot quality.
    slot_quality: Quality,
    /// The entry verdict's records its slots read.
    records: Vec<Record>,
}

/// Steps 6–8 of `super`'s module doc for a package's `WATCH` and `ARMED` candidates on the view,
/// planned in `records`' order — each candidate's links before the next one's (module doc).
pub(super) fn plan_decisions(
    judgment: &Judgment,
    package: &Package,
    guards: &Guards,
    records: &[&CandidateRecord],
    context: &Context<'_>,
    read: &ReadSet,
    cursor: &mut u64,
) -> Result<Vec<(CandidateId, CandidatePlan)>, PlanFailure> {
    if records.is_empty() {
        return Ok(Vec::new());
    }
    let now = context.at.decision_at_ns();
    let market = context.view.market;
    let instrument = context.view.instrument.as_str();
    let blocked = blocked(&read.judgement)?;
    let rvol_min_ppm = rvol_min_ppm(package);
    let holds: Vec<Hold> = records
        .iter()
        .map(|record| hold_of(package, record, market))
        .collect();
    let subjects: Vec<Subject> = records
        .iter()
        .map(|record| subject(package, record, market, instrument))
        .collect();
    let lanes = guards.bindings.keys().any(|identifier| {
        SETUP_INPUTS.contains(&identifier.as_str()) || MOM_INPUTS.contains(&identifier.as_str())
    });
    let sources = candidate_sources(context, lanes, &subjects);
    let supply = judge::supply(judgment, Entry::ID, ENTRY_EVENT, &subjects, sources, now)
        .map_err(judged_error)?;
    let mut evaluated: Vec<Option<Evaluated>> = Vec::with_capacity(records.len());
    for (index, record) in records.iter().enumerate() {
        if blocked.is_some() {
            evaluated.push(None);
            continue;
        }
        let kernels = Kernels {
            row: judge::row_of(&supply, index),
            records: supply
                .explanation(index)
                .and_then(|explanation| explanation.entry_records.as_deref())
                .unwrap_or_default(),
            hold: holds[index],
            rvol_min_ppm,
        };
        let (input, slot_quality, read_records) =
            super::assemble(package, guards, record, context, &read.judgement, &kernels)?;
        // A refusal is never a verdict: of the candidate's numbers, its data wait (§7 F-7); of
        // the package's configuration, the package's.
        let decision = match evaluate_entry(&package.ir.entry, &guards.programs, &input) {
            Ok(decision) => Ok(decision),
            Err(error) if numbers_refused(&error) => Err(format!("EVAL_REFUSED: {error}")),
            Err(error) => return Err(refused("EVAL_REFUSED", error)),
        };
        evaluated.push(Some(Evaluated {
            decision,
            slot_quality,
            records: read_records,
        }));
    }
    let family = match family_refusal(package, context, now, Quality::Healthy) {
        None => FamilyRead::Allowed,
        Some((NoTradeReason::FamilyMismatch, ..)) => FamilyRead::Mismatch,
        Some(_) => FamilyRead::Unresolved,
    };
    let ctxs: Vec<CandidateCtx> = subjects
        .into_iter()
        .zip(&evaluated)
        .zip(&holds)
        .map(|((subject, evaluated), hold)| CandidateCtx {
            subject,
            decision: evaluated.as_ref().map_or_else(
                || Err(NOT_EVALUATED.to_owned()),
                |evaluated| evaluated.decision.clone(),
            ),
            blocked: blocked.as_ref().map(|(_, condition)| condition.clone()),
            family,
            hold_acts: hold.acts,
            rvol_min_ppm,
        })
        .collect();
    let judged = judge::matrix_over(judgment, Entry::ID, ENTRY_EVENT, &ctxs, supply)
        .map_err(judged_error)?;
    let states = records
        .iter()
        .map(|record| record.entry().map(table_state))
        .collect::<Option<Vec<Step>>>()
        .ok_or_else(|| internal("a decided record without its entry state"))?;
    let first = decide(judgment, &states, &judged)?;
    // An arm is decided again from ARMED on the same atoms: a second, separate step.
    let armed: Vec<bool> = first
        .iter()
        .map(|decided| matches!(&decided.chain, Outcome::Decided(row) if row.row == ARM))
        .collect();
    let second = if armed.contains(&true) {
        let again: Vec<Step> = states
            .iter()
            .zip(&armed)
            .map(|(state, armed)| if *armed { Step::Armed } else { *state })
            .collect();
        Some(decide(judgment, &again, &judged)?)
    } else {
        None
    };
    // §4-1: an X-model candidate whose decision waits may be weakened — the scenario machine's
    // (`super::scenario`, `s7` on `entry_wait`).
    let waits: Vec<bool> = first
        .iter()
        .enumerate()
        .map(|(index, first)| {
            package.x_model && ends_in_wait(first, second.as_ref().map(|second| &second[index]))
        })
        .collect();
    let waiting: Vec<(&CandidateRecord, Subject)> = records
        .iter()
        .zip(&waits)
        .filter(|(_, wait)| **wait)
        .map(|(record, _)| (*record, subject(package, record, market, instrument)))
        .collect();
    let mut weakened = super::scenario::weakened(judgment, package, waiting, context)?.into_iter();
    let mut plans = Vec::with_capacity(records.len());
    for (index, record) in records.iter().enumerate() {
        let notes = hold_notes(&judged, index, holds[index], rvol_min_ppm);
        let weakened = waits[index] && weakened.next().unwrap_or(false);
        let plan = plan_one(
            package,
            guards,
            record,
            context,
            read,
            cursor,
            blocked.as_ref(),
            evaluated[index].as_ref(),
            (&first[index], second.as_ref().map(|second| &second[index])),
            notes,
            weakened,
        )?;
        plans.push((record.id().clone(), plan));
    }
    Ok(plans)
}

/// Whether the guard VM refused the candidate's numbers — a comparison whose common scale leaves
/// `i64` (`SCALE_OVERFLOW`), in whichever guard — rather than the package's configuration.
fn numbers_refused(error: &EvalError) -> bool {
    match error {
        EvalError::InGuard { error, .. } => numbers_refused(error),
        EvalError::ScaleOverflow { .. } => true,
        _ => false,
    }
}

/// Whether a candidate's decision ends in a wait the scenario may weaken on: a guard undecided or
/// false, a fire held back — after an arm, the second decision's — never the package's readiness
/// nor the Family gate (they wait before the guards).
fn ends_in_wait(first: &Decisions<Entry>, second: Option<&Decisions<Entry>>) -> bool {
    let waits = |chain: &Outcome<Entry>| match chain {
        Outcome::Unjudged { .. } => true,
        Outcome::Decided(row) => {
            let row = row.row.as_str();
            HELD.contains(&row) || CHASED.contains(&row) || NOT_TRIGGERED.contains(&row)
        }
    };
    match &first.chain {
        Outcome::Unjudged { row, .. } if row == BLOCKED => false,
        Outcome::Decided(row) if FAMILY.contains(&row.row.as_str()) => false,
        Outcome::Decided(row) if row.row == ARM => {
            second.is_some_and(|second| waits(&second.chain))
        }
        chain => waits(chain),
    }
}

/// The package's blocked required capabilities on the view (`super`'s step 6, "Readiness"): the
/// worst quality and the condition; `None` = none blocked.
fn blocked(judgement: &Judgement) -> Result<Option<(Quality, String)>, PlanFailure> {
    if judgement.blocked.is_empty() {
        return Ok(None);
    }
    let mut quality = Quality::Healthy;
    let mut blocked = Vec::with_capacity(judgement.blocked.len());
    for capability in &judgement.blocked {
        let found = judgement
            .requirement_quality(capability)
            .map_err(PlanFailure::Fatal)?;
        quality = worse_of(quality, found);
        blocked.push(format!("{capability}={}", found.code()));
    }
    Ok(Some((
        quality,
        format!("blocked required capabilities: {}", blocked.join(", ")),
    )))
}

/// The entry table on `states`, one subject per candidate.
fn decide(
    judgment: &Judgment,
    states: &[Step],
    judged: &Judged,
) -> Result<Vec<Decisions<Entry>>, PlanFailure> {
    let subjects: Vec<stock_judge::Subject<Entry>> = states
        .iter()
        .map(|state| stock_judge::Subject {
            state: *state,
            event: Some(ENTRY_EVENT.to_owned()),
        })
        .collect();
    stock_judge::decide_batch(&judgment.set().entry, &subjects, &judged.atoms)
        .map_err(|error| PlanFailure::Fatal(ScanError::Judgment(error.to_string())))
}

/// What a fire notes of its T4 hold (`super::entry_intent`): the pressure with the session RVOL
/// at the floor (`SETUP_PRESS` — a hold that acts held such a fire back, so this is a hold that
/// does not), the RVOL undecided (`SETUP_HOLD_UNJUDGED`).
fn hold_notes(
    judged: &Judged,
    index: usize,
    hold: Hold,
    rvol_min_ppm: Option<u32>,
) -> (bool, bool) {
    if !hold.judged {
        return (false, false);
    }
    let row = judged.row(index);
    let press =
        row.truth(PRESSURE) == Some(true) && rvol_at_least(&row, rvol_min_ppm) == Some(true);
    (press, row.number(TICK_RVOL_COLUMN).is_none())
}

/// One candidate's decisions planned (`super`'s results table): the moves, the arm's link, the
/// row or the draft, the weakening and the gate preview — the tag's `plan_decision`, its steps
/// the table's moves.
#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
fn plan_one(
    package: &Package,
    guards: &Guards,
    record: &CandidateRecord,
    context: &Context<'_>,
    read: &ReadSet,
    cursor: &mut u64,
    blocked: Option<&(Quality, String)>,
    evaluated: Option<&Evaluated>,
    (first, second): (&Decisions<Entry>, Option<&Decisions<Entry>>),
    notes: (bool, bool),
    weakened: bool,
) -> Result<CandidatePlan, PlanFailure> {
    let now = context.at.decision_at_ns();
    let (Some(from), Some(scenario)) = (record.entry(), record.scenario()) else {
        return Err(internal(
            "a decided record without its scenario or entry state",
        ));
    };
    let decide = |finish| CandidatePlan::Decide {
        mark: read.mark.clone(),
        moves: Vec::new(),
        armed: None,
        weakened: None,
        finish,
        preview: Some(Box::new(PreviewSource::of(package, read, context))),
    };
    // Step 6: the package's readiness — nothing evaluated, nothing moves.
    if let Outcome::Unjudged { row, .. } = &first.chain
        && row == BLOCKED
    {
        let (quality, condition) =
            blocked.ok_or_else(|| internal("the blocked row without blocked capabilities"))?;
        let finish = wait(
            package,
            record,
            &context.at,
            NoTradeReason::DataNotReady,
            read,
            *quality,
            condition.clone(),
        )?;
        return Ok(decide(finish));
    }
    let evaluated = evaluated.ok_or_else(|| internal("an entry decision without its guards"))?;
    // Step 8: the Family gate before an arm or a trigger — nothing moves.
    if let Outcome::Decided(row) = &first.chain
        && FAMILY.contains(&row.row.as_str())
    {
        let (code, quality, condition) =
            family_refusal(package, context, now, evaluated.slot_quality)
                .ok_or_else(|| internal("a Family row the gate allows"))?;
        let finish = wait(package, record, &context.at, code, read, quality, condition)?;
        return Ok(decide(finish));
    }
    let mut moves = Vec::new();
    // WATCH × an arm: the same atoms decided again from ARMED. The arm's link takes its sequence
    // value before any link of the second decision.
    let (armed, last, at) = match &first.chain {
        Outcome::Decided(row) if row.row == ARM => {
            moves.push((from, EntryState::Armed));
            let link = arm_link(package, record, read, context, cursor)?;
            let again = second.ok_or_else(|| internal("an arm decided once"))?;
            (Some(Box::new(link)), &again.chain, EntryState::Armed)
        }
        chain => (None, chain, from),
    };
    let finish = match last {
        // A guard undecidable, or refusing the candidate's numbers: the data wait; nothing moves.
        Outcome::Unjudged { .. } => {
            moves.push((at, at));
            let (quality, condition) = match &evaluated.decision {
                Ok(decision) => {
                    let reasons = decision.undecidable_reasons();
                    (
                        undecidable_quality(&reasons),
                        undecidable_condition(&reasons),
                    )
                }
                Err(refusal) => (
                    worse_of(evaluated.slot_quality, Quality::Unsupported),
                    refusal.clone(),
                ),
            };
            waiting(
                package,
                record,
                context,
                read,
                (NoTradeReason::DataNotReady, None),
                quality,
                condition,
                &evaluated.records,
            )?
        }
        Outcome::Decided(row) => {
            let decision = evaluated
                .decision
                .as_ref()
                .map_err(|_| internal("an entry row decided over refused guards"))?;
            let next = domain_state(row.next);
            match row.row.as_str() {
                INVALIDATE => {
                    moves.push((at, next));
                    Finish::Invalidate {
                        row: no_trade(
                            package,
                            record,
                            &context.at,
                            NoTradeReason::ThesisInvalidated,
                            read.refs(),
                            evaluated.slot_quality,
                            invalidation_guard(guards)?,
                        )
                        .map_err(PlanFailure::Package)?,
                        evidence: {
                            let mut evidence = read.refs();
                            evidence.extend(watch_dropped(record));
                            evidence
                        },
                    }
                }
                TRIGGER => {
                    moves.push((at, next));
                    Finish::Trigger(Box::new(entry_intent(
                        package,
                        record,
                        scenario,
                        read,
                        context,
                        cursor,
                        &evaluated.records,
                        notes,
                    )?))
                }
                name => {
                    // A fire the T4 hold keeps back, or the chase cap: its own marker, so its row
                    // is written (CODEMAP A9); the kernel's records ride on the condition.
                    let marker = if HELD.contains(&name) {
                        Some(ENTRY_HELD_MARK)
                    } else if CHASED.contains(&name) {
                        Some(ENTRY_CHASE_MARK)
                    } else if NOT_TRIGGERED.contains(&name) {
                        None
                    } else {
                        return Err(internal("an entry row the scan does not act on"));
                    };
                    moves.push((at, next));
                    waiting(
                        package,
                        record,
                        context,
                        read,
                        (NoTradeReason::EntryNotTriggered, marker),
                        evaluated.slot_quality,
                        false_guard(guards, decision)?,
                        &evaluated.records,
                    )?
                }
            }
        }
    };
    // §4-1: a fall back under the trigger weakens; it never invalidates (the scenario machine's
    // `s7`, decided before).
    let weakened = if weakened && matches!(finish, Finish::Wait { .. }) {
        Some(Box::new(weakened_link(
            package, record, read, context, cursor,
        )?))
    } else {
        None
    };
    let preview = matches!(finish, Finish::Wait { .. })
        .then(|| Box::new(PreviewSource::of(package, read, context)));
    Ok(CandidatePlan::Decide {
        mark: read.mark.clone(),
        moves,
        armed,
        weakened,
        finish,
        preview,
    })
}

/// A guard's wait (`super::marked_wait` under `marker`, else the code's own): the entry kernel's
/// records ride on its condition.
#[allow(clippy::too_many_arguments)]
fn waiting(
    package: &Package,
    record: &CandidateRecord,
    context: &Context<'_>,
    read: &ReadSet,
    (code, marker): (NoTradeReason, Option<&'static str>),
    quality: Quality,
    condition: String,
    records: &[Record],
) -> Result<Finish, PlanFailure> {
    let condition = if records.is_empty() {
        condition
    } else {
        let read: Vec<String> = records
            .iter()
            .map(|(label, value)| format!("{label}={value}"))
            .collect();
        format!("{condition}; playbook_entry: {}", read.join(", "))
    };
    marked_wait(
        package,
        record,
        &context.at,
        code,
        marker.unwrap_or(code.code()),
        read,
        quality,
        condition,
    )
}

/// The table's state of a candidate's entry.
const fn table_state(state: EntryState) -> Step {
    match state {
        EntryState::Watch => Step::Watch,
        EntryState::Armed => Step::Armed,
        EntryState::Triggered => Step::Triggered,
        EntryState::OrderPending => Step::OrderPending,
        EntryState::Active => Step::Active,
    }
}

/// The entry state of the table's.
const fn domain_state(state: Step) -> EntryState {
    match state {
        Step::Watch => EntryState::Watch,
        Step::Armed => EntryState::Armed,
        Step::Triggered => EntryState::Triggered,
        Step::OrderPending => EntryState::OrderPending,
        Step::Active => EntryState::Active,
    }
}

/// A defect in this module or the table set (never a package's fault).
fn internal(what: &'static str) -> PlanFailure {
    PlanFailure::Fatal(ScanError::Internal(what))
}

/// The judgment layer refused a matrix: the scan cannot go on.
fn judged_error(error: super::super::manage::ManageError) -> PlanFailure {
    PlanFailure::Fatal(ScanError::Judgment(error.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The repository's `id@version`, compiled.
    fn ir(id: &str, version: &str) -> NormalizedStrategyIr {
        let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join(format!("strategies/packages/{id}/{version}/strategy.toml"));
        let source = std::fs::read_to_string(&path)
            .unwrap_or_else(|error| panic!("{}: {error}", path.display()))
            .replace("\r\n", "\n");
        let context = stock_strategy::ir::CompileContext::builtin(
            "0.1.0",
            "0.1.0",
            1_758_400_000_000_000_000,
        )
        .expect("the builtin registries build");
        stock_strategy::compile(&source, &context)
            .unwrap_or_else(|error| panic!("{id}@{version}: {} {error}", error.code()))
            .frozen
            .ir
    }

    fn ladder(ir: &NormalizedStrategyIr) -> SwingLadderParams {
        match stock_strategy::position_policy_params(ir).expect("the position policy") {
            PositionPolicyParams::Ladder(ladder) => ladder,
            other => panic!("a ladder body, not {other:?}"),
        }
    }

    const ON: Option<(EntryHold, u32)> = Some((EntryHold::On, 1_000_000));

    /// FLOW-1018 §1-9 rule 2 ('좋은 자리 대기'): the package entry's `t4_hold` holds every T4 pair in
    /// both markets — S03S 1.3.0's six (all profile pairs, `SWING_PM_V6`) and S04R 1.2.0's two (no
    /// profile, `SWING_PM_V4`) — never a pair of another timing; a `SWING_PM_V5` version still holds
    /// by its own profile, in its profile's market only (S03S 1.2.1: C3 in KR, not in the US); a
    /// version that declares neither holds nothing (S04R 1.1.1).
    #[test]
    fn t4_hold_applies_to_every_t4_pair_in_both_markets() {
        let markets = [MarketId::Kr, MarketId::Us];
        let v6 = ir("S03S_SWING_PULLBACK_BUY", "1.3.0");
        let body = ladder(&v6);
        for pair in [
            "C2_EMA10_PULLBACK",
            "C2_EMA21_PULLBACK",
            "C3_SMA50_FIRST_TOUCH",
            "C4_SUPPORT_ZONE",
            "D1_BOX_BOTTOM",
            "D2_CONFLUENCE_ZONE",
        ] {
            for market in markets {
                assert_eq!(
                    t4_hold(&v6, &body, (pair, Timing::LimitAtLine), market),
                    ON,
                    "{pair} {market:?}"
                );
            }
        }
        assert_eq!(
            t4_hold(
                &v6,
                &body,
                ("C5_H2_PULLBACK", Timing::SignalBar),
                MarketId::Us
            ),
            None
        );
        let retest = ir("S04_SWING_RETEST", "1.2.0");
        let body = ladder(&retest);
        for pair in ["B1_PIVOT_RETEST", "B2_FLIP_RETEST"] {
            for market in markets {
                assert_eq!(
                    t4_hold(&retest, &body, (pair, Timing::LimitAtLine), market),
                    ON,
                    "{pair} {market:?}"
                );
            }
        }
        let v5 = ir("S03S_SWING_PULLBACK_BUY", "1.2.1");
        let body = ladder(&v5);
        let c3 = ("C3_SMA50_FIRST_TOUCH", Timing::LimitAtLine);
        assert_eq!(t4_hold(&v5, &body, c3, MarketId::Kr), ON);
        assert_eq!(t4_hold(&v5, &body, c3, MarketId::Us), None);
        let before = ir("S04_SWING_RETEST", "1.1.1");
        let body = ladder(&before);
        assert_eq!(
            t4_hold(
                &before,
                &body,
                ("B1_PIVOT_RETEST", Timing::LimitAtLine),
                MarketId::Kr
            ),
            None
        );
    }
}
