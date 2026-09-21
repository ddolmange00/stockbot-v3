//! Reconciliation goldens (S8 D ③ W4).
//!
//! Three layers:
//!
//! 1. **Parity** — `fixtures/reconcile_parity.json` holds the measured output of
//!    the Python originals (`stockbot/execution/order_reconciler.py::classify`
//!    and `stockbot/execution/position_ownership.py::classify_holdings`) over a
//!    fixed input grid, each row mapped into the Rust vocabulary. Every row is
//!    replayed through [`stock_execution::reconcile::classify`] /
//!    [`stock_execution::reconcile::classify_holdings`] and compared exactly.
//!    Rows where the port deliberately answers differently carry a `delta`
//!    string saying why; the expectation in the file is the Rust one either way,
//!    so a silent drift fails here.
//! 2. **Contract** — the six `ReconcileState` words each occur, no action in the
//!    whole vocabulary submits to a broker, and no plan ever asks an order to
//!    go back to `SUBMITTED`.
//! 3. **Rules with no Python row** — identity and order-size contradictions,
//!    malformed broker observations, restart scenarios, orphan ownership.

use serde_json::{Value, json};
use stock_domain::execution::OrderState;
use stock_domain::instrument::InstrumentId;
use stock_domain::numeric::{Price, Qty};
use stock_domain::package::PositionPin;
use stock_domain::reconcile::ReconcileState;
use stock_domain::time::Pit4;
use stock_execution::netting::IntentId;
use stock_execution::reconcile::{
    BrokerHolding, BrokerOrderView, BrokerTermination, ExpectedOrder, FillProgress, LagBudget,
    LocalLot, MismatchCause, OrderKey, ReconcileAction, ReconcileActionKind, ReconcileError,
    ReconcileFinding, classify, classify_holdings,
};
use stock_position::{OrderId, Side};

const FIXTURE: &str = include_str!("fixtures/reconcile_parity.json");
/// A package hash has the one shape `PositionPin::new` accepts: 64 lower-case
/// hex characters.
const PACKAGE_HASH: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const SCALE: u8 = 2;
const BASE_NS: i64 = 1_700_000_000_000_000_000;

// ── helpers ──────────────────────────────────────────────────────────────────

fn qty(raw: i64) -> Qty {
    Qty::new(raw, 0).expect("qty")
}

fn price(raw: i64) -> Price {
    Price::new(raw, SCALE).expect("price")
}

fn instrument(id: &str) -> InstrumentId {
    InstrumentId::new(id).expect("instrument id")
}

fn pit(base: i64) -> Pit4 {
    Pit4::new(base, base, base + 100_000_000, base + 200_000_000).expect("pit")
}

fn pin(owner: &str) -> PositionPin {
    PositionPin::new(
        "S04_SWING_BREAKOUT".to_string(),
        PACKAGE_HASH.to_string(),
        "1.0.0".to_string(),
        "scn-1".to_string(),
        1,
        "pm-1.0".to_string(),
        "dec-1".to_string(),
        owner.to_string(),
    )
    .expect("position pin")
}

fn side_of(code: &str) -> Side {
    match code {
        "BUY" => Side::Buy,
        "SELL" => Side::Sell,
        other => panic!("unknown side {other}"),
    }
}

fn state_of(code: &str) -> OrderState {
    OrderState::from_code(code).expect("order state")
}

fn budget(now_ns: i64, attempts: u32, limit: u32, lag_ns: i64) -> LagBudget {
    LagBudget {
        now_ns,
        query_attempts: attempts,
        max_query_attempts: limit,
        max_missing_lag_ns: lag_ns,
    }
}

/// One buy order on `005930`, keyed `int-1` / `ord-1`, last moved at
/// [`BASE_NS`] — the default identity every hand-written case below shares.
fn local_order(state: OrderState, filled: i64, remaining: i64) -> ExpectedOrder {
    local_order_on("005930", Side::Buy, state, filled, remaining)
}

fn local_order_on(
    inst: &str,
    side: Side,
    state: OrderState,
    filled: i64,
    remaining: i64,
) -> ExpectedOrder {
    let key = OrderKey::new(
        Some(IntentId::new("int-1").expect("intent id")),
        Some(OrderId::new("ord-1").expect("order id")),
        instrument(inst),
        side,
    );
    ExpectedOrder::new(
        key,
        state,
        FillProgress::new(qty(filled), qty(remaining)).expect("progress"),
        1,
        BASE_NS,
    )
    .expect("expected order")
}

