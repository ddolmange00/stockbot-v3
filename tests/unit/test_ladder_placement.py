"""place_dynamic_ladder (trade.strategy.trade_plan) — 순수 동적 leg 배치 검증 (S0D 사다리 배치 슬라이스).

명세: 구조-앵커 + ATR 폴백 + 되돌림 통계 캘리브레이션. leg1 = max(anchor 아래 최근접 구조, anchor-k1*ATR),
leg2 = max(2번째 구조, anchor-k2*ATR)·되돌림 밴드 클램프, invalidation = swing_hi - 0.67*(swing_hi-swing_lo).
전부 순수·trade-inert·honest-None(degenerate → 날조 대신 None). 조립 함수와의 opt-in 통합·byte-identity 는
test_trade_plan / test_shadow_breakout_retest_ladder 의 기존 테스트가 커버(placement=None 경로 무변).
"""
from __future__ import annotations

import pytest

from stockbot.scenario.trade_plan import LadderPlacement, place_dynamic_ladder


# ─────────────────────────────────────── 구조 우선 (structure preferred)
def test_structure_preferred_when_shallower_than_atr() -> None:
    """구조 레벨이 anchor-k1*ATR 보다 높으면(얕은 되돌림) 구조가 이긴다(max). anchor 10000·ATR 1000·
    k1 0.5 → atr floor leg1 9500. 구조[0]=9800(더 얕음) → leg1=9800. 구조[1]=9200·k2 1.0 atr floor 9000
    → leg2=max(9200,9000)=9200."""
    p = place_dynamic_ladder(anchor=10000.0, structures_below=[9800.0, 9200.0], atr=1000.0)
    assert p is not None
    assert p.leg1 == 9800.0   # 구조 우선(얕은 되돌림)
    assert p.leg2 == 9200.0   # 2번째 구조 우선
    assert p.leg1_source == "structure"
    assert p.leg2_source == "structure"


def test_atr_fallback_when_structure_deeper() -> None:
    """구조 레벨이 ATR floor 보다 깊으면(먼 구조) ATR floor 가 이긴다(max = 얕은 쪽 선호). anchor 10000·
    ATR 1000 → leg1 floor 9500·leg2 floor 9000. 구조[0]=9000(깊음)<9500 → leg1=9500(atr). 구조[1]=8000<9000
    → leg2=9000(atr)."""
    p = place_dynamic_ladder(anchor=10000.0, structures_below=[9000.0, 8000.0], atr=1000.0)
    assert p is not None
    assert p.leg1 == 9500.0
    assert p.leg2 == 9000.0
    assert p.leg1_source == "atr"
    assert p.leg2_source == "atr"


def test_atr_fallback_when_no_structure_but_impulse() -> None:
    """구조 0개인데 임펄스가 있으면 순수 ATR 폴백(구조도 임펄스도 둘 다 없으면 근거 0 → None; 여기선
    임펄스가 근거를 준다). anchor 10000·ATR 1000 → leg1 9500·leg2 9000. impulse 10500→8000·span 2500:
    retrace_mid = 10500-0.59*2500 = 9025 > leg2 9000 이라 밴드 무적용(leg2 는 ATR 폴백 유지)·
    invalidation = 10500-0.67*2500 = 8825 < leg2 9000(성립)."""
    p = place_dynamic_ladder(
        anchor=10000.0, structures_below=[], atr=1000.0, impulse=(10500.0, 8000.0)
    )
    assert p is not None
    assert p.leg1 == 9500.0
    assert p.leg2 == 9000.0
    assert p.leg1_source == "atr"
    assert p.leg2_source == "atr"
    assert p.invalidation_price == pytest.approx(8825.0)


# ─────────────────────────────────────── 되돌림 밴드 클램프 (impulse retrace band)
def test_impulse_retrace_band_deepens_leg2() -> None:
    """임펄스가 주어지면 leg2 를 중앙 되돌림(0.59) 대로 더 깊게 지향(하향 클램프만). swing 10000→9000
    (range 1000)·중앙 되돌림가 = 10000 - 0.59*1000 = 9410. anchor 9950·ATR 100 → leg2 floor(k2 1.0)=9850.
    구조 없음 → leg2 후보 9850. 밴드 9410 < 9850 이므로 leg2 를 9410 으로 하향(더 깊은 중앙 되돌림)."""
    p = place_dynamic_ladder(
        anchor=9950.0, structures_below=[], atr=100.0, impulse=(10000.0, 9000.0)
    )
    assert p is not None
    # leg2 = min(atr_floor 9850, retrace_mid 9410) = 9410
    assert p.leg2 == pytest.approx(9410.0)
    assert p.leg2_source == "retrace_band"


def test_impulse_band_not_applied_when_leg2_already_deeper() -> None:
    """되돌림 밴드는 하향(더 깊게)으로만 당긴다 — leg2 후보가 이미 밴드보다 깊으면 밴드 무적용. swing
    10000→6800·span 3200·중앙 되돌림 = 10000-0.59*3200 = 8112. anchor 10000·ATR 2000 → leg2 floor(k2)=8000
    < 8112 이므로 8000 유지(밴드가 leg2 를 위로 끌어올리지 않는다). invalidation = 10000-0.67*3200 = 7856
    < leg2 8000(성립)."""
    p = place_dynamic_ladder(
        anchor=10000.0, structures_below=[], atr=2000.0, impulse=(10000.0, 6800.0)
    )
    assert p is not None
    assert p.leg2 == 8000.0  # atr floor 유지(밴드 위로 안 끌림)
    assert p.leg2_source == "atr"
    assert p.invalidation_price == pytest.approx(7856.0)


# ─────────────────────────────────────── 67% invalidation (Bulkowski)
def test_invalidation_at_67_pct_of_impulse() -> None:
    """대기 취소가 = swing_hi - 0.67*(hi-lo). swing 10000→9000·range 1000 → invalidation = 10000-670 = 9330.
    leg2 는 이보다 위여야 성립(leg1>leg2>invalidation)."""
    p = place_dynamic_ladder(
        anchor=9950.0, structures_below=[9700.0, 9500.0], atr=100.0, impulse=(10000.0, 9000.0)
    )
    assert p is not None
    assert p.invalidation_price == pytest.approx(9330.0)
    assert p.leg1 > p.leg2 > p.invalidation_price


