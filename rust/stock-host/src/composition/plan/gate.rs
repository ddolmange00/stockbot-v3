//! An entry's request through the gate table (S6 E4a, E4b; preservation map I;
//! `strategies/judge/gate.toml` on `request`, class `E`): a trigger draft's or a starter's gates
//! are the table's rows in the tag's order — the draft's standing (`g0*`; a starter's `g0s1`, its
//! band `g0s2`), the account (`g8be`, `g8de`, `g9s`), the package and the facts (`g10*`), the
//! session (`g5e*`: the regular session or its pre-open order window), broker truth (`g11*`), the
//! instrument (`g12*`), A11 and A16 (`g13e*`), the score (`g19c*`, a trigger's) and the sizing
//! (`g19e*`) — decided by the one interpreter over the matrix of [`EntryCtx`] and the feature
//! layer's columns (`truth_state`, `disclosure_gate`, `designation_state`, a starter's
//! `in_starter_band`). FIX-1021 §2-4: no entry row reads the quote, the market event or VI — a
//! resting limit needs none of them. Each side judges its own batch: a
//! trigger's `claimed` is the triggers', a starter's the starters' (`g12t`); a starter refused is
//! skipped `STARTER_REFUSED` with the record's reason and condition, as `plan_starters` wrote it.
//!
//! # Checks with payload
//!
//! Each host predicate is the planner's own check (`super::usability`, `super::standing`,
//! `super::session_refusal` …): its arm is whether the check refuses, and the decided row's record
//! is that check's refusal — the tag's text, gate and quality.
//!
//! # The feature layer's columns word their own records (phase B 4, lead 6e 10-14)
//!
//! A row of a feature-layer state column words its record from the matrix that decided it, never
//! from a second reading of the same input: the column's code, its number (the market event's
//! age) and the supply's explanation of a state that is not clear (`SubjectExplanation`: the
//! broker truth row, the disclosure filing, the designation's blocks). A row the column left
//! undecided (an input unread: broker truth, A11's input) is worded from its atoms' causes; the
//! tag refused those. The §15 reason and quality are each code's, as the tag wrote them.
//!
//! # Defects
//!
//! A row the planner cannot apply — a record the matrix does not explain, an effect it does not
//! know, a sizing refusal the table names otherwise, a matrix that cannot be built — is that
//! draft's defect alone (§7 F-7, lead 6e 10-14): it is refused `SAFETY_DENY`, `CONFLICTED`, under
//! `PLAN_GATE_DEFECT{row=…}` — never a fallback text — and named to the operator
//! (`PlanBatch::defects`); the rest of the batch plans on. It reaches entry planning only: a held
//! lot's protective path never reads it.
//!
//! # Sizing, two passes
//!
//! A request the rows pass is sized by its side (`super::trigger_size`, `super::size_starter`); a
//! sizing refusal is decided again with its family's atom (`entry_size_*`, `g19e*`), so the table
//! names it — a starter's score refusal is its sizing's (`CAPITAL_DENY`).
//!
//! # Holds
//!
//! A Shadow batch's triggers refused for their broker truth (`g11h`) while [`TRUTH_HOLD_NS`] has
//! not passed since the first hold leave no row: the runner keeps them (`HeldTruth`,
//! `PlanBatch::held`) and judges them again next tick; a held one whose
//! draft no longer stands is released `TRUTH_HOLD_ENDED` (`g0h`, `PlanBatch::released`). A batch
//! without holds (a paper account, the gate preview) records them as the tag did.

use std::collections::BTreeMap;

use stock_domain::candidate::CandidateId;
use stock_domain::exec_mode::ExecutionMode;
use stock_domain::market::MarketId;
use stock_domain::numeric::Fixed;
use stock_domain::quality::Quality;
use stock_execution::ENTRY_BLOCK_TIER_NS;
use stock_features::{DecisionPrice, Sources, Subject, SubjectAnchors, params};
use stock_judge::columns::{input_missing, input_unsupported};
use stock_judge::machines::{Gate as GateMachine, GateState};
use stock_judge::{Decision, Decisions, Machine, Outcome as Chain, Row, Verb, decide_batch};
use stock_runtime::no_trade::NoTradeReason;
use stock_strategy::swing_ladder::{ApproachSide, decide_starter_band};

use super::super::manage::judge::{
    self, Family, FeatureSubject, Judged, Judgment, Number, StateArm, Truth, number, truth,
};
use super::{
    Gate, GateInput, Outcome, PlanError, PlanInput, PlaybookCard, Prepared, Refusal,
    STARTER_INELIGIBLE, STARTER_STALE, ScoreRefusal, Sizing, SkippedDraft, Standing, StarterDraft,
    TRUTH_HOLD_NS, UnusableKind, Usable, account_refusal, below_threshold, cooldown_refusal,
    held_refusal, junk_refusal, rebuy_refusal, scope_refusal, session_refusal, stop_refusal,
    taken_refusal, working_refusal,
};

/// The gate table's event of a request.
const REQUEST: &str = "request";

/// A draft's defect: the gate table decided what the planner cannot apply (module doc,
/// "Defects").
pub const PLAN_GATE_DEFECT: &str = "PLAN_GATE_DEFECT";

/// What an entry's request is beside its draft.
#[derive(Clone, Copy)]
pub(super) enum Kind<'a> {
    /// A trigger draft (`super::plan`).
    Trigger,
    /// A starter at its print (`super::plan_starters`), its band's width in bp
    /// (`super::starter_band_bp`).
    Starter {
        /// The starter.
        starter: &'a StarterDraft,
        /// The band below `E`, bp.
        band_bp: u32,
    },
}

