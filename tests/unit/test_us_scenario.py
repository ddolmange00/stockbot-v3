"""US 시나리오 빌더 x 시드 레지스트리 상호작용 — DK-18 U-C(EVENT_DRIVEN 레인 신설).

좌표 산출 자체의 분기(ATR 하한·cost/R·단일 leg 강등)는 ``test_us_shadow_book.py``
(``TestScenario``/``TestPlanGates``)가 이미 전수 검증한다. 이 파일이 잠그는 것은 **레지스트리에
시드를 추가했을 때 기존 시드의 계획이 보존되는가** 하나다 — 시드 신설은 앞으로도 반복되는 작업이라
"추가했더니 기존 표본이 조용히 다른 시드로 갈아탔다"를 구조로 막아야 한다.
"""
from __future__ import annotations

from dataclasses import asdict

import pytest

from stockbot.scenario import us_scenario as us_scenario_module
from stockbot.scenario.us_scenario import (
    UsPlanGates,
    UsScenario,
    UsScenarioGap,
    UsShadowSizing,
    build_us_scenario,
    build_us_scenarios,
)
from stockbot.shared.contracts.candidate_schema import (
    CandidateItem,
    EngineFamilyScores,
    KeyLevels,
)
from stockbot.strategies import us_catalog
from stockbot.strategies.us_catalog import US_STRATEGY_SEEDS, match_seed

_NOW_ISO = "2026-09-05T14:00:00+00:00"
_DATE = "2026-09-04"
# 캡 해제 게이트 — 횡단면 경쟁(섹터 캡)을 끄고 **좌표만** 비교하기 위한 것이다.
# 캡이 켜진 경우의 거동은 아래 TestCrossSectionalCompetition 이 따로 잠근다.
_GATES_NO_CAPS = UsPlanGates(max_per_sector=0)


def _item(
    symbol: str,
    types: tuple[str, ...],
    *,
    capture: float = 60.0,
    hi: float = 61.0,
    lo: float = 55.0,
    atr: float | None = 1.2,
    sector: str | None = None,
    rank: int = 1,
) -> CandidateItem:
    """실후보 형상 fixture — 2026-09-04 US_CLOSE 의 실제 레벨 스케일(가격 60·R1 6)을 본뜬다."""
    return CandidateItem(
        symbol=symbol,
        rank=rank,
        context_score=90.0 - rank,
        intraday_potential_score=50.0,
        swing_context_score=90.0 - rank,
        candidate_types=tuple(types),
        engine_family_scores=EngineFamilyScores(),
        allowed_playbooks=(),
        key_levels=KeyLevels(prior_high=hi, prior_low=lo),
        activation_required=(),
        risk_flags=(),
        engine_votes=(),
        capture_price=capture,
        atr_at_scan=atr,
        sector=sector,
    )


def _seeds_without(strategy_id: str) -> tuple:
    return tuple(s for s in US_STRATEGY_SEEDS if s.strategy_id != strategy_id)


