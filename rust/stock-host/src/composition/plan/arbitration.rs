//! One account's tick in one capital order and one arbitration (A7, design appendix F;
//! `strategies/judge/arbitration.toml`, lead 6e 10-14): the sized requests of both sides — the
//! triggers' (`super::plan`'s stage) and the starters' (`super::plan_starters`') — in the capital
//! order (grade, the sector composite, score, then the entry key — `super::capital_order`),
//! judged twice by the arbitration table with the kernel's allocation between:
//!
//! 1. per request in that order, one subject at a time: a starter of an instrument a trigger
//!    requests this tick is superseded (`a0`, `STARTER_SUPERSEDED_BY_TRIGGER` — one request an
//!    instrument a tick, by presence, not position: lead 6e 10-14), a request of an instrument an
//!    earlier request that passed holds is taken (`a1`, `INSTRUMENT_TAKEN` — each side's gate
//!    refuses its own duplicates, `g12t`, so only a defect reaches it); what passes claims its
//!    instrument and enters the allocation;
//! 2. the kernel (`stock_position::arbitrate`, all or nothing, one snapshot): the survivors once,
//!    the outbox's frame budget (`super::within_budget`) and, past it, the kept ones again; a
//!    trigger's denial asks whether it alone would have been granted (`super::Contest`);
//! 3. every request again, its allocation's atoms stated: past the budget (`a2`, a starter's
//!    `a2s`), denied (`a3`–`a6`, `a7c` beside: `COMPETING_OPPORTUNITY`), or granted (`default`).
//!
//! The rows map the kernel's computation for each request ([`Verdict`]); the effectors are the
//! sides' own (`super::finish_triggers`, `super::finish_starters`). A row the kernel contradicts
//! is that request's defect (`PLAN_GATE_DEFECT{row=…}`), never the batch's (§7 F-7).

use std::collections::BTreeMap;

use stock_domain::candidate::CandidateId;
use stock_judge::machines::{Arbitration, ArbitrationState};
use stock_judge::{Decisions, Machine, Outcome as Chain, decide_batch};
use stock_position::arbitration::{
    AccountSnapshot, Allocation, ArbitrationRequest, ConcentrationLimits, DenialReason, Grant,
    arbitrate,
};

use super::super::manage::judge::{self, Family, Judgment, Number, StateArm, Truth, truth};
use super::gate::PLAN_GATE_DEFECT;
use super::{Contest, PlanError, Prepared, internal, within_budget};

/// The arbitration table's event.
pub(in crate::composition) const ARBITRATE: &str = "arbitrate";

/// The superseded starter's code (`a0`).
pub(super) const SUPERSEDED: &str = "STARTER_SUPERSEDED_BY_TRIGGER";
/// A request of a taken instrument (`a1`).
const TAKEN: &str = "INSTRUMENT_TAKEN";
/// A request past the outbox's frame budget (`a2`, `a2s`).
const BACKPRESSURE: &str = "OUTBOX_BACKPRESSURE";

/// One request of the joint arbitration as the table's host arms read it.
pub(in crate::composition) struct ArbCtx {
    /// A starter's request.
    starter: bool,
    /// Another trigger request of the same instrument is in the batch.
    trigger_same_instrument: bool,
    /// An earlier request that passed holds the instrument.
    claimed_earlier: bool,
    /// Past the outbox's frame budget.
    beyond_budget: bool,
    /// The allocation's denial of it; `None` = granted, or not arbitrated.
    denial: Option<DenialReason>,
    /// It alone would have been granted (a trigger's denial).
    competing: bool,
}

impl Family for ArbCtx {
    fn features(_machine: &str, _event: &str) -> &'static [&'static str] {
        &[]
    }

    fn supplied(name: &str) -> Option<Truth<Self>> {
        match name {
            "class_starter" => truth(|c, _| Ok(c.starter)),
            "trigger_planned_same_instrument" => truth(|c, _| Ok(c.trigger_same_instrument)),
            "instrument_claimed_earlier" => truth(|c, _| Ok(c.claimed_earlier)),
            "beyond_frame_budget" => truth(|c, _| Ok(c.beyond_budget)),
            "arb_competing" => truth(|c, _| Ok(c.competing)),
            _ => None,
        }
    }

    fn state(name: &str) -> Option<StateArm<Self>> {
        match name {
            "arb_denial" => Some(StateArm::Code(|c, _| {
                Ok(c.denial.map_or("NONE", DenialReason::code).to_owned())
            })),
            _ => None,
        }
    }

    fn param(_name: &str) -> Option<Number<Self>> {
        None
    }
}

