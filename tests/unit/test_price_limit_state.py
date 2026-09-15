from __future__ import annotations

import pytest

from stockbot.shared.contracts.feed_models import (
    FillFidelity,
    PriceLimitState,
    PriceSnapshot,
    classify_price_limit_state,
    l1_executable_qty,
)


def _snapshot(**overrides: float | None) -> PriceSnapshot:
    values: dict[str, object] = {
        "symbol": "005930",
        "ts_iso": "2026-07-21T01:00:00+00:00",
        "price": 71_000.0,
        "session_upper_limit": 92_000.0,
        "session_lower_limit": 50_000.0,
        "session_reference_price": 71_000.0,
        "best_bid_qty": 100.0,
        "best_ask_qty": 200.0,
    }
    values.update(overrides)
    return PriceSnapshot(**values)  # type: ignore[arg-type]


@pytest.mark.parametrize("qty", [0.0, -1.0])
def test_lower_limit_without_executable_bid_is_locked(qty: float) -> None:
    snap = _snapshot(price=50_000.0, best_bid_qty=qty)
    assert classify_price_limit_state(snap) is PriceLimitState.LOWER_LOCK


@pytest.mark.parametrize("qty", [0.0, -1.0])
def test_upper_limit_without_executable_ask_is_locked(qty: float) -> None:
    snap = _snapshot(price=92_000.0, best_ask_qty=qty)
    assert classify_price_limit_state(snap) is PriceLimitState.UPPER_LOCK


def test_limit_price_with_executable_opposite_side_is_tradable() -> None:
    assert classify_price_limit_state(
        _snapshot(price=50_000.0, best_bid_qty=1.0)
    ) is PriceLimitState.TRADABLE
    assert classify_price_limit_state(
        _snapshot(price=92_000.0, best_ask_qty=1.0)
    ) is PriceLimitState.TRADABLE


def test_missing_depth_at_a_limit_is_unknown_not_locked() -> None:
    assert classify_price_limit_state(
        _snapshot(price=50_000.0, best_bid_qty=None)
    ) is PriceLimitState.UNKNOWN
    assert classify_price_limit_state(
        _snapshot(price=92_000.0, best_ask_qty=None)
    ) is PriceLimitState.UNKNOWN


def test_missing_price_band_is_unknown() -> None:
    assert classify_price_limit_state(
        _snapshot(session_lower_limit=None)
    ) is PriceLimitState.UNKNOWN


def test_price_inside_bands_is_tradable_even_without_depth() -> None:
    assert classify_price_limit_state(
        _snapshot(best_bid_qty=None, best_ask_qty=None)
    ) is PriceLimitState.TRADABLE


def test_l1_executable_qty_caps_to_observed_opposite_side_only() -> None:
    assert l1_executable_qty(
        _snapshot(best_ask_qty=7.9), side="BUY", requested_qty=20,
    ) == (7, FillFidelity.L1_CAPPED)
    assert l1_executable_qty(
        _snapshot(best_bid_qty=3.0), side="SELL", requested_qty=20,
    ) == (3, FillFidelity.L1_CAPPED)


def test_l1_executable_qty_labels_missing_depth_compatibility_fallback_unknown() -> None:
    assert l1_executable_qty(
        _snapshot(best_ask_qty=None), side="BUY", requested_qty=20,
    ) == (20, FillFidelity.UNKNOWN_DEPTH)


# ── STR-12: 체결 defer 상태머신 ↔ 상·하한가 lock 계약 대조 ─────────────────────────────
#
# lock 판정(``classify_price_limit_state``·위 테스트가 소유)과 **집행 defer 결정**
# (``ShadowBook._buy_entry_blocked`` / ``_sell_exit_blocked``)은 서로 다른 파일에 있다. 둘이
# 갈리면 봉쇄된 호가에서 체결을 주장하거나(과대 낙관) 열린 호가에서 진입을 잃는다(과대 비관).
# 아래는 그 **교차 계약을 잠그는** 테스트다 — 판정식을 다시 구현하지 않고, 네 상태 각각에서
# 두 defer 결정이 무엇이어야 하는지만 못박는다.


def _blocked(snap: PriceSnapshot) -> tuple[bool, bool]:
    from stockbot.app.runtime.shadow_lifecycle import ShadowBook

    return ShadowBook._buy_entry_blocked(snap), ShadowBook._sell_exit_blocked(snap)


def test_upper_lock_defers_buy_only() -> None:
    """상한가 lock(매도 잔량 0) = 매수 공급 부재 → BUY defer. SELL 은 막지 않는다."""
    snap = _snapshot(price=92_000.0, best_ask_qty=0.0)
    assert classify_price_limit_state(snap) is PriceLimitState.UPPER_LOCK
    assert _blocked(snap) == (True, False)


def test_lower_lock_defers_sell_only() -> None:
    """하한가 lock(매수 잔량 0) = 매도 수요 부재 → SELL defer. BUY 는 막지 않는다."""
    snap = _snapshot(price=50_000.0, best_bid_qty=0.0)
    assert classify_price_limit_state(snap) is PriceLimitState.LOWER_LOCK
    assert _blocked(snap) == (False, True)


def test_tradable_at_a_band_defers_neither_side() -> None:
    """가격이 밴드에 닿아도 반대편 잔량이 있으면 TRADABLE — 어느 쪽도 유예하지 않는다."""
    at_upper = _snapshot(price=92_000.0, best_ask_qty=5.0)
    at_lower = _snapshot(price=50_000.0, best_bid_qty=5.0)
    assert classify_price_limit_state(at_upper) is PriceLimitState.TRADABLE
    assert classify_price_limit_state(at_lower) is PriceLimitState.TRADABLE
    assert _blocked(at_upper) == (False, False)
    assert _blocked(at_lower) == (False, False)


def test_unknown_depth_at_a_band_defers_that_side() -> None:
    """밴드에 닿았는데 잔량이 미상이면 UNKNOWN — **체결을 주장하지 않는다**(부재를 유동성으로
    강등 금지). 반대편은 그대로 열린다."""
    at_upper = _snapshot(price=92_000.0, best_ask_qty=None)
    at_lower = _snapshot(price=50_000.0, best_bid_qty=None)
    assert classify_price_limit_state(at_upper) is PriceLimitState.UNKNOWN
    assert classify_price_limit_state(at_lower) is PriceLimitState.UNKNOWN
    assert _blocked(at_upper) == (True, False)
    assert _blocked(at_lower) == (False, True)


def test_price_inside_the_band_defers_neither_side() -> None:
    inside = _snapshot(price=71_000.0)
    assert classify_price_limit_state(inside) is PriceLimitState.TRADABLE
    assert _blocked(inside) == (False, False)


def test_legacy_snapshot_without_bands_keeps_the_old_fill_model() -> None:
    """밴드 자체가 없는 provider/legacy 스냅샷은 UNKNOWN 이지만 유예하지 않는다 — 비교할 밴드가
    없으면 '봉쇄'를 주장할 근거도 없다(구 동작 보존, defer 두 함수의 명시 계약)."""
    legacy = _snapshot(session_upper_limit=None, session_lower_limit=None)
    assert classify_price_limit_state(legacy) is PriceLimitState.UNKNOWN
    assert _blocked(legacy) == (False, False)
