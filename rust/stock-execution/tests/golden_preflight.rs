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
//! gates of `STRATEGY.md` §14 and IMP-40 §18, the protective `MARKET` `SELL`
//! that check 13 lets past an unusable quote, the determinism of the check
//! order, and — in [`every_deny_reason_is_produced_by_a_golden`] — every
//! variant of [`DenyReason`].

use stock_domain::exec_mode::ExecutionMode;
use stock_domain::instrument::InstrumentId;
use stock_domain::market::MarketId;
use stock_domain::numeric::{Money, Price, Qty};
use stock_domain::quality::Quality;
use stock_domain::reconcile::ReconcileState;
use stock_execution::LotId;
use stock_execution::preflight::{
    ApprovalEvidence, BrokerSnapshot, CHECK_COUNT, CapitalAccountSnapshot, CheckId, DenyReason,
    ENTRY_BLOCK_TIER_NS, ESCALATE_TIER_NS, InstrumentStatus, MarketState, PaperVenue,
    PaperVenueAuthority, PositionTruth, PreflightClock, PreflightDeny, PreflightIntent,
    PreflightOrderKind, PreflightPermit, PreflightQuote, PriceBand, Route, StaleThresholds,
    WARN_TIER_NS, Warn, preflight, preflight_with_paper,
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

fn lot_id(id: &str) -> LotId {
    LotId::new(id).expect("lot id")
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
    /// The lots the order trades; none unless a golden names them.
    lots: &'static [&'static str],
    /// The session's daily limits the order was planned under; none unless a
    /// golden states them.
    price_band: Option<PriceBand>,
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
            lots: &[],
            price_band: None,
        }
    }

    /// A new-risk `MARKET` buy of the fixture's 100 shares: what checks 8 and 13 still judge
    /// among buys (FIX-1021 §2-4 — a buy `LIMIT` rests at its own price and reads neither).
    fn market_buy() -> IntentSpec {
        IntentSpec {
            kind: PreflightOrderKind::Market,
            limit_price: None,
            ..IntentSpec::base()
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
        .map(|intent| {
            intent
                .with_lots(self.lots.iter().copied().map(lot_id))
                .with_price_band(self.price_band)
        })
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
    /// The paper-venue authority; `None` in every case that does not name one.
    paper: Option<PaperVenueAuthority>,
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
            paper: None,
            now_ns: NOW_NS,
        }
    }

    fn run(&self) -> Result<PreflightPermit, PreflightDeny> {
        preflight_with_paper(
            &self.intent.build(),
            &self.broker,
            &self.market,
            self.quote.as_ref(),
            &self.account,
            self.truth.as_ref(),
            &self.approval,
            self.paper.as_ref(),
            PreflightClock::new(self.now_ns),
        )
    }

    /// The same inputs through [`preflight`], which carries no paper authority.
    fn run_without_paper_entry(&self) -> Result<PreflightPermit, PreflightDeny> {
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

/// Complete live approval for the fixture account (`STAGE-BOUNDARIES.md` §9-2:
/// ON is per account).
fn full_approval() -> ApprovalEvidence {
    ApprovalEvidence::new(true, true, Some("owner")).for_account(ACCOUNT_ID)
}

/// The fixture account declared live (`enable_trading`) with its ON off or
/// unreadable (`confirm_live` false), and whether execd's book holds a lot a
/// live order filled in the fixture pair.
fn live_off(live_holding: bool) -> ApprovalEvidence {
    ApprovalEvidence::new(true, false, None)
        .for_account(ACCOUNT_ID)
        .with_live_holding(live_holding)
}

/// A complete KIS paper authority for the fixture account.
fn paper_authority() -> PaperVenueAuthority {
    PaperVenueAuthority::new(PaperVenue::KisPaper, ACCOUNT_ID, true, Some("owner"))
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

fn case_account_truth_stale() -> Case {
    case_account_truth(Quality::Stale)
}

fn case_account_truth(quality: Quality) -> Case {
    Case {
        broker: BrokerSnapshot::new(quality, true, true, InstrumentStatus::Tradable, LOT, NOW_NS)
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

fn case_paper_without_authority() -> Case {
    Case {
        intent: IntentSpec {
            execution_mode: ExecutionMode::Paper,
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

/// Check 8 judges a discretionary exit (and a market buy); a resting buy `LIMIT` it does not
/// (FIX-1021 §2-4, [`a_resting_buy_limit_reads_neither_the_market_nor_the_quote`]).
fn case_market_quality_missing() -> Case {
    Case {
        intent: IntentSpec::sell(Purpose::Exit),
        market: market_at(SEC_NS, Quality::Missing, KillState::Clear),
        ..Case::base()
    }
}

fn case_market_event_in_the_future() -> Case {
    Case {
        intent: IntentSpec::sell(Purpose::Exit),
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

/// Check 13 judges a discretionary limit exit's quote; a resting buy `LIMIT`'s it does not.
fn case_quote(quote: PreflightQuote) -> Case {
    Case {
        intent: IntentSpec::sell(Purpose::Exit),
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

/// FIX-1025 D2: broker reads that are not fresh stop new risk only.
#[test]
fn account_truth_that_is_not_healthy_denies_new_risk() {
    let deny = case_account_truth_stale().deny();
    assert_eq!(deny.reason, DenyReason::BrokerReadStale);
    assert_eq!(deny.reason.code(), "BROKER_READ_STALE");
    assert_eq!(deny.reason.check(), Some(CheckId::AccountTruth));
}

/// FIX-1025 (lead decision 4): a `DEGRADED` account truth is a venue condition other than
/// its reads (Toss: the order channel down, a channel gap, a venue fault) — new risk passes,
/// the permit shows it `BROKER_ACCOUNT_DEGRADED`; a sell carries it too.
#[test]
fn a_degraded_account_truth_is_shown_not_a_refusal() {
    let buy = case_account_truth(Quality::Degraded).permit();
    assert_eq!(
        buy.warnings,
        vec![stock_execution::preflight::Warn::AccountTruthDegraded]
    );
    assert_eq!(
        stock_execution::preflight::Warn::AccountTruthDegraded.code(),
        "BROKER_ACCOUNT_DEGRADED"
    );
    let exit = Case {
        intent: IntentSpec::sell(Purpose::ProtectiveExit),
        ..case_account_truth(Quality::Degraded)
    };
    assert_eq!(
        exit.permit().warnings,
        vec![stock_execution::preflight::Warn::AccountTruthDegraded]
    );
}

#[test]
fn account_truth_not_healthy_passes_the_protective_exit_with_its_warning() {
    let case = Case {
        intent: IntentSpec::sell(Purpose::ProtectiveExit),
        ..case_account_truth_stale()
    };
    assert_eq!(
        case.permit().warnings,
        vec![stock_execution::preflight::Warn::ProtectiveOverride]
    );
}

#[test]
fn account_truth_not_healthy_passes_every_sell() {
    // A discretionary EXIT and a planned REDUCE reduce risk: stale broker reads
    // stop new entries, never a sell (FIX-1025 D2).
    for purpose in [Purpose::Exit, Purpose::Reduce] {
        let case = Case {
            intent: IntentSpec::sell(purpose),
            ..case_account_truth_stale()
        };
        assert!(case.permit().warnings.is_empty(), "{}", purpose.code());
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

/// FIX-1021 A2: broker truth past its age (`stock_features::truth_admits_new_risk`: `MATCHED`
/// within five minutes) or none on record is said as such — `TRUTH_STALE` at check 4, never an
/// ownership block — and refuses every order but the protection fallback; a state that holds
/// (`DIVERGED_UNKNOWN`) is named first.
#[test]
fn stale_broker_truth_denies_all_but_the_protective_fallback() {
    let stale = bot_owned().stale();
    let deny = case_truth(Some(stale), IntentSpec::base()).deny();
    assert_eq!(deny.reason, DenyReason::TruthStale);
    assert_eq!(deny.reason.check(), Some(CheckId::ReconcileState));
    assert!(!deny.escalate);
    assert_eq!(
        case_truth(Some(stale), IntentSpec::sell(Purpose::Exit))
            .deny()
            .reason,
        DenyReason::TruthStale
    );
    assert_eq!(
        case_truth(Some(stale), IntentSpec::sell(Purpose::ProtectiveExit))
            .permit()
            .warnings,
        vec![Warn::ProtectiveOverride]
    );
    assert_eq!(
        case_truth(
            Some(stale.with_reconcile(ReconcileState::DivergedUnknown)),
            IntentSpec::base()
        )
        .deny()
        .reason,
        DenyReason::ReconcilePending
    );
    assert!(stale.with_reconcile(ReconcileState::Matched).is_stale());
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
        ApprovalEvidence::new(false, true, Some("owner")).for_account(ACCOUNT_ID),
        ApprovalEvidence::new(true, false, Some("owner")).for_account(ACCOUNT_ID),
        // Unscoped, as before evidence named its account: still refused.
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

/// ON is per account: complete evidence that names no account, or another
/// account, is no approval for this one — live refused WITHOUT approval
/// evidence for the intent's own account.
#[test]
fn live_approval_of_no_account_or_another_account_is_refused() {
    for (why, approval) in [
        ("unscoped", ApprovalEvidence::new(true, true, Some("owner"))),
        (
            "another account",
            ApprovalEvidence::new(true, true, Some("owner")).for_account("ACC-KR-2"),
        ),
        (
            "the account label padded",
            ApprovalEvidence::new(true, true, Some("owner")).for_account(&format!(" {ACCOUNT_ID}")),
        ),
        (
            "a blank account",
            ApprovalEvidence::new(true, true, Some("owner")).for_account("  "),
        ),
    ] {
        for mode in [ExecutionMode::LimitedLive, ExecutionMode::ProductionLive] {
            let case = Case {
                intent: IntentSpec {
                    execution_mode: mode,
                    ..IntentSpec::base()
                },
                approval: approval.clone(),
                ..Case::base()
            };
            let deny = case.deny();
            assert_eq!(
                deny.reason,
                DenyReason::ApprovalMissing,
                "{why} {}",
                mode.code()
            );
            assert_eq!(deny.reason.check(), Some(CheckId::ModeApproval));
        }
    }
}

/// OFF (or an ON that cannot be read) stops new risk and never the protection
/// of a held lot (`AGENTS.md` §2): on a declared live account whose book holds
/// a live-filled lot of the pair, an order that adds no risk is routed to the
/// broker carrying `LIVE_APPROVAL_RISK_REDUCING_ONLY`.
#[test]
fn a_live_sell_of_a_held_lot_passes_while_the_account_is_off() {
    for purpose in [Purpose::ProtectiveExit, Purpose::Exit, Purpose::Reduce] {
        let case = Case {
            intent: IntentSpec {
                execution_mode: ExecutionMode::LimitedLive,
                ..IntentSpec::sell(purpose)
            },
            approval: live_off(true),
            ..Case::base()
        };
        let permit = case.permit();
        assert_eq!(permit.route, Route::Broker, "{}", purpose.code());
        assert!(
            permit
                .warnings
                .contains(&Warn::LiveApprovalRiskReducingOnly),
            "{:?}",
            permit.warnings
        );
        assert_eq!(permit.checks, CheckId::ALL);
    }
}

/// Safety audit MED: the carve-out reaches only what the book holds open — a
/// sell of at most the open quantity passes while OFF, one beyond it (a short:
/// new risk) is refused, and a pair bought and sold out is not held.
#[test]
fn the_held_lot_carve_out_stops_at_the_open_quantity() {
    let off = |open: i64| {
        ApprovalEvidence::new(true, false, None)
            .for_account(ACCOUNT_ID)
            .with_live_open_qty(shares(open))
    };
    let sell = |qty: i64| IntentSpec {
        execution_mode: ExecutionMode::LimitedLive,
        qty: shares(qty),
        ..IntentSpec::sell(Purpose::ProtectiveExit)
    };
    let permit = Case {
        intent: sell(100),
        approval: off(100),
        ..Case::base()
    }
    .permit();
    assert_eq!(permit.route, Route::Broker);
    assert!(
        permit
            .warnings
            .contains(&Warn::LiveApprovalRiskReducingOnly)
    );
    let over = Case {
        intent: sell(100),
        approval: off(60),
        ..Case::base()
    };
    assert_eq!(
        over.deny().reason,
        DenyReason::ApprovalMissing,
        "beyond the open lot"
    );
    let sold_out = Case {
        intent: sell(100),
        approval: off(0),
        ..Case::base()
    };
    assert!(!off(0).live_holding(), "bought and sold out is not held");
    assert_eq!(sold_out.deny().reason, DenyReason::ApprovalMissing);
}

/// The carve-out is narrow: new risk is refused while OFF even on a held lot,
/// a sell is refused when the book holds no live-filled lot of the pair, and an
/// account that is not a declared live account refuses even a held lot's sell.
#[test]
fn live_refused_without_approval_beyond_the_held_lot_carve_out() {
    let cases = [
        (
            "new risk on a held lot, OFF",
            IntentSpec {
                execution_mode: ExecutionMode::LimitedLive,
                ..IntentSpec::base()
            },
            live_off(true),
        ),
        (
            "a sell with no live-filled lot, OFF",
            IntentSpec {
                execution_mode: ExecutionMode::LimitedLive,
                ..IntentSpec::sell(Purpose::ProtectiveExit)
            },
            live_off(false),
        ),
        (
            "a held lot's sell on an undeclared account",
            IntentSpec {
                execution_mode: ExecutionMode::LimitedLive,
                ..IntentSpec::sell(Purpose::ProtectiveExit)
            },
            ApprovalEvidence::new(false, false, None)
                .for_account(ACCOUNT_ID)
                .with_live_holding(true),
        ),
        (
            "a held lot's sell on another account's evidence",
            IntentSpec {
                execution_mode: ExecutionMode::ProductionLive,
                ..IntentSpec::sell(Purpose::ProtectiveExit)
            },
            ApprovalEvidence::new(true, false, None)
                .for_account("ACC-KR-2")
                .with_live_holding(true),
        ),
    ];
    for (why, intent, approval) in cases {
        let case = Case {
            intent,
            approval,
            ..Case::base()
        };
        assert_eq!(case.deny().reason, DenyReason::ApprovalMissing, "{why}");
    }
}

/// With complete evidence for its account a live order needs no carve-out:
/// no warning, whatever the book holds.
#[test]
fn a_live_sell_with_the_account_on_carries_no_carve_out_warning() {
    let case = Case {
        intent: IntentSpec {
            execution_mode: ExecutionMode::LimitedLive,
            ..IntentSpec::sell(Purpose::ProtectiveExit)
        },
        approval: full_approval().with_live_holding(true),
        ..Case::base()
    };
    let permit = case.permit();
    assert_eq!(permit.route, Route::Broker);
    assert!(
        !permit
            .warnings
            .contains(&Warn::LiveApprovalRiskReducingOnly),
        "{:?}",
        permit.warnings
    );
}

/// A venue takes the modes of its kind only: the paper venue `PAPER`, the live
/// venue the two real-money modes, and nothing takes a counterfactual mode.
#[test]
fn a_broker_venue_takes_only_its_own_modes() {
    use stock_execution::preflight::BrokerVenue;
    assert_eq!(
        BrokerVenue::ALL.map(BrokerVenue::code),
        ["KIS_PAPER", "TOSS"]
    );
    for mode in ExecutionMode::ALL {
        assert_eq!(
            BrokerVenue::KisPaper.takes(mode),
            mode == ExecutionMode::Paper,
            "{}",
            mode.code()
        );
        assert_eq!(
            BrokerVenue::Toss.takes(mode),
            mode.is_real_money(),
            "{}",
            mode.code()
        );
    }
    assert!(BrokerVenue::Toss.is_live() && !BrokerVenue::Toss.is_paper());
    assert!(BrokerVenue::KisPaper.is_paper() && !BrokerVenue::KisPaper.is_live());
}

// ─────────────────────── check 5 — PAPER × paper venue authority

#[test]
fn paper_with_its_authority_is_a_broker_permit() {
    let case = Case {
        paper: Some(paper_authority()),
        ..case_paper_without_authority()
    };
    let permit = case.permit();
    assert_eq!(permit.route, Route::Broker);
    assert!(permit.warnings.is_empty(), "{:?}", permit.warnings);
    assert_eq!(permit.checks, CheckId::ALL);
}

#[test]
fn paper_without_an_authority_is_denied() {
    let deny = case_paper_without_authority().deny();
    assert_eq!(deny.reason, DenyReason::PaperAuthorityMissing);
    assert_eq!(deny.reason.check(), Some(CheckId::ModeApproval));
    assert!(!deny.escalate);
}

/// The live lock does not open the paper venue: complete `ENABLE_TRADING` ∧
/// `CONFIRM_LIVE_TRADING` ∧ approver evidence is not a paper authority.
#[test]
fn live_approval_does_not_authorize_paper() {
    let case = Case {
        approval: full_approval(),
        ..case_paper_without_authority()
    };
    assert_eq!(case.deny().reason, DenyReason::PaperAuthorityMissing);
}

/// And the paper authority does not open the live lock: under a live mode it is
/// not read at all, so a live intent with only a paper authority is refused as
/// any live intent without approval is.
#[test]
fn paper_authority_does_not_authorize_live() {
    for mode in [ExecutionMode::LimitedLive, ExecutionMode::ProductionLive] {
        let case = Case {
            intent: IntentSpec {
                execution_mode: mode,
                ..IntentSpec::base()
            },
            paper: Some(paper_authority()),
            ..Case::base()
        };
        assert_eq!(
            case.deny().reason,
            DenyReason::ApprovalMissing,
            "{}",
            mode.code()
        );
    }
    // Live with full live approval is unchanged by a paper authority beside it.
    let case = Case {
        intent: IntentSpec {
            execution_mode: ExecutionMode::LimitedLive,
            ..IntentSpec::base()
        },
        approval: full_approval(),
        paper: Some(paper_authority()),
        ..Case::base()
    };
    assert_eq!(case.permit().route, Route::Broker);
}

#[test]
fn an_incomplete_paper_authority_is_no_authority() {
    for (why, authority) in [
        (
            "submit switch off",
            PaperVenueAuthority::new(PaperVenue::KisPaper, ACCOUNT_ID, false, Some("owner")),
        ),
        (
            "no approver",
            PaperVenueAuthority::new(PaperVenue::KisPaper, ACCOUNT_ID, true, None),
        ),
        (
            "blank approver",
            PaperVenueAuthority::new(PaperVenue::KisPaper, ACCOUNT_ID, true, Some("  ")),
        ),
        (
            "another account",
            PaperVenueAuthority::new(PaperVenue::KisPaper, "ACC-KR-2", true, Some("owner")),
        ),
        (
            "a live venue",
            PaperVenueAuthority::new(PaperVenue::Toss, ACCOUNT_ID, true, Some("owner")),
        ),
        (
            "the account label padded",
            PaperVenueAuthority::new(
                PaperVenue::KisPaper,
                &format!(" {ACCOUNT_ID}"),
                true,
                Some("owner"),
            ),
        ),
    ] {
        let case = Case {
            paper: Some(authority),
            ..case_paper_without_authority()
        };
        assert_eq!(
            case.deny().reason,
            DenyReason::PaperAuthorityMissing,
            "{why}"
        );
    }
}

/// A paper authority never promotes a non-submitting mode to the broker.
#[test]
fn non_submitting_modes_stay_shadow_with_a_paper_authority() {
    for mode in [
        ExecutionMode::Replay,
        ExecutionMode::Shadow,
        ExecutionMode::LiveDryRun,
    ] {
        let case = Case {
            intent: IntentSpec {
                execution_mode: mode,
                ..IntentSpec::base()
            },
            approval: full_approval(),
            paper: Some(paper_authority()),
            ..Case::base()
        };
        assert_eq!(case.permit().route, Route::Shadow, "{}", mode.code());
    }
}

/// [`preflight`] — the entry point every existing caller uses — carries no
/// paper authority, so a `PAPER` intent can never reach the broker through a
/// caller that was not taught the paper venue. Every other mode decides there
/// exactly as through [`preflight_with_paper`].
#[test]
fn the_entry_point_without_paper_refuses_paper() {
    let case = Case {
        approval: full_approval(),
        paper: Some(paper_authority()),
        ..case_paper_without_authority()
    };
    assert_eq!(
        case.run_without_paper_entry().expect_err("deny").reason,
        DenyReason::PaperAuthorityMissing
    );
    for mode in ExecutionMode::ALL {
        if mode == ExecutionMode::Paper {
            continue;
        }
        for approval in [ApprovalEvidence::none(), full_approval()] {
            let case = Case {
                intent: IntentSpec {
                    execution_mode: mode,
                    ..IntentSpec::base()
                },
                approval,
                ..Case::base()
            };
            assert_eq!(
                case.run_without_paper_entry(),
                case.run(),
                "{}",
                mode.code()
            );
        }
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
        intent: IntentSpec::sell(Purpose::Exit),
        market: market_at(SEC_NS, Quality::Degraded, KillState::Clear),
        ..Case::base()
    };
    assert_eq!(
        case.permit().warnings,
        vec![stock_execution::preflight::Warn::MarketQualityDegraded]
    );
}

/// The fixture with the instrument's market lane `STALE` (a late VI read, 2026-11-02 138040)
/// and the order `intent`; quote fresh and healthy, last market event one second old.
fn case_stale_lane(intent: IntentSpec) -> Case {
    Case {
        intent,
        market: market_at(SEC_NS, Quality::Stale, KillState::Clear),
        ..Case::base()
    }
}

/// A `STALE` lane stops what adds risk and passes what only reduces a holding, warned: the
/// buy is refused `MARKET_QUALITY_NOT_HEALTHY` as before, while the take-profit (a planned
/// `REDUCE`, `LIMIT` and `MARKET`) and the discretionary exit go carrying
/// `EXEC_MARKET_STALE_RISK_REDUCING_ONLY`; the protective exit keeps its own override.
#[test]
fn a_stale_lane_refuses_a_buy_and_passes_a_sell_that_only_reduces() {
    let buy = case_stale_lane(IntentSpec::market_buy()).deny();
    assert_eq!(buy.reason, DenyReason::MarketQualityNotHealthy);
    assert_eq!(buy.reason.check(), Some(CheckId::MarketFreshness));
    assert!(buy.detail.contains("STALE"), "{}", buy.detail);
    assert!(!buy.escalate);

    for intent in [
        IntentSpec::sell(Purpose::Reduce),
        IntentSpec {
            kind: PreflightOrderKind::Market,
            limit_price: None,
            ..IntentSpec::sell(Purpose::Reduce)
        },
        IntentSpec::sell(Purpose::Exit),
    ] {
        let permit = case_stale_lane(intent).permit();
        assert_eq!(permit.warnings, vec![Warn::MarketStaleRiskReducingOnly]);
        assert_eq!(permit.route, Route::Shadow);
    }
    assert_eq!(
        case_stale_lane(IntentSpec::sell(Purpose::ProtectiveExit))
            .permit()
            .warnings,
        vec![Warn::ProtectiveOverride]
    );
}

/// The carve-out is the reduce-only sell's on a `STALE` lane and nothing more: a sell larger
/// than the open quantity the evidence states is refused as before, `MISSING` still refuses
/// a reduce, the §17 age tiers still judge the order, and check 13 still wants its quote
/// fresh and healthy — nothing stale is taken as fresh.
#[test]
fn a_stale_lane_passes_no_more_than_a_reduce_only_sell() {
    let open = |raw: i64| ApprovalEvidence::none().with_live_open_qty(shares(raw));
    let beyond = Case {
        approval: open(90),
        ..case_stale_lane(IntentSpec::sell(Purpose::Reduce))
    };
    assert_eq!(beyond.deny().reason, DenyReason::MarketQualityNotHealthy);
    let within = Case {
        approval: open(100),
        ..case_stale_lane(IntentSpec::sell(Purpose::Reduce))
    };
    assert_eq!(
        within.permit().warnings,
        vec![Warn::MarketStaleRiskReducingOnly]
    );

    let missing = Case {
        market: market_at(SEC_NS, Quality::Missing, KillState::Clear),
        ..case_stale_lane(IntentSpec::sell(Purpose::Reduce))
    };
    assert_eq!(missing.deny().reason, DenyReason::MarketQualityNotHealthy);

    let escalated = Case {
        market: market_at(ESCALATE_TIER_NS, Quality::Stale, KillState::Clear),
        ..case_stale_lane(IntentSpec::sell(Purpose::Exit))
    };
    let deny = escalated.deny();
    assert_eq!(deny.reason, DenyReason::MarketStale);
    assert!(deny.escalate);
    let warned = Case {
        market: market_at(ENTRY_BLOCK_TIER_NS, Quality::Stale, KillState::Clear),
        ..case_stale_lane(IntentSpec::sell(Purpose::Reduce))
    };
    assert_eq!(
        warned.permit().warnings,
        vec![Warn::MarketStaleRiskReducingOnly, Warn::StaleWarn]
    );

    let market_sell = IntentSpec {
        kind: PreflightOrderKind::Market,
        limit_price: None,
        ..IntentSpec::sell(Purpose::Exit)
    };
    let old_quote = Case {
        quote: Some(fresh_quote(
            Quality::Healthy,
            NOW_NS - QUOTE_TOLERANCE_NS - 1,
        )),
        ..case_stale_lane(market_sell.clone())
    };
    assert_eq!(old_quote.deny().reason, DenyReason::QuoteStale);
    let stale_quote = Case {
        quote: Some(fresh_quote(Quality::Stale, NOW_NS - SEC_NS / 2)),
        ..case_stale_lane(market_sell.clone())
    };
    assert_eq!(
        stale_quote.deny().reason,
        DenyReason::QuoteQualityNotHealthy
    );
    let no_quote = Case {
        quote: None,
        ..case_stale_lane(market_sell)
    };
    assert_eq!(no_quote.deny().reason, DenyReason::QuoteRequired);
}

#[test]
fn a_market_event_after_now_is_a_clock_order_violation() {
    let deny = case_market_event_in_the_future().deny();
    assert_eq!(deny.reason, DenyReason::ClockOrderViolation);
}

#[test]
fn below_the_warn_tier_is_silent() {
    let case = case_stale(WARN_TIER_NS - 1, IntentSpec::market_buy());
    assert!(case.permit().warnings.is_empty());
}

#[test]
fn exactly_at_the_warn_tier_warns() {
    let case = case_stale(WARN_TIER_NS, IntentSpec::market_buy());
    assert_eq!(
        case.permit().warnings,
        vec![stock_execution::preflight::Warn::StaleWarn]
    );
}

#[test]
fn exactly_at_the_entry_block_tier_denies_new_risk() {
    let deny = case_stale(ENTRY_BLOCK_TIER_NS, IntentSpec::market_buy()).deny();
    assert_eq!(deny.reason, DenyReason::MarketStale);
    assert!(!deny.escalate, "the 15m tier does not page an operator");
}

#[test]
fn one_nanosecond_below_the_entry_block_tier_still_permits_new_risk() {
    let case = case_stale(ENTRY_BLOCK_TIER_NS - 1, IntentSpec::market_buy());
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

#[test]
fn the_protective_override_is_recorded_once_across_checks_2_and_8() {
    // Check 2 (account truth not HEALTHY) and check 8 (market quality
    // MISSING) each let a protective exit past; the permit names it once.
    let case = Case {
        intent: IntentSpec::sell(Purpose::ProtectiveExit),
        market: market_at(SEC_NS, Quality::Missing, KillState::Clear),
        ..case_account_truth_stale()
    };
    assert_eq!(case.permit().warnings, vec![Warn::ProtectiveOverride]);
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

// ───────── check 10 — the session's daily price limits (review D-5)

fn band(lower: i64, upper: i64) -> Option<PriceBand> {
    Some(PriceBand {
        lower: won(lower),
        upper: won(upper),
    })
}

/// A take-profit `LIMIT` sell at 71,500 on a day whose 하한가 is 72,000.
fn case_sell_below_the_lower_limit(purpose: Purpose) -> Case {
    Case {
        intent: IntentSpec {
            price_band: band(72_000, 93_600),
            ..IntentSpec::sell(purpose)
        },
        ..Case::base()
    }
}

#[test]
fn a_limit_outside_the_daily_limits_is_refused() {
    let deny = case_sell_below_the_lower_limit(Purpose::Reduce).deny();
    assert_eq!(deny.reason, DenyReason::PriceOutsideDailyLimit);
    assert_eq!(deny.reason.check(), Some(CheckId::TickLot));
    assert!(deny.detail.contains("71500"), "{}", deny.detail);
    // A buy above the 상한가.
    let above = Case {
        intent: IntentSpec {
            price_band: band(38_500, 71_400),
            ..IntentSpec::base()
        },
        ..Case::base()
    };
    assert_eq!(above.deny().reason, DenyReason::PriceOutsideDailyLimit);
}

#[test]
fn a_limit_on_either_daily_limit_passes() {
    for limits in [band(71_500, 92_900), band(50_100, 71_500)] {
        let case = Case {
            intent: IntentSpec {
                price_band: limits,
                ..IntentSpec::base()
            },
            ..Case::base()
        };
        assert!(case.run().is_ok(), "{limits:?}");
    }
}

/// D-5-BAND condition 2 (lead 46): the protection fallback and a person's
/// protective command are never refused for the band — a protective `LIMIT`
/// outside it, and a `MARKET` exit, which has no price to test.
#[test]
fn a_protective_exit_is_never_refused_for_the_daily_limits() {
    assert!(
        case_sell_below_the_lower_limit(Purpose::ProtectiveExit)
            .run()
            .is_ok()
    );
    let market = Case {
        intent: IntentSpec {
            kind: PreflightOrderKind::Market,
            limit_price: None,
            price_band: band(72_000, 93_600),
            ..IntentSpec::sell(Purpose::ProtectiveExit)
        },
        ..Case::base()
    };
    assert!(market.run().is_ok());
}

/// D-5-BAND condition 1: no band — not known, or not fixed — refuses
/// nothing; neither does a band on another scale than the price.
#[test]
fn without_a_band_on_its_scale_nothing_is_refused_for_it() {
    assert!(
        case_limit_price(PreflightOrderKind::Limit, Some(won(71_500)))
            .run()
            .is_ok()
    );
    let other_scale = Case {
        intent: IntentSpec {
            price_band: Some(PriceBand {
                lower: Price::new(7_200_000, 2).expect("price"),
                upper: Price::new(9_360_000, 2).expect("price"),
            }),
            ..IntentSpec::sell(Purpose::Reduce)
        },
        ..Case::base()
    };
    assert!(other_scale.run().is_ok());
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

// ─────────────────────────────── check 12 — the revision of the lot traded

/// A snapshot from a producer that keeps a book per lot (the Shadow venue):
/// `0` account-wide — a lot with no fill — and each listed lot at the number
/// of fills applied to it.
fn lot_book(lots: &[(&str, u64)]) -> CapitalAccountSnapshot {
    CapitalAccountSnapshot::new(
        ACCOUNT_ID,
        MarketId::Kr,
        money(10_000_000),
        money(2_850_000),
        3,
        0,
    )
    .expect("account")
    .with_lot_revisions(
        lots.iter()
            .map(|(lot, revision)| (lot_id(lot), *revision))
            .collect(),
    )
}

fn case_lots(intent: IntentSpec, lots: &[(&str, u64)]) -> Case {
    Case {
        intent,
        account: lot_book(lots),
        ..Case::base()
    }
}

/// A discretionary exit of `LOT-HELD`, decided at revision `expected`.
fn exit_of_held(expected: u64) -> IntentSpec {
    IntentSpec {
        lots: &["LOT-HELD"],
        expected_position_revision: expected,
        ..IntentSpec::sell(Purpose::Exit)
    }
}

/// A planner entry opens a lot no fill has touched: it is decided at `0` and
/// the book, which lists only lots with fills, answers `0` for it — whatever
/// the account's other lots are at. One revision more is refused.
#[test]
fn a_planned_entry_on_a_new_lot_passes_at_revision_zero() {
    let entry = |expected: u64| IntentSpec {
        lots: &["LOT-NEW"],
        expected_position_revision: expected,
        ..IntentSpec::base()
    };
    let permit = case_lots(entry(0), &[("LOT-HELD", 3)]).permit();
    assert!(permit.warnings.is_empty(), "{:?}", permit.warnings);

    let deny = case_lots(entry(1), &[("LOT-HELD", 3)]).deny();
    assert_eq!(deny.reason, DenyReason::StalePositionRevision);
    assert_eq!(
        deny.detail,
        "intent expected position revision 1, lot LOT-NEW is at 0"
    );
}

/// A managed exit is decided on the revision its lot was at, and passes while
/// the lot is still there.
#[test]
fn a_managed_exit_passes_at_its_lots_revision() {
    let permit = case_lots(exit_of_held(3), &[("LOT-HELD", 3)]).permit();
    assert!(permit.warnings.is_empty(), "{:?}", permit.warnings);
}

/// A fill on the lot between the decision and the submit moves it to the
/// next revision, and the exit decided before it is refused.
#[test]
fn a_fill_between_decision_and_submit_denies_the_exit() {
    let deny = case_lots(exit_of_held(3), &[("LOT-HELD", 4)]).deny();
    assert_eq!(deny.reason, DenyReason::StalePositionRevision);
    assert_eq!(deny.reason.check(), Some(CheckId::PositionRevision));
    assert_eq!(
        deny.detail,
        "intent expected position revision 3, lot LOT-HELD is at 4"
    );
}

/// The position is the lot, not the account: a fill on another lot, and the
/// account-wide figure, leave this lot's exit alone.
#[test]
fn a_fill_on_another_lot_leaves_this_lots_exit_alone() {
    case_lots(exit_of_held(3), &[("LOT-HELD", 3), ("LOT-OTHER", 9)]).permit();

    let case = Case {
        account: Case::base()
            .account
            .with_lot_revisions([(lot_id("LOT-HELD"), 3)].into_iter().collect()),
        intent: exit_of_held(3),
        ..Case::base()
    };
    assert_eq!(case.account.position_revision(), 7);
    case.permit();
}

/// An intent that trades several lots needs every one of them at the revision
/// it expected; the first that moved, in id order, is the one reported. The
/// lots are held once each, in id order, however they were stated.
#[test]
fn an_intent_naming_several_lots_needs_every_one_at_the_expected_revision() {
    let both = IntentSpec {
        lots: &["LOT-B", "LOT-A", "LOT-B"],
        expected_position_revision: 3,
        ..IntentSpec::sell(Purpose::Exit)
    };
    assert_eq!(both.build().lots(), &[lot_id("LOT-A"), lot_id("LOT-B")]);
    case_lots(both.clone(), &[("LOT-A", 3), ("LOT-B", 3)]).permit();

    let deny = case_lots(both, &[("LOT-A", 3), ("LOT-B", 4)]).deny();
    assert_eq!(deny.reason, DenyReason::StalePositionRevision);
    assert_eq!(
        deny.detail,
        "intent expected position revision 3, lot LOT-B is at 4"
    );
}

/// A producer without a per-lot book lists no lot, and every lot is then at
/// its account-wide revision — exactly the comparison an intent that names no
/// lot gets.
#[test]
fn a_lot_the_snapshot_does_not_list_is_at_the_account_wide_revision() {
    let named = |expected: u64| Case {
        intent: IntentSpec {
            lots: &["LOT-X"],
            expected_position_revision: expected,
            ..IntentSpec::base()
        },
        ..Case::base()
    };
    assert_eq!(Case::base().account.position_revision(), 7);
    assert_eq!(
        Case::base().account.position_revision_of(&lot_id("LOT-X")),
        7
    );
    named(7).permit();
    let deny = named(6).deny();
    assert_eq!(deny.reason, DenyReason::StalePositionRevision);
    assert_eq!(
        deny.detail,
        "intent expected position revision 6, lot LOT-X is at 7"
    );
    // The unnamed comparison, for the record.
    assert_eq!(
        case_stale_position_revision().deny().detail,
        "intent expected position revision 6, account is at 7"
    );
}

// ──────────────── FIX-1021 §2-4 — a resting buy LIMIT (an entry placed ahead, a planned add)

/// A buy `LIMIT` rests at its own price and fills only at or under it: checks 8 and 13 do not
/// judge it — not a market event 30 minutes old (yesterday's close before the pre-open), not an
/// unusable market quality, not a clock gone ahead on the market, not a quote absent, past its
/// tolerance, unhealthy or from the future. A `MARKET` buy is still held to both.
#[test]
fn a_resting_buy_limit_reads_neither_the_market_nor_the_quote() {
    for market in [
        market_at(ESCALATE_TIER_NS * 40, Quality::Healthy, KillState::Clear),
        market_at(SEC_NS, Quality::Missing, KillState::Clear),
        market_at(-SEC_NS, Quality::Healthy, KillState::Clear),
    ] {
        for quote in [
            None,
            Some(fresh_quote(Quality::Healthy, NOW_NS - QUOTE_TOLERANCE_NS - 1)),
            Some(fresh_quote(Quality::Degraded, NOW_NS)),
            Some(fresh_quote(Quality::Healthy, NOW_NS + 1)),
        ] {
            let permit = Case {
                market,
                quote,
                ..Case::base()
            }
            .permit();
            assert!(permit.warnings.is_empty(), "{:?}", permit.warnings);
            assert_eq!(permit.checks, CheckId::ALL);
        }
    }
    assert_eq!(
        case_stale(ESCALATE_TIER_NS, IntentSpec::market_buy())
            .deny()
            .reason,
        DenyReason::MarketStale
    );
    assert_eq!(
        Case {
            intent: IntentSpec::market_buy(),
            quote: Some(fresh_quote(Quality::Degraded, NOW_NS)),
            ..Case::base()
        }
        .deny()
        .reason,
        DenyReason::QuoteQualityNotHealthy
    );
}

/// What a resting buy `LIMIT` keeps (FIX-1021 §2-4, the order's safety set): the kill, the
/// account's truth, broker truth's state and age, the mode, the session, a halt, the grids, the
/// cash and the revision — each still refuses it on a stale market and no quote.
#[test]
fn a_resting_buy_limit_keeps_every_safety_check() {
    let stale = |case: Case| Case {
        market: MarketState::new(
            case.market.quality(),
            NOW_NS - ESCALATE_TIER_NS * 40,
            case.market.kill(),
            tiers(),
        ),
        quote: None,
        ..case
    };
    for (case, reason) in [
        (case_kill_engaged(), DenyReason::KillEngaged),
        (case_account_truth_stale(), DenyReason::BrokerReadStale),
        (
            case_truth(
                Some(reconciling(ReconcileState::DivergedUnknown)),
                IntentSpec::base(),
            ),
            DenyReason::ReconcilePending,
        ),
        (
            case_truth(Some(bot_owned().stale()), IntentSpec::base()),
            DenyReason::TruthStale,
        ),
        (case_paper_without_authority(), DenyReason::PaperAuthorityMissing),
        (case_session_closed(), DenyReason::SessionClosed),
        (
            case_instrument_status(InstrumentStatus::Halted),
            DenyReason::InstrumentHalted,
        ),
        (
            case_limit_price(PreflightOrderKind::Limit, Some(won(71_450))),
            DenyReason::PriceNotTickAligned,
        ),
        (
            case_limit_price(PreflightOrderKind::Limit, Some(won(71_600))),
            DenyReason::InsufficientBuyingPower,
        ),
        (case_stale_position_revision(), DenyReason::StalePositionRevision),
    ] {
        assert_eq!(stale(case).deny().reason, reason, "{}", reason.code());
    }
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

// ───── check 13 — the protective MARKET SELL (IMP-40 §17, `STRATEGY.md` §8)
//
// A stop must not wait for the quote feed. A `PROTECTIVE_EXIT` sent as a
// `MARKET` `SELL` passes an absent, old or unhealthy quote and names what it
// passed — and so does one sent as a `LIMIT` (lead T2 decision 2026-10-18, a
// person's protective sell being a limit order since T2.6); the same quote
// still refuses a discretionary `EXIT`, a planned `REDUCE` (a take-profit) and
// every `BUY` with the reasons above, of either order type.
//
// The provider labels book conditions (`stock_provider::quote::QuoteQuality`:
// NORMAL / LOCKED / CROSSED / ONE_SIDED / EMPTY / STALE); the gate sees only
// what an adapter can build a `PreflightQuote` from. A crossed book and an
// empty book cannot be built at all, so the only form in which either can
// reach the gate is no quote. A locked book can be built, and reaches the gate
// as whatever `Quality` its adapter folds `LOCKED` into — every non-`HEALTHY`
// fold is exercised below.

/// A `MARKET` sell of the fixture's 100 shares for `purpose`.
fn market_sell(purpose: Purpose) -> IntentSpec {
    IntentSpec {
        kind: PreflightOrderKind::Market,
        limit_price: None,
        ..IntentSpec::sell(purpose)
    }
}

fn case_market_sell(purpose: Purpose, quote: Option<PreflightQuote>) -> Case {
    Case {
        intent: market_sell(purpose),
        quote,
        ..Case::base()
    }
}

/// The two sell purposes that keep every refusal of check 13.
const ORDINARY_SELLS: [Purpose; 2] = [Purpose::Exit, Purpose::Reduce];

/// Every sell purpose.
const ALL_SELLS: [Purpose; 3] = [Purpose::ProtectiveExit, Purpose::Exit, Purpose::Reduce];

/// The five qualities check 13 refuses for any order but the protective
/// market sell.
fn unhealthy_qualities() -> Vec<Quality> {
    Quality::ALL
        .into_iter()
        .filter(|quality| *quality != Quality::Healthy)
        .collect()
}

/// A book at 71,400 / 71,500, or — `locked` — at 71,500 / 71,500.
fn book(locked: bool, quality: Quality, as_of_ns: i64) -> PreflightQuote {
    let bid = if locked { won(71_500) } else { won(71_400) };
    PreflightQuote::new(
        bid,
        won(71_500),
        shares(500),
        shares(500),
        as_of_ns,
        quality,
    )
    .expect("quote")
}

#[test]
fn a_protective_market_sell_with_no_quote_permits_and_names_it() {
    let permit = case_market_sell(Purpose::ProtectiveExit, None).permit();
    assert_eq!(permit.route, Route::Shadow);
    assert_eq!(
        permit.warnings,
        vec![Warn::QuoteAbsent, Warn::ProtectiveOverride]
    );
    assert_eq!(permit.checks, CheckId::ALL);
    assert!(
        !permit.needs_operator(),
        "a missing quote alone pages no one"
    );
}

#[test]
fn an_ordinary_market_sell_with_no_quote_is_still_denied() {
    for purpose in ORDINARY_SELLS {
        let deny = case_market_sell(purpose, None).deny();
        assert_eq!(deny.reason, DenyReason::QuoteRequired, "{}", purpose.code());
        assert_eq!(deny.reason.check(), Some(CheckId::QuoteFreshness));
        assert!(!deny.escalate);
    }
}

/// The success boundary: a quote the tolerance still accepts is no override,
/// so nothing is recorded for any purpose.
#[test]
fn a_quote_exactly_at_the_tolerance_is_silent_for_every_market_sell() {
    let edge = Some(book(false, Quality::Healthy, NOW_NS - QUOTE_TOLERANCE_NS));
    for purpose in ALL_SELLS {
        assert!(
            case_market_sell(purpose, edge).permit().warnings.is_empty(),
            "{}",
            purpose.code()
        );
    }
}

/// The failure boundary one nanosecond on.
#[test]
fn one_nanosecond_past_the_tolerance_permits_only_the_protective_market_sell() {
    let past = Some(book(
        false,
        Quality::Healthy,
        NOW_NS - QUOTE_TOLERANCE_NS - 1,
    ));
    assert_eq!(
        case_market_sell(Purpose::ProtectiveExit, past)
            .permit()
            .warnings,
        vec![Warn::QuotePastTolerance, Warn::ProtectiveOverride]
    );
    for purpose in ORDINARY_SELLS {
        assert_eq!(
            case_market_sell(purpose, past).deny().reason,
            DenyReason::QuoteStale,
            "{}",
            purpose.code()
        );
    }
}

/// Every non-`HEALTHY` quality, on a normal book and on a locked one.
#[test]
fn an_unhealthy_quote_permits_only_the_protective_market_sell() {
    for locked in [false, true] {
        for quality in unhealthy_qualities() {
            let quote = Some(book(locked, quality, NOW_NS));
            assert_eq!(
                case_market_sell(Purpose::ProtectiveExit, quote)
                    .permit()
                    .warnings,
                vec![Warn::QuoteUnhealthy, Warn::ProtectiveOverride],
                "locked {locked}, {}",
                quality.code()
            );
            for purpose in ORDINARY_SELLS {
                assert_eq!(
                    case_market_sell(purpose, quote).deny().reason,
                    DenyReason::QuoteQualityNotHealthy,
                    "locked {locked}, {}, {}",
                    quality.code(),
                    purpose.code()
                );
            }
        }
    }
}

/// `LOCKED` is a provider label, not a gate input: a locked book its adapter
/// kept `HEALTHY` passes check 13 for every purpose, as it did before the
/// carve-out.
#[test]
fn a_healthy_locked_book_is_not_itself_a_refusal() {
    let locked = Some(book(true, Quality::Healthy, NOW_NS));
    for purpose in ALL_SELLS {
        assert!(
            case_market_sell(purpose, locked)
                .permit()
                .warnings
                .is_empty(),
            "{}",
            purpose.code()
        );
    }
}

#[test]
fn a_crossed_or_empty_book_is_no_quote_by_construction() {
    // Crossed: 71,600 bid over a 71,500 ask. Empty: no price on either side —
    // the provider's `EMPTY`, which its consumer folds into `MISSING`.
    for (bid, ask, quality) in [
        (won(71_600), won(71_500), Quality::Conflicted),
        (won(0), won(0), Quality::Missing),
    ] {
        let err = PreflightQuote::new(bid, ask, shares(0), shares(0), NOW_NS, quality)
            .expect_err("no such quote");
        assert_eq!(err.reason, DenyReason::MalformedSnapshot);
    }
    assert_eq!(
        case_market_sell(Purpose::ProtectiveExit, None)
            .permit()
            .warnings,
        vec![Warn::QuoteAbsent, Warn::ProtectiveOverride]
    );
    for purpose in ORDINARY_SELLS {
        assert_eq!(
            case_market_sell(purpose, None).deny().reason,
            DenyReason::QuoteRequired,
            "{}",
            purpose.code()
        );
    }
}

/// Both conditions are named for the protective exit; an ordinary sell still
/// stops at the first one, age before quality.
#[test]
fn an_old_and_unhealthy_quote_is_named_twice_and_refuses_an_ordinary_sell_once() {
    let quote = Some(book(
        false,
        Quality::Conflicted,
        NOW_NS - QUOTE_TOLERANCE_NS - 1,
    ));
    assert_eq!(
        case_market_sell(Purpose::ProtectiveExit, quote)
            .permit()
            .warnings,
        vec![
            Warn::QuotePastTolerance,
            Warn::QuoteUnhealthy,
            Warn::ProtectiveOverride
        ]
    );
    assert_eq!(
        case_market_sell(Purpose::Exit, quote).deny().reason,
        DenyReason::QuoteStale
    );
}

/// A `LIMIT` sell of the fixture's 100 shares at 71,400 for `purpose`.
fn limit_sell(purpose: Purpose) -> IntentSpec {
    IntentSpec {
        limit_price: Some(won(71_400)),
        ..IntentSpec::sell(purpose)
    }
}

/// Lead T2 decision 2026-10-18 (AGENTS §2: a new-risk block never stops protection): a
/// protective `LIMIT` sell — a person's `EXIT` / `REDUCE` at their price since T2.6 — passes an
/// old or unhealthy quote as the market one does and names what it passed; its own price bounds
/// the fill. A `LIMIT` sell of any other purpose (a take-profit is a `REDUCE`) is still refused
/// on the same quote; with no quote at all every `LIMIT` passes as before, recording nothing; a
/// quote dated after now still refuses the protective one.
#[test]
fn a_protective_limit_sell_passes_a_stale_quote_and_an_ordinary_limit_sell_does_not() {
    let case = |purpose: Purpose, quote: Option<PreflightQuote>| Case {
        intent: limit_sell(purpose),
        quote,
        ..Case::base()
    };
    let past = Some(book(
        false,
        Quality::Healthy,
        NOW_NS - QUOTE_TOLERANCE_NS - 1,
    ));
    assert_eq!(
        case(Purpose::ProtectiveExit, past).permit().warnings,
        vec![Warn::QuotePastTolerance, Warn::ProtectiveOverride]
    );
    for purpose in ORDINARY_SELLS {
        assert_eq!(
            case(purpose, past).deny().reason,
            DenyReason::QuoteStale,
            "{}",
            purpose.code()
        );
    }
    let unhealthy = Some(book(false, Quality::Degraded, NOW_NS));
    assert_eq!(
        case(Purpose::ProtectiveExit, unhealthy).permit().warnings,
        vec![Warn::QuoteUnhealthy, Warn::ProtectiveOverride]
    );
    for purpose in ORDINARY_SELLS {
        assert_eq!(
            case(purpose, unhealthy).deny().reason,
            DenyReason::QuoteQualityNotHealthy,
            "{}",
            purpose.code()
        );
    }
    for purpose in ALL_SELLS {
        assert!(
            case(purpose, None).permit().warnings.is_empty(),
            "{}",
            purpose.code()
        );
    }
    let ahead = Some(book(false, Quality::Healthy, NOW_NS + 1));
    assert_eq!(
        case(Purpose::ProtectiveExit, ahead).deny().reason,
        DenyReason::ClockOrderViolation
    );
}

/// The carve-out is for a poor book, not for a clock that runs backwards or an
/// age that cannot be computed.
#[test]
fn a_broken_quote_clock_still_denies_the_protective_market_sell() {
    let current = Some(book(false, Quality::Healthy, NOW_NS));
    assert!(
        case_market_sell(Purpose::ProtectiveExit, current)
            .permit()
            .warnings
            .is_empty()
    );

    let ahead = Some(book(false, Quality::Healthy, NOW_NS + 1));
    assert_eq!(
        case_market_sell(Purpose::ProtectiveExit, ahead)
            .deny()
            .reason,
        DenyReason::ClockOrderViolation
    );

    // `NOW_NS − i64::MIN` leaves `i64`.
    let unreadable = Some(book(false, Quality::Healthy, i64::MIN));
    assert_eq!(
        case_market_sell(Purpose::ProtectiveExit, unreadable)
            .deny()
            .reason,
        DenyReason::NumericOverflow
    );
}

/// The carve-out is check 13's alone. Each case is the protective market sell
/// with no quote — the order the first golden of this section permits — plus
/// one condition another check owns, and that check still refuses it with its
/// own reason and its own escalation bit.
///
/// There is no held-quantity row: preflight has no held-quantity input. The
/// nearest it can see are a holding that is not ours and an intent built on a
/// superseded position revision, both below.
#[test]
fn every_other_check_still_refuses_the_protective_market_sell() {
    let exit = || market_sell(Purpose::ProtectiveExit);
    let with_intent = |intent: IntentSpec| Case {
        intent,
        ..Case::base()
    };
    let cases: Vec<(&str, Case, DenyReason, bool)> = vec![
        (
            "another account",
            with_intent(IntentSpec {
                account_id: "ACC-KR-2",
                ..exit()
            }),
            DenyReason::AccountSnapshotMismatch,
            false,
        ),
        (
            "no position truth",
            case_truth(None, exit()),
            DenyReason::PositionTruthMissing,
            true,
        ),
        (
            "an external orphan",
            case_truth(Some(external_orphan()), exit()),
            DenyReason::OwnershipBlocked,
            false,
        ),
        (
            "live without approval",
            with_intent(IntentSpec {
                execution_mode: ExecutionMode::LimitedLive,
                ..exit()
            }),
            DenyReason::ApprovalMissing,
            false,
        ),
        (
            "a closed session",
            Case {
                intent: exit(),
                ..case_session_closed()
            },
            DenyReason::SessionClosed,
            false,
        ),
        (
            "no order capability",
            Case {
                intent: exit(),
                ..case_order_capability_down()
            },
            DenyReason::OrderCapabilityDown,
            false,
        ),
        (
            "a halted instrument",
            Case {
                intent: exit(),
                ..case_instrument_status(InstrumentStatus::Halted)
            },
            DenyReason::InstrumentHalted,
            false,
        ),
        (
            "an unknown instrument status",
            Case {
                intent: exit(),
                ..case_instrument_status(InstrumentStatus::Unknown)
            },
            DenyReason::InstrumentStatusUnknown,
            false,
        ),
        (
            "a market event after now",
            Case {
                intent: exit(),
                ..case_market_event_in_the_future()
            },
            DenyReason::ClockOrderViolation,
            false,
        ),
        (
            "a zero quantity",
            with_intent(IntentSpec {
                qty: shares(0),
                ..exit()
            }),
            DenyReason::QtyNotPositive,
            false,
        ),
        (
            "105 shares on a lot of 10",
            with_intent(IntentSpec {
                qty: shares(105),
                ..exit()
            }),
            DenyReason::QtyNotLotAligned,
            false,
        ),
        (
            "a fractional quantity",
            with_intent(IntentSpec {
                qty: Qty::new(10_050, 2).expect("qty"),
                ..exit()
            }),
            DenyReason::QtyNotLotAligned,
            false,
        ),
        (
            "a market order carrying a price",
            with_intent(IntentSpec {
                limit_price: Some(won(71_500)),
                ..exit()
            }),
            DenyReason::LimitPriceUnexpected,
            false,
        ),
        (
            "a superseded position revision",
            with_intent(IntentSpec {
                expected_position_revision: 6,
                ..exit()
            }),
            DenyReason::StalePositionRevision,
            false,
        ),
    ];
    for (name, case, expected, escalate) in cases {
        let deny = Case {
            quote: None,
            ..case
        }
        .deny();
        assert_eq!(deny.reason, expected, "{name}");
        assert_eq!(deny.escalate, escalate, "{name}");
        assert_ne!(deny.reason.check(), Some(CheckId::QuoteFreshness), "{name}");
    }
}

/// The feed failures the carve-out exists for, on top of the protective
/// carve-outs that were already there: every earlier warning is kept and the
/// override is stated once.
#[test]
fn the_quote_carve_out_stacks_on_the_existing_protective_carve_outs() {
    let exit = market_sell(Purpose::ProtectiveExit);

    // `STRATEGY.md` §8: "청산·보호 SELL 은 kill 게이트 밖".
    let killed = Case {
        intent: exit.clone(),
        quote: None,
        ..case_kill_engaged()
    };
    assert_eq!(
        killed.permit().warnings,
        vec![
            Warn::KillRiskReducingOnly,
            Warn::QuoteAbsent,
            Warn::ProtectiveOverride
        ]
    );

    // The market feed silent for 30 minutes and no quote: the exit goes, and
    // an operator is paged.
    let silent = Case {
        quote: None,
        ..case_stale(ESCALATE_TIER_NS, exit.clone())
    };
    let permit = silent.permit();
    assert_eq!(
        permit.warnings,
        vec![
            Warn::StaleWarn,
            Warn::ProtectiveOverride,
            Warn::OperatorEscalation,
            Warn::QuoteAbsent
        ]
    );
    assert!(permit.needs_operator());

    // Unreadable account truth is already the protection fallback's (check 2).
    let unreadable = Case {
        intent: exit.clone(),
        quote: None,
        ..case_account_truth_stale()
    };
    assert_eq!(
        unreadable.permit().warnings,
        vec![Warn::ProtectiveOverride, Warn::QuoteAbsent]
    );

    // `UNKNOWN_RECONCILED`: new risk blocked, protective exit allowed (check 3).
    let unreconciled = Case {
        quote: None,
        ..case_truth(Some(unknown_reconciled()), exit)
    };
    assert_eq!(
        unreconciled.permit().warnings,
        vec![Warn::ProtectiveOverride, Warn::QuoteAbsent]
    );
}

/// A market buy is sized against the ask, so it is never exempt — not even
/// under a protective purpose, which on the buy side is no exit at all.
#[test]
fn a_market_buy_keeps_every_quote_refusal() {
    for purpose in [Purpose::Add, Purpose::ProtectiveExit] {
        let buy = |quote: Option<PreflightQuote>| Case {
            intent: IntentSpec {
                purpose,
                kind: PreflightOrderKind::Market,
                limit_price: None,
                ..IntentSpec::base()
            },
            quote,
            ..Case::base()
        };
        let past = book(false, Quality::Healthy, NOW_NS - QUOTE_TOLERANCE_NS - 1);
        assert_eq!(
            buy(None).deny().reason,
            DenyReason::QuoteRequired,
            "{}",
            purpose.code()
        );
        assert_eq!(
            buy(Some(past)).deny().reason,
            DenyReason::QuoteStale,
            "{}",
            purpose.code()
        );
        assert_eq!(
            buy(Some(book(false, Quality::Degraded, NOW_NS)))
                .deny()
                .reason,
            DenyReason::QuoteQualityNotHealthy,
            "{}",
            purpose.code()
        );
        // 100 x 71,500 = 7,150,000 = the budget: the buy itself is fine.
        assert!(
            buy(Some(book(false, Quality::Healthy, NOW_NS)))
                .permit()
                .warnings
                .is_empty(),
            "{}",
            purpose.code()
        );
    }
}

/// A protective `LIMIT` sell carries its own price: with no quote it passes
/// without a warning, as every limit order does. A stale or unhealthy quote no
/// longer refuses it (T2.5, lead 2026-10-18 — a protective sell of either order
/// type passes check 13 with its warnings), which
/// `a_protective_limit_sell_passes_a_stale_quote_and_an_ordinary_limit_sell_does_not`
/// pins together with the ordinary limit sells that are still refused.
#[test]
fn a_protective_limit_sell_without_a_quote_passes_without_a_warning() {
    let limit = Case {
        intent: IntentSpec::sell(Purpose::ProtectiveExit),
        quote: None,
        ..Case::base()
    };
    assert!(limit.permit().warnings.is_empty());
}

/// Warning codes are contract strings, and none of them is also a refusal's
/// code, so a log line always says which of the two happened.
#[test]
fn warn_codes_are_the_documented_vocabulary() {
    assert_eq!(
        Warn::ALL.map(Warn::code),
        [
            "KILL_RISK_REDUCING_ONLY",
            "MARKET_QUALITY_DEGRADED",
            "STALE_WARN",
            "EXEC_MARKET_STALE_RISK_REDUCING_ONLY",
            "PROTECTIVE_OVERRIDE",
            "RECONCILE_LAGGING",
            "OPERATOR_ESCALATION",
            "QUOTE_ABSENT",
            "QUOTE_PAST_TOLERANCE",
            "QUOTE_UNHEALTHY",
            "BROKER_ACCOUNT_DEGRADED",
            "LIVE_APPROVAL_RISK_REDUCING_ONLY",
        ]
    );
    for warn in Warn::ALL {
        assert!(
            DenyReason::ALL
                .iter()
                .all(|reason| reason.code() != warn.code()),
            "{} is also a deny code",
            warn.code()
        );
    }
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
        from_case(case_account_truth_stale()),
        from_case(case_truth(Some(external_orphan()), IntentSpec::base())),
        from_case(case_truth(None, IntentSpec::base())),
        from_case(case_truth(
            Some(reconciling(ReconcileState::Recovering)),
            IntentSpec::base(),
        )),
        from_case(case_truth(Some(bot_owned().stale()), IntentSpec::base())),
        from_case(case_limited_live_without_approval()),
        from_case(case_paper_without_authority()),
        from_case(case_session_closed()),
        from_case(case_order_capability_down()),
        from_case(case_instrument_status(InstrumentStatus::Halted)),
        from_case(case_instrument_status(InstrumentStatus::Unknown)),
        from_case(case_market_event_in_the_future()),
        from_case(case_market_quality_missing()),
        from_case(case_stale(ESCALATE_TIER_NS, IntentSpec::market_buy())),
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
        from_case(case_sell_below_the_lower_limit(Purpose::Reduce)),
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