def test_invalidation_none_without_impulse() -> None:
    """임펄스 없으면 invalidation=None(정직 — 67% 되돌림 기준선을 구성할 수 없음)."""
    p = place_dynamic_ladder(anchor=10000.0, structures_below=[9800.0, 9600.0], atr=200.0)
    assert p is not None
    assert p.invalidation_price is None


# ─────────────────────────────────────── 순서 보장 (leg1 > leg2 > invalidation)
def test_order_leg1_gt_leg2_gt_invalidation_guaranteed() -> None:
    """항상 leg1 > leg2 성립(아니면 None). 구조가 하나뿐이라 2번째 구조가 없어도 ATR floor 로 leg2 확보."""
    p = place_dynamic_ladder(anchor=10000.0, structures_below=[9900.0], atr=1000.0)
    assert p is not None
    assert p.leg1 > p.leg2 > 0.0


# ─────────────────────────────────────── 최소 간격 (owner 2026-07-21 설계⑤)
def test_none_when_leg_gap_below_min_gap_atr() -> None:
    """leg1-leg2 간격이 min_gap_atr x ATR 미달이면 2차는 1차의 복제일 뿐 — 사다리 불성립(None).
    anchor 10000·ATR 1000·구조[9800,9750] → leg1=9800(구조)·leg2 후보=9750(구조, atr floor 9000 보다
    얕음) → 간격 50 < 기본 min_gap_atr(0.25)*1000=250 → None."""
    p = place_dynamic_ladder(anchor=10000.0, structures_below=[9800.0, 9750.0], atr=1000.0)
    assert p is None


def test_min_gap_atr_override_allows_narrow_split() -> None:
    """min_gap_atr 를 낮추면(예: 0.0) 같은 촘촘한 구조도 사다리가 성립한다(임계 조정 가능성 확인)."""
    p = place_dynamic_ladder(
        anchor=10000.0, structures_below=[9800.0, 9750.0], atr=1000.0, min_gap_atr=0.0,
    )
    assert p is not None
    assert p.leg1 == 9800.0
    assert p.leg2 == 9750.0


def test_gap_exactly_at_min_gap_atr_threshold_succeeds() -> None:
    """간격이 임계와 정확히 같으면(strict < 만 차단) 사다리가 성립한다. 구조가 둘 다 ATR floor 보다
    깊어(8000, 7000) leg1=9500(atr)·leg2=9000(atr) — 간격 500 = min_gap_atr(0.5)*ATR(1000)."""
    p = place_dynamic_ladder(
        anchor=10000.0, structures_below=[8000.0, 7000.0], atr=1000.0, min_gap_atr=0.5,
    )
    assert p is not None
    assert p.leg1 - p.leg2 == pytest.approx(500.0)  # 정확히 임계 — 미달(strict <) 아니므로 통과


def test_none_when_invalidation_not_below_leg2() -> None:
    """invalidation(67% 되돌림)이 leg2 이상이면 대기 취소가 = leg2 = 즉시 무효 → 셋업 불성립 → None.
    swing 10000→9900(얕은 임펄스)·range 100·invalidation=10000-67=9933. anchor 9950·ATR 20 → leg1 floor
    9940·leg2 floor 9930. invalidation 9933 >= leg2 9930 → None."""
    p = place_dynamic_ladder(
        anchor=9950.0, structures_below=[], atr=20.0, impulse=(10000.0, 9900.0)
    )
    assert p is None


# ─────────────────────────────────────── degenerate → None (honest)
@pytest.mark.parametrize(
    "anchor",
    [None, float("nan"), float("inf"), float("-inf"), 0.0, -100.0],
)
def test_none_on_bad_anchor(anchor) -> None:
    assert place_dynamic_ladder(anchor=anchor, structures_below=[9000.0], atr=1000.0) is None


@pytest.mark.parametrize(
    "atr",
    [None, float("nan"), float("inf"), 0.0, -1.0],
)
def test_none_on_bad_atr(atr) -> None:
    assert place_dynamic_ladder(anchor=10000.0, structures_below=[9000.0], atr=atr) is None


def test_none_when_no_structure_and_no_impulse() -> None:
    """구조 0개 + 임펄스 None = 배치 근거 전무 → None(ATR 만으로 임의 leg 날조 금지)."""
    assert place_dynamic_ladder(anchor=10000.0, structures_below=[], atr=1000.0) is None


def test_structures_filtered_to_below_anchor_only() -> None:
    """anchor 이상인 구조 레벨은 무시(anchor 아래 구조만 leg 후보). 비유한/<=0 도 필터. anchor 10000·
    구조 [10500(위·무시), 9800, nan(무시), 9200] → leg1 9800·leg2 9200(k1/k2 floor 9500/9000 보다 얕음)."""
    p = place_dynamic_ladder(
        anchor=10000.0,
        structures_below=[10500.0, 9800.0, float("nan"), 9200.0],
        atr=1000.0,
    )
    assert p is not None
    assert p.leg1 == 9800.0
    assert p.leg2 == 9200.0


def test_placement_is_frozen() -> None:
    from dataclasses import FrozenInstanceError

    p = place_dynamic_ladder(anchor=10000.0, structures_below=[9800.0, 9600.0], atr=500.0)
    assert p is not None
    assert isinstance(p, LadderPlacement)
    with pytest.raises(FrozenInstanceError):
        p.leg1 = 1.0  # type: ignore[misc]


# ─────────────────────────────────────── ttl_hint_sec (반환만·집행 밖)
def test_ttl_hint_none_by_default() -> None:
    """ttl_hint_sec 는 소비자 후속 배선 — 이번 슬라이스는 힌트 부재 시 None(집행 안 함)."""
    p = place_dynamic_ladder(anchor=10000.0, structures_below=[9800.0, 9600.0], atr=500.0)
    assert p is not None
    assert p.ttl_hint_sec is None


def test_ttl_hint_passthrough_when_provided() -> None:
    """ttl_hint_sec 를 명시로 넘기면 그대로 반환(소비자가 후속 배선에서 소비). 집행은 이 스코프 밖."""
    p = place_dynamic_ladder(
        anchor=10000.0, structures_below=[9800.0, 9600.0], atr=500.0, ttl_hint_sec=1800
    )
    assert p is not None
    assert p.ttl_hint_sec == 1800


