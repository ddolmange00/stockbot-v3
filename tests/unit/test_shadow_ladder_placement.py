"""S0D 사다리 동적 leg 배치 실배선 (place_dynamic_ladder → 두 사다리 조립·provenance·env 노브).

배경: place_dynamic_ladder(순수 배치)와 build_*_ladder_plan(placement opt-in)은 기실재했으나 두
호출부(consider_plan_entry·consider_breakout_retest_plan)가 placement 를 생산·주입하지 않아 dormant
였다. 이 슬라이스가 호출부에서 build_structures_below→place_dynamic_ladder→placement 주입을 배선한다.

분기표(핀):
  env ON  ∧ 구조 레벨 有(anchor 아래)         → placement 좌표로 leg 배치(동적)
  env OFF                                      → placement=None → 구 좌표(byte-identical)
  구조 부족/degenerate                         → placement=None 또는 build_*가 None → 폴백(구 좌표 또는 진입 X)
  기본 분할                                    → 50/50(env TRANCHE_SPLIT 로 60/40 복원)
provenance: ladder_placement_applied·ladder_leg{1,2}_source·ladder_invalidation_price (측정축·판정 무기여).
임펄스: 스캔 시점 후보 파일엔 당일 임펄스 swing hi/lo 필드 부재·분봉 PIT 불가 → impulse=None(honest·
날조 금지) → 되돌림 밴드/invalidation 미발화(항상 None). 조립·불변식(내림차순·비증가·1R)은
build_tranche_plan 이 어느 경로든 최종 재검증(placement 우회 없음).
"""
from __future__ import annotations

from datetime import UTC, datetime

import pytest

from stockbot.app.runtime.shadow_lifecycle import ShadowBook
from stockbot.shared.contracts.candidate_schema import (
    CandidateItem,
    EngineFamilyScores,
    KeyLevels,
)
from stockbot.shared.contracts.feed_models import PriceSnapshot
from stockbot.shared.quant.risk_sizer import SizingParams

from ._shadow_keys import _has_plan, _plan

_TS = "2026-06-29T01:00:00+00:00"
_NOW = datetime(2026, 6, 29, 1, 0, 0, tzinfo=UTC)  # 월요일 10:00 KST — KR 연속세션
_RUN_ID = "counterfactual-20260629010000-ab12"

# ── PULLBACK 사다리 픽스처: anchor = zone_hi = 75000, ATR = 500
#    구조 레벨(anchor 아래): ma_support=74800(leg1)·support/zone_lo=74600(leg2) — 둘 다 ATR floor 보다
#    얕음(74750/74500)이라 구조 우선. placement leg1=74800·leg2=74600(structure)·plan_stop=74400.
#    구 좌표(placement OFF) = zone_hi 75000·zone_lo 74600·plan_stop 74600-0.4*500=74400.
_PB_ANCHOR = 75000.0
_PB_ATR = 500.0
_PB_LEG1_DYN, _PB_LEG2_DYN = 74800.0, 74600.0
_PB_STOP_DYN = 74400.0  # leg2(74600) - 0.4*ATR(500)
_PB_LEG1_OLD, _PB_LEG2_OLD = 75000.0, 74600.0  # zone_hi / zone_lo(정렬)
_PB_STOP_OLD = 74400.0  # zone_lo(74600) - 0.4*ATR(500)


def _pb_cand(
    symbol: str = "005930",
    *,
    zone_lo: float | None = 74600.0,
    zone_hi: float | None = 75000.0,
    ma_support: float | None = 74800.0,
) -> CandidateItem:
    return CandidateItem(
        symbol=symbol, rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=60.0, candidate_types=("INTRADAY_MOMENTUM",),
        engine_family_scores=EngineFamilyScores(liquidity=90.0),
        allowed_playbooks=("INTRADAY_PULLBACK_RETEST",),
        key_levels=KeyLevels(
            support=zone_lo, support_zone_lo=zone_lo, support_zone_hi=zone_hi,
            ma_support=ma_support, resistance=90000.0,
        ),
        activation_required=("level_respect",), risk_flags=(), engine_votes=(),
        market_cap_krw=5.0e11,
        scenario_entry=75000.0, scenario_stop=71000.0, scenario_target=90000.0,
    )


