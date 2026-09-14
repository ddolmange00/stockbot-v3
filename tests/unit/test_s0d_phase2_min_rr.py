"""S0D Phase2 T-3 — 최소 R:R 게이트 회귀 가드.

설계 SSOT = flow/13_strategies/S0D_dynamic_plan/plan/02_dynamic_trading_program.md §3 T-3.
문헌 §4: 데이 2:1·스윙 3:1. target=None(트레일 모드) 면제(fail-open). 판정식 SSOT =
portfolio_gates.rr_too_low(order_loop RiskEngine·shadow 공통). target = candidate persisted
scenario_target(재계산 금지·결정론).
"""
from __future__ import annotations

from datetime import UTC, datetime

import pytest

from stockbot.app.runtime.shadow_lifecycle import ShadowBook
from stockbot.risk.models import HardBlockCode, PortfolioState, RiskContext
from stockbot.risk.portfolio_gates import rr_too_low
from stockbot.risk.risk_engine import RiskEngine, RiskParams
from stockbot.shared.contracts.candidate_schema import (
    CandidateItem,
    EngineFamilyScores,
    KeyLevels,
)
from stockbot.shared.contracts.feed_models import PriceSnapshot
from stockbot.shared.quant.risk_sizer import SizingParams
from stockbot.shared.utils.time_utils import market_trading_date

from ._shadow_keys import _has_pos


# ═══════════════════════════════════════ 공유 판정식 rr_too_low (branch table)
def test_rr_too_low_blocks_below_min_day():
    # DAY 최소 2.0. entry 10000·stop 9500(R=500)·target 10800(rr=1.6) → 1.6<2.0 → True(REJECT).
    assert rr_too_low(10_000.0, 9_500.0, 10_800.0, style="DAY", min_rr_day=2.0, min_rr_swing=3.0)
    # target 11000 → rr=2.0 정확히 최소 = 통과(< 판정, 등호 미포함).
    assert not rr_too_low(10_000.0, 9_500.0, 11_000.0, style="DAY", min_rr_day=2.0, min_rr_swing=3.0)


def test_rr_too_low_swing_stricter_than_day():
    # 같은 rr=2.0 이 DAY(2.0) 는 통과·SWING(3.0) 은 미달 REJECT.
    assert not rr_too_low(10_000.0, 9_500.0, 11_000.0, style="DAY", min_rr_day=2.0, min_rr_swing=3.0)
    assert rr_too_low(10_000.0, 9_500.0, 11_000.0, style="SWING", min_rr_day=2.0, min_rr_swing=3.0)


def test_rr_too_low_none_style_uses_day_min_conservative():
    # style None/기타 → DAY 최소(더 엄격 = unknown 이 느슨한 3.0 을 못 탐).
    assert rr_too_low(10_000.0, 9_500.0, 10_800.0, style=None, min_rr_day=2.0, min_rr_swing=3.0)  # 1.6<2
    assert rr_too_low(10_000.0, 9_500.0, 10_800.0, style="FOO", min_rr_day=2.0, min_rr_swing=3.0)


def test_rr_too_low_trail_mode_exempt():
    # target None = 트레일 모드 → 면제(fail-open·명시). 아무리 stop 이 넓어도 REJECT 안 함.
    assert not rr_too_low(10_000.0, 5_000.0, None, style="DAY", min_rr_day=2.0, min_rr_swing=3.0)


def test_rr_too_low_no_op_on_invalid_inputs():
    # 판정 불가 no-op(False): entry<=0 · stop None · stop>=entry · target<=entry · target 비유한.
    assert not rr_too_low(0.0, 9_500.0, 11_000.0, style="DAY", min_rr_day=2.0, min_rr_swing=3.0)
    assert not rr_too_low(10_000.0, None, 11_000.0, style="DAY", min_rr_day=2.0, min_rr_swing=3.0)
    assert not rr_too_low(10_000.0, 10_500.0, 11_000.0, style="DAY", min_rr_day=2.0, min_rr_swing=3.0)
    assert not rr_too_low(10_000.0, 9_500.0, 9_800.0, style="DAY", min_rr_day=2.0, min_rr_swing=3.0)  # target<entry
    assert not rr_too_low(10_000.0, 9_500.0, float("inf"), style="DAY", min_rr_day=2.0, min_rr_swing=3.0)
    assert not rr_too_low(10_000.0, 9_500.0, float("nan"), style="DAY", min_rr_day=2.0, min_rr_swing=3.0)


