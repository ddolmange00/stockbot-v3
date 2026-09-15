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

from stockbot.app.runtime import order_loop as order_loop_mod
from stockbot.app.runtime.live_boot import build_live_runtime
from stockbot.app.runtime.order_loop import (
    OrderLoopHalt,
    OrderRuntime,
    boot_rehydrate_or_halt,
    build_order_runtime,
)
from stockbot.entry.conviction import ConvictionParams
from stockbot.execution.brokers.kis_order_client import OrderGateError
from stockbot.market_data.feed.replay_feed import NullIndicatorFeed
from stockbot.position.models import Position, PositionState
from stockbot.position.position_store import RuntimeState
from stockbot.shared.kis.order_records import Holding
from stockbot.shared.utils.env_loader import Settings

PAPER_URL = "https://openapivts.koreainvestment.com:29443"
PROD_URL = "https://openapi.koreainvestment.com:9443"
NOW = "2026-05-30T06:00:00+00:00"
ACCT = "12345678"



# C1b conviction intent 게이트 직교화: 이 파일은 관측/틱 **역학**을 검증한다(등급 정책 아님) — 기본
# 픽스처 후보는 score<3(B등급)라 IMMEDIATE 가 QUEUE 로 강등된다. A 컷을 최소 가능 점수(-1)까지 내려 전 후보 A등급
# (게이트 무발동) 고정. 게이트 검증 = test_conviction_intent_gate.py + test_order_loop_entry.py.
_C1B_GRADE_A = ConvictionParams(grade_a_min=-1, grade_b_min=-2)