/// One entry's request through the gate (module doc).
pub(super) struct Request<'a> {
    /// The draft, past gate 0.
    pub(super) entry: &'a Prepared<'a>,
    /// What the gates read of the account and the market.
    pub(super) input: &'a PlanInput<'a>,
    /// The requests of its own side sized earlier in this batch, by instrument (`g12t`).
    pub(super) claimed: &'a BTreeMap<String, CandidateId>,
    /// A trigger or a starter.
    pub(super) kind: Kind<'a>,
    /// The record's standing (`super::standing`, `super::starter_standing`): `None` = it stands
    /// (or it is not read: the gate preview).
    pub(super) standing: Option<Standing>,
}

/// What the gate made of a request.
pub(super) enum Decided<S> {
    /// The rows' own outcome: a skip, a registration, a hold, a refusal, a defect.
    Stopped(Outcome),
    /// The rows passed it and its side sized it.
    Sized(S),
}

/// One entry's request as the gate table's host arms read it.
pub(in crate::composition) struct EntryCtx<'a> {
    /// What the feature layer reads of it: the draft's instrument (a starter's print, `E` and
    /// band besides).
    subject: Subject,
    /// The request is a starter's.
    starter: bool,
    /// What its gates read.
    read: Option<Read<'a>>,
}

/// What a trigger's gates read.
struct Read<'a> {
    entry: &'a Prepared<'a>,
    input: &'a PlanInput<'a>,
    /// The record's standing (`super::standing`): `None` = it stands.
    standing: Option<&'a Standing>,
    /// The instruments sized earlier in this batch, by the candidate that took each.
    claimed: &'a BTreeMap<String, CandidateId>,
    /// A hold may start or go on (module doc, "Holds").
    hold_window: bool,
    /// The playbook card's refusal (`super::below_threshold`): a trigger's.
    score: Option<&'a (ScoreRefusal, Refusal)>,
    /// The sizing's refusal, on the second pass.
    size: Option<&'a Refusal>,
    /// A trigger or a starter.
    kind: Kind<'a>,
}

impl Read<'_> {
    /// The draft's instrument's facts, when the planner has them.
    fn facts(&self) -> Result<&super::InstrumentFacts, String> {
        self.input
            .market
            .instruments
            .get(self.entry.instrument.as_str())
            .ok_or_else(|| input_missing("instrument_facts"))
    }

    /// Why the draft's package or facts cannot be sized, if they cannot.
    fn unusable(&self) -> Option<UnusableKind> {
        self.entry
            .usable
            .as_ref()
            .err()
            .map(|unusable| unusable.kind)
    }

    /// The record's skip code, when it no longer stands.
    fn skipped(&self) -> Option<&'static str> {
        match self.standing {
            Some(Standing::Skip(skipped)) => Some(skipped.code),
            Some(Standing::Registered) | None => None,
        }
    }

    /// The sizing's refusal's §15 reason.
    fn sized_out(&self) -> Option<NoTradeReason> {
        self.size.map(|refusal| refusal.reason)
    }
}

/// What `c`'s gates read, or why nothing was read.
fn read<'c>(c: &'c EntryCtx<'_>) -> Result<&'c Read<'c>, String> {
    c.read.as_ref().ok_or_else(|| input_missing("draft"))
}

