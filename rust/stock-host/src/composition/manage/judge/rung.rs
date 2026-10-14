//! A rung of a held lot as a subject of the ladder machine (design appendix D): a ladder leg, the
//! main entry, a pyramid add — by its index in the lot's plan — or the lot's own entry order. Its
//! state is the rung's status in the reducer's ledger (the entry's is its order's): a row only
//! acts on it, the reducer moves it. The ladder's effects are the rung's own (a write-off, a
//! cancel, an add asked), so its decisions are applied per rung, not through compose's lot-level
//! effects.

use std::collections::BTreeMap;

use stock_features::{Sources, Subject, SubjectAnchors};
use stock_judge::columns::input_missing;
use stock_judge::machines::{Ladder, RungState};
use stock_judge::{Action, Machine, Outcome, decide_batch};
use stock_position::{PositionPhase, RungKind, RungStatus};

use super::super::{CancelReason, ManageError, ManagedLot, PmPackage};
use super::{Family, Judgment, Number, StateArm, Truth, matrix, truth};

/// Which rung a subject is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum RungRef {
    /// A rung of the lot's plan, by its index.
    Plan(usize),
    /// The lot's own entry order.
    Entry,
}

/// One rung of one lot judged on one event.
pub(in crate::composition::manage) struct RungCtx<'a> {
    /// The lot.
    pub(super) lot: &'a ManagedLot,
    /// Its package, when the event judges with it (a drain does not: its cancels need none).
    package: Option<&'a PmPackage>,
    /// The rung.
    pub(super) rung: RungRef,
    /// A plan rung's kind; `None` for the entry.
    kind: Option<RungKind>,
}

impl RungCtx<'_> {
    /// The intent id of the rung's order, when one was sent.
    pub(super) fn intent(&self) -> Option<String> {
        let state = &self.lot.state;
        let order = match self.rung {
            RungRef::Plan(index) => state.ladder().rung(index)?.order()?,
            RungRef::Entry => state.entry()?.order(),
        };
        Some(order.order_id().as_str().to_owned())
    }
}

/// The ladder machine's state of a rung's status.
pub(super) const fn rung_state(status: RungStatus) -> RungState {
    match status {
        RungStatus::Planned => RungState::Planned,
        RungStatus::Working => RungState::Working,
        RungStatus::CancelPending => RungState::CancelPending,
        RungStatus::Filled => RungState::Filled,
        RungStatus::Reaped => RungState::Reaped,
        RungStatus::Discarded => RungState::Discarded,
    }
}

/// The rungs of `lot`'s plan in plan order, then its entry order, as subjects with their states,
/// judged with `package`.
pub(super) fn rungs<'a>(
    lot: &'a ManagedLot,
    package: Option<&'a PmPackage>,
) -> Vec<(RungCtx<'a>, RungState)> {
    let plan = lot
        .state
        .ladder()
        .rungs()
        .iter()
        .enumerate()
        .map(|(index, rung)| {
            (
                RungCtx {
                    lot,
                    package,
                    rung: RungRef::Plan(index),
                    kind: Some(rung.kind()),
                },
                rung_state(rung.status()),
            )
        });
    let entry = lot.state.entry().map(|entry| {
        (
            RungCtx {
                lot,
                package,
                rung: RungRef::Entry,
                kind: None,
            },
            rung_state(entry.status()),
        )
    });
    plan.chain(entry).collect()
}

/// One rung's decided row and actions on an event.
pub(super) struct RungActions {
    /// The rung.
    pub(super) rung: RungRef,
    /// The intent id of its order, when one was sent.
    pub(super) intent: Option<String>,
    /// The row that decided.
    pub(super) row: String,
    /// Its actions.
    pub(super) actions: Vec<Action>,
}

/// The ladder machine on `event` over `lot`'s rungs (`rungs`, judged with `package`) and `sources`
/// (the event's lanes): each rung a row acts on, with its actions, in plan order then the entry.
/// The ladder's rows read nothing unknown (the rungs' kinds and states, the lot's books, the
/// package's axis): a rung left undecided refuses the call.
pub(super) fn ladder_on(
    judgment: &Judgment,
    lot: &ManagedLot,
    package: Option<&PmPackage>,
    event: &'static str,
    sources: Sources,
    now: i64,
) -> Result<Vec<RungActions>, ManageError> {
    let (contexts, states): (Vec<RungCtx<'_>>, Vec<_>) = rungs(lot, package).into_iter().unzip();
    if contexts.is_empty() {
        return Ok(Vec::new());
    }
    let subjects: Vec<stock_judge::Subject<Ladder>> = states
        .into_iter()
        .map(|state| stock_judge::Subject {
            state,
            event: Some(event.to_owned()),
        })
        .collect();
    let judged = matrix(judgment, Ladder::ID, event, &contexts, sources, now)?;
    let decided = decide_batch(&judgment.set().ladder, &subjects, &judged.atoms)?;
    let mut acted = Vec::new();
    for (ctx, decided) in contexts.iter().zip(decided) {
        match decided.chain {
            Outcome::Decided(decision) => {
                if !decision.actions.is_empty() {
                    acted.push(RungActions {
                        rung: ctx.rung,
                        intent: ctx.intent(),
                        row: decision.row,
                        actions: decision.actions,
                    });
                }
            }
            Outcome::Unjudged { row, .. } => {
                return Err(ManageError::Judgment(format!(
                    "ladder.{row} on `{event}` is undecided for a rung: its rows read nothing \
                     unknown"
                )));
            }
        }
    }
    Ok(acted)
}

/// The cancel reason a row's `cancel(CODE)` names.
pub(super) fn cancel_reason(code: &str) -> Result<CancelReason, ManageError> {
    CancelReason::ALL
        .into_iter()
        .find(|reason| reason.code() == code)
        .ok_or_else(|| ManageError::Judgment(format!("a row cancels `{code}`, no cancel reason")))
}

impl Family for RungCtx<'_> {
    fn features(_machine: &str, _event: &str) -> &'static [&'static str] {
        &[]
    }

    fn supplied(name: &str) -> Option<Truth<Self>> {
        match name {
            // ── the rung ──
            "rung_is_leg" => truth(|c, _| Ok(c.kind == Some(RungKind::Ladder))),
            "rung_is_main" => truth(|c, _| Ok(c.kind == Some(RungKind::Main))),
            // ── the lot ──
            "x_model" => truth(|c, _| {
                Ok(c.package
                    .ok_or_else(|| input_missing("package"))?
                    .invalidation
                    .is_some())
            }),
            "contradicted" => truth(|c, _| Ok(c.lot.memory.contradicted)),
            "unknown_recovery" => {
                truth(|c, _| Ok(c.lot.state.phase() == PositionPhase::UnknownRecovery))
            }
            _ => None,
        }
    }

    fn state(_name: &str) -> Option<StateArm<Self>> {
        None
    }

    fn param(_name: &str) -> Option<Number<Self>> {
        None
    }

    fn subject(&self) -> Subject {
        let lot = self.lot;
        Subject {
            market: lot.market(),
            instrument: lot.instrument().to_owned(),
            session: None,
            anchors: SubjectAnchors {
                first_fill_ns: lot.memory.first_fill_ns,
                stop: lot.state.stop(),
                avg_price: Some(lot.state.avg_price()),
                ..SubjectAnchors::default()
            },
            params: BTreeMap::new(),
        }
    }
}