# ── RETEST 사다리 픽스처: anchor = breakout_trigger = 78000, ATR = 500
#    구조 레벨(anchor 아래): ma_support=77800(leg1)·weekly_support=77600(leg2) — ATR floor(77750/77500)
#    보다 얕아 구조 우선. placement leg1=77800·leg2=77600(structure)·plan_stop=77400.
#    구 좌표(placement OFF) = trigger 78000·zone_hi 75000·plan_stop zone_lo 72000-0.4*500=71800.
_RT_TRIGGER = 78000.0
_RT_ATR = 500.0
_RT_LEG1_DYN, _RT_LEG2_DYN = 77800.0, 77600.0
_RT_STOP_DYN = 77400.0  # leg2(77600) - 0.4*ATR(500)
_RT_LEG1_OLD, _RT_LEG2_OLD = 78000.0, 75000.0  # trigger / zone_hi
_RT_STOP_OLD = 71800.0  # zone_lo(72000) - 0.4*ATR(500)


def _rt_cand(
    symbol: str = "000660",
    *,
    ma_support: float | None = 77800.0,
    weekly_support: float | None = 77600.0,
) -> CandidateItem:
    # candidate_types=INTRADAY_MOMENTUM(breakout-family SSOT·candidate_is_breakout True)·
    # playbook=INTRADAY_ORB(등록 breakout playbook) — test_shadow_breakout_retest_ladder 픽스처와 동일 축.
    return CandidateItem(
        symbol=symbol, rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=60.0, candidate_types=("INTRADAY_MOMENTUM",),
        engine_family_scores=EngineFamilyScores(liquidity=90.0),
        allowed_playbooks=("INTRADAY_ORB",),
        key_levels=KeyLevels(
            support_zone_hi=75000.0, support_zone_lo=72000.0,
            ma_support=ma_support, weekly_support=weekly_support,
            orb_high=_RT_TRIGGER, resistance=95000.0,
        ),
        activation_required=(), risk_flags=(), engine_votes=(), market_cap_krw=5.0e11,
        scenario_entry=_RT_TRIGGER, scenario_stop=71000.0, scenario_target=95000.0,
    )


def _snap(symbol: str = "005930", *, price: float) -> PriceSnapshot:
    return PriceSnapshot(symbol=symbol, ts_iso=_TS, price=price)


def _book(tmp_path, **kw) -> ShadowBook:
    """nominal equity(=sizing_params) 필요. apply_slippage=False = 관측가 그대로. 동적 배치 기본 ON
    (dynamic_placement_enabled default True). max_stop 은 default(3%/8%) — 픽스처 stop_pct<1% 라 안 걸림."""
    return ShadowBook(
        tmp_path, run_id=_RUN_ID, sizing_params=SizingParams(), apply_slippage=False, **kw
    )


# ═══════════════════════════════════════════ (A) 눌림 사다리 동적 배치 주입 활성
def test_pullback_placement_active_places_structure_legs(tmp_path):
    """env ON + 구조 레벨 → leg 좌표가 placement(구조) 좌표. plan_stop = leg2 - 0.4*ATR. 손계산 일치."""
    book = _book(tmp_path)  # dynamic_placement_enabled default True
    created = book.consider_plan_entry(
        _pb_cand(), _snap(price=76000.0), now=_NOW, atr=_PB_ATR,
    )
    assert created is True
    assert _has_plan(book, "005930")
    plan = _plan(book, "005930").plan
    assert [leg.trigger_price for leg in plan.legs] == [_PB_LEG1_DYN, _PB_LEG2_DYN]
    assert plan.plan_stop == pytest.approx(_PB_STOP_DYN)
    # 동적 좌표는 구 좌표와 다르다(leg1 74800 != zone_hi 75000) = 실제 동적 배치가 일어났다는 증거.
    assert plan.legs[0].trigger_price != _PB_LEG1_OLD


def test_pullback_placement_provenance_stamped(tmp_path):
    """placement 적용 시 provenance 에 applied=True·leg{1,2}_source·invalidation(임펄스 None → None) 스탬프."""
    book = _book(tmp_path)
    book.consider_plan_entry(_pb_cand(), _snap(price=76000.0), now=_NOW, atr=_PB_ATR)
    prov = _plan(book, "005930").provenance
    assert prov["ladder_placement_applied"] is True
    assert prov["ladder_leg1_source"] == "structure"
    assert prov["ladder_leg2_source"] == "structure"
    assert prov["ladder_invalidation_price"] is None  # impulse=None(honest·PIT) → 밴드/invalidation 없음
    # structure_lo(선제손절 기준) = placement.leg2(plan_stop = leg2 - buffer 정합·band 불변식).
    assert prov["structure_lo"] == pytest.approx(_PB_LEG2_DYN)


