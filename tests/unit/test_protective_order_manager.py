"""Tests for the protective-order watchdog (5C-2): naked-inventory detection + halt.

Coverage map:
  * classify_protection (pure): flat / fully-protected / in-flight pending / partial / unprotected
  * resting-state accounting: ACKNOWLEDGED / PARTIALLY_FILLED remainder / REPLACED / PENDING_REPLACE
    count; PENDING_SUBMIT is pending; PENDING_CANCEL / terminal / CREATED protect nothing
  * fail-safe bad ids: unknown order, wrong symbol, wrong side (BUY) -> zero coverage, flagged
  * negative open_qty -> ValueError (wiring bug)
  * ProtectiveOrderManager: blocked-set, symbols_blocked, clearing on re-protect, check_all batch,
    finding_sink (all) vs alert_sink (critical only), blocking_findings
"""

from __future__ import annotations

from engine.entry.execution.order_state_machine import OrderRecord, OrderState, OrderStateMachine
from engine.entry.execution.paper_broker import OrderType, Side
from engine.entry.execution.protective_order_manager import (
    ProtectionCause,
    ProtectionIntent,
    ProtectionStatus,
    ProtectiveOrderManager,
    RemedyAction,
    classify_protection,
)

_SYM = "005930"
_RUN = "run-pom"


def _osm() -> OrderStateMachine:
    return OrderStateMachine()


def _sell(
    osm: OrderStateMachine,
    state: OrderState,
    *,
    order_id: str,
    qty: int = 100,
    symbol: str = _SYM,
    side: Side = Side.SELL,
    filled: int = 0,
    price: float = 100.0,
) -> OrderRecord:
    """Register a (protective) order and drive it to a target resting/pending/terminal state."""
    osm.register(
        order_id=order_id, run_id=_RUN, symbol=symbol, side=side,
        order_type=OrderType.MARKET, order_qty=qty, limit_price=None,
    )
    if state is OrderState.CREATED:
        return osm.get(order_id)
    osm.submit(order_id)
    if state is OrderState.PENDING_SUBMIT:
        return osm.get(order_id)
    if state is OrderState.REJECTED:
        osm.reject(order_id)
        return osm.get(order_id)
    osm.acknowledge(order_id)
    if state is OrderState.ACKNOWLEDGED:
        return osm.get(order_id)
    if state is OrderState.PARTIALLY_FILLED:
        osm.record_fill(order_id, fill_qty=filled or 1, fill_price=price)
        return osm.get(order_id)
    if state is OrderState.PENDING_CANCEL:
        osm.request_cancel(order_id)
        return osm.get(order_id)
    if state is OrderState.CANCELLED:
        osm.request_cancel(order_id)
        osm.confirm_cancel(order_id)
        return osm.get(order_id)
    if state is OrderState.PENDING_REPLACE:
        osm.request_replace(order_id)
        return osm.get(order_id)
    if state is OrderState.REPLACED:
        osm.request_replace(order_id)
        osm.confirm_replace(order_id)
        return osm.get(order_id)
    if state is OrderState.FILLED:
        osm.record_fill(order_id, fill_qty=qty, fill_price=price)
        return osm.get(order_id)
    raise AssertionError(f"unhandled drive target {state}")


def _orders(osm: OrderStateMachine, *ids: str) -> dict[str, OrderRecord | None]:
    return {oid: osm.get(oid) for oid in ids}


# --------------------------- classify_protection (pure) ---------------------------

def test_flat_no_inventory_is_not_blocking() -> None:
    f = classify_protection(ProtectionIntent(_SYM, 0, ()), {})
    assert f.status is ProtectionStatus.NO_INVENTORY
    assert f.remedy is RemedyAction.NONE
    assert not f.is_blocking and not f.is_critical


def test_flat_with_stale_live_stop_notes_but_does_not_block() -> None:
    osm = _osm()
    _sell(osm, OrderState.ACKNOWLEDGED, order_id="S1", qty=50)
    f = classify_protection(ProtectionIntent(_SYM, 0, ("S1",)), _orders(osm, "S1"))
    assert f.status is ProtectionStatus.NO_INVENTORY
    assert f.resting_qty == 50
    assert "stale" in f.detail and not f.is_blocking


