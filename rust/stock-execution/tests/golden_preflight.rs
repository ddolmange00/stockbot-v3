//! Execution preflight goldens (S8 D ③ W2).
//!
//! Every case is stated in numbers that can be checked by hand. The fixture is
//! one KR order on the 100 KRW tick band:
//!
//! * 100 shares at 71,500 KRW, lot 10 — `71,500 % 100 == 0`, `100 % 10 == 0`;
//! * notional `100 × 71,500 = 7,150,000`;
//! * account cash `10,000,000` available, `2,850,000` reserved, so the budget is
//!   `10,000,000 − 2,850,000 = 7,150,000` — the buying-power check sits exactly
//!   on its boundary, and one tick more (71,600 → 7,160,000) crosses it.
//!
//! Time is a value, never a clock: `NOW_NS` is the decision instant and every
//! age is written as an offset from it.
//!
//! The suite covers each of the thirteen checks of `IMP-40` §10 with at least
//! one deny, both permit routes, the three stale tiers of §17 with their exact
//! boundaries, the kill/protective carve-outs, the ownership and reconcile
//! gates of `STRATEGY.md` §14 and IMP-40 §18, the determinism of the check
//! order, and — in [`every_deny_reason_is_produced_by_a_golden`] — every
//! variant of [`DenyReason`].

use stock_domain::exec_mode::ExecutionMode;
use stock_domain::instrument::InstrumentId;
use stock_domain::market::MarketId;
use stock_domain::numeric::{Money, Price, Qty};
use stock_domain::quality::Quality;
use stock_domain::reconcile::ReconcileState;
use stock_execution::preflight::{
    ApprovalEvidence, BrokerSnapshot, CHECK_COUNT, CapitalAccountSnapshot, CheckId, DenyReason,
    ENTRY_BLOCK_TIER_NS, ESCALATE_TIER_NS, InstrumentStatus, MarketState, PositionTruth,
    PreflightClock, PreflightDeny, PreflightIntent, PreflightOrderKind, PreflightPermit,
    PreflightQuote, Route, StaleThresholds, WARN_TIER_NS, Warn, preflight,
};
use stock_position::{KillState, Purpose, Side};

// ────────────────────────────────────────────────────────────── fixture

const NOW_NS: i64 = 1_700_000_000_000_000_000;
const SEC_NS: i64 = 1_000_000_000;
/// Quote tolerance for the fixture. §17 states no quote tier, so the fixture
/// picks one and every quote-age golden is written against it.
const QUOTE_TOLERANCE_NS: i64 = 2 * SEC_NS;
const LOT: i64 = 10;
const ACCOUNT_ID: &str = "ACC-KR-1";
const INTENT_ID: &str = "INT-0001";

fn won(raw: i64) -> Price {
    Price::new(raw, 0).expect("price")
}

fn shares(raw: i64) -> Qty {
    Qty::new(raw, 0).expect("qty")
}

fn money(raw: i64) -> Money {
    Money::new(raw, 0).expect("money")
}

fn instrument() -> InstrumentId {
    InstrumentId::new("KR-005930").expect("instrument id")
}

fn tiers() -> StaleThresholds {
    StaleThresholds::lifecycle_17(QUOTE_TOLERANCE_NS).expect("tiers")
}

/// The intent fields a case may vary, so a golden states only what it changes.
#[derive(Clone)]
struct IntentSpec {
    intent_id: &'static str,
    account_id: &'static str,
    market: MarketId,
    side: Side,
    purpose: Purpose,
    kind: PreflightOrderKind,
    qty: Qty,
    limit_price: Option<Price>,
    expected_position_revision: u64,
    execution_mode: ExecutionMode,
}

impl IntentSpec {
    fn base() -> IntentSpec {
        IntentSpec {
            intent_id: INTENT_ID,
            account_id: ACCOUNT_ID,
            market: MarketId::Kr,
            side: Side::Buy,
            purpose: Purpose::Add,
            kind: PreflightOrderKind::Limit,
            qty: shares(100),
            limit_price: Some(won(71_500)),
            expected_position_revision: 7,
            execution_mode: ExecutionMode::Shadow,
        }
    }

    /// A risk-reducing sell that still passes buying power trivially.
    fn sell(purpose: Purpose) -> IntentSpec {
        IntentSpec {
            side: Side::Sell,
            purpose,
            ..IntentSpec::base()
        }
    }

    fn try_build(&self) -> Result<PreflightIntent, PreflightDeny> {
        PreflightIntent::new(
            self.intent_id,
            self.account_id,
            self.market,
            instrument(),
            self.side,
            self.purpose,
            self.kind,
            self.qty,
            self.limit_price,
            self.expected_position_revision,
            self.execution_mode,
        )
    }

    fn build(&self) -> PreflightIntent {
        self.try_build().expect("intent")
    }
}

/// One complete preflight input set.
#[derive(Clone)]
struct Case {
    intent: IntentSpec,
    broker: BrokerSnapshot,
    market: MarketState,
    quote: Option<PreflightQuote>,
    account: CapitalAccountSnapshot,
    truth: Option<PositionTruth>,
    approval: ApprovalEvidence,
    now_ns: i64,
}

impl Case {
    fn base() -> Case {
        Case {
            intent: IntentSpec::base(),
            broker: BrokerSnapshot::new(
                Quality::Healthy,
                true,
                true,
                InstrumentStatus::Tradable,
                LOT,
                NOW_NS,
            )
            .expect("broker"),
            market: market_at(SEC_NS, Quality::Healthy, KillState::Clear),
            quote: Some(fresh_quote(Quality::Healthy, NOW_NS - SEC_NS / 2)),
            account: CapitalAccountSnapshot::new(
                ACCOUNT_ID,
                MarketId::Kr,
                money(10_000_000),
                money(2_850_000),
                3,
                7,
            )
            .expect("account"),
            truth: Some(bot_owned()),
            approval: ApprovalEvidence::none(),
            now_ns: NOW_NS,
        }
    }

    fn run(&self) -> Result<PreflightPermit, PreflightDeny> {
        preflight(
            &self.intent.build(),
            &self.broker,
            &self.market,
            self.quote.as_ref(),
            &self.account,
            self.truth.as_ref(),
            &self.approval,
            PreflightClock::new(self.now_ns),
        )
    }

