//! The core invalidation of a held playbook lot (preservation map B.3 `invalid_step` and the
//! host's `invalid.rs`, gone with it; 정민님 §19 ⑨, lead 46 17:3x): the invalid machine on a bar,
//! over the feature layer's conditions (`invalid_*_condition`) and the host's arms — which apply
//! to the lot's playbook (PB-BRK read as PB-BRK-PB after its D1 confirmation), which it took
//! already, whether a ladder leg is open.
//!
//! * `freeze`, decided first on the bar: PB-MOM's entry bar low and PB-EVT's gap midpoint frozen
//!   on the bar they price (the feature layer's `fill_bar_low`, `gap_midpoint`), so the bar's
//!   conditions and levels read them (`invalid_step` froze them before it judged).
//! * `bar`, decided right after it — where `invalid_step` ran: after the zone machine, before the
//!   PB-BRK breakout bar is frozen (`freeze_breakout`), so its first decision after the fill reads
//!   the lot as the tag's did — and settled in stage 2 with the exit and pm machines (`bar.rs`):
//!   a condition's first hold records
//!   its code in the memory's held marks (taken once) with the level a raise-type one raises to
//!   (B2's band floor and R2's spring low frozen then, M2's entry bar low) and the feature
//!   layer's reading (`SubjectExplanation::invalid`); a wait-type one withdraws the legs not yet
//!   filled under its code, its mark naming the support revision (`pm::NEXT_SUPPORT_LINK`). Its
//!   raises — the first hold's and the kept ones' — are compose's. On a bar whose sell is the
//!   zone's take-profit nothing of it is applied (lead 10-14 Q4: the tag's early exit came
//!   first).

use std::collections::BTreeMap;

use stock_domain::human::ActionActor;
use stock_domain::numeric::Price;
use stock_features::DecisionPrice;
use stock_judge::machines::{Invalid, InvalidState};
use stock_judge::{Machine, MachineDecisions, Subject, Verb, decide_batch};
use stock_runtime::queue::PriorityClass;
use stock_strategy::playbook::pm::NEXT_SUPPORT_LINK;

use super::super::{
    AccountGates, BarView, Cause, Decision, InstrumentGates, InvalidMark, Judge, ManageError,
    ManagedLot, PmPackage, Work, withdraw_zone_legs,
};
use super::bar::{BarFacts, lanes};
use super::levels::level;
use super::lot::LotCtx;
use super::zone::ZoneRead;
use super::{lot_sources, matrix};

