"""LooseEntry 결정(순수 함수) 단위 테스트 — 진입모드 매트릭스 전 분기 + params 검증 + env 로더."""
from __future__ import annotations

import math

import pytest

from engine.entry.loose_entry import (
    LooseEntryParams,
    decide_loose_entry,
    load_loose_entry_params,
)

# 기본 = enabled로 켠 params (결정 로직 분기 테스트용). 프로덕션 기본은 enabled=False.
_ON = LooseEntryParams(enabled=True)


def _decide(**over):
    base = {
        "grade": "A",
        "extension_input": 1,
        "is_breakout_family": True,
        "price": 99.0,
        "trigger": 100.0,   # price 99 = 트리거 아래 1%(3% 밴드 내)
        "params": _ON,
    }
    base.update(over)
    return decide_loose_entry(**base)


# ---------------------------------------------------------------- params 검증
def test_default_params_disabled():
    """프로덕션 기본 = off(byte-identical 보장)."""
    d = LooseEntryParams()
    assert d.enabled is False
    assert d.eligible_grades == frozenset({"A", "B"})
    assert abs(d.first_tranche_fraction - 1.0 / 3.0) < 1e-9


@pytest.mark.parametrize("frac", [0.0, -0.1, 1.5, math.nan, math.inf])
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
def test_disabled_never_loose():
    d = decide_loose_entry(
        grade="A", extension_input=1, is_breakout_family=True,
        price=99.0, trigger=100.0, params=LooseEntryParams(enabled=False),
    )
    assert d.loose is False
    assert d.tranche_fraction == 1.0
    assert d.reason == "disabled"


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
    p = LooseEntryParams(enabled=True, proximity_band_pct=3.0)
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

    def get_float(self, k, default):
        return self._d.get(k, default)


def test_load_params_defaults():
    p = load_loose_entry_params(_StubSettings({}))
    assert p.enabled is False
    assert abs(p.first_tranche_fraction - 1.0 / 3.0) < 1e-9
    assert p.proximity_band_pct == 3.0


def test_load_params_env_override():
    p = load_loose_entry_params(_StubSettings({
        "LOOSE_ENTRY_ENABLED": True,
        "LOOSE_ENTRY_FIRST_TRANCHE_FRACTION": 0.5,
        "LOOSE_ENTRY_PROXIMITY_PCT": 2.0,
    }))
    assert p.enabled is True
    assert p.first_tranche_fraction == 0.5
    assert p.proximity_band_pct == 2.0