# ═══════════════════════════════════════════ (B) 눌림 사다리 env-OFF 폴백 = byte-identical
def test_pullback_placement_off_is_byte_identical_old_coords(tmp_path):
    """env OFF → placement=None → 구 고정 zone 좌표(byte-identical). provenance applied=False."""
    book = _book(tmp_path, dynamic_placement_enabled=False)
    created = book.consider_plan_entry(_pb_cand(), _snap(price=76000.0), now=_NOW, atr=_PB_ATR)
    assert created is True
    plan = _plan(book, "005930").plan
    assert [leg.trigger_price for leg in plan.legs] == [_PB_LEG1_OLD, _PB_LEG2_OLD]
    assert plan.plan_stop == pytest.approx(_PB_STOP_OLD)
    prov = _plan(book, "005930").provenance
    assert prov["ladder_placement_applied"] is False
    assert "ladder_leg1_source" not in prov  # 미적용 시 소스 스탬프 없음(additive)
    assert prov["structure_lo"] == pytest.approx(74600.0)  # 구거동 = zone_lo


def test_pullback_placement_preemptive_band_invariant(tmp_path):
    """선제손절 band 불변식: plan_stop == structure_lo - buffer*ATR ∧ plan_stop < leg2(=structure_lo).

    placement 로 plan_stop 이 leg2 아래로 재도출됐으므로 structure_lo(선제손절 기준)도 leg2 로 정합돼야
    band(stop < price < structure_lo)이 성립한다(structure_lo 를 zone_lo 로 두면 band 붕괴)."""
    book = _book(tmp_path)
    book.consider_plan_entry(_pb_cand(), _snap(price=76000.0), now=_NOW, atr=_PB_ATR)
    sp = _plan(book, "005930")
    plan = sp.plan
    struct_lo = sp.provenance["structure_lo"]
    assert struct_lo == pytest.approx(plan.legs[-1].trigger_price)   # structure_lo == 실제 leg2
    assert plan.plan_stop == pytest.approx(struct_lo - 0.4 * _PB_ATR)  # plan_stop = structure_lo - buffer*ATR
    assert plan.plan_stop < struct_lo                                # band 비어있지 않음


def test_pullback_off_vs_on_diverge(tmp_path):
    """동일 후보를 env off / on 두 book 에 넣으면 leg 좌표가 갈린다(배선이 실제로 작동)."""
    off = _book(tmp_path / "off", dynamic_placement_enabled=False)
    on = _book(tmp_path / "on", dynamic_placement_enabled=True)
    off.consider_plan_entry(_pb_cand(), _snap(price=76000.0), now=_NOW, atr=_PB_ATR)
    on.consider_plan_entry(_pb_cand(), _snap(price=76000.0), now=_NOW, atr=_PB_ATR)
    off_legs = [leg.trigger_price for leg in _plan(off, "005930").plan.legs]
    on_legs = [leg.trigger_price for leg in _plan(on, "005930").plan.legs]
    assert off_legs == [_PB_LEG1_OLD, _PB_LEG2_OLD]
    assert on_legs == [_PB_LEG1_DYN, _PB_LEG2_DYN]
    assert off_legs != on_legs


# ═══════════════════════════════════════════ (C) 리테스트 사다리 동적 배치
def test_retest_placement_active_places_structure_legs(tmp_path):
    """M-5 리테스트 사다리도 anchor=breakout_trigger 아래 구조 레벨로 동적 배치.

    max_stop 넓게(0.49): OFF 경로(zone_lo 스톱=7.95%)와 동일 게이트로 비교 — 손절폭 게이트가 아니라
    placement 배선을 핀한다(게이트 자체는 test_shadow_stop_width 계열 커버)."""
    book = _book(tmp_path, max_stop_pct_day=0.49, max_stop_pct_swing=0.49)  # dynamic default True
    created = book.consider_breakout_retest_plan(
        _rt_cand(), _snap(symbol="000660", price=79000.0), now=_NOW,
        breakout_trigger=_RT_TRIGGER, atr=_RT_ATR,
    )
    assert created is True
    plan = _plan(book, "000660").plan
    assert [leg.trigger_price for leg in plan.legs] == [_RT_LEG1_DYN, _RT_LEG2_DYN]
    assert plan.plan_stop == pytest.approx(_RT_STOP_DYN)
    prov = _plan(book, "000660").provenance
    assert prov["ladder_placement_applied"] is True
    assert prov["ladder_leg1_source"] == "structure"
    assert prov["ladder_leg2_source"] == "structure"
    assert prov["structure_lo"] == pytest.approx(_RT_LEG2_DYN)


