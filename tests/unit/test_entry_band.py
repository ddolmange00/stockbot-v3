"""EB-1: EntryBand 스키마 + worst-case 1R + 구 entry1-only 호환."""
from __future__ import annotations

import pytest

from stockbot.entry.entry_band import (
    EntryBand,
    EntryBandError,
    point_band,
    resolve_leg_band,
    size_bands_worst_case_1r,
)
from stockbot.scenario.scenario_intake import candidate_to_scenario, scenarios_from_candidates
from stockbot.scenario.scenario_queue import Archetype, ScenarioRecord, ScenarioRecordError
from stockbot.shared.contracts.candidate_schema import (
    CandidateItem,
    EngineFamilyScores,
    KeyLevels,
)
from stockbot.surface.surface_export import _scenario_view

_PULLBACK_PB = "INTRADAY_PULLBACK_RETEST"


def _view(symbol: str = "005930") -> CandidateItem:
    return CandidateItem(
        symbol=symbol, rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=60.0, candidate_types=("INTRADAY_MOMENTUM",),
        engine_family_scores=EngineFamilyScores(), allowed_playbooks=(),
        key_levels=KeyLevels(), activation_required=(), risk_flags=(), engine_votes=(),
    )


def _cand(
    symbol="A",
    *,
    entry=100.0,
    stop=90.0,
    ladder_leg2=None,
    playbooks=(_PULLBACK_PB,),
):
    return CandidateItem(
        symbol=symbol, rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=80.0, candidate_types=("INTRADAY_MOMENTUM",),
        engine_family_scores=EngineFamilyScores(), allowed_playbooks=tuple(playbooks),
        key_levels=KeyLevels(support=90.0), activation_required=(), risk_flags=(),
        engine_votes=(), style="DAY", scenario_entry=entry, scenario_stop=stop,
        scenario_target=130.0, ladder_leg2=ladder_leg2, scan_strategy="SCREENER_X",
        entry_strategy="PULLBACK_WAIT",
    )


# ── EntryBand 불변식 ──────────────────────────────────────────────────────────
def test_point_band_best_eq_worst():
    b = point_band(1, 100.0)
    assert b.best == b.worst == 100.0
    assert b.is_point()


def test_band_best_must_not_exceed_worst():
    with pytest.raises(EntryBandError, match="best <= worst"):
        EntryBand(leg_id=1, best=105.0, worst=100.0)


def test_resolve_leg_band_none_best_is_point():
    b = resolve_leg_band(leg_id=1, worst=100.0, best=None)
    assert b.best == 100.0 and b.worst == 100.0


def test_size_bands_worst_case_1r_uses_worst_not_best():
    """사이징 entry_ref = worst(마지노선). best 는 무시(EB-5 가 유리 체결 리스케일)."""
    # best 훨씬 낮아도 worst 로 risk 계산.
    bands = [
        EntryBand(leg_id=1, best=90.0, worst=100.0, weight=1.0),
        EntryBand(leg_id=2, best=85.0, worst=95.0, weight=1.0),
    ]
    plan = size_bands_worst_case_1r(
        bands,
        plan_stop=80.0,
        risk_budget_krw=10_000.0,
        account_equity=10_000_000.0,
    )
    assert plan is not None
    assert plan.legs[0].trigger_price == 100.0
    assert plan.legs[1].trigger_price == 95.0
    assert plan.total_risk_krw() <= 10_000.0 + 1e-6
    # anti-martingale
    assert plan.legs[0].qty >= plan.legs[1].qty


def test_size_bands_infeasible_returns_none():
    bands = [point_band(1, 100_000.0)]
    # 1주 risk = 100000-1 = ~99999 > budget 100
    assert size_bands_worst_case_1r(
        bands, plan_stop=1.0, risk_budget_krw=100.0, account_equity=1_000.0,
    ) is None


# ── ScenarioRecord 구파일 호환 ────────────────────────────────────────────────
def test_legacy_dict_without_band_fields_loads_as_point():
    """구 스냅샷 entry1 only → best=None → leg1_band 점 구간."""
    d = {
        "symbol": "005930",
        "playbook": "INTRADAY_PULLBACK_RETEST",
        "archetype": "pullback",
        "entry1": 100.0,
        "stop": 90.0,
        "candidate_view": _view().to_dict(),
        "entry2": 95.0,
        "state": "WATCH",
    }
    rec = ScenarioRecord.from_dict(d)
    assert rec.entry1_best is None
    assert rec.entry2_best is None
    assert rec.plan_qty_leg1 is None
    b1 = rec.leg1_band()
    assert b1.best == b1.worst == 100.0
    b2 = rec.leg2_band()
    assert b2 is not None and b2.best == b2.worst == 95.0


