//! The resting buys the clock withdraws, for one lot (preservation map C.10
//! `resting_withdrawals`): the ladder on the clock — every working rung under a §7-1c warn
//! filing (w1; not the lot's own entry), a working ⑥.5 add before the closing call or while the
//! VI state is not clear (w2a, w2b), the lot's own entry and the main entry before the closing
//! call (w3a), the lot's own resting entry before the open when a fresh open estimate is at or
//! under its `X` (w3g, FIX-1025 D6: a person's line, else the structure level frozen at the
//! entry — the package's close-confirm model is not read; no fresh estimate is recorded once a
//! session, w3n, and withdraws nothing — an entry not yet placed is held by the planning pass on
//! the same check, `runner::resting`); a working ladder leg rests through the close (w4 removed, FIX-1025 H3),
//! and a chase entry is no longer cancelled 10 s after it went out (w3c removed, FIX-1025 D7: a
//! print over its limit withdraws it, ladder w3r on the print). A cancel adds no risk: the clock
//! reads no gate. A lot whose account the call has no gates for reads its instrument as unknown,
//! as the tag did.

use stock_data::calendar::{MarketCalendar, local_datetime, market_tz};
use stock_features::Sources;
use stock_judge::machines::Ladder;
use stock_judge::{Machine, Verb};

use super::super::{
    Cause, InstrumentGates, ManageError, ManageGates, ManageOutput, ManagedLot, Work, want_cancel,
};
use super::rung::{RungRef, RungScope, cancel_reason, ladder_on, rungs};

const EVENT: &str = "clock";

/// The code w3n records (module doc).
const OPEN_ESTIMATE_MISSING: &str = "LADDER_OPEN_ESTIMATE_MISSING";

/// The clock's withdrawals for `lot` at `now`, `window` the regular session's add window
/// (module doc).
pub(in crate::composition::manage) fn withdraw_tick(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    gates: &ManageGates,
    calendar: &dyn MarketCalendar,
    window: bool,
    now: i64,
) -> Result<(), ManageError> {
    let judgment = work.judgment;
    let account = gates.accounts.get(lot.account.account_id());
    let instrument = account
        .and_then(|account| account.instruments.get(lot.instrument()))
        .copied()
        .unwrap_or(InstrumentGates::UNKNOWN);
    // The clock carries no lanes: the instrument's part of the account's sources is all it
    // reads (the VI state, the open estimate).
    let sources = account.map_or_else(Sources::default, |account| {
        account.sources.subset(lot.market(), lot.instrument())
    });
    let estimate = sources
        .open_estimate(lot.market(), lot.instrument())
        .cloned();
    let scope = RungScope {
        package: None,
        instrument: Some(&instrument),
        add_window: Some(window),
        price: None,
        calendar: Some(calendar),
        now,
        freeze_filings: account
            .and_then(|account| account.freeze_filings.get(lot.position_id.as_str()))
            .map(Vec::as_slice),
        open_estimate: estimate.as_ref(),
    };
    let mut cancels = Vec::new();
    let mut missing = None;
    for acted in ladder_on(judgment, &work.traces, lot, scope, EVENT, sources)? {
        for action in &acted.actions {
            let code = action.args.first().map_or("", String::as_str);
            match action.verb {
                Verb::Cancel => {
                    let intent = acted
                        .intent
                        .clone()
                        .ok_or(ManageError::Internal("a working rung without its order"))?;
                    cancels.push((intent, cancel_reason(code)?));
                }
                // w3n: what the gap-down check could not read, for the record.
                Verb::Record if code == OPEN_ESTIMATE_MISSING && acted.rung == RungRef::Entry => {
                    let gap = rungs(lot, scope)
                        .into_iter()
                        .find(|(ctx, _)| ctx.rung == RungRef::Entry)
                        .map(|(ctx, _)| ctx.open_estimate_gap())
                        .unwrap_or_default();
                    missing = Some((acted.intent.clone(), gap));
                }
                other => {
                    return Err(ManageError::Judgment(format!(
                        "{}.{}: `{}` is not acted on the clock",
                        Ladder::ID,
                        acted.row,
                        other.spelling()
                    )));
                }
            }
        }
    }
    if let Some((intent_id, gap)) = missing {
        lot.memory.open_check_noted =
            Some(local_datetime(now, market_tz(lot.market())).date_naive());
        work.output(ManageOutput::Recorded {
            position_id: lot.position_id.clone(),
            cause: Cause::Lattice,
            code: OPEN_ESTIMATE_MISSING.to_owned(),
            detail: Some(format!(
                "the gap-down check before the open could not read the estimate ({gap}): the \
                 resting entry stays"
            )),
            intent_id,
        });
    }
    for (intent, reason) in &cancels {
        want_cancel(work, lot, intent, *reason)?;
    }
    Ok(())
}