def test_fully_protected_when_resting_covers_open() -> None:
    osm = _osm()
    _sell(osm, OrderState.ACKNOWLEDGED, order_id="S1", qty=100)
    f = classify_protection(ProtectionIntent(_SYM, 100, ("S1",)), _orders(osm, "S1"))
    assert f.status is ProtectionStatus.PROTECTED
    assert f.cause is ProtectionCause.NONE
    assert f.unprotected_qty == 0 and not f.is_blocking


def test_unprotected_when_no_protective_orders() -> None:
    f = classify_protection(ProtectionIntent(_SYM, 100, ()), {})
    assert f.status is ProtectionStatus.UNPROTECTED
    assert f.cause is ProtectionCause.PROTECTIVE_ORDER_MISSING
    assert f.remedy is RemedyAction.EMERGENCY_EXIT
    assert f.exit_qty == 100 and f.is_blocking and f.is_critical


def test_partially_protected_emergency_exits_only_naked_qty() -> None:
    osm = _osm()
    _sell(osm, OrderState.ACKNOWLEDGED, order_id="S1", qty=30)
    f = classify_protection(ProtectionIntent(_SYM, 100, ("S1",)), _orders(osm, "S1"))
    assert f.status is ProtectionStatus.PARTIALLY_PROTECTED
    assert f.cause is ProtectionCause.PROTECTIVE_ORDER_PARTIAL
    assert f.resting_qty == 30 and f.unprotected_qty == 70
    assert f.remedy is RemedyAction.EMERGENCY_EXIT and f.exit_qty == 70 and f.is_critical


def test_protection_pending_when_inflight_covers_gap() -> None:
    osm = _osm()
    _sell(osm, OrderState.PENDING_SUBMIT, order_id="S1", qty=100)
    f = classify_protection(ProtectionIntent(_SYM, 100, ("S1",)), _orders(osm, "S1"))
    assert f.status is ProtectionStatus.PROTECTION_PENDING
    assert f.cause is ProtectionCause.IN_FLIGHT
    assert f.pending_qty == 100 and f.unprotected_qty == 0
    # transient: blocks new entries but is NOT a critical naked-inventory alert
    assert f.is_blocking and not f.is_critical
    assert f.remedy is RemedyAction.BLOCK_NEW_ENTRIES


def test_resting_plus_inflight_still_leaves_naked_shares() -> None:
    osm = _osm()
    _sell(osm, OrderState.ACKNOWLEDGED, order_id="S1", qty=30)
    _sell(osm, OrderState.PENDING_SUBMIT, order_id="S2", qty=40)
    f = classify_protection(ProtectionIntent(_SYM, 100, ("S1", "S2")), _orders(osm, "S1", "S2"))
    assert f.status is ProtectionStatus.PARTIALLY_PROTECTED
    assert f.resting_qty == 30 and f.pending_qty == 40 and f.unprotected_qty == 30
    assert f.exit_qty == 30 and f.is_critical


def test_partial_fill_remainder_counts_as_resting_coverage() -> None:
    osm = _osm()
    # protective SELL for 100, 40 already executed -> 60 remainder still resting
    _sell(osm, OrderState.PARTIALLY_FILLED, order_id="S1", qty=100, filled=40)
    f = classify_protection(ProtectionIntent(_SYM, 60, ("S1",)), _orders(osm, "S1"))
    assert f.resting_qty == 60 and f.status is ProtectionStatus.PROTECTED


def test_pending_replace_counts_as_resting() -> None:
    osm = _osm()
    _sell(osm, OrderState.PENDING_REPLACE, order_id="S1", qty=100)
    f = classify_protection(ProtectionIntent(_SYM, 100, ("S1",)), _orders(osm, "S1"))
    assert f.resting_qty == 100 and f.status is ProtectionStatus.PROTECTED


