"""US scenario plans: catalog match, scenario geometry, plan gates (cost-R, sector cap, ATR floor) and the fill-time ATR floor (offline, no orders)."""
from __future__ import annotations

import math
from typing import ClassVar

import pytest

from stockbot.markets.us.us_cost_model import UsCostModel
from stockbot.markets.us.us_tick import us_tick_size
from stockbot.scenario.us_scenario import (
    PROV_SECTOR_UNKNOWN_CAP_NOT_APPLIED,
    PROV_STOP_WIDENED_TO_ATR_FLOOR,
    US_PLAN_GATES_OFF,
    UsPlanGates,
    UsScenario,
    UsScenarioGap,
    UsShadowSizing,
    build_us_scenario,
    build_us_scenarios,
    fill_breaches_stop_atr_floor,
    plan_cost_r,
    realized_cost_r,
    realized_stop_atr,
)
from stockbot.shared.contracts.candidate_schema import (
    CandidateItem,
    EngineFamilyScores,
    KeyLevels,
)
from stockbot.strategies.us_catalog import US_STRATEGY_SEEDS, match_seed

# ── USD/KRW seam: 단위 테스트에 네트워크 0 ────────────────────────────────────
# 단일 장부 NAV(S2-B ②)는 실 판독기가 Yahoo ``KRW=X`` 를 때린다(SSOT = night_market). 러너를 태우는 테스트가
# 그것을 그대로 부르면 네트워크 의존·지연·플래키가 생기므로 모듈 기본 판독기를 고정값으로
# 바꾼다. 환율 3상(정상·부재·낡음) 분기는 ``fx_quote`` 인자를 **명시 주입**해 검증한다
# (인자가 이 기본값을 이긴다).
_TEST_USDKRW = (1350.0, "2026-07-10T18:00:00+00:00")


@pytest.fixture(autouse=True)
def _pin_usdkrw(monkeypatch):
    from stockbot.app import us_shadow_runner as _usr

    monkeypatch.setattr(_usr, "usdkrw_quote", lambda _now: _TEST_USDKRW)


_NOW_ISO = "2026-07-13T14:00:00+00:00"
_DATE = "2026-07-13"


def _item(
    symbol="NVDA",
    types=("SWING_TREND",),
    capture=100.0,
    hi=102.0,
    lo=98.0,
    support=None,
    atr=None,
    sector=None,
    rank=1,
):
    return CandidateItem(
        symbol=symbol,
        rank=rank,
        context_score=80.0,
        intraday_potential_score=60.0,
        swing_context_score=85.0,
        candidate_types=tuple(types),
        engine_family_scores=EngineFamilyScores(),
        allowed_playbooks=(),
        key_levels=KeyLevels(prior_high=hi, prior_low=lo, support=support),
        activation_required=(),
        risk_flags=(),
        engine_votes=(),
        capture_price=capture,
        atr_at_scan=atr,
        sector=sector,
    )


def _sizing(equity=100_000.0):
    return UsShadowSizing(equity_usd=equity)


def _scenario(
    symbol="NVDA", types=("SWING_TREND",), *, trading_date=_DATE, **item_kw,
) -> UsScenario:
    """book 수명주기용 좌표 fixture — 수익성 게이트(DK-18 S4)는 **명시 우회**한다.

    이 좌표(100/102/98)는 스톱거리가 2.2% 라 cost/R 0.45 로 프로덕션 게이트에 걸린다. 아래
    수명주기 테스트들이 검증하는 것은 book 의 체결·관리·청산이지 계획 채택 여부가 아니므로
    게이트를 끄고 좌표를 고정한다(게이트 자체의 분기는 TestPlanGates 가 전수 검증).
    """
    seed = match_seed(list(types))
    if seed is None:  # observation-only 시드의 geometry/book 단위 테스트용 명시 우회
        seed = match_seed(list(types), shadow_eligible_only=False)
    assert seed is not None
    out = build_us_scenario(
        _item(symbol=symbol, types=types, **item_kw), seed=seed,
        sizing=_sizing(), trading_date=trading_date, now_iso=_NOW_ISO,
        gates=US_PLAN_GATES_OFF,
    )
    assert isinstance(out, UsScenario), out
    return out


# ── catalog ──────────────────────────────────────────────────────────────────


class TestCatalog:
    def test_all_seed_playbooks_in_shared_vocab(self):
        # __post_init__ 이 이미 강제 — 레지스트리가 임포트만으로 유효함을 재확인
        # STR-3(2026-09-15): INTRADAY_MOMENTUM 을 먹던 US-S04_VOLUME_SURGE 는 그 후보 타입과 함께 삭제.
        assert len(US_STRATEGY_SEEDS) == 3

    def test_match_priority_first_wins(self):
        # U7-a actual-open provider가 GAP_FOLLOW를 생산하므로 S01이 기본 우선순위를 갖는다.
        seed = match_seed(["SWING_TREND", "GAP_FOLLOW"])
        assert seed is not None and seed.strategy_id == "US-S01_GAP_CONTINUATION"
        assert seed.authority == "SHADOW_ELIGIBLE"

    def test_no_match_is_none(self):
        assert match_seed(["EVENT_DRIVEN"]).strategy_id == "US-S05_EVENT_CONTINUATION"
        assert match_seed([]) is None


# ── scenario geometry ─────────────────────────────────────────────────────────


