//! A rung of a held lot as a subject of the ladder machine (design appendix D): a ladder leg, the
//! main entry, a pyramid add — by its index in the lot's plan — or the lot's own entry order. Its
//! state is the rung's status in the reducer's ledger (the entry's is its order's): a row only
//! acts on it, the reducer moves it. The ladder's effects are the rung's own (a write-off, a
//! cancel, an add asked), so its decisions are applied per rung, not through compose's lot-level
//! effects.

use std::collections::BTreeMap;

use stock_data::calendar::{MarketCalendar, local_datetime, market_tz};
use stock_data::resample::session_interval;
use stock_domain::arrow_schema::Timeframe;
use stock_domain::execution::OrderState;
use stock_domain::numeric::{Fixed, Price};
use stock_features::{
    DecisionPrice, OpenEstimate, OpenEstimateGap, Sources, Subject, SubjectAnchors,
};
use stock_judge::Cell;
use stock_judge::columns::{input_missing, input_unsupported};
use stock_judge::machines::{Ladder, LadderRearmState, RungState};
use stock_judge::{Action, Machine, Outcome, decide_batch};
use stock_position::{KillState, LadderRung, PositionPhase, RungKind, RungStatus};

use super::super::view::{TraceKey, Traces};
use super::super::{
    BP, CancelReason, InstrumentGates, LADDER_LEG_PARTIAL, LEG_ARMING_BAND_BP, ManageError,
    ManagedLot, PmPackage, before_rebase, freeze_exempts,
};
use super::memory::rearm_state;
use super::{Family, FeatureRow, FeatureSubject, Judgment, Number, StateArm, Truth, matrix, truth};
use crate::composition::extended_tape::{OPEN_ESTIMATE_MAX_AGE_NS, open_check_due};

/// Which rung a subject is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum RungRef {
    /// A rung of the lot's plan, by its index.
    Plan(usize),
    /// The lot's own entry order.
    Entry,
}

/// What an event judges a lot's rungs with beyond the lot.
#[derive(Clone, Copy)]
pub(super) struct RungScope<'a> {
    /// The lot's package, when the event judges with it (a drain does not: its cancels need
    /// none).
    pub(super) package: Option<&'a PmPackage>,
    /// The instrument's gates, when the event reads them (the clock's withdrawals).
    pub(super) instrument: Option<&'a InstrumentGates>,
    /// The regular session's add window is open (`add_window_open`), when the event reads it.
    pub(super) add_window: Option<bool>,
    /// The print the event carries (the feature layer's `mark`), on a print.
    pub(super) price: Option<DecisionPrice>,
    /// The market's calendar, when an arm reads a session (a leg's re-arm).
    pub(super) calendar: Option<&'a dyn MarketCalendar>,
    /// The decision instant.
    pub(super) now: i64,
    /// FLOW-1018 §1-5 rule 4 (G2 audit MED 6, lead 10-18): every filing that freezes the lot,
    /// when the event reads them (the clock's withdrawals) — the warn freeze keeps an absorption
    /// add only when they are all its own filing.
    pub(super) freeze_filings: Option<&'a [String]>,
    /// FIX-1025 D6: the instrument's open estimate as the runner handed it (`Sources::
    /// open_estimate`), when the event reads it (the clock's withdrawals); `None` = not handed.
    pub(super) open_estimate: Option<&'a Result<OpenEstimate, OpenEstimateGap>>,
}