/// One sized request of the joint arbitration, in the capital order.
pub(super) struct Joint<'a> {
    /// The draft, past its side's gates.
    pub(super) entry: &'a Prepared<'a>,
    /// A starter's (else a trigger's).
    pub(super) starter: bool,
    /// The kernel's request (its key minted in the capital order, or its entry key).
    pub(super) request: ArbitrationRequest,
}

/// What the arbitration made of one request.
pub(super) enum Verdict {
    /// `a0`: a starter superseded by a trigger request of its instrument.
    Superseded,
    /// `a1`: an earlier request of the order holds its instrument — that request's candidate.
    Taken(CandidateId),
    /// `a2`, `a2s`: past the outbox's frame budget.
    Backpressure,
    /// `a3`–`a6` or `default`: the allocation's grant (a denial, or the capital granted), and the
    /// competing opportunity when it alone would have been granted (`a7c`).
    Arbitrated {
        grant: Grant,
        competing: Option<CandidateId>,
    },
    /// The table and the kernel disagree: its `PLAN_GATE_DEFECT{row=…}: …` condition.
    Defect(String),
}

/// The joint arbitration's result.
pub(super) struct Arbitrated {
    /// Each request's verdict, by intent id.
    pub(super) verdicts: BTreeMap<String, Verdict>,
    /// The allocation of the requests it kept; `None` = none reached it.
    pub(super) allocation: Option<Allocation>,
}

/// The table over `ctxs` (one matrix, no feature column).
fn decide(
    judgment: &Judgment,
    ctxs: &[ArbCtx],
    now: i64,
) -> Result<Vec<Decisions<Arbitration>>, PlanError> {
    let judged =
        judge::matrix_hosted(judgment, Arbitration::ID, ARBITRATE, ctxs, now).map_err(internal)?;
    let subjects = vec![
        stock_judge::Subject {
            state: ArbitrationState::Requested,
            event: Some(ARBITRATE.to_owned()),
        };
        ctxs.len()
    ];
    decide_batch(&judgment.set().arbitration, &subjects, &judged.atoms).map_err(internal)
}

/// The chain's row and code.
fn row_of(decided: &Decisions<Arbitration>) -> (&str, Option<&str>) {
    match &decided.chain {
        Chain::Decided(decision) => (decision.row.as_str(), decision.code.as_deref()),
        Chain::Unjudged { row, .. } => (row.as_str(), None),
    }
}

/// `PLAN_GATE_DEFECT{row=…}: …` of `row`.
fn defect(row: &str, detail: &str) -> Verdict {
    Verdict::Defect(format!("{PLAN_GATE_DEFECT}{{row={row}}}: {detail}"))
}