class TestScenario:
    def test_happy_path_ladder_and_stop(self):
        sc = _scenario()
        legs = sc.plan.legs
        assert len(legs) == 2
        assert legs[0].trigger_price > legs[1].trigger_price > sc.plan.plan_stop
        assert legs[0].qty >= legs[1].qty >= 1          # anti-martingale(shared 강제)
        assert sc.target > legs[0].trigger_price         # 비대칭 target
        # 1R 예산: 총 리스크 <= 예산(shared build_tranche_plan 불변식 재확인)
        risk = sum(leg.qty * (leg.trigger_price - sc.plan.plan_stop) for leg in legs)
        assert risk <= _sizing().risk_budget_usd + 1e-6

    def test_completed_bar_atr_and_confirmed_swing_are_frozen_into_the_scenario(self):
        scenario = _scenario(atr=1.25, support=97.5)
        assert scenario.atr_at_entry == 1.25
        assert scenario.swing_low_at_entry == 97.5

        # 지정가가 스윙 아래면 진입 즉시 구조 스톱이 현재가 위에 놓인다. 그 경우 swing만 정직하게
        # 생략하고 ATR Chandelier는 유지한다.
        below_support = _scenario(atr=1.25, support=99.5)
        assert below_support.atr_at_entry == 1.25
        assert below_support.swing_low_at_entry is None

    @pytest.mark.parametrize(
        "kw,reason",
        [
            ({"capture": None}, "no_capture_price"),
            ({"hi": None}, "levels_absent"),
            ({"hi": 98.0, "lo": 102.0}, "levels_absent"),      # high<low 병리
            ({"capture": 5.0, "hi": 200.0, "lo": 100.0}, "geometry_invalid"),  # 레인지>>가격
        ],
    )
    def test_gap_reasons(self, kw, reason):
        seed = match_seed(["SWING_TREND"])
        out = build_us_scenario(
            _item(**kw), seed=seed, sizing=_sizing(),
            trading_date=_DATE, now_iso=_NOW_ISO, gates=US_PLAN_GATES_OFF,
        )
        assert isinstance(out, UsScenarioGap) and out.reason == reason

    def test_budget_unfundable(self):
        seed = match_seed(["SWING_TREND"])
        out = build_us_scenario(
            _item(capture=90_000.0, hi=91_000.0, lo=89_000.0),  # BRK급 — 극소 계좌
            seed=seed, sizing=_sizing(equity=1_000.0),
            trading_date=_DATE, now_iso=_NOW_ISO, gates=US_PLAN_GATES_OFF,
        )
        assert isinstance(out, UsScenarioGap) and out.reason == "budget_unfundable"

    def test_batch_respects_cap_and_records_gaps(self):
        items = [_item(symbol=f"S{i}") for i in range(3)] + [_item(symbol="X", types=("EVENT_DRIVEN",))]
        scenarios, gaps = build_us_scenarios(
            items, sizing=_sizing(), trading_date=_DATE, now_iso=_NOW_ISO, max_scenarios=2,
            gates=US_PLAN_GATES_OFF,
        )
        assert len(scenarios) == 2
        # 정확 판정: S2 는 cut(시드 매칭됐으나 상한), X 는 무매칭(cap 소비 안 함)
        assert {g.symbol: g.reason for g in gaps} == {"S2": "max_scenarios_cut", "X": "max_scenarios_cut"}


# ── DK-18 S4: 계획 생성 수익성 게이트(비용/스톱거리/사이징 예산/단일 leg 강등) ────────
#
# 실측 재현(2026-09-02 US_PREMARKET, sizing 100k·0.5%·20%): 계획 12건 중 11건이 명목 상한에
# 붙어 1R 예산이 한 번도 바인딩하지 않았고, 왕복비용/총리스크(cost/R)가 PAA 1.02·RY 1.00 등
# "이기고도 지는" 구간이었다. 아래 분기표를 좌표 단위로 고정한다.


