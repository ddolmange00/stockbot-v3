//! A request through the `gate` table (preservation map I: one chain, the request's class
//! decides which rows apply): a held lot's sell and its raise — and, as the S6 slices land, its
//! add, an entry. A predicate only another class's rows read answers false for a request of this
//! one (its rows are guarded by their class atom); a lot's or instrument's own fact answers what
//! it is. Every arm matches every kind of request, no wildcard: a new kind is answered on purpose.

use std::collections::BTreeMap;

use stock_data::calendar::{MarketCalendar, SessionState};
use stock_domain::numeric::{Fixed, Qty};
use stock_execution::{ENTRY_BLOCK_TIER_NS, ESCALATE_TIER_NS};
use stock_features::{DecisionPrice, Subject, SubjectAnchors};
use stock_judge::columns::{input_missing, input_unsupported};
use stock_position::policies::LotGeometry;
use stock_position::{KillState, PositionPhase, Rule, RungKind};

use super::super::{
    AccountGates, Cause, InstrumentGates, ManagedLot, actionable, add_window_open,
    protection_overdue,
};
use super::{Family, FeatureSubject, Number, StateArm, Truth, number, truth};

/// The class of a sell request (the gate's P, D, R).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SellClass {
    /// A protective full sell: a stop breach, the deadline fallback, a protective trigger, a
    /// human protective command.
    Protective,
    /// A discretionary `MARKET` full sell.
    Discretionary,
    /// A `LIMIT` reduce or a human reduce.
    Reduce,
}

/// Where a sell comes from beyond its cause.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SellOrigin {
    /// Decided on this event (on its print, when its cause reads one).
    Decided,
    /// The protection deadline's fallback: the reducer's own sell on the clock (`fallback_in`) —
    /// it answers no print, whatever its cause (an extended session's names `AFTER_H_BREACH`).
    Fallback,
    /// A protective sell the venue refused `STALE_POSITION_REVISION`, issued again under its
    /// cause (`reissue_step`: the lot's books, the session, a working sell, the backoff, the
    /// ledger — no print read).
    Reissue,
}

/// A sell a lot's machines decided.
#[derive(Clone, Copy, Debug)]
pub(super) struct SellRequest {
    /// What decided it.
    pub(super) cause: Cause,
    /// Its class.
    pub(super) class: SellClass,
    /// A human command's.
    pub(super) human: bool,
    /// A reduce's quantity.
    pub(super) qty: Option<Qty>,
    /// Where it comes from.
    pub(super) origin: SellOrigin,
}

/// A stop raise a lot's machines decided (the gate's S).
#[derive(Clone, Copy, Debug)]
pub(super) struct RaiseRequest {
    /// What decided it.
    pub(super) cause: Cause,
}

/// Which rung an add asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum AddKind {
    /// A starter lot's main entry, at the scenario's trigger (`main_step`).
    Main,
    /// A ladder leg (ladder l9, l11).
    Leg,
    /// A pyramid add the pm machine asked on a bar, and what the effector found of it before
    /// the gate.
    Pyramid(PyramidFacts),
}

/// What the effector found of a pyramid add before the gate (`pyramid_size`, `cash_short`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct PyramidFacts {
    /// Its limit is off the account's money scale (g19s): it was not sized.
    pub(super) off_scale: bool,
    /// The ADV clip leaves less than one share (g19q).
    pub(super) liquidity: bool,
    /// The add leaves no stop below the new average, or — an absorption add only, a pyramid add
    /// is exempt (정민님 2026-10-21) — the notional cap leaves less than one share or is unknown
    /// (g19n).
    pub(super) notional_cap: bool,
    /// The sizing's arithmetic refused (g19r): this add alone holds.
    pub(super) sizing_refused: bool,
    /// The account's free cash after the call's buys does not hold it and its fee (g19c).
    pub(super) cash_short: bool,
    /// FLOW-1018 §1-5 rule 4: it is the absorption add (`absorb_add_request`, the warn freeze's
    /// one exception).
    pub(super) absorb: bool,
}

