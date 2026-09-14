"""Tests for RG-M2 gross exposure aggregation (_compute_gross_exposure).

Pure function: aggregates committed portfolio notional from bot-owned HELD inventory (broker
holdings minus external — includes managed AND naked/boot-blocked positions) + open/working BUY
intents, deduped per symbol at the MAX commitment. Feeds both the OrderTickReport observation
(Stage A) and the RiskEngine gross cap (Stage B).
"""
from __future__ import annotations

from stockbot.portfolio.capital_accounting import GrossExposure, compute_gross_exposure
from stockbot.position.position_store import OpenBuyIntent
from stockbot.shared.contracts.feed_models import PriceSnapshot
from stockbot.shared.kis.order_records import Holding

_RUN = "paper-20260611T0600Z-ab12"
_TS = "2026-06-11T06:00:00+00:00"


def _holding(symbol: str, qty: int, *, avg: float = 70_000.0, cur: float | None = None) -> Holding:
    return Holding(symbol=symbol, qty=qty, avg_price=avg, current_price=cur)


def _intent(
    symbol: str, qty: int, *, stop: float = 69_000.0, commit: float | None = None
) -> OpenBuyIntent:
    return OpenBuyIntent(
        order_id=f"{_RUN}:{symbol}:1", symbol=symbol, qty=qty, stop_loss=stop,
        run_id=_RUN, created_at_utc=_TS, broker_order_no=None, commit_price=commit,
    )


def _snap(symbol: str, price: float) -> PriceSnapshot:
    return PriceSnapshot(symbol=symbol, ts_iso=_TS, price=price)


def test_empty_is_zero_and_priced():
    g = compute_gross_exposure((), frozenset(), {}, {}, {})
    assert g == GrossExposure(gross_krw=0.0, priced_fully=True)


def test_single_held_priced_uses_market_value():
    # qty 10 * snapshot 71_000 = 710_000 (market value, not the 70_000 purchase avg).
    g = compute_gross_exposure(
        (_holding("A", 10, avg=70_000.0),), frozenset(), {}, {"A": _snap("A", 71_000.0)}, {}
    )
    assert g.gross_krw == 710_000.0
    assert g.priced_fully is True


def test_held_unpriced_falls_back_to_purchase_avg():
    # No snapshot, no last_price -> broker purchase-avg cost basis (never skip); priced_fully False.
    g = compute_gross_exposure(
        (_holding("A", 10, avg=70_000.0),), frozenset(), {}, {"A": None}, {}
    )
    assert g.gross_krw == 700_000.0
    assert g.priced_fully is False


def test_held_unpriced_uses_last_price_before_avg():
    # A last PRICED sighting beats the cost-basis fallback (still priced_fully False).
    g = compute_gross_exposure(
        (_holding("A", 10, avg=70_000.0),), frozenset(), {}, {"A": None}, {"A": 72_000.0}
    )
    assert g.gross_krw == 720_000.0
    assert g.priced_fully is False


def test_held_zero_price_snapshot_falls_back():
    # A present-but-non-finite snapshot (price 0) is unpriced (has_finite_price False) -> next
    # fallback is the broker current_price (here absent) then avg.
    g = compute_gross_exposure(
        (_holding("A", 10, avg=70_000.0),), frozenset(), {}, {"A": _snap("A", 0.0)}, {}
    )
    assert g.gross_krw == 700_000.0
    assert g.priced_fully is False


def test_held_unpriced_prefers_current_price_over_avg():
    # Market-value cap: an appreciated holding (current 20_000 > avg 10_000) with no snapshot must
    # use the broker current price, not the cost basis — avg-only would UNDER-count (Codex MAJOR).
    g = compute_gross_exposure(
        (_holding("A", 100, avg=10_000.0, cur=20_000.0),), frozenset(), {}, {"A": None}, {}
    )
    assert g.gross_krw == 2_000_000.0  # 100 * current 20_000, not 100 * avg 10_000
    assert g.priced_fully is False