class TestPlanGates:
    def _build(self, gates, types=("SWING_TREND",), **item_kw):
        seed = match_seed(list(types), shadow_eligible_only=False)
        assert seed is not None
        return build_us_scenario(
            _item(types=types, **item_kw), seed=seed, sizing=_sizing(),
            trading_date=_DATE, now_iso=_NOW_ISO, gates=gates,
        )

    # ── ① cost/R 상한 ────────────────────────────────────────────────────────
    def test_cost_r_above_cap_is_rejected_with_the_numbers_in_detail(self):
        """게이트 없으면 만들어지는 좌표가(재현) 상한 초과로 거부되고 수치가 남는다."""
        off = self._build(US_PLAN_GATES_OFF)
        assert isinstance(off, UsScenario)
        assert off.cost_r == pytest.approx(0.451, abs=0.002)  # 스톱거리 2.2% x 왕복 0.552%

        gap = self._build(UsPlanGates(max_cost_r=0.35, min_stop_atr=0.0))
        assert isinstance(gap, UsScenarioGap)
        assert gap.reason == "cost_r_above_cap"          # 집계 키 — 수치 없음
        assert "cost_r=0.451" in gap.detail and "cap=0.350" in gap.detail
        # 스톱거리는 **계획 평단**(98.0) 기준이다 — leg1(99.0) 기준이 아니라 cost/R 분모와 같은 축
        assert "stop_dist_pct=1.224" in gap.detail

    def test_cost_r_cap_admits_the_same_geometry_with_a_wider_structural_stop(self):
        """공허하지 않음 — 스톱거리가 넓은 좌표는 같은 상한에서 통과한다."""
        sc = self._build(UsPlanGates(max_cost_r=0.35, min_stop_atr=0.0), hi=102.0, lo=90.0)
        assert isinstance(sc, UsScenario) and sc.cost_r < 0.35

    def test_cost_r_is_independent_of_size_so_the_gate_cannot_be_sized_around(self):
        """cost/R = 왕복비용% / 스톱거리% — 자본·수량을 바꿔도 동일(사이징 우회 불가)."""
        seed = match_seed(["SWING_TREND"])
        assert seed is not None
        values = []
        for equity in (50_000.0, 100_000.0, 1_000_000.0):
            out = build_us_scenario(
                _item(), seed=seed, sizing=UsShadowSizing(equity_usd=equity),
                trading_date=_DATE, now_iso=_NOW_ISO, gates=US_PLAN_GATES_OFF,
            )
            assert isinstance(out, UsScenario)
            values.append(out.cost_r)
        assert values[0] == pytest.approx(values[1], rel=1e-3)
        assert values[1] == pytest.approx(values[2], rel=1e-3)

    def test_plan_cost_r_matches_the_shared_cost_model(self):
        """게이트 산식이 비용모델 SSOT 와 같은 값을 낸다(이원화 금지)."""
        sc = self._build(US_PLAN_GATES_OFF)
        assert isinstance(sc, UsScenario)
        entry = sc.plan.weighted_entry()
        expected = (
            UsCostModel().round_trip_pct(price=entry) / 100.0 * sc.plan.total_notional_krw()
        ) / sc.plan.total_risk_krw()
        assert plan_cost_r(sc.plan) == pytest.approx(expected)
        assert sc.cost_r == pytest.approx(expected)

    # ── ② ATR 스톱 하한 + 수량 축소(1R 고정) ────────────────────────────────
    def test_atr_floor_widens_the_stop_and_the_1r_budget_shrinks_the_quantity(self):
        """스톱거리 < k*ATR 이면 스톱을 ATR 기준으로 넓히고 **수량이 그만큼 줄어든다**."""
        gates = UsPlanGates(max_cost_r=math.inf, min_stop_atr=0.5)
        base = self._build(gates)                       # ATR 없음 → 구조 스톱 96.8
        wide = self._build(gates, atr=6.0)              # 0.5*ATR=3.0 > 2.2 → 스톱 96.0
        wider = self._build(gates, atr=8.0)             # 0.5*ATR=4.0        → 스톱 95.0
        assert isinstance(base, UsScenario) and isinstance(wide, UsScenario)
        assert isinstance(wider, UsScenario)
        assert base.plan.plan_stop == pytest.approx(96.8)
        assert wide.plan.plan_stop == pytest.approx(96.0)
        assert wider.plan.plan_stop == pytest.approx(95.0)
        assert "STOP_WIDENED_TO_ATR_FLOOR" in wide.provenance
        assert "STOP_WIDENED_TO_ATR_FLOOR" not in base.provenance
        # 스톱이 넓어질수록 수량은 줄고, 총리스크는 예산 안에 머문다(1R 예산 고정)
        assert wider.plan.total_qty() < wide.plan.total_qty()
        for sc in (base, wide, wider):
            assert sc.plan.total_risk_krw() <= _sizing().risk_budget_usd + 1e-6

    def test_atr_floor_off_when_multiplier_is_zero(self):
        gates = UsPlanGates(max_cost_r=math.inf, min_stop_atr=0.0)
        sc = self._build(gates, atr=8.0)
        assert isinstance(sc, UsScenario) and sc.plan.plan_stop == pytest.approx(96.8)
        assert sc.provenance == ("SIZED_BY_NOTIONAL_CAP",)

    def test_atr_floor_never_narrows_an_already_wide_structural_stop(self):
        """하한이지 대체가 아니다 — 구조 스톱이 더 넓으면 그대로 둔다(R1 축 보존)."""
        gates = UsPlanGates(max_cost_r=math.inf, min_stop_atr=0.5)
        sc = self._build(gates, atr=0.5)   # 0.5*ATR=0.25 << 구조 스톱거리 2.2
        assert isinstance(sc, UsScenario) and sc.plan.plan_stop == pytest.approx(96.8)
        assert "STOP_WIDENED_TO_ATR_FLOOR" not in sc.provenance

    def test_atr_floor_that_pushes_the_stop_to_zero_is_an_honest_gap(self):
        """초저가 x 거대 ATR — 구조 스톱으로 조용히 되돌아가지 않고 사유를 남긴다."""
        gates = UsPlanGates(max_cost_r=math.inf, min_stop_atr=0.5)
        out = self._build(gates, capture=2.0, hi=2.1, lo=1.9, atr=12.0)
        assert isinstance(out, UsScenarioGap) and out.reason == "atr_stop_invalid"
        assert "stop=" in out.detail

    # ── ③ 사이징을 실제로 결정한 예산(1R 바인딩) ─────────────────────────────
    def test_provenance_records_which_budget_actually_sized_the_plan(self):
        """좁은 스톱 = 명목 상한 바인딩(1R 미사용), ATR 로 넓히면 1R 예산이 바인딩한다."""
        gates = UsPlanGates(max_cost_r=math.inf, min_stop_atr=0.5)
        capped = self._build(gates)
        risked = self._build(gates, atr=6.0)
        assert isinstance(capped, UsScenario) and isinstance(risked, UsScenario)
        assert "SIZED_BY_NOTIONAL_CAP" in capped.provenance
        assert "SIZED_BY_RISK_BUDGET" in risked.provenance
        budget = _sizing().risk_budget_usd
        # cap 바인딩 = 계획이 1R 을 다 쓰지 못한 상태(관측 축의 실제 의미)
        assert capped.plan.total_risk_krw() < budget * 0.6
        assert risked.plan.total_risk_krw() > budget * 0.9

    # ── ④ 2차 leg 강등(눌림 좌표를 버리지 않는다) ────────────────────────────
    def test_leg2_below_stop_degrades_to_a_single_leg_instead_of_dropping_the_plan(self):
        """종가가 전일 저가 근처(눌림) → leg2 < stop. 계획 폐기 대신 1차 전량 단일 leg."""
        # capture 98.4/hi 102/lo 98 → leg1 97.4 · leg2 95.4 · stop 96.8 (leg2 < stop)
        out = self._build(US_PLAN_GATES_OFF, capture=98.4)
        assert isinstance(out, UsScenario)
        assert [leg.trigger_price for leg in out.plan.legs] == [pytest.approx(97.4)]
        assert "LEG2_INFEASIBLE_SINGLE_LEG" in out.provenance
        assert out.plan.plan_stop == pytest.approx(96.8)   # 스톱은 구조 그대로

    def test_gap_seed_never_degrades_to_a_single_leg(self):
        """S01 의 stop 은 thesis 무효화 좌표 — 단일 leg 강등도 ATR 확대도 금지(F5)."""
        out = self._build(
            US_PLAN_GATES_OFF, types=("GAP_FOLLOW",), capture=102.5, atr=20.0,
        )
        assert isinstance(out, UsScenarioGap) and out.reason == "geometry_invalid"
        deep = self._build(
            UsPlanGates(max_cost_r=math.inf, min_stop_atr=0.5),
            types=("GAP_FOLLOW",), capture=110.0, atr=20.0,
        )
        assert isinstance(deep, UsScenario)
        assert deep.plan.plan_stop == pytest.approx(101.2)   # ATR 하한 미적용
        assert deep.provenance == ("SIZED_BY_RISK_BUDGET",)  # 스톱거리 7.6% → 1R 이 바인딩

    def test_a_rung_inside_the_noise_floor_is_dropped_because_it_dilutes_r(self):
        """leg2 가 스톱 위지만 k*ATR 안 = 평단을 스톱 쪽으로 끌어내려 R 을 희석한다.

        실측 재현(BNY 2026-09-02): 스톱을 ATR 하한까지 넓히자 죽어 있던 leg2 가 되살아나
        cost/R 이 0.718 → 1.066 으로 **악화**됐다. rung 단위 하한이 그 경로를 막는다.
        """
        gates = UsPlanGates(max_cost_r=math.inf, min_stop_atr=0.5)
        two_leg = self._build(US_PLAN_GATES_OFF, atr=1.0)      # 하한 0 → leg2 97.0 유지
        one_leg = self._build(gates, atr=1.0)                  # 0.5*ATR=0.5 > 97.0-96.8
        assert isinstance(two_leg, UsScenario) and isinstance(one_leg, UsScenario)
        assert len(two_leg.plan.legs) == 2 and len(one_leg.plan.legs) == 1
        assert "LEG2_WITHIN_ATR_FLOOR_SINGLE_LEG" in one_leg.provenance
        assert one_leg.cost_r < two_leg.cost_r                 # 희석 제거 = R 회복
        # 계획 평단 기준 스톱거리 >= k*ATR 가 실제로 보장된다(하한의 정의)
        entry = one_leg.plan.weighted_entry()
        assert entry - one_leg.plan.plan_stop >= 0.5 * 1.0 - 1e-9

    # ── ⑤ 배치 경로·집계 키 ─────────────────────────────────────────────────
    def test_batch_reports_cost_gaps_as_stable_counter_keys(self):
        """러너가 {reason: count} 로 집계한다 — 수치는 detail 로 분리(사유 유실 금지)."""
        items = [_item(symbol=f"S{i}") for i in range(3)]
        scenarios, gaps = build_us_scenarios(
            items, sizing=_sizing(), trading_date=_DATE, now_iso=_NOW_ISO,
            max_scenarios=10, gates=UsPlanGates(max_cost_r=0.35, min_stop_atr=0.0),
        )
        assert scenarios == []
        assert {g.reason for g in gaps} == {"cost_r_above_cap"}
        assert len({g.reason for g in gaps}) == 1          # 집계 키 폭발 없음
        assert all(g.detail and g.symbol in {"S0", "S1", "S2"} for g in gaps)

    # ── ⑥ env 소싱 ──────────────────────────────────────────────────────────
    def test_gates_from_settings_reads_env_with_documented_defaults(self):
        from stockbot.shared.utils.env_loader import Settings

        assert UsPlanGates.from_settings(Settings({}, "<test>")) == UsPlanGates(0.35, 0.5)
        tuned = UsPlanGates.from_settings(Settings({
            "US_SHADOW_MAX_COST_R": "0.5", "US_SHADOW_MIN_STOP_ATR": "1.5",
        }, "<test>"))
        assert (tuned.max_cost_r, tuned.min_stop_atr) == (0.5, 1.5)
        blank = UsPlanGates.from_settings(Settings({
            "US_SHADOW_MAX_COST_R": "  ", "US_SHADOW_MIN_STOP_ATR": "",
        }, "<test>"))
        assert blank == UsPlanGates(0.35, 0.5)             # 빈 값 = 미설정
        assert UsPlanGates.from_settings(Settings(
            {"US_SHADOW_MAX_COST_R": "inf"}, "<test>"),
        ).max_cost_r == math.inf                            # 명시 해제
        with pytest.raises(ValueError, match="US_SHADOW_MAX_COST_R"):
            UsPlanGates.from_settings(Settings({"US_SHADOW_MAX_COST_R": "x"}, "<test>"))

    @pytest.mark.parametrize(
        "kw", [{"max_cost_r": 0.0}, {"max_cost_r": -1.0}, {"min_stop_atr": -0.1},
               {"min_stop_atr": math.inf}],
    )
    def test_invalid_gate_values_fail_loud(self, kw):
        with pytest.raises(ValueError):
            UsPlanGates(**kw)


