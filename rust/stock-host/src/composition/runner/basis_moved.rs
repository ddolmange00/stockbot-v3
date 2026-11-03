//! An unfilled candidate whose instrument's price basis moved since its scenario
//! (OVERHAUL-1103 O-21).
//!
//! A candidate's scenario — `E`, `X`, `H`, its ladder — is stated in the prices of the lane it was
//! built on, and is never rebuilt when a corporate action re-bases that lane (the discovery's
//! revisions rebuild on a restated D1 bar only, `discovery/scenario.rs` `s4`); held lots are
//! re-based (LIVE-12, `Runner::corporate_actions`), a waiting scenario was not. From the action's
//! ex-date the market trades on the new basis while the scenario still states the old one: a 5:1
//! split leaves a buy limit five times the market, a 0.9 bonus issue one 11 % above it — a resting
//! batch or a trigger would buy there.
//!
//! Each deciding tick, before the scan and the planning pass, every open candidate of a scenario
//! not yet filled — `WATCH`, `ARMED`, `TRIGGERED` or `ORDER_PENDING` — is read against its
//! instrument's price-moving corporate actions as knowable now (the `corporate_actions.v1` ledger
//! the price basis reads, `PriceBasisBook::basis_moves`: a split or reverse split, a bonus issue,
//! a capital reduction, a rights issue, a spin-off; a cash dividend moves no scenario). One whose
//! ex-date came after the session its scenario was made in (its ready instant's market-local
//! date) and has begun:
//!
//! * a candidate whose own entry rests at the venue (`ORDER_PENDING`): management withdraws the
//!   entry (`LADDER_ENTRY_BASIS_MOVED`, `ManageRuntime::withdraw_basis_moved`) and closes it, the
//!   hard-stop path's moves;
//! * any other: closed at once, `STRUCTURE_LOST` with the close code [`SCENARIO_BASIS_MOVED`] and
//!   the action as evidence — the planned rungs of a starter lot written off, nothing sold (not
//!   `THESIS_INVALIDATED`: the action did not contradict the thesis, it voided its numbers).
//!
//! Closed, not rebuilt: the scenario's levels and the setup's own detection were read on the old
//! lane, and a rebuild by the factory is what discovery makes anyway of the next view on the
//! re-based lane — a new candidate, judged from the start. A ledger that does not read for the
//! instrument closes nothing and says so (`CORPORATE_ACTIONS_NOT_READ`, once an instrument a
//! tick); no ledger read for the market at all is nothing known, and closes nothing.

use std::collections::{BTreeMap, BTreeSet};

use stock_domain::candidate::{CandidateId, CandidateState, CandidateTerminalReason};
use stock_domain::entry::EntryState;
use stock_domain::market::MarketId;
use stock_domain::time::Pit4;

use super::super::derive_basis::BasisMove;
use super::super::scan::{EntryIntentDraft, ScanOutput};
use super::{Gathered, Result, Runner, TickReport, local_date};

/// The close code of a candidate whose instrument's price basis moved since its scenario
/// (module doc).
pub const SCENARIO_BASIS_MOVED: &str = "SCENARIO_BASIS_MOVED";

/// `Date32` of a date: days since 1970-01-01.
fn date32(date: chrono::NaiveDate) -> i32 {
    let epoch = chrono::NaiveDate::from_ymd_opt(1970, 1, 1).expect("the epoch");
    i32::try_from(date.signed_duration_since(epoch).num_days()).unwrap_or(i32::MAX)
}

/// The first of `moves` whose ex-date is after `scenario_day` and at or before `today` (`Date32`):
/// the action the scenario does not state.
pub(super) fn moved_since(
    moves: &[BasisMove],
    scenario_day: i32,
    today: i32,
) -> Option<&BasisMove> {
    moves
        .iter()
        .find(|moved| moved.ex_day > scenario_day && moved.ex_day <= today)
}

