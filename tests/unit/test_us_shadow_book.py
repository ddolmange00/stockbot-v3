"""U4 미장 shadow — catalog/scenario/book/journal 분기 전수 (원칙 H·실주문 0·네트워크 0)."""
from __future__ import annotations

import json
import math
from dataclasses import replace as _dc_replace
from datetime import UTC, datetime
from pathlib import Path
from typing import ClassVar

import pytest

from stockbot.execution import us_shadow_book as usb
from stockbot.execution.us_shadow_book import (
    UsEntryRiskGate,
    UsPendingLeg,
    UsShadowBook,
    market_from_excd,
    us_manage_params,
)
from stockbot.learning.us_trade_journal import UsTradeJournalWriter
from stockbot.markets.us.calendar.us_calendar import UsTradingCalendar
from stockbot.markets.us.us_cost_model import UsCostModel, realized_net_usd
from stockbot.markets.us.us_tick import us_tick_size
from stockbot.portfolio.capital_accounting import (
    NAV_BASIS_VERSION,
    ShadowSideTotals,
    compose_shadow_nav_krw,
)
from stockbot.position.models import ManageParams, PositionState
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
from stockbot.shared.contracts.event_reasons import describe_reason
from stockbot.shared.contracts.trade_journal import ExitReason, TradeEventType
from stockbot.strategies.us_catalog import US_STRATEGY_SEEDS, match_seed

# ── USD/KRW seam: 단위 테스트에 네트워크 0 ────────────────────────────────────
# 단일 장부 NAV(S2-B ②)는 실 판독기가 Yahoo ``KRW=X`` 를 때린다(SSOT = night_market). 러너를 태우는 테스트가
# 그것을 그대로 부르면 네트워크 의존·지연·플래키가 생기므로 모듈 기본 판독기를 고정값으로
# 바꾼다. 환율 3상(정상·부재·낡음) 분기는 ``fx_quote`` 인자를 **명시 주입**해 검증한다
# (인자가 이 기본값을 이긴다).
_TEST_USDKRW = (1350.0, "2026-07-10T18:00:00+00:00")
# 단일 장부의 명목자본(KRW). env 미설정 기본 = SHADOW_RISK_BUDGET_KRW(100,000) / 0.5% = 2,000만원
# (``shadow_lifecycle.nominal_equity_for_shadow_budget``). STR-2 이후 US 는 별도 명목자본이 없고
# 이 하나를 KR 과 나눠 쓴다(사이징 분모 = nav x 30% / FX).
_NOMINAL_KRW = 20_000_000.0


@pytest.fixture(autouse=True)
def _pin_usdkrw(monkeypatch):
    from stockbot.app import us_shadow_runner as _usr

    monkeypatch.setattr(_usr, "usdkrw_quote", lambda _now: _TEST_USDKRW)


_NOW_ISO = "2026-07-13T14:00:00+00:00"
_DATE = "2026-07-13"
REPO_ROOT = Path(__file__).resolve().parents[2]


def _observe(book, nav_krw, *, trading_date=_DATE):
    """``observe_nav`` 관측 1회 — peak 구성분을 KR 항으로만 채워 nav == 구성분 합이 되게 한다.

    (환율 재평가 분기는 ``TestSingleLedgerEntryGate`` 의 FX 이동 테스트가 잠근다.)
    """
    return book.observe_nav(
        nav_krw, trading_date=trading_date,
        kr_equity_krw=nav_krw, us_equity_usd=0.0, fx_rate=1.0,
    )


def _mk_book(path, **kwargs):
    """book 생성 1지점 — 러너와 **같은 관리 프로파일**(us_manage_params)로 조립한다.

    ``manage_params`` 는 기본값이 없다(조용한 기본 금지). 테스트가 각자 다른 프로파일로 책을
    만들면 여기서 잠그는 거동이 운영 거동이 아니게 되므로 주입 지점을 하나로 모은다. 파라미터를
    바꿔야 하는 테스트는 ``manage_params=`` 를 명시로 덮는다.
    """
    kwargs.setdefault("manage_params", us_manage_params(ManageParams()))
    return UsShadowBook(path, **kwargs)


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


# ── shadow book 수명주기 ───────────────────────────────────────────────────────


def _book(tmp_path, events):
    return _mk_book(tmp_path / "book.json", emit=events.append)


class TestShadowBook:
    def test_register_dedupes_symbol(self, tmp_path):
        events = []
        book = _book(tmp_path, events)
        sc = _scenario()
        assert book.register_scenarios([sc]) == 1
        assert book.register_scenarios([sc]) == 0          # 같은 심볼 재등록 skip
        assert len(book.pending) == 2                       # leg1 + leg2

    def test_marketable_limit_fills_at_observed_print_not_the_limit(self, tmp_path):
        """SB-4 churn 수리: 등록 후 첫 관측가가 이미 limit 아래(=놓일 때부터 marketable)면 실체결은
        관측가다 — limit 가(시장에 없던 위쪽 값)로 채우면 진입 즉시 가공 손실 + 허구 평단으로 본전
        스톱이 시장가 위에 서는 결정론 churn 이 된다(2026-09-02 PAA 실사고)."""
        events = []
        book = _book(tmp_path, events)
        sc = _scenario()
        book.register_scenarios([sc])
        leg1 = sc.plan.legs[0].trigger_price
        observed = leg1 - 0.01
        r = book.on_quote("NVDA", observed, now_iso=_NOW_ISO, trading_date=_DATE, excd="NAS")
        assert r.fills and "leg1" in r.fills[0]
        pos = book.positions["NVDA"]
        assert pos.qty == sc.plan.legs[0].qty and pos.avg_price == observed  # 관측가 체결
        assert pos.mfe_price == observed  # MFE 는 관측 프린트만(계획가 시딩 금지)
        types = [e.event_type for e in events]
        assert TradeEventType.ENTRY_SNAPSHOT in types and TradeEventType.FILL in types
        assert events[0].payload["market"] == "NASDAQ"

    def test_resting_limit_touched_from_above_fills_at_the_limit(self, tmp_path):
        """위→아래 관통(진짜 resting touch)은 limit 가 체결 유지(P-U4-1 보수 편향)."""
        events = []
        book = _book(tmp_path, events)
        sc = _scenario()
        book.register_scenarios([sc])
        leg1 = sc.plan.legs[0].trigger_price
        assert not book.on_quote("NVDA", leg1 + 0.5, now_iso=_NOW_ISO, trading_date=_DATE).fills
        r = book.on_quote("NVDA", leg1 - 0.05, now_iso=_NOW_ISO, trading_date=_DATE)
        assert r.fills
        assert book.positions["NVDA"].avg_price == leg1  # 관통 touch = limit 가

    def test_no_fill_above_limit(self, tmp_path):
        events = []
        book = _book(tmp_path, events)
        sc = _scenario()
        book.register_scenarios([sc])
        r = book.on_quote("NVDA", sc.plan.legs[0].trigger_price + 1.0,
                          now_iso=_NOW_ISO, trading_date=_DATE)
        assert not r.fills and not book.positions

    def test_leg2_fill_averages_down_by_plan(self, tmp_path):
        events = []
        book = _book(tmp_path, events)
        sc = _scenario()
        book.register_scenarios([sc])
        leg1, leg2 = sc.plan.legs
        book.on_quote("NVDA", leg1.trigger_price, now_iso=_NOW_ISO, trading_date=_DATE)
        # leg2 까지 관통 — 단 stop 위에서
        px = leg2.trigger_price
        assert px > sc.plan.plan_stop
        book.on_quote("NVDA", px, now_iso=_NOW_ISO, trading_date=_DATE)
        pos = book.positions["NVDA"]
        assert pos.qty == leg1.qty + leg2.qty
        expected_avg = (leg1.trigger_price * leg1.qty + leg2.trigger_price * leg2.qty) / pos.qty
        assert abs(pos.avg_price - expected_avg) < 1e-9

    def test_paa_churn_reproduction_locked_out(self, tmp_path):
        """2026-09-02 PAA 실사고(-$754.66 · 5회 반복) 재현 잠금 — 세 결함이 함께 닫혀야 한다:
        ①marketable leg 를 limit 가로 채우던 허구 체결 ②계획가 MFE 시딩이 2-leg 체결 순간 본전
        arm 문턱을 넘겨 스톱이 시장가 위에 서던 즉사 ③스톱아웃 뒤 같은 계획 재등록(재진입 루프)."""
        events = []
        book = _book(tmp_path, events)
        sc = _scenario()
        leg1, leg2 = sc.plan.legs
        book.register_scenarios([sc])

        # 사고 동형: 첫 관측가가 이미 leg1 아래(마켓터블) — 이어서 leg2 가 위→아래 관통.
        first = leg1.trigger_price - 0.01
        assert first > leg2.trigger_price
        book.on_quote("NVDA", first, now_iso=_NOW_ISO, trading_date=_DATE)
        book.on_quote("NVDA", leg2.trigger_price, now_iso=_NOW_ISO, trading_date=_DATE)
        pos = book.positions["NVDA"]
        # ①② 체결·MFE 가 관측 프린트 기반 → 허구 본전 arm 이 서지 않는다(스톱 = 계획 스톱 유지,
        #    시장가 위 스톱 없음). 구 코드는 여기서 breakeven_armed STOP_MOVED 가 났다.
        assert pos.mfe_price == first
        assert pos.stop == sc.plan.plan_stop
        assert pos.stop < leg2.trigger_price
        assert not [e for e in events if e.event_type == TradeEventType.STOP_MOVED]

        # 스톱아웃 → ③ 같은 계획은 재등록되지 않는다(계획 1회 실행 — 재진입 루프 차단).
        book.on_quote("NVDA", sc.plan.plan_stop - 0.01, now_iso=_NOW_ISO, trading_date=_DATE)
        assert "NVDA" not in book.positions
        assert book.register_scenarios([sc]) == 0
        assert not book.pending

        # 소비 원장은 재기동을 넘어 유지되고(영속 왕복), 다음 거래일 정리 때 함께 소거된다.
        reloaded = _mk_book(book.path, emit=events.append)
        assert sc.plan.plan_id in reloaded.consumed_plan_ids
        assert reloaded.register_scenarios([sc]) == 0
        reloaded.reap_expired_pending("2026-07-14")
        assert sc.plan.plan_id not in reloaded.consumed_plan_ids

    def test_plan_invalidation_reaps_before_fill(self, tmp_path):
        events = []
        book = _book(tmp_path, events)
        sc = _scenario()
        book.register_scenarios([sc])
        r = book.on_quote("NVDA", sc.plan.plan_stop - 0.01,
                          now_iso=_NOW_ISO, trading_date=_DATE)
        assert r.reaped and not book.pending and not book.positions  # 관통 = 사다리 전체 무효

    def test_stop_hit_closes_net_and_reaps_sibling_pending(self, tmp_path):
        events = []
        book = _book(tmp_path, events)
        sc = _scenario()
        book.register_scenarios([sc])
        leg1 = sc.plan.legs[0]
        book.on_quote("NVDA", leg1.trigger_price, now_iso=_NOW_ISO, trading_date=_DATE)
        stop_px = book.positions["NVDA"].stop
        # 다음 tick 에서 스톱 관통 관측(leg2 보다 아래) — 청산 + 잔여 pending reap
        r = book.on_quote("NVDA", stop_px, now_iso=_NOW_ISO, trading_date=_DATE)
        assert r.exits and "stop" in r.exits[0]
        assert not book.positions and not book.pending
        closed = [e for e in events if e.event_type == TradeEventType.TRADE_CLOSED]
        assert len(closed) == 1
        assert closed[0].payload["exit_reason"] == ExitReason.PROTECTIVE_STOP_HIT.value
        expected_fill = stop_px * (1.0 - UsCostModel().slippage_bps / 10_000.0)
        expect_net = realized_net_usd(
            leg1.trigger_price, expected_fill, leg1.qty, UsCostModel()
        )
        assert abs(closed[0].payload["net_usd"] - expect_net) < 1e-9
        assert abs(book.realized_net_usd_total - expect_net) < 1e-9
        assert closed[0].payload["pnl"]["realized_net_pnl_krw"] == pytest.approx(expect_net)
        exit_fill = [e for e in events if e.event_type == TradeEventType.FILL][-1]
        # v3 = seen_above 도입(8cd9a7b0) 이후의 정직 체결 모델 코호트(safety-auditor L4).
        assert exit_fill.payload["fill_model_revision"] == "us_last_touch_counterfactual.v3"
        assert exit_fill.payload["execution_condition"] == "STOP_MARKET_EXIT"

    def test_target_hit_fills_at_target_take_profit(self, tmp_path):
        events = []
        book = _book(tmp_path, events)
        sc = _scenario()
        book.register_scenarios([sc])
        book.on_quote("NVDA", sc.plan.legs[0].trigger_price, now_iso=_NOW_ISO, trading_date=_DATE)
        r = book.on_quote("NVDA", sc.target + 5.0, now_iso=_NOW_ISO, trading_date=_DATE)
        assert r.exits and "target" in r.exits[0]
        closed = next(e for e in events if e.event_type == TradeEventType.TRADE_CLOSED)
        assert closed.payload["exit_reason"] == ExitReason.TAKE_PROFIT.value
        assert closed.payload["exit_avg_fill_price_krw"] == sc.target  # 지정가 보수 기록

    def test_time_stop_via_injected_sessions(self, tmp_path):
        events = []
        book = _book(tmp_path, events)
        sc = _scenario(types=("GAP_FOLLOW",), capture=110.0)  # 갭업(anchor=prior_high)·time_stop=2
        book.register_scenarios([sc])
        book.on_quote("NVDA", sc.plan.legs[0].trigger_price, now_iso=_NOW_ISO, trading_date=_DATE)
        mid = (book.positions["NVDA"].stop + sc.target) / 2
        # G8: time-stop 은 **최하위 우선순위**(KR position_manager.py:40) — 이 틱은 MFE 가 arm_r 을
        # 넘겨 본전 래칫이 먼저 발화하므로 청산이 아니라 스톱 상향이다(그 자리서 time_stop 을 내면
        # 관리 격자의 우선순위가 깨진다).
        armed = book.on_quote("NVDA", mid, now_iso=_NOW_ISO, trading_date="2026-07-16",
                              sessions_held_fn=lambda d0, d1: 3)
        assert not armed.exits
        assert book.positions["NVDA"].stop == pytest.approx(sc.plan.legs[0].trigger_price)
        # 래칫이 이미 올라간 다음 틱에는 상향 후보가 없으니 time-stop 이 발화한다.
        r = book.on_quote("NVDA", mid, now_iso=_NOW_ISO, trading_date="2026-07-16",
                          sessions_held_fn=lambda d0, d1: 3)
        assert r.exits and "time_stop" in r.exits[0]

    def test_raise_stop_only_up(self, tmp_path):
        book = _book(tmp_path, [])
        sc = _scenario()
        book.register_scenarios([sc])
        book.on_quote("NVDA", sc.plan.legs[0].trigger_price, now_iso=_NOW_ISO, trading_date=_DATE)
        s0 = book.positions["NVDA"].stop
        assert not book.raise_stop("NVDA", s0 - 1.0)       # 하향 = 거부(불변식)
        assert book.positions["NVDA"].stop == s0
        assert book.raise_stop("NVDA", s0 + 1.0)
        assert book.positions["NVDA"].stop == s0 + 1.0

    def test_reap_expired_pending_and_persist_roundtrip(self, tmp_path):
        events = []
        book = _book(tmp_path, events)
        sc = _scenario()
        book.register_scenarios([sc])
        book.persist()
        book2 = _mk_book(tmp_path / "book.json", emit=events.append)
        assert len(book2.pending) == 2                      # 재기동 복구
        assert book2.reap_expired_pending("2026-07-14") == ["NVDA"]  # D-day 만료
        assert not book2.pending

    def test_garbage_price_is_noop(self, tmp_path):
        book = _book(tmp_path, [])
        sc = _scenario()
        book.register_scenarios([sc])
        r = book.on_quote("NVDA", float("nan"), now_iso=_NOW_ISO, trading_date=_DATE)
        assert not r.fills and not r.exits and len(book.pending) == 2

    def test_corrupt_book_fails_loud(self, tmp_path):
        (tmp_path / "book.json").write_text("{corrupt", encoding="utf-8")
        with pytest.raises(RuntimeError):
            _mk_book(tmp_path / "book.json")


# ── G8 관리 파리티: TP 사다리·본전 래칫·트레일 (KR 대칭) ─────────────────────────────
#
# 기준 시나리오(_scenario() 기본 = US-S02_52W_HIGH_PULLBACK) 실측 좌표:
#   leg1 99.0 x 102주 · leg2 97.0 · plan_stop 96.8 · target 104.5
#   R = 99.0 - 96.8 = 2.2  →  arm 99.77(+0.35R) · TP1 101.2(+1R) · TP2 103.4(+2R)


def _closed(events):
    return [e for e in events if e.event_type == TradeEventType.TRADE_CLOSED]


def _signals(events):
    return [e for e in events if e.event_type == TradeEventType.EXIT_SIGNAL]


class TestManageParity:
    """US 관리 프로파일 = KR ``ManageParams`` 에서 US 장부가 집행 못 하는 축만 끈 것.

    사다리 좌표(arm·TP1·TP2·트레일·구조 버퍼)는 KR 과 **같은 객체**라 값 복사본이 없다 —
    갈리는 필드 목록이 곧 계약이고, 그 밖의 필드가 갈리면 여기서 먼저 깨진다.
    """

    def test_us_profile_diverges_from_kr_only_on_unexecutable_axes(self):
        kr = ManageParams()
        us = usb.us_manage_params(kr)
        diverged = {
            name for name in vars(kr) if getattr(kr, name) != getattr(us, name)
        }
        # STR-3: ``promote_to_swing_enabled`` 축은 승격 어휘와 함께 삭제됐다.
        assert diverged == {
            "pyramid_max_adds", "rescenario_enabled", "strategy_remap_enabled",
        }
        assert us.pyramid_max_adds == 0
        # KR 상태머신 불변식(models.py:250) — armed 스톱이 TP1 을 선점하지 않는다.
        assert 0.0 <= us.lock_r <= us.arm_r < us.tp1_r < us.tp2_r

    def test_state_labels_are_verbatim_kr_position_state(self):
        assert PositionState.INITIAL_RISK.value == usb.US_STATE_INITIAL_RISK
        assert PositionState.TP1_LOCKED.value == usb.US_STATE_TP1_LOCKED
        assert PositionState.RUNNER.value == usb.US_STATE_RUNNER


class TestManageDelegation:
    """관리 판정은 KR ``PositionManager`` 가 내고 이 책은 **집행만** 한다(S2-B ①).

    복사 격자를 없앤 자리에 들어가는 잠금 3종: ①KR reason 어휘 전수 배정 ②같은 틱에서 KR 결정과
    책 상태의 1:1 일치 ③US 가 집행할 수 없는 제안의 정직한 거절.
    """

    def test_every_kr_manage_reason_is_assigned_an_execution_path(self):
        """``position_manager.py`` 의 reason 리터럴 전수 ⊆ 어댑터 배정표.

        미배정 reason 은 청산을 잃거나(FULL_EXIT 누락) 사유를 날조한다. KR 이 새 reason 을 만들면
        이 테스트가 먼저 깨진다 — 소스를 직접 읽으므로 사본 드리프트가 없다.

        범위 = **정적 리터럴 한정**(``reason="..."``). KR 이 유일하게 동적으로 만드는 사유는
        RESCENARIO 축(``reason=rs.reason`` — position_manager.py:667·675)인데, 그 분기는
        ``p.rescenario_enabled`` 아래에만 있고 US 프로파일이 ``rescenario_enabled=False`` 로
        끄므로(us_manage_params) US 책에 도달하지 않는다. 그 전제가 바뀌면
        ``test_us_manage_params_disables_actions_the_book_cannot_execute`` 가 먼저 깨진다.
        """
        import re
        from pathlib import Path

        import stockbot.position.position_manager as pm

        literals = set(re.findall(
            r'reason="([a-z0-9_]+)"',
            Path(pm.__file__).read_text(encoding="utf-8"),
        ))
        assert len(literals) >= 16, f"reason 스캔이 비었다(정규식 드리프트?): {literals}"
        assigned = (
            set(usb._MANAGE_FULL_EXIT_REASONS)
            | set(usb._MANAGE_PARTIAL_LEGS)
            | usb._MANAGE_NON_EXIT_REASONS
            | usb._MANAGE_UNEXECUTABLE_REASONS
            | {usb._MANAGE_STOP_HIT_REASON}
        )
        assert literals <= assigned, f"미배정 KR manage reason: {sorted(literals - assigned)}"
        # 역방향: 배정표에 KR 이 더는 내지 않는 죽은 어휘가 남지 않는다.
        assert assigned <= literals, f"KR 에 없는 reason 배정: {sorted(assigned - literals)}"

    def test_reverse_signal_keeps_the_kr_exit_vocabulary(self):
        """같은 판정기가 낸 같은 청산이 시장별로 다른 사유로 박히면 코호트가 둘로 갈린다."""
        from stockbot.learning.exit_attribution.exit_reason_map import map_exit_reason

        kr = map_exit_reason("reverse_signal", 100.0, 100.0)
        assert kr is not None
        assert usb._MANAGE_FULL_EXIT_REASONS["reverse_signal"][0] is kr.exit_reason
        assert usb._MANAGE_FULL_EXIT_REASONS["reverse_signal"][0] is ExitReason.REVERSE_SIGNAL

    def test_us_manage_params_disables_actions_the_book_cannot_execute(self):
        p = usb.us_manage_params(ManageParams())
        assert p.pyramid_max_adds == 0
        assert p.rescenario_enabled is False
        assert p.strategy_remap_enabled is False
        # 파리티 축(giveback·역신호·구조 raise·트레일 보류·동적 TP)은 KR 기본 그대로다.
        kr = ManageParams()
        assert (p.giveback_arm_r, p.giveback_frac) == (kr.giveback_arm_r, kr.giveback_frac)
        assert p.reverse_signal_enabled == kr.reverse_signal_enabled
        assert p.structure_lo_raise_enabled == kr.structure_lo_raise_enabled
        assert p.trail_defer_enabled == kr.trail_defer_enabled
        assert p.dynamic_tp_enabled == kr.dynamic_tp_enabled

    def test_book_state_equals_the_kr_decision_on_every_tick(self, tmp_path):
        """arm → TP1 → TP2 → 트레일 → giveback 전 구간에서 KR 결정 == 책 상태.

        매 틱 **먼저** 같은 스냅샷으로 ``PositionManager.manage`` 를 직접 돌린 뒤 ``on_quote`` 를
        호출해, 상태/스톱/청산 수량이 그 결정과 한 자리도 어긋나지 않음을 본다. (책이 KR 을
        호출한다는 사실이 아니라 **결과가 같다**는 사실을 잠근다.)
        """
        from stockbot.position.models import ManageContext
        from stockbot.position.position_manager import PositionManager

        params = us_manage_params(ManageParams())
        manager = PositionManager(params)
        events = []
        book = _mk_book(tmp_path / "book.json", emit=events.append)
        sc = _scenario()
        book.register_scenarios([sc])
        book.on_quote("NVDA", sc.plan.legs[0].trigger_price,
                      now_iso=_NOW_ISO, trading_date=_DATE, excd="NAS")

        seen_actions = []
        for price in (99.8, 101.5, 103.5, 101.6):
            pos = book.positions["NVDA"]
            # on_quote 는 판정 前에 excursion·구조 입력을 갱신한다 — 같은 입력을 미리 먹인다.
            expected_mfe = max(pos.mfe_price, price)
            snapshot = usb.UsShadowBook._manage_snapshot(
                _dc_replace(pos, mfe_price=expected_mfe)
            )
            decision = manager.manage(
                snapshot,
                ManageContext(last_price=price, data_ok=True, bars_held=None,
                              live_swing_low=pos.runner_swing_low),
            )
            seen_actions.append(decision.reason)
            before_closed = pos.closed_qty_sum

            book.on_quote("NVDA", price, now_iso=_NOW_ISO, trading_date=_DATE)

            if decision.new_state.value == "exited":
                assert "NVDA" not in book.positions
                assert pos.closed_qty_sum - before_closed == decision.exit_qty
                continue
            live = book.positions["NVDA"]
            assert live.state == decision.new_state.value
            assert live.stop == pytest.approx(decision.new_stop_loss)
            assert live.qty == decision.new_qty_open
            assert live.closed_qty_sum - before_closed == decision.exit_qty
        assert seen_actions == [
            "breakeven_armed", "tp1_partial_breakeven_stop",
            "tp2_partial_start_trail", "giveback",
        ]
        # giveback 은 KR 파리티로 **새로 들어온** 이익보호 청산이다 — 원장 사유가 전용 값이다.
        assert _closed(events)[0].payload["exit_reason"] == ExitReason.GIVEBACK_EXIT.value

    def test_manage_snapshot_matches_a_hand_built_position_field_by_field(self, tmp_path):
        """스냅샷 번역표를 **필드 단위**로 잠근다(위 워크는 판정 결과만 본다).

        위 ``test_book_state_equals_the_kr_decision_on_every_tick`` 은 같은 함수로 기대값을
        만들기 때문에 번역이 통째로 틀려도 같이 틀린다(거짓위안). 여기서는 US 포지션 필드에서
        손으로 조립한 ``Position`` 과 대조해 각 좌표의 출처를 고정한다.
        """
        from dataclasses import asdict

        from stockbot.position.models import Position

        book = _mk_book(tmp_path / "book.json")
        sc = _scenario()
        book.register_scenarios([sc])
        book.on_quote("NVDA", sc.plan.legs[0].trigger_price,
                      now_iso=_NOW_ISO, trading_date=_DATE, excd="NAS")
        book.on_quote("NVDA", 101.5, now_iso=_NOW_ISO, trading_date=_DATE)   # TP1 = 부분청산
        book.on_quote("NVDA", 101.0, now_iso=_NOW_ISO, trading_date=_DATE)   # 되돌림 관측
        pos = book.positions["NVDA"]
        assert pos.closed_qty_sum > 0 and pos.mae_price > 0 and pos.swing_low_at_entry is None

        snapshot = usb.UsShadowBook._manage_snapshot(pos)

        expected = Position(
            run_id=pos.trade_id,
            symbol="NVDA",
            entry_price=pos.avg_price,
            initial_stop=pos.initial_stop,
            per_share_risk=pos.avg_price - pos.initial_stop,
            qty_initial=pos.qty + pos.closed_qty_sum,
            qty_open=pos.qty,
            current_stop=pos.stop,
            high_water_price=pos.mfe_price,          # 진입 후 평단 위로 갔으므로 MFE 그대로
            state=PositionState(pos.state),
            strategy_id=None,                        # US 전략 id 는 KR 레지스트리에 없다
            structure_lo=pos.swing_low_at_entry,
            atr_at_entry=pos.atr_at_entry,
            target_at_entry=sc.target,
            low_water_price=pos.mae_price,
        )
        assert asdict(snapshot) == asdict(expected)
        # 번역이 필요한 두 좌표의 출처를 명시로 한 번 더 못 박는다(위 dict 비교의 해설).
        assert snapshot.high_water_price == pytest.approx(max(pos.mfe_price, pos.avg_price))
        assert snapshot.qty_initial == pos.qty + pos.closed_qty_sum
        assert snapshot.low_water_price == pytest.approx(pos.mae_price)
        assert snapshot.target_at_entry == pytest.approx(pos.target)

    def test_unexecutable_proposal_is_refused_with_a_receipt(self, tmp_path, monkeypatch):
        """US book 에 집행 경로가 없는 제안(ADD)은 조용히 홀드하지 않고 영수증을 남긴다.

        운영 프로파일에서 ADD 는 **두 겹으로** 도달 불가다: ①``us_manage_params`` 의
        ``pyramid_max_adds=0`` ②US 는 판정 前에 ``mfe_price`` 를 관측가로 갱신하므로 KR 피라미딩의
        "이번 틱이 신고가" 조건(``price > high_water``)이 구조적으로 거짓이다. 그래도 dispatch 는
        잠근다 — 프로파일 오조립으로 제안이 들어오면 원장을 건드리지 않고 사실을 남겨야 한다.
        """
        from stockbot.position.models import PositionAction

        events = []
        book = _mk_book(tmp_path / "book.json", emit=events.append)
        sc = _scenario()
        book.register_scenarios([sc])
        book.on_quote("NVDA", sc.plan.legs[0].trigger_price,
                      now_iso=_NOW_ISO, trading_date=_DATE, excd="NAS")
        pos = book.positions["NVDA"]
        stop_before, qty_before, events_before = pos.stop, pos.qty, len(events)

        real_manage = book._manager.manage
        monkeypatch.setattr(
            book._manager, "manage",
            lambda position, ctx: _dc_replace(
                real_manage(position, ctx),
                action=PositionAction.ADD, reason="pyramid_add", add_qty=10,
            ),
        )
        rep = book.on_quote("NVDA", 100.0, now_iso=_NOW_ISO, trading_date=_DATE)

        assert rep.rejects == ["NVDA manage_action_unsupported:add"]
        assert (pos.stop, pos.qty) == (stop_before, qty_before)   # 상태 무변경
        assert not rep.exits and len(events) == events_before      # 원장 무변경

    def test_corrupt_position_state_skips_the_grid_with_a_receipt(self, tmp_path):
        """KR 계약을 못 세우는 손상 상태는 관리 격자를 평가하지 않고 사실을 각인한다."""
        events = []
        book = _mk_book(tmp_path / "book.json", emit=events.append)
        sc = _scenario()
        book.register_scenarios([sc])
        book.on_quote("NVDA", sc.plan.legs[0].trigger_price,
                      now_iso=_NOW_ISO, trading_date=_DATE, excd="NAS")
        pos = book.positions["NVDA"]
        pos.state = "not_a_state"
        stop_before = pos.stop

        rep = book.on_quote("NVDA", 101.5, now_iso=_NOW_ISO, trading_date=_DATE)  # TP1 좌표

        assert rep.rejects == ["NVDA manage_position_invariant"]
        assert not rep.exits and pos.stop == stop_before and pos.qty == 102


