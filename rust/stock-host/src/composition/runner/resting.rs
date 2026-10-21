//! The planning pass (FIX-1021 A3, 정민님 2026-10-21 "애초에 시나리오 세우고 주문 걸어두는거
//! 아니야?" · "그냥 지정가 걸어두면 사지는거 아니냐"): an entry whose kind rests
//! (`plan::EntryKind::Resting` — pull-limit, pull-reclaim, reversal, retest, breakout-pullback)
//! is placed ahead as a `DAY` limit at its scenario's `E` and left to the exchange; nothing
//! re-decides it per tick.
//!
//! # When
//!
//! On every deciding tick inside its market's entry window — the pre-open order window
//! (`extended_hours::pre_open_window`: KR from 08:30, the US pre-market; the limit rests for the
//! opening auction) and the regular session until a minute before its end — each candidate is
//! judged once per session and scenario revision per account ([`PassSeen`]): the first tick of the
//! window is the day's batch, a scenario made or revised later is judged the tick it appears. A
//! `DAY` limit dies with its session (the clock withdraws it a minute before the close,
//! `ENTRY_WINDOW_CLOSED`, and the candidate goes back to `WATCH`): the next session's batch places
//! it again while its scenario lives. A refusal waits for the next session or revision — except
//! the account's broker truth or its link's room (`TRUTH_*`, `OUTBOX_BACKPRESSURE`) and an account
//! not ready, which the next tick judges again (`Runner::mark_pass_judged`).
//!
//! # Which (정민님 2026-10-21 "C까지 하니까 종목수가 너무 많아지는 것 같다", the sector caps)
//!
//! The market's open candidates waiting for or at their entry (`WATCH`, `ARMED`, `TRIGGERED`,
//! `ORDER_PENDING` — a filled one frees its seat), not parked below the grade floor, whose list
//! grade is one [`RestingPolicy::grades`] names (A and B by default; the list preview's grade, the
//! desk's), whose card's playbook rests, ranked by the standing order (`plan::standing_order`:
//! grade, the sector composite, the score — the one the standing capital rank orders by), are
//! taken sector by sector (an unclassified name is one `UNCLASSIFIED` bucket under the same caps):
//! the best [`RestingPolicy::plan_per_sector`] keep a planned scenario, and of those the best
//! [`RestingPolicy::resting_per_sector`] rest a limit. Ranks below wait with their scenario and no
//! order; one is promoted at a later batch when a resting seat frees (the candidate above it
//! filled, invalidated or expired). A candidate whose instrument showed no view in this process
//! has no list preview yet and is not placed ([`RestingPass::no_preview`]). The pass selects; it
//! adds no gate on the order's path — the planner judges every draft as any trigger. The pass is a
//! resting kind's one way in: a trigger the scan made this tick of a candidate whose playbook
//! rests but that holds no resting seat (graded out, or past the seats) is released unplanned
//! ([`RESTING_UNSEATED`]), so neither a grade C nor a sixth name of a sector enters by the scan.
//!
//! # How
//!
//! The draft is the trigger the entry machine would make now (`ScanRuntime::resting_draft`: the
//! candidate's latest waiting decision's read set, decided at the tick), the record moved to
//! `TRIGGERED` when the Shadow account plans it, so capital's calls follow as for any trigger.
//! Each account plans its own (FIX-1021 A8): a paper account whose Shadow account ordered, or
//! refused, the same candidate plans it on its own ledger (`plan::own_book`), drafted for it alone
//! ([`Runner::pass_accounts`]); one account's refusal never holds the other's.

use std::collections::{BTreeMap, BTreeSet};

use chrono::NaiveDate;
use serde::Serialize;
use stock_data::calendar::{MarketCalendar, SessionState};
use stock_domain::entry::EntryState;
use stock_domain::market::MarketId;
use stock_domain::time::Pit4;

use super::super::plan::{ENTRY_CLOSE_LEAD_NS, EntryKind, RESTING_DRAFT, standing_order};
use super::super::scan::EntryIntentDraft;
use super::{AccountRead, Runner, TickReport, local_date};

/// The planning pass's settings (module doc, "Which"): the deploy's `runner.resting`
/// (`shadow_config.rs`), one setting to widen without a rebuild.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RestingPolicy {
    /// The list grades the pass places, `A` … `D`.
    pub grades: BTreeSet<String>,
    /// Per sector, the best-ranked candidates that keep a planned scenario.
    pub plan_per_sector: usize,
    /// Per sector, the best-ranked of those that rest a limit.
    pub resting_per_sector: usize,
    /// Whether a scan trigger of a resting playbook without a resting seat is released unplanned
    /// ([`RESTING_UNSEATED`]) — always in a deployment (no setting reads it); only a test of the
    /// scan's own trigger path turns it off ([`RestingPolicy::keeping_scan_triggers`]).
    pub release_unseated: bool,
}

