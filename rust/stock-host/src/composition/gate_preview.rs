//! The gate preview — desk <-> runner parity 5 (lead 97, 2026-10-11;
//! `docs/research/2026-10-11-desk-runner-parity.md` checklist 1, "the runner's
//! reason now"; `plan/impl/STR-31-setups.md`, 5a): what the planner would make
//! of each candidate that waits for its entry if it triggered now.
//!
//! # What it judges
//!
//! Every candidate the scan holds waiting for its entry (`SCENARIO_READY`,
//! `WATCH` or `ARMED`: `scan.rs` `waits_for_entry`), for the Shadow account of
//! its market, at the tick's instant, by the planner's own path: the draft the
//! trigger would make (`scan.rs` `draft_for`, over the candidate's latest
//! decision that waited — `ScanRuntime::preview_source` — decided at the
//! tick's instant) through gates 0–5 (`plan.rs` `judge_one`: `batch_checks`,
//! `prepare`, `judge`). The functions are the real path's; only the call is
//! new.
//!
//! * **Alone** — each candidate is judged as the tick's only trigger: no
//!   instrument is claimed before it, so two waiting candidates on one
//!   instrument both state their own verdict.
//! * **Before arbitration** — the record's standing (gates –, 1), arbitration
//!   with the outbox's room (gate 6) and the order (7) are not judged: a
//!   preview that passes is sized before arbitration, never "would be
//!   ordered".
//! * **The account as this tick left it** — the Shadow account's view less
//!   the reservations of this tick's exits and entries (`runner.rs` `spent`):
//!   what the next tick's planner starts from.
//! * **Facts** — the planner's facts of the instrument at the instant
//!   (`Runner::facts_with`, the constructor of the entries' and the
//!   starters'), on the tick's view of the instrument, else common truth's
//!   view at the tick's instant (as the boot's views): the real planner never
//!   judges a draft without a delivered view, the preview reads the same truth
//!   at the same instant. The book is read through the preview's own reader
//!   (`Runner::set_gate_preview`): `LakeQuotes` keeps every instrument it was
//!   asked about for the day and rebuilds them all when a generation moves, so
//!   a shared reader would make the decisions' reads carry every waiting
//!   candidate (2a's review).
//! * **What the scan would not step** — before the draft: a package the scan
//!   does not step (not `ACTIVE`, not ready) or whose required capability is
//!   not available on the instrument's view (`scan.rs` step 6, the readiness
//!   judgement a decision on that view takes) never triggers, so it is not
//!   previewed as if it could (`PACKAGE_NOT_STEPPING`, `SCAN_DATA_NOT_READY`);
//!   nor is a package whose loaded version is not the candidate's, nor a
//!   waiting decision that read no market fact (a trigger reads its bar).
//! * **At most so many a run** — a run judges at most [`PREVIEW_MAX_PER_RUN`]
//!   (account, candidate)s, the never judged first, then the longest unjudged,
//!   in that order and inside [`PREVIEW_BUDGET`] of wall time: after the first
//!   [`PREVIEW_MIN_PER_RUN`] no further pair is begun once the budget has
//!   passed (OVERHAUL-1103 item 3). The others carry their last verdict, at its
//!   own instant, and one never judged yet is `QUEUED` and leads the next run.
//!   The run's time is the tick's (`tick.preview`): the cap and the budget
//!   bound what it adds before the next tick, protective exits included,
//!   whatever the waiting set — a run over the whole set at 08:15 (thousands
//!   waiting, each view read from common truth) is what kept it off since
//!   10-12.
//!
//! # Never a decision
//!
//! The preview runs after the tick's commit, on ticks that decide and whose
//! commit was not refused, at most once per interval of the tick's instant
//! (`Runner::set_gate_preview`; off by default — the local runner turns it on
//! at the interval the deployment states: `shadow_config`
//! `runner.gate_preview_every_s`, absent = 15 s, `0` = off).
//! It runs on the tick's thread between the commit and the seal, so its time
//! delays the next tick, protective exits included: the switch turns it off
//! without a rebuild until its cost on live data is measured. It takes no
//! sequence value (its cursor is a copy) and moves no candidate: a tick decides
//! the same with it or without it — the same decision digest
//! (`tests/runner_setups.rs`, `the_gate_preview_never_changes_a_decision`).
//! What it writes is display: each verdict whose codes moved goes on its A/B
//! candidate's day row (`candidate_day.gate_*`, FIX-1025 E9) with the next
//! commit the runner makes for another reason (`day_book.rs`).
//! The only state it touches is its own: its reader of the book and the
//! verdicts it carries.
//!
//! # Output
//!
//! `TickReport::gate_preview`: `None` when the tick did not preview; else the
//! whole set at that instant, one [`GatePreview`] per (account, candidate). A
//! verdict ([`PreviewOutcome`]) quotes the planner and never judges again: the
//! refusing gate's number (`plan.rs` `Gate::code`), the §15 reason, the worst
//! quality read and the condition verbatim; or the sized request's numbers; or
//! why the candidate could not be previewed. The candidate's day row keeps it
//! (`candidate_day.gate_*`) and `ui.runtime_gates.v1` serves it.