class TestManageLadder:
    def _opened(self, tmp_path):
        events = []
        book = _book(tmp_path, events)
        sc = _scenario()
        book.register_scenarios([sc])
        book.on_quote("NVDA", sc.plan.legs[0].trigger_price,
                      now_iso=_NOW_ISO, trading_date=_DATE, excd="NAS")
        return book, events, sc

    def test_full_life_tp1_partial_breakeven_trail_then_final(self, tmp_path):
        """TP1 부분익절 → 잔량 본전 래칫 → TP2 → 트레일 상승 → 최종 청산 폐회로."""
        book, events, _sc = self._opened(tmp_path)
        pos = book.positions["NVDA"]
        entry, r = 99.0, 2.2
        assert (pos.qty, pos.avg_price, pos.state) == (102, entry, "initial_risk")

        # ① TP1(101.2) 관통 — 열린 수량의 40% = 40주를 **지정가**로 덜고 잔량 스톱을 본전으로.
        rep = book.on_quote("NVDA", 101.5, now_iso=_NOW_ISO, trading_date=_DATE)
        assert rep.exits == ["NVDA tp1_partial40@101.2"]
        assert (pos.qty, pos.state) == (62, "tp1_locked")
        assert pos.stop == pytest.approx(entry)          # 본전 래칫(96.8 → 99.0)
        assert pos.closed_qty_sum == 40
        # KR reap ②: INITIAL_RISK 이탈 → 미체결 사다리 leg 소멸(익절 후 계획 2차 재매수 금지)
        assert not book.pending and rep.reaped == ["NVDA tp1_state_exit"]
        assert not _closed(events)                        # 아직 열린 trade

        # ② TP2(103.4) 관통 — 잔량의 절반 31주 + 트레일 개시(스톱 = 최고관측가 - 1R)
        rep = book.on_quote("NVDA", 103.5, now_iso=_NOW_ISO, trading_date=_DATE)
        assert rep.exits == ["NVDA tp2_partial31@103.4"]
        assert (pos.qty, pos.state) == (31, "runner")
        assert pos.stop == pytest.approx(103.5 - r)

        # ③ RUNNER 트레일 — 고점 갱신마다 상향만
        book.on_quote("NVDA", 104.2, now_iso=_NOW_ISO, trading_date=_DATE)
        assert pos.stop == pytest.approx(104.2 - r)

        # ④ 계획 target 도달 → 잔량 전량 청산. TRADE_CLOSED 는 **모든 leg 누적**을 요약한다.
        rep = book.on_quote("NVDA", 104.6, now_iso=_NOW_ISO, trading_date=_DATE)
        assert rep.exits == ["NVDA target@104.5"]
        assert "NVDA" not in book.positions
        closed = _closed(events)
        assert len(closed) == 1
        payload = closed[0].payload
        assert payload["closed_qty"] == 102                      # 40 + 31 + 31
        assert payload["exit_tier"] == "FINAL"
        assert payload["exit_reason"] == ExitReason.TAKE_PROFIT.value
        expected_vwap = (40 * 101.2 + 31 * 103.4 + 31 * 104.5) / 102
        assert payload["exit_avg_fill_price_krw"] == pytest.approx(expected_vwap)
        # net 은 leg 단위 비용 계상의 합(TAF cap 이 per-trade 라 leg 별 호출이 정직)
        cost = UsCostModel()
        expect_net = sum(
            realized_net_usd(entry, px, qty, cost)
            for px, qty in ((101.2, 40), (103.4, 31), (104.5, 31))
        )
        assert payload["net_usd"] == pytest.approx(expect_net)
        assert book.realized_net_usd_total == pytest.approx(expect_net)
        assert payload["pnl"]["realized_net_pnl_krw"] == pytest.approx(expect_net)

    def test_entry_stamps_feed_chandelier_and_ratcheting_structure_trail(self, tmp_path):
        kr = ManageParams()
        events = []
        book = _book(tmp_path, events)
        scenario = _scenario(atr=0.2, support=97.5)
        book.register_scenarios([scenario])
        book.on_quote(
            "NVDA", scenario.plan.legs[0].trigger_price,
            now_iso=_NOW_ISO, trading_date=_DATE, excd="NAS",
        )
        pos = book.positions["NVDA"]
        assert pos.atr_at_entry == 0.2
        assert pos.swing_low_at_entry == pos.runner_swing_low == 97.5
        entry = next(event for event in events if event.event_type == TradeEventType.ENTRY_SNAPSHOT)
        assert entry.payload["feature_snapshot"]["entry_meta"]["atr_at_entry"] == 0.2
        assert entry.payload["feature_snapshot"]["entry_meta"]["swing_low_at_entry"] == 97.5

        book.on_quote("NVDA", 101.5, now_iso=_NOW_ISO, trading_date=_DATE)  # TP1
        book.on_quote(
            "NVDA", 103.5, now_iso=_NOW_ISO, trading_date=_DATE,
            live_swing_low=103.2,
        )  # TP2 전이
        assert pos.state == usb.US_STATE_RUNNER
        assert pos.runner_swing_low == 103.2
        # TP2 **전이** 스톱은 fixed-R·Chandelier 결합까지다(KR position_manager 5 단은 trail_stop 에
        # structure_lo 를 넘기지 않는다). 구조항은 다음 RUNNER 틱(6 단)이 접는다 — 위임 전에는 US 가
        # 이 한 틱을 앞당겨 조였다(사본 격자의 유일한 거동 차이).
        assert pos.stop == pytest.approx(103.5 - kr.chandelier_mult * 0.2)

        # 다음 RUNNER 틱: 확정 스윙(103.2)이 마크 아래라 구조항이 접힌다.
        book.on_quote(
            "NVDA", 103.4, now_iso=_NOW_ISO, trading_date=_DATE,
            live_swing_low=102.0,
        )
        assert pos.runner_swing_low == 103.2          # 더 낮은 스윙은 승격되지 않는다
        assert pos.stop == pytest.approx(
            103.2 - ManageParams().runner_structure_buffer_atr_mult * 0.2
        )

        # 더 낮은 후속 스윙은 구조 트레일을 느슨하게 만들 수 없다(raise-only).
        prior_stop = pos.stop
        book.on_quote(
            "NVDA", 103.3, now_iso=_NOW_ISO, trading_date=_DATE,
            live_swing_low=101.0,
        )
        assert pos.runner_swing_low == 103.2
        assert pos.stop == prior_stop

    def test_every_exit_leg_stamps_tier_and_reason(self, tmp_path):
        book, events, _ = self._opened(tmp_path)
        for px in (101.5, 103.5, 104.6):
            book.on_quote("NVDA", px, now_iso=_NOW_ISO, trading_date=_DATE)
        assert [(e.payload["exit_tier"], e.payload["exit_qty"], e.payload["remaining_qty"])
                for e in _signals(events)] == [("TP1", 40, 62), ("TP2", 31, 31), ("FINAL", 31, 0)]
        assert {e.payload["exit_reason"] for e in _signals(events)} == {
            ExitReason.TAKE_PROFIT.value
        }
        # 청산 FILL 도 같은 티어를 들고 간다(원장 한 줄만 봐도 어느 단인지 판독 가능)
        exit_fills = [
            e for e in events
            if e.event_type == TradeEventType.FILL and "exit_tier" in e.payload
        ]
        assert [e.payload["exit_tier"] for e in exit_fills] == ["TP1", "TP2", "FINAL"]
        assert [e.payload["qty"] for e in exit_fills] == [40, 31, 31]

    def test_pre_tp1_breakeven_arm_ratchets_and_disarms_doomed_ladder_leg(self, tmp_path):
        """MFE 가 arm_r(0.35R) 에 닿으면 TP1 전에 본전 스톱을 무장하고, 그 스톱 아래로 내려간
        미체결 leg(체결 즉시 스톱아웃 예정 매수)을 취소한다 — KR 래칫 disarm 게이트 대칭."""
        book, events, _ = self._opened(tmp_path)
        pos = book.positions["NVDA"]
        assert [p.price for p in book.pending] == [97.0]     # 계획 2차 대기 중

        rep = book.on_quote("NVDA", 99.8, now_iso=_NOW_ISO, trading_date=_DATE)  # +0.36R
        assert pos.stop == pytest.approx(99.0) and pos.state == "initial_risk"
        assert not book.pending and rep.reaped == ["NVDA stop_ratchet_above_leg"]
        # 계획 무효화가 아니다 — 관심종목을 지우는 축(invalidated_symbols)에 넣지 않는다.
        assert not rep.invalidated_symbols
        moved = [e for e in events if e.event_type == TradeEventType.STOP_MOVED]
        assert len(moved) == 1
        assert moved[0].payload["reason"] == "breakeven_armed"
        assert moved[0].payload["prev_stop"] == pytest.approx(96.8)

    def test_ladder_add_never_arms_a_stop_above_the_market(self, tmp_path):
        """SB-4 churn 수리(구 "KR 승계 성질" 잠금의 명시 개정 — 2026-09-02 PAA 실사고): 2차 체결로
        평단이 내려가 MFE 문턱을 넘어도 **잠금 레벨이 현재가 아래일 때만** arm 한다. 현재가 위
        스톱은 본전 잠금이 아니라 다음 틱 강제 손실을 BREAKEVEN 으로 라벨하는 것이다. 현재가가
        잠금 레벨을 회복하면 그때 정상 arm 되고, 그 전까지는 계획 스톱이 계속 보호한다."""
        book, events, sc = self._opened(tmp_path)
        book.on_quote("NVDA", sc.plan.legs[1].trigger_price,   # 97.0 = 계획 2차 체결
                      now_iso=_NOW_ISO, trading_date=_DATE)
        pos = book.positions["NVDA"]
        assert (pos.qty, pos.avg_price) == (204, 98.0)
        assert pos.mfe_price == 99.0
        # 현재가(97.0) < 잠금 레벨(98.0) → arm 금지: 스톱은 계획 스톱 그대로, 즉사 없음.
        assert pos.stop == sc.plan.plan_stop
        assert not [e for e in events if e.event_type == TradeEventType.STOP_MOVED]
        # 현재가가 잠금 레벨을 회복하면 그때 arm — 이후 되돌림은 정직한 본전 스톱아웃이다.
        book.on_quote("NVDA", 98.5, now_iso=_NOW_ISO, trading_date=_DATE)
        assert book.positions["NVDA"].stop == pytest.approx(98.0)  # 본전 arm(현재가 아래)
        rep = book.on_quote("NVDA", 97.5, now_iso=_NOW_ISO, trading_date=_DATE)
        assert rep.exits == ["NVDA stop@97.5"]
        assert _closed(events)[0].payload["exit_reason"] == (
            ExitReason.BREAKEVEN_STOP_HIT.value
        )

    def test_arm_never_preempts_tp1(self, tmp_path):
        """arm 분기는 ``last < tp1`` 가드가 있어 TP1 을 선점하지 못한다(KR 3.5 verbatim)."""
        book, _events, _ = self._opened(tmp_path)
        rep = book.on_quote("NVDA", 101.2, now_iso=_NOW_ISO, trading_date=_DATE)
        assert rep.exits == ["NVDA tp1_partial40@101.2"]
        assert book.positions["NVDA"].state == "tp1_locked"

    def test_breakeven_stop_hit_is_classified_apart_from_protective(self, tmp_path):
        book, events, _ = self._opened(tmp_path)
        book.on_quote("NVDA", 99.8, now_iso=_NOW_ISO, trading_date=_DATE)   # 본전 arm
        book.on_quote("NVDA", 98.9, now_iso=_NOW_ISO, trading_date=_DATE)   # 본전 스톱 관통
        assert _closed(events)[0].payload["exit_reason"] == (
            ExitReason.BREAKEVEN_STOP_HIT.value
        )

    def test_trailing_stop_hit_after_tp2_is_classified_trailing(self, tmp_path):
        book, events, _ = self._opened(tmp_path)
        book.on_quote("NVDA", 101.5, now_iso=_NOW_ISO, trading_date=_DATE)  # TP1
        book.on_quote("NVDA", 104.0, now_iso=_NOW_ISO, trading_date=_DATE)  # TP2 + 트레일
        stop = book.positions["NVDA"].stop
        book.on_quote("NVDA", stop, now_iso=_NOW_ISO, trading_date=_DATE)
        payload = _closed(events)[0].payload
        assert payload["exit_reason"] == ExitReason.TRAILING_STOP_HIT.value
        assert payload["closed_qty"] == 102                 # 부분 leg 포함 전량 회수

    # ── R4: 본전 라벨 경계 톨러런스(KR SSOT 파리티) ──────────────────────────────────
    # KR ``exit_reason_map._at_or_above_breakeven`` 는 ``>=`` OR ``isclose(1e-9)`` 로 판정하는데
    # US 는 맨 ``>=`` 였다. 정확히 평단에 선 arm(lock_r=0)이 평단 재계산의 마지막 자리 오차로
    # 탈락하면 **같은 사건이 KR 에선 BREAKEVEN, US 에선 TRAILING** 으로 갈린다(라벨 이원화 →
    # 청산 사유별 집계가 시장마다 다른 뜻이 된다).
    def test_breakeven_label_tolerates_a_float_epsilon_below_the_average(self, tmp_path):
        from dataclasses import replace as _replace

        book, _events, _ = self._opened(tmp_path)
        book.on_quote("NVDA", 99.8, now_iso=_NOW_ISO, trading_date=_DATE)   # 본전 arm
        pos = book.positions["NVDA"]
        assert pos.state == "initial_risk"
        # 평단 바로 아래 1 ULP(= 부동소수 마지막 자리) — 사람 눈에는 같은 값, 맨 >= 로는 탈락.
        epsilon_below = math.nextafter(pos.avg_price, 0.0)
        assert epsilon_below < pos.avg_price
        assert UsShadowBook._stop_exit_reason(
            _replace(pos, stop=epsilon_below)
        ) == ExitReason.BREAKEVEN_STOP_HIT

    def test_breakeven_label_still_excludes_a_stop_genuinely_below_the_average(self, tmp_path):
        """톨러런스가 라벨을 헐겁게 만들지 않는다: 진짜 평단 아래 스톱(구조 트레일)은 손실이다."""
        from dataclasses import replace as _replace

        book, _events, _ = self._opened(tmp_path)
        book.on_quote("NVDA", 99.8, now_iso=_NOW_ISO, trading_date=_DATE)
        pos = book.positions["NVDA"]
        assert UsShadowBook._stop_exit_reason(
            _replace(pos, stop=pos.avg_price - 0.01)
        ) == ExitReason.TRAILING_STOP_HIT

    def test_stop_never_moves_down_on_any_path(self, tmp_path):
        """스톱 하향 금지(불변식) — 직접 호출·되돌림 트레일 양쪽."""
        book, _events, _ = self._opened(tmp_path)
        book.on_quote("NVDA", 101.5, now_iso=_NOW_ISO, trading_date=_DATE)  # TP1 → 99.0
        book.on_quote("NVDA", 104.0, now_iso=_NOW_ISO, trading_date=_DATE)  # TP2 → 트레일
        pos = book.positions["NVDA"]
        high_stop = pos.stop
        assert not book.raise_stop("NVDA", high_stop - 0.01)   # 명시 하향 = 거부
        assert not book.raise_stop("NVDA", high_stop)          # 동일값도 상향 아님
        # 되돌림 틱: 고점이 안 오르면 트레일 후보가 낮아져도 스톱은 그대로(raise-only 클램프).
        # 반납폭은 giveback 문턱(고점 대비 40%) **아래**로 고른다 — 그 위는 이익보호 청산 구간이라
        # 트레일 판정이 아니라 청산 판정을 보게 된다(아래 전용 테스트가 그쪽을 잠근다).
        book.on_quote("NVDA", 103.9, now_iso=_NOW_ISO, trading_date=_DATE)
        assert "NVDA" in book.positions
        assert pos.stop == pytest.approx(high_stop)

    def test_giveback_exit_protects_a_winner_that_hands_back_the_excursion(self, tmp_path):
        """KR 파리티로 들어온 이익보호 청산(M-3): MFE>=1R 뒤 고점 대비 40% 반납 = 잔량 전량.

        위임 이전 US 격자에는 이 단이 없어 승자가 트레일 스톱까지 흘러내렸다.
        """
        book, events, _ = self._opened(tmp_path)
        book.on_quote("NVDA", 101.5, now_iso=_NOW_ISO, trading_date=_DATE)   # TP1
        book.on_quote("NVDA", 103.5, now_iso=_NOW_ISO, trading_date=_DATE)   # TP2 → 스톱 101.3
        assert book.positions["NVDA"].stop == pytest.approx(101.3)

        # 고점 103.5 · 진입 99.0 → 반납률 (103.5-101.6)/4.5 = 42% >= 40%, 스톱(101.3)은 미관통.
        rep = book.on_quote("NVDA", 101.6, now_iso=_NOW_ISO, trading_date=_DATE)

        assert rep.exits == ["NVDA giveback@101.6"]
        assert "NVDA" not in book.positions
        assert _closed(events)[0].payload["exit_reason"] == ExitReason.GIVEBACK_EXIT.value

    def test_partial_exit_only_shrinks_remaining_risk(self, tmp_path):
        """부분익절 후 잔량 at-risk 는 축소만 된다(수량 ↓ · 스톱 ↑)."""
        book, _events, _ = self._opened(tmp_path)
        pos = book.positions["NVDA"]
        before = pos.qty * (pos.avg_price - pos.stop)
        book.on_quote("NVDA", 101.5, now_iso=_NOW_ISO, trading_date=_DATE)
        after = pos.qty * max(0.0, pos.avg_price - pos.stop)
        assert after == 0.0 < before                       # 본전 래칫이라 잔량 리스크 0
        # 포트폴리오 heat 집계는 **진입 시점에 동결된 1R**(KR ``_open_risk_committed_krw`` 규약)
        # 이라 스톱 상향으로 0 이 되지 않는다 — 현재 스톱 기준이면 스톱을 올릴수록 분모가 줄어
        # 같은 포트폴리오가 KR 보다 더 많은 신규 등록을 허용한다.
        frozen_risk = pos.qty * pos.per_share_risk()
        assert frozen_risk > 0.0
        assert book.aggregate_open_risk_usd() == pytest.approx(frozen_risk)

    def test_poll_gap_that_pierces_stop_books_a_stop_not_a_target(self, tmp_path):
        """폴 갭 보수성: 폴 사이에 target 을 찍고 스톱 아래로 되돌아온 경로는 **관측되지 않는다**.

        관측된 것은 스톱 아래 가격 하나뿐이므로 보호 청산으로 기록하고, 보지 못한 고가를 target
        체결로 날조하지 않는다. 체결가도 스톱 레벨이 아니라 (더 나쁜) 관측가다.
        """
        book, events, sc = self._opened(tmp_path)
        gap_px = sc.plan.plan_stop - 3.0            # 스톱을 관통해 갭다운한 관측가
        rep = book.on_quote("NVDA", gap_px, now_iso=_NOW_ISO, trading_date=_DATE)
        assert rep.exits == [f"NVDA stop@{gap_px}"]
        payload = _closed(events)[0].payload
        assert payload["exit_reason"] == ExitReason.PROTECTIVE_STOP_HIT.value
        assert payload["exit_avg_fill_price_krw"] < sc.plan.plan_stop
        exit_fill = [e for e in events if e.event_type == TradeEventType.FILL][-1]
        assert exit_fill.payload["gap_through"] is True

    def test_target_in_one_poll_takes_the_whole_lot_without_fabricating_a_ladder(self, tmp_path):
        """한 폴에서 target 까지 관통 = 계획 최종 좌표가 사다리를 선점(전량 청산·leg 1개)."""
        book, events, sc = self._opened(tmp_path)
        rep = book.on_quote("NVDA", sc.target + 2.0, now_iso=_NOW_ISO, trading_date=_DATE)
        assert rep.exits == ["NVDA target@104.5"]
        assert [e.payload["exit_tier"] for e in _signals(events)] == ["FINAL"]
        assert _closed(events)[0].payload["closed_qty"] == 102

    def test_scale_out_that_takes_the_whole_lot_finalizes_the_trade(self, tmp_path):
        """비율이 전량을 덜어내면 그 leg 이 최종 leg 이다(잔량 0 포지션을 남기지 않는다)."""
        events = []
        book = _mk_book(
            tmp_path / "book.json", emit=events.append,
            manage_params=_dc_replace(us_manage_params(ManageParams()), tp1_fraction=1.0),
        )
        sc = _scenario()
        book.register_scenarios([sc])
        book.on_quote("NVDA", sc.plan.legs[0].trigger_price,
                      now_iso=_NOW_ISO, trading_date=_DATE, excd="NAS")
        book.on_quote("NVDA", 101.5, now_iso=_NOW_ISO, trading_date=_DATE)
        assert "NVDA" not in book.positions and not book.pending
        payload = _closed(events)[0].payload
        assert (payload["closed_qty"], payload["exit_tier"]) == (102, "TP1")

    def test_legacy_book_file_restores_and_manages(self, tmp_path):
        """구 book 파일(관리 필드 부재) → 기본값 복원 후 사다리가 정상 동작(하위호환)."""
        book, _events, sc = self._opened(tmp_path)
        book.persist()
        doc = json.loads((tmp_path / "book.json").read_text(encoding="utf-8"))
        legacy_keys = {
            "trade_id", "symbol", "strategy_id", "playbook", "qty", "avg_price", "stop",
            "initial_stop", "target", "time_stop_sessions", "entry_trading_date", "entry_ts",
            "market", "mfe_price", "mae_price", "last_price", "last_quote_trading_date",
            "entry_arrival_price", "entry_arrival_notional", "entry_filled_qty",
            "initial_risk_per_share", "target_qty", "approval_lineage",
        }
        doc["positions"]["NVDA"] = {
            k: v for k, v in doc["positions"]["NVDA"].items() if k in legacy_keys
        }
        doc["pending"] = [
            {k: v for k, v in leg.items() if k != "external_context"} for leg in doc["pending"]
        ]
        (tmp_path / "book.json").write_text(json.dumps(doc), encoding="utf-8")

        events2 = []
        restored = _mk_book(tmp_path / "book.json", emit=events2.append)
        pos = restored.positions["NVDA"]
        assert (pos.state, pos.closed_qty_sum, pos.stop_move_seq) == ("initial_risk", 0, 0)
        rep = restored.on_quote("NVDA", 101.5, now_iso=_NOW_ISO, trading_date=_DATE)
        assert rep.exits == ["NVDA tp1_partial40@101.2"]
        assert pos.stop == pytest.approx(sc.plan.legs[0].trigger_price)

    def test_partial_exits_round_trip_through_the_kr_reader(self, tmp_path):
        """부분익절 leg 을 실은 원장도 KR 조립기가 1 trade 로 복원한다(공유 계약 무회귀)."""
        from stockbot.learning.measurement.shadow_trade_summary import load_shadow_closed_trades

        journal = UsTradeJournalWriter(tmp_path, session_date=_DATE)
        book = _mk_book(tmp_path / "book.json", emit=journal.emit)
        sc = _scenario()
        book.register_scenarios([sc])
        book.on_quote("NVDA", sc.plan.legs[0].trigger_price, now_iso=_NOW_ISO,
                      trading_date=_DATE, excd="NAS")
        for px in (101.5, 103.5, 104.6):
            book.on_quote("NVDA", px, now_iso=_NOW_ISO, trading_date=_DATE)
        trades = load_shadow_closed_trades(tmp_path)
        assert len(trades) == 1
        t = trades[0]
        assert t.status.value == "CLOSED"
        assert t.outcome is not None and t.outcome.closed_qty == 102
        assert t.outcome.exit_tier.value == "FINAL"
        # 진입 1 leg + 청산 3 leg 이 전부 fills[] 로 보존된다(부분체결 이력 유실 0)
        assert [f.qty for f in t.fills] == [102, 40, 31, 31]


# ── journal + KR 리더 round-trip (계약 실증 — mock 아님) ─────────────────────────


class TestJournalRoundTrip:
    def test_events_parse_back_via_kr_closed_trade_builder(self, tmp_path):
        from stockbot.learning.measurement.shadow_trade_summary import load_shadow_closed_trades

        journal = UsTradeJournalWriter(tmp_path, session_date=_DATE)
        book = _mk_book(tmp_path / "book.json", emit=journal.emit)
        sc = _scenario()
        book.register_scenarios([sc])
        book.on_quote("NVDA", sc.plan.legs[0].trigger_price, now_iso=_NOW_ISO,
                      trading_date=_DATE, excd="NAS")
        book.on_quote("NVDA", sc.target + 1.0, now_iso=_NOW_ISO, trading_date=_DATE)
        assert journal.path.name == f"trade_events-{_DATE}.jsonl"
        lines = [json.loads(x) for x in journal.path.read_text(encoding="utf-8").splitlines()]
        # ENTRY_SNAPSHOT + 진입 FILL + (청산 leg = EXIT_SIGNAL + FILL) + TRADE_CLOSED
        assert [x["event_type"] for x in lines] == [
            "ENTRY_SNAPSHOT", "FILL", "EXIT_SIGNAL", "FILL", "TRADE_CLOSED",
        ]
        assert lines[2]["payload"]["exit_tier"] == "FINAL"
        # KR-side 리더가 그대로 소비(us_trade 아닌 KR 프로세스 소관 — 경계 무관): CLOSED 1건 복원
        trades = load_shadow_closed_trades(tmp_path)
        assert len(trades) == 1
        t = trades[0]
        assert t.status.value == "CLOSED"
        assert t.entry.market.value == "NASDAQ"
        assert t.entry.strategy_id == "US-S02_52W_HIGH_PULLBACK"
        assert t.outcome is not None and t.outcome.pnl is not None
        assert t.outcome.pnl.realized_net_pnl_krw is not None
        assert t.outcome.excursions is not None

    def test_emit_idempotent(self, tmp_path):
        from stockbot.shared.contracts.trade_journal import TradeEvent

        journal = UsTradeJournalWriter(tmp_path, session_date=_DATE)
        ev = TradeEvent(event_id="e1", event_type=TradeEventType.FILL, trade_id="t1",
                        ts=_NOW_ISO, payload={})
        assert journal.emit(ev) is True
        assert journal.emit(ev) is False
        assert len(journal.path.read_text(encoding="utf-8").splitlines()) == 1


# ── S2-1 원자성: 상태 영속 → 원장 emit 순서(크래시 재생 시 원장 > 상태 역전 차단) ─────


class TestExitAtomicity:
    """safety-auditor S2-1(2026-08-23) 재현·잠금.

    구 구조: ``_book_exit_leg`` 이 EXIT_SIGNAL/FILL 을 즉시 emit 하고 영속은 러너의 tick 말 1회 →
    그 사이 크래시면 원장엔 청산 leg 이 남고 book 파일엔 청산 전 수량이 남는다. 재기동하면 같은
    관측가로 같은 leg 이 다시 나가 **원장 청산 수량 > 실제 포지션**(감사 재현 14주 vs 10주)이 되고,
    성과 reader 는 없는 거래를 계상한다.
    """

    def _filled(self, tmp_path, events):
        book = _mk_book(tmp_path / "book.json", emit=events.append)
        sc = _scenario()
        book.register_scenarios([sc])
        book.on_quote("NVDA", sc.plan.legs[0].trigger_price,
                      now_iso=_NOW_ISO, trading_date=_DATE, excd="NAS")
        book.persist()          # 러너 tick 말 영속(정상 tick)
        return book, sc

    @staticmethod
    def _exit_qty(events):
        return sum(
            e.payload["exit_qty"]
            for e in events if e.event_type == TradeEventType.EXIT_SIGNAL
        )

    def test_crash_between_exit_and_persist_leaves_no_ledger_only_exit(self, tmp_path):
        events: list = []
        book, _sc = self._filled(tmp_path, events)
        entry_qty = book.positions["NVDA"].qty
        book.persist = lambda: (_ for _ in ()).throw(OSError("crash before persist"))

        try:
            book.on_quote("NVDA", 101.5, now_iso=_NOW_ISO, trading_date=_DATE)  # TP1 101.2 관통
            book.persist()      # 러너 tick 말 영속 — 구 구조에서 크래시가 나던 자리
        except OSError:
            pass

        # 상태를 못 썼으면 원장도 나가지 않았다(emit-after-persist).
        assert self._exit_qty(events) == 0
        assert not [e for e in events if e.event_type == TradeEventType.EXIT_SIGNAL]

        # 재기동 = 파일 상태(청산 전)로 복원 → 같은 관측가 재생은 청산을 **한 번만** 낸다.
        restarted = _mk_book(tmp_path / "book.json", emit=events.append)
        assert restarted.positions["NVDA"].qty == entry_qty
        report = restarted.on_quote("NVDA", 101.5, now_iso=_NOW_ISO, trading_date=_DATE)
        assert report.exits == ["NVDA tp1_partial40@101.2"]
        assert self._exit_qty(events) == 40
        assert restarted.positions["NVDA"].qty == entry_qty - 40
        assert self._exit_qty(events) <= entry_qty        # 원장 청산 <= 실제 진입 수량

    def test_successful_tick_persists_before_emitting(self, tmp_path):
        """정상 경로 순서 잠금: emit sink 가 불릴 때 파일엔 이미 그 변이가 반영돼 있다."""
        seen: list[tuple[str, int]] = []
        path = tmp_path / "book.json"

        def _emit(event):
            doc = json.loads(path.read_text(encoding="utf-8"))
            seen.append((event.event_type.value, doc["positions"]["NVDA"]["qty"]))

        book = _mk_book(path, emit=_emit)
        sc = _scenario()
        book.register_scenarios([sc])
        book.on_quote("NVDA", sc.plan.legs[0].trigger_price,
                      now_iso=_NOW_ISO, trading_date=_DATE, excd="NAS")
        entry_qty = book.positions["NVDA"].qty
        seen.clear()
        book.on_quote("NVDA", 101.5, now_iso=_NOW_ISO, trading_date=_DATE)
        # TP1 부분익절 사건이 나갈 때 파일 수량은 이미 차감돼 있다(원장이 상태를 앞서지 않는다).
        assert seen and all(qty == entry_qty - 40 for _kind, qty in seen)

    def test_persist_failure_keeps_events_buffered_for_the_next_commit(self, tmp_path):
        """영속 실패 tick 의 사건은 유실되지 않고 다음 성공 커밋에 순서대로 나간다."""
        events: list = []
        book, _sc = self._filled(tmp_path, events)
        real_persist = book.persist
        book.persist = lambda: (_ for _ in ()).throw(OSError("disk full"))
        with pytest.raises(OSError):
            book.on_quote("NVDA", 101.5, now_iso=_NOW_ISO, trading_date=_DATE)
        assert self._exit_qty(events) == 0

        book.persist = real_persist
        book.on_quote("NVDA", 101.5, now_iso=_NOW_ISO, trading_date=_DATE)
        kinds = [e.event_type for e in events if e.event_type != TradeEventType.FILL]
        assert TradeEventType.EXIT_SIGNAL in kinds
        assert self._exit_qty(events) == 40      # 한 번만(중복 계상 없음)


class TestBookSchemaVersion:
    def test_persist_writes_v2_and_v1_documents_still_load(self, tmp_path):
        """S3-7: 필드 9종(G7 스탬프 + G8 사다리 상태)이 붙었으므로 버전을 v2 로 올린다.
        판독은 관대 유지 — v1 문서는 기본값 복원으로 그대로 열린다(하위호환)."""
        book = _mk_book(tmp_path / "book.json")
        sc = _scenario()
        book.register_scenarios([sc])
        book.persist()
        doc = json.loads((tmp_path / "book.json").read_text(encoding="utf-8"))
        assert doc["schema_version"] == "us_shadow_book.v2"

        v1 = {
            "schema_version": "us_shadow_book.v1",
            "pending": [
                {k: v for k, v in leg.items() if k != "external_context"}
                for leg in doc["pending"]
            ],
            "positions": {},
            "realized_net_usd_total": 0.0,
        }
        (tmp_path / "legacy.json").write_text(json.dumps(v1), encoding="utf-8")
        legacy = _mk_book(tmp_path / "legacy.json")
        assert len(legacy.pending) == 2
        assert all(leg.external_context is None for leg in legacy.pending)


class TestManageRejectReceipts:
    def test_tp1_that_cannot_scale_out_one_share_leaves_a_receipt(self, tmp_path):
        """S3-10: 좌표는 닿았는데 40% 가 1주 미만이면 조용히 넘어가지 않는다(KR
        position_manager.py:428 ``exit_qty_below_one`` 동형 영수증)."""
        events: list = []
        book = _mk_book(tmp_path / "book.json", emit=events.append)
        sc = _scenario()
        book.register_scenarios([sc])
        book.on_quote("NVDA", sc.plan.legs[0].trigger_price,
                      now_iso=_NOW_ISO, trading_date=_DATE, excd="NAS")
        pos = book.positions["NVDA"]
        pos.qty = 2                       # 2 x 0.4 = 0.8 → floor 0 주
        report = book.on_quote("NVDA", 101.5, now_iso=_NOW_ISO, trading_date=_DATE)

        assert report.exits == []
        assert report.rejects == ["NVDA tp1 exit_qty_below_one"]
        assert book.positions["NVDA"].qty == 2          # 상태 무변경(홀드)

    def test_tp2_that_cannot_scale_out_one_share_leaves_a_receipt(self, tmp_path):
        book = _mk_book(tmp_path / "book.json")
        sc = _scenario()
        book.register_scenarios([sc])
        book.on_quote("NVDA", sc.plan.legs[0].trigger_price,
                      now_iso=_NOW_ISO, trading_date=_DATE, excd="NAS")
        book.on_quote("NVDA", 101.5, now_iso=_NOW_ISO, trading_date=_DATE)   # TP1 → TP1_LOCKED
        pos = book.positions["NVDA"]
        assert pos.state == usb.US_STATE_TP1_LOCKED
        pos.qty = 1                       # 1 x 0.5 = 0.5 → floor 0 주
        report = book.on_quote("NVDA", 103.5, now_iso=_NOW_ISO, trading_date=_DATE)

        assert report.exits == []
        assert report.rejects == ["NVDA tp2 exit_qty_below_one"]


class TestSettlementRiskUnit:
    """quant 감사 A8/S2 — 관리 R 과 정산 R 의 이중정의 제거.

    감사 재현 좌표: leg1 100.0 x 60 · leg2 96.0 x 40 · plan_stop 92 → 계획 blended R =
    (60x8 + 40x4)/100 = 6.40 / 실체결(leg1 만) R = 100 - 92 = 8.0. 구 코드의 정산 분모는 6.40
    이라 같은 청산이 1.25 배 R 로 계상됐다(leg2 까지 안 빠진 **승자** 코호트 편향).
    """

    def _ladder(self, book):
        common = {
            "plan_id": "p1", "symbol": "NVDA", "strategy_id": "US-S02_52W_HIGH_PULLBACK",
            "playbook": "pullback", "plan_stop": 92.0, "target": 120.0,
            "time_stop_sessions": 5, "trading_date": _DATE,
            "plan_target_qty": 100, "plan_total_risk_usd": 640.0,
        }
        book.pending = [
            UsPendingLeg(leg_index=1, price=100.0, qty=60, **common),
            UsPendingLeg(leg_index=2, price=96.0, qty=40, **common),
        ]

    def test_partial_ladder_settles_on_the_realized_r_not_the_plan_r(self, tmp_path):
        events: list = []
        book = _mk_book(tmp_path / "book.json", emit=events.append)
        self._ladder(book)
        book.on_quote("NVDA", 100.0, now_iso=_NOW_ISO, trading_date=_DATE, excd="NAS")
        pos = book.positions["NVDA"]
        assert (pos.qty, pos.initial_risk_per_share) == (60, 6.4)   # 계획 R 은 그대로 동결
        assert pos.per_share_risk() == pytest.approx(8.0)           # 관리 사다리가 쓰는 실체결 R

        book.on_quote("NVDA", 121.0, now_iso=_NOW_ISO, trading_date=_DATE)  # target 전량 청산
        closed = _closed(events)[-1].payload
        assert closed["closed_qty"] == 60
        assert closed["risk_per_share_usd"] == pytest.approx(8.0)
        assert closed["risk_basis"] == "REALIZED_ENTRY_MINUS_INITIAL_STOP"
        assert closed["plan_risk_per_share_usd"] == pytest.approx(6.4)   # 예산 뷰 보존
        net = closed["net_usd"]
        assert closed["pnl"]["realized_r_multiple"] == pytest.approx(net / (8.0 * 60))
        # 구 분모(계획 6.40)였다면 정확히 1.25 배로 부풀었다 — 그 값이 아님을 명시 잠금.
        assert closed["pnl"]["realized_r_multiple"] != pytest.approx(net / (6.4 * 60))

    def test_full_ladder_makes_the_two_definitions_identical(self, tmp_path):
        """계획대로 전량 체결되면 계획 R 과 실체결 R 은 항등(Σq(p-s)/Σq) — 단위 통일이
        승자 코호트만 건드리는 임의 보정이 아님을 보이는 대조군."""
        events: list = []
        book = _mk_book(tmp_path / "book.json", emit=events.append)
        self._ladder(book)
        book.on_quote("NVDA", 100.0, now_iso=_NOW_ISO, trading_date=_DATE, excd="NAS")
        book.on_quote("NVDA", 96.0, now_iso=_NOW_ISO, trading_date=_DATE, excd="NAS")
        pos = book.positions["NVDA"]
        assert pos.qty == 100
        assert pos.per_share_risk() == pytest.approx(pos.initial_risk_per_share)

        book.on_quote("NVDA", 121.0, now_iso=_NOW_ISO, trading_date=_DATE)
        closed = _closed(events)[-1].payload
        assert closed["risk_per_share_usd"] == pytest.approx(6.4)
        assert closed["plan_risk_per_share_usd"] == pytest.approx(6.4)


def test_market_from_excd_mapping():
    assert market_from_excd("NAS").value == "NASDAQ"
    assert market_from_excd("nys").value == "NYSE"
    assert market_from_excd("AMS").value == "AMEX"
    assert market_from_excd(None).value == "UNKNOWN"


# ── 러너 run_tick e2e (stub client·실제 캘린더·오프라인) ─────────────────────────