# ── DK-18 S4 후속: 섹터 집중도 캡(계획 횡단면) ────────────────────────────────────


class TestSectorCap:
    """같은 섹터 계획 N 개 = 사실상 한 베팅 N 배. 상한을 넘는 **랭크 낮은** 계획만 제외한다.

    2026-09-02 PREMARKET 실측 = 21계획 중 Energy 10 · Finance 7(81%)이 근거이고, 포트폴리오
    거버너(gross/aggregate-risk)는 총량만 봐서 이 상관을 잡지 못한다.
    """

    def _items(self, sectors, *, hi=102.0, lo=90.0):
        # lo=90 = 스톱거리가 넓은 좌표라 cost/R 게이트를 통과한다(여기서 검증하는 축은 섹터 캡).
        return [
            _item(symbol=f"SYM{i}", sector=sector, hi=hi, lo=lo, rank=i + 1)
            for i, sector in enumerate(sectors)
        ]

    def _build(self, items, *, gates, max_scenarios=10):
        return build_us_scenarios(
            items, sizing=_sizing(equity=10_000_000.0), trading_date=_DATE,
            now_iso=_NOW_ISO, max_scenarios=max_scenarios, gates=gates,
        )

    def test_lower_ranked_plans_beyond_the_cap_are_excluded_with_the_numbers(self):
        scenarios, gaps = self._build(
            self._items(["Energy", "Energy", "Energy", "Finance"]),
            gates=UsPlanGates(max_cost_r=0.35, min_stop_atr=0.0, max_per_sector=2),
        )
        # 랭크 순으로 채우므로 초과분은 랭크 낮은 SYM2 (3번째 Energy)
        assert [s.symbol for s in scenarios] == ["SYM0", "SYM1", "SYM3"]
        capped = [g for g in gaps if g.reason == "sector_cap"]
        assert [g.symbol for g in capped] == ["SYM2"]
        assert capped[0].detail == "sector=Energy planned=2 cap=2"

    def test_unknown_sector_is_not_capped_but_says_the_cap_was_not_applied(self):
        scenarios, gaps = self._build(
            self._items([None, None, None]),
            gates=UsPlanGates(max_cost_r=0.35, min_stop_atr=0.0, max_per_sector=2),
        )
        # 라벨 없는 후보를 한 버킷("")으로 묶으면 무관한 종목이 서로의 슬롯을 먹는다 — 캡 대상
        # 아님. 대신 "캡을 적용하지 못했다"는 사실이 계획에 남는다(통과와 미적용의 구분).
        assert len(scenarios) == 3 and not [g for g in gaps if g.reason == "sector_cap"]
        assert all(
            PROV_SECTOR_UNKNOWN_CAP_NOT_APPLIED in s.provenance for s in scenarios
        )

    def test_cap_zero_disables_the_gate_and_leaves_no_stamp(self):
        scenarios, gaps = self._build(
            self._items(["Energy", "Energy", "Energy", None]),
            gates=UsPlanGates(max_cost_r=0.35, min_stop_atr=0.0, max_per_sector=0),
        )
        assert len(scenarios) == 4 and not [g for g in gaps if g.reason == "sector_cap"]
        # 캡이 꺼져 있으면 "미적용" 각인도 하지 않는다(끈 것과 못 건 것은 다른 사실이다).
        assert all(
            PROV_SECTOR_UNKNOWN_CAP_NOT_APPLIED not in s.provenance for s in scenarios
        )

    def test_a_rejected_candidate_does_not_consume_a_sector_slot(self):
        # 첫 Energy 후보는 cost/R 게이트에 걸려 계획이 안 된다(스톱거리 2.2% 좌표). 그것이
        # 슬롯을 먹으면 뒤의 정상 Energy 후보가 부당하게 잘린다 — 카운트는 **성립한 계획**만.
        items = [
            _item(symbol="BAD", sector="Energy", hi=102.0, lo=98.0, rank=1),
            *[
                _item(symbol=f"OK{i}", sector="Energy", hi=102.0, lo=90.0, rank=i + 2)
                for i in range(2)
            ],
        ]
        scenarios, gaps = self._build(
            items, gates=UsPlanGates(max_cost_r=0.35, min_stop_atr=0.0, max_per_sector=2),
        )
        assert [s.symbol for s in scenarios] == ["OK0", "OK1"]
        assert [g.reason for g in gaps] == ["cost_r_above_cap"]

    def test_env_reads_the_cap_and_rejects_a_non_integer(self):
        assert UsPlanGates.from_settings({}).max_per_sector == 2
        assert UsPlanGates.from_settings(
            {"US_SHADOW_MAX_PER_SECTOR": " 1 "}
        ).max_per_sector == 1
        assert UsPlanGates.from_settings(
            {"US_SHADOW_MAX_PER_SECTOR": ""}
        ).max_per_sector == 2
        assert UsPlanGates.from_settings({"US_SHADOW_MAX_PER_SECTOR": "0"}).max_per_sector == 0
        with pytest.raises(ValueError, match="US_SHADOW_MAX_PER_SECTOR"):
            UsPlanGates.from_settings({"US_SHADOW_MAX_PER_SECTOR": "2.5"})
        with pytest.raises(ValueError, match="max_per_sector"):
            UsPlanGates(max_per_sector=-1)