def test_external_holding_excluded():
    # Operator-declared / non-bot inventory is NOT the bot's exposure.
    g = compute_gross_exposure(
        (_holding("A", 10, avg=70_000.0), _holding("B", 5, avg=50_000.0)),
        frozenset({"B"}),
        {},
        {"A": _snap("A", 70_000.0), "B": _snap("B", 50_000.0)},
        {},
    )
    assert g.gross_krw == 700_000.0  # only A
    assert g.priced_fully is True


def test_naked_holding_with_no_managed_position_still_counts():
    # The CRITICAL fix: a held symbol with NO managed Position (naked / boot-blocked clamp/surplus)
    # still occupies capital and MUST count — it is bot-owned (not external).
    g = compute_gross_exposure(
        (_holding("NAKED", 100, avg=10_000.0),),
        frozenset(),  # not external -> bot-owned
        {},
        {"NAKED": _snap("NAKED", 10_000.0)},
        {},
    )
    assert g.gross_krw == 1_000_000.0
    assert g.priced_fully is True


def test_open_buy_commit_price_is_deterministic():
    # A resting/in-flight BUY with a durable commit_price needs NO snapshot — deterministic notional,
    # priced_fully stays True (commit is a known commitment, not a fallback).
    g = compute_gross_exposure(
        (), frozenset(), {"B": _intent("B", 10, commit=50_000.0)}, {}, {}
    )
    assert g.gross_krw == 500_000.0
    assert g.priced_fully is True


def test_open_buy_legacy_no_commit_uses_snapshot_marked_estimate():
    # A pre-RG-M2 intent (no commit_price) prices off the snapshot but flags priced_fully False
    # (legacy fallback path).
    g = compute_gross_exposure(
        (), frozenset(), {"B": _intent("B", 10, commit=None)}, {"B": _snap("B", 51_000.0)}, {}
    )
    assert g.gross_krw == 510_000.0
    assert g.priced_fully is False


def test_open_buy_legacy_fully_unpriced_uses_stop_floor():
    # No commit_price, no snapshot, no last_price: the documented stop_loss floor (rare; legacy only).
    g = compute_gross_exposure(
        (), frozenset(), {"B": _intent("B", 10, stop=48_000.0, commit=None)}, {"B": None}, {}
    )
    assert g.gross_krw == 480_000.0
    assert g.priced_fully is False


def test_held_plus_open_buy_different_symbols_sum():
    g = compute_gross_exposure(
        (_holding("A", 10, avg=70_000.0),),
        frozenset(),
        {"B": _intent("B", 5, commit=50_000.0)},
        {"A": _snap("A", 70_000.0)},
        {},
    )
    assert g.gross_krw == 700_000.0 + 250_000.0
    assert g.priced_fully is True


def test_same_symbol_held_and_open_buy_counted_once_at_max():
    # C3 S6b overlap: a partial fill is HELD (5 shares) while its BUY (qty 10) is still working —
    # both present for the SAME symbol. Count ONCE at the larger commitment (10), never 5+10.
    g = compute_gross_exposure(
        (_holding("A", 5, avg=70_000.0),),
        frozenset(),
        {"A": _intent("A", 10, commit=70_000.0)},
        {"A": _snap("A", 70_000.0)},
        {},
    )
    assert g.gross_krw == 700_000.0  # 10 * 70_000, not 5*70_000 + 10*70_000
    assert g.priced_fully is True


def test_same_symbol_held_wins_when_larger():
    # If the held position is the larger commitment (20 vs open intent 3), it wins the max.
    g = compute_gross_exposure(
        (_holding("A", 20, avg=70_000.0),),
        frozenset(),
        {"A": _intent("A", 3, commit=70_000.0)},
        {"A": _snap("A", 70_000.0)},
        {},
    )
    assert g.gross_krw == 20 * 70_000.0