/// An add a lot's machines asked for (the gate's A): new risk.
#[derive(Clone, Copy, Debug)]
pub(super) struct AddRequest {
    /// What decided it.
    pub(super) cause: Cause,
    /// Which rung.
    pub(super) kind: AddKind,
    /// A person's leg (owner ticket design 2026-10-19, `TicketLines::legs`): their own buy, which
    /// no stock grade gate judges (`add_stock_grade_not_admitted`); `false` for the system's.
    pub(super) human: bool,
}

/// What goes through the gate.
#[derive(Clone, Copy, Debug)]
pub(super) enum Request {
    /// A held lot's sell.
    Sell(SellRequest),
    /// A held lot's stop raise.
    Raise(RaiseRequest),
    /// A held lot's add.
    Add(AddRequest),
}

/// One request judged at one instant: the lot it is of, the account's and the instrument's
/// gates, and the facts the effector read for it before the gate (another sell of the
/// instrument working, the protective backoff still running).
pub(in crate::composition::manage) struct RequestCtx<'a> {
    /// The lot.
    pub(super) lot: &'a ManagedLot,
    /// The account's gates.
    pub(super) account: &'a AccountGates,
    /// The instrument's gates.
    pub(super) instrument: &'a InstrumentGates,
    /// The host is draining.
    pub(super) draining: bool,
    /// The session at the instant.
    pub(super) session: Option<SessionState>,
    /// The manage window is open (the tick's `Judge::session_ok`).
    pub(super) manage_ok: bool,
    /// An order may match now (the tick's `Judge::matching_ok`; an extended session's: its broker
    /// window open and the account ordering in it).
    pub(super) matching_ok: bool,
    /// The request goes out in an extended session (its issue context's session).
    pub(super) extended: bool,
    /// The market's calendar.
    pub(super) calendar: &'a dyn MarketCalendar,
    /// The decision instant.
    pub(super) now: i64,
    /// The price the decision read, when it read one.
    pub(super) price: Option<DecisionPrice>,
    /// A sell of the lot's account and instrument is working (`Work::sell_working`).
    pub(super) sell_working: bool,
    /// A person's sell of the lot's account and instrument rests (`Work::human_sell_resting`,
    /// §9-3, audit #5 HIGH-2).
    pub(super) human_sell_resting: bool,
    /// The pair's working sell is a resting take-profit (`Work::take_profit_resting`, gate
    /// `g17c`, lead int75 A).
    pub(super) take_profit_resting: bool,
    /// A person's buy of the lot's account and instrument is live (`Work::human_buy_working`,
    /// lead decision 10, safety audit #7 F6).
    pub(super) human_buy_working: bool,
    /// The refusal a running protective backoff still holds a sell back for
    /// (`backoff_holds`, read before the gate: it drops a backoff whose context changed).
    pub(super) backoff: Option<String>,
    /// The frames the live link still takes of the call (`Work::live_room`, §9-5) when the lot's
    /// account's frames travel it; `None` for any other account.
    pub(super) live_room: Option<u64>,
    /// The frames the request sends if it passes (the gate's count, §9-5): its order — none when
    /// it binds to the working exit or waits behind a working sell — and, for a protective sell
    /// behind one, the cancels it asks first with that order; 0 off the live link.
    pub(super) frames: u64,
    /// 정민님 2026-11-01 (g19c6a): a machine's buy of the lot whose stock its grade does not admit
    /// (`effect::stock_grade_hold`, read before the gate for an add alone); `false` for a sell, a
    /// raise, a person's leg and a lot no stock grade gate covers.
    pub(super) stock_graded_out: bool,
    /// The request.
    pub(super) request: Request,
}