def test_retest_placement_off_is_byte_identical_old_coords(tmp_path):
    """리테스트 사다리 env OFF → 구 trigger/zone_hi 좌표(byte-identical)·plan_stop = zone_lo - buffer.

    max_stop 넓게(0.49): 구 좌표의 zone_lo 스톱은 7.95%(zone 폭 넓음)라 기본 3% 캡에 걸린다 — 게이트가
    아니라 좌표 byte-identity 를 핀하므로 캡을 열어 조립 로직만 검증(ON 테스트와 동일 조건)."""
    book = _book(tmp_path, dynamic_placement_enabled=False, max_stop_pct_day=0.49, max_stop_pct_swing=0.49)
    created = book.consider_breakout_retest_plan(
        _rt_cand(), _snap(symbol="000660", price=79000.0), now=_NOW,
        breakout_trigger=_RT_TRIGGER, atr=_RT_ATR,
    )
    assert created is True
    plan = _plan(book, "000660").plan
    assert [leg.trigger_price for leg in plan.legs] == [_RT_LEG1_OLD, _RT_LEG2_OLD]
    assert plan.plan_stop == pytest.approx(_RT_STOP_OLD)
    prov = _plan(book, "000660").provenance
    assert prov["ladder_placement_applied"] is False
    assert prov["structure_lo"] == pytest.approx(72000.0)  # 구거동 = zone_lo


# ═══════════════════════════════════════════ (D) 분할 기본값(50/50) + env 오버라이드
def test_default_split_is_5050_qty_non_increasing(tmp_path):
    """기본 분할 50/50 → 두 leg qty 동일(비증가·anti-martingale 성립). placement 무관(qty split 은 weights)."""
    book = _book(tmp_path)
    book.consider_plan_entry(_pb_cand(), _snap(price=76000.0), now=_NOW, atr=_PB_ATR)
    legs = _plan(book, "005930").plan.legs
    assert legs[0].qty == legs[1].qty  # 50/50 = 동일 배분
    assert legs[0].qty >= legs[1].qty  # 비증가(anti-martingale)


def test_situation_prior_governs_over_tranche_split(tmp_path):
    """W2-S4b: situation 배선 후 pullback_ladder prior(45:55→anti-martingale clamp 균등)가 caller
    TRANCHE_SPLIT(60/40)을 **override** → leg qty 균등(1차≯2차). situation prior 는 generic 분할보다
    구체적이므로 지배(default_even 케이스에서만 TRANCHE_SPLIT 유효). P-5 clamp(pullback 균등) 보존 확인."""
    from stockbot.app.runtime.shadow_lifecycle import LadderParams, parse_tranche_split
    book = _book(
        tmp_path, ladder_params=LadderParams(weights=parse_tranche_split("60,40")),
    )
    book.consider_plan_entry(_pb_cand(), _snap(price=76000.0), now=_NOW, atr=_PB_ATR)
    legs = _plan(book, "005930").plan.legs
    # pullback_ladder situation → clamp 균등: TRANCHE_SPLIT 60/40 이 무시되고 1차≯2차(균등 또는 tick 반올림).
    assert legs[0].qty == legs[1].qty


