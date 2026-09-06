"""Tests for TranchePlan — planned scale-in ladder, anti-martingale, plan reap (P6)."""
from __future__ import annotations

import math
from datetime import UTC, datetime
from itertools import pairwise

import pytest
from trade.shared.quant.limit_reaper import ReapTrigger
from trade.shared.quant.tranche_plan import (
    CAP_PARTICIPATION,
    MAX_TRANCHES,
    SizingBinding,
    TrancheLeg,
    TranchePlan,
    TranchePlanError,
    TrancheStatus,
    TrancheTrigger,
    build_tranche_plan,
    plan_reap_targets,
    solve_ladder_base,
)

_NOW = "2026-06-15T00:00:00+00:00"


def _leg(tid: int, price: float, qty: int, trig=TrancheTrigger.PULLBACK_LIMIT) -> TrancheLeg:
    return TrancheLeg(tranche_id=tid, trigger_price=price, qty=qty, trigger=trig)


def _plan(legs, plan_stop=900.0, equity=100_000_000.0) -> TranchePlan:
    return TranchePlan(
        plan_id="P1",
        symbol="005930",
        legs=tuple(legs),
        plan_stop=plan_stop,
        account_equity_at_plan=equity,
        created_at_utc=_NOW,
    )


# --------------------------------------------------------------------------- #
# TrancheLeg invariants
# --------------------------------------------------------------------------- #
def test_leg_rejects_zero_qty() -> None:
    with pytest.raises(TranchePlanError):
        _leg(1, 1000, 0)


def test_leg_rejects_bool_qty() -> None:
    with pytest.raises(TranchePlanError):
        TrancheLeg(tranche_id=1, trigger_price=1000, qty=True, trigger=TrancheTrigger.IMMEDIATE)


def test_leg_rejects_nonfinite_price() -> None:
    with pytest.raises(TranchePlanError):
        _leg(1, float("nan"), 5)


def test_leg_rejects_string_status() -> None:
    # a bare string status would pass dataclass typing but break `is TrancheStatus.PENDING`
    # identity in pending_legs() => leg silently excluded from reap. Must fail loud.
    with pytest.raises(TranchePlanError, match="status"):
        TrancheLeg(
            tranche_id=1, trigger_price=1000, qty=1,
            trigger=TrancheTrigger.IMMEDIATE, status="pending",  # type: ignore[arg-type]
        )


def test_leg_rejects_string_trigger() -> None:
    with pytest.raises(TranchePlanError, match="trigger"):
        TrancheLeg(
            tranche_id=1, trigger_price=1000, qty=1,
            trigger="immediate",  # type: ignore[arg-type]
        )


def test_from_dict_rejects_fractional_qty() -> None:
    # int(2.9) would silently truncate to 2 — a corrupt persisted qty must fail loud
    d = {
        "tranche_id": 1, "trigger_price": 1000.0, "qty": 2.9,
        "trigger": "immediate", "status": "pending",
    }
    with pytest.raises(TranchePlanError):
        TrancheLeg.from_dict(d)


def test_from_dict_accepts_integral_float_qty() -> None:
    # JSON may carry 2.0; an integral float is fine
    d = {
        "tranche_id": 1, "trigger_price": 1000.0, "qty": 2.0,
        "trigger": "immediate", "status": "pending",
    }
    assert TrancheLeg.from_dict(d).qty == 2


# --------------------------------------------------------------------------- #
# TranchePlan invariants
# --------------------------------------------------------------------------- #
def test_valid_plan_aggregates() -> None:
    p = _plan([_leg(1, 1100, 3, TrancheTrigger.IMMEDIATE), _leg(2, 1050, 2), _leg(3, 1000, 1)])
    assert p.total_qty() == 6
    # risk = 3*(1100-900) + 2*(1050-900) + 1*(1000-900) = 600 + 300 + 100 = 1000
    assert p.total_risk_krw() == pytest.approx(1000.0)
    # weighted entry = (3*1100 + 2*1050 + 1*1000) / 6
    assert p.weighted_entry() == pytest.approx((3300 + 2100 + 1000) / 6)


