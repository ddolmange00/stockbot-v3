"""Tests for PaperBroker -- the deterministic KR-cost fill simulator."""
from __future__ import annotations

import math

import pytest

from stockbot.execution.brokers.shadow_broker import (
    OrderType,
    PaperBroker,
    PaperBrokerError,
    PaperBrokerParams,
    Side,
)
from stockbot.markets.kr.cost_model import DEFAULT_KR_COST
from stockbot.shared.contracts.entry_decision_schema import (
    SCHEMA_VERSION,
    EntryAction,
    EntryDecision,
)

_RUN = "run-2026-05-29-001"
_DATE = "2026-05-29"
_SYM = "005930"
_ENTRY = 70_000.0


def _decision(**over) -> EntryDecision:
    base = {
        "schema_version": SCHEMA_VERSION,
        "run_id": _RUN,
        "decided_at_utc": "2026-05-29T01:00:00+00:00",
        "trading_date": _DATE,
        "symbol": _SYM,
        "action": EntryAction.ENTER_NOW,
        "reason": "full_size",
        "qty": 100,
        "entry_price": _ENTRY,
        "stop_loss": 69_400.0,
        "limit_price": None,
        "per_share_risk": 600.0,
        "risk_amount_krw": 60_000.0,
        "risk_score": 10.0,
        "rr_checked": True,
        "hard_block": None,
    }
    base.update(over)
    return EntryDecision(**base)


# zero-cost broker isolates slippage geometry from commission/tax in arithmetic tests
_FREE = PaperBrokerParams(slippage_bps=5.0, commission_rate_pct=0.0, tax_rate_pct=0.0)


# --------------------------------------------------------------------------- #
# entry: market buy
# --------------------------------------------------------------------------- #

def test_params_reject_insane_slippage():
    """slippage_bps above the sane upper bound (500 bps = 5%) is a config error -> fail loud."""
    with pytest.raises(PaperBrokerError, match="exceeds sane upper bound"):
        PaperBrokerParams(slippage_bps=600.0)
    # the bound itself is accepted (boundary), and the default sits far below.
    assert PaperBrokerParams(slippage_bps=500.0).slippage_bps == 500.0


def test_entry_limit_rejects_non_finite_price():
    """EntryDecision does not validate limit_price finiteness; the broker seam must, or a
    non-finite/<=0 limit would flow straight into net_cash (the MARKET path is guarded by _slip)."""
    for bad in (math.inf, math.nan, 0.0, -1.0):
        dec = _decision(action=EntryAction.ENTER_LIMIT_PULLBACK, limit_price=bad)
        with pytest.raises(PaperBrokerError, match="finite positive limit_price"):
            PaperBroker(_FREE).fill_entry(dec)


def test_entry_rejects_non_positive_qty():
    """Defense-in-depth: a caller that built an entering 'decision' by another route (bypassing
    EntryDecision's qty>=1 rule) must not produce a bogus fill."""
    import types

    stub = types.SimpleNamespace(
        is_entering=True, action=EntryAction.ENTER_NOW, qty=0,
        limit_price=None, entry_price=_ENTRY, run_id=_RUN, symbol=_SYM,
    )
    with pytest.raises(PaperBrokerError, match="qty >= 1"):
        PaperBroker(_FREE).fill_entry(stub)  # type: ignore[arg-type]


def test_entry_market_buy_slips_upward():
    fill = PaperBroker(_FREE).fill_entry(_decision())
    assert fill.side == Side.BUY
    assert fill.order_type == OrderType.MARKET
    # 5 bps of 70,000 = 35 -> fills higher (adverse to buyer)
    assert fill.fill_price == pytest.approx(70_035.0)
    assert fill.requested_price == 70_000.0
    assert fill.slippage_krw == pytest.approx(35.0 * 100)


def test_entry_buy_commission_and_negative_cash():
    broker = PaperBroker(PaperBrokerParams(slippage_bps=0.0, commission_rate_pct=0.015, tax_rate_pct=0.18))
    fill = broker.fill_entry(_decision(qty=100))
    gross = 100 * 70_000.0
    assert fill.gross_notional_krw == pytest.approx(gross)
    assert fill.commission_krw == pytest.approx(gross * 0.015 / 100)
    assert fill.tax_krw == 0.0  # no 증권거래세 on buy
    assert fill.net_cash_krw == pytest.approx(-(gross + fill.commission_krw))