# ═══════════════════════════════════════════ (E) 폴백: degenerate placement → 진입 기회 보존
def test_placement_degenerate_falls_back_no_lost_entry(tmp_path):
    """구조 레벨이 tick 붕괴로 leg1==leg2 가 되는 극단 케이스에서도 placement=None → 구 좌표로 사다리 성립
    (동적 배치 때문에 사다리 자체가 죽으면 안 됨). ma_support 를 zone_hi 바로 아래 tick 미만으로 두면
    place_dynamic_ladder 가 leg1>leg2 를 못 만들어 None 을 낼 수 있으나, zone_lo 가 항상 유효 구조라
    placement 는 성립한다 — 여기선 구조를 zone 좌표만 남겨(ma_support None) placement 가 zone 근사로
    동작함을 확인하고, 어느 경우든 사다리가 생성됨(진입 기회 상실 0)을 핀한다."""
    book = _book(tmp_path)
    # ma_support 제거 → 구조 = {zone_lo=74600} 단 1개. anchor=75000, ATR=500.
    #   atr_floor1 = 74750. struct1 = 74600 < 74750 → leg1 = 74750(atr).
    #   atr_floor2 = 74500. struct2 = None → leg2 = 74500(atr).
    created = book.consider_plan_entry(
        _pb_cand(ma_support=None), _snap(price=76000.0), now=_NOW, atr=_PB_ATR,
    )
    assert created is True  # 진입 기회 상실 0 — 사다리는 성립(폴백 또는 동적 어느 쪽이든)
    plan = _plan(book, "005930").plan
    assert len(plan.legs) == 2
    # 불변식: 내림차순·비증가·plan_stop < 모든 leg(build_tranche_plan 최종 재검증).
    assert plan.legs[0].trigger_price > plan.legs[1].trigger_price
    assert plan.legs[0].qty >= plan.legs[1].qty
    assert plan.plan_stop < plan.legs[1].trigger_price


# ═══════════════════════════════════════════ (F) C4a 3-leg 사다리 (owner 승인 2026-07-12)
# 픽스처: anchor 75000·ATR 500·구조 3개 = ma_support 74800(leg1)·support/zone_lo 74600(leg2)·
# weekly_support 74300(leg3 — floor3 = 75000-1.5*500 = 74250 이내). plan_stop = 74300-0.4*500 = 74100.
_PB_LEG3_DYN = 74300.0
_PB_STOP_3LEG = 74100.0


def _pb3_cand(symbol: str = "005930") -> CandidateItem:
    return CandidateItem(
        symbol=symbol, rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=60.0, candidate_types=("INTRADAY_MOMENTUM",),
        engine_family_scores=EngineFamilyScores(liquidity=90.0),
        allowed_playbooks=("INTRADAY_PULLBACK_RETEST",),
        key_levels=KeyLevels(
            support=74600.0, support_zone_lo=74600.0, support_zone_hi=75000.0,
            ma_support=74800.0, weekly_support=_PB_LEG3_DYN, resistance=90000.0,
        ),
        activation_required=("level_respect",), risk_flags=(), engine_votes=(),
        market_cap_krw=5.0e11,
        scenario_entry=75000.0, scenario_stop=71000.0, scenario_target=90000.0,
    )


def test_pullback_three_leg_placement(tmp_path):
    """구조 3개 → 3-leg 계획: 좌표 [74800, 74600, 74300]·plan_stop = 최심 leg - 0.4*ATR·qty 비증가."""
    book = _book(tmp_path)
    assert book.consider_plan_entry(_pb3_cand(), _snap(price=76000.0), now=_NOW, atr=_PB_ATR)
    plan = _plan(book, "005930").plan
    assert [leg.trigger_price for leg in plan.legs] == [_PB_LEG1_DYN, _PB_LEG2_DYN, _PB_LEG3_DYN]
    assert plan.plan_stop == pytest.approx(_PB_STOP_3LEG)
    qtys = [leg.qty for leg in plan.legs]
    assert qtys[0] >= qtys[1] >= qtys[2] >= 1


def test_three_leg_sequential_fills_no_middle_skip(tmp_path):
    """순차 풀백: leg1(74800) → leg2(74600·**중간 leg** — 구 legs[-1] 하드코딩이면 침묵 skip) →
    leg3(74300). 각 단계 qty 누적·전 leg 체결 후 사다리 종료."""
    book = _book(tmp_path)
    sym = "005930"
    book.consider_plan_entry(_pb3_cand(), _snap(price=76000.0), now=_NOW, atr=_PB_ATR)
    q1, q2, q3 = (leg.qty for leg in _plan(book, sym).plan.legs)
    book.consider_plan(sym, _snap(price=74800.0), None, now=_NOW)  # leg1
    key = book._pos_key_for_symbol(sym)
    assert book.positions[key].position.qty_open == q1
    book.consider_plan(sym, _snap(price=74600.0), None, now=_NOW)  # leg2(중간)
    assert book.positions[key].position.qty_open == q1 + q2
    assert _has_plan(book, sym)  # leg3 아직 pending
    book.consider_plan(sym, _snap(price=74300.0), None, now=_NOW)  # leg3
    assert book.positions[key].position.qty_open == q1 + q2 + q3
    assert not _has_plan(book, sym)  # 전 leg 체결 → 사다리 종료
    # 평단 = 계획가 가중평균·스톱 = plan_stop 불변(raise-only 하에서 INITIAL_RISK 유지)
    pos = book.positions[key].position
    expected_entry = (q1 * 74800.0 + q2 * 74600.0 + q3 * 74300.0) / (q1 + q2 + q3)
    assert pos.entry_price == pytest.approx(expected_entry)
    assert pos.current_stop == pytest.approx(_PB_STOP_3LEG)