/// The grades the pass places by default (정민님 2026-10-21: A and B).
pub const RESTING_GRADES: [&str; 2] = ["A", "B"];
/// The candidates per sector that keep a planned scenario by default.
pub const PLAN_PER_SECTOR: usize = 5;
/// The candidates per sector that rest a limit by default.
pub const RESTING_PER_SECTOR: usize = 3;

impl Default for RestingPolicy {
    fn default() -> RestingPolicy {
        RestingPolicy {
            grades: RESTING_GRADES.iter().map(|grade| (*grade).to_owned()).collect(),
            plan_per_sector: PLAN_PER_SECTOR,
            resting_per_sector: RESTING_PER_SECTOR,
            release_unseated: true,
        }
    }
}

impl RestingPolicy {
    /// A policy of `grades` (each `A`, `B`, `C` or `D`, at least one) with `resting_per_sector`
    /// resting limits among `plan_per_sector` planned scenarios per sector.
    ///
    /// # Errors
    ///
    /// A grade outside `A`–`D`, none, or more resting than planned.
    pub fn new(
        grades: impl IntoIterator<Item = String>,
        plan_per_sector: usize,
        resting_per_sector: usize,
    ) -> Result<RestingPolicy, String> {
        let grades: BTreeSet<String> = grades.into_iter().collect();
        if grades.is_empty() {
            return Err("runner.resting.grades names no grade".to_owned());
        }
        if let Some(grade) = grades
            .iter()
            .find(|grade| !matches!(grade.as_str(), "A" | "B" | "C" | "D"))
        {
            return Err(format!("runner.resting.grades: {grade} is no grade (A-D)"));
        }
        if resting_per_sector > plan_per_sector {
            return Err(format!(
                "runner.resting: {resting_per_sector} resting per sector over {plan_per_sector} \
                 planned"
            ));
        }
        Ok(RestingPolicy {
            grades,
            plan_per_sector,
            resting_per_sector,
            release_unseated: true,
        })
    }

    /// This policy with the scan's triggers of unseated resting playbooks kept on their own path
    /// (not released): for a test of that path alone, never a deployment.
    #[must_use]
    pub fn keeping_scan_triggers(mut self) -> RestingPolicy {
        self.release_unseated = false;
        self
    }
}

/// What the pass made of one market this tick ([`TickReport::resting`]).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct RestingPass {
    /// The market's code.
    pub market: &'static str,
    /// The candidates in a resting seat, best first.
    pub resting: Vec<String>,
    /// The candidates planned without an order (ranks past the resting seats, within the plan).
    pub planned: Vec<String>,
    /// The drafts the pass made this tick.
    pub drafted: usize,
    /// Candidates whose draft the pass could not make, with why.
    pub skipped: Vec<(String, String)>,
    /// Candidates with no list preview yet (no view of their instrument in this process): not
    /// judged.
    pub no_preview: usize,
    /// Scan triggers of a resting playbook without a resting seat, released unplanned
    /// ([`RESTING_UNSEATED`]).
    pub unseated: Vec<String>,
}

/// The why_not marker of a scan trigger the pass released unplanned: its candidate's playbook
/// rests and it holds no resting seat (module doc, "Which").
pub const RESTING_UNSEATED: &str = "CANDIDATE_RESTING_UNSEATED";

/// `(account, candidate)` → the session date and scenario revision the account judged it for.
pub(super) type PassSeen = BTreeMap<(String, String), (NaiveDate, u32)>;

/// Whether `calendar`'s market takes an entry at `now_ns` (module doc, "When"): its pre-open
/// order window, or the regular session a minute from its end.
pub(super) fn entry_window(calendar: &dyn MarketCalendar, now_ns: i64) -> bool {
    if crate::execution::extended_hours::in_pre_open_window(calendar, now_ns) {
        return true;
    }
    calendar.session_state(now_ns).ok() == Some(SessionState::Regular)
        && calendar
            .session_state(now_ns.saturating_add(ENTRY_CLOSE_LEAD_NS))
            .ok()
            == Some(SessionState::Regular)
}

