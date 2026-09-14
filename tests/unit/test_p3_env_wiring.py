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
from datetime import time as dtime

import pytest

from stockbot.app.runtime.observe_loop import (
    load_activation_params,
    load_entry_confirm_params,
    load_watcher_params,
)
from stockbot.app.runtime.order_loop import LoopLedger, StaleProtectionParams, _compute_mtm
from stockbot.app.scan.scan_runner import _load_universe_params
from stockbot.entry.activation.conditions import ActivationParams
from stockbot.entry.watch.entry_confirm import EntryConfirmParams
from stockbot.entry.watch.watcher import WatcherParams
from stockbot.markets.kr.calendar.market_session import (
    KR_LUNCH_SUPPRESS_END,
    KR_LUNCH_SUPPRESS_START,
)
from stockbot.markets.kr.sources.krx_universe import (
    KR_MEASUREMENT_MIN_MARKET_CAP_KRW,
    KR_MEASUREMENT_MIN_TURNOVER_KRW,
    KR_MIN_MARKET_CAP_KRW,
    UniverseParams,
)
from stockbot.position.models import ManageParams
from stockbot.risk.risk_engine import RiskEngine, RiskParams
from stockbot.shared.quant.risk_sizer import SizingParams
from stockbot.shared.utils.env_loader import Settings


# --------------------------------------------------------------------------- #
# ① 기본값 불변 — 각 dataclass의 default 생성은 그대로 통과한다
# --------------------------------------------------------------------------- #
def test_defaults_construct_unchanged():
    assert ManageParams().tp1_fraction == 0.4
    assert SizingParams().max_position_pct == 20.0
    assert StaleProtectionParams().unpriced_grace_sec == 60.0  # F-6: 초 축
    rp = RiskParams()
    assert rp.daily_loss_limit_pct == 2.0
    assert rp.cumulative_drawdown_limit_pct == 8.0
    assert rp.penalty_risk_flag == 8.0
    assert ActivationParams().sector_pass_score == 7.0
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
    {"risk_per_trade_pct": 0.0}, {"max_position_pct": -1.0}, {"risk_per_trade_pct": math.nan},
])
def test_sizing_params_rejects_invalid(kwargs):
    with pytest.raises(ValueError):
        SizingParams(**kwargs)


@pytest.mark.parametrize("kwargs", [
    {"unpriced_grace_sec": 0.0}, {"stale_alert_sec": 0.0}, {"proximity_r": 0.0},
    {"proximity_r": -0.5}, {"proximity_r": math.inf},
    # nan/inf 거부 = backstop 침묵 무력화 차단(구 Codex MAJOR 규율 승계·F-6 초 축).
    {"unpriced_grace_sec": math.nan}, {"stale_alert_sec": math.inf},
])
def test_stale_protection_rejects_invalid(kwargs):
    with pytest.raises(ValueError):
        StaleProtectionParams(**kwargs)


@pytest.mark.parametrize("kwargs", [
    {"spread_max_pct": 0.0}, {"daily_loss_limit_pct": -2.0}, {"min_rr_ratio": 0.0},
    {"cumulative_drawdown_limit_pct": math.nan},
    {"penalty_rsi_overbought": -1.0}, {"liquidation_buffer_pct": -0.1},
    {"rsi_overbought": math.inf},
])
def test_risk_params_rejects_invalid(kwargs):
    with pytest.raises(ValueError):
        RiskParams(**kwargs)


def test_risk_params_zero_buffer_and_penalty_allowed():
    # liquidation_buffer / penalty / sector_score_weak 는 0 허용(끄기 유효).
    rp = RiskParams(liquidation_buffer_pct=0.0, penalty_risk_flag=0.0, sector_score_weak=0.0)
    assert rp.liquidation_buffer_pct == 0.0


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


# --------------------------------------------------------------------------- #
# ③ load 헬퍼 라운드트립 + 기본값
# --------------------------------------------------------------------------- #
def test_load_activation_params_roundtrip():
    s = Settings({
        "ACTIVATION_SECTOR_PASS_SCORE": "6.0",
        "ACTIVATION_CATALYST_MAX_AGE_SEC": "1800",
    }, "test")
    p = load_activation_params(s)
    assert p.sector_pass_score == 6.0
    assert p.catalyst_max_age_sec == 1800.0
    # 미설정 필드는 기본값 유지(동작 불변).
    assert p.level_support_tol_pct == ActivationParams().level_support_tol_pct
    # dict tier 테이블은 env 미노출 → 기본 유지.
    assert p.spread_reject_bps_by_tier == ActivationParams().spread_reject_bps_by_tier


def test_load_activation_params_empty_is_defaults():
    p = load_activation_params(Settings({}, "test"))
    assert p == ActivationParams()


def test_load_entry_confirm_params_roundtrip():
    # S0D X-A: ENTRY_CONFIRM_* env → EntryConfirmParams 라운드트립.
    s = Settings({
        "ENTRY_CONFIRM_RVOL_MIN": "2.5",
        "ENTRY_CONFIRM_TURNOVER_MIN": "10000000000",
        "ENTRY_CONFIRM_VI_RESUME_HOLD_SEC": "120",
    }, "test")
    p = load_entry_confirm_params(s)
    assert p.rvol_min == 2.5
    assert p.turnover_min == 10_000_000_000.0
    assert p.vi_resume_hold_sec == 120.0


