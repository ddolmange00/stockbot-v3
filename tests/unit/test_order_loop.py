"""Tests for the order-capable loop runtime assembly + boot reconcile (S4a).

Builds an OrderRuntime against a MockTransport with ENABLE_TRADING=true (the only way the
gated KisOrderClient will construct), then drives boot_rehydrate_or_halt with injected
holdings to exercise every RehydratePlan bucket: re_adopt / clamp / surplus / drop /
quarantine / HALT. No real orders — this module wires no submit call (S5/S6).
"""
from __future__ import annotations

import inspect

import httpx
import pytest

from common.utils.env_loader import Settings
from v3_trader.execution.kis_order_client import OrderGateError
from v3_trader.execution.kis_order_records import Holding
from v3_trader.feed.replay_feed import NullIndicatorFeed
from v3_trader.position.models import Position, PositionState
from v3_trader.runtime import order_loop as order_loop_mod
from v3_trader.runtime.live_boot import build_live_runtime
from v3_trader.runtime.order_loop import (
    OrderLoopHalt,
    OrderRuntime,
    boot_rehydrate_or_halt,
    build_order_runtime,
)
from v3_trader.runtime.position_store import RuntimeState

PAPER_URL = "https://openapivts.koreainvestment.com:29443"
NOW = "2026-05-30T06:00:00+00:00"
ACCT = "12345678"


def _settings(tmp_path, *, enable_trading="true", **overrides):
    base = {
        "KIS_ENV": "paper", "KIS_BASE_URL": PAPER_URL,
        "KIS_APP_KEY": "k" * 36, "KIS_APP_SECRET": "s" * 180,
        "KIS_ACCOUNT_NO": ACCT, "KIS_ACCOUNT_PD": "01",
        "ENABLE_TRADING": enable_trading,
        "SHARED_STATE_DIR": str(tmp_path / "state"),
        "SHARED_LOG_DIR": str(tmp_path / "logs"),
    }
    base.update(overrides)
    return Settings({k: v for k, v in base.items() if v is not None}, "test")


def _transport():
    def handler(request: httpx.Request) -> httpx.Response:
        if request.url.path == "/oauth2/tokenP":
            return httpx.Response(200, json={"access_token": "t", "expires_in": 86400})
        return httpx.Response(200, json={"rt_cd": "0", "output1": []})  # pragma: no cover

    return httpx.MockTransport(handler)


def _order_runtime(tmp_path, *, enable_trading="true") -> OrderRuntime:
    http = httpx.Client(transport=_transport())
    rt = build_live_runtime(
        _settings(tmp_path, enable_trading=enable_trading), now_iso=NOW, nonce="ab12", http=http
    )
    return build_order_runtime(rt)


def _position(symbol="005930", qty=10, *, entry=70000.0, stop=69000.0):
    return Position(
        run_id="paper-20260530T0600Z-ab12",
        symbol=symbol,
        entry_price=entry,
        initial_stop=stop,
        per_share_risk=entry - stop,
        qty_initial=qty,
        qty_open=qty,
        current_stop=stop,
        high_water_price=entry,
        state=PositionState.INITIAL_RISK,
    )


def _h(symbol, qty, avg=70000.0):
    return Holding(symbol=symbol, qty=qty, avg_price=avg, current_price=avg)


# -- build_order_runtime (ENABLE_TRADING enforced by construction) -----------

def test_build_order_runtime_assembles_when_trading_enabled(tmp_path):
    rt = _order_runtime(tmp_path)
    assert isinstance(rt, OrderRuntime)
    assert rt.order_client is not None
    assert rt.sidecar is not None
    assert rt.position_store is not None
    assert rt.position_manager is not None
    # read path is the embedded observe runtime
    assert rt.observe.client is not None


def test_build_order_runtime_refuses_without_enable_trading(tmp_path):
    with pytest.raises(OrderGateError):
        _order_runtime(tmp_path, enable_trading="false")


# -- indicators_factory (B-1-2 live opt-in; default stays structural-0) -------

class _SentinelIndicators:
    """Minimal IndicatorFeed stub — rvol/atr None keeps it structural-0-safe."""

    def get_rvol(self, symbol, today_volume=None):
        return None

    def get_atr(self, symbol):
        return None


def test_build_order_runtime_default_indicators_is_null(tmp_path):
    # No indicators / no factory -> NullIndicatorFeed -> live entries structural 0.
    rt = _order_runtime(tmp_path)
    assert isinstance(rt.indicators, NullIndicatorFeed)


def test_indicators_factory_receives_observe_client(tmp_path):
    http = httpx.Client(transport=_transport())
    runtime = build_live_runtime(_settings(tmp_path), now_iso=NOW, nonce="ab12", http=http)
    seen = {}

    def factory(client):
        seen["client"] = client
        return _SentinelIndicators()

    rt = build_order_runtime(runtime, indicators_factory=factory)
    assert isinstance(rt.indicators, _SentinelIndicators)
    # the factory must be handed the INTERNALLY built read-only client (shared token/http)
    assert seen["client"] is rt.observe.client


def test_explicit_indicators_wins_over_factory(tmp_path):
    http = httpx.Client(transport=_transport())
    runtime = build_live_runtime(_settings(tmp_path), now_iso=NOW, nonce="ab12", http=http)
    called = False

    def factory(client):
        nonlocal called
        called = True
        return _SentinelIndicators()

    explicit = NullIndicatorFeed()
    rt = build_order_runtime(runtime, indicators=explicit, indicators_factory=factory)
    assert rt.indicators is explicit
    assert called is False