    fn permit(&self) -> PreflightPermit {
        self.run().expect("expected a permit")
    }

    fn deny(&self) -> PreflightDeny {
        self.run().expect_err("expected a deny")
    }
}

/// Market state whose last event is `age_ns` old relative to `NOW_NS`.
fn market_at(age_ns: i64, quality: Quality, kill: KillState) -> MarketState {
    MarketState::new(quality, NOW_NS - age_ns, kill, tiers())
}

fn fresh_quote(quality: Quality, as_of_ns: i64) -> PreflightQuote {
    PreflightQuote::new(
        won(71_400),
        won(71_500),
        shares(500),
        shares(500),
        as_of_ns,
        quality,
    )
    .expect("quote")
}

fn full_approval() -> ApprovalEvidence {
    ApprovalEvidence::new(true, true, Some("owner"))
}

// ───────────────────────────────────────────── position truth (checks 3, 4)

/// When the reconciliation pass behind every `PositionTruth` below ran.
const TRUTH_AS_OF_NS: i64 = NOW_NS - SEC_NS;

/// `BOT_OWNED`: we opened it and the quantities agree.
fn bot_owned() -> PositionTruth {
    PositionTruth::new(false, true, None, TRUTH_AS_OF_NS).expect("bot-owned truth")
}

/// `UNKNOWN_RECONCILED`: ours, quantity unreconcilable — new entry blocked,
/// protective exit allowed (`STRATEGY.md` §14).
fn unknown_reconciled() -> PositionTruth {
    PositionTruth::new(true, true, None, TRUTH_AS_OF_NS).expect("unknown-reconciled truth")
}

/// `EXTERNAL`: an orphan holding the bot never opened — blocked both ways
/// (`IMP-40` §18).
fn external_orphan() -> PositionTruth {
    PositionTruth::new(true, false, None, TRUTH_AS_OF_NS).expect("external truth")
}

/// A bot-owned holding whose open orders are in `state`.
fn reconciling(state: ReconcileState) -> PositionTruth {
    bot_owned().with_reconcile(state)
}

/// One case with the position truth replaced.
fn case_truth(truth: Option<PositionTruth>, intent: IntentSpec) -> Case {
    Case {
        intent,
        truth,
        ..Case::base()
    }
}

// ───────────────────────────────────────────── deny builders (reused below)

fn case_kill_engaged() -> Case {
    Case {
        market: market_at(SEC_NS, Quality::Healthy, KillState::Engaged),
        ..Case::base()
    }
}

fn case_account_mismatch() -> Case {
    Case {
        intent: IntentSpec {
            account_id: "ACC-KR-2",
            ..IntentSpec::base()
        },
        ..Case::base()
    }
}

fn case_account_truth_degraded() -> Case {
    Case {
        broker: BrokerSnapshot::new(
            Quality::Degraded,
            true,
            true,
            InstrumentStatus::Tradable,
            LOT,
            NOW_NS,
        )
        .expect("broker"),
        ..Case::base()
    }
}

fn case_limited_live_without_approval() -> Case {
    Case {
        intent: IntentSpec {
            execution_mode: ExecutionMode::LimitedLive,
            ..IntentSpec::base()
        },
        ..Case::base()
    }
}

fn case_session_closed() -> Case {
    Case {
        broker: BrokerSnapshot::new(
            Quality::Healthy,
            false,
            true,
            InstrumentStatus::Tradable,
            LOT,
            NOW_NS,
        )
        .expect("broker"),
        ..Case::base()
    }
}

fn case_order_capability_down() -> Case {
    Case {
        broker: BrokerSnapshot::new(
            Quality::Healthy,
            true,
            false,
            InstrumentStatus::Tradable,
            LOT,
            NOW_NS,
        )
        .expect("broker"),
        ..Case::base()
    }
}

fn case_instrument_status(status: InstrumentStatus) -> Case {
    Case {
        broker: BrokerSnapshot::new(Quality::Healthy, true, true, status, LOT, NOW_NS)
            .expect("broker"),
        ..Case::base()
    }
}

fn case_market_quality_missing() -> Case {
    Case {
        market: market_at(SEC_NS, Quality::Missing, KillState::Clear),
        ..Case::base()
    }
}

fn case_market_event_in_the_future() -> Case {
    Case {
        market: market_at(-SEC_NS, Quality::Healthy, KillState::Clear),
        ..Case::base()
    }
}

fn case_stale(age_ns: i64, intent: IntentSpec) -> Case {
    Case {
        intent,
        market: market_at(age_ns, Quality::Healthy, KillState::Clear),
        ..Case::base()
    }
}

fn case_qty(qty: Qty) -> Case {
    Case {
        intent: IntentSpec {
            qty,
            ..IntentSpec::base()
        },
        ..Case::base()
    }
}

fn case_limit_price(kind: PreflightOrderKind, limit_price: Option<Price>) -> Case {
    Case {
        intent: IntentSpec {
            kind,
            limit_price,
            ..IntentSpec::base()
        },
        ..Case::base()
    }
}

fn case_market_order(side: Side, quote: Option<PreflightQuote>) -> Case {
    Case {
        intent: IntentSpec {
            side,
            purpose: if side == Side::Buy {
                Purpose::Add
            } else {
                Purpose::Exit
            },
            kind: PreflightOrderKind::Market,
            limit_price: None,
            ..IntentSpec::base()
        },
        quote,
        ..Case::base()
    }
}

fn case_stale_position_revision() -> Case {
    Case {
        intent: IntentSpec {
            expected_position_revision: 6,
            ..IntentSpec::base()
        },
        ..Case::base()
    }
}

fn case_quote(quote: PreflightQuote) -> Case {
    Case {
        quote: Some(quote),
        ..Case::base()
    }
}

// ──────────────────────────────────────────────────────────── permits

#[test]
fn permit_shadow_route_when_every_check_passes() {
    let permit = Case::base().permit();
    assert_eq!(permit.route, Route::Shadow);
    assert!(permit.warnings.is_empty(), "{:?}", permit.warnings);
    assert_eq!(permit.checks, CheckId::ALL);
    assert!(!permit.needs_operator());
}