/// The broker's view of that same order.
fn observed(
    state: OrderState,
    termination: Option<BrokerTermination>,
    filled: i64,
    remaining: i64,
    avg: Option<Price>,
) -> BrokerOrderView {
    observed_on(
        "005930",
        Side::Buy,
        state,
        termination,
        filled,
        remaining,
        avg,
    )
}

fn observed_on(
    inst: &str,
    side: Side,
    state: OrderState,
    termination: Option<BrokerTermination>,
    filled: i64,
    remaining: i64,
    avg: Option<Price>,
) -> BrokerOrderView {
    let key = OrderKey::new(
        None,
        Some(OrderId::new("ord-1").expect("order id")),
        instrument(inst),
        side,
    );
    BrokerOrderView::new(
        key,
        state,
        termination,
        FillProgress::new(qty(filled), qty(remaining)).expect("progress"),
        avg,
        pit(BASE_NS),
    )
    .expect("broker view")
}

// ── fixture plumbing ─────────────────────────────────────────────────────────

fn fixture() -> Value {
    serde_json::from_str(FIXTURE).expect("parity fixture parses")
}

fn int(v: &Value, key: &str) -> i64 {
    v.get(key)
        .and_then(Value::as_i64)
        .unwrap_or_else(|| panic!("missing integer field {key} in {v}"))
}

fn text<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key)
        .and_then(Value::as_str)
        .unwrap_or_else(|| panic!("missing string field {key} in {v}"))
}

fn price_from(v: &Value) -> Price {
    Price::new(
        int(v, "raw"),
        u8::try_from(int(v, "scale")).expect("scale fits u8"),
    )
    .expect("price")
}

fn parse_expected(v: &Value) -> ExpectedOrder {
    let key = OrderKey::new(
        Some(IntentId::new(text(v, "intent_id")).expect("intent id")),
        v.get("order_id")
            .and_then(Value::as_str)
            .map(|id| OrderId::new(id).expect("order id")),
        instrument(text(v, "instrument")),
        side_of(text(v, "side")),
    );
    ExpectedOrder::new(
        key,
        state_of(text(v, "state")),
        FillProgress::new(qty(int(v, "cumulative_filled")), qty(int(v, "remaining")))
            .expect("progress"),
        u32::try_from(int(v, "revision")).expect("revision fits u32"),
        int(v, "expected_at_ns"),
    )
    .expect("expected order")
}

fn parse_observed(v: &Value) -> BrokerOrderView {
    let termination = match v.get("termination").and_then(Value::as_str) {
        None => None,
        Some("CANCEL_REPORTED") => Some(BrokerTermination::CancelReported),
        Some("EXPIRY_REPORTED") => Some(BrokerTermination::ExpiryReported),
        Some(other) => panic!("unknown termination {other}"),
    };
    let at = v.get("observed_at").expect("observed_at");
    let key = OrderKey::new(
        None,
        Some(OrderId::new(text(v, "order_id")).expect("order id")),
        instrument(text(v, "instrument")),
        side_of(text(v, "side")),
    );
    BrokerOrderView::new(
        key,
        state_of(text(v, "state_code")),
        termination,
        FillProgress::new(qty(int(v, "cumulative_filled")), qty(int(v, "remaining")))
            .expect("progress"),
        v.get("avg_fill_price")
            .filter(|p| !p.is_null())
            .map(price_from),
        Pit4::new(
            int(at, "occurred_at_ns"),
            int(at, "available_at_ns"),
            int(at, "ingested_at_ns"),
            int(at, "decision_at_ns"),
        )
        .expect("pit"),
    )
    .expect("broker view")
}

fn parse_budget(v: &Value) -> LagBudget {
    budget(
        int(v, "now_ns"),
        u32::try_from(int(v, "query_attempts")).expect("attempts fit u32"),
        u32::try_from(int(v, "max_query_attempts")).expect("limit fits u32"),
        int(v, "max_missing_lag_ns"),
    )
}