# ── DK-18 S4 후속: 러너 ↔ 계획 게이트 배선(env 가 실제 계획을 바꾸는가) ──────────────


# -- codex 교차검수 S1 / safety-auditor F1·F2: 장외 관측이 정규장 판정을 오염하지 않는다 --


# -- quant 감사 U-1/U-4: 체결 시점 수익성 재평가 + ATR 하한의 격자 잔차 정직화 --


class TestAtrFloorTickResidual:
    """ATR 스톱 하한의 보장은 **1틱 이내 결손 허용**이다(quant 감사 U-4).

    leg 가격과 스톱을 각각 독립으로 us_tick 격자에 내림하므로 두 잔차가 반대로 겹치면 거리가
    최대 1틱 짧아진다. 격자는 시장 제약이라 제거 대상이 아니고 명시 대상이다.
    """

    def test_random_geometry_never_loses_more_than_one_tick(self):
        import random

        from stockbot.markets.us.us_tick import us_tick_size

        seed = match_seed(["SWING_TREND"])
        assert seed is not None and not seed.stop_is_thesis_invalidation
        rng = random.Random(20260903)
        gates = UsPlanGates(max_cost_r=math.inf, min_stop_atr=0.5, max_per_sector=0)
        checked = 0
        for _ in range(400):
            capture = round(rng.uniform(3.0, 400.0), 2)
            day_range = round(capture * rng.uniform(0.005, 0.12), 2)
            hi = round(capture + rng.uniform(0.0, day_range), 2)
            lo = round(hi - day_range, 2)
            atr = round(day_range * rng.uniform(0.5, 4.0), 4)
            if not (hi > lo > 0):
                continue
            out = build_us_scenario(
                _item(capture=capture, hi=hi, lo=lo, atr=atr), seed=seed,
                sizing=_sizing(equity=5_000_000.0), trading_date=_DATE, now_iso=_NOW_ISO,
                gates=gates,
            )
            if not isinstance(out, UsScenario):
                continue
            if PROV_STOP_WIDENED_TO_ATR_FLOOR not in out.provenance:
                continue          # 하한이 바인딩한 경우만 판정 대상
            checked += 1
            leg1 = out.plan.legs[0].trigger_price
            distance = leg1 - out.plan.plan_stop
            floor = gates.min_stop_atr * atr
            tick = us_tick_size(leg1)
            assert distance >= floor - tick - 1e-12, (leg1, out.plan.plan_stop, floor, tick)
            assert distance <= floor + tick + 1e-12
        assert checked >= 20, f"ATR 하한이 바인딩한 표본이 너무 적다: {checked}"