#[test]
fn replay_and_dry_run_are_shadow_permits_too() {
    for mode in [ExecutionMode::Replay, ExecutionMode::LiveDryRun] {
        let case = Case {
            intent: IntentSpec {
                execution_mode: mode,
                ..IntentSpec::base()
            },
            // Approval present and still irrelevant: a non-live mode may not
            // be promoted to the broker route by evidence alone.
            approval: full_approval(),
            ..Case::base()
        };
        assert_eq!(case.permit().route, Route::Shadow, "{}", mode.code());
    }
}

#[test]
fn permit_broker_route_under_limited_live_with_full_approval() {
    let case = Case {
        intent: IntentSpec {
            execution_mode: ExecutionMode::LimitedLive,
            ..IntentSpec::base()
        },
        approval: full_approval(),
        ..Case::base()
    };
    let permit = case.permit();
    assert_eq!(permit.route, Route::Broker);
    assert!(permit.warnings.is_empty(), "{:?}", permit.warnings);
}

#[test]
fn limit_order_permits_without_a_quote() {
    let case = Case {
        quote: None,
        ..Case::base()
    };
    assert_eq!(case.permit().route, Route::Shadow);
}

// ───────────────────────────────────── check 1 — kill (IMP-40 §17)

#[test]
fn kill_engaged_denies_a_buy_add() {
    let deny = case_kill_engaged().deny();
    assert_eq!(deny.reason, DenyReason::KillEngaged);
    assert_eq!(deny.reason.check(), Some(CheckId::Kill));
    assert!(!deny.escalate);
}

#[test]
fn kill_engaged_permits_a_protective_sell() {
    let case = Case {
        intent: IntentSpec::sell(Purpose::ProtectiveExit),
        ..case_kill_engaged()
    };
    let permit = case.permit();
    assert_eq!(
        permit.warnings,
        vec![stock_execution::preflight::Warn::KillRiskReducingOnly]
    );
}

#[test]
fn kill_engaged_permits_a_planned_reduce() {
    // §17: "protective SELL/REDUCE 허용" — a planned trim reduces risk too.
    let case = Case {
        intent: IntentSpec::sell(Purpose::Reduce),
        ..case_kill_engaged()
    };
    assert!(case.run().is_ok());
}

#[test]
fn kill_engaged_denies_an_add_even_on_the_sell_side() {
    // `Purpose::Add` is new risk whatever side it claims; the position crate
    // refuses to build a sell-side ADD, and preflight refuses it here too.
    let case = Case {
        intent: IntentSpec {
            side: Side::Sell,
            purpose: Purpose::Add,
            ..IntentSpec::base()
        },
        ..case_kill_engaged()
    };
    assert_eq!(case.deny().reason, DenyReason::KillEngaged);
}

// ───────────────────────────────── check 2 — account identity and truth

#[test]
fn a_snapshot_for_another_account_is_denied() {
    let deny = case_account_mismatch().deny();
    assert_eq!(deny.reason, DenyReason::AccountSnapshotMismatch);
    assert_eq!(deny.reason.check(), Some(CheckId::AccountTruth));
}

#[test]
fn a_snapshot_for_another_market_is_denied() {
    let case = Case {
        intent: IntentSpec {
            market: MarketId::Us,
            ..IntentSpec::base()
        },
        ..Case::base()
    };
    assert_eq!(case.deny().reason, DenyReason::AccountSnapshotMismatch);
}

#[test]
fn account_truth_that_is_not_healthy_is_denied() {
    let deny = case_account_truth_degraded().deny();
    assert_eq!(deny.reason, DenyReason::AccountTruthNotHealthy);
}

#[test]
fn account_truth_not_healthy_permits_only_the_protective_fallback() {
    // `STRATEGY.md` §14 `UNKNOWN_RECONCILED`: "신규 진입 차단 · 보호 청산 허용",
    // read with IMP-40 §17 "protective policy는 fallback path".
    let case = Case {
        intent: IntentSpec::sell(Purpose::ProtectiveExit),
        ..case_account_truth_degraded()
    };
    assert_eq!(
        case.permit().warnings,
        vec![stock_execution::preflight::Warn::ProtectiveOverride]
    );
}

#[test]
fn account_truth_not_healthy_still_denies_a_discretionary_exit() {
    // A discretionary EXIT and a planned REDUCE reduce risk but are not the
    // protection fallback, so unreadable account truth still refuses them.
    for purpose in [Purpose::Exit, Purpose::Reduce] {
        let case = Case {
            intent: IntentSpec::sell(purpose),
            ..case_account_truth_degraded()
        };
        assert_eq!(
            case.deny().reason,
            DenyReason::AccountTruthNotHealthy,
            "{}",
            purpose.code()
        );
    }
}

#[test]
fn a_snapshot_for_another_account_is_denied_even_for_a_protective_exit() {
    // Identity has no carve-out: the wrong snapshot is the wrong evidence.
    let case = Case {
        intent: IntentSpec {
            account_id: "ACC-KR-2",
            ..IntentSpec::sell(Purpose::ProtectiveExit)
        },
        ..Case::base()
    };
    assert_eq!(case.deny().reason, DenyReason::AccountSnapshotMismatch);
}

// ───────── check 3 — ownership (IMP-40 §18, `STRATEGY.md` §14)

#[test]
fn a_bot_owned_holding_is_silent() {
    let permit = case_truth(Some(bot_owned()), IntentSpec::base()).permit();
    assert!(permit.warnings.is_empty());
    assert_eq!(permit.route, Route::Shadow);
}

#[test]
fn an_external_orphan_denies_a_buy() {
    let deny = case_truth(Some(external_orphan()), IntentSpec::base()).deny();
    assert_eq!(deny.reason, DenyReason::OwnershipBlocked);
    assert_eq!(deny.reason.check(), Some(CheckId::PositionTruth));
    assert!(!deny.escalate);
}

/// IMP-40 §18: the bot never liquidates a position it did not open, so the
/// protective carve-out does not reach an orphan.
#[test]
fn an_external_orphan_denies_even_a_protective_exit() {
    let deny = case_truth(
        Some(external_orphan()),
        IntentSpec::sell(Purpose::ProtectiveExit),
    )
    .deny();
    assert_eq!(deny.reason, DenyReason::OwnershipBlocked);
}

#[test]
fn an_unknown_reconciled_holding_denies_a_buy() {
    let deny = case_truth(Some(unknown_reconciled()), IntentSpec::base()).deny();
    assert_eq!(deny.reason, DenyReason::OwnershipBlocked);
}

