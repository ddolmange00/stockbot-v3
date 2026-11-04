//! The standing capital rank of an account's ready candidates (정민님 2026-10-21; `plan/rank.rs`
//! the table and the planner's check): computed here, from what the runner holds — the scan's
//! registry, the grade floor's parked set, each candidate's preview card and inputs
//! ([`RankBasis`], kept with its list preview on the same key), the latest print and ATR of each
//! instrument — and handed to the account's planner (`PlanInput::rank`).
//!
//! # The population
//!
//! The account's market's candidates that are open, `SCENARIO_READY` with an entry `WATCH`,
//! `ARMED` or `TRIGGERED`, not parked by the grade floor, tradable for the account, not on an
//! instrument the account holds or buys, and with a preview basis (a candidate whose instrument
//! showed no view since it turned ready has none yet: it is not ranked, and its trigger is judged
//! as before the rank).
//!
//! # Holds
//!
//! A candidate of the tick's own drafts holds nothing here (the batch arbitrates it). One that
//! triggered on an earlier tick and is still `TRIGGERED` (held for its broker truth) is at its
//! line. One waiting (`WATCH`, `ARMED`) is within reach when its instrument's latest print at or
//! before the decision is within `k` ATR of its `E` — `k` the package's `entry.t4_hold_zone_atr`
//! when it declares one, else 1 — the ATR the latest `HEALTHY` `FEATURE.atr_14` its views showed;
//! a print or an ATR not known holds nothing (`RANK_REACH_UNKNOWN`), never a guess. Within reach,
//! its hold is the planner's own first-tranche request (`plan::hold_request`) over the draft its
//! trigger would make now (`scan::draft_for` over its latest waiting decision, as the gate
//! preview's) — none before its first waiting decision of this process (`RANK_NO_WAITING_DECISION`).
//!
//! # Cost
//!
//! The order is computed again only when the population or a member's preview key moves
//! ([`RankCache`]); a hold is sized again only when its candidate's preview key or the account's
//! capital base moves. Nothing here reads a clock: the same inputs rank and hold the same.

use std::collections::{BTreeMap, BTreeSet};

use stock_domain::entry::EntryState;
use stock_domain::exec_mode::ExecutionMode;
use stock_domain::market::MarketId;
use stock_domain::numeric::Money;
use stock_domain::time::Pit4;
use stock_features::score_inputs::Reading;
use stock_position::arbitration::SectorId;

use super::super::plan::{
    HoldCard, InstrumentFacts, PlanAccount, PlanInput, PlanMarket, PlanPolicy, RankEntry, RankHold,
    RankInput, RankTable, SetupCapital, UNCLASSIFIED_SECTOR, hold_request, standing_order,
};
use super::super::scan::{DraftSource, draft_for};
use super::Runner;
use stock_features::Sources;

/// A list preview's key: `(scenario revision, last D1 bar end, story session, polled filings,
/// (grade record as-of, AI reading's newest row, the selection run's judged session))` — the card
/// reads the stock grade, the AI verdict and the D3 filter too, so a grade fill, an AI file or a
/// selection run that moves computes it again (audit 11-01: a card kept the verdict of before the
/// file, and the resting seats went to names the gate then refused).
pub(super) type PreviewKey = (u32, i64, Option<chrono::NaiveDate>, usize, (i64, i64, i64));

/// One ready candidate's standing-rank inputs (module doc), computed with its list preview.
#[derive(Clone)]
pub(super) struct RankBasis {
    /// The list preview's key it was computed on.
    pub(super) key: PreviewKey,
    /// The preview card, whole.
    card: HoldCard,
    /// Its instrument's sector.
    sector: Option<SectorId>,
    /// Its `rs_3m_vs_sector_pp`, read off the preview's sources.
    rs: Reading,
    /// Its ADV.
    adv: Option<Money>,
    /// The planner's facts of its instrument, without a view (`Runner::facts_at`).
    facts: InstrumentFacts,
}

/// A standing order's population — each member with its preview key — and its order.
type StandingOrder = (Vec<(String, PreviewKey)>, Vec<String>);

/// Each account's standing order and holds, kept while their inputs stand.
#[derive(Default)]
pub(super) struct RankCache {
    /// By account: the population with each member's preview key, and its order.
    orders: BTreeMap<String, StandingOrder>,
    /// By (account, candidate): the preview key and capital base its hold was sized on, and
    /// the hold.
    holds: BTreeMap<(String, String), (PreviewKey, i64, RankHold)>,
}