def test_replaced_counts_as_resting() -> None:
    osm = _osm()
    _sell(osm, OrderState.REPLACED, order_id="S1", qty=100)
    f = classify_protection(ProtectionIntent(_SYM, 100, ("S1",)), _orders(osm, "S1"))
    assert f.resting_qty == 100 and f.status is ProtectionStatus.PROTECTED


def test_pending_cancel_protects_nothing() -> None:
    osm = _osm()
    _sell(osm, OrderState.PENDING_CANCEL, order_id="S1", qty=100)
    f = classify_protection(ProtectionIntent(_SYM, 100, ("S1",)), _orders(osm, "S1"))
    assert f.resting_qty == 0 and f.pending_qty == 0
    assert f.status is ProtectionStatus.UNPROTECTED


def test_terminal_sell_protects_nothing() -> None:
    osm = _osm()
    _sell(osm, OrderState.CANCELLED, order_id="S1", qty=100)
    f = classify_protection(ProtectionIntent(_SYM, 100, ("S1",)), _orders(osm, "S1"))
    assert f.status is ProtectionStatus.UNPROTECTED


def test_unknown_protective_id_is_bad_and_uncounted() -> None:
    f = classify_protection(ProtectionIntent(_SYM, 100, ("GHOST",)), {"GHOST": None})
    assert f.bad_order_ids == ("GHOST",)
    assert f.resting_qty == 0 and f.status is ProtectionStatus.UNPROTECTED


def test_wrong_symbol_protective_id_is_bad() -> None:
    osm = _osm()
    _sell(osm, OrderState.ACKNOWLEDGED, order_id="S1", qty=100, symbol="000660")
    f = classify_protection(ProtectionIntent(_SYM, 100, ("S1",)), _orders(osm, "S1"))
    assert f.bad_order_ids == ("S1",) and f.resting_qty == 0
    assert f.status is ProtectionStatus.UNPROTECTED


def test_buy_side_protective_id_cannot_protect_long() -> None:
    osm = _osm()
    _sell(osm, OrderState.ACKNOWLEDGED, order_id="B1", qty=100, side=Side.BUY)
    f = classify_protection(ProtectionIntent(_SYM, 100, ("B1",)), _orders(osm, "B1"))
    assert f.bad_order_ids == ("B1",) and f.resting_qty == 0
    assert f.status is ProtectionStatus.UNPROTECTED


def test_protected_still_flags_extra_bad_id_without_blocking() -> None:
    osm = _osm()
    _sell(osm, OrderState.ACKNOWLEDGED, order_id="S1", qty=100)
    f = classify_protection(
        ProtectionIntent(_SYM, 100, ("S1", "GHOST")), {"S1": osm.get("S1"), "GHOST": None}
    )
    assert f.status is ProtectionStatus.PROTECTED and not f.is_blocking
    assert f.bad_order_ids == ("GHOST",) and "bad protective id" in f.detail


def test_over_coverage_on_held_long_is_protected() -> None:
    osm = _osm()
    _sell(osm, OrderState.ACKNOWLEDGED, order_id="S1", qty=100)  # stop bigger than position
    f = classify_protection(ProtectionIntent(_SYM, 60, ("S1",)), _orders(osm, "S1"))
    assert f.status is ProtectionStatus.PROTECTED
    assert f.resting_qty == 100 and f.unprotected_qty == 0 and not f.is_blocking


def test_multiple_resting_ids_sum_to_cover() -> None:
    osm = _osm()
    _sell(osm, OrderState.ACKNOWLEDGED, order_id="S1", qty=50)
    _sell(osm, OrderState.ACKNOWLEDGED, order_id="S2", qty=50)
    f = classify_protection(ProtectionIntent(_SYM, 100, ("S1", "S2")), _orders(osm, "S1", "S2"))
    assert f.resting_qty == 100 and f.status is ProtectionStatus.PROTECTED


def test_negative_open_qty_raises() -> None:
    import pytest
    with pytest.raises(ValueError, match="open_qty must be >= 0"):
        classify_protection(ProtectionIntent(_SYM, -1, ()), {})


# --------------------------- ProtectiveOrderManager (stateful) ---------------------------