def test_three_leg_gap_through_fills_all_one_pass(tmp_path):
    """gap-through: leg1 pending 상태에서 관측가가 74150(최심 leg 아래·plan_stop 위)으로 갭 →
    한 패스에 3 leg 전부 계획가 체결(fill-through 규약 — 손실 trade 삭제 편향 차단)."""
    book = _book(tmp_path)
    sym = "005930"
    book.consider_plan_entry(_pb3_cand(), _snap(price=76000.0), now=_NOW, atr=_PB_ATR)
    total = _plan(book, sym).plan.total_qty()
    book.consider_plan(sym, _snap(price=74150.0), None, now=_NOW)
    key = book._pos_key_for_symbol(sym)
    assert book.positions[key].position.qty_open == total
    assert not _has_plan(book, sym)


def test_three_leg_early_advance_next_pending_rung(tmp_path):
    """앞당김 일반화: leg1·leg2 체결 후 band = (leg3, **leg2 계획가**)(구 leg1 고정 상단이면 오발화 범위
    확대). 조건 충족 시 leg3 를 관측가 조기 체결 — qty_early = floor(leg3 계획 risk / psr_early)."""
    book = _book(tmp_path)
    sym = "005930"
    book.consider_plan_entry(_pb3_cand(), _snap(price=76000.0), now=_NOW, atr=_PB_ATR)
    q1, q2, q3 = (leg.qty for leg in _plan(book, sym).plan.legs)
    book.consider_plan(sym, _snap(price=74800.0), 9.9, now=_NOW)  # leg1 fill
    book.consider_plan(sym, _snap(price=74600.0), 9.9, now=_NOW)  # leg2 fill
    # 침투(min 74500 <= zone mid 74550) + 2연속 상승(74520→74540) + rvol → leg3 조기 체결 @74540
    book.consider_plan(sym, _snap(price=74500.0), 9.9, now=_NOW)
    book.consider_plan(sym, _snap(price=74520.0), 9.9, now=_NOW)
    book.consider_plan(sym, _snap(price=74540.0), 9.9, now=_NOW)
    key = book._pos_key_for_symbol(sym)
    expected_early = min(q3, int(q3 * (_PB_LEG3_DYN - _PB_STOP_3LEG) // (74540.0 - _PB_STOP_3LEG)))
    assert expected_early >= 1  # 픽스처 자체 검증(무의미 통과 방지)
    assert book.positions[key].position.qty_open == q1 + q2 + expected_early
    assert not _has_plan(book, sym)  # leg3 FILLED(조기) → 사다리 종료


def test_two_leg_plan_behaviour_unchanged_pin(tmp_path):
    """파리티 pin: 구조 2개(leg3 없음) 후보는 일반화 후에도 2-leg 계획·순차 체결 거동 그대로."""
    book = _book(tmp_path)
    sym = "005930"
    book.consider_plan_entry(_pb_cand(), _snap(price=76000.0), now=_NOW, atr=_PB_ATR)
    plan = _plan(book, sym).plan
    assert [leg.trigger_price for leg in plan.legs] == [_PB_LEG1_DYN, _PB_LEG2_DYN]
    assert plan.plan_stop == pytest.approx(_PB_STOP_DYN)
    q1, q2 = (leg.qty for leg in plan.legs)
    book.consider_plan(sym, _snap(price=74800.0), None, now=_NOW)
    book.consider_plan(sym, _snap(price=74600.0), None, now=_NOW)
    key = book._pos_key_for_symbol(sym)
    assert book.positions[key].position.qty_open == q1 + q2
    assert not _has_plan(book, sym)