use serde_json::{Value, json};
use stock_domain::candidate::CandidateId;
use stock_domain::market::MarketId;
use stock_domain::numeric::{Fixed, Price};
use stock_domain::quality::Quality;
use stock_runtime::no_trade::NoTradeReason;

use super::plan::{Refusal, Sized};
use super::valuation::decimal;

/// The interval the local runner previews at, on the tick's instant (lead
/// 97, 2026-10-11: every 15 s, not every tick).
pub const PREVIEW_EVERY_NS: i64 = 15 * 1_000_000_000;
/// The most (account, candidate)s one run judges (module doc, "At most so
/// many a run"); the slot's measurement of `tick.preview` sets it.
pub const PREVIEW_MAX_PER_RUN: usize = 128;
/// The wall time after which a run begins no further pair (module doc, "At most so many a run";
/// OVERHAUL-1103 item 3): a fifth of the 250 ms tick rule that turned the preview off on 10-12
/// (`deploy.toml` `runner.gate_preview_every_s = 0`, release worst case 259 ms).
pub const PREVIEW_BUDGET: std::time::Duration = std::time::Duration::from_millis(50);
/// The pairs a run judges whatever its budget (module doc): a slow first view never leaves a run
/// with no verdict at all.
pub const PREVIEW_MIN_PER_RUN: usize = 8;

/// One waiting candidate's preview for one account (module doc).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GatePreview {
    /// The candidate.
    pub candidate_id: CandidateId,
    /// The Shadow account it was judged for.
    pub account_id: String,
    /// The candidate's instrument.
    pub instrument: String,
    /// The account's market.
    pub market: MarketId,
    /// The preview's instant: the tick's decision instant, ns since the Unix
    /// epoch.
    pub at_ns: i64,
    /// The instant of the waiting decision the draft was taken from; `None`
    /// when the candidate has none to preview from.
    pub source_decided_at_ns: Option<i64>,
    /// The verdict.
    pub outcome: PreviewOutcome,
}

/// What gates 0–5 made of the draft (module doc, "Output").
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PreviewOutcome {
    /// A gate refused: the `POLICY_COUNTERFACTUAL` row the planner would write.
    Refused {
        /// The gate table's number (`2` `3` `4` `4T` `5`).
        gate: &'static str,
        /// The §15 reason.
        reason: NoTradeReason,
        /// The worst quality the refused judgement read.
        quality: Quality,
        /// `CODE: why` as the planner states it (some conditions carry no
        /// code: a session sentence, the plain broker-truth wording).
        condition: String,
    },
    /// The gates sized it: the request before arbitration.
    Passes(Box<PreviewSized>),
    /// The preview could not judge it.
    NotPreviewed {
        /// Why, as a code ([`NOT_PREVIEWED_CODES`]).
        code: &'static str,
        /// The words, verbatim where they come from the planner or the scan.
        why: String,
    },
}

/// The codes of [`PreviewOutcome::NotPreviewed`].
pub const NOT_PREVIEWED_CODES: [&str; 11] = [
    // No waiting decision of this process to draft from (a restart, until the
    // candidate's next decision waits).
    "NO_WAITING_DECISION",
    // Not judged yet: more (account, candidate)s wait than a run judges.
    "QUEUED",
    // The candidate's package is not in the active set, or another version
    // of it is loaded.
    "PACKAGE_NOT_ACTIVE",
    // The scan does not step the package (not `ACTIVE`, not ready): it never
    // triggers.
    "PACKAGE_NOT_STEPPING",
    // A required capability of the package is not available on the
    // instrument's view: the scan holds it `DATA_NOT_READY`.
    "SCAN_DATA_NOT_READY",
    // The last waiting decision read no market fact.
    "NO_MARKET_FACT",
    // Neither the tick nor common truth holds a view of the instrument.
    "NO_VIEW",
    // The planner's facts of the instrument could not be read.
    "FACTS_UNREADABLE",
    // The account's view after this tick's reservations could not be formed.
    "ACCOUNT_UNREADABLE",
    // The draft the trigger would make was refused (`PlanFailure`).
    "DRAFT_REFUSED",
    // Gate 0 refused it as it would refuse a batch (`PlanError`).
    "PLAN_REFUSED",
];