# -- W2-2: ATR 스톱 하한을 **체결 시점**에 재적용 (계획 통과 != 체결 통과, ATR 축) --


class TestPlanFreezesTheAtrFloorItCommittedTo:
    """계획이 커밋한 하한 배수를 계획 자신이 들고 다녀야 체결 계층이 같은 하한을 쓴다.

    ``gates.min_stop_atr`` 을 체결 시점에 다시 읽으면 두 사고가 난다: ①등록과 체결 사이에 env 가
    바뀌면 계획·체결 게이트가 이원화된다 ②시드 예외(S01 갭 = stop 이 thesis 무효화라 ATR 축을 아예
    쓰지 않음, F5)가 체결 계층에서 조용히 되살아난다. 그래서 **적용 여부까지 포함한 실효 배수**를
    계획 확정 tick 에 동결한다.
    """

    def _build(self, gates, types=("SWING_TREND",), **item_kw):
        seed = match_seed(list(types), shadow_eligible_only=False)
        assert seed is not None
        return build_us_scenario(
            _item(types=types, **item_kw), seed=seed, sizing=_sizing(),
            trading_date=_DATE, now_iso=_NOW_ISO, gates=gates,
        )

    def test_an_applied_floor_is_frozen_on_the_plan(self):
        sc = self._build(UsPlanGates(max_cost_r=math.inf, min_stop_atr=0.5), atr=6.0)
        assert isinstance(sc, UsScenario)
        assert sc.stop_atr_floor == pytest.approx(0.5)
        assert PROV_STOP_WIDENED_TO_ATR_FLOOR in sc.provenance

    @pytest.mark.parametrize(
        ("label", "gates", "kw"),
        [
            # ATR 결손(구 후보·생산 실패) — 하한을 평가할 축 자체가 없다.
            ("atr_absent", UsPlanGates(max_cost_r=math.inf, min_stop_atr=0.5), {"atr": None}),
            # env 로 하한 해제.
            ("gate_off", UsPlanGates(max_cost_r=math.inf, min_stop_atr=0.0), {"atr": 6.0}),
        ],
    )
    def test_a_floor_that_never_applied_is_frozen_as_zero(self, label, gates, kw):
        sc = self._build(gates, **kw)
        assert isinstance(sc, UsScenario), label
        assert sc.stop_atr_floor == 0.0, label

    def test_the_thesis_invalidation_seed_freezes_zero_even_with_the_gate_on(self):
        """S01 갭 시드 — 스톱이 "전제 사망" 좌표라 계획도 체결도 ATR 로 넓히지 않는다(F5)."""
        seed = match_seed(["GAP_FOLLOW"], shadow_eligible_only=False)
        assert seed is not None and seed.stop_is_thesis_invalidation
        sc = self._build(
            UsPlanGates(max_cost_r=math.inf, min_stop_atr=0.5),
            types=("GAP_FOLLOW",), capture=110.0, atr=20.0,
        )
        assert isinstance(sc, UsScenario)
        assert sc.stop_atr_floor == 0.0
        assert PROV_STOP_WIDENED_TO_ATR_FLOOR not in sc.provenance

    def test_the_frozen_floor_is_what_the_fill_gate_actually_reapplies(self):
        """동결값이 체결 판정에 실제로 걸린다 — 필드가 장식이 아니라는 증명."""
        sc = self._build(UsPlanGates(max_cost_r=math.inf, min_stop_atr=0.5), atr=6.0)
        assert isinstance(sc, UsScenario)
        stop = sc.plan.plan_stop
        just_above_stop = stop + 0.01
        assert fill_breaches_stop_atr_floor(
            entry_price=just_above_stop, stop=stop,
            atr=sc.atr_at_entry, stop_atr_floor=sc.stop_atr_floor,
        )
        # 같은 좌표라도 하한 0 인 계획(면제)에서는 같은 체결이 통과한다.
        assert not fill_breaches_stop_atr_floor(
            entry_price=just_above_stop, stop=stop,
            atr=sc.atr_at_entry, stop_atr_floor=0.0,
        )


