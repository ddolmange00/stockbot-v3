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

from common.utils.env_loader import Settings
from v3_discord.scan_runner import _load_universe_params
from v3_discord.scanner.datasources.krx_universe import (
    KR_MEASUREMENT_MIN_MARKET_CAP_KRW,
    KR_MEASUREMENT_MIN_TURNOVER_KRW,
    KR_MIN_MARKET_CAP_KRW,
    UniverseParams,
)
from v3_trader.activation.conditions import ActivationParams
from v3_trader.entry.entry_decider import DeciderParams
from v3_trader.position.models import ManageParams
from v3_trader.position.risk_sizer import SizingParams
from v3_trader.risk.risk_engine import RiskEngine, RiskParams
from v3_trader.runtime.observe_loop import load_activation_params
from v3_trader.runtime.order_loop import LoopLedger, StaleProtectionParams, _compute_mtm


# --------------------------------------------------------------------------- #
# ① 기본값 불변 — 각 dataclass의 default 생성은 그대로 통과한다
# --------------------------------------------------------------------------- #
def test_defaults_construct_unchanged():
    assert ManageParams().tp1_fraction == 0.4
    assert SizingParams().max_position_pct == 20.0
    assert DeciderParams().small_size_fraction == 0.5
    assert StaleProtectionParams().ticks == 3
    rp = RiskParams()
    assert rp.daily_loss_limit_pct == 2.0
    assert rp.cumulative_drawdown_limit_pct == 8.0
    assert rp.penalty_risk_flag == 8.0
    assert ActivationParams().kospi_trend_min_20d_return_pct == 1.0
    assert UniverseParams().min_market_cap == KR_MIN_MARKET_CAP_KRW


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
    {"small_size_fraction": 0.0}, {"small_size_fraction": 1.5}, {"small_size_fraction": math.nan},
])
def test_decider_params_rejects_invalid(kwargs):
    with pytest.raises(ValueError):
        DeciderParams(**kwargs)


@pytest.mark.parametrize("kwargs", [
    {"risk_per_trade_pct": 0.0}, {"max_position_pct": -1.0}, {"risk_per_trade_pct": math.nan},
])
def test_sizing_params_rejects_invalid(kwargs):
    with pytest.raises(ValueError):
        SizingParams(**kwargs)


@pytest.mark.parametrize("kwargs", [
    {"ticks": 0}, {"data_stale_ticks": 0}, {"proximity_r": 0.0}, {"proximity_r": -0.5},
    {"proximity_r": math.inf},
    # Codex MAJOR: int 필드도 nan/inf를 거부해야 backstop이 침묵 무력화되지 않는다.
    {"ticks": math.nan}, {"data_stale_ticks": math.inf},
])
def test_stale_protection_rejects_invalid(kwargs):
    with pytest.raises(ValueError):
        StaleProtectionParams(**kwargs)


@pytest.mark.parametrize("kwargs", [
    {"spread_max_pct": 0.0}, {"daily_loss_limit_pct": -2.0}, {"min_rr_ratio": 0.0},
    {"cumulative_drawdown_limit_pct": math.nan}, {"max_positions": 0},
    {"penalty_rsi_overbought": -1.0}, {"liquidation_buffer_pct": -0.1},
    {"rsi_overbought": math.inf},
    # Codex MAJOR: max_positions(int)도 nan/inf를 거부해야 MAX_POSITIONS cap이 침묵 무력화되지 않는다.
    {"max_positions": math.nan}, {"max_positions": math.inf},
])
def test_risk_params_rejects_invalid(kwargs):
    with pytest.raises(ValueError):
        RiskParams(**kwargs)


def test_risk_params_zero_buffer_and_penalty_allowed():
    # liquidation_buffer / penalty / sector_score_weak 는 0 허용(끄기 유효).
    rp = RiskParams(liquidation_buffer_pct=0.0, penalty_risk_flag=0.0, sector_score_weak=0.0)
    assert rp.liquidation_buffer_pct == 0.0


@pytest.mark.parametrize("kwargs", [
    {"spread_reject_bps_fallback": 0.0}, {"regime_fear_panic": -1.0},
    {"catalyst_max_age_sec": math.nan}, {"sector_pass_score": -1.0},
    {"pre_range_drift_cap_pct": 0.0}, {"kospi_trend_min_20d_return_pct": math.inf},
])
def test_activation_params_rejects_invalid(kwargs):
    with pytest.raises(ValueError):
        ActivationParams(**kwargs)