/// Whether a candidate of list grade `grade` whose card is scored on `playbook` is one the pass
/// places under `policy` (module doc, "Which"): a grade the policy names, a playbook that rests.
pub(super) fn eligible(
    grade: Option<&str>,
    playbook: Option<stock_strategy::playbook::Playbook>,
    policy: &RestingPolicy,
) -> bool {
    grade.is_some_and(|grade| policy.grades.contains(grade))
        && playbook
            .and_then(EntryKind::of_playbook)
            .is_some_and(|kind| kind == EntryKind::Resting)
}

/// A ranked candidate's seat in its sector (module doc, "Which").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Seat {
    /// It rests a limit.
    Resting,
    /// It keeps its scenario, no order.
    Planned,
    /// Past the plan.
    Out,
}

/// The seats of `sectors` — the ranked candidates' sector keys, best first — under `policy`:
/// per sector the first [`RestingPolicy::resting_per_sector`] rest, the next up to
/// [`RestingPolicy::plan_per_sector`] are planned, the rest are out.
pub(super) fn seats<'a>(
    sectors: impl IntoIterator<Item = &'a str>,
    policy: &RestingPolicy,
) -> Vec<Seat> {
    let mut taken: BTreeMap<&str, usize> = BTreeMap::new();
    sectors
        .into_iter()
        .map(|sector| {
            let place = taken.entry(sector).or_insert(0);
            let seat = if *place < policy.resting_per_sector {
                Seat::Resting
            } else if *place < policy.plan_per_sector {
                Seat::Planned
            } else {
                Seat::Out
            };
            *place += 1;
            seat
        })
        .collect()
}

/// One ranked candidate of a market's pass.
struct Ranked {
    id: stock_domain::candidate::CandidateId,
    sector: String,
    revision: u32,
    entry: Option<EntryState>,
}

impl Runner {
    /// The planning pass of the tick (module doc): the drafts of the resting limits placed now,
    /// each planned by the accounts [`Runner::pass_accounts`] names for it (by its entry
    /// decision), added to `drafts` — the scan's triggers of the tick. A candidate the scan
    /// triggered keeps its seat and is the scan's draft's; one of a resting playbook without a
    /// seat is taken out of `drafts` and released unplanned ([`RESTING_UNSEATED`]). Returns how
    /// many drafts it appended (the last of `drafts`).
    pub(super) fn resting_pass(
        &mut self,
        reads: &[AccountRead],
        at: Pit4,
        drafts: &mut Vec<EntryIntentDraft>,
        report: &mut TickReport,
    ) -> usize {
        let now = at.decision_at_ns();
        self.pass_accounts.clear();
        let drafted: BTreeSet<String> = drafts
            .iter()
            .map(|draft| draft.candidate_id.as_str().to_owned())
            .collect();
        let mut placed_drafts = Vec::new();
        let mut unseated: BTreeSet<String> = BTreeSet::new();
        let mut markets: Vec<MarketId> = Vec::new();
        for read in reads {
            let market = read.key.market();
            if !markets.contains(&market) {
                markets.push(market);
            }
        }
        for market in markets {
            if !entry_window(self.composition.boot.calendar(market), now) {
                continue;
            }
            let date = local_date(market, now);
            // The accounts of the market that take new risk now; a past session's marks leave.
            let accounts: Vec<(String, bool, bool)> = reads
                .iter()
                .filter(|read| read.key.market() == market && read.new_risk.is_ok())
                .map(|read| (read.key.account_id().to_owned(), read.primary, read.is_shadow()))
                .collect();
            self.pass_seen.retain(|(account, _), (day, _)| {
                *day >= date || !accounts.iter().any(|(held, ..)| held == account)
            });
            let mut pass = RestingPass {
                market: market.code(),
                ..RestingPass::default()
            };
            let (ranked, graded_out) = self.resting_rank(market, &mut pass);
            let mut local: BTreeSet<String> = graded_out
                .into_iter()
                .filter(|id| drafted.contains(id))
                .collect();
            let placed = seats(
                ranked.iter().map(|ranked| ranked.sector.as_str()),
                &self.resting_policy,
            );
            for (ranked, seat) in ranked.iter().zip(placed) {
                let id = ranked.id.as_str().to_owned();
                match seat {
                    Seat::Out => {
                        if drafted.contains(&id) {
                            local.insert(id);
                        }
                        continue;
                    }
                    Seat::Planned => {
                        if drafted.contains(&id) {
                            local.insert(id.clone());
                        }
                        pass.planned.push(id);
                        continue;
                    }
                    Seat::Resting => pass.resting.push(id.clone()),
                }
                if drafted.contains(&id) {
                    continue;
                }
                let waiting = matches!(ranked.entry, Some(EntryState::Watch | EntryState::Armed));
                let mut needs: BTreeSet<String> = BTreeSet::new();
                let mut trigger = false;
                for (account, primary, shadow) in &accounts {
                    if self.pass_seen.get(&(account.clone(), id.clone()))
                        == Some(&(date, ranked.revision))
                    {
                        continue;
                    }
                    if !*shadow && !self.tradable(account, ranked.id.instrument_id()) {
                        continue;
                    }
                    if *primary {
                        // The primary account plans a candidate that waits; one it ordered or
                        // holds at its trigger is its own already.
                        if !waiting {
                            continue;
                        }
                        trigger = true;
                    }
                    needs.insert(account.clone());
                }
                if needs.is_empty() {
                    continue;
                }
                match self.scan.resting_draft(&ranked.id, at, self.seq, trigger) {
                    Ok((mut draft, last)) => {
                        self.seq = last;
                        draft.notes.push((RESTING_DRAFT, 1));
                        self.pass_accounts
                            .insert(draft.pin.entry_decision_id().to_owned(), needs);
                        placed_drafts.push(draft);
                        pass.drafted += 1;
                    }
                    Err(error) => pass.skipped.push((id, format!("{}: {error}", error.code()))),
                }
            }
            pass.unseated = local.iter().cloned().collect();
            if self.resting_policy.release_unseated {
                unseated.extend(local);
            }
            report.resting.push(pass);
        }
        // The scan's triggers without a seat leave unplanned (module doc, "Which").
        drafts.retain(|draft| !unseated.contains(draft.candidate_id.as_str()));
        for id in &unseated {
            let Some(candidate) = self
                .scan
                .candidates()
                .iter()
                .find(|record| record.id().as_str() == id.as_str())
                .map(|record| record.id().clone())
            else {
                continue;
            };
            if let Err(error) = self.scan.release_trigger(&candidate, RESTING_UNSEATED, at) {
                report.refuse("scan.release_trigger", error.code(), &error);
            }
        }
        let placed = placed_drafts.len();
        drafts.extend(placed_drafts);
        placed
    }