impl RequestCtx<'_> {
    /// The sell's class; `None` for a request that sells nothing.
    fn sell_class(&self) -> Option<SellClass> {
        match &self.request {
            Request::Sell(sell) => Some(sell.class),
            Request::Raise(_) | Request::Add(_) => None,
        }
    }

    /// A pyramid add's facts; `None` for any other request.
    fn pyramid(&self) -> Option<PyramidFacts> {
        match &self.request {
            Request::Sell(_) | Request::Raise(_) => None,
            Request::Add(add) => match add.kind {
                AddKind::Pyramid(facts) => Some(facts),
                AddKind::Main | AddKind::Leg => None,
            },
        }
    }

    /// The durable lot ledger's quantity (`AccountGates::ledger_qty`); a lot not listed has
    /// nothing the host lets it sell.
    fn ledger(&self) -> i64 {
        self.account
            .ledger_qty
            .get(self.lot.lot_id.as_str())
            .map_or(0, |ledger| ledger.raw())
    }
}

/// Whether `sell` decides on the print it read: the stop breach, the closing judgement's retry,
/// the early exits of a bar, and (G3 8th audit A-2 N-2, lead 10-19) the profile's take-profits
/// decided on a print or a bar — the TP1 line's whole-lot sale, a band rejection's, the unclear
/// half, the surge's third. A deadline, a command, a filing, a scenario's end read none.
fn reads_print(sell: &SellRequest) -> bool {
    sell.origin == SellOrigin::Decided
        && matches!(
            sell.cause,
            Cause::Rule(_)
                | Cause::ExitByAvgStopLoss
                | Cause::ExitByAvgTakeProfit
                | Cause::AnticipatoryStop
                | Cause::FailedBreakout
                | Cause::ZoneRejectTakeProfit
                | Cause::AfterHoursBreach
                | Cause::Tp1GuardStop
                | Cause::HumanStopLine
                | Cause::Tp1(stock_strategy::playbook::tp1::Tp1Mark::LineSell)
                | Cause::BandRejectTakeProfit
                | Cause::BandUnclearHalf
                | Cause::DaySurgePart
                | Cause::Tp1Part
        )
}

/// Whether a protective `sell` answers a stop breach on a print (exit x3, extended e3) — the
/// deadline's fallback and a re-issue answer none.
fn stop_breach(sell: &SellRequest) -> bool {
    sell.origin == SellOrigin::Decided
        && matches!(
            sell.cause,
            Cause::Rule(Rule::ProtectiveStop)
                | Cause::AfterHoursBreach
                | Cause::Tp1GuardStop
                | Cause::HumanStopLine
        )
}

