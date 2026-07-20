"""LooseEntry 결정(순수 함수) 단위 테스트 — 진입모드 매트릭스 전 분기 + params 검증 + env 로더."""
from __future__ import annotations

import math
from datetime import UTC, datetime

import pytest
from trade.entry.entry_decider import TriggerIntent
from trade.entry.loose_entry import (
    LooseEntryParams,
    apply_loose_entry,
    build_loose_tranche_plan,
    decide_loose_entry,
    load_loose_entry_params,
)
from trade.entry.watch.models import Archetype, WatchResult

_PARAMS = LooseEntryParams()


def _decide(**over):
    base = {
        "grade": "A",
        "extension_input": 1,
        "is_breakout_family": True,
        "price": 99.0,
        "trigger": 100.0,   # price 99 = 트리거 아래 1%(3% 밴드 내)
        "params": _PARAMS,
    }
    base.update(over)
    return decide_loose_entry(**base)


# ---------------------------------------------------------------- params 검증
def test_default_params_are_always_active_without_on_off_field():
    d = LooseEntryParams()
    assert not hasattr(d, "enabled")
    assert d.eligible_grades == frozenset({"A", "B"})
    assert abs(d.first_tranche_fraction - 1.0 / 3.0) < 1e-9


@pytest.mark.parametrize("frac", [0.0, -0.1, 0.2, 1.5, math.nan, math.inf])
def test_invalid_tranche_fraction_rejected(frac):
    with pytest.raises(ValueError):
        LooseEntryParams(first_tranche_fraction=frac)


@pytest.mark.parametrize("band", [0.0, -1.0, math.nan, math.inf])
def test_invalid_proximity_rejected(band):
    with pytest.raises(ValueError):
        LooseEntryParams(proximity_band_pct=band)


def test_empty_grades_rejected():
    with pytest.raises(ValueError):
        LooseEntryParams(eligible_grades=frozenset())


# ---------------------------------------------------------------- 결정 분기
def test_eligible_A_within_band_is_loose():
    d = _decide(grade="A")
    assert d.loose is True
    assert abs(d.tranche_fraction - 1.0 / 3.0) < 1e-9
    assert d.reason == "loose_immediate"


def test_eligible_B_is_loose():
    assert _decide(grade="B").loose is True


def test_grade_C_ineligible():
    d = _decide(grade="C")
    assert d.loose is False
    assert d.reason == "grade_ineligible:C"


def test_not_breakout_family_excluded():
    d = _decide(is_breakout_family=False)
    assert d.loose is False
    assert d.reason == "not_breakout_family"


def test_extended_excluded():
    """과열(extension penalty=-1)이면 추격 금지 → 눌림 대기."""
    d = _decide(extension_input=-1)
    assert d.loose is False
    assert d.reason == "extended"


def test_neutral_extension_still_loose():
    """extension 0(중립)은 과열 아님 → loose 유지."""
    assert _decide(extension_input=0).loose is True


def test_already_triggered_excluded():
    """현재가가 트리거 이상이면 기존 IMMEDIATE/QUEUE 경로가 처리(override 불필요)."""
    d = _decide(price=100.0, trigger=100.0)
    assert d.loose is False
    assert d.reason == "already_triggered"
    assert _decide(price=101.0, trigger=100.0).reason == "already_triggered"


def test_below_proximity_band_excluded():
    """트리거에서 3%보다 더 아래면 돌파 임박 아님 → 대기."""
    d = _decide(price=96.0, trigger=100.0)  # 4% 아래 > 3% 밴드
    assert d.loose is False
    assert d.reason == "below_proximity_band"


def test_proximity_band_boundary_inclusive():
    """정확히 밴드 하단(트리거 -3%)은 loose 포함(>=), 그 아래는 제외."""
    p = LooseEntryParams(proximity_band_pct=3.0)
    band_lo = 100.0 * (1.0 - 3.0 / 100.0)  # 97.0
    at = decide_loose_entry(
        grade="A", extension_input=1, is_breakout_family=True,
        price=band_lo, trigger=100.0, params=p,
    )
    assert at.loose is True
    just_below = decide_loose_entry(
        grade="A", extension_input=1, is_breakout_family=True,
        price=band_lo - 0.01, trigger=100.0, params=p,
    )
    assert just_below.loose is False


@pytest.mark.parametrize("price,trigger", [(math.nan, 100.0), (99.0, math.inf), (0.0, 100.0), (99.0, 0.0)])
def test_non_finite_levels_fail_safe(price, trigger):
    d = _decide(price=price, trigger=trigger)
    assert d.loose is False
    assert d.reason == "non_finite_levels"


# ---------------------------------------------------------------- env 로더
class _StubSettings:
    def __init__(self, d):
        self._d = d

    def get_bool(self, k, default=False):
        return self._d.get(k, default)

    def get(self, k, default=None):
        return self._d.get(k, default)

    def get_float(self, k, default):
        return self._d.get(k, default)