/// `STRATEGY.md` §14 `UNKNOWN_RECONCILED`: new entry blocked, protective exit
/// allowed.
#[test]
fn an_unknown_reconciled_holding_permits_the_protective_fallback() {
    let permit = case_truth(
        Some(unknown_reconciled()),
        IntentSpec::sell(Purpose::ProtectiveExit),
    )
    .permit();
    assert_eq!(permit.warnings, vec![Warn::ProtectiveOverride]);
    assert_eq!(permit.route, Route::Shadow);
}

#[test]
fn an_unknown_reconciled_holding_still_denies_a_planned_reduce() {
    let deny = case_truth(
        Some(unknown_reconciled()),
        IntentSpec::sell(Purpose::Reduce),
    )
    .deny();
    assert_eq!(deny.reason, DenyReason::OwnershipBlocked);
}

#[test]
fn an_unknown_reconciled_holding_still_denies_a_discretionary_exit() {
    let deny = case_truth(Some(unknown_reconciled()), IntentSpec::sell(Purpose::Exit)).deny();
    assert_eq!(deny.reason, DenyReason::OwnershipBlocked);
}

#[test]
fn the_three_ownership_statuses_are_the_three_legal_truths() {
    for (blocked, protective) in [(false, true), (true, true), (true, false)] {
        PositionTruth::new(blocked, protective, None, TRUTH_AS_OF_NS).expect("legal truth");
    }
}

#[test]
fn a_truth_that_permits_risk_but_forbids_protection_is_refused() {
    let err = PositionTruth::new(false, false, None, TRUTH_AS_OF_NS).expect_err("no such status");
    assert_eq!(err.reason, DenyReason::MalformedSnapshot);
}

// ───────── check 3 — no position truth at all (fail-closed)

#[test]
fn missing_position_truth_denies_a_buy() {
    let deny = case_truth(None, IntentSpec::base()).deny();
    assert_eq!(deny.reason, DenyReason::PositionTruthMissing);
    assert_eq!(deny.reason.check(), Some(CheckId::PositionTruth));
}

#[test]
fn missing_position_truth_denies_a_discretionary_exit() {
    let deny = case_truth(None, IntentSpec::sell(Purpose::Exit)).deny();
    assert_eq!(deny.reason, DenyReason::PositionTruthMissing);
}

/// P0 (`GPT-AUTO-CHECK-8c-0006`): absent truth refuses the protection fallback
/// too.
///
/// `None` proves less than `External` does — it cannot say the holding is
/// `BOT_OWNED`, cannot say it is `UNKNOWN_RECONCILED`, and cannot rule out that
/// it is the manual orphan §18 quarantines. Since an `External` orphan is
/// denied even for a protective exit
/// (`an_external_orphan_denies_even_a_protective_exit`), permitting one
/// on strictly weaker evidence would let a broker-routed SELL liquidate a
/// holding the bot never opened. It escalates, because an exit that cannot be
/// routed is a condition an operator has to clear.
///
/// The carve-out itself is not gone, only conditioned on a *classified*
/// ownership — `an_unknown_reconciled_holding_permits_the_protective_fallback`
/// above is the same intent against a present truth, and it still passes.
#[test]
fn a_missing_position_truth_denies_even_the_protective_fallback() {
    let deny = case_truth(None, IntentSpec::sell(Purpose::ProtectiveExit)).deny();
    assert_eq!(deny.reason, DenyReason::PositionTruthMissing);
    assert_eq!(deny.reason.check(), Some(CheckId::PositionTruth));
    assert!(deny.escalate, "an unclassified holding needs a human");
}

// ───────── check 4 — reconcile state (`STRATEGY.md` §14: no re-fire on unknown)

#[test]
fn no_open_order_is_silent() {
    assert_eq!(bot_owned().reconcile_state(), None);
    assert!(
        case_truth(Some(bot_owned()), IntentSpec::base())
            .permit()
            .warnings
            .is_empty()
    );
}

#[test]
fn a_matched_reconcile_is_silent() {
    let permit = case_truth(
        Some(reconciling(ReconcileState::Matched)),
        IntentSpec::base(),
    )
    .permit();
    assert!(permit.warnings.is_empty());
}

#[test]
fn lagging_permits_with_a_reconcile_warning() {
    let permit = case_truth(
        Some(reconciling(ReconcileState::Lagging)),
        IntentSpec::base(),
    )
    .permit();
    assert_eq!(permit.warnings, vec![Warn::ReconcileLagging]);
}

#[test]
fn diverged_known_permits_with_a_reconcile_warning() {
    let permit = case_truth(
        Some(reconciling(ReconcileState::DivergedKnown)),
        IntentSpec::base(),
    )
    .permit();
    assert_eq!(permit.warnings, vec![Warn::ReconcileLagging]);
}

#[test]
fn recovering_denies_a_planned_add() {
    let deny = case_truth(
        Some(reconciling(ReconcileState::Recovering)),
        IntentSpec::base(),
    )
    .deny();
    assert_eq!(deny.reason, DenyReason::ReconcilePending);
    assert_eq!(deny.reason.check(), Some(CheckId::ReconcileState));
    assert!(!deny.escalate);
}

#[test]
fn recovering_denies_a_planned_reduce_too() {
    let deny = case_truth(
        Some(reconciling(ReconcileState::Recovering)),
        IntentSpec::sell(Purpose::Reduce),
    )
    .deny();
    assert_eq!(deny.reason, DenyReason::ReconcilePending);
}

#[test]
fn recovering_permits_the_protective_fallback() {
    let permit = case_truth(
        Some(reconciling(ReconcileState::Recovering)),
        IntentSpec::sell(Purpose::ProtectiveExit),
    )
    .permit();
    assert_eq!(permit.warnings, vec![Warn::ProtectiveOverride]);
}

#[test]
fn diverged_unknown_denies_new_risk() {
    let deny = case_truth(
        Some(reconciling(ReconcileState::DivergedUnknown)),
        IntentSpec::base(),
    )
    .deny();
    assert_eq!(deny.reason, DenyReason::ReconcilePending);
    assert!(!deny.escalate);
}

