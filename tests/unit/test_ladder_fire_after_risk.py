"""EB residual: ladder leg1 fire_gate 는 risk 통과 후에만 (ENTERED orphan 방지)."""
from __future__ import annotations

from types import SimpleNamespace
from unittest.mock import MagicMock

from stockbot.app.runtime.order_loop import LadderBuild, LoopLedger, _submit_ladder_leg1
from stockbot.position.position_store import LadderTrigger
from stockbot.risk.models import HardBlockCode, RiskResult
from stockbot.scenario.scenario_queue import LEG1
from stockbot.shared.contracts.candidate_schema import (
    CandidateItem,
    EngineFamilyScores,
    KeyLevels,
)
from stockbot.shared.contracts.feed_models import PriceSnapshot
from stockbot.shared.quant.risk_sizer import SizingResult


def _cand() -> CandidateItem:
    return CandidateItem(
        symbol="005930",
        rank=1,
        context_score=80.0,
        intraday_potential_score=70.0,
        swing_context_score=60.0,
        candidate_types=("INTRADAY_MOMENTUM",),
        engine_family_scores=EngineFamilyScores(),
        allowed_playbooks=("INTRADAY_PULLBACK_RETEST",),
        key_levels=KeyLevels(support=90.0),
        activation_required=(),
        risk_flags=(),
        engine_votes=(),
        style="DAY",
        scenario_entry=100.0,
        scenario_stop=90.0,
        scenario_target=120.0,
    )


def _sizing(qty: int = 10) -> SizingResult:
    return SizingResult(
        qty=qty,
        stop_loss=90.0,
        atr_mult_used=1.0,
        per_share_risk=10.0,
        risk_amount_krw=100.0 * qty,
        notional_krw=100.0 * qty,
        capped_by=None,
        reason=None,
        stop_basis="structure",
    )


def _build() -> LadderBuild:
    trig = LadderTrigger(
        symbol="005930",
        strategy_id="S03_pullback",
        leg1_price=100.0,
        leg2_price=95.0,
        leg2_qty=5,
        plan_stop=90.0,
        support_level=90.0,
        zone_hi=100.0,
        zone_lo=95.0,
        trading_date="2026-07-15",
        run_id="run1",
        created_at_utc="2026-07-15T01:00:00+00:00",
    )
    return LadderBuild(
        entry_price=100.0,
        leg1_sizing=_sizing(10),
        trigger=trig,
        strategy_id="S03_pullback",
        structure_lo=90.0,
        daily_atr=2000.0,
    )


def test_ladder_risk_block_does_not_call_fire_gate():
    """risk REJECT 시 fire_gate 미호출 → ENTERED orphan 0."""
    fire_calls: list[tuple] = []

    def fire_gate(sym: str, pb: str | None, leg: str) -> bool:
        fire_calls.append((sym, pb, leg))
        return True

    rt = MagicMock()
    rt.risk_engine.evaluate.return_value = RiskResult.blocked(
        HardBlockCode.PORTFOLIO_HEAT, "heat test",
    )
    rt.indicators.get_rsi.return_value = None
    rt.risk_tracker = MagicMock()

    runtime = MagicMock()
    runtime.run_id = "run1"
    ledger = LoopLedger()
    snap = PriceSnapshot(
        symbol="005930", ts_iso="2026-07-15T01:00:00+00:00", price=100.0,
    )

    sub = _submit_ladder_leg1(
        runtime, rt, _cand(), _build(), snap,
        open_symbols=frozenset(),
        ledger=ledger,
        account_equity=10_000_000.0,
        kill_switch_active=False,
        daily_pnl_pct=0.0,
        data_quality_status="OK",
        trading_date="2026-07-15",
        cumulative_drawdown_pct=0.0,
        gross_exposure_krw=0.0,
        open_risk_krw=0.0,
        equity_source_stale=False,
        raw_rvol=1.5,
        fire_gate=fire_gate,
        fire_playbook="INTRADAY_PULLBACK_RETEST",
    )
    assert sub.submitted is False
    assert "ladder_risk_block" in (sub.reason or "")
    assert fire_calls == []  # ★ risk 전 fire 금지


def test_ladder_risk_pass_calls_fire_gate_before_submit(monkeypatch):
    """risk 통과 시 fire_gate 호출; fire False 면 submit 안 함."""
    fire_calls: list[tuple] = []

    def fire_gate(sym: str, pb: str | None, leg: str) -> bool:
        fire_calls.append((sym, pb, leg))
        return False  # refire block

    rt = MagicMock()
    rt.risk_engine.evaluate.return_value = RiskResult.passed((), rr_checked=False)
    rt.indicators.get_rsi.return_value = None
    rt.risk_tracker = MagicMock()

    runtime = MagicMock()
    runtime.run_id = "run1"
    ledger = LoopLedger()
    snap = PriceSnapshot(
        symbol="005930", ts_iso="2026-07-15T01:00:00+00:00", price=100.0,
    )

    submit_called = {"n": 0}

    def _fake_submit(*_a, **_k):
        submit_called["n"] += 1
        return SimpleNamespace(symbol="005930", submitted=True, action="ENTER_LIMIT_PULLBACK")

    import stockbot.app.runtime.order_loop as ol

    monkeypatch.setattr(ol, "_submit_entry_buy", _fake_submit)

    sub = _submit_ladder_leg1(
        runtime, rt, _cand(), _build(), snap,
        open_symbols=frozenset(),
        ledger=ledger,
        account_equity=10_000_000.0,
        kill_switch_active=False,
        daily_pnl_pct=0.0,
        data_quality_status="OK",
        trading_date="2026-07-15",
        cumulative_drawdown_pct=0.0,
        gross_exposure_krw=0.0,
        open_risk_krw=0.0,
        equity_source_stale=False,
        raw_rvol=1.5,
        fire_gate=fire_gate,
        fire_playbook="INTRADAY_PULLBACK_RETEST",
    )
    assert fire_calls == [("005930", "INTRADAY_PULLBACK_RETEST", LEG1)]
    assert sub.submitted is False
    assert sub.reason == "scenario_refire_blocked"
    assert submit_called["n"] == 0
