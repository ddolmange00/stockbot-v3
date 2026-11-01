//! A pyramid add the pm machine asked on a bar (preservation map C.8 `pyramid_step`,
//! `pyramid_gate`, `withdraw_plan`; `STRATEGY.md` §7-1 ⑥.5 and §7-1b, STR-32 WP6): the add goes
//! out only through the gates an entry passes, after the plan's unfilled rungs are withdrawn, as
//! a `LIMIT` `BUY` the reducer records as a `PYRAMID` rung.
//!
//! The bar's price reaches the reducer first, in the manage window and of actionable quality (the
//! clock, and the mark the add's in-profit check reads). The add is sized before the gate — the
//! entry caps (`pyramid_size`: 1 % of ADV when known; the instrument's notional cap — the
//! account's, or a ladder profile lot's own, 정민님 X6 — holds the absorption add only, a pyramid
//! add is exempt, 정민님 2026-10-21) and the account's free cash after the
//! call's buys (`cash_short`) — unless its limit is off the account's money scale, which holds it
//! first. A sizing whose arithmetic refuses holds this add alone (g19r, `ADD_REFUSED` with the
//! refusal): never the call, never the lot's other decisions. The gate's A chain with the
//! pyramid's rows: no add beside a working sell (g17), a book needed unless the account takes
//! unquoted adds (g15p), one add at a time (g19l), the scale (g19s), the sizing (g19q, g19n,
//! g19r), the cash (g19c), the plan still live (g19w). A pyramid that
//! reaches g19w or passes fires the ladder's `pyramid_armed` (p1 the planned main and legs
//! written off, p2 / p3 the working ones and a live entry asked to cancel
//! `PYRAMID_WITHDRAWS_PLAN`); held at g19w it waits `PLAN_WITHDRAWING` for the venue's answer.
//! Passed, the add's link records the forecast, the stop a full fill brings, the ADV clip, the
//! playbook's add trigger and the spread (정민님 결정 h: recorded, never a hold).

use stock_domain::human::ActionActor;
use stock_domain::numeric::Fixed;
use stock_features::DecisionPrice;
use stock_judge::machines::Ladder;
use stock_judge::{Machine, Verb};
use stock_position::{HoldPolicy, Rule, RungId, RungKind};
use stock_runtime::queue::PriorityClass;
use stock_runtime::tape::NumericObservation;

use super::super::{
    AccountGates, AddCap, AddPrefix, Added, BP, Cause, Decision, HoldEvidence, HoldReason, Judge,
    LiveRoom, ManageError, ManagedLot, PmPackage, PyramidBar, SizedAdd, Work, actionable,
    cash_short, discard_rungs, emit_add, feed_price, fixed_statistic, freeze_exempts,
    hold_evidenced, live_add_room, observation, pyramid_size, recaused, sizing_error_code,
    tape_error, want_cancel,
};
use super::effect::{self, AddGated, Under, add_details};
use super::lanes_unread;
use super::request::{AddKind, AddRequest, PyramidFacts};
use super::rung::{RungRef, RungScope, cancel_reason, ladder_on};
use crate::composition::plan::spread_refusal;

const EVENT: &str = "pyramid_armed";

/// The notional cap an instrument's absorption add and revised legs are held to (정민님 X6): a
/// ladder profile lot's own profile cap (C3 30 %), every other lot's the account's (§6 30 %). A
/// pyramid add is exempt (정민님 2026-10-21, [`AddCap::Exempt`]).
pub(super) fn instrument_cap_ppm(
    package: &PmPackage,
    lot: &ManagedLot,
    account: &AccountGates,
) -> Option<u32> {
    let profile_lot = lot
        .memory
        .ladder
        .as_ref()
        .is_some_and(|ladder| ladder.profile_leg_ttl_sessions.is_some());
    if profile_lot {
        package
            .ladder
            .and_then(|spec| spec.profile_notional_cap_ppm)
            .or(account.per_instrument_cap_ppm)
    } else {
        account.per_instrument_cap_ppm
    }
}

