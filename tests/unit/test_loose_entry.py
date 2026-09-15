"""LooseEntry 결정(순수 함수) 단위 테스트 — 진입모드 매트릭스 전 분기 + params 검증 + env 로더."""
from __future__ import annotations

import math
from datetime import UTC, datetime

import pytest

from stockbot.entry.entry_decider import TriggerIntent
from stockbot.entry.loose_entry import (
    ApproachSide,
    EntryGeometry,
    LooseEntryParams,
    apply_loose_entry,
    band_pct_map,
    build_entry_geometry,
    build_loose_tranche_plan,
    decide_loose_entry,
    load_loose_entry_params,
)
from stockbot.entry.watch.models import Archetype, WatchResult

_BANDS = {Archetype.BREAKOUT: 3.0, Archetype.RECLAIM: 1.5, Archetype.PULLBACK: 1.0}

_PARAMS = LooseEntryParams()


def _geom(anchor=100.0, side=ApproachSide.BELOW, band_pct=3.0):
    return EntryGeometry(anchor=anchor, approach_side=side, band_pct=band_pct)


def _decide(**over):
    """기본 = 돌파 기하(anchor 위 100, 현재가 99 = 아래 1%, 밴드 3%)."""
    geom_kw = {k: over.pop(k) for k in ("anchor", "side", "band_pct") if k in over}
    base = {
        "grade": "A",
        "extension_input": 1,
        "price": 99.0,
        "geometry": _geom(**geom_kw),
        "params": _PARAMS,
    }
    base.update(over)
    return decide_loose_entry(**base)


# ---------------------------------------------------------------- params 검증
def test_default_params_are_always_active_without_on_off_field():
    d = LooseEntryParams()
    assert not hasattr(d, "enabled")
    assert d.eligible_grades == frozenset({"A", "B"})
    assert abs(d.first_tranche_fraction - 1.0 / 3.0) < 1e-9


@pytest.mark.parametrize("frac", [0.0, -0.1, 0.2, 1.5, math.nan, math.inf])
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


def test_extended_excluded():
    """과열(extension penalty=-1)이면 추격 금지 → 눌림 대기."""
    d = _decide(extension_input=-1)
    assert d.loose is False
    assert d.reason == "extended"


def test_neutral_extension_still_loose():
    """extension 0(중립)은 과열 아님 → loose 유지."""
    assert _decide(extension_input=0).loose is True


def test_already_crossed_anchor_excluded():
    """BELOW 기하: 현재가가 anchor 이상이면 이미 돌파 → 기존 IMMEDIATE/QUEUE 경로 소관."""
    d = _decide(price=100.0)
    assert d.loose is False
    assert d.reason == "already_crossed_anchor"
    assert _decide(price=101.0).reason == "already_crossed_anchor"


def test_outside_proximity_band_excluded():
    """anchor 에서 밴드보다 멀면 임박 아님 → 대기."""
    d = _decide(price=96.0)  # 4% 아래 > 3% 밴드
    assert d.loose is False
    assert d.reason == "outside_proximity_band"


def test_proximity_band_boundary_inclusive():
    """정확히 밴드 경계(anchor -3%)는 포함(<=), 그 밖은 제외."""
    band_lo = 100.0 * (1.0 - 3.0 / 100.0)  # 97.0
    assert _decide(price=band_lo).loose is True
    assert _decide(price=band_lo - 0.01).loose is False


@pytest.mark.parametrize("price,anchor", [(math.nan, 100.0), (99.0, math.inf), (0.0, 100.0), (99.0, 0.0)])
def test_non_finite_levels_fail_safe(price, anchor):
    d = _decide(price=price, anchor=anchor)
    assert d.loose is False
    assert d.reason == "non_finite_levels"


# ---------------------------------------------------------------- env 로더
class _StubSettings:
    def __init__(self, d):
        self._d = d

    def get_bool(self, k, default=False):
        return self._d.get(k, default)

    def get(self, k, default=None):
        return self._d.get(k, default)

    def get_float(self, k, default):
        return self._d.get(k, default)