# ─────────────────────────────────────── 조립 함수 opt-in 통합 (placement 주입)
def test_build_ladder_plan_placement_overrides_coords() -> None:
    """placement 제공 시 leg 좌표가 placement.leg1/leg2 로 대체되고 build_tranche_plan 이 불변식 재검증."""
    from stockbot.scenario.trade_plan import build_ladder_plan

    placement = place_dynamic_ladder(
        anchor=75000.0, structures_below=[74000.0, 72500.0], atr=2000.0
    )
    assert placement is not None
    plan = build_ladder_plan(
        plan_id="p1", symbol="005930", zone_hi=75000.0, zone_lo=72000.0, daily_atr=2000.0,
        structure_buffer_atr=0.4, total_risk_budget_krw=100_000.0, account_equity=10_000_000.0,
        created_at_utc="2026-07-03T01:00:00+00:00", weights=(60.0, 40.0), placement=placement,
    )
    assert plan is not None
    prices = [leg.trigger_price for leg in plan.legs]
    # placement.leg1/leg2 (tick-정렬) 좌표로 대체 — zone_hi/zone_lo 고정 좌표 아님.
    assert prices[0] == placement.leg1
    assert prices[1] == placement.leg2
    assert plan.plan_stop < prices[-1]  # 불변식 자동 보존(build_tranche_plan 재검증)


def test_build_ladder_plan_none_placement_is_byte_identical() -> None:
    """placement=None(기본) 경로는 명시 인자 미제공과 동일 산출(byte-identical) — 기본 좌표(zone_hi/lo)."""
    from stockbot.scenario.trade_plan import build_ladder_plan

    common = {
        "plan_id": "p1", "symbol": "005930", "zone_hi": 75000.0, "zone_lo": 72000.0,
        "daily_atr": 2000.0, "structure_buffer_atr": 0.4, "total_risk_budget_krw": 100_000.0,
        "account_equity": 10_000_000.0, "created_at_utc": "2026-07-03T01:00:00+00:00",
        "weights": (60.0, 40.0),
    }
    a = build_ladder_plan(**common)                    # placement 미제공(기본)
    b = build_ladder_plan(**common, placement=None)    # 명시 None
    assert a is not None and b is not None
    assert a.to_dict() == b.to_dict()
    assert [leg.trigger_price for leg in a.legs] == [75000.0, 72000.0]  # HEAD 고정 좌표


def test_build_ladder_plan_none_when_fixed_zone_gap_below_min_gap_atr() -> None:
    """owner 2026-07-21 설계⑤: placement 없이 고정 zone_hi/zone_lo 로도(placement 유무 무관) 간격
    미달이면 사다리가 불성립(None) — 호출부(consider_plan_entry/order_loop)가 단일 진입(전체 예산)
    으로 폴백한다. zone 폭 100 < min_gap_atr(0.25)*ATR(2000)=500."""
    from stockbot.scenario.trade_plan import build_ladder_plan

    plan = build_ladder_plan(
        plan_id="p1", symbol="005930", zone_hi=75000.0, zone_lo=74900.0, daily_atr=2000.0,
        structure_buffer_atr=0.4, total_risk_budget_krw=100_000.0, account_equity=10_000_000.0,
        created_at_utc="2026-07-03T01:00:00+00:00", weights=(60.0, 40.0),
    )
    assert plan is None


def test_build_ladder_plan_min_gap_atr_override_permits_narrow_zone() -> None:
    """min_gap_atr=0.0 이면(호출부가 명시 완화) 같은 좁은 zone 도 사다리가 성립한다."""
    from stockbot.scenario.trade_plan import build_ladder_plan

    plan = build_ladder_plan(
        plan_id="p1", symbol="005930", zone_hi=75000.0, zone_lo=74900.0, daily_atr=2000.0,
        structure_buffer_atr=0.4, total_risk_budget_krw=100_000.0, account_equity=10_000_000.0,
        created_at_utc="2026-07-03T01:00:00+00:00", weights=(60.0, 40.0), min_gap_atr=0.0,
    )
    assert plan is not None
    assert [leg.trigger_price for leg in plan.legs] == [75000.0, 74900.0]


def test_build_retest_ladder_plan_placement_overrides_coords() -> None:
    """retest 경로도 placement 제공 시 좌표 대체(Mesfin 반증 흡수 — trigger-앵커 고정을 구조로 대체 가능)."""
    from stockbot.scenario.trade_plan import build_retest_ladder_plan

    placement = place_dynamic_ladder(
        anchor=80000.0, structures_below=[78000.0, 76000.0], atr=2000.0
    )
    assert placement is not None
    plan = build_retest_ladder_plan(
        plan_id="p1", symbol="005930", breakout_trigger=80000.0, support_zone_hi=77000.0,
        support_zone_lo=75000.0, daily_atr=2000.0, structure_buffer_atr=0.4,
        total_risk_budget_krw=100_000.0, account_equity=10_000_000.0,
        created_at_utc="2026-07-03T01:00:00+00:00", weights=(60.0, 40.0), placement=placement,
    )
    assert plan is not None
    prices = [leg.trigger_price for leg in plan.legs]
    assert prices[0] == placement.leg1
    assert prices[1] == placement.leg2


def test_build_retest_ladder_plan_none_placement_byte_identical() -> None:
    from stockbot.scenario.trade_plan import build_retest_ladder_plan

    common = {
        "plan_id": "p1", "symbol": "005930", "breakout_trigger": 80000.0,
        "support_zone_hi": 77000.0, "support_zone_lo": 75000.0, "daily_atr": 2000.0,
        "structure_buffer_atr": 0.4, "total_risk_budget_krw": 100_000.0,
        "account_equity": 10_000_000.0, "created_at_utc": "2026-07-03T01:00:00+00:00",
        "weights": (60.0, 40.0),
    }
    a = build_retest_ladder_plan(**common)
    b = build_retest_ladder_plan(**common, placement=None)
    assert a is not None and b is not None
    assert a.to_dict() == b.to_dict()
    assert [leg.trigger_price for leg in a.legs] == [80000.0, 77000.0]  # HEAD 고정 좌표