/// What the account's table is built for.
pub(super) struct RankFor<'a> {
    pub(super) account: &'a str,
    pub(super) market: MarketId,
    pub(super) planned: &'a PlanAccount,
    pub(super) policy: &'a PlanPolicy,
    pub(super) mode: ExecutionMode,
    pub(super) at: Pit4,
    /// The setup pairs' open lots of the account (`SetupCapital::open`).
    pub(super) open: &'a BTreeMap<String, u32>,
    /// The candidates of the tick's own drafts, both sides.
    pub(super) tick: &'a BTreeSet<String>,
}

impl RankBasis {
    /// The standing order's input of the candidate `candidate` this basis is of, its ADV read at
    /// the money scale `scale` (`plan::standing_order`): the one input the standing rank and the
    /// planning pass (`runner/resting.rs`) order by.
    pub(super) fn input<'a>(&'a self, candidate: &'a str, scale: u8) -> RankInput<'a> {
        let card = self.card.score();
        RankInput {
            candidate,
            sector: self.sector_key(),
            grade: card.map(|card| card.grade.code()),
            score: match card {
                None => Err(("SCORE_NO_CARD", 1)),
                Some(card) => card.score_ppm.ok_or(("SCORE_UNSCORED", 1)),
            },
            rs: self.rs.clone(),
            adv: match self.adv {
                None => Err(("ADV_UNKNOWN", 1)),
                Some(adv) if adv.scale() != scale => Err(("ADV_SCALE_MISMATCH", 1)),
                Some(adv) if adv.raw() < 0 => Err(("ADV_NEGATIVE", 1)),
                Some(adv) => Ok(adv.raw()),
            },
        }
    }

    /// Its sector's key: the sector, or [`UNCLASSIFIED_SECTOR`] — one bucket, under the same
    /// caps.
    pub(super) fn sector_key(&self) -> &str {
        self.sector
            .as_ref()
            .map_or(UNCLASSIFIED_SECTOR, SectorId::as_str)
    }

    /// The playbook its preview card is scored on (`None` = no card).
    pub(super) fn playbook(&self) -> Option<stock_strategy::playbook::Playbook> {
        self.card.score().map(|card| card.playbook)
    }

    /// The stock's own grade its preview card gives, with its basis (the planning pass's seat
    /// filter, `runner/resting.rs`).
    pub(super) fn stock_grade(&self) -> stock_strategy::playbook::profile::Graded {
        self.card.stock_grade()
    }

    /// The AI selection's admission of its preview card's new entry (the planning pass's seat
    /// filter, `runner/resting.rs`; `None` = no card).
    pub(super) fn ai_admission(
        &self,
    ) -> Option<stock_strategy::playbook::ai_selection::AiAdmission> {
        self.card.ai_admission()
    }

    /// OVERHAUL-1103 O-17: the AI's final review's earnings view of its preview card (the planning
    /// pass's seat filter): `Some(view)` = final with that view or none, `None` = no final verdict.
    pub(super) fn ai_final_earnings_view(
        &self,
    ) -> Option<Option<stock_strategy::playbook::earnings::EarningsView>> {
        self.card.ai_final_earnings_view()
    }

    /// The D3 filter's refusal words of a new entry on the pair `scope` by its preview card's
    /// selection reading (OVERHAUL-1103 O-18, the planning pass's seat filter; `None` = none).
    pub(super) fn d3_filter_hit(&self, scope: &str) -> Option<String> {
        self.card.d3_filter_hit(scope)
    }
}

impl Runner {
    /// The standing rank's inputs of a ready candidate on `instrument` (module doc): its preview
    /// `card`, its sector, its RS off the preview's `sources`, its ADV and its facts at `now_ns`.
    pub(super) fn rank_basis_of(
        &self,
        (market, instrument, scale): (MarketId, &str, u8),
        card: HoldCard,
        sources: &Sources,
        key: PreviewKey,
        now_ns: i64,
    ) -> RankBasis {
        let family = self
            .families
            .get(instrument)
            .filter(|fact| fact.at.decision_at_ns() <= now_ns)
            .map(|fact| fact.family);
        RankBasis {
            key,
            card,
            sector: self.sector_of(market, instrument, now_ns),
            rs: stock_features::score_supply::rs_3m_vs_sector_of(
                sources, market, instrument, now_ns,
            ),
            adv: self.adv_turnover(market, instrument, scale, now_ns),
            facts: self.facts_at(market, instrument, scale, family, now_ns, None),
        }
    }