def test_load_params_defaults():
    p = load_loose_entry_params(_StubSettings({}))
    assert not hasattr(p, "enabled")
    assert abs(p.first_tranche_fraction - 1.0 / 3.0) < 1e-9
    assert p.proximity_band_pct == 3.0


def test_load_params_env_override():
    p = load_loose_entry_params(_StubSettings({
        "LOOSE_ENTRY_FIRST_TRANCHE_FRACTION": 0.5,
        "LOOSE_ENTRY_PROXIMITY_PCT": 2.0,
        "LOOSE_ENTRY_ELIGIBLE_GRADES": "A,C",
    }))
    assert p.first_tranche_fraction == 0.5
    assert p.proximity_band_pct == 2.0
    assert p.eligible_grades == frozenset({"A", "C"})


def test_apply_loose_entry_upgrades_watch_and_preserves_other_verdicts():
    watch = WatchResult(
        intent=TriggerIntent.WATCH,
        limit_price=None,
        archetype=Archetype.BREAKOUT,
        trigger_ref=100.0,
        ref_source="resistance",
    )
    upgraded, decision = apply_loose_entry(
        watch,
        grade="A",
        extension_input=1,
        price=99.0,
        has_ladder_structure=True,
        band_pct_by_archetype=_BANDS,
        params=LooseEntryParams(),
    )
    assert upgraded.intent is TriggerIntent.IMMEDIATE
    assert upgraded.limit_price is None
    assert decision.loose is True
    assert decision.tranche_fraction == pytest.approx(1.0 / 3.0)

    immediate = WatchResult(
        intent=TriggerIntent.IMMEDIATE,
        limit_price=None,
        archetype=Archetype.BREAKOUT,
        trigger_ref=100.0,
        ref_source="resistance",
    )
    unchanged, not_loose = apply_loose_entry(
        immediate,
        grade="A",
        extension_input=1,
        price=99.0,
        has_ladder_structure=True,
        band_pct_by_archetype=_BANDS,
        params=LooseEntryParams(),
    )
    assert unchanged is immediate
    assert not_loose.reason == "not_waiting_intent:immediate"


def test_loose_tranche_plan_routes_remainder_and_caps_whole_campaign_at_original_one_r():
    plan = build_loose_tranche_plan(
        plan_id="run:005930:loose",
        symbol="005930",
        entry_price=72_600.0,
        plan_stop=70_600.0,
        planned_qty=27,
        tranche_fraction=1.0 / 3.0,
        structures_below=(71_800.0, 71_200.0),
        account_equity=10_000_000.0,
        max_position_pct=20.0,
        created_at=datetime(2026, 7, 21, tzinfo=UTC),
    )
    assert plan is not None
    assert [leg.qty for leg in plan.legs] == [9, 9, 9]
    assert plan.total_qty() == 27
    assert plan.total_risk_krw() <= 27 * (72_600.0 - 70_600.0)


def test_loose_tranche_plan_refuses_orphan_first_leg_without_planned_structures():
    assert build_loose_tranche_plan(
        plan_id="run:005930:loose",
        symbol="005930",
        entry_price=72_600.0,
        plan_stop=70_600.0,
        planned_qty=27,
        tranche_fraction=1.0 / 3.0,
        structures_below=(70_000.0,),
        account_equity=10_000_000.0,
        max_position_pct=20.0,
        created_at=datetime(2026, 7, 21, tzinfo=UTC),
    ) is None


# --------------------------------------------------------------------------- #
# S2-1 회귀 락 (safety-audit 2026-07-21): archetype 축을 반드시 함께 요구한다


# --------------------------------------------------------------------------- #
# SH-3.0e 진입 기하 통일 — archetype 하드코딩 제거 후의 불변식 (owner 2026-07-21)
# --------------------------------------------------------------------------- #