class TestSeedAdditionPreservesIncumbentPlans:
    def test_s02_rows_match_field_for_field_across_the_registry_mutation(self, monkeypatch):
        """S05 등록 **전/후** 로 S02 후보의 계획이 전 필드 동일한가(byte-identical 락).

        같은 후보를 두 레지스트리(현행 / S05 제거)로 각각 계획하고 ``asdict`` 로 통째 비교한다.
        시드가 레지스트리 **뒤**에 붙는 한 ``match_seed`` 의 첫-매칭이 안 바뀌므로 동일해야 한다.
        """
        items = [
            _item("AAA", ("SWING_TREND",), rank=1),
            _item("BBB", ("SWING_BREAKOUT", "EVENT_DRIVEN"), rank=2),
            _item("CCC", ("SWING_TREND", "EVENT_DRIVEN"), rank=3),
        ]

        def _plan_all() -> dict[str, dict]:
            out: dict[str, dict] = {}
            for item in items:
                seed = match_seed(item.candidate_types)
                assert seed is not None
                built = build_us_scenario(
                    item, seed=seed, sizing=UsShadowSizing(), trading_date=_DATE,
                    now_iso=_NOW_ISO, gates=_GATES_NO_CAPS,
                )
                assert isinstance(built, UsScenario), built
                out[item.symbol] = asdict(built)
            return out

        after = _plan_all()
        assert {row["strategy_id"] for row in after.values()} == {"US-S02_52W_HIGH_PULLBACK"}

        monkeypatch.setattr(
            us_catalog, "US_STRATEGY_SEEDS", _seeds_without("US-S05_EVENT_CONTINUATION"),
        )
        before = _plan_all()
        assert before == after

    def test_full_scenario_set_is_unchanged_for_swing_only_candidates(self, monkeypatch):
        """횡단면 함수 수준에서도 동일 — 겹친 후보가 S05 로 새지 않는다."""
        items = [
            _item("AAA", ("SWING_TREND",), rank=1),
            _item("BBB", ("SWING_BREAKOUT", "EVENT_DRIVEN"), rank=2),
        ]
        kwargs = {
            "sizing": UsShadowSizing(), "trading_date": _DATE, "now_iso": _NOW_ISO,
            "max_scenarios": 10, "gates": _GATES_NO_CAPS,
        }
        after, after_gaps = build_us_scenarios(items, **kwargs)
        monkeypatch.setattr(
            us_catalog, "US_STRATEGY_SEEDS", _seeds_without("US-S05_EVENT_CONTINUATION"),
        )
        before, before_gaps = build_us_scenarios(items, **kwargs)
        assert [asdict(s) for s in before] == [asdict(s) for s in after]
        assert before_gaps == after_gaps == []

    def test_putting_s05_first_would_steal_overlapping_candidates(self, monkeypatch):
        """왜 순서가 계약인지의 반증 — 앞에 끼우면 겹친 후보가 실제로 갈아탄다.

        이 테스트가 green 인 동안에만 위 byte-identical 락이 의미를 갖는다(락이 "어차피 안 바뀜"
        이 아니라 "배치 덕분에 안 바뀜"임을 증명한다).
        """
        s05 = next(s for s in US_STRATEGY_SEEDS if s.strategy_id == "US-S05_EVENT_CONTINUATION")
        monkeypatch.setattr(
            us_catalog, "US_STRATEGY_SEEDS",
            (s05, *_seeds_without("US-S05_EVENT_CONTINUATION")),
        )
        stolen = match_seed(["SWING_TREND", "EVENT_DRIVEN"])
        assert stolen is not None and stolen.strategy_id == "US-S05_EVENT_CONTINUATION"


class TestEventDrivenLaneNowProducesPlans:
    def test_pure_event_driven_candidate_no_longer_falls_into_no_seed_match(self):
        """신설 전 이 후보의 유일한 결말은 ``no_seed_match`` gap 이었다(실측 41건 · 9/1~9/4)."""
        item = _item("EVT", ("EVENT_DRIVEN",))
        scenarios, gaps = build_us_scenarios(
            [item], sizing=UsShadowSizing(), trading_date=_DATE, now_iso=_NOW_ISO,
            max_scenarios=10, gates=_GATES_NO_CAPS,
        )
        assert [g.reason for g in gaps] == []
        assert len(scenarios) == 1
        plan = scenarios[0]
        assert plan.strategy_id == "US-S05_EVENT_CONTINUATION"
        assert plan.playbook == "EVENT_CONTINUATION"
        assert plan.time_stop_sessions == 4
        assert plan.entry_archetype == "pullback"
        assert plan.wait_policy == "OFF"

    def test_no_seed_match_still_fires_for_a_genuinely_unmatched_type(self):
        """레인 해소가 "무매칭 사유를 없앤 것"은 아니다 — 미등록 타입은 여전히 gap 이다."""
        item = _item("UNK", ("SWING_PULLBACK",))
        scenarios, gaps = build_us_scenarios(
            [item], sizing=UsShadowSizing(), trading_date=_DATE, now_iso=_NOW_ISO,
            max_scenarios=10, gates=_GATES_NO_CAPS,
        )
        assert scenarios == []
        assert [g.reason for g in gaps] == ["no_seed_match"]

    def test_geometry_derives_from_the_seed_declaration(self):
        """좌표가 시드 선언(0.15 / 0.5 / 0.3 · prior_low 앵커)에서 나오는지 산술로 확인."""
        item = _item("EVT", ("EVENT_DRIVEN",), capture=60.0, hi=61.0, lo=55.0, atr=1.2)
        seed = match_seed(item.candidate_types)
        plan = build_us_scenario(
            item, seed=seed, sizing=UsShadowSizing(), trading_date=_DATE,
            now_iso=_NOW_ISO, gates=_GATES_NO_CAPS,
        )
        assert isinstance(plan, UsScenario), plan
        r1 = 61.0 - 55.0
        assert plan.plan.legs[0].trigger_price == pytest.approx(60.0 - 0.15 * r1, abs=0.01)
        assert plan.plan.legs[1].trigger_price == pytest.approx(
            60.0 - 0.15 * r1 - 0.5 * r1, abs=0.01,
        )
        # 스톱 앵커는 prior_low(구조 하단) — S01 의 prior_high(갭 하단)가 아니다.
        assert plan.plan.plan_stop == pytest.approx(55.0 - 0.3 * r1, abs=0.01)
        # 목표 = leg1 + 2.0R.
        entry, stop = plan.plan.legs[0].trigger_price, plan.plan.plan_stop
        assert plan.target == pytest.approx(entry + 2.0 * (entry - stop), abs=0.01)

    def test_stop_is_a_noise_buffer_so_the_atr_floor_stays_available(self):
        """``stop_is_thesis_invalidation=False`` 의 실효 — 좁은 R1 에서 ATR 하한이 스톱을 넓힌다.

        S01(갭 시드)이었다면 같은 입력에서 하한 적용 자체가 금지된다.
        """
        item = _item("EVT", ("EVENT_DRIVEN",), capture=60.0, hi=60.2, lo=59.8, atr=2.0)
        seed = match_seed(item.candidate_types)
        plan = build_us_scenario(
            item, seed=seed, sizing=UsShadowSizing(), trading_date=_DATE,
            now_iso=_NOW_ISO, gates=_GATES_NO_CAPS,
        )
        assert isinstance(plan, UsScenario), plan
        assert us_scenario_module.PROV_STOP_WIDENED_TO_ATR_FLOOR in plan.provenance

    def test_declared_invalidation_gap_is_carried_into_the_plan(self):
        """센서 없는 무효화 축은 계획 원장에 미지원으로 실린다(침묵 누락 금지)."""
        item = _item("EVT", ("EVENT_DRIVEN",))
        seed = match_seed(item.candidate_types)
        plan = build_us_scenario(
            item, seed=seed, sizing=UsShadowSizing(), trading_date=_DATE,
            now_iso=_NOW_ISO, gates=_GATES_NO_CAPS,
        )
        assert isinstance(plan, UsScenario), plan
        assert plan.invalidation_token is None
        assert plan.invalidation_level is None
        assert plan.invalidation_unsupported == ("volume_surge_collapse",)