impl Family for RequestCtx<'_> {
    fn features(_machine: &str, _event: &str) -> &'static [&'static str] {
        &[]
    }

    #[allow(clippy::too_many_lines)]
    fn supplied(name: &str) -> Option<Truth<Self>> {
        match name {
            // ── the request's class ──
            "class_protective" => truth(|c, _| Ok(c.sell_class() == Some(SellClass::Protective))),
            "class_discretionary" => {
                truth(|c, _| Ok(c.sell_class() == Some(SellClass::Discretionary)))
            }
            "class_reduce" => truth(|c, _| Ok(c.sell_class() == Some(SellClass::Reduce))),
            "class_raise" => truth(|c, _| Ok(matches!(c.request, Request::Raise(_)))),
            "class_add" => truth(|c, _| Ok(matches!(c.request, Request::Add(_)))),
            "class_pyramid" => truth(|c, _| Ok(c.pyramid().is_some())),
            "class_entry" | "class_starter" => truth(|c, _| match &c.request {
                Request::Sell(_) | Request::Raise(_) => Ok(false),
                Request::Add(add) => match add.kind {
                    AddKind::Main | AddKind::Leg | AddKind::Pyramid(_) => Ok(false),
                },
            }),
            "request_binds_exit" => truth(|c, _| match &c.request {
                Request::Sell(sell) => {
                    Ok(sell.human && c.lot.state.phase() == PositionPhase::Exiting)
                }
                Request::Raise(_) | Request::Add(_) => Ok(false),
            }),
            "request_extended" => truth(|c, _| match &c.request {
                Request::Sell(_) => Ok(c.extended),
                Request::Raise(_) | Request::Add(_) => Ok(false),
            }),
            "request_stop_breach" => truth(|c, _| match &c.request {
                Request::Sell(sell) => Ok(stop_breach(sell)),
                Request::Raise(_) | Request::Add(_) => Ok(false),
            }),
            // ── the lot ──
            "contradicted" => truth(|c, _| Ok(c.lot.memory.contradicted)),
            "unknown_recovery" => {
                truth(|c, _| Ok(c.lot.state.phase() == PositionPhase::UnknownRecovery))
            }
            "x_exit_decided" => truth(|c, _| Ok(c.lot.memory.x_exit.is_some())),
            "lot_open_or_reducing" => truth(|c, _| {
                Ok(matches!(
                    c.lot.state.phase(),
                    PositionPhase::Open | PositionPhase::Reducing
                ))
            }),
            "unknown_buy" => truth(|c, _| Ok(c.lot.state.has_unknown_buy())),
            "lot_kill_engaged" => truth(|c, _| Ok(c.lot.state.kill() == KillState::Engaged)),
            "sell_working" => truth(|c, _| Ok(c.sell_working)),
            "human_sell_resting" => truth(|c, _| Ok(c.human_sell_resting)),
            "take_profit_resting" => truth(|c, _| Ok(c.take_profit_resting)),
            // A take-profit's own touch order (g17c never withdraws one take-profit for another).
            "request_is_take_profit" => truth(|c, _| match &c.request {
                Request::Sell(sell) => {
                    Ok(matches!(sell.cause, Cause::HumanTp | Cause::Tp2TakeProfit))
                }
                Request::Raise(_) | Request::Add(_) => Ok(false),
            }),
            "human_buy_working" => truth(|c, _| Ok(c.human_buy_working)),
            // FLOW-1018 §1-9 (g17t): the account's venue refuses the pair's buy beside its sell.
            "venue_refuses_buy_beside_sell" => truth(|c, _| Ok(c.account.opposite_buy_refused)),
            "protection_overdue" => truth(|c, _| Ok(protection_overdue(c.lot, c.now))),
            "reissue_backoff_holds" => truth(|c, _| Ok(c.backoff.is_some())),
            // The catalogue's meaning: a provisional capital action's undelivered shares, or a
            // frozen lot's (g7c). A plain lot's zero — the broker holding none of its shares
            // (FIX-1025 A10) — is the sale's own hold (`BROKER_HOLDING_SHORT`, `emit_exit`).
            "sell_ceiling_zero" => truth(|c, _| {
                let capital_action = c
                    .lot
                    .state
                    .rebases()
                    .iter()
                    .any(|r| r.status == stock_position::RebaseStatus::Provisional);
                Ok((c.lot.memory.contradicted || capital_action)
                    && c.account
                        .sell_ceilings
                        .get(c.lot.lot_id.as_str())
                        .is_some_and(|ceiling| ceiling.raw() <= 0))
            }),
            "ledger_lt_qty" => truth(|c, _| Ok(c.lot.state.qty().raw() > c.ledger())),
            "ledger_le_zero" => truth(|c, _| Ok(c.lot.state.qty().raw() > 0 && c.ledger() <= 0)),
            "reduce_qty_gt_ledger" => truth(|c, _| match &c.request {
                Request::Sell(sell) => Ok(sell.qty.is_some_and(|qty| qty.raw() > c.ledger())),
                Request::Raise(_) | Request::Add(_) => Ok(false),
            }),
            "pm_no_positive_r" => truth(|c, _| {
                let Some(price) = c.price else {
                    return Err(input_missing("quote"));
                };
                LotGeometry::of(
                    &c.lot.state,
                    price.price,
                    c.lot.memory.high_water,
                    c.lot.memory.risk_anchor,
                )
                .map(|geometry| geometry.is_none())
                .map_err(|_| input_unsupported("quote"))
            }),
            "decision_data_actionable" => truth(|c, _| {
                let reads = match &c.request {
                    Request::Sell(sell) => reads_print(sell),
                    Request::Raise(_) => true,
                    Request::Add(add) => match add.kind {
                        // A pyramid add is decided on the bar it read.
                        AddKind::Pyramid(_) => true,
                        // A planned rung's add is priced by its plan, not a print.
                        AddKind::Main | AddKind::Leg => false,
                    },
                };
                Ok(!reads || c.price.is_some_and(|price| actionable(price.quality)))
            }),
            // ── the session ──
            "manage_window" => truth(|c, _| Ok(c.manage_ok)),
            "matching_window" => truth(|c, _| Ok(c.matching_ok)),
            "ext_order_window" => truth(|c, _| match &c.request {
                Request::Sell(_) => Ok(c.extended && c.matching_ok),
                Request::Raise(_) | Request::Add(_) => Ok(false),
            }),
            "session_known" => truth(|c, _| Ok(c.session.is_some())),
            "session_regular" => truth(|c, _| Ok(c.session == Some(SessionState::Regular))),
            // An entry's pre-open order window (FIX-1021 A3): no held lot's request reads it.
            "pre_open_orders" => truth(|_, _| Ok(false)),
            "add_window_open" => truth(|c, _| {
                Ok(c.session == Some(SessionState::Regular) && add_window_open(c.calendar, c.now))
            }),
            // ── the account and the instrument ──
            "draining" => truth(|c, _| Ok(c.draining)),
            // §9-5 (8th audit I1-A): a live account's request whose frames the live link's room
            // left this tick cannot take.
            "account_frames_held" => {
                truth(|c, _| Ok(c.live_room.is_some_and(|room| room < c.frames)))
            }
            "new_risk_blocked" => truth(|c, _| Ok(c.account.new_risk_block.is_some())),
            "replay_mode" | "unquoted_adds" => truth(|c, _| Ok(c.account.unquoted_adds)),
            "warn_freeze" => truth(|c, _| Ok(c.instrument.warn_freeze)),
            "paper_not_tradable" => {
                truth(|c, _| Ok(c.account.untradable.contains(c.lot.instrument())))
            }
            "ca_unresolved" => {
                truth(|c, _| Ok(c.account.capital_actions.contains_key(c.lot.instrument())))
            }
            // FLOW-1018 §1-1 (G2 strategy audit H3): a junk rule holds for the lot's instrument
            // now — its every new buy holds (g12ja); a filter not judged is false.
            "add_junk_now" => {
                truth(|c, _| Ok(c.account.junk_blocks.contains_key(c.lot.instrument())))
            }
            // 정민님 2026-11-01 ("S,A등급만 매수"): the stock's grade, judged as an entry's, outside
            // the grades the lot's strategy admits — its every machine buy holds (g19c6a).
            "add_stock_grade_not_admitted" => truth(|c, _| Ok(c.stock_graded_out)),
            // ── a pyramid add's (pyramid_gate, pyramid_size, cash_short, withdraw_plan) ──
            "add_live" => truth(|c, _| {
                Ok(c.pyramid().is_some()
                    && c.lot.state.pyramid_book().is_some_and(|book| book.add_live))
            }),
            "add_limit_off_scale" => truth(|c, _| Ok(c.pyramid().is_some_and(|f| f.off_scale))),
            "absorb_add_request" => truth(|c, _| Ok(c.pyramid().is_some_and(|f| f.absorb))),
            "pyramid_size_liquidity" => truth(|c, _| Ok(c.pyramid().is_some_and(|f| f.liquidity))),
            "pyramid_size_notional_cap" => {
                truth(|c, _| Ok(c.pyramid().is_some_and(|f| f.notional_cap)))
            }
            "pyramid_sizing_refused" => {
                truth(|c, _| Ok(c.pyramid().is_some_and(|f| f.sizing_refused)))
            }
            "pyramid_cash_short" => truth(|c, _| Ok(c.pyramid().is_some_and(|f| f.cash_short))),
            // What withdraw_plan's discards leave live (PyramidBook::plan_live after them).
            "plan_rungs_open" => truth(|c, _| {
                let state = &c.lot.state;
                Ok(c.pyramid().is_some()
                    && (state.entry_is_live()
                        || state.ladder().rungs().iter().any(|rung| {
                            matches!(rung.kind(), RungKind::Main | RungKind::Ladder)
                                && rung.status().is_open()
                        })))
            }),
            // ── another class's questions: an entry's ──
            "accumulation_plan_unsupported"
            | "capital_policy_unsupported"
            | "draft_already_ordered"
            | "draft_expired"
            | "draft_stale"
            | "entry_ai_earnings_defer"
            | "entry_ai_not_final"
            | "entry_earnings_ahead"
            | "entry_d3_filter_hit"
            | "entry_grade_not_admitted"
            | "entry_grade_ungraded"
            | "entry_hold_window_open"
            | "entry_junk_now"
            | "entry_ladder_story_weak"
            | "entry_rebuy_above_exit"
            | "entry_reentry_cooldown"
            | "entry_score_below_threshold"
            | "entry_score_coverage_low"
            | "entry_stock_grade_not_admitted"
            | "entry_size_capital_deny"
            | "entry_size_data_not_ready"
            | "entry_size_liquidity_deny"
            | "entry_size_safety_deny"
            | "facts_adv_negative"
            | "facts_market_mismatch"
            | "facts_missing"
            | "facts_scale_mismatch"
            | "instrument_claimed_earlier"
            | "instrument_held"
            | "instrument_working"
            | "intent_registered"
            | "kill_scope_engaged"
            | "risk_budget_unsupported"
            | "risk_sizing"
            | "scenario_has_stop"
            | "starter_stale" => truth(|c, _| match &c.request {
                Request::Sell(_) | Request::Raise(_) => Ok(false),
                Request::Add(add) => match add.kind {
                    AddKind::Main | AddKind::Leg | AddKind::Pyramid(_) => Ok(false),
                },
            }),
            _ => None,
        }
    }

    fn state(_name: &str) -> Option<StateArm<Self>> {
        None
    }

    fn param(name: &str) -> Option<Number<Self>> {
        match name {
            // The market event's age a request stops at, by class (map A1.7): a sell's
            // 30 minutes (ESCALATE_TIER_NS); new risk's 15 (ENTRY_BLOCK_TIER_NS) with its slice.
            "market_stale_ns" => number(|c, _| match &c.request {
                Request::Sell(_) | Request::Raise(_) => {
                    Fixed::new(ESCALATE_TIER_NS, 0).map_err(|_| input_unsupported("market_event"))
                }
                Request::Add(_) => Fixed::new(ENTRY_BLOCK_TIER_NS, 0)
                    .map_err(|_| input_unsupported("market_event")),
            }),
            _ => None,
        }
    }
}

impl FeatureSubject for RequestCtx<'_> {
    fn subject(&self) -> Subject {
        Subject {
            market: self.lot.market(),
            instrument: self.lot.instrument().to_owned(),
            session: None,
            anchors: SubjectAnchors {
                first_fill_ns: self.lot.memory.first_fill_ns,
                avg_price: Some(self.lot.state.avg_price()),
                decision_price: self.price,
                ..SubjectAnchors::default()
            },
            params: BTreeMap::new(),
            // A held lot: no candidate setup, no score read.
            setup: None,
            score: None,
        }
    }
}