impl Runner {
    /// Closes, or withdraws and closes, each unfilled candidate whose instrument's price basis
    /// moved since its scenario (module doc).
    pub(super) fn close_basis_moved(
        &mut self,
        at: Pit4,
        gathered: &mut Gathered,
        drafts: &mut Vec<EntryIntentDraft>,
        report: &mut TickReport,
    ) -> Result<()> {
        let now_ns = at.decision_at_ns();
        // Each market's price basis stamp: an instrument's actions are resolved again only when
        // it moved (a ledger read that changed something, a row become knowable) — not every
        // tick for every candidate.
        let stamps: BTreeMap<&'static str, u64> = [MarketId::Kr, MarketId::Us]
            .into_iter()
            .map(|market| (market.code(), self.price_basis().stamp(market, now_ns)))
            .collect();
        let mut close: Vec<(CandidateId, String)> = Vec::new();
        let mut withdraw: BTreeSet<String> = BTreeSet::new();
        for record in self.scan.candidates().iter() {
            if !record.is_open() || record.state() != CandidateState::ScenarioReady {
                continue;
            }
            let entry = record.entry();
            if !matches!(
                entry,
                Some(
                    EntryState::Watch
                        | EntryState::Armed
                        | EntryState::Triggered
                        | EntryState::OrderPending
                )
            ) {
                continue;
            }
            let Some(ready_ns) = record.ready_at_ns() else {
                continue;
            };
            let instrument = record.id().instrument_id();
            let Some(market) = self.markets.get(instrument).copied() else {
                continue;
            };
            let stamp = stamps.get(market.code()).copied().unwrap_or_default();
            if self
                .basis_moves
                .get(instrument)
                .is_none_or(|(held, _)| *held != stamp)
            {
                let known = match self.price_basis().basis_moves(market, instrument, now_ns) {
                    Some(Ok(found)) => Some(found),
                    // Said once a stamp: the next is read when the ledger moves.
                    Some(Err(error)) => {
                        report.refuse(
                            "basis_moved",
                            "CORPORATE_ACTIONS_NOT_READ",
                            format!("{instrument}: {error}"),
                        );
                        None
                    }
                    None => None,
                };
                self.basis_moves
                    .insert(instrument.to_owned(), (stamp, known));
            }
            let Some((_, Some(found))) = self.basis_moves.get(instrument) else {
                continue;
            };
            let scenario_day = date32(local_date(market, ready_ns));
            let today = date32(local_date(market, now_ns));
            let Some(moved) = moved_since(found, scenario_day, today) else {
                continue;
            };
            if entry == Some(EntryState::OrderPending) {
                withdraw.insert(record.id().as_str().to_owned());
            } else {
                close.push((
                    record.id().clone(),
                    format!(
                        "ca:{}:{}:{}",
                        moved.kind,
                        moved.ex_day,
                        moved.price_factor.as_deref().unwrap_or("unresolved")
                    ),
                ));
            }
        }
        if !withdraw.is_empty() {
            let mut seq = self.seq;
            match self.manage.withdraw_basis_moved(&withdraw, &mut seq, at) {
                Ok(batch) => {
                    self.seq = seq;
                    self.absorb(batch, at, gathered, report);
                }
                Err(error) => report.refuse("manage.withdraw_basis_moved", error.code(), &error),
            }
        }
        for (candidate, evidence) in close {
            match self
                .scan
                .close_candidate(&candidate, CandidateTerminalReason::StructureLost, at)
            {
                Ok(ScanOutput::CandidateClosed {
                    id,
                    why,
                    mut evidence_refs,
                }) => {
                    evidence_refs.push(format!("close_code:{SCENARIO_BASIS_MOVED}"));
                    evidence_refs.push(evidence);
                    let closed = ScanOutput::CandidateClosed {
                        id,
                        why,
                        evidence_refs,
                    };
                    self.scan_outputs(vec![closed], now_ns, gathered, drafts, report);
                }
                Ok(output) => self.scan_outputs(vec![output], now_ns, gathered, drafts, report),
                Err(error) => report.refuse("scan.close_candidate", error.code(), &error),
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{BasisMove, moved_since};

    fn moved(ex_day: i32, kind: &'static str) -> BasisMove {
        BasisMove {
            ex_day,
            kind,
            price_factor: Some("1/5".to_owned()),
        }
    }

    /// The action a scenario does not state: ex-date after the scenario's session, begun by today.
    #[test]
    fn only_an_action_after_the_scenario_and_begun_by_today_moved_it() {
        let moves = [moved(100, "SPLIT"), moved(110, "BONUS_ISSUE")];
        assert_eq!(moved_since(&moves, 99, 100).map(|m| m.kind), Some("SPLIT"));
        assert_eq!(moved_since(&moves, 100, 109), None, "made on the ex-date");
        assert_eq!(
            moved_since(&moves, 100, 110).map(|m| m.kind),
            Some("BONUS_ISSUE")
        );
        assert_eq!(moved_since(&moves, 105, 108), None, "not begun yet");
        assert_eq!(moved_since(&[], 0, 1_000), None);
    }
}