# ═══════════════════════════════════════ RiskParams env fail-loud
def test_min_rr_params_fail_loud_out_of_range():
    for bad in (0.0, -1.0, 20.0, 25.0, float("nan"), float("inf")):
        with pytest.raises(ValueError):
            RiskParams(min_rr_day=bad)
        with pytest.raises(ValueError):
            RiskParams(min_rr_swing=bad)


def test_min_rr_params_defaults():
    p = RiskParams()
    assert p.min_rr_day == 2.0
    assert p.min_rr_swing == 3.0


# ═══════════════════════════════════════ RiskEngine _chk_min_rr 체인
# stop 9800 = 2% < DAY 3% → _chk_stop_width 를 통과해 _chk_min_rr 을 격리(R = 200/share).
def _ctx(*, price=10_000.0, stop=9_800.0, target=None, style=None, qty=10):
    return RiskContext(
        symbol="005930", proposed_price=price, proposed_stop_loss=stop, proposed_qty=qty,
        current_spread_pct=0.1, volume_ratio=1.5, candidate_risk_flags=(),
        rsi_14=None, is_mtf_aligned=True, sector_score=70.0, style=style,
        proposed_target=target,
    )


def _portfolio():
    return PortfolioState(
        kill_switch_active=False, daily_pnl_pct=0.0, open_symbols=frozenset(),
        account_equity=10_000_000.0, data_quality_status="OK",
    )


def test_chk_min_rr_blocks_low_rr():
    engine = RiskEngine()
    # entry 10000·stop 9800(R=200)·target 10320 → rr 1.6 < DAY 2.0 → RR_TOO_LOW.
    r = engine.evaluate(_ctx(target=10_320.0, style="DAY"), _portfolio())
    assert r.hard_block == HardBlockCode.RR_TOO_LOW


def test_chk_min_rr_passes_sufficient_rr():
    engine = RiskEngine()
    # target 10600 → rr 3.0 > DAY 2.0 → RR_TOO_LOW 아님.
    r = engine.evaluate(_ctx(target=10_600.0, style="DAY"), _portfolio())
    assert r.hard_block != HardBlockCode.RR_TOO_LOW


def test_chk_min_rr_trail_mode_target_none_exempt():
    engine = RiskEngine()
    # target None(트레일 모드) → 면제(다른 게이트 통과 시 hard_block None).
    r = engine.evaluate(_ctx(target=None, style="SWING"), _portfolio())
    assert r.hard_block != HardBlockCode.RR_TOO_LOW


def test_chk_min_rr_swing_stricter():
    engine = RiskEngine()
    # rr 2.5(target 10500·R=200): DAY 통과·SWING(3.0) 미달.
    day = engine.evaluate(_ctx(target=10_500.0, style="DAY"), _portfolio())
    assert day.hard_block != HardBlockCode.RR_TOO_LOW
    swing = engine.evaluate(_ctx(target=10_500.0, style="SWING"), _portfolio())
    assert swing.hard_block == HardBlockCode.RR_TOO_LOW


def test_chk_min_rr_default_none_target_backward_compat():
    # RiskContext.proposed_target default None(레거시/미배선 호출) → 게이트 no-op(하위호환).
    engine = RiskEngine()
    ctx = RiskContext(
        symbol="s", proposed_price=10_000.0, proposed_stop_loss=9_800.0, proposed_qty=10,
        current_spread_pct=0.1, volume_ratio=1.5, candidate_risk_flags=(),
        rsi_14=None, is_mtf_aligned=True, sector_score=70.0,  # proposed_target 미지정 = None
    )
    r = engine.evaluate(ctx, _portfolio())
    assert r.hard_block != HardBlockCode.RR_TOO_LOW


