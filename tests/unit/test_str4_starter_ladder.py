"""STR-4 — 스타터(ENTER_SMALL) + 계획 사다리 1R 불변식 회귀.

커버:
  ① 스타터 라벨: 사이저가 ``capped_by=STARTER_CAPPED_BY`` 를 찍은 IMMEDIATE 진입은 ``ENTER_SMALL``
     (전량 진입 ``ENTER_NOW`` 와 원장에서 구분된다). 수량·가격·리스크는 라벨과 무관하게 불변.
  ② 스타터가 아닌 경로(전량 IMMEDIATE·PULLBACK_LIMIT·WATCH/QUEUE/REJECT/BLOCK)는 라벨 무변경.
  ③ 스타터 + 사다리 **총 리스크 = 1R 불변식**: ``build_loose_tranche_plan`` 이 낸 계획의
     Σ qty_i x (price_i - plan_stop) <= 전량을 현재가에 넣었을 때의 1R.
  ④ anti-martingale: 가격 하강 · 수량 비증가 · 단일 plan_stop · leg1 IMMEDIATE / leg2·3 resting LIMIT.
  ⑤ 어휘 드리프트 가드: ``STARTER_CAPPED_BY`` 가 생산자(order_loop)의 리터럴과 같은 문자열.
"""
from __future__ import annotations

import math
from dataclasses import replace
from datetime import datetime
from itertools import pairwise
from pathlib import Path

import pytest

from stockbot.entry.activation.models import ActivationResult, ActivationState
from stockbot.entry.conviction import ConvictionGrade
from stockbot.entry.entry_decider import STARTER_CAPPED_BY, EntryDecider, TriggerIntent
from stockbot.entry.loose_entry import (
    LooseEntryParams,
    build_loose_tranche_plan,
)
from stockbot.entry.tranche_plan import TrancheTrigger
from stockbot.risk.models import RiskResult
from stockbot.shared.contracts.entry_decision_schema import EntryAction
from stockbot.shared.quant.risk_sizer import SizingResult

_NOW_ISO = "2026-09-15T00:00:00+00:00"


def _activated() -> ActivationResult:
    return ActivationResult(
        state=ActivationState.ACTIVATED, outcomes={}, unmet=(), rvol_band="CONFIRMED",
    )


def _sizing(*, capped_by: str | None) -> SizingResult:
    """1R 예산이 20주를 샀고(per-share risk 500) 그 중 스타터로 7주만 남긴 형상."""
    return SizingResult(
        qty=7,
        stop_loss=9_500.0,
        atr_mult_used=1.2,
        per_share_risk=500.0,
        risk_amount_krw=3_500.0,
        notional_krw=70_000.0,
        capped_by=capped_by,
        reason=None,
        stop_basis="structure",
    )


def _decide(trigger: TriggerIntent, *, capped_by: str | None, limit_price=None):
    return EntryDecider().decide(
        run_id="run", trading_date="2026-09-15", symbol="005930",
        activation=_activated(), trigger=trigger,
        risk=RiskResult.passed((), rr_checked=False),
        sizing=_sizing(capped_by=capped_by),
        entry_price=10_000.0, limit_price=limit_price,
        conviction=ConvictionGrade(grade="A", score=3, risk_multiplier=1.5, inputs={}),
        strategy_id="S04_swing_breakout",
    )


# ── ① 스타터 라벨 ───────────────────────────────────────────────────────────────
def test_starter_marked_sizing_yields_enter_small():
    d = _decide(TriggerIntent.IMMEDIATE, capped_by=STARTER_CAPPED_BY)
    assert d.action is EntryAction.ENTER_SMALL
    assert d.is_entering is True
    assert d.reason == "starter_tranche:A"
    # 라벨만 바뀐다 — 수량·스톱·리스크는 사이저 값 그대로.
    assert (d.qty, d.stop_loss, d.per_share_risk) == (7, 9_500.0, 500.0)
    assert d.risk_amount_krw == pytest.approx(3_500.0)


def test_full_size_immediate_stays_enter_now():
    d = _decide(TriggerIntent.IMMEDIATE, capped_by=None)
    assert d.action is EntryAction.ENTER_NOW
    assert d.reason == "graded_size:A"


def test_other_cap_reasons_are_not_starters():
    """명목·참여율 상한으로 줄어든 수량은 스타터가 아니다(축이 섞이면 원장이 거짓이 된다)."""
    for cap in ("max_position", "participation", "max_position+participation",
                "favorable_fill_rescale"):
        assert _decide(TriggerIntent.IMMEDIATE, capped_by=cap).action is EntryAction.ENTER_NOW


def test_pullback_limit_is_never_a_starter():
    """스타터는 '자리 도달 전 즉시'다 — 지정가 대기 체결은 본 진입 경로다."""
    d = _decide(TriggerIntent.PULLBACK_LIMIT, capped_by=STARTER_CAPPED_BY, limit_price=9_900.0)
    assert d.action is EntryAction.ENTER_LIMIT_PULLBACK


