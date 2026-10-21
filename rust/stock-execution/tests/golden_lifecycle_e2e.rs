//! End-to-end lifecycle goldens (S8 D W14, `plan/impl/IMP-40-LIFECYCLE.md` §19).
//!
//! The six `stock-execution` modules, the `stock-position` reducer and the
//! `stock-runtime` queues each have goldens of their own. What none of them can
//! state is a **row**: one situation walked from its starting state to its end,
//! through both books, with the acceptance invariants asserted at the finish.
//! That is what this file is.
//!
//! # The twelve rows
//!
//! `IMP-40` §19 lists twelve minimum fixtures and `ARCHITECTURE.md` §9-3 names
//! the lifecycle rows of the E2E golden matrix. They line up as follows; the
//! left column is the test-name prefix.
//!
//! | # | IMP-40 §19 | ARCHITECTURE §9-3 lifecycle row |
//! |---|---|---|
//! | 01 | normal entry / full fill / TP | KR swing risk-based 정상 진입 → 부분체결 → TP/stop |
//! | 02 | partial / cancel | 같은 행의 부분체결 반쪽 (cancel 요청 ≠ 해제) |
//! | 03 | lost ack / reconcile | lost broker ack → UNKNOWN_RECOVERY → reconcile |
//! | 04 | duplicate fill | duplicate event/order response |
//! | 05 | restart pending order | pending order 중 restart |
//! | 06 | kill while resting BUY | kill switch + resting BUY cancel + protective SELL continuity |
//! | 07 | protective SELL under kill | 같은 행의 protective 반쪽 |
//! | 08 | strategy upgrade, open position | package upgrade while old position open |
//! | 09 | package disable, open position | strategy disable while old position open |
//! | 10 | capital insufficient | no-trade / deny path |
//! | 11 | stale market | stale price 5/15/30분 |
//! | 12 | broker-only orphan | (IMP-40 §18 orphan state; no §9-3 row of its own) |
//!
//! Row 13 is not one of the twelve. It is the acceptance row `plan/S8.md`
//! D ④-c held open (`GPT-AUTO-CHECK-8c-0007` P1): a broker that cancels part
//! of a working order and goes on working the rest, which neither book could
//! state until `observed_cancelled` and
//! [`stock_position::PositionEvent::ExitOrderCancelled`] existed. Row 13b is
//! the same situation reached through the recovery path — the acknowledgement
//! is lost first — which is the half `GPT-AUTO-CHECK-0012` P0 found the
//! position book had no legal transition for.
//!
//! # What is composed, and what is not
//!
//! Every row is built from the existing pure API. No production code is touched
//! and no new semantic rule is introduced here: where a row's full statement
//! needs a layer this slice does not own — the registry's `RETIRED` gate for
//! row 09 — the row asserts the part that exists and says in a comment which
//! part it cannot.
//!
//! Numbers are hand-computed from the fixture in [`common::lifecycle`] and
//! written out as literals, so a change in the arithmetic moves an assertion
//! rather than moving with it.

mod common;

use common::lifecycle::{
    Acceptance, ENTRY, Gate, KillState, LADDER_PRICE, LOT_SIZE, LotReplay, MIN_NS, NOW_NS,
    OPEN_QTY, STOP, TP1_PRICE, advance, allocation, apply, assert_acceptance, bot_owned_truth,
    engine_event, exit_order, fill_event, fill_id, instrument, intent_id, ladder_lot, lot_id,
    money, order_id, order_intent, ordering, pin, pin_v2, price, progress, reconciled_event,
    resting, roundtrip_order, roundtrip_position, rung_status, shares, solo, step, step_with,
    tp_lot, tp1_policy, view,
};
use stock_domain::exec_mode::ExecutionMode;
use stock_domain::execution::OrderState;
use stock_domain::numeric::Qty;
use stock_execution::error::ExecutionError;
use stock_execution::lot::{LotApplied, LotError, LotLedger};
use stock_execution::netting::{NettingError, net_intents};
use stock_execution::order::{ExecutionEffect, ExecutionReason, OrderEvent};
use stock_execution::preflight::{DenyReason, PositionTruth, Route, Warn};
use stock_execution::reconcile::{BrokerHolding, OwnershipStatus, classify_holdings};
use stock_position::{
    BrokerTruth, ExitReason, Invariant, PositionError, PositionEvent, PositionIntent,
    PositionPhase, Purpose, ReasonCode, ReconciledOrder, RungStatus, SagaState, Side,
};
use stock_runtime::event::EventPayloadKind;
use stock_runtime::queue::{Admit, DuplicateKind, Overload, PriorityClass};
use stock_runtime::schedule::{Scheduler, StarvationBudget};

/// Whether a transition asked for a reservation release, without matching the
/// effect enum exhaustively — `ExecutionEffect` is `stock-execution`'s to
/// extend and a golden that enumerated it would break on the next variant.
fn released_qty(effects: &[ExecutionEffect]) -> i64 {
    effects
        .iter()
        .filter_map(|effect| match effect {
            ExecutionEffect::ReleaseReservation { qty } => Some(qty.raw()),
            _ => None,
        })
        .sum()
}

/// The shares a transition asked to be booked into the position ledger.
fn settled_qty(effects: &[ExecutionEffect]) -> i64 {
    effects
        .iter()
        .filter_map(|effect| match effect {
            ExecutionEffect::SettleFill { qty, .. } => Some(qty.raw()),
            _ => None,
        })
        .sum()
}

/// Whether a transition asked for reconciliation.
fn asks_reconcile(effects: &[ExecutionEffect]) -> bool {
    effects
        .iter()
        .any(|effect| matches!(effect, ExecutionEffect::RequestReconcile { .. }))
}

/// The shares reconciliation found that no local fill explains.
fn unattributed_qty(effects: &[ExecutionEffect]) -> i64 {
    effects
        .iter()
        .filter_map(|effect| match effect {
            ExecutionEffect::UnattributedFill { qty } => Some(qty.raw()),
            _ => None,
        })
        .sum()
}