/// One rung of one lot judged on one event.
pub(in crate::composition::manage) struct RungCtx<'a> {
    /// The lot.
    pub(super) lot: &'a ManagedLot,
    /// What the event judges with.
    scope: RungScope<'a>,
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

    /// The plan's rung, when the subject is one.
    fn plan_rung(&self) -> Option<&LadderRung> {
        match self.rung {
            RungRef::Plan(index) => self.lot.state.ladder().rung(index),
            RungRef::Entry => None,
        }
    }

    /// The plan's rung, when the subject is a ladder leg.
    fn leg(&self) -> Option<&LadderRung> {
        self.plan_rung()
            .filter(|rung| rung.kind() == RungKind::Ladder)
    }

    /// The rung's trigger price (a leg's planned price).
    fn trigger(&self) -> Cell<Price> {
        self.plan_rung()
            .map(LadderRung::trigger_price)
            .ok_or_else(|| input_missing("rung"))
    }

    /// The instrument's gates.
    fn instrument(&self) -> Cell<&InstrumentGates> {
        self.scope
            .instrument
            .ok_or_else(|| input_missing("instrument"))
    }

    /// The stop the rung is judged against: the lot's stop — for the person's own legs (a
    /// ticket's, a person's add, a person's lot's entry; owner ticket design 2026-10-19, lead
    /// int75 D) the highest stop line in force, the line `withdraw_legs_under` withdraws them at,
    /// so a gap under a higher line never sends one marketable below it (rows l5, l8 and the
    /// floor). A system rung keeps the lot's stop.
    fn stop(&self) -> Cell<Price> {
        let lot = self.lot;
        let persons = match self.rung {
            RungRef::Plan(_) => self
                .plan_rung()
                .is_some_and(|rung| super::super::persons_rung(&lot.memory, rung)),
            RungRef::Entry => {
                lot.memory.origin == super::super::LotOrigin::Human
                    || lot.state.pin().is_human_manual()
            }
        };
        let stop = if persons {
            super::super::highest_stop_line(&lot.memory, &lot.state)
        } else {
            lot.state.stop()
        };
        stop.ok_or_else(|| input_missing("package"))
    }

    /// The ladder's floor (정민님 X10): the structure line frozen at the entry or the stop, the
    /// higher (the person's legs: the highest stop line in force).
    fn floor(&self) -> Cell<Price> {
        let stop = self.stop()?;
        let raw = self
            .lot
            .memory
            .entry_structure_lo
            .map_or(stop.raw(), |x| x.raw().max(stop.raw()));
        Fixed::new(raw, stop.scale()).map_err(|_| input_unsupported("package"))
    }

    /// The print on the lot's grid (the feature layer's `mark`).
    fn mark(&self, row: &FeatureRow<'_>) -> Cell<Price> {
        let mark = row.number("mark").ok_or_else(|| input_missing("quote"))?;
        if mark.scale() != self.lot.state.avg_price().scale() {
            return Err(input_unsupported("quote"));
        }
        Ok(mark)
    }

    /// The limit of the rung's own order, once one was sent: the entry's
    /// (`EntryOrder::limit_price`); a plan rung's is its trigger price — the one price the reducer
    /// orders a taken rung at (`AddRequested` → the `BUY` at `rung.trigger_price()`), a main's
    /// being its chase limit over `E` (`plan.rs`, the starter plan's main rung). A rung with no
    /// order sent has none (FIX-1025 D7: read from the reducer's ledger, never a second copy).
    fn order_limit(&self) -> Cell<Price> {
        match self.rung {
            RungRef::Entry => self
                .lot
                .state
                .entry()
                .map(|entry| entry.limit_price())
                .ok_or_else(|| input_missing("rung")),
            RungRef::Plan(_) => self
                .plan_rung()
                .filter(|rung| rung.order().is_some())
                .map(LadderRung::trigger_price)
                .ok_or_else(|| input_missing("rung")),
        }
    }

    /// FIX-1025 D6: the lot's invalidation line `X` as `x_line` reads it — a person's line first,
    /// else the structure level frozen at the entry (the scenario's floor below `E`, the one the
    /// planning pass holds a not-yet-placed entry on, `runner::resting`). The package's
    /// close-confirm model (`confirm_bars`, `buffer_bps`) is not read: a gap before the open is a
    /// price against the line, not a close.
    fn x_line(&self) -> Option<Price> {
        self.lot
            .memory
            .ticket
            .as_ref()
            .and_then(|ticket| ticket.invalidation)
            .or(self.lot.memory.entry_structure_lo)
    }

    /// FIX-1025 D6: the instrument's open estimate, when handed and a price (not a gap).
    fn open_estimate(&self) -> Option<&OpenEstimate> {
        self.scope
            .open_estimate
            .and_then(|estimate| estimate.as_ref().ok())
    }

    /// FIX-1025 D6: the estimate is knowable and at most [`OPEN_ESTIMATE_MAX_AGE_NS`] old now.
    fn open_estimate_fresh(&self) -> bool {
        self.open_estimate()
            .is_some_and(|estimate| estimate.fresh_at(self.scope.now, OPEN_ESTIMATE_MAX_AGE_NS))
    }

    /// FIX-1025 D6: what the check could not read, for the record (`LADDER_OPEN_ESTIMATE_MISSING`):
    /// the gap the runner handed, the estimate's age past the limit, or none handed.
    pub(super) fn open_estimate_gap(&self) -> String {
        match self.scope.open_estimate {
            None => "no open estimate handed".to_owned(),
            Some(Err(gap)) => format!("no open estimate: {gap:?}"),
            Some(Ok(estimate)) => match estimate.age_ns(self.scope.now) {
                Some(age) => format!(
                    "open estimate {} {:?} is {age} ns old (limit {OPEN_ESTIMATE_MAX_AGE_NS})",
                    estimate.price.raw(),
                    estimate.source
                ),
                None => format!(
                    "open estimate {} {:?} not knowable yet (received {})",
                    estimate.price.raw(),
                    estimate.source,
                    estimate.received_ns
                ),
            },
        }
    }

    /// A ladder profile's lot (STR-31).
    fn profile(&self) -> bool {
        self.lot
            .memory
            .ladder
            .as_ref()
            .is_some_and(|ladder| ladder.profile_leg_ttl_sessions.is_some())
    }

    /// §4-1 재무장: the leg bought nothing, its trigger is over the stop, it was sent on an
    /// earlier trading day, and its `DAY` order ended `CANCELLED` at or after that day's session
    /// completion with no cancel asked here but the host's drain (an end before it is somebody's
    /// cancel — execd's kill sweep, an operator, a drain) or was withdrawn before the closing call
    /// by an older binary (`LEG_WINDOW_CLOSED`, which stands in for the expiry whenever it ended;
    /// FIX-1025 H3 removed the withdrawal — a leg rests through the close).
    fn rearmable(&self) -> Cell<bool> {
        let lot = self.lot;
        let Some(rung) = self.leg() else {
            return Ok(false);
        };
        leg_rearms(
            &lot.memory,
            &lot.state,
            rung,
            lot.market(),
            self.scope.calendar,
            self.scope.now,
        )
        .ok_or_else(|| input_missing("calendar"))
    }
}

