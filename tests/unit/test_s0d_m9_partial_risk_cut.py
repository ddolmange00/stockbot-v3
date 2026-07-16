"""S0D M-9 — 부분 손절 (리스크 축소): manage() PARTIAL_RISK_CUT 분기 (기본 OFF·1회 한정).

R = per_share_risk = entry - initial_stop. Fixture: entry 100 / initial_stop 90 -> R = 10.
trigger_frac 0.6 -> 침투 임계 = entry - 0.6*R = 94. frac 0.5 = 잔량 절반 축소. stop 불변.

검증 축:
  - 기본 OFF: risk_cut_enabled=False → 절대 무발화(byte-불변 pin).
  - ON: 침투(price<=94)∧INITIAL_RISK∧미실행 → PARTIAL_EXIT 절반·stop 불변·reason=partial_risk_cut.
  - 1회 한정: risk_cut_done=True 면 skip.
  - precedence: 보호스톱(3)·giveback(3.4)가 risk-cut(3.45)을 선점 / risk-cut 이 arm(3.5)·TP 선점.
  - 경계: 침투율 정확 60%(94) 발동·미달(95) 미발동 / price>=entry 미발동 / TP1_LOCKED 미발동.
  - env fail-loud + Position risk_cut_done 계약.
  - map_exit_reason: partial_risk_cut → PARTIAL_RISK_CUT(tier NONE, TAKE_PROFIT 아님).
"""
from __future__ import annotations

import pytest
from trade.learn.exit_attribution.exit_reason_map import map_exit_reason
from trade.manage.models import (
    ManageContext,
    ManageParams,
    Position,
    PositionAction,
    PositionError,
    PositionState,
)
from trade.manage.position_manager import PositionManager
from trade.shared.contracts.trade_journal import ExitReason, ExitTier

# 로컬 _pos(**over) 는 Position 팩토리 → 이름 충돌 회피로 shadow 헬퍼는 _shadow_pos 로 별칭 import.
from ._shadow_keys import _pos as _shadow_pos

_RUN = "run-s0d-m9"
_SYM = "005930"
_ENTRY = 100.0
_STOP0 = 90.0
_R = 10.0


def _pos(**over) -> Position:
    base = {
        "run_id": _RUN, "symbol": _SYM, "entry_price": _ENTRY, "initial_stop": _STOP0,
        "per_share_risk": _R, "qty_initial": 100, "qty_open": 100,
        "current_stop": _STOP0, "high_water_price": _ENTRY, "state": PositionState.INITIAL_RISK,
    }
    base.update(over)
    return Position(**base)


def _tick(price: float, *, data_ok: bool = True) -> ManageContext:
    return ManageContext(last_price=price, data_ok=data_ok)


_ON = ManageParams(risk_cut_enabled=True)  # trigger_frac 0.6·frac 0.5 기본


# --------------------------------------------------------------------------- 기본 OFF
def test_off_by_default_never_fires():
    # 기본(risk_cut_enabled=False): 침투가 아무리 깊어도 무발화(byte-불변). 93 = 침투 70% > 60%.
    pm = PositionManager(ManageParams())  # default
    res = pm.manage(_pos(), _tick(93.0))
    assert res.action is PositionAction.HOLD
    assert res.reason == "hold"
    assert res.new_qty_open == 100  # 축소 0


def test_off_default_manager_no_param():
    # PositionManager() (param 미주입) = default OFF.
    res = PositionManager().manage(_pos(), _tick(92.0))
    assert res.action is PositionAction.HOLD


# --------------------------------------------------------------------------- ON 발동
def test_on_fires_at_penetration():
    # price 93 (침투 = (100-93)/10 = 0.7R >= 0.6) → 절반 축소·stop 불변.
    pm = PositionManager(_ON)
    res = pm.manage(_pos(), _tick(93.0))
    assert res.action is PositionAction.PARTIAL_EXIT
    assert res.reason == "partial_risk_cut"
    assert res.exit_qty == 50               # 100 * 0.5
    assert res.new_qty_open == 50
    assert res.new_stop_loss == _STOP0      # stop 불변(raise-only 무접촉)
    assert res.exit_price == 93.0           # 관측가 청산
    assert res.new_state is PositionState.INITIAL_RISK  # 잔량 계속 관리


def test_on_boundary_exact_60pct():
    # 정확 60% 침투: price = entry - 0.6*R = 94 → (100-94)=6 >= 0.6*10=6 (>=) → 발동.
    res = PositionManager(_ON).manage(_pos(), _tick(94.0))
    assert res.action is PositionAction.PARTIAL_EXIT
    assert res.reason == "partial_risk_cut"


def test_on_shallow_no_fire():
    # 침투 미달: price 95 → (100-95)=5 < 6 → 미발동(HOLD).
    res = PositionManager(_ON).manage(_pos(), _tick(95.0))
    assert res.action is PositionAction.HOLD


def test_on_no_fire_at_or_above_entry():
    # price >= entry(미실현 손실 아님) → 미발동.
    assert PositionManager(_ON).manage(_pos(), _tick(100.0)).action is PositionAction.HOLD
    assert PositionManager(_ON).manage(_pos(), _tick(102.0)).action is PositionAction.HOLD