/// The state's own definition is that automation gave up and a human must act,
/// so the refusal carries the escalation bit.
#[test]
fn manual_intervention_required_denies_and_escalates() {
    let deny = case_truth(
        Some(reconciling(ReconcileState::ManualInterventionRequired)),
        IntentSpec::base(),
    )
    .deny();
    assert_eq!(deny.reason, DenyReason::ReconcilePending);
    assert!(deny.escalate);
}

#[test]
fn manual_intervention_required_still_permits_the_protective_fallback() {
    let permit = case_truth(
        Some(reconciling(ReconcileState::ManualInterventionRequired)),
        IntentSpec::sell(Purpose::ProtectiveExit),
    )
    .permit();
    assert_eq!(permit.warnings, vec![Warn::ProtectiveOverride]);
}

/// An orphan under recovery: the protective exit is refused by ownership, not
/// permitted by the reconcile carve-out.
#[test]
fn an_orphan_under_recovery_denies_the_protective_fallback() {
    let truth = external_orphan().with_reconcile(ReconcileState::Recovering);
    let deny = case_truth(Some(truth), IntentSpec::sell(Purpose::ProtectiveExit)).deny();
    assert_eq!(deny.reason, DenyReason::OwnershipBlocked);
}

#[test]
fn every_reconcile_state_is_decided() {
    for state in ReconcileState::ALL {
        let case = case_truth(Some(reconciling(state)), IntentSpec::base());
        match state {
            ReconcileState::Matched => assert!(
                case.permit().warnings.is_empty(),
                "{} should be silent",
                state.code()
            ),
            ReconcileState::Lagging | ReconcileState::DivergedKnown => assert_eq!(
                case.permit().warnings,
                vec![Warn::ReconcileLagging],
                "{} should warn",
                state.code()
            ),
            ReconcileState::DivergedUnknown
            | ReconcileState::Recovering
            | ReconcileState::ManualInterventionRequired => assert_eq!(
                case.deny().reason,
                DenyReason::ReconcilePending,
                "{} should deny",
                state.code()
            ),
        }
    }
}

#[test]
fn with_reconcile_replaces_the_state_and_keeps_the_ownership_answer() {
    let truth = unknown_reconciled().with_reconcile(ReconcileState::Lagging);
    assert!(truth.ownership_blocked());
    assert!(truth.protective_allowed());
    assert_eq!(truth.as_of_ns(), TRUTH_AS_OF_NS);
    assert_eq!(truth.reconcile_state(), Some(ReconcileState::Lagging));
    assert_eq!(
        truth
            .with_reconcile(ReconcileState::Matched)
            .reconcile_state(),
        Some(ReconcileState::Matched),
        "the last state wins; the caller folds to the worst one"
    );
}

// ───────────────────────────── check 5 — execution mode × approval

#[test]
fn limited_live_without_approval_is_denied() {
    let deny = case_limited_live_without_approval().deny();
    assert_eq!(deny.reason, DenyReason::ApprovalMissing);
    assert_eq!(deny.reason.check(), Some(CheckId::ModeApproval));
}

#[test]
fn production_live_without_an_approver_is_denied() {
    let case = Case {
        intent: IntentSpec {
            execution_mode: ExecutionMode::ProductionLive,
            ..IntentSpec::base()
        },
        approval: ApprovalEvidence::new(true, true, None),
        ..Case::base()
    };
    assert_eq!(case.deny().reason, DenyReason::ApprovalMissing);
}

#[test]
fn a_blank_approver_is_no_approver() {
    let case = Case {
        intent: IntentSpec {
            execution_mode: ExecutionMode::ProductionLive,
            ..IntentSpec::base()
        },
        approval: ApprovalEvidence::new(true, true, Some("   ")),
        ..Case::base()
    };
    assert_eq!(case.deny().reason, DenyReason::ApprovalMissing);
}

#[test]
fn either_missing_live_flag_denies() {
    for approval in [
        ApprovalEvidence::new(false, true, Some("owner")),
        ApprovalEvidence::new(true, false, Some("owner")),
    ] {
        let case = Case {
            intent: IntentSpec {
                execution_mode: ExecutionMode::LimitedLive,
                ..IntentSpec::base()
            },
            approval,
            ..Case::base()
        };
        assert_eq!(case.deny().reason, DenyReason::ApprovalMissing);
    }
}

// ─────────────────────────── checks 4 and 5 — session, capability, status

#[test]
fn a_closed_session_is_denied() {
    let deny = case_session_closed().deny();
    assert_eq!(deny.reason, DenyReason::SessionClosed);
    assert_eq!(deny.reason.check(), Some(CheckId::SessionCapability));
}

#[test]
fn a_broker_that_cannot_take_orders_is_denied() {
    assert_eq!(
        case_order_capability_down().deny().reason,
        DenyReason::OrderCapabilityDown
    );
}

#[test]
fn a_halted_instrument_is_denied() {
    let deny = case_instrument_status(InstrumentStatus::Halted).deny();
    assert_eq!(deny.reason, DenyReason::InstrumentHalted);
    assert_eq!(deny.reason.check(), Some(CheckId::InstrumentStatus));
}

#[test]
fn an_unknown_instrument_status_is_denied_not_assumed_tradable() {
    assert_eq!(
        case_instrument_status(InstrumentStatus::Unknown)
            .deny()
            .reason,
        DenyReason::InstrumentStatusUnknown
    );
}

// ─────────────────────────────── check 6 — market quality and stale tiers

#[test]
fn unusable_market_quality_is_denied() {
    let deny = case_market_quality_missing().deny();
    assert_eq!(deny.reason, DenyReason::MarketQualityNotHealthy);
    assert_eq!(deny.reason.check(), Some(CheckId::MarketFreshness));
}

#[test]
fn a_protective_exit_passes_unusable_market_quality() {
    let case = Case {
        intent: IntentSpec::sell(Purpose::ProtectiveExit),
        ..case_market_quality_missing()
    };
    assert_eq!(
        case.permit().warnings,
        vec![stock_execution::preflight::Warn::ProtectiveOverride]
    );
}

#[test]
fn degraded_market_quality_permits_with_a_warning() {
    let case = Case {
        market: market_at(SEC_NS, Quality::Degraded, KillState::Clear),
        ..Case::base()
    };
    assert_eq!(
        case.permit().warnings,
        vec![stock_execution::preflight::Warn::MarketQualityDegraded]
    );
}

