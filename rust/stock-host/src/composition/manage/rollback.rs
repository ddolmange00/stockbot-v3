//! The profile unit's sidecar state taken back out (safety audit 2 HIGH 1, lead decision 10-18
//! (a)) — `stockctl lots rollback-memory`, run once before a **binary-only** rollback to the build
//! before `plan/impl/FLOW-1018.md` §1-7 '구현 10-18 — 프로필' (the integration in the judgment
//! layer's shape, before wk/ff-t1 28c0bd690): that build refuses a sidecar carrying what the
//! profile unit added (`ManageMemory` and every part of it is `deny_unknown_fields`; its
//! `stock_judge::migrate` refuses an exit state or a TP1 state it does not know), so one bar
//! after the install every lot's restore would fail.
//!
//! The deploy's `-Rollback` restores the pre-deploy database backup with the previous release,
//! which never held this state — no conversion there. Rolling back past the judgment layer's
//! shape itself stays `-Rollback` only (the deploy script's "NO BINARY-ONLY ROLLBACK" notes).
//!
//! # What changes ([`rollback_sidecar`])
//!
//! | the profile unit's | becomes | what is lost |
//! |---|---|---|
//! | `profile` · `band` · `day_surge` · `day_climax` · `rebuy` | absent | the profile, the band's episode, the surge latch, the intraday climax latch (G2 L2), the rebuy watch — the old build manages the lot by its V5/V6-less rules |
//! | the exit machine's `BandRejected` (`x_exit` = `EXIT_BAND_REJECT_TAKE_PROFIT`) | `Holding` | the decided whole-lot take-profit (named in the report) |
//! | the TP1 machine's `Lined` (a day lot's every share's stop on the TP1 line) | `Waived` | nothing: the raised stop is the reducer's state, which stays |
//! | a working sell's cause `EXIT_BAND_REJECT_TAKE_PROFIT` · `PM_TP1_LINE_SELL` | `EXIT_BY_AVG_TAKE_PROFIT` (the old build's whole-lot take-profit) | its cause's name |
//! | a working sell's cause `EXIT_BAND_UNCLEAR_HALF` · `EXIT_DAY_SURGE_PART` | `PM_TP2_TAKE_PROFIT` (the old build's partial take-profit) | its cause's name |
//! | a recorded hold or a re-issue of a profile cause · a discretionary refusal's wait keyed by one | cleared | a hold's dedup mark, a wait's timer (transient) |
//! | a frozen lot's freeze instant (`contradicted_at_ns`) · a sell's `frozen` mark (G3 8th safety recheck MED 1 and 3) | absent | nothing the old build reads: it holds a frozen lot's every decision until a reconciliation, as it did |
//! | a person's ticket (`ticket`, owner ticket design 2026-10-19) | absent — refused while a stop line in force stands above the lot's stop (`SIDECAR_ROLLBACK_STOP_LINES`, lead int75 B: dropping it would lower those shares' stop to the lot's; the operator raises the lot's stop to the highest line first, `STOP_RAISE`) | the take-profit lines beyond the nearest (the single line, `human_tp`, stays at the nearest, for every share), the invalidation line, which planned legs are the person's |
//! | a working sell's cause `EXIT_HUMAN_STOP_LINE` (a higher stop line's sale) | `HUMAN_REDUCE` (the old build's person's protective partial sale) | its cause's name |
//! | a cancel reason `LADDER_LEG_WITHDRAWN_BELOW_STOP` · `LADDER_HUMAN_TP_YIELDS_TO_LEG` · `LADDER_TP_YIELDS_TO_EXIT` | `PYRAMID_WITHDRAWS_PLAN` · `HUMAN_TP_UNTOUCHED` · `PROTECT_CANCEL_FIRST` | its reason's name |
//!
//! Then the document is scanned: any value the profile unit introduced left anywhere — a
//! profile, band, exit or TP1 code, a field, a state — refuses the lot
//! (`SIDECAR_ROLLBACK_LEFTOVER`), so nothing the old build would refuse is written. `legacy` is
//! left as it is (it predates the unit).