class TestRunTick:
    def _candidate_doc(self, trading_date: str) -> dict:
        return {
            "schema_version": "candidate.v1", "trading_date": trading_date,
            "market": "US", "scan_mode": "CLOSE",
            "created_at_utc": "2026-07-10T18:30:00+00:00",
            "expires_at": "2026-07-10T20:00:00-04:00",
            "data_quality": {"status": "OK", "provider": "kis_us", "stale_symbols": []},
            "candidates": [{
                "rank": 1, "symbol": "NVDA", "context_score": 88.0,
                "intraday_potential_score": 60.0, "swing_context_score": 90.0,
                "candidate_types": ["SWING_TREND"],
                "engine_family_scores": {}, "allowed_playbooks": [],
                # 전일 레인지 8.0(102/94) — 계획 스톱거리 6.6% 로 수익성 게이트(cost/R<=0.35)를
                # 실제로 통과하는 좌표다(DK-18 S4). 구 좌표(prior_low 98)는 스톱거리 2.2%·
                # cost/R 0.45 라 러너가 계획을 만들지 않는다.
                "key_levels": {"prior_high": 102.0, "prior_low": 94.0},
                "activation_required": [], "risk_flags": [], "engine_votes": [],
                "capture_price": 100.0,
                "candidate_evidence": {
                    "schema_version": "candidate_evidence.v1",
                    "candidate_id": "us-run-1:NVDA",
                    "scan_run_id": "us-run-1",
                    "symbol": "NVDA",
                    "market": "US",
                    "selection_rank": 1,
                    "display_rank": 1,
                    "origin": "US_EOD_SCAN",
                    "pit_cutoff": "2026-07-10T18:30:00+00:00",
                    "feature_revision": "us_eod_reliability_v2",
                    "bar_revision": "us-eod-bar-1",
                    "missing_capabilities": [
                        "premarket_bars", "opening_price", "time_adjusted_volume",
                    ],
                    "rejects": [],
                },
            }],
        }

    def test_run_tick_registers_and_fills_in_regular_session(self, tmp_path):
        from datetime import UTC, datetime

        from stockbot.app.us_shadow_approval import (
            UsAnalysisIdentity,
            UsShadowApprovalIdentity,
            publish_us_shadow_approval,
        )
        from stockbot.app.us_shadow_runner import run_tick
        from stockbot.markets.us.calendar.us_calendar import UsTradingCalendar
        from stockbot.shared.contracts.candidate_schema import parse_candidate_file
        from stockbot.shared.utils.atomic_json import write_json
        from stockbot.shared.utils.env_loader import Settings

        # 금요일 2026-07-10 15:00 ET(19:00 UTC) = REGULAR — US trading_date 2026-07-10
        now = datetime(2026, 7, 10, 19, 0, tzinfo=UTC)
        obs = tmp_path / "observe" / "candidates"
        obs.mkdir(parents=True)
        doc = self._candidate_doc("2026-07-10")
        write_json(obs / "US_CLOSE_2026-07-10.json", doc)

        class _QuoteStub:
            def query(self, *, tr_id, path, params):
                # 현재가: 시나리오 leg1(=capture-0.25*range=98.0) 아래 → touch fill
                return {"rt_cd": "0", "output": {
                    "rsym": "DNASNVDA", "zdiv": "4", "base": "100", "pvol": "1",
                    "last": "97.90", "sign": "2", "diff": "0", "rate": "0",
                    "tvol": "1", "tamt": "1", "ordy": "",
                }}

        settings = Settings({
            "US_DATA_OBSERVE_DIR": str(tmp_path / "observe"),
            # 실 저장소 US 4계층 유출 차단 — CORE 레인(us_core_status)·deny 원장은 env 미주입 시
            # 실 경로 기본값으로 폴백한다(conftest 저장소 오염 가드가 잡는 자리).
            "US_DATA_LEDGER_DIR": str(tmp_path / "us_data_ledger_dir"),
            "US_DATA_STATE_DIR": str(tmp_path / "us_data_state_dir"),
            "US_DATA_LEARNING_DIR": str(tmp_path / "us_data_learning_dir"),
            # 실 저장소 data/state 유출 차단 — 진입 보류 게이트(G10)가 읽는 us_market_brief 캐시가
            # 테스트 결과를 좌우하면 안 된다(실 캐시엔 미래 지표 일정이 실려 있다).
            "DATA_STATE_DIR": str(tmp_path / "kr-state"),
        }, source="<test>")
        events = []
        book = _mk_book(tmp_path / "book.json", emit=events.append)
        analysis = UsAnalysisIdentity(
            symbol="NVDA", revision="us-analysis-1", bar_revision="us-analysis-bars-1",
            pit_cutoff="2026-07-10T18:40:00+00:00",
        )
        candidate = parse_candidate_file(doc).candidates[0]
        seed = match_seed(candidate.candidate_types)
        assert seed is not None
        publish_us_shadow_approval(
            [UsShadowApprovalIdentity.from_facts(
                candidate,
                seed,
                analysis,
                UsShadowSizing(),
                trading_date="2026-07-10",
                valid_until=doc["expires_at"],
            )],
            state_dir=tmp_path,
            generated_at=now,
            source_plan_id="test-us-llm-plan",
            source_model="us-test-llm",
            source_prompt_revision="us-desk.v1",
            source_fact_fingerprint="us-facts-1",
        )
        summary = run_tick(
            _QuoteStub(), UsTradingCalendar(), book, settings, now=now,
            analysis_identity_loader=lambda _root, _symbol: analysis,
        )
        assert summary["registered"] == 1
        assert summary["fills"] and book.positions["NVDA"].qty >= 1
        entry = next(e for e in events if e.event_type == TradeEventType.ENTRY_SNAPSHOT)
        llm = entry.payload["feature_snapshot"]["llm_selection"]
        assert llm["model"] == "us-test-llm"
        assert llm["fact_fingerprint"] == "us-facts-1"
        assert (tmp_path / "book.json").exists()  # persist 됨

    def test_watchlist_only_symbol_never_becomes_a_scenario_or_order(self, tmp_path):
        """관심종목에만 있는 심볼은 주문 경로에 **진입하지 못한다**(owner 2026-09-04).

        스캔 후보 전건을 관심종목에 등록하게 되면서 이 원장은 노이즈를 포함한다. 그 노이즈가
        시나리오·주문으로 새면 등록 정책이 곧 매매 정책이 되어버리므로, 두 경로를 계약으로 분리한다.

        불변식: **시나리오의 유일한 출처는 오늘자 후보 파일이다.** 관심종목은 관측 계층(시세 폴·
        외부 컨텍스트)에만 쓰이고, 외부 컨텍스트는 ``entry_decider`` 계약상 축소 전용이라
        진입을 만들지 못한다. 이 테스트는 그 분리가 코드 변경으로 깨지는 것을 막는다.
        """
        from datetime import UTC, datetime

        from stockbot.app.us_shadow_approval import (
            UsAnalysisIdentity,
            UsShadowApprovalIdentity,
            publish_us_shadow_approval,
        )
        from stockbot.app.us_shadow_runner import run_tick
        from stockbot.markets.us.calendar.us_calendar import UsTradingCalendar
        from stockbot.scenario.watchlist import WatchlistCurationStore, add_registration
        from stockbot.shared.contracts.candidate_schema import parse_candidate_file
        from stockbot.shared.contracts.watchlist import WATCHLIST_ACTION_SETUP_WAIT
        from stockbot.shared.paths import watchlist_path
        from stockbot.shared.utils.atomic_json import write_json
        from stockbot.shared.utils.env_loader import Settings

        now = datetime(2026, 7, 10, 19, 0, tzinfo=UTC)
        obs = tmp_path / "observe" / "candidates"
        obs.mkdir(parents=True)
        doc = self._candidate_doc("2026-07-10")   # 후보 = NVDA 뿐
        write_json(obs / "US_CLOSE_2026-07-10.json", doc)

        # 관심종목에만 존재하는 노이즈 심볼(후보 파일에도, 승인 매니페스트에도 없다).
        store = WatchlistCurationStore(watchlist_path(tmp_path))
        store.save(add_registration(
            {}, "GHOST", "auto", "us_scan:swing",
            on_date="2026-07-09", action_state=WATCHLIST_ACTION_SETUP_WAIT,
        ))
        # 전제 확인 — GHOST 가 active 가 아니면 이 테스트는 공허하다.
        assert store.active_symbols(store.load()) == ("GHOST",)

        class _QuoteStub:
            def query(self, *, tr_id, path, params):
                return {"rt_cd": "0", "output": {
                    "rsym": "DNASNVDA", "zdiv": "4", "base": "100", "pvol": "1",
                    "last": "97.90", "sign": "2", "diff": "0", "rate": "0",
                    "tvol": "1", "tamt": "1", "ordy": "",
                }}

        settings = Settings({
            "US_DATA_OBSERVE_DIR": str(tmp_path / "observe"),
            # 실 저장소 US 4계층 유출 차단 — CORE 레인(us_core_status)·deny 원장은 env 미주입 시
            # 실 경로 기본값으로 폴백한다(conftest 저장소 오염 가드가 잡는 자리).
            "US_DATA_LEDGER_DIR": str(tmp_path / "us_data_ledger_dir"),
            "US_DATA_STATE_DIR": str(tmp_path / "us_data_state_dir"),
            "US_DATA_LEARNING_DIR": str(tmp_path / "us_data_learning_dir"),
            "DATA_STATE_DIR": str(tmp_path / "kr-state"),
        }, source="<test>")
        events = []
        book = _mk_book(tmp_path / "book.json", emit=events.append)
        analysis = UsAnalysisIdentity(
            symbol="NVDA", revision="us-analysis-1", bar_revision="us-analysis-bars-1",
            pit_cutoff="2026-07-10T18:40:00+00:00",
        )
        candidate = parse_candidate_file(doc).candidates[0]
        seed = match_seed(candidate.candidate_types)
        assert seed is not None
        publish_us_shadow_approval(
            [UsShadowApprovalIdentity.from_facts(
                candidate, seed, analysis, UsShadowSizing(),
                trading_date="2026-07-10", valid_until=doc["expires_at"],
            )],
            state_dir=tmp_path,
            generated_at=now,
            source_plan_id="us-deterministic-plan",
            source_model=None,
            source_prompt_revision=None,
            source_fact_fingerprint=None,
        )
        run_tick(
            _QuoteStub(), UsTradingCalendar(), book, settings, now=now,
            analysis_identity_loader=lambda _root, _symbol: analysis,
        )

        touched = (
            {leg.symbol for leg in book.pending}
            | set(book.positions)
            | {e.payload.get("symbol") for e in events}
        )
        assert "GHOST" not in touched, "관심종목 전용 심볼이 주문 경로에 샜다"
        # 후보 출처가 있는 심볼은 정상 동작한다 — 분리가 기능을 죽인 것이 아님을 같이 못박는다.
        assert "NVDA" in touched
        # 분리는 '삭제'가 아니다 — GHOST 는 관심종목에 그대로 남아 관측 대상이 된다.
        assert "GHOST" in WatchlistCurationStore(watchlist_path(tmp_path)).load()

    def test_run_tick_without_exact_us_approval_is_observation_only(self, tmp_path):
        from datetime import UTC, datetime

        from stockbot.app.us_shadow_approval import UsAnalysisIdentity
        from stockbot.app.us_shadow_runner import run_tick
        from stockbot.markets.us.calendar.us_calendar import UsTradingCalendar
        from stockbot.shared.utils.atomic_json import write_json
        from stockbot.shared.utils.env_loader import Settings

        now = datetime(2026, 7, 10, 19, 0, tzinfo=UTC)
        obs = tmp_path / "observe" / "candidates"
        obs.mkdir(parents=True)
        write_json(obs / "US_CLOSE_2026-07-10.json", self._candidate_doc("2026-07-10"))
        analysis = UsAnalysisIdentity(
            symbol="NVDA", revision="us-analysis-1", bar_revision="us-analysis-bars-1",
            pit_cutoff="2026-07-10T18:40:00+00:00",
        )
        settings = Settings({
            "US_DATA_OBSERVE_DIR": str(tmp_path / "observe"),
            # 실 저장소 US 4계층 유출 차단 — CORE 레인(us_core_status)·deny 원장은 env 미주입 시
            # 실 경로 기본값으로 폴백한다(conftest 저장소 오염 가드가 잡는 자리).
            "US_DATA_LEDGER_DIR": str(tmp_path / "us_data_ledger_dir"),
            "US_DATA_STATE_DIR": str(tmp_path / "us_data_state_dir"),
            "US_DATA_LEARNING_DIR": str(tmp_path / "us_data_learning_dir"),
            # 실 저장소 data/state 유출 차단 — 진입 보류 게이트(G10)가 읽는 us_market_brief 캐시가
            # 테스트 결과를 좌우하면 안 된다(실 캐시엔 미래 지표 일정이 실려 있다).
            "DATA_STATE_DIR": str(tmp_path / "kr-state"),
        }, source="<test>")
        book = _mk_book(tmp_path / "book.json")
        summary = run_tick(
            object(), UsTradingCalendar(), book, settings, now=now,
            analysis_identity_loader=lambda _root, _symbol: analysis,
        )
        assert summary["registered"] == 0
        assert summary["approval_gaps"] == {"approval_manifest_missing": 1}
        assert not book.pending and not book.positions

    def test_run_tick_no_registration_for_stale_candidate_date(self, tmp_path):
        from datetime import UTC, datetime

        from stockbot.app.us_shadow_runner import run_tick
        from stockbot.markets.us.calendar.us_calendar import UsTradingCalendar
        from stockbot.shared.utils.atomic_json import write_json
        from stockbot.shared.utils.env_loader import Settings

        now = datetime(2026, 7, 10, 19, 0, tzinfo=UTC)
        obs = tmp_path / "observe" / "candidates"
        obs.mkdir(parents=True)
        write_json(obs / "US_CLOSE_2026-07-09.json", self._candidate_doc("2026-07-09"))

        class _NeverCalled:
            def query(self, **kw):
                raise AssertionError("활성 심볼 없음 — 폴링이 일어나면 안 됨")

        settings = Settings({
            "US_DATA_OBSERVE_DIR": str(tmp_path / "observe"),
            # 실 저장소 US 4계층 유출 차단 — CORE 레인(us_core_status)·deny 원장은 env 미주입 시
            # 실 경로 기본값으로 폴백한다(conftest 저장소 오염 가드가 잡는 자리).
            "US_DATA_LEDGER_DIR": str(tmp_path / "us_data_ledger_dir"),
            "US_DATA_STATE_DIR": str(tmp_path / "us_data_state_dir"),
            "US_DATA_LEARNING_DIR": str(tmp_path / "us_data_learning_dir"),
            # 실 저장소 data/state 유출 차단 — 진입 보류 게이트(G10)가 읽는 us_market_brief 캐시가
            # 테스트 결과를 좌우하면 안 된다(실 캐시엔 미래 지표 일정이 실려 있다).
            "DATA_STATE_DIR": str(tmp_path / "kr-state"),
        }, source="<test>")
        book = _mk_book(tmp_path / "book.json")
        summary = run_tick(_NeverCalled(), UsTradingCalendar(), book, settings, now=now)
        assert summary["registered"] == 0 and not book.pending  # 어제 후보로 오늘 계획 금지

    def test_unfilled_scenario_promotes_to_setup_watch_on_next_session(self, tmp_path):
        from datetime import UTC, datetime

        from stockbot.app.us_shadow_runner import run_tick
        from stockbot.markets.us.calendar.us_calendar import UsTradingCalendar
        from stockbot.scenario.watchlist import WatchlistCurationStore
        from stockbot.shared.contracts.watchlist import WATCHLIST_ACTION_SETUP_WAIT
        from stockbot.shared.paths import watchlist_path
        from stockbot.shared.utils.env_loader import Settings

        state = tmp_path / "state"
        book = _mk_book(state / "book.json")
        book.register_scenarios([_scenario()])

        class _NeverCalled:
            def query(self, **_kwargs):
                raise AssertionError("expired pending must be reaped before quote polling")

        settings = Settings({
            "US_DATA_OBSERVE_DIR": str(tmp_path / "observe"),
            # 실 저장소 US 4계층 유출 차단 — CORE 레인(us_core_status)·deny 원장은 env 미주입 시
            # 실 경로 기본값으로 폴백한다(conftest 저장소 오염 가드가 잡는 자리).
            "US_DATA_LEDGER_DIR": str(tmp_path / "us_data_ledger_dir"),
            "US_DATA_STATE_DIR": str(tmp_path / "us_data_state_dir"),
            "US_DATA_LEARNING_DIR": str(tmp_path / "us_data_learning_dir"),
            # 실 저장소 data/state 유출 차단 — 진입 보류 게이트(G10)가 읽는 us_market_brief 캐시가
            # 테스트 결과를 좌우하면 안 된다(실 캐시엔 미래 지표 일정이 실려 있다).
            "DATA_STATE_DIR": str(tmp_path / "kr-state"),
        }, source="<test>")
        summary = run_tick(
            _NeverCalled(),
            UsTradingCalendar(),
            book,
            settings,
            now=datetime(2026, 7, 14, 19, 0, tzinfo=UTC),
        )

        record = WatchlistCurationStore(watchlist_path(state)).load()["NVDA"]
        assert summary["watchlist"]["promoted"] == 1
        assert record.registration_source == "auto"
        assert record.registration_reason == "scenario_unfilled:US-S02_52W_HIGH_PULLBACK"
        assert record.classification is None
        assert record.action_state == WATCHLIST_ACTION_SETUP_WAIT

    def test_scan_candidates_are_watchlisted_even_outside_the_entry_window(self, tmp_path):
        """스캔 후보 전건이 관심종목에 오른다 — 시나리오가 만들어지지 않아도(owner 2026-09-04).

        이전 정책은 "스캔 후보라는 이유만으로는 등록하지 않는다"였고, 그 결과 미장 관심종목이
        26건에 머물러(국장 472건) "지켜보다 좋은 자리에서 진입"할 후보 자체가 없었다. 등록은
        주문 경로에 영향이 없으므로 진입 창 밖에서도 이뤄져야 한다.
        """
        from datetime import UTC, datetime

        from stockbot.app.us_shadow_runner import run_tick
        from stockbot.markets.us.calendar.us_calendar import UsTradingCalendar
        from stockbot.scenario.watchlist import WatchlistCurationStore
        from stockbot.shared.contracts.watchlist import WATCHLIST_ACTION_SETUP_WAIT
        from stockbot.shared.paths import watchlist_path
        from stockbot.shared.utils.atomic_json import write_json
        from stockbot.shared.utils.env_loader import Settings

        state = tmp_path / "state"
        book = _mk_book(state / "book.json")
        obs = tmp_path / "observe" / "candidates"
        obs.mkdir(parents=True)
        doc = self._candidate_doc("2026-07-14")
        write_json(obs / "US_CLOSE_2026-07-14.json", doc)

        class _NeverCalled:
            def query(self, **_kwargs):
                raise AssertionError("장 마감 후에는 시세를 폴링하지 않는다")

        settings = Settings({
            "US_DATA_OBSERVE_DIR": str(tmp_path / "observe"),
            # 실 저장소 US 4계층 유출 차단 — CORE 레인(us_core_status)·deny 원장은 env 미주입 시
            # 실 경로 기본값으로 폴백한다(conftest 저장소 오염 가드가 잡는 자리).
            "US_DATA_LEDGER_DIR": str(tmp_path / "us_data_ledger_dir"),
            "US_DATA_STATE_DIR": str(tmp_path / "us_data_state_dir"),
            "US_DATA_LEARNING_DIR": str(tmp_path / "us_data_learning_dir"),
            "DATA_STATE_DIR": str(tmp_path / "kr-state"),
        }, source="<test>")
        summary = run_tick(
            _NeverCalled(),
            UsTradingCalendar(),
            book,
            settings,
            # 22:30 UTC = 18:30 ET — 정규장 종료 후.
            now=datetime(2026, 7, 14, 22, 30, tzinfo=UTC),
        )

        records = WatchlistCurationStore(watchlist_path(state)).load()
        record = records["NVDA"]
        assert summary["watchlist"]["promoted"] == 1
        assert record.registration_source == "auto"
        # 사유에 스캔이 매긴 sleeve 가 실린다 — 시나리오 미체결 승격과 구분된다.
        assert record.registration_reason == "us_scan:swing"
        assert record.action_state == WATCHLIST_ACTION_SETUP_WAIT
        # 등록은 관측 계층이다 — 주문/시나리오는 만들지 않는다.
        assert book.pending == [] and book.positions == {}

    def test_plan_invalidation_removes_only_auto_setup_watch(self, tmp_path):
        from datetime import UTC, datetime

        from stockbot.app.us_shadow_runner import run_tick
        from stockbot.markets.us.calendar.us_calendar import UsTradingCalendar
        from stockbot.scenario.watchlist import (
            WatchlistCurationStore,
            add_registration,
        )
        from stockbot.shared.contracts.watchlist import WATCHLIST_ACTION_SETUP_WAIT
        from stockbot.shared.paths import watchlist_path
        from stockbot.shared.utils.env_loader import Settings

        state = tmp_path / "state"
        store = WatchlistCurationStore(watchlist_path(state))
        store.save(add_registration(
            {},
            "NVDA",
            "auto",
            "scenario_unfilled:US-S02_52W_HIGH_PULLBACK",
            on_date=_DATE,
            action_state=WATCHLIST_ACTION_SETUP_WAIT,
        ))
        book = _mk_book(state / "book.json")
        scenario = _scenario()
        book.register_scenarios([scenario])

        class _QuoteBelowStop:
            def query(self, *, tr_id, path, params):
                return {"rt_cd": "0", "output": {
                    "rsym": "DNASNVDA", "zdiv": "4", "base": "100", "pvol": "1",
                    "last": str(scenario.plan.plan_stop - 0.1), "sign": "5", "diff": "0",
                    "rate": "0", "tvol": "1", "tamt": "1", "ordy": "",
                }}

        settings = Settings({
            "US_DATA_OBSERVE_DIR": str(tmp_path / "observe"),
            # 실 저장소 US 4계층 유출 차단 — CORE 레인(us_core_status)·deny 원장은 env 미주입 시
            # 실 경로 기본값으로 폴백한다(conftest 저장소 오염 가드가 잡는 자리).
            "US_DATA_LEDGER_DIR": str(tmp_path / "us_data_ledger_dir"),
            "US_DATA_STATE_DIR": str(tmp_path / "us_data_state_dir"),
            "US_DATA_LEARNING_DIR": str(tmp_path / "us_data_learning_dir"),
            # 실 저장소 data/state 유출 차단 — 진입 보류 게이트(G10)가 읽는 us_market_brief 캐시가
            # 테스트 결과를 좌우하면 안 된다(실 캐시엔 미래 지표 일정이 실려 있다).
            "DATA_STATE_DIR": str(tmp_path / "kr-state"),
        }, source="<test>")
        summary = run_tick(
            _QuoteBelowStop(),
            UsTradingCalendar(),
            book,
            settings,
            now=datetime(2026, 7, 13, 19, 0, tzinfo=UTC),
        )

        record = store.load()["NVDA"]
        assert summary["watchlist"]["removed"] == 1
        assert record.active is False
        assert record.removal_reason == "scenario_invalidated:plan_stop"

    def test_plan_invalidation_exposes_typed_symbol_independent_of_log_text(self, tmp_path):
        scenario = _scenario()
        book = _mk_book(tmp_path / "book.json")
        book.register_scenarios([scenario])

        report = book.on_quote(
            "NVDA",
            scenario.plan.plan_stop - 0.1,
            now_iso="2026-07-13T19:00:00+00:00",
            trading_date=_DATE,
            fills_enabled=True,
        )

        assert report.invalidated_symbols == {"NVDA"}
        assert report.reaped, "human-readable audit text must remain available"

    def test_plan_invalidation_does_not_remove_manual_core_thesis(self, tmp_path):
        from stockbot.app.us_shadow_runner import _curate_scenario_watchlist
        from stockbot.scenario.watchlist import WatchlistCurationStore, add_registration
        from stockbot.shared.contracts.watchlist import (
            WATCHLIST_ACTION_MONITOR,
            WATCHLIST_ACTION_SETUP_WAIT,
            WATCHLIST_CLASSIFICATION_CORE_ADMISSION,
        )
        from stockbot.shared.paths import watchlist_path

        state = tmp_path / "state"
        store = WatchlistCurationStore(watchlist_path(state))
        store.save(add_registration(
            {},
            "NVDA",
            "manual",
            "analysis:durable_core_thesis",
            on_date=_DATE,
            classification=WATCHLIST_CLASSIFICATION_CORE_ADMISSION,
            action_state=WATCHLIST_ACTION_SETUP_WAIT,
        ))
        book = _mk_book(state / "book.json")

        result = _curate_scenario_watchlist(
            book,
            expired_unfilled=[],
            invalidated_symbols={"NVDA"},
            trading_date=_DATE,
        )

        record = store.load()["NVDA"]
        assert result["removed"] == 0
        assert record.active is True
        assert record.classification == WATCHLIST_CLASSIFICATION_CORE_ADMISSION
        assert record.action_state == WATCHLIST_ACTION_MONITOR


# ── 검수 보완 pin (quant S2 · strategy F1/F4/F5) ────────────────────────────────


class TestReviewFixes:
    def test_off_session_blocks_fills_and_defers_manage(self, tmp_path):
        # quant S2: fills_enabled=False = 진입 체결 차단.
        # DK-18 S1(2026-09-02 PBA 실사고): 구 계약("청산 평가는 세션 무관")은 폐기됐다 —
        # 정규장 밖에서는 관리·청산도 평가하지 않는다(전수 = TestOffSessionManageGate).
        events = []
        book = _book(tmp_path, events)
        sc = _scenario()
        book.register_scenarios([sc])
        leg1 = sc.plan.legs[0]
        # 시간외 관측가가 limit 아래여도 체결 금지
        r = book.on_quote("NVDA", leg1.trigger_price - 0.5, now_iso=_NOW_ISO,
                          trading_date=_DATE, fills_enabled=False, manage_enabled=False)
        assert not r.fills and not book.positions
        # 정규장 체결 후 → 시간외 stop 관통은 유예(다음 정규장 첫 틱이 현재가로 평가)
        book.on_quote("NVDA", leg1.trigger_price, now_iso=_NOW_ISO, trading_date=_DATE)
        r2 = book.on_quote("NVDA", book.positions["NVDA"].stop - 0.5, now_iso=_NOW_ISO,
                           trading_date=_DATE, fills_enabled=False, manage_enabled=False)
        assert not r2.exits and "NVDA" in book.positions
        r3 = book.on_quote("NVDA", book.positions["NVDA"].stop - 0.5, now_iso=_NOW_ISO,
                           trading_date=_DATE)
        assert r3.exits and not book.positions

    def test_portfolio_governor_caps_registration(self, tmp_path):
        """strategy F1 재정의(S2-B ②): 거버너 분모 = **KR+US 합산 NAV(KRW)**, 임계 = KR 과 같은
        env SSOT(gross % · heat %). 구 계약(USD 절대 캡 2종)은 US 명목자본만 보던 것이라 폐기."""
        scs = [_scenario(symbol=f"S{i}") for i in range(5)]
        one_risk = sum(
            leg.qty * (leg.trigger_price - scs[0].plan.plan_stop) for leg in scs[0].plan.legs
        )
        one_notional = sum(leg.qty * leg.trigger_price for leg in scs[0].plan.legs)
        fx = 1350.0
        # 계획 1개 = NAV 의 10% gross 가 되도록 분모를 잡는다(fixture 좌표 절대값에 묶이지 않게).
        nav = one_notional * fx * 10.0

        # heat cap: NAV 의 2.5R 만 허용 → 3번째 계획부터 skip
        book = _book(tmp_path, [])
        added = book.register_scenarios(scs, gate=UsEntryRiskGate(
            nav_krw=nav, committed_gross_krw=0.0, committed_open_risk_krw=0.0, fx_rate=fx,
            max_gross_exposure_pct=100.0,
            portfolio_heat_limit_pct=one_risk * fx / nav * 100.0 * 2.5,
        ))
        assert added == 2

        # gross cap: NAV 의 1.5 계획치만 허용 → 2번째부터 skip
        book2 = _mk_book(tmp_path / "b2.json")
        added2 = book2.register_scenarios(scs, gate=UsEntryRiskGate(
            nav_krw=nav, committed_gross_krw=0.0, committed_open_risk_krw=0.0, fx_rate=fx,
            max_gross_exposure_pct=one_notional * fx / nav * 100.0 * 1.5,
            portfolio_heat_limit_pct=100.0,
        ))
        assert added2 == 1

    def test_governor_counts_the_kr_side_of_the_single_ledger(self, tmp_path):
        """같은 US 계획이라도 KR 장부가 이미 자본을 쓰고 있으면 등록이 막힌다(단일 장부의 핵심)."""
        scs = [_scenario(symbol="S0")]
        one_notional = sum(leg.qty * leg.trigger_price for leg in scs[0].plan.legs)
        fx = 1350.0
        nav = one_notional * fx * 10.0
        cap_pct = one_notional * fx / nav * 100.0 * 1.5   # 계획 1.5개분

        free = _book(tmp_path / "free", [])
        assert free.register_scenarios(scs, gate=UsEntryRiskGate(
            nav_krw=nav, committed_gross_krw=0.0, committed_open_risk_krw=0.0, fx_rate=fx,
            max_gross_exposure_pct=cap_pct, portfolio_heat_limit_pct=100.0,
        )) == 1

        # 같은 계획·같은 NAV — 다른 것은 KR 이 이미 쓴 gross 뿐이다.
        busy = _book(tmp_path / "busy", [])
        assert busy.register_scenarios(scs, gate=UsEntryRiskGate(
            nav_krw=nav, committed_gross_krw=one_notional * fx, committed_open_risk_krw=0.0,
            fx_rate=fx, max_gross_exposure_pct=cap_pct, portfolio_heat_limit_pct=100.0,
        )) == 0

    def test_governor_counts_plans_registered_earlier_in_the_same_tick(self, tmp_path):
        """한 틱에 N 개를 몰아 등록해 캡을 우회할 수 없다 — gate 의 committed 는 틱 시작값이므로
        이 루프가 추가한 몫을 projected 에 더해야 한다."""
        scs = [_scenario(symbol=f"S{i}") for i in range(3)]
        one_notional = sum(leg.qty * leg.trigger_price for leg in scs[0].plan.legs)
        fx = 1350.0
        nav = one_notional * fx * 10.0
        book = _book(tmp_path, [])
        added = book.register_scenarios(scs, gate=UsEntryRiskGate(
            nav_krw=nav, committed_gross_krw=0.0, committed_open_risk_krw=0.0, fx_rate=fx,
            max_gross_exposure_pct=one_notional * fx / nav * 100.0 * 2.5,
            portfolio_heat_limit_pct=100.0,
        ))
        assert added == 2   # 누적 미반영이면 3 이 된다

    @pytest.mark.parametrize("kw", [
        {"nav_krw": 0.0}, {"nav_krw": float("nan")}, {"fx_rate": 0.0}, {"fx_rate": float("inf")},
    ])
    def test_gate_refuses_a_broken_denominator(self, kw):
        """분모/환율이 깨지면 ``projected > cap`` 이 항상 False = 캡 침묵 무력화 → 생성 시 fail-loud."""
        base = {
            "nav_krw": 1_000_000.0, "committed_gross_krw": 0.0, "committed_open_risk_krw": 0.0,
            "fx_rate": 1350.0, "max_gross_exposure_pct": 100.0, "portfolio_heat_limit_pct": 6.0,
        }
        with pytest.raises(ValueError):
            UsEntryRiskGate(**{**base, **kw})

    def test_stale_position_force_closed_with_tag(self, tmp_path):
        # strategy F4: N 세션 무시세 → 마지막 실측가 강제청산(생존편향 sink 차단)
        events = []
        book = _book(tmp_path, events)
        sc = _scenario()
        book.register_scenarios([sc])
        book.on_quote("NVDA", sc.plan.legs[0].trigger_price, now_iso=_NOW_ISO, trading_date=_DATE)
        stale = book.force_close_stale(
            current_trading_date="2026-07-20",
            sessions_since_fn=lambda d0, d1: 4,
            max_stale_sessions=3,
            now_iso=_NOW_ISO,
        )
        # 진입 fill 이 남긴 mark 는 정규장 관측이라 체결가로 쓸 수 있다(유예 0).
        assert stale.closed == ["NVDA"] and stale.deferred == [] and not book.positions
        ev = next(e for e in events if e.event_type == TradeEventType.TRADE_CLOSED)
        assert ev.payload["exit_reason"] == ExitReason.DATA_STALE_FORCED_EXIT.value

    def test_gap_seed_anchor_binds_thesis(self):
        # strategy F5: S01 stop anchor = prior_high — 얕은 갭은 시나리오 자체가 미성립
        seed = match_seed(["GAP_FOLLOW"], shadow_eligible_only=False)
        assert seed is not None
        assert seed.stop_anchor == "prior_high"
        shallow = build_us_scenario(
            _item(types=("GAP_FOLLOW",), capture=102.5, hi=102.0, lo=98.0),
            seed=seed, sizing=_sizing(), trading_date=_DATE, now_iso=_NOW_ISO,
            gates=US_PLAN_GATES_OFF,
        )
        assert isinstance(shallow, UsScenarioGap) and shallow.reason == "geometry_invalid"
        real_gap = build_us_scenario(
            _item(types=("GAP_FOLLOW",), capture=110.0, hi=102.0, lo=98.0),
            seed=seed, sizing=_sizing(), trading_date=_DATE, now_iso=_NOW_ISO,
            gates=US_PLAN_GATES_OFF,
        )
        assert isinstance(real_gap, UsScenario)
        # 무효화 센서 = 전일 고가(갭 하단) 기준 — prior_low 가 아니라 그 위
        assert real_gap.plan.plan_stop > 98.0


# ── DK-18 S1: 정규장 밖 관리·청산 차단(실사고 재현 잠금) ──────────────────────────


class TestOffSessionManageGate:
    """2026-09-02 PBA 실사고 재현 잠금: 시간외 프린트로 스톱이 체결됐다.

    실원장(data/us/ledger/counterfactual/comparison_arms/deterministic_baseline/
    trade_events-2026-09-02.jsonl) = 205주 STOP_MARKET_EXIT · observed 45.0 ·
    2026-09-02T23:17:48Z(=19:17 ET, 정규장 마감 3h 뒤) · net -$788.75. 같은 날 일봉은
    L 48.44 라 그 가격은 정규장에 프린트된 적이 없다. 실 브로커 STOP 은 정규장에서만 활성이므로
    관리 격자 전체(스톱 체결·본전/트레일 상향·TP)를 정규장 밖에서 평가하지 않는다.
    KR 형제 = ``is_kr_manage_session``(SH-10) + observe_loop ``_run_shadow_step`` 조기 반환.
    """

    def _open_position(self, tmp_path, events, *, trading_date=_DATE):
        book = _book(tmp_path, events)
        sc = _scenario(trading_date=trading_date)
        book.register_scenarios([sc])
        book.on_quote("NVDA", sc.plan.legs[0].trigger_price,
                      now_iso=_NOW_ISO, trading_date=trading_date)
        assert "NVDA" in book.positions
        return book, sc

    def test_off_session_stop_pierce_defers_instead_of_closing(self, tmp_path):
        events: list = []
        book, _sc = self._open_position(tmp_path, events)
        pos = book.positions["NVDA"]
        entry_mae = pos.mae_price
        off_print = pos.stop - 3.0
        events.clear()

        report = book.on_quote("NVDA", off_print, now_iso=_NOW_ISO, trading_date=_DATE,
                               fills_enabled=False, manage_enabled=False)

        assert not report.exits and not report.fills
        assert "NVDA" in book.positions           # 시간외 프린트로 잘리지 않는다
        assert events == []                       # 원장에 시간외 체결/청산 0
        assert report.manage_deferred == ["NVDA"]
        # 관측은 버리지 않는다 — mark 와 그 mark 의 세션 라벨은 갱신한다.
        assert pos.last_price == off_print
        assert pos.last_price_phase is None       # phase 미제공 + 관리 창 밖 = 미확인(보수)
        # 다만 stale anchor 는 장외 폴로 갱신되지 않는다(safety-auditor F2) — 여기 값은 진입
        # 체결이 남긴 정규장 관측 거래일 그대로다.
        assert pos.last_quote_trading_date == _DATE
        # 다만 excursion 은 오염시키지 않는다(정규장 밖 프린트는 관리 결정 입력이 아니다)
        assert pos.mae_price == entry_mae

        # 다음 REGULAR 첫 틱에서 기존 로직이 그 시점 관측가로 평가한다(갭 관통 = 정직 체결)
        resumed = book.on_quote("NVDA", off_print, now_iso=_NOW_ISO, trading_date=_DATE)
        assert resumed.exits and "NVDA" not in book.positions
        assert [e.event_type for e in events].count(TradeEventType.TRADE_CLOSED) == 1

    def test_off_session_print_cannot_raise_the_stop(self, tmp_path):
        events: list = []
        book, sc = self._open_position(tmp_path, events)
        pos = book.positions["NVDA"]
        risk = pos.per_share_risk()
        assert risk > 0
        arm_print = pos.avg_price + 0.5 * risk   # MFE 0.5R > arm_r(0.35R) · tp1(1.0R) 미만
        events.clear()

        book.on_quote("NVDA", arm_print, now_iso=_NOW_ISO, trading_date=_DATE,
                      fills_enabled=False, manage_enabled=False)

        assert pos.stop == sc.plan.plan_stop
        assert pos.mfe_price == pos.avg_price     # 시간외 고점은 트레일 바닥을 올리지 않는다
        assert not [e for e in events if e.event_type == TradeEventType.STOP_MOVED]

        book.on_quote("NVDA", arm_print, now_iso=_NOW_ISO, trading_date=_DATE)
        assert pos.stop > sc.plan.plan_stop
        assert [e for e in events if e.event_type == TradeEventType.STOP_MOVED]

    def test_entry_fill_gate_is_subordinate_to_the_manage_window(self, tmp_path):
        # 관리 창이 닫혀 있으면 진입 창도 닫혀 있다(KR: manage ⊃ continuous). 호출자가 한쪽만
        # 내려도 구조가 강제한다 — 시간외 체결이 플래그 조합 실수로 새는 경로를 없앤다.
        events: list = []
        book = _book(tmp_path, events)
        sc = _scenario()
        book.register_scenarios([sc])
        report = book.on_quote("NVDA", sc.plan.legs[0].trigger_price - 0.5, now_iso=_NOW_ISO,
                               trading_date=_DATE, fills_enabled=True, manage_enabled=False)
        assert not report.fills and not book.positions and events == []

    def test_run_tick_after_hours_defers_the_stop_exit(self, tmp_path):
        """러너 폐회로 재현: AFTER 틱은 청산 0·mark 만 · 다음 REGULAR 틱이 청산한다."""
        from stockbot.app.us_shadow_runner import run_tick
        from stockbot.shared.utils.env_loader import Settings

        trading_date = "2026-07-10"
        state = tmp_path / "state"
        events: list = []
        book = _mk_book(state / "book.json", emit=events.append)
        sc = _scenario(trading_date=trading_date)
        book.register_scenarios([sc])
        book.on_quote("NVDA", sc.plan.legs[0].trigger_price,
                      now_iso="2026-07-10T19:00:00+00:00", trading_date=trading_date)
        off_print = round(book.positions["NVDA"].stop - 3.0, 2)
        assert off_print > 0

        class _QuoteStub:
            def query(self, *, tr_id, path, params):
                return {"rt_cd": "0", "output": {
                    "rsym": "DNASNVDA", "zdiv": "4", "base": "100", "pvol": "1",
                    "last": f"{off_print}", "sign": "5", "diff": "0", "rate": "0",
                    "tvol": "1", "tamt": "1", "ordy": "",
                }}

        settings = Settings({
            "US_DATA_OBSERVE_DIR": str(tmp_path / "observe"),   # 후보 파일 없음 = 등록 0
            # 실 저장소 US 4계층 유출 차단 — CORE 레인(us_core_status)은 env 미주입 시 실 경로로 쓴다.
            "US_DATA_LEDGER_DIR": str(tmp_path / "us_data_ledger_dir"),
            "US_DATA_STATE_DIR": str(tmp_path / "us_data_state_dir"),
            "US_DATA_LEARNING_DIR": str(tmp_path / "us_data_learning_dir"),
            "DATA_STATE_DIR": str(tmp_path / "kr-state"),       # 실 state 유출 차단(G10 캐시)
        }, source="<test>")
        events.clear()

        # 2026-07-10 23:17 UTC = 19:17 ET = AFTER (실사고와 같은 시각대)
        after = run_tick(_QuoteStub(), UsTradingCalendar(), book, settings,
                         now=datetime(2026, 7, 10, 23, 17, tzinfo=UTC))
        assert after["phase"] == "after"
        assert after["exits"] == [] and "NVDA" in book.positions
        assert after["manage_deferred"] == ["NVDA"]
        assert events == []
        assert book.positions["NVDA"].last_price == off_print

        # 19:00 UTC = 15:00 ET = REGULAR
        regular = run_tick(_QuoteStub(), UsTradingCalendar(), book, settings,
                           now=datetime(2026, 7, 10, 19, 0, tzinfo=UTC))
        assert regular["phase"] == "regular"
        assert regular["exits"] and "NVDA" not in book.positions
        assert regular["manage_deferred"] == []


