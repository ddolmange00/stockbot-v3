//! The host drains, for one open lot of the account (SB-48 D2, preservation map C.10 `on_drain`):
//! every working buy — the entry, a ladder leg, the main entry, an add — is asked to cancel
//! `DRAIN_RESTING_BUY` (ladder l16), so none can fill while nothing runs to protect it. Sells are
//! untouched, no latch is set, and asking again for a buy already asked is nothing
//! (`want_cancel`), so the runner presents it on every draining tick.

use stock_judge::machines::Ladder;
use stock_judge::{Machine, Verb};

use super::super::{ManageError, ManagedLot, Work, want_cancel};
use super::lanes_unread;
use super::rung::{RungScope, cancel_reason, ladder_on};

const EVENT: &str = "drain";

/// The drain for `lot` at `now` (module doc).
pub(in crate::composition::manage) fn drain_tick(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    now: i64,
) -> Result<(), ManageError> {
    let judgment = work.judgment;
    let sources = lanes_unread(judgment, Ladder::ID, EVENT)?;
    let mut cancels = Vec::new();
    let scope = RungScope {
        package: None,
        instrument: None,
        add_window: None,
        price: None,
        calendar: None,
        now,
        freeze_filings: None,
        open_estimate: None,
    };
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
                        "ladder.{}: `{}` is not acted on a drain",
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