def test_activation_orb_tol_zero_and_negative_kospi_allowed():
    # orb_tol_pct 기본 0.0(>=0) + kospi_trend_min 음수(하락장 진입 튜닝)는 유효.
    p = ActivationParams(orb_tol_pct=0.0, kospi_trend_min_20d_return_pct=-3.0)
    assert p.orb_tol_pct == 0.0
    assert p.kospi_trend_min_20d_return_pct == -3.0


@pytest.mark.parametrize("kwargs", [
    {"min_market_cap": -1.0}, {"min_price": math.nan},
    {"max_price": 100.0, "min_price": 200.0},   # max <= min → 가격 밴드 공집합
    {"max_price": math.inf},
])
def test_universe_params_rejects_invalid(kwargs):
    with pytest.raises(ValueError):
        UniverseParams(**kwargs)


# --------------------------------------------------------------------------- #
# ③ load 헬퍼 라운드트립 + 기본값
# --------------------------------------------------------------------------- #
def test_load_activation_params_roundtrip():
    s = Settings({
        "ACTIVATION_KOSPI_TREND_MIN_20D_RETURN_PCT": "-2.5",  # 음수 허용
        "ACTIVATION_SECTOR_PASS_SCORE": "6.0",
        "ACTIVATION_CATALYST_MAX_AGE_SEC": "1800",
    }, "test")
    p = load_activation_params(s)
    assert p.kospi_trend_min_20d_return_pct == -2.5
    assert p.sector_pass_score == 6.0
    assert p.catalyst_max_age_sec == 1800.0
    # 미설정 필드는 기본값 유지(동작 불변).
    assert p.regime_fear_panic == ActivationParams().regime_fear_panic
    # dict tier 테이블은 env 미노출 → 기본 유지.
    assert p.spread_reject_bps_by_tier == ActivationParams().spread_reject_bps_by_tier


def test_load_activation_params_empty_is_defaults():
    p = load_activation_params(Settings({}, "test"))
    assert p == ActivationParams()


def test_load_universe_params_roundtrip():
    s = Settings({
        "KR_MIN_MARKET_CAP_KRW": "50000000000",   # 500억
        "KR_MAX_PRICE": "1000000",                # 100만
    }, "test")
    p = _load_universe_params(s)
    assert p.min_market_cap == 50_000_000_000.0
    assert p.max_price == 1_000_000.0
    assert p.min_turnover == UniverseParams().min_turnover   # 미설정=기본


def test_load_universe_params_empty_is_defaults():
    p = _load_universe_params(Settings({}, "test"))
    assert p.min_market_cap == UniverseParams().min_market_cap
    assert p.max_price == UniverseParams().max_price


def test_watch_universe_references_named_measurement_constants():
    # P3-4 단일소스: WATCH_UNIVERSE의 측정 하한은 인라인 매직이 아니라 명명 상수.
    from v3_discord.scan_runner import WATCH_UNIVERSE
    assert WATCH_UNIVERSE.min_market_cap == KR_MEASUREMENT_MIN_MARKET_CAP_KRW
    assert WATCH_UNIVERSE.min_turnover == KR_MEASUREMENT_MIN_TURNOVER_KRW


# --------------------------------------------------------------------------- #
# ④ daily-loss 임계 단일소스 — _compute_mtm가 인자로 받은 값으로 breach 판정
# --------------------------------------------------------------------------- #
def test_risk_engine_exposes_params_single_source():
    eng = RiskEngine(RiskParams(daily_loss_limit_pct=3.5, cumulative_drawdown_limit_pct=12.0))
    assert eng.params.daily_loss_limit_pct == 3.5
    assert eng.params.cumulative_drawdown_limit_pct == 12.0


def test_compute_mtm_uses_passed_threshold_not_constant():
    ledger = LoopLedger()
    ledger.realized_pnl_krw = -3000.0       # -3% of 100k equity
    # 임계 2% → breach, 임계 5% → no breach (상수 아닌 인자로 결정).
    _, pnl_pct, breached_2 = _compute_mtm(
        {}, {}, ledger, 100_000.0, 0.0, daily_loss_limit_pct=2.0
    )
    _, _, breached_5 = _compute_mtm(
        {}, {}, ledger, 100_000.0, 0.0, daily_loss_limit_pct=5.0
    )
    assert pnl_pct == pytest.approx(-3.0)
    assert breached_2 is True
    assert breached_5 is False