    /// The market's candidates the pass ranks (module doc, "Which"), in the standing order, and
    /// those of a resting playbook its grades leave out.
    fn resting_rank(
        &self,
        market: MarketId,
        pass: &mut RestingPass,
    ) -> (Vec<Ranked>, BTreeSet<String>) {
        let mut members = Vec::new();
        let mut graded_out = BTreeSet::new();
        for record in self.scan.candidates().iter() {
            let id = record.id();
            if !record.is_open()
                || record.state() != stock_domain::candidate::CandidateState::ScenarioReady
                || !matches!(
                    record.entry(),
                    Some(
                        EntryState::Watch
                            | EntryState::Armed
                            | EntryState::Triggered
                            | EntryState::OrderPending
                    )
                )
                || self.markets.get(id.instrument_id()) != Some(&market)
                || self.scan.is_parked(id.as_str())
            {
                continue;
            }
            let Some(scenario) = record.scenario() else {
                continue;
            };
            let (Some(preview), Some(basis)) = (
                self.list_previews.get(id.as_str()),
                self.rank_basis.get(id.as_str()),
            ) else {
                pass.no_preview += 1;
                continue;
            };
            if !eligible(
                preview.scores.grade.as_deref(),
                basis.playbook(),
                &self.resting_policy,
            ) {
                if basis
                    .playbook()
                    .and_then(EntryKind::of_playbook)
                    .is_some_and(|kind| kind == EntryKind::Resting)
                {
                    graded_out.insert(id.as_str().to_owned());
                }
                continue;
            }
            members.push((record, scenario, basis));
        }
        let inputs: Vec<_> = members
            .iter()
            .map(|(record, scenario, basis)| {
                basis.input(record.id().as_str(), scenario.coordinates().entry().scale())
            })
            .collect();
        let ranked = standing_order(&inputs, super::super::plan::UNCLASSIFIED_SECTOR)
            .into_iter()
            .map(|index| {
                let (record, scenario, basis) = &members[index];
                Ranked {
                    id: record.id().clone(),
                    sector: basis.sector_key().to_owned(),
                    revision: scenario.revision(),
                    entry: record.entry(),
                }
            })
            .collect();
        (ranked, graded_out)
    }