def test_anti_martingale_rejects_increasing_qty() -> None:
    # qty increasing down the ladder (1,2,3) = martingale => rejected
    with pytest.raises(TranchePlanError, match="anti-martingale"):
        _plan([_leg(1, 1100, 1, TrancheTrigger.IMMEDIATE), _leg(2, 1050, 2), _leg(3, 1000, 3)])


def test_equal_qty_allowed() -> None:
    # non-increasing INCLUDES equal (1:1:1)
    p = _plan([_leg(1, 1100, 2, TrancheTrigger.IMMEDIATE), _leg(2, 1050, 2), _leg(3, 1000, 2)])
    assert p.total_qty() == 6


def test_prices_must_strictly_descend() -> None:
    with pytest.raises(TranchePlanError, match="descend"):
        _plan([_leg(1, 1000, 2, TrancheTrigger.IMMEDIATE), _leg(2, 1000, 1)])
    with pytest.raises(TranchePlanError, match="descend"):
        _plan([_leg(1, 1000, 2, TrancheTrigger.IMMEDIATE), _leg(2, 1050, 1)])


def test_plan_stop_must_be_below_lowest_tranche() -> None:
    with pytest.raises(TranchePlanError, match="plan_stop"):
        _plan([_leg(1, 1100, 2, TrancheTrigger.IMMEDIATE), _leg(2, 1000, 1)], plan_stop=1000)


def test_tranche_ids_must_be_ascending_1_to_n() -> None:
    with pytest.raises(TranchePlanError, match="ascending"):
        _plan([_leg(2, 1100, 2, TrancheTrigger.IMMEDIATE), _leg(3, 1000, 1)])


def test_too_many_legs_rejected() -> None:
    legs = [_leg(i + 1, 1100 - i * 10, 1) for i in range(MAX_TRANCHES + 1)]
    with pytest.raises(TranchePlanError, match="legs must be"):
        _plan(legs)


def test_roundtrip_to_from_dict() -> None:
    p = _plan([_leg(1, 1100, 3, TrancheTrigger.IMMEDIATE), _leg(2, 1000, 1)])
    p2 = TranchePlan.from_dict(p.to_dict())
    assert p2 == p


def test_from_dict_corrupt_raises() -> None:
    with pytest.raises(TranchePlanError):
        TranchePlan.from_dict({"plan_id": "P1"})  # missing fields


def test_pending_legs_filters_status() -> None:
    legs = [
        _leg(1, 1100, 2, TrancheTrigger.IMMEDIATE).with_status(TrancheStatus.FILLED),
        _leg(2, 1000, 1),
    ]
    p = _plan(legs)
    assert tuple(leg.tranche_id for leg in p.pending_legs()) == (2,)


# --------------------------------------------------------------------------- #
# build_tranche_plan (planner)
# --------------------------------------------------------------------------- #
def test_build_equal_weights_anti_martingale() -> None:
    # equal weights => equal qty (non-increasing trivially). budget bounds the base scalar.
    p = build_tranche_plan(
        plan_id="P1",
        symbol="005930",
        ladder_prices=[1100, 1050, 1000],
        plan_stop=900,
        total_risk_budget_krw=1_000_000,
        account_equity=1_000_000_000,
        created_at_utc=_NOW,
    )
    assert p is not None
    qtys = [leg.qty for leg in p.legs]
    # non-increasing
    assert all(a >= b for a, b in pairwise(qtys))
    # total risk within budget
    assert p.total_risk_krw() <= 1_000_000 + 1e-6
    # first tranche is IMMEDIATE
    assert p.legs[0].trigger is TrancheTrigger.IMMEDIATE
    assert p.legs[1].trigger is TrancheTrigger.PULLBACK_LIMIT


def test_build_front_loaded_weights() -> None:
    p = build_tranche_plan(
        plan_id="P1",
        symbol="005930",
        ladder_prices=[1100, 1050, 1000],
        plan_stop=900,
        total_risk_budget_krw=2_000_000,
        account_equity=1_000_000_000,
        created_at_utc=_NOW,
        weights=[3, 2, 1],
    )
    assert p is not None
    qtys = [leg.qty for leg in p.legs]
    assert qtys[0] >= qtys[1] >= qtys[2]