# ── DK-18 S1: 무효화로 reap 된 계획의 재등록 차단 ────────────────────────────────


class TestInvalidatedPlanConsumption:
    def test_invalidation_reap_consumes_the_plan(self, tmp_path):
        """plan_stop 관통 reap 도 "계획 1회 실행" 원장에 각인한다.

        구 코드는 체결이 있었던 계획만 ``consumed_plan_ids`` 에 넣어, 무효화로 걷힌 계획은 busy
        도 풀린 채 10초 뒤 등록 루프가 같은 plan_id 를 재등록했다(회복가 체결 시 평단 96.82 /
        스톱 96.80 = 계획 R 의 1/100 리스크로 204주 진입).
        """
        events: list = []
        book = _book(tmp_path, events)
        sc = _scenario()
        assert book.register_scenarios([sc]) == 1

        report = book.on_quote("NVDA", sc.plan.plan_stop - 0.01,
                               now_iso=_NOW_ISO, trading_date=_DATE)
        assert report.reaped and not book.pending and not book.positions
        assert book.consumed_plan_ids.get(sc.plan.plan_id) == _DATE

        assert book.register_scenarios([sc]) == 0
        assert not book.pending
        # 재기동을 넘어 유지되고, 다음 거래일 정리에서 같은 D-day 계약으로 소거된다
        reloaded = _mk_book(book.path, emit=events.append)
        assert reloaded.register_scenarios([sc]) == 0
        reloaded.reap_expired_pending("2026-07-14")
        assert sc.plan.plan_id not in reloaded.consumed_plan_ids

    def test_recovery_print_cannot_refill_an_invalidated_plan(self, tmp_path):
        """무효화 → 재등록 → 회복가 체결(실 probe 재현 경로)이 닫혔는지 끝까지 확인한다."""
        events: list = []
        book = _book(tmp_path, events)
        sc = _scenario()
        book.register_scenarios([sc])
        book.on_quote("NVDA", sc.plan.plan_stop - 0.01, now_iso=_NOW_ISO, trading_date=_DATE)
        book.register_scenarios([sc])                       # 등록 루프 재시도(10초 뒤)
        book.on_quote("NVDA", sc.plan.legs[0].trigger_price - 0.01,
                      now_iso=_NOW_ISO, trading_date=_DATE)  # 회복가 프린트
        assert not book.positions
        assert not [e for e in events if e.event_type == TradeEventType.ENTRY_SNAPSHOT]


# ── G7 외부 컨텍스트 counterfactual 스탬프(KR SSOT 주입 seam) ────────────────────
#
# us_trade 는 KR 코어를 import 할 수 없으므로(tests/unit/test_us_layer_boundary.py) book 은
# 생산자를 **받기만** 한다. 이 테스트는 mock 이 아니라 **실제 KR 생산자**
# (stockbot.app.runtime.external_context_stamp.external_context_entry_stamp)를 주입해 계약을
# 실증한다 — 테스트 파일은 경계 스캔 대상(us_trade/*.py)이 아니라 양쪽을 다 import 할 수 있고,
# 이것이 합성 루트(stockbot/app/runner.py)가 주입할 배선과 같은 형태다.

_ECTX_POLICY = {
    "schema": "external_context_policy.v1",
    "version": "test.v1",
    "authority": "SHADOW_DECISION",
    "groups": {"flow": {"weight": 1.0, "mandatory_for_entry": True}},
    "min_entry_coverage": 1.0,
    "llm_max_abs_delta": 10.0,
}
_ECTX_CUTOFF = "2026-07-13T00:00:00+00:00"
_ECTX_MODE = "counterfactual"  # US shadow 원장 파티션(us_counterfactual_dir) = 실제 모드 문자열


def _write_us_bundles(state_root, *, usable: bool, market: str = "US"):
    """실제 생산자로 번들 문서 봉투를 만들고 NVDA 번들만 교체(봉투 스키마 드리프트 방지).

    ``market`` = 문서가 주장하는 시장 축(S3-3 충돌 케이스는 "KR" 로 시드).
    """
    from datetime import datetime

    from stockbot.analysis.decision_feature_bundle import build_decision_feature_bundle
    from stockbot.analysis.external_context_features import build_external_context_bundles
    from stockbot.shared.paths import external_context_bundles_path
    from stockbot.shared.utils.atomic_json import write_json

    doc = build_external_context_bundles(
        {}, ["NVDA"], now=datetime.fromisoformat(_ECTX_CUTOFF), policy=_ECTX_POLICY,
    )
    sources = {
        "flow": [{
            "evidence_id": "flow-1",
            "received_at_utc": "2026-07-12T06:30:00+00:00",
            "score": 0.4,
            "confidence": 1.0,
        }],
    } if usable else {"flow": []}
    bundle = build_decision_feature_bundle(
        symbol="NVDA", market=market, pit_cutoff=_ECTX_CUTOFF,
        sources=sources, policy=_ECTX_POLICY,
    )
    doc["symbols"]["NVDA"]["bundle"] = bundle.to_dict()
    path = external_context_bundles_path(state_root)
    path.parent.mkdir(parents=True, exist_ok=True)
    write_json(path, doc)
    return bundle


def _real_stamp_fn(state_root):
    from stockbot.app.runtime.external_context_stamp import (
        EXTERNAL_CONTEXT_CACHE,
        MARKET_US,
        external_context_entry_stamp,
    )

    EXTERNAL_CONTEXT_CACHE.clear()  # 케이스마다 파일이 다르다(모듈 mtime 캐시 격리)
    # market = 합성 루트(stockbot/app/runner.py 의 US shadow 스케줄러)가 실제로 넘기는 축(S3-3).
    return lambda symbol: external_context_entry_stamp(
        state_root, mode=_ECTX_MODE, symbol=symbol, market=MARKET_US,
    )


def _entry_snapshot(events):
    return next(e for e in events if e.event_type == TradeEventType.ENTRY_SNAPSHOT)


def _external_context_stamp(events):
    """ENTRY_SNAPSHOT 의 외부 컨텍스트 스탬프(없으면 빈 dict).

    ``entry_meta`` 는 계획 스탬프(plan_provenance·plan_cost_r·atr)와 공유하는 자리라 블록의
    유무로 스탬프 유무를 판정하면 인접 필드가 늘 때마다 오탐이 난다 — 키 하나만 본다.
    """
    snapshot = _entry_snapshot(events).payload["feature_snapshot"]
    return snapshot.get("entry_meta", {}).get("external_context", {})


class TestExternalContextStamp:
    def _filled_book(self, tmp_path, *, case: str, bundles: str | None, stamp_fn=None):
        """등록 → leg1 touch-fill 까지 진행한 book(이벤트 동봉). ``bundles`` = None|usable|unusable."""
        root = tmp_path / case
        state_root = root / "kr-state"
        if bundles is not None:
            _write_us_bundles(state_root, usable=(bundles == "usable"))
        events: list = []
        book = _mk_book(
            root / "book.json",
            emit=events.append,
            external_context_stamp=(
                stamp_fn if stamp_fn is not None else _real_stamp_fn(state_root)
            ),
        )
        sc = _scenario()
        registered = book.register_scenarios([sc])
        book.on_quote("NVDA", sc.plan.legs[0].trigger_price,
                      now_iso=_NOW_ISO, trading_date=_DATE, excd="NAS")
        return book, events, sc, registered

    def test_stamp_lands_at_the_same_coordinates_as_kr(self, tmp_path):
        bundle = _write_us_bundles(tmp_path / "kr-state", usable=True)
        events: list = []
        book = _mk_book(
            tmp_path / "book.json", emit=events.append,
            external_context_stamp=_real_stamp_fn(tmp_path / "kr-state"),
        )
        sc = _scenario()
        book.register_scenarios([sc])
        book.on_quote("NVDA", sc.plan.legs[0].trigger_price,
                      now_iso=_NOW_ISO, trading_date=_DATE, excd="NAS")

        snapshot = _entry_snapshot(events)
        # KR 과 동일 좌표: feature_snapshot["entry_meta"]["external_context"]
        stamp = snapshot.payload["feature_snapshot"]["entry_meta"]["external_context"]
        assert stamp["bundle_id"] == bundle.bundle_id
        assert stamp["policy_version"] == "test.v1"
        assert stamp["authority"] == "SHADOW_DECISION"
        assert stamp["mode"] == _ECTX_MODE
        assert stamp["pit_cutoff_utc"] == bundle.pit_cutoff_utc
        assert stamp["quality_status"] == bundle.quality_status
        assert stamp["counterfactual_allowed"] is True
        assert stamp["applied_to_entry"] is False   # 관측 전용(현행 권한)
        assert stamp["size_multiplier"] == 1.0
        assert "EXTERNAL_CONTEXT_NOT_APPLIED" in stamp["reason_codes"]
        # 기존 3키는 그대로(additive)
        assert snapshot.payload["feature_snapshot"]["plan_id"] == sc.plan.plan_id
        assert snapshot.payload["feature_snapshot"]["leg_index"] == 1

    def test_stamp_is_frozen_on_every_ladder_leg_and_survives_restart(self, tmp_path):
        """등록 tick 동결 → 사다리 2 leg 전수 + 영속 왕복(재기동 뒤 체결에도 같은 스탬프)."""
        bundle = _write_us_bundles(tmp_path / "kr-state", usable=True)
        book = _mk_book(
            tmp_path / "book.json",
            external_context_stamp=_real_stamp_fn(tmp_path / "kr-state"),
        )
        sc = _scenario()
        book.register_scenarios([sc])
        assert [leg.external_context["bundle_id"] for leg in book.pending] == [
            bundle.bundle_id, bundle.bundle_id,
        ]
        book.persist()

        events: list = []
        # 재기동 = 스탬프 생산자 없이 book 을 다시 열어도 동결값이 남아 있어야 한다.
        restarted = _mk_book(tmp_path / "book.json", emit=events.append)
        restarted.on_quote("NVDA", sc.plan.legs[0].trigger_price,
                           now_iso=_NOW_ISO, trading_date=_DATE, excd="NAS")
        stamp = _entry_snapshot(events).payload["feature_snapshot"]["entry_meta"][
            "external_context"
        ]
        assert stamp["bundle_id"] == bundle.bundle_id

    def test_unusable_bundle_is_recorded_honestly_not_dropped(self, tmp_path):
        _, events, _sc, _ = self._filled_book(tmp_path, case="unusable", bundles="unusable")
        stamp = _entry_snapshot(events).payload["feature_snapshot"]["entry_meta"][
            "external_context"
        ]
        assert stamp["counterfactual_allowed"] is False
        assert stamp["quality_status"] == "INSUFFICIENT_COVERAGE"
        assert stamp["aggregate_score"] is None

    def test_absent_bundle_document_leaves_no_stamp(self, tmp_path):
        _, events, _sc, _ = self._filled_book(tmp_path, case="absent", bundles=None)
        assert not _external_context_stamp(events)

    def test_book_without_a_producer_is_completely_inert(self, tmp_path):
        events: list = []
        book = _book(tmp_path, events)          # 주입 없음 = 기존 러너/테스트 전량과 동일
        sc = _scenario()
        book.register_scenarios([sc])
        assert all(leg.external_context is None for leg in book.pending)
        book.on_quote("NVDA", sc.plan.legs[0].trigger_price,
                      now_iso=_NOW_ISO, trading_date=_DATE)
        assert not _external_context_stamp(events)

    def test_exploding_producer_never_blocks_registration_or_fill(self, tmp_path):
        def _boom(_symbol: str):
            raise RuntimeError("stamp exploded")

        book, events, _sc, registered = self._filled_book(
            tmp_path, case="boom", bundles="usable", stamp_fn=_boom,
        )
        assert registered == 1 and book.positions["NVDA"].qty >= 1
        assert not _external_context_stamp(events)

    def test_entry_behaviour_is_identical_across_all_stamp_states(self, tmp_path):
        """절대 계약: 스탬프 유무·판정 어느 조합에서도 등록/체결/수량/가격/스톱이 같다.

        스탬프가 관측 sink 밖으로 새면(진입 경계 침범) 이 등식이 깨진다.
        """
        def _boom(_symbol: str):
            raise RuntimeError("stamp exploded")

        def _shape(case: str, *, bundles: str | None, stamp_fn=None):
            book, events, sc, registered = self._filled_book(
                tmp_path, case=case, bundles=bundles, stamp_fn=stamp_fn,
            )
            pos = book.positions["NVDA"]
            snapshot = _entry_snapshot(events).payload["feature_snapshot"]
            return (
                registered, len(book.pending), pos.qty, pos.avg_price, pos.stop,
                pos.target, pos.initial_risk_per_share, pos.target_qty,
                sc.plan.plan_id,
            ), snapshot

        inert, inert_snap = _shape("m_inert", bundles=None, stamp_fn=lambda _s: None)
        usable, usable_snap = _shape("m_usable", bundles="usable")
        unusable, unusable_snap = _shape("m_unusable", bundles="unusable")
        absent, absent_snap = _shape("m_absent", bundles=None)
        boom, boom_snap = _shape("m_boom", bundles="usable", stamp_fn=_boom)

        assert usable == inert
        assert unusable == inert
        assert absent == inert
        assert boom == inert
        # 뮤테이션이 실제로 서로 다른 판정을 실었는지(등식이 공허하지 않은지) 확인
        assert usable_snap["entry_meta"]["external_context"][
            "counterfactual_allowed"] is True
        assert unusable_snap["entry_meta"]["external_context"][
            "counterfactual_allowed"] is False
        # entry_meta 블록 자체는 계획 스탬프(plan_provenance·plan_cost_r·atr)도 싣는 공용
        # 자리다 — 여기서 잠그는 계약은 "외부 컨텍스트 스탬프가 없으면 그 키가 없다"이지
        # "블록이 통째로 없다"가 아니다(DK-18 S4 후속에서 계획 스탬프가 편입됨).
        assert "external_context" not in absent_snap.get("entry_meta", {})
        assert "external_context" not in boom_snap.get("entry_meta", {})
        assert "external_context" not in inert_snap.get("entry_meta", {})

    def test_kr_bundle_under_a_us_symbol_is_flagged_not_adopted(self, tmp_path):
        """S3-3 재현: 번들 문서는 심볼→번들 **평면 dict** 라 KR·US 가 한 파일에 섞인다(실측
        2026-08-23 = KR 177·US 1). 시장 축을 안 넘기면 같은 티커의 KR 번들이 US 진입의 근거로
        조용히 각인된다 — expected_market 대조로 mismatch 를 각인하고 counterfactual 부적격으로
        떨어뜨린다(스탬프는 관측물이라 진입 자체는 무영향)."""
        _write_us_bundles(tmp_path / "kr-state", usable=True, market="KR")
        events: list = []
        book = _mk_book(
            tmp_path / "book.json", emit=events.append,
            external_context_stamp=_real_stamp_fn(tmp_path / "kr-state"),
        )
        sc = _scenario()
        book.register_scenarios([sc])
        book.on_quote("NVDA", sc.plan.legs[0].trigger_price,
                      now_iso=_NOW_ISO, trading_date=_DATE, excd="NAS")

        stamp = _entry_snapshot(events).payload["feature_snapshot"]["entry_meta"][
            "external_context"
        ]
        assert stamp["market"] == "US"                    # 이 진입 경로의 축이 각인된다
        assert "BUNDLE_IDENTITY_MISMATCH" in stamp["reason_codes"]
        assert stamp["counterfactual_allowed"] is False   # 다른 시장 문서를 근거로 채택하지 않는다
        assert book.positions["NVDA"].qty >= 1            # 진입 거동은 그대로(관측 전용 계약)


# ── G9 kill switch · G10 이벤트 임박 = 신규 진입 보류(청산 무영향) ─────────────────


def _write_us_event_brief(kr_state_dir, *, dates: list[str]) -> None:
    """us_market_brief 캐시(load_us_event_soon 의 1차 출처)를 실제 파일명으로 시드."""
    from stockbot.analysis.us_market_brief import US_MARKET_BRIEF_FILENAME
    from stockbot.shared.utils.atomic_json import write_json

    write_json(
        kr_state_dir / US_MARKET_BRIEF_FILENAME,
        {"econ_calendar": [{"date": d, "name": "CPI"} for d in dates]},
    )


_RUN_TICK_NOW = datetime(2026, 7, 10, 19, 0, tzinfo=UTC)   # 금요일 15:00 ET = REGULAR


def _registrable_tick(
    tmp_path, *, extra_env=None, doc=None, now=_RUN_TICK_NOW, selection_fallback=False,
):
    """run_tick 이 실제로 등록·체결하는 좌표 fixture(승인 매니페스트까지 발행).

    ``extra_env`` = Settings 병합 키(사이징 다이얼·계획 게이트 env 등) · ``doc`` = 후보 파일
    문서(미지정 = 기본 NVDA 1건). 문서의 **모든** 후보에 대해 분석 identity 와 승인을 발행하므로
    다후보(섹터 캡 등) 시나리오도 같은 경로로 태울 수 있다.

    ``selection_fallback=True`` = LLM 선택 0 인 날(운영 선택이 결정론 baseline 로 내려간 날) —
    같은 identity 를 comparison_universe 로만 발행해 ``selection_source=DETERMINISTIC_FALLBACK``
    매니페스트를 만든다(US-6 경로).
    """
    from stockbot.app.us_shadow_approval import (
        UsAnalysisIdentity,
        UsShadowApprovalIdentity,
        publish_us_shadow_approval,
    )
    from stockbot.shared.contracts.candidate_schema import parse_candidate_file
    from stockbot.shared.utils.atomic_json import write_json
    from stockbot.shared.utils.env_loader import Settings

    doc = doc if doc is not None else TestRunTick()._candidate_doc("2026-07-10")
    write_json(tmp_path / "observe" / "candidates" / "US_CLOSE.json", doc)
    state = tmp_path / "state"
    analyses = {
        c["symbol"]: UsAnalysisIdentity(
            symbol=c["symbol"], revision=f"us-analysis-{c['symbol']}",
            bar_revision=f"us-analysis-bars-{c['symbol']}",
            pit_cutoff="2026-07-10T18:40:00+00:00",
        )
        for c in doc["candidates"]
    }
    # 승인 identity 는 sizing 을 지문에 포함한다(from_facts→scenario_revision) — extra_env 로
    # 사이징 knob 을 바꾸는 테스트는 매니페스트도 같은 sizing 으로 발행해야 identity 가 맞는다.
    approval_sizing = UsShadowSizing(
        risk_per_trade_pct=float((extra_env or {}).get("US_SHADOW_RISK_PCT", 0.5)),
        max_position_pct=float((extra_env or {}).get("US_SHADOW_MAX_POSITION_PCT", 20.0)),
    )
    identities = []
    for candidate in parse_candidate_file(doc).candidates:
        seed = match_seed(candidate.candidate_types)
        assert seed is not None
        identities.append(UsShadowApprovalIdentity.from_facts(
            candidate, seed, analyses[candidate.symbol], approval_sizing,
            trading_date="2026-07-10", valid_until=doc["expires_at"],
        ))
    publish_us_shadow_approval(
        [] if selection_fallback else identities,
        comparison_universe=(
            [(rank, identity) for rank, identity in enumerate(identities, 1)]
            if selection_fallback else None
        ),
        state_dir=state, generated_at=now, source_plan_id="test-us-llm-plan",
        source_model="us-test-llm", source_prompt_revision="us-desk.v1",
        source_fact_fingerprint="us-facts-1",
    )
    events: list = []
    book = _mk_book(state / "us_shadow_book.json", emit=events.append)
    settings = Settings({
        "US_DATA_OBSERVE_DIR": str(tmp_path / "observe"),
        # 실 저장소 US 4계층 유출 차단 — CORE 레인(us_core_status)·deny 원장은 env 미주입 시
        # 실 경로 기본값으로 폴백한다(conftest 저장소 오염 가드가 잡는 자리).
        "US_DATA_LEDGER_DIR": str(tmp_path / "us_data_ledger_dir"),
        "US_DATA_STATE_DIR": str(tmp_path / "us_data_state_dir"),
        "US_DATA_LEARNING_DIR": str(tmp_path / "us_data_learning_dir"),
        "DATA_OBSERVE_DIR": str(tmp_path / "kr-observe"),
        # 실 저장소 data/state 유출 차단(브리핑 캐시가 테스트 결과를 좌우하면 안 된다)
        "DATA_STATE_DIR": str(tmp_path / "kr-state"),
        # S2-B ②: 단일 장부 NAV 가 읽는 KR 섀도우 장부 루트도 tmp 로 고정한다(실 원장 판독 금지 —
        # 실 KR book 이 있으면 테스트마다 분모가 달라진다).
        "DATA_LEDGER_DIR": str(tmp_path / "kr-ledger"),
        **(extra_env or {}),
    }, source="<test>")
    (tmp_path / "kr-state").mkdir(parents=True, exist_ok=True)
    return settings, book, events, analyses, state


# 테스트 기본 환율 seam — 네트워크 0·결정론. 실 판독기(``night_market.usdkrw_quote``)는 Yahoo 를 때리므로
# 러너 단위 테스트는 **반드시** 이 seam 을 주입한다(환율 3상 분기는 TestSingleLedgerEntryGate).
_FX_OK = (1350.0, "2026-07-10T18:00:00+00:00")


def _run_registrable_tick(
    settings, book, analyses, *, client=None, deny_ledger=None, now=_RUN_TICK_NOW,
    fx_quote=None,
):
    from stockbot.app.us_shadow_runner import run_tick

    return run_tick(
        client if client is not None else _QuoteAt(97.90),
        UsTradingCalendar(), book, settings, now=now,
        deny_ledger=deny_ledger,
        analysis_identity_loader=lambda _root, symbol: (
            analyses.get(symbol) if isinstance(analyses, dict) else analyses
        ),
        fx_quote=fx_quote if fx_quote is not None else (lambda _now: _FX_OK),
    )


class TestEntryHoldGates:
    _NOW = _RUN_TICK_NOW

    def _registrable(self, tmp_path, extra_env=None):
        return _registrable_tick(tmp_path, extra_env=extra_env)

    def _run(self, settings, book, analysis, *, client=None, deny_ledger=None, fx_quote=None):
        return _run_registrable_tick(
            settings, book, analysis, client=client, deny_ledger=deny_ledger,
            fx_quote=fx_quote,
        )

    def test_baseline_without_holds_registers_and_fills(self, tmp_path):
        """대조군 — 게이트가 없으면 기존대로 등록·체결된다(뒤 테스트들이 공허하지 않음을 보장)."""
        settings, book, _events, analysis, _state = self._registrable(tmp_path)
        summary = self._run(settings, book, analysis)
        assert summary["entry_gate"] == {
            "kill_active": False, "kill_kr_active": False, "kill_us_active": False,
            "event_soon": False, "event_gate_readable": True,
            "plan_gate_error": None,   # 계획 게이트 env 정상 판독(오설정 = 진입 fail-safe 보류)
            "holds": [], "new_entries_allowed": True,
            "entry_size_mult": 1.0, "size_dials": {},  # G10 다이얼 — 무이벤트 = 미적용
            # 단일 장부 NAV 분모(KRW) — 이 대조군은 KR 장부가 비어 US_ONLY 이고, US 손익이
            # 0 이라 NAV = **단일 명목자본**(STR-2: 시장별 명목자본 없음).
            "nav_basis": "US_ONLY", "nav_krw": _NOMINAL_KRW,
            "fx_rate": 1350.0, "fx_as_of": "2026-07-10T18:00:00+00:00",
            "gross_krw": 0.0, "open_risk_krw": 0.0,
            "daily_pnl_pct": 0.0, "drawdown_pct": 0.0,
        }
        assert summary["registered"] == 1 and summary["fills"]
        assert "NVDA" in book.positions

    def test_kill_switch_blocks_registration_and_fills(self, tmp_path):
        from stockbot.app.us_shadow_runner import US_KILL_SWITCH_FILENAME
        from stockbot.shared.utils.atomic_json import write_json

        settings, book, _events, analysis, state = self._registrable(tmp_path)
        write_json(state / US_KILL_SWITCH_FILENAME, {"active": True, "reason": "test"})

        summary = self._run(settings, book, analysis)

        assert summary["entry_gate"]["kill_active"] is True
        assert summary["entry_gate"]["holds"] == ["kill_switch_active"]
        assert summary["registered"] == 0 and not summary["fills"]
        assert not book.pending and not book.positions

    def test_kill_hold_persists_only_an_actual_limit_touch(self, tmp_path):
        import json

        from stockbot.app.us_shadow_runner import US_KILL_SWITCH_FILENAME
        from stockbot.learning.us_entry_deny import UsEntryDenyLedger
        from stockbot.shared.utils.atomic_json import write_json

        settings, book, _events, analysis, state = self._registrable(tmp_path)
        scenario = _scenario(symbol="NVDA", trading_date="2026-07-10")
        book.register_scenarios([scenario])
        write_json(state / US_KILL_SWITCH_FILENAME, {"active": True, "reason": "test"})
        ledger_dir = tmp_path / "ledger" / "counterfactual"
        ledger = UsEntryDenyLedger(ledger_dir)

        first = self._run(settings, book, analysis, deny_ledger=ledger)
        second = self._run(settings, book, analysis, deny_ledger=ledger)

        assert not first["fills"] and book.pending
        assert first["entry_denies"][0]["reason"] == "kill_switch_active"
        assert first["entry_denies"][0]["ledger_status"] == "RECORDED"
        assert second["entry_denies"][0]["ledger_status"] == "DUPLICATE"
        paths = sorted(ledger_dir.glob("entry_deny-*.jsonl"))
        rows = [json.loads(line) for line in paths[0].read_text(encoding="utf-8").splitlines()]
        assert len(rows) == 1
        assert rows[0]["symbol"] == "NVDA" and rows[0]["would_trigger"] is True
        assert rows[0]["features"]["observed_price"] <= rows[0]["features"]["limit_price"]

    def test_corrupt_kill_file_fails_safe_to_hold(self, tmp_path):
        from stockbot.app.us_shadow_runner import US_KILL_SWITCH_FILENAME

        settings, book, _events, analysis, state = self._registrable(tmp_path)
        state.mkdir(parents=True, exist_ok=True)
        (state / US_KILL_SWITCH_FILENAME).write_text("{not json", encoding="utf-8")

        summary = self._run(settings, book, analysis)

        assert summary["entry_gate"]["kill_active"] is True   # 손상 = fail-safe ACTIVE
        assert summary["registered"] == 0

    def test_kill_switch_never_blocks_management_or_exit(self, tmp_path):
        """EXIT-always 불변식: kill 활성이어도 보유 포지션의 스톱 청산은 그대로 집행된다."""
        from stockbot.app.us_shadow_runner import US_KILL_SWITCH_FILENAME
        from stockbot.shared.utils.atomic_json import write_json

        settings, book, events, analysis, state = self._registrable(tmp_path)
        scenario = _scenario(symbol="NVDA")
        book.register_scenarios([scenario])
        book.on_quote("NVDA", scenario.plan.legs[0].trigger_price,
                      now_iso=_NOW_ISO, trading_date="2026-07-10", excd="NAS")
        assert "NVDA" in book.positions
        write_json(state / US_KILL_SWITCH_FILENAME, {"active": True, "reason": "test"})
        stop_px = book.positions["NVDA"].stop

        summary = self._run(settings, book, analysis, client=_QuoteAt(stop_px - 0.5))

        assert summary["entry_gate"]["kill_active"] is True
        assert summary["exits"] and not book.positions            # 청산은 계속
        assert any(e.event_type == TradeEventType.TRADE_CLOSED for e in events)

    def test_entry_hold_does_not_block_the_tp_ladder_or_the_stop_ratchet(self, tmp_path):
        """G8 x G9: 보류 게이트는 **신규 진입**만 멈춘다 — 부분익절·본전 래칫은 관리이지 진입이
        아니므로 계속 집행된다(보수화 전용 게이트가 이익 보호를 막으면 방향이 뒤집힌다)."""
        from stockbot.app.us_shadow_runner import US_KILL_SWITCH_FILENAME
        from stockbot.shared.utils.atomic_json import write_json

        settings, book, events, analysis, state = self._registrable(tmp_path)
        scenario = _scenario(symbol="NVDA")
        book.register_scenarios([scenario])
        book.on_quote("NVDA", scenario.plan.legs[0].trigger_price,
                      now_iso=_NOW_ISO, trading_date="2026-07-10", excd="NAS")
        write_json(state / US_KILL_SWITCH_FILENAME, {"active": True, "reason": "test"})

        summary = self._run(settings, book, analysis, client=_QuoteAt(101.5))  # TP1 101.2 관통

        assert summary["entry_gate"]["holds"] == ["kill_switch_active"]
        assert summary["registered"] == 0 and not summary["fills"]   # 신규 진입은 여전히 정지
        assert summary["exits"] == ["NVDA tp1_partial40@101.2"]      # 관리는 집행
        pos = book.positions["NVDA"]
        assert (pos.qty, pos.state, pos.stop) == (62, "tp1_locked", 99.0)
        assert any(e.event_type == TradeEventType.EXIT_SIGNAL for e in events)

    def test_macro_event_soon_scales_entry_risk_instead_of_holding(self, tmp_path):
        """G10 개정(owner 2026-09-03): 지표 임박 = 전면 보류가 아니라 리스크 예산 축소 진입.

        기본 다이얼 0.5 — 등록은 계속되고(registered 1) 등록된 계획의 수량이 무이벤트 대비
        축소된다. kill·판독불가 전면 보류는 이 개정의 대상이 아니다(별도 테스트 유지)."""
        # 명목 상한(max_position_pct)이 바인딩되면 양쪽 수량이 같은 캡에 눌려 다이얼 효과가 안
        # 보인다 — 상한을 풀어 리스크 예산이 바인딩되게 한다(다이얼은 예산 축소이지 캡 축소가 아님).
        _env = {"US_SHADOW_MAX_POSITION_PCT": "100"}
        # 무이벤트 기준 수량(동일 fixture 좌표 — 별도 subdir 로 book/state 격리)
        s0, b0, _e0, a0, _st0 = self._registrable(tmp_path / "noevent", extra_env=_env)
        base = self._run(s0, b0, a0)
        assert base["registered"] == 1 and b0.pending
        base_qty = b0.pending[0].qty

        settings, book, _events, analysis, _state = self._registrable(
            tmp_path / "event", extra_env=_env,
        )
        # now = 2026-07-10 19:00 UTC → KST 2026-07-11 → 오늘/내일 창에 지표 발표
        _write_us_event_brief(tmp_path / "event" / "kr-state", dates=["2026-07-11"])

        summary = self._run(settings, book, analysis)

        assert summary["entry_gate"]["event_soon"] is True
        assert summary["entry_gate"]["holds"] == []                      # 보류 아님
        assert summary["entry_gate"]["new_entries_allowed"] is True
        assert summary["entry_gate"]["entry_size_mult"] == 0.5
        assert summary["entry_gate"]["size_dials"] == {"us_macro_event_soon": 0.5}
        assert summary["registered"] == 1 and book.pending               # 등록 계속
        scaled_qty = book.pending[0].qty
        # 리스크 예산 절반 → 정수 절사 포함 절반 이하(0 은 아님 — 예산이 fundable 한 fixture).
        assert 0 < scaled_qty <= base_qty // 2 + 1
        assert scaled_qty < base_qty

    def test_macro_event_dial_zero_preserves_full_hold(self, tmp_path):
        """다이얼 0 = owner 가 명시로 구 전면 보류를 선택 — 사유 문자열까지 구 계약 그대로."""
        settings, book, _events, analysis, _state = self._registrable(
            tmp_path, extra_env={"US_EVENT_SOON_SIZE_MULT": "0"},
        )
        _write_us_event_brief(tmp_path / "kr-state", dates=["2026-07-11"])

        summary = self._run(settings, book, analysis)

        assert summary["entry_gate"]["event_soon"] is True
        assert summary["entry_gate"]["holds"] == ["us_macro_event_soon"]
        assert summary["entry_gate"]["entry_size_mult"] == 1.0  # 보류 시 다이얼 미적용(등록 자체 0)
        assert summary["registered"] == 0 and not summary["fills"]
        assert not book.pending and not book.positions

    def test_macro_event_dial_clamps_to_conservative_range(self, tmp_path):
        """env 오설정(>1)은 증폭이 아니라 1.0 클램프 — 다이얼은 보수 방향 전용이다."""
        settings, book, _events, analysis, _state = self._registrable(
            tmp_path, extra_env={"US_EVENT_SOON_SIZE_MULT": "1.7"},
        )
        _write_us_event_brief(tmp_path / "kr-state", dates=["2026-07-11"])

        summary = self._run(settings, book, analysis)

        assert summary["entry_gate"]["entry_size_mult"] == 1.0
        assert summary["entry_gate"]["holds"] == []
        assert summary["registered"] == 1

    def test_macro_hold_has_a_distinct_durable_deny_reason(self, tmp_path):
        """다이얼 0(명시 전면 보류) 상태에서만 event_soon deny 가 원장에 남는다 — 구 계약 보존."""
        import json

        from stockbot.learning.us_entry_deny import UsEntryDenyLedger

        settings, book, _events, analysis, _state = self._registrable(
            tmp_path, extra_env={"US_EVENT_SOON_SIZE_MULT": "0"},
        )
        scenario = _scenario(symbol="NVDA", trading_date="2026-07-10")
        book.register_scenarios([scenario])
        _write_us_event_brief(tmp_path / "kr-state", dates=["2026-07-11"])
        ledger_dir = tmp_path / "ledger" / "counterfactual"

        summary = self._run(
            settings,
            book,
            analysis,
            deny_ledger=UsEntryDenyLedger(ledger_dir),
        )

        assert summary["entry_denies"][0]["reason"] == "us_macro_event_soon"
        path = next(ledger_dir.glob("entry_deny-*.jsonl"))
        row = json.loads(path.read_text(encoding="utf-8").splitlines()[0])
        assert row["reason"] == "us_macro_event_soon"
        assert row["features"]["stage"] == "TOUCH_FILL"

    def test_event_outside_the_window_does_not_hold(self, tmp_path):
        settings, book, _events, analysis, _state = self._registrable(tmp_path)
        _write_us_event_brief(tmp_path / "kr-state", dates=["2026-07-20"])

        summary = self._run(settings, book, analysis)

        assert summary["entry_gate"]["event_soon"] is False
        assert summary["registered"] == 1

    def test_plan_invalidation_still_reaps_while_entries_are_held(self, tmp_path):
        """보류 중에도 정규장 폴링은 유지 — 죽은 계획(stop 관통)은 그대로 취소된다(보수).

        다이얼 0(명시 전면 보류)으로 hold 를 만들어 구 보류-중-reap 계약을 그대로 검증한다."""
        settings, book, _events, analysis, _state = self._registrable(
            tmp_path, extra_env={"US_EVENT_SOON_SIZE_MULT": "0"},
        )
        scenario = _scenario(symbol="NVDA")
        book.register_scenarios([scenario])
        _write_us_event_brief(tmp_path / "kr-state", dates=["2026-07-11"])

        summary = self._run(
            settings, book, analysis, client=_QuoteAt(scenario.plan.plan_stop - 0.1),
        )

        assert summary["entry_gate"]["holds"] == ["us_macro_event_soon"]
        assert summary["reaped"] and not book.pending

    def test_unreadable_event_calendar_holds_new_entries(self, tmp_path):
        """S3-8 재현: 구 로더는 ``except → False`` 라 캐시가 깨진 날 이벤트 게이트가 조용히 꺼졌다
        (fail-open). 판독 실패는 "발표 없음"이 아니므로 kill 손상과 같은 방향으로 보류한다."""
        from stockbot.analysis.us_market_brief import (
            EVENT_GATE_UNREADABLE,
            US_MARKET_BRIEF_FILENAME,
        )

        settings, book, _events, analysis, _state = self._registrable(tmp_path)
        (tmp_path / "kr-state" / US_MARKET_BRIEF_FILENAME).write_text(
            "{not json", encoding="utf-8",
        )

        summary = self._run(settings, book, analysis)

        assert summary["entry_gate"]["event_gate_readable"] is False
        assert summary["entry_gate"]["event_soon"] is False       # 없음으로 위장하지 않는다
        assert summary["entry_gate"]["holds"] == [EVENT_GATE_UNREADABLE]
        assert summary["registered"] == 0 and not summary["fills"]

    def test_unreadable_event_calendar_never_blocks_exits(self, tmp_path):
        """보류 게이트는 신규 진입 전용 — 판독 실패 중에도 보유 포지션의 스톱 청산은 집행된다."""
        from stockbot.analysis.us_market_brief import US_MARKET_BRIEF_FILENAME

        settings, book, events, analysis, _state = self._registrable(tmp_path)
        scenario = _scenario(symbol="NVDA")
        book.register_scenarios([scenario])
        book.on_quote("NVDA", scenario.plan.legs[0].trigger_price,
                      now_iso=_NOW_ISO, trading_date="2026-07-10", excd="NAS")
        (tmp_path / "kr-state" / US_MARKET_BRIEF_FILENAME).write_text(
            '{"kst_date": "2026-07-11"}', encoding="utf-8",   # 봉투는 있는데 캘린더 축 결손
        )
        stop_px = book.positions["NVDA"].stop

        summary = self._run(settings, book, analysis, client=_QuoteAt(stop_px - 0.5))

        assert summary["entry_gate"]["event_gate_readable"] is False
        assert summary["exits"] and not book.positions
        assert any(e.event_type == TradeEventType.TRADE_CLOSED for e in events)

    def test_one_symbol_failure_does_not_skip_the_rest_of_the_book(self, tmp_path):
        """S2-2 재현: 권위 book 의 ``on_quote`` 만 try/except 밖이라 한 심볼 예외가 같은 tick 의
        남은 심볼 청산 평가와 영속을 통째로 건너뛰었다(비교 arm 은 이미 격리돼 있었다)."""
        settings, book, events, analysis, _state = self._registrable(tmp_path)
        for symbol in ("NVDA", "AMD"):
            scenario = _scenario(symbol=symbol)
            book.register_scenarios([scenario])
            book.on_quote(symbol, scenario.plan.legs[0].trigger_price,
                          now_iso=_NOW_ISO, trading_date="2026-07-10", excd="NAS")
        assert {"NVDA", "AMD"} <= set(book.positions)
        stop_px = book.positions["AMD"].stop
        real_on_quote = book.on_quote

        def _flaky(symbol, last, **kwargs):
            if symbol == "NVDA":
                raise RuntimeError("book exploded")
            return real_on_quote(symbol, last, **kwargs)

        book.on_quote = _flaky
        summary = self._run(settings, book, analysis, client=_QuoteAt(stop_px - 0.5))

        assert summary["failed"] == 1 and summary["failed_symbols"] == ["NVDA"]
        assert summary["exits"] == [f"AMD stop@{stop_px - 0.5}"]   # 남은 심볼 청산 생존
        assert "AMD" not in book.positions and "NVDA" in book.positions
        assert any(e.event_type == TradeEventType.TRADE_CLOSED for e in events)

    def test_kill_filename_matches_the_order_runner_file(self):
        """드리프트 잠금: shadow 러너가 읽는 kill 파일 = 주문 러너가 쓰는 그 파일이어야 한다."""
        from stockbot.app.us_order_runner import US_KILL_SWITCH_FILENAME as ORDER_SIDE
        from stockbot.app.us_shadow_runner import US_KILL_SWITCH_FILENAME as SHADOW_SIDE

        assert SHADOW_SIDE == ORDER_SIDE