use std::collections::BTreeSet;

use serde_json::Value;
use stock_strategy::playbook::profile::ProfileMark;
use stock_strategy::playbook::tp1::Tp1Mark;

use stock_domain::numeric::Price;

use super::sidecar::SidecarRefusal;
use super::{CancelReason, Cause, HoldReason, ManageMemory};

/// `ROLLED_BACK`: the document to store is [`SidecarRollback::document`].
pub const SIDECAR_ROLLED_BACK: &str = "ROLLED_BACK";
/// `NOTHING_TO_ROLL_BACK`: the lot carries none of the profile unit's state.
pub const SIDECAR_NOTHING_TO_ROLL_BACK: &str = "NOTHING_TO_ROLL_BACK";
/// A value the profile unit introduced is left after the changes: the lot is refused.
pub const SIDECAR_ROLLBACK_LEFTOVER: &str = "SIDECAR_ROLLBACK_LEFTOVER";
/// A person's stop line in force stands above the lot's stop (lead int75 B): the old build keeps
/// one stop, so dropping the line would lower its shares' stop — the lot is refused until its
/// stop is raised to the highest line (`STOP_RAISE`).
pub const SIDECAR_ROLLBACK_STOP_LINES: &str = "SIDECAR_ROLLBACK_STOP_LINES";

/// The memory fields the profile unit added, and the ticket's (owner ticket design 2026-10-19).
const FIELDS: [&str; 6] = [
    "profile",
    "band",
    "day_surge",
    "day_climax",
    "rebuy",
    "ticket",
];
/// The machine states it added: the exit machine's and the TP1 machine's.
const STATES: [&str; 2] = ["BandRejected", "Lined"];

/// What `stockctl lots rollback-memory` does with one stored sidecar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SidecarRollback {
    /// [`SIDECAR_ROLLED_BACK`] or [`SIDECAR_NOTHING_TO_ROLL_BACK`].
    pub outcome: &'static str,
    /// The document to store; `None` when nothing changes.
    pub document: Option<Value>,
    /// Every change, in words (the report's — what was dropped, mapped, lost).
    pub changes: Vec<String>,
}

/// The codes the profile unit introduced (its causes and record codes).
fn new_codes() -> BTreeSet<&'static str> {
    let mut codes: BTreeSet<&'static str> = ProfileMark::ALL.iter().map(|m| m.code()).collect();
    codes.insert(Tp1Mark::LineSet.code());
    codes.insert(Tp1Mark::LineSell.code());
    codes.insert(Tp1Mark::LineSellRetry.code());
    codes.insert(CancelReason::DayProfileWithdrawsLegs.code());
    codes.insert(CancelReason::PartSaleWithdrawsBuy.code());
    codes.insert(CancelReason::LegWithdrawnBelowStop.code());
    codes.insert(CancelReason::HumanTpYieldsToLeg.code());
    codes.insert(CancelReason::TpYieldsToExit.code());
    for cause in [
        Cause::BandRejectTakeProfit,
        Cause::BandUnclearHalf,
        Cause::DaySurgePart,
        Cause::SwingThirdPart,
        Cause::HumanStopLine,
        Cause::LegWithdrawnBelowStop,
        Cause::LegWithdrawnByPerson,
    ] {
        codes.insert(cause.code());
    }
    codes
}

/// Whether `cause` is one the profile unit introduced.
fn is_new(cause: Cause) -> bool {
    matches!(
        cause,
        Cause::Profile(_)
            | Cause::Tp1(Tp1Mark::LineSet | Tp1Mark::LineSell | Tp1Mark::LineSellRetry)
            | Cause::BandRejectTakeProfit
            | Cause::BandUnclearHalf
            | Cause::DaySurgePart
            | Cause::SwingThirdPart
            | Cause::HumanStopLine
            | Cause::LegWithdrawnBelowStop
            | Cause::LegWithdrawnByPerson
    )
}