/// Renders an action into the shape the fixture records.
fn render_action(action: &ReconcileAction) -> Value {
    let kind = action.kind().as_str();
    match action {
        ReconcileAction::RecordFill { qty, price } => json!({
            "kind": kind,
            "qty": qty.raw(),
            "price": {"raw": price.raw(), "scale": price.scale()},
        }),
        ReconcileAction::ApplyObserved { state } => json!({"kind": kind, "state": state.code()}),
        ReconcileAction::Resolve { observed } => {
            json!({"kind": kind, "observed": observed.code()})
        }
        ReconcileAction::MarkUnknownRecovery
        | ReconcileAction::Freeze
        | ReconcileAction::Escalate
        | ReconcileAction::Protect
        | ReconcileAction::AwaitHumanAttribution => json!({"kind": kind}),
    }
}

fn render_finding(finding: &ReconcileFinding) -> Value {
    json!({
        "state": finding.state.code(),
        "cause": finding.cause.map(MismatchCause::as_str),
        "actions": finding.actions.iter().map(render_action).collect::<Vec<_>>(),
    })
}

// ── 1. parity ────────────────────────────────────────────────────────────────

#[test]
fn parity_classify_rows_match_the_measured_python_grid() {
    let doc = fixture();
    let rows = doc["classify"].as_array().expect("classify rows");
    assert!(
        rows.len() >= 24,
        "the grid must cover at least 24 input combinations, found {}",
        rows.len()
    );
    for row in rows {
        let id = text(row, "id");
        let input = &row["input"];
        let expected = input
            .get("expected")
            .filter(|v| !v.is_null())
            .map(parse_expected);
        let observed = input
            .get("observed")
            .filter(|v| !v.is_null())
            .map(parse_observed);
        let finding = classify(
            expected.as_ref(),
            observed.as_ref(),
            parse_budget(&input["budget"]),
        )
        .unwrap_or_else(|e| panic!("row {id} ({}) failed: {e}", text(row, "note")));
        assert_eq!(
            render_finding(&finding),
            row["rust"],
            "row {id}: {}",
            text(row, "note")
        );
    }
}

#[test]
fn parity_holdings_rows_match_the_measured_python_grid() {
    let doc = fixture();
    let rows = doc["holdings"].as_array().expect("holdings rows");
    for row in rows {
        let id = text(row, "id");
        let lots: Vec<LocalLot> = row["input"]["local_lots"]
            .as_array()
            .expect("local lots")
            .iter()
            .map(|l| {
                LocalLot::new(
                    instrument(text(l, "instrument")),
                    qty(int(l, "qty")),
                    pin("S04_SWING_BREAKOUT"),
                )
                .expect("local lot")
            })
            .collect();
        let broker: Vec<BrokerHolding> = row["input"]["broker"]
            .as_array()
            .expect("broker holdings")
            .iter()
            .map(|h| {
                BrokerHolding::new(instrument(text(h, "instrument")), qty(int(h, "qty")))
                    .expect("broker holding")
            })
            .collect();
        let report = classify_holdings(&lots, &broker).unwrap_or_else(|e| panic!("row {id}: {e}"));
        let rendered: Vec<Value> = report
            .holdings
            .iter()
            .map(|h| {
                json!({
                    "instrument": h.instrument.as_str(),
                    "broker_qty": h.broker_qty.raw(),
                    "local_qty": h.local_qty.raw(),
                    "status": h.status.as_str(),
                    "owner_present": h.owner.is_some(),
                    "actions": h.actions.iter().map(render_action).collect::<Vec<_>>(),
                })
            })
            .collect();
        assert_eq!(
            Value::Array(rendered),
            row["rust"],
            "row {id}: {}",
            text(row, "note")
        );
    }
}

/// The Python vocabulary the port cannot express must be declared, not quietly
/// folded onto a neighbouring word.
#[test]
fn parity_fixture_declares_every_unmapped_python_state() {
    let doc = fixture();
    let unmapped = doc["vocabulary_map"]["local_state_unmapped"]
        .as_object()
        .expect("unmapped map");
    for state in ["pending_replace", "replaced", "expired", "failed_safe_mode"] {
        assert!(
            unmapped.contains_key(state),
            "python local state {state} is neither mapped nor declared unmapped"
        );
    }
}

// ── 2. contract ──────────────────────────────────────────────────────────────

/// No reconciliation action sends anything to a broker — the other half of
/// `STRATEGY.md` §14's "no re-firing from UNKNOWN". Walks the whole vocabulary,
/// not just the branches the grid reaches.
#[test]
fn no_reconcile_action_kind_submits_to_broker() {
    assert_eq!(ReconcileActionKind::ALL.len(), 8);
    for kind in ReconcileActionKind::ALL {
        assert!(
            !kind.submits_to_broker(),
            "{} must not submit to a broker",
            kind.as_str()
        );
    }
}