class _QuoteAt:
    """모든 심볼에 같은 last 를 주는 KIS price 응답 stub(네트워크 0)."""

    def __init__(self, last: float) -> None:
        self._last = last

    def query(self, *, tr_id, path, params):
        return {"rt_cd": "0", "output": {
            "rsym": f"DNAS{params['SYMB']}", "zdiv": "4", "base": "100", "pvol": "1",
            "last": f"{self._last}", "sign": "2", "diff": "0", "rate": "0",
            "tvol": "1", "tamt": "1", "ordy": "",
        }}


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


class TestPlanStampsReachTheLedger:
    """계획 provenance/cost_r 는 계산 후 버려지지 않고 pending → 포지션 → 원장까지 간다."""

    def _scenario_with_stamps(self):
        sc = _scenario()
        assert sc.provenance and sc.cost_r is not None   # fixture 가 공허하지 않은지 확인
        return sc

    def test_register_and_fill_carry_the_stamps_into_the_entry_snapshot(self, tmp_path):
        events: list = []
        book = _book(tmp_path, events)
        sc = self._scenario_with_stamps()
        book.register_scenarios([sc])
        assert all(leg.plan_provenance == sc.provenance for leg in book.pending)
        assert all(leg.plan_cost_r == sc.cost_r for leg in book.pending)

        book.on_quote("NVDA", sc.plan.legs[0].trigger_price,
                      now_iso=_NOW_ISO, trading_date=_DATE)
        pos = book.positions["NVDA"]
        assert pos.plan_provenance == sc.provenance and pos.plan_cost_r == sc.cost_r
        meta = _entry_snapshot(events).payload["feature_snapshot"]["entry_meta"]
        assert meta["plan_provenance"] == list(sc.provenance)
        assert meta["plan_cost_r"] == pytest.approx(sc.cost_r)

    def test_stamps_survive_a_restart_and_old_books_load_as_absent(self, tmp_path):
        book = _book(tmp_path, [])
        sc = self._scenario_with_stamps()
        book.register_scenarios([sc])
        book.persist()

        reloaded = _mk_book(tmp_path / "book.json")
        # JSON 왕복은 tuple 을 list 로 되돌린다 — 표현을 하나로 정규화한다.
        assert reloaded.pending[0].plan_provenance == sc.provenance
        assert reloaded.pending[0].plan_cost_r == pytest.approx(sc.cost_r)

        raw = json.loads((tmp_path / "book.json").read_text(encoding="utf-8"))
        for leg in raw["pending"]:
            leg.pop("plan_provenance"), leg.pop("plan_cost_r")   # 구 book 파일 모양
        (tmp_path / "old.json").write_text(json.dumps(raw), encoding="utf-8")
        legacy = _mk_book(tmp_path / "old.json")
        assert legacy.pending[0].plan_provenance == ()
        assert legacy.pending[0].plan_cost_r is None


# ── DK-18 S4 후속: 러너 ↔ 계획 게이트 배선(env 가 실제 계획을 바꾸는가) ──────────────


def _doc_with(rows):
    """기본 후보 문서를 복제해 (symbol, sector, prior_low) 조합의 다후보 문서를 만든다.

    prior_low 94 = 스톱거리가 넓어 기본 cost/R 게이트를 통과하는 좌표 · 98 = 통과하지 못하는
    좌표(TestRunTick._candidate_doc 주석의 실측 근거와 같은 축).
    """
    base = TestRunTick()._candidate_doc("2026-07-10")
    template = base["candidates"][0]
    candidates = []
    for rank, (symbol, sector, prior_low) in enumerate(rows, start=1):
        item = json.loads(json.dumps(template))
        item["symbol"] = symbol
        item["rank"] = rank
        item["key_levels"] = {"prior_high": 102.0, "prior_low": prior_low}
        if sector is not None:
            item["sector"] = sector
        evidence = item["candidate_evidence"]
        evidence["symbol"] = symbol
        evidence["candidate_id"] = f"us-run-1:{symbol}"
        evidence["selection_rank"] = evidence["display_rank"] = rank
        candidates.append(item)
    base["candidates"] = candidates
    return base


class TestPlanGateWiring:
    """러너가 ``UsPlanGates.from_settings`` 를 실제로 주입하는가(주입 전엔 env 가 무의미했다).

    회귀 락 축(quant 감사 A-2): 기존 게이트 테스트는 전부 ``gates=`` 를 직접 넘겨서
    ``DEFAULT_US_PLAN_GATES`` 를 (inf, 0.0) 으로 뮤테이트해도 아무 것도 빨개지지 않았다 —
    아래 첫 테스트가 **기본 게이트로 도는 러너 경로**를 태워 그 구멍을 막는다.
    """

    def test_the_module_default_object_equals_the_unconfigured_env_read(self):
        """``DEFAULT_US_PLAN_GATES``(기본 인자 경로 — LIVE us_order_runner 포함)와 env 미설정
        러너 경로가 **같은 게이트**여야 한다. 두 기본값이 갈라지면 같은 후보가 경로에 따라 다른
        계획이 되고, 뮤테이션(둘 중 하나만 완화)이 조용히 통과한다."""
        from stockbot.scenario.us_scenario import DEFAULT_US_PLAN_GATES

        assert UsPlanGates.from_settings({}) == DEFAULT_US_PLAN_GATES

    def test_default_gates_bind_when_env_is_unset(self, tmp_path):
        # 스톱거리 2.2% 좌표 = cost/R 0.451 > 기본 상한 0.35 → env 없이도 계획이 생기지 않는다.
        settings, book, _events, analyses, _state = _registrable_tick(
            tmp_path, doc=_doc_with([("NVDA", None, 98.0)]),
        )
        summary = _run_registrable_tick(settings, book, analyses)
        assert summary["registered"] == 0 and not book.pending
        assert summary["scenario_gaps"] == {"cost_r_above_cap": 1}
        assert "cost_r=0.451" in summary["scenario_gaps_detail"]["cost_r_above_cap"][0]

    def test_env_override_relaxes_the_default_and_produces_a_plan(self, tmp_path):
        # 같은 좌표 + env 완화 → 계획이 생긴다(위 테스트가 공허하지 않음 + env 가 실제로 닿음).
        settings, book, _events, analyses, _state = _registrable_tick(
            tmp_path, doc=_doc_with([("NVDA", None, 98.0)]),
            extra_env={"US_SHADOW_MAX_COST_R": "1.0"},
        )
        summary = _run_registrable_tick(settings, book, analyses)
        assert summary["registered"] == 1 and not summary["scenario_gaps"]

    def test_env_tightening_blocks_a_plan_the_default_admits(self, tmp_path):
        settings, book, _events, analyses, _state = _registrable_tick(
            tmp_path, extra_env={"US_SHADOW_MAX_COST_R": "0.001"},
        )
        summary = _run_registrable_tick(settings, book, analyses)
        assert summary["registered"] == 0
        assert summary["scenario_gaps"] == {"cost_r_above_cap": 1}

    def test_sector_cap_env_binds_through_the_runner(self, tmp_path):
        doc = _doc_with([("NVDA", "Energy", 94.0), ("AMD", "Energy", 94.0)])
        settings, book, _events, analyses, _state = _registrable_tick(
            tmp_path, doc=doc, extra_env={"US_SHADOW_MAX_PER_SECTOR": "1"},
        )
        summary = _run_registrable_tick(settings, book, analyses)
        assert summary["registered"] == 1
        assert {p.symbol for p in book.pending} | set(book.positions) == {"NVDA"}
        assert summary["scenario_gaps"] == {"sector_cap": 1}
        assert summary["scenario_gaps_detail"]["sector_cap"] == [
            "AMD sector=Energy planned=1 cap=1"
        ]

    def test_sector_cap_off_lets_both_plans_through(self, tmp_path):
        doc = _doc_with([("NVDA", "Energy", 94.0), ("AMD", "Energy", 94.0)])
        settings, book, _events, analyses, _state = _registrable_tick(
            tmp_path, doc=doc, extra_env={"US_SHADOW_MAX_PER_SECTOR": "0"},
        )
        summary = _run_registrable_tick(settings, book, analyses)
        assert summary["registered"] == 2 and not summary["scenario_gaps"]


class TestGapVisibility:
    """계획 계층이 계산한 사유·수치가 tick 요약과 stdout 까지 온다(조용히 버리는 경로 0)."""

    def test_scenario_gap_detail_carries_the_numbers_not_just_a_count(self, tmp_path):
        settings, book, _events, analyses, _state = _registrable_tick(
            tmp_path, doc=_doc_with([("NVDA", None, 98.0)]),
        )
        summary = _run_registrable_tick(settings, book, analyses)
        detail = summary["scenario_gaps_detail"]["cost_r_above_cap"][0]
        assert detail.startswith("NVDA ")
        for token in ("cost_r=", "cap=", "stop_dist_pct=", "risk_usd="):
            assert token in detail

    def test_approval_gap_detail_names_the_symbols(self, tmp_path):
        settings, book, _events, _analyses, _state = _registrable_tick(tmp_path)
        summary = _run_registrable_tick(
            settings, book, {},   # 분석 identity 없음 → 승인 이전 단계에서 탈락
        )
        assert summary["registered"] == 0
        assert summary["approval_gaps"] == {"exact_us_analysis_missing": 1}
        assert summary["approval_gaps_detail"] == {"exact_us_analysis_missing": ["NVDA"]}

    def test_headline_folds_count_and_one_representative(self):
        from stockbot.app.us_shadow_runner import _gap_headline

        assert _gap_headline({}, {}) == ""
        assert _gap_headline(
            {"cost_r_above_cap": 5, "sector_cap": 2},
            {"cost_r_above_cap": ["PAA cost_r=1.017 cap=0.350"], "sector_cap": ["XOM"]},
        ) == "7(cost_r_above_cap:5 · PAA cost_r=1.017 cap=0.350)"
        # 동률은 사전순 결정론(로그 diff 가 흔들리지 않게)
        assert _gap_headline({"b": 1, "a": 1}, {"a": ["SYM"]}) == "2(a:1 · SYM)"

    def test_detail_index_keeps_the_top_n_and_never_drops_a_reason(self):
        from stockbot.app.us_shadow_runner import US_GAP_DETAIL_TOP_N, _gap_detail_index
        from stockbot.scenario.us_scenario import UsScenarioGap

        gaps = [UsScenarioGap(f"S{i}", "cost_r_above_cap", detail=f"cost_r={i}") for i in range(5)]
        gaps.append(UsScenarioGap("NOSEED", "no_seed_match"))   # detail 없는 사유
        index = _gap_detail_index(gaps)
        assert len(index["cost_r_above_cap"]) == US_GAP_DETAIL_TOP_N
        assert index["cost_r_above_cap"][0] == "S0 cost_r=0"    # 랭킹 상위가 대표
        assert index["no_seed_match"] == ["NOSEED"]             # 심볼만으로도 남긴다


# -- codex 교차검수 S1 / safety-auditor F1·F2: 장외 관측이 정규장 판정을 오염하지 않는다 --


class _QuoteUnavailable:
    """모든 거래소에서 판독 불가(무시세) — fetch_us_quote 가 None 을 낸다."""

    def query(self, *, tr_id, path, params):
        return {"rt_cd": "1", "msg1": "no data"}


class TestStaleCloseUsesOnlyRegularMarks:
    """무시세 강제청산의 **체결가**는 정규장 관측 mark 여야 한다(codex S1).

    실사고 형태: 장외 폴이 ``last_price`` 를 갱신·영속하는데 강제청산이 그 값을 그대로 체결가로
    썼다 — 관리 격자만 세션으로 막고 이 경로는 열려 있었다(정규장에 없던 가격이 원장에 남는다).
    """

    def _stale_position(self, tmp_path, events, *, mark_phase, mark=45.0):
        book = _book(tmp_path, events)
        sc = _scenario()
        book.register_scenarios([sc])
        book.on_quote("NVDA", sc.plan.legs[0].trigger_price,
                      now_iso=_NOW_ISO, trading_date=_DATE)
        pos = book.positions["NVDA"]
        pos.last_price = mark
        pos.last_price_phase = mark_phase
        return book, pos

    def _force(self, book):
        return book.force_close_stale(
            current_trading_date="2026-07-20",
            sessions_since_fn=lambda d0, d1: 4,
            max_stale_sessions=3,
            now_iso=_NOW_ISO,
        )

    def test_after_hours_mark_is_deferred_with_a_typed_reason(self, tmp_path):
        events: list = []
        book, _pos = self._stale_position(tmp_path, events, mark_phase="after")
        events.clear()

        report = self._force(book)

        assert report.closed == []
        assert report.deferred == ["NVDA stale_close_deferred_no_regular_mark"]
        assert "NVDA" in book.positions          # 포지션은 사라지지 않는다
        assert events == []                      # $45 청산이 원장에 들어가지 않는다

    def test_unknown_phase_from_an_old_book_file_is_conservative(self, tmp_path):
        events: list = []
        book, _pos = self._stale_position(tmp_path, events, mark_phase=None)
        assert self._force(book).deferred == ["NVDA stale_close_deferred_no_regular_mark"]

    def test_a_regular_mark_still_closes_the_stale_position(self, tmp_path):
        # 공허하지 않음 — 정규장 관측 mark 면 종전대로 강제청산한다(생존편향 sink 유지).
        events: list = []
        book, _pos = self._stale_position(tmp_path, events, mark_phase="regular")
        report = self._force(book)
        assert report.closed == ["NVDA"] and report.deferred == []
        closed = [e for e in events if e.event_type == TradeEventType.TRADE_CLOSED]
        assert closed and closed[0].payload["exit_reason"] == (
            ExitReason.DATA_STALE_FORCED_EXIT.value
        )

    def test_off_session_poll_stamps_the_phase_and_keeps_the_stale_anchor(self, tmp_path):
        events: list = []
        book, pos = self._stale_position(tmp_path, events, mark_phase="regular")
        pos.last_quote_trading_date = "2026-07-13"

        book.on_quote("NVDA", 44.9775, now_iso=_NOW_ISO, trading_date="2026-07-17",
                      fills_enabled=False, manage_enabled=False, quote_phase="after")

        assert pos.last_price == 44.9775 and pos.last_price_phase == "after"
        # safety-auditor F2: 장외 폴은 stale 카운터를 리셋하지 않는다 — 리셋하면 "관측은 신선한데
        # 판정은 한 번도 없는" 포지션이 영구히 강제청산을 피한다.
        assert pos.last_quote_trading_date == "2026-07-13"
        assert self._force(book).deferred == ["NVDA stale_close_deferred_no_regular_mark"]

    def test_runner_evaluates_stale_after_the_quote_attempt(self, tmp_path):
        """순서 수리(codex S1 세번째 요구): 살아난 시세가 있으면 지난 mark 로 자르지 않는다."""
        settings, book, _events, analyses, _state = _registrable_tick(tmp_path)
        assert _run_registrable_tick(settings, book, analyses)["fills"]
        pos = book.positions["NVDA"]
        pos.last_quote_trading_date = "2026-06-01"   # 무시세 N세션 경과로 위장
        pos.last_price, pos.last_price_phase = 45.0, "regular"

        live = _run_registrable_tick(settings, book, analyses)   # 이 틱에 시세가 돌아온다

        assert "NVDA" in book.positions
        assert not [e for e in live["exits"] if "stale_forced" in e]
        assert book.positions["NVDA"].last_quote_trading_date == "2026-07-10"

        # 대조군: 시세가 여전히 안 나오면 종전대로 강제청산한다(게이트가 공허하지 않다).
        pos.last_quote_trading_date = "2026-06-01"
        dead = _run_registrable_tick(settings, book, analyses, client=_QuoteUnavailable())
        assert dead["exits"] == ["NVDA stale_forced"] and "NVDA" not in book.positions

    def test_runner_surfaces_the_deferral_instead_of_closing_on_an_off_session_mark(
        self, tmp_path,
    ):
        settings, book, _events, analyses, _state = _registrable_tick(tmp_path)
        _run_registrable_tick(settings, book, analyses)
        pos = book.positions["NVDA"]
        pos.last_quote_trading_date = "2026-06-01"
        pos.last_price, pos.last_price_phase = 45.0, "after"

        summary = _run_registrable_tick(settings, book, analyses, client=_QuoteUnavailable())

        assert summary["stale_close_deferred"] == ["NVDA stale_close_deferred_no_regular_mark"]
        assert "NVDA" in book.positions and not summary["exits"]


class TestOffSessionJudgmentDeferral:
    """safety-auditor F1: 장외 프린트가 **계획 사망**과 **체결 자격**을 확정하던 비대칭 수리."""

    def _plan_and_position(self, tmp_path, events):
        """같은 심볼에 오픈 포지션 + 미체결 leg2 가 공존하는 실제 사다리 상태."""
        book = _book(tmp_path, events)
        sc = _scenario()
        book.register_scenarios([sc])
        assert len(book.pending) == 2, "사다리 2 leg fixture 전제"
        book.on_quote("NVDA", sc.plan.legs[0].trigger_price,
                      now_iso=_NOW_ISO, trading_date=_DATE)
        assert "NVDA" in book.positions and len(book.pending) == 1
        return book, sc

    def test_off_session_pierce_does_not_reap_the_remaining_ladder_rung(self, tmp_path):
        events: list = []
        book, sc = self._plan_and_position(tmp_path, events)
        events.clear()

        report = book.on_quote("NVDA", sc.plan.plan_stop - 1.0, now_iso=_NOW_ISO,
                               trading_date=_DATE, fills_enabled=False, manage_enabled=False,
                               quote_phase="after")

        # 구 코드: 장외 관통이 남은 leg2 를 reap 했다 — 그날 정규장엔 관통이 없었는데도 계획된
        # 2차 진입이 시간외 프린트 하나로 사라진다(관리는 유예하면서 계획만 죽이는 비대칭).
        assert len(book.pending) == 1 and not report.reaped
        assert events == []

        # 다음 REGULAR 관측에서 같은 관통이 오면 그때 죽는다(판정 유예이지 면제가 아니다).
        resumed = book.on_quote("NVDA", sc.plan.plan_stop - 1.0,
                                now_iso=_NOW_ISO, trading_date=_DATE)
        assert not book.pending and resumed.reaped

    def test_off_session_pierce_does_not_consume_an_unfilled_plan(self, tmp_path):
        events: list = []
        book = _book(tmp_path, events)
        sc = _scenario()
        book.register_scenarios([sc])

        book.on_quote("NVDA", sc.plan.plan_stop - 1.0, now_iso=_NOW_ISO, trading_date=_DATE,
                      fills_enabled=False, manage_enabled=False, quote_phase="after")

        # 구 코드: 장외 관통이 plan_id 를 "소비" 처리해 그날 정규장 재등록·재진입이 영구 봉쇄됐다.
        assert len(book.pending) == 2 and not book.consumed_plan_ids
        assert events == []

        book.on_quote("NVDA", sc.plan.plan_stop - 1.0, now_iso=_NOW_ISO, trading_date=_DATE)
        assert not book.pending and sc.plan.plan_id in book.consumed_plan_ids

    def test_off_session_spike_does_not_arm_the_limit_price_fill(self, tmp_path):
        events: list = []
        book = _book(tmp_path, events)
        sc = _scenario()
        book.register_scenarios([sc])
        leg1 = book.pending[0]

        # 장외 스파이크가 limit 위에서 프린트 — 구 코드는 여기서 seen_above 를 켰다.
        book.on_quote("NVDA", leg1.price + 1.0, now_iso=_NOW_ISO, trading_date=_DATE,
                      fills_enabled=False, manage_enabled=False, quote_phase="after")
        assert leg1.seen_above is False

        # 다음 정규장 갭다운 = 놓일 때부터 marketable -> **관측가** 체결(계획가 우호 편향 차단)
        gap_down = leg1.price - 0.30
        report = book.on_quote("NVDA", gap_down, now_iso=_NOW_ISO, trading_date=_DATE)
        assert report.fills == [f"NVDA leg1@{gap_down}"]
        assert book.positions["NVDA"].avg_price == gap_down

    def test_regular_spike_still_arms_the_resting_touch(self, tmp_path):
        # 공허하지 않음 — 정규장에서 위->아래 관통이면 종전대로 계획가 체결이다.
        events: list = []
        book = _book(tmp_path, events)
        sc = _scenario()
        book.register_scenarios([sc])
        leg1 = book.pending[0]
        book.on_quote("NVDA", leg1.price + 1.0, now_iso=_NOW_ISO, trading_date=_DATE)
        assert leg1.seen_above is True
        report = book.on_quote("NVDA", leg1.price - 0.30, now_iso=_NOW_ISO, trading_date=_DATE)
        assert report.fills == [f"NVDA leg1@{leg1.price}"]


# -- quant 감사 U-1/U-4: 체결 시점 수익성 재평가 + ATR 하한의 격자 잔차 정직화 --


class TestRealizedFillCostGate:
    """계획이 통과했다는 사실은 **체결도** 통과했다는 뜻이 아니다(quant 감사 U-1).

    marketable leg 은 관측 프린트가로 채워지고 무효화는 ``price <= plan_stop`` 만 reap 하므로,
    스톱 **바로 위** 갭다운 프린트는 계획가 훨씬 아래에서 체결돼 진입-스톱 거리를 무너뜨린다 —
    실현 cost/R 이 상한의 수 배가 되고, 그 손실은 계획 게이트가 막으려던 바로 그 손실이다.
    """

    def _registered(self, tmp_path, events):
        book = _book(tmp_path, events)
        sc = _scenario()          # leg1 99.0 · leg2 97.0 · plan_stop 96.8
        book.register_scenarios([sc])
        return book, sc

    def test_gap_down_fill_next_to_the_stop_is_rejected_with_a_receipt(self, tmp_path):
        events: list = []
        book, sc = self._registered(tmp_path, events)
        near_stop = sc.plan.plan_stop + 0.20      # 실현 cost/R 2.68 = 상한의 7배

        report = book.on_quote("NVDA", near_stop, now_iso=_NOW_ISO, trading_date=_DATE,
                               max_fill_cost_r=0.35)

        assert not report.fills and not book.positions
        assert len(book.pending) == 2             # 계획은 살아 있다(지금 이 가격이 아닐 뿐)
        assert not book.consumed_plan_ids         # 소비도 아니다
        assert events == []                       # 원장에 허구 체결 0
        assert report.rejects and all(
            r.startswith("NVDA leg") and "fill_rejected_realized_cost_r" in r
            and "cost_r=" in r and "cap=0.350" in r
            for r in report.rejects
        )

    def test_a_healthy_fill_still_passes_the_same_gate(self, tmp_path):
        # 공허하지 않음 — 계획 근처 체결은 같은 상한을 통과한다.
        events: list = []
        book, sc = self._registered(tmp_path, events)
        report = book.on_quote("NVDA", sc.plan.legs[0].trigger_price,
                               now_iso=_NOW_ISO, trading_date=_DATE, max_fill_cost_r=0.35)
        assert report.fills and not report.rejects and "NVDA" in book.positions

    def test_gate_is_off_unless_the_caller_passes_a_cap(self, tmp_path):
        # 거버너 cap 규약 동형(register_scenarios) — 러너는 env 로 항상 주입한다.
        events: list = []
        book, sc = self._registered(tmp_path, events)
        report = book.on_quote("NVDA", sc.plan.plan_stop + 0.20,
                               now_iso=_NOW_ISO, trading_date=_DATE)
        assert report.fills and "NVDA" in book.positions

    def test_fill_payload_records_the_realized_cost_r(self, tmp_path):
        events: list = []
        book, sc = self._registered(tmp_path, events)
        book.on_quote("NVDA", sc.plan.legs[0].trigger_price,
                      now_iso=_NOW_ISO, trading_date=_DATE, max_fill_cost_r=0.35)
        fill = next(e for e in events if e.event_type == TradeEventType.FILL)
        assert fill.payload["realized_cost_r"] == pytest.approx(
            realized_cost_r(fill_price=sc.plan.legs[0].trigger_price, stop=sc.plan.plan_stop)
        )
        # 계획 cost_r 과 나란히 놓여야 "계획 대비 체결이 얼마나 나빠졌나"를 잴 수 있다.
        meta = _entry_snapshot(events).payload["feature_snapshot"]["entry_meta"]
        assert meta["plan_cost_r"] == pytest.approx(sc.cost_r)

    def test_realized_and_plan_cost_r_share_one_identity(self):
        # 산식 사본 금지 — 단일 leg 계획의 plan_cost_r 과 같은 체결가의 realized_cost_r 은 동일.
        sc = _scenario(types=("SWING_TREND",), hi=102.0, lo=90.0)
        single = sc.plan.legs[0]
        if len(sc.plan.legs) == 1:
            assert plan_cost_r(sc.plan) == pytest.approx(
                realized_cost_r(fill_price=single.trigger_price, stop=sc.plan.plan_stop)
            )
        assert realized_cost_r(fill_price=100.0, stop=100.0) == math.inf   # 리스크 0 = 무한

    def test_runner_injects_the_cap_from_the_same_env_object(self, tmp_path):
        settings, book, _events, analyses, _state = _registrable_tick(tmp_path)
        # plan_stop 91.6 바로 위 프린트 — 계획(cost/R 0.12)은 통과했지만 이 체결은 1.27 이다.
        summary = _run_registrable_tick(settings, book, analyses, client=_QuoteAt(92.0))
        assert summary["registered"] == 1 and not summary["fills"]
        assert not book.positions and len(book.pending) == 2
        assert summary["rejects"] and all(
            "fill_rejected_realized_cost_r" in r for r in summary["rejects"]
        )

    def test_runner_env_relaxation_lets_the_same_fill_through(self, tmp_path):
        # 게이트가 env 한 곳에서 온다는 증명(계획·체결 이원화 없음).
        settings, book, _events, analyses, _state = _registrable_tick(
            tmp_path, extra_env={"US_SHADOW_MAX_COST_R": "10"},
        )
        summary = _run_registrable_tick(settings, book, analyses, client=_QuoteAt(92.0))
        assert summary["fills"] and "NVDA" in book.positions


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


class TestOperationalCohortLabel:
    """운영 book 의 코호트는 tick 라벨이 아니라 **계획별 승인 계보**에서 온다.

    구 코드는 운영 book 을 ``"LLM_SELECTED"`` 로 하드코딩해, LLM 선택이 0 이라 결정론 baseline 이
    운영 선택이 된 날(US-6 fallback)의 entry_deny 기록이 전부 LLM 코호트로 귀속됐다 — 성과 비교의
    두 모수가 섞인다.
    """

    def _held_touch(self, tmp_path, *, selection_fallback):
        from stockbot.app.us_shadow_runner import US_KILL_SWITCH_FILENAME
        from stockbot.learning.us_entry_deny import UsEntryDenyLedger
        from stockbot.shared.utils.atomic_json import write_json

        settings, book, _events, analyses, state = _registrable_tick(
            tmp_path, selection_fallback=selection_fallback,
        )
        # 1틱: limit(98.0) 위 프린트 → 등록만 되고 체결은 없다.
        first = _run_registrable_tick(settings, book, analyses, client=_QuoteAt(99.0))
        assert first["registered"] == 1 and not first["fills"]
        # 2틱: kill 로 진입 보류 + limit touch → armed-but-denied 원장 1건.
        write_json(state / US_KILL_SWITCH_FILENAME, {"active": True, "reason": "test"})
        ledger_dir = tmp_path / "ledger" / "counterfactual"
        summary = _run_registrable_tick(
            settings, book, analyses, client=_QuoteAt(97.90),
            deny_ledger=UsEntryDenyLedger(ledger_dir),
        )
        assert summary["entry_denies"] and not summary["fills"]
        rows = [
            json.loads(line)
            for path in sorted(ledger_dir.glob("entry_deny-*.jsonl"))
            for line in path.read_text(encoding="utf-8").splitlines()
        ]
        assert rows
        return rows

    def test_llm_selected_day_is_recorded_as_the_llm_cohort(self, tmp_path):
        rows = self._held_touch(tmp_path, selection_fallback=False)
        assert {r["features"]["comparison_arm"] for r in rows} == {"LLM_SELECTED"}

    def test_deterministic_fallback_day_is_not_recorded_as_llm(self, tmp_path):
        rows = self._held_touch(tmp_path, selection_fallback=True)
        assert {r["features"]["comparison_arm"] for r in rows} == {"DETERMINISTIC_FALLBACK"}

    def test_legacy_leg_without_lineage_falls_back_to_llm(self, tmp_path):
        # S5-3 이전 등록분에는 selection_source 가 없고, 그 시기 운영 선택은 LLM 하나였다.
        from stockbot.app.us_shadow_runner import _leg_selection_source

        book = _book(tmp_path, [])
        book.register_scenarios([_scenario()])
        assert _leg_selection_source(book.pending[0]) == "LLM_SELECTED"