# --------------------------------------------------------------------------- 1회 한정
def test_one_shot_skips_when_done():
    # risk_cut_done=True → 재발동 안 함(HOLD).
    res = PositionManager(_ON).manage(_pos(risk_cut_done=True), _tick(93.0))
    assert res.action is PositionAction.HOLD


# --------------------------------------------------------------------------- 상태 게이트
def test_only_initial_risk():
    # TP1_LOCKED(이미 부분익절·BE) → risk-cut 미발동(INITIAL_RISK 한정).
    pos = _pos(state=PositionState.TP1_LOCKED, current_stop=100.0)  # BE 로 올려진 스톱
    res = PositionManager(_ON).manage(pos, _tick(93.0))
    # 93 <= current_stop(100) → stop_hit 이 선점(protective) — risk-cut 은 어차피 TP1_LOCKED 라 미평가.
    assert res.reason == "stop_hit"


# --------------------------------------------------------------------------- precedence
def test_protective_stop_preempts_risk_cut():
    # price <= current_stop(90) → 보호스톱(3)이 risk-cut(3.45) 선점.
    res = PositionManager(_ON).manage(_pos(), _tick(90.0))
    assert res.action is PositionAction.FULL_EXIT
    assert res.reason == "stop_hit"


def test_giveback_preempts_risk_cut():
    # giveback(3.4)이 risk-cut(3.45) 선점: high_water 115(MFE 1.5R>=arm 1.0), price 93 → 반납
    # (115-93)/(115-100)=1.47>=0.4 → giveback. (price 93 은 risk-cut 침투이기도 하나 giveback 우선.)
    res = PositionManager(_ON).manage(_pos(high_water_price=115.0), _tick(93.0))
    assert res.action is PositionAction.FULL_EXIT
    assert res.reason == "giveback"


def test_risk_cut_preempts_arm_breakeven():
    # risk-cut(3.45)이 arm-breakeven(3.5) 선점: price 93 은 손실 구간이라 arm(MFE>=0.75R) 미충족이지만,
    # 순서상 risk-cut 이 먼저. high_water=entry(MFE 0) → arm 도 어차피 미발동. risk-cut 만 발동 확인.
    res = PositionManager(_ON).manage(_pos(), _tick(93.0))
    assert res.action is PositionAction.PARTIAL_EXIT
    assert res.reason == "partial_risk_cut"


# --------------------------------------------------------------------------- env fail-loud
def test_params_fail_loud():
    with pytest.raises(ValueError):
        ManageParams(risk_cut_trigger_frac=0.0)   # (0,1) 개구간
    with pytest.raises(ValueError):
        ManageParams(risk_cut_trigger_frac=1.0)
    with pytest.raises(ValueError):
        ManageParams(risk_cut_frac=0.0)
    with pytest.raises(ValueError):
        ManageParams(risk_cut_frac=1.0)
    with pytest.raises(ValueError):
        ManageParams(risk_cut_enabled=1)          # bool 아님


def test_position_risk_cut_done_contract():
    with pytest.raises(PositionError):
        _pos(risk_cut_done=1)  # bool 아님
    # 기본 False·명시 True 는 정상
    assert _pos().risk_cut_done is False
    assert _pos(risk_cut_done=True).risk_cut_done is True


# --------------------------------------------------------------------------- 사유 매핑
def test_map_exit_reason_partial_risk_cut():
    cls = map_exit_reason("partial_risk_cut", _STOP0, _STOP0)
    assert cls is not None
    assert cls.exit_reason is ExitReason.PARTIAL_RISK_CUT
    assert cls.exit_tier is ExitTier.NONE  # TAKE_PROFIT 아님(익절 통계 오염 차단)


# --------------------------------------------------------------------------- 무회귀(기존 분기)
def test_existing_branches_intact_with_new_fields():
    # 기본 OFF 에서 TP1/stop/hold 무회귀 pin.
    pm = PositionManager(ManageParams())
    assert pm.manage(_pos(), _tick(110.0)).reason == "tp1_partial_breakeven_stop"  # TP1
    assert pm.manage(_pos(), _tick(90.0)).reason == "stop_hit"                     # 보호스톱
    # 이익 중 hold: arm_r=0.35(M-U9) 로 BE arming 임계 = entry+0.35*R = 103.5. 원 의도(BE 미도달
    # 소폭이익 → 순수 hold)를 보존하려 임계 미만 103.0(+0.3R)로 조정(105 는 이제 breakeven_armed).
    assert pm.manage(_pos(), _tick(103.0)).reason == "hold"                        # 이익 중 hold(BE 미도달)


