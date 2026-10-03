"""Ladder seams kept after the legacy order loop: shadow stop-ratchet leg cancel and the leg-3 trigger record."""
from __future__ import annotations

from dataclasses import replace
from datetime import UTC, datetime

import pytest

from stockbot.app.runtime.shadow_lifecycle import ShadowBook
from stockbot.position.position_store import (
    LadderTrigger,
)
from stockbot.shared.contracts.candidate_schema import (
    CandidateItem,
    EngineFamilyScores,
    KeyLevels,
)
from stockbot.shared.contracts.feed_models import PriceSnapshot
from stockbot.shared.quant.risk_sizer import SizingParams

NOW = "2026-06-26T01:00:00+00:00"
SYM = "005930"

_TRADING_DATE = "2026-06-26"

_RUN_ID = "counterfactual-20260626010000-ab12"


# --------------------------- test harness (real order_tick path) ---------------------------


def _ladder_candidate(
    symbol: str = SYM, *, zone_lo: float = 72000.0, zone_hi: float = 75000.0,
    risk_flags: tuple[str, ...] = (),
) -> CandidateItem:
    """SWING_PULLBACK_BUY 눌림 사다리 대상: zone 유효 → 2-leg 사다리(leg1=zone_hi·leg2=zone_lo).
    price 가 pullback band(zone_hi<=price<=zone_hi*1.01)에 있으면 would_trigger(PULLBACK_LIMIT)."""
    return CandidateItem(
        symbol=symbol, rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=80.0, candidate_types=("SWING_PULLBACK",),
        engine_family_scores=EngineFamilyScores(liquidity=90.0),
        allowed_playbooks=("SWING_PULLBACK_BUY",),
        key_levels=KeyLevels(
            support=zone_lo, support_zone_lo=zone_lo, support_zone_hi=zone_hi, resistance=90000.0,
        ),
        activation_required=("rvol_confirm",), risk_flags=risk_flags, engine_votes=(),
        market_cap_krw=5.0e11,
        scenario_entry=zone_hi, scenario_stop=zone_lo - 1000.0, scenario_target=90000.0,
    )


# ============================ build/placement parity (vs shadow build_ladder_plan) ============================


def _shadow_book(tmp_path, *, dynamic=False):
    return ShadowBook(
        tmp_path, run_id=_RUN_ID, sizing_params=SizingParams(), apply_slippage=False, max_stop_pct_swing=0.49, dynamic_placement_enabled=dynamic,
    )


# ============================ gates (C7) ============================


def _armed_trigger() -> LadderTrigger:
    return LadderTrigger(
        symbol=SYM, leg1_price=75000.0, leg2_price=72000.0, leg2_qty=21, plan_stop=71200.0,
        strategy_id="s0d_swing_pullback", support_level=72000.0, zone_hi=75000.0, zone_lo=72000.0,
        trading_date=_TRADING_DATE, run_id="r", created_at_utc=NOW,
    )


# ============== v3-safety MAJOR fix: arm_breakeven x leg2 whipsaw (stop_ratchet disarm) ==============


def test_shadow_stop_ratchet_cancels_pending_leg(tmp_path):
    """shadow 동일 게이트(공동 disarm = 발산 폐쇄): leg1 체결 후 BE 래칫 → 하락 틱에서 pending leg2
    **취소**(무의미 fill 0). 수정 前 red: leg2 가 72000 에 체결돼 qty 42(즉시 스톱아웃 예정 매수)."""
    book = _shadow_book(tmp_path, dynamic=False)
    now = datetime(2026, 6, 26, 1, 0, 0, tzinfo=UTC)
    book.consider_plan_entry(
        _ladder_candidate(), PriceSnapshot(symbol=SYM, ts_iso=NOW, price=76000.0), now=now, atr=2000.0,
    )
    book.consider_plan(SYM, PriceSnapshot(symbol=SYM, ts_iso=NOW, price=75000.0), None, now=now)  # leg1 fill
    pkey = book._pos_key_for_symbol(SYM)
    assert pkey is not None and book.positions[pkey].position.qty_open == 21
    # BE 래칫 시드(arm_breakeven 동형 — state INITIAL_RISK 유지·stop 만 상향·shadow 자체 replace 패턴)
    sp = book.positions[pkey]
    sp.position = replace(sp.position, current_stop=75000.0, high_water_price=78000.0)
    book.consider_plan(SYM, PriceSnapshot(symbol=SYM, ts_iso=NOW, price=72000.0), None, now=now)
    assert book._plan_key_for_symbol(SYM) is None        # pending leg 취소(사다리 소멸)
    assert book.positions[pkey].position.qty_open == 21  # 무의미 leg2 fill 0


# ============================ C4a: 3-leg (leg3 rearm · owner 승인 2026-07-12) ============================
# 픽스처(shadow test_shadow_ladder_placement 3-leg 와 동일 좌표): anchor 75000·ATR 500·구조 3개 =
# ma 74800(leg1)·support 74600(leg2)·weekly 74300(leg3). plan_stop = 74300-0.4*500 = 74100.


def test_ladder_trigger_leg3_roundtrip_and_backcompat():
    """LadderTrigger leg3 필드: to_dict→from_dict 왕복 보존 + 구파일(leg3 키 부재) = None 하위호환."""
    from stockbot.position.position_store import _ladder_trigger_from_dict

    trig = replace(_armed_trigger(), leg3_price=71500.0, leg3_qty=10)
    back = _ladder_trigger_from_dict(trig.to_dict())
    assert back == trig
    legacy = {k: v for k, v in trig.to_dict().items() if not k.startswith("leg3")}
    old = _ladder_trigger_from_dict(legacy)
    assert old.leg3_price is None and old.leg3_qty is None  # 구파일 = 2-leg 그대로


def test_ladder_trigger_leg3_invariants_fail_loud():
    """leg3 불변식: ①leg2>leg3>plan_stop ②both-or-neither ③anti-martingale(leg3_qty<=leg2_qty)."""
    from stockbot.position.position_store import StateStoreError

    with pytest.raises(StateStoreError):
        replace(_armed_trigger(), leg3_price=72500.0, leg3_qty=10)   # leg3 >= leg2
    with pytest.raises(StateStoreError):
        replace(_armed_trigger(), leg3_price=71000.0, leg3_qty=10)   # leg3 <= plan_stop
    with pytest.raises(StateStoreError):
        replace(_armed_trigger(), leg3_price=71500.0, leg3_qty=None)  # both-or-neither
    with pytest.raises(StateStoreError):
        replace(_armed_trigger(), leg3_price=71500.0, leg3_qty=22)   # qty 비증가 위반(leg2=21)