/// The invalid machine's decisions on a bar and the feature layer's readings of its conditions
/// (for their marks).
pub(super) type Decided = (MachineDecisions, BTreeMap<&'static str, String>);

/// The invalid machine on `lot`'s bar (module doc): the freeze event decided and applied, then
/// the bar decided for compose.
#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
pub(super) fn decide(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    package: &PmPackage,
    input: &BarView<'_>,
    facts: &BarFacts,
    price: DecisionPrice,
    (instrument, account): (&InstrumentGates, &AccountGates),
    now: i64,
) -> Result<Decided, ManageError> {
    const EVENT: &str = "freeze";
    let judgment = work.judgment;
    let frozen: Vec<(String, Option<Price>)> = {
        let ctx = LotCtx {
            lot,
            package,
            instrument,
            price: Some(price),
            suspected: false,
            bar: Some(facts),
            close: None,
            ext: None,
            command: None,
            invalidated: None,
            kill: None,
            now,
        };
        let sources = lot_sources(
            judgment,
            Invalid::ID,
            EVENT,
            &lanes(lot, input, package.trigger_tf, &account.sources),
            input.calendar,
            now,
        )?;
        let judged = matrix(
            judgment,
            Invalid::ID,
            EVENT,
            std::slice::from_ref(&ctx),
            sources,
            now,
        )?;
        let decided = decide_batch(
            &judgment.set().invalid,
            &[Subject {
                state: InvalidState::Watching,
                event: Some(EVENT.to_owned()),
            }],
            &judged.atoms,
        )?
        .into_iter()
        .next()
        .ok_or(ManageError::Internal("an invalid decision for no lot"))?;
        let row = judged.row(0);
        let mut frozen = Vec::new();
        for decision in &decided.independent {
            for action in &decision.actions {
                let name = action.args.first().map_or("", String::as_str);
                match action.verb {
                    Verb::Freeze => frozen.push((name.to_owned(), level(name, &ctx, &row))),
                    other => {
                        return Err(ManageError::Judgment(format!(
                            "{}.{}: `{}` is not acted on the freeze event",
                            Invalid::ID,
                            decision.row,
                            other.spelling()
                        )));
                    }
                }
            }
        }
        frozen
    };
    let scale = lot.state.avg_price().scale();
    if let Some(memory) = lot.memory.invalid.as_mut() {
        for (name, value) in frozen {
            let value = value.filter(|value| value.scale() == scale);
            match name.as_str() {
                "entry_bar_low" => memory.entry_bar_low = memory.entry_bar_low.or(value),
                "gap_mid" => memory.gap_mid = memory.gap_mid.or(value),
                other => {
                    return Err(ManageError::Judgment(format!(
                        "invalid: `{other}` is no value the freeze event keeps"
                    )));
                }
            }
        }
    }
    // The bar, on the values frozen now.
    let ctx = LotCtx {
        lot,
        package,
        instrument,
        price: Some(price),
        suspected: false,
        bar: Some(facts),
        close: None,
        ext: None,
        command: None,
        invalidated: None,
        kill: None,
        now,
    };
    let sources = lot_sources(
        judgment,
        Invalid::ID,
        "bar",
        &lanes(lot, input, package.trigger_tf, &account.sources),
        input.calendar,
        now,
    )?;
    let judged = matrix(
        judgment,
        Invalid::ID,
        "bar",
        std::slice::from_ref(&ctx),
        sources,
        now,
    )?;
    let readings = judged
        .explanation(0)
        .map(|explanation| explanation.invalid.clone())
        .unwrap_or_default();
    let decided = decide_batch(
        &judgment.set().invalid,
        &[Subject {
            state: InvalidState::Watching,
            event: Some("bar".to_owned()),
        }],
        &judged.atoms,
    )?
    .into_iter()
    .next()
    .ok_or(ManageError::Internal("an invalid decision for no lot"))?;
    Ok((
        MachineDecisions::of(&decided, InvalidState::Watching),
        readings,
    ))
}

/// The invalid machine's rows on `lot`'s bar applied (module doc): `decided` its decisions,
/// `readings` the feature layer's by condition column, `priced` the bar's level functions.
pub(super) fn apply(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    decided: &MachineDecisions,
    readings: &BTreeMap<&'static str, String>,
    priced: &dyn Fn(&str) -> Option<Price>,
    (judge, account): (&Judge, &AccountGates),
    zread: ZoneRead<'_>,
) -> Result<(), ManageError> {
    for row in &decided.decided {
        let mut raise_to = None;
        let mut withdrew = false;
        for action in &row.actions {
            let arg = action.args.first().map_or("", String::as_str);
            match action.verb {
                // The raise itself is compose's; its level is the mark's.
                Verb::RaiseStop => raise_to = priced(arg),
                // The first hold's level is the one the raise read: frozen as the mark's.
                Verb::Freeze => {}
                Verb::WithdrawLegs => {
                    let decision = Decision {
                        cause: Cause::from_code(arg)?,
                        actor: ActionActor::Auto,
                        facts: zread.read.to_vec(),
                        class: PriorityClass::Position,
                        source_seq: zread.source_seq,
                        at_ns: zread.now,
                        account,
                        context: judge.context(),
                    };
                    withdraw_zone_legs(work, lot, &decision)?;
                    withdrew = true;
                }
                Verb::Record => {
                    let column = format!(
                        "invalid_{}_condition",
                        arg.strip_prefix("PM_INVALID_")
                            .unwrap_or(arg)
                            .to_ascii_lowercase()
                    );
                    let reading = readings.get(column.as_str()).cloned().unwrap_or_default();
                    let detail = if withdrew {
                        format!("{reading} | {NEXT_SUPPORT_LINK}")
                    } else {
                        reading
                    };
                    if let Some(memory) = lot.memory.invalid.as_mut()
                        && !memory.held.iter().any(|mark| mark.code == arg)
                    {
                        memory.held.push(InvalidMark {
                            code: arg.to_owned(),
                            at_ns: zread.now,
                            raise_to,
                            detail,
                        });
                    }
                }
                other => {
                    return Err(ManageError::Judgment(format!(
                        "{}: `{}` is not acted on a bar",
                        row.row,
                        other.spelling()
                    )));
                }
            }
        }
    }
    Ok(())
}