class TestSleeveRevisionStamp:
    """지평(sleeve) revision 을 진입 표본에 동결한다.

    찍어 두지 않으면 지평을 재선언한 뒤 과거 표본이 조용히 새 선언으로 재귀속돼, 성과 비교의
    모수가 사후에 바뀐다(측정 오염). W7(2026-09-05)부터 찍는 값은 **그 전략 1건**의 지문이다 —
    맵 전체 지문은 시드를 하나 추가하기만 해도 회전해 과거 표본을 통째로 UNKNOWN 으로 만든다
    (DK-18 U-C 결함). geometry 변경·타 시드 추가 어느 것에도 반응하지 않는다.
    """

    def test_entry_snapshot_carries_this_strategys_sleeve_revision(self, tmp_path):
        from stockbot.strategies.us_catalog import (
            US_SLEEVE_DECLARATION_REVISION,
            strategy_sleeve_revision,
        )

        events: list = []
        book = _book(tmp_path, events)
        sc = _scenario()
        book.register_scenarios([sc])
        book.on_quote("NVDA", sc.plan.legs[0].trigger_price,
                      now_iso=_NOW_ISO, trading_date=_DATE)
        entry = _entry_snapshot(events)
        snapshot = entry.payload["feature_snapshot"]
        assert snapshot["sleeve_revision"] == strategy_sleeve_revision(
            entry.payload["strategy_id"]
        )
        assert snapshot["sleeve_revision"].startswith("us-sleeve1-")
        # 맵 전체 지문은 더 이상 스탬프가 아니다(그것으로 게이트하면 시드 추가마다 축이 죽는다).
        assert snapshot["sleeve_revision"] != US_SLEEVE_DECLARATION_REVISION


# ── DK-18 S6-① 진입 밴드 상태기계(즉시 / 대기 / 밴드활성 / 무효) ─────────────────────────


class TestEntryBandStateMachine:
    """분기표 실행부 — ``us_shadow_book.on_quote`` 가 밴드 판정을 어떻게 체결로 옮기는가."""

    def _s02(self, **item_kw):
        """S02(눌림·대기 허용) 2-leg 계획. 기본 좌표: leg1 99.0 · leg2 97.0 · stop 96.8."""
        return _scenario(**item_kw)

    def test_marketable_ladder_does_not_double_fill_on_the_same_tick(self, tmp_path):
        """2026-09-02 JNJ 실사고 회귀: 첫 관측가가 두 rung **모두** 아래여도 leg2 는 체결되지 않는다.

        실 원장(data/us/ledger/counterfactual/comparison_arms/*/trade_events-2026-09-02.jsonl):
        JNJ leg1(계획 277.57)·leg2(계획 275.13)이 같은 틱 17:48:39.529765Z 에 **같은 가격 274.64**
        로 각 11주 MARKETABLE_LIMIT_AT_LAST 체결 = 사다리가 한 점으로 붕괴(anti-martingale 사다리가
        아니라 2배 시장가 매수). 2차 rung 은 평단을 낮출 때만 체결한다.
        """
        events = []
        book = _book(tmp_path, events)
        sc = self._s02()
        book.register_scenarios([sc])
        assert [p.price for p in book.pending] == [99.0, 97.0]

        report = book.on_quote("NVDA", 96.9, now_iso=_NOW_ISO, trading_date=_DATE)

        assert report.fills == ["NVDA leg1@96.9"]
        assert any("fill_rejected_rung_not_below_average" in r for r in report.rejects)
        assert [p.leg_index for p in book.pending] == [2]      # leg2 는 살아 남는다
        assert book.positions["NVDA"].qty == sc.plan.legs[0].qty
        assert book.positions["NVDA"].avg_price == 96.9

    def test_the_surviving_rung_fills_once_it_actually_averages_down(self, tmp_path):
        """거부는 계획 사망이 아니다 — 가격이 실제 평단 아래로 내려오면 계획대로 체결된다."""
        events = []
        book = _book(tmp_path, events)
        book.register_scenarios([self._s02()])
        book.on_quote("NVDA", 96.9, now_iso=_NOW_ISO, trading_date=_DATE)

        report = book.on_quote("NVDA", 96.85, now_iso=_NOW_ISO, trading_date=_DATE)

        assert report.fills == ["NVDA leg2@96.85"]
        assert book.pending == []
        assert book.positions["NVDA"].avg_price < 96.9

    def test_pullback_seed_pre_entry_stop_breach_aborts_with_a_typed_reason(self, tmp_path):
        """현행 US 시드 전건(하방 터치)은 진입 전 스톱 하회 = 지지 붕괴 = 셋업 실패."""
        events = []
        book = _book(tmp_path, events)
        book.register_scenarios([self._s02()])

        report = book.on_quote("NVDA", 96.8, now_iso=_NOW_ISO, trading_date=_DATE)

        assert book.pending == [] and "NVDA" not in book.positions
        assert report.reaped == ["NVDA plan_invalidated:price_stop@96.8"]
        assert [(r.to_state, r.intent, r.reason) for r in report.band_transitions] == [
            ("ABORTED", "ABORT", "price_stop"),
        ]

    def test_gap_seed_aborts_at_gap_fill_before_the_plan_stop(self, tmp_path):
        """S01(갭 지속)의 전제 사망 좌표 = 전일 고가 회복 실패. 계획 스톱보다 **먼저** 발화한다."""
        events = []
        book = _book(tmp_path, events)
        sc = _scenario(types=("GAP_FOLLOW",), capture=110.0, hi=102.0, lo=98.0)
        assert sc.strategy_id == "US-S01_GAP_CONTINUATION"
        assert (sc.invalidation_token, sc.invalidation_level) == ("gap_fill", 102.0)
        assert sc.plan.plan_stop == 101.2          # 갭 하단 - 0.2*R1
        book.register_scenarios([sc])

        # 갭 유지(지정가 위 프린트) → 무효화 없음·체결 없음(지정가는 그대로 대기)
        assert book.on_quote("NVDA", 111.0, now_iso=_NOW_ISO, trading_date=_DATE).reaped == []
        assert len(book.pending) == 2
        # 102.0 이하 = 갭 메움 = 전제 사망. 계획 스톱(101.2)에 닿기 전에 죽는다.
        report = book.on_quote("NVDA", 101.9, now_iso=_NOW_ISO, trading_date=_DATE)
        assert report.reaped == ["NVDA plan_invalidated:invalidation@101.9"]
        assert book.pending == [] and "NVDA" not in book.positions
        row = report.band_transitions[-1]
        assert (row.intent, row.reason, row.invalidation_fired) == (
            "ABORT", "invalidation", ("gap_fill",),
        )

    def test_seeds_without_a_usable_sensor_declare_the_gap_instead_of_pretending(self, tmp_path):
        """S05 의 진짜 무효화(거래량 급증 소멸)는 관측 축이 없다 — 이름만 붙이지 않고 각인한다.

        STR-3(2026-09-15): 이 축을 들고 있던 US-S04_VOLUME_SURGE(INTRADAY_MOMENTUM)는 그 후보
        유형과 함께 삭제됐다 — 같은 미관측 토큰을 선언한 US-S05(EVENT_DRIVEN)로 축을 옮긴다."""
        sc = _scenario(types=("EVENT_DRIVEN",))
        assert sc.strategy_id == "US-S05_EVENT_CONTINUATION"
        assert sc.invalidation_token is None
        assert sc.invalidation_unsupported == ("volume_surge_collapse",)
        events = []
        book = _book(tmp_path, events)
        book.register_scenarios([sc])
        report = book.on_quote("NVDA", 98.5, now_iso=_NOW_ISO, trading_date=_DATE)
        assert report.band_transitions[0].invalidation_unsupported == (
            "volume_surge_collapse",
        )

    # ── 대기(WAIT) ────────────────────────────────────────────────────────────────
    # leg1 98 · leg2 94 · stop 91.6
    _WAIT_ITEM: ClassVar[dict[str, float]] = {
        "capture": 100.0, "hi": 102.0, "lo": 94.0, "atr": 2.0,
    }

    def test_wait_holds_the_entry_while_meaningful_improvement_remains(self, tmp_path):
        events = []
        book = _book(tmp_path, events)
        sc = self._s02(**self._WAIT_ITEM)
        assert (sc.band_worst, sc.band_best, sc.wait_policy) == (98.0, 94.0, "LEVEL_GAP_V1")
        book.register_scenarios([sc])

        report = book.on_quote(
            "NVDA", 97.0, now_iso=_NOW_ISO, trading_date=_DATE,
            band_wait_max_ticks=2, band_wait_gap_atr=0.3,
        )

        assert report.fills == [] and "NVDA" not in book.positions
        assert report.waits and "ticks=1/2" in report.waits[0]
        row = report.band_transitions[-1]
        assert (row.from_state, row.to_state, row.intent, row.reason) == (
            "WATCH", "IN_BAND", "WAIT", "wait_better",
        )
        assert row.wait_eps_basis == "atr" and row.wait_score == 1.0

    def test_wait_budget_exhaustion_takes_the_entry(self, tmp_path):
        events = []
        book = _book(tmp_path, events)
        book.register_scenarios([self._s02(**self._WAIT_ITEM)])
        kw = {
            "now_iso": _NOW_ISO, "trading_date": _DATE,
            "band_wait_max_ticks": 2, "band_wait_gap_atr": 0.3,
        }
        assert book.on_quote("NVDA", 97.0, **kw).fills == []
        assert book.on_quote("NVDA", 97.0, **kw).fills == []
        report = book.on_quote("NVDA", 97.0, **kw)          # 예산 소진 → 즉시
        assert report.fills == ["NVDA leg1@97.0"]
        assert report.band_transitions[-1].intent == "IMMEDIATE"

    def test_wait_is_off_when_the_caller_does_not_enable_it(self, tmp_path):
        """기본값(band_wait_max_ticks=0) = 구 거동 — 진입을 늦추는 기능은 호출자가 켜야 산다."""
        events = []
        book = _book(tmp_path, events)
        book.register_scenarios([self._s02(**self._WAIT_ITEM)])
        assert book.on_quote(
            "NVDA", 97.0, now_iso=_NOW_ISO, trading_date=_DATE,
        ).fills == ["NVDA leg1@97.0"]

    def test_a_genuine_resting_limit_never_waits(self, tmp_path):
        """위→아래 관통 대기 중이던 지정가는 체결가가 계획가로 확정 = 더 좋은 자리가 없다."""
        events = []
        book = _book(tmp_path, events)
        book.register_scenarios([self._s02(**self._WAIT_ITEM)])
        kw = {
            "now_iso": _NOW_ISO, "trading_date": _DATE,
            "band_wait_max_ticks": 6, "band_wait_gap_atr": 0.3,
        }
        book.on_quote("NVDA", 99.0, **kw)                    # leg1 위 프린트 → seen_above
        report = book.on_quote("NVDA", 97.0, **kw)
        assert report.fills == ["NVDA leg1@98.0"]            # 관측가 97.0 이 아니라 계획가 98.0
        assert report.waits == []
        assert report.band_transitions[-1].intent == "ENTER_BAND"

    def test_price_below_the_best_rung_is_not_a_reason_to_wait(self, tmp_path):
        """관측가가 이미 계획의 최선 자리 아래면 남은 개선분이 0 이다(거리 절대값 함정 회귀)."""
        events = []
        book = _book(tmp_path, events)
        book.register_scenarios([self._s02(**self._WAIT_ITEM)])
        report = book.on_quote(
            "NVDA", 93.0, now_iso=_NOW_ISO, trading_date=_DATE,   # band_best 94 아래
            band_wait_max_ticks=6, band_wait_gap_atr=0.3,
        )
        assert report.waits == [] and report.fills

    def test_single_leg_plan_never_waits_because_it_declares_no_better_price(self, tmp_path):
        events = []
        book = _book(tmp_path, events)
        sc = self._s02(capture=100.0, hi=102.0, lo=99.5, atr=2.0)
        assert len(sc.plan.legs) == 1 and sc.band_best == sc.band_worst
        book.register_scenarios([sc])
        report = book.on_quote(
            "NVDA", 99.0, now_iso=_NOW_ISO, trading_date=_DATE,
            band_wait_max_ticks=6, band_wait_gap_atr=0.3,
        )
        assert report.waits == [] and report.fills

    def test_atr_less_plan_does_not_wait_on_a_price_percent_fallback(self, tmp_path):
        events = []
        book = _book(tmp_path, events)
        sc = self._s02(capture=100.0, hi=102.0, lo=94.0)      # atr 미주입
        assert sc.atr_at_entry is None
        book.register_scenarios([sc])
        report = book.on_quote(
            "NVDA", 97.0, now_iso=_NOW_ISO, trading_date=_DATE,
            band_wait_max_ticks=6, band_wait_gap_atr=0.3,
        )
        assert report.waits == [] and report.fills == ["NVDA leg1@97.0"]

    # ── 세션 게이트·영속·원장 ──────────────────────────────────────────────────────
    def test_off_session_tick_makes_no_band_judgement_at_all(self, tmp_path):
        """DK-18 S1 파리티: 장외 폴은 mark 만 갱신한다 — 밴드 전이·대기·무효화 전부 유예."""
        events = []
        book = _book(tmp_path, events)
        book.register_scenarios([self._s02(**self._WAIT_ITEM)])
        report = book.on_quote(
            "NVDA", 91.0, now_iso=_NOW_ISO, trading_date=_DATE,   # 스톱(91.6) 아래 프린트
            manage_enabled=False, quote_phase="after",
            band_wait_max_ticks=6, band_wait_gap_atr=0.3,
        )
        assert report.band_transitions == [] and report.reaped == []
        assert len(book.pending) == 2
        assert [p.band_state for p in book.pending] == ["WATCH", "WATCH"]

    def test_band_state_and_wait_budget_survive_restart(self, tmp_path):
        events = []
        book = _book(tmp_path, events)
        book.register_scenarios([self._s02(**self._WAIT_ITEM)])
        book.on_quote(
            "NVDA", 97.0, now_iso=_NOW_ISO, trading_date=_DATE,
            band_wait_max_ticks=6, band_wait_gap_atr=0.3,
        )
        reloaded = _mk_book(tmp_path / "book.json")
        assert [(p.band_state, p.band_wait_ticks) for p in reloaded.pending] == [
            ("IN_BAND", 1), ("IN_BAND", 1),
        ]
        assert reloaded.pending[0].wait_policy == "LEVEL_GAP_V1"
        assert reloaded.pending[0].entry_archetype == "pullback"

    def test_old_book_documents_without_band_keys_restore_to_the_legacy_behaviour(
        self, tmp_path,
    ):
        """구 book(밴드 키 없음) = 점 구간·대기 없음 — 승계가 조용히 거동을 바꾸지 않는다."""
        events = []
        book = _book(tmp_path, events)
        book.register_scenarios([self._s02(**self._WAIT_ITEM)])
        book.persist()
        doc = json.loads((tmp_path / "book.json").read_text(encoding="utf-8"))
        for leg in doc["pending"]:
            for key in (
                "band_best", "band_state", "band_wait_ticks", "wait_policy",
                "entry_archetype", "invalidation_token", "invalidation_level",
                "invalidation_unsupported", "trigger_intent",
            ):
                leg.pop(key)
        (tmp_path / "book.json").write_text(json.dumps(doc), encoding="utf-8")

        reloaded = _mk_book(tmp_path / "book.json")
        assert [(p.band_state, p.wait_policy) for p in reloaded.pending] == [
            ("WATCH", "OFF"), ("WATCH", "OFF"),
        ]
        assert reloaded.on_quote(
            "NVDA", 97.0, now_iso=_NOW_ISO, trading_date=_DATE,
            band_wait_max_ticks=6, band_wait_gap_atr=0.3,
        ).fills == ["NVDA leg1@97.0"]

    def test_corrupt_band_state_is_fail_loud(self, tmp_path):
        with pytest.raises(ValueError, match="unknown band_state"):
            UsPendingLeg(
                plan_id="p", symbol="NVDA", strategy_id="s", playbook="SWING_PULLBACK_BUY",
                leg_index=1, price=99.0, qty=1, plan_stop=96.8, target=105.0,
                time_stop_sessions=8, trading_date=_DATE, band_state="IN_ZONE",
            )

    def test_transition_sink_receives_the_batch_and_failures_do_not_kill_the_tick(
        self, tmp_path,
    ):
        seen = []
        book = _mk_book(tmp_path / "book.json", band_transition_sink=seen.append)
        book.register_scenarios([self._s02()])
        book.on_quote("NVDA", 96.8, now_iso=_NOW_ISO, trading_date=_DATE)
        assert len(seen) == 1 and seen[0][0].to_state == "ABORTED"

        def _boom(_rows):
            raise OSError("disk full")

        book2 = _mk_book(tmp_path / "book2.json", band_transition_sink=_boom)
        book2.register_scenarios([self._s02()])
        report = book2.on_quote("NVDA", 96.8, now_iso=_NOW_ISO, trading_date=_DATE)
        assert report.reaped and book2.pending == []      # 판정은 그대로 살아 있다

    def test_ledger_writes_a_dated_partition_with_the_arm_label(self, tmp_path):
        from stockbot.app.us_shadow_runner import UsBandTransitionLedger

        ledger = UsBandTransitionLedger(tmp_path, comparison_arm="deterministic_baseline")
        book = _mk_book(tmp_path / "book.json", band_transition_sink=ledger)
        book.register_scenarios([self._s02()])
        book.on_quote("NVDA", 96.8, now_iso=_NOW_ISO, trading_date=_DATE)

        written = sorted(tmp_path.glob("us_band_transitions-*.jsonl"))
        assert len(written) == 1
        rows = [json.loads(x) for x in written[0].read_text(encoding="utf-8").splitlines()]
        assert len(rows) == 1
        assert rows[0]["schema_version"] == "us_band_transition.v1"
        assert rows[0]["comparison_arm"] == "deterministic_baseline"
        assert rows[0]["intent"] == "ABORT" and rows[0]["market"] == "US"
        assert ledger.write_failures == 0

    def test_scenario_band_worst_is_exactly_the_first_rung(self):
        """밴드 마지노선 = 사이징 앵커. 두 값이 갈리면 대기·무장 판정이 계획과 어긋난다."""
        for types in (("SWING_TREND",), ("GAP_FOLLOW",), ("EVENT_DRIVEN",)):
            sc = _scenario(types=types, capture=110.0, hi=102.0, lo=94.0, atr=2.0)
            assert sc.band_worst == sc.plan.legs[0].trigger_price
            assert sc.band_best == (
                sc.plan.legs[1].trigger_price if len(sc.plan.legs) > 1
                else sc.plan.legs[0].trigger_price
            )
            assert sc.trigger_intent == "LIMIT_TOUCH"   # 지정가는 항상 capture 아래


class TestBookAppliesTheFrozenAtrFloorAtFillTime:
    """책(book) 계층 게이트 — 계획이 동결한 ``stop_atr_floor`` 를 체결 시점 평단에 재적용한다.

    비용 게이트(``max_fill_cost_r``)와 독립이라 호출자 opt-in 이 없다: 계획이 0.0 을 동결했으면
    predicate 가 no-op 이고, 양수를 동결했으면 env 현재값과 무관하게 그 값이 적용된다.
    """

    def _registered(self, tmp_path, events, *, atr=4.0, floor=0.5):
        from dataclasses import replace

        book = _book(tmp_path, events)
        sc = replace(_scenario(), atr_at_entry=atr, stop_atr_floor=floor)   # plan_stop 96.8
        book.register_scenarios([sc])
        return book, sc

    def test_gap_fill_inside_the_atr_floor_is_rejected_and_the_plan_survives(self, tmp_path):
        events: list = []
        book, sc = self._registered(tmp_path, events)
        assert all(p.plan_stop_atr_floor == 0.5 for p in book.pending)
        inside = sc.plan.plan_stop + 1.0         # 스톱까지 0.25 ATR — 하한 0.5 ATR 아래

        report = book.on_quote("NVDA", inside, now_iso=_NOW_ISO, trading_date=_DATE)

        assert not report.fills and not book.positions and events == []
        assert len(book.pending) == 2 and not book.consumed_plan_ids
        assert report.rejects and all(
            r.startswith("NVDA leg") and "fill_rejected_stop_atr_floor" in r
            and "stop_atr=0.25" in r and "floor=0.500" in r
            for r in report.rejects
        )

    def test_fill_outside_the_floor_passes_and_a_zero_floor_is_a_no_op(self, tmp_path):
        events: list = []
        book, sc = self._registered(tmp_path, events)
        report = book.on_quote("NVDA", sc.plan.legs[0].trigger_price,
                               now_iso=_NOW_ISO, trading_date=_DATE)
        assert report.fills and not report.rejects and "NVDA" in book.positions
        # 하한 0.0(ATR 결손·게이트 해제·thesis 무효화 시드) = 구 거동 그대로.
        events2: list = []
        book2, sc2 = self._registered(tmp_path / "b", events2, floor=0.0)
        report2 = book2.on_quote("NVDA", sc2.plan.plan_stop + 1.0,
                                 now_iso=_NOW_ISO, trading_date=_DATE)
        assert report2.fills and not report2.rejects

    def test_pending_leg_round_trips_the_floor_and_old_books_restore_zero(self, tmp_path):
        events: list = []
        book, _sc = self._registered(tmp_path, events)
        leg = book.pending[0]
        assert UsPendingLeg.from_dict(leg.to_dict()).plan_stop_atr_floor == 0.5
        legacy = {k: v for k, v in leg.to_dict().items() if k != "plan_stop_atr_floor"}
        assert UsPendingLeg.from_dict(legacy).plan_stop_atr_floor == 0.0



# ── DK-19: 저널 리플레이 재구성(2026-09-06 정전 실사고 — 북 3개 전량 NUL) ─────────────
#
# 계약: 원장이 결정하는 것은 **전부** 되감기고, 결정하지 못하는 것은 이름으로 보고한다.
# 아래 왕복 테스트가 "결정한다"의 정의다 — 실제 book API 로 만든 상태와 그 저널을 되감은
# 결과가 **필드 단위로 같아야** 하고, 다른 것은 선언된 틱-관측 필드뿐이어야 한다.


class TestJournalReplay:
    def _drive(self, tmp_path):
        """진입 2레그 → 본전 arm → TP1 → TP2 → (열린 채) + 별 심볼 전량 스톱아웃 + 미체결 pending."""
        events: list = []
        book = _book(tmp_path, events)
        held = _scenario(symbol="NVDA")
        stopped = _scenario(symbol="AMD")
        idle = _scenario(symbol="INTC")
        assert book.register_scenarios([held, stopped, idle]) == 3

        leg1, leg2 = held.plan.legs[0], held.plan.legs[1]
        # ① leg1 체결(관측가가 지정가 위에서 온 적 없으므로 marketable → 관측가 체결)
        book.on_quote("NVDA", leg1.trigger_price, now_iso=_NOW_ISO, trading_date=_DATE,
                      excd="NAS")
        # ② leg2 체결 — 평단을 낮추는 rung 만 체결된다(사다리 불변식)
        book.on_quote("NVDA", leg2.trigger_price, now_iso=_NOW_ISO, trading_date=_DATE,
                      excd="NAS")
        assert book.positions["NVDA"].entry_filled_qty == leg1.qty + leg2.qty
        pos = book.positions["NVDA"]
        r = pos.per_share_risk()
        # ③ pre-TP1 본전 arm(STOP_MOVED 1건)
        book.on_quote("NVDA", pos.avg_price + 0.5 * r, now_iso=_NOW_ISO, trading_date=_DATE)
        assert pos.stop_move_seq >= 1
        # ④ TP1 → ⑤ TP2(각각 부분청산 leg + 스톱 상향)
        book.on_quote("NVDA", pos.avg_price + 1.05 * r, now_iso=_NOW_ISO, trading_date=_DATE)
        assert pos.state == "tp1_locked"
        book.on_quote("NVDA", pos.avg_price + 2.05 * r, now_iso=_NOW_ISO, trading_date=_DATE)
        assert pos.state == "runner" and pos.qty > 0

        # ⑥ 다른 심볼: 진입 후 스톱아웃 전량 청산(TRADE_CLOSED 경로)
        book.on_quote("AMD", stopped.plan.legs[0].trigger_price,
                      now_iso=_NOW_ISO, trading_date=_DATE, excd="NAS")
        book.on_quote("AMD", stopped.plan.plan_stop, now_iso=_NOW_ISO, trading_date=_DATE)
        assert "AMD" not in book.positions

        # ⑦ INTC 는 한 번도 체결되지 않아 pending 으로 남는다(원장에 사건 0 = 복원 불가 축)
        assert any(p.symbol == "INTC" for p in book.pending)
        book.persist()
        return book, events

    def test_unjournaled_ticks_make_the_excursion_a_lower_bound_not_a_guess(self, tmp_path):
        """폴 사이 관측은 **사건이 아니라** 저널에 없다 — 되감기는 참값의 하한을 내고 그렇다고 말한다.

        하한이 보수인 근거: 낮은 MFE 는 트레일 후보를 낮추므로 스톱이 **느슨해지지 않는다**
        (스톱 자체는 STOP_MOVED 로 정확히 복원된다).
        """
        events: list = []
        book = _book(tmp_path, events)
        sc = _scenario()
        book.register_scenarios([sc])
        book.on_quote("NVDA", sc.plan.legs[0].trigger_price,
                      now_iso=_NOW_ISO, trading_date=_DATE, excd="NAS")
        pos = book.positions["NVDA"]
        r = pos.per_share_risk()
        # 사건을 만들지 않는 틱(본전 arm 문턱 0.35R 아래·TP1 아래) — 원장에 흔적이 없다.
        before = len(events)
        book.on_quote("NVDA", pos.avg_price + 0.2 * r, now_iso=_NOW_ISO, trading_date=_DATE)
        assert len(events) == before
        assert pos.mfe_price == pytest.approx(pos.avg_price + 0.2 * r)
        book.persist()

        replayed = usb.replay_journal(events)
        restored = replayed.positions["NVDA"]
        assert restored.mfe_price < pos.mfe_price          # 하한이지 추정이 아니다
        assert restored.stop == pos.stop                   # 스톱은 정확히 복원된다
        assert "mfe_price" in replayed.unrecoverable[pos.trade_id]

    def test_roundtrip_persisted_book_equals_journal_replay_field_by_field(self, tmp_path):
        _live, events = self._drive(tmp_path)
        persisted = json.loads((tmp_path / "book.json").read_text(encoding="utf-8"))
        # 양쪽 다 **북 문서**로 비교한다(tuple/list 같은 직렬화 표현 차이는 비교 축이 아니다 —
        # 실제로 파일에 남는 모양이 같은지가 계약이다).
        replayed = json.loads(json.dumps(usb.replay_journal(events).to_book_doc()))

        assert replayed["schema_version"] == persisted["schema_version"]
        assert replayed["realized_net_usd_total"] == persisted["realized_net_usd_total"]
        assert set(replayed["positions"]) == set(persisted["positions"])
        skip = set(usb.UNRECOVERABLE_POSITION_FIELDS)
        for symbol, want in persisted["positions"].items():
            got = replayed["positions"][symbol]
            assert set(got) == set(want), symbol
            for name in sorted(set(want) - skip):
                assert got[name] == want[name], f"{symbol}.{name}"

    def test_only_the_declared_tick_observations_differ(self, tmp_path):
        """선언 밖 필드가 조용히 어긋나지 않는가(목록이 낡으면 이 테스트가 먼저 깨진다)."""
        _live, events = self._drive(tmp_path)
        persisted = json.loads((tmp_path / "book.json").read_text(encoding="utf-8"))
        replayed = json.loads(json.dumps(usb.replay_journal(events).to_book_doc()))
        differing = {
            name
            for symbol, want in persisted["positions"].items()
            for name, value in want.items()
            if replayed["positions"][symbol][name] != value
        }
        assert differing <= set(usb.UNRECOVERABLE_POSITION_FIELDS)
        # 그리고 그 차이는 실제로 존재한다(목록이 과장이 아니라 사실이라는 확인).
        assert "last_price_phase" in differing

    def test_book_level_unrecoverable_fields_default_conservatively(self, tmp_path):
        book, events = self._drive(tmp_path)
        result = usb.replay_journal(events)
        doc = result.to_book_doc()
        # ① pending 은 복원되지 않는다 → 복원 직후 신규 체결 0(재진입 차단 쪽)
        assert doc["pending"] == [] and any(p.symbol == "INTC" for p in book.pending)
        # ② 체결로 소비된 계획은 복원된다(청산 직후 같은 계획 되사기 차단 유지)
        assert set(result.consumed_plan_ids) == set(book.consumed_plan_ids) - {
            "2026-07-13_INTC_US-S03_PULLBACK_TO_SUPPORT"
        }
        # ③ 마지막 mark 의 세션은 미확인 → 무시세 강제청산이 유예된다(없는 체결 금지)
        restored = usb.UsShadowPosition.from_dict(doc["positions"]["NVDA"])
        assert restored.last_price_phase is None and restored.last_price > 0

    def test_restored_book_defers_stale_force_close_instead_of_inventing_a_fill(self, tmp_path):
        """보수 기본값이 말이 아니라 거동으로 성립하는가(뮤테이션 축)."""
        from stockbot.shared.utils.atomic_json import write_json

        _book_a, events = self._drive(tmp_path)
        doc = usb.replay_journal(events).to_book_doc()
        restored_path = tmp_path / "restored.json"
        write_json(restored_path, doc)
        emitted: list = []
        restored = _mk_book(restored_path, emit=emitted.append)
        report = restored.force_close_stale(
            current_trading_date="2026-08-13",
            sessions_since_fn=lambda _a, _b: 99,
            max_stale_sessions=3,
            now_iso=_NOW_ISO,
        )
        assert report.closed == [] and report.deferred == [
            f"NVDA {usb.STALE_CLOSE_DEFERRED_NO_REGULAR_MARK}"
        ]
        assert not _closed(emitted)

    def test_legacy_journal_without_plan_coordinates_is_blocked_not_invented(self, tmp_path):
        """구 원장(청산 좌표 미기록)은 **열린 포지션을 복원하지 않는다** — 2026-09-06 비교군 실물 모양."""
        _book_a, events = self._drive(tmp_path)
        legacy = []
        for event in events:
            if event.event_type is not TradeEventType.ENTRY_SNAPSHOT:
                legacy.append(event)
                continue
            payload = json.loads(json.dumps(event.payload))
            meta = payload["feature_snapshot"]["entry_meta"]
            meta.pop("plan_target")
            meta.pop("plan_time_stop_sessions")
            legacy.append(
                type(event)(
                    event_id=event.event_id, event_type=event.event_type,
                    trade_id=event.trade_id, ts=event.ts, payload=payload,
                )
            )
        result = usb.replay_journal(legacy)
        assert result.positions == {} and not result.complete
        blocked_symbols = {p.symbol for p in result.blocked_positions.values()}
        assert blocked_symbols == {"NVDA"}          # 청산된 AMD 는 좌표 없이도 완전히 되감긴다
        assert len(result.closed_trade_ids) == 1
        for missing in result.blocked.values():
            assert missing == usb.REQUIRED_PLAN_COORDINATE_KEYS
        # 부분 재구성은 **진단 전용**이라 북 문서에 새지 않는다.
        assert result.to_book_doc()["positions"] == {}

    def test_entry_snapshot_carries_the_plan_exit_coordinates(self, tmp_path):
        events: list = []
        book = _book(tmp_path, events)
        sc = _scenario()
        book.register_scenarios([sc])
        book.on_quote("NVDA", sc.plan.legs[0].trigger_price,
                      now_iso=_NOW_ISO, trading_date=_DATE, excd="NAS")
        entry = next(e for e in events if e.event_type == TradeEventType.ENTRY_SNAPSHOT)
        meta = entry.payload["feature_snapshot"]["entry_meta"]
        assert meta["plan_target"] == sc.target
        assert meta["plan_time_stop_sessions"] == sc.time_stop_sessions


class TestEventWindowStamp:
    """SH-9.2⑥ US 대칭 — 관측 전용·가중 0(KR ``entry_meta["event_window"]`` 파리티)."""

    def test_stamp_is_frozen_on_registration_and_journaled(self, tmp_path):
        events: list = []
        stamp = {"schema": "event_window_stamp.v1", "market": "US",
                 "would_block": ["US_CPI"], "decision_weight": 0.0}
        book = _mk_book(
            tmp_path / "book.json", emit=events.append,
            event_window_stamp=lambda: dict(stamp),
        )
        sc = _scenario()
        book.register_scenarios([sc])
        assert all(leg.event_window == stamp for leg in book.pending)
        book.on_quote("NVDA", sc.plan.legs[0].trigger_price,
                      now_iso=_NOW_ISO, trading_date=_DATE, excd="NAS")
        entry = next(e for e in events if e.event_type == TradeEventType.ENTRY_SNAPSHOT)
        assert entry.payload["feature_snapshot"]["entry_meta"]["event_window"] == stamp

    def test_absent_or_failing_producer_leaves_no_key_and_does_not_change_behavior(
        self, tmp_path,
    ):
        """부재·예외 = 키 없음(빈 dict 날조 금지) + 체결·수량·좌표 **완전 동일**(행동 변화 0 락)."""
        def _blank(tmp, producer):
            events: list = []
            book = _mk_book(
                tmp / "book.json", emit=events.append, event_window_stamp=producer,
            )
            sc = _scenario()
            book.register_scenarios([sc])
            book.on_quote("NVDA", sc.plan.legs[0].trigger_price,
                          now_iso=_NOW_ISO, trading_date=_DATE, excd="NAS")
            return book, events

        def _boom():
            raise RuntimeError("producer down")

        base, base_events = _blank(tmp_path / "a", None)
        raised, raised_events = _blank(tmp_path / "b", _boom)
        empty, _ = _blank(tmp_path / "c", lambda: {})
        for events in (base_events, raised_events):
            entry = next(e for e in events if e.event_type == TradeEventType.ENTRY_SNAPSHOT)
            assert "event_window" not in entry.payload["feature_snapshot"]["entry_meta"]
        assert all(leg.event_window is None for leg in empty.pending)
        # 뮤테이션 락: 스탬프 유무가 포지션 상태를 1비트도 바꾸지 않는다(``trade_id`` 는 uuid4 라
        # 실행마다 다른 값이고 관측물과 무관하다 — 그것만 뺀 전 필드를 비교한다).
        def _shape(book):
            row = book.positions["NVDA"].to_dict()
            del row["trade_id"]
            return row

        assert _shape(base) == _shape(raised) == _shape(empty)

    def test_pending_leg_round_trips_the_stamp_and_old_books_restore_none(self, tmp_path):
        events: list = []
        book = _mk_book(
            tmp_path / "book.json", emit=events.append,
            event_window_stamp=lambda: {"schema": "event_window_stamp.v1"},
        )
        book.register_scenarios([_scenario()])
        leg = book.pending[0]
        assert UsPendingLeg.from_dict(leg.to_dict()).event_window == leg.event_window
        legacy = {k: v for k, v in leg.to_dict().items() if k != "event_window"}
        assert UsPendingLeg.from_dict(legacy).event_window is None