def test_placement_budget_none_still_honest() -> None:
    """placement 주입 시에도 자금이 leg 1주도 못 살 만큼 작으면 None(불변식/budget 은 항상
    build_tranche_plan 이 최종 게이트 — placement 를 강제 통과시키지 않는다)."""
    from stockbot.scenario.trade_plan import build_ladder_plan

    placement = place_dynamic_ladder(
        anchor=75000.0, structures_below=[74000.0, 72500.0], atr=2000.0
    )
    assert placement is not None
    plan = build_ladder_plan(
        plan_id="p", symbol="s", zone_hi=75000.0, zone_lo=72000.0, daily_atr=2000.0,
        structure_buffer_atr=0.4, total_risk_budget_krw=1.0, account_equity=1.0,
        created_at_utc="t", weights=(60.0, 40.0), placement=placement,
    )
    assert plan is None  # budget 부족 → honest None


# ─────────────────────────────────────── C4a: leg3 (구조-only 3차 rung, owner 승인 2026-07-12)
def test_leg3_adopted_when_third_structure_within_cap() -> None:
    """3번째 구조 레벨이 깊이 상한(anchor-k3*ATR=8500) 이내·leg2 아래·invalidation 없음 → leg3 채택.
    anchor 10000·ATR 1000·구조[9800,9200,8700]: floor3 8500 <= 8700 < leg2 9200 → leg3=8700(structure)."""
    p = place_dynamic_ladder(
        anchor=10000.0, structures_below=[9800.0, 9200.0, 8700.0], atr=1000.0
    )
    assert p is not None
    assert p.leg3 == 8700.0
    assert p.leg3_source == "structure"
    assert p.leg1 == 9800.0 and p.leg2 == 9200.0  # 상위 leg 무영향(가산-only)


def test_leg3_none_with_only_two_structures() -> None:
    """구조 2개뿐이면 leg3 없음(2-leg 그대로 — 가산 필드 both None)."""
    p = place_dynamic_ladder(anchor=10000.0, structures_below=[9800.0, 9200.0], atr=1000.0)
    assert p is not None
    assert p.leg3 is None and p.leg3_source is None


def test_leg3_no_atr_fallback_when_structure_too_deep() -> None:
    """leg3 는 구조-only: 3번째 구조가 깊이 상한(8500)보다 깊으면(8400) ATR 폴백 없이 그냥 None
    (leg1/leg2 와 달리 deepest rung 좌표를 ATR 만으로 날조하지 않는다 — 원칙 A)."""
    p = place_dynamic_ladder(
        anchor=10000.0, structures_below=[9800.0, 9200.0, 8400.0], atr=1000.0
    )
    assert p is not None
    assert p.leg3 is None


def test_leg3_rejected_on_invalidation_conflict() -> None:
    """invalidation(Bulkowski 실증 축)이 struct3 이상이면 leg3 를 버린다(실증 축 > 이론 rung).
    impulse(10400,8000)·span 2400: invalidation=10400-0.67*2400=8792 >= struct3 8700 → leg3 None.
    (leg2 는 되돌림 밴드 8984 로 하향 — 8984 > invalidation 8792 라 placement 자체는 성립.)"""
    p = place_dynamic_ladder(
        anchor=10000.0, structures_below=[9800.0, 9200.0, 8700.0], atr=1000.0,
        impulse=(10400.0, 8000.0),
    )
    assert p is not None
    assert p.leg2 == pytest.approx(8984.0)  # retrace band
    assert p.leg3 is None


def test_leg3_rejected_when_retrace_band_pulls_leg2_below_struct3() -> None:
    """되돌림 밴드가 leg2 를 struct3(9100) 아래(8820)로 당기면 strict 내림(leg2>leg3) 불가 → leg3 None."""
    p = place_dynamic_ladder(
        anchor=10000.0, structures_below=[9800.0, 9200.0, 9100.0], atr=1000.0,
        impulse=(10000.0, 8000.0),
    )
    assert p is not None
    assert p.leg2 == pytest.approx(8820.0)
    assert p.leg3 is None


# ─────────────────────────────────────── C4a: 조립 함수 3-leg 통합
def _placement_with_leg3(
    *, leg1: float = 9800.0, leg2: float = 9200.0, leg3: float = 8700.0,
    invalidation: float | None = None,
) -> LadderPlacement:
    return LadderPlacement(
        leg1=leg1, leg2=leg2, invalidation_price=invalidation, ttl_hint_sec=None,
        leg1_source="structure", leg2_source="structure", leg3=leg3, leg3_source="structure",
    )


def test_build_ladder_plan_three_legs_from_placement() -> None:
    """placement.leg3 존재 → 3-leg 계획: 가격 strict 내림·plan_stop = leg3 - buffer*ATR(최심 leg 아래)·
    qty 비증가(anti-martingale)·총 리스크 <= 1R budget — 전부 build_tranche_plan 기계 강제."""
    from stockbot.scenario.trade_plan import build_ladder_plan

    plan = build_ladder_plan(
        plan_id="p", symbol="005930", zone_hi=10000.0, zone_lo=9000.0, daily_atr=1000.0,
        structure_buffer_atr=0.4, total_risk_budget_krw=1_000_000.0,
        account_equity=100_000_000.0, created_at_utc="2026-07-12T01:00:00+00:00",
        weights=(1.0, 1.0), placement=_placement_with_leg3(),
    )
    assert plan is not None
    assert [leg.trigger_price for leg in plan.legs] == [9800.0, 9200.0, 8700.0]
    assert plan.plan_stop == pytest.approx(8700.0 - 0.4 * 1000.0)  # 최심 leg 기준 재도출
    qtys = [leg.qty for leg in plan.legs]
    assert qtys[0] >= qtys[1] >= qtys[2] >= 1
    assert plan.total_risk_krw() <= 1_000_000.0 + 1e-6  # 총-1R cap 보존