/// The numbers of a sized request (`plan.rs` `Sized`), as the planner states
/// them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreviewSized {
    /// Shares.
    pub qty: i64,
    /// The order's limit.
    pub limit: Price,
    /// The instrument's concentration bucket.
    pub sector: String,
    /// The 1R budget, account money raw at `requested`'s scale.
    pub budget_1r: i64,
    /// The §5-3 final multiplier, ppm.
    pub final_mult_ppm: i64,
    /// The §5-3 axes besides reward/risk, ppm, as the capital link states
    /// them.
    pub axes: Vec<(&'static str, i128)>,
    /// The fee reserve.
    pub fee_budget: Fixed,
    /// The capital requested (limit × qty + fees).
    pub requested: Fixed,
    /// The position's exposure at the limit.
    pub exposure: Fixed,
    /// The loss at the stop.
    pub loss: Fixed,
    /// The ADV cap in shares; `None` = no ADV, not clipped.
    pub adv_cap_qty: Option<i64>,
    /// The A16 gate passed with no designation recorded.
    pub designation_unobserved: bool,
    /// A setup ladder's planned tranches, the entry's included; `None` for
    /// every other request.
    pub ladder_tranches: Option<u8>,
}

impl PreviewOutcome {
    /// The planner's refusal, quoted.
    pub(crate) fn refused(refusal: &Refusal) -> PreviewOutcome {
        PreviewOutcome::Refused {
            gate: refusal.gate.code(),
            reason: refusal.reason,
            quality: refusal.quality,
            condition: refusal.condition.clone(),
        }
    }

    /// The planner's sized request, quoted.
    pub(crate) fn passes(sized: &Sized) -> PreviewOutcome {
        PreviewOutcome::Passes(Box::new(PreviewSized {
            qty: sized.qty,
            limit: sized.limit,
            sector: sized.sector.as_str().to_string(),
            budget_1r: sized.budget_1r,
            final_mult_ppm: sized.final_mult_ppm,
            axes: sized.axes.clone(),
            fee_budget: sized.fee_budget,
            requested: sized.requested,
            exposure: sized.exposure,
            loss: sized.loss,
            adv_cap_qty: sized.adv_cap_qty,
            designation_unobserved: sized.designation_unobserved,
            ladder_tranches: sized.ladder.as_ref().map(|ladder| ladder.tranches),
        }))
    }
}