def test_build_rejects_martingale_weights() -> None:
    # increasing weights are refused at the planner (cannot construct a martingale plan)
    p = build_tranche_plan(
        plan_id="P1",
        symbol="005930",
        ladder_prices=[1100, 1050, 1000],
        plan_stop=900,
        total_risk_budget_krw=1_000_000,
        account_equity=1_000_000_000,
        created_at_utc=_NOW,
        weights=[1, 2, 3],
    )
    assert p is None


def test_build_respects_notional_cap() -> None:
    # tiny equity => notional cap binds, qty shrinks (or no plan)
    p = build_tranche_plan(
        plan_id="P1",
        symbol="005930",
        ladder_prices=[1100, 1050, 1000],
        plan_stop=900,
        total_risk_budget_krw=10_000_000,
        account_equity=10_000,  # 20% = 2000 KRW notional cap — below one share
        created_at_utc=_NOW,
    )
    assert p is None  # cannot fund even one share within the cap


def test_build_drops_thin_tail() -> None:
    # budget funds the head tranches but not the tail => smaller valid ladder
    p = build_tranche_plan(
        plan_id="P1",
        symbol="005930",
        ladder_prices=[1100, 1050, 1000],
        plan_stop=1000.0 - 1.0,  # plan_stop just below lowest => huge per-share-risk on tail
        total_risk_budget_krw=400,  # ~ enough for first tranche only
        account_equity=1_000_000_000,
        created_at_utc=_NOW,
        weights=[3, 2, 1],
    )
    # whatever survives must still be a valid (non-increasing, descending) plan
    if p is not None:
        qtys = [leg.qty for leg in p.legs]
        assert all(a >= b for a, b in pairwise(qtys))
        assert len(p.legs) <= 3


def test_build_none_when_stop_above_lowest() -> None:
    assert build_tranche_plan(
        plan_id="P1", symbol="X", ladder_prices=[1100, 1000], plan_stop=1000,
        total_risk_budget_krw=1_000_000, account_equity=1_000_000_000, created_at_utc=_NOW,
    ) is None


def test_build_none_on_non_descending_prices() -> None:
    assert build_tranche_plan(
        plan_id="P1", symbol="X", ladder_prices=[1000, 1100], plan_stop=900,
        total_risk_budget_krw=1_000_000, account_equity=1_000_000_000, created_at_utc=_NOW,
    ) is None


# --------------------------------------------------------------------------- #
# plan_reap_targets (P6-3 consumer of limit_reaper)
# --------------------------------------------------------------------------- #
def _now_dt() -> datetime:
    return datetime(2026, 6, 15, 9, 5, 0, tzinfo=UTC)


def test_plan_invalidation_reaps_all_pending() -> None:
    p = _plan([_leg(1, 1100, 2, TrancheTrigger.IMMEDIATE), _leg(2, 1050, 1), _leg(3, 1000, 1)])
    targets = plan_reap_targets(p, reference_price=899, now=_now_dt())  # below plan_stop 900
    assert {t.tranche_id for t in targets} == {1, 2, 3}
    assert all(t.decision.trigger is ReapTrigger.PLAN_INVALIDATED for t in targets)


def test_invalidation_only_reaps_pending_not_filled() -> None:
    legs = [
        _leg(1, 1100, 2, TrancheTrigger.IMMEDIATE).with_status(TrancheStatus.FILLED),
        _leg(2, 1050, 1),
        _leg(3, 1000, 1),
    ]
    p = _plan(legs)
    targets = plan_reap_targets(p, reference_price=899, now=_now_dt())
    assert {t.tranche_id for t in targets} == {2, 3}  # filled leg 1 not reaped