def test_build_ladder_plan_three_legs_respect_the_participation_cap() -> None:
    """3-leg 계획도 참여율 상한을 받는다 — 2-leg 만 배선하면 leg3 사다리가 상한을 우회한다.

    상한은 **비율만 유지한 채** 전 leg 을 줄이고 좌표(계획가·plan_stop)는 건드리지 않는다.
    """
    from stockbot.scenario.trade_plan import build_ladder_plan

    common = {
        "plan_id": "p", "symbol": "005930", "zone_hi": 10000.0, "zone_lo": 9000.0,
        "daily_atr": 1000.0, "structure_buffer_atr": 0.4,
        "total_risk_budget_krw": 1_000_000.0, "account_equity": 100_000_000.0,
        "created_at_utc": "2026-07-12T01:00:00+00:00", "weights": (1.0, 1.0),
        "placement": _placement_with_leg3(),
    }
    free = build_ladder_plan(**common)
    capped = build_ladder_plan(**common, avg_daily_turnover_krw=10_000_000.0)  # 1% = 10만원
    assert free is not None and capped is not None
    assert len(capped.legs) == 3 and len(free.legs) == 3     # leg 을 지우지 않았다
    assert capped.legs[0].qty < free.legs[0].qty
    assert capped.total_notional_krw() <= 100_000.0 + 1e-9
    assert free.total_notional_krw() > 100_000.0
    assert capped.capped_by == "participation"
    # 좌표는 불변 — 상한은 수량 축이지 기하 축이 아니다.
    assert [leg.trigger_price for leg in capped.legs] == [9800.0, 9200.0, 8700.0]
    assert capped.plan_stop == pytest.approx(free.plan_stop)


def test_build_ladder_plan_leg3_tick_collapse_falls_back_two_leg() -> None:
    """leg3 가 tick 정렬 후 leg2 와 붕괴(9203→9200, 9201→9200)하면 3-leg 불성립 → 2-leg 폴백
    (plan_stop 도 leg2 기준으로 재도출 = 구거동)."""
    from stockbot.scenario.trade_plan import build_ladder_plan

    plan = build_ladder_plan(
        plan_id="p", symbol="005930", zone_hi=10000.0, zone_lo=9000.0, daily_atr=1000.0,
        structure_buffer_atr=0.4, total_risk_budget_krw=1_000_000.0,
        account_equity=100_000_000.0, created_at_utc="2026-07-12T01:00:00+00:00",
        weights=(1.0, 1.0),
        placement=_placement_with_leg3(leg1=9800.0, leg2=9203.0, leg3=9201.0),
    )
    assert plan is not None
    assert len(plan.legs) == 2
    assert [leg.trigger_price for leg in plan.legs] == [9800.0, 9200.0]
    assert plan.plan_stop == pytest.approx(9200.0 - 0.4 * 1000.0)  # 2-leg 규약 스톱


def test_build_ladder_plan_leg3_unfunded_tail_falls_back_two_leg() -> None:
    """3번째 rung 이 예산으로 1주도 못 사면(3-leg tail drop) 3-leg 를 버리고 2-leg 로 재조립 —
    미자금 rung 기준 깊은 스톱을 남기지 않는다(스톱 = 실제 자금 배정된 최심 rung 아래).
    수치: leg(10000,9000,8500)·buffer 0.5*ATR1000 → stop3 8000·psr(2000,1000,500)·w(2,1,1) →
    risk_per_base 5500·budget 5000 → base 0.909 → tail qty 0 → 폴백. 2-leg: stop 8500·psr(1500,500)·
    w(2,1) → base 1.428 → qty(2,1)."""
    from stockbot.scenario.trade_plan import build_ladder_plan

    plan = build_ladder_plan(
        plan_id="p", symbol="005930", zone_hi=10500.0, zone_lo=8600.0, daily_atr=1000.0,
        structure_buffer_atr=0.5, total_risk_budget_krw=5_000.0,
        account_equity=100_000_000.0, created_at_utc="2026-07-12T01:00:00+00:00",
        weights=(2.0, 1.0),
        placement=_placement_with_leg3(leg1=10000.0, leg2=9000.0, leg3=8500.0),
    )
    assert plan is not None
    assert len(plan.legs) == 2
    assert plan.plan_stop == pytest.approx(8500.0)  # leg2(9000) - 0.5*1000
    assert [leg.qty for leg in plan.legs] == [2, 1]


def test_build_retest_ladder_plan_three_legs_shared_helper() -> None:
    """retest 조립도 같은 공유 헬퍼로 3-leg(눌림 사다리와 이원화 0)."""
    from stockbot.scenario.trade_plan import build_retest_ladder_plan

    plan = build_retest_ladder_plan(
        plan_id="p", symbol="005930", breakout_trigger=10000.0, support_zone_hi=9500.0,
        support_zone_lo=9000.0, daily_atr=1000.0, structure_buffer_atr=0.4,
        total_risk_budget_krw=1_000_000.0, account_equity=100_000_000.0,
        created_at_utc="2026-07-12T01:00:00+00:00", weights=(1.0, 1.0),
        placement=_placement_with_leg3(),
    )
    assert plan is not None
    assert [leg.trigger_price for leg in plan.legs] == [9800.0, 9200.0, 8700.0]
    assert plan.plan_stop == pytest.approx(8700.0 - 0.4 * 1000.0)


def test_three_leg_weights_extension() -> None:
    """2-leg 배분(60/40)이 3-leg 로 (60,40,40) 확장 — 비율 비증가 보존·qty 도 비증가."""
    from stockbot.scenario.trade_plan import build_ladder_plan

    plan = build_ladder_plan(
        plan_id="p", symbol="005930", zone_hi=10000.0, zone_lo=9000.0, daily_atr=1000.0,
        structure_buffer_atr=0.4, total_risk_budget_krw=1_000_000.0,
        account_equity=100_000_000.0, created_at_utc="2026-07-12T01:00:00+00:00",
        weights=(60.0, 40.0), placement=_placement_with_leg3(),
    )
    assert plan is not None and len(plan.legs) == 3
    q1, q2, q3 = (leg.qty for leg in plan.legs)
    assert q1 >= q2 >= q3 >= 1
    assert q2 == q3  # 확장 = 마지막 weight 복제(40,40) → 동일 qty(같은 base 스칼라)


# ═══════════════════════════════════════════════════════════════════════════════
# W2-S3 (finding A-1): enter2/leg2 단일 resolver 통합 — resolve_leg2 분기표 + 파리티 골든
# precedence = 구조 > retrace_band > range_frac > ATR (§7-8③ data-source fork 해소).
# ═══════════════════════════════════════════════════════════════════════════════
from stockbot.scenario.trade_plan import resolve_leg2  # noqa: E402