/// No plan produced by the grid asks an order to (re-)enter `SUBMITTED`, and the
/// domain table has no edge back to it from recovery either.
#[test]
fn no_plan_ever_re_enters_submitted() {
    assert!(!OrderState::UnknownRecovery.can_transition(OrderState::Submitted));
    let doc = fixture();
    for row in doc["classify"].as_array().expect("classify rows") {
        let input = &row["input"];
        let expected = input
            .get("expected")
            .filter(|v| !v.is_null())
            .map(parse_expected);
        let observed = input
            .get("observed")
            .filter(|v| !v.is_null())
            .map(parse_observed);
        let finding = classify(
            expected.as_ref(),
            observed.as_ref(),
            parse_budget(&input["budget"]),
        )
        .expect("classify");
        for action in &finding.actions {
            assert!(
                !action.kind().submits_to_broker(),
                "row {}: {:?} submits",
                text(row, "id"),
                action
            );
            match action {
                ReconcileAction::ApplyObserved { state }
                | ReconcileAction::Resolve { observed: state } => assert!(
                    !matches!(
                        state,
                        OrderState::Intent | OrderState::Preflight | OrderState::Submitted
                    ),
                    "row {}: plan moves the order back to {}",
                    text(row, "id"),
                    state.code()
                ),
                _ => {}
            }
        }
    }
}

/// Each of the six `ReconcileState` words is reachable and exercised.
#[test]
fn all_six_reconcile_states_are_covered() {
    let doc = fixture();
    let mut seen: Vec<&str> = doc["classify"]
        .as_array()
        .expect("classify rows")
        .iter()
        .map(|row| text(&row["rust"], "state"))
        .collect();
    seen.sort_unstable();
    seen.dedup();
    for state in ReconcileState::ALL {
        assert!(
            seen.contains(&state.code()),
            "no grid row produces {}",
            state.code()
        );
    }
}

// ── 3. rules with no Python row ──────────────────────────────────────────────

/// Fills the broker no longer reports are never "un-filled": the pair halts with
/// no new risk and a human in the loop.
#[test]
fn lost_fills_are_diverged_unknown() {
    let local = local_order(OrderState::Partial, 70, 30);
    let broker = observed(OrderState::Partial, None, 40, 60, Some(price(10050)));
    let finding = classify(
        Some(&local),
        Some(&broker),
        budget(BASE_NS, 0, 3, 5_000_000_000),
    )
    .expect("classify");
    assert_eq!(finding.state, ReconcileState::DivergedUnknown);
    assert_eq!(finding.cause, Some(MismatchCause::LocalAheadOfBroker));
    assert_eq!(
        finding.actions,
        vec![
            ReconcileAction::MarkUnknownRecovery,
            ReconcileAction::Freeze,
            ReconcileAction::Escalate
        ]
    );
    assert!(finding.blocks_new_entry());
}

/// Restart with the fills lost: the persisted record says `SUBMITTED`, the
/// broker says the order filled. The plan books the broker's fill; it never
/// re-sends the order.
#[test]
fn restart_submitted_local_against_filled_broker_books_the_fill() {
    let local = local_order(OrderState::Submitted, 0, 100);
    let broker = observed(OrderState::Filled, None, 100, 0, Some(price(10050)));
    let finding = classify(
        Some(&local),
        Some(&broker),
        budget(BASE_NS, 0, 3, 5_000_000_000),
    )
    .expect("classify");
    assert_eq!(finding.state, ReconcileState::Lagging);
    assert_eq!(finding.cause, Some(MismatchCause::BrokerFilled));
    assert_eq!(
        finding.actions,
        vec![ReconcileAction::RecordFill {
            qty: qty(100),
            price: price(10050)
        }]
    );
}

/// Restart with the fills already booked but the state write lost: nothing to
/// book, so the plan is the state catch-up itself.
#[test]
fn restart_with_booked_fills_applies_the_observed_state() {
    let local = local_order(OrderState::Partial, 100, 0);
    let broker = observed(OrderState::Filled, None, 100, 0, Some(price(10050)));
    let finding = classify(
        Some(&local),
        Some(&broker),
        budget(BASE_NS, 0, 3, 5_000_000_000),
    )
    .expect("classify");
    assert_eq!(finding.state, ReconcileState::Lagging);
    assert_eq!(
        finding.actions,
        vec![ReconcileAction::ApplyObserved {
            state: OrderState::Filled
        }]
    );
}