    /// Marks what `account`'s batch judged of the tick's drafts (module doc, "When"): a pass
    /// draft it planned and the planner decided — granted, refused, held for its truth — is
    /// judged for its session and revision; a refusal for the account's broker truth or its
    /// link's room (`TRUTH_*`, `OUTBOX_BACKPRESSURE`) is judged again next tick, whatever drafted
    /// it.
    pub(super) fn mark_pass_judged(
        &mut self,
        account: &str,
        market: MarketId,
        drafts: &[EntryIntentDraft],
        refusals: &[(String, String)],
        now_ns: i64,
    ) {
        let date = local_date(market, now_ns);
        let again: BTreeSet<&str> = refusals
            .iter()
            .filter(|(_, condition)| {
                condition.starts_with("TRUTH_") || condition.starts_with("OUTBOX_BACKPRESSURE")
            })
            .map(|(candidate, _)| candidate.as_str())
            .collect();
        for candidate in &again {
            self.pass_seen
                .remove(&(account.to_owned(), (*candidate).to_owned()));
        }
        for draft in drafts {
            let candidate = draft.candidate_id.as_str();
            if again.contains(candidate)
                || !self
                    .pass_accounts
                    .get(draft.pin.entry_decision_id())
                    .is_some_and(|accounts| accounts.contains(account))
            {
                continue;
            }
            self.pass_seen.insert(
                (account.to_owned(), candidate.to_owned()),
                (date, draft.scenario.revision()),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use stock_strategy::playbook::Playbook;

    use super::*;

    /// 정민님 2026-10-21 (A3 "섹터 상한"): seven A/B names of one sector, ranked → the best five
    /// keep a scenario and the best three of them rest a limit; another sector and the
    /// unclassified bucket each count their own seats under the same caps.
    #[test]
    fn seven_names_of_one_sector_plan_five_and_rest_three() {
        let policy = RestingPolicy::default();
        let sectors = [
            "SEMIS", "SEMIS", "BANKS", "SEMIS", "SEMIS", "UNCLASSIFIED", "SEMIS", "SEMIS", "SEMIS",
        ];
        let placed = seats(sectors, &policy);
        let of = |sector: &str| -> Vec<Seat> {
            sectors
                .iter()
                .zip(&placed)
                .filter(|(held, _)| **held == sector)
                .map(|(_, seat)| *seat)
                .collect()
        };
        assert_eq!(
            of("SEMIS"),
            [
                Seat::Resting,
                Seat::Resting,
                Seat::Resting,
                Seat::Planned,
                Seat::Planned,
                Seat::Out,
                Seat::Out
            ]
        );
        assert_eq!(of("BANKS"), [Seat::Resting]);
        assert_eq!(of("UNCLASSIFIED"), [Seat::Resting]);
        let wider = RestingPolicy::new(["A".to_owned()], 2, 1).unwrap();
        assert_eq!(
            seats(["SEMIS", "SEMIS", "SEMIS"], &wider),
            [Seat::Resting, Seat::Planned, Seat::Out]
        );
    }

    /// The lead's A/B rule (2026-10-21): the same resting scenario graded C or D places no order,
    /// graded A or B one; the grades are the policy's, one setting to widen. A playbook that does
    /// not rest (a breakout, an event, momentum) is never the pass's.
    #[test]
    fn only_a_and_b_rest_by_default_and_the_policy_widens_it() {
        let policy = RestingPolicy::default();
        for (grade, placed) in [("A", true), ("B", true), ("C", false), ("D", false)] {
            assert_eq!(
                eligible(Some(grade), Some(Playbook::Pull), &policy),
                placed,
                "{grade}"
            );
        }
        assert!(!eligible(None, Some(Playbook::Pull), &policy), "no grade");
        for playbook in [Playbook::Pull, Playbook::Rev, Playbook::Ret, Playbook::BrkPb] {
            assert!(eligible(Some("B"), Some(playbook), &policy), "{playbook:?}");
        }
        for playbook in [Playbook::Brk, Playbook::Evt, Playbook::Mom] {
            assert!(!eligible(Some("A"), Some(playbook), &policy), "{playbook:?}");
        }
        let wider = RestingPolicy::new(["A", "B", "C"].map(str::to_owned), 5, 3).unwrap();
        assert!(eligible(Some("C"), Some(Playbook::Pull), &wider));
        assert!(RestingPolicy::new(Vec::new(), 5, 3).is_err());
        assert!(RestingPolicy::new(["E".to_owned()], 5, 3).is_err());
        assert!(RestingPolicy::new(["A".to_owned()], 3, 5).is_err());
    }
}