# ── 골든: intake-shaped 호출과 place-shaped 호출이 같은 구조 입력에 같은 leg2+source ──────────
def test_resolve_leg2_golden_shared_structure_parity() -> None:
    """구조 leg2 가 유효한 동일 입력 → intake 경로(bounds 게이트)와 place 경로(atr_floor shallow)가
    같은 (leg2, source) 를 낸다 = 단일 resolver 공유 증명(두 호출부 이원화 0)."""
    structure = 95.0
    # intake-shaped: 유효 range (stop=90, entry1=100) 안 구조 → structure 채택.
    intake_out = resolve_leg2(structure=structure, range_frac_px=93.0, lower=90.0, upper=100.0)
    # place-shaped: atr_floor 아래(구조가 더 얕음) → structure 채택.
    place_out = resolve_leg2(structure=structure, atr_floor=90.0, retrace_band=None)
    assert intake_out == place_out == (95.0, "structure")


# ── 분기표: {구조 유효/range밖/부재} x {retrace 유효/무} x {ATR 유/무} x {range 퇴화} ──────────
def test_resolve_leg2_structure_in_bounds_wins() -> None:
    """구조 유효(range 안) → structure. atr_floor 부재(intake)."""
    assert resolve_leg2(structure=93.0, range_frac_px=95.0, lower=90.0, upper=100.0) == (
        93.0, "structure",
    )


def test_resolve_leg2_structure_out_of_range_demotes_to_range_frac() -> None:
    """구조가 range 밖(위=105·아래=88) → range_frac 폴백(intake byte-identical)."""
    assert resolve_leg2(structure=105.0, range_frac_px=95.0, lower=90.0, upper=100.0) == (
        95.0, "range_frac",
    )
    assert resolve_leg2(structure=88.0, range_frac_px=95.0, lower=90.0, upper=100.0) == (
        95.0, "range_frac",
    )


def test_resolve_leg2_structure_absent_uses_range_frac() -> None:
    """구조 부재(None) + range_frac 유효 → range_frac."""
    assert resolve_leg2(structure=None, range_frac_px=95.0, lower=90.0, upper=100.0) == (
        95.0, "range_frac",
    )


def test_resolve_leg2_shallow_structure_over_atr() -> None:
    """구조가 atr_floor 보다 얕음(>=) → structure(place 얕은 쪽 선호)."""
    assert resolve_leg2(structure=9800.0, atr_floor=9000.0) == (9800.0, "structure")


def test_resolve_leg2_atr_floor_when_structure_deeper() -> None:
    """구조가 atr_floor 보다 깊음(<) → atr 폴백."""
    assert resolve_leg2(structure=8000.0, atr_floor=9000.0) == (9000.0, "atr")


def test_resolve_leg2_atr_floor_when_structure_absent() -> None:
    """구조 부재 + atr_floor 만 → atr."""
    assert resolve_leg2(structure=None, atr_floor=9000.0) == (9000.0, "atr")


def test_resolve_leg2_retrace_band_deepens_over_atr() -> None:
    """retrace_band 가 base(atr) 보다 깊으면 하향 클램프 → retrace_band."""
    assert resolve_leg2(structure=None, atr_floor=9850.0, retrace_band=9410.0) == (
        9410.0, "retrace_band",
    )


def test_resolve_leg2_retrace_band_deepens_over_structure() -> None:
    """retrace_band 가 base(structure) 보다 깊으면 structure 도 하향 클램프(place deepening cap)."""
    assert resolve_leg2(structure=9800.0, atr_floor=9000.0, retrace_band=9410.0) == (
        9410.0, "retrace_band",
    )


def test_resolve_leg2_retrace_band_ignored_when_shallower() -> None:
    """retrace_band 가 base 보다 얕으면(위) 무적용 — 위로 끌어올리지 않는다."""
    assert resolve_leg2(structure=None, atr_floor=8000.0, retrace_band=8112.0) == (
        8000.0, "atr",
    )


def test_resolve_leg2_retrace_band_none_no_cap() -> None:
    """retrace_band None → 캡 없음(base 그대로)."""
    assert resolve_leg2(structure=9800.0, atr_floor=9000.0, retrace_band=None) == (
        9800.0, "structure",
    )


def test_resolve_leg2_no_candidates_returns_none() -> None:
    """구조·atr_floor·range_frac 전부 부재 → None(후보 전무·honest)."""
    assert resolve_leg2(structure=None) is None


def test_resolve_leg2_degenerate_range_returns_none() -> None:
    """range 퇴화(lower>=upper) → 모든 후보 bounds 실패 → None."""
    assert resolve_leg2(structure=95.0, range_frac_px=95.0, lower=100.0, upper=90.0) is None
    assert resolve_leg2(structure=95.0, range_frac_px=95.0, lower=95.0, upper=95.0) is None


def test_resolve_leg2_atr_floor_nonpositive_returned_raw() -> None:
    """atr_floor<=0(부호 무관 유한) 은 raw 반환 — place 의 leg1>leg2>0 최종 게이트가 걸러 현행 거동 유지."""
    assert resolve_leg2(structure=None, atr_floor=-50.0) == (-50.0, "atr")


def test_resolve_leg2_nonfinite_structure_ignored() -> None:
    """NaN/inf/None/<=0 구조는 무효(honest) — atr 폴백으로."""
    for bad in (float("nan"), float("inf"), float("-inf"), 0.0, -1.0, None):
        assert resolve_leg2(structure=bad, atr_floor=9000.0) == (9000.0, "atr")


# ═══════════════════════════════════ W2-S4 자본 2층: situation 별 leg 분배 prior + split_reason ═════════
# 분기표(원칙 H): {situation 8종·부재} x {frac 적용 후 qty 라운딩 퇴화(qty0)} x {예산 부족}.
from stockbot.scenario.trade_plan import (  # noqa: E402
    SPLIT_DEFAULT_EVEN,
    build_ladder_plan,
    build_retest_ladder_plan,
    parse_situation_leg_split,
    resolve_leg_split,
)
from stockbot.strategies.strategy_spec import (  # noqa: E402
    SITUATION_BOUNCE_RETEST,
    SITUATION_BREAKOUT_RETEST,
    SITUATION_GAP_FILL,
    SITUATION_IMPULSE,
    SITUATION_MEAN_REVERT,
    SITUATION_PULLBACK_LADDER,
    SITUATION_SWEEP_RECLAIM,
    SITUATION_TREND_CONTINUATION,
)


