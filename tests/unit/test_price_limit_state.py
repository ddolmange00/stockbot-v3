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