def test_no_invalidation_above_stop_no_stale_inputs() -> None:
    p = _plan([_leg(1, 1100, 2, TrancheTrigger.IMMEDIATE), _leg(2, 1000, 1)])
    # price above plan_stop and no stale-timeout config => nothing reaped
    assert plan_reap_targets(p, reference_price=1050, now=_now_dt()) == ()


def test_stale_timeout_reaps_individual_tranche() -> None:
    p = _plan([_leg(1, 1100, 2, TrancheTrigger.IMMEDIATE), _leg(2, 1000, 1)])
    submitted = {2: datetime(2026, 6, 15, 9, 0, 0, tzinfo=UTC)}  # 5 min ago at _now_dt()
    targets = plan_reap_targets(
        p,
        reference_price=1050,  # above stop — no invalidation
        now=_now_dt(),
        submitted_ats=submitted,
        stale_timeout_sec=60,
    )
    assert {t.tranche_id for t in targets} == {2}
    assert targets[0].decision.trigger is ReapTrigger.STALE_TIMEOUT


def test_invalidation_precedence_over_stale() -> None:
    p = _plan([_leg(1, 1100, 2, TrancheTrigger.IMMEDIATE), _leg(2, 1000, 1)])
    submitted = {1: datetime(2026, 6, 15, 9, 0, 0, tzinfo=UTC),
                 2: datetime(2026, 6, 15, 9, 0, 0, tzinfo=UTC)}
    targets = plan_reap_targets(
        p,
        reference_price=899,  # below stop => invalidation dominates
        now=_now_dt(),
        submitted_ats=submitted,
        stale_timeout_sec=60,
    )
    # all pending reaped under PLAN_INVALIDATED, not STALE_TIMEOUT
    assert all(t.decision.trigger is ReapTrigger.PLAN_INVALIDATED for t in targets)


def test_tranche_without_submitted_at_not_stale_reaped() -> None:
    p = _plan([_leg(1, 1100, 2, TrancheTrigger.IMMEDIATE), _leg(2, 1000, 1)])
    targets = plan_reap_targets(
        p,
        reference_price=1050,
        now=_now_dt(),
        submitted_ats={},  # nothing on the book
        stale_timeout_sec=60,
    )
    assert targets == ()


def test_plan_with_status_transitions_one_leg() -> None:
    """TranchePlan.with_status(tranche_id, FILLED): 지정 leg 만 상태 전이·나머지 불변(R3-S2 D3 사다리 leg
    체결 마킹). 가격/qty 불변이라 __post_init__ 재검 통과."""
    p = _plan([_leg(1, 1100, 2, TrancheTrigger.IMMEDIATE), _leg(2, 1000, 1)])
    p2 = p.with_status(1, TrancheStatus.FILLED)
    assert p2.legs[0].status is TrancheStatus.FILLED
    assert p2.legs[1].status is TrancheStatus.PENDING  # 다른 leg 불변
    assert len(p2.pending_legs()) == 1
    # 원 plan 은 불변(immutable)
    assert p.legs[0].status is TrancheStatus.PENDING
    # 프라이스·qty 보존
    assert [leg.trigger_price for leg in p2.legs] == [1100, 1000]
    assert [leg.qty for leg in p2.legs] == [2, 1]


# ── DK-18 S4: 사이징을 실제로 결정한 예산의 관측(solve_ladder_base) ──────────────────


def test_solve_ladder_base_reports_the_binding_budget() -> None:
    """어떤 예산이 수량을 정했는지 = 관측 축. cap 이 바인딩하면 계획은 1R 을 다 쓰지 못한다.

    항등식: 리스크 예산이 바인딩 <=> 스톱거리 비율 > risk_budget / notional_cap.
    (equity 1,000,000 · 예산 5,000 · cap 20% = 200,000 → 임계 2.5%)
    """
    common = {
        "total_risk_budget_krw": 5_000.0,
        "account_equity": 1_000_000.0,
        "max_position_pct": 20.0,
    }
    # 스톱거리 1% (< 2.5%) → 명목 상한이 먼저 걸린다
    tight = solve_ladder_base(ladder_prices=[1000.0], plan_stop=990.0, **common)
    assert tight is not None and tight.binding is SizingBinding.NOTIONAL_CAP
    assert tight.base == pytest.approx(200.0)             # 200,000 / 1000
    assert tight.risk_bound_base == pytest.approx(500.0)  # 5,000 / 10 — 더 컸다
    # 스톱거리 5% (> 2.5%) → 1R 예산이 먼저 걸린다
    wide = solve_ladder_base(ladder_prices=[1000.0], plan_stop=950.0, **common)
    assert wide is not None and wide.binding is SizingBinding.RISK_BUDGET
    assert wide.base == pytest.approx(100.0)              # 5,000 / 50
    # 정확히 임계(2.5%) → 양쪽 동시
    exact = solve_ladder_base(ladder_prices=[1000.0], plan_stop=975.0, **common)
    assert exact is not None and exact.binding is SizingBinding.BOTH


