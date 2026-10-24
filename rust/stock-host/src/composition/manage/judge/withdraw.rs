//! The resting buys the clock withdraws, for one lot (preservation map C.10
//! `resting_withdrawals`): the ladder on the clock — every working rung under a §7-1c warn
//! filing (w1; not the lot's own entry), a working ⑥.5 add before the closing call or while the
//! VI state is not clear (w2a, w2b), the lot's own entry and the main entry before the closing
//! call, in a VI call in force, or still unfilled `ENTRY_UNFILLED_CANCEL_NS` after it went out
//! (w3a-w3c, WP8); a working ladder leg rests through the close (w4 removed, FIX-1025 H3). A
//! cancel adds no risk: the clock reads no gate. A lot whose account the call has no gates for
//! reads its instrument as unknown, as the tag did.

use stock_features::Sources;
use stock_judge::machines::Ladder;
use stock_judge::{Machine, Verb};

use super::super::{InstrumentGates, ManageError, ManageGates, ManagedLot, Work, want_cancel};
use super::rung::{RungScope, cancel_reason, ladder_on};

const EVENT: &str = "clock";

/// The clock's withdrawals for `lot` at `now`, `window` the regular session's add window
/// (module doc).
pub(in crate::composition::manage) fn withdraw_tick(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    gates: &ManageGates,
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
    // reads (the VI state).
    let sources = account.map_or_else(Sources::default, |account| {
        account.sources.subset(lot.market(), lot.instrument())
    });
    let scope = RungScope {
        package: None,
        instrument: Some(&instrument),
        add_window: Some(window),
        price: None,
        calendar: None,
        now,
        freeze_filings: account
            .and_then(|account| account.freeze_filings.get(lot.position_id.as_str()))
            .map(Vec::as_slice),
    };
    let mut cancels = Vec::new();
    for acted in ladder_on(judgment, &work.traces, lot, scope, EVENT, sources)? {
        for action in &acted.actions {
            match action.verb {
                Verb::Cancel => {
                    let code = action.args.first().map_or("", String::as_str);
                    let intent = acted
                        .intent
                        .clone()
                        .ok_or(ManageError::Internal("a working rung without its order"))?;
                    cancels.push((intent, cancel_reason(code)?));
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
    for (intent, reason) in &cancels {
        want_cancel(work, lot, intent, *reason)?;
    }
    Ok(())
}