#[test]
fn a_market_event_after_now_is_a_clock_order_violation() {
    let deny = case_market_event_in_the_future().deny();
    assert_eq!(deny.reason, DenyReason::ClockOrderViolation);
}

#[test]
fn below_the_warn_tier_is_silent() {
    let case = case_stale(WARN_TIER_NS - 1, IntentSpec::base());
    assert!(case.permit().warnings.is_empty());
}

#[test]
fn exactly_at_the_warn_tier_warns() {
    let case = case_stale(WARN_TIER_NS, IntentSpec::base());
    assert_eq!(
        case.permit().warnings,
        vec![stock_execution::preflight::Warn::StaleWarn]
    );
}

#[test]
fn exactly_at_the_entry_block_tier_denies_new_risk() {
    let deny = case_stale(ENTRY_BLOCK_TIER_NS, IntentSpec::base()).deny();
    assert_eq!(deny.reason, DenyReason::MarketStale);
    assert!(!deny.escalate, "the 15m tier does not page an operator");
}

#[test]
fn one_nanosecond_below_the_entry_block_tier_still_permits_new_risk() {
    let case = case_stale(ENTRY_BLOCK_TIER_NS - 1, IntentSpec::base());
    assert_eq!(
        case.permit().warnings,
        vec![stock_execution::preflight::Warn::StaleWarn]
    );
}

#[test]
fn the_entry_block_tier_still_permits_a_reduce() {
    let case = case_stale(ENTRY_BLOCK_TIER_NS, IntentSpec::sell(Purpose::Reduce));
    assert_eq!(
        case.permit().warnings,
        vec![stock_execution::preflight::Warn::StaleWarn]
    );
}

#[test]
fn the_escalation_tier_denies_even_a_discretionary_exit() {
    let deny = case_stale(ESCALATE_TIER_NS, IntentSpec::sell(Purpose::Exit)).deny();
    assert_eq!(deny.reason, DenyReason::MarketStale);
    assert!(deny.escalate, "the 30m tier pages an operator");
}

#[test]
fn the_escalation_tier_permits_the_protective_fallback_path() {
    let case = case_stale(ESCALATE_TIER_NS, IntentSpec::sell(Purpose::ProtectiveExit));
    let permit = case.permit();
    assert_eq!(
        permit.warnings,
        vec![
            Warn::StaleWarn,
            Warn::ProtectiveOverride,
            Warn::OperatorEscalation
        ]
    );
    assert!(permit.needs_operator());
}

#[test]
fn the_protective_override_is_recorded_once() {
    // Both the quality branch and the escalation branch want to say it.
    let case = Case {
        intent: IntentSpec::sell(Purpose::ProtectiveExit),
        market: MarketState::new(
            Quality::Conflicted,
            NOW_NS - ESCALATE_TIER_NS,
            KillState::Clear,
            tiers(),
        ),
        ..Case::base()
    };
    let warnings = case.permit().warnings;
    assert_eq!(
        warnings
            .iter()
            .filter(|w| **w == Warn::ProtectiveOverride)
            .count(),
        1,
        "{warnings:?}"
    );
}

// ───────────────────────────────────── checks 7 and 8 — qty, lot, tick

#[test]
fn a_zero_quantity_is_denied() {
    let deny = case_qty(shares(0)).deny();
    assert_eq!(deny.reason, DenyReason::QtyNotPositive);
    assert_eq!(deny.reason.check(), Some(CheckId::QtyPositive));
}

#[test]
fn a_negative_quantity_is_denied() {
    assert_eq!(
        case_qty(shares(-100)).deny().reason,
        DenyReason::QtyNotPositive
    );
}

#[test]
fn a_fractional_quantity_is_denied() {
    let fractional = Qty::new(10_050, 2).expect("qty"); // 100.50 shares
    let deny = case_qty(fractional).deny();
    assert_eq!(deny.reason, DenyReason::QtyNotLotAligned);
    assert_eq!(deny.reason.check(), Some(CheckId::TickLot));
}

#[test]
fn a_quantity_off_the_lot_grid_is_denied() {
    // 105 shares on a lot of 10.
    assert_eq!(
        case_qty(shares(105)).deny().reason,
        DenyReason::QtyNotLotAligned
    );
}

#[test]
fn a_limit_order_without_a_price_is_denied() {
    let deny = case_limit_price(PreflightOrderKind::Limit, None).deny();
    assert_eq!(deny.reason, DenyReason::LimitPriceMissing);
}

#[test]
fn a_market_order_carrying_a_price_is_denied() {
    let deny = case_limit_price(PreflightOrderKind::Market, Some(won(71_500))).deny();
    assert_eq!(deny.reason, DenyReason::LimitPriceUnexpected);
}

#[test]
fn a_price_off_the_kr_tick_grid_is_refused_not_rounded() {
    // 71,450 sits on the 100 KRW band (50,000 <= p < 200,000); 71,450 % 100 == 50.
    let deny = case_limit_price(PreflightOrderKind::Limit, Some(won(71_450))).deny();
    assert_eq!(deny.reason, DenyReason::PriceNotTickAligned);
    assert!(deny.detail.contains("71450"), "{}", deny.detail);
}

#[test]
fn a_price_on_the_grid_passes() {
    // Same band, one tick down.
    let case = case_limit_price(PreflightOrderKind::Limit, Some(won(71_400)));
    assert!(case.run().is_ok());
}

#[test]
fn a_non_positive_limit_price_cannot_be_checked_at_all() {
    let deny = case_limit_price(PreflightOrderKind::Limit, Some(won(0))).deny();
    assert_eq!(deny.reason, DenyReason::LimitPriceInvalid);
}

// ────────────────────────────────────────────── check 9 — buying power

#[test]
fn buying_power_exactly_equal_to_the_notional_permits() {
    // 100 x 71,500 = 7,150,000 = 10,000,000 - 2,850,000.
    let case = Case::base();
    assert!(case.run().is_ok());
}

#[test]
fn one_tick_more_than_the_budget_is_denied() {
    // 100 x 71,600 = 7,160,000 > 7,150,000.
    let case = case_limit_price(PreflightOrderKind::Limit, Some(won(71_600)));
    let deny = case.deny();
    assert_eq!(deny.reason, DenyReason::InsufficientBuyingPower);
    assert_eq!(deny.reason.check(), Some(CheckId::BuyingPower));
}