/// §4-1 재무장 of a ladder leg `rung` of a lot (the rule a rung's `rearmable` cell judges, one
/// declaration — the desk's leg state reads it too, owner ticket design 2026-10-19: a person's
/// unfilled leg carried over to the next session is shown planned, lead decision 2): the leg
/// bought nothing, its trigger is over the highest stop line in force, it was sent on an earlier
/// trading day than `now`'s, and its `DAY` order ended `CANCELLED` at or after that day's session
/// completion with no cancel asked here but the host's drain (`DRAIN_RESTING_BUY`, OVERHAUL-1103
/// O-24), or was withdrawn before the closing call by an older binary (`LEG_WINDOW_CLOSED`,
/// FIX-1025 H3). `None` = the session had to be read and `calendar` is none.
pub fn leg_rearms(
    memory: &super::super::ManageMemory,
    state: &stock_position::PositionState,
    rung: &LadderRung,
    market: stock_domain::market::MarketId,
    calendar: Option<&dyn MarketCalendar>,
    now: i64,
) -> Option<bool> {
    let Some(ladder) = memory.ladder.as_ref() else {
        return Some(false);
    };
    // Over the highest stop line in force (owner ticket design 2026-10-19): a leg a person's
    // raised line reached is never laid again — nor one a print at or under that line folded
    // while it waited (`TicketLines::ended`, ladder l5r, lead int78).
    let folded = memory
        .ticket
        .as_ref()
        .is_some_and(|ticket| ticket.ended.contains_key(rung.id().as_str()));
    if folded
        || rung.kind() != RungKind::Ladder
        || rung.status() != RungStatus::Reaped
        || rung.filled_qty() != 0
        || super::super::highest_stop_line(memory, state)
            .is_some_and(|stop| rung.trigger_price().raw() <= stop.raw())
    {
        return Some(false);
    }
    let Some(order) = rung.order() else {
        return Some(false);
    };
    let intent = order.order_id().as_str();
    let Some(sent) = ladder.leg_sent_on.get(intent).copied() else {
        return Some(false);
    };
    let track = memory.buys.get(intent);
    // OVERHAUL-1103 O-24: the host's drain (`DRAIN_RESTING_BUY`, SB-48 D2 — "no latch is set: after
    // the restart the lots decide as usual, unlike a kill") is no decision on the leg. An install
    // that stops the stack after the close asks it of a `DAY` leg the venue has already ended (KIS
    // refuses the cancel; the restart's reconcile states it `CANCELLED` after the session's end):
    // that leg is the venue's expiry and re-arms. A drain whose cancel ended the order inside the
    // session stays somebody's cancel (STR-27 M4), as before.
    let cancelled = track.is_some_and(|track| {
        track.state == Some(OrderState::Cancelled)
            && matches!(
                track.cancel_wanted,
                None | Some(CancelReason::DrainRestingBuy)
            )
    });
    let withdrawn = track.is_some_and(|track| {
        track.state == Some(OrderState::Cancelled)
            && track.cancel_wanted == Some(CancelReason::LegWindowClosed)
    });
    // O-24b (lead decision 11-04): a leg refused before or at the venue for a reason of the moment
    // (`leg_refusal_retries` — the account or the market not ready, cash short, a closed session)
    // never rested: it is laid again the next session as an expired one is; a refusal that would
    // refuse it again (the band, the kill, the instrument) or one the lot did not keep stays ended.
    let refused = track.is_some_and(|track| {
        track.state == Some(OrderState::Rejected) && track.cancel_wanted.is_none()
    }) && ladder
        .leg_refused
        .get(intent)
        .is_some_and(|refusal| super::super::leg_refusal_retries(refusal));
    let calendar = calendar?;
    let at_session_end = match (
        ladder.leg_ended_at.get(intent),
        session_interval(Timeframe::D1, calendar, sent),
    ) {
        (Some(ended), Ok(Some(session))) => *ended >= session.end_ns,
        _ => false,
    };
    let today = local_datetime(now, market_tz(market)).date_naive();
    Some(sent < today && ((cancelled && at_session_end) || withdrawn || refused))
}