impl Family for EntryCtx<'_> {
    fn features(_machine: &str, _event: &str) -> &'static [&'static str] {
        &[]
    }

    #[allow(clippy::too_many_lines)]
    fn supplied(name: &str) -> Option<Truth<Self>> {
        match name {
            // ── the request's class: a trigger (a starter's are E4b's) ──
            "class_entry" => truth(|_, _| Ok(true)),
            "class_starter" => truth(|c, _| Ok(c.starter)),
            "starter_stale" => truth(|c, _| read(c).map(|r| r.skipped() == Some(STARTER_STALE))),
            // ── the draft's standing (`super::standing`) ──
            "draft_stale" => truth(|c, _| read(c).map(|r| r.skipped() == Some(super::STALE_DRAFT))),
            "draft_already_ordered" => {
                truth(|c, _| read(c).map(|r| r.skipped() == Some(super::ALREADY_ORDERED)))
            }
            "draft_expired" => {
                truth(|c, _| read(c).map(|r| r.skipped() == Some(super::EXPIRED_DRAFT)))
            }
            "intent_registered" => {
                truth(|c, _| read(c).map(|r| matches!(r.standing, Some(Standing::Registered))))
            }
            // ── the account (`PlanAccount::block`, `scope_block`) ──
            "new_risk_blocked" => truth(|c, _| read(c).map(|r| r.input.account.new_risk_blocked())),
            "draining" => truth(|c, _| read(c).map(|r| r.input.account.draining)),
            "kill_scope_engaged" => {
                truth(|c, _| read(c).map(|r| scope_refusal(r.entry, r.input.account).is_some()))
            }
            // ── the package and the facts (`super::usability`) ──
            "capital_policy_unsupported" => {
                truth(|c, _| read(c).map(|r| r.unusable() == Some(UnusableKind::CapitalPolicy)))
            }
            "risk_budget_unsupported" => {
                truth(|c, _| read(c).map(|r| r.unusable() == Some(UnusableKind::RiskBudget)))
            }
            "accumulation_plan_unsupported" => {
                truth(|c, _| read(c).map(|r| r.unusable() == Some(UnusableKind::AccumulationPlan)))
            }
            "facts_missing" => {
                truth(|c, _| read(c).map(|r| r.unusable() == Some(UnusableKind::FactsMissing)))
            }
            "facts_market_mismatch" => {
                truth(|c, _| read(c).map(|r| r.unusable() == Some(UnusableKind::MarketMismatch)))
            }
            "facts_scale_mismatch" => {
                truth(|c, _| read(c).map(|r| r.unusable() == Some(UnusableKind::ScaleMismatch)))
            }
            "facts_adv_negative" => {
                truth(|c, _| read(c).map(|r| r.unusable() == Some(UnusableKind::AdvNegative)))
            }
            // ── the session (`super::session_refusal`) ──
            "session_known" => truth(|c, _| read(c)?.facts().map(|f| f.session.is_some())),
            "session_regular" => truth(|c, _| {
                read(c)?
                    .facts()
                    .map(|f| f.session == Some(super::SessionState::Regular))
            }),
            // FIX-1021 A3: the market takes a DAY limit for its coming regular session now
            // (`InstrumentFacts::pre_open_orders`).
            "pre_open_orders" => truth(|c, _| read(c)?.facts().map(|f| f.pre_open_orders)),
            // An entry's window: regular now and a minute on (`SESSION_CLOSING`).
            "add_window_open" => truth(|c, _| {
                read(c)?.facts().map(|f| {
                    f.session == Some(super::SessionState::Regular)
                        && f.session_after_lead == Some(super::SessionState::Regular)
                })
            }),
            // ── a hold (module doc, "Holds") ──
            "entry_hold_window_open" => truth(|c, _| read(c).map(|r| r.hold_window)),
            // ── the instrument ──
            "instrument_held" => {
                truth(|c, _| read(c).map(|r| held_refusal(r.entry, r.input.account).is_some()))
            }
            "instrument_working" => {
                truth(|c, _| read(c).map(|r| working_refusal(r.entry, r.input.account).is_some()))
            }
            "instrument_claimed_earlier" => {
                truth(|c, _| read(c).map(|r| taken_refusal(r.entry, r.claimed).is_some()))
            }
            "risk_sizing" => truth(|c, _| {
                read(c).map(|r| {
                    matches!(&r.entry.usable, Ok(usable) if matches!(usable.sizing, Sizing::Risk { .. }))
                })
            }),
            "scenario_has_stop" => {
                truth(|c, _| read(c).map(|r| r.entry.draft.scenario.coordinates().stop().is_some()))
            }
            "replay_mode" => truth(|c, _| read(c).map(|r| r.input.mode == ExecutionMode::Replay)),
            // ── the score (`super::below_threshold`) and the sizing ──
            "entry_score_coverage_low" => truth(|c, _| {
                read(c).map(|r| matches!(r.score, Some((ScoreRefusal::CoverageLow, _))))
            }),
            "entry_score_below_threshold" => truth(|c, _| {
                read(c).map(|r| matches!(r.score, Some((ScoreRefusal::BelowThreshold, _))))
            }),
            // FLOW-1018 §1-7 '구현 10-18 — 프로필': a weak story's ladder (g19c3), a rebuy watch's
            // entry not under the exit (g12r).
            "entry_ladder_story_weak" => truth(|c, _| {
                read(c).map(|r| matches!(r.score, Some((ScoreRefusal::LadderStoryWeak, _))))
            }),
            // FIX-1025 C2: a card grade the entry grades do not admit (g19c4), a graded package's
            // draft with no score table (g19c5).
            "entry_grade_not_admitted" => truth(|c, _| {
                read(c).map(|r| matches!(r.score, Some((ScoreRefusal::GradeNotAdmitted, _))))
            }),
            "entry_grade_ungraded" => {
                truth(|c, _| read(c).map(|r| matches!(r.score, Some((ScoreRefusal::Ungraded, _)))))
            }
            // 2026-10-28: the stock's own grade outside the package's admitted grades (g19c6).
            "entry_stock_grade_not_admitted" => truth(|c, _| {
                read(c).map(|r| matches!(r.score, Some((ScoreRefusal::StockGradeNotAdmitted, _))))
            }),
            // DESK-1101 I-4: the AI selection made the card WATCH or REJECT for the session (g19c7).
            "entry_ai_not_final" => truth(|c, _| {
                read(c).map(|r| matches!(r.score, Some((ScoreRefusal::AiNotFinal, _))))
            }),
            // OVERHAUL-1103 O-17: an announced earnings event in the window (g19c8), the AI's
            // final card without an admitting view under the exception (g19c9).
            "entry_earnings_ahead" => truth(|c, _| {
                read(c).map(|r| matches!(r.score, Some((ScoreRefusal::EarningsAhead, _))))
            }),
            "entry_ai_earnings_defer" => truth(|c, _| {
                read(c).map(|r| matches!(r.score, Some((ScoreRefusal::AiEarningsDefer, _))))
            }),
            // OVERHAUL-1103 O-18: the D3 filter hits a new D3 entry's stock (g19c10).
            "entry_d3_filter_hit" => truth(|c, _| {
                read(c).map(|r| matches!(r.score, Some((ScoreRefusal::D3FilterHit, _))))
            }),
            "entry_rebuy_above_exit" => {
                truth(|c, _| read(c).map(|r| rebuy_refusal(r.entry, r.input).is_some()))
            }
            // 2026-10-28 (lead decision): a loss-cutting exit's re-entry cooldown (g12k).
            "entry_reentry_cooldown" => {
                truth(|c, _| read(c).map(|r| cooldown_refusal(r.entry, r.input).is_some()))
            }
            // FLOW-1018 §1-1 (T1.1, lead 10-18): the junk filter holds for the instrument now
            // (g12j) — a filter not judged is false here.
            "entry_junk_now" => {
                truth(|c, _| read(c).map(|r| junk_refusal(r.entry, r.input).is_some()))
            }
            "entry_size_safety_deny" => {
                truth(|c, _| read(c).map(|r| r.sized_out() == Some(NoTradeReason::SafetyDeny)))
            }
            "entry_size_capital_deny" => {
                truth(|c, _| read(c).map(|r| r.sized_out() == Some(NoTradeReason::CapitalDeny)))
            }
            "entry_size_liquidity_deny" => {
                truth(|c, _| read(c).map(|r| r.sized_out() == Some(NoTradeReason::LiquidityDeny)))
            }
            "entry_size_data_not_ready" => {
                truth(|c, _| read(c).map(|r| r.sized_out() == Some(NoTradeReason::DataNotReady)))
            }
            // ── another class's questions: a held lot's ──
            "class_protective"
            | "class_discretionary"
            | "class_reduce"
            | "class_raise"
            | "class_add"
            | "class_pyramid"
            | "request_binds_exit"
            | "request_extended"
            | "request_stop_breach"
            | "contradicted"
            | "unknown_recovery"
            | "x_exit_decided"
            | "lot_open_or_reducing"
            | "unknown_buy"
            | "lot_kill_engaged"
            | "sell_working"
            | "human_buy_working"
            | "human_sell_resting"
            | "take_profit_resting"
            | "request_is_take_profit"
            | "venue_refuses_buy_beside_sell"
            | "protection_overdue"
            | "account_frames_held"
            | "reissue_backoff_holds"
            | "sell_ceiling_zero"
            | "ledger_lt_qty"
            | "ledger_le_zero"
            | "reduce_qty_gt_ledger"
            | "pm_no_positive_r"
            | "decision_data_actionable"
            | "manage_window"
            | "matching_window"
            | "ext_order_window"
            | "unquoted_adds"
            | "warn_freeze"
            | "paper_not_tradable"
            | "ca_unresolved"
            | "add_junk_now"
            | "add_stock_grade_not_admitted"
            | "add_live"
            | "add_limit_off_scale"
            | "pyramid_size_liquidity"
            | "pyramid_size_notional_cap"
            | "pyramid_sizing_refused"
            | "pyramid_cash_short"
            | "absorb_add_request"
            | "plan_rungs_open" => truth(|_, _| Ok(false)),
            _ => None,
        }
    }

    fn state(_name: &str) -> Option<StateArm<Self>> {
        None
    }

    fn param(name: &str) -> Option<Number<Self>> {
        match name {
            // A held lot's add stops at a market event 15 minutes old (STRATEGY.md §8, map A1.7,
            // `g14`); no entry row reads it (FIX-1021 §2-4).
            "market_stale_ns" => number(|_, _| {
                Fixed::new(ENTRY_BLOCK_TIER_NS, 0).map_err(|_| input_unsupported("market_event"))
            }),
            _ => None,
        }
    }
}