#[test]
fn a_sell_does_not_consume_buying_power() {
    let case = Case {
        intent: IntentSpec {
            limit_price: Some(won(500_000)),
            ..IntentSpec::sell(Purpose::Exit)
        },
        ..Case::base()
    };
    // 100 x 500,000 = 50,000,000, far past the budget, and irrelevant to a sell.
    assert!(case.run().is_ok());
}

#[test]
fn a_notional_that_leaves_i64_is_denied_not_wrapped() {
    // 9,223,372,036,854,775,000 sits on the 1,000 KRW top band, and x10 overflows.
    let case = Case {
        intent: IntentSpec {
            qty: shares(10),
            limit_price: Some(won(9_223_372_036_854_775_000)),
            ..IntentSpec::base()
        },
        ..Case::base()
    };
    assert_eq!(case.deny().reason, DenyReason::NumericOverflow);
}

#[test]
fn a_market_buy_without_a_quote_is_denied() {
    let deny = case_market_order(Side::Buy, None).deny();
    assert_eq!(deny.reason, DenyReason::QuoteRequired);
    assert_eq!(deny.reason.check(), Some(CheckId::QuoteFreshness));
}

// ──────────────────────────────────────── check 10 — position revision

#[test]
fn an_intent_on_a_superseded_position_revision_is_denied() {
    let deny = case_stale_position_revision().deny();
    assert_eq!(deny.reason, DenyReason::StalePositionRevision);
    assert_eq!(deny.reason.check(), Some(CheckId::PositionRevision));
}

// ──────────────────────────────────────── check 11 — quote freshness

#[test]
fn a_market_sell_without_a_quote_is_denied() {
    assert_eq!(
        case_market_order(Side::Sell, None).deny().reason,
        DenyReason::QuoteRequired
    );
}

#[test]
fn a_market_order_with_a_fresh_quote_permits() {
    let case = case_market_order(Side::Sell, Some(fresh_quote(Quality::Healthy, NOW_NS)));
    assert!(case.run().is_ok());
}

#[test]
fn a_quote_exactly_at_the_tolerance_permits() {
    let case = case_quote(fresh_quote(Quality::Healthy, NOW_NS - QUOTE_TOLERANCE_NS));
    assert!(case.run().is_ok());
}

#[test]
fn a_quote_one_nanosecond_past_the_tolerance_is_denied() {
    let case = case_quote(fresh_quote(
        Quality::Healthy,
        NOW_NS - QUOTE_TOLERANCE_NS - 1,
    ));
    assert_eq!(case.deny().reason, DenyReason::QuoteStale);
}

#[test]
fn a_degraded_quote_is_denied() {
    let case = case_quote(fresh_quote(Quality::Degraded, NOW_NS));
    assert_eq!(case.deny().reason, DenyReason::QuoteQualityNotHealthy);
}

#[test]
fn a_quote_from_the_future_is_denied() {
    let case = case_quote(fresh_quote(Quality::Healthy, NOW_NS + 1));
    assert_eq!(case.deny().reason, DenyReason::ClockOrderViolation);
}

// ────────────────────────────────── construction-time refusals

#[test]
fn a_blank_intent_id_is_refused() {
    let spec = IntentSpec {
        intent_id: "   ",
        ..IntentSpec::base()
    };
    assert_eq!(
        spec.try_build().expect_err("blank id").reason,
        DenyReason::MalformedIntent
    );
}

#[test]
fn a_blank_account_id_is_refused() {
    let spec = IntentSpec {
        account_id: "",
        ..IntentSpec::base()
    };
    assert_eq!(
        spec.try_build().expect_err("blank id").reason,
        DenyReason::MalformedIntent
    );
}

#[test]
fn a_lot_size_below_one_is_refused() {
    let err = BrokerSnapshot::new(
        Quality::Healthy,
        true,
        true,
        InstrumentStatus::Tradable,
        0,
        NOW_NS,
    )
    .expect_err("lot 0");
    assert_eq!(err.reason, DenyReason::MalformedSnapshot);
}

#[test]
fn a_crossed_quote_is_refused_not_repaired() {
    let err = PreflightQuote::new(
        won(71_600),
        won(71_500),
        shares(1),
        shares(1),
        NOW_NS,
        Quality::Healthy,
    )
    .expect_err("crossed");
    assert_eq!(err.reason, DenyReason::MalformedSnapshot);
}

#[test]
fn unordered_stale_tiers_are_refused() {
    let err = StaleThresholds::new(
        ESCALATE_TIER_NS,
        WARN_TIER_NS,
        ENTRY_BLOCK_TIER_NS,
        QUOTE_TOLERANCE_NS,
    )
    .expect_err("unordered");
    assert_eq!(err.reason, DenyReason::MalformedSnapshot);
}

#[test]
fn negative_account_cash_is_refused() {
    let err = CapitalAccountSnapshot::new(ACCOUNT_ID, MarketId::Kr, money(-1), money(0), 1, 1)
        .expect_err("negative cash");
    assert_eq!(err.reason, DenyReason::MalformedSnapshot);
}

// ───────────────────────────────────────────── order determinism

#[test]
fn kill_is_reported_before_stale() {
    let case = Case {
        market: market_at(ESCALATE_TIER_NS, Quality::Missing, KillState::Engaged),
        ..Case::base()
    };
    assert_eq!(case.deny().reason, DenyReason::KillEngaged);
}

#[test]
fn account_identity_is_reported_before_a_closed_session() {
    let case = Case {
        intent: case_account_mismatch().intent,
        ..case_session_closed()
    };
    assert_eq!(case.deny().reason, DenyReason::AccountSnapshotMismatch);
}

#[test]
fn kill_is_reported_before_ownership() {
    let case = Case {
        truth: Some(external_orphan()),
        ..case_kill_engaged()
    };
    assert_eq!(case.deny().reason, DenyReason::KillEngaged);
}

#[test]
fn account_identity_is_reported_before_ownership() {
    let case = Case {
        truth: Some(external_orphan()),
        ..case_account_mismatch()
    };
    assert_eq!(case.deny().reason, DenyReason::AccountSnapshotMismatch);
}