# -- boot_rehydrate_or_halt --------------------------------------------------

def test_boot_cold_empty_state_no_holdings(tmp_path):
    rt = _order_runtime(tmp_path)
    result = boot_rehydrate_or_halt(rt, holdings=())
    assert result.managed == {}
    assert result.blocked_symbols == frozenset()
    assert not result.plan.requires_halt


def test_boot_re_adopts_matching_position(tmp_path):
    rt = _order_runtime(tmp_path)
    rt.position_store.save(
        RuntimeState(positions={"005930": _position("005930", 10)}, declared_external=frozenset())
    )
    result = boot_rehydrate_or_halt(rt, holdings=(_h("005930", 10),))
    assert set(result.managed) == {"005930"}
    assert result.managed["005930"].qty_open == 10
    assert result.blocked_symbols == frozenset()


def test_boot_halts_on_unattributable_holding(tmp_path):
    # held inventory neither managed nor declared-external -> HALT (operator triage).
    rt = _order_runtime(tmp_path)
    with pytest.raises(OrderLoopHalt):
        boot_rehydrate_or_halt(rt, holdings=(_h("005180", 1),))


def test_boot_quarantines_declared_external(tmp_path):
    rt = _order_runtime(tmp_path)
    rt.position_store.save(
        RuntimeState(positions={}, declared_external=frozenset({"005180"}))
    )
    result = boot_rehydrate_or_halt(rt, holdings=(_h("005180", 1, avg=72600.0),))
    assert result.quarantined == frozenset({"005180"})
    assert result.managed == {}
    assert not result.plan.requires_halt


def test_boot_drops_managed_position_flat_in_balance(tmp_path):
    rt = _order_runtime(tmp_path)
    rt.position_store.save(
        RuntimeState(positions={"005930": _position("005930", 10)}, declared_external=frozenset())
    )
    result = boot_rehydrate_or_halt(rt, holdings=())  # balance flat
    assert result.managed == {}
    assert result.dropped == frozenset({"005930"})


def test_boot_reprotects_clamped_position(tmp_path):
    # balance < managed (shares sold under us) -> RE-ADOPT clamped to the live balance so the
    # synthetic stop re-arms on the remainder, AND block new entries (MAJOR-1 re-protection).
    rt = _order_runtime(tmp_path)
    rt.position_store.save(
        RuntimeState(positions={"005930": _position("005930", 10)}, declared_external=frozenset())
    )
    result = boot_rehydrate_or_halt(rt, holdings=(_h("005930", 4),))
    assert "005930" in result.blocked_symbols
    assert result.managed["005930"].qty_open == 4  # re-adopted, clamped to the balance


def test_boot_blocks_surplus_position_not_managed(tmp_path):
    # balance > managed (unexplained extra) -> NOT auto-managed (anomalous); blocked + surfaced.
    rt = _order_runtime(tmp_path)
    rt.position_store.save(
        RuntimeState(positions={"005930": _position("005930", 10)}, declared_external=frozenset())
    )
    result = boot_rehydrate_or_halt(rt, holdings=(_h("005930", 15),))
    assert "005930" in result.blocked_symbols
    assert "005930" not in result.managed  # surplus is anomalous -> not re-adopted


def test_boot_corrupt_store_propagates(tmp_path):
    from v3_trader.runtime.position_store import StateStoreError

    rt = _order_runtime(tmp_path)
    rt.position_store.path.parent.mkdir(parents=True, exist_ok=True)
    rt.position_store.path.write_text("{ not json")
    with pytest.raises(StateStoreError):
        boot_rehydrate_or_halt(rt, holdings=())


def test_boot_redacted_is_secret_free(tmp_path):
    rt = _order_runtime(tmp_path)
    rt.position_store.save(
        RuntimeState(positions={"005930": _position("005930", 10)}, declared_external=frozenset())
    )
    result = boot_rehydrate_or_halt(rt, holdings=(_h("005930", 10),))
    red = result.redacted()
    assert red["managed"] == ["005930"]
    blob = repr(red)
    assert "s" * 180 not in blob and "k" * 36 not in blob  # no app secret/key


def test_invalidation_is_observe_only_not_entry_gate():
    """S2-c OBSERVE_ONLY 계약 드리프트 가드(Codex /codex-safety 권고): 무효화는 진입 결정에 영향 0
    — would_trigger 식·제출 게이트가 inval을 참조하지 않고, inval은 EntryEvalRow 기록에만 쓰인다.
    진입 veto는 S2-d(별도·attended)에서 의도적으로 이 가드를 갱신하며 붙인다."""
    src = inspect.getsource(order_loop_mod._evaluate_and_submit_entry)
    # would_trigger 식은 무효화를 참조하지 않는다(기존 식 그대로)
    assert "would_trigger = activation.activated and triggering and gate_open" in src
    # 제출 게이트는 would_trigger/skip_submit만 — inval/invalidated 미참조
    assert "if not would_trigger or skip_submit:" in src
    # 무효화 계산은 실제로 일어나되, ``inval.``는 EntryEvalRow 기록 3필드에만 등장한다
    inval_attr_lines = [ln.strip() for ln in src.splitlines() if "inval." in ln]
    assert inval_attr_lines  # 계산/기록이 실재(비공허)
    assert all(
        ln.startswith(("invalidated=inval", "invalidation_fired=inval", "invalidation_skipped=inval"))
        for ln in inval_attr_lines
    ), inval_attr_lines