impl FeatureSubject for EntryCtx<'_> {
    fn subject(&self) -> Subject {
        self.subject.clone()
    }
}

/// The feature layer's subject of an entry on `instrument`: the instrument alone — the state
/// columns read its sources, no anchor, no setup, no score.
fn subject(market: MarketId, instrument: &str) -> Subject {
    Subject {
        market,
        instrument: instrument.to_owned(),
        session: None,
        anchors: SubjectAnchors::default(),
        params: BTreeMap::new(),
        setup: None,
        score: None,
    }
}

/// The feature layer's subject of `entry`'s request: its instrument, and a starter's print (the
/// decision event's price, its quality and instant as the view stated them), its scenario's `E`
/// and its band from below (`in_starter_band`, the starter's definition, M17).
fn request_subject(market: MarketId, entry: &Prepared<'_>, kind: Kind<'_>) -> Subject {
    let mut subject = subject(market, entry.instrument.as_str());
    if let Kind::Starter { starter, band_bp } = kind {
        subject.anchors.decision_price = Some(DecisionPrice {
            price: starter.price,
            quality: starter.price_quality,
            observed_ns: starter.price_at_ns,
        });
        subject.anchors.entry_e = Some(entry.draft.scenario.coordinates().entry());
        subject.params = BTreeMap::from([
            (params::STARTER_BAND_BP, i64::from(band_bp)),
            // From below (`ApproachSide::Below`), as every starter the planner takes.
            (params::STARTER_APPROACH, 0),
        ]);
    }
    subject
}

/// `truth_state`, read for a `TRUTH_NOT_FRESH` record's words.
const TRUTH_STATE: &str = "truth_state";

/// The replay's designation exemption (`g13ed`): no designation observed at all.
const DESIGNATION_UNOBSERVED: &str = "designation_unobserved";

/// A matrix's decisions of one request, what its effector made of them and the exemption taken.
type Passed = (Decisions<GateMachine>, Pass, Unobserved);

/// The replay's exemption a passing row took (lead 6e 10-15, the leftovers' planner side): the
/// table's own atom `designation_unobserved` over the feature layer's `designation_state`
/// (`NO_SOURCE` or `NO_OBSERVATION`) — outside a replay g13ed refuses it —, which the sized
/// request's link records (`capital_link`; the table's head: "the effector writes them"). A
/// table that reads no such atom grants no such exemption: false.
#[derive(Clone, Copy)]
struct Unobserved {
    designation: bool,
}