#[test]
fn ownership_is_reported_before_reconcile() {
    let truth = external_orphan().with_reconcile(ReconcileState::Recovering);
    let case = case_truth(Some(truth), IntentSpec::base());
    assert_eq!(case.deny().reason, DenyReason::OwnershipBlocked);
}

#[test]
fn missing_truth_is_reported_before_reconcile_can_be_read() {
    // There is no state to read without a truth, so check 4 is a no-op and the
    // refusal is check 3's.
    let case = case_truth(None, IntentSpec::base());
    assert_eq!(case.deny().reason, DenyReason::PositionTruthMissing);
}

#[test]
fn ownership_is_reported_before_a_closed_session() {
    let case = Case {
        truth: Some(external_orphan()),
        ..case_session_closed()
    };
    assert_eq!(case.deny().reason, DenyReason::OwnershipBlocked);
}

#[test]
fn reconcile_is_reported_before_a_closed_session() {
    let case = Case {
        truth: Some(reconciling(ReconcileState::DivergedUnknown)),
        ..case_session_closed()
    };
    assert_eq!(case.deny().reason, DenyReason::ReconcilePending);
}

#[test]
fn every_later_failure_yields_to_the_earliest_check() {
    // One case that fails checks 4, 5, 6, 7, 8, 9, 10 and 11 at once.
    let case = Case {
        intent: IntentSpec {
            qty: shares(0),
            limit_price: Some(won(71_450)),
            expected_position_revision: 999,
            ..IntentSpec::base()
        },
        broker: BrokerSnapshot::new(
            Quality::Healthy,
            false,
            false,
            InstrumentStatus::Halted,
            LOT,
            NOW_NS,
        )
        .expect("broker"),
        market: market_at(ESCALATE_TIER_NS, Quality::Missing, KillState::Clear),
        quote: Some(fresh_quote(Quality::Stale, NOW_NS - 10 * SEC_NS)),
        ..Case::base()
    };
    let deny = case.deny();
    assert_eq!(deny.reason, DenyReason::SessionClosed);
    assert_eq!(deny.reason.check(), Some(CheckId::SessionCapability));
}

#[test]
fn check_ids_are_the_thirteen_documented_checks_in_order() {
    assert_eq!(CHECK_COUNT, 13);
    assert_eq!(
        CheckId::ALL.map(CheckId::code),
        [
            "KILL",
            "ACCOUNT_TRUTH",
            "POSITION_TRUTH",
            "RECONCILE_STATE",
            "MODE_APPROVAL",
            "SESSION_CAPABILITY",
            "INSTRUMENT_STATUS",
            "MARKET_FRESHNESS",
            "QTY_POSITIVE",
            "TICK_LOT",
            "BUYING_POWER",
            "POSITION_REVISION",
            "QUOTE_FRESHNESS",
        ]
    );
}

#[test]
fn a_permit_carries_the_checks_it_stands_on() {
    assert_eq!(Case::base().permit().checks.len(), CHECK_COUNT);
}

// ───────────────────────────────── exhaustive DenyReason coverage

/// Every [`DenyReason`] variant, with a golden input set that produces it.
///
/// The array is the coverage contract: adding a variant without a case that
/// reaches it fails [`every_deny_reason_is_produced_by_a_golden`].
fn produced_reasons() -> Vec<DenyReason> {
    let from_case = |case: Case| case.deny().reason;
    vec![
        IntentSpec {
            intent_id: " ",
            ..IntentSpec::base()
        }
        .try_build()
        .expect_err("blank id")
        .reason,
        BrokerSnapshot::new(
            Quality::Healthy,
            true,
            true,
            InstrumentStatus::Tradable,
            0,
            NOW_NS,
        )
        .expect_err("lot 0")
        .reason,
        from_case(case_kill_engaged()),
        from_case(case_account_mismatch()),
        from_case(case_account_truth_degraded()),
        from_case(case_truth(Some(external_orphan()), IntentSpec::base())),
        from_case(case_truth(None, IntentSpec::base())),
        from_case(case_truth(
            Some(reconciling(ReconcileState::Recovering)),
            IntentSpec::base(),
        )),
        from_case(case_limited_live_without_approval()),
        from_case(case_session_closed()),
        from_case(case_order_capability_down()),
        from_case(case_instrument_status(InstrumentStatus::Halted)),
        from_case(case_instrument_status(InstrumentStatus::Unknown)),
        from_case(case_market_event_in_the_future()),
        from_case(case_market_quality_missing()),
        from_case(case_stale(ESCALATE_TIER_NS, IntentSpec::base())),
        from_case(case_qty(shares(0))),
        from_case(case_qty(shares(105))),
        from_case(case_limit_price(PreflightOrderKind::Limit, None)),
        from_case(case_limit_price(
            PreflightOrderKind::Market,
            Some(won(71_500)),
        )),
        from_case(case_limit_price(PreflightOrderKind::Limit, Some(won(0)))),
        from_case(case_limit_price(
            PreflightOrderKind::Limit,
            Some(won(71_450)),
        )),
        from_case(case_market_order(Side::Buy, None)),
        from_case(case_limit_price(
            PreflightOrderKind::Limit,
            Some(won(71_600)),
        )),
        from_case(Case {
            intent: IntentSpec {
                qty: shares(10),
                limit_price: Some(won(9_223_372_036_854_775_000)),
                ..IntentSpec::base()
            },
            ..Case::base()
        }),
        from_case(case_stale_position_revision()),
        from_case(case_quote(fresh_quote(
            Quality::Healthy,
            NOW_NS - QUOTE_TOLERANCE_NS - 1,
        ))),
        from_case(case_quote(fresh_quote(Quality::Degraded, NOW_NS))),
    ]
}

#[test]
fn every_deny_reason_is_produced_by_a_golden() {
    let produced = produced_reasons();
    for reason in DenyReason::ALL {
        assert!(
            produced.contains(&reason),
            "no golden produces {}",
            reason.code()
        );
    }
}

#[test]
fn every_deny_reason_maps_to_a_check_or_to_construction() {
    for reason in DenyReason::ALL {
        let expected_none = matches!(
            reason,
            DenyReason::MalformedIntent | DenyReason::MalformedSnapshot
        );
        assert_eq!(
            reason.check().is_none(),
            expected_none,
            "{} mapped wrongly",
            reason.code()
        );
    }
}