# --------------------------------------------------------------------------- shadow 배선(1회 한정·영속)
def _shadow_book(tmp_path, *, enabled: bool):
    import json  # noqa: F401 (kept local — only shadow tests need it)
    from datetime import UTC, datetime

    from trade.infra.runtime.shadow_lifecycle import ShadowBook
    from trade.shared.utils.time_utils import market_trading_date

    return ShadowBook(
        tmp_path, run_id="counterfactual-20260707-m9",
        session_date=market_trading_date("KR", datetime(2026, 7, 7, 5, 0, tzinfo=UTC)),
        max_stop_pct_day=0.49, max_stop_pct_swing=0.49,
        manage_params=ManageParams(risk_cut_enabled=enabled),
    )


def _shadow_cand(symbol: str = "005930"):
    # S01_orb(INTRADAY_ORB) = manage 오버라이드 없음 → book 의 글로벌 manage_params(risk_cut_enabled)이
    # 적용된다. ⚠️ manage 오버라이드가 있는 전략(S04 등)은 그 spec.manage(risk_cut off 기본)가 우선 —
    # env RISK_CUT_ENABLED 는 글로벌/비오버라이드 경로에만 파급(off-by-default 정합·보고 잔여위험).
    from trade.shared.contracts.candidate_schema import (
        CandidateItem,
        EngineFamilyScores,
        KeyLevels,
    )
    return CandidateItem(
        symbol=symbol, rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=60.0, candidate_types=("INTRADAY_MOMENTUM",),
        engine_family_scores=EngineFamilyScores(liquidity=90.0),
        allowed_playbooks=("INTRADAY_ORB",),
        key_levels=KeyLevels(orb_high=72000.0, orb_low=68000.0, support=68000.0, resistance=90000.0),
        activation_required=("rvol_confirm",), risk_flags=(), engine_votes=(),
        market_cap_krw=5.0e11,
        scenario_entry=72000.0, scenario_stop=68000.0, scenario_target=90000.0,
    )


def _shadow_snap(price: float, symbol: str = "005930"):
    from trade.shared.contracts.feed_models import PriceSnapshot
    return PriceSnapshot(symbol=symbol, ts_iso="2026-07-07T05:00:00+00:00", price=price)


def test_shadow_applies_risk_cut_once(tmp_path):
    # entry 72000 / stop 68000 → R 4000. trigger 0.6 → 침투 임계 = 72000-0.6*4000 = 69600.
    # price 69600(> stop 68000 = stop_hit 아님) → 절반 축소·risk_cut_done=True → 재발동 안 함.
    from datetime import UTC, datetime
    now = datetime(2026, 7, 7, 5, 0, tzinfo=UTC)
    book = _shadow_book(tmp_path, enabled=True)
    assert book.consider_entry(_shadow_cand(), _shadow_snap(72000.0), would_trigger=True, now=now)
    qty0 = _shadow_pos(book, "005930").position.qty_open
    book.consider_manage("005930", _shadow_snap(69600.0), now=now)
    sp = _shadow_pos(book, "005930")
    assert sp.position.qty_open < qty0                 # 절반 축소
    assert sp.position.risk_cut_done is True           # 1회 실행 플래그
    assert sp.position.current_stop == 68000.0         # stop 불변
    # 다음 틱(같은 침투)엔 재발동 안 함 → qty 불변.
    qty_after = sp.position.qty_open
    book.consider_manage("005930", _shadow_snap(69600.0), now=now)
    assert _shadow_pos(book, "005930").position.qty_open == qty_after


def test_shadow_off_no_risk_cut(tmp_path):
    # 기본 OFF: 침투해도 축소 0(byte-불변).
    from datetime import UTC, datetime
    now = datetime(2026, 7, 7, 5, 0, tzinfo=UTC)
    book = _shadow_book(tmp_path, enabled=False)
    assert book.consider_entry(_shadow_cand(), _shadow_snap(72000.0), would_trigger=True, now=now)
    qty0 = _shadow_pos(book, "005930").position.qty_open
    book.consider_manage("005930", _shadow_snap(69600.0), now=now)
    assert _shadow_pos(book, "005930").position.qty_open == qty0
    assert _shadow_pos(book, "005930").position.risk_cut_done is False


def test_shadow_risk_cut_persist_roundtrip(tmp_path):
    # risk_cut_done True 가 D7 영속·복원(라운드트립 graceful).
    from datetime import UTC, datetime

    from trade.infra.runtime.shadow_lifecycle import ShadowBook
    from trade.shared.utils.time_utils import market_trading_date
    now = datetime(2026, 7, 7, 5, 0, tzinfo=UTC)
    book = _shadow_book(tmp_path, enabled=True)
    assert book.consider_entry(_shadow_cand(), _shadow_snap(72000.0), would_trigger=True, now=now)
    book.consider_manage("005930", _shadow_snap(69600.0), now=now)
    assert _shadow_pos(book, "005930").position.risk_cut_done is True
    # 재로드(새 인스턴스가 counterfactual book 복원).
    book2 = ShadowBook(
        tmp_path, run_id="counterfactual-20260707-m9",
        session_date=market_trading_date("KR", now),
        max_stop_pct_day=0.49, max_stop_pct_swing=0.49,
        manage_params=ManageParams(risk_cut_enabled=True),
    )
    assert _shadow_pos(book2, "005930").position.risk_cut_done is True  # 영속 보존