impl Unobserved {
    fn of(judged: &Judged) -> Unobserved {
        Unobserved {
            designation: judged.atoms.truth(DESIGNATION_UNOBSERVED, 0) == Some(true),
        }
    }

    fn stamp(self, sized: &mut super::Sized) {
        sized.designation_unobserved = self.designation;
    }
}

/// A feature-layer state column the gate's entry rows read (module doc, "The feature layer's
/// columns word their own records").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Column {
    /// `truth_state` (`g11h`, `g11e*`).
    Truth,
    /// `disclosure_gate` (`g13ea`, `g13eb`).
    Disclosure,
    /// `designation_state` (`g13ec`, `g13ed`).
    Designation,
    /// A starter's `in_starter_band` (`g0s2`).
    Band,
}

impl Column {
    /// The column of an entry's record `code`.
    fn of_code(code: &str) -> Option<Column> {
        Some(match code {
            "TRUTH_LAPSED" | "TRUTH_MISSING" | "TRUTH_DIVERGED" | "TRUTH_RECOVERING"
            | "TRUTH_UNREADABLE" | "TRUTH_NOT_FRESH" => Column::Truth,
            "DISCLOSURE_BLOCK" | "DISCLOSURE_UNKNOWN" => Column::Disclosure,
            "DESIGNATION_BLOCK" | "DESIGNATION_UNKNOWN" => Column::Designation,
            _ => return None,
        })
    }

    /// The column an entry's `row` reads: its hold's (`HeldTruth`), else its record's code's. A
    /// held lot's rows (a `hold` action, no record) are none.
    fn of_row(row: &Row<GateMachine>) -> Option<Column> {
        if row.code.as_deref() == Some(STARTER_INELIGIBLE) {
            return Some(Column::Band);
        }
        if row.next == Some(GateState::HeldTruth) {
            return Some(Column::Truth);
        }
        if !row.actions.iter().any(|action| action.verb == Verb::Record) {
            return None;
        }
        Column::of_code(row.code.as_deref()?)
    }

    /// The record of `code`, decided on one of the column's rows, in the words of `judged` — the
    /// matrix that decided it (module doc, "The feature layer's columns word their own
    /// records"): the column's code, number or the supply's explanation; the §15 reason and
    /// quality the tag gave the code. `Err` = what the matrix does not say.
    #[allow(clippy::too_many_lines)]
    fn record(self, code: &str, judged: &Judged, r: &Read<'_>) -> Result<Refusal, String> {
        let entry = r.entry;
        let now = r.input.at.decision_at_ns();
        let truth = || super::truth_base(entry.instrument.as_str(), now);
        let explained = judged.explanation(0);
        let unexplained = || format!("{code}: the feature layer explains no {self:?} state");
        let deny = |condition: String| {
            entry.refusal(Gate::Instrument, NoTradeReason::SafetyDeny, condition)
        };
        let not_ready = |quality: Quality, condition: String| {
            Refusal::new(
                Gate::Instrument,
                NoTradeReason::DataNotReady,
                quality,
                condition,
            )
        };
        Ok(match (self, code) {
            (Column::Truth, "TRUTH_MISSING") => {
                deny(format!("TRUTH_MISSING: {} (no answer on record)", truth()))
            }
            // The row's own stamps, never a computed age, so the no-trade row audits against
            // `execution_truth` (`super::truth_condition`).
            (
                Column::Truth,
                "TRUTH_LAPSED" | "TRUTH_DIVERGED" | "TRUTH_RECOVERING" | "TRUTH_UNREADABLE",
            ) => {
                let row = explained
                    .and_then(|explained| explained.truth.as_ref())
                    .ok_or_else(unexplained)?;
                deny(format!(
                    "{code}: {} (state={} observed_at={} valid_until={} now={now})",
                    truth(),
                    row.state,
                    row.observed_ns,
                    row.valid_until_ns
                ))
            }
            (Column::Truth, "TRUTH_NOT_FRESH") => {
                let columns = judged.row(0);
                let state = columns
                    .code(TRUTH_STATE)
                    .ok_or_else(|| format!("{code}: no {TRUTH_STATE}"))?;
                deny(format!(
                    "TRUTH_NOT_FRESH: {} ({TRUTH_STATE}={state})",
                    truth()
                ))
            }
            (Column::Disclosure, "DISCLOSURE_BLOCK") => {
                let (source, hit) = explained
                    .and_then(|explained| explained.disclosure.as_ref())
                    .and_then(|disclosure| disclosure.blocked.as_ref())
                    .ok_or_else(unexplained)?;
                // O-30c: a pending cash merger leads with the desk's sentence.
                let lead = stock_strategy::disclosure::cash_merger_sentence(hit)
                    .map_or_else(String::new, |sentence| format!("{sentence} · "));
                deny(format!(
                    "DISCLOSURE_BLOCK: {lead}{} in {source} (A11 HARD_GATE)",
                    hit.describe()
                ))
            }
            (Column::Disclosure, "DISCLOSURE_UNKNOWN") => {
                let why = explained
                    .and_then(|explained| explained.disclosure.as_ref())
                    .and_then(|disclosure| disclosure.unknown.as_ref())
                    .ok_or_else(unexplained)?;
                not_ready(
                    Quality::Missing,
                    format!("DISCLOSURE_UNKNOWN: {why} (A11 HARD_GATE)"),
                )
            }
            (Column::Designation, "DESIGNATION_BLOCK") => {
                let designation = explained
                    .and_then(|explained| explained.designation.as_ref())
                    .filter(|designation| !designation.blocks.is_empty())
                    .ok_or_else(unexplained)?;
                deny(format!(
                    "DESIGNATION_BLOCK: {} (§2 · §5-1 A16 HARD_GATE)",
                    designation.blocks.join(",")
                ))
            }
            (Column::Designation, "DESIGNATION_UNKNOWN") => {
                let why = explained
                    .and_then(|explained| explained.designation.as_ref())
                    .and_then(|designation| designation.unknown.as_ref())
                    .ok_or_else(unexplained)?;
                not_ready(
                    Quality::Missing,
                    format!("DESIGNATION_UNKNOWN: {why} (§5-1 A16 HARD_GATE)"),
                )
            }
            _ => return Err(format!("{code} is no record of the {self:?} column")),
        })
    }