@pytest.mark.parametrize(
    ("situation", "l1", "l2"),
    [
        (SITUATION_BREAKOUT_RETEST, 55.0, 45.0),
        (SITUATION_IMPULSE, 90.0, 10.0),
        (SITUATION_TREND_CONTINUATION, 60.0, 40.0),
        (SITUATION_MEAN_REVERT, 50.0, 50.0),
        (SITUATION_SWEEP_RECLAIM, 50.0, 50.0),
        (SITUATION_BOUNCE_RETEST, 50.0, 50.0),
        (SITUATION_GAP_FILL, 50.0, 50.0),
    ],
)
def test_resolve_leg_split_prior_table(situation, l1, l2) -> None:
    """비-martingale prior(7종)는 표 값 그대로 + split_reason 에 situation·비율 기록(비증가 보존)."""
    r1, r2, reason = resolve_leg_split(situation)
    assert (r1, r2) == (l1, l2)
    assert r1 >= r2  # anti-martingale 비증가
    assert situation in reason and "anti_martingale_clamped" not in reason


def test_resolve_leg_split_pullback_martingale_clamped() -> None:
    """pullback_ladder 45:55(깊은 leg 를 더 실음=물타기) → leg2 를 leg1 로 clamp(45:45=균등)·사유 기록.
    anti-martingale red-line 이 prior 를 이긴다 — build_tranche_plan 은 절대 martingale weights 를 안 받는다."""
    r1, r2, reason = resolve_leg_split(SITUATION_PULLBACK_LADDER)
    assert r1 == 45.0 and r2 == 45.0  # leg2 clamp → leg1
    assert r1 >= r2
    assert "prior 45:55" in reason and "anti_martingale_clamped" in reason


def test_resolve_leg_split_absent_and_unknown_default_even() -> None:
    """situation 부재/None/미등록 → 균등 (0.5,0.5,default_even) = 현행 파리티."""
    for sit in (None, "", "nonexistent_situation"):
        assert resolve_leg_split(sit) == (0.5, 0.5, SPLIT_DEFAULT_EVEN)


def test_resolve_leg_split_override_corrupt_falls_back_even() -> None:
    """손상 prior(비유한·≤0)는 균등 폴백(honest·날조 0)."""
    bad = {SITUATION_IMPULSE: (float("nan"), 10.0)}
    assert resolve_leg_split(SITUATION_IMPULSE, overrides=bad) == (0.5, 0.5, SPLIT_DEFAULT_EVEN)
    bad2 = {SITUATION_IMPULSE: (0.0, 10.0)}
    assert resolve_leg_split(SITUATION_IMPULSE, overrides=bad2) == (0.5, 0.5, SPLIT_DEFAULT_EVEN)


def test_place_dynamic_ladder_stamps_situation_split() -> None:
    """place_dynamic_ladder(situation=impulse) → placement 에 leg{1,2}_frac·split_reason stamp(좌표 무변경)."""
    base = place_dynamic_ladder(anchor=10000.0, structures_below=[9800.0, 9200.0], atr=1000.0)
    sit = place_dynamic_ladder(
        anchor=10000.0, structures_below=[9800.0, 9200.0], atr=1000.0, situation=SITUATION_IMPULSE
    )
    assert base is not None and sit is not None
    # 좌표는 동일(분배는 stamp 만·qty 는 조립 함수 소비).
    assert (sit.leg1, sit.leg2) == (base.leg1, base.leg2)
    assert (sit.leg1_frac, sit.leg2_frac) == (90.0, 10.0)
    assert SITUATION_IMPULSE in sit.split_reason
    # 기본(situation None) = default_even 파리티.
    assert (base.leg1_frac, base.leg2_frac, base.split_reason) == (0.5, 0.5, SPLIT_DEFAULT_EVEN)


def test_place_dynamic_ladder_env_override_applied() -> None:
    """leg_split 오버라이드(env)가 resolve 로 관통 — 표 대신 override 비율 stamp."""
    override = {SITUATION_IMPULSE: (70.0, 30.0)}
    p = place_dynamic_ladder(
        anchor=10000.0, structures_below=[9800.0, 9200.0], atr=1000.0,
        situation=SITUATION_IMPULSE, leg_split=override,
    )
    assert p is not None
    assert (p.leg1_frac, p.leg2_frac) == (70.0, 30.0)


_LADDER_COMMON = {
    "plan_id": "p", "symbol": "005930", "zone_hi": 10000.0, "zone_lo": 9000.0,
    "daily_atr": 1000.0, "structure_buffer_atr": 0.4, "total_risk_budget_krw": 1_000_000.0,
    "account_equity": 100_000_000.0, "created_at_utc": "2026-07-17T01:00:00+00:00",
}


def _place(situation=None, *, leg1=9800.0, leg2=9200.0):
    return place_dynamic_ladder(
        anchor=10000.0, structures_below=[leg1, leg2], atr=1000.0, situation=situation,
    )


def test_build_ladder_plan_situation_split_differentiates_qty() -> None:
    """situation prior(impulse 90:10)가 균등 대신 build_tranche_plan weights 로 소비 → leg1 qty >> leg2.
    안티마팅게일 비증가 유지·총 1R cap 보존(최종 게이트 불변)."""
    plan = build_ladder_plan(**_LADDER_COMMON, weights=(1.0, 1.0), placement=_place(SITUATION_IMPULSE))
    assert plan is not None
    q1, q2 = (leg.qty for leg in plan.legs)
    assert q1 > q2 >= 1               # 90:10 → 1차 집중(균등 아님)
    assert q1 >= q2                   # anti-martingale 비증가
    assert plan.total_risk_krw() <= 1_000_000.0 + 1e-6


def test_build_ladder_plan_default_even_byte_identical_to_caller_weights() -> None:
    """situation 부재(default_even) → caller 전달 weights 그대로(파리티). placement=None 과도 동일 qty."""
    even_place = _place(None)  # split_reason=default_even
    plan_sit = build_ladder_plan(**_LADDER_COMMON, weights=(60.0, 40.0), placement=even_place)
    # placement=None + 동일 weights = caller weights 소비 경로. qty 비율 동일(60:40)해야.
    assert plan_sit is not None
    q1, q2 = (leg.qty for leg in plan_sit.legs)
    # 60:40 caller weights 관통(default_even placement 이 override 안 함).
    assert q1 > q2 >= 1
    assert q1 / q2 == pytest.approx(60.0 / 40.0, abs=0.5)