def test_manager_blocks_unprotected_symbol() -> None:
    osm = _osm()
    mgr = ProtectiveOrderManager(osm)
    f = mgr.check_symbol(ProtectionIntent(_SYM, 100, ()))
    assert f.status is ProtectionStatus.UNPROTECTED
    assert mgr.symbols_blocked() == frozenset({_SYM})
    assert mgr.blocking_findings()[0].symbol == _SYM


def test_manager_clears_block_when_reprotected() -> None:
    osm = _osm()
    mgr = ProtectiveOrderManager(osm)
    mgr.check_symbol(ProtectionIntent(_SYM, 100, ()))
    assert mgr.symbols_blocked() == frozenset({_SYM})
    # now a resting stop covers the inventory
    _sell(osm, OrderState.ACKNOWLEDGED, order_id="S1", qty=100)
    f = mgr.check_symbol(ProtectionIntent(_SYM, 100, ("S1",)))
    assert f.status is ProtectionStatus.PROTECTED
    assert mgr.symbols_blocked() == frozenset()


def test_manager_check_all_batch() -> None:
    osm = _osm()
    _sell(osm, OrderState.ACKNOWLEDGED, order_id="S1", qty=100, symbol="AAA")
    mgr = ProtectiveOrderManager(osm)
    findings = mgr.check_all([
        ProtectionIntent("AAA", 100, ("S1",)),
        ProtectionIntent("BBB", 50, ()),
    ])
    by_sym = {f.symbol: f for f in findings}
    assert by_sym["AAA"].status is ProtectionStatus.PROTECTED
    assert by_sym["BBB"].status is ProtectionStatus.UNPROTECTED
    assert mgr.symbols_blocked() == frozenset({"BBB"})


def test_check_all_snapshot_evicts_absent_blocked_symbol() -> None:
    """SNAPSHOT CONTRACT: check_all is a full open-symbol snapshot. A symbol blocked on a prior
    poll but ABSENT from the next snapshot has gone flat -> it must be evicted, not frozen forever."""
    osm = _osm()
    mgr = ProtectiveOrderManager(osm)
    mgr.check_all([ProtectionIntent("BBB", 50, ())])          # BBB unprotected -> blocked
    assert mgr.symbols_blocked() == frozenset({"BBB"})
    # next poll: BBB is no longer open (closed/flattened) so it is absent from the snapshot.
    mgr.check_all([ProtectionIntent("CCC", 0, ())])           # CCC flat, BBB absent
    assert mgr.symbols_blocked() == frozenset()               # BBB reconciled out


def test_check_symbol_does_not_evict_other_blocked_symbols() -> None:
    """check_symbol is the per-symbol incremental path — it must NOT touch OTHER symbols' blocks
    (only check_all is a snapshot that reconciles absences)."""
    osm = _osm()
    mgr = ProtectiveOrderManager(osm)
    mgr.check_symbol(ProtectionIntent("AAA", 100, ()))        # AAA blocked
    mgr.check_symbol(ProtectionIntent("BBB", 100, ()))        # BBB blocked
    # a subsequent single-symbol check for AAA must not evict BBB
    mgr.check_symbol(ProtectionIntent("AAA", 100, ()))
    assert mgr.symbols_blocked() == frozenset({"AAA", "BBB"})


def test_manager_sinks_audit_all_alert_critical_only() -> None:
    osm = _osm()
    _sell(osm, OrderState.PENDING_SUBMIT, order_id="P1", qty=100, symbol="PEND")
    audit: list[dict] = []
    alerts: list[dict] = []
    mgr = ProtectiveOrderManager(osm, finding_sink=audit.append, alert_sink=alerts.append)
    mgr.check_symbol(ProtectionIntent("NAKED", 100, ()))        # critical
    mgr.check_symbol(ProtectionIntent("PEND", 100, ("P1",)))    # pending, NOT critical
    mgr.check_symbol(ProtectionIntent("SAFE", 0, ()))           # flat, not critical
    assert len(audit) == 3
    assert [a["symbol"] for a in alerts] == ["NAKED"]