def test_entry_enter_small_is_market():
    fill = PaperBroker(_FREE).fill_entry(_decision(action=EntryAction.ENTER_SMALL, qty=50))
    assert fill.order_type == OrderType.MARKET
    assert fill.qty == 50


def test_entry_limit_pullback_fills_at_limit_no_slippage():
    d = _decision(action=EntryAction.ENTER_LIMIT_PULLBACK, limit_price=69_500.0)
    fill = PaperBroker(_FREE).fill_entry(d)
    assert fill.order_type == OrderType.LIMIT
    assert fill.fill_price == 69_500.0
    assert fill.requested_price == 69_500.0
    assert fill.slippage_krw == 0.0


def test_entry_rejects_non_entering_action():
    d = _decision(action=EntryAction.REJECT, qty=0, stop_loss=None, reason="not_sizable")
    with pytest.raises(PaperBrokerError, match="entering action"):
        PaperBroker().fill_entry(d)


# --------------------------------------------------------------------------- #
# exit: sell
# --------------------------------------------------------------------------- #

def test_exit_market_sell_slips_downward():
    fill = PaperBroker(_FREE).fill_exit(run_id=_RUN, symbol=_SYM, qty=100, price=70_000.0)
    assert fill.side == Side.SELL
    assert fill.order_type == OrderType.MARKET
    assert fill.fill_price == pytest.approx(69_965.0)  # 5 bps lower
    assert fill.slippage_krw == pytest.approx(35.0 * 100)


def test_exit_charges_commission_and_tax():
    broker = PaperBroker(PaperBrokerParams(slippage_bps=0.0, commission_rate_pct=0.015, tax_rate_pct=0.18))
    fill = broker.fill_exit(run_id=_RUN, symbol=_SYM, qty=100, price=70_000.0)
    gross = 100 * 70_000.0
    assert fill.commission_krw == pytest.approx(gross * 0.015 / 100)
    assert fill.tax_krw == pytest.approx(gross * 0.18 / 100)
    assert fill.net_cash_krw == pytest.approx(gross - fill.commission_krw - fill.tax_krw)


def test_exit_limit_no_slippage():
    fill = PaperBroker(_FREE).fill_exit(
        run_id=_RUN, symbol=_SYM, qty=100, price=71_000.0, order_type=OrderType.LIMIT
    )
    assert fill.fill_price == 71_000.0
    assert fill.slippage_krw == 0.0


def test_exit_rejects_zero_qty():
    with pytest.raises(PaperBrokerError, match="qty >= 1"):
        PaperBroker().fill_exit(run_id=_RUN, symbol=_SYM, qty=0, price=70_000.0)


# --------------------------------------------------------------------------- #
# input guards
# --------------------------------------------------------------------------- #

@pytest.mark.parametrize("bad", [float("nan"), float("inf"), 0.0, -1.0])
def test_invalid_reference_price_raises(bad):
    with pytest.raises(PaperBrokerError, match="invalid fill reference price"):
        PaperBroker().fill_exit(run_id=_RUN, symbol=_SYM, qty=10, price=bad)


def test_slippage_bps_configurable():
    broker = PaperBroker(PaperBrokerParams(slippage_bps=20.0, commission_rate_pct=0.0, tax_rate_pct=0.0))
    fill = broker.fill_entry(_decision())
    assert fill.fill_price == pytest.approx(70_000.0 * 1.002)  # 20 bps


# --------------------------------------------------------------------------- #
# single-source cost defaults (no silent drift vs forward-verdict net-of-cost)
# --------------------------------------------------------------------------- #

def test_default_params_derive_from_single_kr_cost_source():
    # Locks the invariant: PaperBroker fill costs and the forward-verdict (DEFAULT_KR_COST)
    # net-of-cost path share ONE default rate source. If someone reintroduces literals into
    # PaperBrokerParams and they drift from DEFAULT_KR_COST, this fails.
    p = PaperBrokerParams()
    assert p.slippage_bps == DEFAULT_KR_COST.slippage_bps
    assert p.commission_rate_pct == DEFAULT_KR_COST.commission_rate_pct
    assert p.tax_rate_pct == DEFAULT_KR_COST.tax_rate_pct