class TestFillGateRejectReceipts:
    """체결 게이트 거절이 typed 로 돌아오는가(러너가 durable 원장으로 옮기는 입력)."""

    def test_cost_r_gate_returns_a_typed_reject_with_metric_and_cap(self, tmp_path):
        events: list = []
        book = _book(tmp_path, events)
        sc = _scenario()
        book.register_scenarios([sc])
        report = book.on_quote(
            "NVDA", sc.plan.legs[0].trigger_price,
            now_iso=_NOW_ISO, trading_date=_DATE, max_fill_cost_r=0.0001,
        )
        assert not report.fills and report.rejects
        assert [r.reason for r in report.fill_gate_rejects] == [
            usb.FILL_GATE_REALIZED_COST_R
        ] * len(report.fill_gate_rejects)
        first = report.fill_gate_rejects[0]
        assert first.cap == 0.0001 and first.metric > 0.0001
        assert first.leg.plan_id == sc.plan.plan_id
        assert "NVDA" not in book.positions      # pending 유지 · 계획 소비 아님

    def test_atr_floor_gate_returns_a_typed_reject(self, tmp_path):
        events: list = []
        book = _book(tmp_path, events)
        sc = _scenario(atr=1.25)
        book.register_scenarios([sc])
        for leg in book.pending:
            leg.plan_stop_atr_floor = 5.0        # 계획이 동결한 하한(체결가 재판정 축)
        report = book.on_quote("NVDA", sc.plan.legs[0].trigger_price,
                               now_iso=_NOW_ISO, trading_date=_DATE)
        assert not report.fills
        assert {r.reason for r in report.fill_gate_rejects} == {usb.FILL_GATE_STOP_ATR_FLOOR}
        assert all(r.cap == 5.0 for r in report.fill_gate_rejects)

    def test_clean_fill_leaves_no_receipt(self, tmp_path):
        events: list = []
        book = _book(tmp_path, events)
        sc = _scenario()
        book.register_scenarios([sc])
        report = book.on_quote("NVDA", sc.plan.legs[0].trigger_price,
                               now_iso=_NOW_ISO, trading_date=_DATE, excd="NAS")
        assert report.fills and report.fill_gate_rejects == []


# ══════════════════════════════════════════════════════════════════════════════════════
# S2-B ② 단일 장부(KR+US) 진입 게이트
# ══════════════════════════════════════════════════════════════════════════════════════


def _kr_shadow_book_doc(
    *, realized_total=0.0, realized_today=0.0, realized_today_date=None,
    positions=None, pending_limits=None, plans=None,
):
    """KR ``shadow_lifecycle._persist`` 페이로드의 **키 계약 사본**(필요 키만).

    구조가 바뀌면 ``tests/unit/test_capital_accounting.py`` 의 키 계약 테스트가 먼저 red 가 된다.
    """
    return {
        "version": 2,
        "positions": positions or {},
        "pending_limits": pending_limits or {},
        "plans": plans or {},
        "equity": {
            "realized_net_total_krw": realized_total,
            "realized_net_today_krw": realized_today,
            # 당일 실현은 이 날짜에 종속이다(다른 날짜 = 오늘 분자 아님 — read_kr_shadow_side).
            "realized_today_date": realized_today_date,
        },
    }


class TestSingleLedgerEntryGate:
    """US 등록 게이트가 KR+US 합산 장부를 분모로 쓰는지 — 러너 배선 전수(네트워크 0)."""

    _US_DIRS: ClassVar[tuple[str, ...]] = (
        "US_DATA_LEDGER_DIR", "US_DATA_STATE_DIR", "US_DATA_OBSERVE_DIR", "US_DATA_LEARNING_DIR",
    )

    def _registrable(self, tmp_path, extra_env=None):
        # 실 저장소 원장 오염 차단(conftest 가드) — US 4계층을 전부 tmp 로 주입한다.
        env = {key: str(tmp_path / key.lower()) for key in self._US_DIRS}
        env["US_DATA_OBSERVE_DIR"] = str(tmp_path / "observe")   # 후보 파일 자리와 일치해야 한다
        env.update(extra_env or {})
        return _registrable_tick(tmp_path, extra_env=env)

    def _run(self, settings, book, analysis, *, fx_quote=None, client=None):
        return _run_registrable_tick(
            settings, book, analysis, fx_quote=fx_quote, client=client,
        )

    # ── ① FX 3상 ────────────────────────────────────────────────────────────────────
    def test_absent_fx_holds_every_registration(self, tmp_path):
        """환율이 없으면 분모를 만들 수 없다 → 1.0/마지막 값으로 밀지 않고 등록 전체 보류."""
        settings, book, _events, analysis, _state = self._registrable(tmp_path)
        summary = self._run(settings, book, analysis, fx_quote=lambda _now: (None, None))
        assert "fx_stale" in summary["entry_gate"]["holds"]
        assert summary["entry_gate"]["nav_krw"] is None      # 0 강등 금지
        assert summary["registered"] == 0 and not book.pending and not book.positions

    def test_stale_fx_is_not_reused_as_a_current_rate(self):
        """``as_of`` 6시간 초과 = stale. 마지막 성공값은 보존하되 **게이트 입력으로는 쓰지 않는다**."""
        # 판독기 SSOT = night_market(KR observe 패스의 US 항도 같은 함수를 쓴다 — STR-2).
        from stockbot.markets.kr.sources import night_market as nm

        now = datetime(2026, 7, 10, 19, 0, tzinfo=UTC)
        assert nm.usdkrw_age_sec("2026-07-10T18:00:00+00:00", now) == 3600.0
        assert nm.usdkrw_age_sec(None, now) is None            # 시각 미상 = 나이 판정 불가
        assert nm.usdkrw_age_sec("not-a-time", now) is None
        assert nm.usdkrw_from_rows(
            [{"symbol": "KRW=X", "current": 1350.0, "market_time_utc": "x"}]
        ) == (1350.0, "x")
        # 0/음수/NaN 을 환율로 쓰면 NAV 가 통째로 날조된다 — 행이 있어도 거부.
        assert nm.usdkrw_from_rows([{"symbol": "KRW=X", "current": 0.0}]) == (None, None)
        assert nm.usdkrw_from_rows([{"symbol": "ES=F", "current": 5000.0}]) == (None, None)

    # ── ② NAV basis(KR 장부 부재 = 미확인) ──────────────────────────────────────────
    def test_missing_kr_book_falls_back_to_us_only_basis(self, tmp_path):
        settings, book, _events, analysis, _state = self._registrable(tmp_path)
        summary = self._run(settings, book, analysis)
        gate = summary["entry_gate"]
        assert gate["nav_basis"] == "US_ONLY"
        # KR 장부 미확인이어도 **명목자본은 남는다**(장부의 속성이지 시장의 속성이 아니다) —
        # 구 코드처럼 US 가 자기 명목자본을 들고 있으면 그 합이 곧 자본 칸막이였다.
        assert gate["nav_krw"] == pytest.approx(_NOMINAL_KRW)
        assert summary["registered"] == 1

    def test_us_sizing_denominator_is_the_target_share_of_the_single_nav(self, tmp_path):
        """STR-2 ②: 사이징 분모 = nav x 30% / FX(`STRATEGY.md` §1 KR:US 7:3). 고정 env 아님."""
        from stockbot.portfolio.capital_accounting import (
            US_TARGET_ALLOCATION_FRAC,
            us_sizing_equity_usd,
        )

        settings, book, _events, analysis, _state = self._registrable(tmp_path)
        summary = self._run(settings, book, analysis)
        nav = summary["entry_gate"]["nav_krw"]
        expected = nav * US_TARGET_ALLOCATION_FRAC / 1350.0
        assert us_sizing_equity_usd(nav, 1350.0) == pytest.approx(expected)
        # 계획 수량이 그 분모에서 나온다: 1R 예산 = equity x risk% 이므로 명목 100k 시절보다 작다.
        assert expected < 100_000.0
        leg = book.pending[0]
        assert 0 < leg.qty * leg.price <= expected * 20.0 / 100.0 + 1e-6   # notional cap 20%

    def test_present_kr_book_widens_the_denominator(self, tmp_path):
        from stockbot.shared.utils.atomic_json import write_json

        settings, book, _events, analysis, _state = self._registrable(tmp_path)
        write_json(
            tmp_path / "kr-ledger" / "counterfactual" / "shadow_book.json",
            _kr_shadow_book_doc(realized_total=1_000_000.0),
        )
        summary = self._run(settings, book, analysis)
        gate = summary["entry_gate"]
        assert gate["nav_basis"] == "KR_PLUS_US"
        # 명목자본 + KR 실현손익 + US 손익(x FX). US 손익 0 인 이 픽스처에서는 정확히
        # 명목 + KR 실현이다(= KR 장부를 못 읽던 US_ONLY 분모보다 그만큼 넓다).
        assert gate["nav_krw"] == pytest.approx(_NOMINAL_KRW + 1_000_000.0)

    # ── ③ kill = 단일 장부 ──────────────────────────────────────────────────────────
    def test_kr_kill_switch_blocks_us_entries(self, tmp_path):
        from stockbot.shared.utils.atomic_json import write_json

        settings, book, _events, analysis, _state = self._registrable(tmp_path)
        write_json(tmp_path / "kr-state" / "kill_switch.json", {"active": True, "reason": "kr"})

        summary = self._run(settings, book, analysis)

        gate = summary["entry_gate"]
        assert (gate["kill_kr_active"], gate["kill_us_active"]) == (True, False)
        assert gate["holds"] == ["kill_switch_active"]
        assert summary["registered"] == 0 and not book.pending

    def test_kr_kill_switch_never_blocks_us_exits(self, tmp_path):
        """EXIT-always: 교차 kill 도 **신규 진입만** 막는다(보호 청산은 그대로)."""
        from stockbot.shared.utils.atomic_json import write_json

        settings, book, events, analysis, _state = self._registrable(tmp_path)
        scenario = _scenario(symbol="NVDA")
        book.register_scenarios([scenario])
        book.on_quote("NVDA", scenario.plan.legs[0].trigger_price,
                      now_iso=_NOW_ISO, trading_date="2026-07-10", excd="NAS")
        write_json(tmp_path / "kr-state" / "kill_switch.json", {"active": True, "reason": "kr"})
        stop_px = book.positions["NVDA"].stop

        summary = self._run(settings, book, analysis, client=_QuoteAt(stop_px - 0.5))

        assert summary["entry_gate"]["kill_kr_active"] is True
        assert summary["exits"] and not book.positions
        assert any(e.event_type == TradeEventType.TRADE_CLOSED for e in events)

    # ── ④ 일손실 / 누적 DD (US 섀도우에 없던 축) ────────────────────────────────────
    def test_daily_loss_breach_holds_registration(self, tmp_path):
        settings, book, _events, analysis, _state = self._registrable(tmp_path)
        # 그 거래일의 앵커를 동결해 두고(롤이 지우지 않게 today_trading_date 도 맞춘다) 당일
        # 실현손실이 한도(-2%)를 넘는 상태를 만든다.
        book.today_trading_date = "2026-07-10"
        book.anchor_trading_date = "2026-07-10"
        book.session_anchor_nav_krw = 100_000.0 * 1350.0
        book.realized_net_usd_today = -5_000.0          # -5% of 100k
        summary = self._run(settings, book, analysis)
        gate = summary["entry_gate"]
        assert gate["daily_pnl_pct"] is not None and gate["daily_pnl_pct"] < -2.0
        assert "portfolio_daily_loss_breached" in gate["holds"]
        assert summary["registered"] == 0

    def test_cumulative_drawdown_warns_but_never_holds_registration(self, tmp_path):
        """STR-5(safety-audit S2-2): 누적 DD 는 **경고 축**이다 — US 등록을 막지 않는다.

        KR RiskEngine 이 DD hard block 을 버린 슬라이스에서 US 만 hold 로 남기면 같은 계좌·단일
        장부에 한도가 둘이 된다(한 시장은 경고, 다른 시장은 정지). 감쇠는 사이징 dd 곱수 0.5×."""
        settings, book, _events, analysis, _state = self._registrable(tmp_path)
        # peak 은 구성분 쌍으로 산다 — 현재 NAV(= 명목자본)의 2배에서 HWM 이 섰던 상태(= -50%).
        # US 구성분도 0 이 아니게 둬서 환율 재평가 경로를 같이 태운다.
        book.peak_kr_krw = _NOMINAL_KRW
        book.peak_us_usd = _NOMINAL_KRW / 1350.0
        summary = self._run(settings, book, analysis)
        gate = summary["entry_gate"]
        assert gate["drawdown_pct"] == pytest.approx(50.0)    # 관측은 그대로 표면에 실린다
        assert "portfolio_drawdown_breached" not in gate["holds"]
        assert summary["registered"] > 0

    def test_daily_loss_never_blocks_exits(self, tmp_path):
        settings, book, events, analysis, _state = self._registrable(tmp_path)
        scenario = _scenario(symbol="NVDA")
        book.register_scenarios([scenario])
        book.on_quote("NVDA", scenario.plan.legs[0].trigger_price,
                      now_iso=_NOW_ISO, trading_date="2026-07-10", excd="NAS")
        book.today_trading_date = "2026-07-10"
        book.anchor_trading_date = "2026-07-10"
        book.session_anchor_nav_krw = 100_000.0 * 1350.0
        book.realized_net_usd_today = -5_000.0          # -5% of 100k
        stop_px = book.positions["NVDA"].stop

        summary = self._run(settings, book, analysis, client=_QuoteAt(stop_px - 0.5))

        assert "portfolio_daily_loss_breached" in summary["entry_gate"]["holds"]
        assert summary["exits"] and not book.positions
        assert any(e.event_type == TradeEventType.TRADE_CLOSED for e in events)

    # ── ④-b peak = FX 재평가(환율 단독으로 DD 가 발화하지 않는다) ─────────────────
    def test_fx_move_alone_never_creates_a_drawdown(self, tmp_path):
        """매매 손익 0 인데 환율만 -10% → DD 0. peak 은 구성분 쌍으로 재평가된다.

        구 코드는 peak 을 관측 시점 환율이 섞인 KRW 합계로 래칫했다 — US 항이 NAV 의 대부분이라
        환율 -9% 만으로 누적 DD 8%(기본 한도)가 발화했고, peak 은 내려가지 않으므로 **환율이
        회복될 때까지 US 신규 진입이 잠겼다**(매매와 무관한 영구 hold).
        """
        settings, book, _events, analysis, _state = self._registrable(tmp_path)
        # US 구성분 = **손익**이므로(명목자본은 장부에 하나) 환율 민감도를 재려면 손익이 있어야
        # 한다 — 0 이면 이 테스트가 공허해진다.
        book.realized_net_usd_total = 50_000.0
        high = 1_500.0
        self._run(settings, book, analysis, fx_quote=lambda _now: (high, _FX_OK[1]))
        # 구성분 쌍으로 래칫: KR 항 = 명목자본 · US 항 = US 손익(USD)
        assert (book.peak_kr_krw, book.peak_us_usd) == (_NOMINAL_KRW, 50_000.0)
        assert book._peak_restated_krw(high) == pytest.approx(
            _NOMINAL_KRW + 50_000.0 * high
        )

        summary = self._run(
            settings, book, analysis, fx_quote=lambda _now: (high * 0.9, _FX_OK[1]),
        )
        gate = summary["entry_gate"]
        assert gate["drawdown_pct"] == 0.0            # 환율분은 분자·분모에서 같이 움직인다
        assert "portfolio_drawdown_breached" not in gate["holds"]

    def test_a_real_us_loss_still_shows_up_as_drawdown(self, tmp_path):
        """대조군 — FX 고정 상태의 실제 US 손실은 **단일 장부 NAV 대비** DD 로 읽힌다(공허 방지).

        단일 장부이므로 US 손실은 KR 명목자본에 희석된다 — "US 자본의 몇 %"가 아니라 "장부
        전체의 몇 %"가 리스크 한도의 축이다(§8 누적 DD 는 계좌 하나의 고점 대비 손실).
        """
        settings, book, _events, analysis, _state = self._registrable(tmp_path)
        book.realized_net_usd_total = 100_000.0       # 고점(HWM) 을 세운 US 실현이익
        self._run(settings, book, analysis)
        assert (book.peak_kr_krw, book.peak_us_usd) == (_NOMINAL_KRW, 100_000.0)

        book.realized_net_usd_total = 80_000.0        # US 자본 -20,000 USD(환율 무관)
        summary = self._run(settings, book, analysis)

        peak = _NOMINAL_KRW + 100_000.0 * 1350.0
        nav = _NOMINAL_KRW + 80_000.0 * 1350.0
        assert summary["entry_gate"]["drawdown_pct"] == pytest.approx(
            (peak - nav) / peak * 100.0
        )

    # ── ④-c KR 당일항은 US 거래일 첫 판독에서 동결 ────────────────────────────────
    def test_kr_daily_realized_is_frozen_for_the_us_trading_day(self, tmp_path):
        """KST 자정에 KR 파일이 0 으로 롤해도 그 US 세션의 일손익 분자는 바뀌지 않는다.

        KR 당일항은 00:00 KST(= 미 정규장 한가운데)에 롤한다. 라이브 판독을 그대로 쓰면 포지션·
        손익 변화 없이 **같은 세션 안에서 일손실 hold 가 스스로 풀린다**(자가 해제).
        """
        from stockbot.shared.utils.atomic_json import write_json
        from stockbot.shared.utils.time_utils import market_trading_date

        settings, book, _events, analysis, _state = self._registrable(tmp_path)
        kr_book = tmp_path / "kr-ledger" / "counterfactual" / "shadow_book.json"
        today_kst = market_trading_date("KR", _RUN_TICK_NOW)
        write_json(kr_book, _kr_shadow_book_doc(
            realized_today=-1_000_000.0, realized_today_date=today_kst,
        ))

        first = self._run(settings, book, analysis)
        assert book.kr_realized_today_krw_at_anchor == pytest.approx(-1_000_000.0)
        frozen_pct = first["entry_gate"]["daily_pnl_pct"]
        assert frozen_pct is not None and frozen_pct < 0.0

        # KST 자정 롤 재현: KR 파일의 당일항이 0/다음 날짜로 바뀐다(같은 US 거래일 안에서).
        write_json(kr_book, _kr_shadow_book_doc(
            realized_today=0.0, realized_today_date="2026-07-12",
        ))
        second = self._run(settings, book, analysis)

        assert second["entry_gate"]["daily_pnl_pct"] == pytest.approx(frozen_pct)
        assert book.kr_realized_today_krw_at_anchor == pytest.approx(-1_000_000.0)

    # ── ④-d 틱 env 오설정 = 진입 보류(스레드 사망 금지) ──────────────────────────
    def test_non_numeric_env_holds_entries_instead_of_killing_the_tick(self, tmp_path):
        """비수치 env 는 ``SystemExit``(BaseException)이라 러너 감시 스레드가 못 잡는다.

        구 코드에서는 이 한 줄로 US shadow 루프가 경고 없이 사라지고 보유 포지션의 스톱·
        time-stop·stale 강제청산이 영구 미평가였다. 이제는 진입만 보류하고 틱은 계속 돈다.
        """
        from stockbot.app import us_shadow_runner as usr

        settings, book, events, analysis, _state = self._registrable(
            tmp_path, extra_env={"US_EVENT_SOON_SIZE_MULT": "0,5"},
        )
        scenario = _scenario(symbol="NVDA")
        book.register_scenarios([scenario])
        book.on_quote("NVDA", scenario.plan.legs[0].trigger_price,
                      now_iso=_NOW_ISO, trading_date="2026-07-10", excd="NAS")
        stop_px = book.positions["NVDA"].stop

        summary = self._run(settings, book, analysis, client=_QuoteAt(stop_px - 0.5))

        gate = summary["entry_gate"]
        assert usr.US_SIZING_ENV_INVALID in gate["holds"]
        assert gate["new_entries_allowed"] is False
        # 분모(NAV)는 장부·환율에서 나오므로 정상 조립된다 — 막히는 것은 **오설정된 예산으로
        # 계획을 만드는 것**이다(기본값으로 조용히 집행하면 owner 지정 예산이 바뀐다).
        assert gate["nav_krw"] is not None
        assert summary["registered"] == 0
        # EXIT-always: 같은 틱에서 스톱 청산은 그대로 집행된다.
        assert summary["exits"] and not book.positions
        assert any(e.event_type == TradeEventType.TRADE_CLOSED for e in events)

    def test_a_non_numeric_integer_knob_also_holds_instead_of_raising(self, tmp_path):
        """정수 knob 의 nan/inf 도 같은 강등 경로(``int(nan)`` 은 ValueError)."""
        from stockbot.app import us_shadow_runner as usr

        settings, book, _events, analysis, _state = self._registrable(
            tmp_path, extra_env={"US_SHADOW_MAX_SCENARIOS": "nan"},
        )
        summary = self._run(settings, book, analysis)

        gate = summary["entry_gate"]
        assert usr.US_SIZING_ENV_INVALID in gate["holds"]
        assert gate["nav_krw"] is not None   # 명목자본은 정상이라 분모는 정상 조립된다
        assert summary["registered"] == 0

    # ── ⑤ KR/US 파리티 — 같은 입력에 같은 판정 ──────────────────────────────────────
    @pytest.mark.parametrize("projected_pct", [0.0, 99.9, 100.0, 100.1, 150.0])
    def test_gross_verdict_matches_the_kr_predicate(self, projected_pct):
        """US 게이트의 gross 판정 = KR 이 쓰는 ``portfolio_gates.gross_exposure_breached`` 그 자체.

        같은 (nav, committed, 신규) 입력을 양쪽에 태워 경계(``>``)까지 동일함을 잠근다.
        """
        from stockbot.risk.portfolio_gates import gross_exposure_breached

        nav, cap = 1_000_000.0, 100.0
        committed = nav * projected_pct / 100.0
        gate = UsEntryRiskGate(
            nav_krw=nav, committed_gross_krw=committed, committed_open_risk_krw=0.0,
            fx_rate=1.0, max_gross_exposure_pct=cap, portfolio_heat_limit_pct=6.0,
        )
        assert (gate.gross_breached(0.0) is not None) is gross_exposure_breached(
            projected_pct, cap
        )

    @pytest.mark.parametrize("projected_pct", [0.0, 5.9, 6.0, 6.1, 20.0])
    def test_heat_verdict_matches_the_kr_predicate(self, projected_pct):
        from stockbot.risk.portfolio_gates import portfolio_heat_breached

        nav, cap = 1_000_000.0, 6.0
        committed = nav * projected_pct / 100.0
        gate = UsEntryRiskGate(
            nav_krw=nav, committed_gross_krw=0.0, committed_open_risk_krw=committed,
            fx_rate=1.0, max_gross_exposure_pct=100.0, portfolio_heat_limit_pct=cap,
        )
        assert (gate.heat_breached(0.0) is not None) is portfolio_heat_breached(
            projected_pct, cap
        )

    def test_thresholds_come_from_the_same_env_ssot_as_kr(self, tmp_path):
        """임계 SSOT 잠금: 러너가 만드는 게이트의 값 = ``load_portfolio_risk_limits`` 출력."""
        from stockbot.risk.risk_engine import load_portfolio_risk_limits

        settings, book, _events, analysis, _state = self._registrable(
            tmp_path, extra_env={"MAX_GROSS_EXPOSURE_PCT": "1.0",
                                 "RISK_PORTFOLIO_HEAT_LIMIT_PCT": "3.25"},
        )
        limits = load_portfolio_risk_limits(settings)
        assert (limits.max_gross_exposure_pct, limits.portfolio_heat_limit_pct) == (1.0, 3.25)
        # 같은 계획이 기본 임계(100%)에서는 등록됐다(test_missing_kr_book_falls_back_to_us_only_basis).
        # env 로 gross 캡을 1% 로 조이면 같은 계획이 막힌다 = 러너가 이 env 를 실제로 태운다.
        summary = self._run(settings, book, analysis)
        assert summary["registered"] == 0 and not book.pending

    # ── ⑥ equity 블록 롤·복원 ───────────────────────────────────────────────────────
    def test_equity_block_rolls_on_a_new_trading_date_and_survives_restart(self, tmp_path):
        book = _book(tmp_path, [])
        book.reap_expired_pending(_DATE)
        _observe(book, 1_000.0)
        book.freeze_kr_realized_today(-7.5)
        book.realized_net_usd_today = -12.5
        book.realized_net_usd_total = -12.5
        book.persist()

        restored = _mk_book(tmp_path / "book.json")
        assert restored.realized_net_usd_today == -12.5
        assert restored.today_trading_date == _DATE
        assert (restored.session_anchor_nav_krw, restored.peak_kr_krw) == (1_000.0, 1_000.0)
        assert restored.peak_us_usd == 0.0
        assert restored.anchor_trading_date == _DATE
        assert restored.kr_realized_today_krw_at_anchor == -7.5

        # 새 거래일 = 당일 누적·앵커·KR 동결항 리셋, peak(HWM)은 날짜 축이 아니므로 유지.
        restored.reap_expired_pending("2026-07-14")
        assert restored.realized_net_usd_today == 0.0
        assert restored.session_anchor_nav_krw is None
        assert restored.kr_realized_today_krw_at_anchor is None
        assert restored._peak_restated_krw(1.0) == 1_000.0
        assert restored.realized_net_usd_total == -12.5   # 누적 총계는 날짜와 무관

    # ── NAV 기준 스탬프: 구 기준 앵커·HWM 은 승계하지 않는다(S0 2026-09-15) ────────
    #: 실물 `data/us/state/us_shadow_book.json` equity 블록(구 명목 100k USD 기준으로 영속된 값).
    #: 이 값들이 새 기준(US 명목 없음 → NAV 약 1,750만원)에서 그대로 살아나면 같은 거래일이라
    #: 앵커가 롤하지 않아 일손실 -88% · 누적 DD 88% 가 재기동 직후 발화한다.
    _LEGACY_EQUITY: ClassVar[dict[str, object]] = {
        "realized_net_usd_total": -1_684.18,
        "realized_net_usd_today": -1_684.18,
        "today_trading_date": "2026-09-15",
        "peak_kr_krw": 19_904_819.78,
        "peak_us_usd": 98_636.23,
        "session_anchor_nav_krw": 153_414_700.80,
        "anchor_trading_date": "2026-09-15",
        "kr_realized_today_krw_at_anchor": 0.0,
    }

    def _legacy_book(self, tmp_path, equity=None):
        from stockbot.shared.utils.atomic_json import write_json

        write_json(tmp_path / "legacy_basis.json", {
            "schema_version": "us_shadow_book.v2",
            "pending": [], "positions": {},
            "realized_net_usd_total": self._LEGACY_EQUITY["realized_net_usd_total"],
            "equity": dict(self._LEGACY_EQUITY if equity is None else equity),
        })
        return _mk_book(tmp_path / "legacy_basis.json")

    def test_legacy_nav_basis_drops_the_anchor_and_peak_with_an_episode(self, tmp_path):
        """기준 스탬프 부재 = 구 기준 값 → 앵커·HWM 폐기 + 에피소드 1건(무성 리셋 금지)."""
        book = self._legacy_book(tmp_path)
        assert book.session_anchor_nav_krw is None
        assert book.anchor_trading_date is None
        assert (book.peak_kr_krw, book.peak_us_usd) == (None, None)
        assert book.kr_realized_today_krw_at_anchor is None
        # 기준과 무관한 사실(실현손익·당일 실현·거래일)은 그대로 승계한다.
        assert book.realized_net_usd_total == -1_684.18
        assert book.realized_net_usd_today == -1_684.18
        assert book.today_trading_date == "2026-09-15"

        episodes = [e for e in book.capital_halt_episodes if e["kind"] == "nav_basis_migrated"]
        assert len(episodes) == 1
        assert episodes[0]["to_basis"] == NAV_BASIS_VERSION
        assert episodes[0]["from_basis"] is None
        assert episodes[0]["dropped"]["session_anchor_nav_krw"] == 153_414_700.80

    def test_the_first_observation_after_migration_fires_neither_daily_loss_nor_drawdown(
        self, tmp_path,
    ):
        """재시딩된 앵커·peak 로는 그 틱 일손실·DD 가 0 이다(구 기준 -88% 가 재발하지 않는다)."""
        book = self._legacy_book(tmp_path)
        # 새 기준 NAV = 명목 2,000만원 + US 손익 x FX(시장별 명목자본 없음).
        nav = 20_000_000.0 + (-1_684.18) * 1_484.0
        anchor, peak = book.observe_nav(
            nav, trading_date="2026-09-15",
            kr_equity_krw=20_000_000.0, us_equity_usd=-1_684.18, fx_rate=1_484.0,
        )
        assert anchor == pytest.approx(nav) and peak == pytest.approx(nav)
        view = compose_shadow_nav_krw(
            nominal_krw=20_000_000.0, kr=None,
            us=ShadowSideTotals(
                realized_net_total=-1_684.18, realized_net_today=0.0,
                unrealized=0.0, gross=0.0, open_risk=0.0,
            ),
            fx_rate=1_484.0, fx_as_of=None,
        )
        assert view.daily_pnl_pct(anchor) == pytest.approx(0.0)
        assert view.drawdown_pct(peak) == 0.0

    def test_the_migration_survives_a_persist_round_trip(self, tmp_path):
        """스탬프가 찍힌 뒤 재기동은 두 번 마이그레이션하지 않는다(에피소드 폭주 금지)."""
        book = self._legacy_book(tmp_path)
        _observe(book, 17_500_000.0, trading_date="2026-09-15")
        book.persist()
        again = _mk_book(tmp_path / "legacy_basis.json")
        assert again.session_anchor_nav_krw == pytest.approx(17_500_000.0)
        assert [e["kind"] for e in again.capital_halt_episodes] == ["nav_basis_migrated"]

    def test_a_basis_mismatch_is_treated_like_a_missing_stamp(self, tmp_path):
        book = self._legacy_book(
            tmp_path, equity={**self._LEGACY_EQUITY, "nav_basis_version": "some_other.v9"},
        )
        assert book.session_anchor_nav_krw is None
        episodes = [e for e in book.capital_halt_episodes if e["kind"] == "nav_basis_migrated"]
        assert len(episodes) == 1 and episodes[0]["from_basis"] == "some_other.v9"

    def test_an_empty_legacy_book_migrates_silently(self, tmp_path):
        """버릴 값이 없으면(첫 가동) 에피소드도 경고도 남기지 않는다 — 노이즈 금지."""
        book = self._legacy_book(tmp_path, equity={"realized_net_usd_total": 0.0})
        assert book.capital_halt_episodes == []
        assert book.session_anchor_nav_krw is None

    def test_old_book_without_an_equity_block_restores_honestly(self, tmp_path):
        from stockbot.shared.utils.atomic_json import write_json

        write_json(tmp_path / "legacy.json", {
            "schema_version": "us_shadow_book.v2",
            "pending": [], "positions": {}, "realized_net_usd_total": 7.5,
        })
        book = _mk_book(tmp_path / "legacy.json")
        assert book.realized_net_usd_total == 7.5
        # 당일 실현은 **미확인**이다(0 이 아니다) — 날짜가 없는 장부에서 0 을 복원하면 "오늘
        # 실현 0"이라는 없는 사실이 daily 게이트 분자로 들어간다.
        assert book.realized_net_usd_today is None
        assert (book.peak_kr_krw, book.peak_us_usd) == (None, None)
        assert book.session_anchor_nav_krw is None
        assert (book.today_trading_date, book.anchor_trading_date) == (None, None)

    def test_legacy_succession_keeps_today_unknown_until_the_next_trading_day(self, tmp_path):
        """구 장부 승계 첫 날은 당일 실현 미확인 유지 → daily 판정 skip. 다음 날부터 정상 0."""
        from stockbot.shared.utils.atomic_json import write_json

        write_json(tmp_path / "legacy.json", {
            "schema_version": "us_shadow_book.v2",
            "pending": [], "positions": {}, "realized_net_usd_total": 7.5,
        })
        book = _mk_book(tmp_path / "legacy.json")

        book.reap_expired_pending(_DATE)                     # 첫 롤 = 여전히 미확인
        assert book.realized_net_usd_today is None
        assert book.today_trading_date == _DATE
        # 미확인 상태로 조립한 합산 뷰는 daily 판정을 낸다고 주장하지 않는다.
        view = compose_shadow_nav_krw(
            nominal_krw=_NOMINAL_KRW,
            kr=None,
            us=ShadowSideTotals(
                realized_net_total=7.5,
                realized_net_today=book.realized_net_usd_today,
                unrealized=0.0, gross=0.0, open_risk=0.0,
            ),
            fx_rate=1_350.0, fx_as_of=None,
        )
        assert view.today_pnl_krw is None
        assert view.daily_pnl_pct(100_000.0 * 1_350.0) is None

        book.reap_expired_pending("2026-07-14")              # 다음 거래일 = 정상 0 시작
        assert book.realized_net_usd_today == 0.0

    def test_a_fresh_book_starts_the_day_at_zero_not_unknown(self, tmp_path):
        """파일이 아예 없는 첫 가동은 "미확인"이 아니라 진짜 당일 실현 0 이다."""
        book = _book(tmp_path, [])
        book.reap_expired_pending(_DATE)
        assert book.realized_net_usd_today == 0.0

    def test_anchor_freezes_once_per_day_and_peak_only_rises(self, tmp_path):
        book = _book(tmp_path, [])
        book.reap_expired_pending(_DATE)
        assert _observe(book, 1_000.0) == (1_000.0, 1_000.0)
        assert _observe(book, 1_200.0) == (1_000.0, 1_200.0)
        assert _observe(book, 800.0) == (1_000.0, 1_200.0)
        # 판정 불가 입력은 아무것도 갱신하지 않는다(0/NaN 을 NAV 로 각인하지 않는다).
        assert _observe(book, 0.0) == (1_000.0, 1_200.0)
        assert _observe(book, float("nan")) == (1_000.0, 1_200.0)


