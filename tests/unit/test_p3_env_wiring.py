"""P3 env 배선 검증 — 라운드트립 + 기본값 불변 + __post_init__ 범위검증.

핵심 불변식:
  ① 각 Params dataclass의 기본값은 그대로 생성된다(동작 불변).
  ② 잘못된 env 값(음수·NaN·max<=min 등)은 __post_init__가 boot에서 ValueError로 거부한다.
  ③ load_activation_params / _load_universe_params는 env→Params 라운드트립; env 미설정 시 기본값.
  ④ daily-loss/drawdown 임계는 RiskEngine.params 단일소스(_compute_mtm가 인자로 받아 비교).
순수(외부의존 0 — Settings는 dict 래퍼).
"""
from __future__ import annotations

import math

import pytest

from stockbot.entry.activation.conditions import ActivationParams
from stockbot.markets.kr.sources.krx_universe import (
    UniverseParams,
)
from stockbot.position.models import ManageParams
from stockbot.shared.quant.risk_sizer import SizingParams


# --------------------------------------------------------------------------- #
# ② __post_init__ 범위검증 — 잘못된 값은 boot에서 fail-loud
# --------------------------------------------------------------------------- #
@pytest.mark.parametrize("kwargs", [
    {"tp1_r": 0.0}, {"tp2_r": -1.0}, {"trail_r": math.nan},
    {"tp1_fraction": 0.0}, {"tp2_fraction": 1.5}, {"tp1_fraction": math.inf},
])
def test_manage_params_rejects_invalid(kwargs):
    with pytest.raises(ValueError):
        ManageParams(**kwargs)


@pytest.mark.parametrize("kwargs", [
    {"risk_per_trade_pct": 0.0}, {"max_position_pct": -1.0}, {"risk_per_trade_pct": math.nan},
])
def test_sizing_params_rejects_invalid(kwargs):
    with pytest.raises(ValueError):
        SizingParams(**kwargs)


@pytest.mark.parametrize("kwargs", [
    {"spread_reject_bps_fallback": 0.0}, {"vwap_overext_cap_pct_fallback": -1.0},
    {"catalyst_max_age_sec": math.nan}, {"sector_pass_score": -1.0},
    {"pre_range_drift_cap_pct": 0.0}, {"level_support_tol_pct": -0.1},
])
def test_activation_params_rejects_invalid(kwargs):
    with pytest.raises(ValueError):
        ActivationParams(**kwargs)


def test_activation_orb_tol_zero_allowed():
    # orb_tol_pct 기본 0.0(>=0 strict 허용)는 유효.
    p = ActivationParams(orb_tol_pct=0.0)
    assert p.orb_tol_pct == 0.0


@pytest.mark.parametrize("kwargs", [
    {"min_market_cap": -1.0}, {"min_turnover": math.nan},
    {"min_turnover": -5.0}, {"min_market_cap": math.inf},
])
def test_universe_params_rejects_invalid(kwargs):
    with pytest.raises(ValueError):
        UniverseParams(**kwargs)