def _settings(tmp_path, *, enable_trading="true", **overrides):
    base = {
        "KIS_ENV": "prod", "KIS_BASE_URL": PROD_URL, "CONFIRM_LIVE_TRADING": "YES_I_UNDERSTAND",  # S4 E2 LIVE-only
        "KIS_APP_KEY": "k" * 36, "KIS_APP_SECRET": "s" * 180,
        "KIS_ACCOUNT_NO": ACCT, "KIS_ACCOUNT_PD": "01",
        "ENABLE_TRADING": enable_trading,
        "DATA_STATE_DIR": str(tmp_path / "state"),
        "DATA_LEDGER_DIR": str(tmp_path / "logs"),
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

    def get_rsi(self, symbol):
        return None


def test_build_order_runtime_default_indicators_is_live_on_prod(tmp_path):
    # S4 E2: a LIVE (prod) order build with no indicators/factory auto-wires the LIVE
    # KisIndicatorFeed. The structural-0 NullIndicatorFeed is the opt-out (--no-live-indicators),
    # not the default.
    from stockbot.markets.kr.feed.kis_indicator_feed import KisIndicatorFeed
    rt = _order_runtime(tmp_path)
    assert isinstance(rt.indicators, KisIndicatorFeed)
    assert rt.kospi_regime_feed is not None  # regime LABEL feed paired with the live indicators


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
    from stockbot.position.position_store import StateStoreError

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


def test_invalidation_vetoes_entry_only_not_exit():
    """S2-d 드리프트/안전 가드: 무효화는 **진입만** veto하고 EXIT/청산엔 구조적으로 무접촉.
    (1) would_trigger는 순수 진입조건 정렬 유지(무효화 미참조 → counterfactual 측정 표본 보존)
    (2) 무효화 veto는 would_trigger/skip_submit 게이트와 **별개의 진입-전용 게이트**로 집행(명시 row)
    (3) inval(무효화 보고)은 청산/관리 함수(_manage_position·_submit_market_sell·_apply_exit_fills·
        _stale_protection)에 절대 등장하지 않는다 = EXIT 무조건허용 불변식 보존."""
    entry_src = inspect.getsource(order_loop_mod._evaluate_and_submit_entry)
    # (1) would_trigger 순수 — 무효화 미참조(EntryEvalRow에 그대로 기록). P1(flow/13 S00)이
    # 전략 격리 conjunct(_disabled_id is None)를 추가했으나 무효화는 여전히 미참조.
    assert (
        "activation.activated and triggering and gate_open and _disabled_id is None"
        in entry_src
    )
    # (2) 무효화 veto = would_trigger/skip_submit 게이트와 분리된 진입-전용 게이트
    assert "if not would_trigger or skip_submit:" in entry_src
    assert "if inval.invalidated:" in entry_src
    assert "invalidated_veto" in entry_src
    # (3) 청산/관리 경로는 무효화 보고를 절대 소비하지 않는다(진입만 닿음 = EXIT 안전)
    for fn_name in ("_manage_position", "_submit_market_sell", "_apply_exit_fills", "_stale_protection"):
        src = inspect.getsource(getattr(order_loop_mod, fn_name))
        assert "evaluate_candidate_invalidation" not in src, f"{fn_name} computes invalidation"
        assert "inval.invalidated" not in src and "inval.fired" not in src, f"{fn_name} consumes inval"


def test_invalidation_veto_blocks_entry_before_sizing(tmp_path):
    """S2-d behavioral: would_trigger ∧ inval.invalidated이면 sizer/decider/submit이 호출되지 않고
    EntrySubmissionRow(submitted=False, reason='invalidated_veto:<token>')만 반환 — veto가 진입을
    실제로 막는다(sizer를 폭발 스텁으로 둬 '미호출'을 증명). would_trigger는 순수 유지(precursor 정렬)."""
    import dataclasses

    from stockbot.app.runtime.order_loop import LoopLedger
    from stockbot.entry.activation.models import ActivationResult, ActivationState
    from stockbot.entry.entry_decider import TriggerIntent
    from stockbot.entry.watch.models import WatchResult
    from stockbot.shared.contracts.candidate_schema import (
        CandidateItem,
        EngineFamilyScores,
        KeyLevels,
    )
    from stockbot.shared.contracts.feed_models import PriceSnapshot

    class _StubActivation:
        def evaluate(self, ctx):
            return ActivationResult(
                state=ActivationState.ACTIVATED, outcomes={}, unmet=(), rvol_band=None,
            )

    class _StubWatcher:
        def evaluate(self, candidate, snapshot, *, vi_recent=False, now=None,
                     primary_override=None, sector_caution=False):  # X-3/X-5·D-3 seam · 공존 B mirror
            return WatchResult(
                intent=TriggerIntent.IMMEDIATE, limit_price=None, archetype=None,
                trigger_ref=100.0, ref_source="test",
            )

    class _ExplodingSizer:
        def size_long(self, **kwargs):
            raise AssertionError("sizer must NOT run when invalidation vetoes entry")

    http = httpx.Client(transport=_transport())
    live = build_live_runtime(_settings(tmp_path), now_iso=NOW, nonce="ab12", http=http)
    rt = build_order_runtime(live, conviction_params=_C1B_GRADE_A)
    rt = dataclasses.replace(
        rt,
        observe=dataclasses.replace(rt.observe, activation=_StubActivation(), watcher=_StubWatcher()),
        sizer=_ExplodingSizer(),
    )

    candidate = CandidateItem(
        symbol="005930", rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=60.0, candidate_types=("SWING_BREAKOUT",),
        engine_family_scores=EngineFamilyScores(liquidity=90.0), allowed_playbooks=(),
        key_levels=KeyLevels(support=100.0), activation_required=(), risk_flags=(),
        engine_votes=(), invalidation=("support_break_intraday",),
    )
    # price 98 < support 100*(1-0.5%)=99.5 → support_break_intraday INVALIDATED → 진입 veto
    snap = PriceSnapshot(symbol="005930", ts_iso=NOW, price=98.0, vwap=None)

    eval_row, submission = order_loop_mod._evaluate_and_submit_entry(
        live, rt, candidate, snap, True,
        open_symbols=frozenset(), ledger=LoopLedger(), skip_submit=False,
        account_equity=1e8, kill_switch_active=False, daily_pnl_pct=0.0,
        data_quality_status="ok", trading_date="2026-06-15",
    )
    assert eval_row.would_trigger is True       # precursor 정렬은 순수 유지
    assert eval_row.invalidated is True
    assert submission is not None and submission.submitted is False
    assert submission.action == "no_submit"
    assert submission.reason == "invalidated_veto:support_break_intraday"


# -- F5 (S2-1): main routes KIS_ENV to the mode partition -----------------------

def _write_env(tmp_path, *, kis_env, base_url):
    env_file = tmp_path / "trader.env"
    env_file.write_text(
        f"KIS_ENV={kis_env}\nKIS_BASE_URL={base_url}\nENABLE_TRADING=false\n",
        encoding="utf-8",
    )
    return env_file


def _capture_mode(monkeypatch):
    """Patch build_live_runtime to record the mode main() passes, then abort before the loop."""
    captured = {}

    def _stub(settings, *, now_iso, nonce, mode, **kw):
        captured["mode"] = mode
        raise RuntimeError("stop-after-capture")

    monkeypatch.setattr(order_loop_mod, "build_live_runtime", _stub)
    return captured


def test_main_prod_env_routes_to_live_partition(tmp_path, monkeypatch):
    """F5 (S2-1 firewall): a prod (real-money) env must boot RunMode.LIVE so orders write to the
    disjoint live partition, never the paper store. Capture the mode + abort before the loop."""
    from stockbot.app.runtime.run_mode import RunMode

    env_file = _write_env(tmp_path, kis_env="prod", base_url=PROD_URL)
    captured = _capture_mode(monkeypatch)
    with pytest.raises(RuntimeError, match="stop-after-capture"):
        order_loop_mod.main(["--env-file", str(env_file)])
    assert captured["mode"] is RunMode.LIVE


def test_main_paper_env_routes_to_paper_partition(tmp_path, monkeypatch):
    """A paper env keeps RunMode.PAPER (byte-identical to the pre-F5 default boot)."""
    from stockbot.app.runtime.run_mode import RunMode

    env_file = _write_env(tmp_path, kis_env="paper", base_url=PAPER_URL)
    captured = _capture_mode(monkeypatch)
    with pytest.raises(RuntimeError, match="stop-after-capture"):
        order_loop_mod.main(["--env-file", str(env_file)])
    assert captured["mode"] is RunMode.PAPER