/// The old build's cause of a working sell of a new `cause`; `None` = not a sell's cause.
fn old_sell_cause(cause: Cause) -> Option<Cause> {
    match cause {
        Cause::BandRejectTakeProfit | Cause::Tp1(Tp1Mark::LineSell) => {
            Some(Cause::ExitByAvgTakeProfit)
        }
        Cause::BandUnclearHalf | Cause::DaySurgePart | Cause::SwingThirdPart => {
            Some(Cause::Tp2TakeProfit)
        }
        Cause::HumanStopLine => Some(Cause::HumanReduce),
        _ => None,
    }
}

/// The old build's cancel reason of a new `reason`; `None` = one it knows.
fn old_cancel_reason(reason: Option<CancelReason>) -> Option<CancelReason> {
    match reason? {
        // G2 strategy audit M7 · G3 8th audit A-2 N-3 · the ticket's legs under a raised stop: the
        // old build's withdrawal of the plan (the same cancel, its reason's name).
        CancelReason::DayProfileWithdrawsLegs
        | CancelReason::PartSaleWithdrawsBuy
        | CancelReason::LegWithdrawnBelowStop => Some(CancelReason::PyramidWithdrawsPlan),
        CancelReason::HumanTpYieldsToLeg => Some(CancelReason::HumanTpUntouched),
        // Lead int75 A: a take-profit withdrawn for a decided exit - the old build's cancel-first.
        CancelReason::TpYieldsToExit => Some(CancelReason::ProtectCancelFirst),
        _ => None,
    }
}

/// Every string anywhere in `value` (object keys too) that is one of `codes`, with where.
fn leftovers(value: &Value, codes: &BTreeSet<&str>, at: &str, out: &mut Vec<String>) {
    match value {
        Value::String(text) if codes.contains(text.as_str()) => out.push(format!("{at} = {text}")),
        Value::Array(items) => {
            for (i, item) in items.iter().enumerate() {
                leftovers(item, codes, &format!("{at}[{i}]"), out);
            }
        }
        Value::Object(map) => {
            for (key, item) in map {
                if codes.contains(key.as_str()) {
                    out.push(format!("{at}.{key} (key)"));
                }
                leftovers(item, codes, &format!("{at}.{key}"), out);
            }
        }
        _ => {}
    }
}

/// The profile unit's fields and states in a written document: the flat document's top-level
/// fields, or the judgment part's `pm` values and its `exit` / `pm.tp1` states.
fn shape_leftovers(doc: &Value, out: &mut Vec<String>) {
    let Some(map) = doc.as_object() else {
        return;
    };
    for field in FIELDS {
        if map.contains_key(field) {
            out.push(format!("{field} (field)"));
        }
    }
    let Some(machines) = map
        .get(super::sidecar::SIDECAR_JUDGE)
        .and_then(|judge| judge.get("machines"))
        .and_then(Value::as_object)
    else {
        return;
    };
    if let Some(values) = machines
        .get("pm")
        .and_then(|pm| pm.get("values"))
        .and_then(Value::as_object)
    {
        for field in FIELDS {
            if values.contains_key(field) {
                out.push(format!("judge.pm.values.{field}"));
            }
        }
    }
    for machine in ["exit", "pm.tp1"] {
        if let Some(state) = machines
            .get(machine)
            .and_then(|m| m.get("state"))
            .and_then(Value::as_str)
            .filter(|state| STATES.contains(state))
        {
            out.push(format!("judge.{machine}.state = {state}"));
        }
    }
}