    /// The account's standing rank (module doc) for its planner.
    pub(super) fn rank_table(&self, of: &RankFor<'_>) -> RankTable {
        // The cache is the runner's own; a poisoned lock rebuilds it (a cache, never state).
        let mut cache = self
            .rank_cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        self.rank_table_with(of, &mut cache)
    }

    fn rank_table_with(&self, of: &RankFor<'_>, cache: &mut RankCache) -> RankTable {
        let now_ns = of.at.decision_at_ns();
        let scale = of.planned.snapshot.scale();
        let occupied = |instrument: &str| {
            of.planned.occupied_instruments.contains(instrument)
                || of
                    .planned
                    .snapshot
                    .positions()
                    .iter()
                    .any(|position| position.instrument().as_str() == instrument)
        };
        // The population, in registry order.
        let mut members = Vec::new();
        for record in self.scan.candidates().iter() {
            let id = record.id();
            let instrument = id.instrument_id();
            if !record.is_open()
                || record.state() != stock_domain::candidate::CandidateState::ScenarioReady
                || record.scenario().is_none()
                || !matches!(
                    record.entry(),
                    Some(EntryState::Watch | EntryState::Armed | EntryState::Triggered)
                )
                || self.markets.get(instrument) != Some(&of.market)
                || self.scan.is_parked(id.as_str())
                || !self.tradable(of.account, instrument)
                || occupied(instrument)
            {
                continue;
            }
            let Some(basis) = self.rank_basis.get(id.as_str()) else {
                continue;
            };
            members.push((record, basis));
        }
        let key: Vec<(String, PreviewKey)> = members
            .iter()
            .map(|(record, basis)| (record.id().as_str().to_owned(), basis.key))
            .collect();
        let order = match cache.orders.get(of.account) {
            Some((held, order)) if *held == key => order.clone(),
            _ => {
                let inputs: Vec<RankInput<'_>> = members
                    .iter()
                    .map(|(record, basis)| basis.input(record.id().as_str(), scale))
                    .collect();
                let order: Vec<String> = standing_order(&inputs, UNCLASSIFIED_SECTOR)
                    .into_iter()
                    .map(|index| inputs[index].candidate.to_owned())
                    .collect();
                cache
                    .orders
                    .insert(of.account.to_owned(), (key, order.clone()));
                order
            }
        };
        let base = of
            .planned
            .snapshot
            .capital_base()
            .map_or(i64::MIN, |base| base.raw());
        let by_id: BTreeMap<&str, _> = members
            .iter()
            .map(|(record, basis)| (record.id().as_str(), (*record, *basis)))
            .collect();
        // Only the holds above the tick's lowest-ranked draft are ever read: none below it is
        // sized.
        let deepest = order
            .iter()
            .rposition(|id| of.tick.contains(id))
            .unwrap_or(0);
        let mut entries = Vec::with_capacity(order.len());
        let mut kept = BTreeSet::new();
        for (position, id) in order.iter().enumerate() {
            let Some(&(record, basis)) = by_id.get(id.as_str()) else {
                continue;
            };
            kept.insert((of.account.to_owned(), id.clone()));
            let hold = if of.tick.contains(id) {
                RankHold::Clear("RANK_IN_TICK")
            } else if position > deepest {
                RankHold::Clear("RANK_BELOW_THE_TICK")
            } else if let Some(cause) = self.out_of_reach(record, now_ns) {
                RankHold::Clear(cause)
            } else if let Some(cause) = earnings_rank_hold(
                self.earnings_reading(of.market, record.id().instrument_id(), now_ns)
                    .as_ref(),
                basis.ai_final_earnings_view(),
            ) {
                // Outside the hold cache: the gate moves with the session, not the preview.
                RankHold::Clear(cause)
            } else {
                let memo = (of.account.to_owned(), id.clone());
                match cache.holds.get(&memo) {
                    Some((held_key, held_base, hold))
                        if *held_key == basis.key && *held_base == base =>
                    {
                        hold.clone()
                    }
                    _ => {
                        let hold = self.size_hold(of, record, basis);
                        cache.holds.insert(memo, (basis.key, base, hold.clone()));
                        hold
                    }
                }
            };
            entries.push(RankEntry {
                candidate: record.id().clone(),
                sector: basis.sector.clone(),
                hold,
            });
        }
        // The account's holds of candidates that left the table leave the cache.
        cache.holds.retain(|(account, id), _| {
            account != of.account || kept.contains(&(account.clone(), id.clone()))
        });
        RankTable::new(entries)
    }