def test_solve_ladder_base_is_the_planner_own_solver() -> None:
    """build_tranche_plan 의 수량 = floor(base * weight) — 산식 사본이 없음을 값으로 고정."""
    kwargs = {
        "ladder_prices": [1000.0, 950.0],
        "plan_stop": 900.0,
        "total_risk_budget_krw": 10_000.0,
        "account_equity": 1_000_000.0,
        "max_position_pct": 20.0,
        "weights": [2.0, 1.0],
    }
    solved = solve_ladder_base(**kwargs)
    plan = build_tranche_plan(
        plan_id="P", symbol="005930", created_at_utc=_NOW, first_is_immediate=False, **kwargs,
    )
    assert solved is not None and plan is not None
    assert [leg.qty for leg in plan.legs] == [
        int(solved.base * w) for w in solved.weights
    ]
    assert plan.total_risk_krw() <= 10_000.0 + 1e-9


def test_solve_ladder_base_refuses_what_the_planner_refuses() -> None:
    """거절 조건 동형(사본 아님) — 오름차순 가격·스톱 위치·마틴게일 가중 전부 None."""
    bad = [
        {"ladder_prices": [900.0, 1000.0], "plan_stop": 800.0},       # 가격 오름차순
        {"ladder_prices": [1000.0], "plan_stop": 1000.0},              # 스톱이 최저가 위
        {"ladder_prices": [1000.0, 950.0], "plan_stop": 900.0,
         "weights": [1.0, 2.0]},                                       # 마틴게일 가중
        {"ladder_prices": [], "plan_stop": 900.0},                     # leg 0개
    ]
    for kw in bad:
        assert solve_ladder_base(
            total_risk_budget_krw=10_000.0, account_equity=1_000_000.0, **kw,
        ) is None
        assert build_tranche_plan(
            plan_id="P", symbol="005930", created_at_utc=_NOW,
            total_risk_budget_krw=10_000.0, account_equity=1_000_000.0, **kw,
        ) is None


# ── 참여율 상한(2026-09-07): 사다리 총 notional 도 단일 진입과 같은 %x ADV 로 묶인다 ────────────
# 사다리는 정의상 여러 leg 의 합이라 상한이 없으면 단일 진입보다 더 큰 주문이 나간다. 단일 경로만
# clip 이 걸려 있던 것이 감사(S2)가 지목한 우회 경로다.

_PART_LADDER = {
    "plan_id": "P",
    "symbol": "005930",
    "created_at_utc": _NOW,
    "ladder_prices": [1000.0, 900.0, 800.0],
    "plan_stop": 700.0,
    "total_risk_budget_krw": 30_000.0,
    "account_equity": 100_000_000.0,
    "max_position_pct": 20.0,
    "weights": [60.0, 30.0, 10.0],
    "first_is_immediate": False,
}