/// The leading code of a planner condition (`CODE: why`), when it has one.
fn condition_code(condition: &str) -> Option<&str> {
    let (code, _) = condition.split_once(':')?;
    let code = code.trim();
    (!code.is_empty()
        && code
            .chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_'))
    .then_some(code)
}

fn fixed_text(value: Fixed) -> String {
    decimal(i128::from(value.raw()), value.scale())
}

impl GatePreview {
    /// The verdict without its numbers and words, `;`-joined: `PASS`,
    /// `GATE_<n>;<REASON>[;<CONDITION CODE>]`, or `NOT_PREVIEWED;<CODE>` —
    /// what the observation log judges a change of the set on (a condition's
    /// words carry the decision instant).
    pub fn code(&self) -> String {
        match &self.outcome {
            PreviewOutcome::Passes(_) => "PASS".to_string(),
            PreviewOutcome::Refused {
                gate,
                reason,
                condition,
                ..
            } => match condition_code(condition) {
                Some(code) => format!("GATE_{gate};{};{code}", reason.code()),
                None => format!("GATE_{gate};{}", reason.code()),
            },
            PreviewOutcome::NotPreviewed { code, .. } => format!("NOT_PREVIEWED;{code}"),
        }
    }

    /// The verdict's words and numbers: money and prices as decimal strings at
    /// their own scale, multipliers in ppm.
    pub fn detail(&self) -> Value {
        let outcome = match &self.outcome {
            PreviewOutcome::Refused {
                gate,
                reason,
                quality,
                condition,
            } => json!({
                "outcome": "REFUSED",
                "gate": gate,
                "reason": reason.code(),
                "quality": quality.code(),
                "condition": condition,
            }),
            PreviewOutcome::Passes(sized) => {
                let money_scale = sized.requested.scale();
                // The quote and VI are no entry's gate (FIX-1021 §2-4): A16 alone may pass
                // unobserved (a replay).
                let unobserved: Vec<&str> = [(sized.designation_unobserved, "DESIGNATION")]
                    .into_iter()
                    .filter_map(|(flag, name)| flag.then_some(name))
                    .collect();
                json!({
                    "outcome": "PASS",
                    "qty": sized.qty,
                    "limit": fixed_text(sized.limit),
                    "sector": sized.sector,
                    "budget_1r": decimal(i128::from(sized.budget_1r), money_scale),
                    "final_mult_ppm": sized.final_mult_ppm,
                    "axes_ppm": sized
                        .axes
                        .iter()
                        .map(|(label, ppm)| json!({"axis": label, "ppm": ppm.to_string()}))
                        .collect::<Vec<_>>(),
                    "fee_budget": fixed_text(sized.fee_budget),
                    "requested": fixed_text(sized.requested),
                    "exposure": fixed_text(sized.exposure),
                    "loss": fixed_text(sized.loss),
                    "adv_cap_qty": sized.adv_cap_qty,
                    "unobserved": unobserved,
                    "ladder_tranches": sized.ladder_tranches,
                })
            }
            PreviewOutcome::NotPreviewed { code, why } => json!({
                "outcome": "NOT_PREVIEWED",
                "code": code,
                "why": why,
            }),
        };
        let mut detail = outcome;
        if let Some(map) = detail.as_object_mut() {
            map.insert(
                "source_decided_at_ns".to_string(),
                json!(self.source_decided_at_ns),
            );
        }
        detail
    }
}

#[cfg(test)]
mod tests {
    use stock_domain::scenario::Horizon;

    use super::*;

    fn preview(outcome: PreviewOutcome) -> GatePreview {
        GatePreview {
            candidate_id: CandidateId::new(
                "KRX:005930",
                "S03S_SWING_PULLBACK_BUY",
                "1.0.0",
                "D1_SETUP_C4_SUPPORT_ZONE_T4",
                Horizon::Days,
                1,
            )
            .expect("candidate"),
            account_id: "KR-RUNNER-1".to_string(),
            instrument: "KRX:005930".to_string(),
            market: MarketId::Kr,
            at_ns: 1_000,
            source_decided_at_ns: Some(900),
            outcome,
        }
    }

    #[test]
    fn a_refusal_is_coded_by_gate_reason_and_the_conditions_own_code() {
        let refused = preview(PreviewOutcome::Refused {
            gate: "3",
            reason: NoTradeReason::SafetyDeny,
            quality: Quality::Missing,
            condition: "TRUTH_MISSING: broker truth of KRX:005930 is not MATCHED and valid at 1000 (no answer on record)".to_string(),
        });
        assert_eq!(refused.code(), "GATE_3;SAFETY_DENY;TRUTH_MISSING");
        let detail = refused.detail();
        assert_eq!(detail["gate"], "3");
        assert_eq!(detail["source_decided_at_ns"], 900);
        assert!(
            detail["condition"]
                .as_str()
                .unwrap()
                .contains("valid at 1000"),
            "verbatim"
        );
        // A sentence without a code: the gate and the reason only.
        let plain = preview(PreviewOutcome::Refused {
            gate: "2",
            reason: NoTradeReason::SafetyDeny,
            quality: Quality::Healthy,
            condition: "kill switch ENGAGED: new risk is refused (STRATEGY.md §8)".to_string(),
        });
        assert_eq!(plain.code(), "GATE_2;SAFETY_DENY");
    }

    #[test]
    fn a_sized_request_states_the_planners_numbers_at_their_scales() {
        let passes = preview(PreviewOutcome::Passes(Box::new(PreviewSized {
            qty: 33,
            limit: Fixed::new(9_900, 0).unwrap(),
            sector: "UNCLASSIFIED".to_string(),
            budget_1r: 100_000,
            final_mult_ppm: 850_000,
            axes: vec![("regime_mult", 1_000_000), ("vol_mult", 850_000)],
            fee_budget: Fixed::new(500, 0).unwrap(),
            requested: Fixed::new(327_200, 0).unwrap(),
            exposure: Fixed::new(326_700, 0).unwrap(),
            loss: Fixed::new(19_800, 0).unwrap(),
            adv_cap_qty: Some(1_000),
            designation_unobserved: true,
            ladder_tranches: Some(3),
        })));
        assert_eq!(passes.code(), "PASS");
        let detail = passes.detail();
        assert_eq!(detail["limit"], "9900");
        assert_eq!(detail["budget_1r"], "100000");
        assert_eq!(detail["axes_ppm"][1]["ppm"], "850000");
        assert_eq!(detail["unobserved"], json!(["DESIGNATION"]));
        assert_eq!(detail["ladder_tranches"], 3);
        let not = preview(PreviewOutcome::NotPreviewed {
            code: "NO_WAITING_DECISION",
            why: "no decision of this process waited yet".to_string(),
        });
        assert_eq!(not.code(), "NOT_PREVIEWED;NO_WAITING_DECISION");
        assert!(NOT_PREVIEWED_CODES.contains(&"NO_WAITING_DECISION"));
    }
}