    /// Why `record` is not within reach of its entry at `now_ns` (module doc, "Holds"); `None`
    /// = it is.
    fn out_of_reach(
        &self,
        record: &stock_strategy::lifecycle::CandidateRecord,
        now_ns: i64,
    ) -> Option<&'static str> {
        if record.entry() == Some(EntryState::Triggered) {
            return None;
        }
        let scenario = record.scenario()?;
        let instrument = record.id().instrument_id();
        let entry = scenario.coordinates().entry();
        let print = self
            .marks
            .print(instrument)
            .filter(|print| print.as_of_ns <= now_ns);
        let real = |value: stock_domain::numeric::Fixed| {
            #[allow(clippy::cast_precision_loss)]
            let raw = value.raw() as f64;
            raw / 10_f64.powi(i32::from(value.scale()))
        };
        let ir = self
            .active
            .members
            .get(record.id().strategy_id())
            .map(|member| &member.verified.compiled.frozen.ir);
        // The scenario's own ATR where its package states one — a ladder's cushion `X − H` over
        // its `hard_stop_cushion_atr` (the factory's ATR, as the planner's leg-gap rule reads it)
        // — else the instrument's latest `HEALTHY` `FEATURE.atr_14`.
        let coordinates = scenario.coordinates();
        let scenario_atr = ir
            .and_then(|ir| match stock_strategy::position_policy_params(ir) {
                Ok(stock_strategy::policy_params::PositionPolicyParams::Ladder(ladder)) => {
                    Some(ladder.v3().hard_stop_cushion_atr_ppm())
                }
                _ => None,
            })
            .filter(|ppm| *ppm > 0)
            .zip(coordinates.structure_floor().zip(coordinates.stop()))
            .filter(|(_, (x, h))| x.raw() > h.raw() && x.scale() == h.scale())
            .map(|(ppm, (x, h))| (real(x) - real(h)) * 1_000_000.0 / f64::from(ppm));
        let atr = scenario_atr
            .or_else(|| self.view_atr.get(instrument).copied())
            .filter(|atr| atr.is_finite() && *atr > 0.0);
        let (Some(print), Some(atr)) = (print, atr) else {
            return Some("RANK_REACH_UNKNOWN");
        };
        let zone = ir
            .and_then(|ir| ir.entry.t4_hold_zone_atr_ppm)
            .map_or(1.0, |ppm| f64::from(ppm) / 1_000_000.0);
        ((real(print.price) - real(entry)).abs() > zone * atr).then_some("RANK_OUT_OF_REACH")
    }

    /// `record`'s hold within reach (module doc, "Holds"): the planner's first-tranche request
    /// over the draft its trigger would make now.
    fn size_hold(
        &self,
        of: &RankFor<'_>,
        record: &stock_strategy::lifecycle::CandidateRecord,
        basis: &RankBasis,
    ) -> RankHold {
        let id = record.id();
        let Some(scenario) = record.scenario() else {
            return RankHold::Clear("RANK_NO_SCENARIO");
        };
        let Some(source) = self.scan.preview_source(id) else {
            return RankHold::Clear("RANK_NO_WAITING_DECISION");
        };
        let Some(member) = self.active.members.get(id.strategy_id()).filter(|member| {
            member.verified.compiled.frozen.ir.identity.version == id.strategy_version()
        }) else {
            return RankHold::Clear("RANK_PACKAGE_NOT_ACTIVE");
        };
        let Ok((draft, keyed_to)) = draft_for(
            record,
            scenario,
            &DraftSource {
                decided_at_ns: of.at.decision_at_ns(),
                ..source.draft_source(&member.verified.compiled.abi)
            },
            self.seq,
        ) else {
            return RankHold::Clear("RANK_DRAFT_REFUSED");
        };
        let market = PlanMarket {
            instruments: BTreeMap::from([(id.instrument_id().to_owned(), basis.facts.clone())]),
            ..PlanMarket::default()
        };
        let input = PlanInput {
            drafts: &[],
            candidates: self.scan.candidates(),
            active: &self.active,
            account: of.planned,
            market: &market,
            policy: of.policy,
            mode: of.mode,
            at: of.at,
            frame_budget: 0,
            setup: SetupCapital {
                table: self.setup_priority.as_ref(),
                open: of.open,
            },
            rank: None,
        };
        match hold_request(&draft, &basis.card, &input, keyed_to) {
            Ok(Ok(requested)) => RankHold::Holds(i128::from(requested.raw())),
            Ok(Err(cause)) => RankHold::Clear(cause),
            Err(_) => RankHold::Clear("RANK_PLAN_REFUSED"),
        }
    }
}

