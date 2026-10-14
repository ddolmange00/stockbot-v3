//! A held lot as a subject of its machines (`exit`, so far on a print): the event it is judged
//! on and the host's arms for it — each predicate the catalogue says the host supplies, one Rust
//! expression over the lot's books, memory and gates.

use std::collections::BTreeMap;

use stock_features::{DecisionPrice, Subject, SubjectAnchors, params};
use stock_judge::columns::input_missing;
use stock_position::PositionPhase;

use super::super::{Grid, InstrumentGates, ManagedLot, PmPackage, deadline_passed};
use super::{Family, Number, StateArm, Truth, truth};

/// One held lot judged on one event.
pub(in crate::composition::manage) struct LotCtx<'a> {
    /// The lot.
    pub(super) lot: &'a ManagedLot,
    /// Its package.
    pub(super) package: &'a PmPackage,
    /// Its instrument's gates.
    pub(super) instrument: &'a InstrumentGates,
    /// The price the event carries (a print, a bar's close), when it carries one.
    pub(super) price: Option<DecisionPrice>,
    /// The observe step's LIVE-12 3b verdict: the event's price cannot be a trade on the lot's
    /// basis.
    pub(super) suspected: bool,
    /// The decision instant.
    pub(super) now: i64,
}

impl Family for LotCtx<'_> {
    const FEATURES: &'static [&'static str] = &[];

    fn supplied(name: &str) -> Option<Truth<Self>> {
        match name {
            "deadline_passed" => truth(|c, _| Ok(deadline_passed(c.lot, c.now))),
            "price_suspected" => truth(|c, _| Ok(c.suspected)),
            "lot_holds_shares" => truth(|c, _| Ok(c.lot.state.qty().raw() > 0)),
            "lot_exiting_or_terminal" => truth(|c, _| {
                let phase = c.lot.state.phase();
                Ok(phase == PositionPhase::Exiting || phase.is_terminal())
            }),
            "accumulate_lot" => truth(|c, _| Ok(matches!(c.package.grid, Grid::Accumulate))),
            "ca_suspect_active" => truth(|c, _| Ok(c.lot.memory.ca_suspect_since.is_some())),
            "held_entry_withdrawal" => {
                truth(|c, _| {
                    let profile = c
                        .lot
                        .memory
                        .ladder
                        .as_ref()
                        .is_some_and(|ladder| ladder.profile_leg_ttl_sessions.is_some());
                    let entry_open = c
                        .lot
                        .state
                        .entry()
                        .is_some_and(|entry| entry.status().is_open());
                    Ok(c.instrument.entry_hold
                        && profile
                        && c.lot.state.qty().raw() <= 0
                        && entry_open)
                })
            }
            _ => None,
        }
    }

    fn state(name: &str) -> Option<StateArm<Self>> {
        match name {
            "stop" => Some(StateArm::Number(|c, _| {
                c.lot.state.stop().ok_or_else(|| input_missing("package"))
            })),
            "avg_price" => Some(StateArm::Number(|c, _| Ok(c.lot.state.avg_price()))),
            _ => None,
        }
    }

    fn param(_name: &str) -> Option<Number<Self>> {
        None
    }

    fn subject(&self) -> Subject {
        let lot = self.lot;
        let mut subject_params = BTreeMap::new();
        subject_params.insert(
            params::INVALIDATION_BUFFER_BPS,
            self.package
                .invalidation
                .map_or(0, |policy| i64::from(policy.buffer_bps)),
        );
        Subject {
            market: lot.market(),
            instrument: lot.instrument().to_owned(),
            session: None,
            anchors: SubjectAnchors {
                first_fill_ns: lot.memory.first_fill_ns,
                entry_date: lot.memory.entry_date,
                stop: lot.state.stop(),
                avg_price: Some(lot.state.avg_price()),
                x: lot.memory.entry_structure_lo,
                h: lot.state.initial_stop(),
                pivot: lot.memory.breakout.map(|mark| mark.pivot),
                decision_price: self.price,
                ..SubjectAnchors::default()
            },
            params: subject_params,
        }
    }
}