class TestStopRatchetReapsDoomedLegs:
    """스톱이 오르면 **사유와 무관하게** 스톱 이하 지정가 leg 을 걷는다(체결 즉시 스톱아웃 방지)."""

    def test_structure_lo_raise_also_reaps_the_leg_under_the_new_stop(self, tmp_path):
        events: list = []
        book = _book(tmp_path, events)
        sc = _scenario()
        book.register_scenarios([sc])
        book.on_quote("NVDA", sc.plan.legs[0].trigger_price,
                      now_iso=_NOW_ISO, trading_date=_DATE, excd="NAS")
        pos = book.positions["NVDA"]
        assert [p.price for p in book.pending] == [97.0]      # 계획 2차 대기 중
        assert pos.stop == pytest.approx(96.8)

        # +0.68R 에서 확정 스윙 98.0 을 주면 구조 raise 가 본전 arm 보다 먼저 발화한다
        # (position_manager 체인 순서 3.43 < 3.5). 새 스톱 = 98.0 x 0.999 = 97.902 > 97.0.
        rep = book.on_quote("NVDA", 100.5, now_iso=_NOW_ISO, trading_date=_DATE,
                            live_swing_low=98.0)

        moved = [e for e in events if e.event_type == TradeEventType.STOP_MOVED]
        assert moved and moved[-1].payload["reason"] == "structure_lo_raise"
        assert pos.stop == pytest.approx(97.902)
        assert pos.state == "initial_risk"                    # 상태-이탈 reap 은 못 잡는 경로
        assert not book.pending and rep.reaped == ["NVDA stop_ratchet_above_leg"]
        # 계획 무효화가 아니다 — 관심종목 제거 축에 넣지 않는다(거짓 사유 금지).
        assert not rep.invalidated_symbols

    def test_partial_exit_that_raises_the_stop_also_reaps_the_doomed_leg(self, tmp_path):
        """부분익절 경로도 같은 reap 를 탄다 — 상태-이탈 축이 없는 TP2 가 그 자리다.

        재기동 승계 형태(상태는 ``tp1_locked``, 계획 2차 leg 은 아직 pending)를 만든다. 이 틱의
        TP2 부분익절이 스톱을 트레일로 올리면 97.0 지정가는 체결 즉시 스톱아웃이 예정된 매수가
        된다 — 구 코드는 상태가 바뀌지 않아(tp1_locked → runner 는 INITIAL_RISK 이탈이 아니다)
        그 leg 을 그대로 남겼다.
        """
        events: list = []
        book = _book(tmp_path, events)
        sc = _scenario()
        book.register_scenarios([sc])
        book.on_quote("NVDA", sc.plan.legs[0].trigger_price,
                      now_iso=_NOW_ISO, trading_date=_DATE, excd="NAS")
        pos = book.positions["NVDA"]
        pos.state = usb.US_STATE_TP1_LOCKED
        assert [p.price for p in book.pending] == [97.0]

        rep = book.on_quote("NVDA", 103.5, now_iso=_NOW_ISO, trading_date=_DATE)

        assert any("tp2_partial" in leg for leg in rep.exits), rep.exits
        assert pos.state == usb.US_STATE_RUNNER and pos.stop > 97.0
        assert not book.pending and rep.reaped == ["NVDA stop_ratchet_above_leg"]
        assert not rep.invalidated_symbols


# ── OWN-9: 자본 기준 전환 정리 청산(대표님 승인 2026-09-16 "전부 청산 승인") ──────────────


class TestNavBasisMigrationFlattensLegacyBook:
    """기준 전환 시점의 보유·대기를 **다음 정규장 틱 실시세**로 전량 정리 청산한다.

    근거(실측 2026-09-16 ``data/us/state/us_shadow_book.json``): 구 ``US_SHADOW_EQUITY_USD=100k``
    명목으로 사이징된 보유가 gross 약 $70.8k 로 남아, 새 단일 분모(NAV x 0.30 / FX 약 $4.6k)의
    gross 캡을 통째로 먹어 KR·US 신규 진입이 전면 정지된다.
    """

    _SYMBOLS: ClassVar[tuple[str, ...]] = ("NVDA", "AMD")

    def _legacy_book(self, tmp_path, events, *, fill=_SYMBOLS, register=_SYMBOLS):
        """구 기준 장부 파일 1개 = **정상 경로로 만든 뒤 기준 스탬프만 지운 파일**.

        포지션 dict 를 손으로 쓰지 않는 이유: 실물 파일과 같은 필드 집합·같은 mark 규율
        (``last_price_phase``·``last_quote_trading_date``)을 가져야 이 테스트가 실제 승계를 잠근다.
        """
        seed = _mk_book(tmp_path / "legacy_flatten.json")
        for symbol in register:
            sc = _scenario(symbol=symbol)
            assert seed.register_scenarios([sc]) == 1
            if symbol in fill:
                seed.on_quote(symbol, sc.plan.legs[0].trigger_price,
                              now_iso=_NOW_ISO, trading_date=_DATE, excd="NAS")
        seed.persist()

        path = tmp_path / "legacy_flatten.json"
        doc = json.loads(path.read_text(encoding="utf-8"))
        del doc["equity"]["nav_basis_version"]          # = 구 기준 파일(실물과 같은 모양)
        doc.pop("nav_basis_flatten", None)
        # 실물 equity 블록과 같은 모양으로 맞춘다: 구 기준으로 굳은 앵커·HWM(= 마이그레이션이
        # 버릴 값) + 당일 실현이 **확인된** 거래일. 이 둘이 없으면 버릴 값이 0 이라 에피소드가
        # 안 나고(정상 거동) 당일 실현이 미확인으로 복원돼 이 테스트가 실물 경로를 못 태운다.
        doc["equity"].update({
            "today_trading_date": _DATE,
            "realized_net_usd_today": 0.0,
            "peak_kr_krw": 19_904_819.78,
            "peak_us_usd": 98_636.23,
            "session_anchor_nav_krw": 153_414_700.80,
            "anchor_trading_date": "2026-09-15",
        })
        path.write_text(json.dumps(doc, ensure_ascii=False), encoding="utf-8")
        return _mk_book(path, emit=events.append)

    @staticmethod
    def _flatten(book, *, trading_date=_DATE, now_iso=_NOW_ISO, sessions_since=0,
                 max_stale_sessions=3):
        """기본값 = **상한 미도달**(유예가 유예로 남는다). 상한 폴백은 전용 테스트가 태운다."""
        return book.flatten_nav_basis(
            current_trading_date=trading_date, now_iso=now_iso,
            sessions_since_fn=lambda _d0, _d1: sessions_since,
            max_stale_sessions=max_stale_sessions,
        )

    # ── 1. 첫 정규장 틱에 전량 청산 ───────────────────────────────────────────────
    def test_the_first_regular_tick_flattens_every_legacy_position(self, tmp_path):
        events: list = []
        book = self._legacy_book(tmp_path, events)
        gross_before = book.gross_notional_usd()
        assert gross_before > 0.0

        # 요청은 load 시점에 서고(영속), 청산은 이 호출이 실시세로 한다.
        assert book.pending_basis_flatten is True
        migrated = [
            e for e in book.capital_halt_episodes if e["kind"] == "nav_basis_migrated"
        ]
        assert len(migrated) == 1
        assert migrated[0]["flatten_requested"] is True
        assert (migrated[0]["positions"], migrated[0]["pending"]) == (2, 2)

        report = self._flatten(book)

        assert sorted(report.closed) == ["AMD", "NVDA"]
        assert report.deferred == []
        assert book.positions == {} and book.pending == []
        assert book.pending_basis_flatten is False
        # 실현손익 누계·당일은 정상 갱신(비용 모델 그대로 — 청산 2건이 net 에 들어간다).
        assert book.realized_net_usd_total < 0.0          # 슬리피지 + 수수료만큼 음수
        assert book.realized_net_usd_today == pytest.approx(book.realized_net_usd_total)

        done = [
            e for e in book.capital_halt_episodes if e["kind"] == "nav_basis_flatten_done"
        ]
        assert len(done) == 1
        assert done[0]["closed_positions"] == 2
        assert done[0]["discarded_pending"] == 2          # 사다리 2차 leg(심볼당 1건)
        assert done[0]["legacy_gross_usd"] == pytest.approx(gross_before)
        assert done[0]["realized_net_usd"] == pytest.approx(book.realized_net_usd_total)

    def test_the_flatten_exit_emits_the_same_event_shape_as_any_full_exit(self, tmp_path):
        events: list = []
        book = self._legacy_book(tmp_path, events, fill=("NVDA",), register=("NVDA",))
        legacy_gross = book.gross_notional_usd()
        mark = book.positions["NVDA"].last_price
        events.clear()

        self._flatten(book)

        assert [e.event_type for e in events] == [
            TradeEventType.EXIT_SIGNAL, TradeEventType.FILL, TradeEventType.TRADE_CLOSED,
        ]
        signal, fill, closed = events
        assert signal.payload["exit_reason"] == ExitReason.NAV_BASIS_MIGRATION.value
        assert signal.payload["exit_tier"] == "FINAL"
        assert signal.payload["reason"] == "NAV_BASIS_MIGRATION_MARKET_EXIT"
        assert closed.payload["exit_reason"] == ExitReason.NAV_BASIS_MIGRATION.value
        # 사유 코드·사실은 세 이벤트가 같은 값을 싣는다(화면이 어느 것을 읽어도 같은 문장).
        expected_price = mark * (1.0 - UsCostModel().slippage_bps / 10_000.0)
        for payload in (signal.payload, fill.payload, closed.payload):
            assert payload["reason_code"] == "NAV_BASIS_MIGRATION"
            facts = payload["reason_facts"]
            assert facts["to_basis"] == NAV_BASIS_VERSION
            assert "from_basis" not in facts     # 구 파일은 스탬프 부재 = 미상(0 강등 금지)
            assert facts["legacy_gross_usd"] == pytest.approx(legacy_gross)
            assert facts["qty"] > 0
            assert facts["price"] == pytest.approx(expected_price, rel=1e-9)
        # 표면이 쓰는 문장·마커가 실제로 렌더된다(코드만 있고 어휘가 없는 경로 0).
        view = describe_reason(closed.payload["reason_code"], closed.payload["reason_facts"])
        assert view["marker"] == "SELL" and view["reason_category"] == "EXIT"
        assert "자본 기준" in view["reason_text"] and NAV_BASIS_VERSION in view["reason_text"]

    # ── 2. 스냅샷이 없는 종목은 다음 틱에 재시도 ────────────────────────────────────
    def test_a_position_without_a_fresh_regular_mark_is_deferred_and_retried(self, tmp_path):
        events: list = []
        book = self._legacy_book(tmp_path, events)
        # AMD 의 마지막 mark 를 장외 프린트로 만든다(= 오늘 정규장 실시세가 아니다).
        book.positions["AMD"].last_price_phase = "after"

        first = self._flatten(book)

        assert first.closed == ["NVDA"]
        assert first.deferred == [f"AMD {usb.NAV_BASIS_FLATTEN_DEFERRED_NO_FRESH_MARK}"]
        assert "AMD" in book.positions              # 포지션은 사라지지 않는다
        assert book.pending_basis_flatten is True   # 요청 유지 = 다음 틱 재시도
        assert not [
            e for e in book.capital_halt_episodes if e["kind"] == "nav_basis_flatten_done"
        ]

        # 다음 정규장 틱: 실시세 관측이 mark 를 다시 REGULAR·오늘로 만든다 → 그 값으로 청산.
        book.on_quote("AMD", 99.5, now_iso=_NOW_ISO, trading_date=_DATE, quote_phase="regular")
        second = self._flatten(book)

        assert second.closed == ["AMD"] and second.deferred == []
        assert book.positions == {} and book.pending_basis_flatten is False

    def test_a_mark_from_a_previous_trading_date_is_not_fresh_enough(self, tmp_path):
        """폴이 실패한 심볼(오늘 관측 0)은 어제 정규장 mark 로 닫지 않는다."""
        events: list = []
        book = self._legacy_book(tmp_path, events, fill=("NVDA",), register=("NVDA",))
        book.positions["NVDA"].last_quote_trading_date = "2026-07-10"

        report = self._flatten(book)

        assert report.closed == []
        assert report.deferred == [f"NVDA {usb.NAV_BASIS_FLATTEN_DEFERRED_NO_FRESH_MARK}"]
        assert book.pending_basis_flatten is True

    # ── 3. pending 계획 전량 폐기 + 재등록 차단 ─────────────────────────────────────
    def test_pending_plans_are_discarded_and_cannot_be_registered_again_today(self, tmp_path):
        events: list = []
        book = self._legacy_book(tmp_path, events, fill=(), register=("NVDA",))
        assert book.positions == {} and len(book.pending) == 2
        plan_id = book.pending[0].plan_id

        report = self._flatten(book)

        assert [(leg.symbol, leg.leg_index) for leg in report.discarded] == [
            ("NVDA", 1), ("NVDA", 2),
        ]
        assert book.pending == []
        assert book.consumed_plan_ids[plan_id] == _DATE
        # "계획 1회 실행" 계약 그대로 — 같은 거래일 재등록 금지(구 기준 수량 부활 차단).
        assert book.register_scenarios([_scenario(symbol="NVDA")]) == 0
        # 보유가 0 이므로 이 호출로 요청이 완결된다(폐기 건수도 원장에 남는다).
        assert book.pending_basis_flatten is False
        done = [e for e in book.capital_halt_episodes if e["kind"] == "nav_basis_flatten_done"]
        assert done[0]["discarded_pending"] == 2 and done[0]["closed_positions"] == 0

    def test_only_the_requests_own_symbols_are_blocked_from_filling(self, tmp_path):
        """체결 차단은 **요청이 소유한 심볼 한정**이다(safety S2-2 — 전역 차단 제거).

        소유 심볼을 막는 이유: 정리 청산은 시세 폴 **뒤**에 돌기 때문에 막지 않으면 같은 틱에
        체결되고 곧바로 청산돼 왕복비용만 나간다. 소유하지 않은 심볼까지 막으면 그것은 진입 정책
        변경이지 정리 청산이 아니다(그쪽은 러너의 등록 보류가 소유한다).
        """
        events: list = []
        # NVDA = 요청이 소유한 **계획**(보유 없이 대기 leg 만) · AMD = 요청 이후 등록분.
        book = self._legacy_book(tmp_path, events, fill=(), register=("NVDA",))
        owned_leg1 = min(book.pending, key=lambda p: p.leg_index)
        amd = _scenario(symbol="AMD")
        assert book.register_scenarios([amd]) == 1

        owned = book.on_quote("NVDA", owned_leg1.price - 0.01,
                              now_iso=_NOW_ISO, trading_date=_DATE, excd="NAS")
        other = book.on_quote("AMD", amd.plan.legs[0].trigger_price - 0.01,
                              now_iso=_NOW_ISO, trading_date=_DATE, excd="NAS")

        assert owned.fills == [] and "NVDA" not in book.positions
        assert other.fills and "AMD" in book.positions
        assert book.pending_basis_flatten is True

    def test_plans_registered_after_the_request_are_discarded_but_not_consumed(self, tmp_path):
        """요청 이후 등록분은 폐기하되 ``consumed_plan_ids`` 에 넣지 않는다(safety S2-1 방어).

        넣으면 plan_id 가 거래일 스코프라 정리 청산이 끝난 뒤에도 그날 재등록이 막힌다.
        """
        events: list = []
        book = self._legacy_book(tmp_path, events, fill=(), register=("NVDA",))
        owned_plan = book.pending[0].plan_id
        amd = _scenario(symbol="AMD")
        assert book.register_scenarios([amd]) == 1

        report = self._flatten(book)

        assert {leg.symbol for leg in report.discarded} == {"NVDA", "AMD"}
        assert book.consumed_plan_ids.get(owned_plan) == _DATE
        assert amd.plan.plan_id not in book.consumed_plan_ids
        assert book.register_scenarios([amd]) == 1      # 다시 등록 가능
        assert book.pending_basis_flatten is False

    # ── 4. 재기동 후 요청 승계 ─────────────────────────────────────────────────────
    def test_an_outstanding_request_survives_a_restart_without_migrating_twice(self, tmp_path):
        events: list = []
        book = self._legacy_book(tmp_path, events)
        book.positions["AMD"].last_price_phase = "after"
        book.positions["NVDA"].last_price_phase = "after"
        gross = book.gross_notional_usd()
        self._flatten(book)                    # 보유 전건 유예 → 요청 유지(대기 leg 만 폐기)
        book.persist()                         # 이 시점 파일엔 새 기준 스탬프가 찍힌다

        restored = _mk_book(tmp_path / "legacy_flatten.json", emit=events.append)

        # 스탬프가 찍혔으니 마이그레이션은 다시 돌지 않는다(에피소드 폭주 금지).
        assert [e["kind"] for e in restored.capital_halt_episodes] == ["nav_basis_migrated"]
        # 그래도 요청은 살아 있다 — 청산해야 한다는 사실은 스탬프가 아니라 요청이 들고 있다.
        assert restored.pending_basis_flatten is True
        request = restored.nav_basis_flatten
        assert request is not None
        assert request.legacy_gross_usd == pytest.approx(gross)
        assert (request.positions_at_request, request.pending_at_request) == (2, 2)
        assert request.discarded_count == 2     # 첫 틱에 폐기한 대기 leg 누계 승계
        assert request.closed_count == 0

        # 재기동 뒤 첫 정규장 관측이 mark 를 되살리면 그때 청산한다.
        for symbol in ("NVDA", "AMD"):
            restored.on_quote(symbol, 99.0, now_iso=_NOW_ISO, trading_date=_DATE,
                              quote_phase="regular")
        report = self._flatten(restored)
        assert sorted(report.closed) == ["AMD", "NVDA"]
        assert restored.pending_basis_flatten is False
        done = [
            e for e in restored.capital_halt_episodes if e["kind"] == "nav_basis_flatten_done"
        ]
        assert done[0]["closed_positions"] == 2 and done[0]["discarded_pending"] == 2

    def test_a_book_that_is_already_on_the_current_basis_is_never_flattened(self, tmp_path):
        """스탬프가 맞는 장부(= 새 기준으로 사이징된 보유)는 건드리지 않는다."""
        book = _book(tmp_path, [])
        sc = _scenario()
        book.register_scenarios([sc])
        book.on_quote("NVDA", sc.plan.legs[0].trigger_price,
                      now_iso=_NOW_ISO, trading_date=_DATE, excd="NAS")
        book.persist()

        restored = _mk_book(tmp_path / "book.json")

        assert restored.pending_basis_flatten is False
        assert restored.capital_halt_episodes == []
        assert self._flatten(restored).closed == []
        assert "NVDA" in restored.positions

    def test_an_empty_legacy_book_does_not_request_a_flatten(self, tmp_path):
        """청산할 것이 0 이면 요청하지 않는다 — 없는 사건의 완결 에피소드를 만들지 않는다."""
        from stockbot.shared.utils.atomic_json import write_json

        write_json(tmp_path / "empty_legacy.json", {
            "schema_version": "us_shadow_book.v2",
            "pending": [], "positions": {}, "realized_net_usd_total": 0.0,
            "equity": {"session_anchor_nav_krw": 153_414_700.80,
                       "anchor_trading_date": "2026-09-15"},
        })
        book = _mk_book(tmp_path / "empty_legacy.json")
        assert book.pending_basis_flatten is False
        episodes = [e for e in book.capital_halt_episodes if e["kind"] == "nav_basis_migrated"]
        assert len(episodes) == 1 and episodes[0]["flatten_requested"] is False

    def test_the_real_book_file_loads_and_obeys_the_request_invariant(self, tmp_path):
        """실물 장부 파일 **복사본**으로 판독·요청 불변식을 확인한다(원본 무접촉).

        고정 결과를 주장하지 않는다 — 정리 청산이 끝나면 그 파일엔 새 기준 스탬프가 찍히므로
        "요청이 선다"는 단정은 그날 하루만 참이다. 대신 항상 참인 것을 잠근다: ①현재 코드가 그
        파일을 예외 없이 판독한다(구 문서 관대 복원) ②요청은 **기준 불일치 ∧ 청산할 것이 있을
        때에만** 선다. 파일이 없는 환경(클린 체크아웃)은 명시 skip.
        """
        live = REPO_ROOT / "data" / "us" / "state" / "us_shadow_book.json"
        if not live.is_file():
            pytest.skip(f"실물 섀도우 장부 없음: {live}")
        doc = json.loads(live.read_text(encoding="utf-8"))
        copy = tmp_path / "live_copy.json"
        copy.write_text(json.dumps(doc, ensure_ascii=False), encoding="utf-8")

        book = _mk_book(copy)

        stamped = (doc.get("equity") or {}).get("nav_basis_version")
        has_exposure = bool(doc.get("positions")) or bool(doc.get("pending"))
        carried = isinstance(doc.get("nav_basis_flatten"), dict)
        expected = carried or (stamped != NAV_BASIS_VERSION and has_exposure)
        assert book.pending_basis_flatten is expected, {
            "stamped": stamped, "has_exposure": has_exposure, "carried": carried,
        }
        if book.pending_basis_flatten:
            request = book.nav_basis_flatten
            assert request is not None
            assert request.legacy_gross_usd == pytest.approx(book.gross_notional_usd())
        # 원본은 건드리지 않는다(이 테스트는 복사본만 쓴다).
        assert json.loads(live.read_text(encoding="utf-8")) == doc

    # ── 5. 러너 배선(producer → consumer → runtime) ────────────────────────────────
    def test_run_tick_flattens_the_legacy_book_and_records_the_discarded_plans(self, tmp_path):
        """러너 1틱이 실제로 정리 청산을 집행하고 폐기 계획을 durable deny 원장에 남긴다.

        book 단위 테스트는 "책이 할 수 있다"만 보인다 — 이 테스트가 러너의 호출 지점(정규장 ∧
        시세 폴 뒤)과 요약·원장 배선까지 잠근다.
        """
        from datetime import UTC, datetime

        from stockbot.app.us_shadow_runner import run_tick
        from stockbot.learning.us_entry_deny import (
            DENY_STAGE_PLAN_DISCARD,
            UsEntryDenyLedger,
        )
        from stockbot.shared.utils.atomic_json import write_json
        from stockbot.shared.utils.env_loader import Settings

        # 금요일 2026-07-10 15:00 ET(19:00 UTC) = REGULAR · US trading_date 2026-07-10
        now = datetime(2026, 7, 10, 19, 0, tzinfo=UTC)
        us_date = "2026-07-10"
        obs = tmp_path / "observe" / "candidates"
        obs.mkdir(parents=True)
        write_json(obs / f"US_CLOSE_{us_date}.json", TestRunTick()._candidate_doc(us_date))

        # 구 기준 장부: NVDA leg1 체결(보유) + leg2 대기. 거래일을 러너와 맞춰 D-day reap 이
        # 먼저 걷어가지 않게 한다(이 테스트가 보려는 것은 정리 청산 경로다).
        path = tmp_path / "book.json"
        seed = _mk_book(path)
        sc = _scenario(symbol="NVDA", trading_date=us_date)
        assert seed.register_scenarios([sc]) == 1
        seed.on_quote("NVDA", sc.plan.legs[0].trigger_price,
                      now_iso=_NOW_ISO, trading_date=us_date, excd="NAS")
        seed.persist()
        doc = json.loads(path.read_text(encoding="utf-8"))
        del doc["equity"]["nav_basis_version"]
        path.write_text(json.dumps(doc, ensure_ascii=False), encoding="utf-8")

        class _QuoteStub:
            def query(self, *, tr_id, path, params):
                return {"rt_cd": "0", "output": {
                    "rsym": "DNASNVDA", "zdiv": "4", "base": "100", "pvol": "1",
                    "last": "97.90", "sign": "2", "diff": "0", "rate": "0",
                    "tvol": "1", "tamt": "1", "ordy": "",
                }}

        settings = Settings({
            "US_DATA_OBSERVE_DIR": str(tmp_path / "observe"),
            "US_DATA_LEDGER_DIR": str(tmp_path / "us_data_ledger_dir"),
            "US_DATA_STATE_DIR": str(tmp_path / "us_data_state_dir"),
            "US_DATA_LEARNING_DIR": str(tmp_path / "us_data_learning_dir"),
            "DATA_STATE_DIR": str(tmp_path / "kr-state"),
        }, source="<test>")
        events: list = []
        book = _mk_book(path, emit=events.append)
        assert book.pending_basis_flatten is True and "NVDA" in book.positions
        deny_dir = tmp_path / "deny"
        ledger = UsEntryDenyLedger(deny_dir)

        summary = run_tick(
            _QuoteStub(), UsTradingCalendar(), book, settings, now=now,
            deny_ledger=ledger,
            analysis_identity_loader=lambda _root, _symbol: None,
            fx_quote=lambda _now: _TEST_USDKRW,
        )

        assert summary["exits"] == ["NVDA nav_basis_migration"]
        assert summary["nav_basis_flatten_deferred"] == []
        assert book.positions == {} and book.pending == []
        assert book.pending_basis_flatten is False
        # 폐기 계획 1건이 요약과 durable 원장 양쪽에 남는다(로그 회전에 증거가 사라지지 않는다).
        discards = [
            row for row in summary["entry_denies"]
            if row["reason"] == usb.NAV_BASIS_FLATTEN_PLAN_DISCARDED
        ]
        assert len(discards) == 1
        assert discards[0]["stage"] == DENY_STAGE_PLAN_DISCARD
        assert discards[0]["ledger_status"] == "RECORDED"
        # 파일 파티션은 **기록 시각(KST)** 축이라 US 거래일과 다를 수 있다 — 날짜를 가정하지
        # 않고 원장 파일 전건을 읽는다.
        partitions = sorted(deny_dir.glob("entry_deny-*.jsonl"))
        assert len(partitions) == 1, partitions
        rows = [
            json.loads(line)
            for line in partitions[0].read_text(encoding="utf-8").splitlines()
            if line.strip()
        ]
        assert [r["reason"] for r in rows] == [usb.NAV_BASIS_FLATTEN_PLAN_DISCARDED]
        assert rows[0]["features"]["stage"] == DENY_STAGE_PLAN_DISCARD
        # 닿은 적 없는 계획을 "발화했을 기회"로 세지 않는다.
        assert rows[0]["would_trigger"] is False
        # 청산 원장은 정상 full-exit 모양이다(사유만 다르다).
        closed = [e for e in events if e.event_type == TradeEventType.TRADE_CLOSED]
        assert len(closed) == 1
        assert closed[0].payload["exit_reason"] == ExitReason.NAV_BASIS_MIGRATION.value

    # ── safety S2-2: 유예 상한(무시세 강제청산과 같은 상한·같은 anchor) ───────────────
    def test_beyond_the_stale_ceiling_the_last_observed_mark_closes_it_with_a_basis_stamp(
        self, tmp_path,
    ):
        """유예가 무한이면 거래정지 종목 하나가 요청을 영구 미완결로 묶어 등록 보류가 안 풀린다.

        ``force_close_stale`` 과 같은 상한·같은 anchor 를 넘기면 마지막 관측가로 닫고, 그 체결가가
        정규장 실시세가 아니라는 사실을 ``mark_basis`` 로 각인한다(출처를 숨기지 않는다).
        """
        events: list = []
        book = self._legacy_book(tmp_path, events, fill=("NVDA",), register=("NVDA",))
        pos = book.positions["NVDA"]
        pos.last_price_phase = "after"          # 정규장 mark 가 아니다
        pos.last_quote_trading_date = "2026-07-07"
        stale_mark = pos.last_price
        events.clear()

        report = book.flatten_nav_basis(
            current_trading_date=_DATE, now_iso=_NOW_ISO,
            sessions_since_fn=lambda _d0, _d1: 4,    # 상한 3 초과
            max_stale_sessions=3,
        )

        assert report.closed == ["NVDA"] and report.deferred == []
        assert book.positions == {} and book.pending_basis_flatten is False
        closed = next(e for e in events if e.event_type == TradeEventType.TRADE_CLOSED)
        assert closed.payload["reason_facts"]["mark_basis"] == "stale_last_observed"
        assert closed.payload["exit_avg_fill_price_krw"] == pytest.approx(
            stale_mark * (1.0 - UsCostModel().slippage_bps / 10_000.0), rel=1e-9,
        )

    def test_a_fresh_close_stamps_the_regular_tick_mark_basis(self, tmp_path):
        """정규장 실시세로 닫은 건과 상한 폴백 건이 원장에서 갈린다(같은 사유·다른 출처)."""
        events: list = []
        book = self._legacy_book(tmp_path, events, fill=("NVDA",), register=("NVDA",))
        events.clear()
        self._flatten(book)
        closed = next(e for e in events if e.event_type == TradeEventType.TRADE_CLOSED)
        assert closed.payload["reason_facts"]["mark_basis"] == "regular_tick"

    # ── safety S3-4: 완결 시 일손실 앵커 재시딩 ─────────────────────────────────────
    def test_completing_the_flatten_reseeds_the_daily_loss_anchor(self, tmp_path):
        events: list = []
        book = self._legacy_book(tmp_path, events, fill=("NVDA",), register=("NVDA",))
        # 전환 이전 자본으로 앵커가 한 번 동결된 상태를 만든다.
        _observe(book, 20_000_000.0)
        assert book.session_anchor_nav_krw == 20_000_000.0
        assert book.anchor_trading_date == _DATE

        self._flatten(book)

        # 전환 실현분은 이미 NAV 에 반영됐다 — 앵커는 다음 관측이 전환 **이후** 자본으로 다시 동결.
        assert book.session_anchor_nav_krw is None
        assert book.anchor_trading_date is None
        done = next(
            e for e in book.capital_halt_episodes if e["kind"] == "nav_basis_flatten_done"
        )
        assert done["anchor_reseeded"] is True
        _observe(book, 19_800_000.0)
        assert book.session_anchor_nav_krw == 19_800_000.0

    # ── safety S3-3: 손상 복원은 0 강등이 아니라 미상(None) ─────────────────────────
    def test_a_corrupt_request_restores_unknown_facts_as_missing_not_zero(self, tmp_path):
        """요청 자체는 살리되 손상 수치는 None — 원장·화면이 "노출 0"으로 위장하지 않는다."""
        events: list = []
        book = self._legacy_book(tmp_path, events, fill=("NVDA",), register=("NVDA",))
        book.persist()
        path = tmp_path / "legacy_flatten.json"
        doc = json.loads(path.read_text(encoding="utf-8"))
        doc["nav_basis_flatten"] = {
            # 손상·부재 필드만 남긴 요청(소유 스냅샷은 유지 — 대상은 알아야 청산할 수 있다).
            "symbols_at_request": ["NVDA"],
            "legacy_gross_usd": "n/a", "positions_at_request": None,
            "closed_count": True,        # bool = 숫자가 아니다
        }
        path.write_text(json.dumps(doc, ensure_ascii=False), encoding="utf-8")

        restored = _mk_book(path, emit=events.append)
        request = restored.nav_basis_flatten
        assert request is not None
        assert request.legacy_gross_usd is None
        assert request.positions_at_request is None
        assert request.pending_at_request is None
        assert request.to_basis is None
        assert request.requested_at is None
        assert request.closed_count is None      # 미상 = 세지 않는다(0 부터 다시 세지 않는다)
        assert request.symbols_at_request == ("NVDA",)

        events.clear()
        restored.flatten_nav_basis(
            current_trading_date=_DATE, now_iso=_NOW_ISO,
            sessions_since_fn=lambda _d0, _d1: 0, max_stale_sessions=3,
        )
        closed = next(e for e in events if e.event_type == TradeEventType.TRADE_CLOSED)
        facts = closed.payload["reason_facts"]
        # 미상 키는 원장에서 **빠진다**(clean_facts) — 렌더러가 "—" 로 보인다.
        assert "legacy_gross_usd" not in facts and "to_basis" not in facts
        done = next(
            e for e in restored.capital_halt_episodes if e["kind"] == "nav_basis_flatten_done"
        )
        assert done["closed_positions"] is None and done["legacy_gross_usd"] is None

    # ── safety S2-1: 미완결 동안 **등록 자체**를 보류한다(러너 배선) ──────────────────
    def test_registration_is_held_until_the_flatten_completes(self, tmp_path):
        """등록은 정리 청산보다 **먼저** 도는 틱 순서다 — 보류하지 않으면 그 틱에 등록된 새 기준
        계획이 같은 틱의 정리 청산에 폐기되고 그 plan_id 가 그날 영구 소비된다.

        틱1 = 승인된 후보가 있어도 등록 0(hold ``nav_basis_flatten_pending``) + legacy 청산 완료.
        틱2 = hold 해제 → 같은 후보가 정상 등록된다(계획이 영구 소비되지 않았다는 증거).
        """
        from datetime import UTC, datetime

        from stockbot.app.us_shadow_approval import (
            UsAnalysisIdentity,
            UsShadowApprovalIdentity,
            publish_us_shadow_approval,
        )
        from stockbot.app.us_shadow_runner import (
            US_NAV_BASIS_FLATTEN_PENDING,
            run_tick,
        )
        from stockbot.shared.contracts.candidate_schema import parse_candidate_file
        from stockbot.shared.utils.atomic_json import write_json
        from stockbot.shared.utils.env_loader import Settings

        now = datetime(2026, 7, 10, 19, 0, tzinfo=UTC)
        us_date = "2026-07-10"
        obs = tmp_path / "observe" / "candidates"
        obs.mkdir(parents=True)
        doc = TestRunTick()._candidate_doc(us_date)      # 후보 = NVDA
        write_json(obs / f"US_CLOSE_{us_date}.json", doc)

        # legacy 보유는 **다른 심볼**(SEDG)로 둔다 — 후보와 같은 심볼이면 폐기된 계획 소비 때문에
        # "hold 때문에 등록 0"과 "계획 소비 때문에 등록 0"이 구분되지 않는다.
        path = tmp_path / "book.json"
        seed = _mk_book(path)
        sc = _scenario(symbol="SEDG", trading_date=us_date)
        assert seed.register_scenarios([sc]) == 1
        seed.on_quote("SEDG", sc.plan.legs[0].trigger_price,
                      now_iso=_NOW_ISO, trading_date=us_date, excd="NAS")
        seed.persist()
        legacy = json.loads(path.read_text(encoding="utf-8"))
        del legacy["equity"]["nav_basis_version"]
        path.write_text(json.dumps(legacy, ensure_ascii=False), encoding="utf-8")

        class _QuoteStub:
            def query(self, *, tr_id, path, params):
                return {"rt_cd": "0", "output": {
                    "rsym": "DNASNVDA", "zdiv": "4", "base": "100", "pvol": "1",
                    "last": "97.90", "sign": "2", "diff": "0", "rate": "0",
                    "tvol": "1", "tamt": "1", "ordy": "",
                }}

        settings = Settings({
            "US_DATA_OBSERVE_DIR": str(tmp_path / "observe"),
            "US_DATA_LEDGER_DIR": str(tmp_path / "us_data_ledger_dir"),
            "US_DATA_STATE_DIR": str(tmp_path / "us_data_state_dir"),
            "US_DATA_LEARNING_DIR": str(tmp_path / "us_data_learning_dir"),
            "DATA_STATE_DIR": str(tmp_path / "kr-state"),
        }, source="<test>")
        book = _mk_book(path)
        assert book.pending_basis_flatten is True
        analysis = UsAnalysisIdentity(
            symbol="NVDA", revision="us-analysis-1", bar_revision="us-analysis-bars-1",
            pit_cutoff="2026-07-10T18:40:00+00:00",
        )
        candidate = parse_candidate_file(doc).candidates[0]
        seed_spec = match_seed(candidate.candidate_types)
        assert seed_spec is not None
        publish_us_shadow_approval(
            [UsShadowApprovalIdentity.from_facts(
                candidate, seed_spec, analysis, UsShadowSizing(),
                trading_date=us_date, valid_until=doc["expires_at"],
            )],
            state_dir=tmp_path, generated_at=now,
            source_plan_id="test-us-llm-plan", source_model="us-test-llm",
            source_prompt_revision="us-desk.v1", source_fact_fingerprint="us-facts-1",
        )

        def _tick():
            return run_tick(
                _QuoteStub(), UsTradingCalendar(), book, settings, now=now,
                analysis_identity_loader=lambda _root, _symbol: analysis,
                fx_quote=lambda _now: _TEST_USDKRW,
            )

        first = _tick()
        assert US_NAV_BASIS_FLATTEN_PENDING in first["entry_gate"]["holds"]
        assert first["registered"] == 0                  # 승인 후보가 있어도 등록 0
        assert first["exits"] == ["SEDG nav_basis_migration"]
        assert book.pending_basis_flatten is False       # 이 틱에 완결
        assert not any(pid.endswith("NVDA_" + seed_spec.strategy_id)
                       for pid in book.consumed_plan_ids)

        second = _tick()
        assert US_NAV_BASIS_FLATTEN_PENDING not in second["entry_gate"]["holds"]
        assert second["registered"] == 1                 # 같은 후보가 정상 등록된다
        assert {p.symbol for p in book.pending} == {"NVDA"}