def test_load_entry_confirm_params_empty_is_defaults(tmp_path):
    # 미설정 = 이론 prior 기본값(rvol 2.0·turnover 50억·vi_resume 60s).
    # 상태 루트를 tmp 로 주입한다 — 안 하면 로더가 실 data/state 의 재교정 원장(예: 28.07억)을
    # 따라가서 '기본값' 단정이 실데이터에 따라 흔들린다(테스트 격리).
    loaded = load_entry_confirm_params(Settings({"DATA_STATE_DIR": str(tmp_path)}, "test"))
    default = EntryConfirmParams()
    # 임계값은 이론 prior 그대로다. 다만 로더는 "이 필드는 재교정 원장을 따라간다"는 계보를
    # 함께 각인한다(L1-1 — 월 경계에서 부팅값으로 굳지 않게).
    for field in (
        "rvol_min", "turnover_min", "vi_resume_hold_sec",
        "retest_bypass_rvol", "retest_bypass_turnover_krw",
    ):
        assert getattr(loaded, field) == getattr(default, field), field
    assert loaded.liquidity_floor_derived == frozenset(
        {"turnover_min", "retest_bypass_turnover_krw"}
    )
    assert loaded.liquidity_floor_state_dir is not None


def test_load_watcher_params_roundtrip():
    # S0D X-2: WATCHER_* env → WatcherParams 라운드트립(신규 chase R:R·상한가 NEAR 포함).
    s = Settings({
        "WATCHER_CHASE_MIN_RR": "2.5",
        "WATCHER_LIMIT_UP_NEAR_PCT": "4.0",
    }, "test")
    p = load_watcher_params(s)
    assert p.chase_min_rr == 2.5
    assert p.limit_up_near_pct == 4.0
    # 기존 4필드는 env 미설정 = V2 prior 기본값(verbatim).
    assert p.chase_cap_pct == WatcherParams().chase_cap_pct
    # 슬라이스 B: 후행섹터 chase 강등 opt-out env 라운드트립(미설정 = prior true).
    assert p.sector_chase_demote_enabled is True
    off = load_watcher_params(Settings({"SECTOR_CHASE_DEMOTE_ENABLED": "false"}, "test"))
    assert off.sector_chase_demote_enabled is False


def test_load_watcher_params_empty_is_defaults():
    # 미설정 = prior 기본값(chase_min_rr 2.0·limit_up_near 5.0).
    assert load_watcher_params(Settings({}, "test")) == WatcherParams()


def test_load_watcher_params_lunch_roundtrip():
    # S0D X-5: LUNCH_SUPPRESS_* env → WatcherParams 라운드트립(HH:MM ISO time 파싱).
    s = Settings({
        "LUNCH_SUPPRESS_ENABLED": "false",
        "LUNCH_SUPPRESS_START": "11:00",
        "LUNCH_SUPPRESS_END": "12:30",
    }, "test")
    p = load_watcher_params(s)
    assert p.lunch_suppress_enabled is False
    assert p.lunch_start == dtime(11, 0)
    assert p.lunch_end == dtime(12, 30)


def test_load_watcher_params_lunch_defaults_are_prior():
    # env 미설정 = prior(enabled true·11:30/13:00 — market_session SSOT 상수와 동일).
    p = load_watcher_params(Settings({}, "test"))
    assert p.lunch_suppress_enabled is True
    assert p.lunch_start == KR_LUNCH_SUPPRESS_START == dtime(11, 30)
    assert p.lunch_end == KR_LUNCH_SUPPRESS_END == dtime(13, 0)


def test_load_watcher_params_bad_lunch_time_fails_loud():
    # 오타 시각이 조용히 default 로 무력화되지 않는다(boot fail-loud).
    with pytest.raises(ValueError, match="LUNCH_SUPPRESS_START"):
        load_watcher_params(Settings({"LUNCH_SUPPRESS_START": "25:99"}, "test"))


def test_load_watcher_params_inverted_lunch_window_fails_loud():
    # 켜진 상태에서 start >= end = 빈 창(억제 조용히 무력화) → __post_init__ fail-loud.
    s = Settings({
        "LUNCH_SUPPRESS_START": "13:00",
        "LUNCH_SUPPRESS_END": "11:30",
    }, "test")
    with pytest.raises(ValueError, match="lunch_start"):
        load_watcher_params(s)


def test_load_universe_params_roundtrip():
    s = Settings({
        "KR_MIN_MARKET_CAP_KRW": "50000000000",   # 500억
        "KR_MIN_TURNOVER_KRW": "2000000000",      # 20억
    }, "test")
    p = _load_universe_params(s)
    assert p.min_market_cap == 50_000_000_000.0
    assert p.min_turnover == 2_000_000_000.0
    # 가격필터 폐지(owner 2026-07-14): UniverseParams 에 price 필드 없음.
    assert not hasattr(p, "max_price")


def test_load_universe_params_empty_is_defaults(tmp_path):
    # 유동성 하한 재교정(2026-09-06) 이후 거래대금 하한의 **기본값**은 재교정 원장의 적용값이다.
    # 원장이 없는 상태(=첫 스캔 전)에서는 고정 상수로 정직 폴백해야 한다 — state 루트를 tmp 로
    # 격리해야 이 단정이 실 저장소 원장 유무에 흔들리지 않는다(원장이 생기면 값이 바뀌는 것이 정상).
    p = _load_universe_params(Settings({"DATA_STATE_DIR": str(tmp_path)}, "test"))
    assert p.min_market_cap == UniverseParams().min_market_cap
    assert p.min_turnover == UniverseParams().min_turnover


def test_watch_universe_references_named_measurement_constants():
    # P3-4 단일소스: WATCH_UNIVERSE의 측정 하한은 인라인 매직이 아니라 명명 상수.
    from stockbot.app.scan.scan_runner import WATCH_UNIVERSE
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