/// Arbitrates `joint` (module doc) on the account's `snapshot` and `limits`, held to
/// `frame_budget`.
///
/// # Errors
///
/// [`PlanError::Internal`] when the table cannot be decided or the kernel refuses its inputs.
pub(super) fn arbitrate_joint(
    judgment: &Judgment,
    joint: &[Joint<'_>],
    (snapshot, limits): (&AccountSnapshot, &ConcentrationLimits),
    frame_budget: usize,
    now: i64,
) -> Result<Arbitrated, PlanError> {
    let mut triggers: BTreeMap<&str, usize> = BTreeMap::new();
    for request in joint.iter().filter(|request| !request.starter) {
        *triggers
            .entry(request.entry.instrument.as_str())
            .or_default() += 1;
    }
    let mut ctxs: Vec<ArbCtx> = joint
        .iter()
        .map(|request| {
            let others = triggers
                .get(request.entry.instrument.as_str())
                .copied()
                .unwrap_or(0)
                - usize::from(!request.starter);
            ArbCtx {
                starter: request.starter,
                trigger_same_instrument: others > 0,
                claimed_earlier: false,
                beyond_budget: false,
                denial: None,
                competing: false,
            }
        })
        .collect();
    // 1. Who enters the allocation, one request at a time: what passes claims its instrument.
    let mut claimed: BTreeMap<&str, &CandidateId> = BTreeMap::new();
    let mut stopped: BTreeMap<usize, Verdict> = BTreeMap::new();
    for (index, request) in joint.iter().enumerate() {
        let instrument = request.entry.instrument.as_str();
        ctxs[index].claimed_earlier = claimed.contains_key(instrument);
        let decided = decide(judgment, std::slice::from_ref(&ctxs[index]), now)?;
        let Some(decided) = decided.first() else {
            return Err(internal("the arbitration decided no subject"));
        };
        match row_of(decided).1 {
            Some(SUPERSEDED) => {
                stopped.insert(index, Verdict::Superseded);
            }
            Some(TAKEN) => {
                let earlier = claimed
                    .get(instrument)
                    .map(|candidate| (*candidate).clone())
                    .ok_or_else(|| internal("a taken instrument nobody claimed"))?;
                stopped.insert(index, Verdict::Taken(earlier));
            }
            _ => {
                claimed.insert(instrument, &request.entry.draft.candidate_id);
            }
        }
    }
    // 2. The kernel: the survivors, the frame budget, the kept ones again.
    let survivors: Vec<usize> = (0..joint.len())
        .filter(|index| !stopped.contains_key(index))
        .collect();
    let requests: Vec<ArbitrationRequest> = survivors
        .iter()
        .map(|&index| joint[index].request.clone())
        .collect();
    let mut allocation = None;
    let mut keep = 0;
    if !requests.is_empty() {
        let full = arbitrate(snapshot, &requests, limits).map_err(internal)?;
        keep = within_budget(&full, frame_budget);
        allocation = if keep == requests.len() {
            Some(full)
        } else if keep > 0 {
            Some(arbitrate(snapshot, &requests[..keep], limits).map_err(internal)?)
        } else {
            None
        };
    }
    let kept: Vec<&Prepared<'_>> = survivors[..keep]
        .iter()
        .map(|&index| joint[index].entry)
        .collect();
    let mut grants: BTreeMap<usize, (Grant, Option<CandidateId>)> = BTreeMap::new();
    for (position, &index) in survivors.iter().enumerate() {
        if position >= keep {
            ctxs[index].beyond_budget = true;
            continue;
        }
        let Some(allocation) = allocation.as_ref() else {
            return Err(internal("a kept request without an allocation"));
        };
        let grant = allocation
            .grants()
            .get(position)
            .filter(|grant| grant.request_id().as_str() == joint[index].entry.intent_id)
            .ok_or_else(|| internal("the allocation does not follow the request order"))?
            .clone();
        let competing = match grant.denial() {
            // A trigger's denial asks whether it alone would have been granted (the tag never
            // asked it of a starter).
            Some(denial) if !joint[index].starter => Contest {
                entries: &kept,
                requests: &requests[..keep],
                allocation,
                snapshot,
                limits,
            }
            .competitor(position, denial)?,
            _ => None,
        };
        ctxs[index].denial = grant.denial();
        ctxs[index].competing = competing.is_some();
        grants.insert(index, (grant, competing));
    }
    // 3. Every request again, its allocation stated.
    let decided = decide(judgment, &ctxs, now)?;
    let mut verdicts = BTreeMap::new();
    for (index, (request, decided)) in joint.iter().zip(&decided).enumerate() {
        let (row, code) = row_of(decided);
        let verdict = match (code, stopped.remove(&index), grants.remove(&index)) {
            (Some(SUPERSEDED), Some(Verdict::Superseded), None) => Verdict::Superseded,
            (Some(TAKEN), Some(Verdict::Taken(earlier)), None) => Verdict::Taken(earlier),
            (Some(BACKPRESSURE), None, None) if ctxs[index].beyond_budget => Verdict::Backpressure,
            (Some(code), None, Some((grant, competing)))
                if grant.denial().map(DenialReason::code) == Some(code) =>
            {
                let competing = competing.filter(|_| {
                    decided
                        .independent
                        .iter()
                        .any(|row| row.code.as_deref() == Some("COMPETING_OPPORTUNITY"))
                });
                Verdict::Arbitrated { grant, competing }
            }
            (None, None, Some((grant, competing))) if grant.is_granted() => {
                Verdict::Arbitrated { grant, competing }
            }
            _ => defect(row, "the arbitration's row and the allocation disagree"),
        };
        verdicts.insert(request.entry.intent_id.clone(), verdict);
    }
    Ok(Arbitrated {
        verdicts,
        allocation,
    })
}
