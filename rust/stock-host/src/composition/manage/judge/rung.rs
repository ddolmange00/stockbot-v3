//! A rung of a held lot as a subject of the ladder machine (design appendix D): a ladder leg, the
//! main entry, a pyramid add — by its index in the lot's plan — or the lot's own entry order. Its
//! state is the rung's status in the reducer's ledger (the entry's is its order's): a row only
//! acts on it, the reducer moves it. The ladder's effects are the rung's own (a write-off, a
//! cancel, an add asked), so its decisions are applied per rung, not through compose's lot-level
//! effects.

use std::collections::BTreeMap;

use stock_features::{Subject, SubjectAnchors};
use stock_judge::machines::RungState;
use stock_position::{PositionPhase, RungKind, RungStatus};

use super::super::{CancelReason, ManageError, ManagedLot};
use super::{Family, Number, StateArm, Truth, truth};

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

/// The rungs of `lot`'s plan in plan order, then its entry order, as subjects with their states.
pub(super) fn rungs(lot: &ManagedLot) -> Vec<(RungCtx<'_>, RungState)> {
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
                rung: RungRef::Entry,
                kind: None,
            },
            rung_state(entry.status()),
        )
    });
    plan.chain(entry).collect()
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