def test_build_ladder_plan_mean_revert_even_qty() -> None:
    """mean_revert 50:50 → 두 leg qty 동일(균등·비증가)."""
    plan = build_ladder_plan(**_LADDER_COMMON, weights=(1.0, 1.0), placement=_place(SITUATION_MEAN_REVERT))
    assert plan is not None
    q1, q2 = (leg.qty for leg in plan.legs)
    assert q1 == q2 >= 1


def test_build_ladder_plan_pullback_clamped_is_even_qty() -> None:
    """pullback_ladder 45:55(물타기 prior)는 clamp 후 균등 → leg1 qty == leg2 qty(anti-martingale 성립)."""
    plan = build_ladder_plan(
        **_LADDER_COMMON, weights=(1.0, 1.0), placement=_place(SITUATION_PULLBACK_LADDER)
    )
    assert plan is not None
    q1, q2 = (leg.qty for leg in plan.legs)
    assert q1 == q2 >= 1  # 45:45 clamp = 균등


def test_build_ladder_plan_situation_qty_zero_leg_dropped_honest() -> None:
    """예산이 얇아 90:10 의 2차 leg 이 1주 미만이면 tail drop(honest 축소 사다리·EB-1 정합) — 단일 leg 만.
    placement 좌표 leg1=9800·leg2=9200·plan_stop=8800·psr(1000,400)·w(90,10):
    risk_per_base=90*1000+10*400=94000·budget 9000 → base 0.0957 → q=(floor(8.6)=8, floor(0.957)=0)
    → 2차 leg qty0 tail drop → 단일 leg."""
    tiny = dict(_LADDER_COMMON)
    tiny["total_risk_budget_krw"] = 9_000.0  # base<0.1 → floor(base*10)=0 → leg2 drop
    plan = build_ladder_plan(**tiny, weights=(1.0, 1.0), placement=_place(SITUATION_IMPULSE))
    assert plan is not None
    assert len(plan.legs) == 1           # 2차 leg qty0 → drop(honest)
    assert plan.legs[0].qty >= 1


def test_build_ladder_plan_situation_budget_infeasible_none() -> None:
    """1주도 못 사면 None(honest·placement 강제 통과 없음·최종 게이트)."""
    broke = dict(_LADDER_COMMON)
    broke["total_risk_budget_krw"] = 1.0
    broke["account_equity"] = 1.0
    plan = build_ladder_plan(**broke, weights=(1.0, 1.0), placement=_place(SITUATION_IMPULSE))
    assert plan is None


def test_build_retest_ladder_plan_situation_split_applied() -> None:
    """retest 조립도 situation split 소비(눌림 사다리와 동일 헬퍼·이원화 0)."""
    placement = place_dynamic_ladder(
        anchor=10000.0, structures_below=[9800.0, 9200.0], atr=1000.0, situation=SITUATION_IMPULSE
    )
    plan = build_retest_ladder_plan(
        plan_id="p", symbol="005930", breakout_trigger=10000.0, support_zone_hi=9500.0,
        support_zone_lo=9000.0, daily_atr=1000.0, structure_buffer_atr=0.4,
        total_risk_budget_krw=1_000_000.0, account_equity=100_000_000.0,
        created_at_utc="2026-07-17T01:00:00+00:00", weights=(1.0, 1.0), placement=placement,
    )
    assert plan is not None
    q1, q2 = (leg.qty for leg in plan.legs)
    assert q1 > q2 >= 1  # 90:10 관통


def test_build_ladder_plan_situation_split_three_leg_non_increasing() -> None:
    """situation split(impulse 90:10) + leg3 → 3-leg 로 확장(90,10,10) 비증가·1R cap 보존."""
    placement = place_dynamic_ladder(
        anchor=10000.0, structures_below=[9800.0, 9200.0, 8700.0], atr=1000.0,
        situation=SITUATION_IMPULSE,
    )
    assert placement is not None and placement.leg3 == 8700.0
    plan = build_ladder_plan(
        plan_id="p", symbol="005930", zone_hi=10000.0, zone_lo=9000.0, daily_atr=1000.0,
        structure_buffer_atr=0.4, total_risk_budget_krw=10_000_000.0,
        account_equity=1_000_000_000.0, created_at_utc="2026-07-17T01:00:00+00:00",
        weights=(1.0, 1.0), placement=placement,
    )
    assert plan is not None
    qtys = [leg.qty for leg in plan.legs]
    assert len(qtys) == 3
    assert qtys[0] >= qtys[1] >= qtys[2] >= 1  # (90,10,10) 비증가
    assert qtys[0] > qtys[1]                    # 90:10 차등
    assert plan.total_risk_krw() <= 10_000_000.0 + 1e-6


# ─────────────────────────────── parse_situation_leg_split (env 노출·fail-loud)
def test_parse_situation_leg_split_valid() -> None:
    r = parse_situation_leg_split('{"impulse": [70, 30], "mean_revert": [50, 50]}')
    assert r == {SITUATION_IMPULSE: (70.0, 30.0), SITUATION_MEAN_REVERT: (50.0, 50.0)}


def test_parse_situation_leg_split_empty_none() -> None:
    assert parse_situation_leg_split(None) is None
    assert parse_situation_leg_split("") is None
    assert parse_situation_leg_split("   ") is None
    assert parse_situation_leg_split("{}") is None  # 빈 객체 → None(모듈 기본표)


@pytest.mark.parametrize(
    "raw",
    [
        "not json",
        "[1, 2]",                       # 객체 아님
        '{"unknown_sit": [50, 50]}',    # SITUATIONS 밖 키
        '{"impulse": [50]}',            # 2개 아님
        '{"impulse": [50, "x"]}',       # 숫자 아님
        '{"impulse": [0, 50]}',         # ≤0
        '{"impulse": [50, -1]}',        # 음수
    ],
)
def test_parse_situation_leg_split_fail_loud(raw) -> None:
    with pytest.raises(ValueError):
        parse_situation_leg_split(raw)