/// FIX-1025 D7 (§2 D10): whether the order of intent `intent` chases above its line `E` — one the
/// lot recorded, where the order's limit and `E` were both known, as a trigger entry
/// (`trigger_entries`: its own entry whose limit lay above `E` when the lot opened, a starter's main
/// entry sent at its chase limit over `E`). A rung with no order sent chases nothing; a starter
/// resting at the ask under `E` is never one.
pub(super) fn order_limit_gt_e(
    trigger_entries: &BTreeMap<String, i64>,
    intent: Option<&str>,
) -> bool {
    intent.is_some_and(|intent| trigger_entries.contains_key(intent))
}

/// FIX-1025 D7 (§2 D10): whether the print `price` runs past the order's own `limit` (strictly
/// above it), both at the lot's price scale; another scale is not compared.
pub(super) fn price_gt_order_limit(price: Price, limit: Price) -> Cell<bool> {
    if price.scale() != limit.scale() {
        return Err(input_unsupported("quote"));
    }
    Ok(price.raw() > limit.raw())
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
/// judged with `scope`.
pub(super) fn rungs<'a>(
    lot: &'a ManagedLot,
    scope: RungScope<'a>,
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
                    scope,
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
                scope,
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

/// The ladder machine on `event` over `lot`'s rungs (`rungs`, judged with `scope`) and `sources`
/// (the event's lanes): each rung a row acts on, with its actions, in plan order then the entry.
/// A rung its rows leave undecided refuses the call. Each plan rung's trace is kept in `traces`
/// (its last chosen row and its waits, the `ladder` row's `rungs`; design §14-2 G13).
pub(super) fn ladder_on(
    judgment: &Judgment,
    traces: &Traces,
    lot: &ManagedLot,
    scope: RungScope<'_>,
    event: &'static str,
    sources: Sources,
) -> Result<Vec<RungActions>, ManageError> {
    let now = scope.now;
    let (contexts, states): (Vec<RungCtx<'_>>, Vec<_>) = rungs(lot, scope).into_iter().unzip();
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
    for (index, (ctx, decided)) in contexts.iter().zip(decided).enumerate() {
        if let Some(rung) = ctx.plan_rung() {
            traces.record(
                &lot.position_id,
                TraceKey::Rung(rung.id().to_string()),
                &judgment.set().ladder,
                &subjects[index],
                index,
                &decided,
                &judged.atoms,
                now,
            );
        }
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
    fn features(machine: &str, event: &str) -> &'static [&'static str] {
        match (machine, event) {
            // The first leg left reads the print against every leg (`first_planned_leg`).
            ("ladder", "mark") => &["mark"],
            _ => &[],
        }
    }

    fn supplied(name: &str) -> Option<Truth<Self>> {
        match name {
            // ── the rung ──
            "rung_is_leg" => truth(|c, _| Ok(c.kind == Some(RungKind::Ladder))),
            "rung_is_main" => truth(|c, _| Ok(c.kind == Some(RungKind::Main))),
            "rung_is_pyramid" => truth(|c, _| Ok(c.kind == Some(RungKind::Pyramid))),
            // A person's add: the pyramid rung carrying their 1R raise (owner-decision 9).
            "rung_is_persons_add" => truth(|c, _| {
                Ok(c.plan_rung()
                    .is_some_and(|rung| rung.human_risk().is_some()))
            }),
            // Owner ticket design 2026-10-19 (lead int78): one of the person's own legs.
            "rung_is_persons_leg" => truth(|c, _| {
                Ok(c.plan_rung()
                    .is_some_and(|rung| super::super::persons_rung(&c.lot.memory, rung)))
            }),
            "rung_is_entry" => truth(|c, _| Ok(c.rung == RungRef::Entry)),
            // FLOW-1018 §1-5 rule 4: an absorption add (the reducer rung's mark) — of the filing
            // that alone freezes the lot, when the event reads them (G2 audit MED 6, lead 10-18).
            "rung_is_absorb_add" => truth(|c, _| {
                Ok(c.plan_rung()
                    .and_then(|rung| rung.absorb())
                    .is_some_and(|mark| freeze_exempts(&mark.filing, c.scope.freeze_filings)))
            }),
            // FIX-1025 D6 (§2 D9): the gap-down check's span before the open, the lot's `X`, the
            // open estimate fresh, and at or under `X`; the record's latch for the session.
            "open_check_due" => truth(|c, _| {
                c.scope
                    .calendar
                    .map(|calendar| open_check_due(calendar, c.scope.now))
                    .ok_or_else(|| input_missing("calendar"))
            }),
            "open_x_known" => truth(|c, _| Ok(c.x_line().is_some())),
            "open_estimate_fresh" => truth(|c, _| Ok(c.open_estimate_fresh())),
            "open_estimate_le_x" => truth(|c, _| {
                let estimate = c
                    .open_estimate()
                    .ok_or_else(|| input_missing("open_estimate"))?;
                let x = c.x_line().ok_or_else(|| input_missing("rung"))?;
                if estimate.price.scale() != x.scale() {
                    return Err(input_unsupported("open_estimate"));
                }
                Ok(estimate.price.raw() <= x.raw())
            }),
            "open_check_noted" => truth(|c, _| {
                let today = local_datetime(c.scope.now, market_tz(c.lot.market())).date_naive();
                Ok(c.lot.memory.open_check_noted == Some(today))
            }),
            // FIX-1025 D7 (§2 D10): the rung's order chases above `E` (`order_limit_gt_e`) …
            "order_limit_gt_e" => truth(|c, _| {
                Ok(order_limit_gt_e(
                    &c.lot.memory.trigger_entries,
                    c.intent().as_deref(),
                ))
            }),
            // … and the print runs past that order's own limit (`price_gt_order_limit`).
            "price_gt_order_limit" => {
                truth(|c, row| price_gt_order_limit(c.mark(row)?, c.order_limit()?))
            }
            "leg_partially_filled" => truth(|c, _| {
                Ok(c.leg().is_some_and(|rung| {
                    rung.status() == RungStatus::Reaped
                        && rung.filled_qty() > 0
                        && rung.filled_qty() < rung.planned_qty().raw()
                }))
            }),
            "leg_partial_noted" => truth(|c, _| {
                Ok(c.leg().is_some_and(|rung| {
                    c.lot
                        .memory
                        .ladder
                        .as_ref()
                        .and_then(|ladder| ladder.short_legs.get(&rung.id().to_string()))
                        .is_some_and(|attempts| {
                            attempts
                                .iter()
                                .any(|attempt| attempt.cause == LADDER_LEG_PARTIAL)
                        })
                }))
            }),
            "rung_rearmable" => truth(|c, _| c.rearmable()),
            // ladder_step's leg after the under-stop and gap write-offs: the plan's first planned
            // leg over the stop that the print did not trade through at or under the floor.
            "first_planned_leg" => truth(|c, row| {
                let RungRef::Plan(index) = c.rung else {
                    return Ok(false);
                };
                let mark = c.mark(row)?.raw();
                let stop = c.stop()?.raw();
                let floor = c.floor()?.raw();
                let first = c.lot.state.ladder().rungs().iter().position(|rung| {
                    let level = rung.trigger_price().raw();
                    rung.kind() == RungKind::Ladder
                        && rung.status() == RungStatus::Planned
                        && level > stop
                        && (mark > level || mark > floor)
                });
                Ok(first == Some(index))
            }),
            // ── the print ──
            "mark_before_rebase" => truth(|c, _| {
                let price = c.scope.price.ok_or_else(|| input_missing("quote"))?;
                Ok(before_rebase(c.lot, price.observed_ns))
            }),
            // ── the instrument and the session ──
            "warn_freeze" => truth(|c, _| Ok(c.instrument()?.warn_freeze)),
            "add_window_open" => {
                truth(|c, _| c.scope.add_window.ok_or_else(|| input_missing("calendar")))
            }
            // ── the lot ──
            "x_model" => truth(|c, _| {
                Ok(c.scope
                    .package
                    .ok_or_else(|| input_missing("package"))?
                    .invalidation
                    .is_some())
            }),
            "contradicted" => truth(|c, _| Ok(c.lot.memory.contradicted)),
            "unknown_recovery" => {
                truth(|c, _| Ok(c.lot.state.phase() == PositionPhase::UnknownRecovery))
            }
            "lot_terminal" => truth(|c, _| Ok(c.lot.state.phase().is_terminal())),
            "lot_open_or_reducing" => truth(|c, _| {
                Ok(matches!(
                    c.lot.state.phase(),
                    PositionPhase::Open | PositionPhase::Reducing
                ))
            }),
            "lot_holds_shares" => truth(|c, _| Ok(c.lot.state.qty().raw() > 0)),
            "entry_is_live" => truth(|c, _| Ok(c.lot.state.entry_is_live())),
            "x_exit_decided" => truth(|c, _| Ok(c.lot.memory.x_exit.is_some())),
            "ca_suspect_active" => truth(|c, _| Ok(c.lot.memory.ca_suspect_since.is_some())),
            "ladder_lot" => truth(|c, _| Ok(c.lot.memory.ladder.is_some())),
            "profile_lot" => truth(|c, _| Ok(c.profile())),
            // §4-1 재무장 only while the scenario is valid: no EXIT_BY_AVG decided, the latest
            // closing judgement not broken, no kill engaged, no §7-1c warn freeze, no unknown
            // buy (SB-50: a re-arm is a new buy), the re-arm latch on.
            "rearm_allowed" => truth(|c, _| {
                let lot = c.lot;
                let freeze = c.instrument()?.warn_freeze;
                // O-24c: never beside a stop or an exit the lot asked that has not sold
                // (`exit_pending`); a print at or under the stop is l5's (no ladder action).
                Ok(lot.memory.x_exit.is_none()
                    && lot.state.kill() != KillState::Engaged
                    && lot.memory.x_confirm.is_none_or(|confirm| !confirm.broken)
                    && !freeze
                    && !lot.state.has_unknown_buy()
                    && !super::super::exit_pending(lot)
                    && rearm_state(lot) == Some(LadderRearmState::On))
            }),
            _ => None,
        }
    }

    fn state(name: &str) -> Option<StateArm<Self>> {
        match name {
            "stop" => Some(StateArm::Number(|c, _| c.stop())),
            "avg_price" => Some(StateArm::Number(|c, _| Ok(c.lot.state.avg_price()))),
            "leg_trigger" => Some(StateArm::Number(|c, _| c.trigger())),
            "ladder_floor" => Some(StateArm::Number(|c, _| c.floor())),
            // The arming band's top, exact: the trigger × (1 + LEG_ARMING_BAND_BP / 10⁴).
            "leg_arming_ceiling" => Some(StateArm::Number(|c, _| {
                let trigger = c.trigger()?;
                let raw = trigger
                    .raw()
                    .checked_mul(BP + LEG_ARMING_BAND_BP)
                    .ok_or_else(|| input_unsupported("rung"))?;
                Fixed::new(raw, trigger.scale() + 4).map_err(|_| input_unsupported("rung"))
            })),
            _ => None,
        }
    }

    fn param(_name: &str) -> Option<Number<Self>> {
        None
    }
}

impl FeatureSubject for RungCtx<'_> {
    fn subject(&self) -> Subject {
        let lot = self.lot;
        Subject {
            market: lot.market(),
            instrument: lot.instrument().to_owned(),
            session: None,
            anchors: SubjectAnchors {
                first_fill_ns: lot.memory.first_fill_ns,
                avg_price: Some(lot.state.avg_price()),
                decision_price: self.scope.price,
                ..SubjectAnchors::default()
            },
            params: BTreeMap::new(),
            // A held lot: no candidate setup, no score read.
            setup: None,
            score: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use stock_domain::numeric::Price;

    use super::{order_limit_gt_e, price_gt_order_limit};

    fn price(raw: i64) -> Price {
        Price::new(raw, 0).expect("a price")
    }

    /// FIX-1025 D7: only an order the lot recorded as chasing above `E` (its own entry over `E`, a
    /// starter's main) is a chase order; a rung with no order sent, or another order, is not.
    #[test]
    fn a_chase_order_is_one_the_lot_recorded_above_e() {
        let recorded = BTreeMap::from([("buy:main-1".to_owned(), 1_000_i64)]);
        assert!(order_limit_gt_e(&recorded, Some("buy:main-1")));
        assert!(
            !order_limit_gt_e(&recorded, Some("starter:1")),
            "the starter rests under E"
        );
        assert!(!order_limit_gt_e(&recorded, None), "nothing sent");
        assert!(!order_limit_gt_e(&BTreeMap::new(), Some("buy:main-1")));
    }

    /// FIX-1025 D7: a print strictly above the order's own limit runs past it; at the limit it is
    /// still fillable; another scale is not compared.
    #[test]
    fn a_print_runs_past_the_limit_only_strictly_above_it() {
        assert_eq!(price_gt_order_limit(price(10_310), price(10_300)), Ok(true));
        assert_eq!(
            price_gt_order_limit(price(10_300), price(10_300)),
            Ok(false)
        );
        assert_eq!(
            price_gt_order_limit(price(10_000), price(10_300)),
            Ok(false)
        );
        assert!(
            price_gt_order_limit(Price::new(1_031_000, 2).expect("a price"), price(10_300))
                .is_err()
        );
    }
}