def test_chk_min_rr_ordered_after_stop_width():
    # 체인 순서: _chk_stop_width 가 _chk_min_rr 보다 앞(설계). stop 이 넓고 rr 도 낮으면 STOP_TOO_WIDE 가
    # 먼저 반환(둘 다 걸리는 케이스에서 stop-width 우선).
    engine = RiskEngine()
    # entry 10000·stop 9000(10% > SWING 8%) → STOP_TOO_WIDE 선점. target 10800(rr<2 도 성립하나 순서상 stop-width).
    r = engine.evaluate(_ctx(price=10_000.0, stop=9_000.0, target=10_800.0, style="SWING"), _portfolio())
    assert r.hard_block == HardBlockCode.STOP_TOO_WIDE


# ═══════════════════════════════════════ shadow 미러 (_min_rr_blocked = 동일 판정식)
# 픽스처: sizer stop = 69500(R=2500) at entry 72000. rr = (target-72000)/2500. DAY min 2.0 → target<77000
# 차단·>=77000 통과. stop-width 게이트는 넓게 열어(0.49) min-RR 만 격리(P0-4 suite 관행 동형).
_SNOW = datetime(2026, 6, 26, 1, 0, 0, tzinfo=UTC)


def _shadow_cand(
    scenario_target: float | None,
    *,
    playbook: str = "INTRADAY_PULLBACK_RETEST",
) -> CandidateItem:
    """min-RR 미러 픽스처. 기본 = 눌림(fixed_target·RR enforce ON).

    돌파(INTRADAY_ORB 등)는 EntryGateProfile.open_upside 로 min RR hard 면제 —
    RR 차단 검증은 눌림 playbook 으로 격리(돌파 면제는 별도 테스트).
    """
    return CandidateItem(
        symbol="005930", rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=60.0, candidate_types=("INTRADAY_MOMENTUM",),
        engine_family_scores=EngineFamilyScores(liquidity=90.0),
        allowed_playbooks=(playbook,),
        key_levels=KeyLevels(orb_high=72000.0, support=70000.0, resistance=80000.0),
        activation_required=("rvol_confirm",), risk_flags=(), engine_votes=(),
        market_cap_krw=5.0e11, style="DAY",
        scenario_entry=72000.0, scenario_stop=70000.0, scenario_target=scenario_target,
    )


def _shadow_book(tmp_path) -> ShadowBook:
    return ShadowBook(
        tmp_path, run_id="min-rr-mirror", sizing_params=SizingParams(),
        session_date=market_trading_date("KR", _SNOW),
        max_stop_pct_day=0.49, max_stop_pct_swing=0.49,  # min-RR 격리(손절폭 게이트 넓게)
        min_rr_day=2.0, min_rr_swing=3.0,
    )


def _shadow_enter(book: ShadowBook, cand: CandidateItem) -> bool:
    snap = PriceSnapshot(symbol="005930", ts_iso=_SNOW.isoformat(), price=72000.0)
    return book.consider_entry(cand, snap, would_trigger=True, now=_SNOW, atr=1000.0)


def test_shadow_min_rr_blocks_low_rr(tmp_path):
    # 눌림 fixed_target: target 75000 → rr 1.2 < DAY 2.0 → 진입 REJECT.
    book = _shadow_book(tmp_path)
    assert _shadow_enter(book, _shadow_cand(75_000.0)) is False
    assert not _has_pos(book, "005930")


def test_shadow_min_rr_allows_sufficient_rr(tmp_path):
    # 눌림: target 80000 → rr 3.2 > DAY 2.0 → 진입 허용.
    book = _shadow_book(tmp_path)
    assert _shadow_enter(book, _shadow_cand(80_000.0)) is True


def test_shadow_min_rr_trail_mode_exempt(tmp_path):
    # scenario_target None(트레일 모드) → 면제(진입 허용·다른 게이트 통과).
    book = _shadow_book(tmp_path)
    assert _shadow_enter(book, _shadow_cand(None)) is True


def test_shadow_min_rr_breakout_open_upside_exempt(tmp_path):
    # 돌파 ORB: 낮은 RR 이어도 EntryGateProfile.open_upside → min RR hard 면제 → 진입 허용.
    book = _shadow_book(tmp_path)
    assert _shadow_enter(
        book, _shadow_cand(75_000.0, playbook="INTRADAY_ORB")
    ) is True