def test_pullback_below_support_is_never_loose():
    """**낙하칼 방지 — 이 설계의 급소.**

    눌림의 anchor 는 지지다. 현재가가 그 아래면 논지가 깨진 것이므로 절대 승격하지 않는다.
    돌파와 같은 `WATCH` 상태여도 의미가 정반대라는 것이 archetype 별 기하의 실체다
    (돌파: price<anchor = 아직 안 뚫림·논지 유효 / 눌림: price<anchor = 지지 이탈·논지 훼손).
    배제 사유가 범주명(archetype_not_breakout)이 아니라 **사실**로 나와야 한다.
    """
    d = _decide(price=99.0, anchor=100.0, side=ApproachSide.ABOVE, band_pct=1.0)
    assert d.loose is False
    assert d.reason == "thesis_invalidated_below_anchor"


def test_pullback_above_support_within_band_is_loose():
    """눌림 포함(owner 지시): 지지 위 밴드 안이면 정확한 터치를 기다리지 않고 1/3 즉시 진입."""
    d = _decide(price=100.5, anchor=100.0, side=ApproachSide.ABOVE, band_pct=1.0)
    assert d.loose is True
    assert d.reason == "loose_immediate"


def test_pullback_far_above_support_excluded():
    """지지에서 밴드보다 멀면(아직 눌림이 오지 않음) 대기 — 추격 금지."""
    d = _decide(price=102.0, anchor=100.0, side=ApproachSide.ABOVE, band_pct=1.0)
    assert d.loose is False
    assert d.reason == "outside_proximity_band"


def test_band_comes_from_watcher_params_not_loose_constants():
    """밴드 권위는 WatcherParams 단일 소스 — loose 가 자체 상수를 만들면 watcher 기하·스케줄러
    proximity 와 발산한다. archetype 별로 서로 다른 밴드가 그대로 전달돼야 한다."""

    class _WP:
        chase_cap_pct = 3.0
        reclaim_chase_cap_pct = 1.5
        pullback_band_pct = 1.0

    m = band_pct_map(_WP())
    assert m[Archetype.BREAKOUT] == 3.0
    assert m[Archetype.RECLAIM] == 1.5      # 리클레임은 더 얇은 밴드(덜 공격적 선취)
    assert m[Archetype.PULLBACK] == 1.0
    assert set(m) == set(Archetype), "archetype 이 추가되면 밴드 맵도 함께 정의돼야 한다"


@pytest.mark.parametrize("archetype", list(Archetype))
def test_every_archetype_has_geometry(archetype):
    """**하드코딩 금지 집행**: 모든 archetype 이 기하를 갖는다. 새 archetype 을 추가하고
    기하를 빼먹으면 조용히 loose 대상에서 빠지는 게 아니라 이 테스트가 깨진다."""
    watch = WatchResult(
        intent=TriggerIntent.WATCH, limit_price=None, archetype=archetype,
        trigger_ref=100.0, ref_source="x",
    )
    geom = build_entry_geometry(watch, _BANDS)
    assert geom is not None, f"{archetype} 의 진입 기하가 정의되지 않음"
    assert geom.anchor == 100.0 and geom.band_pct > 0


@pytest.mark.parametrize("intent", [TriggerIntent.WATCH, TriggerIntent.QUEUE, TriggerIntent.PULLBACK_LIMIT])
def test_all_waiting_intents_are_upgradable(intent):
    """대기 계열 3종 전부 승격 대상 — 눌림이 놓치던 자리가 PULLBACK_LIMIT 이다
    (지정가가 안 채워져 진입 0이 되던 경로)."""
    watch = WatchResult(
        intent=intent, limit_price=100.0 if intent is not TriggerIntent.WATCH else None,
        archetype=Archetype.PULLBACK, trigger_ref=100.0, ref_source="support",
    )
    out, d = apply_loose_entry(
        watch, grade="A", extension_input=1, price=100.5,
        has_ladder_structure=True, band_pct_by_archetype=_BANDS, params=LooseEntryParams(),
    )
    assert d.loose is True
    assert out.intent is TriggerIntent.IMMEDIATE
    assert out.limit_price is None