def test_participation_cap_scales_every_leg_and_preserves_the_split() -> None:
    """상한이 물면 leg 을 버리는 게 아니라 **비율을 유지한 채** 전 leg 을 비례 축소한다."""
    free = build_tranche_plan(**_PART_LADDER)
    capped = build_tranche_plan(**_PART_LADDER, avg_daily_turnover_krw=1_000_000.0)
    assert free is not None and capped is not None
    assert [leg.qty for leg in free.legs] == [72, 36, 12]      # 상한 없음(구 동작)
    assert [leg.qty for leg in capped.legs] == [6, 3, 1]       # 60:30:10 비율 보존
    assert len(capped.legs) == len(free.legs)                  # leg 을 지우지 않았다
    # 총 notional 이 1% x ADV(=10,000) 아래로 들어왔다 — 상한을 몰래 넘기지 않는다.
    assert capped.total_notional_krw() <= 10_000.0 + 1e-9
    assert free.total_notional_krw() > 10_000.0
    # 불변식(내림 가격·비증가 수량·plan_stop)은 __post_init__ 가 이미 재검증했다.
    assert [leg.qty for leg in capped.legs] == sorted(
        (leg.qty for leg in capped.legs), reverse=True,
    )


def test_participation_cap_stamps_the_reason_and_the_measured_pct() -> None:
    """왜 줄었나(capped_by)·얼마나 얹혔나(participation_pct)가 계획 레코드에 남는다."""
    capped = build_tranche_plan(**_PART_LADDER, avg_daily_turnover_krw=1_000_000.0)
    assert capped is not None
    assert capped.capped_by == CAP_PARTICIPATION
    # 최종 수량 기준 = 9,500 / 1,000,000 x 100
    assert capped.participation_pct == pytest.approx(
        capped.total_notional_krw() / 1_000_000.0 * 100.0
    )
    # 왕복(원장 재기동)에서도 계보가 살아 있어야 한다.
    assert TranchePlan.from_dict(capped.to_dict()).capped_by == CAP_PARTICIPATION


def test_participation_cap_records_both_caps_when_both_bind() -> None:
    """명목 상한과 참여율이 동시에 물면 둘 다 남긴다(하나를 덮어쓰면 사후 오독)."""
    tight_equity = {**_PART_LADDER, "account_equity": 100_000.0, "max_position_pct": 20.0}
    both = build_tranche_plan(**tight_equity, avg_daily_turnover_krw=1_000_000.0)
    assert both is not None
    assert both.capped_by == "max_position+participation"


def test_missing_adv_leaves_the_ladder_unchanged_and_says_so() -> None:
    """ADV 미가용은 '상한 통과'가 아니라 '적용 못 함' — 수량 불변 + participation_pct=NaN."""
    free = build_tranche_plan(**_PART_LADDER)
    assert free is not None
    for absent in (None, float("nan"), 0.0, -1.0):
        same = build_tranche_plan(**_PART_LADDER, avg_daily_turnover_krw=absent)
        assert same is not None
        assert [leg.qty for leg in same.legs] == [leg.qty for leg in free.legs]
        assert same.capped_by is None
        assert math.isnan(same.participation_pct)


def test_participation_cap_below_one_share_is_no_plan_not_a_broken_ladder() -> None:
    """축소가 leg 을 지우면 tail 을 버리지 않고 **계획 전체 무진입**(사다리 모양을 상한이 바꾸지 않는다)."""
    assert build_tranche_plan(**_PART_LADDER, avg_daily_turnover_krw=100_000.0) is None


def test_participation_cap_does_not_refuse_a_tail_the_budget_never_funded() -> None:
    """예산이 원래 못 대던 tail(기존 drop 규약)은 참여율 탓이 아니다 — 계획은 그대로 선다."""
    thin = {**_PART_LADDER, "total_risk_budget_krw": 1_200.0}
    free = build_tranche_plan(**thin)
    assert free is not None and [leg.qty for leg in free.legs] == [2, 1]  # leg3 는 예산 미달
    # 실제 계획 notional 2,900 <= 1% x 300,000 = 3,000 → 상한 미발동(수량 동일·pct 만 기록).
    same = build_tranche_plan(**thin, avg_daily_turnover_krw=300_000.0)
    assert same is not None
    assert [leg.qty for leg in same.legs] == [2, 1]
    assert same.capped_by is None
    assert same.participation_pct == pytest.approx(0.966_666, rel=1e-4)  # 2,900/300,000