/// Restart out of `UNKNOWN_RECOVERY`: reconciliation is the only exit, and it
/// exits to the fate the broker confirmed.
#[test]
fn restart_unknown_recovery_resolves_to_broker_truth() {
    let local = local_order(OrderState::UnknownRecovery, 0, 100);
    let broker = observed(
        OrderState::Cancelled,
        Some(BrokerTermination::CancelReported),
        0,
        0,
        None,
    );
    let finding = classify(
        Some(&local),
        Some(&broker),
        budget(BASE_NS, 0, 3, 5_000_000_000),
    )
    .expect("classify");
    assert_eq!(finding.state, ReconcileState::Recovering);
    assert_eq!(finding.cause, Some(MismatchCause::AwaitingResolution));
    assert_eq!(
        finding.actions,
        vec![ReconcileAction::Resolve {
            observed: OrderState::Cancelled
        }]
    );
}

/// A cancel in flight is not cancelled by a fill, and the broker reporting the
/// order as still working is not the broker refusing the cancel.
#[test]
fn a_fill_during_a_cancel_does_not_clear_the_cancel() {
    let local = local_order(OrderState::PendingCancel, 40, 60);
    let broker = observed(OrderState::Partial, None, 70, 30, Some(price(10050)));
    let finding = classify(
        Some(&local),
        Some(&broker),
        budget(BASE_NS, 0, 3, 5_000_000_000),
    )
    .expect("classify");
    assert_eq!(finding.state, ReconcileState::Lagging);
    assert_eq!(
        finding.actions,
        vec![ReconcileAction::RecordFill {
            qty: qty(30),
            price: price(10050)
        }],
        "no ApplyObserved: PENDING_CANCEL survives the fill"
    );
}

/// Two different instruments are not the same order, whatever the ids say.
#[test]
fn an_identity_mismatch_halts() {
    let local = local_order(OrderState::Ack, 0, 100);
    let broker = observed_on("035720", Side::Buy, OrderState::Ack, None, 0, 100, None);
    let finding = classify(
        Some(&local),
        Some(&broker),
        budget(BASE_NS, 0, 3, 5_000_000_000),
    )
    .expect("classify");
    assert_eq!(finding.state, ReconcileState::DivergedUnknown);
    assert_eq!(finding.cause, Some(MismatchCause::IdentityMismatch));

    let other_side = observed_on("005930", Side::Sell, OrderState::Ack, None, 0, 100, None);
    let finding = classify(
        Some(&local),
        Some(&other_side),
        budget(BASE_NS, 0, 3, 5_000_000_000),
    )
    .expect("classify");
    assert_eq!(finding.cause, Some(MismatchCause::IdentityMismatch));
}

/// A working order the broker sizes differently is not ours to catch up to.
#[test]
fn a_working_order_of_a_different_size_halts() {
    let local = local_order(OrderState::Ack, 0, 100);
    let broker = observed(OrderState::Partial, None, 40, 110, Some(price(10050)));
    let finding = classify(
        Some(&local),
        Some(&broker),
        budget(BASE_NS, 0, 3, 5_000_000_000),
    )
    .expect("classify");
    assert_eq!(finding.state, ReconcileState::DivergedKnown);
    assert_eq!(finding.cause, Some(MismatchCause::OrderSizeMismatch));
}

/// The missing-order budget only ever gets stricter with time.
#[test]
fn the_missing_order_budget_expires_into_divergence() {
    let local = local_order(OrderState::Ack, 0, 100);
    let fresh =
        classify(Some(&local), None, budget(BASE_NS + 1, 0, 3, 5_000_000_000)).expect("classify");
    assert_eq!(fresh.state, ReconcileState::Recovering);

    let out_of_queries =
        classify(Some(&local), None, budget(BASE_NS + 1, 3, 3, 5_000_000_000)).expect("classify");
    assert_eq!(out_of_queries.state, ReconcileState::DivergedUnknown);

    let out_of_time = classify(
        Some(&local),
        None,
        budget(BASE_NS + 6_000_000_000, 0, 3, 5_000_000_000),
    )
    .expect("classify");
    assert_eq!(out_of_time.state, ReconcileState::DivergedUnknown);
}