    /// The record of a row the column left undecided — an input unread (broker truth, A11's
    /// input: their `hold` atoms; the other columns' rows skip an unknown), worded from the
    /// atoms' `causes`.
    fn undecided(self, causes: &str, r: &Read<'_>) -> Result<Refusal, String> {
        let entry = r.entry;
        let now = r.input.at.decision_at_ns();
        let missing = |condition: String| {
            Refusal::new(
                Gate::Instrument,
                NoTradeReason::DataNotReady,
                Quality::Missing,
                condition,
            )
        };
        Ok(match self {
            Column::Truth => entry.refusal(
                Gate::Instrument,
                NoTradeReason::SafetyDeny,
                format!(
                    "TRUTH_NOT_FRESH: {} ({causes})",
                    super::truth_base(entry.instrument.as_str(), now)
                ),
            ),
            Column::Disclosure => missing(format!("DISCLOSURE_UNKNOWN: {causes} (A11 HARD_GATE)")),
            Column::Designation | Column::Band => {
                return Err(format!(
                    "left undecided ({causes}), a column whose rows skip an unknown"
                ));
            }
        })
    }
}

/// A starter's band reason (`g0s2`): `decide_starter_band` from below — the tag's
/// `plan_starters` check, its reason the skip's detail (`in_starter_band` decides; the feature
/// layer explains no band yet); `None` = it states none (a trigger's request, or inside).
fn band_reason(r: &Read<'_>) -> Option<&'static str> {
    let Kind::Starter { starter, band_bp } = r.kind else {
        return None;
    };
    let decision = decide_starter_band(
        i128::from(starter.price.raw()),
        i128::from(r.entry.draft.scenario.coordinates().entry().raw()),
        ApproachSide::Below,
        band_bp,
    );
    (!decision.eligible).then_some(decision.reason)
}

/// A defect of the gate on one draft or candidate (module doc, "Defects"): that one alone is
/// refused, and named to the operator.
struct Defect {
    /// The row it was found at (`matrix` when no row was reached).
    row: String,
    /// What the planner cannot apply.
    detail: String,
}

impl Defect {
    /// The table decided at `row` what the planner cannot apply.
    fn unapplied(row: &str, detail: String) -> Defect {
        Defect {
            row: row.to_owned(),
            detail,
        }
    }

    /// `PLAN_GATE_DEFECT{row=…}: …`.
    fn condition(&self) -> String {
        format!("{PLAN_GATE_DEFECT}{{row={}}}: {}", self.row, self.detail)
    }

    /// The draft's outcome: refused `SAFETY_DENY`, `CONFLICTED` — the table's decision cannot be
    /// applied — under the defect.
    fn outcome(&self) -> Outcome {
        Outcome::Defect(
            Refusal::new(
                Gate::Instrument,
                NoTradeReason::SafetyDeny,
                Quality::Conflicted,
                self.condition(),
            ),
            PLAN_GATE_DEFECT,
        )
    }
}

/// The record of an entry's row of `code` (module doc, "Checks with payload").
fn payload(code: &str, r: &Read<'_>) -> Option<Refusal> {
    let (entry, input) = (r.entry, r.input);
    let now = input.at.decision_at_ns();
    match code {
        "NEW_RISK_BLOCKED" | "DRAINING" => account_refusal(entry, input.account),
        "KILL_SCOPE_ENGAGED" => scope_refusal(entry, input.account),
        "UNSUPPORTED_CAPITAL_POLICY"
        | "UNSUPPORTED_RISK_BUDGET"
        | "UNSUPPORTED_ACCUMULATION_PLAN"
        | "FACTS_MISSING"
        | "MARKET_MISMATCH"
        | "SCALE_MISMATCH"
        | "ADV_NEGATIVE" => entry
            .usable
            .as_ref()
            .err()
            .map(|unusable| unusable.refusal.clone()),
        "SESSION_CLOSING" | "SESSION_NOT_REGULAR" | "SESSION_UNKNOWN" => r
            .facts()
            .ok()
            .and_then(|facts| session_refusal(entry, facts, now)),
        "INSTRUMENT_HELD" => held_refusal(entry, input.account),
        "INSTRUMENT_WORKING" => working_refusal(entry, input.account),
        "INSTRUMENT_TAKEN" => taken_refusal(entry, r.claimed),
        "NO_PRICE_STOP" => entry
            .usable
            .as_ref()
            .ok()
            .and_then(|usable| stop_refusal(entry, usable)),
        "SCORE_COVERAGE_LOW"
        | "SCORE_BELOW_THRESHOLD"
        | "GATE_LADDER_STORY_WEAK"
        | "GATE_GRADE_NOT_ADMITTED"
        | "GATE_GRADE_UNGRADED"
        | "GATE_STOCK_GRADE_NOT_ADMITTED"
        | "GATE_AI_NOT_FINAL"
        | "GATE_EARNINGS_AHEAD"
        | "AI_EARNINGS_DEFER"
        | "GATE_D3_FILTER_HIT" => r.score.map(|(_, refusal)| refusal.clone()),
        "GATE_REBUY_ABOVE_EXIT" => rebuy_refusal(entry, input),
        "GATE_REENTRY_COOLDOWN" => cooldown_refusal(entry, input),
        "JUNK_ENTRY_BLOCKED" => junk_refusal(entry, input),
        "SAFETY_DENY" | "CAPITAL_DENY" | "LIQUIDITY_DENY" | "DATA_NOT_READY" => r.size.cloned(),
        _ => None,
    }
}

/// What the gate rows made of one pass over a draft.
enum Pass {
    /// The draft's outcome, the rows' own.
    Decided(Outcome),
    /// No row stopped it: the sizing decides.
    Passed,
}

/// The marker of a row's `candidate.release_trigger`, when it has one.
fn release_of(decision: &Decision<GateMachine>) -> Option<&str> {
    decision
        .actions
        .iter()
        .find(|action| action.verb == Verb::ReleaseTrigger)
        .and_then(|action| action.args.first())
        .map(String::as_str)
}

/// The effector of one pass over `judged`, the matrix `decided` was decided on (module doc).
fn effect(
    decided: &Decisions<GateMachine>,
    judged: &Judged,
    r: &Read<'_>,
    judgment: &Judgment,
) -> Result<Pass, Defect> {
    let rows = judgment.set().gate.rows();
    let column_of = |id: &str| {
        rows.iter()
            .find(|row| row.id == id)
            .map(Column::of_row)
            .ok_or_else(|| Defect::unapplied(id, "no row of the table".to_owned()))
    };
    let decision = match &decided.chain {
        // A column left undecided (its hold atom's input unread): the tag's refusal of it.
        Chain::Unjudged { row, atoms } => {
            let causes = atoms
                .iter()
                .map(|atom| format!("{}={}", atom.atom, atom.causes.join("+")))
                .collect::<Vec<_>>()
                .join(",");
            let Some(column) = column_of(row)? else {
                return Err(Defect::unapplied(
                    row,
                    format!("left undecided ({causes}), a row the planner words no refusal of"),
                ));
            };
            return column
                .undecided(&causes, r)
                .map(|refusal| Pass::Decided(Outcome::Refused(refusal, None)))
                .map_err(|why| Defect::unapplied(row, why));
        }
        Chain::Decided(decision) => decision,
    };
    let row = decision.row.as_str();
    let own = column_of(row)?;
    // A starter outside its band (`g0s2`): skipped with the band's reason.
    if own == Some(Column::Band) {
        let Some(reason) = band_reason(r) else {
            return Err(Defect::unapplied(
                row,
                "outside the band where `decide_starter_band` states no reason".to_owned(),
            ));
        };
        let skipped = SkippedDraft {
            candidate: r.entry.draft.candidate_id.clone(),
            code: STARTER_INELIGIBLE,
            detail: reason.to_owned(),
        };
        return Ok(Pass::Decided(Outcome::Skip(skipped, None)));
    }
    // A record: a host predicate's check, or the feature-layer column's own words.
    if decision
        .actions
        .iter()
        .any(|action| action.verb == Verb::Record)
    {
        let code = decision
            .code
            .as_deref()
            .ok_or_else(|| Defect::unapplied(row, "a record without a code".to_owned()))?;
        let refusal = match own {
            Some(column) => column
                .record(code, judged, r)
                .map_err(|why| Defect::unapplied(row, why))?,
            None => payload(code, r).ok_or_else(|| {
                Defect::unapplied(
                    row,
                    format!("refused {code} where the planner's check refuses nothing"),
                )
            })?,
        };
        // The marker the row releases it by, when it names one (`g19c1`/`g19c2`:
        // WATCH_BELOW_THRESHOLD, `g19c3`: WATCH_STORY_WEAK, `g19c4`/`g19c5`/`g19c6`/`g19c7`/
        // `g19c8`/`g19c9`: WATCH_GRADE_NOT_ADMITTED, `g19c10`: WATCH_D3_FILTER_HIT).
        let marker = release_of(decision).map(str::to_owned);
        return Ok(Pass::Decided(Outcome::Refused(refusal, marker)));
    }
    // A hold of broker truth (`g11h`): held instead of written.
    if decision.next == GateState::HeldTruth {
        return Ok(Pass::Decided(Outcome::Held(decision.next)));
    }
    // The draft no longer stands (`g0h` releases a held one by the row's marker, `g0a`–`g0c`
    // skip it), or its intent is registered (`g0r`).
    if let Some(Standing::Skip(skipped)) = r.standing
        && decision.code.is_some()
    {
        let release = release_of(decision).map(str::to_owned);
        return Ok(Pass::Decided(Outcome::Skip(skipped.clone(), release)));
    }
    if matches!(r.standing, Some(Standing::Registered)) {
        return Ok(Pass::Decided(Outcome::Registered));
    }
    if decision.code.is_some() || !decision.actions.is_empty() {
        return Err(Defect::unapplied(
            row,
            "an effect the planner does not apply".to_owned(),
        ));
    }
    Ok(Pass::Passed)
}

/// The row a chain stopped at.
fn chain_row(decided: &Decisions<GateMachine>) -> &str {
    match &decided.chain {
        Chain::Decided(decision) => &decision.row,
        Chain::Unjudged { row, .. } => row,
    }
}

/// One subject of the table: its single-subject matrix over `sources`, decided in `state` on
/// `event`, and the matrix (what words a record) — a matrix that cannot be built is that
/// subject's defect.
fn one(
    judgment: &Judgment,
    ctx: &EntryCtx<'_>,
    (state, event): (GateState, &'static str),
    sources: Sources,
    now: i64,
) -> Result<(Decisions<GateMachine>, Judged), Defect> {
    let matrix = |error: String| Defect::unapplied("matrix", error);
    let judged = judge::matrix(
        judgment,
        GateMachine::ID,
        event,
        std::slice::from_ref(ctx),
        sources,
        now,
    )
    .map_err(|error| matrix(error.to_string()))?;
    let subject = stock_judge::Subject {
        state,
        event: Some(event.to_owned()),
    };
    let decided = decide_batch(&judgment.set().gate, &[subject], &judged.atoms)
        .map_err(|error| matrix(error.to_string()))?
        .pop()
        .ok_or_else(|| matrix("no subject decided".to_owned()))?;
    Ok((decided, judged))
}

/// One entry's request through the gate table and, when it passes, its side's sizing (`sizer`, the
/// draft's usable facts and a trigger's playbook card) — the sized request stamped with the
/// replay's exemptions the passing row took (`Unobserved`) —, decided again on a sizing refusal
/// (module doc).
pub(super) fn decide<S: AsMut<super::Sized>>(
    request: Request<'_>,
    gates: &GateInput<'_>,
    sizer: impl FnOnce(&Usable<'_>, Option<&PlaybookCard>) -> Result<Result<S, Refusal>, PlanError>,
) -> Result<Decided<S>, PlanError> {
    let Request {
        entry,
        input,
        claimed,
        kind,
        standing,
    } = request;
    let now = input.at.decision_at_ns();
    let held = gates
        .holds
        .and_then(|holds| holds.get(entry.draft.candidate_id.as_str()));
    let state = held.map_or(GateState::Requested, |held| held.state);
    let hold_window = gates.holds.is_some()
        && now.saturating_sub(held.map_or(now, |held| held.since_ns)) < TRUTH_HOLD_NS;
    // STR-32 §0-2: a RISK_BASED trigger's playbook card (`super::card_of`, prepared) — the score
    // rows' and the size's (a starter's sizing reads it itself).
    let card = match (&entry.usable, kind) {
        (Ok(usable), Kind::Trigger) if matches!(usable.sizing, Sizing::Risk { .. }) => {
            entry.card.as_ref()
        }
        _ => None,
    };
    // FIX-1025 C2: a starter's grade is its sizing's (`size_starter`): the gate reads no
    // starter's card, so it judges none (an absent card is no ungraded starter).
    let score = match kind {
        Kind::Starter { .. } => None,
        _ => below_threshold(entry, card, &input.policy.entry_grades),
    };
    let market = input.account.account.market();
    let starter = matches!(kind, Kind::Starter { .. });
    let pass = |size: Option<&Refusal>| -> Result<Passed, Defect> {
        let read = Read {
            entry,
            input,
            standing: standing.as_ref(),
            claimed,
            hold_window,
            score: score.as_ref(),
            size,
            kind,
        };
        let ctx = EntryCtx {
            subject: request_subject(market, entry, kind),
            starter,
            read: Some(read),
        };
        let sources = gates.sources.subset(market, entry.instrument.as_str());
        let (decided, judged) = one(gates.judgment, &ctx, (state, REQUEST), sources, now)?;
        let Some(read) = &ctx.read else {
            return Err(Defect::unapplied(
                "matrix",
                "an entry read nothing".to_owned(),
            ));
        };
        let pass = effect(&decided, &judged, read, gates.judgment)?;
        Ok((decided, pass, Unobserved::of(&judged)))
    };
    let unobserved = match pass(None) {
        Ok((_, Pass::Decided(outcome), _)) => return Ok(Decided::Stopped(outcome)),
        Ok((_, Pass::Passed, unobserved)) => unobserved,
        Err(defect) => return Ok(Decided::Stopped(defect.outcome())),
    };
    let Ok(usable) = &entry.usable else {
        return Ok(Decided::Stopped(
            Defect::unapplied(
                "pass",
                "passed with facts the planner cannot size".to_owned(),
            )
            .outcome(),
        ));
    };
    let refusal = match sizer(usable, card)? {
        Ok(mut sized) => {
            unobserved.stamp(sized.as_mut());
            return Ok(Decided::Sized(sized));
        }
        Err(refusal) => refusal,
    };
    // The sizing's refusal, named by the table (`g19e*`).
    Ok(Decided::Stopped(match pass(Some(&refusal)) {
        Ok((_, Pass::Decided(Outcome::Refused(named, marker)), _))
            if named.condition == refusal.condition =>
        {
            Outcome::Refused(refusal, marker)
        }
        Ok((decided, ..)) => Defect::unapplied(
            chain_row(&decided),
            format!(
                "the sizing refused {} ({}), the table named another row",
                refusal.reason.code(),
                refusal.condition
            ),
        )
        .outcome(),
        Err(defect) => defect.outcome(),
    }))
}