/// The pm machine's pyramid `add` for `lot` on its bar (`price`), under `under` (module doc).
#[allow(clippy::too_many_lines)]
pub(in crate::composition::manage) fn pyramid_add(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    judge: &Judge,
    under: &Under<'_>,
    price: DecisionPrice,
    add: &PyramidBar<'_>,
) -> Result<(), ManageError> {
    let judgment = work.judgment;
    let account = under.account;
    let cause = Cause::Rule(Rule::Pyramid);
    if judge.session_ok && actionable(add.quality) {
        feed_price(
            work,
            lot,
            add.now,
            add.source_seq,
            add.close,
            add.swing_low,
            add.quality,
            add.read,
            &HoldPolicy,
        )?;
    }

    // ── sized before the gate ──
    let off_scale = add.limit.scale() != account.money_scale;
    // 정민님 2026-10-21: 불타기 is exempt from the per-instrument cap; the absorption add — the one
    // system add under the average — stays held to it.
    let cap = if add.absorb.is_some() {
        AddCap::Held(instrument_cap_ppm(work.package(lot)?, lot, account))
    } else {
        AddCap::Exempt
    };
    let mut refusal = None;
    // §9-1 (lead 6e 10-14): a live account's caps hold the add's shares before it is sized
    // (`live_add_room`, its projected stop then the clipped add's); under one share its sizing
    // is refused (g19r, `ADD_REFUSED`) and nothing is withdrawn.
    let mut live_shares = None;
    let mut live_note = None;
    if !off_scale {
        let spent = work
            .live_spent
            .get(lot.account.account_id())
            .copied()
            .unwrap_or(0);
        match live_add_room(account, lot, None, spent, add.qty, add.limit)? {
            LiveRoom::Fits => {}
            LiveRoom::Clip { shares, binding } => {
                live_shares = Some(shares);
                live_note = Some((shares, binding));
            }
            LiveRoom::Short { code, detail } => refusal = Some((code, detail)),
        }
    }
    let sizing = if off_scale || refusal.is_some() {
        None
    } else {
        match pyramid_size(lot, judge, account, add, cap, live_shares) {
            Ok(sizing) => Some(sizing),
            Err(error) => {
                refusal = Some((sizing_error_code(&error), error.to_string()));
                None
            }
        }
    };
    let cash = match &sizing {
        Some(Ok(sized)) => match cash_short(work, lot, account, sized.qty, add.limit) {
            Ok(short) => short,
            Err(error) => {
                refusal = Some((sizing_error_code(&error), error.to_string()));
                None
            }
        },
        Some(Err(_)) | None => None,
    };
    let refused = |reason: HoldReason| matches!(&sizing, Some(Err((held, _))) if *held == reason);
    let facts = PyramidFacts {
        off_scale,
        liquidity: refused(HoldReason::Liquidity),
        notional_cap: refused(HoldReason::NotionalCap),
        sizing_refused: refusal.is_some(),
        cash_short: cash.is_some(),
        // The warn freeze's one exception: the absorption add of the filing that alone freezes
        // the lot (G2 audit MED 6, lead 10-18), or of a lot no filing freezes.
        absorb: add.absorb.as_ref().is_some_and(|grant| {
            freeze_exempts(
                &grant.filing,
                account
                    .freeze_filings
                    .get(lot.position_id.as_str())
                    .map(Vec::as_slice),
            )
        }),
    };
    let mut details = add_details(lot, account, under);
    details.push((
        "g15p",
        "no top of book to judge the add's quote by".to_owned(),
    ));
    details.push((
        "g19s",
        format!(
            "the add's limit is at scale {}, the account's money at {}",
            add.limit.scale(),
            account.money_scale
        ),
    ));
    if let Some(Err((held, detail))) = &sizing {
        let row = if *held == HoldReason::Liquidity {
            "g19q"
        } else {
            "g19n"
        };
        details.push((row, detail.clone()));
    }
    if let Some((_, refusal)) = &refusal {
        details.push(("g19r", format!("the add's sizing refused: {refusal}")));
    }
    if let Some((detail, _)) = &cash {
        details.push(("g19c", detail.clone()));
    }

    // ── the gate ──
    let request = AddRequest {
        cause,
        kind: AddKind::Pyramid(facts),
        human: false,
    };
    let withdrawing =
        match effect::gate_add(work, lot, judgment, request, Some(price), &details, under)? {
            AddGated::Held {
                row,
                reason,
                detail,
            } if row != "g19w" => {
                // g19r's error as an argument: its registered code (lead 6e 10-14).
                let evidence = match (cash, &refusal) {
                    (Some((_, evidence)), _) if row == "g19c" => evidence,
                    (_, Some((code, _))) if row == "g19r" => HoldEvidence {
                        error: Some(*code),
                        ..HoldEvidence::default()
                    },
                    _ => HoldEvidence::default(),
                };
                hold_evidenced(work, lot, cause, reason, detail, evidence);
                return Ok(());
            }
            AddGated::Held { reason, detail, .. } => Some((reason, detail)),
            AddGated::Pass => None,
        };

    // ── the plan leaves first (ladder pyramid_armed) ──
    let decision = Decision {
        cause,
        actor: ActionActor::Auto,
        facts: add.read.to_vec(),
        class: PriorityClass::Position,
        source_seq: add.source_seq,
        at_ns: add.now,
        account,
        context: judge.context(),
    };
    let scope = RungScope {
        package: Some(work.package(lot)?),
        instrument: None,
        add_window: None,
        price: None,
        calendar: None,
        now: add.now,
        freeze_filings: None,
        open_estimate: None,
    };
    let sources = lanes_unread(judgment, Ladder::ID, EVENT)?;
    let mut discards = Vec::new();
    let mut cancels = Vec::new();
    for acted in ladder_on(judgment, &work.traces, lot, scope, EVENT, sources)? {
        for action in &acted.actions {
            match (action.verb, acted.rung) {
                (Verb::DiscardRung, RungRef::Plan(index)) => discards.push(index),
                (Verb::Cancel, _) => {
                    let code = action.args.first().map_or("", String::as_str);
                    let intent = acted
                        .intent
                        .clone()
                        .ok_or(ManageError::Internal("a working rung without its order"))?;
                    cancels.push((intent, cancel_reason(code)?));
                }
                (other, _) => {
                    return Err(ManageError::Judgment(format!(
                        "{}.{}: `{}` is not acted on an armed pyramid",
                        Ladder::ID,
                        acted.row,
                        other.spelling()
                    )));
                }
            }
        }
    }
    discard_rungs(
        work,
        lot,
        &recaused(&decision, Cause::LadderDiscard),
        &discards,
    )?;
    for (intent, reason) in &cancels {
        want_cancel(work, lot, intent, *reason)?;
    }
    if let Some((reason, detail)) = withdrawing {
        hold_evidenced(work, lot, cause, reason, detail, HoldEvidence::default());
        return Ok(());
    }

    // ── the add ──
    let Some(Ok(SizedAdd {
        qty,
        projected_stop,
        adv_cap_qty,
    })) = sizing
    else {
        return Err(ManageError::Internal(
            "a pyramid add passed the gate unsized",
        ));
    };
    let rung = RungId::new(format!(
        "pyramid{}",
        lot.state
            .ladder()
            .rungs()
            .iter()
            .filter(|rung| rung.kind() == RungKind::Pyramid)
            .count()
            + 1
    ))?;
    let mut evidence = vec![
        observation("forecast_score", fixed_statistic(add.forecast.score)?)?,
        observation(
            "forecast_axes",
            Fixed::new(i64::from(add.forecast.axes), 0)?,
        )?,
        // What the stop becomes if the whole add fills at its limit; a part fill or a cancel
        // leaves it where its fills put it — the `stop_after` of each fill's `POSITION_MUTATION`
        // link is the stop it did leave.
        observation("projected_stop_full_fill", projected_stop)?,
        // The participation clip as an entry states it (`plan.rs` `CAPITAL_DECISION`): its share
        // cap, or that ADV is unknown and the add was not clipped (NOT_READY: the runner has no
        // ADV source).
        match adv_cap_qty {
            Some(cap) => observation("adv_cap_qty", Fixed::new(cap, 0)?)?,
            None => observation("adv_absent", Fixed::new(1, 0)?)?,
        },
    ];
    if let Some((shares, binding)) = live_note {
        evidence.push(observation("live_cap_shares", Fixed::new(shares, 0)?)?);
        evidence.push(observation(binding, Fixed::new(1, 0)?)?);
    }
    if let Some(code) = add.trigger.as_deref() {
        evidence.push(
            NumericObservation::new(
                format!(
                    "pm_add_{}",
                    code.strip_prefix("PM_ADD_")
                        .unwrap_or(code)
                        .to_ascii_lowercase()
                ),
                1,
                0,
            )
            .map_err(tape_error)?,
        );
    }
    match judge.instrument.book {
        // A replay plans without a book: the spread passed unobserved.
        None => evidence.push(observation("spread_unobserved", Fixed::new(1, 0)?)?),
        // 정민님 결정 h (2026-10-13): the entry spread (50 bp of the mid) is recorded on the add —
        // its width in bp of the mid, floored, and whether it is over the cap — never a hold.
        Some(book) => {
            let (bid, ask) = (i128::from(book.bid().raw()), i128::from(book.ask().raw()));
            let spread_bp = (2 * i128::from(BP) * (ask - bid)).div_euclid(ask + bid);
            evidence.push(NumericObservation::new("spread_bp", spread_bp, 0).map_err(tape_error)?);
            evidence.push(observation(
                "spread_above_cap",
                Fixed::new(i64::from(spread_refusal(Some(book)).is_some()), 0)?,
            )?);
        }
    }
    let intent_id = decision.id(lot);
    match emit_add(
        work,
        lot,
        &decision,
        // FLOW-1018 §1-5 rule 4: the absorption add goes by the reducer's own block.
        match &add.absorb {
            Some(grant) => super::super::AddRequest::Absorb {
                rung,
                limit: add.limit,
                qty,
                grant: grant.clone(),
            },
            None => super::super::AddRequest::Pyramid {
                rung,
                limit: add.limit,
                qty,
            },
        },
        AddPrefix::Lot,
        intent_id,
        evidence,
        super::super::OrderTerms::MACHINE,
    )? {
        Added::Sent(_) => lot.memory.last_hold = None,
        Added::Held(reason, detail, evidence) => {
            hold_evidenced(work, lot, cause, reason, detail, evidence);
        }
        Added::NoBudget => {
            return Err(ManageError::Internal(
                "a pyramid add is not sized against the 1R headroom",
            ));
        }
    }
    Ok(())
}