@pytest.mark.parametrize(
    "kwargs",
    [
        {"slippage_bps": -1.0},
        {"commission_rate_pct": -0.01},
        {"tax_rate_pct": float("nan")},
        {"slippage_bps": float("inf")},
    ],
)
def test_injected_params_reject_garbage_rates(kwargs):
    # env-tunable injection is preserved, but an injected nan/inf/negative rate must be rejected
    # before it can corrupt a paper ledger net_cash (validation delegated to KrCostModel's contract).
    with pytest.raises(ValueError):
        PaperBrokerParams(**kwargs)


# --------------------------------------------------------------------------- #
# provenance / serialization
# --------------------------------------------------------------------------- #

def test_to_dict_roundtrips_and_carries_run_id():
    fill = PaperBroker().fill_entry(_decision())
    out = fill.to_dict()
    assert out["run_id"] == _RUN
    assert out["side"] == "buy"
    assert out["order_type"] == "market"
    assert math.isfinite(out["net_cash_krw"])
    assert set(out) == {
        "run_id", "filled_at_utc", "symbol", "side", "order_type", "qty",
        "requested_price", "fill_price", "slippage_krw", "commission_krw",
        "tax_krw", "gross_notional_krw", "net_cash_krw",
    }


# --------------------------------------------------------------------------- #
# market_fill_price: single-source synthetic MARKET fill geometry (shadow + paper)
# --------------------------------------------------------------------------- #

def test_market_fill_price_apply_slippage_off_returns_reference():
    # apply_slippage=False -> fill at the reference price (byte-identical baseline / test isolation).
    b = PaperBroker(_FREE, apply_slippage=False)
    assert b.market_fill_price(70_000.0, Side.BUY) == 70_000.0
    assert b.market_fill_price(70_000.0, Side.SELL) == 70_000.0


def test_market_fill_price_align_tick_snaps_conservatively():
    # align_tick on: buy rounds UP, sell rounds DOWN to the KR grid (tick=100 in 50k-200k band).
    b = PaperBroker(_FREE, align_tick=True)  # 5 bps of 70,000 = 35
    assert b.market_fill_price(70_000.0, Side.BUY) == 70_100.0   # 70,035 -> up
    assert b.market_fill_price(70_000.0, Side.SELL) == 69_900.0  # 69,965 -> down


def test_market_fill_price_no_align_leaves_raw_slip():
    # align_tick off (default): raw slipped price, no grid snap -- preserves the flat _slip geometry.
    b = PaperBroker(_FREE)
    assert b.market_fill_price(70_000.0, Side.BUY) == pytest.approx(70_035.0)
    assert b.market_fill_price(70_000.0, Side.SELL) == pytest.approx(69_965.0)


def test_market_fill_price_size_aware_monotone_and_flat_fallback():
    b = PaperBroker(_FREE)
    spread = 200.0 / 72_000.0 * 10_000.0  # 27.78 bps
    small = b.market_fill_price(72_000.0, Side.BUY, spread_bps=spread, notional=1.0e6, adv=1.0e9, sigma_daily_bps=200.0)
    large = b.market_fill_price(72_000.0, Side.BUY, spread_bps=spread, notional=1.0e8, adv=1.0e9, sigma_daily_bps=200.0)
    assert large > small > 72_000.0                       # size-dependent Bouchaud term grows adverse
    # no quote -> flat slippage_bps fallback (5 bps of 72,000 = 36)
    flat = b.market_fill_price(72_000.0, Side.BUY, notional=1.0e8)
    assert flat == pytest.approx(72_000.0 * (1.0 + 5.0 / 10_000.0))


def test_fill_entry_size_aware_slips_more_than_flat():
    # fill_entry now supports the spread/size context (backward-compatible optional kwargs): a wide
    # live spread makes the MARKET buy fill worse than the flat-rate default path.
    b = PaperBroker(_FREE)
    flat = b.fill_entry(_decision())
    wide = b.fill_entry(_decision(), spread_bps=400.0, notional=1.0e8, adv=1.0e9, sigma_daily_bps=200.0)
    assert wide.fill_price > flat.fill_price