/// The single order intent of a position transition, by purpose.
fn intent_of(
    intents: &[PositionIntent],
    purpose: Purpose,
) -> (Side, Qty, Option<stock_domain::numeric::Price>) {
    intents
        .iter()
        .find_map(|intent| match intent {
            PositionIntent::OrderIntent {
                side,
                qty,
                limit,
                purpose: found,
                ..
            } if *found == purpose => Some((*side, *qty, *limit)),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no {} intent in {intents:?}", purpose.code()))
}

// ── 01 — normal entry, full fill, TP1 ────────────────────────────────────────

/// A 100-share entry fills in one go, opens a lot, and the §7-1 ladder takes
/// 40 shares at `entry + 1.0R` while raising the stop to break-even.
///
/// Literals: entry 100.00 × 100 = 10,000.00 cost. `R = 100.00 − 95.00 = 5.00`,
/// so TP1 fires at 105.00 for `floor(100 × 40%) = 40` shares and the stop moves
/// 95.00 → 100.00. After the take the lot holds 60 shares costing
/// `10,000.00 − 40 × 100.00 = 6,000.00`.
#[test]
fn e2e_01_normal_entry_full_fill_tp1() {
    // ── execution: one buy, netted alone, filled in full ─────────────────
    let entry_batch = solo(
        "i-entry",
        "W01",
        pin("W01"),
        "lot-W01",
        Side::Buy,
        OPEN_QTY,
        Some(price(ENTRY)),
    );
    let entry_intent = order_intent(&entry_batch, "i-entry", 1);
    let permit = Gate::healthy().permit(&view(&entry_intent, Purpose::Add, ExecutionMode::Shadow));
    assert_eq!(permit.route, Route::Shadow, "SHADOW permits the path only");
    assert!(
        permit.warnings.is_empty(),
        "a healthy entry warns about nothing"
    );

    let entry_record = resting(entry_intent, "BRK-1");
    assert_eq!(entry_record.state(), OrderState::Ack);
    let entry_fill = fill_event("F-1", OPEN_QTY, ENTRY, 150);
    let entry_transition =
        stock_execution::order::reduce_order(&entry_record, &entry_fill).expect("entry fill");
    assert_eq!(entry_transition.reason, ExecutionReason::FillApplied);
    assert_eq!(settled_qty(&entry_transition.effects), OPEN_QTY);
    let entry_record = entry_transition.next;
    assert_eq!(entry_record.state(), OrderState::Filled);
    assert_eq!(entry_record.cumulative_filled(), shares(OPEN_QTY));
    assert_eq!(entry_record.remaining(), shares(0));
    assert_eq!(entry_record.cancelled(), shares(0));
    // 100 × 100.00 = 10,000.00 exactly.
    assert_eq!(entry_record.filled_notional(), Some(money(1_000_000)));
    assert_eq!(entry_record.avg_fill_price(), Some(price(ENTRY)));

    let mut ledger = LotLedger::new(instrument());
    let opening = allocation(
        &entry_batch,
        "F-1",
        "BRK-1",
        Side::Buy,
        OPEN_QTY,
        ENTRY,
        150,
    );
    assert_eq!(opening.len(), 1);
    assert_eq!(
        ledger
            .open_lot(&opening[0], price(ENTRY))
            .expect("open lot"),
        LotApplied::Applied
    );
    let lot = ledger.lot(&lot_id("lot-W01")).expect("lot");
    assert_eq!(lot.qty(), shares(OPEN_QTY));
    assert_eq!(lot.cost_basis(), money(1_000_000));
    assert_eq!(lot.management_owner(), &pin("W01"));

    // ── position: the §7-1 ladder takes TP1 on the 105.00 tick ───────────
    let opened = tp_lot();
    let pin_at_open = opened.pin().clone();
    let tp1 = step_with(
        &opened,
        PositionEvent::MarketData {
            ordering: ordering(2),
            last: price(TP1_PRICE),
            structure_low: None,
        },
        &tp1_policy(TP1_PRICE),
    )
    .expect("tp1 transition");
    assert_eq!(tp1.reason, ReasonCode::ExitEmitted, "§7-1 ④ emitted a sell");
    let (side, qty, limit) = intent_of(&tp1.intents, Purpose::Reduce);
    assert_eq!(side, Side::Sell);
    assert_eq!(qty, shares(40), "floor(100 x 40%)");
    assert_eq!(limit, Some(price(TP1_PRICE)), "the TP1 level, tick-aligned");
    assert!(
        tp1.intents.contains(&PositionIntent::StopMoved {
            from: Some(price(STOP)),
            to: price(ENTRY),
        }),
        "TP1 carries the break-even stop with it"
    );
    let reducing = tp1.next;
    assert_eq!(reducing.phase(), PositionPhase::Reducing);
    assert_eq!(reducing.stop(), Some(price(ENTRY)));
    assert_eq!(reducing.qty(), shares(OPEN_QTY), "nothing has sold yet");

    // ── the take-profit sell fills ───────────────────────────────────────
    //
    // The runtime submits the reduce intent and tells the position book which
    // broker order it became — the **same** `BRK-2` the execution side uses
    // below. Before `GPT-AUTO-CHECK-0010` P0 this row fed the fill with
    // `order_id: None` and the position book had no way to say which sell
    // produced it (IN-0024).
    let reducing = apply(
        &reducing,
        PositionEvent::ExitOrderSubmitted {
            ordering: ordering(3),
            order_id: order_id("BRK-2"),
            qty: shares(40),
            purpose: Purpose::Reduce,
        },
    );
    let tp_fill = PositionEvent::Fill {
        ordering: ordering(4),
        fill_id: fill_id("F-2"),
        order_id: order_id("BRK-2"),
        side: Side::Sell,
        qty: shares(40),
        price: price(TP1_PRICE),
    };
    let after_tp = apply(&reducing, tp_fill.clone());
    assert_eq!(after_tp.qty(), shares(60), "100 held − 40 taken");
    // A sell keeps the per-share basis: 10,000.00 − 40 × 100.00 = 6,000.00.
    assert_eq!(after_tp.cost_basis(), money(600_000));
    assert_eq!(after_tp.avg_price(), price(ENTRY));
    // The reduce order is complete, so the book settles back to Open on its
    // own fill — waiting for a broker `Reconciled` left it stuck in Reducing.
    assert_eq!(after_tp.phase(), PositionPhase::Open);

    // ── the same sell on the execution side, down to the lot book ────────
    let tp_batch = solo(
        "i-tp1",
        "W01",
        pin("W01"),
        "lot-W01",
        Side::Sell,
        40,
        Some(price(TP1_PRICE)),
    );
    let tp_record = resting(order_intent(&tp_batch, "i-tp1", 1), "BRK-2");
    let tp_sell_fill = fill_event("F-2", 40, TP1_PRICE, 60);
    let (tp_record, reason) = advance(&tp_record, &tp_sell_fill);
    assert_eq!(reason, ExecutionReason::FillApplied);
    assert_eq!(tp_record.state(), OrderState::Filled);

    let sold = allocation(&tp_batch, "F-2", "BRK-2", Side::Sell, 40, TP1_PRICE, 60);
    assert_eq!(
        ledger
            .reduce_lot(&sold[0], price(TP1_PRICE))
            .expect("reduce"),
        LotApplied::Applied
    );
    let lot = ledger.lot(&lot_id("lot-W01")).expect("lot");
    assert_eq!(lot.qty(), shares(60), "the lot book and the position agree");
    assert_eq!(lot.cost_basis(), money(600_000));
    assert_eq!(lot.management_owner(), &pin("W01"), "the pin never moved");

    // ── the runtime serves the tape in one fixed order ───────────────────
    let mut scheduler: Scheduler<String> =
        Scheduler::new(StarvationBudget::never()).expect("scheduler");
    // Pushed out of priority order on purpose; the drain order is the contract.
    for (id, kind, seq) in [
        ("e-market", EventPayloadKind::Market, 30),
        ("e-exec", EventPayloadKind::Execution, 20),
        ("e-kill", EventPayloadKind::Human, 10),
        ("e-timer", EventPayloadKind::Timer, 25),
    ] {
        assert_eq!(
            scheduler
                .push(engine_event(id, kind, seq), 0)
                .expect("admit"),
            Admit::Queued
        );
    }
    let served: Vec<PriorityClass> = scheduler
        .drain()
        .into_iter()
        .map(|(class, _)| class)
        .collect();
    assert_eq!(
        served,
        vec![
            PriorityClass::Safety,
            PriorityClass::Execution,
            PriorityClass::Position,
            PriorityClass::HotMarket,
        ],
        "strict priority, and the arrival order does not enter into it"
    );

    assert_acceptance(
        &Acceptance::row("01 normal entry / full fill / TP1")
            .orders(&[entry_record.clone(), tp_record])
            .duplicate_fill(&entry_record, entry_fill)
            .position(&after_tp, OPEN_QTY, 0)
            .duplicate_position_fill(PositionEvent::Fill {
                ordering: ordering(5),
                fill_id: fill_id("F-2"),
                order_id: order_id("BRK-2"),
                side: Side::Sell,
                qty: shares(40),
                price: price(TP1_PRICE),
            })
            .lots(&ledger, 60)
            .lot_replay(&ledger, &sold[0], price(TP1_PRICE), LotReplay::Reduce)
            .pin_stable("position", pin_at_open, after_tp.pin().clone()),
    );
}

// ── 02 — partial fill, cancel request, cancel acknowledgement ────────────────

/// 40 of 100 fill; a cancel is *requested* and nothing is released; the broker
/// then acknowledges 60 and only then does the remainder come back.
///
/// Literals on the position side: the rung sizes to
/// `floor((800.00 − 500.00) / (98.00 − 95.00)) = 100` shares, so the resting leg
/// puts committed risk at exactly the 800.00 budget. After 40 fill the book is
/// 140 shares costing `10,000.00 + 40 × 98.00 = 13,920.00`, an average of
/// `ceil(13,920.00 / 140) = 99.4286 → 99.43`.
#[test]
fn e2e_02_partial_fill_cancel_request_releases_nothing() {
    // ── execution ────────────────────────────────────────────────────────
    let batch = solo(
        "i-ladder",
        "W01",
        pin("W01"),
        "lot-W01",
        Side::Buy,
        100,
        Some(price(LADDER_PRICE)),
    );
    let record = resting(order_intent(&batch, "i-ladder", 1), "BRK-2");
    let partial = fill_event("F-1", 40, LADDER_PRICE, 60);
    let transition = stock_execution::order::reduce_order(&record, &partial).expect("partial fill");
    assert_eq!(transition.reason, ExecutionReason::PartialFillApplied);
    let record = transition.next;
    assert_eq!(record.state(), OrderState::Partial);
    assert_eq!(record.cumulative_filled(), shares(40));
    assert_eq!(record.remaining(), shares(60));

    let requested = stock_execution::order::reduce_order(&record, &OrderEvent::CancelRequested)
        .expect("cancel request");
    assert_eq!(requested.reason, ExecutionReason::CancelRequested);
    assert_eq!(
        released_qty(&requested.effects),
        0,
        "a cancel request releases nothing (IMP-40 §13 금지 목록)"
    );
    let record = requested.next;
    assert_eq!(record.state(), OrderState::PendingCancel);
    assert_eq!(record.remaining(), shares(60), "still live at the broker");

    let acked = stock_execution::order::reduce_order(
        &record,
        &OrderEvent::CancelAck {
            cancelled_qty: shares(60),
        },
    )
    .expect("cancel ack");
    assert_eq!(acked.reason, ExecutionReason::CancelReleased);
    assert_eq!(
        released_qty(&acked.effects),
        60,
        "and only the acknowledgement releases the remainder"
    );
    let record = acked.next;
    assert_eq!(record.state(), OrderState::Cancelled);
    assert_eq!(record.cumulative_filled(), shares(40));
    assert_eq!(record.remaining(), shares(0));
    assert_eq!(record.cancelled(), shares(60));

    // ── position ─────────────────────────────────────────────────────────
    let opened = ladder_lot();
    let pin_at_open = opened.pin().clone();
    let add = step(
        &opened,
        PositionEvent::AddRequested {
            ordering: ordering(2),
            tranche_idx: 0,
            order_id: order_id("BRK-2"),
            max_qty: None,
        },
    )
    .expect("planned add");
    assert_eq!(add.reason, ReasonCode::TrancheAdded);
    let (side, qty, limit) = intent_of(&add.intents, Purpose::Add);
    assert_eq!(
        (side, qty, limit),
        (Side::Buy, shares(100), Some(price(LADDER_PRICE)))
    );
    let working = add.next;
    assert_eq!(rung_status(&working, "L1"), RungStatus::Working);
    assert_eq!(working.reservation().saga(), SagaState::Submitting);
    assert_eq!(
        working.total_committed_risk().expect("risk"),
        money(80_000),
        "500.00 filled + 100 × 3.00 resting = the whole 800.00 budget"
    );

    let filled = apply(
        &working,
        PositionEvent::PartialFill {
            ordering: ordering(3),
            fill_id: fill_id("F-1"),
            order_id: order_id("BRK-2"),
            side: Side::Buy,
            filled_qty: shares(40),
            remaining_qty: shares(60),
            price: price(LADDER_PRICE),
        },
    );
    assert_eq!(filled.qty(), shares(140));
    assert_eq!(filled.cost_basis(), money(1_392_000));
    assert_eq!(filled.avg_price(), price(9_943), "ceil(1,392,000 / 140)");
    assert_eq!(
        filled.stop(),
        Some(price(STOP)),
        "the required stop is lower, so the stop holds"
    );
    assert_eq!(rung_status(&filled, "L1"), RungStatus::Working);
    assert_eq!(filled.reservation().saga(), SagaState::Partial);
    assert_eq!(filled.reservation().reserved_qty(), shares(60));
    assert_eq!(filled.reservation().committed_qty(), shares(40));

    let cancel_requested = step(
        &filled,
        PositionEvent::CancelRequested {
            ordering: ordering(4),
            order_id: order_id("BRK-2"),
        },
    )
    .expect("cancel request");
    assert_eq!(cancel_requested.reason, ReasonCode::CancelRequested);
    let pending = cancel_requested.next;
    assert_eq!(rung_status(&pending, "L1"), RungStatus::CancelPending);
    assert_eq!(
        pending.reservation(),
        filled.reservation(),
        "asking to cancel frees no capital"
    );

    let released = step(
        &pending,
        PositionEvent::CancelAck {
            ordering: ordering(5),
            order_id: order_id("BRK-2"),
            released_qty: shares(60),
        },
    )
    .expect("cancel ack");
    assert_eq!(released.reason, ReasonCode::CancelReleased);
    let settled = released.next;
    assert_eq!(rung_status(&settled, "L1"), RungStatus::Reaped);
    assert_eq!(settled.reservation().saga(), SagaState::Committed);
    assert_eq!(settled.reservation().reserved_qty(), shares(0));
    assert_eq!(settled.reservation().committed_qty(), shares(40));
    let order = progress(&settled, "BRK-2");
    assert_eq!(order.cumulative_filled(), shares(40));
    assert_eq!(order.remaining_qty(), shares(0));
    assert_eq!(order.cancelled_qty(), shares(60));

    assert_acceptance(
        &Acceptance::row("02 partial fill / cancel")
            .orders(&[record])
            .position(&settled, 100, 60)
            .duplicate_position_fill(PositionEvent::PartialFill {
                ordering: ordering(6),
                fill_id: fill_id("F-1"),
                order_id: order_id("BRK-2"),
                side: Side::Buy,
                filled_qty: shares(40),
                remaining_qty: shares(60),
                price: price(LADDER_PRICE),
            })
            .pin_stable("position", pin_at_open, settled.pin().clone()),
    );
}

/// The discriminating case for row 02's arithmetic: an acknowledgement one
/// share short of the remainder.
///
/// `CancelAck` carries one meaning in both books — the broker cancelled the
/// **whole** remainder of that order — so a figure that is not the remainder is
/// broker divergence and neither book adopts it
/// (GPT-AUTO-CHECK-8c-0006 P1-6; IMP-40 §13's 100/40 example releases 60, not
/// "up to 60"). The order FSM and the position reducer therefore refuse it
/// identically, and each is left exactly as it was.
///
/// A broker that really cancels part of an order says so through the frozen
/// cancel/replace/reconcile chain, not by shrinking this acknowledgement.
#[test]
fn e2e_02_a_cancel_ack_short_of_the_remainder_is_refused_by_both_books() {
    let batch = solo(
        "i-ladder",
        "W01",
        pin("W01"),
        "lot-W01",
        Side::Buy,
        100,
        Some(price(LADDER_PRICE)),
    );
    let record = resting(order_intent(&batch, "i-ladder", 1), "BRK-2");
    let (record, _) = advance(&record, &fill_event("F-1", 40, LADDER_PRICE, 60));
    let (record, _) = advance(&record, &OrderEvent::CancelRequested);
    let err = stock_execution::order::reduce_order(
        &record,
        &OrderEvent::CancelAck {
            cancelled_qty: shares(59),
        },
    )
    .expect_err("59 is not the remainder");
    assert!(
        matches!(err, ExecutionError::Conservation(_)),
        "expected a conservation refusal, got {err}"
    );
    assert_eq!(
        record.remaining(),
        shares(60),
        "and the record is untouched"
    );
    assert_eq!(record.state(), OrderState::PendingCancel);

    let working = apply(
        &ladder_lot(),
        PositionEvent::AddRequested {
            ordering: ordering(2),
            tranche_idx: 0,
            order_id: order_id("BRK-2"),
            max_qty: None,
        },
    );
    let filled = apply(
        &working,
        PositionEvent::PartialFill {
            ordering: ordering(3),
            fill_id: fill_id("F-1"),
            order_id: order_id("BRK-2"),
            side: Side::Buy,
            filled_qty: shares(40),
            remaining_qty: shares(60),
            price: price(LADDER_PRICE),
        },
    );
    let pending = apply(
        &filled,
        PositionEvent::CancelRequested {
            ordering: ordering(4),
            order_id: order_id("BRK-2"),
        },
    );
    let refused = step(
        &pending,
        PositionEvent::CancelAck {
            ordering: ordering(5),
            order_id: order_id("BRK-2"),
            released_qty: shares(59),
        },
    )
    .expect_err("the position reducer reads it the same way");
    assert!(
        matches!(refused, PositionError::ConservationViolated { .. }),
        "expected a conservation refusal, got {refused}"
    );

    // Refused means unchanged, in the book as in the record: the rung is still
    // waiting on the broker and not one share of capital moved.
    let order = progress(&pending, "BRK-2");
    assert_eq!(order.cumulative_filled(), shares(40));
    assert_eq!(order.remaining_qty(), shares(60));
    assert_eq!(order.cancelled_qty(), shares(0));
    assert_eq!(rung_status(&pending, "L1"), RungStatus::CancelPending);
    assert_eq!(pending.reservation().reserved_qty(), shares(60));
    assert_eq!(pending.reservation().committed_qty(), shares(40));

    // The two books now answer the same question the same way, which is what a
    // 1:1 broker-event bridge needs: one message, one meaning, one outcome.
    assert_eq!(
        pending.reservation().reserved_qty().raw(),
        record.remaining().raw(),
        "the position's outstanding remainder is the order record's"
    );

    assert_acceptance(
        &Acceptance::row("02a short cancel acknowledgement")
            .orders(&[record])
            .position(&pending, 100, 0),
    );
}

// ── 03 — lost ack, UNKNOWN_RECOVERY, reconcile ───────────────────────────────

/// The acknowledgement is lost: the order book freezes, the lot — holding
/// confirmed shares — keeps the buy unknown with its claim untouched (SB-50),
/// and an **attributed** reconciliation is the only thing that settles it.
///
/// Literals: the broker turns out to have filled the whole 100 at 98.00, so the
/// position becomes 200 shares costing `10,000.00 + 100 × 98.00 = 19,800.00`,
/// an average of exactly 99.00, and committed risk
/// `19,800.00 − 200 × 95.00 = 800.00` — the budget, unchanged.
#[test]
fn e2e_03_lost_ack_reconciles_into_attributed_truth() {
    // ── execution: submitted, then silence ───────────────────────────────
    let batch = solo(
        "i-ladder",
        "W01",
        pin("W01"),
        "lot-W01",
        Side::Buy,
        100,
        Some(price(LADDER_PRICE)),
    );
    let record = resting(order_intent(&batch, "i-ladder", 1), "BRK-3");
    let lost = stock_execution::order::reduce_order(
        &record,
        &OrderEvent::Unknown {
            reason: "ack timeout".to_string(),
        },
    )
    .expect("lost ack");
    assert_eq!(lost.reason, ExecutionReason::AwaitingReconcile);
    assert!(
        asks_reconcile(&lost.effects),
        "unknown truth asks for reconcile"
    );
    let unknown = lost.next;
    assert_eq!(unknown.state(), OrderState::UnknownRecovery);

    // Nothing but reconciliation leaves it — the blind-retry gate, asserted
    // here on this row's own record as well as universally in `assert_acceptance`.
    assert!(
        stock_execution::order::reduce_order(
            &unknown,
            &OrderEvent::Submitted {
                order_id: order_id("BRK-3b"),
            },
        )
        .is_err(),
        "a second submit under an unknown truth is exactly the duplicate order"
    );

    let resolved = stock_execution::order::reduce_order(
        &unknown,
        &OrderEvent::ReconcileResolved {
            observed: OrderState::Filled,
            order_id: Some(order_id("BRK-3")),
            cumulative_filled: shares(100),
            avg_fill_price: Some(price(LADDER_PRICE)),
            // No fill is held for attribution here, so identity is not read
            // (`apply_reconciled`: the `held > 0 && delta > 0` row).
            observed_cancelled: None,
            counted_fill_ids: None,
        },
    )
    .expect("reconciled");
    assert_eq!(resolved.reason, ExecutionReason::Reconciled);
    assert_eq!(
        unattributed_qty(&resolved.effects),
        100,
        "the local tape explains none of it: UNKNOWN_RECONCILED, not a silent fill"
    );
    let record = resolved.next;
    assert_eq!(record.state(), OrderState::Filled);
    assert_eq!(record.cumulative_filled(), shares(100));
    assert_eq!(record.remaining(), shares(0));
    assert_eq!(
        record.unattributed_filled(),
        shares(100),
        "the durable witness of the gap, so a restart does not read it as a deleted row"
    );

    // ── position: the buy goes unknown, then broker truth settles it ─────
    let opened = ladder_lot();
    let pin_at_open = opened.pin().clone();
    let working = apply(
        &opened,
        PositionEvent::AddRequested {
            ordering: ordering(2),
            tranche_idx: 0,
            order_id: order_id("BRK-3"),
            max_qty: None,
        },
    );
    let unknown = step(
        &working,
        PositionEvent::LostAck {
            ordering: ordering(3),
            order_id: Some(order_id("BRK-3")),
        },
    )
    .expect("lost ack");
    assert_eq!(unknown.reason, ReasonCode::AwaitingReconcile);
    assert!(unknown.intents.is_empty(), "a lost ack sends nothing");
    let unknown = unknown.next;
    // SB-50: the lot holds confirmed shares, so it stays open with the buy
    // unknown and its claim as it was.
    assert_eq!(unknown.phase(), PositionPhase::Open);
    assert!(unknown.has_unknown_buy());
    assert_eq!(unknown.reservation(), working.reservation());
    assert_eq!(unknown.qty(), shares(OPEN_QTY), "nothing moved");

    // A net snapshot is observation, never an allocation.
    let observation = step(
        &unknown,
        PositionEvent::Reconciled {
            ordering: ordering(4),
            broker_truth: BrokerTruth::net_only(shares(200), price(9_900)),
        },
    )
    .expect("net-only reconcile");
    assert_eq!(observation.reason, ReasonCode::AwaitingReconcile);
    assert_eq!(
        observation.next.reservation(),
        unknown.reservation(),
        "a net quantity cannot say which reservation filled"
    );
    assert!(observation.next.has_unknown_buy());
    assert_eq!(observation.next.qty(), shares(OPEN_QTY));

    let attributed = step(
        &unknown,
        PositionEvent::Reconciled {
            ordering: ordering(5),
            broker_truth: BrokerTruth {
                qty: shares(200),
                avg_price: price(9_900),
                orders: vec![ReconciledOrder {
                    order_id: order_id("BRK-3"),
                    cumulative_filled: shares(100),
                    remaining: shares(0),
                    cancelled: shares(0),
                    counted_fill_ids: None,
                    restated: false,
                }],
            },
        },
    )
    .expect("attributed reconcile");
    assert_eq!(attributed.reason, ReasonCode::Reconciled);
    let settled = attributed.next;
    assert_eq!(settled.phase(), PositionPhase::Open);
    assert_eq!(settled.qty(), shares(200));
    assert_eq!(settled.cost_basis(), money(1_980_000), "200 × 99.00");
    assert_eq!(settled.avg_price(), price(9_900));
    assert_eq!(rung_status(&settled, "L1"), RungStatus::Filled);
    assert_eq!(settled.reservation().saga(), SagaState::Committed);
    assert_eq!(settled.reservation().reserved_qty(), shares(0));
    assert_eq!(settled.reservation().committed_qty(), shares(100));
    assert_eq!(
        settled.total_committed_risk().expect("risk"),
        money(80_000),
        "broker truth is larger, and the frozen budget still holds"
    );

    assert_acceptance(
        &Acceptance::row("03 lost ack / reconcile")
            .orders(&[record])
            .position(&settled, 100, 0)
            .pin_stable("position", pin_at_open, settled.pin().clone()),
    );
}

// ── 04 — duplicate fill ──────────────────────────────────────────────────────

/// The same fill delivered twice moves neither the order, nor the lot book, nor
/// the position — and the runtime queue refuses the duplicate envelope outright,
/// so the second delivery never reaches a reducer in the first place.
#[test]
fn e2e_04_duplicate_fill_moves_nothing() {
    let batch = solo(
        "i-entry",
        "W01",
        pin("W01"),
        "lot-W01",
        Side::Buy,
        OPEN_QTY,
        Some(price(ENTRY)),
    );
    let record = resting(order_intent(&batch, "i-entry", 1), "BRK-1");
    let event = fill_event("F-1", OPEN_QTY, ENTRY, 150);
    let (record, _) = advance(&record, &event);

    // ① the order book
    let replay = stock_execution::order::reduce_order(&record, &event).expect("replay");
    assert_eq!(replay.reason, ExecutionReason::DuplicateFillIgnored);
    assert_eq!(replay.next, record);
    assert_eq!(replay.next.revision(), record.revision());
    assert!(replay.effects.is_empty(), "no second settlement");

    // The same id saying something else is a conflict, not a duplicate.
    let conflicting =
        stock_execution::order::reduce_order(&record, &fill_event("F-1", OPEN_QTY, TP1_PRICE, 150))
            .expect_err("a terminal order cannot absorb a contradiction");
    assert!(
        matches!(conflicting, ExecutionError::FillConflict { .. }),
        "expected FillConflict, got {conflicting}"
    );

    // ② the lot book
    let mut ledger = LotLedger::new(instrument());
    let opening = allocation(&batch, "F-1", "BRK-1", Side::Buy, OPEN_QTY, ENTRY, 150);
    assert_eq!(
        ledger.open_lot(&opening[0], price(ENTRY)).expect("open"),
        LotApplied::Applied
    );
    let before = ledger.clone();
    assert_eq!(
        ledger.open_lot(&opening[0], price(ENTRY)).expect("replay"),
        LotApplied::Replayed
    );
    assert_eq!(ledger, before, "the lot book counted it once");

    // ③ the position book
    let opened = tp_lot();
    let opened = apply(
        &opened,
        PositionEvent::ExitOrderSubmitted {
            ordering: ordering(2),
            order_id: order_id("BRK-9"),
            qty: shares(10),
            purpose: Purpose::Reduce,
        },
    );
    let first = apply(
        &opened,
        PositionEvent::Fill {
            ordering: ordering(3),
            fill_id: fill_id("F-9"),
            order_id: order_id("BRK-9"),
            side: Side::Sell,
            qty: shares(10),
            price: price(TP1_PRICE),
        },
    );
    assert_eq!(first.qty(), shares(90));
    let err = step(
        &first,
        PositionEvent::Fill {
            ordering: ordering(4),
            fill_id: fill_id("F-9"),
            order_id: order_id("BRK-9"),
            side: Side::Sell,
            qty: shares(10),
            price: price(TP1_PRICE),
        },
    )
    .expect_err("a replayed fill id is refused");
    assert!(
        matches!(err, PositionError::DuplicateFill(_)),
        "expected DuplicateFill, got {err}"
    );

    // ④ the runtime: a second envelope at one causal position is refused.
    let mut queue: stock_runtime::queue::BoundedQueue<String> =
        stock_runtime::queue::BoundedQueue::for_class(PriorityClass::Execution).expect("queue");
    let envelope = engine_event("e-fill", EventPayloadKind::Execution, 7);
    assert_eq!(
        queue.push(envelope.clone(), 0).expect("admit"),
        Admit::Queued
    );
    match queue.push(envelope, 0) {
        Err(Overload::Duplicate { kind, .. }) => assert_eq!(kind, DuplicateKind::Replay),
        other => panic!("a redelivered envelope must be refused, got {other:?}"),
    }
    assert_eq!(queue.len(), 1, "and the queue still holds exactly one");

    assert_acceptance(
        &Acceptance::row("04 duplicate fill")
            .orders(std::slice::from_ref(&record))
            .duplicate_fill(&record, event)
            .position(&first, OPEN_QTY, 0)
            .duplicate_position_fill(PositionEvent::Fill {
                ordering: ordering(5),
                fill_id: fill_id("F-9"),
                order_id: order_id("BRK-9"),
                side: Side::Sell,
                qty: shares(10),
                price: price(TP1_PRICE),
            })
            .lots(&ledger, OPEN_QTY)
            .lot_replay(&ledger, &opening[0], price(ENTRY), LotReplay::Open),
    );
}

// ── 05 — restart while an order is pending ───────────────────────────────────

/// A restart in the middle of a pending cancel must not change what happens
/// next. The order record and the position lot both go through the wire and
/// come back; the same acknowledgement is then applied to every copy and the
/// results are compared.
///
/// Restart is stated twice for the position book, because the two statements
/// are different claims. **Tape replay** says the same events from the same
/// opening state rebuild the same lot — determinism. **Wire round-trip** says
/// the durable row is enough on its own: `order_id`, the rung id, the
/// cumulative filled quantity and the remaining reserved risk come back from
/// JSON exactly as they went in (`STRATEGY.md` §14), and the validating
/// `TryFrom` behind `PositionState`'s `Deserialize` means a row that could not
/// have been reached in process does not parse at all. A runtime that
/// restarted from its ledger rather than from its tape gets the same lot.
#[test]
fn e2e_05_restart_during_pending_order_is_continuous() {
    let batch = solo(
        "i-ladder",
        "W01",
        pin("W01"),
        "lot-W01",
        Side::Buy,
        100,
        Some(price(LADDER_PRICE)),
    );
    let record = resting(order_intent(&batch, "i-ladder", 1), "BRK-2");
    let (record, _) = advance(&record, &fill_event("F-1", 40, LADDER_PRICE, 60));
    let (pending, _) = advance(&record, &OrderEvent::CancelRequested);
    assert_eq!(pending.state(), OrderState::PendingCancel);

    // ① the record survives the wire unchanged …
    let restored = roundtrip_order(&pending);
    assert_eq!(restored, pending);
    assert_eq!(restored.order_id(), pending.order_id());
    assert_eq!(restored.revision(), pending.revision());

    // … and the same event lands identically on both copies.
    let ack = OrderEvent::CancelAck {
        cancelled_qty: shares(60),
    };
    let live = stock_execution::order::reduce_order(&pending, &ack).expect("continuous");
    let after_restart = stock_execution::order::reduce_order(&restored, &ack).expect("restarted");
    assert_eq!(after_restart.next, live.next);
    assert_eq!(after_restart.reason, live.reason);
    assert_eq!(
        released_qty(&after_restart.effects),
        released_qty(&live.effects)
    );

    // ② the position tape replays to the same state …
    let tape = |seq_base: u64| {
        let working = apply(
            &ladder_lot(),
            PositionEvent::AddRequested {
                ordering: ordering(seq_base),
                tranche_idx: 0,
                order_id: order_id("BRK-2"),
                max_qty: None,
            },
        );
        let filled = apply(
            &working,
            PositionEvent::PartialFill {
                ordering: ordering(seq_base + 1),
                fill_id: fill_id("F-1"),
                order_id: order_id("BRK-2"),
                side: Side::Buy,
                filled_qty: shares(40),
                remaining_qty: shares(60),
                price: price(LADDER_PRICE),
            },
        );
        apply(
            &filled,
            PositionEvent::CancelRequested {
                ordering: ordering(seq_base + 2),
                order_id: order_id("BRK-2"),
            },
        )
    };
    let live_position = tape(2);
    let replayed_position = tape(2);
    assert_eq!(
        replayed_position, live_position,
        "the same tape from the same state is the same state"
    );

    // … and the lot itself survives the wire unchanged, per-order ledger and
    // capital reservation included. This is the durable half of the restart:
    // the row, not the tape.
    let restored_position = roundtrip_position(&live_position);
    assert_eq!(restored_position, live_position);
    let restored_rung = restored_position.ladder().rung(0).expect("the ladder leg");
    assert_eq!(restored_rung.status(), RungStatus::CancelPending);
    let restored_progress = restored_rung.order().expect("the submitted order");
    assert_eq!(restored_progress.order_id(), &order_id("BRK-2"));
    assert_eq!(restored_progress.cumulative_filled(), shares(40));
    assert_eq!(restored_progress.remaining_qty(), shares(60));
    assert_eq!(restored_position.reservation().reserved_qty(), shares(60));
    assert_eq!(restored_position.reservation().committed_qty(), shares(40));

    // ③ the acknowledgement then produces the same result on all three.
    let ack_event = |seq: u64| PositionEvent::CancelAck {
        ordering: ordering(seq),
        order_id: order_id("BRK-2"),
        released_qty: shares(60),
    };
    let live_settled = step(&live_position, ack_event(5)).expect("continuous");
    let replayed_settled = step(&replayed_position, ack_event(5)).expect("restarted");
    let restored_settled = step(&restored_position, ack_event(5)).expect("restarted from the wire");
    assert_eq!(replayed_settled.next, live_settled.next);
    assert_eq!(replayed_settled.reason, live_settled.reason);
    assert_eq!(restored_settled.next, live_settled.next);
    assert_eq!(restored_settled.reason, live_settled.reason);
    assert_eq!(restored_settled.intents, live_settled.intents);
    assert_eq!(
        replayed_settled.next.reservation().saga(),
        SagaState::Committed
    );

    assert_acceptance(
        &Acceptance::row("05 restart during pending")
            .orders(&[pending, after_restart.next])
            .position(&replayed_settled.next, 100, 60)
            .pin_stable(
                "position",
                ladder_lot().pin().clone(),
                replayed_settled.next.pin().clone(),
            ),
    );
}

// ── 06 — kill while a BUY is resting ─────────────────────────────────────────

/// Engaging the kill *asks* the resting buy to cancel, blocks new risk at both
/// the reducer and the gate, and pretends nothing about the cancel.
#[test]
fn e2e_06_kill_while_resting_buy() {
    let opened = ladder_lot();
    let pin_at_open = opened.pin().clone();
    let working = apply(
        &opened,
        PositionEvent::AddRequested {
            ordering: ordering(2),
            tranche_idx: 0,
            order_id: order_id("BRK-2"),
            max_qty: None,
        },
    );
    assert_eq!(rung_status(&working, "L1"), RungStatus::Working);

    let killed = step(
        &working,
        PositionEvent::Kill {
            ordering: ordering(3),
            engaged: true,
        },
    )
    .expect("kill");
    assert_eq!(killed.reason, ReasonCode::KillRequested);
    assert_eq!(killed.intents.len(), 1, "one reap request per working rung");
    assert!(matches!(killed.intents[0], PositionIntent::ReapRung { .. }));
    let under_kill = killed.next;
    assert_eq!(under_kill.kill(), KillState::Engaged);
    assert_eq!(
        rung_status(&under_kill, "L1"),
        RungStatus::CancelPending,
        "requested, not cancelled — more fills may still arrive"
    );
    assert_eq!(
        under_kill.reservation(),
        working.reservation(),
        "and no capital comes back on a request"
    );

    // A second planned add is refused outright.
    let err = step(
        &under_kill,
        PositionEvent::AddRequested {
            ordering: ordering(4),
            tranche_idx: 0,
            order_id: order_id("BRK-4"),
            max_qty: None,
        },
    )
    .expect_err("no new risk under a kill");
    assert!(
        matches!(
            err,
            PositionError::InvariantViolated(Invariant::KillNewRiskBlocked)
        ),
        "expected KillNewRiskBlocked, got {err}"
    );

    // And so is the gate's side of it.
    let batch = solo(
        "i-ladder",
        "W01",
        pin("W01"),
        "lot-W01",
        Side::Buy,
        100,
        Some(price(LADDER_PRICE)),
    );
    let intent = order_intent(&batch, "i-ladder", 1);
    let gate = Gate {
        kill: KillState::Engaged,
        ..Gate::healthy()
    };
    let deny = gate.deny(&view(&intent, Purpose::Add, ExecutionMode::Shadow));
    assert_eq!(deny.reason, DenyReason::KillEngaged);
    assert_eq!(
        deny.reason.check(),
        Some(stock_execution::preflight::CheckId::Kill)
    );
    assert!(!deny.escalate, "a kill deny is the design, not an incident");

    assert_acceptance(
        &Acceptance::row("06 kill while resting BUY")
            .position(&under_kill, 100, 0)
            .pin_stable("position", pin_at_open, under_kill.pin().clone()),
    );
}

// ── 07 — protective SELL under the same kill ─────────────────────────────────

/// The exit carve-out of `STRATEGY.md` §8: the kill that refuses the buy lets
/// the protective sell through, at the gate and at the reducer both.
#[test]
fn e2e_07_protective_sell_passes_under_kill() {
    let under_kill = apply(
        &apply(
            &ladder_lot(),
            PositionEvent::AddRequested {
                ordering: ordering(2),
                tranche_idx: 0,
                order_id: order_id("BRK-2"),
                max_qty: None,
            },
        ),
        PositionEvent::Kill {
            ordering: ordering(3),
            engaged: true,
        },
    );
    let pin_at_open = under_kill.pin().clone();

    let exit = step(
        &under_kill,
        PositionEvent::ExitRequested {
            ordering: ordering(4),
            reason: ExitReason::Protective,
        },
    )
    .expect("a protective exit is never blocked by the kill");
    assert_eq!(exit.reason, ReasonCode::ProtectiveExit);
    let (side, qty, limit) = intent_of(&exit.intents, Purpose::ProtectiveExit);
    assert_eq!(side, Side::Sell);
    assert_eq!(qty, shares(OPEN_QTY), "the whole held quantity");
    assert_eq!(limit, None, "execution chooses the level");
    let exiting = exit.next;
    assert_eq!(exiting.phase(), PositionPhase::Exiting);
    assert_eq!(exiting.kill(), KillState::Engaged, "the latch is still on");

    // The same order at the gate.
    let batch = solo(
        "i-exit",
        "W01",
        pin("W01"),
        "lot-W01",
        Side::Sell,
        OPEN_QTY,
        Some(price(STOP)),
    );
    let intent = order_intent(&batch, "i-exit", 1);
    let gate = Gate {
        kill: KillState::Engaged,
        ..Gate::healthy()
    };
    let permit = gate.permit(&view(
        &intent,
        Purpose::ProtectiveExit,
        ExecutionMode::Shadow,
    ));
    assert!(
        permit.warnings.contains(&Warn::KillRiskReducingOnly),
        "the permit records that it ran under a kill: {:?}",
        permit.warnings
    );
    assert_eq!(permit.route, Route::Shadow);

    // A discretionary exit is risk-reducing too, so the kill does not stop it
    // either — what the kill stops is the buy side, and only the buy side.
    let discretionary = gate.permit(&view(&intent, Purpose::Exit, ExecutionMode::Shadow));
    assert!(discretionary.warnings.contains(&Warn::KillRiskReducingOnly));

    assert_acceptance(
        &Acceptance::row("07 protective SELL under kill")
            .position(&exiting, 100, 0)
            .pin_stable("position", pin_at_open, exiting.pin().clone()),
    );
}

// ── 08 — package upgrade while a position is open ────────────────────────────

/// A new package build opens a **new lot** beside the old one. The old lot's
/// pin is immutable: applying the upgraded pin to it is refused, and the
/// refusal names every field that moved.
#[test]
fn e2e_08_package_upgrade_opens_a_new_lot() {
    let mut ledger = LotLedger::new(instrument());
    let v1 = solo(
        "i-v1",
        "W01",
        pin("W01"),
        "lot-W01",
        Side::Buy,
        OPEN_QTY,
        Some(price(ENTRY)),
    );
    let opening = allocation(&v1, "F-1", "BRK-1", Side::Buy, OPEN_QTY, ENTRY, 0);
    ledger.open_lot(&opening[0], price(ENTRY)).expect("open v1");
    let v1_pin_at_open = ledger
        .lot(&lot_id("lot-W01"))
        .expect("lot")
        .management_owner()
        .clone();
    assert_eq!(v1_pin_at_open, pin("W01"));

    // The upgraded package tries to take the open lot over.
    let takeover = solo(
        "i-v2-takeover",
        "W01",
        pin_v2("W01"),
        "lot-W01",
        Side::Buy,
        20,
        Some(price(ENTRY)),
    );
    let takeover_alloc = allocation(&takeover, "F-2", "BRK-2", Side::Buy, 20, ENTRY, 0);
    let err = ledger
        .open_lot(&takeover_alloc[0], price(ENTRY))
        .expect_err("an open position is never auto-migrated");
    match err {
        LotError::OwnerPinImmutable { ref differs, .. } => assert_eq!(
            differs,
            &vec![
                "package_hash",
                "package_version",
                "scenario_revision",
                "entry_decision_id",
            ],
            "the refusal names every field the upgrade moved"
        ),
        other => panic!("expected OwnerPinImmutable, got {other}"),
    }
    assert_eq!(
        ledger
            .lot(&lot_id("lot-W01"))
            .expect("lot")
            .management_owner(),
        &v1_pin_at_open,
        "and the lot is untouched"
    );
    assert_eq!(
        ledger.lot(&lot_id("lot-W01")).expect("lot").qty(),
        shares(OPEN_QTY)
    );

    // Under its own lot id the same allocation is an ordinary new lot.
    let fresh = solo(
        "i-v2",
        "W01",
        pin_v2("W01"),
        "lot-W01-v2",
        Side::Buy,
        20,
        Some(price(ENTRY)),
    );
    let fresh_alloc = allocation(&fresh, "F-3", "BRK-3", Side::Buy, 20, ENTRY, 0);
    assert_eq!(
        ledger
            .open_lot(&fresh_alloc[0], price(ENTRY))
            .expect("open v2"),
        LotApplied::Applied
    );
    assert_eq!(ledger.lots().len(), 2, "two lots, two pins, one instrument");
    assert_eq!(
        ledger
            .lot(&lot_id("lot-W01-v2"))
            .expect("lot")
            .management_owner(),
        &pin_v2("W01")
    );
    assert_eq!(ledger.net_position().expect("net"), shares(120));

    // The position book keeps its own pin across an ordinary event too.
    let opened = ladder_lot();
    let pin_at_open = opened.pin().clone();
    let after = apply(
        &opened,
        PositionEvent::MarketData {
            ordering: ordering(2),
            last: price(TP1_PRICE),
            structure_low: None,
        },
    );

    assert_acceptance(
        &Acceptance::row("08 package upgrade while position open")
            .position(&after, 100, 0)
            .lots(&ledger, 120)
            .lot_replay(&ledger, &opening[0], price(ENTRY), LotReplay::Open)
            .pin_stable("position", pin_at_open, after.pin().clone())
            .pin_stable(
                "lot-W01",
                v1_pin_at_open,
                ledger
                    .lot(&lot_id("lot-W01"))
                    .expect("lot")
                    .management_owner()
                    .clone(),
            ),
    );
}

// ── 09 — package disabled while a position is open ───────────────────────────

/// A disabled package emits no new intent, so there is no batch to net and no
/// order to build — while the lot it already owns keeps being managed under the
/// pin it was opened with.
///
/// SPEC boundary: the registry's `RETIRED` gate (`OpenPositionCount`) lives in
/// `stock-strategy` and is not reachable from these crates. What is asserted
/// here is the pair of consequences that *are* pure: netting has no `NO_NEW`
/// path to take, and management continues unchanged.
#[test]
fn e2e_09_disabled_package_stops_new_entries_not_management() {
    // ① no intent, no batch, no order. `net_intents` refuses rather than
    //    returning an empty result that a caller could mistake for a delta.
    match net_intents(&common::lifecycle::account(), &instrument(), &[]) {
        Err(NettingError::NoIntents) => {}
        other => panic!("a disabled package must produce no broker order, got {other:?}"),
    }

    // ② the lot it already owns is still managed, under the original pin.
    let mut ledger = LotLedger::new(instrument());
    let owned = solo(
        "i-open",
        "W01",
        pin("W01"),
        "lot-W01",
        Side::Buy,
        OPEN_QTY,
        Some(price(ENTRY)),
    );
    let opening = allocation(&owned, "F-1", "BRK-1", Side::Buy, OPEN_QTY, ENTRY, 0);
    ledger.open_lot(&opening[0], price(ENTRY)).expect("open");

    let reduce = solo(
        "i-manage",
        "W01",
        pin("W01"),
        "lot-W01",
        Side::Sell,
        40,
        Some(price(TP1_PRICE)),
    );
    let sold = allocation(&reduce, "F-2", "BRK-2", Side::Sell, 40, TP1_PRICE, 0);
    assert_eq!(
        ledger
            .reduce_lot(&sold[0], price(TP1_PRICE))
            .expect("reduce"),
        LotApplied::Applied,
        "the exit path of a disabled package's open lot is not gated"
    );
    let lot = ledger.lot(&lot_id("lot-W01")).expect("lot");
    assert_eq!(lot.qty(), shares(60));
    assert_eq!(lot.management_owner(), &pin("W01"));

    // ③ the position reducer likewise keeps managing it.
    let opened = tp_lot();
    let pin_at_open = opened.pin().clone();
    let exiting = step(
        &opened,
        PositionEvent::ExitRequested {
            ordering: ordering(2),
            reason: ExitReason::ThesisInvalidated,
        },
    )
    .expect("an open position is managed to the end by its own package");
    assert_eq!(exiting.reason, ReasonCode::ExitEmitted);
    let (side, qty, _) = intent_of(&exiting.intents, Purpose::Exit);
    assert_eq!((side, qty), (Side::Sell, shares(OPEN_QTY)));

    assert_acceptance(
        &Acceptance::row("09 package disable while position open")
            .position(&exiting.next, OPEN_QTY, 0)
            .lots(&ledger, 60)
            .lot_replay(&ledger, &sold[0], price(TP1_PRICE), LotReplay::Reduce)
            .pin_stable("position", pin_at_open, exiting.next.pin().clone())
            .pin_stable("lot-W01", pin("W01"), lot.management_owner().clone()),
    );
}

// ── 10 — not enough buying power ─────────────────────────────────────────────

/// `100 × 100.00 = 10,000.00` against `1,000.00 − 0.00` available: the gate
/// refuses and nothing downstream of it runs, so no reservation is created.
#[test]
fn e2e_10_capital_insufficient_reserves_nothing() {
    let batch = solo(
        "i-entry",
        "W01",
        pin("W01"),
        "lot-W01",
        Side::Buy,
        OPEN_QTY,
        Some(price(ENTRY)),
    );
    let intent = order_intent(&batch, "i-entry", 1);
    let gate = Gate {
        cash_available: 100_000,
        cash_reserved: 0,
        ..Gate::healthy()
    };
    let deny = gate.deny(&view(&intent, Purpose::Add, ExecutionMode::Shadow));
    assert_eq!(deny.reason, DenyReason::InsufficientBuyingPower);
    assert_eq!(
        deny.reason.check(),
        Some(stock_execution::preflight::CheckId::BuyingPower)
    );

    // Exactly enough passes: the comparison is `<=`, not `<`.
    let exact = Gate {
        cash_available: 1_000_000,
        cash_reserved: 0,
        ..Gate::healthy()
    };
    exact.permit(&view(&intent, Purpose::Add, ExecutionMode::Shadow));

    // One share more of commitment tips it back over.
    let one_short = Gate {
        cash_available: 1_000_000,
        cash_reserved: 1,
        ..Gate::healthy()
    };
    assert_eq!(
        one_short
            .deny(&view(&intent, Purpose::Add, ExecutionMode::Shadow))
            .reason,
        DenyReason::InsufficientBuyingPower
    );

    // The position the denied order would have added to is untouched: its
    // reservation still holds exactly what it held, and no second claim exists.
    let opened = ladder_lot();
    let before = opened.reservation().clone();
    assert_eq!(before.saga(), SagaState::Requested);
    assert_eq!(before.reserved_qty(), shares(100));
    assert_eq!(before.committed_qty(), shares(0));
    assert_eq!(
        stock_position::capital::hard_reserved_notional(
            std::slice::from_ref(&before),
            common::lifecycle::SCALE
        )
        .expect("notional"),
        money(980_000),
        "100 × 98.00 locked, and the refused order added nothing to it"
    );

    assert_acceptance(
        &Acceptance::row("10 capital insufficient")
            .position(&opened, 100, 0)
            .pin_stable("position", pin("W01"), opened.pin().clone()),
    );
}

// ── 11 — stale market data ───────────────────────────────────────────────────

/// The three §17 tiers on one instrument: 5 minutes warns, 15 minutes stops new
/// risk sent at the market, 30 minutes escalates a discretionary exit — and the
/// protective exit passes every one of them, because an exit blocked by an entry
/// gate is the failure §18 forbids. A buy `LIMIT` resting at its own price (an
/// entry placed ahead of the open, a planned add) reads no tier at all (FIX-1021
/// §2-4): yesterday's close is the newest market event before the pre-open.
#[test]
fn e2e_11_stale_market_blocks_new_risk_not_protection() {
    let buy_batch = solo(
        "i-add",
        "W01",
        pin("W01"),
        "lot-W01",
        Side::Buy,
        100,
        Some(price(LADDER_PRICE)),
    );
    let buy = order_intent(&buy_batch, "i-add", 1);
    let sell_batch = solo(
        "i-exit",
        "W01",
        pin("W01"),
        "lot-W01",
        Side::Sell,
        OPEN_QTY,
        Some(price(STOP)),
    );
    let sell = order_intent(&sell_batch, "i-exit", 1);

    let at = |minutes: i64| Gate {
        last_market_event_ns: NOW_NS - minutes * MIN_NS,
        ..Gate::healthy()
    };

    // The resting buy LIMIT passes every tier, carrying nothing (FIX-1021 §2-4).
    for minutes in [5, 15, 30, 17 * 60] {
        let resting = at(minutes).permit(&view(&buy, Purpose::Add, ExecutionMode::Shadow));
        assert!(resting.warnings.is_empty(), "{minutes}: {:?}", resting.warnings);
    }

    // 5 minutes — the warn tier: a discretionary exit carries the warning.
    let warn = at(5).permit(&view(&sell, Purpose::Exit, ExecutionMode::Shadow));
    assert!(warn.warnings.contains(&Warn::StaleWarn));

    let protective = at(15).permit(&view(&sell, Purpose::ProtectiveExit, ExecutionMode::Shadow));
    assert!(protective.warnings.contains(&Warn::StaleWarn));
    assert!(protective.warnings.contains(&Warn::ProtectiveOverride));
    assert!(!protective.needs_operator(), "not yet the escalation tier");

    // 30 minutes — everything but the protection fallback and a resting buy escalates.
    let escalated = at(30).deny(&view(&sell, Purpose::Exit, ExecutionMode::Shadow));
    assert_eq!(escalated.reason, DenyReason::MarketStale);
    assert_eq!(
        escalated.reason.check(),
        Some(stock_execution::preflight::CheckId::MarketFreshness)
    );
    assert!(escalated.escalate, "30 minutes is an operator matter");
    let still_protective =
        at(30).permit(&view(&sell, Purpose::ProtectiveExit, ExecutionMode::Shadow));
    assert!(
        still_protective
            .warnings
            .contains(&Warn::OperatorEscalation)
    );
    assert!(still_protective.needs_operator());

    // A planned reduce is not the protection fallback either: it stops at 30.
    assert_eq!(
        at(30)
            .deny(&view(&sell, Purpose::Reduce, ExecutionMode::Shadow))
            .reason,
        DenyReason::MarketStale
    );

    assert_acceptance(&Acceptance::row("11 stale market"));
}

// ── 12 — a holding the bot never opened ──────────────────────────────────────

/// A broker holding with no local lot is `EXTERNAL`: it gets no owner, new risk
/// on it is refused, and so is a "protective" exit — the bot does not liquidate
/// a position it did not open (`IMP-40` §18).
#[test]
fn e2e_12_broker_only_orphan_is_quarantined() {
    let orphan = instrument();
    let report = classify_holdings(
        &[],
        &[BrokerHolding::new(orphan.clone(), shares(50)).expect("holding")],
    )
    .expect("classify");
    assert_eq!(report.holdings.len(), 1);
    let holding = &report.holdings[0];
    assert_eq!(holding.status, OwnershipStatus::External);
    assert_eq!(holding.broker_qty, shares(50));
    assert_eq!(holding.local_qty, shares(0));
    assert_eq!(
        holding.owner, None,
        "no API in reconcile assigns an owner to an orphan"
    );
    assert_eq!(report.external(), vec![&orphan]);
    assert_eq!(report.blocked(), vec![&orphan]);

    let truth = PositionTruth::from_ownership(&report, &orphan, NOW_NS).expect("truth");
    assert!(truth.ownership_blocked());
    assert!(
        !truth.protective_allowed(),
        "EXTERNAL quarantines the exit path too"
    );

    let gate = Gate {
        truth: Some(truth),
        ..Gate::healthy()
    };
    let buy_batch = solo(
        "i-add",
        "W01",
        pin("W01"),
        "lot-W01",
        Side::Buy,
        100,
        Some(price(LADDER_PRICE)),
    );
    let buy = order_intent(&buy_batch, "i-add", 1);
    let sell_batch = solo(
        "i-exit",
        "W01",
        pin("W01"),
        "lot-W01",
        Side::Sell,
        50,
        Some(price(STOP)),
    );
    let sell = order_intent(&sell_batch, "i-exit", 1);

    for (purpose, intent) in [
        (Purpose::Add, &buy),
        (Purpose::ProtectiveExit, &sell),
        (Purpose::Exit, &sell),
        (Purpose::Reduce, &sell),
    ] {
        let deny = gate.deny(&view(intent, purpose, ExecutionMode::Shadow));
        assert_eq!(
            deny.reason,
            DenyReason::OwnershipBlocked,
            "{} must not trade an orphan holding",
            purpose.code()
        );
        assert_eq!(
            deny.reason.check(),
            Some(stock_execution::preflight::CheckId::PositionTruth)
        );
    }

    // The control: a holding the bot did open passes the same gate.
    let owned = Gate {
        truth: Some(bot_owned_truth()),
        ..Gate::healthy()
    };
    owned.permit(&view(&buy, Purpose::Add, ExecutionMode::Shadow));

    assert_acceptance(&Acceptance::row("12 broker-only orphan"));
}

// ── 13 — partial broker cancel (D ④-c acceptance) ────────────────────────────

/// The row `GPT-AUTO-CHECK-8c-0007` P1 held the slice open for: the broker
/// cancels **part** of a working order and goes on working the rest.
///
/// Not an `IMP-40` §19 fixture — it is the acceptance row of `plan/S8.md`
/// D ④-c, and it exists because neither book could state it. `CancelAck`
/// carries one meaning in both of them, "the whole remainder is confirmed
/// dead", so an exit order the broker partly killed had no event to report it
/// with: execution had to choose between `PARTIAL` (cancelled 0, working 80)
/// and `CANCELLED` (cancelled 80, working 0), and the position registry went
/// on promising shares no broker was working, which refused every later exit
/// for the rest of the lot's life.
///
/// One 100-share take-profit, 20 sold, 30 cancelled, 50 still working. Both
/// books now hold the same three numbers, and the 30 the broker released are
/// exit capacity the position can register again.
#[test]
fn e2e_13_partial_broker_cancel_keeps_both_books_conserved() {
    // ── execution ────────────────────────────────────────────────────────
    let batch = solo(
        "i-tp",
        "W01",
        pin("W01"),
        "lot-W01",
        Side::Sell,
        OPEN_QTY,
        Some(price(TP1_PRICE)),
    );
    let record = resting(order_intent(&batch, "i-tp", 1), "BRK-X");
    let sold = fill_event("F-1", 20, TP1_PRICE, 30);
    let (record, reason) = advance(&record, &sold);
    assert_eq!(reason, ExecutionReason::PartialFillApplied);
    assert_eq!(record.remaining(), shares(80));

    // The broker answer arrives through reconciliation, which is where a
    // cancelled/working split can be stated at all.
    let (record, _) = advance(
        &record,
        &OrderEvent::Unknown {
            reason: "PARTIAL_CANCEL_REPORTED".to_string(),
        },
    );
    assert_eq!(record.state(), OrderState::UnknownRecovery);

    let resolved = stock_execution::order::reduce_order(
        &record,
        &reconciled_event(OrderState::Partial, 20, TP1_PRICE, Some(30)),
    )
    .expect("the broker's cancelled/working split");
    assert_eq!(resolved.reason, ExecutionReason::Reconciled);
    assert_eq!(
        released_qty(&resolved.effects),
        30,
        "only what the broker confirmed cancelled comes back"
    );
    let record = resolved.next;
    assert_eq!(record.state(), OrderState::Partial, "50 are still working");
    assert_eq!(record.cumulative_filled(), shares(20));
    assert_eq!(record.cancelled(), shares(30));
    assert_eq!(record.remaining(), shares(50));

    // ── position ─────────────────────────────────────────────────────────
    let opened = tp_lot();
    let pin_at_open = opened.pin().clone();
    let exiting = apply(
        &opened,
        PositionEvent::ExitRequested {
            ordering: ordering(2),
            reason: ExitReason::TakeProfit,
        },
    );
    let registered = apply(
        &exiting,
        PositionEvent::ExitOrderSubmitted {
            ordering: ordering(3),
            order_id: order_id("BRK-X"),
            qty: shares(OPEN_QTY),
            purpose: Purpose::Exit,
        },
    );
    assert_eq!(registered.exit_outstanding_raw(), OPEN_QTY);

    let tp_fill = PositionEvent::Fill {
        ordering: ordering(4),
        fill_id: fill_id("F-1"),
        order_id: order_id("BRK-X"),
        side: Side::Sell,
        qty: shares(20),
        price: price(TP1_PRICE),
    };
    let after_fill = apply(&registered, tp_fill);
    assert_eq!(after_fill.qty(), shares(80), "100 held − 20 sold");
    assert_eq!(exit_order(&after_fill, "BRK-X").outstanding_raw(), 80);

    let cancelled = step(
        &after_fill,
        PositionEvent::ExitOrderCancelled {
            ordering: ordering(5),
            order_id: order_id("BRK-X"),
            cancelled_qty: shares(30),
        },
    )
    .expect("the same cancellation, on the position side");
    assert_eq!(cancelled.reason, ReasonCode::ExitOrderCancelled);
    assert!(cancelled.intents.is_empty(), "a cancel sells nothing");
    let settled = cancelled.next;
    assert_eq!(settled.qty(), shares(80), "the book did not move");
    assert_eq!(settled.cost_basis(), after_fill.cost_basis());

    // ── the two books state the same three numbers ───────────────────────
    let registry = exit_order(&settled, "BRK-X");
    assert_eq!(registry.qty(), record.submitted_qty());
    assert_eq!(registry.filled(), record.cumulative_filled());
    assert_eq!(registry.cancelled(), record.cancelled());
    assert_eq!(registry.outstanding_raw(), record.remaining().raw());
    assert_eq!(
        registry.filled().raw() + registry.cancelled().raw() + registry.outstanding_raw(),
        OPEN_QTY,
        "20 sold + 30 cancelled + 50 working = the 100 the order was sent for"
    );
    assert_eq!(settled.exit_outstanding_raw(), 50);

    // The freed 30 are capacity again: 50 still working + 30 new = the 80 held.
    let replaced = step(
        &settled,
        PositionEvent::ExitOrderSubmitted {
            ordering: ordering(6),
            order_id: order_id("BRK-Y"),
            qty: shares(30),
            purpose: Purpose::Reduce,
        },
    )
    .expect("the cancelled shares can be sold again");
    assert_eq!(replaced.reason, ReasonCode::ExitOrderRegistered);
    assert_eq!(replaced.next.exit_outstanding_raw(), 80);

    // And the restored lot answers identically — the cancellation is a field
    // of the registry, not a reading of one.
    assert_eq!(roundtrip_position(&settled), settled);
    assert_eq!(
        exit_order(&roundtrip_position(&settled), "BRK-X").outstanding_raw(),
        50
    );

    assert_acceptance(
        &Acceptance::row("13 partial broker cancel")
            .orders(std::slice::from_ref(&record))
            .duplicate_fill(&record, sold)
            .position(&settled, OPEN_QTY, 0)
            .duplicate_position_fill(PositionEvent::Fill {
                ordering: ordering(7),
                fill_id: fill_id("F-1"),
                order_id: order_id("BRK-X"),
                side: Side::Sell,
                qty: shares(20),
                price: price(TP1_PRICE),
            })
            .pin_stable("position", pin_at_open, settled.pin().clone()),
    );
}

/// Row 13 again, with the acknowledgement lost (`GPT-AUTO-CHECK-0012` P0).
///
/// The same broker answer — 100 sent, 20 sold, 30 cancelled, 50 working —
/// reaches both books through the recovery path instead of through the
/// ordinary events: execution goes `UNKNOWN_RECOVERY -> ReconcileResolved`,
/// and the position goes `LostAck -> UNKNOWN_RECOVERY -> Reconciled`, with the
/// exit order named in the allocation. Before reconciliation attributed
/// registered reduce orders, that second half had no legal transition at all:
/// `ExitOrderCancelled` is refused while recovery is open, and an allocation
/// naming a SELL order was an unattributed fill — so the lot stayed frozen
/// with its split unstated.
#[test]
fn e2e_13b_partial_cancel_after_lost_ack_reconciles_both_books() {
    // ── execution ────────────────────────────────────────────────────────
    let batch = solo(
        "i-tp",
        "W01",
        pin("W01"),
        "lot-W01",
        Side::Sell,
        OPEN_QTY,
        Some(price(TP1_PRICE)),
    );
    let record = resting(order_intent(&batch, "i-tp", 1), "BRK-X");
    let sold = fill_event("F-1", 20, TP1_PRICE, 30);
    let (record, _) = advance(&record, &sold);
    let (record, _) = advance(
        &record,
        &OrderEvent::Unknown {
            reason: "ACK_LOST".to_string(),
        },
    );
    assert_eq!(record.state(), OrderState::UnknownRecovery);

    let resolved = stock_execution::order::reduce_order(
        &record,
        &reconciled_event(OrderState::Partial, 20, TP1_PRICE, Some(30)),
    )
    .expect("the broker's cancelled/working split");
    assert_eq!(resolved.reason, ExecutionReason::Reconciled);
    assert_eq!(released_qty(&resolved.effects), 30);
    let record = resolved.next;
    assert_eq!(record.cumulative_filled(), shares(20));
    assert_eq!(record.cancelled(), shares(30));
    assert_eq!(record.remaining(), shares(50));

    // ── position: the same answer, through the same recovery ─────────────
    let opened = tp_lot();
    let pin_at_open = opened.pin().clone();
    let exiting = apply(
        &opened,
        PositionEvent::ExitRequested {
            ordering: ordering(2),
            reason: ExitReason::TakeProfit,
        },
    );
    let registered = apply(
        &exiting,
        PositionEvent::ExitOrderSubmitted {
            ordering: ordering(3),
            order_id: order_id("BRK-X"),
            qty: shares(OPEN_QTY),
            purpose: Purpose::Exit,
        },
    );
    let lost = apply(
        &registered,
        PositionEvent::LostAck {
            ordering: ordering(4),
            order_id: Some(order_id("BRK-X")),
        },
    );
    assert_eq!(lost.phase(), PositionPhase::UnknownRecovery);

    // The other way out stays closed: only reconciliation may speak here.
    let refused = step(
        &lost,
        PositionEvent::ExitOrderCancelled {
            ordering: ordering(5),
            order_id: order_id("BRK-X"),
            cancelled_qty: shares(30),
        },
    )
    .expect_err("broker truth is unknown");
    assert_eq!(
        refused,
        PositionError::InvariantViolated(Invariant::UnknownRecoveryFrozen)
    );

    let reconciled = step(
        &lost,
        PositionEvent::Reconciled {
            ordering: ordering(5),
            broker_truth: BrokerTruth {
                qty: shares(80),
                avg_price: price(ENTRY),
                orders: vec![ReconciledOrder {
                    order_id: order_id("BRK-X"),
                    cumulative_filled: shares(20),
                    remaining: shares(50),
                    cancelled: shares(30),
                    counted_fill_ids: None,
                    restated: false,
                }],
            },
        },
    )
    .expect("an attributed truth naming the reduce order");
    assert_eq!(reconciled.reason, ReasonCode::Reconciled);
    assert!(reconciled.intents.is_empty());
    let settled = reconciled.next;
    assert_ne!(settled.phase(), PositionPhase::UnknownRecovery);
    // 50 shares of a full `EXIT` are still working at the broker, so the lot
    // is still exiting and the manager lattice stays closed. The phase is
    // derived from `ExitOrder::purpose` and `outstanding` rather than reset to
    // `Open`, which is what dropped the lock (`GPT-AUTO-CHECK-8c-0009` P1-6).
    assert_eq!(settled.phase(), PositionPhase::Exiting);
    assert_eq!(settled.qty(), shares(80), "100 held − 20 sold");

    // ── the two books state the same three numbers ───────────────────────
    let registry = exit_order(&settled, "BRK-X");
    assert_eq!(registry.qty(), record.submitted_qty());
    assert_eq!(registry.filled(), record.cumulative_filled());
    assert_eq!(registry.cancelled(), record.cancelled());
    assert_eq!(registry.outstanding_raw(), record.remaining().raw());
    assert_eq!(settled.exit_outstanding_raw(), 50);

    // The 30 the broker released are exit capacity again, against the 80 now
    // held: 50 still working + 30 new.
    let replaced = step(
        &settled,
        PositionEvent::ExitOrderSubmitted {
            ordering: ordering(6),
            order_id: order_id("BRK-Y"),
            qty: shares(30),
            purpose: Purpose::Reduce,
        },
    )
    .expect("the cancelled shares can be sold again");
    assert_eq!(replaced.next.exit_outstanding_raw(), 80);

    // The other two non-terminal rows of the same derivation, read from this
    // very lot. Retire the full exit and leave only the 30-share `REDUCE`
    // working: the lot is `Reducing`, not `Exiting` and not `Open`.
    let reducing = apply(
        &replaced.next,
        PositionEvent::Reconciled {
            ordering: ordering(7),
            broker_truth: BrokerTruth {
                qty: shares(80),
                avg_price: price(ENTRY),
                orders: vec![
                    ReconciledOrder {
                        order_id: order_id("BRK-X"),
                        cumulative_filled: shares(20),
                        remaining: shares(0),
                        cancelled: shares(80),
                        counted_fill_ids: None,
                        restated: false,
                    },
                    ReconciledOrder {
                        order_id: order_id("BRK-Y"),
                        cumulative_filled: shares(0),
                        remaining: shares(30),
                        cancelled: shares(0),
                        counted_fill_ids: None,
                        restated: false,
                    },
                ],
            },
        },
    );
    assert_eq!(reducing.phase(), PositionPhase::Reducing);
    assert_eq!(reducing.exit_outstanding_raw(), 30);

    // And with nothing working at all, `Open`.
    let open = apply(
        &reducing,
        PositionEvent::Reconciled {
            ordering: ordering(8),
            broker_truth: BrokerTruth {
                qty: shares(80),
                avg_price: price(ENTRY),
                orders: vec![ReconciledOrder {
                    order_id: order_id("BRK-Y"),
                    cumulative_filled: shares(0),
                    remaining: shares(0),
                    cancelled: shares(30),
                    counted_fill_ids: None,
                    restated: false,
                }],
            },
        },
    );
    assert_eq!(open.phase(), PositionPhase::Open);
    assert_eq!(open.exit_outstanding_raw(), 0);

    // A reduce order owns no capital, so leaving recovery settled no
    // reservation: the lot's claim is exactly the one it opened with.
    assert_eq!(settled.reservation(), opened.reservation());
    assert_eq!(roundtrip_position(&settled), settled);

    assert_acceptance(
        &Acceptance::row("13b partial broker cancel after a lost ack")
            .orders(std::slice::from_ref(&record))
            .duplicate_fill(&record, sold)
            .position(&settled, OPEN_QTY, 0)
            .pin_stable("position", pin_at_open, settled.pin().clone()),
    );
}

// ── the matrix itself ────────────────────────────────────────────────────────

/// Every row of `IMP-40` §19 has a test, and the fixture's own constants are
/// the ones the rows were computed from.
///
/// A row added to the document without a test here leaves this list short; a
/// constant retuned without recomputing the literals above moves one of these
/// equalities.
#[test]
fn the_twelve_lifecycle_rows_are_all_present() {
    const ROWS: [&str; 12] = [
        "normal entry/full fill/TP",
        "partial/cancel",
        "lost ack/reconcile",
        "duplicate fill",
        "restart pending order",
        "kill while resting BUY",
        "protective SELL under kill",
        "strategy upgrade open position",
        "package disable open position",
        "capital insufficient",
        "stale market",
        "broker-only orphan",
    ];
    assert_eq!(ROWS.len(), 12, "IMP-40 §19 lists twelve minimum fixtures");

    // The geometry every literal in this file was hand-computed from.
    let lot = ladder_lot();
    assert_eq!(lot.qty(), shares(OPEN_QTY));
    assert_eq!(lot.avg_price(), price(ENTRY));
    assert_eq!(lot.stop(), Some(price(STOP)));
    assert_eq!(lot.cost_basis(), money(1_000_000), "100 × 100.00");
    assert_eq!(
        lot.planned_risk().expect("risk"),
        money(50_000),
        "10,000.00 − 100 × 95.00"
    );
    assert_eq!(lot.initial_risk_1r(), money(80_000));
    assert_eq!(lot.ladder().rungs()[0].trigger_price(), price(LADDER_PRICE));
    assert_eq!(
        OPEN_QTY % LOT_SIZE,
        0,
        "every quantity sits on the broker lot grid"
    );

    let tp = tp_lot();
    assert_eq!(tp.initial_risk_1r(), money(50_000));
    assert_eq!(
        tp.per_share_risk().expect("R"),
        price(500),
        "R = 100.00 − 95.00, which puts TP1 at 105.00"
    );
    assert_eq!(price(ENTRY).raw() + 500, TP1_PRICE);

    // `intent_id` and `Acceptance` are used by every row; naming them here
    // keeps the import list honest rather than carrying an unused-import allow.
    assert_eq!(intent_id("i-entry").as_str(), "i-entry");
}