def test_roundtrip_preserves_band_and_plan_qty():
    rec = ScenarioRecord(
        symbol="005930", playbook="INTRADAY_PULLBACK_RETEST",
        archetype=Archetype.PULLBACK,
        entry1=100.0, stop=90.0, candidate_view=_view(),
        entry2=95.0, entry1_best=98.0, entry2_best=93.0,
        plan_qty_leg1=10, plan_qty_leg2=8, plan_risk_krw=1500.0,
    )
    back = ScenarioRecord.from_dict(rec.to_dict())
    assert back.entry1_best == 98.0
    assert back.entry2_best == 93.0
    assert back.plan_qty_leg1 == 10
    assert back.plan_qty_leg2 == 8
    assert back.plan_risk_krw == 1500.0


def test_entry1_best_above_entry1_rejected():
    with pytest.raises(ScenarioRecordError, match="entry1_best"):
        ScenarioRecord(
            symbol="005930", playbook="INTRADAY_PULLBACK_RETEST",
            archetype=Archetype.PULLBACK,
            entry1=100.0, stop=90.0, candidate_view=_view(),
            entry1_best=105.0,
        )


def test_surface_export_shows_band_fields():
    rec = ScenarioRecord(
        symbol="005930", playbook="INTRADAY_PULLBACK_RETEST",
        archetype=Archetype.PULLBACK,
        entry1=100.0, stop=90.0, candidate_view=_view(),
        entry2=95.0, entry1_best=98.0, entry2_best=93.0,
        plan_qty_leg1=5, plan_risk_krw=500.0,
        scenario_id="s1",
    )
    # f20578d: _scenario_view 가 심볼→라이브가 marks 를 필수 인자로 받음(current_price 원천).
    # 이 테스트는 밴드 필드만 검증 → 빈 marks(current_price=None)로 호출.
    view = _scenario_view(rec, {})
    assert view["entry1_best"] == 98.0
    assert view["entry1_worst"] == 100.0
    assert view["entry2_best"] == 93.0
    assert view["entry2_worst"] == 95.0
    assert view["plan_qty_leg1"] == 5
    assert view["plan_risk_krw"] == 500.0


def test_surface_export_requires_plan_sizing_fields():
    """ScenarioRecord 계약이 깨지면 plan_*를 None으로 조용히 삼키지 않고 fail-loud한다."""
    rec = ScenarioRecord(
        symbol="005930", playbook="INTRADAY_PULLBACK_RETEST",
        archetype=Archetype.PULLBACK,
        entry1=100.0, stop=90.0, candidate_view=_view(), scenario_id="s1",
    )

    class _LegacyWithoutPlanFields:
        def __getattr__(self, name):
            if name in {"plan_qty_leg1", "plan_qty_leg2", "plan_risk_krw"}:
                raise AttributeError(name)
            return getattr(rec, name)

    with pytest.raises(AttributeError, match="plan_qty_leg1"):
        _scenario_view(_LegacyWithoutPlanFields(), {})


def test_surface_export_legacy_point_band():
    """구 레코드 best 부재 → 표시는 점 구간(best=worst=entry1)."""
    rec = ScenarioRecord(
        symbol="005930", playbook="INTRADAY_PULLBACK_RETEST",
        archetype=Archetype.PULLBACK,
        entry1=100.0, stop=90.0, candidate_view=_view(),
    )
    # f20578d: marks 필수 인자(위 참조) — 밴드 필드만 검증하므로 빈 marks.
    view = _scenario_view(rec, {})
    assert view["entry1_best"] == 100.0
    assert view["entry1_worst"] == 100.0
    assert view["entry2_best"] is None


# ── intake ───────────────────────────────────────────────────────────────────
def test_intake_stamps_point_bands_without_budget():
    rec = candidate_to_scenario(_cand())
    assert rec is not None
    assert rec.entry1_best == rec.entry1 == 100.0
    assert rec.entry2_best == rec.entry2  # 동적 leg2
    assert rec.plan_qty_leg1 is None
    assert rec.plan_risk_krw is None


def test_intake_worst_case_1r_stamps_qty_when_budget_given():
    rec = candidate_to_scenario(
        _cand(entry=100.0, stop=90.0, ladder_leg2=95.0),
        risk_budget_krw=50_000.0,
        account_equity=10_000_000.0,
    )
    assert rec is not None
    assert rec.plan_qty_leg1 is not None and rec.plan_qty_leg1 >= 1
    assert rec.plan_risk_krw is not None and rec.plan_risk_krw > 0
    # worst-case: risk uses entry1/entry2 not best
    assert rec.plan_risk_krw <= 50_000.0 + 1e-6


def test_intake_risk_budget_infeasible_skips():
    rec = candidate_to_scenario(
        _cand(entry=100_000.0, stop=1.0),
        risk_budget_krw=10.0,
        account_equity=100.0,
    )
    assert rec is None
    # batch skip reason 집계
    out = scenarios_from_candidates(
        [_cand(entry=100_000.0, stop=1.0)],
        risk_budget_krw=10.0,
        account_equity=100.0,
    )
    assert out == []