def test_load_params_defaults():
    p = load_loose_entry_params(_StubSettings({}))
    assert not hasattr(p, "enabled")
    assert abs(p.first_tranche_fraction - 1.0 / 3.0) < 1e-9
    assert p.proximity_band_pct == 3.0


def test_load_params_env_override():
    p = load_loose_entry_params(_StubSettings({
        "LOOSE_ENTRY_FIRST_TRANCHE_FRACTION": 0.5,
        "LOOSE_ENTRY_PROXIMITY_PCT": 2.0,
        "LOOSE_ENTRY_ELIGIBLE_GRADES": "A,C",
    }))
    assert p.first_tranche_fraction == 0.5
    assert p.proximity_band_pct == 2.0
    assert p.eligible_grades == frozenset({"A", "C"})


def test_apply_loose_entry_upgrades_watch_and_preserves_other_verdicts():
    watch = WatchResult(
        intent=TriggerIntent.WATCH,
        limit_price=None,
        archetype=Archetype.BREAKOUT,
        trigger_ref=100.0,
        ref_source="resistance",
    )
    upgraded, decision = apply_loose_entry(
        watch,
        grade="A",
        extension_input=1,
        is_breakout_family=True,
        price=99.0,
        params=LooseEntryParams(),
    )
    assert upgraded.intent is TriggerIntent.IMMEDIATE
    assert upgraded.limit_price is None
    assert decision.loose is True
    assert decision.tranche_fraction == pytest.approx(1.0 / 3.0)

    immediate = WatchResult(
        intent=TriggerIntent.IMMEDIATE,
        limit_price=None,
        archetype=Archetype.BREAKOUT,
        trigger_ref=100.0,
        ref_source="resistance",
    )
    unchanged, not_loose = apply_loose_entry(
        immediate,
        grade="A",
        extension_input=1,
        is_breakout_family=True,
        price=99.0,
        params=LooseEntryParams(),
    )
    assert unchanged is immediate
    assert not_loose.reason == "not_watch"


def test_loose_tranche_plan_routes_remainder_and_caps_whole_campaign_at_original_one_r():
    plan = build_loose_tranche_plan(
        plan_id="run:005930:loose",
        symbol="005930",
        entry_price=72_600.0,
        plan_stop=70_600.0,
        planned_qty=27,
        tranche_fraction=1.0 / 3.0,
        structures_below=(71_800.0, 71_200.0),
        account_equity=10_000_000.0,
        max_position_pct=20.0,
        created_at=datetime(2026, 7, 21, tzinfo=UTC),
    )
    assert plan is not None
    assert [leg.qty for leg in plan.legs] == [9, 9, 9]
    assert plan.total_qty() == 27
    assert plan.total_risk_krw() <= 27 * (72_600.0 - 70_600.0)


def test_loose_tranche_plan_refuses_orphan_first_leg_without_planned_structures():
    assert build_loose_tranche_plan(
        plan_id="run:005930:loose",
        symbol="005930",
        entry_price=72_600.0,
        plan_stop=70_600.0,
        planned_qty=27,
        tranche_fraction=1.0 / 3.0,
        structures_below=(70_000.0,),
        account_equity=10_000_000.0,
        max_position_pct=20.0,
        created_at=datetime(2026, 7, 21, tzinfo=UTC),
    ) is None


# --------------------------------------------------------------------------- #
# S2-1 회귀 락 (safety-audit 2026-07-21): archetype 축을 반드시 함께 요구한다
# --------------------------------------------------------------------------- #

@pytest.mark.parametrize("archetype", [Archetype.RECLAIM, Archetype.PULLBACK])
def test_loose_never_fires_on_non_breakout_archetype(archetype):
    """`candidate_is_breakout`(candidate_types)은 **가산적**이라 돌파 타입을 겸한 눌림·리클레임
    후보까지 True 다. 진입 기하를 정하는 것은 primary playbook 의 archetype 이라는 독립 축이므로
    둘을 AND 로 묶지 않으면 전략 전제가 뒤집힌다.

    실제 시나리오(safety-audit S2-1): S02_vwap_reclaim 은 "VWAP 되찾기 전엔 사지 않는다"가 전제인데
    is_breakout_family=True 만 보면 **VWAP 아래에서 시장가 매수**가 나간다 = 전략 파괴.
    """
    watch = WatchResult(
        intent=TriggerIntent.WATCH,
        limit_price=None,
        archetype=archetype,
        trigger_ref=100.0,
        ref_source="resistance",
    )
    out, decision = apply_loose_entry(
        watch,
        grade="A",                 # 등급·과열·근접 전부 통과 조건
        extension_input=1,
        is_breakout_family=True,   # candidate_types 가 돌파를 겸함(가산 분류)
        price=99.5,                # 트리거 아래 3% 밴드 안
        params=LooseEntryParams(),
    )
    assert decision.loose is False, "비-BREAKOUT archetype 이 loose 로 승격됨 — 전략 전제 반전"
    assert decision.reason.startswith("archetype_not_breakout")
    assert out is watch, "verdict 가 변형됨(기존 거동 보존 실패)"