def test_loose_is_strictly_additive_never_removes_an_entry():
    """**순수 가산 불변식 — 2026-07-21 실측 회귀의 락.**

    loose 는 진입을 추가할 수는 있어도 원래 되던 진입을 없애면 안 된다. 2·3차를 걸 구조가 없으면
    승격 자체를 하지 않는다 — 승격해놓고 하류 사다리 조립에 실패하면 그 후보는 미진입으로 끝나고
    기존 PULLBACK_LIMIT 지정가 경로가 통째로 사라진다(실측: 눌림 진입 6건이 no_submit 으로 소멸).

    전형 형태 = SWING_PULLBACK_BUY(stop_source="support"): 손절이 곧 지지라 지지 아래에 rung 이
    없다 → 지지에 지정가를 거는 기존 경로가 정답이다.
    """
    watch = WatchResult(
        intent=TriggerIntent.PULLBACK_LIMIT, limit_price=72000.0,
        archetype=Archetype.PULLBACK, trigger_ref=72000.0, ref_source="support",
    )
    out, d = apply_loose_entry(
        watch, grade="A", extension_input=1, price=72360.0,
        has_ladder_structure=False,           # 지지 아래 구조 없음
        band_pct_by_archetype=_BANDS, params=LooseEntryParams(),
    )
    assert d.loose is False
    assert d.reason == "no_ladder_structure"
    assert out is watch, "기존 지정가 진입 경로가 보존돼야 한다"


def test_single_leg_plan_is_reachable():
    """safety-audit S3-2: 길이 검사가 append 뒤에 있어 단일 leg 계획이 구조적으로 불가능했다
    (1주 사이징에서 전량 no_submit). 검사를 앞으로 옮겨 도달 가능해야 한다."""
    plan = build_loose_tranche_plan(
        plan_id="p", symbol="000660",
        entry_price=10000.0, plan_stop=9000.0,
        planned_qty=1, tranche_fraction=1.0,
        structures_below=[9800.0, 9500.0],
        account_equity=10_000_000.0, max_position_pct=100.0,
        created_at=datetime(2026, 7, 21, tzinfo=UTC),
    )
    assert plan is not None, "단일 leg 계획이 여전히 도달 불가"
    assert len(plan.legs) == 1 and plan.legs[0].qty == 1


# ── STR-11: loose 사다리 조립 실패 시 shadow/live 파리티(PULLBACK_LIMIT 복원) ─────────────


def _pre_loose(intent: TriggerIntent, limit_price: float | None) -> WatchResult:
    return WatchResult(
        intent=intent,
        limit_price=limit_price,
        archetype=Archetype.PULLBACK,
        trigger_ref=100.0,
        ref_source="support",
    )


def test_live_restores_the_original_pullback_limit_when_the_ladder_fails():
    """shadow 는 loose 진입이 성립하지 않으면 원 지정가로 ``consider_entry`` 를 다시 부른다
    (``observe_loop`` original_trigger_intent 분기). live 도 같은 자리를 복원해야 한다 —
    `STRATEGY.md` §5-2 "자리 안 오면 사다리 대기"."""
    from stockbot.app.runtime.order_loop import _loose_restore_limit_px

    # KR 호가단위 내림 정렬(진입 경로와 같은 방향) — 71_234 → 71_200(100원 틱)
    assert _loose_restore_limit_px(_pre_loose(TriggerIntent.PULLBACK_LIMIT, 71_234.0)) == 71_200.0


def test_live_does_not_invent_a_limit_when_the_original_route_was_immediate():
    """원 라우트가 IMMEDIATE(돌파)면 되돌릴 '자리'가 없다 — 없는 지정가를 만들지 않는다."""
    from stockbot.app.runtime.order_loop import _loose_restore_limit_px

    assert _loose_restore_limit_px(_pre_loose(TriggerIntent.IMMEDIATE, None)) is None
    assert _loose_restore_limit_px(_pre_loose(TriggerIntent.WATCH, 71_000.0)) is None


@pytest.mark.parametrize("bad", [None, 0.0, -1.0, float("nan"), float("inf")])
def test_live_restore_refuses_a_broken_limit_price(bad):
    from stockbot.app.runtime.order_loop import _loose_restore_limit_px

    assert _loose_restore_limit_px(_pre_loose(TriggerIntent.PULLBACK_LIMIT, bad)) is None