/// One stored sidecar with the profile unit's state taken out (module doc); `stop` = the lot's
/// stop in force as its book states it (`position_state.state_json`), or why it does not read —
/// read only when the lot keeps a person's stop lines.
///
/// # Errors
///
/// [`SidecarRefusal`]: a document that does not read (`SIDECAR_UNREADABLE`, `SIDECAR_SHAPE`), one
/// in which a value of the unit is left after the changes ([`SIDECAR_ROLLBACK_LEFTOVER`]), or one
/// whose stop line in force stands above the lot's stop ([`SIDECAR_ROLLBACK_STOP_LINES`]).
pub fn rollback_sidecar(
    stored: &Value,
    stop: Result<Option<Price>, String>,
) -> Result<SidecarRollback, SidecarRefusal> {
    let mut memory: ManageMemory =
        serde_json::from_value(stored.clone()).map_err(|error| SidecarRefusal {
            code: "SIDECAR_UNREADABLE",
            detail: error.to_string(),
        })?;
    // Lead int75 B (safety recheck MEDIUM): the old build keeps one stop for every share, so a
    // higher stop line dropped would lower its shares' stop to the lot's — refused, named.
    if let Some(ticket) = memory
        .ticket
        .as_ref()
        .filter(|ticket| !ticket.stops.is_empty())
    {
        let stop = stop.map_err(|why| SidecarRefusal {
            code: "SIDECAR_UNREADABLE",
            detail: format!("state_json (the lot's stop, read for its stop lines): {why}"),
        })?;
        let above: Vec<String> = ticket
            .stops
            .iter()
            .filter(|line| {
                stop.is_none_or(|stop| {
                    line.price.scale() != stop.scale() || line.price.raw() > stop.raw()
                })
            })
            .map(|line| format!("{}x{}", line.price.raw(), line.qty.raw()))
            .collect();
        if !above.is_empty() {
            return Err(SidecarRefusal {
                code: SIDECAR_ROLLBACK_STOP_LINES,
                detail: format!(
                    "stop lines {} stand above the lot's stop {}: the build before keeps one stop - \
                     raise the lot's stop to its highest line (STOP_RAISE), then roll back",
                    above.join(","),
                    stop.map_or_else(|| "-".to_owned(), |stop| stop.raw().to_string())
                ),
            });
        }
    }
    let mut changes = Vec::new();
    if memory.profile.take().is_some() {
        changes.push("profile dropped".to_owned());
    }
    if memory.band.take().is_some() {
        changes.push("band dropped (the strong band's episode and floor)".to_owned());
    }
    if memory.day_surge.take().is_some() {
        changes.push("day_surge dropped".to_owned());
    }
    if memory.day_climax.take().is_some() {
        changes.push("day_climax dropped (the intraday climax latch)".to_owned());
    }
    if memory.rebuy.take().is_some() {
        changes.push("rebuy dropped (the rebuy watch)".to_owned());
    }
    if memory.x_exit == Some(Cause::BandRejectTakeProfit) {
        memory.x_exit = None;
        changes.push(
            "exit BandRejected -> Holding: the decided whole-lot take-profit is lost".to_owned(),
        );
    }
    if let Some(tp) = memory.tp.as_mut()
        && tp.state == "Lined"
    {
        "Waived".clone_into(&mut tp.state);
        changes.push("TP1 Lined -> Waived (the raised stop stays the reducer's)".to_owned());
    }
    if memory.contradicted_at_ns.take().is_some() {
        changes.push("the freeze's instant dropped".to_owned());
    }
    if memory.ticket.take().is_some() {
        changes.push(
            "ticket dropped (the higher stop lines, the take-profit lines beyond the nearest, the \
             invalidation line): the lot's stop - its lowest line - holds every share"
                .to_owned(),
        );
    }
    for (intent, ticket) in &mut memory.exits {
        if ticket.frozen {
            ticket.frozen = false;
            changes.push(format!("working sell {intent}: its frozen mark dropped"));
        }
        if let Some(old) = old_sell_cause(ticket.cause) {
            changes.push(format!(
                "working sell {intent}: cause {} -> {}",
                ticket.cause.code(),
                old.code()
            ));
            ticket.cause = old;
        }
    }
    // G2 strategy audit M7: a leg's cancel asked for a day decision is the old build's
    // withdrawal of the plan (the same cancel, its reason's name).
    for (intent, track) in memory.buys.iter_mut().chain(
        memory
            .exits
            .iter_mut()
            .map(|(intent, ticket)| (intent, &mut ticket.order)),
    ) {
        // G3 8th audit A-2 N-3: a buy withdrawn before a partial sale, the same old name.
        if let Some(old) = old_cancel_reason(track.cancel_wanted) {
            changes.push(format!(
                "order {intent}: cancel reason {} -> {}",
                track.cancel_wanted.map_or("-", CancelReason::code),
                old.code()
            ));
            track.cancel_wanted = Some(old);
        }
        if let Some(mark) = track.human.as_mut()
            && let Some(old) = old_cancel_reason(mark.system)
        {
            mark.system = Some(old);
            changes.push(format!(
                "order {intent}: a person's mark's system reason -> {}",
                old.code()
            ));
        }
    }
    // G2 safety audit 2 LOW ⑤: the raise guard's episode mark is the unit's.
    if memory
        .unjudged
        .remove(super::judge::RAISE_OVER_PRICE_KEY)
        .is_some()
    {
        changes.push(format!(
            "the raise guard's mark {} cleared",
            super::judge::RAISE_OVER_PRICE_KEY
        ));
    }
    // 2026-10-22: the ladder-leg raise guard's episode mark is the unit's too.
    if memory
        .unjudged
        .remove(super::judge::RAISE_THROUGH_LEG_KEY)
        .is_some()
    {
        changes.push(format!(
            "the raise guard's mark {} cleared",
            super::judge::RAISE_THROUGH_LEG_KEY
        ));
    }
    // 2026-10-28: and the room floor's.
    if memory
        .unjudged
        .remove(super::judge::RAISE_NO_ROOM_KEY)
        .is_some()
    {
        changes.push(format!(
            "the raise guard's mark {} cleared",
            super::judge::RAISE_NO_ROOM_KEY
        ));
    }
    // LOW ⑥: a TP1 line sale's retry latch is the unit's (its state became Waived above).
    if let Some(tp) = memory.tp.as_mut()
        && tp.line_sale
    {
        tp.line_sale = false;
        changes.push("the TP1 line sale's retry latch cleared".to_owned());
    }
    if memory.last_hold.is_some_and(|hold| is_new(hold.cause)) {
        memory.last_hold = None;
        changes.push("a recorded hold of a profile cause cleared".to_owned());
    }
    // G3 8th audit A-1 F-A: the internal fault's hold reason is the unit's.
    if memory
        .last_hold
        .is_some_and(|hold| hold.reason == HoldReason::DecisionFault)
    {
        memory.last_hold = None;
        changes.push("a recorded GATE_DECISION_FAULT hold cleared".to_owned());
    }
    if memory
        .reissue
        .as_ref()
        .is_some_and(|reissue| is_new(reissue.cause))
    {
        memory.reissue = None;
        changes.push("a re-issue of a profile cause cleared".to_owned());
    }
    let codes = new_codes();
    let before = memory.exit_refused.len();
    memory
        .exit_refused
        .retain(|cause, _| !codes.contains(cause.as_str()));
    if memory.exit_refused.len() != before {
        changes.push("a discretionary refusal's wait of a profile cause cleared".to_owned());
    }
    let document = serde_json::to_value(&memory).map_err(|error| SidecarRefusal {
        code: "SIDECAR_UNREADABLE",
        detail: error.to_string(),
    })?;
    let mut left = Vec::new();
    shape_leftovers(&document, &mut left);
    leftovers(&document, &codes, "sidecar", &mut left);
    if !left.is_empty() {
        return Err(SidecarRefusal {
            code: SIDECAR_ROLLBACK_LEFTOVER,
            detail: left.join("; "),
        });
    }
    if changes.is_empty() {
        return Ok(SidecarRollback {
            outcome: SIDECAR_NOTHING_TO_ROLL_BACK,
            document: None,
            changes,
        });
    }
    Ok(SidecarRollback {
        outcome: SIDECAR_ROLLED_BACK,
        document: Some(document),
        changes,
    })
}