/// OVERHAUL-1103 O-17b (the O-17 worker's ⑤): a candidate the earnings gate would refuse now
/// (`plan` g19c8 / g19c9 — no AI earnings view, or a bad one, with its event in the window) holds
/// no cash in the standing rank (`RANK_EARNINGS_HELD`): its new entry cannot be made before the
/// event has traded, so it does not take a better candidate's place. `None` = the gate admits it
/// (or nothing is read — an unknown date never refuses).
#[must_use]
pub(super) fn earnings_rank_hold(
    reading: Option<&stock_strategy::playbook::earnings::EarningsReading>,
    final_view: Option<Option<stock_strategy::playbook::earnings::EarningsView>>,
) -> Option<&'static str> {
    let reading = reading?;
    stock_strategy::playbook::earnings::admission(
        Some(reading),
        final_view.as_ref().map(Option::as_ref),
    )
    .refuses()
    .then_some("RANK_EARNINGS_HELD")
}

#[cfg(test)]
mod tests {
    use stock_strategy::playbook::earnings::{
        EarningsAhead, EarningsConfidence, EarningsEvent, EarningsExpect, EarningsHour,
        EarningsReaction, EarningsReading, EarningsSource, EarningsView, Reaction,
    };

    /// In the window: no AI view or a bad one holds no cash; a good view, the gate off, outside
    /// the window or nothing read rank as before.
    #[test]
    fn a_candidate_the_earnings_gate_refuses_holds_no_rank_cash() {
        let day = chrono::NaiveDate::from_ymd_opt(2026, 11, 5).expect("day");
        let in_window = EarningsAhead::InWindow {
            event: EarningsEvent {
                date: day,
                hour: EarningsHour::Amc,
                source: EarningsSource::FinnhubCalendar,
                estimated: false,
                reaction_proxy: false,
                window_from: None,
                window_to: None,
                fiscal: None,
                eps_estimate: None,
                revenue_estimate: None,
                detail: None,
            },
            reaction: Reaction {
                first: 1,
                last: 1,
                during_today: false,
            },
            window: 2,
            stale: false,
            read_day: day,
        };
        let reading = |ahead: EarningsAhead, gated: bool| EarningsReading {
            ahead,
            gated,
            rule_weak: None,
        };
        let view = |expect| EarningsView {
            expect,
            reaction: EarningsReaction::Flat,
            confidence: EarningsConfidence::Mid,
            reasons: vec!["ERN-NEXT".to_owned()],
            event_date: None,
        };
        let held = reading(in_window.clone(), true);
        assert_eq!(
            super::earnings_rank_hold(Some(&held), None),
            Some("RANK_EARNINGS_HELD")
        );
        assert_eq!(
            super::earnings_rank_hold(Some(&held), Some(Some(view(EarningsExpect::Miss)))),
            Some("RANK_EARNINGS_HELD")
        );
        assert_eq!(
            super::earnings_rank_hold(Some(&held), Some(Some(view(EarningsExpect::Beat)))),
            None
        );
        assert_eq!(
            super::earnings_rank_hold(Some(&reading(in_window, false)), None),
            None
        );
        assert_eq!(
            super::earnings_rank_hold(
                Some(&reading(EarningsAhead::Clear { next: None }, true)),
                None
            ),
            None
        );
        assert_eq!(super::earnings_rank_hold(None, None), None);
    }
}