class TestFillTimeStopAtrFloor:
    """계획 게이트는 **계획가** 기준이라 갭다운 marketable 체결을 판정하지 못한다.

    체결 시점 게이트는 지금까지 ``realized_cost_r`` 하나뿐인데 그것은 *비용* 바닥이라 결국
    "거리 >= 왕복%/cap x 가격" 이라는 **가격 %** 조건이다(기본값 0.5523/0.35 = 1.578%). ATR
    하한은 *변동성* 바닥이라 축이 다르고 ``ATR/가격 > 3.16%`` 인 종목에서는 ATR 쪽이 더 엄격하다
    — 그 구간에서 비용 게이트는 비어 있다. 실측(2026-09-02~03 US_PREMARKET 실계획 18건):
    8건(MMED·EIX·FRVO·CRK·DELL·GTLB·JLHL·GPRO — ATR/가격 4.2~25%)이 이 창이 열려 있었다.
    """

    def test_a_cost_passing_gap_fill_can_still_break_the_atr_floor(self):
        """실좌표 재현(2026-09-03 GPRO 계획): stop 0.9969 · ATR 0.14887.

        스톱 위 0.0544 체결은 왕복비용 대비로는 멀쩡하지만(cost/R 0.110 << 0.35) 스톱까지
        0.366 ATR 뿐이라 통상 일중 노이즈 안이다 — 비용 게이트 단독으로는 못 잡는 자리.
        """
        stop, atr = 0.9969, 0.14887
        fill = stop + 0.5 * atr - 0.02        # 하한 아래(격자 잔차 1틱보다 확실히 아래)
        assert realized_cost_r(fill_price=fill, stop=stop) < 0.35   # 비용 게이트는 통과
        assert fill_breaches_stop_atr_floor(
            entry_price=fill, stop=stop, atr=atr, stop_atr_floor=0.5,
        )
        ratio = realized_stop_atr(entry_price=fill, stop=stop, atr=atr)
        assert ratio is not None and ratio == pytest.approx(0.3657, abs=1e-4)

    def test_a_fill_at_the_plan_limit_price_is_never_rejected(self):
        """비공허 + 격자 잔차 계약: 계획 자신의 지정가 체결은 통과해야 한다.

        계획은 하한을 raw 좌표에 걸고 leg 가격·스톱을 각각 독립 내림하므로, 정직한 resting
        touch 체결도 거리가 최대 1틱 짧게 측정된다(quant 감사 U-4). 잔차를 빼지 않으면 이
        게이트는 자기 계획을 거부한다 — 실좌표(2026-09-02 PAA)로 잠근다.
        """
        seed = match_seed(["SWING_TREND"], shadow_eligible_only=False)
        assert seed is not None
        sc = build_us_scenario(
            _item(symbol="PAA", capture=25.860000610351562,
                  hi=25.889999389648438, lo=25.68000030517578,
                  atr=0.48584862174206467),
            seed=seed, sizing=_sizing(), trading_date=_DATE, now_iso=_NOW_ISO,
            gates=UsPlanGates(max_cost_r=math.inf, min_stop_atr=0.5, max_per_sector=0),
        )
        assert isinstance(sc, UsScenario)
        leg1 = sc.plan.legs[0].trigger_price
        assert (leg1, sc.plan.plan_stop) == (pytest.approx(25.80), pytest.approx(25.56))
        observed = realized_stop_atr(
            entry_price=leg1, stop=sc.plan.plan_stop, atr=sc.atr_at_entry,
        )
        # 잔차가 실재한다는 증명(0.4940 < 0.5) — 여기서 거부하면 계획 자신을 거부하는 것이다.
        assert observed == pytest.approx(0.4940, abs=1e-4)
        assert observed < sc.stop_atr_floor
        assert not fill_breaches_stop_atr_floor(
            entry_price=leg1, stop=sc.plan.plan_stop,
            atr=sc.atr_at_entry, stop_atr_floor=sc.stop_atr_floor,
        )
        # 허용폭이 정확히 1틱이라는 잠금(뮤테이션: 0 이면 위 assert 가 뒤집힌다).
        distance = leg1 - sc.plan.plan_stop
        floor_abs = sc.stop_atr_floor * sc.atr_at_entry
        assert distance < floor_abs
        assert distance >= floor_abs - us_tick_size(leg1)

    @pytest.mark.parametrize(
        ("label", "kw"),
        [
            ("floor_zero", {"stop_atr_floor": 0.0}),
            ("floor_negative", {"stop_atr_floor": -1.0}),
            ("floor_nan", {"stop_atr_floor": math.nan}),
            ("atr_missing", {"atr": None}),
            ("atr_zero", {"atr": 0.0}),
            ("atr_nan", {"atr": math.nan}),
            ("entry_price_corrupt", {"entry_price": 0.0}),
        ],
    )
    def test_unjudgeable_inputs_are_not_applied_instead_of_fabricated(self, label, kw):
        """판정 축이 없으면 **미적용**이다 — 0 을 하한으로 날조하거나 전량 거부하지 않는다."""
        base = {"entry_price": 10.0, "stop": 9.99, "atr": 1.0, "stop_atr_floor": 0.5}
        assert not fill_breaches_stop_atr_floor(**{**base, **kw}), label

    def test_a_fill_at_or_below_the_stop_has_zero_room_left(self):
        """스톱 이하 체결 = 남은 여유 0(``realized_cost_r`` 의 inf 와 같은 사실의 반대 표현)."""
        assert realized_stop_atr(entry_price=9.0, stop=10.0, atr=1.0) == 0.0
        assert realized_stop_atr(entry_price=10.0, stop=10.0, atr=1.0) == 0.0
        assert realized_cost_r(fill_price=10.0, stop=10.0) == math.inf
        assert fill_breaches_stop_atr_floor(
            entry_price=10.0, stop=10.0, atr=1.0, stop_atr_floor=0.5,
        )

    def test_realized_stop_atr_reports_none_when_the_axis_is_missing(self):
        """판정 불가는 ``None`` — 0.0(스톱 이하 체결)과 구분된다."""
        assert realized_stop_atr(entry_price=10.0, stop=9.0, atr=None) is None
        assert realized_stop_atr(entry_price=10.0, stop=9.0, atr=0.0) is None
        assert realized_stop_atr(entry_price=10.0, stop=9.0, atr=math.nan) is None
        assert realized_stop_atr(entry_price=10.0, stop=9.0, atr=1.0) == pytest.approx(1.0)

    def test_the_floor_is_not_applied_when_one_tick_already_swallows_it(self):
        """하한(절대거리)이 한 틱보다 좁으면 격자가 이미 상한 — 판정이 무의미하다."""
        assert us_tick_size(0.5) > 0.5 * 0.0001
        assert not fill_breaches_stop_atr_floor(
            entry_price=0.5, stop=0.49999, atr=0.0001, stop_atr_floor=0.5,
        )

    def test_the_two_fill_gates_cover_different_axes(self):
        """축 분리의 증명 — 서로가 서로를 대체하지 못한다(둘 다 필요한 이유).

        · 저변동(ATR/가격 0.5%): 비용 게이트가 잡고 ATR 하한은 통과시킨다.
        · 고변동(ATR/가격 10%) : ATR 하한이 잡고 비용 게이트는 통과시킨다.
        """
        assert realized_cost_r(fill_price=100.0, stop=99.6) > 0.35
        assert not fill_breaches_stop_atr_floor(
            entry_price=100.0, stop=99.6, atr=0.5, stop_atr_floor=0.5,
        )
        assert realized_cost_r(fill_price=50.0, stop=49.0) < 0.35
        assert fill_breaches_stop_atr_floor(
            entry_price=50.0, stop=49.0, atr=5.0, stop_atr_floor=0.5,
        )

    def test_real_2026_09_02_pba_marketable_fill_reproduces_the_breach(self):
        """실좌표(PBA 2026-09-02): 계획 leg1 48.80 은 0.717 ATR 로 하한 위였는데,
        gap_through marketable 체결 48.59 는 0.482 ATR 로 무너졌다(원장 ``4903327c3716`` 계열
        ``a6ff0d8cfb76``: trigger 48.80 · 체결 48.59 · gap_through true).

        그날 -8.95R 의 실제 손실 경로는 장외 스톱아웃이고 그것은 DK-18 S1 이 이미 수리했다. 이
        테스트가 잠그는 것은 별개의 사실 하나 — **체결가가 계획의 ATR 여유를 깎는다**.
        """
        stop, atr = 48.16, 0.8928618225535824
        assert realized_stop_atr(entry_price=48.80, stop=stop, atr=atr) == pytest.approx(
            0.7168, abs=1e-4,
        )
        assert realized_stop_atr(entry_price=48.59, stop=stop, atr=atr) == pytest.approx(
            0.4816, abs=1e-4,
        )
        assert not fill_breaches_stop_atr_floor(
            entry_price=48.80, stop=stop, atr=atr, stop_atr_floor=0.5,
        )
        assert fill_breaches_stop_atr_floor(
            entry_price=48.59, stop=stop, atr=atr, stop_atr_floor=0.5,
        )
        # 비용 게이트는 이 체결을 이미 잡는다(축 중복 확인 — 저ATR/가격 종목이라 둘 다 걸린다).
        assert realized_cost_r(fill_price=48.59, stop=stop) > 0.35


