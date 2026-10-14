//! A rung of a held lot as a subject of the ladder machine (design appendix D): a ladder leg, the
//! main entry, a pyramid add, by its index in the lot's plan. Its state is the rung's status in
//! the reducer's ledger — a row only acts on it, the reducer moves it. The ladder's effects are
//! the rung's own (a write-off, a cancel, an add asked), so its decisions are applied per rung,
//! not through compose's lot-level effects.

use std::collections::BTreeMap;

use stock_features::{Subject, SubjectAnchors};
use stock_judge::machines::RungState;
use stock_position::{PositionPhase, RungKind, RungStatus};

use super::super::ManagedLot;
use super::{Family, Number, StateArm, Truth, truth};

/// One rung of one lot judged on one event.
pub(in crate::composition::manage) struct RungCtx<'a> {
    /// The lot.
    pub(super) lot: &'a ManagedLot,
    /// The rung's index in the lot's plan.
    pub(super) index: usize,
    /// Its kind.
    pub(super) kind: RungKind,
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

/// The rungs of `lot`'s plan as subjects, with their states, in plan order.
pub(super) fn rungs(lot: &ManagedLot) -> Vec<(RungCtx<'_>, RungState)> {
    lot.state
        .ladder()
        .rungs()
        .iter()
        .enumerate()
        .map(|(index, rung)| {
            (
                RungCtx {
                    lot,
                    index,
                    kind: rung.kind(),
                },
                rung_state(rung.status()),
            )
        })
        .collect()
}

impl Family for RungCtx<'_> {
    fn features(_machine: &str, _event: &str) -> &'static [&'static str] {
        &[]
    }

    fn supplied(name: &str) -> Option<Truth<Self>> {
        match name {
            // ── the rung ──
            "rung_is_leg" => truth(|c, _| Ok(c.kind == RungKind::Ladder)),
            "rung_is_main" => truth(|c, _| Ok(c.kind == RungKind::Main)),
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