/// An orphan never receives an owner, and the bot never liquidates it.
#[test]
fn an_orphan_holding_never_gets_an_owner() {
    let lots = vec![
        LocalLot::new(instrument("005930"), qty(100), pin("S04_SWING_BREAKOUT")).expect("lot"),
    ];
    let broker = vec![
        BrokerHolding::new(instrument("005930"), qty(100)).expect("holding"),
        BrokerHolding::new(instrument("005180"), qty(50)).expect("holding"),
    ];
    let report = classify_holdings(&lots, &broker).expect("classify holdings");
    let orphan = report
        .holdings
        .iter()
        .find(|h| h.instrument.as_str() == "005180")
        .expect("orphan row");
    assert!(
        orphan.owner.is_none(),
        "an orphan must not be given an owner"
    );
    assert!(orphan.status.blocks_new_entry());
    assert!(
        !orphan.status.protective_exit_allowed(),
        "the bot never auto-liquidates a position it did not open"
    );
    assert_eq!(
        orphan.actions,
        vec![
            ReconcileAction::Freeze,
            ReconcileAction::AwaitHumanAttribution
        ]
    );
    assert_eq!(report.external(), vec![&instrument("005180")]);
    assert_eq!(report.blocked(), vec![&instrument("005180")]);
}

/// An unattributable quantity blocks new entries but keeps protection available.
#[test]
fn an_unreconciled_quantity_blocks_entry_but_allows_protection() {
    let lots = vec![
        LocalLot::new(instrument("005930"), qty(100), pin("S04_SWING_BREAKOUT")).expect("lot"),
    ];
    let broker = vec![BrokerHolding::new(instrument("005930"), qty(60)).expect("holding")];
    let report = classify_holdings(&lots, &broker).expect("classify holdings");
    let row = &report.holdings[0];
    assert_eq!(row.status.as_str(), "UNKNOWN_RECONCILED");
    assert!(row.status.blocks_new_entry());
    assert!(row.status.protective_exit_allowed());
    assert!(row.actions.contains(&ReconcileAction::Protect));
}

/// Malformed inputs are refused at the constructor, not normalised into a
/// plausible-looking observation.
#[test]
fn malformed_broker_observations_are_refused() {
    let key = || {
        OrderKey::new(
            None,
            Some(OrderId::new("ord-1").expect("id")),
            instrument("005930"),
            Side::Buy,
        )
    };
    let progress = FillProgress::new(qty(0), qty(100)).expect("progress");

    // a local-only state cannot be a broker observation
    assert_eq!(
        BrokerOrderView::new(
            key(),
            OrderState::Submitted,
            None,
            progress,
            None,
            pit(BASE_NS)
        ),
        Err(ReconcileError::NotABrokerState("SUBMITTED"))
    );
    // CANCELLED must say who ended the order
    assert_eq!(
        BrokerOrderView::new(
            key(),
            OrderState::Cancelled,
            None,
            progress,
            None,
            pit(BASE_NS)
        ),
        Err(ReconcileError::TerminationMismatch)
    );
    // FILLED with nothing filled
    assert_eq!(
        BrokerOrderView::new(
            key(),
            OrderState::Filled,
            None,
            progress,
            None,
            pit(BASE_NS)
        ),
        Err(ReconcileError::MalformedFilledObservation)
    );
    // a non-positive price
    assert_eq!(
        BrokerOrderView::new(
            key(),
            OrderState::Ack,
            None,
            progress,
            Some(Price::new(0, SCALE).expect("price")),
            pit(BASE_NS)
        ),
        Err(ReconcileError::NonPositivePrice("avg_fill_price"))
    );
    // a fractional quantity
    assert_eq!(
        FillProgress::new(Qty::new(10, 1).expect("qty"), qty(0)),
        Err(ReconcileError::ScaleMismatch("cumulative_filled"))
    );
    // nothing to compare
    assert_eq!(
        classify(None, None, budget(BASE_NS, 0, 3, 1)),
        Err(ReconcileError::NoInput)
    );
}

/// The same instrument twice would make the quantity comparison meaningless.
#[test]
fn duplicate_instruments_are_refused() {
    let lots = vec![
        LocalLot::new(instrument("005930"), qty(100), pin("A")).expect("lot"),
        LocalLot::new(instrument("005930"), qty(40), pin("B")).expect("lot"),
    ];
    assert_eq!(
        classify_holdings(&lots, &[]),
        Err(ReconcileError::DuplicateInstrument(
            "005930".to_string(),
            "local_lots"
        ))
    );
}