@pytest.mark.parametrize("trigger", [TriggerIntent.WATCH, TriggerIntent.QUEUE])
def test_waiting_intents_unaffected_by_starter_mark(trigger):
    d = _decide(trigger, capped_by=STARTER_CAPPED_BY, limit_price=9_900.0)
    assert d.action in (EntryAction.WATCH_TRIGGER, EntryAction.QUEUE_PULLBACK)
    assert d.qty == 0


# ── ③④ 스타터 + 사다리 1R 불변식 ───────────────────────────────────────────────
def _plan(planned_qty: int, structures: list[float], *, fraction: float = 1.0 / 3.0):
    return build_loose_tranche_plan(
        plan_id="run:005930:loose",
        symbol="005930",
        entry_price=10_000.0,
        plan_stop=9_000.0,
        planned_qty=planned_qty,
        tranche_fraction=fraction,
        structures_below=structures,
        account_equity=100_000_000.0,
        max_position_pct=20.0,
        created_at=datetime.fromisoformat(_NOW_ISO),
    )


def test_starter_plus_ladder_total_risk_within_one_r():
    planned_qty = 30                     # 1R = 30 x (10_000 - 9_000) = 30,000
    plan = _plan(planned_qty, [9_700.0, 9_400.0])
    assert plan is not None
    one_r = planned_qty * (10_000.0 - 9_000.0)
    assert plan.total_risk_krw() <= one_r + 1e-9
    # 전량 계획이 보존된다(스타터가 계획을 줄이는 것이 아니라 **시점**만 나눈다).
    assert plan.total_qty() == planned_qty
    # 스타터(leg1) = 계획 수량의 1/3 (정수 주식은 ceil — 잔여를 3 leg 에 담기 위함).
    assert plan.legs[0].qty == math.ceil(planned_qty / 3)


def test_ladder_is_anti_martingale_and_legs_rest_as_limits():
    plan = _plan(30, [9_700.0, 9_400.0])
    assert plan is not None
    prices = [leg.trigger_price for leg in plan.legs]
    qtys = [leg.qty for leg in plan.legs]
    assert prices == sorted(prices, reverse=True)          # 가격 하강
    assert all(a >= b for a, b in pairwise(qtys))           # 수량 비증가
    assert all(plan.plan_stop < p for p in prices)          # 단일 plan_stop 이 전 leg 아래
    # leg1 = 스타터(즉시) · leg2·3 = resting LIMIT (터치 후 MARKET 아님 — 계획가 체결).
    assert plan.legs[0].trigger is TrancheTrigger.IMMEDIATE
    assert all(leg.trigger is TrancheTrigger.PULLBACK_LIMIT for leg in plan.legs[1:])


def test_ladder_refused_when_structures_cannot_hold_remaining_qty():
    """구조 레벨이 없으면 스타터만 담그고 잔량을 공중에 띄우지 않는다(부분 포지션 금지)."""
    assert _plan(30, []) is None


def test_starter_fraction_prior_is_one_third():
    """STRATEGY.md §5-2 '계획 1R 의 1/3' — prior 값이 코드 기본값과 같다."""
    assert LooseEntryParams().first_tranche_fraction == pytest.approx(1.0 / 3.0)


# ── ⑤ 어휘 드리프트 가드 ────────────────────────────────────────────────────────
def test_starter_capped_by_matches_producer_literal():
    """생산자(order_loop 의 loose 1차 사이징)와 소비자(decider)가 같은 문자열을 쓰는가.

    STR-3(2026-09-15): 생산자가 리터럴 대신 이 상수를 **import** 하도록 바뀌었다 — 어휘 갈림의
    자리가 구조적으로 사라졌다. 소스 대조는 그 배선(상수 사용 2지점)을 그대로 확인한다.
    import 판정은 AST 로 한다 — 문자열 대조는 import 줄을 괄호로 감싸는 포맷 변경만으로 깨져
    "배선이 사라졌다"는 거짓 경보를 낸다(실제로 그렇게 한 번 깨졌다).
    """
    import ast

    assert STARTER_CAPPED_BY == "loose_first_tranche"
    src = Path("stockbot/app/runtime/order_loop.py").read_text(encoding="utf-8")
    imported = {
        alias.name
        for node in ast.walk(ast.parse(src))
        if isinstance(node, ast.ImportFrom) and node.module == "stockbot.entry.entry_decider"
        for alias in node.names
    }
    assert "STARTER_CAPPED_BY" in imported
    assert src.count("capped_by=STARTER_CAPPED_BY") == 2  # 사다리 경로 + 단일 leg 경로
    assert f'capped_by="{STARTER_CAPPED_BY}"' not in src  # 리터럴 재선언 0


def test_sizing_result_carries_capped_by_through_replace():
    """생산자가 쓰는 조립 방식(``replace(sizing, capped_by=...)``)이 실제로 각인을 보존한다."""
    marked = replace(_sizing(capped_by=None), capped_by=STARTER_CAPPED_BY)
    assert marked.capped_by == STARTER_CAPPED_BY