class TestCrossSectionalCompetition:
    """좌표는 보존돼도 **슬롯**은 경쟁이다 — 이 사실을 숨기지 않고 테스트로 못 박는다."""

    def test_a_higher_ranked_event_plan_can_take_the_last_sector_slot(self):
        """실측 재현(2026-09-04 US_CLOSE): S05(TARS · Health Care)가 랭크 우위로 섹터 슬롯을 먹고
        랭크가 낮은 S02(TYRA · 같은 섹터)가 ``sector_cap`` 으로 밀렸다. cap=2 를 1 로 줄여 같은
        구조를 최소 fixture 로 재현한다 — "계획 좌표 불변"과 "계획 집합 불변"은 다른 주장이다.
        """
        items = [
            _item("EVT", ("EVENT_DRIVEN",), sector="Health Care", rank=1),
            _item("SWG", ("SWING_TREND",), sector="Health Care", rank=2),
        ]
        scenarios, gaps = build_us_scenarios(
            items, sizing=UsShadowSizing(), trading_date=_DATE, now_iso=_NOW_ISO,
            max_scenarios=10, gates=UsPlanGates(max_per_sector=1),
        )
        assert [s.symbol for s in scenarios] == ["EVT"]
        assert [(g.symbol, g.reason) for g in gaps] == [("SWG", "sector_cap")]

    def test_without_the_sector_cap_both_plans_survive(self):
        """캡이 없으면 신설 시드는 기존 계획을 전혀 밀어내지 않는다(경쟁의 원인 = 캡)."""
        items = [
            _item("EVT", ("EVENT_DRIVEN",), sector="Health Care", rank=1),
            _item("SWG", ("SWING_TREND",), sector="Health Care", rank=2),
        ]
        scenarios, gaps = build_us_scenarios(
            items, sizing=UsShadowSizing(), trading_date=_DATE, now_iso=_NOW_ISO,
            max_scenarios=10, gates=_GATES_NO_CAPS,
        )
        assert sorted(s.symbol for s in scenarios) == ["EVT", "SWG"]
        assert gaps == []

    def test_max_scenarios_cut_is_reported_as_its_own_reason(self):
        """계획 상한이 바인딩하면 사유가 ``max_scenarios_cut`` 으로 분리 계상된다(침묵 드롭 아님)."""
        items = [
            _item("A", ("SWING_TREND",), rank=1),
            _item("B", ("EVENT_DRIVEN",), rank=2),
        ]
        scenarios, gaps = build_us_scenarios(
            items, sizing=UsShadowSizing(), trading_date=_DATE, now_iso=_NOW_ISO,
            max_scenarios=1, gates=_GATES_NO_CAPS,
        )
        assert [s.symbol for s in scenarios] == ["A"]
        assert [(g.symbol, g.reason) for g in gaps] == [("B", "max_scenarios_cut")]
        assert isinstance(gaps[0], UsScenarioGap)