class TestPaaPbaPlansUnderTheCurrentGates:
    """2026-09-02 실후보 좌표 재현 — 게이트 전/후(그날의 계획은 게이트 도입 **이전** 코드 산물).

    ``us_scenario`` 의 ATR 하한·cost/R 상한은 2026-09-03 12:10 KST(daf56403)에 들어왔고 PAA/PBA
    체결은 2026-09-02 17:48/19:29 UTC 다 — 즉 그 원장은 "하한이 무력했다"의 증거가 아니라
    "하한이 없었다"의 증거다. 이 테스트는 같은 후보 좌표가 **현재 게이트에서는 계획 자체가 만들어
    지지 않는다**를 잠근다(회귀 시 -8.95R 형상이 다시 등록 가능해진다).
    """

    _REAL: ClassVar[dict] = {
        # symbol: (capture, prior_high, prior_low, atr_at_scan) — US_PREMARKET_2026-09-02.json
        "PAA": (25.860000610351562, 25.889999389648438, 25.68000030517578,
                0.48584862174206467),
        "PBA": (49.029998779296875, 49.349998474121094, 48.439998626708984,
                0.8928618225535824),
    }

    def _build(self, symbol, gates):
        capture, hi, lo, atr = self._REAL[symbol]
        seed = match_seed(["SWING_TREND"], shadow_eligible_only=False)
        assert seed is not None
        return build_us_scenario(
            _item(symbol=symbol, capture=capture, hi=hi, lo=lo, atr=atr),
            seed=seed, sizing=_sizing(), trading_date="2026-09-02", now_iso=_NOW_ISO,
            gates=gates,
        )

    @pytest.mark.parametrize(
        ("symbol", "legs", "stop", "stop_atr"),
        [
            ("PAA", [25.80, 25.70], 25.61, 0.2882),
            ("PBA", [48.80, 48.34], 48.16, 0.4592),
        ],
    )
    def test_before_the_gates_the_ledger_geometry_is_reproduced(
        self, symbol, legs, stop, stop_atr,
    ):
        """게이트 OFF = 2026-09-02 당시 코드. 원장 trigger_price 와 plan_stop 이 일치한다."""
        sc = self._build(symbol, US_PLAN_GATES_OFF)
        assert isinstance(sc, UsScenario)
        assert [leg.trigger_price for leg in sc.plan.legs] == [
            pytest.approx(price) for price in legs
        ]
        assert sc.plan.plan_stop == pytest.approx(stop)
        assert sc.stop_atr_floor == 0.0          # 하한을 아예 걸지 않은 계획
        observed = realized_stop_atr(
            entry_price=sc.plan.weighted_entry(), stop=sc.plan.plan_stop,
            atr=sc.atr_at_entry,
        )
        assert observed == pytest.approx(stop_atr, abs=1e-4)
        assert observed < 0.5                    # 계획 평단 기준으로 하한 미달

    @pytest.mark.parametrize(
        ("symbol", "cost_r"), [("PAA", 0.594), ("PBA", 0.421)],
    )
    def test_after_the_gates_the_plan_is_not_created_at_all(self, symbol, cost_r):
        """현재 기본 게이트: ATR 하한이 먼저 스톱을 넓히거나 rung 을 접고, 남은 cost/R 이 거부."""
        out = self._build(symbol, UsPlanGates(max_per_sector=0))
        assert isinstance(out, UsScenarioGap)
        assert out.reason == "cost_r_above_cap"
        assert f"cost_r={cost_r:.3f}" in out.detail and "cap=0.350" in out.detail

    def test_the_atr_floor_alone_already_lifts_both_above_the_noise_band(self):
        """비용 게이트를 꺼도 하한 자체가 실효였다는 증명(하한 무력 주장의 반증)."""
        gates = UsPlanGates(max_cost_r=math.inf, min_stop_atr=0.5, max_per_sector=0)
        for symbol, expected in (("PAA", 0.4940), ("PBA", 0.7168)):
            sc = self._build(symbol, gates)
            assert isinstance(sc, UsScenario), symbol
            observed = realized_stop_atr(
                entry_price=sc.plan.weighted_entry(), stop=sc.plan.plan_stop,
                atr=sc.atr_at_entry,
            )
            assert observed == pytest.approx(expected, abs=1e-4), symbol
            # 단일 leg 강등 = 계획 평단이 leg1 이라 rung 희석이 사라진다.
            assert len(sc.plan.legs) == 1, symbol
            assert sc.stop_atr_floor == pytest.approx(0.5), symbol


# -- safety-auditor S5-3 #4 / A7 계보 갭: 코호트·지평 revision 을 원장에 정직하게 각인 --
