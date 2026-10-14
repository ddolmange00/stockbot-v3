//! The host drains, for one open lot of the account (SB-48 D2, preservation map C.10 `on_drain`):
//! every working buy — the entry, a ladder leg, the main entry, an add — is asked to cancel
//! `DRAIN_RESTING_BUY` (ladder l16), so none can fill while nothing runs to protect it. Sells are
//! untouched, no latch is set, and asking again for a buy already asked is nothing
//! (`want_cancel`), so the runner presents it on every draining tick.

use stock_judge::machines::Ladder;
use stock_judge::{Machine, Outcome, Subject, Verb, decide_batch};

use super::super::{ManageError, ManagedLot, Work, want_cancel};
use super::rung::{RungCtx, cancel_reason, rungs};
use super::{lanes_unread, matrix};

const EVENT: &str = "drain";

/// The drain for `lot` at `now` (module doc).
pub(in crate::composition::manage) fn drain_tick(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    now: i64,
) -> Result<(), ManageError> {
    let judgment = work.judgment;
    let mut cancels = Vec::new();
    {
        let (contexts, states): (Vec<RungCtx<'_>>, Vec<_>) = rungs(lot).into_iter().unzip();
        if contexts.is_empty() {
            return Ok(());
        }
        let subjects: Vec<Subject<Ladder>> = states
            .into_iter()
            .map(|state| Subject {
                state,
                event: Some(EVENT.to_owned()),
            })
            .collect();
        let sources = lanes_unread(judgment, Ladder::ID, EVENT)?;
        let judged = matrix(judgment, Ladder::ID, EVENT, &contexts, sources, now)?;
        let decided = decide_batch(&judgment.set().ladder, &subjects, &judged.atoms)?;
        for (ctx, decided) in contexts.iter().zip(decided) {
            let Outcome::Decided(decision) = &decided.chain else {
                return Err(ManageError::Judgment(format!(
                    "ladder on `{EVENT}` is undecided for a rung: its rows read nothing unknown"
                )));
            };
            for action in &decision.actions {
                match action.verb {
                    Verb::Cancel => {
                        let code = action.args.first().map_or("", String::as_str);
                        let intent = ctx
                            .intent()
                            .ok_or(ManageError::Internal("a working rung without its order"))?;
                        cancels.push((intent, cancel_reason(code)?));
                    }
                    other => {
                        return Err(ManageError::Judgment(format!(
                            "ladder.{}: `{}` is not acted on a drain",
                            decision.row,
                            other.spelling()
                        )));
                    }
                }
            }
        }
    }
    for (intent, reason) in &cancels {
        want_cancel(work, lot, intent, *reason)?;
    }
    Ok(())
}
